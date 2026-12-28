//! Link's grapple bounce rule. The game has already chosen the hit and tested its
//! surface. The next instruction combines that result with a separate game condition.

use core::sync::atomic::{AtomicU8, Ordering};

use game_sites::{MainThread, SiteCx, SiteId, chain};
use guest::GuestCtx;

use crate::layout::{actors as actor, grapple as hit, player};
use crate::triggers::code;

/// The surface result in the grapple impact caller.
pub const SITE: &str = "rules.grappleBounce";

/// A version record checks the build's table. The running game also needs the engine callback.
#[must_use]
pub fn placed() -> bool {
    // The impact's owner is checked against Link as seen by his normal player update.
    game_sites::placed(SITE)
        && game_sites::placed("player.update")
        && crate::locations::Location::actors_vtable.addr() != 0
        && (cfg!(feature = "fake") || SiteId::by_name(SITE).is_some_and(chain::owner_is_engine))
}

/// Link's grappling tools. The discriminants are bits in the published rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Tool {
    /// Hookshot.
    Hookshot = 1,
    /// Longshot.
    Longshot = 2,
}

/// Combined selection of all active rules.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tools(u8);

impl Tools {
    /// A rule must select at least one tool.
    #[must_use]
    pub fn selected(hookshot: bool, longshot: bool) -> Option<Self> {
        match (hookshot, longshot) {
            (false, false) => None,
            (true, false) => Some(Self(Tool::Hookshot as u8)),
            (false, true) => Some(Self(Tool::Longshot as u8)),
            (true, true) => Some(Self(Tool::Hookshot as u8 | Tool::Longshot as u8)),
        }
    }

    /// Keep a tool enabled until its last owner withdraws it.
    pub fn include(&mut self, other: Self) {
        self.0 |= other.0;
    }

    fn allows(self, tool: Tool) -> bool {
        self.0 & tool as u8 != 0
    }
}

fn with_selection<R>(f: impl FnOnce(&AtomicU8) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        static ACTIVE: AtomicU8 = AtomicU8::new(0);
        f(&ACTIVE)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        std::thread_local! {
            static ACTIVE: AtomicU8 = const { AtomicU8::new(0) };
        }
        ACTIVE.with(f)
    }
}

/// Publish both selections together at the frame's rules step.
pub fn publish(_main: &MainThread, tools: Tools) {
    with_selection(|active| active.store(tools.0, Ordering::Release));
}

/// Take back permissions before the loader delivers callbacks. Never activate a pending rule early.
pub fn retain(_main: &MainThread, tools: Tools) {
    with_selection(|active| active.fetch_and(tools.0, Ordering::AcqRel));
}

/// A new fake world starts without any of the previous world's rules.
#[cfg(feature = "fake")]
pub fn fake_reset() {
    with_selection(|active| active.store(0, Ordering::Release));
}

/// A simulated bounce by Link. Other outcomes stay with the fake game.
#[cfg(feature = "fake")]
#[must_use]
pub fn test_bounce(tool: Tool) -> bool {
    with_selection(|active| Tools(active.load(Ordering::Acquire)).allows(tool))
}

// The current tool must be resolving its own impact. A stale actor address alone
// cannot prove ownership. Copy the actor link and check the handle, id and live actor.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Identity {
    handle: u64,
    id: u32,
    serial: u32,
}

fn live(address: u64) -> Option<Identity> {
    if address == 0 || !address.is_multiple_of(8) {
        return None;
    }
    let serial = actor::SERIAL.copy(address).filter(|v| *v != 0)?;
    let handle = actor::HANDLE.copy(address).filter(|p| *p != 0)?;
    let id = actor::HANDLE_ID.copy(handle).filter(|id| *id != 0 && *id != u32::MAX)?;
    if actor::HANDLE_ACTOR.copy(handle)? != address
        || (actor::STATE_TEARDOWN_FIRST..=actor::STATE_TEARDOWN_LAST).contains(&actor::STATE.copy(address)?)
    {
        return None;
    }
    Some(Identity { handle, id, serial })
}

fn equipped(link: u64) -> Option<Tool> {
    let components = player::COMPONENTS.copy(link)?;
    let data = player::COMPONENTS_PLAYER.copy(components)?;
    match player::ZR_ITEM.copy(data)? {
        code::HOOKSHOT => Some(Tool::Hookshot),
        code::LONGSHOT => Some(Tool::Longshot),
        _ => None,
    }
}

