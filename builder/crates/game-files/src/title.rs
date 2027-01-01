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

/// The game's name and icon (a JPEG), from the newest title of the .nup, the icon from an older one of the same game when
/// that has none (an update's metadata often leaves it out); `None` when it has neither.
pub fn from_nup(nup: &Nup) -> Result<Option<(String, Option<Vec<u8>>)>> {
    let t = nup.pick_title(None)?;
    if let Some(map) = &nup.nx {
        let name = known_name(t.id).unwrap_or(&nup.nx_name).to_owned();
        let icon = crate::nup::nx::icon(nup, &map.header)?;
        return Ok((!name.is_empty() || icon.is_some()).then_some((name, icon)));
    }
    let read = |(offset, size): (u64, u64)| -> Result<Vec<u8>> {
        let mut blob = Vec::new();
        if size <= 16 << 20 && offset.saturating_add(size) <= nup.len {
            blob.resize(size as usize, 0u8);
            let n = read_at(nup.file(), &mut blob, offset).at(nup.path())?;
            blob.truncate(n);
        }
        Ok(blob)
    };
    let icon_in = |meta: &BTreeMap<u32, &[u8]>| {
        meta.get(&ICON).filter(|i| i.starts_with(&[0xff, 0xd8, 0xff]) && is_picture(i)).map(|i| i.to_vec())
    };
    let blob = read(t.meta)?;
    let meta = records(&blob);
    let name = known_name(t.id)
        .map(str::to_string)
        .or_else(|| meta.get(&NAME).map(|n| clean(&String::from_utf8_lossy(n))).filter(|n| !n.is_empty()))
        .or_else(|| name_of_file(nup.path()))
        .unwrap_or_default();
    let mut icon = icon_in(&meta);
    let mut others: Vec<_> = nup.titles.iter().filter(|o| o.id == t.id && o.index != t.index).collect();
    others.sort_by_key(|o| std::cmp::Reverse(o.version));
    for other in others {
        if icon.is_none() {
            // (one that can't be read has none: the name found stays)
            icon = read(other.meta).ok().and_then(|blob| icon_in(&records(&blob)));
        }
    }
    if name.is_empty() && icon.is_none() {
        return Ok(None);
    }
    Ok(Some((name, icon)))
}

/// The most bytes an icon written for a launcher has.
const ICON_MAX: usize = 4 << 20;
/// The most pixels it has on a side.
const ICON_SIDE: u32 = 4096;

/// The icon of an unpacked dump in the folder `dump`: its control data's (`control/`, or beside `romfs/` and `exefs/`),
/// `icon_<language>.dat`, the American English one first, then the first by name that is a picture.
fn from_folder(dump: &Path) -> Option<Vec<u8>> {
    let icons = |dir: &Path, whole: bool| {
        let mut all: Vec<_> = (whole || std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()))
            .then(|| std::fs::read_dir(dir))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some(e.ok()?.file_name().to_str()?.to_owned()))
            .filter(|n| n.starts_with("icon_") && n.ends_with(".dat"))
            .collect();
        all.sort_by_key(|n| (n != "icon_AmericanEnglish.dat", n.clone()));
        all.into_iter().map(|n| dir.join(n)).collect::<Vec<_>>()
    };
    let read = |p: &Path| {
        // (a link in a dump is nobody's picture)
        let small = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() <= ICON_MAX as u64);
        small.then(|| std::fs::read(p).ok()).flatten().filter(|i| is_picture(i))
    };
    icons(&dump.join("control"), false).iter().chain(&icons(dump, true)).find_map(|p| read(p))
}

