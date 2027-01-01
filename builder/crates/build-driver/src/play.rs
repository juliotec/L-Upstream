//! Play: the version folder players start Longshot from, and a profile (docs/dev/reference/build.md, "Play").
//!
//! ```text
//! <version>/Longshot.exe | Longshot   the builder (a release's longshot-builder): the program players start
//! <version>/builds/<build>/                  a game folder it builds (its record, crate::folder::RECORD_FILE, inside):
//!                                            `default`, or the Mod API's stamp of a profile's code mods ([`mods_stamp`])
//! <version>/profile/                         the default profile (`--profile <dir>` names another, anywhere)
//! <profile>/profile.json                     the profile (docs/dev/reference/profiles.md): this builder reads and
//!                                            writes its `game` and `upscalers` alone ([`Profile`]), every other key
//!                                            kept; the game reads its `start_slot`
//! <profile>/settings/settings.toml           the game's settings ([`settings`]; an older settings.ini there is read
//!                                            into it once by the game, [`settings_old`])
//! <profile>/saves/                           the saves alone: save/, save-work/ ([`saves`])
//! <profile>/mods/                            its mods, manifest mods alone ([`mods`])
//! ```
//!
//! The game takes the last three from `LONGSHOT_PROFILE` (host/longshot_profile.h), and from nowhere else (a
//! developer's run plays a profile of its own). Its logs and caches stay in the game folder (`builds/<build>/logs/`, `cache/`), made again by
//! any build; the rest of its user folder (recordings, the mouse's sensitivity) stays in the per-user place, as a game
//! started by itself has it.
//!
//! Playing ([`play`]): the profile's profile.json read, then the fast check ([`check`], a stamp the last build for a
//! profile left in the game folder's record against now), an update only when that says so, then the game, given the
//! profile (`LONGSHOT_PROFILE`: the game takes its saves, settings and start slot from it, and the Mod API's its mods), started
//! again after an update whenever it asked for one over its channel and exited normally (a few times in a row at most).
//! The vendors' licences the player accepted are the profile's (`"licenses"`, each for the pin it was accepted for:
//! [`Profile::licenses`]): an update downloads a vendor's files only when the profile accepted them at this builder's pin.

use crate::folder::{Record, Stamp};
use crate::{BuildOptions, GameSource, Upscaler};
use build_base::lock::SaveLock;
use build_core::{Error, Result};
use game_files::code_mods::Scan;
use std::path::{Path, PathBuf};

/// The names longshot-builder plays by with any arguments (RecompLauncher's zip, longshot-packager's `release
/// recomplauncher`; recomplauncher.json's `start.program`), and has in a version folder.
pub const NAMES: [&str; 2] = ["Longshot.exe", "Longshot"];

/// The profile's file in a profile folder.
pub const PROFILE_FILE: &str = launcher_profile::FILE;
// (the code mods' stamp and the game folder it names: game_files::code_mods, the one rule the tools take too)
pub use game_files::code_mods::{BUILDS, DEFAULT_BUILD, PlayedGame};

/// The mod store the builder installs into and gives the game ([`MOD_STORE_VAR`]): `<cache>/mods` of the per-user
/// cache ([`crate::layout::cache_root`]).
#[must_use]
pub fn mod_store() -> PathBuf {
    // (every scan of a profile's code mods is given this store: the rule that finds a pack's reused packs goes with
    // it, set once, game_files being below modtool)
    game_files::code_mods::set_pack_uses(|dir, store| modtool::packs::pack_uses(dir, store).unwrap_or_default());
    crate::layout::cache_root(crate::env_os).join("mods")
}

/// The code mods' stamp of the profile at `profile` (`game_files::code_mods::mods_stamp`, its pins read from
/// [`mod_store`]): it names the game folder.
#[must_use]
pub fn mods_stamp(profile: &Path) -> Option<String> {
    game_files::code_mods::mods_stamp(profile, Some(&mod_store()))
}

/// The mods with code of the profile at `profile`, found once (its pins read from [`mod_store`]): the game folder's
/// name ([`mods_stamp`]) and the mods now ([`rebuild_reason`]) of one check.
fn mods_of(profile: &Path) -> Scan {
    scan(Some(profile))
}

/// The mods with code of the profile at `profile` (none: no mods), with the option each one's setting chooses now
/// (`[exefs.choice]`, `modtool::profile::exefs_option`).
pub(crate) fn scan(profile: Option<&Path>) -> Scan {
    let store = mod_store();
    Scan::read(profile, Some(&store))
        .choosing(&|m, c| profile.map(|p| modtool::profile::exefs_option(p, &store, m, c)).unwrap_or_default())
}
/// The default profile's folder in a version folder.
pub const PROFILE: &str = "profile";
/// The profile's saves folder, save/ and save-work/ alone (host/longshot_profile.h's `longshot_profile_saves`).
pub const SAVES: &str = launcher_profile::SAVES;
/// The profile's settings file (build_core::settings_folder's choice for a profile).
pub const SETTINGS: &str = launcher_profile::SETTINGS;
/// The profile's mods folder: manifest mods alone (docs/dev/reference/mods.md).
pub const MODS: &str = launcher_profile::MODS;
/// The variable the game is given its profile in (absolute).
pub const PROFILE_VAR: &str = launcher_profile::SWITCH;

/// The player profile owns the game and system settings, the active pack owns the list and saves.
/// A pack whose campaign reuses packs (`[campaign] uses`) has them named in `LONGSHOT_PACK_USES`, read-only; one
/// missing names none (the start was refused before: `modtool::packs::require_fit`).
pub fn game_profile(cmd: &mut std::process::Command, dir: &Path) {
    cmd.env_remove("LONGSHOT_MODPACK").env_remove(build_core::env_own::PACK_USES);
    if let Some(parent) = modtool::packs::parent(dir) {
        cmd.env(PROFILE_VAR, parent).env("LONGSHOT_MODPACK", dir);
        let uses = modtool::packs::pack_uses(dir, &mod_store()).unwrap_or_default();
        if !uses.is_empty() {
            match std::env::join_paths(&uses) {
                Ok(joined) => {
                    cmd.env(build_core::env_own::PACK_USES, joined);
                }
                // (a folder whose name holds the list's separator (`:` here): its reused packs can't be named to
                // the game, said)
                Err(e) => eprintln!("longshot: the campaign's reused packs are not given to the game: {e}"),
            }
        }
    } else {
        cmd.env(PROFILE_VAR, dir);
    }
}
/// The game's switch naming the mod store (`<cache>/mods`, docs/dev/reference/mod-store.md): the loader reads a
/// profile's mods from sources through their records there, the sandbox reads its `blobs/` and `versions/`.
pub const MOD_STORE_VAR: &str = code_mods::STORE_SWITCH;
/// The variable a dev run gives the game its extra mod folders in (`longshot-builder mod run`, [`crate::modhook`]): the
/// folders joined by the OS's path separator (`:`, `;` on Windows), each a mod's folder to link in beside the profile's
/// mods. The Mod API's game side reads it (host/longshot_profile.h's `LONGSHOT_DEV_MODS`).
pub const DEV_MODS_VAR: &str = "LONGSHOT_DEV_MODS";
/// The variable `play --safe-start` gives the game (`1`), for that play's starts: the Mod API's game side starts no mod
/// then and says why (a player's way back in when a mod stops the game starting).
pub const SAFE_START_VAR: &str = "LONGSHOT_SAFE_START";
/// The variable `play --set` sets: the mods' settings for that play alone (the game's `run_set.rs`).
pub const SET_VAR: &str = "LONGSHOT_SET";
/// The variable that has the game run its built-in benchmark, and who asked: `cli` (`play --benchmark`: the game logs
/// its result and quits; longshot-builder's benchmark.rs reads it) or `menu` (the menu's request file: the game shows
/// it, then restarts into the game).
pub const BENCHMARK_VAR: &str = "LONGSHOT_BENCHMARK";
/// The benchmark's passes over its areas, `1` to `10`.
pub const BENCHMARK_PASSES_VAR: &str = "LONGSHOT_BENCHMARK_PASSES";
/// The benchmark's preset: `720p`, `1080p`, `1440p`, `4k`, or empty for the player's own settings.
pub const BENCHMARK_PRESET_VAR: &str = "LONGSHOT_BENCHMARK_PRESET";
/// The switches of a play's first start alone ([`Host::start`]'s `again`): `--safe-start`, `--set` (but its Headset
/// entry: [`set_kept_on_restart`]) and the benchmark's (a restart never runs the benchmark again).
pub const ONE_OFF_VARS: [&str; 5] =
    [SAFE_START_VAR, SET_VAR, BENCHMARK_VAR, BENCHMARK_PASSES_VAR, BENCHMARK_PRESET_VAR];

/// What a restart the game asked for keeps of the run's `--set` (`text`, [`SET_VAR`]'s value): the VR Headset row's
/// entry alone, so a play started in the headset (`--set system/graphics:headset=1`) comes back in it, as the headset is
/// chosen once at the start; the rest were the first start's. The entry is kept only when the game takes it as a
/// toggle ([`run_toggle`]), and written as `0` or `1`: an entry the first start's game refused is not passed on, nor
/// can a value's escaped comma become an entry of its own. The kept entry holds over the settings file, as the first
/// start's did: a row the run sets is locked in the menu for the run (api `settings::options::SET_BY_RUN`), so the
/// player cannot have changed it in between. `None`: nothing kept.
#[must_use]
pub fn set_kept_on_restart(text: &str) -> Option<String> {
    let (entries, _) = api::settings::run_entries::parse(text);
    let on = run_toggle(entries.get(&("system/graphics".to_owned(), "headset".to_owned()))?)?;
    Some(format!("system/graphics:headset={}", u8::from(on)))
}

/// A toggle's value in a run's `--set` as the game reads it (longshot-game settings_file `one_value`, then `decode`):
/// trimmed, a whole number is on when not 0; bare `true` or `false`, in lowercase, is itself; anything else, its
/// surrounding quotes taken off, is on for `on`, `yes` or `1` and off for `off`, `no` or `0`, in any case. Any other
/// is no toggle (`None`): the game refuses it.
fn run_toggle(value: &str) -> Option<bool> {
    let value = value.trim();
    if let Ok(n) = value.parse::<i64>() {
        return Some(n != 0);
    }
    match value {
        "true" => return Some(true),
        "false" => return Some(false),
        _ => {}
    }
    match value.trim_matches('"').to_ascii_lowercase().as_str() {
        "on" | "yes" | "1" => Some(true),
        "off" | "no" | "0" => Some(false),
        _ => None,
    }
}
/// How many times in a row the game is built and started again after it asked for a build over its channel
/// (`restart` with `build`, [`crate::channel`]) and exited normally. A restart without a build is not counted, and
/// starts the count again.
pub const MAX_RESTARTS: u32 = 3;

/// profile.json, as far as this builder plays it: the copy and the upscalers. Read and written by the one reader and
/// writer, the `launcher-profile` crate (docs/dev/reference/profiles.md): every other key (the launcher's `name`,
/// `start_slot`, the Mod API's `mods`, ...) is kept as it was, in its place.
#[derive(Clone, Debug)]
pub struct Profile {
    /// The player's copy: a .nup file, or a dump folder (`romfs/` and `exefs/`). Relative: to the profile folder.
    pub game: Option<PathBuf>,
    /// The upscalers built in (`dlss`, `fsr4`, `xess`). One whose vendor's licence the profile has not accepted at
    /// this builder's pin ([`Profile::licenses`]) is left out of an update, said.
    pub upscalers: Vec<Upscaler>,
    /// `"language"`: the game's language (a code, `en-US`); none, the folder's or the system's.
    pub language: Option<String>,
    /// `"prepare_shaders"`: whether a build prepares the shaders (default true); off, the game's first start does.
    pub prepare_shaders: bool,
    /// The file as it was read (or made), every key in it: [`Profile::write`] puts the settings above into it when
    /// they changed.
    pub file: launcher_profile::Profile,
    /// `"title"`: the program id of the game the profile is for ([`games::is_title`]); none, the default game.
    pub title: Option<String>,
    /// `"game_build"`: the build of it the profile plays; none, its package's first. The player's yes to one Longshot does
    /// not support.
    pub game_build: Option<String>,
    /// `"streamline"`: whether the player chose NVIDIA Streamline (default false; written as `true`, the key taken out
    /// when off). Its runtime comes with the licenses' receipt as well: [`Profile::streamline_wanted`].
    pub streamline: bool,
    /// `"allow_unsupported"`: the player's yes to building a game Longshot has no package for, as that game's program id
    /// (a copy of another such game is asked about again). `game_build` is the version of it.
    pub allow_unsupported: Option<String>,
}

impl Default for Profile {
    fn default() -> Profile {
        Profile {
            game: None,
            upscalers: Vec::new(),
            language: None,
            prepare_shaders: true,
            file: launcher_profile::Profile::default(),
            title: None,
            game_build: None,
            streamline: false,
            allow_unsupported: None,
        }
    }
}

/// The same copy and upscalers, and the same file once they are put in it (what [`Profile::write`] would write).
impl PartialEq for Profile {
    fn eq(&self, o: &Profile) -> bool {
        self.game == o.game
            && self.upscalers == o.upscalers
            && self.language == o.language
            && self.prepare_shaders == o.prepare_shaders
            && self.streamline == o.streamline
            && self.title == o.title
            && self.allow_unsupported == o.allow_unsupported
            && match (self.synced(), o.synced()) {
                (Ok(a), Ok(b)) => a == b,
                _ => self.file == o.file,
            }
    }
}

/// The builder's upscaler of the profile's.
fn upscaler_of(u: launcher_profile::Upscaler) -> Upscaler {
    match u {
        launcher_profile::Upscaler::Dlss => Upscaler::Dlss,
        launcher_profile::Upscaler::Fsr4 => Upscaler::Fsr4,
        launcher_profile::Upscaler::Xess => Upscaler::Xess,
    }
}

/// The profile's upscaler of the builder's.
fn upscaler_to(u: Upscaler) -> launcher_profile::Upscaler {
    match u {
        Upscaler::Dlss => launcher_profile::Upscaler::Dlss,
        Upscaler::Fsr4 => launcher_profile::Upscaler::Fsr4,
        Upscaler::Xess => launcher_profile::Upscaler::Xess,
    }
}

impl Profile {
    /// A new profile (`{"v":1,"name":"Default"}`) of copy `game`.
    pub fn new(game: PathBuf) -> Profile {
        let mut file = launcher_profile::Profile::new();
        file.set_string("name", Some("Default"));
        let mut p = Profile { game: Some(game), file, ..Profile::default() };
        // (the copy in the file too, when it is text: a new profile reads back as made)
        if let Ok(f) = p.synced() {
            p.file = f;
        }
        p
    }

    /// Profile folder `dir`'s profile.json: `None` when it has none; the player told when it can't be read, is not
    /// one, or is of a newer format.
    pub fn read(dir: &Path) -> Result<Option<Profile>> {
        let path = dir.join(PROFILE_FILE);
        let bad = |why: String| {
            Error::player(
                "profile_unreadable",
                format!(
                    "{} is not a profile Longshot can read ({why}). Set the game up again from your launcher, or \
                     delete that file and start Longshot again to choose your game files.",
                    path.display()
                ),
            )
        };
        let file = match launcher_profile::Profile::read(&path) {
            Ok(f) => f,
            Err(launcher_profile::Error::Missing) => return Ok(None),
            Err(launcher_profile::Error::Io(e)) => return Err(Error::io(&path, std::io::Error::other(e))),
            // (a newer one may have keys of another meaning: never written over)
            Err(launcher_profile::Error::Newer(n)) => {
                return Err(bad(format!("format {n}, from a newer Longshot: update Longshot")));
            }
            Err(e) => return Err(bad(e.to_string())),
        };
        let game = match file.raw("game").map(|v| v.get()) {
            None | Some("null") => None,
            Some(_) => Some(PathBuf::from(file.game().ok_or_else(|| bad("its \"game\" is not text".into()))?)),
        };
        let upscalers = file
            .upscalers()
            .map_err(|name| bad(format!("its upscalers name {name:?}, which this Longshot does not know")))?
            .into_iter()
            .map(upscaler_of)
            .collect();
        let language = file.string("language").filter(|l| !l.is_empty());
        let prepare_shaders = match file.raw("prepare_shaders").map(|v| v.get()) {
            None | Some("true") => true,
            Some("false") => false,
            Some(other) => return Err(bad(format!("its \"prepare_shaders\" is {other}, not true or false"))),
        };
        let streamline = match file.raw("streamline").map(|v| v.get()) {
            None | Some("false") => false,
            Some("true") => true,
            Some(other) => return Err(bad(format!("its \"streamline\" is {other}, not true or false"))),
        };
        let allow_unsupported = file.string("allow_unsupported").filter(|t| !t.is_empty());
        let title = match file.raw("title").map(|v| v.get()) {
            None | Some("null") => None,
            Some(text) => Some(
                file.title()
                    .filter(|t| games::is_title(t))
                    .ok_or_else(|| bad(format!("its \"title\" is {text}, not a program id")))?,
            ),
        };
        let game_build = match file.raw("game_build").map(|v| v.get()) {
            None | Some("null") => None,
            Some(text) => Some(
                file.game_build()
                    .filter(|b| games::is_short_build(b))
                    .ok_or_else(|| bad(format!("its \"game_build\" is {text}, not the start of a build id")))?,
            ),
        };
        Ok(Some(Profile {
            game,
            upscalers,
            language,
            prepare_shaders,
            file,
            title,
            game_build,
            streamline,
            allow_unsupported,
        }))
    }

    /// The file with the copy and the upscalers put in, each only when it changed (a value that did not keeps its
    /// text). A copy whose path is not text can't be written.
    fn synced(&self) -> Result<launcher_profile::Profile> {
        let mut f = self.file.clone();
        match &self.game {
            Some(g) => {
                let text = g.to_str().ok_or_else(|| {
                    Error::player(
                        "profile_unreadable",
                        format!("{} can't be written in a profile: its name is not text", g.display()),
                    )
                })?;
                if f.game().as_deref() != Some(text) {
                    f.set_string("game", Some(text));
                }
            }
            None => f.remove("game"),
        }
        let had: Vec<Upscaler> = f.upscalers().unwrap_or_default().into_iter().map(upscaler_of).collect();
        if self.upscalers.is_empty() {
            f.remove("upscalers");
        } else if had != self.upscalers {
            f.set_upscalers(&self.upscalers.iter().copied().map(upscaler_to).collect::<Vec<_>>());
        }
        if f.title() != self.title {
            f.set_string("title", self.title.as_deref());
        }
        if f.string("game_build") != self.game_build {
            f.set_string("game_build", self.game_build.as_deref());
        }
        if f.string("language") != self.language {
            f.set_string("language", self.language.as_deref());
        }
        let had_prepare = f.raw("prepare_shaders").is_none_or(|v| v.get() != "false");
        if self.prepare_shaders {
            f.remove("prepare_shaders");
        } else if had_prepare {
            f.put("prepare_shaders", serde_json::value::RawValue::from_string("false".into()).expect("JSON"));
        }
        let had_streamline = f.raw("streamline").is_some_and(|v| v.get() == "true");
        if !self.streamline {
            f.remove("streamline");
        } else if !had_streamline {
            f.put("streamline", serde_json::value::RawValue::from_string("true".into()).expect("JSON"));
        }
        if f.string("allow_unsupported") != self.allow_unsupported {
            f.set_string("allow_unsupported", self.allow_unsupported.as_deref());
        }
        Ok(f)
    }

