//! The game's own music, stopped and let play again as its events do.

use game_sites::MainThread;

/// The longest fade a stop or a start takes, in seconds.
pub const FADE_MAX: f32 = 10.0;

/// A game's own music. A `player` is what plays it now: a stop made on one is taken back on the same one only.
pub trait MusicGame: Send + Sync {
    /// The music's player, or none before the game's sound is up.
    fn player(&self) -> Option<u64> {
        None
    }
    /// Whether the music is stopped now, by a mod or by the game itself: none with no player.
    fn stopped(&self) -> Option<bool> {
        None
    }
    /// Whether the player no longer counts any stop of the mods'.
    fn forgot(&self) -> bool {
        false
    }
    /// One more stop on `player`, faded out over `fade` seconds. `Ok(false)`: no call, for `player` is gone; an error
    /// says why the game did not take the call. From the frame's own phase, never inside a hook.
    fn stop(&self, _main: &MainThread, _player: u64, _fade: f32) -> Result<bool, String> {
        Ok(false)
    }
    /// The stop on `player` taken back, the music faded in over `fade` seconds once nothing holds it. Answers as
    /// [`stop`](Self::stop) does.
    fn start(&self, _main: &MainThread, _player: u64, _fade: f32) -> Result<bool, String> {
        Ok(false)
    }
}
