//! A game map's static compound (`.bphsc`, [`super`]) edited to follow its placements' edits: an actor removed, or
//! moved, turned or scaled, has its baked bodies follow it.
//!
//! The game bakes the bodies of a map's static actors (a house's walls, a torch, a fence) into the map's compounds
//! (one a tile of a field: `<map>_X<i>_Z<j>`), each body one instance of its group's `hknpCompoundShape`, and an actor
//! of the Dynamic placements has its body there too when it does not move (Kakariko's torches). Each instance holds
//! its body's transform (rotation, translation, scale: in Kakariko, its placement's own, the body's offset in its
//! mesh), so an edit is written into the instances themselves, the file keeping its size and every offset:
//!
//! - **moved** (a placement's `Translate`, `Rotate` or `Scale` set): each of the actor's instances is composed with
//!   the placement's change (`to · from⁻¹`), and the compound's tree grows to hold its new box: its leaf's lane and
//!   every lane above it, and the compound's own box. A tree only grown still holds every instance (its boxes a bound),
//!   so a query finds the body at its new place.
//! - **removed**: each of its instances is moved [`AWAY`] below its place: queries there find no body (the tree's old
//!   box still leads to it, its shape then tested where it is now).
//!
//! A scale changed is written onto an instance laid as its placement (its rotation and translation the placement's
//! own, as the game's are); one laid otherwise is refused, as a scale cannot be composed onto its rotation.
//!
//! Read from the game's files (2026-12-08, Kakariko's `X3_Z4`: its torches' three bodies each, an instance at the
//! placement's translation and its `Rotate` as `Rz·Ry·Rx`, scale 1; the flags' low byte `0x62`/`0x66`/`0x6a`/`0x6e`:
//! bit 1 a translation, 2 a rotation, 3 a scale, the leaf's id above it).

use std::collections::HashMap;

/// The bytes of a group's compound this reads and writes: to the end of its box ([`put_comp_box`]).
const COMPOUND_HEAD: usize = 144;
/// The first group's section: the head's and the actors' tables before it.
const GROUPS: usize = 11;
/// A group's tree's root: its first node after the empty one, as the game's files and the writer have it.
const ROOT: usize = 1;
/// How many bodies a compound has at most: an instance's shape tag, the body's index, is 16 bits.
const BODIES: usize = 1 << 16;
/// How deep a group's tree goes at most: up to four a node, so far deeper than any the game has.
const DEEPEST: usize = 64;
/// How far below its place a removed actor's instances go (metres).
pub const AWAY: f64 = 10_000.0;

/// A placement's transform, as a map's placements write it: `Translate`, `Rotate` (radians, about x then y then z),
/// `Scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Srt {
    /// `Translate`.
    pub at: [f64; 3],
    /// `Rotate`.
    pub rotate: [f64; 3],
    /// `Scale`.
    pub scale: [f64; 3],
}

/// What an edit does to an actor's bodies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Its placement is gone: its bodies go too.
    Remove,
    /// Its placement's transform changed from `from` to `to`.
    Move {
        /// Its transform before.
        from: Srt,
        /// Its transform now.
        to: Srt,
    },
    /// Several placements of a file have its hash and they are not the same now: which of them its bodies are for is
    /// not known, so they stay where they are, said in [`Edited::left`].
    Unclear,
}

/// One placement's edit: its hash (the placement's `Hash`, the compound's actor's) and what changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edit {
    /// The placement's hash.
    pub hash: u64,
    /// What changed.
    pub change: Change,
}

/// A compound edited: the file, the actors of the edits it holds, and how many instances it changed.
#[derive(Debug)]
pub struct Edited {
    /// The file edited.
    pub file: Vec<u8>,
    /// The edits' actors it holds.
    pub actors: Vec<u64>,
    /// How many instances it changed.
    pub instances: usize,
    /// The edits' actors whose bodies cannot follow (a scale changed on a body not laid as its placement, a body the
    /// file's groups or their trees do not hold), each with why: left where they were, alone. The other actors of the file follow all the same.
    pub left: Vec<(u64, String)>,
}