    /// Written as `dir`'s profile.json (whole or not at all), every key it was read with kept.
    pub fn write(&self, dir: &Path) -> Result<()> {
        let path = dir.join(PROFILE_FILE);
        self.synced()?.write(&path).map_err(|e| Error::io(&path, e))
    }

    /// The vendors whose licences the profile accepted for the files this builder downloads (`"licenses"`, each
    /// vendor's at its pin: [`crate::runtimes::Vendor::pin`]). One accepted for an earlier pin is asked again.
    pub fn licenses(&self) -> Vec<crate::runtimes::Vendor> {
        let file = self.file.licenses();
        crate::runtimes::Vendor::ALL.into_iter().filter(|v| file.get(v.name()).is_some_and(|p| p == v.pin())).collect()
    }

    /// `vendors`' licences accepted, each for this builder's pin (`--accept-licenses` for a profile), in the file
    /// once it is written ([`Profile::write`]).
    pub fn accept(&mut self, vendors: &[crate::runtimes::Vendor]) {
        let file = self.file.licenses();
        for v in vendors {
            if file.get(v.name()).is_none_or(|p| p != v.pin()) {
                self.file.set_license(v.name(), v.pin());
            }
        }
    }

    /// Streamline's licenses accepted at this builder's pin ([`Profile::streamline_accepted`]): the player accepted them
    /// in the builder's setup window.
    pub fn accept_streamline(&mut self) {
        if !self.streamline_accepted() {
            self.file.set_license("streamline", crate::runtimes::SL_PIN);
        }
    }

    /// Whether the profile accepted NVIDIA's licenses for Streamline's runtime at this builder's pin (`"licenses"`'s
    /// `streamline`: [`crate::runtimes::SL_PIN`], written by a launcher or by the builder's setup window). One accepted
    /// for an earlier pin is asked again.
    pub fn streamline_accepted(&self) -> bool {
        self.file.licenses().get("streamline").is_some_and(|p| p == crate::runtimes::SL_PIN)
    }

    /// Whether the build takes Streamline's runtime, as far as the profile says: chosen
    /// ([`Profile::streamline`]), its licenses accepted ([`Profile::streamline_accepted`]), with DLSS, on Windows (the
    /// one platform Streamline has a runtime for; crate::runtimes::takes_streamline says the rest: no developer's
    /// Streamline SDK).
    pub fn streamline_wanted(&self) -> bool {
        self.streamline_wanted_on(cfg!(windows))
    }

    /// [`Profile::streamline_wanted`] for a build for Windows (`windows`) or not.
    fn streamline_wanted_on(&self, windows: bool) -> bool {
        windows && self.streamline && self.upscalers.contains(&Upscaler::Dlss) && self.streamline_accepted()
    }

    /// The game it plays, as its game folder is named by it.
    pub fn played(&self) -> PlayedGame {
        PlayedGame { title: self.title.clone(), build: self.game_build.clone() }
    }

    /// The player's copy, for profile folder `dir`.
    pub fn game_in(&self, dir: &Path) -> Option<PathBuf> {
        self.game.as_ref().map(|g| modtool::packs::parent(dir).unwrap_or(dir).join(g))
    }

    /// The key of what of the profile decides the build (the copy as resolved, the upscalers, Streamline's runtime when
    /// wanted; never a key it does not know, nor the language: the settings' game_language=, which the game reads at its
    /// start, so a change needs no build), for profile folder `dir`. The copy's path is its canonical one: the same
    /// profile reached by another path (a relative `--profile`, a symbolic link, a launcher's id against its folder) is
    /// the same key, not a rebuild.
    pub fn key(&self, dir: &Path) -> String {
        self.key_on(dir, cfg!(windows))
    }

    /// [`Profile::key`] for a build for Windows (`windows`) or not.
    fn key_on(&self, dir: &Path, windows: bool) -> String {
        let game = self.game_in(dir).map(|g| stable_path(&g)).unwrap_or_default();
        let mut ups: Vec<&str> = self.upscalers.iter().map(|u| u.name()).collect();
        ups.sort();
        let mut k = build_base::key::Key::new();
        k.text("game", &game.to_string_lossy()).text("upscalers", &ups.join(","));
        // (only when wanted: the key of every other profile is the one an earlier builder wrote)
        if self.streamline_wanted_on(windows) {
            k.text("streamline", crate::runtimes::SL_PIN);
        }
        k.hex()
    }
}

/// `path` as the fast check keys it: canonical when it exists (symbolic links and `..` resolved). Gone, it is what it
/// was while it existed: the folders above it canonical, however many are gone with it, and a link followed to where
/// its target was, so a copy moved away keys as the same path, not another spelling.
fn stable_path(path: &Path) -> PathBuf {
    /// `links`: how many links may still be followed (a loop of them ends).
    fn follow(path: &Path, links: u32) -> PathBuf {
        if let Ok(p) = std::fs::canonicalize(path) {
            return p;
        }
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let (Some(dir), Some(name)) = (abs.parent(), abs.file_name()) else { return abs };
        let dir = follow(dir, links);
        let at = dir.join(name);
        match std::fs::read_link(&at) {
            Ok(to) if links > 0 => follow(&dir.join(to), links - 1),
            _ => at,
        }
    }
    follow(path, 40)
}

/// The game folder of the version folder at `version` for `game` (a profile's: [`Profile::played`], [`game_of`]) and the
/// code mods' stamp `mods` (`game_files::code_mods::game_folder`), in this installation's [`builds_dir`].
pub fn game_folder(version: &Path, game: &PlayedGame, mods: Option<&str>) -> PathBuf {
    game_files::code_mods::game_folder(&builds_dir(version), game, mods)
}

/// Every game folder of the version folder at `version`: the default game's in [`builds_dir`], the others' each in their
/// title's folder there. A code mods' stamp looks like a title: a title's folder has game folders in it.
pub fn game_folders(version: &Path) -> Vec<PathBuf> {
    let folders = |dir: &Path| -> Vec<PathBuf> {
        let entries = std::fs::read_dir(dir).into_iter().flatten().filter_map(std::result::Result::ok);
        entries.map(|e| e.path()).filter(|p| p.is_dir()).collect()
    };
    let name = |p: &Path| p.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
    // (`<stamp>` or `default`, each with `-<build>` or not)
    let a_build = |p: &PathBuf| {
        let name = name(p);
        let mods = name.rsplit_once('-').filter(|(_, b)| games::is_short_build(b)).map_or(name.as_str(), |(m, _)| m);
        mods == DEFAULT_BUILD || games::is_title(mods)
    };
    // (a stopped build may leave others beside them)
    let builds_in = |p: &Path| -> Vec<PathBuf> { folders(p).into_iter().filter(|p| a_build(p)).collect() };
    let of_a_title = |p: &Path| games::is_title(&name(p)) && !builds_in(p).is_empty();
    folders(&builds_dir(version))
        .into_iter()
        .flat_map(|p| if of_a_title(&p) { builds_in(&p) } else { vec![p] })
        .collect()
}

/// Whether the game built in `folder` is the one `game` says, in its version: the one the profile's saves are of.
fn holds_the_game(folder: &Path, game: &PlayedGame) -> bool {
    let version = |r: &Record| match &game.build {
        Some(b) => r.build.as_deref().is_some_and(|id| id.starts_with(b)),
        // (a record of an earlier builder says none of them: only the supported version was built then)
        None => r.game_build.is_none() && r.support.as_deref().is_none_or(|s| s == "supported"),
    };
    let is = |r: &Record| r.title.as_deref().unwrap_or(games::default_title()) == game.program() && version(r);
    Record::read(folder).is_ok_and(|r| is(&r)) && game_program(folder).is_file()
}

/// The game profile `profile` (or a mod pack's) plays.
pub fn game_of(profile: &Path) -> PlayedGame {
    modtool::packs::game(profile)
}

/// How the player has the profile at `profile` play its copy `game` as it is now, in words that end in the command.
/// `unsupported`: Longshot does not support that version.
pub fn choose_again(profile: &Path, game: &Path, unsupported: bool) -> String {
    let profile = modtool::packs::parent(profile).unwrap_or(profile);
    let (warning, flag) = match unsupported {
        true => (
            "It may not start, or may play wrongly. To play it as it is, make a copy of your saves first. Then choose",
            " --allow-unsupported",
        ),
        false => ("Then choose", ""),
    };
    format!(
        "{warning} the file again in your launcher, or run: longshot-builder build --profile \"{}\" --game \"{}\"{flag}",
        profile.display(),
        game.display()
    )
}

/// Whether the profile at `profile` has a save, its own or a mod pack's in it. What can't be read counts as one.
fn has_saves(profile: &Path) -> bool {
    let saved = |dir: &Path| nonempty_dir(&saves(dir).join("save")).unwrap_or(true);
    let packs = profile.join("modpacks");
    saved(profile)
        || nonempty_dir(&packs).unwrap_or(true)
            && std::fs::read_dir(&packs)
                .map_or(true, |all| all.into_iter().any(|e| e.map_or(true, |e| saved(&e.path()))))
}

/// Profile `p`, at `profile`, about to be given a game file of the program `have` (called `name` in it): its title from now
/// on. Refused when it is for another game: its title says so, or the player's yes to one Longshot does not support
/// (`allow_unsupported`), or, with neither, it names a game file or has saves, which are the default game's.
pub fn take_title(p: &mut Profile, profile: &Path, have: &str, name: Option<&str>) -> Result<()> {
    let used = || p.game.is_some() || has_saves(profile);
    let wants = p.title.as_deref().or(p.allow_unsupported.as_deref()).or_else(|| used().then(games::default_title));
    match wants {
        Some(wants) if wants != have => Err(other_game(wants, have, name)),
        _ => {
            p.title = Some(have.to_owned());
            Ok(())
        }
    }
}

/// The player told that a game file is of another game than the profile's: the profile's program id, the file's, and
/// the file's name when it says one.
pub fn other_game(wants: &str, have: &str, name: Option<&str>) -> Error {
    let known = |title: &str| games::games().iter().find(|g| g.title == title).map(|g| g.name.clone());
    let wants = known(wants).unwrap_or_else(|| format!("another game (program {wants})"));
    let have = known(have).or_else(|| name.map(str::to_owned)).unwrap_or_else(|| format!("program {have}"));
    Error::player(
        "other_game",
        format!("This profile is for {wants}, and this game file is {have}. Make a profile of its own for {have}."),
    )
}

/// Environment setting for the builds directory of a standalone copy.
pub const BUILDS_DIR_VAR: &str = "LONGSHOT_BUILDS_DIR";

/// The builds directory of this installation. Only standalone copies take an override.
pub fn builds_dir(version: &Path) -> PathBuf {
    builds_dir_for(version, cfg!(windows), crate::env_os)
}

fn builds_dir_for(version: &Path, windows: bool, get: impl Fn(&str) -> Option<std::ffi::OsString>) -> PathBuf {
    if let Some(path) = get(BUILDS_DIR_VAR).filter(|value| !value.is_empty())
        && launcher_library(version, windows, &get).is_none()
    {
        return version.join(path);
    }
    version.join(BUILDS)
}

/// The default profile of the version folder at `version`.
pub fn default_profile(version: &Path) -> PathBuf {
    default_profile_with(version, crate::env_os)
}

fn default_profile_with(version: &Path, get: impl Fn(&str) -> Option<std::ffi::OsString>) -> PathBuf {
    default_profile_for(version, cfg!(windows), get)
}

/// The launcher uses these folder IDs in its startup and current profile settings.
pub fn is_profile_id(id: &str) -> bool {
    id == "default"
        || id.strip_prefix("p-").is_some_and(|suffix| {
            suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

fn default_profile_for(version: &Path, windows: bool, get: impl Fn(&str) -> Option<std::ffi::OsString>) -> PathBuf {
    if let Some(LauncherLibrary { profiles, prefs, .. }) = launcher_library(version, windows, &get) {
        for id in [prefs["startupProfile"].as_str(), prefs["currentProfile"].as_str(), Some("default")]
            .into_iter()
            .flatten()
            .filter(|id| is_profile_id(id))
        {
            let candidate = profiles.join(id);
            if matches!(Profile::read(&candidate), Ok(Some(_))) {
                return candidate;
            }
        }
    } else if let Some(path) = get("LONGSHOT_PROFILE_DIR").filter(|value| !value.is_empty()) {
        return version.join(path);
    }
    version.join(PROFILE)
}

/// The builder cache a launcher uses for this version, if it belongs to a recognized library.
pub fn launcher_cache(version: &Path, get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    launcher_library(version, cfg!(windows), &get).map(|library| library.cache)
}

struct LauncherLibrary {
    profiles: PathBuf,
    prefs: serde_json::Value,
    cache: PathBuf,
}

impl LauncherLibrary {
    fn new(profiles: PathBuf, prefs: serde_json::Value, default_cache: PathBuf) -> Self {
        let cache = prefs["work"]
            .as_str()
            .filter(|path| !path.is_empty())
            .map_or(default_cache, |work| Path::new(work).join("longshot-builder"));
        Self { profiles, prefs, cache }
    }
}

/// The upscalers selected for an installed version. The launcher's `version.json` owns
/// these choices, including an explicit selection of no modules. Earlier records without
/// module flags take the choices from the default build.
pub fn installed_upscalers(version: &Path) -> Option<Vec<Upscaler>> {
    let bytes = std::fs::read(version.join("version.json")).ok()?;
    let record: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if record["format"] != 1
        || record["id"].as_str().is_none_or(str::is_empty)
        || record["version"].as_str().is_none_or(str::is_empty)
    {
        return None;
    }
    let flags = [("dlss", Upscaler::Dlss), ("fsr", Upscaler::Fsr4), ("xess", Upscaler::Xess)];
    let mut modules = if flags.iter().any(|(key, _)| record[key].is_boolean()) {
        flags.into_iter().filter_map(|(key, module)| (record[key] == true).then_some(module)).collect()
    } else {
        Record::read(&version.join(BUILDS).join(DEFAULT_BUILD)).map(|build| build.upscalers).unwrap_or_default()
    };
    if !cfg!(windows) {
        modules.retain(|module| *module != Upscaler::Xess);
    }
    Some(modules)
}

fn launcher_library(
    version: &Path,
    windows: bool,
    get: &impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<LauncherLibrary> {
    fn settings(control: &Path) -> serde_json::Value {
        std::fs::read(control.join("launcher-settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    if let Some((data, cache)) = crate::layout::portable_launcher_folders(version) {
        return Some(LauncherLibrary::new(data.join("profiles"), settings(data), cache));
    }
    let absolute = |key| get(key).map(PathBuf::from).filter(|path| path.is_absolute());
    let (control, default_data, default_cache) = if let Some(control) = absolute("LONGSHOT_LAUNCHER_HOME") {
        let cache = control.join("work/longshot-builder");
        (control.clone(), control, cache)
    } else if windows {
        let base = absolute("LOCALAPPDATA").or_else(|| absolute("USERPROFILE").map(|p| p.join("AppData/Local")))?;
        (base.join("LongshotLauncher"), base.join("Longshot/data"), base.join("Longshot/cache/longshot-builder"))
    } else if cfg!(target_os = "linux") {
        let base = absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|p| p.join(".local/share")))?;
        let data = base.join("longshot");
        let control = data.join("launcher");
        let cache = absolute("XDG_CACHE_HOME")
            .or_else(|| absolute("HOME").map(|p| p.join(".cache")))
            .map_or_else(|| control.join("work/longshot-builder"), |p| p.join("longshot/longshot-builder"));
        (control, data, cache)
    } else {
        return None;
    };
    let prefs = settings(&control);
    let data = prefs["dataFolder"].as_str().map(Path::new).filter(|path| path.is_absolute()).unwrap_or(&default_data);
    let root = version.parent()?;
    let library = if data == control {
        prefs["buildsFolder"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|path| control.join(path))
            .unwrap_or_else(|| data.join("versions"))
    } else {
        data.join("versions")
    };
    let same = |candidate: &Path| {
        root == candidate || root.canonicalize().ok().zip(candidate.canonicalize().ok()).is_some_and(|(a, b)| a == b)
    };
    let data = if same(&library) {
        data
    } else if same(&control.join("versions")) {
        &control
    } else {
        return None;
    };
    Some(LauncherLibrary::new(data.join("profiles"), prefs, default_cache))
}

/// The saves folder of profile `profile`: its `saves/`.
pub fn saves(profile: &Path) -> PathBuf {
    profile.join(SAVES)
}

/// The settings file of profile `profile`: its `settings/settings.toml`.
pub fn settings(profile: &Path) -> PathBuf {
    profile.join(launcher_profile::SETTINGS_DIR).join(SETTINGS)
}

/// An older Longshot's settings file in profile `profile`: its `settings/settings.ini`, which the game reads once into
/// [`settings`] when that is not there.
pub fn settings_old(profile: &Path) -> PathBuf {
    profile.join(launcher_profile::SETTINGS_DIR).join(launcher_profile::SETTINGS_OLD)
}

/// The mods folder of profile `profile`: its `mods/`.
pub fn mods(profile: &Path) -> PathBuf {
    profile.join(MODS)
}

/// Whether folder `dir` has a save: a `save/` folder with something in it.
fn nonempty_dir(dir: &Path) -> std::io::Result<bool> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => Ok(entries.next().transpose()?.is_some()),
        // (nor a path under a file: a version folder's `Longshot` is the program on Linux now, so the old
        // `Longshot/user` folder of [`earlier_saves`] is under it, and every play said "Could not import earlier saves")
        Err(error) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// A user folder's settings file ([`carry_saves`]: the profile's [`settings_old`], which the game reads, when it has
/// none).
const OPTIONS_FILE: &str = "longshot_options.ini";

/// A saves folder's per-save mod data (`storage.save`, the item grant queue), carried with its `save/`.
const MODSTORE: &str = "modstore";

/// Copies a player's earlier saves into profile `profile`'s empty `saves/`, once, keeping them where they were: from
/// the first of `from` that has a save (a game folder's `user/` an earlier play made, the per-user place a game moved
/// them to). Its `save/` into `saves/save/`, and its settings (`longshot_options.ini`) as the profile's
/// `settings/settings.ini` when the profile has no settings (the game reads it into `settings.toml`); never `save-work/` (a write cut halfway, which the game in the old place finishes), nor
/// anything else. Where they came from, when they did.
pub fn carry_saves(profile: &Path, from: &[PathBuf]) -> std::io::Result<Option<PathBuf>> {
    let to = saves(profile);
    // (saves are what `save/` holds: the empty `saves/save` and `saves/save-work` a start that saved nothing made are
    // no saves, and the import goes into them)
    if nonempty_dir(&to.join("save"))? {
        return Ok(None);
    }
    let mut source = None;
    for path in from {
        if nonempty_dir(&path.join("save"))? {
            source = Some(path);
            break;
        }
    }
    let Some(old) = source else { return Ok(None) };
    // (a former RecompLauncher profile, `{config}/Longshot/saves`: its save lock held while the snapshot is taken, as an
    // older release's game holds it; busy, the import waits for the next start)
    let former = (old.file_name().is_some_and(|n| n == "saves")).then(|| old.parent()).flatten();
    let _hold = match former.filter(|f| f.join(build_base::lock::SAVE_FILE).exists()) {
        Some(f) => match SaveLock::take_within(f, build_base::lock::SAVE_WAIT) {
            Ok(Some(l)) => Some(l),
            // (a distinct outcome, not "nothing to import": the game must not start and save into the profile, which
            // would end the import for good)
            Ok(None) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    format!("the former profile in {} is in use", f.display()),
                ));
            }
            Err(e) => return Err(std::io::Error::other(e.to_string())),
        },
        None => None,
    };
    std::fs::create_dir_all(profile)?;
    let part = build_base::fsx::temporary(&profile.join(".saves-copying"));
    std::fs::create_dir(&part)?;
    fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_dir() {
                copy_tree(&e.path(), &to.join(e.file_name()))?;
            } else if kind.is_file() {
                std::fs::copy(e.path(), to.join(e.file_name()))?;
            } else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Save entry is not a regular file or directory: {}", e.path().display()),
                ));
            }
        }
        Ok(())
    }
    let done = copy_tree(&old.join("save"), &part.join("save")).and_then(|_| {
        // (the per-save mod data beside the slots: `storage.save` and the item grant queue)
        if old.join(MODSTORE).is_dir() && !nonempty_dir(&to.join(MODSTORE))? {
            copy_tree(&old.join(MODSTORE), &part.join(MODSTORE))?;
        }
        Ok(())
    });
    let done = done.and_then(|_| {
        // (the settings first, whole: the saves' folder renamed in is what says the copy was done)
        // (a former profile's own settings.toml first: what the player set in the game, and the launcher rows last read)
        if let Some(f) = former {
            let (from, to) = (settings(f), settings(profile));
            if from.is_file() && !to.exists() && !settings_old(profile).exists() {
                let bytes = std::fs::read(&from)?;
                if let Some(dir) = to.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                build_base::fsx::write_atomic(&to, &bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
            }
        }
        let (from, to) = (old.join(OPTIONS_FILE), settings_old(profile));
        if from.is_file() && !to.exists() && !settings(profile).exists() {
            let bytes = std::fs::read(&from)?;
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir)?; // (the profile's settings/ folder)
            }
            build_base::fsx::write_atomic(&to, &bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        }
        Ok(())
    });
    let done = done.and_then(|_| {
        // (what is at the saves' place and is no folder, a file or a link, stays and the import fails: Linux's rename
        // refuses a folder over it, Windows' would replace it, and its remove_dir takes a link to a folder away)
        if std::fs::symlink_metadata(&to).is_ok_and(|m| !m.is_dir()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotADirectory,
                format!("{} is there and is not a folder", to.display()),
            ));
        }
        // (each imported folder renamed in over what is there: nothing, or the empty folder a start made)
        std::fs::create_dir_all(&to)?;
        // (`save` last: it is what says the import was done, so a stop between renames is retried at the next start)
        let mut names = Vec::new();
        for e in std::fs::read_dir(&part)? {
            names.push(e?.file_name());
        }
        names.sort_by_key(|n| n == "save");
        for name in names {
            let _ = std::fs::remove_dir(to.join(&name));
            std::fs::rename(part.join(&name), to.join(&name))?;
        }
        std::fs::remove_dir(&part)
    });
    if let Err(error) = done {
        let _ = std::fs::remove_dir_all(&part);
        return Err(error);
    }
    Ok(Some(old.clone()))
}

