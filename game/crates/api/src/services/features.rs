//! Which features this game build has (`has()`, a manifest's `requires`): the host's own services always, the game's
//! by what the running game says of its build ([`GameParts::has`]) and by what the host and the renderer do.
//!
//! A feature is matched by its schema name, so a name the schema adds and nothing here knows is absent until a service
//! says it is there. A namespace's feature is false whenever its members all are; a member's is false whenever its
//! namespace's is (the generated thunks check the member's alone).

use std::cell::Ref;
use std::sync::OnceLock;

use game_api::{GameParts, is_member};

use crate::bindings::{Feature, FeatureKind, Namespace};

use super::host::Drawn;

use super::Services;

/// Features that are here, but Preview: built and tested without the game, absent until a game run shows them
/// (services_game.c kept them false the same way). A camera rig's `collide` casts its rays as `world.ray` does (run in
/// the game: here), its rig's own run still to come.
const PREVIEW_ABSENT: [&str; 2] = ["game.textShown", "camera.override.collide"];

impl Services {
    /// Whether this game build has the feature (the generated thunks' `has`, on every call): a bit kept from the first
    /// ask after an input changed ([`Services::features_changed`]); the content stage's declarations and the
    /// [`live`] features asked each time.
    #[must_use]
    pub fn feature(&self, f: Feature) -> bool {
        let fixed = fixed();
        if fixed.stage.get(f) && !self.content_staged() {
            return false;
        }
        if fixed.live.get(f) {
            return self.asked().has(f);
        }
        if let Some(here) = &*self.features_here.borrow() {
            return here.get(f);
        }
        let asked = self.asked();
        let here = FeatureBits::of(|g| !fixed.live.get(g) && asked.has(g));
        drop(asked);
        let has = here.get(f);
        *self.features_here.borrow_mut() = Some(here);
        has
    }

    /// The kept answers of [`Services::feature`] dropped: one of their inputs changed. The services' own inputs (the
    /// hosts, the previews, the removed features) call it; what the game build has is fixed for a run, so only a fake
    /// game whose build changes (another version, or a site taken away: `allowPause(false)` and the like) calls it
    /// from outside.
    pub fn features_changed(&self) {
        self.features_here.borrow_mut().take();
    }

    /// Preview features a fake game has (`Longshot.exe mod test`, a test's `allowTextShown`): here, as a game run that
    /// showed them would make them. Never the game's own: its previews are absent until a run shows them.
    pub fn set_previews_on(&self, names: Vec<String>) {
        *self.previews_on.borrow_mut() = names;
        self.features_changed();
    }

    /// Whether the mod `id` loads in this run (`hasMod`): one of the ids last given to [`Services::set_loading`].
    #[must_use]
    pub fn loads_mod(&self, id: &str) -> bool {
        self.loading.borrow().iter().any(|m| m == id)
    }

    /// The mods that load in this run, as the loader sees them now (`hasMod`): set before the content stage and
    /// whenever they change. The same ids in the same order change nothing and make no list.
    pub fn set_loading<'a>(&self, ids: impl Iterator<Item = &'a str> + Clone) {
        {
            let now = self.loading.borrow();
            if now.len() == ids.clone().count() && now.iter().map(String::as_str).eq(ids.clone()) {
                return;
            }
        }
        *self.loading.borrow_mut() = ids.map(str::to_owned).collect();
    }

    /// Features this game lacks whatever it has, as a build lacks a feature whose hook site is not placed yet: a fake
    /// game's (`Longshot.exe mod test`, a test's `game.removeFeature`). A namespace's members go with it.
    pub fn set_removed_features(&self, names: Vec<String>) {
        *self.removed_features.borrow_mut() = names;
        self.features_changed();
    }

    /// The inputs of [`named_with`] the services hold, read once for many features.
    fn asked(&self) -> Asked<'_> {
        let hosts = self.hosts.borrow();
        Asked {
            removed: self.removed_features.borrow(),
            previews: self.previews_on.borrow(),
            audio_groups: hosts.audio.as_ref().is_some_and(|a| a.groups_known()),
            drawn: hosts.drawn,
            game: &self.game,
        }
    }
}

