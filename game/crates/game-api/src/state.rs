//! What a game is doing: the title, play, a load, its map, its time of day, its saves, and holding it still.

use game_sites::MainThread;

/// What the game is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Mode {
    /// The title screen, or nothing known yet.
    #[default]
    Title,
    /// A map loads.
    Loading,
    /// The player plays.
    Play,
    /// The game's own pause.
    Paused,
    /// A cutscene or a movie plays.
    Movie,
}

/// The game's state now. A field the game does not have, or that was not read, is `None`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    /// What the game is doing.
    pub mode: Mode,
    /// The game's own name of the map (none on the title).
    pub map: Option<String>,
    /// Whether the player's character is the child (`true`) or the adult, in a game that has both.
    pub child: Option<bool>,
    /// The time of day, 0 up to 24.
    pub hours: Option<f64>,
    /// Whether a map loads.
    pub loading: Option<bool>,
    /// Whether an event (a cutscene, a map change's) plays.
    pub event: Option<bool>,
}

/// What a frame's look at the map loads saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapEvent {
    /// A load began.
    Loading {
        /// The map left ("" none: the title screen).
        from: String,
    },
    /// A load ended.
    Loaded {
        /// The map now.
        map: String,
        /// The map left, as its load's [`MapEvent::Loading`] said.
        from: String,
    },
}

/// A game's state.
pub trait StateGame: Send + Sync {
    /// The state now, cheap enough for every frame; `None` before the game has any. Any thread.
    fn read(&self) -> Option<State> {
        None
    }
    /// Whether the player is back at the title, which ends the playthrough (the mods' save data): `None` when it cannot
    /// be told. A game whose [`Mode::Title`] is a guess answers by a sure sign here.
    fn at_title(&self) -> Option<bool> {
        self.read().map(|s| s.mode == Mode::Title)
    }
    /// The place's name the save shows, as the player reads it.
    fn saved_place(&self) -> Option<String> {
        None
    }
    /// The map loads looked at from now on, or not: told each frame.
    fn watch_maps(&self, _main: &MainThread, _on: bool) {}
    /// What the map loads did since the last call, a load before its end; nothing while not watched.
    fn take_map_events(&self, _main: &MainThread) -> Vec<MapEvent> {
        Vec::new()
    }
    /// Whether the last look saw a load under way.
    fn map_loading(&self, _main: &MainThread) -> bool {
        false
    }
    /// The game's saves counted from now on, or not: told each frame.
    fn watch_saves(&self, _on: bool) {}
    /// The saves the game asked for since the last call.
    fn take_saves(&self) -> u32 {
        0
    }
    /// Whether the player's character is played now, with no screen of the game's drawn over the world.
    fn in_play(&self) -> bool {
        false
    }
    /// Whether the game is paused by a menu of its own (the pause menu, the game over screen).
    fn menu_paused(&self) -> bool {
        false
    }
    /// The world's clock set to that hour (0 to 23), once the game next can: whether it will be.
    fn set_hour(&self, _hour: u8) -> bool {
        false
    }
    /// The game held still, or let go: whether it was.
    fn hold(&self, _main: &MainThread, _on: bool) -> bool {
        false
    }
}
