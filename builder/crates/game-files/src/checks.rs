//! What the player's game files must be before a build starts, each said in the player's words with what to do: the
//! code modules, the supported build, the romfs's files, no links in a dump, the game folder's paths, a writable game
//! folder; and `check`'s answer (is this the version the builder supports?) without unpacking anything.

use crate::nso;
use crate::nup::{Nup, Part};
use crate::romfs::{self, Index};
use crate::title::{self, Version};
use build_base::{Error, IoContext, Result};
use games::{Check, Game, Need, Support};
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

/// A main's build id as it is said, and as a profile and a game folder name it: its first 8 digits.
pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// The words for another version (`version`, build `id`) of a game Longshot has a package for (`g`): which one to use,
/// and how to get it.
fn other_build(id: &str, version: &Version, g: &Game) -> String {
    let numbers = |v: &str| v.split('.').map_while(|n| n.parse().ok()).collect::<Vec<u32>>();
    let Some(newest) = g.versions.iter().max_by_key(|v| numbers(v)) else {
        let ours: Vec<&str> = g.builds.iter().map(|b| short(b)).collect();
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

/// The build `id` of a game as a profile and a game folder name it: none for its package's first, which has the folder
/// with no build in its name; every other one's short form, supported or not.
pub fn build_named(support: Support, id: &str) -> Option<&str> {
    let first = |g: &Game| g.builds.first().is_none_or(|b| id.starts_with(b.as_str()));
    let plain = matches!(support, Support::Made(g) if first(g));
    (!plain).then(|| short(id))
}

/// The program id a game of this `support` goes by, whose dump says `title`: its package's (a dump of a supported build
/// can say another), else the dump's.
pub fn program_of(support: Support, title: Option<u64>) -> Option<u64> {
    support.title(title)
}

/// The program id main.npdm of `exefs` says.
pub fn title_of(exefs: &Path) -> Option<u64> {
    std::fs::read(exefs.join("main.npdm")).ok().and_then(|b| games::title_of_npdm(&b))
}

/// The sentence for the player on a game of this `support`: main's build id `id`, the dump's `version`.
fn sentence(support: Support, id: &str, version: &Version) -> String {
    let short = short(id);
    match support {
        Support::Made(g) => match version.shown.as_ref().or(g.versions.first().filter(|_| g.versions.len() == 1)) {
            Some(v) => format!("This is {} {v}, which Longshot supports (build {short}).", g.name),
            None => format!("This is the version Longshot supports (build {short})."),
        },
        Support::OtherBuild(g) => other_build(id, version, g),
        Support::Generic => format!("Longshot does not support this game yet (build {short})."),
        Support::Unknown => format!(
            "This is build {short}, which Longshot does not know, in a dump that does not say which game it is."
        ),
    }
}

/// Whether a game of this `support` is built: a supported one, and with the player's yes (`allowed`) one Longshot does not
/// support, with the base alone. Never one that does not say which game it is.
pub fn check_support(support: Support, id: &str, version: &Version, allowed: bool) -> Result<()> {
    match support {
        Support::Made(_) => Ok(()),
        Support::OtherBuild(_) | Support::Generic if allowed => Ok(()),
        _ => Err(Error::player("unsupported_build", sentence(support, id, version))),
    }
}

/// main is one of `builds` (each a build id's start): a test builds its synthetic game, of a build of its own, through
/// this, with the base alone. A player's build asks [`check_support`].
pub fn check_build_in(exefs: &Path, builds: &[&str]) -> Result<&'static Game> {
    let id = main_build_id(exefs)?;
    if !builds.iter().any(|b| id.starts_with(b)) {
        return Err(Error::player("unsupported_build", sentence(Support::Unknown, &id, &Version::default())));
    }
    Ok(games::generic())
}

/// Why a kept exefs (a game folder's copy) cannot be built from, or `None`: the questions of [`check_modules`] and
/// [`check_support`], answered without stopping the build.
pub fn exefs_problem(exefs: &Path) -> Option<String> {
    if !exefs.join("main").is_file() {
        return Some("no main".into());
    }
    if let Err(e) = check_modules(exefs) {
        return Some(e.to_string());
    }
    match support(exefs) {
        Ok(Support::Unknown) => Some("another build of the game".into()),
        Ok(_) => None,
        Err(e) => Some(e.to_string()),
    }
}

/// A game file as [`check`] reads it: main's build id, the program id, and what Longshot has for it. From a .nup, main's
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
        (None, Some(e)) => Ok((main_build_id(e)?, title_of(e), support(e)?)),
        (None, None) => Err(Error::player("no_game_files", "Choose your .nup, your .nx or the dump's exefs folder.")),
    }
}

