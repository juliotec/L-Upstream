//! Texture packs and recipes at the mods' start (the Modding API spec's 6.3, `gfx.textures`): which of the game's
//! textures the packs that are on replace and with which image, what the recipes size, and an upscale recipe's job
//! for the launcher's runner. Ported from `host/texture_packs.c` and `host/modapi/recipes.c`; the rules and the file
//! formats are [`content::textures`]'s, a pack's author reads docs/modding/textures.md.
//!
//! [`start`] runs at the game side's start, after the loader's scan and before the renderer starts, and again while
//! the game runs when a texture pack is switched, added or removed or its images change (`longshot-game`'s, on a thread
//! of its own; recipes stay the start's):
//!
//! 1. Each mod that loads and lists `gfx.textures` ([`Pack`], in the Mods tab's order) has its `recipe.json` read
//!    ([`content::textures::recipe::Recipes`]); one with a `textures/` folder or an upscale recipe is a pack.
//! 2. With a pack, the texture index is read (`modcache/texture_index.txt`), made first from the game's own RomFS when
//!    there is none or the RomFS's texture files changed ([`Game::texture_files`], each file's header only).
//! 3. Each pack's images are named for the index's textures; a later pack wins a texture. An upscale recipe whose
//!    runner said its job is done (`done.json`) serves the job's images first, under the mod's own; one not done yet
//!    has its job collected, for [`write_job`] to write off the start.
//! 4. Each texture replaced has its numbers taken from the file the game is served for it ([`Game::served`]),
//!    kept in `modcache/texture_hashes.txt` by the file's size and time so a later start reads only what changed.
//!
//! 5. Each texture a mod recolours (`gfx.recolour`, [`Recolour`]) that no pack's image replaces is a replacement too,
//!    its image made when the renderer asks for it: the texture the game is served, decoded by the renderer's decoder
//!    and recoloured ([`content::textures::tint`]). Nothing of it is written. While only the recolours change, the
//!    packs are not looked at again: [`Scan::recoloured`] works from what the last start kept.
//!
//! The renderer then asks for the replacements and their images ([`State`], through `longshot-game`'s
//! `game_texture_replacement*`). With no pack nothing is read: not the index, not a file of the game. Everything made
//! here is made from the player's game and stays in `modcache/`, on the player's PC.
//!
//! The title screen's logo (`game.titleMenu`'s `setLogo`) is a replacement too, a live one: when the start is
//! asked for it ([`start`]'s `title_logo`), the logo's textures are named from the index like a pack's, but their image
//! is the one a mod sets while the game runs ([`set_title_logo`]). They are on only while a logo is set (none: the game's
//! own is drawn), and each change is a new stamp ([`title_logo_stamp`]), so a new logo is another replacement, as an
//! edited pack image is.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use content::assets::ktx2;
use content::assets::png::{self, Image, encode_rgba};
use content::textures::recipe::{self, Recipes};
use content::textures::tint::{Fitted, Spec};
use content::textures::upscale::{self, Job};
use content::textures::{
    self as rules, Entry, HASHES_NAME, INDEX_NAME, Index, Known, MAX_DEPTH, MAX_DIRS, MAX_FILE, MAX_IMAGES, MAX_SIDE,
    Shape,
};

use crate::disk::{Disk, EntryKind};

/// The sun's shadow cascades' render target ([`target_level`]'s), as a recipe names it `sunShadow`.
pub use content::textures::recipe::SUN_SHADOW;

/// The file the game is served for a RomFS path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    /// Where it is (`romfs:<rel>` for the game's own, else a mod's file's path): the hashes' cache keys by it.
    pub source: String,
    /// Its size.
    pub size: u64,
    /// Its last write (0 when not known: the game's own files do not change while it is installed).
    pub mtime: u64,
}

/// The renderer's CPU decoder's answer for a texture's level 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decoded {
    /// RGBA8, its values as stored.
    Done(Vec<u8>),
    /// A format it does not take (float, signed, 16-bit).
    NotTaken,
    /// Data shorter than the level, or a size it refuses.
    Bad,
    /// No decoder: the renderer did not load.
    NoDecoder,
}

/// The game's files, as the game side reads them (`longshot-game`'s, over the host's RomFS and the mods' layers).
pub trait Game {
    /// The game's way to find its logo in the texture index, if it has one.
    fn title_logo(&self) -> Option<game_api::title_menu::LogoMatcher> {
        None
    }

    /// Every `.bntx.zs` file of the game's own RomFS (no mod's), its path there and its stored size, in path order.
    fn texture_files(&self) -> Vec<(String, u64)>;
    /// The game's build: a game update changes it, whatever sizes its files keep. Empty by default (one game only).
    fn build(&self) -> String {
        String::new()
    }
    /// The first `want` bytes of a game's own `.bntx.zs`, decompressed (fewer when it is shorter), and the size it
    /// decompresses to (0 when its frame does not say).
    fn head(&self, rel: &str, want: usize) -> Option<(Vec<u8>, u64)>;
    /// The file the game is served for `rel` (a mod's layer's, or its own).
    fn served(&self, rel: &str) -> Option<Served>;
    /// That file, decompressed whole.
    fn read_served(&self, rel: &str) -> Option<Vec<u8>>;
    /// Level 0 of a texture (its BRTI's format, size and block height, its data) made RGBA8 by the renderer's decoder.
    fn decode(&self, format: u32, width: u32, height: u32, gobs: u32, data: &[u8]) -> Decoded;
}

/// A mod that lists `gfx.textures`, in the Mods tab's order: its id and its folder (a package's unpacked one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    /// Its id.
    pub id: String,
    /// Its folder.
    pub root: PathBuf,
}

/// A texture a mod recolours (`gfx.recolour`): its name as a pack's image names it (`<name>`, or `<file>/<name>` when
/// several files have one so named) and the colour and pixels ([`Spec`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Recolour {
    /// The texture, as `textures/<it>.png` would name it.
    pub texture: String,
    /// The mod that asks.
    pub mod_id: String,
    /// Its parts, in the order they are applied: each a colour and which pixels.
    pub parts: Vec<Spec>,
}

