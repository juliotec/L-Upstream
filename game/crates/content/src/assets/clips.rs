//! A mod's own animation file made of clips of the game's (content.animationFile): each picked clip copied whole out of
//! the player's own game file, under a new name, its root bone scaled when the mod says so, with its events.
//!
//! A clip is its 0x50-byte record and one block of its own: its bones, their base values, their curves, the curves'
//! frames and keys. The block is copied as it is and only its known pointers are written again; it ends where its own
//! last curve ends, never "at the next clip" (the last clip of a file is followed by the file's other animations).
//!
//! **The events.** The game loads an animation file's events when it embeds an empty file named
//! `LoadAnimEventSet.flag`, from `AnimationEvent/Animation/<the name inside the file>.baev`: so the name inside is the
//! file's own with its `.anim`, as in every animation file of the game. A clip's events are found by its name's hash.

use std::collections::BTreeMap;
use std::ops::Deref;

use super::animevents::{self, EventFile};
use super::resfile::Writer;
use super::{BONE_ANIM_SIZE, CURVE_SIZE, FSKA_SIZE, SLOPE_SCALE, curve_sizes, fits, name_at, r16, r32, r64};
use crate::fnv;
use crate::room::Room;

/// The writer's version: part of what a made file is remembered by.
pub const VERSION: u32 = 1;
/// The largest file made.
pub const MADE_MAX: usize = 64 << 20;
/// The largest game file clips are copied from, decompressed (the game's largest has 50 MB).
pub const DONOR_MAX: usize = 256 << 20;
/// The most clips of one made file, and the most game files they come from.
pub const PICKS: usize = 256;
/// See [`PICKS`].
pub const DONORS: usize = 16;
/// Bytes of the names a note lists.
const NAMES_SAID: usize = 2000;
/// The embedded empty file that has the game load the clips' events.
const EVENTS_FLAG: &str = "LoadAnimEventSet.flag";

/// Names for a note, up to [`NAMES_SAID`], and how many more there are.
pub(crate) fn listed(names: &[String]) -> String {
    let mut n = 0;
    let fit = names
        .iter()
        .take_while(|name| {
            n += name.len() + 2;
            n <= NAMES_SAID
        })
        .count();
    let more = if fit < names.len() { format!(" and {} more", names.len() - fit) } else { String::new() };
    names[..fit].join(", ") + &more
}

/// What a note says a file has of `names`, for one it has not: `it has ...`, those that start like it first (there may be
/// hundreds), or the one alone that differs only in capital and small letters.
#[must_use]
pub fn like(names: &[String], asked: &str) -> String {
    if let Some(same) = names.iter().find(|n| n.eq_ignore_ascii_case(asked)) {
        return format!("it has {same}");
    }
    let alike = |n: &str| n.bytes().zip(asked.bytes()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
    let mut names = names.to_vec();
    names.sort_unstable_by(|a, b| alike(b).cmp(&alike(a)).then_with(|| a.cmp(b)));
    format!("it has {}", listed(&names))
}

/// One clip to copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    /// The game's animation file, by its name (`Model/<game>.anim.bfres`).
    pub game: String,
    /// The clip's name in it.
    pub clip: String,
    /// Its name in the made file.
    pub name: String,
    /// What its root bone's scale is multiplied by.
    pub root_scale: [f32; 3],
}

/// A game file clips are copied from, decompressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Donor<B = Vec<u8>> {
    /// `Model/<game>.anim.bfres`.
    pub clips: B,
    /// `AnimationEvent/Animation/<game>.anim.baev`, for the files that have one, or why it cannot be read.
    pub events: Result<Option<B>, String>,
}

/// What was made of the picked clips.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Made {
    /// `Model/<name>.anim.bfres`; `None` when no clip could be copied.
    pub clips: Option<Vec<u8>>,
    /// `AnimationEvent/Animation/<name>.anim.baev`, when a clip has events.
    pub events: Option<Vec<u8>>,
    /// What to say at each start: a clip left out, or one without its events, and why.
    pub notes: Vec<String>,
    /// What to say once, as it is made: the animations of other kinds that have a clip's name, which are not copied.
    pub said: Vec<String>,
}

