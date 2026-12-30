//! Link's grapple range rules. Each tool's extra percentage fits in a byte.
//! Keep the native cap when no active rule extends it or a distance cannot be verified.

use core::sync::atomic::{AtomicU16, Ordering};
use std::sync::Mutex;

use crate::actors::{self, ActorRef};

use game_sites::{MainThread, SiteCx, SiteId, chain};

use super::Tool;

// 0..=200 encodes the extra percentage. Only the dedicated API can select Extreme.
const EXTREME: u8 = u8::MAX;
const EXTREME_METRES: u16 = 200;

fn stock_metres(tool: Tool) -> u16 {
    match tool {
        Tool::Hookshot => 10,
        Tool::Longshot => 20,
    }
}

/// The greatest requested increase for each tool, relative to that tool's stock distance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    hookshot: u8,
    longshot: u8,
}

impl Reach {
    /// Validate the script's whole percentages. Neither tool inherits the other's value.
    #[must_use]
    pub fn selected(hookshot: Option<i64>, longshot: Option<i64>) -> Option<Self> {
        fn extra(percent: Option<i64>) -> Option<u8> {
            match percent.unwrap_or(100) {
                n @ 100..=300 => u8::try_from(n - 100).ok(),
                _ => None,
            }
        }
        if hookshot.is_none() && longshot.is_none() {
            return None;
        }
        Some(Self { hookshot: extra(hookshot)?, longshot: extra(longshot)? })
    }

    /// Raise the selected tools to 200 m with matching flight and pull time.
    #[must_use]
    pub fn extreme(hookshot: bool, longshot: bool) -> Option<Self> {
        (hookshot || longshot).then_some(Self {
            hookshot: if hookshot { EXTREME } else { 0 },
            longshot: if longshot { EXTREME } else { 0 },
        })
    }

    /// Combine owner requests without multiplying one mod's increase by another.
    pub fn include(&mut self, other: Self) {
        self.hookshot = self.hookshot.max(other.hookshot);
        self.longshot = self.longshot.max(other.longshot);
    }

    /// At a permission withdrawal, lower the published limits before callbacks.
    /// A higher pending value must wait for the next rules step.
    #[must_use]
    fn retain(self, remaining: Self) -> Self {
        Self { hookshot: self.hookshot.min(remaining.hookshot), longshot: self.longshot.min(remaining.longshot) }
    }

    fn amount(self, tool: Tool) -> u8 {
        match tool {
            Tool::Hookshot => self.hookshot,
            Tool::Longshot => self.longshot,
        }
    }

    fn percent(self, tool: Tool) -> u16 {
        match self.amount(tool) {
            EXTREME => EXTREME_METRES * 100 / stock_metres(tool),
            extra => 100 + u16::from(extra),
        }
    }

    /// The native timer counts down independently of distance. Never
    /// multiply the timer by the experimental distance ratio.
    fn outbound_ticks(self, tool: Tool, ticks: u16) -> Option<u16> {
        if ticks != crate::layout::grapple::OUTBOUND_TICKS {
            return None;
        }
        // The Hookshot travels about 0.25 m per update. The Longshot needs
        // fewer updates for the same distance. Keep a finite margin for each.
        if self.amount(tool) == EXTREME {
            return Some(match tool {
                Tool::Hookshot => EXTREME_METRES * 5,
                Tool::Longshot => (EXTREME_METRES * 5).div_ceil(2),
            });
        }
        let percent = self.percent(tool).min(300);
        if percent == 100 {
            return None;
        }
        Some(ticks.checked_mul(percent)?.div_ceil(100))
    }

    /// Input must be the unscaled native distance for the selected tool, before any squaring.
    /// None means leave the native value untouched.
    #[must_use]
    fn extended(self, tool: Tool, native: f32) -> Option<f32> {
        let percent = self.percent(tool);
        if percent == 100 || !native.is_finite() || native <= 0.0 {
            return None;
        }
        if self.amount(tool) == EXTREME {
            // Like the launch timer, accept only the native input for this tool.
            // An already scaled value must never be rescaled.
            let expected = f32::from(stock_metres(tool));
            return (native.to_bits() == expected.to_bits()).then_some(f32::from(EXTREME_METRES));
        }
        let scaled = native * (f32::from(percent) / 100.0);
        (scaled.is_finite() && scaled > native).then_some(scaled)
    }
}

