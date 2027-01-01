//! A mesh shape (`hknpMeshShape`, Havok 2025.2) of a mod's triangles, as the game's own files have them.
//!
//! The rules were read from the files' class table and from the game's own walker, and checked over the player's game
//! (docs/dev/reference/content.md#collision): a vertex is `(offset + u16) / 512` metres; a section has at most 255
//! primitives and 256 vertices; a section's tree is stored depth first, and a node is a leaf when its third data byte is
//! greater than its fourth (there is no flag: a tree that breaks it sends the game's queries astray, which is a freeze, so
//! [`check`] walks each as the game does); a shape key is `section << 9 | primitive << 1 | half`.
//!
//! Derived from phive-bfres-tools (MIT):
//!
//! > Copyright (c) 2026 dyst
//! >
//! > Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//! > documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//! > the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//! > to permit persons to whom the Software is furnished to do so, subject to the following conditions:
//! >
//! > The above copyright notice and this permission notice shall be included in all copies or substantial portions of
//! > the Software.
//! >
//! > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
//! > THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! > AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
//! > CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//! > IN THE SOFTWARE.

use std::collections::HashMap;

use super::phive::{Chunk, class};
use super::{R, V3, bad};
use crate::bin::{put_u16, put_u32};

/// Triangles with a material each: what a shape is made of.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    /// Its corners, in metres.
    pub vertices: Vec<V3>,
    /// Its triangles.
    pub triangles: Vec<[u32; 3]>,
    /// Each one's material: its place in the body's list.
    pub materials: Vec<u16>,
}

const SHAPE: usize = 0xA0;
const SECTION: usize = 0x40;
const NODE8: usize = 0x1C;
const NODE4: usize = 0x80;
/// An empty slot's bounds in the top tree: its low side large, its high side small.
pub(super) const EMPTY: (u32, u32) = (0x7F7F_FFEE, 0xFF7F_FFEE);
/// Primitives and vertices of a section, at most (the file's indices are bytes).
const PRIMS: usize = 200;
const VERTS: usize = 250;
/// A section's widest side in metres: its vertices are u16 steps of 1/512 m, 128 m.
const EXTENT: f32 = 120.0;
/// The widest triangle kept whole: a wider one fits no section, and is cut.
const WIDE: f32 = EXTENT - 0.01;
/// Triangles after the cut, at most: as many as a model may have ([`super::TRIANGLES`]).
const CUT: usize = super::TRIANGLES;
/// Steps a metre.
const STEPS: f32 = 512.0;
/// The farthest a corner may be from the map's middle, in metres.
const FAR: f32 = 20_000.0;
/// The sections whose arrays are laid out together.
const BLOCK: usize = 1024;

pub(super) fn put_f32(b: &mut [u8], at: usize, v: f32) {
    put_u32(b, at, v.to_bits());
}

/// A box.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bounds {
    pub lo: V3,
    pub hi: V3,
}

impl Bounds {
    pub fn empty() -> Bounds {
        Bounds { lo: [f32::MAX; 3], hi: [f32::MIN; 3] }
    }
    pub fn add(&mut self, p: V3) {
        for (k, v) in p.iter().enumerate() {
            self.lo[k] = self.lo[k].min(*v);
            self.hi[k] = self.hi[k].max(*v);
        }
    }
    pub fn merge(&mut self, o: &Bounds) {
        self.add(o.lo);
        self.add(o.hi);
    }
    fn longest(&self) -> usize {
        let e: V3 = core::array::from_fn(|k| self.hi[k] - self.lo[k]);
        if e[0] >= e[1] && e[0] >= e[2] {
            0
        } else if e[1] >= e[2] {
            1
        } else {
            2
        }
    }
    fn middle(&self, k: usize) -> f32 {
        (self.lo[k] + self.hi[k]) / 2.0
    }
}

/// The items in the order of their middles along the longest side of them all.
fn sorted(items: &[usize], bounds: &dyn Fn(usize) -> Bounds) -> Vec<usize> {
    // (each box worked out once: a large ground is halved many times)
    let boxes: Vec<Bounds> = items.iter().map(|&i| bounds(i)).collect();
    let mut all = Bounds::empty();
    boxes.iter().for_each(|b| all.merge(b));
    let axis = all.longest();
    let mut out: Vec<(f32, usize)> = boxes.iter().zip(items).map(|(b, &i)| (b.middle(axis), i)).collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, i)| i).collect()
}

/// Up to four groups of the items, each but the last a multiple of four (so a tree's leaves come out full).
fn quarters(items: &[usize], bounds: &dyn Fn(usize) -> Bounds) -> Vec<Vec<usize>> {
    let size = items.len().div_ceil(4).div_ceil(4) * 4;
    sorted(items, bounds).chunks(size.max(1)).map(<[usize]>::to_vec).collect()
}

/// A section: a primitive is a quad `a b c d` (its triangles `a b c` and `a c d`) or a triangle `a b c c`.
struct Section {
    vertices: Vec<V3>,
    prims: Vec<[u8; 4]>,
    materials: Vec<u16>,
    bounds: Bounds,
}

impl Section {
    fn prim(&self, p: usize) -> Bounds {
        let mut b = Bounds::empty();
        self.prims[p].iter().for_each(|&i| b.add(self.vertices[usize::from(i)]));
        b
    }
}

