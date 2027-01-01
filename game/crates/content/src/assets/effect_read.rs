//! The game's particle effects read by name, for the asset catalog (`mod catalog`): each effect of an effect file
//! (`Effect/<name>.Nin_Ounce_NVN2.vsetb.byml.zs`), its emitters, and the pictures each draws with. Read on the player's
//! PC from their own game: names only, no picture and no shader.
//!
//! **The file.** A BYML: `Esets` (its effects' names), `Textures` (each picture's name and GUID; not in every file) and
//! `PtclBin`, one aligned binary, up to tens of megabytes. That binary (little-endian; a pointer is a u64 from its
//! start, a list a pointer and a u32 count):
//! - Header: `"BFFH"`, the data's start `d` (u32) at +0x0C.
//! - `d` +0x30: the effects (0x68 bytes each; the size itself is after the count): +0x00 name, +0x08 the list of its
//!   emitters, as pointers.
//! - An emitter: +0x00 name, +0x48 the list of its renderers, as pointers.
//! - A renderer: +0x20 its kind (`Vfx2ParticleRenderer`, `LightRenderer`...), +0x50 the slots of its pictures (a name
//!   each) and +0x58 the pictures (a string each, the GUID in decimal), how many at +0x68.
//! - Every name ends with a NUL.
//!
//! What an effect is played by is in the game's effect links (`ELink2`), not here.

use std::collections::{HashMap, HashSet};

use super::bfres::{NAME_MAX, r32, r64};
use crate::byml::{Document, Node};

const EFFECT_SIZE: u64 = 0x68;
const EMITTER_SIZE: u64 = 0xA0;
const RENDERER_SIZE: u64 = 0x90;

/// One effect of a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effect {
    /// Its name, as `gfx.particles` takes it.
    pub name: String,
    /// Its emitters, in the file's order.
    pub emitters: Vec<Emitter>,
}

/// One part of an effect: what it makes and draws.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Emitter {
    /// Its name.
    pub name: String,
    /// What draws its particles, by the game's word for it (`Vfx2ParticleRenderer`, `LightRenderer`...).
    pub renderers: Vec<String>,
    /// The pictures it draws with, each once, in their slots' order: a name of `Tex/`, or `#` and the GUID of one the
    /// file does not name.
    pub pictures: Vec<String>,
}

/// Why an effect file could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EffectError {
    /// Not a BYML, or a damaged one.
    #[error("not an effect file: {0}")]
    Byml(#[from] crate::byml::BymlError),
    /// A BYML with no effects in it, or effects laid out in another way.
    #[error("not an effect file this reads: {0}")]
    Layout(&'static str),
    /// A part of it lies past its end.
    #[error("a part of the effects lies past the file's end")]
    PastEnd,
    /// Its parts name the same bytes over and over.
    #[error("its effects name more than the file has room for")]
    TooMuch,
}

/// Each effect of a file by its name (`#` and its place for one whose name doesn't read), or why it could not be read.
pub type Each = Vec<(String, Result<Effect, EffectError>)>;

/// The effects' binary, and how much more may be read of it.
struct Bin<'a> {
    b: &'a [u8],
    /// Bytes of names and lists left: a damaged file may have each part name the same bytes, thousands of times over, so
    /// what is made of them all together is no more than the file's own size.
    left: u64,
}

impl Bin<'_> {
    fn fits(&self, at: u64, n: u64) -> Result<(), EffectError> {
        let len = self.b.len() as u64;
        if at <= len && len - at >= n { Ok(()) } else { Err(EffectError::PastEnd) }
    }

    fn take(&mut self, n: u64) -> Result<(), EffectError> {
        self.left = self.left.checked_sub(n).ok_or(EffectError::TooMuch)?;
        Ok(())
    }

    /// The name the pointer at `at` gives.
    fn name(&mut self, at: u64) -> Result<String, EffectError> {
        self.fits(at, 8)?;
        let p = r64(self.b, at);
        self.fits(p, 1)?;
        // (a name is short: no search over the whole file for the end of one that has none)
        let rest = &self.b[p as usize..];
        let rest = &rest[..rest.len().min(NAME_MAX + 1)];
        let len = rest.iter().position(|&c| c == 0).ok_or(EffectError::Layout("a name with no end"))?;
        self.take(len as u64 + 1)?;
        Ok(crate::bin::lossy(&rest[..len]))
    }

    /// The pointers of the list at `at`, each to something of `size` bytes.
    fn pointers(&mut self, at: u64, size: u64) -> Result<Vec<u64>, EffectError> {
        self.fits(at, 12)?;
        let (list, n) = (r64(self.b, at), u64::from(r32(self.b, at + 8)));
        self.fits(list, 8 * n)?;
        self.take(8 * n)?;
        let each: Vec<u64> = (0..n).map(|i| r64(self.b, list + 8 * i)).collect();
        each.iter().try_for_each(|&p| self.fits(p, size))?;
        Ok(each)
    }

    fn emitter(&mut self, at: u64, named: &HashMap<u64, &str>) -> Result<Emitter, EffectError> {
        let mut out = Emitter { name: self.name(at)?, ..Emitter::default() };
        let mut seen = HashSet::new();
        for r in self.pointers(at + 0x48, RENDERER_SIZE)? {
            out.renderers.push(self.name(r + 0x20)?);
            let (pictures, n) = (r64(self.b, r + 0x58), u64::from(r32(self.b, r + 0x68)));
            self.fits(pictures, 8 * n)?;
            for i in 0..n {
                let guid = self.name(pictures + 8 * i)?;
                let name = match guid.parse().ok().and_then(|g: u64| named.get(&g)) {
                    Some(&name) => {
                        self.take(name.len() as u64)?;
                        name.to_owned()
                    }
                    None => format!("#{guid}"),
                };
                if seen.insert(name.clone()) {
                    out.pictures.push(name);
                }
            }
        }
        Ok(out)
    }
}

