//! Third person's Move direction (docs/dev/reference/headset.md#move-direction): which way the left stick's forward moves
//! Link while the head drives the camera.
//!
//! The game moves Link by the view it draws: with the head on camera zero ([`super::head`]) his forward is where the head
//! looks, not where the game's camera does. So the stick is turned from the drawn view's way to the one the row asks for:
//!
//! - **Camera** (the row's default): the game camera's own forward, as on a screen: the head's turn taken back.
//! - **Headset**: where the head faces, its yaw alone (looking down at Link's feet does not change it).
//! - **Controller**: where the left VR controller points, its yaw alone, wherever the head looks.
//!
//! Yaw only: the head's or the controller's heading on the room's floor, its pitch and roll left out; nearly straight up or
//! down there is none, and the last one holds. At each camera update of camera zero ([`on_update`], from
//! [`super::head::on_view`]) the heading is put on the game's camera as the head is ([`super::head::on_head`], a turn
//! about the room's up alone), and the stick's turn ([`turn`]) is the angle round the world's up from the drawn view's
//! forward to that one ([`super::head::turned`] of each against the game's).
//!
//! The host turns the stick at each player's read (host/nn_hid.c `npad_states`, every source's: a pad's, the VR
//! controllers', the keys'; after the mods' controller, before a recording), with neither Insert nor a game menu up, until
//! the turn lapses [`LIVE_NS`] after the last update asked for it.
//! Only while the head is on camera zero, the game's state is play (no event: cutscenes and conversations, whose choices
//! take the stick; no load, nor the title or the file select), no game menu is up and the stick moves Link by the camera:
//! while the player camera follows him (not on a ladder, nor on Epona), and while he aims a weapon if it did just before,
//! where another camera draws and the stick still walks him by it. Elsewhere the stick is the game's, as the drawn view has it.

use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::shot_line::{self, Aimed};
use crate::state::Mode;

/// How long one update's turn holds at the host: the next update asks again (the game updates its camera 20 to 60 times a
/// second), and when updates stop (a load, the title) the stick is the game's again by itself.
pub const LIVE_NS: i64 = 250_000_000;

/// Seconds between the lines that say what the stick does while it is turned.
const SAY_NS: i64 = 10_000_000_000;

/// A forward whose part along the floor is shorter than this (pointing within about 6 degrees of straight up or down) has no
/// heading: the last one holds.
const FLAT_MIN: f64 = 0.1;

/// The Move direction row (`headset_move`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The game's camera (0, the default): the head's turn taken back.
    Camera,
    /// The head's yaw (1).
    Headset,
    /// The left VR controller's yaw (2).
    Controller,
}

impl Source {
    /// The row's value as a source (an unknown one: Camera).
    #[must_use]
    pub fn of(v: i32) -> Self {
        match v {
            1 => Source::Headset,
            2 => Source::Controller,
            _ => Source::Camera,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Source::Camera => "Camera",
            Source::Headset => "Headset",
            Source::Controller => "Controller",
        }
    }
}

/// The row now, read live (Camera with no settings yet).
#[must_use]
pub fn source() -> Source {
    host_sys::settings_link::now().map_or(Source::Camera, |s| Source::of(s.headset_move))
}

/// The heading of a turn (x y z w, the room's: x right, y up, -z ahead) on the room's floor: radians round the room's up
/// from ahead, left positive. Its pitch and roll are left out; `None` when it points nearly straight up or down, or is no
/// turn.
#[must_use]
pub fn heading(q: [f32; 4]) -> Option<f64> {
    let q = q.map(f64::from);
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !(n > 0.5 && n.is_finite()) {
        return None;
    }
    let ahead = super::head::rotate(q.map(|v| v / n), [0.0, 0.0, -1.0]);
    (ahead[0].hypot(ahead[2]) >= FLAT_MIN).then(|| (-ahead[0]).atan2(-ahead[2]))
}

/// The world yaw (radians, left positive) of a view's forward from the game camera's `game` (its view matrix); `None`
/// when either is no camera.
fn yaw_from(game: &[f32; 12], view: &[f32; 12]) -> Option<f64> {
    let (yaw, _) = super::head::turned(game, view);
    yaw.is_finite().then(|| yaw.to_radians())
}