/// A replacement's image made from the game's own texture, recoloured: the texture's file and name, and the parts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Recoloured {
    /// The texture's file, its RomFS path.
    pub file: String,
    /// Its name.
    pub name: String,
    /// How the served file's header said to decode the data its numbers are of: the file must still say the same when
    /// the image is made, or the same data would decode as another picture.
    pub shape: Shape,
    /// Its parts, in the order they are applied.
    pub parts: Vec<Spec>,
}

/// One texture a pack replaces, or a mod recolours.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Replacement {
    /// Its data's full hash.
    pub hash: u64,
    /// Its data's signature.
    pub signature: u64,
    /// Its data's size.
    pub size: u64,
    /// The pack's image.
    pub image: PathBuf,
    /// `<file>:<name>`.
    pub label: String,
    /// The mod whose image it is.
    pub mod_id: String,
    /// The image's size and time when read: an edited image is another replacement (a live one's: the logo's
    /// stamp, [`title_logo_stamp`]).
    pub stamp: (u64, u64),
    /// A recolour's in place of an image file (`image` empty): another colour is another replacement.
    pub recolour: Option<Recoloured>,
    /// A live one's part: its image the one a mod sets while the game runs ([`live_image`]), not `image`.
    pub live: Option<Live>,
    /// The texture's width, in pixels.
    pub width: u32,
    /// Its height.
    pub height: u32,
}

pub use game_api::title_menu::LogoPart as Live;

/// The logo a mod set (its PNG), and the stamp that moves with each change.
struct TitleLogo {
    png: Option<Arc<[u8]>>,
    stamp: u64,
    /// Whether `png` decodes at most so many pixels a side: looked at once ([`logo_decodes`]).
    decodes: Option<(u32, bool)>,
}

static TITLE_LOGO: Mutex<TitleLogo> = Mutex::new(TitleLogo { png: None, stamp: 1, decodes: None });
/// The logo's stamp, 0 while none is set: read once a frame without the lock (`longshot-game`'s
/// `game_texture_replacements_generation` publishes the replacements again when it moves).
static TITLE_LOGO_STAMP: AtomicU64 = AtomicU64::new(0);
/// A start (or a reload) found the logo's textures and made them live replacements.
static LOGO_FOUND: AtomicBool = AtomicBool::new(false);
static STAND_IN_SWAPPABLE: AtomicBool = AtomicBool::new(false);

fn title_logo() -> std::sync::MutexGuard<'static, TitleLogo> {
    TITLE_LOGO.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this start can swap the logo (its textures are live replacements; the fake game's always can).
#[must_use]
pub fn title_logo_swappable() -> bool {
    STAND_IN_SWAPPABLE.load(Ordering::Relaxed) || LOGO_FOUND.load(Ordering::Relaxed)
}

/// The fake game's (mod test's) start: the logo swappable, as a game run with a mod listing `ui.titlemenu`.
pub fn stand_in_logo_swappable(on: bool) {
    STAND_IN_SWAPPABLE.store(on, Ordering::Relaxed);
}

/// The logo a mod set now (its PNG), `None` for the game's own.
#[must_use]
pub fn title_logo_png() -> Option<Arc<[u8]>> {
    title_logo().png.clone()
}

/// The logo shown from now on: a PNG (checked by the caller), or `None` for the game's own. False when it was so already.
/// Any thread.
pub fn set_title_logo(png: Option<Vec<u8>>) -> bool {
    let mut t = title_logo();
    if t.png.as_deref() == png.as_deref() {
        return false;
    }
    t.png = png.map(Arc::from);
    t.stamp += 1;
    t.decodes = None;
    TITLE_LOGO_STAMP.store(if t.png.is_some() { t.stamp } else { 0 }, Ordering::Release);
    true
}

/// The logo's stamp: 0 while none is set (the live replacements are then left out: the game's own is drawn), else a
/// number that moves with each change (a live replacement's [`Replacement::stamp`], so a new logo is another
/// replacement to the renderer). Any thread, no lock.
#[must_use]
pub fn title_logo_stamp() -> u64 {
    TITLE_LOGO_STAMP.load(Ordering::Acquire)
}

/// `img` centred on a transparent canvas of the proportions `width` x `height` (the texture's), at the image's own
/// scale: the layout stretches the texture over its rectangle, so the image keeps its shape. `None` past `max_side`.
fn padded(img: Image, width: u32, height: u32, max_side: u32) -> Option<Image> {
    let (iw, ih, tw, th) =
        (u64::from(img.width), u64::from(img.height), u64::from(width.max(1)), u64::from(height.max(1)));
    let (cw, ch) = if iw * th >= ih * tw { (iw, (iw * th).div_ceil(tw)) } else { ((ih * tw).div_ceil(th), ih) };
    let (cw, ch) = (u32::try_from(cw).ok()?, u32::try_from(ch).ok()?);
    if cw > max_side || ch > max_side {
        return None;
    }
    let (x0, y0) = ((cw - img.width) / 2, (ch - img.height) / 2);
    let mut rgba = vec![0u8; cw as usize * ch as usize * 4];
    let row = img.width as usize * 4;
    for y in 0..img.height as usize {
        let at = ((y0 as usize + y) * cw as usize + x0 as usize) * 4;
        rgba[at..at + row].copy_from_slice(&img.rgba[y * row..(y + 1) * row]);
    }
    Some(Image { width: cw, height: ch, rgba })
}

/// Whether the logo set decodes, at most `max_side` a side (the caller checked its header alone). Decoded without the
/// lock, once for each logo and size.
fn logo_decodes(max_side: u32) -> bool {
    let (png, stamp) = {
        let t = title_logo();
        if let Some((_, known)) = t.decodes.filter(|(side, _)| *side == max_side) {
            return known;
        }
        let Some(png) = t.png.clone() else { return false };
        (png, t.stamp)
    };
    let decodes = png::decode_rgba(&png, max_side).is_ok();
    let mut t = title_logo();
    if t.stamp == stamp {
        t.decodes = Some((max_side, decodes));
    }
    decodes
}

/// A live replacement's image now, at most `max_side` a side (0: [`MAX_SIDE`]); why not, for the log. `None` (the
/// game's own is drawn): none set, a mask whose logo does not decode, or `r` is a pack's.
#[must_use]
pub fn live_image(r: &Replacement, max_side: u32) -> Option<Result<Image, String>> {
    let part = r.live?;
    let png = title_logo().png.clone()?;
    let max_side = if max_side == 0 || max_side > MAX_SIDE { MAX_SIDE } else { max_side };
    Some(match part {
        Part::Mask if !logo_decodes(max_side) => return None,
        Part::Mask => Ok(Image { width: 1, height: 1, rgba: vec![0; 4] }),
        Part::Logo => png::decode_rgba(&png, max_side).map_err(|e| e.to_string()).and_then(|img| {
            padded(img, r.width, r.height, max_side)
                .ok_or_else(|| format!("over {max_side} pixels a side once fit in the logo's shape"))
        }),
    })
}

/// The title screen's look (this logo, [`crate::title_media`]'s video and music) to one test at a time, the game's own
/// at its start.
#[cfg(test)]
pub(crate) fn title_look_alone() -> std::sync::MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    set_title_logo(None);
    crate::title_media::set_video(None);
    crate::title_media::set_music(None);
    stand_in_logo_swappable(false);
    LOGO_FOUND.store(false, Ordering::Relaxed);
    alone
}

