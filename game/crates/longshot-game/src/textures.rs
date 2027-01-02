//! Texture packs and recipes (`gfx.textures`): [`start`] at the game side's start, over the host's RomFS and the mods'
//! layers ([`HostGame`]), [`reload`] when the packs change while the game runs, and `game.h`'s
//! `game_texture_replacement*`, which the renderer reaches through `LsVkHost`
//! (`gpu/vk/texture_pack.h`'s rules, `vk_texture.cpp`'s override). The work is [`api::textures`]'s; an upscale
//! recipe's job is written on a thread of its own, off the game's start.

use core::ffi::{c_char, c_int, c_void};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use api::disk::OsDisk;
use api::textures::{self, Decoded, Game, Served};
use content::layers::LAYERS;
use content::room::Room;

/// The largest game file read whole for its textures.
const FILE_MAX: usize = 1 << 30;
/// How long an upscale job waits for the renderer's decoder, from the game side's start.
const DECODER_WAIT: Duration = Duration::from_secs(10 * 60);

/// The game's files as the game side reads them: the host's RomFS (a .nup's index or a romfs folder) and the mods'
/// layers over it.
pub struct HostGame {
    since: Instant,
}

impl HostGame {
    /// One made now (its decoder's wait counts from now).
    #[must_use]
    pub fn new() -> Self {
        Self { since: Instant::now() }
    }
}

impl Default for HostGame {
    fn default() -> Self {
        Self::new()
    }
}

fn walk(rel: &str, depth: usize, dirs: &mut usize, out: &mut Vec<(String, u64)>) {
    *dirs += 1;
    if depth > 32 || *dirs > content::textures::MAX_DIRS {
        return;
    }
    let Some(entries) = host_sys::romfs::list(rel) else { return };
    for e in entries {
        let sub = if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) };
        if e.is_dir {
            walk(&sub, depth + 1, dirs, out);
        } else if content::textures::strip_ci(&sub, ".bntx.zs").is_some_and(|s| !s.is_empty()) {
            out.push((sub, e.size));
        }
    }
}

impl Game for HostGame {
    fn title_logo(&self) -> Option<game_api::title_menu::LogoMatcher> {
        game_code::parts().title_menu.logo_matcher()
    }

    fn texture_files(&self) -> Vec<(String, u64)> {
        // (the game's own RomFS, which does not change while it runs: walked once, as every reload of the packs and
        // every recolour asks for it)
        static FILES: OnceLock<Vec<(String, u64)>> = OnceLock::new();
        FILES
            .get_or_init(|| {
                let mut out = Vec::new();
                let mut dirs = 0;
                walk("", 0, &mut dirs, &mut out);
                if dirs > content::textures::MAX_DIRS {
                    host_sys::log::warn(&format!(
                        "texture packs: the RomFS has over {} folders: the rest are not indexed",
                        content::textures::MAX_DIRS
                    ));
                }
                out.sort();
                out
            })
            .clone()
    }

    fn build(&self) -> String {
        host_sys::info::build_id().to_ascii_lowercase()
    }

    fn head(&self, rel: &str, want: usize) -> Option<(Vec<u8>, u64)> {
        let b = host_sys::romfs::zs_head(rel, want)?;
        Some((b, host_sys::romfs::zs_content_size(rel)))
    }

    fn served(&self, rel: &str) -> Option<Served> {
        if let Some(path) = LAYERS.file(rel) {
            let m = std::fs::metadata(&path).ok()?;
            let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            return Some(Served {
                source: path.to_string_lossy().into_owned(),
                size: m.len(),
                mtime: mtime.map_or(0, |d| d.as_secs()),
            });
        }
        host_sys::romfs::stat(rel).map(|size| Served { source: format!("romfs:{rel}"), size, mtime: 0 })
    }

    fn read_served(&self, rel: &str) -> Option<Vec<u8>> {
        match LAYERS.file(rel) {
            Some(path) => crate::host::zs_read_file(&path, FILE_MAX),
            None => host_sys::romfs::read_zs(rel, FILE_MAX),
        }
    }

