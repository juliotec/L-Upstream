//! The after-load graph with the map hold (`content::ainb::hold`), for `game.holdMap` ([`crate::services`]'
//! `map_hold`): made when the layers are built with a mod on, from the copy they would serve (a mod's, else the
//! game's), written to `modcache/files/` and served in its place as a made file, so the resource size table is
//! fitted to it (the graph grows by about 1.2 KB; served larger than its size table entry, the game's load of it fails
//! and no title ever starts: a start whose fitted table is not served has no hold, `loader`'s `publish_layers`). With no hold the changed graph goes on as the game's, one update later. A graph of
//! another shape: logged, the layers' copy served, and holds then keep nothing up. The flag it waits on is Longshot's
//! own, added to the game's flag list by a typed patch of the merge ([`flag_patch`], as a mod's content adds its
//! flags). A travel's arrival, whose event the graph does not wait on, waits itself: a flow patch of its event
//! ([`arrival_patch`]). All three are served only at a start where a loading mod may call `game.holdMap` (it asks
//! for `state.write`, and its code names the call or its manifest requires it: `loader`'s `may_hold_map`); any other start, modded or not, is
//! served the game's own graph, flag list and arrival flow. `LONGSHOT_MAP_HOLD=0` leaves them out always.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use content::ainb::hold::{GRAPH, Held, hold_reveal};

/// The graph's RomFS path, as the game opens it.
const REL: &str = "Sequence/AfterChangeBanc.module.ainb";

/// `LONGSHOT_MAP_HOLD=0` leaves the hold out, even with a mod that may call it.
fn off() -> bool {
    std::env::var("LONGSHOT_MAP_HOLD").is_ok_and(|v| v == "0")
}

/// Whether a start may serve the hold, as a manifest that requires `game.holdMap` is judged before the layers are built.
pub(crate) fn may_be_served() -> bool {
    !off()
}

/// Whether the layers serve the hold now (`game.holdMap`'s feature: without it the call is NotAvailableError). Set once
/// what serves it is made and published, never from what was asked for.
static SERVED: AtomicBool = AtomicBool::new(false);
/// The events held by their flow ([`ARRIVAL_FLOW`]), by their names in the game's event table.
static ARRIVALS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Whether the layers being built are to have the hold: a loading mod may call `game.holdMap` (`holds`),
/// `LONGSHOT_MAP_HOLD` is not 0, and at a rebuild (`again`) the start served it (`at_start`: the running game read its
/// flag list then, so a hold added later has no flag to wait on).
pub(crate) fn wanted(holds: bool, again: bool, at_start: bool) -> bool {
    let on = holds && !off() && (!again || at_start);
    let was = served();
    if !on && !again {
        host_sys::log::info(if holds {
            "map hold: LONGSHOT_MAP_HOLD=0: the game's after-load graph, flag list and arrival flow are served as they are"
        } else {
            "map hold: none in this start: the game's after-load graph, flag list and arrival flow are served as they \
             are"
        });
    } else if holds && !at_start && !off() {
        host_sys::log::info("map hold: the start did not serve it: game.holdMap works from the next start");
    } else if !on && was {
        host_sys::log::info("map hold: no running mod may call game.holdMap now: the game's own files again");
    }
    on
}

/// Layers are published: whether they serve the hold, and the events their arrivals' flow holds (`None`: those known
/// stay, no hold being in the layers).
pub(crate) fn publish(on: bool, arrivals: Option<BTreeSet<String>>) {
    if let Some(events) = arrivals {
        *ARRIVALS.lock().unwrap_or_else(PoisonError::into_inner) = events;
    }
    SERVED.store(on, Ordering::Relaxed);
}

/// Whether a published rebuild serves the hold: `made` in it and served by the start (`at_start`), and none of its
/// files ([`is_file`]) given back to the game (`reverted`), or held to the next start (`held`) as they were before a
/// hold was in them (`was`: served until now).
pub(crate) fn served_again(made: bool, at_start: bool, was: bool, held: bool, reverted: bool) -> bool {
    made && at_start && !reverted && (was || !held)
}

/// Whether the hold's side of the game is in this file (a key of the layers): the after-load graph, the arrival's flow
/// or the flag list.
pub(crate) fn is_file(key: &str) -> bool {
    key == GRAPH || key == content::layers::key(ARRIVAL_FLOW) || key.starts_with("gamedata/gamedatalist.product.")
}

/// Whether the merge made both of the hold's patches ([`flag_patch`], [`arrival_patch`]), every op of theirs applied.
pub(crate) fn patched(own: &content::merge::Count) -> bool {
    own.patch_files == 2 && own.patched == 2 && own.patch_bad + own.patch_failed + own.patch_taken == 0
}