use Live as Part;

/// What [`start`] worked out.
#[derive(Debug, Default)]
pub struct State {
    /// The textures replaced.
    pub replacements: Vec<Replacement>,
    /// The recipes of the mods that are on.
    pub recipes: Recipes,
    /// The upscale jobs not done yet, for [`write_job`] (taken by the thread that writes them).
    pub jobs: Vec<Job>,
    /// What to log, in order (`true`: a warning).
    pub log: Vec<(bool, String)>,
    /// What a change of the recolours alone works from ([`Scan::recoloured`]).
    pub scan: Scan,
}

/// What a start found of the packs, kept while they stay as they are: a recolour's new colour is worked out from it
/// with no pack's folder walked and no index read again.
#[derive(Debug, Default)]
pub struct Scan {
    /// The texture index (`None`: neither a pack nor a recolour has asked for it yet, or there is none).
    index: Option<Arc<Index>>,
    /// The textures a pack's image names, by their place in the index, and the pack.
    picked: HashMap<usize, String>,
    /// The packs' replacements, and the title logo's live ones.
    packs: Vec<Replacement>,
    /// The textures' numbers.
    numbers: Numbers,
    /// What the last look at the recolours logged: a line that still holds at the next is not said again.
    said: HashSet<(bool, String)>,
}

static RECIPES: OnceLock<Recipes> = OnceLock::new();

/// The recipes of the game's start, kept for [`target_level`] (a second call does nothing: render target sizes are
/// made once).
pub fn set_start_recipes(recipes: Recipes) {
    let _ = RECIPES.set(recipes);
}

/// The size a recipe gave render target `target` ([`recipe::TARGETS`]' index), as its sizes' index, with the mod
/// whose recipe it is; `None` when no mod's recipe sizes it.
#[must_use]
pub fn target_level(target: usize) -> Option<(usize, &'static str)> {
    RECIPES.get()?.targets.get(target)?.as_ref().map(|s| (s.level, s.owner.as_str()))
}

/// The most bytes of decoded textures kept for their next colour.
const ORIGINALS_MAX: usize = 64 << 20;

/// Which decoded texture is kept: the file served, the texture in it, and the data and shape the recolour was worked out
/// for (a file switched or edited is another).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Original {
    served: Served,
    name: String,
    shape: Shape,
    matched: (u64, u64),
}

/// The game's textures recoloured last, decoded, with the fit of their parts, for [`image`]: a colour that keeps changing
/// reads, decodes and fits its texture once. At most [`ORIGINALS_MAX`] bytes, the longest unused let go first.
#[derive(Debug, Default)]
pub struct Originals {
    kept: Vec<(Original, Image, Fitted)>,
    /// No recolour is on: none is kept.
    off: bool,
}

impl Originals {
    /// None kept (as at the start).
    pub const fn new() -> Self {
        Self { kept: Vec::new(), off: false }
    }

    /// Whether any recolour is on. With none all are let go, and an image still being made for one taken away keeps
    /// nothing either.
    pub fn set_on(&mut self, on: bool) {
        self.off = !on;
        if self.off {
            self.kept = Vec::new();
        }
    }

    fn get(&mut self, of: &Original) -> Option<(Image, Fitted)> {
        let i = self.kept.iter().position(|(o, ..)| o == of)?;
        let used = self.kept.remove(i);
        let (_, img, fitted) = used.clone();
        self.kept.push(used);
        Some((img, fitted))
    }

    /// The fit of a picture kept, for its next colour.
    fn keep_fit(&mut self, of: &Original, fitted: Fitted) {
        if let Some(kept) = self.kept.iter_mut().find(|(o, ..)| o == of) {
            kept.2 = fitted;
        }
    }

    fn keep(&mut self, of: Original, img: &Image) {
        if self.off || img.rgba.len() > ORIGINALS_MAX {
            return;
        }
        self.kept.push((of, img.clone(), Fitted::default()));
        let mut all: usize = self.kept.iter().map(|(_, i, _)| i.rgba.len()).sum();
        while all > ORIGINALS_MAX {
            all -= self.kept.remove(0).1.rgba.len();
        }
    }
}