/// What a feature's answer is made of besides the game build: the features a fake game took away and its previews,
/// whether the audio mix knows the game's groups, what the renderer draws, the game's parts.
struct Asked<'a> {
    removed: Ref<'a, Vec<String>>,
    previews: Ref<'a, Vec<String>>,
    audio_groups: bool,
    drawn: Drawn,
    game: &'a GameParts,
}

impl Asked<'_> {
    fn has(&self, f: Feature) -> bool {
        let name = f.name();
        let removed = self.removed.iter().any(|r| is_member(name, r));
        !removed && named_with(name, f.kind(), self.audio_groups, self.drawn, self.game, Some(&self.previews))
    }
}

/// One bit a feature, at its place in [`Feature::ALL`].
pub(super) struct FeatureBits(Box<[u64]>);

impl FeatureBits {
    fn of(mut has: impl FnMut(Feature) -> bool) -> Self {
        let mut words = vec![0u64; Feature::ALL.len().div_ceil(64)];
        for f in Feature::ALL {
            if has(f) {
                let i = f as usize;
                words[i / 64] |= 1 << (i % 64);
            }
        }
        Self(words.into_boxed_slice())
    }

    fn get(&self, f: Feature) -> bool {
        let i = f as usize;
        (self.0[i / 64] >> (i % 64)) & 1 != 0
    }
}

/// What a feature is, whatever the run: a content stage's declaration, or one asked each time.
struct Fixed {
    stage: FeatureBits,
    live: FeatureBits,
}

fn fixed() -> &'static Fixed {
    static FIXED: OnceLock<Fixed> = OnceLock::new();
    FIXED.get_or_init(|| Fixed {
        stage: FeatureBits::of(|f| is_stage_declaration(f.name())),
        // (a namespace or a module may answer by its members: asked each time when one of them is)
        live: FeatureBits::of(|f| {
            live(f.name())
                || matches!(f.kind(), FeatureKind::Namespace | FeatureKind::Module)
                    && Feature::ALL.iter().any(|m| is_member(m.name(), f.name()) && live(m.name()))
        }),
    })
}

/// Features whose answer can change at any time: the network's (the host says whether its engine is up) and the
/// shape casts' (their classes are read from the game's memory, there once the game has made them),
/// and the map hold's (a rebuild while the game runs may give the game its own files again: `crate::map_hold`).
fn live(name: &str) -> bool {
    is_member(name, "net") || is_member(name, "ipc") || SHAPE_CASTS.contains(&name) || name == HOLD_MAP
}

/// The map hold's feature (`crate::map_hold`).
const HOLD_MAP: &str = "game.holdMap";

/// The casts and overlaps of a shape.
const SHAPE_CASTS: [&str; 2] = ["world.cast", "world.overlap"];

/// The names of the features this game build has, given whether the audio mix knows the game's groups, what the
/// renderer draws and the game's parts (`Hosts::audio`'s `groups_known`, `Hosts::drawn`, `ServicesConfig::game`): what the
/// loader's resolve is given at the start, before the services are made. The content stage's declarations are among
/// them: the game runs every loading mod's content stage before its first romfs mount; so is the map hold where the start
/// may serve it (`crate::map_hold::may_be_served`), which it does after the resolve, as it knows then which mods run.
#[must_use]
pub fn present(audio_groups: bool, drawn: Drawn, game: &GameParts) -> Vec<String> {
    Feature::ALL
        .iter()
        .filter(|f| {
            named_with(f.name(), f.kind(), audio_groups, drawn, game, None)
                || (f.name() == HOLD_MAP && crate::map_hold::may_be_served() && (game.has)(HOLD_MAP))
        })
        .map(|f| f.name().to_owned())
        .collect()
}

/// A content stage's declaration (`content.item`, `content.patch`, ...; not `content.read`, the game's data, read
/// without a stage). `has()` answers yes once a content stage has begun this session (one runs now, or one's
/// declarations were added: the game runs the stage at the start, `Loader::content_stage`); in a session where no mod
/// had content, no.
fn is_stage_declaration(name: &str) -> bool {
    name.starts_with("content.") && name != "content.read" && !name.starts_with("content.read.")
}

