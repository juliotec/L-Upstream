//! The host's reads for a pad's own features: what a DualSense's R2 stands for and its light bar's colour
//! (host/pad_sdl.c's poll).

use core::ffi::c_int;
use std::sync::{Mutex, PoisonError};

/// `game_pad_light(rgb)`: 0 when Link's life is not known, else 1 with the light bar's colour in `rgb`'s three bytes.
///
/// # Safety
/// `rgb` is null or three bytes, writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_pad_light(rgb: *mut u8) -> c_int {
    static BAR: Mutex<game_core::pad_light::Bar> = Mutex::new(game_core::pad_light::Bar::new());
    if rgb.is_null() {
        return 0;
    }
    let Some(life) = game_core::player::read().life else { return 0 };
    let colour = BAR.lock().unwrap_or_else(PoisonError::into_inner).colour(life, host_sys::time::now_ns());
    // SAFETY: the caller's contract.
    unsafe { std::ptr::copy_nonoverlapping(colour.as_ptr(), rgb, 3) };
    1
}

/// `game_trigger_state(item, ammo, hits)`: 0 when both triggers are to be let go (no Link in play: a load, the title screen;
/// the pause menu or a panel page; or a wait for the ocarina's notes); else 1, with RenHDrum's `RENHDRUM_ITEM_*` of what Link holds on ZR in
/// `item` and its ammunition in `ammo` (-1: it has none, or it was not read). `hits` is set, when 1, to how many times
/// Link has been hit in play so far. Any thread.
///
/// # Safety
/// `item`, `ammo` and `hits` are each null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_trigger_state(item: *mut c_int, ammo: *mut c_int, hits: *mut c_int) -> c_int {
    static HITS: Mutex<game_core::triggers::Hits> = Mutex::new(game_core::triggers::Hits::new());
    let mut seen = HITS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(aim) = game_core::triggers::read() else {
        // (a menu keeps the life he had; no Link at all forgets it)
        if game_core::player::actor().is_none() {
            seen.note(None);
        }
        return 0;
    };
    let count = seen.note(game_core::player::read().life);
    // SAFETY: the caller's contract.
    unsafe {
        if let Some(item) = item.as_mut() {
            *item = aim.item as c_int;
        }
        if let Some(ammo) = ammo.as_mut() {
            *ammo = aim.ammo.and_then(|n| c_int::try_from(n).ok()).filter(|n| *n >= 0).unwrap_or(-1);
        }
        if let Some(hits) = hits.as_mut() {
            *hits = c_int::try_from(count & 0x7fff_ffff).unwrap_or(0);
        }
    }
    1
}
