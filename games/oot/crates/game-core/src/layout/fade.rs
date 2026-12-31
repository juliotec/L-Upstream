//! The layout of the game's screen fade: the UI layout its flows' `EventEventFadeOut` / `EventEventFadeIn` steps play
//! (build e0f3ccfa; `crate::call::fade` uses it, its functions named locations `fade.*`).

use crate::mem::Field;

/// The fade layout's hash, its name in the UI manager's lookup.
pub const FADE_HASH: u64 = 0xf745_0aa2;
/// Of the layout's vtable: its open (the screen goes to the colour; mode 1 played, 3 at once).
pub const VT_OPEN: u64 = 0x28;
/// ... its close (the screen comes back; mode -1 played, -4 at once).
pub const VT_CLOSE: u64 = 0x30;
/// Of the layout: its state byte, 0 never shown or closed at once, 1 opening, 2 shown, 3 closing (as seen in game).
pub const STATE: Field<u8> = Field::new(0x1a6);
/// ... its request byte, taken at its next update: above 0 an open asked for, below 0 a close, 0 none. The vtable's
/// open (`f_804d6100`) keeps the higher of the pending request and its own, its close (`f_802f6990`) the lower, so a
/// close asked while an open is pending replaces it.
pub const REQUEST: Field<i8> = Field::new(0x1a5);
/// ... its animator (`fade.set` hands it to `fade.animFind` with the name "Color").
pub const ANIMATOR: Field<u64> = Field::new(0x28);
/// Of an animation controller: its frame's holder; the frame is the f32 at [`FRAME`] of it. The colour animation's
/// frame is the fade's colour preset (0 black, 1 white), which `fade.set` sets unless the fade is opening.
pub const FRAME_HOLDER: Field<u64> = Field::new(0x20);
/// ... the frame (f32).
pub const FRAME: Field<f32> = Field::new(0x18);
