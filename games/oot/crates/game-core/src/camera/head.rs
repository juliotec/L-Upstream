//! Third person (docs/dev/reference/headset.md#third-person): the VR headset's head on the game's camera, and the record
//! that tells each drawn picture which head it was drawn with.
//!
//! - **The head is the last writer of camera zero's view.** At the end of `camera.view`'s chain ([`on_view`], from
//!   `debug::free_view`, after a mod's override and the free camera), with the View Third person: the newest pose the
//!   renderer's headset thread located (`host_sys::info::headset_head`, numbered) goes on top of whatever won: its yaw and
//!   pitch kept, its roll left out (3.2.0's third person), the head's turn after them and its place, metre for metre, from
//!   its eye. Not in a movie, nor out of play (the title, the file select, a load): there the game's camera is drawn as it
//!   is and the renderer shows it on the screen in the room.
//! - **The decision record**: each camera update of camera zero's view, the matrix it was given and the pose it has (0: the
//!   game's own), in a ring of [`RING`].
//! - **The lens is the eyes'**: at `camera.lens` camera zero (an event's camera too) takes the lens both eyes fit in
//!   ([`exact_angle`]), whole: no mods' factor, no override's angle, not opened for a taller picture.
//! - **The stamp**: at the fill that copies a view record for the GPU (`jitter.viewRows`), a record whose draw view is bit
//!   for bit one the ring holds is camera zero's: its pose and the projection drawn (P00, P11) go to the renderer
//!   (`host_sys::info::headset_drawn`), whose next present's picture is that pose's. The headset then shows the picture
//!   posed where that head was, and the runtime turns it to where the head is.
//!
//! - **Link's aim**: the game turns and bends his body by this view while he aims; he is given the game camera's own way
//!   ([`super::aim_turn`]).
//! - **Steady decisions**: while the head drives camera zero it asks for them ([`super::steady`]): model detail by
//!   distance and the sun's nearest shadow map steady (the Detail and Shadows mods).
//! - **Move direction**: the game moves Link by the view drawn, so with the head on it the stick follows the head; each
//!   camera update works out the turn to the way the Move direction row asks ([`super::move_dir`]).
//!
//! With the View Screen in the room (or no headset) [`on_view`] and [`on_fill`] are one relaxed load each.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use guest::GuestCtx;

use crate::debug;

/// The decisions kept for the fills to find: a fill comes a frame or two after its camera update.
pub const RING: usize = 8;

/// Seconds between the lines that say what the head does.
const SAY_NS: i64 = 10_000_000_000;

/// Third person was on at the last camera update (the fills look only then).
static ON: AtomicBool = AtomicBool::new(false);
/// The lens both eyes fit in, as the last camera update had it (two f32s' bits, 0: none: the game's lens).
static LENS_X: AtomicU32 = AtomicU32::new(0);
static LENS_Y: AtomicU32 = AtomicU32::new(0);
/// [`left_out`]'s bits.
static LEFT_OUT: AtomicU32 = AtomicU32::new(0);

/// One camera update's decision: the matrix camera zero's view was given, the head's pose it has (0: the game's own).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    /// The head's pose number (0: none).
    pub pose: u64,
    /// The view matrix written, as the f32s' bits (a fill's copy is found bit for bit).
    pub matrix: [u32; 12],
    /// The back row of the matrix the game built, before the head went on it, as the f32s' bits.
    pub own_back: [u32; 3],
    /// The head changed the game's matrix (not with no head, nor with one that left it bit for bit the same).
    pub turned: bool,
}

/// The ring of decisions and what the lines count.
struct Record {
    ring: [Option<Decision>; RING],
    next: usize,
    said_at: i64,
    /// Why the head is not on now ("" when it is), said when it changes.
    why_not: &'static str,
    fills_newest: u32,
    fills_older: u32,
    updates: u32,
}

static RECORD: Mutex<Record> = Mutex::new(Record {
    ring: [None; RING],
    next: 0,
    said_at: 0,
    why_not: "-",
    fills_newest: 0,
    fills_older: 0,
    updates: 0,
});

fn lock() -> std::sync::MutexGuard<'static, Record> {
    RECORD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The View is Third person now: the VR Headset row on and its View Third person (`headset_view`), read live. With the
/// headset off the View's line may stay in the file: nothing runs for it then.
#[must_use]
pub fn third_person() -> bool {
    host_sys::settings_link::now().is_some_and(|s| s.headset != 0 && s.headset_view == 1)
}

/// Why the game's camera is drawn as it is now, though the View is Third person: a movie, the title or the file select, a
/// map loading; `None` when the head may drive it: play, an event, the pause menu (the game's state's play, event and
/// paused modes). A long event in which Link never updates for 90 s reads as the title there, and the head lets go.
fn not_now(mode: Option<crate::state::Mode>) -> Option<&'static str> {
    use crate::state::Mode;
    if crate::video::movie_playing() {
        return Some("a movie plays");
    }
    // (back at the title its screen is seen after Link's last update; the state reads paused there for 90 s)
    let seen = crate::player::seen_ns();
    if crate::menus::title_seen_ns().is_some_and(|t| seen.is_none_or(|s| t > s)) {
        return Some("the title");
    }
    match mode {
        Some(Mode::Play | Mode::Paused | Mode::Movie) => None,
        Some(Mode::Loading) => Some("a map loads"),
        Some(Mode::Title) | None => Some("the title"),
    }
}

