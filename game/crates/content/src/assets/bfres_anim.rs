//! The motion in the game's files (BFRES 10.4) read back for the asset catalog (`mod catalog`): the clips of an
//! animation file (`Model/<name>.anim.bfres`, FSKA) and the camera moves of a camera file
//! (`CameraAnimation/<scene>.camera.bfres`, FSCN). Read on the player's PC from their own game, to look at in Blender and
//! to build on: never shipped. `mod anim` writes a mod's own clips in the same layout (modtool's `anim.rs`).
//!
//! - The header: +0x58 FSKA array (0x50 each), their count at +0xE2; +0x98 FSCN array (0x60 each), their count at +0xEA;
//!   +0xB8 the files inside (0x10 each: where, and a 32-bit size) with their names' dictionary at +0xC0, their count at
//!   +0xEC.
//! - FSKA: +0x04 flags (bit 2 looping), +0x08 name, +0x28 bones (0x38 each), +0x40 its last frame, +0x4C bone count.
//! - A bone: +0x00 name, +0x08 curves, +0x10 its values at the start (scale 3, turn 4, move 3; each part only when bit
//!   3, 4 or 5 of the flags has it), +0x28 flags (bit 20: its turn is a quaternion, else Euler angles x, y, z and a 1),
//!   +0x2E curve count.
//! - A curve (0x30): +0x00 frames, +0x08 keys, +0x10 flags, +0x12 key count, +0x14 which value it is (a byte offset:
//!   scale 0x04, move 0x10, turn 0x20), +0x20 the frames' scale, +0x24 the values' scale, +0x28 their offset.
//!   Flags: bits 0-1 the frames' type (0 f32, 1 u16 in 1/32 frames, 2 u8 in frames), bits 2-3 the keys' (0 f32, 1 u16,
//!   2 u8), bit 7 quaternions (four f32 a key, no slope), bit 10 the frames are times the frames' scale instead.
//!   A key is a value and its slope a frame, mixed by Hermite's curve; bit 11: the slopes' own scale and offset, two f32,
//!   are before the first key ([`super::SLOPE_SCALE`]; all of the game's packed curves have it, none of its f32 ones).
//!   Two keys at one frame have one value and two slopes: a corner.
//! - FSCN: +0x08 name, +0x18 its cameras (FCAM, 0x40 each), +0x5A their count.
//! - FCAM: +0x04 flags (bit 2 looping, bit 8 turned by angles, else aimed at a point), +0x10 curves, +0x18 the values at
//!   the start (11 f32: near, far, aspect, field of view in radians from top to bottom, place x y z, turn or aim x y z,
//!   roll), +0x30 its last frame, +0x3A curve count. A curve's offset is its value's in that list.
//! - A file inside named `<name>.recb` is a camera with its views in a list: its name (0x40 bytes), a view count, the last
//!   frame, 0, then each view (0x28 bytes from +0x4C): 0, its frame, field of view in degrees, place, aim, roll in
//!   degrees.

use super::bfres::{Bone, Rotation, r16, r32, r64};
use super::bfres_read::euler_quat;
use super::{BONE_ANIM_SIZE, CURVE_SIZE, FSKA_SIZE, SLOPE_SCALE, curve_sizes, fits, name_at};
use crate::room::Room;

const FSCN_SIZE: u64 = 0x60;
const FCAM_SIZE: u64 = 0x40;
const VIEW_AT: u64 = 0x4C;
const VIEW_SIZE: u64 = 0x28;
/// The frames the game plays in a second.
pub const FPS: f32 = 60.0;
/// The most frames a clip or a camera move is read with (18 minutes): one with more is a damaged file's.
pub const FRAMES_MAX: u32 = 65_535;
/// The most clips or cameras a file is read with.
const COUNT_MAX: u64 = 4096;

/// Why a motion could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MotionError {
    /// Not a BFRES 10, or one whose size is past its end.
    #[error("not a file of the game's this reads (a BFRES 10)")]
    NotBfres,
    /// A list of it lies past the file's end.
    #[error("{0} lie past the file's end")]
    PastEnd(&'static str),
    /// A record that is not what its place says.
    #[error("{0}")]
    Damaged(String),
}

type Result<T> = std::result::Result<T, MotionError>;

/// Each entry of a file by its name (`#` and its place for one that has none), read, or why it could not be: a bad one
/// takes no other with it.
pub type Each<T> = Vec<(String, Result<T>)>;

fn damaged<T>(why: impl Into<String>) -> Result<T> {
    Err(MotionError::Damaged(why.into()))
}

fn f32_at(b: &[u8], at: u64) -> f32 {
    f32::from_bits(r32(b, at))
}

/// A file opened: its bytes to the size its header says.
struct File<'a> {
    b: &'a [u8],
}

impl<'a> File<'a> {
    fn open(b: &'a [u8]) -> Result<Self> {
        let size = r32(b, 0x1C) as usize;
        if b.len() < 0x100 || &b[..8] != b"FRES    " || (r32(b, 8) >> 16) & 0xFF != 10 || r16(b, 0xC) != 0xFEFF {
            return Err(MotionError::NotBfres);
        }
        match b.get(..size) {
            Some(b) if size >= 0x100 => Ok(Self { b }),
            _ => Err(MotionError::NotBfres),
        }
    }

    fn fits(&self, at: u64, k: u64) -> bool {
        fits(self.b.len() as u64, at, k)
    }

    /// `count` records of `size` bytes from the pointer at `at`: where they start.
    fn list(&self, at: u64, count: u64, size: u64, what: &'static str) -> Result<u64> {
        let p = r64(self.b, at);
        if count == 0 || (count <= COUNT_MAX && self.fits(p, size * count)) {
            Ok(p)
        } else {
            Err(MotionError::PastEnd(what))
        }
    }

