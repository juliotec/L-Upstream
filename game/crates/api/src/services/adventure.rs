//! What a save keeps of the mods' maps, and a mod's adventure (`content.adventure`).
//!
//! **The last arrival.** A mod's entrance is there only while its flag is set, and its flag is the session's. So the entrance
//! Link last came by is kept with the save (a store of the host's own, beside the mods': written as the game writes its
//! save), and its flag is set while the save loads. The save itself names his map and his spot, not the entrance.
//!
//! **The place to return to.** A save made in a mod's map cannot load without it. So the last place of the game's own he
//! stood at before he went there is kept too, and the load is sent there when the map is gone ([`crate::save_place`]); he is
//! told so once he is in play.
//!
//! **An adventure.** In a save of the mod's own folder that it has not begun, Link is taken to its start once he is in play;
//! from then on, where its declaration says so, he is taken back when he comes to a map that is none of its own.

use game_core::{call::OwnThread, flags, state, travel};
use game_sites::MainThread;

use crate::bindings::GameMode;
use crate::call::ModId;
use crate::manifest::Saves;
use crate::storage::{Scope, Storage};

use super::Services;

pub(super) use crate::save_place::STORE;
use crate::save_place::{Kept, PLACE, Returned};

/// The key of the last arrival: `"owner/name:Id"`.
pub(super) const ARRIVAL: &str = "arrival";
/// Frames between two asks of an adventure's travel (3 s at 60).
const AGAIN: i64 = 180;
/// Frames of play in another map before a restored flag is known to be of no use (5 s at 60): a map's name read while the
/// game changes it must not take away the entrance a load waits for.
const ELSEWHERE: i64 = 300;
/// Frames between two looks at where Link stands (half a second at 60).
const STANDS: i64 = 30;

/// A travel to a mod's entrance asked for, until Link is there.
struct Asked {
    /// The entrance: `"owner/name:Id"`.
    to: String,
    /// Its map, by the game's name.
    map: String,
    /// A map has loaded since.
    loading: bool,
    /// The save data it was taken in ([`Storage::save_serial`]).
    save: u32,
}

/// What the services keep of it.
#[derive(Default)]
pub(crate) struct AdventureService {
    attached: bool,
    asked: Option<Asked>,
    /// The save data the last arrival was read of ([`Storage::save_serial`]), and the entrance whose flag is set until play.
    serial: u32,
    restore: Option<String>,
    /// Link was out of play since: the load it is set for (a save is read while he still is).
    restoring: bool,
    /// The entrance whose flag a load set, until Link is seen in its map or elsewhere ([`unused_frame`]), and his frames
    /// elsewhere so far.
    restored: Option<(String, i64)>,
    /// The adventure that is played: its mod, and whether the game's opening is skipped.
    playing: Option<(ModId, bool)>,
    /// The frame of its last ask, and why that could not be asked: said once, not at each ask.
    last_ask: i64,
    refused: Option<&'static str>,
    /// The kept entrance last said not to be there: said once, not at each load.
    missing: Option<String>,
    /// Where Link last stood in a map of the game's own, and the save data he did in: kept with the save as he goes into
    /// a mod's map.
    stood: Option<(u32, Kept)>,
    /// The save that loads was sent elsewhere than to its own place, its mod's name with it: told once he is in play.
    tell: Option<(Returned, Option<String>)>,
    /// The mods told they have one and play in the player's own saves.
    warned: Vec<ModId>,
}

impl Services {
    /// The events skipped for the adventure that is played.
    #[must_use]
    pub fn adventure_skips(&self) -> &'static [&'static str] {
        if self.adventure.borrow().playing.as_ref().is_some_and(|(_, skip)| *skip) {
            &content::plan::adventure::OPENING
        } else {
            &[]
        }
    }
}

/// A string kept in the host's store.
fn kept(storage: &Storage, main: &MainThread, key: &str) -> Option<String> {
    let text = storage.get(main, STORE, Scope::Save, key).ok()??;
    content::json::parse(text.as_bytes()).ok()?.as_str().map(str::to_owned)
}

/// A string as JSON. (A reference is a mod's id and an entrance's: letters, digits and `/._-:`.)
fn quoted(s: &str) -> String {
    format!("\"{s}\"")
}

/// What an adventure does in a frame of play in a save of its own.
#[derive(Debug, PartialEq, Eq)]
enum Does {
    /// Link is at its start, and it has not begun: it begins.
    Begin,
    /// Nothing: begun, and he is in one of its maps (or it lets him go elsewhere).
    Nothing,
    /// He is taken to its start (not begun) or back ([`adventure_to`]).
    Travel,
}

/// What an adventure does: `begun` kept with the save, `at_start` his last arrival its start, `in_its_maps` the map he
/// is in one of its own.
fn adventure_does(begun: bool, at_start: bool, stays: bool, in_its_maps: bool) -> Does {
    if !begun && at_start {
        Does::Begin
    } else if begun && (!stays || in_its_maps) {
        Does::Nothing
    } else {
        Does::Travel
    }
}

/// Where an adventure takes Link: back to where he last came by when that is the adventure's own and it has begun, else to
/// its start (`start` and `last` as `"owner/name:Id"`). Once begun, a start with no place at the age he is now gives way to
/// the first of its entrances (`entrances`, their ids) that has one; with none, the start, which the travel refuses.
fn adventure_to(
    id: &ModId,
    start: String,
    last: Option<String>,
    begun: bool,
    entrances: &[String],
    usable: impl Fn(&str) -> bool,
) -> String {
    let own = format!("{id}:");
    if let Some(last) = last.filter(|l| begun && l.starts_with(&own) && usable(l)) {
        return last;
    }
    if !begun || usable(&start) {
        return start;
    }
    entrances.iter().map(|e| format!("{own}{e}")).find(|e| usable(e)).unwrap_or(start)
}

