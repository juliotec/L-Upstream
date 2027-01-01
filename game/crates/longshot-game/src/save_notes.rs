//! The game's save moments, told to the mods' storage ([`api::storage::StorageNotes`]): the save request from
//! game-core's save trace, and what the host's file system (`host/nn_fs.c`) saw the game do to the save slots.
//!
//! Without these the storage never heard a save: `storage.save` was never written, `storage.save.slot` stayed null,
//! and the undo journal never learnt of saves or loads.

use std::sync::{Mutex, PoisonError};

use api::storage::{Note, SaveWriteKind, StorageNotes, slot_of};

/// The storage's notes, set each time the API's services are made; before that the notes are dropped (no mod's store
/// is open yet, so none would be wanted).
static NOTES: Mutex<Option<StorageNotes>> = Mutex::new(None);

/// The host opened a saved game's progress file for reading.
pub const READ: i32 = 1;
/// The host created a slot folder.
pub const CREATED: i32 = 3;
/// The host removed a slot folder.
pub const DELETED: i32 = 4;
/// The host opened progress through a path that could belong to another slot.
pub const UNKNOWN_LOAD: i32 = 5;
/// The host opened the game's temporary save (its own file, in no slot) for writing.
pub const TEMPORARY_STARTED: i32 = 6;
/// The host wrote and closed the temporary save successfully.
pub const TEMPORARY_WRITTEN: i32 = 7;
/// The temporary save's writing failed or put nothing in it.
pub const TEMPORARY_DISCARDED: i32 = 8;
/// The host opened the temporary save for reading: Try Again after Ganondorf fell.
pub const TEMPORARY_READ: i32 = 9;

/// The host opened `progress.sav` for writing.
pub const GAME_SAVE_WRITE_STARTED: i32 = 1;
/// The host wrote and closed `progress.sav` successfully.
pub const GAME_SAVE_WRITE_STAGED: i32 = 2;
/// The host published matching progress and caption files.
pub const GAME_SAVE_WRITE_PUBLISHED: i32 = 3;
/// The host discarded a write or could no longer pair its files.
pub const GAME_SAVE_WRITE_DISCARDED: i32 = 4;

/// Sets where the notes go (when the services are made).
pub fn set(notes: StorageNotes) {
    *NOTES.lock().unwrap_or_else(PoisonError::into_inner) = Some(notes);
}

fn notes() -> Option<StorageNotes> {
    NOTES.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The game asked for a save. The writer may still decline it.
pub fn request() {
    let mount = host_sys::files::save_mount();
    if mount != 0
        && let Some(notes) = notes()
    {
        notes.note_on(Note::Request, mount);
    }
}

/// The power menu's request was withdrawn before the game wrote anything for it.
pub fn withdrawn() {
    if let Some(notes) = notes() {
        notes.note_on(Note::Withdrawn, host_sys::files::save_mount());
    }
}

fn slot_note(kind: i32, rel: &str) -> Option<Note> {
    match kind {
        READ => slot_of(rel, true).map(Note::Read),
        UNKNOWN_LOAD => slot_of(rel, true).map(|_| Note::UnknownLoad),
        CREATED => slot_of(rel, false).map(Note::Created),
        DELETED => slot_of(rel, false).map(Note::Deleted),
        TEMPORARY_STARTED => Some(Note::TemporaryStarted),
        TEMPORARY_WRITTEN => Some(Note::TemporaryWritten),
        TEMPORARY_DISCARDED => Some(Note::TemporaryDiscarded),
        TEMPORARY_READ => Some(Note::TemporaryRead),
        _ => None,
    }
}

/// Record a writable mount in the same order as the writes that cross a change of account.
///
/// # Safety
///
/// `uid` is null or a NUL-terminated account identifier valid until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_save_mount(mount: u64, uid: *const core::ffi::c_char) {
    game_core::save_now::mount_changed();
    if let Some(notes) = notes() {
        // SAFETY: The host keeps uid valid through this call.
        notes.mounted(mount, unsafe { account_id(uid) });
    }
}

unsafe fn account_id(uid: *const core::ffi::c_char) -> Option<u128> {
    if uid.is_null() {
        return None;
    }
    // SAFETY: Both host callbacks supply a NUL-terminated identifier for this call.
    let bytes = unsafe { core::ffi::CStr::from_ptr(uid) }.to_bytes();
    std::str::from_utf8(bytes)
        .ok()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u128::from_str_radix(s, 16).ok())
}

/// Remove mod data for a deleted slot on an inactive account.
///
/// # Safety
///
/// `uid` is null or a NUL-terminated account identifier valid until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_save_slot_deleted(uid: *const core::ffi::c_char, slot: core::ffi::c_int, mount: u64) {
    // SAFETY: The host keeps uid valid through this call.
    if let Some(uid) = unsafe { account_id(uid) }
        && let Some(notes) = notes()
    {
        notes.note_on(Note::AccountDeleted(uid, slot), mount);
    }
}