/// RecompLauncher's earlier profile folder, `{config}/Longshot` (`%APPDATA%\Longshot`, `$XDG_CONFIG_HOME` or `~/.config`
/// on Linux), `get` the environment: its `saves/` is [`earlier_saves`]' RecompLauncher place, its `profile.json` names
/// the copy a start with no setup has to find.
pub fn former_profile(get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if cfg!(windows) {
        get("APPDATA").map(PathBuf::from).filter(|p| p.is_absolute()).map(|a| a.join("Longshot"))
    } else {
        let config = get("XDG_CONFIG_HOME").filter(|x| x.starts_with('/')).map(PathBuf::from);
        let home = || get("HOME").filter(|h| h.starts_with('/')).map(|h| Path::new(&h).join(".config"));
        config.or_else(home).map(|d| d.join("Longshot"))
    }
}

/// Where a player's saves were before this profile, for [`carry_saves`]: the user folders of the game folders an earlier
/// builder made in the version folder at `version` (`Longshot/`, `game/`, `builds/default/`), then RecompLauncher's
/// earlier profile (`{config}/Longshot/saves`: `%APPDATA%\Longshot\saves`, `$XDG_CONFIG_HOME` or `~/.config` on Linux), then the per-user place
/// the game moved them to (`%APPDATA%\Longshot` on Windows, `$XDG_DATA_HOME/longshot` or `~/.local/share/longshot` on
/// Linux), `get` the environment.
pub fn earlier_saves(version: &Path, get: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    v.extend(["Longshot", "game", "builds/default"].iter().map(|f| version.join(f).join("user")));
    // (after the install's own, RecompLauncher's earlier profile, `{config}/Longshot`: its `saves/` holds `save/`)
    if cfg!(windows) {
        v.extend(
            get("APPDATA").map(PathBuf::from).filter(|p| p.is_absolute()).map(|a| a.join("Longshot").join("saves")),
        );
    } else {
        let config = get("XDG_CONFIG_HOME").filter(|x| x.starts_with('/')).map(PathBuf::from);
        let home = || get("HOME").filter(|h| h.starts_with('/')).map(|h| Path::new(&h).join(".config"));
        v.extend(config.or_else(home).map(|d| d.join("Longshot").join("saves")));
    }
    if cfg!(windows) {
        v.extend(get("APPDATA").map(|a| Path::new(&a).join("Longshot")));
    } else {
        let data = get("XDG_DATA_HOME").filter(|x| x.starts_with('/')).map(PathBuf::from);
        let home = || get("HOME").filter(|h| h.starts_with('/')).map(|h| Path::new(&h).join(".local/share"));
        v.extend(data.or_else(home).map(|d| d.join("longshot")));
    }
    v
}

// ---- the fast check

/// The stamp of the player's copy at `game`: its size and its write time, of the .nup, or of a dump's `exefs/main` and
/// its `romfs/` folder. Empty when it can't be read (then never the stamp of a build). Never the device or the inode:
/// both change with no change to the file (a btrfs subvolume's or a removable drive's device number at each mount, an
/// exFAT or network drive's made-up inodes), and the game was built again at every start after a reboot.
pub fn game_stamp(game: &Path) -> String {
    let of = |m: &std::fs::Metadata| -> Option<String> {
        let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        Some(format!("{} {t}", m.len()))
    };
    if !game.is_dir() {
        return std::fs::metadata(game).ok().and_then(|m| of(&m)).unwrap_or_default();
    }
    let dump = || -> Option<String> {
        let mut key = build_base::key::Key::new();
        key.text("exefs/main", &of(&std::fs::metadata(game.join("exefs/main")).ok()?)?);
        // (the sizes and times of the listing, not a `metadata` of each file: the same text, with no file opened)
        for (path, meta) in build_base::fsx::files_under_with_metadata(&game.join("romfs")).ok()? {
            key.part("path", path.as_os_str().as_encoded_bytes()).text("metadata", &of(&meta)?);
        }
        Some(key.hex())
    };
    dump().unwrap_or_default()
}

/// The stamp a build of profile `p` (at `profile`) by builder `builder` (its version
/// and source: [`check`]'s) records.
pub fn stamp(profile: &Path, p: &Profile, builder: &str) -> Stamp {
    stamp_of(profile, p, builder, &mods_of(profile))
}

/// [`stamp`], with the profile's mods `mods` found already ([`mods_of`]).
fn stamp_of(profile: &Path, p: &Profile, builder: &str, mods: &Scan) -> Stamp {
    Stamp {
        builder: builder.to_string(),
        profile: p.key(profile),
        game: p.game_in(profile).map(|g| game_stamp(&g)).unwrap_or_default(),
        mods: mods.mods_stamp(),
    }
}

/// Why a game folder needs an update before the game starts ([`check`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebuildReason {
    /// Never built (no record), or its game's program is missing.
    NotBuilt,
    /// Built without a stamp (by `build` or `update` for no profile, or an earlier builder).
    NoStamp,
    /// By another builder (a new release).
    Builder,
    /// The profile's copy, upscalers or Streamline choice changed (another profile's, sharing the folder, among them).
    Profile,
    /// The player's copy changed (size, time, file).
    Game,
    /// The mods that need a build changed: another folder's ([`mods_stamp`]), or in this one what the last build took
    /// (its record's mods, `mods_stamp::compare`d with `game_files::code_mods::current_stamp`).
    Mods,
    /// The shaders are to be prepared again (a new driver, another GPU: crate::shaders::would_prepare).
    Shaders,
    /// The game asked for it (`restart` with `build` over its channel, [`crate::channel`]) and exited normally.
    GameRequested,
    /// `verify --repair` found files the work folder has no copy of: built again to put them back.
    Repair,
    /// NVIDIA Streamline's runtime, wanted, was left out of the last build (offline, a download that failed: the
    /// record's `streamline` is `skipped`): tried again, when crate::runtimes::sl_retry_due says it is time.
    Streamline,
    /// An upscaler the last build left out (its files could not be downloaded: the record's `left_out`) has its files on
    /// this PC now ([`crate::runtimes::files_cached`]).
    Upscaler,
    /// `LONGSHOT_PREBUILT_RUNTIME` is not as it was at the last build ([`crate::prebuilt_runtime::switch`]).
    Runtime,
}

impl RebuildReason {
    /// Its words, for the log.
    pub fn why(self) -> &'static str {
        match self {
            RebuildReason::NotBuilt => "not built yet",
            RebuildReason::NoStamp => "built for no profile",
            RebuildReason::Builder => "another builder",
            RebuildReason::Profile => "the profile's game files, upscalers or Streamline choice changed",
            RebuildReason::Game => "the game files changed",
            RebuildReason::Mods => "the mods that need a build changed",
            RebuildReason::Shaders => "the shaders are to be prepared again",
            RebuildReason::GameRequested => "the game asked for a build",
            RebuildReason::Repair => "damaged files to put back",
            RebuildReason::Streamline => "NVIDIA Streamline's files were left out of the last build",
            RebuildReason::Upscaler => "an upscaler left out of the last build has its files now",
            RebuildReason::Runtime => "LONGSHOT_PREBUILT_RUNTIME changed",
        }
    }
}

/// The variable a game started with `--wait-for-debugger` is given: it waits at its first line until a debugger is
/// attached (host/hos_main.c's `wait_for_debugger`).
pub const WAIT_FOR_DEBUGGER_VAR: &str = "LONGSHOT_WAIT_FOR_DEBUGGER";

/// The game's program in game folder `folder` (build_core::game_layout::program_name).
pub fn game_program(folder: &Path) -> PathBuf {
    folder.join(build_core::game_layout::program_name_here())
}

/// The fast check: whether the game folder profile `p` (at `profile`) plays in the version folder at `version` is up
/// to date for builder `builder` (its release and source, or a developer's build's own stamp), else why not. A few
/// file reads and stats: the record's stamp against now ([`stamp`]), then the shaders' key (`get`: the environment,
/// crate::env).
pub fn check(
    version: &Path,
    profile: &Path,
    p: &Profile,
    builder: &str,
    get: impl Fn(&str) -> Option<String>,
) -> Option<RebuildReason> {
    let mods = mods_of(profile);
    let now = stamp_of(profile, p, builder, &mods);
    let folder = game_folder(version, &p.played(), now.mods.as_deref());
    rebuild_reason(&now, &folder, profile, &mods, p.prepare_shaders, retries_streamline(p, &get), get)
}

/// Whether a play of profile `p` tries Streamline's runtime again when the last build left it out: it wants it, and
/// the cache's mark of that build says it is time (crate::runtimes::sl_retry_due: minutes after a download that failed
/// or a first tar that failed, never at a play for files that are not the pinned ones). `get`: the environment, for
/// the cache's place.
fn retries_streamline(p: &Profile, get: &impl Fn(&str) -> Option<String>) -> bool {
    p.streamline_wanted()
        && crate::runtimes::sl_retry_due(&crate::layout::cache_root(get), std::time::SystemTime::now())
}

/// Whether game folder `folder`, built from the copy `game`, plays with that copy gone: an unpacked dump's, whose romfs
/// a build linked or copied into the game folder. Never a .nup's, nor one whose game reads the dump where it is
/// ([`build_core::game_layout::ROMFS_NOTE`]): the game needs those.
fn plays_without(folder: &Path, game: &GameSource) -> bool {
    let in_place = build_core::game_layout::data(folder).join(build_core::game_layout::ROMFS_NOTE).exists();
    matches!(game, GameSource::Folder { .. })
        && !in_place
        && nonempty_dir(&folder.join("romfs")).unwrap_or(false)
        && crate::folder::romfs_made_here(folder)
}

/// Why the game folder `folder` is not current for stamp `now`, or `None`. `mods`: the profile's mods, found once for
/// `now` ([`mods_of`]). `prepare`: whether the profile has its builds prepare the shaders: when it does not, the
/// shaders' state is never a reason (it was: a profile built with preparation off was built again at every start, its
/// shaders never prepared). `streamline`: [`retries_streamline`].
fn rebuild_reason(
    now: &Stamp,
    folder: &Path,
    profile: &Path,
    mods: &Scan,
    prepare: bool,
    streamline: bool,
    get: impl Fn(&str) -> Option<String>,
) -> Option<RebuildReason> {
    let program = game_program(folder);
    let Ok(rec) = Record::read(folder) else { return Some(RebuildReason::NotBuilt) };
    if !program.is_file() {
        return Some(RebuildReason::NotBuilt);
    }
    let Some(was) = rec.stamp else { return Some(RebuildReason::NoStamp) };
    if was.builder != now.builder {
        return Some(RebuildReason::Builder);
    }
    if was.profile != now.profile {
        return Some(RebuildReason::Profile);
    }
    // (a copy the game plays without is no reason to build. Nor, with it gone, is a runtime left out of the last build:
    // the build that adds it reads the copy, and would fail at every start. Gone: the copy the profile names now has no
    // stamp, whatever path the record has for it)
    let copy_gone = now.game.is_empty() && plays_without(folder, &rec.game);
    if !copy_gone && (now.game.is_empty() || was.game != now.game) {
        return Some(RebuildReason::Game);
    }
    if !copy_gone && rec.runtime_switch != crate::prebuilt_runtime::switch(&get) {
        return Some(RebuildReason::Runtime);
    }
    if now.mods.is_some() && was.mods != now.mods {
        return Some(RebuildReason::Mods);
    }
    // (in the folder the mods name, what the build took against what the game would take now: a patch mod turned on
    // or off names the same folder, and only patches the build fixed in need it again, as the game's start finds)
    if let Some(built) = &rec.mods
        && !::mods_stamp::compare(built, &mods.current_stamp(folder)).is_empty()
    {
        return Some(RebuildReason::Mods);
    }
    let windows = program.extension().is_some_and(|e| e == "exe");
    // (left out of the last build: tried again at a play until it is had (`streamline`: when it is time), the update
    // quick, the game started after it either way; a developer's own Streamline SDK takes none, read as the build reads
    // it)
    let own_sl_sdk = get("LONGSHOT_SL_SDK").is_some_and(|s| !s.trim().is_empty());
    if streamline && !copy_gone && !own_sl_sdk && rec.streamline.as_deref() == Some(crate::runtimes::SL_SKIPPED) {
        return Some(RebuildReason::Streamline);
    }
    // (an upscaler the last build left out for its files: built in once they are on this PC, put there by `runtimes
    // import` or downloaded by another build; no download is tried at a play, which goes on without it)
    // (only once every upscaler the profile asks for has its files here, so the rebuild needs no download and can't
    // leave out one that works: a play never waits on the network for it)
    let cache = crate::layout::cache_root(|k| get(k));
    if !copy_gone
        && !rec.left_out.is_empty()
        && rec.left_out.iter().chain(&rec.upscalers).all(|u| crate::runtimes::files_valid(*u, windows, &cache))
    {
        return Some(RebuildReason::Upscaler);
    }
    let level = crate::folder::folder_compile_shaders(folder).unwrap_or(crate::CompileShaders::Most);
    let shaders_dir = program.parent().unwrap_or(folder);
    if prepare && crate::shaders::would_prepare(shaders_dir, Some(profile), windows, level, get) {
        return Some(RebuildReason::Shaders);
    }
    None
}

/// The options of the build of profile `p` (at `profile`) in the version folder at `version` by builder `builder`:
/// the profile's copy, upscalers, language and shader preparation (and Streamline's runtime when wanted); its game
/// folder ([`game_folder`]); the profile, whose manifest mods the build takes (BuildOptions::profile); the licences the
/// profile accepted ([`Profile::licenses`]); the stamp it records. A folder built before is rebuilt
/// (BuildOptions::update: its language kept when the profile names none, an upscaler whose licence is no longer
/// accepted left out).
pub fn options(version: &Path, profile: &Path, p: &Profile, builder: &str) -> Result<BuildOptions> {
    let stamp = stamp(profile, p, builder);
    let folder = game_folder(version, &p.played(), stamp.mods.as_deref());
    options_for(profile, p, stamp, folder, false)
}

/// Whether profile `p`'s game folder in the version folder at `version` was built with an upscaler left out (its
/// record's `left_out`), Streamline's runtime deferred by a play's recovery, or a part of the Direct3D 12 back end's that
/// could not be had, or that a GPU here can use now (crate::runtimes::d3d12_pending): a launcher's Rebuild (`build --profile`) builds again then, to try its download whatever the
/// cache holds, where a play waits for the files ([`RebuildReason::Upscaler`]).
pub fn left_out_pending(version: &Path, profile: &Path, p: &Profile, builder: &str) -> bool {
    let mods = mods_of(profile);
    let now = stamp_of(profile, p, builder, &mods);
    let folder = game_folder(version, &p.played(), now.mods.as_deref());
    Record::read(&folder).is_ok_and(|r| {
        !r.left_out.is_empty()
            || r.streamline.as_deref() == Some(crate::runtimes::SL_DEFERRED)
            || crate::runtimes::d3d12_pending(r.d3d12.as_deref(), || {
                crate::d3d12_gpu::offered(&folder, Some(profile), &crate::env)
            })
    })
}

/// [`ensure_built`]'s routine, shared by `longshot-builder build` and `play`: profile `p` (at `profile`, absolute) in
/// the version folder at `version` for builder `builder`, checked (the fast check, `checked` told its answer and how
/// long it took; `force`: a reason given instead of checking, the game's `restart` with `build`), then built by `build`
/// with the options and the reason when it is not current: a build or a rebuild, or for [`RebuildReason::Shaders`]
/// alone the shaders' preparation (BuildOptions::shaders_only), or nothing. The reason it built for, `None` when it
/// was current; the error's text when the build stopped.
#[allow(clippy::too_many_arguments)]
pub fn ensure_built(
    version: &Path,
    profile: &Path,
    p: &Profile,
    builder: &str,
    force: Option<RebuildReason>,
    get: &dyn Fn(&str) -> Option<String>,
    checked: &mut dyn FnMut(Option<RebuildReason>, std::time::Duration),
    build: &mut dyn FnMut(&BuildOptions, RebuildReason) -> std::result::Result<(), Stopped>,
) -> std::result::Result<Option<RebuildReason>, Stopped> {
    // (the mods copied into the profile since the last time written into its list, off: before this build writes the
    // profile's first settings, by which a used profile is told from a new one; not at a safe start, which writes no
    // list, nor in the game's test mode, whose list is its own)
    let set = |k: &str| get(k).is_some_and(|v| !v.is_empty() && v != "0");
    if !set(SAFE_START_VAR) && !set("HOS_MOD_TESTS") {
        let cache = crate::layout::cache_root(get);
        if let Err(e) = modtool::record_mods(profile, &cache) {
            eprintln!("longshot: the copied mods are not written into the profile's list: {e}");
        }
    }
    let t = std::time::Instant::now();
    let mods = mods_of(profile);
    let current = stamp_of(profile, p, builder, &mods);
    let folder = game_folder(version, &p.played(), current.mods.as_deref());
    let stale = force.or_else(|| {
        rebuild_reason(&current, &folder, profile, &mods, p.prepare_shaders, retries_streamline(p, &get), get)
    });
    checked(stale, t.elapsed());
    if let Some(why) = stale {
        let shaders_only = why == RebuildReason::Shaders;
        let mut o = options_for(profile, p, current, folder, shaders_only)?;
        o.shaders_only = shaders_only;
        // (a play's recovery of an upscaler left out: from the cache alone, as the check found it there; a Rebuild's,
        // forced, may download)
        o.cache_only = why == RebuildReason::Upscaler && force.is_none();
        build(&o, why)?;
    }
    Ok(stale)
}

