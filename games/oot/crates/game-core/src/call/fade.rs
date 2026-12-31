//! The game's screen fade: the UI layout its flows' `EventEventFadeOut` / `EventEventFadeIn` steps play.
//!
//! The fade is a layout object in the UI manager (the location `fade.uiManager`), looked up by its hash
//! (`fade.uiLookup`). A fade sets its colour and speed (`fade.set`: the layout's "Color" animation frame and a speed
//! preset), then opens the layout (the screen goes to the colour) or closes it (the screen comes back), as the flows'
//! nodes do; the hash, the vtable's slots and the state byte are in `crate::layout::fade`.

use game_api::FadeGame;
use game_api::fade::SPEEDS;
pub use game_api::fade::{Cover, Fade, State};
use game_sites::MainThread;
use guest::GameFn;

use super::{Caller, GameCallError, OwnThread, func};
use crate::layout::fade as layout;
use crate::locations::Location;
use crate::mem;

/// The colour preset the fade layout `fade` shows: its colour animation's frame, found as `fade.set` finds it.
fn shown_color(caller: &mut impl Caller, fade: u64) -> Result<Option<u32>, GameCallError> {
    let f = func(Location::fade_animFind)?;
    let name = Location::fade_colorName.addr();
    let Some(animator) = layout::ANIMATOR.read_ptr(fade) else { return Ok(None) };
    let ctl = caller.call(f, &[animator, name])?;
    if ctl == 0 {
        return Ok(None); // (no such animation)
    }
    let Some(holder) = layout::FRAME_HOLDER.read_ptr(ctl) else { return Ok(None) };
    Ok(layout::FRAME.read(holder).filter(|f| f.is_finite() && *f >= 0.0).map(|f| f.round() as u32))
}

/// What covers the screen now ([`Cover`]); `Clear` when the UI has no fade layout.
pub fn cover(caller: &mut impl Caller) -> Result<Cover, GameCallError> {
    let Some(o) = find(caller)? else { return Ok(Cover::Clear) };
    let request = layout::REQUEST.read(o).unwrap_or(0);
    if request > 0 {
        return Ok(Cover::Asked);
    }
    let shown = matches!(layout::STATE.read(o).and_then(state_of), Some(State::Out | State::FadingOut));
    Ok(if shown { Cover::Shown } else { Cover::Clear })
}

/// The fade layout, `None` when the UI has none now.
pub fn find(caller: &mut impl Caller) -> Result<Option<u64>, GameCallError> {
    let f = func(Location::fade_uiLookup)?;
    let holder = Location::fade_uiManager.addr();
    let Some(mgr) = mem::read_ptr(holder, 0).and_then(|h| mem::read_ptr(h, 0)) else { return Ok(None) };
    let o = caller.call(f, &[mgr, layout::FADE_HASH])?;
    Ok((o != 0).then_some(o))
}

/// Sets the next open's or close's colour and speed preset.
pub fn set(caller: &mut impl Caller, fade: u64, color: u32, length: u32) -> Result<(), GameCallError> {
    let f = func(Location::fade_set)?;
    caller.call(f, &[fade, u64::from(color), u64::from(length), 0, 0])?;
    Ok(())
}

/// Calls the layout's vtable entry at `slot` with `mode`.
fn virtual_call(caller: &mut impl Caller, fade: u64, slot: u64, mode: i32) -> Result<(), GameCallError> {
    let f = mem::read_ptr(fade, 0)
        .and_then(|vt| mem::read_ptr(vt, slot))
        .map(GameFn)
        .ok_or(GameCallError::NotInBuild("the fade layout's vtable"))?;
    caller.call(f, &[fade, mode as u32 as u64])?;
    Ok(())
}

/// Opens the fade: the screen goes to its colour (`mode` 1 played, 3 at once).
pub fn open(caller: &mut impl Caller, fade: u64, mode: i32) -> Result<(), GameCallError> {
    virtual_call(caller, fade, layout::VT_OPEN, mode)
}

/// Closes the fade: the screen comes back (`mode` -1 played, -4 at once).
pub fn close(caller: &mut impl Caller, fade: u64, mode: i32) -> Result<(), GameCallError> {
    virtual_call(caller, fade, layout::VT_CLOSE, mode)
}

/// Where the fade is, by its state byte.
fn state_of(byte: u8) -> Option<State> {
    Some(match byte {
        0 => State::Clear,
        1 => State::FadingOut,
        2 => State::Out,
        3 => State::FadingIn,
        _ => return None,
    })
}

/// Whether this build has the fade's functions.
#[must_use]
pub fn available() -> bool {
    Location::fade_uiLookup.func().is_some()
        && Location::fade_set.func().is_some()
        && Location::fade_animFind.func().is_some()
}

