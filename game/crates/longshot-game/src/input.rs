//! The game side's hooks of the host's input and frame that are not the control bridge's: the controller's reads, the
//! frame's numbers and the input movie's game hooks. (The input channel's `!cheat <n>` is `game_live_cheat`,
//! [`crate::cheats`].)

use core::ffi::c_int;
use game_code::pad::{PadRead, Rows};
use game_core::debug::{self, movie, movie::Knob};
use std::collections::BTreeMap;
use std::sync::OnceLock;

// ---- input (host/nn_hid.c) ----

/// One read of the controller on its way to the game: the host's facts, and what the game's own rules make of them
/// ([`game_pad`]; the fields are `game_code::pad::PadRead`'s).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct GamePad {
    /// The game's buttons, the player's controls and their Toggles applied. Changed in place.
    pub buttons: u64,
    /// Left x, left y, right x, right y. Changed in place.
    pub stick: [i32; 4],
    /// Out: the flight cheat's input, 0 none.
    pub flight: u64,
    /// Out: the free camera's sticks, 0 none.
    pub camera: u64,
    /// Out: the free camera's height, -1 to 1.
    pub camera_height: i32,
    /// Out: 1 while a screen of the game's own menus is up, whose sticks are its own.
    pub own_menu: u8,
    /// The right stick as the gamepads gave it, 0 where they gave none.
    pub pads_right: [i32; 2],
    /// The game's buttons the gamepads press, before the Toggles.
    pub pads: u64,
    /// The left stick as the gamepads gave it.
    pub pads_left: [i32; 2],
    /// The game's buttons everything else presses (the keys, the mouse, a script), before the Toggles.
    pub rest: u64,
    /// The sticks as everything else tilts them.
    pub rest_stick: [i32; 4],
    /// The pull of the trigger on ZR, 0 to 1000.
    pub zr_pull: i32,
    /// 1: ZR fell with what held it, not by the player.
    pub zr_lost: u8,
    /// 1: the Insert menu or a mod's window has the input.
    pub menu_open: u8,
    /// 1: one of the game's windows is in front.
    pub front: u8,
    /// 1: the player's devices do not reach the game.
    pub away: u8,
    /// 1: a script or the control bridge alone plays this read.
    pub script: u8,
    /// 1: Plus or Minus went down.
    pub pause: u8,
    /// 1: the Sprint row is on.
    pub sprint: u8,
    /// 1: Sprint's Toggle is on.
    pub sprint_toggle: u8,
    /// 1: Sprint's control is held.
    pub sprint_down: u8,
    /// 1: by the left stick's press alone.
    pub sprint_l3: u8,
    /// Moves on when Sprint's control is reset.
    pub sprint_resets: u32,
}

/// The settings by key, for a game's rules.
const ROWS: Rows = Rows {
    get: |key| crate::menu::get(key).unwrap_or(0),
    set: |key, value| {
        crate::menu::set(key, value);
    },
    held: |key| crate::menu::keybind(key).is_some_and(|(key, pad)| keybind_held(key.as_deref(), pad.as_deref())),
};

/// Whether a keybind's key or its controller's chord is down, for the game.
fn keybind_held(key: Option<&str>, pad: Option<&str>) -> bool {
    key.and_then(host_sys::input::key_down) == Some(true)
        || !host_sys::input::pads_taken()
            && pad
                .and_then(|p| binds::chord::parse(p, host_sys::bindings::faces()))
                .is_some_and(|c| !c.is_empty() && c.held(host_sys::devices::pad_raw()))
}

