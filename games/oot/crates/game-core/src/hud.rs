//! Gameplay HUD element overrides, applied on the game thread during the HUD frame.
use crate::action_prompt::{self, PromptError};
use crate::{layout::menus::minimap as map, locations::Location, mem, menus, pause, session, state};
use game_api::hud::{Direction, Element, ShotMark};
use game_api::{HudGame, Refused};
use game_sites::{MainCell, MainThread};
use guest::{GameFn, call_own_thread};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub mod dpad;
pub mod lock_on;

// Toggle HUD collapses the gameplay screen's projection, but the game still traverses its panes.
static TOGGLED_OFF: AtomicBool = AtomicBool::new(false);

/// Flip Toggle HUD and return whether the player has hidden the gameplay HUD.
pub fn toggle_gameplay() -> bool {
    !TOGGLED_OFF.fetch_xor(true, Ordering::Relaxed)
}

/// Restore the player toggle when the widescreen mod stops.
pub fn show_gameplay() {
    TOGGLED_OFF.store(false, Ordering::Relaxed);
}

/// Whether Toggle HUD suppresses the gameplay HUD.
#[must_use]
pub fn player_hidden() -> bool {
    TOGGLED_OFF.load(Ordering::Relaxed)
}

// The controller publishes its preference. Only the main thread touches screens.
static PREFERENCE: AtomicU8 = AtomicU8::new(0);
// The mods' newest request for the minimap ([`wish`]).
static REQUEST: AtomicU8 = AtomicU8::new(0);
static MINIMAP: MainCell<Minimap> = MainCell::new(Minimap::NEW);
static VISIBLE: AtomicBool = AtomicBool::new(false);
static PLAYING: AtomicBool = AtomicBool::new(false);

/// The player's preference for the minimap. With none, the game's own state is observed for the first toggle.
pub fn minimap_preference(enabled: bool, shown: Option<bool>) {
    PREFERENCE.store(if enabled { 1 + wish(shown) } else { 0 }, Ordering::Relaxed);
}

/// Whether the minimap was shown on the last gameplay frame.
#[must_use]
pub fn minimap_visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

/// Whether the minimap's shortcut can take a press.
#[must_use]
pub fn minimap_playing() -> bool {
    PLAYING.load(Ordering::Relaxed)
}

const fn wish(shown: Option<bool>) -> u8 {
    match shown {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }
}