/// Bone flags: its rotation, scale and translation have a base value.
const BASE_SCALE: u32 = 0x08;
const BASE_ROTATE: u32 = 0x10;
const BASE_TRANSLATE: u32 = 0x20;
/// Bone flags: its scale is 1 (so the game may leave it out).
const SCALE_IS_ONE: u32 = 3 << 24;

/// A pointer of a clip: where it is, where it leads.
struct Pointer {
    at: u64,
    to: u64,
}

/// A clip read from its file: its block and the pointers in its record and its block.
struct Block {
    start: u64,
    end: u64,
    /// In its record (`at` from the record's start).
    record: Vec<Pointer>,
    /// In its block (`at` in the file).
    inner: Vec<Pointer>,
    /// The names its bones have (`at` in the file).
    names: Vec<(u64, String)>,
}

const UNKNOWN: &str = "it holds data Longshot does not know";

/// The clip at `a`, read whole, its bones and curves taken from `room`: a damaged file may list the same ones over and
/// over.
fn block(b: &[u8], n: u64, a: u64, room: &Room) -> Result<Block, &'static str> {
    let bones = u64::from(r16(b, a + 0x4c));
    let (bind, bone_at) = (r64(b, a + 0x20), r64(b, a + 0x28));
    if r64(b, a + 0x18) != 0 || r64(b, a + 0x30) != 0 || r64(b, a + 0x38) != 0 || r16(b, a + 0x4e) != 0 {
        return Err(UNKNOWN);
    }
    if bones == 0 || !fits(n, bind, 2 * bones) || !fits(n, bone_at, BONE_ANIM_SIZE * bones) || !room.take(bones) {
        return Err("it cannot be read");
    }
    let mut c = Block {
        start: bind.min(bone_at),
        end: (bind + 2 * bones).max(bone_at + BONE_ANIM_SIZE * bones),
        record: vec![Pointer { at: 0x20, to: bind }, Pointer { at: 0x28, to: bone_at }],
        inner: Vec::new(),
        names: Vec::new(),
    };
    let mut take = |at: u64, to: u64, size: u64| -> Result<(), &'static str> {
        if !fits(n, to, size) {
            return Err("it cannot be read");
        }
        (c.start, c.end) = (c.start.min(to), c.end.max(to + size));
        c.inner.push(Pointer { at, to });
        Ok(())
    };
    for j in 0..bones {
        let o = bone_at + BONE_ANIM_SIZE * j;
        if r64(b, o + 0x18) != 0 || r64(b, o + 0x20) != 0 {
            return Err(UNKNOWN);
        }
        c.names.push((o, name_at(b, n, r64(b, o)).ok_or("a bone of it has no name")?));
        let flags = r32(b, o + 0x28);
        let base = r64(b, o + 0x10);
        if base != 0 {
            let has = |f: u32, k: u64| if flags & f != 0 { k } else { 0 };
            take(o + 0x10, base, 4 * (has(BASE_SCALE, 3) + has(BASE_ROTATE, 4) + has(BASE_TRANSLATE, 3)))?;
        }
        let curves = u64::from(b[(o + 0x2e) as usize]);
        if curves == 0 {
            continue;
        }
        let list = r64(b, o + 8);
        if !room.take(curves) {
            return Err("it cannot be read");
        }
        take(o + 8, list, CURVE_SIZE * curves)?;
        for k in 0..curves {
            let v = list + CURVE_SIZE * k;
            let (frames, keys) = curve_sizes(b, v).ok_or(UNKNOWN)?;
            take(v, r64(b, v), frames)?;
            take(v + 8, r64(b, v + 8), keys)?;
        }
    }
    Ok(c)
}