/// The running game's own rules for the controller (`games/<id>/src`, `GameCode::pad`), at each read the game makes of it;
/// null in place of a read where a replay gives the game its own. A game with none gets the read as it is. The thread that
/// reads, one at a time.
///
/// # Safety
///
/// `pad` is null or a record of the caller's alone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_pad(pad: *mut GamePad) {
    // SAFETY: the caller's contract.
    let Some(pad) = (unsafe { pad.as_mut() }) else { return game_code::pad(None, ROWS) };
    let mut read = PadRead {
        buttons: pad.buttons,
        stick: pad.stick,
        pads_right: pad.pads_right,
        pads: pad.pads,
        pads_left: pad.pads_left,
        rest: pad.rest,
        rest_stick: pad.rest_stick,
        zr_pull: pad.zr_pull,
        zr_lost: pad.zr_lost != 0,
        menu_open: pad.menu_open != 0,
        front: pad.front != 0,
        away: pad.away != 0,
        script: pad.script != 0,
        pause: pad.pause != 0,
        sprint: pad.sprint != 0,
        sprint_toggle: pad.sprint_toggle != 0,
        sprint_down: pad.sprint_down != 0,
        sprint_l3: pad.sprint_l3 != 0,
        sprint_resets: pad.sprint_resets,
        ..PadRead::default()
    };
    game_code::pad(Some(&mut read), ROWS);
    (pad.buttons, pad.stick) = (read.buttons, read.stick);
    (pad.flight, pad.camera, pad.camera_height) = (read.flight, read.camera, read.camera_height);
}

/// The rows of the controls that play a button of the game's themselves while it waits for just those buttons: `n` of them,
/// each row's number and its button's (`binds::NAMES`' places).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GameRowPlay {
    /// How many.
    pub n: c_int,
    /// The rows.
    pub row: [u8; 8],
    /// The button each plays.
    pub button: [u8; 8],
}

fn row_play() -> &'static GameRowPlay {
    static ROWS: OnceLock<GameRowPlay> = OnceLock::new();
    ROWS.get_or_init(|| {
        let mut out = GameRowPlay::default();
        let of = |name: &str| binds::NAMES.iter().position(|n| *n == name).and_then(|i| u8::try_from(i).ok());
        let rows = game_code::row_play().map_or(&[][..], |r| r.rows);
        let rows = rows.iter().filter_map(|&(row, button)| Some((of(row)?, of(button)?)));
        for (i, (row, button)) in rows.take(out.row.len()).enumerate() {
            (out.row[i], out.button[i]) = (row, button);
            out.n += 1;
        }
        out
    })
}

/// The same for a player after the first (`player` 1 to 7), of whose controller the game's own rules see the buttons and the
/// sticks (`GameCode::pad_of`).
///
/// # Safety
///
/// `buttons` and `stick` (left x and y, right x and y) are the caller's alone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_pad_of(player: c_int, buttons: *mut u64, stick: *mut [i32; 4]) {
    // SAFETY: the caller's contract.
    if let (Ok(player), Some(buttons), Some(stick)) =
        (usize::try_from(player), unsafe { buttons.as_mut() }, unsafe { stick.as_mut() })
    {
        game_code::pad_of(player, buttons, stick);
    }
}

/// The running game's [`GameRowPlay`]; none without its own. Any thread.
///
/// # Safety
///
/// `out` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_row_play(out: *mut GameRowPlay) {
    // SAFETY: the caller's contract.
    if let Some(out) = unsafe { out.as_mut() } {
        *out = *row_play();
    }
}

/// 1 while the game waits for the buttons of [`game_row_play`]'s rows. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_row_wait() -> c_int {
    c_int::from(game_code::row_play().is_some_and(|r| (r.waits)()))
}

/// As [`game_row_wait`], asked once at each read of the controller: a wait the game left behind is over by it. The input
/// thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_row_wait_poll() -> c_int {
    c_int::from(game_code::row_play().is_some_and(|r| (r.poll)()))
}

/// One read of the controller: the buttons of [`game_row_play`]'s rows held in the word the game reads, and whether the
/// game listens on the microphone now. The input thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_row_read(held: u64, mic: c_int) {
    if let Some(r) = game_code::row_play() {
        (r.read)(held, mic != 0);
    }
}

/// Check a keyboard chord before the host translates Space to its ordinary controller binding.
#[unsafe(no_mangle)]
pub extern "C" fn game_pause_page_interactive() -> c_int {
    c_int::from(game_core::menus::pause_pages::active_visit().is_some())
}

