//! A mod's own usable items (`items.registerUsable`): on the game's item button as the game's own are, with the game's
//! triggers kept for the mod while one is equipped.

use game_sites::MainThread;

/// A game's item button, for the mods' own items. An item is its mod (`owner`) and its name in the game.
pub trait UsablesGame: Send + Sync {
    /// A frame's step: whose the triggers are, the equipped item's, or the game's while it needs them itself.
    fn frame(&self, _main: &MainThread) {}
    /// Puts an item of the mod's among the usable ones. `lock_on`: the lock-on trigger stays the game's while it is
    /// equipped. Again for the same item: the last call's. False: the game has no room or no place for it, or another
    /// mod has the name.
    fn register(&self, _owner: &str, _name: &str, _lock_on: bool) -> bool {
        false
    }
    /// Whether the item is the equipped one.
    fn selected(&self, _owner: &str, _name: &str) -> bool {
        false
    }
    /// Whether the item is equipped and has its triggers, by the game's last read of the controller.
    fn has_triggers(&self, _owner: &str, _name: &str) -> bool {
        false
    }
    /// The number its tile shows, none for a negative one. False: no such item of the mod's.
    fn set_count(&self, _owner: &str, _name: &str, _count: i32) -> bool {
        false
    }
    /// Takes the mod's items away, and gives the game its triggers back: the mod stopped, or may no longer.
    fn drop_owner(&self, _owner: &str) {}
}
