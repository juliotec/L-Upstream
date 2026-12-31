//! The game's message box: closed as its flows' `EventCloseMessageDialog` step closes it.
//!
//! The box is a layout object of the UI manager (`[[saves.screenMgrRef]]`), found as the step finds it: the manager's
//! table ([`layout::MANAGER_TABLE`]) gives the box hash's index, the manager's array the object (an index out of range
//! is 0), and the object's cast to the box's type (`[message.boxType]`, once its one-time static init has run:
//! `[[message.boxTypeGuard]]`) the box. The step's enter tail-calls `message.close([[message.system]], instant)`, which
//! finds it so, closes it (played, or at once), asks the box's second layout to close too when it is up, and marks the
//! message system's own request bytes; the step's wait then reads the box's state and request bytes, as [`shown`] does
//! (build e0f3ccfa: `f_80463610`, its wait `f_826859d0`). (A lookup through `f_826caf30(manager, hash)` found no box
//! in a conversation: playtest, 2026-12-07.)

use game_api::MessageGame;
use game_sites::MainThread;
use guest::GameFn;

use super::{Caller, GameCallError, OwnThread, fixed};
use crate::layout::message as layout;
use crate::locations::Location;
use crate::{mem, menus, pause};

/// A pointer at `base + off`, copied without faulting (`mem::copy`): `None` when it may not be read or is 0. The UI's
/// objects followed here come and go with its screens, and nothing holds them while they are read, so a pointer read
/// through one torn down answers `None` rather than faulting (as the pickup window's reads of the same manager).
fn ptr(base: u64, off: u64) -> Option<u64> {
    mem::copy::<u64>(base, off).filter(|&p| p != 0)
}

/// The message box layout, `None` when the UI has none now (or this build names no message locations).
fn find(caller: &mut impl Caller) -> Result<Option<u64>, GameCallError> {
    let Some(mgr) = ptr(Location::saves_screenMgrRef.addr(), 0).and_then(|h| ptr(h, 0)) else {
        return Ok(None);
    };
    // (the type's static init has not run: the game has made no box yet)
    let ready =
        ptr(Location::message_boxTypeGuard.addr(), 0).and_then(|g| mem::copy::<u8>(g, 0)).is_some_and(|b| b & 1 != 0);
    let Some(ty) = ptr(Location::message_boxType.addr(), 0).filter(|_| ready) else { return Ok(None) };
    let Some(table) = ptr(mgr, layout::MANAGER_TABLE.offset()) else { return Ok(None) };
    let Some(index_of) = ptr(table, 0).and_then(|vt| ptr(vt, layout::INDEX_OF_SLOT)) else {
        return Ok(None);
    };
    let index_of = fixed(GameFn(index_of), "the UI manager's index by hash")?;
    let index = caller.call(index_of, &[table, layout::BOX_HASH])? as u32;
    let count = layout::MANAGER_COUNT.copy(mgr).unwrap_or(0);
    let index = if index < count { u64::from(index) } else { 0 };
    let Some(object) = ptr(mgr, layout::MANAGER_ARRAY.offset()).and_then(|a| ptr(a, index * 8)) else {
        return Ok(None);
    };
    let Some(cast) = ptr(object, 0).and_then(|vt| ptr(vt, layout::CAST_SLOT)) else {
        return Ok(None);
    };
    let cast = fixed(GameFn(cast), "a layout's cast")?;
    let o = caller.call(cast, &[object, ty])?;
    Ok((o != 0).then_some(o))
}

/// Whether the layout's bytes say a box is up ([`up_of`]): false when either may not be read.
fn up(layout: u64) -> bool {
    up_of(layout::STATE.copy(layout), layout::REQUEST.copy(layout))
}

/// Whether a box's state and request bytes say it is up: opening or shown with no close asked for, or an open asked
/// for and not yet taken. Both must have been read: a byte not read is no box up (a default for it could pass either
/// way, e.g. a shown state with an unread request read as no close asked for).
fn up_of(state: Option<u8>, request: Option<i8>) -> bool {
    let (Some(state), Some(request)) = (state, request) else { return false };
    (matches!(state, 1 | 2) && request >= 0) || (state == 0 && request > 0)
}

/// Whether this build names what [`shown`] reads: the UI manager and the box's type.
fn names_the_box() -> bool {
    [Location::saves_screenMgrRef, Location::message_boxType, Location::message_boxTypeGuard]
        .iter()
        .all(|l| l.addr() != 0)
}

/// Whether this build has what [`shown`] needs (the fake game has its own box).
#[must_use]
pub fn shown_available() -> bool {
    #[cfg(feature = "fake")]
    if FAKE_BOX.get().is_some() {
        return true;
    }
    names_the_box()
}

/// Whether this build has what [`close`] needs: [`shown_available`]'s and the close with its message system.
#[must_use]
pub fn available() -> bool {
    #[cfg(feature = "fake")]
    if FAKE_BOX.get().is_some() {
        return true;
    }
    names_the_box() && Location::message_system.addr() != 0 && Location::message_close.func().is_some()
}

