//! The games Longshot runs: a package each (`games/<id>/game.toml`, its keys in `games/README.md`), and which one a game
//! is. The builder asks at a build and at a start ([`support`], [`for_build`]); the running game is told once
//! ([`set_running`]) and asks for its own ([`running`]).

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::{LazyLock, OnceLock};

// (`FILES`: every folder's here with a game.toml, the default one first)
include!(concat!(env!("OUT_DIR"), "/packages.rs"));

/// A step of the builder's finish that reads the game's files, or serves them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// Every shader program of the game, for the first start's precompile.
    ShaderList,
    /// The pipeline lists a release ships.
    Pipelines,
}

/// The game's picture for its Steam tile: a movie of its RomFS, a keyframe of it (from 0), and the first row of the
/// 1920x620 band taken from that 1920x1080 frame.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Banner {
    /// The movie's path.
    pub movie: String,
    /// The frame.
    pub frame: u32,
    /// The band's first row.
    pub top: i32,
}

/// Something a game's RomFS must hold: any one of the names.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Need {
    /// A file.
    File(Vec<String>),
    /// A folder.
    Folder(Vec<String>),
}

impl Need {
    /// Its names.
    #[must_use]
    pub fn names(&self) -> &[String] {
        match self {
            Need::File(n) | Need::Folder(n) => n,
        }
    }
}

fn pipelines() -> Vec<Step> {
    vec![Step::Pipelines]
}

/// What is a game's alone: no other game has it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Own {
    /// System mods, by id: the folders of its `mods/`, not a key of its file.
    #[serde(skip)]
    pub mods: Vec<String>,
    /// Settings, each `<mod's id>:<setting's id>`.
    #[serde(default)]
    pub settings: Vec<String>,
    /// Tabs and pages of the Insert menu (game/mods/menu/src/layout.ts).
    #[serde(default)]
    pub pages: Vec<String>,
}

/// A game's package.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Game {
    /// Its folder's name.
    pub id: String,
    /// The game's name.
    pub name: String,
    /// The one whose mods, settings and texts the tree's are, which a tool or a test takes when no game runs. One package is.
    #[serde(default)]
    pub default: bool,
    /// The program id in its `main.npdm`, 16 lower-case hex digits.
    pub title: String,
    /// The builds it is made for: `main`'s build ids, 40 lower-case hex digits (32 when the rest is zeros).
    pub builds: Vec<String>,
    /// Each build's version as the console shows it (`1.2.0`), in the order of `builds`: what a player with another one is
    /// told to use.
    #[serde(default)]
    pub versions: Vec<String>,
    /// Each build's update number as a dump has it (0 the game with no update, then 65536 more each), in the same order: tells
    /// a newer dump from an older one that does not say its version.
    #[serde(default)]
    pub updates: Vec<u32>,
    /// How a whole dump's size tells it from a damaged one, as a player with a damaged one reads it.
    pub dump_size: Option<String>,
    /// The finish steps its files have what it takes for: `pipelines`, which every game has, when it says none.
    #[serde(default = "pipelines")]
    pub finish: Vec<Step>,
    /// The picture of its Steam tile, when it has one.
    pub banner: Option<Banner>,
    /// What its RomFS must hold.
    #[serde(default)]
    pub needs: Vec<Need>,
    /// What is its alone.
    #[serde(default)]
    pub own: Own,
    /// Names of its own for settings of every game's system mods, each by `<mod's id>:<setting's id>`: what a button does in it.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Switches it needs another value of, under the player's.
    #[serde(default)]
    pub switches: BTreeMap<String, String>,
    /// Its shader programs the renderer has a role for (its `shaders.txt`): the lines without their comments, `;` between
    /// them. Read by the renderer (gpu/vk/game_shaders.h).
    #[serde(skip)]
    pub shaders: String,
}

impl Game {
    /// Whether a package is made for it: not the base alone ([`generic`]), which the menu and the builder say.
    #[must_use]
    pub fn supported(&self) -> bool {
        !self.builds.is_empty()
    }

    /// Whether the builder's finish runs `step` for it.
    #[must_use]
    pub fn does(&self, step: Step) -> bool {
        self.finish.contains(&step)
    }

    /// Whether the system mod `id` is for this game: not another game's own.
    #[must_use]
    pub fn takes_mod(&self, id: &str) -> bool {
        self.others().all(|g| !g.own.mods.iter().any(|m| m == id))
    }

    /// Whether the system mod `id`'s setting `key` is for this game: its own, or no other game's.
    #[must_use]
    pub fn takes_setting(&self, id: &str, key: &str) -> bool {
        let owns = |g: &Self| g.own.settings.iter().any(|s| s.split_once(':') == Some((id, key)));
        owns(self) || !self.others().any(owns)
    }

