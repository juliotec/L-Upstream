//! The Havok tagfile (`TAG0`, SDK 2025.2) of one group of a static compound: an `hknpCompoundShape` whose instances
//! are `hknpMeshShape`s, each of one geometry section. Arrays are relative (`hkRelArray`: an offset from the field
//! itself, then the count), so the file has no patch table; its item table lists each object and array.
//!
//! The data is laid out as the game's files are: the compound, the arrays it holds, then each instance's mesh with
//! its whole subtree (its tag table, its tree's nodes, its section, then the section's arrays), every block on 16
//! bytes. The items list the compound, its two arrays, every mesh, then each mesh's arrays in turn.

use super::edit::half_up;
use super::mesh::Mesh;
use super::schema::{BODIES, HASHES, POINTERS, TYPES};

/// The SDK version a file carries.
const SDK: &[u8; 8] = b"20250200";

/// The types the item table names, by their index in [`TYPES`].
const COMPOUND: u32 = 1;
const NODE: u32 = 7;
const BYTE: u32 = 19;
const INSTANCE: u32 = 48;
const MESH: u32 = 60;
const TAG: u32 = 63;
const SECTION: u32 = 65;
const AABB8: u32 = 69;
const PRIMITIVE: u32 = 71;
const OBJECT: u32 = 0x10 << 24;
const ARRAY: u32 = 0x20 << 24;

/// An empty lane of a tree node: the game's lowest and highest (`ee ff 7f 7f`, `ee ff 7f ff`).
const EMPTY_LO: [u8; 4] = [0xee, 0xff, 0x7f, 0x7f];
const EMPTY_HI: [u8; 4] = [0xee, 0xff, 0x7f, 0xff];

/// Havok's packed integer: 7 bits in one byte, 14 in two (`10xxxxxx`), 21 in three (`110xxxxx`), 27 in four
/// (`11100xxx`), 35 in five (`11101xxx`), else nine (`f9` and 8 bytes), big-endian after the first.
pub(super) fn packed(out: &mut Vec<u8>, v: u64) {
    match v {
        0..0x80 => out.push(v as u8),
        0x80..0x4000 => out.extend([0x80 | (v >> 8) as u8, v as u8]),
        0x4000..0x20_0000 => out.extend([0xc0 | (v >> 16) as u8, (v >> 8) as u8, v as u8]),
        0x20_0000..0x800_0000 => out.extend([0xe0 | (v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]),
        0x800_0000..0x8_0000_0000 => {
            out.push(0xe8 | (v >> 32) as u8);
            out.extend((v as u32).to_be_bytes());
        }
        _ => {
            out.push(0xf9);
            out.extend(v.to_be_bytes());
        }
    }
}

/// A section: its length word (the two flag bits: `01` a leaf, `00` one of sections) and signature, then `payload`.
fn section(sig: &[u8; 4], payload: &[u8], leaf: bool) -> Vec<u8> {
    let size = (payload.len() + 8) as u32 | if leaf { 0x4000_0000 } else { 0 };
    let mut out = size.to_be_bytes().to_vec();
    out.extend(sig);
    out.extend(payload);
    out
}

fn pad4(b: &mut Vec<u8>, with: u8) {
    while !b.len().is_multiple_of(4) {
        b.push(with);
    }
}

/// The TYPE section of [`super::schema`]: the strings in the order the game interns them (a type's name, its
/// parameters' names, a type parameter's own type right after it), the type list, the bodies, the hashes.
pub(super) fn types() -> Vec<u8> {
    let mut tstr: Vec<&str> = Vec::new();
    fn intern<'a>(l: &mut Vec<&'a str>, s: &'a str) -> u64 {
        match l.iter().position(|x| *x == s) {
            Some(i) => i as u64,
            None => {
                l.push(s);
                (l.len() - 1) as u64
            }
        }
    }
    fn visit(i: usize, seen: &mut [bool], l: &mut Vec<&str>) {
        if i == 0 || seen[i] {
            return;
        }
        seen[i] = true;
        let (name, params) = TYPES[i - 1];
        intern(l, name);
        for (p, v) in params {
            intern(l, p);
            if p.starts_with('t') {
                visit(*v as usize, seen, l);
            }
        }
    }
    let mut seen = vec![false; TYPES.len() + 1];
    for i in 1..=TYPES.len() {
        visit(i, &mut seen, &mut tstr);
    }
    let mut tna = Vec::new();
    packed(&mut tna, TYPES.len() as u64 + 1);
    for (name, params) in TYPES {
        packed(&mut tna, intern(&mut tstr, name));
        packed(&mut tna, params.len() as u64);
        for (p, v) in *params {
            packed(&mut tna, intern(&mut tstr, p));
            packed(&mut tna, *v);
        }
    }
    pad4(&mut tna, 0);
    let mut fstr: Vec<&str> = Vec::new();
    let mut tb = Vec::new();
    for &(i, parent, flags, format, sub, version, size, align, tflags, count, members, ifaces) in BODIES {
        for v in [i, parent, flags] {
            packed(&mut tb, v);
        }
        if flags & 1 != 0 {
            packed(&mut tb, format);
        }
        if flags & 2 != 0 {
            packed(&mut tb, sub);
        }
        if flags & 4 != 0 {
            packed(&mut tb, version);
        }
        if flags & 8 != 0 {
            packed(&mut tb, size);
            packed(&mut tb, align);
        }
        if flags & 16 != 0 {
            packed(&mut tb, tflags);
        }
        if flags & 32 != 0 {
            packed(&mut tb, count);
            for &(name, fl, offset, ty) in members {
                let n = intern(&mut fstr, name);
                for v in [n, fl, offset, ty] {
                    packed(&mut tb, v);
                }
            }
        }
        if flags & 64 != 0 {
            packed(&mut tb, ifaces.len() as u64);
            for &(a, v) in ifaces {
                packed(&mut tb, a);
                packed(&mut tb, v);
            }
        }
    }
    pad4(&mut tb, 0);
    let mut th = Vec::new();
    packed(&mut th, HASHES.len() as u64);
    for &(i, h) in HASHES {
        packed(&mut th, i);
        th.extend(h.to_le_bytes());
    }
    pad4(&mut th, 0);
    // (the string tables: each NUL-ended, padded with 0xff as the game's)
    let strings = |l: &[&str]| {
        let mut b: Vec<u8> = l.iter().flat_map(|s| s.bytes().chain([0])).collect();
        pad4(&mut b, 0xff);
        b
    };
    let mut body = section(b"TPTR", &vec![0; POINTERS], true);
    body.extend(section(b"TST1", &strings(&tstr), true));
    body.extend(section(b"TNA1", &tna, true));
    body.extend(section(b"FST1", &strings(&fstr), true));
    body.extend(section(b"TBDY", &tb, true));
    body.extend(section(b"THSH", &th, true));
    body.extend(section(b"TPAD", &[], true));
    section(b"TYPE", &body, false)
}

