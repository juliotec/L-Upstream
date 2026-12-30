//! The mods' two camera switches: the camera does not turn by itself (`camera.setAutoTurn(false)`), and it stays the
//! free follow camera while Link is locked on (`camera.setLockOnMode("free")`).
//!
//! Both ask the game for what it already does. The player camera is one of many nodes, one at a time: the follow camera
//! on foot and in water, the riding camera, an aim's, a lock-on's. Each of the sites below ([`crate::layout::camera::turn`])
//! is just after the game has read the flags it decides by, and its callback changes the register, never the game's flags:
//!
//! - **No turning by itself.** The follow camera's flags have a bit for *do not follow* and one for *take no reset* (the
//!   swing behind Link that ZL asks for with nothing to lock on to). With both, its state is 4, the player's: the angles
//!   stay where the stick or the mouse leaves them (`camera.followFlags`). Its start after an aim or a lock-on reads the
//!   first bit too, and then begins at the view's own angles (`camera.followStart`). The riding camera has no such bit:
//!   it is told that the stick moved, which puts it in its own player's state (`camera.followRide`). ZL while riding picks
//!   another camera, behind the horse: the switcher that picks it is told of no press (`camera.modeRiding`).
//! - **The free camera in a lock-on.** The switcher that picks the node reads one byte of what holds a lock-on. Without
//!   the player's lock-on and the game's framing of a boss in it, the switcher picks what it would with neither
//!   (`camera.modeOnFoot`, `camera.modeSwimming`): the game's own follow camera, blended to and from as the game does it.
//!   While such a lock-on stands, and until ZL is let go, the follow camera takes no reset either: a target lost with ZL
//!   held would swing it behind Link. Nor does the press that locks on: the camera reads a press one update before the
//!   lock-on is there (a game run's trace), so a press waits that one update, and is the game's if no lock-on came. When
//!   the follow camera begins with the lock-on standing (an aim in it is over), it begins at the view's angles.
//!
//! What the game's story asks for stays: events, authored headings (states 5 and 6), lock-ons the game forces, aims. While
//! a map loads and its arrival plays ([`Arrival`]) nothing is held, so the new map's camera starts where the game puts it;
//! only the switcher still picks the free camera in a lock-on.
//!
//! A mode that limits how far aside the view may look ([`limits_yaw`]: a crawl hole's) starts as in the game, which first
//! turns the view down the hole: state 4 would cut it to the limit in one frame. It is held again once that turn ends.
//!
//! **Letting go.** In state 4 the game sets a bit in the shared state (*the player turned the camera*), and stays in it
//! until a reset, a lock-on or a timer clears it. When this module caused it (the bit was not set, and the player has not
//! turned the camera since), the bit is cleared at the camera's next update after the last ask, and the camera follows
//! again from where it is. The sites keep their callbacks until then.
//!
//! The asks are the main thread's ([`publish`], each frame); the callbacks run on the game's job threads, one camera
//! update at a time. With no ask and nothing to give back no site has a callback.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use game_sites::{Handler, MainThread, SiteCx, SiteFn, SiteId, chain};

use super::arrival::Arrival;
use crate::layout::camera::turn as layout;
use crate::lock;

/// What `camera.setAutoTurn` needs placed.
pub const AUTO_TURN_SITES: [&str; 4] =
    ["camera.followFlags", "camera.followStart", "camera.followRide", "camera.modeRiding"];
/// What `camera.setLockOnMode` needs placed.
pub const LOCK_ON_SITES: [&str; 4] =
    ["camera.modeOnFoot", "camera.modeSwimming", "camera.followFlags", "camera.followStart"];

/// A mod asks that the camera does not turn by itself.
const STILL: u32 = 1;
/// A mod asks for the free camera in a lock-on.
const FREE: u32 = 2;
/// ZL in the buttons the game is given (host/nn_hid.c's `B_ZL`).
const ZL: u64 = 1 << 8;

/// The mods' asks, as the main thread published them last.
static ASKS: AtomicU32 = AtomicU32::new(0);
/// The shared state whose player's bit this module caused (0: none).
static OURS: AtomicU64 = AtomicU64::new(0);
/// The riding camera whose player's state this module caused (0: none).
static OURS_RIDE: AtomicU64 = AtomicU64::new(0);
/// With the free camera: a lock-on stood, and ZL has not been let go since.
static LOCKED: AtomicBool = AtomicBool::new(false);
/// With the free camera: a press of ZL waits for the next update, to see whether it locked on.
static PRESSED: AtomicBool = AtomicBool::new(false);
/// The sites with their callback, a bit each in the order of [`wants`] (the main thread's alone).
static PLACED: AtomicU32 = AtomicU32::new(0);
/// The map's load and arrival, while a mod asks for either.
static ARRIVAL: Mutex<Arrival> = Mutex::new(Arrival::new());
/// What [`ARRIVAL`] said at this frame's step ([`arrive`]), for the camera's callbacks.
static ARRIVING: AtomicBool = AtomicBool::new(false);

/// Whether a mod asks that the camera does not turn by itself (`camera::mouse` keeps an aim's view at its end then).
#[must_use]
pub fn still() -> bool {
    ASKS.load(Ordering::Relaxed) & STILL != 0
}