/// [`options`], the stamp and the game folder found already. `shaders_only`: the shaders' preparation reads nothing of
/// the copy, so one that is gone is named as the folder's record has it.
fn options_for(profile: &Path, p: &Profile, stamp: Stamp, folder: PathBuf, shaders_only: bool) -> Result<BuildOptions> {
    let Some(game) = p.game_in(profile) else {
        return Err(Error::player(
            "profile_unreadable",
            format!(
                "{} names no game files: choose your copy of the game (--game <your .nup, .nx or dump folder>).",
                profile.join(PROFILE_FILE).display()
            ),
        ));
    };
    let game = match GameSource::from_path(&game) {
        Err(_) if shaders_only => Record::read(&folder)?.game,
        found => found?,
    };
    let mut o = BuildOptions::new(game, crate::layout::game_folder(&folder));
    o.update = Record::read(&folder).is_ok();
    o.language = p.language.clone();
    o.prepare_shaders = p.prepare_shaders;
    o.upscalers = p.upscalers.clone();
    o.licenses = p.licenses();
    o.streamline = p.streamline_wanted();
    o.d3d12 = crate::runtimes::makes_d3d12(crate::env);
    o.profile = Some(std::path::absolute(profile).unwrap_or_else(|_| profile.to_path_buf()));
    o.stamp = Some(stamp);
    o.played = Some(p.played());
    if !shaders_only {
        check_copy(&o)?;
    }
    Ok(o)
}

/// Refuses the copy of `o` before its build when it is not the game, or the version of it, that the profile plays
/// ([`crate::build::may_build`], which the build asks again of what it read). One that can't be read, or that does not say
/// which game it is, is the build's to refuse.
fn check_copy(o: &BuildOptions) -> Result<()> {
    let (nup, exefs) = o.game.files();
    let Ok(seen) = game_files::checks::Seen::of(nup, exefs) else { return Ok(()) };
    if matches!(seen.support, games::Support::Unknown) {
        return Ok(());
    }
    let read = crate::stages::GameRead {
        game: seen.support.package(),
        build_id: seen.build_id,
        title: seen.name,
        version: seen.version,
        program: seen.program,
        support: seen.support,
    };
    crate::build::may_build(o, &read)
}

/// A build or an update that stopped, as it was said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    /// The error's text.
    pub text: String,
    /// The profile's game file is not the game, or the version of it, that the profile plays: the build that is there
    /// is not to be played in its place.
    pub refused: bool,
}

impl Stopped {
    /// The error `code`, said as `text`.
    pub fn new(code: &str, text: String) -> Stopped {
        Stopped { text, refused: matches!(code, "other_game" | "other_version" | "unsupported_build") }
    }
}

impl From<Error> for Stopped {
    fn from(e: Error) -> Stopped {
        Stopped::new(e.code(), e.to_string())
    }
}

// ---- play

/// The profile folder at `dir` made ready for a switch to it (a pack's `modstore/`, a profile's folders; the player's
/// own profile with their earlier saves brought in first, as a play of it does: [`carry_saves`] of the version folder
/// `version`'s [`earlier_saves`], `get` the environment) and checked ([`Host::check_switch`]): why not.
fn switch_to(
    dir: &Path,
    version: &Path,
    get: &dyn Fn(&str) -> Option<String>,
    host: &mut dyn Host,
) -> std::result::Result<(), String> {
    if modtool::packs::parent(dir).is_some() {
        std::fs::create_dir_all(dir.join("modstore")).map_err(|e| e.to_string())?;
    } else {
        match carry_saves(dir, &earlier_saves(version, get)) {
            Ok(Some(from)) => {
                host.log(&format!("your saves in {} copied into the profile (kept there too)", from.display()));
            }
            Ok(None) => {}
            Err(e) => return Err(format!("your earlier saves could not be brought in: {e}")),
        }
    }
    prepare_profile(dir)?;
    host.check_switch(dir)
}

/// What [`play`] asks of the program around it: the update and the game's start (longshot-builder's play.rs, a
/// test's).
pub trait Host {
    /// A notice from the profile check, on the same stream as the host's other logs.
    fn log(&mut self, text: &str) {
        eprintln!("longshot: {text}");
    }

    /// The update with options `o`, for reason `why`: the error when it stopped.
    fn update(&mut self, o: &BuildOptions, why: RebuildReason) -> std::result::Result<(), Stopped>;
    /// An update that stopped, the game folder's game still there: whether to start it anyway (said to the player).
    fn play_anyway(&mut self, text: &str) -> bool;
    /// The game's program started with `args`, its environment with [`PROFILE_VAR`] (`profile`, absolute) and its
    /// channel to this builder ([`crate::channel`]), waited for: how it ended. `again`: a start after the game asked
    /// for a restart, without this play's one-off switches ([`ONE_OFF_VARS`]: a Safe start's restart has the mods
    /// again).
    fn start(&mut self, program: &Path, args: &[String], profile: &Path, again: bool) -> std::io::Result<Started>;
    /// Said to the player: the game asked for a build more than [`MAX_RESTARTS`] times in a row, and is not started
    /// again.
    fn too_many_restarts(&mut self);
    /// A switch to the pack (or the player's own profile) at `dir` the game asked for (`restart`'s `pack`), checked as
    /// the launcher checks a pack it starts (longshot-builder's `check_pack`: its source mods whole, its fit): why not.
    /// The play then starts the profile it played again.
    fn check_switch(&mut self, dir: &Path) -> std::result::Result<(), String> {
        let _ = dir;
        Ok(())
    }
    /// How long a start waits for the profile's saves (the launcher's save lock) before [`Played::SavesBusy`]:
    /// [`build_base::lock::SAVE_WAIT`] (a test's host waits less).
    fn save_wait(&self) -> std::time::Duration {
        build_base::lock::SAVE_WAIT
    }
}

/// The profile's folders the game writes in, made when missing and tried for writing: the profile itself (its
/// `settings.toml`), `mods/`, `saves/save` and `saves/save-work`. The sentence for the player when one can't be used
/// (`profile_unwritable`: which folder, and why).
pub fn prepare_profile(profile: &Path) -> std::result::Result<(), String> {
    let folders = [
        profile.to_path_buf(),
        profile.join(launcher_profile::SETTINGS_DIR),
        profile.join("mods"),
        saves(profile).join("save"),
        saves(profile).join("save-work"),
    ];
    for d in folders {
        let tried = std::fs::create_dir_all(&d).and_then(|()| {
            let probe = d.join(".longshot-write-test");
            std::fs::write(&probe, b"")?;
            std::fs::remove_file(&probe)
        });
        if let Err(e) = tried {
            return Err(format!(
                "Longshot can't write in {} ({e}): the profile keeps its saves, settings and mods there. Fix the folder's \
                 permissions or choose another profile folder.",
                d.display()
            ));
        }
    }
    Ok(())
}

/// How a game ended ([`Host::start`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    /// Its exit status.
    pub status: i32,
    /// What it asked of its next start over its channel (`restart`).
    pub restart: crate::channel::Restart,
    /// The profile folder it asked its next start to play (`restart`'s `pack`: a pack's, or the player's own), `None`
    /// the same.
    pub pack: Option<PathBuf>,
}

/// How a [`play`] ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Played {
    /// The game ran and exited with this status.
    Exited(i32),
    /// The update stopped and there was no game to start (or the host chose not to): its text.
    UpdateFailed(String),
    /// The game could not be started: why.
    StartFailed(String),
    /// A folder of the profile the game writes in can't be used (`profile_unwritable`): its text.
    ProfileUnusable(String),
    /// The profile's saves still held by another program after [`build_base::lock::SAVE_WAIT`] (`saves_busy`: the
    /// launcher changing a save): its text. The game is not started.
    SavesBusy(String),
}

/// The sentence for the player when the saves of profile `profile` stay held ([`Played::SavesBusy`]).
fn saves_busy(profile: &Path) -> String {
    format!(
        "Longshot did not start the game: the launcher is changing a save of the profile in {}. Wait for it to finish, \
         then play again.",
        profile.display()
    )
}

/// What a play that ended before its game ran says (a switch's way back logs it).
fn played_text(p: &Played) -> String {
    match p {
        Played::SavesBusy(t) | Played::ProfileUnusable(t) | Played::StartFailed(t) | Played::UpdateFailed(t) => {
            t.clone()
        }
        other => format!("{other:?}"),
    }
}

