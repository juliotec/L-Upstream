//! The game's in-game music, stopped and let play again as its flows' `EventTriggerStopInGameBgm` /
//! `…StartInGameBgm` steps do (the behaviour-tree nodes `OneShotSoundStopInGameBgm` 0x8296dd20 and
//! `OneShotSoundStartInGameBgm` 0x8296d4e0; build e0f3ccfa).
//!
//! The sound manager (`[music.manager]`) keeps the music suspended while either of two counts is above 0
//! ([`layout::COUNT_MODS`], [`layout::COUNT_EVENTS`]: what `QuerySoundIsInGameBgmSuspend` reads). Its stop
//! (`music.stop(manager, 2, 0, which, 0)`, build e0f3ccfa's `f_83375fa0`) adds 1 to one of them (`which` 1: the events',
//! 0: the mods') and suspends the music at the first; its start (`music.start(manager, 2, 0, which)`, `f_80468fd0`)
//! takes 1 away (never below 0) and lets the music play at the last. The
//! flows' steps use +0x4c2, and start more often than they stop (48 starts that a stop need not precede), so a mod's
//! stop counts on +0x4c0, which no event step takes down. s0 is the fade, out for the stop and in for the start
//! (measured from the game's audio, 2026-12-07: s0 2.0 fades over about 2 s, and the start then picks the music up
//! partway in; with s0 0 and s1 2.0, what the nodes' FadeType 1 passes in s1, the music cut at once and restarted from
//! its opening). s1 is left 0.

use game_api::MusicGame;
use game_sites::MainThread;
use guest::CallOpts;

use super::{Caller, GameCallError, OwnThread};
use crate::layout::music as layout;
use crate::locations::Location;
use crate::mem;

/// The longest fade, in seconds (the flows use 2).
pub use game_api::music::FADE_MAX;

fn manager() -> Option<u64> {
    mem::read_ptr(Location::music_manager.addr(), 0)
}

/// The game's sound manager now (a stop or start can be made), `None` before the game's sound is up: a stop made on one
/// manager is taken back on the same one only.
#[must_use]
pub fn manager_now() -> Option<u64> {
    #[cfg(feature = "fake")]
    if FAKE.get().is_some() {
        return Some(1);
    }
    manager()
}

/// Whether this build has the music's stop and start (the fake game has its own).
#[must_use]
pub fn available() -> bool {
    #[cfg(feature = "fake")]
    if FAKE.get().is_some() {
        return true;
    }
    Location::music_manager.addr() != 0
        && Location::music_stop.func().is_some()
        && Location::music_start.func().is_some()
}

#[cfg(feature = "fake")]
thread_local! {
    /// The fake game's two counts, `None` until the fake game makes the sound manager ([`fake_manager`]).
    static FAKE: std::cell::Cell<Option<(i16, i16)>> = const { std::cell::Cell::new(None) };
}

/// The fake game has a sound manager (its music playing) or none.
#[cfg(feature = "fake")]
pub fn fake_manager(present: bool) {
    FAKE.set(present.then_some((0, 0)));
}

/// The fake game's events stop the music once more (`events` 1) or once fewer (-1), as a flow's step would.
#[cfg(feature = "fake")]
pub fn fake_event_stop(events: i16) {
    FAKE.set(FAKE.get().map(|(m, e)| (m, (e + events).max(0))));
}

/// Whether the game's music is suspended now (by a mod, an event, or both), as `QuerySoundIsInGameBgmSuspend` reads
/// it; `None` with no sound manager.
#[must_use]
pub fn suspended() -> Option<bool> {
    #[cfg(feature = "fake")]
    if let Some((m, e)) = FAKE.get() {
        return Some(i32::from(m) + i32::from(e) > 0);
    }
    let m = manager()?;
    let (mods, events) = (layout::COUNT_MODS.read(m)?, layout::COUNT_EVENTS.read(m)?);
    Some(i32::from(mods) + i32::from(events) > 0)
}

/// The count of the mods' stops on the sound manager now ([`layout::COUNT_MODS`]), `None` with no sound manager.
#[must_use]
pub fn mods_count() -> Option<i16> {
    #[cfg(feature = "fake")]
    if let Some((m, _)) = FAKE.get() {
        return Some(m);
    }
    layout::COUNT_MODS.read(manager()?)
}

/// One more stop of the music on `manager` (a [`manager_now`]), faded out over `fade` seconds (0: at once). `false`,
/// no call, when the slot no longer holds that manager.
pub fn stop(caller: &mut impl Caller, manager: u64, fade: f32) -> Result<bool, GameCallError> {
    call(caller, Location::music_stop, manager, true, fade)
}

/// One stop fewer on `manager` (the one the stop was made on), the music faded back in over `fade` seconds once no
/// stop is left. `false`, no call, when the slot no longer holds that manager.
pub fn start(caller: &mut impl Caller, manager: u64, fade: f32) -> Result<bool, GameCallError> {
    call(caller, Location::music_start, manager, false, fade)
}