/// An angle (radians) brought within -pi to pi.
fn wrapped(a: f64) -> f64 {
    let t = core::f64::consts::TAU;
    a - t * ((a + t / 2.0) / t).floor()
}

/// The stick's turn (radians, left positive): from the way the drawn view `drawn` faces to the way the row asks for, both
/// round the world's up. `heading` the room's heading wanted (radians), put on the game's camera `game` as the head is, a
/// turn about the room's up alone; `None`: the game camera's own forward (Camera). `None` when a matrix is no camera.
#[must_use]
pub fn turn(game: &[f32; 12], drawn: &[f32; 12], heading: Option<f64>) -> Option<f64> {
    let wanted = match heading {
        None => 0.0,
        Some(h) => {
            let (s, c) = (h / 2.0).sin_cos();
            yaw_from(game, &super::head::on_head(game, [0.0, s as f32, 0.0, c as f32], [0.0; 3])?)?
        }
    };
    Some(wrapped(wanted - yaw_from(game, drawn)?))
}

/// The player camera's state (`layout::camera::PLAYER_CAMERA_STATE`) at its last update, and when (the host's clock): a
/// ladder and an aim leave it in another state while another camera draws.
static PLAYER_STATE: AtomicU64 = AtomicU64::new(0);
static PLAYER_AT: AtomicI64 = AtomicI64::new(0);

/// `camera.update`'s call: the player camera at `cam`, before its update: its state kept for [`on_update`]. Only with the
/// View Third person (read as [`super::head::on_view`] reads it): flat play keeps nothing.
pub fn player_camera(cam: u64) {
    if !super::head::third_person() {
        return;
    }
    if let Some(state) = crate::layout::camera::PLAYER_CAMERA_STATE.read(cam) {
        PLAYER_STATE.store(u64::from(state), Ordering::Relaxed);
        PLAYER_AT.store(host_sys::time::now_ns(), Ordering::Relaxed);
    }
}

/// Whether the player camera follows Link now (its state one of `PLAYER_CAMERA_FREE`: by itself, or turned by the
/// player) as its last update within [`LIVE_NS`] had it.
fn following(now: i64) -> bool {
    let state = PLAYER_STATE.load(Ordering::Relaxed);
    now - PLAYER_AT.load(Ordering::Relaxed) < LIVE_NS
        && crate::layout::camera::PLAYER_CAMERA_FREE.iter().any(|s| u64::from(*s) == state)
}

/// What Link aims now, if anything.
fn aimed() -> Option<Aimed> {
    shot_line::aimed(crate::player::now_actor_copied()?)
}

/// How long after an aim on foot, the camera not back behind him yet, the next one is still on foot: between two shots.
const BETWEEN_SHOTS_NS: i64 = 2_000_000_000;

/// How long the camera's hand-over to an aim may take: a few updates in which it follows him no more and he aims nothing
/// yet. (None in the runs measured, at 60 a second: no update was left out as he drew the bow.) Far less than getting on
/// Epona takes.
const HAND_OVER_NS: i64 = 100_000_000;

/// Whether the player camera followed Link just before he aimed: on foot it did, on Epona it does not.
#[derive(Debug, Clone, Copy)]
struct Before {
    /// How long he may yet be neither followed nor aiming (played time) and still be as he was: 0 for not at all.
    left: i64,
    /// The last update.
    at: i64,
}

impl Before {
    /// Not followed.
    const NEVER: Self = Self { left: 0, at: 0 };

    /// One update in the game's state `mode`, a game menu up or not, the camera `following` him or not: whether he aims
    /// (asked only in play, when it matters) and it followed him before.
    fn update(
        &mut self,
        now: i64,
        mode: Option<Mode>,
        menu_up: bool,
        following: bool,
        aimed: impl FnOnce() -> bool,
    ) -> bool {
        let played = (now - self.at).clamp(0, LIVE_NS);
        self.at = now;
        match mode {
            // (time that is not played: an aim goes on after it)
            Some(Mode::Paused) => return false,
            Some(Mode::Play) if menu_up => return false,
            Some(Mode::Play) => {}
            // (an event, a load, the title: he may be anywhere after it, on her too)
            _ => {
                self.left = 0;
                return false;
            }
        }
        if following {
            self.left = HAND_OVER_NS;
            return false;
        }
        let held = self.left > 0 && aimed();
        self.left = if held { BETWEEN_SHOTS_NS } else { (self.left - played).max(0) };
        held
    }
}

