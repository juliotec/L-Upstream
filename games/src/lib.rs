//! The games Longshot runs: a package each (`games/<id>/game.toml`, its keys in `games/README.md`), and which one a game
//! is. The builder asks at a build and at a start ([`support`], [`for_build`]); the running game is told once
//! ([`set_running`]) and asks for its own ([`running`]).

use serde::{Deserialize, Serialize};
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

/// A place of the shader programs a game's pipeline lists name, for the finish's shader list
/// (`builder/crates/build-assets/src/named.rs`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Programs {
    /// The game's own code, as constants.
    Modules,
    /// A RomFS folder of Nintendo's archives.
    Folder {
        /// The folder.
        folder: String,
    },
    /// A zip whose entries are LZ4 blocks.
    Lz4Zip {
        /// The zip.
        file: String,
    },
    /// The files of a RomFS folder made of IDRK entries.
    Idrk {
        /// The folder.
        folder: String,
        /// The types of entry that hold programs.
        types: Vec<u32>,
    },
    /// A LINKDATA archive.
    Linkdata {
        /// Its data.
        file: String,
        /// Where each of its files is in that.
        index: String,
    },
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

/// The system mod of the Players page (`game/mods/players`), in a game that several can play.
const PLAYERS_MOD: &str = "system/players";

const fn alone() -> u8 {
    1
}

/// How a launcher shows a game's saves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Saves {
    /// Slot by slot: it knows their format.
    Slots,
    /// As one whole.
    #[default]
    Whole,
}

/// What is a game's own: only the games that name it have it.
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

