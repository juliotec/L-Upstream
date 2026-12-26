//! `game.holdMap`: the loading screen kept up over a loaded map while a mod puts its things in it. The game's side is
//! `content::ainb::hold` (the after-load graph waits on a flag before it lets the screen go, served changed by
//! [`crate::map_hold`]); here the holds are counted and the flag is set while one of the load's is held.
//!
//! A load is the map watch's (`game_core::watch`): `mapLoading` opens it, `mapLoaded` marks it loaded (alone for a
//! load under way when the watch began), and one that ends with no map (back to the title) closes it. Holds are
//! taken while it is open; from the frame after `mapLoaded` (the frame its listeners took theirs in) the flag is true
//! while any is held, for [`HOLD_MAX`] at most (the flag is Longshot's own, `content::ainb::hold::FLAG`, added to the
//! game's flag list by [`crate::map_hold`]: nothing of the game sets it). When the last hold goes, the time is up or the
//! next load begins, the flag is false again and the load's holds end. A flag that may still be true is cleared again
//! each frame, in a load or out of one, until it reads false: left true, the screen would never go. A mod whose `state.write` is taken back holds
//! nothing from the next frame.

use std::time::Duration;

use game_sites::MainThread;

use crate::bindings::{HandleType, MapHoldApi, Permission};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::Handle;

use super::Services;
use super::slots::Slots;

/// Holds at once, all mods together.
pub const HOLDS_MAX: usize = 32;
/// The longest a load's screen is held after `mapLoaded`.
pub const HOLD_MAX: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// No load open: no hold may be taken.
    Idle,
    /// A map loads.
    Loading,
    /// The map is loaded, since then (`host_sys::time::now_ns`); the screen is held while a hold is.
    Loaded(i64),
}

pub(crate) struct MapHolds {
    holds: Slots<LiveKey>,
    phase: Phase,
    /// The flag was set for this load.
    set: bool,
    /// The flag may be true in the game: from a write of it until it reads false ([`Services::map_hold_clear`]).
    up: bool,
    /// The log said it could not be cleared.
    told: bool,
}

impl Default for MapHolds {
    fn default() -> Self {
        Self {
            holds: Slots::new(HandleType::MapHold, HOLDS_MAX),
            phase: Phase::Idle,
            set: false,
            up: false,
            told: false,
        }
    }
}

/// The flag written, unless it reads so already: whether it reads `on` now.
fn write_flag(on: bool) -> bool {
    let Some(mgr) = game_core::flags::GameData::current() else { return false };
    let h = super::game::flag_hash(content::ainb::hold::FLAG);
    mgr.bool(h) == Some(on) || (mgr.set_bool(h, on).is_ok() && mgr.bool(h) == Some(on))
}

impl Services {
    /// `game.holdMap`.
    pub(crate) fn map_hold_take(&self, cx: &CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let h = {
            let mut s = self.map_holds.borrow_mut();
            if s.phase == Phase::Idle {
                return Err(ApiError::context(
                    "a map is held only while it loads (from mapLoading) or at its mapLoaded, before its screen goes",
                ));
            }
            let Some(h) = s.holds.insert(&id, LiveKey::default()) else {
                return Err(ApiError::limit(format!(
                    "{HOLDS_MAX} map holds are held at once, all mods together: release one first"
                )));
            };
            h
        };
        let owner = id.clone();
        let key = self.live_add(main, &id, "a map's loading screen held (game.holdMap)".into(), move |s, _| {
            s.map_hold_give(&owner, h);
        });
        if let Some(k) = self.map_holds.borrow_mut().holds.get_mut(&id, h) {
            *k = key;
        }
        Ok(h)
    }

    fn map_hold_give(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        self.map_holds.borrow_mut().holds.remove(id, h)
    }

    /// Every hold of the load ended (its screen went, or the next load began).
    fn map_holds_end(&self) {
        self.map_holds_drop(|_| true);
    }

    /// The holds of the mods `whose` says ended.
    fn map_holds_drop(&self, whose: impl Fn(&ModId) -> bool) {
        let keys: Vec<LiveKey> = {
            let mut s = self.map_holds.borrow_mut();
            let all: Vec<(ModId, Handle)> =
                s.holds.iter().filter(|(_, id, _)| whose(id)).map(|(h, id, _)| (id.clone(), h)).collect();
            all.into_iter().filter_map(|(id, h)| s.holds.remove(&id, h)).collect()
        };
        for k in keys {
            self.live_end(k);
        }
    }