/// The mesh's primitives: two triangles one after the other that are `a b c` and `a c d` of one material are a quad, when
/// the quad's box fits a section (each triangle's does, as the wide ones were cut, but two together can be twice as wide).
fn primitives(m: &Mesh) -> Vec<([u32; 4], u16)> {
    let mut out = Vec::with_capacity(m.triangles.len());
    let fits = |q: [u32; 4]| {
        let mut b = Bounds::empty();
        q.iter().for_each(|&i| b.add(m.vertices[i as usize]));
        (0..3).all(|k| b.hi[k] - b.lo[k] <= WIDE)
    };
    let mut i = 0;
    while let Some(&[a, b, c]) = m.triangles.get(i) {
        let mat = m.materials[i];
        if let Some(&[a2, c2, d]) = m.triangles.get(i + 1)
            && (a2, c2) == (a, c)
            && ![a, b, c].contains(&d)
            && m.materials[i + 1] == mat
            && fits([a, b, c, d])
        {
            out.push(([a, b, c, d], mat));
            i += 2;
            continue;
        }
        out.push(([a, b, c, c], mat));
        i += 1;
    }
    out
}

fn sections(m: &Mesh) -> Vec<Section> {
    let prims = primitives(m);
    let bounds = |p: usize| {
        let mut b = Bounds::empty();
        prims[p].0.iter().for_each(|&i| b.add(m.vertices[i as usize]));
        b
    };
    let mut out = Vec::new();
    let mut todo: Vec<Vec<usize>> = vec![(0..prims.len()).collect()];
    while let Some(group) = todo.pop() {
        let mut verts: Vec<u32> = group.iter().flat_map(|&p| prims[p].0).collect();
        verts.sort_unstable();
        verts.dedup();
        let mut b = Bounds::empty();
        verts.iter().for_each(|&v| b.add(m.vertices[v as usize]));
        let wide = (0..3).any(|k| b.hi[k] - b.lo[k] > EXTENT);
        // (one alone always fits: the wide ones were cut)
        if group.len() > 1 && (group.len() > PRIMS || verts.len() > VERTS || wide) {
            let all = sorted(&group, &bounds);
            let (first, second) = all.split_at(all.len() / 2);
            todo.push(first.to_vec());
            todo.push(second.to_vec());
            continue;
        }
        let mut s = Section { vertices: Vec::new(), prims: Vec::new(), materials: Vec::new(), bounds: b };
        s.vertices.extend(verts.iter().map(|&v| m.vertices[v as usize]));
        let mut ps = group;
        ps.sort_by_key(|&p| prims[p].1); // (runs of one material: fewer entries)
        for p in ps {
            s.prims.push(prims[p].0.map(|v| verts.partition_point(|x| *x < v) as u8));
            s.materials.push(prims[p].1);
        }
        out.push(s);
    }
    out
}

/// A section's grid for its tree: the step (metres) and the start (steps) on each axis.
fn grid(b: &Bounds) -> (V3, [i16; 3]) {
    let step: V3 = core::array::from_fn(|k| {
        let fine = ((b.hi[k] - b.lo[k]) / 250.0).max(1e-5);
        fine.max(b.lo[k].abs().max(b.hi[k].abs()) / 30000.0) // (the start fits an i16)
    });
    (step, core::array::from_fn(|k| ((b.lo[k] / step[k]).floor() as i32 - 1) as i16))
}

/// The tree of a section, depth first: a node's four slots (low and high on each axis, 0 to 255) and their data.
struct Tree8<'a> {
    of: &'a Section,
    step: V3,
    start: [i16; 3],
    nodes: Vec<[u8; NODE8]>,
}

impl Tree8<'_> {
    fn slot(&self, node: &mut [u8; NODE8], k: usize, b: &Bounds, data: usize) {
        for a in 0..3 {
            let lo = (b.lo[a] / self.step[a]).floor() - f32::from(self.start[a]);
            let hi = (b.hi[a] / self.step[a]).ceil() - f32::from(self.start[a]);
            node[8 * a + k] = lo.clamp(0.0, 255.0) as u8;
            node[8 * a + 4 + k] = hi.clamp(0.0, 255.0) as u8;
        }
        node[24 + k] = data as u8;
    }

    /// A node over the primitives: its place. A leaf's data are arranged so its third is greater than its fourth, an inner
    /// node's so it is not.
    fn build(&mut self, mut prims: Vec<usize>) -> usize {
        let me = self.nodes.len();
        self.nodes.push([0; NODE8]);
        let mut node = [0u8; NODE8];
        for k in 0..4 {
            for a in 0..3 {
                node[8 * a + k] = 0xFF; // (an empty slot: low 255, high 0)
            }
        }
        if prims.len() <= 4 {
            prims.sort_unstable();
            if prims.len() == 4 {
                prims.rotate_left(1); // (the smallest last)
            }
            for (k, &p) in prims.iter().enumerate() {
                let b = self.of.prim(p);
                self.slot(&mut node, k, &b, p);
            }
            match prims.len() {
                1 | 2 => (node[26], node[27]) = (1, 0),
                3 => node[27] = 0,
                _ => {}
            }
        } else {
            let of = self.of;
            let groups = quarters(&prims, &|p| of.prim(p));
            let n = groups.len();
            for (k, g) in groups.into_iter().enumerate() {
                let mut b = Bounds::empty();
                g.iter().for_each(|&p| b.merge(&of.prim(p)));
                let child = self.build(g);
                self.slot(&mut node, k, &b, child);
            }
            if n == 3 {
                node[27] = node[26];
            }
        }
        self.nodes[me] = node;
        me
    }
}