fn f64s<const N: usize>(v: [f32; N]) -> [f64; N] {
    v.map(f64::from)
}

/// `q`'s turn of `v` (q unit, x y z w).
#[must_use]
pub fn rotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let [x, y, z, w] = q;
    let t = [2.0 * (y * v[2] - z * v[1]), 2.0 * (z * v[0] - x * v[2]), 2.0 * (x * v[1] - y * v[0])];
    [
        v[0] + w * t[0] + y * t[2] - z * t[1],
        v[1] + w * t[1] + z * t[0] - x * t[2],
        v[2] + w * t[2] + x * t[1] - y * t[0],
    ]
}

/// The view matrix of the head on a camera: `game` the matrix that won the chain (world to view, rows right, up and back,
/// column 3 `-dot(row, eye)`), `turn` and `place` the head's in the room (x right, y up, -z ahead; metres). The camera's eye
/// and its yaw and pitch are kept, its roll left out; the head turns from there and moves from the eye along the camera's
/// level axes. `None` when the matrix is not a turn (not finite).
#[must_use]
pub fn on_head(game: &[f32; 12], turn: [f32; 4], place: [f32; 3]) -> Option<[f32; 12]> {
    let m = f64s(*game);
    let row = |r: usize| [m[r * 4], m[r * 4 + 1], m[r * 4 + 2]];
    let (right, up, back) = (row(0), row(1), row(2));
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let t = [m[3], m[7], m[11]];
    // (the eye: the rows' transpose of -t)
    let eye: [f64; 3] = core::array::from_fn(|k| -(right[k] * t[0] + up[k] * t[1] + back[k] * t[2]));
    let flat = back[0].hypot(back[2]);
    // (straight up or down: no yaw to keep, the camera's own axes)
    let base =
        if flat > 1e-4 { debug::view_axes(back[0].atan2(back[2]), back[1].atan2(flat)) } else { [right, up, back] };
    let world = |v: [f64; 3]| -> [f64; 3] {
        core::array::from_fn(|k| base[0][k] * v[0] + base[1][k] * v[1] + base[2][k] * v[2])
    };
    let q = f64s(turn);
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !(n > 0.5 && n.is_finite()) {
        return None;
    }
    let q = q.map(|v| v / n);
    let axes =
        [world(rotate(q, [1.0, 0.0, 0.0])), world(rotate(q, [0.0, 1.0, 0.0])), world(rotate(q, [0.0, 0.0, 1.0]))];
    let moved = world(f64s(place));
    let at: [f64; 3] = core::array::from_fn(|k| eye[k] + moved[k]);
    Some(debug::view_matrix(at, axes))
}

/// The vertical angle (radians) a picture of shape `ratio` (width over height) is drawn with to hold a lens of half-width
/// `tan_x` and half-height `tan_y`: the taller of the two (the renderer cuts the eyes by the P00 and P11 drawn), at most the
/// game's 140 degrees (`lens::scaled`'s, every writer's); `None` when either is no lens.
#[must_use]
pub fn exact_angle(tan_x: f32, tan_y: f32, ratio: f32) -> Option<f32> {
    let ok = |v: f32| v.is_finite() && v > 0.05 && v < 20.0;
    (ok(tan_x) && ok(tan_y) && ratio.is_finite() && ratio > 0.1)
        .then(|| (2.0 * tan_y.max(tan_x / ratio).atan()).min(crate::layout::camera::lens::ANGLE_MAX))
}

/// The angle camera zero takes at `camera.lens` while the head drives it ([`exact_angle`] at the picture's shape); `None`:
/// the game's lens and its rules.
#[must_use]
pub fn lens() -> Option<f32> {
    let (x, y) = (f32::from_bits(LENS_X.load(Ordering::Relaxed)), f32::from_bits(LENS_Y.load(Ordering::Relaxed)));
    exact_angle(x, y, super::lens::picture())
}

/// The share of the picture's height, at its top, that is not drawn while the head drives the camera: neither eye is shown
/// it, and the window shows the rest (docs/dev/reference/headset.md#the-rows-no-eye-is-shown). 0 with none. The last camera
/// update's: paused, when there is none, it stays while the window shows the menu's picture whole.
#[must_use]
pub fn left_out() -> f32 {
    f32::from_bits(LEFT_OUT.load(Ordering::Relaxed))
}

/// The share the camera update now has ([`left_out`]).
pub(crate) fn set_left_out(share: f32) {
    LEFT_OUT.store(share.to_bits(), Ordering::Relaxed);
}