    fn magic(&self, at: u64, magic: &[u8; 4]) -> bool {
        usize::try_from(at).ok().and_then(|a| self.b.get(a..)?.get(..4)).is_some_and(|m| m == magic)
    }

    /// The name a pointer at `at` gives (its u16 length, its bytes).
    fn name(&self, at: u64) -> Option<String> {
        name_at(self.b, self.b.len() as u64, r64(self.b, at))
    }

    /// `n` curves from the pointer at `at`, each with the offset of the value it moves. `keys` is how many more keys are
    /// read: a damaged file may have every curve name the same bytes.
    fn curves(&self, at: u64, n: u64, keys: &mut usize) -> Result<Vec<(u32, Curve)>> {
        let from = self.list(at, n, CURVE_SIZE, "a motion's curves")?;
        (0..n).map(|i| self.curve(from + CURVE_SIZE * i, keys)).collect()
    }

    fn curve(&self, c: u64, keys: &mut usize) -> Result<(u32, Curve)> {
        let b = self.b;
        let (flags, n) = (r16(b, c + 0x10), u64::from(r16(b, c + 0x12)));
        let (frames, values) = (r64(b, c), r64(b, c + 8));
        let (frame_kind, key_kind, turns) = (flags & 3, (flags >> 2) & 3, flags & 0x80 != 0);
        let sizes = curve_sizes(b, c).filter(|_| n > 0 && (!turns || key_kind == 0) && flags & 0x70 == 0);
        let Some((frames_size, keys_size)) = sizes else {
            return damaged(format!("a curve of a kind not read ({flags:#06x}, {n} keys)"));
        };
        *keys = match keys.checked_sub(n as usize) {
            Some(left) => left,
            None => return damaged("its curves have more keys than the file has room for"),
        };
        if !self.fits(frames, frames_size) || !self.fits(values, keys_size) {
            return Err(MotionError::PastEnd("a curve's keys"));
        }
        let own_slopes = flags & SLOPE_SCALE != 0;
        let head = if own_slopes { 8 } else { 0 };
        let number = |kind: u32, at: u64, i: u64| match kind {
            0 => f32_at(b, at + 4 * i),
            1 => r16(b, at + 2 * i) as f32,
            _ => f32::from(b[(at + i) as usize]),
        };
        let step = match (flags & 0x400 != 0, frame_kind) {
            (true, _) => f32_at(b, c + 0x20),
            (false, 1) => 1.0 / 32.0,
            (false, _) => 1.0,
        };
        let at: Vec<f32> = (0..n).map(|i| number(frame_kind, frames, i) * step).collect();
        if at.iter().any(|f| !f.is_finite()) || at.windows(2).any(|w| w[1] < w[0]) {
            return damaged("a curve whose frames go back");
        }
        let keys = if turns {
            Keys::Turns((0..n).map(|i| [0, 4, 8, 12].map(|k| f32_at(b, values + head + 16 * i + k))).collect())
        } else {
            // (an f32 key is the value itself: the game's have 0 for the scale)
            let (scale, offset) = if key_kind == 0 { (1.0, 0.0) } else { (f32_at(b, c + 0x24), f32_at(b, c + 0x28)) };
            let (slope_scale, slope_offset) =
                if own_slopes { (f32_at(b, values), f32_at(b, values + 4)) } else { (scale, 0.0) };
            let key = |i: u64| {
                let (v, s) = (number(key_kind, values + head, 2 * i), number(key_kind, values + head, 2 * i + 1));
                [v * scale + offset, s * slope_scale + slope_offset]
            };
            Keys::Values((0..n).map(key).collect())
        };
        let finite = match &keys {
            Keys::Turns(q) => q.iter().flatten().all(|v| v.is_finite()),
            Keys::Values(v) => v.iter().flatten().all(|v| v.is_finite()),
        };
        if !finite {
            return damaged("a curve with a key that is no number");
        }
        Ok((r32(b, c + 0x14), Curve { at, keys }))
    }
}

/// A curve's keys.
#[derive(Debug, Clone, PartialEq)]
enum Keys {
    /// A value and its slope a frame.
    Values(Vec<[f32; 2]>),
    /// A turn (x, y, z, w).
    Turns(Vec<[f32; 4]>),
}

/// One value over the frames, or a turn's four.
#[derive(Debug, Clone, PartialEq)]
struct Curve {
    /// Each key's frame, never going back.
    at: Vec<f32>,
    keys: Keys,
}

impl Curve {
    /// The key at or before `frame` and how far it is to the next: (key, share of the way, frames between).
    fn place(&self, frame: f32) -> (usize, f32, f32) {
        let last = self.at.len() - 1;
        let i = self.at.partition_point(|&f| f <= frame);
        if i == 0 || i > last {
            return (if i == 0 { 0 } else { last }, 0.0, 0.0);
        }
        let between = self.at[i] - self.at[i - 1];
        (i - 1, (frame - self.at[i - 1]) / between, between)
    }

    fn value(&self, frame: f32) -> f32 {
        let Keys::Values(v) = &self.keys else { return 0.0 };
        let (i, t, d) = self.place(frame);
        let [a, slope_a] = v[i];
        if d <= 0.0 {
            return a;
        }
        let [z, slope_z] = v[i + 1];
        let (t2, t3) = (t * t, t * t * t);
        a * (2.0 * t3 - 3.0 * t2 + 1.0)
            + slope_a * d * (t3 - 2.0 * t2 + t)
            + z * (3.0 * t2 - 2.0 * t3)
            + slope_z * d * (t3 - t2)
    }

    fn turn(&self, frame: f32) -> [f32; 4] {
        let Keys::Turns(q) = &self.keys else { return [0.0, 0.0, 0.0, 1.0] };
        let (i, t, d) = self.place(frame);
        if d <= 0.0 { unit(q[i]) } else { mix(q[i], q[i + 1], t) }
    }
}

