//! How a game model's materials are drawn, by name, for the asset catalog (`mod catalog`): each material's shader, the
//! options it is set with, its parameters and their values, and which picture is in which slot. Read on the player's PC
//! from their own game; the shader's programs are not read.
//!
//! **The names.** A model holds the names of its options and parameters as 64-bit hashes. The game keeps the words of
//! all of them in one small file, `Shader/ExternalBinaryString.bfres.zs` ([`Names`]): the hashes (+0xB8, u64 each) and
//! a dictionary of the words (+0xC0), in the same order. A hash it does not have reads as `#` and its 16 digits.
//!
//! **A material** (FMAT; the rest of the model is [`super::bfres_read`]'s). +0x08 name, +0x10 its shader part (0: none),
//! +0x20 its textures' names, +0x38 the dictionary of their slots (0: none), +0x58 its parameters' values, +0xA2 how
//! many textures (u8). The shader part:
//! - +0x00 the shader's description: +0x00 its archive and +0x08 the shader in it (names), +0x20 the parameters (0x18
//!   each: +0x08 the name's hash, +0x10 the value's offset (u16), +0x12 its type (u8)), +0x40 the dictionary of the
//!   options (hashes), +0x4A how many parameters (u16), +0x4C the size of their values (u16).
//! - +0x28 the values of the options that are on or off (a bit each), +0x30 those of the others (a name each), +0x38
//!   which option each value is of (u16; 0: the options' own order), +0x46 how many are on or off, +0x48 how many
//!   there are in all.
//!
//! A dictionary: a u32 not used here, the count (u32), then 0x10 bytes for its root and for each entry, a name's
//! pointer or a hash at +0x08. A name: its length (u16) and its bytes.

use std::collections::HashMap;

use super::bfres::{NAME_MAX, r16, r32, r64};

const FMAT_SIZE: u64 = 0xB0;
const PARAM_SIZE: u64 = 0x18;

/// How one material is drawn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shading {
    /// The material's name.
    pub name: String,
    /// The shader's archive (`Model`) and the shader in it (`model`); `None`: a material with no shader.
    pub shader: Option<(String, String)>,
    /// The options it sets, each with its value (`true` and `false` for one that is on or off).
    pub options: Vec<(String, String)>,
    /// Its parameters.
    pub params: Vec<(String, Param)>,
    /// Its pictures: the slot (`_a0`; `#` and its place for one with no name) and the texture's name.
    pub pictures: Vec<(String, String)>,
}

/// A parameter's value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Param {
    /// A whole number.
    Int(i32),
    /// A whole number that is never negative.
    UInt(u32),
    /// A number.
    Float(f32),
    /// Three numbers: a direction.
    Float3([f32; 3]),
    /// Four numbers: a colour.
    Float4([f32; 4]),
    /// How a picture is laid: its mode, then scale (2), rotation, and move (2).
    Texture(u32, [f32; 5]),
    /// A type this does not know, by its number.
    Other(u8),
}

/// Why a model's materials, or the names, could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MaterialError {
    /// Not a model.
    #[error("not a model this reads")]
    Model,
    /// Not the file of the names.
    #[error("not the file of the shaders' names")]
    Names,
    /// A part of it lies past the file's end.
    #[error("a part of the materials lies past the file's end")]
    PastEnd,
    /// Its parts name the same bytes over and over.
    #[error("the materials name more than the file has room for")]
    TooMuch,
    /// A material's options and their values do not go together.
    #[error("the options of the material {0} do not go with their values")]
    Options(String),
}

/// Each material of a model by its name (`#` and its place for one whose name doesn't read), or why it could not be read.
pub type Each = Vec<(String, Result<Shading, MaterialError>)>;

/// The words of the hashes the models name their options and parameters by.
#[derive(Debug, Clone, Default)]
pub struct Names(HashMap<u64, String>);

