//! One read of the controller, as a game's own rules see it ([`GameCode::pad`](crate::GameCode::pad)).

/// The controller as the host read it, the player's controls and their Toggles applied. The rules change what the game is
/// given in place: `buttons` and `stick`; and give the cheats what they took from those.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // (each is a fact of its own)
pub struct PadRead {
    /// The game's buttons (`host_sys::input`'s HID bits).
    pub buttons: u64,
    /// Left x, left y, right x, right y, each -32767 to 32767.
    pub stick: [i32; 4],
    /// The flight cheat's input, 0 none: the left stick's x and y and the climb (1, 0, -1), 16 bits each.
    pub flight: u64,
    /// The free camera's sticks, 16 bits each in `stick`'s order; 0 none.
    pub camera: u64,
    /// The free camera's height: 1 up, -1 down.
    pub camera_height: i32,
    /// A screen of the game's own menus is up: the sticks are its own.
    pub own_menu: bool,

    /// The right stick as the gamepads gave it, 0 where they gave none: `stick` holds something else where a mouse, a key
    /// or a script went past it.
    pub pads_right: [i32; 2],
    /// The game's buttons the gamepads press, by the player's bindings, before the Toggles.
    pub pads: u64,
    /// The left stick as the gamepads gave it.
    pub pads_left: [i32; 2],
    /// The game's buttons everything else presses: the keys, the mouse, a script.
    pub rest: u64,
    /// The sticks as everything else tilts them, in `stick`'s order.
    pub rest_stick: [i32; 4],
    /// How far the trigger on ZR is pulled, 0 to 1000.
    pub zr_pull: i32,
    /// ZR fell because what held it is gone (another source of input, a VR hand), not because the player let go.
    pub zr_lost: bool,
    /// The Insert menu or a mod's window has the input.
    pub menu_open: bool,
    /// One of the game's windows is in front.
    pub front: bool,
    /// The player's devices do not reach the game: the menu open, or the window behind another one.
    pub away: bool,
    /// A script or the control bridge alone plays this read.
    pub script: bool,
    /// Plus or Minus went down at this read.
    pub pause: bool,
    /// The Sprint row is on.
    pub sprint: bool,
    /// Sprint's Toggle is on.
    pub sprint_toggle: bool,
    /// Sprint's key or gamepad input is held.
    pub sprint_down: bool,
    /// What holds it is the left stick's press alone.
    pub sprint_l3: bool,
    /// Moves on each time Sprint's control is reset.
    pub sprint_resets: u32,
}

/// The settings by key, as the Insert menu reads and sets them: a toggle 0 or 1, 0 for one that is not there.
#[derive(Debug, Clone, Copy)]
pub struct Rows {
    /// A setting's value now.
    pub get: fn(&str) -> i32,
    /// Sets one, from the game's next frame on.
    pub set: fn(&str, i32),
    /// Whether a keybind's key, or its controller's button or chord, is down now, for the game.
    pub held: fn(&str) -> bool,
}

/// Rows of the controls that play a button of the game's themselves while it waits for just those buttons
/// ([`GameCode::row_play`](crate::GameCode::row_play)): a row's input may be another control's too, plays its own button alone
/// for as long, and may be a way of the right stick.
#[derive(Debug, Clone, Copy)]
pub struct RowPlay {
    /// The rows and the button each plays, by their settings' names after `bind_`.
    pub rows: &'static [(&'static str, &'static str)],
    /// Whether the game waits now. Any thread.
    pub waits: fn() -> bool,
    /// The same, asked once at each read of the controller: a wait the game left behind is over by it.
    pub poll: fn() -> bool,
    /// One read: the rows' buttons held in what the game is given (HID bits), and whether it listens on the microphone.
    pub read: fn(u64, bool),
}
