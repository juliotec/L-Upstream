//! A game's time of day: its clock set (`world.setTime`), and how fast it runs (`world.setTimeScale`, `holdTime`).

use game_sites::MainThread;

/// The fastest a clock is let run, times the game's own speed.
pub const RATE_MAX: f32 = 60.0;

/// A game's clock.
pub trait ClockGame: Send + Sync {
    /// Sets it, `seconds` since midnight: false when it is not there, or the game's story holds it (which is left as it
    /// is).
    fn set(&self, _main: &MainThread, _seconds: u64) -> bool {
        false
    }
    /// Whether how fast it runs can be changed in this build of the game.
    fn rate_settable(&self) -> bool {
        false
    }
    /// Sets how fast the mods let it run from the next frame: 1 the game's own speed, 0 stopped, at most [`RATE_MAX`].
    fn set_rate(&self, _rate: f32) {}
    /// How fast the mods let it run now.
    fn rate(&self) -> f32 {
        1.0
    }
}