/// The call on the manager the caller checked, the slot read once more just before it, on the main thread after the
/// frame's listeners. The game owns the slot and its manager: no instruction stores to the slot by its address (build
/// e0f3ccfa's four that address it, at 0x82707860, 0x8296d50c in `OneShotSoundStartInGameBgm`, 0x82b08754 in
/// `QuerySoundIsInGameBgmSuspend` and 0x832125c0, all read it and use the manager they read, without a lock of the
/// manager's), as this does.
fn call(caller: &mut impl Caller, at: Location, mgr: u64, stop: bool, fade: f32) -> Result<bool, GameCallError> {
    let fade = fade.clamp(0.0, FADE_MAX);
    #[cfg(feature = "fake")]
    if let Some((m, e)) = FAKE.get() {
        FAKE.set(Some((if stop { m + 1 } else { (m - 1).max(0) }, e)));
        let _ = (caller, at, fade, mgr);
        return Ok(true);
    }
    let f = super::func(at)?;
    if manager() != Some(mgr) {
        return Ok(false);
    }
    let opts = CallOpts { floats: Some([fade, 0.0, 0.0, 0.0]), ..CallOpts::default() };
    // (the stop takes a fifth argument, 0 as the flows' commonest; the start reads four)
    let args: &[u64] = if stop { &[mgr, 2, 0, layout::WHICH_MODS, 0] } else { &[mgr, 2, 0, layout::WHICH_MODS] };
    caller.call_with(f, opts, args)?;
    Ok(true)
}

impl MusicGame for crate::parts::Game {
    fn player(&self) -> Option<u64> {
        manager_now()
    }

    fn stopped(&self) -> Option<bool> {
        suspended()
    }

    fn forgot(&self) -> bool {
        mods_count() == Some(0)
    }

    fn stop(&self, _main: &MainThread, player: u64, fade: f32) -> Result<bool, String> {
        stop(&mut OwnThread, player, fade).map_err(|e| e.to_string())
    }

    fn start(&self, _main: &MainThread, player: u64, fade: f32) -> Result<bool, String> {
        start(&mut OwnThread, player, fade).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::call::CallResult;
    use host_sys::fake;

    const MGR: u64 = 0x9000_0000;
    /// The slot `music.manager` names, and the stop and start (fake addresses).
    const SLOT: u64 = 0x9100_0000;
    const STOP: u64 = 0x9100_0100;
    const START: u64 = 0x9100_0200;

    fn manager_up() {
        fake::reset();
        crate::locations::fake::reset();
        crate::locations::fake::set(Location::music_manager, SLOT);
        crate::locations::fake::set(Location::music_stop, STOP);
        crate::locations::fake::set(Location::music_start, START);
        fake::map(SLOT, 0x1000);
        fake::map(MGR, 0x1000);
        fake::write_u64(SLOT, MGR);
        fake::add_function(STOP, |_| CallResult::default());
        fake::add_function(START, |_| CallResult::default());
    }

    fn manager_up_now() -> bool {
        manager_now().is_some()
    }

    #[test]
    fn a_stop_and_a_start_count_on_the_mods_half_with_their_fade() {
        manager_up();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        for (f, name) in [(STOP, "stop"), (START, "start")] {
            let s2 = seen.clone();
            fake::add_function(f, move |a| {
                s2.borrow_mut().push((name, a.to_vec(), fake::last_floats()));
                CallResult::default()
            });
        }
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        assert_eq!(stop(&mut g, MGR, 2.0), Ok(true));
        assert_eq!(start(&mut g, MGR, 50.0), Ok(true));
        // (a manager the slot no longer holds: no call)
        assert_eq!(start(&mut g, MGR + 0x1000, 0.0), Ok(false));
        let seen = seen.borrow();
        assert_eq!(seen[0], ("stop", vec![MGR, 2, 0, 0, 0], vec![2.0, 0.0, 0.0, 0.0]));
        // (the fade held to FADE_MAX)
        assert_eq!(seen[1], ("start", vec![MGR, 2, 0, 0], vec![FADE_MAX, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn suspended_is_either_count_above_0_and_no_manager_is_none() {
        manager_up();
        assert_eq!(suspended(), Some(false));
        fake::write(MGR + layout::COUNT_EVENTS.offset(), &1i16.to_le_bytes());
        assert_eq!(suspended(), Some(true));
        fake::write(MGR + layout::COUNT_EVENTS.offset(), &0i16.to_le_bytes());
        fake::write(MGR + layout::COUNT_MODS.offset(), &2i16.to_le_bytes());
        assert_eq!(suspended(), Some(true));
        assert_eq!(mods_count(), Some(2));
        fake::write_u64(SLOT, 0);
        assert_eq!(suspended(), None);
        assert_eq!(mods_count(), None);
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        assert_eq!(stop(&mut g, MGR, 0.0), Ok(false), "no manager: no call");
        // (a build that names no music locations: not available, and a stop is no call)
        manager_up();
        assert!(available() && manager_up_now());
        crate::locations::fake::set(Location::music_start, 0);
        assert!(!available());
        crate::locations::fake::set(Location::music_manager, 0);
        assert!(!manager_up_now());
    }
}
