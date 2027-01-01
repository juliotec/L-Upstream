//! A mod's glTF 2.0 model (`.glb`, or `.gltf` with its `.bin` and images beside it) read into one static mesh the
//! world layer draws (`longshot/gfx`'s `model`, the spec's 10.1): every triangle of the default scene, each node's
//! transform applied, with its material's base colour and maps and its vertices' colours.
//!
//! The file is untrusted input: every offset, stride, count and index is checked before it is used, with checked
//! arithmetic, and every size is capped ([`Limits`]); nothing here panics on any input. What is read:
//!
//! - a binary `.glb` (its JSON chunk and its one BIN chunk) or a `.gltf` (JSON), whose buffers and images are the
//!   GLB's BIN chunk, a `data:` URI in base64, or a file beside it (the caller's `external` reads it, inside the mod's
//!   folder);
//! - the scene `scene` names (else the first; with none, every node that is no node's child), its nodes' `matrix` or
//!   translation, rotation and scale, down the hierarchy (a node met twice is refused: no cycle);
//! - each mesh's primitives drawn as triangles (`mode` 4; points, lines, strips and fans are left out), `POSITION`
//!   (floats), `NORMAL` (floats; a primitive without them gets each triangle's own), the base colour texture's
//!   `TEXCOORD_n` (floats, or normalised bytes or shorts), and `indices` (bytes, shorts or ints);
//! - each material's `pbrMetallicRoughness.baseColorFactor` and `baseColorTexture` (a PNG; a JPEG is refused, saying
//!   so; or one of the game's own textures, by its name: an image whose `uri` is `game:<name>`, the game's
//!   `Tex/<name>.bntx.zs` as the player's game has it, read by the caller's `game` ([`read_with_game`]): the model
//!   names it and ships none of its bytes), `alphaMode` and `alphaCutoff`.
//!
//! - when asked ([`Limits::maps`]), its vertices' colours (`COLOR_0`) and its other maps (`metallicRoughnessTexture`,
//!   `normalTexture`, `occlusionTexture`, `emissiveTexture`). All of these are optional: one that can't be read or
//!   doesn't fit is left out and named in [`Model::left_out`], never the model. Every part's geometry and base colour
//!   is read before the first map, so a map takes only what the limits have left.
//!
//! Not read: skins, animations and morph targets (the model is drawn in its rest pose), samplers (the renderer repeats
//! and filters linearly), cameras and lights. A file that requires an extension (`extensionsRequired`) or has a sparse
//! accessor is refused: what it means cannot be drawn without it.

use std::collections::HashMap;

use serde_json::Value;

use super::png;

/// The caps a model is read within.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of every buffer and image file together (the `.glb` itself, `.bin` files, images).
    pub file_bytes: usize,
    /// Triangles the model comes to.
    pub triangles: usize,
    /// Vertices it comes to.
    pub vertices: usize,
    /// Distinct textures (0: none read, the images a part names left alone: a mesh drawn in a game material).
    pub textures: usize,
    /// Whether the materials' other maps ([`Maps`]) and the vertices' colours are read.
    pub maps: bool,
    /// A texture's side, in pixels.
    pub side: u32,
    /// Nodes walked (each mesh placement one).
    pub nodes: usize,
    /// Its parts (primitives drawn).
    pub parts: usize,
    /// What it holds once read: [`Model::bytes`].
    pub bytes: usize,
    /// What it may hold with its maps, at most `bytes`: a map past it is left out, never the model.
    pub map_bytes: usize,
}

impl Default for Limits {
    /// The world layer's: the spec's 200,000 triangles and 64 MB a mod.
    fn default() -> Self {
        Self {
            file_bytes: 64 << 20,
            triangles: 200_000,
            vertices: 600_000,
            textures: 64,
            maps: true,
            side: 2048,
            nodes: 4096,
            parts: 1024,
            bytes: 64 << 20,
            map_bytes: 64 << 20,
        }
    }
}

/// One vertex: its position (metres), its normal (unit length), its texture coordinate, its colour and tangent.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct Vertex {
    /// Where, in the model's space with its nodes' transforms applied.
    pub position: [f32; 3],
    /// Its normal, unit length.
    pub normal: [f32; 3],
    /// Its base colour texture's coordinate (0, 0 its top left).
    pub uv: [f32; 2],
    /// Its colour (`COLOR_0`, linear, its alpha 1 when the file gives three), multiplying the part's base colour: a
    /// light baked into the mesh (Blender's colour attribute). White when there is none, or it is not read.
    pub color: [f32; 4],
    /// Its tangent (unit, along +u) and handedness (w, +1 or -1: the bitangent is normal x tangent x w), worked out
    /// from its triangles' texture coordinates: a normal map's frame. (1, 0, 0, 1) on a part with no normal map.
    pub tangent: [f32; 4],
}

impl Default for Vertex {
    fn default() -> Self {
        Self { position: [0.0; 3], normal: [0.0; 3], uv: [0.0; 2], color: [1.0; 4], tangent: [1.0, 0.0, 0.0, 1.0] }
    }
}

/// How a part's alpha is taken (glTF's `alphaMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlphaMode {
    /// Opaque: alpha is ignored.
    #[default]
    Opaque,
    /// Drawn where alpha is at least the cutoff, not drawn elsewhere.
    Mask,
    /// Blended over what is behind it.
    Blend,
}

/// A run of the model's triangles with one material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    /// Its first index in [`Model::indices`] (a multiple of 3).
    pub first: u32,
    /// Its indices (a multiple of 3).
    pub count: u32,
    /// Its base colour factor, linear RGBA 0 to 1.
    pub color: [f32; 4],
    /// Its base colour texture: an index into [`Model::textures`].
    pub texture: Option<u32>,
    /// How its alpha is taken.
    pub alpha: AlphaMode,
    /// [`AlphaMode::Mask`]'s cutoff.
    pub cutoff: f32,
    /// Its other maps: normal, metallic-roughness, emissive, occlusion.
    pub maps: Maps,
    /// Its material: an index into [`Model::materials`].
    pub material: Option<u32>,
}

/// A part's maps besides its base colour (glTF's material), each texture an index into [`Model::textures`] (read as
/// data, not colour: [`Model::linear`]), read with the base colour's texture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Maps {
    /// Its `normalTexture` (tangent space: x right along u, y up along v, z out) and its `scale`.
    pub normal: Option<u32>,
    /// The normal map's `scale` (1: as drawn).
    pub normal_scale: f32,
    /// Its `metallicRoughnessTexture` (green roughness, blue metallic) and the factors; `shiny` when the material says
    /// any of them: its light then has highlights and a reflection of the sky (a material that says none is lit as
    /// before, matte).
    pub metal_rough: Option<u32>,
    /// Its `metallicFactor` (0 to 1).
    pub metallic: f32,
    /// Its `roughnessFactor` (0 to 1).
    pub roughness: f32,
    /// Whether its material said any of the three.
    pub shiny: bool,
    /// Its `emissiveTexture` (sRGB colour) and `emissiveFactor`: its own light, whatever lights it.
    pub emissive: Option<u32>,
    /// Its `emissiveFactor`, times `KHR_materials_emissive_strength`'s strength.
    pub emissive_factor: [f32; 3],
    /// Its `occlusionTexture` (red: the light from everywhere that reaches it) and its `strength`.
    pub occlusion: Option<u32>,
    /// The occlusion map's `strength` (0: none, 1: all of it).
    pub occlusion_strength: f32,
}

impl Default for Maps {
    fn default() -> Self {
        Self {
            normal: None,
            normal_scale: 1.0,
            metal_rough: None,
            metallic: 1.0,
            roughness: 1.0,
            shiny: false,
            emissive: None,
            emissive_factor: [0.0; 3],
            occlusion: None,
            occlusion_strength: 1.0,
        }
    }
}

/// A model read whole: its vertices, its triangles by part, its textures.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    /// Its vertices.
    pub vertices: Vec<Vertex>,
    /// Its triangles, three indices into `vertices` each, counter-clockwise from the front.
    pub indices: Vec<u32>,
    /// Its parts, in the file's order.
    pub parts: Vec<Part>,
    /// Its textures, RGBA8: base colour and emissive ones in sRGB, the others data ([`Model::linear`]).
    pub textures: Vec<png::Image>,
    /// Each texture read as data (a normal, metallic-roughness or occlusion map), not as sRGB colour.
    pub linear: Vec<bool>,
    /// The least corner of its bounds (0 for a model with no triangle).
    pub min: [f32; 3],
    /// The greatest corner.
    pub max: [f32; 3],
    /// The names of the materials its parts use ("" for one without), each once ([`Part::material`] is a place in it).
    pub materials: Vec<String>,
    /// Primitives left out (not triangles).
    pub skipped: usize,
    /// The maps and vertex colours left out, each once with why (a JPEG, a side over the limit, a file missing, past
    /// the limits): the model is drawn without them.
    pub left_out: Vec<String>,
}

impl Model {
    /// Its triangles.
    #[must_use]
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    /// The bytes it holds: its vertices, indices, textures' pixels and materials' names.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let tex: usize = self.textures.iter().map(|t| t.rgba.len()).sum();
        let names: usize = self.materials.iter().map(|n| n.len() + size_of::<String>()).sum();
        self.vertices.len() * size_of::<Vertex>() + self.indices.len() * 4 + tex + names
    }
}

/// What reads a file a URI names: its path relative to the model's folder, and the bytes it may have at most.
pub type External<'f> = dyn FnMut(&str, usize) -> Result<Vec<u8>, String> + 'f;

/// What reads one of the game's own textures by its name (a `game:` image's): its level 0 as RGBA8 in sRGB, or why
/// there is none. The name is checked first ([`game_texture_name`]).
pub type GameTexture<'f> = dyn FnMut(&str) -> Result<png::Image, String> + 'f;

/// The prefix of an image URI naming one of the game's own textures.
pub const GAME_URI: &str = "game:";

/// A game texture's side once read, at most (pixels): a larger one is halved (each 2 x 2 pixels averaged) until it
/// fits. The game's are made for its own close views (1024 and 2048 a side); a world layer model's wall needs no more,
/// and a quarter of the bytes leaves a mod room for a whole village in its 64 MB.
pub const GAME_SIDE: u32 = 512;
/// A game texture read as a map's data (a normal, roughness or occlusion map: [`Maps`]), at most this side: half the
/// colour's, so a material that names every map beside its colour holds twice its colour's bytes, not four times.
pub const GAME_MAP_SIDE: u32 = 256;

/// `im` halved until neither side is over `side` (each new pixel the average of the 2 x 2 it covers, an odd last row
/// or column its own).
#[must_use]
pub fn fit(mut im: png::Image, side: u32) -> png::Image {
    while (im.width > side || im.height > side) && (im.width > 1 || im.height > 1) {
        let (w, h) = (im.width as usize, im.height as usize);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut out = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                        sum += u32::from(im.rgba[(sy * w + sx) * 4 + c]);
                    }
                    out[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        im = png::Image { width: nw as u32, height: nh as u32, rgba: out };
    }
    im
}

