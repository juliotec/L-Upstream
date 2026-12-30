//! Keep the two ends of an extended chain attached without changing link size. The game
//! animates both halves. Its skinning matrices carry the space between them to the same
//! frame's draws, where the renderer repeats the chain (gpu/vk/grapple_chain.h).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{Applied, Local, PoseMode, bone_count, layout, ptr, read_local};
use crate::actors::{self, ActorRef};
use crate::grapple::Tool;
use crate::layout::{actors as actor, grapple as rig};

/// Hand off a verified launch from its worker. Link has just one grappling head at a time.
/// The frame thread owns the rest of the shot, even if a rule changes while it is out.
struct Launch {
    ready: AtomicBool,
    shot: Mutex<Option<Shot>>,
    // The high bits identify the table armed by the game thread. The pose
    // worker supplies the two low bits only after writing the seam.
    draw: AtomicU64,
}

impl Launch {
    const fn new() -> Self {
        Self { ready: AtomicBool::new(false), shot: Mutex::new(None), draw: AtomicU64::new(0) }
    }
}

fn with_launch<R>(f: impl FnOnce(&Launch) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        static NEXT: Launch = Launch::new();
        f(&NEXT)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        std::thread_local! { static NEXT: Launch = const { Launch::new() }; }
        NEXT.with(f)
    }
}

pub(crate) fn start(head: ActorRef, player: ActorRef, tool: Tool) {
    let mut launched = Shot { head, player, tool, launch_frame: 0, line: None, launch_local: None };
    if launched.live() {
        let local = launched.relative().and_then(|d| launched.in_owner_space(d));
        if launched.live() {
            // Only admit a nearby starting head. This bounds bad or stale
            // records, never supplies a length to subtract from the chain.
            launched.launch_local = local.filter(|p| length(*p) <= 3.0);
        }
    }
    with_launch(|next| {
        let mut shot = crate::lock(&next.shot);
        *shot = Some(launched);
        next.ready.store(true, Ordering::Release);
    });
}

/// Submissions can still use the applied pose after acquire publishes the next table.
/// Transfer only an existing signal from the same live rig. Retag in one operation
/// so a worker folding the chain cannot race a separate load and store.
pub(super) fn arm(publication: u64, previous: Option<u64>) {
    with_launch(|next| {
        if let Some(previous) = previous {
            next.draw.update(Ordering::AcqRel, Ordering::Acquire, |old| {
                let applied = if old >> 2 == previous { old & 3 } else { 0 };
                (publication << 2) | applied
            });
        } else {
            next.draw.store(publication << 2, Ordering::Release);
        }
    });
}

pub(super) fn current(publication: u64) -> bool {
    with_launch(|next| next.draw.load(Ordering::Acquire) >> 2 == publication)
}

pub(super) fn applied(publication: u64, flags: u8) {
    with_launch(|next| {
        // A superseded worker can finish after the next table is published.
        let _ = next.draw.try_update(Ordering::Release, Ordering::Relaxed, |old| {
            (old >> 2 == publication).then_some((publication << 2) | u64::from(flags))
        });
    });
}

pub(super) fn flags() -> u8 {
    with_launch(|next| (next.draw.load(Ordering::Acquire) & 3) as u8)
}

pub(super) fn pending() -> bool {
    with_launch(|next| next.ready.load(Ordering::Acquire))
}

