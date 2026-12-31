//! The game's own screen fade: the whole picture going to black or white and back, as its cutscenes and doors play it.

use game_sites::MainThread;

/// The speed presets a fade has.
pub const SPEEDS: u32 = 5;

/// Whether the feature `name` is one of the fade's, served by a game that has a [`FadeGame`].
#[must_use]
pub fn is_feature(name: &str) -> bool {
    matches!(name, "game.fadeOut" | "game.fadeIn" | "game.fadeState")
}

/// Where the fade is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Not shown: the screen is clear.
    Clear,
    /// Opening: the screen is going to the colour.
    FadingOut,
    /// Shown: the screen is the colour.
    Out,
    /// Closing: the screen is coming back.
    FadingIn,
}

/// What covers the screen, for a mod's fade: whose request the fade holds is not said, only whether one waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    /// Nothing: the fade is clear or coming back, and no open waits.
    Clear,
    /// An open asked for that the fade takes at its next update (its state may say anything until then).
    Asked,
    /// Shown or opening, with no open waiting (a close waiting still counts: the screen is covered until it is taken).
    Shown,
}

/// A fade asked for: out (to the colour) or in (back), its colour (0 black, 1 white) and speed preset (below
/// [`SPEEDS`]), and whether it is played or at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fade {
    /// To the colour (true) or back (false).
    pub out: bool,
    /// The colour preset and the speed preset to set first; `None` sets nothing, so the fade keeps the colour and speed
    /// it has (what the last fade, the game's or a mod's, set). A colour of `None` is the colour the fade shows now
    /// (not always the last asked for: the game leaves the colour alone while the fade opens); when that can't be read
    /// nothing is set.
    pub look: Option<(Option<u32>, u32)>,
    /// At once instead of played.
    pub instant: bool,
}

/// A game's screen fade. It may call the game's UI code, so ask for it only while [`FadeGame::screens_stand`].
pub trait FadeGame: Send + Sync {
    /// Whether the game's screens stand now, so the fade may be looked for: no pause menu (its pauses read), no menu
    /// screen or title screen up lately. The game's mode is the caller's to check.
    fn screens_stand(&self) -> bool {
        false
    }
    /// Whether the title's screen updated lately: the mode may read something else for a while.
    fn title_up(&self) -> bool {
        false
    }
    /// Where the fade is; `None` when the game has no fade now.
    fn state(&self, _main: &MainThread) -> Option<State> {
        None
    }
    /// What covers the screen now.
    fn cover(&self, _main: &MainThread) -> Cover {
        Cover::Clear
    }
    /// Asks for a fade. False when the game has none now.
    fn fade(&self, _main: &MainThread, _fade: Fade) -> bool {
        false
    }
}
