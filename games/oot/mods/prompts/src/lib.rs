//! Button prompts, a system mod (`system/prompts`, #2434): the prompts' textures and layouts changed where the game
//! keeps them while it runs, and what the builder keeps of their game files (README.md).
//!
//! The host's prompts (`host/prompts.c`) build the files served at the start and choose the runs of a change; the
//! host's memory-pool HLE (`host/nvn_native.c`) tells this mod of each pool the game makes and finalizes. The entries
//! the host calls are `longshot-game`'s (`sysmods.rs`, `game.h`), over the functions here. Each takes the lock of its
//! file: a finalize waits for a change being written, as the game frees the memory once it returns.

pub mod base;
pub mod guide;
pub mod live;
pub mod over;

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use api::mods::{Mod, ModCx, ModError};

use base::{Base, Patch, Run};
use live::{Pool, Put, Range, Region, Textures};
use over::Pictures;

/// The mod's id.
pub const ID: &str = "system/prompts";

/// Button prompts: its work is the host's events'; nothing to start.
#[derive(Debug, Default)]
pub struct Prompts;

impl Mod for Prompts {
    fn start(&mut self, _cx: &mut ModCx<'_>) -> Result<(), ModError> {
        Ok(())
    }
}

api::native_mod!(Prompts);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

static TEXTURES: Mutex<Option<Textures>> = Mutex::new(None);
static LAYOUTS: Mutex<Option<Region>> = Mutex::new(None);
/// A mod's own textures opened since: looked for before those known, theirs once their pool is made.
static OPENED: Mutex<Option<Textures>> = Mutex::new(None);
/// The buttons' pictures that are a mod's own ([`Pictures::theirs`]'s bits), as last seen.
static THEIRS: AtomicU32 = AtomicU32::new(0);
/// The textures' pool's storage once found (0 none): a finalize of another pool is told apart without the lock.
static POOL_LO: AtomicU64 = AtomicU64::new(0);
/// How many times the textures' pool was found: the host's part of the textures follows the file as served again.
static POOL_FOUND: AtomicU32 = AtomicU32::new(0);
/// Where the layouts are (0 not found, or gone).
static LAYOUTS_AT: AtomicU64 = AtomicU64::new(0);

/// The game's file (`rel` in the RomFS) as it streams, checked against `base`, with `runs` written over it, written to
/// `out` as a zstd frame of raw blocks: `true` when the whole file came as the base says it, and was written.
#[must_use]
pub fn patch_file(rel: &str, base: &Base, runs: Vec<Run<'_>>, out: &std::path::Path) -> bool {
    let Ok(f) = std::fs::File::create(out) else { return false };
    let Some(mut patch) = Patch::begin(std::io::BufWriter::new(f), base, runs) else { return false };
    let streamed = host_sys::romfs::zs_stream(rel, |piece| patch.feed(piece));
    streamed && patch.end()
}