impl Names {
    /// The words of `file`, `Shader/ExternalBinaryString.bfres.zs` unpacked.
    pub fn read(file: &[u8]) -> Result<Names, MaterialError> {
        if !file.starts_with(b"FRES") {
            return Err(MaterialError::Names);
        }
        let mut f = File::new(file);
        let (hashes, words) = (r64(file, 0xB8), r64(file, 0xC0));
        let each = f.dictionary(words)?;
        f.fits(hashes, 8 * each.len() as u64)?;
        let mut names = HashMap::with_capacity(each.len());
        for (i, &word) in each.iter().enumerate() {
            names.insert(r64(file, hashes + 8 * i as u64), f.name(word)?);
        }
        Ok(Names(names))
    }

    fn of(&self, hash: u64) -> String {
        self.0.get(&hash).cloned().unwrap_or_else(|| format!("#{hash:016x}"))
    }
}

/// A file, and how much more may be made of it: a damaged one may have each part name the same bytes, thousands of times
/// over, so what is read of them all together has a limit that goes with its size.
struct File<'a> {
    b: &'a [u8],
    left: u64,
}

impl<'a> File<'a> {
    fn new(b: &'a [u8]) -> Self {
        // (an option's name is 8 bytes here and up to about 60 once read)
        Self { b, left: 16 * b.len() as u64 }
    }

    fn fits(&self, at: u64, n: u64) -> Result<(), MaterialError> {
        let len = self.b.len() as u64;
        if at <= len && len - at >= n { Ok(()) } else { Err(MaterialError::PastEnd) }
    }

    fn take(&mut self, n: usize) -> Result<(), MaterialError> {
        self.left = self.left.checked_sub(n as u64).ok_or(MaterialError::TooMuch)?;
        Ok(())
    }

    /// The name at `at` itself.
    fn name(&mut self, at: u64) -> Result<String, MaterialError> {
        self.fits(at, 2)?;
        let len = r16(self.b, at) as usize;
        if len > NAME_MAX {
            return Err(MaterialError::PastEnd);
        }
        self.fits(at + 2, len as u64)?;
        self.take(len + 1)?;
        let from = at as usize + 2;
        Ok(crate::bin::lossy(&self.b[from..from + len]))
    }

    /// The name the pointer at `at` gives.
    fn name_of(&mut self, at: u64) -> Result<String, MaterialError> {
        self.fits(at, 8)?;
        self.name(r64(self.b, at))
    }

    /// The word of `hash`.
    fn word(&mut self, hash: u64, names: &Names) -> Result<String, MaterialError> {
        let word = names.of(hash);
        self.take(word.len() + 1)?;
        Ok(word)
    }

    /// What each entry of the dictionary at `at` holds: a name's pointer, or a hash.
    fn dictionary(&mut self, at: u64) -> Result<Vec<u64>, MaterialError> {
        self.fits(at, 8)?;
        let n = u64::from(r32(self.b, at + 4));
        self.fits(at, 8 + 0x10 * (n + 1))?;
        self.take(8 * n as usize)?;
        Ok((1..=n).map(|i| r64(self.b, at + 0x10 + 0x10 * i)).collect())
    }

    fn options(&mut self, part: u64, on: &str, names: &Names) -> Result<Vec<(String, String)>, MaterialError> {
        let dictionary = r64(self.b, r64(self.b, part) + 0x40);
        let options = if dictionary == 0 { Vec::new() } else { self.dictionary(dictionary)? };
        let (bits, others, order) = (r64(self.b, part + 0x28), r64(self.b, part + 0x30), r64(self.b, part + 0x38));
        let (switches, all) = (u64::from(r16(self.b, part + 0x46)), u64::from(r16(self.b, part + 0x48)));
        self.fits(bits, 8 * switches.div_ceil(64))?;
        self.fits(others, 8 * all.saturating_sub(switches))?;
        if order != 0 {
            self.fits(order, 2 * all)?;
        } else if options.len() as u64 != all {
            return Err(MaterialError::Options(on.to_owned()));
        }
        let mut out = Vec::new();
        for k in 0..all {
            let which = if order == 0 { k as usize } else { r16(self.b, order + 2 * k) as usize };
            let &option = options.get(which).ok_or_else(|| MaterialError::Options(on.to_owned()))?;
            let value = match k.checked_sub(switches) {
                None => (r64(self.b, bits + 8 * (k / 64)) >> (k % 64) & 1 == 1).to_string(),
                Some(k) => self.name_of(others + 8 * k)?,
            };
            out.push((self.word(option, names)?, value));
        }
        Ok(out)
    }

