//! What the game draws over play: all of it hidden for a mod, one element of it, and a prompt of a mod's in its place.

use game_sites::MainThread;

use crate::Refused;

/// An element a mod may show or hide on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Element {
    /// The small map of play, never the pause menu's.
    Minimap,
    /// The picture of a D-pad direction's shortcut.
    Dpad(Direction),
    /// The lock-on cursor.
    LockOn,
}

/// A direction of the D-pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Up.
    Up,
    /// Down.
    Down,
    /// Left.
    Left,
    /// Right.
    Right,
}

impl Element {
    /// The element of that name of the API's (`setHudVisibility`).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "minimap" => Self::Minimap,
            "lockOn" => Self::LockOn,
            "dpadUp" => Self::Dpad(Direction::Up),
            "dpadDown" => Self::Dpad(Direction::Down),
            "dpadLeft" => Self::Dpad(Direction::Left),
            "dpadRight" => Self::Dpad(Direction::Right),
            _ => return None,
        })
    }
}

/// Where the shot the player aims would land, for a mark drawn in the world there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotMark {
    /// The place, no nearer to the eye than a mark is easy to look at.
    pub at: [f32; 3],
    /// How far that is from the eye drawn from, in metres.
    pub away: f32,
    /// The drawn picture's right, a unit vector.
    pub right: [f32; 3],
    /// The drawn picture's up, a unit vector.
    pub up: [f32; 3],
    /// How much ammunition is left for it, where the game says so beside its own mark.
    pub ammo: Option<u32>,
}

/// A game's HUD. Main thread, but for [`HudGame::shown`] and [`HudGame::icon`].
pub trait HudGame: Send + Sync {
    /// Whether this build of the game can hide it.
    fn can_hide(&self) -> bool {
        false
    }
    /// All of it hidden, or put back as the game has it. False: it cannot be now.
    fn hide(&self, _main: &MainThread, _on: bool) -> bool {
        false
    }
    /// Whether the game shows it now, a mod's hide aside (`None`: not read).
    fn shown(&self) -> Option<bool> {
        None
    }
    /// Whether this build of the game has the element, to show or hide.
    fn has_element(&self, _element: Element) -> bool {
        false
    }
    /// The element shown or hidden for a mod from now on; `None`: the game's again.
    fn element(&self, _element: Element, _visible: Option<bool>) {}
    /// Each frame. `hidden`: a mod has all of it hidden.
    fn frame(&self, _main: &MainThread, _hidden: bool) {}
    /// Each frame while a mark for the player's shot is wanted in the headset's Third person, and once more with `on`
    /// false as it no longer is: where it belongs now. While it can be shown, the game's own flat mark is hidden.
    fn shot_mark(&self, _main: &MainThread, _on: bool) -> Option<ShotMark> {
        None
    }
    /// The player aims what [`HudGame::shot_mark`] marks, wanted or not.
    fn shot_aimed(&self) -> bool {
        false
    }
    /// Where the centre of a hidden shortcut's picture would be, across and down the game's picture (0 to 1).
    fn icon(&self, _direction: Direction) -> Option<[f32; 2]> {
        None
    }
    /// The game's prompt for `button` names a mod's `command` from now on, in place of what the game asks.
    fn prompt(&self, _button: &str, _command: &str) -> Result<(), Refused> {
        Err(Refused::NotAvailable)
    }
    /// The prompt is the game's again.
    fn clear_prompt(&self) {}
}
