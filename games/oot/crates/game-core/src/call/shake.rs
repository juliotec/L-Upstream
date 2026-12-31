//! The game's camera shake: what its flows' camera shake request and stop steps start and stop.
//!
//! The shake manager (the location `shake.manager`) holds eight shakes. A request is a record the flow's node fills on
//! its stack and passes to the manager's start (`shake.start`, `(manager, &request, _)`: the third argument is not
//! read), which answers a shake id (its slot's generation × 10 + the slot) or -1 when it refuses; the manager's stop
//! takes the id and the ease-out frames as a float, which a binding cannot pass, so the binding calls the stop node's
//! main (`shake.stopNode`) with a node record of its own. The stop ignores an id whose slot has moved on. Both take the
//! manager's own mutex for a moment and hold no other lock, so the main thread may call them (build e0f3ccfa). The
//! layouts are [`crate::layout::shake`]'s.

use game_api::camera::Shake;

use super::{Caller, GameCallError};
use crate::layout::shake::{self as l, node, request};
use crate::locations::Location;
use crate::mem;

/// Fills the request record the start reads.
fn request(s: &Shake) -> [u8; request::SIZE] {
    use request as r;
    let mut b = [0u8; r::SIZE];
    let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    // (both vectors up: the position is only read with falloff, which a mod's shake has not; what is left 0 is the
    // apply type along the direction, a request from outside an event and no falloff)
    for at in [r::Y_DIR, r::POS] {
        put(at + 4, &1f32.to_le_bytes());
    }
    put(r::POWER, &s.power.to_le_bytes());
    put(r::LOOPS, &s.loops.max(1).to_le_bytes());
    put(r::PATTERN, &s.pattern.to_le_bytes());
    put(r::ENDURING, &[u8::from(s.enduring)]);
    put(r::RUMBLE, &[u8::from(s.rumble)]);
    b
}

/// The shake manager, when there is one.
fn manager() -> Option<u64> {
    mem::read_ptr(Location::shake_manager.addr(), 0).filter(|&m| m != 0)
}

/// The shake manager when it takes shakes now.
fn manager_taking() -> Option<u64> {
    manager().filter(|&m| mem::read::<u16>(m, l::FLAGS).is_some_and(|f| f & l::ENABLED != 0))
}

/// Whether this build has the shake's functions (the fake game has its own).
#[must_use]
pub fn available() -> bool {
    #[cfg(any(test, feature = "fake"))]
    if FAKE.with_borrow(Option::is_some) {
        return true;
    }
    Location::shake_start.func().is_some() && Location::shake_stopNode.func().is_some()
}

/// The frames one loop of a pattern lasts in the fake game (in a game run, pattern 1's one loop ended after 30).
#[cfg(any(test, feature = "fake"))]
pub const FAKE_LOOP_FRAMES: u32 = 30;

/// The fake game's manager: each slot's generation, and the id it holds with the frames left until it ends (`None`:
/// until stopped).
#[cfg(any(test, feature = "fake"))]
#[derive(Default)]
struct Fake {
    generations: [i32; l::SLOT_COUNT as usize],
    slots: [Option<(i32, Option<u32>)>; l::SLOT_COUNT as usize],
}

#[cfg(any(test, feature = "fake"))]
thread_local! {
    /// The fake game's shake manager, `None` until the fake game makes one ([`fake_manager`]).
    static FAKE: std::cell::RefCell<Option<Fake>> = const { std::cell::RefCell::new(None) };
}

/// The fake game has a shake manager (eight slots, none in use) or none.
#[cfg(any(test, feature = "fake"))]
pub fn fake_manager(present: bool) {
    FAKE.set(present.then(Fake::default));
}

/// A fake game's frame: a shake ends when its loops' or its ease-out's frames are done.
#[cfg(any(test, feature = "fake"))]
pub fn fake_frame() {
    FAKE.with_borrow_mut(|f| {
        for slot in f.iter_mut().flat_map(|f| f.slots.iter_mut()) {
            if let Some((_, Some(left))) = slot {
                *left = left.saturating_sub(1);
                if *left == 0 {
                    *slot = None;
                }
            }
        }
    });
}