/// An instance's transform as the file holds it: rotation (x, y, z, w), translation, scale, and its flags word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    /// Its rotation, a quaternion (x, y, z, w).
    pub rotation: [f32; 4],
    /// Its translation.
    pub translation: [f32; 3],
    /// Its scale.
    pub scale: [f32; 3],
    /// Its `leafIdAndFlags`.
    pub flags: u32,
}

/// One group's compound, where its parts are in the file.
#[derive(Default)]
struct Group {
    comp: usize,
    insts: usize,
    count: usize,
    nodes: usize,
    node_count: usize,
}

/// A compound read: its actors, its bodies (sensor, instance), its groups (entity, then
/// sensor).
pub struct Compound {
    /// Its actors by hash: first and last body.
    actors: HashMap<u64, (i32, i32)>,
    bodies: Vec<(bool, u16)>,
    groups: Vec<Group>,
    /// The groups that cannot be read, each with why (in `groups` with no instance): the bodies they hold cannot
    /// follow, those of the others can.
    broken: Vec<(usize, String)>,
    entity_groups: usize,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| format!("past the end at {at}"))
}
fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("past the end at {at}"))
}
fn i64_at(b: &[u8], at: usize) -> Result<i64, String> {
    b.get(at..at + 8)
        .map(|s| i64::from_le_bytes(s.try_into().unwrap_or([0; 8])))
        .ok_or_else(|| format!("past the end at {at}"))
}
fn f32_at(b: &[u8], at: usize) -> Result<f32, String> {
    u32_at(b, at).map(f32::from_bits)
}
fn put_f32(b: &mut [u8], at: usize, v: f32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Where an array of the file is, as (start, end): its `count` items of `each` bytes from `at`, all of them inside
/// `part` (the file, a section, a chunk), or refused with `why`. Every count and every offset the file gives goes
/// through this one check before a list is made of it or a byte is read or written there: it may say anything.
fn array(
    part: (usize, usize),
    at: Option<usize>,
    count: usize,
    each: usize,
    why: &str,
) -> Result<(usize, usize), String> {
    let end = at.and_then(|at| count.checked_mul(each)?.checked_add(at));
    match (at, end) {
        (Some(at), Some(end)) if at >= part.0 && end <= part.1 => Ok((at, end)),
        _ => Err(why.to_owned()),
    }
}

/// The chunks of a tagfile between `start` and `end`: (signature, payload's start, end).
fn chunks(b: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut at = start;
    while at + 8 <= end {
        let size = (u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) & 0x3fff_ffff) as usize;
        if size < 8 || at + size > end {
            break;
        }
        out.push(([b[at + 4], b[at + 5], b[at + 6], b[at + 7]], at + 8, at + size));
        at += size;
    }
    out
}