fn impact_tool(g: &GuestCtx<'_>, link: u64) -> Option<Tool> {
    let receiver = g.x(hit::RECEIVER);
    let projectile = g.x(hit::PROJECTILE);
    if receiver == 0
        || !receiver.is_multiple_of(8)
        || projectile == link
        || hit::RECEIVER_ACTOR.copy(receiver)? != projectile
    {
        return None;
    }
    let impact = g.x(hit::IMPACT);
    // The local flags are in the current stack frame on this path. Reject a
    // different record or a state in which another decision has already been made.
    if g.sp() == 0
        || g.sp().checked_add(hit::IMPACT_IN_FRAME)? != impact
        || hit::FLAGS.copy(impact)? != hit::INITIAL_CONTACT
    {
        return None;
    }
    let owner = projectile.checked_add(hit::OWNER)?;
    let head = live(projectile)?;
    let player = live(link)?;
    if actor::LINK_HANDLE.copy(owner)? != player.handle || actor::LINK_ID.copy(owner)? != player.id {
        return None;
    }
    let tool = equipped(link)?;
    (live(projectile)? == head && live(link)? == player).then_some(tool)
}

fn apply(g: &mut GuestCtx<'_>, selected: Tools, trace: bool, read: impl FnOnce(&GuestCtx<'_>) -> Option<Tool>) {
    let result = g.x(hit::HOOKABLE);
    if result > 1 || (result != 0 && !trace) || (selected.0 == 0 && !trace) {
        return;
    }
    let Some(tool) = read(g) else { return };
    let change = result == 0 && selected.allows(tool);
    if change {
        g.set_w(hit::HOOKABLE, 1);
    }
    if trace {
        host_sys::log::info(&format!("grapple: {tool:?} surface accepted={} changed={change}", result == 1));
    }
}

