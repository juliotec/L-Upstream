/// A menu choice of the mouse's, as a recording keeps it and gives it again in a replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuChoice {
    /// The focus handed to a button (its guest address).
    Focus(u64),
    /// An item chosen on the Items page, by its key.
    ItemKey(String),
}

/// Whether a recording is recorded or played now: with none, nothing is read or copied for one.
#[must_use]
pub fn active() -> bool {
    // SAFETY: reads the host's mode.
    unsafe { crate::host::hos_input_movie_active() != 0 }
}

/// Whether a recording is played now.
#[must_use]
pub fn playing() -> bool {
    // SAFETY: reads the host's mode.
    unsafe { crate::host::hos_input_movie_playing() != 0 }
}

/// The Debug tools' action to take at Link's update, given the one the game would take (`live`, 0 none): `live`
/// unless a recording plays, which gives its own; whether the live one was dropped for it; and the arrival the
/// recording holds for the action it gives (a playback's teleport to a mod's entrance), read with it in one call: a stop of the playback between two calls cannot part them. `route_ids`: the
/// route entrance ids this build's table holds; a route's entrance not among them is not given (the action 0,
/// [`RecordedEntrance::Unresolved`]), and the playback diverges in the same call, so it never ends clean.
#[must_use]
pub fn action_arrival(live: i32, route_ids: &[u16]) -> (i32, bool, Option<RecordedEntrance>) {
    let (mut dropped, mut e, mut kind) = (0, 0i32, 0);
    let (mut m, mut a) = ([0u8; 64], [0u8; 128]);
    let n = i32::try_from(route_ids.len()).unwrap_or(i32::MAX);
    // SAFETY: every pointer is to a local or to route_ids, the buffers of the sizes given, route_ids n long.
    let code = unsafe {
        crate::host::hos_input_movie_action_arrival(
            live,
            &mut dropped,
            m.as_mut_ptr().cast(),
            64,
            a.as_mut_ptr().cast(),
            128,
            &mut e,
            &mut kind,
            route_ids.as_ptr(),
            n,
        )
    };
    (code, dropped != 0, recorded_entrance(kind, &m, &a, e))
}

/// Record a cancellation handled by a pause editor while the game pad was held.
pub fn pause_cancel() {
    // SAFETY: the recorder guards its own state and takes no pointers.
    unsafe {
        crate::host::hos_input_movie_pause_cancel();
    }
}

/// A teleport's own arrival, as a recording holds it: a mod's entrance by its map and start position (a full
/// recording's), and its id in the route entrance table (game-core's `travel::ROUTE_ENTRANCES`; what a route holds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenEntrance<'a> {
    /// The map.
    pub map: &'a str,
    /// The start position in it.
    pub start: &'a str,
    /// Its route entrance id; `None` when the table lacks it (a route writes it as one it cannot hold).
    pub route_id: Option<u16>,
}

/// The action the game took at Link's update (0 none), for a recording, with the teleport's own arrival (a mod's
/// entrance) when it had one. In a playback, an action given with its own arrival and not taken (refused) diverges it.
pub fn action_taken_at(action: i32, arrival: Option<TakenEntrance<'_>>) {
    use std::ffi::CString;
    // (a name C cannot be given (a NUL in it, which no entrance's name holds): one the recording cannot hold, written
    // as entrance 0 and refused when played, never a plain teleport)
    let names = arrival.as_ref().map(|t| (CString::new(t.map).ok(), CString::new(t.start).ok()));
    let whole = matches!(names, Some((Some(_), Some(_))));
    let e = if whole { arrival.as_ref().and_then(|t| t.route_id).map_or(0, i32::from) } else { 0 };
    let own = names.map(|(m, a)| (m.unwrap_or_else(|| c"?".to_owned()), a.unwrap_or_else(|| c"?".to_owned())));
    let (m, a) = own.as_ref().map_or((std::ptr::null(), std::ptr::null()), |(m, a)| (m.as_ptr(), a.as_ptr()));
    // SAFETY: m and a are null or NUL-terminated strings that outlive the call.
    unsafe {
        crate::host::hos_input_movie_action_taken_at(action, m, a, e);
    }
}

/// A playback teleport's own arrival, as the recording held it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedEntrance {
    /// A full recording's: the map and start position.
    Named {
        /// The map.
        map: String,
        /// The start position in it.
        start: String,
    },
    /// A route's: its id in the route entrance table.
    RouteId(u16),
    /// A route's entrance id this build's table lacks: its action was not given, and the playback diverged.
    Unresolved(u16),
}

/// The arrival `hos_input_movie_action_arrival` gave: `kind` 1 the names in `map` and `at` (NUL-ended), 2 a route
/// entrance id `e`, 3 one this build lacks, else none.
fn recorded_entrance(kind: i32, map: &[u8], at: &[u8], e: i32) -> Option<RecordedEntrance> {
    let text = |b: &[u8]| String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned();
    match kind {
        1 => Some(RecordedEntrance::Named { map: text(map), start: text(at) }),
        2 => u16::try_from(e).ok().map(RecordedEntrance::RouteId),
        3 => u16::try_from(e).ok().map(RecordedEntrance::Unresolved),
        _ => None,
    }
}