fn unit(q: [f32; 4]) -> [f32; 4] {
    let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if n > 1e-6 && n.is_finite() { q.map(|v| v / n) } else { [0.0, 0.0, 0.0, 1.0] }
}

/// The turn a share `t` of the way from `a` to `z`, the short way round.
fn mix(a: [f32; 4], z: [f32; 4], t: f32) -> [f32; 4] {
    let (a, z) = (unit(a), unit(z));
    let dot: f32 = a.iter().zip(&z).map(|(x, y)| x * y).sum();
    let (z, dot) = if dot < 0.0 { (z.map(|v| -v), -dot) } else { (z, dot) };
    let (ka, kz) = if dot > 0.9995 {
        (1.0 - t, t)
    } else {
        let angle = dot.acos();
        (((1.0 - t) * angle).sin() / angle.sin(), (t * angle).sin() / angle.sin())
    };
    unit([0, 1, 2, 3].map(|k| a[k] * ka + z[k] * kz))
}

/// A bone's place at a frame, beside its parent's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Its scale.
    pub scale: [f32; 3],
    /// Its turn: a unit quaternion x, y, z, w.
    pub turn: [f32; 4],
    /// Where it is.
    pub at: [f32; 3],
}

impl Pose {
    /// A bone's rest pose.
    #[must_use]
    pub fn rest(bone: &Bone) -> Self {
        let turn = match bone.rotation {
            Rotation::Euler(e) => euler_quat(e),
            Rotation::Quaternion(q) => q,
        };
        Self { scale: bone.scale, turn: unit(turn), at: bone.translation }
    }
}

/// A part of a bone's motion: three values, each at the start and maybe on a curve.
#[derive(Debug, Clone, Default, PartialEq)]
struct Part {
    start: Option<[f32; 3]>,
    curves: [Option<Curve>; 3],
}

impl Part {
    fn moves(&self) -> bool {
        self.curves.iter().any(Option::is_some)
    }

    fn at(&self, frame: f32, rest: [f32; 3]) -> [f32; 3] {
        let start = self.start.unwrap_or(rest);
        [0, 1, 2].map(|k| self.curves[k].as_ref().map_or(start[k], |c| c.value(frame)))
    }
}

/// How a bone turns in a clip.
#[derive(Debug, Clone, PartialEq)]
enum Turn {
    /// By angles, x then y then z, in radians.
    Angles(Part),
    /// By a quaternion.
    Quaternion(Option<[f32; 4]>, Option<Curve>),
}

/// A bone's motion in a clip.
#[derive(Debug, Clone, PartialEq)]
pub struct BoneMotion {
    /// The bone's name.
    pub bone: String,
    scale: Part,
    turn: Turn,
    at: Part,
}

impl BoneMotion {
    /// Whether the clip gives its scale, its turn, its place: a part it does not give stays at rest.
    #[must_use]
    pub fn gives(&self) -> [bool; 3] {
        let part = |p: &Part| p.start.is_some() || p.moves();
        let turn = match &self.turn {
            Turn::Angles(p) => part(p),
            Turn::Quaternion(start, curve) => start.is_some() || curve.is_some(),
        };
        [part(&self.scale), turn, part(&self.at)]
    }

    /// Whether its scale, its turn, its place change during the clip.
    #[must_use]
    pub fn moves(&self) -> [bool; 3] {
        let turn = match &self.turn {
            Turn::Angles(p) => p.moves(),
            Turn::Quaternion(_, curve) => curve.is_some(),
        };
        [self.scale.moves(), turn, self.at.moves()]
    }

    /// Its pose at `frame`, `rest` for what the clip does not give.
    #[must_use]
    pub fn pose(&self, frame: f32, rest: Pose) -> Pose {
        let turn = match &self.turn {
            // (angles the clip gives in part have 0 for the others: the rest pose may be a quaternion's)
            Turn::Angles(p) if p.start.is_some() || p.moves() => unit(euler_quat(p.at(frame, [0.0; 3]))),
            Turn::Angles(_) => rest.turn,
            Turn::Quaternion(start, curve) => match (curve, start) {
                (Some(c), _) => c.turn(frame),
                (None, Some(q)) => unit(*q),
                (None, None) => rest.turn,
            },
        };
        Pose { scale: self.scale.at(frame, rest.scale), turn, at: self.at.at(frame, rest.at) }
    }
}

/// A clip as the list shows it: read from its record alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipHead {
    /// Its name.
    pub name: String,
    /// Its last frame (it has one more).
    pub frames: u32,
    /// Whether it loops.
    pub looping: bool,
    /// How many bones it moves or holds.
    pub bones: u32,
}

/// A clip read whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Its record.
    pub head: ClipHead,
    /// Its bones' motions.
    pub bones: Vec<BoneMotion>,
}

/// The name of the record at `a`, number `i` of its list, or `#` and that number.
fn named(f: &File<'_>, a: u64, i: u64) -> String {
    f.name(a + 8).unwrap_or_else(|| format!("#{i}"))
}

fn clip_head(f: &File<'_>, a: u64) -> Result<ClipHead> {
    let name = if f.magic(a, b"FSKA") { f.name(a + 8) } else { None };
    let Some(name) = name else { return damaged("a clip that is not one, or without a name") };
    let frames = r32(f.b, a + 0x40);
    if frames > FRAMES_MAX {
        return damaged(format!("the clip {name} has {frames} frames"));
    }
    Ok(ClipHead { name, frames, looping: r32(f.b, a + 4) & 4 != 0, bones: r16(f.b, a + 0x4C) })
}

/// The clips of an animation file, in its order (none: a file with no clip).
pub fn clips(b: &[u8]) -> Result<Each<ClipHead>> {
    let f = File::open(b)?;
    let n = u64::from(r16(b, 0xE2));
    let from = f.list(0x58, n, FSKA_SIZE, "its clips")?;
    Ok((0..n).map(|i| (i, from + FSKA_SIZE * i)).map(|(i, a)| (named(&f, a, i), clip_head(&f, a))).collect())
}

