//! The game's skip prompt's screen (`UIEventSkipScreen`), as `crate::skip_prompt` reads and drives it. Its fields are
//! the build's rows ([`ROWS`]: `{ field = <offset> }` entries of games/oot/sites.toml, read of build e0f3ccfa, the
//! event skip controller's own reads of them); what every UI screen has is the core's ([`crate::layout::map`]'s
//! screen state, [`crate::call::ring::open`]'s open).

use crate::locations::Location;

/// The prompt's screen's layout name, by whose hash (`crate::flags::hash`) the screens' index finds it.
pub const SCREEN_NAME: &[u8] = b"EventSkip_00";
/// The kind the controller shows on a press (3 is the one it shows by itself as an event begins).
pub const KIND_ON_PRESS: u32 = 9;

/// The rows the prompt reads: the screen's guide kind (what the controller's `f_833fbed0` writes, a u32) and the
/// screen's own close in its table (`(screen, -1)` plays its Out).
pub const ROWS: [Location; 2] = [Location::skip_guideKind, Location::ui_screenClose];