/// A node of the tree over the sections.
struct Node4 {
    boxes: Vec<Bounds>,
    data: Vec<i32>,
    leaf: bool,
    depth: u8,
    parent: u32,
    leaves: u32,
}

impl Node4 {
    fn bytes(&self) -> [u8; NODE4] {
        let mut o = [0u8; NODE4];
        for slot in 0..4 {
            for a in 0..3 {
                let side = self.boxes.get(slot).map_or(EMPTY, |b| (b.lo[a].to_bits(), b.hi[a].to_bits()));
                put_u32(&mut o, 0x20 * a + 4 * slot, side.0);
                put_u32(&mut o, 0x20 * a + 0x10 + 4 * slot, side.1);
            }
            let none = if self.leaf { -1 } else { 0 };
            put_u32(&mut o, 0x60 + 4 * slot, self.data.get(slot).copied().unwrap_or(none) as u32);
        }
        o[0x74] = u8::from(self.leaf);
        o[0x75] = self.depth;
        put_u32(&mut o, 0x78, self.parent);
        put_u32(&mut o, 0x7C, self.leaves);
        o
    }
}

/// The tree over the sections: node 0 unused, the root node 1 (an inner node even over one leaf), up to four sections a
/// leaf.
fn top_tree(secs: &[Section]) -> Vec<Node4> {
    fn build(nodes: &mut Vec<Node4>, items: Vec<usize>, secs: &[Section], parent: u32) -> (usize, Bounds) {
        let me = nodes.len();
        let leaf = items.len() <= 4 && parent > 0;
        let mut node = Node4 { boxes: Vec::new(), data: Vec::new(), leaf, depth: 1, parent, leaves: 0 };
        let mut all = Bounds::empty();
        nodes.push(Node4 { boxes: Vec::new(), data: Vec::new(), leaf, depth: 1, parent, leaves: 0 });
        if leaf {
            for &s in &items {
                all.merge(&secs[s].bounds);
                node.boxes.push(secs[s].bounds);
                node.data.push(s as i32);
            }
            node.leaves = items.len() as u32;
        } else {
            let groups = if items.len() <= 4 { vec![items] } else { quarters(&items, &|s| secs[s].bounds) };
            for g in groups {
                let (child, b) = build(nodes, g, secs, me as u32);
                all.merge(&b);
                node.boxes.push(b);
                node.data.push(child as i32);
                node.depth = node.depth.max(nodes[child].depth + 1);
                node.leaves += nodes[child].leaves;
            }
        }
        nodes[me] = node;
        (me, all)
    }
    let none = Node4 { boxes: Vec::new(), data: Vec::new(), leaf: false, depth: 0, parent: 0, leaves: 0 };
    let mut nodes = vec![none];
    build(&mut nodes, (0..secs.len()).collect(), secs, 0);
    nodes
}

/// Whether a triangle is wider than a section on some axis.
fn is_wide(vertices: &[V3], t: &[u32; 3]) -> bool {
    let mut b = Bounds::empty();
    t.iter().for_each(|&i| b.add(vertices[i as usize]));
    (0..3).any(|k| b.hi[k] - b.lo[k] > WIDE)
}

/// A triangle's edge `e` (from corner `e` to the next): its key, the same from either side.
fn edge_key(t: &[u32; 3], e: usize) -> (u32, u32) {
    let (a, b) = (t[e], t[(e + 1) % 3]);
    (a.min(b), a.max(b))
}

/// The triangle `t` cut at the middles of its edges that have one (`mids[e]`, an edge's middle), its winding kept.
fn split(t: [u32; 3], mids: [Option<u32>; 3], out: &mut Vec<[u32; 3]>) {
    let cuts = mids.iter().flatten().count();
    // (turned so the cuts come first: one cut is edge 0, two are edges 0 and 1)
    let turn = match cuts {
        1 => mids.iter().position(Option::is_some).unwrap_or(0),
        2 => mids.iter().position(Option::is_none).map_or(0, |k| (k + 1) % 3),
        _ => 0,
    };
    let v: [u32; 3] = core::array::from_fn(|k| t[(k + turn) % 3]);
    let m: [Option<u32>; 3] = core::array::from_fn(|k| mids[(k + turn) % 3]);
    match (m[0], m[1], m[2]) {
        (None, None, None) => out.push(t),
        (Some(a), None, None) => out.extend([[v[0], a, v[2]], [a, v[1], v[2]]]),
        (Some(a), Some(b), None) => out.extend([[a, v[1], b], [v[0], a, b], [v[0], b, v[2]]]),
        (Some(a), Some(b), Some(c)) => out.extend([[v[0], a, c], [a, v[1], b], [c, b, v[2]], [a, b, c]]),
        _ => out.push(t),
    }
}