    /// The map watch saw a load begin (`loaded` false) or end.
    pub(crate) fn map_hold_event(&self, loaded: bool) {
        if loaded {
            // (from Idle too: a load under way when the watch began is told only at its end)
            self.map_holds.borrow_mut().phase = Phase::Loaded(host_sys::time::now_ns());
            return;
        }
        self.map_holds_end();
        let mut s = self.map_holds.borrow_mut();
        s.phase = Phase::Loading;
        s.set = false;
        drop(s);
        self.map_hold_clear();
    }

    /// The flag false in the game again, when it may be true. One that cannot be cleared now (said once) is tried again
    /// at the next frame ([`Self::map_hold_step`]).
    fn map_hold_clear(&self) {
        let mut s = self.map_holds.borrow_mut();
        if !s.up {
            return;
        }
        if write_flag(false) {
            (s.up, s.told) = (false, false);
        } else if !std::mem::replace(&mut s.told, true) {
            host_sys::log::warn("mods: a map's hold: the game's flag could not be cleared: tried again each frame");
        }
    }

    /// The load that was open ended with no map (back to the title), or is watched no more: nothing is told of it, its
    /// holds end here.
    pub(crate) fn map_hold_no_map(&self) {
        if self.map_holds.borrow().phase != Phase::Loading {
            return;
        }
        self.map_holds_end();
        self.map_holds.borrow_mut().phase = Phase::Idle;
    }

    /// Whether a load is open or a hold is held: the map watch stays on until its `mapLoaded` and its end are seen,
    /// whatever the mods still listen to.
    pub(crate) fn map_hold_open(&self) -> bool {
        let s = self.map_holds.borrow();
        s.phase != Phase::Idle || s.holds.iter().next().is_some()
    }

    /// The hold is on for this load: said when the load opens with a scene of the game's that nothing holds.
    fn map_hold_said(&self) {
        let h = super::game::flag_hash("Sequence_ReservedBootEventName");
        let name = game_core::flags::GameData::current().and_then(|m| m.text(h)).unwrap_or_default();
        if !crate::map_hold::holds_event(&name) {
            let s = self.map_holds.borrow();
            let who: Vec<String> = s.holds.iter().map(|(_, id, _)| id.to_string()).collect();
            host_sys::log::warn(&format!(
                "mods: a map's hold: this load opens with the game's {name}, which is not held (only a load with no \
                 event and a travel's arrival are): the map shows at once (held by {})",
                who.join(", ")
            ));
        }
    }

    /// Once a frame, after the game's events: the flag set while a loaded map's hold is held, and the holds ended
    /// when the screen may go.
    pub(crate) fn map_hold_step(&self, _main: &MainThread) {
        // (the player took the permission back: as if the mod had let go)
        self.map_holds_drop(|id| !self.holds_p(id, Permission::StateWrite));
        let (phase, n) = {
            let s = self.map_holds.borrow();
            (s.phase, s.holds.iter().count())
        };
        let Phase::Loaded(since) = phase else {
            self.map_hold_clear();
            return;
        };
        let late = u128::try_from(host_sys::time::now_ns() - since).is_ok_and(|ns| ns >= HOLD_MAX.as_nanos());
        if n > 0 && !late {
            if self.map_holds.borrow().set {
                return;
            }
            let set = write_flag(true);
            {
                let mut s = self.map_holds.borrow_mut();
                s.set = set;
                // (a write that failed may have reached the game all the same; with no flags there was none)
                s.up |= game_core::flags::GameData::current().is_some();
            }
            if set {
                self.map_hold_said();
                return;
            }
            host_sys::log::warn("mods: a map's hold: the game's flag could not be set; its screen goes now");
        }
        if late && n > 0 {
            let who: Vec<String> = self.map_holds.borrow().holds.iter().map(|(_, id, _)| id.to_string()).collect();
            host_sys::log::warn(&format!(
                "mods: a map's loading screen was held {} s, the most: it goes now (held by {})",
                HOLD_MAX.as_secs(),
                who.join(", ")
            ));
        }
        self.map_holds_end();
        {
            let mut s = self.map_holds.borrow_mut();
            (s.phase, s.set) = (Phase::Idle, false);
        }
        self.map_hold_clear();
    }
}