/// One instance of the compound: its mesh, where the mesh's centre is, its shape tag (the body it is).
pub(super) struct Instance<'m> {
    pub mesh: &'m Mesh,
    pub tag: u16,
}

fn put(d: &mut [u8], at: usize, b: &[u8]) {
    d[at..at + b.len()].copy_from_slice(b);
}
fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}
/// An `hkRelArray` (offset i64, count, capacity 0) or, as a view, an `hkRelArrayView` (offset i32, count).
fn rel(d: &mut [u8], field: usize, target: usize, count: usize, view: bool) {
    let off = if count == 0 { 0 } else { target as i64 - field as i64 };
    if view {
        put(d, field, &(off as i32).to_le_bytes());
        put(d, field + 4, &(count as u32).to_le_bytes());
    } else {
        put(d, field, &off.to_le_bytes());
        put(d, field + 8, &(count as u32).to_le_bytes());
    }
}

/// An `hkcdSimdTree` node: up to four lanes (an index, its box), a leaf's lanes leaves' indices, an inner node's its
/// children's.
pub(super) struct TreeNode {
    pub lanes: Vec<(u32, [f32; 3], [f32; 3])>,
    pub leaf: bool,
    pub depth: u8,
    pub parent: u32,
    pub leaves: u32,
}

fn tree_node(d: &mut [u8], at: usize, n: Option<&TreeNode>) {
    for axis in 0..3 {
        for c in 0..4 {
            let lane = n.and_then(|n| n.lanes.get(c));
            put(d, at + 32 * axis + 4 * c, &lane.map_or(EMPTY_LO, |l| l.1[axis].to_le_bytes()));
            put(d, at + 32 * axis + 16 + 4 * c, &lane.map_or(EMPTY_HI, |l| l.2[axis].to_le_bytes()));
        }
    }
    let Some(n) = n else { return };
    for c in 0..4 {
        let v = n.lanes.get(c).map_or(if n.leaf { u32::MAX } else { 0 }, |l| l.0);
        put(d, at + 96 + 4 * c, &v.to_le_bytes());
    }
    put(d, at + 116, &[u8::from(n.leaf), n.depth]);
    put(d, at + 120, &n.parent.to_le_bytes());
    put(d, at + 124, &n.leaves.to_le_bytes());
}

