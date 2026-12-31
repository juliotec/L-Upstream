//! What the player's game files must be before a build starts, each said in the player's words with what to do: the
//! code modules, the supported build, the romfs's files, no links in a dump, the game folder's paths, a writable game
//! folder; and `check`'s answer (is this the version the builder supports?) without unpacking anything.

use crate::nso;
use crate::nup::{Nup, Part};
use crate::romfs::{self, Index};
use crate::title::{self, Version};
use build_base::{Error, IoContext, Result};
use games::{Game, Need, Support};
use std::path::Path;

/// Every module of an exefs is one the builder can read: an NSO (main.npdm aside, and a `.part` an unpack left).
pub fn check_modules(exefs: &Path) -> Result<()> {
    for entry in std::fs::read_dir(exefs).at(exefs)? {
        let entry = entry.at(exefs)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "main.npdm" || name.ends_with(".part") {
            continue;
        }
        let mut head = [0u8; 16];
        let n =
            std::fs::File::open(entry.path()).and_then(|f| crate::nup::read_at(&f, &mut head, 0)).at(entry.path())?;
        if head[..n.min(4)] != *b"NSO0" {
            return Err(Error::player(
                "not_a_module",
                format!(
                    "The file {name} in this dump is not a game module (it starts {}). Try another dump of the game, or send \
                     this message to the Longshot developers.",
                    build_base::key::to_hex(&head[..n])
                ),
            ));
        }
    }
    Ok(())
}

/// The words for a game Longshot does not build: another version of a game it has a package for (`game`), with what to do
/// about it, or a dump that says neither. `version`: the dump's own.
fn other_build(id: &str, version: &Version, game: Option<&Game>) -> String {
    let short = |id: &str| id[..id.len().min(8)].to_owned();
    let Some(g) = game else {
        return format!(
            "This is build {}, which Longshot does not know, in a dump that does not say which game it is.",
            short(id)
        );
    };
    let numbers = |v: &str| v.split('.').map_while(|n| n.parse().ok()).collect::<Vec<u32>>();
    let Some(newest) = g.versions.iter().max_by_key(|v| numbers(v)) else {
        let ours: Vec<String> = g.builds.iter().map(|b| short(b)).collect();
        return format!("This is build {} of {}. Longshot supports build {}.", short(id), g.name, ours.join(", "));
    };
    let ours = g.versions.join(", ");
    let have = match &version.shown {
        Some(v) => format!("This is {} {v}. Longshot supports {ours}.", g.name),
        None => format!("This is a version of {} that Longshot does not support. It supports {ours}.", g.name),
    };
    let older = match (&version.shown, version.update, g.updates.iter().max()) {
        (Some(v), ..) => numbers(v) < numbers(newest),
        (None, Some(update), Some(&ours)) => update < ours,
        _ => false,
    };
    // (every game's first version is 1.0.0: the game with no update)
    let next = if older {
        format!("Update the game on your console to {newest}, then make a new dump with the update.")
    } else if numbers(newest) == [1, 0, 0] {
        "Use a dump of the game without its update.".into()
    } else {
        format!("Use a dump of the game with the {newest} update.")
    };
    format!("{have} {next}")
}

/// main's build id, or the player told the dump has no game executable.
pub fn main_build_id(exefs: &Path) -> Result<String> {
    let main = exefs.join("main");
    nso::build_id(&main)?
        .ok_or_else(|| Error::player("not_a_module", format!("{} is not a game executable.", main.display())))
}

/// What Longshot has for the game of `exefs`: by its main's build id, then its main.npdm's program id.
pub fn support(exefs: &Path) -> Result<Support> {
    Ok(games::support(&main_build_id(exefs)?, title_of(exefs)))
}

/// The program id `exefs`'s main.npdm holds, `None` when it can't be read.
fn title_of(exefs: &Path) -> Option<u64> {
    std::fs::read(exefs.join("main.npdm")).ok().and_then(|b| games::title_of_npdm(&b))
}