/// Whether a mod asks for the free camera in a lock-on.
#[must_use]
pub fn free() -> bool {
    ASKS.load(Ordering::Relaxed) & FREE != 0
}

/// Whether nothing is asked, placed or to be given back: every frame's case while no mod uses either switch.
fn idle() -> bool {
    ASKS.load(Ordering::Relaxed) | PLACED.load(Ordering::Relaxed) == 0
        && OURS.load(Ordering::Relaxed) | OURS_RIDE.load(Ordering::Relaxed) == 0
}

/// The mods' asks from now on (the frame's step): `still`, the camera does not turn by itself; `free`, it stays free in a
/// lock-on. Each site has its callback while its ask stands or it has something to give back. False once nothing is asked,
/// placed or to be given back: the step need not run again until the next ask.
pub fn publish(main: &MainThread, still: bool, free: bool) -> bool {
    step(main, still, free, host_sys::input::buttons_given)
}

/// [`publish`] with what reads the buttons the game was last given (not read at rest).
fn step(main: &MainThread, still: bool, free: bool, given: impl FnOnce() -> u64) -> bool {
    if !still && !free && idle() {
        return false;
    }
    let asks = if still { STILL } else { 0 } | if free { FREE } else { 0 };
    let had = ASKS.load(Ordering::Relaxed);
    let begun = asks & !had;
    // (with an ask standing the arrival has been followed all along)
    if had == 0 && asks != 0 {
        *lock(&ARRIVAL) = Arrival::new();
    }
    arrive(asks);
    if begun & FREE != 0 {
        LOCKED.store(false, Ordering::Relaxed);
        PRESSED.store(false, Ordering::Relaxed);
    }
    if free && given() & ZL == 0 {
        // (seen here too: the follow camera does not run in an aim; one that stands is noted again at its next update)
        LOCKED.store(false, Ordering::Relaxed);
    }
    ASKS.store(asks, Ordering::Relaxed);
    place(main, asks);
    true
}

