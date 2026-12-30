//! Use the native point and beam selector. Only selected, live, non-lock-on aim may contribute a cue.
use super::{Identity, Tool, Tools, equipped, live, materials, with_selection};
use crate::layout::{grapple as field, player};
use core::cell::Cell;
use core::sync::atomic::Ordering;
use game_api::StateGame;
use game_sites::SiteCx;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner(Identity, Tool, u64);

#[cfg(test)]
thread_local! { static HELD: Cell<bool> = const { Cell::new(false) }; }

fn held() -> bool {
    #[cfg(test)]
    {
        HELD.get()
    }
    #[cfg(not(test))]
    {
        use host_sys::input::{Button, HID_BITS, buttons_given};
        buttons_given() & (1u64 << HID_BITS[Button::Zr as usize]) != 0
    }
}

// target() returns None for both empty and unreadable links. Only a
// positively empty link is evidence of free aim during a lock transition.
fn free_aim() -> bool {
    let var = crate::locations::Location::player_attention.addr();
    if var == 0 {
        return false;
    }
    let Some(system) = crate::mem::copy::<u64>(var, 0).filter(|p| *p != 0 && p.is_multiple_of(8)) else { return false };
    let Some(link) = system.checked_add(player::ATTENTION_LOCK_ON) else { return false };
    matches!(crate::rules::link_state(link, crate::rules::Reads::Copied), crate::rules::Linked::Empty)
}

