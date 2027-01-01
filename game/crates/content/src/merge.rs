//! The merged-file step: files made on this PC from the RomFS layers and the parts the mods ship, served in the place
//! of the files they are made of. Ported in its role from `host/romfs_merge.c` (Modding API spec 6.1); the loader runs
//! it once every layer is added and before the resource size table is fitted (`Loader::publish_layers`), so the size
//! table sizes the files made. docs/modding/files.md is the mod author's guide.
//!
//! **The parts** ([`Parts`]), each with its mod's layer:
//!
//! - **Asset patches** (`crate::binpatch`): a mod's `romfs/<path>.lspatch`, a binary patch of the game's own file at
//!   `<path>`. Applied first, onto the game's own file (never what a mod lower in the list serves: the patch names
//!   the original's hash, and a mod's copy is not it), and the result made the mod's copy of `<path>` in its layer
//!   ([`Builder::add_made`]), as if the mod shipped that file whole: the last layer's copy is served, an archive
//!   several mods have is made one of the copies, and member files and typed patches go into it as into any file.
//!   A mod that ships both the file and its patch: the file. A patch made from another version of the game's file
//!   (the game was updated), or damaged, is not applied: the log names it, and the path is served as it would be
//!   without it. A patch whose head names its sources is made of those instead, wherever it is served: game files, and
//!   what other asset patches of its own mod make, each made first (`crate::asset_patch`).
//! - **Member files**: a mod's `romfs/<archive>/<member>`, a folder named as an archive (its name ends in `.zs`). The
//!   member's new bytes go into that archive (added when it lacks it) and into every other pack of the game's that
//!   carries a member of that path (replaced only there): the game loads a file by its path once, from whichever pack
//!   it reads first, so every copy has to agree. Two mods' member files of one path: the last layer's is used.
//! - **Typed patches** (`crate::patch`): a mod's `patches/<any path>.json`, and the patches its content stage wrote
//!   (`patches/` of the stage's folder). A patch's target is a file of the RomFS (what the layers serve, or the game's
//!   own) or else a member of the packs, changed in every pack that carries it. The patches of one target apply in the
//!   layers' order, each mod's in its files' paths' order, onto the file the layers serve (or the member a member file
//!   puts in); a mod lower in the list that serves the whole file wins over the patches of mods above it (for a pack's
//!   member: only when its copy changes that member). Two mods that write one key to different effects are a conflict,
//!   said in the log. A texts patch changes a text archive (`crate::text`); every other kind a BYML file.
//! - **Archives several mods ship whole** (the C's `merge_archives` in `host/mods.c`): a path two or more layers have,
//!   whose game file is a SARC archive (its path ends in `.zs`), is made one archive of all the copies
//!   ([`sarc::merge`]): each member from the copy that changed it from the game's, the lowest in the list where several
//!   did (said in the log as a conflict). Made first, so the member files and patches go into the archive made.
//!   A copy that cannot be read, or an archive that would be too large, leaves the lowest mod's whole copy served.
//! - **Packs a mod ships whole**: each member a mod's copy of a pack changes from the game's goes into the game's other
//!   packs that carry the same member, as a member file does and for its reason (the game keeps the copy it reads
//!   first), before the member files and the patches, the last layer's change first ([`Step::shared`]). Only replaced,
//!   and only where the game's own copy is the one the mod changed. A mod's changes go into a pack together or not at
//!   all: into none that has its own copy of one of them, that a mod took one out of, that lacks a member one newly
//!   names (a load of an actor whose behaviour tree names one that is not there never ends), or that a lower mod's
//!   change of one stays out of. One mod's packs that change a member to different bytes are each served as they are.
//!   A pack an IPS patch is applied to takes none, and what the patch changes stays in it. A mod with a pack that
//!   cannot be read gives none, and one whose copy of a pack is not served (the copies cannot be made one) has no part
//!   in that pack.
//! - **New packs** of the content stage (`packs/<name>.txt`, `crate::pack`): the pack of the actor a new actor copies,
//!   as the layers serve it once every member and patch is in, made the new actor's pack and served at
//!   `Pack/Actor/<name>.pack.zs`.
//!
//! **The cache.** Each file made is written in `modcache/files/` under a name of the content it is made of (an asset
//! patch's: the patch's bytes, which name the original's and the result's SHA-256; a patched file's: the file it was made of and the patches' texts; an archive's: its members put; a new pack's: its bytes),
//! so a start with the same files finds it made and writes nothing. Which of the game's packs carry which members is
//! read once, when a member file, a member's patch or a whole pack's change first needs it, and kept in
//! `modcache/members.txt` (by the packs' paths and sizes, and the game's build). Which of a map's compounds hold the
//! actors its patches remove or move is kept the same way, in `modcache/files/<key>.<map>.tiles`. With no part and no
//! pack in any mod this step reads and writes nothing.
//!
//! An archive made of several copies has a record beside it (`<file>.txt`: the made file's size and hash, what each
//! copy gave and the conflicts). The copies are still named by their sizes and times of writing, not by their bytes. A
//! start whose copies have the same sizes and times reads none of them when the made file's size, then its hash, match
//! the record, and still says the conflicts (a pack's copies are read all the same, for what each changes in other
//! packs). A made file that was damaged or replaced is made again.
//!
//! A new pack's model and animations are checked against it before it is served (a model of the mod's, or a game
//! model of `content.modelOf`'s: [`crate::assets::model_check`], [`crate::assets::skeleton_check`],
//! [`crate::assets::anim_check`]); a model that cannot be used leaves the actor out, said in the log. Its skin (the
//! spec's `skin` lines) is made after it: the copied model with the skin's textures, and each image made a BNTX, served
//! under the skin's project. A tree that adds nodes is checked against the game's tree schema, which the content stage
//! makes ([`ainb_schema`]).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::asb::{Game, Note, Play};
use crate::asset_patch::{Found, Resolver};
use crate::byml::Document;
use crate::fnv::{SEED, mix, mix_str};
use crate::json::Json;
use crate::layers::{self, Builder};
use crate::patch::{Conflict, OpFailure, OpKind, Patch, PatchKind, PatchOp, PatchUse};
use crate::sarc::{self, Put, PutStatus};
use crate::text::{self, Tags};

/// The made files' folder in `modcache/`.
pub const FILES_DIR: &str = "files";
/// The record of which game packs carry which members, in `modcache/`.
pub const MEMBERS_FILE: &str = "members.txt";
/// The record's first line.
const MEMBERS_RECORD: &str = "longshot pack members 1";
/// Bytes of a file read (an archive, a member file, a pack): the game's largest pack is 24 MiB.
pub const PART_MAX: usize = 256 << 20;
/// Bytes of a patch file read (it must be shorter than [`crate::patch::MAX`]).
const PATCH_MAX: usize = crate::patch::MAX;
/// How deep the game's `Pack/` folder is walked.
const PACK_DEPTH: usize = 8;
/// Lines of conflicts and failures logged, at most.
const LINES: usize = 32;
/// The first line of the record beside an archive made of several mods' copies. A new line makes the old records
/// (and the cache files named from them) unused, so a file made before the size and hash were kept is made again.
const ARCHIVE_RECORD: &str = "longshot archive merge 2";
/// Members several mods changed that the log names, an archive.
const CLASH_LINES: usize = 16;
/// Lines [`Step::shared_said`] says at most, and the names of members one lists.
const SHARED_LINES: usize = 10;
const SHARED_NAMES: usize = 8;
/// Bytes of a clash's member name the log and the record keep.
const CLASH_NAME: usize = 160;
/// Packs the step keeps unpacked as the layers serve them: a member's pack is read to see who changes the member, to
/// take the member, then to put it back. At most this many bytes of them, whatever their count, and always the last one.
const UNPACKED_MAX: usize = 256 << 20;
/// Bytes of a made file [`HostRom`] reads at a time to hash it ([`Rom::host_hash`]).
const HASH_PIECE: usize = 1 << 20;

/// The first part of an asset patch's made file's name: a new one makes the files made before unused.
const ASSET_RECORD: &str = "longshot asset patch 2";

/// A clash's member name for one log line and one record line: the first [`CLASH_NAME`] bytes, each control character
/// (below `0x20`, or `0x7f`) turned into `?`.
fn clash_name(member: &[u8]) -> String {
    let cut = &member[..member.len().min(CLASH_NAME)];
    let safe: Vec<u8> = cut.iter().copied().map(|b| if b < 0x20 || b == 0x7f { b'?' } else { b }).collect();
    String::from_utf8_lossy(&safe).into_owned()
}

/// The made file's path in `files_dir` for a file of the RomFS and the key of what it is made from.
fn made_path(files_dir: &Path, rel: &str, key: u64) -> PathBuf {
    files_dir.join(format!("{key:016x}.{}", leaf(rel)))
}

/// A file an asset patch made: in the cache, under the key of the patch's bytes.
#[derive(Debug, Clone)]
struct AssetMade {
    path: PathBuf,
    key: u64,
}

/// The mods' asset patches, for [`Resolver`]: what it makes is kept in the cache, and found there at the next start.
struct AssetFiles<'a> {
    rom: &'a dyn Rom,
    files_dir: PathBuf,
    /// Each patch by its layer and key, and whether the layer ships the file whole.
    patches: BTreeMap<(usize, String), (&'a AssetPatch, bool)>,
    written: Cell<usize>,
}

impl<'a> AssetFiles<'a> {
    fn new(rom: &'a dyn Rom, files_dir: &Path, b: &Builder<'_>, patches: &'a [AssetPatch]) -> AssetFiles<'a> {
        let patches = patches
            .iter()
            .map(|a| {
                let key = layers::key(&a.rel);
                // (the layer's own copy is the file it applies onto, when its content made one there; any other is
                // shipped)
                let own = |c: &layers::LayerCopy| c.layer == a.layer && !c.made && Some(&c.host) != a.onto.as_ref();
                let whole = b.find(&key).is_some_and(|e| e.copies().iter().any(own));
                ((a.layer, key), (a, whole))
            })
            .collect();
        AssetFiles { rom, files_dir: files_dir.to_owned(), patches, written: Cell::new(0) }
    }

    fn get(&self, layer: usize, key: &str) -> Option<&(&'a AssetPatch, bool)> {
        self.patches.get(&(layer, key.to_owned()))
    }

    fn place(&self, rel: &str, patch: &[u8]) -> AssetMade {
        let key = mix(mix_str(SEED, ASSET_RECORD), patch);
        AssetMade { path: made_path(&self.files_dir, rel, key), key }
    }
}

impl crate::asset_patch::Files for AssetFiles<'_> {
    type Made = AssetMade;
    fn find(&self, layer: usize, key: &str) -> Found {
        self.get(layer, key)
            .map_or_else(Found::default, |(a, whole)| Found { patch: Some(a.rel.clone()), whole: *whole })
    }
    fn patch(&self, layer: usize, key: &str) -> Option<Vec<u8>> {
        self.rom.host(&self.get(layer, key)?.0.host, false)
    }
    fn game(&self, rel: &str) -> Option<Vec<u8>> {
        self.rom.game_original(rel)
    }
    fn onto(&self, layer: usize, key: &str) -> Option<Result<Vec<u8>, String>> {
        let a = self.get(layer, key)?.0;
        let file = a.onto.as_deref()?;
        let why = || format!("the copy its content made of {} cannot be read", a.rel);
        Some(self.rom.host(file, is_zs(&a.rel)).ok_or_else(why))
    }
    fn made(&self, rel: &str, patch: &[u8], head: &crate::binpatch::Head) -> Option<AssetMade> {
        let at = self.place(rel, patch);
        // (served only when it is the result the patch names: damaged or cut short, it is made again)
        let there = self.rom.exists(&at.path) && self.rom.host(&at.path, is_zs(rel)).is_some_and(|d| head.makes(&d));
        there.then_some(at)
    }
    fn keep(&self, rel: &str, patch: &[u8], data: Rc<Vec<u8>>) -> Result<AssetMade, String> {
        let at = self.place(rel, patch);
        if !put(self.rom, &at.path, &data, is_zs(rel)) {
            return Err(format!("{} cannot be written", at.path.display()));
        }
        self.written.set(self.written.get() + 1);
        Ok(at)
    }
    fn load(&self, rel: &str, made: &AssetMade) -> Option<Rc<Vec<u8>>> {
        self.rom.host(&made.path, is_zs(rel)).map(Rc::new)
    }
}

/// A game file to be read, on any thread ([`Rom::game_original_later`]).
pub type Later = Box<dyn FnOnce() -> Option<host_sys::romfs::Bytes> + Send>;

/// What the step reads and writes: the game's RomFS, the mods' files and the cache. [`HostRom`] is the game's; tests
/// give their own.
pub trait Rom {
    /// A file of the game's RomFS by its path (its letters in any case), decoded when it is a `.zs`; `None` when the
    /// game has none.
    fn game(&self, rel: &str) -> Option<Vec<u8>>;
    /// The first `n` bytes of a game file, decoded when it is a `.zs` (fewer when the file is shorter). The default
    /// reads the whole file and keeps `n`.
    fn game_head(&self, rel: &str, n: usize) -> Option<Vec<u8>> {
        self.game(rel).map(|d| d.into_iter().take(n).collect())
    }
    /// A file of the game's RomFS by its path, its bytes as stored (a `.zs` not decoded): what an IPS patch applies to.
    /// `None` by default (no IPS patch of a game file is applied).
    fn game_raw(&self, _rel: &str) -> Option<Vec<u8>> {
        None
    }
    /// A file of the game's own RomFS, decoded when it is a `.zs`: what an asset patch is made from and applies to,
    /// the same bytes `mod asset` reads. Unlike [`Rom::game`], never a file the build made for the PC (a reworded
    /// text archive), which a patch made from the player's game does not know. The default is [`Rom::game`].
    fn game_original(&self, rel: &str) -> Option<Vec<u8>> {
        self.game(rel)
    }
    /// [`Rom::game_original`] when what this gives is called, on any thread. The default reads the file now.
    fn game_original_later(&self, rel: &str) -> Later {
        let file = self.game_original(rel);
        Box::new(move || file.map(Into::into))
    }
    /// A folder of the game's RomFS: each entry's name and whether it is a folder; `None` when there is none.
    fn game_list(&self, rel: &str) -> Option<Vec<(String, bool)>>;
    /// A game file's size, `None` when the game has none.
    fn game_size(&self, rel: &str) -> Option<u64>;
    /// A game file's path as the RomFS spells it, `rel`'s letters in any case; `None` when the game has none. The
    /// default is for a game whose files are found by their exact path.
    fn game_case(&self, rel: &str) -> Option<String> {
        self.game_size(rel).map(|_| rel.to_owned())
    }
    /// What tells this game's RomFS from another's without reading a file: the game's build (a game update changes it,
    /// whatever sizes its files keep). Empty by default (one game only).
    fn game_build(&self) -> String {
        String::new()
    }
    /// A host file (a mod's, or one made in the cache) read whole, decoded when `zs`; `None` when it cannot be.
    fn host(&self, path: &Path, zs: bool) -> Option<Vec<u8>>;
    /// A host file's size, `None` when it is not a file. The default reads the file; a host that can say the size
    /// without reading the bytes should.
    fn host_size(&self, path: &Path) -> Option<u64> {
        self.host(path, false).map(|b| b.len() as u64)
    }
    /// A host file's size and the FNV-1a 64 hash of its bytes as they are on disk (a `.zs` not decoded); `None` when it
    /// cannot be read. The default reads the file whole with [`Rom::host`]. [`HostRom`]'s reads it a piece at a time:
    /// it holds one piece, not the file, and no limit of a whole read ([`PART_MAX`]) applies, which a made archive's
    /// zstd frame can pass while the archive is within it.
    fn host_hash(&self, path: &Path) -> Option<(u64, u64)> {
        self.host(path, false).map(|b| (b.len() as u64, mix(SEED, &b)))
    }
    /// Whether a host file is there.
    fn exists(&self, path: &Path) -> bool;
    /// `data` written at `path` whole (its folders made), as a zstd frame when `zs`: whether it was written.
    fn write(&self, path: &Path, data: &[u8], zs: bool) -> bool;
    /// The files directly in a host folder (not its folders), for the sweep ([`sweep`]); none by default.
    fn host_files(&self, _dir: &Path) -> Vec<HostFile> {
        Vec::new()
    }
    /// A host file removed: whether it was. Nothing by default.
    fn remove(&self, _path: &Path) -> bool {
        false
    }
}

/// A file of a host folder, as [`Rom::host_files`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFile {
    /// Its name in the folder.
    pub name: String,
    /// Its bytes.
    pub size: u64,
    /// Its last write in nanoseconds since the Unix epoch (0 if unknown).
    pub mtime: u64,
}

/// The host's side: the game's RomFS through `host-sys`, the files of this PC. A text archive is the one the build
/// reworded for the PC where there is one ([`crate::texts`]), so a texts patch keeps that wording.
#[derive(Debug)]
pub struct HostRom {
    texts: crate::texts::Texts,
}

impl HostRom {
    /// The host's, with the texts as this run serves them.
    #[must_use]
    pub fn new() -> HostRom {
        HostRom { texts: crate::texts::Texts::from_host() }
    }
}

impl Default for HostRom {
    fn default() -> HostRom {
        HostRom::new()
    }
}

impl Rom for HostRom {
    fn game(&self, rel: &str) -> Option<Vec<u8>> {
        if let Some(pc) = self.texts.file(&layers::key(rel), None) {
            return host_sys::files::zs_read(&pc, PART_MAX);
        }
        let spelled = host_sys::romfs::case(rel)?;
        if is_zs(&spelled) {
            host_sys::romfs::read_zs(&spelled, PART_MAX)
        } else {
            host_sys::romfs::read(&spelled, PART_MAX)
        }
    }
    fn game_head(&self, rel: &str, n: usize) -> Option<Vec<u8>> {
        // (a text archive the build reworded for the PC: the head is that file's, so the merge sees the same bytes
        // `game` serves; reading its head means reading it)
        if self.texts.file(&layers::key(rel), None).is_some() {
            return self.game(rel).map(|d| d.into_iter().take(n).collect());
        }
        let spelled = host_sys::romfs::case(rel)?;
        if is_zs(&spelled)
            && let Some(head) = host_sys::romfs::zs_head(&spelled, n)
        {
            return Some(head);
        }
        if is_zs(&spelled) {
            return self.game(rel).map(|d| d.into_iter().take(n).collect());
        }
        host_sys::romfs::read(&spelled, n)
    }
    fn game_raw(&self, rel: &str) -> Option<Vec<u8>> {
        host_sys::romfs::read(&host_sys::romfs::case(rel)?, PART_MAX)
    }
    fn game_list(&self, rel: &str) -> Option<Vec<(String, bool)>> {
        Some(host_sys::romfs::list(rel)?.into_iter().map(|e| (e.name, e.is_dir)).collect())
    }
    fn game_size(&self, rel: &str) -> Option<u64> {
        host_sys::romfs::stat(&host_sys::romfs::case(rel)?)
    }
    fn game_case(&self, rel: &str) -> Option<String> {
        host_sys::romfs::case(rel).filter(|spelled| host_sys::romfs::stat(spelled).is_some())
    }
    fn game_build(&self) -> String {
        host_sys::info::build_id().to_ascii_lowercase()
    }
    fn game_original(&self, rel: &str) -> Option<Vec<u8>> {
        let spelled = host_sys::romfs::case(rel)?;
        if is_zs(&spelled) {
            host_sys::romfs::read_zs(&spelled, PART_MAX)
        } else {
            host_sys::romfs::read(&spelled, PART_MAX)
        }
    }
    fn game_original_later(&self, rel: &str) -> Later {
        let Some(spelled) = host_sys::romfs::case(rel) else { return Box::new(|| None) };
        let file = host_sys::romfs::Later::new(&spelled);
        if is_zs(&spelled) {
            Box::new(move || file.zs_bytes(PART_MAX))
        } else {
            Box::new(move || file.read(PART_MAX).map(Into::into))
        }
    }
    fn host(&self, path: &Path, zs: bool) -> Option<Vec<u8>> {
        if zs {
            return host_sys::files::zs_read(path, PART_MAX);
        }
        let meta = std::fs::metadata(path).ok()?;
        if meta.len() > PART_MAX as u64 {
            return None;
        }
        std::fs::read(path).ok()
    }
    fn host_size(&self, path: &Path) -> Option<u64> {
        let meta = std::fs::metadata(path).ok()?;
        meta.is_file().then_some(meta.len())
    }
    fn host_hash(&self, path: &Path) -> Option<(u64, u64)> {
        use std::io::Read as _;
        let mut file = std::fs::File::open(path).ok()?;
        let mut piece = vec![0; HASH_PIECE];
        let (mut size, mut hash) = (0u64, SEED);
        loop {
            match file.read(&mut piece) {
                Ok(0) => return Some((size, hash)),
                Ok(n) => {
                    hash = mix(hash, &piece[..n]);
                    size += n as u64;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
    fn exists(&self, path: &Path) -> bool {
        path.is_file()
    }
    fn write(&self, path: &Path, data: &[u8], zs: bool) -> bool {
        if let Some(dir) = path.parent()
            && std::fs::create_dir_all(dir).is_err()
        {
            return false;
        }
        if zs {
            return host_sys::files::zs_write(path, data);
        }
        // (under a name of this write's own, never another run's writing the same file: moved to its name by one while
        // the other still writes it, it would be there half written)
        let Some((mut file, tmp)) = own_temp(path) else { return false };
        // (on the disk before it has its name, as a frame is: a power cut must not leave a short file that is kept)
        let written = std::io::Write::write_all(&mut file, data).and_then(|()| file.sync_all());
        drop(file);
        if written.is_err() || !moved(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return false;
        }
        true
    }
    fn host_files(&self, dir: &Path) -> Vec<HostFile> {
        let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
        rd.filter_map(Result::ok)
            .filter_map(|e| {
                let meta = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
                Some(HostFile { name: e.file_name().into_string().ok()?, size: meta.len(), mtime })
            })
            .collect()
    }
    fn remove(&self, path: &Path) -> bool {
        std::fs::remove_file(path).is_ok()
    }
}

/// The name a patch Longshot makes itself is under (the map hold's, `api::map_hold`): a mod's patches are named by
/// their paths in its folder (`patches/x.json`, `content/patches/x.json`), never this. It is applied at a mod's layer
/// (the top one, for the order) but is no mod's: its lines name Longshot, it counts for no mod, and its
/// [`crate::patch::Patch::own`] is set.
pub const OWN: &str = "longshot/";

/// A typed patch file of a mod's (or Longshot's own, named under [`OWN`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchFile {
    /// Its mod's layer.
    pub layer: usize,
    /// Its path in the mod's folder, for the log and the order (`patches/x.json`, `content/patches/x.json`).
    pub name: String,
    /// The file on this PC.
    pub host: PathBuf,
    /// Its text when Longshot made it rather than read it from `host` (a mod's game language's texts,
    /// api::loader's `language_patches`).
    pub text: Option<Vec<u8>>,
}

/// Where a content stage's patches are, by their names ([`PatchFile::name`]); any other patch file is a mod's own.
const STAGE_PATCHES: &str = "content/patches/";

/// Takes out of the patch named `name` the ops that need a file which `has` says is not there, and gives those files:
/// the ops the content stage writes for an actor's rows alone have such a condition ([`crate::patch::IF_FILE`]). In a
/// patch a mod writes, a file of its own or `content.patch()`'s, it is a note, as every key there that starts with `$`.
pub fn without_absent(patch: &mut Patch, name: &str, has: impl FnMut(&str) -> bool) -> Vec<Box<str>> {
    let rows = name.strip_prefix(STAGE_PATCHES).is_some_and(|n| n.starts_with("rows-"));
    if rows { patch.without_absent(has) } else { Vec::new() }
}

/// What the content stage's patches of changed placements of one map file have in common in their names: `change-3` of
/// `content/patches/change-3.json` and of `content/patches/change-3-0001.json`. `None` for any other patch, a mod's own
/// too.
fn changes_stem(name: &str) -> Option<&str> {
    let stem = name.strip_prefix(STAGE_PATCHES)?.strip_suffix(".json")?;
    let number = stem.strip_prefix("change-")?.split('-').next()?;
    Some(&stem[.."change-".len() + number.len()])
}

/// An asset patch of a mod's (`romfs/<path>.lspatch`, `crate::binpatch`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetPatch {
    /// Its mod's layer.
    pub layer: usize,
    /// The RomFS path of the file it patches, as the mod spells it (its name without `.lspatch`).
    pub rel: String,
    /// The patch on this PC.
    pub host: PathBuf,
    /// The file it applies onto when the game has none at its path: its mod's own content made there (an alias's copy
    /// of one of the player's game files, `content.alias`), on this PC. `None`: the game's own file.
    pub onto: Option<PathBuf>,
}

/// What an emulator mod's `romfs_ext/` file does to its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtKind {
    /// `<path>.ips`: an IPS or IPS32 patch of the file's bytes as stored (`crate::ips`).
    Ips,
    /// `<path>.stub`: the file or folder taken out of the RomFS.
    Stub,
}

/// A file of an emulator mod's `romfs_ext/` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtFile {
    /// Its mod's layer.
    pub layer: usize,
    /// The RomFS path it is for (its name without `.ips` or `.stub`).
    pub rel: String,
    /// What it does.
    pub kind: ExtKind,
    /// The file on this PC.
    pub host: PathBuf,
}

/// A member file of a mod's (`romfs/<archive>/<member>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberFile {
    /// Its mod's layer.
    pub layer: usize,
    /// The archive's RomFS path, as the mod spells it (`Pack/Actor/Enemy_X.pack.zs`).
    pub archive: String,
    /// The member's path inside the archive, as the mod spells it.
    pub member: String,
    /// The file on this PC.
    pub host: PathBuf,
}

/// The order to make new packs in (each its name and the actors it copies or takes components from; `None`, a spec
/// that cannot be read, made where it is): each after the new packs it uses, else as listed. Packs that use each
/// other in a circle are made last, as listed (each then fails for want of the other's).
fn copy_order(wants: &[Option<(String, Vec<String>)>]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..wants.len()).collect();
    let mut out = Vec::with_capacity(wants.len());
    while !left.is_empty() {
        let waiting: BTreeSet<&str> = left.iter().filter_map(|&i| wants[i].as_ref().map(|(n, _)| n.as_str())).collect();
        let (ready, rest): (Vec<usize>, Vec<usize>) = left.iter().partition(|&&i| {
            wants[i].as_ref().is_none_or(|(name, uses)| uses.iter().all(|u| u == name || !waiting.contains(u.as_str())))
        });
        if ready.is_empty() {
            out.extend(rest);
            break;
        }
        out.extend(ready);
        left = rest;
    }
    out
}

/// A new pack of a content stage's (`packs/<name>.txt` of its folder).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPack {
    /// Its mod's layer.
    pub layer: usize,
    /// The spec on this PC.
    pub spec: PathBuf,
    /// The stage's folder, which the spec's files are read from.
    pub dir: PathBuf,
}

/// Every part the mods ship, as the loader's walk found them, in the layers' order.
#[derive(Debug, Clone, Default)]
pub struct Parts {
    /// Asset patches.
    pub assets: Vec<AssetPatch>,
    /// The files of emulator mods' `romfs_ext/` folders.
    pub ext: Vec<ExtFile>,
    /// Typed patch files.
    pub patches: Vec<PatchFile>,
    /// Member files.
    pub members: Vec<MemberFile>,
    /// New packs.
    pub packs: Vec<NewPack>,
}

impl Parts {
    /// Whether no mod ships any part.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
            && self.ext.is_empty()
            && self.patches.is_empty()
            && self.members.is_empty()
            && self.packs.is_empty()
    }
}

/// What one layer's parts came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Count {
    /// Its asset patches.
    pub assets: usize,
    /// Those not applied (made from another version of the game's file, damaged, or of a file the game lacks).
    pub assets_failed: usize,
    /// Its emulator `romfs_ext/` files used (stubs, and the IPS patches that are the last of their path).
    pub ext: usize,
    /// Those IPS patches not applied.
    pub ext_failed: usize,
    /// Its patch files.
    pub patch_files: usize,
    /// Those that are not patch files.
    pub patch_bad: usize,
    /// Those applied (some of their ops at least).
    pub patched: usize,
    /// Those with ops that do not apply, or whose target is in no file.
    pub patch_failed: usize,
    /// Those whose target a mod lower in the list serves whole.
    pub patch_taken: usize,
    /// Its member files.
    pub members: usize,
    /// Those that went into a pack.
    pub members_used: usize,
    /// Those a mod lower in the list put in instead, or that went nowhere.
    pub members_unused: usize,
    /// Its new packs made.
    pub packs: usize,
    /// Its new packs that could not be made.
    pub packs_failed: usize,
    /// Its whole copies of archives made one with other mods' copies.
    pub archives_merged: usize,
    /// Its changes of members of those archives that another copy's change won.
    pub archive_lost: usize,
}

/// A place two mods change, where one's change is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clashed {
    /// The two mods' layers.
    pub layers: [usize; 2],
    /// What it is and whose is used, as the log says it.
    pub words: String,
}

/// What the step did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Merged {
    /// Each layer's counts, by its number.
    pub counts: BTreeMap<usize, Count>,
    /// Files served from the cache in the place of others (made now or found made).
    pub served: usize,
    /// Of those, the files written now.
    pub written: usize,
    /// Every file of `modcache/files/` this step serves (made now or found made), and the records beside them: what a
    /// sweep keeps ([`sweep`]).
    pub used: BTreeSet<PathBuf>,
    /// Each archive served as one of several layers' copies (made now or found made), by its key in the layers: each
    /// copy's layer, and its changes of members that another copy's change won. What [`Count::archives_merged`] and
    /// [`Count::archive_lost`] add up, path by path.
    pub archives: BTreeMap<String, Vec<(usize, usize)>>,
    /// The conflicts of two mods, by the key in the layers of the file they are in.
    pub conflicts: BTreeMap<String, Vec<Clashed>>,
    /// The new actors left out (a mesh whose model is not made), by their game names: no row, placement or pack of
    /// theirs is served, so a mod's name for one must not resolve either.
    pub not_added: BTreeSet<String>,
    /// Longshot's own patches' counts ([`OWN`]): no mod's, never shown, for the one that made them to tell whether
    /// they are served.
    pub own: Count,
}

pub use crate::plan::is_zs;

/// The last part of a path.
fn leaf(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// A patch read, with its file's text (what a made file's name is of).
struct Read {
    file: usize,
    patch: Patch,
    text: Vec<u8>,
    /// Whether it uses one of the mods' new actors ([`actor_used`]), as the file says.
    uses_new: bool,
}

/// The patches of one target, among the patches read ([`Step::groups`]).
struct Group {
    /// Its first patch and the one after its last.
    at: usize,
    end: usize,
    /// Applied in the second pass: one of its patches uses a new actor ([`Read::uses_new`]), or it is made from a file
    /// whose own patches are.
    late: bool,
    /// Not made: the files it is made from, one from another, name it again or are too many.
    no: bool,
}

/// The step's state while it runs.
struct Step<'a, 'l, 'b> {
    b: &'b mut Builder<'l>,
    rom: &'a dyn Rom,
    files_dir: PathBuf,
    cache_dir: &'a Path,
    names: &'a dyn Fn(usize) -> String,
    out: Merged,
    lines: usize,
    /// Which game packs carry each member, read once when first needed.
    carriers: Option<BTreeMap<String, Vec<String>>>,
    /// The members to put into each pack (by its key): its spelling and each member's new bytes, by name.
    puts: BTreeMap<String, (String, BTreeMap<String, PutOne>)>,
    /// What [`Step::shared`] found, for [`Step::shared_said`].
    shared: Vec<Shared>,
    /// The archives made of several mods' copies, by their keys.
    merged: BTreeSet<String>,
    /// The files an IPS patch of a mod's is applied to, by their keys.
    patched: BTreeSet<String>,
    /// [`Rom::game_build`]: what the game's files are keyed by besides their sizes, which an update can keep.
    build: String,
    /// The last packs [`Step::served_pack`] read, by their keys, at most
    /// [`UNPACKED_MAX`] bytes of them; a pack served anew leaves it.
    unpacked: RefCell<VecDeque<(String, Rc<Served>)>>,
    /// The game's sound lists as patched and served, by the game version in their name ([`product`],
    /// [`Step::record_lists`]): the sound links of that version apply a links op only where they hold its half
    /// ([`SoundLists::holds`]; the lists are patched first), so a set never names sounds of archives it does not load.
    /// Only the game's lists file counts ([`is_sound_lists`]): a copy elsewhere is not what the game loads, and a lists
    /// member of a pack is put in later, by [`Step::write_packs`], which can still fail. (The other way is not held: a
    /// lists op whose links half is not applied leaves the set loading archives it plays nothing of, memory alone.)
    lists: BTreeMap<String, SoundLists>,
    /// The new actors that draw a mesh, or copy one that does, and have no pack ([`Step::new_packs`]): not added, nor
    /// the rows and placements the patches give them ([`Step::withhold`]).
    unmade: BTreeSet<String>,
    /// The game's actors a mod's changes of are not made, by its layer: its rows of them, which may name its model, are
    /// left out too.
    refused: BTreeMap<usize, BTreeSet<String>>,
    /// Those whose skin names a texture the model the actor has by then has not.
    no_texture: BTreeSet<(usize, String)>,
    /// The models the skins made so far, by path: what each names the textures of the model it was first a copy of
    /// now, so a later mod's skin of the actor finds them.
    skinned: BTreeMap<String, BTreeMap<String, String>>,
    /// The game's actors a mod's change of the model is made of, by its layer: whether it is a skin on the model there,
    /// whose row's `ModelProjectName` is over those of the mods it is made on, no conflict.
    models: BTreeMap<(usize, String), bool>,
    /// The commands a pack's spec changes that play what they did, by the spec ([`Step::commands`]; "" for them all):
    /// no other mod's change of one is over it, nor it over that.
    kept_commands: BTreeSet<(PathBuf, String)>,
    /// What [`Step::named`] said of each file, by its path as it was asked.
    named: RefCell<BTreeMap<String, bool>>,
}

/// The game's sound lists of one version as the merge patched and served them, for its sound links' ops.
struct SoundLists {
    /// The lists before their patches: what each set loaded in the game's file.
    base: Document,
    /// The lists as served.
    made: Document,
    /// The links ops (set, the set it uses) of the lists' patches: a links op none of them has is not applied.
    ops: BTreeSet<(String, String)>,
}

impl SoundLists {
    /// Whether these lists hold a links op's half: `set`'s lists in `then` (the lists before their patches, with the
    /// links ops the sound links applied before this one: the used set as the links stand now) all in `user`'s as
    /// served, and the lists' patches have the op.
    fn holds(&self, then: &Document, user: &str, set: &str) -> bool {
        #[cfg(test)]
        tests::JUDGED.with(|j| j.set(j.get() + 1));
        self.ops.contains(&(user.to_owned(), set.to_owned()))
            && crate::patch::sound_list_needs(then, set)
                .is_some_and(|n| crate::patch::sound_list_holds(&self.made, user, n))
    }
}

/// Whether `target` is the game's sound lists (`Sound/ResourceListPack/BarslistPack.Product.<n>.byml.zs`, that name
/// exactly, the one the game loads): the one file whose patches let a links op apply to the sound links
/// ([`Step::lists`]).
fn is_sound_lists(target: &str) -> bool {
    let key = layers::key(target);
    let Some(rest) = key.strip_prefix("sound/resourcelistpack/barslistpack.product.") else { return false };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && &rest[digits..] == ".byml.zs"
}

/// The game version a sound file is of: the digits after `Product.` in its name (`slink2.Product.111.bslnk.zs`,
/// `BarslistPack.Product.111.byml.zs`), empty when it has none.
fn product(target: &str) -> String {
    let name = leaf(target).to_ascii_lowercase();
    name.find("product.")
        .map_or_else(String::new, |i| name[i + "product.".len()..].chars().take_while(char::is_ascii_digit).collect())
}

/// The bytes the layers serve for a path, decoded, and the layer of its top copy (`None`: the game's own).
type Served = (Vec<u8>, Option<usize>);

/// What became of an archive several layers ship whole.
enum Archive {
    /// Not an archive of the game's: the lowest copy is served whole, as any file several mods have.
    Plain,
    /// Made one of all the copies (found made before: `cached`).
    Merged { cached: bool },
    /// Nothing of the copies above the lowest would be in it, or it would be too large: the lowest copy whole.
    Kept,
    /// A copy, or the game's, cannot be read: the lowest copy whole.
    Unreadable,
}

/// The record beside an archive made of several copies: the made file's size and hash, its members, each copy's
/// counts and the conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ArchiveRecord {
    /// The archive's members; 0 when none was made (the lowest copy served whole).
    members: usize,
    /// The made file's size on disk; 0 when none was made.
    file_size: u64,
    /// FNV-1a of the made file's bytes on disk (what [`Rom::host`] reads, before a `.zs` is decoded); 0 when none
    /// was made.
    file_hash: u64,
    copies: Vec<sarc::CopyStats>,
    /// Each conflict: the copy that lost, the one that won, the member (as [`clash_name`] keeps it).
    clashes: Vec<(usize, usize, String)>,
}

impl ArchiveRecord {
    fn text(&self) -> String {
        let mut t = format!(
            "{ARCHIVE_RECORD}\nmembers {}\nbytes {}\nhash {:016x}\n",
            self.members, self.file_size, self.file_hash
        );
        for c in &self.copies {
            t.push_str(&format!("copy {} {} {}\n", c.used, c.lost, c.dropped));
        }
        for (loser, winner, name) in &self.clashes {
            t.push_str(&format!("clash {loser} {winner} {name}\n"));
        }
        t
    }

    /// A record's text read, for `n` copies: `None` when it is not one of that many (anybody can have changed it).
    fn parse(text: &[u8], n: usize) -> Option<ArchiveRecord> {
        let text = std::str::from_utf8(text).ok()?;
        let mut lines = text.lines();
        if lines.next()? != ARCHIVE_RECORD {
            return None;
        }
        let members = lines.next()?.strip_prefix("members ")?.parse().ok()?;
        let file_size = lines.next()?.strip_prefix("bytes ")?.parse().ok()?;
        let hash = lines.next()?.strip_prefix("hash ")?;
        let file_hash = u64::from_str_radix(hash, 16).ok()?;
        if format!("{file_hash:016x}") != hash {
            return None;
        }
        let mut r = ArchiveRecord { members, file_size, file_hash, copies: Vec::new(), clashes: Vec::new() };
        for line in lines {
            if let Some(c) = line.strip_prefix("copy ") {
                let mut w = c.split(' ').map(str::parse::<u32>);
                let (Some(Ok(used)), Some(Ok(lost)), Some(Ok(dropped)), None) =
                    (w.next(), w.next(), w.next(), w.next())
                else {
                    return None;
                };
                r.copies.push(sarc::CopyStats { used, lost, dropped });
            } else {
                let c = line.strip_prefix("clash ")?;
                let mut w = c.splitn(3, ' ');
                let (Some(Ok(loser)), Some(Ok(winner)), Some(name)) =
                    (w.next().map(str::parse), w.next().map(str::parse), w.next())
                else {
                    return None;
                };
                if loser >= n || winner >= n {
                    return None;
                }
                r.clashes.push((loser, winner, name.to_owned()));
            }
        }
        (r.copies.len() == n).then_some(r)
    }
}

/// The record's path beside a made file.
fn record_path(made: &Path) -> PathBuf {
    let mut p = made.as_os_str().to_owned();
    p.push(".txt");
    PathBuf::from(p)
}

/// The places of a conflict, in at most 200 bytes and how many more: whose is used is said after them, and the Mods tab
/// cuts a long line's end.
fn clash_places(names: &[String]) -> String {
    let mut n = 0;
    let fit = names.iter().take_while(|p| {
        n += p.len() + 2;
        n <= 200
    });
    let fit = fit.count().max(1).min(names.len());
    let more = if fit < names.len() { format!(" and {} more", names.len() - fit) } else { String::new() };
    names[..fit].join(", ") + &more
}

/// A mod's change of one of the game's actors, in the order they are made.
struct Changed {
    /// The actor.
    name: String,
    /// The pack, by its place in [`Parts::packs`], and its spec.
    pack: usize,
    spec: Vec<u8>,
    /// Whether its pack was made.
    made: bool,
}

/// One member to put into a pack.
struct PutOne {
    /// (shared by the packs one change goes into: they all wait for [`Step::write_packs`])
    data: Rc<[u8]>,
    /// A member the pack lacks is not added (a carrier other than the archive a member file names).
    only_replace: bool,
    /// The layer of the member file, or of the whole pack, whose bytes these are (`None`: a patch's).
    layer: Option<usize>,
}

/// The changes of one member of the game's in the packs mods ship ([`Step::changed`]). Only the lowest mod's bytes are
/// kept, once: many large packs may change the same members.
struct Changes {
    /// Each change: the pack, the layer and the hash of the bytes.
    all: Vec<(Rc<str>, usize, u64)>,
    /// The lowest mod's layer, and its bytes.
    layer: usize,
    data: Rc<[u8]>,
    /// Whether they are the same in each of its packs.
    same: bool,
    /// The members they may newly name: the files of the strings the game's copy does not have ([`new_files`]).
    says: BTreeSet<String>,
    /// Those of them in its packs.
    names: BTreeSet<String>,
}

/// A change on its way into a pack ([`Step::shared`]).
struct Goes<'a> {
    /// The member's place in [`Step::shared`]'s list.
    at: usize,
    /// The hash of the game's copy the change is of.
    game: u64,
    layer: usize,
    /// `None`: its mod's own packs differ in the member.
    data: Option<&'a Rc<[u8]>>,
    /// The pack has it as the layers serve it.
    here: bool,
}

/// A member of the game's that whole packs change ([`Step::shared`]).
struct Shared {
    member: String,
    /// Its changes, the lowest mod's first: the pack, the layer and the hash of the bytes.
    changes: Vec<(Rc<str>, usize, u64)>,
    /// The packs the first was put into, and whether each had other bytes.
    into: Vec<(String, bool)>,
    /// The packs it was not put into, and the members that kept it out.
    out: Vec<String>,
    why: BTreeSet<String>,
}

/// A pack's members by their names, `None` for one it holds several times. Empty when it cannot be read.
fn by_name(pack: &[u8]) -> BTreeMap<&str, Option<&[u8]>> {
    read_names(pack).unwrap_or_default()
}

/// [`by_name`], `None` when the pack cannot be read.
fn read_names(pack: &[u8]) -> Option<BTreeMap<&str, Option<&[u8]>>> {
    let mut out = BTreeMap::new();
    for m in sarc::members(pack).ok()? {
        if let Some(name) = m.name_str() {
            out.entry(name).and_modify(|d| *d = None).or_insert(Some(m.data));
        }
    }
    Some(out)
}

/// The member a pack of [`by_name`]'s holds once under `name`.
fn one<'p>(pack: &BTreeMap<&str, Option<&'p [u8]>>, name: &str) -> Option<&'p [u8]> {
    pack.get(name).copied().flatten()
}

/// A member's file without its folder and last extension: what a tree or a parameter file names it by
/// (`Work/Player/A.gyml` is `Player/A.bgyml`; a tree's own `AI/` is left out).
fn stem(member: &str) -> &str {
    let file = member.rsplit('/').next().unwrap_or(member);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// The strings of `data` that `was` does not have, as [`stem`]s, with and without the last extension.
fn new_files(data: &[u8], was: &[u8]) -> BTreeSet<String> {
    // (the ASCII runs too: the bytes before a name can read as a letter of it)
    fn strings(data: &[u8]) -> BTreeSet<&str> {
        data.split(u8::is_ascii_control)
            .flat_map(<[u8]>::utf8_chunks)
            .flat_map(|c| std::iter::once(c.valid()).chain(c.valid().split(|c: char| !c.is_ascii())))
            .filter(|text| !text.is_empty())
            .collect()
    }
    let mut out = BTreeSet::new();
    for text in strings(data).difference(&strings(was)) {
        let file = text.rsplit('/').next().unwrap_or(text);
        out.extend([file.to_owned(), stem(file).to_owned()]);
    }
    out
}

/// Names a line of the log lists or counts.
type Names<'a> = BTreeSet<&'a str>;

/// The first of `names`, for a line of the log (each as [`clash_name`] keeps it).
fn some(names: &Names) -> String {
    let more = if names.len() > SHARED_NAMES { ", ..." } else { "" };
    names.iter().take(SHARED_NAMES).map(|n| clash_name(n.as_bytes())).collect::<Vec<_>>().join(", ") + more
}

/// Members as [`sarc::put`] takes them.
fn put_list(members: &BTreeMap<String, PutOne>) -> Vec<Put<'_>> {
    members.iter().map(|(name, p)| Put { name: name.as_str(), data: &p.data, only_replace: p.only_replace }).collect()
}

/// Which of `names` (new actors' and items' game names) an op of a patch uses: the one a rows op's key is, the one a
/// placements op's value holds anywhere (the placement's own `Gyaml`, added or changed; what a chest gives), the one a
/// pause-menu slot added or changed shows (`ActorShort`). A name has its mod's word in it, so no other text is one.
fn actor_used<'n>(kind: PatchKind, op: &PatchOp, names: &'n BTreeSet<String>) -> Option<&'n str> {
    fn find<'n>(v: &Json, key: &str, only: Option<&str>, names: &'n BTreeSet<String>) -> Option<&'n str> {
        match v {
            Json::String(s) if only.is_none_or(|k| k == key) => names.get(s).map(String::as_str),
            Json::Array(a) => a.iter().find_map(|v| find(v, key, only, names)),
            Json::Object(o) => o.iter().find_map(|(k, v)| find(v, k, only, names)),
            _ => None,
        }
    }
    let key = op.parts.last().map_or("", String::as_str);
    match kind {
        PatchKind::Rows => names.get(op.key.as_deref()?).map(String::as_str),
        PatchKind::Placements => find(op.value.as_ref()?, key, None, names),
        PatchKind::Keys => find(op.value.as_ref()?, key, Some("ActorShort"), names),
        _ => None,
    }
}

impl Step<'_, '_, '_> {
    fn count(&mut self, layer: usize) -> &mut Count {
        self.out.counts.entry(layer).or_default()
    }

    /// A patch file's counts: its mod's; Longshot's own ([`OWN`]) counts for no mod ([`Merged::own`]), so the
    /// Mods tab never says a mod's patch failed for one of Longshot's.
    fn count_of(&mut self, f: &PatchFile) -> &mut Count {
        if f.name.starts_with(OWN) {
            return &mut self.out.own;
        }
        self.count(f.layer)
    }

    /// Who a patch file's lines name: its mod, or Longshot for its own ([`OWN`]), whatever layer it is applied at.
    fn by(&self, f: &PatchFile) -> String {
        if f.name.starts_with(OWN) { "Longshot".to_owned() } else { (self.names)(f.layer) }
    }

    fn say(&mut self, line: &str) {
        if self.lines < LINES {
            host_sys::log::info(&format!("mods: {line}"));
        } else if self.lines == LINES {
            host_sys::log::info("mods: (more lines of the merged files are left out)");
        }
        self.lines = self.lines.saturating_add(1);
    }

    /// A conflict of two mods in the file `rel` said, and kept for both mods' lines of the Mods tab.
    fn conflict(&mut self, rel: &str, lose: usize, win: usize, words: &str) {
        self.conflict_kept(rel, lose, win, words);
        self.say(words);
    }

    /// A conflict kept for both mods' lines of the Mods tab.
    fn conflict_kept(&mut self, rel: &str, lose: usize, win: usize, words: &str) {
        let of = self.out.conflicts.entry(layers::key(rel)).or_default();
        of.push(Clashed { layers: [lose, win], words: words.to_owned() });
    }

    /// The bytes the layers serve for a RomFS path, decoded, and the layer of its top copy (`None`: the game's own).
    fn served(&self, rel: &str) -> Option<(Vec<u8>, Option<usize>)> {
        let zs = is_zs(rel);
        if let Some(e) = self.b.find(&layers::key(rel)) {
            if e.is_dir() {
                return None;
            }
            let top = e.top().map(|t| t.layer);
            if let Some(m) = e.made() {
                return self.rom.host(m, zs).map(|d| (d, top));
            }
            if let Some(t) = e.top() {
                return self.rom.host(&t.host, zs).map(|d| (d, top));
            }
        }
        self.rom.game(rel).map(|d| (d, None))
    }

    /// [`Step::served`] of a pack, kept for the next reads of the same pack.
    fn served_pack(&self, pack: &str) -> Option<Rc<Served>> {
        let key = layers::key(pack);
        let mut kept = self.unpacked.borrow_mut();
        if let Some(at) = kept.iter().position(|(k, _)| *k == key) {
            let hit = kept.remove(at)?;
            kept.push_back(hit);
            return kept.back().map(|(_, s)| Rc::clone(s));
        }
        let read = Rc::new(self.served(pack)?);
        let mut bytes = read.0.len() + kept.iter().map(|(_, s)| s.0.len()).sum::<usize>();
        while bytes > UNPACKED_MAX {
            let Some((_, oldest)) = kept.pop_front() else { break };
            bytes -= oldest.0.len();
        }
        kept.push_back((key, Rc::clone(&read)));
        Some(read)
    }

    /// A folder of the game's RomFS as the game spells it, its letters in any case in `dir`; `None` when it has none.
    fn game_folder(&self, dir: &str) -> Option<String> {
        let rest = dir.strip_prefix(COMPOUNDS)?;
        rest.split('/').filter(|part| !part.is_empty()).try_fold(COMPOUNDS.to_owned(), |at, part| {
            let (name, _) = (self.rom.game_list(&at)?.into_iter()).find(|(n, d)| *d && n.eq_ignore_ascii_case(part))?;
            Some(format!("{at}/{name}"))
        })
    }

    /// Whether the layers or the game have a file at a RomFS path.
    fn is_file(&self, rel: &str) -> bool {
        match self.b.find(&layers::key(rel)) {
            Some(e) if e.is_dir() => false,
            Some(e) if e.top().is_some() || e.made().is_some() => true,
            _ => self.rom.game_size(rel).is_some(),
        }
    }

    /// [`Step::is_file`], and the file is not one a mod takes out of the RomFS ([`Builder::remove`]: served a host path
    /// that never exists).
    fn is_there(&self, rel: &str) -> bool {
        let made = self.b.find(&layers::key(rel)).and_then(|e| e.made());
        self.is_file(rel) && made.is_none_or(|path| self.rom.exists(path))
    }

    /// The spelling a file that is there has in the resource size table: the game's, or the last layer's of a file the
    /// game has not ([`crate::restbl::fit`]).
    fn spelling(&self, rel: &str) -> Option<String> {
        self.rom.game_case(rel).or_else(|| self.b.find(&layers::key(rel)).map(|e| e.rel().to_owned()))
    }

    /// Whether an actor's lists (its pack's, and its row's) are to name the file `rel`: when it is there, spelled so (the
    /// game finds no entry of the resource size table by another spelling, and does not add the actor). Asked of the
    /// layers once for each file, at the first list, so the lists of one actor have one answer whatever the typed patches
    /// make in between.
    fn named(&self, rel: &str) -> bool {
        let there = || self.is_there(rel) && self.spelling(rel).is_some_and(|spelled| spelled == rel);
        *self.named.borrow_mut().entry(rel.to_owned()).or_insert_with(there)
    }

    /// A made file written into the cache (unless it is there already) under a name of `key`, and served at `rel` in
    /// the place of what the layers had there.
    fn serve(&mut self, rel: &str, key: u64, data: &[u8]) -> bool {
        let Some(path) = self.store(rel, key, data) else { return false };
        self.serve_made(rel, &path);
        true
    }

    /// [`Step::serve`]'s file, written and not served yet: `None` when it cannot be.
    fn store(&mut self, rel: &str, key: u64, data: &[u8]) -> Option<PathBuf> {
        let path = self.made_path(rel, key);
        if !self.rom.exists(&path) {
            if !put(self.rom, &path, data, is_zs(rel)) {
                host_sys::log::warn(&format!(
                    "mods: cannot write {}: {rel} is served as the layers have it",
                    path.display()
                ));
                return None;
            }
            self.out.written += 1;
        }
        Some(path)
    }

    /// The path in `modcache/files/` of the file made for `rel` of the content `key`.
    fn made_path(&self, rel: &str, key: u64) -> PathBuf {
        made_path(&self.files_dir, rel, key)
    }

    /// A file of the cache, there already, served at `rel` in the place of what the layers had there. One at a path
    /// neither the game nor a mod has a file at is a new file, which its folder's listing names.
    fn serve_made(&mut self, rel: &str, path: &Path) {
        let k = layers::key(rel);
        self.unpacked.get_mut().retain(|(key, _)| *key != k);
        self.b.path(&k, rel);
        self.b.made(&k, Some(path));
        self.b.is_new(&k, self.rom.game_size(rel).is_none());
        self.out.served += 1;
        self.out.used.insert(path.to_owned());
    }

    /// The game's packs that carry each member (`Pack/` and below, `*.pack.zs`): read from the record when it was made
    /// of the same packs, else looked into now and the record written.
    fn carriers(&mut self) -> &BTreeMap<String, Vec<String>> {
        if self.carriers.is_none() {
            let made = self.read_carriers();
            self.carriers = Some(made);
        }
        self.carriers.get_or_insert_with(BTreeMap::new)
    }

    fn read_carriers(&self) -> BTreeMap<String, Vec<String>> {
        let t0 = host_sys::time::now_ns();
        let mut packs: Vec<(String, u64)> = Vec::new();
        walk_packs(self.rom, "Pack", 0, &mut packs);
        packs.sort();
        let key = packs.iter().fold(mix_str(mix_str(SEED, MEMBERS_RECORD), &self.build), |h, (rel, size)| {
            mix(mix_str(h, rel), &size.to_le_bytes())
        });
        let head = format!("{MEMBERS_RECORD}\nkey {key:016x}\n");
        let record = self.cache_dir.join(MEMBERS_FILE);
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if let Some(text) = self.rom.host(&record, false)
            && text.starts_with(head.as_bytes())
        {
            for line in String::from_utf8_lossy(&text[head.len()..]).lines() {
                if let Some((pack, member)) = line.split_once('\t') {
                    out.entry(member.to_owned()).or_default().push(pack.to_owned());
                }
            }
            return out;
        }
        let mut text = head;
        for (rel, _) in &packs {
            let Some(data) = self.rom.game(rel) else { continue };
            let Ok(members) = sarc::members(&data) else { continue };
            for m in members {
                // (a member's name is a line of the record: no control characters)
                let Some(name) = m.name_str().filter(|n| !n.bytes().any(|c| c < 0x20 || c == 0x7f)) else { continue };
                out.entry(name.to_owned()).or_default().push(rel.clone());
                text.push_str(rel);
                text.push('\t');
                text.push_str(name);
                text.push('\n');
            }
        }
        if !self.rom.write(&record, text.as_bytes(), false) {
            host_sys::log::warn(&format!(
                "mods: cannot write {}: the game's packs are looked into again at the next start",
                record.display()
            ));
        }
        host_sys::log::info(&format!(
            "mods: the game's packs looked into for their members ({} packs, {} member paths), {} ms",
            packs.len(),
            out.len(),
            (host_sys::time::now_ns() - t0) / 1_000_000
        ));
        out
    }

    /// The member as it goes into a pack now: one put this step already, else the pack's as the layers serve it.
    fn member_now(&self, pack: &str, member: &str) -> Option<Vec<u8>> {
        if let Some((_, puts)) = self.puts.get(&layers::key(pack))
            && let Some(p) = puts.get(member)
        {
            return Some(p.data.to_vec());
        }
        let served = self.served_pack(pack)?;
        sarc::find(&served.0, member.as_bytes()).ok()?.first().map(|d| d.to_vec())
    }

    fn put(&mut self, pack: &str, member: &str, data: Rc<[u8]>, only_replace: bool, layer: Option<usize>) {
        let e = self.puts.entry(layers::key(pack)).or_insert_with(|| (pack.to_owned(), BTreeMap::new()));
        let prev = e.1.get(member);
        let only_replace = prev.map_or(only_replace, |p| p.only_replace && only_replace);
        let layer = layer.or_else(|| prev.and_then(|p| p.layer));
        e.1.insert(member.to_owned(), PutOne { data, only_replace, layer });
    }

    /// The member put in a pack this step already: its layer, and whether it is only replaced.
    fn put_one(&mut self, pack: &str, member: &str) -> Option<&mut PutOne> {
        self.puts.get_mut(&layers::key(pack))?.1.get_mut(member)
    }

    /// The top layer of a pack, when it is a mod's copy that changes `member` from the game's (a mod lower in the list
    /// that serves the whole pack with its own change of the member wins over the parts of mods above it).
    fn pack_changes(&self, pack: &str, member: &str) -> Option<usize> {
        // (the game's own pack, which no mod's copy serves, is not read)
        let key = layers::key(pack);
        self.b.find(&key).filter(|e| !e.is_dir())?.top()?;
        let served = self.served_pack(pack)?;
        let top = served.1?;
        let of = |data: &[u8]| sarc::find(data, member.as_bytes()).ok()?.first().map(|d| d.to_vec());
        let theirs = of(&served.0);
        let game = self.rom.game(pack).and_then(|g| of(&g));
        if theirs == game {
            return None;
        }
        if !self.merged.contains(&key) {
            return Some(top);
        }
        // (an archive made of several copies: the lowest that has the bytes served decides)
        let e = self.b.find(&key)?;
        e.copies()
            .iter()
            .rev()
            .find(|c| self.rom.host(&c.host, is_zs(pack)).is_some_and(|d| of(&d) == theirs))
            .map_or(Some(top), |c| Some(c.layer))
    }

    /// The archives several layers ship whole (see the module's doc): each made one of all its copies, in the paths'
    /// order, before the member files and patches go in.
    /// The emulator mods' `romfs_ext/` files, as the emulators apply them over the layered RomFS: a `.stub` (any mod's)
    /// takes its file or folder out; an `.ips` patches the bytes as stored of the file the layers serve (the top
    /// copy, or the game's own), and of several mods' `.ips` of one path only the last layer's applies (the emulators
    /// use one: their first mod's, here the last in the list). The patched file is served in the copies' place, so
    /// several mods' whole copies of that path are not made one archive. A patch the emulators would refuse leaves the
    /// file as it was, said in the log.
    fn ext(&mut self, parts: &Parts) {
        let mut ips: BTreeMap<String, &ExtFile> = BTreeMap::new();
        for e in &parts.ext {
            match e.kind {
                ExtKind::Stub => {
                    let key = layers::key(&e.rel);
                    let is_dir = self.b.find(&key).is_some_and(layers::Entry::is_dir)
                        || (self.rom.game_size(&e.rel).is_none() && self.rom.game_list(&e.rel).is_some());
                    self.b.remove(&key, &e.rel, &e.host.join("absent"), is_dir);
                    self.count(e.layer).ext += 1;
                }
                // (in the layers' order: the last one stays)
                ExtKind::Ips => {
                    ips.insert(layers::key(&e.rel), e);
                }
            }
        }
        for (key, e) in ips {
            self.count(e.layer).ext += 1;
            let who = (self.names)(e.layer);
            let base = match self.b.find(&key) {
                Some(en) if en.is_dir() || (en.made().is_some() && en.top().is_none()) => continue,
                Some(en) if en.made().is_some() => en.made().and_then(|m| self.rom.host(m, false)),
                Some(en) => en.top().and_then(|t| self.rom.host(&t.host, false)),
                None => self.rom.game_raw(&e.rel),
            };
            let Some(base) = base else {
                self.count(e.layer).ext_failed += 1;
                let large = self.rom.game_size(&e.rel).is_some_and(|n| n > PART_MAX as u64);
                self.say(&format!(
                    "{who}: romfs_ext/{}.ips: {}",
                    e.rel,
                    if large {
                        "not applied: the file is larger than 256 MiB, the most an IPS patch is applied to here"
                    } else {
                        "no file to patch, or it cannot be read"
                    }
                ));
                continue;
            };
            let Some(ips_bytes) = self.rom.host(&e.host, false) else { continue };
            let made_key = mix(mix(mix_str(SEED, "longshot ips 1"), &base), &ips_bytes);
            let path = self.made_path(&e.rel, made_key);
            // (found made: the patch is not applied again. Its name is of the base's and the patch's bytes, and an
            // IPS patch never changes a file's length, so a file of another length is one cut short: made again)
            if self.rom.host_size(&path) != Some(base.len() as u64) {
                let Some(made) = crate::ips::apply(&base, &ips_bytes) else {
                    self.count(e.layer).ext_failed += 1;
                    self.say(&format!(
                        "{who}: romfs_ext/{}.ips: not applied (not an IPS patch the emulators apply)",
                        e.rel
                    ));
                    continue;
                };
                // (written as it is: the bytes as stored, a .zs's frame and all)
                if !put(self.rom, &path, &made, false) {
                    self.count(e.layer).ext_failed += 1;
                    continue;
                }
                self.out.written += 1;
            }
            self.serve_made(&e.rel, &path);
            self.patched.insert(key);
        }
    }

    /// Every asset patch applied onto the game's file and made its mod's copy of the path (see the module's doc).
    fn assets(&mut self, parts: &Parts) {
        let files = AssetFiles::new(self.rom, &self.files_dir, self.b, &parts.assets);
        let mut made = Resolver::default();
        for a in &parts.assets {
            self.count(a.layer).assets += 1;
            let who = (self.names)(a.layer);
            if let Err(why) = self.asset_one(a, &files, &mut made) {
                self.count(a.layer).assets_failed += 1;
                host_sys::log::warn(&format!(
                    "mods: {who}: romfs/{}{}: not applied: {why}",
                    a.rel,
                    crate::binpatch::EXTENSION
                ));
                continue;
            }
            let key = layers::key(&a.rel);
            let Some(e) = self.b.find(&key) else { continue };
            let (others, top) = (e.copies().len() - 1, e.top().map(|t| t.layer));
            // (an archive's copies are made one by the next step, which says its own conflicts)
            if others > 0 && !is_zs(&a.rel) {
                let served = top.map(|t| (self.names)(t)).unwrap_or_default();
                self.say(&format!(
                    "{}: {who}'s asset patch and {others} other mods' copies: {served}'s is served (the last in the list)",
                    a.rel
                ));
            }
        }
        self.out.written += files.written.get();
    }

    /// One asset patch applied (or its file found made) and added as its mod's copy: why not, when not.
    fn asset_one(
        &mut self,
        a: &AssetPatch,
        files: &AssetFiles<'_>,
        made: &mut Resolver<AssetMade>,
    ) -> Result<(), String> {
        let key = layers::key(&a.rel);
        // (the copy the layer's content made there, which the made file takes the place of; a patch that names its
        // sources is made of those, whatever that copy is)
        let onto = a.onto.as_deref();
        let AssetMade { path, key: made_key } = made.make(files, a.layer, &key)?;
        let size = self.rom.host_size(&path).unwrap_or(0);
        // (the made file in the copy's place: the copy is taken out first, as `add_made` keeps a layer's own copy, and
        // put back if the made file is not added, so the path is served as before rather than from the layers below)
        let took = onto.is_some_and(|file| self.b.take_copy(&key, a.layer, file));
        // (its last write: the content's key, which names the file, so the archives' record sees the same copy)
        if !self.b.add_made(&key, &a.rel, a.layer, &path, size, made_key | 1) {
            if let (true, Some(file)) = (took, onto) {
                self.b.put_back_copy(&key, a.layer, file);
            }
            return Err(format!("{} is a folder of a mod's", a.rel));
        }
        self.out.served += 1;
        self.out.used.insert(path);
        Ok(())
    }

    fn archives(&mut self) {
        let several: Vec<(String, Vec<layers::LayerCopy>)> = self
            .b
            .table()
            .iter()
            .filter(|(_, e)| several_copies(e))
            .map(|(_, e)| (e.rel().to_owned(), e.copies().to_vec()))
            .collect();
        if several.is_empty() {
            return;
        }
        let t0 = host_sys::time::now_ns();
        let (mut merged, mut cached, mut kept, mut unreadable) = (0, 0, 0, 0);
        for (rel, copies) in several {
            match self.archive_one(&rel, &copies) {
                Archive::Plain => {}
                Archive::Merged { cached: c } => {
                    merged += 1;
                    cached += usize::from(c);
                    self.merged.insert(layers::key(&rel));
                }
                Archive::Kept => kept += 1,
                Archive::Unreadable => unreadable += 1,
            }
        }
        if merged + kept + unreadable > 0 {
            host_sys::log::info(&format!(
                "mods: archives several mods have: {merged} served as one archive of the mods' copies ({cached} as made \
                 before), {} as the lowest mod's own file ({unreadable} of them: a copy cannot be read), {} ms",
                kept + unreadable,
                (host_sys::time::now_ns() - t0) / 1_000_000
            ));
        }
    }

    /// The made file is the one the record names: its size first, then the size and hash of the bytes on disk, read a
    /// piece at a time ([`Rom::host_hash`]).
    fn cached_file(&self, path: &Path, r: &ArchiveRecord) -> bool {
        match self.rom.host_size(path) {
            Some(n) if n == r.file_size && n > 0 => {}
            _ => return false,
        }
        self.rom.host_hash(path) == Some((r.file_size, r.file_hash))
    }

    /// One archive several layers ship whole: made one of its copies (or found made, when the record's size and hash
    /// are the file's), and served in their place. The copies are named by their sizes and times of writing.
    fn archive_one(&mut self, rel: &str, copies: &[layers::LayerCopy]) -> Archive {
        let Some(game_size) = self.rom.game_size(rel) else { return Archive::Plain };
        let Some(top) = copies.last().map(|c| c.layer) else { return Archive::Plain };
        // (what it is made of: the game's file by its size and the game's build, each copy by its place, path, size and
        // last write)
        let mut key = mix_str(mix_str(SEED, ARCHIVE_RECORD), &layers::key(rel));
        key = mix_str(mix(key, &game_size.to_le_bytes()), &self.build);
        for c in copies {
            key = mix(key, &(c.layer as u64).to_le_bytes());
            key = mix_str(key, &c.host.to_string_lossy());
            key = mix(mix(key, &c.size.to_le_bytes()), &c.mtime.to_le_bytes());
        }
        let path = self.made_path(rel, key);
        let record = record_path(&path);
        // (a copy whose last write is not known is read every time; a made file is served only when its size, then
        // its hash, are the record's)
        if copies.iter().all(|c| c.mtime != 0)
            && let Some(r) = self.rom.host(&record, false).and_then(|t| ArchiveRecord::parse(&t, copies.len()))
        {
            if r.members == 0 {
                self.out.used.insert(record);
                return Archive::Kept;
            }
            if self.cached_file(&path, &r) {
                self.out.used.insert(record);
                self.archive_said(rel, copies, &r, true);
                self.serve_made(rel, &path);
                return Archive::Merged { cached: true };
            }
        }
        let Some(head) = self.rom.game_head(rel, 4) else { return Archive::Plain };
        if !head.starts_with(b"SARC") {
            return Archive::Plain;
        }
        let Some(game) = self.rom.game(rel) else { return Archive::Plain };
        let mut data = Vec::with_capacity(copies.len());
        for c in copies {
            let Some(d) = self.rom.host(&c.host, is_zs(rel)) else {
                let line = format!(
                    "{rel}: {}'s copy cannot be decompressed (its frame gives no size, names a dictionary the game \
                     does not have, or holds too much): the copies are not made one, {}'s whole file is served",
                    (self.names)(c.layer),
                    (self.names)(top)
                );
                self.say(&line);
                return Archive::Unreadable;
            };
            data.push(d);
        }
        let refs: Vec<&[u8]> = data.iter().map(Vec::as_slice).collect();
        let m = match sarc::merge(&game, &refs, PART_MAX) {
            Ok(m) => m,
            Err(e) => {
                let line = match e {
                    sarc::SarcError::TooLarge => format!(
                        "{rel}: one archive of the mods' copies would be too large (over {} MiB, or larger than the \
                         copies together) or hold too many files: {}'s whole file is served",
                        PART_MAX >> 20,
                        (self.names)(top)
                    ),
                    sarc::SarcError::CopyUnreadable { copy } => format!(
                        "{rel}: {}'s copy cannot be read as an archive: the copies are not made one, {}'s whole file \
                         is served",
                        copies.get(copy).map(|c| (self.names)(c.layer)).unwrap_or_default(),
                        (self.names)(top)
                    ),
                    sarc::SarcError::Unreadable => format!(
                        "{rel}: the game's copy cannot be read as an archive: the copies are not made one, {}'s whole \
                         file is served",
                        (self.names)(top)
                    ),
                    sarc::SarcError::HashClash => format!(
                        "{rel}: two names of the copies have one hash, which an archive cannot hold: the copies are not \
                         made one, {}'s whole file is served",
                        (self.names)(top)
                    ),
                };
                self.say(&line);
                return if e == sarc::SarcError::TooLarge { Archive::Kept } else { Archive::Unreadable };
            }
        };
        let clashes = m.clashes.iter().map(|c| (c.loser, c.winner, clash_name(&c.member))).collect();
        let Some((bytes, members)) = m.archive else {
            let r = ArchiveRecord { members: 0, file_size: 0, file_hash: 0, copies: m.copies, clashes };
            if self.rom.write(&record, r.text().as_bytes(), false) {
                self.out.used.insert(record);
            }
            return Archive::Kept;
        };
        // (a file already there may be damaged or replaced: it is written again. The record is written after, and
        // only once the bytes on disk can be read back, so it never stands for an archive that is not there whole)
        let whole =
            format!("mods: cannot write {}: {}'s whole file is served for {rel}", path.display(), (self.names)(top));
        // (not `put`: a damaged one is not read whole first)
        if !self.rom.write(&path, &bytes, is_zs(rel)) && !holds(self.rom, &path, &bytes, is_zs(rel)) {
            host_sys::log::warn(&whole);
            return Archive::Kept;
        }
        self.out.written += 1;
        // (read back a piece at a time: the frame on disk is larger than the archive, and can be larger than a whole
        // read takes while the archive is not)
        let Some((file_size, file_hash)) = self.rom.host_hash(&path) else {
            host_sys::log::warn(&whole);
            return Archive::Kept;
        };
        let r = ArchiveRecord { members, file_size, file_hash, copies: m.copies, clashes };
        if self.rom.write(&record, r.text().as_bytes(), false) {
            self.out.used.insert(record);
        }
        self.archive_said(rel, copies, &r, false);
        self.serve_made(rel, &path);
        Archive::Merged { cached: false }
    }

    /// An archive made of several copies said in the log and counted for each copy's mod.
    fn archive_said(&mut self, rel: &str, copies: &[layers::LayerCopy], r: &ArchiveRecord, cached: bool) {
        let mut list = Vec::new();
        let mut shares = Vec::new();
        for (c, s) in copies.iter().zip(&r.copies) {
            let k = self.count(c.layer);
            k.archives_merged += 1;
            k.archive_lost += s.lost as usize;
            shares.push((c.layer, s.lost as usize));
            list.push(format!("{} of {}", s.used, (self.names)(c.layer)));
        }
        self.out.archives.insert(layers::key(rel), shares);
        let dropped = r.copies.last().is_some_and(|c| c.dropped > 0);
        let line = format!(
            "{rel}: {} mods' copies served as one archive, each file inside it from the mod that changed it ({}); {} \
             files in it{}, {}",
            copies.len(),
            list.join(", "),
            r.members,
            if dropped { ", some of the game's left out as the lowest mod has it" } else { "" },
            if cached { "as made before" } else { "made now" }
        );
        self.say(&line);
        for (k, (loser, winner, member)) in r.clashes.iter().enumerate() {
            let (Some(lo), Some(win)) = (copies.get(*loser), copies.get(*winner)) else { continue };
            let (a, b) = ((self.names)(lo.layer), (self.names)(win.layer));
            let words = format!("{rel}: {member} is changed by both {a} and {b}: {b}'s is used (lower in the list)");
            self.conflict_kept(rel, lo.layer, win.layer, &words);
            if k < CLASH_LINES {
                self.say(&words);
            } else if k == CLASH_LINES {
                let more = format!("{rel}: and {} more files changed by several mods", r.clashes.len() - CLASH_LINES);
                self.say(&more);
            }
        }
    }

    /// What the packs mods ship whole change, into the game's other packs that carry the same members (the module's
    /// doc): of the changes of one member of the game's, the lowest mod's. Said once the member files are in
    /// ([`Step::shared_said`]).
    fn shared(&mut self) {
        let packs: Vec<String> =
            self.b.table().iter().filter(|(k, e)| whole_pack(k, e)).map(|(_, e)| e.rel().to_owned()).collect();
        // (each member, by its name and the hash of the game's copy: its changes)
        let mut by: BTreeMap<(String, u64), Changes> = BTreeMap::new();
        // (the hash of the game's copy of each member a mod changes in a pack, by the pack's key and the member)
        let mut was: BTreeMap<(String, String), u64> = BTreeMap::new();
        // (the packs of each layer that cannot be read: what it changes is not known, so none of it goes anywhere)
        let mut unread: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for pack in packs {
            self.changed(&pack, &mut by, &mut was, &mut unread);
        }
        // (the members of the game's packs that the changes may newly name, by their files)
        let says: BTreeSet<&str> = by.values().flat_map(|c| &c.says).map(String::as_str).collect();
        let mut known: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if !says.is_empty() {
            for member in self.carriers().keys().filter(|m| says.contains(stem(m))) {
                known.entry(stem(member).to_owned()).or_default().push(member.clone());
            }
        }
        // (by the pack to put them into, so each is read once)
        let mut into: BTreeMap<String, Vec<Goes>> = BTreeMap::new();
        // (what each names newly, by its place in `shared`)
        let mut names: Vec<BTreeSet<&str>> = Vec::new();
        for ((member, game), changes) in &mut by {
            // (the lowest mod's first)
            changes.all.sort_by_key(|c| std::cmp::Reverse(c.1));
            let at = self.shared.len();
            self.shared.push(Shared {
                member: member.clone(),
                changes: std::mem::take(&mut changes.all),
                into: Vec::new(),
                out: Vec::new(),
                why: BTreeSet::new(),
            });
            let of_game = changes.says.iter().filter_map(|file| known.get(file)).flatten();
            names.push(changes.names.iter().chain(of_game).map(String::as_str).collect());
            let data = changes.same.then_some(&changes.data);
            for pack in self.carriers().get(member).into_iter().flatten() {
                let goes = Goes { at, game: *game, layer: changes.layer, data, here: false };
                into.entry(pack.clone()).or_default().push(goes);
            }
        }
        for (pack, members) in into {
            let Some(served) = self.served_pack(&pack) else { continue };
            let theirs = by_name(&served.0);
            let key = layers::key(&pack);
            let patched = self.patched.contains(&key);
            // (the mods whose copies of it are not served, as the copies are not made one: they have no part in it)
            let unserved: Vec<usize> = match self.b.find(&key) {
                Some(e) if !self.merged.contains(&key) => e.copies().iter().rev().skip(1).map(|c| c.layer).collect(),
                _ => Vec::new(),
            };
            // (the members that keep each layer's changes out, and the members to put here)
            let mut why = unread.clone();
            let mut here: Vec<Goes> = Vec::new();
            for mut goes in members {
                let Shared { member, changes, .. } = &self.shared[goes.at];
                let now = one(&theirs, member).map(|data| mix(SEED, data));
                goes.here = changes.iter().any(|c| c.1 == goes.layer && Some(c.2) == now);
                // (a member no mod changes in this pack is as the game's own pack has it; `None`: a mod took it out)
                let own = now.map(|now| *was.get(&(key.clone(), member.clone())).unwrap_or(&now));
                let lacks = names[goes.at].iter().filter(|n| !goes.here && !theirs.contains_key(**n));
                let mut reasons: BTreeSet<String> = lacks.map(|n| (*n).to_owned()).collect();
                if goes.data.is_none() || own != Some(goes.game) || patched || unserved.contains(&goes.layer) {
                    reasons.insert(member.clone());
                }
                if !reasons.is_empty() {
                    why.entry(goes.layer).or_default().extend(reasons);
                }
                here.push(goes);
            }
            // (a member whose winner stays out is not here for the mods above it either, unless the pack has theirs)
            loop {
                let before: usize = why.values().map(BTreeSet::len).sum();
                for goes in here.iter().filter(|g| !g.here && why.contains_key(&g.layer)).collect::<Vec<_>>() {
                    let Shared { member, changes, .. } = &self.shared[goes.at];
                    let now = one(&theirs, member).map(|data| mix(SEED, data));
                    for (_, layer, _) in changes.iter().filter(|c| c.1 != goes.layer && Some(c.2) != now) {
                        why.entry(*layer).or_default().insert(member.clone());
                    }
                }
                if why.values().map(BTreeSet::len).sum::<usize>() == before {
                    break;
                }
            }
            for Goes { at, layer, data, here, .. } in here {
                if let Some(why) = why.get(&layer) {
                    if !here {
                        self.shared[at].out.push(pack.clone());
                        self.shared[at].why.extend(why.iter().cloned());
                    }
                } else if let Some(data) = data {
                    // (the same bytes too, in a pack of a mod above: a part of a mod between them must lose there too)
                    let own = |of: &(Rc<str>, usize, u64)| of.1 == layer && layers::key(&of.0) == key;
                    if !(here && self.shared[at].changes.iter().any(own)) {
                        let member = self.shared[at].member.clone();
                        self.put(&pack, &member, Rc::clone(data), true, Some(layer));
                        self.shared[at].into.push((pack.clone(), !here));
                    }
                }
            }
        }
    }

    /// What [`Step::shared`] found, said, once a mod lower in the list has put its member files over it: whose changes
    /// lost, then what went into other packs.
    fn shared_said(&mut self) {
        let shared = std::mem::take(&mut self.shared);
        let mut lines = Vec::new();
        // (the members, by the pack whose change lost, its layer and the layer whose member files won them)
        let mut lost: BTreeMap<(&str, usize, usize), Names> = BTreeMap::new();
        // (the members and the packs they went into, by the pack they are of and its layer)
        let mut put: BTreeMap<(&str, usize), (Names, Names)> = BTreeMap::new();
        // (the same of those kept out, with the members that kept them out)
        let mut kept_out: BTreeMap<(&str, usize), (Names, Names, Names)> = BTreeMap::new();
        for s in &shared {
            let Some((pack, layer, data)) = s.changes.first() else { continue };
            let (pack, member) = (&**pack, s.member.as_str());
            // (what is put in a pack now, a member file's or the first change's: its layer and the hash of its bytes)
            let mut now = |pack: &str| self.put_one(pack, member).and_then(|p| Some((p.layer?, mix(SEED, &p.data))));
            let of_changes: Vec<_> = s.changes.iter().map(|c| now(&c.0)).collect();
            let into = s.into.iter().filter(|(to, other)| *other && now(to) == Some((*layer, *data)));
            let into: Names = into.map(|p| p.0.as_str()).collect();
            // (the packs left out that no member file is put in either)
            let out: Names = s.out.iter().filter(|to| now(to).is_none()).map(String::as_str).collect();
            if !out.is_empty() {
                let (members, packs, why) = kept_out.entry((pack, *layer)).or_default();
                members.insert(member);
                packs.extend(out);
                why.extend(s.why.iter().map(String::as_str));
            }
            // (of one mod's packs that differ, the first with other bytes)
            let other = s.changes.iter().find(|c| c.1 == *layer && c.2 != *data);
            if let (Some(other), None) = (other, of_changes[0]) {
                lines.push(format!(
                    "{} changes {member} one way in {pack} and another in {}: each pack has the one it was made with",
                    (self.names)(*layer),
                    other.0
                ));
            }
            for (c, now) in s.changes.iter().zip(of_changes) {
                // (nor is it lost to the mod's own member file)
                let Some((by, bytes)) = now.filter(|&(by, bytes)| by != c.1 && bytes != c.2) else { continue };
                if other.is_none() && (by, bytes) == (*layer, *data) {
                    let (a, b) = ((self.names)(c.1), (self.names)(by));
                    lines.push(format!(
                        "{member} is changed by both {a} (in {}) and {b} (in {pack}): {b}'s is used (lower \
                         in the list)",
                        c.0
                    ));
                } else {
                    lost.entry((&c.0, c.1, by)).or_default().insert(member);
                }
            }
            if !into.is_empty() {
                let (members, packs) = put.entry((pack, *layer)).or_default();
                members.insert(member);
                packs.extend(into);
            }
        }
        for ((pack, layer, low), members) in lost {
            lines.push(format!(
                "{pack}: {}'s changes inside it are not used: {} (lower in the list) puts its own in ({} files): {}",
                (self.names)(layer),
                (self.names)(low),
                members.len(),
                some(&members)
            ));
        }
        for ((pack, layer), (members, packs, why)) in kept_out {
            lines.push(format!(
                "{pack}: {}'s changes inside it are not put into {} packs that lack, or cannot take, {}: {}",
                (self.names)(layer),
                packs.len(),
                some(&why),
                some(&members)
            ));
        }
        for ((pack, layer), (members, packs)) in put {
            // (the made packs are made of it, which their paths' copies do not name)
            let hosts: Vec<PathBuf> = self
                .b
                .find(&layers::key(pack))
                .map(|e| e.copies().iter().map(|c| c.host.clone()).collect())
                .unwrap_or_default();
            for host in hosts {
                self.b.made_from(&host);
            }
            lines.push(format!(
                "{pack}: {}'s changes inside it are put into the other packs that have the same files ({} files, {} \
                 packs): {}",
                (self.names)(layer),
                members.len(),
                packs.len(),
                some(&members)
            ));
        }
        // (a mod of many packs leaves the log's lines, LINES, to the others)
        for line in lines.iter().take(SHARED_LINES) {
            self.say(line);
        }
        if lines.len() > SHARED_LINES {
            let more =
                format!("and {} more lines of what whole packs change in other packs", lines.len() - SHARED_LINES);
            self.say(&more);
        }
    }

    /// The members of a pack that each mod's own copy of it changes from the game's and that another of the game's packs
    /// carries too, whether or not the change is in the pack served: each change into `by`, by the member's name and the
    /// hash of the game's bytes, and that hash into `was`, by the pack's key and the member. A member the game's pack
    /// lacks, or that either holds several times, is none. A copy that cannot be read is put in `unread`, by its layer.
    fn changed(
        &mut self,
        pack: &str,
        by: &mut BTreeMap<(String, u64), Changes>,
        was: &mut BTreeMap<(String, String), u64>,
        unread: &mut BTreeMap<usize, BTreeSet<String>>,
    ) {
        let Some(game) = self.rom.game(pack) else { return };
        let game = by_name(&game);
        let key = layers::key(pack);
        let copies = self.b.find(&key).map(|e| e.copies().to_vec()).unwrap_or_default();
        let pack: Rc<str> = pack.into();
        // (the lowest mod's first: of the others' only the hash is wanted)
        for of in copies.iter().rev() {
            let copy = self.rom.host(&of.host, is_zs(&pack));
            let Some(copy) = copy.as_deref().and_then(read_names) else {
                unread.entry(of.layer).or_default().insert(pack.to_string());
                continue;
            };
            for (&name, &data) in &copy {
                let (Some(data), Some(theirs)) = (data, one(&game, name)) else { continue };
                if data == theirs || self.carriers().get(name).is_none_or(|c| c.len() < 2) {
                    continue;
                }
                let hash = mix(SEED, theirs);
                was.insert((key.clone(), name.to_owned()), hash);
                let c = by.entry((name.to_owned(), hash)).or_insert_with(|| Changes {
                    all: Vec::new(),
                    layer: of.layer,
                    data: data.into(),
                    same: true,
                    says: new_files(data, theirs),
                    names: BTreeSet::new(),
                });
                c.all.push((Rc::clone(&pack), of.layer, mix(SEED, data)));
                if of.layer < c.layer {
                    continue;
                }
                if of.layer > c.layer {
                    (c.layer, c.data, c.same) = (of.layer, data.into(), true);
                    c.says = new_files(data, theirs);
                    c.names.clear();
                } else if *c.data != *data {
                    // (it goes nowhere: what these bytes name is not asked)
                    c.same = false;
                }
                if !c.says.is_empty() {
                    c.names.extend(copy.keys().filter(|m| c.says.contains(stem(m))).map(|m| (*m).to_owned()));
                }
            }
        }
    }

    /// The member files: each member's last layer's file into the archive it names (added there when it lacks it) and
    /// into every game pack that carries it. Two mods' files of one member through different archives: the lower
    /// one's goes into each pack both reach, whichever archive each names (the archive the upper one names still has
    /// the member added, with the lower one's bytes).
    fn members(&mut self, parts: &Parts) {
        let mut by: BTreeMap<(String, String), Vec<&MemberFile>> = BTreeMap::new();
        for m in &parts.members {
            self.count(m.layer).members += 1;
            by.entry((layers::key(&m.archive), m.member.clone())).or_default().push(m);
        }
        let mut groups: Vec<_> = by
            .into_iter()
            .map(|(k, mut files)| {
                files.sort_by_key(|m| m.layer);
                (k, files)
            })
            .collect();
        // (the lowest in the list first; a pack a lower layer put the member in is not given a higher one's)
        groups.sort_by_key(|(_, files)| std::cmp::Reverse(files.last().map_or(0, |m| m.layer)));
        for ((_, member), files) in groups {
            let Some(&last) = files.last() else { continue };
            let lost = &files[..files.len() - 1];
            let Some(data) = self.rom.host(&last.host, false) else {
                self.count(last.layer).members_unused += 1;
                if !lost.is_empty() {
                    let own = format!("{} (lower in the list) puts its own in", (self.names)(last.layer));
                    self.say_lost(lost, &member, &own);
                }
                continue;
            };
            let data: Rc<[u8]> = data.into();
            let mut packs: Vec<(String, bool)> = Vec::new();
            if self.is_file(&last.archive) {
                packs.push((last.archive.clone(), false));
            }
            let named = layers::key(&last.archive);
            let carriers = self.carriers().get(&member).cloned().unwrap_or_default();
            packs.extend(carriers.into_iter().filter(|p| layers::key(p) != named).map(|p| (p, true)));
            let mut used = false;
            // (the layers lower in the list that won a pack it would go into, and those packs)
            let mut won: BTreeMap<usize, Vec<String>> = BTreeMap::new();
            for (pack, only_replace) in packs {
                // (a mod lower in the list whose whole copy of the pack changes the member wins; so does one whose
                // member file, through another archive, put the member in this pack: its bytes stay, and the archive
                // this one names still has the member added when it lacks it. The higher of the two is the one whose
                // bytes the pack writer ends up writing)
                let whole = self.pack_changes(&pack, &member).filter(|&top| top > last.layer);
                let queued = self.put_one(&pack, &member).and_then(|p| {
                    let top = p.layer.filter(|&top| top > last.layer)?;
                    p.only_replace &= only_replace;
                    Some(top)
                });
                if let Some(top) = whole.max(queued) {
                    won.entry(top).or_default().push(pack);
                    continue;
                }
                self.put(&pack, &member, data.clone(), only_replace, Some(last.layer));
                used = true;
            }
            let who = if used || won.is_empty() {
                // (built only when a file of the group lost)
                if lost.is_empty() {
                    String::new()
                } else {
                    format!("{} (lower in the list) puts its own in", (self.names)(last.layer))
                }
            } else {
                self.winners(&won)
            };
            // (the group's other files lost to its last one, or to the layers that beat it in every pack)
            self.say_lost(lost, &member, &who);
            let c = self.count(last.layer);
            if used {
                c.members_used += 1;
            } else if !won.is_empty() {
                c.members_unused += 1;
                let line = format!("{}'s {}/{member} is not used: {who}", (self.names)(last.layer), last.archive);
                self.say(&line);
            } else {
                c.members_unused += 1;
                let line = format!(
                    "{}'s {}/{member} goes nowhere: no archive of that path, and no game pack carries it",
                    (self.names)(last.layer),
                    last.archive
                );
                self.say(&line);
            }
        }
    }

    /// Member files that lost (`who`: to whom): counted unused, each said.
    fn say_lost(&mut self, lost: &[&MemberFile], member: &str, who: &str) {
        for m in lost {
            self.count(m.layer).members_unused += 1;
            let line = format!("{}'s {}/{member} is not used: {who}", (self.names)(m.layer), m.archive);
            self.say(&line);
        }
    }

    /// The mods lower in the list that won a member's packs, each with the packs it won.
    fn winners(&self, won: &BTreeMap<usize, Vec<String>>) -> String {
        if won.len() == 1
            && let Some((layer, packs)) = won.iter().next()
        {
            return format!("{} (lower in the list) puts its own in {}", (self.names)(*layer), packs.join(", "));
        }
        let each: Vec<String> =
            won.iter().map(|(layer, packs)| format!("{} in {}", (self.names)(*layer), packs.join(", "))).collect();
        format!("mods lower in the list put their own in: {}", each.join("; "))
    }

    /// The patches of one target applied to `base` (a BYML document, a text archive, an event flow or the sound
    /// links): the bytes made, `None` when nothing applied. Says the conflicts and the ops that failed, and counts each
    /// file. `source`: the file `base` was read from (another than the target, for one made from it). With the bytes, the
    /// actors of an event flow its patches ask for ([`crate::evfl::Applied::asked`]).
    fn apply(
        &mut self,
        target: &str,
        source: &str,
        base: &[u8],
        reads: &[&Read],
        parts: &Parts,
    ) -> Option<(Vec<u8>, BTreeSet<usize>)> {
        let uses: Vec<PatchUse<'_>> = reads
            .iter()
            .map(|r| PatchUse {
                patch: &r.patch,
                layer: i32::try_from(parts.patches[r.file].layer).unwrap_or(i32::MAX),
            })
            .collect();
        // (the target's own header picks the applier: an event flow takes the flow patches, the sound links the links
        // patches, any other file the rest, the links patches too (the sound lists' half); a patch of another kind
        // fails alone, and the others still apply)
        let flow = crate::evfl::is_flow(base);
        let links = crate::xlink::is_sound_links(target, base);
        // (a text archive is the file its texts patches name: a links patch has no half there)
        let text_archive = !flow && !links && uses.iter().any(|u| u.patch.kind == PatchKind::Texts);
        let fits = |u: &PatchUse<'_>| match u.patch.kind {
            PatchKind::Flow => flow,
            PatchKind::Links => !flow && !text_archive,
            _ => !flow && !links,
        };
        let index: Vec<usize> = (0..uses.len()).filter(|&i| fits(&uses[i])).collect();
        let fit: Vec<PatchUse<'_>> = index.iter().map(|&i| uses[i]).collect();
        let mut wrong: Vec<OpFailure> = Vec::new();
        for (i, u) in uses.iter().enumerate().filter(|(_, u)| !fits(u)) {
            let why = if flow {
                format!(
                    "{target} is an event flow: only flow patches apply to it ({} patches do not)",
                    u.patch.kind.key()
                )
            } else if links {
                format!(
                    "{target} is the sound links: only links patches apply to it ({} patches do not)",
                    u.patch.kind.key()
                )
            } else if u.patch.kind == PatchKind::Links {
                format!("{target} is a text archive: a links patch does not apply to it")
            } else {
                format!("{target} is no event flow: a flow patch does not apply to it")
            };
            wrong.push(OpFailure { patch: i, op: 0, why });
        }
        let texts = fit.iter().any(|u| u.patch.kind == PatchKind::Texts);
        // (a "where" resolved as it applied: its matches are what conflicts are read from)
        let mut resolved: Vec<Option<Patch>> = Vec::new();
        let mut unmatched: Vec<(usize, usize)> = Vec::new();
        // (a flow patch's ops that name a character without saying whether to bring it in)
        let mut unsaid: Vec<(usize, usize)> = Vec::new();
        let mut asked = BTreeSet::new();
        // (a BYML file's own document before the patches: its conflicts read with it, two adds at one path going into a
        //  list, or one of them into a map)
        let mut before: Option<Document> = None;
        let names = self.names;
        let mod_id = |layer: i32| usize::try_from(layer).map(names).unwrap_or_default();
        // (two mods' flow ops that send one answer to two places: known as they apply)
        let mut sent: Vec<Conflict> = Vec::new();
        let (made, failures) = if fit.is_empty() {
            (None, Vec::new())
        } else if flow {
            // (each mod's new events named after it)
            let out = crate::evfl::apply(base, &fit, &mod_id);
            (unsaid, asked) = (out.unsaid, out.asked);
            sent = out
                .conflicts
                .into_iter()
                .map(|c| Conflict { loser: index[c.loser], winner: index[c.winner], ..c })
                .collect();
            (out.flow, out.failures)
        } else if links {
            // (each op judged by the lists as the links stand when it applies: the lists before their patches, with
            // the links ops applied so far, in the links' own order)
            let lists = self.lists.get(&product(target));
            let then = RefCell::new(lists.map(|l| l.base.clone()));
            // (the ops applied since the lists last changed: one given again is held and changes nothing, so it is not
            // judged again)
            let same = RefCell::new(BTreeSet::new());
            let pair = |user: &str, set: &str| (user.to_owned(), set.to_owned());
            let listed = |user: &str, set: &str| {
                same.borrow().contains(&pair(user, set))
                    || lists.zip(then.borrow().as_ref()).is_some_and(|(l, then)| l.holds(then, user, set))
            };
            let applied = |user: &str, set: &str| {
                if same.borrow().contains(&pair(user, set)) {
                    return;
                }
                if let Some(then) = then.borrow_mut().as_mut()
                    && crate::patch::apply_sound_list_op(then, user, set)
                {
                    same.borrow_mut().clear();
                }
                same.borrow_mut().insert(pair(user, set));
            };
            let out = crate::xlink::apply(base, &fit, &listed, &applied);
            (out.links, out.failures)
        } else if texts {
            let out = text::apply(base, &fit, Tags::game());
            (out.archive, out.failures)
        } else {
            match Document::read(base) {
                Ok(mut doc) => {
                    before = Some(doc.clone());
                    let out = crate::patch::apply(&mut doc, &fit);
                    let made = if out.applied > 0 { doc.write().ok() } else { None };
                    (resolved, unmatched) = (out.resolved, out.unmatched);
                    (made, out.failures)
                }
                Err(e) => {
                    for &i in &index {
                        let f = &parts.patches[reads[i].file];
                        self.count_of(f).patch_failed += 1;
                        let line = format!("{}'s {}: {target} is no BYML file ({e})", self.by(f), f.name);
                        self.say(&line);
                    }
                    if wrong.is_empty() {
                        return None;
                    }
                    (None, Vec::new())
                }
            }
        };
        let mut failures: Vec<OpFailure> =
            failures.into_iter().map(|f| OpFailure { patch: index[f.patch], ..f }).collect();
        failures.append(&mut wrong);
        let mut checked = uses.clone();
        for (&i, p) in index.iter().zip(&resolved) {
            if let Some(p) = p {
                checked[i].patch = p;
            }
        }
        for (k, op) in unmatched {
            let p = &parts.patches[reads[index[k]].file];
            let line = format!("{}'s {}: op {}'s \"where\" matches nothing in {target}", self.by(p), p.name, op + 1);
            self.say(&line);
        }
        for (k, op) in unsaid {
            let p = &parts.patches[reads[index[k]].file];
            let value = uses[index[k]].patch.ops[op].value.as_ref();
            let text = |key: &str| value.and_then(|v| v.get(key)).and_then(Json::as_str);
            let actor = text("actor");
            // (in a talk made from a character's own, that name is whoever starts it; one by its own name in the scene
            // is another)
            if source != target
                && actor == Some(crate::evfl::flow_name(source))
                && text("instance").unwrap_or_default().is_empty()
            {
                continue;
            }
            let line = format!(
                "{}'s {}: op {} names {} in {target}, who takes part only when they are on the map already \
                 (\"create\": true on the op brings them in when they are not, \"create\": false says this is meant)",
                self.by(p),
                p.name,
                op + 1,
                actor.unwrap_or("a character")
            );
            self.say(&line);
        }
        for c in crate::patch::conflicts_in(&checked, before.as_ref(), &mod_id).into_iter().chain(sent) {
            let (lose, win) = (parts.patches[reads[c.loser].file].layer, parts.patches[reads[c.winner].file].layer);
            let model = c.path.strip_suffix("/ModelProjectName").filter(|_| target.starts_with("RSDB/ActorInfo."));
            let model = |of: usize| self.models.get(&(of, model?.to_owned())).copied();
            if model(win) == Some(true) && model(lose).is_some() {
                continue;
            }
            let (a, b) = ((self.names)(lose), (self.names)(win));
            let words =
                format!("Both {a} and {b} set {}'s {}: {b}'s is used", leaf(target), c.path.trim_start_matches('/'));
            self.conflict(target, lose, win, &words);
        }
        let mut failed: BTreeSet<usize> = BTreeSet::new();
        for f in &failures {
            let p = &parts.patches[reads[f.patch].file];
            // (nothing wrong with the patch: each of the mod's items the bag cannot hold, by its name)
            if f.why == crate::patch::NOT_KEPT {
                let item = uses[f.patch].patch.ops[f.op].path.trim_start_matches("item ");
                let line = format!(
                    "{}: Link's bag cannot hold {item}: that needs save.flags in mod.toml's permissions (the game then plays \
                     in a save folder of the mod's own)",
                    (self.names)(p.layer)
                );
                self.say(&line);
                continue;
            }
            if !failed.insert(f.patch) {
                continue;
            }
            let line = format!("{}'s {}: op {} does not apply to {target}: {}", self.by(p), p.name, f.op + 1, f.why);
            self.say(&line);
        }
        for &u in &failed {
            self.count_of(&parts.patches[reads[u].file]).patch_failed += 1;
        }
        made.map(|made| (made, asked))
    }

    /// The patches `kept` counted as applied: once what they made is served, or put into its pack.
    fn count_patched(&mut self, kept: &[&Read], parts: &Parts) {
        for r in kept {
            self.count_of(&parts.patches[r.file]).patched += 1;
        }
    }

    /// The patches whose layer is below `top` are taken by that layer's whole copy: left out, and said and counted
    /// once (a patch file not in `taken` yet, which keeps it).
    fn keep_above<'r>(
        &mut self,
        target: &str,
        reads: &[&'r Read],
        top: Option<usize>,
        parts: &Parts,
        taken: &mut BTreeSet<usize>,
    ) -> Vec<&'r Read> {
        let mut kept = Vec::new();
        for &r in reads {
            let p = &parts.patches[r.file];
            match top {
                Some(top) if top > p.layer => {
                    if !taken.insert(r.file) {
                        continue;
                    }
                    self.count_of(p).patch_taken += 1;
                    let line = format!(
                        "{}'s {} is not used: {} (lower in the list) serves {target} whole",
                        self.by(p),
                        p.name,
                        (self.names)(top)
                    );
                    self.say(&line);
                }
                _ => kept.push(r),
            }
        }
        kept
    }

    /// The typed patches read, in the order they are applied; `new`, the mods' new actors.
    fn read_patches(&mut self, parts: &Parts, new: &BTreeSet<String>) -> Vec<Read> {
        let mut reads: Vec<Read> = Vec::new();
        for (i, f) in parts.patches.iter().enumerate() {
            self.count_of(f).patch_files += 1;
            let text = match &f.text {
                Some(t) => Some(t.clone()),
                None => self.rom.host(&f.host, false),
            }
            .filter(|t| t.len() < PATCH_MAX);
            match text.as_deref().map(Patch::parse) {
                // (what the game saves changes only by a content module's declaration, where save.flags is asked for)
                Some(Ok(patch)) if f.name.starts_with("patches/") && patch.ops.iter().any(crate::patch::item_saved) => {
                    self.count(f.layer).patch_bad += 1;
                    let line = format!(
                        "{}'s {} is not used: an item op's \"saved\" is a content module's (its patch, with the permission \
                         save.flags)",
                        self.by(f),
                        f.name
                    );
                    self.say(&line);
                }
                Some(Ok(mut patch)) => {
                    // (Longshot's own, by its name: never by its JSON, which a mod writes)
                    patch.own = f.name.starts_with(OWN);
                    let mut text = text.unwrap_or_default();
                    // (a file of the mods' that was not made: its op left out, and out of the made file's key)
                    for file in without_absent(&mut patch, &f.name, |file| self.named(file)) {
                        text.extend_from_slice(format!("\nabsent {file}").as_bytes());
                    }
                    if patch.ops.is_empty() {
                        continue;
                    }
                    let uses_new = patch.ops.iter().any(|op| actor_used(patch.kind, op, new).is_some());
                    reads.push(Read { file: i, patch, text, uses_new });
                }
                Some(Err(e)) => {
                    self.count_of(f).patch_bad += 1;
                    let line = format!("{}'s {} is not a patch file: {e}", self.by(f), f.name);
                    self.say(&line);
                }
                None => {
                    self.count_of(f).patch_bad += 1;
                    let line = format!("{}'s {} cannot be read", self.by(f), f.name);
                    self.say(&line);
                }
            }
        }
        // (by target, then the layers' order, then the file's path)
        reads.sort_by(|a, b| {
            let (pa, pb) = (&parts.patches[a.file], &parts.patches[b.file]);
            (layers::key(&a.patch.target), pa.layer, &pa.name).cmp(&(layers::key(&b.patch.target), pb.layer, &pb.name))
        });
        reads
    }

    /// The typed patches of `reads` by target, in the order they are applied: a target made from another file (`from`)
    /// after that file's own patches, whatever the two names' order, in the same pass or a later one, so it is made of
    /// the file as every mod patched it. Worked out once, before both passes: what the first makes changes nothing here.
    fn groups(&self, reads: &[Read]) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        let mut by_target: BTreeMap<String, usize> = BTreeMap::new();
        let mut at = 0;
        while at < reads.len() {
            let key = layers::key(&reads[at].patch.target);
            let end =
                reads[at..].iter().position(|r| layers::key(&r.patch.target) != key).map_or(reads.len(), |n| at + n);
            by_target.insert(key, groups.len());
            groups.push(Group { at, end, late: reads[at..end].iter().any(|r| r.uses_new), no: false });
            at = end;
        }
        // (a new file: what it is made from, and that file's own patches when it has some)
        let made_of: Vec<Option<Option<usize>>> = groups
            .iter()
            .map(|g| {
                let from = reads[g.at..g.end].iter().find_map(|r| r.patch.from.as_deref())?;
                (!self.is_file(&reads[g.at].patch.target)).then(|| by_target.get(&layers::key(from)).copied())
            })
            .collect();
        // (how many patched files it is made from, one from another)
        let mut depths = vec![0; groups.len()];
        for g in 0..groups.len() {
            let (mut up, mut new) = (g, 0);
            while let Some(source) = made_of[up] {
                new += 1;
                if new > crate::patch::FROM_MAX {
                    groups[g].no = true;
                    break;
                }
                let Some(source) = source else { break };
                up = source;
                depths[g] += 1;
                groups[g].late |= reads[groups[up].at..groups[up].end].iter().any(|r| r.uses_new);
            }
        }
        let mut order: Vec<usize> = (0..groups.len()).collect();
        // (the links patches' sound lists before the sound links: an op applies to the links where the lists hold its
        // half, Step::lists)
        order.sort_by_cached_key(|&g| {
            let Group { at, end, .. } = groups[g];
            let links = reads[at..end].iter().any(|r| r.patch.kind == PatchKind::Links);
            (depths[g], !(links && !layers::key(&reads[at].patch.target).starts_with("slink2/")))
        });
        let mut groups: Vec<Option<Group>> = groups.into_iter().map(Some).collect();
        order.into_iter().filter_map(|g| groups[g].take()).collect()
    }

    /// The typed patches of `reads` applied: each target's together, onto the file the layers serve, or onto the member
    /// in every pack that carries it. With `late`, the targets of the second pass ([`Group::late`]); without, the others.
    fn patches(&mut self, reads: &[Read], groups: &[Group], parts: &Parts, late: bool) {
        for g in groups.iter().filter(|g| g.late == late) {
            let group: Vec<&Read> = reads[g.at..g.end].iter().collect();
            let target = group[0].patch.target.clone();
            // (a target neither the game nor a mod has, made from the file a patch names: the first of them)
            let from = group.iter().find_map(|r| r.patch.from.clone());
            if self.is_file(&target) {
                self.patch_file(&target, &target, &group, parts);
            } else if g.no {
                for r in &group {
                    self.count(parts.patches[r.file].layer).patch_failed += 1;
                }
                self.say(&format!(
                    "{target} is not made: the files it is made from (\"from\") name each other, or are more than {}",
                    crate::patch::FROM_MAX
                ));
            } else if let Some(from) = from.as_deref().filter(|f| self.is_file(f)) {
                self.other_sources(&target, &group, parts, true);
                self.patch_file(&target, from, &group, parts);
            } else {
                self.patch_member(&target, &group, parts);
            }
        }
    }

    /// Told: the patches of a new target that name another file to make it from than the first of them, whose file it is
    /// made from. Their ops still apply, to a file they were not written for. With `found` false the first one's file
    /// is missing, so nothing is made: told why the other's is not taken in its place.
    fn other_sources(&mut self, target: &str, group: &[&Read], parts: &Parts, found: bool) {
        let mut froms = group.iter().filter_map(|r| Some((&parts.patches[r.file], r.patch.from.as_deref()?)));
        let Some((first, used)) = froms.next() else { return };
        for (p, from) in froms.filter(|(_, f)| layers::key(f) != layers::key(used)) {
            let a = format!("{}'s {}", (self.names)(first.layer), first.name);
            let b = format!("{}'s {}", (self.names)(p.layer), p.name);
            let line = if found {
                format!(
                    "{target} is made from {used}, as {a} says, not from {from}, as {b} does: that one's changes are \
                     applied to {used} too"
                )
            } else {
                format!(
                    "{target} is not made from {from} either, as {b} says: {a} comes first, and the file it names \
                     ({used}) is missing"
                )
            };
            self.say(&line);
        }
    }

    /// The patches of `target` onto the file served at `source` (the target itself, or the file a new target is made
    /// from), the result served at `target`.
    fn patch_file(&mut self, target: &str, source: &str, group: &[&Read], parts: &Parts) {
        let Some((base, top)) = self.served(source) else {
            for r in group {
                let p = &parts.patches[r.file];
                self.count_of(p).patch_failed += 1;
            }
            let line = format!("{source} cannot be read: the patches of {target} are not applied");
            self.say(&line);
            return;
        };
        // (made from another file: no mod serves the target whole, whatever serves its source)
        let top = if source == target { top } else { None };
        let kept = self.keep_above(target, group, top, parts, &mut BTreeSet::new());
        if kept.is_empty() {
            return;
        }
        let Some((mut made, asked)) = self.apply(target, source, &base, &kept, parts) else { return };
        // (a flow made from another file is named after its own file: the game finds a flowchart by the name its
        // event's row gives, `Work/Event/EventFlow/<name>.evfc`)
        if source != target && crate::evfl::is_flow(&made) {
            let name = crate::evfl::flow_name(target);
            // (and in one made from a character's own talk, whoever starts it speaks, not that character)
            let of = crate::evfl::flow_name(source);
            match crate::evfl::made_from(&made, name, of, &asked) {
                Some(m) => {
                    made = m.flow;
                    if !m.others.is_empty() {
                        let line = format!(
                            "{target}: made from {of}'s own flow, it also names {}, who take part only when they are \
                             on the map already (\"create\": true on an op that names one brings them in when they are \
                             not)",
                            m.others.join(", ")
                        );
                        self.say(&line);
                    }
                }
                None => {
                    let line = format!("{target}: its flowchart cannot be named {name}: the game may not find it");
                    self.say(&line);
                }
            }
        }
        let mut key = mix_str(mix(SEED, b"longshot merged file 1"), target);
        if source != target {
            // (a flow made from another file is named after its target: "named 1")
            key = mix_str(mix_str(key, source), "named 1");
        }
        key = mix(key, &mix(SEED, &base).to_le_bytes());
        for r in &kept {
            key = mix(key, &r.text);
            if r.patch.kind == PatchKind::Flow {
                // (a flow patch's new events and its own flags are named after its mod: the same text of another mod
                // makes another file)
                key = mix_str(key, &(self.names)(parts.patches[r.file].layer));
            }
        }
        // (the made bytes too: a newer writer of the same patches, a check it now refuses, makes another file, never
        // the one an older version left in the cache)
        key = mix(key, &made);
        if self.serve(target, key, &made) {
            self.count_patched(&kept, parts);
            self.record_lists(target, &base, &made, &kept);
            // (a patch taken by a whole copy above it too: its mod's own compound is its answer to it all the same)
            let by: BTreeSet<usize> = group.iter().map(|r| parts.patches[r.file].layer).collect();
            self.follow_compounds(target, (&base, top), &made, &by);
        }
    }

    /// The events' rows given the flows they can reach now that the mods' flows and rows are served, those they do not
    /// list ([`crate::evrows`]): without them the event does not start. Nothing is read when no mod serves a flow or a
    /// row. A call of a flow there is none of is told.
    fn event_rows(&mut self) {
        let tables: Vec<(String, String)> = (self.rom.game_list("RSDB").unwrap_or_default().into_iter())
            .filter_map(|(name, _)| {
                let version = name.strip_prefix(EVENT_INFO)?;
                Some((format!("RSDB/{name}"), format!("RSDB/{EVENT_SETTING}{version}")))
            })
            .collect();
        // (each flow's files, by its name in lower case: the game's, and the mods')
        let served = |e: &layers::Entry| !e.is_dir() && (e.top().is_some() || e.made().is_some());
        let mut files: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut changed: BTreeSet<String> = BTreeSet::new();
        for (key, e) in self.b.table().iter().filter(|(_, e)| served(e)) {
            if let Some(flow) = flow_of(key) {
                changed.insert(flow.to_owned());
                files.entry(flow.to_owned()).or_default().insert(key.to_owned(), e.rel().to_owned());
            }
        }
        let is_served = |rel: &str| self.b.find(&layers::key(rel)).is_some_and(served);
        let tables: Vec<(String, String, bool)> = tables
            .into_iter()
            .map(|(info, settings)| {
                let of_a_mod = is_served(&info) || is_served(&settings);
                (info, settings, of_a_mod)
            })
            .filter(|t| t.2 || !changed.is_empty())
            .collect();
        if tables.is_empty() {
            return;
        }
        for (name, is_dir) in self.rom.game_list(FLOWS).unwrap_or_default() {
            let rel = format!("{FLOWS}/{name}");
            let key = layers::key(&rel);
            if let Some(flow) = flow_of(&key).filter(|_| !is_dir) {
                files.entry(flow.to_owned()).or_default().insert(key.clone(), rel);
            }
        }
        let mut known: BTreeMap<String, Option<Rc<crate::evfl::Calls>>> = BTreeMap::new();
        let mut told: BTreeSet<(String, String)> = BTreeSet::new();
        for (info_rel, settings_rel, of_a_mod) in tables {
            let read = |rel: &str| Document::read(&self.served(rel)?.0).ok();
            let (Some((base, _)), Some(settings)) = (self.served(&info_rel), read(&settings_rel)) else { continue };
            let Ok(mut info) = Document::read(&base) else { continue };
            let game = |rel: &str| Document::read(&self.rom.game(rel)?).ok();
            let was = of_a_mod.then(|| Some((game(&info_rel)?, game(&settings_rel)?))).flatten();
            let was = was.as_ref().map(|(info, settings)| crate::evrows::Tables { info, settings });
            let mut calls = |name: &str| {
                let key = name.to_ascii_lowercase();
                if let Some(c) = known.get(&key) {
                    return c.clone();
                }
                // (a flow of several versions: what any of them calls. One with no flowchart calls nothing)
                let all = files.get(&key).map(|rels| {
                    let mut all = crate::evfl::Calls::new();
                    for rel in rels.values() {
                        let flow = self.served(rel).and_then(|(b, _)| crate::evfl::calls(&b)).unwrap_or_default();
                        for (entry, calls) in flow {
                            all.entry(entry).or_default().extend(calls);
                        }
                    }
                    Rc::new(all)
                });
                known.insert(key, all.clone());
                all
            };
            let done = crate::evrows::complete(&mut info, &settings, was.as_ref(), &changed, &mut calls);
            told.extend(done.unknown);
            if done.added.is_empty() {
                continue;
            }
            let Ok(made) = info.write() else { continue };
            let key = mix_str(mix(SEED, b"longshot event rows 1"), &info_rel);
            if !self.serve(&info_rel, mix(key, &made), &made) {
                continue;
            }
            let some = |names: &[String]| {
                let more = names.len().saturating_sub(ROW_NAMES);
                let first = names[..names.len() - more].join(", ");
                if more > 0 { format!("{first} and {more} more") } else { first }
            };
            let rows: Vec<String> = done.added.iter().map(|(row, flows)| format!("{row} ({})", some(flows))).collect();
            self.say(&format!(
                "the flows their events call added to {} events' SubFlowList: {}",
                rows.len(),
                some(&rows)
            ));
        }
        for (flow, name) in told {
            self.say(&format!("the event flow {flow} calls {name}, which is no event flow of the game's or a mod's"));
        }
    }

    /// The game's sound lists `made` (from `base`), served at `target`, kept for the sound links of their version
    /// ([`Step::lists`]) with the links ops of `reads`. Whether an op's half is held is read from what was made, after
    /// every patch of the file (a later one can take the names away again).
    fn record_lists(&mut self, target: &str, base: &[u8], made: &[u8], reads: &[&Read]) {
        if !is_sound_lists(target) {
            return;
        }
        let ops: BTreeSet<(String, String)> = (reads.iter().filter(|r| r.patch.kind == PatchKind::Links))
            .flat_map(|r| &r.patch.ops)
            .filter_map(|op| Some((op.key.clone()?, op.value.as_ref()?.as_str()?.to_owned())))
            .collect();
        if ops.is_empty() {
            return;
        }
        let (Ok(base), Ok(made)) = (Document::read(base), Document::read(made)) else { return };
        self.lists.insert(product(target), SoundLists { base, made, ops });
    }

    /// A map's placements patched (`target` its Static or Dynamic placements, `whole` what they were made from and the
    /// layer of the mod that ships it, `made` after): the bodies its compounds baked of the placements removed or moved
    /// follow them ([`crate::phive::edit`]), each compound file (one a tile of a field) served edited.
    ///
    /// The game's compounds have their bodies where the game's own placements are, so what changed is told from the
    /// game's file, never from another mod's whole copy of it. A compound a mod ships has them where that mod's
    /// placements are: the copy the patches apply to, when it ships it; any other copy of its own, or a patch of these
    /// (`by`, their layers, used or not), is its own answer to them, and its compound is served as it is.
    fn follow_compounds(
        &mut self,
        target: &str,
        (base, whole): (&[u8], Option<usize>),
        made: &[u8],
        by: &BTreeSet<usize>,
    ) {
        let Some((folder, map)) = compounds_of(target) else { return };
        // (a map of a mod's own: its folder as the target spells it)
        let dir = self.game_folder(&folder).unwrap_or(folder);
        // (its cost at the start, said with what it did: none for a map whose placements no mod patched, as this runs
        //  only for a placement file a mod's patch made)
        let began = std::time::Instant::now();
        let Some(made) = Document::read(made).ok().and_then(|d| d.root) else { return };
        let changed = |from: &[u8]| {
            let from = Document::read(from).ok().and_then(|d| d.root)?;
            Some(crate::phive::edit::placements_changed(&from, &made))
        };
        // (a placement file the game has not: none of its bodies either, only those of the mod that ships it)
        let of_game = match self.rom.game_original(target) {
            Some(game) => match changed(&game) {
                Some(edits) => edits,
                None => return,
            },
            None => Vec::new(),
        };
        let mut of_whole: Option<Vec<crate::phive::edit::Edit>> = None;
        // (the game's, and those only a mod has: a tile its own placement file needs, under a name the game has not.
        //  Each once, by its key, as the game spells it when it has it)
        let mut files: BTreeMap<String, String> = (self.rom.game_list(&dir).unwrap_or_default().into_iter())
            .filter(|(n, d)| !d && compound_of_map(n, &map))
            .map(|(n, _)| format!("{dir}/{n}"))
            .map(|rel| (layers::key(&rel), rel))
            .collect();
        let under = format!("{}/", layers::key(&dir));
        for (key, e) in self.b.table().iter().filter(|(_, e)| !e.is_dir() && e.top().is_some()) {
            if key.strip_prefix(&under).is_some_and(|n| !n.contains('/') && compound_of_map(n, &map)) {
                files.entry(key.to_owned()).or_insert_with(|| e.rel().to_owned());
            }
        }
        // (a field has hundreds of tiles, most of a second to read them all: the first start after a change of what is
        //  removed or moved reads them and keeps which hold one, a later one reads those only; none moved, none read.
        //  Kept under a name of all it is told from: the game's build, its tiles' names and sizes, and every placement
        //  removed or moved, whichever mods' patches did it)
        let record = {
            let key = mix_str(mix_str(mix_str(SEED, TILES_RECORD), &self.build), &map);
            let key = files
                .values()
                .fold(key, |h, rel| mix(mix_str(h, rel), &self.rom.game_size(rel).unwrap_or(0).to_le_bytes()));
            let key = of_game.iter().fold(key, |h, e| mix(h, &e.hash.to_le_bytes()));
            self.files_dir.join(format!("{key:016x}.{map}.tiles"))
        };
        let known: Option<BTreeSet<String>> = if of_game.is_empty() {
            Some(BTreeSet::new())
        } else {
            self.rom.host(&record, false).and_then(|text| tiles_kept(&text))
        };
        let mut held = String::new();
        let (mut tiles, mut bodies, mut followed) = (0, 0, BTreeSet::new());
        for (key, rel) in files {
            let shipped = self.b.find(&key).is_some_and(|e| e.top().is_some());
            if !shipped && known.as_ref().is_some_and(|k| !k.contains(&rel)) {
                continue;
            }
            let read = self.served(&rel);
            // (a mod's own in the game's place, or one that could not be read: not known, so read again next time)
            if shipped || read.as_ref().is_none_or(|(data, _)| crate::phive::edit::holds_any(data, &of_game)) {
                held.push_str(&rel);
                held.push('\n');
            }
            let Some((data, top)) = read else {
                let line = format!("{rel}: cannot be read: its bodies do not follow {}'s placements", leaf(target));
                self.say(&line);
                continue;
            };
            let its_own = |layer: usize| {
                by.contains(&layer)
                    || whole != Some(layer)
                        && (self.b.find(&layers::key(target)))
                            .is_some_and(|e| e.copies().iter().any(|c| c.layer == layer))
            };
            if top.is_some_and(its_own) {
                let line = format!("{rel}: shipped by a mod that changes {} itself: served as it is", leaf(target));
                self.say(&line);
                continue;
            }
            // (a mod's tile with an actor that only another mod's whole file places: where the tile's own mod put it is
            //  not known, so its body is not moved)
            if top.is_some() && top != whole {
                let more = of_whole.get_or_insert_with(|| changed(base).unwrap_or_default()).iter();
                let more: Vec<_> = more.filter(|e| !of_game.iter().any(|g| g.hash == e.hash)).copied().collect();
                if !more.is_empty() && crate::phive::edit::holds_any(&data, &more) {
                    let line = format!(
                        "{rel}: it has bodies of placements the game's {} has not, which another mod's has: they stay \
                         where they were",
                        leaf(target)
                    );
                    self.say(&line);
                }
            }
            let edits = if top.is_some() && top == whole {
                &*of_whole.get_or_insert_with(|| changed(base).unwrap_or_default())
            } else {
                &of_game
            };
            match crate::phive::edit::edit(&data, edits) {
                Ok(Some(e)) => {
                    for (hash, why) in &e.left {
                        let line = format!(
                            "{rel}: the bodies of {}'s placement {hash:#x} stay where they were: {why}",
                            leaf(target)
                        );
                        self.say(&line);
                    }
                    if e.actors.is_empty() {
                        continue;
                    }
                    let key = mix(
                        mix_str(mix(SEED, b"longshot compound follows 1"), &rel),
                        &mix(SEED, &e.file).to_le_bytes(),
                    );
                    if self.serve(&rel, key, &e.file) {
                        tiles += 1;
                        bodies += e.instances;
                        followed.extend(e.actors);
                    }
                }
                Ok(None) => {}
                Err(why) => {
                    let line = format!("{rel}: its bodies cannot follow {}'s placements: {why}", leaf(target));
                    self.say(&line);
                }
            }
        }
        if known.is_none() && !self.rom.write(&record, tiles_record(&held).as_bytes(), false) {
            host_sys::log::warn(&format!(
                "mods: cannot write {}: every compound of {map} is read again at the next start",
                record.display()
            ));
        }
        if !of_game.is_empty() {
            self.out.used.insert(record);
        }
        if tiles > 0 {
            let line = format!(
                "{map}: {bodies} baked bodies follow {} placements removed or moved, in {tiles} compound files ({} ms)",
                followed.len(),
                began.elapsed().as_millis()
            );
            self.say(&line);
        }
    }

    fn patch_member(&mut self, member: &str, group: &[&Read], parts: &Parts) {
        let carriers = self.carriers().get(member).cloned().unwrap_or_default();
        // (the packs a member file of this path goes into, though no game pack carries it)
        let mut packs: Vec<String> = carriers;
        for (pack, puts) in self.puts.values() {
            if puts.contains_key(member) && !packs.iter().any(|p| layers::key(p) == layers::key(pack)) {
                packs.push(pack.clone());
            }
        }
        if packs.is_empty() {
            // (a new file whose source is missing: that one's name is what to look at)
            let from = group.iter().find_map(|r| r.patch.from.as_deref());
            for r in group {
                let p = &parts.patches[r.file];
                self.count_of(p).patch_failed += 1;
                let who = format!("{}'s {}", self.by(p), p.name);
                let line = match from {
                    Some(from) => {
                        format!(
                            "{who}: {member} is not made: neither the game nor a mod has {from}, the file to make it \
                             from (\"from\"; one inside a pack is not used)"
                        )
                    }
                    None => format!("{who}: {member} is in no file, and no pack carries it"),
                };
                self.say(&line);
            }
            self.other_sources(member, group, parts, false);
            return;
        }
        // (the member file a mod put in wins over the patches of mods above it, as a whole copy of the pack does)
        let file_layer = parts.members.iter().filter(|m| m.member == member).map(|m| m.layer).max();
        let (mut said, mut taken) = (false, BTreeSet::new());
        for pack in packs {
            // (and the member of another pack a mod serves whole, put into this one)
            let put = self.put_one(&pack, member).and_then(|p| p.layer);
            let top = self.pack_changes(&pack, member).into_iter().chain(file_layer).chain(put).max();
            let kept = self.keep_above(member, group, top, parts, &mut taken);
            if kept.is_empty() {
                continue;
            }
            let Some(base) = self.member_now(&pack, member) else { continue };
            // (the conflicts and failures said once, at the first pack)
            let made = if said {
                apply_quiet(&base, &kept, parts)
            } else {
                said = true;
                let made = self.apply(member, member, &base, &kept, parts).map(|(made, _)| made);
                // (its conflicts are the pack's, the file the layers serve)
                if let Some(of) = self.out.conflicts.remove(&layers::key(member)) {
                    self.out.conflicts.entry(layers::key(&pack)).or_default().extend(of);
                }
                if made.is_some() {
                    self.count_patched(&kept, parts);
                }
                made
            };
            if let Some(made) = made {
                self.put(&pack, member, made.into(), true, None);
            }
        }
        // (a member's lists are not kept for the links: Step::lists)
    }

    /// Every pack with members to put into it written again and served in its place.
    fn write_packs(&mut self) {
        let puts = std::mem::take(&mut self.puts);
        for (_, (pack, members)) in puts {
            let Some(served) = self.served_pack(&pack) else { continue };
            let base = &served.0;
            let list: Vec<Put<'_>> = members
                .iter()
                .map(|(name, p)| Put { name: name.as_str(), data: &p.data, only_replace: p.only_replace })
                .collect();
            let out = match sarc::put(base, &list, PART_MAX) {
                Ok(out) => out,
                Err(e) => {
                    // (only Unreadable is the read's: TooLarge and HashClash are the archive written again)
                    let line = if e == sarc::SarcError::Unreadable {
                        format!("{pack} cannot be read as an archive ({e}): its members are not put in")
                    } else {
                        format!("{pack} cannot be written again ({e}): its members are not put in")
                    };
                    self.say(&line);
                    continue;
                }
            };
            for (q, s) in list.iter().zip(&out.status) {
                if *s == PutStatus::Not && !q.only_replace {
                    let line =
                        format!("{}/{} cannot be put in (its name, or the archive holds it twice)", pack, q.name);
                    self.say(&line);
                }
            }
            let Some(archive) = out.archive else { continue };
            // (2: whether a member is only replaced is in the key, since it decides whether one the base lacks is added)
            let mut key = mix_str(mix(SEED, b"longshot pack put 2"), &pack);
            key = mix(key, &mix(SEED, base).to_le_bytes());
            for q in &list {
                key = mix(mix_str(key, q.name), &mix(SEED, q.data).to_le_bytes());
                key = mix(key, &[u8::from(q.only_replace)]);
            }
            self.serve(&pack, key, &archive);
        }
    }

    /// Takes out of the patches the ops that use a new actor [`Step::new_packs`] did not add: its rows, the placements
    /// of it and those that give it, its pause-menu slots. A placement whose actor a patch changes to it keeps the actor
    /// it had, and what the patch sets in it after that, made for the new actor, goes too, up to the patch's next change
    /// of that placement's actor (a later declaration's), which applies as it is. The content stage's changes of one map
    /// file are one patch here, however many files they are in ([`changes_stem`]). And a mod's rows of a game's actor
    /// whose changes of it are not made. What names a placement taken out goes with it: the links to it, and the AI
    /// groups it plays a part in (a door's logic with a lock missing would keep the door shut for good).
    fn withhold(&self, reads: &mut [Read], parts: &Parts) {
        if self.unmade.is_empty() && self.refused.is_empty() {
            return;
        }
        // (the placements whose last change of actor was taken out, in the patch or the stage's changes `last`)
        let (mut left, mut last) = (BTreeSet::<u64>::new(), None);
        // (the placements not added, by their map's file)
        let mut gone = BTreeSet::<(String, u64)>::new();
        for r in reads.iter_mut() {
            let file = &parts.patches[r.file];
            // (the parts follow each other: the reads are in their targets', layers' and names' order)
            let this = changes_stem(&file.name).map(|stem| (file.layer, stem));
            if this.is_none() || this != last {
                left.clear();
            }
            last = this;
            let kind = r.patch.kind;
            let mut out = Vec::new();
            r.patch.ops.retain(|op| {
                let set = kind == PatchKind::Placements && op.op == OpKind::Set;
                let swap = set && op.parts.len() == 2 && op.parts[1] == "Gyaml";
                let rows = self.refused.get(&file.layer).filter(|_| kind == PatchKind::Rows);
                let used = actor_used(kind, op, &self.unmade).or_else(|| actor_used(kind, op, rows?));
                if let Some(name) = used {
                    out.push(name.to_owned());
                    if swap {
                        left.insert(op.hash);
                    } else if kind == PatchKind::Placements && op.op == OpKind::Add {
                        gone.insert((r.patch.target.clone(), op.hash));
                    }
                    return false;
                }
                if swap {
                    left.remove(&op.hash);
                }
                !(set && left.contains(&op.hash))
            });
            // (the made file's key: what was taken out, as the same text makes another file)
            for name in out {
                r.text.extend_from_slice(format!("\nwithheld {name}").as_bytes());
            }
        }
        for r in reads.iter_mut().filter(|r| !gone.is_empty() && r.patch.kind == PatchKind::Placements) {
            let target = r.patch.target.clone();
            for hash in r.patch.without_placements(|h| gone.contains(&(target.clone(), h))) {
                r.text.extend_from_slice(format!("\nwithheld with a placement 0x{hash:016x}").as_bytes());
            }
        }
    }

    /// A pack as the layers serve it once the members waiting for it ([`Step::write_packs`]) are put in.
    fn pack_now(&self, rel: &str) -> Option<Vec<u8>> {
        let (base, _) = self.served(rel)?;
        let Some((_, members)) = self.puts.get(&layers::key(rel)) else { return Some(base) };
        Some(sarc::put(&base, &put_list(members), PART_MAX).ok().and_then(|o| o.archive).unwrap_or(base))
    }

    /// The content stages' new packs, each made of the pack the layers serve for the actor it copies (with the patches
    /// and members that go into it), its model and animations checked against it, and its skin made before it is served.
    /// Before the patches that add the new actors' rows and placements: an actor that draws a mesh, or copies one that
    /// does, and whose pack or model is not made (its shape not in the model, an image that does not decode) gets none
    /// of them ([`Step::withhold`]), so no map places an actor the game has no pack or model of.
    fn new_packs(&mut self, parts: &Parts) {
        let wants: Vec<Option<(String, Vec<String>)>> = parts
            .packs
            .iter()
            .map(|np| {
                let spec = self.rom.host(&np.spec, false)?;
                let (name, from) = crate::pack::names(&spec)?;
                let mut uses = crate::pack::donors(&spec);
                uses.push(from);
                Some((name, uses))
            })
            .collect();
        // (the changes of the game's actors, each with its spec and whether it was made, for what two mods both change)
        let mut changed: Vec<Changed> = Vec::new();
        for i in copy_order(&wants) {
            let np = &parts.packs[i];
            let Some(spec) = self.rom.host(&np.spec, false) else {
                self.count(np.layer).packs_failed += 1;
                continue;
            };
            let Some((name, from)) = crate::pack::names(&spec) else {
                self.count(np.layer).packs_failed += 1;
                let line = format!("{}: {} is not a pack spec", (self.names)(np.layer), np.spec.display());
                self.say(&line);
                continue;
            };
            // (a model the skin makes, a static mesh's or a glTF's: the actor's pack names it, so without it the
            // actor, its rows and placements are withheld with it)
            let mesh = crate::pack::skin(&spec).is_ok_and(|sk| sk.mesh.is_some() || sk.gltf.is_some());
            if self.new_pack(np, &spec, &name, &from, mesh) {
                self.count(np.layer).packs += 1;
                if name == from {
                    let words = String::from_utf8_lossy(&spec);
                    if words.lines().any(|l| matches!(l.split(' ').nth(1), Some("ModelInfo" | "ModelInfoRef"))) {
                        let skin = crate::pack::skin(&spec).is_ok_and(|sk| sk.on_model());
                        self.models.insert((np.layer, name.clone()), skin);
                    }
                    changed.push(Changed { name, pack: i, spec, made: true });
                }
                continue;
            }
            self.count(np.layer).packs_failed += 1;
            if name == from {
                // (the game's own actor stays, with the other mods' changes; this one's rows of it go with its pack)
                let line = format!(
                    "{}: content: {name} stays as it was, without this mod's rows of it too",
                    (self.names)(np.layer)
                );
                self.say(&line);
                self.refused.entry(np.layer).or_default().insert(name.clone());
                changed.push(Changed { name, pack: i, spec, made: false });
                continue;
            }
            if mesh || self.unmade.contains(&from) {
                let line = format!(
                    "{}: content: {name}'s rows, placements and slots are left out with it",
                    (self.names)(np.layer)
                );
                self.say(&line);
                self.unmade.insert(name);
            }
        }
        // (an actor one mod changes is looked at no further)
        let mut of: BTreeMap<&str, Vec<&Changed>> = BTreeMap::new();
        for c in &changed {
            of.entry(&c.name).or_default().push(c);
        }
        for (name, changes) in of.iter().filter(|(_, changes)| changes.len() > 1) {
            let mut said = self.actor_clashes(parts, name, changes);
            for c in self.command_clashes(parts, name, changes) {
                // (a mod's own AS changed and its commands, both lost with one removal: one line)
                if !said.contains(&c) {
                    said.push(c);
                }
            }
            for (lose, win, words) in said.iter().filter(|(lose, win, _)| lose != win) {
                self.conflict(&format!("Pack/Actor/{name}.pack.zs"), *lose, *win, words);
            }
        }
    }

    /// What several mods' changes of the game's actor `name`, in the order they were made, lose to one another: a line
    /// for each two mods (the loser's layer, the winner's, the words), with the places and whose is used. One that was
    /// not made as another took away what it changes is said with that one.
    fn actor_clashes(&self, parts: &Parts, name: &str, changes: &[&Changed]) -> Vec<(usize, usize, String)> {
        use crate::pack::clash::{Changes, clashes};
        let read = |c: &Changed| {
            let dir = &parts.packs[c.pack].dir;
            Changes::of(&c.spec, &mut |rel| match rel.strip_prefix("has:") {
                Some(file) => self.named(file).then(Vec::new),
                None => rel_ok(rel).then(|| self.rom.host(&dir.join(rel), false)).flatten(),
            })
        };
        let all: Vec<Changes> = changes.iter().map(|c| read(c)).collect();
        let layer = |i: usize| parts.packs[changes[i].pack].layer;
        let made: Vec<usize> = (0..changes.len()).filter(|i| changes[*i].made).collect();
        let mut said: Vec<(usize, usize, String)> = Vec::new();
        for c in clashes(&made.iter().map(|i| &all[*i]).collect::<Vec<_>>()) {
            let (lose, win) = (layer(made[c.loser]), layer(made[c.winner]));
            let (a, b) = ((self.names)(lose), (self.names)(win));
            let is = if c.places.len() == 1 { "is" } else { "are" };
            let places = clash_places(&c.places);
            said.push((lose, win, format!("Both {a} and {b} change {name}'s {places}: {b}'s {is} used")));
        }
        for i in (0..changes.len()).filter(|i| !changes[*i].made) {
            let before: Vec<usize> = made.iter().copied().filter(|k| *k < i).collect();
            let no_texture = self.no_texture.contains(&(layer(i), name.to_owned()));
            let over: Vec<&Changes> = before.iter().map(|k| &all[*k]).collect();
            for (place, by, gone) in all[i].needs_gone(&over, no_texture) {
                let (lose, win) = (layer(i), layer(before[by]));
                let (a, b) = ((self.names)(win), (self.names)(lose));
                let does = if gone { "takes it away" } else { "gives it another" };
                let words = format!(
                    "Both {a} and {b} change {name}'s {place}: {a} {does}, so none of {b}'s changes of {name} are made"
                );
                said.push((lose, win, words));
            }
        }
        said
    }

    /// The commands of the game's actor `name` that several mods give different plays: for each mod whose play is not
    /// used a line with the mod whose is, the last that gave the command one; and a mod's commands lost with the
    /// actor's command file, which another mod takes away or gives another.
    fn command_clashes(&self, parts: &Parts, name: &str, changes: &[&Changed]) -> Vec<(usize, usize, String)> {
        // (each pack so far, and what it gave each command)
        let mut packs: Vec<(usize, Vec<(String, Play)>)> = Vec::new();
        // (the pack that took the file away, the last)
        let mut gone: Option<usize> = None;
        let mut said: Vec<(usize, usize, String)> = Vec::new();
        let layer = |i: usize| parts.packs[i].layer;
        for Changed { pack: i, spec, .. } in changes.iter().filter(|c| c.made) {
            // (by its name with or without `Ref`, as the mod wrote it)
            let is_as = |l: &String| matches!(l.split(' ').next(), Some("AS" | "ASRef"));
            let whole = |word: &str| spec_lines_of(spec, word).iter().any(is_as);
            let (removed, given) =
                (whole("remove "), ["add-file ", "add-from ", "component-from "].into_iter().any(whole));
            if removed || given {
                // (another command file or none: what the mods before it gave the commands is not used)
                for (lost, _) in packs.drain(..).filter(|(_, plays)| !plays.is_empty()) {
                    let (a, b) = ((self.names)(layer(lost)), (self.names)(layer(*i)));
                    said.push((layer(lost), layer(*i), format!("Both {a} and {b} change {name}'s AS: {b}'s is used")));
                }
                gone = removed.then_some(*i);
            }
            let np = &parts.packs[*i];
            let Some(file) = spec_lines_of(spec, "commands ASRef ").pop() else { continue };
            if let Some(by) = gone {
                let (a, b) = ((self.names)(layer(by)), (self.names)(np.layer));
                let words =
                    format!("Both {a} and {b} change {name}'s AS: {a} takes it away, so {b}'s commands are not used");
                said.push((np.layer, layer(by), words));
            }
            let text = rel_ok(&file).then(|| self.rom.host(&np.dir.join(&file), false)).flatten();
            let mut plays = text.and_then(|t| crate::asb::changes(&t)).unwrap_or_default();
            // (a command it could not change is the other mods' alone)
            let kept = |c: &str| self.kept_commands.contains(&(np.spec.clone(), c.to_owned()));
            plays.retain(|(command, _)| !kept("") && !kept(command));
            packs.push((*i, plays));
        }
        let used: BTreeMap<&str, (usize, &Play)> =
            packs.iter().flat_map(|(i, plays)| plays.iter().map(move |(c, p)| (c.as_str(), (*i, p)))).collect();
        for (i, plays) in &packs {
            let mut lost: BTreeMap<usize, Vec<String>> = BTreeMap::new();
            for (command, play) in plays {
                let (by, wins) = used[command.as_str()];
                if wins != play {
                    lost.entry(by).or_default().push(format!("commands/{command}"));
                }
            }
            for (by, places) in lost {
                let (a, b) = ((self.names)(layer(*i)), (self.names)(layer(by)));
                let is = if places.len() == 1 { "is" } else { "are" };
                let places = clash_places(&places);
                said.push((
                    layer(*i),
                    layer(by),
                    format!("Both {a} and {b} change {name}'s {places}: {b}'s {is} used"),
                ));
            }
        }
        said
    }

    /// One new pack, `name` of a copy of `from`, made and served: whether it is. What is wrong is said.
    fn new_pack(&mut self, np: &NewPack, spec: &[u8], name: &str, from: &str, mesh: bool) -> bool {
        let base_rel = format!("Pack/Actor/{from}.pack.zs");
        let Some(base) = self.pack_now(&base_rel) else {
            let line = format!("{}: {name} copies {from}, which the game has no pack of", (self.names)(np.layer));
            self.say(&line);
            return false;
        };
        // (the pack and the actor's row name these files only while they are there, which neither one's copies say)
        for file in spec_lines_of(spec, "made ") {
            let copies = self.b.find(&layers::key(&file)).map(|e| e.copies().iter().map(|c| c.host.clone()));
            for host in copies.map(Iterator::collect::<Vec<_>>).unwrap_or_default() {
                self.b.made_from(&host);
            }
        }
        let rel = format!("Pack/Actor/{name}.pack.zs");
        let commands = self.commands(np, spec, name, from, &base);
        let made = {
            let step = &*self;
            let mut read = |rel: &str| -> Option<Vec<u8>> {
                if let Some(file) = rel.strip_prefix("romfs:") {
                    return rel_ok(file).then(|| step.served(file)).flatten().map(|(data, _)| data);
                }
                if let Some(file) = rel.strip_prefix("has:") {
                    return step.named(file).then(Vec::new);
                }
                if rel.starts_with("commands:") {
                    return commands.as_ref().map(|c| c.path.clone().into_bytes());
                }
                if let Some(actor) = rel.strip_prefix("pack:") {
                    return step.pack_now(&format!("Pack/Actor/{actor}.pack.zs"));
                }
                if rel == "schema:ainb" {
                    return step.rom.host(&step.cache_dir.join(crate::ainb::add::SCHEMA_FILE), false);
                }
                // (a prop's physics patch, its boxes fitted to its staged mesh: crate::plan::prop)
                if let Some((material, mesh)) = rel.strip_prefix("box:").and_then(|r| r.split_once(':')) {
                    let mesh = rel_ok(mesh).then(|| step.rom.host(&np.dir.join(mesh), false)).flatten()?;
                    return crate::plan::prop::box_patch(material, &mesh);
                }
                if rel.starts_with("schema:") || !rel_ok(rel) {
                    return None;
                }
                step.rom.host(&np.dir.join(rel), false)
            };
            crate::pack::make(&base, spec, &mut read)
        };
        let pack = match made {
            Ok(pack) => pack,
            Err(e) => {
                let line = format!("{}: the pack of {name} cannot be made: {e}", (self.names)(np.layer));
                self.say(&line);
                return false;
            }
        };
        // (the pack's key: its bytes, and the model and animations it is checked against, by what serves them)
        let mut key = mix(mix_str(mix(SEED, b"longshot content pack 1"), &rel), &pack);
        let model = model_of(spec);
        if let Some((model_rel, game)) = &model {
            key = mix(key, &self.identity(model_rel).to_le_bytes());
            // (a game model's pack checked as only the game's own bytes skip the texture check: one made before,
            // when a mod's file at that path skipped it too, is not taken)
            if *game {
                key = mix_str(key, "game model 2");
            }
        }
        for a in spec_lines_of(spec, "anim ") {
            key = mix(key, &self.identity(&a).to_le_bytes());
        }
        // (left out of the pack, but the check's note names it as the mod does)
        for a in spec_lines_of(spec, "made ").iter().filter(|a| !self.named(a)) {
            key = mix_str(key, a);
        }
        let path = self.made_path(&rel, key);
        let record = record_path(&path);
        let existed = self.rom.exists(&path);
        let note = if existed {
            // (checked when it was made: its note said again)
            self.rom.host(&record, false).and_then(|t| check_note(&t)).unwrap_or_default()
        } else {
            match self.pack_checks(spec, name, from, &base, &pack, model.as_ref()) {
                Ok(note) => note,
                Err(why) => {
                    let line =
                        format!("{}: content: {name} (a copy of {from}) is not added: {why}", (self.names)(np.layer));
                    self.say(&line);
                    return false;
                }
            }
        };
        if !note.is_empty() {
            let line = format!("{}: content: {name}: {note}", (self.names)(np.layer));
            self.say(&line);
        }
        // (a game model's texture that is no Tex/ file: looked for at every start, made pack or not, as the
        // layers that serve textures may change while the pack's key does not)
        if let Some((model_rel, true)) = &model
            && let Some(t) = self.game_model_missing_texture(model_rel)
        {
            host_sys::log::warn(&format!(
                "mods: {}: content: {name}: its game model {model_rel}'s materials name the texture {t}, which is \
                 no Tex/ file of the game's: the actor is added, as the game finds some of its own models' \
                 textures otherwise; if it is drawn without that texture, the model is not one to give it",
                (self.names)(np.layer)
            ));
        }
        // (the skin before the pack: a mesh actor's pack names the model its skin makes; one of the game's own actors
        // keeps the model it has)
        if !self.skin(np, spec, name, from, &base) && (mesh || name == from) {
            let not = if name == from { "changed" } else { "added" };
            let line = format!("{}: content: {name} is not {not}: its model is not made", (self.names)(np.layer));
            self.say(&line);
            return false;
        }
        if !self.serve(&rel, key, &pack) {
            return false;
        }
        // (only now: another mod's pack below may name a file at the same path, and is what is used without this one)
        for (rel, made) in commands.iter().flat_map(|c| &c.files) {
            self.serve_made(rel, made);
        }
        if existed || self.rom.write(&record, format!("{CHECK_RECORD}\nnote {note}\n").as_bytes(), false) {
            self.out.used.insert(record);
        }
        true
    }

    /// What serves a RomFS path, as a number: a made file by its path (named by its content), a layer's file by its
    /// path, size and last write (its bytes when the last write is not known), the game's by its size and the game's
    /// build; 0 when none does. What a made file's key takes of a file it reads, without reading it.
    fn identity(&self, rel: &str) -> u64 {
        let h = mix_str(SEED, &layers::key(rel));
        if let Some(e) = self.b.find(&layers::key(rel)).filter(|e| !e.is_dir()) {
            if let Some(m) = e.made() {
                return mix_str(mix_str(h, "made"), &m.to_string_lossy());
            }
            if let Some(t) = e.top() {
                let h = mix_str(mix_str(h, "layer"), &t.host.to_string_lossy());
                if t.mtime == 0 {
                    return self.rom.host(&t.host, false).map_or(h, |d| mix(h, &d));
                }
                return mix(mix(h, &t.size.to_le_bytes()), &t.mtime.to_le_bytes());
            }
        }
        self.rom.game_size(rel).map_or(0, |n| mix_str(mix(mix_str(h, "game"), &n.to_le_bytes()), &self.build))
    }

    /// The first texture a game model's materials name that is no `Tex/` file the layers or the game serve, nor one the
    /// engine makes ([`crate::assets::ENGINE_TEXTURES`]) (cut to one log line's worth, control characters made `?`):
    /// `None` when it has none, when it is not a file, or when a mod serves the model in the game's place (that one is
    /// checked as a mod's model is).
    fn game_model_missing_texture(&self, rel: &str) -> Option<String> {
        if !self.is_file(rel) {
            return None;
        }
        let (model, None) = self.served(rel)? else { return None };
        crate::assets::bfres::first_texture_without(&model, |t| {
            crate::assets::ENGINE_TEXTURES.contains(&t) || self.is_file(&format!("Tex/{t}.bntx.zs"))
        })
        .map(|t| clash_name(t.as_bytes()))
    }

    /// The checks of a new pack's model of the mod's (or a game model of `content.modelOf`'s) and its animations
    /// (the C's `content_model_check`, `content_skeleton_check` and `content_anim_check`): `Ok` with what to say of
    /// them ("" nothing), or why the actor is not added.
    fn pack_checks(
        &self,
        spec: &[u8],
        name: &str,
        from: &str,
        base: &[u8],
        pack: &[u8],
        model: Option<&(String, bool)>,
    ) -> Result<String, String> {
        let mut notes: Vec<String> = Vec::new();
        if let Some((rel, game)) = model {
            let served = if self.is_file(rel) { self.served(rel) } else { None };
            // (the game's own bytes: a mod's file served at a game model's path is checked as a mod's model)
            let games_own = *game && matches!(served, Some((_, None)));
            match served.map(|(d, _)| d) {
                None if *game => {
                    // (a game model kept in another form, .bfres.mc: the game's, not read here)
                    let mc = format!("{}.mc", rel.strip_suffix(".zs").unwrap_or(rel));
                    if !self.is_file(&mc) {
                        return Err(format!("its model {rel} is not a file of the game's"));
                    }
                    notes.push(format!("its model {rel} is not checked (the game keeps it as .bfres.mc)"));
                }
                None if self.is_file(rel) => return Err(format!("its model {rel} cannot be decompressed")),
                None => return Err(format!("its model {rel} is not a file of the mod's")),
                Some(m) => {
                    let fmdb = leaf(rel).split_once('.').map(|(_, f)| f.strip_suffix(".bfres.zs").unwrap_or(f));
                    // (the game's own model's textures do not refuse it: the game draws it, and its materials may
                    // name textures that are no Tex/ file, as Dark Link's do; the caller warns of the first such one)
                    let mut has = |t: &str| self.is_file(&format!("Tex/{t}.bntx.zs"));
                    let has: Option<&mut dyn FnMut(&str) -> bool> = if games_own { None } else { Some(&mut has) };
                    let missing = crate::assets::model_check(&m, fmdb, has, Some(pack))
                        .map_err(|e| format!("its model {rel}: {e}"))?;
                    if !missing.is_empty() {
                        notes.push(format!(
                            "its model lacks bones its components name (they find none): {}",
                            crate::assets::join_listed(&missing, 400)
                        ));
                    }
                    // (the skeleton: the bones the actor uses on its own model, the copied or changed actor's)
                    match self.model_rel_of(base, from).and_then(|own| self.served(&own)).map(|(d, _)| d) {
                        None => notes.push(format!("its bones are not checked: {from}'s own model is not known")),
                        Some(own) => {
                            let files = self.anim_files(pack, name);
                            let anims: Vec<crate::assets::Anim<'_>> =
                                files.iter().map(|(n, d)| crate::assets::Anim { name: n, data: d }).collect();
                            let bones = crate::pack::tree_bones(pack);
                            let mut seen = BTreeSet::new();
                            let trees: Vec<&str> =
                                bones.iter().map(String::as_str).filter(|b| seen.insert(*b)).take(256).collect();
                            crate::assets::skeleton_check(&m, Some(&own), Some(pack), &anims, &trees)
                                .map_err(|e| format!("its model is not {from}'s skeleton: {e}"))?;
                        }
                    }
                }
            }
        }
        // (its animation files, against the model its new pack names: said, never refused)
        let anim_lines = spec_lines_of(spec, "anim ");
        if !anim_lines.is_empty() {
            let model = self.model_rel_of(pack, name).and_then(|r| self.served(&r)).map(|(d, _)| d);
            let made = spec_lines_of(spec, "made ");
            for rel in anim_lines {
                let other = self.spelling(&rel).filter(|spelled| *spelled != rel && self.is_there(&rel));
                let said = match self.served(&rel) {
                    _ if made.contains(&rel) && other.is_some() => format!(
                        "{rel} is not there, and the actor does without it: the file is {}, and \"made\" is a name with \
                         the same capital and small letters",
                        other.unwrap_or_default()
                    ),
                    _ if made.contains(&rel) && !self.named(&rel) => format!(
                        "{rel} is not there, and the actor does without it: no animationFile, patch, alias or file of \
                         the mod's made it (a line above says why, when one was refused)"
                    ),
                    None => format!("{rel} is not there"),
                    Some((b, _)) => match crate::assets::anim_check(&b, model.as_deref()) {
                        Err(e @ crate::assets::AssetsError::AnimTooMany) => format!("{rel} is not checked: {e}"),
                        Err(e) => format!("{rel} is no animation file the game reads: {e}"),
                        // (one of the game's: what it holds is the game's own, and only its bones are said)
                        Ok(a) => format!(
                            "{rel}: {} animations{}{}{}",
                            a.count,
                            if self.rom.game_size(&rel).is_some() {
                                String::new()
                            } else {
                                format!(" ({})", crate::assets::join_listed(&a.names, 300))
                            },
                            if a.missing.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    "; it moves bones the model lacks: {}",
                                    crate::assets::join_listed(&a.missing, 300)
                                )
                            },
                            if model.is_some() { "" } else { "; the model's bones not known" }
                        ),
                    },
                };
                notes.push(said);
            }
        }
        Ok(notes.join("; "))
    }

    /// The command file made for an actor whose spec changes some of its commands ([`crate::asb`]), to serve once its
    /// pack is: `None` for one that keeps the file it has. What keeps what it played is said.
    fn commands(&mut self, np: &NewPack, spec: &[u8], name: &str, from: &str, base: &[u8]) -> Option<CommandFile> {
        let file = spec_lines_of(spec, "commands ASRef ").pop()?;
        let (made, notes) = self.commands_made(np, spec, &file, name, from, base).unwrap_or_else(|why| {
            let says = format!("its commands play what they did: {why}");
            (None, vec![Note { command: String::new(), kept: true, says }])
        });
        for note in notes.iter().take(COMMAND_NOTES) {
            let line = format!("{}: content: {name}: {}", (self.names)(np.layer), note.says);
            self.say(&line);
        }
        if let Some(more) = notes.len().checked_sub(COMMAND_NOTES).filter(|more| *more > 0) {
            let line = format!("{}: content: {name}: and {more} commands more like these", (self.names)(np.layer));
            self.say(&line);
        }
        self.kept_commands.extend(notes.into_iter().filter(|n| n.kept).map(|n| (np.spec.clone(), n.command)));
        made
    }

    /// [`Step::commands`]: the file, and what to say. Later starts read neither the game's file nor an animation file:
    /// what is made is kept by what it is made of, with what there is to say.
    fn commands_made(
        &mut self,
        np: &NewPack,
        spec: &[u8],
        file: &str,
        name: &str,
        from: &str,
        base: &[u8],
    ) -> Result<(Option<CommandFile>, Vec<Note>), String> {
        let text = rel_ok(file).then(|| self.rom.host(&np.dir.join(file), false)).flatten();
        let text = text.ok_or("the list of them cannot be read")?;
        let changes = crate::asb::changes(&text).ok_or("the list of them is not one")?;
        let was = crate::pack::reference(base, from, "ASRef").ok_or_else(|| format!("{from} has none"))?;
        let stem = was
            .strip_prefix("AS/")
            .and_then(|w| w.strip_suffix(".root.asb"))
            .ok_or_else(|| format!("{from}'s command file is {was}, of a kind Longshot does not know"))?;
        // (a file of its own: the game's may be other actors' too)
        let own = if name == from { format!("{name}_Ls") } else { name.to_owned() };
        let path = format!("AS/{own}.root.asb");
        let (asb, to) = (format!("{was}.zs"), format!("{path}.zs"));
        let events = |of: &str| format!("AnimationEvent/AsNode/{of}.root.baev.zs");
        let mut anims: Vec<String> =
            Self::anim_projects(base, from).iter().map(|n| crate::plan::animation_path(n)).collect();
        // (its new ones, but for those its list leaves out: a made file that is not there)
        let made = spec_lines_of(spec, "made ");
        anims.extend(spec_lines_of(spec, "anim ").into_iter().filter(|a| !made.contains(a) || self.named(a)));
        let mut seen = BTreeSet::new();
        anims.retain(|a| seen.insert(a.clone()));
        let mut key = mix(mix_str(SEED, COMMANDS_RECORD), &text);
        for rel in [asb.as_str(), &events(stem)].into_iter().chain(anims.iter().map(String::as_str)) {
            key = mix(mix_str(key, rel), &self.identity(rel).to_le_bytes());
        }
        let mut made = self.made_path(&to, key);
        let mut record = record_path(&made);
        let kept = self.rom.host(&record, false).and_then(|t| commands_record(&t));
        let (game, notes) = match kept.filter(|(game, _)| game.is_none() || self.rom.exists(&made)) {
            Some(kept) => kept,
            None => {
                let (b, _) = self.served(&asb).ok_or_else(|| format!("{asb} is not there"))?;
                // (made here before, for another mod or the actor it copies: what of it is the game's)
                let before = self.b.find(&layers::key(&asb)).and_then(|e| e.made()).map(record_path);
                let before = match before.filter(|r| self.rom.exists(r)) {
                    Some(r) => commands_record(&self.rom.host(&r, false).ok_or("what is kept of it cannot be read")?),
                    None => None,
                };
                let asked: BTreeSet<&str> = changes
                    .iter()
                    .filter_map(|(_, play)| match play {
                        Play::Clip(clip) => Some(clip.as_str()),
                        Play::As(_) => None,
                    })
                    .collect();
                let mut has: BTreeSet<String> = BTreeSet::new();
                let mut unread: Vec<&str> = Vec::new();
                for rel in &anims {
                    if asked.iter().all(|clip| has.contains(*clip)) {
                        break;
                    }
                    match self.served(rel) {
                        Some((b, _)) => has.extend(crate::assets::anim_names(&b)),
                        None if self.is_there(rel) => unread.push(rel),
                        None => {}
                    }
                }
                if asked.iter().all(|clip| has.contains(*clip)) {
                    unread.clear();
                }
                let mut new =
                    crate::asb::change(&b, &changes, &has, before.as_ref().and_then(|(game, _)| game.as_ref()))
                        .map_err(str::to_owned)?;
                for note in &mut new.notes {
                    // (a name of a file's may hold anything, and each note is a line of the record and the log)
                    note.says = note.says.replace(char::is_control, "?");
                }
                if !unread.is_empty() {
                    // (what is made without them is this start's alone: the next one looks for what is made of them all)
                    made = self.made_path(&to, unread.iter().fold(key, |key, rel| mix_str(key, rel)));
                    record = record_path(&made);
                    let files =
                        crate::assets::clips::listed(&unread.iter().map(|r| (*r).to_owned()).collect::<Vec<_>>());
                    let says = format!("{files} cannot be read now: the next start looks for the clips again");
                    new.notes.insert(0, Note { command: String::new(), kept: false, says });
                }
                let game = new.file.is_some().then_some(new.game);
                // (the record first: no file is there without what the next one needs of the game's)
                let recorded = put(self.rom, &record, commands_text(game.as_ref(), &new.notes).as_bytes(), false);
                if let Some(data) = &new.file
                    && !(recorded && put(self.rom, &made, data, true))
                {
                    return Err("the file cannot be written".into());
                }
                self.out.written += usize::from(new.file.is_some());
                (game, new.notes)
            }
        };
        self.out.used.insert(record);
        if game.is_none() {
            return Ok((None, notes));
        }
        let mut files = vec![(to, made)];
        // (what its nodes set off, by each node's number, which the copy keeps)
        let (from_events, to_events) = (events(stem), events(&own));
        if from_events != to_events && self.is_there(&from_events) {
            let key = mix(mix_str(SEED, &to_events), &self.identity(&from_events).to_le_bytes());
            let copy = self.made_path(&to_events, key);
            if !self.rom.exists(&copy) {
                let (data, _) = self.served(&from_events).ok_or_else(|| format!("{from_events} cannot be read"))?;
                self.store(&to_events, key, &data).ok_or_else(|| format!("{to_events} cannot be written"))?;
            }
            files.push((to_events, copy));
        }
        // (kept with its record, whether the pack is made or not)
        self.out.used.extend(files.iter().map(|(_, made)| made.clone()));
        Ok((Some(CommandFile { path, files }), notes))
    }

    /// The model a pack's actor names (its ModelInfo's ModelProjectName and FmdbName) as its RomFS path.
    fn model_rel_of(&self, pack: &[u8], actor: &str) -> Option<String> {
        let (doc, _) = crate::pack::component(pack, actor, "ModelInfo").ok()?;
        let root = doc.root.as_ref()?;
        let project = root.get("ModelProjectName")?.text()?;
        let fmdb = root.get("FmdbName")?.text()?;
        Some(format!("Model/{project}.{fmdb}.bfres.zs"))
    }

    /// The animation files the actor's Animation component names (its AnimationResources' projects), in its order.
    fn anim_projects(pack: &[u8], actor: &str) -> Vec<String> {
        let Ok((doc, _)) = crate::pack::component(pack, actor, "Animation") else { return Vec::new() };
        let list = doc.root.as_ref().and_then(|r| r.get("AnimationResources")).and_then(|l| l.as_array());
        let name = |e: &crate::byml::Node| e.get("ModelProjectName").and_then(|n| n.text()).map(str::to_owned);
        list.into_iter().flatten().filter_map(name).collect()
    }

    /// Those animation files ([`Step::anim_projects`]) as the layers serve them, decompressed, [`crate::assets::ANIMS`]
    /// at most.
    fn anim_files(&self, pack: &[u8], actor: &str) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for n in Self::anim_projects(pack, actor) {
            if out.len() >= crate::assets::ANIMS {
                break;
            }
            let n = cut_str(&n, 63);
            if let Some((d, _)) = self.served(&format!("Model/{n}.anim.bfres.zs")) {
                out.push((n.to_owned(), d));
            }
        }
        out
    }

    /// A new actor's skin, once its pack is served (the C's `content_skin`): the copied actor's model made again
    /// with the skin's textures and served under the skin's project, with each texture its image made a BNTX
    /// (`crate::assets::skin`). Said when it cannot be made: the actor then shows the copied model's textures. False
    /// when it is not made; it is made before the pack is served, so an actor with a mesh whose model cannot be made is
    /// not added (its pack would name a model that is not there).
    fn skin(&mut self, np: &NewPack, spec: &[u8], name: &str, from: &str, base: &[u8]) -> bool {
        let who = (self.names)(np.layer);
        let mut sk = match crate::pack::skin(spec) {
            Ok(sk) if sk.textures.is_empty() && sk.mesh.is_none() && sk.gltf.is_none() && sk.game.is_empty() => {
                return true;
            }
            Ok(sk) => sk,
            Err(_) => {
                let line = format!("{who}: content: {name}'s skin is not a pack spec's");
                self.say(&line);
                return false;
            }
        };
        let Some(model_rel) = sk.donor.clone().or_else(|| self.model_rel_of(base, from)) else {
            let line = format!(
                "{who}: content: {name}'s skin: {from} has no model to skin (no ModelProjectName and FmdbName)"
            );
            self.say(&line);
            return false;
        };
        let fmdb =
            leaf(&model_rel).split_once('.').map_or("", |(_, f)| f.strip_suffix(".bfres.zs").unwrap_or(f)).to_owned();
        if !self.is_file(&model_rel) {
            let line = format!("{who}: content: {name}'s skin: the model {model_rel} is not a file of the game's");
            self.say(&line);
            return false;
        }
        // (the key: the spec (a glTF model's: its skin lines), the model as served, each image's bytes and each game
        // texture as served; the seed's number goes up when the same inputs make a different model: 3, a rigid
        // multi-LOD shape's mesh keeps its near LODs; 4, a skin on the game's own model keeps its textures' channels
        // again)
        let mut key = mix_str(mix(SEED, b"longshot content skin 4"), &fmdb);
        if sk.gltf.is_some() {
            // (a glTF model's is the model's own, not its actor's: only the spec's skin lines, so every actor of the
            // model has the one key, and it is made once)
            for line in spec.split(|b| *b == b'\n').filter(|l| l.starts_with(b"skin")) {
                key = mix(mix(key, line), b"\n");
            }
        } else {
            key = mix(key, spec);
        }
        // (a game texture the player's game lacks: the model keeps its own there, said)
        let (game, lacking): (Vec<_>, Vec<_>) =
            std::mem::take(&mut sk.game).into_iter().partition(|(_, t)| self.is_file(&format!("Tex/{t}.bntx.zs")));
        sk.game = game;
        // (named as the file is: the game finds it by no other spelling)
        for (_, t) in &mut sk.game {
            let spelled = self.spelling(&format!("Tex/{t}.bntx.zs"));
            let name = spelled.as_deref().and_then(|s| s.get("Tex/".len()..)?.strip_suffix(".bntx.zs"));
            *t = name.unwrap_or(t).to_owned();
        }
        for (own, t) in lacking {
            let line = format!("{who}: content: {name}'s skin: the game has no texture {t}: {own} kept");
            self.say(&line);
        }
        if sk.textures.is_empty() && sk.mesh.is_none() && sk.gltf.is_none() && sk.game.is_empty() {
            // (nothing left to make: the actor shows the copied model as it is)
            return true;
        }
        // (each texture by the name another mod's skin of the actor gave it)
        let model_made = format!("Model/{}.{fmdb}.bfres.zs", sk.project);
        let mut now = self.skinned.get(&model_rel).cloned().unwrap_or_default();
        let mut given = Vec::new();
        for (i, t) in sk.textures.iter_mut().enumerate() {
            given.push((t.texture.clone(), format!("{}_{i}", sk.project)));
            if let Some(name) = now.get(&t.texture) {
                t.texture.clone_from(name);
            }
        }
        for (own, game) in &mut sk.game {
            given.push((own.clone(), game.clone()));
            if let Some(name) = now.get(own) {
                own.clone_from(name);
            }
        }
        now.extend(given);
        // (the game textures taken, each as served: one a mod gives or takes away since makes the model again)
        for (own, t) in &sk.game {
            key = mix(mix_str(mix_str(key, own), t), &self.identity(&format!("Tex/{t}.bntx.zs")).to_le_bytes());
        }
        key = mix(key, &self.identity(&model_rel).to_le_bytes());
        let mesh = if let Some((shape, file)) = &sk.mesh {
            let Some(bytes) = self.rom.host(&np.dir.join(file), false) else {
                self.say(&format!("{who}: content: {name}'s mesh {file} cannot be read"));
                return false;
            };
            key = mix(mix(key, &bytes), &crate::assets::bfres::MODEL_VERSION.to_le_bytes());
            Some((shape.as_str(), bytes))
        } else {
            None
        };
        if let Some(m) = &sk.gltf {
            // (a glTF's bytes: a changed glTF is made again)
            let mesh = if rel_ok(m) { self.rom.host(&np.dir.join(m), false) } else { None };
            key = mix(mix_str(key, "mesh"), &mesh.unwrap_or_default());
            key = mix(key, &crate::assets::bfres::MODEL_VERSION.to_le_bytes());
        }
        for t in &sk.textures {
            let image = if rel_ok(&t.file) { self.rom.host(&np.dir.join(&t.file), false) } else { None };
            key = image.map_or(mix(key, &[0]), |d| mix(mix(key, &[1]), &d));
            key = mix(key, &self.identity(&format!("Tex/{}.bntx.zs", t.texture)).to_le_bytes());
        }
        let mut rels: Vec<String> = (0..sk.textures.len()).map(|i| format!("Tex/{}_{i}.bntx.zs", sk.project)).collect();
        rels.push(model_made.clone());
        if rels.iter().all(|r| self.rom.exists(&self.made_path(r, key))) {
            for r in &rels {
                let path = self.made_path(r, key);
                self.serve_made(r, &path);
            }
            self.skinned.insert(model_made, now);
            return true;
        }
        let t0 = host_sys::time::now_ns();
        let Some((model, _)) = self.served(&model_rel) else {
            let line = format!("{who}: content: {name}'s skin is not made: {model_rel} cannot be decompressed");
            self.say(&line);
            return false;
        };
        let made = {
            let step = &*self;
            let read = |rel: &str| -> Option<Vec<u8>> {
                if rel.starts_with("Tex/") {
                    return step.served(&format!("{rel}.zs")).map(|(d, _)| d);
                }
                if !rel_ok(rel) {
                    return None;
                }
                step.rom.host(&np.dir.join(rel), false)
            };
            crate::assets::skin_mesh(
                &model,
                &sk.project,
                &fmdb,
                &sk.textures,
                &crate::assets::Reshape {
                    mesh: mesh.as_ref().map(|(s, b)| (*s, b.as_slice())),
                    gltf: sk.gltf.as_deref(),
                    wears: sk.wears.as_deref(),
                    game: &sk.game,
                    color: sk.color,
                },
                read,
            )
        };
        let made = match made {
            Ok(m) => m,
            Err(e) => {
                use crate::assets::{AssetsError::CopiedModelRename, bfres::BfresError::NoSuchTexture};
                // (not of a model of its own, which no other mod gave)
                if sk.donor.is_none() && matches!(e, CopiedModelRename { why: NoSuchTexture { .. }, .. }) {
                    self.no_texture.insert((np.layer, name.to_owned()));
                }
                let line = format!("{who}: content: {name}'s skin is not made: {e}");
                self.say(&line);
                return false;
            }
        };
        // (all written, then all served: a skin half made is not served)
        let mut paths = Vec::with_capacity(made.len());
        for m in &made {
            let rel = format!("{}.zs", m.path);
            let path = self.made_path(&rel, key);
            if !self.rom.exists(&path) {
                if !put(self.rom, &path, &m.data, true) {
                    host_sys::log::warn(&format!("mods: cannot write {}: {name}'s skin is not served", path.display()));
                    return false;
                }
                self.out.written += 1;
            }
            paths.push((rel, path));
        }
        for (rel, path) in &paths {
            self.serve_made(rel, path);
        }
        self.skinned.insert(model_made, now);
        let line = format!(
            "{who}: content: {name}'s skin made: {} textures{} and the model {}.{fmdb}, {} ms",
            sk.textures.len(),
            if sk.mesh.is_some() || sk.gltf.is_some() { ", its mesh" } else { "" },
            sk.project,
            (host_sys::time::now_ns() - t0) / 1_000_000
        );
        self.say(&line);
        true
    }
}

/// The compounds' folder and the map of a map's placement file (`Banc/<folder>/<map>_Static.bcett.byml.zs` or
/// `_Dynamic`, its letters in any case, as a patch's target is found): `Phive/StaticCompoundBody/<folder>` and `<map>`.
fn compounds_of(target: &str) -> Option<(String, String)> {
    const BANC: &str = "Banc/";
    let is = |s: Option<&str>, what: &str| s.is_some_and(|s| s.eq_ignore_ascii_case(what));
    let without = |s: &str, end: &str| {
        let at = s.len().checked_sub(end.len())?;
        is(s.get(at..), end).then(|| s[..at].to_owned())
    };
    if !is(target.get(..BANC.len()), BANC) {
        return None;
    }
    let (folder, file) = target[BANC.len()..].rsplit_once('/')?;
    let stem = without(file, ".bcett.byml.zs").or_else(|| without(file, ".bcett.byml"))?;
    let map = without(&stem, "_Static").or_else(|| without(&stem, "_Dynamic"))?;
    Some((format!("{COMPOUNDS}/{folder}"), map))
}

/// The first line of a record of which of a map's compounds hold the actors removed or moved
/// ([`Step::follow_compounds`]).
const TILES_RECORD: &str = "longshot compound tiles 1";

/// That record: its first line, the hash of its lines, then `held`, a compound's path a line.
fn tiles_record(held: &str) -> String {
    format!("{TILES_RECORD}\n{:016x}\n{held}", mix_str(SEED, held))
}

/// The compounds a record names; `None` when it is not one whole, so that they are all read again.
fn tiles_kept(text: &[u8]) -> Option<BTreeSet<String>> {
    let text = std::str::from_utf8(text).ok()?;
    let (_, held) = text.strip_prefix(TILES_RECORD)?.strip_prefix('\n')?.split_once('\n')?;
    (tiles_record(held) == text).then(|| held.lines().map(str::to_owned).collect())
}

/// The folder of the maps' compounds.
const COMPOUNDS: &str = "Phive/StaticCompoundBody";

/// Whether a file of the compounds' folder is one of `map`'s: `<map>.<...>.bphsc.zs`, or a tile `<map>_X<i>_Z<j>.<...>`.
/// Its letters in any case, as a mod may name its own.
fn compound_of_map(name: &str, map: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let Some(rest) = name.strip_prefix(&map.to_ascii_lowercase()) else { return false };
    let tile = rest.strip_prefix("_x").and_then(|r| r.split_once("_z")).is_some_and(|(x, z)| {
        !x.is_empty()
            && x.bytes().all(|c| c.is_ascii_digit())
            && z.split('.').next().is_some_and(|z| !z.is_empty() && z.bytes().all(|c| c.is_ascii_digit()))
    });
    (rest.starts_with('.') || tile) && name.contains(".bphsc")
}

/// Whether several layers ship a whole copy of a file that may be an archive (its path ends in `.zs`), none made yet.
fn several_copies(e: &layers::Entry) -> bool {
    !e.is_dir() && e.made().is_none() && e.copies().len() > 1 && is_zs(e.rel())
}

/// Whether a path (`key`) is a pack a layer serves, one of those [`walk_packs`] finds.
fn whole_pack(key: &str, e: &layers::Entry) -> bool {
    !e.is_dir() && e.top().is_some() && key.starts_with("pack/") && key.ends_with(".pack.zs")
}

/// The game's event flows and its tables of the events ([`crate::evrows`]).
const FLOWS: &str = "Event/EventFlow";
const FLOW_END: &str = ".bfevfl.zs";
const EVENT_INFO: &str = "GameAnalyzedEventInfo.Product.";
const EVENT_SETTING: &str = "EventSetting.Product.";
/// The most rows of [`Step::event_rows`] and flows of one that its log line names.
const ROW_NAMES: usize = 4;

/// The flow a path (`key`) is a file of, in lower case: `<name>.bfevfl.zs`, or `<name>.<version>.bfevfl.zs`.
fn flow_of(key: &str) -> Option<&str> {
    let name = key.strip_prefix("event/eventflow/")?.strip_suffix(FLOW_END)?;
    (!name.contains('/')).then(|| name.split('.').next().unwrap_or(name))
}

/// Whether a path (`key`) is an event flow, or a table of the events, a layer serves: what [`Step::event_rows`] looks at.
fn whole_event_file(key: &str, e: &layers::Entry) -> bool {
    let table = || {
        let name = key.strip_prefix("rsdb/").unwrap_or("");
        [EVENT_INFO, EVENT_SETTING].iter().any(|t| name.starts_with(&t.to_ascii_lowercase()))
    };
    !e.is_dir() && e.top().is_some() && (flow_of(key).is_some() || table())
}

/// The patches applied with nothing said (a pack after the first that carries a member).
fn apply_quiet(base: &[u8], reads: &[&Read], parts: &Parts) -> Option<Vec<u8>> {
    let uses: Vec<PatchUse<'_>> = reads
        .iter()
        .map(|r| PatchUse { patch: &r.patch, layer: i32::try_from(parts.patches[r.file].layer).unwrap_or(i32::MAX) })
        .collect();
    apply_patches(base, &uses)
}

/// Typed patches applied to a BYML file as the merge applies them, in their order, with nothing said: the bytes made,
/// `None` when `base` is no BYML file or no op applied. What the content stage's ordered view of a file is made with
/// (`api::loader::view`), so a module's sync read sees what the merge would serve for the same layers.
#[must_use]
pub fn apply_patches(base: &[u8], uses: &[PatchUse<'_>]) -> Option<Vec<u8>> {
    let mut doc = Document::read(base).ok()?;
    let out = crate::patch::apply(&mut doc, uses);
    if out.applied == 0 {
        return None;
    }
    doc.write().ok()
}

// (a path inside a stage's folder: the pack builder's, which builds without the runtime too)
pub(crate) use crate::pack::rel_ok;

/// The first line of the record beside a new pack: what its checks said when it was made.
const CHECK_RECORD: &str = "longshot content pack check 1";

/// A made command file's record's first line; the second says whether a file was made and how many of its nodes are the
/// game's, then a line for each command changed says where it starts in the game's file, the others what to say. With the
/// changes and what they are made to, the file's key: raised when [`crate::asb`] makes another file of the same.
const COMMANDS_RECORD: &str = "longshot commands 1";

/// The most lines said of one actor's commands.
const COMMAND_NOTES: usize = 16;

/// An actor's own command file, made and not served yet.
struct CommandFile {
    /// What the actor's reference gets.
    path: String,
    /// The files, each with its path in the cache: it, and the events its nodes set off.
    files: Vec<(String, PathBuf)>,
}

/// The text of a made command file's record, which [`commands_record`] reads.
fn commands_text(game: Option<&Game>, notes: &[Note]) -> String {
    let mut text = format!("{COMMANDS_RECORD}\n{}\n", game.map_or("none".into(), |g| format!("made {}", g.nodes)));
    for (command, node) in game.iter().flat_map(|g| &g.starts) {
        text.push_str(&format!("start\t{command}\t{node}\n"));
    }
    for Note { command, kept, says } in notes {
        text.push_str(&format!("{}\t{command}\t{says}\n", if *kept { "kept" } else { "note" }));
    }
    text
}

/// A made command file's record: what of it is the game's (`None`: no file was made), and what to say.
/// `None` when it is not one.
fn commands_record(text: &[u8]) -> Option<(Option<Game>, Vec<Note>)> {
    let mut lines = std::str::from_utf8(text).ok()?.lines();
    (lines.next()? == COMMANDS_RECORD).then_some(())?;
    let mut game = match lines.next()? {
        "none" => None,
        made => Some(Game { nodes: made.strip_prefix("made ")?.parse().ok()?, ..Game::default() }),
    };
    let mut notes = Vec::new();
    for line in lines {
        let (kind, rest) = line.split_once('\t')?;
        let (command, rest) = rest.split_once('\t')?;
        let command = command.to_owned();
        match kind {
            "start" => drop(game.as_mut()?.starts.insert(command, rest.parse().ok()?)),
            "kept" | "note" => notes.push(Note { command, kept: kind == "kept", says: rest.to_owned() }),
            _ => return None,
        }
    }
    Some((game, notes))
}

/// A new pack's record's note ("" none), `None` when it is not one.
fn check_note(text: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(text).ok()?;
    let mut lines = text.lines();
    (lines.next()? == CHECK_RECORD).then_some(())?;
    Some(lines.next()?.strip_prefix("note")?.trim_start().to_owned())
}

/// A pack spec's model (`model <project> <fmdb>`, a model of the mod's; `game-model <project> <fmdb>`, a game model
/// of `content.modelOf`'s): its RomFS path, `Model/<project>.<fmdb>.bfres.zs`, and whether it is a game model.
fn model_of(spec: &[u8]) -> Option<(String, bool)> {
    let text = String::from_utf8_lossy(spec);
    text.lines().find_map(|l| {
        let (rest, game) = match (l.strip_prefix("model "), l.strip_prefix("game-model ")) {
            (Some(r), _) => (r, false),
            (_, Some(r)) => (r, true),
            _ => return None,
        };
        let (project, fmdb) = rest.split_once(' ')?;
        Some((format!("Model/{project}.{fmdb}.bfres.zs"), game))
    })
}

/// The rest of each spec line that starts with `word` (`"anim "`), in order.
fn spec_lines_of(spec: &[u8], word: &str) -> Vec<String> {
    String::from_utf8_lossy(spec).lines().filter_map(|l| l.strip_prefix(word)).map(str::to_owned).collect()
}

/// `s` cut to at most `n` bytes, on a character's boundary.
fn cut_str(s: &str, n: usize) -> &str {
    let mut end = s.len().min(n);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The game's packs under `rel`: each `.pack.zs` file's path and size.
fn walk_packs(rom: &dyn Rom, rel: &str, depth: usize, out: &mut Vec<(String, u64)>) {
    if depth > PACK_DEPTH {
        return;
    }
    let Some(entries) = rom.game_list(rel) else { return };
    for (name, is_dir) in entries {
        let sub = format!("{rel}/{name}");
        if is_dir {
            walk_packs(rom, &sub, depth + 1, out);
        } else if name.to_ascii_lowercase().ends_with(".pack.zs") {
            let size = rom.game_size(&sub).unwrap_or(0);
            out.push((sub, size));
        }
    }
}

/// `modcache/files/` at most, beyond what this start uses: about 1 GiB.
pub const FILES_MAX: u64 = 1 << 30;

/// `data` at `path` whole (a zstd frame when `zs`): there already, or written. Looked at first, as a write waits for a
/// file the game has open (Windows), and again after: another run of the game that makes the same file at this moment
/// may have refused this one's.
pub fn put(rom: &dyn Rom, path: &Path, data: &[u8], zs: bool) -> bool {
    holds(rom, path, data, zs) || rom.write(path, data, zs) || holds(rom, path, data, zs)
}

/// `data`, which Longshot made itself for the file `rel`, written to the cache under the hash of its bytes and served in
/// the table being built, in the place of what serves `rel`: whether it is. The file the running game is served is
/// another one unless the bytes are the same, so a rebuild that is not published changes nothing.
pub fn serve_own(
    b: &mut Builder<'_>,
    rom: &dyn Rom,
    cache_dir: &Path,
    out: &mut Merged,
    rel: &str,
    data: &[u8],
) -> bool {
    let path = made_path(&cache_dir.join(FILES_DIR), rel, mix(mix_str(SEED, "longshot own file 1"), data));
    let there = rom.exists(&path);
    if !put(rom, &path, data, is_zs(rel)) {
        return false;
    }
    out.written += usize::from(!there);
    out.served += 1;
    let key = layers::key(rel);
    b.path(&key, rel);
    b.made(&key, Some(&path));
    out.used.insert(path);
    true
}

/// Whether the file at `path` is `data` (a zstd frame of it when `zs`).
fn holds(rom: &dyn Rom, path: &Path, data: &[u8], zs: bool) -> bool {
    rom.host(path, zs).is_some_and(|there| there == data)
}

/// `from` moved over `to`: tried again for a second while a program (a virus scanner, another run) holds either
/// (Windows), as host/hos_atomic_file.h's `hos_af_move` does.
fn moved(from: &Path, to: &Path) -> bool {
    // (ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION)
    let held = |e: &std::io::Error| cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32));
    for _ in 0..40 {
        match std::fs::rename(from, to) {
            Ok(()) => return true,
            Err(e) if held(&e) => std::thread::sleep(std::time::Duration::from_millis(25)),
            Err(_) => return false,
        }
    }
    false
}

/// A new file beside `path` that is this write's alone, named as host/zs.c's `zs_temp` names its own (the process, the
/// time and a count). One a stopped write left goes with its folder: [`stale_zs_temp`] in the merge's, the sweep of the content
/// folders in one of theirs; one of a kept plan's stays, and is small.
fn own_temp(path: &Path) -> Option<(std::fs::File, PathBuf)> {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
    let stamp = u64::try_from(now.as_nanos()).ok()?;
    for _ in 0..256 {
        let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_file_name(format!(".zs-{}-{}.new", std::process::id(), stamp.wrapping_add(n)));
        match std::fs::File::create_new(&tmp) {
            Ok(file) => return Some((file, tmp)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

/// The compressed writer in host/zs.c shares this directory with other running games.
/// Only collect its temporary files after a day without writes.
fn stale_zs_temp(file: &HostFile, now: std::time::SystemTime) -> bool {
    use std::time::{Duration, UNIX_EPOCH};
    let Some((pid, slot)) =
        file.name.strip_prefix(".zs-").and_then(|s| s.strip_suffix(".new")).and_then(|s| s.split_once('-'))
    else {
        return false;
    };
    file.mtime != 0
        && [pid, slot].iter().all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        && now
            .duration_since(UNIX_EPOCH + Duration::from_nanos(file.mtime))
            .is_ok_and(|age| age >= Duration::from_secs(24 * 60 * 60))
}

/// Remove only stale compressed writes directly in this directory.
pub fn sweep_temps(rom: &dyn Rom, dir: &Path) {
    let now = std::time::SystemTime::now();
    for file in rom.host_files(dir) {
        if stale_zs_temp(&file, now) {
            rom.remove(&dir.join(file.name));
        }
    }
}

/// The sweep of `modcache/files/` (the C's `modcache_trim`), at the end of a start: half-written files (`.new`) and
/// records whose file is gone are removed; then, while the folder holds more than `cap` bytes, the files this start
/// does not use (`used`, [`Merged::used`]), oldest first, each with its record. A file this start serves is never
/// removed. How many made files were removed (said in the log when any were).
pub fn sweep(rom: &dyn Rom, cache_dir: &Path, used: &BTreeSet<PathBuf>, cap: u64) -> usize {
    let dir = cache_dir.join(FILES_DIR);
    let files = rom.host_files(&dir);
    let now = std::time::SystemTime::now();
    let names: BTreeSet<&str> = files.iter().map(|f| f.name.as_str()).collect();
    let mut total: u64 = 0;
    let mut stale: Vec<&HostFile> = Vec::new();
    for f in &files {
        let path = dir.join(&f.name);
        if f.name.starts_with('.') {
            if stale_zs_temp(f, now) {
                rom.remove(&path);
            }
            continue;
        }
        if f.name.ends_with(".new") {
            // (half written: a start that stopped)
            rom.remove(&path);
            continue;
        }
        if let Some(file) = f.name.strip_suffix(".txt")
            && !names.contains(file)
            && !used.contains(&path)
        {
            // (a record without its file, but for one this start used: a record that nothing was to be made)
            rom.remove(&path);
            continue;
        }
        total = total.saturating_add(f.size);
        if f.name.ends_with(".txt") || used.contains(&path) {
            continue;
        }
        stale.push(f);
    }
    stale.sort_by(|a, b| (a.mtime, &a.name).cmp(&(b.mtime, &b.name)));
    let sizes: BTreeMap<&str, u64> = files.iter().map(|f| (f.name.as_str(), f.size)).collect();
    let mut removed = 0;
    for f in stale {
        if total <= cap {
            break;
        }
        if !rom.remove(&dir.join(&f.name)) {
            continue;
        }
        total = total.saturating_sub(f.size);
        removed += 1;
        let record = format!("{}.txt", f.name);
        if let Some(&n) = sizes.get(record.as_str())
            && rom.remove(&dir.join(&record))
        {
            total = total.saturating_sub(n);
        }
    }
    if removed > 0 {
        host_sys::log::info(&format!(
            "mods: modcache: {removed} made files no mod that is on uses now removed (the folder is kept under {} MiB)",
            cap >> 20
        ));
    }
    removed
}

/// The folders of the game's RomFS the tree schema is made from: its packs, and each category's loose trees and
/// NodeDefinition file.
const SCHEMA_TOPS: [&str; 4] = ["Pack", "AI", "Logic", "Sequence"];

/// The game's files under `rel` the tree schema reads (packs, trees, NodeDefinition files), each with its size: four
/// folders deep at most, `.` names left out.
fn schema_walk(rom: &dyn Rom, rel: &str, depth: usize, out: &mut Vec<(String, u64)>) {
    if depth >= 4 {
        return;
    }
    let Some(entries) = rom.game_list(rel) else { return };
    for (name, is_dir) in entries {
        if name.starts_with('.') {
            continue;
        }
        let sub = format!("{rel}/{name}");
        if is_dir {
            schema_walk(rom, &sub, depth + 1, out);
        } else if [".pack.zs", ".ainb", ".aidefn.byml.zs"].iter().any(|e| sub.ends_with(e)) {
            out.push((sub.clone(), rom.game_size(&sub).unwrap_or(0)));
        }
    }
}

/// The game's behaviour-tree schema made in `cache_dir` (`modcache/ainb-schema.txt`, [`crate::ainb::add`]) when it is
/// not there or was made of other files (its key: the game's build, which an update that keeps the files' sizes
/// changes, and every file it reads by its path and size), the C's `ainb_schema` of `host/modapi/content.c`. The
/// content stage calls it when a mod's tree adds nodes; the new packs' trees are checked by it (`"schema:ainb"`). Each
/// category's NodeDefinition is its last file by name; every loose tree and every tree in a pack is read. `true` when
/// the schema is there for the game's files (made now or before).
pub fn ainb_schema(rom: &dyn Rom, cache_dir: &Path) -> bool {
    let t0 = host_sys::time::now_ns();
    let mut files: Vec<(String, u64)> = Vec::new();
    for top in SCHEMA_TOPS {
        schema_walk(rom, top, 0, &mut files);
    }
    files.sort();
    let key =
        files.iter().fold(mix_str(mix_str(SEED, "longshot ainb schema 1"), &rom.game_build()), |h, (rel, size)| {
            mix(mix_str(h, rel), &size.to_le_bytes())
        });
    let key = format!("{key:016x}");
    let path = cache_dir.join(crate::ainb::add::SCHEMA_FILE);
    let want = format!("longshot ainb schema 1\nkey {key}\n");
    if rom.host(&path, false).is_some_and(|old| old.starts_with(want.as_bytes())) {
        return true;
    }
    if files.is_empty() {
        host_sys::log::warn(
            "mods: content: the RomFS has no behaviour trees to make the tree schema of: new nodes are refused",
        );
        return false;
    }
    let mut b = crate::ainb::add::SchemaBuilder::new();
    let mut defs = 0;
    for cat in &SCHEMA_TOPS[1..] {
        let prefix = format!("{cat}/NodeDefinition/");
        let last = files.iter().rfind(|(r, _)| r.starts_with(&prefix) && r.ends_with(".aidefn.byml.zs"));
        if let Some((rel, _)) = last
            && let Some(d) = rom.game(rel)
        {
            defs += usize::from(b.definitions(cat, &d));
        }
    }
    let mut packs = 0;
    for (rel, _) in &files {
        if rel.ends_with(".ainb") {
            if let Some(d) = rom.game(rel) {
                b.tree(None, &d);
            }
        } else if rel.ends_with(".pack.zs")
            && let Some(d) = rom.game(rel)
            && let Ok(members) = sarc::members(&d)
        {
            packs += 1;
            for m in members {
                if let Some(name) = m.name_str().filter(|n| n.ends_with(".ainb")) {
                    b.tree(Some(name), m.data);
                }
            }
        }
    }
    let (trees, unread) = b.counts();
    if b.is_full() {
        host_sys::log::warn(
            "mods: content: the game's tree schema cannot be made (too many classes): new nodes are refused",
        );
        return false;
    }
    let text = b.finish(&key);
    if !rom.write(&path, text.as_bytes(), false) {
        host_sys::log::warn("mods: content: the game's tree schema cannot be made: new nodes are refused");
        return false;
    }
    host_sys::log::info(&format!(
        "mods: content: the game's tree schema made (modcache/{}): {defs} NodeDefinition files, {trees} trees ({packs} \
         of {} files are packs; {unread} not read), {} ms",
        crate::ainb::add::SCHEMA_FILE,
        files.len(),
        (host_sys::time::now_ns() - t0) / 1_000_000
    ));
    true
}

/// The merged-file step over the table being built (see the module's doc): every file made served in its place.
/// `cache_dir` is `modcache/`; `names` names a layer (its mod) for the log. Nothing is read when
/// `parts` is empty, no layer has a pack and no two have one archive.
pub fn merge(
    b: &mut Builder<'_>,
    parts: &Parts,
    rom: &dyn Rom,
    cache_dir: &Path,
    names: &dyn Fn(usize) -> String,
) -> Merged {
    if parts.is_empty()
        && !b.table().iter().any(|(k, e)| several_copies(e) || whole_pack(k, e) || whole_event_file(k, e))
    {
        return Merged::default();
    }
    let t0 = host_sys::time::now_ns();
    let mut step = Step {
        b,
        rom,
        files_dir: cache_dir.join(FILES_DIR),
        cache_dir,
        names,
        out: Merged::default(),
        lines: 0,
        carriers: None,
        puts: BTreeMap::new(),
        shared: Vec::new(),
        merged: BTreeSet::new(),
        patched: BTreeSet::new(),
        build: rom.game_build(),
        unpacked: RefCell::new(VecDeque::new()),
        lists: BTreeMap::new(),
        unmade: BTreeSet::new(),
        refused: BTreeMap::new(),
        no_texture: BTreeSet::new(),
        skinned: BTreeMap::new(),
        models: BTreeMap::new(),
        kept_commands: BTreeSet::new(),
        named: RefCell::default(),
    };
    // (kept with the table: removed while the layers are held, what was made of them goes too, Builder::drop_gone)
    let made_with = (parts.assets.iter().map(|a| &a.host))
        .chain(parts.ext.iter().map(|e| &e.host))
        .chain(parts.members.iter().map(|m| &m.host))
        .chain(parts.patches.iter().filter(|p| p.text.is_none()).map(|p| &p.host))
        .chain(parts.packs.iter().map(|p| &p.spec));
    for host in made_with {
        step.b.made_from(host);
    }
    step.assets(parts);
    step.ext(parts);
    step.archives();
    step.shared();
    step.members(parts);
    step.shared_said();
    // (what uses a new actor last, once it is known which have a pack)
    let new: BTreeSet<String> =
        parts.packs.iter().filter_map(|p| Some(crate::pack::names(&rom.host(&p.spec, false)?)?.0)).collect();
    let mut reads = step.read_patches(parts, &new);
    let groups = step.groups(&reads);
    step.patches(&reads, &groups, parts, false);
    step.new_packs(parts);
    step.withhold(&mut reads, parts);
    step.patches(&reads, &groups, parts, true);
    step.write_packs();
    step.event_rows();
    let mut out = step.out;
    out.not_added = step.unmade;
    host_sys::log::info(&format!(
        "mods: merged files: {} served from modcache ({} written now), {} ms",
        out.served,
        out.written,
        (host_sys::time::now_ns() - t0) / 1_000_000
    ));
    out
}

#[cfg(test)]
mod tests {
    mod jabu;

    use super::*;
    use crate::byml::{Dict, Node};
    use crate::layers::Layers;
    use crate::text::{Encoding, Msbt};

    /// The game's files and the host's in memory (a `.zs` is kept decoded, as the stand-in host keeps it).
    #[derive(Default)]
    struct MemRom {
        game: BTreeMap<String, Vec<u8>>,
        host: RefCell<BTreeMap<PathBuf, Vec<u8>>>,
        writes: Cell<usize>,
        /// Each host file's last write, by a clock of puts and writes.
        times: RefCell<BTreeMap<PathBuf, u64>>,
        clock: Cell<u64>,
        /// Calls of [`Rom::game`], not of the size or the head.
        game_reads: Cell<usize>,
        /// The next [`Rom::write`] fails and leaves the file as it was.
        fail_write: Cell<bool>,
        /// Another process publishes these bytes and wins the rename.
        lost_race: Cell<bool>,
        /// [`Rom::host`] and [`Rom::host_hash`] of this path are counted in `reads`.
        trap: RefCell<Option<PathBuf>>,
        reads: Cell<usize>,
        /// `reads` when `trap` was written; `usize::MAX` when that write has not happened.
        at_write: Cell<usize>,
        /// A `.zs` is written as the host writes it, a zstd frame of raw blocks ([`raw_frame`]), and [`Rom::host`]
        /// of it with `zs` reads its content.
        framed: Cell<bool>,
        /// This file, of the game's or the host's, cannot be read, though it is there.
        unread: RefCell<Option<String>>,
        /// Files [`Rom::game`] serves in the game's place (as the host's PC-reworded text archives), which
        /// [`Rom::game_original`] does not.
        reworded: BTreeMap<String, Vec<u8>>,
        /// The largest file [`Rom::host`] reads whole as it is on disk (not decoded), as [`HostRom`]'s is
        /// [`PART_MAX`]; `None` no limit.
        whole_max: Cell<Option<usize>>,
        /// [`Rom::game_build`]'s answer.
        build: String,
    }

    impl MemRom {
        fn put(&self, path: &str, data: &[u8]) {
            self.stamp(Path::new(path));
            self.host.borrow_mut().insert(PathBuf::from(path), data.to_vec());
        }
        fn stamp(&self, path: &Path) {
            self.clock.set(self.clock.get() + 1);
            self.times.borrow_mut().insert(path.to_owned(), self.clock.get());
        }
    }

    /// `data` as the host writes a `.zs` (`host/zs.c`'s `hos_zs_write`): a zstd frame of raw blocks, its 10-byte head
    /// (the content's size in 4 bytes, a window of 128 KiB), then each block of at most 128 KiB after 3 bytes of its
    /// own, the last one marked.
    fn raw_frame(data: &[u8]) -> Vec<u8> {
        let n = u32::try_from(data.len()).unwrap().to_le_bytes();
        let mut out = vec![0x28, 0xB5, 0x2F, 0xFD, 0x80, 7 << 3, n[0], n[1], n[2], n[3]];
        let mut blocks = data.chunks(128 << 10).peekable();
        if blocks.peek().is_none() {
            out.extend_from_slice(&[1, 0, 0]);
        }
        while let Some(block) = blocks.next() {
            let head = u32::try_from(block.len() << 3).unwrap() | u32::from(blocks.peek().is_none());
            out.extend_from_slice(&head.to_le_bytes()[..3]);
            out.extend_from_slice(block);
        }
        out
    }

    /// A frame of [`raw_frame`]'s read back: its content.
    fn raw_content(frame: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = 10;
        while at + 3 <= frame.len() {
            let head = u32::from_le_bytes([frame[at], frame[at + 1], frame[at + 2], 0]);
            let k = (head >> 3) as usize;
            out.extend_from_slice(&frame[at + 3..at + 3 + k]);
            at += 3 + k;
            if head & 1 == 1 {
                break;
            }
        }
        out
    }

    impl Rom for MemRom {
        fn game(&self, rel: &str) -> Option<Vec<u8>> {
            self.game_reads.set(self.game_reads.get() + 1);
            if self.unread.borrow().as_deref() == Some(rel) {
                return None;
            }
            if let Some(d) = self.reworded.get(rel) {
                return Some(d.clone());
            }
            self.game.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel)).map(|(_, v)| v.clone())
        }
        fn game_original(&self, rel: &str) -> Option<Vec<u8>> {
            self.game.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel)).map(|(_, v)| v.clone())
        }
        fn game_raw(&self, rel: &str) -> Option<Vec<u8>> {
            self.game.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel)).map(|(_, v)| v.clone())
        }
        fn game_head(&self, rel: &str, n: usize) -> Option<Vec<u8>> {
            self.game.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel)).map(|(_, v)| v[..v.len().min(n)].to_vec())
        }
        fn game_list(&self, rel: &str) -> Option<Vec<(String, bool)>> {
            let prefix = format!("{rel}/");
            let mut out: Vec<(String, bool)> = Vec::new();
            for k in self.game.keys() {
                let Some(rest) = k.strip_prefix(&prefix) else { continue };
                let (name, is_dir) = rest.split_once('/').map_or((rest, false), |(d, _)| (d, true));
                if !out.iter().any(|(n, _)| n == name) {
                    out.push((name.to_owned(), is_dir));
                }
            }
            (!out.is_empty()).then_some(out)
        }
        fn game_size(&self, rel: &str) -> Option<u64> {
            self.game.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel)).map(|(_, v)| v.len() as u64)
        }
        fn game_case(&self, rel: &str) -> Option<String> {
            self.game.keys().find(|k| k.eq_ignore_ascii_case(rel)).cloned()
        }
        fn game_build(&self) -> String {
            self.build.clone()
        }
        fn host(&self, path: &Path, zs: bool) -> Option<Vec<u8>> {
            if self.trap.borrow().as_deref() == Some(path) {
                self.reads.set(self.reads.get() + 1);
            }
            if self.unread.borrow().as_deref().is_some_and(|p| Path::new(p) == path) {
                return None;
            }
            let data = self.host.borrow().get(path).cloned()?;
            if zs && self.framed.get() && data.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
                return Some(raw_content(&data));
            }
            if !zs && self.whole_max.get().is_some_and(|max| data.len() > max) {
                return None;
            }
            Some(data)
        }
        fn host_size(&self, path: &Path) -> Option<u64> {
            self.host.borrow().get(path).map(|d| d.len() as u64)
        }
        fn host_hash(&self, path: &Path) -> Option<(u64, u64)> {
            // (as the host's: no limit of a whole read)
            if self.trap.borrow().as_deref() == Some(path) {
                self.reads.set(self.reads.get() + 1);
            }
            self.host.borrow().get(path).map(|d| (d.len() as u64, mix(SEED, d)))
        }
        fn exists(&self, path: &Path) -> bool {
            self.host.borrow().contains_key(path)
        }
        fn write(&self, path: &Path, data: &[u8], zs: bool) -> bool {
            if self.fail_write.get() {
                return false;
            }
            if self.trap.borrow().as_deref() == Some(path) {
                self.at_write.set(self.reads.get());
            }
            self.writes.set(self.writes.get() + 1);
            self.stamp(path);
            let data = if zs && self.framed.get() { raw_frame(data) } else { data.to_vec() };
            self.host.borrow_mut().insert(path.to_owned(), data);
            !self.lost_race.get()
        }
        fn host_files(&self, dir: &Path) -> Vec<HostFile> {
            let times = self.times.borrow();
            self.host
                .borrow()
                .iter()
                .filter(|(p, _)| p.parent() == Some(dir))
                .map(|(p, d)| HostFile {
                    name: p.file_name().unwrap().to_string_lossy().into_owned(),
                    size: d.len() as u64,
                    mtime: times.get(p).copied().unwrap_or(0),
                })
                .collect()
        }
        fn remove(&self, path: &Path) -> bool {
            self.host.borrow_mut().remove(path).is_some()
        }
    }

    fn byml(pairs: &[(&str, Node)]) -> Vec<u8> {
        let mut d = Dict::new();
        for (k, v) in pairs {
            d.insert(*k, v.clone());
        }
        Document { big_endian: false, version: 7, root: Some(Node::Dict(d)) }.write().unwrap()
    }

    fn field(data: &[u8], key: &str) -> Node {
        Document::read(data).unwrap().root.unwrap().get(key).unwrap().clone()
    }

    fn name(layer: usize) -> String {
        format!("mod{layer}")
    }

    fn patch(rom: &MemRom, parts: &mut Parts, layer: usize, file: &str, text: &str) {
        let host = format!("/mods/{layer}/{file}");
        rom.put(&host, text.as_bytes());
        parts.patches.push(PatchFile { layer, name: file.to_owned(), host: host.into(), text: None });
    }

    /// One merge over a new table: the bytes served at each path asked for (`None`: the game's own).
    fn run(rom: &MemRom, parts: &Parts, copies: &[(&str, usize, &str)], ask: &[&str]) -> Vec<Option<Vec<u8>>> {
        run_named(rom, parts, copies, ask, &name)
    }

    /// [`run`], each layer's mod named by `names`.
    fn run_named(
        rom: &MemRom,
        parts: &Parts,
        copies: &[(&str, usize, &str)],
        ask: &[&str],
        names: &dyn Fn(usize) -> String,
    ) -> Vec<Option<Vec<u8>>> {
        run_out(rom, parts, copies, ask, names).1
    }

    const OCTOROK: &str = "Param/Octorok.bgyml";

    #[test]
    fn the_cache_keys_hash_stays_fnv_1a() {
        assert_eq!(mix_str(mix(SEED, b"longshot"), "merge"), 0xead1_5761_32b8_ff73);
    }

    fn rebalance_game() -> MemRom {
        let mut rom = MemRom::default();
        rom.game.insert(OCTOROK.into(), byml(&[("Life", Node::Int(4)), ("Speed", Node::Float(1.0))]));
        rom
    }

    #[test]
    fn a_rebalance_patch_changes_the_served_parameter_file_and_its_cache_is_reused() {
        let rom = rebalance_game();
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/o.json",
            r#"{"target": "Param/Octorok.bgyml", "ops": [{"op": "set", "path": "Life", "value": 12}]}"#,
        );
        let served = run(&rom, &parts, &[], &[OCTOROK]);
        let made = served[0].as_ref().expect("the patched file is served");
        assert_eq!(field(made, "Life"), Node::Int(12));
        assert_eq!(field(made, "Speed"), Node::Float(1.0), "the keys it does not name are the game's");
        assert_eq!(rom.writes.get(), 1);
        let again = run(&rom, &parts, &[], &[OCTOROK]);
        assert_eq!(again[0].as_deref(), Some(&made[..]));
        assert_eq!(rom.writes.get(), 1, "the same files make nothing again");
    }

    #[test]
    fn patches_apply_in_the_layers_order_and_a_whole_file_below_wins() {
        let rom = rebalance_game();
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/a.json",
            r#"{"target": "Param/Octorok.bgyml", "ops": [{"op": "set", "path": "Life", "value": 12}]}"#,
        );
        patch(
            &rom,
            &mut parts,
            2,
            "patches/b.json",
            r#"{"target": "Param/Octorok.bgyml", "ops": [{"op": "set", "path": "Life", "value": 14}, {"op": "set", "path": "Speed", "value": 2.5}]}"#,
        );
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let made = rom.host(b.find(&layers::key(OCTOROK)).unwrap().made().unwrap(), false).unwrap();
        assert_eq!(field(&made, "Life"), Node::Int(14), "the mod lower in the list wins");
        assert_eq!(told(&out, 1), "Both mod1 and mod2 set Octorok.bgyml's Life: mod2's is used");
        // (a third mod serves the whole file: the patches of the mods above it are not used)
        rom.put("/mods/3/romfs/Param/Octorok.bgyml", &byml(&[("Life", Node::Int(99))]));
        let served = run(&rom, &parts, &[(OCTOROK, 3, "/mods/3/romfs/Param/Octorok.bgyml")], &[OCTOROK]);
        assert_eq!(served[0], None, "its own copy is served as it is");
    }

    #[test]
    fn relative_patches_stack_and_a_set_below_one_wins() {
        let life = |texts: &[&str]| {
            let rom = rebalance_game();
            let mut parts = Parts::default();
            for (i, text) in texts.iter().enumerate() {
                let file = format!("patches/{i}.json");
                let text = format!(
                    r#"{{"target": "Param/Octorok.bgyml", "ops": [{{"op": "set", "path": "Life", "value": {text}}}]}}"#
                );
                patch(&rom, &mut parts, i + 1, &file, &text);
            }
            let layers = Layers::new();
            let mut b = layers.builder();
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            let made = rom.host(b.find(&layers::key(OCTOROK)).unwrap().made().unwrap(), false).unwrap();
            (field(&made, "Life"), told(&out, 1).to_owned())
        };
        // (the game's Life is 4)
        assert_eq!(life(&[r#"{"$add": 2}"#, r#"{"$mul": 3}"#]), (Node::Int(18), String::new()), "both apply");
        assert_eq!(life(&[r#"7"#, r#"{"$add": 1}"#]), (Node::Int(8), String::new()), "on top of the set above");
        assert_eq!(
            life(&[r#"{"$add": 1}"#, r#"7"#]),
            (Node::Int(7), "Both mod1 and mod2 set Octorok.bgyml's Life: mod2's is used".to_owned())
        );
    }

    #[test]
    fn a_patch_of_a_pack_member_changes_it_in_every_pack_that_carries_it() {
        let member = "Component/EnemyParam/X.game__component__EnemyParam.bgyml";
        let param = byml(&[("Life", Node::Int(4))]);
        let other = byml(&[("Other", Node::Int(1))]);
        let mut rom = MemRom::default();
        let a = sarc::build(&[(member, &param), ("Actor/A.bgyml", &other)]).unwrap();
        let b = sarc::build(&[(member, &param)]).unwrap();
        let c = sarc::build(&[("Actor/C.bgyml", &other)]).unwrap();
        rom.game.insert("Pack/Actor/Enemy_A.pack.zs".into(), a);
        rom.game.insert("Pack/Actor/Enemy_B.pack.zs".into(), b);
        rom.game.insert("Pack/Actor/Obj_C.pack.zs".into(), c);
        let mut parts = Parts::default();
        let text = format!(r#"{{"target": "{member}", "ops": [{{"op": "set", "path": "Life", "value": 20}}]}}"#);
        patch(&rom, &mut parts, 1, "patches/x.json", &text);
        let packs = ["Pack/Actor/Enemy_A.pack.zs", "Pack/Actor/Enemy_B.pack.zs", "Pack/Actor/Obj_C.pack.zs"];
        let served = run(&rom, &parts, &[], &packs);
        for p in &served[..2] {
            let pack = p.as_ref().expect("a carrier is made again");
            let m = sarc::find(pack, member.as_bytes()).unwrap();
            assert_eq!(field(m[0], "Life"), Node::Int(20));
        }
        assert_eq!(served[2], None, "a pack that does not carry it is the game's");
        let record = rom.host(Path::new("/g/modcache/members.txt"), false).expect("the record is kept");
        assert!(String::from_utf8(record).unwrap().starts_with("longshot pack members 1\n"));
        // (the record is read at the next start: the packs are not looked into again)
        let writes = rom.writes.get();
        run(&rom, &parts, &[], &packs);
        assert_eq!(rom.writes.get(), writes);
    }

    #[test]
    fn a_member_patch_unpacks_each_game_pack_that_carries_it_once() {
        let member = "Component/EnemyParam/X.game__component__EnemyParam.bgyml";
        let param = byml(&[("Life", Node::Int(4))]);
        let mut rom = MemRom::default();
        let packs = ["A", "B", "C", "D", "E", "F"].map(|n| format!("Pack/Actor/Enemy_{n}.pack.zs"));
        let packs = packs.each_ref().map(String::as_str);
        for p in packs {
            rom.game.insert(p.into(), sarc::build(&[(member, &param)]).unwrap());
        }
        let mut parts = Parts::default();
        let text = format!(r#"{{"target": "{member}", "ops": [{{"op": "set", "path": "Life", "value": 20}}]}}"#);
        patch(&rom, &mut parts, 1, "patches/x.json", &text);
        let first = run(&rom, &parts, &[], &packs);
        // (the members record is made: the next start reads each pack for the member and puts it back)
        rom.game_reads.set(0);
        let again = run(&rom, &parts, &[], &packs);
        assert_eq!(again, first);
        assert_eq!(rom.game_reads.get(), packs.len(), "one read of each pack");
    }

    #[test]
    fn a_member_patch_a_lower_mods_packs_take_is_said_once() {
        let member = "Component/EnemyParam/X.game__component__EnemyParam.bgyml";
        let param = byml(&[("Life", Node::Int(4))]);
        let theirs = byml(&[("Life", Node::Int(9))]);
        let mut rom = MemRom::default();
        let copies = [
            ("Pack/Actor/Enemy_A.pack.zs", 2, "/mods/2/romfs/Pack/Actor/Enemy_A.pack.zs"),
            ("Pack/Actor/Enemy_B.pack.zs", 2, "/mods/2/romfs/Pack/Actor/Enemy_B.pack.zs"),
        ];
        for (rel, _, host) in copies {
            rom.game.insert(rel.into(), sarc::build(&[(member, &param)]).unwrap());
            rom.put(host, &sarc::build(&[(member, &theirs)]).unwrap());
        }
        let mut parts = Parts::default();
        let text = format!(r#"{{"target": "{member}", "ops": [{{"op": "set", "path": "Life", "value": 20}}]}}"#);
        patch(&rom, &mut parts, 1, "patches/x.json", &text);
        let layers = Layers::new();
        let mut b = layers.builder();
        for (rel, layer, host) in copies {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, layer);
        }
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(out.counts[&1].patch_taken, 1, "one patch file, taken in both packs");
        assert!(copies.iter().all(|(rel, ..)| b.find(&layers::key(rel)).unwrap().made().is_none()), "mod2's served");
    }

    #[test]
    fn two_mods_patches_of_a_member_conflict_in_the_pack_that_is_served() {
        let member = "Component/EnemyParam/X.game__component__EnemyParam.bgyml";
        let param = byml(&[("Life", Node::Int(4))]);
        let mut rom = MemRom::default();
        for p in ["Pack/Actor/Enemy_A.pack.zs", "Pack/Actor/Enemy_B.pack.zs"] {
            rom.game.insert(p.into(), sarc::build(&[(member, &param)]).unwrap());
        }
        let mut parts = Parts::default();
        for (layer, value) in [(1, 20), (2, 30)] {
            let text =
                format!(r#"{{"target": "{member}", "ops": [{{"op": "set", "path": "Life", "value": {value}}}]}}"#);
            patch(&rom, &mut parts, layer, "patches/x.json", &text);
        }
        let layers = Layers::new();
        let out = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        let of: Vec<(&str, usize)> = out.conflicts.iter().map(|(k, c)| (k.as_str(), c.len())).collect();
        assert_eq!(
            of,
            [(layers::key("Pack/Actor/Enemy_A.pack.zs").as_str(), 1)],
            "said once, by a file that is served"
        );
    }

    #[test]
    fn a_long_list_of_places_leaves_room_for_whose_is_used() {
        let places = |n: usize| (0..n).map(|i| format!("Life/LifeParameters/{i:04}")).collect::<Vec<_>>();
        assert_eq!(clash_places(&places(2)), "Life/LifeParameters/0000, Life/LifeParameters/0001");
        let many = clash_places(&places(20));
        assert!(many.len() < 220 && many.ends_with(" and 13 more"), "{many}");
        assert_eq!(clash_places(&["x".repeat(300)]).len(), 300, "one is always named");
    }

    #[test]
    fn a_new_file_made_from_a_game_file_its_patch_names() {
        let rom = rebalance_game();
        let mut parts = Parts::default();
        const NEW: &str = "Param/Brave.bgyml";
        patch(
            &rom,
            &mut parts,
            1,
            "patches/a.json",
            &format!(
                r#"{{"target": "{NEW}", "from": "{OCTOROK}", "ops": [{{"op": "set", "path": "Life", "value": 12}}]}}"#
            ),
        );
        // (a from the game lacks: nothing made)
        patch(
            &rom,
            &mut parts,
            1,
            "patches/b.json",
            r#"{"target": "Param/None.bgyml", "from": "Param/Missing.bgyml", "ops": [{"op": "set", "path": "Life", "value": 1}]}"#,
        );
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let made = rom.host(b.find(&layers::key(NEW)).unwrap().made().unwrap(), false).unwrap();
        assert_eq!(field(&made, "Life"), Node::Int(12), "the new file is the game's, changed");
        assert_eq!(field(&made, "Speed"), Node::Float(1.0), "and keeps what the game's has");
        let game = rom.game(OCTOROK).unwrap();
        assert_eq!(field(&game, "Life"), Node::Int(4), "the game's file is left as it is");
        assert!(b.find(&layers::key("Param/None.bgyml")).is_none());
        assert_eq!(out.counts[&1].patch_failed, 1, "the patch whose from the game lacks");
    }

    #[test]
    fn a_new_file_is_made_of_its_source_as_every_mod_patched_it() {
        // (#4528 review 8819: the source's patch uses a new actor, so it applies in the second pass, and so must the
        // files made from the source, by either mod, a name before the source's or after it, and one made from those)
        const SOURCE: &str = "Param/Spawn.byml";
        for (of_source, of_new) in [(1, 2), (2, 1)] {
            let mut rom = actor_game();
            rom.game.insert(SOURCE.into(), byml(&[("Items", Node::Array(vec![])), ("Life", Node::Int(4))]));
            rom.put("/g/stage/packs/n.txt", b"longshot content pack 1\nname Obj_N\nfrom Obj_A\n");
            let pack = NewPack { layer: 1, spec: "/g/stage/packs/n.txt".into(), dir: "/g/stage".into() };
            let mut parts = Parts { packs: vec![pack], ..Parts::default() };
            patch(
                &rom,
                &mut parts,
                of_source,
                "patches/source.json",
                &format!(
                    r#"{{"target": "{SOURCE}", "ops": [{{"op": "add", "path": "Items/-", "value": {{"ActorShort": "Obj_N"}}}}]}}"#
                ),
            );
            let made = ["Param/Again.byml", "Param/Before.byml", "Param/Zafter.byml"];
            for (n, from) in [made[2], SOURCE, SOURCE].into_iter().enumerate() {
                patch(
                    &rom,
                    &mut parts,
                    of_new,
                    &format!("patches/new-{n}.json"),
                    &format!(
                        r#"{{"target": "{}", "from": "{from}", "ops": [{{"op": "set", "path": "Life", "value": {n}}}]}}"#,
                        made[n]
                    ),
                );
            }
            let served = run(&rom, &parts, &[], &made);
            for (n, file) in served.iter().enumerate() {
                let file = file.as_ref().unwrap_or_else(|| panic!("{} is made", made[n]));
                assert_eq!(field(file, "Life"), Node::Int(n as i32));
                assert_eq!(field(file, "Items").as_array().unwrap().len(), 1, "{}: its source as patched", made[n]);
            }
        }
    }

    #[test]
    fn a_new_file_stays_when_another_mods_patch_of_it_fails() {
        const NEW: &str = "Param/Brave.bgyml";
        for (first, second) in [(1, 2), (2, 1)] {
            let rom = rebalance_game();
            let mut parts = Parts::default();
            let op = |path: &str| format!(r#""ops": [{{"op": "set", "path": "{path}", "value": 12}}]"#);
            let made = format!(r#"{{"target": "{NEW}", "from": "{OCTOROK}", {}}}"#, op("Life"));
            patch(&rom, &mut parts, first, "patches/a.json", &made);
            patch(&rom, &mut parts, second, "patches/b.json", &format!(r#"{{"target": "{NEW}", {}}}"#, op("No/Such")));
            let layers = Layers::new();
            let mut b = layers.builder();
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            let made = rom.host(b.find(&layers::key(NEW)).unwrap().made().unwrap(), false).unwrap();
            assert_eq!(field(&made, "Life"), Node::Int(12));
            assert_eq!(out.counts[&second].patch_failed, 1, "the other mod's op is told");
        }
    }

    #[test]
    fn a_new_file_two_mods_make_from_different_files_is_told() {
        // (#4528 review 8871: the first mod's source is used, and the log names both)
        const NEW: &str = "Param/Brave.bgyml";
        const OTHER: &str = "Param/Other.bgyml";
        let run = |second: &str| {
            let mut rom = rebalance_game();
            rom.game.insert(OTHER.into(), byml(&[("Life", Node::Int(1)), ("Speed", Node::Int(1))]));
            let mut parts = Parts::default();
            for (layer, from, path) in [(1, OTHER, "Life"), (2, second, "Speed")] {
                let text = format!(
                    r#"{{"target": "{NEW}", "from": "{from}", "ops": [{{"op": "set", "path": "{path}", "value": 12}}]}}"#
                );
                patch(&rom, &mut parts, layer, "patches/new.json", &text);
            }
            let layers = Layers::new();
            let mut b = layers.builder();
            host_sys::fake::reset();
            merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            let made = rom.host(b.find(&layers::key(NEW)).unwrap().made().unwrap(), false).unwrap();
            assert_eq!((field(&made, "Life"), field(&made, "Speed")), (Node::Int(12), Node::Int(12)));
            let lines = host_sys::fake::log_lines().into_iter().map(|(_, t)| t);
            lines.filter(|l| l.contains("is made from")).collect::<Vec<String>>()
        };
        let want = format!(
            "{NEW} is made from {OTHER}, as mod1's patches/new.json says, not from {OCTOROK}, as mod2's \
             patches/new.json does: that one's changes are applied to {OTHER} too"
        );
        let told = run(OCTOROK);
        assert!(told.len() == 1 && told[0].contains(&want), "told once: {told:#?}");
        assert!(run(OTHER).is_empty() && run("param/OTHER.bgyml").is_empty(), "the same file, in any case: nothing");
    }

    #[test]
    fn a_new_file_whose_source_is_missing_names_the_source() {
        const NEW: &str = "Param/Brave.bgyml";
        let rom = rebalance_game();
        let mut parts = Parts::default();
        let ops = r#""ops": [{"op": "set", "path": "Life", "value": 12}]"#;
        patch(
            &rom,
            &mut parts,
            1,
            "patches/typo.json",
            &format!(r#"{{"target": "{NEW}", "from": "Param/Octorock.bgyml", {ops}}}"#),
        );
        patch(&rom, &mut parts, 1, "patches/none.json", &format!(r#"{{"target": "Param/None.bgyml", {ops}}}"#));
        let layers = Layers::new();
        let mut b = layers.builder();
        host_sys::fake::reset();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert!(b.find(&layers::key(NEW)).is_none());
        assert_eq!(out.counts[&1].patch_failed, 2);
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        let line = |file: &str| lines.iter().find(|l| l.contains(file)).unwrap_or_else(|| panic!("{file}: {lines:#?}"));
        let typo = line("typo.json");
        assert!(typo.contains("neither the game nor a mod has Param/Octorock.bgyml"), "{typo}");
        assert!(line("none.json").contains("Param/None.bgyml is in no file, and no pack carries it"));
    }

    #[test]
    fn a_new_file_whose_first_source_is_missing_names_the_other_mods_too() {
        // (#4573 review 8898: the second mod's file is there, and the log says why it is not used)
        const NEW: &str = "Param/Brave.bgyml";
        const TYPO: &str = "Param/Octorock.bgyml";
        let run = |second: &str| {
            let rom = rebalance_game();
            let mut parts = Parts::default();
            for (layer, from) in [(1, TYPO), (2, second)] {
                let text = format!(
                    r#"{{"target": "{NEW}", "from": "{from}", "ops": [{{"op": "set", "path": "Life", "value": 12}}]}}"#
                );
                patch(&rom, &mut parts, layer, "patches/new.json", &text);
            }
            let layers = Layers::new();
            let mut b = layers.builder();
            host_sys::fake::reset();
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            assert!(b.find(&layers::key(NEW)).is_none(), "the first mod's file is the one it is made from");
            assert_eq!((out.counts[&1].patch_failed, out.counts[&2].patch_failed), (1, 1));
            let lines = host_sys::fake::log_lines().into_iter().map(|(_, t)| t);
            lines.filter(|l| l.contains("is not made from")).collect::<Vec<String>>()
        };
        let want = format!(
            "{NEW} is not made from {OCTOROK} either, as mod2's patches/new.json says: mod1's patches/new.json comes \
             first, and the file it names ({TYPO}) is missing"
        );
        let told = run(OCTOROK);
        assert!(told.len() == 1 && told[0].contains(&want), "told once: {told:#?}");
        assert!(run(TYPO).is_empty(), "the same file: nothing more to say");
    }

    #[test]
    fn files_made_from_each_other_or_down_too_long_a_chain_are_not_made() {
        let rom = rebalance_game();
        let mut parts = Parts::default();
        let mut add = |target: &str, from: &str| {
            let text = format!(
                r#"{{"target": "{target}", "from": "{from}", "ops": [{{"op": "set", "path": "Life", "value": 9}}]}}"#
            );
            patch(&rom, &mut parts, 1, &format!("patches/{}.json", target.replace('/', "-")), &text);
        };
        add("Param/A.bgyml", "Param/B.bgyml");
        add("Param/B.bgyml", "Param/A.bgyml");
        let link = |n: usize| if n == 0 { OCTOROK.to_owned() } else { format!("Param/Link{n}.bgyml") };
        for n in 1..=crate::patch::FROM_MAX + 1 {
            add(&link(n), &link(n - 1));
        }
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        for no in ["Param/A.bgyml".to_owned(), "Param/B.bgyml".to_owned(), link(crate::patch::FROM_MAX + 1)] {
            assert!(b.find(&layers::key(&no)).is_none(), "{no}");
        }
        assert!(b.find(&layers::key(&link(crate::patch::FROM_MAX))).is_some_and(|e| e.made().is_some()));
        assert_eq!(out.counts[&1].patch_failed, 3);
    }

    #[test]
    fn a_new_file_and_its_folder_are_listed() {
        let mut rom = rebalance_game();
        rom.game.insert("RSDB/Table.Product.1.byml".into(), byml(&[("Life", Node::Int(4))]));
        let mut parts = Parts::default();
        for (n, (target, from)) in [
            ("RSDB/Table.Product.2.byml", "RSDB/Table.Product.1.byml"),
            ("Made/Deep/Brave.bgyml", OCTOROK),
            (OCTOROK, ""),
        ]
        .into_iter()
        .enumerate()
        {
            let from = if from.is_empty() { String::new() } else { format!(r#""from": "{from}", "#) };
            let ops = r#""ops": [{"op": "set", "path": "Life", "value": 12}]"#;
            patch(
                &rom,
                &mut parts,
                1,
                &format!("patches/{n}.json"),
                &format!(r#"{{"target": "{target}", {from}{ops}}}"#),
            );
        }
        let layers = Layers::new();
        let mut b = layers.builder();
        merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        b.publish();
        let listed = |dir: &str| -> Vec<(String, bool)> {
            layers.dir_extras(dir, None).into_iter().map(|e| (e.name, e.is_dir)).collect()
        };
        assert_eq!(listed("RSDB"), [("Table.Product.2.byml".to_owned(), false)]);
        assert_eq!(listed("made/deep"), [("Brave.bgyml".to_owned(), false)]);
        assert_eq!(listed("Made/"), [("Deep".to_owned(), true)], "a folder only new files are in");
        assert!(listed("").contains(&("Made".to_owned(), true)));
        assert!(listed("Param").is_empty(), "a game file patched is the game's folder's");
    }

    #[test]
    fn a_member_file_goes_into_its_archive_and_the_carriers() {
        let member = "Component/Drop/Shared.bgyml";
        let mut rom = MemRom::default();
        let old = byml(&[("Drop", Node::Int(1))]);
        rom.game.insert("Pack/Actor/A.pack.zs".into(), sarc::build(&[(member, &old)]).unwrap());
        rom.game.insert("Pack/Actor/B.pack.zs".into(), sarc::build(&[(member, &old)]).unwrap());
        let new = byml(&[("Drop", Node::Int(7))]);
        rom.put("/mods/1/romfs/Pack/Actor/A.pack.zs/Component/Drop/Shared.bgyml", &new);
        let parts = Parts {
            members: vec![MemberFile {
                layer: 1,
                archive: "Pack/Actor/A.pack.zs".into(),
                member: member.into(),
                host: "/mods/1/romfs/Pack/Actor/A.pack.zs/Component/Drop/Shared.bgyml".into(),
            }],
            ..Parts::default()
        };
        let served = run(&rom, &parts, &[], &["Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs"]);
        for p in served {
            let pack = p.expect("made");
            assert_eq!(sarc::find(&pack, member.as_bytes()).unwrap()[0], &new[..]);
        }
    }

    /// Two mods put one member in through two archives that both carry it: the mod lower in the list wins it in every
    /// pack, whatever the archives' names (either one first by name), and the other's file is said not used.
    #[test]
    fn a_member_file_of_the_mod_lower_in_the_list_wins_whichever_archive_it_names() {
        let member = "Component/Drop/Shared.bgyml";
        let upper = byml(&[("Drop", Node::Int(5))]);
        let lower = byml(&[("Drop", Node::Int(9))]);
        let file = |layer: usize, archive: &str| MemberFile {
            layer,
            archive: archive.into(),
            member: member.into(),
            host: format!("/mods/{layer}/romfs/{archive}/{member}").into(),
        };
        // (the archive the mod above names, the one the mod below names)
        for (above, below) in
            [("Pack/Actor/B.pack.zs", "Pack/Actor/A.pack.zs"), ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs")]
        {
            let mut rom = MemRom::default();
            let old = byml(&[("Drop", Node::Int(1))]);
            rom.game.insert("Pack/Actor/A.pack.zs".into(), sarc::build(&[(member, &old)]).unwrap());
            rom.game.insert("Pack/Actor/B.pack.zs".into(), sarc::build(&[(member, &old)]).unwrap());
            rom.put(file(0, above).host.to_str().unwrap(), &upper);
            rom.put(file(1, below).host.to_str().unwrap(), &lower);
            let parts = Parts { members: vec![file(0, above), file(1, below)], ..Parts::default() };
            let layers = Layers::new();
            let mut b = layers.builder();
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            for rel in ["Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs"] {
                let made = rom.host(b.find(&layers::key(rel)).unwrap().made().unwrap(), false).unwrap();
                assert_eq!(
                    sarc::find(&made, member.as_bytes()).unwrap()[0],
                    &lower[..],
                    "{above}: {rel}: the lower mod's"
                );
            }
            let counts = |l: usize| (out.counts[&l].members_used, out.counts[&l].members_unused);
            assert_eq!(counts(0), (0, 1), "{above}: the upper mod's is not used");
            assert_eq!(counts(1), (1, 0), "{above}");
        }
    }

    /// A member file of `layer` naming `archive`, of `member`, at its place under `/mods/<layer>/romfs/`.
    fn member_file(layer: usize, archive: &str, member: &str) -> MemberFile {
        MemberFile {
            layer,
            archive: archive.into(),
            member: member.into(),
            host: format!("/mods/{layer}/romfs/{archive}/{member}").into(),
        }
    }

    /// The merge of `parts` over the whole copies `copies`, each layer's mod named by `names`: its counts, and the
    /// archives served at `ask`.
    fn run_out(
        rom: &MemRom,
        parts: &Parts,
        copies: &[(&str, usize, &str)],
        ask: &[&str],
        names: &dyn Fn(usize) -> String,
    ) -> (Merged, Vec<Option<Vec<u8>>>) {
        let layers = Layers::new();
        let mut b = layers.builder();
        for (rel, layer, host) in copies {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, *layer);
        }
        let out = merge(&mut b, parts, rom, Path::new("/g/modcache"), names);
        let served =
            ask.iter().map(|rel| b.find(&layers::key(rel))?.made().map(|m| rom.host(m, false).unwrap())).collect();
        (out, served)
    }

    /// The member files of two mods through two archives, under a mod above both whose whole copy of one of them leaves
    /// the member out: the upper mod's file is not used, but the archive it names still gets the member added (as on
    /// `main`), with the lower mod's bytes.
    #[test]
    fn a_member_file_that_loses_still_has_the_member_added_to_the_archive_it_names() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        let mut rom = MemRom::default();
        rom.game.insert(a.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0")]).unwrap());
        rom.game.insert(b.into(), sarc::build(&[("x", b"X0")]).unwrap());
        rom.put("/mods/0/A.pack.zs", &sarc::build(&[("y", b"Y0")]).unwrap());
        rom.put("/mods/1/romfs/Pack/Actor/A.pack.zs/x", b"X1");
        rom.put("/mods/2/romfs/Pack/Actor/B.pack.zs/x", b"X2");
        let parts = Parts { members: vec![member_file(1, a, "x"), member_file(2, b, "x")], ..Parts::default() };
        let (out, served) = run_out(&rom, &parts, &[(a, 0, "/mods/0/A.pack.zs")], &[a, b], &name);
        for (rel, pack) in [a, b].iter().zip(&served) {
            let pack = pack.as_ref().unwrap_or_else(|| panic!("{rel} made"));
            assert_eq!(sarc::find(pack, b"x").unwrap(), [&b"X2"[..]], "{rel}: the lower mod's member");
        }
        assert_eq!((out.counts[&1].members_used, out.counts[&1].members_unused), (0, 1));
    }

    /// The same files made one start with a member added to a pack, the next with it only replaced (its mod names another
    /// archive): the next start does not serve the first one's archive from the cache.
    #[test]
    fn a_pack_whose_member_is_no_longer_added_is_not_taken_from_the_cache() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        let mut rom = MemRom::default();
        rom.game.insert(a.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0")]).unwrap());
        rom.game.insert(b.into(), sarc::build(&[("x", b"X0")]).unwrap());
        // (a whole copy of A without x, and a mod below it that changes y: A is made at both starts)
        rom.put("/mods/0/A.pack.zs", &sarc::build(&[("y", b"Y0")]).unwrap());
        rom.put("/mods/3/romfs/Pack/Actor/A.pack.zs/y", b"Y3");
        rom.put("/mods/1/romfs/Pack/Actor/A.pack.zs/x", b"X1");
        rom.put("/mods/1/romfs/Pack/Actor/B.pack.zs/x", b"X1");
        let copies = [(a, 0, "/mods/0/A.pack.zs")];
        let first = Parts { members: vec![member_file(1, a, "x"), member_file(3, a, "y")], ..Parts::default() };
        let (_, served) = run_out(&rom, &first, &copies, &[a], &name);
        assert_eq!(sarc::find(served[0].as_ref().unwrap(), b"x").unwrap(), [&b"X1"[..]], "named: added");
        let next = Parts { members: vec![member_file(1, b, "x"), member_file(3, a, "y")], ..Parts::default() };
        let (_, served) = run_out(&rom, &next, &copies, &[a], &name);
        let pack = served[0].as_ref().unwrap();
        assert!(sarc::find(pack, b"x").unwrap().is_empty(), "only replaced in a copy without it: not added");
        assert_eq!(sarc::find(pack, b"y").unwrap(), [&b"Y3"[..]]);
    }

    /// A member file whose pack is also served whole by a mod lower in the list, while a mod lower still puts the member
    /// in through another archive: the mod whose bytes are written is credited, not the whole copy's.
    #[test]
    fn a_member_file_credits_the_mod_whose_bytes_are_written() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        host_sys::fake::reset();
        let mut rom = MemRom::default();
        rom.game.insert(a.into(), sarc::build(&[("x", b"X0")]).unwrap());
        rom.game.insert(b.into(), sarc::build(&[("x", b"X0")]).unwrap());
        // (mod1 ships a whole copy of A with x changed; mod2's file for B wins both packs)
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X1")]).unwrap());
        rom.put("/mods/0/romfs/Pack/Actor/A.pack.zs/x", b"X0");
        rom.put("/mods/2/romfs/Pack/Actor/B.pack.zs/x", b"X2");
        let parts = Parts { members: vec![member_file(0, a, "x"), member_file(2, b, "x")], ..Parts::default() };
        let (_, served) = run_out(&rom, &parts, &[(a, 1, "/mods/1/A.pack.zs")], &[a, b], &name);
        for pack in &served {
            assert_eq!(sarc::find(pack.as_ref().unwrap(), b"x").unwrap(), [&b"X2"[..]]);
        }
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        let want = format!("mods: mod0's {a}/x is not used: mod2 (lower in the list) puts its own in {a}, {b}");
        assert!(lines.contains(&want), "{lines:#?}");
    }

    /// A member file that loses its packs to two mods lower in the list (one's whole copy, one's member file) is said
    /// lost to both, each with the pack it won, and so is a file of its group it beat; one that loses every pack to one
    /// mod is said lost to it, with those packs.
    #[test]
    fn a_member_file_that_loses_to_two_mods_names_both() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        host_sys::fake::reset();
        let mut rom = MemRom::default();
        rom.game.insert(a.into(), sarc::build(&[("x", b"X0")]).unwrap());
        // (not A's x: mod3's whole copy of A changes A's alone)
        rom.game.insert(b.into(), sarc::build(&[("x", b"X0 of B")]).unwrap());
        rom.put("/mods/3/A.pack.zs", &sarc::build(&[("x", b"X3")]).unwrap());
        rom.put("/mods/1/romfs/Pack/Actor/A.pack.zs/x", b"X1");
        rom.put("/mods/2/romfs/Pack/Actor/B.pack.zs/x", b"X2");
        rom.put("/mods/0/romfs/Pack/Actor/A.pack.zs/x", b"X0");
        let members = vec![member_file(0, a, "x"), member_file(1, a, "x"), member_file(2, b, "x")];
        let parts = Parts { members, ..Parts::default() };
        run_out(&rom, &parts, &[(a, 3, "/mods/3/A.pack.zs")], &[a, b], &name);
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        for m in ["mod0", "mod1"] {
            let want = format!(
                "mods: {m}'s {a}/x is not used: mods lower in the list put their own in: mod2 in {b}; mod3 in {a}"
            );
            assert!(lines.contains(&want), "{m}: {lines:#?}");
        }
        // (no whole copy: mod2's file wins both packs)
        host_sys::fake::reset();
        let parts = Parts { members: vec![member_file(1, a, "x"), member_file(2, b, "x")], ..Parts::default() };
        run_out(&rom, &parts, &[], &[a, b], &name);
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        let want = format!("mods: mod1's {a}/x is not used: mod2 (lower in the list) puts its own in {a}, {b}");
        assert!(lines.contains(&want), "{lines:#?}");
    }

    /// The packs `rels` (`Pack/Actor/A.pack.zs`), each with the members `x` (the same in all) and its own (`own A`).
    fn sharing(rels: &[&str]) -> MemRom {
        let mut rom = MemRom::default();
        for rel in rels {
            let own = format!("own {}", rel.trim_start_matches("Pack/Actor/").trim_end_matches(".pack.zs"));
            rom.game.insert((*rel).into(), sarc::build(&[(own.as_str(), rel.as_bytes()), ("x", b"X0")]).unwrap());
        }
        rom
    }

    /// The game loads a member by its path once, from whichever pack it reads first: a mod's whole pack that changes a
    /// member other packs of the game's carry changes it in them too, or the mod works by which pack loads first.
    #[test]
    fn a_member_a_whole_pack_changes_goes_into_every_pack_that_carries_it() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        host_sys::fake::reset();
        let mut rom = sharing(&[a, b, c]);
        rom.game.insert("Pack/Actor/D.pack.zs".into(), sarc::build(&[("own D", b"D")]).unwrap());
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("own A", b"A1"), ("x", b"X1, longer")]).unwrap());
        let copies = [(a, 1, "/mods/1/A.pack.zs")];
        let ask = [a, b, c, "Pack/Actor/D.pack.zs"];
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &ask, &name);
        assert_eq!(served[0], None, "the mod's own pack is served as it is");
        for ((rel, own), pack) in [(b, "own B"), (c, "own C")].iter().zip(&served[1..3]) {
            let pack = pack.as_ref().unwrap_or_else(|| panic!("{rel} is made with the mod's member"));
            assert_eq!(sarc::find(pack, b"x").unwrap(), [&b"X1, longer"[..]], "{rel}");
            assert_eq!(
                sarc::find(pack, own.as_bytes()).unwrap(),
                [rel.as_bytes()],
                "{rel}: its own member is the game's"
            );
        }
        assert_eq!(served[3], None, "a pack that does not carry it is the game's");
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        let want = format!(
            "mods: {a}: mod1's changes inside it are put into the other packs that have the same files (1 files, 2 packs): x"
        );
        assert!(lines.contains(&want), "{lines:#?}");
        // (the next start finds them made)
        let writes = rom.writes.get();
        let (_, again) = run_out(&rom, &Parts::default(), &copies, &ask, &name);
        assert_eq!((&again, rom.writes.get()), (&served, writes), "nothing made again");
        // (the pack made by the mod's asset patch the same)
        let patch = asset(&rom, 1, a, &rom.game[a], &rom.host(Path::new("/mods/1/A.pack.zs"), false).unwrap());
        let parts = Parts { assets: vec![patch], ..Parts::default() };
        let (_, patched) = run_out(&rom, &parts, &[], &ask, &name);
        assert_eq!(patched[1..], served[1..]);
    }

    /// Two mods whose whole copies of two packs change one member: the lower one's is in every pack, whichever pack each
    /// ships. A member only the upper one changes is its own in every pack, the archive made of two mods' copies too.
    #[test]
    fn a_member_two_mods_whole_packs_change_is_the_lower_ones_in_every_pack() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        for (above, below, third) in [(a, b, c), (b, a, c), (a, c, b), (a, a, c)] {
            let mut rom = MemRom::default();
            for rel in [a, b, c] {
                rom.game.insert(rel.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0")]).unwrap());
            }
            rom.put("/mods/1/up.pack.zs", &sarc::build(&[("x", b"X1"), ("y", b"Y1")]).unwrap());
            rom.put("/mods/2/low.pack.zs", &sarc::build(&[("x", b"X2"), ("y", b"Y0")]).unwrap());
            let copies = [(above, 1, "/mods/1/up.pack.zs"), (below, 2, "/mods/2/low.pack.zs")];
            let layers = Layers::new();
            let mut t = layers.builder();
            for (rel, layer, host) in copies {
                t.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, layer);
            }
            merge(&mut t, &Parts::default(), &rom, Path::new("/g/modcache"), &name);
            for rel in [above, below, third] {
                let served = t.find(&layers::key(rel)).unwrap().served().expect("a mod's file");
                let pack = rom.host(served, false).unwrap();
                assert_eq!(sarc::find(&pack, b"x").unwrap(), [&b"X2"[..]], "{above}, {below}: {rel}: the lower mod's");
                assert_eq!(sarc::find(&pack, b"y").unwrap(), [&b"Y1"[..]], "{above}, {below}: {rel}: the only change");
            }
        }
    }

    /// A member that is not the same in the game's own packs, or that one mod's packs change to different bytes, is each
    /// pack's own: it is put in no pack it was not made for.
    #[test]
    fn a_member_the_packs_mean_to_differ_in_is_left_as_each_pack_has_it() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        host_sys::fake::reset();
        let mut rom = sharing(&[a, b]);
        rom.game.insert(c.into(), sarc::build(&[("x", b"another X")]).unwrap());
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("own A", b"A"), ("x", b"X1")]).unwrap());
        rom.put("/mods/1/B.pack.zs", &sarc::build(&[("own B", b"B"), ("x", b"X1b")]).unwrap());
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (b, 1, "/mods/1/B.pack.zs")];
        let (_, served) = run_out(&rom, &Parts::default(), &copies[..1], &[b, c], &name);
        assert_eq!(sarc::find(served[0].as_ref().unwrap(), b"x").unwrap(), [&b"X1"[..]]);
        assert_eq!(served[1], None, "the game's C has another x");
        // (nor is it one of two changes of one member when a mod below changes C's)
        host_sys::fake::reset();
        rom.put("/mods/2/C.pack.zs", &sarc::build(&[("x", b"X2")]).unwrap());
        let two = [copies[0], (c, 2, "/mods/2/C.pack.zs")];
        let (_, served) = run_out(&rom, &Parts::default(), &two, &[a, b, c], &name);
        assert_eq!([&served[0], &served[2]], [&None, &None], "each as its mod has it");
        assert_eq!(sarc::find(served[1].as_ref().unwrap(), b"x").unwrap(), [&b"X1"[..]]);
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        assert!(!lines.iter().any(|l| l.contains("changed by both")), "{lines:#?}");
        // (not even when that mod gives C the bytes the game's other packs have)
        rom.put("/mods/2/C.pack.zs", &sarc::build(&[("x", b"X0")]).unwrap());
        let (_, served) = run_out(&rom, &Parts::default(), &two, &[c], &name);
        assert_eq!(served, [None], "as mod2 has it");
        host_sys::fake::reset();
        rom.game.insert(c.into(), sarc::build(&[("x", b"X0")]).unwrap());
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[a, b, c], &name);
        assert_eq!(served, [None, None, None], "the mod's packs as it has them");
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        let want =
            format!("mods: mod1 changes x one way in {a} and another in {b}: each pack has the one it was made with");
        assert!(lines.contains(&want), "{lines:#?}");
        // (and no mod's above it takes its place)
        rom.put("/mods/0/C.pack.zs", &sarc::build(&[("x", b"X9")]).unwrap());
        let d = "Pack/Actor/D.pack.zs";
        rom.game.insert(d.into(), sarc::build(&[("x", b"X0")]).unwrap());
        let three = [copies[0], copies[1], (c, 0, "/mods/0/C.pack.zs")];
        let (_, served) = run_out(&rom, &Parts::default(), &three, &[a, b, c, d], &name);
        assert_eq!(served, [None, None, None, None], "each as its mod, or the game, has it");
    }

    /// A whole pack's change of a member against another mod's member file or typed patch of it, named through another
    /// pack: the lower of the two in the list wins in every pack.
    #[test]
    fn a_whole_packs_member_and_another_mods_part_agree_in_every_pack() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        let member = "Param/X.bgyml";
        let life = |n: i32| byml(&[("Life", Node::Int(n)), ("Speed", Node::Int(1))]);
        // (the whole pack's layer and the part's; the Life every pack must have)
        for (whole, part) in [(1, 2), (2, 1)] {
            for typed in [false, true] {
                let mut rom = MemRom::default();
                for rel in [a, b, c] {
                    rom.game.insert(rel.into(), sarc::build(&[(member, &life(4))]).unwrap());
                }
                rom.put("/mods/A.pack.zs", &sarc::build(&[(member, &life(9))]).unwrap());
                let mut parts = Parts::default();
                if typed {
                    let text =
                        format!(r#"{{"target": "{member}", "ops": [{{"op": "set", "path": "Life", "value": 20}}]}}"#);
                    patch(&rom, &mut parts, part, "patches/x.json", &text);
                } else {
                    let file = member_file(part, b, member);
                    rom.put(file.host.to_str().unwrap(), &life(20));
                    parts.members.push(file);
                }
                let layers = Layers::new();
                let mut t = layers.builder();
                t.add(&layers::key(a), Path::new("/mods/A.pack.zs"), a, 1, 1, false, whole);
                merge(&mut t, &parts, &rom, Path::new("/g/modcache"), &name);
                let want = Node::Int(if part > whole { 20 } else { 9 });
                for rel in [a, b, c] {
                    let served = t.find(&layers::key(rel)).and_then(layers::Entry::served);
                    let pack = served.map_or_else(|| rom.game(rel).unwrap(), |p| rom.host(p, false).unwrap());
                    let got = field(sarc::find(&pack, member.as_bytes()).unwrap()[0], "Life");
                    assert_eq!(got, want, "whole {whole}, part {part}, typed {typed}: {rel}");
                }
            }
        }
    }

    /// While the layers are held, the mod's whole pack is removed: the other packs made with its members are the game's
    /// own again, as the pack itself is.
    #[test]
    fn the_packs_a_whole_packs_member_went_into_go_with_it() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        let rom = sharing(&[a, b]);
        rom.put("/mods/1/A.pack.zs", &rom.game[a]);
        rom.put("/mods/2/A.pack.zs", &sarc::build(&[("own A", b"A"), ("x", b"X1")]).unwrap());
        // (alone, then below a mod whose copy of the pack changes nothing)
        for mods in [&[2][..], &[1, 2]] {
            let layers = Layers::new();
            let mut t = layers.builder();
            for &layer in mods {
                t.add(&layers::key(a), &PathBuf::from(format!("/mods/{layer}/A.pack.zs")), a, 1, 1, false, layer);
            }
            merge(&mut t, &Parts::default(), &rom, Path::new("/g/modcache"), &name);
            assert!(t.find(&layers::key(b)).is_some_and(|e| e.made().is_some()), "{mods:?}: B is made");
            t.publish();
            layers.enable_rebuilds();
            let mut t = layers.rebuild().unwrap();
            t.drop_gone(|p| p == Path::new("/mods/2/A.pack.zs"));
            assert!(t.find(&layers::key(b)).is_none_or(|e| e.served().is_none()), "{mods:?}: B is the game's again");
        }
    }

    /// Two mods ship one pack whole, so it is made one of both copies: each change in it is of the mod that made it. A
    /// mod between the two, whose member file changes what only the upper one changed, wins it in every pack.
    #[test]
    fn a_change_in_an_archive_made_of_two_copies_is_of_the_mod_that_made_it() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        let mut rom = MemRom::default();
        for rel in [a, b, c] {
            rom.game.insert(rel.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0")]).unwrap());
        }
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X0"), ("y", b"Y1")]).unwrap());
        rom.put("/mods/3/A.pack.zs", &sarc::build(&[("x", b"X3"), ("y", b"Y0")]).unwrap());
        rom.put("/mods/2/romfs/Pack/Actor/B.pack.zs/y", b"Y2");
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (a, 3, "/mods/3/A.pack.zs")];
        let parts = Parts { members: vec![member_file(2, b, "y")], ..Parts::default() };
        let (_, served) = run_out(&rom, &parts, &copies, &[a, b, c], &name);
        for (rel, pack) in [a, b, c].iter().zip(&served) {
            let pack = pack.as_ref().unwrap_or_else(|| panic!("{rel} is made"));
            assert_eq!(sarc::find(pack, b"x").unwrap(), [&b"X3"[..]], "{rel}: mod3's");
            assert_eq!(sarc::find(pack, b"y").unwrap(), [&b"Y2"[..]], "{rel}: mod2's, below mod1");
        }
    }

    /// What a mod's pack changes goes into a pack together or not at all: not into one that lacks a member one of the
    /// changes newly names, the mod's or the game's, by its path or its name (the game would wait for it for good), and
    /// not into one with its own copy of a changed member. One the game's own copy names too is no reason.
    #[test]
    fn a_whole_packs_changes_go_into_a_pack_together_or_not_at_all() {
        let [a, b, c, d, e] = ["A", "B", "C", "D", "E"].map(|p| format!("Pack/Actor/{p}.pack.zs"));
        let x0 = b"\0AI/Old.module.ainb\0".as_slice();
        let both = [("x", x0), ("y", b"Y0".as_slice())];
        let of_a = [("AI/Old.module.ainb", b"".as_slice()), ("Param/Only.bgyml", b"")];
        let epee = [("AI/Épée.module.ainb", b"".as_slice())];
        let mut rom = MemRom::default();
        for (pack, members) in [
            (&a, [&both[..], &of_a].concat()),
            (&b, both.to_vec()),
            (&c, [&both[..], &of_a[1..]].concat()),
            // (its own y)
            (&d, vec![both[0], ("y", b"another Y")]),
            (&e, vec![("Param/Far.bgyml", b"".as_slice())]),
        ] {
            rom.game.insert(pack.clone(), sarc::build(&members).unwrap());
        }
        let ask = [b.as_str(), &c, &d];
        // (what the mod's x names more than the game's, whether B and C get x and y, and what kept them out)
        for (more, want, why) in [
            ("nothing of these", [true, true], "1 packs that lack, or cannot take, y"),
            ("New.module.ainb", [false, false], "3 packs that lack, or cannot take, AI/New.module.ainb, y"),
            ("New.module", [false, false], "3 packs that lack, or cannot take, AI/New.module.ainb, y"),
            ("?Work/Param/Only.gyml", [false, true], "2 packs that lack, or cannot take, Param/Only.bgyml, y"),
            ("Work/New.module", [false, false], "3 packs that lack, or cannot take, AI/New.module.ainb, y"),
            ("AI/Épée.module.ainb", [false, false], "3 packs that lack, or cannot take, AI/Épée.module.ainb, y"),
            // (a byte that is no letter before the name)
            ("\u{7f}\u{e9}New.module", [false, false], "3 packs that lack, or cannot take, AI/New.module.ainb, y"),
            // (not even the mod's pack has it)
            ("Param/Far.gyml", [false, false], "3 packs that lack, or cannot take, Param/Far.bgyml, y"),
        ] {
            host_sys::fake::reset();
            let x1 = [x0, more.as_bytes(), b"\0\x01"].concat();
            let of_mod =
                [&[("x", x1.as_slice()), ("y", b"Y1"), ("AI/New.module.ainb", b"")], &epee[..], &of_a].concat();
            rom.put("/mods/1/A.pack.zs", &sarc::build(&of_mod).unwrap());
            let copies = [(a.as_str(), 1, "/mods/1/A.pack.zs")];
            let (_, served) = run_out(&rom, &Parts::default(), &copies, &ask, &name);
            for (pack, want) in served.iter().zip([want[0], want[1], false]) {
                assert_eq!(pack.is_some(), want, "{more}");
                if let Some(pack) = pack {
                    assert_eq!(sarc::find(pack, b"x").unwrap(), [&x1[..]], "{more}");
                    assert_eq!(sarc::find(pack, b"y").unwrap(), [&b"Y1"[..]], "{more}");
                }
            }
            let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
            let start = format!("mods: {a}: mod1's changes inside it are not put into {why}: x");
            assert!(lines.iter().any(|l| l.starts_with(&start)), "{start}: {lines:#?}");
        }
        // (a change that lost to a mod lower in the list is said before them, though its pack is the last)
        host_sys::fake::reset();
        let f = "Pack/Actor/F.pack.zs";
        rom.game.insert(f.into(), sarc::build(&[("z", b"Z0")]).unwrap());
        rom.game.insert("Pack/Actor/G.pack.zs".into(), sarc::build(&[("z", b"Z0")]).unwrap());
        rom.put("/mods/1/F.pack.zs", &sarc::build(&[("z", b"Z1")]).unwrap());
        rom.put("/mods/2/romfs/Pack/Actor/F.pack.zs/z", b"Z2");
        let copies = [(a.as_str(), 1, "/mods/1/A.pack.zs"), (f, 1, "/mods/1/F.pack.zs")];
        rom.put("/mods/2/romfs/Pack/Actor/B.pack.zs/x", b"X2");
        let parts = Parts { members: vec![member_file(2, f, "z"), member_file(2, &b, "x")], ..Parts::default() };
        run_out(&rom, &parts, &copies, &[], &name);
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        // (x is mod2's in each of them)
        assert!(lines.iter().any(|l| l.ends_with("cannot take, Param/Far.bgyml, y: y")), "{lines:#?}");
        let at =
            |what: &str| lines.iter().position(|l| l.contains(what)).unwrap_or_else(|| panic!("{what}: {lines:#?}"));
        assert!(at("are not used: mod2") < at("are not put into 3 packs"), "{lines:#?}");
        // (nor one alone when the mod's packs have the other in two ways, or the name in one of them)
        let x1 = [x0, b"New.module\0"].concat();
        let new = ("AI/New.module.ainb", b"".as_slice());
        for (of_a, of_c) in [
            (vec![("x", b"X1".as_slice()), ("y", b"Y1")], vec![("x", b"X1".as_slice()), ("y", b"Y2")]),
            (vec![("x", x1.as_slice()), ("y", b"Y1")], vec![("x", x1.as_slice()), ("y", b"Y1"), new]),
        ] {
            rom.put("/mods/1/A.pack.zs", &sarc::build(&of_a).unwrap());
            rom.put("/mods/1/C.pack.zs", &sarc::build(&of_c).unwrap());
            let copies = [(a.as_str(), 1, "/mods/1/A.pack.zs"), (c.as_str(), 1, "/mods/1/C.pack.zs")];
            assert_eq!(run_out(&rom, &Parts::default(), &copies, &ask, &name).1, [None, None, None]);
        }
        // (nor the rest of a mod's whose x lost to one of a lower mod's that stays out; its own pack is as it has it)
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X1"), ("y", b"Y1")]).unwrap());
        rom.put("/mods/1/C.pack.zs", &sarc::build(&[("x", b"X1"), ("y", b"Y0"), ("Param/Only.bgyml", b"")]).unwrap());
        rom.put("/mods/2/E.pack.zs", &sarc::build(&[("x", &x1), new]).unwrap());
        rom.game.insert(e.clone(), sarc::build(&[("x", x0)]).unwrap());
        let copies = [
            (a.as_str(), 1, "/mods/1/A.pack.zs"),
            (c.as_str(), 1, "/mods/1/C.pack.zs"),
            (e.as_str(), 2, "/mods/2/E.pack.zs"),
        ];
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &ask, &name);
        assert_eq!([&served[0], &served[2]], [&None, &None]);
        let of_c = served[1].as_ref().unwrap();
        assert_eq!([sarc::find(of_c, b"x").unwrap(), sarc::find(of_c, b"y").unwrap()], [[&b"X1"[..]], [&b"Y1"[..]]]);
        // (and so on: mod3's x keeps mod2's out, whose y keeps mod1's z out)
        let mut rom = MemRom::default();
        for pack in [&a, &b, &c, &d] {
            rom.game.insert(pack.clone(), sarc::build(&[("x", x0), ("y", b"Y0"), ("z", b"Z0")]).unwrap());
        }
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", x0), ("y", b"Y1"), ("z", b"Z1")]).unwrap());
        rom.put("/mods/2/C.pack.zs", &sarc::build(&[("x", b"X2"), ("y", b"Y2"), ("z", b"Z0")]).unwrap());
        rom.put("/mods/3/D.pack.zs", &sarc::build(&[("x", &x1), ("y", b"Y0"), ("z", b"Z0"), new]).unwrap());
        let copies = [
            (a.as_str(), 1, "/mods/1/A.pack.zs"),
            (c.as_str(), 2, "/mods/2/C.pack.zs"),
            (d.as_str(), 3, "/mods/3/D.pack.zs"),
        ];
        assert_eq!(run_out(&rom, &Parts::default(), &copies, &[&b], &name).1, [None]);
    }

    /// What a mod's packs, read before a lower mod's, do to a member (change it in two ways, name a new one) keeps none
    /// of the lower mod's change of it out.
    #[test]
    fn a_lower_mods_change_goes_everywhere_whatever_an_upper_mod_does_to_the_member() {
        let [a, b, c, d] = ["A", "B", "C", "D"].map(|p| format!("Pack/Actor/{p}.pack.zs"));
        let mut rom = MemRom::default();
        for pack in [&a, &b, &c, &d] {
            rom.game.insert(pack.clone(), sarc::build(&[("x", b"X0")]).unwrap());
        }
        let new = ("AI/New.module.ainb", b"".as_slice());
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X1\0New.module\0"), new]).unwrap());
        rom.put("/mods/1/B.pack.zs", &sarc::build(&[("x", b"another X1")]).unwrap());
        rom.put("/mods/2/C.pack.zs", &sarc::build(&[("x", b"X2")]).unwrap());
        let copies = [
            (a.as_str(), 1, "/mods/1/A.pack.zs"),
            (b.as_str(), 1, "/mods/1/B.pack.zs"),
            (c.as_str(), 2, "/mods/2/C.pack.zs"),
        ];
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[&a, &b, &d], &name);
        for pack in served {
            assert_eq!(sarc::find(&pack.unwrap(), b"x").unwrap(), [b"X2"]);
        }
    }

    /// A mod whose copy of a pack leaves out a member the game's has gets none of another mod's changes when that member
    /// is one of them.
    #[test]
    fn a_whole_packs_changes_stay_out_of_a_pack_a_mod_took_one_of_them_out_of() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        let mut rom = MemRom::default();
        for rel in [a, b, c] {
            rom.game.insert(rel.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0")]).unwrap());
        }
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X1"), ("y", b"Y1")]).unwrap());
        rom.put("/mods/C.pack.zs", &sarc::build(&[("x", b"X0")]).unwrap());
        // (whichever of the two is lower in the list)
        for other in [0, 2] {
            host_sys::fake::reset();
            let copies = [(a, 1, "/mods/1/A.pack.zs"), (c, other, "/mods/C.pack.zs")];
            let (_, served) = run_out(&rom, &Parts::default(), &copies, &[a, b, c], &name);
            assert_eq!([&served[0], &served[2]], [&None, &None], "{other}: each as its mod has it");
            let of_b = served[1].as_ref().unwrap();
            assert_eq!([sarc::find(of_b, b"x").unwrap(), sarc::find(of_b, b"y").unwrap()], [[&b"X1"[..]], [b"Y1"]]);
            let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
            let want = format!(
                "mods: {a}: mod1's changes inside it are not put into 1 packs that lack, or cannot take, y: x, y"
            );
            assert!(lines.contains(&want), "{other}: {lines:#?}");
        }
    }

    /// Of an archive made of several mods' copies, a member is of the mod whose bytes it has, not of one lower in the
    /// list whose copy leaves it out: another mod's patch or member file of it wins, or loses, the same in every pack.
    #[test]
    fn a_member_one_of_several_copies_leaves_out_is_of_the_mod_whose_bytes_are_served() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        let member = "Param/X.bgyml";
        let life = |n: i32| byml(&[("Life", Node::Int(n)), ("Speed", Node::Int(1))]);
        for (part, want) in [(2, 20), (0, 9)] {
            for typed in [false, true] {
                let mut rom = MemRom::default();
                for rel in [a, b] {
                    rom.game.insert(rel.into(), sarc::build(&[(member, &life(4)), ("y", b"Y0")]).unwrap());
                }
                rom.put("/mods/1/A.pack.zs", &sarc::build(&[(member, &life(9)), ("y", b"Y0")]).unwrap());
                rom.put("/mods/3/A.pack.zs", &sarc::build(&[("y", b"Y0")]).unwrap());
                rom.put("/mods/4/A.pack.zs", &sarc::build(&[(member, &life(4)), ("y", b"Y4")]).unwrap());
                let copies = [(a, 1, "/mods/1/A.pack.zs"), (a, 3, "/mods/3/A.pack.zs"), (a, 4, "/mods/4/A.pack.zs")];
                let mut parts = Parts::default();
                if typed {
                    let text =
                        format!(r#"{{"target": "{member}", "ops": [{{"op": "set", "path": "Life", "value": 20}}]}}"#);
                    patch(&rom, &mut parts, part, "patches/x.json", &text);
                } else {
                    let file = member_file(part, b, member);
                    rom.put(file.host.to_str().unwrap(), &life(20));
                    parts.members.push(file);
                }
                let (_, served) = run_out(&rom, &parts, &copies, &[a, b], &name);
                for (rel, pack) in [a, b].iter().zip(&served) {
                    let got = field(sarc::find(pack.as_ref().unwrap(), member.as_bytes()).unwrap()[0], "Life");
                    assert_eq!(got, Node::Int(want), "part {part}, typed {typed}: {rel}");
                }
            }
        }
    }

    /// A mod's change that lost inside a pack several mods ship is still one of that mod's: when the lower mod's stays
    /// out of a pack, so does the rest of the upper one's. One a lower mod only left out of its own copy goes with them.
    #[test]
    fn a_change_that_lost_in_its_own_pack_counts_for_the_other_packs() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        let (x0, x2) = (b"\0Old.module\0".as_slice(), b"\0New.module\0".as_slice());
        let mut rom = MemRom::default();
        for rel in [a, b] {
            rom.game.insert(rel.into(), sarc::build(&[("x", x0), ("y", b"Y0")]).unwrap());
        }
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X1"), ("y", b"Y1")]).unwrap());
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (a, 2, "/mods/2/A.pack.zs")];
        let new = ("AI/New.module.ainb", b"".as_slice());
        rom.put("/mods/2/A.pack.zs", &sarc::build(&[("x", x2), ("y", b"Y0"), new]).unwrap());
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[a, b], &name);
        let of_a = served[0].as_ref().unwrap();
        assert_eq!([sarc::find(of_a, b"x").unwrap(), sarc::find(of_a, b"y").unwrap()], [[x2], [b"Y1"]]);
        assert_eq!(served[1], None, "not mod1's y without its x");
        rom.put("/mods/2/A.pack.zs", &sarc::build(&[("y", b"Y0")]).unwrap());
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[b], &name);
        let of_b = served[0].as_ref().unwrap();
        assert_eq!([sarc::find(of_b, b"x").unwrap(), sarc::find(of_b, b"y").unwrap()], [[b"X1"], [b"Y1"]]);
    }

    /// A mod with a pack that cannot be read gives none of its changes: what that pack changes is not known. A mod whose
    /// copy is not served, since the copies cannot be made one, puts nothing of its in the pack.
    #[test]
    fn a_copy_that_cannot_be_read_or_made_one_leaves_the_packs_as_they_are() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        let mut rom = MemRom::default();
        for (rel, own) in [(a, "own A"), (b, "own B"), (c, "own C")] {
            rom.game.insert(rel.into(), sarc::build(&[(own, b"0"), ("x", b"X0"), ("z", b"Z0")]).unwrap());
        }
        rom.put("/mods/1/C.pack.zs", &sarc::build(&[("own C", b"0"), ("x", b"X0"), ("z", b"Z1")]).unwrap());
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (c, 1, "/mods/1/C.pack.zs")];
        for not_a_pack in [false, true] {
            host_sys::fake::reset();
            if not_a_pack {
                rom.put("/mods/1/A.pack.zs", b"not a pack");
            }
            assert_eq!(run_out(&rom, &Parts::default(), &copies, &[a, b, c], &name).1, [None, None, None]);
            let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
            let of_c = format!("mods: {c}: mod1's changes inside it are not put into ");
            assert!(lines.iter().any(|l| l.starts_with(&of_c) && l.contains(a)), "{lines:#?}");
        }
        // (mod1's copy of A read, but with another hash key than the game's)
        let mut of_a = sarc::build(&[("own A", b"A1"), ("x", b"X1"), ("z", b"Z0")]).unwrap();
        of_a[0x1C] ^= 1;
        rom.put("/mods/1/A.pack.zs", &of_a);
        rom.put("/mods/2/A.pack.zs", &sarc::build(&[("own A", b"A2"), ("x", b"X0"), ("z", b"Z0")]).unwrap());
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (a, 2, "/mods/2/A.pack.zs")];
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[a, b], &name);
        assert_eq!(served[0], None, "mod2's as it has it");
        assert_eq!(sarc::find(served[1].as_ref().unwrap(), b"x").unwrap(), [b"X1"]);
    }

    /// A mod's changes go into a pack made of its copy and a lower mod's, as into any other. So do they where they lost a
    /// member to a lower mod whose own pack it is, though that mod's other changes stay out of it.
    #[test]
    fn a_mods_changes_go_into_a_pack_it_shares_with_a_lower_mod() {
        let [a, c, d] = ["A", "C", "D"].map(|p| format!("Pack/Actor/{p}.pack.zs"));
        let mut rom = MemRom::default();
        let game = [("w", b"\0".as_slice()), ("x", b"X0"), ("y", b"Y0"), ("z", b"Z0")];
        for rel in [&a, &c, &d] {
            rom.game.insert(rel.clone(), sarc::build(&game).unwrap());
        }
        let with = |changes: &[(&str, &'static [u8])]| {
            let of = |m: &str| changes.iter().find(|c| c.0 == m).map(|c| c.1);
            sarc::build(&game.map(|(m, was)| (m, of(m).unwrap_or(was)))).unwrap()
        };
        rom.put("/mods/1/A.pack.zs", &with(&[("y", b"Y1")]));
        rom.put("/mods/1/C.pack.zs", &with(&[("z", b"Z1")]));
        rom.put("/mods/2/A.pack.zs", &with(&[("x", b"X2")]));
        let copies = [(a.as_str(), 1, "/mods/1/A.pack.zs"), (&c, 1, "/mods/1/C.pack.zs"), (&a, 2, "/mods/2/A.pack.zs")];
        let has = |pack: &Option<Vec<u8>>| {
            ["x", "y", "z"].map(|m| sarc::find(pack.as_ref().unwrap(), m.as_bytes()).unwrap()[0].to_vec())
        };
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[&a], &name);
        assert_eq!(has(&served[0]), [b"X2", b"Y1", b"Z1"]);
        // (mod2's D changes w to name a file A lacks: w stays out of A, whose x is mod2's all the same)
        rom.put("/mods/1/C.pack.zs", &with(&[("x", b"X1"), ("z", b"Z1")]));
        let far = [("w", b"\0Far\0".as_slice()), game[1], game[2], game[3], ("Param/Far.bgyml", b"")];
        rom.put("/mods/2/D.pack.zs", &sarc::build(&far).unwrap());
        let copies = [(c.as_str(), 1, "/mods/1/C.pack.zs"), (&a, 2, "/mods/2/A.pack.zs"), (&d, 2, "/mods/2/D.pack.zs")];
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[&a], &name);
        assert_eq!(has(&served[0]), [b"X2", b"Y0", b"Z1"]);
        assert_eq!(sarc::find(served[0].as_ref().unwrap(), b"w").unwrap(), [b"\0"]);
    }

    /// A file a mod's own pack has already, which names one the pack lacks, keeps none of the mod's other changes out.
    #[test]
    fn what_a_mods_own_pack_lacks_keeps_no_other_change_out_of_it() {
        let [a, c, e] = ["A", "C", "E"].map(|p| format!("Pack/Actor/{p}.pack.zs"));
        let mut rom = MemRom::default();
        for rel in [&a, &c] {
            rom.game.insert(rel.clone(), sarc::build(&[("x", b"\0"), ("z", b"Z0")]).unwrap());
        }
        rom.game.insert(e, sarc::build(&[("Param/Far.bgyml", b"")]).unwrap());
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"\0Far\0"), ("z", b"Z0")]).unwrap());
        rom.put("/mods/1/C.pack.zs", &sarc::build(&[("x", b"\0Far\0"), ("z", b"Z1")]).unwrap());
        let copies = [(a.as_str(), 1, "/mods/1/A.pack.zs"), (c.as_str(), 1, "/mods/1/C.pack.zs")];
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[&a, &c], &name);
        assert_eq!(sarc::find(served[0].as_ref().unwrap(), b"z").unwrap(), [b"Z1"]);
        assert_eq!(served[1], None);
    }

    /// One mod's packs that change a member in two ways are each served as the mod has them: a change of another member
    /// that one of them has goes into no other of them.
    #[test]
    fn a_mods_packs_that_differ_in_one_member_get_none_of_each_others_changes() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        host_sys::fake::reset();
        let mut rom = MemRom::default();
        for rel in [a, b, c] {
            rom.game.insert(rel.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0")]).unwrap());
        }
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X1"), ("y", b"Y1")]).unwrap());
        rom.put("/mods/1/C.pack.zs", &sarc::build(&[("x", b"X0"), ("y", b"Y2")]).unwrap());
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (c, 1, "/mods/1/C.pack.zs")];
        assert_eq!(run_out(&rom, &Parts::default(), &copies, &[a, b, c], &name).1, [None, None, None]);
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        let want =
            format!("mods: {a}: mod1's changes inside it are not put into 2 packs that lack, or cannot take, y: x, y");
        assert!(lines.contains(&want), "{lines:#?}");
        // (a mod above whose change of y is not in them: nor the rest of its, and in A alone where mod1's x is)
        rom.game.insert("Pack/Actor/D.pack.zs".into(), sarc::build(&[("y", b"Y0"), ("z", b"Z0")]).unwrap());
        rom.put("/mods/0/D.pack.zs", &sarc::build(&[("y", b"Y9"), ("z", b"Z9")]).unwrap());
        rom.game.insert(b.into(), sarc::build(&[("y", b"Y0"), ("z", b"Z0")]).unwrap());
        let more = [copies[0], copies[1], ("Pack/Actor/D.pack.zs", 0, "/mods/0/D.pack.zs")];
        assert_eq!(run_out(&rom, &Parts::default(), &more, &[a, b, c], &name).1, [None, None, None]);
    }

    /// A pack an IPS patch is applied to, a mod's or the game's, keeps what it has: no other mod's change goes over the
    /// patch's, and the patch's goes into no other pack. What the mod's own copy of the pack changes does.
    #[test]
    fn a_pack_an_ips_patch_is_applied_to_takes_no_change() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        for (whole, ips) in [(true, 3), (true, 0), (false, 3)] {
            host_sys::fake::reset();
            let mut rom = MemRom::default();
            for rel in [a, b, c] {
                rom.game.insert(rel.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0"), ("z", b"Z0")]).unwrap());
            }
            let y: &[u8] = if whole { b"Y1" } else { b"Y0" };
            let of_a = sarc::build(&[("x", b"X0"), ("y", y), ("z", b"Z0")]).unwrap();
            let at = of_a.windows(2).position(|w| w == b"X0").unwrap();
            let bytes = [b"PATCH\0", &[(at >> 8) as u8, at as u8][..], b"\0\x02X3EOF"].concat();
            rom.put("/mods/1/A.pack.zs", &of_a);
            rom.put("/mods/2/B.pack.zs", &sarc::build(&[("x", b"X0"), ("y", b"Y0"), ("z", b"Z2")]).unwrap());
            let copies = [(b, 2, "/mods/2/B.pack.zs"), (a, 1, "/mods/1/A.pack.zs")];
            let parts = Parts { ext: vec![ext(&rom, ips, a, ExtKind::Ips, &bytes)], ..Parts::default() };
            let (_, served) = run_out(&rom, &parts, &copies[..1 + usize::from(whole)], &[a, b, c], &name);
            let has = |pack: &Option<Vec<u8>>| {
                ["x", "y", "z"].map(|m| sarc::find(pack.as_ref().unwrap(), m.as_bytes()).unwrap()[0].to_vec())
            };
            assert_eq!(has(&served[0]), [b"X3", y, b"Z0"], "whole {whole}, ips {ips}: as patched");
            assert_eq!(has(&served[2]), [b"X0", y, b"Z2"], "whole {whole}, ips {ips}: mod1's and mod2's");
            assert_eq!(served[1].as_ref().map(|_| has(&served[1])[1].clone()), whole.then(|| y.to_vec()));
            let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
            let takes =
                format!("mods: {b}: mod2's changes inside it are not put into 1 packs that lack, or cannot take, z: z");
            assert!(lines.contains(&takes), "{lines:#?}");
        }
    }

    /// A mod's own pack that has the member as the game has it gets the change of its other pack too, and each pack is
    /// read from the game once though it both gives and takes.
    #[test]
    fn a_mods_own_pack_with_the_games_copy_gets_its_other_packs_change() {
        let (a, b) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs");
        let mut rom = MemRom::default();
        for pack in [a, b] {
            rom.game.insert(pack.into(), sarc::build(&[("x", b"X0"), ("y", b"Y0")]).unwrap());
        }
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("x", b"X1"), ("y", b"Y0")]).unwrap());
        rom.put("/mods/1/B.pack.zs", &sarc::build(&[("x", b"X0"), ("y", b"Y1")]).unwrap());
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (b, 1, "/mods/1/B.pack.zs")];
        run_out(&rom, &Parts::default(), &copies, &[], &name);
        rom.game_reads.set(0);
        let (_, served) = run_out(&rom, &Parts::default(), &copies, &[a, b], &name);
        assert_eq!(rom.game_reads.get(), 2);
        for pack in &served {
            let pack = pack.as_ref().unwrap();
            assert_eq!(sarc::find(pack, b"x").unwrap(), [&b"X1"[..]]);
            assert_eq!(sarc::find(pack, b"y").unwrap(), [&b"Y1"[..]]);
        }
    }

    /// Two mods' packs with the same change of a member, and a mod between them with another: the lowest one's is in
    /// every pack, the upper one's own too.
    #[test]
    fn a_change_two_mods_share_beats_a_mod_between_them_in_every_pack() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        let rom = sharing(&[a, b, c]);
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("own A", b"A"), ("x", b"X1")]).unwrap());
        rom.put("/mods/3/B.pack.zs", &sarc::build(&[("own B", b"B"), ("x", b"X1")]).unwrap());
        rom.put("/mods/2/romfs/Pack/Actor/C.pack.zs/x", b"X2");
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (b, 3, "/mods/3/B.pack.zs")];
        let parts = Parts { members: vec![member_file(2, c, "x")], ..Parts::default() };
        host_sys::fake::reset();
        let (_, served) = run_out(&rom, &parts, &copies, &[a, b, c], &name);
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        assert!(!lines.iter().any(|l| l.contains("changed by both")), "one change, no conflict: {lines:#?}");
        let want = format!(
            "mods: {b}: mod3's changes inside it are put into the other packs that have the same files (1 files, 1 packs): x"
        );
        assert!(lines.contains(&want), "C alone, A has the same: {lines:#?}");
        assert_eq!(served[..2], [None, None], "each as its mod has it, which is the same");
        assert_eq!(sarc::find(served[2].as_ref().unwrap(), b"x").unwrap(), [&b"X1"[..]]);
    }

    /// A mod whose change of a member lost to a mod lower in the list is named in the log: to another whole pack, to a
    /// member file, or to the member file alone when both lost to it.
    #[test]
    fn a_whole_packs_change_that_loses_is_said() {
        let (a, b, c) = ("Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs", "Pack/Actor/C.pack.zs");
        let lines = || host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect::<Vec<String>>();
        let mut rom = sharing(&[a, b, c]);
        rom.put("/mods/1/A.pack.zs", &sarc::build(&[("own A", b"A"), ("x", b"X1")]).unwrap());
        rom.put("/mods/2/B.pack.zs", &sarc::build(&[("own B", b"B"), ("x", b"X2")]).unwrap());
        rom.put("/mods/2/romfs/Pack/Actor/B.pack.zs/x", b"X2");
        let copies = [(a, 1, "/mods/1/A.pack.zs"), (b, 2, "/mods/2/B.pack.zs")];
        host_sys::fake::reset();
        run_out(&rom, &Parts::default(), &copies, &[], &name);
        let want =
            format!("mods: x is changed by both mod1 (in {a}) and mod2 (in {b}): mod2's is used (lower in the list)");
        assert!(lines().contains(&want), "{:#?}", lines());
        host_sys::fake::reset();
        let parts = Parts { members: vec![member_file(2, b, "x")], ..Parts::default() };
        run_out(&rom, &parts, &copies[..1], &[], &name);
        let lost = |m: &str, pack: &str, low: &str| {
            format!(
                "mods: {pack}: {m}'s changes inside it are not used: {low} (lower in the list) puts its own in (1 files): x"
            )
        };
        assert!(lines().contains(&lost("mod1", a, "mod2")), "{:#?}", lines());
        assert!(!lines().iter().any(|l| l.contains("are put into")), "{:#?}", lines());
        // (mod1's own packs are all that have it)
        host_sys::fake::reset();
        let all = sharing(&[a, b]);
        for pack in ["A", "B"] {
            all.put(
                &format!("/mods/1/{pack}.pack.zs"),
                &sarc::build(&[(format!("own {pack}").as_str(), pack.as_bytes()), ("x", b"X1")]).unwrap(),
            );
        }
        all.put("/mods/2/romfs/Pack/Actor/B.pack.zs/x", b"X2");
        run_out(&all, &parts, &[copies[0], (b, 1, "/mods/1/B.pack.zs")], &[], &name);
        assert!([a, b].iter().all(|pack| lines().contains(&lost("mod1", pack, "mod2"))), "{:#?}", lines());
        // (mod3's member file below both packs)
        host_sys::fake::reset();
        rom.put("/mods/3/romfs/Pack/Actor/C.pack.zs/x", b"X3");
        let parts = Parts { members: vec![member_file(3, c, "x")], ..Parts::default() };
        run_out(&rom, &parts, &copies, &[], &name);
        assert!(lines().contains(&lost("mod1", a, "mod3")), "{:#?}", lines());
        assert!(lines().contains(&lost("mod2", b, "mod3")), "{:#?}", lines());
        assert!(!lines().iter().any(|l| l.contains("changed by both")), "mod2's is used nowhere: {:#?}", lines());
        // (mod3's packs differ, and mod2's member file takes mod1's pack alone)
        host_sys::fake::reset();
        rom.put("/mods/1/C.pack.zs", &sarc::build(&[("own C", b"C"), ("x", b"X9")]).unwrap());
        rom.put("/mods/2/romfs/Pack/Actor/C.pack.zs/x", b"X2, a file");
        let parts = Parts { members: vec![member_file(2, c, "x")], ..Parts::default() };
        let differ = [(a, 3, "/mods/1/A.pack.zs"), (b, 3, "/mods/2/B.pack.zs"), (c, 1, "/mods/1/C.pack.zs")];
        run_out(&rom, &parts, &differ, &[], &name);
        assert!(lines().contains(&lost("mod1", c, "mod2")), "{:#?}", lines());
        assert!(lines().iter().any(|l| l.contains("mod3 changes x one way")), "{:#?}", lines());
        // (a mod's own member file is what it means in all of them)
        host_sys::fake::reset();
        let own = [(a, 2, "/mods/1/A.pack.zs"), (b, 2, "/mods/2/B.pack.zs")];
        run_out(&rom, &parts, &own[..1], &[], &name);
        run_out(&rom, &parts, &own, &[], &name);
        let said = ["are put into", "are not used", "one way", "changed by both"];
        assert!(!lines().iter().any(|l| said.iter().any(|s| l.contains(s))), "{:#?}", lines());
        // (mod3's whole pack, of another x of the game's, settles nothing between them)
        host_sys::fake::reset();
        let (d, e) = ("Pack/Actor/D.pack.zs", "Pack/Actor/E.pack.zs");
        for pack in [d, e] {
            rom.game.insert(pack.into(), sarc::build(&[("x", b"another X")]).unwrap());
        }
        rom.put("/mods/3/D.pack.zs", &sarc::build(&[("x", b"X3")]).unwrap());
        run_out(&rom, &Parts::default(), &[copies[0], copies[1], (d, 3, "/mods/3/D.pack.zs")], &[], &name);
        assert!(lines().contains(&want), "{:#?}", lines());
    }

    /// A mod of many packs: a change no other pack has costs one read of the game's pack a start and puts nothing, and
    /// what is said of the others leaves the log's lines to the other mods.
    #[test]
    fn a_mod_of_many_whole_packs_is_read_once_and_leaves_the_log_to_the_others() {
        let rels: Vec<String> = (0..40).map(|i| format!("Pack/Actor/P{i:02}.pack.zs")).collect();
        let hosts: Vec<String> = (0..40).map(|i| format!("/mods/1/P{i:02}.pack.zs")).collect();
        let copies: Vec<(&str, usize, &str)> =
            rels.iter().zip(&hosts).map(|(rel, host)| (rel.as_str(), 1, host.as_str())).collect();
        // (each pack's own member changed, then a member each has with one more pack)
        for shared in [false, true] {
            let mut rom = MemRom::default();
            for (i, (rel, host)) in rels.iter().zip(&hosts).enumerate() {
                let own = format!("own{i}");
                rom.game.insert(rel.clone(), sarc::build(&[(&own, b"0")]).unwrap());
                rom.put(host, &sarc::build(&[(&own, b"1")]).unwrap());
                if shared {
                    rom.game.insert(format!("Pack/Actor/Q{i:02}.pack.zs"), sarc::build(&[(&own, b"0")]).unwrap());
                }
            }
            rom.put("/mods/2/romfs/Pack/Actor/None.pack.zs/none", b"-");
            let parts = Parts { members: vec![member_file(2, "Pack/Actor/None.pack.zs", "none")], ..Parts::default() };
            run_out(&rom, &parts, &copies, &[], &name);
            rom.game_reads.set(0);
            host_sys::fake::reset();
            let (out, served) = run_out(&rom, &parts, &copies, &["Pack/Actor/Q00.pack.zs"], &name);
            assert_eq!(served[0].is_some(), shared);
            assert_eq!(out.served, if shared { 40 } else { 0 });
            assert_eq!(rom.game_reads.get(), if shared { 80 } else { 40 }, "one read of each pack");
            let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
            assert!(lines.iter().any(|l| l.contains("/none goes nowhere")), "{lines:#?}");
            let more = "mods: and 30 more lines of what whole packs change in other packs".to_owned();
            assert_eq!(lines.contains(&more), shared, "{lines:#?}");
            // (a change that lost is said before them, though its pack is the last)
            host_sys::fake::reset();
            rom.put("/mods/2/romfs/Pack/Actor/P39.pack.zs/own39", b"2");
            let parts = Parts { members: vec![member_file(2, &rels[39], "own39")], ..Parts::default() };
            run_out(&rom, &parts, &copies, &[], &name);
            let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
            let at = |what: &str| lines.iter().position(|l| l.contains(what));
            assert_eq!(at("P39.pack.zs: mod1's changes inside it are not used").is_some(), shared, "{lines:#?}");
            assert!(at("are not used") <= at("are put into"), "{lines:#?}");
        }
    }

    #[test]
    fn a_translation_patch_changes_the_served_text_archive() {
        let mals = "Mals/USen.Product.1.sarc.zs";
        let mut m = Msbt::new(Encoding::Utf16);
        m.set("Boots_Name", "Iron Boots", Tags::game()).unwrap();
        m.set("Boots_Caption", "Heavy.", Tags::game()).unwrap();
        let mut rom = MemRom::default();
        rom.game.insert(mals.into(), sarc::build(&[("ActorMsg/Item.msbt", &m.write().unwrap())]).unwrap());
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/fr.json",
            r#"{"target": "Mals/USen.Product.1.sarc.zs", "file": "ActorMsg/Item.msbt", "texts": [{"op": "set", "label": "Boots_Name", "text": "Bottes de fer"}]}"#,
        );
        let served = run(&rom, &parts, &[], &[mals]);
        let arc = served[0].as_ref().expect("the archive is made");
        let file = Msbt::read(sarc::find(arc, b"ActorMsg/Item.msbt").unwrap()[0]).unwrap();
        let text =
            |label: &[u8]| crate::text::tags::tagged_text(&file.get(label).unwrap().text, file.encoding, Tags::game());
        assert_eq!(text(b"Boots_Name"), "Bottes de fer");
        assert_eq!(text(b"Boots_Caption"), "Heavy.", "the labels it does not name are the game's");
    }

    #[test]
    fn a_made_replace_patch_changes_only_the_labels_the_archive_has() {
        // (a mod's game language's texts, api::loader::language: a patch file's text made in memory, "replace": true; a
        // mod lower in the list still wins a label)
        let mals = "Mals/USen.Product.1.sarc.zs";
        let mut m = Msbt::new(Encoding::Utf16);
        m.set("Boots_Name", "Iron Boots", Tags::game()).unwrap();
        m.set("Boots_Caption", "Heavy.", Tags::game()).unwrap();
        let mut rom = MemRom::default();
        rom.game.insert(mals.into(), sarc::build(&[("ActorMsg/Item.msbt", &m.write().unwrap())]).unwrap());
        let mut parts = Parts::default();
        parts.patches.push(PatchFile {
            layer: 1,
            name: "languages/en-US-x-retold/ActorMsg/Item.msbt.json#0".to_owned(),
            host: "/mods/1/languages/en-US-x-retold/ActorMsg/Item.msbt.json".into(),
            text: Some(
                br#"{"target": "Mals/USen.Product.1.sarc.zs", "file": "ActorMsg/Item.msbt", "replace": true, "texts": [
                    {"op": "set", "label": "Boots_Name", "text": "Boots of Iron"},
                    {"op": "set", "label": "Boots_Caption", "text": "Very heavy."},
                    {"op": "set", "label": "Typo_Name", "text": "never added"}]}"#
                    .to_vec(),
            ),
        });
        patch(
            &rom,
            &mut parts,
            2,
            "patches/caption.json",
            r#"{"target": "Mals/USen.Product.1.sarc.zs", "file": "ActorMsg/Item.msbt", "texts": [{"op": "set", "label": "Boots_Caption", "text": "Lower wins."}]}"#,
        );
        let served = run(&rom, &parts, &[], &[mals]);
        let arc = served[0].as_ref().expect("the archive is made");
        let file = Msbt::read(sarc::find(arc, b"ActorMsg/Item.msbt").unwrap()[0]).unwrap();
        let text =
            |label: &[u8]| crate::text::tags::tagged_text(&file.get(label).unwrap().text, file.encoding, Tags::game());
        assert_eq!(text(b"Boots_Name"), "Boots of Iron");
        assert_eq!(text(b"Boots_Caption"), "Lower wins.");
        assert!(file.get(b"Typo_Name").is_none(), "a label the file has not is not added");
    }

    #[test]
    fn two_mods_links_patches_give_a_set_their_sounds_in_turn_and_a_byml_file_takes_none() {
        use crate::xlink::tests::{C, U, link, made_up, shadow};
        let target = "SLink2/slink2.Product.1.bslnk.zs";
        let lists = "Sound/ResourceListPack/BarslistPack.Product.1.byml.zs";
        let third = U { name: "Third", calls: vec![C("Swim", None, -1)], ..U::default() };
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow(), third]));
        rom.game.insert("Param/A.bgyml".into(), byml(&[("Life", Node::Int(3))]));
        let strings = |names: &[&str]| Node::Array(names.iter().map(|n| Node::string(n)).collect());
        let set = |bars: &[&str], choices: &[&str]| {
            let mut d = Dict::new();
            d.insert("Bars", strings(bars));
            if !choices.is_empty() {
                d.insert("ChoiceAsset", strings(choices));
            }
            Node::Dict(d)
        };
        let mut table = Dict::new();
        table.insert("Hero", set(&["Player.bars", "Hero.bars"], &["Hero_Step.casset.byml"]));
        table.insert("Shadow", set(&["Enemy.bars", "Shadow.bars"], &["Shadow_Flip.casset.byml"]));
        table.insert("Third", set(&["Enemy.bars", "Third.bars"], &[]));
        rom.game.insert(lists.into(), byml(&[("BarslistTable", Node::Dict(table))]));
        let mut parts = Parts::default();
        // (with the first: a set with no line of its own, and a used set with none)
        let more = r#", {"op": "fallback", "user": "Lonely", "use": "Shadow"}, {"op": "fallback", "user": "Hero", "use": "Nameless"}"#;
        for (layer, set, more) in [(1, "Shadow", more), (2, "Third", "")] {
            let text = format!(
                r#"{{"target": "{lists}", "links": [{{"op": "fallback", "user": "Hero", "use": "{set}"}}{more}]}}"#
            );
            patch(&rom, &mut parts, layer, &format!("patches/{set}_lists.json"), &text);
        }
        patch(
            &rom,
            &mut parts,
            1,
            "patches/shadow.json",
            r#"{"target": "SLink2/slink2.Product.1.bslnk.zs", "links": [
                {"op": "fallback", "user": "Hero", "use": "Shadow", "own": "none", "keep": ["Climb"],
                 "skip": ["Laugh"]}]}"#,
        );
        patch(
            &rom,
            &mut parts,
            2,
            "patches/third.json",
            r#"{"target": "SLink2/slink2.Product.1.bslnk.zs", "links": [
                {"op": "fallback", "user": "Hero", "use": "Third"}]}"#,
        );
        patch(
            &rom,
            &mut parts,
            2,
            "patches/wrong.json",
            r#"{"target": "Param/A.bgyml", "links": [{"op": "fallback", "user": "Hero", "use": "Third"}]}"#,
        );
        let served = run(&rom, &parts, &[], &[target, "Param/A.bgyml", lists]);
        let links = served[0].as_ref().expect("the sound links are made");
        // (the first op's options reach the merge: its links as `fallback` makes them with those, not the default)
        let opts = crate::patch::OwnSounds {
            own: crate::patch::Own::None,
            keep: vec!["Climb".into()],
            skip: vec!["Laugh".into()],
            ..crate::patch::OwnSounds::default()
        };
        let first = crate::xlink::fallback(&rom.game[target], "Hero", "Shadow", &opts).unwrap();
        let plain = crate::xlink::fallback(&rom.game[target], "Hero", "Shadow", &crate::patch::OwnSounds::default());
        assert_ne!(Some(&first), plain.as_ref().ok(), "the options make other links than the default");
        let want = crate::xlink::fallback(&first, "Hero", "Third", &crate::patch::OwnSounds::default()).unwrap();
        assert_eq!(links, &want, "the second mod's fallback on what the first made");
        assert!(served[1].is_none(), "a links patch applies to no parameter file");
        let table = field(served[2].as_ref().expect("the sound lists are made"), "BarslistTable");
        let hero = table.get("Hero").cloned();
        assert_eq!(
            hero,
            Some(set(
                &["Player.bars", "Hero.bars", "Enemy.bars", "Shadow.bars", "Third.bars"],
                &["Hero_Step.casset.byml", "Shadow_Flip.casset.byml"]
            )),
            "the set loads both sets' archives, each once, its own first"
        );
        assert_eq!(
            table.get("Lonely").cloned(),
            Some(set(&["Enemy.bars", "Shadow.bars"], &["Shadow_Flip.casset.byml"])),
            "a set with no line of its own loads the archives of the set it uses"
        );
        assert!(table.get("Nameless").is_none(), "a used set with no line is not made one");
    }

    thread_local! {
        /// How many times a links op was judged by the sound lists on this thread ([`SoundLists::holds`]).
        pub(super) static JUDGED: Cell<usize> = const { Cell::new(0) };
    }

    /// The same links op again and again, between two others: judged by the lists once, and again only once they have
    /// changed. The links are the ones the ops make one by one.
    #[test]
    fn a_links_op_given_again_is_not_judged_again() {
        use crate::xlink::tests::{C, U, link, made_up, shadow};
        let target = "SLink2/slink2.Product.1.bslnk.zs";
        let lists = "Sound/ResourceListPack/BarslistPack.Product.1.byml.zs";
        let third = U { name: "Third", calls: vec![C("Swim", None, -1)], ..U::default() };
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow(), third]));
        let mut table = Dict::new();
        for n in ["Hero", "Shadow", "Third"] {
            let mut d = Dict::new();
            d.insert("Bars", Node::Array(vec![Node::string(&format!("{n}.bars"))]));
            table.insert(n, Node::Dict(d));
        }
        rom.game.insert(lists.into(), byml(&[("BarslistTable", Node::Dict(table))]));
        let op = |set: &str| format!(r#"{{"op": "fallback", "user": "Hero", "use": "{set}"}}"#);
        let mut ops = vec![op("Shadow"); 20];
        ops.push(op("Third"));
        ops.extend(vec![op("Shadow"); 20]);
        let mut parts = Parts::default();
        for (file, target) in [("patches/lists.json", lists), ("patches/links.json", target)] {
            patch(&rom, &mut parts, 1, file, &format!(r#"{{"target": "{target}", "links": [{}]}}"#, ops.join(",")));
        }
        JUDGED.set(0);
        let served = run(&rom, &parts, &[], &[target]);
        let mut want = rom.game[target].clone();
        for set in std::iter::repeat_n("Shadow", 20).chain(["Third"]).chain(std::iter::repeat_n("Shadow", 20)) {
            want = crate::xlink::fallback(&want, "Hero", set, &crate::patch::OwnSounds::default()).unwrap();
        }
        assert_eq!(served[0].as_ref(), Some(&want), "every op applied, in order");
        assert_eq!(JUDGED.get(), 3, "judged for 41 ops");
    }

    #[test]
    fn a_links_op_applies_to_the_sound_links_only_where_it_applied_to_the_sound_lists() {
        use crate::xlink::tests::{link, made_up, shadow};
        let target = "SLink2/slink2.Product.1.bslnk.zs";
        let lists = "Sound/ResourceListPack/BarslistPack.Product.1.byml.zs";
        let table = |names: &[&str]| {
            let mut t = Dict::new();
            for n in names {
                let mut d = Dict::new();
                d.insert("Bars", Node::Array(vec![Node::string(&format!("{n}.bars"))]));
                t.insert(*n, Node::Dict(d));
            }
            byml(&[("BarslistTable", Node::Dict(t))])
        };
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow()]));
        rom.game.insert(lists.into(), table(&["Hero", "Shadow"]));
        let mut parts = Parts::default();
        let op = r#"[{"op": "fallback", "user": "Hero", "use": "Shadow"}]"#;
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{lists}", "links": {op}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {op}}}"#));
        // (both halves apply)
        let served = run(&rom, &parts, &[], &[target, lists]);
        assert!(served[0].is_some() && served[1].is_some(), "both halves");
        // (a mod lower in the list serves the sound lists whole: the lists' half is not used, nor the links')
        rom.put("/mods/2/romfs/lists.byml", &table(&["Hero", "Shadow"]));
        let served = run(&rom, &parts, &[(lists, 2, "/mods/2/romfs/lists.byml")], &[target, lists]);
        assert_eq!((served[0].is_some(), served[1].is_some()), (false, false), "neither half");
        // (a links patch of the sound links alone: refused, no half in the lists)
        let mut alone = Parts::default();
        patch(&rom, &mut alone, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {op}}}"#));
        assert_eq!(run(&rom, &alone, &[], &[target])[0], None, "no lists half: the links' not applied");
        // (an op that fails in the sound lists (Hero's line is no set of lists) while another applies: the links take
        // the other alone)
        let third = || crate::xlink::tests::U { name: "Third", ..shadow() };
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow(), third()]));
        let mut t = Dict::new();
        t.insert("Hero", Node::string("Hero.bars"));
        for n in ["Shadow", "Third"] {
            let mut d = Dict::new();
            d.insert("Bars", Node::Array(vec![Node::string(&format!("{n}.bars"))]));
            t.insert(n, Node::Dict(d));
        }
        rom.game.insert(lists.into(), byml(&[("BarslistTable", Node::Dict(t))]));
        let ops = r#"[{"op": "fallback", "user": "Hero", "use": "Shadow"},
                      {"op": "fallback", "user": "Shadow", "use": "Third"}]"#;
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{lists}", "links": {ops}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {ops}}}"#));
        let served = run(&rom, &parts, &[], &[target]);
        let want =
            crate::xlink::fallback(&rom.game[target], "Shadow", "Third", &crate::patch::OwnSounds::default()).unwrap();
        assert_eq!(served[0].as_deref(), Some(&want[..]), "Shadow's op alone");
    }

    #[test]
    fn a_links_op_waits_for_the_sound_lists_to_be_served_as_a_file_of_their_own() {
        use crate::xlink::tests::{link, made_up, shadow};
        let target = "SLink2/slink2.Product.1.bslnk.zs";
        let mut d = Dict::new();
        for n in ["Hero", "Shadow"] {
            let mut l = Dict::new();
            l.insert("Bars", Node::Array(vec![Node::string(&format!("{n}.bars"))]));
            d.insert(n, Node::Dict(l));
        }
        let table = byml(&[("BarslistTable", Node::Dict(d))]);
        let op = r#"[{"op": "fallback", "user": "Hero", "use": "Shadow"}]"#;
        // (the made sound lists cannot be written to the cache: the game's are served, and the links op not applied)
        let lists = "Sound/ResourceListPack/BarslistPack.Product.1.byml.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow()]));
        rom.game.insert(lists.into(), table.clone());
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{lists}", "links": {op}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {op}}}"#));
        rom.fail_write.set(true);
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert!([target, lists].iter().all(|t| b.find(&layers::key(t)).is_none_or(|e| e.made().is_none())));
        assert_eq!(out.counts[&1].patch_failed, 1, "the links op refused, not only its file unwritten");
        // (the sound lists a member of a pack: put in by the packs' writing, after the links, so the links op waits)
        let member = "Sound/Lists.byml";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow()]));
        rom.game.insert("Pack/Sound.pack.zs".into(), sarc::build(&[(member, &table)]).unwrap());
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{member}", "links": {op}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {op}}}"#));
        let served = run(&rom, &parts, &[], &[target, "Pack/Sound.pack.zs"]);
        assert_eq!(served[0], None, "a member's lists: the links op not applied");
        let pack = served[1].as_deref().expect("the lists member put in");
        let members = sarc::Archive::read(pack).unwrap().members();
        let put = members.iter().find(|m| m.name == member.as_bytes()).unwrap();
        let doc = Document::read(put.data).unwrap();
        let needs = crate::patch::sound_list_needs(&doc, "Shadow").unwrap();
        assert!(crate::patch::sound_list_holds(&doc, "Hero", needs), "the member patched");
        // (a mod lower in the list takes Hero's list away again in the same lists file: the links op not applied)
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow()]));
        rom.game.insert(lists.into(), table.clone());
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{lists}", "links": {op}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {op}}}"#));
        let off = r#"[{"op": "remove", "path": "BarslistTable/Hero/Bars"}]"#;
        patch(&rom, &mut parts, 2, "patches/off.json", &format!(r#"{{"target": "{lists}", "ops": {off}}}"#));
        let served = run(&rom, &parts, &[], &[target, lists]);
        assert!(served[1].is_some(), "the lists patched");
        assert_eq!(served[0], None, "the names taken away again: the links op not applied");
        // (the sound lists of another game version: they count for that version's sound links alone)
        let other = "Sound/ResourceListPack/BarslistPack.Product.2.byml.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow()]));
        rom.game.insert(other.into(), table);
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{other}", "links": {op}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {op}}}"#));
        let served = run(&rom, &parts, &[], &[target, other]);
        assert_eq!((served[0].is_some(), served[1].is_some()), (false, true), "Product.2's lists, Product.1's links");
    }

    #[test]
    fn only_the_games_sound_lists_let_a_links_op_apply_each_op_by_what_it_needed_then() {
        use crate::xlink::tests::{U, link, made_up, shadow};
        let target = "SLink2/slink2.Product.1.bslnk.zs";
        let lists = "Sound/ResourceListPack/BarslistPack.Product.1.byml.zs";
        let table = |names: &[&str]| {
            let mut t = Dict::new();
            for n in names {
                let mut d = Dict::new();
                d.insert("Bars", Node::Array(vec![Node::string(&format!("{n}.bars"))]));
                t.insert(*n, Node::Dict(d));
            }
            byml(&[("BarslistTable", Node::Dict(t))])
        };
        let third = || U { name: "Third", ..shadow() };
        // (a copy of the lists, of the same version, at another path: patched, but no leave for the links)
        let copy = "Mods/BarslistPack.Product.1.byml.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow()]));
        rom.game.insert(lists.into(), table(&["Hero", "Shadow"]));
        rom.game.insert(copy.into(), table(&["Hero", "Shadow"]));
        let op = r#"[{"op": "fallback", "user": "Hero", "use": "Shadow"}]"#;
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "patches/copy.json", &format!(r#"{{"target": "{copy}", "links": {op}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {op}}}"#));
        let served = run(&rom, &parts, &[], &[target, copy, lists]);
        assert_eq!(served.iter().map(Option::is_some).collect::<Vec<_>>(), [false, true, false], "the copy alone");
        // (Hero takes Shadow's sounds, then a mod lower in the list gives Shadow Third's: Hero needs Shadow's as they
        // were, and both ops apply, in turn)
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow(), third()]));
        rom.game.insert(lists.into(), table(&["Hero", "Shadow", "Third"]));
        let mut parts = Parts::default();
        for (layer, (user, set)) in [(1, ("Hero", "Shadow")), (2, ("Shadow", "Third"))] {
            let op = format!(r#"[{{"op": "fallback", "user": "{user}", "use": "{set}"}}]"#);
            for (name, t) in [("lists", lists), ("links", target)] {
                patch(
                    &rom,
                    &mut parts,
                    layer,
                    &format!("patches/{name}.json"),
                    &format!(r#"{{"target": "{t}", "links": {op}}}"#),
                );
            }
        }
        let served = run(&rom, &parts, &[], &[target]);
        let hero =
            crate::xlink::fallback(&rom.game[target], "Hero", "Shadow", &crate::patch::OwnSounds::default()).unwrap();
        let want = crate::xlink::fallback(&hero, "Shadow", "Third", &crate::patch::OwnSounds::default()).unwrap();
        assert_eq!(served[0].as_deref(), Some(&want[..]), "Hero's op, then Shadow's");
        // (the same two ops, in the links in the other order: Shadow takes Third's sounds first, so Hero's op would
        // play Third's, whose archives the lists (Hero's op first) never gave Hero: Hero's op not applied)
        let mut parts = Parts::default();
        let ops = |a: (&str, &str), b: (&str, &str)| {
            format!(
                r#"[{{"op": "fallback", "user": "{}", "use": "{}"}}, {{"op": "fallback", "user": "{}", "use": "{}"}}]"#,
                a.0, a.1, b.0, b.1
            )
        };
        let (hero_op, shadow_op) = (("Hero", "Shadow"), ("Shadow", "Third"));
        let lists_ops = ops(hero_op, shadow_op);
        let links_ops = ops(shadow_op, hero_op);
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{lists}", "links": {lists_ops}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {links_ops}}}"#));
        let served = run(&rom, &parts, &[], &[target]);
        let want =
            crate::xlink::fallback(&rom.game[target], "Shadow", "Third", &crate::patch::OwnSounds::default()).unwrap();
        assert_eq!(served[0].as_deref(), Some(&want[..]), "Shadow's op alone");
        // (a links op refused leaves the lists Hero's op is judged by as they were: Shadow's op has no lists half, so
        // Hero needs Shadow's own names alone, which the lists gave it: Hero's op applied)
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow(), third()]));
        rom.game.insert(lists.into(), table(&["Hero", "Shadow", "Third"]));
        let mut parts = Parts::default();
        let lists_ops = r#"[{"op": "fallback", "user": "Hero", "use": "Shadow"}]"#;
        let links_ops = ops(shadow_op, hero_op);
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{lists}", "links": {lists_ops}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {links_ops}}}"#));
        let served = run(&rom, &parts, &[], &[target]);
        let want =
            crate::xlink::fallback(&rom.game[target], "Hero", "Shadow", &crate::patch::OwnSounds::default()).unwrap();
        assert_eq!(served[0].as_deref(), Some(&want[..]), "Shadow's op refused, Hero's applied");
        // (a links op the lists' patches have not, though the lists hold all it needs (Nameless has no line): not
        // applied)
        let nameless = || U { name: "Nameless", ..shadow() };
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), made_up(&[link(), shadow(), nameless()]));
        rom.game.insert(lists.into(), table(&["Hero", "Shadow"]));
        let mut parts = Parts::default();
        let lists_ops = r#"[{"op": "fallback", "user": "Hero", "use": "Shadow"}]"#;
        let links_ops = ops(hero_op, ("Shadow", "Nameless"));
        patch(&rom, &mut parts, 1, "patches/lists.json", &format!(r#"{{"target": "{lists}", "links": {lists_ops}}}"#));
        patch(&rom, &mut parts, 1, "patches/links.json", &format!(r#"{{"target": "{target}", "links": {links_ops}}}"#));
        let served = run(&rom, &parts, &[], &[target]);
        let want =
            crate::xlink::fallback(&rom.game[target], "Hero", "Shadow", &crate::patch::OwnSounds::default()).unwrap();
        assert_eq!(served[0].as_deref(), Some(&want[..]), "Hero's op alone");
        // (a name like the game's lists', but not theirs: no leave for the links either)
        assert!(!is_sound_lists("Sound/ResourceListPack/BarslistPack.Product.1.extra.byml.zs"));
        assert!(!is_sound_lists("Sound/ResourceListPack/BarslistPack.Product.3.byml"));
        assert!(is_sound_lists("sound\\resourcelistpack\\BarslistPack.Product.111.byml.zs"));
    }

    #[test]
    fn the_sound_lists_hold_an_op_when_every_name_of_the_used_sets_lists_is_in_the_sets() {
        let line = |bars: Vec<Node>| {
            let mut d = Dict::new();
            d.insert("Bars", Node::Array(bars));
            Node::Dict(d)
        };
        let lists = |hero: Option<Node>, shadow: Option<Node>| {
            let mut t = Dict::new();
            for (n, l) in [("Hero", hero), ("Shadow", shadow)] {
                if let Some(l) = l {
                    t.insert(n, l);
                }
            }
            Document::read(&byml(&[("BarslistTable", Node::Dict(t))])).unwrap()
        };
        let holds = |d: &Document| {
            crate::patch::sound_list_needs(d, "Shadow").is_some_and(|n| crate::patch::sound_list_holds(d, "Hero", n))
        };
        let s = |n: &str| Node::string(n);
        // (every name in: holds; one missing, or no line of its own: not)
        assert!(holds(&lists(Some(line(vec![s("H.bars"), s("S.bars")])), Some(line(vec![s("S.bars")])))));
        assert!(!holds(&lists(Some(line(vec![s("H.bars")])), Some(line(vec![s("S.bars")])))));
        assert!(!holds(&lists(None, Some(line(vec![s("S.bars")])))));
        // (a used set with no line has nothing to load; a name that is no string is not one, as the lists' patch has it)
        assert!(holds(&lists(Some(line(vec![s("H.bars")])), None)));
        assert!(holds(&lists(Some(line(vec![s("H.bars")])), Some(line(vec![Node::Int(3)])))));
        // (no BarslistTable: not)
        assert!(!holds(&Document::read(&byml(&[("Other", Node::Int(1))])).unwrap()));
    }

    #[test]
    fn two_mods_flow_patches_add_their_events_to_the_served_event_flow_in_order() {
        let target = "Event/EventFlow/MadeUp.bfevfl.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), crate::evfl::tests::made_up_flow());
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/tune.json",
            r#"{"target": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
                {"op": "action", "id": "Tune", "actor": "EventSystemActor", "action": "EventWait", "next": "End1"},
                {"op": "branch", "id": "TuneIfSung", "before": "Start", "flag": ":Sung", "then": "Tune"}]}"#,
        );
        patch(
            &rom,
            &mut parts,
            2,
            "patches/check.json",
            r#"{"target": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
                {"op": "branch", "id": "Check", "before": "Start", "flag": "Other.Flag", "then": "End0"}]}"#,
        );
        let served = run(&rom, &parts, &[], &[target]);
        let flow = served[0].as_ref().expect("the flow is made");
        let has = |s: &str| flow.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(has("mod1.Tune") && has("mod1.TuneIfSung"), "the first mod's events, named after it");
        assert!(has("mod2.Check"), "the second mod's, on what the first made");
        assert!(has(&format!("{}.Sung", crate::plan::word("mod1"))), "\":Sung\": the patching mod's own flag");
    }

    #[test]
    fn two_mods_that_send_one_answer_of_a_switch_to_two_places_are_told() {
        let target = "Event/EventFlow/MadeUp.bfevfl.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), crate::evfl::tests::made_up_flow());
        let mut parts = Parts::default();
        // (the first mod's patch is no flow patch: it fails alone, and the others keep their own mods' names)
        for (layer, text) in [
            (1, r#""ops": [{"op": "set", "path": "Life", "value": 12}]"#),
            (2, r#""flow": [{"op": "case", "id": "C", "switch": "Choice", "answer": 2, "like": 0}]"#),
            (3, r#""flow": [{"op": "case", "id": "C", "switch": "Choice", "answer": 2, "to": "End1"}]"#),
            (4, r#""flow": [{"op": "case", "id": "C", "switch": "Choice", "answer": 2, "like": 1}]"#),
        ] {
            let text = format!(r#"{{"target": "{target}", {text}}}"#);
            patch(&rom, &mut parts, layer, &format!("patches/p{layer}.json"), &text);
        }
        let out = run_out(&rom, &parts, &[], &[target], &name).0;
        let both = told(&out, 2);
        assert!(both.starts_with("Both mod2 and mod3 set MadeUp.bfevfl"), "{both}");
        assert!(both.ends_with("'s Choice/case 2: mod3's is used"), "{both}");
        assert_eq!(told(&out, 3), both);
        assert_eq!(told(&out, 4), "", "answer 1 goes to End1, where mod3 sent it");
    }

    #[test]
    fn a_talk_patched_to_call_a_flow_lists_what_that_flow_calls_too() {
        // (the talk calls the mod's own flow, made from the game's, which calls another of the game's. The mod lists the
        // flow it calls alone: the game would not start the talk, Second's own call missing)
        const INFO: &str = "RSDB/GameAnalyzedEventInfo.Product.111.rstbl.byml.zs";
        const SETTINGS: &str = "RSDB/EventSetting.Product.111.rstbl.byml.zs";
        let row = |id: &str, more: &[(&str, Node)]| {
            let mut d = Dict::new();
            d.insert("__RowId", Node::string(id));
            for (k, v) in more {
                d.insert(*k, v.clone());
            }
            Node::Dict(d)
        };
        let table = |rows: Vec<Node>| {
            Document { big_endian: false, version: 7, root: Some(Node::Array(rows)) }.write().unwrap()
        };
        let starts = |id: &str, flow: &str| {
            let file = Node::string(&format!("Work/Event/EventFlow/{flow}.evfc"));
            row(id, &[("FlowchartFileName", file), ("EntryPointName", Node::string("Talk"))])
        };
        let flow = |name: &str| crate::evfl::tests::made_up_named(name);
        let mut rom = MemRom::default();
        for name in ["MadeUp", "Third", "Quiet"] {
            rom.game.insert(format!("Event/EventFlow/{name}.bfevfl.zs"), flow(name));
        }
        rom.game.insert(SETTINGS.into(), table(vec![starts("MadeUp_T", "MadeUp"), starts("Quiet_T", "Quiet")]));
        rom.game.insert(INFO.into(), table(vec![row("MadeUp_T", &[]), row("Quiet_T", &[])]));
        let mut parts = Parts::default();
        let mut add = |file: &str, text: &str| patch(&rom, &mut parts, 1, file, text);
        add(
            "patches/talk.json",
            r#"{"target": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
                {"op": "subflow", "id": "Call2", "flowchart": "Second", "entry": "Talk"},
                {"op": "entry", "id": "Begin", "entry": "Talk", "to": "Call2"}]}"#,
        );
        add(
            "patches/second.json",
            r#"{"target": "Event/EventFlow/Second.bfevfl.zs", "from": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
                {"op": "subflow", "id": "Call3", "flowchart": "Third", "entry": "Talk"},
                {"op": "entry", "id": "Begin", "entry": "Talk", "to": "Call3"}]}"#,
        );
        let listed = |served: &Option<Vec<u8>>, at: usize| -> Vec<String> {
            let doc = Document::read(served.as_ref().expect("the table is made")).unwrap();
            let row = doc.root.as_ref().unwrap().child(at).unwrap();
            let list = row.get("SubFlowList").and_then(Node::as_array);
            list.into_iter().flatten().map(|n| n.text().unwrap().to_owned()).collect()
        };
        // (the mod lists nothing)
        let served = run(&rom, &parts, &[], &[INFO]);
        assert_eq!(listed(&served[0], 0), ["Second", "Third"]);
        assert!(listed(&served[0], 1).is_empty(), "a talk no patch reaches is left as it is");
        // (it lists the flow it calls)
        patch(
            &rom,
            &mut parts,
            1,
            "patches/rows.json",
            &format!(
                r#"{{"target": "{INFO}", "rows": [
                    {{"op": "add", "key": "MadeUp_T", "path": "SubFlowList/-", "value": "Second"}}]}}"#
            ),
        );
        let served = run(&rom, &parts, &[], &[INFO]);
        assert_eq!(listed(&served[0], 0), ["Second", "Third"], "the mod's own name once");
    }

    #[test]
    fn a_mod_that_only_ships_a_whole_table_of_the_events_has_its_rows_completed() {
        const INFO: &str = "RSDB/GameAnalyzedEventInfo.Product.111.rstbl.byml.zs";
        const SETTINGS: &str = "RSDB/EventSetting.Product.111.rstbl.byml.zs";
        let row = |id: &str, more: &[(&str, Node)]| {
            let mut d = Dict::new();
            d.insert("__RowId", Node::string(id));
            for (k, v) in more {
                d.insert(*k, v.clone());
            }
            Node::Dict(d)
        };
        let table = |rows: Vec<Node>| {
            Document { big_endian: false, version: 7, root: Some(Node::Array(rows)) }.write().unwrap()
        };
        let starts = |id: &str, flow: &str| {
            let file = Node::string(&format!("Work/Event/EventFlow/{flow}.evfc"));
            row(id, &[("FlowchartFileName", file), ("EntryPointName", Node::string("Talk"))])
        };
        let calls = |name: &str, called: &str| {
            let p = Patch::parse(
                format!(
                    r#"{{"target": "x", "flow": [{{"op": "subflow", "id": "Call", "flowchart": "{called}", "entry": "Talk"}},
                        {{"op": "entry", "id": "Begin", "entry": "Talk", "to": "Call"}}]}}"#
                )
                .as_bytes(),
            )
            .unwrap();
            let flow = crate::evfl::tests::made_up_named(name);
            crate::evfl::apply(&flow, &[PatchUse { patch: &p, layer: 1 }], &|_| "mod1".to_owned()).flow.unwrap()
        };
        // (the game's flow MadeUp calls Second; the mod starts a talk of its own there, by a row in one of the tables,
        // the other the game's with the row there already)
        for shipped in [INFO, SETTINGS] {
            let mut rom = MemRom::default();
            rom.game.insert("Event/EventFlow/MadeUp.bfevfl.zs".into(), calls("MadeUp", "Second"));
            let second = crate::evfl::tests::made_up_named("Second");
            rom.game.insert("Event/EventFlow/Second.bfevfl.zs".into(), second);
            let with = (table(vec![row("New_T", &[])]), table(vec![starts("New_T", "MadeUp")]));
            let of_game = |rel: &str, with: &[u8]| if rel == shipped { table(vec![]) } else { with.to_vec() };
            rom.game.insert(INFO.into(), of_game(INFO, &with.0));
            rom.game.insert(SETTINGS.into(), of_game(SETTINGS, &with.1));
            let host = format!("/mods/1/romfs/{shipped}");
            rom.put(&host, if shipped == INFO { &with.0 } else { &with.1 });
            let served = run(&rom, &Parts::default(), &[(shipped, 1, host.as_str())], &[INFO]);
            let doc = Document::read(served[0].as_ref().unwrap_or_else(|| panic!("{shipped}: completed"))).unwrap();
            let list = doc.root.as_ref().unwrap().child(0).unwrap().get("SubFlowList").unwrap().as_array().unwrap();
            let names: Vec<_> = list.iter().filter_map(Node::text).collect();
            assert_eq!(names, ["Second"], "{shipped}");
        }
    }

    #[test]
    fn the_same_flow_patch_of_another_mod_is_made_again_for_it() {
        // (a flow patch's new events and its own flags are named after its mod: another mod with the same patch text,
        // or the mod renamed, must not be served the file made for the first)
        let target = "Event/EventFlow/MadeUp.bfevfl.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), crate::evfl::tests::made_up_flow());
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/tune.json",
            r#"{"target": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
                {"op": "action", "id": "Tune", "actor": "EventSystemActor", "action": "EventWait", "next": "End1"},
                {"op": "branch", "id": "TuneIfSung", "before": "Start", "flag": ":Sung", "then": "Tune"}]}"#,
        );
        let has = |b: &[u8], s: &str| b.windows(s.len()).any(|w| w == s.as_bytes());
        let first = run_named(&rom, &parts, &[], &[target], &|l| format!("first{l}"));
        assert!(has(first[0].as_ref().unwrap(), "first1.Tune"));
        let second = run_named(&rom, &parts, &[], &[target], &|l| format!("second{l}"));
        let second = second[0].as_ref().expect("the flow is made");
        assert!(has(second, "second1.Tune") && !has(second, "first1.Tune"), "its own events, not the first mod's");
        assert!(has(second, &format!("{}.Sung", crate::plan::word("second1"))), "and its own flag");
    }

    #[test]
    fn the_log_names_the_character_a_flow_patch_does_not_bring_in() {
        let target = "Event/EventFlow/MadeUp.bfevfl.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), crate::evfl::tests::made_up_flow());
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/guest.json",
            r#"{"target": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
                {"op": "action", "id": "Look", "actor": "Npc_Made_Guest", "action": "EventMadeLook"},
                {"op": "action", "id": "Come", "actor": "Npc_Made_Friend", "create": true, "action": "EventMadeLook"},
                {"op": "action", "id": "Stay", "actor": "Npc_Made_Shy", "create": false, "action": "EventMadeLook"}]}"#,
        );
        host_sys::fake::reset();
        assert!(run_named(&rom, &parts, &[], &[target], &|l| format!("mod{l}"))[0].is_some());
        let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
        let told: Vec<&String> = lines.iter().filter(|l| l.contains("\"create\"")).collect();
        assert_eq!(told.len(), 1, "one line, of the one no op says a word of: {lines:?}");
        assert!(told[0].contains("mod1's patches/guest.json: op 1 names Npc_Made_Guest in"), "{}", told[0]);
    }

    #[test]
    fn a_talk_made_from_a_characters_own_brings_in_neither_them_nor_a_friend_unasked() {
        // (the game's talk of the boss, who says his lines to a friend; a mod gives it to one of the game's villagers,
        // with a line it still calls the boss's)
        let game = {
            let mut parts = Parts::default();
            let mut rom = MemRom::default();
            rom.game.insert("Event/EventFlow/Npc_Boss.bfevfl.zs".into(), crate::evfl::tests::made_up_flow());
            patch(
                &rom,
                &mut parts,
                1,
                "patches/game.json",
                r#"{"target": "Event/EventFlow/Npc_Boss.bfevfl.zs", "flow": [
                    {"op": "action", "id": "Reply", "actor": "Npc_Friend", "create": true, "action": "Nod", "next": "End1"},
                    {"op": "action", "id": "Hello", "actor": "Npc_Boss", "create": true, "action": "Talk", "next": "Reply"},
                    {"op": "entry", "id": "Go", "entry": "Talk", "to": "Hello"}]}"#,
            );
            let made = run(&rom, &parts, &[], &["Event/EventFlow/Npc_Boss.bfevfl.zs"]);
            made.into_iter().next().flatten().expect("the game's talk")
        };
        let target = "Event/EventFlow/Npc_Villager_Mine.bfevfl.zs";
        let made_of = |game: &[u8], ops: &str| {
            let mut rom = MemRom::default();
            rom.game.insert("Event/EventFlow/Npc_Boss.bfevfl.zs".into(), game.to_vec());
            let mut parts = Parts::default();
            let text = format!(
                r#"{{"target": "{target}", "from": "Event/EventFlow/Npc_Boss.bfevfl.zs", "flow": [
                    {{"op": "action", "id": "More", "actor": "Npc_Boss", {ops}"action": "Shout", "next": "@Talk"}},
                    {{"op": "entry", "id": "Start", "entry": "Talk", "to": "More"}}]}}"#
            );
            patch(&rom, &mut parts, 1, "patches/mine.json", &text);
            host_sys::fake::reset();
            let made = run(&rom, &parts, &[], &[target]).into_iter().next().flatten();
            let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
            (made.map(|m| crate::evfl::tests::cast_of(&m)).unwrap_or_default(), lines)
        };
        let made = |ops: &str| made_of(&game, ops);
        let events_of = |cast: &[(String, _, Vec<String>)], who: &str| {
            cast.iter().filter(|c| c.0 == who).map(|c| c.2.len()).collect::<Vec<_>>()
        };
        // (an op that names the boss: the villager's line, as the boss's others)
        let (cast, lines) = made("");
        assert!(!lines.iter().any(|l| l.contains("names Npc_Boss in")), "he is who starts it: {lines:?}");
        assert_eq!(
            (events_of(&cast, "Npc_EventStarter"), events_of(&cast, "Npc_Boss")),
            (vec![2], vec![0]),
            "{cast:?}"
        );
        let told: Vec<_> = lines.iter().filter(|l| l.contains("made from Npc_Boss's own flow")).collect();
        assert!(told.len() == 1 && told[0].contains("also names Npc_Friend,") && told[0].contains("\"create\": true"));
        // (the same where the game's flow has no such actor: a talk its starter alone is in)
        let alone = crate::evfl::tests::made_up_named("Npc_Boss");
        let (cast, lines) = made_of(&alone, "");
        assert_eq!(
            (events_of(&cast, "Npc_EventStarter"), events_of(&cast, "Npc_Boss")),
            (vec![1], vec![0]),
            "{cast:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("names Npc_Boss in")), "he is who starts it: {lines:?}");
        // (one that asks for him: he is in it, and says them all)
        let (cast, _) = made(r#""create": true, "#);
        assert_eq!((events_of(&cast, "Npc_EventStarter"), events_of(&cast, "Npc_Boss")), (vec![], vec![2]), "{cast:?}");
        // (and one that would leave him out, where the flow has him: refused and told, as in the game's own flow)
        let (_, lines) = made(r#""create": false, "#);
        assert!(lines.iter().any(|l| l.contains("op 1 does not apply") && l.contains("Npc_Boss")), "{lines:?}");
    }

    const BOSS: &str = "Event/EventFlow/Npc_Boss.bfevfl.zs";
    /// Each actor of a flow of that name: how the game brings it in, and how many events it has.
    fn cast_as(b: &[u8], who: &str) -> Vec<(String, usize)> {
        let cast = crate::evfl::tests::cast_of(b);
        cast.iter().filter(|c| c.0 == who).map(|c| (format!("{:?}", c.1), c.2.len())).collect()
    }
    /// A flow patch of `ops` for `target` (with `from`, or none), the game's `BOSS` being `game`: the flow, and the log.
    fn boss_patched(game: Vec<u8>, target: &str, from: &str, ops: &str) -> (Vec<u8>, Vec<String>) {
        let mut rom = MemRom::default();
        rom.game.insert(BOSS.into(), game);
        let mut parts = Parts::default();
        let text = format!(r#"{{"target": "{target}", {from}"flow": [{ops}]}}"#);
        patch(&rom, &mut parts, 1, "patches/mine.json", &text);
        host_sys::fake::reset();
        let made = run(&rom, &parts, &[], &[target]).into_iter().next().flatten().expect("made");
        (made, host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect())
    }
    /// A villager's talk made from the boss's, in which a friend answers him, by a patch of `ops`.
    fn villagers_talk(ops: &str) -> (Vec<u8>, Vec<String>) {
        let game = r#"{"op": "action", "id": "Reply", "actor": "Npc_Friend", "create": true, "action": "Nod", "next": "End1"},
            {"op": "action", "id": "Hello", "actor": "Npc_Boss", "create": true, "action": "Talk", "next": "Reply"},
            {"op": "entry", "id": "Go", "entry": "Talk", "to": "Hello"}"#;
        let (talk, _) = boss_patched(crate::evfl::tests::made_up_flow(), BOSS, "", game);
        let from = format!(r#""from": "{BOSS}", "#);
        boss_patched(talk, "Event/EventFlow/Npc_Villager_Mine.bfevfl.zs", &from, ops)
    }

    #[test]
    fn an_op_that_does_not_apply_asks_for_nobody() {
        let (made, lines) = villagers_talk(
            r#"{"op": "action", "id": "Bad", "actor": "Npc_Boss", "create": true, "action": "Shout", "next": "Nowhere"},
               {"op": "action", "id": "Bad2", "actor": "Npc_Friend", "create": true, "action": "Nod", "next": "Nowhere"},
               {"op": "action", "id": "More", "actor": "Npc_Boss", "action": "Shout", "next": "@Talk"},
               {"op": "entry", "id": "Start", "entry": "Talk", "to": "More"}"#,
        );
        assert!(lines.iter().any(|l| l.contains("op 1 does not apply")), "{lines:?}");
        assert_eq!(cast_as(&made, "Npc_EventStarter").iter().map(|c| c.1).collect::<Vec<_>>(), [2], "both his lines");
        assert_eq!(cast_as(&made, "Npc_Boss"), [("I(3)".to_owned(), 0)]);
        assert_eq!(cast_as(&made, "Npc_Friend"), [("I(3)".to_owned(), 1)]);
        assert!(lines.iter().any(|l| l.contains("also names Npc_Friend,")), "{lines:?}");
    }

    #[test]
    fn asking_for_one_by_their_own_name_in_the_scene_asks_for_no_other_of_that_name() {
        let (made, lines) = villagers_talk(
            r#"{"op": "action", "id": "Two", "actor": "Npc_Boss", "instance": "2", "create": true, "action": "Shout",
                "next": "@Talk"},
               {"op": "action", "id": "Pal", "actor": "Npc_Friend", "instance": "2", "create": true, "action": "Nod",
                "next": "Two"},
               {"op": "action", "id": "Three", "actor": "Npc_Boss", "instance": "3", "action": "Shout", "next": "Pal"},
               {"op": "entry", "id": "Start", "entry": "Talk", "to": "Three"}"#,
        );
        let want = |all: &[(&str, usize)]| all.iter().map(|&(m, n)| (m.to_owned(), n)).collect::<Vec<_>>();
        assert_eq!(cast_as(&made, "Npc_EventStarter").iter().map(|c| c.1).collect::<Vec<_>>(), [1], "the boss's line");
        assert_eq!(cast_as(&made, "Npc_Boss"), want(&[("I(3)", 0), ("I(2)", 1), ("I(3)", 1)]));
        assert_eq!(cast_as(&made, "Npc_Friend"), want(&[("I(3)", 1), ("I(2)", 1)]));
        // (the third is told, as any character no op says a word of: he is not who starts the talk)
        assert!(lines.iter().any(|l| l.contains("op 3 names Npc_Boss in")), "{lines:?}");
    }

    #[test]
    fn a_flow_patch_on_a_file_that_is_no_event_flow_fails_alone() {
        // (one mod's flow patch aimed at a parameter file leaves another mod's patch of it applied)
        let rom = rebalance_game();
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/o.json",
            r#"{"target": "Param/Octorok.bgyml", "ops": [{"op": "set", "path": "Life", "value": 12}]}"#,
        );
        patch(
            &rom,
            &mut parts,
            2,
            "patches/wrong.json",
            r#"{"target": "Param/Octorok.bgyml", "flow": [
                {"op": "action", "id": "Tune", "actor": "EventSystemActor", "action": "EventWait"}]}"#,
        );
        let served = run(&rom, &parts, &[], &[OCTOROK]);
        let made = served[0].as_ref().expect("the parameter patch still applies");
        assert_eq!(field(made, "Life"), Node::Int(12));
    }

    /// The game's pack `Pack/Actor/A.pack.zs` (members a, b, c) and two mods' whole copies of it, each changing a
    /// member of its own and both changing `c`.
    fn two_copies() -> MemRom {
        let mut rom = MemRom::default();
        let game = sarc::build(&[("a", b"A"), ("b", b"B"), ("c", b"C")]).unwrap();
        rom.game.insert("Pack/Actor/A.pack.zs".into(), game);
        rom.put(
            "/mods/1/romfs/Pack/Actor/A.pack.zs",
            &sarc::build(&[("a", b"A1"), ("b", b"B"), ("c", b"C1")]).unwrap(),
        );
        rom.put(
            "/mods/2/romfs/Pack/Actor/A.pack.zs",
            &sarc::build(&[("a", b"A"), ("b", b"B2"), ("c", b"C2")]).unwrap(),
        );
        rom
    }

    /// Several mods' changes of one game actor: what is lost is said once, with the mod whose is used, and counted for
    /// both; what goes on top of another's, or is the same, is not. What another mod took away is not changed.
    #[test]
    fn several_mods_changes_of_one_game_actor_are_compared() {
        let rom = animated_game();
        let change = |def: &str| format!(r#"{{"actor": "Obj_A", {def}}}"#);
        let run = |mods: &[&str]| -> (Merged, Vec<String>) {
            let defs: Vec<String> = mods.iter().map(|m| change(m)).collect();
            let one: Vec<[(&str, &str); 1]> = defs.iter().map(|d| [("changeActor", d.as_str())]).collect();
            let (parts, _) = staged(&rom, &one.iter().map(|m| &m[..]).collect::<Vec<_>>());
            host_sys::fake::reset();
            let layers = Layers::new();
            let out = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
            let lines = host_sys::fake::log_lines().into_iter().map(|(_, l)| l);
            (out, lines.filter_map(|l| l.find("Both ").map(|at| l[at..].to_owned())).collect())
        };
        let speed = |v: &str| format!(r#""components": {{"Animation": {{"Speed": {v}}}}}"#);
        let (two, three, twice) = (speed("2"), speed("3"), speed(r#"{"$mul": 2}"#));
        let gone = r#""remove": ["Animation"]"#;

        let (out, lines) = run(&[&two, &three]);
        let words = "Both mod1 and mod2 change Obj_A's Animation/Speed: mod2's is used";
        assert_eq!(lines, [words]);
        for l in [1, 2] {
            assert_eq!((told(&out, l), out.conflicts.values().map(Vec::len).sum::<usize>()), (words, 1));
        }
        assert_eq!(run(&[&two, &three]).1, [words], "at each start");
        // (the same value: both are made, and a third's is told to both)
        let (out, lines) = run(&[&two, &two]);
        assert_eq!((lines.len(), out.counts[&1].packs, out.counts[&2].packs), (0, 1, 1));
        assert_eq!(run(&[&two, &two, &three]).1.len(), 2);
        assert_eq!(run(&[&two, &twice]).1, [""; 0]);
        assert_eq!(run(&[&two]).1, [""; 0]);
        let (out, lines) = run(&[&two, &twice, &three]);
        let with = |m: u8| format!("Both mod{m} and mod3 change Obj_A's Animation/Speed: mod3's is used");
        assert_eq!(lines, [with(1), with(2)]);
        let of = |l| out.conflicts.values().flatten().filter(|c| c.layers.contains(&l)).count();
        assert_eq!([1, 2, 3].map(of), [1, 1, 2]);
        assert_eq!(told(&out, 3), with(1), "its first");

        // (taken away: by the lower mod, by both, and by the upper one, whose is then not the one used)
        assert_eq!(run(&[&two, gone]).1, ["Both mod1 and mod2 change Obj_A's Animation: mod2's is used"]);
        let (out, lines) = run(&[gone, gone]);
        assert_eq!((lines.len(), out.counts[&1].packs, out.counts[&2].packs), (0, 1, 1));
        let (out, lines) = run(&[gone, &two]);
        assert_eq!((out.counts[&1].packs, out.counts[&2].packs_failed), (1, 1));
        let words = "Both mod1 and mod2 change Obj_A's Animation: mod1 takes it away, so none of mod2's changes of \
                     Obj_A are made";
        assert_eq!(lines, [words]);
        assert_eq!((told(&out, 1), told(&out, 2)), (words, words));
    }

    /// The first conflict the mod of `layer` is in, in words ("" for none).
    fn told(out: &Merged, layer: usize) -> &str {
        out.conflicts.values().flatten().find(|c| c.layers.contains(&layer)).map_or("", |c| &c.words)
    }

    const ACTOR_INFO: &str = "RSDB/ActorInfo.byml.zs";

    /// A game with one actor, `Obj_A`, that plays the animation file `Own`, and its row.
    fn animated_game() -> MemRom {
        let node = |pairs: &[(&str, Node)]| {
            let mut d = Dict::new();
            for (k, v) in pairs {
                d.insert(*k, v.clone());
            }
            Node::Dict(d)
        };
        let own = Node::Array(vec![node(&[("ModelProjectName", Node::string("Own"))])]);
        let animation = "Component/Animation/Obj_A.engine__component__AnimationParam.bgyml";
        let pack = sarc::build(&[
            (
                "Actor/Obj_A.engine__actor__ActorParam.bgyml",
                &byml(&[(
                    "Components",
                    node(&[
                        ("AnimationRef", Node::string(&format!("?{animation}"))),
                        ("ASRef", Node::string("?AS/Obj.root.asb")),
                    ]),
                )]),
            ),
            (animation, &byml(&[("AnimationResources", own.clone())])),
        ])
        .unwrap();
        let rows = Node::Array(vec![node(&[("AnimationResources", own), ("__RowId", Node::string("Obj_A"))])]);
        let mut rom = MemRom::default();
        rom.game.insert("Pack/Actor/Obj_A.pack.zs".into(), pack);
        rom.game
            .insert(ACTOR_INFO.into(), Document { big_endian: false, version: 7, root: Some(rows) }.write().unwrap());
        rom.game.insert("Model/Own.anim.bfres.zs".into(), b"the game's animation file".to_vec());
        rom
    }

    /// The content stages' outputs of `mods` (each one's declarations, `{}` the name the one before it gave; the first
    /// is layer 1) as parts of a merge, and the last one's actor.
    fn staged(rom: &MemRom, mods: &[&[(&str, &str)]]) -> (Parts, String) {
        let mut parts = Parts::default();
        let mut actor = String::new();
        for (i, declarations) in mods.iter().enumerate() {
            let layer = i + 1;
            let mut c = crate::plan::Content::new(&format!("a/b{layer}"), "");
            for (kind, def) in *declarations {
                actor = c.declare(kind, def.replace("{}", &actor).as_bytes()).unwrap();
            }
            let game = crate::plan::Game { actor_info: Some(ACTOR_INFO), ..Default::default() };
            let dir = PathBuf::from(format!("/g/stage{layer}"));
            for o in c.outputs(&game).unwrap() {
                let crate::plan::OutputFile::Bytes(bytes) = &o.file else { continue };
                let host = dir.join(&o.path);
                rom.put(&host.to_string_lossy(), bytes);
                if o.path.starts_with("patches/") {
                    parts.patches.push(PatchFile { layer, name: format!("content/{}", o.path), host, text: None });
                } else if o.path.starts_with("packs/") && o.path.ends_with(".txt") {
                    parts.packs.push(NewPack { layer, spec: host, dir: dir.clone() });
                }
            }
        }
        (parts, actor)
    }

    /// The animation files `actor`'s Animation component names in the pack served, and those its row names; `None` for
    /// one with no list.
    fn animations_of(rom: &MemRom, b: &Builder<'_>, actor: &str) -> [Option<Vec<String>>; 2] {
        let served = |rel: &str| {
            let made = b.find(&layers::key(rel)).and_then(|e| e.made()).and_then(|m| rom.host(m, false));
            made.or_else(|| rom.game.get(rel).cloned()).unwrap_or_else(|| panic!("{rel}"))
        };
        let names = |of: Option<&Node>| -> Option<Vec<String>> {
            let list = of?.get("AnimationResources")?.as_array()?;
            Some(list.iter().map(|e| e.get("ModelProjectName").and_then(Node::text).unwrap().to_owned()).collect())
        };
        let pack = served(&format!("Pack/Actor/{actor}.pack.zs"));
        let (component, _) = crate::pack::component(&pack, actor, "Animation").unwrap();
        let table = Document::read(&served(ACTOR_INFO)).unwrap();
        let rows = table.root.as_ref().and_then(Node::as_array).unwrap();
        [
            names(component.root.as_ref()),
            names(rows.iter().find(|r| r.get("__RowId").and_then(Node::text) == Some(actor))),
        ]
    }

    /// One merge of `mods`' outputs ([`staged`]) and `more` with `copies` (each `(path, layer, host)`): the merge, and
    /// the animation files the last actor's component and row both name.
    fn animated(
        rom: &MemRom,
        more: &Parts,
        copies: &[(&str, usize, &str)],
        mods: &[&[(&str, &str)]],
    ) -> (Merged, Option<Vec<String>>) {
        let (mut parts, actor) = staged(rom, mods);
        parts.assets = more.assets.clone();
        parts.ext = more.ext.clone();
        let packs = parts.packs.len();
        let layers = Layers::new();
        let mut b = layers.builder();
        for (rel, layer, host) in copies {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, *layer);
        }
        let out = merge(&mut b, &parts, rom, Path::new("/g/modcache"), &name);
        assert_eq!(out.counts.values().map(|c| c.packs).sum::<usize>(), packs, "every actor's pack is made");
        let [component, row] = animations_of(rom, &b, &actor);
        assert_eq!(component, row, "the component's list and the row's");
        (out, component)
    }

    #[test]
    fn an_actor_names_an_animation_file_the_mod_makes_only_when_it_is_there() {
        const BOSS: &str = "Model/Boss.anim.bfres.zs";
        const COPY: &str = "/g/stage/romfs/Model/Boss.anim.bfres.zs";
        const NEW: &[&[(&str, &str)]] =
            &[&[("actor", r#"{"id": "N", "from": "Obj_A", "animations": [{"made": "Boss"}]}"#)]];
        const CHANGE: &[&[(&str, &str)]] =
            &[&[("changeActor", r#"{"actor": "Obj_A", "animations": [{"made": "Boss"}]}"#)]];
        let rom = animated_game();
        let game = rom.game["Model/Own.anim.bfres.zs"].clone();
        let edited = b"the mod's own animation file".to_vec();
        let both = |rom: &MemRom, parts: &Parts, copies: &[(&str, usize, &str)], mods| {
            let (out, names) = animated(rom, parts, copies, mods);
            (out, names.unwrap())
        };
        // (whether a check of a pack made said that the actor does without the file)
        let said = |rom: &MemRom| {
            let files = rom.host.borrow();
            files.values().filter(|b| String::from_utf8_lossy(b).contains("the actor does without it")).count()
        };

        // nothing makes it: the actor, new or the game's own, is there with its other files
        assert_eq!(both(&rom, &Parts::default(), &[], NEW).1, ["Own"]);
        assert_eq!(said(&rom), 1);
        assert_eq!(both(&rom, &Parts::default(), &[], CHANGE).1, ["Own"]);

        // the mod's patch of it is refused (the game has no such file to apply it onto)
        let refused = Parts { assets: vec![asset(&rom, 1, BOSS, &game, &edited)], ..Parts::default() };
        let (out, names) = both(&rom, &refused, &[], NEW);
        assert_eq!((names, out.counts[&1].assets_failed), (vec!["Own".to_owned()], 1));

        // the patch applies, onto an alias's copy: named in both, in the place of nothing the cache kept
        rom.put(COPY, &game);
        let mut patch = asset(&rom, 1, BOSS, &game, &edited);
        patch.onto = Some(COPY.into());
        let made = Parts { assets: vec![patch], ..Parts::default() };
        let (out, names) = both(&rom, &made, &[(BOSS, 1, COPY)], NEW);
        assert_eq!((names, out.counts[&1].assets), (vec!["Boss".to_owned(), "Own".to_owned()], 1));
        assert_eq!(both(&rom, &made, &[(BOSS, 1, COPY)], CHANGE).1, ["Boss", "Own"]);

        // a patch that names the game's file it is made from needs no alias; a game update changes that file, and the
        // same patch makes nothing
        let from = [game_file("Model/Own.anim.bfres.zs", &game)];
        let named = Parts { assets: vec![asset_from(&rom, 1, BOSS, &from, &edited)], ..Parts::default() };
        assert_eq!(both(&rom, &named, &[], NEW).1, ["Boss", "Own"]);
        assert_eq!(both(&rom, &named, &[], CHANGE).1, ["Boss", "Own"]);
        let mut updated = animated_game();
        updated.game.insert("Model/Own.anim.bfres.zs".into(), b"the game's file, updated".to_vec());
        updated.host = rom.host.clone();
        for def in [NEW, CHANGE] {
            let (out, names) = both(&updated, &named, &[], def);
            assert_eq!((names, out.counts[&1].assets_failed), (vec!["Own".to_owned()], 1));
        }

        // an alias alone; and another mod's file at the path
        assert_eq!(both(&rom, &Parts::default(), &[(BOSS, 1, COPY)], NEW).1, ["Boss", "Own"]);
        rom.put("/mods/2/boss", b"whole");
        assert_eq!(both(&rom, &Parts::default(), &[(BOSS, 2, "/mods/2/boss")], NEW).1, ["Boss", "Own"]);

        // one whose name has other capital letters is not it, a mod's (the last one's spelling is the file's) or the
        // game's: the resource size table has no entry by the name the game would ask for
        let theirs = ("Model/BOSS.anim.bfres.zs", 2, "/mods/2/boss");
        assert_eq!(both(&rom, &Parts::default(), &[theirs], NEW).1, ["Own"]);
        let says = |text: &str| rom.host.borrow().values().any(|d| String::from_utf8_lossy(d).contains(text));
        assert!(says("does without it: the file is Model/BOSS.anim.bfres.zs, "), "the check's note has its right name");
        let folder = [("model/Boss.anim.bfres.zs", 2, "/mods/2/boss")];
        assert_eq!(both(&rom, &Parts::default(), &folder, NEW).1, ["Own"], "the folder's name too");
        assert_eq!(both(&rom, &Parts::default(), &[theirs, (BOSS, 3, COPY)], NEW).1, ["Boss", "Own"]);
        let mut has = animated_game();
        has.game.insert("Model/BOSS.anim.bfres.zs".into(), b"the game's".to_vec());
        has.host = rom.host.clone();
        assert_eq!(both(&has, &Parts::default(), &[], NEW).1, ["Own"]);
        assert_eq!(both(&has, &Parts::default(), &[(BOSS, 1, COPY)], CHANGE).1, ["Own"]);

        // another mod takes the file out of the RomFS
        let stub = Parts { ext: vec![ext(&rom, 2, BOSS, ExtKind::Stub, b"")], ..Parts::default() };
        assert_eq!(both(&rom, &stub, &[(BOSS, 1, COPY)], NEW).1, ["Own"]);

        // gone again: so are both names
        assert_eq!(both(&rom, &Parts::default(), &[], NEW).1, ["Own"]);
    }

    /// One merge of `mods`' outputs with `copies`, and the command file the last actor's pack names, with what each of
    /// its commands plays.
    fn commanded(rom: &MemRom, copies: &[(&str, usize, &str)], mods: &[&[(&str, &str)]]) -> (String, Vec<String>) {
        let (parts, actor) = staged(rom, mods);
        let layers = Layers::new();
        let mut b = layers.builder();
        for (rel, layer, host) in copies {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, *layer);
        }
        let out = merge(&mut b, &parts, rom, Path::new("/g/modcache"), &name);
        assert_eq!(
            out.counts.values().map(|c| c.packs).sum::<usize>(),
            parts.packs.len(),
            "every actor's pack is made"
        );
        let served = |rel: &str| {
            let made = b.find(&layers::key(rel)).and_then(|e| e.made()).and_then(|m| rom.host(m, false));
            made.or_else(|| rom.game.get(rel).cloned()).unwrap_or_else(|| panic!("{rel}"))
        };
        let pack = served(&format!("Pack/Actor/{actor}.pack.zs"));
        let path = crate::pack::reference(&pack, &actor, "ASRef").unwrap();
        // (what the nodes set off goes with the file, and the game's own file, other actors' too, is as it was)
        let stem = path.strip_prefix("AS/").and_then(|p| p.strip_suffix(".root.asb")).unwrap();
        assert_eq!(served(&format!("AnimationEvent/AsNode/{stem}.root.baev.zs")), b"events by node");
        assert!(b.find(&layers::key("AS/Obj.root.asb.zs")).is_none());
        let plays = crate::asb::testkit::plays(&served(&format!("{path}.zs")));
        (path, plays)
    }

    #[test]
    fn an_actors_commands_are_changed_in_a_file_of_its_own() {
        use crate::assets::clips::testkit::animation;
        const WAS: [&str; 5] = ["Run: node 0", "Flee: node 0", "Wait: Wait [9, 6, 7]", "Stop: Wait [7]", "Hit: node 6"];
        host_sys::fake::reset();
        let mut rom = animated_game();
        rom.game.insert("Model/Own.anim.bfres.zs".into(), animation("Own", &["Wait", "Swing", "Idle", "Odd\nName"]));
        rom.game.insert("AS/Obj.root.asb.zs".into(), crate::asb::testkit::file());
        rom.game.insert("AnimationEvent/AsNode/Obj.root.baev.zs".into(), b"events by node".to_vec());
        let word = crate::plan::word("a/b1");
        let (moves, host) = (format!("Model/{word}_Moves.anim.bfres.zs"), "/g/stage1/moves");
        rom.put(host, &animation("Moves", &[&format!("{word}_Moves_Go")]));
        let copies = [(moves.as_str(), 1, host)];
        let says = |text: &str| host_sys::fake::log_lines().iter().filter(|(_, l)| l.contains(text)).count();

        // a new actor: a clip picked, one of its own files' that a node plays already, another command's, one not there
        let new: &[(&str, &str)] = &[
            ("animationFile", r#"{"id": "Moves", "clips": [{"id": "Go", "game": "X", "clip": "Run_F"}]}"#),
            (
                "actor",
                r#"{"id": "N", "from": "Obj_A", "animations": [{"made": "{}"}], "commands": {
                    "Run": {"clip": ":Go"}, "Hit": {"clip": "Swing"}, "Stop": "Flee", "Wait": {"clip": "Gone"}}}"#,
            ),
        ];
        let go = format!("Run: {word}_Moves_Go []");
        let want = vec![go.as_str(), WAS[1], WAS[2], "Stop: node 0", "Hit: Swing [6]"];
        let path = format!("AS/Obj_{word}_N.root.asb");
        assert_eq!(commanded(&rom, &copies, &[new]), (path.clone(), want.iter().map(|s| (*s).to_owned()).collect()));
        const GONE: &str = "_N: Wait plays what it did: no animation file of the actor's has the clip Gone";
        assert_eq!(says(GONE), 1);
        assert_eq!(says("Odd?Name"), 1, "a name of a file's, one line of the log and the record");

        // the next start: the same file, nothing written, and what is wrong said again
        let writes = rom.writes.get();
        assert_eq!(commanded(&rom, &copies, &[new]).1, want);
        assert_eq!((rom.writes.get(), says(GONE)), (writes, 2));

        // the picked clips' file not made: the command keeps what it played, the others change
        assert_eq!(commanded(&rom, &[], &[new]).1, [WAS[0], WAS[1], WAS[2], "Stop: node 0", "Hit: Swing [6]"]);

        // two mods change the game's own actor: one over the other, the lower one's where both change one, and said
        let one: &[(&str, &str)] =
            &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Run": {"clip": "Swing"}, "Stop": "Run"}}"#)];
        let two: &[(&str, &str)] =
            &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Run": "Hit", "Flee": {"clip": "Swing"}}}"#)];
        let both = commanded(&rom, &[], &[one, two]);
        let want = ["Run: node 6", "Flee: Swing [6]", WAS[2], "Stop: Swing [6]", "Hit: node 6"];
        assert_eq!((both.0.as_str(), both.1), ("AS/Obj_A_Ls.root.asb", want.map(str::to_owned).to_vec()));
        const BOTH: &str = "Both mod1 and mod2 change Obj_A's commands/Run: mod2's is used";
        assert_eq!(says(BOTH), 1);
        // (one the upper mod could not change is the lower one's alone)
        let gone: &[(&str, &str)] =
            &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Run": {"clip": "Gone"}, "Hit": "Flee"}}"#)];
        let want = ["Run: Swing [6]", WAS[1], WAS[2], "Stop: Swing [6]", "Hit: node 0"];
        assert_eq!(commanded(&rom, &[], &[one, gone]).1, want);
        assert_eq!(commanded(&rom, &[], &[gone, one]).1, want);
        assert_eq!(says(BOTH), 1);
        // (a clip only the lower mod's change plays: no command gets what that one sets off with it, at any start)
        let low: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Wait": {"clip": "Idle"}}}"#)];
        let up: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Stop": {"clip": "Idle"}}}"#)];
        for _ in 0..2 {
            let want = [WAS[0], WAS[1], "Wait: Idle [9, 6, 7]", "Stop: Idle [7]", WAS[4]];
            assert_eq!(commanded(&rom, &[], &[low, up]).1, want);
        }
        // (nor does one get what the clip the lower mod gave that very command sets off)
        let low: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Wait": {"clip": "Swing"}}}"#)];
        let up: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Wait": {"clip": "Idle"}}}"#)];
        for _ in 0..2 {
            let want = [WAS[0], WAS[1], "Wait: Idle [9, 6, 7]", WAS[3], WAS[4]];
            assert_eq!(commanded(&rom, &[], &[low, up]).1, want);
        }
        assert_eq!(says("Both mod1 and mod2 change Obj_A's commands/Wait: mod2's is used"), 2);
        // (two that give a command the same are no conflict)
        assert_eq!(commanded(&rom, &[], &[one, one]).1, ["Run: Swing [6]", WAS[1], WAS[2], "Stop: Swing [6]", WAS[4]]);
        assert_eq!((says(BOTH), says("Both mod1 and mod2 change")), (1, 3));
        // (of three, each of the others with the last that gave the command a play)
        let hit: &[(&str, &str)] =
            &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Run": "Wait", "Flee": {"clip": "Swing"}}}"#)];
        let said = says("Both mod");
        let want = ["Run: Wait [9, 6, 7]", "Flee: Swing [6]", WAS[2], "Stop: Swing [6]", "Hit: node 6"];
        assert_eq!(commanded(&rom, &[], &[one, two, hit]).1, want);
        let lines = ["mod1 and mod3", "mod2 and mod3"]
            .map(|m| says(&format!("Both {m} change Obj_A's commands/Run: mod3's is used")));
        assert_eq!((lines, says("Both mod")), ([1, 1], said + 2));
        // (the last one's is the first one's play again)
        commanded(&rom, &[], &[one, two, one]);
        assert_eq!(
            (says("Both mod2 and mod3 change Obj_A's commands/Run: mod3's is used"), says("Both mod")),
            (2, said + 3)
        );
        // (the last one takes the file away: neither's is used)
        for bare in [r#"{"actor": "Obj_A", "remove": ["ASRef"]}"#, r#"{"actor": "Obj_A", "remove": ["AS"]}"#] {
            let (parts, _) = staged(&rom, &[one, two, &[("changeActor", bare)]]);
            let layers = Layers::new();
            let out = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
            assert_eq!(out.counts[&3].packs, 1, "{bare}");
        }
        for lost in ["mod1", "mod2"] {
            assert_eq!(says(&format!("Both {lost} and mod3 change Obj_A's AS: mod3's is used")), 2);
        }
        assert_eq!(says("Both mod"), said + 7);
        // (the lower mod takes the file away: there is nothing of the upper one's to be used)
        let bare: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "remove": ["ASRef"]}"#)];
        let (parts, _) = staged(&rom, &[bare, one]);
        let layers = Layers::new();
        let out = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.counts[&1].packs, out.counts[&2].packs), (1, 1));
        assert_eq!(
            (
                says("its commands play what they did: Obj_A has none"),
                says("Both mod1 and mod2 change Obj_A's AS: mod1 takes it away, so mod2's commands are not used")
            ),
            (1, 1)
        );
        // (the upper mod's change refused: its commands go with it)
        let refused: &[(&str, &str)] = &[(
            "changeActor",
            r#"{"actor": "Obj_A", "remove": ["NotThereRef"], "commands": {"Run": "Hit", "Flee": {"clip": "Swing"}}}"#,
        )];
        let (parts, _) = staged(&rom, &[one, refused]);
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.counts[&1].packs, out.counts[&2].packs, out.counts[&2].packs_failed), (1, 0, 1));
        let used = |end: &str| out.used.iter().filter(|p| p.to_string_lossy().ends_with(end)).count();
        assert_eq!(
            (used("Obj_A_Ls.root.asb.zs"), used("Obj_A_Ls.root.asb.zs.txt")),
            (2, 2),
            "kept, not made each start"
        );
        let made = b.find(&layers::key("AS/Obj_A_Ls.root.asb.zs")).and_then(|e| e.made()).unwrap();
        let want = ["Run: Swing [6]", WAS[1], WAS[2], "Stop: Swing [6]", WAS[4]];
        assert_eq!(crate::asb::testkit::plays(&rom.host(made, false).unwrap()), want);

        // nothing that can be changed: the actor keeps the game's file
        let none: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Run": {"clip": "Gone"}}}"#)];
        assert_eq!(commanded(&rom, &[], &[none]), ("AS/Obj.root.asb".to_owned(), WAS.map(str::to_owned).to_vec()));
        // (found out once: the next start reads no file for it, as its record is one the sweep keeps)
        let start = || {
            let (parts, _) = staged(&rom, &[none]);
            let layers = Layers::new();
            let mut b = layers.builder();
            let reads = rom.game_reads.get();
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            sweep(&rom, Path::new("/g/modcache"), &out.used, 0);
            (rom.game_reads.get() - reads, rom.writes.get())
        };
        let first = start();
        assert_eq!(first, start(), "nothing read or written again");
        // (what is kept of the lower mod's file cannot be read at one start: the upper one's waits for the next)
        let low: &[(&str, &str)] =
            &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Hit": "Wait", "Wait": {"clip": "Swing"}}}"#)];
        let up: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Wait": {"clip": "Idle"}}}"#)];
        let records = || -> BTreeSet<PathBuf> {
            rom.host.borrow().keys().filter(|p| p.to_string_lossy().ends_with(".asb.zs.txt")).cloned().collect()
        };
        let before = records();
        let lower = commanded(&rom, &[], &[low]).1;
        let kept = records().difference(&before).next().unwrap().to_string_lossy().into_owned();
        *rom.unread.borrow_mut() = Some(kept);
        assert_eq!(commanded(&rom, &[], &[low, up]).1, lower);
        *rom.unread.borrow_mut() = None;
        assert_eq!(commanded(&rom, &[], &[low, up]).1[2], "Wait: Idle [9, 6, 7]");
        // (an animation file that is there and cannot be read at one start: the next one looks again)
        let odd: &[(&str, &str)] =
            &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Hit": "Flee", "Run": {"clip": "Idle"}}}"#)];
        let alone: &[(&str, &str)] = &[("changeActor", r#"{"actor": "Obj_A", "commands": {"Run": {"clip": "Idle"}}}"#)];
        let own = "Model/Own.anim.bfres.zs";
        *rom.unread.borrow_mut() = Some(own.to_owned());
        assert_eq!(commanded(&rom, &[], &[odd]).1, [WAS[0], WAS[1], WAS[2], WAS[3], "Hit: node 0"]);
        assert_eq!(commanded(&rom, &[], &[alone]).1, WAS);
        assert_eq!(says(&format!("{own} cannot be read now: the next start looks for the clips again")), 2);
        *rom.unread.borrow_mut() = None;
        assert_eq!(commanded(&rom, &[], &[odd]).1, ["Run: Idle []", WAS[1], WAS[2], WAS[3], "Hit: node 0"]);
        assert_eq!(commanded(&rom, &[], &[alone]).1, ["Run: Idle []", WAS[1], WAS[2], WAS[3], WAS[4]]);
        // (a spec that names a file outside its folder: not read)
        let (parts, _) = staged(&rom, &[one]);
        let np = &parts.packs[0];
        let spec = String::from_utf8(rom.host(&np.spec, false).unwrap()).unwrap();
        let file = spec.lines().find_map(|l| l.strip_prefix("commands ASRef ")).unwrap();
        let list = rom.host(&np.dir.join(file), false).unwrap();
        rom.host.borrow_mut().insert(np.dir.join("../out.json"), list);
        let out = spec.replace(&format!("commands ASRef {file}"), "commands ASRef ../out.json");
        rom.host.borrow_mut().insert(np.spec.clone(), out.into_bytes());
        merge(&mut Layers::new().builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(says("its commands play what they did: the list of them cannot be read"), 1);
        rom.game.insert("AS/Obj.root.asb.zs".into(), b"ASB of another version".to_vec());
        let (parts, _) = staged(&rom, &[one]);
        let layers = Layers::new();
        let out = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(out.counts[&1].packs, 1);
        assert_eq!(says("its commands play what they did: its command file is not of the version Longshot reads"), 1);
    }

    #[test]
    fn a_command_files_record_is_read_as_it_was_written() {
        let note = |command: &str, kept| Note { command: command.into(), kept, says: format!("{command} plays: so") };
        let game = Game { nodes: 8, starts: [("Big Hit".to_owned(), 6), ("Run".to_owned(), 0)].into() };
        for (game, notes) in
            [(Some(game), vec![note("Run", true), note("Big Hit", false)]), (None, vec![note("", true)])]
        {
            let text = commands_text(game.as_ref(), &notes);
            assert_eq!(commands_record(text.as_bytes()), Some((game, notes)));
        }
        let first = COMMANDS_RECORD;
        for rest in ["", "\nmade", "\nmade x", "\nnone\nRun plays what it did", "\nmade 8\nstart\tRun\tx"] {
            assert_eq!(commands_record(format!("{first}{rest}").as_bytes()), None, "{rest}");
        }
        assert_eq!(commands_record(b"longshot commands 0\nmade 8"), None);
    }

    #[test]
    fn the_animation_files_keep_their_order_whichever_of_them_are_made() {
        const DEF: &[&[(&str, &str)]] = &[&[(
            "actor",
            r#"{"id": "N", "from": "Obj_A", "animations": [{"made": "A"}, {"made": "Y", "order": "last"},
                {"made": "B"}, {"made": "Z", "order": "last"}, "c.anim.bfres"]}"#,
        )]];
        let rom = animated_game();
        let of = |names: &[&str]| {
            let files: Vec<(String, String)> =
                names.iter().map(|n| (format!("Model/{n}.anim.bfres.zs"), format!("/mods/1/{n}"))).collect();
            files.iter().for_each(|(_, host)| rom.put(host, b"x"));
            let copies: Vec<(&str, usize, &str)> = files.iter().map(|(r, h)| (r.as_str(), 1, h.as_str())).collect();
            let names = animated(&rom, &Parts::default(), &copies, DEF).1.unwrap();
            // (the mod's own file's name is the mod's word, its actor and its place)
            names.iter().map(|n| if n.ends_with("_N_A4") { "c".to_owned() } else { n.clone() }).collect::<Vec<_>>()
        };
        assert_eq!(of(&["A", "B", "Y", "Z"]), ["A", "B", "c", "Own", "Y", "Z"]);
        assert_eq!(of(&["B", "Z"]), ["B", "c", "Own", "Z"], "the first of them missing");
        assert_eq!(of(&[]), ["c", "Own"]);
    }

    #[test]
    fn made_animation_files_of_copies_of_two_mods_and_of_an_actor_with_none() {
        let mut rom = animated_game();
        let host = |rom: &MemRom, n: &str| rom.put(&format!("/mods/1/{n}"), b"x");
        ["A", "B"].iter().for_each(|n| host(&rom, n));
        let (a, b) = (("Model/A.anim.bfres.zs", 1, "/mods/1/A"), ("Model/B.anim.bfres.zs", 1, "/mods/1/B"));
        let of = |rom: &MemRom, copies: &[(&str, usize, &str)], mods: &[&[(&str, &str)]]| {
            animated(rom, &Parts::default(), copies, mods).1
        };
        let some = |names: &[&str]| Some(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());

        // a copy of the mod's own actor has that one's list, with what was made of it
        let copy: &[&[(&str, &str)]] = &[&[
            ("actor", r#"{"id": "One", "from": "Obj_A", "animations": [{"made": "A"}]}"#),
            ("actor", r#"{"id": "Two", "from": "{}", "animations": [{"made": "B"}]}"#),
        ]];
        assert_eq!(of(&rom, &[a, b], copy), some(&["B", "A", "Own"]));
        assert_eq!(of(&rom, &[b], copy), some(&["B", "Own"]));
        assert_eq!(of(&rom, &[a], copy), some(&["A", "Own"]));

        // two mods' changes of one game actor: the one's missing file takes nothing from the other
        let two: &[&[(&str, &str)]] = &[
            &[("changeActor", r#"{"actor": "Obj_A", "animations": [{"made": "A"}]}"#)],
            &[("changeActor", r#"{"actor": "Obj_A", "animations": [{"made": "B"}]}"#)],
        ];
        assert_eq!(of(&rom, &[a, b], two), some(&["B", "A", "Own"]));
        assert_eq!(of(&rom, &[a], two), some(&["A", "Own"]));
        assert_eq!(of(&rom, &[b], two), some(&["B", "Own"]));

        // an actor with no list gets one of the files that are there, or none at all
        let (component, row) = ("Component/Animation/Obj_A.engine__component__AnimationParam.bgyml", ACTOR_INFO);
        let pack = rom.game["Pack/Actor/Obj_A.pack.zs"].clone();
        let bare = byml(&[("Other", Node::Int(1))]);
        let pack = sarc::put(&pack, &[Put { name: component, data: &bare, only_replace: true }], PART_MAX);
        rom.game.insert("Pack/Actor/Obj_A.pack.zs".into(), pack.unwrap().archive.unwrap());
        let mut only_id = Dict::new();
        only_id.insert("__RowId", Node::string("Obj_A"));
        let table = Document { big_endian: false, version: 7, root: Some(Node::Array(vec![Node::Dict(only_id)])) };
        rom.game.insert(row.into(), table.write().unwrap());
        let ab: &[&[(&str, &str)]] =
            &[&[("actor", r#"{"id": "N", "from": "Obj_A", "animations": [{"made": "A"}, {"made": "B"}]}"#)]];
        assert_eq!(of(&rom, &[a, b], ab), some(&["A", "B"]));
        assert_eq!(of(&rom, &[b], ab), some(&["B"]), "its first missing: the list is made at the second");
        assert_eq!(of(&rom, &[], ab), None);
    }

    /// While the layers are held, the made animation file is removed, whole or the patch that makes it: the pack and the
    /// row that name it are the game's own again.
    #[test]
    fn what_names_a_made_animation_file_goes_with_it() {
        let rom = animated_game();
        let rel = "Model/Boss.anim.bfres.zs";
        let whole = PathBuf::from("/mods/2/boss");
        rom.put("/mods/2/boss", b"whole");
        let from = [game_file("Model/Own.anim.bfres.zs", &rom.game["Model/Own.anim.bfres.zs"])];
        let patch = asset_from(&rom, 1, rel, &from, b"the mod's own animation file");
        let change: &[&[(&str, &str)]] =
            &[&[("changeActor", r#"{"actor": "Obj_A", "animations": [{"made": "Boss"}]}"#)]];
        for (file, assets) in [(whole.clone(), vec![]), (patch.host.clone(), vec![patch])] {
            let (mut parts, actor) = staged(&rom, change);
            parts.assets = assets;
            let layers = Layers::new();
            let mut t = layers.builder();
            if file == whole {
                t.add(&layers::key(rel), &file, rel, 1, 1, false, 2);
            }
            merge(&mut t, &parts, &rom, Path::new("/g/modcache"), &name);
            let named = Some(vec!["Boss".to_owned(), "Own".to_owned()]);
            assert_eq!(animations_of(&rom, &t, &actor), [named.clone(), named], "{file:?}");
            t.publish();
            layers.enable_rebuilds();
            let mut t = layers.rebuild().unwrap();
            t.drop_gone(|p| p == file);
            let own = Some(vec!["Own".to_owned()]);
            assert_eq!(animations_of(&rom, &t, &actor), [own.clone(), own], "{file:?}");
        }
    }

    /// A typed patch that makes a new file at the path (of a table: no animation file) does so after the row's list is
    /// written and before the component's: neither names it.
    #[test]
    fn a_file_a_typed_patch_makes_is_in_neither_of_an_actors_lists() {
        let rom = animated_game();
        let rel = "Model/Boss.anim.bfres.zs";
        let text = format!(
            r#"{{"target": "{rel}", "from": "{ACTOR_INFO}",
                "rows": [{{"op": "add", "key": "Obj_A", "path": "X", "value": 1}}]}}"#
        );
        rom.put("/mods/1/patches/boss.json", text.as_bytes());
        for def in [
            ("actor", r#"{"id": "N", "from": "Obj_A", "animations": [{"made": "Boss"}]}"#),
            ("changeActor", r#"{"actor": "Obj_A", "animations": [{"made": "Boss"}]}"#),
        ] {
            let (mut parts, actor) = staged(&rom, &[&[def]]);
            let host = PathBuf::from("/mods/1/patches/boss.json");
            parts.patches.push(PatchFile { layer: 1, name: "patches/boss.json".into(), host, text: None });
            let layers = Layers::new();
            let mut b = layers.builder();
            merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            assert!(b.find(&layers::key(rel)).is_some_and(|e| e.made().is_some()), "the patch makes its file");
            let own = Some(vec!["Own".to_owned()]);
            assert_eq!(animations_of(&rom, &b, &actor), [own.clone(), own], "{}", def.0);
        }
    }

    #[test]
    fn a_mods_own_patch_file_may_have_the_condition_as_a_note() {
        let text = br#"{"target": "A/b.bgyml", "ops": [{"op": "set", "path": "A", "value": 1, "$ifFile": "a note"}]}"#;
        let mut patch = Patch::parse(text).unwrap();
        for theirs in ["patches/x.json", "patches/rows-ActorInfo.json", "content/patches/patch-0.json"] {
            assert!(without_absent(&mut patch, theirs, |_| false).is_empty());
            assert_eq!(patch.ops.len(), 1);
        }
        assert_eq!(without_absent(&mut patch, "content/patches/rows-ActorInfo.json", |_| false).len(), 1);
        assert!(patch.ops.is_empty());
    }

    const PACK_A: &str = "Pack/Actor/A.pack.zs";
    const COPIES: [(&str, usize, &str); 2] =
        [(PACK_A, 1, "/mods/1/romfs/Pack/Actor/A.pack.zs"), (PACK_A, 2, "/mods/2/romfs/Pack/Actor/A.pack.zs")];

    /// A mod's asset patch of `rel` (made of `from` and `to`) put at `/mods/<layer>/romfs/<rel>.lspatch`.
    fn asset(rom: &MemRom, layer: usize, rel: &str, from: &[u8], to: &[u8]) -> AssetPatch {
        let host = PathBuf::from(format!("/mods/{layer}/romfs/{rel}.lspatch"));
        rom.put(host.to_str().unwrap(), &crate::binpatch::make(from, to).unwrap());
        AssetPatch { layer, rel: rel.to_owned(), host, onto: None }
    }

    fn ext(rom: &MemRom, layer: usize, rel: &str, kind: ExtKind, bytes: &[u8]) -> ExtFile {
        let end = if kind == ExtKind::Ips { "ips" } else { "stub" };
        let host = PathBuf::from(format!("/mods/{layer}/romfs_ext/{rel}.{end}"));
        rom.put(host.to_str().unwrap(), bytes);
        ExtFile { layer, rel: rel.to_owned(), kind, host }
    }

    #[test]
    fn romfs_ext_ips_patches_and_stubs_apply_as_on_the_emulators() {
        let mut rom = MemRom::default();
        rom.game.insert("UI/a.bin".into(), b"0123456789".to_vec());
        rom.game.insert("UI/b.bin".into(), b"bbbb".to_vec());
        rom.game.insert("UI/gone.bin".into(), b"g".to_vec());
        rom.game.insert("Old/x.bin".into(), b"x".to_vec());
        rom.put("/mods/1/romfs/UI/b.bin", b"BBBBBB");
        let ips = |at: u8, data: &[u8]| [&b"PATCH"[..], &[0, 0, at, 0, data.len() as u8], data, b"EOF"].concat();
        let parts = Parts {
            ext: vec![
                ext(&rom, 1, "UI/a.bin", ExtKind::Ips, &ips(0, b"lost")),
                ext(&rom, 2, "UI/a.bin", ExtKind::Ips, &ips(2, b"AB")),
                ext(&rom, 2, "UI/b.bin", ExtKind::Ips, &ips(4, b"XYZ")),
                ext(&rom, 1, "UI/gone.bin", ExtKind::Stub, b""),
                ext(&rom, 1, "Old", ExtKind::Stub, b""),
                ext(&rom, 1, "UI/c.bin", ExtKind::Ips, b"not ips"),
            ],
            ..Parts::default()
        };
        let layers = Layers::new();
        let mut b = layers.builder();
        b.add(&layers::key("UI/b.bin"), Path::new("/mods/1/romfs/UI/b.bin"), "UI/b.bin", 6, 1, false, 1);
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let served = |rel: &str| b.find(&layers::key(rel)).and_then(|e| e.served()).and_then(|p| rom.host(p, false));
        assert_eq!(served("UI/a.bin").unwrap(), b"01AB456789", "the last mod's patch alone, on the game's bytes");
        assert_eq!(served("UI/b.bin").unwrap(), b"BBBBXY", "on the mod's copy, cut at its end");
        assert_eq!(served("UI/gone.bin"), None, "removed");
        assert!(b.find(&layers::key("UI/gone.bin")).unwrap().served().unwrap().starts_with("/mods/1/romfs_ext"));
        assert_eq!(out.counts[&1].ext_failed, 1, "a file the game lacks");
        let mut b0 = layers.builder();
        b0.add(&layers::key("UI/b.bin"), Path::new("/mods/1/romfs/UI/b.bin"), "UI/b.bin", 6, 1, false, 1);
        let again = merge(&mut b0, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(again.written, 0, "found made: not applied again");
        b.publish();
        assert!(layers.resolve("Old/x.bin").is_some_and(|p| p.starts_with("/mods/1/romfs_ext/Old.stub")), "a folder");
        assert!(layers.resolve("Oldx.bin").is_none());
        assert!(layers.resolve("Old").is_some(), "the folder itself too");
        // (a rebuild without the stub, and one whose stub file is gone: the folder is a change, served again)
        layers.enable_rebuilds();
        let b2 = layers.rebuild().unwrap();
        assert!(b2.changes().iter().any(|c| c.key == "old" && c.whole_folder && c.now.is_none()));
        drop(b2);
        let mut b3 = layers.rebuild().unwrap();
        let changes = b3.drop_gone(|p| p.ends_with("Old.stub"));
        assert!(changes.iter().any(|c| c.key == "old" && c.now.is_none()));
        b3.publish();
        assert!(layers.resolve("Old/x.bin").is_none());
    }

    #[test]
    fn an_asset_patch_serves_the_game_file_patched_as_its_mods_copy() {
        let mut rom = MemRom::default();
        let game: Vec<u8> = (0..4000u32).flat_map(u32::to_le_bytes).collect();
        rom.game.insert("Data/Table.bin".into(), game.clone());
        let mut edited = game.clone();
        edited[100..104].copy_from_slice(b"MOD!");
        let parts = Parts { assets: vec![asset(&rom, 1, "Data/Table.bin", &game, &edited)], ..Parts::default() };
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let e = b.find(&layers::key("Data/Table.bin")).unwrap();
        let top = e.top().expect("the mod's copy");
        assert!(top.made && top.layer == 1 && top.host.starts_with("/g/modcache/files"));
        assert_eq!(rom.host(&top.host, false).unwrap(), edited);
        assert_eq!((out.counts[&1].assets, out.counts[&1].assets_failed, out.written), (1, 0, 1));
        assert!(out.used.contains(&top.host));
        // (the next start finds it made)
        let mut b = layers.builder();
        let again = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((again.written, again.served), (0, 1));
        // (a mod above it that ships the file whole is served; one below it is not)
        let mut b = layers.builder();
        rom.put("/mods/2/romfs/Data/Table.bin", b"whole");
        b.add(
            &layers::key("Data/Table.bin"),
            Path::new("/mods/2/romfs/Data/Table.bin"),
            "Data/Table.bin",
            5,
            1,
            false,
            2,
        );
        merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let e = b.find(&layers::key("Data/Table.bin")).unwrap();
        assert_eq!(e.copies().iter().map(|c| c.layer).collect::<Vec<_>>(), [1, 2]);
        let mut b = layers.builder();
        b.add(
            &layers::key("Data/Table.bin"),
            Path::new("/mods/2/romfs/Data/Table.bin"),
            "Data/Table.bin",
            5,
            1,
            false,
            0,
        );
        merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert!(b.find(&layers::key("Data/Table.bin")).unwrap().top().unwrap().made);
    }

    /// Longshot's own patch (named under [`OWN`], applied at the top mod's layer, as `api::map_hold`'s arrival hold
    /// is): its wait loop applies, its events are Longshot's, and it counts for no mod, a failing op of its neither
    /// (the Mods tab never blames the top mod for it; its line names Longshot).
    #[test]
    fn longshot_s_own_flow_patch_applies_its_hold_and_counts_for_no_mod() {
        let target = "Event/EventFlow/MadeUp.bfevfl.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), crate::evfl::tests::made_up_flow());
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/tune.json",
            r#"{"target": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
                {"op": "action", "id": "Tune", "actor": "EventSystemActor", "action": "EventWait", "next": "End1"}]}"#,
        );
        let hold = r#"{"target": "Event/EventFlow/MadeUp.bfevfl.zs", "flow": [
            {"op": "action", "id": "HoldFadeIn", "actor": "UISystemActor", "action": "EventEventFadeIn", "next": "@Talk"},
            {"op": "action", "id": "HoldWait", "actor": "EventSystemActor", "action": "EventWait",
             "params": {"Frames": 1, "IsWaitEnd": true}, "next": "HoldFadeIn"},
            {"op": "branch", "id": "HoldStill", "before": "HoldFadeIn", "flag": "Test.Flag", "then": "HoldWait"},
            {"op": "action", "id": "HoldFadeOut", "actor": "UISystemActor", "action": "EventEventFadeOut",
             "next": "HoldWait"},
            {"op": "branch", "id": "Held", "before": "@Talk", "flag": "Test.Flag", "then": "HoldFadeOut"},
            {"op": "branch", "id": "Bad", "before": "Nope", "flag": "Test.Flag", "then": "End1"}]}"#;
        parts.patches.push(PatchFile {
            layer: 1,
            name: format!("{OWN}hold.json"),
            host: "/g/modcache/hold.json".into(),
            text: Some(hold.as_bytes().to_vec()),
        });
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let flow = b.find(&layers::key(target)).and_then(|e| e.served().map(Path::to_owned)).expect("the flow is made");
        let flow = rom.host(&flow, false).expect("written");
        let has = |s: &str| flow.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(has("longshot.HoldStill") && has("longshot.Held") && has("longshot.HoldWait"), "the hold, whole");
        assert!(!has("mod1.Hold"), "Longshot's events, not the top mod's");
        assert!(has("mod1.Tune"), "the mod's own patch beside it");
        let c = &out.counts[&1];
        assert_eq!((c.patch_files, c.patch_failed, c.patched), (1, 0, 1), "the mod's own file alone: {c:?}");
        let c = &out.own;
        assert_eq!((c.patch_files, c.patch_failed, c.patched), (1, 1, 1), "Longshot's, one op failed: {c:?}");
    }

    /// A patch counts as applied once the file it makes is served: one that cannot be written (a full disk) does not.
    #[test]
    fn a_patch_whose_file_cannot_be_written_is_not_counted_as_applied() {
        let target = "Event/EventFlow/MadeUp.bfevfl.zs";
        let mut rom = MemRom::default();
        rom.game.insert(target.into(), crate::evfl::tests::made_up_flow());
        let text = format!(
            r#"{{"target": "{target}", "flow": [
            {{"op": "action", "id": "Wait", "actor": "EventSystemActor", "action": "EventWait", "next": "End1"}}]}}"#
        );
        let file = |name: String| PatchFile {
            layer: 1,
            name,
            host: "/g/modcache/x.json".into(),
            text: Some(text.as_bytes().to_vec()),
        };
        let parts =
            Parts { patches: vec![file(format!("{OWN}a.json")), file("patches/b.json".into())], ..Parts::default() };
        let run = |rom: &MemRom| {
            let layers = Layers::new();
            let mut b = layers.builder();
            let out = merge(&mut b, &parts, rom, Path::new("/g/modcache"), &name);
            let served = b.find(&layers::key(target)).is_some_and(|e| e.served().is_some());
            (served, out.own.patched, out.counts[&1].patched)
        };
        rom.fail_write.set(true);
        assert_eq!(run(&rom), (false, 0, 0));
        rom.fail_write.set(false);
        assert_eq!(run(&rom), (true, 1, 1), "the disk has room again");
    }

    /// Longshot's own made file goes under its bytes' hash: a rebuild that is dropped leaves the file served as it
    /// was, and one that is published is a change of the path.
    #[test]
    fn longshots_own_file_is_never_written_over_the_one_served() {
        let rel = "Sequence/A.ainb";
        let mut rom = MemRom::default();
        rom.game.insert(rel.into(), b"game".to_vec());
        let (cache, key) = (Path::new("/g/modcache"), layers::key(rel));
        let layers = Layers::new();
        let mut b = layers.builder();
        let mut out = Merged::default();
        assert!(serve_own(&mut b, &rom, cache, &mut out, rel, b"one"));
        b.publish();
        let live = layers.resolve(rel).expect("served");
        assert!(out.used.contains(&live), "a sweep keeps it");
        layers.enable_rebuilds();
        for publish in [false, true] {
            let mut b = layers.rebuild().unwrap();
            assert!(serve_own(&mut b, &rom, cache, &mut Merged::default(), rel, b"two"));
            assert_eq!(rom.host(&live, false).as_deref(), Some(&b"one"[..]), "the running game's");
            assert_eq!(b.changes().iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), [key.as_str()]);
            if publish {
                b.publish();
            }
        }
        assert_eq!(rom.host(&layers.resolve(rel).unwrap(), false).as_deref(), Some(&b"two"[..]));
        // (the same bytes: the same file, no change)
        let mut b = layers.rebuild().unwrap();
        assert!(serve_own(&mut b, &rom, cache, &mut Merged::default(), rel, b"two"));
        assert!(b.changes().is_empty());
        rom.fail_write.set(true);
        assert!(!serve_own(&mut b, &rom, cache, &mut Merged::default(), rel, b"three"), "not written: not served");
    }

    #[test]
    fn an_asset_patch_applies_onto_the_copy_an_alias_made() {
        // (the game's file, and the mod's content stage's copy of it at a path the game has not: an alias's)
        let mut rom = MemRom::default();
        let game: Vec<u8> = (0..4000u32).flat_map(u32::to_le_bytes).collect();
        rom.game.insert("Data/Old.bin".into(), game.clone());
        let copy = "/cache/content/k/romfs/Data/New.bin";
        rom.put(copy, &game);
        let mut edited = game.clone();
        edited[200..204].copy_from_slice(b"NEW!");
        let mut patch = asset(&rom, 1, "Data/New.bin", &game, &edited);
        patch.onto = Some(PathBuf::from(copy));
        let parts = Parts { assets: vec![patch.clone()], ..Parts::default() };
        let layers = Layers::new();
        let with_copy = || {
            let mut b = layers.builder();
            b.add(&layers::key("Data/New.bin"), Path::new(copy), "Data/New.bin", 16000, 1, false, 1);
            b
        };
        let mut b = with_copy();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let e = b.find(&layers::key("Data/New.bin")).unwrap();
        assert_eq!(e.copies().len(), 1, "the made file in the copy's place");
        let top = e.top().unwrap();
        assert!(top.made && top.layer == 1 && top.host.starts_with("/g/modcache/files"));
        assert_eq!(rom.host(&top.host, false).unwrap(), edited);
        assert_eq!((out.counts[&1].assets, out.counts[&1].assets_failed), (1, 0));

        // (without the copy to apply onto, the game has no file there: as before, not applied)
        let bare = Parts { assets: vec![asset(&rom, 1, "Data/New.bin", &game, &edited)], ..Parts::default() };
        let mut b = with_copy();
        let out = merge(&mut b, &bare, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(out.counts[&1].assets_failed, 1);
        assert!(!b.find(&layers::key("Data/New.bin")).unwrap().top().unwrap().made);

        // (a patch made from other bytes than the copy's is refused by its hash, the copy served as it is)
        let wrong = vec![7u8; 16000];
        let mut other = asset(&rom, 1, "Data/New.bin", &wrong, &edited);
        other.onto = Some(PathBuf::from(copy));
        let mut b = with_copy();
        let out =
            merge(&mut b, &Parts { assets: vec![other], ..Parts::default() }, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(out.counts[&1].assets_failed, 1);
        assert_eq!(b.find(&layers::key("Data/New.bin")).unwrap().top().unwrap().host, Path::new(copy));

        // (the mod shipping the file whole as well: that file is served, the patch not applied)
        rom.put("/mods/1/romfs/Data/New.bin", b"whole");
        let mut b = with_copy();
        b.add(&layers::key("Data/New.bin"), Path::new("/mods/1/romfs/Data/New.bin"), "Data/New.bin", 5, 1, false, 1);
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(out.counts[&1].assets_failed, 1);

        // (a hot reload that cannot rebuild, its patch removed: the made file is dropped, and the alias's copy it took
        // the place of is served again, not the game's nothing)
        // (the patch file written again: the one of other bytes above took its place)
        let patch = asset(&rom, 1, "Data/New.bin", &game, &edited);
        let parts =
            Parts { assets: vec![AssetPatch { onto: Some(PathBuf::from(copy)), ..patch.clone() }], ..Parts::default() };
        let layers = Layers::new();
        let mut b = layers.builder();
        b.add(&layers::key("Data/New.bin"), Path::new(copy), "Data/New.bin", 16000, 1, false, 1);
        merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        b.publish();
        assert!(layers.resolve("Data/New.bin").is_some_and(|p| p.starts_with("/g/modcache/files")));
        layers.enable_rebuilds();
        let mut b = layers.rebuild().unwrap();
        let changes = b.drop_gone(|p| p == patch.host);
        assert!(changes.iter().any(|c| c.key == layers::key("Data/New.bin")), "{changes:?}");
        b.publish();
        assert_eq!(layers.resolve("Data/New.bin").as_deref(), Some(Path::new(copy)));

        // (a higher mod serving the path whole: it wins, and still wins once the lower mod's patch is removed in such a
        // reload, rather than the alias's copy put back under it)
        rom.put("/mods/2/romfs/Data/New.bin", b"higher");
        let layers = Layers::new();
        let mut b = layers.builder();
        b.add(&layers::key("Data/New.bin"), Path::new(copy), "Data/New.bin", 16000, 1, false, 1);
        b.add(&layers::key("Data/New.bin"), Path::new("/mods/2/romfs/Data/New.bin"), "Data/New.bin", 6, 1, false, 2);
        merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        b.publish();
        let higher = Path::new("/mods/2/romfs/Data/New.bin");
        assert_eq!(layers.resolve("Data/New.bin").as_deref(), Some(higher));
        layers.enable_rebuilds();
        let mut b = layers.rebuild().unwrap();
        b.drop_gone(|p| p == patch.host);
        b.publish();
        assert_eq!(layers.resolve("Data/New.bin").as_deref(), Some(higher));
    }

    /// A mod's asset patch at `rel` made of `from`, each source named, put where [`asset`] puts one.
    fn asset_from(rom: &MemRom, layer: usize, rel: &str, from: &[crate::binpatch::Given<'_>], to: &[u8]) -> AssetPatch {
        let host = PathBuf::from(format!("/mods/{layer}/romfs/{rel}.lspatch"));
        rom.put(host.to_str().unwrap(), &crate::binpatch::make_from(from, to).unwrap());
        AssetPatch { layer, rel: rel.to_owned(), host, onto: None }
    }

    fn game_file<'a>(path: &'a str, data: &'a [u8]) -> crate::binpatch::Given<'a> {
        crate::binpatch::Given { kind: crate::binpatch::Kind::Game, path, data }
    }

    fn own_file<'a>(path: &'a str, data: &'a [u8]) -> crate::binpatch::Given<'a> {
        crate::binpatch::Given { kind: crate::binpatch::Kind::Mine, path, data }
    }

    /// Two game files (one a `.zs`), a new file put together from both, and one made of that new file.
    fn put_together() -> (MemRom, Parts, Vec<u8>, Vec<u8>) {
        let mut rom = MemRom::default();
        let a: Vec<u8> = (0..4000u32).flat_map(u32::to_le_bytes).collect();
        let b: Vec<u8> = (9000..12_000u32).flat_map(u32::to_le_bytes).collect();
        rom.game.insert("Model/A.bin.zs".into(), a.clone());
        rom.game.insert("Model/B.bin".into(), b.clone());
        // (the build's PC wording of a source is not what a patch is made of)
        rom.reworded.insert("Model/A.bin.zs".into(), b"reworded".to_vec());
        let both = [&a[..9_000], b"the mod's", &b[4_000..]].concat();
        let mut next = both.clone();
        next[9_000..9_009].copy_from_slice(b"THE NEXT!");
        // (the later file first in the list: the order they are made in is the sources')
        let assets = vec![
            asset_from(&rom, 1, "Model/Next.bin.zs", &[own_file("model/both.bin", &both)], &next),
            asset_from(
                &rom,
                1,
                "Model/Both.bin",
                &[game_file("model/a.BIN.zs", &a), game_file("Model/B.bin", &b)],
                &both,
            ),
        ];
        (rom, Parts { assets, ..Parts::default() }, both, next)
    }

    #[test]
    fn an_asset_patch_makes_a_new_file_from_several_and_another_from_that() {
        let (rom, parts, both, next) = put_together();
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.counts[&1].assets, out.counts[&1].assets_failed, out.written, out.served), (2, 0, 2, 2));
        let served = |b: &Builder<'_>, rel: &str| b.find(&layers::key(rel)).unwrap().top().unwrap().host.clone();
        assert_eq!(rom.host(&served(&b, "Model/Both.bin"), false).unwrap(), both);
        assert_eq!(rom.host(&served(&b, "Model/Next.bin.zs"), true).unwrap(), next);
        let host = served(&b, "Model/Both.bin");
        b.publish();
        // (both listed in the folder, by their own names)
        let mut names: Vec<String> = layers.dir_extras("Model", None).into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, ["Both.bin", "Next.bin.zs"]);
        // (the next start finds both made; one damaged is made again)
        let again = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((again.written, again.served), (0, 2));
        rom.put(host.to_str().unwrap(), &both[..99]);
        let again = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((again.written, again.served), (1, 2));

        // (the first patch removed while the layers are held: what is made of its file goes too)
        layers.enable_rebuilds();
        let mut b = layers.rebuild().unwrap();
        let gone = parts.assets[1].host.clone();
        b.drop_gone(|p| p == gone);
        b.publish();
        assert!(layers.resolve("Model/Both.bin").is_none() && layers.resolve("Model/Next.bin.zs").is_none());
    }

    #[test]
    fn a_file_kept_from_an_earlier_start_does_not_hide_a_source_that_changed() {
        let (mut rom, parts, ..) = put_together();
        let layers = Layers::new();
        merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        // (a game update that changes the second source and keeps its size: both files are still in the cache)
        rom.game.get_mut("Model/B.bin").unwrap()[0] ^= 1;
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.served, out.counts[&1].assets_failed), (0, 2));
        assert!(b.find("model/both.bin").is_none() && b.find("model/next.bin.zs").is_none());
        // (the first patch taken out of the mod: the second is not made of what the cache has)
        rom.game.get_mut("Model/B.bin").unwrap()[0] ^= 1;
        let one = Parts { assets: vec![parts.assets[0].clone()], ..Parts::default() };
        let out = merge(&mut layers.builder(), &one, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.served, out.counts[&1].assets_failed), (0, 1));
    }

    #[test]
    fn a_patchs_sources_are_its_own_mods_whatever_other_mods_serve() {
        let (rom, mut parts, both, next) = put_together();
        // (a mod above and one below that ship the first file, and one below with a patch of its own at the path)
        for l in [0, 2] {
            rom.put(&format!("/mods/{l}/romfs/Model/Both.bin"), b"other");
        }
        parts.assets.push(asset_from(&rom, 3, "Model/Next.bin.zs", &[own_file("Model/Both.bin", &both)], &both));
        let layers = Layers::new();
        let mut b = layers.builder();
        for l in [0, 2] {
            let host = format!("/mods/{l}/romfs/Model/Both.bin");
            b.add("model/both.bin", Path::new(&host), "Model/Both.bin", 5, 1, false, l);
        }
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let e = b.find("model/both.bin").unwrap();
        assert_eq!(e.top().unwrap().layer, 2, "the last mod's copy is served");
        let top = b.find("model/next.bin.zs").unwrap().top().unwrap();
        assert_eq!((top.layer, rom.host(&top.host, true).unwrap()), (1, next));
        // (the third mod has no patch of the source: another mod's is none of its own)
        assert_eq!((out.counts[&1].assets_failed, out.counts[&3].assets_failed), (0, 1));
    }

    #[test]
    fn a_typed_patch_changes_a_file_put_together_from_several() {
        let mut rom = MemRom::default();
        let a = byml(&[("Life", Node::Int(4)), ("Name", Node::Int(1))]);
        rom.game.insert("Data/A.byml".into(), a.clone());
        rom.game.insert("Data/B.bin".into(), vec![3; 64]);
        let new = byml(&[("Life", Node::Int(8)), ("Name", Node::Int(1))]);
        let from = [game_file("Data/A.byml", &a), game_file("Data/B.bin", &[3; 64])];
        let mut parts = Parts { assets: vec![asset_from(&rom, 1, "Data/New.byml", &from, &new)], ..Parts::default() };
        // (a patch of it; and one that would make the file from another where there is none, which there is)
        let text =
            r#"{"target": "Data/New.byml", "from": "Data/A.byml", "ops": [{"op": "set", "path": "Name", "value": 7}]}"#;
        patch(&rom, &mut parts, 2, "patches/x.json", text);
        let out = run(&rom, &parts, &[], &["Data/New.byml"]);
        let made = out[0].as_ref().unwrap();
        assert_eq!((field(made, "Life"), field(made, "Name")), (Node::Int(8), Node::Int(7)));
    }

    #[test]
    fn a_patch_that_names_its_sources_takes_the_place_of_an_aliass_copy() {
        let (rom, mut parts, both, _) = put_together();
        let copy = "/cache/content/k/romfs/Model/Both.bin";
        rom.put(copy, b"an alias's copy");
        parts.assets[1].onto = Some(PathBuf::from(copy));
        let layers = Layers::new();
        let with_copy = || {
            let mut b = layers.builder();
            b.add("model/both.bin", Path::new(copy), "Model/Both.bin", 15, 1, false, 1);
            b
        };
        let mut b = with_copy();
        merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let e = b.find("model/both.bin").unwrap();
        assert_eq!((e.copies().len(), rom.host(&e.top().unwrap().host, false).unwrap()), (1, both));
        // (refused: the copy is served, and is no source)
        rom.put(parts.assets[1].host.to_str().unwrap(), b"LSPATCH\0 cut short");
        let mut b = with_copy();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(b.find("model/both.bin").unwrap().top().unwrap().host, Path::new(copy));
        assert_eq!(out.counts[&1].assets_failed, 2);
    }

    #[test]
    fn a_game_update_that_keeps_a_files_size_makes_its_patched_file_again() {
        let mut rom = MemRom::default();
        let game: Vec<u8> = (0..4000u32).flat_map(u32::to_le_bytes).collect();
        rom.game.insert("Data/Table.bin".into(), game.clone());
        let mut edited = game.clone();
        edited[100..104].copy_from_slice(b"MOD!");
        let parts = Parts { assets: vec![asset(&rom, 1, "Data/Table.bin", &game, &edited)], ..Parts::default() };
        let layers = Layers::new();
        let first = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(first.written, 1);
        // (the update: the same size, other bytes; the cached file is not taken, and the patch says why)
        let mut updated = game.clone();
        updated[2000] ^= 0xff;
        rom.game.insert("Data/Table.bin".into(), updated);
        let mut b = layers.builder();
        let again = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((again.served, again.counts[&1].assets_failed), (0, 1));
    }

    #[test]
    fn a_game_update_that_keeps_an_archives_size_makes_it_again() {
        let mut rom = two_copies();
        rom.build = "0100aaaa".into();
        let first = run(&rom, &Parts::default(), &COPIES, &[PACK_A]);
        assert_eq!(sarc::find(first[0].as_ref().unwrap(), b"a").unwrap(), [&b"A1"[..]]);
        // (the update: other bytes in a file of the same size, and another build)
        let pack = sarc::build(&[("a", b"Z"), ("b", b"B"), ("c", b"C")]).unwrap();
        assert_eq!(pack.len(), rom.game[PACK_A].len());
        rom.game.insert(PACK_A.into(), pack);
        rom.build = "0100bbbb".into();
        let after = run(&rom, &Parts::default(), &COPIES, &[PACK_A]);
        // (both copies now change `a` from the game's and the lower in the list wins it: nothing of mod1's is left, so
        // mod2's whole copy is served, not the archive made of the old game)
        assert_eq!(after[0], None, "made of the updated game's");
    }

    #[test]
    fn a_game_update_that_keeps_the_packs_sizes_looks_into_them_again() {
        let member = "Component/X.bgyml";
        let param = byml(&[("Life", Node::Int(4))]);
        let mut rom = MemRom { build: "0100aaaa".into(), ..MemRom::default() };
        rom.game.insert("Pack/Actor/A.pack.zs".into(), sarc::build(&[(member, &param)]).unwrap());
        rom.game.insert("Pack/Actor/B.pack.zs".into(), sarc::build(&[("Component/Y.bgyml", &param)]).unwrap());
        let mut parts = Parts::default();
        let text = format!(r#"{{"target": "{member}", "ops": [{{"op": "set", "path": "Life", "value": 20}}]}}"#);
        patch(&rom, &mut parts, 1, "patches/x.json", &text);
        let packs = ["Pack/Actor/A.pack.zs", "Pack/Actor/B.pack.zs"];
        let first = run(&rom, &parts, &[], &packs);
        assert!(first[0].is_some() && first[1].is_none());
        // (the update moves the member to the other pack; the packs keep their sizes)
        rom.game.insert("Pack/Actor/A.pack.zs".into(), sarc::build(&[("Component/Y.bgyml", &param)]).unwrap());
        rom.game.insert("Pack/Actor/B.pack.zs".into(), sarc::build(&[(member, &param)]).unwrap());
        rom.build = "0100bbbb".into();
        let after = run(&rom, &parts, &[], &packs);
        assert_eq!(after[0], None, "it no longer carries the member");
        let pack = after[1].as_ref().expect("the pack that carries it now is made");
        assert_eq!(field(sarc::find(pack, member.as_bytes()).unwrap()[0], "Life"), Node::Int(20));
    }

    #[test]
    fn a_patched_file_is_listed_by_its_own_name() {
        let mut rom = MemRom::default();
        rom.game.insert("Data/Table.bin".into(), vec![1; 100]);
        let parts = Parts { assets: vec![asset(&rom, 1, "Data/Table.bin", &[1; 100], &[2; 100])], ..Parts::default() };
        let layers = Layers::new();
        let mut b = layers.builder();
        merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        b.publish();
        let names: Vec<String> = layers.dir_extras("Data", None).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Table.bin"], "never the made file's name in modcache/");
    }

    #[test]
    fn a_damaged_made_file_is_made_again_and_the_original_is_the_games_own() {
        let mut rom = MemRom::default();
        let game: Vec<u8> = (0..4000u32).flat_map(u32::to_le_bytes).collect();
        rom.game.insert("Mals/Text.bin".into(), game.clone());
        // (the build's PC wording of the same file: what typed patches see, not what an asset patch is made from)
        rom.reworded.insert("Mals/Text.bin".into(), b"reworded".to_vec());
        let mut edited = game.clone();
        edited[9] = 1;
        let parts = Parts { assets: vec![asset(&rom, 1, "Mals/Text.bin", &game, &edited)], ..Parts::default() };
        let layers = Layers::new();
        let mut b = layers.builder();
        let first = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((first.written, first.counts[&1].assets_failed), (1, 0));
        let made = b.find(&layers::key("Mals/Text.bin")).unwrap().top().unwrap().host.clone();
        rom.put(made.to_str().unwrap(), &edited[..100]);
        let again = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!(again.written, 1, "cut short: made again");
        assert_eq!(rom.host(&made, false).unwrap(), edited);
    }

    #[test]
    fn an_asset_patch_of_another_game_version_is_not_applied() {
        let mut rom = MemRom::default();
        let old = vec![7u8; 5000];
        let mut updated = old.clone();
        updated[4000] = 8;
        rom.game.insert("Data/Table.bin".into(), updated);
        let parts = Parts { assets: vec![asset(&rom, 1, "Data/Table.bin", &old, &[1, 2, 3])], ..Parts::default() };
        rom.put("/mods/1/romfs/Other.bin.lspatch", b"LSPATCH\0 cut short");
        let mut parts = parts;
        parts.assets.push(AssetPatch {
            layer: 1,
            rel: "Other.bin".into(),
            host: "/mods/1/romfs/Other.bin.lspatch".into(),
            onto: None,
        });
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert!(b.find(&layers::key("Data/Table.bin")).is_none(), "the game's own file is served");
        assert_eq!((out.counts[&1].assets, out.counts[&1].assets_failed, out.written), (2, 2, 0));
    }

    #[test]
    fn an_asset_patched_archive_is_merged_with_another_mods_copy_and_member_files() {
        let mut rom = MemRom::default();
        let game = sarc::build(&[("a", b"A"), ("b", b"B"), ("c", b"C")]).unwrap();
        rom.game.insert(PACK_A.into(), game.clone());
        let patched = sarc::build(&[("a", b"A1"), ("b", b"B"), ("c", b"C")]).unwrap();
        rom.put("/mods/2/romfs/Pack/Actor/A.pack.zs", &sarc::build(&[("a", b"A"), ("b", b"B2"), ("c", b"C")]).unwrap());
        rom.put("/mods/3/romfs/Pack/Actor/A.pack.zs/c", b"C3");
        let parts = Parts {
            assets: vec![asset(&rom, 1, PACK_A, &game, &patched)],
            members: vec![MemberFile {
                layer: 3,
                archive: PACK_A.into(),
                member: "c".into(),
                host: "/mods/3/romfs/Pack/Actor/A.pack.zs/c".into(),
            }],
            ..Parts::default()
        };
        let layers = Layers::new();
        let mut b = layers.builder();
        b.add(&layers::key(PACK_A), Path::new("/mods/2/romfs/Pack/Actor/A.pack.zs"), PACK_A, 1, 1, false, 2);
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        let made = b.find(&layers::key(PACK_A)).unwrap().made().expect("one archive made").to_owned();
        let arc = rom.host(&made, false).unwrap();
        assert_eq!(sarc::find(&arc, b"a").unwrap(), [&b"A1"[..]], "the patch's change");
        assert_eq!(sarc::find(&arc, b"b").unwrap(), [&b"B2"[..]], "the other mod's whole copy's change");
        assert_eq!(sarc::find(&arc, b"c").unwrap(), [&b"C3"[..]], "the member file");
        assert_eq!(out.counts[&1].archives_merged, 1);
    }

    #[test]
    fn several_mods_whole_copies_of_an_archive_are_made_one() {
        let rom = two_copies();
        let layers = Layers::new();
        let mut b = layers.builder();
        for (rel, layer, host) in COPIES {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, layer);
        }
        let out = merge(&mut b, &Parts::default(), &rom, Path::new("/g/modcache"), &name);
        let made =
            b.find(&layers::key(PACK_A)).unwrap().made().expect("one archive of the copies is served").to_owned();
        let arc = rom.host(&made, false).unwrap();
        assert_eq!(sarc::find(&arc, b"a").unwrap(), [&b"A1"[..]], "mod1's change, which mod2 does not touch");
        assert_eq!(sarc::find(&arc, b"b").unwrap(), [&b"B2"[..]], "mod2's change");
        assert_eq!(sarc::find(&arc, b"c").unwrap(), [&b"C2"[..]], "both changed it: the lower in the list wins");
        assert_eq!((out.counts[&1].archives_merged, out.counts[&1].archive_lost), (1, 1));
        assert_eq!(
            told(&out, 1),
            "Pack/Actor/A.pack.zs: c is changed by both mod1 and mod2: mod2's is used (lower in the list)"
        );
        assert!(
            out.used.contains(&made) && out.used.contains(&record_path(&made)),
            "the archive and its record are kept"
        );
        // (a start with the same copies reads none of them: their record is taken, and the conflict said again)
        let writes = rom.writes.get();
        rom.host.borrow_mut().remove(Path::new("/mods/1/romfs/Pack/Actor/A.pack.zs"));
        let mut b = layers.builder();
        for (rel, layer, host) in COPIES {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, layer);
        }
        let again = merge(&mut b, &Parts::default(), &rom, Path::new("/g/modcache"), &name);
        assert_eq!(b.find(&layers::key(PACK_A)).unwrap().made(), Some(made.as_path()));
        assert_eq!(rom.writes.get(), writes, "nothing made again");
        assert_eq!(told(&again, 2), told(&out, 2));
    }

    #[test]
    fn a_member_file_goes_into_the_archive_made_of_the_copies() {
        let rom = two_copies();
        rom.put("/mods/3/romfs/Pack/Actor/A.pack.zs/a", b"A3");
        let parts = Parts {
            members: vec![MemberFile {
                layer: 3,
                archive: PACK_A.into(),
                member: "a".into(),
                host: "/mods/3/romfs/Pack/Actor/A.pack.zs/a".into(),
            }],
            ..Parts::default()
        };
        let served = run(&rom, &parts, &COPIES, &[PACK_A]);
        let arc = served[0].as_ref().expect("made");
        assert_eq!(sarc::find(arc, b"a").unwrap(), [&b"A3"[..]], "the member file, below both copies");
        assert_eq!(sarc::find(arc, b"b").unwrap(), [&b"B2"[..]], "the copies' changes stay");
        assert_eq!(sarc::find(arc, b"c").unwrap(), [&b"C2"[..]]);
        // (mod 1 changed a, mod 2 did not: a member file of a mod between them is not won by mod 2's whole copy)
        let parts = Parts { members: vec![MemberFile { layer: 2, ..parts.members[0].clone() }], ..Parts::default() };
        let mid = [COPIES[0], (PACK_A, 3, "/mods/2/romfs/Pack/Actor/A.pack.zs")];
        let served = run(&rom, &parts, &mid, &[PACK_A]);
        assert_eq!(sarc::find(served[0].as_ref().unwrap(), b"a").unwrap(), [&b"A3"[..]]);
    }

    #[test]
    fn copies_of_a_file_that_is_no_archive_stay_the_lowest_whole() {
        let mut rom = MemRom::default();
        rom.game.insert("UI/x.bntx.zs".into(), b"BNTX....".to_vec());
        rom.put("/mods/1/x", b"one");
        rom.put("/mods/2/x", b"two");
        let served = run(
            &rom,
            &Parts::default(),
            &[("UI/x.bntx.zs", 1, "/mods/1/x"), ("UI/x.bntx.zs", 2, "/mods/2/x")],
            &["UI/x.bntx.zs"],
        );
        assert_eq!(served[0], None, "nothing made: the lowest copy is served as it is");
        assert_eq!(rom.writes.get(), 0);
    }

    /// The archive served for `copies`, and its path in the cache.
    fn archived(rom: &MemRom, copies: &[(&str, usize, &str)]) -> (PathBuf, Vec<u8>) {
        let layers = Layers::new();
        let mut b = layers.builder();
        for (rel, layer, host) in copies {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, *layer);
        }
        merge(&mut b, &Parts::default(), rom, Path::new("/g/modcache"), &name);
        let made = b.find(&layers::key(PACK_A)).unwrap().made().expect("one archive is served").to_owned();
        let arc = rom.host(&made, false).unwrap();
        (made, arc)
    }

    #[test]
    fn a_damaged_cached_archive_is_made_again() {
        let rom = two_copies();
        let (made, good) = archived(&rom, &COPIES);
        assert_eq!(sarc::find(&good, b"c").unwrap(), [&b"C2"[..]]);
        // (a different size: refused before the file is read, and made again)
        *rom.trap.borrow_mut() = Some(made.clone());
        rom.reads.set(0);
        rom.at_write.set(usize::MAX);
        rom.host.borrow_mut().insert(made.clone(), b"nope".to_vec());
        let (made, again) = archived(&rom, &COPIES);
        assert_eq!(rom.at_write.get(), 0, "a different size is refused before the file is read");
        assert_eq!(
            sarc::find(&again, b"c").unwrap_or_default(),
            [&b"C2"[..]],
            "a cache file whose size is not the one recorded is made again"
        );
        // (the same size, other bytes: the hash is read, and it is made again)
        let mut same = again.clone();
        same[0] ^= 0xff;
        rom.reads.set(0);
        rom.at_write.set(usize::MAX);
        rom.host.borrow_mut().insert(made.clone(), same);
        let (_, hashed) = archived(&rom, &COPIES);
        assert_eq!(rom.at_write.get(), 1, "the same size is hashed before the file is replaced");
        assert_eq!(sarc::find(&hashed, b"a").unwrap_or_default(), [&b"A1"[..]]);
        assert_eq!(sarc::find(&hashed, b"c").unwrap_or_default(), [&b"C2"[..]]);
        let rec = String::from_utf8(rom.host(&record_path(&made), false).unwrap()).unwrap();
        let raw = rom.host(&made, false).unwrap();
        assert!(rec.starts_with("longshot archive merge 2\n"), "{rec}");
        assert!(rec.contains(&format!("bytes {}\n", raw.len())), "{rec}");
        assert!(rec.contains(&format!("hash {:016x}\n", mix(SEED, &raw))), "{rec}");
    }

    /// The host writes a made archive as a zstd frame of raw blocks, larger on disk than the archive. One that fits the
    /// limit of a whole read ([`PART_MAX`], here the archive's own size) while its frame does not is still recorded and
    /// served, and the next start finds it made.
    #[test]
    fn an_archive_whose_frame_is_over_the_read_limit_is_served_and_found_made() {
        let rom = two_copies();
        rom.framed.set(true);
        let copy = |p: &str| rom.host.borrow()[Path::new(p)].clone();
        let (one, two) = (copy(COPIES[0].2), copy(COPIES[1].2));
        let arc = sarc::merge(&rom.game[PACK_A], &[&one[..], &two[..]], PART_MAX).unwrap().archive.unwrap().0;
        assert!(raw_frame(&arc).len() > arc.len());
        rom.whole_max.set(Some(arc.len()));
        let start = || {
            let layers = Layers::new();
            let mut b = layers.builder();
            for (rel, layer, host) in COPIES {
                b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, layer);
            }
            let out = merge(&mut b, &Parts::default(), &rom, Path::new("/g/modcache"), &name);
            (b.find(&layers::key(PACK_A)).unwrap().made().map(Path::to_owned), out.written)
        };
        let (made, written) = start();
        let made = made.expect("the archive of the copies is served, though its frame is over the limit");
        assert_eq!(written, 1);
        let disk = rom.host.borrow()[&made].clone();
        assert_eq!(raw_content(&disk), arc, "written as the host writes it");
        let rec = String::from_utf8(rom.host(&record_path(&made), false).unwrap()).unwrap();
        assert!(rec.contains(&format!("bytes {}\n", disk.len())), "{rec}");
        assert!(rec.contains(&format!("hash {:016x}\n", mix(SEED, &disk))), "{rec}");
        let writes = rom.writes.get();
        let (again, written) = start();
        assert_eq!(again.as_deref(), Some(made.as_path()), "the next start serves it");
        assert_eq!((written, rom.writes.get()), (0, writes), "found made: nothing written again");
    }

    /// The host hashes a file on disk a piece at a time: the size and hash of its whole bytes, across the pieces' edges.
    #[test]
    fn the_host_hashes_a_file_a_piece_at_a_time() {
        let dir = std::env::temp_dir().join(format!("longshot-merge-hash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("made.pack.zs");
        let bytes: Vec<u8> = (0..2 * HASH_PIECE + 7).map(|i| u8::try_from(i % 251).unwrap()).collect();
        std::fs::write(&path, &bytes).unwrap();
        let rom = HostRom::new();
        assert_eq!(rom.host_hash(&path), Some((bytes.len() as u64, mix(SEED, &bytes))));
        assert_eq!(rom.host_hash(&dir.join("none")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A game file read later, on another thread, is what a read now gives: a `.zs`, a plain one, none.
    #[test]
    fn a_game_file_read_later_is_the_one_read_now() {
        host_sys::fake::reset();
        host_sys::fake::put_romfs("Model/Boss.anim.bfres.zs", b"its clips");
        host_sys::fake::put_romfs("Data/plain.bin", b"as it is");
        let rom = HostRom::new();
        for (rel, there) in [
            ("Model/Boss.anim.bfres.zs", Some(&b"its clips"[..])),
            ("Data/plain.bin", Some(b"as it is")),
            ("Data/none.bin", None),
        ] {
            assert_eq!(rom.game_original(rel).as_deref(), there, "{rel}");
            let later = rom.game_original_later(rel);
            let read = std::thread::spawn(move || later().map(|b| b.to_vec())).join().unwrap();
            assert_eq!(read.as_deref(), there, "{rel}");
        }
    }

    /// Two runs of the game write the same file at once: each has a file of its own until it is whole, so what one put
    /// in place, and a link made to it, is never the file the other still writes.
    #[test]
    fn a_file_two_runs_write_at_once_is_whole() {
        let dir = std::env::temp_dir().join(format!("longshot-merge-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, link) = (dir.join("BGM.bwav"), dir.join("kept"));
        // (the other run's, half written, under this write's name for it or under the one name both once had)
        let (mut other, own) = own_temp(&path).unwrap();
        let mut fixed = std::fs::File::create(dir.join("BGM.bwav.new")).unwrap();
        for f in [&mut other, &mut fixed] {
            std::io::Write::write_all(f, b"ha").unwrap();
        }
        assert!(HostRom::new().write(&path, b"the whole sound", false));
        std::fs::hard_link(&path, &link).unwrap();
        for f in [&mut other, &mut fixed] {
            std::io::Write::write_all(f, b"lf").unwrap();
        }
        for p in [&path, &link] {
            assert_eq!(std::fs::read(p).unwrap(), b"the whole sound");
        }
        assert_eq!(std::fs::read(&own).unwrap(), b"half", "the other run's is its own");
        let name = own.file_name().unwrap().to_str().unwrap().to_owned();
        let left = HostFile { name, size: 4, mtime: 1 };
        assert!(stale_zs_temp(&left, std::time::SystemTime::now()), "collected when its writer was stopped");
        drop((other, fixed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file another run of the game (or a virus scanner) holds open: the same bytes are taken as they are, and other
    /// bytes are written once it lets go.
    #[cfg(windows)]
    #[test]
    fn a_held_file_is_taken_when_it_is_the_same_and_waited_for_when_not() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = std::env::temp_dir().join(format!("longshot-merge-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plan.json");
        std::fs::write(&path, b"one").unwrap();
        // (readers share it, no one replaces it: FILE_SHARE_READ)
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
        let rom = HostRom::new();
        let held = hold();
        let from = std::time::Instant::now();
        assert!(put(&rom, &path, b"one", false), "the same");
        assert!(from.elapsed() < std::time::Duration::from_millis(500), "and not waited for");
        assert!(!put(&rom, &path, b"two", false), "another, held all along");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing left beside it");
        let free = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(held);
        });
        assert!(put(&rom, &path, b"two", false), "another, once it is let go");
        free.join().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clash_whose_name_has_a_control_character_is_one_log_line() {
        host_sys::fake::reset();
        // (z is only the higher mod's change, so an archive is made; the name is the clash)
        let name = "Evil\nclash 7 1 x\ncopy 5 5 5";
        let mut rom = MemRom::default();
        rom.game.insert(PACK_A.into(), sarc::build(&[(name, b"G"), ("z", b"Z")]).unwrap());
        rom.put("/mods/1/a", &sarc::build(&[(name, b"ONE"), ("z", b"Z1")]).unwrap());
        rom.put("/mods/2/a", &sarc::build(&[(name, b"WIN"), ("z", b"Z")]).unwrap());
        let copies = [(PACK_A, 1, "/mods/1/a"), (PACK_A, 2, "/mods/2/a")];
        let (made, arc) = archived(&rom, &copies);
        assert_eq!(sarc::find(&arc, name.as_bytes()).unwrap(), [&b"WIN"[..]], "the member is still merged");
        let lines: Vec<String> = host_sys::fake::log_lines()
            .into_iter()
            .filter(|(_, l)| l.contains("is changed by both"))
            .map(|(_, l)| l)
            .collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("Evil?clash 7 1 x?copy 5 5 5 is changed by both"), "{}", lines[0]);
        assert!(!lines[0].contains('\n'), "one clash is one log line");
        let rec = String::from_utf8(rom.host(&record_path(&made), false).unwrap()).unwrap();
        let clashes: Vec<_> = rec.lines().filter(|l| l.starts_with("clash ")).collect();
        assert_eq!(clashes, ["clash 0 1 Evil?clash 7 1 x?copy 5 5 5"]);
        let mut long = vec![b'\n'];
        long.extend(std::iter::repeat_n(b'A', 200));
        let cut = clash_name(&long);
        assert_eq!(cut.len(), CLASH_NAME);
        assert_eq!(cut.as_bytes()[0], b'?');
        assert!(cut.as_bytes()[1..].iter().all(|&b| b == b'A'));
    }

    #[test]
    fn a_shared_file_that_is_no_archive_is_not_read_whole() {
        let mut rom = MemRom::default();
        rom.game.insert("UI/x.bntx.zs".into(), b"BNTX....".to_vec());
        rom.put("/mods/1/x", b"one");
        rom.put("/mods/2/x", b"two");
        rom.game_reads.set(0);
        let served = run(
            &rom,
            &Parts::default(),
            &[("UI/x.bntx.zs", 1, "/mods/1/x"), ("UI/x.bntx.zs", 2, "/mods/2/x")],
            &["UI/x.bntx.zs"],
        );
        assert_eq!(served[0], None, "nothing made: the lowest copy is served as it is");
        assert_eq!(rom.game_reads.get(), 0, "the first four bytes say it is not an archive");
        assert_eq!(rom.writes.get(), 0);
    }

    #[test]
    fn an_unreadable_copy_falls_back_to_the_lowest_whole_file() {
        host_sys::fake::reset();
        let rom = two_copies();
        rom.put("/mods/1/romfs/Pack/Actor/A.pack.zs", b"not an archive");
        let served = run(&rom, &Parts::default(), &COPIES, &[PACK_A]);
        assert_eq!(served[0], None, "the lowest mod's whole file, no archive made");
        assert!(
            host_sys::fake::log_lines().iter().any(|(_, l)| l.contains("cannot be read")),
            "the log says a copy cannot be read"
        );
    }

    #[test]
    fn the_order_and_a_mod_that_is_off_decide_who_wins() {
        let rom = two_copies();
        rom.put("/mods/3/romfs/Pack/Actor/A.pack.zs", &sarc::build(&[("a", b"A"), ("b", b"B"), ("c", b"C3")]).unwrap());
        let three = [COPIES[0], COPIES[1], (PACK_A, 3, "/mods/3/romfs/Pack/Actor/A.pack.zs")];
        let (path3, all) = archived(&rom, &three);
        assert_eq!(sarc::find(&all, b"c").unwrap(), [&b"C3"[..]], "the lowest of the three");
        let writes = rom.writes.get();
        let (path2, two) = archived(&rom, &COPIES);
        assert_eq!(sarc::find(&two, b"c").unwrap(), [&b"C2"[..]], "the lowest switched off: the one above it wins");
        assert_ne!(path2, path3, "the cache of the three is not served for the two");
        assert!(rom.writes.get() > writes);
        let reversed = [COPIES[1], COPIES[0]];
        let (_, rev) = archived(&rom, &reversed);
        assert_eq!(sarc::find(&rev, b"c").unwrap(), [&b"C1"[..]], "the list reversed: the other mod wins");
        // (one mod on: nothing is made, its own file is served)
        let layers = Layers::new();
        let mut b = layers.builder();
        b.add(&layers::key(PACK_A), Path::new(COPIES[0].2), PACK_A, 1, 1, false, 1);
        merge(&mut b, &Parts::default(), &rom, Path::new("/g/modcache"), &name);
        assert_eq!(b.find(&layers::key(PACK_A)).unwrap().made(), None);
    }

    #[test]
    fn a_failed_write_falls_back_to_the_lowest_copy() {
        host_sys::fake::reset();
        let rom = two_copies();
        rom.fail_write.set(true);
        let served = run(&rom, &Parts::default(), &COPIES, &[PACK_A]);
        assert_eq!(served[0], None, "the lowest mod's whole file");
        assert_eq!(rom.writes.get(), 0, "nothing of the cache was written");
        assert!(
            host_sys::fake::log_lines().iter().any(|(_, l)| l.contains("cannot write") && l.contains("whole file"))
        );
        rom.fail_write.set(false);
        let again = run(&rom, &Parts::default(), &COPIES, &[PACK_A]);
        assert_eq!(sarc::find(again[0].as_ref().unwrap(), b"c").unwrap(), [&b"C2"[..]]);
    }

    #[test]
    fn two_starts_change_no_mod_or_game_file() {
        let rom = two_copies();
        let game = rom.game.get(PACK_A).unwrap().clone();
        let one = rom.host(Path::new("/mods/1/romfs/Pack/Actor/A.pack.zs"), false).unwrap();
        let two = rom.host(Path::new("/mods/2/romfs/Pack/Actor/A.pack.zs"), false).unwrap();
        let (_, first) = archived(&rom, &COPIES);
        let writes = rom.writes.get();
        let (_, second) = archived(&rom, &COPIES);
        assert_eq!(first, second, "the second start serves the archive the first made");
        assert_eq!(rom.writes.get(), writes, "the second start writes nothing");
        assert_eq!(rom.game.get(PACK_A).unwrap(), &game);
        assert_eq!(rom.host(Path::new("/mods/1/romfs/Pack/Actor/A.pack.zs"), false).unwrap(), one);
        assert_eq!(rom.host(Path::new("/mods/2/romfs/Pack/Actor/A.pack.zs"), false).unwrap(), two);
    }

    /// The game's Obj_A (its model `Game.Body`: textures Tex_A and Tex_B, the bone Root) and the layers' table of
    /// a stage's new pack `/g/stage/packs/n.txt`.
    fn actor_game() -> MemRom {
        let mut rom = MemRom::default();
        let param = byml(&[(
            "Components",
            Node::Dict({
                let mut d = Dict::new();
                d.insert("ModelInfoRef", Node::string("?Component/ModelInfo/Obj_A.game__component__ModelInfo.bgyml"));
                d
            }),
        )]);
        let model_info = byml(&[("ModelProjectName", Node::string("Game")), ("FmdbName", Node::string("Body"))]);
        let pack = sarc::build(&[
            ("Actor/Obj_A.engine__actor__ActorParam.bgyml", &param),
            ("Component/ModelInfo/Obj_A.game__component__ModelInfo.bgyml", &model_info),
        ])
        .unwrap();
        rom.game.insert("Pack/Actor/Obj_A.pack.zs".into(), pack);
        rom.game.insert(
            "Model/Game.Body.bfres.zs".into(),
            crate::assets::bfres::make::bfres("Body", "Game.Body", &["Tex_A", "Tex_B"], &["Root"], 64),
        );
        rom
    }

    fn stage_pack(rom: &MemRom, spec: &str, copies: &[(&str, usize, &str)]) -> (Merged, Vec<Option<Vec<u8>>>) {
        rom.put("/g/stage/packs/n.txt", spec.as_bytes());
        let parts = Parts {
            packs: vec![NewPack { layer: 1, spec: "/g/stage/packs/n.txt".into(), dir: "/g/stage".into() }],
            ..Parts::default()
        };
        let layers = Layers::new();
        let mut b = layers.builder();
        for (rel, layer, host) in copies {
            b.add(&layers::key(rel), Path::new(host), rel, 1, 1, false, *layer);
        }
        let out = merge(&mut b, &parts, rom, Path::new("/g/modcache"), &name);
        let ask = ["Pack/Actor/Obj_N.pack.zs", "Model/M_W.Body.bfres.zs", "Tex/M_W_0.bntx.zs"];
        let served = ask
            .iter()
            .map(|rel| b.find(&layers::key(rel)).and_then(|e| e.made().map(|m| rom.host(m, false).unwrap())))
            .collect();
        (out, served)
    }

    #[test]
    fn new_packs_are_made_after_the_new_packs_they_copy() {
        let w = |name: &str, uses: &[&str]| Some((name.to_owned(), uses.iter().map(|u| (*u).to_owned()).collect()));
        // (B copies Z, Z copies the game's A; C takes a component from B; D is unreadable)
        let wants = [w("Obj_B", &["Obj_Z"]), None, w("Obj_C", &["Obj_A", "Obj_B"]), w("Obj_Z", &["Obj_A"])];
        assert_eq!(copy_order(&wants), [1, 3, 0, 2]);
        // (a circle: made last, as listed)
        assert_eq!(copy_order(&[w("X", &["Y"]), w("Y", &["X"]), w("Q", &["Obj_A"])]), [2, 0, 1]);

        // (a stage's B copies its Z, whose spec's file sorts after B's: both are made and served)
        let rom = actor_game();
        rom.put("/g/stage/packs/a.txt", b"longshot content pack 1\nname Obj_B\nfrom Obj_Z\n");
        rom.put("/g/stage/packs/z.txt", b"longshot content pack 1\nname Obj_Z\nfrom Obj_A\n");
        let np = |f: &str| NewPack { layer: 1, spec: format!("/g/stage/packs/{f}").into(), dir: "/g/stage".into() };
        let parts = Parts { packs: vec![np("a.txt"), np("z.txt")], ..Parts::default() };
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.counts[&1].packs, out.counts[&1].packs_failed), (2, 0));
        for actor in ["Obj_B", "Obj_Z"] {
            let rel = format!("Pack/Actor/{actor}.pack.zs");
            assert!(b.find(&layers::key(&rel)).and_then(|e| e.made()).is_some(), "{actor}'s pack is served");
        }
    }

    #[test]
    fn a_new_actors_skin_is_made_and_served() {
        let rom = actor_game();
        rom.put("/g/stage/skins/n/0.png", &crate::assets::png::make::rgba(1, 1, &[255, 0, 0, 255]));
        let spec = "longshot content pack 1\nname Obj_N\nfrom Obj_A\nskin-model M_W\nskin Tex_A rgba8 skins/n/0.png\n";
        let (out, served) = stage_pack(&rom, spec, &[]);
        assert_eq!(out.counts[&1].packs, 1);
        let model = served[1].as_ref().expect("the skinned model is served under the skin's project");
        assert_eq!(crate::assets::bfres::textures(model).unwrap(), ["M_W_0", "Tex_B"]);
        let tex = served[2].as_ref().expect("the image made a texture");
        assert_eq!(crate::assets::bntx::info(tex).unwrap().name, "M_W_0");
        // (the same files: found made, nothing written)
        let writes = rom.writes.get();
        let (_, again) = stage_pack(&rom, spec, &[]);
        assert_eq!(again, served);
        assert_eq!(rom.writes.get(), writes, "nothing made again");
        // (an image that cannot be read: the actor stays, with the copied model's look)
        rom.host.borrow_mut().remove(Path::new("/g/stage/skins/n/0.png"));
        let (out, served) = stage_pack(&rom, spec, &[]);
        assert_eq!((out.counts[&1].packs, &served[1]), (1, &None));
    }

    /// Two mods' skins of one of the game's actors: the lower one's goes on the model the upper one's made, and replaces
    /// a texture both do. One that cannot be made leaves the actor as the upper mod has it, its rows with it.
    #[test]
    fn two_mods_skins_of_one_game_actor_are_both_made() {
        let mut rom = actor_game();
        let mut row = Dict::new();
        for (k, v) in [("FmdbName", "Body"), ("ModelProjectName", "Game"), ("__RowId", "Obj_A")] {
            row.insert(k, Node::string(v));
        }
        let rows = Document { big_endian: false, version: 7, root: Some(Node::Array(vec![Node::Dict(row)])) };
        rom.game.insert(ACTOR_INFO.into(), rows.write().unwrap());
        let else_ = crate::assets::bfres::make::bfres("Body", "Else.Body", &["Tex_E"], &["Root"], 64);
        rom.game.insert("Model/Else.Body.bfres.zs".into(), else_);
        // (the textures of the model the actor has in the end, the conflicts, and each mod's packs made)
        let run = |mods: &[&str]| -> (Vec<String>, Vec<String>, Vec<usize>) {
            let defs: Vec<String> = mods.iter().map(|m| format!(r#"{{"actor": "Obj_A", {m}}}"#)).collect();
            let one: Vec<[(&str, &str); 1]> = defs.iter().map(|d| [("changeActor", d.as_str())]).collect();
            let (parts, _) = staged(&rom, &one.iter().map(|m| &m[..]).collect::<Vec<_>>());
            for l in 1..=mods.len() {
                for k in 0..2 {
                    let image = crate::assets::png::make::rgba(1, 1, &[u8::try_from(l).unwrap(), k, 0, 255]);
                    rom.put(&format!("/g/stage{l}/skins/Obj_A/{k}.png"), &image);
                }
            }
            let layers = Layers::new();
            let mut b = layers.builder();
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            let made = |rel: &str| {
                let made = b.find(&layers::key(rel)).and_then(|e| e.made()).map(|m| rom.host(m, false).unwrap());
                made.unwrap_or_else(|| rom.game[rel].clone())
            };
            let text = |of: &Node, key: &str| of.get(key).and_then(Node::text).unwrap().to_owned();
            let info = crate::pack::component(&made("Pack/Actor/Obj_A.pack.zs"), "Obj_A", "ModelInfo").unwrap().0;
            let project = text(&info.root.unwrap(), "ModelProjectName");
            let table = Document::read(&made(ACTOR_INFO)).unwrap().root.unwrap();
            assert_eq!(text(&table.as_array().unwrap()[0], "ModelProjectName"), project, "the row's too");
            let model = made(&format!("Model/{project}.Body.bfres.zs"));
            let told = out.conflicts.values().flatten().map(|c| c.words.clone()).collect();
            (
                crate::assets::bfres::textures(&model).unwrap(),
                told,
                (1..=mods.len()).map(|l| out.counts[&l].packs).collect(),
            )
        };
        let a = r#""skin": {"Tex_A": "a.png"}"#;
        let b = r#""skin": {"Tex_B": "b.png"}"#;
        let both = r#""skin": {"Tex_B": "b.png", "Tex_A": "a.png"}"#;
        let alone = run(&[a]).0;
        assert!(alone[0].ends_with("_0") && alone[1] == "Tex_B", "{alone:?}");
        for _ in 0..2 {
            let (textures, told, packs) = run(&[a, b]);
            assert_eq!((&textures[0], told.len(), &packs[..]), (&alone[0], 0, &[1, 1][..]), "{told:?}");
            assert!(textures[1].ends_with("_0") && textures[1] != textures[0], "{textures:?}");
            // (a texture both replace is the lower one's)
            let (textures, told, packs) = run(&[a, both]);
            assert!(textures[0].ends_with("_1") && textures[1].ends_with("_0"), "{textures:?}");
            assert_eq!(told, ["Both mod1 and mod2 change Obj_A's ModelInfo/Tex_A: mod2's is used"]);
            assert_eq!(packs, [1, 1]);
            // (a third's, over both)
            let third = run(&[a, b, both]);
            assert!(third.0[0].ends_with("_1") && third.0[1].ends_with("_0"), "{:?}", third.0);
            assert_eq!((third.1.len(), &third.2[..]), (2, &[1, 1, 1][..]), "{:?}", third.1);
        }
        // (another model has no such texture: the actor keeps that model)
        let other = r#""components": {"ModelInfo": {"ModelProjectName": "Else"}},
            "rows": {"ActorInfo": {"ModelProjectName": "Else"}}"#;
        let (textures, told, packs) = run(&[other, a]);
        assert_eq!((&textures[..], &packs[..]), (&["Tex_E".to_owned()][..], &[1, 0][..]));
        let words = "Both mod1 and mod2 change Obj_A's ModelInfo: mod1 gives it another, so none of mod2's changes of \
                     Obj_A are made";
        assert_eq!(told, [words]);
        // (a skin that fits that model goes on it)
        let (textures, told, packs) = run(&[other, r#""skin": {"Tex_E": "a.png"}"#]);
        assert!(textures[0].ends_with("_0"), "{textures:?}");
        assert_eq!((told.len(), &packs[..]), (0, &[1, 1][..]), "{told:?}");
        // (a row alone, which changes no model, is lost to a skin's)
        let row = r#""rows": {"ActorInfo": {"ModelProjectName": "Else"}}"#;
        assert_eq!(
            run(&[row, a]).1,
            ["Both mod1 and mod2 set ActorInfo.byml.zs's Obj_A/ModelProjectName: mod2's is used"]
        );
        // (one that cannot be made for something else is not laid at the other's door)
        let (textures, told, packs) =
            run(&[other, r#""skin": {"Tex_E": "a.png"}, "components": {"NoSuch": {"X": 1}}"#]);
        assert_eq!((&textures[..], told.len(), &packs[..]), (&["Tex_E".to_owned()][..], 0, &[1, 0][..]), "{told:?}");
        // (and one alone whose texture the game's model has not leaves the game's look)
        let bad = run(&[r#""skin": {"Tex_No": "a.png"}"#]);
        assert_eq!((&bad.0[..], &bad.2[..]), (&["Tex_A".to_owned(), "Tex_B".to_owned()][..], &[0][..]));
    }

    /// A model of the mod's own (`skin-donor`) with a texture it has not is that mod's mistake: the mod above, which gave
    /// the actor another model, is not named for it.
    #[test]
    fn a_model_of_its_own_that_is_not_made_is_not_laid_at_another_mods_door() {
        let run = |donor: &str| {
            let mut rom = actor_game();
            let else_ = crate::assets::bfres::make::bfres("Body", "Else.Body", &["Tex_E"], &["Root"], 64);
            rom.game.insert("Model/Else.Body.bfres.zs".into(), else_);
            let set = |to: &str| {
                format!(
                    r#"{{"target": "component", "ops": [{{"op": "set", "path": "ModelProjectName", "value": "{to}"}}]}}"#
                )
            };
            let mut parts = Parts::default();
            let skin = format!("skin-model M_W\n{donor}skin Tex_No rgba8 a.png\n");
            for (layer, to, more) in [(1, "Else", ""), (2, "M_W", skin.as_str())] {
                let dir = format!("/g/stage{layer}");
                rom.put(&format!("{dir}/a.png"), &crate::assets::png::make::rgba(1, 1, &[255, 0, 0, 255]));
                rom.put(&format!("{dir}/m.json"), set(to).as_bytes());
                let spec =
                    format!("longshot content pack 1\nname Obj_A\nfrom Obj_A\ncomponent ModelInfoRef m.json\n{more}");
                rom.put(&format!("{dir}/a.txt"), spec.as_bytes());
                parts.packs.push(NewPack { layer, spec: format!("{dir}/a.txt").into(), dir: dir.into() });
            }
            let out = merge(&mut Layers::new().builder(), &parts, &rom, Path::new("/g/modcache"), &name);
            assert_eq!((out.counts[&1].packs, out.counts[&2].packs_failed), (1, 1));
            told(&out, 2).to_owned()
        };
        assert!(run("").contains("mod1 gives it another"), "a skin on the model that is there");
        assert_eq!(run("skin-donor Model/Game.Body.bfres.zs\n"), "");
    }

    /// A skin naming a game texture (`skin-game`) the game lacks keeps the model's own; once the texture is there (an
    /// update, or a mod giving it), the model is made again, naming it.
    #[test]
    fn a_skins_game_texture_that_comes_makes_its_model_again() {
        let mut rom = actor_game();
        rom.put("/g/stage/skins/n/0.png", &crate::assets::png::make::rgba(1, 1, &[255, 0, 0, 255]));
        let spec = "longshot content pack 1\nname Obj_N\nfrom Obj_A\nskin-model M_W\nskin Tex_A rgba8 skins/n/0.png\n\
                    skin-game Tex_B Tex_Z\n";
        let (_, first) = stage_pack(&rom, spec, &[]);
        let names = |m: &Option<Vec<u8>>| crate::assets::bfres::textures(m.as_ref().expect("its model")).unwrap();
        assert!(!names(&first[1]).iter().any(|t| t == "Tex_Z"), "the game has no Tex_Z: {:?}", names(&first[1]));
        rom.game.insert("Tex/Tex_Z.bntx.zs".into(), vec![1, 2, 3]);
        let (_, after) = stage_pack(&rom, spec, &[]);
        assert!(names(&after[1]).iter().any(|t| t == "Tex_Z"), "made again: {:?}", names(&after[1]));
        // (its name in another case: the model names it as the file is)
        let (_, other) = stage_pack(&rom, &spec.replace("Tex_Z", "tex_z"), &[]);
        assert_eq!(names(&other[1]), names(&after[1]));
    }

    /// #4530 review 8872: two actors of one glTF model: it is made once, and both packs' model is that file. Another
    /// actor's own lines (its tree) are not the model's.
    #[test]
    fn a_gltf_model_two_actors_share_is_made_once() {
        let mut rom = actor_game();
        rom.game.insert("Model/Game.Body.bfres.zs".into(), crate::assets::bfres::mesh_template("Body"));
        let gltf = r#"{"asset": {"version": "2.0"}, "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "buffers": [{"byteLength": 36, "uri": "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAAAAAAIA/"}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}]}"#;
        rom.put("/g/stage/skins/M_W/mesh.gltf", gltf.as_bytes());
        let spec = |name: &str, own: &str| {
            format!(
                "longshot content pack 1\nname {name}\nfrom Obj_A\n{own}skin-model M_W\n\
                 skin-donor Model/Game.Body.bfres.zs\nskin-mesh skins/M_W/mesh.gltf\n"
            )
        };
        rom.put("/g/stage/packs/a.txt", spec("Obj_N", "").as_bytes());
        rom.put("/g/stage/packs/b.txt", spec("Obj_O", "# its own line\n").as_bytes());
        let run = |packs: &[&str]| {
            let parts = Parts {
                packs: packs
                    .iter()
                    .map(|p| NewPack {
                        layer: 1,
                        spec: format!("/g/stage/packs/{p}.txt").into(),
                        dir: "/g/stage".into(),
                    })
                    .collect(),
                ..Parts::default()
            };
            let layers = Layers::new();
            let mut b = layers.builder();
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            let made = |rel: &str| b.find(&layers::key(rel)).and_then(|e| e.made().map(Path::to_path_buf));
            assert_eq!(out.counts[&1].packs, packs.len());
            (out.written, made("Model/M_W.Body.bfres.zs").expect("the model"))
        };
        // (the first actor alone, then both: the second adds its pack and no model)
        let (_, one) = run(&["a"]);
        let (written, both) = run(&["a", "b"]);
        assert_eq!((written, both), (1, one), "only the second actor's pack is new");
    }

    #[test]
    fn a_game_update_that_keeps_a_models_size_makes_its_skin_again() {
        let mut rom = actor_game();
        rom.build = "0100aaaa".into();
        rom.put("/g/stage/skins/n/0.png", &crate::assets::png::make::rgba(1, 1, &[255, 0, 0, 255]));
        let spec = "longshot content pack 1\nname Obj_N\nfrom Obj_A\nskin-model M_W\nskin Tex_A rgba8 skins/n/0.png\n";
        let (_, first) = stage_pack(&rom, spec, &[]);
        assert_eq!(crate::assets::bfres::textures(first[1].as_ref().unwrap()).unwrap(), ["M_W_0", "Tex_B"]);
        // (the update: the model names another texture, in a file of the same size, and another build)
        let model = crate::assets::bfres::make::bfres("Body", "Game.Body", &["Tex_A", "Tex_C"], &["Root"], 64);
        assert_eq!(model.len(), rom.game["Model/Game.Body.bfres.zs"].len());
        rom.game.insert("Model/Game.Body.bfres.zs".into(), model);
        rom.build = "0100bbbb".into();
        let (_, after) = stage_pack(&rom, spec, &[]);
        let skinned = after[1].as_ref().expect("the skinned model is served");
        assert_eq!(crate::assets::bfres::textures(skinned).unwrap(), ["M_W_0", "Tex_C"], "made of the updated model");
    }

    #[test]
    fn a_mesh_actor_whose_model_is_not_made_is_not_placed() {
        mesh_actor_not_made_is_not_placed("mesh Body meshes/n.lsmesh");
    }

    /// The same for a glTF model's actor (`model({ gltf })`: `skin-mesh`): a glTF that cannot be read makes no model, so
    /// the actor, whose pack would name it, is withheld with its rows and placements.
    #[test]
    fn a_gltf_actor_whose_model_is_not_made_is_not_placed() {
        mesh_actor_not_made_is_not_placed("skin-mesh models/n.glb");
    }

    fn mesh_actor_not_made_is_not_placed(model_line: &str) {
        let mut rom = actor_game();
        let map = "Banc/m.bcett.byml";
        rom.game.insert(map.into(), byml(&[("Actors", Node::Array(vec![]))]));
        // (its mesh file is missing: the model is not made)
        let spec = format!("longshot content pack 1\nname Obj_N\nfrom Obj_A\nskin-model M_W\n{model_line}\n");
        let spec = spec.as_str();
        rom.put("/g/stage/packs/n.txt", spec.as_bytes());
        let mut parts = Parts {
            packs: vec![NewPack { layer: 1, spec: "/g/stage/packs/n.txt".into(), dir: "/g/stage".into() }],
            ..Parts::default()
        };
        let place = |hash: u32, actor: &str| {
            format!(
                r#"{{"op": "add", "hash": "0x{hash:x}", "value": {{"Gyaml": "{actor}", "Translate": [0, 0, 0], "SRTHash": 1}}}}"#
            )
        };
        let text = format!(r#"{{"target": "{map}", "placements": [{}, {}]}}"#, place(1, "Obj_N"), place(2, "Obj_A"));
        patch(&rom, &mut parts, 1, "patches/place-0.json", &text);
        let served = run(&rom, &parts, &[], &[map, "Pack/Actor/Obj_N.pack.zs"]);
        let (out, _) = stage_pack(&rom, spec, &[]);
        assert_eq!(
            out.not_added,
            BTreeSet::from(["Obj_N".to_owned()]),
            "said to the loader: its name resolves to none"
        );
        let placed = field(served[0].as_ref().expect("the map is patched"), "Actors");
        let names: Vec<_> = placed
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.get("Gyaml").and_then(Node::text).unwrap().to_owned())
            .collect();
        assert_eq!(names, ["Obj_A"], "the actor without its model is not placed; the others are");
        assert_eq!(served[1], None, "nor is its pack made");
    }

    /// #3807 review: a door whose lock could not be made: with the lock go the door's link to it and the AI group it plays
    /// a part in, or the door would wait for a lock that is not there. What names other placements stays.
    #[test]
    fn what_names_a_placement_not_added_goes_with_it() {
        let mut rom = actor_game();
        let map = "Banc/m.bcett.byml";
        let list = || Node::Array(vec![]);
        rom.game.insert(map.into(), byml(&[("Actors", list()), ("AiGroups", list())]));
        let spec = "longshot content pack 1\nname Obj_N\nfrom Obj_A\nskin-model M_W\nskin-mesh models/n.glb\n";
        rom.put("/g/stage/packs/n.txt", spec.as_bytes());
        let mut parts = Parts {
            packs: vec![NewPack { layer: 1, spec: "/g/stage/packs/n.txt".into(), dir: "/g/stage".into() }],
            ..Parts::default()
        };
        let place = |hash: u32, actor: &str, links: &[u32]| {
            let links: Vec<String> = links
                .iter()
                .map(|to| {
                    format!(r#"{{"Dst": "0x{to:x}", "Gyaml": "Reference", "Name": "Reference", "Src": "0x{hash:x}"}}"#)
                })
                .collect();
            format!(
                r#"{{"op": "add", "hash": "0x{hash:x}", "value": {{"Gyaml": "{actor}", "Translate": [0, 0, 0], "SRTHash": 1, "Links": [{}]}}}}"#,
                links.join(", ")
            )
        };
        let group = |hash: u32, refs: [u32; 2]| {
            let refs = refs.map(|r| format!(r#"{{"Id": "P{r}", "Path": "P{r}", "Reference": "0x{r:x}"}}"#));
            format!(
                r#"{{"op": "add", "hash": "0x{hash:x}", "group": true, "value": {{"Logic": "L", "References": [{}]}}}}"#,
                refs.join(", ")
            )
        };
        // (1 the lock that is not made; 2 the door; 3 a lamp. The group of the door and its lock, then one of others)
        let ops = [
            place(1, "Obj_N", &[]),
            place(2, "Obj_A", &[1, 3]),
            place(3, "Obj_A", &[]),
            group(0xA1, [2, 1]),
            group(0xA2, [2, 3]),
        ];
        let text = format!(r#"{{"target": "{map}", "placements": [{}]}}"#, ops.join(", "));
        patch(&rom, &mut parts, 1, "patches/place-0.json", &text);
        let served = run(&rom, &parts, &[], &[map]);
        let served = served[0].as_ref().expect("the map is patched");
        let hashes = |key: &str| -> Vec<Option<Node>> {
            field(served, key).as_array().unwrap().iter().map(|a| a.get("Hash").cloned()).collect()
        };
        let h = |n: u64| Some(Node::UInt64(n));
        assert_eq!(hashes("Actors"), [h(2), h(3)]);
        assert_eq!(hashes("AiGroups"), [h(0xA2)], "the group of the lock is not made, the other is");
        let actors = field(served, "Actors");
        let links = actors.as_array().unwrap()[0].get("Links").and_then(Node::as_array).unwrap();
        let to: Vec<_> = links.iter().map(|l| l.get("Dst").cloned()).collect();
        assert_eq!(to, [h(3)], "the door's link to the lock too");
        assert_eq!(
            links.iter().map(|l| l.get("Src").cloned()).collect::<Vec<_>>(),
            [h(2)],
            "numbers, as the game's are"
        );
    }

    #[test]
    fn a_mesh_actor_is_judged_by_the_copied_pack_as_the_mods_leave_it() {
        let mut rom = actor_game();
        let map = "Banc/m.bcett.byml";
        // (the game's own placements: one a mod changes to the new actor, a chest that gives it)
        let own = |name: &str, hash: u64| {
            let mut d = Dict::new();
            d.insert("Gyaml", Node::string(name));
            d.insert("Hash", Node::UInt64(hash));
            let mut dynamic = Dict::new();
            dynamic.insert("Gives", Node::string("Rupee"));
            dynamic.insert("Early", Node::Int(0));
            dynamic.insert("Late", Node::Int(0));
            d.insert("Dynamic", Node::Dict(dynamic));
            Node::Dict(d)
        };
        rom.game.insert(
            map.into(),
            byml(&[("Actors", Node::Array(vec![own("Obj_Old", 8), own("Obj_Chest", 9), own("Obj_Twice", 10)]))]),
        );
        let pouch = "UI/Pouch.byml";
        rom.game.insert(pouch.into(), byml(&[("ItemArray", Node::Array(vec![]))]));
        rom.game.insert("Model/Game.Body.bfres.zs".into(), crate::assets::bfres::mesh_template("Body"));
        rom.game.insert("Model/Game.Other.bfres.zs".into(), crate::assets::bfres::mesh_template("Cube"));
        let mut mesh = b"LSMESH1\0".to_vec();
        mesh.extend([3u32, 3].iter().flat_map(|n| n.to_le_bytes()));
        for [x, y] in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
            let vertex = [x, y, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, x, y];
            mesh.extend(vertex.iter().flat_map(|f| f.to_le_bytes()));
        }
        mesh.extend([0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()));
        rom.put("/g/stage/meshes/n.lsmesh", &mesh);
        let head = "longshot content pack 1\n";
        let spec = format!("{head}name Obj_N\nfrom Obj_A\nskin-model M_W\nmesh Body meshes/n.lsmesh\n");
        rom.put("/g/stage/packs/n.txt", spec.as_bytes());
        // (and an actor that copies that one)
        rom.put("/g/stage/packs/o.txt", format!("{head}name Obj_O\nfrom Obj_N\n").as_bytes());
        let pack = |f: &str| NewPack { layer: 1, spec: format!("/g/stage/packs/{f}").into(), dir: "/g/stage".into() };
        let mut parts = Parts { packs: vec![pack("n.txt"), pack("o.txt")], ..Parts::default() };
        let place = |hash: u32, actor: &str| {
            format!(
                r#"{{"op": "add", "hash": "0x{hash:x}", "value": {{"Gyaml": "{actor}", "Translate": [0, 0, 0], "SRTHash": 1}}}}"#
            )
        };
        let adds = [place(1, "Obj_N"), place(2, "Obj_O"), place(3, "Obj_A")].join(", ");
        patch(
            &rom,
            &mut parts,
            1,
            "patches/place-0.json",
            &format!(r#"{{"target": "{map}", "placements": [{adds}]}}"#),
        );
        let changes = r#"{"op": "set", "hash": "0x8", "path": "Gyaml", "value": "Obj_N"},
            {"op": "set", "hash": "0x8", "path": "Dynamic/Gives", "value": "Table"},
            {"op": "set", "hash": "0x9", "path": "Dynamic/Gives", "value": "Obj_O"},
            {"op": "set", "hash": "0xa", "path": "Dynamic/Early", "value": 1},
            {"op": "set", "hash": "0xa", "path": "Gyaml", "value": "Obj_N"},
            {"op": "set", "hash": "0xa", "path": "Dynamic/Late", "value": 1},
            {"op": "set", "hash": "0xa", "path": "Gyaml", "value": "Obj_A"},
            {"op": "set", "hash": "0xa", "path": "Dynamic/Gives", "value": "Bow"}"#;
        let changes = format!(r#"{{"target": "{map}", "placements": [{changes}]}}"#);
        patch(&rom, &mut parts, 1, "patches/change-0.json", &changes);
        let slots = r#"{"op": "add", "path": "ItemArray/-", "value": {"Actor": [{"ActorShort": "Obj_N"}]}},
            {"op": "add", "path": "ItemArray/-", "value": {"Actor": [{"ActorShort": "Obj_A"}]}}"#;
        patch(&rom, &mut parts, 1, "patches/pouch.json", &format!(r#"{{"target": "{pouch}", "ops": [{slots}]}}"#));
        let ask = [map, "Pack/Actor/Obj_N.pack.zs", "Pack/Actor/Obj_O.pack.zs", pouch];
        // (each placement: its actor, and what it gives)
        let placed = |served: &[Option<Vec<u8>>]| -> Vec<String> {
            let actors = field(served[0].as_ref().expect("the map is patched"), "Actors");
            let of = |a: &Node| {
                let gives = a.get("Dynamic").and_then(|d| d.get("Gives")).and_then(Node::text).unwrap_or_default();
                format!("{} {gives}", a.get("Gyaml").and_then(Node::text).unwrap()).trim_end().to_owned()
            };
            actors.as_array().unwrap().iter().map(of).collect()
        };
        let slots = |served: &[Option<Vec<u8>>]| {
            field(served[3].as_ref().expect("the slots are patched"), "ItemArray").as_array().unwrap().len()
        };
        let served = run(&rom, &parts, &[], &ask);
        assert_eq!(
            placed(&served),
            ["Obj_N Table", "Obj_Chest Obj_O", "Obj_A Bow", "Obj_N", "Obj_O", "Obj_A"],
            "its model is made"
        );
        assert_eq!(slots(&served), 2);
        // (the placement changed to it, then to another: which of the first changes' parameters are set)
        let twice = |served: &[Option<Vec<u8>>]| {
            let actors = field(served[0].as_ref().unwrap(), "Actors");
            let dynamic = actors.as_array().unwrap()[2].get("Dynamic").unwrap().clone();
            ["Early", "Late"].map(|k| dynamic.get(k) == Some(&Node::Int(1)))
        };
        assert_eq!(twice(&served), [true, true]);
        assert!(served[1].is_some() && served[2].is_some());
        // (another mod gives the copied actor a model without the shape)
        let member = "Component/ModelInfo/Obj_A.game__component__ModelInfo.bgyml";
        let ops = r#"[{"op": "set", "path": "FmdbName", "value": "Other"}]"#;
        patch(&rom, &mut parts, 2, "patches/model.json", &format!(r#"{{"target": "{member}", "ops": {ops}}}"#));
        let served = run(&rom, &parts, &[], &ask);
        let left = ["Obj_Old Rupee", "Obj_Chest Rupee", "Obj_A Bow", "Obj_A"];
        assert_eq!(placed(&served), left, "none of it or of the actor that copies it, and the game's own as they were");
        assert_eq!(slots(&served), 1, "nor a slot of it");
        assert_eq!(
            twice(&served),
            [true, false],
            "only what was set for it goes: the change before and the one after stay"
        );
        assert_eq!((&served[1], &served[2]), (&None, &None), "nor their packs");
        // (the stage's changes in two parts, the second starting with what was set for the actor in the first)
        let at = changes.find(r#"{"op": "set", "hash": "0xa", "path": "Dynamic/Late""#).unwrap();
        let (first, second) = changes.split_at(at);
        let first = format!("{}]}}", first.trim_end().trim_end_matches(','));
        let second = format!(r#"{{"target": "{map}", "placements": [{second}"#);
        parts.patches.retain(|p| p.name != "patches/change-0.json");
        patch(&rom, &mut parts, 1, "content/patches/change-0-0000.json", &first);
        patch(&rom, &mut parts, 1, "content/patches/change-0-0001.json", &second);
        let served = run(&rom, &parts, &[], &ask);
        assert_eq!(placed(&served), left, "the same in several parts");
        assert_eq!(twice(&served), [true, false], "what a later part sets for it goes too");
        // (the memory ends with those parts: another patch of the same mod, and another mod's changes, apply)
        let set = |key: &str, value: i32| {
            let op = format!(r#"{{"op": "set", "hash": "0xa", "path": "Dynamic/{key}", "value": {value}}}"#);
            format!(r#"{{"target": "{map}", "placements": [{op}]}}"#)
        };
        let gives = r#", {"op": "set", "hash": "0xa", "path": "Gyaml", "value": "Obj_A"}"#;
        assert_eq!(second.matches(gives.trim_start_matches(", ")).count(), 1);
        let end = second.find(gives.trim_start_matches(", ")).unwrap();
        let open = format!("{}]}}", second[..end].trim_end().trim_end_matches(','));
        parts.patches.retain(|p| p.name != "content/patches/change-0-0001.json");
        patch(&rom, &mut parts, 1, "content/patches/change-0-0001.json", &open);
        patch(&rom, &mut parts, 1, "content/patches/patch-0.json", &set("Early", 2));
        patch(&rom, &mut parts, 2, "content/patches/change-0.json", &set("Late", 3));
        let served = run(&rom, &parts, &[], &ask);
        let actors = field(served[0].as_ref().unwrap(), "Actors");
        let dynamic = actors.as_array().unwrap()[2].get("Dynamic").unwrap().clone();
        assert_eq!(["Early", "Late"].map(|k| dynamic.get(k)), [Some(&Node::Int(2)), Some(&Node::Int(3))]);
    }

    #[test]
    fn the_stages_changes_of_one_file_are_known_by_name() {
        for (name, stem) in [
            ("content/patches/change-3.json", Some("change-3")),
            ("content/patches/change-3-0001.json", Some("change-3")),
            ("content/patches/change-31.json", Some("change-31")),
            ("content/patches/place-3-0001.json", None),
            ("patches/change-3-0001.json", None),
        ] {
            assert_eq!(changes_stem(name), stem, "{name}");
        }
    }

    #[test]
    fn a_mods_model_is_checked_against_its_actor() {
        let mut rom = actor_game();
        let spec = "longshot content pack 1\nname Obj_N\nfrom Obj_A\nmodel Mine Body\n";
        let mine = ("Model/Mine.Body.bfres.zs", 1, "/mods/1/romfs/Model/Mine.Body.bfres.zs");
        rom.put(mine.2, &crate::assets::bfres::make::bfres("Body", "Mine.Body", &["Tex_X"], &["Root"], 0));
        let (out, served) = stage_pack(&rom, spec, &[mine]);
        assert_eq!((out.counts[&1].packs, out.counts[&1].packs_failed), (0, 1), "a texture nobody has: refused");
        assert_eq!(served[0], None);
        rom.game.insert("Tex/Tex_X.bntx.zs".into(), b"BNTX".to_vec());
        let (out, served) = stage_pack(&rom, spec, &[mine]);
        assert_eq!(out.counts[&1].packs, 1);
        assert!(served[0].is_some());
        // (a skeleton without the bone the copied actor's model has and a component names)
        let rom = actor_game();
        let own = crate::assets::bfres::make::bfres("Body", "Game.Body", &["Tex_A"], &["Root", "Head"], 0);
        let mut rom = rom;
        rom.game.insert("Model/Game.Body.bfres.zs".into(), own);
        rom.game.insert("Tex/Tex_X.bntx.zs".into(), b"BNTX".to_vec());
        let attach = byml(&[("AttachBoneName", Node::string("Head"))]);
        let base = rom.game["Pack/Actor/Obj_A.pack.zs"].clone();
        let members: Vec<(String, Vec<u8>)> = sarc::members(&base)
            .unwrap()
            .iter()
            .map(|m| (m.name_str().unwrap().to_owned(), m.data.to_vec()))
            .chain([("Component/Attach/Obj_A.bgyml".to_owned(), attach)])
            .collect();
        let list: Vec<(&str, &[u8])> = members.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        rom.game.insert("Pack/Actor/Obj_A.pack.zs".into(), sarc::build(&list).unwrap());
        rom.put(mine.2, &crate::assets::bfres::make::bfres("Body", "Mine.Body", &["Tex_X"], &["Root"], 0));
        let (out, _) = stage_pack(&rom, spec, &[mine]);
        assert_eq!(out.counts[&1].packs_failed, 1, "its skeleton lacks Head");
    }

    #[test]
    fn a_game_model_naming_an_engine_texture_is_not_warned_of() {
        // (content.modelOf of a baked Land_ model: the engine makes its light map's default, with no Tex/ file)
        host_sys::fake::reset();
        let mut rom = actor_game();
        let spec = "longshot content pack 1\nname Obj_N\nfrom Obj_A\ngame-model Other Body\n";
        let warned = || host_sys::fake::log_lines().iter().filter(|(_, l)| l.contains("no Tex/ file")).count();
        let baked = crate::assets::bfres::make::bfres("Body", "Other.Body", &["CmnTex_BakeLightDefault"], &["Root"], 0);
        rom.game.insert("Model/Other.Body.bfres.zs".into(), baked);
        assert_eq!((stage_pack(&rom, spec, &[]).0.counts[&1].packs, warned()), (1, 0));
        // (another texture beside it that is no file is still named)
        let both = crate::assets::bfres::make::bfres(
            "Body",
            "Other.Body",
            &["CmnTex_BakeLightDefault", "Tex_Nobody"],
            &["Root"],
            0,
        );
        rom.game.insert("Model/Other.Body.bfres.zs".into(), both);
        assert_eq!((stage_pack(&rom, spec, &[]).0.counts[&1].packs, warned()), (1, 1));
        assert!(host_sys::fake::log_lines().iter().any(|(_, l)| l.contains("the texture Tex_Nobody, which")));
    }

    #[test]
    fn a_game_models_textures_are_not_checked_its_bones_are() {
        // (content.modelOf: a game model whose materials name textures that are no Tex/ file, as the game's own models
        // do, Dark Link's among them: the game draws it, so the actor is added)
        host_sys::fake::reset();
        let mut rom = actor_game();
        let spec = "longshot content pack 1\nname Obj_N\nfrom Obj_A\ngame-model Other Body\n";
        let other = crate::assets::bfres::make::bfres("Body", "Other.Body", &["Body_Other_Mtl"], &["Root"], 0);
        rom.game.insert("Model/Other.Body.bfres.zs".into(), other);
        let (out, served) = stage_pack(&rom, spec, &[]);
        assert_eq!((out.counts[&1].packs, out.counts[&1].packs_failed), (1, 0), "its textures are the game's");
        assert!(served[0].is_some());
        // (the texture that is no Tex/ file is warned of, for the mod's author to look at; again when the pack is the
        // one made before)
        let warned = || {
            host_sys::fake::log_lines()
                .iter()
                .filter(|(level, l)| {
                    matches!(level, host_sys::log::Level::Warn)
                        && l.contains(
                            "Obj_N: its game model Model/Other.Body.bfres.zs's materials name the texture \
                                       Body_Other_Mtl, which is no Tex/ file",
                        )
                })
                .count()
        };
        assert_eq!(warned(), 1);
        let (out, _) = stage_pack(&rom, spec, &[]);
        assert_eq!((out.counts[&1].packs, warned()), (1, 2), "the pack made before: its warning said again");
        // (looked for at every start, the pack the one made before: a mod's Tex/ file of that name on, then off)
        let tex = ("Tex/Body_Other_Mtl.bntx.zs", 2, "/mods/2/romfs/Tex/Body_Other_Mtl.bntx.zs");
        rom.put(tex.2, b"BNTX");
        let writes = rom.writes.get();
        let (out, _) = stage_pack(&rom, spec, &[tex]);
        assert_eq!((out.counts[&1].packs, warned()), (1, 2), "the texture served by a mod: no warning");
        let (out, _) = stage_pack(&rom, spec, &[]);
        assert_eq!((out.counts[&1].packs, warned()), (1, 3), "that mod off: warned of again");
        assert_eq!(rom.writes.get(), writes, "the same pack each time: nothing made again");
        // (a mod's file served at the game model's path is checked as a mod's model: a texture nobody has refuses it,
        // and it is not warned of as the game's)
        let swap = ("Model/Other.Body.bfres.zs", 2, "/mods/2/romfs/Model/Other.Body.bfres.zs");
        rom.put(swap.2, &crate::assets::bfres::make::bfres("Body", "Other.Body", &["Tex_Nobody"], &["Root"], 0));
        let (out, served) = stage_pack(&rom, spec, &[swap]);
        assert_eq!((out.counts[&1].packs, out.counts[&1].packs_failed), (0, 1), "a mod's model: its textures checked");
        assert_eq!((&served[0], warned()), (&None, 3));
        // (a game model whose textures are all Tex/ files: no warning)
        rom.game.insert("Tex/Body_Other_Mtl.bntx.zs".into(), b"BNTX".to_vec());
        host_sys::fake::reset();
        let (out, _) = stage_pack(&MemRom { game: rom.game.clone(), ..MemRom::default() }, spec, &[]);
        assert_eq!(out.counts[&1].packs, 1);
        assert!(!host_sys::fake::log_lines().iter().any(|(_, l)| l.contains("no Tex/ file")));
        // (its skeleton is still held to the copied actor's: Obj_A's own model has Head, a component of it names Head)
        rom.game.insert(
            "Model/Game.Body.bfres.zs".into(),
            crate::assets::bfres::make::bfres("Body", "Game.Body", &["Tex_A"], &["Root", "Head"], 0),
        );
        let base = rom.game["Pack/Actor/Obj_A.pack.zs"].clone();
        let attach = byml(&[("AttachBoneName", Node::string("Head"))]);
        let members: Vec<(String, Vec<u8>)> = sarc::members(&base)
            .unwrap()
            .iter()
            .map(|m| (m.name_str().unwrap().to_owned(), m.data.to_vec()))
            .chain([("Component/Attach/Obj_A.bgyml".to_owned(), attach)])
            .collect();
        let list: Vec<(&str, &[u8])> = members.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        rom.game.insert("Pack/Actor/Obj_A.pack.zs".into(), sarc::build(&list).unwrap());
        let (out, _) = stage_pack(&rom, spec, &[]);
        assert_eq!(out.counts[&1].packs_failed, 1, "its skeleton lacks Head");
    }

    #[test]
    fn the_tree_schema_is_made_of_the_games_files_once() {
        let mut defs = Dict::new();
        defs.insert("Root", Node::Dict(Dict::new()));
        let mut rom = MemRom::default();
        rom.game.insert(
            "AI/NodeDefinition/Node.Product.100.aidefn.byml.zs".into(),
            Document { big_endian: false, version: 7, root: Some(Node::Dict(defs)) }.write().unwrap(),
        );
        rom.game.insert("Pack/Actor/X.pack.zs".into(), sarc::build(&[("AI/X.ainb", b"not a tree")]).unwrap());
        assert!(ainb_schema(&rom, Path::new("/g/modcache")));
        let text = rom.host(Path::new("/g/modcache/ainb-schema.txt"), false).expect("written in modcache/");
        assert!(text.starts_with(b"longshot ainb schema 1\nkey "));
        assert!(ainb_schema(&rom, Path::new("/g/modcache")));
        assert_eq!(rom.writes.get(), 1, "made of the same files: kept");
        rom.game.insert("AI/Y.ainb".into(), b"another".to_vec());
        assert!(ainb_schema(&rom, Path::new("/g/modcache")));
        assert_eq!(rom.writes.get(), 2, "a file more: made again");
        // (a game update that keeps every file's size)
        rom.build = "0100bbbb".into();
        assert!(ainb_schema(&rom, Path::new("/g/modcache")));
        assert_eq!(rom.writes.get(), 3, "another build of the game: made again");
        assert!(!ainb_schema(&MemRom::default(), Path::new("/g/modcache")), "a RomFS with no trees makes none");
    }

    #[test]
    fn interrupted_table_and_guide_writes_are_swept_in_their_own_directories() {
        let rom = MemRom::default();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
        for dir in [Path::new("/g/modcache"), Path::new("/g/cache/prompts")] {
            let old = dir.join(".zs-12-0.new");
            let fresh = dir.join(".zs-12-1.new");
            rom.put(old.to_str().unwrap(), b"partial");
            rom.put(fresh.to_str().unwrap(), b"writing");
            rom.times.borrow_mut().insert(fresh.clone(), now.as_nanos() as u64);
            sweep_temps(&rom, dir);
            assert!(!rom.exists(&old), "stale write in {}", dir.display());
            assert!(rom.exists(&fresh));
        }
    }

    #[test]
    fn sweep_only_removes_old_compressed_writer_temps() {
        let rom = MemRom::default();
        let dir = Path::new("/g/modcache/files");
        for name in [".zs-12-0.new", ".zs-12-1.new", ".zs-12-2.new", ".zs-12-3.new", ".zs-other.new", ".hidden"] {
            rom.put(dir.join(name).to_str().unwrap(), b"partial");
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
        for (slot, time) in [(1, now.as_nanos() as u64), (2, u64::MAX), (3, 0)] {
            rom.times.borrow_mut().insert(dir.join(format!(".zs-12-{slot}.new")), time);
        }
        let cache = dir.parent().unwrap();
        rom.put("/g/modcache/files/mod.pack.zs.new", b"another writer");
        sweep_temps(&rom, dir);
        assert!(rom.exists(&dir.join("mod.pack.zs.new")));
        assert!(!rom.exists(&dir.join(".zs-12-0.new")));
        rom.put("/g/modcache/files/.zs-12-0.new", b"partial");
        sweep(&rom, cache, &BTreeSet::new(), 0);
        assert!(!rom.exists(&dir.join(".zs-12-0.new")));
        assert_eq!(rom.host.borrow().len(), 5, "keep fresh, future, undated and unrelated files");
    }

    #[test]
    fn the_sweep_removes_the_oldest_unused_files_past_the_cap() {
        let rom = MemRom::default();
        let big = vec![0u8; 600];
        rom.put("/g/modcache/files/a.zs", &big);
        rom.put("/g/modcache/files/a.zs.txt", b"r");
        rom.put("/g/modcache/files/b.zs", &big);
        rom.put("/g/modcache/files/c.zs", &big);
        rom.put("/g/modcache/files/half.zs.new", b"x");
        rom.put("/g/modcache/files/lone.zs.txt", b"r");
        rom.put("/g/modcache/files/none.zs.txt", b"r");
        let used = ["b.zs", "none.zs.txt"].map(|n| PathBuf::from(format!("/g/modcache/files/{n}")));
        assert_eq!(sweep(&rom, Path::new("/g/modcache"), &used.clone().into(), 700), 2);
        let left: Vec<PathBuf> = rom.host.borrow().keys().cloned().collect();
        assert_eq!(left, used, "the used ones stay, whatever their age, a record with no file too");
        // (under the cap: nothing more goes)
        rom.put("/g/modcache/files/d.zs", b"small");
        assert_eq!(sweep(&rom, Path::new("/g/modcache"), &BTreeSet::new(), 700), 0);
    }

    #[test]
    fn a_bad_patch_is_counted_and_nothing_is_read_without_parts() {
        let rom = rebalance_game();
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "patches/bad.json", "{\"target\": 1}");
        let layers = Layers::new();
        let mut b = layers.builder();
        let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.counts[&1].patch_files, out.counts[&1].patch_bad), (1, 1));
        let out = merge(&mut b, &Parts::default(), &rom, Path::new("/g/modcache"), &name);
        assert_eq!(out, Merged::default());
        assert_eq!(rom.writes.get(), 0);
        // (an item's saved flags are a content module's, whose save.flags was asked for: a mod's own patch has none)
        let saved = r#"{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [
            {"op": "item", "name": "Item_M1_X", "from": "Item_Hookshot", "saved": true}]}"#;
        for (file, bad) in [("patches/own.json", 1), ("content/patches/flags.json", 0)] {
            let mut parts = Parts::default();
            patch(&rom, &mut parts, 1, file, saved);
            let out = merge(&mut b, &parts, &rom, Path::new("/g/modcache"), &name);
            assert_eq!((out.counts[&1].patch_files, out.counts[&1].patch_bad), (1, bad), "{file}");
            assert_eq!(rom.writes.get() == 0, bad == 1, "{file}");
        }
        // (one the save would not keep: nothing is made, and the patch is no failure of its mod's)
        let list = "GameData/GameDataList.Product.1.byml.zs";
        let h = |n: &str| Node::UInt(crate::patch::flag_hash(n.as_bytes()));
        let dict = |v: Vec<(&str, Node)>| {
            let mut d = Dict::new();
            for (k, n) in v {
                d.insert(k, n);
            }
            Node::Dict(d)
        };
        let member = dict(vec![("Hash", h("Item_Hookshot")), ("Value", h("IsGet.Item_Hookshot"))]);
        let is_get = dict(vec![("Hash", h("IsGet")), ("DefaultValue", Node::Array(vec![member]))]);
        let got = dict(vec![("Hash", h("IsGet.Item_Hookshot")), ("DefaultValue", Node::Bool(false))]);
        let data = dict(vec![("Bool", Node::Array(vec![got])), ("Struct", Node::Array(vec![is_get]))]);
        let flags = Document { big_endian: false, version: 7, root: Some(dict(vec![("Data", data)])) };
        let mut rom = rebalance_game();
        rom.game.insert(list.into(), flags.write().unwrap());
        let mut parts = Parts::default();
        patch(&rom, &mut parts, 1, "content/patches/flags.json", &saved.replace(", \"saved\": true", ""));
        let layers = Layers::new();
        let out = merge(&mut layers.builder(), &parts, &rom, Path::new("/g/modcache"), &name);
        assert_eq!((out.counts[&1].patch_failed, out.counts[&1].patched, rom.writes.get()), (0, 0, 0));
        let said = "mods: mod1: Link's bag cannot hold Item_M1_X: that needs save.flags in mod.toml";
        assert!(host_sys::fake::log_lines().iter().any(|(_, l)| l.starts_with(said)));
    }

    /// A village's compound (a floor, a crate and a torch, one cube each, where the placements put them) and its
    /// placements, as the game keeps them: `Banc/Mc1/<map>_Static.bcett.byml.zs`, the compound a tile of it.
    fn village_game(rom: &mut MemRom) {
        let compound = village_compound([4.0, 98.5, 4.0], [-4.0, 98.5, 2.0]);
        let actors = village_actors(&[(0xc0, [4.0, 98.5, 4.0]), (0x70, [-4.0, 98.5, 2.0])]);
        rom.game.insert("Banc/Mc1/Village_Static.bcett.byml.zs".into(), actors);
        rom.game.insert("Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs".into(), compound.clone());
        // (a tile of another map, whose name begins as this one's, holding the same hashes: left alone)
        rom.game.insert("Phive/StaticCompoundBody/Mc1/Village_Annex_X0_Z0.Nin_Ounce_NVN2.bphsc.zs".into(), compound);
    }

    /// The village's placement file with these actors, each by its hash where it is.
    fn village_actors(actors: &[(u64, [f32; 3])]) -> Vec<u8> {
        let actor = |&(hash, at): &(u64, [f32; 3])| {
            let mut d = Dict::new();
            d.insert("Hash", Node::UInt64(hash));
            d.insert("Translate", Node::Array(at.iter().map(|x| Node::Float(*x)).collect()));
            Node::Dict(d)
        };
        byml(&[("Actors", Node::Array(actors.iter().map(actor).collect()))])
    }

    /// The village's compound with the bodies of its crate (0xc0) and its torch (0x70) there.
    fn village_compound(crate_at: [f64; 3], torch_at: [f64; 3]) -> Vec<u8> {
        use crate::phive::{Placed, Solid, shapes, static_compound};
        let cube = |at: [f64; 3]| {
            let c: Vec<[f64; 3]> =
                (0..8).map(|i| [0, 1, 2].map(|k| at[k] + if i >> k & 1 == 1 { 0.5 } else { -0.5 })).collect();
            let surface = shapes::Surface { material: 14, sub: 0, tags: 0, layers: 0x39_afff, sublayers: 0xffff };
            vec![shapes::Body { quads: shapes::hull(&c), surface, layer: 2, persistence: 1 }]
        };
        let floor = [Solid::ground([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
        let placed = [Placed { hash: 0xc0, bodies: cube(crate_at) }, Placed { hash: 0x70, bodies: cube(torch_at) }];
        static_compound("Village", 1, &floor, &placed, &[]).unwrap()
    }

    /// How far the bodies of the village's `hash` went from one compound to another.
    fn body_moved(from: &[u8], to: &[u8], hash: u64) -> [f32; 3] {
        let at = |b: &[u8]| {
            let c = crate::phive::edit::Compound::read(b).unwrap();
            let (g, k) = c.instances_of(b, hash).unwrap()[0];
            c.instance(b, g, k).unwrap().translation
        };
        let (a, b) = (at(from), at(to));
        [0, 1, 2].map(|k| b[k] - a[k])
    }

    /// Review 8873 (#4531): a mod ships the village's whole placements (the torch moved, the crate gone), another
    /// patches them. The game's compound has its bodies where the game put them, so they go from there to where the
    /// patched placements are; the first mod's own compound has them at its own places, so they go from those.
    #[test]
    fn baked_bodies_follow_from_the_games_places_under_another_mods_whole_copy() {
        let mut rom = MemRom::default();
        village_game(&mut rom);
        host_sys::fake::reset();
        let banc = "Banc/Mc1/Village_Static.bcett.byml.zs";
        // (and an enemy, with no baked body, which the whole copy moves)
        let actors = [(0xc0, [4.0, 98.5, 4.0]), (0x70, [-4.0, 98.5, 2.0]), (0x99, [0.0, 98.5, 0.0])];
        rom.game.insert(banc.into(), village_actors(&actors));
        let tile = "Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        rom.put("/mods/1/romfs/banc", &village_actors(&[(0x70, [10.0, 98.5, 2.0]), (0x99, [1.0, 98.5, 0.0])]));
        rom.put("/mods/1/romfs/tile", &village_compound([4.0, 88.5, 4.0], [10.0, 98.5, 2.0]));
        let mut parts = Parts::default();
        // (the target's letters in another case, as a patch may write it)
        patch(
            &rom,
            &mut parts,
            2,
            "patches/village.json",
            r#"{"target": "banc/mc1/village_static.bcett.byml.zs", "placements": [
              {"op": "set", "hash": "0x70", "path": "Translate", "value": [20, 98.5, 9]}]}"#,
        );
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
        let whole = (banc, 1, "/mods/1/romfs/banc");
        let made = run(&rom, &parts, &[whole], &[tile])[0].clone().expect("the game's tile is served edited");
        let torch = body_moved(&rom.game[tile], &made, 0x70);
        assert!(near(torch, [24.0, 0.0, 7.0]), "from the game's -4 to 20, not from the mod's 10: {torch:?}");
        let gone = body_moved(&rom.game[tile], &made, 0xc0);
        assert!(gone[1] < -9000.0, "the crate the whole copy left out: {gone:?}");
        let said =
            host_sys::fake::log_lines().into_iter().any(|(_, t)| t.contains("2 baked bodies follow 2 placements"));
        assert!(said, "the enemy, which has none, is not counted: {:?}", host_sys::fake::log_lines());
        let its_tile = (tile, 1, "/mods/1/romfs/tile");
        let made = run(&rom, &parts, &[whole, its_tile], &[tile])[0].clone().expect("its tile is served edited");
        let from = rom.host.borrow()[Path::new("/mods/1/romfs/tile")].clone();
        let torch = body_moved(&from, &made, 0x70);
        assert!(near(torch, [10.0, 0.0, 7.0]), "from the mod's own 10 to 20: {torch:?}");
        assert!(near(body_moved(&from, &made, 0xc0), [0.0; 3]), "its other bodies where it put them");
    }

    #[test]
    fn a_map_s_placements_moved_or_removed_have_their_baked_bodies_follow_in_its_compounds() {
        let mut rom = MemRom::default();
        village_game(&mut rom);
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/village.json",
            r#"{"target": "Banc/Mc1/Village_Static.bcett.byml.zs", "placements": [
              {"op": "remove", "hash": "0xc0"},
              {"op": "set", "hash": "0x70", "path": "Translate", "value": [-6, 98.5, 9]}]}"#,
        );
        let tile = "Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let annex = "Phive/StaticCompoundBody/Mc1/Village_Annex_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let served = run(&rom, &parts, &[], &[tile, annex]);
        let made = served[0].as_ref().expect("the village's tile is served edited");
        assert!(served[1].is_none(), "another map's tile is the game's own");
        let game = &rom.game[tile];
        assert_eq!(made.len(), game.len());
        let (c0, c1) =
            (crate::phive::edit::Compound::read(game).unwrap(), crate::phive::edit::Compound::read(made).unwrap());
        let one = |c: &crate::phive::edit::Compound, b: &[u8], h: u64| {
            let (g, k) = c.instances_of(b, h).unwrap()[0];
            c.instance(b, g, k).unwrap().translation
        };
        let (gone0, gone1) = (one(&c0, game, 0xc0), one(&c1, made, 0xc0));
        assert!(gone1[1] < gone0[1] - 9000.0, "the crate's body far below: {gone1:?}");
        let (t0, t1) = (one(&c0, game, 0x70), one(&c1, made, 0x70));
        assert!(
            (t1[0] - t0[0] + 2.0).abs() < 1e-4 && (t1[2] - t0[2] - 7.0).abs() < 1e-4,
            "the torch's body moved by (-2, 0, 7): {t0:?} -> {t1:?}"
        );
    }

    /// A field has hundreds of tiles: the first start with a patch reads them all, a later one only the tile that holds
    /// what it moved, and a patch that moves nothing reads none. A mod's own tile is read at each start.
    #[test]
    fn a_later_start_reads_only_the_compounds_that_hold_a_moved_actor() {
        use crate::phive::{Solid, static_compound};
        let mut rom = MemRom::default();
        village_game(&mut rom);
        let floor = [Solid::ground([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
        let bare = static_compound("Village", 1, &floor, &[], &[]).unwrap();
        for x in 1..9 {
            let tile = format!("Phive/StaticCompoundBody/Mc1/Village_X{x}_Z0.Nin_Ounce_NVN2.bphsc.zs");
            rom.game.insert(tile, bare.clone());
        }
        let tile = "Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let moves = |path: &str, value: &str| {
            let mut parts = Parts::default();
            let row = format!(r#"{{"op": "set", "hash": "0x70", "path": "{path}", "value": {value}}}"#);
            let text = format!(r#"{{"target": "Banc/Mc1/Village_Static.bcett.byml.zs", "placements": [{row}]}}"#);
            patch(&rom, &mut parts, 1, "patches/village.json", &text);
            parts
        };
        // (what a start reads of the game: the placements, then the tiles)
        let start = |parts: &Parts, copies: &[(&str, usize, &str)]| {
            let before = rom.game_reads.get();
            let served = run(&rom, parts, copies, &[tile])[0].clone();
            (served, rom.game_reads.get() - before)
        };
        let (nothing, reads) = start(&moves("Gyaml", r#""Work/Actor/Lamp.engine__actor__ActorParam.gyml""#), &[]);
        assert!(nothing.is_none() && reads == 1, "nothing moved: {reads} files read");
        let parts = moves("Translate", "[-6, 98.5, 9]");
        let (first, reads) = start(&parts, &[]);
        assert!(first.is_some() && reads == 1 + 9, "every tile once: {reads} files read");
        let (again, reads) = start(&parts, &[]);
        assert!(again == first && reads == 1 + 1, "its own tile only: {reads} files read");
        // (what is known is of the game's tiles: a mod's own elsewhere on the map, holding the torch too, follows)
        let theirs = "Phive/StaticCompoundBody/Mc1/Village_X5_Z0.Nin_Ounce_NVN2.bphsc.zs";
        rom.put("/mods/2/romfs/tile", &rom.game[tile].clone());
        let copies = [(theirs, 2, "/mods/2/romfs/tile")];
        assert_eq!(run(&rom, &parts, &copies, &[theirs])[0], first, "the mod's tile follows");
        assert_eq!(start(&parts, &[]).0, first, "and the game's own once that mod is off");
        // (a record cut short, whatever its first lines say, or not there, is not believed)
        let records = |rom: &MemRom| -> Vec<PathBuf> {
            rom.host.borrow().keys().filter(|p| p.extension().is_some_and(|e| e == "tiles")).cloned().collect()
        };
        for damage in [|d: &mut Vec<u8>| d.truncate(d.len() - 20), |d: &mut Vec<u8>| d.clear()] {
            for path in records(&rom) {
                damage(rom.host.borrow_mut().get_mut(&path).unwrap());
            }
            let (again, reads) = start(&parts, &[]);
            assert!(again == first && reads == 1 + 9, "read anew: {reads} files read");
        }
    }

    /// What a start keeps of the compounds never leaves a body behind: a patch edited, another mod's patch added or
    /// taken off, and the game's own files changed each have the newly moved placement's body follow.
    #[test]
    fn a_change_after_the_first_start_has_the_newly_moved_bodies_follow_too() {
        use crate::phive::{Placed, Solid, shapes, static_compound};
        let mut rom = MemRom::default();
        village_game(&mut rom);
        // (a well in a tile of its own, which the torch's record does not name)
        let banc = "Banc/Mc1/Village_Static.bcett.byml.zs";
        let actors = [(0xc0, [4.0, 98.5, 4.0]), (0x70, [-4.0, 98.5, 2.0]), (0xe0, [44.0, 98.5, 4.0])];
        rom.game.insert(banc.into(), village_actors(&actors));
        let tile = |x: i32| format!("Phive/StaticCompoundBody/Mc1/Village_X{x}_Z0.Nin_Ounce_NVN2.bphsc.zs");
        let holding = |hash: u64, at: [f64; 3]| {
            let c: Vec<[f64; 3]> =
                (0..8).map(|i| [0, 1, 2].map(|k| at[k] + if i >> k & 1 == 1 { 0.5 } else { -0.5 })).collect();
            let surface = shapes::Surface { material: 14, sub: 0, tags: 0, layers: 0x39_afff, sublayers: 0xffff };
            let bodies = vec![shapes::Body { quads: shapes::hull(&c), surface, layer: 2, persistence: 1 }];
            let floor = [Solid::ground([at[0], 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
            static_compound("Village", 1, &floor, &[Placed { hash, bodies }], &[]).unwrap()
        };
        rom.game.insert(tile(1), holding(0xe0, [44.0, 98.5, 4.0]));
        rom.game.insert(tile(2), holding(0x99, [84.0, 98.5, 4.0]));
        let moves = |parts: &mut Parts, rom: &MemRom, layer: usize, hashes: &[&str]| {
            let row =
                |h: &&str| format!(r#"{{"op": "set", "hash": "{h}", "path": "Translate/2", "value": {{"$add": 3}}}}"#);
            let rows = hashes.iter().map(row).collect::<Vec<_>>().join(", ");
            let text = format!(r#"{{"target": "{banc}", "placements": [{rows}]}}"#);
            // (a file of its own for each patch, so that one put back is what it was)
            patch(rom, parts, layer, &format!("patches/{}.json", hashes.join("-")), &text);
        };
        let followed = |rom: &MemRom, parts: &Parts| -> Vec<bool> {
            run(rom, parts, &[], &[&tile(0), &tile(1), &tile(2)]).iter().map(Option::is_some).collect()
        };
        let (mut torch, mut both, mut two_mods) = (Parts::default(), Parts::default(), Parts::default());
        moves(&mut torch, &rom, 1, &["0x70"]);
        assert_eq!(followed(&rom, &torch), [true, false, false], "the torch's tile, kept");
        assert_eq!(followed(&rom, &torch), [true, false, false], "a later start");
        moves(&mut both, &rom, 1, &["0x70", "0xe0"]);
        assert_eq!(followed(&rom, &both), [true, true, false], "the patch edited: the well's too");
        assert_eq!(followed(&rom, &torch), [true, false, false], "and back");
        moves(&mut two_mods, &rom, 1, &["0x70"]);
        moves(&mut two_mods, &rom, 2, &["0xe0"]);
        assert_eq!(followed(&rom, &two_mods), [true, true, false], "another mod's patch of the same map");
        assert_eq!(followed(&rom, &torch), [true, false, false], "that mod off");
        // (the game's files changed: the torch baked in another tile, its build the same or not)
        rom.game.insert(tile(2), village_compound([84.0, 98.5, 4.0], [-4.0, 98.5, 2.0]));
        assert_eq!(followed(&rom, &torch), [true, false, true], "a tile of another size");
        rom.build = "another build".to_owned();
        let (was, now) = (rom.game[&tile(1)].len(), holding(0x70, [44.0, 98.5, 4.0]));
        assert_eq!(now.len(), was, "only the build tells them apart");
        rom.game.insert(tile(1), now);
        assert_eq!(followed(&rom, &torch), [true, true, true], "another build of the game");
    }

    /// Review 8594 (#3945): a mod that patches a map's placements and ships the map's compound with the bodies already
    /// where they belong has it served as it is, never moved a second time. Another mod's compound still follows.
    #[test]
    fn baked_bodies_follow_in_another_mods_compound_never_in_the_patching_mods_own() {
        let mut rom = MemRom::default();
        village_game(&mut rom);
        let tile = "Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/village.json",
            r#"{"target": "Banc/Mc1/Village_Static.bcett.byml.zs", "placements": [
              {"op": "set", "hash": "0x70", "path": "Translate", "value": [-6, 98.5, 9]}]}"#,
        );
        let moved = run(&rom, &parts, &[], &[tile])[0].clone().expect("the game's tile follows the patch");
        for layer in [1, 2] {
            rom.put(&format!("/mods/{layer}/romfs/{tile}"), &moved);
        }
        let own = run(&rom, &parts, &[(tile, 1, &format!("/mods/1/romfs/{tile}"))], &[tile]);
        assert!(own[0].as_ref().is_none_or(|b| *b == moved), "its own compound, not moved twice");
        let other = run(&rom, &parts, &[(tile, 2, &format!("/mods/2/romfs/{tile}"))], &[tile]);
        assert!(other[0].as_ref().is_some_and(|b| *b != moved), "a compound of a mod that patches nothing follows");
    }

    /// BeanBot's review 9119 (#4531): a mod's whole placement file puts an actor in a tile the game has not, and ships that
    /// tile (its name's letters as it likes). Another mod's patch of that actor has its body follow there, at the first start
    /// and at later ones, as on a map that is all the mod's own.
    #[test]
    fn baked_bodies_follow_in_a_tile_only_a_mod_has() {
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
        // (the game's village with a tile more, then a map the game knows nothing of)
        for (folder, map) in [("Mc1", "Village"), ("Mine", "Hamlet")] {
            let mut rom = MemRom::default();
            village_game(&mut rom);
            let banc = format!("Banc/{folder}/{map}_Static.bcett.byml.zs");
            let theirs =
                format!("Phive/StaticCompoundBody/{folder}/{}_x7_Z0.Nin_Ounce_NVN2.bphsc.zs", map.to_lowercase());
            rom.put("/mods/1/romfs/banc", &village_actors(&[(0xc0, [4.0, 98.5, 4.0]), (0x71, [9.0, 98.5, 2.0])]));
            rom.put("/mods/1/romfs/tile", &hashed(&village_compound([4.0, 98.5, 4.0], [9.0, 98.5, 2.0]), 0x70, 0x71));
            let mut parts = Parts::default();
            let row = r#"{"op": "set", "hash": "0x71", "path": "Translate", "value": [9, 98.5, 12]}"#;
            let text = format!(r#"{{"target": "{banc}", "placements": [{row}]}}"#);
            patch(&rom, &mut parts, 2, "patches/village.json", &text);
            let copies = [(&*banc, 1, "/mods/1/romfs/banc"), (&*theirs, 1, "/mods/1/romfs/tile")];
            let from = rom.host.borrow()[Path::new("/mods/1/romfs/tile")].clone();
            for start in ["the first start", "a later one"] {
                let made = run(&rom, &parts, &copies, &[&theirs])[0].clone();
                let made = made.unwrap_or_else(|| panic!("{map}, {start}: the mod's own tile is served edited"));
                let went = body_moved(&from, &made, 0x71);
                assert!(near(went, [0.0, 0.0, 10.0]), "{map}, {start}: {went:?}");
                assert!(near(body_moved(&from, &made, 0xc0), [0.0; 3]), "{map}, {start}: the crate stays");
            }
        }
    }

    /// One mod ships only the tile, another the placement file that puts the actor in it, and a patch moves it: where the
    /// first mod meant the actor to be is not known, so its body stays, and the log says so.
    #[test]
    fn a_body_in_one_mods_tile_of_a_placement_only_another_mod_has_stays_and_is_said() {
        let mut rom = MemRom::default();
        village_game(&mut rom);
        host_sys::fake::reset();
        let banc = "Banc/Mc1/Village_Static.bcett.byml.zs";
        let theirs = "Phive/StaticCompoundBody/Mc1/Village_X7_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let actors = [(0xc0, [4.0, 98.5, 4.0]), (0x70, [-4.0, 98.5, 2.0]), (0x71, [9.0, 98.5, 2.0])];
        let baked = hashed(&village_compound([4.0, 98.5, 4.0], [9.0, 98.5, 2.0]), 0x70, 0x71);
        rom.put("/mods/1/romfs/banc", &village_actors(&actors));
        rom.put("/mods/3/romfs/tile", &baked);
        let mut parts = Parts::default();
        let row = r#"{"op": "set", "hash": "0x71", "path": "Translate", "value": [9, 98.5, 12]}"#;
        let text = format!(r#"{{"target": "{banc}", "placements": [{row}]}}"#);
        patch(&rom, &mut parts, 2, "patches/village.json", &text);
        let copies = [(banc, 1, "/mods/1/romfs/banc"), (theirs, 3, "/mods/3/romfs/tile")];
        let made = run(&rom, &parts, &copies, &[theirs])[0].clone();
        assert!(made.is_none_or(|b| b == baked), "its body where its mod baked it");
        let lines = host_sys::fake::log_lines();
        assert!(lines.iter().any(|(_, t)| t.contains(theirs) && t.contains("they stay where they were")), "{lines:?}");
    }

    /// A compound with the actor `from` under the hash `to`.
    fn hashed(compound: &[u8], from: u64, to: u64) -> Vec<u8> {
        let mut out = compound.to_vec();
        // (its actors: the second section, 32 bytes each, the hash the second eight)
        let actors = u32::from_le_bytes(out[16..20].try_into().unwrap()) as usize;
        let hash = |k: usize| actors + 32 * k + 8;
        let at = (0..8).map(hash).find(|&at| out[at..at + 8] == from.to_le_bytes()).unwrap();
        out[at..at + 8].copy_from_slice(&to.to_le_bytes());
        assert!(crate::phive::edit::Compound::read(&out).unwrap().instances_of(&out, to).unwrap().len() == 1);
        out
    }

    /// A mod's own compound is its answer to the placements it patches, though another mod's whole copy above takes its
    /// patch: served as it is when a third mod's patch moves them on, never moved from the game's places.
    #[test]
    fn a_patching_mods_own_compound_is_left_alone_though_its_patch_is_taken() {
        let mut rom = MemRom::default();
        village_game(&mut rom);
        host_sys::fake::reset();
        let banc = "Banc/Mc1/Village_Static.bcett.byml.zs";
        let tile = "Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let baked = village_compound([4.0, 98.5, 4.0], [-6.0, 98.5, 2.0]);
        rom.put("/mods/1/romfs/tile", &baked);
        rom.put("/mods/2/romfs/banc", &village_actors(&[(0xc0, [4.0, 98.5, 4.0]), (0x70, [-4.0, 98.5, 2.0])]));
        let mut parts = Parts::default();
        for (layer, x) in [(1, -6), (3, 20)] {
            let row = format!(r#"{{"op": "set", "hash": "0x70", "path": "Translate", "value": [{x}, 98.5, 2]}}"#);
            let text = format!(r#"{{"target": "{banc}", "placements": [{row}]}}"#);
            patch(&rom, &mut parts, layer, "patches/village.json", &text);
        }
        let copies = [(tile, 1, "/mods/1/romfs/tile"), (banc, 2, "/mods/2/romfs/banc")];
        let made = run(&rom, &parts, &copies, &[tile])[0].clone();
        assert!(made.is_none_or(|b| b == baked), "the torch's body where its mod baked it");
        let lines = host_sys::fake::log_lines();
        assert!(lines.iter().any(|(_, t)| t.contains("served as it is")), "said: {lines:?}");
    }

    /// A compound that cannot be read (a mod's, cut short) is named in the log: why a wall's body stayed.
    #[test]
    fn a_compound_that_cannot_be_read_is_said() {
        let mut rom = MemRom::default();
        village_game(&mut rom);
        host_sys::fake::reset();
        let tile = "Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let mut parts = Parts::default();
        patch(
            &rom,
            &mut parts,
            1,
            "patches/village.json",
            r#"{"target": "Banc/Mc1/Village_Static.bcett.byml.zs", "placements": [{"op": "remove", "hash": "0xc0"}]}"#,
        );
        // (its file there, nothing read from it: as a frame that does not decode)
        run(&rom, &parts, &[(tile, 2, "/mods/2/romfs/cut")], &[tile]);
        let lines = host_sys::fake::log_lines();
        let said =
            format!("{tile}: cannot be read: its bodies do not follow Village_Static.bcett.byml.zs's placements");
        assert!(lines.iter().any(|(_, t)| t.contains(&said)), "{lines:?}");
    }

    /// A map's Static and Dynamic placements share its compounds: with both files patched, by one mod or by two, the
    /// second's edit is made on the first's, so the bodies of both follow. A mod's own compound is left alone for the
    /// file that mod patches, and follows for the other one.
    #[test]
    fn a_maps_static_and_dynamic_files_both_patched_have_the_bodies_of_both_follow() {
        let mut rom = MemRom::default();
        village_game(&mut rom);
        // (the crate placed by the Static file, the torch by the Dynamic one, both baked in the one tile)
        let file = |kind: &str| format!("Banc/Mc1/Village_{kind}.bcett.byml.zs");
        rom.game.insert(file("Static"), village_actors(&[(0xc0, [4.0, 98.5, 4.0])]));
        rom.game.insert(file("Dynamic"), village_actors(&[(0x70, [-4.0, 98.5, 2.0])]));
        let tile = "Phive/StaticCompoundBody/Mc1/Village_X0_Z0.Nin_Ounce_NVN2.bphsc.zs";
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
        // (the crate 2 m further by the mod of the first layer, the torch 3 m by that of the second)
        let both = |crate_by: usize, torch_by: usize| {
            let mut parts = Parts::default();
            for (kind, by, hash, value) in
                [("Static", crate_by, "0xc0", "[6, 98.5, 4]"), ("Dynamic", torch_by, "0x70", "[-4, 98.5, 5]")]
            {
                let row = format!(r#"{{"op": "set", "hash": "{hash}", "path": "Translate", "value": {value}}}"#);
                let text = format!(r#"{{"target": "{}", "placements": [{row}]}}"#, file(kind));
                patch(&rom, &mut parts, by, &format!("patches/{kind}.json"), &text);
            }
            parts
        };
        let (crate_moved, torch_moved) = ([2.0, 0.0, 0.0], [0.0, 0.0, 3.0]);
        for (crate_by, torch_by) in [(1, 1), (1, 2), (2, 1)] {
            let parts = both(crate_by, torch_by);
            // (a later start reads what the first one noted of each file)
            for start in ["the first start", "a later one"] {
                let made = run(&rom, &parts, &[], &[tile])[0].clone().expect("the tile is served edited");
                let (c, t) = (body_moved(&rom.game[tile], &made, 0xc0), body_moved(&rom.game[tile], &made, 0x70));
                let who = format!("mods {crate_by} and {torch_by}, {start}");
                assert!(near(c, crate_moved) && near(t, torch_moved), "{who}: crate {c:?}, torch {t:?}");
            }
        }
        // (the first mod ships the tile, its own patch's crate moved in it already)
        rom.put("/mods/1/romfs/tile", &village_compound([6.0, 98.5, 4.0], [-4.0, 98.5, 2.0]));
        let made = run(&rom, &both(1, 2), &[(tile, 1, "/mods/1/romfs/tile")], &[tile])[0].clone();
        let made = made.expect("the first mod's tile is served edited");
        let (c, t) = (body_moved(&rom.game[tile], &made, 0xc0), body_moved(&rom.game[tile], &made, 0x70));
        assert!(near(c, crate_moved), "the crate where its mod baked it, not moved twice: {c:?}");
        assert!(near(t, torch_moved), "the torch follows the other mod's patch: {t:?}");
    }

    #[test]
    fn a_compound_is_found_by_its_map_s_placement_file() {
        assert_eq!(
            compounds_of("Banc/KakarikoVillage/KakarikoVillage_Child_Dynamic.bcett.byml.zs"),
            Some(("Phive/StaticCompoundBody/KakarikoVillage".to_owned(), "KakarikoVillage_Child".to_owned()))
        );
        assert_eq!(
            compounds_of("Banc/Mc1/Room_Static.bcett.byml"),
            Some(("Phive/StaticCompoundBody/Mc1".to_owned(), "Room".to_owned()))
        );
        assert_eq!(compounds_of("Banc/Mc1/Room.bcett.byml.zs"), None, "not a Static or Dynamic file");
        assert_eq!(compounds_of("Param/Room_Static.bcett.byml.zs"), None);
        let map = "KakarikoVillage_Child";
        assert!(compound_of_map("KakarikoVillage_Child_X3_Z4.Nin_Ounce_NVN2.bphsc.zs", map));
        assert!(compound_of_map("KakarikoVillage_Child.Nin_Ounce_NVN2.bphsc.zs", map));
        assert!(!compound_of_map("KakarikoVillage_Child_Alternative_X0_Z0.Nin_Ounce_NVN2.bphsc.zs", map));
        assert!(!compound_of_map("KakarikoVillage_Adult_X0_Z0.Nin_Ounce_NVN2.bphsc.zs", map));
        assert!(compound_of_map("kakarikovillage_child_x3_z4.nin_ounce_nvn2.bphsc.zs", map), "in any letters");
        assert!(!compound_of_map("KakarikoVillage_Child_X3_Z4.Nin_Ounce_NVN2.bphsh.zs", map), "not a compound");
    }
}
