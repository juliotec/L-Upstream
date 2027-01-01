//! `longshot/files` (files.c): a mod's own files, read-only, with no permission.
//!
//! Paths are relative to the mod's folder, `/` between folders, UTF-8, 1 to 511 bytes, with no empty, `.` or `..`
//! part, no `\` or `:`, no leading `/` and no part the disk refuses ([`crate::disk::part_ok`]); never through a link
//! (the disk's `read_inside`). A part that starts with `.` or is `node_modules` is the author's, never read or listed.
//!
//! `text`, `bytes` and `json` are read on a reader thread of their own and settle their Promise there (the script sees
//! it at the next acquire phase), each at most [`FILES_MAX`] bytes, a mod's reads waiting at most [`FILES_PENDING`]
//! bytes together; `textSync` and `bytesSync` (a worker's, the content module's) read at the call; `list`, `exists` and
//! `size` look at the folder at the call.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bindings::{FilesApi, resolve};
use crate::call::{CallCx, ModId, Promise};
use crate::disk::{Disk, DiskError, EntryKind};
use crate::error::{ApiError, ApiResult, ErrorClass};
use crate::value::Json;

use super::Services;

/// One read, at most.
pub const FILES_MAX: usize = 4 << 20;
/// A mod's reads waiting, at most, in bytes.
pub const FILES_PENDING: usize = 16 << 20;
/// A path's bytes, at most.
pub const PATH_MAX_BYTES: usize = 511;
/// Folders `list` walks into, at most.
pub const LIST_DEPTH: usize = 12;
/// Names `list` gives, at most.
pub const FILES_LIST: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Bytes,
    Json,
}

struct Job {
    root: PathBuf,
    rel: String,
    kind: Kind,
    promise: Promise,
    /// Its bytes in the mod's reads waiting, given back when the job is done or dropped, on any path.
    _waiting: Waiting,
}

/// A read's bytes counted in its mod's reads waiting: taken back off the count when it is dropped.
struct Waiting {
    pending: Arc<Mutex<BTreeMap<ModId, usize>>>,
    owner: ModId,
    size: usize,
}

impl Waiting {
    /// `size` more bytes waiting for `owner`, within [`FILES_PENDING`].
    fn take(pending: &Arc<Mutex<BTreeMap<ModId, usize>>>, owner: &ModId, size: usize) -> ApiResult<Self> {
        let mut p = pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = p.entry(owner.clone()).or_default();
        if *n + size > FILES_PENDING {
            return Err(ApiError::limit(format!(
                "the mod's reads waiting come to more than {FILES_PENDING} bytes: wait for some"
            )));
        }
        *n += size;
        Ok(Self { pending: Arc::clone(pending), owner: owner.clone(), size })
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut p = self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(n) = p.get_mut(&self.owner) {
            *n = n.saturating_sub(self.size);
        }
    }
}

/// The files service's state: the reader thread's queue, made at the first read.
#[derive(Default)]
pub(crate) struct FilesService {
    reader: Option<Sender<Job>>,
    pending: Arc<Mutex<BTreeMap<ModId, usize>>>,
    /// The folder a mod reads its files from when its manifest names an `"anchor"` mod. `None` for a mod whose
    /// anchor is not running: its reads fail rather than fall back to its own folder.
    roots: BTreeMap<ModId, Option<PathBuf>>,
    /// The campaign each started mod serves (`files.campaign`), its id: set with its anchored folder, by one rule.
    campaigns: BTreeMap<ModId, String>,
}

impl FilesService {
    /// The job to the reader thread (made at the first): if it can't take it, the job is dropped, and with it its
    /// bytes waiting.
    fn submit(&mut self, disk: &Arc<dyn Disk>, job: Job) -> ApiResult<()> {
        if self.reader.is_none() {
            let (tx, rx) = channel::<Job>();
            let disk = Arc::clone(disk);
            let made = std::thread::Builder::new().name("lsmod-files".into()).spawn(move || {
                for j in rx {
                    run(disk.as_ref(), j);
                }
            });
            if made.is_err() {
                return Err(ApiError::host("the files' reader thread could not be made"));
            }
            self.reader = Some(tx);
        }
        if let Some(tx) = &self.reader
            && let Err(e) = tx.send(job)
        {
            self.reader = None; // (gone: the next read makes another)
            e.0.promise.reject(ApiError::host("the files' reader thread is gone"));
        }
        Ok(())
    }
}