    /// The Insert menu's tabs, pages and settings it has not, by their keys: another game's own, and not its own too.
    pub fn absent(&self) -> impl Iterator<Item = &'static str> + '_ {
        let others = || self.others().map(|g| &g.own);
        let settings = others().flat_map(|o| &o.settings).filter(|s| !self.own.settings.contains(s));
        let pages = others().flat_map(|o| &o.pages).filter(|p| !self.own.pages.contains(p));
        settings.filter_map(|s| s.split_once(':').map(|(_, key)| key)).chain(pages.map(String::as_str))
    }

    /// The name the system mod `id`'s setting `key` has in this game: its own for it, else `label`, the setting's.
    #[must_use]
    pub fn name_of(&self, id: &str, key: &str, label: &str) -> String {
        self.names.get(&format!("{id}:{key}")).map_or(label, String::as_str).to_owned()
    }

    fn others(&self) -> impl Iterator<Item = &'static Game> + '_ {
        games().iter().filter(|g| g.id != self.id)
    }
}

static GAMES: LazyLock<Vec<Game>> = LazyLock::new(|| {
    // (the files are this crate's own, compiled in: its tests read each)
    FILES
        .iter()
        .map(|(id, text, mods, shaders)| {
            let mut game: Game = toml::from_str(text).unwrap_or_else(|e| panic!("games/{id}/game.toml: {e}"));
            game.own.mods = mods.iter().map(|&m| m.to_owned()).collect();
            let lines = shaders.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty());
            game.shaders = lines.collect::<Vec<_>>().join(";");
            game
        })
        .collect()
});

/// Every package.
#[must_use]
pub fn games() -> &'static [Game] {
    &GAMES
}

/// The base alone: what a game with no package runs with.
#[must_use]
pub fn generic() -> &'static Game {
    static GENERIC: LazyLock<Game> = LazyLock::new(|| Game {
        id: "generic".into(),
        name: "a game with no package".into(),
        default: false,
        title: String::new(),
        builds: Vec::new(),
        versions: Vec::new(),
        updates: Vec::new(),
        dump_size: None,
        finish: pipelines(),
        banner: None,
        needs: Vec::new(),
        own: Own::default(),
        names: BTreeMap::new(),
        switches: BTreeMap::new(),
        shaders: String::new(),
    });
    &GENERIC
}

/// The package made up for the tests (`games/tests/sample`): a second game, which is none. Not one of [`games`], so nothing that
/// looks for a package finds it.
#[cfg(any(test, feature = "sample"))]
#[must_use]
pub fn sample() -> &'static Game {
    static SAMPLE: LazyLock<Game> = LazyLock::new(|| {
        toml::from_str(include_str!("../tests/sample/game.toml"))
            .unwrap_or_else(|e| panic!("games/tests/sample/game.toml: {e}"))
    });
    &SAMPLE
}

/// Whether `a` and `b` are one build's id: either may be cut short (8 digits or more) or have the id field's zeros after
/// it.
fn same_build(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_end_matches('0').to_ascii_lowercase(), b.trim_end_matches('0').to_ascii_lowercase());
    a.len().min(b.len()) >= 7 && (a.starts_with(&b) || b.starts_with(&a))
}

/// The package made for the build `id`.
#[must_use]
pub fn for_build(id: &str) -> Option<&'static Game> {
    games().iter().find(|g| g.builds.iter().any(|b| same_build(b, id)))
}

/// The package of the game whose program id is `title`, whatever its build.
#[must_use]
pub fn by_title(title: u64) -> Option<&'static Game> {
    let title = format!("{title:016x}");
    games().iter().find(|g| g.title == title)
}