/// Whether `bytes` is a whole JPEG or PNG of a size an icon has.
fn is_picture(bytes: &[u8]) -> bool {
    let side = |n: u32| (1..=ICON_SIDE).contains(&n);
    let size = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let be = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap_or_default()));
        let whole = bytes.get(12..16) == Some(b"IHDR") && bytes.ends_with(b"IEND\xaeB`\x82");
        whole.then(|| be(16).zip(be(20))).flatten()
    } else {
        jpeg_size(bytes)
    };
    bytes.len() <= ICON_MAX && size.is_some_and(|(w, h)| side(w) && side(h))
}

/// A JPEG's width and height, by its frame's header; none when it is not one from its first marker to its last (zeros
/// after that one are left be: a dump pads its files).
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let end = bytes.len() - bytes.iter().rev().take_while(|b| **b == 0).count();
    let bytes = bytes[..end].strip_suffix(&[0xff, 0xd9])?;
    let mut at = 2;
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    loop {
        let &[0xff, kind, high, low] = bytes.get(at..at + 4)? else { return None };
        let len = usize::from(u16::from_be_bytes([high, low]));
        match kind {
            // (the frame's header: C4, C8 and CC are tables and an extension)
            0xc0..=0xcf if !matches!(kind, 0xc4 | 0xc8 | 0xcc) => {
                let b = bytes.get(at + 5..at + 9)?;
                let side = |hi, lo| u32::from(u16::from_be_bytes([hi, lo]));
                return Some((side(b[2], b[3]), side(b[0], b[1])));
            }
            // (the picture's data, or no marker with a length, before any frame)
            0x00 | 0x01 | 0xd0..=0xda | 0xff => return None,
            _ if len < 2 => return None,
            _ => at += 2 + len,
        }
    }
}