/// Starts a shake as the flows' shake step does: its id, `None` when the game refused it (no manager, all eight
/// slots busy, or a state where it takes none) or this thread cannot build the request.
pub fn start(caller: &mut impl Caller, s: Shake) -> Result<Option<i32>, GameCallError> {
    // (a request the game cannot take is no shake, before the fake's slots or the game's: the same on both)
    if s.pattern >= l::PATTERN_COUNT || !s.power.is_finite() || s.power <= 0.0 {
        return Ok(None);
    }
    #[cfg(any(test, feature = "fake"))]
    if let Some(id) = FAKE.with_borrow_mut(|f| {
        f.as_mut().map(|f| {
            let i = f.slots.iter().position(Option::is_none)?;
            f.generations[i] += 1;
            let id = f.generations[i] * 10 + i as i32;
            f.slots[i] = Some((id, (!s.enduring).then(|| s.loops.max(1).saturating_mul(FAKE_LOOP_FRAMES))));
            Some(id)
        })
    }) {
        return Ok(id);
    }
    let f = super::func(Location::shake_start)?;
    let Some(m) = manager_taking() else { return Ok(None) };
    // (the start reads the request through a pointer: it goes below the caller's stack, and the call runs below it)
    let Some(at) = caller.stack_pointer().and_then(|sp| sp.checked_sub(request::SIZE as u64 + 0x100)).map(|a| a & !0xf)
    else {
        return Ok(None);
    };
    if !mem::write_bytes(at, 0, &request(&s)) {
        return Ok(None);
    }
    let id = caller.call_at(f, at, &[m, at, 0])? as u32 as i32;
    Ok((id >= 0).then_some(id))
}

/// The slot an id names, and its generation.
fn slot_of(id: i32) -> Option<(u64, i32)> {
    let slot = id % 10;
    (id >= 0 && slot < l::SLOT_COUNT).then_some((slot as u64, id / 10))
}

/// Whether the shake `id` is still active (its slot is in use, its ease-out included, and still has its generation).
/// Read whether or not the manager takes new shakes now: a shake started before keeps running.
pub fn running(id: i32) -> bool {
    #[cfg(any(test, feature = "fake"))]
    if let Some(r) = FAKE.with_borrow(|f| {
        f.as_ref().map(|f| slot_of(id).is_some_and(|(s, _)| f.slots[s as usize].is_some_and(|(at, _)| at == id)))
    }) {
        return r;
    }
    let Some((slot, generation)) = slot_of(id) else { return false };
    let Some(entry) = manager().and_then(|m| mem::read_ptr(m, l::SLOTS + slot * 8)) else { return false };
    mem::read::<u8>(entry, l::SLOT_IN_USE) == Some(1) && mem::read::<i32>(entry, l::SLOT_GENERATION) == Some(generation)
}