/// The fake game's start (modtool's `mod test`): the hold served by the game's own rule, `wanted` when one of its
/// mods may call `game.holdMap` ([`crate::loader::folder_may_hold_map`]), and `LONGSHOT_MAP_HOLD` not 0. It builds no
/// layers, so there is nothing to patch and nothing said in the log (a test's log is the mods' own).
pub fn serve_in_fake_game(wanted: bool) {
    publish(wanted && !off(), None);
}

/// Whether the layers serve the hold (see [`publish`]).
pub(crate) fn served() -> bool {
    SERVED.load(Ordering::Relaxed)
}

/// Whether a load that opens with the game's event `name` is one a hold keeps: it opens with none, or with an arrival
/// ([`ARRIVAL_FLOW`]). A story scene's, a warp song's and Farore's Wind's are the game's own.
pub(crate) fn holds_event(name: &str) -> bool {
    let arrivals = ARRIVALS.lock().unwrap_or_else(PoisonError::into_inner);
    // (the table could not be read: nothing is known of any event)
    name.is_empty() || arrivals.is_empty() || arrivals.contains(name)
}

/// The flags patch that adds the hold's flag ([`content::ainb::hold::FLAG`], a session bool, false) to the game's flag
/// list `target` (`GameData/GameDataList.Product.<n>.byml.zs`), as the merge's patch of layer `layer` (the top mod's,
/// so it is applied over a whole list a mod serves). `cache_dir`: where it is said to be from, in the log.
pub(crate) fn flag_patch(target: &str, layer: usize, cache_dir: &Path) -> Option<content::merge::PatchFile> {
    let text = serde_json::to_vec(&serde_json::json!({
        "description": "Longshot: the map hold's flag (game.holdMap)",
        "target": target,
        "flags": [{"op": "add", "name": content::ainb::hold::FLAG, "kind": "bool"}],
    }))
    .ok()?;
    Some(content::merge::PatchFile {
        layer,
        name: format!("{}map-hold-flag.json", content::merge::OWN),
        host: cache_dir.join("map-hold/flag.json"),
        text: Some(text),
    })
}

/// The flow of the travels' arrivals (a doorway's, and a new game that begins at an arrival point), whose start the
/// after-load graph's way with an event does not wait on (`content::ainb::hold`: a wait on those ways changes the way
/// the game takes). Every arrival event of the game's table plays this one flow, each from its own entry point. The
/// arrival itself waits instead: at its first event, while the hold's flag is set, the event's own fade goes black at
/// once and the flow waits a frame at a time; when the flag clears, it fades in and goes on as the game's (Link's walk
/// in, the camera handed back). Under the loading screen as it closes there is then black, not the map, until the
/// mods' things are in it. With the flag clear (no hold, or none held) the flow only checks it once and goes on as the
/// game's. The game's own fade and wait actions, with their params as the flow's own events have them.
pub(crate) const ARRIVAL_FLOW: &str = "Event/EventFlow/Dm_SY_BancChangeArrive.bfevfl.zs";

/// A file as the layers `t` serve it (a mod's, else the game's), and where it is from.
fn read(t: &content::layers::Table, rom: &dyn content::merge::Rom, rel: &str) -> Option<(Vec<u8>, String)> {
    match t.find(&content::layers::key(rel)).and_then(content::layers::Entry::served) {
        Some(p) => Some((rom.host(p, content::merge::is_zs(rel))?, p.display().to_string())),
        None => Some((rom.game(rel)?, "the game's".to_owned())),
    }
}

/// The travels' arrivals of layers being built ([`arrivals`]): nothing of the running game's is changed by them before
/// the layers are published ([`publish`]).
#[derive(Debug, Default)]
pub(crate) struct Arrivals {
    /// The entry points of their flow, to hold at. Empty when it cannot be read.
    pub(crate) entries: Vec<String>,
    /// The events that play it, each with the entry point it starts at, by their names in the event table.
    events: BTreeMap<String, String>,
    /// The game's event table's path in the RomFS.
    table: Option<String>,
}

impl Arrivals {
    /// The events held once a rebuild is published. `kept` says whether a file (by its key) was not taken from the
    /// rebuild: the event table is then read again as the layers `live` serve it.
    pub(crate) fn published(
        self,
        live: &content::layers::Table,
        rom: &dyn content::merge::Rom,
        kept: impl Fn(&str) -> bool,
    ) -> BTreeSet<String> {
        let events = match &self.table {
            Some(rel) if kept(&content::layers::key(rel)) => events_in(live, rom, rel),
            _ => self.events,
        };
        events.into_keys().collect()
    }

    /// The events held once a start is published.
    pub(crate) fn at_start(self) -> BTreeSet<String> {
        self.events.into_keys().collect()
    }
}