/// A test's turn at [`left_out`], which is the process's: the tests that set it hold one from their first look at it to
/// their last (plain `cargo test` runs them on threads). Dropped, a failed test's too, it puts back the share it found.
#[cfg(test)]
pub(crate) struct LeftOutTurn {
    found: f32,
    _alone: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl LeftOutTurn {
    pub(crate) fn take() -> Self {
        static TURNS: Mutex<()> = Mutex::new(());
        let alone = crate::lock(&TURNS);
        Self { found: left_out(), _alone: alone }
    }
}

#[cfg(test)]
impl Drop for LeftOutTurn {
    fn drop(&mut self) {
        // (still alone: the lock goes after this)
        set_left_out(self.found);
    }
}

/// The lens the next camera updates take (`None`: the game's); said once when the eyes' lens is wider than the game takes.
pub(super) fn set_lens(lens: Option<(f32, f32)>) {
    static SAID: AtomicBool = AtomicBool::new(false);
    let (x, y) = lens.unwrap_or((0.0, 0.0));
    LENS_X.store(x.to_bits(), Ordering::Relaxed);
    LENS_Y.store(y.to_bits(), Ordering::Relaxed);
    let wanted = 2.0 * y.max(x / super::lens::picture()).atan();
    if lens.is_some() && wanted > crate::layout::camera::lens::ANGLE_MAX && !SAID.swap(true, Ordering::Relaxed) {
        host_sys::log::warn(&format!(
            "camera: third person: the eyes' lens wants {:.0} degrees up and down, more than the game's 140: drawn at 140, \
             the eyes' outer edges black",
            wanted.to_degrees()
        ));
    }
}

fn bits(m: &[f32; 12]) -> [u32; 12] {
    m.map(f32::to_bits)
}

/// A view matrix's back row (the way it looks away from), as the f32s' bits.
fn back_of(m: &[u32; 12]) -> [u32; 3] {
    [m[8], m[9], m[10]]
}

/// The decision `d` kept (the oldest let go).
fn keep(r: &mut Record, d: Decision) {
    let at = r.next % RING;
    r.ring[at] = Some(d);
    r.next = r.next.wrapping_add(1);
}

/// The newest decision kept.
fn newest(r: &Record) -> Option<Decision> {
    r.ring[(r.next + RING - 1) % RING]
}

/// The view drawn while the head drives the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Drawn {
    /// Where it is drawn from: the middle between the eyes.
    pub(crate) eye: [f32; 3],
    /// Its right, a unit vector.
    pub(crate) right: [f32; 3],
    /// Its up, a unit vector.
    pub(crate) up: [f32; 3],
}

fn drawn_of(d: Decision) -> Option<Drawn> {
    let m = f32s(&d.matrix);
    let row = |r: usize| [m[4 * r], m[4 * r + 1], m[4 * r + 2]];
    let eye = core::array::from_fn(|i| -(0..3).map(|r| row(r)[i] * m[4 * r + 3]).sum::<f32>());
    (d.pose != 0 && m.iter().all(|v| v.is_finite())).then(|| Drawn { eye, right: row(0), up: row(1) })
}

/// The newest view the head drove, `None` while the picture is the game's own camera's (the View is not Third person, no
/// head, a movie, the title, a load).
pub(crate) fn drawn() -> Option<Drawn> {
    if !third_person() {
        return None;
    }
    drawn_of(newest(&lock())?)
}

/// A view kept as the newest drawn, for a neighbour's tests.
#[cfg(test)]
pub(crate) fn draw_for_tests(pose: u64, matrix: &[f32; 12]) {
    let matrix = bits(matrix);
    keep(&mut lock(), Decision { pose, matrix, own_back: back_of(&matrix), turned: pose != 0 });
}

/// The pose a fill's draw view `matrix` was drawn with: the newest decision it is bit for bit (`Some(pose)`, 0 the game's
/// own), and whether that is the newest one; `None` when it is none of them (another view's record).
#[must_use]
fn find(r: &Record, matrix: &[u32; 12]) -> Option<(u64, bool)> {
    (1..=RING).find_map(|back| {
        let at = (r.next + RING - back) % RING;
        r.ring[at].filter(|d| d.matrix == *matrix).map(|d| (d.pose, back == 1))
    })
}

/// [`own_back`] in `r`: the newest decision with that row has the word, and one the head left as it was says it is the
/// game's own, whatever an older one wrote.
#[must_use]
fn own_back_in(r: &Record, row: [f32; 3]) -> Option<[f32; 3]> {
    let row = row.map(f32::to_bits);
    (1..=RING)
        .filter_map(|back| r.ring[(r.next + RING - back) % RING])
        .find(|d| back_of(&d.matrix) == row)
        .filter(|d| d.turned)
        .map(|d| d.own_back.map(f32::from_bits))
}

/// For a view matrix's back row the game has just read: the game camera's own at the same update, when `row` is bit for bit
/// one the head wrote. `None`: it is not the head's (the View is not Third person, no head, another camera's view).
#[must_use]
pub(super) fn own_back(row: [f32; 3]) -> Option<[f32; 3]> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    own_back_in(&lock(), row)
}

/// Whether no fill has found a camera update since the last line, when one should have: a fill comes a frame or two after
/// its update, so not before more updates than the ring keeps (the first ones after the title or a load have none yet).
#[must_use]
fn fills_missing(r: &Record) -> bool {
    r.said_at != 0 && r.updates as usize > RING && r.fills_newest + r.fills_older == 0
}

