//! The games' own code. A package (`games/<id>`) may have a `src/lib.rs`: it is compiled here as a module by its folder's
//! name, and gives a [`GameCode`], `CODE`, with what `longshot-game` calls. A game is added by its folder alone: nothing
//! here, and nothing else in the tree, names one.
//!
//! In that code `super` is this crate, and it may use what this crate's `Cargo.toml` lists.

use std::path::PathBuf;

use api::bindings::GameServices;
use game_api::GameParts;
use game_api::save::SkipTo;
use game_sites::SiteFn;

#[macro_use]
mod locations;
pub mod pad;

use pad::{PadRead, RowPlay, Rows};

include!(concat!(env!("OUT_DIR"), "/packages.rs"));

/// Finds the mods' own file for the path asked, if they have one.
pub type FindFile<'a> = &'a dyn Fn() -> Option<PathBuf>;

/// What a mod's test is answered; `None`: the game has nothing of its own by that name.
#[cfg(any(test, feature = "fake"))]
pub type Answer = Option<Result<serde_json::Value, String>>;

/// Where the control bridge's `teleport` goes in a game: any thread asks, and the game's hooks go there.
#[derive(Clone, Copy, Debug)]
pub struct Travel {
    /// Every place, by the name a client asks for it by; the same ones for the whole run.
    pub names: fn() -> &'static [String],
    /// The place of that index asked for: its ticket, over 0. A later ask replaces one still waiting.
    pub ask: fn(usize) -> Option<i32>,
    /// What became of a ticket.
    pub state: fn(i32) -> TravelState,
    /// A ticket still waiting dropped.
    pub cancel: fn(i32),
    /// The place the player was last taken to.
    pub at: fn() -> Option<String>,
}

/// What became of a [`Travel`] ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TravelState {
    /// Not there yet.
    Waiting,
    /// It went to the place of this name.
    There(String),
    /// It cannot: why.
    Refused(String),
    /// Dropped, or replaced by a later one.
    Gone,
}

/// What a game's own code does. What it has none of stays [`GameCode::NONE`]'s.
#[derive(Clone, Copy, Debug)]
pub struct GameCode {
    /// What runs at its hook sites (`games/<id>/sites.toml`), by site: installed at start. The sites are in its builds alone.
    pub sites: &'static [(&'static str, SiteFn)],
    /// The game presented a frame, shown at the first argument (ns on the host's clock), the host pacing at the second,
    /// frames a second. The present's thread; the running game's alone.
    pub presented: Option<fn(i64, u32)>,
    /// What the mod API reaches of the game, made once at start.
    pub parts: Option<fn() -> GameParts>,
    /// Skips the title this run, asked at the start, before the game reads its title.
    pub skip_title: Option<fn(SkipTo)>,
    /// The game's own repair of a save file the host is about to open for the game to read (a slot's `progress.sav`):
    /// any thread.
    pub save_read: Option<fn(&std::path::Path)>,
    /// The host file for a `RomFS` path in place of the mods', or none: any thread, at every file the game opens.
    pub romfs: Option<fn(&str, FindFile<'_>) -> Option<PathBuf>>,
    /// The services of its own part of the mod API (`games/<id>/modapi/schema/`), made for each of the API's.
    pub services: Option<fn() -> GameServices>,
    /// What `LsVkHost.longshot_chain` gives the renderer: rows that stay for the process, or null. Snapshot at submission,
    /// any thread.
    pub longshot_chain: Option<fn() -> *const u64>,
    /// What a mod's test asks of the fake game that is this game's own (`game.map.naviSaid`), by the call's name and
    /// arguments; `"world"` as the fake game's world is made; `"start"` as a test starts; `"has"`, an API feature it fakes.
    #[cfg(any(test, feature = "fake"))]
    pub testing: Option<fn(&str, &serde_json::Value) -> Answer>,
    /// The game's own rules for the controller, at each read the game makes of it; `None` in place of a read where a replay
    /// gives the game its own. On whichever thread reads, one at a time: no waiting and no allocation here.
    pub pad: Option<fn(Option<&mut PadRead>, Rows)>,
    /// The rows of the controls that play a button themselves while the game waits for it.
    pub row_play: Option<RowPlay>,
    /// Where the control bridge's `teleport` goes.
    pub travel: Option<Travel>,
    /// How much more memory than the console's the game needs for the picture it is to draw (`wide_size::shown::picture`),
    /// in bytes: what its hook sites add to its heaps. Asked once at the start, before the game's first instruction.
    pub picture_memory: Option<fn() -> u64>,
    /// The size in bytes of the render targets' pool the game ships with, which the host grows for a larger picture; `None`
    /// where the running version has none it can. Any thread, once the game's module is loaded.
    pub shipped_pool: Option<fn() -> Option<u64>>,
    /// The game's screens that are up, by its own names with a space between: what a tool looks at before it presses
    /// anything. Any thread; empty while none is known.
    pub screen: Option<fn() -> String>,
    /// As `pad`, for a player after the first (1 to 7) in a game played by several, whose controller has no more to it than
    /// its buttons and its sticks: both changed in place.
    pub pad_of: Option<fn(player: usize, buttons: &mut u64, stick: &mut [i32; 4])>,
}

