//! Custom items confirmed in the native shortcut menu. Worker callbacks only touch
//! bounded guest fields and this registry. Scripts run on the serial mod thread.
use crate::mem;
use game_api::UsablesGame;
use game_sites::{MainThread, SiteCx};
use std::sync::{LazyLock, Mutex, MutexGuard};

const CAP: usize = 64;
const HUD_KIND: u64 = 0x378;
const HUD_SLOT: u64 = 0x384;
const HUD_DIRTY: u64 = 0x388;
const WIDGET_NAME: u64 = 0x88;
const MODEL_NAME: u64 = 0x2b0;
const SITES: [&str; 14] = [
    "items.shortcutConfirm",
    "items.nativeSelected",
    "items.usableVisual",
    "items.usableCount",
    "items.usableStock",
    "items.usableSelected",
    "items.inventoryCurrent",
    "items.inventorySelected",
    "items.inventorySelectedFrame",
    "items.customFocusCurrent",
    "items.customFocusMatch",
    "items.customHudTick",
    "items.customHudCurrent",
    "items.customHudName",
];

/// The game's triggers in the controller word: ZL locks on, ZR uses the item on it, or throws what Link carries.
const ZL: u32 = 1 << 8;
const ZR: u32 = 1 << 9;

struct Item {
    owner: String,
    name: String,
    count: i32,
    /// The triggers it keeps from the game while equipped.
    keeps: u32,
}
#[derive(Default)]
struct Registry {
    items: Vec<Option<Item>>,
    equipped: Option<usize>,
    /// The game has the item's triggers, as [`frame`] last read it: Link carries something, or the pause menu or the game
    /// over screen is up. False with no custom item equipped.
    lent: bool,
    /// The buttons the host was last told to keep from the game.
    kept: u32,
    revision: u64,
    hud: [(u64, u64); 8],
}
static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);
fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|p| p.into_inner())
}
impl Registry {
    fn find(&self, name: &[u8]) -> Option<usize> {
        self.items.iter().position(|i| i.as_ref().is_some_and(|i| i.name.as_bytes() == name))
    }
    fn current(&self) -> Option<&Item> {
        self.items.get(self.equipped?)?.as_ref()
    }
    // None leaves the native decision in charge. An empty or unreadable slot
    // cannot match a custom item, even if its native kind was equipped before.
    fn inventory_slot_selected(&self, slot_key: u64) -> Option<bool> {
        let equipped = self.current()?;
        let mut buf = [0; CAP];
        let name = mem::read(slot_key, 0).and_then(|p| name_at(p, &mut buf));
        Some(name == Some(equipped.name.as_bytes()))
    }
    fn select(&mut self, item: Option<usize>) {
        if self.equipped != item {
            self.equipped = item;
            self.revision += 1;
            self.keep();
        }
    }
    /// Keep the equipped item's triggers from the game, or none while they are [`Registry::lent`]: ZR throws what Link
    /// carries, and both turn the pause menu's pages, as with any item of the game's.
    fn keep(&mut self) {
        let keeps = self.current().filter(|_| !self.lent).map_or(0, |item| item.keeps);
        if self.kept != keeps {
            self.kept = keeps;
            host_sys::input::pad_item_use(keeps);
        }
    }
}
/// Every required site is present in this build.
pub fn available() -> bool {
    SITES.iter().all(|name| game_sites::placed(name))
}
/// Whether a mod's usable item is the one on ZR.
#[must_use]
pub fn custom_selected() -> bool {
    registry().equipped.is_some()
}
/// A registered custom shortcut that was active when a native shortcut was assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomShortcut {
    owner: String,
    actor: String,
}

pub(crate) fn custom_shortcut() -> Option<CustomShortcut> {
    let r = registry();
    let item = r.current()?;
    Some(CustomShortcut { owner: item.owner.clone(), actor: item.name.clone() })
}

impl CustomShortcut {
    fn registered_slot(&self, registry: &Registry) -> Option<usize> {
        let slot = registry.find(self.actor.as_bytes())?;
        registry.items[slot].as_ref().filter(|item| item.owner == self.owner).map(|_| slot)
    }
}