/// A `game:` image's texture name, checked: letters, digits and `_` only (a file name of the game's `Tex/` folder,
/// without its `.bntx.zs`), 1 to 128 of them.
#[must_use]
pub fn game_texture_name(uri: &str) -> Option<&str> {
    let name = uri.strip_prefix(GAME_URI)?;
    (!name.is_empty() && name.len() <= 128 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then_some(name)
}

/// Why a model cannot be read: what is wrong, in words for the mod's author.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct GltfError(pub String);

fn err<T>(why: impl Into<String>) -> Result<T, GltfError> {
    Err(GltfError(why.into()))
}

/// The model of a `.glb` or `.gltf` file's bytes. `external` reads a file a URI names (relative to the model's own
/// folder, as written in the file, percent-escapes decoded), at most the bytes it is given; it is the caller's to keep
/// it inside the mod's folder.
///
/// # Errors
/// What is wrong with the file, or a cap it is over.
pub fn read(data: &[u8], external: &mut External<'_>, limits: &Limits) -> Result<Model, GltfError> {
    read_with_game(data, external, None, limits)
}

/// [`read`], with the game's own textures: a `game:<name>` image is read by `game` (none: such an image is refused,
/// saying it is read in the game only).
///
/// # Errors
/// What is wrong with the file, or a cap it is over.
pub fn read_with_game(
    data: &[u8],
    external: &mut External<'_>,
    mut game: Option<&mut GameTexture<'_>>,
    limits: &Limits,
) -> Result<Model, GltfError> {
    if data.len() > limits.file_bytes {
        return err(format!("{} bytes: a model is at most {} with its files", data.len(), limits.file_bytes));
    }
    let (json, bin) = if data.starts_with(b"glTF") { glb(data)? } else { (data, None) };
    let doc: Value = serde_json::from_slice(json).map_err(|e| GltfError(format!("not glTF: its JSON: {e}")))?;
    let mut r = Reader {
        doc: &doc,
        limits,
        files: data.len(),
        buffers: Vec::new(),
        images: HashMap::new(),
        looks: Vec::new(),
        mapping: false,
        refused: 0,
        refused_bytes: 0,
    };
    r.check_asset()?;
    r.load_buffers(bin, external)?;
    r.model(external, &mut game)
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// A GLB's JSON chunk and its BIN chunk (`mod anim` reads a glTF's animations with it too).
///
/// # Errors
/// A header or chunk that is not a GLB's.
pub fn glb(data: &[u8]) -> Result<(&[u8], Option<&[u8]>), GltfError> {
    const JSON: u32 = 0x4E4F_534A;
    const BIN: u32 = 0x004E_4942;
    let (Some(version), Some(length)) = (le32(data, 4), le32(data, 8)) else {
        return err("a GLB shorter than its header");
    };
    if version != 2 {
        return err(format!("a GLB of version {version}: only glTF 2.0 is read"));
    }
    let length = usize::try_from(length).unwrap_or(usize::MAX);
    let Some(data) = data.get(..length) else { return err("a GLB shorter than its header says") };
    let mut at = 12usize;
    let (mut json, mut bin) = (None, None);
    while at < data.len() {
        let (Some(len), Some(ty)) = (le32(data, at), le32(data, at + 4)) else {
            return err("a GLB chunk's header runs past the file");
        };
        let start = at + 8;
        let Some(body) = usize::try_from(len).ok().and_then(|l| data.get(start..start.checked_add(l)?)) else {
            return err("a GLB chunk runs past the file");
        };
        match ty {
            JSON if json.is_none() && at == 12 => json = Some(body),
            BIN if bin.is_none() && json.is_some() => bin = Some(body),
            JSON | BIN => return err("a GLB's chunks are its JSON first, then at most one BIN"),
            _ => {} // (an unknown chunk: skipped, as the format says)
        }
        // (chunks are 4-byte aligned)
        at = start + body.len().next_multiple_of(4);
    }
    match json {
        Some(j) => Ok((j, bin)),
        None => err("a GLB with no JSON chunk"),
    }
}

/// `data:<mime>;base64,<data>`'s bytes, at most about `cap`.
///
/// # Errors
/// A URI that is not base64 data, or over `cap`.
pub fn data_uri(uri: &str, cap: usize) -> Result<Vec<u8>, GltfError> {
    let Some((head, body)) = uri.split_once(',') else { return err("a data: URI without its data") };
    if !head.ends_with(";base64") {
        return err("a data: URI that is not base64");
    }
    if body.len() / 4 * 3 > cap {
        return err(format!("a data: URI over the {cap} bytes the model has left"));
    }
    base64(body).ok_or_else(|| GltfError("a data: URI that is not base64".into()))
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().take_while(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6 | u32::from(v)) & 0xFF_FFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits & 0xFF) as u8);
        }
    }
    Some(out)
}

/// A relative URI with its percent-escapes decoded.
///
/// # Errors
/// A bad `%`-escape, or bytes that are not UTF-8.
pub fn unescape(uri: &str) -> Result<String, GltfError> {
    let b = uri.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if c == b'%' {
            let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
            let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) else {
                return err("a URI with a bad %-escape");
            };
            out.push(v);
            i += 3;
        } else {
            out.push(c);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| GltfError("a URI that is not UTF-8".into()))
}

/// An index field of an object: a whole number, not negative.
fn index(v: &Value, key: &str) -> Result<Option<usize>, GltfError> {
    match v.get(key) {
        None => Ok(None),
        Some(x) => match x.as_u64().and_then(|n| usize::try_from(n).ok()) {
            Some(n) => Ok(Some(n)),
            None => err(format!("{key} is not an index")),
        },
    }
}

fn floats<const N: usize>(v: &Value, key: &str) -> Result<Option<[f32; N]>, GltfError> {
    let Some(x) = v.get(key) else { return Ok(None) };
    let bad = || GltfError(format!("{key} is not {N} numbers"));
    let a = x.as_array().filter(|a| a.len() == N).ok_or_else(bad)?;
    let mut out = [0f32; N];
    for (o, e) in out.iter_mut().zip(a) {
        let f = e.as_f64().ok_or_else(bad)? as f32;
        if !f.is_finite() {
            return Err(bad());
        }
        *o = f;
    }
    Ok(Some(out))
}

/// A column-major 4x4.
type Mat4 = [f32; 16];
const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut o = [0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

/// A node's own transform: its `matrix`, or its translation, rotation (a unit quaternion) and scale.
fn local(node: &Value) -> Result<Mat4, GltfError> {
    if let Some(m) = floats::<16>(node, "matrix")? {
        return Ok(m);
    }
    let t = floats::<3>(node, "translation")?.unwrap_or([0.0; 3]);
    let [x, y, z, w] = floats::<4>(node, "rotation")?.unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let s = floats::<3>(node, "scale")?.unwrap_or([1.0; 3]);
    let n = (x * x + y * y + z * z + w * w).sqrt();
    let (x, y, z, w) = if n > 1e-6 { (x / n, y / n, z / n, w / n) } else { (0.0, 0.0, 0.0, 1.0) };
    let r = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
    ];
    Ok([
        r[0] * s[0],
        r[1] * s[0],
        r[2] * s[0],
        0.0,
        r[3] * s[1],
        r[4] * s[1],
        r[5] * s[1],
        0.0,
        r[6] * s[2],
        r[7] * s[2],
        r[8] * s[2],
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ])
}

fn det3(m: &Mat4) -> f32 {
    m[0] * (m[5] * m[10] - m[9] * m[6]) - m[4] * (m[1] * m[10] - m[9] * m[2]) + m[8] * (m[1] * m[6] - m[5] * m[2])
}

/// The normals' matrix: the inverse transpose of the upper 3x3 (column-major 3x3), up to a scale.
fn normal_matrix(m: &Mat4) -> [f32; 9] {
    // (the cofactor matrix is the inverse transpose times the determinant: its scale is taken out by normalising)
    let a = |c: usize, r: usize| m[c * 4 + r];
    let cof = |c0: usize, c1: usize, r0: usize, r1: usize| a(c0, r0) * a(c1, r1) - a(c1, r0) * a(c0, r1);
    let s = if det3(m) < 0.0 { -1.0 } else { 1.0 };
    [
        s * cof(1, 2, 1, 2),
        -s * cof(1, 2, 0, 2),
        s * cof(1, 2, 0, 1),
        -s * cof(0, 2, 1, 2),
        s * cof(0, 2, 0, 2),
        -s * cof(0, 2, 0, 1),
        s * cof(0, 1, 1, 2),
        -s * cof(0, 1, 0, 2),
        s * cof(0, 1, 0, 1),
    ]
}

fn normalize(v: [f32; 3]) -> Option<[f32; 3]> {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (n > 1e-12 && n.is_finite()).then(|| [v[0] / n, v[1] / n, v[2] / n])
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

struct Reader<'a> {
    doc: &'a Value,
    limits: &'a Limits,
    /// Bytes of files read so far.
    files: usize,
    buffers: Vec<Vec<u8>>,
    /// Images decoded, by their index in `images` and how they are read ([`Use`]): their index in the model's
    /// textures, or why one that is a map's was not (said once, not read again). (One image a base colour and an
    /// occlusion map is two textures: sRGB colour, and data.)
    images: HashMap<(usize, Use), Result<u32, String>>,
    /// Each part's look, by the part: what its maps are read by once every part is there.
    looks: Vec<Look>,
    /// Whether the maps are being read (every part's geometry and base colour is).
    mapping: bool,
    /// Images read and then refused, and their files' bytes: given back to the model, yet read, so they have a cap of
    /// their own (a file naming one large bad picture in thousands of images would be read thousands of times).
    refused: usize,
    refused_bytes: usize,
}

/// What a texture of a model is read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Use {
    /// sRGB colour (a base colour, an emissive map).
    Colour,
    /// Data (a normal, occlusion or metallic-roughness map).
    Data,
    /// A game texture as a metallic-roughness map: the game's roughness alone (`_Rgh`, one channel: grey once read), its
    /// blue made 1, so the part's metal is its `metallicFactor`.
    GameRoughness,
}

/// What a part's maps are read by.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    /// Its material.
    material: Option<usize>,
    /// The `TEXCOORD_n` its vertices' coordinates are.
    uv_set: usize,
    /// Whether it has them.
    uvs: bool,
}

/// An accessor's component type.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Comp {
    I8,
    U8,
    I16,
    U16,
    U32,
    F32,
}

impl Comp {
    fn of(code: u64) -> Option<Self> {
        Some(match code {
            5120 => Comp::I8,
            5121 => Comp::U8,
            5122 => Comp::I16,
            5123 => Comp::U16,
            5125 => Comp::U32,
            5126 => Comp::F32,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Comp::I8 | Comp::U8 => 1,
            Comp::I16 | Comp::U16 => 2,
            Comp::U32 | Comp::F32 => 4,
        }
    }
}

/// An accessor's elements, located and checked.
struct Elements<'b> {
    bytes: &'b [u8],
    comp: Comp,
    normalized: bool,
    count: usize,
    stride: usize,
}

