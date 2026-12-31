//! The host's side of the players ([`players::Seats`]): the pads' poll says which controllers are open and asks whose each
//! is (host/pad_sdl.c), the game's calls about controllers come here (host/nn_hid.c), and the Players page's
//! (`longshot/players-host`, api::services::players_host). In a game for one, all of it is one load of an atomic.

use core::ffi::{c_char, c_int};
use core::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use game_sites::Phase;
use host_sys::settings_link as link;
use players::{Ask, MOST, Pad, Seats, TEST};

/// The most players a game takes on one console, Npad No.1 to No.8: player 1 is 0 in every call here.
pub const GAME_PLAYERS: c_int = 8;
const _: () = assert!(MOST == GAME_PLAYERS as usize);
/// The most controllers a poll holds (host/pad_sdl.c `MAX_PADS`).
const PADS: usize = 8;

/// The players there now, a bit each: read by every read of a controller, so not behind the lock.
static THERE: AtomicU32 = AtomicU32::new(1);
/// The players the game lists (`SetSupportedNpadIdType`), for a game whose package does not say.
static LISTED: AtomicU32 = AtomicU32::new(1);
/// A test's controllers (the control bridge's `controllers`), which then are the only ones the players have.
static TESTS: AtomicU32 = AtomicU32::new(0);

/// A controller open now, as the pads' poll tells it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GamePlayerPad {
    /// Its id for this opening, never 0.
    pub id: u32,
    /// Its USB vendor.
    pub vendor: u16,
    /// Its USB product.
    pub product: u16,
    /// 1 when a button of it went down since the last poll.
    pub pressed: c_int,
    /// Its name, NUL-ended, or null.
    pub name: *const c_char,
}

/// The controls of player 2 or on, as the host reads them (host/pad_sdl.c, host/nn_hid.c). Player 1's are the settings and
/// the bindings themselves.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GamePlayerControls {
    /// Each control's two gamepad inputs, as `GameBinds` has player 1's.
    pub pad: [[i8; 2]; 38],
    /// The stick's dead zone, in percent.
    pub stick_dead_zone_percent: i32,
    /// The stick's range, in percent.
    pub stick_range: i32,
    /// How the controller vibrates (the Vibration setting's value).
    pub vibration: i32,
    /// How strong, in percent.
    pub rumble_strength: i32,
    /// Whether its motion is read.
    pub motion_controls: i32,
}

/// The controls the host reads now, player 2's first; null before the first ([`publish_controls`]).
static CONTROLS: [AtomicPtr<GamePlayerControls>; MOST - 1] = [const { AtomicPtr::new(ptr::null_mut()) }; MOST - 1];

/// Makes `of`'s answer for each player from 1 to `players` the host's. One that changed is a new record, and the old one
/// is never freed: a poll may be reading it, and a player changes a setting a few times in a run.
pub(crate) fn publish_controls(players: usize, of: impl Fn(usize) -> GamePlayerControls) {
    for (player, slot) in (1..players).zip(&CONTROLS) {
        let next = of(player);
        // SAFETY: null, or a record published below, never freed or written again.
        if unsafe { slot.load(Ordering::Acquire).as_ref() } != Some(&next) {
            slot.store(Box::into_raw(Box::new(next)), Ordering::Release);
        }
    }
}

/// (host/pad_sdl.c, host/nn_hid.c, any thread) The controls of player `player`, from 1; null for player 1, whose are the
/// settings, and before the settings are read. A record is whole and never changes.
#[unsafe(no_mangle)]
pub extern "C" fn game_player_controls(player: c_int) -> *const GamePlayerControls {
    let slot = usize::try_from(player - 1).ok().and_then(|p| CONTROLS.get(p));
    slot.map_or(ptr::null(), |s| s.load(Ordering::Acquire).cast_const())
}

fn seats() -> MutexGuard<'static, Option<Seats>> {
    static SEATS: Mutex<Option<Seats>> = Mutex::new(None);
    SEATS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn test_pads(n: u32) -> Vec<Pad> {
    (0..n).map(|k| Pad { id: TEST + k, name: format!("Test controller {}", k + 1), ..Pad::default() }).collect()
}

