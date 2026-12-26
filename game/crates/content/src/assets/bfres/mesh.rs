//! A mesh of the mod's put in one shape of a copy of a game model (BFRES 10.4), on the player's PC: the copy keeps
//! everything of its own (its materials and their shader assigns, its skeleton, its per-shape program data), and only
//! that shape's vertices and indices are the mod's, written in the vertex layout the shape declares. So the game draws
//! the mesh with its own shaders, lighting, fog and upscaler, as one of its own models. The one writer of both:
//!
//! - a **static mesh** ([`static_mesh`]: an LSMESH1 file, a prop's or an actor's `mesh`): the shape named, bound to the
//!   root bone, every attribute of the template one it writes;
//! - a **glTF model** ([`model_mesh`]: `model({ gltf })`): the model's one shape or the one whose material names a
//!   texture, on the shape's own bones, an attribute the mesh does not give the shape's own most common value, and a
//!   position or UV past 8 written as 32-bit floats (the buffer laid out again).
//!
//! The new buffers go before the GPU pool's object, which moves with everything after it as one block
//! (docs/dev/reference/assets.md, "glTF to BFRES").
use super::{BONE_SIZE, FMAT_SIZE, Fres};
use crate::bin::{align_up, put_u16, put_u32, put_u64, u16_at, u32_at, u64_at};
use crate::room::Room;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "invalid BFRES mesh layout";

/// Offsets loaded from a template must address the specified table before field offsets are added.
struct Data<'a>(&'a [u8]);
impl Data<'_> {
    fn table(&self, field: usize, size: usize) -> Result<usize> {
        let at = usize::try_from(u64_at(self.0, field).ok_or(INVALID)?).map_err(|_| INVALID)?;
        if at == 0 || at > self.0.len() || size > self.0.len() - at {
            return Err(INVALID);
        }
        Ok(at)
    }
    fn short(&self, at: usize) -> usize {
        u16_at(self.0, at).unwrap() as usize
    }
    fn word(&self, at: usize) -> usize {
        u32_at(self.0, at).unwrap() as usize
    }
    fn float(&self, at: usize) -> f32 {
        f32::from_bits(u32_at(self.0, at).unwrap())
    }
}

struct Geometry<'a> {
    vertices: &'a [u8],
    indices: &'a [u8],
    center: [f32; 3],
    half: [f32; 3],
}
impl<'a> Geometry<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self> {
        if bytes.get(..8) != Some(b"LSMESH1\0") || bytes.len() < 16 {
            return Err("expected an LSMESH1 file");
        }
        let data = Data(bytes);
        let nv = data.word(8);
        let ni = data.word(12);
        if !(1..=200_000).contains(&nv)
            || !(3..=600_000).contains(&ni)
            || ni % 3 != 0
            || bytes.len() != 16 + 48 * nv + 4 * ni
        {
            return Err("invalid LSMESH1 counts or length");
        }
        let (vertices, indices) = bytes[16..].split_at(48 * nv);
        Self::new(vertices, indices)
    }

    /// A mesh's vertices (48 bytes each: position, normal, tangent and its handedness, UV, f32s) and its triangles'
    /// indices (u32 each), checked: finite, a position within 10 km, every index one of its vertices.
    fn new(vertices: &'a [u8], indices: &'a [u8]) -> Result<Self> {
        let nv = vertices.len() / 48;
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for vertex in vertices.as_chunks::<48>().0 {
            for c in 0..12 {
                let v = Data(vertex).float(4 * c);
                if !v.is_finite() || v.abs() > if c < 3 { 10000. } else { 65504. } {
                    return Err("invalid vertex value");
                }
                if c < 3 {
                    lo[c] = lo[c].min(v);
                    hi[c] = hi[c].max(v);
                }
            }
        }
        if indices.as_chunks::<4>().0.iter().any(|i| Data(i).word(0) >= nv) {
            return Err("triangle index exceeds vertex count");
        }
        Ok(Self {
            vertices,
            indices,
            center: std::array::from_fn(|i| (hi[i] + lo[i]) * 0.5),
            half: std::array::from_fn(|i| (hi[i] - lo[i]) * 0.5),
        })
    }
}

fn snorm(v: f32, bits: u32) -> u32 {
    ((v.clamp(-1., 1.) * ((1 << (bits - 1)) - 1) as f32).round() as i32 as u32) & ((1 << bits) - 1)
}
/// An f32 as an IEEE half (its mantissa cut, not rounded: the static mesh's bytes as they were).
pub(crate) fn half_float(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 255) as i32 - 112;
    let mant = bits & 0x7fffff;
    if exp < -10 {
        return sign;
    }
    if exp <= 0 {
        return sign | (((mant | 0x800000) + (1 << (13 - exp))) >> (14 - exp)) as u16;
    }
    sign | ((exp as u16) << 10) | (mant >> 13) as u16
}

