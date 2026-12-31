//! The game's skip prompt (`UIEventSkipScreen`, its layout `EventSkip_00`: "Skip" and the skip button's icon at the
//! bottom right) shown over a mod's scene (`game.skipPrompt`: api's `services::skip_prompt`), the way the game's event
//! skip controller shows it over the game's own events. That controller (its per-frame update `f_80592700`, in the
//! table `0x84b41598`) runs only while one of the game's events plays, so a mod's scene has none: this does what it
//! does, with the same screen and the same buttons.
//!
//! - The screen is one of the UI's own, there with the game's common screens: found by its name's hash through the
//!   screen manager (`[[saves.screenMgrRef]]`) with the controller's own find (`skip.screenFind`: the screens' index,
//!   then the cast to UIEventSkipScreen; 0 when it is not there).
//! - Shown: its guide's kind set (the row `skip.guideKind`, the controller's `f_833fbed0`: 9, the kind it shows on a
//!   press), then the screen's own open (`call::ring::open`: `(screen, 1)`) when it is closed or going.
//! - Hidden: the screen's own close (its table's slot, the row `ui.screenClose`: `(screen, -1)`).
//! - The controller's input ([`game_api::skip_prompt::Prompt`]): the top face button shows the prompt, Plus while it shows skips, and it goes
//!   by itself 180 of the game's frames after it was shown. The buttons are the player's, read before any mod's filter
//!   (a scene keeps the controller from the game, as the game's events do). Plus is kept from the game while the prompt
//!   shows, and a press of it until it is let go (api's `services::skip_prompt`): in play it would open the menu.
//! - Debug > Skip cinematics ([`crate::session::skip_cinematics`]) on: the prompt skips by itself once it has been
//!   open the grace that setting leaves the game's own events ([`game_api::skip_prompt::Prompt::skips_by_itself`]), so a mod's scene with a
//!   prompt follows the player's setting as the game's `Dm_*` events do.
//!
//! - Over a mod's hidden HUD (`hideGameHud` hides the game's 2D layer, which this screen is drawn on): while the
//!   prompt shows ([`shown`]), the layer is let go for it (`pause::hud_frame`) and the HUD's other screens are left
//!   undrawn screen by screen (the widescreen mod's wrap), so the player sees "Skip" over a scene that hides the HUD.
//!
//! - An event of the game's that begins under the prompt gets the screen: the mods' is closed once, at the first frame
//!   out of play, never again for that prompt. An event that shows its own prompt (kind 3 by itself as it begins, with no
//!   count, or 9 for the 180 frames of a press) opens the screen again: at each of its updates the controller opens a
//!   screen it wants shown and finds closed, closing or asked to close, and writes the kind and the count then only.
//!   Over a screen already open it writes neither, so the screen can't tell whose it is, and one left open would show
//!   the event's prompt with the mods' kind.
//!
//! Every call is made on the game's own thread (the acquire phase).

use std::sync::atomic::{AtomicBool, Ordering};

use game_api::SkipPromptGame;
use game_sites::MainThread;
use guest::GameFn;

use crate::call::{self, Caller};
use crate::layout::map::{SCREEN_STATE, STATE_CLOSING};
use crate::layout::skip_prompt::{KIND_ON_PRESS, ROWS, SCREEN_NAME};
use crate::locations::{self, Location};
use crate::mem;

/// Whether the prompt shows now: set by [`show`], cleared by [`hide`].
static SHOWN: AtomicBool = AtomicBool::new(false);

/// Whether a mod's prompt shows now (its screen opened by [`show`], not yet taken away by [`hide`]), on any
/// thread.
#[must_use]
pub fn shown() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

/// [`shown`] as a test has it, with no screen to open.
#[cfg(any(test, feature = "fake"))]
pub fn set_shown_for_tests(on: bool) {
    SHOWN.store(on, Ordering::Relaxed);
}

