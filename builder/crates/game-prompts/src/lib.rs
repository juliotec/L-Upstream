//! The games' own button prompts. A package (`games/<id>`) may have a `prompts/`: its `src/lib.rs` is compiled here as a
//! module by the folder's name, and gives a [`Prompts`], `PROMPTS`: which of the game's files show buttons, and how another
//! controller's are put in them. What every game's would do the same is [`build_assets::prompts`]. A game is added by its
//! folder alone: nothing here, and nothing else in the tree, names one.
//!
//! In that code `crate` is this one, and it may use what this crate's `Cargo.toml` lists.

use build_assets::prompts::Prompts;

include!(concat!(env!("OUT_DIR"), "/packages.rs"));

/// The button prompts of the game with this package: `None` for a game with none, which keeps its own icons.
#[must_use]
pub fn of(id: &str) -> Option<&'static Prompts> {
    GAMES.iter().find(|(game, _)| *game == id).map(|(_, prompts)| *prompts)
}