    fn decode(&self, format: u32, width: u32, height: u32, gobs: u32, data: &[u8]) -> Decoded {
        // (the renderer is loaded by the window's thread: its decoder waited for, up to DECODER_WAIT from the start)
        loop {
            match host_sys::textures::decode(format, width, height, gobs, data) {
                host_sys::textures::Decoded::Done(rgba) => return Decoded::Done(rgba),
                host_sys::textures::Decoded::NotTaken => return Decoded::NotTaken,
                host_sys::textures::Decoded::Bad => return Decoded::Bad,
                host_sys::textures::Decoded::Never => return Decoded::NoDecoder,
                host_sys::textures::Decoded::Later if self.since.elapsed() >= DECODER_WAIT => {
                    return Decoded::NoDecoder;
                }
                host_sys::textures::Decoded::Later => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

/// An item icon's file, as the game's pause menu reads it: `UI/Tex/Icon/<item>.bntx.zs` (a mod's new item's is made
/// there by the content stage, `content::plan`).
fn icon_file(item: &str) -> String {
    format!("UI/Tex/Icon/{item}.bntx.zs")
}

/// How long an item's icon waits for the renderer's decoder (the images' thread, never the game's).
const ICON_DECODER_WAIT: Duration = Duration::from_secs(30);

/// A texture's level 0 (`data` its bytes) made RGBA8 by the renderer's decoder, waited for up to
/// [`ICON_DECODER_WAIT`]; `what` names it in an error ("its icon").
fn decode_waiting(t: &content::textures::Brti, data: &[u8], what: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let since = Instant::now();
    loop {
        match host_sys::textures::decode(t.format, t.width, t.height, t.gobs, data) {
            host_sys::textures::Decoded::Done(rgba) => return Ok((t.width, t.height, rgba)),
            host_sys::textures::Decoded::NotTaken => {
                return Err(format!("{what}'s format {:#x} is not one the decoder takes", t.format));
            }
            host_sys::textures::Decoded::Bad => return Err(format!("{what}'s data is shorter than its size")),
            host_sys::textures::Decoded::Never => return Err("the renderer did not load: no decoder".into()),
            host_sys::textures::Decoded::Later if since.elapsed() >= ICON_DECODER_WAIT => {
                return Err("the renderer's decoder did not start in time".into());
            }
            host_sys::textures::Decoded::Later => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// The first plain 2D texture of a texture file `b`.
fn plain_2d(b: &[u8]) -> Option<content::textures::Brti> {
    content::textures::brtis(b, b.len() as u64)
        .unwrap_or_default()
        .into_iter()
        .find(|t| t.kind == content::textures::Kind::Plain2d)
}

/// The served file `rel`'s first plain 2D texture made RGBA8 ([`decode_waiting`]); `none` the error when the game
/// serves no such file, `what` what it is ("its icon").
fn first_picture(rel: &str, none: &str, what: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let b = HostGame::new().read_served(rel).ok_or_else(|| none.to_owned())?;
    let t = plain_2d(&b).ok_or_else(|| format!("{what} file holds no picture Longshot reads"))?;
    let data = t.bytes(&b).ok_or_else(|| format!("{what} file is cut short"))?;
    decode_waiting(&t, data, what)
}

/// The largest side of a map picture decoded (the images' thread halves it to the mods' caps after): a mod's layer may
/// serve one of any size.
const MAP_PICTURE_SIDE: u32 = api::services::images::IMAGE_SIDE * 4;

/// A map picture file `b`'s first plain 2D texture, and its pixels RGBA8 if the renderer's decoder takes them now
/// (none past [`MAP_PICTURE_SIDE`], cut short, or the decoder not started: the content reader does not wait for it).
pub(crate) fn map_picture_now(b: &[u8]) -> Option<(content::textures::Brti, Option<Vec<u8>>)> {
    let t = plain_2d(b)?;
    let px =
        (t.width <= MAP_PICTURE_SIDE && t.height <= MAP_PICTURE_SIDE).then(|| t.bytes(b)).flatten().and_then(|data| {
            match host_sys::textures::decode(t.format, t.width, t.height, t.gobs, data) {
                host_sys::textures::Decoded::Done(rgba) => Some(rgba),
                _ => None,
            }
        });
    Some((t, px))
}

/// The folder of the UI layouts' archives, where the common textures are (`Common.Product.<n>.<platform>.bntx.zs`).
const LAYOUT_DIR: &str = "UI/Layout2Archive";
/// What a map icon's texture is named from (`MapIconTreasure_00`).
const MAP_ICON_STEM: &str = "MapIcon";
/// The largest side of the other common textures kept as map icons: an icon's (the map's are 128 px, a song's note
/// 107, a medallion 133), so the menus' small pictures are kept (355 textures, 6.6 MiB of data with the map's icons)
/// and their backgrounds and the world map, most of the file's 233 MiB, are not.
const ICON_SIDE: u32 = 256;

/// The map icons as `<Icon mapIcon>` names them, read from the layouts' common textures at the first ask: the BRTI
/// and data of each texture [`kept`] (copied out of the file, which is let go: it holds all the UI's common textures),
/// and those decoded so far. `Err`: why there are none, for the run.
struct MapIconSet {
    raw: HashMap<String, (content::textures::Brti, Vec<u8>)>,
    decoded: HashMap<String, (u32, u32, Vec<u8>)>,
    /// The bytes of `decoded`'s pixels.
    decoded_bytes: usize,
}

/// The largest side of a map icon decoded: the mods' UI shows no image over it, so a larger one is never decoded.
const MAP_ICON_SIDE: u32 = api::services::images::IMAGE_SIDE;
/// The most bytes of decoded map icons kept; an icon decoded past it is made again at each ask.
const MAP_ICONS_DECODED_BYTES: usize = api::services::images::IMAGES_BYTES;

impl MapIconSet {
    /// The map icon `name`, `<Icon mapIcon>`'s: a kept texture of an icon's size ([`icon_sized`]), as [`Self::texture`]
    /// gives it.
    fn icon(
        &mut self,
        name: &str,
        decode: impl FnOnce(&content::textures::Brti, &[u8]) -> Result<(u32, u32, Vec<u8>), String>,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        if !self.raw.get(name).is_some_and(|(t, _)| icon_sized(t)) {
            return Err(format!("the game has no map icon of that name (a common UI texture, {ICON_SIDE} px or less)"));
        }
        self.texture(name, decode)
    }

    /// The kept texture `name` decoded by `decode` (its texture and data), a one-channel one made a white mask
    /// ([`masked`]): one image a name, whether a map icon or a UI texture asks for it. Kept while the budget allows.
    fn texture(
        &mut self,
        name: &str,
        decode: impl FnOnce(&content::textures::Brti, &[u8]) -> Result<(u32, u32, Vec<u8>), String>,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        if let Some((w, h, px)) = self.decoded.get(name) {
            return Ok((*w, *h, px.clone()));
        }
        let (t, data) = self.raw.get(name).ok_or_else(|| "the game has no texture of that name".to_owned())?;
        if t.width > MAP_ICON_SIDE || t.height > MAP_ICON_SIDE {
            return Err(format!("its icon is {} x {} pixels: larger than the mods' UI shows", t.width, t.height));
        }
        let (w, h, mut px) = decode(t, data)?;
        if one_channel(t.format) {
            masked(&mut px);
        }
        if self.decoded_bytes + px.len() <= MAP_ICONS_DECODED_BYTES {
            self.decoded_bytes += px.len();
            self.decoded.insert(name.to_owned(), (w, h, px.clone()));
        }
        Ok((w, h, px))
    }
}

static MAP_ICONS: Mutex<Option<Result<MapIconSet, String>>> = Mutex::new(None);

/// The layouts' common textures' file: the highest version of `Common.Product.<n>...bntx.zs` the RomFS has.
fn layout_common_file() -> Option<String> {
    let entries = host_sys::romfs::list(LAYOUT_DIR)?;
    let names: Vec<String> = entries
        .into_iter()
        .filter(|e| !e.is_dir && content::textures::strip_ci(&e.name, ".bntx.zs").is_some())
        .map(|e| format!("{LAYOUT_DIR}/{}", e.name))
        .collect();
    crate::reader::file_of(&names, "Common").map(str::to_owned)
}

/// Whether the common texture `t` is a map icon as `<Icon mapIcon>` shows one: the map screen's (`MapIcon*`), or another
/// of an icon's size ([`ICON_SIDE`] a side at most).
fn icon_sized(t: &content::textures::Brti) -> bool {
    t.name.starts_with(MAP_ICON_STEM) || (t.width <= ICON_SIDE && t.height <= ICON_SIDE)
}

/// Whether the common texture `t` is kept for the mods' UI: a plain 2D texture that is a map icon ([`icon_sized`]) or one
/// of the UI textures a Canvas draws.
fn kept(t: &content::textures::Brti) -> bool {
    t.kind == content::textures::Kind::Plain2d
        && (icon_sized(t) || api::services::images::UI_TEXTURES.contains(&t.name.as_str()))
}

/// The data of each texture of the file `b` that is [`kept`], copied out by its name, and how many are left out: no more
/// bytes are kept in all than the file has (a mod may serve the file, and thousands of its textures may name the same
/// data).
fn kept_data(b: &[u8]) -> (HashMap<String, (content::textures::Brti, Vec<u8>)>, usize) {
    let (mut raw, mut left_out) = (HashMap::new(), 0);
    let room = Room::of(b);
    for t in content::textures::brtis(b, b.len() as u64).unwrap_or_default() {
        if !kept(&t) {
            continue;
        }
        match t.bytes(b).filter(|d| room.take(d.len() as u64)) {
            Some(data) => drop(raw.insert(t.name.clone(), (t, data.to_vec()))),
            None => left_out += 1,
        }
    }
    (raw, left_out)
}

/// The map icons read once: the common textures' file read whole and decompressed, the data of those [`kept`] copied
/// out, the rest let go. Logged with its time.
fn read_map_icons() -> Result<MapIconSet, String> {
    let t0 = Instant::now();
    let rel = layout_common_file().ok_or("the game has no common layout textures (UI/Layout2Archive/Common...)")?;
    let b = HostGame::new().read_served(&rel).ok_or_else(|| format!("{rel}: it cannot be read or decompressed"))?;
    let read_ms = t0.elapsed().as_secs_f64() * 1e3;
    let (raw, left_out) = kept_data(&b);
    if left_out > 0 {
        host_sys::log::warn(&format!(
            "mods: map icons: {rel}: {left_out} icons left out: its textures name more data than the file has"
        ));
    }
    let kept_bytes: usize = raw.values().map(|(_, d)| d.len()).sum();
    host_sys::log::info(&format!(
        "mods: map icons: {rel} read ({} MiB, {read_ms:.0} ms), {} icons kept ({} KiB) in {:.0} ms",
        b.len() >> 20,
        raw.len(),
        kept_bytes >> 10,
        t0.elapsed().as_secs_f64() * 1e3
    ));
    Ok(MapIconSet { raw, decoded: HashMap::new(), decoded_bytes: 0 })
}

/// The game's item icons for `<Icon item>`, its map pictures for `<Image map>` and its map icons for `<Icon mapIcon>`
/// (`api::services::host::ItemIcons`): the file the game is served for the item's icon or the area's picture, its
/// first plain 2D texture's level 0 made RGBA8 by the renderer's decoder, or one of the layouts' common textures [`kept`]
/// (read once a run, [`read_map_icons`]). Only the map icons are kept (their data, and each one decoded); nothing is
/// written: the pixels go to the mods' UI snapshot, which only the renderer reads.
pub struct ItemIcons;

impl api::services::host::ItemIcons for ItemIcons {
    fn icon(&self, item: &str) -> Result<(u32, u32, Vec<u8>), String> {
        first_picture(&icon_file(item), "the game has no icon of that name", "its icon")
    }

    fn map_picture(&self, name: &str) -> Result<(u32, u32, Vec<u8>), String> {
        let game = HostGame::new();
        let b = content::read::map_picture_files(name)
            .iter()
            .find_map(|rel| game.read_served(rel))
            .ok_or_else(|| "the game has no map picture of that name".to_owned())?;
        let t = plain_2d(&b).ok_or_else(|| "its picture's file holds no picture Longshot reads".to_owned())?;
        if t.width > MAP_PICTURE_SIDE || t.height > MAP_PICTURE_SIDE {
            return Err(format!("its picture is {} x {} pixels: larger than Longshot reads", t.width, t.height));
        }
        let data = t.bytes(&b).ok_or_else(|| "its picture's file is cut short".to_owned())?;
        decode_waiting(&t, data, "its picture")
    }

    fn map_icon(&self, name: &str) -> Result<(u32, u32, Vec<u8>), String> {
        let mut icons = MAP_ICONS.lock().unwrap_or_else(PoisonError::into_inner);
        let set = match icons.get_or_insert_with(read_map_icons) {
            Ok(set) => set,
            Err(why) => return Err(why.clone()),
        };
        set.icon(name, |t, data| decode_waiting(t, data, "its icon"))
    }

    fn ui_texture(&self, name: &str) -> Result<(u32, u32, Vec<u8>), String> {
        let mut icons = MAP_ICONS.lock().unwrap_or_else(PoisonError::into_inner);
        let set = match icons.get_or_insert_with(read_map_icons) {
            Ok(set) => set,
            Err(why) => return Err(why.clone()),
        };
        if !set.raw.contains_key(name) {
            return Err("the game has no UI texture of that name".into());
        }
        set.texture(name, |t, data| decode_waiting(t, data, "its texture"))
    }
}

/// Whether a texture of `format` (a BNTX format: its type in the high byte) has one channel, R8 or BC4: the layouts'
/// masks, which they tint.
fn one_channel(format: u32) -> bool {
    matches!(format >> 8, 0x02 | 0x1d)
}

/// A one-channel mask as the decoder gives it (its value in red, green and blue, opaque) made white with the value its
/// alpha, so a tint colours it as the game's layouts do.
fn masked(px: &mut [u8]) {
    for p in px.as_chunks_mut::<4>().0 {
        p[3] = p[0];
        p[..3].fill(255);
    }
}

/// The game's textures by name for the mods' models (`api::services::host::GameTextures`): `Tex/<name>.bntx.zs` as the
/// game is served it, its level 0 made RGBA8 by the renderer's decoder. Nothing of it is kept or written: the pixels
/// go to the model the renderer draws.
pub struct GameTextures;

impl api::services::host::GameTextures for GameTextures {
    fn texture(&self, name: &str) -> Result<(u32, u32, Vec<u8>), String> {
        first_picture(&format!("Tex/{name}.bntx.zs"), "the game has no texture of that name", "its texture")
    }
}

/// How often each kind of line was asked for ([`log_some`]).
static SAID: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// Whether a line of this `kind` is logged now, and how many there were: the first 8, then every 500th. A mod may change a
/// colour for as long as the game runs, and each makes the same lines: they would push all else out of a report's tail.
fn log_some(kind: &str) -> Option<u64> {
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    let n = said.entry(kind.to_owned()).or_default();
    *n += 1;
    (*n <= 8 || n.is_multiple_of(500)).then_some(*n)
}

fn log(lines: Vec<(bool, String)>) {
    for (warn, line) in lines {
        if warn {
            host_sys::log::warn(&line);
        } else {
            host_sys::log::info(&line);
        }
    }
}

/// A replacement the renderer has been told of: its id and its strings stay good while the renderer's threads hold
/// them, whatever the packs are by then (see [`Told`]).
struct Known {
    r: textures::Replacement,
    name: Arc<CString>,
    mod_id: Arc<CString>,
}

/// How many recolours no longer on are kept, newest first, for the renderer's threads that still hold their ids (an image
/// queued for decoding, an upload that read the table before): each colour a mod sets is one. As many as four changes of
/// every recolour there can be at once, and the renderer lets a queued one go at its first look after a change. A dropped
/// one's image is refused, and its texture shows what is on now. A pack's are all kept: they are as many as its images,
/// and one switched off and on again has the images the renderer still holds.
const RETIRED_KEPT: usize = 4 * api::services::gfx_textures::RECOLOURS_MAX;

/// The replacements told, by id, and the ids of those on now. An id is never used twice, so one the renderer still
/// holds can only be found or be gone, never be another replacement. The strings the renderer reads
/// (`<file>:<name>`, the mod) are kept for the process, one each: they are as many as the game's textures and the mods.
#[derive(Default)]
struct Told {
    known: HashMap<u32, Known>,
    ids: HashMap<textures::Replacement, u32>,
    next: u32,
    now: Vec<u32>,
    /// The recolours' ids no longer on that are still kept, oldest first.
    retired: VecDeque<u32>,
    strings: HashMap<String, Arc<CString>>,
}

impl Told {
    fn string(&mut self, s: &str) -> Arc<CString> {
        let c = |s: &str| Arc::new(CString::new(s.replace('\0', "?")).unwrap_or_default());
        Arc::clone(self.strings.entry(s.to_owned()).or_insert_with(|| c(s)))
    }

    /// `replacements` are the ones on now: `true` when they are others than before.
    fn publish(&mut self, replacements: Vec<textures::Replacement>) -> bool {
        let now: Vec<u32> = replacements
            .into_iter()
            .map(|r| {
                if let Some(&id) = self.ids.get(&r) {
                    return id;
                }
                let id = self.next;
                self.next += 1;
                self.ids.insert(r.clone(), id);
                let (name, mod_id) = (self.string(&r.label), self.string(&r.mod_id));
                self.known.insert(id, Known { r, name, mod_id });
                id
            })
            .collect();
        let changed = now != self.now;
        let before = std::mem::replace(&mut self.now, now);
        // (a set: a pack may replace thousands)
        let on: HashSet<u32> = self.now.iter().copied().collect();
        self.retired.retain(|id| !on.contains(id));
        let recolour = |id: &u32| self.known.get(id).is_some_and(|k| k.r.recolour.is_some());
        self.retired.extend(before.into_iter().filter(|id| !on.contains(id) && recolour(id)));
        while self.retired.len() > RETIRED_KEPT {
            if let Some(k) = self.retired.pop_front().and_then(|id| self.known.remove(&id)) {
                self.ids.remove(&k.r);
            }
        }
        changed
    }
}

static TOLD: OnceLock<Mutex<Told>> = OnceLock::new();
/// 0 while no pack has replaced a texture in this run; another number each time the replacements change.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn told() -> std::sync::MutexGuard<'static, Told> {
    TOLD.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

fn publish(replacements: Vec<textures::Replacement>) {
    if told().publish(replacements) {
        GENERATION.fetch_add(1, Ordering::Release);
    }
}

/// Every replacement the last start or reload worked out, the title logo's live ones among them (on only while a logo
/// is set), and the logo's stamp they were last published with.
static FOUND: Mutex<Vec<textures::Replacement>> = Mutex::new(Vec::new());
static LOGO_PUBLISHED: AtomicU64 = AtomicU64::new(0);
/// The start asked for the title logo's live replacements (a reload asks again).
static TITLE_LOGO_ASKED: AtomicBool = AtomicBool::new(false);

/// `found` (`None`: the last ones) published with the logo as it is now: its live replacements left out while none is
/// set, else stamped with it, so a new logo is another replacement (another id) to the renderer.
fn publish_with_logo(found: Option<Vec<textures::Replacement>>) {
    let mut kept = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = found {
        *kept = found;
    }
    let logo = textures::title_logo_stamp();
    LOGO_PUBLISHED.store(logo, Ordering::Release);
    publish(with_logo(&kept, logo));
}

/// Of `found`, those on with the logo's stamp `logo`. 0, none set: the live ones left out. Else the live ones stamped
/// so, and no recolour of a texture with the same data: the renderer knows a replacement by its data, and the logo a mod
/// set is what shows there until it is cleared.
fn with_logo(found: &[textures::Replacement], logo: u64) -> Vec<textures::Replacement> {
    if logo == 0 {
        return found.iter().filter(|r| r.live.is_none()).cloned().collect();
    }
    let live: HashSet<(u64, u64)> = found.iter().filter(|r| r.live.is_some()).map(|r| (r.size, r.hash)).collect();
    found
        .iter()
        .filter(|r| r.recolour.is_none() || !live.contains(&(r.size, r.hash)))
        .map(|r| if r.live.is_some() { textures::Replacement { stamp: (logo, 0), ..r.clone() } } else { r.clone() })
        .collect()
}

fn publish_found(found: Vec<textures::Replacement>) {
    publish_with_logo(Some(found));
}

/// The game's cache folder of the mods, the packs and recolours on now, and what [`reload`] was last asked for.
static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();
type Wanted = (Vec<textures::Pack>, Vec<textures::Recolour>);
static NOW: Mutex<Option<Wanted>> = Mutex::new(None);
static ASKED: Mutex<Option<Asked>> = Mutex::new(None);
static RELOADING: Mutex<bool> = Mutex::new(false);
/// What the last look at the packs found, for the recolours' changes until the next.
static SCAN: Mutex<Option<textures::Scan>> = Mutex::new(None);
/// The texture index, once read: the same for the run (it is of the game's own files).
static INDEX: OnceLock<Arc<content::textures::Index>> = OnceLock::new();

struct Asked {
    wanted: Wanted,
    /// The packs or the files served changed: they are looked at again. Not when only the recolours did.
    scan: bool,
}

/// The texture index, once a pack or a recolour had it read. Any thread.
pub fn index() -> Option<&'static Arc<content::textures::Index>> {
    INDEX.get()
}

/// What a look found, kept for the recolours' next change.
fn keep(scan: textures::Scan) {
    if let Some(ix) = scan.index() {
        let _ = INDEX.set(Arc::clone(ix));
    }
    *SCAN.lock().unwrap_or_else(PoisonError::into_inner) = Some(scan);
}

/// The packs and recipes worked out (`packs`: the loader's [`api::loader::Loader::texture_packs`]) and kept for the
/// renderer, before it starts; the upscale jobs not done written on a thread of their own. Once.
/// `title_logo`: the title screen's logo's textures are live replacements too (`api::textures::set_title_logo`).
pub fn start(game_dir: &Path, packs: &[textures::Pack], title_logo: bool) {
    TITLE_LOGO_ASKED.store(title_logo, Ordering::Relaxed);
    let cache_dir = game_dir.join("modcache");
    let _ = CACHE_DIR.set(cache_dir.clone());
    let game = HostGame::new();
    *NOW.lock().unwrap_or_else(PoisonError::into_inner) = Some((packs.to_vec(), Vec::new()));
    let mut state = textures::start(&OsDisk, &game, &cache_dir, packs, &[], title_logo);
    log(std::mem::take(&mut state.log));
    textures::set_start_recipes(std::mem::take(&mut state.recipes));
    publish_found(std::mem::take(&mut state.replacements));
    keep(std::mem::take(&mut state.scan));
    let jobs = std::mem::take(&mut state.jobs);
    if jobs.is_empty() {
        return;
    }
    let spawned = std::thread::Builder::new().name("lsmod-upscale".into()).spawn(move || {
        for job in jobs {
            log(textures::write_job(&OsDisk, &game, &cache_dir, job));
        }
    });
    if spawned.is_err() {
        host_sys::log::warn("texture packs: the upscale jobs' thread could not start: their jobs are not written");
    }
}

/// The packs (`None`: those on now) and the mods' recolours (`None`: those on now) worked out again while the game
/// runs, off the game's threads: the renderer takes them once they are. A later call before that is done takes its
/// place. With recolours alone the packs are not looked at again. Recipes and upscale jobs stay the start's.
pub fn reload(packs: Option<Vec<textures::Pack>>, recolours: Option<Vec<textures::Recolour>>) {
    let Some(cache_dir) = CACHE_DIR.get() else { return };
    let mut reloading = RELOADING.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let scan = packs.is_some() || recolours.is_none();
        let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
        let (was_packs, was_recolours) = now.take().unwrap_or_default();
        let wanted = (packs.unwrap_or(was_packs), recolours.unwrap_or(was_recolours));
        *now = Some(wanted.clone());
        let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
        // (one not begun yet that was to look at the packs: this one does in its place)
        let scan = scan || asked.as_ref().is_some_and(|a| a.scan);
        *asked = Some(Asked { wanted, scan });
    }
    if *reloading {
        return;
    }
    let spawned = std::thread::Builder::new().name("lsmod-texpacks".into()).spawn(move || {
        loop {
            let asked = {
                // (both locks, as the caller takes them: a call between the last take and the end is not lost)
                let mut reloading = RELOADING.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(asked) = ASKED.lock().unwrap_or_else(PoisonError::into_inner).take() else {
                    *reloading = false;
                    return;
                };
                asked
            };
            let (packs, recolours) = &asked.wanted;
            ORIGINALS.lock().unwrap_or_else(PoisonError::into_inner).set_on(!recolours.is_empty());
            let t0 = std::time::Instant::now();
            let kept = SCAN.lock().unwrap_or_else(PoisonError::into_inner).take().filter(|_| !asked.scan);
            let (how, scan, replacements, mut lines) = if let Some(mut scan) = kept {
                let (r, l) = scan.recoloured(&OsDisk, &HostGame::new(), cache_dir, recolours);
                ("", scan, r, l)
            } else {
                let title_logo = TITLE_LOGO_ASKED.load(Ordering::Relaxed);
                let s = textures::start(&OsDisk, &HostGame::new(), cache_dir, packs, recolours, title_logo);
                (" with the packs", s.scan, s.replacements, s.log)
            };
            keep(scan);
            if !recolours.is_empty()
                && let Some(n) = log_some("worked out")
            {
                lines.push((
                    false,
                    format!(
                        "texture recolours: {} worked out{how} in {:.1} ms ({n} so far)",
                        recolours.len(),
                        t0.elapsed().as_secs_f64() * 1e3
                    ),
                ));
            }
            log(lines);
            publish_found(replacements);
        }
    });
    if spawned.is_err() {
        host_sys::log::warn("texture packs: no thread to read them again: they apply at the next start");
    } else {
        *reloading = true;
    }
}

/// [`reload`] with the packs and recolours on now, when a recolour is on: the files the layers serve changed, and a
/// recolour's numbers are those of the texture served (with no recolour, the packs' own change says when).
pub fn reload_if_recoloured() {
    let any = NOW.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(|(_, r)| !r.is_empty());
    if any {
        reload(None, None);
    }
}

/// The largest side a pack's image is given at (`game_texture_replacement_image`'s `max_side` 0).
pub const GAME_TEXTURE_PACK_MAX_SIDE: u32 = 8192;
const _: () = assert!(GAME_TEXTURE_PACK_MAX_SIDE == content::textures::MAX_SIDE);

/// `game.h`'s `GameTextureReplacement`.
#[repr(C)]
pub struct GameTextureReplacement {
    /// The data's full hash.
    pub hash: u64,
    /// Its signature.
    pub signature: u64,
    /// Its size.
    pub size: u64,
    /// `<file>:<name>`.
    pub name: *const c_char,
    /// The mod.
    pub mod_id: *const c_char,
    /// The replacement's id, for [`game_texture_replacement_image`]: one for these bytes and this image.
    pub id: u32,
}

/// 0 while no pack has replaced a texture in this run, else a number that changes when the replacements do. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_texture_replacements_generation() -> u64 {
    // (the title logo changed since it was published: the replacements again, with it)
    if textures::title_logo_stamp() != LOGO_PUBLISHED.load(Ordering::Acquire) {
        publish_with_logo(None);
    }
    GENERATION.load(Ordering::Acquire)
}

/// The `i`th replacement on now: 1 with it in `*out` (its strings live as long as the process), 0 past the last.
/// Any thread.
///
/// # Safety
///
/// `out` must be null or writable for one `GameTextureReplacement`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_texture_replacement(i: c_int, out: *mut GameTextureReplacement) -> c_int {
    let (Ok(i), false) = (usize::try_from(i), out.is_null()) else { return 0 };
    let told = told();
    let Some((&id, k)) = told.now.get(i).and_then(|id| Some((id, told.known.get(id)?))) else { return 0 };
    // SAFETY: the caller's contract: out is writable. The strings' bytes stay where they are for the process (a
    // CString's heap bytes do not move) in `strings`, which nothing is taken out of.
    unsafe {
        out.write(GameTextureReplacement {
            hash: k.r.hash,
            signature: k.r.signature,
            size: k.r.size,
            name: k.name.as_ptr(),
            mod_id: k.mod_id.as_ptr(),
            id,
        });
    }
    1
}

/// The recoloured textures as the game has them, for their next colour.
static ORIGINALS: Mutex<textures::Originals> = Mutex::new(textures::Originals::new());

/// The images handed to the renderer, by their pixels' address, until it gives them back.
static IMAGES: Mutex<Option<HashMap<usize, Vec<u8>>>> = Mutex::new(None);

/// The image of the replacement with `id` decoded to RGBA8 (`*w` x `*h`, at most `max_side` a side; 0: the most), given back with
/// `game_texture_replacement_free`; null when it cannot be read (the log says why). Any thread.
///
/// # Safety
///
/// `w` and `h` must be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_texture_replacement_image(
    id: u32,
    max_side: u32,
    w: *mut u32,
    h: *mut u32,
) -> *mut c_void {
    let Some(r) = told().known.get(&id).map(|k| k.r.clone()) else { return core::ptr::null_mut() };
    if w.is_null() || h.is_null() {
        return core::ptr::null_mut();
    }
    let t0 = std::time::Instant::now();
    let mut warn = Vec::new();
    // (a live one: the logo a mod set; none set any more, the game's own)
    let got = if r.live.is_some() {
        match textures::live_image(&r, max_side) {
            None => return core::ptr::null_mut(),
            Some(got) => got,
        }
    } else {
        let mut kept = ORIGINALS.lock().unwrap_or_else(PoisonError::into_inner);
        textures::image(&OsDisk, &HostGame::new(), &r, max_side, &mut kept, &mut warn)
    };
    match got {
        Ok(img) => {
            for w in warn {
                if log_some(&format!("{}: {}: warned", r.mod_id, r.label)).is_some() {
                    host_sys::log::warn(&format!("texture recolours: {}: {}: {w}", r.mod_id, r.label));
                }
            }
            if r.recolour.is_some()
                && let Some(n) = log_some("made")
            {
                host_sys::log::info(&format!(
                    "texture recolours: {}: {} made in {:.1} ms ({}x{}; {n} so far)",
                    r.mod_id,
                    r.label,
                    t0.elapsed().as_secs_f64() * 1e3,
                    img.width,
                    img.height
                ));
            }
            // SAFETY: the caller's contract: w and h are writable.
            unsafe {
                w.write(img.width);
                h.write(img.height);
            }
            let mut px = img.rgba;
            let p = px.as_mut_ptr();
            IMAGES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(HashMap::new)
                .insert(p as usize, px);
            p.cast()
        }
        Err(why) => {
            // (a pack's image fails once; a recolour may at each colour)
            if r.recolour.is_some() && log_some(&format!("{}: {}: failed", r.mod_id, r.label)).is_none() {
                return core::ptr::null_mut();
            }
            let what = if r.recolour.is_some() {
                format!("its recolour of {}", r.label)
            } else if r.live.is_some() {
                "the logo a mod set".to_owned()
            } else {
                r.image.display().to_string()
            };
            host_sys::log::warn(&format!(
                "texture packs: {}: {what}: {why} (the game's own texture is drawn)",
                r.mod_id
            ));
            core::ptr::null_mut()
        }
    }
}

/// An image `game_texture_replacement_image` gave, given back. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_texture_replacement_free(pixels: *mut c_void) {
    if let Some(m) = IMAGES.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        m.remove(&(pixels as usize));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A common textures' file whose icons all name the same data: no more of it is kept than the file has.
    #[test]
    fn icons_of_the_same_data_are_kept_no_further_than_their_file() {
        use content::assets::bntx;
        let px = vec![9; 64 * 64 * 4];
        let one = bntx::from_rgba("MapIconOne", bntx::format::RGBA8_UNORM, [2, 3, 4, 5], &px, 64, 64).unwrap();
        let (kept, left_out) = kept_data(&one);
        assert_eq!(left_out, 0);
        assert_eq!(kept.keys().collect::<Vec<_>>(), ["MapIconOne"]);
        let u64_at = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) as usize;
        let brti = u64_at(&one, u64_at(&one, 0x28));
        let (mut b, mut table) = (one.clone(), Vec::new());
        for i in 0..100 {
            // (the texture's record again, under a name of its own)
            let name = format!("MapIcon{i:03}");
            let at = b.len();
            b.extend_from_slice(&one[brti..brti + 0xA0]);
            b[at + 0x60..at + 0x68].copy_from_slice(&((at + 0xA0) as u64).to_le_bytes());
            b.extend((name.len() as u16).to_le_bytes());
            b.extend(name.bytes());
            table.extend((at as u64).to_le_bytes());
        }
        let at = b.len() as u64;
        b.extend(table);
        b[0x24..0x28].copy_from_slice(&100u32.to_le_bytes());
        b[0x28..0x30].copy_from_slice(&at.to_le_bytes());
        assert_eq!(content::textures::brtis(&b, b.len() as u64).unwrap().len(), 100);
        let (raw, left_out) = kept_data(&b);
        assert_eq!(raw.len() + left_out, 100, "each kept or counted");
        let bytes: usize = raw.values().map(|(_, d)| d.len()).sum();
        assert!(!raw.is_empty() && bytes <= b.len(), "{bytes} bytes kept of a file of {}", b.len());
    }