/// The clip `name` of an animation file, read whole.
pub fn clip(b: &[u8], name: &str) -> Result<Clip> {
    let f = File::open(b)?;
    let b = f.b;
    let n = u64::from(r16(b, 0xE2));
    let from = f.list(0x58, n, FSKA_SIZE, "its clips")?;
    let record = (0..n).map(|i| from + FSKA_SIZE * i).find(|&a| f.name(a + 8).is_some_and(|x| x == name));
    let Some(a) = record else { return damaged(format!("the file has no clip {name}")) };
    let head = clip_head(&f, a)?;
    let nb = u64::from(head.bones);
    let bones_at = f.list(a + 0x28, nb, BONE_ANIM_SIZE, "a clip's bones")?;
    // (each key takes at least three bytes of the file)
    let mut keys = b.len();
    let mut bones = Vec::with_capacity(nb as usize);
    for p in (0..nb).map(|j| bones_at + BONE_ANIM_SIZE * j) {
        let Some(bone) = f.name(p) else { return damaged(format!("a bone of the clip {name} has no name")) };
        let flags = r32(b, p + 0x28);
        let quaternion = flags >> 20 & 1 == 1;
        let has = [flags >> 3 & 1 == 1, flags >> 4 & 1 == 1, flags >> 5 & 1 == 1];
        let values = u64::from(has[0]) * 3 + u64::from(has[1]) * 4 + u64::from(has[2]) * 3;
        let mut at = r64(b, p + 0x10);
        if values > 0 && !f.fits(at, 4 * values) {
            return Err(MotionError::PastEnd("a bone's values"));
        }
        let mut three = |have: bool, step: u64| {
            have.then(|| {
                let v = [0, 4, 8].map(|k| f32_at(b, at + k));
                at += step;
                v
            })
        };
        let scale = three(has[0], 12);
        let turn_at = r64(b, p + 0x10) + if has[0] { 12 } else { 0 };
        let angles = three(has[1], 16);
        let place = three(has[2], 12);
        let start = has[1].then(|| [0, 4, 8, 12].map(|k| f32_at(b, turn_at + k)));
        let whole = scale.iter().chain(&place).flatten().chain(start.iter().flatten()).all(|v| v.is_finite());
        if !whole {
            return damaged(format!("the bone {bone} of the clip {name} starts from no number"));
        }
        let part = |start| Part { start, curves: [None, None, None] };
        let (mut scale, mut angles, mut place, mut turns) = (part(scale), part(angles), part(place), None);
        for (offset, c) in f.curves(p + 8, u64::from(b[(p + 0x2E) as usize]), &mut keys)? {
            let is_turn = matches!(c.keys, Keys::Turns(_));
            let slot = match (offset, is_turn) {
                (0x20, true) if quaternion => &mut turns,
                (0x04 | 0x08 | 0x0C, false) => &mut scale.curves[offset as usize / 4 - 1],
                (0x10 | 0x14 | 0x18, false) => &mut place.curves[offset as usize / 4 - 4],
                (0x20 | 0x24 | 0x28, false) if !quaternion => &mut angles.curves[offset as usize / 4 - 8],
                _ => {
                    return damaged(format!(
                        "the bone {bone} of the clip {name} has a curve of no value ({offset:#x})"
                    ));
                }
            };
            *slot = Some(c);
        }
        let turn = if quaternion { Turn::Quaternion(start, turns) } else { Turn::Angles(angles) };
        bones.push(BoneMotion { bone, scale, turn, at: place });
    }
    Ok(Clip { head, bones })
}

/// A camera at a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Where it is.
    pub eye: [f32; 3],
    /// How it is turned: it looks along -z, its top is +y (as glTF's cameras).
    pub turn: [f32; 4],
    /// Its field of view from top to bottom, in radians.
    pub fov: f32,
}

/// A camera move of the game's.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraMove {
    /// Its name in its file, without what the file adds (`.camera`, `.recb`).
    pub name: String,
    /// Its last frame (0: a view that does not move).
    pub frames: u32,
    /// Its width over its height.
    pub aspect: f32,
    /// The nearest and the farthest it draws, when the file says.
    pub depth: Option<[f32; 2]>,
    how: How,
}

#[derive(Debug, Clone, PartialEq)]
enum How {
    /// Values on curves: field of view, place, turn or aim, roll. `turned`: by angles.
    Curves { start: [f32; 8], curves: Box<[Option<Curve>; 8]>, turned: bool },
    /// Views in a list: frame, field of view, place, aim, roll, in radians.
    Views(Vec<(f32, [f32; 8])>),
}

/// The turn of a camera at `eye` that looks at `aim`, rolled by `roll` about the way it looks.
fn aimed(eye: [f32; 3], aim: [f32; 3], roll: f32) -> [f32; 4] {
    let [x, y, z] = [0, 1, 2].map(|k| aim[k] - eye[k]);
    let flat = x.hypot(z);
    if flat < 1e-6 && y.abs() < 1e-6 {
        return angles_turn([0.0, 0.0, roll]);
    }
    let yaw = if flat < 1e-6 { 0.0 } else { (-x).atan2(-z) };
    angles_turn([y.atan2(flat), yaw, roll])
}

/// A camera's angles as a turn: about y, then x, then z (its own axes).
fn angles_turn([x, y, z]: [f32; 3]) -> [f32; 4] {
    let ((sx, cx), (sy, cy), (sz, cz)) = ((x / 2.0).sin_cos(), (y / 2.0).sin_cos(), (z / 2.0).sin_cos());
    unit([
        cy * sx * cz + sy * cx * sz,
        sy * cx * cz - cy * sx * sz,
        cy * cx * sz - sy * sx * cz,
        cy * cx * cz + sy * sx * sz,
    ])
}