/// The game's own icon out of the player's copy at `game` (a .nup, a .nx or an unpacked dump's folder) written to `to` as
/// the picture it is, whole or not at all: whether it was. Only an earlier picture is written over, never another file.
pub fn write_icon(game: &Path, to: &Path) -> Result<bool> {
    let icon = if game.is_dir() {
        from_folder(game)
    } else {
        from_nup(&Nup::open(game)?).ok().flatten().and_then(|(_, icon)| icon).filter(|i| is_picture(i))
    };
    let Some(icon) = icon else { return Ok(false) };
    if let Ok(m) = std::fs::symlink_metadata(to) {
        let ours = m.is_file() && m.len() <= ICON_MAX as u64 && std::fs::read(to).is_ok_and(|b| is_picture(&b));
        if !ours {
            return Err(build_base::Error::player(
                "usage",
                format!("--icon-out: {} is there and is no picture: it is left as it is", to.display()),
            ));
        }
    }
    build_base::fsx::write_atomic(to, &icon)?;
    Ok(true)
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
pub(crate) mod tests {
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

    /// A made-up JPEG of `w` by `h`: its markers alone.
    pub(crate) fn jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut b = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xc0, 0, 11, 8];
        b.extend(h.to_be_bytes());
        b.extend(w.to_be_bytes());
        b.extend([1, 1, 0x11, 0, 0xff, 0xda, 0, 2, 7, 7, 0xff, 0xd9]);
        b
    }

    #[test]
    fn a_picture_is_told_from_what_is_none() {
        assert_eq!(jpeg_size(&jpeg(256, 128)), Some((256, 128)));
        assert!(is_picture(&jpeg(256, 256)));
        assert!(is_picture(&[jpeg(256, 256), vec![0; 99]].concat()), "padded");
        assert!(!is_picture(&jpeg(0, 256)) && !is_picture(&jpeg(5000, 256)));
        let whole = jpeg(8, 8);
        for cut in 0..whole.len() {
            assert!(!is_picture(&whole[..cut]), "cut at {cut}");
        }
        let mut large = jpeg(8, 8);
        large.resize(ICON_MAX + 1, 0);
        assert!(!is_picture(&large) && !is_picture(b"") && !is_picture(b"<svg/>"));
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08".to_vec();
        assert!(!is_picture(&png), "cut short");
        png.extend(b"IEND\xaeB`\x82");
        assert!(is_picture(&png));
    }

    #[test]
    fn an_update_with_no_icon_has_the_game_s() {
        let d = crate::nup::tests::scratch("title-icon");
        let (p, to) = (d.join("game.nup"), d.join("icon.jpg"));
        // (each title's metadata after the package's end: its records, and where its row says they are)
        let write = |icons: [Option<Vec<u8>>; 2]| {
            let mut b = crate::nup::tests::sample().build();
            for (i, icon) in icons.into_iter().enumerate() {
                let mut meta = [8, 2].map(u32::to_le_bytes).concat();
                meta.extend(b"ab");
                if let Some(icon) = icon {
                    meta.extend([ICON, icon.len() as u32].map(u32::to_le_bytes).concat());
                    meta.extend(icon);
                }
                let row = 0xb0 + 0x40 * i + 0x20;
                let at = [b.len() as u64, meta.len() as u64].map(u64::to_le_bytes).concat();
                b[row..row + 16].copy_from_slice(&at);
                b.extend(meta);
            }
            std::fs::write(&p, b).unwrap();
        };
        write([Some(jpeg(3, 3)), None]);
        assert!(write_icon(&p, &to).unwrap());
        assert_eq!(std::fs::read(&to).unwrap(), jpeg(3, 3), "the base game's");
        write([Some(jpeg(3, 3)), Some(jpeg(4, 4))]);
        assert!(write_icon(&p, &to).unwrap());
        assert_eq!(std::fs::read(&to).unwrap(), jpeg(4, 4), "the update's own");
        write([Some(jpeg(3, 3)), Some(jpeg(4, 4)[..20].to_vec())]);
        assert!(write_icon(&p, &to).unwrap());
        assert_eq!(std::fs::read(&to).unwrap(), jpeg(3, 3), "the update's is no whole picture");
        write([None, None]);
        assert!(!write_icon(&p, &to).unwrap());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_folder_s_icon_is_written_over_a_picture_alone() {
        let d = std::env::temp_dir().join(format!("game-files-icon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (dump, to) = (d.join("dump"), d.join("tiles/a.jpg"));
        std::fs::create_dir_all(dump.join("control")).unwrap();
        let icon = |name: &str, bytes: &[u8]| std::fs::write(dump.join("control").join(name), bytes).unwrap();
        assert!(!write_icon(&dump, &to).unwrap() && !to.exists(), "none there");
        icon("icon_AmericanEnglish.dat", b"no picture");
        icon("icon_Dutch.dat", &jpeg(3, 3));
        icon("icon_French.dat", &jpeg(4, 4));
        assert!(write_icon(&dump, &to).unwrap());
        assert_eq!(std::fs::read(&to).unwrap(), jpeg(3, 3), "the first that is a picture");
        icon("icon_AmericanEnglish.dat", &jpeg(5, 5));
        assert!(write_icon(&dump, &to).unwrap());
        assert_eq!(std::fs::read(&to).unwrap(), jpeg(5, 5));
        assert_eq!(std::fs::read_dir(d.join("tiles")).unwrap().count(), 1, "nothing left beside it");
        #[cfg(unix)]
        {
            let link = dump.join("control/icon_AmericanEnglish.dat");
            std::fs::write(d.join("elsewhere"), jpeg(6, 6)).unwrap();
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(d.join("elsewhere"), &link).unwrap();
            assert!(write_icon(&dump, &to).unwrap());
            assert_eq!(std::fs::read(&to).unwrap(), jpeg(3, 3), "a link is not followed");
        }
        // (a path given wrongly: the player's own file)
        let game = d.join("game.nup");
        std::fs::write(&game, b"a game").unwrap();
        assert!(write_icon(&dump, &game).is_err() && write_icon(&dump, &dump).is_err());
        assert_eq!(std::fs::read(&game).unwrap(), b"a game");
        std::fs::remove_dir_all(&d).unwrap();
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
