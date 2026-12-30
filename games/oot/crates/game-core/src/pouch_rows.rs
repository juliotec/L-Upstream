//! A mod's items beside the game's in the pouch's actor table (`Pouch/PouchActorInfo`).
//!
//! The pause menu and the item buttons know an item by its button value (the row's `AssignableItem`, "Hookshot"), and
//! turn that value back into an actor with the first of the table's rows that have it. The rows are found through an
//! index the game sorts by value as it loads the table, with a sort that keeps no order among equal ones. The game's own
//! rows of a value lead to the same actor nearly always, so without mods it never shows. An item a mod makes from the
//! hookshot has the hookshot's value and an actor of its own: with it first, the menu asked whether Link holds the mod's
//! item, and left the square of his hookshot empty.
//!
//! So the game's rows keep the order they have with no mod, and mods' come after them ([`table_loaded`]): every look-up
//! by value answers what it does without mods. The two places that show an item then ask for a mod's by its own name: the
//! Items page for the item it picked for a square ([`inventory_held`]), and a button's icon when Link holds the mod's
//! item and not the game's ([`button`]). The game draws a button's icon again when its value changes, not when the
//! bag does: a button with such a value is looked at again on each of its ticks ([`button_changed`]). What an item does
//! when it is used stays the game's item of that value.

use std::sync::{LazyLock, Mutex, MutexGuard};

use game_sites::SiteCx;

use crate::call::{self, Caller};
use crate::layout::items as layout;
use crate::mem;

/// The most rows read: the game's table has under a thousand.
const ROWS_MAX: u32 = 0x1_0000;

/// The rows of one button value: the names of the game's, and of mods' in the index's order.
struct Family {
    game: Vec<String>,
    mods: Vec<String>,
}

/// The values a mod's item has too, as the table was last loaded. Empty without a mod that adds one.
static FAMILIES: LazyLock<Mutex<Vec<Family>>> = LazyLock::new(Default::default);
fn families() -> MutexGuard<'static, Vec<Family>> {
    FAMILIES.lock().unwrap_or_else(|p| p.into_inner())
}