/// Replacement `i`'s image decoded to RGBA8 (a PNG, or a KTX2 by its name; a recolour's made from the game's texture),
/// no side over `max_side` (0, or past [`MAX_SIDE`]: [`MAX_SIDE`]); why not, as the log says it. `kept` has the textures
/// recoloured last, for their next colour. `warn` gets what the log
/// says of an image that is made all the same (a recolour's part that picks no pixel).
pub fn image(
    disk: &dyn Disk,
    game: &dyn Game,
    r: &Replacement,
    max_side: u32,
    kept: &mut Originals,
    warn: &mut Vec<String>,
) -> Result<Image, String> {
    let max_side = if max_side == 0 || max_side > MAX_SIDE { MAX_SIDE } else { max_side };
    if let Some(c) = &r.recolour {
        return recoloured(game, c, (r.size, r.hash), max_side, kept, warn);
    }
    let file = disk.read(&r.image, MAX_FILE).map_err(|_| "it cannot be read, or is over 64 MB".to_owned())?;
    let ktx = r.image.extension().is_some_and(|e| e.eq_ignore_ascii_case("ktx2"));
    if ktx {
        ktx2::decode_rgba(&file, max_side).map_err(|e| e.to_string())
    } else {
        png::decode_rgba(&file, max_side).map_err(|e| e.to_string())
    }
}

/// A recolour's image: level 0 of the texture in the file the game is served for it, decoded by the renderer's decoder
/// and recoloured. `matched` is the size and full hash of the data the replacement was made for: the file is read again
/// here, later, and a mod's file switched or edited since serves other data, which is not recoloured in its place.
fn recoloured(
    game: &dyn Game,
    c: &Recoloured,
    matched: (u64, u64),
    max_side: u32,
    kept: &mut Originals,
    warn: &mut Vec<String>,
) -> Result<Image, String> {
    let of = game.served(&c.file).map(|served| Original { served, name: c.name.clone(), shape: c.shape, matched });
    let (Image { width, height, mut rgba }, mut fitted) = match of.as_ref().and_then(|of| kept.get(of)) {
        Some(kept) => kept,
        None => {
            let img = original(game, c, matched, max_side)?;
            if let Some(of) = &of {
                kept.keep(of.clone(), &img);
            }
            (img, Fitted::default())
        }
    };
    if width > max_side || height > max_side {
        return Err(over(width, height, max_side));
    }
    let none = fitted.apply(&c.parts, &mut rgba);
    if let Some(of) = &of {
        kept.keep_fit(of, fitted);
    }
    if none.len() == c.parts.len() {
        return Err("none of its pixels is the part the recolour picks (its hue, look or lightness)".to_owned());
    }
    warn.extend(none.iter().map(|i| {
        format!(
            "none of its pixels is the recolour's part {} (its hue, look or lightness): the others are applied",
            i + 1
        )
    }));
    Ok(Image { width, height, rgba })
}

/// Why a texture is not recoloured for a renderer that takes `max_side` a side.
fn over(width: u32, height: u32, max_side: u32) -> String {
    format!("it is {width}x{height}, over the {max_side} a side the renderer takes")
}

/// A recolour's texture as the game has it, decoded from the file served now.
fn original(game: &dyn Game, c: &Recoloured, matched: (u64, u64), max_side: u32) -> Result<Image, String> {
    let b = game.read_served(&c.file).ok_or_else(|| format!("{} cannot be read", c.file))?;
    let t = rules::find(&b, &c.name)
        .filter(|t| t.kind == rules::Kind::Plain2d)
        .ok_or_else(|| format!("{} has no plain 2D texture {}", c.file, c.name))?;
    let data = t.bytes(&b).unwrap_or_default();
    if (data.len() as u64, rules::full_hash(data)) != matched || t.shape() != c.shape {
        return Err(format!("{} changed since its recolour was worked out (a mod's file switched or edited)", c.file));
    }
    if t.width > max_side || t.height > max_side {
        return Err(over(t.width, t.height, max_side));
    }
    let rgba = match game.decode(t.format, t.width, t.height, t.gobs, data) {
        Decoded::Done(rgba) => rgba,
        Decoded::NotTaken => return Err(format!("its format ({:x}) is not one the decoder takes", t.format)),
        Decoded::Bad => return Err("it could not be decoded".to_owned()),
        Decoded::NoDecoder => return Err("the renderer's texture decoder is not there".to_owned()),
    };
    Ok(Image { width: t.width, height: t.height, rgba })
}

struct Log(Vec<(bool, String)>);
impl Log {
    fn info(&mut self, s: String) {
        self.0.push((false, s));
    }
    fn warn(&mut self, s: String) {
        self.0.push((true, s));
    }
}

fn is_dir(disk: &dyn Disk, p: &Path) -> bool {
    disk.kind(p) == Some(EntryKind::Dir)
}

/// The index read from the cache, or made from the game's RomFS when there is none or it is old.
fn read_index(disk: &dyn Disk, game: &dyn Game, cache_dir: &Path, log: &mut Log) -> Option<Index> {
    let path = cache_dir.join(INDEX_NAME);
    let files = game.texture_files();
    let key = rules::index_key(&game.build(), &files);
    let old = disk.read(&path, 256 << 20).ok();
    if let Some(ix) = old.as_deref().map(String::from_utf8_lossy).and_then(|t| Index::parse(&t, &key)) {
        return Some(ix);
    }
    log.info(format!(
        "texture packs: {}: making the texture index from your game, once (each texture file's header)",
        if old.is_some() { "the game's files changed" } else { "a texture pack is on for the first time" }
    ));
    let t0 = std::time::Instant::now();
    let mut made = Vec::with_capacity(files.len());
    let mut n = 0;
    for (rel, _) in &files {
        let mut want = 16 << 10;
        while want <= 64 << 20 {
            let Some((b, total)) = game.head(rel, want) else { break };
            let total = if total == 0 { b.len() as u64 } else { total };
            match rules::brtis(&b, total) {
                Some(ts) => {
                    n += ts.len();
                    made.push((rel.clone(), ts));
                    break;
                }
                None if b.len() < want => break,
                None => want *= 4,
            }
        }
    }
    let text = rules::index_text(&key, &made);
    let ok = disk.make_dirs(cache_dir) && disk.write_atomic(&path, text.as_bytes());
    log.info(format!(
        "texture packs: the texture index made from your game: {n} textures in {} files, {:.1} s{}",
        files.len(),
        t0.elapsed().as_secs_f64(),
        if ok { "" } else { " (it could not be written)" }
    ));
    let ix = Index::parse(&text, &key)?;
    if ix.is_empty() {
        log.warn("texture packs: no texture index could be made from the game's RomFS: no texture is replaced".into());
        return None;
    }
    Some(ix)
}

