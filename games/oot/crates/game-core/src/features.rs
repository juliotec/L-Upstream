//! Which features of the mod API this game has in the build that runs: each by the hook sites it works through, and by
//! what the build's tables name.

use game_api::{is_member, map as map_api};

use crate::actors::Features as Actors;
use crate::nav;

fn player_has(bit: u32) -> bool {
    crate::player::features() & bit == bit
}

/// Where the game sets Link's controller's speed, each path of his walk, run and swim: `player.setSpeedRate` scales
/// them all, so it is here only when every one is placed (a build placing some would leave some paths unscaled).
const SPEED_SITES: [&str; 4] =
    ["player.speedMove", "player.speedMoveOther", "player.speedSet", "player.speedSetComponent"];

const FLOW_SITES: [&str; 2] = [crate::flows::SITE_QUERY, crate::flows::SITE_ACTION];

/// Whether this build places the site `site` ([`game_sites::placed`]); a unit test may stand a placement of its own in
/// for this thread (`with_placed` in this file's tests), as no fake build places some of a feature's sites and not
/// others.
fn placed(site: &str) -> bool {
    #[cfg(test)]
    if let Some(p) = tests::PLACED.with(std::cell::Cell::get) {
        return p(site);
    }
    game_sites::placed(site)
}

fn actors_have(f: Actors) -> bool {
    crate::actors::features().contains(f)
}

fn scale_has(k: crate::rules::ScaleKind) -> bool {
    crate::rules::scale_features().contains(&k)
}