    fn replacement(hash: u64, stamp: u64) -> textures::Replacement {
        textures::Replacement {
            hash,
            signature: 1,
            size: 64,
            image: PathBuf::from("/p/mods/pack/textures/a.png"),
            label: "Tex/A:A".into(),
            mod_id: "a/pack".into(),
            stamp: (10, stamp),
            recolour: None,
            live: None,
            width: 4,
            height: 4,
        }
    }

    fn recolour(hash: u64, colour: u64) -> textures::Replacement {
        let [r, g, ..] = colour.to_le_bytes();
        let made = textures::Recoloured {
            file: "Tex/A".into(),
            name: "A".into(),
            shape: texture("A", 4, 4).shape(),
            parts: vec![content::textures::tint::Spec { to: [r, g, 0], ..Default::default() }],
        };
        textures::Replacement { image: PathBuf::new(), recolour: Some(made), ..replacement(hash, 0) }
    }

    fn texture(name: &str, width: u32, height: u32) -> content::textures::Brti {
        content::textures::Brti {
            name: name.into(),
            format: 0,
            width,
            height,
            levels: 1,
            kind: content::textures::Kind::Plain2d,
            layers: 1,
            data: 0,
            size: 0,
            gobs: 0,
        }
    }

    fn icon_set(sides: &[(&str, u32)]) -> MapIconSet {
        let raw =
            sides.iter().map(|&(name, side)| (name.to_owned(), (texture(name, side, side), Vec::new()))).collect();
        MapIconSet { raw, decoded: HashMap::new(), decoded_bytes: 0 }
    }

