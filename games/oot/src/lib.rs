//! The game's own code. A module of `game-code`, which `longshot-game` calls.

use std::rc::Rc;

use api::bindings::GameServices;
use game_api::save::SkipTo;

use super::GameCode;

mod grapple_reach;
mod navi;
mod pad;
mod particles;
mod progress;
mod progress_host;
mod rules;

/// What the game side calls.
pub const CODE: GameCode = GameCode {
    parts: Some(game_core::parts),
    skip_title: Some(skip_title),
    save_read: Some(save_read),
    romfs: Some(|rel, mods| {
        use game_core::title_menu::media::{MUSIC, VIDEO};
        api::title_media::served(rel, VIDEO, MUSIC.stream).or_else(|| game_core::title_skip::served(rel, mods))
    }),
    services: Some(services),
    longshot_chain: Some(grapple_reach::chain),
    pad: Some(pad::read),
    row_play: Some(pad::NOTES),
    shipped_pool: Some(game_core::output::shipped_pool),
    #[cfg(any(test, feature = "fake"))]
    testing: Some(testing),
    ..GameCode::NONE
};

/// The title skipped (the Skip title screen mod's).
fn skip_title(to: SkipTo) {
    match to {
        // (the save slots mod's folders are a run's for good: it sizes its list before any mod starts)
        SkipTo::Save => game_core::title_skip::skip(api::system::loads_at_start("system/save-slots")),
        SkipTo::NewGame => game_core::title_skip::new_game(),
    };
}

/// A slot about to be read: young Epona taken out of an adult's save.
fn save_read(path: &std::path::Path) {
    game_core::fixes::owned_horse::repair_save(path);
}

/// The services of its own part of the mod API (`modapi/schema/`).
fn services() -> GameServices {
    let navi = Rc::new(navi::Navi::default());
    let particles = Rc::new(particles::Particles::default());
    let progress = Rc::new(progress::Progress::default());
    let host = Rc::new(progress_host::ProgressHost::default());
    let rules = Rc::new(rules::Rules::default());
    GameServices {
        all: Rc::new([navi.clone(), particles.clone(), progress.clone(), host.clone(), rules.clone()]),
        navi: Some(navi),
        gfx_particles: Some(particles.clone()),
        particle_rule: Some(particles),
        progress: Some(progress),
        progress_host: Some(host),
        rules: Some(rules.clone()),
        damage_rules: Some(rules.clone()),
        rules_rewards: Some(rules.clone()),
        rules_skips: Some(rules.clone()),
        rules_actor_life: Some(rules.clone()),
        rules_prices: Some(rules.clone()),
        rules_heals: Some(rules.clone()),
        rules_falls: Some(rules.clone()),
        rules_rupees: Some(rules.clone()),
        rules_bottles: Some(rules.clone()),
        rules_grapple_bounces: Some(rules.clone()),
        rules_grapple_reach: Some(rules.clone()),
        rules_song_response: Some(rules),
    }
}

#[cfg(any(test, feature = "fake"))]
fn grapple_materials(args: &serde_json::Value) -> Result<(), String> {
    let names: Vec<_> = args["materials"]
        .as_array()
        .ok_or("expected an array of material names")?
        .iter()
        .map(|n| n.as_str().ok_or("expected a material name"))
        .collect::<Result<_, _>>()?;
    game_core::grapple::materials::test_materials(&names)
}

/// What a mod's test asks of this game's own in the fake game.
#[cfg(any(test, feature = "fake"))]
fn testing(op: &str, args: &serde_json::Value) -> super::Answer {
    use serde_json::Value::Null;
    Some(Ok(match op {
        // (her voice is faked, whatever sites the build has)
        "has" if args.as_str().is_some_and(|name| game_api::is_member(name, "navi")) => true.into(),
        "start" => {
            navi::testing::reset();
            game_core::title_skip::reset();
            game_core::call::message::fake_reset();
            game_core::menus::fake_reset();
            // (the game's sound manager: its music playing, no stop counted)
            game_core::call::music::fake_manager(true);
            // (the asks for events and the settings are the process's: not a game's before this one)
            game_core::events::fake_reset();
            game_core::skip_prompt::testing::set_skip_cinematics(false);
            Null
        }
        // (a text shown: its message box is up until a mod closes it, game.closeMessage)
        "messageBoxUp" => {
            game_core::call::message::fake_box(Some(true));
            Null
        }
        "messageLookups" => game_core::call::message::fake_lookups().into(),
        "messageCloses" => game_core::call::message::fake_closes().into(),
        // (the title's screen, `true`, or the pause screen updated now)
        "screenNow" => {
            game_core::menus::fake_screen_now(args.as_bool() == Some(true));
            Null
        }
        // (a frame of the fake game: its camera shakes count down)
        "frame" => {
            game_core::call::shake::fake_frame();
            Null
        }
        "world" => {
            game_core::skip_prompt::testing::make();
            game_core::events::fake_request();
            // (the camera shake manager, no shake running)
            game_core::call::shake::fake_manager(true);
            Null
        }
        "musicStopped" => game_core::call::music::suspended().into(),
        "naviLines" => {
            navi::testing::set_lines(args);
            Null
        }
        "naviSaid" => navi::testing::said(),
        "allowGrappleBounces" => return Some(grapple_materials(args).map(|()| Null)),
        "grappleReach" => {
            use game_core::grapple::{Tool, reach};
            match args["tool"].as_str() {
                Some("hookshot") => reach::test_percent(Tool::Hookshot).into(),
                Some("longshot") => reach::test_percent(Tool::Longshot).into(),
                _ => return Some(Err("grappleReach: expected hookshot or longshot".into())),
            }
        }
        // (Debug > Skip cinematics; null reads it)
        "skipCinematics" => {
            if let Some(on) = args.as_bool() {
                game_core::skip_prompt::testing::set_skip_cinematics(on);
            }
            game_core::session::skip_cinematics().into()
        }
        // (the same screen as an event of the game's shows and closes; null reads it)
        "skipPromptShown" => {
            if let Some(on) = args.as_bool() {
                game_core::skip_prompt::testing::set_shown(on);
            }
            game_core::skip_prompt::testing::shown().into()
        }
        "allowSkipPrompt" => {
            if args.as_bool() == Some(false) {
                game_core::skip_prompt::testing::lack();
            }
            Null
        }
        "events" => events_asked(),
        "playEvents" => {
            use game_core::events::{Outcome, Refusal};
            let played = args["played"].as_bool().unwrap_or(true);
            let outcome = if played { Outcome::Started } else { Outcome::Refused(Refusal::NotTaken) };
            game_core::events::finish_waiting(outcome).into()
        }
        _ => return None,
    }))
}

/// The events asked for by `game.playEvent` and not sent yet: the fake game's Link has no update to send them.
#[cfg(any(test, feature = "fake"))]
fn events_asked() -> serde_json::Value {
    use game_api::ActorsGame;
    let main = game_sites::MainThread::for_tests();
    let asked = game_core::events::waiting().into_iter().map(|(name, starter)| {
        let key = starter
            .and_then(|r| game_core::Game.at_address(&main, r.address, r.serial))
            .map(|a| format!("{}.{}", a.handle.id, a.handle.generation));
        serde_json::json!({ "name": name, "starter": key })
    });
    serde_json::Value::Array(asked.collect())
}
