//! Steam's own on-screen keyboard (a Steam Deck, Big Picture), for whatever is typed into here: a text the game asks for
//! ([`crate::software_keyboard`]) and the menu's text fields. The builder opens it (`steam_keyboard`), asked on a thread of
//! this file's, so no frame waits. Where Steam did not open it after all, [`up`] turns false and our own keys are the way.

use core::ffi::c_int;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::builder_link::{steam_keyboard as ask_builder, steam_keyboard_served};

/// Which show stands, by its number; 0: none.
#[derive(Default)]
struct Shows {
    last: u32,
    up: AtomicU32,
}

impl Shows {
    fn show(&mut self) -> u32 {
        self.last = self.last.wrapping_add(1).max(1);
        self.up.store(self.last, Ordering::Release);
        self.last
    }

    /// Whether there was one to hide.
    fn hide(&self) -> bool {
        self.up.swap(0, Ordering::AcqRel) != 0
    }

    /// The show `n` came to nothing: a later one stands.
    fn failed(&self, n: u32) {
        let _ = self.up.compare_exchange(n, 0, Ordering::AcqRel, Ordering::Acquire);
    }

    fn up(&self) -> bool {
        self.up.load(Ordering::Acquire) != 0
    }
}

struct Asked {
    /// The show's number; 0: hide.
    show: u32,
    lines: bool,
    digits: bool,
}

static SHOWS: Mutex<Shows> = Mutex::new(Shows { last: 0, up: AtomicU32::new(0) });

fn shows() -> std::sync::MutexGuard<'static, Shows> {
    SHOWS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The thread that asks the builder, one after another: a hide never overtakes its show.
fn asks() -> Option<&'static Sender<Asked>> {
    static ASKS: OnceLock<Option<Sender<Asked>>> = OnceLock::new();
    ASKS.get_or_init(|| {
        let (send, asked) = channel::<Asked>();
        std::thread::Builder::new()
            .name("steam-keyboard".into())
            .spawn(move || {
                for a in asked {
                    if !ask_builder(a.show != 0, a.lines, a.digits) && a.show != 0 {
                        host_sys::log::info("keyboard: Steam's did not open: Longshot's own keys");
                        shows().failed(a.show);
                    }
                }
            })
            .ok()
            .map(|_| send)
    })
    .as_ref()
}

/// Whether Steam has one for this start (the builder's own rule: `build_core::steam_keyboard`).
fn there() -> bool {
    cfg!(target_os = "linux")
        && ["SteamDeck", "SteamTenfoot", "SteamGamepadUI"].iter().any(|k| std::env::var(k).is_ok_and(|v| v == "1"))
        && steam_keyboard_served()
}

/// Steam's keyboard asked for, for a text of several lines or of digits alone. False: there is none here. It does not wait.
pub fn show(lines: bool, digits: bool) -> bool {
    if !there() {
        return false;
    }
    let Some(send) = asks() else { return false };
    let mut s = shows();
    let show = s.show();
    send.send(Asked { show, lines, digits }).is_ok()
}

/// The one shown here closed; nothing without one.
pub fn hide() {
    let s = shows();
    if s.hide()
        && let Some(send) = asks()
    {
        let _ = send.send(Asked { show: 0, lines: false, digits: false });
    }
}

/// Whether one asked for stands: it has not failed, nor been closed from here.
pub fn up() -> bool {
    shows().up()
}

/// A text field of the menu took (`on` not 0) or gave up the keyboard: Steam's comes up for it, or goes. Not for the field of
/// a text the game asks for, which has asked already. Any thread; it does not wait.
#[unsafe(no_mangle)]
pub extern "C" fn game_text_field(on: c_int) {
    if crate::software_keyboard::asking() {
        return;
    }
    if on != 0 {
        show(false, false);
    } else {
        hide();
    }
}

/// 1 while Steam's keyboard is up for a field: its presses come as a keyboard's, and count whatever Controls > Keyboard says.
/// Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_text_keys_count() -> c_int {
    c_int::from(up())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_show_that_failed_leaves_a_later_one_up() {
        let mut s = Shows::default();
        assert!(!s.up() && !s.hide(), "never shown: nothing to hide");
        let first = s.show();
        assert!(s.up() && s.hide() && !s.up());
        let second = s.show();
        s.failed(first);
        assert!(s.up(), "hidden and shown again at once: the first one's end is not the second's");
        s.failed(second);
        assert!(!s.up() && !s.hide());
    }
}