const fn shown(wish: u8) -> Option<bool> {
    match wish {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

// MapMenu_00 also serves the pause map. Only the small form (+0x2350) belongs to this shortcut.
fn screen() -> Option<u64> {
    let holder = mem::read_ptr(Location::saves_screenMgrRef.addr(), 0)?;
    let manager = mem::read_ptr(holder, 0)?;
    map::INDEX.read_ptr(manager)?;
    let s = call_own_thread(Location::minimap_find.func()?, &[manager, 0xc333_2ad4]).ok()?;
    (s != 0 && mem::read_ptr(s, 0)? == Location::minimap_class.addr()).then_some(s)
}

/// State of the shared map screen.
struct Minimap {
    drawn: Option<(u64, u8)>,
    opened: Option<u64>,
    last_update: Option<i64>,
    closed: u8,
}

fn visibility(
    previous: Option<(u64, u8)>,
    screen: u64,
    current: u8,
    playing: bool,
    desired: Option<u8>,
    write: impl FnOnce(u8) -> bool,
) -> Option<(u64, u8)> {
    let owned = previous.filter(|&(s, original)| s == screen && current == u8::from(original == 0));
    // During a conversation, load or pause, even a restoration would overwrite the game's visibility.
    if !playing {
        return owned;
    }
    let original = owned.map_or(current, |(_, v)| v);
    let target = desired.unwrap_or(original);
    if target == current || !write(target) {
        return owned;
    }
    (target != original).then_some((screen, original))
}

impl Minimap {
    const NEW: Self = Self { drawn: None, opened: None, last_update: None, closed: 0 };

    /// Apply the newest script request before the saved preference. No screen lookup when idle.
    fn frame(&mut self) {
        let request = shown(REQUEST.load(Ordering::Relaxed));
        let preference = PREFERENCE.load(Ordering::Relaxed);
        if preference == 0 && request.is_none() && self.drawn.is_none() && self.opened.is_none() {
            self.closed = 0;
            PLAYING.store(false, Ordering::Relaxed);
            return;
        }
        let mode = request.or(shown(preference.saturating_sub(1)));
        let seen = session::player_seen_ns();
        let frame = seen != self.last_update;
        self.last_update = seen;
        let playing = seen.is_some_and(|t| host_sys::time::now_ns() - t < 100_000_000)
            && !menus::up_now()
            && !session::loading()
            && !state::event_running()
            && !pause::held();
        PLAYING.store(playing, Ordering::Relaxed);
        let Some(s) = screen() else {
            self.drawn = None;
            self.opened = None;
            self.closed = 0;
            return;
        };
        if map::MINI.read(s) != Some(1) {
            // Never restore a byte on the full map or a replacement screen.
            self.drawn = None;
            self.opened = None;
            self.closed = 0;
            return;
        }
        let (Some(visible), Some(request), Some(status)) =
            (map::VISIBLE.read(s), map::REQUEST.read(s), map::STATE.read(s))
        else {
            return;
        };
        let up = request > 0 || (request == 0 && matches!(status, 1 | 2));
        if playing {
            VISIBLE.store(up && visible != 0, Ordering::Relaxed);
        }
        let active = playing && mode.is_some();
        let desired = mode.filter(|_| playing && up).map(u8::from);
        // Remember only a write we made. A change by the game supersedes our override.
        self.drawn = visibility(self.drawn, s, visible, playing, desired, |v| map::VISIBLE.write(s, v));
        if self.opened != Some(s) || !up {
            self.opened = None;
        } else if !active
            && let Some(close) = map::CLOSE.read_ptr(Location::minimap_class.addr())
            && call_own_thread(GameFn(close), &[s, (-4i64) as u64]).is_ok()
        {
            self.opened = None;
        }
        if !playing || mode != Some(true) || request != 0 || status != 0 {
            self.closed = 0;
        } else if frame {
            // Pro leaves the minimap closed. Count distinct updates even on the first hold.
            self.closed += 1;
            if self.closed >= 20 {
                self.closed = 0;
                if let Some(open) = map::OPEN.read_ptr(Location::minimap_class.addr())
                    && map::DIRECT.write(s, 0u8)
                    && call_own_thread(GameFn(open), &[s, 3]).is_ok()
                {
                    self.opened = Some(s);
                }
            }
        }
    }
}

/// No request and no screen known, for a fake game's new world.
#[cfg(feature = "fake")]
pub(crate) fn fake_reset(main: &MainThread) {
    REQUEST.store(0, Ordering::Relaxed);
    *MINIMAP.borrow(main) = Minimap::NEW;
}

impl HudGame for crate::Game {
    fn can_hide(&self) -> bool {
        pause::features() & pause::feature::HUD != 0
    }
    fn hide(&self, main: &MainThread, on: bool) -> bool {
        pause::hud_hide(main, on)
    }
    fn shown(&self) -> Option<bool> {
        pause::hud_shown()
    }
    fn has_element(&self, element: Element) -> bool {
        match element {
            Element::Minimap => true,
            Element::Dpad(_) => dpad::available(),
            Element::LockOn => lock_on::available(),
        }
    }
    fn element(&self, element: Element, visible: Option<bool>) {
        match element {
            Element::Minimap => REQUEST.store(wish(visible), Ordering::Relaxed),
            Element::Dpad(direction) => dpad::visible(direction, visible != Some(false)),
            Element::LockOn => lock_on::hide(visible == Some(false)),
        }
    }
    fn frame(&self, main: &MainThread, hidden: bool) {
        if hidden {
            pause::hud_frame(main);
        }
        MINIMAP.borrow(main).frame();
    }
    fn shot_mark(&self, main: &MainThread, on: bool) -> Option<ShotMark> {
        crate::shot_mark::frame(main, on)
    }
    fn shot_aimed(&self) -> bool {
        crate::shot_mark::aims()
    }
    fn icon(&self, direction: Direction) -> Option<[f32; 2]> {
        dpad::anchor(direction)
    }
    fn prompt(&self, button: &str, command: &str) -> Result<(), Refused> {
        action_prompt::show(button, command).map_err(|e| {
            let text = e.to_string();
            match e {
                PromptError::NotAvailable => Refused::NotAvailable,
                PromptError::Button | PromptError::Command => Refused::Argument(text),
                PromptError::TooManyNames => Refused::Limit(text),
                PromptError::NoMemory => Refused::Context(text),
            }
        })
    }
    fn clear_prompt(&self) {
        action_prompt::clear();
    }
}

#[cfg(test)]
mod tests {
    use super::visibility;
    #[test]
    fn restores_only_successful_overrides_on_the_same_screen() {
        for original in [0, 1] {
            let target = 1 - original;
            assert_eq!(visibility(None, 1, target, true, Some(target), |_| panic!()), None);
            assert_eq!(visibility(None, 1, original, true, Some(target), |_| false), None);
            let owned = visibility(None, 1, original, true, Some(target), |v| v == target);
            assert_eq!(owned, Some((1, original)));
            assert_eq!(visibility(owned, 1, target, false, None, |_| panic!()), owned);
            assert_eq!(visibility(owned, 1, original, false, Some(target), |_| panic!()), None);
            assert_eq!(visibility(owned, 2, target, true, None, |_| panic!()), None);
            assert_eq!(visibility(owned, 1, original, true, None, |_| panic!()), None);
            assert_eq!(visibility(owned, 1, target, true, None, |v| v == original), None);
        }
    }
}