/// What a setting of every game's system mods says otherwise in a game, on the Insert menu's row alone: its value and its
/// saved name stay.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Row {
    /// Its help.
    pub help: Option<String>,
    /// A choice's options, as many as it has.
    #[serde(default)]
    pub options: Vec<String>,
    /// When it is not shown, in place of its own `hideWhen`.
    pub hide_when: Option<String>,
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
    /// Where the shader programs its pipeline lists name are, in the order they are looked for: the step `shader-list` then
    /// keeps those alone. None: it keeps every program of the default package's folders.
    #[serde(default)]
    pub programs: Vec<Programs>,
    /// How many players it takes on one screen, a controller each: 1 (every controller is player 1's) when it says none.
    /// 0: what the game's own calls say.
    #[serde(default = "alone")]
    pub players: u8,
    /// How a launcher shows its saves.
    #[serde(default)]
    pub saves: Saves,
    /// The picture of its Steam tile, when it has one.
    pub banner: Option<Banner>,
    /// What its RomFS must hold.
    #[serde(default)]
    pub needs: Vec<Need>,
    /// What is its alone.
    #[serde(default)]
    pub own: Own,
    /// Settings of every game's system mods that do nothing in it, each `<mod's id>:<setting's id>`: left out of the menu.
    #[serde(default)]
    pub without: Vec<String>,
    /// Names of its own for settings of every game's system mods, each by `<mod's id>:<setting's id>`: what a button does in it.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Rows of its own for settings of every game's system mods, by `<mod's id>:<setting's id>`, beside their names.
    #[serde(default)]
    pub rows: BTreeMap<String, Row>,
    /// Default keys of its own, by the control's name in the settings file (`r`, `move_up`): its first and second, by name.
    #[serde(default)]
    pub keys: BTreeMap<String, Vec<String>>,
    /// Switches it needs another value of, under the player's.
    #[serde(default)]
    pub switches: BTreeMap<String, String>,
    /// Its id on GameBanana, for a game whose mods are offered from there.
    #[serde(default)]
    pub gamebanana: Option<u64>,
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

    /// Whether several can play it on one screen, a controller each: said by it, or found from its calls as it runs.
    #[must_use]
    pub fn several(&self) -> bool {
        self.players != 1
    }

    /// How many players have controls of their own: as many as it takes, the console's 8 where only its calls say.
    #[must_use]
    pub fn most_players(&self) -> usize {
        if self.players == 0 { 8 } else { usize::from(self.players) }
    }

    /// Whether the system mod `id` is for this game: not another game's own, nor what only a game for several has.
    #[must_use]
    pub fn takes_mod(&self, id: &str) -> bool {
        (id != PLAYERS_MOD || self.several()) && self.others().all(|g| !g.own.mods.iter().any(|m| m == id))
    }

    /// Whether the system mod `id`'s setting `key` is for this game: its own, or no other game's and not one it is without.
    #[must_use]
    pub fn takes_setting(&self, id: &str, key: &str) -> bool {
        let lists = |l: &[String]| l.iter().any(|s| s.split_once(':') == Some((id, key)));
        let owns = |g: &Self| lists(&g.own.settings);
        !lists(&self.without) && (owns(self) || !self.others().any(owns))
    }

    /// Whether it is without the setting `key`, which then stays at its default ([`Game::without`]).
    #[must_use]
    pub fn is_without(&self, key: &str) -> bool {
        self.without.iter().any(|s| s.split_once(':').is_some_and(|(_, k)| k == key))
    }

    /// The Insert menu's tabs, pages and settings it has not, by their keys: another game's own, and not its own too, and
    /// those it is without.
    pub fn absent(&self) -> impl Iterator<Item = &str> {
        let others = || self.others().map(|g| &g.own);
        let settings =
            others().flat_map(|o| &o.settings).filter(|s| !self.own.settings.contains(s)).chain(&self.without);
        let pages = others().flat_map(|o| &o.pages).filter(|p| !self.own.pages.contains(p));
        let players = (!self.several()).then_some("players");
        settings.filter_map(|s| s.split_once(':').map(|(_, key)| key)).chain(pages.map(String::as_str)).chain(players)
    }

    /// The name the system mod `id`'s setting `key` has in this game: its own for it, else `label`, the setting's.
    #[must_use]
    pub fn name_of(&self, id: &str, key: &str, label: &str) -> String {
        self.names.get(&format!("{id}:{key}")).map_or(label, String::as_str).to_owned()
    }

    /// What the system mod `id`'s setting `key` says otherwise in this game.
    #[must_use]
    pub fn row_of(&self, id: &str, key: &str) -> Option<&Row> {
        self.rows.get(&format!("{id}:{key}"))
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
        programs: Vec::new(),
        players: 0,
        saves: Saves::Whole,
        banner: None,
        needs: Vec::new(),
        own: Own::default(),
        without: Vec::new(),
        names: BTreeMap::new(),
        rows: BTreeMap::new(),
        keys: BTreeMap::new(),
        switches: BTreeMap::new(),
        gamebanana: None,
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

/// Whether `title` is a program id as a package, a profile and a build's folder have it: 16 lower-case hex digits.
#[must_use]
pub fn is_title(title: &str) -> bool {
    title.len() == 16 && title.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `s` is a build of a game as a profile names one: the first 8 lower-case hex digits of its main's build id.
#[must_use]
pub fn is_short_build(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The default game's program id: a profile's that names none.
#[must_use]
pub fn default_title() -> &'static str {
    &games()[0].title
}

/// A supported game as a launcher reads it (`longshot-builder games`, a release's version report).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Listed {
    /// Its program id.
    pub title: &'static str,
    /// Its package.
    pub id: &'static str,
    /// Its name.
    pub name: &'static str,
    /// Whether a profile that names no game plays it.
    pub default: bool,
    /// The versions its package is made for.
    pub versions: &'static [String],
    /// How a launcher shows its saves.
    pub saves: Saves,
}

/// Every supported game, the default one first.
#[must_use]
pub fn list() -> Vec<Listed> {
    let listed = |g: &'static Game| Listed {
        title: &g.title,
        id: &g.id,
        name: &g.name,
        default: g.default,
        versions: &g.versions,
        saves: g.saves,
    };
    games().iter().map(listed).collect()
}