/// An `hkcdSimdTree` over boxes (index, low, high): node 0 empty, node 1 the root; up to four a leaf, an inner node
/// over up to four groups split along the longest axis of their centres. `wrap`: the root an inner node even over one
/// leaf node (a mesh's tree, as the game's); else the root a leaf node when it can be (a compound's).
pub(super) fn tree(items: &[(u32, [f32; 3], [f32; 3])], wrap: bool) -> Vec<Option<TreeNode>> {
    fn build(
        items: &[(u32, [f32; 3], [f32; 3])],
        parent: u32,
        wrap: bool,
        nodes: &mut Vec<Option<TreeNode>>,
    ) -> (u32, u8, u32) {
        let i = nodes.len() as u32;
        nodes.push(None);
        if items.len() <= 4 && !(wrap && parent == 0) {
            nodes[i as usize] =
                Some(TreeNode { lanes: items.to_vec(), leaf: true, depth: 1, parent, leaves: items.len() as u32 });
            return (i, 1, items.len() as u32);
        }
        let centre = |it: &(u32, [f32; 3], [f32; 3]), k: usize| (it.1[k] + it.2[k]) / 2.0;
        let spread = |k: usize| {
            let (lo, hi) =
                items.iter().fold((f32::MAX, f32::MIN), |(a, b), it| (a.min(centre(it, k)), b.max(centre(it, k))));
            hi - lo
        };
        let axis = (0..3).max_by(|&a, &b| spread(a).total_cmp(&spread(b))).unwrap_or(0);
        let mut sorted = items.to_vec();
        sorted.sort_by(|a, b| centre(a, axis).total_cmp(&centre(b, axis)));
        let per = sorted.len().div_ceil(4).max(1);
        let mut lanes = Vec::new();
        let (mut depth, mut leaves) = (0, 0);
        for g in sorted.chunks(per) {
            let (c, dd, n) = build(g, i, wrap, nodes);
            let lo = [0, 1, 2].map(|k| g.iter().map(|it| it.1[k]).fold(f32::MAX, f32::min));
            let hi = [0, 1, 2].map(|k| g.iter().map(|it| it.2[k]).fold(f32::MIN, f32::max));
            lanes.push((c, lo, hi));
            depth = depth.max(dd);
            leaves += n;
        }
        nodes[i as usize] = Some(TreeNode { lanes, leaf: false, depth: depth + 1, parent, leaves });
        (i, depth + 1, leaves)
    }
    let mut nodes = vec![None];
    build(items, 0, wrap, &mut nodes);
    nodes
}

const fn align16(n: usize) -> usize {
    n.div_ceil(16) * 16
}

