//! A game's live actors (whatever it calls the things of its world that live and move): the list of them, one by its
//! handle, and what changed. And a rotation as the angles a mod gives.

use game_sites::MainThread;

/// An actor of the list, by its handle: its slot (from 1) and that slot's use. Never the actor's address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Handle {
    /// The slot, from 1.
    pub id: u32,
    /// The slot's use: never given twice.
    pub generation: u32,
}

/// An actor named by its address and the game's own number for it (the host's own: never handed to a script).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActorRef {
    /// Its guest address.
    pub address: u64,
    /// The game's own number for it.
    pub serial: u32,
}

/// What a liftable actor is doing, in Longshot's own words and order (modapi/schema/types.toml's LiftState).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Lift {
    /// Free.
    #[default]
    Free,
    /// Being lifted.
    Lifting,
    /// Carried.
    Carried,
    /// Thrown.
    Thrown,
    /// Dropped by the game (it fell).
    Fell,
    /// Being put down.
    PuttingDown,
    /// Put down.
    PutDown,
    /// Being put away.
    PuttingAway,
    /// Put away.
    PutAway,
}

impl Lift {
    /// Bound to its lifter: lifting, carried, being put down or away.
    #[must_use]
    pub const fn is_bound(self) -> bool {
        matches!(self, Lift::Lifting | Lift::Carried | Lift::PuttingDown | Lift::PuttingAway)
    }
}

/// What an actor is doing, as the game names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Behaviour {
    /// The game's number for it.
    pub verb: u32,
    /// The game's name for it (kept for the run).
    pub name: &'static str,
}

/// A live actor, as the last poll read it. A field the poll could not read (or the actor has not) is `None`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Actor {
    /// Its handle: the slot (from 1) and its use. Never its address.
    pub handle: Handle,
    /// Its guest address (the host's own: never handed to a script).
    pub address: u64,
    /// Its type, as the game names it; empty when it could not be read.
    pub type_name: String,
    /// The file it is made from ("Obj_Pot_A_01"); empty when it could not be read.
    pub file: String,
    /// Its position, metres.
    pub pos: Option<[f32; 3]>,
    /// Its life, in the game's own unit.
    pub life: Option<i32>,
    /// Its maximum life.
    pub max_life: Option<i32>,
    /// Its rotation, a 3x3 by rows (a rotation: each column of unit length, at right angles, within 1e-2).
    pub rot: Option<[f32; 9]>,
    /// Its scale (each above 0).
    pub scale: Option<[f32; 3]>,
    /// Its velocity, metres a second.
    pub vel: Option<[f32; 3]>,
    /// On the ground.
    pub on_ground: Option<bool>,
    /// Shown.
    pub shown: Option<bool>,
    /// Its lift (`None`: it is no thing to be lifted).
    pub lift: Option<Lift>,
    /// When thrown: the velocity it was thrown with; all 0 otherwise, or when not read.
    pub thrown: [f32; 3],
    /// The game's own number for it, never reused; 0 when unread.
    pub serial: u32,
    /// The actor that has lifted it ([`ActorsGame::at_address`] finds it).
    pub lifter: Option<ActorRef>,
    /// The actor it targets.
    pub target: Option<ActorRef>,
    /// What it is doing.
    pub behaviour: Option<Behaviour>,
}

/// What happened to an actor since the last poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorChange {
    /// It went.
    Removed,
    /// It was seen for the first time.
    Spawned,
    /// Its life went from above 0 to 0.
    Died,
    /// It was lifted: bound to a lifter, and was not.
    Lifted,
    /// It was thrown.
    Thrown,
    /// It was bound and is neither bound nor thrown now: [`Lift::Fell`], or put down or away.
    Dropped,
}

/// A material hidden on every actor made from a file, from the actor's first frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRule {
    /// The actor's file name.
    pub file: String,
    /// The material's name; `None`: every one.
    pub material: Option<String>,
}

/// A game's actors. Main thread. A list is one call, never a call for each actor.
pub trait ActorsGame: Send + Sync {
    /// The actors listed from now on, or not: told each frame. Off, the list is emptied.
    fn watch(&self, _main: &MainThread, _on: bool) {}
    /// The frame's look at them: the list made again, and what changed, each with the actor as it is now (a removed one:
    /// as it was last).
    fn poll(&self, _main: &MainThread, _frame: i64) -> Vec<(ActorChange, Actor)> {
        Vec::new()
    }
    /// In place of a frame's [`ActorsGame::poll`] that nobody needs: puts it off while nothing has asked for the list since
    /// the watch began, and says whether it did. The first question makes the list; from then on every frame is polled.
    fn put_off(&self, _main: &MainThread, _frame: i64) -> bool {
        false
    }
    /// Whether the polls are being put off: watched, and nothing has asked for the list yet.
    fn putting_off(&self, _main: &MainThread) -> bool {
        false
    }
    /// The first question, with no answer wanted: the list made now if its polls were put off, each frame's made from now on.
    fn ask(&self, _main: &MainThread) {}
    /// Every actor listed, in the order they were first seen.
    fn list(&self, _main: &MainThread) -> Vec<Actor> {
        Vec::new()
    }
    /// The actor of that handle while it is listed.
    fn find(&self, _main: &MainThread, _handle: Handle) -> Option<Actor> {
        None
    }
    /// The listed actor at this address with this serial (0: any).
    fn at_address(&self, _main: &MainThread, _address: u64, _serial: u32) -> Option<Actor> {
        None
    }
    /// Hides the materials `rule` names on every actor of its file, from the actor's first frame on (one there already:
    /// from its next), or takes the rule away: each is then given back as the game last asked, unless a hide of that
    /// actor holds it too. False when this game cannot.
    fn hide_by_file(&self, _main: &MainThread, _rule: FileRule, _on: bool) -> bool {
        false
    }
}