pub(crate) fn can_restore_custom(shortcut: &CustomShortcut) -> bool {
    crate::items::held(&shortcut.actor).is_some_and(|count| count > 0)
        && shortcut.registered_slot(&registry()).is_some()
}

pub(crate) fn restore_custom(shortcut: &CustomShortcut) -> bool {
    let mut r = registry();
    let Some(slot) = shortcut.registered_slot(&r) else { return false };
    r.select(Some(slot));
    true
}

/// The frame's serial point: while a custom item is equipped, whether the pause menu is up or Link's hands are full
/// decides who has its triggers.
fn frame() {
    use crate::pause::{MENU_TYPES, types};
    let mut r = registry();
    r.lent = r.equipped.is_some()
        && (types().is_some_and(|held| held & MENU_TYPES != 0)
            || crate::player::actor().is_some_and(crate::actors::carries));
    r.keep();
}

/// Bind a resolved content item to its declaring mod. `lock_on`: ZL stays the game's while it is equipped. Again: the
/// last call's.
pub fn register(owner: &str, name: &str, lock_on: bool) -> bool {
    if !available() {
        return false;
    }
    let keeps = if lock_on { ZR } else { ZL | ZR };
    let mut r = registry();
    if let Some(i) = r.find(name.as_bytes()) {
        let Some(it) = r.items[i].as_mut().filter(|it| it.owner == owner) else { return false };
        it.keeps = keeps;
        r.keep();
        return true;
    }
    let slot = r.items.iter().position(Option::is_none).unwrap_or(r.items.len());
    if slot == CAP {
        return false;
    }
    let item = Some(Item { owner: owner.into(), name: name.into(), count: -1, keeps });
    if slot == r.items.len() {
        r.items.push(item);
    } else {
        r.items[slot] = item;
    }
    true
}
/// Whether the native confirmation callback selected this mod's item.
pub fn selected(owner: &str, name: &str) -> bool {
    registry().current().is_some_and(|i| i.owner == owner && i.name == name)
}
/// Whether this mod's item is equipped and keeps its triggers from the game, as the host was last told: what the game's
/// last read of the controller went by, so a press that read began is the item's if this is true, and else the game's.
fn has_triggers(owner: &str, name: &str) -> bool {
    let r = registry();
    !r.lent && r.current().is_some_and(|i| i.owner == owner && i.name == name)
}
/// Change a tile's display count and refresh the equipped HUD if needed.
fn set_count(owner: &str, name: &str, count: i32) -> bool {
    let mut r = registry();
    let Some(index) = r.find(name.as_bytes()) else {
        return false;
    };
    let Some(it) = r.items[index].as_mut() else {
        return false;
    };
    if it.owner != owner {
        return false;
    }
    if it.count != count {
        it.count = count;
        if r.equipped == Some(index) {
            r.revision += 1;
        }
    }
    true
}
/// Confirm an item in the fake game's selector; a native selection clears the custom item.
#[cfg(feature = "fake")]
pub fn select_for_test(owner: &str, name: Option<&str>) -> bool {
    let mut r = registry();
    let slot = match name {
        None => None,
        Some(name) => {
            let Some(i) = r.find(name.as_bytes()).filter(|&i| r.items[i].as_ref().is_some_and(|v| v.owner == owner))
            else {
                return false;
            };
            Some(i)
        }
    };
    r.select(slot);
    true
}

/// The tile state supplied to the fake game's UI.
#[cfg(feature = "fake")]
pub fn display_for_test(owner: &str, name: &str) -> Option<(i32, bool)> {
    let r = registry();
    let i = r.find(name.as_bytes())?;
    let item = r.items[i].as_ref()?;
    (item.owner == owner).then_some((item.count, r.equipped == Some(i)))
}

/// Release registrations and return input to the game when a mod stops.
pub fn drop_owner(owner: &str) {
    let mut r = registry();
    if r.current().is_some_and(|i| i.owner == owner) {
        r.select(None);
    }
    for slot in &mut r.items {
        if slot.as_ref().is_some_and(|it| it.owner == owner) {
            *slot = None;
        }
    }
}