impl MapHoldApi for Services {
    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        cx.main()?;
        if let Some(key) = self.map_hold_give(cx.mod_id, this) {
            self.live_end(key);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::{CallHost, HeapCharge, HeapCounter, Promise, Settlements};
    use crate::disk::MemDisk;
    use crate::error::ErrorClass;
    use crate::manifest::{Reader, parse};
    use crate::perms::Grants;
    use crate::value::{CallbackId, Value};
    use std::sync::Arc;

    struct Host(Arc<Settlements>);

    impl CallHost for Host {
        fn promise(&mut self) -> Promise {
            self.0.promise(1)
        }
        fn call_now(&mut self, _cb: CallbackId) -> ApiResult<Value> {
            Err(ApiError::host("none"))
        }
        fn keep(&mut self, _cb: CallbackId) {}
        fn release(&mut self, _cb: CallbackId) {}
        fn charge(&mut self, bytes: usize) -> Option<HeapCharge> {
            HeapCharge::take(&HeapCounter::new(1 << 20), bytes)
        }
        fn fault(&mut self, _at: &str, _what: &str) {}
    }

    #[test]
    fn a_hold_is_taken_in_a_load_and_ends_with_it() {
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let a = ModId::new("a/x");
        let json = format!(
            "{{\"id\":\"{a}\",\"name\":\"X\",\"version\":\"1.0.0\",\"permissions\":[\"state.write\"],\"multiplayer\":\"all\"}}"
        );
        let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
        s.mod_starting(&main, &a, &m, &Grants::from_names(["state.write"]), true);
        let mut h = Host(Arc::default());
        let take = |s: &Services, h: &mut Host| {
            let cx = CallCx::on_main(&main, &a, h);
            s.map_hold_take(&cx).map(|x| (x, ()))
        };
        let e = take(&s, &mut h).expect_err("no load");
        assert_eq!(e.class, ErrorClass::Context);
        assert!(!s.map_hold_open());
        s.map_hold_event(false);
        assert!(s.map_hold_open(), "a load is open: the watch stays on with no listener left");
        let (first, _) = take(&s, &mut h).expect("in a load");
        s.map_hold_event(true);
        assert_eq!(s.map_holds.borrow().holds.iter().count(), 1);
        // (no game here: the flag cannot be set, so the screen goes at once and the load's holds end)
        s.map_hold_step(&main);
        assert_eq!(s.map_holds.borrow().holds.iter().count(), 0);
        assert!(!s.map_hold_open(), "over: the watch may go off");
        assert_eq!(take(&s, &mut h).expect_err("the screen went").class, ErrorClass::Context);
        // (a release after the end does nothing)
        let mut cx = CallCx::on_main(&main, &a, &mut h);
        MapHoldApi::release(&s, &mut cx, first).unwrap();
        // (the next load ends any hold left of the last)
        s.map_hold_event(false);
        take(&s, &mut h).expect("in the next load");
        s.map_hold_event(false);
        assert_eq!(s.map_holds.borrow().holds.iter().count(), 0);
        // (a load that ends with no map, back to the title: its holds end, none is taken there)
        take(&s, &mut h).expect("in the load");
        s.map_hold_no_map();
        assert_eq!(s.map_holds.borrow().holds.iter().count(), 0);
        assert!(!s.map_hold_open());
        assert_eq!(take(&s, &mut h).expect_err("on the title").class, ErrorClass::Context);
        // (a load under way when the watch began, told only at its end: held at its mapLoaded)
        s.map_hold_event(true);
        take(&s, &mut h).expect("at its mapLoaded");
        s.map_hold_no_map();
        assert_eq!(s.map_holds.borrow().holds.iter().count(), 1, "a loaded map's hold stays");
        // (a stopped mod's hold ends)
        s.map_hold_event(false);
        take(&s, &mut h).expect("again");
        s.mod_stopped(&main, &a);
        assert_eq!(s.map_holds.borrow().holds.iter().count(), 0);
    }

    /// The flag cannot be cleared when the hold ends (here: the game's flags are out of reach): it is cleared at the
    /// first frame it can be, out of a load and in the next one, so the screen goes.
    #[test]
    fn a_flag_that_could_not_be_cleared_is_cleared_later() {
        use game_core::flags::{GameData, fake_bools};
        const FLAGS: u64 = 0x8fc0_0000;
        host_sys::fake::reset();
        let flag = crate::services::game::flag_hash(content::ainb::hold::FLAG);
        fake_bools(FLAGS, &[(flag, false)]);
        // (the flags' manager, taken away and given back)
        let reach = |on: bool| {
            host_sys::fake::write_u64(FLAGS + 0x10, if on { FLAGS + 0x100 } else { 0 });
            assert_eq!(GameData::current().is_some(), on);
        };
        let up = || GameData::current().and_then(|m| m.bool(flag));
        let said = || {
            let lines = host_sys::fake::log_lines();
            lines.iter().filter(|(_, l)| l.contains("could not be cleared")).count()
        };
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let a = ModId::new("a/x");
        let json = format!(
            "{{\"id\":\"{a}\",\"name\":\"X\",\"version\":\"1.0.0\",\"permissions\":[\"state.write\"],\"multiplayer\":\"all\"}}"
        );
        let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
        s.mod_starting(&main, &a, &m, &Grants::from_names(["state.write"]), true);
        let mut h = Host(Arc::default());
        for (n, in_next_load) in [false, true].into_iter().enumerate() {
            s.map_hold_event(true);
            let hold = s.map_hold_take(&CallCx::on_main(&main, &a, &mut h)).unwrap();
            s.map_hold_step(&main);
            assert_eq!(up(), Some(true), "held");
            MapHoldApi::release(&s, &mut CallCx::on_main(&main, &a, &mut h), hold).unwrap();
            reach(false);
            s.map_hold_step(&main);
            assert!(!s.map_hold_open(), "the hold is over");
            if in_next_load {
                s.map_hold_event(false);
            }
            s.map_hold_step(&main);
            reach(true);
            assert_eq!(up(), Some(true), "left true in the game");
            s.map_hold_step(&main);
            assert_eq!(up(), Some(false), "cleared: the screen goes");
            assert_eq!(said(), n + 1, "said once a time");
        }
        // (nothing is left to clear: the flag is not touched again)
        GameData::current().unwrap().set_bool(flag, true).unwrap();
        s.map_hold_step(&main);
        assert_eq!(up(), Some(true));
    }

    /// One load held by two mods: each lets go of its own, the one whose permission the player takes back is dropped,
    /// and a mod that takes too many is refused without a cost to the other's.
    #[test]
    fn two_mods_hold_one_load_each_its_own() {
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let (a, b) = (ModId::new("a/x"), ModId::new("b/y"));
        for id in [&a, &b] {
            let json = format!(
                "{{\"id\":\"{id}\",\"name\":\"X\",\"version\":\"1.0.0\",\"permissions\":[\"state.write\"],\"multiplayer\":\"all\"}}"
            );
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            s.perms.get_mut().listed(id.as_str(), Some(r#"["state.write"]"#), false);
            s.mod_starting(&main, id, &m, &Grants::from_names(["state.write"]), false);
        }
        let mut h = Host(Arc::default());
        let held =
            |s: &Services| s.map_holds.borrow().holds.iter().map(|(_, id, _)| id.to_string()).collect::<Vec<_>>();
        for (first, second) in [(&a, &b), (&b, &a)] {
            s.map_hold_event(false);
            let one = s.map_hold_take(&CallCx::on_main(&main, first, &mut h)).unwrap();
            let two = s.map_hold_take(&CallCx::on_main(&main, second, &mut h)).unwrap();
            MapHoldApi::release(&s, &mut CallCx::on_main(&main, first, &mut h), one).unwrap();
            assert_eq!(held(&s), [second.to_string()], "the other's stays");
            // (another mod's handle lets nothing go)
            MapHoldApi::release(&s, &mut CallCx::on_main(&main, first, &mut h), two).unwrap();
            assert_eq!(held(&s), [second.to_string()]);
        }
        s.map_hold_event(false);
        s.map_hold_take(&CallCx::on_main(&main, &a, &mut h)).unwrap();
        for _ in 1..HOLDS_MAX {
            s.map_hold_take(&CallCx::on_main(&main, &b, &mut h)).unwrap();
        }
        let e = s.map_hold_take(&CallCx::on_main(&main, &b, &mut h)).expect_err("too many");
        assert_eq!(e.class, ErrorClass::Limit);
        assert_eq!(held(&s).len(), HOLDS_MAX);
        // (taken back while the map loads: dropped at the next frame, the other's kept)
        assert!(s.perms.get_mut().switch("b/y", "state.write", false, false).is_some());
        s.perms.get_mut().frame(&main);
        s.map_hold_step(&main);
        assert_eq!(held(&s), ["a/x"]);
    }
}