impl GameCode {
    /// Nothing of its own.
    pub const NONE: Self = Self {
        sites: &[],
        presented: None,
        parts: None,
        skip_title: None,
        save_read: None,
        romfs: None,
        services: None,
        longshot_chain: None,
        pad: None,
        row_play: None,
        travel: None,
        picture_memory: None,
        shipped_pool: None,
        screen: None,
        pad_of: None,
        #[cfg(any(test, feature = "fake"))]
        testing: None,
    };
}

/// Every game's callbacks at its sites ([`GameCode::sites`]).
pub fn sites() -> impl Iterator<Item = &'static (&'static str, SiteFn)> {
    GAMES.iter().flat_map(|(_, g)| g.sites)
}

/// The running game's code, when its package has some.
fn running() -> Option<&'static GameCode> {
    GAMES.iter().find(|(id, _)| *id == games::running().id).map(|(_, g)| *g)
}

/// [`GameCode::presented`].
pub fn presented(now_ns: i64, cap: u32) {
    if let Some(f) = running().and_then(|g| g.presented) {
        f(now_ns, cap);
    }
}

/// [`GameCode::pad`]. A game with no rules gets the read as it is.
pub fn pad(read: Option<&mut PadRead>, rows: Rows) {
    if let Some(f) = running().and_then(|g| g.pad) {
        f(read, rows);
    }
}

/// The running game's [`GameCode::row_play`].
#[must_use]
pub fn row_play() -> Option<RowPlay> {
    running().and_then(|g| g.row_play)
}

/// The running game's [`GameCode::travel`].
#[must_use]
pub fn travel() -> Option<Travel> {
    running().and_then(|g| g.travel)
}

/// The running game's [`GameCode::screen`]; empty for a game that says none.
#[must_use]
pub fn screen() -> String {
    running().and_then(|g| g.screen).map(|f| f()).unwrap_or_default()
}

/// [`GameCode::pad_of`].
pub fn pad_of(player: usize, buttons: &mut u64, stick: &mut [i32; 4]) {
    if let Some(f) = running().and_then(|g| g.pad_of) {
        f(player, buttons, stick);
    }
}

/// The running game's [`GameCode::picture_memory`]; 0 for a game that says none.
#[must_use]
pub fn picture_memory() -> u64 {
    running().and_then(|g| g.picture_memory).map_or(0, |f| f())
}

/// The running game's [`GameCode::shipped_pool`]; 0 for a game whose pool the host does not size.
#[must_use]
pub fn shipped_pool() -> u64 {
    running().and_then(|g| g.shipped_pool).and_then(|f| f()).unwrap_or(0)
}

/// The running game's [`GameCode::parts`]: none of them without its own.
#[must_use]
pub fn parts() -> GameParts {
    parts_of(&games::running().id)
}

/// The parts of the game whose package is `id`: what a tool asks of a game that does not run.
#[must_use]
pub fn parts_of(id: &str) -> GameParts {
    let code = GAMES.iter().find(|(game, _)| *game == id).and_then(|(_, g)| g.parts);
    code.map_or_else(GameParts::default, |f| f())
}

/// The running game's [`GameCode::skip_title`].
pub fn skip_title(to: SkipTo) {
    if let Some(f) = running().and_then(|g| g.skip_title) {
        f(to);
    }
}

/// The running game's [`GameCode::save_read`].
pub fn save_read(path: &std::path::Path) {
    if let Some(f) = running().and_then(|g| g.save_read) {
        f(path);
    }
}

/// The running game's [`GameCode::romfs`].
pub fn romfs(rel: &str, mods: FindFile<'_>) -> Option<PathBuf> {
    running().and_then(|g| g.romfs).and_then(|f| f(rel, mods))
}

/// The running game's [`GameCode::services`]: none without its own.
#[must_use]
pub fn services() -> GameServices {
    running().and_then(|g| g.services).map_or_else(GameServices::default, |f| f())
}

/// The running game's [`GameCode::longshot_chain`]: null without its own.
#[must_use]
pub fn longshot_chain() -> *const u64 {
    running().and_then(|g| g.longshot_chain).map_or(std::ptr::null(), |f| f())
}

/// The running game's [`GameCode::testing`].
#[cfg(any(test, feature = "fake"))]
pub fn testing(op: &str, args: &serde_json::Value) -> Answer {
    running().and_then(|g| g.testing).and_then(|f| f(op, args))
}

// (the package a new game is copied from, compiled as one is so that it stays right)
#[cfg(test)]
#[path = "../../../../docs/dev/game-template/src/lib.rs"]
mod template;

#[cfg(test)]
mod tests {
    #[test]
    fn the_template_is_a_game_s_code() {
        assert!(super::template::CODE.sites.is_empty());
    }

    #[test]
    fn every_callback_has_its_site() {
        for (site, _) in super::sites() {
            assert!(game_sites::SiteId::by_name(site).is_some(), "{site}: in no site table");
        }
    }

    /// An outcome site takes its callback at the start alone: one its package does not answer would never run. (A game whose
    /// callbacks are installed elsewhere has none here, and checks its own there.)
    #[test]
    fn every_outcome_site_of_a_game_answered_here_has_its_callback() {
        let answered: Vec<_> = super::sites().filter_map(|(name, _)| game_sites::SiteId::by_name(name)).collect();
        let games: Vec<_> = answered.iter().map(|s| s.owner()).collect();
        for site in game_sites::SiteId::all().filter(|s| s.is_outcome() && games.contains(&s.owner())) {
            assert!(answered.contains(&site), "{}: no callback in {}", site.name(), site.owner());
        }
    }
}