/// Link's position, facing (radians, `atan2` of his facing's x and z; `None` when not read) and velocity after his
/// update, recorded as a mark or held to the recording's: where to put him, and how, when a replay asks for it.
#[must_use]
pub fn link(pos: [f32; 3], face: Option<f32>, vel: Option<[f32; 3]>) -> Option<Put> {
    let mut to = [0f32; 3];
    let mut to_face = f32::NAN;
    let mut to_vel = [0f32; 3];
    let mut exact = 0;
    // SAFETY: pos, vel (or null), to and to_vel point at three floats of ours, to_face and exact at one.
    let put = unsafe {
        crate::host::hos_input_movie_link(
            pos.as_ptr(),
            face.unwrap_or(f32::NAN),
            vel.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            to.as_mut_ptr(),
            &raw mut to_face,
            to_vel.as_mut_ptr(),
            &raw mut exact,
        )
    };
    (put != 0).then_some(Put { to, face: to_face.is_finite().then_some(to_face), vel: (exact != 0).then_some(to_vel) })
}

/// Where a replay puts Link ([`link`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Put {
    /// His position.
    pub to: [f32; 3],
    /// His facing, radians, when he is turned too.
    pub face: Option<f32>,
    /// Follow: his velocity, metres a second, set with an exact set of his position (the actor's own direct set);
    /// `None`: Verify, his controller's move.
    pub vel: Option<[f32; 3]>,
}

/// The game clock in 60ths of a second while a recording is recorded or played (decisions by time then fall on the
/// same game frame in a replay); `None` with none.
#[must_use]
pub fn clock() -> Option<f64> {
    // SAFETY: a value call; the host reads the game's clock with its own checks.
    let c = unsafe { crate::host::hos_input_movie_clock() };
    (c >= 0.0).then_some(c)
}

/// A menu choice the mouse made on this screen, recorded.
pub fn menu(screen: u64, choice: &MenuChoice) {
    match choice {
        MenuChoice::Focus(button) => {
            // SAFETY: a value call; no key.
            unsafe { crate::host::hos_input_movie_menu(1, screen, *button, core::ptr::null()) };
        }
        MenuChoice::ItemKey(key) => {
            let k = crate::c_string(key);
            // SAFETY: a NUL-terminated key, copied by the host.
            unsafe { crate::host::hos_input_movie_menu(2, screen, 0, k.as_ptr()) };
        }
    }
}

/// The next of a playing recording's menu choices for this screen at this frame; answer each with [`menu_done`].
#[must_use]
pub fn menu_take(screen: u64, pause: bool) -> Option<MenuChoice> {
    let mut m = crate::ffi::MovieMenu { f: 0, kind: 0, used: 0, screen: 0, button: 0, key: [0; 64] };
    // SAFETY: m is ours; the host fills it.
    if unsafe { crate::host::hos_input_movie_menu_take(screen, i32::from(pause), &mut m) } == 0 {
        return None;
    }
    m.key[63] = 0;
    Some(if m.kind == 1 {
        MenuChoice::Focus(m.button)
    } else {
        // SAFETY: key ends in a NUL (set above).
        MenuChoice::ItemKey(unsafe { core::ffi::CStr::from_ptr(m.key.as_ptr()) }.to_string_lossy().into_owned())
    })
}

/// One player camera update's decisions (`MovieCam`): filled by [`cam_begin`], given back to [`cam_end`].
pub use crate::ffi::MovieCam as Cam;

/// At each player camera update, before it decides: -1 nothing recorded or played; 0 recording (`c.n` set: fill
/// the rest and give it to [`cam_end`]); 1 playing (`c` the recording's: on or not, free, held and the turn).
/// `block` the guest address of the camera's state block (14 words from +0x178), which a replay may put back;
/// `inputs` that of its inputs (13 words), `None` when their object is not there.
pub fn cam_begin(c: &mut Cam, block: u64, inputs: Option<u64>) -> i32 {
    let Some(b) = crate::mem::range(block, 14 * 4) else { return -1 };
    let i = inputs.and_then(|a| crate::mem::range(a, 13 * 4)).map_or(core::ptr::null_mut(), |p| p.as_ptr().cast());
    // SAFETY: c is ours; block and inputs point at as many words of the guest window (or inputs is null), which
    // lives for the whole run; the host reads and may write them, on the game's thread, as the guest does.
    unsafe { crate::host::hos_input_movie_cam_begin(c, b.as_ptr().cast(), i) }
}

/// The camera update's decisions, recorded (after a [`cam_begin`] that gave 0 or 1).
pub fn cam_end(c: &Cam) {
    // SAFETY: c is ours, read by the host.
    unsafe {
        crate::host::hos_input_movie_cam_end(c);
    }
}

/// Whether the choice [`menu_take`] gave was met (given to the game) or not.
pub fn menu_done(met: bool) {
    // SAFETY: a value call.
    unsafe {
        crate::host::hos_input_movie_menu_done(i32::from(met));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_the_host_gives_is_its_recorded_entrance() {
        let (map, at) = (b"HyruleField_Child\0junk", b"FindCuccoStartPos\0");
        let named = RecordedEntrance::Named { map: "HyruleField_Child".into(), start: "FindCuccoStartPos".into() };
        assert_eq!(recorded_entrance(1, map, at, 0), Some(named));
        assert_eq!(recorded_entrance(2, b"\0", b"\0", 7), Some(RecordedEntrance::RouteId(7)));
        assert_eq!(recorded_entrance(3, b"\0", b"\0", 9), Some(RecordedEntrance::Unresolved(9)));
        assert_eq!(recorded_entrance(0, map, at, 7), None);
        assert_eq!(recorded_entrance(2, b"\0", b"\0", 70_000), None, "an id past u16 is none, not a wrapped one");
    }
}
