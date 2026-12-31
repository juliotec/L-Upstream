//! The game's button prompts for other controllers: its icon font, and its textures and layouts that show buttons, from the
//! player's romfs. `host/prompts.c` serves them in place of the game's files. A module of `game-prompts`, which the builder
//! calls.
//!
//! The outputs, in the game folder's `prompts/`, beside the font (`External.bfotf`):
//!
//! - `<face>/textures.bin`: the blocks to write over the game's texture archive for each Switch button on each pad
//!   input ([`textures`]), and `Common.bntx.base`: the game's bytes under them;
//! - `ring.bin`: where the Talk ring puts each button ([`layout`]), `<face>/hint.bin`: the ocarina hint's spacing for the
//!   face's icons, and `Common.blarc.base`: the layouts' bytes under both;
//! - `guides.bin`, `<face>/guide.bin`: the controls page's rows and the face's picture ([`system`]).

pub mod guides;
pub mod layout;
pub mod notes;
pub mod parts;
mod system;
pub mod textures;

use build_assets::prompts::{IconFont, MadeFont, Making, PS5_MARK_RECIPE, Prompts, base, controllers, faces, runs};
use build_assets::texture::{self, Texture};
use build_base::key::{Key, sha1_hex};
use build_base::{IoContext, Result, fsx};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What the builder makes.
pub const PROMPTS: Prompts = Prompts::Font { font: FONT, pictures };

/// The font every text's button icons are in.
const FONT: IconFont = IconFont {
    path: "Font2/Scalable/External.Nin_Ounce_NVN2.bfotf.zs",
    label: "Font2/Scalable/ClarimoUDPE-DemiBold.Nin_Ounce_NVN2.bfotf.zs",
    own: notes::icons,
};

/// The recipes' versions: raised when the same inputs would make another output (`build_assets::cache`).
const TEXTURES_RECIPE: &str = "prompts textures 9"; // (9: the paddles; 8: the notes the game's size; 7: no round shadow for L and R; 4: the N64's A)
const LAYOUT_RECIPE: &str = "prompts layouts 7"; // (7: the staff's notes' parts; 5: the System Guide outputs)

/// The game's texture archive, unpacked once a part needs it.
#[derive(Default)]
struct Archive(OnceCell<Vec<u8>>);

impl Archive {
    fn read(&self, m: &Making<'_>) -> Result<&[u8]> {
        if self.0.get().is_none() {
            let _ = self.0.set(m.read(textures::TEXTURES)?);
        }
        Ok(self.0.get().expect("just set"))
    }
}

/// The textures of the archive `bntx`, by name; why not when it is not the one known.
fn known_textures(bntx: &[u8]) -> std::result::Result<HashMap<String, Texture>, String> {
    let textures = texture::bntx_textures(bntx).map_err(|e| e.to_string())?.into_iter().collect();
    match textures::unknown(&textures) {
        Some(why) => Err(why),
        None => Ok(textures),
    }
}

/// The layouts' places, then each face's textures.
fn pictures(m: &mut Making<'_>, font: &MadeFont) -> Result<()> {
    let archive = Archive::default();
    let guides = m.out.join("guides.bin");
    layouts(m, font, &archive, &guides)?;
    if face_textures(m, font, &archive)? {
        textures_base(m, &archive, &guides)?;
    }
    Ok(())
}