fn hidden(part: &str) -> bool {
    part.starts_with('.') || part == "node_modules"
}

/// A path checked as a path inside the mod's folder (`folder`: "" is the folder itself), as `longshot/files` takes it
/// (`mod check` checks a literal path of the source with it).
pub fn path_ok(p: &str, folder: bool) -> ApiResult<String> {
    let p = if folder { p.trim_end_matches('/') } else { p };
    if folder && p.is_empty() {
        return Ok(String::new());
    }
    let bad = |why: &str| Err(ApiError::argument(format!("{:?}: {why}", p.chars().take(200).collect::<String>())));
    if p.is_empty() || p.len() > PATH_MAX_BYTES {
        return bad(&format!("a path is 1 to {PATH_MAX_BYTES} bytes"));
    }
    if p.starts_with('/') || p.contains('\\') || p.contains(':') {
        return bad("a path is relative to the mod's folder, '/' between folders, no '\\' or ':'");
    }
    for part in p.split('/') {
        if part.is_empty() || part == "." || part == ".." || !crate::disk::part_ok(part) {
            return bad("not a path inside the mod's folder (no empty, '.' or '..' part, no name a disk refuses)");
        }
        if hidden(part) {
            return bad("a part that starts with '.', or node_modules, is the author's and not the mod's");
        }
    }
    Ok(p.to_owned())
}

/// What `rel` is inside `root`: a file and its size, a folder, or nothing (every part checked: no link followed).
fn look(disk: &dyn Disk, root: &Path, rel: &str) -> Option<(EntryKind, u64)> {
    let mut at = root.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for (i, part) in parts.iter().enumerate() {
        at.push(part);
        let k = disk.kind(&at)?;
        let last = i + 1 == parts.len();
        if !last && k != EntryKind::Dir {
            return None;
        }
        if last {
            // (through the disk: a store mod's file is a blob of the store, at a pin's folder that is in no disk)
            let size = if k == EntryKind::File { disk.meta(&at).map_or(0, |(size, _)| size) } else { 0 };
            return (k != EntryKind::Other).then_some((k, size));
        }
    }
    None
}

/// The class of a read the disk refused: a file that is there but larger than a read takes is a limit, everything else
/// a file the mod does not have.
fn refused(e: &DiskError) -> ErrorClass {
    match e {
        DiskError::TooLarge(_) => ErrorClass::Limit,
        _ => ErrorClass::NotFound,
    }
}

fn run(disk: &dyn Disk, j: Job) {
    let r = disk.read_inside(&j.root, &j.rel, FILES_MAX);
    let name = match j.kind {
        Kind::Text => "text()",
        Kind::Bytes => "bytes()",
        Kind::Json => "json()",
    };
    let fail = |p: Promise, class: ErrorClass, why: String| {
        p.reject(ApiError::new(class, format!("longshot/files {name}: {}: {why}", j.rel)))
    };
    match (j.kind, r) {
        (_, Err(e)) => fail(j.promise, refused(&e), e.to_string()),
        (Kind::Bytes, Ok(b)) => resolve::files_bytes(j.promise, b),
        (Kind::Text, Ok(b)) => match String::from_utf8(b) {
            Ok(t) => resolve::files_text(j.promise, t),
            Err(_) => fail(j.promise, ErrorClass::Argument, "not UTF-8 text".into()),
        },
        (Kind::Json, Ok(b)) => {
            match std::str::from_utf8(&b).map_err(|_| ApiError::argument("not UTF-8")).and_then(Json::parse) {
                Ok(v) => resolve::files_json(j.promise, v),
                Err(e) => fail(j.promise, ErrorClass::Argument, format!("not JSON ({})", e.message)),
            }
        }
    }
}

impl Services {
    /// The folder `longshot/files` reads for a mod with an anchored manifest (`None`: its anchor is not running).
    pub fn set_files_root(&self, id: &ModId, root: Option<PathBuf>) {
        self.files.borrow_mut().roots.insert(id.clone(), root);
    }