/// Why the stick is the game's now, though the row asks for a turn (`None`: it may be turned): the head not on the camera
/// (the View not Third person, no pose, a movie, the title, the file select, a load), the game's state not play (an event,
/// a pause, a load), a game menu up, the player camera not following Link (a ladder, Epona) unless he aims and it did just
/// before (`aims`, [`Before`]): the right stick aims, the left one walks him by the view drawn.
#[must_use]
pub fn held_back(
    head_on: bool,
    mode: Option<Mode>,
    menu_up: bool,
    following: bool,
    aims: bool,
) -> Option<&'static str> {
    if !head_on {
        Some("the head is not on the camera")
    } else if menu_up {
        Some("a menu is up")
    } else if mode != Some(Mode::Play) {
        Some(match mode {
            Some(Mode::Movie) => "an event plays",
            Some(Mode::Paused) => "paused",
            Some(Mode::Loading) => "a map loads",
            _ => "not in play",
        })
    } else if !following && !aims {
        Some("the camera does not follow Link")
    } else {
        None
    }
}

/// Seconds a change of what the stick does waits after the last one said: a controller at the tracking's edge, coming and
/// going, says it once a second at most.
const CHANGE_NS: i64 = 1_000_000_000;

/// What the lines last said, the headings and turn kept and the counts.
struct Said {
    /// What the stick does, as last said ("" nothing yet), and when.
    now: String,
    changed_at: i64,
    said_at: i64,
    updates: u32,
    /// The last heading each source had (radians): held while it points straight up or down.
    last: [Option<f64>; 2],
    /// The last turn worked out (radians), for an update whose matrix is the head's own; and whether one is handed over.
    turn: Option<f64>,
    handed: bool,
    before: Before,
}

static SAID: Mutex<Said> = Mutex::new(Said {
    now: String::new(),
    changed_at: 0,
    said_at: 0,
    updates: 0,
    last: [None; 2],
    turn: None,
    handed: false,
    before: Before::NEVER,
});

fn lock() -> std::sync::MutexGuard<'static, Said> {
    SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The yaw source's heading now (`None`: Camera's, the game camera's own), the last one held while it points straight up
/// or down; `Err` why there is none.
fn heading_now(
    s: &mut Said,
    source: Source,
    head: Option<&host_sys::info::HeadsetHead>,
) -> Result<Option<f64>, &'static str> {
    let (slot, turn) = match source {
        Source::Camera => return Ok(None),
        Source::Headset => (0, head.map(|h| h.turn)),
        Source::Controller => (1, host_sys::info::headset_aim(0)),
    };
    let Some(turn) = turn else {
        s.last[slot] = None;
        return Err(if source == Source::Controller { "no left controller" } else { "no head" });
    };
    if let Some(h) = heading(turn) {
        s.last[slot] = Some(h);
    }
    s.last[slot].map(Some).ok_or("pointing straight up or down")
}

/// `line` said if it is not what was said last, at most once a [`CHANGE_NS`] (a change within it waits for a later
/// update); the line to say.
fn changed(s: &mut Said, line: String, now: i64) -> Option<String> {
    (line != s.now && now - s.changed_at >= CHANGE_NS).then(|| {
        s.now.clone_from(&line);
        s.changed_at = now;
        line
    })
}