/// What a frame does for a kept arrival ([`restore_frame`]).
#[derive(Debug, PartialEq, Eq)]
enum Restore {
    /// None is being restored.
    Nothing,
    /// This entrance's flag is set.
    Set(String),
    /// The save it was set for has loaded: it is set no more.
    Over(String),
}

/// A frame of a kept arrival's restore. Its flag is set from the save's read until the first frame of play after its load.
/// The load is a map's or the title seen, not a pause alone: a save picked in the pause menu is read while the menu still
/// closes, and Link may be in play for a frame before his map goes.
fn restore_frame(restore: &mut Option<String>, restoring: &mut bool, mode: GameMode) -> Restore {
    let Some(to) = restore.clone() else { return Restore::Nothing };
    if matches!(mode, GameMode::Loading | GameMode::Title) {
        *restoring = true;
    } else if *restoring && mode == GameMode::Play {
        *restore = None;
        return Restore::Over(to);
    }
    Restore::Set(to)
}

/// A frame after a restore: the entrance whose flag is cleared, once Link has been in play in another map for
/// [`ELSEWHERE`] frames on end (he had left the entrance's map by a way of the game's before he saved, so his save starts
/// him at a place of the game's). `elsewhere`: the map he is in is none of the entrance's, `None` when that cannot be said
/// (no map read, or a travel asked for). Seen in its own map, its flag stays.
fn unused_frame(restored: &mut Option<(String, i64)>, play: bool, elsewhere: Option<bool>) -> Option<String> {
    let (_, frames) = restored.as_mut()?;
    match elsewhere.filter(|_| play) {
        None => *frames = 0,
        Some(false) => *restored = None,
        Some(true) => {
            *frames += 1;
            if *frames >= ELSEWHERE {
                return restored.take().map(|(to, _)| to);
            }
        }
    }
    None
}

impl Services {
    /// A reference to a mod's entrance (as [`Services::content_arrival`] takes it) with its mod's name in it: what is
    /// kept with the save, which no caller reads it for.
    pub(crate) fn arrival_name(&self, caller: &ModId, reference: &str) -> String {
        let caller = super::content::mod_tested(caller);
        if reference.starts_with(':') {
            return format!("{caller}{reference}");
        }
        if !reference.contains(':')
            && let Some(id) = self.content_arrival_id(&caller, reference)
        {
            return format!("{caller}:{id}");
        }
        reference.to_owned()
    }

    /// A travel to an entrance was taken (accepted by the game): kept with the save once Link is there. `here`: the map
    /// is the one he is in, where no load may come between, so there is none to wait for.
    pub(crate) fn arrival_asked(&self, main: &MainThread, to: String, map: &str, here: bool) {
        // (kept at once: a save the game makes as the map changes (its autosave) is made before Link has loaded it, and
        // names the entrance he is going to)
        let kept = self.storage.borrow_mut().set(main, STORE, Scope::Save, ARRIVAL, &quoted(&to));
        if let Err(e) = kept {
            host_sys::log::warn(&format!("travel: the arrival at {to} is not kept with the save: {e}"));
        }
        if content::plan::word_of(map).is_some() {
            self.place_keep(main);
        }
        let save = self.storage.borrow().save_serial();
        let mut a = self.adventure.borrow_mut();
        a.asked = Some(Asked { to, map: map.to_owned(), loading: here, save });
        a.restored = None;
    }

