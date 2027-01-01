//! A save whose own map is gone, given to the game with another place in it ([`api::save_place`]): what the host's file
//! system (`host/nn_fs.c`) asks as it opens a slot's `progress.sav` to read it. The save is changed in memory, so nothing of
//! it depends on what can be written on this PC.

use core::ffi::{c_char, c_int};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use api::save_place::{STARTS, open};
use api::storage::SlotData;

/// What the mods' storage keeps beside each slot, set as the API's services are made.
static KEPT: Mutex<Option<SlotData>> = Mutex::new(None);

/// Sets where a slot's kept place is read.
pub fn set(data: SlotData) {
    *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = Some(data);
}

/// The slot a save file's path is of: its folder's name, `slot_07`.
fn slot_of(path: &Path) -> Option<i32> {
    path.parent()?.file_name()?.to_str()?.strip_prefix("slot_")?.parse().ok()
}

/// The save to read instead of `save`, which is at `path`; `None` to read it as it is.
fn returned(path: &Path, save: &[u8]) -> Option<Vec<u8>> {
    let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner).clone()?;
    let slot = slot_of(path)?;
    let starts = || crate::reader::own_file(STARTS);
    open(&kept, slot, save, crate::reader::map_there, starts).unwrap_or_else(|why| {
        host_sys::log::warn(&format!("saves: slot {slot}: {why}. It does not load into play"));
        None
    })
}

/// A slot's `progress.sav` is read from `path`, its bytes in `save`: 1 when the map it was made in is a mod's and is not
/// there, `save` then starting at a place of the game's own. 0: left as it is. The file is never changed.
///
/// # Safety
///
/// `path` must point to a NUL-terminated path for the duration of this call, or be null. `save` must be readable and
/// writable for `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_save_return(path: *const c_char, save: *mut u8, size: usize) -> c_int {
    if path.is_null() || save.is_null() {
        return 0;
    }
    // SAFETY: The caller supplies a NUL-terminated path and the null case returned above.
    let path = unsafe { core::ffi::CStr::from_ptr(path) }.to_string_lossy();
    // SAFETY: the caller's buffer, readable and writable for size bytes, and its alone for this call.
    let save = unsafe { core::slice::from_raw_parts_mut(save, size) };
    // (the host's paths may hold Windows' separators on Linux too)
    match returned(Path::new(&path.replace('\\', "/")), save) {
        Some(made) if made.len() == save.len() => {
            save.copy_from_slice(&made);
            1
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saves_slot_is_its_folders() {
        assert_eq!(slot_of(Path::new("/s/save/0000/slot_07/progress.sav")), Some(7));
        assert_eq!(slot_of(Path::new("/s/save/0000/other/progress.sav")), None);
        assert_eq!(slot_of(Path::new("progress.sav")), None);
    }
}