/// Whether this build has the API feature `name`.
#[must_use]
pub fn has(name: &str) -> bool {
    let sites = sites_of(name);
    if !sites.is_empty() && !sites.iter().any(|s| placed(s)) {
        return false;
    }
    let items = crate::items::features();
    let rules = crate::rules::features();
    match name {
        "audio.stopMusic" | "audio.musicStopped" => crate::call::music::available(),
        "game.flowStep" => FLOW_SITES.iter().all(|s| placed(s)),
        "game.songbookPreview" => crate::songbook::available(),
        // (all of its sites, not any of them)
        "game.pauseMenu.addPage" => crate::menus::pause_pages::pages_available(),
        "game.pauseMenu.addFooterButton" => crate::menus::pause_pages::footer_available(),
        "game.pauseMenu" | "game.pauseMenu.addButton" => crate::pause_buttons::available(),
        "game.titleMenu" | "game.titleMenu.replaceButton" => crate::title_menu::available(),
        // (a texture replaced and a file served by this package, no menu hook needed)
        "game.titleMenu.setLogo"
        | "game.titleMenu.resetLogo"
        | "game.titleMenu.setVideo"
        | "game.titleMenu.resetVideo"
        | "game.titleMenu.setMusic"
        | "game.titleMenu.resetMusic" => true,
        // (a mod's own entry: the text box's class and the list's fields; the menu screens' update checked above)
        "game.titleMenu.setEntry"
        | "game.titleMenu.removeEntry"
        | "game.titleMenu.setCapture"
        | "game.titleMenu.entry"
        | "game.titleMenu.entryPressed"
        | "game.titleMenu.entryFocusChanged" => crate::title_menu::entry::available(),
        "game.flags"
        | "game.flags.get"
        | "game.flags.has"
        | "game.flags.placement"
        | "game.flags.getMany"
        | "game.flags.placements"
        | "game.flags.evaluate"
        | "game.flags.enumValue"
        | "game.flags.enumValues"
        | "game.flags.getFloat"
        | "game.flags.getArray"
        | "game.flags.enumArray"
        | "game.flags.text"
        | "game.flags.exists"
        | "game.flags.kind"
        | "game.flagChanged"
        | "game.flagsChanged"
        | "game.paused"
        | "game.skipsCutscenes"
        | "game.eventStarted"
        | "game.eventEnded"
        | "game.songPlayed"
        | "game.state"
        | "game.state.timeOfDay"
        | "game.hourPassed"
        | "game.saveWriting"
        | "game.mapLoading"
        | "game.mapLoaded" => true,
        "game.textShown" => crate::texts::features() & crate::texts::ON != 0,
        // (the map hold: the after-load graph waits on the game's flags)
        "game.holdMap" | "game.flags.set" => crate::locations::Location::flags_setBool.func().is_some(),
        "game.flags.set.enum" => crate::locations::Location::flags_setEnum.func().is_some(),
        "game.skipPrompt" => crate::skip_prompt::available(),
        "game.playEvent" => crate::call::travel::has_event_request(),
        "game.fadeOut" | "game.fadeIn" | "game.fadeState" => crate::call::fade::available(),
        // (the box is looked for only where the pauses are read: a build that cannot read them never answers)
        "game.closeMessage" => {
            crate::call::message::available() && crate::pause::features() & crate::pause::feature::READ != 0
        }
        "game.messageShown" => {
            crate::call::message::shown_available() && crate::pause::features() & crate::pause::feature::READ != 0
        }
        "game.pause" => crate::pause::features() & crate::pause::feature::HOLD != 0,
        "player" | "player.state" => player_has(crate::player::field::PRESENT),
        "player.magic" => crate::magic::read_available(),
        "player.refillMagic" => crate::magic::refill_available(),
        "player.setFullMagicHighlight" => crate::magic::highlight_available(),
        "player.state.position" => player_has(crate::player::field::POS),
        "player.state.velocity" => player_has(crate::player::field::VEL),
        "player.state.life" => player_has(crate::player::field::LIFE),
        // (Link's defeat is the hit actors.damage makes, on his own actor)
        "player.kill" => actors_have(Actors::DAMAGE | Actors::LIFE),
        "player.state.maxLife" => player_has(crate::player::field::MAX_LIFE),
        "player.state.rupees" => player_has(crate::player::field::RUPEES),
        "player.state.maxRupees" => player_has(crate::player::field::WALLET),
        "player.state.skulltulas" => player_has(crate::player::field::TOKENS),
        "player.state.heartPieces" => player_has(crate::player::field::PIECES),
        "player.state.airPeakY" => player_has(crate::player::field::AIR_PEAK),
        // (Link's actor, named through the list)
        "player.actor" => player_has(crate::player::field::PRESENT) && actors_have(Actors::LIST),
        // (the attention system's variable named in this build; the actor named through the list)
        "player.target" => player_has(crate::player::field::TARGET) && actors_have(Actors::LIST),
        // (Navi's owner and class named in this build; the actor named through the list)
        "player.attention" => player_has(crate::player::field::ATTENTION) && actors_have(Actors::LIST),
        // (the attention component's class and the game's clear of its candidates named in this build)
        "player.blockLockOn" => player_has(crate::player::field::PRESENT) && crate::player::block_lock_on_available(),
        "player.blockLockOnGuard" => {
            player_has(crate::player::field::PRESENT) && crate::lock_on_guard::SITES.iter().all(|s| placed(s))
        }
        // (the attention system's update named in this build; the actor named through the list)
        "player.preferTarget" | "player.clearPreferredTarget" => {
            crate::player::prefer_target_available() && actors_have(Actors::LIST)
        }
        "player.resetAirPeak" => player_has(crate::player::field::PRESENT | crate::player::field::AIR_PEAK),
        "player.set" => {
            use crate::player::field as p;
            player_has(p::LIFE | p::MAX_LIFE | p::RUPEES)
        }
        "player.setPosition" => player_has(crate::player::field::PRESENT) && actors_have(Actors::WRITE_POS),
        "player.provideStat" => player_has(crate::player::field::PIECES),
        "player.setSpeedRate" | "player.clearSpeedRate" => {
            player_has(crate::player::field::PRESENT) && SPEED_SITES.iter().all(|s| placed(s))
        }
        // (his gait is classed at the same four sites, against his run: the build's speeds known)
        "player.state.gait" => {
            player_has(crate::player::field::PRESENT)
                && crate::debug::speeds_known()
                && SPEED_SITES.iter().all(|s| placed(s))
        }
        "player.speeds" => player_has(crate::player::field::PRESENT) && crate::debug::speeds_known(),
        "player.state.rolling" => player_has(crate::player::field::ROLLING),
        // (his rolls started at its sites, on the build whose actions' numbers are known)
        "player.roll" => player_has(crate::player::field::ROLLING) && crate::roll::available(),
        // (his rolls told by his action, scaled where his animations advance)
        "player.setRollRate" | "player.clearRollRate" => {
            player_has(crate::player::field::ROLLING) && crate::anim::features().rate
        }
        "player.setAge.keepPosition" => {
            has("player.setAge.whileHere")
                && placed("player.arrival")
                && placed("player.creation")
                && actors_have(Actors::WRITE_POS)
                && crate::locations::Location::flags_setBool.func().is_some()
                && crate::locations::Location::spawn_setMatrix.func().is_some()
                && actors_have(Actors::WRITE_POS_EXACT)
                && player_has(crate::player::field::POS)
        }
        "player.setAge.whileHere" | "world.travel.whileHere" => {
            use crate::locations::Location;
            // These are build placements. The player and managers themselves need only be live when asked.
            placed("player.update")
                && placed("menu.update")
                && Location::actors_vtable.addr() != 0
                && Location::flags_manager.addr() != 0
                && Location::state_eventMgr.addr() != 0
                && player_has(crate::player::field::PRESENT)
        }
        "world.setTime" => crate::debug::clock_settable(),
        "world.holdTime" | "world.setTimeScale" | "world.timeScale" => crate::video::clock_rate_settable(),
        "player.setAge"
        | "world"
        | "world.destinations"
        | "world.travel"
        | "world.travelTo"
        | "world.travel.starter"
        | "world.states"
        | "world.state"
        | "world.setState" => true,
        // (the query, its filter and both step sites found in this build: crate::rays)
        "world.ray" => crate::rays::features() & crate::rays::ON != 0,
        // (and the game's every-hit ray query: its constructor, its hit list's vtable and clear)
        "world.rayAll" => crate::rays::features() & crate::rays::ALL != 0,
        _ if matches!(name, "world.cast" | "world.overlap") => crate::rays::features() & crate::rays::SHAPES != 0,
        // (the catalogue ships with Longshot; its states read flags every build has)
        "progress" | "progress.catalogue" | "progress.lists" | "progress.details" | "progress.text"
        | "progress.states" | "progress.changed" => true,
        _ if name == "benchmark.noon" || is_member(name, "storage.saves") || is_member(name, "storage.save") => true,
        n if n == "progressHost" || n.starts_with("progressHost.") => true,
        "items" => items.checked || items.granted || items.give || items.held,
        "items.checked" | "items.checksReset" => items.checked,
        "items.granted" => items.granted,
        "items.grant" | "items.pending" | "items.remove" => items.give,
        "items.held" => items.held,
        "items.equipmentEligible" | "items.setEquipment" | "items.clearEquipment" => crate::gear::available(),
        "items.equipmentWorn" | "items.equipmentChanged" => crate::gear::available(),
        "items.equipmentConfirmed" => crate::gear::cards::available(),
        "items.setClearOnReselect" => crate::gear::cards::available() && crate::gear::cards::can_clear(),
        "items.setEquipmentWorn" | "items.setAccessoryWorn" => crate::gear::wear_available(),
        "items.nativeItemEligible" | "items.nativeItemSelected" | "items.selectNativeItem" => {
            crate::quick_select::selection_available()
        }
        "items.setQuickSelectHidden" => crate::quick_select::filter_available(),
        "items.registerUsable"
        | "items.registerUsable.lockOn"
        | "items.isSelected"
        | "items.hasTriggers"
        | "items.setUsableCount" => crate::equipment::available(),
        "content.item.independentSlot" => crate::equipment::independent_slots_available(),
        "content.particleLimit" => crate::particles::limit_available(),
        // (the content stage makes the rest of this game's files)
        _ if is_member(name, "content") => true,
        // (the game's own screen effects: every site and the programs' picker)
        "gfx.setPost" => crate::postfx::available(),
        _ if is_member(name, "gfx.particles") => crate::particles::available(),
        "ui.hud.lockOn" => crate::hud::lock_on::available(),
        // (the HUD to draw under and the game's own pictures: in every build)
        "ui.hud.underGameHud" | "ui.buttonPrompt.gameIcon" | "ui.icon.commonTexture" => true,
        "rules" | "rules.remove" => {
            rules.damage
                || rules.spawn
                || crate::grapple::placed()
                || crate::grapple::reach::placed()
                || crate::song_response::placed()
        }
        "rules.damageTaken" | "rules.damageTaken.add" | "rules.damageDealt" | "rules.damageDealt.add" => rules.damage,
        "rules.actorLife" | "rules.actorLife.add" => rules.spawn,
        "rules.skips" | "rules.skips.add" => true,
        "rules.songResponse" | "rules.songResponse.add" => crate::song_response::placed(),
        "rules.grappleBounces" | "rules.grappleBounces.add" => crate::grapple::placed(),
        "rules.grappleBounces.add.material" => crate::grapple::material_placed(),
        "rules.grappleReach" | "rules.grappleReach.add" | "rules.grappleReach.addExtreme" => {
            crate::grapple::reach::placed()
        }
        "rules.rewards" | "rules.rewards.add" => crate::rewards::features(),
        "rules.heals" | "rules.heals.add" => scale_has(crate::rules::ScaleKind::Heal),
        "rules.falls" | "rules.falls.add" => scale_has(crate::rules::ScaleKind::Fall),
        "rules.rupees" | "rules.rupees.add" => scale_has(crate::rules::ScaleKind::Rupees),
        "rules.bottles" | "rules.bottles.add" => crate::rewards::bottles_features(),
        "rules.prices" | "rules.prices.add" => crate::rewards::prices_features(),
        "actors"
        | "actors.list"
        | "actors.info"
        | "actors.alive"
        | "actors.spawned"
        | "actors.removed"
        | "actors.lifted"
        | "actors.thrown"
        | "actors.dropped"
        | "actors.lifted.lifter" => actors_have(Actors::LIST),
        "actors.died" => actors_have(Actors::LIFE),
        "actors.setLife" => actors_have(Actors::WRITE_LIFE),
        "actors.damage" => actors_have(Actors::DAMAGE),
        "actors.setPosition" => actors_have(Actors::WRITE_POS),
        "actors.setRotation" => actors_have(Actors::WRITE_ROT),
        "actors.setVelocity" => actors_have(Actors::WRITE_VEL),
        "actors.setVisible" => actors_have(Actors::WRITE_SHOWN),
        "actors.light" => actors_have(Actors::LIGHT),
        "actors.info.target" => actors_have(Actors::LIST | Actors::TARGET),
        "actors.info.behaviour" => actors_have(Actors::LIST | Actors::BEHAVIOUR),
        // (Longshot's own note of who directs whom: the list alone)
        "actors.direct" | "actors.letGo" | "actors.info.directedBy" => actors_have(Actors::LIST),
        "actors.attach" | "actors.detach" | "actors.attached" => crate::attach::features() && actors_have(Actors::LIST),
        "actors.answer" => crate::queries::features() != 0 && actors_have(Actors::LIST),
        "actors.materials" | "actors.setMaterialVisible" | "actors.hideByFile" => {
            crate::materials::features() && actors_have(Actors::LIST)
        }
        "actors.pose" | "actors.poseBone" | "actors.setPose" | "actors.clearPose" => {
            crate::pose::features().pose && actors_have(Actors::LIST)
        }
        "actors.freeze" => crate::pose::features().hold && actors_have(Actors::LIST),
        "actors.animation" | "actors.faceNames" => crate::anim::features().read && actors_have(Actors::LIST),
        // (the keys are read of the live table; a play is a write of its own, made through the game's play by name)
        "actors.sounds" => actors_have(Actors::LIST),
        "actors.playSound" => actors_have(Actors::LIST | Actors::SOUND),
        "actors.play" | "actors.expression" | "actors.setAnimVar" | "actors.stopAnimation" => {
            crate::anim::features().ask && actors_have(Actors::LIST)
        }
        "actors.setAnimRate" | "actors.clearAnimRate" => crate::anim::features().rate && actors_have(Actors::LIST),
        "actors.setAnimationRules" | "actors.clearAnimationRules" | "actors.animated" => {
            crate::anim::features().hook && actors_have(Actors::LIST)
        }
        "actors.damaged" => actors_have(Actors::LIFE) && rules.damage,
        "actors.guarded" => actors_have(Actors::LIFE),
        "actors.spawn" | "actors.remove" => crate::spawn::features().spawn && actors_have(Actors::LIST),
        "actors.despawn" => crate::spawn::features().despawn && actors_have(Actors::LIST),
        "camera"
        | "camera.state"
        | "camera.state.fov"
        | "camera.override"
        | "camera.setFovScale"
        | "camera.override.near"
        | "camera.override.roll"
        | "camera.override.lens" => true,
        // (a build placing some of a switch's sites would stop some of the camera's turns and not others)
        "camera.setAutoTurn" | "camera.setLockOnMode" => sites.iter().all(|s| placed(s)),
        "camera.override.drivePlayerFacing" => placed("camera.view"),
        "camera.override.collide" => crate::rays::features() & crate::rays::ON != 0,
        "camera.shake" | "camera.stopShake" | "camera.shakeRunning" => crate::call::shake::available(),
        "camera.follow" => actors_have(Actors::LIST),
        "nav" | "nav.closest" => nav::features() & nav::CLOSEST != 0,
        "nav.path" => nav::features() & nav::PATH != 0,
        _ if map_api::is_feature(name) || game_api::is_member(name, "navi") => crate::map::has(name),
        _ => false,
    }
}