/// Each image of a pack's `textures/` folder (PNG or KTX2) named for the index's textures: `picks` gets the image a
/// texture's entry takes (a later one in place of an earlier one).
struct Walk<'a> {
    disk: &'a dyn Disk,
    index: &'a Index,
    picks: &'a mut HashMap<usize, (PathBuf, String)>,
    log: &'a mut Log,
    images: &'a mut usize,
    dirs: usize,
    pngs: usize,
    used: usize,
    refused: usize,
}

impl Walk<'_> {
    fn walk(&mut self, dir: &Path, rel: &str, depth: usize, id: &str) {
        if depth > MAX_DEPTH {
            return;
        }
        self.dirs += 1;
        if self.dirs > MAX_DIRS {
            return;
        }
        let Some(mut entries) = self.disk.list(dir) else { return };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for e in entries {
            let Some(name) = e.name else { continue };
            if name.starts_with('.') || *self.images >= MAX_IMAGES {
                continue;
            }
            let host = dir.join(&name);
            let sub = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if e.kind == EntryKind::Dir {
                self.walk(&host, &sub, depth + 1, id);
                continue;
            }
            if e.kind != EntryKind::File {
                continue;
            }
            let (stem, ext) = match (rules::strip_ci(&sub, ".ktx2"), rules::strip_ci(&sub, ".png")) {
                (Some(s), _) => (s, ".ktx2"),
                (None, Some(s)) => (s, ".png"),
                _ => continue,
            };
            *self.images += 1;
            self.pngs += 1;
            match self.index.resolve(stem) {
                Err(why) => {
                    self.refused += 1;
                    if self.refused <= 40 {
                        self.log.warn(format!("texture packs: {id}: textures/{stem}{ext} is not used: {why}"));
                    }
                }
                Ok(k) => {
                    if let Some((_, was)) = self.picks.get(&k)
                        && was != id
                    {
                        self.log.info(format!(
                            "texture packs: {id}'s {} takes the place of {was}'s",
                            self.index.entries()[k].label()
                        ));
                    }
                    self.picks.insert(k, (host, id.to_owned()));
                    self.used += 1;
                }
            }
        }
    }
}

/// The start: the packs among `mods` (each mod that loads and lists `gfx.textures`, in the Mods tab's order) read,
/// with the recipes, and the mods' recolours (`recolours`, a later one of a texture in place of an earlier one; a
/// pack's image wins over them); `cache_dir` the mods' cache folder (`modcache/`); `title_logo`: the title screen's
/// logo's textures are live replacements too.
pub fn start(
    disk: &dyn Disk,
    game: &dyn Game,
    cache_dir: &Path,
    mods: &[Pack],
    recolours: &[Recolour],
    title_logo: bool,
) -> State {
    let mut log = Log(Vec::new());
    let mut recipes = Recipes::default();
    let mut packs: Vec<(&Pack, bool)> = Vec::new();
    for m in mods.iter().take(64) {
        if let Ok(text) = disk.read(&m.root.join(recipe::FILE), recipe::MAX_BYTES) {
            for (warn, line) in recipes.read(&m.id, &text) {
                log.0.push((warn, line));
            }
        }
        let own = is_dir(disk, &m.root.join("textures"));
        if !own && recipes.upscale(&m.id).is_none() {
            if disk.kind(&m.root.join(recipe::FILE)).is_none() {
                log.info(format!("texture packs: {} asks for gfx.textures but has no textures folder", m.id));
            }
            continue;
        }
        packs.push((m, own));
    }
    let mut state = State { recipes, ..State::default() };
    let title_logo = if title_logo { game.title_logo() } else { None };
    // (no pack, no recolour and no title logo asked for: nothing read, not even the index)
    let wanted = !packs.is_empty() || !recolours.is_empty() || title_logo.is_some();
    let Some(index) = wanted.then(|| read_index(disk, game, cache_dir, &mut log)).flatten().map(Arc::new) else {
        state.log = log.0;
        return state;
    };
    let mut numbers = Numbers::read(disk, game, cache_dir);
    let mut picks: HashMap<usize, (PathBuf, String)> = HashMap::new();
    let mut images = 0;
    for (m, own) in &packs {
        let mut w = Walk {
            disk,
            index: &index,
            picks: &mut picks,
            log: &mut log,
            images: &mut images,
            dirs: 0,
            pngs: 0,
            used: 0,
            refused: 0,
        };
        if let Some(u) = state.recipes.upscale(&m.id) {
            // (an upscale recipe: its runner's images first, so the mod's own textures win over them)
            let dir = cache_dir.join(upscale::job_dir(&m.id, u.key));
            let done = disk
                .read(&dir.join(upscale::DONE), 1 << 16)
                .is_ok_and(|t| upscale::done(&String::from_utf8_lossy(&t), u.key));
            if done && is_dir(disk, &dir.join("textures")) {
                w.walk(&dir.join("textures"), "", 0, &m.id);
                w.log.info(format!(
                    "texture packs: {}'s upscale (job {:016x}): {} images, {} name a texture of the game",
                    m.id, u.key, w.pngs, w.used
                ));
                (w.pngs, w.used) = (0, 0);
            } else {
                let job = upscale::collect(&index, &m.id, u);
                w.log.info(format!(
                    "texture packs: {}'s upscale is not made on this PC yet: the launcher's runner makes it ({} textures, \
                     {}x; its job, written once their pictures are: {}{}), the game's own are drawn until then",
                    m.id,
                    job.textures.len(),
                    u.scale,
                    dir.display(),
                    upscale::JOB
                ));
                if job.over_side + job.over_most > 0 {
                    w.log.info(format!(
                        "texture packs: {}'s upscale: {} of the textures it names are left out: {} would be made over {MAX_SIDE} \
                         a side (the game would not use the image), {} are past the job's {} million pixels",
                        m.id,
                        job.over_side + job.over_most,
                        job.over_side,
                        job.over_most,
                        upscale::MOST_PIXELS / 1_000_000
                    ));
                }
                state.jobs.push(job);
            }
        }
        if *own {
            w.walk(&m.root.join("textures"), "", 0, &m.id);
            let (pngs, used, refused) = (w.pngs, w.used, w.refused);
            log.info(format!(
                "texture packs: {}: {pngs} images, {used} name a texture of the game{}",
                m.id,
                if refused > 0 { " (the others are not used: the lines above say why)" } else { "" }
            ));
        }
    }
    // (the title screen's logo: its textures live replacements, a language at a time. A pack that replaces any of a
    // language's has that language whole: a mod's logo under the pack's glow, or the pack's logo without its glow,
    // would be neither's. The title's and the common layouts hold the same logo, so one replaced in either is in both)
    let mut live: HashMap<usize, Live> = HashMap::new();
    if let Some(title_logo_part) = title_logo {
        let mut packed: BTreeSet<&str> = BTreeSet::new();
        let mut parts = Vec::new();
        for (k, e) in index.entries().iter().enumerate().filter(|(_, e)| e.kind == rules::Kind::Plain2d) {
            let Some((part, language)) = title_logo_part(&e.file, &e.name) else { continue };
            if picks.contains_key(&k) {
                packed.insert(language);
            }
            parts.push((k, part, language));
        }
        live.extend(parts.iter().filter(|(_, _, l)| !packed.contains(l)).map(|&(k, part, _)| (k, part)));
        log.info(format!("title screen: the logo's {} textures can be swapped while the game runs", live.len()));
        if !packed.is_empty() {
            let packed: Vec<&str> = packed.into_iter().collect();
            log.info(format!(
                "title screen: a texture pack has the logo of {}: a mod's logo does not show there",
                packed.join(", ")
            ));
        }
        LOGO_FOUND.store(!live.is_empty(), Ordering::Relaxed);
    }
    let mut found = Vec::with_capacity(picks.len() + live.len());
    for (k, n) in numbers.of(game, &index, picks.keys().chain(live.keys()).copied().collect(), &mut log) {
        let e = &index.entries()[k];
        found.push(if let Some(&part) = live.get(&k) {
            Replacement { live: Some(part), ..n.replacement(e, "the title screen") }
        } else {
            let (image, id) = &picks[&k];
            let stamp = disk.meta(image).unwrap_or_default();
            Replacement { image: image.clone(), stamp, ..n.replacement(e, id) }
        });
    }
    let mut scan = Scan {
        index: Some(index),
        picked: picks.into_iter().map(|(k, (_, id))| (k, id)).collect(),
        packs: found,
        numbers,
        said: HashSet::new(),
    };
    state.replacements = scan.with(game, recolours, &mut log);
    scan.numbers.write(disk, cache_dir, true);
    log.info(format!(
        "texture packs: {} textures replaced ({} known from the last start)",
        state.replacements.iter().filter(|r| r.live.is_none()).count(),
        scan.numbers.from_cache
    ));
    state.scan = scan;
    state.log = log.0;
    state
}

