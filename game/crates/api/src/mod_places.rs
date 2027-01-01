//! The places the running mods add to the world, for the Teleport list of the Cheats tab: their entrances
//! (`content.entrance`), after the game's own places, whose numbers never move.
//!
//! The services publish the list as a mod starts or stops ([`publish`]); the setting's choices go on with its names
//! (`choicesFrom = "modPlaces"`); a press asks for one by its place in the list ([`ask`]), and the world's next frame
//! takes it ([`take`]) and sends the travel as `world.travelTo` does.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

/// A place of a mod's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModPlace {
    /// The mod.
    pub mod_id: Box<str>,
    /// The entrance, by the mod's own id for it.
    pub entrance: String,
    /// Its name in the list.
    pub name: String,
}

struct State {
    places: Vec<ModPlace>,
    asked: Option<ModPlace>,
    /// The frames the one asked for has waited.
    waited: u32,
}

static STATE: Mutex<State> = Mutex::new(State { places: Vec::new(), asked: None, waited: 0 });
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One more each time the list changes.
#[must_use]
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// The list from now. Two places of one name are told apart by their mods. An ask of a place no longer there is let go.
pub fn publish(mut places: Vec<ModPlace>) {
    let twice: Vec<bool> = places.iter().map(|p| places.iter().filter(|o| o.name == p.name).count() > 1).collect();
    for (p, twice) in places.iter_mut().zip(twice) {
        if twice {
            p.name = format!("{} ({})", p.name, p.mod_id);
        }
    }
    let mut s = state();
    if s.places == places {
        return;
    }
    if s.asked.as_ref().is_some_and(|a| !places.contains(a)) {
        s.asked = None;
    }
    s.places = places;
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

/// The places' names, in the list's order.
#[must_use]
pub fn names() -> Vec<String> {
    state().places.iter().map(|p| p.name.clone()).collect()
}

/// Asks for the travel to place `i` of the list, in the place of one not taken yet. Whether there is one.
pub fn ask(i: usize) -> bool {
    let mut s = state();
    let Some(p) = s.places.get(i).cloned() else { return false };
    s.asked = Some(p);
    s.waited = 0;
    true
}

/// The place asked for, once.
#[cfg(any(feature = "runtime", test))]
pub(crate) fn take() -> Option<ModPlace> {
    state().asked.take()
}

/// `p`, taken while the game still had another travel to do, asked for again at the next frame, unless another was picked
/// meanwhile or its mod went. The frames it has waited: 0 at first; `None` once it waited [`WAIT`], and is let go.
#[cfg(any(feature = "runtime", test))]
pub(crate) fn again(p: ModPlace) -> Option<u32> {
    let mut s = state();
    if s.asked.is_some() || !s.places.contains(&p) {
        return Some(s.waited);
    }
    if s.waited >= WAIT {
        return None;
    }
    let waited = s.waited;
    s.asked = Some(p);
    s.waited += 1;
    Some(waited)
}

/// The frames a place picked waits for the travel before it (the game takes one each 8 s, and a load is longer).
#[cfg(any(feature = "runtime", test))]
const WAIT: u32 = 60 * 30;

#[cfg(test)]
mod tests {
    use super::*;

    fn place(m: &str, entrance: &str, name: &str) -> ModPlace {
        ModPlace { mod_id: m.into(), entrance: entrance.into(), name: name.into() }
    }

    #[test]
    fn the_list_its_asks_and_a_mod_that_goes() {
        let was = generation();
        let (a, b) = (place("a/x", "Mouth", "Old Cave"), place("b/y", "Door", "Mill"));
        publish(vec![a.clone(), b.clone()]);
        assert_eq!((names(), generation()), (vec!["Old Cave".to_owned(), "Mill".to_owned()], was + 1));
        publish(vec![a.clone(), b.clone()]);
        assert_eq!(generation(), was + 1, "the same list: no new generation");

        assert!(!ask(2), "past the list");
        assert_eq!(take(), None);
        assert!(ask(0) && ask(1), "a later ask takes an earlier one's place");
        assert_eq!((take(), take()), (Some(b), None), "taken once");

        assert!(ask(1));
        publish(vec![a.clone()]);
        assert_eq!(take(), None, "its mod went: let go");
        assert_eq!((again(place("b/y", "Door", "Mill")), take()), (Some(0), None), "as one picked too early");

        // (picked while another travel is under way: it waits its turn, no longer than that takes)
        assert!(ask(0));
        for n in 0..WAIT {
            assert_eq!(again(take().unwrap()), Some(n));
        }
        assert_eq!((again(take().unwrap()), take()), (None, None), "let go");
        assert!(ask(0));
        let early = take().unwrap();
        assert!(ask(0) && again(early.clone()) == Some(0) && take() == Some(early), "one picked since stays");

        publish(vec![a, place("b/y", "Cave", "Old Cave")]);
        assert_eq!(names(), ["Old Cave (a/x)", "Old Cave (b/y)"], "one name twice: the mods' ids tell them apart");
        publish(Vec::new());
        assert!(names().is_empty());
    }
}