    fn params(&mut self, material: u64, shader: u64, names: &Names) -> Result<Vec<(String, Param)>, MaterialError> {
        let (list, n) = (r64(self.b, shader + 0x20), u64::from(r16(self.b, shader + 0x4A)));
        let (values, size) = (r64(self.b, material + 0x58), u64::from(r16(self.b, shader + 0x4C)));
        self.fits(list, PARAM_SIZE * n)?;
        self.fits(values, size)?;
        let mut out = Vec::new();
        for p in (0..n).map(|i| list + PARAM_SIZE * i) {
            let (offset, ty) = (u64::from(r16(self.b, p + 0x10)), self.b[p as usize + 0x12]);
            let room = match ty {
                4 | 8 | 12 => 4,
                14 => 12,
                15 => 16,
                30 => 24,
                _ => 0,
            };
            if offset + room > size {
                return Err(MaterialError::PastEnd);
            }
            let u = |i: usize| r32(self.b, values + offset + 4 * i as u64);
            let f = |i: usize| f32::from_bits(u(i));
            let value = match ty {
                4 => Param::Int(u(0) as i32),
                8 => Param::UInt(u(0)),
                12 => Param::Float(f(0)),
                14 => Param::Float3([0, 1, 2].map(f)),
                15 => Param::Float4([0, 1, 2, 3].map(f)),
                30 => Param::Texture(u(0), [1, 2, 3, 4, 5].map(f)),
                other => Param::Other(other),
            };
            out.push((self.word(r64(self.b, p + 0x08), names)?, value));
        }
        Ok(out)
    }

    fn material(&mut self, at: u64, names: &Names) -> Result<Shading, MaterialError> {
        let mut out = Shading { name: self.name_of(at + 0x08)?, ..Shading::default() };
        let (textures, slots) = (r64(self.b, at + 0x20), r64(self.b, at + 0x38));
        let slots = if slots == 0 { Vec::new() } else { self.dictionary(slots)? };
        let n = u64::from(self.b[at as usize + 0xA2]);
        self.fits(textures, 8 * n)?;
        for i in 0..n {
            let slot = slots.get(i as usize).map_or_else(|| Ok(format!("#{i}")), |&s| self.name(s))?;
            out.pictures.push((slot, self.name_of(textures + 8 * i)?));
        }
        let part = r64(self.b, at + 0x10);
        if part == 0 {
            return Ok(out);
        }
        self.fits(part, 0x50)?;
        let shader = r64(self.b, part);
        self.fits(shader, 0x50)?;
        out.shader = Some((self.name_of(shader)?, self.name_of(shader + 0x08)?));
        out.options = self.options(part, &out.name, names)?;
        out.params = self.params(at, shader, names)?;
        Ok(out)
    }
}

/// How each material of `model` (a game model, unpacked) is drawn, in the model's order. A bad one takes no other with
/// it; a file of animations alone has none.
pub fn read(model: &[u8], names: &Names) -> Result<Each, MaterialError> {
    if !model.starts_with(b"FRES") {
        return Err(MaterialError::Model);
    }
    let mut f = File::new(model);
    let fmdl = r64(model, 0x28);
    if fmdl == 0 {
        return Ok(Vec::new());
    }
    f.fits(fmdl, 0x70)?;
    let (list, n) = (r64(model, fmdl + 0x38), u64::from(r16(model, fmdl + 0x6C)));
    f.fits(list, FMAT_SIZE * n)?;
    let each = (0..n).map(|i| (i, list + FMAT_SIZE * i)).map(|(i, at)| {
        let name = f.name_of(at + 0x08).unwrap_or_else(|_| format!("#{i}"));
        (name, f.material(at, names))
    });
    Ok(each.collect())
}