/// Stops the shake `id`, eased out over `damp_frames` (0: at once): whether it was active. An id that has ended is
/// left alone, by the game; while it eases out it is still [`running`].
pub fn stop(caller: &mut impl Caller, id: i32, damp_frames: f32) -> Result<bool, GameCallError> {
    #[cfg(any(test, feature = "fake"))]
    if let Some(had) = FAKE.with_borrow_mut(|f| {
        f.as_mut().map(|f| {
            let Some((s, _)) = slot_of(id) else { return false };
            let slot = &mut f.slots[s as usize];
            let Some((_, easing)) = slot.as_mut().filter(|(at, _)| *at == id) else { return false };
            let frames = damp_frames.max(0.0).ceil() as u32;
            if frames == 0 {
                *slot = None;
            } else {
                *easing = Some(easing.map_or(frames, |left| left.min(frames)));
            }
            true
        })
    }) {
        return Ok(had);
    }
    let f = super::func(Location::shake_stopNode)?;
    if slot_of(id).is_none() || manager().is_none() {
        return Ok(false);
    }
    let Some(at) = caller.stack_pointer().and_then(|sp| sp.checked_sub(node::SIZE + 0x100)).map(|a| a & !0xf) else {
        return Ok(false);
    };
    let mut b = [0u8; node::SIZE as usize];
    let mut put = |o: u64, v: &[u8]| b[o as usize..o as usize + v.len()].copy_from_slice(v);
    put(node::ID, &(at + node::ID_VALUE).to_le_bytes());
    put(node::DAMP, &(at + node::DAMP_VALUE).to_le_bytes());
    put(node::ID_VALUE, &id.to_le_bytes());
    put(node::DAMP_VALUE, &damp_frames.max(0.0).to_le_bytes());
    if !mem::write_bytes(at, 0, &b) {
        return Ok(false);
    }
    let was = running(id);
    caller.call_at(f, at, &[at])?;
    Ok(was)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locations::fake as locations;
    use host_sys::call::CallResult;
    use host_sys::fake;

    const HOLDER: u64 = 0x84e4_0c08;
    const START: u64 = 0x82ba_d190;
    const STOP_NODE: u64 = 0x828f_f830;
    const MGR: u64 = 0x9000_0000;
    const ENTRY: u64 = 0x9000_0800;
    const STACK: u64 = 0x9100_0000;

    /// A shake manager that takes shakes, its slot 3 an entry of generation 5, at named locations of this thread.
    fn manager_up() {
        fake::reset();
        locations::reset();
        locations::set(Location::shake_manager, HOLDER);
        locations::set(Location::shake_start, START);
        locations::set(Location::shake_stopNode, STOP_NODE);
        fake::map(HOLDER & !0xfff, 0x1000);
        fake::map(MGR, 0x1000);
        fake::write_u64(HOLDER, MGR);
        fake::write(MGR + l::FLAGS, &l::ENABLED.to_le_bytes());
        fake::write_u64(MGR + l::SLOTS + 3 * 8, ENTRY);
        fake::map(STACK, 0x1000);
    }

    /// A guest context whose stack is the fake stack's top.
    fn ctx() -> guest::Ctx {
        let mut raw = guest::Ctx::zeroed();
        raw.x[31] = STACK + 0xf00;
        raw
    }

    #[test]
    fn a_shake_is_a_request_record_and_its_id() {
        manager_up();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let s2 = seen.clone();
        fake::add_function(START, move |a| {
            assert_eq!(a[0], MGR);
            let b: [u8; request::SIZE] = fake::read(a[1], request::SIZE).try_into().unwrap();
            s2.borrow_mut().push(b);
            CallResult { x0: 53, ..CallResult::default() }
        });
        let mut raw = ctx();
        let mut g = guest::GuestCtx::new(&mut raw);
        let s = Shake { pattern: 1, power: 0.5, loops: 0, enduring: false, rumble: true };
        assert_eq!(start(&mut g, s), Ok(Some(53)));
        let b = seen.borrow()[0];
        let f32_at = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((f32_at(request::Y_DIR + 4), f32_at(request::POWER)), (1.0, 0.5));
        // (loops held to at least 1)
        assert_eq!((u32_at(request::LOOPS), u32_at(request::PATTERN)), (1, 1));
        assert_eq!((b[request::ENDURING], b[request::FALLOFF], b[request::RUMBLE]), (0, 0, 1));
        assert_eq!((u32_at(request::APPLY_TYPE), u32_at(request::FROM_EVENT)), (0, 0));
        // (slot 3 of generation 5, in use)
        fake::write(ENTRY + l::SLOT_GENERATION, &5i32.to_le_bytes());
        fake::write(ENTRY + l::SLOT_IN_USE, &[1]);
        assert!(running(53));
        assert!(!running(63) && !running(43));
        // (the manager no longer taking shakes: the one it has still runs)
        fake::write(MGR + l::FLAGS, &[0, 0]);
        assert!(running(53));
    }

    #[test]
    fn a_stop_passes_the_id_and_its_damp_frames() {
        manager_up();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let s2 = seen.clone();
        fake::add_function(STOP_NODE, move |a| {
            let at = a[0];
            let id_at = u64::from_le_bytes(fake::read(at + node::ID, 8).try_into().unwrap());
            let damp_at = u64::from_le_bytes(fake::read(at + node::DAMP, 8).try_into().unwrap());
            let id = i32::from_le_bytes(fake::read(id_at, 4).try_into().unwrap());
            let damp = f32::from_le_bytes(fake::read(damp_at, 4).try_into().unwrap());
            s2.borrow_mut().push((id, damp));
            CallResult::default()
        });
        let mut raw = ctx();
        let mut g = guest::GuestCtx::new(&mut raw);
        fake::write(ENTRY + l::SLOT_GENERATION, &5i32.to_le_bytes());
        fake::write(ENTRY + l::SLOT_IN_USE, &[1]);
        assert_eq!(stop(&mut g, 53, 30.0), Ok(true));
        // (an id no slot has: not passed on)
        assert_eq!(stop(&mut g, 59, 0.0), Ok(false));
        assert_eq!(*seen.borrow(), vec![(53, 30.0)]);
    }

    #[test]
    fn no_manager_or_a_bad_request_is_no_shake() {
        manager_up();
        fake::add_function(START, |_| panic!("no start"));
        let mut raw = ctx();
        let mut g = guest::GuestCtx::new(&mut raw);
        let s = Shake { pattern: l::PATTERN_COUNT, power: 1.0, loops: 1, enduring: false, rumble: false };
        assert_eq!(start(&mut g, s), Ok(None));
        assert_eq!(start(&mut g, Shake { pattern: 0, power: 0.0, ..s }), Ok(None));
        fake::write(MGR + l::FLAGS, &[0, 0]);
        assert_eq!(start(&mut g, Shake { pattern: 0, ..s }), Ok(None));
        // (a build that names no start: not in it)
        locations::set(Location::shake_start, 0);
        assert!(start(&mut g, Shake { pattern: 0, ..s }).is_err());
    }

    /// The fake game's manager holds eight shakes as the game's does: a ninth start is refused until one ends, and a
    /// shake eased out stays active for its frames.
    #[test]
    fn the_fake_manager_has_eight_slots_and_eases_out() {
        fake_manager(true);
        let mut raw = ctx();
        let mut g = guest::GuestCtx::new(&mut raw);
        let s = Shake { pattern: 1, power: 1.0, loops: 1, enduring: true, rumble: false };
        // (a request the game cannot take claims no slot)
        for bad in [
            Shake { pattern: l::PATTERN_COUNT, ..s },
            Shake { power: 0.0, ..s },
            Shake { power: -1.0, ..s },
            Shake { power: f32::NAN, ..s },
            Shake { power: f32::INFINITY, ..s },
        ] {
            assert_eq!(start(&mut g, bad), Ok(None), "{bad:?}");
        }
        let ids: Vec<i32> = (0..8).map(|_| start(&mut g, s).unwrap().expect("a slot")).collect();
        assert_eq!(ids, [10, 11, 12, 13, 14, 15, 16, 17]);
        assert_eq!(start(&mut g, s), Ok(None), "the ninth");
        assert_eq!(stop(&mut g, 13, 0.0), Ok(true));
        assert!(!running(13));
        assert_eq!(start(&mut g, s), Ok(Some(23)), "slot 3 again, its next generation");
        assert_eq!(stop(&mut g, 13, 0.0), Ok(false), "the old id: the slot moved on");
        // (eased out over 2 frames: active until they are done)
        assert_eq!(stop(&mut g, 15, 2.0), Ok(true));
        assert!(running(15));
        fake_frame();
        assert!(running(15));
        fake_frame();
        assert!(!running(15));
        // (not endless: it ends by itself after its loops' frames)
        assert_eq!(stop(&mut g, 14, 0.0), Ok(true));
        let id = start(&mut g, Shake { loops: 2, enduring: false, ..s }).unwrap().expect("a slot");
        for _ in 1..2 * FAKE_LOOP_FRAMES {
            fake_frame();
        }
        assert!(running(id));
        fake_frame();
        assert!(!running(id));
        fake_manager(false);
    }
}