impl Elements<'_> {
    /// Component `k` of element `i` as a float (normalised integers to 0..1 or -1..1, others as they are).
    fn get(&self, i: usize, k: usize) -> f32 {
        // (located by `accessor`: every element's every component is inside `bytes`; a miss reads 0, never panics)
        let at = i * self.stride + k * self.comp.size();
        let b = |n: usize| self.bytes.get(at + n).copied().unwrap_or(0);
        match self.comp {
            Comp::F32 => f32::from_le_bytes([b(0), b(1), b(2), b(3)]),
            Comp::U32 => u32::from_le_bytes([b(0), b(1), b(2), b(3)]) as f32,
            Comp::U16 => {
                let v = f32::from(u16::from_le_bytes([b(0), b(1)]));
                if self.normalized { v / 65535.0 } else { v }
            }
            Comp::I16 => {
                let v = f32::from(i16::from_le_bytes([b(0), b(1)]));
                if self.normalized { (v / 32767.0).max(-1.0) } else { v }
            }
            Comp::U8 => {
                let v = f32::from(b(0));
                if self.normalized { v / 255.0 } else { v }
            }
            Comp::I8 => {
                let v = f32::from(b(0) as i8);
                if self.normalized { (v / 127.0).max(-1.0) } else { v }
            }
        }
    }

    /// Element `i` as an index (an integer accessor's).
    fn index(&self, i: usize) -> u32 {
        let at = i * self.stride;
        let b = |n: usize| self.bytes.get(at + n).copied().unwrap_or(0);
        match self.comp {
            Comp::U8 => u32::from(b(0)),
            Comp::U16 => u32::from(u16::from_le_bytes([b(0), b(1)])),
            _ => u32::from_le_bytes([b(0), b(1), b(2), b(3)]),
        }
    }
}

