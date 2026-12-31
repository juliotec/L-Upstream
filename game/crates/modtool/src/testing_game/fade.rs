//! The fake game's screen fade: a fade of its own that takes each request at once, or at the next frame
//! (`game.deferFade`), and the screens a test holds up (`game.setScreenUp`). The game's own rules say the rest (its
//! pauses).

use std::cell::Cell;
use std::sync::Arc;

use game_api::FadeGame;
use game_api::fade::{Cover, Fade, State};
use game_sites::MainThread;

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State::Clear) };
    /// The colour: the last set (0 black, 1 white).
    static COLOR: Cell<u32> = const { Cell::new(0) };
    /// The request not taken yet (open true, close false), while requests are held.
    static PENDING: Cell<Option<bool>> = const { Cell::new(None) };
    static DEFER: Cell<bool> = const { Cell::new(false) };
    /// How many times the fade was looked up (the game's own look-up is a guest call).
    static LOOKUPS: Cell<u64> = const { Cell::new(0) };
    /// The screen the test holds up: the title's (`true`) or the pause screen.
    static SCREEN: Cell<Option<bool>> = const { Cell::new(None) };
}

/// A new world's: clear, nothing asked or held up.
pub fn reset() {
    STATE.set(State::Clear);
    COLOR.set(0);
    PENDING.set(None);
    DEFER.set(false);
    SCREEN.set(None);
}

/// The fade's update at a frame's start: it takes the request held.
pub fn update() {
    if let Some(out) = PENDING.take() {
        take(out);
    }
}

fn take(out: bool) {
    STATE.set(if out { State::Out } else { State::Clear });
}

/// A request: held until the next update, or taken at once (an older one held is superseded).
fn ask(out: bool) {
    if DEFER.get() {
        PENDING.set(Some(out));
    } else {
        PENDING.set(None);
        take(out);
    }
}

pub fn defer(on: bool) {
    DEFER.set(on);
}

/// The game's own fade (an event's, a door's), not a mod's.
pub fn game_fade(out: bool) {
    ask(out);
}

pub fn hold_screen(title: Option<bool>) {
    SCREEN.set(title);
}

pub fn lookups() -> u64 {
    LOOKUPS.get()
}

/// The fade now: its state and colour.
pub fn now() -> (State, u32) {
    (STATE.get(), COLOR.get())
}

fn look_up() {
    LOOKUPS.set(LOOKUPS.get() + 1);
}

/// The fake fade, over the game's own part for the rules of its screens.
pub struct FakeFade(pub Arc<dyn FadeGame>);

impl FadeGame for FakeFade {
    fn screens_stand(&self) -> bool {
        SCREEN.get().is_none() && self.0.screens_stand()
    }
    fn title_up(&self) -> bool {
        SCREEN.get() == Some(true) || self.0.title_up()
    }
    fn state(&self, _main: &MainThread) -> Option<State> {
        look_up();
        Some(STATE.get())
    }
    fn cover(&self, _main: &MainThread) -> Cover {
        look_up();
        if PENDING.get() == Some(true) {
            Cover::Asked
        } else if matches!(STATE.get(), State::FadingOut | State::Out) {
            Cover::Shown
        } else {
            Cover::Clear
        }
    }
    fn fade(&self, _main: &MainThread, f: Fade) -> bool {
        look_up();
        ask(f.out);
        if let Some((Some(color), _)) = f.look {
            COLOR.set(color);
        }
        true
    }
}