/// A button whose value a mod's item has too, as its icon was last drawn.
struct Button {
    widget: u64,
    /// The game's item of its value.
    game: String,
    /// The mod's item shown in its place.
    shown: Option<String>,
}
/// The most buttons kept: the screen has a few.
const BUTTONS_MAX: usize = 16;
static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());
fn buttons() -> MutexGuard<'static, Vec<Button>> {
    BUTTONS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Whether `name` is a mod's own: `<Category>_M<the mod's 8 hex digits>_<id>`, as the content stage names what a mod
/// adds. A row a mod adds under a name of another shape counts as the game's.
fn a_mods(name: &str) -> bool {
    let Some((_, rest)) = name.split_once('_') else { return false };
    let b = rest.as_bytes();
    b.len() > 10 && b[0] == b'M' && b[9] == b'_' && b[1..9].iter().all(u8::is_ascii_hexdigit)
}

/// The text a pointer at `base + off` leads to: `None` when it cannot be read or is longer than an item's name may be.
fn text(base: u64, off: u64) -> Option<String> {
    let s = guest::read_cstr(mem::read_ptr(base, off)?, layout::POUCH_NAME_MAX).ok()?;
    String::from_utf8(s).ok()
}

/// A row of the table.
struct Row {
    at: u64,
    name: String,
    value: String,
}

/// Puts mods' rows after the game's of the same button value in the index, the game's in the order the game's sort gives
/// them alone. The values mods' items have; `None` when the table is not as expected (then it is as the game left it).
fn order(caller: &mut impl Caller, table: u64) -> Option<Vec<Family>> {
    let count = layout::TABLE_ROWS.read(table)?;
    if count == 0 {
        return Some(Vec::new());
    }
    let index = table + layout::TABLE_BY_VALUE;
    let list = mem::read_ptr(index, layout::LIST_AT)?;
    if count > ROWS_MAX || mem::read::<u32>(index, 0)? != count {
        return None;
    }
    let first = mem::read_ptr(table, layout::TABLE_ROWS.offset() + layout::LIST_AT)?;
    let row = |at: u64| Some(Row { at, name: text(at, layout::ROW_NAME)?, value: text(at, layout::ROW_VALUE)? });
    let rows = (0..u64::from(count)).map(|i| row(first + i * layout::ROW_SIZE)).collect::<Option<Vec<_>>>()?;
    let (mut mods, game): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|r| a_mods(&r.name));
    if mods.is_empty() {
        return Some(Vec::new());
    }
    let mut old = vec![0u8; count as usize * 8];
    let put = |rows: &[u64]| mem::write_bytes(list, 0, &rows.iter().flat_map(|r| r.to_le_bytes()).collect::<Vec<_>>());
    if !mem::read_bytes(list, 0, &mut old) {
        return None;
    }
    // (the game's sort over the game's rows alone, in the table's order as it had them)
    let sorted = (put(&game.iter().map(|r| r.at).collect::<Vec<_>>()) && mem::write(index, 0, game.len() as u32))
        .then(|| call::items::sort_index(caller, index).ok())
        .flatten()
        .and_then(|()| (0..game.len() as u64).map(|i| row(mem::read(list, i * 8)?)).collect::<Option<Vec<_>>>())
        .filter(|s| s.is_sorted_by(|a, b| a.value <= b.value));
    let Some(sorted) = sorted else {
        let _ = mem::write_bytes(list, 0, &old) && mem::write(index, 0, count);
        return None;
    };
    mods.sort_by(|a, b| a.value.cmp(&b.value));
    let mut found: Vec<Family> = Vec::new();
    for of in mods.chunk_by(|a, b| a.value == b.value).filter(|of| !matches!(&*of[0].value, "" | "Empty")) {
        let names = |rows: &mut dyn Iterator<Item = &Row>| rows.map(|r| r.name.clone()).collect();
        found.push(Family {
            game: names(&mut sorted.iter().filter(|r| r.value == of[0].value)),
            mods: names(&mut of.iter()),
        });
    }
    // (a stable sort: the game's rows, which come first here, stay first)
    let mut all = sorted;
    all.append(&mut mods);
    all.sort_by(|a, b| a.value.cmp(&b.value));
    let _ = put(&all.iter().map(|r| r.at).collect::<Vec<_>>()) && mem::write(index, 0, count);
    Some(found)
}

/// `items.pouchTableLoaded`, `items.pouchTableJoined`: the table's rows are in and its indices sorted (x20 the table).
pub(crate) fn table_loaded(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    let table = c.x(20);
    let found = order(c, table);
    if found.is_none() {
        host_sys::log::warn("items: the pouch's actor table is not as expected: mods' items may hide the game's");
    }
    *families() = found.unwrap_or_default();
    0
}

/// `items.inventoryHeld`: the Items page has looked up the actor of the button value of the item it picked for a square
/// (x25 its name's pointer), and asks next whether Link holds that actor (its name's pointer at sp + 72). A mod's item is
/// asked for itself: its value's actor is the game's item.
pub(crate) fn inventory_held(site: &mut SiteCx<'_, '_>) -> i32 {
    let c = site.guest();
    if families().is_empty() {
        return 0;
    }
    let picked = c.x(25);
    if text(picked, 0).is_some_and(|n| a_mods(&n))
        && let Some(name) = mem::read::<u64>(picked, 0)
    {
        let _ = mem::write(c.sp(), layout::PAGE_ACTOR, name);
    }
    0
}

/// Mods' items of the same button value as the game's item `name`: `None` when there are none.
fn mods_of(name: &str) -> Option<Vec<String>> {
    Some(families().iter().find(|f| f.game.iter().any(|n| n == name))?.mods.clone())
}

/// The item the button `widget` shows in place of the game's item `name`, which its value leads to: the first of mods'
/// of the same value that Link holds, when he does not hold the game's. `None` to show the game's.
pub(crate) fn button(caller: &mut impl Caller, widget: u64, name: &str) -> Option<String> {
    button_other(widget);
    let mods = mods_of(name)?;
    let shown = shown(caller, name, mods);
    let mut all = buttons();
    if all.len() == BUTTONS_MAX {
        all.remove(0);
    }
    all.push(Button { widget, game: name.to_owned(), shown: shown.clone() });
    shown
}

/// The button `widget` shows something else than an item of the game's.
pub(crate) fn button_other(widget: u64) {
    buttons().retain(|b| b.widget != widget);
}

/// Whether the button `widget` would show another item now than it did when its icon was drawn: Link got or lost the
/// game's item or the mod's since. It says so once for each change, and asks the game only of a button whose value a
/// mod's item has too.
pub(crate) fn button_changed(caller: &mut impl Caller, widget: u64) -> bool {
    // (the lock is let go before the game is asked)
    let Some(game) = buttons().iter().find(|b| b.widget == widget).map(|b| b.game.clone()) else { return false };
    let now = mods_of(&game).and_then(|mods| shown(caller, &game, mods));
    let mut all = buttons();
    let Some(button) = all.iter_mut().find(|b| b.widget == widget && b.game == game && b.shown != now) else {
        return false;
    };
    button.shown = now;
    true
}

/// The first of `mods` that Link holds, when he does not hold the game's `name`.
fn shown(caller: &mut impl Caller, name: &str, mods: Vec<String>) -> Option<String> {
    let mut held = |name: &str| crate::items::pouch_count(caller, name).is_some_and(|n| n > 0);
    if held(name) {
        return None;
    }
    mods.into_iter().find(|n| held(n))
}

#[cfg(test)]
mod tests {
    use crate::locations::{Location, fake as locations};
    use game_sites::SiteId;
    use host_sys::call::CallResult;
    use host_sys::fake;

    /// The families are the process's: one of these tests at a time.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|p| p.into_inner())
    }

    const TABLE: u64 = 0x8800_0000;
    const ROWS: u64 = TABLE + 0x1000;
    const TEXT: u64 = TABLE + 0x20_0000;
    const INDEX: u64 = TABLE + 0x30_0000;
    /// A row's size, and where its button value is.
    const ROW: u64 = 256;
    const VALUE: u64 = 40;

    fn text(at: u64) -> String {
        let b = fake::read(at, 64);
        String::from_utf8(b[..b.iter().position(|&c| c == 0).unwrap()].to_vec()).unwrap()
    }
    fn word(at: u64) -> u64 {
        u64::from_le_bytes(fake::read(at, 8).try_into().unwrap())
    }

    /// The game's sort of an index (a heapsort: rows of one value end in an order that depends on every other row).
    fn game_sort(index: u64) {
        let n = u32::from_le_bytes(fake::read(index, 4).try_into().unwrap()) as usize;
        let list = word(index + 8);
        let key = |row: u64| text(word(row + VALUE));
        let mut a: Vec<u64> = std::iter::once(0).chain((0..n).map(|i| word(list + i as u64 * 8))).collect();
        let sift = |a: &mut Vec<u64>, x: u64, mut hole: usize, n: usize| {
            let mut c = 2 * hole;
            while c <= n {
                if c < n && key(a[c]) < key(a[c + 1]) {
                    c += 1;
                }
                if key(x) >= key(a[c]) {
                    break;
                }
                a[hole] = a[c];
                (hole, c) = (c, c * 2);
            }
            a[hole] = x;
        };
        for i in (1..=n / 2).rev() {
            let x = a[i];
            sift(&mut a, x, i, n);
        }
        for last in (2..=n).rev() {
            let x = std::mem::replace(&mut a[last], 0);
            a[last] = a[1];
            sift(&mut a, x, 1, last - 1);
        }
        (0..n).for_each(|i| fake::write_u64(list + i as u64 * 8, a[i + 1]));
    }

    /// The pouch actor table as the game has loaded it with `rows` (name, button value) and sorted its index, then
    /// what runs at the site there, if anything; the names in the index's order.
    fn load(rows: &[(&str, &str)]) -> Vec<String> {
        fake::reset();
        locations::reset();
        fake::map(TABLE, 0x40_0000);
        let mut rows = rows.to_vec();
        rows.sort_unstable();
        for (i, (name, value)) in rows.iter().enumerate() {
            let (row, at) = (ROWS + i as u64 * ROW, TEXT + i as u64 * 128);
            fake::write(at, name.as_bytes());
            fake::write(at + 64, value.as_bytes());
            fake::write_u64(row, at);
            fake::write_u64(row + VALUE, at + 64);
            fake::write_u64(INDEX + i as u64 * 8, row);
        }
        // (the rows at +32 and the index by button value at +88: a count, then where they are)
        for (at, list) in [(32, ROWS), (88, INDEX)] {
            fake::write_u32(TABLE + at, rows.len() as u32);
            fake::write_u64(TABLE + at + 8, list);
        }
        game_sort(TABLE + 88);
        if let Some(sort) = Location::by_name("items.sortIndex") {
            fake::add_function(0x8015_0000, |a| {
                game_sort(a[0]);
                CallResult::default()
            });
            locations::set(sort, 0x8015_0000);
        }
        for cb in crate::engine::callbacks().iter().filter(|cb| cb.site == "items.pouchTableLoaded") {
            let mut raw = guest::Ctx::zeroed();
            raw.x[20] = TABLE;
            cb.handler.run_for_test(SiteId::by_name(cb.site).unwrap(), &mut raw);
        }
        assert_eq!(fake::read(TABLE + 88, 4), (rows.len() as u32).to_le_bytes());
        (0..rows.len() as u64).map(|i| text(word(word(INDEX + i * 8)))).collect()
    }

    /// A family of the game's items for each of a few button values, and rows with none.
    fn game() -> Vec<(&'static str, &'static str)> {
        let mut rows = vec![
            ("Item_Boomerang", "Boomerang"),
            ("Item_Hookshot", "Hookshot"),
            ("Pouch_Hookshot", "Hookshot"),
            ("Item_Arrow_Ice", "IceArrow"),
            ("Weapon_Range_Bow", "IceArrow"),
            ("Weapon_Range_Bow_Ice", "IceArrow"),
        ];
        rows.extend(["Armor_Child", "Armor_Adult", "Obj_Rupee", "Obj_Jar", "Weapon_Sword"].map(|n| (n, "Empty")));
        rows
    }

    #[test]
    fn a_mods_item_leaves_the_games_first_for_its_button() {
        let _one = alone();
        // (the pause menu and the buttons take the first row of a button's value: a mod's row there hid the game's
        // item, which Link held)
        let of = |rows: &[String], value: &str, all: &[(&str, &str)]| -> Vec<String> {
            rows.iter().filter(|n| all.contains(&(n.as_str(), value))).cloned().collect()
        };
        let without = load(&game());
        let copies: Vec<String> = (0..40).map(|i| format!("Obj_M37444242_Copy{i:02}")).collect();
        let named = [
            ("Item_M5b3529e8_Hook", "Hookshot"),
            ("Item_M5b3529e8_Rang", "Boomerang"),
            ("Weapon_M5b3529e8_Bow", "IceArrow"),
        ];
        for items in 0..=named.len() {
            for n in 0..=copies.len() {
                let mut rows = game();
                rows.extend(&named[..items]);
                rows.extend(copies[..n].iter().map(|c| (c.as_str(), "Empty")));
                let with = load(&rows);
                for value in ["Boomerang", "Hookshot", "IceArrow"] {
                    let (had, has) = (of(&without, value, &rows), of(&with, value, &rows));
                    assert_eq!(has[..had.len()], had, "{value}: {items} items and {n} other rows of mods");
                }
            }
        }
    }

    /// The table with the test mod's items, and Link's pouch holding `held`; the page's and the buttons' call into it.
    fn holding(held: &'static [&'static str]) {
        let mut rows = game();
        rows.extend([("Item_M5b3529e8_Hook", "Hookshot"), ("Item_M5b3529e8_Rang", "Boomerang")]);
        load(&rows);
        // (the pouch's count reads the name in its frame, as `pouch_count` writes it)
        fake::map(0x9000_0000, 0x1_0000);
        fake::write_u64(0x9000_0000, 0x9000_0100);
        locations::set(Location::items_pouchManager, 0x9000_0000);
        locations::set(Location::items_pouchCount, 0x8016_0000);
        fake::add_function(0x8016_0000, move |a| {
            let name = text(word(a[1]));
            CallResult { x0: u64::from(held.contains(&name.as_str())), ..CallResult::default() }
        });
    }

    #[test]
    fn a_button_shows_a_mods_item_only_without_the_games() {
        let _one = alone();
        let shown = |held: &'static [&'static str]| {
            holding(held);
            // (a button's frame: the name's pointer and size, then the name)
            let frame = 0x9000_8000u64;
            let mut raw = guest::Ctx::zeroed();
            (raw.x[19], raw.x[20], raw.x[29], raw.x[31]) = (0x9000_9000, 9, frame, frame - 0x110);
            fake::write_u64(frame - 0x60, frame - 0x54);
            fake::write_u32(frame - 0x58, 64);
            fake::write(frame - 0x54, b"Item_Hookshot\0");
            let site = "items.customHudName";
            let cb = crate::engine::callbacks().into_iter().find(|cb| cb.site == site).unwrap();
            cb.handler.run_for_test(SiteId::by_name(site).unwrap(), &mut raw);
            assert_eq!((raw.x[20], raw.x[21]), (9, 0), "the button's value stays");
            text(frame - 0x54)
        };
        assert_eq!(shown(&[]), "Item_Hookshot");
        assert_eq!(shown(&["Item_Hookshot"]), "Item_Hookshot");
        assert_eq!(shown(&["Item_M5b3529e8_Hook"]), "Item_M5b3529e8_Hook");
        assert_eq!(shown(&["Item_Hookshot", "Item_M5b3529e8_Hook"]), "Item_Hookshot");
        assert_eq!(shown(&["Item_M5b3529e8_Rang"]), "Item_Hookshot", "another value's");
    }

    #[test]
    fn a_button_is_drawn_again_when_the_bag_changes_what_it_shows() {
        let _one = alone();
        // (the game draws the icon when the button's value changes, and both items have one value)
        const BUTTON: u64 = 0x9000_9000;
        let run = |site: &str, raw: &mut guest::Ctx| {
            let cb = crate::engine::callbacks().into_iter().find(|cb| cb.site == site).unwrap();
            cb.handler.run_for_test(SiteId::by_name(site).unwrap(), raw);
        };
        let draw = |item: &[u8]| {
            let frame = 0x9000_8000u64;
            let mut raw = guest::Ctx::zeroed();
            (raw.x[19], raw.x[29], raw.x[31]) = (BUTTON, frame, frame - 0x110);
            fake::write_u64(frame - 0x60, frame - 0x54);
            fake::write_u32(frame - 0x58, 64);
            fake::write(frame - 0x54, item);
            run("items.customHudName", &mut raw);
            text(frame - 0x54)
        };
        // (the byte the game draws the icon again for, and clears as it does)
        let asks = || {
            fake::write(BUTTON + 904, &[0]);
            let mut raw = guest::Ctx::zeroed();
            (raw.x[0], raw.x[31]) = (BUTTON, 0x9000_8000);
            run("items.customHudTick", &mut raw);
            assert_eq!(raw.x[0], BUTTON);
            fake::read(BUTTON + 904, 1)[0] == 1
        };
        const HOOK: &str = "Item_M5b3529e8_Hook";
        holding(&[HOOK]);
        assert_eq!((draw(b"Item_Hookshot\0").as_str(), asks()), (HOOK, false));
        holding(&["Item_Hookshot", HOOK]);
        assert!(asks(), "given the game's");
        assert_eq!((draw(b"Item_Hookshot\0").as_str(), asks()), ("Item_Hookshot", false));
        holding(&[HOOK]);
        assert!(asks(), "the game's taken");
        holding(&[]);
        assert_eq!((draw(b"Item_Hookshot\0").as_str(), asks()), ("Item_Hookshot", false));
        // (a button with a value no mod's item has is never asked of)
        draw(b"Item_Arrow_Ice\0");
        holding(&[HOOK]);
        assert!(!asks(), "another value");
    }

    #[test]
    fn the_items_page_asks_for_the_mods_item_it_picked() {
        let _one = alone();
        // (the page picks the first item of a square that Link holds; the actor it then asks for)
        let asked = |picked: &str| {
            holding(&[]);
            let (sp, name) = (0x9000_7000u64, 0x9000_6000u64);
            let game = name + 0x100;
            fake::write_u64(name, name + 8);
            fake::write(name + 8, picked.as_bytes());
            fake::write(game, b"Item_Hookshot\0");
            fake::write_u64(sp + 72, game);
            let mut raw = guest::Ctx::zeroed();
            (raw.x[25], raw.x[31]) = (name, sp);
            let site = "items.inventoryHeld";
            let cb = crate::engine::callbacks().into_iter().find(|cb| cb.site == site).unwrap();
            cb.handler.run_for_test(SiteId::by_name(site).unwrap(), &mut raw);
            text(word(sp + 72))
        };
        assert_eq!(asked("Item_M5b3529e8_Rang"), "Item_M5b3529e8_Rang");
        assert_eq!(asked("Pouch_Hookshot"), "Item_Hookshot", "a game's model row keeps its item's actor");
    }

    #[test]
    fn a_table_that_is_not_as_expected_is_left_alone() {
        let _one = alone();
        // (the sort cannot be called: the index is as the game sorted it, whole)
        let mut rows = game();
        rows.push(("Item_M5b3529e8_Hook", "Hookshot"));
        load(&rows);
        game_sort(TABLE + 88);
        let index = || fake::read(INDEX, rows.len() * 8);
        let was = index();
        locations::set(Location::items_sortIndex, 0);
        let mut raw = guest::Ctx::zeroed();
        assert!(super::order(&mut guest::GuestCtx::new(&mut raw), TABLE).is_none());
        assert_eq!((index(), fake::read(TABLE + 88, 4)), (was, (rows.len() as u32).to_le_bytes().to_vec()));
    }

    #[test]
    fn mods_names_are_told_from_the_games() {
        assert!(super::a_mods("Item_M5b3529e8_Hook") && super::a_mods("Zed_M37444242_Rupee7"));
        for name in ["Item_Hookshot", "Obj_Magnet", "Weapon_M5b3529e8", "Item_M5b3529e8_", "Item_M5b3529zz_Hook", "M"] {
            assert!(!super::a_mods(name), "{name}");
        }
    }
}
