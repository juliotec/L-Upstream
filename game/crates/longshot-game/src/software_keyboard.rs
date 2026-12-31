//! The host's side of the console's software keyboard ([`keyboard::Desk`]): `nn::swkbd::ShowKeyboard` asks and waits here
//! (host/nn_swkbd.c), and the on-screen keyboard answers (`longshot/keyboard-host`, api::services::keyboard_host). A
//! question no panel can answer is answered at once ([`alone`]), so a game never waits for ever.

use core::ffi::{c_int, c_void};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::steam_keyboard;
use host_sys::paths::{switch, switch_on};
use keyboard::{Answer, Ask, CONFIG, Checked, Desk};

/// How long the panel may take to read a question: no mod may run, or the game may hold up its frames where none is made for it
/// (host/nvn_native.c `hos_frame_alone`).
const PANEL_WAIT: Duration = Duration::from_secs(5);

/// The question open, as its caller needs it.
struct Open {
    utf8: bool,
    since: Instant,
    /// Why no panel answers it, once known.
    alone: Option<&'static str>,
    /// The text answered with no player, once: the game refusing it is a cancel.
    told: bool,
    /// Steam's keyboard was asked for it, and is to be closed.
    steam: bool,
    /// The answer the game gets.
    text: String,
}

#[derive(Default)]
struct State {
    desk: Desk,
    open: Option<Open>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The panel's side of it (`longshot/keyboard-host`).
pub struct Host;

impl api::services::host::KeyboardHost for Host {
    fn with(&self, f: &mut dyn FnMut(&mut Desk)) {
        f(&mut state().desk);
    }
}

/// Whether the game asks for a text now.
pub fn asking() -> bool {
    state().open.is_some()
}

/// Why no player can be asked: a run with its answer given, or without a window.
fn alone() -> Option<&'static str> {
    if switch("HOS_KEYBOARD_TEXT").is_some() {
        Some("HOS_KEYBOARD_TEXT")
    } else if switch_on("HOS_HEADLESS") {
        Some("a run with no window")
    } else {
        None
    }
}

/// `game_keyboard_ask(config, work, size)`: the game asks for a text (`ShowKeyboardArg`, its work buffer of `size`
/// bytes). 0: another of its threads is asking; ask again.
///
/// # Safety
/// `config` is a `ShowKeyboardArg`; `work` is `size` bytes long, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_keyboard_ask(config: *const c_void, work: *const c_void, size: u64) -> c_int {
    // SAFETY: the caller's contract; the config's part read is CONFIG bytes.
    let (config, work) = unsafe { (&*config.cast::<[u8; CONFIG]>(), bytes(work, size)) };
    let (ask, utf8) = (Ask::read(config, work), Ask::utf8(config));
    let mut s = state();
    let said = format!(
        "keyboard: the game asks \"{}\" ({} to {} long{}{})",
        ask.header,
        ask.least,
        ask.most,
        if ask.password { ", a password" } else { "" },
        if ask.refused.0 != 0 { ", some characters refused" } else { "" }
    );
    if !s.desk.ask(ask) {
        return 0;
    }
    host_sys::log::info(&said);
    let alone = alone();
    let (lines, digits) = s.desk.asked().map_or((false, false), |(a, _)| (a.lines, a.digits));
    let steam = alone.is_none() && steam_keyboard::show(lines, digits);
    if steam {
        host_sys::log::info("keyboard: Steam's is asked for");
        s.desk.set_steam(true);
    }
    s.open = Some(Open { utf8, since: Instant::now(), alone, told: false, steam, text: String::new() });
    1
}