/// What Longshot has for a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// A package made for this build.
    Made(&'static Game),
    /// A package, made for other builds of the same game.
    OtherBuild(&'static Game),
    /// A game with no package: the base alone.
    Generic,
    /// Not known: a build no package is made for, of a dump that does not say which game it is.
    Unknown,
}

/// What Longshot has for the game whose `main` has the build id `build`, and whose `main.npdm` the program id `title`
/// (`None`: it could not be read).
#[must_use]
pub fn support(build: &str, title: Option<u64>) -> Support {
    if let Some(g) = for_build(build) {
        return Support::Made(g);
    }
    let Some(title) = title else { return Support::Unknown };
    by_title(title).map_or(Support::Generic, Support::OtherBuild)
}

/// The program id a `main.npdm` holds: its ACI0's, at the offset its header gives.
#[must_use]
pub fn title_of_npdm(npdm: &[u8]) -> Option<u64> {
    let at = |o: usize, n: usize| npdm.get(o..o.checked_add(n)?);
    if at(0, 4)? != b"META" {
        return None;
    }
    let aci0 = u32::from_le_bytes(at(0x70, 4)?.try_into().ok()?) as usize;
    if at(aci0, 4)? != b"ACI0" {
        return None;
    }
    Some(u64::from_le_bytes(at(aci0.checked_add(0x10)?, 8)?.try_into().ok()?))
}

/// The note in a game folder's `data/`: the build id of its game's `main`, which names its package.
pub const NOTE: &str = "longshot_game.txt";

static RUNNING: OnceLock<&'static Game> = OnceLock::new();

/// The running game, by its `main`'s build id: said once, at the game side's start. A second call is left out.
pub fn set_running(build: &str) -> &'static Game {
    RUNNING.get_or_init(|| for_build(build).unwrap_or_else(generic))
}