/// The native buttons and whether the pause body owns the left stick for this read.
#[repr(C)]
pub struct GameMenuInput {
    buttons: u64,
    consume_left: c_int,
}

/// On the input thread, cancel pending wheel turns when a panel closes and route pause controls to
/// the active page. A playback cancellation can precede this pad, follow it, or both.
/// The stick direction uses the corresponding D-pad bit without changing the native button word.
#[unsafe(no_mangle)]
pub extern "C" fn game_menu_input(
    buttons: u64,
    playback: c_int,
    pause_cancel: c_int,
    left: u64,
    reorder: c_int,
) -> GameMenuInput {
    game_core::menus::buttons(buttons);
    let (buttons, consumed) = game_core::menus::pause_pages::filter_buttons(
        buttons,
        playback != 0,
        pause_cancel,
        left,
        reorder != 0,
        crate::menu_input::has_ui_ticks(),
    );
    let buttons = sysmod_save_slots::newsave::route_buttons(buttons, left);
    GameMenuInput { buttons, consume_left: c_int::from(consumed) }
}

// ---- the frame (host/nn_vi.c, host/hos_thread.c) ----

/// The host's `GetSystemTick` was called (`host/hos_thread.c`), returning to `lr` with `x19` as the caller left it:
/// the game side finds its graphics module at that module's frame-end clock read, for the real-time step. Any game
/// thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_clock_read(lr: u64, x19: u64) {
    game_core::video::clock_read(lr, x19);
}

/// The one return address [`game_clock_read`] looks for: the host compares it inline (once read), and calls only there.
#[unsafe(no_mangle)]
pub extern "C" fn game_clock_read_lr() -> u64 {
    game_core::video::CLOCK_READ_LR
}

/// When a movie player last updated, on the host's clock in nanoseconds (0: none yet): the host's movie pacing
/// (`host/nn_vi.c`'s `fps_refresh`) counts a movie as playing for a quarter second after it. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_movie_seen_ns() -> i64 {
    game_core::video::movie_seen_ns().unwrap_or(0)
}

/// Whether a menu of the game's is up, 1 or 0: the title screen or the file select ([`game_core::menus::title_up`]),
/// the pause menu or the game over screen ([`game_core::pause::MENU_TYPES`]). The host runs and presents the pause menu
/// and game over at the cap, 60 at least, the display's refresh at most (`host/nn_vi.c`'s `fps_refresh`). Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_menu_up() -> i32 {
    let paused = game_core::pause::types().is_some_and(|held| held & game_core::pause::MENU_TYPES != 0);
    i32::from(paused || game_core::menus::title_up())
}

/// Whether the title screen or the file select is up, 1 or 0 ([`game_core::menus::title_up`]): a movie plays behind it,
/// so the host presents it at 60 a second under any cap (`host/nn_vi.c`'s `fps_refresh`). Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_title_up() -> i32 {
    i32::from(game_core::menus::title_up())
}

/// Whether a loading screen is up, 1 or 0: a map loads ([`game_core::session::loading`]) and the title screen is not up,
/// on which the game's flag stays set. The host presents a loading screen at 60 a second at most (`host/nn_vi.c`'s
/// `present_period`). Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_loading() -> i32 {
    i32::from(game_core::session::loading() && !game_core::menus::title_up())
}

/// The fast-forward multiplier the host wants this frame, in percent: 100 when the Fast-forward trigger is off or not
/// held, else the Fast-forward speed setting (150 to 400). The host calls it once per present, just before
/// `game_presented`, so the real-time step that frame reads the new speed (`game_core::video::set_fast_forward_percent`).
/// The present's thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_set_fast_forward(percent: i32) {
    game_core::video::set_fast_forward_percent(percent);
}