/// The hook sites a feature works through, any one of them enough (a feature its build's site table places none of
/// is absent: its functions may be in the build, but no hook calls them). Empty: it needs none of these.
fn sites_of(name: &str) -> &'static [&'static str] {
    let member = |prefix: &str| is_member(name, prefix);
    match name {
        _ if member("rules.damageTaken") || member("rules.damageDealt") => &["rules.lifeHit"],
        _ if member("rules.actorLife") => &["rules.lifeInitMax", "rules.lifeInit"],
        _ if member("rules.heals") => &["rules.heal"],
        _ if member("rules.falls") => &["rules.fall"],
        _ if member("rules.rupees") => &["rules.rupees"],
        _ if member("rules.rewards") => &["rewards.drop", "rewards.dropOther", "rewards.content", "rewards.gift"],
        _ if member("rules.prices") => &["rules.price", "rules.priceOther"],
        _ if member("rules.bottles") => &["rules.bottle"],
        "actors.setLife"
        | "actors.damage"
        | "actors.setPosition"
        | "actors.setRotation"
        | "actors.setVelocity"
        | "actors.setVisible"
        | "player.kill"
        | "player.resetAirPeak" => &["actors.write"],
        "actors.attach" | "actors.detach" | "actors.attached" => &["actors.bind"],
        "actors.answer" => &["actors.answers.isDead", "actors.answers.isThrown", "actors.answers.isPutAway"],
        "actors.light" => &["actors.lights"],
        "actors.pose" | "actors.poseBone" | "actors.setPose" | "actors.clearPose" => {
            &["actors.pose", "actors.poseInline", "actors.poseLoop", "actors.poseCall", "actors.poseCallOther"]
        }
        "actors.freeze" => &["actors.hold"],
        "actors.setMaterialVisible" | "actors.hideByFile" => &["actors.material"],
        // (Link's speed rate scales the speeds the game sets on his controller at these sites, as Movement speed does:
        //  all four are needed, `has` checks that; any one here only lets that check run)
        "player.setSpeedRate" | "player.clearSpeedRate" | "player.state.gait" => &SPEED_SITES,
        // (the mods' preferred target is taken where the attention system picks Link's lock-on)
        "player.preferTarget" | "player.clearPreferredTarget" => &["player.lockOnPick"],
        "player.roll" => &[
            "player.rollButton",
            "player.rollPrompt",
            "player.rollStart",
            "player.rollEnter",
            "player.rollStick",
            "player.rollTurn",
        ],
        // (his guard at a lock-on held down: every site of it, or he would half guard; `has` checks that)
        "player.blockLockOnGuard" => &crate::lock_on_guard::SITES,
        "player.setRollRate" | "player.clearRollRate" => &["actors.animAdvance"],
        "actors.play" | "actors.expression" | "actors.setAnimVar" | "actors.stopAnimation" => &["actors.animate"],
        "actors.setAnimRate" | "actors.clearAnimRate" => &["actors.animAdvance"],
        "actors.setAnimationRules" | "actors.clearAnimationRules" | "actors.animated" => &["actors.animPlay"],
        // (the spawner works from Link's update, player.update: not the actors' own site)
        "actors.spawn" | "actors.remove" | "actors.despawn" => &[],
        // (a blocked hit: the game's guard function, noted by the core's own site)
        "actors.guarded" => &["actors.guard"],
        _ if member("actors") => &["actors.update"],
        // (the title list's entry: shown and read from the menu screens' update)
        "game.titleMenu.setEntry"
        | "game.titleMenu.removeEntry"
        | "game.titleMenu.setCapture"
        | "game.titleMenu.entry"
        | "game.titleMenu.entryPressed"
        | "game.titleMenu.entryFocusChanged" => &["menu.update"],
        "items.checked" | "items.grant" | "items.pending" | "items.remove" => &["items.pouchAdd"],
        "items.granted" => &["items.pouchAdded"],
        "camera.override.near" => &["camera.lens"],
        "camera.setFovScale" => &["camera.lens"],
        // (all of each are needed, `has` checks that)
        "camera.setAutoTurn" => &crate::camera::turn::AUTO_TURN_SITES,
        "camera.setLockOnMode" => &crate::camera::turn::LOCK_ON_SITES,
        "camera.override.drivePlayerFacing" => &["camera.update"],
        "camera.override.roll" => &["camera.view"],
        "camera.override.lens" => &["camera.lens", "jitter.viewRows", "jitter.viewRowX", "jitter.viewRowY"],
        "camera.override.collide" => &["physics.stepped", "physics.steppedOther"],
        "game.flowStep" => &FLOW_SITES,
        "game.songPlayed" => &["ocarina.melody"],
        // (the effect links' name read, where the mods' rules give an effect another's name or none)
        _ if member("gfx.particles") => crate::particles::SITES,
        // (the game's own screen effects, where it draws them)
        "gfx.setPost" => crate::postfx::SITES,
        // (every list of the effects playing, made as long as the slots the patch raises)
        "content.particleLimit" => crate::particles::LIMIT_SITES,
        // (the lock-on cursor's arrows: the attention system's own hide, crate::hud::lock_on)
        "ui.hud.lockOn" => &[crate::hud::lock_on::SITE, crate::hud::lock_on::SCREEN_SITE],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a site is placed, as a test says.
    type Placement = fn(&str) -> bool;

    thread_local! {
        /// A placement standing in for this build's site table, on this thread ([`with_placed`]).
        pub(super) static PLACED: std::cell::Cell<Option<Placement>> = const { std::cell::Cell::new(None) };
    }

    /// `f` run with `placed` standing in for the build's site table on this thread.
    fn with_placed<T>(placed: Placement, f: impl FnOnce() -> T) -> T {
        PLACED.with(|c| c.set(Some(placed)));
        let out = f();
        PLACED.with(|c| c.set(None));
        out
    }

    #[test]
    fn grapple_material_needs_the_sight_even_in_a_build_record() {
        use crate::locations::{Location, fake};
        host_sys::fake::reset();
        fake::reset();
        host_sys::fake::set_build("test", crate::layout::queries::BUILD);
        fake::set_for_build(crate::layout::queries::BUILD);
        let material = "rules.grappleBounces.add.material";
        // A build record needs only the sites. The live game also needs installed engine callbacks.
        assert_eq!(has(material), cfg!(feature = "fake"));
        fake::set(Location::player_attention, 0);
        assert_eq!(crate::grapple::placed(), cfg!(feature = "fake"));
        assert!(!has(material));
        fake::reset();
        host_sys::fake::reset();
    }

    #[test]
    fn guarded_travel_requires_both_player_and_menu_updates() {
        use crate::locations::{Location, fake};
        host_sys::fake::reset();
        fake::reset();
        fake::set_for_build(crate::layout::queries::BUILD);
        for name in ["player.setAge.whileHere", "world.travel.whileHere", "player.setAge.keepPosition"] {
            let here = || has(name);
            assert!(with_placed(|_| true, here), "the build has the guard before a game starts");
            assert!(!with_placed(|s| s != "player.update", here));
            assert!(!with_placed(|s| s != "menu.update", here));
            assert_eq!(with_placed(|s| s != "player.arrival", here), name != "player.setAge.keepPosition");
            assert_eq!(with_placed(|s| s != "player.creation", here), name != "player.setAge.keepPosition");
            let setter = Location::flags_setBool.addr();
            fake::set(Location::flags_setBool, 0);
            assert_eq!(with_placed(|_| true, here), name != "player.setAge.keepPosition");
            fake::set(Location::flags_setBool, setter);
            let controller = Location::actors_cctChangePosition.addr();
            fake::set(Location::actors_cctChangePosition, 0);
            assert_eq!(with_placed(|_| true, here), name != "player.setAge.keepPosition");
            fake::set(Location::actors_cctChangePosition, controller);
            let matrix = Location::spawn_setMatrix.addr();
            fake::set(Location::spawn_setMatrix, 0);
            assert_eq!(with_placed(|_| true, here), name != "player.setAge.keepPosition");
            fake::set(Location::spawn_setMatrix, matrix);
            let original = Location::actors_setPositionDirect.addr();
            fake::set(Location::actors_setPositionDirect, 0);
            assert_eq!(with_placed(|_| true, here), name != "player.setAge.keepPosition");
            fake::set(Location::actors_setPositionDirect, original);
            for location in [Location::flags_manager, Location::state_eventMgr, Location::actors_vtable] {
                let saved = location.addr();
                assert_ne!(saved, 0, "the supported build names {location:?}");
                fake::set(location, 0);
                assert!(!with_placed(|_| true, here), "{name} without {location:?}");
                fake::set(location, saved);
            }
        }
        fake::reset();
    }

    /// The camera's two switches are here only with every one of their sites placed.
    #[test]
    fn the_cameras_switches_need_every_site_of_theirs() {
        thread_local! {
            static GONE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
        }
        host_sys::fake::set_build("t", crate::layout::queries::BUILD);
        crate::locations::fake::set_for_build(crate::layout::queries::BUILD);
        for name in ["camera.setAutoTurn", "camera.setLockOnMode"] {
            let here = || has(name);
            assert!(with_placed(|_| true, here), "{name}: all placed");
            assert!(!with_placed(|_| false, here), "{name}: none");
            for gone in sites_of(name) {
                GONE.set(gone);
                assert!(!with_placed(|s| s != GONE.get(), here), "{name}: without {gone}");
            }
        }
    }

    /// `player.blockLockOnGuard` is here only where the build places every site his guard is read at: without one of
    /// them he would still draw, crouch or half guard.
    #[test]
    fn the_lock_on_guards_block_is_here_with_all_its_sites() {
        use crate::lock_on_guard::SITES;
        let here = || has("player.blockLockOnGuard");
        assert_eq!(sites_of("player.blockLockOnGuard"), SITES);
        assert!(with_placed(|_| true, here), "all four placed");
        assert!(with_placed(|s| SITES.contains(&s), here), "no other site needed");
        assert!(!with_placed(|s| s != "player.guardAnim", here), "no player.guardAnim");
        assert!(!with_placed(|s| s != "player.guardUpper", here), "no player.guardUpper");
        assert!(!with_placed(|s| s != "player.guardDraw", here), "no player.guardDraw");
        assert!(!with_placed(|s| s != "player.crouchGuard", here), "no player.crouchGuard");
        assert!(!with_placed(|_| false, here), "none");
    }

    /// `game.flowStep` is here only when both step sites are placed: with the action's alone it would tell no query,
    /// with the query's alone no action.
    #[test]
    fn flow_steps_need_both_step_sites() {
        let here = || has("game.flowStep");
        assert!(with_placed(|s| FLOW_SITES.contains(&s), here), "both placed");
        assert!(!with_placed(|s| s == "flows.action", here), "the action's alone");
        assert!(!with_placed(|s| s == "flows.query", here), "the query's alone");
        assert!(!with_placed(|_| false, here), "none");
    }

    /// `player.setSpeedRate` and `clearSpeedRate` are here only when every site where the game sets Link's
    /// controller's speed is placed: with three of the four (or one) the feature is absent, as some of his movement
    /// would go unscaled; with all four it is here (Link's fields are this game's, `player::features`).
    #[test]
    fn links_speed_rate_needs_all_four_speed_sites() {
        for name in ["player.setSpeedRate", "player.clearSpeedRate"] {
            assert!(with_placed(|_| true, || has(name)), "{name}: all four placed");
            assert!(!with_placed(|s| s != "player.speedSetComponent", || has(name)), "{name}: three of four");
            assert!(!with_placed(|s| s == "player.speedMove", || has(name)), "{name}: one of four");
            assert!(!with_placed(|_| false, || has(name)), "{name}: none");
        }
        // (Movement speed's own sites are the same four: a build placing all of them has both)
        assert!(with_placed(|s| SPEED_SITES.contains(&s), || has("player.setSpeedRate")));
        // (his gait is classed at the same sites against the build's speeds: all four, and the build whose speeds are
        //  known; his speeds need no site)
        host_sys::fake::set_build("t", crate::layout::debug::SPEEDS_BUILD);
        assert!(with_placed(|_| true, || has("player.state.gait")), "all four placed, the build's speeds known");
        assert!(!with_placed(|s| s != "player.speedSet", || has("player.state.gait")), "three of four");
        assert!(with_placed(|_| false, || has("player.speeds")), "no site needed");
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!with_placed(|_| true, || has("player.state.gait")), "another build");
        assert!(!has("player.speeds"), "another build");
    }

    /// A member whose hook sites the build's site table does not place is absent, whatever functions the build has:
    /// the stand-in's build has no site table.
    #[test]
    fn a_member_whose_sites_are_not_placed_is_absent() {
        host_sys::fake::reset();
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert_eq!(sites_of("rules.heals.add"), ["rules.heal"]);
        assert_eq!(sites_of("actors.setLife"), ["actors.write"]);
        // (Link's defeat is made at the actors' write site, as actors.damage is)
        assert_eq!(sites_of("player.kill"), ["actors.write"]);
        // (Link's air peak: the reset is made at the actors' write site; the read needs none of these)
        assert_eq!(sites_of("player.resetAirPeak"), ["actors.write"]);
        assert!(sites_of("player.state.airPeakY").is_empty());
        // (Link's speed rate: the sites where the game sets his controller's speed, Movement speed's; all four needed,
        //  a build placing some of them has the feature absent)
        assert_eq!(sites_of("player.setSpeedRate"), SPEED_SITES);
        assert_eq!(sites_of("player.clearSpeedRate"), SPEED_SITES);
        // (Link's preferred lock-on target: the attention system's pick)
        assert_eq!(sites_of("player.preferTarget"), ["player.lockOnPick"]);
        assert_eq!(sites_of("player.clearPreferredTarget"), ["player.lockOnPick"]);
        // (his roll: the game's question's three sites, its start, its pace and its turn; its rate, as any animation's)
        assert_eq!(sites_of("player.roll").len(), 6);
        assert_eq!(sites_of("player.setRollRate"), ["actors.animAdvance"]);
        assert_eq!(sites_of("player.clearRollRate"), ["actors.animAdvance"]);
        assert!(sites_of("actors.spawn").is_empty() && sites_of("log.info").is_empty());
        // (a blocked hit is told from the game's guard function alone, not the actors' update)
        assert_eq!(sites_of("actors.guarded"), ["actors.guard"]);
        for name in [
            "rules.heals",
            "rules.damageTaken.add",
            "actors.setLife",
            "actors.list",
            "items.grant",
            "player.kill",
            "player.resetAirPeak",
            "player.setSpeedRate",
            "player.preferTarget",
        ] {
            assert!(!has(name), "{name}");
        }
        assert!(!has("actors.guarded"), "no guard site placed");
    }

    /// The lock-on cursor's hide (`setHudVisibility("lockOn", ...)`) is here only where the build places its two sites.
    #[test]
    fn the_lock_on_cursor_is_here_with_its_sites() {
        assert_eq!(sites_of("ui.hud.lockOn"), ["hud.lockOnHidden", "hud.screenUpdate"]);
        host_sys::fake::reset();
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!has("ui.hud.lockOn"), "no site placed");
        host_sys::fake::set_build("t", crate::layout::queries::BUILD);
        assert!(has("ui.hud.lockOn"), "the build places it");
        host_sys::fake::set_build("", "");
    }

    /// `content.particleLimit` is here where the build places every site it needs: without one the patches alone would
    /// raise a limit the game's other lists still hold.
    #[test]
    fn the_particle_limit_is_here_with_its_sites() {
        let name = "content.particleLimit";
        host_sys::fake::reset();
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!has(name), "no site placed");
        host_sys::fake::set_build("t", crate::layout::queries::BUILD);
        assert!(has(name), "the build places it");
        host_sys::fake::set_build("", "");
    }

    /// `gfx.setPost` is here where the build places every site of the screen effects and names what picks their programs.
    #[test]
    fn the_screen_effects_are_here_with_their_sites() {
        let name = "gfx.setPost";
        assert_eq!(sites_of(name), crate::postfx::SITES);
        let build = crate::layout::queries::BUILD;
        host_sys::fake::reset();
        crate::locations::fake::set_for_build(build);
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!has(name), "no site placed");
        host_sys::fake::set_build("t", build);
        assert!(has(name), "the build places them");
        crate::locations::fake::reset();
        assert!(!has(name), "the programs' picker not named");
        host_sys::fake::set_build("", "");
    }

    /// `gfx.particles` is here where the build places the effect links' two sites.
    #[test]
    fn the_particle_rules_are_here_with_their_site() {
        for name in ["gfx.particles", "gfx.particles.replace", "gfx.particles.hide"] {
            assert_eq!(sites_of(name), ["particles.name", "particles.id"], "{name}");
            host_sys::fake::reset();
            host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
            assert!(!has(name), "{name}: no site placed");
            host_sys::fake::set_build("t", crate::layout::queries::BUILD);
            assert!(has(name), "{name}: the build places it");
        }
        host_sys::fake::set_build("", "");
    }

    /// `game.playEvent` is here only on a build with each call of the event request it sends.
    #[test]
    fn an_event_by_name_needs_the_event_requests_calls() {
        use crate::layout::travel as lt;
        host_sys::fake::reset();
        assert!(!has("game.playEvent"), "none of them");
        for f in [lt::MAKE_ARG, lt::REQUEST, lt::SET_LINK] {
            host_sys::fake::add_function(f.0, |_| host_sys::call::CallResult::default());
        }
        assert!(!has("game.playEvent"), "three of the four");
        host_sys::fake::add_function(lt::RELEASE_LINK.0, |_| host_sys::call::CallResult::default());
        assert!(has("game.playEvent"));
    }
}