/// One camera update of camera zero in Third person: `views` the game's own view matrix and the one drawn (`None`: the
/// update found the head's own matrix, no game camera: the turn worked out last is asked again if it still may be),
/// `head` the head's pose that went on top (`None`: the head is not on the camera now), `mode` the game's state. Hands
/// the host the stick's turn, or none.
pub(super) fn on_update(
    views: Option<(&[f32; 12], &[f32; 12])>,
    head: Option<&host_sys::info::HeadsetHead>,
    mode: Option<Mode>,
    now: i64,
) {
    let source = source();
    let (follows, menu_up) = (following(now), crate::menus::up_now());
    let aims = lock().before.update(now, mode, menu_up, follows, || aimed().is_some());
    let why = held_back(head.is_some(), mode, menu_up, follows, aims);
    let (turned, hand, say) = {
        let mut s = lock();
        // (the turn, and the heading it is for: NAN for the game camera's own, or a turn asked again)
        let turned = match (why, views) {
            (Some(why), _) => Err(why),
            (None, Some((game, drawn))) => heading_now(&mut s, source, head)
                .and_then(|h| turn(game, drawn, h).map(|t| (h.unwrap_or(f64::NAN), t)).ok_or("no game camera")),
            (None, None) => s.turn.map(|t| (f64::NAN, t)).ok_or("no turn yet"),
        };
        s.turn = turned.ok().map(|(_, t)| t);
        let line = match turned {
            Err(why) => format!("{}: the stick as the drawn view's: {why}", source.name()),
            Ok(_) => format!(
                "{}: the stick by the {}",
                source.name(),
                match source {
                    Source::Camera => "game's camera",
                    Source::Headset => "head",
                    Source::Controller => "left controller",
                }
            ),
        };
        let mut say = changed(&mut s, line, now);
        if let Ok((h, t)) = turned {
            s.updates += 1;
            if now - s.said_at >= SAY_NS {
                if say.is_none() {
                    say = Some(format!(
                        "{}: the stick turned {:+.1} degrees from the drawn view's{}, {} updates",
                        source.name(),
                        t.to_degrees(),
                        if h.is_finite() {
                            format!(" (heading {:+.1} in the room)", h.to_degrees())
                        } else {
                            String::new()
                        },
                        s.updates
                    ));
                }
                s.said_at = now;
                s.updates = 0;
            }
        }
        // (a turn is handed over at each update, its time moved on; none only when one was)
        let hand = turned.is_ok() || s.handed;
        s.handed = turned.is_ok();
        (turned.ok().map(|(_, t)| t), hand, say)
    };
    if hand {
        host_sys::input::headset_move(turned.map(|t| (t as f32, now + LIVE_NS)));
    }
    if let Some(line) = say {
        host_sys::log::info(&format!("camera: move direction: {line}"));
    }
}

