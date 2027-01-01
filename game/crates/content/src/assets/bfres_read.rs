//! A game model (BFRES 10.4) read back as plain meshes, for the asset catalog (`mod catalog`): each shape's first LOD
//! as positions, normals, UVs and triangles, in the model's space (a rigid shape moved by its bone's rest pose), and
//! each material's texture names. Read on the player's PC from their own game, for Blender only: never shipped.
//!
//! The layout is the one `bfres::model_mesh` writes into (docs/dev/reference/assets.md); this only reads it:
//! - FMDL (the header's +0x28): +0x18 FSKL, +0x20 FVTX array (0x58 each), +0x28 FSHP array (0x60 each), +0x38 FMAT array
//!   (0xB0 each); counts at +0x68 (FVTX), +0x6A (FSHP), +0x6C (FMAT).
//! - FVTX: +0x08 attributes (0x10 each: name pointer, format u32 at +8, offset u16 at +0xC, buffer u16 at +0xE), +0x30
//!   buffer sizes and +0x38 strides (0x10 apart), +0x48 the buffer's offset in the pool, +0x4C attribute count, +0x4D
//!   buffer count, +0x50 vertex count.
//! - FSHP: +0x08 name, +0x18 meshes (0x38 each), +0x52 material, +0x54 bone, +0x56 vertex buffer, +0x5A skin count, +0x5B
//!   mesh (LOD) count.
//! - Mesh: +0x20 index offset in the pool, +0x24 primitive (3), +0x28 index format (1 u16, 2 u32), +0x2C index count,
//!   +0x30 first vertex.
//! - FSKL (FMDL +0x18): +0x18 the matrix-to-bone list (u16 each), +0x3A smooth count, +0x3C rigid count.
//! - The pool's data at the offset in its info (the header's +0xB0, +0x08).
//! - Skinning: 0 rigid in the shape's bone's space; 1 rigid, each vertex on the bone the matrix-to-bone list gives for
//!   its `_i0`; 2 and more, already in the model's space.

use std::cell::Cell;

use super::bfres::{Bone, NAME_MAX, Rotation, half_to_f32, r16, r32, r64, skeleton};

const FSHP_SIZE: u64 = 0x60;
const FVTX_SIZE: u64 = 0x58;
const FMAT_SIZE: u64 = 0xB0;

/// A material of the model: its name and the textures it names, in their order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Material {
    /// Its name.
    pub name: String,
    /// The texture names it uses.
    pub textures: Vec<String>,
}

impl Material {
    /// Its albedo: the first texture whose name ends `_Alb` (`None`: a material with none, as water or a fade shell), or
    /// `_Alb.0`, `_Alb.01`: the first of the looks an actor picks from, as townsfolk's clothes and the great chest.
    #[must_use]
    pub fn albedo(&self) -> Option<&str> {
        self.texture("_Alb")
    }
    /// Its normal map: the first texture whose name ends `_Nrm`, or `_Nrm.0`.
    #[must_use]
    pub fn normal(&self) -> Option<&str> {
        self.texture("_Nrm")
    }

    fn texture(&self, end: &str) -> Option<&str> {
        let numbered = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        let kind = |t: &str| t.rsplit_once('.').filter(|(_, n)| numbered(n)).map_or(t, |(name, _)| name).ends_with(end);
        self.textures.iter().map(String::as_str).find(|t| kind(t))
    }
}

/// One shape's first LOD, in the model's space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Primitive {
    /// The shape's name.
    pub name: String,
    /// Its material's index in [`Model::materials`].
    pub material: usize,
    /// Each vertex's position.
    pub positions: Vec<[f32; 3]>,
    /// Its normal (unit length; up when the shape has none).
    pub normals: Vec<[f32; 3]>,
    /// Its first UV (0, 0 the texture's top left, as glTF's).
    pub uvs: Vec<[f32; 2]>,
    /// The triangles, three vertex indices each.
    pub indices: Vec<u32>,
    /// The bones that carry each vertex, by their index in [`Model::bones`] (the first of them alone for a rigid shape).
    pub joints: Vec<[u16; 4]>,
    /// How much each of them does (1 together).
    pub weights: Vec<[f32; 4]>,
}