/// Whether the renderer draws what the feature of that name asks of it (true for one that asks nothing of it).
fn drawn_for(name: &str, drawn: Drawn) -> bool {
    match name {
        "permissions.request" => drawn.prompts,
        "gfx.effect" | "gfx.outputEffect" => drawn.effects,
        "gfx.model" | "gfx.world.model" => drawn.world && drawn.models,
        "gfx.coat" => drawn.coat,
        _ if name == "gfx.world" || name.starts_with("gfx.world.") => drawn.world,
        _ if name == "gfx.programs" || name.starts_with("gfx.programs.") => drawn.programs,
        _ => true,
    }
}

/// Features told by a hook of the game's that no fake game places: there a test says which are here (the preview it allows),
/// and they are with what else they need of the game.
const STOOD_IN: [(&str, &str, &[&str]); 11] = [
    ("game.songbookPreview", "game.songbookPreview", &["game.state"]),
    ("items.equipmentConfirmed", "items.equipmentConfirmed", &["items.equipmentWorn", "items.held"]),
    ("items.setClearOnReselect", "items.setClearOnReselect", &["items.equipmentWorn", "items.held"]),
    ("rules.grappleBounces", "rules.grappleBounces.add", &[]),
    ("rules.grappleBounces.add", "rules.grappleBounces.add", &[]),
    ("rules.grappleBounces.add.material", "rules.grappleBounces.add", &[]),
    ("rules.songResponse", "rules.songResponse.add", &[]),
    ("rules.songResponse.add", "rules.songResponse.add", &[]),
    ("rules.grappleReach", "rules.grappleReach.add", &[]),
    ("rules.grappleReach.add", "rules.grappleReach.add", &[]),
    ("rules.grappleReach.addExtreme", "rules.grappleReach.add", &[]),
];

/// Whether the feature of that name and kind is here (`audio_groups`: the audio mix knows the game's groups;
/// `drawn`: what the renderer draws; `game`: the game's parts), with the preview features in `previews` here. A build report has
/// no running services and so none; in a simulated game an empty list is deliberate: a test supplies a producer before its
/// events can be tested.
fn named_with(
    name: &str,
    kind: FeatureKind,
    audio_groups: bool,
    drawn: Drawn,
    game: &GameParts,
    previews: Option<&[String]>,
) -> bool {
    let shown = |name: &str| previews.is_some_and(|names| names.iter().any(|p| p == name));
    if (PREVIEW_ABSENT.contains(&name) && !shown(name)) || !drawn_for(name, drawn) {
        return false;
    }
    if host_sys::FAKE
        && previews.is_some()
        && let Some((_, by, needs)) = STOOD_IN.iter().find(|(n, ..)| *n == name)
    {
        return shown(by) && needs.iter().all(|n| (game.has)(n));
    }
    match name {
        // (only where the start served it: a loading mod may call it)
        HOLD_MAP => crate::map_hold::served() && (game.has)(name),
        // (a saved flag of the content stage: Preview until a run shows a save keeping one)
        "content.flag.saved" => false,
        "rules" | "rules.remove"
            if host_sys::FAKE
                && (shown("rules.grappleBounces.add")
                    || shown("rules.grappleReach.add")
                    || shown("rules.songResponse.add")) =>
        {
            true
        }
        "audio.setGroupVolume" | "audio.duck" => audio_groups,
        "net" | "net.connect" | "net.fetch" => host_sys::net::available(host_sys::net::Kind::WebSocket),
        "ipc" | "ipc.connect" => host_sys::net::available(host_sys::net::Kind::Ipc),
        // (this Longshot reads the field: the game build decides nothing)
        _ if kind == FeatureKind::Manifest => true,
        _ if host_own(name) || (game.has)(name) => true,
        // (a namespace or a module: here when one of its members is)
        _ if matches!(kind, FeatureKind::Namespace | FeatureKind::Module) => {
            let prefix = format!("{name}.");
            Feature::ALL
                .iter()
                .filter(|f| f.name().starts_with(&prefix) && !matches!(f.kind(), FeatureKind::Namespace))
                .any(|f| named_with(f.name(), f.kind(), audio_groups, drawn, game, previews))
        }
        _ => false,
    }
}