    #[test]
    fn the_map_icons_and_the_other_common_textures_of_an_icons_size_are_kept() {
        assert!(kept(&texture("MapIconTreasure_00", 128, 128)));
        assert!(kept(&texture("OcarinaMelodyIcon_00", 107, 107)), "a song's note");
        assert!(kept(&texture("DataFileImportantIcon_03", 133, 133)), "a medallion");
        assert!(kept(&texture("NextActionWinBg_00", 1200, 269)), "a UI texture a Canvas draws");
        assert!(!kept(&texture("MenuBgA_00", 6133, 1467)), "a menu's background");
        assert!(!kept(&texture("Wide_00", ICON_SIDE + 1, 8)) && !kept(&texture("Tall_00", 8, ICON_SIDE + 1)));
        let cube = content::textures::Brti { kind: content::textures::Kind::Cube, ..texture("Small_00", 8, 8) };
        assert!(!kept(&cube), "not a plain 2D texture");
    }

    #[test]
    fn a_map_icon_over_the_uis_side_is_refused_before_it_is_decoded() {
        let mut set = icon_set(&[("MapIconBig", MAP_ICON_SIDE + 1), ("MapIconOk", 8)]);
        let decode =
            |t: &content::textures::Brti, _: &[u8]| Ok((t.width, t.height, vec![0; (t.width * t.height * 4) as usize]));
        let never = |_: &content::textures::Brti, _: &[u8]| -> Result<_, String> { panic!("decoded") };
        assert!(set.icon("MapIconBig", never).unwrap_err().contains("larger"));
        assert!(set.decoded.is_empty() && set.decoded_bytes == 0);
        assert_eq!(set.icon("MapIconOk", decode).unwrap().0, 8);
        assert_eq!(set.decoded_bytes, 8 * 8 * 4);
        assert!(set.icon("MapIconOk", never).is_ok(), "the second ask is the kept one");
    }