/// The picture that holds the colours of the game's grounds (earth, sand, grass, stone), a layer each. A material that
/// names it says which layer it is drawn with in its parameters.
pub const GROUNDS: &str = "MaterialAlb";

/// What a drawing of a material outside the game (the catalog's `.glb`) follows of how the game draws it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Seen {
    /// Cut out by its picture's alpha: leaves, hair, a web.
    pub cut: bool,
    /// Never seen itself: it has no colour of its own and does not glow (what only throws a shadow or stops the light).
    pub never: bool,
    /// The layer of [`GROUNDS`] it is drawn with, and how many times it goes across a UV of 1: of a ground that blends
    /// two, the first.
    pub ground: Option<(u32, [f32; 2])>,
    /// The colour its picture is multiplied by (as light: 0.5 is half of it).
    pub tint: Option<[f32; 3]>,
}

/// What is seen of each material of `model`, in the model's order; a material that doesn't read is drawn whole.
///
/// Four of its options and three of its parameters tell it. Their hashes are here, so the file of the names is not
/// needed.
#[must_use]
pub fn seen(model: &[u8]) -> Vec<Seen> {
    const ALPHA: (u64, &str) = (0xb8ba_8fcf_6f96_4ed9, "ns_enable_alpha");
    const ALBEDO: (u64, &str) = (0xc840_145d_b626_3994, "ns_enable_albedo");
    const EMISSION: (u64, &str) = (0xaad7_3571_621b_9820, "ns_enable_emission");
    const LAYER: (u64, &str) = (0xcb1f_ab41_7509_a902, "ns_param_texture0_array_index");
    const LAID: (u64, &str) = (0x5e0f_8e35_9deb_7624, "ns_tex_mtx0");
    // (what a colour is for goes with the material's graph. In this one, of plaster and wood with bare stone under them,
    // it is the tint of the first picture, as on Kakariko's pink walls; what the others do with theirs is not known)
    const GRAPH: (u64, &str) = (0x0d8a_1bd2_bf2c_9d42, "ns_expression_evaluate_graph");
    const TINTED: &str = "1967602002";
    const TINT: (u64, &str) = (0xe647_277d_46e8_c1d8, "ns_param_color1");
    let names =
        Names([ALPHA, ALBEDO, EMISSION, LAYER, LAID, GRAPH, TINT].map(|(hash, word)| (hash, word.to_owned())).into());
    let one = |m: &Shading| {
        // (an option a material leaves as the shader has it is not in its list: a colour, no glow, no cut)
        let is = |(_, word): (u64, &str), left: bool| {
            m.options.iter().find(|(name, _)| name == word).map_or(left, |(_, value)| value == "true")
        };
        let value = |(_, word): (u64, &str)| m.params.iter().find(|(name, _)| name == word).map(|(_, v)| *v);
        let layer = match value(LAYER) {
            Some(Param::Int(n)) => u32::try_from(n).ok(),
            Some(Param::UInt(n)) => Some(n),
            _ => None,
        };
        let times = match value(LAID) {
            Some(Param::Texture(_, [x, y, ..])) if x.is_finite() && y.is_finite() => [x, y],
            _ => [1.0, 1.0],
        };
        let ground = layer.filter(|_| m.pictures.iter().any(|(_, name)| name == GROUNDS)).map(|n| (n, times));
        let tinted = m.options.iter().any(|(name, value)| name == GRAPH.1 && value == TINTED);
        let tint = match value(TINT).filter(|_| tinted) {
            Some(Param::Float4([r, g, b, _])) if [r, g, b].iter().all(|c| (0.0..=1.0).contains(c)) => Some([r, g, b]),
            _ => None,
        };
        let tint = tint.filter(|t| *t != [1.0; 3]);
        Seen { cut: is(ALPHA, false), never: !is(ALBEDO, true) && !is(EMISSION, false), ground, tint }
    };
    let each = read(model, &names).unwrap_or_default();
    each.iter().map(|(_, m)| m.as_ref().map(one).unwrap_or_default()).collect()
}