/// The Talk ring's places, the staff's notes' parts, the ocarina hint's spacing and the controls page (`guides`), and the
/// layouts' bytes under them.
fn layouts(m: &mut Making<'_>, font: &MadeFont, archive: &Archive, guides: &Path) -> Result<()> {
    const PART: &str = "prompts.layouts";
    let mut key = Key::new();
    key.text("recipe", LAYOUT_RECIPE);
    m.key(&mut key, layout::LAYOUTS)?;
    key.text("font", &font.inputs);
    m.key(&mut key, textures::TEXTURES)?;
    // (an earlier layout's copies of the game's files: the host reads them from the romfs now)
    fsx::remove_file(&m.out.join("Common.blarc"))?;
    fsx::remove_file(&m.out.join("Common.bntx"))?;
    if m.kept(PART, &key)? {
        return Ok(());
    }
    let blarc = m.read(layout::LAYOUTS)?;
    let hint = layout::hint_panes(&blarc);
    let ring = layout::ring_entries(&blarc);
    if ring.is_none() {
        m.report.warn("prompts_ring", "The Talk ring keeps the Switch's places: its layout is not the one known.");
    }
    let notes = layout::note_entries(&blarc);
    if notes.is_none() {
        m.report.warn(
            "prompts_notes",
            "The staff's notes keep the shapes of the Switch's buttons round them: their layout is not the one known.",
        );
    }
    // (one file for both)
    let ring: Vec<_> = ring.into_iter().chain(notes).flatten().collect();
    let mut outputs = Vec::new();
    let mut guide = None;
    if let Some(page) = system::guide(&blarc) {
        let archive = archive.read(m)?;
        if let Ok(textures) = known_textures(archive)
            && let Some(textures) = system::GuideTextures::read(&textures, archive.len())
        {
            fsx::write_atomic(guides, &page.bin(&textures))?;
            outputs.push(guides.to_path_buf());
            guide = Some(page);
        }
    }
    if guide.is_none() {
        fsx::remove_file(guides)?;
    }
    let blarc_path = m.out.join("Common.blarc.base");
    if !ring.is_empty() || hint.is_some() || guide.is_some() {
        // The header finds a candidate, and the tail distinguishes a fully unpacked copy.
        let mut ranges = vec![(0, 32)];
        if let Some(tail) = blarc.len().checked_sub(base::SAMPLE) {
            ranges.push((tail, base::SAMPLE));
        }
        for e in &ring {
            ranges.extend(e.runs.iter().map(|(o, d)| (*o, d.len())));
        }
        ranges.extend(hint.iter().flatten().map(|(at, _, _)| (*at, 4)));
        ranges.extend(guide.iter().flat_map(system::Guide::ranges));
        fsx::write_atomic(&blarc_path, &base::base(&blarc, &ranges, &[]))?;
        outputs.push(blarc_path);
    } else {
        fsx::remove_file(&blarc_path)?;
    }
    let ring_path = m.out.join("ring.bin");
    if ring.is_empty() {
        fsx::remove_file(&ring_path)?;
    } else {
        fsx::write_atomic(&ring_path, &layout::ring_bin(&ring))?;
        outputs.push(ring_path);
    }
    if hint.is_none() {
        m.report.warn("prompts_hint", "The ocarina's hint keeps the game's spacing: its layout is not the one known.");
    }
    for (face, widths) in faces::all_faces().into_iter().zip(&font.widths) {
        let folder = m.out.join(face);
        for (name, bin) in [
            ("hint.bin", hint.as_ref().map(|panes| layout::hint_bin(widths, panes))),
            ("guide.bin", guide.as_ref().and_then(|_| system::face_bin(face))),
        ] {
            let path = folder.join(name);
            match bin {
                Some(bin) => {
                    fsx::write_atomic(&path, &bin)?;
                    outputs.push(path);
                }
                None => fsx::remove_file(&path)?,
            }
        }
    }
    m.record(PART, &key, &outputs)
}

/// The key every part of the textures begins with.
fn textures_key(m: &Making<'_>) -> Result<Key> {
    let mut key = Key::new();
    key.text("recipe", TEXTURES_RECIPE);
    m.key(&mut key, textures::TEXTURES)?;
    Ok(key)
}

/// Each face's `textures.bin`, kept by its own inputs. False when the archive is not the one known: the game's own icons
/// stay.
fn face_textures(m: &mut Making<'_>, font: &MadeFont, archive: &Archive) -> Result<bool> {
    let common = textures_key(m)?;
    let mut todo = Vec::new();
    for face in faces::all_faces() {
        let mut key = common.clone();
        key.text("face", face);
        if face == "ps5" {
            key.text("ps5 marks", PS5_MARK_RECIPE);
        }
        m.key(&mut key, FONT.path)?;
        let kenney = |name: &str| font.kenney.get(name).map(|b| sha1_hex(b)).unwrap_or_default();
        if face == "keyboard" {
            key.text("font", &font.inputs);
        } else {
            if let Some(f) = faces::face(face) {
                key.text("kenney", &kenney(f.font));
            }
            key.text("paddles", &kenney(faces::PADDLE_FONT));
        }
        if let Some(drawing) = controllers::png(face) {
            key.text("controller", &sha1_hex(drawing));
        }
        m.cache.key_tree(&mut key, "hand", &m.sources.faces.join(face), ".png")?;
        let part = format!("prompts.textures.{face}");
        if !m.kept(&part, &key)? {
            todo.push((face, key, part));
        }
    }
    if todo.is_empty() {
        return Ok(true);
    }
    let bntx = archive.read(m)?;
    let textures = match known_textures(bntx) {
        Ok(textures) => textures,
        Err(why) => {
            m.report.warn(
                "prompts_textures",
                format!("The button prompts keep the game's own icons: its textures are not the ones known ({why})."),
            );
            for (face, _, _) in &todo {
                fsx::remove_file(&m.out.join(face).join("textures.bin"))?;
            }
            m.cache.forget(BASE_PART)?;
            fsx::remove_file(&m.out.join(BASE))?;
            return Ok(false);
        }
    };
    let keyboard = if todo.iter().any(|(face, _, _)| *face == "keyboard") {
        build_assets::prompts::unwrap(&std::fs::read(&font.path).at(&font.path)?)?.1
    } else {
        Vec::new()
    };
    let of = Faces { bntx, textures: &textures, font, keyboard: &keyboard };
    let (out, hand, options, report) = (m.out, &m.sources.faces, m.options, m.report);
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<Result<()>>>> = todo.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..options.jobs.clamp(1, todo.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some((face, _, _)) = todo.get(i) else { break };
                    let made = of.file(face, hand, out, options.dump.as_deref(), &|l| report.log(l));
                    *results[i].lock().unwrap_or_else(|p| p.into_inner()) = Some(made);
                }
            });
        }
    });
    for ((face, key, part), result) in todo.iter().zip(results) {
        result.into_inner().unwrap_or_else(|p| p.into_inner()).unwrap_or(Ok(()))?;
        m.record(part, key, &[m.out.join(face).join("textures.bin")])?;
    }
    Ok(true)
}