/// The tagfile of a compound of `instances` (at most 2^15: a shape tag is 16 bits).
pub(super) fn compound(instances: &[Instance<'_>]) -> Vec<u8> {
    let n = instances.len();
    let world = |i: &Instance<'_>| {
        let m = i.mesh;
        ([0, 1, 2].map(|k| m.lo[k] + m.centre[k]), [0, 1, 2].map(|k| m.hi[k] + m.centre[k]))
    };
    let boxes: Vec<_> = instances.iter().enumerate().map(|(k, i)| (k as u32, world(i).0, world(i).1)).collect();
    let ctree = tree(&boxes, false);
    // (the layout: the compound, its instances, its tree; then each mesh, its tag table, its tree, its section, the
    // section's tree, primitives, vertices and interior bits)
    let mut items: Vec<(u32, usize, usize)> = Vec::new(); // (type and kind, offset, count)
    let mut at = 0;
    let mut place = |size: usize, count: usize| {
        let a = at;
        at = align16(at + size * count);
        a
    };
    let comp = place(184, 1);
    let insts = place(64, n);
    let cnodes = place(128, ctree.len());
    struct Placed {
        mesh: usize,
        tags: usize,
        nodes: usize,
        section: usize,
        bvh: usize,
        prims: usize,
        verts: usize,
        interior: usize,
    }
    let mut placed = Vec::new();
    for i in instances {
        let m = i.mesh;
        let mesh = place(160, 1);
        let tags = place(8, 2);
        let nodes = place(128, 3);
        let section = place(64, 1);
        let bvh = place(28, m.bvh.len());
        let prims = place(4, m.prims.len());
        let verts = place(1, m.vertex_bytes());
        let interior = place(1, m.interior_bytes());
        placed.push(Placed { mesh, tags, nodes, section, bvh, prims, verts, interior });
    }
    let mut d = vec![0u8; at];
    items.push((COMPOUND | OBJECT, comp, 1));
    items.push((INSTANCE | ARRAY, insts, n));
    items.push((NODE | ARRAY, cnodes, ctree.len()));
    for p in &placed {
        items.push((MESH | OBJECT, p.mesh, 1));
    }
    // the compound
    let (lo, hi) = boxes.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), b| {
        ([0, 1, 2].map(|k| lo[k].min(b.1[k])), [0, 1, 2].map(|k| hi[k].max(b.2[k])))
    });
    put(&mut d, comp + 24, &[9, 2, 0, 0, (n as u32).ilog2() as u8 + 1]);
    rel(&mut d, comp + 56, insts, n, false);
    put(&mut d, comp + 72, &(-1i32).to_le_bytes());
    put(&mut d, comp + 76, &(n as u32).to_le_bytes());
    rel(&mut d, comp + 80, cnodes, ctree.len(), false);
    put(&mut d, comp + 96, &1u32.to_le_bytes());
    put(&mut d, comp + 108, &[1]);
    let keys: u32 = instances.iter().map(|i| 1u32 << i.mesh.key_bits()).sum();
    put(&mut d, comp + 112, &keys.to_le_bytes());
    let radius = ((0..3).map(|k| ((hi[k] - lo[k]) / 2.0).powi(2)).sum::<f32>()).sqrt();
    put(&mut d, comp + 116, &[1, 1]);
    put(&mut d, comp + 118, &half_up(radius).to_le_bytes());
    put(&mut d, comp + 120, &f32s(&[hi[0], hi[1], hi[2], lo[2], lo[0], lo[1]]));
    put(&mut d, comp + 176, &u32::MAX.to_le_bytes());
    // the instances: no rotation, no scale, at the mesh's centre
    for (k, (i, p)) in instances.iter().zip(&placed).enumerate() {
        let a = insts + 64 * k;
        put(&mut d, a, &f32s(&[0.0, 0.0, 0.0, 1.0]));
        put(&mut d, a + 16, &f32s(&i.mesh.centre));
        put(&mut d, a + 28, &0x162u32.to_le_bytes());
        put(&mut d, a + 32, &f32s(&[1.0, 1.0, 1.0]));
        put(&mut d, a + 44, &i.tag.to_le_bytes());
        put(&mut d, a + 46, &u16::MAX.to_le_bytes());
        put(&mut d, a + 48, &(p.mesh as i64 - (a + 48) as i64).to_le_bytes());
    }
    for (k, node) in ctree.iter().enumerate() {
        tree_node(&mut d, cnodes + 128 * k, node.as_ref());
    }
    // each mesh
    for (i, p) in instances.iter().zip(&placed) {
        let m = i.mesh;
        items.extend([
            (TAG | ARRAY, p.tags, 2),
            (NODE | ARRAY, p.nodes, 3),
            (SECTION | ARRAY, p.section, 1),
            (AABB8 | ARRAY, p.bvh, m.bvh.len()),
            (PRIMITIVE | ARRAY, p.prims, m.prims.len()),
            (BYTE | ARRAY, p.verts, m.vertex_bytes()),
            (BYTE | ARRAY, p.interior, m.interior_bytes()),
        ]);
        put(&mut d, p.mesh + 24, &[7, 2, 0x00, 0x40, m.key_bits()]);
        put(&mut d, p.mesh + 56, &u32::MAX.to_le_bytes());
        put(&mut d, p.mesh + 64, &f32s(&[512.0, 512.0, 512.0, 0.0, 1.0 / 512.0, 1.0 / 512.0, 1.0 / 512.0, 0.0]));
        rel(&mut d, p.mesh + 96, p.tags, 2, true);
        rel(&mut d, p.mesh + 104, p.nodes, 3, false);
        put(&mut d, p.mesh + 120, &1u32.to_le_bytes());
        put(&mut d, p.mesh + 132, &[1]);
        rel(&mut d, p.mesh + 136, p.section, 1, true);
        // (the tag table: every primitive the body's first property, then the end)
        put(&mut d, p.tags, &[0; 8]);
        put(&mut d, p.tags + 8, &1022u32.to_le_bytes());
        put(&mut d, p.tags + 12, &u16::MAX.to_le_bytes());
        let mtree = [
            None,
            Some(TreeNode { lanes: vec![(2, m.lo, m.hi)], leaf: false, depth: 2, parent: 0, leaves: 1 }),
            Some(TreeNode { lanes: vec![(0, m.lo, m.hi)], leaf: true, depth: 1, parent: 1, leaves: 1 }),
        ];
        for (k, node) in mtree.iter().enumerate() {
            tree_node(&mut d, p.nodes + 128 * k, node.as_ref());
        }
        let s = p.section;
        rel(&mut d, s, p.bvh, m.bvh.len(), true);
        rel(&mut d, s + 8, p.prims, m.prims.len(), true);
        rel(&mut d, s + 16, p.verts, m.vertex_bytes(), true);
        rel(&mut d, s + 24, p.interior, m.interior_bytes(), true);
        for k in 0..3 {
            put(&mut d, s + 32 + 4 * k, &m.origin[k].to_le_bytes());
            put(&mut d, s + 44 + 4 * k, &m.scale8[k].to_le_bytes());
            put(&mut d, s + 56 + 2 * k, &m.offset8[k].to_le_bytes());
        }
        for (k, node) in m.bvh.iter().enumerate() {
            let a = p.bvh + 28 * k;
            for (j, w) in node.boxes.iter().enumerate() {
                put(&mut d, a + 4 * j, &w.to_le_bytes());
            }
            put(&mut d, a + 24, &node.data);
        }
        for (k, prim) in m.prims.iter().enumerate() {
            put(&mut d, p.prims + 4 * k, prim);
        }
        for (k, v) in m.verts.iter().enumerate() {
            for (j, c) in v.iter().enumerate() {
                put(&mut d, p.verts + 6 * k + 2 * j, &c.to_le_bytes());
            }
        }
        // (the interior bits: none set)
    }
    let mut item = vec![0u8; 12];
    for (ty, off, count) in items {
        item.extend(ty.to_le_bytes());
        item.extend((off as u32).to_le_bytes());
        item.extend((count as u32).to_le_bytes());
    }
    let mut body = section(b"SDKV", SDK, true);
    body.extend(section(b"DATA", &d, true));
    body.extend(types());
    body.extend(section(b"INDX", &section(b"ITEM", &item, true), false));
    section(b"TAG0", &body, false)
}