/// A group's compound in its tagfile (the section from `start` to `end`): the first item of the item table, the
/// compound, its instances' and tree's relative arrays.
fn group(b: &[u8], (start, end): (usize, usize)) -> Result<Group, String> {
    let find = |list: &[([u8; 4], usize, usize)], sig: &[u8; 4]| list.iter().find(|c| &c.0 == sig).map(|c| (c.1, c.2));
    let top = chunks(b, start, end);
    let (ts, te) = find(&top, b"TAG0").ok_or("a group without its TAG0")?;
    let inner = chunks(b, ts, te);
    let data = find(&inner, b"DATA").ok_or("a group without its DATA")?;
    let (is, ie) = find(&inner, b"INDX").ok_or("a group without its INDX")?;
    let items = find(&chunks(b, is, ie), b"ITEM").ok_or("a group without its ITEM")?;
    // (the item table: an empty item, then the compound: an object. Each 12 bytes: its type, its place, its count)
    let (item, _) = array(items, items.0.checked_add(12), 1, 12, "a group's compound past its items")?;
    let kind = u32_at(b, item)?;
    if kind & 0xf000_0000 != 0x1000_0000 {
        return Err(format!("a group's first item is not an object ({kind:#x})"));
    }
    // (to the end of its box and radius, read and written in place: put_comp_box)
    let at = data.0.checked_add(u32_at(b, item + 4)? as usize);
    let (comp, _) = array(data, at, 1, COMPOUND_HEAD, "a group's compound past its data")?;
    // (an array's place is a distance from its own field, any 64 bits in a broken file)
    let rel = |field: usize, each: usize| -> Result<(usize, usize), String> {
        let (count, by) = (u32_at(b, field + 8)? as usize, i64_at(b, field)?);
        let at = i64::try_from(field).ok().and_then(|f| f.checked_add(by)).and_then(|at| usize::try_from(at).ok());
        Ok((array(data, at, count, each, "a group's instances or tree past its data")?.0, count))
    };
    let (insts, count) = rel(comp + 56, 64)?;
    let (nodes, node_count) = rel(comp + 80, 128)?;
    Ok(Group { comp, insts, count, nodes, node_count })
}

impl Compound {
    /// The compound of a `.bphsc` file (decompressed).
    pub fn read(b: &[u8]) -> Result<Compound, String> {
        if b.len() < 12 || &b[..6] != b"Phive\0" {
            return Err("not a Phive file".to_owned());
        }
        // (its section table: each slot's offset, then each slot's size)
        let (file, slots) = ((0, b.len()), usize::from(b[11]));
        let (offsets, _) = array(file, Some(12), 2 * slots, 4, "its section table past its end")?;
        let section = |i: usize| -> Result<(usize, usize), String> {
            if i >= slots {
                return Err(format!("section {i} of a file of {slots}"));
            }
            let off = u32_at(b, offsets + 4 * i)? as usize;
            let size = u32_at(b, offsets + 4 * (slots + i))? as usize;
            array(file, Some(off), size, 1, &format!("section {i} past the file's end"))
        };
        let head = section(0)?;
        let (counts, _) = array(head, head.0.checked_add(49152), 6, 4, "its counts past its head")?;
        let count = |k: usize| u32_at(b, counts + 4 * k).map(|v| v as usize);
        let (entity_groups, sensor_groups, n_actors, n_bodies) = (count(2)?, count(3)?, count(4)?, count(5)?);
        let (acts, bods) = (section(1)?, section(4)?);
        let (acts, _) = array(acts, Some(acts.0), n_actors, 32, "its actors past their section")?;
        let (bods, _) = array(bods, Some(bods.0), n_bodies, 20, "its bodies past their section")?;
        // (an instance names its body in 16 bits: of more, two would be the same one's)
        if n_bodies > BODIES {
            return Err(format!("{n_bodies} bodies: an instance can name {BODIES}"));
        }
        // (a group's tagfile a section, from the eleventh on)
        let n_groups = entity_groups.saturating_add(sensor_groups);
        array((0, slots), Some(GROUPS), n_groups, 1, &format!("{n_groups} groups in a file of {slots} sections"))?;
        let mut actors = HashMap::with_capacity(n_actors);
        for k in 0..n_actors {
            let a = acts + 32 * k;
            let bodies = (u32_at(b, a)? as i32, u32_at(b, a + 4)? as i32);
            // (a hash met again: its first)
            actors.entry(i64_at(b, a + 8)? as u64).or_insert(bodies);
        }
        let mut bodies = Vec::with_capacity(n_bodies);
        for k in 0..n_bodies {
            let a = bods + 20 * k;
            bodies.push((b[a + 4] != 0, u16_at(b, a + 10)?));
        }
        let (mut groups, mut broken) = (Vec::new(), Vec::new());
        for g in 0..n_groups {
            // (one that cannot be read costs its own bodies, never the tile's others)
            let read = section(GROUPS + g).and_then(|part| group(b, part));
            groups.push(read.unwrap_or_else(|why| {
                broken.push((g, why));
                Group::default()
            }));
        }
        Ok(Compound { actors, bodies, groups, broken, entity_groups })
    }

