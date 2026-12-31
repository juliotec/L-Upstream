//! The button prompts of other controllers: what every game's take. A game's button-icon font, or the pictures it draws its
//! buttons from, are redrawn with each controller face's icons, from Kenney's Input Prompts (CC0,
//! `third_party/kenney_input`). What else of its files shows buttons (textures, layouts) is the game's own, in its package's
//! `prompts/` (the `game-prompts` crate), and is made with what is here: the faces and their icons, the controllers' pictures
//! ([`controllers`]) and the lines on them ([`lines`]), the formats, the cache.
//!
//! The outputs go in the game folder's `prompts/`, and `host/prompts.c` serves them in place of the game's files:
//!
//! - `External.bfotf`: one font with every face's icons ([`glyphs`]);
//! - `pictures.bin` and each face's: the buttons of a game that draws them from pictures ([`pictures`]), and its
//!   picture of the controller ([`guide`]);
//! - `<file>.base`: the game's bytes under what is written over one of its files ([`base`]: the host reads the file itself
//!   from the romfs), and in files of the package's own the runs to write ([`runs`]).
//!
//! A `.bfotf` is an OpenType font behind an 8-byte header and XORed by little-endian words: the header is the magic
//! `0x18029a7f` and the font's size (big-endian), each XORed with the same key as the font.

pub mod base;
pub mod controllers;
pub mod faces;
pub mod glyphs;
pub mod guide;
pub mod icons;
pub mod keys;
pub mod lines;
pub mod pictures;
pub mod runs;

use crate::cache::Cache;
use crate::romfs::Romfs;
use crate::zs::{self, Dictionaries};
use build_base::key::Key;
use build_base::{Error, IoContext, Result, fsx};
use build_core::report::Reporter;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAGIC: u32 = 0x1802_9A7F;

/// A `.bfotf`'s key and its font.
pub fn unwrap(blob: &[u8]) -> Result<(u32, Vec<u8>)> {
    if blob.len() < 8 {
        return Err(Error::format("bfotf", "cut short"));
    }
    let word = |at: usize| u32::from_le_bytes(blob[at..at + 4].try_into().expect("4 bytes"));
    let key = word(0) ^ MAGIC;
    let size = (word(4) ^ key).swap_bytes() as usize;
    let mut body = Vec::with_capacity(blob.len() - 8);
    for w in blob[8..].as_chunks::<4>().0 {
        body.extend_from_slice(&(u32::from_le_bytes(*w) ^ key).to_le_bytes());
    }
    if size > body.len() {
        return Err(Error::format("bfotf", "a font larger than its file"));
    }
    body.truncate(size);
    Ok((key, body))
}

/// A font as a `.bfotf` with `key`.
pub fn wrap(key: u32, otf: &[u8]) -> Vec<u8> {
    let mut otf = otf.to_vec();
    otf.resize(otf.len().next_multiple_of(4), 0);
    let mut out = Vec::with_capacity(otf.len() + 8);
    out.extend_from_slice(&(MAGIC ^ key).to_le_bytes());
    out.extend_from_slice(&((otf.len() as u32).swap_bytes() ^ key).to_le_bytes());
    for w in otf.as_chunks::<4>().0 {
        out.extend_from_slice(&(u32::from_le_bytes(*w) ^ key).to_le_bytes());
    }
    out
}

/// The recipes' versions: raised when the same inputs would make another output ([`crate::cache`]).
const FONT_RECIPE: &str = "prompts font 5"; // (5: the paddles) The Guide's stock stick aliases are in every pack.
/// The PlayStation 5 face's larger marks, for what is drawn with them.
pub const PS5_MARK_RECIPE: &str = "larger face marks 1";

