//! The controls' bindings, the game's (`binds::Table`, kept by [`DocOptions`] beside the settings file's lines): the
//! `game.h` entries through which the host reads them and the menu changes them. Every change is written to the
//! file's `pad_`, `key_`, `with_` and `long_` lines where it is made. With a slot's rule (Hold and button combos) the
//! host hands each read's inputs to `game_binds_press`, which keeps the presses (`binds::press`).

use core::ffi::c_int;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use binds::Set;
use binds::press::{Mode, Press};

use crate::settings_now::DocOptions;

/// Moves on when the copy the host takes changes (never 0, the host's "none taken yet").
static GENERATION: AtomicU32 = AtomicU32::new(1);
/// The copy the host takes: the bindings with Sprint's row and Toggle as they were published with them.
static PUBLISHED: Mutex<Option<GameBinds>> = Mutex::new(None);
/// Moved on when Sprint's control is reset: a toggled sprint ends.
static SPRINT_RESETS: AtomicU32 = AtomicU32::new(0);
/// The keyboard the default keys are laid out for (`binds::KEYBOARDS`), for the Insert menu's keys.
static KEYBOARD: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
thread_local! {
    /// (a test's own: the tests run side by side, each document laying its keys out)
    static TEST_KEYBOARD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The keyboard the bindings were laid out for: set as they change.
pub(crate) fn set_keyboard(keyboard: usize) {
    #[cfg(test)]
    TEST_KEYBOARD.set(keyboard);
    KEYBOARD.store(keyboard, Ordering::Relaxed);
}

/// The keyboard the default keys are laid out for (`binds::KEYBOARDS`). Any thread.
pub(crate) fn keyboard() -> usize {
    #[cfg(test)]
    {
        TEST_KEYBOARD.get()
    }
    #[cfg(not(test))]
    {
        KEYBOARD.load(Ordering::Relaxed)
    }
}

/// The bindings, Sprint's row and its Toggle made the host's copy, together.
pub(crate) fn publish(slots: binds::Slots, sprint: bool, sprint_toggle: bool) {
    game_core::in_play::set_faces([false, true].map(|keys| slots.act_faces(keys)));
    game_core::in_play::set_inputs([false, true].map(|keys| slots.act_inputs(keys)));
    let next = GameBinds {
        pad: slots.pad,
        key: slots.key,
        pad_with: slots.pad_with,
        key_with: slots.key_with,
        long: slots.long,
        ruled: u8::from(slots.ruled()),
        sprint_resets: SPRINT_RESETS.load(Ordering::Acquire),
        sprint: u8::from(sprint),
        sprint_toggle: u8::from(sprint_toggle),
    };
    let mut held = PUBLISHED.lock().unwrap_or_else(PoisonError::into_inner);
    if *held != Some(next) {
        // (the log says when the controller's reads start or stop going through the rules)
        if held.map_or(0, |h| h.ruled) != next.ruled {
            host_sys::log::info(if next.ruled != 0 {
                "game: Hold and button combos on: a binding has a rule"
            } else {
                "game: Hold and button combos off: no binding has a rule"
            });
        }
        *held = Some(next);
        // (never 0, also past the last)
        if GENERATION.fetch_add(1, Ordering::AcqRel) == u32::MAX {
            GENERATION.fetch_add(1, Ordering::AcqRel);
        }
    }
}

/// The bindings as the host copies them: each control's gamepad inputs (`HOS_PAD_*`, -1 none) and keys (Windows key
/// codes, 0 none), by control (`HOS_SW_*`, then `HOS_KEY_*`), with Sprint's row and Toggle.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameBinds {
    /// The gamepad's inputs.
    pub pad: [[i8; 2]; 38],
    /// The keys.
    pub key: [[u8; 2]; 38],
    /// Each slot's modifier, the gamepad's: an input held first, -1 none (Hold and button combos).
    pub pad_with: [[i8; 2]; 38],
    /// The keys': a key held first, 0 none.
    pub key_with: [[u8; 2]; 38],
    /// Each control's Hold slots: bits 0 and 1 the gamepad's, 2 and 3 the keys'.
    pub long: [u8; 38],
    /// 1 when any slot has a modifier or Hold: the host's reads go through `game_binds_press`.
    pub ruled: u8,
    /// Moves on when Sprint's control is reset.
    pub sprint_resets: u32,
    /// The Sprint row: 1 on.
    pub sprint: u8,
    /// Sprint's Toggle: 1 on.
    pub sprint_toggle: u8,
}