/// Multiplies the root bone's scale in `data`, the copy of `b` from `start` on: its base values, and the curves on it.
fn scale_root(data: &mut [u8], b: &[u8], start: u64, bone: u64, by: [f32; 3]) -> Result<(), &'static str> {
    let mut times = |p: u64, by: f32| {
        let (at, v) = ((p - start) as usize, f32::from_bits(r32(b, p)) * by);
        data[at..at + 4].copy_from_slice(&v.to_le_bytes());
    };
    let flags = r32(b, bone + 0x28);
    let base = r64(b, bone + 0x10);
    if flags & BASE_SCALE == 0 || base == 0 {
        return Err("its root bone has no scale to change");
    }
    for (k, by) in by.into_iter().enumerate() {
        times(base + 4 * k as u64, by); // (the scale is first of the base values)
    }
    let list = r64(b, bone + 8);
    for k in 0..u64::from(b[(bone + 0x2e) as usize]) {
        let c = list + CURVE_SIZE * k;
        let Some(by) = [4, 8, 12].iter().position(|o| *o == r32(b, c + 0x14)).map(|i| by[i]) else { continue };
        let flags = r16(b, c + 0x10);
        if (flags >> 2) & 3 == 0 {
            return Err("its root bone's scale is animated in a way Longshot cannot change");
        }
        // (a key's value is `key * scale + offset`: both multiplied, the value is)
        times(c + 0x24, by);
        times(c + 0x28, by);
        // (and its slope the same way, where that has a scale and an offset of its own; no curves of the game's share
        // keys)
        if flags & SLOPE_SCALE != 0 {
            let keys = r64(b, c + 8);
            times(keys, by);
            times(keys + 4, by);
        }
    }
    let at = (bone + 0x28 - start) as usize;
    data[at..at + 4].copy_from_slice(&(flags & !SCALE_IS_ONE).to_le_bytes());
    Ok(())
}

/// The kinds of animation of a file besides the skeletal ones, by where the header has their dictionary.
const OTHERS: [(u64, &str); 4] = [(0x70, "material"), (0x80, "bone visibility"), (0x90, "shape"), (0xa0, "scene")];

/// The first other kind of animation of that name in the file, whose copy is not made.
fn other_of_name(b: &[u8], n: u64, name: &str) -> Option<&'static str> {
    OTHERS.iter().find_map(|(at, kind)| {
        let dic = r64(b, *at);
        if dic == 0 || !fits(n, dic, 8) {
            return None;
        }
        let count = u64::from(r32(b, dic + 4)).min(4096);
        (1..=count)
            .map(|i| dic + 8 + 16 * i)
            .take_while(|e| fits(n, *e, 16))
            .any(|e| name_at(b, n, r64(b, e + 8)).as_deref() == Some(name))
            .then_some(*kind)
    })
}

/// Whether it is an animation file this reads (a BFRES 10, its skeletal animations inside it), and its size.
fn readable(b: &[u8]) -> Option<u64> {
    if b.len() < 0x100 || &b[..8] != b"FRES    " || (r32(b, 8) >> 16) & 0xff != 10 || r32(b, 0x1c) as usize > b.len() {
        return None;
    }
    let n = u64::from(r32(b, 0x1c));
    if b.len() > DONOR_MAX {
        return None;
    }
    let count = u64::from(r16(b, 0xe2));
    (count <= 4096 && fits(n, r64(b, 0x58), FSKA_SIZE * count)).then_some(n)
}

/// The animation file `Model/<name>.anim.bfres` of the picked clips, and its event file. `donor` gives a game file by
/// its name, or why it cannot; each is asked for once, in the order the picks first name them, and let go before the
/// next. A clip that cannot be copied is left out with a note, never an error: the actors that name it keep the game's.
pub fn make<B: Deref<Target = [u8]>>(
    name: &str,
    picks: &[Pick],
    donor: impl FnMut(&str) -> Result<Donor<B>, String>,
) -> Result<Made, String> {
    make_within(MADE_MAX, name, picks, donor)
}