/// How many players the running game takes.
fn most() -> usize {
    static PACKAGE: OnceLock<usize> = OnceLock::new();
    match *PACKAGE.get_or_init(|| usize::from(games::running().players)) {
        0 => LISTED.load(Ordering::Relaxed).trailing_ones().clamp(1, MOST as u32) as usize,
        n => n.min(MOST),
    }
}

/// Whether [`seats`] holds any: a game that lists several players and then one again gives them up.
static SEATED: AtomicBool = AtomicBool::new(false);

/// `f` over the players of a game that takes several; `None` in a game for one.
pub(crate) fn with<R>(f: impl FnOnce(&mut Seats) -> R) -> Option<R> {
    with_most(most(), f)
}

fn with_most<R>(most: usize, f: impl FnOnce(&mut Seats) -> R) -> Option<R> {
    if most < 2 {
        if SEATED.load(Ordering::Relaxed) {
            let mut seats = seats();
            *seats = None;
            THERE.store(1, Ordering::Relaxed);
            SEATED.store(false, Ordering::Relaxed);
        }
        return None;
    }
    let mut seats = seats();
    SEATED.store(true, Ordering::Relaxed);
    let s = match &mut *seats {
        Some(s) if s.most() == most => s,
        // (the game listed more players than before: whoever was there stays as the next poll finds them)
        other => other.insert(Seats::new(most)),
    };
    let r = f(s);
    let there = s.there();
    if THERE.swap(there, Ordering::Relaxed) != there {
        let who: Vec<String> = s
            .pads()
            .map(|(p, of)| {
                format!("\"{}\" {}", p.name, of.map_or("nobody's".into(), |n| format!("player {}'s", n + 1)))
            })
            .collect();
        let how = if s.divided() { "a controller each" } else { "every controller player 1's" };
        host_sys::log::info(&format!(
            "hid: {} player{}, {how}: {}",
            s.count(),
            if s.count() == 1 { "" } else { "s" },
            who.join(", ")
        ));
    }
    Some(r)
}

/// The Players page's side of them (`longshot/players-host`).
pub struct Host;

impl api::services::host::PlayersHost for Host {
    fn with(&self, f: &mut dyn FnMut(&mut Seats)) {
        let _ = with(f);
    }
}

/// `game_players_poll(pads, n, whose)`: the controllers open at a poll, and in `whose` the player each plays for (0 is
/// player 1, -1 nobody). Returns the players there, a bit each. The pads' poll's thread.
///
/// # Safety
/// `pads` and `whose` are `n` long, each name NUL-ended or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_players_poll(pads: *const GamePlayerPad, n: c_int, whose: *mut i8) -> u32 {
    let n = usize::try_from(n).unwrap_or(0).min(PADS);
    if pads.is_null() || whose.is_null() {
        return 1;
    }
    // SAFETY: the caller's contract.
    let (pads, whose) = unsafe { (std::slice::from_raw_parts(pads, n), std::slice::from_raw_parts_mut(whose, n)) };
    whose.fill(0);
    let tests = TESTS.load(Ordering::Relaxed);
    with(|s| {
        let open: Vec<Pad> = if tests > 0 {
            test_pads(tests)
        } else {
            pads.iter()
                .map(|p| Pad {
                    id: p.id,
                    make: (p.vendor, p.product),
                    // SAFETY: the caller's contract.
                    name: unsafe { p.name.as_ref() }
                        .map(|p| unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    pressed: p.pressed != 0,
                })
                .collect()
        };
        s.poll(&open);
        if tests == 0 {
            for (w, p) in whose.iter_mut().zip(pads) {
                *w = s.player_of(p.id).map_or(-1, |p| p as i8);
            }
        }
    });
    THERE.load(Ordering::Relaxed)
}

/// `game_players_there()`: the players there now, a bit each, player 1's always set. Any thread, one load.
#[unsafe(no_mangle)]
pub extern "C" fn game_players_there() -> u32 {
    THERE.load(Ordering::Relaxed)
}

/// `game_players_list(players)`: the players the game says it knows, a bit each (`SetSupportedNpadIdType`).
#[unsafe(no_mangle)]
pub extern "C" fn game_players_list(players: u32) {
    LISTED.store(players | 1, Ordering::Relaxed);
}

