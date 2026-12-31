//! A game's title menu: its button that goes on with a save taken over by a mod, and an entry of a mod's own.

use game_sites::MainThread;

use crate::Refused;

/// The image drawn by a title texture while a mod holds the logo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogoPart {
    /// The mod's image, padded to the texture's proportions.
    Logo,
    /// A texture that must go blank so the original logo does not show through.
    Mask,
}

/// Identifies a title texture by archive and name, returning the part and the language it belongs to.
pub type LogoMatcher = for<'a> fn(&str, &'a str) -> Option<(LogoPart, &'a str)>;

/// The music a game's title screen plays: a stream of its RomFS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleMusic {
    /// The stream's RomFS path, as the game opens it.
    pub stream: &'static str,
    /// The samples the game plays from elsewhere (a prefetch) before it goes on in the stream: a stream made in its
    /// place leaves them silent, and its music starts after them.
    pub prefetch: usize,
}

/// A game's title menu. Main thread.
pub trait TitleMenuGame: Send + Sync {
    /// The title's texture matcher, used at startup and on the texture reload thread.
    fn logo_matcher(&self) -> Option<LogoMatcher> {
        None
    }
    /// The title's music, which a mod's may be served in place of.
    fn music(&self) -> Option<TitleMusic> {
        None
    }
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