/// [`make`], of a file of at most `max` bytes.
fn make_within<B: Deref<Target = [u8]>>(
    max: usize,
    name: &str,
    picks: &[Pick],
    mut donor: impl FnMut(&str) -> Result<Donor<B>, String>,
) -> Result<Made, String> {
    let too_large = || format!("its clips take more than {} MB", max >> 20);
    let mut made = Made::default();
    let inside = format!("{name}.anim");
    let mut w = Writer::new(&inside);
    let count = u16::try_from(picks.len()).map_err(|_| "too many clips".to_string())?;
    let array = w.animations(count);
    let mut names: Vec<&str> = Vec::new();
    // (the game finds a clip's events by its name's hash alone)
    let mut hashes: std::collections::HashMap<u32, &str> = std::collections::HashMap::new();
    let mut events = BTreeMap::new();
    let mut header: Option<Vec<u8>> = None;
    let mut done = vec![false; picks.len()];
    // (as many bones and curves as a file of that size holds, which has 48 bytes for each)
    let (room, event_room) = (Room::new(MADE_MAX as u64 / CURVE_SIZE), Room::new(animevents::ROOM));
    for first in 0..picks.len() {
        if done[first] {
            continue;
        }
        let game = picks[first].game.as_str();
        let mine: Vec<&Pick> = picks
            .iter()
            .zip(&mut done)
            .filter(|(p, _)| p.game == game)
            .map(|(p, d)| {
                *d = true;
                p
            })
            .collect();
        let out = |made: &mut Made, p: &Pick, why: &str| {
            made.notes.push(format!("{}'s {} {why}; {} is left out", p.game, p.clip, p.name));
        };
        let file = match donor(game) {
            Ok(f) => f,
            Err(why) => {
                mine.iter().for_each(|p| out(&mut made, p, &format!("cannot be read: {why}")));
                continue;
            }
        };
        let b = &*file.clips;
        let Some(n) = readable(b) else {
            mine.iter().for_each(|p| out(&mut made, p, "is in a file Longshot cannot read"));
            continue;
        };
        let clip_at: std::collections::HashMap<String, u64> = (0..u64::from(r16(b, 0xe2)))
            .map(|i| r64(b, 0x58) + FSKA_SIZE * i)
            .filter_map(|a| Some((name_at(b, n, r64(b, a + 8))?, a)))
            .collect();
        let event_file = file.events.as_ref().map(|e| e.as_deref().map(|e| EventFile::open(e, &event_room)));
        let mut others: Vec<String> = Vec::new();
        for p in mine {
            let Some(&a) = clip_at.get(&p.clip) else {
                let has: Vec<String> = clip_at.keys().cloned().collect();
                out(&mut made, p, &format!("is not a clip it has ({})", like(&has, &p.clip)));
                continue;
            };
            let hash = fnv::hash32(p.name.as_bytes());
            if let Some(other) = hashes.get(&hash) {
                let why = format!(
                    "has a name the game cannot tell from {other}'s (one hash, which events go by): it needs another \"id\""
                );
                out(&mut made, p, &why);
                continue;
            }
            let me = array + FSKA_SIZE as usize * names.len();
            if let Err(why) = copy(&mut w, (b, n), a, me, p, &room) {
                out(&mut made, p, &format!("cannot be copied: {why}"));
                continue;
            }
            if w.len() > max {
                return Err(too_large());
            }
            names.push(&p.name);
            hashes.insert(hash, &p.name);
            if let Some(kind) = other_of_name(b, n, &p.clip) {
                others.push(format!("{} ({kind})", p.clip));
            }
            let found = match &event_file {
                Err(why) => Err(why.as_str()),
                Ok(None) => Ok(None),
                Ok(Some(None)) => Err("its event file is not one Longshot reads"),
                Ok(Some(Some(e))) => e.clip(&p.clip),
            };
            match found {
                Ok(None) => {}
                Ok(Some(e)) => {
                    events.insert(hash, e);
                    if header.is_none() {
                        header = file.events.as_ref().ok().and_then(Option::as_deref).map(<[u8]>::to_vec);
                    }
                }
                Err(why) => made.notes.push(format!("{} has no events: {why}", p.name)),
            }
        }
        if !others.is_empty() {
            made.said.push(format!(
                "of {game}, only the clips are copied, not its other animations of their names: {}",
                listed(&others)
            ));
        }
    }
    if names.is_empty() {
        return Ok(made);
    }
    w.set_animations(names.len() as u16);
    made.events = header.and_then(|h| animevents::write(&h, &events));
    if made.events.is_some() {
        w.embed_empty(EVENTS_FLAG)?;
    }
    // (its names and the table of its pointers come after the clips)
    made.clips = Some(w.finish(&inside, &names)?).filter(|b| b.len() <= max);
    if made.clips.is_none() {
        return Err(too_large());
    }
    Ok(made)
}