/// The package a game of this `support` is built with, or the player told it can't be built.
fn package_of(support: Support, id: &str, version: &Version) -> Result<&'static Game> {
    match support {
        Support::Made(g) => Ok(g),
        Support::Generic => Ok(games::generic()),
        Support::OtherBuild(g) => Err(Error::player("unsupported_build", other_build(id, version, Some(g)))),
        Support::Unknown => Err(Error::player("unsupported_build", other_build(id, version, None))),
    }
}

/// The package the game of `exefs` is built with ([`games`]), or the player told it can't be built, and what to use
/// instead of this `version` (the dump's, [`title::version_of_nup`]; the default for a folder, which says none).
pub fn check_supported_build(exefs: &Path, version: &Version) -> Result<&'static Game> {
    package_of(support(exefs)?, &main_build_id(exefs)?, version)
}

/// main is one of `builds` (each a build id's start): a test builds its synthetic game, of a build of its own, through
/// this, with the base alone. A player's build asks [`check_supported_build`].
pub fn check_build_in(exefs: &Path, builds: &[&str]) -> Result<&'static Game> {
    let id = main_build_id(exefs)?;
    if !builds.iter().any(|b| id.starts_with(b)) {
        return Err(Error::player("unsupported_build", other_build(&id, &Version::default(), None)));
    }
    Ok(games::generic())
}

/// Why a kept exefs (a game folder's copy) cannot be built from, or `None`: the questions of [`check_modules`] and
/// [`check_supported_build`], answered without stopping the build.
pub fn exefs_problem(exefs: &Path) -> Option<String> {
    if !exefs.join("main").is_file() {
        return Some("no main".into());
    }
    if let Err(e) = check_modules(exefs) {
        return Some(e.to_string());
    }
    match support(exefs) {
        Ok(Support::Made(_) | Support::Generic) => None,
        Ok(Support::OtherBuild(_) | Support::Unknown) => Some("another build of the game".into()),
        Err(e) => Some(e.to_string()),
    }
}

/// A game file as [`check`] reads it: main's build id, its program id, and what Longshot has for it. From a .nup, main's
/// header is read in place (nothing unpacked); else from an exefs folder.
fn read_support(nup: Option<&Path>, exefs: Option<&Path>) -> Result<(String, Option<u64>, Support)> {
    match (nup, exefs) {
        (Some(p), _) => {
            let nup = Nup::open(p)?;
            let t = nup.pick_title(None)?;
            let parts = nup.part(t, Part::Exefs);
            let main = parts
                .iter()
                .find(|(n, _)| n == "main")
                .ok_or_else(|| Error::player("not_a_module", "This package has no game executable (no exefs/main)."))?;
            let head = nup.head(main.1, 0x60)?;
            if head.len() < 0x60 || head[..4] != *b"NSO0" {
                return Err(Error::player("not_a_module", "The package's exefs/main is not a game executable."));
            }
            let id = build_base::key::to_hex(&head[0x40..0x60]);
            let npdm = parts.iter().find(|(n, _)| n == "main.npdm").and_then(|f| nup.head(f.1, NPDM_MOST).ok());
            let title = npdm.and_then(|b| games::title_of_npdm(&b));
            let support = games::support(&id, title);
            Ok((id, title, support))
        }
        (None, Some(e)) => {
            let (id, title) = (main_build_id(e)?, title_of(e));
            let support = games::support(&id, title);
            Ok((id, title, support))
        }
        (None, None) => Err(Error::player("no_game_files", "Choose your .nup, your .nx or the dump's exefs folder.")),
    }
}

/// The most of a main.npdm that is read (one is about 1 KB).
const NPDM_MOST: usize = 0x8000;

/// The package the game in a .nup or an exefs folder is built with; the base alone for one that can't be built (the
/// read stage refuses it, [`check_supported_build`]).
pub fn package(nup: Option<&Path>, exefs: Option<&Path>) -> Result<&'static Game> {
    Ok(match read_support(nup, exefs)?.2 {
        Support::Made(g) => g,
        _ => games::generic(),
    })
}