    /// Where the instances of the actor `hash` are: (its group, its instance) a body, in its bodies' order.
    pub fn instances_of(&self, b: &[u8], hash: u64) -> Result<Vec<(usize, usize)>, String> {
        let Some(&(first, last)) = self.actors.get(&hash) else { return Ok(Vec::new()) };
        if first < 0 || last < first {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for body in first as usize..=last as usize {
            let &(sensor, inst) =
                self.bodies.get(body).ok_or_else(|| format!("{hash:#x}'s body {body} past the bodies"))?;
            let range = if sensor { self.entity_groups..self.groups.len() } else { 0..self.entity_groups };
            // (its group: the one whose instance at its place has its shape tag, the body's index)
            let found = range.clone().find(|&g| {
                let gr = &self.groups[g];
                (inst as usize) < gr.count && u16_at(b, gr.insts + 64 * inst as usize + 44).ok() == Some(body as u16)
            });
            let g = found.ok_or_else(|| match self.broken.iter().find(|(g, _)| range.contains(g)) {
                Some((_, why)) => format!("{hash:#x}'s body {body}: its group cannot be read ({why})"),
                None => format!("{hash:#x}'s body {body}: no group holds its instance {inst}"),
            })?;
            out.push((g, inst as usize));
        }
        Ok(out)
    }

    /// An instance's transform.
    pub fn instance(&self, b: &[u8], group: usize, inst: usize) -> Result<Instance, String> {
        let a = self.groups[group].insts + 64 * inst;
        let f = |o: usize| f32_at(b, a + o);
        Ok(Instance {
            rotation: [f(0)?, f(4)?, f(8)?, f(12)?],
            translation: [f(16)?, f(20)?, f(24)?],
            scale: [f(32)?, f(36)?, f(40)?],
            flags: u32_at(b, a + 28)?,
        })
    }

    /// The box the compound's tree holds an instance in: its leaf's lane (one of an empty box holds nothing).
    pub fn leaf_box(&self, b: &[u8], group: usize, inst: usize) -> Result<Option<(usize, usize, Aabb)>, String> {
        let g = &self.groups[group];
        for n in 1..g.node_count {
            let at = g.nodes + 128 * n;
            if b[at + 116] == 0 {
                continue;
            }
            for lane in 0..4 {
                if u32_at(b, at + 96 + 4 * lane)? as usize == inst {
                    let bx = lane_box(b, at, lane)?;
                    if (0..3).all(|k| bx.lo[k] <= bx.hi[k]) {
                        return Ok(Some((n, lane, bx)));
                    }
                }
            }
        }
        Ok(None)
    }

    /// The lanes from a leaf's to the root's (node, lane), the leaf's first: each holds what is below it.
    fn climb(&self, b: &[u8], group: usize, leaf: (usize, usize)) -> Result<Vec<(usize, usize)>, String> {
        let g = &self.groups[group];
        let mut out = vec![leaf];
        let mut node = leaf.0;
        loop {
            let parent = u32_at(b, g.nodes + 128 * node + 120)? as usize;
            // (none above it: the root, or a node cut off from it, whose boxes are not all those above the body)
            if parent == 0 {
                return if node == ROOT {
                    Ok(out)
                } else {
                    Err(format!("its group's tree has a node with none above it that is not its root ({node})"))
                };
            }
            if parent >= g.node_count {
                return Err(format!("its group's tree names a node it has not ({parent} of {})", g.node_count));
            }
            // (a tree whose parents loop is refused, not followed for ever)
            if out.len() >= g.node_count.min(DEEPEST) {
                return Err(format!("its group's tree loops (a node its own ancestor), or is over {DEEPEST} deep"));
            }
            let at = g.nodes + 128 * parent;
            // (a leaf's lanes hold instances, never a node)
            let lane = (0..4)
                .filter(|_| b[at + 116] == 0)
                .find(|&l| u32_at(b, at + 96 + 4 * l).ok() == Some(node as u32))
                .ok_or("a node of its group's tree its parent does not hold")?;
            out.push((parent, lane));
            node = parent;
        }
    }

    /// The boxes from an instance's leaf to the tree's root, then the compound's: for a test that every box above a
    /// body holds it.
    pub fn path_boxes(&self, b: &[u8], group: usize, inst: usize) -> Result<Vec<Aabb>, String> {
        let g = &self.groups[group];
        let Some((node, lane, _)) = self.leaf_box(b, group, inst)? else { return Ok(Vec::new()) };
        let lanes = self.climb(b, group, (node, lane))?;
        let mut out = lanes.iter().map(|&(n, l)| lane_box(b, g.nodes + 128 * n, l)).collect::<Result<Vec<_>, _>>()?;
        out.push(comp_box(b, g.comp)?);
        Ok(out)
    }
}

/// A box: its low and high corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    /// Its low corner.
    pub lo: [f32; 3],
    /// Its high corner.
    pub hi: [f32; 3],
}

