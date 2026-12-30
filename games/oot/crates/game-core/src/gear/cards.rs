//! An Equipment confirmation belongs to one open stock page and one pouch. It is not a general
//! permission to change equipment in pause. The menu worker only reads the decision. Any
//! requested change runs at acquire on the main thread, after the game handled the selection.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use game_sites::{MainThread, SiteCx, SiteId, chain};

use super::{Assignment, Caller, EQUIPMENT_LIST, Location, OwnThread, Slot, clear_named, current_actor, read_actor};
use crate::layout::items::{CARD_NAME, CARD_PAGE, CARD_POUCH};
use crate::layout::menus::EQUIPMENT_PAGE;
use crate::menus::pause_pages::{self, PageId};
use crate::{items, lock, menus, pause, quick_select, state};

/// Immediately before the stock Equipment page assigns a confirmed card.
pub const SITE: &str = "items.equipmentCard";
const LIMIT: usize = 16;
static WATCH: AtomicU64 = AtomicU64::new(0);
static PENDING: AtomicBool = AtomicBool::new(false);
static CARDS: Mutex<Vec<Card>> = Mutex::new(Vec::new());
static WEAPON: AtomicU64 = AtomicU64::new(0);
static SHIELD: AtomicU64 = AtomicU64::new(0);

/// The pack builder checks the site tables. A running game also needs the engine's handler.
#[must_use]
pub fn placed() -> bool {
    game_sites::placed(SITE)
        && (cfg!(feature = "fake") || SiteId::by_name(SITE).is_some_and(chain::owner_is_engine))
        && pause_pages::pages_available()
}

/// Whether confirmations can be produced and the pouch can be checked.
#[must_use]
pub fn available() -> bool {
    (cfg!(feature = "fake") || placed())
        && super::available()
        && items::features().held
        && pause::features() & pause::feature::READ != 0
}

/// A clear must also be able to redraw the native page from the updated assignment.
#[must_use]
pub fn can_clear() -> bool {
    Location::items_refreshEquipmentPage.func().is_some()
}

/// A card accepted by the menu, with the assignment before the action. Its constructor belongs to
/// the game. A script cannot choose a previous assignment or submit its own confirmation.
pub struct Card {
    slot: Slot,
    item: String,
    was: Option<String>,
    context: quick_select::Context,
    map: String,
    visit: Option<pause_pages::StockVisit>,
    page: u64,
    observed: u64,
    rule: Option<u64>,
}

fn generation(slot: Slot) -> Option<&'static AtomicU64> {
    match slot {
        Slot::Weapon => Some(&WEAPON),
        Slot::Shield => Some(&SHIELD),
        _ => None,
    }
}

/// Never let a newly registered owner inherit an earlier selection, even across a reload.
pub fn owner_changed(slot: Slot) {
    if cfg!(feature = "fake") {
        return;
    }
    if let Some(epoch) = generation(slot) {
        epoch.fetch_add(1, Ordering::Release);
    }
}

fn remember(cards: &mut Vec<Card>, card: Card) {
    for older in cards.iter_mut().filter(|older| older.slot == card.slot) {
        older.rule = None;
    }
    if cards.len() < LIMIT {
        cards.push(card);
    }
}

/// Take the last interval's observations. A listener change retires even an in-flight producer.
#[must_use]
pub fn take(want: bool) -> Vec<Card> {
    if cfg!(feature = "fake") {
        return Vec::new();
    }
    let watch = WATCH.load(Ordering::Acquire);
    let changed = (watch & 1 != 0) != want;
    if !changed && !PENDING.load(Ordering::Acquire) {
        return Vec::new();
    }
    let mut cards = lock(&CARDS);
    PENDING.store(false, Ordering::Relaxed);
    if changed {
        WATCH.store(watch.wrapping_add(1), Ordering::Release);
        cards.clear();
    }
    std::mem::take(&mut *cards)
}

