//! The mods' two camera switches: `camera.setAutoTurn` and `camera.setLockOnMode`. A mod's ask is one live effect a switch;
//! the asks stand together, and the frame's step hands the game side whether any does (`game_core::camera::turn`).

use game_sites::MainThread;

use crate::bindings::Permission;
use crate::call::{CallCx, ModId};
use crate::error::ApiResult;
use crate::journal::LiveKey;

use super::Services;

/// One of the switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch {
    /// `setAutoTurn(false)`: the camera does not turn by itself.
    Still,
    /// `setLockOnMode("free")`: the follow camera stays in a lock-on.
    Free,
}

impl Switch {
    /// The live effect's words, for the mod's list of them.
    const fn effect(self) -> &'static str {
        match self {
            Self::Still => "the camera kept from turning by itself (camera.setAutoTurn)",
            Self::Free => "the free camera in a lock-on (camera.setLockOnMode)",
        }
    }

    /// The log's words for an ask and its end.
    const fn said(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Still, true) => "keeps the camera from turning by itself",
            (Self::Still, false) => "lets the camera turn by itself",
            (Self::Free, true) => "keeps the camera free in a lock-on",
            (Self::Free, false) => "gives the lock-on's camera back",
        }
    }
}

/// The mods' asks, one a mod and switch.
#[derive(Default)]
pub(crate) struct CameraTurn {
    asks: Vec<(ModId, Switch, LiveKey)>,
}

impl Services {
    /// This mod's ask for `which` made (`on`) or taken away; a second one of the same changes nothing.
    pub(super) fn camera_switch(&self, cx: &CallCx<'_>, which: Switch, on: bool) -> ApiResult<()> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        if !on {
            if let Some(key) = self.camera_switch_drop(&id, which) {
                self.live_end(key);
            }
            return Ok(());
        }
        if self.camera.borrow().turn.asks.iter().any(|(m, w, _)| *m == id && *w == which) {
            return Ok(());
        }
        let owner = id.clone();
        let key = self.live_add(main, &id, which.effect().into(), move |s, _| {
            s.camera_switch_drop(&owner, which);
        });
        host_sys::log::info(&format!("mods: {id}: {}", which.said(true)));
        self.camera.borrow_mut().turn.asks.push((id, which, key));
        self.camera_turns.set(true);
        Ok(())
    }

    /// The mod's ask for `which` taken out: its live effect's key, if it had one.
    fn camera_switch_drop(&self, id: &ModId, which: Switch) -> Option<LiveKey> {
        let mut c = self.camera.borrow_mut();
        let at = c.turn.asks.iter().position(|(m, w, _)| m == id && *w == which)?;
        let (_, _, key) = c.turn.asks.remove(at);
        host_sys::log::info(&format!("mods: {id}: {}", which.said(false)));
        Some(key)
    }

    /// Whether an ask for `which` counts now: one that holds `camera.write`, of a running mod or of its tests.
    fn camera_switched(&self, which: Switch) -> bool {
        self.camera.borrow().turn.asks.iter().any(|(owner, w, _)| {
            *w == which
                && self.runs_id(owner.as_str().strip_prefix("tests:").unwrap_or(owner.as_str()))
                && self.holds_p(owner, Permission::CameraWrite)
        })
    }

    /// The frame's step, after every update listener and the journal's undos: what the mods ask, for the camera's next
    /// update. One flag's check until a mod asks, and again once every ask is gone and the camera given back.
    pub(crate) fn camera_turn_step(&self, main: &MainThread) {
        if !self.camera_turns.get() {
            return;
        }
        let (still, free) = (self.camera_switched(Switch::Still), self.camera_switched(Switch::Free));
        // (an ask whose permission is taken back may count again at any frame)
        if !game_core::camera::turn::publish(main, still, free) && self.camera.borrow().turn.asks.is_empty() {
            self.camera_turns.set(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::bindings::{CameraApi, LockOnCamera};
    use crate::call::TestHost;
    use crate::disk::MemDisk;
    use crate::manifest::{Reader, parse};
    use crate::perms::Grants;
    use game_core::camera::turn;

    fn start(s: &mut Services, main: &MainThread, id: &ModId) {
        let json = format!(r#"{{"id":"{id}","name":"X","version":"1.0.0","permissions":["camera.write"]}}"#);
        let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
        s.mod_starting(main, id, &m, &Grants::from_names(["camera.write"]), true);
    }

    fn auto(s: &Services, main: &MainThread, id: &ModId, on: bool) -> bool {
        let mut h = TestHost::default();
        CameraApi::set_auto_turn(s, &mut CallCx::on_main(main, id, &mut h), on).unwrap();
        s.camera_turn_step(main);
        turn::still()
    }

    fn lock_on(s: &Services, main: &MainThread, id: &ModId, mode: LockOnCamera) -> bool {
        let mut h = TestHost::default();
        CameraApi::set_lock_on_mode(s, &mut CallCx::on_main(main, id, &mut h), mode).unwrap();
        s.camera_turn_step(main);
        turn::free()
    }

    /// (one test: what the game side is told is the process's)
    #[test]
    fn a_switch_stands_while_a_running_mod_that_may_asks() {
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let (a, b) = (ModId::new("a/x"), ModId::new("b/y"));
        for id in [&a, &b] {
            start(&mut s, &main, id);
        }
        assert!(!auto(&s, &main, &a, true), "true alone asks nothing");
        assert!(auto(&s, &main, &a, false));
        assert!(auto(&s, &main, &a, false), "asked twice: one ask");
        assert!(auto(&s, &main, &b, false));
        assert!(auto(&s, &main, &a, true), "the other mod's stands");
        assert!(auto(&s, &main, &a, true), "true again does not undo it");
        assert!(!turn::free(), "the other switch is its own");
        s.mod_stopped(&main, &b);
        s.camera_turn_step(&main);
        assert!(!turn::still(), "the last mod stopped");

        assert!(lock_on(&s, &main, &a, LockOnCamera::Free));
        assert!(!lock_on(&s, &main, &a, LockOnCamera::Game));
        assert!(s.camera.borrow().turn.asks.is_empty());

        assert!(auto(&s, &main, &a, false));
        s.perms.borrow_mut().started("a/x", Grants::default());
        s.camera_turn_step(&main);
        assert!(!turn::still(), "the permission taken back while the mod runs");
        for _ in 0..3 {
            s.camera_turn_step(&main);
        }
        s.perms.borrow_mut().started("a/x", Grants::from_names(["camera.write"]));
        s.camera_turn_step(&main);
        assert!(turn::still(), "given again: the ask still stands");
        let run = s.running.borrow_mut().remove("a/x").unwrap();
        s.camera_turn_step(&main);
        assert!(!turn::still(), "no ask counts of a mod that does not run");
        s.running.borrow_mut().insert(a.clone(), run);
        s.camera_turn_step(&main);
        assert!(turn::still());
        s.mod_stopped(&main, &a);
        s.camera_turn_step(&main);
        assert!(!turn::still());
        for _ in 0..2 {
            s.camera_turn_step(&main);
        }
        assert!(!s.camera_turns.get(), "every ask gone: the step rests");
        start(&mut s, &main, &a);
        assert!(auto(&s, &main, &a, false), "and wakes at the next");
    }
}