    /// The campaign the mod `id` serves in this run (`files.campaign`; `None`: none, or it is not one of its): the
    /// loader's `served_campaign`, the rule its anchored folder follows too.
    pub fn set_files_campaign(&self, id: &ModId, campaign: Option<String>) {
        let mut f = self.files.borrow_mut();
        match campaign {
            Some(c) => f.campaigns.insert(id.clone(), c),
            None => f.campaigns.remove(id),
        };
    }

    /// What `files.campaign` answers the mod `id`, for the tests.
    #[cfg(test)]
    pub(crate) fn files_campaign(&self, id: &ModId) -> Option<String> {
        self.files.borrow().campaigns.get(id).cloned()
    }

    /// (the fake game, modtool's, alone: the game's frame never waits for a file) Waits until the reader's thread has
    /// answered every read of the mods' own files, as [`Services::content_reads_settle`] does for the game's: a test's
    /// frames go by faster than the game's, and an answer would otherwise come a number of frames later that the disk
    /// decides. `limit` is one read's: it starts again as each is answered, so many slow files are waited for one
    /// after the other. `false` when one takes longer.
    pub fn files_reads_settle(&self, limit: Duration) -> bool {
        let pending = Arc::clone(&self.files.borrow().pending);
        let (mut since, mut last) = (Instant::now(), usize::MAX);
        loop {
            // (each read holds the count until it is answered, so an empty file, 0 bytes of it, is waited for too:
            // this one and the service's own are left once none does)
            let held = Arc::strong_count(&pending);
            if held <= 2 {
                return true;
            }
            if held != last {
                (since, last) = (Instant::now(), held);
            }
            if since.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn files_root(&self, cx: &CallCx<'_>) -> ApiResult<PathBuf> {
        self.data_root(cx.mod_id).map_err(ApiError::context)
    }

    /// The folder a mod's data and assets are read from: `longshot/files`, and its models (`gfx.model`), sounds
    /// (`audio.load`), billboards' and UI's images: the campaign's anchored folder when its manifest names an
    /// `"anchor"`, else its own folder. A mod's own code, strings, shaders and hook sites are always in its own folder.
    pub(crate) fn data_root(&self, id: &ModId) -> Result<PathBuf, &'static str> {
        match self.files.borrow().roots.get(id) {
            Some(Some(root)) => Ok(root.clone()),
            Some(None) => Err("the mod's campaign is not running"),
            None => self.mod_root(id).ok_or("the mod has no folder"),
        }
    }

    /// A file of a mod's data folder ([`Self::data_root`]), at most `limit` bytes.
    pub(crate) fn data_file(&self, id: &ModId, rel: &str, limit: usize) -> Result<Vec<u8>, String> {
        let root = self.data_root(id)?;
        self.disk.read_inside(&root, rel, limit).map_err(|e| e.to_string())
    }

    fn files_enqueue(&self, cx: &CallCx<'_>, path: &str, kind: Kind, promise: Promise) -> ApiResult<()> {
        let rel = path_ok(path, false)?;
        let root = self.files_root(cx)?;
        let size = match look(self.disk.as_ref(), &root, &rel) {
            Some((EntryKind::File, s)) => usize::try_from(s).unwrap_or(usize::MAX),
            _ => {
                promise.reject(ApiError::new(ErrorClass::NotFound, format!("{rel}: no such file in the mod's folder")));
                return Ok(());
            }
        };
        if size > FILES_MAX {
            promise.reject(ApiError::limit(format!("{rel}: {size} bytes, more than the {FILES_MAX} a read takes")));
            return Ok(());
        }
        let mut f = self.files.borrow_mut();
        let waiting = Waiting::take(&f.pending, cx.mod_id, size)?;
        let job = Job { root, rel, kind, promise, _waiting: waiting };
        f.submit(&self.disk, job)
    }

    pub(crate) fn files_now(&self, cx: &CallCx<'_>, path: &str) -> ApiResult<Vec<u8>> {
        self.files_read_in(&self.files_root(cx)?, path)
    }

    /// [`Self::files_now`] in the folder `root`.
    pub(crate) fn files_read_in(&self, root: &Path, path: &str) -> ApiResult<Vec<u8>> {
        let rel = path_ok(path, false)?;
        self.disk.read_inside(root, &rel, FILES_MAX).map_err(|e| ApiError::new(refused(&e), format!("{rel}: {e}")))
    }

    /// A file of the caller's folder (as `files_now` finds it: no link, a plain file) as the host file that holds it,
    /// for a reader that opens it itself (the title screen's video and music).
    pub(crate) fn files_host_file(&self, cx: &CallCx<'_>, path: &str) -> ApiResult<PathBuf> {
        self.files_host_in(&self.files_root(cx)?, path)
    }

    /// [`Self::files_host_file`] in the folder `root`.
    pub(crate) fn files_host_in(&self, root: &Path, path: &str) -> ApiResult<PathBuf> {
        let rel = path_ok(path, false)?;
        match look(self.disk.as_ref(), root, &rel) {
            Some((EntryKind::File, _)) => Ok(self.disk.host_path(&root.join(&rel))),
            _ => Err(ApiError::new(ErrorClass::NotFound, format!("{rel}: no such file in the mod's folder"))),
        }
    }

    fn walk(&self, root: &Path, rel: &str, depth: usize, out: &mut Vec<String>) -> bool {
        let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(rel) };
        let Some(entries) = self.disk.list(&dir) else { return true };
        for e in entries {
            let Some(name) = e.name.filter(|n| !hidden(n) && crate::disk::part_ok(n)) else { continue };
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if path.len() > PATH_MAX_BYTES {
                continue;
            }
            match e.kind {
                EntryKind::File => {
                    if out.len() >= FILES_LIST {
                        return false;
                    }
                    out.push(path);
                }
                EntryKind::Dir if depth < LIST_DEPTH && !self.walk(root, &path, depth + 1, out) => {
                    return false;
                }
                _ => {}
            }
        }
        true
    }
}

