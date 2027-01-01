//! What the mod API reaches of this game ([`game_api::GameParts`]). Each part's trait is implemented for [`Game`] beside
//! the code it calls.

use std::sync::Arc;

use game_api::GameParts;

/// This game, as the mod API's traits see it.
#[derive(Debug, Clone, Copy)]
pub struct Game;

/// Every part of this game.
#[must_use]
pub fn parts() -> GameParts {
    GameParts {
        has: crate::features::has,
        actors: Arc::new(Game),
        camera: Arc::new(Game),
        clock: Arc::new(Game),
        fade: Arc::new(Game),
        events: Arc::new(Game),
        flows: Arc::new(Game),
        hud: Arc::new(Game),
        lock_on: Arc::new(Game),
        map: Arc::new(Game),
        music: Arc::new(Game),
        message: Arc::new(Game),
        nav: Arc::new(Game),
        rays: Arc::new(Game),
        save: Arc::new(Game),
        skip_prompt: Arc::new(Game),
        state: Arc::new(Game),
        title_menu: Arc::new(Game),
        usables: Arc::new(Game),
    }
}