/// Copies the clip at `a` of `b` to the record `me` of the file being written.
fn copy(w: &mut Writer, (b, n): (&[u8], u64), a: u64, me: usize, p: &Pick, room: &Room) -> Result<(), &'static str> {
    if &b[a as usize..a as usize + 4] != b"FSKA" {
        return Err(UNKNOWN);
    }
    let path = match r64(b, a + 0x10) {
        0 => String::new(),
        at => name_at(b, n, at).ok_or(UNKNOWN)?,
    };
    let c = block(b, n, a, room)?;
    let mut data = b[c.start as usize..c.end as usize].to_vec();
    if p.root_scale != [1.0; 3] {
        scale_root(&mut data, b, c.start, r64(b, a + 0x28), p.root_scale)?;
    }
    // (kept at its place in 16 bytes, as the game's are at 0 or 8)
    let skew = (c.start % 16) as usize;
    let at = w.alloc(skew + data.len(), 16) + skew;
    w.put(at, &data);
    w.put(me, &b[a as usize..(a + FSKA_SIZE) as usize]);
    let to = |v: u64| at + (v - c.start) as usize;
    w.str(me + 8, &p.name);
    w.str(me + 0x10, &path);
    for q in &c.record {
        w.ptr(me + q.at as usize, to(q.to));
    }
    for q in &c.inner {
        w.ptr(to(q.at), to(q.to));
    }
    for (q, bone) in &c.names {
        w.str(to(*q), bone);
    }
    Ok(())
}

/// Test helpers: a game's animation file and its event file, laid out by hand (the `testkit` feature gives them to
/// other crates' tests).
#[cfg(any(test, feature = "testkit"))]
pub mod testkit {
    use std::collections::BTreeMap;

    use super::{FSKA_SIZE, Writer, animevents, fnv};

    /// The bones of each clip, `Root` with a curve on its scale's x.
    pub const BONES: [&str; 2] = ["Root", "Head"];

    /// `Model/<name>.anim.bfres` of these clips, 10 frames each. The root's scale is 1, 2, 3 and along x goes from 1 to
    /// 1.5, a slope of 0.25 at both ends.
    #[must_use]
    pub fn animation(name: &str, clips: &[&str]) -> Vec<u8> {
        let inside = format!("{name}.anim");
        let mut w = Writer::new(&inside);
        let array = w.animations(clips.len() as u16);
        for (i, clip) in clips.iter().enumerate() {
            let a = array + FSKA_SIZE as usize * i;
            w.put(a, b"FSKA");
            w.str(a + 8, clip);
            w.str(a + 0x10, "");
            let bind = w.alloc(4, 8);
            w.put(bind, &[0xff; 4]);
            w.ptr(a + 0x20, bind);
            let bones = w.alloc(0x38 * BONES.len(), 8);
            w.ptr(a + 0x28, bones);
            w.u32(a + 0x40, 10);
            w.u16(a + 0x4c, BONES.len() as u16);
            for (j, bone) in BONES.iter().enumerate() {
                let o = bones + 0x38 * j;
                w.str(o, bone);
                let base = w.alloc(40, 8);
                let values = [1.0f32, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, 5.0, 6.0, 7.0];
                values.iter().enumerate().for_each(|(k, v)| w.put(base + 4 * k, &v.to_le_bytes()));
                w.ptr(o + 0x10, base);
                w.u32(o + 0x28, 0x38 | 3 << 24 | if j == 0 { 0x40 } else { 0 });
                if j == 0 {
                    scale_curve(&mut w, o);
                }
            }
        }
        w.finish(&inside, clips).unwrap()
    }