impl FilesApi for Services {
    fn text(&self, cx: &mut CallCx<'_>, path: &str, promise: Promise) -> ApiResult<()> {
        self.files_enqueue(cx, path, Kind::Text, promise)
    }

    fn bytes(&self, cx: &mut CallCx<'_>, path: &str, promise: Promise) -> ApiResult<()> {
        self.files_enqueue(cx, path, Kind::Bytes, promise)
    }

    fn json(&self, cx: &mut CallCx<'_>, path: &str, promise: Promise) -> ApiResult<()> {
        self.files_enqueue(cx, path, Kind::Json, promise)
    }

    fn text_sync(&self, cx: &mut CallCx<'_>, path: &str) -> ApiResult<String> {
        String::from_utf8(self.files_now(cx, path)?).map_err(|_| ApiError::argument(format!("{path}: not UTF-8 text")))
    }

    fn bytes_sync(&self, cx: &mut CallCx<'_>, path: &str) -> ApiResult<Vec<u8>> {
        self.files_now(cx, path)
    }

    fn list(&self, cx: &mut CallCx<'_>, folder: &str) -> ApiResult<Vec<String>> {
        let rel = path_ok(folder, true)?;
        let root = self.files_root(cx)?;
        if !rel.is_empty() && !matches!(look(self.disk.as_ref(), &root, &rel), Some((EntryKind::Dir, _))) {
            return Err(ApiError::new(ErrorClass::NotFound, format!("{rel}: no such folder in the mod's folder")));
        }
        let mut out = Vec::new();
        if !self.walk(&root, &rel, 0, &mut out) {
            return Err(ApiError::limit(format!(
                "{} holds more than {FILES_LIST} files: list a folder inside it",
                if rel.is_empty() { "the mod's folder" } else { &rel }
            )));
        }
        out.sort();
        Ok(out)
    }

    fn exists(&self, cx: &mut CallCx<'_>, path: &str) -> ApiResult<bool> {
        let rel = path_ok(path, false)?;
        Ok(self
            .files_root(cx)
            .is_ok_and(|root| matches!(look(self.disk.as_ref(), &root, &rel), Some((EntryKind::File, _)))))
    }