fn with_range<R>(f: impl FnOnce(&AtomicU16) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        static ACTIVE: AtomicU16 = AtomicU16::new(0);
        f(&ACTIVE)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        std::thread_local! {
            static ACTIVE: AtomicU16 = const { AtomicU16::new(0) };
        }
        ACTIVE.with(f)
    }
}

fn current() -> Reach {
    let [hookshot, longshot] = with_range(|active| active.load(Ordering::Acquire)).to_le_bytes();
    Reach { hookshot, longshot }
}

// A zero count terminates this flat table of up to 64 rows. Immutable
// for the process so a renderer can finish reading across a rule change.
static PARTS: std::sync::OnceLock<Box<[u64]>> = std::sync::OnceLock::new();

/// Resolve draw identities once on the main thread, never in the render pass.
/// Missing or unsupported geometry leaves the ordinary chain placement alone.
pub fn prepare_launcher(_main: &MainThread, reach: Reach, build: impl FnOnce() -> Option<Vec<[u64; 12]>>) {
    if reach.longshot == 0 {
        return;
    }
    PARTS.get_or_init(|| {
        let mut rows = build().filter(|v| v.len() <= 64).unwrap_or_default();
        rows.push([0; 12]);
        rows.into_flattened().into_boxed_slice()
    });
}

/// Process-lifetime indexed draw identities, if the model has been resolved.
#[must_use]
pub fn launcher_parts() -> Option<&'static [u64]> {
    PARTS.get().filter(|rows| rows[0] != 0).map(AsRef::as_ref)
}

/// Only the rules step writes the two tools' ranges. A reader sees one complete selection.
pub fn publish(_main: &MainThread, reach: Reach) {
    let pair = u16::from_le_bytes([reach.hookshot, reach.longshot]);
    with_range(|active| active.store(pair, Ordering::Release));
}

/// Drop withdrawn contributions before notifications without granting pending increases.
pub fn retain(main: &MainThread, reach: Reach) {
    publish(main, current().retain(reach));
}

#[cfg(feature = "fake")]
pub(super) fn reset() {
    with_range(|active| active.store(0, Ordering::Release));
    with_flight(|shot| *shot = None);
}

/// The effective percentage at the last publication in this simulated world.
#[cfg(feature = "fake")]
#[must_use]
pub fn test_percent(tool: Tool) -> u16 {
    current().percent(tool)
}

/// Range selection takes place before the native aim query.
pub const SITE: &str = "rules.grappleReach";

/// Time allowed to reach the chosen destination, captured at launch.
pub const LAUNCH: &str = "rules.grappleLaunch";

/// One-time budget for the period after the projectile has attached.
pub const HOLD: &str = "rules.grappleHold";

/// Only advertise live ranges when the callbacks and live owner check are available.
#[must_use]
pub fn placed() -> bool {
    game_sites::placed("player.update")
        && crate::locations::Location::actors_vtable.addr() != 0
        && [SITE, LAUNCH, HOLD].into_iter().all(|site| {
            game_sites::placed(site)
                && (cfg!(feature = "fake") || SiteId::by_name(site).is_some_and(chain::owner_is_engine))
        })
}