/// The running game's package. Before [`set_running`] (a tool, a test): the default one.
#[must_use]
pub fn running() -> &'static Game {
    RUNNING.get().copied().unwrap_or_else(|| &games()[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    }

    #[test]
    fn every_folder_is_a_package_by_its_name() {
        let mut folders: Vec<String> = std::fs::read_dir(root())
            .unwrap()
            .filter_map(|e| Some(e.unwrap()).filter(|e| e.path().join("game.toml").is_file()))
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        folders.sort();
        let mut ids: Vec<String> = games().iter().map(|g| g.id.clone()).collect();
        ids.sort();
        assert_eq!(folders, ids);
        assert!(games()[0].default && games()[1..].iter().all(|g| !g.default), "the default one is the first");
        for g in games() {
            assert_eq!(
                (g.versions.len(), g.updates.len()),
                (g.builds.len(), g.builds.len()),
                "{}: a version each",
                g.id
            );
        }
        for ((id, ..), g) in FILES.iter().zip(games()) {
            assert_eq!(*id, g.id);
        }
    }

    /// An own setting, or one named, is one of every game's mods: a renamed one would show in every game, one of a game's own
    /// mod is the game's already.
    #[test]
    fn what_a_game_owns_is_there() {
        let mods = root().join("../game/mods");
        for g in games() {
            for id in &g.own.mods {
                // (its manifest: a checkout from before a mod moved may keep an empty folder, or one with ignored files)
                let manifest = mods.join(id.strip_prefix("system/").unwrap()).join("mod.toml");
                assert!(!manifest.exists(), "{id}: every game's and {}'s", g.id);
            }
            for s in g.own.settings.iter().chain(g.names.keys()) {
                let (id, key) = s.split_once(':').unwrap();
                let file = mods.join(id.strip_prefix("system/").unwrap()).join("mod.toml");
                let text = std::fs::read_to_string(&file).unwrap();
                let keys: toml::Table = text.parse().unwrap();
                let there = keys["settings"].as_array().unwrap().iter().any(|r| r["id"].as_str() == Some(key));
                assert!(there, "{}: {s}", g.id);
            }
        }
    }

    #[test]
    fn a_build_finds_its_package_whole_short_or_padded() {
        let default = &games()[0];
        assert_eq!(for_build(&default.builds[0]), Some(default));
        assert_eq!(for_build(&default.builds[0][..8]), Some(default));
        assert_eq!(for_build(&format!("{:0<64}", default.builds[0])), Some(default), "the id field's zeros after it");
        assert_eq!(for_build(&default.builds[0].to_uppercase()), Some(default));
        let short = "00112233445566778899aabbccddeeff";
        assert!(same_build(short, &format!("{short:0<64}")) && !same_build(short, "0011"), "an id of 32 digits");
        assert_eq!(for_build("0123456789abcdef"), None);
        assert_eq!(for_build(""), None);
    }

    #[test]
    fn another_build_of_a_game_is_not_a_game_without_a_package() {
        let default = &games()[0];
        let title = u64::from_str_radix(&default.title, 16).unwrap();
        assert_eq!(support(&default.builds[0], None), Support::Made(default));
        assert_eq!(support("0123456789abcdef", Some(title)), Support::OtherBuild(default));
        assert_eq!(support("0123456789abcdef", Some(0x0100_0000_0000_1000)), Support::Generic);
        assert_eq!(support("0123456789abcdef", None), Support::Unknown);
    }

    #[test]
    fn a_game_has_no_other_games_mods_and_settings() {
        let default = &games()[0];
        let another = Game { id: "another".into(), ..generic().clone() };
        for g in games()[1..].iter().chain([&another, generic()]) {
            assert!(!g.takes_mod("system/heart-alert") && g.takes_mod("system/graphics"));
            assert!(!g.takes_setting("system/graphics", "lens_of_truth_eye"));
            assert!(g.takes_setting("system/graphics", "frame_rate_cap"));
        }
        assert!(
            default.takes_mod("system/heart-alert") && default.takes_setting("system/graphics", "lens_of_truth_eye")
        );
        let mut owner = Game { id: "owner".into(), ..generic().clone() };
        owner.own.settings = vec!["system/graphics:lens_of_truth_eye".into()];
        assert!(owner.takes_setting("system/graphics", "lens_of_truth_eye"), "two games may own one");
        owner.own.pages = vec!["cheats".into()];
        let absent = |g: &Game| g.absent().collect::<Vec<_>>();
        assert!(["cheats", "nfc", "lens_of_truth_eye"].iter().all(|k| absent(&another).contains(k)));
        assert!(!absent(&owner).contains(&"cheats") && !absent(&owner).contains(&"lens_of_truth_eye"));
        assert!(absent(&owner).contains(&"nfc"));
        assert!(default.own.settings.iter().all(|s| !absent(default).contains(&s.split_once(':').unwrap().1)));
        owner.names = [("system/controls:bind_a".to_owned(), "A: Jump".to_owned())].into();
        assert_eq!(owner.name_of("system/controls", "bind_a", "A"), "A: Jump");
        assert_eq!(owner.name_of("system/controls", "bind_b", "B"), "B", "a row it has no name for keeps its own");
    }

    #[test]
    fn a_game_whose_anti_aliasing_the_renderer_leaves_out_has_its_row() {
        for g in games().iter().filter(|g| g.shaders.contains("aa-weights ")) {
            assert!(g.takes_setting("system/graphics", "game_aa"), "{}: system/graphics:game_aa in [own]", g.id);
        }
    }

    #[test]
    fn a_name_a_title_and_a_build_are_enough() {
        let text = "id = \"racer\"\nname = \"A Racing Game\"\ntitle = \"0100000000001000\"\nbuilds = [\"00112233445566778899aabbccddeeff\"]";
        let game: Game = toml::from_str(text).unwrap();
        let base = generic();
        assert!(game.supported() && !base.supported());
        assert_eq!((&game.finish, &game.own, &game.switches), (&base.finish, &base.own, &base.switches));
        assert_eq!(game.shaders, "");
        // (what the base cannot do by itself is not promised in it)
        for g in [&game, base] {
            assert!(!g.takes_setting("system/graphics", "game_aa") && g.absent().any(|k| k == "game_aa"));
        }
    }

    #[test]
    fn the_sample_is_a_second_game_and_never_offered() {
        let (default, sample) = (&games()[0], sample());
        assert!(games().iter().all(|g| g.id != sample.id && g.title != sample.title));
        for build in &sample.builds {
            assert_eq!(for_build(build), None);
        }
        assert_eq!(by_title(u64::from_str_radix(&sample.title, 16).unwrap()), None);
        assert_eq!((sample.versions.len(), sample.updates.len()), (sample.builds.len(), sample.builds.len()));
        assert!(sample.supported() && sample.does(Step::Pipelines) && !sample.does(Step::ShaderList));
        // (what is the default game's alone is not in it, what every game has is, and what it says itself)
        assert!(!sample.takes_mod("system/heart-alert") && sample.takes_mod("system/graphics"));
        assert!(!sample.takes_setting("system/graphics", "lens_of_truth_eye"));
        assert!(sample.takes_setting("system/graphics", "game_aa"));
        assert_eq!(sample.name_of("system/controls", "bind_a", "A"), "A: Jump");
        assert_eq!(default.name_of("system/controls", "bind_a", "A"), "A");
    }

    #[test]
    fn a_title_is_read_from_its_npdm() {
        let mut npdm = vec![0u8; 0x200];
        npdm[..4].copy_from_slice(b"META");
        npdm[0x70..0x74].copy_from_slice(&0x100u32.to_le_bytes());
        npdm[0x100..0x104].copy_from_slice(b"ACI0");
        npdm[0x110..0x118].copy_from_slice(&0x0400_4860_24de_c000u64.to_le_bytes());
        assert_eq!(title_of_npdm(&npdm), Some(0x0400_4860_24de_c000));
        assert_eq!(title_of_npdm(b"META"), None);
        npdm[0x70..0x74].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(title_of_npdm(&npdm), None);
    }
}