/// The tagfile of one mesh shape of its own file (a `.bphsh`), as the game's are: the `hknpMeshShape` of `sections`
/// (each made in the shape's own space, with its primitives' properties), its tag table (from which primitive's key
/// on each property holds, a key its section's index over 9 bits and its primitive's index times 2; the last entry
/// past the last section, tag 0xffff), its tree over the sections, then the sections and their arrays. Refused when
/// its properties change so often that the table is longer than [`super::shapes::MOST_TAGS`], which is what is read.
pub(super) fn mesh_shape(sections: &[(Mesh, Vec<usize>)]) -> Result<Vec<u8>, String> {
    let n = sections.len();
    let key_bits = 9 + if n > 1 { (n as u32 - 1).ilog2() as u8 + 1 } else { 0 };
    let mut tags: Vec<(u32, u16)> = Vec::new();
    for (s, (_, props)) in sections.iter().enumerate() {
        for (k, &p) in props.iter().enumerate() {
            if tags.last().is_none_or(|t| usize::from(t.1) != p) {
                tags.push((((s as u32) << 9) + ((k as u32) << 1), p as u16));
            }
        }
    }
    tags.push((((n as u32) << 9) + 510, u16::MAX));
    let most = super::shapes::MOST_TAGS;
    if tags.len() > most {
        return Err(format!("{} changes of property along its quads: a mesh shape holds at most {most}", tags.len()));
    }
    let boxes: Vec<_> = sections.iter().enumerate().map(|(k, (m, _))| (k as u32, m.lo, m.hi)).collect();
    let mtree = tree(&boxes, true);
    let mut at = 0;
    let mut place = |size: usize, count: usize| {
        let a = at;
        at = align16(at + size * count);
        a
    };
    let mesh = place(160, 1);
    let table = place(8, tags.len());
    let nodes = place(128, mtree.len());
    let secs = place(64, n);
    let bvh: Vec<usize> = sections.iter().map(|(m, _)| place(28, m.bvh.len())).collect();
    let prims: Vec<usize> = sections.iter().map(|(m, _)| place(4, m.prims.len())).collect();
    let verts: Vec<usize> = sections.iter().map(|(m, _)| place(1, m.vertex_bytes())).collect();
    let interior: Vec<usize> = sections.iter().map(|(m, _)| place(1, m.interior_bytes())).collect();
    let mut d = vec![0u8; at];
    let mut items: Vec<(u32, usize, usize)> =
        vec![(MESH | OBJECT, mesh, 1), (TAG | ARRAY, table, tags.len()), (NODE | ARRAY, nodes, mtree.len())];
    items.push((SECTION | ARRAY, secs, n));
    for (k, (m, _)) in sections.iter().enumerate() {
        items.push((AABB8 | ARRAY, bvh[k], m.bvh.len()));
    }
    for (k, (m, _)) in sections.iter().enumerate() {
        items.push((PRIMITIVE | ARRAY, prims[k], m.prims.len()));
    }
    for (k, (m, _)) in sections.iter().enumerate() {
        items.push((BYTE | ARRAY, verts[k], m.vertex_bytes()));
    }
    for (k, (m, _)) in sections.iter().enumerate() {
        items.push((BYTE | ARRAY, interior[k], m.interior_bytes()));
    }
    put(&mut d, mesh + 24, &[7, 2, 0x00, 0x40, key_bits]);
    put(&mut d, mesh + 56, &u32::MAX.to_le_bytes());
    put(&mut d, mesh + 64, &f32s(&[512.0, 512.0, 512.0, 0.0, 1.0 / 512.0, 1.0 / 512.0, 1.0 / 512.0, 0.0]));
    rel(&mut d, mesh + 96, table, tags.len(), true);
    rel(&mut d, mesh + 104, nodes, mtree.len(), false);
    put(&mut d, mesh + 120, &1u32.to_le_bytes());
    put(&mut d, mesh + 132, &[1]);
    rel(&mut d, mesh + 136, secs, n, true);
    for (k, (key, tag)) in tags.iter().enumerate() {
        put(&mut d, table + 8 * k, &key.to_le_bytes());
        put(&mut d, table + 8 * k + 4, &tag.to_le_bytes());
    }
    for (k, node) in mtree.iter().enumerate() {
        tree_node(&mut d, nodes + 128 * k, node.as_ref());
    }
    for (k, (m, _)) in sections.iter().enumerate() {
        let s = secs + 64 * k;
        rel(&mut d, s, bvh[k], m.bvh.len(), true);
        rel(&mut d, s + 8, prims[k], m.prims.len(), true);
        rel(&mut d, s + 16, verts[k], m.vertex_bytes(), true);
        rel(&mut d, s + 24, interior[k], m.interior_bytes(), true);
        for j in 0..3 {
            put(&mut d, s + 32 + 4 * j, &m.origin[j].to_le_bytes());
            put(&mut d, s + 44 + 4 * j, &m.scale8[j].to_le_bytes());
            put(&mut d, s + 56 + 2 * j, &m.offset8[j].to_le_bytes());
        }
        for (j, node) in m.bvh.iter().enumerate() {
            let a = bvh[k] + 28 * j;
            for (i, w) in node.boxes.iter().enumerate() {
                put(&mut d, a + 4 * i, &w.to_le_bytes());
            }
            put(&mut d, a + 24, &node.data);
        }
        for (j, prim) in m.prims.iter().enumerate() {
            put(&mut d, prims[k] + 4 * j, prim);
        }
        for (j, v) in m.verts.iter().enumerate() {
            for (i, c) in v.iter().enumerate() {
                put(&mut d, verts[k] + 6 * j + 2 * i, &c.to_le_bytes());
            }
        }
    }
    let mut item = vec![0u8; 12];
    for (ty, off, count) in items {
        item.extend(ty.to_le_bytes());
        item.extend((off as u32).to_le_bytes());
        item.extend((count as u32).to_le_bytes());
    }
    let mut body = section(b"SDKV", SDK, true);
    body.extend(section(b"DATA", &d, true));
    body.extend(types());
    body.extend(section(b"INDX", &section(b"ITEM", &item, true), false));
    Ok(section(b"TAG0", &body, false))
}