/// What a game file is, as a launcher reads it (`longshot-builder check`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    /// Whether Longshot supports it: this game, in this version.
    pub ok: bool,
    /// Its main module's build id, short.
    pub build: String,
    /// What a profile that plays it names as its `game_build`; none, the first build of its game's package.
    pub game_build: Option<String>,
    /// The sentence for the player.
    pub text: String,
    /// Its program id.
    pub title: Option<String>,
    /// Its package.
    pub game: Option<&'static str>,
    /// Its name: the package's, else the dump's own.
    pub name: Option<String>,
    /// Its version as the console shows it.
    pub version: Option<String>,
    /// [`Support::word`].
    pub support: &'static str,
    /// The versions Longshot supports.
    pub wants: Vec<String>,
    /// Whether the game's icon was written where `--icon-out` asked; none when it was not asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<bool>,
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

impl Support {
    /// Its word, for a launcher and a build's record.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Support::Made(_) => "supported",
            Support::OtherBuild(_) => "other_version",
            Support::Generic => "unsupported",
            Support::Unknown => "unknown",
        }
    }

    /// The program id the game goes by, whose dump says `dumped`: its package's (a dump of a supported build can say
    /// another), else the dump's.
    #[must_use]
    pub fn title(self, dumped: Option<u64>) -> Option<u64> {
        self.game().and_then(|g| u64::from_str_radix(&g.title, 16).ok()).or(dumped)
    }

    /// The game's package, made for this build or not.
    #[must_use]
    pub fn game(self) -> Option<&'static Game> {
        match self {
            Support::Made(g) | Support::OtherBuild(g) => Some(g),
            Support::Generic | Support::Unknown => None,
        }
    }

    /// What this build runs with: its package, or the base alone.
    #[must_use]
    pub fn package(self) -> &'static Game {
        match self {
            Support::Made(g) => g,
            _ => generic(),
        }
    }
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

static RUNNING: OnceLock<Support> = OnceLock::new();
static RUNNING_TITLE: OnceLock<Option<u64>> = OnceLock::new();

/// The running game, by its `main`'s build id and its program id (0: not known): said once, at the game side's start. A
/// second call is left out.
pub fn set_running(build: &str, title: u64) -> &'static Game {
    let title = (title != 0).then_some(title);
    let support = *RUNNING.get_or_init(|| support(build, title));
    RUNNING_TITLE.get_or_init(|| Target::made(support, title).title);
    support.package()
}

/// The running game's package. Before [`set_running`] (a tool, a test): the default one.
#[must_use]
pub fn running() -> &'static Game {
    RUNNING.get().map_or_else(|| &games()[0], |s| s.package())
}

/// The game mods are judged for: what runs it, and which it is.
#[derive(Clone, Copy, Debug)]
pub struct Target<'a> {
    /// The package it runs with: its own, or the base alone ([`generic`]).
    pub game: &'a Game,
    /// Its program id, when known.
    pub title: Option<u64>,
}

impl PartialEq for Target<'_> {
    fn eq(&self, o: &Self) -> bool {
        self.game.id == o.game.id && self.title == o.title
    }
}

impl Eq for Target<'_> {}

impl Target<'static> {
    /// The game a profile is for by its title (none: the default game), in the build `build` when one was made: before
    /// that, the version its package is made for.
    #[must_use]
    pub fn of(title: Option<&str>, build: Option<&str>) -> Self {
        let title = u64::from_str_radix(title.unwrap_or(default_title()), 16).ok();
        let game = match build {
            Some(b) => support(b, title).package(),
            None => title.and_then(by_title).unwrap_or(generic()),
        };
        Target { game, title }
    }

    /// The game of this `support`, whose dump says the program id `dumped`.
    #[must_use]
    pub fn made(support: Support, dumped: Option<u64>) -> Self {
        Target { game: support.package(), title: support.title(dumped) }
    }

    /// A game that takes mods for the games `ids`: the default one when it is among them, else the first with a package.
    #[must_use]
    pub fn for_mods(ids: &[String]) -> Option<Self> {
        let game = games().iter().find(|g| ids.iter().any(|id| id == "*" || *id == g.id))?;
        Some(Self::of(Some(&game.title), None))
    }

    /// The running game. Before [`set_running`]: the default one.
    #[must_use]
    pub fn running() -> Self {
        let title = RUNNING_TITLE.get().copied().unwrap_or_else(|| u64::from_str_radix(default_title(), 16).ok());
        Target { game: running(), title }
    }
}