impl Aabb {
    fn union(self, o: Aabb) -> Aabb {
        Aabb { lo: [0, 1, 2].map(|k| self.lo[k].min(o.lo[k])), hi: [0, 1, 2].map(|k| self.hi[k].max(o.hi[k])) }
    }
    /// Whether it holds `o` (within `eps`).
    #[must_use]
    pub fn holds(&self, o: &Aabb, eps: f32) -> bool {
        (0..3).all(|k| self.lo[k] <= o.lo[k] + eps && self.hi[k] >= o.hi[k] - eps)
    }
}

fn lane_box(b: &[u8], node: usize, lane: usize) -> Result<Aabb, String> {
    let mut bx = Aabb { lo: [0.0; 3], hi: [0.0; 3] };
    for axis in 0..3 {
        bx.lo[axis] = f32_at(b, node + 32 * axis + 4 * lane)?;
        bx.hi[axis] = f32_at(b, node + 32 * axis + 16 + 4 * lane)?;
    }
    Ok(bx)
}
fn put_lane(b: &mut [u8], node: usize, lane: usize, bx: Aabb) {
    for axis in 0..3 {
        put_f32(b, node + 32 * axis + 4 * lane, bx.lo[axis]);
        put_f32(b, node + 32 * axis + 16 + 4 * lane, bx.hi[axis]);
    }
}
/// A float's top 16 bits (Havok's `hkHalf16`), rounded up: a bound stays a bound.
pub(super) fn half_up(v: f32) -> u16 {
    ((v.to_bits() + 0xffff) >> 16) as u16
}
/// The compound's own box (at 120: high x, y, z, then low z, x, y, as the writer and the game's lay it).
fn comp_box(b: &[u8], comp: usize) -> Result<Aabb, String> {
    let f = |k: usize| f32_at(b, comp + 120 + 4 * k);
    Ok(Aabb { lo: [f(4)?, f(5)?, f(3)?], hi: [f(0)?, f(1)?, f(2)?] })
}
fn put_comp_box(b: &mut [u8], comp: usize, bx: Aabb) {
    for (k, v) in [bx.hi[0], bx.hi[1], bx.hi[2], bx.lo[2], bx.lo[0], bx.lo[1]].into_iter().enumerate() {
        put_f32(b, comp + 120 + 4 * k, v);
    }
    let radius = ((0..3).map(|k| ((bx.hi[k] - bx.lo[k]) / 2.0).powi(2)).sum::<f32>()).sqrt();
    b[comp + 118..comp + 120].copy_from_slice(&half_up(radius).to_le_bytes());
}

type M3 = [[f64; 3]; 3];