/// The program id (16 hex digits) of a copy of a game with no package, `None` of any other: what a player's yes to
/// building it names ([`check_allowed`]).
pub fn unsupported_title(nup: Option<&Path>, exefs: Option<&Path>) -> Result<Option<String>> {
    let (_, title, support) = read_support(nup, exefs)?;
    Ok(title.filter(|_| support == Support::Generic).map(|t| format!("{t:016x}")))
}

/// Refuses a player's copy of a game with no package, unless their yes (`allowed`, a program id) is to that game. Any
/// other copy passes: the read stage judges it ([`check_supported_build`]).
pub fn check_allowed(nup: Option<&Path>, exefs: Option<&Path>, allowed: Option<&str>) -> Result<()> {
    let (id, title, support) = read_support(nup, exefs)?;
    if support != Support::Generic || title.is_some_and(|t| allowed == Some(format!("{t:016x}").as_str())) {
        return Ok(());
    }
    Err(Error::player(
        "unsupported_build",
        format!(
            "Longshot does not support this game yet (build {}). To build it as it is, run longshot-builder build with \
             --allow-unsupported: the game may not start, or may play wrongly.",
            &id[..id.len().min(8)]
        ),
    ))
}

/// `check`'s answer: (whether Longshot supports it, main's build id short, the sentence).
pub fn check(nup: Option<&Path>, exefs: Option<&Path>) -> Result<(bool, String, String)> {
    let (id, _, support) = read_support(nup, exefs)?;
    let version = nup.and_then(|p| Nup::open(p).ok()).map(|n| title::version_of_nup(&n)).unwrap_or_default();
    let short = id[..8.min(id.len())].to_string();
    Ok(match support {
        Support::Made(g) => (
            true,
            short.clone(),
            match version.shown.as_ref().or(g.versions.first().filter(|_| g.versions.len() == 1)) {
                Some(v) => format!("This is {} {v}, which Longshot supports (build {short}).", g.name),
                None => format!("This is the version Longshot supports (build {short})."),
            },
        ),
        Support::Generic => (false, short.clone(), format!("Longshot does not support this game yet (build {short}).")),
        Support::OtherBuild(g) => (false, short, other_build(&id, &version, Some(g))),
        Support::Unknown => (false, short, other_build(&id, &version, None)),
    })
}

// ---- the romfs

/// Where the build reads the romfs: a folder (a developer's unpacked dump) or the index of the player's .nup.
pub enum Romfs<'a> {
    /// An unpacked romfs folder.
    Folder(&'a Path),
    /// The .nup's romfs, by its index.
    Index(&'a Index),
}

/// The first of what a romfs must hold for `game` (its package's `needs`) that it lacks (its first name), or `None`.
pub fn romfs_missing<'g>(romfs: &Romfs, game: &'g Game) -> Option<&'g str> {
    let there = |need: &Need| {
        need.names().iter().any(|name| match (romfs, need) {
            (Romfs::Folder(f), Need::File(_)) => f.join(name).is_file(),
            (Romfs::Folder(f), Need::Folder(_)) => f.join(name).is_dir(),
            (Romfs::Index(i), Need::File(_)) => i.find(name).is_some(),
            (Romfs::Index(i), Need::Folder(_)) => i.is_dir(name),
        })
    };
    game.needs.iter().find(|n| !there(n)).and_then(|n| n.names().first()).map(String::as_str)
}

/// A chosen romfs folder holds what the build and the game's start need, said before the game folder is made
/// (another tool's packed copy, a romfs.bin, would build for minutes into many GB, and the game stop at boot).
pub fn check_romfs_folder(romfs: &Path, game: &Game) -> Result<()> {
    if let Some(missing) = romfs_missing(&Romfs::Folder(romfs), game) {
        let packed = if romfs.join("romfs.bin").is_file() {
            " It holds a romfs.bin, a packed copy of the game's files: extract it first."
        } else {
            ""
        };
        return Err(Error::player(
            "romfs_incomplete",
            format!(
                "The romfs folder {} does not hold the game's files (no {missing}): choose the extracted RomFS.{packed}",
                romfs.display()
            ),
        ));
    }
    Ok(())
}