    /// The last arrival followed and kept, and what was kept put back as a save loads.
    ///
    /// The kept name is read at each load, whether or not a mod has an entrance now: the save may start at one whose mod
    /// was turned off, and the log says so.
    pub(crate) fn arrivals_step(&mut self, main: &MainThread) {
        let none = !self.content_has_arrivals();
        let storage = self.storage.get_mut();
        let a = self.adventure.get_mut();
        if !std::mem::replace(&mut a.attached, true) {
            storage.attach(main, STORE, crate::manifest::Version::default());
        }
        if none && storage.save_serial() == a.serial && a.tell.is_none() {
            return;
        }
        let mode = self.game_mode();
        let map = travel::current_map();
        if !none {
            self.stands_step(main, mode == GameMode::Play, map.as_deref());
        }
        let storage = self.storage.get_mut();
        let a = self.adventure.get_mut();
        // (one the game took before another save was loaded is not this save's: it must not be kept over its own)
        let serial = storage.save_serial();
        a.asked.take_if(|asked| asked.save != serial);
        if let Some(asked) = &mut a.asked {
            asked.loading |= mode == GameMode::Loading;
            if asked.loading && map.as_deref() == Some(asked.map.as_str()) {
                if let Err(e) = storage.set(main, STORE, Scope::Save, ARRIVAL, &quoted(&asked.to)) {
                    host_sys::log::warn(&format!("travel: the arrival at {} is not kept with the save: {e}", asked.to));
                }
                a.asked = None;
            }
        }
        let mut loaded = None;
        if std::mem::replace(&mut a.serial, serial) != serial {
            a.restore = kept(storage, main, ARRIVAL);
            a.restoring = false;
            a.restored = None;
            loaded = Some(a.restore.clone());
            a.stood = None;
            a.tell = None;
            if let Some(r) = storage.take_returned() {
                // (he starts there now: once saved it is this save's own place, and the next way into a mod's map keeps
                // one anew. The arrival stays: an adventure takes him back to it with the mod on again)
                let _ = storage.remove(main, STORE, Scope::Save, PLACE);
                let arrival = a.restore.clone();
                self.returned(r, arrival.as_deref());
            }
        }
        if mode == GameMode::Play
            && let Some((r, of)) = self.adventure.get_mut().tell.take()
        {
            let told = self.notify(main, &ModId::new(STORE), &r.told(of.as_deref()), None, Some(10.0));
            if let Err(e) = told {
                host_sys::log::warn(&format!("travel: the player could not be told where the save starts: {e}"));
            }
        }
        if let Some(Some(name)) = &loaded
            && self.content_arrival(&ModId::new(""), name).is_none()
        {
            let a = self.adventure.get_mut();
            a.restore = None;
            if a.missing.replace(name.clone()).as_ref() != Some(name) {
                host_sys::log::warn(&format!(
                    "travel: the last arrival this save keeps is at {name}, which is not there: its mod is off, or has no \
                     such entrance any more. The save starts at its own map and spot all the same"
                ));
            }
        }
        let a = self.adventure.get_mut();
        let restore = restore_frame(&mut a.restore, &mut a.restoring, mode);
        if let Restore::Over(to) = &restore {
            a.restored = Some((to.clone(), 0));
        }
        if let Some(name) = loaded {
            // (a save loaded: the entrance Link was last taken to is the save's, or none: the next travel in this map keeps
            // that one's flag and clears the rest; its maps of both ages, as the save may load as either)
            let arrived = name
                .and_then(|n| self.content_arrival(&ModId::new(""), &n))
                .map(|x| super::world::Arrived { maps: x.maps, flag: x.flag });
            self.world.borrow_mut().arrived = arrived;
        }
        // (each frame of the load: the flags the save brings are put over the session's)
        if let Restore::Set(to) = restore {
            self.arrival_flag(&to, true);
        }
        self.restored_step(mode == GameMode::Play);
    }

    /// The load goes to another place than the save's own: the log says so, with the map's mod, and the player is told once
    /// he is in play. `arrival`: the last arrival the save keeps, whose mod it may be.
    fn returned(&mut self, r: Returned, arrival: Option<&str>) {
        let word = content::plan::word_of(&r.from).unwrap_or_default();
        let of = |id: &str| content::plan::word(id) == word;
        // (a mod that is off may still be known here; one that was removed is, by the arrival kept)
        let named = self
            .manifests
            .borrow()
            .iter()
            .find(|(id, _)| of(id.as_str()))
            .map(|(id, m)| (id.to_string(), m.name.clone()));
        let by_arrival = || arrival.and_then(|a| a.split_once(':')).map(|(id, _)| id.to_owned()).filter(|id| of(id));
        let (id, name) = match named {
            Some((id, name)) => (Some(id), Some(name)),
            None => by_arrival().map_or((None, None), |id| (Some(id.clone()), Some(id))),
        };
        host_sys::log::warn(&format!(
            "travel: this save was made in {}, a map of {}, which is not there: its mod is off or removed, or has no such \
             map any more. It starts in {} instead, {}; its file is as it was until the game saves over it",
            r.from,
            id.as_deref().unwrap_or("a mod that is not known here"),
            r.to,
            if r.kept { "where Link last stood before the mods' maps" } else { "where the game begins for his age" },
        ));
        self.adventure.get_mut().tell = Some((r, name));
    }

    /// Where Link stands looked at every [`STANDS`] frames while he is in play in a map of the game's own, and kept with the
    /// save once he is in a mod's, by whatever way.
    fn stands_step(&mut self, main: &MainThread, play: bool, map: Option<&str>) {
        let Some(map) = map.filter(|m| play && !m.is_empty()) else { return };
        if content::plan::word_of(map).is_some() {
            self.place_keep(main);
        } else if self.frame_no() % STANDS == 0
            && self.adventure.get_mut().asked.is_none()
            && let Some(mgr) = flags::GameData::current()
            && let Some(place) = crate::save_place::here(mgr, map)
        {
            self.stands(Kept { place, child: super::world::child_now(Some(mgr)) });
        }
    }

    /// Link stands at a place of the game's own.
    fn stands(&mut self, at: Kept) {
        let save = self.storage.get_mut().save_serial();
        self.adventure.get_mut().stood = Some((save, at));
    }

    /// Link goes into a mod's map: where he last stood in the game's own is kept with the save, once. From one mod's map
    /// into another he stood nowhere since, and what is kept stays.
    fn place_keep(&self, main: &MainThread) {
        let Some((save, at)) = self.adventure.borrow_mut().stood.take() else { return };
        let mut storage = self.storage.borrow_mut();
        if save == storage.save_serial()
            && let Err(e) = storage.set(main, STORE, Scope::Save, PLACE, &at.text())
        {
            host_sys::log::warn(&format!("travel: the place to return to is not kept with the save: {e}"));
        }
    }

    /// The flag a load set cleared when Link turns out to be elsewhere ([`unused_frame`]). The arrival stays kept with the
    /// save: an adventure takes him back to it.
    fn restored_step(&mut self, play: bool) {
        let Some(to) = self.adventure.get_mut().restored.as_ref().map(|(to, _)| to.clone()) else { return };
        let mgr = flags::GameData::current();
        let map = mgr.and_then(state::map).filter(|m| !m.is_empty());
        let asked = self.adventure.get_mut().asked.is_some() || self.world.get_mut().arrivals_asked();
        let elsewhere = self
            .content_arrival(&ModId::new(""), &to)
            .zip(map)
            .filter(|_| !asked)
            .map(|(x, map)| !x.maps.iter().flatten().any(|m| *m == map));
        if let Some(to) = unused_frame(&mut self.adventure.get_mut().restored, play, elsewhere) {
            self.arrival_flag(&to, false);
            self.world.get_mut().arrived = None;
        }
    }