/// Test helpers: a model with a material, and the file of the names, laid out by hand (the `testkit` feature gives them
/// to other crates' tests).
#[cfg(any(test, feature = "testkit"))]
pub mod make {
    use super::*;
    use crate::bin::{put_u16, put_u32, put_u64};

    /// Room for something of `n` bytes at the end of `b`, 8-aligned: where it is.
    pub(super) fn room(b: &mut Vec<u8>, n: usize) -> usize {
        let at = b.len().next_multiple_of(8);
        b.resize(at + n, 0);
        at
    }

    pub(super) fn text(b: &mut Vec<u8>, s: &str) -> u64 {
        let at = room(b, 2);
        put_u16(b, at, s.len() as u16);
        b.extend(s.as_bytes());
        b.push(0);
        at as u64
    }

    pub(super) fn pointer(b: &mut Vec<u8>, at: usize, s: &str) {
        let p = text(b, s);
        put_u64(b, at, p);
    }

    pub(super) fn dictionary(b: &mut Vec<u8>, entries: &[u64]) -> u64 {
        let at = room(b, 0x18 + 0x10 * entries.len());
        put_u32(b, at + 4, entries.len() as u32);
        for (i, &e) in entries.iter().enumerate() {
            put_u64(b, at + 0x20 + 0x10 * i, e);
        }
        at as u64
    }

    /// The made-up file of the names: the hash 1 `wet`, 2 `cull`, 3 `glow_color`, 4 `strength`.
    #[must_use]
    pub fn names() -> Vec<u8> {
        let mut b = vec![0u8; 0xD0];
        b[..4].copy_from_slice(b"FRES");
        let words: Vec<u64> = ["wet", "cull", "glow_color", "strength"].iter().map(|w| text(&mut b, w)).collect();
        let hashes = room(&mut b, 32);
        (0..4).for_each(|i| put_u64(&mut b, hashes + 8 * i, i as u64 + 1));
        put_u64(&mut b, 0xB8, hashes as u64);
        let words = dictionary(&mut b, &words);
        put_u64(&mut b, 0xC0, words);
        b
    }

    /// [`model`], its material with these options alone: each one's hash, on or off.
    #[must_use]
    pub fn with_switches(switches: &[(u64, bool)]) -> Vec<u8> {
        let mut b = model();
        let options = dictionary(&mut b, &switches.iter().map(|s| s.0).collect::<Vec<_>>());
        put_u64(&mut b, SHADER + 0x40, options);
        let bits = room(&mut b, 8);
        put_u64(&mut b, bits, switches.iter().enumerate().map(|(i, s)| u64::from(s.1) << i).sum());
        put_u64(&mut b, PART + 0x28, bits as u64);
        put_u64(&mut b, PART + 0x38, 0);
        put_u16(&mut b, PART + 0x46, switches.len() as u16);
        put_u16(&mut b, PART + 0x48, switches.len() as u16);
        b
    }

    /// [`model`], its material a ground: the layer `layer` of [`GROUNDS`], laid `times` across.
    #[must_use]
    pub fn with_ground(layer: u32, times: [f32; 2]) -> Vec<u8> {
        let mut b = model();
        let textures = r64(&b, MATERIAL as u64 + 0x20) as usize;
        pointer(&mut b, textures, GROUNDS);
        let params = room(&mut b, 2 * PARAM_SIZE as usize);
        for (i, (hash, offset, ty)) in
            [(0xcb1f_ab41_7509_a902, 0u16, 4u8), (0x5e0f_8e35_9deb_7624, 4, 30)].into_iter().enumerate()
        {
            let p = params + i * PARAM_SIZE as usize;
            put_u64(&mut b, p + 0x08, hash);
            put_u16(&mut b, p + 0x10, offset);
            b[p + 0x12] = ty;
        }
        put_u64(&mut b, SHADER + 0x20, params as u64);
        put_u16(&mut b, SHADER + 0x4A, 2);
        put_u16(&mut b, SHADER + 0x4C, 28);
        let values = room(&mut b, 28);
        put_u32(&mut b, values, layer);
        (0..2).for_each(|i| put_u32(&mut b, values + 8 + 4 * i, times[i].to_bits()));
        put_u64(&mut b, MATERIAL + 0x58, values as u64);
        b
    }