/// A game model read back: its materials and its shapes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    /// Its materials.
    pub materials: Vec<Material>,
    /// Its shapes' first LODs.
    pub primitives: Vec<Primitive>,
    /// Its skeleton, at rest.
    pub bones: Vec<Bone>,
    /// What of it did not read, a line each: a shape left out, or one without its normals or UVs.
    pub unread: Vec<String>,
}

/// Why a model could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// Not a model `bfres` reads.
    #[error("not a model this reads: {0}")]
    Model(String),
    /// A part of it lies past the file's end.
    #[error("a part of the model lies past the file's end")]
    PastEnd,
}

/// An attribute's value for one vertex, from its bytes in `format` (up to 4 components; `None`: a format not read).
fn decode(format: u32, b: &[u8]) -> Option<[f32; 4]> {
    let h = |k: usize| half_to_f32(u16::from_le_bytes([b[2 * k], b[2 * k + 1]]));
    let f = |k: usize| f32::from_le_bytes([b[4 * k], b[4 * k + 1], b[4 * k + 2], b[4 * k + 3]]);
    let sn = |v: u32, bits: u32| -> f32 {
        let sh = 32 - bits;
        let s = ((v << sh) as i32) >> sh;
        let max = ((1u32 << (bits - 1)) - 1) as f32;
        (s as f32 / max).max(-1.0)
    };
    let need = match format {
        0x1505 => 8,
        0x1805 => 12,
        0x1705 | 0x1205 | 0x1201 | 0x1202 | 0x0E02 | 0x0B01 | 0x0B02 | 0x0B03 => 4,
        0x0901 | 0x0903 => 2,
        0x0201 | 0x0203 => 1,
        _ => return None,
    };
    if b.len() < need {
        return None;
    }
    Some(match format {
        0x1505 => [h(0), h(1), h(2), h(3)],
        0x1805 => [f(0), f(1), f(2), 1.0],
        0x1705 => [f(0), f(1), 0.0, 0.0],
        0x1205 => [h(0), h(1), 0.0, 0.0],
        0x1201 => {
            let u = |k: usize| f32::from(u16::from_le_bytes([b[2 * k], b[2 * k + 1]])) / 65535.0;
            [u(0), u(1), 0.0, 0.0]
        }
        0x1202 => {
            let s = |k: usize| sn(u32::from(u16::from_le_bytes([b[2 * k], b[2 * k + 1]])), 16);
            [s(0), s(1), 0.0, 0.0]
        }
        0x0E02 => {
            let w = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            [sn(w & 0x3FF, 10), sn((w >> 10) & 0x3FF, 10), sn((w >> 20) & 0x3FF, 10), sn(w >> 30, 2)]
        }
        0x0B01 => [0, 1, 2, 3].map(|k| f32::from(b[k]) / 255.0),
        0x0B02 => [0, 1, 2, 3].map(|k| sn(u32::from(b[k]), 8)),
        0x0B03 => [0, 1, 2, 3].map(|k| f32::from(b[k])),
        0x0901 => [f32::from(b[0]) / 255.0, f32::from(b[1]) / 255.0, 0.0, 0.0],
        0x0903 => [f32::from(b[0]), f32::from(b[1]), 0.0, 0.0],
        0x0201 => [f32::from(b[0]) / 255.0, 0.0, 0.0, 0.0],
        _ => [f32::from(b[0]), 0.0, 0.0, 0.0],
    })
}

/// A 4x4 matrix, column-major (as glTF's), `m[col][row]`.
type Mat = [[f32; 4]; 4];

const IDENTITY: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut o = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            o[c][r] = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    o
}

/// Euler angles (x, y, z) as a quaternion, `R = Rz Ry Rx` (`mod skeleton`'s order).
pub(super) fn euler_quat([x, y, z]: [f32; 3]) -> [f32; 4] {
    let (sx, cx) = (x / 2.0).sin_cos();
    let (sy, cy) = (y / 2.0).sin_cos();
    let (sz, cz) = (z / 2.0).sin_cos();
    [sx * cy * cz - cx * sy * sz, cx * sy * cz + sx * cy * sz, cx * cy * sz - sx * sy * cz, cx * cy * cz + sx * sy * sz]
}

