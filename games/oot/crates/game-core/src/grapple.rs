//! Link's grapple bounce rule. The game has already chosen the hit and tested its
//! surface. The next instruction combines that result with a separate game condition.

pub mod reach;

pub mod materials;
pub(crate) mod sight;

use core::sync::atomic::{AtomicU8, Ordering};

use game_sites::{MainThread, SiteCx, SiteId, chain};
use guest::GuestCtx;

use crate::actors::ActorRef;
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

/// The optional material rule needs both the impact and the live sight.
#[must_use]
pub fn material_placed() -> bool {
    placed()
        && crate::locations::Location::player_attention.addr() != 0
        && ["rules.grappleAimStart", "rules.grappleAimResult", "rules.grappleMaterialSight"].into_iter().all(|site| {
            game_sites::placed(site)
                && (cfg!(feature = "fake") || SiteId::by_name(site).is_some_and(chain::owner_is_engine))
        })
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

    fn filtered(self, tool: Tool) -> bool {
        self.0 & ((tool as u8) << 2) != 0
    }

    fn accepts(self, tool: Tool, pair: impl FnOnce() -> Option<u64>) -> bool {
        self.allows(tool)
            || self.filtered(tool)
                && pair().and_then(materials::row).is_some_and(|r| r.allows(tool) || r.filtered(tool))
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

/// Unrestricted tools and independent selections by primary material.
#[derive(Default)]
pub struct Selection {
    tools: Tools,
    filters: std::collections::BTreeMap<String, Tools>,
}

impl Selection {
    /// Combine one registered owner's choice at the normal rules step.
    pub fn include(&mut self, tools: Tools, name: Option<&str>) {
        if let Some(name) = name {
            self.filters.entry(name.to_owned()).or_default().include(tools);
            self.tools.0 |= tools.0 << 2;
        } else {
            self.tools.include(tools);
        }
    }

    /// Withdrawals may narrow the active table, never enable pending requests.
    pub fn publish(&self, _main: &MainThread, withdrawing: bool) {
        with_selection(|active| {
            if (self.tools.0 | active.load(Ordering::Acquire)) >> 2 != 0 {
                materials::update(self, withdrawing);
            }
            if withdrawing {
                active.fetch_and(self.tools.0, Ordering::AcqRel);
            } else {
                active.store(self.tools.0, Ordering::Release);
            }
        });
    }
}

/// A new fake world starts without any of the previous world's rules.
#[cfg(feature = "fake")]
pub fn fake_reset() {
    reach::reset();
    with_selection(|active| active.store(0, Ordering::Release));
    materials::reset();
}

/// A simulated bounce by Link. Other outcomes stay with the fake game.
#[cfg(feature = "fake")]
#[must_use]
pub fn test_bounce(tool: Tool) -> bool {
    test_surface(tool, None)
}

/// Resolve a simulated bounce on a named surface, or on an unknown surface when omitted.
#[cfg(feature = "fake")]
#[must_use]
pub fn test_surface(tool: Tool, material: Option<&str>) -> bool {
    with_selection(|active| Tools(active.load(Ordering::Acquire)).accepts(tool, || materials::test_pair(material?)))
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
    if receiver == 0 || !receiver.is_multiple_of(8) || hit::RECEIVER_ACTOR.copy(receiver)? != projectile {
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
    projectile_tool(projectile, link).map(|(tool, ..)| tool)
}

// Launch and impact each require a live head with a current link to this player.
fn projectile_tool(projectile: u64, link: u64) -> Option<(Tool, ActorRef, ActorRef)> {
    if projectile == link {
        return None;
    }
    let owner = projectile.checked_add(hit::OWNER)?;
    let head = live(projectile)?;
    let player = live(link)?;
    if actor::LINK_HANDLE.copy(owner)? != player.handle || actor::LINK_ID.copy(owner)? != player.id {
        return None;
    }
    let tool = equipped(link)?;
    (live(projectile)? == head && live(link)? == player).then_some((
        tool,
        ActorRef { address: projectile, serial: head.serial },
        ActorRef { address: link, serial: player.serial },
    ))
}

fn apply(g: &mut GuestCtx<'_>, selected: Tools, trace: bool, read: impl FnOnce(&GuestCtx<'_>) -> Option<Tool>) {
    let result = g.x(hit::HOOKABLE);
    if result > 1 || (result != 0 && !trace) || (selected.0 == 0 && !trace) {
        return;
    }
    let Some(tool) = read(g) else { return };
    let change = result == 0 && selected.accepts(tool, || hit::SURFACE_MATERIAL.copy(g.x(hit::IMPACT)));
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

    fn publish(main: &MainThread, tools: Tools) {
        let mut s = Selection::default();
        s.include(tools, None);
        s.publish(main, false);
    }

    pub(super) fn see_player() {
        let movement = address(3);
        fake::write_u64(components(1) + player::COMPONENTS_MOVEMENT.offset(), movement);
        fake::write_u64(movement + player::MOVEMENT_ACTOR.offset(), LINK);
        fake::advance(1);
        crate::player::seen(LINK);
        assert_eq!(crate::player::now_actor_copied(), Some(LINK));
    }

    pub(super) fn filtered() -> Selection {
        materials::fixture();
        selections()
    }

    fn selections() -> Selection {
        let mut selection = Selection::default();
        selection.include(Tools::selected(true, true).unwrap(), Some("fabric"));
        selection.include(Tools::selected(true, false).unwrap(), Some("tile"));
        selection
    }

    #[test]
    fn grapple_keeps_a_match_when_the_tool_becomes_unrestricted_mid_impact() {
        let main = MainThread::for_tests();
        let mut raw = shot();
        let mut g = GuestCtx::new(&mut raw);
        fake::write_u64(hit::SURFACE_MATERIAL.addr(LOCAL).unwrap(), 0);
        let hook = Tools::selected(true, false).unwrap();
        let mut all = Selection::default();
        all.include(hook, None);

        filtered().publish(&main, false);
        let active = || with_selection(|a| Tools(a.load(Ordering::Acquire)));
        assert!(active().accepts(Tool::Hookshot, || Some(0)));
        // A worker has read the tool mask. Publish while it checks the owner,
        // before it reads the material. Both rules accept this surface.
        apply(&mut g, active(), false, |_| {
            all.publish(&main, false);
            Some(Tool::Hookshot)
        });
        assert_eq!(g.x(hit::HOOKABLE), 1);
        assert!(active().allows(Tool::Hookshot));
        assert!(!materials::matches(Tool::Hookshot, 0), "no filtered sight for an unrestricted rule");

        // A withdrawal must not turn a pending unrestricted rule into a match.
        selections().publish(&main, false);
        let before = active();
        all.publish(&main, true);
        assert!(!before.accepts(Tool::Hookshot, || Some(0)));
        assert!(!active().allows(Tool::Hookshot));
        publish(&main, Tools::default());
    }

    #[test]
    fn grapple_filters_keep_each_owners_tools_and_do_not_activate_pending_requests() {
        let main = MainThread::for_tests();
        let hook = Tools::selected(true, false).unwrap();
        let mut both = filtered();
        both.include(hook, None);
        both.publish(&main, false);
        assert!(both.tools.accepts(Tool::Hookshot, || panic!("unrestricted")));
        assert!(materials::matches(Tool::Hookshot, 1));
        assert!(!materials::matches(Tool::Longshot, 1));
        // Preserve the published catalog, just as a rule added by another owner would.
        let mut pending = selections();
        pending.include(hook, Some("glass"));
        pending.publish(&main, true);
        let remaining = with_selection(|a| Tools(a.load(Ordering::Acquire)));
        assert!(remaining.accepts(Tool::Hookshot, || Some(0)));
        assert!(!remaining.accepts(Tool::Hookshot, || Some(2)));
        assert!(!remaining.accepts(Tool::Longshot, || None));
        pending.publish(&main, false);
        assert!(materials::matches(Tool::Hookshot, 2));
        publish(&main, Tools::default());
        assert!(!materials::matches(Tool::Hookshot, 0));
    }

    #[test]
    fn grapple_filters_use_only_the_current_impacts_primary_material() {
        let mut raw = shot();
        see_player();
        let main = MainThread::for_tests();
        filtered().publish(&main, false);
        for item in [code::HOOKSHOT, code::LONGSHOT] {
            fake::write_u32(DATA + player::ZR_ITEM.offset(), item);
            for (material, sub, native, expected) in [
                (0_u32, 0_u32, 0, 1),
                (1, 0, 0, u64::from(item == code::HOOKSHOT)),
                (2, 0, 0, 0),
                (0, 6, 0, 1),
                (0, 7, 0, 0),
                (3, 0, 0, 0),
                (2, 0, 1, 1),
                (0, 0, 2, 2),
            ] {
                fake::write_u64(LOCAL, if material == 0 { 2 } else { 0 });
                fake::write_u64(
                    hit::SURFACE_MATERIAL.addr(LOCAL).unwrap(),
                    u64::from(material) | (u64::from(sub) << 32),
                );
                GuestCtx::new(&mut raw).set_x(hit::HOOKABLE, native);
                assert_eq!(crate::engine::run_site(SITE, &mut raw), 0);
                assert_eq!(GuestCtx::new(&mut raw).x(hit::HOOKABLE), expected);
            }
        }
        publish(&main, Tools::default());
    }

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

    pub(super) fn shot() -> guest::Ctx {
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
    fn grapple_reach_dispatch_changes_only_the_current_players_tool() {
        let mut raw = shot();
        see_player();
        let main = MainThread::for_tests();
        let mut run = |who, item, native| {
            fake::write_u32(DATA + player::ZR_ITEM.offset(), item);
            let mut g = GuestCtx::new(&mut raw);
            g.set_x(hit::AIM_PLAYER, who);
            g.set_vreg_f32(hit::REACH, native);
            assert_eq!(crate::engine::run_site(reach::SITE, &mut raw), 0);
            let g = GuestCtx::new(&mut raw);
            assert_eq!(g.x(hit::AIM_PLAYER), who);
            g.vreg_f32(hit::REACH)
        };

        assert_eq!(run(LINK, code::HOOKSHOT, 10.0), 10.0);
        let both = reach::Reach::selected(Some(200), Some(300)).unwrap();
        reach::publish(&main, both);
        assert_eq!(run(LINK, code::HOOKSHOT, 10.0), 20.0);
        assert_eq!(run(LINK, code::LONGSHOT, 20.0), 60.0);
        assert_eq!(run(LINK, code::HOOKSHOT, 10.0), 20.0);
        assert_eq!(run(TIP, code::HOOKSHOT, 10.0), 10.0);
        assert_eq!(run(0, code::HOOKSHOT, 10.0), 10.0);
        assert_eq!(run(LINK, 0, 10.0), 10.0);
        assert!(run(LINK, code::HOOKSHOT, f32::NAN).is_nan());
        assert_eq!(run(LINK, code::LONGSHOT, -1.0), -1.0);
        reach::publish(&main, reach::Reach::extreme(true, true).unwrap());
        assert_eq!(run(LINK, code::HOOKSHOT, 180.0), 180.0);
        assert_eq!(run(TIP, code::LONGSHOT, 20.0), 20.0);
        assert_eq!(run(LINK, 0, 20.0), 20.0);
        assert_eq!(run(LINK, code::HOOKSHOT, 10.0), 200.0);
        assert_eq!(run(LINK, code::LONGSHOT, 20.0), 200.0);
        assert_eq!(run(LINK, code::LONGSHOT, 200.0), 200.0);
        assert_eq!(run(TIP, code::HOOKSHOT, 10.0), 10.0);
        reach::publish(&main, both);

        reach::retain(&main, reach::Reach::selected(Some(125), None).unwrap());
        assert_eq!(run(LINK, code::HOOKSHOT, 10.0), 12.5);
        assert_eq!(run(LINK, code::LONGSHOT, 20.0), 20.0);
        fake::write_u64(HANDLE + actor::HANDLE_ACTOR.offset(), TIP);
        assert_eq!(run(LINK, code::HOOKSHOT, 10.0), 10.0);
        fake::write_u64(HANDLE + actor::HANDLE_ACTOR.offset(), LINK);
        reach::publish(&main, reach::Reach::default());
        assert_eq!(run(LINK, code::HOOKSHOT, 10.0), 10.0);
    }

    #[test]
    fn grapple_longer_flight_uses_the_selected_budget_once_and_only_for_its_own_shot() {
        use crate::actors::testing::put_pos;

        let mut raw = shot();
        see_player();
        let main = MainThread::for_tests();
        let baseline = reach::Reach::selected(Some(300), Some(300)).unwrap();
        let trial = reach::Reach::extreme(false, true).unwrap();
        let bits = |n: f32| u64::from(n.to_bits());
        let launch = |raw: &mut guest::Ctx, rule, item, budget| {
            reach::publish(&main, rule);
            fake::write_u32(DATA + player::ZR_ITEM.offset(), item);
            put_pos(1, [0.0; 3]);
            put_pos(2, [0.0; 3]);
            let mut g = GuestCtx::new(raw);
            g.set_x(hit::LAUNCH_SOURCE, TIP);
            g.set_x(hit::FLIGHT_TIMER, budget);
            assert_eq!(crate::engine::run_site(reach::LAUNCH, raw), 0);
            GuestCtx::new(raw).x(hit::FLIGHT_TIMER)
        };
        let attach = |raw: &mut guest::Ctx, distance| {
            put_pos(2, [distance, 0.0, 0.0]);
            fake::write_u64(components(4) + hit::HOLD_HEAD.offset(), TIP);
            let mut g = GuestCtx::new(raw);
            g.set_x(hit::HOLD_STATE, components(4));
            g.set_x(hit::HOLD_TIMER, bits(180.0));
            assert_eq!(crate::engine::run_site(reach::HOLD, raw), 0);
            GuestCtx::new(raw).x(hit::HOLD_TIMER)
        };
        let native = bits(90.0);
        // The Hookshot advances 0.25 m per update. A 500-update launch stopped
        // short of the 200 m target even in open air. Exercise the registered handler.
        let short = reach::Reach::extreme(true, false).unwrap();
        let short_ticks = launch(&mut raw, short, code::HOOKSHOT, native);
        let duration = f32::from_bits(u32::try_from(short_ticks).unwrap());
        assert!(duration * 0.25 >= 200.0, "extreme Hookshot turned short");
        assert_eq!(short_ticks, bits(1000.0));
        assert_eq!(launch(&mut raw, short, code::HOOKSHOT, short_ticks), short_ticks);
        assert_eq!(launch(&mut raw, short, code::LONGSHOT, native), native);
        assert_eq!(launch(&mut raw, trial, code::HOOKSHOT, native), native);
        assert_eq!(launch(&mut raw, trial, code::LONGSHOT, bits(270.0)), bits(270.0));
        assert_eq!(launch(&mut raw, baseline, code::LONGSHOT, native), bits(270.0));
        // Turning the new mode on in flight cannot upgrade the earlier launch.
        reach::publish(&main, trial);
        assert_eq!(attach(&mut raw, 175.0), bits(180.0));
        assert_eq!(launch(&mut raw, baseline, code::LONGSHOT, native), bits(270.0));
        reach::publish(&main, trial);
        assert_eq!(attach(&mut raw, 181.0), bits(180.0));
        for (metres, held) in [
            (60.0, 180.0),
            (107.0, 321.0),
            (141.0, 423.0),
            (180.0, 540.0),
            (180.0_f32.next_up(), 543.0),
            (180.92, 543.0),
            (181.0, 543.0),
            (199.0, 597.0),
            (200.0, 600.0),
            (200.0_f32.next_up(), 600.0),
            (201.0, 600.0),
            (f32::NAN, 180.0),
            (f32::INFINITY, 180.0),
        ] {
            assert_eq!(launch(&mut raw, trial, code::LONGSHOT, native), bits(500.0));
            assert_eq!(attach(&mut raw, metres), bits(held), "hold at {metres} m");
            assert_eq!(attach(&mut raw, metres), bits(180.0));
        }
        let both = reach::Reach::extreme(true, true).unwrap();
        assert_eq!(launch(&mut raw, both, code::HOOKSHOT, native), bits(1000.0));
        assert_eq!(attach(&mut raw, 180.0), bits(540.0));
        assert_eq!(launch(&mut raw, both, code::HOOKSHOT, native), bits(1000.0));
        assert_eq!(attach(&mut raw, 181.0), bits(543.0));
        assert_eq!(launch(&mut raw, both, code::HOOKSHOT, native), bits(1000.0));
        assert_eq!(attach(&mut raw, 201.0), bits(600.0));
        assert_eq!(launch(&mut raw, trial, code::LONGSHOT, native), bits(500.0));
        reach::retain(&main, baseline);
        assert_eq!(attach(&mut raw, 180.0), bits(180.0));
        assert_eq!(launch(&mut raw, trial, code::LONGSHOT, native), bits(500.0));
        reach::retain(&main, baseline);
        assert_eq!(attach(&mut raw, 181.0), bits(180.0));
        assert_eq!(launch(&mut raw, trial, code::LONGSHOT, native), bits(500.0));
        reach::retain(&main, reach::Reach::default());
        assert_eq!(attach(&mut raw, 180.0), bits(180.0));
        assert_eq!(launch(&mut raw, trial, code::LONGSHOT, native), bits(500.0));
        reach::retain(&main, reach::Reach::default());
        assert_eq!(attach(&mut raw, 181.0), bits(180.0));
        reach::publish(&main, reach::Reach::default());
    }

    #[test]
    fn grapple_extended_pull_does_not_expire_before_reaching_a_distant_anchor() {
        use crate::actors::testing::put_pos;

        let mut raw = shot();
        see_player();
        let main = MainThread::for_tests();
        let extended = reach::Reach::extreme(false, true).unwrap();
        let regular = reach::Reach::selected(Some(300), Some(300)).unwrap();
        let state = components(4);
        let stock = u64::from(180.0_f32.to_bits());
        let launch = |raw: &mut guest::Ctx, rule: reach::Reach, tool| {
            reach::publish(&main, rule);
            fake::write_u32(DATA + player::ZR_ITEM.offset(), tool);
            put_pos(1, [0.0; 3]);
            put_pos(2, [0.0; 3]);
            let mut g = GuestCtx::new(raw);
            g.set_x(hit::LAUNCH_SOURCE, TIP);
            g.set_w(hit::FLIGHT_TIMER, 90.0_f32.to_bits());
            assert_eq!(crate::engine::run_site(reach::LAUNCH, raw), 0);
            let budget = GuestCtx::new(raw).x(hit::FLIGHT_TIMER);
            let expected = if rule == extended { 500.0_f32 } else { 270.0_f32 };
            assert_eq!(budget, u64::from(expected.to_bits()));
        };
        let attach = |raw: &mut guest::Ctx, who, distance, ticks| {
            put_pos(2, [distance, 0.0, 0.0]);
            fake::write_u64(state + hit::HOLD_HEAD.offset(), who);
            let mut g = GuestCtx::new(raw);
            g.set_x(hit::HOLD_STATE, state);
            g.set_x(hit::HOLD_TIMER, ticks);
            assert_eq!(crate::engine::run_site("rules.grappleHold", raw), 0);
            let g = GuestCtx::new(raw);
            assert_eq!(g.x(hit::HOLD_STATE), state);
            g.x(hit::HOLD_TIMER)
        };
        launch(&mut raw, regular, code::LONGSHOT);
        reach::publish(&main, extended);
        assert_eq!(attach(&mut raw, TIP, 107.0, stock), stock);
        for distance in [0.0, 7.5, 60.0, f32::NAN] {
            launch(&mut raw, extended, code::LONGSHOT);
            assert_eq!(attach(&mut raw, TIP, distance, stock), stock);
        }
        launch(&mut raw, extended, code::LONGSHOT);
        assert_eq!(attach(&mut raw, LINK, 107.0, stock), stock);
        assert_eq!(attach(&mut raw, TIP, 107.0, 0), 0);
        fake::write_u32(TIP + hit::OWNER + actor::LINK_ID.offset(), 19);
        assert_eq!(attach(&mut raw, TIP, 107.0, stock), stock);
        fake::write_u32(TIP + hit::OWNER + actor::LINK_ID.offset(), 17);
        launch(&mut raw, extended, code::LONGSHOT);
        let long = attach(&mut raw, TIP, 107.0, stock);
        // The observed pull advanced about 69 m in the original window.
        // Leave enough time for a complete traversal, but never an endless attachment.
        let budget = f32::from_bits(u32::try_from(long).unwrap());
        assert!((280.0..=360.0).contains(&budget), "distant hold still expires early: {budget}");
        assert_eq!(attach(&mut raw, TIP, 107.0, long), long);
        assert_eq!(attach(&mut raw, TIP, 107.0, stock), stock);
        reach::publish(&main, reach::Reach::default());
    }

    // An artificial straight chain: each joint continues the previous one along x.
    // The branch at each joint represents the animated skin. Only the chain may grow.
    #[test]
    fn grapple_chain_reaches_the_extended_head_and_retracts() {
        use crate::actors::testing::put_pos;
        use crate::layout::pose as rig;
        use crate::pose::{self, Local, Poser};

        const PART: u64 = MISC + 0x4_0000;
        const MODEL: u64 = PART + 0x100;
        const SKELETON: u64 = PART + 0x200;
        const RESOURCE: u64 = PART + 0x400;
        const MATRICES: u64 = PART + 0x1000;
        const RECORDS: u64 = PART + 0x4000;
        const LOCALS: u64 = PART + 0x8000;
        const FIRST: u16 = 8;
        const LINKS: u16 = 60;
        const COUNT: u16 = FIRST + LINKS * 2;
        const STEP: f32 = 0.4;
        let mut raw = shot();
        see_player();
        let main = MainThread::for_tests();
        fake::set_build("test", rig::BUILD);
        fake::write_u64(components(2) + rig::COMPONENTS_MODEL.offset(), PART);
        fake::write_u64(PART + rig::MODEL_OBJECT.offset(), MODEL);
        fake::write_u64(MODEL + rig::MODEL_WORLD.offset(), MATRICES);
        fake::write_u64(SKELETON + rig::SKELETON_RESOURCE.offset(), RESOURCE);
        fake::write_u64(SKELETON + rig::SKELETON_LOCAL.offset(), LOCALS);
        fake::write_u64(SKELETON + rig::SKELETON_WORLD.offset(), MATRICES);
        fake::write_u64(RESOURCE + rig::RESOURCE_BONES.offset(), RECORDS);
        fake::write(RESOURCE + rig::RESOURCE_COUNT.offset(), &COUNT.to_le_bytes());
        let local = |i: u16| LOCALS + u64::from(i) * rig::LOCAL_SIZE as u64;
        for i in 0..COUNT {
            let parent = match i {
                0 => rig::NO_PARENT,
                n if n <= FIRST => 0,
                n if n < FIRST + LINKS => n - 1,
                n => n - LINKS,
            };
            let record = RECORDS + u64::from(i) * rig::BONE_SIZE;
            fake::write(record + rig::BONE_PARENT.offset(), &parent.to_le_bytes());
            let mut b = [0; rig::LOCAL_SIZE];
            b[..4].copy_from_slice(&(rig::FLAGS_IDENTITY | rig::FLAGS_SCALE_ONE).to_le_bytes());
            if (FIRST..FIRST + LINKS).contains(&i) {
                let mut l = Local::read(&b);
                l.translation[0] = STEP;
                l.write(&mut b, true, false);
            }
            fake::write(local(i), &b);
        }
        let bone = |i| {
            let mut b = [0; rig::LOCAL_SIZE];
            assert!(crate::mem::read_bytes(local(i), 0, &mut b));
            Local::read(&b)
        };
        let mut poser = Poser::new();
        let mut table = None;
        let after_publication = std::cell::Cell::new(None);
        let mut draw = |distance| {
            put_pos(2, [distance, 0.0, 0.0]);
            poser.frame(
                &mut |t| {
                    table = t;
                    true
                },
                &mut |_| true,
            );
            if let Some(tip) = after_publication.take() {
                put_pos(2, [tip, 0.0, 0.0]);
            }
            if let Some(t) = &table {
                pose::site_pose(t, SKELETON);
            }
            // Reconstruct the end of the chain as the parent transforms place it.
            let mut length = 0.0;
            for i in FIRST..FIRST + LINKS {
                let b = bone(i);
                assert_eq!(b.scale, [1.0; 3], "joint resized");
                length += b.translation[0].abs();
                let skin = bone(i + LINKS);
                assert_eq!(skin.scale, [1.0; 3], "link resized");
                if i != FIRST + LINKS / 2 {
                    assert_eq!(b.translation, [STEP, 0.0, 0.0], "pitch changed away from the join");
                }
            }
            assert_eq!(bone(0).scale, [1.0; 3], "changed the head");
            length
        };
        put_pos(1, [0.0; 3]);
        let mut launch = |percent, item| {
            let rule = reach::Reach::selected(
                (item == code::HOOKSHOT).then_some(percent),
                (item == code::LONGSHOT).then_some(percent),
            );
            reach::publish(&main, rule.unwrap());
            fake::write_u32(DATA + player::ZR_ITEM.offset(), item);
            let mut g = guest::GuestCtx::new(&mut raw);
            g.set_x(hit::LAUNCH_SOURCE, TIP);
            g.set_w(hit::FLIGHT_TIMER, f32::from(hit::OUTBOUND_TICKS).to_bits());
            assert_eq!(crate::engine::run_site(reach::LAUNCH, &mut raw), 0);
        };
        let stock = STEP * f32::from(LINKS);
        launch(100, code::LONGSHOT);
        assert!((draw(60.0) - stock).abs() < 0.001);
        launch(300, code::LONGSHOT);
        assert!((draw(10.0) - stock).abs() < 0.001);
        reach::publish(&main, reach::Reach::default());
        for distance in [30.0, 60.0, 60.0, 30.0] {
            let span = draw(distance);
            assert!(span >= distance - 0.001, "chain stops at {span} before the head at {distance}");
            assert!(span <= distance + 2.0, "chain kept growing after reaching the head");
        }
        assert!((draw(12.0) - stock).abs() < 0.001);
        assert!(draw(50.0) > stock);
        assert!((draw(12.0) - stock).abs() < 0.001);

        // A new launch is in front of and above its owner. Use the real
        // launch callback and the sum of all the resulting joint lengths.
        let facing = |m: [f32; 9]| {
            let mut bytes = [0; 36];
            crate::actors::put_floats(&mut bytes, &m);
            fake::write(LINK + actor::ROT.offset(), &bytes);
        };
        let forward = [1., 0., 0., 0., 1., 0., 0., 0., 1.];
        let right = [0., 0., 1., 0., 1., 0., -1., 0., 0.];
        facing(forward);
        put_pos(1, [0., -1., 0.]);
        put_pos(2, [0., 0., 0.75]);
        launch(300, code::LONGSHOT);
        facing(right);
        // The worker can see a tip that has already crossed the native span.
        // Keep the tool identity of this shot even if the slot has changed.
        fake::write_u32(DATA + player::ZR_ITEM.offset(), code::HOOKSHOT);
        for (published, tip) in [
            (stock - 0.2, stock + 1.5),
            (stock + 1.5, stock + 3.0),
            (42., 43.25),
            (59., 60.),
            (59.75, 60.),
            (60., 60.),
            (60., 58.5),
        ] {
            after_publication.set(Some(tip));
            let grip = tip - draw(published);
            assert!((grip - 0.75).abs() < 0.001, "grip drifted at {published} -> {tip}");
        }
        after_publication.set(Some(stock - 0.5));
        assert!((draw(stock + 2.) - stock).abs() < 0.001, "failed to fold on return");
        for peak in [30.0_f32, 60.0] {
            for tip in [peak - 0.5, peak, peak, peak - 0.5] {
                let end = tip - draw(tip);
                assert!((end - 0.75).abs() < 0.001, "grip passed the launcher at {tip}");
            }
        }
        put_pos(1, [2., -1., 0.]);
        assert!((draw(45.) - (45. - 2.75)).abs() < 0.001, "the owner moved");
        assert!((draw(stock + 2.5) - stock).abs() < 0.001, "already inside native span");
        // The shorter tool keeps its existing bounds on a separate launch.
        put_pos(1, [0., -1., 0.]);
        put_pos(2, [0.75, 0., 0.]);
        launch(300, code::HOOKSHOT);
        after_publication.set(Some(28.5));
        assert!((draw(28.) - 27.75).abs() < 0.001);
        after_publication.set(Some(27.));
        assert!((draw(28.) - 26.25).abs() < 0.001);
        assert!((draw(12.) - stock).abs() < 0.001);
        // A bad new sample must never reuse the previous shot's offset.
        put_pos(1, [0.; 3]);
        put_pos(2, [60., 0., 0.]);
        launch(300, code::LONGSHOT);
        after_publication.set(Some(51.5));
        assert!((draw(50.) - 50.).abs() < 0.001);
        reach::publish(&main, reach::Reach::default());
        fake::write_u32(TIP + actor::SERIAL.offset(), 101);
        assert!((draw(50.0) - stock).abs() < 0.001, "a reused address kept the shot");
    }

    #[test]
    fn grapple_launch_extends_only_a_verified_new_shot() {
        let mut raw = shot();
        see_player();
        let main = MainThread::for_tests();
        let ticks = hit::OUTBOUND_TICKS;
        let mut run = |who, item, budget: u64| {
            fake::write_u32(DATA + player::ZR_ITEM.offset(), item);
            let mut g = GuestCtx::new(&mut raw);
            g.set_x(hit::LAUNCH_SOURCE, who);
            g.set_x(hit::FLIGHT_TIMER, budget);
            assert_eq!(crate::engine::run_site(reach::LAUNCH, &mut raw), 0);
            let g = GuestCtx::new(&mut raw);
            assert_eq!(g.x(hit::LAUNCH_SOURCE), who);
            g.x(hit::FLIGHT_TIMER)
        };
        let source = TIP;
        let bits = |n: u16| u64::from(f32::from(n).to_bits());
        let stock = bits(ticks);
        assert_eq!(run(source, code::HOOKSHOT, stock), stock);
        reach::publish(&main, reach::Reach::selected(Some(300), Some(137)).unwrap());
        assert_eq!(run(source, code::HOOKSHOT, stock), bits(ticks * 3));
        assert_eq!(run(source, code::LONGSHOT, stock), bits((ticks * 137).div_ceil(100)));
        assert_eq!(run(source, 0, stock), stock);
        assert_eq!(run(0, code::HOOKSHOT, stock), stock);
        assert_eq!(run(source + 1, code::HOOKSHOT, stock), stock);
        for unknown in [0, u64::from(ticks), bits(ticks + 1), stock - 1, stock + 1, (1 << 32) + stock, u64::MAX] {
            assert_eq!(run(source, code::HOOKSHOT, unknown), unknown);
        }
        reach::publish(&main, reach::Reach::extreme(false, true).unwrap());
        assert_eq!(run(source, code::HOOKSHOT, stock), stock);
        assert_eq!(run(source, code::LONGSHOT, stock), bits(500));
        assert_eq!(run(source, code::LONGSHOT, bits(ticks * 3)), bits(ticks * 3));
        assert_eq!(run(source + 1, code::LONGSHOT, stock), stock);
        reach::publish(&main, reach::Reach::selected(Some(300), Some(137)).unwrap());
        fake::write_u32(TIP + hit::OWNER + actor::LINK_ID.offset(), 1);
        assert_eq!(run(source, code::HOOKSHOT, stock), stock);
        reach::publish(&main, reach::Reach::default());
    }

    #[test]
    fn grapple_dispatch_changes_only_the_selected_bounce_without_tracing() {
        let mut raw = shot();
        assert!(!crate::menus::trace());
        see_player();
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