/// The engine supplies the player and the freshly read linear distance. The next
/// instructions use it both to form the aim vector and to choose the shot's destination.
/// Never edit the tool's data or revisit a projectile already in flight.
pub(crate) fn on_reach(cx: &mut SiteCx<'_, '_>) -> i32 {
    use crate::layout::grapple as aim;

    let reach = current();
    let trace = crate::menus::trace();
    if (reach == Reach::default() && !trace) || !cx.answers() {
        return 0;
    }
    let g = cx.guest();
    let link = g.x(aim::AIM_PLAYER);
    if link == 0 || crate::player::now_actor_copied() != Some(link) {
        return 0;
    }
    let Some(owner) = super::live(link) else { return 0 };
    let Some(tool) = super::equipped(link) else { return 0 };
    if super::live(link) != Some(owner) {
        return 0;
    }
    let native = g.vreg_f32(aim::REACH);
    let scaled = reach.extended(tool, native);
    if let Some(distance) = scaled {
        g.set_vreg_f32(aim::REACH, distance);
    }
    if trace {
        let changed = scaled.is_some();
        let percent = if changed { reach.percent(tool) } else { 100 };
        let limit = scaled.unwrap_or(native);
        host_sys::log::info(&format!(
            "grapple reach: {tool:?} changed={changed} {percent}% native={native} limit={limit}"
        ));
    }
    0
}

/// Give a newly launched head enough time to reach the point the player aimed at.
/// This limit is captured once. The normal hit, miss and return paths still run.
pub(crate) fn on_launch(cx: &mut SiteCx<'_, '_>) -> i32 {
    use crate::layout::grapple as shot;

    let reach = current();
    let trace = crate::menus::trace();
    if (reach == Reach::default() && !trace) || !cx.answers() {
        return 0;
    }
    let g = cx.guest();
    // The game stores a float through a word register. Accept just the original
    // encoding, so an unfamiliar value or an already extended limit is untouched.
    let raw = g.x(shot::FLIGHT_TIMER);
    if raw != u64::from(f32::from(shot::OUTBOUND_TICKS).to_bits()) {
        return 0;
    }
    let Some(link) = crate::player::now_actor_copied() else { return 0 };
    let Some((tool, head, player)) = super::projectile_tool(g.x(shot::LAUNCH_SOURCE), link) else { return 0 };
    let scaled = reach.outbound_ticks(tool, shot::OUTBOUND_TICKS);
    with_flight(|slot| {
        let mode = reach.amount(tool);
        *slot = (mode == EXTREME).then_some(Flight { head, player, tool });
    });
    if let Some(ticks) = scaled {
        g.set_w(shot::FLIGHT_TIMER, f32::from(ticks).to_bits());
        crate::pose::chain::start(head, player, tool);
    }
    if trace {
        let changed = scaled.is_some();
        let ticks = scaled.unwrap_or(shot::OUTBOUND_TICKS);
        host_sys::log::info(&format!("grapple launch: {tool:?} changed={changed} ticks={ticks}"));
    }
    0
}

// A slot holds only the identity of Link's last experimental launch. An
// attachment can consume that launch once. Never refresh a running timer.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Flight {
    head: ActorRef,
    player: ActorRef,
    tool: Tool,
}

fn with_flight<R>(f: impl FnOnce(&mut Option<Flight>) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        static FLIGHT: Mutex<Option<Flight>> = Mutex::new(None);
        f(&mut crate::lock(&FLIGHT))
    }
    #[cfg(any(test, feature = "fake"))]
    {
        std::thread_local! {
            static FLIGHT: Mutex<Option<Flight>> = const { Mutex::new(None) };
        }
        FLIGHT.with(|flight| f(&mut crate::lock(flight)))
    }
}

impl Flight {
    fn same_owner(self) -> bool {
        crate::player::now_actor_copied() == Some(self.player.address)
            && super::projectile_tool(self.head.address, self.player.address)
                == Some((self.tool, self.head, self.player))
    }