/// The same for the romfs of a .nup or a game folder's copy (`source` says which): a game built from it could not
/// start.
pub fn check_game_romfs(romfs: &Romfs, game: &Game, source: &str) -> Result<()> {
    if let Some(missing) = romfs_missing(romfs, game) {
        return Err(Error::player(
            "romfs_incomplete",
            format!(
                "{source} does not hold all of the game's files (no {missing}): a game built from it could not start. Dump \
                 the game again and choose the complete dump."
            ),
        ));
    }
    Ok(())
}

/// An extracted dump holds only files and folders: a link in it would bring the file it names (anywhere on this PC)
/// into the game folder. The folder itself may be one. Walked without recursion.
pub fn refuse_dump_links(folder: &Path) -> Result<()> {
    let mut pending = vec![folder.to_path_buf()];
    while let Some(d) = pending.pop() {
        let listing = std::fs::read_dir(&d).map_err(|e| {
            Error::player(
                "dump_unreadable",
                format!("Could not read the game files at {} ({}): {e}", folder.display(), d.display()),
            )
        })?;
        for entry in listing {
            let entry = entry.at(&d)?;
            let meta = std::fs::symlink_metadata(entry.path()).at(entry.path())?;
            if is_link(&meta) {
                return Err(Error::player(
                    "dump_has_links",
                    format!(
                        "The game files at {} contain a link ({}): copy them without links and choose that folder.",
                        folder.display(),
                        entry.path().display()
                    ),
                ));
            }
            if meta.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

/// A link: a symbolic link, or on Windows any reparse point (a junction too).
pub(crate) fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// The game folder takes new files (a folder under Program Files does only for administrators).
pub fn check_writable(game: &Path) -> Result<()> {
    let probe = game.join(".longshot_write_check");
    // (a file of its own: create_new follows no link left at that name, and refuses whatever is there)
    let _ = std::fs::remove_file(&probe);
    let tried = std::fs::create_dir_all(game)
        .and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&probe))
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"ok"))
        .and_then(|()| std::fs::remove_file(&probe));
    let Err(e) = tried else { return Ok(()) };
    let protected = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "SystemRoot"]
        .iter()
        .filter_map(std::env::var_os)
        .any(|d| std::path::absolute(game).is_ok_and(|g| g.starts_with(&d)));
    let where_ = if protected && e.kind() == std::io::ErrorKind::PermissionDenied {
        " Windows protects folders under Program Files and Windows, and only lets administrators write there."
    } else {
        ""
    };
    let example = if cfg!(windows) { r"C:\Games\Longshot" } else { "~/Games/Longshot" };
    Err(Error::player(
        "game_folder_not_writable",
        format!(
            "The game folder {} can't be written to ({e}).{where_} Choose a game folder of your own, for example {example}, \
             and build again.",
            game.display()
        ),
    ))
}

// ---- a damaged dump (the .nup's damaged files and their stand-ins: crate::romfs)

/// The damaged-files note in the game folder: what the index reads in place of each damaged file.
pub const DAMAGED_NOTE: &str = "longshot_damaged_files.txt";

/// The damaged-files note's text for a dump of `game`: what an incomplete dump is, then each file and what is read in
/// its place.
pub fn damaged_note(done: &[romfs::StandIn], game: &Game) -> String {
    let n = done.len();
    let too_many = n > romfs::MOST_STAND_INS;
    let mut lines = vec![format!(
        "Your game dump is incomplete: {n} game file{} in it {} damaged{}. {} Dump the game again for the original files:",
        if n == 1 { "" } else { "s" },
        if n == 1 { "is" } else { "are" },
        game.dump_size.as_ref().map(|size| format!(" ({size})")).unwrap_or_default(),
        if too_many {
            "That is too many to replace with similar files (an incomplete dump has a few)."
        } else {
            "Similar files are used where available, with different textures in those places."
        }
    )];
    for s in done {
        lines.push(match &s.with {
            Some(w) => format!("  {}: in its place {}", s.damaged, w.rsplit('/').next().unwrap_or(w)),
            None => format!("  {}: no replacement found; build cannot continue", s.damaged),
        });
    }
    lines.join("\n") + "\n"
}