/// Before the caller consumes the surface result. The ordinary trace can verify
/// both paths without any installed mod. No tracing or contact reads when idle.
pub(crate) fn on_bounce(cx: &mut SiteCx<'_, '_>) -> i32 {
    let selected = with_selection(|active| Tools(active.load(Ordering::Acquire)));
    let trace = crate::menus::trace();
    if (selected.0 != 0 || trace) && cx.answers() {
        apply(cx.guest(), selected, trace, |g| impact_tool(g, crate::player::now_actor_copied()?));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::testing::{MISC, actor as address, components, put_actor, world};
    use host_sys::fake;

    #[test]
    fn grapple_selections_are_independent_and_merge() {
        assert!(Tools::selected(false, false).is_none());
        let mut tools = Tools::selected(true, false).unwrap();
        assert!(tools.allows(Tool::Hookshot));
        assert!(!tools.allows(Tool::Longshot));
        tools.include(Tools::selected(false, true).unwrap());
        assert!(tools.allows(Tool::Hookshot));
        assert!(tools.allows(Tool::Longshot));
    }

    #[test]
    fn grapple_never_reads_an_idle_shot_or_changes_a_success() {
        let mut raw = guest::Ctx::zeroed();
        let mut g = GuestCtx::new(&mut raw);
        apply(&mut g, Tools::default(), false, |_| panic!("idle shot"));
        assert_eq!(g.x(hit::HOOKABLE), 0);
        let hook = Tools::selected(true, false).unwrap();
        for value in [1, 2, 1 << 32, u64::MAX] {
            g.set_x(hit::HOOKABLE, value);
            apply(&mut g, hook, false, |_| panic!("stock or unknown result"));
            assert_eq!(g.x(hit::HOOKABLE), value);
        }
        g.set_x(hit::HOOKABLE, 0);
        apply(&mut g, hook, false, |_| None);
        apply(&mut g, hook, false, |_| Some(Tool::Longshot));
        assert_eq!(g.x(hit::HOOKABLE), 0);
        apply(&mut g, hook, false, |_| Some(Tool::Hookshot));
        assert_eq!(g.x(hit::HOOKABLE), 1);
    }

    const LINK: u64 = address(1);
    const TIP: u64 = address(2);
    const RECEIVER: u64 = MISC;
    const DATA: u64 = MISC + 0x1000;
    const LOCAL: u64 = MISC + 0x2000;
    const HANDLE: u64 = MISC + 0x3000;

    fn shot() -> guest::Ctx {
        world();
        for (index, handle, id) in [(1, HANDLE, 17), (2, HANDLE + 0x100, 19)] {
            put_actor(index, id);
            let actor = address(index);
            fake::write_u64(actor + actor::HANDLE.offset(), handle);
            fake::write_u64(handle + actor::HANDLE_ACTOR.offset(), actor);
            fake::write_u32(handle + actor::HANDLE_ID.offset(), id);
            fake::write_u32(actor + actor::STATE.offset(), 0);
        }
        fake::write_u64(components(1) + player::COMPONENTS_PLAYER.offset(), DATA);
        fake::write_u32(DATA + player::ZR_ITEM.offset(), code::HOOKSHOT);
        fake::write_u64(TIP + hit::OWNER + actor::LINK_HANDLE.offset(), HANDLE);
        fake::write_u32(TIP + hit::OWNER + actor::LINK_ID.offset(), 17);
        fake::write_u64(RECEIVER + hit::RECEIVER_ACTOR.offset(), TIP);
        fake::write_u32(LOCAL + hit::FLAGS.offset(), u32::from(hit::INITIAL_CONTACT));
        let mut raw = guest::Ctx::zeroed();
        raw.x[31] = LOCAL - hit::IMPACT_IN_FRAME;
        let mut g = GuestCtx::new(&mut raw);
        g.set_x(hit::IMPACT, LOCAL);
        g.set_x(hit::RECEIVER, RECEIVER);
        g.set_x(hit::PROJECTILE, TIP);
        raw
    }

    #[test]
    fn grapple_dispatch_changes_only_the_selected_bounce_without_tracing() {
        let mut raw = shot();
        assert!(!crate::menus::trace());
        let movement = address(3);
        fake::write_u64(components(1) + player::COMPONENTS_MOVEMENT.offset(), movement);
        fake::write_u64(movement + player::MOVEMENT_ACTOR.offset(), LINK);
        fake::advance(1);
        crate::player::seen(LINK);
        assert_eq!(crate::player::now_actor_copied(), Some(LINK));
        let main = MainThread::for_tests();
        for (hook, long) in [(true, false), (false, true)] {
            publish(&main, Tools::selected(hook, long).unwrap());
            for (item, expected) in [(code::HOOKSHOT, hook), (code::LONGSHOT, long)] {
                fake::write_u32(DATA + player::ZR_ITEM.offset(), item);
                GuestCtx::new(&mut raw).set_x(hit::HOOKABLE, 0);
                assert_eq!(crate::engine::run_site(SITE, &mut raw), 0);
                assert_eq!(GuestCtx::new(&mut raw).x(hit::HOOKABLE), u64::from(expected));
            }
        }
        publish(&main, Tools::default());
    }

    #[test]
    fn grapple_uses_the_equipped_tool_and_preserves_the_other_condition() {
        let mut raw = shot();
        let mut g = GuestCtx::new(&mut raw);
        for (item, expected) in [(code::HOOKSHOT, Tool::Hookshot), (code::LONGSHOT, Tool::Longshot)] {
            fake::write_u32(DATA + player::ZR_ITEM.offset(), item);
            assert_eq!(impact_tool(&g, LINK), Some(expected));
            g.set_x(hit::HOOKABLE, 0);
            apply(&mut g, Tools::selected(true, true).unwrap(), false, |g| impact_tool(g, LINK));
            assert_eq!(g.x(hit::HOOKABLE), 1);
            assert_eq!(g.x(hit::RECEIVER), RECEIVER);
            assert_eq!(g.x(hit::PROJECTILE), TIP);
            assert_eq!(g.x(hit::IMPACT), LOCAL);
            assert_eq!(hit::FLAGS.copy(LOCAL), Some(hit::INITIAL_CONTACT));
        }
    }

    #[test]
    fn grapple_rejects_stale_links_other_items_and_unrecognised_impacts() {
        let mut raw = shot();
        let g = GuestCtx::new(&mut raw);
        assert!(impact_tool(&g, LINK).is_some());
        fake::write_u32(DATA + player::ZR_ITEM.offset(), code::BOW);
        assert!(impact_tool(&g, LINK).is_none());
        fake::write_u32(DATA + player::ZR_ITEM.offset(), code::LONGSHOT);
        fake::write_u32(TIP + hit::OWNER + actor::LINK_ID.offset(), 18);
        assert!(impact_tool(&g, LINK).is_none());
        fake::write_u32(TIP + hit::OWNER + actor::LINK_ID.offset(), 17);
        fake::write_u32(LOCAL + hit::FLAGS.offset(), 0);
        assert!(impact_tool(&g, LINK).is_none());
        fake::write_u32(LOCAL + hit::FLAGS.offset(), u32::MAX);
        assert!(impact_tool(&g, LINK).is_none());
        let mut raw = shot();
        let mut g = GuestCtx::new(&mut raw);
        g.set_x(hit::IMPACT, LOCAL - 1);
        assert!(impact_tool(&g, LINK).is_none());
        fake::write_u32(LOCAL + 16 + hit::FLAGS.offset(), u32::from(hit::INITIAL_CONTACT));
        g.set_x(hit::IMPACT, LOCAL + 16);
        assert!(impact_tool(&g, LINK).is_none());
        g.set_x(hit::IMPACT, LOCAL);
        fake::write_u64(RECEIVER + hit::RECEIVER_ACTOR.offset(), LINK);
        assert!(impact_tool(&g, LINK).is_none());
        fake::write_u64(RECEIVER + hit::RECEIVER_ACTOR.offset(), TIP);
        fake::write_u32(TIP + actor::STATE.offset(), actor::STATE_TEARDOWN_FIRST);
        assert!(impact_tool(&g, LINK).is_none());
    }
}
