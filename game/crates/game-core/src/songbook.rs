//! A read-only handoff from the Songbook's accepted Listen action to the main thread.
//! Field recognition and playback cues never publish here. A listener receives the copy
//! at the next acquire.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use game_sites::{SiteCx, SiteId, chain};

use crate::layout::songs::SONGBOOK_SONG;
use crate::lock;

/// The Songbook's own action, independent of the field ocarina.
pub const SITE: &str = "ocarina.songbookPreview";

/// A build report checks the site table. A running game also needs the engine's handler.
#[must_use]
pub fn available() -> bool {
    game_sites::placed(SITE) && (cfg!(feature = "fake") || SiteId::by_name(SITE).is_some_and(chain::owner_is_engine))
}

const CAPACITY: usize = 16;

/// One accepted preview. The action number belongs to the host, never to a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    /// Positive and strictly increasing across distinct activations, including across reloads.
    pub activation: i64,
    /// Normalised to the API's Song order, independent of the currently displayed row.
    pub song: u8,
}

struct Inbox {
    last: i64,
    pending: Vec<Preview>,
}

struct Handoff {
    inbox: Mutex<Inbox>,
    // Odd while armed. A producer racing disarm and rearm must not publish into the new watch.
    watch: AtomicU32,
}

impl Handoff {
    const fn new() -> Self {
        Self { inbox: Mutex::new(Inbox { last: 0, pending: Vec::new() }), watch: AtomicU32::new(0) }
    }

    #[cfg(any(test, feature = "fake"))]
    fn push(&self, activation: i64, song: u8) {
        self.record(self.watch.load(Ordering::Acquire), Some(activation), song);
    }

    fn record(&self, watch: u32, supplied: Option<i64>, song: u8) {
        if watch & 1 == 0 || song >= crate::ocarina::SONGS {
            return;
        }
        let mut inbox = lock(&self.inbox);
        let activation = supplied.unwrap_or(inbox.last + 1);
        if self.watch.load(Ordering::Relaxed) != watch || activation <= inbox.last || activation >= 1_i64 << 53 {
            return;
        }
        inbox.last = activation;
        if inbox.pending.len() < CAPACITY {
            inbox.pending.push(Preview { activation, song });
        }
    }

    fn reset(&self, want: bool) {
        let mut inbox = lock(&self.inbox);
        // Even a direct map or working-save change with a listener on both sides retires the
        // previous generation. A producer which already saw that generation cannot publish later.
        let next = (self.watch.load(Ordering::Relaxed) & !1).wrapping_add(2) | u32::from(want);
        self.watch.store(next, Ordering::Release);
        inbox.pending.clear();
    }

    fn take(&self) -> Vec<Preview> {
        std::mem::take(&mut lock(&self.inbox).pending)
    }
}

fn with_handoff<R>(f: impl FnOnce(&Handoff) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        static HANDOFF: Handoff = Handoff::new();
        f(&HANDOFF)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        std::thread_local! {
            static HANDOFF: Handoff = const { Handoff::new() };
        }
        HANDOFF.with(f)
    }
}

/// The Songbook's accepted action, before standard and recorded playback take different paths.
/// This also runs without a listener so a developer can check the site with the normal menu trace.
pub(crate) fn on_preview(cx: &mut SiteCx<'_, '_>) -> i32 {
    with_handoff(|h| {
        let watch = h.watch.load(Ordering::Acquire);
        let Ok(song) = u8::try_from(cx.guest().w(SONGBOOK_SONG)) else { return };
        if song >= crate::ocarina::SONGS {
            return;
        }
        h.record(watch, None, song);
        if crate::menus::trace() {
            host_sys::log::info(&format!("menu: songbook preview song={song}"));
        }
    });
    0
}

/// A test can repeat an action number to verify duplicate suppression.
#[cfg(feature = "fake")]
pub fn preview_started(activation: i64, song: u8) {
    with_handoff(|h| h.push(activation, song));
}

/// Start a fresh observation interval or disarm the watch. Keep the activation counter.
pub fn reset(want: bool) {
    with_handoff(|h| h.reset(want));
}

/// At acquire, return the actions since the previous poll in order.
#[must_use]
pub fn take() -> Vec<Preview> {
    with_handoff(Handoff::take)
}

/// A fresh test session has its own action serials. Closing the page or reloading a mod alone keeps them.
#[cfg(feature = "fake")]
pub fn fake_reset() {
    with_handoff(|h| {
        h.reset(false);
        lock(&h.inbox).last = 0;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_actions_cross_the_real_site_without_a_mod() {
        fn accept(value: u32) {
            let mut regs = guest::Ctx::zeroed();
            regs.x[SONGBOOK_SONG] = u64::from(value);
            let before = regs.x;
            assert_eq!(crate::engine::run_site(SITE, &mut regs), 0);
            assert_eq!(regs.x, before);
        }

        accept(2);
        assert!(take().is_empty());
        reset(true);
        accept(u32::from(crate::ocarina::SONGS));
        accept(u32::MAX);
        accept(256);
        accept(4);
        accept(4);
        assert_eq!(take(), [Preview { activation: 1, song: 4 }, Preview { activation: 2, song: 4 }]);
        assert!(take().is_empty());
        accept(0);
        reset(false);
        assert!(take().is_empty());
        reset(true);
        accept(u32::from(crate::ocarina::SONGS - 1));
        assert_eq!(take(), [Preview { activation: 4, song: crate::ocarina::SONGS - 1 }]);
        reset(false);
    }

    #[test]
    fn a_new_context_retires_both_pending_and_in_flight_previews() {
        let h = Handoff::new();
        h.reset(true);
        let old = h.watch.load(Ordering::Acquire);
        h.record(old, None, 2);
        h.reset(true);
        h.record(old, None, 3);
        h.record(h.watch.load(Ordering::Acquire), None, 4);
        assert_eq!(h.take(), [Preview { activation: 2, song: 4 }]);
    }

    #[test]
    fn one_event_per_accepted_action_across_watch_changes() {
        let h = Handoff::new();
        h.push(1, 0);
        h.reset(true);
        h.push(0, 0);
        h.push(2, crate::ocarina::SONGS);
        h.push(1 << 53, 1);
        h.push(2, 1);
        h.push(2, 1);
        h.push(1, 0);
        assert_eq!(h.take(), [Preview { activation: 2, song: 1 }]);
        h.push(3, 1);
        h.reset(false);
        assert!(h.take().is_empty());
        h.reset(true);
        h.push(3, 1);
        assert!(h.take().is_empty());
        for i in 4..100 {
            h.push(i, 1);
        }
        assert_eq!(h.take().len(), CAPACITY);
        h.push(99, 1);
        assert!(h.take().is_empty());
    }
}
