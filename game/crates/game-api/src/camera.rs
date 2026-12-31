//! The camera of play: the game's view, a view of a mod's in its place, and the field of view's factor. With the maths
//! of a mod's view, the same in every game.

/// A view built within this long ago (in ns of the host's clock) is the camera now; none is (a title screen, a load)
/// when the last is older.
pub const LIVE_NS: i64 = 250_000_000;

/// A rig's near plane, the least and the most (metres).
pub const NEAR_RANGE: core::ops::RangeInclusive<f64> = 0.01..=10.0;

/// The camera's view, as the game last built it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Camera {
    /// The eye, in metres, the game's axes (y up).
    pub eye: [f64; 3],
    /// What it looks at, likewise.
    pub target: [f64; 3],
    /// The vertical angle the projection was built with, in radians; 0 when unknown.
    pub fov: f64,
    /// When the view was last built (the host's clock, ns).
    pub at_ns: i64,
    /// The view matrix the frame is drawn with (the game's, the free camera's or a mod's): world to view, row-major
    /// 3x4, rows right, up and back (the view looks along -back), column 3 `-dot(row, eye)`.
    pub matrix: [f32; 12],
    /// When the matrix was recorded; 0 while none was recorded since watching began.
    pub matrix_ns: i64,
}

impl Camera {
    /// The field of view in radians, `None` when it is not known.
    #[must_use]
    pub fn fov(&self) -> Option<f64> {
        (self.fov > 0.0).then_some(self.fov)
    }

    /// The view matrix, `None` while none was recorded since watching began.
    #[must_use]
    pub fn matrix(&self) -> Option<&[f32; 12]> {
        (self.matrix_ns != 0).then_some(&self.matrix)
    }
}

/// What [`CameraGame::last`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Last {
    /// The view the game built within [`LIVE_NS`].
    Live(Camera),
    /// No view is live (none built yet, or the last one is older than [`LIVE_NS`]).
    NotLive,
    /// Every copy was torn by the game's writes: the caller keeps what it had.
    Torn,
}

/// Which way a mod's view looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    /// At its target point.
    #[default]
    Point,
    /// Along its yaw and pitch.
    Angles,
}

/// A view a mod sets in the game's place: worked out ([`View::now`]) each time the game builds its view, so one attached
/// to the player's character follows him with no frame of delay.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct View {
    /// The eye, in metres, unless attached.
    pub eye: [f64; 3],
    /// The point it looks at ([`Look::Point`]).
    pub target: [f64; 3],
    /// Radians; 0: the game's own.
    pub fov: f64,
    /// The eye is the player's character's feet (or the followed actor's, [`View::follow`]) plus [`View::offset`] turned by the
    /// facing.
    pub attach_player: bool,
    /// Metres from the feet when attached: x to his right, y up, z ahead.
    pub offset: [f64; 3],
    /// Which way it looks.
    pub look: Look,
    /// Degrees ([`Look::Angles`]): about +y from +z toward +x, as the actors' yaw.
    pub yaw: f64,
    /// Degrees up from level ([`Look::Angles`]).
    pub pitch: f64,
    /// When it began (the host's clock), for its blend in from the game's view.
    pub blend_start_ns: i64,
    /// How long the blend in lasts (ns); 0, none.
    pub blend_ns: i64,
    /// The projection's near plane, in metres; 0: the game's own.
    pub near: f64,
    /// The player camera's yaw follows this view's, so the left stick walks him where it looks.
    pub drive_facing: bool,
    /// The eye is kept within [`View::reach`] of its pivot ([`View::eye_and_pivot`]): out of the walls between.
    pub collide: bool,
    /// Metres from the pivot the eye may be, as the last ray from the pivot to the eye found
    /// ([`CameraGame::reach_ray`]);
    /// infinite: as far as the rig puts it.
    pub reach: f64,
    /// With [`View::attach_player`], the actor the eye follows in the player's character's place (its address); 0: him;
    /// [`FOLLOW_GONE`]: it is gone, and the game's view is drawn.
    pub follow: u64,
    /// Degrees the view turns about the way it looks: positive turns its up toward its right (the picture's horizon
    /// tilts the other way). 0: level, as the game's.
    pub roll: f64,
    /// The lens: the picture magnified `lens[0]` times (0 or 1: not at all) about a centre moved `lens[1]` to the
    /// right and `lens[2]` up, in the picture's clip units (2: one picture's width or height). What the game
    /// culls by keeps its whole view.
    pub lens: [f64; 3],
}

/// [`View::follow`] once the actor followed is gone: no actor is there.
pub const FOLLOW_GONE: u64 = u64::MAX;