    /// The flag of the entrance `to` (`"owner/name:Id"`) set or cleared, when it is not so already.
    fn arrival_flag(&self, to: &str, on: bool) {
        let flag = self.content_arrival(&ModId::new(""), to).and_then(|x| x.flag);
        if let (Some(flag), Some(mgr)) = (flag, flags::GameData::current()) {
            let h = super::game::flag_hash(&flag);
            if mgr.bool(h) == Some(!on) {
                let _ = mgr.set_bool_queued(&mut OwnThread, h, on);
            }
        }
    }

    /// The adventure that is played: the first running mod's that has one and plays in saves of its own.
    fn adventure_now(&self) -> Option<(ModId, std::rc::Rc<content::plan::Adventure>)> {
        for (id, a) in self.content_adventures() {
            // (its own save folder: the manifest says so, and the run plays in the folder the mod is an owner of, which a
            // system mod, left out of the choice of a folder, is not)
            if self.manifest(id.as_str()).is_some_and(|m| m.saves == Saves::Separate)
                && self.plays_in_own_profile(id.as_str())
            {
                return Some((id, a));
            }
            let mut s = self.adventure.borrow_mut();
            if !s.warned.contains(&id) {
                host_sys::log::warn(&format!(
                    "mods: {id}: its adventure is not played: a mod with one has saves = \"separate\" in its mod.toml, and \
                     plays in the save folder it owns"
                ));
                s.warned.push(id);
            }
        }
        None
    }

