//! A game's message box, the one its dialogue is shown in.

use game_sites::MainThread;

/// A game's message box. Main thread, and never from inside a hook's visit: both calls may call the game's UI code.
pub trait MessageGame: Send + Sync {
    /// Whether a box is up (opening, shown, or asked to open): false, with nothing looked through, while the game's UI
    /// may be being made or torn down.
    fn shown(&self, _main: &MainThread) -> bool {
        false
    }
    /// The box closed as the game's own dialogue closes it, played out or at once (`instant`). Nothing is done where
    /// [`MessageGame::shown`] is false.
    fn close(&self, _main: &MainThread, _instant: bool) -> Result<(), String> {
        Ok(())
    }
}