/// The effects of `file`, an effect file as it is unpacked, in its order. A bad one takes no other with it.
pub fn read(file: &[u8]) -> Result<Each, EffectError> {
    let (doc, lent) = Document::read_around(file)?;
    let root = doc.root.as_ref();
    let get = |key: &str| root.and_then(|r| r.get(key));
    let Some(&Node::UInt(at)) = get("PtclBin") else { return Err(EffectError::Layout("it has no PtclBin")) };
    let b = *lent.get(at as usize).ok_or(EffectError::Layout("its PtclBin is no binary"))?;
    let mut named = HashMap::new();
    for t in get("Textures").and_then(Node::as_array).into_iter().flatten() {
        if let (Some(Node::UInt64(guid)), Some(name)) = (t.get("guid"), t.get("name").and_then(Node::text)) {
            named.insert(*guid, name);
        }
    }
    if !b.starts_with(b"BFFH") {
        return Err(EffectError::Layout("its PtclBin is of another kind"));
    }
    let data = u64::from(r32(b, 0x0C));
    let mut bin = Bin { b, left: b.len() as u64 };
    bin.fits(data, 0x40)?;
    let (list, n, size) = (r64(b, data + 0x30), u64::from(r32(b, data + 0x38)), u64::from(r32(b, data + 0x3C)));
    if n > 0 && size != EFFECT_SIZE {
        return Err(EffectError::Layout("its effects are of another size"));
    }
    bin.fits(list, EFFECT_SIZE * n)?;
    let mut effects = Vec::new();
    for (i, at) in (0..n).map(|i| (i, list + EFFECT_SIZE * i)) {
        let read = bin.name(at);
        let name = read.clone().unwrap_or_else(|_| format!("#{i}"));
        let read = read.and_then(|name| {
            let emitters = bin.pointers(at + 0x08, EMITTER_SIZE)?;
            let emitters = emitters.into_iter().map(|e| bin.emitter(e, &named)).collect::<Result<_, _>>()?;
            Ok(Effect { name, emitters })
        });
        effects.push((name, read));
    }
    Ok(effects)
}

/// Test helpers: an effect file laid out by hand (the `testkit` feature gives them to other crates' tests).
#[cfg(any(test, feature = "testkit"))]
pub mod make {
    use super::*;
    use crate::bin::{put_u32, put_u64};
    use crate::byml::{Dict, kind};

    /// Where the made-up binary's first effect, emitter and renderer are.
    pub(super) const EFFECTS: usize = 0x80;
    pub(super) const EMITTER: usize = 0x200;
    pub(super) const RENDERER: usize = 0x300;
    const FREE: usize = 0x400;

    /// The made-up effects' binary: `Fx_Spark` of one emitter that draws `guids`, and `Fx_None` with no emitter.
    #[must_use]
    pub fn effects(guids: &[&str]) -> Vec<u8> {
        let mut b = vec![0u8; FREE];
        b[..4].copy_from_slice(b"BFFH");
        put_u32(&mut b, 0x0C, 0x10);
        let text = |b: &mut Vec<u8>, at: usize, s: &str| {
            let p = b.len() as u64;
            b.extend(s.as_bytes());
            b.push(0);
            put_u64(b, at, p);
        };
        let list = |b: &mut Vec<u8>, at: usize, p: usize, n: usize| {
            put_u64(b, at, p as u64);
            put_u32(b, at + 8, n as u32);
        };
        list(&mut b, 0x40, EFFECTS, 2);
        put_u32(&mut b, 0x4C, EFFECT_SIZE as u32);
        text(&mut b, EFFECTS, "Fx_Spark");
        text(&mut b, EFFECTS + EFFECT_SIZE as usize, "Fx_None");
        text(&mut b, EMITTER, "Glow");
        text(&mut b, RENDERER + 0x20, "Vfx2ParticleRenderer");
        // (the pointers: the effect's emitter, the emitter's renderer, the renderer's pictures)
        let at = b.len().next_multiple_of(8);
        b.resize(at + 16 + 8 * guids.len(), 0);
        put_u64(&mut b, at, EMITTER as u64);
        put_u64(&mut b, at + 8, RENDERER as u64);
        list(&mut b, EFFECTS + 8, at, 1);
        list(&mut b, EMITTER + 0x48, at + 8, 1);
        put_u64(&mut b, RENDERER + 0x58, at as u64 + 16);
        put_u32(&mut b, RENDERER + 0x68, guids.len() as u32);
        for (i, guid) in guids.iter().enumerate() {
            text(&mut b, at + 16 + 8 * i, guid);
        }
        b
    }