/// Whether this build has what the prompt needs: each of its rows (its calls, the screens' manager, the screen's
/// fields).
#[must_use]
pub fn available() -> bool {
    let lacking: Vec<&str> = [Location::skip_screenFind, Location::saves_screenClosed]
        .into_iter()
        .filter(|l| l.func().is_none())
        .chain((Location::saves_screenMgrRef.addr() == 0).then_some(Location::saves_screenMgrRef))
        .map(Location::name)
        .chain(locations::fields(ROWS).err().unwrap_or_default())
        .collect();
    if !lacking.is_empty() {
        // (a build with no entry for one of its rows: game.skipPrompt is off, the rest runs)
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            host_sys::log::info(&format!(
                "skip prompt: game.skipPrompt is off on this game build: no entry for {} (a mod's scene plays with no \
                 skip)",
                lacking.join(", ")
            ));
        });
    }
    lacking.is_empty()
}

fn manager() -> u64 {
    mem::read_ptr(Location::saves_screenMgrRef.addr(), 0).and_then(|p| mem::read_ptr(p, 0)).unwrap_or(0)
}

/// A virtual function of `obj` (its table's byte offset `slot`), 0 none.
fn virt(obj: u64, slot: u64) -> u64 {
    mem::read_ptr(obj, 0).and_then(|vt| mem::read_ptr(vt, slot)).unwrap_or(0)
}

/// The prompt's screen now, 0 none (the UI not made yet: the title screen's first frames).
pub fn screen(c: &mut impl Caller) -> u64 {
    let m = manager();
    if m == 0 {
        return 0;
    }
    call::at(c, Location::skip_screenFind, &[m, u64::from(crate::flags::hash(SCREEN_NAME))]).unwrap_or(0)
}

fn closed(c: &mut impl Caller, screen: u64) -> bool {
    call::at(c, Location::saves_screenClosed, &[screen]).is_ok_and(|r| r & 1 != 0)
}

fn call_slot(c: &mut impl Caller, screen: u64, slot: u64, arg: u64, what: &'static str) -> bool {
    let f = virt(screen, slot);
    if f == 0 {
        return false;
    }
    call::fixed(GameFn(f), what).is_ok_and(|f| c.call(f, &[screen, arg]).is_ok())
}

/// Shows the prompt as the controller does on a press: false when its screen is not there.
pub fn show(c: &mut impl Caller) -> bool {
    let s = screen(c);
    if s == 0 {
        return false;
    }
    let Ok([kind, _]) = locations::fields(ROWS) else { return false };
    if closed(c, s) || SCREEN_STATE.read(s) == Some(STATE_CLOSING) {
        let _ = mem::write::<u32>(s, kind, KIND_ON_PRESS);
        if call::ring::open(c, s).is_err() {
            return false;
        }
    }
    SHOWN.store(true, Ordering::Relaxed);
    true
}

/// Takes the prompt away (its Out): false when its screen is not there.
pub fn hide(c: &mut impl Caller) -> bool {
    SHOWN.store(false, Ordering::Relaxed);
    let s = screen(c);
    if s == 0 {
        return false;
    }
    if closed(c, s) {
        return true;
    }
    let Ok([_, close]) = locations::fields(ROWS) else { return false };
    call_slot(c, s, close, u64::from(u32::MAX), "the skip prompt's close")
}

impl SkipPromptGame for crate::Game {
    fn available(&self) -> bool {
        available()
    }

    fn show(&self, _main: &MainThread) -> bool {
        show(&mut call::OwnThread)
    }

    fn hide(&self, _main: &MainThread) {
        hide(&mut call::OwnThread);
    }

    fn skips_after(&self) -> Option<f64> {
        #[allow(clippy::cast_precision_loss)] // (750 ms in ns: exact in an f64)
        crate::session::skip_cinematics().then_some(crate::session::EVENT_SKIP_GRACE_NS as f64 / 1e9)
    }
}

/// The fake game's own screen of the prompt, with the functions this calls: for the mods' tests.
#[cfg(any(test, feature = "fake"))]
pub mod testing {
    use host_sys::call::CallResult;
    use host_sys::fake;