    #[test]
    fn a_kept_texture_is_one_image_whoever_asks_a_mask_white_and_a_large_ui_texture_no_map_icon() {
        let mut set = icon_set(&[("QuestionIcon_00", 2), ("NextActionWinBg_00", ICON_SIDE + 1)]);
        set.raw.get_mut("QuestionIcon_00").unwrap().0.format = 0x1d01;
        let grey = |t: &content::textures::Brti, _: &[u8]| {
            Ok((t.width, t.height, vec![128; (t.width * t.height * 4) as usize]))
        };
        let icon = set.icon("QuestionIcon_00", grey).unwrap();
        assert_eq!(icon.2[..4], [255, 255, 255, 128], "a one-channel map icon: white, its grey the alpha");
        let twice = |_: &content::textures::Brti, _: &[u8]| -> Result<_, String> { panic!("decoded twice") };
        assert_eq!(set.texture("QuestionIcon_00", twice).unwrap(), icon, "a UI texture's ask after it: the image kept");
        assert!(set.icon("NextActionWinBg_00", grey).is_err(), "a UI texture past an icon's size is no map icon");
        assert!(set.texture("NextActionWinBg_00", grey).is_ok(), "but stays a UI texture");
    }

    #[test]
    fn a_one_channel_ui_texture_is_a_white_mask_its_grey_the_alpha() {
        assert!(one_channel(0x0201) && one_channel(0x1d01), "R8 and BC4");
        assert!(!one_channel(0x0b01) && !one_channel(0x1a01) && !one_channel(0x1e01), "RGBA8, BC1, BC5: their colours");
        let mut px = vec![0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255];
        masked(&mut px);
        assert_eq!(px, [255, 255, 255, 0, 255, 255, 255, 128, 255, 255, 255, 255]);
    }