    /// Where the made-up model's material, its shader part and the shader's description are.
    pub(super) const MATERIAL: usize = 0x100;
    pub(super) const PART: usize = 0x200;
    pub(super) const SHADER: usize = 0x280;

    /// A made-up model of one material `Mt_Stone`: the options `wet` (on) and `cull` (`back`), out of the three of the
    /// shader; the parameters `glow_color`, `strength` and one of a type not known; the picture `Stone_Alb` in `_a0`.
    #[must_use]
    pub fn model() -> Vec<u8> {
        let mut b = vec![0u8; 0x300];
        b[..4].copy_from_slice(b"FRES");
        put_u64(&mut b, 0x28, 0x80);
        put_u64(&mut b, 0x80 + 0x38, MATERIAL as u64);
        put_u16(&mut b, 0x80 + 0x6C, 1);
        pointer(&mut b, MATERIAL + 0x08, "Mt_Stone");
        put_u64(&mut b, MATERIAL + 0x10, PART as u64);
        let textures = room(&mut b, 8);
        pointer(&mut b, textures, "Stone_Alb");
        put_u64(&mut b, MATERIAL + 0x20, textures as u64);
        let slot = text(&mut b, "_a0");
        let slots = dictionary(&mut b, &[slot]);
        put_u64(&mut b, MATERIAL + 0x38, slots);
        b[MATERIAL + 0xA2] = 1;

        put_u64(&mut b, PART, SHADER as u64);
        pointer(&mut b, SHADER, "Model");
        pointer(&mut b, SHADER + 0x08, "model");
        // (the shader's options: one this material does not set, cull, wet)
        let options = dictionary(&mut b, &[0xABC, 2, 1]);
        put_u64(&mut b, SHADER + 0x40, options);
        let bits = room(&mut b, 8);
        put_u64(&mut b, bits, 1);
        put_u64(&mut b, PART + 0x28, bits as u64);
        let others = room(&mut b, 8);
        pointer(&mut b, others, "back");
        put_u64(&mut b, PART + 0x30, others as u64);
        let order = room(&mut b, 4);
        put_u16(&mut b, order, 2);
        put_u16(&mut b, order + 2, 1);
        put_u64(&mut b, PART + 0x38, order as u64);
        put_u16(&mut b, PART + 0x46, 1);
        put_u16(&mut b, PART + 0x48, 2);

        let params = room(&mut b, 3 * PARAM_SIZE as usize);
        for (i, (hash, offset, ty)) in [(3u64, 0u16, 15u8), (4, 16, 12), (0xDEF, 20, 77)].into_iter().enumerate() {
            let p = params + i * PARAM_SIZE as usize;
            put_u64(&mut b, p + 0x08, hash);
            put_u16(&mut b, p + 0x10, offset);
            b[p + 0x12] = ty;
        }
        put_u64(&mut b, SHADER + 0x20, params as u64);
        put_u16(&mut b, SHADER + 0x4A, 3);
        put_u16(&mut b, SHADER + 0x4C, 20);
        let values = room(&mut b, 20);
        for (i, v) in [1.0f32, 0.5, 0.25, 1.0, 3.0].into_iter().enumerate() {
            put_u32(&mut b, values + 4 * i, v.to_bits());
        }
        put_u64(&mut b, MATERIAL + 0x58, values as u64);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::make::*;
    use super::*;
    use crate::bin::{put_u16, put_u64};

    #[test]
    fn a_material_reads_with_its_settings_by_name() {
        let names = Names::read(&names()).expect("the names");
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let want = Shading {
            name: "Mt_Stone".to_owned(),
            shader: Some(pair("Model", "model")),
            options: vec![pair("wet", "true"), pair("cull", "back")],
            params: vec![
                ("glow_color".to_owned(), Param::Float4([1.0, 0.5, 0.25, 1.0])),
                ("strength".to_owned(), Param::Float(3.0)),
                ("#0000000000000def".to_owned(), Param::Other(77)),
            ],
            pictures: vec![pair("_a0", "Stone_Alb")],
        };
        assert_eq!(read(&model(), &names), Ok(vec![("Mt_Stone".to_owned(), Ok(want))]));
    }

    #[test]
    fn leaves_are_cut_out_and_what_only_throws_a_shadow_is_never_seen() {
        let (alpha, albedo, emission) = (0xb8ba_8fcf_6f96_4ed9, 0xc840_145d_b626_3994, 0xaad7_3571_621b_9820);
        let of = |switches: &[(u64, bool)]| seen(&with_switches(switches));
        let is = |cut, never| vec![Seen { cut, never, ..Seen::default() }];
        assert_eq!(of(&[(0xABC, true)]), is(false, false), "an option left out is as the shader has it");
        assert_eq!(of(&[(alpha, true), (0xABC, false)]), is(true, false));
        assert_eq!(of(&[(alpha, true), (albedo, false)]), is(true, true));
        assert_eq!(of(&[(albedo, false), (emission, true)]), is(false, false), "it glows");
        assert_eq!(seen(b"no model"), []);
    }

    #[test]
    fn a_ground_is_drawn_with_the_layer_its_parameters_name() {
        let ground = |b: &[u8]| seen(b)[0].ground;
        let mut b = with_ground(29, [3.0, 2.0]);
        assert_eq!(ground(&b), Some((29, [3.0, 2.0])));
        assert_eq!(ground(&with_ground(u32::MAX, [1.0, 1.0])), None, "no layer has a number below 0");
        // (the same parameters in a material with a picture of its own say nothing)
        let textures = r64(&b, MATERIAL as u64 + 0x20) as usize;
        pointer(&mut b, textures, "Stone_Alb");
        assert_eq!(ground(&b), None);
    }

    #[test]
    fn a_colour_is_a_tint_only_in_the_graph_it_is_known_of() {
        let tinted = |graph: &str, tint: [f32; 4]| {
            let mut b = model();
            // (its options wet and cull are the graph and one not known, its first parameter the tint)
            let options = dictionary(&mut b, &[0xABC, 0x0d8a_1bd2_bf2c_9d42, 1]);
            put_u64(&mut b, SHADER + 0x40, options);
            let others = r64(&b, PART as u64 + 0x30) as usize;
            pointer(&mut b, others, graph);
            let params = r64(&b, SHADER as u64 + 0x20) as usize;
            put_u64(&mut b, params + 0x08, 0xe647_277d_46e8_c1d8);
            let values = r64(&b, MATERIAL as u64 + 0x58) as usize;
            (0..4).for_each(|i| crate::bin::put_u32(&mut b, values + 4 * i, tint[i].to_bits()));
            seen(&b)[0].tint
        };
        assert_eq!(tinted("1967602002", [1.0, 0.65, 0.65, 1.0]), Some([1.0, 0.65, 0.65]));
        assert_eq!(tinted("2178063321", [1.0, 0.65, 0.65, 1.0]), None, "another graph");
        assert_eq!(tinted("1967602002", [1.0; 4]), None, "no tint");
        assert_eq!(tinted("1967602002", [f32::NAN, 0.5, 0.5, 1.0]), None);
    }

    #[test]
    fn a_material_with_no_shader_or_a_file_with_no_model_still_reads() {
        let mut b = model();
        put_u64(&mut b, MATERIAL + 0x10, 0);
        let bare = |b: &[u8]| read(b, &Names::default()).expect("it reads").remove(0).1.expect("the material");
        let m = bare(&b);
        assert_eq!((m.name.as_str(), &m.shader, m.pictures.len()), ("Mt_Stone", &None, 1));
        // (pictures of slots with no name are told apart by their place)
        put_u64(&mut b, MATERIAL + 0x38, 0);
        assert_eq!(bare(&b).pictures, [("#0".to_owned(), "Stone_Alb".to_owned())]);
        put_u64(&mut b, 0x28, 0);
        assert_eq!(read(&b, &Names::default()), Ok(vec![]));
    }

    #[test]
    fn settings_that_do_not_go_together_are_refused() {
        let first = |b: &[u8]| read(b, &Names::default()).expect("its list").remove(0).1;
        let mut b = model();
        // (three options, two values, and nothing that says which)
        put_u64(&mut b, PART + 0x38, 0);
        assert_eq!(first(&b), Err(MaterialError::Options("Mt_Stone".to_owned())));
        let mut b = model();
        put_u16(&mut b, SHADER + 0x4C, 18);
        assert_eq!(first(&b), Err(MaterialError::PastEnd), "a value past the values");
        assert_eq!(read(b"none", &Names::default()), Err(MaterialError::Model));
        assert!(matches!(Names::read(b"none"), Err(MaterialError::Names)));
    }

    #[test]
    fn a_bad_material_is_named_with_its_reason_and_the_others_read() {
        let mut b = model();
        let two = room(&mut b, 2 * FMAT_SIZE as usize);
        (0..2).for_each(|i| b.copy_within(MATERIAL..MATERIAL + FMAT_SIZE as usize, two + i * FMAT_SIZE as usize));
        put_u64(&mut b, 0x80 + 0x38, two as u64);
        put_u16(&mut b, 0x80 + 0x6C, 2);
        let states = |b: &[u8]| -> Vec<(String, bool)> {
            read(b, &Names::default()).expect("its list").into_iter().map(|(name, m)| (name, m.is_ok())).collect()
        };
        put_u64(&mut b, two + 0x10, u64::MAX);
        assert_eq!(states(&b), [("Mt_Stone".to_owned(), false), ("Mt_Stone".to_owned(), true)]);
        put_u64(&mut b, two + 0x08, u64::MAX);
        assert_eq!(states(&b), [("#0".to_owned(), false), ("Mt_Stone".to_owned(), true)]);
    }

    /// Each 2, 4 and 8 bytes of each made-up file in turn all ones: read or refused, never a panic that would end the
    /// catalog's run.
    #[test]
    fn a_damaged_file_never_ends_the_run() {
        let (whole, words) = (model(), names());
        let good = Names::read(&words).expect("the names");
        for at in (0..whole.len().max(words.len())).step_by(2) {
            for n in [2, 4, 8] {
                let spoil = |b: &[u8]| {
                    let mut b = b.to_vec();
                    let end = (at + n).min(b.len());
                    b[at.min(end)..end].fill(0xFF);
                    b
                };
                let _ = read(&spoil(&whole), &good);
                let _ = Names::read(&spoil(&words));
            }
        }
        for len in 0..whole.len() {
            let _ = read(&whole[..len], &good);
        }
    }

    /// Materials that all name the same long texture 255 times: refused, not made into megabytes.
    #[test]
    fn materials_that_name_the_same_bytes_over_and_over_are_refused() {
        let mut b = model();
        put_u64(&mut b, MATERIAL + 0x10, 0);
        put_u64(&mut b, MATERIAL + 0x38, 0);
        let long = text(&mut b, &"a".repeat(NAME_MAX));
        let list = room(&mut b, 8 * 255);
        (0..255).for_each(|i| put_u64(&mut b, list + 8 * i, long));
        put_u64(&mut b, MATERIAL + 0x20, list as u64);
        b[MATERIAL + 0xA2] = 255;
        let (n, size) = (40, FMAT_SIZE as usize);
        let many = room(&mut b, n * size);
        (0..n).for_each(|i| b.copy_within(MATERIAL..MATERIAL + size, many + i * size));
        put_u64(&mut b, 0x80 + 0x38, many as u64);
        put_u16(&mut b, 0x80 + 0x6C, n as u16);
        let all = read(&b, &Names::default()).expect("its list");
        assert!(all[0].1.is_ok());
        assert_eq!(all.last().map(|m| &m.1), Some(&Err(MaterialError::TooMuch)));
    }
}