/// Record the opening name and the active generation that can supply its snapshot, or zero if unrelated.
#[unsafe(no_mangle)]
pub extern "C" fn game_save_write_started(
    write: u64,
    slot: core::ffi::c_int,
    mount: u64,
    at_ns: i64,
    active_mount: u64,
) {
    if let Some(notes) = notes() {
        notes.write_started(write, slot, mount, at_ns, active_mount);
    }
    trace_write("started", write, slot);
}

/// The host is about to open a slot's `progress.sav` to read it: the game's repairs of a save are made first.
///
/// # Safety
///
/// `path` must point to a NUL-terminated path for the duration of this call, or be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_save_repair(path: *const core::ffi::c_char) {
    if path.is_null() {
        return;
    }
    // SAFETY: The caller supplies a NUL-terminated path and the null case returned above.
    if let Ok(path) = unsafe { core::ffi::CStr::from_ptr(path) }.to_str() {
        // (the host's paths may hold Windows' separators on Linux too)
        game_code::save_read(std::path::Path::new(&path.replace('\\', "/")));
    }
}

/// Queue a load, a directory change or a moment of the temporary save on its original mount. Writes of a slot take the
/// identified path below.
///
/// # Safety
///
/// `rel` must point to a NUL-terminated path for the duration of this call, or be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game_save_note(kind: core::ffi::c_int, rel: *const core::ffi::c_char, mount: u64) {
    if rel.is_null() || mount == 0 {
        return;
    }
    // SAFETY: The caller supplies a NUL-terminated path and the null case returned above.
    let rel = unsafe { core::ffi::CStr::from_ptr(rel) }.to_string_lossy();
    let Some(note) = slot_note(kind, &rel) else { return };
    // (a save read: the Cheats page's actions still waiting were asked of the save before)
    if note.is_load() {
        game_core::debug::save_read();
    }
    if let Some(notes) = notes() {
        notes.note_on(note, mount);
    }
}

/// Queue an identified write. The host clock records the phase even if the next frame is late.
#[unsafe(no_mangle)]
pub extern "C" fn game_save_write_note(
    kind: core::ffi::c_int,
    write: u64,
    slot: core::ffi::c_int,
    mount: u64,
    at_ns: i64,
) {
    let (kind, phase) = match kind {
        GAME_SAVE_WRITE_STARTED => (SaveWriteKind::Started, "started"),
        GAME_SAVE_WRITE_STAGED => (SaveWriteKind::Staged, "staged"),
        GAME_SAVE_WRITE_PUBLISHED => (SaveWriteKind::Published, "published"),
        GAME_SAVE_WRITE_DISCARDED => (SaveWriteKind::Discarded, "discarded"),
        _ => return,
    };
    if let Some(notes) = notes() {
        notes.host_write(kind, write, slot, mount, at_ns);
    }
    trace_write(phase, write, slot);
}