impl CameraMove {
    /// The camera at `frame`.
    #[must_use]
    pub fn view(&self, frame: f32) -> View {
        let (v, turned) = match &self.how {
            How::Curves { start, curves, turned } => {
                let mut v = *start;
                for (v, c) in v.iter_mut().zip(curves.iter()) {
                    if let Some(c) = c {
                        *v = c.value(frame);
                    }
                }
                (v, *turned)
            }
            How::Views(views) => {
                let i = views.partition_point(|(f, _)| *f <= frame).clamp(1, views.len());
                let (f0, a) = views[i - 1];
                let (f1, z) = views[i.min(views.len() - 1)];
                let t = if f1 > f0 { ((frame - f0) / (f1 - f0)).clamp(0.0, 1.0) } else { 0.0 };
                (std::array::from_fn(|k| a[k] + (z[k] - a[k]) * t), false)
            }
        };
        let [fov, ex, ey, ez, x, y, z, roll] = v;
        let eye = [ex, ey, ez];
        // (a camera turned by angles has its roll in the third of them)
        let turn = if turned { angles_turn([x, y, z]) } else { aimed(eye, [x, y, z], roll) };
        View { eye, turn, fov }
    }

    /// Whether it is a list of views, mixed in a line between two: how the game goes from one to the next is not known.
    #[must_use]
    pub fn is_list(&self) -> bool {
        matches!(self.how, How::Views(_))
    }
}

/// The camera moves of a camera file: its scenes' cameras, then its lists of views. A scene's and a list's may have the
/// same name: [`CameraMove::is_list`] tells them apart.
pub fn cameras(b: &[u8]) -> Result<Each<CameraMove>> {
    let f = File::open(b)?;
    let b = f.b;
    let mut out = Vec::new();
    let mut keys = b.len();
    // (scenes that all name the same cameras ask for no more of them than the file has bytes for)
    let room = Room::new(b.len() as u64 / FCAM_SIZE);
    let n = u64::from(r16(b, 0xEA));
    let scenes = f.list(0x98, n, FSCN_SIZE, "its scenes")?;
    for (i, a) in (0..n).map(|i| (i, scenes + FSCN_SIZE * i)) {
        let name = named(&f, a, i);
        let name = name.strip_suffix(".camera").unwrap_or(&name).to_owned();
        let count = u64::from(r16(b, a + 0x5A));
        let from = if f.magic(a, b"FSCN") && f.name(a + 8).is_some() {
            f.list(a + 0x18, count, FCAM_SIZE, "a scene's cameras")
        } else {
            damaged("a scene that is not one, or without a name")
        };
        let from = match from {
            Ok(_) if !room.take(count) => damaged("its scenes have more cameras than the file has room for"),
            from => from,
        };
        let from = match from {
            Ok(from) => from,
            Err(why) => {
                out.push((name, Err(why)));
                continue;
            }
        };
        for k in 0..count {
            // (a second camera of one scene, which none of the game's has, is told apart by its number)
            let name = if k == 0 { name.clone() } else { format!("{name}.{}", k + 1) };
            let read = camera(&f, from + FCAM_SIZE * k, name.clone(), &mut keys);
            out.push((name, read));
        }
    }
    let n = u64::from(r16(b, 0xEC));
    let files = f.list(0xB8, n, 0x10, "the files inside it")?;
    let names = r64(b, 0xC0);
    if n > 0 && !f.fits(names, 8 + 0x10 * (n + 1)) {
        return Err(MotionError::PastEnd("its files' names"));
    }
    for i in 0..n {
        // (the dictionary's first node is its root)
        let Some(file) = f.name(names + 8 + 0x10 * (i + 1) + 8) else {
            out.push((format!("file #{i}"), damaged("a file inside it without a name: maybe a list of views")));
            continue;
        };
        let Some(name) = file.strip_suffix(".recb") else { continue };
        let (at, size) = (r64(b, files + 0x10 * i), u64::from(r32(b, files + 0x10 * i + 8)));
        let read = if f.fits(at, size) {
            views(&b[at as usize..(at + size) as usize], name.to_owned(), &mut keys)
        } else {
            Err(MotionError::PastEnd("a list of views"))
        };
        out.push((name.to_owned(), read));
    }
    Ok(out)
}

fn frames_ok(name: &str, frames: u32) -> Result<u32> {
    if frames > FRAMES_MAX { damaged(format!("the camera {name} has {frames} frames")) } else { Ok(frames) }
}

fn fov_ok(name: &str, fov: f32) -> Result<()> {
    let ok = fov.is_finite() && fov > 0.0 && fov < std::f32::consts::PI;
    if ok { Ok(()) } else { damaged(format!("the camera {name} has a field of view of {fov} radians")) }
}

fn camera(f: &File<'_>, c: u64, name: String, keys: &mut usize) -> Result<CameraMove> {
    let b = f.b;
    if !f.magic(c, b"FCAM") {
        return damaged(format!("a camera of the scene {name} is not one"));
    }
    let values = f.list(c + 0x18, 11, 4, "a camera's values")?;
    let v: [f32; 11] = std::array::from_fn(|k| f32_at(b, values + 4 * k as u64));
    if v.iter().any(|v| !v.is_finite()) {
        return damaged(format!("the camera {name} starts from no number"));
    }
    fov_ok(&name, v[3])?;
    let mut curves: [Option<Curve>; 8] = std::array::from_fn(|_| None);
    for (offset, curve) in f.curves(c + 0x10, u64::from(b[(c + 0x3A) as usize]), keys)? {
        let k = offset as usize / 4;
        if !offset.is_multiple_of(4) || k > 10 || matches!(curve.keys, Keys::Turns(_)) {
            return damaged(format!("the camera {name} has a curve of no value ({offset:#x})"));
        }
        // (near, far and aspect are not followed: of the game's 1,290 cameras one moves its near)
        if k >= 3 {
            curves[k - 3] = Some(curve);
        }
    }
    let start = std::array::from_fn(|k| v[k + 3]);
    Ok(CameraMove {
        frames: frames_ok(&name, r32(b, c + 0x30))?,
        aspect: if v[2] > 0.0 { v[2] } else { 16.0 / 9.0 },
        depth: (v[0] > 0.0 && v[1] > v[0]).then_some([v[0], v[1]]),
        how: How::Curves { start, curves: Box::new(curves), turned: r32(b, c + 4) & 0x100 != 0 },
        name,
    })
}