    #[test]
    fn the_decoded_map_icons_stay_within_their_budget() {
        let side = 1024; // 4 MiB each
        let names: Vec<String> = (0..6).map(|i| format!("MapIcon{i}")).collect();
        let mut set = icon_set(&names.iter().map(|n| (n.as_str(), side)).collect::<Vec<_>>());
        let decode =
            |t: &content::textures::Brti, _: &[u8]| Ok((t.width, t.height, vec![0; (t.width * t.height * 4) as usize]));
        for n in &names {
            assert!(set.icon(n, decode).is_ok(), "an icon past the budget is still answered");
        }
        assert!(set.decoded_bytes <= MAP_ICONS_DECODED_BYTES);
        assert_eq!(set.decoded.len(), MAP_ICONS_DECODED_BYTES / (1024 * 1024 * 4));
    }

    #[test]
    fn a_replacements_id_stays_while_the_packs_change_and_an_edited_image_gets_another() {
        let mut t = Told::default();
        assert!(!t.publish(Vec::new()), "no pack: nothing changed");
        assert!(t.publish(vec![replacement(1, 0), replacement(2, 0)]));
        assert_eq!(t.now, [0, 1]);
        assert!(!t.publish(vec![replacement(1, 0), replacement(2, 0)]), "the same again");
        assert!(t.publish(vec![replacement(2, 0)]), "a pack switched off");
        assert_eq!(t.now, [1]);
        assert!(t.publish(vec![replacement(1, 5), replacement(2, 0)]), "an image edited");
        assert_eq!(t.now, [2, 1]);
        assert_eq!(t.known.len(), 3, "the old image's entry stays for the renderer's threads");
    }