/// The mesh with its corners at one place made one: a model's file repeats a corner for each of its normals or texture
/// places, and a side is found as one from both its triangles only by the same two corners.
pub(super) fn welded(m: &Mesh) -> Mesh {
    let mut at: HashMap<[u32; 3], u32> = HashMap::with_capacity(m.vertices.len());
    let mut vertices: Vec<V3> = Vec::with_capacity(m.vertices.len());
    let index: Vec<u32> = m
        .vertices
        .iter()
        .map(|v| {
            // (+0.0: -0 and 0 one place)
            *at.entry(v.map(|c| (c + 0.0).to_bits())).or_insert_with(|| {
                vertices.push(*v);
                (vertices.len() - 1) as u32
            })
        })
        .collect();
    let corner = |i: u32| index.get(i as usize).copied().unwrap_or(i);
    let triangles = m.triangles.iter().map(|t| t.map(corner)).collect();
    Mesh { vertices, triangles, materials: m.materials.clone() }
}

/// [`cut_wide`] of a mesh whose corners are checked first ([`build`] refuses the same). More than `most`: no triangle.
pub(super) fn cut(m: &Mesh, most: usize) -> R<Mesh> {
    if m.triangles.iter().flatten().any(|&i| i as usize >= m.vertices.len()) {
        return bad("a triangle's corner is not one of its vertices");
    }
    if m.vertices.iter().flatten().any(|c| !c.is_finite() || c.abs() > FAR) {
        return bad(format!("a corner is over {FAR} m from the map's middle"));
    }
    if m.triangles.is_empty() {
        return bad("it has no triangles");
    }
    Ok(cut_wide(m, most).unwrap_or_default())
}

/// The mesh with the longest side of each triangle too wide for a section cut at its middle, round after round until each
/// fits. Each side is cut once a round, for the triangles on both of its sides, so no gap opens (its corners welded
/// first, so a side whose corners the file repeats is still one). Refused when that makes more than `most` triangles (a
/// huge triangle, a ground plane kilometres across, is thousands).
fn cut_wide(m: &Mesh, most: usize) -> R<Mesh> {
    let mut out = welded(m);
    let refuse = || {
        bad(format!(
            "cut to sections of {EXTENT} m, its triangles are more than {most}: cut its large triangles in the model"
        ))
    };
    loop {
        let mut cut: Vec<(u32, u32)> = Vec::new();
        for t in out.triangles.iter().filter(|t| is_wide(&out.vertices, t)) {
            let side = |e: usize| {
                let (p, q) = (out.vertices[t[e] as usize], out.vertices[t[(e + 1) % 3] as usize]);
                (0..3).map(|k| f64::from(p[k] - q[k]).powi(2)).sum::<f64>()
            };
            let e = (0..3).max_by(|&i, &j| side(i).total_cmp(&side(j))).unwrap_or(0);
            cut.push(edge_key(t, e));
        }
        if cut.is_empty() {
            return Ok(out);
        }
        cut.sort_unstable();
        cut.dedup();

        let mut middles: HashMap<(u32, u32), u32> = HashMap::with_capacity(cut.len());
        for (a, b) in cut {
            let (p, q) = (out.vertices[a as usize], out.vertices[b as usize]);
            out.vertices.push(core::array::from_fn(|k| (p[k] + q[k]) * 0.5));
            middles.insert((a, b), (out.vertices.len() - 1) as u32);
        }
        let mut next = Mesh { vertices: core::mem::take(&mut out.vertices), ..Mesh::default() };
        for (&t, &mat) in out.triangles.iter().zip(&out.materials) {
            let before = next.triangles.len();
            split(t, core::array::from_fn(|e| middles.get(&edge_key(&t, e)).copied()), &mut next.triangles);
            next.materials.resize(next.materials.len() + next.triangles.len() - before, mat);
            if next.triangles.len() > most {
                return refuse();
            }
        }
        out = next;
    }
}

/// A shape's objects: its `DATA`, and its items (types by the tagfile they go into).
pub struct Built {
    /// The objects.
    pub data: Vec<u8>,
    /// The items, the first all zero.
    pub items: Vec<[u32; 3]>,
    /// The bits of its shape keys.
    pub key_bits: u8,
    /// The box round its corners as the file holds them (cut and on the steps).
    pub(super) bounds: Bounds,
}

