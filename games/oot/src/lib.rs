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
    romfs: Some(game_core::title_skip::served),
    services: Some(services),
    longshot_chain: Some(grapple_reach::chain),
    pad: Some(pad::read),
    row_play: Some(pad::NOTES),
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
        rules_grapple_reach: Some(rules),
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
            Null
        }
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
        _ => return None,
    }))
}
