//! The player's guard at a lock-on (`player.blockLockOnGuard`).

use game_sites::MainThread;

/// What a game's lock-on does to the player's guard.
pub trait LockOnGame: Send + Sync {
    /// The mods hold the player's guard at a lock-on down from now while `held`: the main thread at the frame's serial
    /// point, every frame. His next update takes it.
    fn hold_guard(&self, _main: &MainThread, _held: bool) {}
}