/// A placement's rotation (`Rotate`, radians): about x, then y, then z (`Rz·Ry·Rx`).
fn euler(r: [f64; 3]) -> M3 {
    let (sx, cx) = r[0].sin_cos();
    let (sy, cy) = r[1].sin_cos();
    let (sz, cz) = r[2].sin_cos();
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}
fn quat_m(q: [f64; 4]) -> M3 {
    let n = (q.iter().map(|v| v * v).sum::<f64>()).sqrt().max(1e-12);
    let [x, y, z, w] = q.map(|v| v / n);
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}
fn m_quat(m: M3) -> [f64; 4] {
    let t = m[0][0] + m[1][1] + m[2][2];
    if t > 0.0 {
        let s = (t + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
    }
}
fn mul(a: M3, b: M3) -> M3 {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}
fn tr(a: M3) -> M3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| a[j][i]))
}
fn apply(m: M3, p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| (0..3).map(|k| m[i][k] * p[k]).sum())
}
fn close(a: [f64; 3], b: [f64; 3], eps: f64) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() <= eps)
}

/// A transform: rotation, translation, scale (a point: scaled, turned, moved).
#[derive(Clone, Copy)]
struct Xf {
    r: M3,
    t: [f64; 3],
    s: [f64; 3],
}
impl Xf {
    fn of(i: &Instance) -> Xf {
        Xf { r: quat_m(i.rotation.map(f64::from)), t: i.translation.map(f64::from), s: i.scale.map(f64::from) }
    }
    fn put(&self, p: [f64; 3]) -> [f64; 3] {
        let q = apply(self.r, [p[0] * self.s[0], p[1] * self.s[1], p[2] * self.s[2]]);
        [q[0] + self.t[0], q[1] + self.t[1], q[2] + self.t[2]]
    }
    fn back(&self, p: [f64; 3]) -> [f64; 3] {
        let q = apply(tr(self.r), [p[0] - self.t[0], p[1] - self.t[1], p[2] - self.t[2]]);
        [0, 1, 2].map(|k| if self.s[k] == 0.0 { 0.0 } else { q[k] / self.s[k] })
    }
}

/// An instance moved as its placement moved `from` → `to`.
fn moved(i: &Instance, from: &Srt, to: &Srt, hash: u64) -> Result<Xf, String> {
    let x = Xf::of(i);
    let (rf, rt) = (euler(from.rotate), euler(to.rotate));
    if close(from.scale, to.scale, 1e-6) {
        // (rigid: to · from⁻¹ composed onto it)
        let d = mul(rt, tr(rf));
        let off = apply(d, [x.t[0] - from.at[0], x.t[1] - from.at[1], x.t[2] - from.at[2]]);
        return Ok(Xf { r: mul(d, x.r), t: [0, 1, 2].map(|k| off[k] + to.at[k]), s: x.s });
    }
    // (a scale changed: only onto an instance laid as its placement)
    let same = (0..3).all(|r| (0..3).all(|c| (x.r[r][c] - rf[r][c]).abs() < 1e-3));
    if !same || !close(x.t, from.at, 1e-3) || from.scale.iter().any(|v| v.abs() < 1e-9) {
        return Err(format!(
            "{hash:#x}: a scale changed on a body not laid as its placement (its rotation or translation its own): \
             it cannot follow"
        ));
    }
    Ok(Xf { r: rt, t: to.at, s: [0, 1, 2].map(|k| x.s[k] * to.scale[k] / from.scale[k]) })
}

fn put_instance(b: &mut [u8], at: usize, x: &Xf) {
    let q = m_quat(x.r);
    for (k, v) in q.iter().enumerate() {
        put_f32(b, at + 4 * k, *v as f32);
    }
    for k in 0..3 {
        put_f32(b, at + 16 + 4 * k, x.t[k] as f32);
        put_f32(b, at + 32 + 4 * k, x.s[k] as f32);
    }
    // (its flags: bit 1 a translation, 2 a rotation, 3 a scale; the rest kept)
    let mut flags = u32::from_le_bytes(b[at + 28..at + 32].try_into().unwrap_or([0; 4]));
    let rotation = (0..3).any(|r| (0..3).any(|c| (x.r[r][c] - if r == c { 1.0 } else { 0.0 }).abs() > 1e-6));
    let scale = x.s.iter().any(|v| (v - 1.0).abs() > 1e-6);
    for (bit, on) in [(1, x.t.iter().any(|v| *v != 0.0)), (2, rotation), (3, scale)] {
        flags = if on { flags | 1 << bit } else { flags & !(1 << bit) };
    }
    b[at + 28..at + 32].copy_from_slice(&flags.to_le_bytes());
}