#[cfg(feature = "fake")]
thread_local! {
    /// The fake game's box: whether it is up, `None` until the fake game makes one ([`fake_box`]).
    static FAKE_BOX: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// How many times the fake game's box was looked up ([`shown`], [`close`]): the game's own look-up is a guest call.
    static FAKE_LOOKUPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The closes made of the fake game's box since it was last reset ([`fake_reset`]): each one's `instant`.
    static FAKE_CLOSES: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// How many times the fake game's box has been looked up on this thread, ever (a test compares two counts).
#[cfg(feature = "fake")]
#[must_use]
pub fn fake_lookups() -> u64 {
    FAKE_LOOKUPS.get()
}

/// The fake game has a message box (`Some(up)`) or no box layout at all (`None`).
#[cfg(feature = "fake")]
pub fn fake_box(up: Option<bool>) {
    FAKE_BOX.set(up);
}

/// The fake game's box as a new world has it: a box layout with none up, and no close made yet.
#[cfg(feature = "fake")]
pub fn fake_reset() {
    fake_box(Some(false));
    FAKE_CLOSES.with_borrow_mut(Vec::clear);
}

/// Each close made of the fake game's box since [`fake_reset`]: whether it was asked at once.
#[cfg(feature = "fake")]
#[must_use]
pub fn fake_closes() -> Vec<bool> {
    FAKE_CLOSES.with_borrow(Clone::clone)
}

/// Whether a message box is up now: false when the UI has no box layout.
pub fn shown(caller: &mut impl Caller) -> Result<bool, GameCallError> {
    #[cfg(feature = "fake")]
    if let Some(up) = FAKE_BOX.get() {
        FAKE_LOOKUPS.set(FAKE_LOOKUPS.get() + 1);
        return Ok(up);
    }
    Ok(find(caller)?.is_some_and(up))
}

/// Closes the message box as the flows' close step does, played or at once: false when no box is up (no close is
/// called then).
pub fn close(caller: &mut impl Caller, instant: bool) -> Result<bool, GameCallError> {
    #[cfg(feature = "fake")]
    if let Some(up) = FAKE_BOX.get() {
        FAKE_LOOKUPS.set(FAKE_LOOKUPS.get() + 1);
        FAKE_BOX.set(Some(false));
        if up {
            FAKE_CLOSES.with_borrow_mut(|c| c.push(instant));
        }
        return Ok(up);
    }
    let f = super::func(Location::message_close)?;
    if !find(caller)?.is_some_and(up) {
        return Ok(false);
    }
    let Some(messages) = ptr(Location::message_system.addr(), 0).and_then(|h| ptr(h, 0)) else {
        return Ok(false);
    };
    caller.call(f, &[messages, u64::from(instant)])?;
    Ok(true)
}

/// Whether the box may be looked for now: only when the game's pauses are read and none is the pause menu's, no menu
/// screen updated within the last few frames (the pause screen is torn down after its pause ends, [`menus::up_now`])
/// and the title's screen is not up (the mode reads an event for a while after the player leaves for the title,
/// [`menus::title_up`]). The look-up calls the UI's own code on the UI manager's table and the box's layout, from the
/// acquire phase on the game's main thread, between two of its frames. Where those do not hold, the UI's screens may be
/// being made or torn down (the pause menu's screen is made with the menu and destroyed after it, on a thread the site
/// table does not promise is the main one: the `pauseButtons` sites are workers'), so the look-up is made only where
/// the box's screen stands.
fn reachable() -> bool {
    pause::types().is_some_and(|held| held & pause::MENU_TYPES == 0) && !menus::up_now() && !menus::title_up()
}

impl MessageGame for crate::Game {
    /// A look-up that fails (a function not found, a guest call's fault) reads as no box, said once in the log.
    fn shown(&self, _main: &MainThread) -> bool {
        if !reachable() {
            return false;
        }
        shown(&mut OwnThread).unwrap_or_else(|e| {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                host_sys::log::warn(&format!("mod runtime: the message box's look-up failed (said once): {e}"));
            }
            false
        })
    }

    fn close(&self, _main: &MainThread, instant: bool) -> Result<(), String> {
        if reachable() {
            close(&mut OwnThread, instant).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::call::CallResult;
    use host_sys::fake;

    const LAYOUT: u64 = 0x9000_0000;
    const SYSTEM: u64 = LAYOUT + 0xb00;
    /// The UI manager's index by hash, a layout's cast, and the type's guard byte and type (fake addresses).
    const INDEX_OF: u64 = 0x9100_0000;
    const CAST: u64 = 0x9100_0100;
    const TYPE: u64 = 0x9100_0200;
    const GUARD: u64 = 0x9100_0300;

    /// The slots the named locations give (fake addresses, one page) and the close.
    const SLOTS: u64 = 0x9200_0000;
    const UI_SLOT: u64 = SLOTS;
    const TYPE_SLOT: u64 = SLOTS + 8;
    const GUARD_SLOT: u64 = SLOTS + 16;
    const SYSTEM_SLOT: u64 = SLOTS + 24;
    const CLOSE: u64 = 0x9100_0400;

    /// A UI manager holding a message box layout at index 2 of 3, its type's init done, and the message system.
    fn ui(state: u8, request: i8) {
        fake::reset();
        crate::locations::fake::reset();
        for (l, a) in [
            (Location::saves_screenMgrRef, UI_SLOT),
            (Location::message_boxType, TYPE_SLOT),
            (Location::message_boxTypeGuard, GUARD_SLOT),
            (Location::message_system, SYSTEM_SLOT),
            (Location::message_close, CLOSE),
        ] {
            crate::locations::fake::set(l, a);
        }
        fake::map(SLOTS, 0x1000);
        fake::map(LAYOUT, 0x1000);
        fake::map(INDEX_OF, 0x1000);
        let (holder, mgr, sys_holder) = (LAYOUT + 0x800, LAYOUT + 0x900, LAYOUT + 0xa00);
        let (table, table_vt, array, layout_vt) = (LAYOUT + 0xc00, LAYOUT + 0xc80, LAYOUT + 0xd00, LAYOUT + 0xe00);
        fake::write_u64(UI_SLOT, holder);
        fake::write_u64(holder, mgr);
        fake::write_u64(mgr + layout::MANAGER_TABLE.offset(), table);
        fake::write_u64(table, table_vt);
        fake::write_u64(table_vt + layout::INDEX_OF_SLOT, INDEX_OF);
        fake::write(mgr + layout::MANAGER_COUNT.offset(), &3u32.to_le_bytes());
        fake::write_u64(mgr + layout::MANAGER_ARRAY.offset(), array);
        fake::write_u64(array + 2 * 8, LAYOUT);
        fake::write_u64(LAYOUT, layout_vt);
        fake::write_u64(layout_vt + layout::CAST_SLOT, CAST);
        fake::write_u64(TYPE_SLOT, TYPE);
        fake::write_u64(GUARD_SLOT, GUARD);
        fake::write(GUARD, &[1]);
        fake::write_u64(SYSTEM_SLOT, sys_holder);
        fake::write_u64(sys_holder, SYSTEM);
        fake::write(LAYOUT + layout::STATE.offset(), &[state]);
        fake::write(LAYOUT + layout::REQUEST.offset(), &[request as u8]);
        fake::add_function(INDEX_OF, move |a| {
            assert_eq!(a[..2], [table, layout::BOX_HASH]);
            CallResult { x0: 2, ..CallResult::default() }
        });
        fake::add_function(CAST, |a| {
            assert_eq!(a[..2], [LAYOUT, TYPE]);
            CallResult { x0: LAYOUT, ..CallResult::default() }
        });
        fake::add_function(CLOSE, |_| CallResult::default());
    }

    #[test]
    fn a_box_up_is_closed_through_the_steps_close() {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        // (shown, opening, and an open asked for: each is up)
        for (state, request, instant) in [(2, 0, false), (1, 0, true), (0, 1, false)] {
            ui(state, request);
            let a = asked.clone();
            fake::add_function(CLOSE, move |x| {
                a.borrow_mut().push(x[..2].to_vec());
                CallResult::default()
            });
            assert_eq!(shown(&mut g), Ok(true));
            assert_eq!(close(&mut g, instant), Ok(true));
        }
        assert_eq!(*asked.borrow(), [vec![SYSTEM, 0], vec![SYSTEM, 1], vec![SYSTEM, 0]]);
    }

    #[test]
    fn a_box_with_a_byte_not_read_is_not_up() {
        // (each up pair, read whole, is up; with either byte unread it is not)
        for (state, request) in [(2, 0), (1, 0), (0, 1)] {
            assert!(up_of(Some(state), Some(request)));
            assert!(!up_of(Some(state), None), "state {state}, request unread");
            assert!(!up_of(None, Some(request)), "request {request}, state unread");
        }
        assert!(!up_of(None, None));
    }

    #[test]
    fn no_box_up_is_nothing_to_close() {
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        // (not shown, closing, a close asked for and not yet taken)
        for (state, request) in [(0, 0), (3, 0), (0, -1), (2, -1)] {
            ui(state, request);
            fake::add_function(CLOSE, |_| panic!("no close without a box up"));
            assert_eq!(shown(&mut g), Ok(false));
            assert_eq!(close(&mut g, false), Ok(false));
        }
        // (the layout is not a box: its cast answers 0)
        ui(2, 0);
        fake::add_function(CAST, |_| CallResult::default());
        fake::add_function(CLOSE, |_| panic!("no close without a layout"));
        assert_eq!(close(&mut g, false), Ok(false));
        // (the box type's init has not run: no box made yet, nothing called)
        ui(2, 0);
        fake::write(GUARD, &[0]);
        fake::add_function(INDEX_OF, |_| panic!("no lookup before the type's init"));
        assert_eq!(shown(&mut g), Ok(false));
        // (a build that names no message locations: neither call, even with a function where this build's close is)
        ui(2, 0);
        assert!(shown_available() && available());
        crate::locations::fake::set(Location::message_close, 0);
        assert!(shown_available() && !available(), "no close named: closeMessage off, messageShown on");
        crate::locations::fake::set(Location::message_boxType, 0);
        assert!(!shown_available());
        assert_eq!(shown(&mut g), Ok(false));
    }
}