/// The game's bytes under every face's runs, and its part's name.
const BASE: &str = "Common.bntx.base";
const BASE_PART: &str = "prompts.bntx";

/// [`BASE`], kept while the faces' textures, the controls page (`guides`) and the game's file are the same.
fn textures_base(m: &mut Making<'_>, archive: &Archive, guides: &Path) -> Result<()> {
    let bins: Vec<PathBuf> = faces::all_faces().iter().map(|f| m.out.join(f).join("textures.bin")).collect();
    let mut key = textures_key(m)?;
    m.cache.key_maybe_file(&mut key, "system-guide", guides)?;
    for p in &bins {
        m.cache.key_maybe_file(&mut key, &p.to_string_lossy(), p)?;
    }
    if m.kept(BASE_PART, &key)? {
        return Ok(());
    }
    let bntx = archive.read(m)?;
    let mut ranges = Vec::new();
    for p in &bins {
        if let Ok(bin) = std::fs::read(p) {
            ranges.extend(runs::run_ranges(&bin));
        }
    }
    if guides.is_file()
        && let Ok(textures) = known_textures(bntx)
        && let Some(guide) = system::GuideTextures::read(&textures, bntx.len())
    {
        ranges.extend(guide.ranges());
    }
    let path = m.out.join(BASE);
    fsx::write_atomic(&path, &base::textures_base(bntx, &ranges))?;
    m.record(BASE_PART, &key, &[path])
}

/// Blocks encoded, by their format and texels.
type BlockMemo = HashMap<(u32, Vec<[u8; 4]>), Vec<u8>>;

/// What every face's textures are made from.
struct Faces<'a> {
    bntx: &'a [u8],
    textures: &'a HashMap<String, Texture>,
    font: &'a MadeFont,
    /// The font made, unwrapped: the keyboard face's icons.
    keyboard: &'a [u8],
}

impl Faces<'_> {
    /// One face's `textures.bin` in `out` (and its pictures in `dump`), its hand-made pictures from `hand`.
    fn file(&self, face: &str, hand: &Path, out: &Path, dump: Option<&Path>, log: &dyn Fn(String)) -> Result<()> {
        let hand = hand.join(face);
        let kenney = |name: &str| self.font.kenney.get(name).map(Vec::as_slice);
        let inp = textures::Inputs {
            bntx: self.bntx,
            textures: self.textures,
            game_font: if face == "keyboard" { self.keyboard } else { &self.font.game },
            kenney: faces::face(face).and_then(|f| kenney(f.font)),
            paddles: kenney(faces::PADDLE_FONT),
            hand: hand.is_dir().then_some(hand.as_path()),
        };
        let layers = textures::face_layers(face, &inp, &mut |l| log(l))?;
        // (a block met again, in another layer or another texture of the same format, is encoded once)
        let seen: RefCell<BlockMemo> = RefCell::new(HashMap::new());
        let encode = |t: &Texture, texels: &[[u8; 4]], srgb: bool| -> Vec<u8> {
            let k = (t.format, texels.to_vec());
            if let Some(b) = seen.borrow().get(&k) {
                return b.clone();
            }
            let b = texture::encode_for(t, texels, srgb);
            seen.borrow_mut().insert(k, b.clone());
            b
        };
        let entries = textures::face_textures(&layers, &inp, &encode)?;
        fsx::write_atomic(&out.join(face).join("textures.bin"), &textures::textures_bin(&entries))?;
        if let Some(d) = dump {
            for l in &layers {
                fsx::write_atomic(&d.join(face).join(&l.name), &l.im.png())?;
                let game = d.join("game").join(format!("{}.png", l.texture));
                if !game.exists() {
                    fsx::write_atomic(&game, &texture::decode(self.bntx, &self.textures[l.texture])?.png())?;
                }
            }
        }
        log(format!("prompts: {face}"));
        Ok(())
    }
}