    #[test]
    fn thousands_of_colours_keep_a_bounded_number_of_records_and_ids_are_never_reused() {
        let mut t = Told::default();
        for i in 0..1500 {
            assert!(t.publish(vec![recolour(7, i)]));
            assert_eq!(t.now, [i as u32], "a new id each time");
        }
        assert_eq!(t.known.len(), RETIRED_KEPT + 1);
        assert_eq!(t.ids.len(), t.known.len());
        assert_eq!(t.strings.len(), 2, "the strings are kept once");
        assert!(t.known.contains_key(&1499) && !t.known.contains_key(&0));
        let back = recolour(7, 1490);
        assert!(t.publish(vec![back]), "a retired one on again");
        assert_eq!(t.now, [1490], "keeps its id");
        assert!(!t.retired.contains(&1490));
    }

    #[test]
    fn a_pack_of_any_size_switched_off_and_on_keeps_its_ids_whatever_colours_came_between() {
        let mut t = Told::default();
        let pack = || (0..200).map(|i| replacement(i, 0)).collect::<Vec<_>>();
        t.publish(pack());
        let ids = t.now.clone();
        for i in 0..=RETIRED_KEPT as u64 {
            t.publish(vec![recolour(9000, i)]);
        }
        t.publish(pack());
        assert_eq!(t.now, ids);
    }