/// The events of the event table `rel`, as the layers `t` serve it, that play [`ARRIVAL_FLOW`]: none when the table
/// cannot be read.
fn events_in(t: &content::layers::Table, rom: &dyn content::merge::Rom, rel: &str) -> BTreeMap<String, String> {
    let table = read(t, rom, rel).and_then(|(bytes, _)| content::byml::Document::read(&bytes).ok());
    table.map(|table| content::evrows::events_of(&table, arrival_flow())).unwrap_or_default()
}

/// [`ARRIVAL_FLOW`]'s flowchart, as the event table's rows name it.
fn arrival_flow() -> &'static str {
    ARRIVAL_FLOW.rsplit('/').next().and_then(|n| n.split('.').next()).unwrap_or_default()
}

/// The entry points of the arrivals' flow, from the copy the layers being built have (a mod's whole one, else the
/// game's): those the game's events start at ([`content::evfl::started`]). None, and said, when it cannot be read.
/// Which events those are ([`holds_event`]) is from the event table `settings`.
pub(crate) fn arrivals(
    t: &content::layers::Table,
    rom: &dyn content::merge::Rom,
    settings: Option<String>,
    again: bool,
) -> Arrivals {
    let events = settings.as_deref().map(|rel| events_in(t, rom, rel)).unwrap_or_default();
    let named = events.values().cloned().collect();
    let flow = read(t, rom, ARRIVAL_FLOW);
    let entries = flow.and_then(|(bytes, _)| content::evfl::started(&bytes, &named)).unwrap_or_default();
    if entries.is_empty() {
        host_sys::log::warn(&format!("map hold: {ARRIVAL_FLOW} could not be read: no hold"));
    } else if !again {
        host_sys::log::info(&format!(
            "map hold: {} arrival events wait on {} at {} places of {}",
            events.len(),
            content::ainb::hold::FLAG,
            entries.len(),
            arrival_flow()
        ));
    }
    Arrivals { entries, events, table: settings }
}

/// The flow patch that holds the travels' arrivals ([`ARRIVAL_FLOW`]) at each of `entries` ([`arrivals`]), as the
/// merge's patch of layer `layer`: Longshot's own (named under [`content::merge::OWN`]), so its wait loops
/// (`HoldStill`, back through `HoldWait`'s frame) pass the flow patches' loop guard, its events are `longshot.<id>`,
/// and a line about it names Longshot, never the mod of the layer it is applied at. `None` with no entry.
pub(crate) fn arrival_patch(entries: &[String], layer: usize, cache_dir: &Path) -> Option<content::merge::PatchFile> {
    if entries.is_empty() {
        return None;
    }
    let flag = content::ainb::hold::FLAG;
    let mut ops = Vec::with_capacity(entries.len() * 5);
    for (n, entry) in entries.iter().enumerate() {
        let entry = format!("@{entry}");
        let id = |what: &str| format!("{what}{n}");
        let (fade_in, wait, still, fade_out) = (id("HoldFadeIn"), id("HoldWait"), id("HoldStill"), id("HoldFadeOut"));
        ops.extend([
            // (the way out: faded in, then the arrival's first event as the game's)
            serde_json::json!({"op": "action", "id": fade_in, "actor": "UISystemActor", "action": "EventEventFadeIn",
             "params": {"Color": 0, "IsNoPlayAnime": false, "IsWaitEnd": false, "Length": 1}, "next": entry}),
            // (a frame's wait, then the flag again: while it is set, the wait again)
            serde_json::json!({"op": "action", "id": wait, "actor": "EventSystemActor", "action": "EventWait",
             "params": {"Frames": 1, "IsWaitEnd": true}, "next": fade_in}),
            serde_json::json!({"op": "branch", "id": still, "before": fade_in, "flag": flag, "then": wait}),
            // (the way in: black at once, then the wait)
            serde_json::json!({"op": "action", "id": fade_out, "actor": "UISystemActor", "action": "EventEventFadeOut",
             "params": {"Color": 0, "IsNoPlayAnime": true, "IsWaitEnd": true, "Length": 0}, "next": wait}),
            // (at the entry point's start, and after the way out: held while the flag is set)
            serde_json::json!({"op": "branch", "id": id("Held"), "before": entry, "flag": flag, "then": fade_out}),
        ]);
    }
    let text = serde_json::to_vec(&serde_json::json!({
        "description": "Longshot: the travels' arrivals held while a map's loading screen is (game.holdMap)",
        "target": ARRIVAL_FLOW,
        "flow": ops,
    }))
    .ok()?;
    Some(content::merge::PatchFile {
        layer,
        name: format!("{}map-hold-arrival.json", content::merge::OWN),
        host: cache_dir.join("map-hold/arrival.json"),
        text: Some(text),
    })
}