impl UsablesGame for crate::parts::Game {
    fn frame(&self, _main: &MainThread) {
        frame();
    }

    fn register(&self, owner: &str, name: &str, lock_on: bool) -> bool {
        register(owner, name, lock_on)
    }

    fn selected(&self, owner: &str, name: &str) -> bool {
        selected(owner, name)
    }

    fn has_triggers(&self, owner: &str, name: &str) -> bool {
        has_triggers(owner, name)
    }

    fn set_count(&self, owner: &str, name: &str, count: i32) -> bool {
        set_count(owner, name, count)
    }

    fn drop_owner(&self, owner: &str) {
        drop_owner(owner);
    }
}

fn name_at(address: u64, buf: &mut [u8; CAP]) -> Option<&[u8]> {
    for i in 0..CAP {
        buf[i] = mem::read(address, i as u64)?;
        if buf[i] == 0 {
            return (i != 0).then_some(&buf[..i]);
        }
    }
    None
}
fn lookup(r: &Registry, base: u64, offset: u64) -> Option<usize> {
    let p = mem::read(base, offset)?;
    r.find(name_at(p, &mut [0; CAP])?)
}
fn primary(widget: u64) -> bool {
    mem::read::<u32>(widget, HUD_KIND) == Some(0xbe69de49) && mem::read::<u32>(widget, HUD_SLOT) == Some(u32::MAX)
}
pub(crate) fn shortcut_confirm(site: &mut SiteCx<'_, '_>) -> i32 {
    let mut r = registry();
    let Some(i) = lookup(&r, site.guest().x(19), MODEL_NAME) else { return 0 };
    r.select(Some(i));
    1
}
pub(crate) fn native_selected(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    if c.x(0) != 0 && c.w(1) <= 1 && (-1..=0x36).contains(&(c.w(2) as i32)) {
        registry().select(None);
    }
    0
}
pub(crate) fn usable_visual(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    if lookup(&registry(), c.x(1), 0).is_some() {
        c.set_w(2, 0);
    }
    0
}
pub(crate) fn usable_count(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let r = registry();
    if let Some(it) = lookup(&r, c.x(0), WIDGET_NAME).and_then(|i| r.items[i].as_ref()) {
        c.set_w(1, it.count.max(0) as u32);
        c.set_w(3, 0);
    }
    0
}
pub(crate) fn usable_stock(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let r = registry();
    if let Some(it) = lookup(&r, c.x(0), WIDGET_NAME).and_then(|i| r.items[i].as_ref()) {
        c.set_w(1, u32::from(it.count >= 0));
    }
    0
}
pub(crate) fn usable_selected(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let r = registry();
    if let Some(p) = mem::read(c.x(0), WIDGET_NAME)
        && let Some(n) = name_at(p, &mut [0; CAP])
    {
        let i = r.find(n);
        if i.is_some() || r.equipped.is_some() {
            c.set_w(1, u32::from(i.is_some() && r.equipped == i));
        }
    }
    0
}
pub(crate) fn inventory_current(site: &mut SiteCx<'_, '_>) -> i32 {
    if registry().current().is_some() {
        // Only the Items page's snapshot. Its native focus fallback and special
        // equipment markers already understand the "no native item" value.
        site.guest().set_w(0, u32::MAX);
    }
    0
}

// The page has one widget pointer per ItemArray row. The shortcut stores indices
// into that same array, so an absent layout part leaves a hole at exactly its row.
fn widget_slot(page: u64, index: u64) -> Option<(u64, u64)> {
    let count: u32 = mem::read(page, 0x70)?;
    if index >= u64::from(count) {
        return None;
    }
    Some((mem::read(page, 0x78)?, index * 8))
}

fn independent_pane(name: &[u8]) -> bool {
    name.starts_with(b"Pa_M") && name.get(12) == Some(&b'_') && name[4..12].iter().all(u8::is_ascii_hexdigit)
}