impl<'a> Reader<'a> {
    fn list(&self, key: &str) -> &'a [Value] {
        self.doc.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    fn item(&self, key: &str, i: usize) -> Result<&'a Value, GltfError> {
        self.list(key).get(i).ok_or_else(|| GltfError(format!("{key}[{i}]: there is none")))
    }

    fn check_asset(&self) -> Result<(), GltfError> {
        let version = self.doc.get("asset").and_then(|a| a.get("version")).and_then(Value::as_str);
        match version {
            Some(v) if v.starts_with("2.") => {}
            Some(v) => return err(format!("glTF {}: only glTF 2.0 is read", v.chars().take(16).collect::<String>())),
            None => return err("not glTF: no asset.version"),
        }
        if let Some(req) = self.doc.get("extensionsRequired").and_then(Value::as_array)
            && !req.is_empty()
        {
            let names: Vec<String> =
                req.iter().take(8).map(|e| e.as_str().unwrap_or("?").chars().take(64).collect()).collect();
            return err(format!("it requires extensions this reader does not have ({})", names.join(", ")));
        }
        Ok(())
    }

    /// A file a URI names, counted against the caps.
    fn file(&mut self, uri: &str, external: &mut External<'_>) -> Result<Vec<u8>, GltfError> {
        let left = self.limits.file_bytes.saturating_sub(self.files);
        let bytes = if uri.starts_with("data:") {
            data_uri(uri, left)?
        } else {
            let rel = unescape(uri)?;
            external(&rel, left)
                .map_err(|why| GltfError(format!("{}: {why}", rel.chars().take(200).collect::<String>())))?
        };
        if bytes.len() > left {
            return err(format!("its files come to more than the {} bytes a model may have", self.limits.file_bytes));
        }
        self.files += bytes.len();
        Ok(bytes)
    }

    fn load_buffers(&mut self, bin: Option<&[u8]>, external: &mut External<'_>) -> Result<(), GltfError> {
        for (i, b) in self.list("buffers").iter().enumerate() {
            let Some(len) = index(b, "byteLength")? else { return err(format!("buffers[{i}] has no byteLength")) };
            let bytes = match b.get("uri") {
                None => match bin {
                    Some(bin) if i == 0 => bin.to_vec(),
                    _ => return err(format!("buffers[{i}] has no uri and is not the GLB's BIN chunk")),
                },
                Some(u) => {
                    let u = u.as_str().ok_or_else(|| GltfError(format!("buffers[{i}].uri is not a string")))?;
                    self.file(u, external)?
                }
            };
            if bytes.len() < len {
                return err(format!("buffers[{i}]: {} bytes, fewer than its byteLength {len}", bytes.len()));
            }
            self.buffers.push(bytes);
        }
        Ok(())
    }

    /// A buffer view's bytes and its stride (0: none given).
    fn view(&self, i: usize) -> Result<(&[u8], usize), GltfError> {
        let v = self.item("bufferViews", i)?;
        let Some(b) = index(v, "buffer")? else { return err(format!("bufferViews[{i}] has no buffer")) };
        let buf = self.buffers.get(b).ok_or_else(|| GltfError(format!("bufferViews[{i}]: no buffers[{b}]")))?;
        let off = index(v, "byteOffset")?.unwrap_or(0);
        let Some(len) = index(v, "byteLength")? else { return err(format!("bufferViews[{i}] has no byteLength")) };
        let bytes = off
            .checked_add(len)
            .and_then(|end| buf.get(off..end))
            .ok_or_else(|| GltfError(format!("bufferViews[{i}] runs past its buffer")))?;
        let stride = index(v, "byteStride")?.unwrap_or(0);
        if stride != 0 && !(4..=252).contains(&stride) {
            return err(format!("bufferViews[{i}]: a byteStride of {stride}"));
        }
        Ok((bytes, stride))
    }

    /// Accessor `i`, its type one of `comps` components (1 to 4), its component type one of `types`.
    fn accessor(&self, i: usize, comps: usize, types: &[Comp]) -> Result<Elements<'_>, GltfError> {
        let a = self.item("accessors", i)?;
        let what = |s: &str| GltfError(format!("accessors[{i}]: {s}"));
        if a.get("sparse").is_some() {
            return Err(what("a sparse accessor (not read)"));
        }
        let comp = a
            .get("componentType")
            .and_then(Value::as_u64)
            .and_then(Comp::of)
            .ok_or_else(|| what("no componentType"))?;
        if !types.contains(&comp) {
            return Err(what("a component type this attribute cannot have"));
        }
        let ty = a.get("type").and_then(Value::as_str).unwrap_or("");
        let n = match ty {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => 0,
        };
        if n != comps {
            return Err(what(&format!("of type {:.8}, not the {comps} components wanted", ty)));
        }
        let count = index(a, "count")?.ok_or_else(|| what("no count"))?;
        let normalized = a.get("normalized").and_then(Value::as_bool).unwrap_or(false);
        let elem = comp.size() * comps;
        let Some(view) = index(a, "bufferView")? else {
            return Err(what("no bufferView (an accessor of zeros: not read)"));
        };
        let (bytes, stride) = self.view(view)?;
        let stride = if stride == 0 { elem } else { stride };
        if stride < elem {
            return Err(what("a stride shorter than its element"));
        }
        let off = index(a, "byteOffset")?.unwrap_or(0);
        if !off.is_multiple_of(comp.size()) {
            return Err(what("a byteOffset not aligned to its component"));
        }
        // (the last element's end: off + stride * (count - 1) + elem, inside the view)
        let end = match count.checked_sub(1) {
            None => off,
            Some(last) => stride
                .checked_mul(last)
                .and_then(|s| s.checked_add(off))
                .and_then(|s| s.checked_add(elem))
                .ok_or_else(|| what("too large"))?,
        };
        let bytes = bytes.get(off..end).ok_or_else(|| what("runs past its buffer view"))?;
        Ok(Elements { bytes, comp, normalized, count, stride })
    }

    /// The model's texture of a glTF texture index: its image decoded once.
    fn texture(
        &mut self,
        t: usize,
        external: &mut External<'_>,
        game: &mut Option<&mut GameTexture<'_>>,
        model: &mut Model,
        used: Use,
    ) -> Result<Option<u32>, GltfError> {
        // (none read at all: a mesh's glTF, its textures the game model's, whatever images it names)
        if self.limits.textures == 0 {
            return Ok(None);
        }
        let tex = self.item("textures", t)?;
        let Some(src) = index(tex, "source")? else { return Ok(None) };
        if let Some(known) = self.images.get(&(src, used)) {
            return known.clone().map(Some).map_err(GltfError);
        }
        let read = self.image(src, external, game, model, used).map_err(|e| e.0);
        self.images.insert((src, used), read.clone());
        read.map(Some).map_err(GltfError)
    }

    /// Image `src` decoded as the model's next texture, read as `used`. Refused, nothing of it is kept or counted.
    fn image(
        &mut self,
        src: usize,
        external: &mut External<'_>,
        game: &mut Option<&mut GameTexture<'_>>,
        model: &mut Model,
        used: Use,
    ) -> Result<u32, GltfError> {
        if model.textures.len() >= self.limits.textures {
            return err(format!("more than {} textures", self.limits.textures));
        }
        if self.refused >= self.limits.textures || self.refused_bytes >= self.limits.file_bytes {
            return err("not read: too many of the model's maps were read and could not be used");
        }
        let img = self.item("images", src)?;
        if let Some(uri) = img.get("uri").and_then(Value::as_str).filter(|u| u.starts_with(GAME_URI)) {
            let shown: String = uri.chars().take(140).collect();
            let Some(name) = game_texture_name(uri) else {
                return err(format!(
                    "images[{src}]: {shown:?} is not a texture of the game's (game:<name>, letters, digits and _)"
                ));
            };
            let Some(read) = game.as_mut() else {
                return err(format!("images[{src}]: {shown}: the game's textures are read in the game only"));
            };
            let im = match read(name) {
                Ok(im) if im.width == 0 || im.height == 0 => err("its pixels are not its size"),
                Ok(im) if im.rgba.len() != im.width as usize * im.height as usize * 4 => {
                    err("its pixels are not its size")
                }
                Ok(im) => Ok(im),
                Err(why) => Err(GltfError(why)),
            };
            let kept = im.map_err(|why| GltfError(format!("images[{src}]: {shown}: {}", why.0))).and_then(|im| {
                let side = if used == Use::Colour { GAME_SIDE } else { GAME_MAP_SIDE };
                let mut im = fit(im, side.min(self.limits.side));
                if used == Use::GameRoughness {
                    for px in im.rgba.as_chunks_mut::<4>().0 {
                        px[2] = 255;
                    }
                }
                self.keep(im, model, used)
            });
            self.refused += usize::from(kept.is_err());
            return kept;
        }
        let files = self.files;
        let bytes = match (img.get("uri").and_then(Value::as_str), index(img, "bufferView")?) {
            (Some(u), _) => self.file(u, external)?,
            (None, Some(v)) => self.view(v)?.0.to_vec(),
            (None, None) => return err(format!("images[{src}] has neither a uri nor a bufferView")),
        };
        let jpeg =
            bytes.starts_with(&[0xFF, 0xD8, 0xFF]) || img.get("mimeType").and_then(Value::as_str) == Some("image/jpeg");
        let decoded = if jpeg {
            err(format!("images[{src}] is a JPEG: save the model's textures as PNG"))
        } else {
            png::decode_rgba(&bytes, self.limits.side).map_err(|e| GltfError(format!("images[{src}]: {e}")))
        };
        let kept = decoded.and_then(|im| self.keep(im, model, used));
        if kept.is_err() {
            // (its file is no part of the model: the limit it took is another map's)
            self.refused += 1;
            self.refused_bytes = self.refused_bytes.saturating_add(bytes.len());
            self.files = files;
        }
        kept
    }

    /// An image decoded kept as the model's next texture, or refused when it is past the model's bytes.
    fn keep(&mut self, decoded: png::Image, model: &mut Model, used: Use) -> Result<u32, GltfError> {
        let bytes = model.bytes() + decoded.rgba.len();
        if bytes > self.limits.bytes {
            return err(format!("more than {} bytes once read", self.limits.bytes));
        }
        if self.mapping && bytes > self.limits.map_bytes {
            let left = self.limits.map_bytes;
            return err(format!("the mod's other models leave {left} bytes, and the model would hold {bytes} with it"));
        }
        let k = u32::try_from(model.textures.len()).unwrap_or(u32::MAX);
        model.textures.push(decoded);
        model.linear.push(used != Use::Colour);
        Ok(k)
    }

    /// Every part's maps, once all its parts' geometry and base colours are read: each while the limits have room for
    /// it, else left out and said.
    fn maps(&mut self, external: &mut External<'_>, game: &mut Option<&mut GameTexture<'_>>, model: &mut Model) {
        // (primitives of one material share its maps: read by the first)
        self.mapping = true;
        let mut read: Vec<(Look, Maps)> = Vec::new();
        for (p, look) in std::mem::take(&mut self.looks).into_iter().enumerate() {
            let maps = match read.iter().find(|(l, _)| *l == look) {
                Some((_, m)) => *m,
                None => {
                    let m = self.maps_of(look, external, game, model);
                    read.push((look, m));
                    m
                }
            };
            if let Some(part) = model.parts.get_mut(p) {
                part.maps = maps;
            }
        }
        tangents(model);
    }

    /// The maps of a part's material (`None`: glTF's default material, which has none).
    fn maps_of(
        &mut self,
        look: Look,
        external: &mut External<'_>,
        game: &mut Option<&mut GameTexture<'_>>,
        model: &mut Model,
    ) -> Maps {
        let mut maps = Maps::default();
        let Some(mat) = look.material.and_then(|m| self.item("materials", m).ok()) else { return maps };
        let number = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).filter(|f| f.is_finite());
        if let Some(pbr) = mat.get("pbrMetallicRoughness") {
            // (any metallic-roughness said: the part shines)
            let metallic = number(pbr, "metallicFactor");
            if let Some(f) = metallic {
                (maps.metallic, maps.shiny) = (f.clamp(0.0, 1.0) as f32, true);
            }
            if let Some(f) = number(pbr, "roughnessFactor") {
                (maps.roughness, maps.shiny) = (f.clamp(0.0, 1.0) as f32, true);
            }
            if let Some(t) = pbr.get("metallicRoughnessTexture") {
                let used = if self.is_game(t) { Use::GameRoughness } else { Use::Data };
                maps.metal_rough = self.map(t, "metallicRoughnessTexture", look, external, game, model, used);
                maps.shiny |= maps.metal_rough.is_some();
                // (a game texture gives no metal: glTF's default factor, 1, is not meant)
                if maps.metal_rough.is_some() && used == Use::GameRoughness && metallic.is_none() {
                    maps.metallic = 0.0;
                }
            }
        }
        if let Some(t) = mat.get("normalTexture") {
            maps.normal = self.map(t, "normalTexture", look, external, game, model, Use::Data);
            if let Some(s) = number(t, "scale") {
                maps.normal_scale = s.clamp(-8.0, 8.0) as f32;
            }
        }
        if let Some(t) = mat.get("occlusionTexture") {
            maps.occlusion = self.map(t, "occlusionTexture", look, external, game, model, Use::Data);
            if let Some(s) = number(t, "strength") {
                maps.occlusion_strength = s.clamp(0.0, 1.0) as f32;
            }
        }
        match floats::<3>(mat, "emissiveFactor") {
            Ok(c) => maps.emissive_factor = c.unwrap_or_default().map(|v| v.max(0.0)),
            Err(why) => leave_out(model, why.0),
        }
        // (KHR_materials_emissive_strength: a glow over 1)
        let strength = mat
            .get("extensions")
            .and_then(|e| e.get("KHR_materials_emissive_strength"))
            .and_then(|e| number(e, "emissiveStrength"))
            .filter(|s| *s >= 0.0);
        if let Some(s) = strength {
            maps.emissive_factor = maps.emissive_factor.map(|v| (v * s as f32).min(64.0));
        }
        if let Some(t) = mat.get("emissiveTexture") {
            maps.emissive = self.map(t, "emissiveTexture", look, external, game, model, Use::Colour);
            // (its glow is the factor times the map: a map named but left out glows nowhere, not the factor everywhere)
            if maps.emissive.is_none() {
                maps.emissive_factor = [0.0; 3];
            }
        }
        maps
    }

    /// A material's map (`{index, texCoord?}`): its texture, read as `used`, or left out and said.
    #[allow(clippy::too_many_arguments)]
    fn map(
        &mut self,
        t: &Value,
        what: &str,
        look: Look,
        external: &mut External<'_>,
        game: &mut Option<&mut GameTexture<'_>>,
        model: &mut Model,
        used: Use,
    ) -> Option<u32> {
        let set = look.uv_set;
        let read = match (index(t, "index"), index(t, "texCoord").map(|c| c.unwrap_or(0))) {
            (Err(e), _) | (_, Err(e)) => Err(e),
            (Ok(None), _) => err("no index"),
            (_, Ok(c)) if c != set => err(format!("it uses TEXCOORD_{c}, and its part's textures TEXCOORD_{set}")),
            (Ok(Some(_)), _) if !look.uvs => err(format!("no TEXCOORD_{set} it can be read by")),
            (Ok(Some(i)), _) => match self.texture(i, external, game, model, used) {
                // (no PNG in it, an extension's picture alone: said, as every map left out is)
                Ok(None) if self.limits.textures > 0 => err(format!("textures[{i}] has no source")),
                read => read,
            },
        };
        read.unwrap_or_else(|why| {
            leave_out(model, format!("{what}: {}", why.0));
            None
        })
    }

    /// Whether a material's map (`{index}`) is one of the game's own textures (a `game:` image).
    fn is_game(&self, t: &Value) -> bool {
        index(t, "index")
            .ok()
            .flatten()
            .and_then(|ti| self.item("textures", ti).ok())
            .and_then(|x| index(x, "source").ok().flatten())
            .and_then(|s| self.item("images", s).ok())
            .and_then(|img| img.get("uri").and_then(Value::as_str))
            .is_some_and(|u| u.starts_with(GAME_URI))
    }

    /// The roots of the scene drawn.
    fn roots(&self) -> Result<Vec<usize>, GltfError> {
        let scenes = self.list("scenes");
        if scenes.is_empty() {
            // (no scene: every node that is no node's child)
            let mut child = vec![false; self.list("nodes").len()];
            for n in self.list("nodes") {
                for c in n.get("children").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
                    if let Some(c) = c.as_u64().and_then(|c| usize::try_from(c).ok()).and_then(|c| child.get_mut(c)) {
                        *c = true;
                    }
                }
            }
            return Ok(child.iter().enumerate().filter(|(_, c)| !**c).map(|(i, _)| i).collect());
        }
        let s = index(self.doc, "scene")?.unwrap_or(0);
        let scene = scenes.get(s).ok_or_else(|| GltfError(format!("scene {s}: there is none")))?;
        let mut out = Vec::new();
        for n in scene.get("nodes").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
            out.push(
                n.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| GltfError("a scene's node is not an index".into()))?,
            );
        }
        Ok(out)
    }

    fn model(
        &mut self,
        external: &mut External<'_>,
        game: &mut Option<&mut GameTexture<'_>>,
    ) -> Result<Model, GltfError> {
        let mut model = Model::default();
        let nodes = self.list("nodes");
        let mut seen = vec![false; nodes.len()];
        let mut stack: Vec<(usize, Mat4)> = self.roots()?.into_iter().rev().map(|n| (n, IDENTITY)).collect();
        let mut walked = 0usize;
        while let Some((n, parent)) = stack.pop() {
            let node = nodes.get(n).ok_or_else(|| GltfError(format!("nodes[{n}]: there is none")))?;
            match seen.get_mut(n) {
                Some(s) if !*s => *s = true,
                _ => return err(format!("nodes[{n}] is met twice (a node has one parent, and no cycle)")),
            }
            walked += 1;
            if walked > self.limits.nodes {
                return err(format!("more than {} nodes", self.limits.nodes));
            }
            let m = mul(&parent, &local(node)?);
            if let Some(mesh) = index(node, "mesh")? {
                self.mesh(mesh, &m, external, game, &mut model)?;
            }
            let children = node.get("children").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            for c in children.iter().rev() {
                let c = c
                    .as_u64()
                    .and_then(|c| usize::try_from(c).ok())
                    .ok_or_else(|| GltfError(format!("nodes[{n}]: a child that is not an index")))?;
                stack.push((c, m));
            }
        }
        let materials = self.doc.get("materials").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let name = |m: &Value| m.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
        // (the names of the materials the parts use, each once: a part's `material` is its place in this list, so a file
        // of many materials costs no more than its parts)
        let mut used: Vec<u32> = Vec::new();
        for part in &mut model.parts {
            let Some(file) = part.material else { continue };
            let place = used.iter().position(|u| *u == file).unwrap_or_else(|| {
                used.push(file);
                used.len() - 1
            });
            part.material = u32::try_from(place).ok();
        }
        model.materials = used.iter().map(|&u| materials.get(u as usize).map(name).unwrap_or_default()).collect();
        // (the names count with the rest: a model of small meshes and long names stays within its bytes)
        if model.bytes() > self.limits.bytes {
            return err(format!("more than {} bytes once read", self.limits.bytes));
        }
        // (last: they take what is left)
        if self.limits.maps {
            self.maps(external, game, &mut model);
        }
        if !model.vertices.is_empty() {
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for v in &model.vertices {
                for ((l, h), p) in lo.iter_mut().zip(&mut hi).zip(v.position) {
                    *l = l.min(p);
                    *h = h.max(p);
                }
            }
            (model.min, model.max) = (lo, hi);
        }
        Ok(model)
    }

    /// Mesh `i`'s triangles at the transform `m`, added to the model.
    #[allow(clippy::too_many_lines)]
    fn mesh(
        &mut self,
        i: usize,
        m: &Mat4,
        external: &mut External<'_>,
        game: &mut Option<&mut GameTexture<'_>>,
        model: &mut Model,
    ) -> Result<(), GltfError> {
        let mesh = self.item("meshes", i)?;
        let nm = normal_matrix(m);
        let flip = det3(m) < 0.0;
        let prims = mesh.get("primitives").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let mut looks = Vec::new();
        for (p, prim) in prims.iter().enumerate() {
            let at = |s: &str| GltfError(format!("meshes[{i}].primitives[{p}]: {s}"));
            if index(prim, "mode")?.unwrap_or(4) != 4 {
                model.skipped += 1;
                continue;
            }
            let attrs = prim.get("attributes").ok_or_else(|| at("no attributes"))?;
            let pos = index(attrs, "POSITION")?.ok_or_else(|| at("no POSITION"))?;
            // (the material: its base colour, texture and alpha)
            let mut part = Part {
                first: 0,
                count: 0,
                color: [1.0; 4],
                texture: None,
                alpha: AlphaMode::Opaque,
                cutoff: 0.5,
                maps: Maps::default(),
                material: None,
            };
            let mut uv_set = 0usize;
            let material = index(prim, "material")?;
            if let Some(mi) = material {
                let mat = self.item("materials", mi)?;
                part.material = u32::try_from(mi).ok();
                if let Some(pbr) = mat.get("pbrMetallicRoughness") {
                    if let Some(c) = floats::<4>(pbr, "baseColorFactor")? {
                        part.color = c.map(|v| v.clamp(0.0, 1.0));
                    }
                    if let Some(t) = pbr.get("baseColorTexture") {
                        let Some(ti) = index(t, "index")? else { return Err(at("a baseColorTexture with no index")) };
                        uv_set = index(t, "texCoord")?.unwrap_or(0);
                        part.texture = self.texture(ti, external, game, model, Use::Colour)?;
                    }
                }
                if part.texture.is_none() && self.limits.maps {
                    // (no base colour texture: its first map's coordinates)
                    let pbr = mat.get("pbrMetallicRoughness");
                    let first = pbr.and_then(|p| p.get("metallicRoughnessTexture")).or_else(|| {
                        ["normalTexture", "occlusionTexture", "emissiveTexture"].iter().find_map(|k| mat.get(*k))
                    });
                    uv_set = first.and_then(|t| index(t, "texCoord").ok().flatten()).unwrap_or(uv_set);
                }
                part.alpha = match mat.get("alphaMode").and_then(Value::as_str) {
                    None | Some("OPAQUE") => AlphaMode::Opaque,
                    Some("MASK") => AlphaMode::Mask,
                    Some("BLEND") => AlphaMode::Blend,
                    Some(_) => return Err(at("an alphaMode that is not OPAQUE, MASK or BLEND")),
                };
                if let Some(c) = mat.get("alphaCutoff") {
                    part.cutoff =
                        c.as_f64().filter(|c| c.is_finite() && *c >= 0.0).ok_or_else(|| at("a bad alphaCutoff"))?
                            as f32;
                }
            }
            let positions = self.accessor(pos, 3, &[Comp::F32])?;
            let n = positions.count;
            let normals = match index(attrs, "NORMAL")? {
                Some(a) => Some(self.accessor(a, 3, &[Comp::F32])?),
                None => None,
            };
            let uvs = match (part.texture, index(attrs, &format!("TEXCOORD_{uv_set}"))?) {
                (Some(_), Some(a)) => Some(self.accessor(a, 2, &[Comp::F32, Comp::U8, Comp::U16])?),
                (Some(_), None) => return Err(at(&format!("a texture with no TEXCOORD_{uv_set}"))),
                // (kept with no texture too: a mesh put in a game model is textured by that model's material. No use
                // for them otherwise, so ones that don't fit the vertices are left out, never the model)
                (None, Some(a)) => self
                    .accessor(a, 2, &[Comp::F32, Comp::U8, Comp::U16])
                    .ok()
                    .filter(|e| e.count == n && (e.comp == Comp::F32 || e.normalized)),
                (None, None) => None,
            };
            for e in normals.iter().chain(uvs.iter()) {
                if e.count != n {
                    return Err(at("attributes of different counts"));
                }
                if e.comp != Comp::F32 && !e.normalized {
                    return Err(at("texture coordinates of integers that are not normalized"));
                }
            }
            // (its colours: RGBA or RGB, the second's alpha 1; ones that can't be read are left out: white)
            let colors = match index(attrs, "COLOR_0").and_then(|a| a.map(|a| self.colors(a, n)).transpose()) {
                Ok(c) => c.filter(|_| self.limits.maps),
                Err(why) => {
                    if self.limits.maps {
                        leave_out(model, format!("COLOR_0: {}", why.0));
                    }
                    None
                }
            };
            // (its triangles counted before any is read: over the cap, refused, never cut short)
            let indices = match index(prim, "indices")? {
                Some(a) => Some(self.accessor(a, 1, &[Comp::U8, Comp::U16, Comp::U32])?),
                None => None,
            };
            let count = indices.as_ref().map_or(n, |e| e.count);
            if model.triangles().saturating_add(count / 3) > self.limits.triangles {
                return err(format!("more than {} triangles", self.limits.triangles));
            }
            let mut tri: Vec<u32> = match &indices {
                Some(e) => {
                    let mut out = Vec::with_capacity(count);
                    for k in 0..count {
                        let ix = e.index(k);
                        if usize::try_from(ix).ok().is_none_or(|ix| ix >= n) {
                            return Err(at(&format!("an index {ix} past its {n} vertices")));
                        }
                        out.push(ix);
                    }
                    out
                }
                None => (0..u32::try_from(count).map_err(|_| at("too many vertices"))?).collect(),
            };
            tri.truncate(tri.len() - tri.len() % 3);
            if model.parts.len() >= self.limits.parts {
                return err(format!("more than {} parts (primitives)", self.limits.parts));
            }
            // (its vertices, at the node's transform; without normals, a triangle's own: its vertices apart)
            let base = model.vertices.len();
            let vertex = |k: usize| -> Vertex {
                let p = [positions.get(k, 0), positions.get(k, 1), positions.get(k, 2)];
                let mut v = Vertex::default();
                for r in 0..3 {
                    v.position[r] = m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
                }
                if let Some(nr) = &normals {
                    let q = [nr.get(k, 0), nr.get(k, 1), nr.get(k, 2)];
                    let w = [0, 1, 2].map(|r| nm[r] * q[0] + nm[3 + r] * q[1] + nm[6 + r] * q[2]);
                    v.normal = normalize(w).unwrap_or([0.0, 1.0, 0.0]);
                }
                if let Some(uv) = &uvs {
                    v.uv = [uv.get(k, 0), uv.get(k, 1)];
                }
                if let Some((c, rgba)) = &colors {
                    let ch = |i: usize| Some(c.get(k, i)).filter(|v| v.is_finite()).map_or(1.0, |v| v.clamp(0.0, 1.0));
                    v.color = [ch(0), ch(1), ch(2), if *rgba { ch(3) } else { 1.0 }];
                }
                v
            };
            let added = if normals.is_some() { n } else { tri.len() };
            if base + added > self.limits.vertices {
                return err(format!("more than {} vertices", self.limits.vertices));
            }
            let first = model.indices.len();
            if normals.is_some() {
                model.vertices.extend((0..n).map(vertex));
                for t in tri.as_chunks::<3>().0 {
                    let [a, b, c] = t.map(|x| x + base as u32);
                    model.indices.extend(if flip { [a, c, b] } else { [a, b, c] });
                }
            } else {
                for t in tri.as_chunks::<3>().0 {
                    let mut vs = t.map(|x| vertex(x as usize));
                    if flip {
                        vs.swap(1, 2);
                    }
                    let face =
                        normalize(cross(sub(vs[1].position, vs[0].position), sub(vs[2].position, vs[0].position)))
                            .unwrap_or([0.0, 1.0, 0.0]);
                    for mut v in vs {
                        v.normal = face;
                        let ix = u32::try_from(model.vertices.len()).unwrap_or(u32::MAX);
                        model.vertices.push(v);
                        model.indices.push(ix);
                    }
                }
            }
            if model.vertices.iter().skip(base).any(|v| !v.position.iter().all(|c| c.is_finite())) {
                return Err(at("a position that is not a finite number"));
            }
            let count = model.indices.len() - first;
            if count > 0 {
                part.first = u32::try_from(first).unwrap_or(u32::MAX);
                part.count = u32::try_from(count).unwrap_or(u32::MAX);
                model.parts.push(part);
                looks.push(Look { material, uv_set, uvs: uvs.is_some() });
            }
            if model.bytes() > self.limits.bytes {
                return err(format!("more than {} bytes once read", self.limits.bytes));
            }
        }
        self.looks.extend(looks);
        Ok(())
    }

    /// Accessor `a` as the colours of `n` vertices, and whether they have an alpha.
    fn colors(&self, a: usize, n: usize) -> Result<(Elements<'_>, bool), GltfError> {
        const KINDS: [Comp; 3] = [Comp::F32, Comp::U8, Comp::U16];
        let (e, rgba) = match self.accessor(a, 4, &KINDS) {
            Ok(e) => (e, true),
            Err(_) => (self.accessor(a, 3, &KINDS)?, false),
        };
        if e.count != n {
            return err(format!("{} colours for {n} vertices", e.count));
        }
        if e.comp != Comp::F32 && !e.normalized {
            return err("integers that are not normalized");
        }
        Ok((e, rgba))
    }
}