/// A body's new place, worked out before anything of its actor is written.
struct Step {
    group: usize,
    inst: usize,
    new: Xf,
    /// The lanes of its group's tree that must hold it there, and its box there; `None` for one taken away (the boxes
    /// it leaves are bounds still).
    held: Option<(Vec<(usize, usize)>, Aabb)>,
}

/// What an edit changes in the compound: every body of its actor, or why they cannot follow.
fn steps(c: &Compound, file: &[u8], e: &Edit) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    for (group, inst) in c.instances_of(file, e.hash)? {
        let i = c.instance(file, group, inst)?;
        let old = Xf::of(&i);
        let (from, to) = match e.change {
            Change::Remove => {
                let new = Xf { t: [old.t[0], old.t[1] - AWAY, old.t[2]], ..old };
                out.push(Step { group, inst, new, held: None });
                continue;
            }
            Change::Move { from, to } => (from, to),
            Change::Unclear => {
                return Err(
                    "several placements have its hash: which of them its bodies are for is not known".to_owned()
                );
            }
        };
        let new = moved(&i, &from, &to, e.hash)?;
        if !new.r.iter().flatten().chain(&new.t).chain(&new.s).all(|v| (*v as f32).is_finite()) {
            return Err(format!("{:#x}: its place, in the file or in the patch, is no number", e.hash));
        }
        // (its tree grown to hold its new box: its old box's corners, back in its own space, put where it is now)
        let (node, lane, bx) = c
            .leaf_box(file, group, inst)?
            .ok_or_else(|| format!("{:#x}: its instance {inst} is in no leaf of its group's tree", e.hash))?;
        let corners = (0..8).map(|n| {
            let p = [0, 1, 2].map(|a| f64::from(if n >> a & 1 == 1 { bx.hi[a] } else { bx.lo[a] }));
            new.put(old.back(p))
        });
        let (lo, hi) = corners.fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| {
            ([0, 1, 2].map(|a| lo[a].min(p[a])), [0, 1, 2].map(|a| hi[a].max(p[a])))
        });
        // (rounded outwards: a bound stays a bound in f32)
        let grown = Aabb { lo: lo.map(|v| (v as f32).next_down()), hi: hi.map(|v| (v as f32).next_up()) };
        let lanes = c.climb(file, group, (node, lane)).map_err(|why| format!("{:#x}: {why}", e.hash))?;
        out.push(Step { group, inst, new, held: Some((lanes, grown)) });
    }
    Ok(out)
}

/// Whether `file` (a `.bphsc`, decompressed) has an actor of these edits, or cannot be read ([`edit`] says why).
#[must_use]
pub fn holds_any(file: &[u8], edits: &[Edit]) -> bool {
    Compound::read(file).map_or(true, |c| edits.iter().any(|e| c.actors.contains_key(&e.hash)))
}