/// Plays profile `p` (at `profile`) in the version folder at `version` for builder `builder` with the game's arguments
/// `args`: the fast check, the update only when it says so, the game (given the profile in [`PROFILE_VAR`] alone: the
/// game keeps its saves in `<profile>/saves` and its settings in `<profile>/settings/settings.toml`; the player's earlier saves
/// copied in first, [`carry_saves`]);
/// each game's run with the profile's saves held ([`SaveLock`], the launcher's save lock, waited for at most
/// [`Host::save_wait`], [`build_base::lock::SAVE_WAIT`]: [`Played::SavesBusy`] when it stays held);
/// after the game asked to be started again (`restart`) and exited normally (0), the game again with the same
/// arguments, through the fast check as any start, and built first when it asked for a build (at most
/// [`MAX_RESTARTS`] builds in a row). `get`: the environment, for the shaders' key and the earlier saves. `checked`: told
/// each fast check's answer and how long it took.
#[allow(clippy::too_many_arguments)]
pub fn play(
    version: &Path,
    profile: &Path,
    p: &Profile,
    builder: &str,
    args: &[String],
    get: &dyn Fn(&str) -> Option<String>,
    host: &mut dyn Host,
    checked: &mut dyn FnMut(Option<RebuildReason>, std::time::Duration),
) -> Played {
    let (mut asked, mut builds, mut restarts_asked) = (false, 0, 0u32);
    let mut profile = std::path::absolute(profile).unwrap_or_else(|_| profile.to_path_buf());
    // (the profile played before a switch the game asked for (`restart`'s `pack`): started again, without a build, when
    // the switched-to pack's update fails)
    let mut before_switch: Option<PathBuf> = None;
    // (the profile's saves (host/longshot_profile.h, longshot_profile_saves): made, as the game makes only its last
    // folder; a player's earlier saves copied in, once)
    if modtool::packs::parent(&profile).is_some() {
        if let Err(e) = std::fs::create_dir_all(profile.join("modstore")) {
            return Played::ProfileUnusable(e.to_string());
        }
    } else if p.played().program() == games::default_title() && p.game_build.is_none() {
        // (they are the default game's, in the version that was supported then)
        match carry_saves(&profile, &earlier_saves(version, get)) {
            Ok(Some(from)) => {
                host.log(&format!("your saves in {} copied into the profile (kept there too)", from.display()));
            }
            Ok(None) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                return Played::SavesBusy(format!(
                    "Longshot did not start the game: your earlier saves are still being used by another program \
                     ({error}). Close it, then play again to bring them in."
                ));
            }
            Err(error) => {
                return Played::ProfileUnusable(format!(
                    "Could not import earlier saves into {}: {error}",
                    profile.display()
                ));
            }
        }
    }
    // (the profile's folders made and tried before the game starts, not the game's to find: it treats a missing or
    // unwritable one as a plain fatal error)
    if let Err(text) = prepare_profile(&profile) {
        return Played::ProfileUnusable(text);
    }
    let game_args = args.to_vec();
    loop {
        // (the profile's game folder, as the Mod API's stamp names it now)
        let folder = game_folder(version, &p.played(), mods_stamp(&profile).as_deref());
        let force = asked.then_some(RebuildReason::GameRequested);
        let done = ensure_built(version, &profile, p, builder, force, get, checked, &mut |o, why| host.update(o, why));
        if let Err(Stopped { text, refused }) = done {
            // (a switch whose update failed: the profile played before, as it was)
            if let Some(back) = before_switch.take() {
                host.log(&format!(
                    "the switch to {} stopped ({text}): the game starts again as it was",
                    profile.display()
                ));
                profile = back;
                asked = false;
                continue;
            }
            // (an update that failed leaves the folder's game as it was, whole (the swap puts in all or nothing):
            // played, when there is one and the host says so)
            // One of another game or another version of it would open saves that are not its own.
            // And one whose game file is refused may have saves of the version it is now.
            let built = !refused && holds_the_game(&folder, &p.played());
            // A previous game can predate pack isolation. Starting that binary could open
            // the parent's saves, so a pack requires a successful update.
            if modtool::packs::parent(&profile).is_some() || !(built && host.play_anyway(&text)) {
                return Played::UpdateFailed(text);
            }
        }
        let program = game_program(&folder);
        let again = restarts_asked > 0;
        // (the saves held while the game runs, the launcher's save lock: no save transfer of the launcher replaces a
        // save under it, even a game started without the launcher. Taken after the update, not across it, so a build
        // keeps no edit out; waited for, as the launcher lets its own go once this builder runs)
        let held = match SaveLock::take_within(&profile, host.save_wait()) {
            Ok(Some(held)) => Ok(held),
            Ok(None) => Err(Played::SavesBusy(saves_busy(&profile))),
            Err(e) => Err(Played::ProfileUnusable(e.to_string())),
        };
        let started = match held {
            Ok(held) => {
                let started = host.start(&program, &game_args, &profile, again);
                drop(held);
                started.map_err(|e| Played::StartFailed(format!("{}: {e}", program.display())))
            }
            Err(why) => Err(why),
        };
        // (a switched-to profile whose saves stay held, or whose game did not start: the profile played before, as
        // it was, through the same way back as a switch whose update stopped)
        let Started { status, restart, pack } = match started {
            Ok(s) => s,
            Err(why) => {
                if let Some(back) = before_switch.take() {
                    host.log(&format!(
                        "the switch to {} stopped ({}): the game starts again as it was",
                        profile.display(),
                        played_text(&why)
                    ));
                    profile = back;
                    asked = false;
                    continue;
                }
                return why;
            }
        };
        before_switch = None;
        // (a game that asked and then crashed is not started again)
        if restart == crate::channel::Restart::No || status != 0 {
            return Played::Exited(status);
        }
        restarts_asked += 1;
        asked = restart == crate::channel::Restart::Build;
        // (another pack, or the player's own profile, asked for: checked as a start of it is, its folders made; one that
        // can't be played is said, and the profile played starts again)
        if let Some(dir) = pack.filter(|d| *d != profile) {
            match switch_to(&dir, version, get, host) {
                Ok(()) => {
                    host.log(&format!("the game switches to {}", dir.display()));
                    before_switch = Some(std::mem::replace(&mut profile, dir));
                    // (a build asked is the profile left's (its code mod waiting): the pack chosen is built only when
                    // it is not current, as `ensure_built` finds it, so a current one is never rebuilt and undone)
                    asked = false;
                }
                Err(text) => host.log(&format!("the game can't switch to {}: {text}", dir.display())),
            }
        }
        if asked {
            if builds == MAX_RESTARTS {
                host.too_many_restarts();
                return Played::Exited(status);
            }
            builds += 1;
        } else {
            builds = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Restart;
    use crate::scratch;

    #[test]
    fn a_restart_keeps_the_runs_headset_toggle_alone_as_the_game_reads_it() {
        let kept = |text: &str| set_kept_on_restart(text);
        assert_eq!(kept("system/graphics:headset=1,system/vr:vr_3d=1").as_deref(), Some("system/graphics:headset=1"));
        assert_eq!(kept(" system/graphics : headset = 0 ").as_deref(), Some("system/graphics:headset=0"));
        // (each spelling the game takes for a toggle, written as 0 or 1)
        for (on, text) in [
            (true, "2"),
            (false, "-0"),
            (true, "true"),
            (false, "false"),
            (true, "\"ON\""),
            (true, "Yes"),
            (false, "\"off\""),
            (false, "NO"),
        ] {
            let want = format!("system/graphics:headset={}", u8::from(on));
            assert_eq!(kept(&format!("system/graphics:headset={text}")), Some(want), "{text}");
        }
        // (no toggle for the game: nothing kept. True in capitals, quoted true and a word are no toggle's text; an
        // escaped comma is the value's, so it is never an entry of its own on the restart)
        for text in ["TRUE", "\"true\"", "maybe", "", "1\\,system/cheats:debug_tools=1"] {
            assert_eq!(kept(&format!("system/graphics:headset={text}")), None, "{text}");
        }
        assert_eq!(kept("system/cheats:debug_tools=1"), None);
        assert_eq!(kept(""), None);
    }

    #[test]
    fn windows_launcher_uses_startup_then_current_then_default_and_standalone_stays_local() {
        let local = scratch("windows-default-profile");
        let control = local.join("LongshotLauncher");
        let data = local.join("Longshot/data");
        let managed = data.join("versions/nightly");
        let standalone = local.join("Downloads/Longshot");
        std::fs::create_dir_all(&control).unwrap();
        for folder in [&managed, &standalone] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let profiles = data.join("profiles");
        for id in ["default", "p-12345678", "p-87654321"] {
            let profile = profiles.join(id);
            std::fs::create_dir_all(&profile).unwrap();
            std::fs::write(profile.join("profile.json"), r#"{"v":1}"#).unwrap();
        }
        let get = |key: &str| (key == "LOCALAPPDATA").then(|| local.as_os_str().to_owned());
        assert_eq!(default_profile_for(&standalone, true, get), standalone.join("profile"));
        let overrides = |key: &str| match key {
            "LONGSHOT_PROFILE_DIR" => Some("player data".into()),
            BUILDS_DIR_VAR => Some(local.join("custom builds").into_os_string()),
            _ => get(key),
        };
        assert_eq!(default_profile_for(&standalone, true, overrides), standalone.join("player data"));
        assert_eq!(builds_dir_for(&standalone, true, overrides), local.join("custom builds"));
        assert_eq!(builds_dir_for(&managed, true, overrides), managed.join(BUILDS));
        assert_eq!(
            builds_dir_for(&standalone, true, |key| (key == BUILDS_DIR_VAR).then(|| "output".into())),
            standalone.join("output")
        );
        let prefs = control.join("launcher-settings.json");
        std::fs::write(&prefs, r#"{"format":2,"startupProfile":"p-12345678","currentProfile":"p-87654321"}"#).unwrap();
        assert_eq!(default_profile_for(&managed, true, overrides), profiles.join("p-12345678"));
        std::fs::write(profiles.join("p-12345678/profile.json"), r#"{"v":1,"game":42}"#).unwrap();
        assert_eq!(default_profile_for(&managed, true, get), profiles.join("p-87654321"));
        std::fs::remove_file(profiles.join("p-87654321/profile.json")).unwrap();
        assert_eq!(default_profile_for(&managed, true, get), profiles.join("default"));
        std::fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn a_portable_launchers_version_reuses_its_sibling_profile() {
        let dir = scratch("marked-portable-profile");
        let container = dir.join("Longshot");
        let version = container.join("data/versions/nightly");
        let profile = container.join("data/profiles/p-12345678");
        for folder in [&version, &profile] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(container.join(".portable"), "").unwrap();
        std::fs::write(profile.join("profile.json"), r#"{"v":1}"#).unwrap();
        std::fs::write(container.join("data/launcher-settings.json"), r#"{"format":2,"currentProfile":"p-12345678"}"#)
            .unwrap();
        assert_eq!(default_profile_with(&version, |_| None), profile);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_configured_linux_library_uses_its_own_profiles() {
        let dir = scratch("xdg-profile-location");
        let control = dir.join("longshot/launcher");
        let data = dir.join("library on another drive");
        let version = data.join("versions/nightly");
        let profile = data.join("profiles/default");
        for folder in [&control, &version, &profile] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(profile.join("profile.json"), r#"{"v":1}"#).unwrap();
        std::fs::write(
            control.join("launcher-settings.json"),
            serde_json::to_vec(&serde_json::json!({"format":2,"dataFolder":data})).unwrap(),
        )
        .unwrap();
        let get = |key: &str| (key == "XDG_DATA_HOME").then(|| dir.as_os_str().to_owned());
        assert_eq!(default_profile_with(&version, get), profile);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn profile_json_round_trips_and_keeps_what_it_does_not_know() {
        let d = scratch("play-profile");
        assert_eq!(Profile::read(&d).unwrap(), None, "no profile.json: none");
        let text = r##"{
  "v": 1,
  "name": "Ann",
  "color": "#3a7",
  "mods": [{"id": "x", "on": true}],
  "game": "/games/game.nup",
  "upscalers": ["dlss", "fsr4"]
}"##;
        std::fs::write(d.join(PROFILE_FILE), text).unwrap();
        let p = Profile::read(&d).unwrap().unwrap();
        assert_eq!(p.game.as_deref(), Some(Path::new("/games/game.nup")));
        assert_eq!(p.upscalers, [Upscaler::Dlss, Upscaler::Fsr4]);
        assert_eq!(p.file.keys().collect::<Vec<_>>(), ["v", "name", "color", "mods", "game", "upscalers"]);
        // (written again: what it knows and what it does not, the same, in its place and as it was written)
        let mut q = p.clone();
        q.upscalers = vec![Upscaler::Xess];
        q.write(&d).unwrap();
        let back = Profile::read(&d).unwrap().unwrap();
        assert_eq!(back.upscalers, [Upscaler::Xess]);
        assert_eq!(back.file.keys().collect::<Vec<_>>(), ["v", "name", "color", "mods", "game", "upscalers"]);
        assert_eq!(back.file.raw("mods").unwrap().get(), r#"[{"id": "x", "on": true}]"#, "the Mod API's mods kept");
        assert_eq!((back.file.name().as_deref(), back.file.color().as_deref()), (Some("Ann"), Some("#3a7")));
        // (nothing changed: written as it was read)
        back.write(&d).unwrap();
        assert_eq!(Profile::read(&d).unwrap().unwrap(), back);
        // (a new one: the Mod API's two keys and the copy)
        let n = Profile::new("/g.nup".into());
        assert_eq!(n.file.to_text(), "{\n  \"v\": 1,\n  \"name\": \"Default\",\n  \"game\": \"/g.nup\"\n}\n");
        // (the licences: each vendor's at this builder's pin counts; one of an earlier pin is asked again)
        use crate::runtimes::Vendor;
        let mut with = back.clone();
        assert!(with.licenses().is_empty());
        with.file.set_license("amd", "an earlier pin");
        with.accept(&[Vendor::Nvidia]);
        with.write(&d).unwrap();
        let read = Profile::read(&d).unwrap().unwrap();
        assert_eq!(read.licenses(), [Vendor::Nvidia]);
        assert_eq!(read.file.licenses().get("nvidia").map(String::as_str), Some(Vendor::Nvidia.pin()));
        let mut again = read.clone();
        again.accept(&[Vendor::Nvidia]);
        assert_eq!(again.file, read.file, "accepted already: the file as it was");
        // (no upscalers: the key gone, as before)
        let mut none = with.clone();
        none.upscalers.clear();
        none.write(&d).unwrap();
        assert!(Profile::read(&d).unwrap().unwrap().file.raw("upscalers").is_none());
        // (a profile of the Mod API's with no copy yet: read, its copy none)
        std::fs::write(d.join(PROFILE_FILE), r#"{"v":1,"name":"Bo"}"#).unwrap();
        assert_eq!(Profile::read(&d).unwrap().unwrap().game, None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A made-up game's program id.
    const OTHER: &str = "0100000000001000";

    fn other(build: Option<&str>) -> PlayedGame {
        PlayedGame { title: Some(OTHER.into()), build: build.map(str::to_owned) }
    }

    /// Two versions of a game, both supported or not, each in its own folder: a profile plays only a build of its own.
    #[test]
    fn versions_of_a_game_never_share_a_folder_and_a_kept_build_is_played_only_for_its_own() {
        for title in [None, Some(OTHER)] {
            let d = scratch("play-versions");
            std::fs::write(d.join("g.nup"), b"nup").unwrap();
            let make = |name: &str, build: Option<&str>| {
                let prof = d.join(name);
                std::fs::create_dir_all(&prof).unwrap();
                let mut p = Profile::new(d.join("g.nup"));
                (p.title, p.game_build) = (title.map(str::to_owned), build.map(str::to_owned));
                p.write(&prof).unwrap();
                assert_eq!(Profile::read(&prof).unwrap().unwrap(), p);
                assert_eq!(game_of(&prof), p.played());
                (prof, p)
            };
            // (a package's two builds, as a check of each names it)
            let two = games::Game { builds: vec!["11111111".into(), "00ff00ff".into()], ..games::generic().clone() };
            let two = games::Support::Made(Box::leak(Box::new(two)));
            let named = |id| game_files::checks::build_named(two, id);
            let (a, b) = (make("a", named("00ff00ff33")), make("b", named("1111111133")));
            let folder = |p: &Profile| game_folder(&d, &p.played(), None);
            assert_ne!(folder(&a.1), folder(&b.1));
            assert_eq!(options(&d, &a.0, &a.1, "b1").unwrap().played, Some(a.1.played()));
            let put = |at: &Path, p: &Profile| {
                let mut rec = Record::new("v1", &GameSource::Nup(d.join("g.nup")), &[]);
                (rec.title, rec.game_build) = (p.title.clone(), p.game_build.clone());
                rec.build = Some(if p.game_build.is_some() { "00ff00ff33" } else { "1111111133" }.into());
                std::fs::create_dir_all(game_program(at).parent().unwrap()).unwrap();
                rec.write(at).unwrap();
                std::fs::write(game_program(at), b"game").unwrap();
            };
            let plays_after = |code, (prof, p): &(PathBuf, Profile)| {
                let mut host = Kept { code, ..Kept::default() };
                let end = play(&d, prof, p, "b1", &[], &no_prepare, &mut host, &mut |_, _| {});
                assert_eq!(host.asked, !matches!(end, Played::UpdateFailed(_)));
                host.started
            };
            let plays = |of| plays_after("link_failed", of);
            // (only the other version is built: nothing to play in its place)
            put(&folder(&b.1), &b.1);
            assert_eq!(plays(&a), None);
            assert_eq!(plays(&b), Some(game_program(&folder(&b.1))));
            put(&folder(&a.1), &a.1);
            assert_eq!(plays(&a), Some(game_program(&folder(&a.1))));
            // (its game file refused: the saves may be of the version that file is now)
            for code in ["other_version", "unsupported_build", "other_game"] {
                assert_eq!((plays_after(code, &a), plays_after(code, &b)), (None, None), "{code}");
            }
            // (a folder whose game is another version's, whatever put it there)
            put(&folder(&a.1), &b.1);
            assert_eq!(plays(&a), None);
            // (an unsupported version's in the supported one's, with no build named)
            let mut rec = Record::read(&folder(&b.1)).unwrap();
            rec.support = Some("other_version".into());
            rec.write(&folder(&b.1)).unwrap();
            assert_eq!(plays(&b), None);
            std::fs::remove_dir_all(&d).unwrap();
        }
    }

    /// A program around [`play`] whose every update fails and whose player says yes to the kept build.
    #[derive(Default)]
    struct Kept {
        code: &'static str,
        asked: bool,
        started: Option<PathBuf>,
    }

    impl Host for Kept {
        fn update(&mut self, _: &BuildOptions, _: RebuildReason) -> std::result::Result<(), Stopped> {
            Err(Stopped::new(self.code, "no build".into()))
        }
        fn play_anyway(&mut self, _: &str) -> bool {
            self.asked = true;
            true
        }
        fn start(&mut self, program: &Path, _: &[String], _: &Path, _: bool) -> std::io::Result<Started> {
            self.started = Some(program.to_owned());
            Ok(Started { status: 0, restart: Restart::No, pack: None })
        }
        fn too_many_restarts(&mut self) {}
    }

    /// With no title, a profile with a game file, a save, or a pack's save is the default game's.
    #[test]
    fn a_used_profile_with_no_title_is_the_default_game_s() {
        let d = scratch("play-take-title");
        let take = |p: &Profile, have: &str| {
            let mut p = p.clone();
            take_title(&mut p, &d, have, None).map(|()| p.title.unwrap()).map_err(|e| e.code())
        };
        let new = Profile::default();
        assert_eq!(take(&new, OTHER), Ok(OTHER.into()), "nobody's yet");
        assert_eq!(take(&Profile::new("/g.nup".into()), OTHER), Err("other_game"), "it names a game");
        assert_eq!(take(&Profile::new("/g.nup".into()), games::default_title()), Ok(games::default_title().into()));
        std::fs::create_dir_all(d.join("modpacks/local.one/saves/save")).unwrap();
        assert_eq!(take(&new, OTHER), Ok(OTHER.into()), "a pack with no save");
        std::fs::create_dir_all(d.join("modpacks/local.one/saves/save/slot")).unwrap();
        assert_eq!(take(&new, OTHER), Err("other_game"), "a pack's save");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let packs = d.join("modpacks");
            let mode = |m| std::fs::set_permissions(&packs, std::fs::Permissions::from_mode(m)).unwrap();
            mode(0o000);
            let said = take(&new, OTHER);
            mode(0o755);
            assert_eq!(said, Err("other_game"), "packs that can't be listed");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_code_mods_folder_is_not_taken_for_a_game_s() {
        let d = scratch("play-folders");
        let rec = Record::new("v1", &GameSource::Nup(d.join("g.nup")), &[]);
        // (a stamp and a title look alike)
        let mut all = vec![];
        let mods = [None, Some("0123456789abcdef")];
        let each = |title| mods.map(|m| [(title, None, m), (title, Some("00ff00ff"), m)]).concat();
        for (title, build, mods) in [each(None), each(Some(OTHER))].concat() {
            let game = PlayedGame { title: title.map(str::to_owned), build: build.map(str::to_owned) };
            let folder = game_folder(&d, &game, mods);
            std::fs::create_dir_all(folder.join("bin")).unwrap();
            rec.write(&folder).unwrap();
            all.push(folder);
        }
        // (a stamp's folder of a build that stopped: it has no record, and is no title's)
        std::fs::create_dir_all(d.join("builds/fedcba9876543210/bin")).unwrap();
        all.push(d.join("builds/fedcba9876543210"));
        // (what a stopped build left in a title's)
        std::fs::create_dir_all(d.join("builds").join(OTHER).join("default.part")).unwrap();
        let mut found = game_folders(&d);
        found.sort();
        all.sort();
        assert_eq!(found, all);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_profile_json_it_cannot_take_is_said() {
        let d = scratch("play-profile-bad");
        for (text, says) in [
            ("{", "profile_unreadable"),
            ("[1]", "object"),
            (r#"{"v": 2, "game": "/g.nup"}"#, "newer"),
            (r#"{"v": 1, "game": "/g.nup", "upscalers": ["dlsss"]}"#, "dlsss"),
            (r#"{"v": 1, "game": 3}"#, "game"),
            (r#"{"v": 1, "v": 1}"#, "twice"),
            (r#"{"v": 1, "title": "../up"}"#, "title"),
            (r#"{"v": 1, "game_build": "../up"}"#, "game_build"),
        ] {
            std::fs::write(d.join(PROFILE_FILE), text).unwrap();
            let e = Profile::read(&d).unwrap_err();
            assert_eq!(e.code(), "profile_unreadable", "{text}");
            assert!(e.to_string().contains(says) || says == "profile_unreadable", "{text}: {e}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn game_environment_selects_pack_explicitly_and_clears_it_for_normal_starts() {
        let profile = scratch("pack-environment");
        let pack = profile.join("modpacks/local.test");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("modpack.json"), r#"{"v":1,"name":"Test"}"#).unwrap();
        let mut cmd = std::process::Command::new("game");
        game_profile(&mut cmd, &pack);
        let env = |cmd: &std::process::Command, name: &str| {
            cmd.get_envs().find(|(k, _)| *k == name).map(|(_, v)| v.map(PathBuf::from))
        };
        assert_eq!(env(&cmd, PROFILE_VAR), Some(Some(profile.clone())));
        assert_eq!(env(&cmd, "LONGSHOT_MODPACK"), Some(Some(pack)));
        game_profile(&mut cmd, &profile);
        assert_eq!(env(&cmd, "LONGSHOT_MODPACK"), Some(None));
        std::fs::remove_dir_all(profile).unwrap();
    }

    /// A pack whose campaign reuses another (`[campaign] uses`) names it in `LONGSHOT_PACK_USES`; a start of the
    /// player's own profile after names none.
    #[test]
    fn a_campaign_pack_names_the_packs_it_reuses_for_the_game() {
        let profile = scratch("pack-uses-environment");
        let put = |rel: &str, text: &str| {
            let p = profile.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        put("modpacks/local.toolbox/modpack.json", r#"{"v":1,"name":"Toolbox"}"#);
        put("modpacks/local.toolbox/profile.json", r#"{"v":1,"name":"Toolbox","mods":[]}"#);
        put("modpacks/local.story/modpack.json", r#"{"v":1,"name":"Story"}"#);
        put(
            "modpacks/local.story/profile.json",
            r#"{"v":1,"name":"Story","mods":[{"id":"me/tale","path":"mods/tale"}]}"#,
        );
        put(
            "modpacks/local.story/mods/tale/mod.toml",
            "id = \"me/tale\"\nname = \"Tale\"\nversion = \"1.0.0\"\n[campaign]\nuses = [{ pack = \"local.toolbox\" }]\n",
        );
        let story = profile.join("modpacks/local.story");
        let mut cmd = std::process::Command::new("game");
        game_profile(&mut cmd, &story);
        let var = |cmd: &std::process::Command| {
            cmd.get_envs().find(|(k, _)| *k == build_core::env_own::PACK_USES).map(|(_, v)| v.map(PathBuf::from))
        };
        assert_eq!(var(&cmd), Some(Some(profile.join("modpacks/local.toolbox"))));
        game_profile(&mut cmd, &profile);
        assert_eq!(var(&cmd), Some(None), "the player's own profile: none");
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn the_game_folder_is_the_builds_one_of_the_mods_stamp() {
        let v = Path::new("/v");
        assert_eq!(game_folder(v, &PlayedGame::default(), None), Path::new("/v/builds/default"));
        assert_eq!(game_folder(v, &PlayedGame::default(), Some("ab12")), Path::new("/v/builds/ab12"));
        assert_eq!(
            game_folder(v, &PlayedGame { title: Some(games::default_title().into()), build: None }, None),
            Path::new("/v/builds/default")
        );
        assert_eq!(game_folder(v, &other(None), None), Path::new("/v/builds/0100000000001000/default"));
        assert_eq!(game_folder(v, &other(None), Some("ab12")), Path::new("/v/builds/0100000000001000/ab12"));
        let build = other(Some("00ff00ff"));
        assert_eq!(game_folder(v, &build, Some("ab12")), Path::new("/v/builds/0100000000001000/ab12-00ff00ff"));
        let build = PlayedGame { title: None, ..build };
        assert_eq!(game_folder(v, &build, None), Path::new("/v/builds/default-00ff00ff"));
        let up = PlayedGame { title: Some("../up".into()), build: Some("../up".into()) };
        assert_eq!(game_folder(v, &up, None), Path::new("/v/builds/default"), "never a path of its own");
        assert_eq!(default_profile_with(v, |_| None), Path::new("/v/profile"));
        assert_eq!(saves(&default_profile_with(v, |_| None)), Path::new("/v/profile/saves"));
        assert_eq!(settings(&default_profile_with(v, |_| None)), Path::new("/v/profile/settings/settings.toml"));
        assert_eq!(mods_stamp(&default_profile_with(v, |_| None)), None, "no mods: the default build");
    }

    #[test]
    fn a_profiles_code_mods_name_its_build() {
        let d = std::env::temp_dir().join(format!("play-mods-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let prof = default_profile_with(&d, |_| None);
        let m = prof.join("mods/code");
        std::fs::create_dir_all(m.join("exefs")).unwrap();
        std::fs::write(m.join("mod.toml"), b"id = \"x/code\"\npermissions = [\"exefs\"]\n").unwrap();
        assert_eq!(mods_stamp(&prof), None, "a mods folder with no code");
        std::fs::write(m.join("exefs/E0.ips"), b"PATCHEOF").unwrap();
        assert_eq!(mods_stamp(&prof), None, "its code not accepted: not taken");
        let hash = game_files::code_mods::code_hash(&[("exefs/E0.ips".to_owned(), b"PATCHEOF".to_vec())]);
        let from = ::code_mods::from_content(&::code_mods::InTree { tree: &::code_mods::Fs, dir: &m });
        let trust = format!(r#"{{"mods": [{{"id": "x/code", "from": "{from}", "accepted": "{hash}"}}]}}"#);
        std::fs::write(prof.join("trust.json"), trust).unwrap();
        let on = mods_stamp(&prof).expect("an accepted manifest mod's patch: a build of its own");
        assert_eq!(on.len(), 16);
        assert_eq!(mods_stamp(&prof).as_deref(), Some(on.as_str()), "the same mods: the same build");
        std::fs::write(prof.join("profile.json"), r#"{"v": 1, "mods": [{"id": "x/code", "on": false}]}"#).unwrap();
        assert_eq!(mods_stamp(&prof).as_deref(), Some(on.as_str()), "switched off in the profile: its patches count");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The mod pack at `dir` with a code mod the player accepted, its patch `filename`: a build of its own.
    fn pack_with_code(dir: &Path, filename: &str) {
        let m = dir.join("mods/code");
        std::fs::create_dir_all(m.join("exefs")).unwrap();
        std::fs::write(m.join("mod.toml"), b"id = \"x/code\"\npermissions = [\"exefs\"]\n").unwrap();
        std::fs::write(dir.join(PROFILE_FILE), r#"{"v":1,"mods":[{"id":"x/code","on":true}]}"#).unwrap();
        std::fs::write(dir.join("modpack.json"), r#"{"v":1,"name":"Test"}"#).unwrap();
        std::fs::write(m.join(filename), b"PATCHEOF").unwrap();
        let hash = game_files::code_mods::code_hash(&[(filename.to_owned(), b"PATCHEOF".to_vec())]);
        let from = ::code_mods::from_content(&::code_mods::InTree { tree: &::code_mods::Fs, dir: &m });
        let trust = format!(r#"{{"mods":[{{"id":"x/code","from":"{from}","accepted":"{hash}"}}]}}"#);
        std::fs::write(dir.join("trust.json"), trust).unwrap();
    }

    #[test]
    fn switching_packs_reuses_the_build_until_the_accepted_code_changes() {
        let d = scratch("play-pack-reuse");
        let (profile, p) = built(&d, "b1");
        let first = profile.join("modpacks/local.first");
        let second = profile.join("modpacks/local.second");
        for dir in [&first, &second] {
            pack_with_code(dir, "exefs/E0.ips");
        }
        let key = mods_stamp(&first).unwrap();
        let folder = game_folder(&d, &PlayedGame::default(), Some(&key));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(game_program(&folder), b"game").unwrap();
        let mut rec = Record::new("v1", &GameSource::Nup(d.join("g.nup")), &[]);
        rec.stamp = Some(stamp(&first, &p, "b1"));
        rec.mods = Some(game_files::code_mods::stamp(Some(&first), Some(&mod_store()), ""));
        rec.write(&folder).unwrap();
        for dir in [&first, &second, &first] {
            assert_eq!(mods_stamp(dir).as_ref(), Some(&key));
            assert_eq!(check(&d, dir, &p, "b1", no_prepare), None);
        }
        std::fs::remove_file(second.join("mods/code/exefs/E0.ips")).unwrap();
        pack_with_code(&second, "exefs/E1.ips");
        assert_ne!(mods_stamp(&second).unwrap(), key);
        assert!(check(&d, &second, &p, "b1", no_prepare).is_some());
        assert_eq!(check(&d, &first, &p, "b1", no_prepare), None);
        std::fs::remove_dir_all(d).unwrap();
    }

    /// A patch mod turned off or on keeps the profile's game folder: a switch's patches (`exefs_switch.txt`) are built
    /// in either way, so the restart is no build there; patches the build fixed in (no switch) are built again in it.
    #[test]
    fn turning_a_patch_mod_off_or_on_keeps_its_game_folder() {
        let d = scratch("play-switch-folder");
        let (prof, p) = built(&d, "b1");
        let m = prof.join("mods/code");
        std::fs::create_dir_all(m.join("exefs")).unwrap();
        std::fs::write(m.join("mod.toml"), b"id = \"x/code\"\npermissions = [\"exefs\"]\n").unwrap();
        std::fs::write(m.join("exefs/E0.ips"), b"PATCHEOF").unwrap();
        let hash = game_files::code_mods::code_hash(&[("exefs/E0.ips".to_owned(), b"PATCHEOF".to_vec())]);
        let from = ::code_mods::from_content(&::code_mods::InTree { tree: &::code_mods::Fs, dir: &m });
        let trust = format!(r#"{{"mods": [{{"id": "x/code", "from": "{from}", "accepted": "{hash}"}}]}}"#);
        std::fs::write(prof.join("trust.json"), trust).unwrap();
        let set = |on: bool| {
            let list = format!(r#"{{"v": 1, "mods": [{{"id": "x/code", "on": {on}}}]}}"#);
            std::fs::write(prof.join(PROFILE_FILE), list).unwrap();
        };
        // (the folder as a build of the profile now leaves it, with the switch table `table`)
        let build = |table: &str| {
            let folder = game_folder(&d, &PlayedGame::default(), mods_stamp(&prof).as_deref());
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(game_program(&folder), b"game").unwrap();
            std::fs::write(folder.join(game_files::switches::FILE), table).unwrap();
            let mut rec = Record::new("v1", &GameSource::Nup(d.join("g.nup")), &[]);
            rec.stamp = Some(stamp(&prof, &p, "b1"));
            rec.mods = Some(game_files::code_mods::stamp(Some(&prof), Some(&mod_store()), table));
            rec.write(&folder).unwrap();
        };
        set(true);
        let on = mods_stamp(&prof).expect("an accepted patch mod: a build of its own");
        build("switch\t0\tx/code\nwrite\t10\t00\tgame\nwrite\t10\t01\t0\n");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None, "built, on");
        set(false);
        assert_eq!(mods_stamp(&prof).as_deref(), Some(on.as_str()), "turned off: the same game folder");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None, "its patches a switch there: no build");
        set(true);
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None, "on again: no build");
        // (built with its patches fixed in, no switch: turned off, built again in the same folder)
        build("");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None, "built fixed, on");
        set(false);
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::Mods), "fixed patches turned off");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A mod of the emulators' layout and its converted copy (the same patches, a manifest of its own), both accepted:
    /// turning the copy off or on keeps the game folder too. The build takes the original only while the copy is off
    /// (`game_files::code_mods::ordered`, the game's rule), so each switch is built again in that folder, as the fast
    /// check finds from its record.
    #[test]
    fn turning_a_converted_copy_off_or_on_keeps_its_game_folder() {
        let d = scratch("play-switch-copy");
        let (prof, p) = built(&d, "b1");
        let mods = prof.join("mods");
        let put = |rel: &str, bytes: &[u8]| {
            let f = mods.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, bytes).unwrap();
        };
        put("My Mod/exefs/E0.ips", b"PATCHEOF");
        put("local~my-mod/mod.toml", b"id = \"local/my-mod\"\npermissions = [\"exefs\"]\n");
        put("local~my-mod/exefs/E0.ips", b"PATCHEOF");
        let hash = game_files::code_mods::code_hash(&[("exefs/E0.ips".to_owned(), b"PATCHEOF".to_vec())]);
        let from = |dir: &str| {
            ::code_mods::from_content(&::code_mods::InTree { tree: &::code_mods::Fs, dir: &mods.join(dir) })
        };
        let trust = format!(
            r#"{{"mods": [{{"id": "local/My Mod", "from": "{}", "accepted": "{hash}"}}, {{"id": "local/my-mod", "from": "{}", "accepted": "{hash}"}}]}}"#,
            from("My Mod"),
            from("local~my-mod")
        );
        std::fs::write(prof.join("trust.json"), trust).unwrap();
        let set = |on: bool| {
            let list = format!(r#"{{"v": 1, "mods": [{{"id": "local/my-mod", "on": {on}}}]}}"#);
            std::fs::write(prof.join(PROFILE_FILE), list).unwrap();
        };
        // (the folder as a build of the profile now leaves it, each mod a switch)
        let build = |table: &str| {
            let folder = game_folder(&d, &PlayedGame::default(), mods_stamp(&prof).as_deref());
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(game_program(&folder), b"game").unwrap();
            std::fs::write(folder.join(game_files::switches::FILE), table).unwrap();
            let mut rec = Record::new("v1", &GameSource::Nup(d.join("g.nup")), &[]);
            rec.stamp = Some(stamp(&prof, &p, "b1"));
            rec.mods = Some(game_files::code_mods::stamp(Some(&prof), Some(&mod_store()), table));
            rec.write(&folder).unwrap();
        };
        set(true);
        let on = mods_stamp(&prof).expect("an accepted copy: a build of its own");
        build("switch\t0\tlocal/my-mod\nwrite\t10\t00\tgame\nwrite\t10\t01\t0\n");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None, "built, the copy on");
        let over =
            |n: &str| (n == crate::prebuilt_runtime::SWITCH).then(|| "/rt".to_string()).or_else(|| no_prepare(n));
        assert_eq!(check(&d, &prof, &p, "b1", over), Some(RebuildReason::Runtime), "another runtime named");
        set(false);
        assert_eq!(mods_stamp(&prof).as_deref(), Some(on.as_str()), "the copy turned off: the same game folder");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::Mods), "the original comes in");
        build("switch\t0\tlocal/My Mod\nswitch\t1\tlocal/my-mod\nwrite\t10\t00\tgame\nwrite\t10\t01\t0\n");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None, "built, the copy off");
        set(true);
        assert_eq!(mods_stamp(&prof).as_deref(), Some(on.as_str()), "the copy on again: the same game folder");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::Mods), "the original left to it again");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A version folder at `d` with its default profile of a stand-in .nup, its default game folder made by hand as a
    /// build leaves it, its record stamped for builder `b`.
    fn built(d: &Path, b: &str) -> (PathBuf, Profile) {
        let prof = d.join(PROFILE);
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(d.join("g.nup"), b"nup").unwrap();
        let p = Profile::new(d.join("g.nup"));
        p.write(&prof).unwrap();
        let folder = game_folder(d, &PlayedGame::default(), None);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(game_program(&folder), b"game").unwrap();
        let mut rec = Record::new("v1", &GameSource::Nup(d.join("g.nup")), &[]);
        rec.stamp = Some(stamp(&prof, &p, b));
        rec.write(&folder).unwrap();
        (prof, p)
    }

    /// The environment of the tests' checks: no shader preparation (the stand-in game has none to keep).
    fn no_prepare(k: &str) -> Option<String> {
        (k == "LONGSHOT_NO_PREPARE").then(|| "1".into())
    }

    /// A second check straight after a build says current, whatever path the same profile and copy are reached by and
    /// however the profile's shader preparation is set: the causes of "it builds again at every Play".
    #[test]
    fn a_build_is_current_for_the_next_check_by_any_path_and_with_preparation_off() {
        let d = scratch("play-stable");
        let (prof, p) = built(&d, "b1");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None);
        // (the same profile by another path: with a `..` in it, and by a symbolic link)
        let around = d.join("profile/../profile");
        assert_eq!(check(&d, &around, &p, "b1", no_prepare), None, "a path with ..");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&prof, d.join("linked")).unwrap();
            assert_eq!(check(&d, &d.join("linked"), &p, "b1", no_prepare), None, "a symbolic link");
        }
        // (the copy's stamp: its size and time, nothing a mount changes)
        let s = game_stamp(&d.join("g.nup"));
        assert_eq!(s.split(' ').count(), 2, "{s}");
        // (preparation off in the profile: never prepared here is no reason to build)
        let mut off = p.clone();
        off.prepare_shaders = false;
        assert_eq!(check(&d, &prof, &off, "b1", |_| None), None, "preparation off");
        assert_eq!(check(&d, &prof, &p, "b1", |_| None), Some(RebuildReason::Shaders), "on, never prepared");
        // (the profile's settings round-trip: language and preparation)
        off.language = Some("fr".into());
        off.write(&prof).unwrap();
        let back = Profile::read(&prof).unwrap().unwrap();
        assert_eq!((back.language.as_deref(), back.prepare_shaders), (Some("fr"), false));
        // (the language is the settings' game_language=, which the game reads at its start: a change needs no build)
        let mut lang = p.clone();
        lang.language = Some("fr".into());
        assert_eq!(lang.key(&prof), p.key(&prof), "the language does not decide the build");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A build writes the mods copied into the profile into its list first; a safe start writes nothing.
    #[test]
    fn ensure_built_writes_the_copied_mods_down_but_not_at_a_safe_start() {
        let d = scratch("play-copied");
        let (prof, p) = built(&d, "b1");
        std::fs::create_dir_all(prof.join("mods/grass/romfs")).unwrap();
        let list = || std::fs::read_to_string(prof.join(PROFILE_FILE)).unwrap_or_default();
        let safe = |k: &str| (k == SAFE_START_VAR).then(|| "1".to_owned()).or_else(|| no_prepare(k));
        let mut build = |_: &BuildOptions, _: RebuildReason| Ok(());
        ensure_built(&d, &prof, &p, "b1", None, &safe, &mut |_, _| {}, &mut build).unwrap();
        assert!(!list().contains("local/grass"), "{}", list());
        ensure_built(&d, &prof, &p, "b1", None, &no_prepare, &mut |_, _| {}, &mut build).unwrap();
        assert!(list().contains("local/grass") && list().contains("mods_recorded"), "{}", list());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// ensure_built: nothing built when current; a rebuild for a change; the shaders alone for RebuildReason::Shaders.
    #[test]
    fn ensure_built_builds_only_when_the_check_says_so() {
        let d = scratch("play-ensure");
        let (prof, p) = built(&d, "b1");
        let mut built_for = Vec::new();
        let mut build = |o: &BuildOptions, why: RebuildReason| {
            built_for.push((why, o.shaders_only));
            Ok(())
        };
        let r = ensure_built(&d, &prof, &p, "b1", None, &no_prepare, &mut |_, _| {}, &mut build);
        assert_eq!(r, Ok(None));
        let r = ensure_built(&d, &prof, &p, "b2", None, &no_prepare, &mut |_, _| {}, &mut build);
        assert_eq!(r, Ok(Some(RebuildReason::Builder)));
        let r = ensure_built(&d, &prof, &p, "b1", None, &|_| None, &mut |_, _| {}, &mut build);
        assert_eq!(r, Ok(Some(RebuildReason::Shaders)));
        assert_eq!(built_for, [(RebuildReason::Builder, false), (RebuildReason::Shaders, true)]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_fast_check_says_up_to_date_and_each_change_needs_an_update() {
        let d = scratch("play-check");
        let (prof, p) = built(&d, "b1");
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None, "fresh and up to date");
        // (a warm check, timed: a few file reads and stats)
        let t = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None);
        }
        eprintln!("the fast check: {:?} each", t.elapsed() / 100);
        assert!(t.elapsed() / 100 < std::time::Duration::from_millis(100));
        // (each input changed)
        assert_eq!(check(&d, &prof, &p, "b2", no_prepare), Some(RebuildReason::Builder), "another builder");
        let mut ups = p.clone();
        ups.upscalers = vec![Upscaler::Fsr4];
        assert_eq!(check(&d, &prof, &ups, "b1", no_prepare), Some(RebuildReason::Profile), "the profile's upscalers");
        let mut other = p.clone();
        other.game = Some("other.nup".into());
        assert_eq!(check(&d, &prof, &other, "b1", no_prepare), Some(RebuildReason::Profile), "the profile's copy");
        let mut named = p.clone();
        named.file.set_string("name", Some("Ann"));
        named.file.put("mods", launcher_profile::RawValue::from_string("[]".into()).unwrap());
        assert_eq!(check(&d, &prof, &named, "b1", no_prepare), None, "the profile's other keys build nothing");
        std::fs::write(d.join("g.nup"), b"nup, another dump").unwrap();
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::Game), "the copy's size");
        std::fs::write(d.join("g.nup"), b"nup").unwrap();
        let f = std::fs::File::options().write(true).open(d.join("g.nup")).unwrap();
        f.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000)).unwrap();
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::Game), "the copy's time");
        std::fs::remove_file(d.join("g.nup")).unwrap();
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::Game), "the copy gone");
        // (the shaders: their key not the folder's, with the preparation on)
        let (prof, p) = built(&d, "b1");
        assert_eq!(check(&d, &prof, &p, "b1", |_| None), Some(RebuildReason::Shaders), "never prepared here");
        // (the mods' stamp, when the record has one and the builder none: not compared)
        let folder = game_folder(&d, &PlayedGame::default(), None);
        let mut rec = Record::read(&folder).unwrap();
        rec.stamp.as_mut().unwrap().mods = Some("m1".into());
        rec.write(&folder).unwrap();
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), None);
        // (the record without a stamp, or none, or no game)
        rec.stamp = None;
        rec.write(&folder).unwrap();
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::NoStamp));
        std::fs::remove_file(game_program(&folder)).unwrap();
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::NotBuilt));
        std::fs::remove_file(folder.join(crate::folder::RECORD_FILE)).unwrap();
        assert_eq!(check(&d, &prof, &p, "b1", no_prepare), Some(RebuildReason::NotBuilt));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// An unpacked dump moved away after its build (#4061): a game folder with the dump's romfs in it is current, and
    /// only its shaders are prepared again. One that reads the dump where it is, one with no romfs left, and one a
    /// build must change need the copy.
    #[test]
    fn a_dump_moved_away_is_no_reason_to_build_when_its_romfs_is_in_the_game_folder() {
        let d = scratch("play-dump-moved");
        let prof = d.join(PROFILE);
        let (dump, folder) = (d.join("games/mine/dump"), game_folder(&d, &PlayedGame::default(), None));
        for dir in [prof.clone(), dump.join("romfs"), dump.join("exefs"), folder.join("romfs")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(dump.join("exefs/main"), b"main").unwrap();
        std::fs::write(dump.join("romfs/a"), b"a").unwrap();
        std::fs::hard_link(dump.join("romfs/a"), folder.join("romfs/a")).unwrap();
        std::fs::write(game_program(&folder), b"game").unwrap();
        let p = Profile::new(dump.clone());
        p.write(&prof).unwrap();
        let source = GameSource::from_path(&dump).unwrap();
        let mut rec = Record::new("v1", &source, &[]);
        rec.stamp = Some(stamp(&prof, &p, "b1"));
        rec.write(&folder).unwrap();
        crate::folder::note_romfs_made(&folder);
        let now = || check(&d, &prof, &p, "b1", no_prepare);
        assert_eq!(now(), None, "built");
        // (the dump whole and changed: built again)
        std::fs::write(dump.join("romfs/b"), b"b").unwrap();
        assert_eq!(now(), Some(RebuildReason::Game), "changed");
        // (its files moved away and the folder left, as reported; then the folder, and those it was in, gone too)
        std::fs::remove_dir_all(dump.join("romfs")).unwrap();
        assert_eq!(now(), None, "the romfs moved away");
        std::fs::remove_dir_all(dump.join("exefs")).unwrap();
        assert_eq!(now(), None, "both moved away");
        std::fs::remove_dir_all(d.join("games")).unwrap();
        assert_eq!(now(), None, "the dump's folder gone with those above it");
        // (what a build must change still asks for the copy; the shaders alone need none)
        assert_eq!(check(&d, &prof, &p, "b2", no_prepare), Some(RebuildReason::Builder));
        let mut asked = Vec::new();
        let mut build = |o: &BuildOptions, why: RebuildReason| {
            asked.push((why, o.shaders_only, o.game.clone()));
            Ok(())
        };
        let r = ensure_built(&d, &prof, &p, "b1", None, &|_| None, &mut |_, _| {}, &mut build);
        assert_eq!(r, Ok(Some(RebuildReason::Shaders)));
        let e = ensure_built(&d, &prof, &p, "b2", None, &no_prepare, &mut |_, _| {}, &mut build).unwrap_err();
        assert!(e.text.contains("was not found"), "{e:?}");
        assert_eq!(asked, [(RebuildReason::Shaders, true, source)]);
        // (Streamline's runtime, left out of the last build: the build that adds it waits for the copy too)
        rec.streamline = Some(crate::runtimes::SL_SKIPPED.into());
        rec.write(&folder).unwrap();
        let mods = mods_of(&prof);
        let current = stamp_of(&prof, &p, "b1", &mods);
        assert_eq!(rebuild_reason(&current, &folder, &prof, &mods, true, true, no_prepare), None, "Streamline");
        // (built through a link since removed, the profile naming the same dump itself: the dump is there, and changed)
        #[cfg(unix)]
        {
            let link = d.join("link");
            for dir in ["romfs", "exefs"] {
                std::fs::create_dir_all(dump.join(dir)).unwrap();
            }
            std::fs::write(dump.join("exefs/main"), b"main").unwrap();
            std::fs::write(dump.join("romfs/a"), b"a").unwrap();
            std::os::unix::fs::symlink(&dump, &link).unwrap();
            let linked = Profile::new(link.clone());
            rec.game = GameSource::from_path(&link).unwrap();
            rec.stamp = Some(stamp(&prof, &linked, "b1"));
            rec.write(&folder).unwrap();
            std::fs::remove_file(&link).unwrap();
            assert_eq!(now(), None, "the link gone, the dump named itself");
            std::fs::write(dump.join("romfs/b"), b"b").unwrap();
            assert_eq!(now(), Some(RebuildReason::Game), "changed, the link gone");
            // (the profile naming the link, which leads nowhere once the dump is moved; relative, as a player's may be)
            std::os::unix::fs::symlink("games/mine/dump", &link).unwrap();
            std::fs::remove_dir_all(d.join("games")).unwrap();
            assert_eq!(check(&d, &prof, &linked, "b1", no_prepare), None, "a link to a dump moved away");
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink("link", &link).unwrap();
            assert_eq!(check(&d, &prof, &linked, "b1", no_prepare), Some(RebuildReason::Profile), "a link to itself");
        }
        // (a dump the game reads where it is)
        let note = build_core::game_layout::data(&folder).join(build_core::game_layout::ROMFS_NOTE);
        std::fs::create_dir_all(note.parent().unwrap()).unwrap();
        std::fs::write(&note, b"dump/romfs").unwrap();
        assert_eq!(now(), Some(RebuildReason::Game), "read in place");
        std::fs::remove_file(&note).unwrap();
        assert_eq!(now(), None);
        // (the game folder's own romfs emptied, then gone)
        std::fs::remove_file(folder.join("romfs/a")).unwrap();
        assert_eq!(now(), Some(RebuildReason::Game), "an empty romfs");
        std::fs::remove_dir(folder.join("romfs")).unwrap();
        assert_eq!(now(), Some(RebuildReason::Game), "no romfs");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The profile's choice of Streamline: `"streamline": true` in profile.json, read; written when chosen, the key
    /// taken out when not, so a profile that never chose it is the file it was; any other value said.
    #[test]
    fn the_profile_holds_its_streamline_choice_and_one_never_chosen_is_the_file_it_was() {
        let d = scratch("play-streamline-profile");
        let (prof, p) = built(&d, "b1");
        let path = prof.join(PROFILE_FILE);
        let before = std::fs::read(&path).unwrap();
        assert!(!Profile::read(&prof).unwrap().unwrap().streamline, "none said: not chosen");
        let mut on = p.clone();
        on.streamline = true;
        assert_ne!(on, p, "the choice alone is a change to write");
        on.write(&prof).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"streamline\": true") || text.contains("\"streamline\":true"), "{text}");
        let back = Profile::read(&prof).unwrap().unwrap();
        assert!(back.streamline);
        assert_eq!(back, on);
        let mut off = back.clone();
        off.streamline = false;
        off.write(&prof).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before, "set off: the file it was");
        assert!(!Profile::read(&prof).unwrap().unwrap().streamline);
        for (value, read) in [("false", Some(false)), ("\"yes\"", None), ("1", None)] {
            let t = String::from_utf8(before.clone()).unwrap().replacen('{', &format!("{{\"streamline\": {value},"), 1);
            std::fs::write(&path, t).unwrap();
            match (Profile::read(&prof), read) {
                (Ok(Some(q)), Some(r)) => assert_eq!(q.streamline, r, "{value}"),
                (Err(e), None) => assert!(e.to_string().contains("\"streamline\""), "{value}: {e}"),
                (other, _) => panic!("{value}: {other:?}"),
            }
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_profile_s_streamline_changes_the_key_only_when_wanted_and_one_left_out_is_tried_again() {
        let d = scratch("play-streamline");
        let (prof, mut p) = built(&d, "b1");
        p.upscalers = vec![Upscaler::Dlss];
        // (the key an earlier builder wrote: the copy and the upscalers alone)
        let game = p.game_in(&prof).unwrap();
        let mut k = build_base::key::Key::new();
        k.text("game", &stable_path(&game).to_string_lossy()).text("upscalers", "dlss");
        let before = k.hex();
        assert_eq!(p.key(&prof), before);
        let pin = crate::runtimes::SL_PIN;
        let with = |chosen: bool, receipt: Option<&str>, ups: &[Upscaler]| {
            let mut q = p.clone();
            q.streamline = chosen;
            q.upscalers = ups.to_vec();
            if let Some(r) = receipt {
                q.file.set_license("streamline", r);
            }
            q
        };
        let dlss = [Upscaler::Dlss];
        for (q, why) in [
            (with(true, None, &dlss), "chosen, its licenses not accepted"),
            (with(true, Some("an earlier pin"), &dlss), "accepted for an earlier pin"),
            (with(false, Some(pin), &dlss), "accepted, not chosen in the profile"),
        ] {
            assert!(!q.streamline_wanted_on(true), "{why}");
            assert_eq!(q.key_on(&prof, true), before, "{why}: the key as before");
            assert!(!options(&d, &prof, &q, "b1").unwrap().streamline, "{why}");
        }
        let fsr = with(true, Some(pin), &[Upscaler::Fsr4]);
        assert!(!fsr.streamline_wanted_on(true), "no DLSS");
        let wanted = with(true, Some(pin), &dlss);
        // (on Windows alone: Streamline has no runtime for Linux, and a Linux profile that says it takes it keeps
        // its key, and gets no update for it; both checked on either, CI's tests being Linux's)
        assert!(wanted.streamline_wanted_on(true) && !wanted.streamline_wanted_on(false));
        assert_ne!(wanted.key_on(&prof, true), before, "chosen and accepted: an update, as an upscaler's");
        assert_eq!(wanted.key_on(&prof, false), before, "on Linux: the key as before");
        assert_eq!(wanted.streamline_wanted(), cfg!(windows));
        assert_eq!(wanted.key(&prof), wanted.key_on(&prof, cfg!(windows)), "this platform's");
        assert_eq!(options(&d, &prof, &wanted, "b1").unwrap().streamline, cfg!(windows));
        // (left out of the last build: tried again; placed, kept or not asked: nothing to do)
        let folder = game_folder(&d, &PlayedGame::default(), None);
        let now = stamp(&prof, &wanted, "b1");
        let mut rec = Record::read(&folder).unwrap();
        rec.stamp = Some(now.clone());
        let own = |k: &str| if k == "LONGSHOT_SL_SDK" { Some("C:/sl-sdk".into()) } else { no_prepare(k) };
        for (state, retried) in [
            (Some(crate::runtimes::SL_SKIPPED), true),
            (Some(crate::runtimes::SL_PLACED), false),
            (Some(crate::runtimes::SL_KEPT), false),
            (None, false),
        ] {
            rec.streamline = state.map(str::to_string);
            rec.write(&folder).unwrap();
            let want = retried.then_some(RebuildReason::Streamline);
            assert_eq!(
                rebuild_reason(&now, &folder, &prof, &mods_of(&prof), true, true, no_prepare),
                want,
                "{state:?}"
            );
            assert_eq!(
                rebuild_reason(&now, &folder, &prof, &mods_of(&prof), true, false, no_prepare),
                None,
                "{state:?}: not wanted"
            );
            assert_eq!(
                rebuild_reason(&now, &folder, &prof, &mods_of(&prof), true, true, own),
                None,
                "{state:?}: the developer's own SDK"
            );
        }
        // (a play tries again when the cache's mark of the last try says it is time: crate::runtimes::sl_retry_due)
        let cache = d.join("cache");
        let env = |k: &str| (k == "LONGSHOT_CACHE").then(|| cache.to_string_lossy().into_owned());
        assert_eq!(retries_streamline(&wanted, &env), cfg!(windows), "no mark");
        assert!(!retries_streamline(&with(false, Some(pin), &dlss), &env), "not wanted");
        std::fs::create_dir_all(cache.join("runtimes")).unwrap();
        std::fs::write(cache.join(format!("runtimes/sl-runtime-{}.tried", &pin[..12])), "pinned").unwrap();
        assert!(!retries_streamline(&wanted, &env), "not the pinned files: not at a play, for this pin");
        // (the record of an earlier builder, with no streamline: read)
        let text = std::fs::read_to_string(folder.join(crate::folder::RECORD_FILE)).unwrap();
        assert!(!text.contains("\"streamline\":"), "none written when not asked: {text}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A play's one check weighs Streamline's runtime left out of the last build and the shaders the played profile's
    /// own settings need, together: the shaders' key is read with that profile's settings (its HDR and tone mapper
    /// decide the scene's pipelines), and a runtime to try again comes first, its update a whole one (not the shaders
    /// alone, which would leave the runtime out again) that prepares the shaders too.
    #[test]
    fn a_play_weighs_streamline_left_out_and_the_profile_s_shaders_together() {
        let d = scratch("play-streamline-shaders");
        let (prof, mut p) = built(&d, "b1");
        let folder = game_folder(&d, &PlayedGame::default(), None);
        let program = game_program(&folder);
        let windows = program.extension().is_some_and(|e| e == "exe");
        let dir = program.parent().unwrap().to_path_buf();
        // (the files a preparation is keyed by and the caches it leaves, as a preparation leaves them)
        for f in crate::shaders::key_files(windows) {
            std::fs::write(dir.join(f), f.as_bytes()).unwrap();
        }
        let cache = dir.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("longshot_prepared.bin"), [1; 48]).unwrap();
        let mut programs = [0; 17];
        programs[..4].copy_from_slice(b"HSP1");
        std::fs::write(cache.join("longshot_programs.bin"), programs).unwrap();
        std::fs::write(cache.join("longshot_vk_pipelines.bin"), b"pipelines").unwrap();
        let none = |_: &str| None;
        let level = crate::CompileShaders::Most;
        crate::shaders::remember(&dir, Some(&prof), windows, level, none);
        let now = stamp(&prof, &p, "b1");
        assert_eq!(
            rebuild_reason(&now, &folder, &prof, &mods_of(&prof), true, false, none),
            None,
            "prepared for the profile's settings"
        );
        // (the played profile's settings now prepare the RGBX16F pipelines too: the key the profile's, not the folder's)
        // (#2434: the settings folder's settings.toml, the hdr system mod's table)
        std::fs::create_dir_all(prof.join(launcher_profile::SETTINGS_DIR)).unwrap();
        std::fs::write(
            prof.join(launcher_profile::SETTINGS_DIR).join(launcher_profile::SETTINGS),
            "[\"system/hdr\"]\nhdr = \"native-the-game-s\"\nhdr_tone_mapper = \"psychov35\"\n",
        )
        .unwrap();
        assert_eq!(
            rebuild_reason(&now, &folder, &prof, &mods_of(&prof), true, false, none),
            Some(RebuildReason::Shaders)
        );
        let mut rec = Record::read(&folder).unwrap();
        rec.streamline = Some(crate::runtimes::SL_SKIPPED.to_string());
        rec.write(&folder).unwrap();
        assert_eq!(
            rebuild_reason(&now, &folder, &prof, &mods_of(&prof), true, true, none),
            Some(RebuildReason::Streamline),
            "the runtime to try again first"
        );
        assert_eq!(
            rebuild_reason(&now, &folder, &prof, &mods_of(&prof), true, false, none),
            Some(RebuildReason::Shaders),
            "not due"
        );
        // (the routine a play runs: a whole update, with the runtime and the profile the preparation reads; Windows
        // alone wants Streamline)
        if cfg!(windows) {
            p.streamline = true;
            p.upscalers = vec![Upscaler::Dlss];
            p.file.set_license("streamline", crate::runtimes::SL_PIN);
            rec.stamp = Some(stamp(&prof, &p, "b1"));
            rec.write(&folder).unwrap();
            let runtimes = d.join("builder-cache");
            let env = |k: &str| (k == "LONGSHOT_CACHE").then(|| runtimes.to_string_lossy().into_owned());
            let mut built_for = Vec::new();
            let mut build = |o: &BuildOptions, why: RebuildReason| {
                built_for.push((why, o.shaders_only, o.streamline, o.profile.clone()));
                Ok(())
            };
            let r = ensure_built(&d, &prof, &p, "b1", None, &env, &mut |_, _| {}, &mut build);
            assert_eq!(r, Ok(Some(RebuildReason::Streamline)));
            let absolute = std::path::absolute(&prof).unwrap();
            assert_eq!(built_for, [(RebuildReason::Streamline, false, true, Some(absolute))]);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_update_s_options_are_the_profile_s_and_its_stamp() {
        let d = scratch("play-options");
        let prof = d.join("players/ann");
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(prof.join("g.nup"), b"nup").unwrap();
        let mut p = Profile::new("g.nup".into());
        p.upscalers = vec![Upscaler::Fsr4];
        let o = options(&d, &prof, &p, "b1").unwrap();
        assert_eq!(
            o.game,
            GameSource::Nup(std::path::absolute(prof.join("g.nup")).unwrap()),
            "relative: the profile's"
        );
        assert_eq!(o.out, crate::layout::game_folder(&d.join("builds/default")));
        assert_eq!((o.upscalers.as_slice(), o.update), (&[Upscaler::Fsr4][..], false));
        assert_eq!(o.profile, Some(std::path::absolute(&prof).unwrap()), "the profile's mods");
        assert_eq!(o.stamp, Some(stamp(&prof, &p, "b1")));
        // (built before: an update of it, a record's older keys (a user folder, a launcher) ignored)
        let folder = game_folder(&d, &PlayedGame::default(), None);
        std::fs::create_dir_all(&folder).unwrap();
        let rec = Record::new("v1", &GameSource::Nup(prof.join("g.nup")), &[]);
        rec.write(&folder).unwrap();
        let o = options(&d, &prof, &p, "b1").unwrap();
        assert!(o.update);
        assert_eq!(o.upscalers, [Upscaler::Fsr4], "the profile's, not the record's");
        assert_eq!(o.profile, Some(std::path::absolute(&prof).unwrap()), "the profile's, not a record's");
        // (no copy: said)
        p.game = None;
        assert_eq!(options(&d, &prof, &p, "b1").unwrap_err().code(), "profile_unreadable");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_dump_s_stamp_is_what_it_was_when_each_file_was_opened_for_it() {
        let dump = scratch("stamp-same");
        std::fs::create_dir_all(dump.join("exefs")).unwrap();
        std::fs::create_dir_all(dump.join("romfs/scene")).unwrap();
        std::fs::write(dump.join("exefs/main"), b"main").unwrap();
        std::fs::write(dump.join("romfs/scene/object"), b"old").unwrap();
        std::fs::write(dump.join("romfs/top"), b"t").unwrap();
        let one = |p: &Path| {
            let m = std::fs::metadata(p).unwrap();
            let t = m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            format!("{} {t}", m.len())
        };
        let mut key = build_base::key::Key::new();
        key.text("exefs/main", &one(&dump.join("exefs/main")));
        for path in build_base::fsx::files_under(&dump.join("romfs")).unwrap() {
            key.part("path", path.as_os_str().as_encoded_bytes())
                .text("metadata", &one(&dump.join("romfs").join(path)));
        }
        assert_eq!(game_stamp(&dump), key.hex());
    }

    #[test]
    fn nested_romfs_edits_invalidate_the_build() {
        let dump = scratch("nested-romfs");
        std::fs::create_dir_all(dump.join("exefs")).unwrap();
        std::fs::create_dir_all(dump.join("romfs/scene")).unwrap();
        std::fs::write(dump.join("exefs/main"), b"main").unwrap();
        let file = dump.join("romfs/scene/object");
        std::fs::write(&file, b"old").unwrap();
        let before = game_stamp(&dump);
        assert!(!before.is_empty());
        std::fs::write(file, b"updated").unwrap();
        assert_ne!(before, game_stamp(&dump));
    }

    #[cfg(unix)]
    #[test]
    fn linked_save_is_reported_without_publishing_a_partial_copy() {
        let root = scratch("linked-save-import");
        let old = root.join("old");
        let profile = root.join("profile");
        std::fs::create_dir_all(old.join("save")).unwrap();
        let link = old.join("save/progress.sav");
        std::os::unix::fs::symlink("missing", &link).unwrap();
        let error = carry_saves(&profile, std::slice::from_ref(&old)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(!saves(&profile).exists());
        assert!(link.is_symlink());
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, b"progress").unwrap();
        assert_eq!(carry_saves(&profile, std::slice::from_ref(&old)).unwrap(), Some(old));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_import_keeps_source_and_can_retry() {
        let root = scratch("failed-save-import");
        let old = root.join("old");
        let profile = root.join("profile");
        std::fs::create_dir_all(old.join("save")).unwrap();
        std::fs::write(old.join("save/test"), b"fixture").unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(saves(&profile), b"obstruction").unwrap();
        assert!(carry_saves(&profile, std::slice::from_ref(&old)).is_err());
        assert_eq!(std::fs::read(old.join("save/test")).unwrap(), b"fixture");
        std::fs::remove_file(saves(&profile)).unwrap();
        assert_eq!(carry_saves(&profile, std::slice::from_ref(&old)).unwrap(), Some(old));
        assert_eq!(std::fs::read(saves(&profile).join("save/test")).unwrap(), b"fixture");
    }

    #[test]
    fn an_earlier_place_under_a_file_has_no_saves() {
        // (a version folder's Longshot, the program itself on Linux: its old Longshot/user is no folder)
        let d = scratch("play-saves-file");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Longshot"), b"the program").unwrap();
        let profile = d.join("profile");
        assert_eq!(carry_saves(&profile, &earlier_saves(&d, |_| None)).unwrap(), None);
    }

    #[test]
    fn earlier_saves_are_copied_into_an_empty_profile_once_and_kept() {
        let d = scratch("play-saves");
        let (old, appdata, profile) = (d.join("game/user"), d.join("appdata/Longshot"), d.join("profile"));
        // (none anywhere: nothing)
        assert_eq!(carry_saves(&profile, &[old.clone(), appdata.clone()]).unwrap(), None);
        std::fs::create_dir_all(old.join("save/0000")).unwrap();
        std::fs::create_dir_all(old.join("save-work/0000")).unwrap();
        std::fs::create_dir_all(old.join("recordings")).unwrap();
        std::fs::create_dir_all(appdata.join("save/1111")).unwrap();
        std::fs::write(old.join("save/0000/file"), b"slot").unwrap();
        std::fs::write(old.join("mouse_sens.txt"), b"1.5").unwrap();
        std::fs::write(old.join("longshot_options.ini"), b"dlss=1\n").unwrap();
        // (the first place that has a save: copied, the original kept, the journal of a cut write left)
        assert_eq!(carry_saves(&profile, &[old.clone(), appdata.clone()]).unwrap(), Some(old.clone()));
        let to = saves(&profile);
        assert_eq!(std::fs::read(to.join("save/0000/file")).unwrap(), b"slot");
        assert_eq!(std::fs::read(settings_old(&profile)).unwrap(), b"dlss=1\n", "the settings: for the game to read");
        assert!(!settings(&profile).exists(), "the game writes settings.toml");
        // (the saves alone in saves/: the rest stays in the user folder the game keeps)
        let mut names: Vec<_> = std::fs::read_dir(&to).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["save"]);
        assert!(!to.join("save/1111").exists());
        assert!(old.join("save/0000/file").is_file(), "kept where it was");
        assert!(!profile.join(".saves-copying").exists());
        // (once: the profile has saves now)
        std::fs::write(old.join("save/0000/file"), b"newer").unwrap();
        assert_eq!(carry_saves(&profile, std::slice::from_ref(&old)).unwrap(), None);
        assert_eq!(std::fs::read(to.join("save/0000/file")).unwrap(), b"slot");
        // (the profile is the per-user place itself (RecompLauncher's {config}/Longshot on Windows): its own save/
        // copied into its saves/)
        let own = d.join("own");
        std::fs::create_dir_all(own.join("save/2222")).unwrap();
        assert_eq!(carry_saves(&own, std::slice::from_ref(&own)).unwrap(), Some(own.clone()));
        assert!(saves(&own).join("save/2222").is_dir() && own.join("save/2222").is_dir());
        // (a profile with settings of its own keeps them)
        let kept = d.join("kept");
        std::fs::create_dir_all(kept.join(launcher_profile::SETTINGS_DIR)).unwrap();
        std::fs::write(settings(&kept), b"dlss=4\n").unwrap();
        assert_eq!(carry_saves(&kept, std::slice::from_ref(&old)).unwrap(), Some(old.clone()));
        assert_eq!(std::fs::read(settings(&kept)).unwrap(), b"dlss=4\n");
        assert!(!settings_old(&kept).exists(), "no old file beside a profile's own settings");
        // (the places looked in)
        let env = |k: &str| match k {
            "HOME" => Some("/home/p".to_string()),
            "APPDATA" => Some("C:\\A".to_string()),
            _ => None,
        };
        let places = earlier_saves(Path::new("/v"), env);
        // (after the install's own, the saves of RecompLauncher's earlier profile, {config}/Longshot: its saves/ holds save/)
        let config = if cfg!(windows) {
            Path::new("C:\\A").join("Longshot").join("saves")
        } else {
            PathBuf::from("/home/p/.config/Longshot/saves")
        };
        assert_eq!(places[3], config);
        assert_eq!(
            places[..3],
            [PathBuf::from("/v/Longshot/user"), "/v/game/user".into(), "/v/builds/default/user".into()]
        );
        let last =
            if cfg!(windows) { Path::new("C:\\A").join("Longshot") } else { "/home/p/.local/share/longshot".into() };
        assert_eq!(places[4], last);
        // (on Linux {config} is $XDG_CONFIG_HOME when absolute)
        if !cfg!(windows) {
            let xdg = |k: &str| match k {
                "HOME" => Some("/home/p".to_string()),
                "XDG_CONFIG_HOME" => Some("/c".to_string()),
                _ => None,
            };
            assert_eq!(earlier_saves(Path::new("/v"), xdg)[3], PathBuf::from("/c/Longshot/saves"));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_former_launcher_profile_is_imported_into_empty_folders_with_its_mod_data_and_settings() {
        let d = scratch("play-saves-former");
        let (former, profile) = (d.join("config/Longshot"), d.join("profile"));
        std::fs::create_dir_all(former.join("saves/save/0000")).unwrap();
        std::fs::write(former.join("saves/save/0000/file"), b"slot").unwrap();
        std::fs::create_dir_all(former.join("saves/modstore")).unwrap();
        std::fs::write(former.join("saves/modstore/storage.save"), b"mod").unwrap();
        std::fs::create_dir_all(former.join("settings")).unwrap();
        std::fs::write(settings(&former), b"x=1\n").unwrap();
        // (a start that saved nothing: prepare_profile made the empty folders)
        prepare_profile(&profile).unwrap();
        assert!(nonempty_dir(&saves(&profile)).unwrap());
        let from = [former.join("saves")];
        assert_eq!(carry_saves(&profile, &from).unwrap(), Some(former.join("saves")));
        assert_eq!(std::fs::read(saves(&profile).join("save/0000/file")).unwrap(), b"slot");
        assert_eq!(std::fs::read(saves(&profile).join("modstore/storage.save")).unwrap(), b"mod");
        assert_eq!(std::fs::read(settings(&profile)).unwrap(), b"x=1\n");
        assert!(saves(&profile).join("save-work").is_dir());
        assert!(former.join("saves/save/0000/file").is_file(), "kept where it was");
        // (the profile has saves now: the former one is not read again)
        assert_eq!(carry_saves(&profile, &from).unwrap(), None);
        // (a source whose save lock is held is left for the next start)
        let other = d.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let held = SaveLock::take(&former).unwrap().unwrap();
        let busy = carry_saves(&other, &from).unwrap_err();
        assert_eq!(busy.kind(), std::io::ErrorKind::WouldBlock);
        assert!(!saves(&other).exists());
        drop(held);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_installs_own_earlier_saves_come_before_the_launcher_s() {
        let env = |k: &str| match k {
            "HOME" => Some("/home/p".to_string()),
            "APPDATA" if cfg!(windows) => Some("C:\\Users\\p\\AppData\\Roaming".to_string()),
            _ => None,
        };
        let places = earlier_saves(Path::new("/v"), env);
        let own = places.iter().position(|p| p == Path::new("/v/game/user")).unwrap();
        let launcher = places.iter().position(|p| p.ends_with("Longshot/saves")).unwrap();
        assert!(own < launcher);
        // (a relative APPDATA or none is no place)
        let rel = earlier_saves(Path::new("/v"), |k| (k == "APPDATA").then(|| "rel".to_string()));
        assert!(!rel.iter().any(|p| p.ends_with("Longshot/saves") || p.ends_with("Longshot\\saves")));
    }

    /// A host that records what it was asked, the game's statuses given in turn.
    #[derive(Default)]
    struct Fake {
        statuses: Vec<(i32, Restart)>,
        /// The pack each start asks its next start to play (`restart`'s `pack`), given in turn with the statuses.
        packs: Vec<Option<PathBuf>>,
        /// Switches refused by [`Host::check_switch`].
        refuse_switch: bool,
        logs: Vec<String>,
        updates: Vec<RebuildReason>,
        starts: Vec<(Vec<String>, PathBuf)>,
        again: Vec<bool>,
        /// At each start: whether the profile's saves were held (another take of their lock refused).
        saves_held: Vec<bool>,
        fail_update: bool,
        too_many: bool,
        /// How long a start waits for the saves: the product's ([`build_base::lock::SAVE_WAIT`]) when None.
        save_wait: Option<std::time::Duration>,
    }

    impl Host for Fake {
        fn log(&mut self, text: &str) {
            self.logs.push(text.to_string());
        }
        fn update(&mut self, o: &BuildOptions, why: RebuildReason) -> std::result::Result<(), Stopped> {
            self.updates.push(why);
            if self.fail_update {
                return Err(Stopped::new("link_failed", "stopped".into()));
            }
            // (as a build: the game and its record, stamped)
            std::fs::create_dir_all(&o.out).unwrap();
            std::fs::write(game_program(&o.out), b"game").unwrap();
            let mut rec = Record::new("v1", &o.game, &o.upscalers);
            rec.stamp = o.stamp.clone();
            rec.write(&o.out).unwrap();
            Ok(())
        }
        fn play_anyway(&mut self, _: &str) -> bool {
            true
        }
        fn start(&mut self, _: &Path, args: &[String], profile: &Path, again: bool) -> std::io::Result<Started> {
            self.starts.push((args.to_vec(), profile.to_path_buf()));
            self.again.push(again);
            self.saves_held.push(SaveLock::take(profile).unwrap().is_none());
            let (status, restart) = if self.statuses.is_empty() { (0, Restart::No) } else { self.statuses.remove(0) };
            let pack = if self.packs.is_empty() { None } else { self.packs.remove(0) };
            Ok(Started { status, restart, pack })
        }
        fn check_switch(&mut self, _: &Path) -> std::result::Result<(), String> {
            if self.refuse_switch { Err("does not fit".into()) } else { Ok(()) }
        }
        fn too_many_restarts(&mut self) {
            self.too_many = true;
        }
        fn save_wait(&self) -> std::time::Duration {
            self.save_wait.unwrap_or(build_base::lock::SAVE_WAIT)
        }
    }

    fn fake(statuses: &[(i32, Restart)]) -> Fake {
        Fake { statuses: statuses.to_vec(), ..Fake::default() }
    }

    /// A version folder with a profile and one installed pack of it (`local.story`): the version, the profile, the
    /// pack's folder and the profile's settings.
    fn with_pack(name: &str) -> (PathBuf, PathBuf, PathBuf, Profile) {
        let d = scratch(name);
        let prof = d.join(PROFILE);
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(d.join("g.nup"), b"nup").unwrap();
        let p = Profile::new(d.join("g.nup"));
        p.write(&prof).unwrap();
        let pack = prof.join("modpacks").join("local.story");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("modpack.json"), br#"{"v":1,"name":"Story"}"#).unwrap();
        (d, prof, pack, p)
    }

    #[test]
    fn a_restart_into_a_pack_plays_it_and_one_into_the_profile_comes_back() {
        let (d, prof, pack, p) = with_pack("play-pack-switch");
        let mut h = fake(&[(0, Restart::Start), (0, Restart::Start), (0, Restart::No)]);
        h.packs = vec![Some(pack.clone()), Some(prof.clone()), None];
        let r = play(&d, &prof, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!(r, Played::Exited(0));
        let played: Vec<_> = h.starts.iter().map(|(_, at)| at.clone()).collect();
        assert_eq!(played, [prof.clone(), pack.clone(), prof.clone()]);
        assert_eq!(h.saves_held, [true, true, true], "each start's own saves held");
        assert!(pack.join("modstore").is_dir() && saves(&pack).join("save").is_dir(), "the pack's folders made");
        assert!(h.logs.iter().any(|l| l.contains("switches to")), "{:?}", h.logs);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_switch_into_the_players_own_profile_brings_their_earlier_saves_in_first() {
        // (BeanBot 8387 F41: a play started in a pack, its saves never brought into the player's own profile, switches
        // to that profile: the earlier saves are copied in before it starts, as a play of it does)
        let (d, prof, pack, p) = with_pack("play-switch-saves");
        std::fs::create_dir_all(d.join("game/user/save/0000")).unwrap();
        std::fs::write(d.join("game/user/save/0000/file"), b"slot").unwrap();
        let mut h = fake(&[(0, Restart::Start), (0, Restart::No)]);
        h.packs = vec![Some(prof.clone()), None];
        assert_eq!(play(&d, &pack, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {}), Played::Exited(0));
        assert_eq!(h.starts.iter().map(|(_, at)| at.clone()).collect::<Vec<_>>(), [pack.clone(), prof.clone()]);
        assert_eq!(std::fs::read(saves(&prof).join("save/0000/file")).unwrap(), b"slot");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_switch_that_is_refused_or_whose_build_stops_starts_the_profile_played_again() {
        // (refused by the check: the same profile again, said)
        let (d, prof, pack, p) = with_pack("play-pack-refused");
        let mut h = fake(&[(0, Restart::Start), (0, Restart::No)]);
        h.packs = vec![Some(pack.clone()), None];
        h.refuse_switch = true;
        assert_eq!(play(&d, &prof, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {}), Played::Exited(0));
        assert_eq!(h.starts.iter().map(|(_, at)| at.clone()).collect::<Vec<_>>(), [prof.clone(), prof.clone()]);
        assert!(h.logs.iter().any(|l| l.contains("can't switch") && l.contains("does not fit")), "{:?}", h.logs);
        // (its build stopped: the profile played before, started again without a build)
        let mut h = fake(&[(0, Restart::Build), (0, Restart::No)]);
        h.packs = vec![Some(pack.clone()), None];
        // (the profile's game built by the start above; the pack's, with code of its own, never: its first build, stopped)
        pack_with_code(&pack, "exefs/E0.ips");
        h.fail_update = true;
        assert_eq!(play(&d, &prof, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {}), Played::Exited(0));
        assert_eq!(h.starts.iter().map(|(_, at)| at.clone()).collect::<Vec<_>>(), [prof.clone(), prof.clone()]);
        assert!(!h.updates.is_empty(), "the switch's build, stopped");
        assert!(h.logs.iter().any(|l| l.contains("starts again as it was")), "{:?}", h.logs);
        // (#3893 review 8598: the build the profile left asked for is not the pack's: a switch never forces one)
        assert!(!h.updates.contains(&RebuildReason::GameRequested), "{:?}", h.updates);
        // (its saves held by another program: the profile played before, started again)
        let busy = SaveLock::take(&pack).unwrap().expect("free");
        let mut h = Fake {
            save_wait: Some(std::time::Duration::from_millis(200)),
            ..fake(&[(0, Restart::Start), (0, Restart::No)])
        };
        h.packs = vec![Some(pack.clone()), None];
        assert_eq!(play(&d, &prof, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {}), Played::Exited(0));
        assert_eq!(h.starts.iter().map(|(_, at)| at.clone()).collect::<Vec<_>>(), [prof.clone(), prof.clone()]);
        assert!(h.logs.iter().any(|l| l.contains("starts again as it was")), "{:?}", h.logs);
        drop(busy);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_game_runs_with_the_saves_held_and_waits_for_an_edit_of_them() {
        // (MagicBeanDev/LongshotLauncher#366: the launcher edits a save under the same lock, so no edit replaces a save
        // under a running game, even one started without the launcher)
        let d = scratch("play-save-lock");
        let prof = d.join(PROFILE);
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(d.join("g.nup"), b"nup").unwrap();
        let p = Profile::new(d.join("g.nup"));
        p.write(&prof).unwrap();
        // (held at each start, a restart's too, and let go once the game has ended)
        let mut h = fake(&[(0, Restart::Start), (0, Restart::No)]);
        let r = play(&d, &prof, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!((r, h.saves_held.as_slice()), (Played::Exited(0), &[true, true][..]));
        assert!(SaveLock::take(&prof).unwrap().is_some(), "let go after the game");
        // (an edit holding them as the game is to start: waited for, then the game starts with them held)
        let edit = SaveLock::take(&prof).unwrap().expect("free");
        let let_go = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(edit);
        });
        let mut h = fake(&[]);
        let r = play(&d, &prof, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {});
        let_go.join().unwrap();
        assert_eq!((r, h.saves_held.as_slice()), (Played::Exited(0), &[true][..]));
        // (an edit that never lets go: the game is not started, and the player is told why. Waited out in less than
        // the product's wait)
        let edit = SaveLock::take(&prof).unwrap().expect("free");
        let mut h = Fake { save_wait: Some(std::time::Duration::from_millis(500)), ..fake(&[]) };
        let r = play(&d, &prof, &p, "b1", &[], &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!((r, h.starts.len()), (Played::SavesBusy(saves_busy(&prof)), 0));
        drop(edit);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_profile_s_folders_are_made_and_one_that_cannot_be_used_is_said() {
        let d = scratch("play-prepare");
        let prof = d.join("p");
        prepare_profile(&prof).unwrap();
        for f in ["saves/save", "saves/save-work", "mods"] {
            assert!(prof.join(f).is_dir(), "{f}");
        }
        assert!(!prof.join("mods/.longshot-write-test").exists(), "the probe is gone");
        // (a file where a folder goes: said, with the folder)
        let bad = d.join("r");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("mods"), b"a file").unwrap();
        let text = prepare_profile(&bad).unwrap_err();
        assert!(text.contains(&bad.join("mods").display().to_string()) && text.contains("can't write"), "{text}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn restart_now_starts_the_game_again_without_a_build_as_often_as_asked() {
        // (main's #2884, Windows' Restart now when the builder started the game: here the game asks over its channel on
        // every platform, host/hos_close.c. Started again with the same arguments and the profile, never built, never
        // counted against MAX_RESTARTS)
        let d = scratch("play-restart-now");
        let prof = d.join(PROFILE);
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(d.join("g.nup"), b"nup").unwrap();
        let p = Profile::new(d.join("g.nup"));
        p.write(&prof).unwrap();
        let args = vec!["--fullscreen".to_string()];
        let mut h = fake(&[]);
        play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |_, _| {});
        let mut asks = vec![(0, Restart::Start); MAX_RESTARTS as usize + 2];
        asks.push((5, Restart::No));
        let mut h = fake(&asks);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!((r, h.starts.len(), h.updates.len()), (Played::Exited(5), MAX_RESTARTS as usize + 3, 0));
        assert!(h.starts.iter().all(|(a, pr)| *a == args && *pr == prof) && !h.too_many);
        // (a build asked, then Restart now: built once, as asked)
        let mut h = fake(&[(0, Restart::Build), (0, Restart::Start), (0, Restart::No)]);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!(
            (r, h.starts.len(), h.updates.as_slice()),
            (Played::Exited(0), 3, &[RebuildReason::GameRequested][..])
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn play_updates_only_when_needed_and_builds_again_when_the_game_asks() {
        let d = scratch("play-loop");
        let prof = d.join(PROFILE);
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(d.join("g.nup"), b"nup").unwrap();
        let p = Profile::new(d.join("g.nup"));
        p.write(&prof).unwrap();
        let args = vec!["--fullscreen".to_string()];
        let mut said = vec![];
        // (the first: built, then started, with the profile's saves as its user folder, made)
        let mut h = fake(&[]);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |s, _| said.push(s));
        assert_eq!((r, h.updates.as_slice(), h.starts.len()), (Played::Exited(0), &[RebuildReason::NotBuilt][..], 1));
        let game_args = vec!["--fullscreen".to_string()];
        assert_eq!(h.starts[0], (game_args.clone(), prof.clone()));
        assert!(saves(&prof).is_dir());
        // (again: up to date, started at once)
        let mut h = fake(&[(3, Restart::No)]);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |s, _| said.push(s));
        assert_eq!((r, h.updates.len()), (Played::Exited(3), 0), "its status, nothing built");
        // (the game asks for a build twice: built and started again with the same arguments each time)
        let mut h = fake(&[(0, Restart::Build), (0, Restart::Build), (0, Restart::No)]);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |s, _| said.push(s));
        assert_eq!(r, Played::Exited(0));
        assert_eq!(h.updates, [RebuildReason::GameRequested, RebuildReason::GameRequested]);
        assert!(h.starts.iter().all(|(a, _)| *a == game_args) && h.starts.len() == 3);
        assert!(!h.too_many);
        // (a restart without a build: started again, nothing built, and the builds' count starts again)
        let mut h = fake(&[(0, Restart::Start), (0, Restart::Start), (0, Restart::No)]);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |s, _| said.push(s));
        assert_eq!((r, h.updates.len(), h.starts.len()), (Played::Exited(0), 0, 3));
        assert_eq!(
            h.again,
            [false, true, true],
            "a restart's start leaves the one-off switches (Safe start, --set) out"
        );
        let mut builds = [(0, Restart::Build); 6];
        builds[3].1 = Restart::Start;
        let mut h = fake(&builds);
        play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!((h.updates.len(), h.too_many), (5, false), "three builds, a start, two builds, then the end");
        // (the guard: three in a row, then the game's status is the end)
        let mut h = fake(&[(0, Restart::Build); 10]);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |s, _| said.push(s));
        assert_eq!(r, Played::Exited(0));
        assert_eq!(h.updates.len() as u32, MAX_RESTARTS);
        assert_eq!(h.starts.len() as u32, MAX_RESTARTS + 1);
        assert!(h.too_many);
        assert_eq!(said[..2], [Some(RebuildReason::NotBuilt), None]);
        // (a game that asked and then crashed is not started again)
        let mut h = fake(&[(139, Restart::Build)]);
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!((r, h.starts.len(), h.updates.len()), (Played::Exited(139), 1, 0));
        // (the profile's folders are made before the game starts: its saves, mods and settings' folder)
        assert!(
            saves(&prof).join("save").is_dir() && saves(&prof).join("save-work").is_dir() && prof.join("mods").is_dir()
        );
        // (a user folder of the player's own: passed on as it is, the profile's saves made all the same: the game
        // takes them from the profile alone)
        let mut h = fake(&[]);
        let own = vec!["--user".to_string(), "/mine".into()];
        std::fs::remove_dir_all(saves(&prof)).unwrap();
        play(&d, &prof, &p, "b1", &own, &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!(h.starts[0].0, own);
        assert!(saves(&prof).is_dir());
        // (an update that stops: the game there is played; none there, the error)
        let mut h = fake(&[]);
        h.fail_update = true;
        let mut newer = p.clone();
        newer.upscalers = vec![Upscaler::Fsr4];
        let r = play(&d, &prof, &newer, "b1", &args, &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!((r, h.starts.len()), (Played::Exited(0), 1), "the game it had");
        std::fs::remove_dir_all(game_folder(&d, &PlayedGame::default(), None)).unwrap();
        let mut h = fake(&[]);
        h.fail_update = true;
        let r = play(&d, &prof, &p, "b1", &args, &no_prepare, &mut h, &mut |_, _| {});
        assert_eq!((r, h.starts.len()), (Played::UpdateFailed("stopped".into()), 0));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