// ---- rotations ----

/// A 3x3 by rows whose columns are of unit length and at right angles (within 1e-2): a rotation, not a torn record.
#[must_use]
pub fn is_rotation(m: &[f32; 9]) -> bool {
    if !m.iter().all(|v| v.is_finite() && v.abs() <= 2.0) {
        return false;
    }
    for i in 0..3 {
        for j in i..3 {
            let d = m[i] * m[j] + m[3 + i] * m[3 + j] + m[6 + i] * m[6 + j];
            let want = if i == j { 1.0 } else { 0.0 };
            if (d - want).abs() > 1e-2 {
                return false;
            }
        }
    }
    true
}

/// Yaw, pitch and roll in degrees (docs/modding/actors.md#rotation): yaw about +y from +z toward +x, pitch up
/// from level, roll about the forward axis.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Angles {
    /// About +y, from +z toward +x.
    pub yaw: f64,
    /// Up from level.
    pub pitch: f64,
    /// About the forward axis.
    pub roll: f64,
}

/// A rotation by yaw, pitch and roll (degrees) as a 3x3 by rows:
/// R = Ry(yaw) Rx(-pitch) Rz(roll), whose third column, forward, is (sin yaw cos pitch, sin pitch, cos yaw cos pitch).
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "a matrix of f32")]
pub fn rotation_from_angles(yaw: f64, pitch: f64, roll: f64) -> [f32; 9] {
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    let (sr, cr) = roll.to_radians().sin_cos();
    let r = [
        cy * cr - sy * sp * sr,
        -cy * sr - sy * sp * cr,
        sy * cp,
        cp * sr,
        cp * cr,
        sp,
        -sy * cr - cy * sp * sr,
        sy * sr - cy * sp * cr,
        cy * cp,
    ];
    r.map(|v| v as f32)
}

/// An angle in degrees wrapped to -180 up to (not including) 180.
#[must_use]
pub fn wrap180(d: f64) -> f64 {
    let d = (d + 180.0) % 360.0;
    (if d < 0.0 { d + 360.0 } else { d }) - 180.0
}

/// The yaw, pitch and roll of a 3x3 by rows, `None` when it is not a rotation. Straight
/// up or down there is no roll: it is 0 and the turn is all yaw.
#[must_use]
pub fn rotation_to_angles(m: &[f32; 9]) -> Option<Angles> {
    if !is_rotation(m) {
        return None;
    }
    let s = f64::from(m[5].clamp(-1.0, 1.0));
    let pitch = s.asin().to_degrees();
    if s.abs() > 0.9999 {
        return Some(Angles { yaw: wrap180(f64::from(-m[6]).atan2(f64::from(m[0])).to_degrees()), pitch, roll: 0.0 });
    }
    Some(Angles {
        yaw: wrap180(f64::from(m[2]).atan2(f64::from(m[8])).to_degrees()),
        pitch,
        roll: wrap180(f64::from(m[3]).atan2(f64::from(m[4])).to_degrees()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations_go_and_come_back() {
        for (yaw, pitch, roll) in [(0.0, 0.0, 0.0), (90.0, 10.0, -20.0), (-135.0, -45.0, 170.0), (30.0, 60.0, 5.0)] {
            let m = rotation_from_angles(yaw, pitch, roll);
            assert!(is_rotation(&m));
            let a = rotation_to_angles(&m).expect("a rotation");
            let near = |x: f64, y: f64| (x - y).abs() < 1e-3;
            assert!(near(a.yaw, yaw) && near(a.pitch, pitch) && near(a.roll, roll), "{a:?}");
        }
        // forward is the third column
        let m = rotation_from_angles(90.0, 0.0, 0.0);
        assert!((m[2] - 1.0).abs() < 1e-6 && m[8].abs() < 1e-6);
        // straight up: no roll
        let a = rotation_to_angles(&rotation_from_angles(40.0, 90.0, 0.0)).unwrap();
        assert!((a.pitch - 90.0).abs() < 1e-3 && a.roll == 0.0 && (a.yaw - 40.0).abs() < 1e-2, "{a:?}");
        assert_eq!(rotation_to_angles(&[2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]), None, "a scaled matrix");
        assert_eq!(rotation_to_angles(&[f32::NAN; 9]), None);
        assert!((wrap180(190.0) + 170.0).abs() < 1e-9 && (wrap180(-190.0) - 170.0).abs() < 1e-9);
    }
}