    /// The adventure's frame: its start, and Link kept in its maps.
    pub(crate) fn adventure_step(&mut self, main: &MainThread) {
        let now = self.adventure_now();
        let playing = now.as_ref().map(|(id, a)| (id.clone(), a.skip_opening));
        if self.adventure.get_mut().playing != playing {
            if let Some((id, _)) = &playing {
                host_sys::log::info(&format!("mods: {id}: its adventure is played"));
            }
            self.adventure.get_mut().playing = playing;
        }
        let Some((id, a)) = now else { return };
        let frame = self.frame_no();
        if self.game_mode() != GameMode::Play || !self.storage.get_mut().save_open() {
            return;
        }
        let Some(map) = travel::current_map() else { return };
        let start = self.arrival_name(&id, &a.start);
        let begun = format!("begun:{id}:{}", a.id);
        let (last, is_begun) = {
            let storage = self.storage.get_mut();
            (kept(storage, main, ARRIVAL), kept(storage, main, &begun).is_some())
        };
        // (the arrival is kept as the game takes the travel, before Link has left the map he is in: he is there once
        // none is waited for)
        let there = last.as_deref() == Some(start.as_str()) && self.adventure.get_mut().asked.is_none();
        let does = adventure_does(is_begun, there, a.stays, a.has(&map));
        if does == Does::Begin {
            // (he is there: it has begun)
            let set = self.storage.get_mut().set(main, STORE, Scope::Save, &begun, &quoted("yes"));
            if let Err(e) = set {
                host_sys::log::warn(&format!("mods: {id}: its adventure's beginning is not kept with the save: {e}"));
                return;
            }
            host_sys::log::info(&format!("mods: {id}: its adventure begins in {map}"));
            return;
        }
        if does == Does::Nothing {
            self.adventure.get_mut().refused = None;
            return;
        }
        let s = self.adventure.get_mut();
        // (one asked for is given the time of a load before it is asked for again)
        if frame - s.last_ask < if s.asked.is_some() { 4 * AGAIN } else { AGAIN } {
            return;
        }
        s.last_ask = frame;
        // (his last entrance, if it is still the mod's and has a place at the age he is now)
        let child = travel::situation().is_none_or(|s| s.child);
        let usable =
            |name: &str| self.content_arrival(&id, name).is_some_and(|x| x.maps[usize::from(!child)].is_some());
        let to = adventure_to(&id, start, last, is_begun, &a.entrances, usable);
        let asked = match self.content_arrival(&id, &to) {
            Some(x) => self.arrival_ask(&to, &x, false).map(|_| ()),
            None => Err("no such entrance"),
        };
        // (asked for: one not taken is logged as such, and asked again)
        if asked.is_ok() {
            self.adventure.get_mut().refused = None;
        }
        match asked {
            Ok(()) if is_begun => host_sys::log::info(&format!(
                "mods: {id}: {map} is no map of its adventure's: a travel to {to} asked for"
            )),
            Ok(()) => host_sys::log::info(&format!(
                "mods: {id}: a new game: a travel to its adventure's start, {to}, asked for"
            )),
            Err(why) if self.adventure.get_mut().refused.replace(why) != Some(why) => {
                host_sys::log::warn(&format!("mods: {id}: its adventure's travel to {to}: {why}"));
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::disk::MemDisk;
    use crate::storage::Note;

    #[test]
    fn an_adventure_begins_stays_and_brings_him_back() {
        assert_eq!(adventure_does(false, true, true, true), Does::Begin, "a new game, at its start");
        assert_eq!(adventure_does(false, false, true, false), Does::Travel, "a new game elsewhere: to its start");
        assert_eq!(
            adventure_does(false, false, false, false),
            Does::Travel,
            "even when it lets him go: it begins first"
        );
        assert_eq!(adventure_does(true, false, true, true), Does::Nothing, "begun, in its maps");
        assert_eq!(adventure_does(true, false, true, false), Does::Travel, "begun, out of them: back");
        assert_eq!(adventure_does(true, false, false, false), Does::Nothing, "begun, and it lets him go");
        assert_eq!(adventure_does(true, true, true, false), Does::Travel, "begun is kept once: back, not begun again");
    }

    #[test]
    fn an_adventure_takes_him_back_to_where_he_last_came_by() {
        let id = ModId::new("a/b");
        let start = || "a/b:Shore".to_owned();
        let all = |_: &str| true;
        let gates = ["Shore", "Cave", "Tower"].map(str::to_owned);
        assert_eq!(adventure_to(&id, start(), Some("a/b:Cave".to_owned()), true, &gates, all), "a/b:Cave");
        assert_eq!(
            adventure_to(&id, start(), Some("a/b:Cave".to_owned()), false, &gates, all),
            "a/b:Shore",
            "not begun: its start"
        );
        let other = Some("c/d:Gate".to_owned());
        assert_eq!(adventure_to(&id, start(), other, true, &gates, all), "a/b:Shore", "another mod's");
        assert_eq!(
            adventure_to(&id, start(), Some("a/bc:Gate".to_owned()), true, &gates, all),
            "a/b:Shore",
            "a mod of a longer id"
        );
        assert_eq!(adventure_to(&id, start(), None, true, &gates, all), "a/b:Shore");
        // (a gate with no place at Link's age, or one a mod update took away: his start)
        let cave = || Some("a/b:Cave".to_owned());
        assert_eq!(adventure_to(&id, start(), cave(), true, &gates, |e| e != "a/b:Cave"), "a/b:Shore", "unusable");
        // (an adult, with a start and a last gate for the child alone: the first gate that has a place for him)
        let tower = |e: &str| e == "a/b:Tower";
        assert_eq!(adventure_to(&id, start(), cave(), true, &gates, tower), "a/b:Tower");
        assert_eq!(adventure_to(&id, start(), None, false, &gates, tower), "a/b:Shore", "a new game is the child's");
        assert_eq!(
            adventure_to(&id, start(), cave(), true, &gates, |_| false),
            "a/b:Shore",
            "none: the travel says why"
        );
    }

    #[test]
    fn a_kept_arrival_is_set_while_the_save_loads() {
        let (mut restore, mut restoring) = (Some("a/b:Cave".to_owned()), false);
        let set = || Restore::Set("a/b:Cave".to_owned());
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Play), set(), "read in play: at once");
        // (the pause menu it was picked in closes, and Link updates once before his map goes: not the load)
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Paused), set());
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Play), set(), "no load yet");
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Loading), set(), "the load");
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Movie), set(), "an event as he arrives");
        assert_eq!(
            restore_frame(&mut restore, &mut restoring, GameMode::Play),
            Restore::Over("a/b:Cave".to_owned()),
            "in play after it: done"
        );
        assert_eq!(restore, None);
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Loading), Restore::Nothing, "nothing kept");
        let (mut restore, mut restoring) = (Some("a/b:Cave".to_owned()), false);
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Title), set(), "loaded from the title");
        assert_eq!(restore_frame(&mut restore, &mut restoring, GameMode::Play), Restore::Over("a/b:Cave".to_owned()));
    }

    /// A game in play, whatever its memory says.
    struct InPlay;

    impl game_api::StateGame for InPlay {
        fn read(&self) -> Option<game_api::state::State> {
            Some(game_api::state::State { mode: game_api::state::Mode::Play, ..Default::default() })
        }
    }

    /// A mod with an adventure in its content alone (no script), its save folder its own when `own`.
    fn with_an_adventure(own: bool) -> (Services, MainThread) {
        travel::fake::alone();
        host_sys::fake::reset();
        // (a save is loaded: a travel to an entrance is asked of its flags)
        flags::fake_bools(0x9100_0000, &[]);
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        s.game.state = Arc::new(InPlay);
        let id = ModId::new("a/b");
        let toml = "id = \"a/b\"\nname = \"B\"\nversion = \"1.0.0\"\napi = \"0.1\"\nruntime = \"js\"\ncontent = \"content.ts\"\nmultiplayer = \"all\"\npermissions = [\"content.add\"]\nsaves = \"separate\"\n";
        let m = crate::manifest::parse_toml(toml.as_bytes(), crate::manifest::Reader::Player).expect("a manifest");
        s.set_manifest(&id, Some(Arc::new(m)));
        let mut c = content::plan::Content::new("a/b", "en");
        let shore = c
            .declare(
                "entrance",
                br#"{"id": "Shore", "map": "Isle", "age": "none", "position": [0, 0, 0], "always": true}"#,
            )
            .expect("an entrance");
        c.declare("exit", format!(r#"{{"id": "Out", "map": "Isle", "age": "none", "center": [0, 0, 0], "size": [1, 1, 1], "to": "{shore}"}}"#).as_bytes())
            .expect("an exit");
        c.declare("adventure", format!(r#"{{"id": "Castaway", "start": "{shore}"}}"#).as_bytes()).expect("declared");
        s.content_added(&id, c);
        if own {
            let owners = std::collections::BTreeMap::from([("a/b".to_owned(), None)]);
            let profile = crate::profiles::Profile { folder: Some("a~b".into()), owners, ..Default::default() };
            s.set_saves(crate::profiles::Run { base: Some("/u".into()), profile });
        }
        let notes = s.storage.get_mut().notes();
        s.arrivals_step(&main);
        notes.note(Note::Read(0));
        s.save_frame(&main, 0, None);
        (s, main)
    }

    #[test]
    fn a_new_game_in_the_mods_own_folder_is_taken_to_the_start_and_begins_there() {
        let (mut s, main) = with_an_adventure(true);
        travel::fake::link_in("Field");
        s.frame_no.set(1000);
        assert!(s.adventure_skips().is_empty());
        s.world_step(&main);
        assert_eq!(s.adventure_skips(), content::plan::adventure::OPENING, "its opening is skipped");
        assert_eq!(s.world.get_mut().arrival_names(), ["a/b:Shore"], "{:?}", host_sys::fake::log_lines());
        let begun = |s: &mut Services| kept(s.storage.get_mut(), &main, "begun:a/b:Castaway").is_some();
        // (the game takes it, which a frame sees before its save: his arrival is kept at once, but he is still where he
        // was)
        travel::fake::taken_and_answered("Isle", true);
        s.arrivals_settle(&main);
        s.world_step(&main);
        assert_eq!(kept(s.storage.get_mut(), &main, ARRIVAL).as_deref(), Some("a/b:Shore"));
        assert!(!begun(&mut s), "not begun in the map he leaves");
        // (there, after a load)
        s.adventure.get_mut().asked.as_mut().expect("waited for").loading = true;
        travel::fake::link_in("Isle");
        s.world_step(&main);
        assert!(begun(&mut s), "begun at its start");
    }

    #[test]
    fn an_adventure_is_not_played_in_the_players_own_saves() {
        let (mut s, main) = with_an_adventure(false);
        travel::fake::link_in("Field");
        s.frame_no.set(1000);
        s.world_step(&main);
        s.world_step(&main);
        assert!(!s.world.get_mut().arrivals_asked() && s.adventure_skips().is_empty());
        let said =
            host_sys::fake::log_lines().iter().filter(|(_, l)| l.contains("its adventure is not played")).count();
        assert_eq!(said, 1, "said, once");
    }

    #[test]
    fn a_mod_of_content_alone_is_on_and_a_stopped_script_is_not() {
        let (s, _) = with_an_adventure(true);
        assert_eq!(s.content_adventures().len(), 1, "content alone");
        // (and its entrances are in the Teleport list: a map needs no script)
        let listed = |s: &Services| s.places().into_iter().map(|p| p.entrance).collect::<Vec<_>>();
        assert_eq!(listed(&s), ["Shore"]);
        let mut s = s;
        let id = ModId::new("a/b");
        let toml = "id = \"a/b\"\nname = \"B\"\nversion = \"1.0.0\"\napi = \"0.1\"\nruntime = \"js\"\nentry = \"main.ts\"\ncontent = \"content.ts\"\nmultiplayer = \"all\"\npermissions = [\"content.add\"]\nsaves = \"separate\"\n";
        let m = crate::manifest::parse_toml(toml.as_bytes(), crate::manifest::Reader::Player).expect("a manifest");
        s.set_manifest(&id, Some(Arc::new(m)));
        assert!(s.content_adventures().is_empty() && listed(&s).is_empty(), "its script does not run");
        s.running.get_mut().insert(id, false);
        assert_eq!(s.content_adventures().len(), 1, "it runs");
    }

    #[test]
    fn a_restored_flag_is_cleared_once_link_plays_elsewhere() {
        let cave = || Some(("a/b:Cave".to_owned(), 0));
        let mut r = cave();
        assert_eq!(unused_frame(&mut r, true, Some(false)), None, "he is in its map");
        assert_eq!(r, None, "its flag stays");
        // (he had left by one of the game's exits before he saved)
        let mut r = cave();
        for _ in 1..ELSEWHERE {
            assert_eq!(unused_frame(&mut r, true, Some(true)), None, "not at once: a map's name may be the last one's");
        }
        assert_eq!(unused_frame(&mut r, true, Some(true)).as_deref(), Some("a/b:Cave"));
        assert_eq!(r, None, "once");
        // (a load, a map not read or a travel asked for between: counted again from there)
        let mut r = cave();
        for between in [(false, Some(true)), (true, None)] {
            for _ in 1..ELSEWHERE {
                assert_eq!(unused_frame(&mut r, true, Some(true)), None);
            }
            assert_eq!(unused_frame(&mut r, between.0, between.1), None);
        }
        assert_eq!(r, cave());
    }

    #[test]
    fn an_entrances_name_is_kept_with_its_mod_and_id() {
        let s = Services::for_tests(Arc::new(MemDisk::new()));
        let me = ModId::new("me/maps");
        let mut c = content::plan::Content::new("me/maps", "en");
        let name =
            c.declare("entrance", br#"{"id": "Gate", "map": "Field", "position": [0, 0, 0]}"#).expect("declared");
        s.content_added(&me, c);
        // (each form world.travelTo takes, the name entrance() gave too: read back with no caller)
        for form in [":Gate", "me/maps:Gate", name.as_str()] {
            assert_eq!(s.arrival_name(&me, form), "me/maps:Gate", "{form}");
        }
        assert!(s.content_arrival(&ModId::new(""), &s.arrival_name(&me, &name)).is_some());
        let tests = ModId::new("tests:me/maps");
        assert_eq!(s.arrival_name(&tests, ":Gate"), "me/maps:Gate", "a mod's tests are the mod");
        assert_eq!(s.arrival_name(&me, "x/y:Door"), "x/y:Door", "another mod's");
    }

    #[test]
    fn a_save_whose_last_arrival_is_not_there_is_named_as_it_loads() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let notes = s.storage.get_mut().notes();
        s.arrivals_step(&main);
        let load = |s: &mut Services| {
            notes.note(Note::Read(3));
            s.save_frame(&main, 0, Some(false));
            s.arrivals_step(&main);
            s.arrivals_step(&main);
        };
        let said =
            || host_sys::fake::log_lines().iter().filter(|(_, l)| l.contains("is at a/b:Gate, which is not")).count();
        load(&mut s);
        s.storage.get_mut().set(&main, STORE, Scope::Save, ARRIVAL, &quoted("a/b:Gate")).unwrap();
        notes.note(Note::Request);
        notes.note(Note::Written(3));
        s.save_frame(&main, 0, Some(false));
        assert_eq!(said(), 0);
        // (no mod has an entrance: its mod is off)
        load(&mut s);
        load(&mut s);
        assert_eq!(said(), 1, "once, not at each load");
        // (another mod has, and then the mod itself, without that one and with it)
        for (id, entrance, more) in [("c/d", "Gate", 1), ("a/b", "Door", 1), ("a/b", "Gate", 0)] {
            let mut c = content::plan::Content::new(id, "en");
            let def = format!(r#"{{"id": "{entrance}", "map": "Field", "position": [0, 0, 0]}}"#);
            c.declare("entrance", def.as_bytes()).expect("declared");
            s.content_added(&ModId::new(id), c);
            s.adventure.get_mut().missing = None;
            let before = said();
            load(&mut s);
            assert_eq!(said() - before, more, "{id}:{entrance}");
        }
    }

    /// A game with saves in slots, as the host's file system and the services see them, and the mods' maps that are there.
    struct Saves {
        s: Services,
        main: MainThread,
        slots: std::collections::HashMap<i32, Vec<u8>>,
        maps: Vec<&'static str>,
    }

    const CELLAR: &str = "M11111111_Cellar";
    const CAVE: &str = "M22222222_Cave";

    impl Saves {
        fn new() -> Saves {
            travel::fake::alone();
            host_sys::fake::reset();
            let main = MainThread::for_tests();
            let mut s = Services::for_tests(Arc::new(MemDisk::new()));
            s.game.state = Arc::new(InPlay);
            s.arrivals_step(&main);
            Saves { s, main, slots: std::collections::HashMap::new(), maps: vec![CELLAR, CAVE] }
        }
        /// Link, the child, stands at `x` in a map of the game's own.
        fn stands(&mut self, map: &str, x: f32) {
            let place = crate::save_place::SavePlace { map: map.into(), at: [x, 0.0, 0.0], turn: 0.0, room: -1 };
            self.s.stands(Kept { place, child: true });
        }
        /// The game takes his travel to an entrance in `map`.
        fn goes(&mut self, map: &str) {
            self.s.arrival_asked(&self.main, "a/b:Gate".into(), map, false);
        }
        /// The game saves in `slot`, Link in `map`.
        fn saves(&mut self, slot: i32, map: &str) {
            let path =
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../../games/oot/saves/kokiri-start/slot_00/progress.sav");
            let own = std::fs::read(path).expect("a save of the repository's");
            let at = crate::save_place::SavePlace { map: map.into(), at: [9.0; 3], turn: 0.0, room: -1 };
            self.slots.insert(slot, at.put(&own).expect("a save there"));
            let notes = self.s.storage.get_mut().notes();
            notes.note(Note::Request);
            notes.note(Note::Written(slot));
            self.s.save_frame(&self.main, 0, Some(false));
        }
        /// The game loads `slot`: where it starts Link.
        fn loads(&mut self, slot: i32) -> (String, f32) {
            let own = self.slots[&slot].clone();
            let there = |m: &str| content::plan::word_of(m).is_none() || self.maps.contains(&m);
            let data = self.s.storage.get_mut().slot_data();
            let given = crate::save_place::open(&data, slot, &own, there, || None).expect("a place");
            self.s.storage.get_mut().notes().note(Note::Read(slot));
            self.s.save_frame(&self.main, 0, Some(false));
            self.s.arrivals_step(&self.main);
            let p = crate::save_place::SavePlace::of(given.as_ref().unwrap_or(&own)).expect("a place");
            (p.map, p.at[0])
        }
        fn kept(&mut self) -> Option<Kept> {
            let text = self.s.storage.get_mut().get(&self.main, STORE, Scope::Save, PLACE).expect("the store");
            text.and_then(|t| Kept::read(&t))
        }
        /// How often a line with this was logged.
        fn said(&self, what: &str) -> usize {
            host_sys::fake::log_lines().iter().filter(|(_, l)| l.contains(what)).count()
        }
    }

    #[test]
    fn a_save_in_a_mods_map_starts_where_he_stood_before_it_while_the_map_is_gone() {
        let mut g = Saves::new();
        g.stands("KakarikoVillage_Child", 5.0);
        g.goes(CELLAR);
        // (the game's own save as the map changes: before he is there)
        g.saves(1, CELLAR);
        assert_eq!(g.loads(1), (CELLAR.into(), 9.0), "the mod is on: where it was made");
        assert!(g.kept().is_some() && g.said("made in") == 0);
        g.maps.clear();
        assert_eq!(g.loads(1), ("KakarikoVillage_Child".into(), 5.0), "off, removed or its map renamed");
        assert_eq!(g.said("this save was made in M11111111_Cellar"), 1);
        assert!(g.s.adventure.get_mut().tell.is_none(), "told, as he is in play");
        assert_eq!(g.kept(), None, "he starts there: no place to return to any more");
        // (nothing was saved over it: it still says both)
        assert_eq!(g.loads(1), ("KakarikoVillage_Child".into(), 5.0), "again");
        g.maps = vec![CELLAR];
        assert_eq!(g.loads(1), (CELLAR.into(), 9.0), "the mod on again: where he was");
        assert!(g.kept().is_some());
        // (the same with the mod off, and the game saves as he starts: the save is that place's from then on)
        g.maps.clear();
        g.loads(1);
        g.saves(1, "KakarikoVillage_Child");
        g.maps = vec![CELLAR];
        assert_eq!(g.loads(1).0, "KakarikoVillage_Child");
        assert_eq!(g.kept(), None, "nothing of it stays behind");
        // (the arrival is still kept, for an adventure: with none he stays where he saved)
        g.stands("KakarikoVillage_Child", 5.0);
        for _ in 0..3 {
            g.s.world_step(&g.main);
        }
        assert_eq!(kept(g.s.storage.get_mut(), &g.main, ARRIVAL).as_deref(), Some("a/b:Gate"));
        assert!(g.s.world.get_mut().arrival_names().is_empty(), "no travel is asked for him");
    }

    #[test]
    fn the_place_kept_is_the_games_through_two_mods_maps_and_each_slots_own() {
        let mut g = Saves::new();
        g.stands("KakarikoVillage_Child", 5.0);
        g.goes(CELLAR);
        g.goes(CAVE);
        g.s.stands_step(&g.main, true, Some(CAVE));
        g.saves(1, CAVE);
        g.stands("Market_Child", 6.0);
        g.goes(CAVE);
        g.saves(2, CAVE);
        g.maps = vec![CELLAR];
        assert_eq!(g.loads(1), ("KakarikoVillage_Child".into(), 5.0));
        assert_eq!(g.loads(2), ("Market_Child".into(), 6.0));
        // (a slot deleted takes its place with it: a save put there by hand has none, and here no start positions either)
        g.s.storage.get_mut().notes().note(Note::Deleted(2));
        g.s.save_frame(&g.main, 0, Some(false));
        let data = g.s.storage.get_mut().slot_data();
        assert_eq!(data.get(2, STORE, PLACE), None);
        assert!(data.get(1, STORE, PLACE).is_some());
        let none = crate::save_place::open(&data, 2, &g.slots[&2], |m| m == "Market_Child", || None);
        assert!(none.is_err(), "{none:?}");
    }

    #[test]
    fn a_save_in_the_games_own_map_loads_there_whatever_arrival_it_keeps() {
        let mut g = Saves::new();
        g.stands("KakarikoVillage_Child", 5.0);
        g.goes("KakarikoVillage_Child");
        g.saves(1, "KakarikoVillage_Child");
        g.maps.clear();
        assert_eq!(g.loads(1), ("KakarikoVillage_Child".into(), 9.0), "the spot it was made at");
        assert_eq!((g.said("is at a/b:Gate, which is not there"), g.said("made in")), (1, 0));
        assert_eq!(g.s.adventure.get_mut().restore, None, "no flag is waited for");
    }

    #[test]
    fn where_he_stood_in_another_save_is_not_this_ones() {
        let mut g = Saves::new();
        g.saves(1, "Market_Child");
        g.saves(2, "Market_Child");
        g.loads(1);
        g.stands("KakarikoVillage_Child", 5.0);
        g.s.storage.get_mut().notes().note(Note::Read(2));
        g.s.save_frame(&g.main, 0, Some(false));
        g.goes(CELLAR);
        assert_eq!(g.kept(), None);
    }

    #[test]
    fn a_new_game_in_a_used_slot_has_nothing_of_the_last_one() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        s.storage.get_mut().attach(&main, STORE, crate::manifest::Version::default());
        let notes = s.storage.get_mut().notes();
        let begun = "begun:a/b:Castaway";
        let read = |s: &mut Services| {
            let st = s.storage.get_mut();
            (kept(st, &main, ARRIVAL), kept(st, &main, begun))
        };
        // (a playthrough begun and saved in slot 3)
        notes.note(Note::Read(3));
        s.save_frame(&main, 0, Some(false));
        s.storage.get_mut().set(&main, STORE, Scope::Save, ARRIVAL, &quoted("a/b:Cave")).unwrap();
        s.storage.get_mut().set(&main, STORE, Scope::Save, begun, &quoted("yes")).unwrap();
        notes.note(Note::Request);
        notes.note(Note::Written(3));
        s.save_frame(&main, 0, Some(false));
        notes.note(Note::Read(3));
        s.save_frame(&main, 0, Some(false));
        assert_eq!(read(&mut s), (Some("a/b:Cave".to_owned()), Some("yes".to_owned())), "that save's");
        // (the title screen, then a new game in the same slot: nothing from its first frame of play on)
        s.save_frame(&main, 0, Some(true));
        assert_eq!(read(&mut s), (None, None), "the title screen");
        notes.note(Note::Created(3));
        s.save_frame(&main, 0, Some(false));
        assert!(s.storage.get_mut().save_open());
        assert_eq!(read(&mut s), (None, None), "the new game, before its first save");
        // (its first save takes the last playthrough's data out of the slot)
        notes.note(Note::Request);
        notes.note(Note::Written(3));
        s.save_frame(&main, 0, Some(false));
        notes.note(Note::Read(3));
        s.save_frame(&main, 0, Some(false));
        assert_eq!(read(&mut s), (None, None), "loaded back");
    }
}