/// One camera update's decision: `game` the matrix that won the chain, `head` the head now (`None`: none, or not now),
/// `newest` the decision before. The matrix to write (`None`: the view stays as it is) and the decision to keep. A matrix
/// that is bit for bit one the head changed is the head's already (the site run again before the game built the view anew):
/// it is that decision again, never the head on top of itself. One the head left as it was is still the game's, which a
/// still camera builds again: the head now goes on it.
#[must_use]
fn decide(
    game: &[f32; 12],
    head: Option<&host_sys::info::HeadsetHead>,
    newest: Option<Decision>,
) -> (Option<[f32; 12]>, Decision) {
    if let Some(d) = newest.filter(|d| d.turned && d.matrix == bits(game) && head.is_some()) {
        return (None, d);
    }
    let own_back = back_of(&bits(game));
    match head.and_then(|h| on_head(game, h.turn, h.place).map(|m| (h.pose, m))) {
        Some((pose, m)) => (Some(m), Decision { pose, matrix: bits(&m), own_back, turned: bits(&m) != bits(game) }),
        None => (None, Decision { pose: 0, matrix: bits(game), own_back, turned: false }),
    }
}

/// Whether a camera update's decision asks for steady decisions ([`super::steady`]): the head's pose is on camera zero,
/// whether or not it changed the game's matrix (a head at rest that leaves every bit as it was still drives the
/// camera). The game's own camera (pose 0: no head, not now, or a head that is no turn) asks nothing.
#[must_use]
fn asks_steady(d: &Decision) -> bool {
    d.pose != 0
}

/// `camera.view`'s last writer (`debug::free_view`, before the matrix is recorded for the mods): with the View Third person,
/// the head on camera zero's view at `view`, and the decision kept for the fills.
pub fn on_view(view: u64) {
    let third = third_person();
    let was = ON.swap(third, Ordering::Relaxed);
    if !third {
        if was {
            set_lens(None);
            set_left_out(0.0);
            super::steady::stop();
            super::move_dir::stop("off: the View is not Third person");
            lock().why_not = "-";
        }
        return;
    }
    let out = view + crate::layout::debug::VIEW_MATRIX;
    let Some(game) = debug::read_matrix(out) else { return };
    let mode = crate::state::read().map(|s| s.mode);
    let why = not_now(mode);
    let head = if why.is_none() { host_sys::info::headset_head() } else { None };
    let before = newest(&lock());
    let (write, d) = decide(&game, head.as_ref(), before);
    if let Some(m) = &write {
        debug::write_matrix(out, m);
    }
    set_lens(head.filter(|_| d.pose != 0).map(|h| (h.tan_x, h.tan_y)));
    set_left_out(head.filter(|_| d.pose != 0).map_or(0.0, |h| h.left_out));
    let now = host_sys::time::now_ns();
    if asks_steady(&d) {
        super::steady::posed(now);
    }
    // (the left stick's turn, from the view drawn to the way the Move direction row asks: when the site ran again over the
    // head's matrix, which is no game camera, the turn worked out last is asked again if it still may be)
    let views = match &write {
        Some(m) => Some((&game, m)),
        None if d.pose == 0 => Some((&game, &game)),
        None => None,
    };
    super::move_dir::on_update(views, head.as_ref().filter(|_| d.pose != 0), mode, now);
    // (what the head does: when it changes, and every SAY_NS while it drives; said once the lock is let go)
    let why_not = why.unwrap_or(if d.pose != 0 { "" } else { "the headset gives no pose" });
    let mut say = Vec::new();
    {
        let mut r = lock();
        keep(&mut r, d);
        r.updates += 1;
        if why_not != r.why_not {
            r.why_not = why_not;
            say.push((
                false,
                if why_not.is_empty() {
                    "camera: third person: the head on camera zero".to_owned()
                } else {
                    format!("camera: third person: the game's own camera: {why_not}")
                },
            ));
        }
        if now - r.said_at >= SAY_NS {
            if let (Some(h), true) = (head, d.pose != 0) {
                let (yaw, pitch) = turned(&game, &f32s(&d.matrix));
                say.push((false, format!(
                    "camera: third person: pose {}: the camera turned {yaw:+.1} degrees and pitched {pitch:+.1} from the \
                     game's; the head at {:+.2} {:+.2} {:+.2} m; lens {:.3} x {:.3}; {} updates, {} fills found the newest, {} \
                     an older one",
                    h.pose, h.place[0], h.place[1], h.place[2], h.tan_x, h.tan_y, r.updates, r.fills_newest, r.fills_older,
                )));
                if fills_missing(&r) {
                    say.push((
                        true,
                        "camera: third person: no fill of camera zero's view found its camera update in 10 s: \
                                     its pictures have no pose and show on the screen in the room"
                            .to_owned(),
                    ));
                }
            }
            r.said_at = now;
            r.updates = 0;
            r.fills_newest = 0;
            r.fills_older = 0;
        }
    }
    for (warn, line) in say {
        if warn { host_sys::log::warn(&line) } else { host_sys::log::info(&line) }
    }
}

fn f32s(b: &[u32; 12]) -> [f32; 12] {
    b.map(f32::from_bits)
}