/// The game presented a frame, at `now_ns` on the host's clock, the host pacing at `cap` frames a second (after its
/// own `fps_refresh`): the real-time step's game part (`realtime_step`: the Camera and Game speed rows read, the
/// limiter, the engine's rate and the frame's seconds). The present's thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_presented(now_ns: i64, cap: u32) {
    game_code::presented(now_ns, cap);
    game_core::video::presented(now_ns, cap);
    // (a map load that does not end, told in the log)
    game_core::load_watch::presented(now_ns);
    // (HOS_TEST_ALLOC_REFUSE's Rust allocation at the 600th present: one atomic add when the switch is off)
    host_sys::alloc::refuse_test();
}

// ---- the input movie (host/input_movie.c) ----

/// The settings an input movie may name by their old `HOS_OPT_*` number: the number to the setting's key, from the
/// native system mods' declarations.
fn legacy_keys() -> &'static BTreeMap<u16, String> {
    static KEYS: OnceLock<BTreeMap<u16, String>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let mut m = BTreeMap::new();
        for man in crate::registry::NATIVE_MODS.iter().map(api::mods::NativeMod::manifest) {
            for d in man.settings.iter() {
                if let Some(n) = d.legacy_id {
                    m.insert(n, d.key.to_string());
                }
            }
        }
        m
    })
}

/// The Debug knob an input movie names by its old number (host/input_movie.c's `MOVIE_OPTION_IDS`), `None` for
/// another.
fn movie_knob(legacy_id: c_int) -> Option<Knob> {
    use sysmod_cheats::settings::legacy;
    match u16::try_from(legacy_id).ok()? {
        legacy::HEARTS => Some(Knob::Hearts),
        legacy::FLIGHT => Some(Knob::Flight),
        legacy::CAMERA => Some(Knob::Camera),
        legacy::SPEED => Some(Knob::Speed),
        _ => None,
    }
}

/// A Debug knob's value as the old renderer answered its number (`menu_heart_protection`, `menu_player_flight`,
/// `menu_free_camera`, `menu_link_speed`): a replay's while it holds it, else the game's now. Damage taken's 55 is no
/// knob since its mod is TypeScript (no `legacyId` of a native mod either): the clean break's movies set it by key.
fn knob_value(knob: Knob) -> c_int {
    if let Some(v) = movie::get(knob) {
        return v;
    }
    let tools = debug::tools_on();
    match knob {
        Knob::Hearts => c_int::from(debug::hearts_protected()),
        Knob::Flight if tools => c_int::from(debug::flight()),
        Knob::Flight => -1,
        Knob::Camera => c_int::from(debug::free_camera()),
        Knob::Speed => debug::speed_percent(),
    }
}

/// A setting's value now by its old number (`HOS_OPT_*`), for an input movie's recording of it: 1 with `*value`, 0 no
/// such setting. The Debug rows a movie holds are answered as the old renderer answered them ([`knob_value`]), so an
/// old recording and a new one hold the same values; another as `game_setting_get` reads it.
///
/// # Safety
///
/// `value` null or writable for one `int`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_movie_setting_value(legacy_id: c_int, value: *mut c_int) -> c_int {
    let v = if let Some(knob) = movie_knob(legacy_id) {
        knob_value(knob)
    } else {
        let Some(key) = u16::try_from(legacy_id).ok().and_then(|n| legacy_keys().get(&n)) else { return 0 };
        let Some(v) = crate::menu::get(key) else { return 0 };
        v
    };
    if !value.is_null() {
        // SAFETY: the caller's contract: one int.
        unsafe { *value = v };
    }
    1
}