/// The mesh made a shape, for a tagfile of `tag0`'s classes. `materials`: how many the body has.
pub fn build(m: &Mesh, tag0: &Chunk, materials: usize) -> R<Built> {
    if m.triangles.is_empty() {
        return bad("it has no triangles");
    }
    if m.materials.len() != m.triangles.len() || m.materials.iter().any(|&t| usize::from(t) >= materials) {
        return bad("a triangle's material is not one of the list");
    }
    if m.triangles.iter().flatten().any(|&i| i as usize >= m.vertices.len()) {
        return bad("a triangle's corner is not one of its vertices");
    }
    if m.vertices.iter().flatten().any(|c| !c.is_finite() || c.abs() > FAR) {
        return bad(format!("a corner is over {FAR} m from the map's middle"));
    }
    // (cut first, then each corner on the steps: at most 1 mm away)
    let mut m = cut_wide(m, CUT)?;
    for c in m.vertices.iter_mut().flatten() {
        *c = (*c * STEPS).round() / STEPS;
    }
    // (a triangle the steps made a line or a point is none: the game's own files have no such, and a section's tree is not
    // made over it)
    let flat: Vec<bool> = m
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.vertices[i as usize].map(f64::from));
            let (u, v): ([f64; 3], [f64; 3]) =
                (core::array::from_fn(|k| b[k] - a[k]), core::array::from_fn(|k| c[k] - a[k]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            n.iter().all(|c| *c == 0.0)
        })
        .collect();
    let mut at = 0;
    m.triangles.retain(|_| {
        at += 1;
        !flat[at - 1]
    });
    at = 0;
    m.materials.retain(|_| {
        at += 1;
        !flat[at - 1]
    });
    if m.triangles.is_empty() {
        return bad("all its triangles are smaller than a millimetre");
    }
    let secs = sections(&m);
    if secs.len() > 1 << 22 {
        return bad("it has too many triangles");
    }
    let mut bounds = Bounds::empty();
    secs.iter().for_each(|s| bounds.merge(&s.bounds));
    let mut built = lay_out(&secs, tag0)?;
    built.bounds = bounds;
    Ok(built)
}

/// Where the parts go, as the game's files have them: the shape, the materials' entries, the top tree, the sections, then
/// each 1,024 sections' trees, primitives, vertices and interior bits, each at 16 bytes.
fn lay_out(secs: &[Section], tag0: &Chunk) -> R<Built> {
    let n = secs.len();
    let a16 = |n: usize| (n + 15) & !15;
    // the materials: an entry where it changes, then the end
    let mut tags: Vec<(u32, u16)> = Vec::new();
    for (si, s) in secs.iter().enumerate() {
        for (p, &t) in s.materials.iter().enumerate() {
            if tags.last().is_none_or(|(_, last)| *last != t) {
                tags.push(((si as u32) << 9 | (p as u32) << 1, t));
            }
        }
    }
    tags.push((((n as u32 + 1) << 9) - 2, 0xFFFF));
    let top = top_tree(secs);
    let mut trees = Vec::with_capacity(n);
    for s in secs {
        let (step, start) = grid(&s.bounds);
        let mut t = Tree8 { of: s, step, start, nodes: Vec::new() };
        t.build((0..s.prims.len()).collect());
        check(&t.nodes, s.prims.len())?;
        trees.push(t);
    }
    let tags_at = SHAPE;
    let top_at = a16(tags_at + 8 * tags.len());
    let secs_at = a16(top_at + NODE4 * top.len());
    let mut at = a16(secs_at + SECTION * n);
    // each section's four arrays: where, and their bytes
    let size = |i: usize, part: usize| match part {
        0 => NODE8 * trees[i].nodes.len(),
        1 => 4 * secs[i].prims.len(),
        2 => 6 * secs[i].vertices.len(),
        _ => (2 * secs[i].prims.len()).div_ceil(8),
    };
    let mut places = vec![[0usize; 4]; n];
    for block in (0..n).step_by(BLOCK) {
        for part in 0..4 {
            for (i, place) in places.iter_mut().enumerate().skip(block).take(BLOCK) {
                place[part] = at;
                at = a16(at + size(i, part));
            }
        }
    }
    let mut d = vec![0u8; at];
    let key_bits = (usize::BITS - (n - 1).leading_zeros()) as u8 + 9;
    d[0x18] = 7; // (a mesh)
    d[0x19] = 2;
    put_u16(&mut d, 0x1A, 0x4000);
    d[0x1C] = key_bits;
    put_u32(&mut d, 0x38, u32::MAX);
    for k in 0..3 {
        put_f32(&mut d, 0x40 + 4 * k, STEPS);
        put_f32(&mut d, 0x50 + 4 * k, 1.0 / STEPS);
    }
    let view = |d: &mut [u8], field: usize, to: usize, count: usize| {
        put_u32(d, field, (to as i64 - field as i64) as i32 as u32);
        put_u32(d, field + 4, count as u32);
    };
    view(&mut d, 0x60, tags_at, tags.len());
    d[0x68..0x70].copy_from_slice(&(top_at as u64 - 0x68).to_le_bytes());
    put_u32(&mut d, 0x70, top.len() as u32);
    put_u32(&mut d, 0x78, 1); // (the root)
    d[0x84] = 1; // (compact)
    view(&mut d, 0x88, secs_at, n);
    for (i, (key, tag)) in tags.iter().enumerate() {
        put_u32(&mut d, tags_at + 8 * i, *key);
        put_u16(&mut d, tags_at + 8 * i + 4, *tag);
    }
    for (i, node) in top.iter().enumerate() {
        d[top_at + NODE4 * i..top_at + NODE4 * (i + 1)].copy_from_slice(&node.bytes());
    }
    for (i, (s, t)) in secs.iter().zip(&trees).enumerate() {
        let so = secs_at + SECTION * i;
        let counts = [t.nodes.len(), s.prims.len(), size(i, 2), size(i, 3)];
        for part in 0..4 {
            view(&mut d, so + 8 * part, places[i][part], counts[part]);
        }
        let off: [i32; 3] = core::array::from_fn(|k| (s.bounds.lo[k] * STEPS).round() as i32);
        for (k, o) in off.iter().enumerate() {
            put_u32(&mut d, so + 0x20 + 4 * k, *o as u32);
            put_f32(&mut d, so + 0x2C + 4 * k, t.step[k]);
            put_u16(&mut d, so + 0x38 + 2 * k, t.start[k] as u16);
        }
        for (k, node) in t.nodes.iter().enumerate() {
            let o = places[i][0] + NODE8 * k;
            d[o..o + NODE8].copy_from_slice(node);
        }
        for (k, p) in s.prims.iter().enumerate() {
            let o = places[i][1] + 4 * k;
            d[o..o + 4].copy_from_slice(p);
        }
        for (v, p) in s.vertices.iter().enumerate() {
            for k in 0..3 {
                let Ok(q) = u16::try_from((p[k] * STEPS).round() as i32 - off[k]) else {
                    return bad("a section is wider than its corners hold");
                };
                put_u16(&mut d, places[i][2] + 6 * v + 2 * k, q);
            }
        }
    }
    // the items, in the objects' order (an empty array has none)
    let ty = |name: &str| class(tag0, name);
    let mut items = vec![[0, 0, 0], [ty("hknpMeshShape")? | 0x10 << 24, 0, 1]];
    let mut array = |t: u32, o: usize, count: usize| {
        if count > 0 {
            items.push([t | 0x20 << 24, o as u32, count as u32]);
        }
    };
    array(ty("hknpMeshShape::ShapeTagTableEntry")?, tags_at, tags.len());
    array(ty("hkcdSimdTreeNamespace::Node")?, top_at, top.len());
    array(ty("hknpMeshShape::GeometrySection")?, secs_at, n);
    let bytes = ty("hkUint8")?;
    let types = [ty("hknpAabb8TreeNode")?, ty("hknpMeshShape::GeometrySection::Primitive")?, bytes, bytes];
    for block in (0..n).step_by(BLOCK) {
        for (part, t) in types.into_iter().enumerate() {
            for i in block..(block + BLOCK).min(n) {
                let count = match part {
                    0 => trees[i].nodes.len(),
                    1 => secs[i].prims.len(),
                    _ => size(i, part),
                };
                array(t, places[i][part], count);
            }
        }
    }
    Ok(Built { data: d, items, key_bits, bounds: Bounds::empty() })
}