impl Scan {
    /// The texture index, once a pack or a recolour had it read.
    #[must_use]
    pub fn index(&self) -> Option<&Arc<Index>> {
        self.index.as_ref()
    }

    /// The replacements on with these recolours and the packs as the start found them, and what to log that the last look
    /// did not: what [`start`] gives when only the recolours changed since, no pack looked at again.
    pub fn recoloured(
        &mut self,
        disk: &dyn Disk,
        game: &dyn Game,
        cache_dir: &Path,
        recolours: &[Recolour],
    ) -> (Vec<Replacement>, Vec<(bool, String)>) {
        let mut log = Log(Vec::new());
        if self.index.is_none() && !recolours.is_empty() {
            // (the run's first recolour, and no pack on)
            self.index = read_index(disk, game, cache_dir, &mut log).map(Arc::new);
            self.numbers = Numbers::read(disk, game, cache_dir);
        }
        let before = std::mem::take(&mut self.said);
        let replacements = self.with(game, recolours, &mut log);
        // (the numbers of a recolour no longer on stay, for when it is on again: the next start leaves them out)
        self.numbers.write(disk, cache_dir, false);
        // (a mod that keeps changing one colour would repeat what is said of every other recolour each time)
        log.0.retain(|line| !before.contains(line));
        (replacements, log.0)
    }

    /// The packs' replacements, then those of the recolours of the textures no pack's image replaces.
    fn with(&mut self, game: &dyn Game, recolours: &[Recolour], log: &mut Log) -> Vec<Replacement> {
        let from = log.0.len();
        let all = self.recolours_with(game, recolours, log);
        self.said = log.0[from..].iter().cloned().collect();
        all
    }

    fn recolours_with(&mut self, game: &dyn Game, recolours: &[Recolour], log: &mut Log) -> Vec<Replacement> {
        let mut all = self.packs.clone();
        let Some(index) = self.index.clone() else { return all };
        // (each with its place among the recolours: the later, the later asked)
        let mut tinted: HashMap<usize, (usize, &Recolour)> = HashMap::new();
        for (asked, c) in recolours.iter().enumerate() {
            match index.resolve(&c.texture) {
                Err(why) => {
                    log.warn(format!("texture recolours: {}: {} is not recoloured: {why}", c.mod_id, c.texture));
                }
                Ok(k) => {
                    if let Some(by) = self.picked.get(&k) {
                        log.info(format!(
                            "texture recolours: {}: {} is not recoloured: {by}'s texture pack replaces it",
                            c.mod_id,
                            index.entries()[k].label()
                        ));
                    } else {
                        tinted.insert(k, (asked, c));
                    }
                }
            }
        }
        // (a pack's image wins over a recolour of the same data, as the renderer knows a replacement by its data's size
        //  and hash: another texture's recolour with the same bytes would otherwise take the pack's place; the title
        //  logo's live ones are on only while a logo is set, and win only then: `longshot-game`'s `with_logo`)
        let packed: HashSet<(u64, u64)> =
            self.packs.iter().filter(|r| r.live.is_none()).map(|r| (r.size, r.hash)).collect();
        let numbered = self.numbers.of(game, &index, tinted.keys().copied().collect(), log);
        // (so do two recolours of textures with the same data: the last asked is the one)
        let mut last: HashMap<(u64, u64), usize> = HashMap::new();
        for (k, n) in &numbered {
            let l = last.entry((n.size, n.hash)).or_insert(*k);
            if tinted[k].0 > tinted[l].0 {
                *l = *k;
            }
        }
        for (k, n) in numbered {
            let (e, c) = (&index.entries()[k], tinted[&k].1);
            if packed.contains(&(n.size, n.hash)) {
                log.info(format!(
                    "texture recolours: {}: {} is not recoloured: a texture pack replaces the same data",
                    c.mod_id,
                    e.label()
                ));
                continue;
            }
            let wins = last[&(n.size, n.hash)];
            if wins != k {
                // (the same parts on the same data: it shows them all the same)
                if tinted[&wins].1.parts != c.parts {
                    log.info(format!(
                        "texture recolours: {}: {} is not recoloured: it holds the same data as {}, recoloured later by {}",
                        c.mod_id,
                        e.label(),
                        index.entries()[wins].label(),
                        tinted[&wins].1.mod_id
                    ));
                }
                continue;
            }
            let made =
                Recoloured { file: e.file.clone(), name: e.name.clone(), shape: n.shape, parts: c.parts.clone() };
            all.push(Replacement { recolour: Some(made), ..n.replacement(e, &c.mod_id) });
        }
        all
    }
}