/// A read-only probe of the stock page. The game keeps its own assignment and redraw.
pub(crate) fn on_confirm(cx: &mut SiteCx<'_, '_>) -> i32 {
    let watch = WATCH.load(Ordering::Acquire);
    if watch & 1 == 0 && !menus::trace() {
        return 0;
    }
    // Sample ownership and save order before inspecting the guest. The current owner can
    // change on the main thread while the menu worker is still reading the previous item.
    let weapon = WEAPON.load(Ordering::Acquire);
    let shield = SHIELD.load(Ordering::Acquire);
    let observed = items::observation();
    let Some(card) = Card::capture(cx, weapon, shield, observed) else {
        if menus::trace() {
            host_sys::log::info("menu: equipment confirmation skipped (no matching stock context)");
        }
        return 0;
    };
    if menus::trace() {
        host_sys::log::info(&format!(
            "menu: equipment confirmed {:?} {} (previous {})",
            card.slot,
            card.item,
            card.was.as_deref().unwrap_or("none")
        ));
    }
    if watch & 1 != 0 {
        let mut cards = lock(&CARDS);
        if watch == WATCH.load(Ordering::Relaxed) {
            remember(&mut cards, card);
            PENDING.store(true, Ordering::Release);
        }
    }
    0
}

fn paused_map(context: quick_select::Context) -> Option<String> {
    let s = state::read()?;
    let held = pause::types()?;
    if !matches!(s.mode, state::Mode::Paused | state::Mode::Play)
        || s.loading != Some(false)
        || s.event != Some(false)
        || crate::video::movie_playing()
        || s.child.map(u64::from) != Some(context.age)
        || held & pause::PauseType::Game.bit() == 0
        || held & !pause::MENU_TYPES != 0
        || crate::menus::pause_page_covered()
    {
        return None;
    }
    s.map.filter(|name| !name.is_empty())
}

impl Card {
    fn capture(cx: &mut SiteCx<'_, '_>, weapon: u64, shield: u64, observed: u64) -> Option<Self> {
        let g = cx.guest();
        let context = quick_select::pouch_context()?;
        if context.pouch != g.x(CARD_POUCH) {
            return None;
        }
        let mut buffer = [0; 64];
        let item = quick_select::read_name(g.x(CARD_NAME), &mut buffer)?;
        let slot =
            Slot::ALL.into_iter().find(|s| s.matches(item) || (*s == Slot::Tunic && item == "Armor_Adult_Normal"))?;
        let rule = match slot {
            Slot::Weapon => Some(weapon),
            Slot::Shield => Some(shield),
            _ => None,
        };
        let page = g.x(CARD_PAGE);
        let visit = pause_pages::stock_visit(PageId::Equipment)?;
        if page == 0 || EQUIPMENT_PAGE.read_ptr(visit.screen) != Some(page) {
            return None;
        }
        let map = paused_map(context)?;
        let prior = read_actor(g, context, slot)?;
        let was = (!prior.is_empty()).then_some(prior);
        Some(Self { slot, item: item.into(), was, context, map, visit: Some(visit), page, observed, rule })
    }

    /// Ordering relative to the game's save observations, taken before the stock assignment.
    #[must_use]
    pub fn observed_at(&self) -> u64 {
        self.observed
    }

    /// Fixture for the stock page accepting an eligible item, before applying the ordinary assignment.
    #[cfg(feature = "fake")]
    #[must_use]
    pub fn from_test_menu(slot: Slot, actor: &str) -> Option<Self> {
        use crate::menus::pause_pages::testing::{Page, active};

        let accepts = slot.matches(actor) || (slot == Slot::Tunic && actor == "Armor_Adult_Normal");
        if !matches!(active(), Some(Page::Stock("equipment"))) || !accepts || !items::name_ok(actor) {
            return None;
        }
        let context = quick_select::pouch_context()?;
        let map = paused_map(context)?;
        let prior = current_actor(context, slot)?;
        let was = (!prior.is_empty()).then_some(prior);
        let rule = generation(slot).map(|g| g.load(Ordering::Acquire));
        Some(Self {
            slot,
            item: actor.into(),
            was,
            context,
            map,
            visit: None,
            page: 0,
            observed: items::observation(),
            rule,
        })
    }

    /// Which slot the player confirmed.
    #[must_use]
    pub fn slot(&self) -> Slot {
        self.slot
    }

    /// The selection and the slot's previous assignment.
    #[must_use]
    pub fn selection(&self) -> (&str, Option<&str>) {
        (&self.item, self.was.as_deref())
    }