/// `game_players_ask(min, max)`: the game asks for controllers for `min` to `max` players (`ShowControllerSupport`). The
/// number of players, or -1: too few controllers, the menu is open on the Players page for the question and
/// [`game_players_answer`] gives its answer. On the game's main thread, which draws that menu, the question can't be waited
/// on: 0 players, as a console's screen closed, and the page stays for the next time the game asks.
#[unsafe(no_mangle)]
pub extern "C" fn game_players_ask(min: c_int, max: c_int) -> c_int {
    let at_least = |n: c_int| usize::try_from(n).unwrap_or(0).max(1);
    let ask = Ask { min: at_least(min), max: at_least(max) };
    let players = with(|s| s.ask(ask)).unwrap_or(Some(1));
    host_sys::log::info(&format!(
        "hid: the game asks for {min} to {max} players: {}",
        players.map_or("too few controllers, asked on the Players page".into(), |n| n.to_string())
    ));
    let Some(players) = players else {
        let _ = link::action(link::Action::Open);
        *asked() = Some((Instant::now(), false));
        return if game_sites::phase::on_thread(Phase::Acquire) { 0 } else { -1 };
    };
    players as c_int
}

/// When the question open now was asked, and whether the menu has been open for it since.
fn asked() -> MutexGuard<'static, Option<(Instant, bool)>> {
    static ASKED: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long the menu may take to open for the question: with none (a run that has no menu), it is closed after this.
const MENU_WAIT: Duration = Duration::from_secs(5);

/// `game_players_answer()`: the question's answer once: how many players, 0 the player closed it, -1 none yet. The menu
/// closed is an answer: on with who is there when they are enough, else none. An answer from the page closes the menu.
#[unsafe(no_mangle)]
pub extern "C" fn game_players_answer() -> c_int {
    let open = link::menu_open();
    if let Some((since, seen)) = &mut *asked() {
        *seen |= open;
        if !open && (*seen || since.elapsed() > MENU_WAIT) {
            let _ = with(|s| s.asked().is_some() && !s.settle(true) && s.settle(false));
        }
    }
    let Some(players) = with(Seats::answered).unwrap_or(Some(0)) else { return -1 };
    if asked().take().is_some() && open {
        let _ = link::action(link::Action::Close);
    }
    host_sys::log::info(&format!("hid: the Players page answers the game: {players}"));
    players as c_int
}

/// `game_players_swap(a, b)`: two players (0 is player 1) trade their controllers (`SwapNpadAssignment`).
#[unsafe(no_mangle)]
pub extern "C" fn game_players_swap(a: u32, b: u32) {
    let _ = with(|s| s.swap(a as usize, b as usize));
}

/// `game_players_disconnect(player)`: the game disconnects a player's controller (0 is player 1; `DisconnectNpad`).
#[unsafe(no_mangle)]
pub extern "C" fn game_players_disconnect(player: u32) {
    let _ = with(|s| s.disconnect(player as usize));
}

/// `game_players_test(n)`: a test's controllers, `n` of them (0 to 8), in place of the real ones; 0 gives those back,
/// -1 changes nothing. Returns how many players the game takes.
#[unsafe(no_mangle)]
pub extern "C" fn game_players_test(n: c_int) -> c_int {
    let Ok(n) = u32::try_from(n) else { return most() as c_int };
    let n = n.min(MOST as u32);
    TESTS.store(n, Ordering::Relaxed);
    // (at once: a run with no SDL has no poll)
    let _ = with(|s| s.poll(&test_pads(n)));
    most() as c_int
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_that_lists_one_player_again_has_one() {
        let two = test_pads(2);
        let there = || THERE.load(Ordering::Relaxed);
        let divided = with_most(2, |s| {
            s.poll(&two);
            s.divide(true);
            s.divided()
        });
        assert_eq!((divided, there()), (Some(true), 0b11));
        assert_eq!(with_most(1, |_| ()), None);
        assert_eq!(there(), 1, "player 2 is gone with the seats");
        // (and two again start anew, every controller player 1's)
        let again = with_most(2, |s| {
            s.poll(&two);
            s.divided()
        });
        assert_eq!((again, there()), (Some(false), 1));
        let _ = with_most(1, |_| ());
    }
}