/// An IEEE half as an f32.
#[cfg(test)]
pub(crate) fn half_to_f32(h: u16) -> f32 {
    let sign = u32::from(h >> 15) << 31;
    let exp = u32::from((h >> 10) & 0x1F);
    let man = u32::from(h & 0x3FF);
    let bits = match (exp, man) {
        (0, 0) => sign,
        (0, m) => {
            // subnormal: normalise it
            let mut e: i32 = -14;
            let mut m = m;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (((e + 127) as u32) << 23) | ((m & 0x3FF) << 13)
        }
        (0x1F, m) => sign | 0x7F80_0000 | (m << 13),
        (e, m) => sign | ((e + 127 - 15) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}
/// An integer format of a bone index (`_i0`) the static mesh did not write: 16, 16_16, 32 and the signed ones;
/// `(components, bytes each)`.
fn wide_int(fmt: usize) -> Option<(usize, usize)> {
    match fmt {
        0x0a03 | 0x0a04 => Some((1, 2)),
        0x1203 | 0x1204 => Some((2, 2)),
        0x1403 | 0x1404 => Some((1, 4)),
        0x0b04 => Some((4, 1)),
        0x0904 => Some((2, 1)),
        0x0204 => Some((1, 1)),
        _ => None,
    }
}

/// The bytes one attribute of `fmt` takes; `None` for a format this does not write.
fn size_of(fmt: usize) -> Option<usize> {
    parts_of(fmt).map(|(count, width)| count * width)
}

/// A format's components and each one's bytes: what an attribute's offset is aligned to (its component's width).
fn parts_of(fmt: usize) -> Option<(usize, usize)> {
    Some(match fmt {
        0x1805 => (3, 4),
        0x1705 => (2, 4),
        0x1905 => (4, 4),
        0x1205 | 0x1201 | 0x1202 => (2, 2),
        0x1505 => (4, 2),
        0x0b01..=0x0b03 => (4, 1),
        0x0901..=0x0903 => (2, 1),
        0x0201 | 0x0203 => (1, 1),
        0x0e02 => (1, 4),
        f => wide_int(f)?,
    })
}

fn encode(dst: &mut [u8], fmt: usize, v: [f32; 4]) -> Result<()> {
    if let Some((count, width)) = wide_int(fmt) {
        if dst.len() < count * width {
            return Err(INVALID);
        }
        for (i, x) in v.into_iter().take(count).enumerate() {
            let q = (x.round() as i64).to_le_bytes();
            dst[width * i..width * (i + 1)].copy_from_slice(&q[..width]);
        }
        return Ok(());
    }
    let (count, width) = match fmt {
        0x1805 => (3, 4),
        0x1705 => (2, 4),
        0x1905 => (4, 4),
        0x1205 | 0x1201 | 0x1202 => (2, 2),
        0x1505 => (4, 2),
        0x0b01..=0x0b03 => (4, 1),
        0x0901..=0x0903 => (2, 1),
        0x0201 | 0x0203 => (1, 1),
        0x0e02 => {
            if dst.len() < 4 {
                return Err(INVALID);
            }
            put_u32(
                dst,
                0,
                snorm(v[0], 10) | (snorm(v[1], 10) << 10) | (snorm(v[2], 10) << 20) | (snorm(v[3], 2) << 30),
            );
            return Ok(());
        }
        _ => return Err("unsupported vertex attribute format"),
    };
    if dst.len() < count * width {
        return Err(INVALID);
    }
    for (i, x) in v.into_iter().take(count).enumerate() {
        if width == 4 {
            put_u32(dst, 4 * i, x.to_bits());
            continue;
        }
        let val = match fmt & 255 {
            5 => u32::from(half_float(x)),
            2 => snorm(x, (8 * width) as u32),
            1 => (x.clamp(0., 1.) * if width == 2 { 65535. } else { 255. }).round() as u32,
            _ => x.max(0.).round() as u32,
        };
        if width == 2 { put_u16(dst, 2 * i, val as u16) } else { dst[i] = val as u8 }
    }
    Ok(())
}

fn root_binding(d: &Data<'_>, out: &mut [u8], f: &Fres<'_>, shape: usize) -> Result<usize> {
    let weights = d.0[shape + 0x5a];
    if weights == 0 {
        return Ok(0);
    }
    let sk = d.table(f.fmdl as usize + 0x18, 0x40)?;
    let smooth = d.short(sk + 0x3a);
    let rigid = d.short(sk + 0x3c);
    let range = if weights > 1 { 0..smooth } else { smooth..smooth + rigid };
    let slots = d.table(sk + 0x18, 2 * (smooth + rigid))?;
    let skin_count = d.short(shape + 0x58);
    if range.is_empty() || skin_count == 0 || weights > 4 {
        return Err("unsupported skin layout");
    }
    let skin = d.table(shape + 0x20, 2 * skin_count)?;
    let bind = range.clone().find(|i| d.short(slots + 2 * i) == 0).unwrap_or(range.start);
    let previous = d.short(slots + 2 * bind);
    if bind > 255 || previous >= f.nbones {
        return Err("invalid root matrix slot");
    }
    let bone_field = f.bones_at as usize + if weights > 1 { 0x24 } else { 0x26 };
    put_u16(out, bone_field + BONE_SIZE as usize * previous, 0xffff);
    put_u16(out, bone_field, bind as u16);
    put_u16(out, slots + 2 * bind, 0);
    put_u16(out, skin, 0);
    if weights > 1 {
        let inv = d.table(sk + 0x20, 48 * smooth)? + 48 * bind;
        for i in 0..12 {
            put_u32(out, inv + 4 * i, if [0, 5, 10].contains(&i) { 1f32.to_bits() } else { 0 })
        }
    }
    Ok(bind)
}

fn update_draws(
    d: &Data<'_>,
    out: &mut [u8],
    shapes: std::ops::Range<usize>,
    selected: usize,
    g: &Geometry<'_>,
    index_offset: usize,
    root: bool,
) -> Result<()> {
    let count = (g.indices.len() / 4) as u32;
    let radius = g.half.iter().map(|x| x * x).sum::<f32>().sqrt();
    let mut budget = d.0.len() / 8;
    for shape in shapes.step_by(0x60) {
        let chosen = shape == selected;
        let weights = d.0[shape + 0x5a];
        let lods = d.0[shape + 0x5b] as usize;
        if lods == 0 {
            if chosen {
                return Err("shape has no LODs");
            }
            continue;
        }
        let meshes = d.table(shape + 0x18, 0x38 * lods)?;
        let mut boxes = 0;
        if chosen && root {
            put_u16(out, shape + 0x54, 0);
            put_u16(out, shape + 0x58, u16::from(weights != 0));
        }
        for lod in 0..lods {
            let m = meshes + lod * 0x38;
            let n = d.short(m + 0x34);
            if n == 0 || n > budget {
                return Err(INVALID);
            }
            budget -= n;
            let sub = d.table(m, 8 * n)?;
            put_u32(out, m + 0x2c, if chosen { count } else { 0 });
            // (the mesh is one sub-mesh, and the LOD says so: a shape of five, its first with the whole mesh and four
            // empty after it, was not drawn at all by the game, `Obj_LiftRock_B_01`)
            if chosen {
                put_u16(out, m + 0x34, 1);
            }
            for k in 0..n {
                put_u32(out, sub + 8 * k, 0);
                put_u32(out, sub + 8 * k + 4, if chosen && k == 0 { count } else { 0 });
            }
            if !chosen {
                continue;
            }
            let size = d.table(m + 0x18, 16)?;
            for (i, v) in [index_offset as u32, 3, 2, count, 0].into_iter().enumerate() {
                put_u32(out, m + 0x20 + 4 * i, v)
            }
            put_u32(out, size, count * 4);
            let box_at = d.table(shape + 0x38, boxes + 24 * (n + 1))? + boxes;
            for i in 0..=n {
                for c in 0..3 {
                    put_u32(out, box_at + 24 * i + 4 * c, g.center[c].to_bits());
                    put_u32(out, box_at + 24 * i + 12 + 4 * c, g.half[c].to_bits());
                }
            }
            // A shape has one bounding sphere, whatever its LOD count: in the game's rigid multi-LOD models the LODs'
            // sub-mesh tables follow it, so a sphere written per LOD overwrote the near LODs' draw counts. Every LOD
            // draws the same mesh here, so the one sphere holds them all.
            if lod == 0 {
                let sphere = d.table(shape + 0x40, 16)?;
                for c in 0..3 {
                    put_u32(out, sphere + 4 * c, g.center[c].to_bits())
                }
                put_u32(out, sphere + 12, radius.to_bits());
            }
            boxes += 24 * (n + 1);
        }
    }
    Ok(())
}

fn relocate(d: &Data<'_>, out: &mut [u8], sec: usize, insert: usize, add: usize) -> Result<()> {
    let entries = sec + 6 * 24;
    let mut budget = d.0.len() / 8;
    for section in 0..6 {
        let s = sec + 24 * section;
        let start = d.word(s + 8);
        let size = d.word(s + 12);
        if start > d.0.len() || size > d.0.len() - start {
            return Err(INVALID);
        }
        if start >= insert {
            put_u32(out, s + add + 8, (start + add) as u32)
        }
        if section == 2 {
            put_u32(out, s + add + 12, (size + add) as u32)
        }
        let first = d.word(s + 16);
        let count = d.word(s + 20);
        if first + count > (d.0.len() - entries) / 8 {
            return Err(INVALID);
        }
        for i in first..first + count {
            let e = entries + 8 * i;
            let loc = d.word(e);
            let structs = d.short(e + 4);
            let ptrs = d.0[e + 6] as usize;
            let skip = d.0[e + 7] as usize;
            if structs * ptrs > budget || loc > d.0.len() {
                return Err(INVALID);
            }
            budget -= structs * ptrs;
            if loc >= insert {
                put_u32(out, e + add, (loc + add) as u32)
            }
            for k in 0..structs {
                for p in 0..ptrs {
                    let at = loc + 8 * (k * (ptrs + skip) + p);
                    let target = u64_at(d.0, at).ok_or(INVALID)?;
                    if target > d.0.len() as u64 {
                        return Err(INVALID);
                    }
                    if target >= insert as u64 {
                        put_u64(out, at + if at >= insert { add } else { 0 }, target + add as u64)
                    }
                }
            }
        }
    }
    Ok(())
}

/// An LSMESH1 file's bounds, checked as an import checks it: the box's center and its half sizes, in metres.
pub fn mesh_bounds(source: &[u8]) -> Result<([f32; 3], [f32; 3])> {
    let g = Geometry::read(source)?;
    Ok((g.center, g.half))
}

/// Import a portable mesh into a decompressed BFRES template, preserving its materials and skeleton.
pub fn static_mesh(template: &[u8], source: &[u8], name: &str) -> Result<Vec<u8>> {
    let g = Geometry::read(source)?;
    put(template, &g, Pick::Named(name), Fit::Root)
}

/// A glTF model's mesh ([`model_mesh`]): its vertices (each a position, a normal, a tangent with its handedness and a
/// UV) and its triangles' indices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    /// Each vertex's position, in metres.
    pub positions: Vec<[f32; 3]>,
    /// Its normal, unit length.
    pub normals: Vec<[f32; 3]>,
    /// Its tangent and handedness (w).
    pub tangents: Vec<[f32; 4]>,
    /// Its UV (0, 0 the texture's top left).
    pub uvs: Vec<[f32; 2]>,
    /// The triangles, three indices each.
    pub indices: Vec<u32>,
    /// One colour every vertex's `_c0` is (RGBA, 0..1), where the shape has one (none: the shape's own most common
    /// `_c0`). What it does is the shape's material's: many ignore it, a two-layer one blends by it.
    pub color: Option<[f32; 4]>,
}

/// The model writer's version, in the key of every model made with a mesh (a glTF model's, a skin's `[mesh]`): a change
/// to how a mesh is read or written makes every one again (2: a glTF's UVs kept on a part with no texture; 3: 32-bit
/// positions and UVs past 8; 4: any shape of the model, the pool added to; 5: an attribute the mesh does not give is
/// the shape's most common value; 6: a shape on one bone taken; 7: a weighted shape taken, every vertex on its most
/// common bones and weights; 8: on the bone most of the shape's vertices are mainly on; 9: a mesh's colour in `_c0`;
/// 10: the static mesh's writer, one for both: the buffers put before the pool's object, u32 indices, the other shapes'
/// draws empty; 11: the shape's sub-mesh count set to 1, a static mesh in a shape with a `bake` UV).
pub const MODEL_VERSION: u32 = 11;

/// A position (metres) or UV past this makes a glTF model's positions and UVs 32-bit floats (a half float's step
/// there is 1/256: 4 mm, a texel of a 1024 texture a tile).
const WIDE: f32 = 8.0;

/// A copy of `template` (a game model, decompressed) with `mesh` in place of one shape's vertices and indices: the
/// shape whose material names the texture `wears` (`None`: the model's one shape), on the shape's own bones (a
/// weighted shape's mesh wholly on the bone most of its vertices are mainly on); every other shape drawn as nothing.
/// The vertices are written in the shape's own layout, an attribute the mesh does not give the shape's own most common
/// value (`_c0` the mesh's `color` when it has one); a UV past 0..1 makes a 16_16 unorm UV a 16_16 float one, a
/// position or UV past 8 makes both 32-bit floats, the buffer laid out again.
pub fn model_mesh(template: &[u8], mesh: &Mesh, wears: Option<&str>) -> std::result::Result<Vec<u8>, String> {
    let n = mesh.positions.len();
    if n == 0
        || [mesh.normals.len(), mesh.tangents.len(), mesh.uvs.len()] != [n; 3]
        || mesh.indices.is_empty()
        || !mesh.indices.len().is_multiple_of(3)
    {
        return Err("the mesh is empty or its lists differ in length".to_owned());
    }
    let mut vertices = Vec::with_capacity(48 * n);
    for i in 0..n {
        let (p, nr, t, uv) = (mesh.positions[i], mesh.normals[i], mesh.tangents[i], mesh.uvs[i]);
        for v in p.into_iter().chain(nr).chain(t).chain(uv) {
            vertices.extend_from_slice(&v.to_le_bytes());
        }
    }
    let indices: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let g = Geometry::new(&vertices, &indices).map_err(str::to_owned)?;
    put(template, &g, Pick::Wears(wears), Fit::Own { color: mesh.color }).map_err(|why| match (why, wears) {
        (NO_SHAPE, Some(t)) => format!("no shape of the copied model has a material naming {t}"),
        (why, _) => why.to_owned(),
    })
}

const NO_SHAPE: &str = "no shape of the copied model wears the texture";

/// Which shape the mesh goes in.
#[derive(Clone, Copy)]
enum Pick<'a> {
    /// The shape of this name (a static mesh's).
    Named(&'a str),
    /// The one whose material names this texture; `None`: the model's one shape (a glTF model's).
    Wears(Option<&'a str>),
}

/// How the mesh's vertices sit in the shape.
#[derive(Clone, Copy)]
enum Fit {
    /// A static mesh's: bound to the root bone (its transform the identity), every attribute of the template one it
    /// writes (the baked light's UV, `bake`, the shape's most common value), the layout as it is.
    Root,
    /// A glTF model's: on the shape's own bones, an attribute the mesh does not give the shape's most common value,
    /// `color` in `_c0`, a position or UV past [`WIDE`] laid out again in 32-bit floats.
    Own { color: Option<[f32; 4]> },
}

/// The textures a material names (its +0x20 array, their count the u8 at +0xA2).
fn named_by<'a>(f: &Fres<'a>, d: &Data<'_>, m: usize) -> Vec<&'a [u8]> {
    if m >= f.nmat {
        return Vec::new();
    }
    let at = f.mats as usize + FMAT_SIZE as usize * m;
    let count = d.0[at + 0xa2] as usize;
    let Ok(arr) = d.table(at + 0x20, 8 * count) else { return Vec::new() };
    (0..count).filter_map(|i| f.str_at(u64_at(d.0, arr + 8 * i)?)).collect()
}

/// One attribute of the shape's vertices: where its entry is, its name, format, offset and buffer, and its offset in
/// the shape's own vertices (the template's, read for its most common value).
struct Attr<'a> {
    at: usize,
    key: &'a [u8],
    fmt: usize,
    offset: usize,
    buffer: usize,
    own: usize,
}

fn put(template: &[u8], g: &Geometry<'_>, pick: Pick<'_>, fit: Fit) -> Result<Vec<u8>> {
    let f = Fres::open(template).map_err(|_| INVALID)?;
    let d = Data(&template[..f.n as usize]);
    let root = f.bones_at as usize;
    if let Fit::Root = fit {
        if f.nbones == 0 {
            return Err("no root bone");
        }
        if d.short(root + 0x22) != 0xffff {
            return Err("first bone is not a root");
        }
        // (scale 1, no turn, no move: the rotation is Euler angles when bit 12 of the flags at +0x2C is set, x y z
        // all 0, else a quaternion, x y z 0 and w 1 or -1; a NaN fails each test)
        let euler = (d.word(root + 0x2c) >> 12) & 1 == 1;
        let near = |at: usize, v: f32| (d.float(at) - v).abs() <= 1e-6;
        let identity = (0..3)
            .all(|c| near(root + 0x30 + 4 * c, 1.) && near(root + 0x3c + 4 * c, 0.) && near(root + 0x4c + 4 * c, 0.))
            && (euler || near(root + 0x48, 1.) || near(root + 0x48, -1.));
        if !identity {
            return Err("root transform must be identity");
        }
    }
    let n = d.short(f.fmdl as usize + 0x6a);
    if n == 0 || n > 4096 {
        return Err(INVALID);
    }
    let start = d.table(f.fmdl as usize + 0x28, 0x60 * n)?;
    let shapes = start..start + 0x60 * n;
    let mut selected = None;
    for sh in shapes.clone().step_by(0x60) {
        if &d.0[sh..sh + 4] != b"FSHP" {
            return Err(INVALID);
        }
        let chosen = match pick {
            Pick::Named(name) => f.str_at(u64_at(d.0, sh + 8).ok_or(INVALID)?).ok_or(INVALID)? == name.as_bytes(),
            Pick::Wears(Some(t)) => selected.is_none() && named_by(&f, &d, d.short(sh + 0x52)).contains(&t.as_bytes()),
            Pick::Wears(None) => n == 1,
        };
        if chosen {
            selected = Some(sh)
        }
    }
    let sh = selected.ok_or(match pick {
        Pick::Named(_) => "shape not found",
        Pick::Wears(Some(_)) => NO_SHAPE,
        Pick::Wears(None) => "the copied model has several shapes: `wears` picks the one the mesh goes in",
    })?;
    if d.0[sh + 0x5c] != 0 {
        return Err("shape has morph targets");
    }
    let v = d.table(sh + 0x10, 0x58)?;
    let na = d.0[v + 0x4c] as usize;
    let nb = d.0[v + 0x4d] as usize;
    if &d.0[v..v + 4] != b"FVTX" || !(1..=32).contains(&na) || !(1..=16).contains(&nb) {
        return Err(INVALID);
    }
    let attrs = d.table(v + 8, 16 * na)?;
    let sizes = d.table(v + 0x30, 16 * nb)?;
    let strides = d.table(v + 0x38, 16 * nb)?;
    let sec = f.rlt as usize + 16;
    if sec + 24 * 6 > d.0.len() || d.word(sec - 8) != 6 {
        return Err("unsupported relocation layout");
    }
    let base = d.word(sec + 24 + 8);
    let insert = d.word(sec + 4 * 24 + 8);
    let bi = d.table(0xb0, 16)?;
    if insert > f.rlt as usize
        || insert < base
        || insert % 4096 != 0
        || u64_at(d.0, bi + 8) != Some(base as u64)
        || d.word(sec + 2 * 24 + 8) + d.word(sec + 2 * 24 + 12) != insert
    {
        return Err("unsupported GPU buffer layout");
    }
    let nv = g.vertices.len() / 48;
    let mut layout = Vec::with_capacity(na);
    for a in (attrs..attrs + 16 * na).step_by(16) {
        let key = f.str_at(u64_at(d.0, a).ok_or(INVALID)?).ok_or(INVALID)?;
        let (fmt, offset, buffer) = (d.short(a + 8), d.short(a + 12), d.short(a + 14));
        layout.push(Attr { at: a, key, fmt, offset, buffer, own: offset });
    }
    let mut stride_of: Vec<usize> = (0..nb).map(|i| d.word(strides + 16 * i)).collect();
    // (a glTF model's: its UVs past 0..1 in a 16_16 unorm made 16_16 float; a position or UV past WIDE makes both
    // 32-bit floats, each buffer laid out again, its attributes one after the other in their order)
    let mut relaid = false;
    if let Fit::Own { .. } = fit {
        let vertex = |i: usize, c: usize| Data(&g.vertices[48 * i..48 * i + 48]).float(4 * c);
        let uv_past =
            |lim: f32| (0..nv).any(|i| [vertex(i, 10), vertex(i, 11)].iter().any(|u| !(-lim..=lim).contains(u)));
        let wide_uv = (0..nv).any(|i| [vertex(i, 10), vertex(i, 11)].iter().any(|u| !(0.0..=1.0).contains(u)));
        let wide = (0..nv).any(|i| (0..3).any(|c| vertex(i, c).abs() > WIDE)) || uv_past(WIDE);
        for at in &mut layout {
            match at.key {
                b"_u0" if at.fmt == 0x1201 && wide_uv => at.fmt = 0x1205,
                _ => {}
            }
            if wide {
                match at.key {
                    b"_p0" => at.fmt = 0x1805,
                    b"_u0" => at.fmt = 0x1705,
                    _ => {}
                }
            }
            size_of(at.fmt).ok_or("unsupported vertex attribute format")?;
        }
        if wide {
            relaid = true;
            for (i, stride) in stride_of.iter_mut().enumerate() {
                let mut mine: Vec<&mut Attr<'_>> = layout.iter_mut().filter(|a| a.buffer == i).collect();
                mine.sort_by_key(|a| a.own);
                // (each attribute at its component's width, the stride at 4: a float pair never at an odd offset,
                // which the GPU reads wrong on some drivers)
                let mut next = 0;
                for a in mine {
                    let (count, width) = parts_of(a.fmt).unwrap_or((0, 1));
                    next = align_up(next, width);
                    a.offset = next;
                    next += count * width;
                }
                *stride = align_up(next, 4);
            }
        }
    }
    let mut buffers = Vec::with_capacity(nb);
    let mut add = align_up(g.indices.len(), 8);
    for &stride in &stride_of {
        if !(1..=256).contains(&stride) {
            return Err("unsupported vertex stride");
        }
        buffers.push((insert + add, stride));
        add = align_up(add + stride * nv, 8);
    }
    add = align_up(add, 4096);
    if d.0.len() + add > 256 << 20 {
        return Err("imported model exceeds 256 MiB");
    }
    // The shape, vertex and skeleton metadata precede the GPU allocation.
    // Restrict every metadata table dereference below to that prefix.
    let meta = Data(&d.0[..insert]);
    if [
        sh + 0x60,
        shapes.end,
        v + 0x58,
        attrs + 16 * na,
        sizes + 16 * nb,
        strides + 16 * nb,
        bi + 16,
        root + f.nbones * BONE_SIZE as usize,
        f.fmdl as usize + 0x78,
        f.str_at as usize + 16,
    ]
    .into_iter()
    .any(|end| end > insert)
    {
        return Err(INVALID);
    }
    let mut out = vec![0; d.0.len() + add];
    out[..insert].copy_from_slice(meta.0);
    out[insert + add..].copy_from_slice(&d.0[insert..]);
    out[insert..insert + g.indices.len()].copy_from_slice(g.indices);
    let bind = if let Fit::Root = fit { root_binding(&meta, &mut out, &f, sh)? } else { 0 };
    // (a glTF model's: the shape's own vertices, where an attribute the mesh does not give is read: its buffers one
    // after another from the pool's offset the shape names, as they are written here; a weighted shape's main bone)
    let own_n = d.word(v + 0x50);
    let mut own_at = Vec::with_capacity(nb);
    let mut at = base + d.word(v + 0x48);
    for i in 0..nb {
        own_at.push(at);
        at = align_up(at + d.word(sizes + 16 * i), 8);
    }
    let own_stride = |i: usize| d.word(strides + 16 * i);
    let main = layout
        .iter()
        .find(|a| a.key == b"_i0")
        .filter(|_| matches!(fit, Fit::Own { .. }) && d.0[sh + 0x5a] >= 2)
        .and_then(|a| {
            let width = wide_int(a.fmt).map_or(1, |(_, w)| w);
            main_bone(d.0, own_at.get(a.buffer)? + a.own, own_stride(a.buffer), own_n, width)
        });
    let mut position = false;
    for a in &layout {
        let &(start, stride) = buffers.get(a.buffer).ok_or(INVALID)?;
        if a.offset >= stride {
            return Err(INVALID);
        }
        // (an attribute the mesh does not give, of a static mesh's the baked light's UV alone: the shape's own most
        // common value, its bytes as they are)
        let own = match (fit, a.key) {
            (Fit::Root, k) => k.starts_with(b"bake"),
            (Fit::Own { .. }, b"_p0" | b"_n0" | b"_t0" | b"_u0") => false,
            (Fit::Own { color }, b"_c0") => color.is_none(),
            (Fit::Own { .. }, k) => main.is_none() || !(k.starts_with(b"_i") || k.starts_with(b"_w")),
        };
        let kept = own_at
            .get(a.buffer)
            .filter(|_| own)
            .and_then(|&o| most_common(d.0, o + a.own, own_stride(a.buffer), own_n, size_of(a.fmt)?));
        for (i, vertex) in g.vertices.as_chunks::<48>().0.iter().enumerate() {
            let at = start + stride * i;
            if let Some(k) = &kept {
                out.get_mut(at + a.offset..at + a.offset + k.len()).ok_or(INVALID)?.copy_from_slice(k);
                continue;
            }
            let mut vals = [0.; 4];
            let src = Data(vertex);
            let (first, count) = match (fit, a.key) {
                (_, b"_p0") => {
                    position = true;
                    (0, 3)
                }
                (_, b"_n0") => (3, 3),
                (_, b"_t0") => (6, 4),
                (Fit::Own { .. }, b"_u0") => (10, 2),
                (Fit::Root, k) if k.starts_with(b"_u") => (10, 2),
                (Fit::Root, b"_w0") => {
                    vals[0] = 1.;
                    (0, 0)
                }
                (Fit::Root, b"_i0") => {
                    vals.fill(bind as f32);
                    (0, 0)
                }
                (Fit::Root, b"_c0") => {
                    vals.fill(1.);
                    (0, 0)
                }
                (Fit::Root, _) => return Err("unsupported template attribute"),
                (Fit::Own { color }, b"_c0") => {
                    vals = color.unwrap_or([1.; 4]);
                    (0, 0)
                }
                (Fit::Own { .. }, k) if k.starts_with(b"_i") => {
                    vals.fill(main.unwrap_or(0) as f32);
                    (0, 0)
                }
                (Fit::Own { .. }, b"_w0") => {
                    vals[0] = 1.;
                    (0, 0)
                }
                (Fit::Own { .. }, _) => (0, 0),
            };
            for (j, val) in vals[..count].iter_mut().enumerate() {
                *val = src.float(4 * (first + j))
            }
            encode(&mut out[at + a.offset..at + stride], a.fmt, vals)?;
        }
    }
    if !position {
        return Err("template has no position attribute");
    }
    if relaid {
        for a in &layout {
            put_u32(&mut out, a.at + 8, a.fmt as u32);
            put_u16(&mut out, a.at + 12, a.offset as u16);
        }
        for (i, &(_, stride)) in buffers.iter().enumerate() {
            put_u32(&mut out, strides + 16 * i, stride as u32);
        }
    } else {
        for a in layout.iter().filter(|a| a.fmt != d.short(a.at + 8)) {
            put_u32(&mut out, a.at + 8, a.fmt as u32);
        }
    }
    for (i, &(_, stride)) in buffers.iter().enumerate() {
        put_u32(&mut out, sizes + 16 * i, (stride * nv) as u32)
    }
    put_u32(&mut out, v + 0x48, (buffers[0].0 - base) as u32);
    put_u32(&mut out, v + 0x50, nv as u32);
    out[v + 0x54] = d.0[sh + 0x5a];
    update_draws(&meta, &mut out, shapes, sh, g, insert - base, matches!(fit, Fit::Root))?;
    relocate(&d, &mut out, sec, insert, add)?;
    // (the header's 32-bit offset of the file's name, at 0x10, is in no relocation table: moved by hand when the name
    // is after the insert, as it is when a skin's rename had no room in the string pool and put it past the table)
    let file_name = d.word(0x10);
    if file_name >= insert {
        put_u32(&mut out, 0x10, (file_name + add).try_into().map_err(|_| INVALID)?);
    }
    let rlt = f.rlt as usize + add;
    for (at, val) in [
        (bi + 4, d.word(bi + 4) + add),
        (0x18, rlt),
        (0x1c, d.0.len() + add),
        (rlt + 4, rlt),
        (f.str_at as usize + 8, d.word(f.str_at as usize + 8) + add),
    ] {
        put_u32(&mut out, at, val.try_into().map_err(|_| INVALID)?);
    }
    Ok(out)
}

/// The value most of a vertex buffer's `n` vertices give an attribute (`size` bytes at `at`, the next vertex `stride`
/// on), as it is written; a tie the lowest bytes. `None` when it has no vertex or the buffer ends before them.
///
/// The game's materials read a shape's vertex colours and second UVs as data, not as a colour: a two-layer ground's
/// blend (a cliff's `_c0` black throughout: its first layer), a roof's tint, a gate's moss. A mesh put in that shape has
/// none of its own, so each vertex takes the shape's usual value: the material draws it as it draws most of the shape.
fn most_common(b: &[u8], at: usize, stride: usize, n: usize, size: usize) -> Option<Vec<u8>> {
    if n == 0 || size == 0 || stride < size {
        return None;
    }
    let end = at.checked_add((n - 1).checked_mul(stride)?)?.checked_add(size)?;
    if end > b.len() {
        return None;
    }
    let mut count: std::collections::HashMap<&[u8], usize> = std::collections::HashMap::new();
    for i in 0..n {
        *count.entry(&b[at + i * stride..at + i * stride + size]).or_default() += 1;
    }
    count.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(x.0))).map(|(v, _)| v.to_vec())
}