/// A section's tree walked as the game walks it: every primitive reached once, every node at most once.
fn check(nodes: &[[u8; NODE8]], prims: usize) -> R {
    let (mut seen, mut reached) = (vec![false; nodes.len()], vec![0u32; prims]);
    let mut stack = vec![0usize];
    while let Some(i) = stack.pop() {
        let Some(node) = nodes.get(i).filter(|_| !seen[i]) else {
            return bad("its tree goes astray");
        };
        seen[i] = true;
        let leaf = node[26] > node[27];
        for k in (0..4).filter(|&k| node[k] <= node[4 + k]) {
            let to = usize::from(node[24 + k]);
            if !leaf {
                stack.push(to);
            } else if let Some(r) = reached.get_mut(to) {
                *r += 1;
            } else {
                return bad("its tree names a primitive it does not have");
            }
        }
    }
    if reached.iter().any(|&r| r != 1) {
        return bad("its tree does not reach each of its primitives once");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::testkit::{CLASSES, tag0};
    use super::*;
    use crate::bin::{u16_at, u32_at};

    /// The triangles of a shape's data, as the game reads them, each with its material.
    pub(crate) fn read(d: &[u8]) -> Vec<([V3; 3], u16)> {
        let view = |at: usize| {
            let to = at as i64 + i64::from(u32_at(d, at).unwrap() as i32);
            (to as usize, u32_at(d, at + 4).unwrap() as usize)
        };
        let (tag_at, tag_n) = view(0x60);
        let tags: Vec<(u32, u16)> =
            (0..tag_n).map(|i| (u32_at(d, tag_at + 8 * i).unwrap(), u16_at(d, tag_at + 8 * i + 4).unwrap())).collect();
        let (sec_at, sec_n) = view(0x88);
        let mut out = Vec::new();
        for s in 0..sec_n {
            let so = sec_at + SECTION * s;
            let ((prims, n), (verts, _)) = (view(so + 8), view(so + 16));
            let corner = |v: u8| -> V3 {
                core::array::from_fn(|k| {
                    let off = u32_at(d, so + 0x20 + 4 * k).unwrap() as i32;
                    let q = u16_at(d, verts + 6 * usize::from(v) + 2 * k).unwrap();
                    (off + i32::from(q)) as f32 / STEPS
                })
            };
            for p in 0..n {
                let v = &d[prims + 4 * p..prims + 4 * p + 4];
                let key = (s as u32) << 9 | (p as u32) << 1;
                let tag = tags.iter().rev().find(|(k, _)| *k <= key).unwrap().1;
                out.push(([corner(v[0]), corner(v[1]), corner(v[2])], tag));
                if v[2] != v[3] {
                    out.push(([corner(v[0]), corner(v[2]), corner(v[3])], tag));
                }
            }
        }
        out
    }

    /// A square ground of `side` cells of a metre each, two triangles a cell, its materials by its halves.
    fn ground(side: u32) -> Mesh {
        let mut m = Mesh::default();
        for z in 0..=side {
            for x in 0..=side {
                m.vertices.push([x as f32, ((x + z) % 3) as f32 * 0.25, z as f32]);
            }
        }
        for z in 0..side {
            for x in 0..side {
                let a = z * (side + 1) + x;
                let (b, c, e) = (a + side + 1, a + side + 2, a + 1);
                m.triangles.extend([[a, b, c], [a, c, e]]);
                m.materials.extend([u16::from(x * 2 >= side); 2]);
            }
        }
        m
    }

    #[test]
    fn a_ground_reads_back_as_it_was() {
        let m = ground(40);
        let b = build(&m, &tag0(&CLASSES, Vec::new(), &[]), 2).unwrap();
        let key = |t: &[V3; 3], mat: u16| {
            let mut v: Vec<[i32; 3]> = t.iter().map(|p| p.map(|c| (c * STEPS) as i32)).collect();
            v.sort_unstable();
            (v, mat)
        };
        let mut want: Vec<_> =
            m.triangles.iter().zip(&m.materials).map(|(t, &k)| key(&t.map(|i| m.vertices[i as usize]), k)).collect();
        let mut got: Vec<_> = read(&b.data).iter().map(|(t, k)| key(t, *k)).collect();
        want.sort_unstable();
        got.sort_unstable();
        assert_eq!(got, want);
        assert_eq!(b.data[0x18], 7);
        assert!(b.key_bits > 9, "1,600 quads are several sections");
        assert!(b.items.iter().skip(1).is_sorted_by_key(|i| i[1]), "the items are in the objects' order");
    }

    #[test]
    fn a_wide_triangle_is_cut_and_keeps_its_place() {
        let m = Mesh {
            vertices: vec![[-200.0, 5.0, -200.0], [-200.0, 5.0, 300.0], [300.0, 5.0, -200.0]],
            triangles: vec![[0, 1, 2]],
            materials: vec![0],
        };
        let b = build(&m, &tag0(&CLASSES, Vec::new(), &[]), 1).unwrap();
        let tris = read(&b.data);
        assert!(tris.len() > 8);
        let area = |t: &[V3; 3]| {
            let (u, v) = ([t[1][0] - t[0][0], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][2] - t[0][2]]);
            f64::from((u[0] * v[1] - u[1] * v[0]).abs()) / 2.0
        };
        let all: f64 = tris.iter().map(|(t, _)| area(t)).sum();
        assert!((all - 125_000.0).abs() < 10.0, "{all}");
        assert!(tris.iter().flat_map(|(t, _)| t).all(|p| p[1] == 5.0));
    }

    #[test]
    fn a_triangle_cut_past_the_most_is_refused() {
        // (a side at the model's edge makes one more triangle when it is cut, not two: just as many as allowed)
        let edge = Mesh {
            vertices: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 130.0], [10.0, 0.0, 65.0]],
            triangles: vec![[0, 1, 2]],
            materials: vec![0],
        };
        assert_eq!(cut_wide(&edge, 2).unwrap().triangles.len(), 2);
        assert!(cut_wide(&edge, 1).is_err());
        // (a 2 km triangle is cut into some hundreds: refused under a small limit, taken under the model's)
        let m = Mesh {
            vertices: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 2000.0], [2000.0, 0.0, 0.0]],
            triangles: vec![[0, 1, 2]],
            materials: vec![0],
        };
        let e = cut_wide(&m, 100).unwrap_err();
        assert!(e.to_string().contains("more than 100"), "{e}");
        let cut = cut_wide(&m, CUT).unwrap();
        assert!(cut.triangles.len() > 100 && cut.triangles.len() < CUT, "{}", cut.triangles.len());
        // (many wide ones in a model well under the most: refused, not made)
        let mut big = Mesh::default();
        for k in 0..64u32 {
            let y = k as f32;
            big.vertices.extend([[-15000.0, y, -15000.0], [-15000.0, y, 15000.0], [15000.0, y, -15000.0]]);
            big.triangles.push([3 * k, 3 * k + 1, 3 * k + 2]);
            big.materials.push(0);
        }
        let Err(e) = build(&big, &tag0(&CLASSES, Vec::new(), &[]), 1) else {
            panic!("a model cut past the most was built")
        };
        assert!(e.to_string().contains("cut its large triangles"), "{e}");
    }

    #[test]
    fn a_side_whose_corners_the_file_repeats_is_cut_for_both_its_triangles() {
        // (a wide triangle over a-b, and below it one whose longest side is a-d: it has a and b as copies of its own, as
        // a model's file does for a corner of two normals; cut, they are what the same two with shared corners are)
        let (a, b, c, d) = ([0.0, 0.0, 0.0], [200.0, 0.0, 0.0], [100.0, 0.0, 10.0], [100.0, 0.0, -500.0]);
        let shared = Mesh { vertices: vec![a, b, c, d], triangles: vec![[0, 2, 1], [0, 1, 3]], materials: vec![0, 0] };
        let copies =
            Mesh { vertices: vec![a, b, c, a, b, d], triangles: vec![[0, 2, 1], [3, 4, 5]], materials: vec![0, 0] };
        let corners = |m: &Mesh| {
            let mut t: Vec<[[u32; 3]; 3]> =
                m.triangles.iter().map(|t| t.map(|i| m.vertices[i as usize].map(f32::to_bits))).collect();
            t.sort_unstable();
            t
        };
        let (one, two) = (cut_wide(&shared, CUT).unwrap(), cut_wide(&copies, CUT).unwrap());
        assert!(one.triangles.len() > 2);
        assert_eq!(corners(&two), corners(&one), "cut at the same places on both sides of a-b");
        assert_eq!(two.vertices.len(), one.vertices.len(), "the copies are one corner");
    }

    #[test]
    fn a_side_cut_for_a_wide_triangle_is_cut_for_its_narrow_neighbour_too() {
        // (the first is 121 m wide and its longest side is a-b; the second, over a-b, is 110 m each way and needs no cut
        // of its own: left whole, its side would pass over the first's new corner, a gap in the floor)
        let (a, b) = ([0.0, 0.0, 0.0], [110.0, 0.0, 110.0]);
        let m = Mesh {
            vertices: vec![a, b, [121.0, 0.0, 0.0], [0.0, 0.0, 110.0]],
            triangles: vec![[0, 1, 2], [1, 0, 3]],
            materials: vec![0, 1],
        };
        let wide: Vec<bool> = m.triangles.iter().map(|t| is_wide(&m.vertices, t)).collect();
        assert_eq!(wide, [true, false]);
        let cut = cut_wide(&m, CUT).unwrap();
        assert_eq!(cut.materials.iter().filter(|t| **t == 1).count(), 2, "the narrow one is cut where the wide one is");
        // (every side is the outline's, met once, or between two triangles, met by both)
        let mut sides: HashMap<(u32, u32), usize> = HashMap::new();
        for t in &cut.triangles {
            (0..3).for_each(|e| *sides.entry(edge_key(t, e)).or_default() += 1);
        }
        let on_ab = |v: u32| cut.vertices[v as usize][0] == cut.vertices[v as usize][2];
        let along: Vec<usize> = sides.iter().filter(|((p, q), _)| on_ab(*p) && on_ab(*q)).map(|(_, n)| *n).collect();
        assert_eq!(along, vec![2; along.len()], "each piece of a-b is a side of one triangle on either side");
        assert!(along.len() >= 2);
    }

    #[test]
    fn a_quad_wider_than_a_section_is_two_triangles() {
        // (two triangles, each 100 m across, whose quad is 200 m: a b c and a c d, b and d on either side of a-c)
        let m = Mesh {
            vertices: vec![[0.0, 0.0, 0.0], [-100.0, 0.0, 50.0], [0.0, 0.0, 100.0], [100.0, 0.0, 50.0]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            materials: vec![0, 0],
        };
        assert_eq!(primitives(&m), [([0, 1, 2, 2], 0), ([0, 2, 3, 3], 0)]);
        let b = build(&m, &tag0(&CLASSES, Vec::new(), &[]), 1).unwrap();
        assert_eq!(read(&b.data).len(), 2);
        // (a narrower pair is still one quad)
        let small = Mesh { vertices: m.vertices.iter().map(|v| v.map(|c| c / 4.0)).collect(), ..m };
        assert_eq!(primitives(&small), [([0, 1, 2, 3], 0)]);
    }

    #[test]
    fn a_triangle_the_steps_flatten_is_left_out_and_the_box_is_the_shapes() {
        // (the second is a 0.4 mm sliver: on the 1/512 m steps its corners are in a line)
        let m = Mesh {
            vertices: vec![
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 4.0],
                [4.0, 0.0, 0.0],
                [10.0, 0.0, 10.0],
                [10.0, 0.0, 10.0004],
                [10.0004, 0.0, 10.0],
            ],
            triangles: vec![[0, 1, 2], [3, 4, 5]],
            materials: vec![0, 0],
        };
        let b = build(&m, &tag0(&CLASSES, Vec::new(), &[]), 1).unwrap();
        assert_eq!(read(&b.data).len(), 1);
        assert_eq!((b.bounds.lo, b.bounds.hi), ([0.0; 3], [4.0, 0.0, 4.0]));
        let mut all = m;
        all.triangles.remove(0);
        all.materials.remove(0);
        let Err(e) = build(&all, &tag0(&CLASSES, Vec::new(), &[]), 1) else { panic!("a sliver was built") };
        assert!(e.to_string().contains("smaller than a millimetre"), "{e}");
    }

    #[test]
    fn what_is_no_collision() {
        let tag = tag0(&CLASSES, Vec::new(), &[]);
        assert!(build(&Mesh::default(), &tag, 1).is_err());
        let mut m = ground(2);
        assert!(build(&m, &tag, 1).is_err(), "the second material is not one");
        m.vertices[0][0] = f32::NAN;
        assert!(build(&m, &tag, 2).is_err());
        assert!(
            build(&ground(2), &tag0(&["hknpMeshShape"], Vec::new(), &[]), 2).is_err(),
            "a game without the classes"
        );
        assert!(check(&[[0; NODE8]], 1).is_err(), "a tree that leads to itself");
    }
}