impl Target<'_> {
    /// Whether a mod is for this game: `ids`, its manifest's `game.ids` (packages' ids or `*`; none: the default game).
    /// In a game that runs with the base alone, a mod of files alone (`files_only`: it has no code) is for its title too:
    /// by its package's id, or by the title itself, as the import of a mod with no manifest writes it.
    #[must_use]
    pub fn takes(&self, ids: Option<&[String]>, files_only: bool) -> bool {
        let names = |g: &Game| ids.map_or(g.default, |ids| ids.contains(&g.id));
        let any = ids.is_some_and(|ids| ids.iter().any(|id| id == "*"));
        // (the base's own package is every unsupported game's: its id names none of them, so no code goes by it)
        any || (self.game.supported() || files_only) && names(self.game)
            || files_only
                && self.title.is_some_and(|t| {
                    by_title(t).is_some_and(names)
                        || ids.is_some_and(|ids| ids.iter().any(|id| *id == format!("{t:016x}")))
                })
    }

    /// The games `ids` names (a mod's, which this one does not take), for the player; in a version Longshot does not support,
    /// the game's own mods are for the supported one.
    #[must_use]
    pub fn names_of(&self, ids: Option<&[String]>) -> String {
        let ids = mods_games(ids);
        match self.title.and_then(by_title).filter(|g| ids.contains(&g.id) && g.id != self.game.id) {
            Some(own) => format!("the supported version of {}", own.name),
            None => names_of(&ids),
        }
    }

    /// The id a mod with no manifest gets as its `game.ids` when it is put in a profile of this game: [`Target::mod_id`], none
    /// for the default game, which a mod that names none is for.
    #[must_use]
    pub fn import_id(&self) -> Option<String> {
        let default = |t| by_title(t).is_some_and(|g| g.default);
        (!self.title.map_or(self.game.default, default)).then(|| self.mod_id())
    }

    /// The folder of its own that mods' `global` data has beside the default game's, which stays where it was: its title.
    #[must_use]
    pub fn storage_title(&self) -> Option<String> {
        self.import_id()?;
        Some(self.title.map_or_else(|| self.game.id.clone(), |t| format!("{t:016x}")))
    }

    /// Its id on GameBanana, whatever its version.
    #[must_use]
    pub fn gamebanana(&self) -> Option<u64> {
        self.title.and_then(by_title).map_or(self.game.gamebanana, |g| g.gamebanana)
    }

    /// The id a mod of files for this game names it by (`game.ids`): its package's, else its title.
    #[must_use]
    pub fn mod_id(&self) -> String {
        match self.title {
            Some(t) => by_title(t).map_or_else(|| format!("{t:016x}"), |g| g.id.clone()),
            None => self.game.id.clone(),
        }
    }

    /// The main build id its package is made for, the newest first in the package; none for the base alone.
    #[must_use]
    pub fn build(&self) -> Option<&str> {
        self.game.builds.first().map(String::as_str)
    }
}

/// The games a mod is for, as a list tells it: its manifest's `game.ids`, or the default game's id.
#[must_use]
pub fn mods_games(ids: Option<&[String]>) -> Vec<String> {
    ids.filter(|ids| !ids.is_empty()).map_or_else(|| vec![games()[0].id.clone()], <[String]>::to_vec)
}

/// The games every one of `mods` is for, each a mod's [`mods_games`]: `["*"]` when each is for any, none when no game
/// takes them all.
#[must_use]
pub fn shared_games(mods: impl IntoIterator<Item = Vec<String>>) -> Vec<String> {
    let any = |ids: &[String]| ids.iter().any(|id| id == "*");
    let mut shared = vec!["*".to_owned()];
    for ids in mods {
        if any(&shared) {
            shared = ids;
        } else if !any(&ids) {
            shared.retain(|id| ids.contains(id));
        }
    }
    shared
}