/// The build stops when a damaged file has no stand-in.
pub fn unresolved(done: &[romfs::StandIn]) -> Result<()> {
    let n = done.iter().filter(|s| s.with.is_none()).count();
    if n == 0 {
        return Ok(());
    }
    Err(Error::player(
        "dump_damaged",
        format!(
            "The game dump still has {n} damaged file{} with no replacement. The build stopped before compiling. Dump the \
             game again and choose the complete dump. The affected files are listed in {DAMAGED_NOTE} in the game folder.",
            if n == 1 { "" } else { "s" }
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nup::tests::{sample, scratch};

    #[test]
    fn a_damaged_dump_s_note_has_the_game_s_sizes_when_its_package_says_them() {
        let done = [romfs::StandIn { damaged: "Bfres/a.zs".into(), with: Some("Bfres/b.zs".into()) }];
        let sized = damaged_note(&done, &games::games()[0]);
        assert!(
            sized.contains("it is damaged (a complete dump is about 23.8 GB, an incomplete one 23.3 GB). "),
            "{sized}"
        );
        assert!(sized.ends_with("  Bfres/a.zs: in its place b.zs\n"), "{sized}");
        assert!(damaged_note(&done, games::generic()).contains("it is damaged. Similar files"));
    }

    #[test]
    fn modules_and_builds() {
        let d = scratch("checks-modules");
        std::fs::write(d.join("main"), crate::nso::tests::synthetic(0xe0, false)).unwrap();
        std::fs::write(d.join("main.npdm"), b"META").unwrap();
        check_modules(&d).unwrap();
        // (the synthetic main's id is e0 and zeros: not the supported build)
        let e = check_supported_build(&d, &Version::default()).unwrap_err();
        assert_eq!(e.code(), "unsupported_build");
        assert!(e.to_string().starts_with("This is build e0000000, which Longshot does not know"), "{e}");
        assert_eq!(exefs_problem(&d).as_deref(), Some("another build of the game"));
        // (its npdm says which game it is: another build of a game with a package is refused, a game with none is the
        // base's to run)
        let ocarina = &games::games()[0];
        std::fs::write(d.join("main.npdm"), npdm(u64::from_str_radix(&ocarina.title, 16).unwrap())).unwrap();
        assert_eq!(
            check_supported_build(&d, &Version::default()).unwrap_err().to_string(),
            format!(
                "This is a version of {} that Longshot does not support. It supports 1.1.1. Use a dump of the game with the \
                 1.1.1 update.",
                ocarina.name
            )
        );
        assert!(!check(None, Some(&d)).unwrap().0);
        check_allowed(None, Some(&d), None).unwrap(); // (the read stage's to refuse, whatever the player's yes)
        assert_eq!(unsupported_title(None, Some(&d)).unwrap(), None);
        std::fs::write(d.join("main.npdm"), npdm(0x0100_0000_0000_1000)).unwrap();
        assert_eq!(check_supported_build(&d, &Version::default()).unwrap().id, "generic");
        assert_eq!(exefs_problem(&d), None);
        let (ok, _, text) = check(None, Some(&d)).unwrap();
        assert!(!ok && text.contains("does not support this game yet"), "{text}");
        for no in [None, Some("0100000000002000")] {
            let e = check_allowed(None, Some(&d), no).unwrap_err();
            assert!(e.code() == "unsupported_build" && e.to_string().contains("--allow-unsupported"), "{e}");
        }
        let yes = unsupported_title(None, Some(&d)).unwrap();
        assert_eq!(yes.as_deref(), Some("0100000000001000"));
        check_allowed(None, Some(&d), yes.as_deref()).unwrap();
        check_build_in(&d, &["e000"]).unwrap();
        assert_eq!(check_build_in(&d, &["e0f3", "e1"]).unwrap_err().code(), "unsupported_build");
        std::fs::write(d.join("sdk"), b"garbage!").unwrap();
        assert_eq!(check_modules(&d).unwrap_err().code(), "not_a_module");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn another_version_is_told_what_to_use_instead() {
        let with = |versions: &[&str]| Game {
            name: "A Game".into(),
            versions: versions.iter().map(|v| (*v).to_owned()).collect(),
            updates: vec![131_072],
            builds: vec!["11223344".into()],
            ..games::generic().clone()
        };
        let of = |shown: Option<&str>, update| Version { shown: shown.map(str::to_owned), update };
        let said =
            |have: Option<&str>, versions: &[&str]| other_build("aabbccddee", &of(have, None), Some(&with(versions)));
        assert_eq!(
            said(Some("1.9.0"), &["1.0.0"]),
            "This is A Game 1.9.0. Longshot supports 1.0.0. Use a dump of the game without its update."
        );
        assert_eq!(
            said(Some("1.0.0"), &["1.2.0"]),
            "This is A Game 1.0.0. Longshot supports 1.2.0. Update the game on your console to 1.2.0, then make a new dump \
             with the update."
        );
        assert!(said(Some("1.10.0"), &["1.2.0", "1.9.0"]).ends_with("Use a dump of the game with the 1.9.0 update."));
        assert!(said(None, &["1.2.0"]).starts_with("This is a version of A Game that Longshot does not support."));
        let by_number = |update| other_build("aabbccddee", &of(None, Some(update)), Some(&with(&["1.2.0"])));
        assert!(by_number(65_536).contains("Update the game on your console to 1.2.0"));
        assert!(by_number(196_608).ends_with("Use a dump of the game with the 1.2.0 update."));
        assert_eq!(said(Some("1.9.0"), &[]), "This is build aabbccdd of A Game. Longshot supports build 11223344.");
    }

    /// A main.npdm of the program `title`, its ACI0 alone.
    fn npdm(title: u64) -> Vec<u8> {
        let mut b = vec![0u8; 0x100];
        b[..4].copy_from_slice(b"META");
        b[0x70..0x74].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"ACI0");
        b[0x90..0x98].copy_from_slice(&title.to_le_bytes());
        b
    }

    #[test]
    fn check_reads_main_from_the_package() {
        let d = scratch("checks-check");
        let p = d.join("g.nup");
        std::fs::write(&p, sample().build()).unwrap();
        let (ok, build, text) = check(Some(&p), None).unwrap();
        assert!(!ok);
        assert_eq!(build, "e0000000");
        assert!(text.starts_with("This is build e0000000"), "{text}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_romfs_needs_its_system_files() {
        let (d, ocarina) = (scratch("checks-romfs"), &games::games()[0]);
        assert_eq!(romfs_missing(&Romfs::Folder(&d), games::generic()), None, "a game with no package: nothing asked");
        assert_eq!(romfs_missing(&Romfs::Folder(&d), ocarina), Some("Pack/ZsDic.pack.zs"));
        std::fs::write(d.join("romfs.bin"), b"").unwrap();
        assert!(check_romfs_folder(&d, ocarina).unwrap_err().to_string().contains("extract it first"));
        for f in ["Pack/ZsDic.pack.zs", "System/HeapSize/Default.Nin_Ounce_NVN2.HeapDef.byml.zs"] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), b"x").unwrap();
        }
        assert_eq!(romfs_missing(&Romfs::Folder(&d), ocarina), Some("System/Resource"));
        std::fs::create_dir_all(d.join("System/Resource")).unwrap();
        check_romfs_folder(&d, ocarina).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_refused() {
        let d = scratch("checks-links");
        std::fs::create_dir_all(d.join("dump/a")).unwrap();
        refuse_dump_links(&d.join("dump")).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", d.join("dump/a/x")).unwrap();
        assert_eq!(refuse_dump_links(&d.join("dump")).unwrap_err().code(), "dump_has_links");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