    fn scale_curve(w: &mut Writer, bone: usize) {
        let c = w.alloc(0x30, 8);
        w.ptr(bone + 8, c);
        w.put(bone + 0x2e, &[1]);
        let (frames, keys) = (w.alloc(2, 8), w.alloc(16, 8));
        w.put(frames, &[0, 10]);
        w.ptr(c, frames);
        w.ptr(c + 8, keys);
        w.u16(c + 0x10, 0x0806); // (byte frames, 16-bit keys, the slopes' own scale)
        w.u16(c + 0x12, 2);
        w.u32(c + 0x14, 4);
        for (at, v) in [(c + 0x24, 0.01f32), (c + 0x28, 1.0), (keys, 0.001), (keys + 4, 0.05)] {
            w.put(at, &v.to_le_bytes());
        }
        [0u16, 200, 50, 200].iter().enumerate().for_each(|(k, v)| w.u16(keys + 8 + 2 * k, *v));
    }

    /// `AnimationEvent/Animation/<name>.anim.baev` with a footstep in each of these clips.
    #[must_use]
    pub fn events(clips: &[&str]) -> Vec<u8> {
        let of = clips.iter().map(|c| (fnv::hash32(c.as_bytes()), animevents::one_step(c.len() as u32)));
        animevents::write(&animevents::an_empty_file(), &of.collect::<BTreeMap<_, _>>()).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::super::anim_check;
    use super::*;

    fn pick(game: &str, clip: &str, name: &str) -> Pick {
        Pick { game: game.into(), clip: clip.into(), name: name.into(), root_scale: [1.0; 3] }
    }

    fn game(name: &str) -> Result<Donor, String> {
        match name {
            "Boss" => Ok(Donor {
                clips: testkit::animation("Boss", &["Wait", "Run", "Hit"]),
                events: Ok(Some(testkit::events(&["Wait", "Run"]))),
            }),
            "Thief" => Ok(Donor { clips: testkit::animation("Thief", &["Run", "Wait_Long"]), events: Ok(None) }),
            _ => Err(format!("the game has no {name}")),
        }
    }

    /// The root's scale values, the flags of its bone, and the x curve's scale, offset and its slopes' two.
    fn root(b: &[u8], clip: u64) -> ([f32; 3], u32, [f32; 4]) {
        let f = |at: u64| f32::from_bits(r32(b, at));
        let bone = r64(b, r64(b, 0x58) + FSKA_SIZE * clip + 0x28);
        let (base, curve) = (r64(b, bone + 0x10), r64(b, bone + 8));
        let keys = r64(b, curve + 8);
        (
            [f(base), f(base + 4), f(base + 8)],
            r32(b, bone + 0x28),
            [f(curve + 0x24), f(curve + 0x28), f(keys), f(keys + 4)],
        )
    }

    #[test]
    fn clips_of_several_files_are_copied_with_their_events_under_their_names() {
        let mut asked = Vec::new();
        let picks = [pick("Boss", "Run", "M_Moves_Go"), pick("Thief", "Run", "Run"), pick("Boss", "Hit", "M_Moves_Ow")];
        let made = make("M_Moves", &picks, |g| {
            asked.push(g.to_owned());
            game(g)
        })
        .unwrap();
        assert_eq!(asked, ["Boss", "Thief"], "each of the game's files is read once");
        assert_eq!(made.notes, [""; 0]);
        let file = made.clips.unwrap();
        let check = anim_check(&file, None).unwrap();
        // (a file's clips are beside each other, whatever the order they were asked for in)
        assert_eq!(check.names, ["M_Moves_Go", "M_Moves_Ow", "Run"]);
        // (the game takes the name of the event file from the name inside, with its .anim)
        assert_eq!(name_at(&file, file.len() as u64, r64(&file, 0x20)).as_deref(), Some("M_Moves.anim"));
        assert_eq!(r16(&file, 0xec), 1, "the flag that has the game load the events");
        let events = made.events.unwrap();
        let room = Room::new(animevents::ROOM);
        let events = EventFile::open(&events, &room).unwrap();
        let theirs = testkit::events(&["Wait", "Run"]);
        let run = EventFile::open(&theirs, &room).unwrap().clip("Run").unwrap();
        assert!(run.is_some());
        assert_eq!(events.clip("M_Moves_Go").unwrap(), run, "the clip's events, by its new name");
        assert_eq!(events.clip("Run").unwrap(), None, "the other file's clip of that name has none");
        assert_eq!(events.clip("M_Moves_Ow").unwrap(), None);
    }

    #[test]
    fn a_root_scale_multiplies_the_values_and_the_slopes_of_an_animated_scale() {
        let of = |by: [f32; 3]| {
            let picks = [Pick { root_scale: by, ..pick("Boss", "Wait", "Big") }, pick("Boss", "Run", "Run")];
            make("M", &picks, game).unwrap().clips.unwrap()
        };
        let (plain, big) = (of([1.0; 3]), of([2.0, 0.5, 4.0]));
        let (base, flags, curve) = root(&plain, 0);
        assert_eq!((base, flags >> 24, curve), ([1.0, 2.0, 3.0], 3, [0.01, 1.0, 0.001, 0.05]));
        let (base, flags, curve) = root(&big, 0);
        assert_eq!((base, curve), ([2.0, 1.0, 12.0], [0.02, 2.0, 0.002, 0.1]));
        assert_eq!(flags, 0x78, "no more marked as a scale of 1, which the game would skip");
        assert_eq!(root(&big, 1), root(&plain, 1), "the clip beside it is as the game's");
        anim_check(&big, None).unwrap();
    }

    #[test]
    fn what_the_game_has_not_is_left_out_with_a_note() {
        let picks = [
            pick("Boss", "Wait", "M_A"),
            pick("Boss", "Jump", "M_B"),
            pick("Gone", "X", "M_C"),
            pick("Gone", "Y", "Y"),
        ];
        let made = make("M", &picks, game).unwrap();
        assert_eq!(anim_check(&made.clips.unwrap(), None).unwrap().names, ["M_A"]);
        assert_eq!(
            made.notes,
            [
                "Boss's Jump is not a clip it has (it has Hit, Run, Wait); M_B is left out",
                "Gone's X cannot be read: the game has no Gone; M_C is left out",
                "Gone's Y cannot be read: the game has no Gone; Y is left out",
            ]
        );
        let made = make("M", &[pick("Boss", "wait", "M_A")], game).unwrap();
        assert_eq!(made.notes, ["Boss's wait is not a clip it has (it has Wait); M_A is left out"]);
        let none = make("M", &picks[2..], game).unwrap();
        assert_eq!((none.clips, none.events, none.notes.len()), (None, None, 2), "no clip: no file");
    }

    #[test]
    fn clips_without_events_make_no_event_file_and_ask_for_none() {
        let made = make("M", &[pick("Thief", "Run", "Run")], game).unwrap();
        assert_eq!(made.events, None);
        assert_eq!(r16(&made.clips.unwrap(), 0xec), 0, "no flag, or the game would look for the file");
        // (an event file this cannot read: the clip is made, and the log says what it lacks)
        assert_eq!(listed(&["A".to_owned(), "B".to_owned()]), "A, B");
        let many: Vec<String> = (0..500).map(|n| format!("Clip_{n:03}")).collect();
        assert!(listed(&many).ends_with("Clip_198, Clip_199 and 300 more"), "{}", listed(&many));
        for (events, why) in [
            (Ok(Some(Vec::new())), "its event file is not one Longshot reads"),
            (Err("it cannot be read now".to_owned()), "it cannot be read now"),
        ] {
            let broken = |g: &str| game(g).map(|d| Donor { events: events.clone(), ..d });
            let made = make("M", &[pick("Boss", "Run", "Run")], broken).unwrap();
            assert!(made.clips.is_some() && made.events.is_none());
            assert_eq!(made.notes, [format!("Run has no events: {why}")]);
        }
    }

    /// Two names of one hash: the game would give either clip the other's events, whichever of them has some.
    #[test]
    fn a_clip_whose_name_has_anothers_hash_is_left_out() {
        assert_eq!(fnv::hash32(b"costarring"), fnv::hash32(b"liquid"));
        for picks in [
            [pick("Boss", "Wait", "costarring"), pick("Thief", "Run", "liquid")],
            [pick("Thief", "Run", "costarring"), pick("Boss", "Wait", "liquid")],
            [pick("Boss", "Run", "costarring"), pick("Boss", "Wait", "liquid")],
        ] {
            let made = make("M", &picks, game).unwrap();
            assert_eq!(anim_check(&made.clips.unwrap(), None).unwrap().names, ["costarring"]);
            let why = "has a name the game cannot tell from costarring's (one hash, which events go by): it needs another \"id\"";
            let of = format!("{}'s {} {why}; liquid is left out", picks[1].game, picks[1].clip);
            assert_eq!(made.notes, [of]);
        }
    }

    /// The limit is the finished file's, with what is written after its clips.
    #[test]
    fn a_file_past_the_limit_is_not_made() {
        let picks = [pick("Boss", "Wait", "A"), pick("Boss", "Run", "B")];
        let size = make("M", &picks, game).unwrap().clips.unwrap().len();
        assert!(make_within(size, "M", &picks, game).is_ok());
        for max in [size - 1, size / 2, 0] {
            assert!(make_within(max, "M", &picks, game).unwrap_err().starts_with("its clips take more than"));
        }
    }

    /// All the clips of a made file share one room for what is read of them: a small file whose clips list the same
    /// things over and over runs out of it.
    #[test]
    fn the_clips_of_a_file_share_what_there_is_room_for() {
        let of = game("Boss").unwrap();
        let (b, n) = (&of.clips[..], of.clips.len() as u64);
        let a = r64(b, 0x58);
        let entries = u64::from(r16(b, a + 0x4c)) + 1; // (its bones, and the one curve)
        let room = Room::new(2 * entries + 1);
        assert!(block(b, n, a, &room).is_ok() && block(b, n, a, &room).is_ok());
        assert_eq!(block(b, n, a, &room).err(), Some("it cannot be read"));

        let events = of.events.unwrap().unwrap();
        let left = |n| {
            let room = Room::new(n);
            let one = EventFile::open(&events, &room).unwrap().clip("Run").is_ok();
            (one, EventFile::open(&events, &room).unwrap().clip("Run").is_ok())
        };
        let once = (0..).find(|n| left(*n).0).unwrap();
        assert_eq!((left(2 * once - 1), left(2 * once)), ((true, false), (true, true)));
    }

    /// Whatever a file holds, making clips of it ends, and so does reading what is made.
    #[test]
    fn a_damaged_file_is_refused_never_followed() {
        let whole = game("Boss").unwrap();
        let picks = [
            Pick { root_scale: [100.0; 3], ..pick("Boss", "Wait", "A") },
            pick("Boss", "Run", "B"),
            pick("Boss", "Hit", "C"),
        ];
        let with = |clips: Vec<u8>, events: Vec<u8>| {
            let made = make("M", &picks, |_| Ok(Donor { clips: clips.clone(), events: Ok(Some(events.clone())) }));
            if let Ok(Made { clips: Some(b), .. }) = made {
                let _ = anim_check(&b, None);
            }
        };
        let events = whole.events.unwrap().unwrap();
        // (each pointer led to each other place of the file: a scale that is its own curve's pointers too)
        let n = whole.clips.len();
        let pointers = (0..n - 8).step_by(8).filter(|at| (0x100..n as u64).contains(&r64(&whole.clips, *at as u64)));
        for at in pointers {
            for to in (0..n as u64).step_by(8) {
                let mut b = whole.clips.clone();
                b[at..at + 8].copy_from_slice(&to.to_le_bytes());
                with(b, events.clone());
            }
        }
        for at in (0..whole.clips.len()).step_by(4) {
            with(whole.clips[..at].to_vec(), events.clone());
            for v in [0u32, 0xff, 0x7fff_fff0, u32::MAX] {
                let mut b = whole.clips.clone();
                b[at..at + 4].copy_from_slice(&v.to_le_bytes());
                with(b, events.clone());
            }
        }
        for at in (0..events.len() - 3).step_by(4) {
            with(whole.clips.clone(), events[..at].to_vec());
            for v in [0u32, 0xff, 0x7fff_fff0, u32::MAX] {
                let mut e = events.clone();
                e[at..at + 4].copy_from_slice(&v.to_le_bytes());
                with(whole.clips.clone(), e);
            }
        }
    }
}