/// The changed graph made and served in the table being built (after the merged files `made`: it is made of what they
/// serve, and is one of them): whether it is served. `again`: a rebuild (logged only when it is a new file).
pub(crate) fn layer(
    b: &mut content::layers::Builder<'_>,
    rom: &dyn content::merge::Rom,
    cache_dir: &Path,
    made: &mut content::merge::Merged,
    again: bool,
) -> bool {
    let Some((bytes, from)) = read(b.table(), rom, REL) else {
        host_sys::log::warn(&format!("map hold: {REL} could not be read: no hold"));
        return false;
    };
    let out = match hold_reveal(&bytes) {
        Ok((out, Held::Changed)) => out,
        Ok((_, Held::Already)) => return true,
        Err(why) => {
            host_sys::log::warn(&format!("map hold: {REL} ({from}) left as it is ({why}): no hold"));
            return false;
        }
    };
    let written = made.written;
    if !content::merge::serve_own(b, rom, cache_dir, made, REL, &out) {
        host_sys::log::warn(&format!("map hold: {REL} could not be written to {}: no hold", cache_dir.display()));
        return false;
    }
    if !again || made.written > written {
        host_sys::log::info(&format!(
            "map hold: the after-load graph ({from}, {} bytes) waits on {} before its loading screen goes ({} bytes)",
            bytes.len(),
            content::ainb::hold::FLAG,
            out.len()
        ));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_patch_adds_the_hold_flag_to_the_flag_list() {
        let t = "GameData/GameDataList.Product.110.byml.zs";
        let p = flag_patch(t, 3, Path::new("/c")).expect("made");
        assert_eq!((p.layer, p.host.as_path()), (3, Path::new("/c/map-hold/flag.json")));
        let read = content::patch::Patch::parse(p.text.as_deref().unwrap()).expect("a patch");
        assert_eq!(read.target, t);
        assert_eq!(read.kind, content::patch::PatchKind::Flags);
        assert_eq!(read.ops.len(), 1);
        assert_eq!(read.ops[0].flag, Some(content::patch::FlagKind::Bool));
        assert_eq!(read.ops[0].key.as_deref(), Some(content::ainb::hold::FLAG));
    }

    #[test]
    fn the_arrival_patch_holds_every_entry_point_of_the_arrivals() {
        let entries = ["EntryPoint0".to_owned(), "KakarikoVillage_Arrive".to_owned()];
        let p = arrival_patch(&entries, 2, Path::new("/c")).expect("made");
        assert_eq!((p.layer, p.host.as_path()), (2, Path::new("/c/map-hold/arrival.json")));
        let read = content::patch::Patch::parse(p.text.as_deref().unwrap()).expect("a patch");
        assert_eq!(read.target, ARRIVAL_FLOW);
        assert_eq!(read.kind, content::patch::PatchKind::Flow);
        assert_eq!(read.ops.len(), 10, "five an entry point");
        let text = String::from_utf8(p.text.clone().unwrap()).unwrap();
        for (n, entry) in entries.iter().enumerate() {
            assert!(text.contains(&format!("\"before\":\"@{entry}\"")), "{entry} held");
            assert!(text.contains(&format!("\"id\":\"Held{n}\"")), "events of its own");
        }
        assert!(arrival_patch(&[], 2, Path::new("/c")).is_none(), "no flow read: no patch");
        assert!(p.name.starts_with(content::merge::OWN), "Longshot's own: {}", p.name);
        assert!(flag_patch("t", 2, Path::new("/c")).unwrap().name.starts_with(content::merge::OWN));
    }

    #[test]
    fn a_rebuild_serves_the_hold_only_when_the_start_did_and_its_files_are_in() {
        // (made, at the start, served until now, held to the next start, given back to the game)
        assert!(served_again(true, true, true, false, false));
        assert!(served_again(true, true, false, false, false), "its mod off, then on again");
        assert!(served_again(true, true, true, true, false), "held as it was: with the hold");
        assert!(!served_again(true, true, false, true, false), "held as it was: without");
        assert!(!served_again(true, true, true, true, true), "the game's own again");
        assert!(!served_again(true, false, false, false, false), "the start had no flag");
        assert!(!served_again(false, true, true, false, false));
        assert!(!wanted(true, true, false), "a first call while the game runs: from the next start");
        assert!(is_file(GRAPH) && is_file("event/eventflow/dm_sy_bancchangearrive.bfevfl.zs"));
        assert!(is_file("gamedata/gamedatalist.product.110.byml.zs") && !is_file("data/y.bin"));
    }

    #[test]
    fn both_patches_whole_or_no_hold() {
        let own = |files, patched, failed| content::merge::Count {
            patch_files: files,
            patched,
            patch_failed: failed,
            ..Default::default()
        };
        assert!(patched(&own(2, 2, 0)));
        assert!(!patched(&own(2, 2, 1)), "an op of its own failed");
        assert!(!patched(&own(2, 1, 0)));
        assert!(!patched(&own(1, 1, 0)), "one was not even made");
    }
}