    use crate::layout::map::{SCREEN_STATE, STATE_OPEN};
    use crate::layout::skip_prompt::SCREEN_NAME;
    use crate::locations::{Location, fake as locations};

    /// Where it is: apart from the fake world's own memory, so that no record of the world's moves.
    const BASE: u64 = 0x31_0000_0000;
    const SCREEN: u64 = BASE;
    const TABLE: u64 = BASE + 0x1000;
    const OPEN: u64 = BASE + 0x2000;
    const CLOSE: u64 = BASE + 0x3000;
    const FIND: u64 = BASE + 0x4000;
    const CLOSED: u64 = BASE + 0x5000;

    /// The prompt's screen, closed, found by its name's hash, with its open and close (its table's) and the closed
    /// test. The screens' manager is the fake world's, made before.
    pub fn make() {
        super::set_shown_for_tests(false);
        fake::map(SCREEN, 0x1000);
        fake::map(TABLE, 0x1000);
        fake::write_u64(SCREEN, TABLE);
        set_shown(false);
        fake::add_function(OPEN, |_| {
            set_shown(true);
            CallResult::default()
        });
        fake::add_function(CLOSE, |_| {
            set_shown(false);
            CallResult::default()
        });
        fake::write_u64(TABLE + crate::layout::action_prompt::SCREEN_OPEN_SLOT, OPEN);
        fake::write_u64(TABLE + Location::ui_screenClose.addr(), CLOSE);
        fake::add_function(FIND, |a| {
            let found = a.get(1).is_some_and(|&h| h & 0xffff_ffff == u64::from(crate::flags::hash(SCREEN_NAME)));
            CallResult { x0: if found { SCREEN } else { 0 }, ..Default::default() }
        });
        locations::set(Location::skip_screenFind, FIND);
        fake::add_function(CLOSED, |_| CallResult { x0: u64::from(state() == 0), ..Default::default() });
        locations::set(Location::saves_screenClosed, CLOSED);
    }

    fn state() -> u8 {
        fake::read(SCREEN + SCREEN_STATE.offset(), 1).first().copied().unwrap_or(0)
    }

    /// Whether the screen shows.
    #[must_use]
    pub fn shown() -> bool {
        state() == STATE_OPEN
    }

    /// The screen shown or closed, as an event of the game's does.
    pub fn set_shown(on: bool) {
        fake::write(SCREEN + SCREEN_STATE.offset(), &[if on { STATE_OPEN } else { 0 }]);
    }

    /// Debug > Skip cinematics on or off, in the settings as the host reads them (what the game's own skip and the
    /// prompt read).
    pub fn set_skip_cinematics(on: bool) {
        if crate::session::skip_cinematics() == on {
            return;
        }
        let mut s =
            host_sys::settings_link::now().cloned().unwrap_or_else(|| host_sys::settings_abi::LsSettings::new(1));
        s.skip_cinematics = i32::from(on);
        let s: &'static host_sys::settings_abi::LsSettings = Box::leak(Box::new(s));
        host_sys::settings_link::apply(s, s);
    }

    /// A build without it.
    pub fn lack() {
        locations::set(Location::skip_screenFind, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The prompt is each of its rows: its two calls, the screens' manager and the screen's fields. A build with no
    /// entry for its fields has none.
    #[test]
    fn it_needs_its_calls_and_its_fields_rows() {
        use crate::locations::fake as locations;
        host_sys::fake::reset();
        locations::reset();
        for (at, l) in [(0x8400_0000, Location::skip_screenFind), (0x8400_0100, Location::saves_screenClosed)] {
            host_sys::fake::add_function(at, |_| host_sys::call::CallResult::default());
            locations::set(l, at);
        }
        locations::set(Location::saves_screenMgrRef, 0x8100_0000);
        assert!(!available(), "no field rows");
        locations::set_fields(crate::layout::queries::BUILD);
        assert!(available());
    }
}