    #[test]
    fn every_recolour_changed_at_once_keeps_the_ids_the_renderer_may_still_ask_for() {
        let all = |c: u64| (0..api::services::gfx_textures::RECOLOURS_MAX as u64).map(|h| recolour(h, c)).collect();
        let mut t = Told::default();
        t.publish(all(0));
        let queued = t.now.clone();
        for c in 1..=4 {
            t.publish(all(c));
            assert!(queued.iter().all(|id| t.known.contains_key(id)), "{c} changes later");
        }
        t.publish(all(5));
        assert!(!queued.iter().any(|id| t.known.contains_key(id)), "then they go");
    }

    #[test]
    fn a_kind_of_line_is_logged_a_few_times_then_seldom() {
        let logged = (0..1200).filter_map(|_| log_some("a test's")).collect::<Vec<_>>();
        assert_eq!(logged, [1, 2, 3, 4, 5, 6, 7, 8, 500, 1000]);
        assert_eq!(log_some("another's"), Some(1));
    }

    #[test]
    fn the_logos_replacements_are_on_while_one_is_set_and_new_with_each() {
        let pack = replacement(1, 0);
        let logo = textures::Replacement { live: Some(textures::Live::Logo), ..replacement(2, 0) };
        let found = [pack.clone(), logo];
        let mut t = Told::default();
        assert_eq!(with_logo(&found, 0), [pack], "none set: the pack's alone");
        assert!(t.publish(with_logo(&found, 0)));
        assert!(t.publish(with_logo(&found, 2)), "a logo set");
        assert_eq!(t.now, [0, 1]);
        assert!(!t.publish(with_logo(&found, 2)), "the same logo");
        assert!(t.publish(with_logo(&found, 3)), "another logo is another replacement to the renderer");
        assert_eq!(t.now, [0, 2]);
        assert!(t.publish(with_logo(&found, 0)), "put back");
        assert_eq!(t.now, [0]);
    }
    #[test]
    fn a_set_logo_shows_over_a_recolour_of_its_texture_until_it_is_cleared() {
        let logo = textures::Replacement { live: Some(textures::Live::Logo), ..replacement(2, 0) };
        let (on_logo, elsewhere) = (recolour(2, 7), recolour(3, 7));
        let found = [logo.clone(), on_logo.clone(), elsewhere.clone()];
        assert_eq!(with_logo(&found, 0), [on_logo, elsewhere.clone()], "none set: both recolours");
        let set = textures::Replacement { stamp: (5, 0), ..logo };
        assert_eq!(with_logo(&found, 5), [set, elsewhere], "set: the logo, and the other texture's recolour");
    }
}
