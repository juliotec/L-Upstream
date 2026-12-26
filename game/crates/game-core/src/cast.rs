//! Who a talk brings in when a mod's copy of a character starts it (`content.actor`'s `from`; the sites
//! `event.castStarter` and `event.castOther`).
//!
//! An event flow names its actors. When a talk starts, the game takes each one from the scene, and makes the ones that
//! are not there; an actor of the name of who started the talk is that one. A copy talks through the flow of the
//! character it was copied from, which can name that character (`Npc_Hylia_012_Child` in his own talk): the copy has
//! another name, so the game made the original too, beside the copy, for the talk's length.
//!
//! So for a talk that a copy starts, the character it was copied from is the copy itself, and another character of the
//! flow is taken from the scene when it is there and is not made when it is not. An actor whose create method asks to
//! be made (`"create": true` of a flow patch's op, the game's method 2) never comes to these sites. A talk that a
//! character of the game starts, a cutscene and the flows' systems, items and props are cast as the game does.
//!
//! It runs once for each actor of a flow as its talk starts, not each frame; with no copy in the game each site costs
//! one load.

use std::collections::BTreeMap;

use game_sites::SiteFn;
use guest::GuestCtx;

use crate::layout::cast as layout;
use crate::mem::Field;
use crate::rewards::guest_text;

// Process-global in the game; per-thread in tests and `fake` builds so parallel tests cannot overwrite each other.
#[cfg(not(any(test, feature = "fake")))]
mod store {
    use core::sync::atomic::{AtomicBool, Ordering};
    use std::collections::BTreeMap;
    use std::sync::{PoisonError, RwLock};

    /// The mods' copies of the game's characters now: each one's actor file, and the game's it was copied from.
    static COPIES: RwLock<BTreeMap<Vec<u8>, Vec<u8>>> = RwLock::new(BTreeMap::new());
    /// There is a copy: the one load a site costs while there is none.
    static ANY: AtomicBool = AtomicBool::new(false);

    pub(super) fn set(of: BTreeMap<Vec<u8>, Vec<u8>>) {
        let mut now = COPIES.write().unwrap_or_else(PoisonError::into_inner);
        ANY.store(!of.is_empty(), Ordering::Relaxed);
        *now = of;
    }

    pub(super) fn any() -> bool {
        ANY.load(Ordering::Relaxed)
    }

    pub(super) fn with<R>(f: impl FnOnce(&BTreeMap<Vec<u8>, Vec<u8>>) -> R) -> R {
        f(&COPIES.read().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(any(test, feature = "fake"))]
mod store {
    use core::cell::RefCell;
    use std::collections::BTreeMap;

    thread_local! {
        static COPIES: RefCell<BTreeMap<Vec<u8>, Vec<u8>>> = const { RefCell::new(BTreeMap::new()) };
    }

    pub(super) fn set(of: BTreeMap<Vec<u8>, Vec<u8>>) {
        COPIES.with(|c| *c.borrow_mut() = of);
    }

    pub(super) fn any() -> bool {
        COPIES.with(|c| !c.borrow().is_empty())
    }

    pub(super) fn with<R>(f: impl FnOnce(&BTreeMap<Vec<u8>, Vec<u8>>) -> R) -> R {
        COPIES.with(|c| f(&c.borrow()))
    }
}

/// Who one actor of a flow is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cast {
    /// The actor that started the talk.
    Starter,
    /// The one in the scene, or nobody.
    InScene,
}

/// The mods' copies from now on, in the place of those before: each one's actor file and the game's actor it was copied
/// from. Any thread.
pub fn copies(of: impl IntoIterator<Item = (String, String)>) {
    let of: BTreeMap<_, _> = of.into_iter().map(|(copy, from)| (copy.into_bytes(), from.into_bytes())).collect();
    store::set(of);
}

/// The game's actor a mod's copy was copied from, `None` for an actor of the game's.
#[must_use]
pub fn copied_from(actor: &str) -> Option<String> {
    store::with(|copies| copies.get(actor.as_bytes()).map(|from| String::from_utf8_lossy(from).into_owned()))
}

/// Whether an actor file is a character's: a person, a creature or an enemy. Navi is with Link in every scene, and who
/// starts an event is not a character's name.
fn character(name: &[u8]) -> bool {
    [&b"Npc_"[..], b"Animal_", b"Enemy_"].iter().any(|kind| name.starts_with(kind))
        && !matches!(name, b"Npc_Navi" | b"Npc_EventStarter")
}

/// Who the actor `name` (`instance`) of a flow is, in a talk `starter` starts: `None` as the game casts it.
#[must_use]
pub fn cast(name: &[u8], instance: &[u8], starter: &[u8]) -> Option<Cast> {
    store::with(|copies| {
        let from = copies.get(starter)?;
        if name == starter {
            return None;
        }
        if name == from.as_slice() && instance.is_empty() {
            return Some(Cast::Starter);
        }
        character(name).then_some(Cast::InScene)
    })
}

/// Whether the actor at the site is `who`.
fn is(g: &GuestCtx<'_>, who: Cast) -> i32 {
    if !store::any() {
        return 0;
    }
    let (member, starter) = (g.x(layout::MEMBER_REG), g.x(layout::STARTER_REG));
    let text = |at: Option<u64>| at.map(|p| guest_text(p, layout::NAME_MAX)).unwrap_or_default();
    let of_flow = |field: Field<u64>| text(field.read_ptr(member).and_then(|p| p.checked_add(layout::TEXT)));
    let starter = text(layout::ACTOR_NAME.read_ptr(starter));
    let (name, instance) = (of_flow(layout::MEMBER_NAME), of_flow(layout::MEMBER_INSTANCE));
    i32::from(cast(&name, &instance, &starter) == Some(who))
}

/// This module's engine callbacks, by site (for `engine::install`).
pub(crate) const ENGINE_CALLBACKS: &[(&str, SiteFn)] = &[
    ("event.castStarter", |cx| is(cx.guest(), Cast::Starter)),
    ("event.castOther", |cx| is(cx.guest(), Cast::InScene)),
];

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::fake;