/// The textures' numbers worked out so far, those of the last start read from the cache folder.
#[derive(Debug, Default)]
struct Numbers {
    /// What the kept file starts with: they are kept for one build of the game (its own files have no time, and an
    /// update may keep their sizes).
    head: String,
    known: Vec<Known>,
    /// Asked for since [`Numbers::read`], each of `known`.
    used: Vec<bool>,
    /// `known`'s places, by the served file and the texture's name.
    places: HashMap<(String, String), usize>,
    /// How many were taken as they were kept.
    from_cache: usize,
    /// Some are not in the kept file.
    grown: bool,
}

impl Numbers {
    fn read(disk: &dyn Disk, game: &dyn Game, cache_dir: &Path) -> Numbers {
        let head = format!("# game {}\n", game.build());
        let known: Vec<Known> = disk
            .read(&cache_dir.join(HASHES_NAME), 64 << 20)
            .ok()
            .filter(|t| t.starts_with(head.as_bytes()))
            .map(|t| rules::known_parse(&String::from_utf8_lossy(&t)))
            .unwrap_or_default();
        let places = known.iter().enumerate().map(|(i, k)| ((k.source.clone(), k.name.clone()), i)).collect();
        Numbers { head, used: vec![false; known.len()], known, places, from_cache: 0, grown: false }
    }

    /// The numbers of the index's textures `keys`, each from the file the game is served for it (a file at a time, in
    /// the files' order); one with none is left out, and said.
    fn of(&mut self, game: &dyn Game, index: &Index, mut keys: Vec<usize>, log: &mut Log) -> Vec<(usize, Numbered)> {
        keys.sort_by(|&a, &b| index.entries()[a].file.cmp(&index.entries()[b].file).then(a.cmp(&b)));
        let mut missing = 0;
        let mut file: Option<(String, Option<Vec<u8>>)> = None;
        let mut out = Vec::with_capacity(keys.len());
        for k in keys {
            let e = &index.entries()[k];
            let Some(served) = game.served(&e.file) else {
                missing += 1;
                if missing <= 8 {
                    log.warn(format!("texture packs: {} cannot be read: {} is not replaced", e.file, e.label()));
                }
                continue;
            };
            let at = (served.source.clone(), e.name.clone());
            let was = self.places.get(&at).copied();
            if let Some(i) =
                was.filter(|&i| self.known[i].file_size == served.size && self.known[i].mtime == served.mtime)
            {
                self.used[i] = true;
                self.from_cache += 1;
                out.push((k, Numbered::of(&self.known[i])));
                continue;
            }
            if file.as_ref().is_none_or(|(f, _)| f != &e.file) {
                file = Some((e.file.clone(), game.read_served(&e.file)));
            }
            let b = file.as_ref().and_then(|(_, b)| b.as_deref());
            let t = b.and_then(|b| rules::find(b, &e.name).filter(|t| t.kind == rules::Kind::Plain2d));
            let Some((b, t)) = b.zip(t) else {
                log.warn(format!(
                    "texture packs: {} has no plain 2D texture {} (a mod's file in the game's place?): not replaced",
                    served.source, e.name
                ));
                continue;
            };
            let data = t.bytes(b).unwrap_or_default();
            let n = Known {
                source: served.source,
                name: e.name.clone(),
                file_size: served.size,
                mtime: served.mtime,
                signature: rules::signature(data),
                hash: rules::full_hash(data),
                size: data.len() as u64,
                shape: t.shape(),
            };
            out.push((k, Numbered::of(&n)));
            self.grown = true;
            // (a file edited since takes the place of what was known of it)
            if let Some(i) = was {
                self.known[i] = n;
                self.used[i] = true;
            } else {
                self.places.insert(at, self.known.len());
                self.known.push(n);
                self.used.push(true);
            }
        }
        out
    }

    /// Those worked out, kept for the next start when the kept file lacks some; with `prune`, those not asked for are
    /// left out of it.
    fn write(&mut self, disk: &dyn Disk, cache_dir: &Path, prune: bool) {
        let stale = prune && self.used.iter().any(|u| !u);
        if !self.grown && !stale {
            return;
        }
        if stale {
            let mut used = self.used.iter();
            self.known.retain(|_| used.next().is_some_and(|u| *u));
            self.used = vec![true; self.known.len()];
            self.places = self.known.iter().enumerate().map(|(i, k)| ((k.source.clone(), k.name.clone()), i)).collect();
        }
        self.grown = false;
        let _ = disk.make_dirs(cache_dir)
            && disk.write_atomic(
                &cache_dir.join(HASHES_NAME),
                format!("{}{}", self.head, rules::known_text(&self.known)).as_bytes(),
            );
    }
}

/// What a replacement takes of a texture's [`Known`].
struct Numbered {
    hash: u64,
    signature: u64,
    size: u64,
    shape: Shape,
}