/// `file` (a `.bphsc`, decompressed) with each edit's actor's bodies following it; `None` when it holds none of
/// their actors. An actor whose bodies cannot follow is left as it was and named in `left`: one such actor never
/// costs the file the others' edits.
pub fn edit(file: &[u8], edits: &[Edit]) -> Result<Option<Edited>, String> {
    let c = Compound::read(file)?;
    // (most tiles of a field hold none of them: nothing copied for one)
    if !edits.iter().any(|e| c.actors.contains_key(&e.hash)) {
        return Ok(None);
    }
    let mut out = file.to_vec();
    let (mut actors, mut instances, mut left) = (Vec::new(), 0, Vec::new());
    for e in edits {
        // (every body of the actor worked out first: all of them follow, or none does)
        let steps = match steps(&c, file, e) {
            Ok(steps) if steps.is_empty() => continue,
            Ok(steps) => steps,
            Err(why) => {
                left.push((e.hash, why));
                continue;
            }
        };
        actors.push(e.hash);
        for s in steps {
            let gr = &c.groups[s.group];
            put_instance(&mut out, gr.insts + 64 * s.inst, &s.new);
            instances += 1;
            let Some((lanes, grown)) = s.held else { continue };
            for (node, lane) in lanes {
                let at = gr.nodes + 128 * node;
                let b2 = lane_box(&out, at, lane)?.union(grown);
                put_lane(&mut out, at, lane, b2);
            }
            let whole = comp_box(&out, gr.comp)?.union(grown);
            put_comp_box(&mut out, gr.comp, whole);
        }
    }
    Ok(if actors.is_empty() && left.is_empty() { None } else { Some(Edited { file: out, actors, instances, left }) })
}

fn srt_of(a: &crate::byml::Node) -> Srt {
    let v = |key: &str, or: f64| -> [f64; 3] {
        let Some(xs) = a.get(key).and_then(crate::byml::Node::as_array) else { return [or; 3] };
        let mut out = [or; 3];
        for (o, x) in out.iter_mut().zip(xs) {
            *o = x.as_f64().unwrap_or(or);
        }
        out
    };
    Srt { at: v("Translate", 0.0), rotate: v("Rotate", 0.0), scale: v("Scale", 1.0) }
}

/// The edits a map's placements went through from `base` to `made` (each a placement file's root, its `Actors` by
/// `Hash`): a placement gone is removed, one whose `Translate`, `Rotate` or `Scale` changed is moved. A placement
/// added has no body baked yet, so it is not one of them. A hash that several placements have (a mod's file made with
/// an editor that keeps a copy's) is no edit while each of them is where it was, else [`Change::Unclear`].
#[must_use]
pub fn placements_changed(base: &crate::byml::Node, made: &crate::byml::Node) -> Vec<Edit> {
    // (by hash, each with its place among the first met: a field has thousands of placements)
    let actors = |root: &crate::byml::Node| -> HashMap<u64, (usize, Vec<Srt>)> {
        let mut by: HashMap<u64, (usize, Vec<Srt>)> = HashMap::new();
        for a in root.get("Actors").and_then(crate::byml::Node::as_array).into_iter().flatten() {
            let Some(hash) = crate::patch::place_hash(a) else { continue };
            let n = by.len();
            by.entry(hash).or_insert_with(|| (n, Vec::new())).1.push(srt_of(a));
        }
        by
    };
    let same =
        |a: &Srt, b: &Srt| close(a.at, b.at, 1e-6) && close(a.rotate, b.rotate, 1e-6) && close(a.scale, b.scale, 1e-6);
    let mut now = actors(made);
    let mut was: Vec<(u64, (usize, Vec<Srt>))> = actors(base).into_iter().collect();
    was.sort_unstable_by_key(|(_, (n, _))| *n);
    let mut out = Vec::new();
    for (hash, (_, from)) in was {
        let to = now.remove(&hash).map(|(_, to)| to).unwrap_or_default();
        // (each where it was, one added beside them or not)
        let mut others = to.clone();
        let mut stayed = |f: &Srt| others.iter().position(|t| same(f, t)).map(|k| others.swap_remove(k)).is_some();
        if from.iter().all(&mut stayed) {
            continue;
        }
        let change = match (&from[..], &to[..]) {
            ([_], []) => Change::Remove,
            (&[from], &[to]) => Change::Move { from, to },
            _ => Change::Unclear,
        };
        out.push(Edit { hash, change });
    }
    out
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