/// The storage that follows the game's saves (a mod's data of a save is written when the game writes that one).
const GAMES_SAVES: [&str; 4] =
    ["storage.save", "storage.saves.slots", "storage.saves.start", "storage.saves.titleSkip"];

/// The game a feature is of, by its package's id: a member of a namespace of that game's own.
#[must_use]
pub fn game_of(name: &str) -> Option<&'static str> {
    Namespace::ALL.iter().filter(|n| is_member(name, n.name())).find_map(|n| n.game())
}

/// Whether the feature is of the host's own services, there in every game; the others are the game's to say.
fn host_own(name: &str) -> bool {
    const OWN: [&str; 34] = [
        "log",
        "games",
        "game",
        "game.frame",
        "game.update",
        "game.after",
        "settings",
        "permissions",
        "dev",
        "time",
        "stopping",
        "mods",
        "worker",
        "gfx",
        // (of the content stage, what is done to a file by its path or its format; the rest makes things of the game's)
        "content",
        "content.alias",
        "content.patch",
        "content.read.version",
        "files",
        "memory",
        "romfs",
        "hooks",
        "storage",
        "input",
        "ui",
        "audio",
        "settingsHost",
        "modsHost",
        "i18n",
        "stats",
        "benchmark",
        "check",
        "playersHost",
        "keyboardHost",
    ];
    const OWN_PREFIXES: [&str; 23] = [
        "log.",
        "settings.",
        "permissions.",
        "dev.",
        "time.",
        "gfx.",
        "content.patch.",
        "files.",
        "memory.",
        "romfs.",
        "hooks.",
        "storage.",
        "input.",
        "ui.",
        "audio.",
        "settingsHost.",
        "modsHost.",
        "i18n.",
        "stats.",
        "benchmark.",
        "check.",
        "playersHost.",
        "keyboardHost.",
    ];
    // (the game's, under a prefix of the host's)
    let of_the_game = game_of(name).is_some()
        || is_member(name, "ui.hud")
        || game_api::map::is_feature(name)
        || GAMES_SAVES.iter().any(|p| is_member(name, p))
        || matches!(
            name,
            "audio.stopMusic"
                | "audio.musicStopped"
                | "benchmark.noon"
                | "ui.buttonPrompt.gameIcon"
                | "ui.icon.commonTexture"
                | "content.patch.flagItem"
        );
    !of_the_game
        && (matches!(name, "has" | "hasMod" | "ownId")
            || OWN.contains(&name)
            || OWN_PREFIXES.iter().any(|p| name.starts_with(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`named_with`], of the first game and with no preview.
    fn named(name: &str, kind: FeatureKind, audio_groups: bool, drawn: Drawn) -> bool {
        named_with(name, kind, audio_groups, drawn, &game_core::parts(), None)
    }

    /// Whether the first game has the feature, with no preview.
    fn the_first_has(name: &str) -> bool {
        present(false, Drawn::default(), &game_core::parts()).iter().any(|n| n == name)
    }

    #[test]
    fn the_hosts_own_services_are_always_here_and_preview_ones_absent() {
        assert!(host_own("log.info"));
        assert!(host_own("files.textSync"));
        assert!(!named("content.flag.saved", FeatureKind::Field, false, Drawn::default()));
        // (a field of a record a storage function lists: one of the schema's features, and here, so `has()` and a
        //  manifest's `requires` find it)
        let play_time = "storage.saves.slots.playTime";
        assert!(the_first_has(play_time), "a slot's play time");
        assert!(host_own("gfx.textures"), "texture packs and recipes");
        assert!(!named("audio.duck", FeatureKind::Function, false, Drawn::default()), "the mix knows no groups");
        assert!(!host_own("actors.list") && !host_own("gfx.particles.hide") && !host_own("ui.surface.map"));
        assert!(PREVIEW_ABSENT.contains(&"game.textShown"));
        // (the rays, run in the game: here when the build has the query and its step sites, which the stand-in has not)
        assert!(!PREVIEW_ABSENT.contains(&"world.ray"));
        assert!(!named("world.ray", FeatureKind::Function, false, Drawn::default()));
        assert!(!named("world.rayAll", FeatureKind::Function, false, Drawn::default()));
    }

    /// A game with no code of its own has Longshot's services and none that reach into a game, whatever prefix they have.
    #[test]
    fn a_game_with_no_parts_has_longshots_own_services_alone() {
        let here = present(false, Drawn::default(), &GameParts::default());
        let has = |name: &str| here.iter().any(|n| n == name);
        for name in [
            "log.info",
            "game",
            "game.frame",
            "game.after",
            "settings.get",
            "content.patch",
            "content.alias",
            "storage.global",
        ] {
            assert!(has(name), "{name}");
        }
        for name in [
            "game.state",
            "game.flags",
            "player",
            "actors.list",
            "rules",
            "world.ray",
            "map",
            "nav",
            "progress",
            "camera",
        ] {
            assert!(!has(name), "{name}");
        }
        for name in [
            "gfx.particles",
            "ui.surface.map",
            "ui.hud.lockOn",
            "ui.hud.underGameHud",
            "ui.buttonPrompt.gameIcon",
            "storage.save.set",
            "storage.save.flags",
            "storage.saves.slots.playTime",
            "content.item",
            "content.item.gameParams",
            "content.particleLimit",
            "content.patch.flagItem",
            "content.read.row",
        ] {
            assert!(!has(name), "{name}: under a prefix of Longshot's");
        }
    }

    /// The map hold is served only once the start knows its mods, after a manifest's `requires` is checked: a mod that
    /// requires it is met by a build that can serve it, and `has()` is asked again each time, for a rebuild may give
    /// the game its own files back.
    #[test]
    fn a_manifest_may_require_the_map_hold_the_start_has_not_served_yet() {
        let required = || the_first_has(HOLD_MAP);
        assert!(!required(), "a build without the game's flags");
        host_sys::fake::set_build("", game_core::layout::queries::BUILD);
        game_core::locations::fake::set_for_build(game_core::layout::queries::BUILD);
        assert!(required(), "the supported build");
        assert!(fixed().live.get(Feature::by_name(HOLD_MAP).unwrap()), "asked each time");
    }

    #[test]
    fn the_musics_stop_is_not_offered_by_a_build_without_its_locations() {
        for name in ["audio.stopMusic", "audio.musicStopped"] {
            // (under a prefix of Longshot's own, and yet the game's to answer)
            assert!(!host_own(name), "{name}");
            assert!(!the_first_has(name), "{name}: no location is named");
            assert!(!named_with(name, FeatureKind::Function, false, Drawn::default(), &GameParts::default(), None));
        }
    }

    #[test]
    fn late_name_is_a_manifest_requirement() {
        let name = "content.item.lateName";
        assert!(the_first_has(name), "missing content.item.lateName");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_placements_bakeable_is_a_feature_a_mod_can_ask_for() {
        // (a build without it refuses the field, and with it the mod's whole content)
        let name = "content.place.bakeable";
        assert!(the_first_has(name), "missing {name}");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_maps_sky_is_a_feature_a_mod_can_ask_for() {
        // (a build without it refuses the field, and with it the mod's whole content)
        let name = "content.map.sky";
        assert!(the_first_has(name), "missing {name}");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_maps_settings_are_a_feature_a_mod_can_ask_for() {
        // (a build without it refuses the bases of our own and the fields, and with them the mod's whole content)
        let name = "content.map.settings";
        assert!(the_first_has(name), "missing {name}");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_placements_solid_is_a_feature_a_mod_can_ask_for() {
        // (a build without it refuses the field; and so with its word in the walking mesh)
        for name in ["content.place.solid", "content.place.navmesh"] {
            assert!(the_first_has(name), "missing {name}");
            assert!(is_stage_declaration(name));
        }
    }

    #[test]
    fn a_changed_actors_sounds_are_a_feature_a_mod_can_ask_for() {
        // (a mod falls back to its SLink's UserName in a build without it)
        let name = "content.changeActor.sounds";
        assert!(the_first_has(name), "missing {name}");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_flow_patchs_actor_keys_are_a_manifest_requirement() {
        let name = "content.patch.flowActor";
        assert!(
            present(false, Drawn::default(), &GameParts::default()).iter().any(|n| n == name),
            "a patches/ file's too, with no script"
        );
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_flow_patchs_new_ops_and_a_patchs_from_are_manifest_requirements() {
        // (a Longshot before them refuses the whole patch file and still loads the mod: #4528 review 8871)
        for name in ["content.patch.flowCalls", "content.patch.from", content::binpatch::FEATURE] {
            assert!(
                present(false, Drawn::default(), &GameParts::default()).iter().any(|n| n == name),
                "{name}: a mod file's too"
            );
            assert!(is_stage_declaration(name), "{name}");
        }
    }

    #[test]
    fn a_new_items_flags_are_a_manifest_requirement() {
        // (a Longshot before it refuses a patch file with the op, and its pouch refuses a content.item)
        let name = "content.patch.flagItem";
        assert!(the_first_has(name), "a patches/ file's too, with no script");
        assert!(is_stage_declaration(name));
    }

    /// A mod whose settings page needs a launcher's layout (`group`, `developer`, `experimental`) names it in `requires`:
    /// every build that reads those fields has it, whatever the game placed.
    #[test]
    fn a_settings_layout_is_a_manifest_requirement() {
        let name = "settings.get.layout";
        assert!(present(false, Drawn::default(), &GameParts::default()).iter().any(|n| n == name), "missing {name}");
    }

    /// A campaign, and a mod that serves one, name what they need of this Longshot in `requires`: an older one ignores
    /// `campaign` and `anchor` in a manifest and would load the mod as any other.
    #[test]
    fn what_a_campaign_needs_is_a_manifest_requirement() {
        let here = present(false, Drawn::default(), &GameParts::default());
        for name in [
            "files.campaign",
            "check.brought",
            "check.named",
            "modsHost.packs",
            "modsHost.switchPack",
            "modsHost.campaignWaits",
        ] {
            assert!(here.iter().any(|n| n == name), "missing {name}");
        }
    }

    /// A mod whose rows a preset setting greys (`presetValues`) names it in `requires`.
    #[test]
    fn preset_values_are_a_manifest_requirement() {
        let name = "settings.get.presetValues";
        assert!(present(false, Drawn::default(), &GameParts::default()).iter().any(|n| n == name), "missing {name}");
    }

    /// A mod whose setting chooses its ExeFS patches names it in `requires`: a Longshot before it applies none of them.
    #[test]
    fn a_choice_of_patches_is_a_manifest_requirement() {
        let name = "exefs.choice";
        assert!(present(false, Drawn::default(), &GameParts::default()).iter().any(|n| n == name), "missing {name}");
    }

    /// A flow patch's vector param (`[x, y, z]`: the game's `WorldPos`, `PosOffset`) is a feature of `patch`, so a mod
    /// asks for it before giving one (an older Longshot refuses the patch whole).
    #[test]
    fn a_flow_patchs_vector_param_is_a_feature() {
        let name = "content.patch.vector";
        assert!(Feature::ALL.iter().any(|f| f.name() == name), "{name} is not a feature");
        assert!(
            present(false, Drawn::default(), &GameParts::default()).iter().any(|n| n == name),
            "{name}: the game runs the stage"
        );
    }

    /// A flow patch's `case` op is a feature of `patch`, so a mod asks for it before giving one (an older Longshot refuses
    /// the patch whole).
    #[test]
    fn a_flow_patchs_case_op_is_a_feature() {
        let name = "content.patch.flowCase";
        assert!(Feature::ALL.iter().any(|f| f.name() == name), "{name} is not a feature");
        assert!(
            present(false, Drawn::default(), &GameParts::default()).iter().any(|n| n == name),
            "{name}: the game runs the stage"
        );
    }

    #[test]
    fn a_content_declaration_is_absent_until_a_stage_begins() {
        assert!(is_stage_declaration("content.item") && is_stage_declaration("content.patch"));
        assert!(!is_stage_declaration("content.read") && !is_stage_declaration("content.read.row"));
        assert!(the_first_has("content.item"), "the game runs the stage");
        let services = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let item = Feature::ALL.iter().find(|f| f.name() == "content.item").unwrap();
        assert!(!services.feature(*item), "no stage began");
        let id = crate::call::ModId::new("me/a");
        services.content_added(&id, content::plan::Content::new("me/a", "en"));
        assert!(services.feature(*item), "a stage's declarations were added");
    }

    /// Every feature's kept answer is the one asked afresh, across each change of its inputs: the removed features, the
    /// previews, the hosts (what the renderer draws), a content stage, the game's build.
    #[test]
    fn kept_answers_are_the_ones_asked_afresh() {
        assert!(Feature::ALL.iter().enumerate().all(|(i, f)| *f as usize == i), "a feature's bit is its place");
        host_sys::fake::reset();
        let services = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let check = |what: &str| {
            let fresh: Vec<bool> = Feature::ALL
                .iter()
                .map(|f| (!fixed().stage.get(*f) || services.content_staged()) && services.asked().has(*f))
                .collect();
            for (f, want) in Feature::ALL.iter().zip(fresh) {
                assert_eq!(services.feature(*f), want, "{}: {what}", f.name());
            }
        };
        let log = Feature::ALL.iter().copied().find(|f| f.name() == "log.info").unwrap();
        check("at the start");
        assert!(services.feature(log));
        services.set_removed_features(vec!["log".into(), "actors".into()]);
        check("features removed");
        assert!(!services.feature(log), "a removed namespace's member");
        services.set_previews_on(vec!["game.textShown".into()]);
        check("a preview on");
        let drawn = Drawn { world: true, effects: true, ..Drawn::default() };
        services.set_hosts(super::super::host::Hosts { drawn, ..Default::default() });
        check("what the renderer draws");
        services.content_added(&crate::call::ModId::new("me/a"), content::plan::Content::new("me/a", "en"));
        check("a content stage");
        // (a fake game whose build changes: every site of the build placed, its features with them)
        host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
        services.features_changed();
        check("a build with a site table");
        services.set_removed_features(Vec::new());
        check("nothing removed");
        assert!(services.feature(log));
    }

    /// What a host's renderer does not draw (`Drawn::default()`: the tests' services) is absent, so `has()` says so and
    /// the calls throw NotAvailableError rather than wait for ever. The game's own renderer draws the prompt
    /// (`longshot-game`'s `hosts::drawn`).
    #[test]
    fn what_no_renderer_draws_is_absent() {
        let services = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        for name in ["gfx.effect", "gfx.outputEffect", "gfx.world", "permissions.request"] {
            let f = Feature::ALL.iter().find(|f| f.name() == name).unwrap_or_else(|| panic!("{name} is a feature"));
            assert!(!services.feature(*f), "{name}");
        }
        let log = Feature::ALL.iter().find(|f| f.name() == "log").unwrap();
        assert!(services.feature(*log));
    }

    /// A renderer that draws the world layer's shapes but not its models has `gfx.world` and not `gfx.model` or
    /// `gfx.world.model`; one that draws both has all three.
    #[test]
    fn models_are_there_only_where_the_renderer_draws_them() {
        let names = |drawn: Drawn| {
            let p = present(false, drawn, &GameParts::default());
            ["gfx.world", "gfx.world.line", "gfx.model", "gfx.world.model"].map(|n| p.iter().any(|x| x == n))
        };
        assert_eq!(names(Drawn { world: true, ..Drawn::default() }), [true, true, false, false]);
        assert_eq!(names(Drawn { world: true, models: true, ..Drawn::default() }), [true; 4]);
        assert_eq!(names(Drawn { models: true, ..Drawn::default() }), [false; 4]);
    }
}
