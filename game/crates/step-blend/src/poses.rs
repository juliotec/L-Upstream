//! The poses of many objects, by a key.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::{Frame, Pose, Track, blend, near};

const SHARDS: usize = 64;
/// How many steps an object not drawn is kept: a whole round of [`Poses::sweep`].
const KEPT: u32 = SHARDS as u32;

/// An object's poses: of each of its bones, or its one.
#[derive(Default)]
struct Object {
    poses: Track<Vec<Pose>>,
    /// It was last drawn where the game does not have it.
    away: bool,
}

/// A shard on cache lines of its own: the threads that draw write their locks at the same time.
#[repr(align(64))]
struct Shard(Mutex<HashMap<u64, Object, Keys>>);

impl Shard {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, Object, Keys>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The poses at the last two steps of every object drawn, by a key of the caller's (its address in the game).
pub struct Poses {
    shards: [Shard; SHARDS],
    reach: f32,
}

impl Poses {
    /// None yet. `reach`: the farthest a step moves anything; what goes farther was put there.
    #[must_use]
    pub const fn new(reach: f32) -> Self {
        Self { shards: [const { Shard(Mutex::new(HashMap::with_hasher(Keys))) }; SHARDS], reach }
    }

    fn shard(&self, key: u64) -> &Shard {
        // (the high bits: the shard's own table takes the low ones)
        &self.shards[(mix(key) >> 58) as usize]
    }

    /// The object `key`, of `count` poses, is drawn in `frame`: each pose to show is given to `put`, and `true`, or
    /// `false` when the game's own are to be drawn. `now` reads one of the game's, `None` where it cannot; it is asked for
    /// all of them once a step, and for the first in the step's other frames.
    pub fn draw(
        &self,
        key: u64,
        frame: Frame,
        count: usize,
        now: impl Fn(usize) -> Option<Pose>,
        mut put: impl FnMut(usize, &Pose),
    ) -> bool {
        let mut shard = self.shard(key).lock();
        let object = shard.entry(key).or_default();
        // (changed inside a step: the key was given to another object, as an effect that starts where one ended, or a
        // skeleton of another size whose first bone is where the last one's was)
        if object.poses.step() == Some(frame.step) {
            let taken = object.poses.now();
            if taken.len() != count || (count > 0 && now(0).as_ref() != taken.first()) {
                object.poses = Track::default();
            }
        }
        object.poses.take(
            frame.step,
            |poses| {
                poses.clear();
                poses.extend((0..count).map_while(&now));
                poses.len() == count
            },
            |a, b| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| near(a, b, self.reach)),
        );
        let moving = object.poses.moving();
        object.away = moving.is_some() && frame.t < 1.0;
        let Some((a, b)) = moving else { return false };
        for (i, (a, b)) in a.iter().zip(b).enumerate() {
            put(i, &blend(a, b, frame.t));
        }
        true
    }

    /// Whether the object `key` was last drawn where the game does not have it: a game that draws an object again only
    /// when it moved has to draw this one, or it stays there.
    #[must_use]
    pub fn away(&self, key: u64) -> bool {
        self.shard(key).lock().get(&key).is_some_and(|o| o.away)
    }

    /// Once a step: a part of the objects is looked at, and those not drawn for a while let go.
    pub fn sweep(&self, step: u32) {
        self.shards[step as usize % SHARDS]
            .lock()
            .retain(|_, o| o.poses.step().is_some_and(|s| step.wrapping_sub(s) < KEPT));
    }

    /// All let go, with their memory.
    pub fn clear(&self) {
        for shard in &self.shards {
            *shard.lock() = HashMap::with_hasher(Keys);
        }
    }
}

/// An address spread over all 64 bits.
fn mix(key: u64) -> u64 {
    let k = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    k ^ (k >> 32)
}

/// The keys are addresses: a multiplication spreads them, and std's hasher against chosen keys costs more than the lookup.
struct Keys;

impl BuildHasher for Keys {
    type Hasher = KeyHasher;

    fn build_hasher(&self) -> KeyHasher {
        KeyHasher(0)
    }
}

struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        // (turned: the shard took the high bits, which are alike in it, and the table tells its keys apart by them)
        self.0.rotate_left(16)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = mix(self.0 ^ u64::from(b));
        }
    }

    fn write_u64(&mut self, key: u64) {
        self.0 = mix(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32) -> Pose {
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]]
    }

    /// Where `key`'s bones, at `x` in the game, are drawn.
    fn draw(p: &Poses, key: u64, step: u32, t: f32, x: &[f32]) -> Option<Vec<f32>> {
        let mut out = vec![f32::NAN; x.len()];
        p.draw(key, Frame { step, t }, x.len(), |i| Some(at(x[i])), |i, pose| out[i] = pose[3][0]).then_some(out)
    }

    #[test]
    fn every_bone_goes_evenly_from_step_to_step() {
        let p = Poses::new(10.0);
        assert_eq!(draw(&p, 1, 1, 0.5, &[0.0, 100.0]), None, "first seen: the game's own");
        assert_eq!(draw(&p, 1, 2, 0.25, &[4.0, 104.0]), Some(vec![1.0, 101.0]));
        assert_eq!(draw(&p, 1, 2, 0.75, &[4.0, 104.0]), Some(vec![3.0, 103.0]));
        assert_eq!(draw(&p, 1, 3, 0.25, &[8.0, 108.0]), Some(vec![5.0, 105.0]));
    }

    #[test]
    fn one_bone_put_elsewhere_or_another_skeleton_is_the_game_s_own() {
        let p = Poses::new(10.0);
        draw(&p, 1, 1, 0.5, &[0.0, 0.0]);
        assert_eq!(draw(&p, 1, 2, 0.5, &[1.0, 50.0]), None);
        assert_eq!(draw(&p, 1, 3, 0.5, &[1.0]), None, "the address given to another");
        assert_eq!(draw(&p, 2, 3, 0.5, &[2.0]), None, "objects are told apart");
    }

    #[test]
    fn a_key_given_to_another_inside_a_step_is_seen_at_once() {
        let p = Poses::new(10.0);
        draw(&p, 1, 1, 0.5, &[0.0]);
        assert_eq!(draw(&p, 1, 2, 0.25, &[4.0]), Some(vec![1.0]));
        assert_eq!(draw(&p, 1, 2, 0.75, &[90.0]), None);
        assert_eq!(draw(&p, 1, 3, 0.5, &[92.0]), Some(vec![91.0]), "and followed from there");
    }

    #[test]
    fn a_key_given_to_another_skeleton_inside_a_step_gives_no_bone_past_its_own() {
        for (was, is) in [(3, 2), (2, 3), (2, 0)] {
            let p = Poses::new(10.0);
            draw(&p, 1, 1, 0.5, &vec![0.0; was]);
            assert_eq!(draw(&p, 1, 2, 0.25, &vec![4.0; was]), Some(vec![1.0; was]));
            assert_eq!(draw(&p, 1, 2, 0.75, &vec![4.0; is]), None, "{was} bones, then {is}, the first where it was");
        }
    }

    #[test]
    fn what_stopped_is_away_until_it_is_drawn_where_it_is() {
        let p = Poses::new(10.0);
        assert!(!p.away(1));
        draw(&p, 1, 1, 0.75, &[0.0]);
        assert!(!p.away(1));
        draw(&p, 1, 2, 0.75, &[1.0]);
        assert!(p.away(1));
        assert_eq!(draw(&p, 1, 3, 0.25, &[1.0]), None);
        assert!(!p.away(1));
        draw(&p, 1, 4, 1.0, &[2.0]);
        assert!(!p.away(1), "a frame on the step itself");
    }

    #[test]
    fn what_is_drawn_no_more_is_let_go() {
        let p = Poses::new(10.0);
        let held = |p: &Poses| p.shards.iter().map(|s| s.lock().len()).sum::<usize>();
        for step in 0..=KEPT * 2 {
            draw(&p, 1, step, 0.5, &[0.0]);
            if step == 0 {
                (2..500).for_each(|key| _ = draw(&p, key << 4, 0, 0.5, &[0.0]));
            }
            p.sweep(step);
        }
        assert_eq!(held(&p), 1);
        p.clear();
        assert_eq!(held(&p), 0);
    }

    #[test]
    fn neighbouring_addresses_are_spread_over_the_shards() {
        let mut held = [0; SHARDS];
        (0..6400u64).for_each(|i| held[(mix(0x10_4e5e_0000 + i * 0x120) >> 58) as usize] += 1);
        assert!(held.iter().all(|&n| (50..200).contains(&n)), "{held:?}");
    }
}