/// How far the drawn view's forward is turned from the game's, degrees: about the world's up (left positive) and up
/// (positive) from level.
#[must_use]
pub fn turned(game: &[f32; 12], drawn: &[f32; 12]) -> (f64, f64) {
    let fwd = |m: &[f32; 12]| [-f64::from(m[8]), -f64::from(m[9]), -f64::from(m[10])];
    let (a, b) = (fwd(game), fwd(drawn));
    let yaw = |v: [f64; 3]| (-v[0]).atan2(-v[2]);
    let pitch = |v: [f64; 3]| v[1].atan2(v[0].hypot(v[2]));
    let mut dy = (yaw(b) - yaw(a)).to_degrees();
    if dy > 180.0 {
        dy -= 360.0;
    } else if dy < -180.0 {
        dy += 360.0;
    }
    (dy, (pitch(b) - pitch(a)).to_degrees())
}

/// The pose of the view record at `record` (its draw view, the 3x4 at +0x00, bit for bit a decision's: camera zero's), and
/// whether it is the newest decision's; counted for the 10 s line. `None`: another view's record.
fn record_pose(record: u64) -> Option<(u64, bool)> {
    let m = debug::read_matrix(record)?;
    let mut r = lock();
    let found = find(&r, &bits(&m));
    match found {
        Some((_, true)) => r.fills_newest += 1,
        Some((_, false)) => r.fills_older += 1,
        None => {}
    }
    found
}