/// A setting a movie recorded by its old number (`HOS_OPT_*`): 1 set, 0 no such setting. The Debug rows it holds
/// are given to the game as the knobs' values for the rest of the run (`game_core::debug::movie`), over the rows, without
/// touching the player's settings or asking for the replaying run's Debug tools, as the old replay answered them;
/// another is set by key as the menu sets it (at the next acquire phase).
#[unsafe(no_mangle)]
pub extern "C" fn game_movie_setting(legacy_id: c_int, value: c_int) -> c_int {
    // (the old option 34 is the Cheats mod's command, not a setting)
    if u16::try_from(legacy_id).ok().and_then(sysmod_cheats::command::by_legacy_id).is_some() {
        return crate::cheats::run_action(value);
    }
    if let Some(knob) = movie_knob(legacy_id) {
        movie::set(knob, Some(value));
        return 1;
    }
    let Some(key) = u16::try_from(legacy_id).ok().and_then(|n| legacy_keys().get(&n)) else { return 0 };
    c_int::from(crate::menu::set(key, value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::debug;

    /// The default game's note rows by the numbers of `gpu/vk/vk_api.h` (`HOS_KEY_OC_NOTE_L` on, `HOS_SW_*`), each named row
    /// among them: one with a name `binds` has not would be left out.
    #[test]
    fn the_rows_that_play_a_button_are_the_packages() {
        let mut rows = GameRowPlay::default();
        // SAFETY: test: a local record.
        unsafe { game_row_play(&raw mut rows) };
        assert_eq!(rows.n, 5);
        assert_eq!(rows.row[..5], [24, 25, 26, 27, 28]);
        assert_eq!(rows.button[..5], [6, 7, 0, 3, 2], "L, R, A, Y, X");
        assert_eq!(game_code::row_play().unwrap().rows.len(), 5);
        // SAFETY: null is taken for nothing to write.
        unsafe { game_row_play(core::ptr::null_mut()) };
    }

    fn value(legacy_id: c_int) -> Option<c_int> {
        let mut v = 0;
        // SAFETY: test: a local int.
        (unsafe { game_movie_setting_value(legacy_id, &raw mut v) } == 1).then_some(v)
    }

    /// An input movie names the Debug rows by their old numbers with the values the old renderer answered for them
    /// (host/input_movie.c's MOVIE_OPTION_IDS): 36 Link's speed in percent, 32 and 33 -1 while untouched or the tools
    /// off. A replay holds them for the run, whatever the replaying run's rows and Debug tools; a recording takes
    /// them as the game has them. (One test: the knobs are the process's.)
    #[test]
    fn an_old_movies_debug_rows_are_its_values_for_the_run() {
        debug::set_tools_on(false);
        debug::set_heart_protection(false);
        debug::set_flight(false);
        debug::set_free_camera(false);
        debug::set_speed_percent(100);
        // (every recording's first frame has the five: 55, Damage taken's, is refused now)
        assert_eq!(game_movie_setting(36, 100), 1);
        assert_eq!(debug::speed_percent(), 100, "36 is a percent: 100 is Link's own speed, not the 3x choice");
        assert_eq!(game_movie_setting(32, -1), 1);
        assert!(!debug::hearts_protected(), "-1: heart protection untouched, the run's own");
        assert_eq!(game_movie_setting(33, -1), 1);
        assert!(!debug::flight(), "-1: the tools were off, no flight");
        assert_eq!(game_movie_setting(35, 0), 1);
        assert_eq!(game_movie_setting(55, 1), 0, "Damage taken's old number: no setting since its mod is TypeScript");
        // (and later frames' changes, the replaying run's tools still off)
        assert_eq!(game_movie_setting(36, 200), 1);
        assert_eq!(debug::speed_percent(), 200);
        assert_eq!(game_movie_setting(33, 1), 1);
        assert!(debug::flight());
        assert_eq!(game_movie_setting(35, 1), 1);
        assert!(debug::free_camera());
        assert_eq!(game_movie_setting(32, 1), 1);
        assert!(debug::hearts_protected());
        // (what a recording of this run takes: the same values back, so the replay's own recording matches it)
        assert_eq!([32, 33, 35, 36, 55].map(value), [Some(1), Some(1), Some(1), Some(200), None]);
        assert_eq!(game_movie_setting(33, -1), 1);
        assert_eq!(value(33), Some(-1), "flight off as the old renderer answered it with the tools off");
        movie::clear();
        assert_eq!(value(36), Some(100), "the replay gone: the row's again");
    }
}