fn views(b: &[u8], name: String, keys: &mut usize) -> Result<CameraMove> {
    let n = u64::from(r32(b, 0x40));
    if n == 0 || n > COUNT_MAX || (b.len() as u64) < VIEW_AT + VIEW_SIZE * n || *keys < n as usize {
        return damaged(format!("the list of views {name} is not as long as it says"));
    }
    *keys -= n as usize;
    let mut out: Vec<(f32, [f32; 8])> = Vec::with_capacity(n as usize);
    for at in (0..n).map(|i| VIEW_AT + VIEW_SIZE * i) {
        let v: [f32; 9] = std::array::from_fn(|k| f32_at(b, at + 4 + 4 * k as u64));
        let [frame, fov, ex, ey, ez, x, y, z, roll] = v;
        if v.iter().any(|v| !v.is_finite()) || out.last().is_some_and(|(f, _)| *f > frame) || frame < 0.0 {
            return damaged(format!("the list of views {name} has one that is no view"));
        }
        fov_ok(&name, fov.to_radians())?;
        out.push((frame, [fov.to_radians(), ex, ey, ez, x, y, z, roll.to_radians()]));
    }
    let last = out.last().map_or(0.0, |(f, _)| f.ceil());
    Ok(CameraMove {
        frames: frames_ok(&name, last as u32)?,
        name,
        aspect: 16.0 / 9.0,
        depth: None,
        how: How::Views(out),
    })
}

/// Made-up files for the tests, here and in modtool's (the `testkit` feature): nothing of the game's in them.
#[cfg(any(test, feature = "testkit"))]
pub mod make {
    /// A file being made: its bytes and where names go.
    struct Out {
        b: Vec<u8>,
        names: Vec<(usize, &'static str)>,
    }

    impl Out {
        fn new() -> Self {
            let mut o = Self { b: vec![0; 0xF0], names: vec![] };
            o.put(0, b"FRES    ");
            o.put(8, &0x000A_0400u32.to_le_bytes());
            o.put(0xC, &[0xFF, 0xFE]);
            o
        }
        fn room(&mut self, k: usize) -> usize {
            let at = self.b.len().next_multiple_of(8);
            self.b.resize(at + k, 0);
            at
        }
        fn put(&mut self, at: usize, v: &[u8]) {
            self.b[at..at + v.len()].copy_from_slice(v);
        }
        fn floats(&mut self, v: &[f32]) -> usize {
            let at = self.room(4 * v.len());
            self.put(at, &bytes(v));
            at
        }
        fn pointer(&mut self, at: usize, to: usize) {
            self.put(at, &(to as u64).to_le_bytes());
        }
        /// A curve's record at `h`: its flags, which value, its keys' count, frames and values, its scales.
        fn curve(&mut self, h: usize, (flags, value, n): (u16, u32, u16), frames: &[u8], keys: &[u8], s: [f32; 3]) {
            for (at, bytes) in [(h, frames), (h + 8, keys)] {
                let to = self.room(bytes.len());
                self.put(to, bytes);
                self.pointer(at, to);
            }
            self.put(h + 0x10, &flags.to_le_bytes());
            self.put(h + 0x12, &n.to_le_bytes());
            self.put(h + 0x14, &value.to_le_bytes());
            self.put(h + 0x20, &bytes(&s));
        }
        fn done(mut self) -> Vec<u8> {
            for (at, name) in std::mem::take(&mut self.names) {
                let to = self.room(name.len() + 3);
                self.put(to, &(name.len() as u16).to_le_bytes());
                self.put(to + 2, name.as_bytes());
                self.pointer(at, to);
            }
            let n = self.b.len() as u32;
            self.put(0x1C, &n.to_le_bytes());
            self.b
        }
    }

