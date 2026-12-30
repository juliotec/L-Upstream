//! The game's list of the text flags changed in a frame is made longer (flags.textSetUp, flags.update).
//!
//! The game's flag manager keeps the frame's changes of its text flags in a list of 96 until its update puts them in
//! the flags. A change that finds the list full makes the game stop itself (`AbortImpl`, called by each writer of a
//! text flag). An ordinary frame has 3 to 8 changes. Leaving the Trial of the Hero puts the whole pouch back in one
//! frame, where each thing writes its name one to three times: 86 or 87 changes on a complete save, 98 with more in the
//! pouch. The names of the music playing and other changes of the frame come after the pouch's, so the game stopped at
//! one of those, before the save that follows (#4380: the crash report's registers show the list was full).
//!
//! The list and its ring of the flags to tell of are allocated by the container's set-up, f_8119d100, which takes both
//! lengths: they are raised there to [`ROOM`], more than every kind of thing the pouch can hold writes. The set-up
//! belongs to the text flags alone. A change takes 88 bytes and a flag to tell of 4, from the manager's own heap, which
//! has 3363 KB of its 4092 free there: 50 KB more.
//!
//! The first frame past the game's own 96, and each longer one, is said in the log.

use core::sync::atomic::{AtomicU32, Ordering};

use game_sites::{SiteCx, SiteFn};

use crate::layout::fixes::text_flags as layout;
use crate::layout::flags::{TEXT, TEXT_WAITING, TEXT_WAITING_MASK};

/// The changes the list holds: the game's table of pouch things has 183, each with three changes at the most.
pub const ROOM: u32 = 640;

/// The longest frame said in the log so far (the game's own length to begin with).
static LONGEST: AtomicU32 = AtomicU32::new(layout::GAME_ROOM);

/// The length to give a list the game asks `asked` for.
fn room(asked: u32) -> u32 {
    // (0: no list; negative: the set-up works the length out from the flags' number. Both are left as they are)
    if (1..=i32::MAX as u32).contains(&asked) { asked.max(ROOM) } else { asked }
}

/// `flags.textSetUp` (entry): the changes the list holds and the flags its ring tells of, both raised.
fn on_text_set_up(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    for reg in [layout::ROOM_REG, layout::TOLD_REG] {
        let n = room(g.w(reg));
        g.set_w(reg, n);
    }
    0
}

/// Whether a frame of `n` changes is the longest yet past the game's own length.
fn longer(longest: &AtomicU32, n: u32) -> bool {
    n > longest.load(Ordering::Relaxed) && longest.fetch_max(n, Ordering::Relaxed) < n
}

/// `flags.update` (entry): the frame's changes, about to be put in the flags.
fn on_update(cx: &mut SiteCx<'_, '_>) -> i32 {
    let container = cx.guest().x(layout::MANAGER_REG).wrapping_add(TEXT.at);
    let n = TEXT_WAITING.read(container).unwrap_or(0) & TEXT_WAITING_MASK;
    if longer(&LONGEST, n) {
        host_sys::log::info(&format!(
            "text flags: {n} changes in one frame, more than the {} the game has room for: it would have stopped here \
             (#4380)",
            layout::GAME_ROOM
        ));
    }
    0
}

/// This module's engine callbacks, by site (for `engine::install`).
pub(crate) const ENGINE_CALLBACKS: &[(&str, SiteFn)] =
    &[("flags.textSetUp", on_text_set_up), ("flags.update", on_update)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::run_site;
    use host_sys::fake;

    #[test]
    fn a_length_the_game_asks_for_is_raised_and_the_other_values_are_kept() {
        assert_eq!(room(96), ROOM);
        assert_eq!(room(5000), 5000, "never shortened");
        assert_eq!(room(0), 0, "no list");
        assert_eq!(room(u32::MAX), u32::MAX, "worked out by the set-up");
    }

    #[test]
    fn a_frame_past_the_games_length_is_said_once_and_again_when_longer() {
        let longest = AtomicU32::new(layout::GAME_ROOM);
        let said: Vec<u32> = [3, 96, 97, 97, 40, 120, 100].into_iter().filter(|&n| longer(&longest, n)).collect();
        assert_eq!(said, [97, 120]);
    }

    #[test]
    fn the_update_reads_the_text_flags_count() {
        const MANAGER: u64 = 0x8000_0000;
        fake::reset();
        fake::map(MANAGER, 0x1000);
        // (the count's word holds more than the count: 0xf2500003 is 3 changes)
        fake::write_u32(MANAGER + 0x640, 0xf250_0003);
        let mut regs = guest::Ctx::zeroed();
        regs.x[0] = MANAGER;
        run_site("flags.update", &mut regs);
        assert!(!fake::log_lines().iter().any(|(_, l)| l.contains("changes in one frame")), "an ordinary frame");
        fake::write_u32(MANAGER + 0x640, 0xf000_0000 | 101);
        run_site("flags.update", &mut regs);
        assert!(fake::log_lines().iter().any(|(_, l)| l.contains("101 changes in one frame")));
    }
}