pub(super) fn take() -> Option<Shot> {
    if !pending() {
        return None;
    }
    with_launch(|next| {
        let mut shot = crate::lock(&next.shot);
        next.ready.store(false, Ordering::Relaxed);
        shot.take()
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shot {
    pub(super) head: ActorRef,
    // Two launches may reuse the same actors and start at the same distance.
    pub(super) launch_frame: u64,
    player: ActorRef,
    tool: Tool,
    line: Option<Line>,
    launch_local: Option<[f32; 3]>,
}

fn length(v: [f32; 3]) -> f32 {
    (v[0].powi(2) + v[1].powi(2) + v[2].powi(2)).sqrt()
}

impl Shot {
    pub(super) fn live(&self) -> bool {
        actors::is_there(self.head)
            && actors::is_there(self.player)
            && self.head.address.checked_add(rig::OWNER).and_then(actors::link_actor) == Some(self.player.address)
    }

    fn relative(&self) -> Option<[f32; 3]> {
        let position = |a: ActorRef| actors::floats(a.address, actor::POS).filter(|p| actors::finite_within(p, 1e6));
        let a = position(self.head)?;
        let b = position(self.player)?;
        Some(core::array::from_fn(|i| a[i] - b[i]))
    }

    fn in_owner_space(&self, delta: [f32; 3]) -> Option<[f32; 3]> {
        let m = actors::floats(self.player.address, actor::ROT).filter(actors::is_rotation)?;
        // The columns are Link's local axes. Both points follow the same
        // owner even if the player turned or moved during a pull.
        Some(core::array::from_fn(|i| delta[0] * m[i] + delta[1] * m[i + 3] + delta[2] * m[i + 6]))
    }

    fn launcher_distance(&self, delta: [f32; 3]) -> Option<f32> {
        let start = self.launch_local?;
        let now = self.in_owner_space(delta)?;
        Some(length(core::array::from_fn(|i| now[i] - start[i])))
    }

    pub(super) fn plan(&mut self, skeleton: u64, world: u64, bones: &[Applied]) -> Option<Extension> {
        // Leave an explicit pose of the chain alone. A pose of its head can coexist.
        if skeleton == 0
            || ptr(skeleton, layout::SKELETON_WORLD) != Some(world)
            || bones.iter().any(|b| b.index >= rig::CHAIN_FIRST)
        {
            return None;
        }
        if self.line.as_ref().is_none_or(|l| (l.skeleton, l.world) != (skeleton, world)) {
            self.line = Line::read(skeleton, world);
        }
        let line = self.line.as_ref()?;
        // A Longshot may cross the native span after this publication.
        // Leave the actual extension decision to the worker in that case.
        let published = length(self.relative()?);
        if self.tool != Tool::Longshot || self.launch_local.is_none() {
            line.at_pose(published, published)?;
        }
        Some(Extension { shot: *self, published })
    }
}

// Keep the original frame ceiling for Hookshot and unanchored shots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Extension {
    shot: Shot,
    published: f32,
}

impl Extension {
    // Includes both actor lifetimes, the tool, launch point, skeleton and world.
    // The per-frame distance can change in either direction during one shot.
    pub(super) fn same_shot(&self, other: &Self) -> bool {
        self.shot == other.shot
    }

    pub(super) fn for_pose(self, actor: u64, skeleton: u64, world: u64, count: u16) -> Option<(Applied, u8)> {
        let line = self.shot.line?;
        if self.shot.head.address != actor
            || (line.skeleton, line.world) != (skeleton, world)
            || count != rig::CHAIN_FIRST + 2 * rig::CHAIN_LINKS
            || !self.shot.live()
        {
            return None;
        }
        let delta = self.shot.relative()?;
        let root = length(delta);
        let grip = self.shot.launcher_distance(delta);
        if !self.shot.live() {
            return None;
        }
        match (self.shot.tool, grip) {
            // Both bounds come from the same head position. An earlier
            // distance would leave a hole at the hand on the outward step.
            (Tool::Longshot, Some(d)) => Some((line.at_pose(root, d)?, 3)),
            (Tool::Hookshot, Some(d)) => Some((line.at_pose(self.published, root.min(d))?, 1)),
            (_, None) => Some((line.at_pose(self.published, root)?, 1)),
        }
    }
}

// The first joint is next to the head. Its local translation is never altered.
// Check the spine and its one animated child per joint before using this model.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    skeleton: u64,
    world: u64,
    pitch: f32,
}

impl Line {
    fn read(skeleton: u64, world: u64) -> Option<Self> {
        let first = rig::CHAIN_FIRST;
        let skin = first + rig::CHAIN_LINKS;
        let count = skin + rig::CHAIN_LINKS;
        if bone_count(skeleton)? != count {
            return None;
        }
        let resource = ptr(skeleton, layout::SKELETON_RESOURCE)?;
        let records = ptr(resource, layout::RESOURCE_BONES)?;
        let parent = |i| layout::BONE_PARENT.read(records + u64::from(i) * layout::BONE_SIZE);
        let local = ptr(skeleton, layout::SKELETON_LOCAL)?;
        let offset = |i| Some(Local::read(&read_local(local, i)?).translation);
        let [pitch, y, z] = offset(first)?;
        if parent(first)? >= first || !(0.3..=0.5).contains(&pitch.abs()) || !actors::finite_within(&[y, z], 0.001) {
            return None;
        }
        for i in first + 1..skin {
            let [x, y, z] = offset(i)?;
            if parent(i)? != i - 1 || !actors::finite_within(&[x - pitch, y, z], 0.001) {
                return None;
            }
        }
        let mut seen = [false; rig::CHAIN_LINKS as usize];
        for i in skin..count {
            let joint = parent(i)?.checked_sub(first)?;
            *seen.get_mut(usize::from(joint))? = true;
        }
        seen.into_iter().all(|v| v).then_some(Self { skeleton, world, pitch })
    }

    #[cfg(test)]
    fn extend(&self, distance: f32, bones: &mut Vec<Applied>) {
        bones.extend(self.at_pose(distance, distance));
    }

    fn at_pose(&self, ceiling: f32, current: f32) -> Option<Applied> {
        if !ceiling.is_finite() || !current.is_finite() {
            return None;
        }
        let distance = ceiling.min(current);
        let first = rig::CHAIN_FIRST;
        // The shot distance starts at the head. Line::read checks a full
        // step from that anchor to the first joint, then one per child.
        // Counting only joint-to-joint gaps leaves one extra step at the grip.
        let span = self.pitch.abs() * f32::from(rig::CHAIN_LINKS);
        if distance <= span {
            return None;
        }
        // Move only the second half by the extra distance. Each side keeps the
        // original joint spacing. There is one extra translation to give back.
        Some(Applied {
            index: first + rig::CHAIN_LINKS / 2,
            mode: PoseMode::Add,
            rows: None,
            translation: Some([(distance - span).copysign(self.pitch), 0.0, 0.0]),
            scale: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_chain_includes_the_first_joint_at_the_turnaround() {
        for pitch in [-0.4_f32, 0.4] {
            let line = Line { skeleton: 1, world: 2, pitch };
            // Reconstruct the straight chain from the head, not from its
            // first joint. The renderer draws that first section as well.
            let native = (0..rig::CHAIN_LINKS).fold(0.0, |d, _| d + pitch.abs());
            for apex in [30.0_f32, 60.0, 180.0, 182.5, 200.0, 202.5] {
                for (planned, current) in [
                    (apex - 0.75, apex - 0.25),
                    (apex - 0.25, apex),
                    (apex, apex),
                    (apex, apex - 0.25),
                    (apex - 0.25, apex - 0.75),
                ] {
                    let seam = line.at_pose(planned, current).unwrap();
                    let [extra, _, _] = seam.translation.unwrap();
                    let end = native + extra.abs();
                    assert!((end - planned.min(current)).abs() < 0.001);
                }
            }
            // The final fraction of one step still fits the unextended rig.
            let inside = native - pitch.abs() * 0.5;
            assert!(line.at_pose(inside, inside).is_none());
        }
    }

    #[test]
    fn returning_chain_can_only_shorten_between_publication_and_pose() {
        for pitch in [-0.4_f32, 0.4] {
            let line = Line { skeleton: 1, world: 2, pitch };
            let span = pitch.abs() * f32::from(rig::CHAIN_LINKS);
            let planned = span + 8.0;
            let amount = |now| line.at_pose(planned, now).and_then(|b| b.translation).map(|p| p[0]);
            // Same result as before for an outward, stationary or repeatedly posed shot.
            let outward = amount(planned).unwrap();
            assert_eq!(outward.signum(), pitch.signum());
            assert_eq!(amount(planned + 1.0), Some(outward));
            assert_eq!(amount(planned), Some(outward));
            // A retracting head can cross the entire native boundary in one update.
            let short = amount(span + 1.0).unwrap();
            assert!((short.abs() - 1.0).abs() < 0.001);
            assert_eq!(short.signum(), pitch.signum());
            for now in [span, span - 0.5, 0.0, -1.0, f32::NAN, f32::INFINITY] {
                assert!(amount(now).is_none());
            }
            assert!(line.at_pose(f32::NAN, planned).is_none());
            assert!(line.at_pose(span, planned).is_none());
        }
    }

    #[test]
    fn grapple_chain_keeps_normal_link_size_at_long_and_changing_distances() {
        for pitch in [-0.4_f32, 0.4] {
            let line = Line { skeleton: 0, world: 0, pitch };
            let mut bones = Vec::new();
            for distance in [24.0, 35.25, 61.5, 151.25, 40.0, 25.0, 8.0] {
                bones.clear();
                line.extend(distance, &mut bones);
                let stock = pitch.abs() * f32::from(rig::CHAIN_LINKS);
                if distance <= stock {
                    assert!(bones.is_empty());
                    continue;
                }
                assert!(bones.iter().all(|b| b.scale.is_none()), "a link was stretched at {distance} metres");
                assert_eq!(bones.len(), 1, "the native pitch changed away from the join");
                let seam = &bones[0];
                assert_eq!(seam.index, rig::CHAIN_FIRST + rig::CHAIN_LINKS / 2);
                assert!(seam.rows.is_none());
                let [extra, y, z] = seam.translation.unwrap();
                assert_eq!((y, z), (0.0, 0.0));
                assert_eq!(extra.signum(), pitch.signum());
                assert!((stock + extra.abs() - distance).abs() < 0.001);
            }
        }
    }

    #[test]
    fn grapple_chain_preserves_short_shots_and_rejects_bad_distances() {
        let line = Line { skeleton: 0, world: 0, pitch: 0.4 };
        let mut bones = Vec::new();
        for d in [f32::NEG_INFINITY, -1.0, 0.0, 10.0, 21.5, f32::NAN, f32::INFINITY] {
            line.extend(d, &mut bones);
            assert!(bones.is_empty());
        }
    }
}