/// `jitter.viewRows`, after the projection's rows are in their registers (`rows`: row 0's and row 1's; x28 the view record):
/// a record of camera zero tells the renderer its pose and the lens drawn. (`jitter.viewRowX` and `viewRowY` load the rows
/// again for a second block of the same fill: the record was told here)
pub fn on_fill(g: &mut GuestCtx<'_>, record: u64, rows: (Option<usize>, Option<usize>)) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let (Some(r0), Some(r1)) = rows else { return };
    let Some((pose, _)) = record_pose(record) else { return };
    // (P00 is row 0's first lane, P11 row 1's second: the low and high halves of their registers' low 64 bits)
    let p00 = f32::from_bits(g.vreg(r0)[0] as u32);
    let p11 = f32::from_bits((g.vreg(r1)[0] >> 32) as u32);
    host_sys::info::headset_drawn(pose, p00, p11);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEG: f64 = core::f64::consts::PI / 180.0;

    /// A turn of `deg` degrees about the axis (x, y, z), as x y z w.
    fn about(axis: [f64; 3], deg: f64) -> [f32; 4] {
        let (s, c) = (deg * DEG / 2.0).sin_cos();
        [(axis[0] * s) as f32, (axis[1] * s) as f32, (axis[2] * s) as f32, c as f32]
    }

    /// The game's camera: at (10, 2, -5), looking 15 degrees down (`view_axes` takes its back axis's yaw and pitch: 40
    /// degrees, 15 up).
    fn game() -> [f32; 12] {
        debug::view_matrix([10.0, 2.0, -5.0], debug::view_axes(40.0 * DEG, 15.0 * DEG))
    }

    fn eye_of(m: &[f32; 12]) -> [f64; 3] {
        let m = f64s(*m);
        core::array::from_fn(|k| -(m[k] * m[3] + m[4 + k] * m[7] + m[8 + k] * m[11]))
    }

    fn close(a: f64, b: f64, what: &str) {
        assert!((a - b).abs() < 1e-3, "{what}: expected {b:.4}, seen {a:.4}");
    }

    #[test]
    fn the_shared_layers_are_told_the_rows_left_out() {
        use game_api::CameraGame;
        let _turn = LeftOutTurn::take();
        assert_eq!(crate::Game.left_out(), 0.0, "none without a headset");
        set_left_out(0.147);
        assert_eq!(crate::Game.left_out(), 0.147);
    }

    #[test]
    fn a_still_head_draws_the_games_camera() {
        let m = on_head(&game(), [0.0, 0.0, 0.0, 1.0], [0.0; 3]).expect("a view");
        for (k, (a, b)) in m.iter().zip(game()).enumerate() {
            close(f64::from(*a), f64::from(b), &format!("the matrix's value {k}"));
        }
    }

    #[test]
    fn the_head_turned_left_turns_the_camera_left_by_as_much() {
        let level = debug::view_matrix([10.0, 2.0, -5.0], debug::view_axes(40.0 * DEG, 0.0));
        let m = on_head(&level, about([0.0, 1.0, 0.0], 30.0), [0.0; 3]).expect("a view");
        let (yaw, pitch) = turned(&level, &m);
        close(yaw, 30.0, "a level camera: the camera's turn left, degrees");
        close(pitch, 0.0, "a level camera: no pitch");
        for (k, at) in [10.0, 2.0, -5.0].into_iter().enumerate() {
            close(eye_of(&m)[k], at, &format!("the eye stays where the game put it, axis {k}"));
        }
        // (on the game's camera pitched down 15 degrees the head turns about the camera's own up, tilted with it: its
        // forward turns atan(tan 30 / cos 15) round the world's up, and rises toward level a little)
        let m = on_head(&game(), about([0.0, 1.0, 0.0], 30.0), [0.0; 3]).expect("a view");
        let (yaw, pitch) = turned(&game(), &m);
        close(
            yaw,
            ((30.0 * DEG).tan() / (15.0 * DEG).cos()).atan().to_degrees(),
            "a pitched camera: the turn left, degrees",
        );
        assert!(pitch > 0.0 && pitch < 5.0, "a pitched camera: the pitch a little nearer level, seen {pitch:+.2}");
    }

    #[test]
    fn the_head_pitched_up_pitches_the_camera_up() {
        let m = on_head(&game(), about([1.0, 0.0, 0.0], 20.0), [0.0; 3]).expect("a view");
        let (yaw, pitch) = turned(&game(), &m);
        close(pitch, 20.0, "the camera's pitch up, degrees");
        close(yaw, 0.0, "no turn left or right");
    }

    #[test]
    fn the_games_roll_is_left_out() {
        // (the game's camera rolled 25 degrees about its forward: the head's view is level)
        let base = debug::view_axes(40.0 * DEG, 15.0 * DEG);
        let rolled = game_api::camera::rolled(base, 25.0);
        let m =
            on_head(&debug::view_matrix([10.0, 2.0, -5.0], rolled), [0.0, 0.0, 0.0, 1.0], [0.0; 3]).expect("a view");
        let right_y = f64::from(m[1]);
        close(right_y, 0.0, "the right axis is level (its height)");
    }

    #[test]
    fn the_head_moved_right_moves_the_eye_along_the_cameras_right() {
        let m = on_head(&game(), [0.0, 0.0, 0.0, 1.0], [0.25, 0.0, 0.0]).expect("a view");
        let (a, b) = (eye_of(&game()), eye_of(&m));
        let right = debug::view_axes(40.0 * DEG, 15.0 * DEG)[0];
        for k in 0..3 {
            close(b[k] - a[k], 0.25 * right[k], &format!("the eye's move along the camera's right, axis {k}"));
        }
    }

    #[test]
    fn no_turn_no_view() {
        assert_eq!(on_head(&game(), [0.0; 4], [0.0; 3]), None, "a turn of length 0 is none");
        let mut bad = game();
        bad[5] = f32::NAN;
        assert_eq!(on_head(&bad, [0.0, 0.0, 0.0, 1.0], [0.0; 3]), None, "a matrix not finite is none");
    }

    #[test]
    fn the_lens_holds_both_eyes_whatever_the_pictures_shape() {
        // (Quest 3-like: 52 degrees out, 55 down: tangents 1.28 and 1.43)
        let (x, y) = (1.28_f32, 1.43_f32);
        let tall = exact_angle(x, y, 2064.0 / 2208.0).expect("a lens");
        let half = f64::from((tall / 2.0).tan());
        close(half, 1.43, "a tall picture's half-height is the eyes' (its width then holds 1.34)");
        let narrow = exact_angle(x, y, 0.75).expect("a lens");
        close(f64::from((narrow / 2.0).tan()) * 0.75, 1.28, "a narrower picture's half-width is the eyes'");
        assert_eq!(exact_angle(0.0, y, 1.0), None, "no lens: the game's");
        assert_eq!(exact_angle(x, f32::NAN, 1.0), None);
    }

    #[test]
    fn a_fill_finds_the_decision_its_matrix_is() {
        let mut r = Record {
            ring: [None; RING],
            next: 0,
            said_at: 0,
            why_not: "",
            fills_newest: 0,
            fills_older: 0,
            updates: 0,
        };
        let a = bits(&game());
        let b = bits(&on_head(&game(), about([0.0, 1.0, 0.0], 5.0), [0.0; 3]).expect("a view"));
        keep(&mut r, Decision { pose: 0, matrix: a, own_back: back_of(&a), turned: false });
        keep(&mut r, Decision { pose: 7, matrix: b, own_back: back_of(&a), turned: true });
        assert_eq!(find(&r, &b), Some((7, true)), "the newest decision's matrix: its pose, the newest");
        assert_eq!(find(&r, &a), Some((0, false)), "the one before: the game's own (pose 0), an older one");
        let mut other = a;
        other[3] ^= 1;
        assert_eq!(find(&r, &other), None, "a matrix one bit off is another view's: none");
        for p in 8..8 + RING as u64 {
            keep(&mut r, Decision { pose: p, matrix: [p as u32; 12], own_back: back_of(&a), turned: true });
        }
        assert_eq!(find(&r, &b), None, "a decision past the ring is let go");
    }

    fn head(pose: u64, deg: f64) -> host_sys::info::HeadsetHead {
        host_sys::info::HeadsetHead {
            pose,
            turn: about([0.0, 1.0, 0.0], deg),
            place: [0.0; 3],
            tan_x: 1.3,
            tan_y: 1.4,
            left_out: 0.0,
        }
    }

    #[test]
    fn only_a_camera_update_the_head_drove_asks_for_steady_decisions() {
        let (_, game_only) = decide(&game(), None, None);
        assert!(!asks_steady(&game_only), "no head: expected no ask, seen one");
        let (_, headed) = decide(&game(), Some(&head(41, 20.0)), None);
        assert!(asks_steady(&headed), "the head on camera zero (pose 41): expected an ask, seen none");
        let own = bits(&game());
        let at_rest = Decision { pose: 43, matrix: own, own_back: back_of(&own), turned: false };
        assert!(
            asks_steady(&at_rest),
            "a head at rest that left the game's matrix bit for bit (pose 43): expected an ask"
        );
        let mut broken = game();
        broken[0] = f32::NAN;
        let (_, refused) = decide(&broken, Some(&head(42, 20.0)), None);
        assert!(!asks_steady(&refused), "a head that could not be put on the view (pose 0): expected no ask, seen one");
    }

    #[test]
    fn a_camera_update_with_no_head_keeps_the_games_view_as_pose_0() {
        let (write, d) = decide(&game(), None, None);
        assert_eq!(write, None, "no head: expected the view left as it is, seen a write");
        assert_eq!(
            d,
            Decision { pose: 0, matrix: bits(&game()), own_back: back_of(&bits(&game())), turned: false },
            "no head: expected the game's matrix as pose 0"
        );
    }

    #[test]
    fn a_camera_update_with_a_head_writes_it_and_keeps_its_pose() {
        let (write, d) = decide(&game(), Some(&head(41, 20.0)), None);
        let m = write.expect("a head: expected the head's view written");
        assert_eq!(
            d,
            Decision { pose: 41, matrix: bits(&m), own_back: back_of(&bits(&game())), turned: true },
            "the decision is the pose and the matrix written"
        );
        // (on the game's camera looking 15 degrees down a head turn of 20 turns it atan(tan 20 / cos 15) round the world's up)
        let want = ((20.0 * DEG).tan() / (15.0 * DEG).cos()).atan().to_degrees();
        close(turned(&game(), &m).0, want, "written turned left by the head, degrees");
    }

    #[test]
    fn the_view_drawn_is_told_only_while_the_head_drives_it() {
        let (_, d) = decide(&game(), Some(&head(41, 20.0)), None);
        let seen = drawn_of(d).expect("a pose: the view drawn");
        for (eye, want) in seen.eye.into_iter().zip(eye_of(&f32s(&d.matrix))) {
            close(f64::from(eye), want, "its eye");
        }
        assert_eq!(seen.right, core::array::from_fn(|i| f32::from_bits(d.matrix[i])), "its right, the first row");
        let (_, own) = decide(&game(), None, None);
        assert_eq!(drawn_of(own), None, "the game's own camera: none");
    }

    #[test]
    fn a_row_the_head_wrote_gives_the_game_cameras_way_at_the_same_update() {
        let back = |m: &[f32; 12]| [m[8], m[9], m[10]];
        let mut r = Record {
            ring: [None; RING],
            next: 0,
            said_at: 0,
            why_not: "",
            fills_newest: 0,
            fills_older: 0,
            updates: 0,
        };
        // (the game's camera turns between two updates, the head turned 20 degrees and then 60)
        let (one, two) = (game(), debug::view_matrix([10.0, 2.0, -5.0], debug::view_axes(75.0 * DEG, 0.0)));
        let (drawn_one, d) = decide(&one, Some(&head(41, 20.0)), None);
        keep(&mut r, d);
        let (drawn_two, d) = decide(&two, Some(&head(42, 60.0)), Some(d));
        keep(&mut r, d);
        let (drawn_one, drawn_two) = (drawn_one.expect("written"), drawn_two.expect("written"));
        close(turned(&two, &drawn_two).0, 60.0, "the case itself: the head looks to the side, degrees");
        assert_eq!(own_back_in(&r, back(&drawn_two)), Some(back(&two)), "the newest update's: its own camera's way");
        assert_eq!(own_back_in(&r, back(&drawn_one)), Some(back(&one)), "the one before: its own, not the newest's");
        // (the site run again over the head's matrix keeps the way the game's camera had)
        let (_, again) = decide(&drawn_two, Some(&head(43, 10.0)), Some(d));
        keep(&mut r, again);
        assert_eq!(own_back_in(&r, back(&drawn_two)), Some(back(&two)), "the same update again: the same way");
    }

    /// The head looks to the side, then the tracking drops as the game's camera comes to look exactly that way: the row is
    /// the game's own now, and his aim is not sent back to where the camera looked before.
    #[test]
    fn a_row_the_head_wrote_once_is_the_games_own_when_its_camera_looks_that_way_later() {
        let back = |m: &[f32; 12]| [m[8], m[9], m[10]];
        let mut r = Record {
            ring: [None; RING],
            next: 0,
            said_at: 0,
            why_not: "",
            fills_newest: 0,
            fills_older: 0,
            updates: 0,
        };
        let (drawn, turned) = decide(&game(), Some(&head(41, 20.0)), None);
        let drawn = drawn.expect("written");
        keep(&mut r, turned);
        assert_eq!(own_back_in(&r, back(&drawn)), Some(back(&game())), "the head's row: the camera's own way");
        let (write, lost) = decide(&drawn, None, Some(turned));
        assert_eq!((write, lost.pose, lost.turned), (None, 0, false), "the case itself: no head, the same row");
        keep(&mut r, lost);
        assert_eq!(own_back_in(&r, back(&drawn)), None, "the newest with that row is the game's own: expected none");
        // (the head back, looking to the side of that: its row has the camera's new way)
        let (again, d) = decide(&drawn, Some(&head(42, 30.0)), Some(lost));
        keep(&mut r, d);
        assert_eq!(own_back_in(&r, back(&again.expect("written"))), Some(back(&drawn)));
    }

    #[test]
    fn a_row_the_head_did_not_write_gives_none() {
        let back = |m: &[f32; 12]| [m[8], m[9], m[10]];
        let mut r = Record {
            ring: [None; RING],
            next: 0,
            said_at: 0,
            why_not: "",
            fills_newest: 0,
            fills_older: 0,
            updates: 0,
        };
        assert_eq!(own_back_in(&r, back(&game())), None, "no camera update yet: expected none");
        keep(&mut r, decide(&game(), None, None).1);
        assert_eq!(own_back_in(&r, back(&game())), None, "no head on the camera: expected none");
        let (_, d) = decide(&game(), Some(&head(41, 20.0)), None);
        keep(&mut r, d);
        let mut other = back(&f32s(&d.matrix));
        other[0] = f32::from_bits(other[0].to_bits() ^ 1);
        assert_eq!(own_back_in(&r, other), None, "a row one bit off is another camera's: expected none");
    }

    #[test]
    fn the_head_is_never_put_on_its_own_view_twice() {
        // (the site run again before the game built the view anew: the view holds the head's matrix already)
        let (m, first) = decide(&game(), Some(&head(41, 20.0)), None);
        let m = m.expect("written");
        let (write, again) = decide(&m, Some(&head(42, 20.0)), Some(first));
        assert_eq!(write, None, "expected no second write on the head's own matrix, seen one");
        assert_eq!(again, first, "expected the decision before again (pose 41), seen pose {}", again.pose);
        // (the game's own matrix the next update: the head goes on it again)
        let (write, next) = decide(&game(), Some(&head(42, 20.0)), Some(first));
        assert!(
            write.is_some() && next.pose == 42,
            "the game's view anew: expected pose 42 written, seen {}",
            next.pose
        );
    }

    #[test]
    fn a_head_that_starts_straight_ahead_of_a_still_camera_turns_it_when_it_turns() {
        // (a level camera at the origin looking along -z: a head at rest leaves its view bit for bit the same)
        let still = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let still = on_head(&still, head(1, 0.0).turn, [0.0; 3]).expect("a view");
        let (m, first) = decide(&still, Some(&head(41, 0.0)), None);
        assert_eq!(m.map(|m| bits(&m)), Some(bits(&still)), "the case itself: a head at rest that changes no bit");
        // (the game builds the same view the next update, and the head has turned 20 degrees left)
        let (write, next) = decide(&still, Some(&head(42, 20.0)), Some(first));
        assert_eq!(next.pose, 42, "the head turned over a still camera: expected its new pose, 42");
        let m = write.expect("the head turned over a still camera: expected its view written, seen none");
        close(turned(&still, &m).0, 20.0, "the camera turned left by the head, degrees");
    }

    /// The warning that no fill found a camera update, for (updates, fills that found one) since the last line.
    #[test]
    fn missing_fills_are_warned_of_only_once_there_were_updates_for_them_to_find() {
        let warned = |said_at: i64, updates: u32, fills: u32| {
            fills_missing(&Record {
                ring: [None; RING],
                next: 0,
                said_at,
                why_not: "",
                fills_newest: fills,
                fills_older: 0,
                updates,
            })
        };
        assert!(!warned(1, 1, 0), "the first update after a minute at the title: its fill has not come yet");
        assert!(!warned(1, RING as u32, 0), "the ring's worth of updates: a fill may still come");
        assert!(warned(1, 600, 0), "10 s of updates and no fill found one: warned");
        assert!(!warned(1, 600, 1200), "10 s of updates and their fills: nothing to warn of");
        assert!(!warned(0, 600, 0), "the first line of a run counts from no line before it");
    }

    #[test]
    fn a_fill_of_camera_zeros_record_finds_its_pose_and_another_records_none() {
        use host_sys::fake;
        fake::reset();
        let (record, other) = (0x9100_0000_u64, 0x9100_1000_u64);
        fake::map(record, 0x2000);
        let (m, d) = decide(&game(), Some(&head(7, 10.0)), None);
        let m = m.expect("written");
        {
            let mut r = lock();
            *r = Record {
                ring: [None; RING],
                next: 0,
                said_at: 0,
                why_not: "-",
                fills_newest: 0,
                fills_older: 0,
                updates: 0,
            };
            keep(&mut r, d);
        }
        for (i, v) in m.iter().enumerate() {
            fake::write_u32(record + 4 * i as u64, v.to_bits());
            fake::write_u32(other + 4 * i as u64, (v + 1.0).to_bits());
        }
        assert_eq!(record_pose(record), Some((7, true)), "camera zero's record: expected pose 7, the newest");
        assert_eq!(record_pose(other), None, "another view's record: expected none");
        let r = lock();
        assert_eq!((r.fills_newest, r.fills_older), (1, 0), "counted for the line: one fill found the newest");
    }
}
