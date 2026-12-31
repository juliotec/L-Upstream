//! The game's own name and icon, from its .nup, for the window's title and the name Windows shows for the exe.
//!
//! A title's metadata (at +0x20 of its record, [`crate::nup`]) is a list of records, each u32 kind, u32 size, then its
//! bytes: 1 the NPDM, 3 the icon (a JPEG), 4 the version ("1.1.1"), 5 the name, 8 a short name. What is read is kept in
//! the game folder, so an update built from the folder (with no .nup) has them too, and the game reads the title from
//! there: `longshot_title.txt` (its first line: host/hos_paths.h hos_game_title) and `.longshot_icon.jpg`. The name is the
//! game's package's, else the metadata's, else the file's own ([`name_of_file`]); without any the game is "Longshot".

use crate::nup::{Nup, read_at};
use build_base::{IoContext, Result};
use std::collections::BTreeMap;
use std::path::Path;

/// The window title's file in the game folder.
pub const TITLE_FILE: &str = "longshot_title.txt";
/// The icon's file in the game folder.
pub const ICON_FILE: &str = ".longshot_icon.jpg";
/// What follows the game's name in the window's title.
pub const SUFFIX: &str = " (Longshot)";
const ICON: u32 = 3;
const VERSION: u32 = 4;
const NAME: u32 = 5;

/// The name as the game writes it, from its package: a .nup's names are fit for a file name (its dumper drops what
/// Windows refuses in one, a colon say).
fn known_name(id: u64) -> Option<&'static str> {
    games::by_title(id).map(|g| g.name.as_str())
}

/// The name in a dump's file name as the dumpers write it, `<name> [<title id>][v<update>].nup`: many leave it out of
/// the metadata. `None` for any other file name, which may say anything.
fn name_of_file(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let (name, rest) = stem.split_once('[')?;
    let id = rest.split(']').next()?;
    let name = clean(name);
    (id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit()) && !name.is_empty()).then_some(name)
}

/// A title's metadata records, by kind (the first of each); what does not parse ends the list.
pub fn records(blob: &[u8]) -> BTreeMap<u32, &[u8]> {
    let mut out = BTreeMap::new();
    let mut at = 0usize;
    while at + 8 <= blob.len() {
        let kind = u32::from_le_bytes(blob[at..at + 4].try_into().unwrap_or_default());
        let size = u32::from_le_bytes(blob[at + 4..at + 8].try_into().unwrap_or_default()) as usize;
        let Some(body) = blob.get(at + 8..at + 8 + size) else { break };
        out.entry(kind).or_insert(body);
        at += 8 + size;
    }
    out
}

/// One line of printable text, at most 200 characters.
pub fn clean(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(200).collect()
}

/// The game's name and icon (a JPEG), from the newest title of the .nup; `None` when it has neither.
pub fn from_nup(nup: &Nup) -> Result<Option<(String, Option<Vec<u8>>)>> {
    let t = nup.pick_title(None)?;
    if let Some(map) = &nup.nx {
        let name = known_name(t.id).unwrap_or(&nup.nx_name).to_owned();
        let icon = crate::nup::nx::icon(nup, &map.header)?;
        return Ok((!name.is_empty() || icon.is_some()).then_some((name, icon)));
    }
    let (offset, size) = t.meta;
    let mut blob = Vec::new();
    if size <= 16 << 20 && offset.saturating_add(size) <= nup.len {
        blob.resize(size as usize, 0u8);
        let n = read_at(nup.file(), &mut blob, offset).at(nup.path())?;
        blob.truncate(n);
    }
    let meta = records(&blob);
    let name = known_name(t.id)
        .map(str::to_string)
        .or_else(|| meta.get(&NAME).map(|n| clean(&String::from_utf8_lossy(n))).filter(|n| !n.is_empty()))
        .or_else(|| name_of_file(nup.path()))
        .unwrap_or_default();
    let icon = meta.get(&ICON).filter(|i| i.starts_with(&[0xff, 0xd8, 0xff])).map(|i| i.to_vec());
    if name.is_empty() && icon.is_none() {
        return Ok(None);
    }
    Ok(Some((name, icon)))
}