// The game has finished sorting and still holds the shortcut list lock. Move
// display pointers only: each entry keeps its pouch row and upgrade index.
fn order_shortcut_tiles(model: u64, table: u64) -> Option<()> {
    let count = mem::read::<u32>(model, 0x498)?;
    if count < 2 || count > mem::read::<u32>(model, 0x49c)? {
        return None;
    }
    let tiles = mem::read_ptr(model, 0x4a0)?;
    let rows = mem::read_ptr(table, 0x10)?;
    let row_count = mem::read::<u32>(table, 8)?;
    mem::at(tiles, 0, u64::from(count) * 8)?;
    let mut entries = Vec::new();
    let mut saw_native = false;
    let mut needs_move = false;
    for i in 0..u64::from(count) {
        let entry = mem::read_ptr(tiles, i * 8)?;
        let index = mem::read::<u32>(entry, 0)?;
        let custom = index < row_count
            && mem::read_ptr(rows, u64::from(index) * 8)
                .and_then(|row| mem::read_ptr(row, 0x60))
                .and_then(|key| name_at(key, &mut [0; CAP]).map(independent_pane))
                == Some(true);
        needs_move |= saw_native && custom;
        saw_native |= !custom;
        entries.push((custom, entry));
    }
    if needs_move {
        entries.sort_by_key(|(custom, _)| !custom);
        let ordered: Vec<u8> = entries.into_iter().flat_map(|(_, entry)| entry.to_le_bytes()).collect();
        mem::write_bytes(tiles, 0, &ordered).then_some(())?;
    }
    Some(())
}

pub(crate) fn shortcut_order(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    order_shortcut_tiles(c.x(19), c.x(21));
    0
}

pub(crate) fn inventory_bind(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let page = c.x(19);
    // A generated row explicitly supplies BtnName. Inherited names and native
    // pane paths continue through the game's normal binding code.
    let Some(key) = mem::read(c.x(24), 0x60) else { return 0 };
    if !name_at(key, &mut [0; CAP]).is_some_and(independent_pane) {
        return 0;
    }
    let Some((widgets, offset)) = widget_slot(page, c.x(22)) else { return 0 };
    let Some(layout) = mem::read(page, 0x20) else { return 0 };
    if matches!(c.call(crate::layout::menus::LAYOUT_PANE, &[layout, key]), Ok(pane) if pane != 0) {
        return 0;
    }
    if !mem::write(widgets, offset, 0u64) {
        return 0;
    }
    // Binding runs in row order. Once the last row is initialized, publish
    // only through the last real button to all native widget iterators.
    let mut end = c.x(22);
    if mem::read::<u32>(page, 0x70).map(u64::from) == Some(end + 1) {
        while end > 0 && mem::read::<u64>(widgets, (end - 1) * 8) == Some(0) {
            end -= 1;
        }
        let _ = mem::write(page, 0x70, end as u32);
    }
    1
}

pub(crate) fn inventory_refresh_row(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let widget = widget_slot(c.x(19), c.x(23)).and_then(|(table, off)| mem::read::<u64>(table, off));
    // This pass walks the full pouch table, including rows beyond the final widget.
    i32::from(widget.unwrap_or(0) == 0)
}
pub(crate) fn inventory_missing_update(site: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(site.guest().x(21) == 0)
}
pub(crate) fn inventory_missing_focus(site: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(site.guest().x(12) == 0)
}
pub(crate) fn inventory_missing_widget(site: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(site.guest().x(8) == 0)
}
pub(crate) fn inventory_missing_cursor(site: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(site.guest().x(22) == 0)
}
pub(crate) fn inventory_missing_equip(site: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(site.guest().x(24) == 0)
}