    fn campaign(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<String>> {
        Ok(self.files.borrow().campaigns.get(cx.mod_id).cloned())
    }

    fn size(&self, cx: &mut CallCx<'_>, path: &str) -> ApiResult<Option<i64>> {
        let rel = path_ok(path, false)?;
        Ok(self.files_root(cx).ok().and_then(|root| match look(self.disk.as_ref(), &root, &rel) {
            Some((EntryKind::File, s)) => Some(i64::try_from(s).unwrap_or(i64::MAX)),
            _ => None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(f: &FilesService, owner: &ModId) -> usize {
        f.pending.lock().unwrap().get(owner).copied().unwrap_or(0)
    }

    #[test]
    fn reads_waiting_are_given_back_when_the_reader_cannot_take_them() {
        let mut f = FilesService::default();
        let owner = ModId::new("o/n");
        let disk: Arc<dyn Disk> = Arc::new(crate::disk::OsDisk);
        // (a reader that is gone: its queue's other end dropped)
        let (tx, rx) = channel::<Job>();
        drop(rx);
        f.reader = Some(tx);
        let w = Waiting::take(&f.pending, &owner, 1000).unwrap();
        assert_eq!(waiting(&f, &owner), 1000);
        let promise = Arc::new(crate::call::Settlements::default()).promise(1);
        let job = Job { root: PathBuf::new(), rel: "x".into(), kind: Kind::Bytes, promise, _waiting: w };
        assert!(f.submit(&disk, job).is_ok());
        assert_eq!(waiting(&f, &owner), 0);
        assert!(f.reader.is_none());
        // (and the limit holds, giving nothing when it refuses)
        let held = Waiting::take(&f.pending, &owner, FILES_PENDING).unwrap();
        assert!(Waiting::take(&f.pending, &owner, 1).is_err());
        drop(held);
        assert_eq!(waiting(&f, &owner), 0);
    }

    /// An anchored mod's data and assets (models, sounds, images, its declarations' files) are read from the campaign's
    /// folder, as `longshot/files` reads it; a mod with no anchor reads its own; one whose campaign is not running reads
    /// nothing rather than its own folder.
    #[test]
    fn an_anchored_mod_reads_its_data_and_assets_from_the_campaign_s_folder() {
        let disk = Arc::new(crate::disk::MemDisk::new());
        disk.put("/p/mods/lib/items/mesh.glb", "the library's own");
        disk.put("/p/mods/story/data/items/mesh.glb", "the campaign's");
        let services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let id = ModId::new("mooki/items");
        services.set_mod_root(&id, Some(PathBuf::from("/p/mods/lib")));
        assert_eq!(services.data_file(&id, "items/mesh.glb", 64).unwrap(), b"the library's own");
        services.set_files_root(&id, Some(PathBuf::from("/p/mods/story/data")));
        assert_eq!(services.data_root(&id), Ok(PathBuf::from("/p/mods/story/data")));
        assert_eq!(services.data_file(&id, "items/mesh.glb", 64).unwrap(), b"the campaign's");
        services.set_files_root(&id, None);
        assert_eq!(services.data_root(&id), Err("the mod's campaign is not running"));
        assert!(services.data_file(&id, "items/mesh.glb", 64).is_err());
    }

    /// The fake game's frame barrier (modtool's Session::frame): while the reader holds a read, an empty file's too, the
    /// wait says so and nothing is settled; once it answers, the wait ends and the answer is there to take at once.
    #[test]
    fn a_frame_waits_for_a_file_being_read_and_takes_its_answer_at_once() {
        let mem = Arc::new(crate::disk::MemDisk::new());
        mem.put("/m/a/empty.txt", "");
        let disk: Arc<dyn Disk> = mem;
        let services = Services::for_tests(Arc::clone(&disk));
        assert!(services.files_reads_settle(Duration::ZERO), "nothing is read yet");
        // (the reader is the test's: it reads when it is told to)
        let (tx, rx) = channel::<Job>();
        let main = game_sites::MainThread::for_tests();
        let settlements = Arc::new(crate::call::Settlements::default());
        {
            let mut f = services.files.borrow_mut();
            f.reader = Some(tx);
            let w = Waiting::take(&f.pending, &ModId::new("o/n"), 0).unwrap();
            let promise = settlements.promise(7);
            let job = Job { root: "/m/a".into(), rel: "empty.txt".into(), kind: Kind::Text, promise, _waiting: w };
            f.submit(&disk, job).unwrap();
        }
        assert!(!services.files_reads_settle(Duration::from_millis(50)), "the read is held: the wait says one waits");
        assert!(settlements.take(&main).is_empty(), "nothing is answered while the reader holds it");

        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            run(disk.as_ref(), rx.recv().unwrap());
        });
        assert!(services.files_reads_settle(Duration::from_secs(5)), "the reader answered within the wait");
        assert_eq!(settlements.take(&main).len(), 1, "the answer is there when the wait ends");
        reader.join().unwrap();
        assert!(services.files_reads_settle(Duration::ZERO), "nothing waits after it");
    }

    /// Review of #4693: the wait's limit is each file's own. Three files that together take longer than it are all
    /// waited for, as each comes in time; one that alone takes longer is not.
    #[test]
    fn many_slow_files_each_have_the_whole_limit() {
        let services = Services::for_tests(Arc::new(crate::disk::MemDisk::new()));
        let read = |ms: &'static [u64]| {
            let (pending, owner) = (Arc::clone(&services.files.borrow().pending), ModId::new("o/n"));
            let mut held: Vec<Waiting> = ms.iter().map(|_| Waiting::take(&pending, &owner, 0).unwrap()).collect();
            std::thread::spawn(move || {
                for ms in ms {
                    std::thread::sleep(Duration::from_millis(*ms));
                    held.pop();
                }
            })
        };
        let limit = Duration::from_millis(1500);
        let reader = read(&[700, 700, 700]);
        assert!(services.files_reads_settle(limit), "each came within the limit, though not all together");
        reader.join().unwrap();
        let reader = read(&[10, 4000]);
        assert!(!services.files_reads_settle(limit), "the second takes longer than the limit");
        reader.join().unwrap();
    }

    /// A file that grew past a read's limit after its size was looked at: the reader thread's own refusal.
    #[test]
    fn the_reader_threads_refusals_say_too_large_and_missing_apart() {
        let mem = crate::disk::MemDisk::new();
        mem.put("/m/a/big.bin", vec![0u8; FILES_MAX + 1]);
        let settlements = Arc::new(crate::call::Settlements::default());
        let pending = Arc::default();
        let class = |id: u64, rel: &str| {
            let waiting = Waiting::take(&pending, &ModId::new("o/n"), 1).unwrap();
            let promise = settlements.promise(id);
            run(&mem, Job { root: "/m/a".into(), rel: rel.into(), kind: Kind::Bytes, promise, _waiting: waiting });
            match settlements.take_in_worker().as_slice() {
                [(at, crate::call::Settled::Whole(Err(e)))] if *at == id => e.class,
                other => panic!("{rel}: {other:?}"),
            }
        };
        assert_eq!(class(1, "big.bin"), ErrorClass::Limit);
        assert_eq!(class(2, "none.bin"), ErrorClass::NotFound);
    }

    #[test]
    fn a_files_size_is_the_disks_not_only_a_folder_on_the_system() {
        // (a disk whose files are nowhere on the system's, as a store mod's are: its size is still known, and charged
        // against the reads waiting)
        let mem = crate::disk::MemDisk::new();
        mem.put("/m/a/data/t.bin", vec![7u8; 1234]);
        let root = Path::new("/m/a");
        assert_eq!(look(&mem, root, "data/t.bin"), Some((EntryKind::File, 1234)));
        assert_eq!(look(&mem, root, "data").map(|(k, _)| k), Some(EntryKind::Dir));
        assert_eq!(look(&mem, root, "data/none.bin"), None);
    }

    #[test]
    fn paths_stay_inside_the_mods_folder() {
        assert_eq!(path_ok("data/table.json", false).as_deref(), Ok("data/table.json"));
        assert_eq!(path_ok("", true).as_deref(), Ok(""));
        assert_eq!(path_ok("data/", true).as_deref(), Ok("data"));
        for bad in ["", "/x", "a/../b", "a\\b", "c:x", ".git/config", "node_modules/x", "a//b"] {
            assert!(path_ok(bad, false).is_err(), "{bad}");
        }
    }
}
