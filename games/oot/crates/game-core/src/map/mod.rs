//! The game's map screens, typed: the pause map and the minimap, the marker layers mods draw on them, the game's own
//! map icons, where things are on screen, and the map cursor.
//!
//! One `UIMapMenuScreen` runs both the minimap and the pause map's pages. Its sites (page set-up, page loaded into
//! the icons, the icon update each drawn frame, the icon-type setter) are core sites in `games/oot/sites.toml`; this
//! module owns their engine callbacks and every offset they use (in [`crate::layout::map`]).
//!
//! The types, and what the API services, the UI's map surface and the modtool fake game build against, are
//! [`game_api::map`]'s; `part.rs` implements it. Every function here is cheap and never blocks: state is gathered by the
//! sites and the frame step, and the per-frame icon work runs in the icon-update site only while something needs it (a
//! layer with markers on the shown page, an override, or the cursor).

pub use game_api::map::*;

mod imp;
mod part;
pub use part::has;

pub use imp::*;