impl Numbered {
    fn of(k: &Known) -> Numbered {
        Numbered { hash: k.hash, signature: k.signature, size: k.size, shape: k.shape }
    }

    /// The index's texture `e` replaced for `mod_id`: by what, the caller says (`image`, `recolour` or `live`).
    fn replacement(&self, e: &Entry, mod_id: &str) -> Replacement {
        Replacement {
            hash: self.hash,
            signature: self.signature,
            size: self.size,
            image: PathBuf::new(),
            label: e.label(),
            mod_id: mod_id.to_owned(),
            stamp: (0, 0),
            recolour: None,
            live: None,
            width: e.width,
            height: e.height,
        }
    }
}

/// A job's pictures, then its `job.json` (off the game's start: a thread of `longshot-game`'s). Each texture's
/// picture: level 0 of the texture in the file the game is served for it (a mod's file in the game's place is what is
/// upscaled), decoded by the renderer's decoder and written as an RGBA PNG, `in/<file>/<name>.png`. A picture whose
/// `in/sources.txt` line says it was made from the same file is kept. Textures with no picture (a format the decoder
/// does not take, a file that cannot be read) are left out of the job. With no decoder nothing is written: the next
/// start tries again. What to log, in order.
pub fn write_job(disk: &dyn Disk, game: &dyn Game, cache_dir: &Path, mut job: Job) -> Vec<(bool, String)> {
    let mut log = Log(Vec::new());
    let t0 = std::time::Instant::now();
    let dir = cache_dir.join(upscale::job_dir(&job.id, job.recipe.key));
    let sources = disk
        .read(&dir.join(upscale::SOURCES), 64 << 20)
        .map(|t| upscale::sources_read(&String::from_utf8_lossy(&t)))
        .unwrap_or_default();
    let mut missing = 0;
    for t in &mut job.textures {
        match game.served(&t.file) {
            Some(s) => t.source = format!("{}\t{}\t{}", s.source, s.size, s.mtime),
            None => missing += 1,
        }
    }
    let need = job.keep(&sources, |rel| disk.kind(&dir.join(rel)) == Some(EntryKind::File));
    let kept = job.textures.iter().filter(|t| t.picture == Some(true)).count();
    let (mut made, mut unread) = (0, 0);
    let mut file: Option<(String, Option<Vec<u8>>)> = None;
    for k in need {
        let t = &mut job.textures[k];
        if file.as_ref().is_none_or(|(f, _)| f != &t.file) {
            file = Some((t.file.clone(), game.read_served(&t.file)));
        }
        let b = file.as_ref().and_then(|(_, b)| b.as_deref());
        let l = b.and_then(|b| rules::find(b, &t.name));
        let fits =
            l.as_ref().is_some_and(|l| l.kind == rules::Kind::Plain2d && l.width == t.width && l.height == t.height);
        let (Some(b), Some(l), true) = (b, l, fits) else {
            // (a mod's file in the game's place, of another size)
            unread += 1;
            if unread <= 8 {
                log.warn(format!(
                    "texture packs: {}'s upscale: {} has no plain 2D texture {} of {}x{}: it is left out",
                    job.id, t.file, t.name, t.width, t.height
                ));
            }
            continue;
        };
        let rgba = match game.decode(l.format, l.width, l.height, l.gobs, l.bytes(b).unwrap_or_default()) {
            Decoded::Done(rgba) => rgba,
            Decoded::NotTaken => {
                t.picture = Some(false);
                continue;
            }
            Decoded::Bad => {
                unread += 1;
                if unread <= 8 {
                    log.warn(format!(
                        "texture packs: {}'s upscale: {}:{} (format {:x}) could not be decoded: it is left out",
                        job.id, t.file, t.name, l.format
                    ));
                }
                continue;
            }
            Decoded::NoDecoder => {
                log.warn(format!(
                    "texture packs: {}'s upscale: the renderer's texture decoder is not there (the renderer did not \
                     load): its job is not written",
                    job.id
                ));
                return log.0;
            }
        };
        let out = dir.join(t.in_rel());
        let png = encode_rgba(t.width, t.height, &rgba);
        let written =
            png.is_some_and(|png| out.parent().is_some_and(|p| disk.make_dirs(p)) && disk.write_atomic(&out, &png));
        if written {
            t.picture = Some(true);
            made += 1;
        } else {
            unread += 1;
            if unread <= 8 {
                log.warn(format!(
                    "texture packs: {}'s upscale: {} could not be written: {}:{} is left out",
                    job.id,
                    out.display(),
                    t.file,
                    t.name
                ));
            }
        }
    }
    let sources_path = dir.join(upscale::SOURCES);
    let _ = sources_path.parent().is_some_and(|p| disk.make_dirs(p))
        && disk.write_atomic(&sources_path, job.sources_text().as_bytes());
    if !disk.write_atomic(&dir.join(upscale::JOB), job.json().as_bytes()) {
        log.warn(format!("texture packs: {}'s upscale: its job could not be written in {}", job.id, dir.display()));
        return log.0;
    }
    let pictures = job.textures.iter().filter(|t| t.picture == Some(true)).count();
    let untaken = job.textures.iter().filter(|t| t.picture == Some(false)).count();
    log.info(format!(
        "texture packs: {}'s upscale: its job is written for the launcher's runner ({}): {pictures} textures, {made} \
         pictures made in {:.1} s, {kept} kept from an earlier start{}",
        job.id,
        dir.join(upscale::JOB).display(),
        t0.elapsed().as_secs_f64(),
        if pictures < job.textures.len() { " (the others are left out: below)" } else { "" }
    ));
    if untaken > 0 {
        log.info(format!(
            "texture packs: {}'s upscale: {untaken} textures are left out: a format the decoder does not take (float, \
             signed or 16-bit: a pack's image cannot replace them either)",
            job.id
        ));
    }
    if missing + unread > 0 {
        log.warn(format!(
            "texture packs: {}'s upscale: {} textures are left out: their files could not be read",
            job.id,
            missing + unread
        ));
    }
    log.0
}

#[cfg(test)]
mod tests;
