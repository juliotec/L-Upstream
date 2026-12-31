//! The games' own rendering. A package (`games/<id>`) may have a `renderer/`: its `src/lib.rs` is compiled here as a module
//! by the folder's name, and gives a [`Package`], `RENDERER`; its shaders are beside it. A game is added by its folder
//! alone: nothing here, and nothing else in the tree, names one.
//!
//! In that code `crate` is this one, and it may use `game-renderer` and nothing else: it sees none of the game's side.

use game_renderer::Package;

include!(concat!(env!("OUT_DIR"), "/packages.rs"));

/// The rendering of the game with this package, as the renderer takes it: `None` for a game with none. One game a run.
#[must_use]
pub fn of(id: &str) -> Option<&'static game_renderer::ffi::LsGameRenderer> {
    GAMES.iter().find(|(game, _)| *game == id).map(|(_, package)| game_renderer::table(package))
}