fn trace_write(phase: &str, write: u64, slot: i32) {
    if game_core::session::trace_saves() {
        host_sys::log::info(&format!("save write: phase={phase} write={write} slot={slot}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that set [`NOTES`], one at a time.
    static SETS_NOTES: Mutex<()> = Mutex::new(());

    #[test]
    fn host_write_phases_reach_storage_without_a_request_or_frame() {
        use std::sync::Arc;

        use SaveWriteKind::{Discarded, Published, Staged, Started};
        use api::disk::MemDisk;
        use api::storage::{SaveWriteCursor, Storage, StorageConfig};

        let _alone = SETS_NOTES.lock().unwrap_or_else(PoisonError::into_inner);
        let storage = Storage::new(StorageConfig {
            disk: Arc::new(MemDisk::new()),
            root: "/u/modstore".into(),
            title: None,
            save_root: None,
            save_profile: None,
            mods_list: None,
            save_user: Box::new(|| Some("0001".into())),
        });
        let notes = storage.notes();
        let previous = NOTES.lock().unwrap().replace(notes.clone());
        let older = u64::from(u32::MAX) + 1;
        let newer = older + 1;
        game_save_write_started(older, 98, 42, 73, 0);
        game_save_write_note(GAME_SAVE_WRITE_DISCARDED, older, 98, 42, 73);
        game_save_write_started(newer, 98, 42, 73, 43);
        game_save_write_note(GAME_SAVE_WRITE_STAGED, newer, 98, 42, 73);
        game_save_write_note(GAME_SAVE_WRITE_PUBLISHED, newer, 98, 42, 73);
        storage.flush_handle().flush(1_000_000_000, None);
        *NOTES.lock().unwrap() = previous;

        let mut cursor = SaveWriteCursor::default();
        let got = notes.save_write_events(&mut cursor);
        assert!(!notes.watching());
        assert_eq!(got.missed, 0);
        assert!(got.events.iter().all(|event| event.mount == 42 && event.at_ns == 73));
        assert_eq!(
            got.events.iter().map(|e| (e.kind, e.write, e.slot)).collect::<Vec<_>>(),
            [
                (Started, older, 98),
                (Discarded, older, 98),
                (Started, newer, 98),
                (Staged, newer, 98),
                (Published, newer, 98)
            ]
        );
        assert!(notes.save_write_events(&mut cursor).events.is_empty());
    }

    /// Every load reads the save's progress file, one from the pause menu too (which `save.load` does not see).
    #[test]
    fn a_save_read_drops_the_cheats_actions_still_waiting() {
        use game_core::debug::{clear_queued_actions, queue_action, queued_actions};

        let _alone = SETS_NOTES.lock().unwrap_or_else(PoisonError::into_inner);
        let note = |kind, rel: &std::ffi::CStr| {
            clear_queued_actions();
            queue_action(118);
            // SAFETY: rel is a NUL-terminated string that outlives the call.
            unsafe { game_save_note(kind, rel.as_ptr(), 1) };
            queued_actions()
        };
        assert_eq!(note(READ, c"slot_02/progress.sav"), 0, "a load");
        assert_eq!(note(UNKNOWN_LOAD, c"slot_02/progress.sav"), 0, "a load whose slot is not known");
        assert_eq!(note(TEMPORARY_READ, c"TemporaryGame.sav"), 0, "the temporary save's load");
        assert_eq!(note(TEMPORARY_WRITTEN, c"TemporaryGame.sav"), 1, "its writing is no load");
        assert_eq!(note(READ, c"slot_02/caption.sav"), 1, "the list of saves reads its pictures: no load");
        assert_eq!(note(CREATED, c"slot_02"), 1, "a new slot is a save written");
        clear_queued_actions();
    }

    /// Try Again after Ganondorf fell reads the game's temporary save, a file in no slot (host/nn_fs.c tells its writing
    /// as 6 and 7, its reading as 9). The mods' save data goes back to what it was as that was written, still the
    /// slot's, also when the title screen was seen on the way.
    #[test]
    fn a_temporary_save_read_puts_the_slot_and_the_mods_data_back() {
        use std::sync::Arc;

        use api::disk::MemDisk;
        use api::journal::Journal;
        use api::manifest::Version;
        use api::storage::{Scope, Storage, StorageConfig};
        use game_sites::MainThread;

        const MOUNT: u64 = 7;
        const UID: &std::ffi::CStr = c"00000000000000000000000000000001";
        let _alone = SETS_NOTES.lock().unwrap_or_else(PoisonError::into_inner);
        let note = |kind, rel: &std::ffi::CStr| {
            // SAFETY: rel is a NUL-terminated string that outlives the call.
            unsafe { game_save_note(kind, rel.as_ptr(), MOUNT) }
        };
        let tried = |title_on_the_way: bool| {
            let main = MainThread::for_tests();
            let mut journal = Journal::new();
            let mut storage = Storage::new(StorageConfig {
                disk: Arc::new(MemDisk::new()),
                root: "/u/modstore".into(),
                title: None,
                save_root: None,
                save_profile: None,
                mods_list: None,
                save_user: Box::new(|| UID.to_str().ok().map(str::to_owned)),
            });
            storage.attach(&main, "a/b", Version::new(1, 0, 0));
            set(storage.notes());
            // SAFETY: UID is a NUL-terminated string that outlives the call.
            unsafe { game_save_mount(MOUNT, UID.as_ptr()) };
            note(READ, c"slot_22/progress.sav");
            storage.frame(&main, 0, Some(false), &mut journal);
            storage.set(&main, "a/b", Scope::Save, "k", "\"in the tower\"").unwrap();
            note(6, c"TemporaryGame.sav");
            note(7, c"TemporaryGame.sav");
            storage.frame(&main, 0, Some(false), &mut journal);
            storage.set(&main, "a/b", Scope::Save, "k", "\"in the escape\"").unwrap();
            if title_on_the_way {
                storage.frame(&main, 0, Some(true), &mut journal);
            }
            note(9, c"TemporaryGame.sav");
            storage.frame(&main, 0, Some(false), &mut journal);
            storage.frame(&main, 0, Some(false), &mut journal);
            let data = storage.get(&main, "a/b", Scope::Save, "k").unwrap();
            (storage.slot(&main), data.map(|v| v.to_string()))
        };
        let previous = notes();
        let got = [tried(false), tried(true)];
        *NOTES.lock().unwrap_or_else(PoisonError::into_inner) = previous;
        let before = || (Some(22), Some("\"in the tower\"".to_owned()));
        assert_eq!(got, [before(), before()], "straight on, and with the title screen seen on the way");
    }

    #[test]
    fn file_notes_only_cover_loads_and_directory_changes() {
        assert_eq!(slot_note(READ, "/slot_07/progress.sav"), Some(Note::Read(7)));
        assert_eq!(slot_note(READ, "slot_07/caption.sav"), None);
        assert_eq!(slot_note(CREATED, "slot_08"), Some(Note::Created(8)));
        assert_eq!(slot_note(DELETED, "slot_08"), Some(Note::Deleted(8)));
        assert_eq!(slot_note(CREATED, "account.sav"), None);
        assert_eq!(slot_note(2, "slot_08/progress.sav"), None);
        assert_eq!(slot_note(UNKNOWN_LOAD, "slot_07/progress.sav"), Some(Note::UnknownLoad));
        assert_eq!(slot_note(UNKNOWN_LOAD, ""), None);
    }
}