/// Whether independent shortcut rows can safely wait for a pause-menu pane on this build.
pub fn independent_slots_available() -> bool {
    [
        "items.inventoryBind",
        "items.inventoryRefreshRow",
        "items.inventoryUpdateWidget",
        "items.inventoryFocusWidget",
        "items.inventoryButtonWidget",
        "items.inventoryEquipWidget",
        "items.inventoryIconWidget",
        "items.inventoryEquipRefresh",
        "items.inventoryOpenWidget",
        "items.inventoryCloseWidget",
        "items.inventoryFrameWidget",
        "items.inventoryCursorWidget",
        "items.shortcutOrder",
    ]
    .iter()
    .all(|name| game_sites::placed(name))
}
pub(crate) fn inventory_selected(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    if let Some(selected) = registry().inventory_slot_selected(c.x(25)) {
        c.set_w(26, u32::from(selected));
    }
    0
}
pub(crate) fn inventory_selected_frame(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let Some(selected) = registry().inventory_slot_selected(c.x(25)) else { return 0 };
    // The page recomputes the equipped animation frame after checking whether
    // the item can be used. Its disabled and empty paths bypass this choice.
    c.set_vreg_f32(0, c.vreg_f32(if selected { 11 } else { 10 }));
    1
}
pub(crate) fn custom_focus_current(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    if c.w(0) == u32::MAX && registry().equipped.is_some() {
        c.set_w(0, 0);
    }
    0
}
pub(crate) fn custom_focus_match(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let r = registry();
    let Some(it) = r.current() else { return 0 };
    let p = c.x(8);
    let mut buf = [0; CAP];
    let Some(n) = name_at(p, &mut buf) else { return 0 };
    if it.name.as_bytes() == n {
        return 1;
    }
    c.set_x(9, p + n.len() as u64);
    0
}
pub(crate) fn custom_hud_tick(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let widget = c.x(0);
    if crate::pouch_rows::button_changed(c, widget) {
        let _ = mem::write(widget, HUD_DIRTY, 1u8);
    }
    if !primary(widget) {
        return 0;
    }
    let mut r = registry();
    let rev = r.revision;
    let i = r.hud.iter().position(|&(w, _)| w == widget || w == 0).unwrap_or((widget as usize >> 4) % 8);
    if r.hud[i] != (widget, rev) {
        if rev != 0 && !mem::write(widget, HUD_DIRTY, 1u8) {
            return 0;
        }
        r.hud[i] = (widget, rev);
    }
    0
}
pub(crate) fn custom_hud_current(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    if c.w(0) == u32::MAX && primary(c.x(19)) && registry().equipped.is_some() {
        c.set_w(0, 0);
    }
    0
}
pub(crate) fn custom_hud_name(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let frame = c.x(29);
    if frame < 0x60 {
        return 0;
    }
    let buf = frame - 0x54;
    if mem::read::<u64>(frame - 0x60, 0) != Some(buf) || mem::read::<u32>(frame - 0x58, 0) != Some(CAP as u32) {
        return 0;
    }
    let put = |name: &str| {
        let mut text = [0; CAP];
        let name = name.as_bytes();
        name.len() < CAP && {
            text[..name.len()].copy_from_slice(name);
            mem::write_bytes(buf, 0, &text[..=name.len()])
        }
    };
    let widget = c.x(19);
    if primary(widget) {
        let r = registry();
        if let Some(it) = r.current() {
            crate::pouch_rows::button_other(widget);
            if put(&it.name) {
                c.set_w(20, 0);
                c.set_w(21, u32::from(it.count < 0));
            }
            return 0;
        }
    }
    // (w21 is 0 for an item's name)
    let mut text = [0; CAP];
    let name = name_at(buf, &mut text).filter(|_| c.w(21) == 0).and_then(|n| str::from_utf8(n).ok());
    match name.map(|name| crate::pouch_rows::button(c, widget, name)) {
        Some(Some(mods)) => {
            put(&mods);
        }
        Some(None) => {}
        None => crate::pouch_rows::button_other(widget),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::fake;

    /// Link, with a lifter; what sets its state.
    fn link_with_a_lifter() -> impl Fn(u32) {
        use crate::layout::actors as layout;
        use crate::locations::{Location, fake as locations};
        let (link, components, movement, vtable, lifter) =
            (0x8810_0000u64, 0x8811_0000u64, 0x8812_0000u64, 0x8813_0000u64, 0x8814_0000u64);
        for page in [link, components, movement, vtable, lifter] {
            fake::map(page, 0x1000);
        }
        locations::set_fields(crate::layout::queries::BUILD);
        locations::set(Location::actors_vtable, vtable);
        fake::write_u64(link, vtable);
        fake::write_u64(link + layout::COMPONENTS.offset(), components);
        fake::write_u64(components + crate::layout::player::COMPONENTS_MOVEMENT.offset(), movement);
        fake::write_u64(movement + crate::layout::player::MOVEMENT_ACTOR.offset(), link);
        fake::write_u64(components + layout::LIFTER.offset(), lifter);
        fake::set_now(1_000);
        crate::player::seen(link);
        move |state| fake::write_u32(lifter + layout::LIFTER_STATE.offset(), state)
    }

    #[test]
    fn independent_buttons_have_a_mod_prefix_and_keep_their_table_index() {
        assert!(independent_pane(b"Pa_M123abcde_Primary"));
        assert!(!independent_pane(b"Pa_ItemIcon_07"));
        assert!(!independent_pane(b"Pa_M"));
        let page = 0x8800_0000;
        let table = page + 0x100;
        host_sys::fake::map(page, 0x200);
        assert!(mem::write(page, 0x70, 2u32));
        assert!(mem::write(page, 0x78, table));
        assert_eq!(widget_slot(page, 0), Some((table, 0)));
        assert_eq!(widget_slot(page, 1), Some((table, 8)));
        assert_eq!(widget_slot(page, 2), None);
    }

    #[test]
    fn inventory_highlight_follows_the_equipped_actor() {
        let mut r = Registry::default();
        r.items.push(Some(Item { owner: "test".into(), name: "Item_TestBeacon".into(), count: -1, keeps: ZL | ZR }));
        // The Items page passes a string object holding the slot's actor name.
        let key = 0x8800_0000;
        host_sys::fake::map(key, 0x100);
        host_sys::fake::write_u64(key, key + 0x20);
        assert!(mem::write_bytes(key + 0x20, 0, b"Item_Hookshot\0"));
        assert_eq!(r.inventory_slot_selected(key), None);
        r.select(Some(0));
        assert_eq!(r.inventory_slot_selected(key), Some(false), "previous native item");
        assert_eq!(r.inventory_slot_selected(0), Some(false), "empty slot");
        assert!(mem::write_bytes(key + 0x20, 0, b"Item_TestBeacon\0"));
        assert_eq!(r.inventory_slot_selected(key), Some(true), "same actor in a different slot");
        r.select(None);
        assert_eq!(r.inventory_slot_selected(key), None, "resume native highlighting");
    }

    #[test]
    fn a_custom_item_gives_the_triggers_back_while_link_carries_or_the_menu_is_up() {
        use crate::locations::{Location, fake as locations};
        use crate::pause::{PauseType, tests as pause};
        const HELD_STILL: [PauseType; 3] = [PauseType::Game, PauseType::GameOver, PauseType::Loading];
        // (first: it makes the fake game anew)
        pause::make_manager(&HELD_STILL.map(|t| (crate::flags::hash(t.name().as_bytes()), 0)), 40);
        for (at, addr) in [(Location::pause_request, 0x8100_0000), (Location::pause_release, 0x8100_0010)] {
            fake::add_function(addr, |_| host_sys::call::CallResult::default());
            locations::set(at, addr);
        }
        fake::set_build("test", "e0f3ccfaf50065ae4ea01eb5aeb13b1a45da3348");
        let lifts = link_with_a_lifter();
        const HELD: u32 = ZL | ZR | 1;
        let reads = |down: u32| fake::filter_item_use(down, down);
        let equip = |name: &str| {
            let mut r = registry();
            let slot = r.find(name.as_bytes());
            assert!(slot.is_some());
            r.select(slot);
        };
        // (state 3: he carries something, with no custom item equipped)
        lifts(3);
        frame();
        assert_eq!(reads(HELD), HELD, "nothing equipped: the game's own");
        lifts(0);

        assert!(register("test/lift", "Item_TestBoth", false) && register("test/lift", "Item_TestOne", true));
        let has = |name: &str| has_triggers("test/lift", name);
        assert!(!has("Item_TestBoth"), "not equipped");
        equip("Item_TestBoth");
        assert!(has("Item_TestBoth") && !has("Item_TestOne") && !has_triggers("test/other", "Item_TestBoth"));
        assert_eq!(reads(HELD), 1, "both triggers are the item's");
        for state in [2, 3] {
            assert_eq!(reads(ZR), 0, "{state}: the press that uses it");
            lifts(state);
            frame();
            assert!(selected("test/lift", "Item_TestBoth") && !has("Item_TestBoth"), "it stays equipped");
            assert_eq!(reads(ZR), 0, "{state}: the press that used it, held on");
            assert_eq!(reads(0), 0);
            assert_eq!(reads(HELD), HELD, "{state}: ZR throws, ZL locks on");
            lifts(0);
            frame();
            assert!(has("Item_TestBoth"));
            assert_eq!(reads(HELD), 1, "{state}: his hands empty, the item's again");
            assert_eq!(reads(0), 0);
            // (up at the last read before he lifts: the first press after is the game's, with no read between)
            lifts(state);
            frame();
            assert_eq!(reads(HELD), HELD, "{state}: a press of its own");
            lifts(0);
            frame();
            assert_eq!(reads(0), 0);
        }
        for (i, up) in [(0, true), (1, true), (2, false)] {
            assert_eq!(reads(ZR), 0);
            pause::set_count(i, 1);
            frame();
            let what = HELD_STILL[i as usize].name();
            assert!(selected("test/lift", "Item_TestBoth"), "it stays equipped");
            assert_eq!(has("Item_TestBoth"), !up, "{what}");
            assert_eq!(reads(ZR), 0, "{what}: held on from play");
            assert_eq!(reads(0), 0);
            assert_eq!(reads(HELD), if up { HELD } else { 1 }, "{what}: the menu's pages turn, a load is no menu");
            pause::set_count(i, 0);
            frame();
            assert_eq!(reads(HELD), 1, "{what}: back in play, the item's again");
            assert_eq!(reads(0), 0);
        }
        // (no Link to read, as in a load: the item's)
        lifts(3);
        fake::write_u64(0x8810_0000, 0);
        frame();
        assert_eq!(reads(HELD), 1);

        equip("Item_TestOne");
        assert_eq!(reads(ZL | ZR), 0, "ZL still down from the item that kept it");
        assert_eq!(reads(ZR), 0);
        assert_eq!(reads(ZL | ZR), ZL, "ZL stays the game's");
        assert!(register("test/lift", "Item_TestOne", false), "again, without lockOn");
        assert_eq!(reads(ZL | ZR), 0, "the last call's, at once");

        drop_owner("test/lift");
        assert!(!has("Item_TestOne"));
        assert_eq!(reads(0), 0);
        assert_eq!(reads(HELD), HELD, "its mod stopped: the game's");
    }

    #[test]
    fn confirmation_count_and_mod_shutdown_follow_the_registered_owner() {
        host_sys::fake::set_build("test", "e0f3ccfaf50065ae4ea01eb5aeb13b1a45da3348");
        assert!(available());
        assert!(register("test/one", "Item_TestBeacon", false));
        assert!(register("test/one", "Item_TestBeacon", false));
        assert!(!register("test/two", "Item_TestBeacon", false));
        assert!(!selected("test/one", "Item_TestBeacon"));
        assert!(!set_count("test/two", "Item_TestBeacon", 5));
        {
            let mut r = registry();
            let tile = r.find(b"Item_TestBeacon");
            r.select(tile);
        }
        assert!(selected("test/one", "Item_TestBeacon"));
        assert!(set_count("test/one", "Item_TestBeacon", 7));
        assert_eq!(registry().current().unwrap().count, 7);
        drop_owner("test/two");
        assert!(selected("test/one", "Item_TestBeacon"));
        drop_owner("test/one");
        assert!(!selected("test/one", "Item_TestBeacon"));
        assert!(!set_count("test/one", "Item_TestBeacon", 3));
    }
}
