//! GAME_NAME's own code: what runs at its hook sites (`games/GAME_ID/sites.toml`). A module of `game-code`, which
//! `longshot-game` calls.

use super::GameCode;

/// What the game side calls.
pub const CODE: GameCode = GameCode {
    // (a site's name and its callback, a `fn(&mut SiteCx) -> i32`: ("racer.fieldOfView", on_field_of_view))
    sites: &[],
    ..GameCode::NONE
};