/// A direction by yaw and pitch (degrees), the actors' way: (sin yaw cos pitch, sin pitch, cos yaw cos pitch).
fn direction(yaw: f64, pitch: f64) -> [f64; 3] {
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    [sy * cp, sp, cy * cp]
}

/// `eye` brought along the line from `pivot` to within `reach` metres of it (an infinite reach: as it is).
fn pull_in(pivot: [f64; 3], eye: [f64; 3], reach: f64) -> [f64; 3] {
    let d = (0..3).map(|i| (eye[i] - pivot[i]).powi(2)).sum::<f64>().sqrt();
    if !(reach.is_finite() && reach >= 0.0 && d > reach) {
        return eye;
    }
    core::array::from_fn(|i| pivot[i] + (eye[i] - pivot[i]) * reach / d)
}

impl View {
    /// The eye this view puts, not yet pulled in by its reach, and the pivot it turns about: the
    /// character at the offset's height when attached, else its target. `anchor` is where he (or the actor followed)
    /// stands, his feet and the way he faces (degrees): `None`, and so is the answer when attached, while he is not in
    /// play.
    #[must_use]
    pub fn eye_and_pivot(&self, anchor: impl FnOnce() -> Option<([f64; 3], f64)>) -> Option<([f64; 3], [f64; 3])> {
        if !self.attach_player {
            return Some((self.eye, self.target));
        }
        let (feet, facing) = anchor()?;
        // (his right is minus the actors' x: the view looks along +z with +x on its left)
        let ahead = direction(facing, 0.0);
        let right = [-ahead[2], 0.0, ahead[0]];
        let [x, y, z] = self.offset;
        let eye = [feet[0] + right[0] * x + ahead[0] * z, feet[1] + y, feet[2] + right[2] * x + ahead[2] * z];
        Some((eye, [feet[0], feet[1] + y, feet[2]]))
    }

    /// The eye and target this view has now, the game's being `game`: `None` when it has none (attached
    /// with no one there, or an eye on its target), and the game's view is drawn.
    #[must_use]
    pub fn now(
        &self,
        game: ([f64; 3], [f64; 3]),
        now_ns: i64,
        anchor: impl FnOnce() -> Option<([f64; 3], f64)>,
    ) -> Option<([f64; 3], [f64; 3])> {
        let (eye, pivot) = self.eye_and_pivot(anchor)?;
        let eye = if self.collide { pull_in(pivot, eye, self.reach) } else { eye };
        let target = match self.look {
            Look::Point => self.target,
            Look::Angles => {
                let d = direction(self.yaw, self.pitch);
                [eye[0] + d[0], eye[1] + d[1], eye[2] + d[2]]
            }
        };
        if !eye.iter().chain(&target).all(|v| v.is_finite())
            || (0..3).map(|i| (eye[i] - target[i]).powi(2)).sum::<f64>() < 1e-6
        {
            return None;
        }
        if self.blend_ns <= 0 {
            return Some((eye, target));
        }
        // (smoothstep from the game's view to the rig's)
        #[allow(clippy::cast_precision_loss, reason = "a blend of at most seconds, in ns: exact enough")]
        let t = ((now_ns.saturating_sub(self.blend_start_ns)) as f64 / self.blend_ns as f64).clamp(0.0, 1.0);
        let s = t * t * (3.0 - 2.0 * t);
        let mix = |a: [f64; 3], b: [f64; 3]| core::array::from_fn(|i| a[i] + (b[i] - a[i]) * s);
        let (e, tg) = (mix(game.0, eye), mix(game.1, target));
        // (a blend through an eye on its target: the rig's own)
        if (0..3).map(|i| (e[i] - tg[i]).powi(2)).sum::<f64>() < 1e-6 { Some((eye, target)) } else { Some((e, tg)) }
    }
}

/// The frame's ratio Longshot draws every game's view by: a picture of another adds to it and never crops it.
pub const SIXTEEN_NINE: f32 = 16.0 / 9.0;

/// How many times the 16:9 frame's height a picture of `ratio` shows: above 1 on one narrower than 16:9 (the frame's
/// width kept), 1 on any other (its height kept).
#[must_use]
pub fn taller(ratio: f32) -> f32 {
    if ratio > 0.0 && ratio < SIXTEEN_NINE { SIXTEEN_NINE / ratio } else { 1.0 }
}

/// Where a window of `w` x `h` has the whole picture of `ratio` (x, y, width, height), as the renderer places it
/// (`vk_ui.cpp picture_rect` and `unseen_rows.h Window`): fitted, with `left_out` of its height at the top not shown
/// ([`CameraGame::left_out`]), so the rest fills the window and the picture's top is above it.
#[must_use]
pub fn placed(w: f32, h: f32, ratio: f32, left_out: f32) -> [f32; 4] {
    let shown = 1.0 - left_out;
    let ratio = ratio / shown;
    let (width, height) = if w > h * ratio { ((h * ratio).round(), h) } else { (w, (w / ratio).round()) };
    let whole = height / shown;
    [((w - width) * 0.5).floor(), ((h - height) * 0.5).floor() + height - whole, width, whole]
}