    fn bytes(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// An animation file of one clip, `Wave`, 40 frames, of three bones: `Root` goes 0.4 m along x and back in u8 keys
    /// with a corner at frame 20, and up in u8 keys whose slopes have the values' scale; `Arm` turns about y by u16 keys
    /// at frames told by their scale, and about x by f32 keys whose slopes have a scale of their own; `Hand` turns by
    /// quaternions, a quarter about x.
    #[must_use]
    pub fn clip() -> Vec<u8> {
        let mut o = Out::new();
        let a = o.room(0x50);
        o.pointer(0x58, a);
        o.put(0xE2, &[1]);
        o.put(a, b"FSKA");
        o.put(a + 4, &0x1204u32.to_le_bytes());
        o.names.push((a + 8, "Wave"));
        o.put(a + 0x40, &[40]);
        o.put(a + 0x4C, &[3]);
        let bones = o.room(3 * 0x38);
        o.pointer(a + 0x28, bones);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let words = |v: &[u16]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        // (packed keys: the slopes' scale and offset, then each key's value and slope)
        let slide = [bytes(&[0.01, -0.02]), vec![0, 4, 200, 4, 200, 0, 0, 0]].concat();
        let swing = [bytes(&[0.0, 0.0]), words(&[0, 0, 1000, 0])].concat();
        let turn = bytes(&[0.0, 0.0, 0.0, 1.0, half, 0.0, 0.0, half]);
        // (no scale of the slopes' own: a slope of 2 is 2 * 0.005 a frame; and f32 keys after one: 0.5 all along)
        let rise = vec![0, 2, 80, 2];
        let nod = bytes(&[0.01, 0.0, 0.5, 0.0, 0.5, 0.0]);
        type Made = ((u16, u32, u16), Vec<u8>, Vec<u8>, [f32; 3]);
        let parts: [(&'static str, u32, &[f32], Vec<Made>); 3] = [
            (
                "Root",
                0x38,
                &[1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0],
                vec![
                    ((0x480A, 0x10, 4), vec![0, 20, 20, 40], slide, [0.0, 0.002, 0.0]),
                    ((0x400A, 0x14, 2), vec![0, 40], rise, [0.0, 0.005, 1.0]),
                ],
            ),
            (
                "Arm",
                0x10,
                &[0.5, 0.0, 0.0, 1.0],
                vec![
                    ((0x4C05, 0x24, 2), words(&[0, 640]), swing, [0.0625, 0.001, -0.5]),
                    ((0x4802, 0x20, 2), vec![0, 40], nod, [0.0; 3]),
                ],
            ),
            (
                "Hand",
                0x30 | 1 << 20,
                &[0.0, 0.0, 0.0, 1.0, 0.0, 0.25, 0.0],
                vec![((0x4082, 0x20, 2), vec![0, 40], turn, [0.0; 3])],
            ),
        ];
        for (i, (name, flags, start, curves)) in parts.into_iter().enumerate() {
            let p = bones + 0x38 * i;
            o.names.push((p, name));
            let start = o.floats(start);
            o.pointer(p + 0x10, start);
            o.put(p + 0x28, &flags.to_le_bytes());
            o.put(p + 0x2E, &[curves.len() as u8]);
            let h = o.room(0x30 * curves.len());
            o.pointer(p + 8, h);
            for (k, (curve, frames, keys, scales)) in curves.into_iter().enumerate() {
                o.curve(h + 0x30 * k, curve, &frames, &keys, scales);
            }
        }
        o.done()
    }

    /// A camera file: `Look`, aimed and rising 2 m over 30 frames; `Turned`, a quarter about y, its field of view 0.5,
    /// then 1, then 0.5 again; and a list of two views, 10 frames apart, of the first one's name, `Look`.
    #[must_use]
    pub fn cameras() -> Vec<u8> {
        let mut o = Out::new();
        let scenes = o.room(2 * 0x60);
        o.pointer(0x98, scenes);
        o.put(0xEA, &[2]);
        let quarter = std::f32::consts::FRAC_PI_2;
        let two: [(&'static str, u32, [f32; 3]); 2] =
            [("Look.camera", 0x400, [0.0, 1.0, -5.0]), ("Turned.camera", 0x500, [0.0, quarter, 0.0])];
        for (i, (name, flags, [x, y, z])) in two.into_iter().enumerate() {
            let s = scenes + 0x60 * i;
            o.put(s, b"FSCN");
            o.names.push((s + 8, name));
            o.put(s + 0x5A, &[1]);
            let c = o.room(0x40);
            o.pointer(s + 0x18, c);
            o.put(c, b"FCAM");
            o.put(c + 4, &flags.to_le_bytes());
            let v = o.floats(&[0.1, 100.0, 1.5, 0.5, 0.0, 1.0, 0.0, x, y, z, 0.0]);
            o.pointer(c + 0x18, v);
            o.put(c + 0x30, &[30]);
            o.put(c + 0x3A, &[1]);
            let h = o.room(0x30);
            o.pointer(c + 0x10, h);
            if i == 0 {
                o.curve(h, (0x4002, 0x14, 2), &[0, 30], &bytes(&[1.0, 0.0, 3.0, 0.0]), [0.0; 3]);
            } else {
                let zoom = bytes(&[0.5, 0.0, 1.0, 0.0, 0.5, 0.0]);
                o.curve(h, (0x4002, 0x0C, 3), &[0, 15, 30], &zoom, [0.0; 3]);
            }
        }
        let files = o.room(0x10);
        o.pointer(0xB8, files);
        o.put(0xEC, &[1]);
        let names = o.room(8 + 0x20);
        o.pointer(0xC0, names);
        o.names.push((names + 8 + 0x18, "Look.recb"));
        let list = o.room(0x4C + 2 * 0x28);
        o.put(list + 0x40, &[2]);
        for i in 0..2usize {
            let x = i as f32;
            o.put(list + 0x4C + 0x28 * i, &bytes(&[0.0, 10.0 * x, 50.0, x, 0.0, 5.0, x, 0.0, 0.0, 0.0]));
        }
        o.pointer(files, list);
        o.put(files + 8, &[0x4C + 0x50]);
        o.done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: Pose = Pose { scale: [1.0; 3], turn: [0.0, 0.0, 0.0, 1.0], at: [9.0, 9.0, 9.0] };

    fn near(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    #[test]
    fn a_clip_reads_back_from_each_kind_of_key() {
        let b = make::clip();
        let head = ClipHead { name: "Wave".into(), frames: 40, looping: true, bones: 3 };
        assert_eq!(clips(&b).expect("its list"), [("Wave".to_owned(), Ok(head))]);
        let c = clip(&b, "Wave").expect("the clip");
        assert!(clip(&b, "Other").is_err());
        let [root, arm, hand] = &c.bones[..] else { panic!("{c:?}") };
        // (a straight line up to the corner, its slopes 0.02 a frame; from there level at each end; still past the last)
        // (up from 1 by u8 keys whose slopes, with no scale of their own, have the values': 0.01 a frame, a straight line)
        for (f, x, y) in
            [(0.0, 0.0, 1.0), (10.0, 0.2, 1.1), (20.0, 0.4, 1.2), (30.0, 0.2, 1.3), (40.0, 0.0, 1.4), (99.0, 0.0, 1.4)]
        {
            let at = root.pose(f, REST).at;
            // (between the corner and the end the slopes are the offset's, -0.02: the line back down)
            assert!(near(&at, &[x, y, 0.0]), "frame {f}: {at:?}");
        }
        for (f, y) in [(0.0, -0.5), (20.0, 0.0), (40.0, 0.5)] {
            assert!(near(&arm.pose(f, REST).turn, &unit(euler_quat([0.5, y, 0.0]))), "frame {f}");
        }
        assert_eq!((arm.gives(), arm.pose(20.0, REST).at), ([false, true, false], REST.at), "the rest stays at rest");
        let half_way = hand.pose(20.0, REST);
        let (sin, cos) = std::f32::consts::FRAC_PI_8.sin_cos();
        assert!(near(&half_way.turn, &[sin, 0.0, 0.0, cos]) && near(&half_way.at, &[0.0, 0.25, 0.0]), "{half_way:?}");
        assert_eq!((root.moves(), hand.moves()), ([false, false, true], [false, true, false]));
    }

    #[test]
    fn the_cameras_read_back_aimed_turned_and_listed() {
        let all = make::cameras();
        let all: Vec<_> = cameras(&all).expect("its cameras").into_iter().map(|c| c.1.expect("a camera")).collect();
        let names: Vec<_> = all.iter().map(|c| (c.name.as_str(), c.frames, c.is_list())).collect();
        assert_eq!(names, [("Look", 30, false), ("Turned", 30, false), ("Look", 10, true)]);
        // (straight ahead along -z, then from 2 m higher down to the same point)
        let (a, z) = (all[0].view(0.0), all[0].view(30.0));
        assert!(near(&a.turn, &[0.0, 0.0, 0.0, 1.0]) && near(&z.eye, &[0.0, 3.0, 0.0]) && a.fov == 0.5);
        let (sin, cos) = ((-2.0f32).atan2(5.0) / 2.0).sin_cos();
        assert!(near(&z.turn, &[sin, 0.0, 0.0, cos]), "{:?}", z.turn);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        assert!(near(&all[1].view(3.0).turn, &[0.0, half, 0.0, half]));
        assert_eq!([0.0, 15.0, 30.0].map(|f| all[1].view(f).fov), [0.5, 1.0, 0.5]);
        let v = all[2].view(5.0);
        assert!(near(&v.eye, &[0.5, 0.0, 5.0]) && (v.fov - 50f32.to_radians()).abs() < 1e-6, "{v:?}");
    }

    /// A bad clip, camera or list costs no other entry of its file.
    #[test]
    fn a_bad_entry_is_named_with_its_reason_and_the_others_read() {
        let mut b = make::clip();
        let a = r64(&b, 0x58) as usize;
        b[a..a + 4].fill(0);
        assert!(matches!(&clips(&b).expect("its list")[..], [(name, Err(_))] if name == "Wave"));
        b[a + 8..a + 16].fill(0xFF);
        assert!(matches!(&clips(&b).expect("its list")[..], [(name, Err(_))] if name == "#0"));
        let whole = make::cameras();
        let read = |b: &[u8]| -> Vec<bool> { cameras(b).expect("its list").iter().map(|c| c.1.is_ok()).collect() };
        assert_eq!(read(&whole), [true; 3]);
        let scene = r64(&whole, 0x98) as usize;
        let list = r64(&whole, r64(&whole, 0xB8)) as usize;
        for (at, left) in [
            (scene, [false, true, true]),
            (scene + 0x60 + 0x18, [true, false, true]),
            (list + 0x40, [true, true, false]),
        ] {
            let mut b = whole.clone();
            b[at..at + 4].fill(0xFF);
            assert_eq!(read(&b), left, "{at:#x}");
        }
        // (scenes that share their cameras: no more of them than the file has room for)
        let mut b = whole;
        b[scene + 0x5A..scene + 0x5C].copy_from_slice(&4000u16.to_le_bytes());
        b.resize(b.len() + 4000 * FCAM_SIZE as usize, 0);
        let n = b.len() as u32;
        b[0x1C..0x20].copy_from_slice(&n.to_le_bytes());
        let one = cameras(&b).expect("its list").len();
        b[scene + 0x60 + 0x18..scene + 0x60 + 0x20].copy_from_slice(&(scene as u64).to_le_bytes());
        b[scene + 0x60 + 0x5A..scene + 0x60 + 0x5C].copy_from_slice(&4000u16.to_le_bytes());
        assert_eq!((one, cameras(&b).expect("its list").len()), (4002, 4002), "the second scene's are refused, in one");
    }

    /// Each 4 and 8 bytes of a made-up file in turn all ones, and each cut short: read or refused, never a crash.
    #[test]
    fn a_damaged_motion_never_ends_the_run() {
        assert_eq!(clips(b"FRES    "), Err(MotionError::NotBfres));
        for whole in [make::clip(), make::cameras()] {
            for at in (0..whole.len()).step_by(4) {
                for n in [0, 4, 8] {
                    let mut b = whole.clone();
                    let end = (at + n).min(b.len());
                    b[at..end].fill(0xFF);
                    if n == 0 {
                        b.truncate(at);
                    }
                    let _ = clips(&b);
                    if let Ok(c) = clip(&b, "Wave") {
                        c.bones.iter().for_each(|m| assert!(m.pose(13.0, REST).turn.iter().all(|v| v.is_finite())));
                    }
                    if let Ok(all) = cameras(&b) {
                        let read = all.iter().filter_map(|c| c.1.as_ref().ok());
                        read.for_each(|c| assert!(c.view(3.0).turn.iter().all(|v| v.is_finite())));
                    }
                }
            }
        }
        // (curves that all name the same keys ask for no more of them than the file has bytes)
        let b = make::clip();
        let f = File::open(&b).expect("it opens");
        let first = r64(&b, r64(&b, r64(&b, 0x58) + 0x28) + 8);
        let mut left = 5;
        assert!(f.curve(first, &mut left).is_ok() && left == 1);
        assert!(f.curve(first, &mut left).is_err());
    }
}