    /// An effect file of `bin`, which names the picture 7 `Soft_Glow` and 8 `Star`.
    #[must_use]
    pub fn file(bin: &[u8]) -> Vec<u8> {
        let picture = |guid: u64, name: &str| {
            let mut t = Dict::new();
            t.insert("guid", Node::UInt64(guid));
            t.insert("name", Node::string(name));
            Node::Dict(t)
        };
        let mut root = Dict::new();
        root.insert("PtclBin", Node::Null);
        root.insert("Textures", Node::Array(vec![picture(7, "Soft_Glow"), picture(8, "Star")]));
        let mut b =
            Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().expect("a document");
        // (the binary put in by hand, aligned as the game's is: the writer writes none so)
        let entry = r32(&b, 0x0C) as usize + 4;
        let at = b.len() as u32;
        b[entry + 3] = kind::ALIGNED_BINARY;
        put_u32(&mut b, entry + 4, at);
        b.extend((bin.len() as u32).to_le_bytes());
        b.extend(0x1000u32.to_le_bytes());
        b.extend(bin);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::make::*;
    use super::*;
    use crate::bin::{put_u32, put_u64};
    use crate::byml::Dict;

    #[test]
    fn an_effect_reads_with_its_emitters_and_their_pictures_by_name() {
        let read = read(&file(&effects(&["8", "7", "8", "99"]))).expect("it reads");
        let glow = Emitter {
            name: "Glow".to_owned(),
            renderers: vec!["Vfx2ParticleRenderer".to_owned()],
            pictures: ["Star", "Soft_Glow", "#99"].map(str::to_owned).to_vec(),
        };
        let spark = Effect { name: "Fx_Spark".to_owned(), emitters: vec![glow] };
        let none = Effect { name: "Fx_None".to_owned(), emitters: vec![] };
        assert_eq!(read, [spark, none].map(|e| (e.name.clone(), Ok(e))));
    }

    #[test]
    fn what_is_no_effect_file_is_refused_with_its_reason() {
        assert!(matches!(read(b"none"), Err(EffectError::Byml(_))));
        let empty = Document { big_endian: false, version: 7, root: Some(Node::Dict(Dict::new())) };
        let empty = read(&empty.write().expect("a document"));
        assert_eq!(empty, Err(EffectError::Layout("it has no PtclBin")));
        assert_eq!(read(&file(b"FRES....")), Err(EffectError::Layout("its PtclBin is of another kind")));
        let mut other = effects(&["7"]);
        put_u32(&mut other, 0x4C, 0x70);
        assert_eq!(read(&file(&other)), Err(EffectError::Layout("its effects are of another size")));
    }

    /// Each 4 and 8 bytes of the made-up file in turn all ones: read or refused, never a panic that would end the
    /// catalog's run.
    #[test]
    fn a_damaged_effect_file_never_ends_the_run() {
        let whole = file(&effects(&["7", "8"]));
        assert!(read(&whole).is_ok());
        for at in (0..whole.len()).step_by(4) {
            for n in [4, 8] {
                let mut b = whole.clone();
                let end = (at + n).min(b.len());
                b[at..end].fill(0xFF);
                let _ = read(&b);
            }
        }
        for len in 0..whole.len() {
            let _ = read(&whole[..len]);
        }
    }

    #[test]
    fn a_bad_effect_is_named_with_its_reason_and_the_others_read() {
        let states = |b: &[u8]| -> Vec<(String, bool)> {
            read(&file(b)).expect("its list").into_iter().map(|(name, e)| (name, e.is_ok())).collect()
        };
        let mut b = effects(&["7"]);
        put_u64(&mut b, EMITTER + 0x48, u64::MAX);
        assert_eq!(states(&b), [("Fx_Spark".to_owned(), false), ("Fx_None".to_owned(), true)]);
        put_u64(&mut b, EFFECTS, u64::MAX);
        assert_eq!(states(&b), [("#0".to_owned(), false), ("Fx_None".to_owned(), true)]);
    }

    /// A small file whose effects all name one emitter with a long name: refused, not made into megabytes.
    #[test]
    fn effects_that_name_the_same_bytes_over_and_over_are_refused() {
        let mut b = effects(&["7"]);
        let many = b.len().next_multiple_of(8);
        let long = b.len() as u64;
        b.extend([b'a'; 200]);
        b.resize((many + 256).next_multiple_of(8), 0);
        put_u64(&mut b, EMITTER, long);
        let (list, n) = (b.len() as u64, 1000u32);
        (0..n).for_each(|_| b.extend((EMITTER as u64).to_le_bytes()));
        put_u64(&mut b, EFFECTS + 8, list);
        put_u32(&mut b, EFFECTS + 16, n);
        assert_eq!(read(&file(&b)).expect("its list")[0], ("Fx_Spark".to_owned(), Err(EffectError::TooMuch)));
    }
}