/// A game's button prompts, as its package gives them (`games/<id>/prompts/src/lib.rs`).
#[derive(Clone, Copy, Debug)]
pub enum Prompts {
    /// A game whose texts draw their icons from a font of outlines.
    Font {
        /// That font.
        font: IconFont,
        /// What else of the game's files shows buttons, made once the font is.
        pictures: fn(&mut Making<'_>, &MadeFont) -> Result<()>,
    },
    /// A game that draws its buttons from pictures alone ([`Making::pictures`]).
    Pictures(fn(&mut Making<'_>) -> Result<()>),
}

/// A game's button-icon font.
#[derive(Clone, Copy, Debug)]
pub struct IconFont {
    /// Its path under the romfs (a `.bfotf.zs`).
    pub path: &'static str,
    /// The game's bold font, for the keyboard's word keys (not in the romfs: Kenney's keys).
    pub label: &'static str,
    /// The game's own icons beside the controllers'.
    pub own: glyphs::OwnIcons,
}

/// The font made.
pub struct MadeFont {
    /// Where it is.
    pub path: PathBuf,
    /// What it was made from, for the key of what is made from it.
    pub inputs: String,
    /// Each face's icons' advances: per pad input; the keyboard's per key code.
    pub widths: Vec<Vec<u16>>,
    /// The game's own, unwrapped.
    pub game: Vec<u8>,
    /// Kenney's fonts by file name.
    pub kenney: BTreeMap<String, Vec<u8>>,
}

/// Where the prompts' own inputs are (the repository's, not the game's).
#[derive(Clone, Debug)]
pub struct Sources {
    /// Kenney's Input Prompts fonts (`third_party/kenney_input`).
    pub kenney: PathBuf,
    /// Kenney's keyboard font's folder (`third_party/kenney_input_keyboard`).
    pub kenney_keyboard: PathBuf,
    /// The hand-made pictures, a folder a face (`<faces>/<face>/<picture>.png`).
    pub faces: PathBuf,
}

impl Sources {
    /// The places in a checkout (or a packaged builder's tools) at `root`: the hand-made pictures of the game package
    /// `game` in its `prompts/faces/`.
    pub fn in_checkout(root: &Path, game: &str) -> Sources {
        Sources {
            kenney: root.join("third_party/kenney_input"),
            kenney_keyboard: root.join("third_party/kenney_input_keyboard"),
            faces: root.join("games").join(game).join("prompts/faces"),
        }
    }
}

/// How to make them.
#[derive(Clone, Debug)]
pub struct Options {
    /// A folder to write every picture into as PNG (and the game's textures they go into), to rework one by hand.
    pub dump: Option<PathBuf>,
    /// Workers for the pictures.
    pub jobs: usize,
}

/// What [`make`] did: the parts made now, and those kept.
#[derive(Debug, Default)]
pub struct Made {
    /// Made now.
    pub made: Vec<String>,
    /// Kept from an earlier build (their inputs the same).
    pub kept: Vec<String>,
}

/// One making of a game's prompts: what it reads and where it writes. Each part's outputs are kept while what they are
/// made from stays the same ([`Making::kept`], then [`Making::record`]).
pub struct Making<'a> {
    /// The game's files.
    pub romfs: &'a dyn Romfs,
    /// The repository's.
    pub sources: &'a Sources,
    /// The game folder's `prompts/`.
    pub out: &'a Path,
    /// The parts' stamps.
    pub cache: &'a Cache,
    /// How.
    pub options: &'a Options,
    /// Who is told.
    pub report: &'a Reporter,
    dictionaries: OnceCell<Dictionaries>,
    made: Made,
}

impl Making<'_> {
    /// A `.zs` file of the game's, unpacked.
    pub fn read(&self, rel: &str) -> Result<Vec<u8>> {
        if self.dictionaries.get().is_none() {
            let _ = self.dictionaries.set(Dictionaries::load(self.romfs)?);
        }
        self.dictionaries.get().expect("just set").read(self.romfs, rel)
    }

    /// That file into the key of what is made from it.
    pub fn key(&self, key: &mut Key, rel: &str) -> Result<()> {
        self.cache.key_romfs(key, self.romfs, rel)?;
        if !self.romfs.has(zs::DICTIONARY_PACK) {
            return Ok(());
        }
        self.cache.key_romfs(key, self.romfs, zs::DICTIONARY_PACK)
    }

    /// Whether the outputs of `part` are there as made from `key`. If not, they are to be made now and recorded.
    pub fn kept(&mut self, part: &str, key: &Key) -> Result<bool> {
        let kept = self.options.dump.is_none() && self.cache.fresh(part, key);
        if kept {
            self.made.kept.push(part.to_string());
        } else {
            self.cache.forget(part)?;
        }
        Ok(kept)
    }

    /// `part` was made from `key`, as `outputs`.
    pub fn record(&mut self, part: &str, key: &Key, outputs: &[PathBuf]) -> Result<()> {
        self.cache.record(part, key, outputs)?;
        self.made.made.push(part.to_string());
        Ok(())
    }

    /// The font with every face's icons.
    fn font(&mut self, font: &IconFont) -> Result<MadeFont> {
        const PART: &str = "prompts.font";
        let names = faces::all_faces();
        let mut inputs = Key::new();
        inputs.text("recipe", FONT_RECIPE).text("faces", &names.join(","));
        self.key(&mut inputs, font.path)?;
        let has_label = self.romfs.has(font.label);
        if has_label {
            self.cache.key_romfs(&mut inputs, self.romfs, font.label)?;
        }
        let kenney = kenney_fonts(self.sources, self.cache, &mut inputs)?;
        // Enlarging the PS5 cutouts does not change advances or keyboard glyphs.
        let mut key = inputs.clone();
        key.text("ps5 marks", PS5_MARK_RECIPE);
        let path = self.out.join("External.bfotf");
        let widths_path = self.cache.dir().join("prompts-widths.json");
        let (xor, game) = unwrap(&self.read(font.path)?)?;
        let widths = if self.kept(PART, &key)? {
            let json = std::fs::read(&widths_path).at(&widths_path)?;
            serde_json::from_slice(&json).map_err(|e| Error::format("prompts-widths.json", e.to_string()))?
        } else {
            let label = if has_label { Some(unwrap(&self.read(font.label)?)?.1) } else { None };
            let fonts = glyphs::Fonts { game: &game, label: label.as_deref(), kenney: &kenney, own: font.own };
            let made = glyphs::faces_font(&fonts, &names)?;
            fsx::write_atomic(&path, &wrap(xor, &made.font))?;
            let json = serde_json::to_vec(&made.widths).map_err(|e| Error::format("prompts", e.to_string()))?;
            fsx::write_atomic(&widths_path, &json)?;
            self.record(PART, &key, &[path.clone(), widths_path])?;
            made.widths
        };
        Ok(MadeFont { path, inputs: inputs.hex(), widths, game, kenney })
    }
}

fn kenney_fonts(sources: &Sources, cache: &Cache, key: &mut Key) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    for dir in [&sources.kenney, &sources.kenney_keyboard] {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "otf"))
            .collect();
        paths.sort();
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            cache.key_file(key, &name, &p)?;
            out.insert(name, std::fs::read(&p).at(&p)?);
        }
    }
    Ok(out)
}

/// A game's button prompts in `out` (the game folder's `prompts/`), each part kept while what it is made from stays.
/// Files of an earlier build the game no longer reads are left alone; `host/prompts.c`'s own files beside them too.
pub fn make(
    prompts: &Prompts,
    romfs: &dyn Romfs,
    sources: &Sources,
    out: &Path,
    cache: &Cache,
    options: &Options,
    report: &Reporter,
) -> Result<Made> {
    let dictionaries = OnceCell::new();
    let mut m = Making { romfs, sources, out, cache, options, report, dictionaries, made: Made::default() };
    match prompts {
        Prompts::Font { font, pictures } => {
            let font = m.font(font)?;
            pictures(&mut m, &font)?;
        }
        Prompts::Pictures(pictures) => pictures(&mut m)?,
    }
    Ok(m.made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bfotf_round_trip() {
        let otf = b"OTTO and a font of 24 by".to_vec();
        let blob = wrap(0x1234_5678, &otf);
        assert_eq!(blob.len(), 8 + 24);
        assert_eq!(unwrap(&blob).unwrap(), (0x1234_5678, otf));
    }
}