/// The view's axes (right, up, back) turned by `roll` degrees about the back axis: positive turns up toward right.
#[must_use]
pub fn rolled(axes: [[f64; 3]; 3], roll: f64) -> [[f64; 3]; 3] {
    if roll == 0.0 || !roll.is_finite() {
        return axes;
    }
    let (s, c) = roll.to_radians().sin_cos();
    let [r, u, b] = axes;
    let right = core::array::from_fn(|i| r[i] * c - u[i] * s);
    let up = core::array::from_fn(|i| u[i] * c + r[i] * s);
    [right, up, b]
}

/// How many shake patterns `camera.shake` takes: 0 to one less.
pub const SHAKE_PATTERNS: u32 = 17;

/// A shake of the game's camera (`camera.shake`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shake {
    /// The pattern, below [`SHAKE_PATTERNS`].
    pub pattern: u32,
    /// How strong (1: the game's default).
    pub power: f32,
    /// How many times the pattern plays (at least 1).
    pub loops: u32,
    /// Until stopped instead of `loops` times.
    pub enduring: bool,
    /// The controller rumbles with it.
    pub rumble: bool,
}

/// A game's camera. Any thread, but for [`CameraGame::set`], [`CameraGame::reach_ray`], [`CameraGame::shake`] and
/// [`CameraGame::stop_shake`]: the main one's.
pub trait CameraGame: Send + Sync {
    /// Records the views the game builds, or stops.
    fn watch(&self, _on: bool) {}
    /// The view as last built, while watched.
    fn last(&self) -> Last {
        Last::NotLive
    }
    /// The view the game builds from now on: a mod's, or with `None` its own.
    fn set(&self, _view: Option<&View>) {}
    /// The ray a colliding view ([`View::collide`]) asks each frame: from its pivot to its eye. `None` while it has none.
    fn reach_ray(&self, _view: &View) -> Option<([f64; 3], [f64; 3])> {
        None
    }
    /// The ratio the view is drawn at now.
    fn picture(&self) -> f32 {
        SIXTEEN_NINE
    }
    /// The share of the picture's height, at its top, that is not drawn now: no eye of a headset is shown it, and the
    /// window shows the rest (docs/dev/reference/headset.md#the-rows-no-eye-is-shown). 0: all of it is drawn.
    fn left_out(&self) -> f32 {
        0.0
    }
    /// The factor on the view's vertical angle from now on (finite, above 0; 1: the game's own).
    fn set_fov_scale(&self, _scale: f32) {}
    /// Starts a shake: its id, `None` when the game refuses it. Not from inside a hook's in-place visit.
    fn shake(&self, _shake: Shake) -> Option<i32> {
        None
    }
    /// Stops the shake `id`, eased out over `frames` (0: at once): whether it was active. Where [`CameraGame::shake`] is.
    fn stop_shake(&self, _id: i32, _frames: f32) -> bool {
        false
    }
    /// Whether the shake `id` is still active, an ease-out included.
    fn shake_running(&self, _id: i32) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_roll_turns_the_views_up_toward_its_right_and_keeps_it_orthonormal() {
        let ((sy, cy), (sp, cp)) = (0.7f64.sin_cos(), 0.2f64.sin_cos());
        let axes = [[cy, 0.0, -sy], [-sp * sy, cp, -sp * cy], [cp * sy, sp, cp * cy]];
        let r = rolled(axes, 90.0);
        let close = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
        assert!(close(r[1], axes[0]), "a quarter turn: up is the old right");
        assert!(close(r[0], axes[1].map(|v| -v)), "and right the old down");
        assert!(close(r[2], axes[2]), "the way it looks is kept");
        let r = rolled(axes, 33.0);
        for a in 0..3 {
            for b in 0..3 {
                let d: f64 = (0..3).map(|i| r[a][i] * r[b][i]).sum();
                assert!((d - if a == b { 1.0 } else { 0.0 }).abs() < 1e-9, "{a} {b}: {d}");
            }
        }
        assert_eq!(rolled(axes, 0.0), axes);
    }

    #[test]
    fn a_picture_narrower_than_the_frame_is_taller() {
        assert!((taller(1.6) - SIXTEEN_NINE / 1.6).abs() < 1e-6);
        for ratio in [SIXTEEN_NINE, 21.0 / 9.0, 0.0, f32::NAN] {
            assert_eq!(taller(ratio), 1.0, "{ratio}");
        }
    }
}
