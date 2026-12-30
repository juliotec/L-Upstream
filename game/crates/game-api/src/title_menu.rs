//! A game's title menu: its button that goes on with a save taken over by a mod, and an entry of a mod's own.

use game_sites::MainThread;

use crate::Refused;

/// A game's title menu. Main thread.
pub trait TitleMenuGame: Send + Sync {
    /// The button that goes on with a save given to `key` (not 0): false when another has it.
    fn take_button(&self, _key: u64) -> bool {
        false
    }
    /// The button given back, if `key` has it. A load not made yet is dropped.
    fn release_button(&self, _key: u64) {}
    /// The save in `slot` is to be loaded: refused until the player chose the button on this title.
    fn load(&self, _slot: u32) -> Result<(), Refused> {
        Err(Refused::NotAvailable)
    }
    /// Each frame while the button is `key`'s: how many times it was pressed since the last. A load asked for goes on
    /// while the title is up (`on_title`).
    fn frame(&self, _main: &MainThread, _key: u64, _on_title: bool) -> u32 {
        0
    }
    /// The mods' entry in the menu: its label, or none.
    fn set_entry(&self, _label: Option<&str>) {}
    /// Whether the entry shows now.
    fn entry_shown(&self) -> bool {
        false
    }
    /// Whether the entry has the focus now.
    fn entry_focused(&self) -> bool {
        false
    }
}