/// What a game file says of itself without a build, as [`Seen::of`] reads it.
#[derive(Clone, Debug)]
pub struct Seen {
    /// main's build id.
    pub build_id: String,
    /// Its program id ([`program_of`]).
    pub program: Option<u64>,
    /// What Longshot has for it.
    pub support: Support,
    /// Its own name, when it is a .nup.
    pub name: Option<String>,
    /// The version it says, when it is a .nup.
    pub version: Version,
}

impl Seen {
    /// Of a .nup, or an exefs folder: its headers alone, nothing unpacked.
    pub fn of(nup: Option<&Path>, exefs: Option<&Path>) -> Result<Self> {
        let (build_id, title, support) = read_support(nup, exefs)?;
        let nup = nup.and_then(|p| Nup::open(p).ok());
        let version = nup.as_ref().map(title::version_of_nup).unwrap_or_default();
        let name = nup.as_ref().and_then(|n| title::from_nup(n).ok().flatten()).map(|(name, _)| name);
        Ok(Self { build_id, program: program_of(support, title), support, name, version })
    }
}

/// The most of a main.npdm that is read (one is about 1 KB).
const NPDM_MOST: usize = 0x8000;

/// The package the game in a .nup or an exefs folder is built with, or the base alone.
pub fn package(nup: Option<&Path>, exefs: Option<&Path>) -> Result<&'static Game> {
    Ok(read_support(nup, exefs)?.2.package())
}

/// `check`'s answer for a .nup or an exefs folder.
pub fn check(nup: Option<&Path>, exefs: Option<&Path>) -> Result<Check> {
    let seen = Seen::of(nup, exefs)?;
    Ok(answer(&seen.build_id, seen.program, seen.support, seen.name, &seen.version))
}