/// A bone's rest pose as a matrix: translation, rotation, scale.
fn local(b: &Bone) -> Mat {
    let q = match b.rotation {
        Rotation::Euler(e) => euler_quat(e),
        Rotation::Quaternion(q) => q,
    };
    let n = (q.iter().map(|v| v * v).sum::<f32>()).sqrt().max(1e-12);
    let [x, y, z, w] = q.map(|v| v / n);
    let r = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
        [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
        [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let s = b.scale;
    let t = b.translation;
    [
        [r[0][0] * s[0], r[0][1] * s[0], r[0][2] * s[0], 0.0],
        [r[1][0] * s[1], r[1][1] * s[1], r[1][2] * s[1], 0.0],
        [r[2][0] * s[2], r[2][1] * s[2], r[2][2] * s[2], 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

/// Each bone's world rest matrix (its parents' poses applied).
fn worlds(bones: &[Bone]) -> Vec<Mat> {
    let mut out: Vec<Option<Mat>> = vec![None; bones.len()];
    fn get(i: usize, bones: &[Bone], out: &mut Vec<Option<Mat>>, depth: usize) -> Mat {
        if let Some(m) = out[i] {
            return m;
        }
        let l = local(&bones[i]);
        let m = match bones[i].parent {
            Some(p) if p != i && depth < 512 => mul(&get(p, bones, out, depth + 1), &l),
            _ => l,
        };
        out[i] = Some(m);
        m
    }
    (0..bones.len()).map(|i| get(i, bones, &mut out, 0)).collect()
}

/// The inverse of each bone's world rest matrix, column after column (a glTF skin's `inverseBindMatrices`): what is in
/// the model's space at rest stays where it is. A bone with no size at rest has the identity.
#[must_use]
pub fn inverse_binds(bones: &[Bone]) -> Vec<[f32; 16]> {
    let inverse = |m: &Mat| -> Option<Mat> {
        let m = m.map(|c| c.map(f64::from));
        let cross = |a: [f64; 4], b: [f64; 4]| {
            [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
        };
        // (the rows of the inverse of the three columns: each the cross product of two, over the determinant)
        let rows = [cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1])];
        let det: f64 = (0..3).map(|k| m[0][k] * rows[0][k]).sum();
        let mut o = IDENTITY;
        for (r, row) in rows.iter().enumerate() {
            for c in 0..3 {
                o[c][r] = (row[c] / det) as f32;
            }
            o[3][r] = (-(0..3).map(|k| row[k] * m[3][k]).sum::<f64>() / det) as f32;
        }
        o.iter().flatten().all(|v| v.is_finite()).then_some(o)
    };
    let flat = |m: Mat| std::array::from_fn(|k| m[k / 4][k % 4]);
    worlds(bones).iter().map(|m| flat(inverse(m).unwrap_or(IDENTITY))).collect()
}

fn apply(m: &Mat, p: [f32; 3], w: f32) -> [f32; 3] {
    [0, 1, 2].map(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r] * w)
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n > 1e-12 { v.map(|c| c / n) } else { [0.0, 1.0, 0.0] }
}

/// Read `model` (a game model, decompressed): its materials and each shape's first LOD, in the model's space. A shape
/// that does not read is left out and named in [`Model::unread`]: it never costs the model the others.
pub fn read(model: &[u8]) -> Result<Model, ReadError> {
    super::bfres::info(model).map_err(|e| ReadError::Model(e.to_string()))?;
    let b = model;
    let len = b.len() as u64;
    let fits = |at: u64, k: u64| at <= len && len - at >= k;
    let name_at = |p: u64| -> String {
        if !fits(p, 2) {
            return String::new();
        }
        let l = u64::from(r16(b, p));
        if l <= NAME_MAX as u64 && fits(p + 2, l) {
            String::from_utf8_lossy(&b[(p + 2) as usize..(p + 2 + l) as usize]).into_owned()
        } else {
            String::new()
        }
    };
    let fmdl = r64(b, 0x28);
    let (nvtx, nshp, nmat) = (r16(b, fmdl + 0x68), r16(b, fmdl + 0x6A), r16(b, fmdl + 0x6C));
    let (vtxs, shps, mats) = (r64(b, fmdl + 0x20), r64(b, fmdl + 0x28), r64(b, fmdl + 0x38));
    if !fits(vtxs, FVTX_SIZE * u64::from(nvtx))
        || !fits(shps, FSHP_SIZE * u64::from(nshp))
        || !fits(mats, FMAT_SIZE * u64::from(nmat))
    {
        return Err(ReadError::PastEnd);
    }
    let pool = r64(b, r64(b, 0xB0).saturating_add(0x08));

    // (a damaged file may have each part name the same bytes, thousands of times over: what is read of it all together
    // is no more than the file has room for)
    let take = |left: &Cell<u64>, n: u64| {
        // (a part that asks for too much takes nothing from the next ones)
        let after = left.get().checked_sub(n);
        left.set(after.unwrap_or(left.get()));
        after.is_some()
    };
    let (names_left, vertices_left, indices_left) = (Cell::new(len / 8), Cell::new(len / 4), Cell::new(len / 2));

    let mut materials = Vec::with_capacity(nmat as usize);
    for k in 0..u64::from(nmat) {
        let at = mats + FMAT_SIZE * k;
        let (arr, c) = (r64(b, at + 0x20), u64::from(b[(at + 0xA2) as usize]));
        if !take(&names_left, c) {
            return Err(ReadError::Model("its materials name more textures than the file has room for".to_owned()));
        }
        let textures = if fits(arr, 8 * c) { (0..c).map(|i| name_at(r64(b, arr + 8 * i))).collect() } else { vec![] };
        materials.push(Material { name: name_at(r64(b, at + 0x08)), textures });
    }

    // the skeleton: each bone's world rest pose, and the matrix-to-bone list
    let bones = skeleton(b).map_err(|e| ReadError::Model(e.to_string()))?;
    let world = worlds(&bones);
    let fskl = r64(b, fmdl + 0x18);
    let m2b_at = r64(b, fskl + 0x18);
    let m2b_n = u64::from(r16(b, fskl + 0x3A)) + u64::from(r16(b, fskl + 0x3C));
    let m2b: Vec<usize> =
        if fits(m2b_at, 2 * m2b_n) { (0..m2b_n).map(|i| r16(b, m2b_at + 2 * i) as usize).collect() } else { vec![] };

    // (a shape, and what of it did not read)
    let shape = |fshp: u64, name: String| -> Result<(Primitive, Vec<String>), String> {
        let past_end = || "a part of it lies past the file's end".to_owned();
        let mut lost: Vec<String> = Vec::new();
        let material = r16(b, fshp + 0x52) as usize;
        let shape_bone = r16(b, fshp + 0x54) as usize;
        let vi = r16(b, fshp + 0x56);
        let skin = b[(fshp + 0x5A) as usize];
        let lods = b[(fshp + 0x5B) as usize];
        if vi >= nvtx {
            return Err("its vertices are not in the model".to_owned());
        }
        if lods == 0 {
            // (cliffs, some candlesticks: small clusters of triangles of a packed format only the game's shaders read)
            return Err("its mesh is packed in clusters, a format not read yet".to_owned());
        }
        // (from here on an offset is the pool's and a few 32-bit sizes at most: no sum of them passes 64 bits)
        if !fits(pool, 0) {
            return Err(past_end());
        }
        let fvtx = vtxs + FVTX_SIZE * u64::from(vi);
        let (attrs, nattr, nbuf, nvert) = (
            r64(b, fvtx + 0x08),
            u64::from(b[(fvtx + 0x4C) as usize]),
            u64::from(b[(fvtx + 0x4D) as usize]),
            r32(b, fvtx + 0x50),
        );
        if !take(&vertices_left, u64::from(nvert)) {
            return Err("the model's shapes have more vertices than the file has room for".to_owned());
        }
        let (sizes, strides) = (r64(b, fvtx + 0x30), r64(b, fvtx + 0x38));
        let buf0 = pool + u64::from(r32(b, fvtx + 0x48));
        if !fits(attrs, 0x10 * nattr) || !fits(sizes, 0x10 * nbuf) || !fits(strides, 0x10 * nbuf) {
            return Err(past_end());
        }
        // each buffer's start (they follow each other in the pool, each its size)
        let mut starts = Vec::with_capacity(nbuf as usize);
        let mut at = buf0;
        for j in 0..nbuf {
            starts.push(at);
            at += u64::from(r32(b, sizes + 0x10 * j));
            // (buffers are 8-aligned in the pool)
            at = at.div_ceil(8) * 8;
        }
        let stride = |j: usize| u64::from(r32(b, strides + 0x10 * j as u64));
        // (`None`: the shape has no such attribute; an error: it has one that does not read)
        let read_attr = |want: &str| -> Result<Option<Vec<[f32; 4]>>, String> {
            let Some(a) = (0..nattr).map(|i| attrs + 0x10 * i).find(|&a| name_at(r64(b, a)) == want) else {
                return Ok(None);
            };
            let (fmt, off, buf) = (r32(b, a + 8), u64::from(r16(b, a + 0xC)), r16(b, a + 0xE) as usize);
            let start = *starts.get(buf).ok_or_else(past_end)?;
            let st = stride(buf);
            // (a count the file has no room for asks for no memory)
            if !fits(start, st.max(1) * u64::from(nvert)) {
                return Err(past_end());
            }
            let mut v = Vec::with_capacity(nvert as usize);
            for i in 0..u64::from(nvert) {
                let p = start + st * i + off;
                if !fits(p, 4) {
                    return Err(past_end());
                }
                let end = (p as usize + 16).min(b.len());
                v.push(decode(fmt, &b[p as usize..end]).ok_or_else(|| format!("a format not read, {fmt:#06x}"))?);
            }
            Ok(Some(v))
        };
        // (one it can be drawn without, in the default's place)
        let mut or_without = |want: &str, what: &str| -> Option<Vec<[f32; 4]>> {
            read_attr(want).unwrap_or_else(|why| {
                lost.push(format!("its {what} ({why})"));
                None
            })
        };
        let nrm = or_without("_n0", "normals");
        let uv = or_without("_u0", "UVs");
        let pos = read_attr("_p0").map_err(|why| format!("its positions: {why}"))?.ok_or("it has no positions")?;
        let idx = if skin >= 1 { read_attr("_i0").map_err(|why| format!("its bones: {why}"))? } else { None };
        let share = if skin >= 2 { read_attr("_w0").map_err(|why| format!("its weights: {why}"))? } else { None };

        let mut positions = Vec::with_capacity(pos.len());
        let mut normals = Vec::with_capacity(pos.len());
        let (mut joints, mut weights) = (Vec::with_capacity(pos.len()), Vec::with_capacity(pos.len()));
        let mut no_bone = None;
        let own = if shape_bone < bones.len() { shape_bone } else { 0 };
        for (i, p) in pos.iter().enumerate() {
            let bone = match skin {
                0 => Some(shape_bone),
                1 => {
                    let j = idx.as_ref().and_then(|v| v.get(i)).map_or(0, |v| v[0] as usize);
                    Some(m2b.get(j).copied().unwrap_or(shape_bone))
                }
                _ => None,
            };
            let m = match bone {
                Some(k) => world.get(k).ok_or_else(|| format!("its bone {k} is not in the skeleton"))?,
                None => &IDENTITY,
            };
            positions.push(apply(m, [p[0], p[1], p[2]], 1.0));
            // (what carries it: a rigid shape's bone whole; a weighted vertex's four first, the shape's for one with none)
            let (mut on, mut by) = ([bone.unwrap_or(own) as u16, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
            if let (None, Some(w), Some(j)) = (bone, share.as_ref().map(|v| v[i]), idx.as_ref().map(|v| v[i])) {
                let mut w = [0, 1, 2, 3].map(|k| if k < usize::from(skin) && w[k] > 0.0 { w[k] } else { 0.0 });
                let mut at = [0u16; 4];
                for k in 0..4 {
                    let bone = m2b.get(j[k] as usize).copied().filter(|&b| b < bones.len());
                    if w[k] > 0.0 && bone.is_none() {
                        no_bone = Some(j[k] as usize);
                        w = [0.0; 4];
                        break;
                    }
                    at[k] = if w[k] > 0.0 { bone.unwrap_or(0) as u16 } else { 0 };
                }
                let sum: f32 = w.iter().sum();
                (on, by) =
                    if sum > 0.0 && sum.is_finite() { (at, w.map(|v| v / sum)) } else { ([own as u16, 0, 0, 0], by) };
            }
            joints.push(on);
            weights.push(by);
            let n = nrm.as_ref().and_then(|v| v.get(i)).map_or([0.0, 1.0, 0.0], |n| [n[0], n[1], n[2]]);
            normals.push(unit(apply(m, n, 0.0)));
        }
        if let Some(b) = no_bone {
            lost.push(format!("some of its weights (they name a bone the skeleton has not, {b})"));
        }
        let uvs = match uv {
            Some(u) => u.iter().map(|u| [u[0], u[1]]).collect(),
            None => vec![[0.0, 0.0]; positions.len()],
        };

        // the first LOD's triangles
        let mesh = r64(b, fshp + 0x18);
        if !fits(mesh, 0x38) {
            return Err(past_end());
        }
        let (ioff, prim, ifmt, icount, first) =
            (r32(b, mesh + 0x20), r32(b, mesh + 0x24), r32(b, mesh + 0x28), r32(b, mesh + 0x2C), r32(b, mesh + 0x30));
        if prim != 3 {
            return Err(format!("it is not made of triangles (primitive {prim})"));
        }
        let w = if ifmt == 2 { 4 } else { 2 };
        let istart = pool + u64::from(ioff);
        if !fits(istart, w * u64::from(icount)) {
            return Err(past_end());
        }
        if !take(&indices_left, u64::from(icount)) {
            return Err("the model's shapes have more triangles than the file has room for".to_owned());
        }
        let all: Vec<u32> = (0..u64::from(icount))
            .map(|i| {
                let p = istart + w * i;
                (if w == 4 { r32(b, p) } else { r16(b, p) }).saturating_add(first)
            })
            .collect();
        // (a triangle that names a vertex the shape has not is left out whole: the others keep their corners)
        let indices: Vec<u32> = all
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| t.iter().all(|&i| (i as usize) < positions.len()))
            .flatten()
            .copied()
            .collect();
        if indices.len() < all.len() / 3 * 3 {
            let n = all.len() / 3 - indices.len() / 3;
            lost.push(format!("{n} of its triangles (they name vertices it has not)"));
        }
        Ok((Primitive { name, material, positions, normals, uvs, indices, joints, weights }, lost))
    };
    let (mut primitives, mut unread) = (Vec::with_capacity(nshp as usize), Vec::new());
    for k in 0..u64::from(nshp) {
        let fshp = shps + FSHP_SIZE * k;
        let name = name_at(r64(b, fshp + 0x08));
        match shape(fshp, name.clone()) {
            Ok((p, lost)) => {
                unread.extend(lost.into_iter().map(|l| format!("shape {name} without {l}")));
                primitives.push(p);
            }
            Err(why) => unread.push(format!("shape {name} left out: {why}")),
        }
    }
    Ok(Model { materials, primitives, bones, unread })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_with_looks_to_pick_from_is_the_colour_as_one_without_is() {
        let of = |names: &[&str]| Material { name: "Mt".into(), textures: names.iter().map(|n| (*n).into()).collect() };
        for (names, albedo, normal) in [
            (&["Box_Nrm.00", "Box_Alb.00", "Box_Alb.01"][..], Some("Box_Alb.00"), Some("Box_Nrm.00")),
            (&["Box_Rgh", "Box_Alb"], Some("Box_Alb"), None),
            (&["Box_Alb.", "Box_Alb.x1", "Box_Alb_2", ".0"], None, None),
        ] {
            let m = of(names);
            assert_eq!((m.albedo(), m.normal()), (albedo, normal), "{names:?}");
        }
    }

    #[test]
    fn halves_read_back() {
        for f in [0.0f32, 1.0, -2.5, 0.000_061_035_156, 65504.0, 0.333_251_95] {
            assert_eq!(half_to_f32(super::super::bfres::half_float(f)), f);
        }
    }

    #[test]
    fn the_formats_read_back() {
        assert_eq!(decode(0x1805, &[0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 64, 64]), Some([1.0, 2.0, 3.0, 1.0]));
        let w: u32 = 511 | (0x3FF & (-511i32 as u32)) << 10;
        let v = decode(0x0E02, &w.to_le_bytes()).unwrap();
        assert!((v[0] - 1.0).abs() < 1e-6 && (v[1] + 1.0).abs() < 1e-6 && v[2] == 0.0);
        assert_eq!(decode(0x1201, &[0xFF, 0xFF, 0, 0]), Some([1.0, 0.0, 0.0, 0.0]));
        assert_eq!(decode(0x0B03, &[1, 2, 3, 4]), Some([1.0, 2.0, 3.0, 4.0]));
        assert_eq!(decode(0x9999, &[0; 16]), None);
    }

    /// A model damaged anywhere is read or refused, never a crash that would end a catalog's run: each 4 and 8 bytes of a
    /// made-up model in turn all ones (a count, an offset or a size past everything).
    #[test]
    fn a_damaged_model_never_ends_the_run() {
        let whole = super::super::bfres::mesh_template("Shape");
        assert_eq!(read(&whole).expect("the model as made").primitives.len(), 1);
        for at in (0..whole.len()).step_by(4) {
            for n in [4, 8] {
                let mut b = whole.clone();
                let end = (at + n).min(b.len());
                b[at..end].fill(0xFF);
                let _ = read(&b);
            }
        }
    }

    /// Review of #4534: a shape in a format this does not know was left out without a word. It is named with the reason,
    /// and one whose UVs alone do not read is drawn without them, that said too.
    #[test]
    fn a_shape_that_does_not_read_is_named_with_its_reason() {
        use super::super::bfres::{mesh_template, mesh_template_of};
        let whole = read(&mesh_template("Shape")).expect("the model as made");
        assert_eq!((whole.primitives.len(), whole.unread), (1, vec![]));
        let odd = read(&mesh_template_of("Shape", &[("_p0", 0x9999, 0)], 12)).expect("the model reads");
        assert!(odd.primitives.is_empty());
        assert_eq!(odd.unread, ["shape Shape left out: its positions: a format not read, 0x9999"]);
        let flat = read(&mesh_template_of("Shape", &[("_p0", 0x1805, 0), ("_u0", 0x9999, 12)], 16)).expect("it reads");
        assert_eq!(flat.primitives[0].uvs, [[0.0; 2]; 3]);
        assert_eq!(flat.unread, ["shape Shape without its UVs (a format not read, 0x9999)"]);
        // (its mesh points, not triangles)
        let mut points = mesh_template("Shape");
        points[0x684] = 0;
        assert_eq!(
            read(&points).expect("it reads").unread,
            ["shape Shape left out: it is not made of triangles (primitive 0)"]
        );
    }

    /// A small damaged file whose shapes, two hundred of them, are all of the same bytes: what is read of it stays
    /// within the file's size, vertices and triangles, and the shapes left out are named. Its materials' names too.
    #[test]
    fn a_small_file_never_asks_for_more_memory_than_it_has_room_for() {
        use super::super::bfres::mesh_template_of;
        const SHAPES: usize = 200;
        let put = |b: &mut [u8], at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let mut b = mesh_template_of("Shape", &[("_p0", 0x0201, 0)], 1);
        let record = b[0x400..0x460].to_vec();
        let at = b.len();
        (0..SHAPES).for_each(|_| b.extend_from_slice(&record));
        put(&mut b, 0x128, &(at as u64).to_le_bytes()); // (the shapes' table, and how many)
        put(&mut b, 0x16a, &(SHAPES as u16).to_le_bytes());
        for (vertices, indices, why) in [(6000u32, 3u32, "more vertices"), (3, 6000, "more triangles")] {
            put(&mut b, 0x550, &vertices.to_le_bytes());
            put(&mut b, 0x68c, &indices.to_le_bytes());
            let m = read(&b).expect("the model reads");
            let (v, i) = m.primitives.iter().fold((0, 0), |(v, i), p| (v + p.positions.len(), i + p.indices.len()));
            assert!(!m.primitives.is_empty(), "the first shapes are read");
            assert!(v <= b.len() / 4 && i <= b.len() / 2, "{v} vertices, {i} indices of {} bytes", b.len());
            // (a shape that is read may be named too, for its triangles that name vertices it has not)
            let out: Vec<&String> = m.unread.iter().filter(|u| u.contains(" left out: ")).collect();
            assert_eq!(m.primitives.len() + out.len(), SHAPES);
            assert!(out.iter().all(|u| u.contains(why)), "{:?}", out.first());
        }

        // (as many materials as fit, each naming the same 255 textures)
        let mut b = super::super::bfres::make::bfres("Body", "Body", &["Tex"; 255], &["Root"], 0);
        assert_eq!(read(&b).expect("the model as made").materials[0].textures.len(), 255);
        let (record, at) = (b[0x1C0..0x270].to_vec(), b.len());
        (0..SHAPES).for_each(|_| b.extend_from_slice(&record));
        put(&mut b, 0x138, &(at as u64).to_le_bytes());
        put(&mut b, 0x16c, &(SHAPES as u16).to_le_bytes());
        let size = (b.len() as u32).to_le_bytes();
        put(&mut b, 0x1c, &size);
        let e = read(&b).expect_err("refused").to_string();
        assert!(e.contains("more textures than the file has room for"), "{e}");
    }

    /// A rigid shape is moved by its bone at rest and carried by it whole; a weighted one is in the model's space already,
    /// carried by the shape's bone where its weights are none, and by no bone the skeleton has not.
    #[test]
    fn what_carries_a_shape_is_read_with_it() {
        use super::super::bfres::mesh_template_of;
        let mut b = mesh_template_of("Shape", &[("_p0", 0x1805, 0), ("_w0", 0x0B01, 12), ("_i0", 0x0B03, 16)], 20);
        b[0x24C..0x250].copy_from_slice(&2f32.to_le_bytes()); // (its one bone 2 m along x)
        let whole = |v: &[[f32; 4]]| v.iter().all(|w| *w == [1.0, 0.0, 0.0, 0.0]);
        let rigid = read(&b).expect("it reads");
        let p = &rigid.primitives[0];
        assert!(p.positions.iter().all(|p| p[0] == 2.0), "{:?}", p.positions);
        assert!(p.joints.iter().all(|j| *j == [0; 4]) && whole(&p.weights) && p.joints.len() == 3);
        b[0x45A] = 2; // (two bones a vertex, no weight written)
        let smooth = read(&b).expect("it reads");
        let p = &smooth.primitives[0];
        assert!(p.positions.iter().all(|p| p[0] == 0.0) && whole(&p.weights), "{p:?}");
        assert_eq!((smooth.bones.len(), smooth.unread.len()), (1, 0));
        // (its vertices all ones: every weight and bone index is 255)
        let start = pool_of(&b);
        b[start..start + 60].iter_mut().enumerate().filter(|(i, _)| i % 20 >= 12).for_each(|(_, v)| *v = 0xFF);
        let bad = read(&b).expect("it reads");
        assert!(whole(&bad.primitives[0].weights));
        assert_eq!(
            bad.unread,
            ["shape Shape without some of its weights (they name a bone the skeleton has not, 255)"]
        );
    }

    /// Where the first vertex buffer of a made-up model starts.
    fn pool_of(b: &[u8]) -> usize {
        let fvtx = r64(b, r64(b, 0x28) + 0x20);
        (r64(b, r64(b, 0xB0) + 8) + u64::from(r32(b, fvtx + 0x48))) as usize
    }

    #[test]
    fn a_bone_chain_s_world_pose() {
        let bone =
            |parent, t: [f32; 3], r| Bone { name: String::new(), parent, scale: [1.0; 3], rotation: r, translation: t };
        let quarter = Rotation::Euler([0.0, std::f32::consts::FRAC_PI_2, 0.0]);
        let bones = vec![
            bone(None, [0.0, 1.0, 0.0], quarter),
            bone(Some(0), [1.0, 0.0, 0.0], Rotation::Quaternion([0.0, 0.0, 0.0, 1.0])),
        ];
        let w = worlds(&bones);
        let p = apply(&w[1], [0.0; 3], 1.0);
        // (the child's +x turned a quarter about y is -z)
        assert!((p[0]).abs() < 1e-5 && (p[1] - 1.0).abs() < 1e-5 && (p[2] + 1.0).abs() < 1e-5, "{p:?}");
    }
}