/// The names of the games `ids` names, for the player; an id with no package here as it is.
#[must_use]
pub fn names_of(ids: &[String]) -> String {
    let name = |id: &String| games().iter().find(|g| g.id == *id).map_or(id.as_str(), |g| &g.name).to_owned();
    ids.iter().map(name).collect::<Vec<_>>().join(", ")
}

/// The running game's package when it is made for other versions of it: the base alone runs this one.
#[must_use]
pub fn running_other_version() -> Option<&'static Game> {
    match RUNNING.get() {
        Some(Support::OtherBuild(g)) => Some(g),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_game_with_no_package_takes_mods_for_any_game_and_files_of_its_own() {
        const OTHER: &str = "0100000000001000";
        let ids = |s: &str| Some(vec![s.to_owned()]);
        let (first, second) = (&games()[0], ids("another"));
        let default = Target::of(None, None);
        assert_eq!((default.game.id.as_str(), default.build()), (first.id.as_str(), Some(first.builds[0].as_str())));
        let other = Target::of(Some(OTHER), None);
        assert!(!other.game.supported() && other.build().is_none());
        for files_only in [false, true] {
            assert!(default.takes(None, files_only) && default.takes(ids(&first.id).as_deref(), files_only));
            assert!(!default.takes(second.as_deref(), files_only) && !default.takes(ids(OTHER).as_deref(), files_only));
            assert!(other.takes(ids("*").as_deref(), files_only) && !other.takes(None, files_only));
            assert_eq!(other.takes(ids(OTHER).as_deref(), files_only), files_only, "its own files");
            assert_eq!(other.takes(ids(&generic().id).as_deref(), files_only), files_only, "the base's id");
        }
        assert_eq!((default.storage_title(), other.storage_title()), (None, Some(OTHER.to_owned())));
        assert_eq!((default.import_id(), other.import_id()), (None, Some(OTHER.to_owned())));
        // (another version of the default game: its files, no code)
        let old = Target::of(None, Some("00ff00ff00ff00ff"));
        assert!(!old.game.supported());
        assert!(old.takes(None, true) && old.takes(ids(&first.id).as_deref(), true) && !old.takes(None, false));
        assert_eq!(old.names_of(None), format!("the supported version of {}", first.name));
        assert_eq!((old.names_of(second.as_deref()), other.names_of(None)), ("another".into(), first.name.clone()));
        // (a dump of the supported default game whose npdm says another program: its data is where the default game's is)
        let odd = Target::made(Support::Made(first), Some(0x0100_0000_0000_1000));
        assert_eq!((odd, odd.storage_title(), odd.import_id()), (default, None, None));
        let odd = Target::made(Support::Generic, Some(0x0100_0000_0000_1000));
        assert_eq!((odd, odd.storage_title()), (other, Some(OTHER.to_owned())));
        assert_eq!(mods_games(None), std::slice::from_ref(&first.id));
        let shared = |mods: &[&str]| shared_games(mods.iter().map(|m| m.split(' ').map(str::to_owned).collect()));
        assert_eq!(shared(&["*", "a b", "*", "b c"]), ["b"]);
        assert_eq!(shared(&["*", "*"]), ["*"]);
        assert!(shared(&["a", "b", "*"]).is_empty());
        assert_eq!(names_of(&[first.id.clone(), "another".into()]), format!("{}, another", first.name));
    }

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
        for g in games() {
            assert!(g.programs.is_empty() || g.does(Step::ShaderList), "{}: places nothing looks in", g.id);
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
            for s in g.own.settings.iter().chain(&g.without).chain(g.names.keys()).chain(g.rows.keys()) {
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
    fn every_player_the_console_takes_has_controls_where_the_package_does_not_say_how_many() {
        assert_eq!(generic().most_players(), 8);
        for players in 1..=8 {
            assert_eq!(Game { players, ..generic().clone() }.most_players(), usize::from(players));
        }
    }

    #[test]
    fn the_list_has_every_package_the_default_one_first() {
        let list = list();
        assert_eq!(list.iter().map(|g| g.id).collect::<Vec<_>>(), games().iter().map(|g| &g.id).collect::<Vec<_>>());
        assert_eq!((list[0].default, list[0].title), (true, default_title()));
        assert!(list.iter().all(|g| is_title(g.title)));
        assert!(!is_title("0100000000001000/..") && !is_title("010000000000100A") && !is_title(""));
    }

    #[test]
    fn another_build_of_a_game_is_not_a_game_without_a_package() {
        let default = &games()[0];
        let title = u64::from_str_radix(&default.title, 16).unwrap();
        assert_eq!(support(&default.builds[0], None), Support::Made(default));
        assert_eq!(support("0123456789abcdef", Some(title)), Support::OtherBuild(default));
        assert_eq!(support("0123456789abcdef", Some(0x0100_0000_0000_1000)), Support::Generic);
        assert_eq!(support("0123456789abcdef", None), Support::Unknown);
        // (only a build a package is made for runs with it)
        assert_eq!(Support::Made(default).package(), default);
        assert_eq!(Support::OtherBuild(default).package(), generic());
        assert_eq!(Support::OtherBuild(default).game(), Some(default));
    }

    #[test]
    fn a_game_has_no_other_games_mods_and_settings() {
        fn absent(g: &Game) -> Vec<&str> {
            g.absent().collect()
        }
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
        assert!(["cheats", "nfc", "lens_of_truth_eye"].iter().all(|k| absent(&another).contains(k)));
        assert!(!absent(&owner).contains(&"cheats") && !absent(&owner).contains(&"lens_of_truth_eye"));
        assert!(absent(&owner).contains(&"nfc"));
        for key in ["mouse_aiming", "players"] {
            assert!(absent(default).contains(&key), "the default game is played by one, and not with a mouse: {key}");
        }
        assert!(default.own.settings.iter().all(|s| !absent(default).contains(&s.split_once(':').unwrap().1)));
        assert!(!default.takes_mod("system/players"));
        assert!(generic().takes_mod("system/players"), "its calls say how many");
        owner.without = vec!["system/controls:motion_deadzone".into()];
        assert!(
            !owner.takes_setting("system/controls", "motion_deadzone") && absent(&owner).contains(&"motion_deadzone")
        );
        assert!(owner.is_without("motion_deadzone") && !owner.is_without("motion_controls"));
        assert!(another.takes_setting("system/controls", "motion_deadzone"), "it does nothing in that game alone");
        owner.players = 4;
        assert!(!absent(&owner).contains(&"players"));
        owner.rows =
            [("system/controls:motion_style".to_owned(), Row { help: Some("Turn".into()), ..Row::default() })].into();
        assert_eq!(owner.row_of("system/controls", "motion_style").and_then(|r| r.help.as_deref()), Some("Turn"));
        assert_eq!(owner.row_of("system/controls", "motion_controls"), None);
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
        assert!(sample.takes_mod(PLAYERS_MOD) && sample.is_without("motion_controls"));
        assert_eq!(sample.row_of("system/controls", "motion_style").map(|r| r.options.len()), Some(2));
    }

    /// Rows for what only some games do. No released package may own one, so nothing else would leave it out of the menu.
    #[test]
    fn a_row_that_does_nothing_in_the_default_game_is_not_in_its_menu() {
        let default = &games()[0];
        let hidden = |g: &Game, id, key| !g.takes_setting(id, key) && g.absent().any(|k| k == key);
        assert!(hidden(default, "system/controls", "mouse_aiming"));
        assert!(!hidden(sample(), "system/controls", "mouse_aiming"), "a game that has a use for it shows it");
        assert!(!default.takes_mod(PLAYERS_MOD) && default.absent().any(|k| k == "players"));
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