/// The sites, each with its callback and whether it needs it, by `asks` and what is to be given back.
fn wants(asks: u32) -> [(&'static str, SiteFn, bool); 6] {
    let (still, free) = (asks & STILL != 0, asks & FREE != 0);
    let ours = OURS.load(Ordering::Relaxed) != 0;
    let ride = still || ours || OURS_RIDE.load(Ordering::Relaxed) != 0;
    let flags = asks != 0 || ours;
    [
        ("camera.followFlags", on_follow_flags, flags),
        ("camera.followStart", on_follow_start, asks != 0),
        ("camera.followRide", on_follow_ride, ride),
        ("camera.modeOnFoot", on_mode, free),
        ("camera.modeSwimming", on_mode, free),
        ("camera.modeRiding", on_mode_riding, still),
    ]
}

/// The callbacks set as [`wants`] says: nothing when they stand so already.
fn place(_main: &MainThread, asks: u32) {
    let had = PLACED.load(Ordering::Relaxed);
    let mut placed = had;
    for (i, (name, f, on)) in wants(asks).into_iter().enumerate() {
        if on != (had & 1 << i != 0)
            && let Some(site) = SiteId::by_name(name)
            && chain::set_owner(site, on.then_some(Handler::Fn(f))).is_ok()
        {
            placed ^= 1 << i;
        }
    }
    PLACED.store(placed, Ordering::Relaxed);
}

/// The player's bit of `shared` held set: noted as this module's when the game had not set it.
fn hold_manual(shared: u64) {
    let Some(v) = layout::SHARED_MANUAL.read(shared) else { return };
    if v & layout::SHARED_MANUAL_BIT == 0 && layout::SHARED_MANUAL.write(shared, v | layout::SHARED_MANUAL_BIT) {
        OURS.store(shared, Ordering::Relaxed);
    }
}

/// The player's bit cleared if this module caused it: the game's follow is back at this update.
fn give_back(shared: u64) {
    if OURS.swap(0, Ordering::Relaxed) == shared
        && let Some(v) = layout::SHARED_MANUAL.read(shared)
    {
        let _ = layout::SHARED_MANUAL.write(shared, v & !layout::SHARED_MANUAL_BIT);
    }
}

/// Whether the game takes no stick for the camera now (an event's, an item's), as its nodes ask.
fn stick_taken(shared: u64) -> bool {
    let bits = |f: crate::mem::Field<u8>, mask: u8| f.read(shared).is_some_and(|v| v & mask != 0);
    bits(layout::SHARED_MASK_A, layout::SHARED_MASK_A_BIT) && bits(layout::SHARED_MASK_B, layout::SHARED_MASK_B_BITS)
}

/// Whether the right stick turns the camera now, as the game's own input word says.
fn stick_moved(shared: u64) -> bool {
    layout::SHARED_INPUT.read(shared).is_some_and(|w| w & layout::INPUT_AT_REST == 0) && !stick_taken(shared)
}

/// Whether the player holds a lock-on or the game frames a boss, by the byte the switcher picks its camera by; not one
/// the game forces.
#[must_use]
pub fn locked(locks: u8) -> bool {
    locks & (layout::LOCK_TARGET | layout::LOCK_FORCED) == layout::LOCK_TARGET && locks & layout::LOCK_FREED != 0
}

/// The byte the switcher picks its camera by, from a camera node (`None`: not read, no lock-on known).
fn locks_of(node: u64) -> Option<u8> {
    let mut at = node;
    for step in layout::NODE_TO_LOCKS {
        at = crate::mem::read_ptr(at, step)?;
    }
    layout::LOCKS.read(at)
}

/// Whether a map loads or its arrival plays, looked at once a frame while a mod asks: the follow camera may not run
/// while Link stands where he arrived, and an arrival counted by its updates would last into his first steps.
fn arrive(asks: u32) {
    let now = asks != 0 && lock(&ARRIVAL).step(&mut super::arrival::Live);
    ARRIVING.store(now, Ordering::Relaxed);
    if now {
        // (a lock-on of the map left, ZL still held, is none here)
        LOCKED.store(false, Ordering::Relaxed);
        PRESSED.store(false, Ordering::Relaxed);
    }
}

/// Whether the camera is still an arriving map's, as of this frame's step.
fn arriving() -> bool {
    ARRIVING.load(Ordering::Relaxed)
}

/// The flags the free camera adds: no reset while a lock-on stands, until ZL is let go after it, and at a press of ZL that
/// may lock on. The press waits one update; with no lock-on then it is put back in the camera's input, which the game
/// writes anew at each update and reads just after the site.
fn free_flags(node: u64, shared: u64) -> u64 {
    let input = layout::SHARED_INPUT.read(shared).unwrap_or(0);
    let waited = PRESSED.swap(false, Ordering::Relaxed);
    if locks_of(node).is_some_and(locked) {
        LOCKED.store(true, Ordering::Relaxed);
        return layout::FLAGS_NO_RESET;
    }
    if input & layout::INPUT_RESET_HELD == 0 {
        LOCKED.store(false, Ordering::Relaxed);
    }
    if LOCKED.load(Ordering::Relaxed) {
        return layout::FLAGS_NO_RESET;
    }
    if waited {
        let _ = layout::SHARED_INPUT.write(shared, input | layout::INPUT_RESET);
    } else if input & layout::INPUT_RESET != 0 {
        PRESSED.store(true, Ordering::Relaxed);
        return layout::FLAGS_NO_RESET;
    }
    0
}

/// Whether the follow camera at `node` is in a mode that limits how far aside the view may look: a crawl hole's. State 4
/// applies that limit at once; the limits on the tilt, which other modes have too, it eases into.
fn limits_yaw(node: u64) -> bool {
    layout::NODE_MODE.read_ptr(node).and_then(|m| layout::MODE_YAW_LIMIT.read(m)).is_some_and(|degrees| degrees > 0.0)
}

/// `camera.followFlags`: the flags the follow camera at `node` picks its state by.
fn follow_flags(asks: u32, node: u64, shared: u64, flags: u64, arriving: bool) -> u64 {
    let mut add = 0;
    let still = asks & STILL != 0 && !arriving;
    if stick_moved(shared) {
        // (the player turns it now: the bit is the game's from here, as after any touch of the stick)
        OURS.store(0, Ordering::Relaxed);
    } else if still {
        hold_manual(shared);
    } else {
        give_back(shared);
    }
    if still {
        add |= layout::FLAGS_NO_FOLLOW | layout::FLAGS_NO_RESET;
    }
    if asks & FREE != 0 && !arriving {
        add |= free_flags(node, shared);
    }
    flags | add
}

/// `camera.followStart`: the flags the follow camera at `node` picks its first state by. In a freed lock-on it begins at
/// the view's angles too, and its next update gives the follow back.
fn follow_start(asks: u32, node: u64, shared: u64, flags: u64, arriving: bool) -> u64 {
    // (a press from before another camera had the view is long over)
    PRESSED.store(false, Ordering::Relaxed);
    let held = layout::SHARED_INPUT.read(shared).is_some_and(|w| w & layout::INPUT_RESET_HELD != 0);
    let freed = || locks_of(node).is_some_and(locked) || held && LOCKED.load(Ordering::Relaxed);
    if arriving || asks & STILL == 0 && !(asks & FREE != 0 && freed()) || limits_yaw(node) {
        return flags;
    }
    hold_manual(shared);
    flags | layout::FLAGS_NO_FOLLOW
}

/// `camera.followRide`: whether the riding camera at `node` is to take the stick as at rest (`rest`: the game's answer).
fn follow_ride(asks: u32, node: u64, shared: u64, rest: bool, arriving: bool) -> bool {
    if !rest {
        // (the player turns it now, asked or not: the state and the bit are the game's from here)
        OURS_RIDE.store(0, Ordering::Relaxed);
        OURS.store(0, Ordering::Relaxed);
        return false;
    }
    let turned = layout::RIDE_STATE.read(node) == Some(layout::RIDE_STATE_PLAYER);
    if asks & STILL == 0 || arriving {
        // (this module's too: the player's state a node picked from the bit held on foot, in an update not held)
        let ours = OURS_RIDE.swap(0, Ordering::Relaxed) == node || OURS.load(Ordering::Relaxed) == shared;
        if ours && turned {
            // (a state the node does not know: it picks its own again, from the player's bit)
            give_back(shared);
            let _ = layout::RIDE_STATE.write(node, layout::RIDE_STATE_PICK);
        }
        return true;
    }
    // (an event's or an item's: its own)
    if stick_taken(shared) {
        return true;
    }
    if !turned {
        OURS_RIDE.store(node, Ordering::Relaxed);
        hold_manual(shared);
    }
    false
}

fn on_follow_flags(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let (node, shared) = (g.x(layout::FLAGS_NODE_REG), g.x(layout::FLAGS_SHARED_REG));
    let asks = ASKS.load(Ordering::Relaxed);
    let flags = follow_flags(asks, node, shared, g.x(layout::FLAGS_REG), arriving());
    g.set_x(layout::FLAGS_REG, flags);
    0
}

fn on_follow_start(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let asks = ASKS.load(Ordering::Relaxed);
    let (node, shared) = (g.x(layout::START_NODE_REG), g.x(layout::START_SHARED_REG));
    // (a map's first camera starts while it loads: the game's)
    let flags = follow_start(asks, node, shared, g.x(layout::START_FLAGS_REG), arriving());
    g.set_x(layout::START_FLAGS_REG, flags);
    0
}

fn on_follow_ride(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let asks = ASKS.load(Ordering::Relaxed);
    let (node, shared, w0) = (g.x(layout::RIDE_NODE_REG), g.x(layout::RIDE_SHARED_REG), g.x(layout::RIDE_REST_REG));
    let rest = follow_ride(asks, node, shared, w0 & 1 != 0, arriving());
    g.set_x(layout::RIDE_REST_REG, w0 & !1 | u64::from(rest));
    0
}

/// The lock-on's byte without the player's and the framing; one the game forces is left as it is.
const fn freed(locks: u64) -> u64 {
    if locks & layout::LOCK_FORCED as u64 != 0 { locks } else { locks & !(layout::LOCK_FREED as u64) }
}

/// `camera.modeOnFoot` and `camera.modeSwimming`: the lock-on's byte as the free camera has the switcher read it.
fn on_mode(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let w = g.x(layout::MODE_LOCKS_REG);
    g.set_x(layout::MODE_LOCKS_REG, if free() { freed(w) } else { w });
    0
}

/// `camera.modeRiding`: no reset stands, so the riding camera stays.
fn on_mode_riding(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let w = g.x(layout::MODE_RIDING_REG);
    g.set_x(layout::MODE_RIDING_REG, riding_own(still(), w, arriving()));
    0
}

/// The switcher's own bits `w` as `still` has it read them while Link rides: no reset stands, but for a map's arrival.
const fn riding_own(still: bool, w: u64, arriving: bool) -> u64 {
    if still && !arriving { w & !layout::MODE_RIDING_RESET } else { w }
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::fake;

    const NODE: u64 = 0x1000_0000;
    const SHARED: u64 = 0x1001_0000;
    const LOCKS: u64 = 0x1002_0000;
    const RESETS: u32 = 1 << 1 | 1 << 2;
    /// The asks and what is ours are the process's: one test at a time.
    static ONE: Mutex<()> = Mutex::new(());

    /// A camera node, its shared state and its lock-on byte in the fake guest's memory; the stick at rest.
    fn world() -> std::sync::MutexGuard<'static, ()> {
        let g = lock(&ONE);
        fake::reset();
        fake::map(NODE, 0x1000);
        fake::map(SHARED, 0x1000);
        for i in 0..5 {
            fake::map(LOCKS + i * 0x1000, 0x1000);
        }
        let mut at = NODE;
        for (i, step) in layout::NODE_TO_LOCKS.into_iter().enumerate() {
            let next = LOCKS + i as u64 * 0x1000;
            fake::write_u64(at + step, next);
            at = next;
        }
        input(layout::INPUT_AT_REST);
        OURS.store(0, Ordering::Relaxed);
        OURS_RIDE.store(0, Ordering::Relaxed);
        LOCKED.store(false, Ordering::Relaxed);
        PRESSED.store(false, Ordering::Relaxed);
        publish(&MainThread::for_tests(), false, false);
        g
    }
    fn input(w: u32) {
        assert!(layout::SHARED_INPUT.write(SHARED, w));
    }
    fn locks(b: u8) {
        assert!(layout::LOCKS.write(LOCKS + 4 * 0x1000, b));
    }
    fn manual() -> bool {
        layout::SHARED_MANUAL.read(SHARED) == Some(1)
    }
    fn update(asks: u32) -> u64 {
        follow_flags(asks, NODE, SHARED, 1 << 40, false) & !(1 << 40)
    }

    /// The callback `site` has now run against registers with `set` in them: what it changed, `None` with no callback.
    fn hit(site: &str, set: &[(usize, u64)]) -> Option<Vec<(usize, u64)>> {
        let mut raw = guest::Ctx::zeroed();
        for &(r, v) in set {
            raw.x[r] = v;
        }
        let was = raw.x;
        let i = wants(ASKS.load(Ordering::Relaxed)).iter().position(|w| w.0 == site).expect("one of the sites");
        if PLACED.load(Ordering::Relaxed) & 1 << i == 0 {
            return None;
        }
        let f = wants(0)[i].1;
        Handler::Fn(f).run_for_test(SiteId::by_name(site).unwrap(), &mut raw);
        Some((0..was.len()).filter(|&r| raw.x[r] != was[r]).map(|r| (r, raw.x[r])).collect())
    }

    /// Each site's callback changes its own register alone, and only the asked switch's sites have one.
    #[test]
    fn each_site_changes_its_register_for_its_switch() {
        let _g = world();
        let main = MainThread::for_tests();
        let flags = [(19, NODE), (24, SHARED), (28, 1 << 40)];
        let start = [(19, NODE), (24, SHARED), (23, 1 << 40)];
        let ride = [(0, 0xff01), (19, NODE), (23, SHARED)];
        let (no_follow, no_reset) = (1 << 1, 1 << 9);
        for site in AUTO_TURN_SITES.iter().chain(&LOCK_ON_SITES) {
            assert_eq!(hit(site, &[]), None, "{site}: nothing asked");
        }
        publish(&main, true, false);
        assert_eq!(hit("camera.followFlags", &flags), Some(vec![(28, 1 << 40 | no_follow | no_reset)]));
        assert_eq!(hit("camera.followStart", &start), Some(vec![(23, 1 << 40 | no_follow)]));
        assert_eq!(hit("camera.followRide", &ride), Some(vec![(0, 0xff00)]));
        assert_eq!(hit("camera.modeRiding", &[(8, 0x18)]), Some(vec![(8, 0x10)]));
        assert_eq!(hit("camera.modeOnFoot", &[(8, 0x1d)]), None);
        assert_eq!(hit("camera.modeSwimming", &[(8, 0x1d)]), None);
        OURS_RIDE.store(0, Ordering::Relaxed);
        OURS.store(0, Ordering::Relaxed);
        publish(&main, false, true);
        assert_eq!(hit("camera.modeOnFoot", &[(8, 0x1d)]), Some(vec![(8, 0x0d)]));
        assert_eq!(hit("camera.modeSwimming", &[(8, 0x1d)]), Some(vec![(8, 0x0d)]));
        assert_eq!(hit("camera.modeRiding", &[(8, 0x18)]), None);
        assert_eq!(hit("camera.followRide", &ride), None);
        assert_eq!(hit("camera.followStart", &start), Some(vec![]), "no lock-on: the game's start");
        locks(0x15);
        assert_eq!(hit("camera.followFlags", &flags), Some(vec![(28, 1 << 40 | no_reset)]));
        assert_eq!(hit("camera.followStart", &start), Some(vec![(23, 1 << 40 | no_follow)]), "an aim in it is over");
    }

    /// The last ask gone, `camera.followFlags` keeps its callback until the player's bit is given back; then nothing is
    /// left, and the step may rest.
    #[test]
    fn the_callback_stays_until_the_bit_is_given_back() {
        let _g = world();
        let main = MainThread::for_tests();
        let flags = [(19, NODE), (24, SHARED), (28, 0)];
        assert!(!publish(&main, false, false), "nothing asked: at rest");
        assert!(publish(&main, true, false));
        hit("camera.followFlags", &flags);
        assert!(manual());
        assert!(publish(&main, false, false));
        assert!(publish(&main, false, false), "the camera has not run since");
        assert_eq!(hit("camera.followFlags", &flags), Some(vec![]));
        assert!(!manual());
        assert!(publish(&main, false, false), "the callback is taken away");
        assert_eq!(hit("camera.followFlags", &flags), None);
        assert!(!publish(&main, false, false), "at rest again");
    }

    /// An arrival is over some frames after its load, whether the follow camera ran in them or not.
    #[test]
    fn an_arrival_ends_while_the_camera_rests() {
        let _g = world();
        let main = MainThread::for_tests();
        let flags = [(19, NODE), (24, SHARED), (28, 0)];
        publish(&main, true, false);
        lock(&ARRIVAL).loaded_for_test();
        publish(&main, true, false);
        for _ in 0..100 {
            assert_eq!(hit("camera.followFlags", &flags), Some(vec![]), "the camera's updates end nothing");
        }
        for _ in 0..100 {
            publish(&main, true, false);
        }
        assert_eq!(hit("camera.followFlags", &flags), Some(vec![(28, 1 << 1 | 1 << 9)]), "held at Link's first step");
    }

    /// The map a switch's last use saw is no map left now: asked again elsewhere, it holds the camera at once.
    #[test]
    fn asked_again_the_arrival_begins_anew() {
        let _g = world();
        let main = MainThread::for_tests();
        publish(&main, false, true);
        lock(&ARRIVAL).seen_for_test(7);
        ARRIVING.store(true, Ordering::Relaxed);
        publish(&main, true, true);
        assert_eq!(lock(&ARRIVAL).map_for_test(), Some(7), "followed since the first ask: an arrival now stays one");
        publish(&main, false, false);
        publish(&main, true, false);
        assert_eq!(lock(&ARRIVAL).map_for_test(), None);
        assert!(!ARRIVING.load(Ordering::Relaxed));
    }

    /// A crawl hole's camera begins with the game's own turn down the hole, and is held from there.
    #[test]
    fn a_mode_that_limits_the_yaw_begins_as_in_the_game() {
        let _g = world();
        let mode = NODE + 0x800;
        assert!(layout::NODE_MODE.write(NODE, mode));
        locks(0x15);
        // (the game's modes: -1 is no limit)
        for (limit, start) in [(-1.0, layout::FLAGS_NO_FOLLOW), (35.0, 0)] {
            assert!(layout::MODE_YAW_LIMIT.write(mode, limit));
            for asks in [STILL, FREE, STILL | FREE] {
                assert!(layout::SHARED_MANUAL.write(SHARED, 0));
                assert_eq!(follow_start(asks, NODE, SHARED, 0, false), start, "asks {asks}, limit {limit}");
                assert_eq!(manual(), start != 0, "asks {asks}, limit {limit}: the player's bit");
            }
            assert_eq!(update(STILL), layout::FLAGS_NO_FOLLOW | layout::FLAGS_NO_RESET, "limit {limit}");
        }
    }

    #[test]
    fn an_old_press_is_no_reset_when_the_follow_camera_begins_again() {
        let _g = world();
        input(layout::INPUT_AT_REST | RESETS);
        assert_eq!(update(FREE), layout::FLAGS_NO_RESET, "the press waits");
        // (another camera takes the view before the next update, and gives it back later)
        input(layout::INPUT_AT_REST);
        assert_eq!(follow_start(FREE, NODE, SHARED, 0, false), 0);
        assert_eq!(update(FREE), 0);
        assert_eq!(layout::SHARED_INPUT.read(SHARED), Some(layout::INPUT_AT_REST), "no press put back");
    }

    #[test]
    fn a_start_in_a_freed_lock_on_gives_the_follow_back_after() {
        let _g = world();
        locks(0x15);
        assert_eq!(follow_start(FREE, NODE, SHARED, 0, false), layout::FLAGS_NO_FOLLOW);
        assert!(manual());
        assert_eq!(update(FREE), layout::FLAGS_NO_RESET);
        assert!(!manual(), "it follows as Link moves");
        locks(0x31);
        assert_eq!(follow_start(FREE, NODE, SHARED, 0, false), 0, "forced: the game's");
        assert_eq!(follow_start(STILL, NODE, SHARED, 0, true), 0, "a map's arrival: the game's");
    }

    #[test]
    fn a_target_lost_in_an_aim_starts_at_the_view_until_the_button_is_let_go() {
        let _g = world();
        let held = layout::INPUT_AT_REST | layout::INPUT_RESET_HELD;
        for (now, want) in [(held, layout::FLAGS_NO_FOLLOW), (layout::INPUT_AT_REST, 0)] {
            input(held);
            locks(0x11);
            update(FREE);
            locks(0);
            input(now);
            assert_eq!(follow_start(FREE, NODE, SHARED, 0, false), want);
        }
    }

    /// ZL let go in the aim and pressed again: that press found no target, so the start is the game's, a reset too.
    #[test]
    fn the_button_let_go_in_an_aim_ends_the_lock_on_lost_there() {
        let _g = world();
        let main = MainThread::for_tests();
        let flags = [(19, NODE), (24, SHARED), (28, 0)];
        let start = [(19, NODE), (24, SHARED), (23, 0)];
        input(layout::INPUT_AT_REST | layout::INPUT_RESET_HELD);
        // (the buttons in the aim's frames, whether the target is there at its end, what the camera then adds)
        let (kept, reset) = (layout::FLAGS_NO_FOLLOW, layout::FLAGS_NO_RESET);
        for (aim, target, begins, goes_on) in [
            ([ZL, ZL, ZL], false, Some((23, kept)), Some((28, reset))),
            ([ZL, 0, ZL], false, None, None),
            ([ZL, 0, ZL], true, Some((23, kept)), Some((28, reset))),
        ] {
            step(&main, false, true, || ZL);
            locks(0x11);
            assert_eq!(hit("camera.followFlags", &flags), Some(vec![(28, reset)]));
            for held in aim {
                step(&main, false, true, || held);
            }
            locks(if target { 0x11 } else { 0 });
            assert_eq!(hit("camera.followStart", &start), Some(begins.into_iter().collect()), "{aim:x?} {target}");
            assert_eq!(hit("camera.followFlags", &flags), Some(goes_on.into_iter().collect()), "{aim:x?} {target}");
            step(&main, false, false, || 0);
        }
    }

    #[test]
    fn a_lock_on_held_into_a_new_map_is_none_there() {
        let _g = world();
        let main = MainThread::for_tests();
        let flags = [(19, NODE), (24, SHARED), (28, 0)];
        let start = [(19, NODE), (24, SHARED), (23, 0)];
        // (the new map's camera begins while the arrival plays, or only long after it: Link stood where he arrived)
        for steps in [1, 100] {
            step(&main, false, true, || ZL);
            input(layout::INPUT_AT_REST | layout::INPUT_RESET_HELD);
            locks(0x11);
            assert_eq!(hit("camera.followFlags", &flags), Some(vec![(28, layout::FLAGS_NO_RESET)]));
            locks(0);
            lock(&ARRIVAL).loaded_for_test();
            for _ in 0..steps {
                step(&main, false, true, || ZL);
            }
            assert_eq!(arriving(), steps == 1);
            assert_eq!(hit("camera.followStart", &start), Some(vec![]), "{steps}: it starts where the game puts it");
            assert_eq!(hit("camera.followFlags", &flags), Some(vec![]), "{steps}: a reset is the game's");
            publish(&main, false, false);
        }
    }

    #[test]
    fn a_stick_the_game_takes_is_no_turn_of_the_players() {
        let _g = world();
        update(STILL);
        input(0);
        assert!(layout::SHARED_MASK_A.write(SHARED, layout::SHARED_MASK_A_BIT));
        assert!(layout::SHARED_MASK_B.write(SHARED, layout::SHARED_MASK_B_BITS));
        update(STILL);
        update(0);
        assert!(!manual(), "still ours to give back");
    }

    #[test]
    fn the_stick_moving_as_the_ask_ends_keeps_the_camera_the_players() {
        let _g = world();
        update(STILL);
        input(0);
        update(0);
        assert!(manual());
    }

    #[test]
    fn nothing_asked_changes_nothing() {
        let _g = world();
        locks(0x11);
        assert_eq!(follow_flags(0, NODE, SHARED, 0x1234, false), 0x1234);
        assert!(!manual());
        assert!(follow_ride(0, NODE, SHARED, true, false), "riding: the stick at rest is at rest");
    }

    #[test]
    fn still_neither_follows_nor_takes_a_reset() {
        let _g = world();
        input(layout::INPUT_AT_REST | RESETS);
        assert_eq!(update(STILL), layout::FLAGS_NO_FOLLOW | layout::FLAGS_NO_RESET);
        assert!(manual(), "the game keeps the camera the player's");
    }

    /// (the mouse's own camera, whose last view the follow camera then keeps)
    #[test]
    fn an_aims_view_is_kept_at_its_end_while_still() {
        use crate::camera::mouse::Host as _;
        let _g = world();
        let main = MainThread::for_tests();
        let mut game = crate::camera::arrival::Live;
        assert!(!game.centering_disabled());
        publish(&main, false, true);
        assert!(!game.centering_disabled(), "the free camera alone leaves it to the player's setting");
        publish(&main, true, false);
        assert!(game.centering_disabled());
        publish(&main, false, false);
        assert!(!game.centering_disabled());
    }

    #[test]
    fn letting_go_gives_the_follow_back_only_when_the_switch_took_it() {
        let _g = world();
        update(STILL);
        assert_eq!(update(0), 0);
        assert!(!manual(), "ours: the camera follows again at once");
        assert!(layout::SHARED_MANUAL.write(SHARED, 1));
        update(STILL);
        update(0);
        assert!(manual(), "the player had turned it before: as without the switch");
        assert!(layout::SHARED_MANUAL.write(SHARED, 0));
        update(STILL);
        input(0);
        update(STILL);
        input(layout::INPUT_AT_REST);
        update(STILL);
        update(0);
        assert!(manual(), "the player turned it meanwhile: as without the switch");
    }

    #[test]
    fn an_arrival_is_the_games() {
        let _g = world();
        update(STILL);
        assert_eq!(follow_flags(STILL, NODE, SHARED, 0, true), 0);
        assert!(!manual(), "the new map's camera follows");
        assert!(follow_ride(STILL, NODE, SHARED, true, true), "riding too");
    }

    #[test]
    fn free_takes_no_reset_from_the_lock_until_the_button_is_let_go() {
        let _g = world();
        assert_eq!(update(FREE), 0, "no lock-on: a reset is the game's");
        locks(0x11);
        input(layout::INPUT_AT_REST | RESETS);
        assert_eq!(update(FREE), layout::FLAGS_NO_RESET);
        locks(0);
        input(layout::INPUT_AT_REST | layout::INPUT_RESET_HELD);
        assert_eq!(update(FREE), layout::FLAGS_NO_RESET, "the target is gone, the button held");
        input(layout::INPUT_AT_REST);
        assert_eq!(update(FREE), 0);
        input(layout::INPUT_AT_REST | RESETS);
        update(FREE);
        assert_eq!(update(FREE), 0, "a press with nothing to lock on to is a reset again");
        assert!(!manual(), "free alone leaves the follow to the game");
    }

    #[test]
    fn a_press_waits_one_update_for_its_lock_on() {
        let _g = world();
        let held = layout::INPUT_AT_REST | layout::INPUT_RESET_HELD;
        // (it locked on: no reset at all)
        input(held | layout::INPUT_RESET);
        assert_eq!(update(FREE), layout::FLAGS_NO_RESET, "the press, before its lock-on is there");
        input(held);
        locks(0x1d);
        assert_eq!(update(FREE), layout::FLAGS_NO_RESET);
        assert_eq!(layout::SHARED_INPUT.read(SHARED), Some(held), "no press put back");
        // (nothing to lock on to: the game's reset, one update late, let go already or not)
        locks(0);
        for after in [held, layout::INPUT_AT_REST] {
            input(layout::INPUT_AT_REST);
            assert_eq!(update(FREE), 0);
            input(held | layout::INPUT_RESET);
            assert_eq!(update(FREE), layout::FLAGS_NO_RESET);
            input(after);
            assert_eq!(update(FREE), 0);
            assert_eq!(layout::SHARED_INPUT.read(SHARED), Some(after | layout::INPUT_RESET), "the press is taken now");
            input(after);
            assert_eq!(update(FREE), 0);
            assert_eq!(layout::SHARED_INPUT.read(SHARED), Some(after), "once");
        }
    }

    #[test]
    fn a_lock_on_is_the_players_or_a_framing_never_a_forced_one() {
        assert!(locked(0x11) && locked(0x41) && locked(0x51));
        assert_eq!((freed(0x1d), freed(0x41), freed(0)), (0x0d, 0x01, 0));
        assert_eq!((freed(0x31), freed(0x61)), (0x31, 0x61), "forced: the game's");
        assert!(!locked(0) && !locked(0x10) && !locked(0x01) && !locked(0x31) && !locked(0x21));
    }

    #[test]
    fn riding_takes_the_players_state_and_gives_it_back() {
        let _g = world();
        assert!(layout::RIDE_STATE.write(NODE, 1));
        assert!(!follow_ride(STILL, NODE, SHARED, true, false), "as if the stick moved");
        assert!(layout::RIDE_STATE.write(NODE, layout::RIDE_STATE_PLAYER));
        assert!(!follow_ride(STILL, NODE, SHARED, true, false));
        assert!(follow_ride(0, NODE, SHARED, true, false));
        assert_eq!(layout::RIDE_STATE.read(NODE), Some(layout::RIDE_STATE_PICK));
        assert!(!manual());
        // (the player's own: left as it is)
        assert!(layout::RIDE_STATE.write(NODE, layout::RIDE_STATE_PLAYER));
        assert!(!follow_ride(STILL, NODE, SHARED, false, false));
        assert!(follow_ride(0, NODE, SHARED, true, false));
        assert_eq!(layout::RIDE_STATE.read(NODE), Some(layout::RIDE_STATE_PLAYER));
    }

    #[test]
    fn the_stick_moving_as_the_ask_ends_in_a_ride_keeps_the_camera_the_players() {
        let _g = world();
        assert!(layout::RIDE_STATE.write(NODE, 1));
        assert!(!follow_ride(STILL, NODE, SHARED, true, false));
        assert!(layout::RIDE_STATE.write(NODE, layout::RIDE_STATE_PLAYER));
        assert!(!follow_ride(0, NODE, SHARED, false, false), "the stick is the player's");
        assert_eq!(layout::RIDE_STATE.read(NODE), Some(layout::RIDE_STATE_PLAYER));
        update(0);
        assert!(manual(), "off the horse the view stays where the player turned it");
    }

    /// (the riding camera's first update passed with nothing held, the stick taken by the game or a map arriving: it
    /// picked the player's state from the bit held on foot)
    #[test]
    fn a_view_held_on_foot_is_given_back_in_a_ride() {
        let _g = world();
        let main = MainThread::for_tests();
        let ride = [(0, 1), (19, NODE), (23, SHARED)];
        publish(&main, true, false);
        hit("camera.followFlags", &[(19, NODE), (24, SHARED), (28, 0)]);
        assert!(manual());
        assert!(layout::RIDE_STATE.write(NODE, layout::RIDE_STATE_PLAYER));
        assert_eq!(hit("camera.followRide", &ride), Some(vec![(0, 0)]));
        publish(&main, false, false);
        assert_eq!(hit("camera.followRide", &ride), Some(vec![]), "the callback stays to give it back");
        assert_eq!(layout::RIDE_STATE.read(NODE), Some(layout::RIDE_STATE_PICK));
        assert!(!manual());
        publish(&main, false, false);
        assert_eq!(hit("camera.followRide", &ride), None);
    }

    #[test]
    fn riding_takes_no_reset_while_still() {
        let held = 0x10 | layout::MODE_RIDING_RESET;
        assert_eq!(riding_own(true, held, false), 0x10, "the riding camera stays, the other bits too");
        assert_eq!(riding_own(false, held, false), held, "not asked: the game's");
        assert_eq!(riding_own(true, held, true), held, "a map's arrival: the game's");
    }

    #[test]
    fn riding_with_the_stick_taken_by_the_game_is_the_games() {
        let _g = world();
        assert!(layout::SHARED_MASK_A.write(SHARED, layout::SHARED_MASK_A_BIT));
        assert!(layout::SHARED_MASK_B.write(SHARED, layout::SHARED_MASK_B_BITS));
        assert!(follow_ride(STILL, NODE, SHARED, true, false));
    }

    #[test]
    fn the_sites_are_there_and_may_be_set_at_run_time() {
        for name in AUTO_TURN_SITES.iter().chain(&LOCK_ON_SITES) {
            let id = SiteId::by_name(name).expect("in the site tables");
            assert!(!id.is_outcome(), "{name}");
        }
    }
}