// (host-sys keeps a copy of this struct, `host_sys::ffi::GameBinds`, for its own `game_binds_read`: the two the same,
// field by field, or the game writes past the end of host-sys's)
const _: () = {
    use core::mem::{offset_of, size_of};
    type Copy = host_sys::ffi::GameBinds;
    assert!(size_of::<GameBinds>() == size_of::<Copy>());
    assert!(offset_of!(GameBinds, pad) == offset_of!(Copy, pad) && offset_of!(GameBinds, key) == offset_of!(Copy, key));
    assert!(offset_of!(GameBinds, pad_with) == offset_of!(Copy, pad_with));
    assert!(offset_of!(GameBinds, key_with) == offset_of!(Copy, key_with));
    assert!(
        offset_of!(GameBinds, long) == offset_of!(Copy, long)
            && offset_of!(GameBinds, ruled) == offset_of!(Copy, ruled)
    );
    assert!(offset_of!(GameBinds, sprint_resets) == offset_of!(Copy, sprint_resets));
    assert!(offset_of!(GameBinds, sprint) == offset_of!(Copy, sprint));
    assert!(offset_of!(GameBinds, sprint_toggle) == offset_of!(Copy, sprint_toggle));
};

/// Another player's control numbers past player 1's, for each player.
const PLAYER: usize = host_sys::bindings::PLAYER as usize;

fn doc() -> std::sync::Arc<DocOptions> {
    crate::options::early_doc()
}

/// A control's host number as the player it is of, from 0, and the control: another player's is [`PLAYER`] more for each
/// player before them.
fn control(button: c_int) -> Option<(usize, usize)> {
    let button = usize::try_from(button).ok()?;
    let of = (button / PLAYER, button % PLAYER);
    (of.1 < binds::N).then_some(of)
}

fn set_of(set: c_int) -> Option<Set> {
    match set {
        0 => Some(Set::Pad),
        1 => Some(Set::Key),
        _ => None,
    }
}

/// The automatic layout made the first controller's now, before the prompts' files are served: the game places the
/// action ring's buttons once, as it makes the ring, so a layout that comes with the first frame is too late for them.
/// A layout of the player's choice is left alone. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_binds_auto_layout() {
    doc().refresh_controller_layout();
}

/// Moves on when the bindings change: `game_binds_read` again. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_binds_generation() -> u32 {
    GENERATION.load(Ordering::Acquire)
}

/// The bindings now, copied into `out`. Any thread.
///
/// # Safety
///
/// `out` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_binds_read(out: *mut GameBinds) {
    // SAFETY: the caller's contract.
    let Some(out) = (unsafe { out.as_mut() }) else { return };
    let _opened = doc(); // (the first read may come before game_init: opening publishes)
    if let Some(copy) = *PUBLISHED.lock().unwrap_or_else(PoisonError::into_inner) {
        *out = copy;
    }
}

/// A control's slot (0 or 1): `set` 0 the gamepad's input (-1 none), 1 the key (0 none); `set` 2, Sprint's layout
/// moves (button and slot unused); set 3 asks for the Insert menu's face positions, with Back, Confirm and Compact in
/// ascending nibbles, bit 12 when a custom choice is active, and face + 1 in bits 13–15. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_binding(set: c_int, button: c_int, slot: c_int) -> c_int {
    if set == 2 {
        return c_int::try_from(doc().with_binds(binds::Table::sprint_auto)).unwrap_or(0);
    }
    if set == 3 {
        return crate::menu_input::face_positions();
    }
    let none = if set == 0 { -1 } else { 0 };
    let (Some(set), Some(button), Ok(slot)) = (set_of(set), control(button), usize::try_from(slot)) else {
        return none;
    };
    doc().with_player_binds(button.0, |t| t.binding(set, button.1, slot))
}

/// A control's slot set as an edit sets it (-1 or 0 clears it).
#[unsafe(no_mangle)]
pub extern "C" fn game_bind(set: c_int, button: c_int, slot: c_int, code: c_int) {
    let (Some(set), Some(button), Ok(slot)) = (set_of(set), control(button), usize::try_from(slot)) else { return };
    let _ = doc().change_binds(button.0, |t| t.set(set, button.1, slot, code));
}

/// A rebind that asks first (`binds::Table::rebind`): 1 when it bound, `conflicts` the controls that use the input.
///
/// # Safety
///
/// `conflicts` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_rebind_control(
    set: c_int,
    button: c_int,
    slot: c_int,
    code: c_int,
    approved: u64,
    conflicts: *mut u64,
) -> c_int {
    let mut out = (false, 0);
    if let (Some(set), Some(button), Ok(slot)) = (set_of(set), control(button), usize::try_from(slot)) {
        out = if approved & binds::REBIND_PROBE != 0 {
            doc().with_player_binds(button.0, |t| t.clone().rebind(set, button.1, slot, code, approved))
        } else {
            doc().change_binds(button.0, |t| t.rebind(set, button.1, slot, code, approved)).unwrap_or(out)
        };
    }
    // SAFETY: the caller's contract.
    if let Some(c) = unsafe { conflicts.as_mut() } {
        *c = out.1;
    }
    c_int::from(out.0)
}

/// Whether a control's inputs are its defaults, with Sprint as it is now.
#[unsafe(no_mangle)]
pub extern "C" fn game_binding_is_default(button: c_int) -> c_int {
    let Some(button) = control(button) else { return 1 };
    let d = doc();
    let sprint = d.sprint_on();
    let pc_layout = d.controller_defaults_use_pc(button.0);
    c_int::from(d.with_player_binds(button.0, |t| t.is_default(button.1, sprint, pc_layout)))
}