/// [`check`]'s answer for the build `id` of the program `title`, whose dump says `name` and `version`.
fn answer(id: &str, title: Option<u64>, support: Support, name: Option<String>, version: &Version) -> Check {
    let game = support.game();
    // (a build Longshot supports has its package's version, when its dump does not say one)
    let made = |g: &Game| {
        let at = g.builds.iter().position(|b| id.starts_with(b.as_str()))?;
        g.versions.get(at).cloned()
    };
    let made = if let Support::Made(g) = support { made(g) } else { None };
    Check {
        ok: matches!(support, Support::Made(_)),
        build: short(id).to_owned(),
        game_build: build_named(support, id).map(str::to_owned),
        text: sentence(support, id, version),
        title: program_of(support, title).map(|t| format!("{t:016x}")),
        game: game.map(|g| g.id.as_str()),
        name: game.map(|g| g.name.clone()).or(name).filter(|n| !n.is_empty()),
        version: version.shown.clone().or(made),
        support: support.word(),
        wants: game.map(|g| g.versions.clone()).unwrap_or_default(),
        icon: None,
    }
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
        let may = |allowed| {
            check_support(support(&d).unwrap(), &main_build_id(&d).unwrap(), &Version::default(), allowed)
                .map_err(|e| (e.code(), e.to_string()))
        };
        for allowed in [false, true] {
            let (code, text) = may(allowed).unwrap_err();
            assert_eq!(code, "unsupported_build");
            assert!(text.starts_with("This is build e0000000, which Longshot does not know"), "{text}");
        }
        assert_eq!(exefs_problem(&d).as_deref(), Some("another build of the game"));
        // (its npdm says which game it is: built with the base alone, once the player says so)
        std::fs::write(d.join("main.npdm"), npdm(0x0100_0000_0000_1000)).unwrap();
        assert_eq!(may(false).unwrap_err().0, "unsupported_build");
        assert_eq!((may(true), exefs_problem(&d)), (Ok(()), None));
        assert_eq!(package(None, Some(&d)).unwrap().id, "generic");
        let c = check(None, Some(&d)).unwrap();
        assert_eq!((c.ok, c.support, c.title.as_deref()), (false, "unsupported", Some("0100000000001000")));
        assert!(c.text.contains("does not support this game yet"), "{}", c.text);
        check_build_in(&d, &["e000"]).unwrap();
        assert_eq!(check_build_in(&d, &["e0f3", "e1"]).unwrap_err().code(), "unsupported_build");
        std::fs::write(d.join("sdk"), b"garbage!").unwrap();
        assert_eq!(check_modules(&d).unwrap_err().code(), "not_a_module");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_a_package_s_first_build_has_no_name() {
        let builds = vec!["1111111100".into(), "2222222200".into()];
        let two = Game { title: "0100000000001000".into(), builds, ..games::generic().clone() };
        let two: &'static Game = Box::leak(Box::new(two));
        assert_eq!(build_named(Support::Made(two), "111111110033"), None);
        assert_eq!(build_named(Support::Made(two), "222222220033"), Some("22222222"));
        assert_eq!(build_named(Support::OtherBuild(two), "333333330033"), Some("33333333"));
        assert_eq!(build_named(Support::Generic, "333333330033"), Some("33333333"));
        assert_eq!(build_named(Support::Made(games::generic()), "00ff"), None, "a test's stand-in");
        let c = answer("222222220033", None, Support::Made(two), None, &Version::default());
        assert_eq!((c.ok, c.game_build.as_deref()), (true, Some("22222222")));
        // (a dump of a supported build whose npdm names another program is the package's game)
        assert_eq!(c.title.as_deref(), Some(two.title.as_str()));
        let c = answer("222222220033", Some(0x0100_0000_0000_9000), Support::Made(two), None, &Version::default());
        assert_eq!(c.title.as_deref(), Some("0100000000001000"));
        assert_eq!(program_of(Support::Generic, Some(0x0100_0000_0000_9000)), Some(0x0100_0000_0000_9000));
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
        let said = |have: Option<&str>, versions: &[&str]| other_build("aabbccddee", &of(have, None), &with(versions));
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
        let by_number = |update| other_build("aabbccddee", &of(None, Some(update)), &with(&["1.2.0"]));
        assert!(by_number(65_536).contains("Update the game on your console to 1.2.0"));
        assert!(by_number(196_608).ends_with("Use a dump of the game with the 1.2.0 update."));
        assert_eq!(said(Some("1.9.0"), &[]), "This is build aabbccdd of A Game. Longshot supports build 11223344.");
    }

    /// The answer's keys as a launcher reads them, for a made-up game in each `support`.
    #[test]
    fn the_answer_says_which_game_it_is_and_what_longshot_wants() {
        let game: &Game = Box::leak(Box::new(Game {
            id: "a_game".into(),
            name: "A Game".into(),
            title: "0100000000001000".into(),
            builds: vec!["11223344".into(), "55667788".into()],
            versions: vec!["1.0.0".into(), "1.2.0".into()],
            ..games::generic().clone()
        }));
        let title = Some(0x0100_0000_0000_1000);
        let of = |support, id, name: Option<&str>, shown: Option<&str>| {
            let version = Version { shown: shown.map(str::to_owned), update: None };
            answer(id, title, support, name.map(str::to_owned), &version)
        };
        let wants = ["1.0.0".to_owned(), "1.2.0".to_owned()];
        let c = of(Support::Made(game), "5566778899", Some("The dump's"), None);
        assert_eq!((c.ok, c.support, c.game), (true, "supported", Some("a_game")));
        assert_eq!((c.name.as_deref(), c.version.as_deref()), (Some("A Game"), Some("1.2.0")), "its package's");
        assert_eq!((c.title.as_deref(), c.wants.as_slice()), (Some("0100000000001000"), &wants[..]));
        let c = of(Support::OtherBuild(game), "aabbccddee", None, Some("1.1.0"));
        assert_eq!((c.ok, c.support, c.game), (false, "other_version", Some("a_game")));
        assert_eq!((c.version.as_deref(), c.wants.as_slice()), (Some("1.1.0"), &wants[..]));
        assert!(c.text.contains("Longshot supports 1.0.0, 1.2.0"), "{}", c.text);
        assert_eq!(of(Support::OtherBuild(game), "aabbccddee", None, None).version, None);
        let c = of(Support::Generic, "aabbccddee", Some("Its own"), Some("2.0.0"));
        assert_eq!((c.ok, c.support, c.game), (false, "unsupported", None));
        assert_eq!((c.name.as_deref(), c.version.as_deref()), (Some("Its own"), Some("2.0.0")));
        assert!(c.wants.is_empty());
        let c = answer("aabbccddee", None, Support::Unknown, None, &Version::default());
        assert_eq!((c.ok, c.support, c.title, c.name), (false, "unknown", None, None));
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
        let c = check(Some(&p), None).unwrap();
        assert_eq!((c.ok, c.build.as_str(), c.support), (false, "e0000000", "unknown"));
        assert!(c.text.starts_with("This is build e0000000"), "{}", c.text);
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