/// The textures as served (`Common.bntx`'s base and the runs written over it): the pool is looked for from now on.
/// `false` when they are not a texture file known (they change at the next start then).
pub fn textures_served(base: Arc<Base>, runs: &[Run<'_>]) -> bool {
    let mut t = Textures::default();
    let ok = t.start(base, runs);
    THEIRS.store(0, Ordering::Release);
    *lock(&OPENED) = None;
    if !ok {
        host_sys::log::info("prompts: the textures are not a texture file known: they change at the next start");
    }
    *lock(&TEXTURES) = ok.then_some(t);
    ok
}

/// The game opened a mod's own copy of the textures: `head` its first bytes (its texture data's block's header in
/// them), `base` the game's file's. None of the prompts' textures is served for it: their pictures are written in its
/// pool once the game makes it, those the mod left as the game's. `false` when the copy is none this knows; the same one
/// opened again changes nothing.
pub fn textures_over(base: Arc<Base>, head: &[u8]) -> bool {
    let game = host_sys::romfs::zs_head(over::TEXTURES, over::head_len(&base).unwrap_or(0));
    let Some(p) = game.and_then(|game| Pictures::find(&base, &game, head)) else {
        host_sys::log::info(
            "prompts: a mod's own textures are not a texture file known: they stay as the mod has them",
        );
        return false;
    };
    let mut opened = lock(&OPENED);
    let same = |t: &Option<Textures>| t.as_ref().is_some_and(|t| t.over.as_ref() == Some(&p));
    if !same(&opened) && !(opened.is_none() && same(&lock(&TEXTURES))) {
        *opened = Some(Textures::over(base, p));
    }
    true
}

/// The buttons whose ocarina note's picture is a mod's own (bit `HOS_SW_*`).
#[must_use]
pub fn notes_theirs() -> u32 {
    THEIRS.load(Ordering::Acquire) & over::NOTES
}

/// The host's event: the game made a memory pool (its storage `mem`, `size` bytes).
pub fn pool(mem: u64, size: u64) {
    let mut opened = lock(&OPENED);
    let mut g = lock(&TEXTURES);
    let mut seen = opened.as_mut().map_or(Pool::No, |t| t.pool(mem, size));
    if seen != Pool::No {
        *g = opened.take();
        POOL_LO.store(0, Ordering::Release);
    } else if let Some(t) = g.as_mut() {
        seen = t.pool(mem, size);
    }
    drop(opened);
    let Some(t) = g.as_ref().filter(|_| seen != Pool::No) else { return };
    let theirs = t.over.is_some().then_some(t.theirs);
    THEIRS.store(t.theirs, Ordering::Release);
    if seen == Pool::Found {
        POOL_LO.store(mem, Ordering::Release);
        POOL_FOUND.fetch_add(1, Ordering::AcqRel);
    }
    drop(g);
    if let Some(theirs) = theirs {
        host_sys::log::info(&match theirs {
            0 => "prompts: a mod's own textures: every button's picture there is the game's, so ours show".to_owned(),
            _ => format!("prompts: a mod's own textures: left as the mod has them: {}", over::names(theirs)),
        });
    }
    if seen == Pool::Found {
        host_sys::log::info(&format!(
            "prompts: the textures' pool at {mem:#x} (+{size:#x}): a new face or new controls show at once"
        ));
    }
}

/// The host's event: the game finalized a memory pool (its storage `mem`). The textures' one is not written again
/// until the game makes it again; a change being written ends first.
pub fn pool_gone(mem: u64) {
    if POOL_LO.load(Ordering::Acquire) != mem || mem == 0 {
        return;
    }
    let ours = lock(&TEXTURES).as_mut().is_some_and(|t| t.pool_gone(mem));
    if ours {
        POOL_LO.store(0, Ordering::Release);
        host_sys::log::info(&format!(
            "prompts: the textures' pool at {mem:#x} was finalized: not written until the game makes it again"
        ));
    }
}

/// The textures' pool: (found now, how many times it was found).
#[must_use]
pub fn textures_found() -> (bool, u32) {
    (POOL_LO.load(Ordering::Acquire) != 0, POOL_FOUND.load(Ordering::Acquire))
}

/// A change's runs written over the textures' pool; `None` when the pool is not there (finalized since).
pub fn textures_write(runs: &[Run<'_>]) -> Option<Put> {
    let mut g = lock(&TEXTURES);
    let t = g.as_mut().filter(|t| t.region.base != 0)?;
    Some(t.region.put_runs(runs))
}

/// The layouts' base over a mod's own copy of them (`base` the game's), its runs' places the mod's ([`Base::moves`]),
/// as an earlier start kept it in `keep` for a file of this hash (`key`); `None` when it did not.
#[must_use]
pub fn layouts_kept(base: &Base, keep: &std::path::Path, key: u64) -> Option<Base> {
    let (moved, left) = over::kept(&std::fs::read(keep).ok()?, base, key)?;
    layouts_told(&moved, &left);
    Some(moved)
}

/// [`layouts_kept`] found in the mod's file itself (`file`, unpacked), and kept for the next start; an empty base when
/// nothing there is the prompts' to change. `None` when the game's own file cannot be read.
#[must_use]
pub fn layouts_over(base: &Base, file: &[u8], keep: &std::path::Path, key: u64) -> Option<Base> {
    let mut data = [0; 4];
    let head = base.at(12, &mut data).then(|| u32::from_le_bytes(data) as usize)?;
    let game = host_sys::romfs::zs_head(over::LAYOUTS, head)?;
    let (moved, left) = match over::layouts(base, &game, file) {
        Some((moved, left)) => (moved, left.join(", ")),
        None => (Base::over(&[], Vec::new(), Vec::new())?, String::new()),
    };
    layouts_told(&moved, &left);
    // (not written: found again at the next start)
    let _ = std::fs::write(keep, over::keep(&moved, &left, base, key));
    Some(moved)
}

fn layouts_told(moved: &Base, left: &str) {
    host_sys::log::info(&match left {
        _ if moved.size == 0 => {
            "prompts: a mod's own layouts: none the prompts change is the game's there: left as they are".to_owned()
        }
        "" => "prompts: a mod's own layouts: every one the prompts change is the game's there, so ours are put in"
            .to_owned(),
        left => format!("prompts: a mod's own layouts: left as the mod has them: {left}"),
    });
}

/// Where the host found the layouts (`base`, `n` bytes of `src`'s file), and the ranges of the runs served still as
/// served there: written guarded from now on.
pub fn layouts_found(src: Arc<Base>, base: u64, n: u64, kept: Vec<Range>) {
    let hi = base.wrapping_add(n);
    *lock(&LAYOUTS) =
        Some(Region { src: Some(src), base, lo: base, hi, ranges: kept, guarded: true, ..Region::default() });
    LAYOUTS_AT.store(base, Ordering::Release);
}

/// Where the layouts are, 0 not found (or gone).
#[must_use]
pub fn layouts_at() -> u64 {
    LAYOUTS_AT.load(Ordering::Acquire)
}

/// The layouts are no longer where they were found: nothing is written there again.
pub fn layouts_gone() {
    if let Some(r) = lock(&LAYOUTS).as_mut() {
        r.base = 0;
    }
    LAYOUTS_AT.store(0, Ordering::Release);
}

/// A change's runs written over the layouts, guarded; `None` when they are not found.
pub fn layouts_write(runs: &[Run<'_>]) -> Option<Put> {
    let mut g = lock(&LAYOUTS);
    let r = g.as_mut().filter(|r| r.base != 0)?;
    Some(r.put_runs(runs))
}

#[cfg(test)]
mod tests {
    #[test]
    fn its_manifest_is_a_required_system_mod_without_settings() {
        let m = super::manifest();
        assert_eq!(m.id, super::ID);
        assert!(m.settings.is_empty());
    }
}