/// The bone most of a weighted shape's vertices are mainly on: the most common first component of their `_i0` (`width`
/// bytes a component, at `at`, the next vertex `stride` on); a tie the lowest. A letter's body, not the flap that
/// folds: the pair of bones a vertex names varies along a fold, its main one does not.
fn main_bone(b: &[u8], at: usize, stride: usize, n: usize, width: usize) -> Option<u32> {
    if n == 0 || width == 0 || width > 4 || stride < width {
        return None;
    }
    let end = at.checked_add((n - 1).checked_mul(stride)?)?.checked_add(width)?;
    if end > b.len() {
        return None;
    }
    let mut count: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for i in 0..n {
        let mut v = [0u8; 4];
        v[..width].copy_from_slice(&b[at + i * stride..at + i * stride + width]);
        *count.entry(u32::from_le_bytes(v)).or_default() += 1;
    }
    count.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))).map(|(v, _)| v)
}

/// The textures each material of `model` (a game model, decompressed) names, in the materials' order: what a glTF
/// model's `wears` picks a shape by ([`super::Shape::material`] its material's index).
///
/// # Errors
/// A model that is not one, or whose materials name more bytes of textures than the file has (thousands of materials
/// may all point at one list of one long name).
pub fn material_textures(model: &[u8]) -> std::result::Result<Vec<Vec<String>>, String> {
    let f = Fres::open(model).map_err(|e| e.to_string())?;
    let d = Data(&model[..f.n as usize]);
    let (mut out, room) = (Vec::with_capacity(f.nmat), Room::of(d.0));
    for m in 0..f.nmat {
        let mut names = Vec::new();
        for t in named_by(&f, &d, m) {
            // (a name's pointer with it: an empty name is made too; its bytes as they are kept: one that is no UTF-8
            // becomes three)
            let t = String::from_utf8_lossy(t);
            if !room.take(t.len() as u64 + 8) {
                return Err("a BFRES whose materials name more bytes of textures than it has".into());
            }
            names.push(t.into_owned());
        }
        out.push(names);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Materials that all point at one list of one long name: refused, not copied out for each.
    #[test]
    fn materials_that_share_one_list_of_names_are_not_copied_without_bound() {
        let plain = crate::assets::bfres::make::bfres("M", "p.M", &["Tex"], &["Root"], 0);
        assert_eq!(material_textures(&plain).unwrap(), [["Tex"]]);
        // (the second: names that fit as the file has them, not as they are kept, each byte that is no UTF-8 three)
        for b in [names_shared(plain.clone(), b'x', 200, 255, 0), names_shared(plain.clone(), 0xFF, 1, 100, 30_000)] {
            assert!(crate::assets::bfres::info(&b).is_ok(), "each of its offsets is inside the file");
            let read = material_textures(&b);
            let bytes: usize = read.iter().flatten().flatten().map(String::len).sum();
            assert!(bytes <= b.len(), "{bytes} bytes of names from a model of {}", b.len());
            assert!(read.is_err_and(|e| e.contains("more bytes of textures than it has")));
        }
        assert!(material_textures(&names_shared(plain, b'x', 1, 100, 30_000)).is_ok(), "the same of ASCII fits");
    }

    /// The model `b` with `mats` materials that share one list of `names` pointers to one name of 255 times `byte`, and
    /// `more` bytes after them.
    fn names_shared(mut b: Vec<u8>, byte: u8, mats: usize, names: u8, more: usize) -> Vec<u8> {
        let name = b.len() as u64;
        b.extend(255u16.to_le_bytes());
        b.extend([byte; 256]);
        let end = b.len();
        b[end - 1] = 0;
        let list = b.len() as u64;
        for _ in 0..names {
            b.extend(name.to_le_bytes());
        }
        let first = b.len();
        for m in 0..mats {
            b.resize(first + 0xB0 * (m + 1), 0);
            let at = first + 0xB0 * m;
            b[at..at + 4].copy_from_slice(b"FMAT");
            put_u64(&mut b, at + 0x20, list);
            b[at + 0xA2] = names;
        }
        b.resize(b.len() + more, 0);
        // (the model at 0x100: its materials' place and count)
        put_u64(&mut b, 0x138, first as u64);
        put_u16(&mut b, 0x16C, mats as u16);
        let size = b.len() as u32;
        put_u32(&mut b, 0x1C, size);
        b
    }

    fn w16(b: &mut [u8], at: usize, v: u16) {
        b[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn w32(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// A made-up game model a mesh can go into: one root bone, one material and one rigid shape named `shape` of one
    /// LOD, three vertices in one buffer of `stride` bytes, its attributes `attrs` (name, format, offset), its buffers
    /// and relocation table laid out as the game's are (tests/py/test_bfres_static_mesh.py's fixture, cut down).
    pub(crate) fn template_of(shape: &str, attrs: &[(&str, u16, u16)], stride: u32) -> Vec<u8> {
        const END: usize = 0x3010;
        assert!(attrs.len() <= 10, "the attribute table ends at the sizes' table");
        let mut b = vec![0u8; END];
        let mut ptrs: [Vec<usize>; 6] = Default::default();
        b[..8].copy_from_slice(b"FRES    ");
        w32(&mut b, 8, 0xa0400);
        w16(&mut b, 12, 0xfeff);
        w16(&mut b, 14, 12);
        for (at, magic) in
            [(0x100, b"FMDL"), (0x180, b"FSKL"), (0x280, b"FMAT"), (0x400, b"FSHP"), (0x500, b"FVTX"), (0x800, b"_STR")]
        {
            b[at..at + 4].copy_from_slice(magic);
        }
        // (the strings: each its length, its bytes and a NUL, at even places)
        let mut at = 0x818;
        let attr_refs: Vec<usize> = (0..attrs.len()).map(|k| 0x580 + 16 * k).collect();
        let mut strings: Vec<(&str, Vec<usize>)> =
            vec![("Template", vec![0x20, 0x108]), ("Root", vec![0x200]), (shape, vec![0x408]), ("Mat", vec![0x288])];
        strings.extend(attrs.iter().zip(&attr_refs).map(|((name, ..), r)| (*name, vec![*r])));
        for (name, refs) in &strings {
            w16(&mut b, at, name.len() as u16);
            b[at + 2..at + 2 + name.len()].copy_from_slice(name.as_bytes());
            for r in refs {
                w32(&mut b, *r, at as u32);
                ptrs[0].push(*r);
            }
            at = (at + 2 + name.len() + 2) & !1;
        }
        for (from, to, section) in [
            (0x28, 0x100, 0),
            (0xb0, 0x780, 0),
            (0xd0, 0x814, 0),
            (0x118, 0x180, 0),
            (0x120, 0x500, 0),
            (0x128, 0x400, 0),
            (0x138, 0x280, 0),
            (0x190, 0x200, 0),
            (0x410, 0x500, 0),
            (0x418, 0x660, 0),
            (0x438, 0x720, 0),
            (0x440, 0x760, 0),
            (0x660, 0x700, 0),
            (0x678, 0x790, 0),
            (0x508, 0x580, 0),
            (0x530, 0x620, 0),
            (0x538, 0x630, 0),
            (0x788, 0x1000, 1),
            (0xa8, 0x3000, 4),
            (0x668, 0x3000, 4),
            (0x518, 0x3000, 4),
        ] {
            w32(&mut b, from, to);
            ptrs[section].push(from);
        }
        // (the model's one vertex buffer, shape and material; its skeleton's one bone, a root that is the identity)
        for at in [0x168, 0x16a, 0x16c] {
            w16(&mut b, at, 1);
        }
        w16(&mut b, 0x1b8, 1);
        w16(&mut b, 0x222, 0xffff);
        for at in [0x230, 0x234, 0x238, 0x248] {
            w32(&mut b, at, 1f32.to_bits());
        }
        // (the shape, rigid, with one LOD of one triangle; its three vertices)
        b[0x45b] = 1;
        for (at, v) in [(0x684, 3), (0x688, 1), (0x68c, 3), (0x704, 3), (0x790, 6)] {
            w32(&mut b, at, v);
        }
        w16(&mut b, 0x694, 1);
        w32(&mut b, 0x548, 0x1000);
        (b[0x54c], b[0x54d]) = (attrs.len() as u8, 1);
        w32(&mut b, 0x550, 3);
        for ((_, format, offset), r) in attrs.iter().zip(&attr_refs) {
            w16(&mut b, r + 8, *format);
            w16(&mut b, r + 12, *offset);
        }
        w32(&mut b, 0x620, 3 * stride);
        w32(&mut b, 0x630, stride);
        w32(&mut b, 0x784, 0x2000);
        w32(&mut b, 0xd8, (at - 0x800) as u32);
        w16(&mut b, 0xdc, 1);
        w32(&mut b, 0x808, (END - 0x800) as u32);
        w32(&mut b, 0x810, strings.len() as u32);
        w32(&mut b, 0x18, END as u32);
        // (the relocation table: six sections, then each one's pointers)
        b.extend_from_slice(b"_RLT");
        for v in [END as u32, 6, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let mut first = 0;
        let spans = [(0, at), (0x1000, 0x1000), (0x2000, 0x1000), (0x3000, 0), (0x3000, 0x10), (END, 0)];
        for ((start, size), locs) in spans.into_iter().zip(&ptrs) {
            b.extend_from_slice(&0u64.to_le_bytes());
            for v in [start, size, first, locs.len()] {
                b.extend_from_slice(&(v as u32).to_le_bytes());
            }
            first += locs.len();
        }
        for loc in ptrs.iter().flatten() {
            b.extend_from_slice(&(*loc as u32).to_le_bytes());
            b.extend_from_slice(&[1, 0, 1, 0]);
        }
        let size = b.len() as u32;
        w32(&mut b, 0x1c, size);
        b
    }

    /// [`template_of`] with one attribute, the position as three floats.
    pub(crate) fn template(shape: &str) -> Vec<u8> {
        template_of(shape, &[("_p0", 0x1805, 0)], 12)
    }

    /// An LSMESH1 file of these vertices (position, normal, tangent and handedness, UV) and indices.
    fn lsmesh(vertices: &[[f32; 12]], indices: &[u32]) -> Vec<u8> {
        let mut m = b"LSMESH1\0".to_vec();
        m.extend_from_slice(&(vertices.len() as u32).to_le_bytes());
        m.extend_from_slice(&(indices.len() as u32).to_le_bytes());
        m.extend(vertices.iter().flatten().flat_map(|v| v.to_le_bytes()));
        m.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
        m
    }

    /// A triangle `size` metres along x and y, its UVs within 0..1.
    fn triangle(size: f32) -> Vec<u8> {
        let v = |x: f32, y: f32, u: f32, w: f32| [x, y, 0., 0., 0., 1., 1., 0., 0., -1., u, w];
        lsmesh(&[v(0., 0., 0., 1.), v(size, 0., 1., 1.), v(0., size, 0., 0.)], &[2, 0, 1])
    }

    /// [`a_static_mesh_writes_the_bytes_it_wrote_before`]'s made models, `(length, FNV-1a)`, as #3819's writer made them.
    const GOLDEN: [(usize, u64); 3] =
        [(16776, 14_503_595_803_438_679_729), (16816, 8_686_486_068_199_018_786), (16776, 3_882_860_600_618_625_130)];

    /// FNV-1a: a made model's bytes in a number.
    fn fnv(b: &[u8]) -> u64 {
        b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3))
    }

    /// The static mesh writes the bytes it wrote before one writer took the glTF models too (#3819's, as it was
    /// merged): a template of float positions, one of every attribute a static mesh writes, and one of half-float
    /// positions with a mesh past 8 m (written in half floats, as before: a static mesh is never laid out again).
    #[test]
    fn a_static_mesh_writes_the_bytes_it_wrote_before() {
        let every = [
            ("_p0", 0x1805, 0),
            ("_n0", 0x0e02, 12),
            ("_t0", 0x0b02, 16),
            ("_u0", 0x1201, 20),
            ("_c0", 0x0b01, 24),
            ("_u1", 0x1205, 28),
        ];
        let made = [
            static_mesh(&template("Body"), &triangle(2.), "Body").unwrap(),
            static_mesh(&template_of("Body", &every, 32), &triangle(2.), "Body").unwrap(),
            static_mesh(&template_of("Body", &[("_p0", 0x1505, 0)], 8), &triangle(20.), "Body").unwrap(),
        ];
        let got: Vec<(usize, u64)> = made.iter().map(|m| (m.len(), fnv(m))).collect();
        assert_eq!(got, GOLDEN);
    }

    /// The glTF model's cube of side 1 standing on y 0: 24 vertices (4 a face, each face its normal and tangent).
    pub(crate) fn cube() -> Mesh {
        let mut m = Mesh::default();
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1., 0., 0.], [0., 0., -1.], [0., 1., 0.]),
            ([-1., 0., 0.], [0., 0., 1.], [0., 1., 0.]),
            ([0., 1., 0.], [1., 0., 0.], [0., 0., -1.]),
            ([0., -1., 0.], [1., 0., 0.], [0., 0., 1.]),
            ([0., 0., 1.], [1., 0., 0.], [0., 1., 0.]),
            ([0., 0., -1.], [-1., 0., 0.], [0., 1., 0.]),
        ];
        for (n, t, u) in faces {
            let base = m.positions.len() as u32;
            for (a, b) in [(-0.5f32, -0.5f32), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                m.positions.push([
                    0.5 * n[0] + a * t[0] + b * u[0],
                    0.5 + 0.5 * n[1] + a * t[1] + b * u[1],
                    0.5 * n[2] + a * t[2] + b * u[2],
                ]);
                m.normals.push(n);
                m.tangents.push([t[0], t[1], t[2], 1.0]);
                m.uvs.push([a + 0.5, 0.5 - b]);
            }
            m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        m
    }

    /// A made model's attribute `key` of its shape's vertices, read back as floats (positions in float or half).
    fn read_back(made: &[u8], key: &str) -> Vec<[f32; 3]> {
        let f = Fres::open(made).unwrap();
        let d = Data(made);
        let sh = d.table(f.fmdl as usize + 0x28, 0x60).unwrap();
        let v = d.table(sh + 0x10, 0x58).unwrap();
        let attrs = d.table(v + 8, 16).unwrap();
        let a = (attrs..attrs + 16 * d.0[v + 0x4c] as usize)
            .step_by(16)
            .find(|&a| f.str_at(u64_at(made, a).unwrap()) == Some(key.as_bytes()))
            .unwrap();
        let (fmt, offset) = (d.short(a + 8), d.short(a + 12));
        let stride = d.word(d.table(v + 0x38, 4).unwrap());
        let pool = d.word(d.table(0xb0, 16).unwrap() + 8) + d.word(v + 0x48);
        let half = |h: u16| half_to_f32(h);
        (0..d.word(v + 0x50))
            .map(|i| {
                let at = pool + stride * i + offset;
                std::array::from_fn(|c| match fmt {
                    0x1805 => d.float(at + 4 * c),
                    0x1505 => half(u16_at(made, at + 2 * c).unwrap()),
                    _ => panic!("{key}: format {fmt:#06x}"),
                })
            })
            .collect()
    }

    /// A glTF model just under 8 m keeps the shape's half-float positions; one just over is laid out again in 32-bit
    /// floats: both read back, the model valid and its positions the mesh's (a half float's 4 mm step under 8 m).
    #[test]
    fn a_model_just_under_8_m_keeps_its_half_floats_and_one_just_over_is_written_in_floats() {
        let halves = template_of("Body", &[("_p0", 0x1505, 0), ("_u0", 0x1201, 8)], 12);
        for (top, fmt) in [(7.9f32, 0x1505), (8.1, 0x1805)] {
            let mut m = cube();
            m.positions.iter_mut().for_each(|p| p[1] *= top);
            let made = model_mesh(&halves, &m, None).unwrap();
            crate::assets::bfres::info(&made).unwrap();
            let d = Data(&made);
            let f = Fres::open(&made).unwrap();
            let sh = d.table(f.fmdl as usize + 0x28, 0x60).unwrap();
            let v = d.table(sh + 0x10, 0x58).unwrap();
            let attrs = d.table(v + 8, 32).unwrap();
            assert_eq!((d.short(attrs + 8), d.short(attrs + 24)), (fmt, if fmt == 0x1805 { 0x1705 } else { 0x1201 }));
            let back = read_back(&made, "_p0");
            assert_eq!(back.len(), m.positions.len());
            let step = if fmt == 0x1805 { 0. } else { 1. / 128. };
            for (got, want) in back.iter().zip(&m.positions) {
                assert!((0..3).all(|c| (got[c] - want[c]).abs() <= step), "{top} m: {got:?} for {want:?}");
            }
            assert!(back.iter().any(|p| p[1] > top - 0.01), "{top} m: its top read back");
        }
    }

    /// #3893 review 8598: laid out again in floats, each attribute sits at its component's width and the stride at 4:
    /// a one-byte `_i0` before `_u0` puts the float pair at 16, not 13, and the positions still read back.
    #[test]
    fn a_model_laid_out_again_aligns_each_attribute() {
        let t = template_of("Body", &[("_p0", 0x1505, 0), ("_i0", 0x0201, 8), ("_u0", 0x1201, 9)], 13);
        let mut m = cube();
        m.positions.iter_mut().for_each(|p| p[1] *= 9.0);
        let made = model_mesh(&t, &m, None).unwrap();
        crate::assets::bfres::info(&made).unwrap();
        let d = Data(&made);
        let f = Fres::open(&made).unwrap();
        let sh = d.table(f.fmdl as usize + 0x28, 0x60).unwrap();
        let v = d.table(sh + 0x10, 0x58).unwrap();
        let attrs = d.table(v + 8, 48).unwrap();
        let at = |k: usize| (d.short(attrs + 16 * k + 8), d.short(attrs + 16 * k + 12));
        assert_eq!([at(0), at(1), at(2)], [(0x1805, 0), (0x0201, 12), (0x1705, 16)]);
        let strides = d.table(v + 0x38, 16).unwrap();
        assert_eq!(d.word(strides), 24, "the stride at 4");
        let back = read_back(&made, "_p0");
        assert!(back.iter().zip(&m.positions).all(|(g, w)| (0..3).all(|c| (g[c] - w[c]).abs() < 1e-4)));
    }

    /// A shape whose LOD is in several sub-meshes: the mesh is the only one, or the game draws none of it; the boxes the
    /// game reads for it are the mesh's, the sphere after them too.
    #[test]
    fn a_mesh_in_a_shape_of_several_sub_meshes_is_one_sub_mesh() {
        let mut t = template("Body");
        // (two sub-meshes of the triangle's indices, so three boxes; the sphere moved past them)
        w16(&mut t, 0x694, 2);
        w32(&mut t, 0x708, 6);
        w32(&mut t, 0x70c, 3);
        w32(&mut t, 0x440, 0x770);
        let boxes = |made: &[u8], n: usize| -> Vec<[f32; 6]> {
            (0..n).map(|i| std::array::from_fn(|c| Data(made).float(0x720 + 24 * i + 4 * c))).collect()
        };
        let cube = model_mesh(&t, &cube(), None).unwrap();
        crate::assets::bfres::info(&cube).unwrap();
        let d = Data(&cube);
        assert_eq!((d.short(0x694), d.word(0x68c)), (1, 36), "one sub-mesh, the cube's indices");
        assert_eq!([0x700, 0x704, 0x708, 0x70c].map(|at| d.word(at)), [0, 36, 0, 0]);
        assert_eq!(boxes(&cube, 3), [[0., 0.5, 0., 0.5, 0.5, 0.5]; 3]);
        assert_eq!([0x770, 0x774, 0x778].map(|at| d.float(at)), [0., 0.5, 0.]);
        let prop = static_mesh(&t, &triangle(2.), "Body").unwrap();
        assert_eq!((Data(&prop).short(0x694), Data(&prop).word(0x704)), (1, 3), "a static mesh's too");
    }

    /// A shape with a baked light's UV (the big rock Link lifts has one, `bake`) takes a static mesh too: the UV is the
    /// shape's most common one at every vertex, as a glTF model's is. An attribute no writer knows is still refused.
    #[test]
    fn a_static_mesh_in_a_shape_with_a_baked_light_uv_takes_the_shapes_own() {
        let of = |key: &str| {
            let mut t = template_of("Body", &[("_p0", 0x1805, 0), (key, 0x1201, 12)], 16);
            // (its three vertices' own: twice one value, once another)
            for (i, v) in [0x2222_1111, 0x4444_3333, 0x2222_1111].into_iter().enumerate() {
                w32(&mut t, 0x2000 + 16 * i + 12, v);
            }
            static_mesh(&t, &triangle(2.), "Body")
        };
        let made = of("bake").unwrap();
        crate::assets::bfres::info(&made).unwrap();
        let d = Data(&made);
        let at = d.word(0x788) + d.word(0x548);
        assert_eq!([0, 1, 2].map(|i| d.word(at + 16 * i + 12)), [0x2222_1111; 3]);
        assert_eq!([0, 1, 2].map(|i| d.float(at + 16 * i)), [0., 2., 0.], "the mesh's own positions");
        assert_eq!(of("other"), Err("unsupported template attribute"));
    }

    /// Every attribute the mesh does not give is the shape's own most common value; `_c0` the mesh's colour when it
    /// has one; the other shapes of the model draw nothing.
    #[test]
    fn a_model_takes_the_shapes_own_values_and_its_colour() {
        let t = template_of("Body", &[("_p0", 0x1805, 0), ("_c0", 0x0b01, 12), ("_u1", 0x1201, 16)], 20);
        // (the template's own three vertices: _c0 two of (10, 20, 30, 40), one white; _u1 all (1, 2))
        let mut t = t;
        for (i, c) in [[10u8, 20, 30, 40], [255; 4], [10, 20, 30, 40]].iter().enumerate() {
            t[0x2000 + 20 * i + 12..0x2000 + 20 * i + 16].copy_from_slice(c);
            t[0x2000 + 20 * i + 16..0x2000 + 20 * i + 20].copy_from_slice(&[1, 0, 2, 0]);
        }
        let read = |made: &[u8], off: usize, len: usize| -> Vec<Vec<u8>> {
            let d = Data(made);
            let f = Fres::open(made).unwrap();
            let sh = d.table(f.fmdl as usize + 0x28, 0x60).unwrap();
            let v = d.table(sh + 0x10, 0x58).unwrap();
            let pool = d.word(d.table(0xb0, 16).unwrap() + 8) + d.word(v + 0x48);
            (0..24).map(|i| made[pool + 20 * i + off..pool + 20 * i + off + len].to_vec()).collect()
        };
        let made = model_mesh(&t, &cube(), None).unwrap();
        assert!(read(&made, 12, 4).iter().all(|c| c == &[10, 20, 30, 40]), "the shape's most common colour");
        assert!(read(&made, 16, 4).iter().all(|c| c == &[1, 0, 2, 0]), "its second UV");
        let tinted = model_mesh(&t, &Mesh { color: Some([0.8, 0.4, 0.2, 1.0]), ..cube() }, None).unwrap();
        assert!(read(&tinted, 12, 4).iter().all(|c| c == &[204, 102, 51, 255]), "the mesh's colour");
    }

    /// A glTF model's shape is picked by a texture its material names, else the model's only one; a static mesh's by
    /// its name. A mesh with lists of differing lengths, or an index past its vertices, is refused.
    #[test]
    fn a_model_s_shape_and_a_bad_mesh() {
        let t = template("Body");
        assert_eq!(material_textures(&t).unwrap(), [Vec::<String>::new()], "its one material names no texture");
        assert!(model_mesh(&t, &cube(), Some("Tex_A")).unwrap_err().contains("naming Tex_A"));
        assert_eq!(read_back(&model_mesh(&t, &cube(), None).unwrap(), "_p0").len(), 24);
        assert_eq!(static_mesh(&t, &triangle(1.), "Other"), Err("shape not found"));
        let mut short = cube();
        short.normals.pop();
        assert!(model_mesh(&t, &short, None).is_err());
        let mut past = cube();
        past.indices[0] = 24;
        assert!(model_mesh(&t, &past, None).unwrap_err().contains("index"));
    }

    #[test]
    fn a_bone_index_in_the_integer_formats() {
        for (format, size) in
            [(0x0203, 1), (0x0903, 2), (0x0a03, 2), (0x0b03, 4), (0x1203, 4), (0x1403, 4), (0x0b04, 4)]
        {
            assert_eq!(size_of(format), Some(size), "{format:#06x}");
            let mut o = [0xaau8; 8];
            encode(&mut o, format, [0.0; 4]).unwrap();
            assert!(o[..size].iter().all(|&x| x == 0), "{format:#06x}: {o:?}");
            assert_eq!(o[size], 0xaa, "{format:#06x}: past its size");
        }
        let mut o = [0u8; 4];
        encode(&mut o, 0x0b03, [1.0, 2.0, 3.0, 4.0]).unwrap();
        assert_eq!(o, [1, 2, 3, 4]);
        assert!(encode(&mut o, 0x0b05, [0.0; 4]).is_err(), "8_8_8_8 float is no format of a model's");
        encode(&mut o, 0x0901, [1.0, 0.0, 0.0, 0.0]).unwrap();
        assert_eq!(&o[..2], &[0xff, 0x00], "a bone weight in 8_8 unorm");
    }

    #[test]
    fn the_most_common_value_of_an_attribute() {
        // (three vertices of 8 bytes, the attribute the 4 bytes at 4: two black, one white)
        let mut b = vec![0u8; 24];
        b[4..8].copy_from_slice(&[0, 0, 0, 255]);
        b[12..16].copy_from_slice(&[255; 4]);
        b[20..24].copy_from_slice(&[0, 0, 0, 255]);
        assert_eq!(most_common(&b, 4, 8, 3, 4), Some(vec![0, 0, 0, 255]));
        // (a tie: the lowest bytes)
        assert_eq!(most_common(&b, 4, 8, 2, 4), Some(vec![0, 0, 0, 255]));
        // (no vertex, a buffer ending before the last, a stride shorter than the value)
        assert_eq!(most_common(&b, 4, 8, 0, 4), None);
        assert_eq!(most_common(&b, 4, 8, 4, 4), None);
        assert_eq!(most_common(&b, 4, 2, 3, 4), None);
    }

    #[test]
    fn the_main_bone_of_a_weighted_shape() {
        // (three vertices of 4 bytes: bones (3, 0), (0, 1), (0, 2): the pair (0, x) varies, its main bone 0 does not)
        let b = [3, 0, 0xff, 0, 0, 1, 0x80, 0x7f, 0, 2, 0x80, 0x7f];
        assert_eq!(main_bone(&b, 0, 4, 3, 1), Some(0));
        assert_eq!(main_bone(&b, 0, 4, 1, 1), Some(3));
        assert_eq!(main_bone(&b, 0, 4, 4, 1), None);
    }

    /// A game model of the developer's own game (`LONGSHOT_DONOR_*`, a decompressed `.bfres`; never a file of this
    /// repository), with the cube put in a shape of each kind: read back, the shape's skin count kept, the cube's
    /// vertices. `LONGSHOT_DONOR_MODEL` one shape; `_WEARS` with the texture naming a shape of it; `_ONE_BONE` an
    /// item's (each vertex on one bone); `_WEIGHTED` the letter's (weighted); `_TINTED` a shape with a vertex colour.
    #[test]
    fn a_cube_in_models_of_the_developer_s_game() {
        let var = |k: &str| std::env::var(format!("LONGSHOT_DONOR_{k}")).ok();
        let donor = |k: &str| var(k).map(|p| std::fs::read(p).unwrap());
        let cube_in = |model: &[u8], wears: Option<&str>| {
            let made = model_mesh(model, &cube(), wears).unwrap();
            crate::assets::bfres::info(&made).unwrap();
            super::super::shapes(&made).unwrap()
        };
        if let Some(m) = donor("MODEL") {
            let wears = var("WEARS");
            let after = cube_in(&m, wears.as_deref());
            assert!(after.iter().any(|s| s.vertices == 24), "{after:?}");
        }
        for (k, kind) in [("ONE_BONE", 1), ("WEIGHTED", 2)] {
            let Some(m) = donor(k) else { continue };
            let (before, worn) = (super::super::shapes(&m).unwrap(), material_textures(&m).unwrap());
            let s = before.iter().find(|s| s.skin >= kind && !worn[s.material].is_empty()).unwrap();
            let after = cube_in(&m, Some(&worn[s.material][0]));
            assert!(after.iter().any(|a| a.skin == s.skin && a.vertices == 24), "{k}: {after:?}");
        }
        if let Some(m) = donor("TINTED") {
            let made = model_mesh(&m, &Mesh { color: Some([0.8, 0.4, 0.2, 1.0]), ..cube() }, None).unwrap();
            crate::assets::bfres::info(&made).unwrap();
        }
    }
}
