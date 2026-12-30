//! A game's saves: one made on demand (Longshot's menu asks for it before a Quit or a Restart), those there are, and
//! the one a run starts in.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// How long a save asked for may take, to its files' commit.
pub const TIMEOUT_NS: i64 = 10_000_000_000;

/// What the menu does after the save.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Intent {
    /// Report the result and keep playing.
    #[default]
    Save,
    /// The player can cancel the exit while the write finishes.
    SaveThenExit,
}

/// The mods' per-save data as the storage has it.
#[derive(Clone, Copy, Default, Debug)]
pub struct StorageReceipt {
    /// The highest host write number whose commit the storage has handled, its mod files handed to the worker.
    pub write: u64,
    /// The worker has written everything it was given.
    pub idle: bool,
    /// Per-save writes and removals that failed so far.
    pub failures: u32,
}

/// The latest save asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveStatus {
    /// Which it is, counted from 1.
    pub run: u32,
    /// `""` none yet, `"saving"`, `"saved"` or `"failed"`.
    pub state: Cow<'static, str>,
    /// When it failed, why: a word the menu has a sentence for.
    pub why: Cow<'static, str>,
}

/// A slot that holds a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    /// Its number, as the game counts them.
    pub slot: u32,
    /// When it was saved, seconds since the epoch.
    pub saved_at: u64,
    /// The seconds played on it, where the save tells.
    pub play_time: Option<u32>,
}

/// What a run starts on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Start {
    /// No slot asked for: the newest save.
    #[default]
    Newest,
    /// The slot asked for has a save.
    Slot {
        /// The slot's number.
        slot: u32,
    },
    /// A choice that cannot be followed: the title's list of saves is left for the player.
    List {
        /// The choice, as given.
        asked: String,
        /// Why, for the log.
        why: String,
    },
}

/// What a skip of the title goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipTo {
    /// The save the run starts on.
    Save,
    /// A new game.
    NewGame,
}

/// Where a title skip is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TitleSkipState {
    /// None was asked for.
    #[default]
    None,
    /// The save is chosen, and the title not reached.
    Waiting,
    /// The title is changed to go on by itself.
    Changed,
    /// The save is selected and the game loads it.
    Picked,
    /// The new game asked for started.
    Started,
    /// Nothing was changed: the title shows.
    Refused,
    /// The title was changed and the save could not be selected.
    Failed,
}

/// This run's title skip.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TitleSkip {
    /// Where it is.
    pub state: TitleSkipState,
    /// The save's slot folder's number, once known.
    pub slot: Option<u32>,
    /// The save's file.
    pub save: Option<PathBuf>,
    /// Why it was refused or failed, for the log.
    pub why: Option<String>,
}

/// A game's saves.
pub trait SaveGame: Send + Sync {
    /// Asks for a save: false in a game that cannot be told to.
    fn ask(&self, _intent: Intent) -> bool {
        false
    }
    /// The exit after save `run` is off; the save is still made.
    fn cancel_exit(&self, _run: u32) {}
    /// How the latest went.
    fn status(&self) -> SaveStatus {
        SaveStatus::default()
    }
    /// Each frame's end, on the main thread: the save asked for and the title skip go on. `storage` is asked only while
    /// a save is waited for.
    fn step(&self, _storage: &mut dyn FnMut() -> StorageReceipt) {}
    /// The slots that hold a save in the folder `saves`, by number.
    fn slots(&self, _saves: &Path) -> Vec<Slot> {
        Vec::new()
    }
    /// The newest save's file, and what this run starts on.
    fn start(&self) -> (Option<PathBuf>, Start) {
        (None, Start::Newest)
    }
    /// This run's title skip.
    fn title_skip(&self) -> TitleSkip {
        TitleSkip::default()
    }
}