    const BASE: u64 = 0x8000_0000;
    const MEMBER: u64 = BASE + 0x1000;
    const STARTER: u64 = BASE + 0x2000;

    /// What the two sites answer for the flow's actor `name` (`instance`) in a talk `starter` starts.
    fn sites(name: &str, instance: &str, starter: &str) -> (i32, i32) {
        fake::reset();
        fake::map(BASE, 0x4000);
        let flow_text = |field: Field<u64>, at: u64, t: &str| {
            fake::write(at, &u16::try_from(t.len()).unwrap().to_le_bytes());
            fake::write(at + layout::TEXT, format!("{t}\0").as_bytes());
            fake::write_u64(MEMBER + field.offset(), at);
        };
        flow_text(layout::MEMBER_NAME, BASE + 0x100, name);
        flow_text(layout::MEMBER_INSTANCE, BASE + 0x200, instance);
        fake::write(BASE + 0x300, format!("{starter}\0").as_bytes());
        fake::write_u64(STARTER + layout::ACTOR_NAME.offset(), BASE + 0x300);
        let mut raw = guest::Ctx::zeroed();
        let mut g = GuestCtx::new(&mut raw);
        g.set_x(layout::MEMBER_REG, MEMBER);
        g.set_x(layout::STARTER_REG, STARTER);
        (is(&g, Cast::Starter), is(&g, Cast::InScene))
    }

    #[test]
    fn a_copys_talk_brings_in_neither_its_original_nor_anyone_not_there() {
        const COPY: &str = "Npc_M0a1b2c3d_Boss";
        copies([]);
        assert_eq!(sites("Npc_Boss", "", COPY), (0, 0), "no copy: as the game casts it");
        copies([(COPY.to_owned(), "Npc_Boss".to_owned())]);
        assert_eq!((copied_from(COPY).as_deref(), copied_from("Npc_Boss")), (Some("Npc_Boss"), None));

        assert_eq!(sites("Npc_Boss", "", COPY), (1, 0), "the one it was copied from is the copy");
        assert_eq!(sites("Npc_Boss", "2", COPY), (0, 1), "a second one of him is another");
        for other in ["Npc_Worker", "Animal_Dog", "Enemy_Poe"] {
            assert_eq!(sites(other, "", COPY), (0, 1), "{other}: the one in the scene, or nobody");
        }
        for own in [COPY, "Npc_Navi", "Npc_EventStarter", "GameDataActor", "Player_Event", "Obj_Rupee_Blue"] {
            assert_eq!(sites(own, "", COPY), (0, 0), "{own}: as the game casts it");
        }
        for game in ["Npc_Boss", "Npc_Worker"] {
            assert_eq!(sites("Npc_Boss", "", game), (0, 0), "{game} starts it: the game's own talk");
        }
        // (torn records name nobody)
        let mut raw = guest::Ctx::zeroed();
        assert_eq!(is(&GuestCtx::new(&mut raw), Cast::Starter), 0);
        copies([]);
        assert_eq!(sites("Npc_Boss", "", COPY), (0, 0), "the copies gone");
    }

    #[test]
    fn another_threads_copies_do_not_replace_this_threads() {
        const MINE: &str = "Npc_M0a1b2c3d_Mine";
        const THEIRS: &str = "Npc_M0a1b2c3d_Theirs";
        copies([(MINE.to_owned(), "Npc_Boss".to_owned())]);
        std::thread::scope(|s| {
            s.spawn(|| copies([(THEIRS.to_owned(), "Npc_Worker".to_owned())]));
        });
        assert_eq!(copied_from(MINE).as_deref(), Some("Npc_Boss"), "another thread cleared this thread's copies");
        assert_eq!(copied_from(THEIRS), None, "another thread's copies leaked into this thread");
        copies([]);
    }
}