    /// The same open menu, pouch, age and map. The menu also invalidates pending cards on a page change.
    #[must_use]
    pub fn current(&self) -> bool {
        #[cfg(feature = "fake")]
        {
            use crate::menus::pause_pages::testing::{Page, active};
            if !matches!(active(), Some(Page::Stock("equipment"))) {
                return false;
            }
        }
        if let Some(visit) = self.visit
            && (pause_pages::stock_visit(PageId::Equipment) != Some(visit)
                || EQUIPMENT_PAGE.read_ptr(visit.screen) != Some(self.page))
        {
            return false;
        }
        available()
            && quick_select::pouch_context() == Some(self.context)
            && paused_map(self.context).as_ref() == Some(&self.map)
    }

    /// Clear a reselected weapon or shield on the main thread. A change to the same slot, a stale
    /// context or an uncertain eligibility result vetoes the action. Never clear a replacement item.
    #[must_use]
    /// Order the write against any save requested during the eligibility checks.
    pub fn clear_reselected(
        &self,
        _main: &MainThread,
        ready: impl FnOnce() -> bool,
    ) -> Option<(Assignment, Assignment)> {
        if self.rule? != generation(self.slot)?.load(Ordering::Acquire)
            || self.was.as_deref() != Some(self.item.as_str())
            || !self.current()
            || items::pouch_count(&mut OwnThread, &self.item)? <= 0
        {
            return None;
        }
        quick_select::invalidate_candidates();
        let eligible = quick_select::eligible_name(self.context, &self.item, EQUIPMENT_LIST);
        quick_select::invalidate_candidates();
        if !matches!(eligible, Some(Some(name)) if name != 0)
            || current_actor(self.context, self.slot)? != self.item
            || !self.current()
        {
            return None;
        }
        let before = Assignment { age: self.context.age, slot: self.slot, actor: self.item.clone(), worn: false };
        let mut caller = OwnThread;
        let redraw = if self.visit.is_some() { Some(Location::items_refreshEquipmentPage.func()?) } else { None };
        if !ready() {
            return None;
        }
        clear_named(&mut caller, self.context.pouch, &self.item)?;
        quick_select::invalidate_candidates();
        if quick_select::pouch_context() != Some(self.context) || !current_actor(self.context, self.slot)?.is_empty() {
            return None;
        }
        // The page already drew the stock result. Refresh the selection and Link on the same
        // page only. A finished change still belongs in the journal if the page went away.
        if let Some(redraw) = redraw {
            let refreshed = self.current() && caller.call(redraw, &[self.page]).is_ok();
            if menus::trace() {
                host_sys::log::info(&format!("menu: equipment cleared {:?} (refreshed {refreshed})", self.slot));
            }
        }
        let after = Assignment { age: before.age, slot: before.slot, actor: String::new(), worn: false };
        Some((before, after))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(slot: Slot, actor: &str) -> Card {
        Card {
            slot,
            item: actor.into(),
            was: Some(actor.into()),
            context: quick_select::Context::for_pouch(1, 0).unwrap(),
            map: "test".into(),
            visit: None,
            page: 0,
            observed: 1,
            rule: generation(slot).map(|g| g.load(Ordering::Acquire)),
        }
    }

    #[test]
    fn the_site_is_passive_without_a_mod_or_a_pouch() {
        let mut regs = guest::Ctx::zeroed();
        let before = regs.x;
        assert_eq!(crate::engine::run_site(SITE, &mut regs), 0);
        assert!(take(true).is_empty());
        assert_eq!(crate::engine::run_site(SITE, &mut regs), 0);
        assert!(take(true).is_empty());
        assert_eq!(regs.x, before);
        assert!(take(false).is_empty());
    }

    #[test]
    fn a_later_confirmation_retires_only_its_slots_clear_even_at_capacity() {
        let mut cards = Vec::new();
        let sword = || card(Slot::Weapon, "Weapon_Sword_Master");
        let shield = || card(Slot::Shield, "Weapon_Shield_Hylian");
        remember(&mut cards, sword());
        remember(&mut cards, shield());
        remember(&mut cards, sword());
        assert!(cards[0].rule.is_none());
        assert!(cards[1].rule.is_some());
        assert!(cards[2].rule.is_some());
        while cards.len() < LIMIT {
            remember(&mut cards, card(Slot::Tunic, "Armor_Adult_Normal"));
        }
        remember(&mut cards, shield());
        assert_eq!(cards.len(), LIMIT);
        assert!(cards[1].rule.is_none());
        assert!(cards[2].rule.is_some());
        assert_eq!(cards.iter().filter(|c| c.rule.is_some()).count(), 1);
    }
}
