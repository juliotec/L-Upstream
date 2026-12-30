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
