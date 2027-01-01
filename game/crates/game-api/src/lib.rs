//! What the mod API asks of a game: a trait for each part a game may have, and the plain types it speaks in. The API's
//! services call [`GameParts`]; a game's code implements the traits (`games/<id>`, given to `game-code`).

use std::sync::Arc;

pub mod actors;
pub mod camera;
pub mod clock;
pub mod events;
pub mod fade;
pub mod flows;
pub mod hud;
pub mod lock_on;
pub mod map;
pub mod message;
pub mod music;
pub mod nav;
pub mod rays;
pub mod save;
pub mod skip_prompt;
pub mod state;
pub mod title_menu;
pub mod usables;

pub use actors::ActorsGame;
pub use camera::CameraGame;
pub use clock::ClockGame;
pub use events::EventsGame;
pub use fade::FadeGame;
pub use flows::FlowsGame;
pub use hud::HudGame;
pub use lock_on::LockOnGame;
pub use map::MapGame;
pub use message::MessageGame;
pub use music::MusicGame;
pub use nav::NavGame;
pub use rays::RaysGame;
pub use save::SaveGame;
pub use skip_prompt::SkipPromptGame;
pub use state::StateGame;
pub use title_menu::TitleMenuGame;
pub use usables::UsablesGame;

/// The parts of the running game the services reach it through.
#[derive(Clone)]
pub struct GameParts {
    /// Whether this build of the game has the API feature of that name (`"nav.path"`), asked for each feature that is not
    /// Longshot's own. The answers are kept: it is not asked at every call.
    pub has: fn(&str) -> bool,
    /// Its live actors.
    pub actors: Arc<dyn ActorsGame>,
    /// Its camera.
    pub camera: Arc<dyn CameraGame>,
    /// Its time of day.
    pub clock: Arc<dyn ClockGame>,
    /// Its screen fade.
    pub fade: Arc<dyn FadeGame>,
    /// Its events, started by name.
    pub events: Arc<dyn EventsGame>,
    /// Its event flows.
    pub flows: Arc<dyn FlowsGame>,
    /// What it draws over play.
    pub hud: Arc<dyn HudGame>,
    /// Its lock-on.
    pub lock_on: Arc<dyn LockOnGame>,
    /// Its map screens.
    pub map: Arc<dyn MapGame>,
    /// Its own music.
    pub music: Arc<dyn MusicGame>,
    /// Its message box.
    pub message: Arc<dyn MessageGame>,
    /// Its navmesh.
    pub nav: Arc<dyn NavGame>,
    /// Rays against its collision.
    pub rays: Arc<dyn RaysGame>,
    /// Its saves.
    pub save: Arc<dyn SaveGame>,
    /// Its skip prompt.
    pub skip_prompt: Arc<dyn SkipPromptGame>,
    /// What it is doing.
    pub state: Arc<dyn StateGame>,
    /// Its title menu.
    pub title_menu: Arc<dyn TitleMenuGame>,
    /// Its item button, for the mods' own usable items.
    pub usables: Arc<dyn UsablesGame>,
}

/// A game with none of the parts.
impl Default for GameParts {
    fn default() -> Self {
        Self {
            has: |_| false,
            actors: Arc::new(NoGame),
            camera: Arc::new(NoGame),
            clock: Arc::new(NoGame),
            fade: Arc::new(NoGame),
            events: Arc::new(NoGame),
            flows: Arc::new(NoGame),
            hud: Arc::new(NoGame),
            lock_on: Arc::new(NoGame),
            map: Arc::new(NoGame),
            music: Arc::new(NoGame),
            message: Arc::new(NoGame),
            nav: Arc::new(NoGame),
            rays: Arc::new(NoGame),
            save: Arc::new(NoGame),
            skip_prompt: Arc::new(NoGame),
            state: Arc::new(NoGame),
            title_menu: Arc::new(NoGame),
            usables: Arc::new(NoGame),
        }
    }
}

struct NoGame;

impl ActorsGame for NoGame {}
impl CameraGame for NoGame {}
impl ClockGame for NoGame {}
impl FadeGame for NoGame {}
impl EventsGame for NoGame {}
impl FlowsGame for NoGame {}
impl HudGame for NoGame {}
impl LockOnGame for NoGame {}
impl MapGame for NoGame {}
impl MusicGame for NoGame {}
impl MessageGame for NoGame {}
impl NavGame for NoGame {}
impl RaysGame for NoGame {}
impl SaveGame for NoGame {}
impl SkipPromptGame for NoGame {}
impl StateGame for NoGame {}
impl TitleMenuGame for NoGame {}
impl UsablesGame for NoGame {}

/// Why a game refused a call: the mod API's error of the same name, with what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The game, or this build of it, has it not.
    NotAvailable,
    /// What was given is not what the game takes.
    Argument(String),
    /// As many as there may be are there already.
    Limit(String),
    /// Not now.
    Context(String),
}

/// Whether `name` is `prefix` or one of its members (`prefix.*`).
#[must_use]
pub fn is_member(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_is_named_after_its_prefix() {
        assert!(is_member("map", "map") && is_member("map.layer", "map") && is_member("map.layer.file", "map.layer"));
        assert!(!is_member("mapper", "map") && !is_member("map", "map.layer"));
        assert!(map::is_feature("map.layer") && map::is_feature("ui.surface.map") && !map::is_feature("ui.surface"));
    }
}