/// The stick the game's again (leaving Third person), said once as `line`.
pub(super) fn stop(line: &str) {
    let (say, hand) = {
        let mut s = lock();
        let say = s.now != line;
        if say {
            line.clone_into(&mut s.now);
        }
        s.last = [None; 2];
        s.turn = None;
        s.before = Before::NEVER;
        let hand = s.handed;
        s.handed = false;
        (say, hand)
    };
    if hand {
        host_sys::input::headset_move(None);
    }
    if say {
        host_sys::log::info(&format!("camera: move direction: {line}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debug;

    const DEG: f64 = core::f64::consts::PI / 180.0;

    /// A turn of `deg` degrees about the axis (x, y, z), as x y z w.
    fn about(axis: [f64; 3], deg: f64) -> [f32; 4] {
        let (s, c) = (deg * DEG / 2.0).sin_cos();
        [(axis[0] * s) as f32, (axis[1] * s) as f32, (axis[2] * s) as f32, c as f32]
    }

    /// Two turns one after the other: `a` then `b` in `a`'s own frame (a times b).
    fn then(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        let [ax, ay, az, aw] = a;
        let [bx, by, bz, bw] = b;
        [
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ]
    }

    /// The game's camera at (10, 2, -5), its back axis's yaw 40 degrees and `pitch` degrees up (`view_axes`').
    fn game(pitch: f64) -> [f32; 12] {
        debug::view_matrix([10.0, 2.0, -5.0], debug::view_axes(40.0 * DEG, pitch * DEG))
    }

    fn degrees(v: Option<f64>, what: &str) -> f64 {
        v.unwrap_or_else(|| panic!("{what}: expected an angle, seen none")).to_degrees()
    }

    fn close(seen: f64, expected: f64, what: &str) {
        assert!((seen - expected).abs() < 0.05, "{what}: expected {expected:.2} degrees, seen {seen:.2}");
    }

    #[test]
    fn the_heading_is_the_turn_round_the_rooms_up_left_positive() {
        close(degrees(heading([0.0, 0.0, 0.0, 1.0]), "ahead"), 0.0, "a head ahead");
        close(degrees(heading(about([0.0, 1.0, 0.0], 90.0)), "left"), 90.0, "a head turned 90 left");
        close(degrees(heading(about([0.0, 1.0, 0.0], -30.0)), "right"), -30.0, "a head turned 30 right");
        close(degrees(heading(about([0.0, 1.0, 0.0], 180.0)), "behind").abs(), 180.0, "a head turned round");
    }

    #[test]
    fn the_headings_pitch_and_roll_are_left_out() {
        let left = about([0.0, 1.0, 0.0], 50.0);
        // (the yaw first, then the pitch and the roll in the head's own frame: the way a head turns)
        let looking_down = then(left, about([1.0, 0.0, 0.0], -60.0));
        close(degrees(heading(looking_down), "looking down"), 50.0, "turned 50 left, looking 60 down");
        let tilted = then(left, about([0.0, 0.0, 1.0], 35.0));
        close(degrees(heading(tilted), "tilted"), 50.0, "turned 50 left, the head tilted 35");
        let both = then(then(left, about([1.0, 0.0, 0.0], 40.0)), about([0.0, 0.0, 1.0], -20.0));
        close(degrees(heading(both), "both"), 50.0, "turned 50 left, looking 40 up, tilted 20");
    }

    #[test]
    fn straight_down_has_no_heading_and_no_turn_has_none() {
        assert_eq!(heading(about([1.0, 0.0, 0.0], -89.0)), None, "looking 89 degrees down: expected none");
        assert!(heading(about([1.0, 0.0, 0.0], -80.0)).is_some(), "looking 80 degrees down: expected a heading");
        assert_eq!(heading([0.0; 4]), None, "a zero quaternion: expected none");
        assert_eq!(heading([f32::NAN, 0.0, 0.0, 1.0]), None, "not a number: expected none");
    }

    /// The view drawn with the head turned `turn` on the game's camera (as `head::on_view` draws it).
    fn drawn(game: &[f32; 12], turn: [f32; 4]) -> [f32; 12] {
        super::super::head::on_head(game, turn, [0.0; 3]).expect("a view")
    }

    #[test]
    fn camera_takes_the_heads_turn_back() {
        // (the game moves Link by the view drawn: with the head turned 90 left it would run 90 left; Camera turns the
        // stick 90 right, back to the game camera's forward)
        for h in [0.0, 30.0, 90.0, -90.0, 170.0] {
            let g = game(0.0);
            close(degrees(turn(&g, &drawn(&g, about([0.0, 1.0, 0.0], h)), None), "camera"), -h, &format!("head {h}"));
        }
        // (and with no head on the camera, the view drawn is the game's: nothing)
        close(degrees(turn(&game(15.0), &game(15.0), None), "no head"), 0.0, "the game's own view drawn");
    }

    #[test]
    fn headset_runs_where_the_head_faces_whatever_its_pitch_and_roll() {
        let g = game(0.0);
        // (a head turned alone: the view drawn faces where it does: nothing to turn)
        let left = about([0.0, 1.0, 0.0], 90.0);
        close(degrees(turn(&g, &drawn(&g, left), Some(90.0 * DEG)), "turned alone"), 0.0, "head 90 left, level");
        // (turned 50 left, looking 60 down and tilted 20: the stick goes to the 50 degrees the yaw alone faces, from
        // where the drawn view faces)
        let tilted =
            then(then(about([0.0, 1.0, 0.0], 50.0), about([1.0, 0.0, 0.0], -60.0)), about([0.0, 0.0, 1.0], 20.0));
        for pitch in [0.0, 15.0, -25.0] {
            let g = game(pitch);
            let d = drawn(&g, tilted);
            let seen = degrees(turn(&g, &d, Some(50.0 * DEG)), "pitched head") + degrees(yaw_from(&g, &d), "drawn");
            let expected = degrees(yaw_from(&g, &drawn(&g, about([0.0, 1.0, 0.0], 50.0))), "yaw alone");
            close(seen, expected, &format!("game pitch {pitch}: the drawn view's way plus the turn"));
        }
    }

    #[test]
    fn controller_runs_where_it_points_wherever_the_head_looks() {
        // (the head 30 left, the controller 90 left: 60 more to the left than the view drawn; on a level camera)
        let g = game(0.0);
        close(
            degrees(turn(&g, &drawn(&g, about([0.0, 1.0, 0.0], 30.0)), Some(90.0 * DEG)), "controller"),
            60.0,
            "level",
        );
        // (on a pitched camera, the way the controller's yaw alone faces there: atan(tan h / cos p) for the head ahead)
        for (pitch, h) in [(15.0, 30.0), (-25.0, 45.0), (40.0, -60.0)] {
            let g = game(pitch);
            let expected = ((h * DEG).tan() / (pitch * DEG).cos()).atan().to_degrees();
            close(degrees(turn(&g, &g, Some(h * DEG)), "pitched"), expected, &format!("pitch {pitch}, heading {h}"));
        }
    }

    #[test]
    fn a_turn_is_the_short_way_round() {
        // (the head 170 left, the controller 170 right: 20 further round to the left, not 340 back to the right)
        let g = game(0.0);
        close(
            degrees(turn(&g, &drawn(&g, about([0.0, 1.0, 0.0], 170.0)), Some(-170.0 * DEG)), "round"),
            20.0,
            "170 to -170",
        );
    }

    #[test]
    fn no_camera_no_turn() {
        let g = game(0.0);
        assert_eq!(turn(&[f32::NAN; 12], &g, None), None, "a game matrix of no numbers: expected none");
        assert_eq!(turn(&g, &[f32::NAN; 12], Some(0.5)), None, "a drawn matrix of no numbers: expected none");
    }

    #[test]
    fn the_stick_is_turned_only_in_play_with_the_head_on_no_menu_and_the_camera_following_link() {
        let play = Some(Mode::Play);
        let why = |head_on, mode, menu_up, following| held_back(head_on, mode, menu_up, following, false);
        assert_eq!(why(true, play, false, true), None, "play, the head on, no menu, following: expected turned");
        assert_eq!(why(false, play, false, true), Some("the head is not on the camera"));
        assert_eq!(why(true, play, true, true), Some("a menu is up"));
        assert_eq!(why(true, Some(Mode::Movie), false, true), Some("an event plays"));
        assert_eq!(why(true, Some(Mode::Paused), false, true), Some("paused"));
        assert_eq!(why(true, Some(Mode::Loading), false, true), Some("a map loads"));
        assert_eq!(why(true, Some(Mode::Title), false, true), Some("not in play"));
        assert_eq!(why(true, None, false, true), Some("not in play"));
        assert_eq!(why(true, play, false, false), Some("the camera does not follow Link"), "a ladder");
    }

    #[test]
    fn walking_while_aiming_goes_the_way_the_row_asks() {
        let why = |head_on, menu_up| held_back(head_on, Some(Mode::Play), menu_up, false, true);
        assert_eq!(why(true, false), None, "aiming, another camera drawing: expected turned");
        assert_eq!(why(true, true), Some("a menu is up"), "aiming under a menu: expected the game's");
        assert_eq!(why(false, false), Some("the head is not on the camera"), "no head: expected the game's");
    }

    /// Link's updates one after another, 16 ms apart.
    struct Play {
        now: i64,
        before: Before,
    }

    impl Play {
        fn new() -> Self {
            Self { now: 5_000_000_000, before: Before::NEVER }
        }

        /// `ms` of the state `mode`, the camera following him or not, aiming or not: whether the stick is the row's at the
        /// last update.
        fn state(&mut self, ms: i64, mode: Mode, menu_up: bool, follows: bool, aimed: bool) -> bool {
            let (mut row, until) = (false, self.now + ms * 1_000_000);
            while self.now < until {
                self.now += 16_000_000;
                let aims = self.before.update(self.now, Some(mode), menu_up, follows, || aimed);
                row = held_back(true, Some(mode), menu_up, follows, aims).is_none();
            }
            row
        }

        fn on_foot(&mut self, ms: i64) -> bool {
            self.state(ms, Mode::Play, false, true, false)
        }

        /// The camera not following him: an aim's, or on Epona.
        fn away(&mut self, ms: i64, aimed: bool) -> bool {
            self.state(ms, Mode::Play, false, false, aimed)
        }
    }

    /// Aiming changes nothing about what the left stick does: on foot it is the row's before and while he aims, on Epona,
    /// where the camera never follows Link, the game's before and while.
    #[test]
    fn aiming_keeps_what_the_stick_did_just_before() {
        let mut p = Play::new();
        assert!(!p.away(500, true), "aiming before the camera ever followed him: the game's");
        assert!(p.on_foot(100), "on foot");
        assert!(p.away(20_000, true), "on foot, aiming for 20 s");
        assert!(!p.away(900, false), "nothing aimed between two shots, the camera not back yet");
        assert!(p.away(3000, true), "the next shot");
        assert!(p.on_foot(100), "on foot again");
        assert!(!p.away(4000, false), "on Epona");
        assert!(!p.away(3000, true), "on Epona, aiming");
        assert!(!p.away(900, false) && !p.away(3000, true), "on Epona, the next shot");
        assert!(p.on_foot(100) && p.away(1000, true), "off her, and aiming");
        assert!(
            p.on_foot(100) && !p.away(48, false) && p.away(1000, true),
            "the hand-over to the aim takes three updates"
        );
    }

    /// The bow drawn as soon as he sits on her: what the stick did on foot is over.
    #[test]
    fn an_aim_half_a_second_after_getting_on_epona_is_an_aim_on_epona() {
        let mut p = Play::new();
        assert!(p.on_foot(1000), "on foot");
        assert!(!p.away(500, false), "half a second on her");
        assert!(!p.away(5000, true), "the first aim on her: expected the game's stick");
        assert!(!p.away(500, false) && !p.away(5000, true), "the next: expected the game's stick");
    }

    /// An event or a load puts him anywhere: an aim held through it and still held after it, on Epona, is none on foot.
    #[test]
    fn an_aim_held_through_a_load_or_an_event_is_not_one_on_foot_after_it() {
        for mode in [Mode::Loading, Mode::Movie, Mode::Title] {
            let mut p = Play::new();
            assert!(p.on_foot(100) && p.away(1000, true), "on foot, aiming");
            assert!(!p.state(300, mode, false, false, true), "{mode:?}: the game's stick");
            assert!(!p.away(3000, true), "aiming on Epona after {mode:?}: expected the game's stick");
            assert!(p.on_foot(100) && p.away(1000, true), "on foot after that, aiming");
        }
    }

    /// A pause or a menu while he aims is not time he spent doing something else, with updates in it or none.
    #[test]
    fn a_pause_while_aiming_changes_nothing() {
        for (mode, menu_up) in [(Mode::Paused, false), (Mode::Play, true)] {
            let mut p = Play::new();
            assert!(p.on_foot(100) && p.away(1000, true), "on foot, aiming");
            assert!(!p.state(60_000, mode, menu_up, false, false), "a minute of {mode:?}, a menu up: {menu_up}");
            assert!(p.away(1000, true), "aiming on after {mode:?}, a menu up: {menu_up}");
            p.now += 60_000_000_000;
            assert!(!p.away(16, false), "the first update after a minute with none, not aiming yet");
            assert!(p.away(1000, true), "aiming on after a minute with no update");
        }
    }

    #[test]
    fn the_rows_values() {
        assert_eq!(Source::of(0), Source::Camera);
        assert_eq!(Source::of(1), Source::Headset);
        assert_eq!(Source::of(2), Source::Controller);
        assert_eq!(Source::of(7), Source::Camera, "an unknown value: expected Camera");
    }
}