    fn duration(self) -> Option<f32> {
        use crate::layout::actors::POS;

        let pos = |a: ActorRef| actors::floats(a.address, POS).filter(|p| actors::finite_within(p, 1e6));
        let a = pos(self.head)?;
        let b = pos(self.player)?;
        let distance = (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2]);
        // The observed pull advanced about 69 m in the normal 180 updates.
        // Leave the entire ordinary Longshot envelope alone. Allow three
        // updates per additional metre, with a ceiling fixed at attachment.
        let normal = f32::from(stock_metres(Tool::Longshot)) * 3.0;
        // The preview measures from the launcher. Link can be further away
        // than the aim limit at impact. Cap time instead of rejecting that hit.
        if distance <= normal {
            return None;
        }
        let cap = f32::from(EXTREME_METRES) * 3.0;
        Some((180.0 + 3.0 * (distance - normal).ceil()).min(cap))
    }
}

pub(crate) fn on_hold(cx: &mut SiteCx<'_, '_>) -> i32 {
    use crate::layout::grapple as shot;

    let reach = current();
    if (reach.hookshot != EXTREME && reach.longshot != EXTREME) || !cx.answers() {
        return 0;
    }
    let g = cx.guest();
    if g.x(shot::HOLD_TIMER) != u64::from(180.0_f32.to_bits()) {
        return 0;
    }
    let Some(flight) = with_flight(|slot| *slot) else { return 0 };
    let state = g.x(shot::HOLD_STATE);
    let current_mode = reach.amount(flight.tool);
    if state == 0 || !state.is_multiple_of(8) || current_mode != EXTREME {
        return 0;
    }
    let actor = shot::HOLD_HEAD.copy(state);
    let matches = actor == Some(flight.head.address);
    let valid = matches && flight.same_owner();
    let mut changed = false;
    if valid {
        let ticks = flight.duration();
        if flight.same_owner() && shot::HOLD_HEAD.copy(state) == actor {
            let first = with_flight(|slot| {
                if *slot != Some(flight) {
                    return false;
                }
                *slot = None;
                true
            });
            if first && let Some(n) = ticks {
                g.set_w(shot::HOLD_TIMER, n.to_bits());
                changed = true;
            }
        }
    }
    if crate::menus::trace() {
        host_sys::log::info(&format!("grapple hold: matched={matches} owner={valid} changed={changed}"));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::{Reach, Tool};
    use Tool::{Hookshot, Longshot};

    #[test]
    fn grapple_extreme_is_bounded_and_restores_the_sliders() {
        let ticks = crate::layout::grapple::OUTBOUND_TICKS;
        assert!(Reach::extreme(false, false).is_none());
        let both = Reach::extreme(true, true).unwrap();
        for (tool, native) in [(Hookshot, 10.0), (Longshot, 20.0)] {
            assert_eq!(both.extended(tool, native), Some(200.0));
            assert_eq!(both.percent(tool), if tool == Hookshot { 2000 } else { 1000 });
            assert_eq!(both.outbound_ticks(tool, ticks), Some(if tool == Hookshot { 1000 } else { 500 }));
            for invalid in [0, ticks - 1, ticks + 1, 270, 450, 500, 1000, u16::MAX] {
                assert_eq!(both.outbound_ticks(tool, invalid), None);
            }
            for bad in [0.0, -1.0, 7.5, 180.0, 200.0, f32::INFINITY, f32::NAN] {
                assert_eq!(both.extended(tool, bad), None);
            }
        }
        for value in [301, 355, 900, 1000, 1800, 2000] {
            assert!(Reach::selected(Some(value), None).is_none());
        }
        let sliders = Reach::selected(Some(300), Some(155)).unwrap();
        let mut combined = sliders;
        combined.include(Reach::extreme(false, true).unwrap());
        combined.include(sliders);
        assert_eq!(combined.outbound_ticks(Hookshot, ticks), Some(270));
        assert_eq!(combined.outbound_ticks(Longshot, ticks), Some(500));
        assert_eq!(combined.extended(Hookshot, 10.0), Some(30.0));
        assert_eq!(combined.extended(Longshot, 20.0), Some(200.0));
        assert_eq!(combined.retain(sliders), sliders);
    }

    #[test]
    fn grapple_extended_owner_withdrawal_restores_the_surviving_slider() {
        let sliders = Reach::selected(Some(255), Some(173)).unwrap();
        let mut combined = Reach::extreme(false, true).unwrap();
        assert_eq!(combined.extended(Hookshot, 10.0), None);
        combined.include(sliders);
        assert_eq!(combined.percent(Hookshot), 255);
        assert_eq!(combined.percent(Longshot), 1000);
        assert_eq!(combined.retain(sliders), sliders);
        assert_eq!(sliders.retain(combined), sliders);
        let short = Reach::extreme(true, false).unwrap();
        assert_eq!(short.percent(Longshot), 100);
        combined.include(short);
        assert_eq!(combined, Reach::extreme(true, true).unwrap());
        assert_eq!(combined.retain(Reach::default()), Reach::default());
    }

    #[test]
    fn grapple_reach_rejects_bad_requests_as_a_whole() {
        assert!(Reach::selected(None, None).is_none());
        for invalid in [i64::MIN, 0, 99, 301, i64::MAX] {
            assert!(Reach::selected(Some(invalid), Some(200)).is_none());
            assert!(Reach::selected(Some(200), Some(invalid)).is_none());
        }
    }

    #[test]
    fn grapple_reach_keeps_defaults_and_unknown_distances_untouched() {
        let stock = Reach::selected(Some(100), Some(100)).unwrap();
        assert_eq!(stock, Reach::default());
        assert_eq!(stock.extended(Hookshot, 10.0), None);
        assert_eq!(stock.extended(Longshot, 20.0), None);
        let only_short = Reach::selected(Some(300), None).unwrap();
        assert_eq!(only_short.extended(Longshot, 20.0), None);
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, f32::MAX] {
            assert_eq!(only_short.extended(Hookshot, invalid), None);
        }
    }

    #[test]
    fn grapple_reach_uses_whole_outbound_ticks_and_leaves_unknown_timers_alone() {
        let ticks = crate::layout::grapple::OUTBOUND_TICKS;
        assert_eq!(Reach::default().outbound_ticks(Hookshot, ticks), None);
        for percent in 101_u16..=300 {
            let rule = Reach::selected(None, Some(i64::from(percent))).unwrap();
            assert_eq!(rule.outbound_ticks(Hookshot, ticks), None);
            let budget = rule.outbound_ticks(Longshot, ticks).unwrap();
            assert!((ticks..=ticks * 3).contains(&budget));
            // No loss to integer rounding, and less than one excess update.
            assert!(budget * 100 >= ticks * percent && (budget - 1) * 100 < ticks * percent);
            for atypical in [0, ticks - 1, ticks + 1, u16::MAX] {
                assert_eq!(rule.outbound_ticks(Longshot, atypical), None);
            }
        }
    }

    #[test]
    fn grapple_reach_uses_the_tools_own_limit_and_is_monotone() {
        for (tool, native) in [(Hookshot, 10.0), (Longshot, 20.0), (Hookshot, 7.5)] {
            let mut last = native;
            for percent in 101..=300 {
                let rule = Reach::selected(Some(percent), Some(percent)).unwrap();
                let extended = rule.extended(tool, native).unwrap();
                assert!(extended > last && extended <= native * 3.0);
                if percent == 200 {
                    assert_eq!(extended, native * 2.0);
                }
                last = extended;
            }
            assert_eq!(last, native * 3.0);
        }
    }

    #[test]
    fn grapple_reach_keeps_another_owners_smaller_limit_without_publishing_a_new_increase() {
        let a = Reach::selected(Some(300), Some(125)).unwrap();
        let b = Reach::selected(Some(200), Some(150)).unwrap();
        let mut published = a;
        published.include(b);
        published.include(b);
        assert_eq!(published.extended(Hookshot, 10.0), Some(30.0));
        assert_eq!(published.extended(Longshot, 20.0), Some(30.0));
        assert_eq!(published.retain(b), b);
        let pending = Reach::selected(Some(200), Some(300)).unwrap();
        assert_eq!(published.retain(pending), b);
        assert_eq!(published.retain(Reach::default()), Reach::default());
    }
}
