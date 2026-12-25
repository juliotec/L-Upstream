//! Steady decisions, asked by the camera's pose source (docs/dev/reference/camera.md#steady-decisions).
//!
//! The game decides some things from where its camera points and how wide it draws: a model's level of detail (its
//! depth along the view and the lens) and the sun's nearest shadow map (refit to the view each frame). With the game's
//! camera that is its own look. A pose the game did not choose, the VR headset's head in Third person
//! ([`super::head`]), turns and pitches the camera all the time, and each of those decisions would follow it: levels
//! pop, the map crawls under the scene.
//!
//! So while such a pose source drives camera zero it *asks* for steady decisions, and the mods that make them read
//! [`asked`]: the Detail mod's Steady model detail acts as on, and the Shadows mod's Steady sun shadows runs at every
//! map size. The player's rows are not written: when the source lets go, the rows' own choices hold again. The game's
//! camera, the free camera and a mod's override ask nothing.
//!
//! The ask is the time of the last camera update that put a pose on camera zero ([`posed`]): it stands for [`HOLD_NS`]
//! after it. So a pose missing for a few frames does not swap every level back and forth, and when no camera update
//! comes at all (the title, a load) the ask lapses by itself. Leaving the pose source during play ([`stop`]: the View
//! no longer Third person) ends it at once.

use core::sync::atomic::{AtomicI64, Ordering};

/// How long the ask stands after the last pose (ns of the host's clock).
pub const HOLD_NS: i64 = 1_000_000_000;

/// When a pose source last put its pose on camera zero (the host's clock, ns); 0: never, or stopped.
static POSED_NS: AtomicI64 = AtomicI64::new(0);

/// A pose source drives camera zero now and asks for steady decisions: a pose came within [`HOLD_NS`]. A relaxed load
/// and the host's clock.
#[must_use]
pub fn asked() -> bool {
    asked_at(host_sys::time::now_ns())
}

/// [`asked`] at `now`.
#[must_use]
pub fn asked_at(now: i64) -> bool {
    stands(POSED_NS.load(Ordering::Relaxed), now)
}

/// Whether the ask stands at `now`, the last pose having come at `posed_at` (0: none).
#[must_use]
pub fn stands(posed_at: i64, now: i64) -> bool {
    posed_at != 0 && now.saturating_sub(posed_at) < HOLD_NS
}

/// A pose source put its pose on camera zero at `now`.
pub fn posed(now: i64) {
    POSED_NS.store(now.max(1), Ordering::Relaxed);
}

/// The pose source let go for good: no ask from now.
pub fn stop() {
    POSED_NS.store(0, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_000_000_000;

    #[test]
    fn a_pose_asks_for_a_second_then_the_ask_lapses_with_or_without_camera_updates() {
        let posed_at = 10 * S;
        assert!(stands(posed_at, posed_at), "at the pose: expected asked, seen not");
        assert!(stands(posed_at, posed_at + S / 2), "half a second later: expected still asked, seen lapsed");
        assert!(stands(posed_at, posed_at + S - 1), "just under a second: expected still asked, seen lapsed");
        assert!(!stands(posed_at, posed_at + S), "a second later: expected lapsed, seen still asked");
        assert!(
            !stands(posed_at, posed_at + 60 * S),
            "a minute with no camera update (the title): expected lapsed, seen still asked"
        );
    }

    #[test]
    fn no_pose_ever_asks_nothing() {
        assert!(!stands(0, 0), "never posed, at the clock's start: expected no ask, seen one");
        assert!(!stands(0, 10 * S), "never posed: expected no ask, seen one");
    }

    #[test]
    fn the_shared_ask_follows_the_poses_and_stop_ends_it_at_once() {
        // (the process's one ask: this test alone writes it)
        stop();
        assert!(!asked_at(100 * S), "before a pose source drives: expected no ask, seen one");
        posed(100 * S);
        assert!(asked_at(100 * S + S / 2), "a pose: expected asked for the next second, seen not");
        posed(101 * S);
        assert!(asked_at(101 * S + S / 2), "a new pose: expected it held a second more, seen lapsed");
        assert!(!asked_at(102 * S), "a second with no pose: expected lapsed, seen still asked");
        posed(103 * S);
        stop();
        assert!(!asked_at(103 * S), "stop: expected the ask ended at once, seen still asked");
    }
}