/// The fade's state now, `None` when the UI has no fade layout (before the title's UI is made).
pub fn state(caller: &mut impl Caller) -> Result<Option<State>, GameCallError> {
    let Some(o) = find(caller)? else { return Ok(None) };
    Ok(layout::STATE.read(o).and_then(state_of))
}

/// Plays a fade as the flows' fade steps do: false when the UI has no fade layout now.
pub fn fade(caller: &mut impl Caller, f: Fade) -> Result<bool, GameCallError> {
    let Some(o) = find(caller)? else { return Ok(false) };
    if let Some((color, speed)) = f.look {
        // (a colour not given is the one shown; when that can't be read nothing is set, so the fade keeps its own
        // colour rather than turning black)
        let color = match color {
            Some(c) => Some(c),
            None => shown_color(caller, o)?,
        };
        if let Some(color) = color {
            set(caller, o, color, speed.min(SPEEDS - 1))?;
        }
    }
    match (f.out, f.instant) {
        (true, false) => open(caller, o, 1)?,
        (true, true) => open(caller, o, 3)?,
        (false, false) => close(caller, o, -1)?,
        (false, true) => close(caller, o, -4)?,
    }
    Ok(true)
}

impl FadeGame for crate::Game {
    fn screens_stand(&self) -> bool {
        crate::pause::types().is_some_and(|held| held & crate::pause::MENU_TYPES == 0)
            && !crate::menus::up_now()
            && !crate::menus::title_up()
    }
    fn title_up(&self) -> bool {
        crate::menus::title_up()
    }
    fn state(&self, _main: &MainThread) -> Option<State> {
        state(&mut OwnThread).ok().flatten()
    }
    fn cover(&self, _main: &MainThread) -> Cover {
        cover(&mut OwnThread).unwrap_or(Cover::Clear)
    }
    fn fade(&self, _main: &MainThread, f: Fade) -> bool {
        fade(&mut OwnThread, f) == Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::call::CallResult;
    use host_sys::fake;

    use crate::locations::fake as locations;

    const LAYOUT: u64 = 0x9000_0000;
    const UI_MANAGER: u64 = 0x84c9_e098;
    const LOOKUP: u64 = 0x826c_af30;
    const SET: u64 = 0x833f_b780;
    const ANIM_FIND: u64 = 0x8045_d870;
    const COLOR_NAME: u64 = 0x83d1_c412;

    /// A UI manager holding a fade layout whose vtable's open and close are fake functions.
    fn ui() {
        fake::reset();
        locations::reset();
        locations::set(Location::fade_uiManager, UI_MANAGER);
        locations::set(Location::fade_uiLookup, LOOKUP);
        locations::set(Location::fade_set, SET);
        locations::set(Location::fade_animFind, ANIM_FIND);
        locations::set(Location::fade_colorName, COLOR_NAME);
        fake::map(UI_MANAGER & !0xfff, 0x1000);
        fake::map(LAYOUT, 0x1000);
        let (holder, mgr, vt) = (LAYOUT + 0x800, LAYOUT + 0x900, LAYOUT + 0xa00);
        fake::write_u64(UI_MANAGER, holder);
        fake::write_u64(holder, mgr);
        fake::write_u64(LAYOUT, vt);
        fake::write_u64(vt + layout::VT_OPEN, 0x9100_0000);
        fake::write_u64(vt + layout::VT_CLOSE, 0x9100_0100);
        fake::add_function(LOOKUP, move |a| {
            assert_eq!(a[..2], [mgr, layout::FADE_HASH]);
            CallResult { x0: LAYOUT, ..CallResult::default() }
        });
    }

    #[test]
    fn a_fade_sets_its_colour_and_speed_then_opens_or_closes_the_layout() {
        ui();
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        for (f, what) in [(SET, "set"), (0x9100_0000, "open"), (0x9100_0100, "close")] {
            let asked = asked.clone();
            fake::add_function(f, move |a| {
                asked.borrow_mut().push((what, a.to_vec()));
                CallResult::default()
            });
        }
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        let out = Fade { out: true, look: Some((Some(1), 9)), instant: false };
        assert_eq!(fade(&mut g, out), Ok(true));
        assert_eq!(fade(&mut g, Fade { out: false, look: Some((Some(0), 1)), instant: true }), Ok(true));
        // (no look: nothing set, the fade keeps its white; closed played)
        assert_eq!(fade(&mut g, Fade { out: false, look: None, instant: false }), Ok(true));
        let a = asked.borrow();
        // (the speed held to the presets; open 1 played, close -4 at once)
        assert_eq!(a[0], ("set", vec![LAYOUT, 1, 4, 0, 0]));
        assert_eq!(a[1], ("open", vec![LAYOUT, 1]));
        assert_eq!(a[3], ("close", vec![LAYOUT, u64::from(-4i32 as u32)]));
        assert_eq!(a[4], ("close", vec![LAYOUT, u64::from(-1i32 as u32)]));
        assert_eq!(a.len(), 5);
        fake::write(LAYOUT + layout::STATE.offset(), &[2]);
        assert_eq!(state(&mut g), Ok(Some(State::Out)));
    }

    #[test]
    fn no_layout_is_no_fade() {
        ui();
        fake::add_function(LOOKUP, |_| CallResult::default());
        fake::add_function(SET, |_| panic!("no set without a layout"));
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        assert_eq!(fade(&mut g, Fade { out: true, look: Some((Some(0), 1)), instant: false }), Ok(false));
        assert_eq!(state(&mut g), Ok(None));
    }

    /// The layout's colour animation, as `fade.set` finds it (its animator, the name "Color"), showing `frame`.
    fn shows(frame: f32) {
        let (animator, ctl, holder) = (LAYOUT + 0x100, LAYOUT + 0x200, LAYOUT + 0x300);
        fake::write_u64(LAYOUT + layout::ANIMATOR.offset(), animator);
        fake::write_u64(ctl + layout::FRAME_HOLDER.offset(), holder);
        fake::write(holder + layout::FRAME.offset(), &frame.to_le_bytes());
        fake::add_function(ANIM_FIND, move |a| {
            assert_eq!(a[..2], [animator, COLOR_NAME]);
            CallResult { x0: ctl, ..CallResult::default() }
        });
    }

    /// A fade given a speed and no colour keeps the colour the layout shows, not the last one asked for: the game's
    /// setter leaves the colour alone while the fade opens, so a black asked then is never shown.
    #[test]
    fn a_fade_with_no_colour_keeps_the_colour_the_layout_shows() {
        ui();
        let sets = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = sets.clone();
        // (the setter, as the game's while the fade opens: it takes the speed, the colour stays)
        fake::add_function(SET, move |a| {
            seen.borrow_mut().push(a[1]);
            CallResult::default()
        });
        for f in [0x9100_0000, 0x9100_0100] {
            fake::add_function(f, |_| CallResult::default());
        }
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        shows(1.0);
        assert_eq!(fade(&mut g, Fade { out: true, look: Some((Some(1), 1)), instant: false }), Ok(true));
        fake::write(LAYOUT + layout::STATE.offset(), &[1]);
        assert_eq!(fade(&mut g, Fade { out: true, look: Some((Some(0), 1)), instant: false }), Ok(true));
        fake::write(LAYOUT + layout::STATE.offset(), &[2]);
        assert_eq!(fade(&mut g, Fade { out: false, look: Some((None, 0)), instant: false }), Ok(true));
        assert_eq!(*sets.borrow(), [1, 0, 1], "black was asked for, white is shown: the fade comes back from white");
        shows(0.0);
        assert_eq!(fade(&mut g, Fade { out: false, look: Some((None, 0)), instant: false }), Ok(true));
        assert_eq!(sets.borrow()[3], 0);
        // (no colour animation found: nothing set, the fade keeps its own colour, and it still closes)
        fake::add_function(ANIM_FIND, |_| CallResult::default());
        assert_eq!(fade(&mut g, Fade { out: false, look: Some((None, 0)), instant: false }), Ok(true));
        assert_eq!(sets.borrow().len(), 4, "no set without the colour shown");
    }

    fn covers(caller: &mut impl Caller) -> Result<bool, GameCallError> {
        Ok(cover(caller)? != Cover::Clear)
    }

    /// The fade covers the screen once an open is asked for, before the layout takes it at its next update (its state
    /// byte still clear), and not when the request pending is a close.
    #[test]
    fn an_open_not_yet_taken_covers() {
        ui();
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        let at = |state: u8, request: i8| {
            fake::write(LAYOUT + layout::STATE.offset(), &[state]);
            fake::write(LAYOUT + layout::REQUEST.offset(), &request.to_le_bytes());
        };
        at(0, 0);
        assert_eq!(covers(&mut g), Ok(false), "clear, nothing asked");
        at(0, 1);
        assert_eq!(covers(&mut g), Ok(true), "clear, an open asked for: about to cover");
        at(0, -1);
        assert_eq!(covers(&mut g), Ok(false), "clear, a close asked for");
        at(1, 0);
        assert_eq!(covers(&mut g), Ok(true), "opening");
        at(2, -1);
        assert_eq!(covers(&mut g), Ok(true), "shown: the close pending is not taken yet");
        at(3, 0);
        assert_eq!(covers(&mut g), Ok(false), "closing");
    }
}