/// One control's inputs back to its defaults.
#[unsafe(no_mangle)]
pub extern "C" fn game_binding_reset(button: c_int) {
    let Some(button) = control(button) else { return };
    let d = doc();
    let sprint = d.sprint_on();
    if button == (0, binds::control::SPRINT) {
        SPRINT_RESETS.fetch_add(1, Ordering::AcqRel);
    }
    let pc_layout = d.controller_defaults_use_pc(button.0);
    let _ = d.change_binds(button.0, |t| t.reset(button.1, sprint, pc_layout));
}

/// A control's slot's rule (Hold and button combos): `set` 0 the gamepad's, 1 the keys'; `with` the modifier (-1
/// none for the gamepad, 0 for the keys), `long` 1 Hold. Player 1's alone: the host steps the rules for player 1's
/// inputs, and another player's controls (`GamePlayerControls`) carry none. Any thread.
///
/// # Safety
///
/// `with` and `long` are null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_binding_rule(set: c_int, button: c_int, slot: c_int, with: *mut c_int, long: *mut c_int) {
    let rule = match (set_of(set), control(button), usize::try_from(slot)) {
        (Some(set), Some((0, button)), Ok(slot)) => doc().with_binds(|t| t.rule(set, button, slot)),
        _ => binds::Rule::default(),
    };
    let none = if set == 0 { -1 } else { 0 };
    // SAFETY: the caller's contract.
    if let Some(w) = unsafe { with.as_mut() } {
        *w = rule.with.map_or(none, c_int::from);
    }
    // SAFETY: the caller's contract.
    if let Some(l) = unsafe { long.as_mut() } {
        *l = c_int::from(rule.long);
    }
}

/// A slot's input and rule set together as a rebind asks first (`binds::Table::rebind_combo`): `code` the input (-1 or
/// 0 none: the rule waits for one), `with` the modifier held first (-1 or 0 none), `long` 1 Hold, `approved` as
/// `game_rebind_control`'s. 1 when it changed, `conflicts` the controls with the same binding. Player 1's alone
/// (`game_binding_rule`): another player's is refused.
///
/// # Safety
///
/// `conflicts` is null or writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn game_rebind_rule(
    set: c_int,
    button: c_int,
    slot: c_int,
    code: c_int,
    with: c_int,
    long: c_int,
    approved: u64,
    conflicts: *mut u64,
) -> c_int {
    let mut out = (false, 0);
    if let (Some(set), Some((0, button)), Ok(slot)) = (set_of(set), control(button), usize::try_from(slot)) {
        let with = u8::try_from(with).ok().filter(|w| set == Set::Pad || *w != 0);
        let rule = binds::Rule { with, long: long != 0 };
        out = if approved & binds::REBIND_PROBE != 0 {
            doc().with_binds(|t| t.clone().rebind_combo(set, button, slot, code, rule, approved))
        } else {
            doc().change_binds(0, |t| t.rebind_combo(set, button, slot, code, rule, approved)).unwrap_or(out)
        };
    }
    // SAFETY: the caller's contract.
    if let Some(c) = unsafe { conflicts.as_mut() } {
        *c = out.1;
    }
    c_int::from(out.0)
}

/// The presses of the gamepad's inputs and of the keys, read by read.
static PRESSES: Mutex<Option<[Press; 2]>> = Mutex::new(None);

/// One read of the controllers through the rules (`binds::press`): `binds` the host's copy, `set` 0 the gamepad's inputs
/// (`HOS_PAD_*`), 1 the keys (Windows key codes); `held` the inputs down, 4 words of a bit each; `ticks` the game's clock
/// (1/60 s); `read` the host's count of its reads; `notes` 1 while the ocarina waits for a note; `away` 1 while the
/// Insert menu has the inputs. Returns the slots down, bit 2 × control + slot. The controller's thread.
///
/// # Safety
///
/// `binds` and `held` are null or readable (4 words).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_binds_press(
    binds: *const GameBinds,
    set: c_int,
    held: *const u64,
    ticks: i64,
    read: u32,
    notes: c_int,
    away: c_int,
) -> u64 {
    // SAFETY: the caller's contract.
    let (Some(b), Some(set)) = (unsafe { binds.as_ref() }, set_of(set)) else { return 0 };
    if held.is_null() {
        return 0;
    }
    // SAFETY: the caller's contract: four words.
    let held: [u64; 4] = unsafe { core::ptr::read_unaligned(held.cast::<[u64; 4]>()) };
    let slots = binds::Slots { pad: b.pad, key: b.key, pad_with: b.pad_with, key_with: b.key_with, long: b.long };
    let mode = if away != 0 {
        Mode::Away
    } else if notes != 0 {
        Mode::Notes
    } else {
        Mode::Play
    };
    let mut presses = PRESSES.lock().unwrap_or_else(PoisonError::into_inner);
    let both = presses.get_or_insert_with(|| [Press::new(Set::Pad), Press::new(Set::Key)]);
    both[usize::from(set == Set::Key)].step(&slots, &held, ticks, read, mode)
}