/// A map or colours left out, said once.
fn leave_out(model: &mut Model, why: String) {
    if !model.left_out.contains(&why) {
        model.left_out.push(why);
    }
}

/// The tangents of the vertices of the parts with a normal map, from their triangles: lsmesh's own
/// ([`super::lsmesh::tangents_by`]), one at right angles to the normal where the coordinates give none.
fn tangents(model: &mut Model) {
    let mapped: Vec<Part> = model.parts.iter().filter(|p| p.maps.normal.is_some()).copied().collect();
    for p in mapped {
        // (a part's triangles name its own vertices only, one run of them)
        let part = &model.indices[p.first as usize..(p.first + p.count) as usize];
        let (Some(&lo), Some(&hi)) = (part.iter().min(), part.iter().max()) else { continue };
        let (lo, hi) = (lo as usize, hi as usize);
        let tris: Vec<[usize; 3]> = part.as_chunks::<3>().0.iter().map(|t| t.map(|i| i as usize - lo)).collect();
        let vs = &model.vertices[lo..=hi];
        let made = super::lsmesh::tangents_by(vs.len(), |i| (vs[i].position, vs[i].normal, vs[i].uv), &tris);
        for (v, t) in model.vertices[lo..=hi].iter_mut().zip(made) {
            v.tangent = t;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A GLB of the JSON and the BIN.
    pub(crate) fn make_glb(json: &str, bin: &[u8]) -> Vec<u8> {
        let mut j = json.as_bytes().to_vec();
        while !j.len().is_multiple_of(4) {
            j.push(b' ');
        }
        let mut b = bin.to_vec();
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        let total = 12 + 8 + j.len() + if b.is_empty() { 0 } else { 8 + b.len() };
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(j.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&j);
        if !b.is_empty() {
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            out.extend_from_slice(&b);
        }
        out
    }

    fn f32s(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// One triangle with normals and a node moved by (10, 0, 0), its indices u16.
    fn triangle(extra_node: &str, material: &str) -> Vec<u8> {
        let mut bin = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        bin.extend(f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]));
        bin.extend([0u16, 1, 2, 0].iter().flat_map(|i| i.to_le_bytes()));
        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"mesh":0,"translation":[10,0,0]{extra_node}}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1}},"indices":2{material}}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0.5,0.25,1]}},"alphaMode":"MASK","alphaCutoff":0.3}}],
            "buffers":[{{"byteLength":80}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":36}},
                           {{"buffer":0,"byteOffset":72,"byteLength":8}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                         {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}},
                         {{"bufferView":2,"componentType":5123,"count":3,"type":"SCALAR"}}]}}"#
        );
        make_glb(&json, &bin)
    }

    fn no_files(_: &str, _: usize) -> Result<Vec<u8>, String> {
        Err("no file".into())
    }

    #[test]
    fn a_glb_triangle_is_read_at_its_nodes_place_with_its_material() {
        let m = read(&triangle("", r#","material":0"#), &mut no_files, &Limits::default()).unwrap();
        assert_eq!(m.triangles(), 1);
        assert_eq!(m.indices, [0, 1, 2]);
        assert_eq!(m.vertices[1].position, [11.0, 0.0, 0.0]);
        assert_eq!(m.vertices[0].normal, [0.0, 0.0, 1.0]);
        assert_eq!((m.min, m.max), ([10.0, 0.0, 0.0], [11.0, 1.0, 0.0]));
        let p = m.parts[0];
        assert_eq!(
            (p.first, p.count, p.color, p.alpha, p.texture),
            (0, 3, [1.0, 0.5, 0.25, 1.0], AlphaMode::Mask, None)
        );
        assert!((p.cutoff - 0.3).abs() < 1e-6);
    }

    #[test]
    fn a_models_material_names_count_in_its_bytes() {
        let named = |n: usize| {
            let glb = triangle("", r#","material":0"#);
            let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
            let json = std::str::from_utf8(&glb[20..20 + json_len]).unwrap().trim_end();
            let json =
                json.replacen(r#""alphaCutoff":0.3"#, &format!(r#""alphaCutoff":0.3,"name":"{}""#, "m".repeat(n)), 1);
            let bin_at = 20 + json_len;
            let bin_len = u32::from_le_bytes(glb[bin_at..bin_at + 4].try_into().unwrap()) as usize;
            make_glb(&json, &glb[bin_at + 8..bin_at + 8 + bin_len])
        };
        let short = read(&named(1), &mut no_files, &Limits::default()).unwrap();
        assert_eq!(short.materials, ["m"]);
        let long = read(&named(4096), &mut no_files, &Limits::default()).unwrap();
        assert_eq!(long.bytes(), short.bytes() + 4095, "the name's bytes are the model's");
        let at = Limits { bytes: long.bytes(), ..Limits::default() };
        assert!(read(&named(4096), &mut no_files, &at).is_ok(), "a model at its bytes is read");
        let under = Limits { bytes: long.bytes() - 1, ..Limits::default() };
        let e = read(&named(4096), &mut no_files, &under).unwrap_err().0;
        assert!(e.contains("bytes once read"), "{e}");
    }

    #[test]
    fn a_mirroring_node_turns_its_triangles_round() {
        let m = read(&triangle(r#","scale":[-1,1,1]"#, ""), &mut no_files, &Limits::default()).unwrap();
        assert_eq!(m.indices, [0, 2, 1], "a negative scale keeps the front counter-clockwise");
        assert_eq!(m.vertices[1].position, [9.0, 0.0, 0.0]);
        assert_eq!(m.vertices[0].normal, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn caps_and_bad_files_are_refused_never_a_panic() {
        let glb = triangle("", "");
        let small = Limits { triangles: 0, ..Limits::default() };
        assert!(read(&glb, &mut no_files, &small).unwrap_err().0.contains("triangles"));
        let exact = Limits { triangles: 1, ..Limits::default() };
        assert_eq!(read(&glb, &mut no_files, &exact).unwrap().triangles(), 1, "a model at the cap is read");
        // every truncation of the file, and every byte flipped, is an error or a model: never a panic
        for n in 0..glb.len() {
            let _ = read(&glb[..n], &mut no_files, &Limits::default());
        }
        for k in 0..glb.len() {
            let mut b = glb.clone();
            b[k] ^= 0xA5;
            let _ = read(&b, &mut no_files, &Limits::default());
        }
        assert!(read(b"{}", &mut no_files, &Limits::default()).unwrap_err().0.contains("asset.version"));
        let req = br#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#;
        assert!(read(req, &mut no_files, &Limits::default()).unwrap_err().0.contains("KHR_draco"));
    }

    #[test]
    fn an_index_past_the_vertices_and_a_node_cycle_are_refused() {
        let mut bin = f32s(&[0.0; 9]);
        bin.extend([0u16, 1, 7, 0].iter().flat_map(|i| i.to_le_bytes()));
        let json = r#"{"asset":{"version":"2.0"},"nodes":[{"mesh":0,"children":[1]},{"children":[0]}],
            "scenes":[{"nodes":[0]}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
            "buffers":[{"byteLength":44}],
            "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":8}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
                         {"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}]}"#;
        let e = read(&make_glb(json, &bin), &mut no_files, &Limits::default()).unwrap_err();
        assert!(e.0.contains("index 7"), "{e}");
        let cyc = json.replace("[0, 1, 7, 0]", "").replace(r#""indices":1"#, r#""mode":0"#);
        let e = read(&make_glb(&cyc, &bin), &mut no_files, &Limits::default()).unwrap_err();
        assert!(e.0.contains("met twice"), "{e}");
    }

    #[test]
    fn a_gltf_reads_its_bin_beside_it_and_a_data_uri() {
        let bin = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
        let json = r#"{"asset":{"version":"2.0"},"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "buffers":[{"byteLength":36,"uri":"my%20mesh.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}]}"#;
        let mut asked = Vec::new();
        let m = read(
            json.as_bytes(),
            &mut |rel, _| {
                asked.push(rel.to_owned());
                Ok(bin.clone())
            },
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(asked, ["my mesh.bin"]);
        assert_eq!(m.triangles(), 1);
        // (no normals: the triangle's own, its winding's: (1,0,0) x (0,0,1) = (0,-1,0))
        assert_eq!(m.vertices[0].normal, [0.0, -1.0, 0.0]);
        assert_eq!(base64("AAAAAAAAgD8").unwrap(), f32s(&[0.0, 1.0]));
        let inline = json.replace(
            "my%20mesh.bin",
            "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAAAAAAIA/",
        );
        assert_eq!(
            read(inline.as_bytes(), &mut no_files, &Limits::default()).unwrap().vertices[2].position,
            [0.0, 0.0, 1.0]
        );
    }

    /// The triangle with a texture whose image's URI is `uri`, its coordinates the positions' first floats.
    fn textured(uri: &str) -> Vec<u8> {
        let glb = triangle("", r#","material":0"#);
        let (json, bin) = glb_parts(&glb);
        let json = json.replace(r#""baseColorFactor":[1,0.5,0.25,1]"#, r#""baseColorTexture":{"index":0}"#).replacen(
            r#""buffers""#,
            &format!(r#""textures":[{{"source":0}}],"images":[{{"uri":"{uri}"}}],"buffers""#),
            1,
        );
        let json = json.replace(r#""NORMAL":1}"#, r#""NORMAL":1,"TEXCOORD_0":3}"#).replace(
            r#""type":"SCALAR"}]"#,
            r#""type":"SCALAR"},{"bufferView":0,"componentType":5126,"count":3,"type":"VEC2"}]"#,
        );
        make_glb(&json, &bin)
    }

    fn glb_parts(glb: &[u8]) -> (String, Vec<u8>) {
        let (j, b) = glb_chunks(glb);
        (String::from_utf8(j.to_vec()).unwrap(), b.to_vec())
    }

    fn glb_chunks(glb: &[u8]) -> (&[u8], &[u8]) {
        let (j, b) = super::glb(glb).unwrap();
        (j, b.unwrap_or_default())
    }

    /// Limits with neither maps nor colours read: a mesh's.
    fn bare() -> Limits {
        Limits { maps: false, ..Limits::default() }
    }

    /// #4530 review 8872: an integer `COLOR_0`, or a normal map on a part with no texture coordinates, never refuses the
    /// model: left out and said, or, where neither is read, passed over.
    #[test]
    fn colours_and_maps_that_cannot_be_read_never_refuse_the_model() {
        let plain = triangle("", r#","material":0"#);
        let whole = read(&plain, &mut no_files, &Limits::default()).unwrap();
        let (json, bin) = glb_parts(&plain);
        // (accessor 3: whole bytes, not normalized, which COLOR_0 cannot be)
        let coloured = json.replace(r#""NORMAL":1}"#, r#""NORMAL":1,"COLOR_0":3}"#).replace(
            r#""type":"SCALAR"}]"#,
            r#""type":"SCALAR"},{"bufferView":2,"componentType":5121,"count":2,"type":"VEC3"}]"#,
        );
        let unnormalized = coloured.replace(
            r#""bufferView":2,"componentType":5121,"count":2"#,
            r#""bufferView":0,"componentType":5121,"count":3"#,
        );
        let mapped = json.replace(r#""alphaMode""#, r#""normalTexture":{"index":0},"alphaMode""#).replacen(
            r#""buffers""#,
            r#""textures":[{"source":0}],"images":[{"uri":"missing.png"}],"buffers""#,
            1,
        );
        for (j, why) in [
            (coloured, "COLOR_0: 2 colours for 3 vertices"),
            (unnormalized, "COLOR_0: integers that are not normalized"),
            (mapped, "normalTexture: no TEXCOORD_0"),
        ] {
            assert_ne!(j, json, "{why}");
            let glb = make_glb(&j, &bin);
            let m = read(&glb, &mut no_files, &Limits::default()).expect(why);
            assert!(m.left_out.len() == 1 && m.left_out[0].starts_with(why), "{why}: {:?}", m.left_out);
            assert_eq!(Model { left_out: Vec::new(), ..m }, whole, "{why}: drawn as without it");
            assert_eq!(read(&glb, &mut no_files, &bare()).as_ref(), Ok(&whole), "{why}: not read, not said");
        }
    }

    /// #4530 review 8872: two materials, each a base colour and a normal map, and room for three textures: both base
    /// colours are kept and the second map is what goes, whichever comes first in the file.
    #[test]
    fn maps_take_only_what_the_base_colours_leave() {
        let (json, bin) = glb_parts(&textured("game:A_Alb"));
        let prim = &json[json.find(r#"{"attributes""#).unwrap()..json.find("}]}]").unwrap() + 1];
        let mat =
            json[json.find(r#""materials":["#).unwrap() + 13..].split_once("],").map(|(m, _)| m).unwrap_or_default();
        let mat = &mat[..mat.rfind('}').unwrap() + 1];
        let with = |k: usize| {
            mat.replace(r#""baseColorTexture":{"index":0}"#, &format!(r#""baseColorTexture":{{"index":{}}}"#, 2 * k))
                .replace(r#""alphaMode""#, &format!(r#""normalTexture":{{"index":{}}},"alphaMode""#, 2 * k + 1))
        };
        let two = json
            .replacen(prim, &format!("{prim},{}", prim.replace(r#""material":0"#, r#""material":1"#)), 1)
            .replacen(mat, &format!("{},{}", with(0), with(1)), 1)
            .replace(
                r#""textures":[{"source":0}]"#,
                r#""textures":[{"source":0},{"source":1},{"source":2},{"source":3}]"#,
            )
            .replace(
                r#"{"uri":"game:A_Alb"}"#,
                r#"{"uri":"game:A_Alb"},{"uri":"a.png"},{"uri":"game:B_Alb"},{"uri":"b.png"}"#,
            );
        let glb = make_glb(&two, &bin);
        let mut game = |_: &str| -> Result<png::Image, String> {
            Ok(png::Image { width: 16, height: 16, rgba: vec![200; 4 * 16 * 16] })
        };
        let file = png::encode_rgba(16, 16, &[128; 4 * 16 * 16]).expect("a png");
        let mut files = |_: &str, _: usize| -> Result<Vec<u8>, String> { Ok(file.clone()) };
        let all = read_with_game(&glb, &mut files, Some(&mut game), &Limits::default()).unwrap();
        assert_eq!((all.parts.len(), all.textures.len(), all.left_out.len()), (2, 4, 0), "{:?}", all.left_out);
        let limits = Limits { bytes: all.bytes() - 1, ..Limits::default() };
        let m = read_with_game(&glb, &mut files, Some(&mut game), &limits).expect("the model, its second map left out");
        assert_eq!((m.parts[0].texture, m.parts[1].texture), (Some(0), Some(1)), "both base colours first");
        assert_eq!((m.parts[0].maps.normal, m.parts[1].maps.normal), (Some(2), None));
        assert_eq!((m.textures.len(), m.linear), (3, vec![false, false, true]));
        assert!(m.left_out.len() == 1 && m.left_out[0].contains("bytes"), "{:?}", m.left_out);
        // (one texture fewer: the same)
        let m =
            read_with_game(&glb, &mut files, Some(&mut game), &Limits { textures: 3, ..Limits::default() }).unwrap();
        assert_eq!((m.parts[1].texture, m.parts[0].maps.normal, m.parts[1].maps.normal), (Some(1), Some(2), None));
    }

    /// A map that is no picture is read once for every part and material that names it, and the bytes of its file are
    /// another map's again.
    #[test]
    fn a_map_left_out_is_read_once_and_gives_its_file_back() {
        let (json, bin) = glb_parts(&textured("game:A_Alb"));
        let json = json
            .replace(r#""alphaMode""#, r#""normalTexture":{"index":1},"occlusionTexture":{"index":2},"alphaMode""#)
            .replace(r#""textures":[{"source":0}]"#, r#""textures":[{"source":0},{"source":1},{"source":2}]"#)
            .replace(r#"{"uri":"game:A_Alb"}"#, r#"{"uri":"game:A_Alb"},{"uri":"n.jpg"},{"uri":"o.png"}"#);
        let prim = &json[json.find(r#"{"attributes""#).unwrap()..json.find("}]}]").unwrap() + 1];
        let glb = make_glb(&json.replacen(prim, &format!("{prim},{prim}"), 1), &bin);
        let mut game =
            |_: &str| -> Result<png::Image, String> { Ok(png::Image { width: 1, height: 1, rgba: vec![128; 4] }) };
        let png = png::encode_rgba(1, 1, &[128; 4]).expect("a png");
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpeg.resize(png.len(), 0);
        let mut asked = Vec::new();
        let mut files = |name: &str, _: usize| -> Result<Vec<u8>, String> {
            asked.push(name.to_owned());
            Ok(if name == "n.jpg" { jpeg.clone() } else { png.clone() })
        };
        // (room for one of the two files)
        let limits = Limits { file_bytes: glb.len() + png.len(), ..Limits::default() };
        let m = read_with_game(&glb, &mut files, Some(&mut game), &limits).unwrap();
        assert_eq!(asked, ["n.jpg", "o.png"], "once, for both parts");
        assert_eq!((m.parts[0].maps.normal, m.parts[0].maps.occlusion), (None, Some(1)));
        assert_eq!(m.parts[1].maps, m.parts[0].maps);
        assert!(m.left_out.len() == 1 && m.left_out[0].contains("JPEG"), "{:?}", m.left_out);
    }

    /// One bad picture named by many images, each by a material of its own, is not read for every one of them.
    #[test]
    fn many_images_of_one_bad_file_are_not_all_read() {
        const MANY: usize = 200;
        let (json, bin) = glb_parts(&textured("game:A_Alb"));
        let many = |f: &dyn Fn(usize) -> String| (0..MANY).map(f).collect::<Vec<_>>().join(",");
        let prim = &json[json.find(r#"{"attributes""#).unwrap()..json.find("}]}]").unwrap() + 1];
        let mat =
            json[json.find(r#""materials":["#).unwrap() + 13..].split_once("],").map(|(m, _)| m).unwrap_or_default();
        let mat = &mat[..mat.rfind('}').unwrap() + 1];
        let mats =
            many(&|k| mat.replace(r#""alphaMode""#, &format!(r#""normalTexture":{{"index":{}}},"alphaMode""#, k + 1)));
        let json = json
            .replacen(prim, &many(&|k| prim.replace(r#""material":0"#, &format!(r#""material":{k}"#))), 1)
            .replacen(mat, &mats, 1)
            .replace(
                r#"[{"source":0}]"#,
                &format!(r#"[{{"source":0}},{}]"#, many(&|k| format!(r#"{{"source":{}}}"#, k + 1))),
            )
            .replace(
                r#"{"uri":"game:A_Alb"}"#,
                &format!(r#"{{"uri":"game:A_Alb"}},{}"#, many(&|_| r#"{"uri":"bad.jpg"}"#.to_owned())),
            );
        let glb = make_glb(&json, &bin);
        let mut game =
            |_: &str| -> Result<png::Image, String> { Ok(png::Image { width: 1, height: 1, rgba: vec![128; 4] }) };
        for (size, most) in [(64usize, Limits::default().textures), (1 << 20, 4)] {
            let mut bad = vec![0xFF, 0xD8, 0xFF, 0xE0];
            bad.resize(size, 0);
            let mut asked = 0usize;
            let mut files = |_: &str, _: usize| -> Result<Vec<u8>, String> {
                asked += 1;
                Ok(bad.clone())
            };
            let limits = Limits { file_bytes: 4 << 20, ..Limits::default() };
            let m = read_with_game(&glb, &mut files, Some(&mut game), &limits).expect("the model, without them");
            assert_eq!((m.parts.len(), m.textures.len()), (MANY, 1));
            assert_eq!(asked, most, "files of {size} bytes");
            assert!(m.left_out.last().is_some_and(|w| w.contains("too many")), "{:?}", m.left_out.last());
        }
        // (one of the game's own that does not read: the same)
        let (json, bin) = glb_parts(&glb);
        let glb = make_glb(&json.replace("bad.jpg", "game:Bad_Nrm"), &bin);
        let mut asked = 0usize;
        let mut game = |name: &str| -> Result<png::Image, String> {
            if name == "A_Alb" {
                return Ok(png::Image { width: 1, height: 1, rgba: vec![128; 4] });
            }
            asked += 1;
            Err("it does not read".to_owned())
        };
        let m = read_with_game(&glb, &mut no_files, Some(&mut game), &Limits::default()).expect("the model");
        assert_eq!((m.parts.len(), m.textures.len(), asked), (MANY, 1, Limits::default().textures));
    }

    /// Texture coordinates a part has no texture for are kept (a mesh in a game model's material uses them), and ones
    /// that can't be used are left out, never the model.
    #[test]
    fn texture_coordinates_without_a_texture_never_refuse_the_model() {
        let (json, bin) = glb_parts(&triangle("", ""));
        let with = |uv: &str| -> Vec<[f32; 2]> {
            let j = json.replace(r#""NORMAL":1}"#, r#""NORMAL":1,"TEXCOORD_0":3}"#).replace(
                r#""type":"SCALAR"}]"#,
                &format!(r#""type":"SCALAR"}},{{"bufferView":0,{uv},"type":"VEC2"}}]"#),
            );
            assert_ne!(j, json);
            let m = read(&make_glb(&j, &bin), &mut no_files, &Limits::default()).unwrap();
            m.vertices.iter().map(|v| v.uv).collect()
        };
        let whole = with(r#""componentType":5126,"count":3"#);
        assert_eq!(whole, [[0.0, 0.0], [0.0, 1.0], [0.0, 0.0]], "the positions' floats two by two");
        for bad in [r#""componentType":5126,"count":2"#, r#""componentType":5123,"count":3"#] {
            assert_eq!(with(bad), [[0.0; 2]; 3], "{bad}");
        }
    }

    #[test]
    fn a_vertexs_colour_is_its_color_0_or_white() {
        let plain = read(&triangle("", ""), &mut no_files, &Limits::default()).unwrap();
        assert!(plain.vertices.iter().all(|v| v.color == [1.0; 4]), "none: white");
        // (COLOR_0 as RGB floats: the positions' own, the alpha 1)
        let (json, bin) = glb_parts(&triangle("", ""));
        let json = json.replace(r#""NORMAL":1}"#, r#""NORMAL":1,"COLOR_0":3}"#).replace(
            r#""type":"SCALAR"}]"#,
            r#""type":"SCALAR"},{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}]"#,
        );
        let m = read(&make_glb(&json, &bin), &mut no_files, &Limits::default()).unwrap();
        assert_eq!(m.vertices[1].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(m.vertices[2].color, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn one_image_as_colour_and_as_data_is_two_textures() {
        // (BeanBot 8387 F18: the base colour's image is the occlusion map too: sRGB colour, and data, apart)
        let (json, bin) = glb_parts(&textured("game:Rock_Alb"));
        let json = json.replace(r#""alphaMode""#, r#""occlusionTexture":{"index":0},"alphaMode""#);
        assert!(json.contains("occlusionTexture"), "{json}");
        let mut game = |_: &str| -> Result<png::Image, String> {
            Ok(png::Image { width: 1, height: 1, rgba: vec![200, 100, 50, 255] })
        };
        let glb = make_glb(&json, &bin);
        let m = read_with_game(&glb, &mut no_files, Some(&mut game), &Limits::default()).unwrap();
        let p = m.parts[0].maps;
        let occ = p.occlusion.expect("its occlusion map") as usize;
        assert_ne!(occ, 0, "not the colour's texture");
        assert_eq!((m.linear[0], m.linear[occ]), (false, true));
    }

    #[test]
    fn a_game_roughness_map_is_roughness_alone_no_metal() {
        // (the game's `_Rgh`: one channel, grey once read; glTF reads green as roughness and blue as metal)
        let (json, bin) = glb_parts(&textured("game:Rock_Alb"));
        let json = json
            .replace(
                r#""images":[{"uri":"game:Rock_Alb"}]"#,
                r#""images":[{"uri":"game:Rock_Alb"},{"uri":"game:Rock_Rgh"}]"#,
            )
            .replace(r#""textures":[{"source":0}]"#, r#""textures":[{"source":0},{"source":1}]"#);
        let with = |mr: &str| {
            json.replace(r#""baseColorTexture":{"index":0}"#, &format!(r#""baseColorTexture":{{"index":0}},{mr}"#))
        };
        let mut game = |_: &str| -> Result<png::Image, String> {
            Ok(png::Image { width: 1, height: 1, rgba: vec![200, 200, 200, 255] })
        };
        // (no metallicFactor: none, not glTF's default 1 times the grey)
        let glb = make_glb(&with(r#""metallicRoughnessTexture":{"index":1}"#), &bin);
        let m = read_with_game(&glb, &mut no_files, Some(&mut game), &Limits::default()).unwrap();
        let p = m.parts[0].maps;
        assert_eq!((p.metal_rough, p.metallic, p.roughness, p.shiny), (Some(1), 0.0, 1.0, true));
        assert_eq!(m.textures[1].rgba, [200, 200, 255, 255], "its roughness kept, its blue no metal");
        // (one said: that metal, whole)
        let glb = make_glb(&with(r#""metallicFactor":0.6,"metallicRoughnessTexture":{"index":1}"#), &bin);
        let m = read_with_game(&glb, &mut no_files, Some(&mut game), &Limits::default()).unwrap();
        assert_eq!(m.parts[0].maps.metallic, 0.6);
    }

    /// #3893 review 8598 B7: a map beside the base colour that can't be read or doesn't fit is left out with why, never
    /// the model: a file missing, a JPEG, or past the model's bytes; the base colour's still fails it.
    #[test]
    fn a_map_that_cannot_be_read_or_fit_is_left_out_not_the_model() {
        let (json, bin) = glb_parts(&textured("game:Rock_Alb"));
        let with_normal = |uri: &str| {
            json.replace(
                r#""images":[{"uri":"game:Rock_Alb"}]"#,
                &format!(r#""images":[{{"uri":"game:Rock_Alb"}},{{"uri":"{uri}"}}]"#),
            )
            .replace(r#""textures":[{"source":0}]"#, r#""textures":[{"source":0},{"source":1}]"#)
            .replace(r#""alphaMode""#, r#""normalTexture":{"index":1},"alphaMode""#)
        };
        let mut game =
            |_: &str| -> Result<png::Image, String> { Ok(png::Image { width: 1, height: 1, rgba: vec![128; 4] }) };
        // (a file missing, and a JPEG: left out, said, the base colour kept)
        let mut jpeg = |_: &str, _: usize| -> Result<Vec<u8>, String> { Ok(vec![0xFF, 0xD8, 0xFF, 0xE0]) };
        for (uri, files, why) in [
            ("normal.png", &mut no_files as &mut External<'_>, "no file"),
            ("normal.jpg", &mut jpeg as &mut External<'_>, "JPEG"),
        ] {
            let glb = make_glb(&with_normal(uri), &bin);
            let m = read_with_game(&glb, files, Some(&mut game), &Limits::default()).expect("the model, without it");
            assert_eq!((m.parts[0].texture, m.parts[0].maps.normal), (Some(0), None), "{uri}");
            assert_eq!(m.textures.len(), 1, "{uri}: its texture taken back");
            assert!(m.left_out.len() == 1 && m.left_out[0].starts_with("normalTexture: "), "{uri}");
            assert!(m.left_out[0].contains(why), "{uri}: {:?}", m.left_out);
        }
        // (past the model's bytes: the map left out, not the model)
        let big = png::encode_rgba(16, 16, &[128; 4 * 16 * 16]).expect("a png");
        let mut file = |_: &str, _: usize| -> Result<Vec<u8>, String> { Ok(big.clone()) };
        let glb = make_glb(&with_normal("normal.png"), &bin);
        let alone = read_with_game(&glb, &mut no_files, Some(&mut game), &Limits::default()).unwrap();
        let limits = Limits { bytes: alone.bytes() + 16, ..Limits::default() };
        let m = read_with_game(&glb, &mut file, Some(&mut game), &limits).expect("the model, without it");
        assert_eq!(m.parts[0].maps.normal, None);
        assert!(m.left_out.iter().any(|w| w.contains("bytes")), "{:?}", m.left_out);
        // (past what the mod has left for maps: the same, and with nothing left the shape and base colour still read)
        for map_bytes in [alone.bytes() + 16, 0] {
            let limits = Limits { map_bytes, ..Limits::default() };
            let m = read_with_game(&glb, &mut file, Some(&mut game), &limits).expect("the model, without it");
            assert_eq!((m.parts[0].texture, m.parts[0].maps.normal), (Some(0), None), "{map_bytes}");
            let said = format!("normalTexture: the mod's other models leave {map_bytes} bytes");
            assert!(m.left_out.len() == 1 && m.left_out[0].starts_with(&said), "{:?}", m.left_out);
        }
        // (a texture with no picture of its own: said too)
        let bare = with_normal("normal.png").replace(r#"{"source":0},{"source":1}"#, r#"{"source":0},{}"#);
        let m = read_with_game(&make_glb(&bare, &bin), &mut file, Some(&mut game), &Limits::default()).unwrap();
        assert_eq!(m.parts[0].maps.normal, None);
        assert_eq!(m.left_out, ["normalTexture: textures[1] has no source"]);
        // (the base colour's own failure still fails the model)
        let (json, bin) = glb_parts(&textured("base.png"));
        assert!(read(&make_glb(&json, &bin), &mut no_files, &Limits::default()).is_err());
    }

    #[test]
    fn a_parts_maps_are_read_as_data_and_a_game_map_the_game_lacks_is_left_out() {
        // (the textured triangle, its material given the game's normal, roughness and occlusion maps and a glow)
        let (json, bin) = glb_parts(&textured("game:Rock_Alb"));
        let json = json
            .replace(
                r#""images":[{"uri":"game:Rock_Alb"}]"#,
                r#""images":[{"uri":"game:Rock_Alb"},{"uri":"game:Rock_Nrm"},{"uri":"game:Rock_Rgh"}]"#,
            )
            .replace(r#""textures":[{"source":0}]"#, r#""textures":[{"source":0},{"source":1},{"source":2}]"#)
            .replace(
                r#""baseColorTexture":{"index":0}"#,
                r#""baseColorTexture":{"index":0},"metallicFactor":0,"metallicRoughnessTexture":{"index":2}"#,
            )
            .replace(
                r#""alphaMode":"MASK""#,
                r#""normalTexture":{"index":1,"scale":0.5},"occlusionTexture":{"index":2},"emissiveFactor":[1,0.5,0],"alphaMode":"MASK""#,
            );
        let glb = make_glb(&json, &bin);
        let mut game = |name: &str| -> Result<png::Image, String> {
            if name == "Rock_Rgh" {
                return Err("the game has no texture of that name".into());
            }
            Ok(png::Image { width: 1, height: 1, rgba: vec![128, 128, 255, 255] })
        };
        let m = read_with_game(&glb, &mut no_files, Some(&mut game), &Limits::default()).unwrap();
        let p = m.parts[0].maps;
        assert_eq!((m.parts[0].texture, p.normal, p.metal_rough, p.occlusion), (Some(0), Some(1), None, None));
        assert_eq!((p.normal_scale, p.metallic, p.shiny, p.emissive_factor), (0.5, 0.0, true, [1.0, 0.5, 0.0]));
        assert_eq!(m.linear, [false, true], "the base colour as colour, the normal map as data");
        // (a glow whose map the game lacks glows nowhere: the factor times a map left out, not the factor everywhere)
        let glows = json
            .replace(r#""emissiveFactor":[1,0.5,0],"#, r#""emissiveFactor":[1,1,1],"emissiveTexture":{"index":2},"#);
        let m = read_with_game(&make_glb(&glows, &bin), &mut no_files, Some(&mut game), &Limits::default()).unwrap();
        assert_eq!((m.parts[0].maps.emissive, m.parts[0].maps.emissive_factor), (None, [0.0; 3]));
        // (its texture coordinates, the positions' floats two by two, (0, 0), (0, 1), (0, 0): u never changes, so no
        // direction of +u: one at right angles to the normal, lsmesh's; a real one below)
        for v in &m.vertices {
            let (t, n) = (v.tangent, v.normal);
            let across = t[0] * n[0] + t[1] * n[1] + t[2] * n[2];
            let length = t[0] * t[0] + t[1] * t[1] + t[2] * t[2];
            assert!(across.abs() < 1e-5 && (length - 1.0).abs() < 1e-5 && t[3] == 1.0, "{t:?} on {n:?}");
        }
        let mut quad = Model {
            vertices: vec![
                Vertex { position: [0.0, 0.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 1.0], ..Vertex::default() },
                Vertex { position: [0.0, 2.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [1.0, 1.0], ..Vertex::default() },
                Vertex { position: [1.0, 0.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], ..Vertex::default() },
            ],
            indices: vec![0, 1, 2],
            parts: vec![Part { first: 0, count: 3, ..m.parts[0] }],
            ..Model::default()
        };
        quad.parts[0].maps.normal = Some(0);
        tangents(&mut quad);
        // (+u runs along +y here, +v along -x: the bitangent normal x tangent = -x, along +v: handedness +1)
        let t = quad.vertices[0].tangent;
        assert!(t[1] > 0.999 && t[0].abs() < 1e-5 && t[3] == 1.0, "{t:?}");
        // (the base colour's own texture missing is still refused)
        let mut none = |_: &str| -> Result<png::Image, String> { Err("the game has no texture of that name".into()) };
        assert!(read_with_game(&glb, &mut no_files, Some(&mut none), &Limits::default()).is_err());
    }

    #[test]
    fn a_game_texture_is_named_never_shipped_and_read_by_the_game() {
        let glb = textured("game:CmnTex_Rock_Goron_Block_T_Alb");
        let asked = std::cell::RefCell::new(Vec::new());
        let mut game = |name: &str| -> Result<png::Image, String> {
            asked.borrow_mut().push(name.to_owned());
            Ok(png::Image { width: 2, height: 1, rgba: vec![1, 2, 3, 255, 4, 5, 6, 255] })
        };
        let m = read_with_game(&glb, &mut no_files, Some(&mut game), &Limits::default()).unwrap();
        assert_eq!(*asked.borrow(), ["CmnTex_Rock_Goron_Block_T_Alb"], "the name, without game: (never a mod's file)");
        assert_eq!((m.parts[0].texture, m.textures.len(), m.textures[0].width), (Some(0), 1, 2));
        // outside the game (no reader): refused, saying where it is read
        let e = read(&glb, &mut no_files, &Limits::default()).unwrap_err();
        assert!(e.0.contains("read in the game only"), "{e}");
        // a name that is no file name of the game's Tex folder, and a reader's refusal, are said
        for bad in ["game:", "game:../Tex/x", "game:a/b", "game:a.bntx"] {
            let e = read_with_game(&textured(bad), &mut no_files, Some(&mut game), &Limits::default()).unwrap_err();
            assert!(e.0.contains("not a texture of the game's"), "{bad}: {e}");
        }
        let mut none = |_: &str| -> Result<png::Image, String> { Err("the game has no texture of that name".into()) };
        let e = read_with_game(&glb, &mut no_files, Some(&mut none), &Limits::default()).unwrap_err();
        assert!(e.0.contains("no texture of that name"), "{e}");
        // a large one is halved to GAME_SIDE (each 2 x 2 averaged); its pixels must be its size
        let mut big = |_: &str| -> Result<png::Image, String> {
            Ok(png::Image { width: 1024, height: 2048, rgba: [10u8, 20, 30, 255].repeat(1024 * 2048) })
        };
        let m = read_with_game(&glb, &mut no_files, Some(&mut big), &Limits::default()).unwrap();
        assert_eq!((m.textures[0].width, m.textures[0].height), (256, 512));
        assert_eq!(&m.textures[0].rgba[..4], &[10, 20, 30, 255]);
        let odd =
            fit(png::Image { width: 3, height: 1, rgba: vec![0, 0, 0, 0, 100, 100, 100, 100, 50, 50, 50, 50] }, 2);
        assert_eq!((odd.width, odd.height, odd.rgba.as_slice()), (1, 1, &[50u8, 50, 50, 50][..]));
        let mut short =
            |_: &str| -> Result<png::Image, String> { Ok(png::Image { width: 2, height: 2, rgba: vec![0; 4] }) };
        assert!(
            read_with_game(&glb, &mut no_files, Some(&mut short), &Limits::default())
                .unwrap_err()
                .0
                .contains("not its size")
        );
    }
}