/// Answers a question no player can be asked: the run's text, else the one the game starts with, or a cancel when it will
/// not do or was refused.
fn answer_alone(desk: &mut Desk, open: &mut Open, why: &str) {
    let given = switch("HOS_KEYBOARD_TEXT");
    let question = desk.asked().is_some_and(|(_, said)| said.is_some_and(|s| s.question));
    if open.told {
        let _ = desk.go_on(true);
        if !question {
            desk.cancel();
        }
        return;
    }
    open.told = true;
    let text = given.or_else(|| desk.asked().map(|(a, _)| a.initial.clone())).unwrap_or_default();
    let took = desk.accept(&text) || !desk.cancel();
    host_sys::log::info(&format!("keyboard: {why}: {}", if took { "answered with no player" } else { "cancelled" }));
}

/// `game_keyboard_answer()`: the player's answer once: -1 none yet, 0 cancelled, 1 a text the game may check first, 2 one it
/// has checked and the player confirmed.
#[unsafe(no_mangle)]
pub extern "C" fn game_keyboard_answer() -> c_int {
    let s = &mut *state();
    let Some(open) = &mut s.open else { return 0 };
    if open.steam && !(s.desk.steam() && steam_keyboard::up()) {
        // (the player wants our keys, or Steam did not open its own)
        open.steam = false;
        steam_keyboard::hide();
        s.desk.set_steam(false);
    }
    if open.alone.is_none() && !s.desk.seen() && open.since.elapsed() > PANEL_WAIT {
        open.alone = Some("nothing draws the keyboard");
    }
    if let Some(why) = open.alone {
        answer_alone(&mut s.desk, open, why);
    }
    match s.desk.taken() {
        None => -1,
        Some(Answer::Cancelled) => {
            host_sys::log::info("keyboard: cancelled");
            0
        }
        Some(Answer::Text(text)) => {
            open.text = text;
            1
        }
        Some(Answer::Sure(text)) => {
            open.text = text;
            2
        }
    }
}

/// `game_keyboard_text(out, size)`: the text answered, NUL-ended in the encoding the game asked for, into its `size` bytes.
/// The bytes written.
///
/// # Safety
/// `out` is `size` bytes long, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_keyboard_text(out: *mut c_void, size: u64) -> u64 {
    let s = state();
    let (Some(open), false) = (&s.open, out.is_null()) else { return 0 };
    let text = keyboard::encode(&open.text, open.utf8, usize::try_from(size).unwrap_or(0));
    // SAFETY: at most `size` bytes, the caller's contract.
    unsafe { core::ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), text.len()) };
    text.len() as u64
}

/// `game_keyboard_checked(found, message, size)`: what the game's own check says of the text (`TextCheckResult`: 0 good, 1 not,
/// 2 the player decides, 3 not and nothing said) and its message, in its encoding. 1: the text is taken; 0: the panel goes on.
///
/// # Safety
/// `message` is `size` bytes long, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_keyboard_checked(found: c_int, message: *const c_void, size: u64) -> c_int {
    let s = &mut *state();
    let utf8 = s.open.as_ref().is_some_and(|o| o.utf8);
    // SAFETY: the caller's contract.
    let text = || keyboard::message(unsafe { bytes(message, size) }, utf8);
    let found = match found {
        0 => return 1,
        1 => Checked::Bad(text()),
        2 => Checked::Sure(text()),
        _ => Checked::Silent,
    };
    host_sys::log::info(&format!("keyboard: the game's check: {found:?}"));
    s.desk.checked(found);
    0
}

/// `game_keyboard_close()`: the game has its answer.
#[unsafe(no_mangle)]
pub extern "C" fn game_keyboard_close() {
    let s = &mut *state();
    s.desk.close();
    if s.open.take().is_some_and(|o| o.steam) {
        steam_keyboard::hide();
    }
}

/// `size` bytes at `at`; none for null.
///
/// # Safety
/// They are there and nobody writes them for `'a`.
unsafe fn bytes<'a>(at: *const c_void, size: u64) -> &'a [u8] {
    match usize::try_from(size) {
        // SAFETY: the caller's contract.
        Ok(n) if !at.is_null() => unsafe { core::slice::from_raw_parts(at.cast(), n) },
        _ => &[],
    }
}