fn current() -> Option<Owner> {
    if !with_selection(|s| s.load(Ordering::Acquire) >> 2 != 0)
        || !crate::Game.in_play()
        || crate::session::loading()
        || !held()
        || !free_aim()
    {
        return None;
    }
    let link = crate::player::now_actor_copied()?;
    let owner = live(link)?;
    let tool = equipped(link)?;
    let rules = with_selection(|s| Tools(s.load(Ordering::Acquire)));
    if !rules.filtered(tool) {
        return None;
    }
    let parts = player::COMPONENTS.copy(link)?;
    let base = field::SIGHT_COMPONENT.copy(parts)?;
    if base == 0 || !base.is_multiple_of(8) || live(link)? != owner {
        return None;
    }
    Some(Owner(owner, tool, base))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Aim(Owner, u64);
#[derive(Clone, Copy)]
struct Hit {
    aim: Aim,
    pair: u64,
    tags: u64,
}

thread_local! {
    static SAMPLE: Cell<Option<Aim>> = const { Cell::new(None) };
    static HIT: Cell<Option<Hit>> = const { Cell::new(None) };
}

pub(crate) fn begin(cx: &mut SiteCx<'_, '_>) -> i32 {
    HIT.set(None);
    SAMPLE.set(None);
    if !cx.answers() {
        return 0;
    }
    let Some(owner) = current() else {
        return 0;
    };
    let g = cx.guest();
    if owner.2 == g.x(field::SIGHT_OWNER) && g.sp() != 0 {
        SAMPLE.set(Some(Aim(owner, g.sp())));
    }
    0
}

fn primary(valid: bool, flags: Option<u16>) -> bool {
    valid && flags == Some(1)
}

pub(crate) fn decide(cx: &mut SiteCx<'_, '_>) -> i32 {
    HIT.set(None);
    let Some(aim) = SAMPLE.take() else {
        return 0;
    };
    if !cx.answers() {
        return 0;
    }
    let g = cx.guest();
    let base = (aim.0).2;
    let yes = primary(g.x(field::SIGHT_VALID) & 1 == 1, field::SIGHT_FLAGS.copy(base));
    let pair = field::SIGHT_PAIR.copy(base);
    if yes
        && g.sp() == aim.1
        && current() == Some(aim.0)
        && let Some(pair) = pair
        && materials::matches((aim.0).1, pair)
        && let Some(tags) = field::SIGHT_TAGS.copy(base)
    {
        HIT.set(Some(Hit { aim, pair, tags }));
    }
    0
}

fn presented(allowed: bool, mask: u64, seen: u64, actual: u64) -> Option<u64> {
    if !allowed || mask != field::SIGHT_MASK || seen != actual || seen & mask != 0 {
        return None;
    }
    Some(seen | mask.isolate_lowest_one())
}

// Use the disposable operand at the active sight's final test. Never
// change the contact, the component or any persistent particle state.
pub(crate) fn choose(cx: &mut SiteCx<'_, '_>) -> i32 {
    let Some(hit) = HIT.take() else {
        return 0;
    };
    if !cx.answers() {
        return 0;
    }
    let owner = hit.aim.0;
    let g = cx.guest();
    let same = hit.aim.1 == g.sp()
        && current() == Some(owner)
        && field::SIGHT_FLAGS.copy(owner.2) == Some(1)
        && field::SIGHT_PAIR.copy(owner.2) == Some(hit.pair)
        && materials::matches(owner.1, hit.pair)
        && field::SIGHT_TAGS.copy(owner.2) == Some(hit.tags);
    let changed = presented(same, g.x(field::SIGHT_MASK_REG), g.x(field::SIGHT_OPERAND), hit.tags);
    if let Some(value) = changed {
        g.set_x(field::SIGHT_OPERAND, value);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grapple_sight_dispatch_requires_a_fresh_matching_free_aim() {
        use super::super::tests::{filtered, see_player, shot};
        use crate::actors::testing::{MISC, components};
        use crate::layout::actors;
        use crate::locations::{Location, fake as locations};
        use host_sys::fake;
        let _menus = crate::lock(&crate::menus::PAUSE_TESTS);
        crate::menus::forget_screens();
        let mut raw = shot();
        see_player();
        let main = game_sites::MainThread::for_tests();
        let mut rules = filtered();
        rules.include(Tools::selected(true, false).unwrap(), None);
        rules.publish(&main, false);
        let var = MISC + 0x4000;
        let system = MISC + 0x5000;
        let base = MISC + 0x7000;
        locations::set(Location::player_attention, var);
        fake::write_u64(var, system);
        let lock = system + player::ATTENTION_LOCK_ON;
        let id = lock + actors::LINK_ID.offset();
        fake::write_u32(id, u32::MAX);
        fake::write_u64(lock + actors::LINK_HANDLE.offset(), var);
        fake::write_u64(field::SIGHT_COMPONENT.addr(components(1)).unwrap(), base);
        fake::write_u32(field::SIGHT_FLAGS.addr(base).unwrap(), 1);
        fake::write_u64(field::SIGHT_TAGS.addr(base).unwrap(), 0);
        let sample = |raw: &mut guest::Ctx, material| {
            fake::write_u64(field::SIGHT_PAIR.addr(base).unwrap(), material);
            guest::GuestCtx::new(raw).set_x(field::SIGHT_OWNER, base);
            assert_eq!(crate::engine::run_site("rules.grappleAimStart", raw), 0);
            guest::GuestCtx::new(raw).set_x(field::SIGHT_VALID, 1);
            assert_eq!(crate::engine::run_site("rules.grappleAimResult", raw), 0);
        };
        let draw = |raw: &mut guest::Ctx| {
            let mut g = guest::GuestCtx::new(raw);
            g.set_x(field::SIGHT_MASK_REG, field::SIGHT_MASK);
            g.set_x(field::SIGHT_OPERAND, 0);
            assert_eq!(crate::engine::run_site("rules.grappleMaterialSight", raw), 0);
            guest::GuestCtx::new(raw).x(field::SIGHT_OPERAND)
        };
        HELD.set(true);
        sample(&mut raw, 0);
        assert_ne!(draw(&mut raw), 0);
        assert_eq!(draw(&mut raw), 0);
        sample(&mut raw, 1);
        assert_ne!(draw(&mut raw), 0);
        sample(&mut raw, 2);
        assert_eq!(draw(&mut raw), 0);
        sample(&mut raw, 0);
        HELD.set(false);
        assert_eq!(draw(&mut raw), 0);
        HELD.set(true);
        sample(&mut raw, 0);
        fake::write_u32(id, 8);
        assert_eq!(draw(&mut raw), 0);
        fake::write_u32(id, u32::MAX);
        sample(&mut raw, 0);
        let mut other = super::super::Selection::default();
        other.include(Tools::selected(true, false).unwrap(), Some("tile"));
        other.publish(&main, true);
        assert_eq!(draw(&mut raw), 0);
        sample(&mut raw, 1);
        assert_ne!(draw(&mut raw), 0);
        HELD.set(false);
        super::super::Selection::default().publish(&main, false);
    }

    #[test]
    fn grapple_material_sight_tests_only_the_current_primary_material() {
        let mask = field::SIGHT_MASK;
        for flags in [None, Some(0), Some(1), Some(256), Some(257)] {
            assert_eq!(primary(true, flags), flags == Some(1));
            assert!(!primary(false, flags));
        }
        let stone = (!mask) & 123;
        assert_eq!(presented(false, mask, stone, stone), None);
        assert_eq!(presented(true, 0, stone, stone), None);
        assert_eq!(presented(true, mask, stone, !stone), None);
        assert_eq!(presented(true, mask, mask, mask), None);
        let cue = presented(true, mask, stone, stone).unwrap();
        assert_ne!(cue & mask, 0);
        assert_eq!(cue & !mask, stone);
        let changed = [true, false, true, false].map(|live| presented(live, mask, stone, stone));
        assert_eq!(changed, [Some(cue), None, Some(cue), None]);
    }
}
