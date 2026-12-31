//! The mods copied into a profile's `mods/` by hand written into its `profile.json`, so that a switch of one can be
//! kept (the builder's `set_mods` and `mod enable` take only a mod the list names) and one copied in later starts off.
//!
//! The first time, every mod found keeps what it did until then (an emulator mod on, a manifest mod off): nothing in a
//! profile says for sure whether it was played, and a mod that was on must not turn off. The list then holds
//! `"mods_recorded"` (`api::loader::list::RECORDED`), which every writer of `profile.json` keeps; a mod found after
//! that is written down off. Each mod written down off is marked `"copied"`.

use std::path::{Path, PathBuf};

use crate::cx::{BuilderCx, OutputMode, PlayRequest};
use crate::profile::{self, Result};

/// The mods of the profile at `dir` that its list does not name written into it, as the game's loader finds them
/// (`cache` the builder's, for its mod store). Their ids. A profile whose list cannot be read is left as it is.
///
/// # Errors
/// The profile cannot be read, locked or written.
pub fn record_mods(dir: &Path, cache: &Path) -> Result<Vec<String>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mods: PathBuf = dir.join(profile_mods::MODS);
    profile::edit(dir, |p| {
        // (read under the lock: the loader's own reading of the folders and the list)
        let state = reading(dir, cache);
        let mut done = Vec::new();
        for r in state.loader.rows() {
            // (a campaign's inline submod, a frozen copy's instance key `<campaign>~<id>` too, is no mod of the list:
            // its campaign's files, with no path of its own in mods/; nor is a reused pack's mod, that pack's list's)
            if r.system
                || r.dev
                || r.id.contains('~')
                || r.inline_of.is_some()
                || r.reused.is_some()
                || p.entry(&r.id).is_some()
            {
                continue;
            }
            let Ok(rel) = r.path.strip_prefix(&mods) else { continue };
            let path = rel.to_str().filter(|n| !n.is_empty() && !n.contains(['/', '\\']));
            let path = path.map(|n| format!("{}/{n}", profile_mods::MODS));
            // (the loader's own switch of a mod the list does not name: what it did until the first writing, off after)
            p.write_down(&r.id, path, r.enabled);
            done.push(r.id.clone());
        }
        p.set_recorded();
        Ok(done)
    })
}

/// A mod of a profile that is no mod of its list ([`brought`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    /// Its id, or a frozen copy's `<campaign>~<id>`.
    pub id: String,
    /// The campaign that holds it, or the folder of the reused pack.
    pub by: String,
    /// The permissions the `mod.toml` of the copy there asks for, required and optional, as the profile writes them.
    pub asks: Vec<String>,
}

/// The mods of the profile at `dir` that are no mods of its list, as the game's loader finds their files: those a
/// campaign of the profile holds inline and those of the packs its campaign reuses. A campaign that is off counts, as
/// a switch may turn it on.
#[must_use]
pub fn brought(dir: &Path, cache: &Path) -> Vec<Brought> {
    let found = reading(dir, cache).loader.brought_mods();
    let asks = |m: &api::manifest::ModManifest| m.all_permissions().map(|(p, _)| p.to_string()).collect();
    found.into_iter().map(|(id, by, m)| Brought { id, by, asks: asks(&m) }).collect()
}

/// The loader's own reading of the profile at `dir`, with nothing to play or confirm.
fn reading(dir: &Path, cache: &Path) -> crate::mods_state::ModsState {
    let play = |_: PlayRequest| std::process::ExitCode::FAILURE;
    let no = |_: &crate::cx::Confirmation| false;
    let cx = BuilderCx {
        profile_dir: Some(dir.to_path_buf()),
        game_input: None,
        version_dir: None,
        builds_dir: None,
        release: None,
        cache_dir: cache.to_path_buf(),
        output: OutputMode::Text,
        play: &play,
        confirm: &no,
    };
    crate::mods_state::read_with(&cx, cx.profile_dir.clone(), &[])
}

#[cfg(test)]
mod tests;