/// Which version of the game a dump is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    /// As the console shows it (`1.2.0`), when the dump says it: not every dumper writes it.
    pub shown: Option<String>,
    /// Its update number: 0 the game with no update. `None` for a folder or a cartridge's copy, which has none.
    pub update: Option<u32>,
}

/// The version of the newest title of the .nup.
pub fn version_of_nup(nup: &Nup) -> Version {
    let Ok(t) = nup.pick_title(None) else { return Version::default() };
    if nup.nx.is_some() {
        return Version::default();
    }
    let (offset, size) = t.meta;
    let mut blob = Vec::new();
    if size <= 16 << 20 && offset.saturating_add(size) <= nup.len {
        blob.resize(size as usize, 0u8);
        let n = read_at(nup.file(), &mut blob, offset).unwrap_or(0);
        blob.truncate(n);
    }
    let shown = records(&blob).get(&VERSION).map(|v| clean(&String::from_utf8_lossy(v)));
    let shown = shown.filter(|v| v.starts_with(|c: char| c.is_ascii_digit()) && v.len() <= 16);
    Version { shown, update: Some(t.version) }
}

/// The game folder's copy of what was read (each file written only when it changed).
pub fn keep(game: &Path, name: &str, icon: Option<&[u8]>) -> Result<()> {
    if !name.is_empty() {
        build_base::fsx::write_if_changed(&game.join(TITLE_FILE), format!("{name}{SUFFIX}\n").as_bytes())?;
    }
    if let Some(icon) = icon {
        build_base::fsx::write_if_changed(&game.join(ICON_FILE), icon)?;
    }
    Ok(())
}

/// The window title and the icon the folder has.
pub fn kept(game: &Path) -> (Option<String>, Option<Vec<u8>>) {
    let title = std::fs::read_to_string(game.join(TITLE_FILE))
        .ok()
        .and_then(|t| Some(clean(t.lines().next()?)))
        .filter(|t| !t.is_empty());
    let icon = std::fs::read(game.join(ICON_FILE)).ok().filter(|i| !i.is_empty());
    (title, icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_names() {
        let mut blob = Vec::new();
        for (k, b) in [(4u32, &b"1.1.1"[..]), (5, b"Game\x07 Name "), (5, b"second")] {
            blob.extend_from_slice(&k.to_le_bytes());
            blob.extend_from_slice(&(b.len() as u32).to_le_bytes());
            blob.extend_from_slice(b);
        }
        blob.extend_from_slice(&[9, 0, 0, 0, 0xff, 0, 0, 0]); // (cut short: ends the list)
        let r = records(&blob);
        assert_eq!(r.len(), 2);
        assert_eq!(clean(&String::from_utf8_lossy(r[&5])), "Game Name");
        assert_eq!(known_name(0x0400486024dec000), Some("The Legend of Zelda: Ocarina of Time"));
        assert_eq!(known_name(0x0100000000001000), None);
    }

    #[test]
    fn a_dump_s_file_name_has_the_game_s_when_it_is_a_dumper_s() {
        let name = |f: &str| name_of_file(Path::new(f));
        assert_eq!(name("/dumps/A Game [0100000000001000][v65536].nup").as_deref(), Some("A Game"));
        assert_eq!(name("A Game [0100000000001000].nup").as_deref(), Some("A Game"));
        for other in ["game.nup", "A Game [dump].nup", "A Game [v65536].nup", "[0100000000001000].nup"] {
            assert_eq!(name(other), None, "{other}");
        }
    }

    #[test]
    fn kept_in_the_folder() {
        let d = std::env::temp_dir().join(format!("game-files-title-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(kept(&d), (None, None));
        keep(&d, "A Game", Some(&[0xff, 0xd8, 0xff, 1])).unwrap();
        assert_eq!(kept(&d), (Some("A Game (Longshot)".into()), Some(vec![0xff, 0xd8, 0xff, 1])));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
