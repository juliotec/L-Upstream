//! The title screen's list (Continue, New Game, Options): an entry of a mod's own in its spare slot
//! (`game.titleMenu`'s `setEntry`, api::services::title_menu).
//!
//! The list is a screen of four slots (`Pa_Button_00` to `03`, [`layout::TITLE_SCREEN_VTABLE`]) the game fills in
//! order: Continue with a save, New Game, Options. The rest stay hidden, and the last is never used. An entry is shown in the
//! first hidden slot after the game's rows: its layout pane's shown bit set and its y put a row under the game's last
//! (the game lays the list out for one more row and its focus reaches it), its label written in the row's four text
//! boxes (each keeps a pointer to UTF-8 and its bytes; laid out again, the layout counts the glyphs itself).
//!
//! Called from the menu screens' update hook (`menu.update`, [`crate::menus::tick`]), on the game's job threads, before
//! the screen's own update: each update sets the slot again, so the game's own layout never hides it for a frame. The
//! API's side (the main thread) sets what is wanted ([`set_entry`]) and reads whether the entry has the focus
//! ([`focused`]); the input it takes from the game is the input service's (api::services::input).
//!
//! Found on build e0f3ccfa (docs/dev/reference/title-menu.md): the list's fields are rows of game/sites/sites.toml
//! ([`layout::TitleList`]), and a build with no entry for one of them shows nothing.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::call::{Caller, menus as call};
use crate::layout::map::PANE_FLAGS;
use crate::layout::menus as layout;
use crate::locations::Location;
use crate::menus::{each_entry, peek64};

/// The longest label, in bytes.
pub const LABEL_MAX: usize = 240;
/// The label's buffers' size (two: one shown while the other is written).
const BUF: u64 = 256;
/// How long after its last update the title list counts as up (the hook runs each frame it is).
const UP_NS: i64 = 250_000_000;

/// What the API wants shown, and what the hook did with it.
struct State {
    /// The entry's label; `None`: no entry.
    want: Option<String>,
    /// The label written into the boxes, and into which buffer.
    written: Option<(String, usize)>,
    /// The two label buffers (the system region's, kept for the session); 0 until the first label.
    bufs: [u64; 2],
    /// The screen and the slot the entry was shown in.
    shown_in: Option<(u64, usize)>,
}

static STATE: Mutex<State> = Mutex::new(State { want: None, written: None, bufs: [0; 2], shown_in: None });
/// The entry has the focus.
static FOCUSED: AtomicBool = AtomicBool::new(false);
/// The entry shows (its slot taken and its label written).
static SHOWN: AtomicBool = AtomicBool::new(false);
/// When the title list's last update ran (`host_sys::time::now_ns`).
static LIST_AT: AtomicI64 = AtomicI64::new(i64::MIN / 2);

fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The entry to show (`Some(label)`, at most [`LABEL_MAX`] bytes, cut on a character's edge), or none. Any thread.
pub fn set_entry(label: Option<&str>) {
    let label = label.map(|l| {
        let mut end = l.len().min(LABEL_MAX);
        while !l.is_char_boundary(end) {
            end -= 1;
        }
        l[..end].to_owned()
    });
    let mut s = lock();
    if s.want != label {
        s.want = label;
    }
    if s.want.is_none() {
        FOCUSED.store(false, Ordering::Relaxed);
    }
}

/// The title list is up (its update ran in the last quarter second).
#[must_use]
pub fn list_up() -> bool {
    host_sys::time::now_ns().saturating_sub(LIST_AT.load(Ordering::Relaxed)) < UP_NS
}

/// The entry shows in the title list now.
#[must_use]
pub fn shown() -> bool {
    SHOWN.load(Ordering::Relaxed) && list_up()
}

/// The entry has the focus now.
#[must_use]
pub fn focused() -> bool {
    FOCUSED.load(Ordering::Relaxed) && shown()
}

/// The slot the entry goes in: the first hidden after the game's last shown row, with that row's y. `None` when every
/// slot is the game's.
fn free_slot(rows: &[u64], own: Option<usize>) -> Option<(usize, f32)> {
    let last = (0..rows.len()).filter(|&i| Some(i) != own && row_shown(rows[i])).max()?;
    let slot = own.filter(|&o| o > last).unwrap_or(last + 1);
    (slot < rows.len()).then(|| (slot, layout::PANE_Y.read(rows[last]).unwrap_or(0.0)))
}

/// The row's four text boxes pointed at `text` (`len` bytes) and laid out again; false when it has none.
fn point_boxes(l: &layout::TitleList, button: u64, text: u64, len: u32) -> bool {
    let part = l.button_part.read(button).unwrap_or(0);
    let mut any = false;
    for i in 0..layout::TEXT_BOXES {
        let b = part.wrapping_add(l.part_text_boxes + i * l.text_box_size);
        if part == 0 || peek64(b) != layout::text_box_vtable() {
            continue;
        }
        if l.text_box_text.read(b) != Some(text) || l.text_box_bytes.read(b) != Some(len) {
            let _ = l.text_box_text.write(b, text);
            let _ = l.text_box_bytes.write(b, len);
            crate::prompts::mark_box(b, layout::TEXT_BOX_DIRTY);
        }
        any = true;
    }
    any
}

/// Whether the row's text boxes hold one of `bufs`, the entry's label: it is the row the entry was put in.
fn holds_label(l: &layout::TitleList, button: u64, bufs: [u64; 2]) -> bool {
    let part = l.button_part.read(button).unwrap_or(0);
    part != 0
        && (0..layout::TEXT_BOXES).any(|i| {
            let b = part.wrapping_add(l.part_text_boxes + i * l.text_box_size);
            peek64(b) == layout::text_box_vtable()
                && l.text_box_text.read(b).is_some_and(|text| text != 0 && bufs.contains(&text))
        })
}

/// The label into the buffer not shown now (allocated at the first), its address and bytes.
fn label_buffer(s: &mut State, label: &str) -> Option<(u64, u32)> {
    if let Some((w, i)) = &s.written
        && w == label
    {
        return Some((s.bufs[*i], u32::try_from(label.len()).ok()?));
    }
    if s.bufs[0] == 0 {
        let a = host_sys::mem::sys_alloc(BUF * 2, 16)?;
        s.bufs = [a, a + BUF];
    }
    let i = s.written.as_ref().map_or(0, |(_, i)| 1 - i);
    let mut bytes = label.as_bytes().to_vec();
    bytes.push(0);
    if !crate::mem::write_bytes(s.bufs[i], 0, &bytes) {
        return None;
    }
    s.written = Some((label.to_owned(), i));
    Some((s.bufs[i], u32::try_from(label.len()).ok()?))
}

/// Whether this build has what a mod's entry needs: each of its rows (`ui.textBoxVtable` and the list's
/// fields, [`layout::TitleList`]). Otherwise the entry is off (said once) and the rest of the title runs as
/// the game's.
#[must_use]
pub fn available() -> bool {
    let lacking: Vec<&str> = [(Location::ui_textBoxVtable, layout::text_box_vtable())]
        .into_iter()
        .filter(|(_, a)| *a == 0)
        .map(|(l, _)| l.name())
        .chain(layout::TitleList::of_build().err().unwrap_or_default())
        .collect();
    if !lacking.is_empty() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            host_sys::log::info(&format!(
                "title: a mod's title entry is off on this game build: no entry for {}",
                lacking.join(", ")
            ));
        });
    }
    lacking.is_empty()
}

/// Whether a row's pane is shown.
fn row_shown(row: u64) -> bool {
    PANE_FLAGS.read(row).unwrap_or(0) & layout::ROW_SHOWN != 0
}

/// A row's pane not shown.
fn hide(row: u64) {
    let flags = PANE_FLAGS.read(row).unwrap_or(0);
    let _ = PANE_FLAGS.write(row, flags & !layout::ROW_SHOWN);
}

/// No entry in the list now: `row`, the one it had, hidden again.
fn none_shown(s: &mut State, row: Option<u64>) {
    if let Some(row) = row {
        hide(row);
    }
    s.shown_in = None;
    SHOWN.store(false, Ordering::Relaxed);
    FOCUSED.store(false, Ordering::Relaxed);
}

/// `menu.update` (a job thread): the title list's update, before its own runs. Any other screen: nothing.
pub(crate) fn tick(c: &mut impl Caller, screen: u64) {
    if !available() || peek64(screen) != layout::TITLE_SCREEN_VTABLE {
        return;
    }
    let Ok(l) = layout::TitleList::of_build() else { return };
    let now = host_sys::time::now_ns();
    LIST_AT.store(now, Ordering::Relaxed);
    let mut s = lock();
    let mut buttons = Vec::with_capacity(layout::TITLE_SLOTS);
    each_entry(screen, layout::TITLE_SLOTS, |b| buttons.push(b));
    let lay = layout::SCREEN_LAYOUT.read(screen).unwrap_or(0);
    if buttons.len() != layout::TITLE_SLOTS || lay == 0 {
        return;
    }
    let mut rows = Vec::with_capacity(layout::TITLE_SLOTS);
    for &b in &buttons {
        let name = l.button_name.read(b).unwrap_or(0);
        let pane = if b != 0 && name != 0 { call::layout_pane(c, lay, name).unwrap_or(0) } else { 0 };
        if pane == 0 {
            return;
        }
        rows.push(pane);
    }
    // (the title come back to after play may have its screen at the address the one before had, with another row count:
    // no save, New Game, a save made, back at the title, and slot 02 is Options' now. So the slot is the entry's only while
    // its boxes still hold the label, however soon the new list came: a new list's hold the game's own text. The last slot
    // is never the game's: shown, it is the entry's whatever its text)
    let own = s
        .shown_in
        .filter(|&(sc, i)| {
            sc == screen && (holds_label(&l, buttons[i], s.bufs) || i == layout::TITLE_SLOTS - 1 && row_shown(rows[i]))
        })
        .map(|(_, i)| i);
    if own.is_none() {
        s.shown_in = None;
    }
    let Some(label) = s.want.clone() else {
        // (no entry: the slot it took hidden again)
        none_shown(&mut s, own.map(|i| rows[i]));
        return;
    };
    let Some((slot, last_y)) = free_slot(&rows, own) else {
        none_shown(&mut s, own.map(|i| rows[i]));
        return;
    };
    if s.shown_in != Some((screen, slot)) {
        // (a new screen or slot: its boxes written again; the row it had there, hidden)
        if let Some(i) = own {
            hide(rows[i]);
        }
        s.written = None;
    }
    // (the label first, the row last: a row shown with no label of the entry's would be a spare row of the game's, whose
    // presses go to the game)
    if !label_buffer(&mut s, &label).is_some_and(|(text, len)| point_boxes(&l, buttons[slot], text, len)) {
        none_shown(&mut s, own.map(|i| rows[i]));
        return;
    }
    let row = rows[slot];
    let flags = PANE_FLAGS.read(row).unwrap_or(0);
    if flags & layout::ROW_SHOWN == 0 {
        let _ = PANE_FLAGS.write(row, flags | layout::ROW_SHOWN);
    }
    let _ = layout::PANE_Y.write(row, last_y - layout::ROW_STEP);
    if s.shown_in != Some((screen, slot)) {
        s.shown_in = Some((screen, slot));
        host_sys::log::info(&format!("title menu: an entry shown in the title list's slot {slot}"));
    }
    SHOWN.store(true, Ordering::Relaxed);
    FOCUSED.store(layout::BUTTON_STATE.read(buttons[slot]) == Some(layout::BUTTON_FOCUSED), Ordering::Relaxed);
}

/// The fake game's title list (`game.titleMenu` of mod test): up or not, the entry focused or not; what the API asked
/// for is read with [`wanted`].
#[cfg(feature = "fake")]
pub fn fake_list(up: bool, focused: bool) {
    let want = lock().want.is_some();
    LIST_AT.store(if up { host_sys::time::now_ns() } else { i64::MIN / 2 }, Ordering::Relaxed);
    SHOWN.store(up && want, Ordering::Relaxed);
    FOCUSED.store(up && want && focused, Ordering::Relaxed);
}

/// The label the API asked for (the fake game's and the tests' view).
#[must_use]
pub fn wanted() -> Option<String> {
    lock().want.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry's state is one for the process: the tests that set it, one at a time.
    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn a_label_is_cut_on_a_characters_edge() {
        let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let long = "é".repeat(200);
        set_entry(Some(&long));
        let w = wanted().unwrap();
        assert!(w.len() <= LABEL_MAX && w.chars().all(|c| c == 'é'));
        set_entry(None);
        assert_eq!(wanted(), None);
        assert!(!focused());
    }

    /// The entry is each of its rows: the text box's class and the list's fields. A build with no entry for its fields has
    /// none; with them, the table's own offsets are what it reads.
    #[test]
    fn the_entry_needs_its_class_and_its_fields_rows() {
        use crate::locations::fake as locations;
        locations::reset();
        locations::set(Location::ui_textBoxVtable, 0x8480_0100);
        assert!(!available(), "no field rows");
        assert_eq!(layout::TitleList::of_build().err().map(|l| l.len()), Some(layout::TITLE_LIST_ROWS.len()));
        locations::set_fields(crate::layout::queries::BUILD);
        assert!(available());
        let l = layout::TitleList::of_build().expect("the table's rows");
        assert!(l.text_box_bytes.offset() > l.text_box_text.offset() && l.text_box_size > l.text_box_bytes.offset());
    }

    /// Only a text box of the text box's class is pointed at the label: a slot holding another class's object is
    /// left as it is (its fields are not a text box's).
    #[test]
    fn a_slot_of_another_class_is_not_pointed_at_the_label() {
        use crate::locations::fake as locations;
        use host_sys::fake;
        const VTABLE: u64 = 0x8480_0100;
        const BUTTON: u64 = 0x8000_0000;
        const PART: u64 = 0x8000_1000;
        locations::reset();
        locations::set(Location::ui_textBoxVtable, VTABLE);
        locations::set_fields(crate::layout::queries::BUILD);
        let l = layout::TitleList::of_build().expect("the table's rows");
        fake::reset();
        fake::map(BUTTON, 0x1000);
        fake::map(PART, 0x4000);
        assert!(l.button_part.write(BUTTON, PART));
        let slot = |i: u64| PART + l.part_text_boxes + i * l.text_box_size;
        // (slot 0 another class's, the others text boxes)
        assert!(crate::mem::write::<u64>(slot(0), 0, VTABLE + 0x40));
        for i in 1..layout::TEXT_BOXES {
            assert!(crate::mem::write::<u64>(slot(i), 0, VTABLE));
        }
        let (text, len) = (0x8000_0800, 5);
        assert!(point_boxes(&l, BUTTON, text, len));
        assert_eq!(l.text_box_text.read(slot(0)), Some(0), "another class's object is not written");
        assert_eq!(l.text_box_bytes.read(slot(0)), Some(0));
        for i in 1..layout::TEXT_BOXES {
            assert_eq!(l.text_box_text.read(slot(i)), Some(text), "text box {i}");
            assert_eq!(l.text_box_bytes.read(slot(i)), Some(len), "text box {i}");
        }
    }

    /// A game call that finds a pane by its name: the panes stand in for it, each at its name's address + 0x1000.
    struct Panes;

    impl Caller for Panes {
        fn call_with(
            &mut self,
            _: guest::GameFn,
            _: guest::CallOpts,
            args: &[u64],
        ) -> Result<host_sys::call::CallResult, guest::CallError> {
            Ok(host_sys::call::CallResult { x0: args[1] + 0x1000, ..Default::default() })
        }

        fn stack_pointer(&self) -> Option<u64> {
            None
        }
    }

    /// No save, New Game, a save made, back at the title: the new list may be at the old one's address, with a row more.
    /// The entry goes under it, never over Options; a stall of one list leaves it where it is. The entry is the row
    /// under the game's last, has the focus as its button does, takes a new text in place, and is hidden once removed.
    #[test]
    fn a_new_list_at_the_old_ones_address_keeps_the_games_options() {
        use crate::locations::fake as locations;
        use host_sys::fake;
        const VTABLE: u64 = 0x8480_0100;
        const SCREEN: u64 = 0x8000_0000;
        const BUFS: u64 = 0x8000_1000;
        const GAME_TEXT: u64 = 0x8000_1800;
        let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        locations::reset();
        locations::set(Location::ui_textBoxVtable, VTABLE);
        locations::set_fields(crate::layout::queries::BUILD);
        let l = layout::TitleList::of_build().expect("the table's rows");
        fake::reset();
        fake::map(SCREEN, 0x4_0000);
        fake::add_function(layout::LAYOUT_PANE.0, |_| host_sys::call::CallResult::default());
        let node = |i: u64| SCREEN + 0x400 + i * 0x40;
        let button = |i: u64| SCREEN + 0x2000 + i * 0x800;
        let name = |i: u64| SCREEN + 0x4000 + i * 0x2000;
        let part = |i: u64| SCREEN + 0x1_0000 + i * 0x8000;
        let pane = |i: u64| name(i) + 0x1000;
        // (a list as the game makes it: its first `rows` slots shown, every box its own text)
        let make = |rows: u64| {
            assert!(crate::mem::write::<u64>(SCREEN, 0, layout::TITLE_SCREEN_VTABLE));
            assert!(layout::SCREEN_LAYOUT.write(SCREEN, SCREEN + 0x800));
            assert!(layout::SCREEN_LIST_FIRST.write(SCREEN, node(0)));
            for i in 0..4 {
                assert!(layout::ENTRY_BUTTON.write(node(i), button(i)));
                let next = if i == 3 { SCREEN + layout::SCREEN_LIST_HEAD } else { node(i + 1) };
                assert!(layout::NODE_NEXT.write(node(i), next));
                assert!(l.button_name.write(button(i), name(i)));
                assert!(l.button_part.write(button(i), part(i)));
                assert!(PANE_FLAGS.write(pane(i), if i < rows { layout::ROW_SHOWN } else { 0 }));
                // (the game's rows 120 apart; one it doesn't show, nowhere yet)
                let y =
                    [300.0, 180.0, 60.0].into_iter().zip(0..rows).find(|(_, row)| *row == i).map_or(0.0, |(y, _)| y);
                assert!(layout::PANE_Y.write(pane(i), y));
                for k in 0..layout::TEXT_BOXES {
                    let b = part(i) + l.part_text_boxes + k * l.text_box_size;
                    assert!(crate::mem::write::<u64>(b, 0, VTABLE));
                    assert!(l.text_box_text.write(b, GAME_TEXT));
                }
            }
        };
        let text = |i: u64| l.text_box_text.read(part(i) + l.part_text_boxes).unwrap();
        *lock() = State { want: None, written: None, bufs: [BUFS, BUFS + BUF], shown_in: None };
        set_entry(Some("Story"));
        // (no save: New Game and Options; the entry in slot 02)
        make(2);
        tick(&mut Panes, SCREEN);
        assert_eq!(lock().shown_in, Some((SCREEN, 2)));
        assert_eq!(text(2), BUFS);
        let seen = |i: u64| PANE_FLAGS.read(pane(i)).unwrap() & layout::ROW_SHOWN != 0;
        assert!(seen(2) && !seen(3), "its row shown, and no other");
        assert!(shown() && !focused(), "another row has the focus");
        assert!(layout::BUTTON_STATE.write(button(2), layout::BUTTON_FOCUSED));
        tick(&mut Panes, SCREEN);
        assert!(focused(), "its button has it");
        assert!(layout::BUTTON_STATE.write(button(2), 1));
        // (another text, written beside the one shown, then pointed at)
        set_entry(Some("Story, hard"));
        tick(&mut Panes, SCREEN);
        assert!(!focused(), "and lost it");
        assert_eq!(text(2), BUFS + BUF);
        assert_eq!(l.text_box_bytes.read(part(2) + l.part_text_boxes), Some(11));
        // (the same list after a stall)
        LIST_AT.store(i64::MIN / 2, Ordering::Relaxed);
        tick(&mut Panes, SCREEN);
        assert_eq!(lock().shown_in, Some((SCREEN, 2)), "a stall leaves the entry in its slot");
        assert_eq!(PANE_FLAGS.read(pane(3)), Some(0));
        // (a save made, back at the title: Continue, New Game and Options, at the same address)
        LIST_AT.store(i64::MIN / 2, Ordering::Relaxed);
        make(3);
        tick(&mut Panes, SCREEN);
        assert_eq!(text(2), GAME_TEXT, "Options keeps its own text");
        assert_eq!(lock().shown_in, Some((SCREEN, 3)));
        assert!(text(3) == BUFS || text(3) == BUFS + BUF, "the entry under it");
        assert_eq!(layout::PANE_Y.read(pane(3)), Some(-60.0), "a row's step under Options");
        // (the same with no moment without a list between the two)
        make(2);
        tick(&mut Panes, SCREEN);
        assert_eq!(lock().shown_in, Some((SCREEN, 2)));
        make(3);
        tick(&mut Panes, SCREEN);
        assert_eq!(text(2), GAME_TEXT, "Options keeps its own text, the new list there at once");
        assert_eq!(lock().shown_in, Some((SCREEN, 3)));
        // (a row more of the game's in the same list: the entry's old row is not left behind)
        make(2);
        tick(&mut Panes, SCREEN);
        assert!(PANE_FLAGS.write(pane(3), layout::ROW_SHOWN) && seen(2));
        tick(&mut Panes, SCREEN);
        assert!(!seen(2) && !shown() && lock().shown_in.is_none(), "every slot after it the game's: hidden");
        make(3);
        tick(&mut Panes, SCREEN);
        assert!(seen(3) && shown());
        // (the last slot, never the game's: its text written over, it is the entry's still)
        for k in 0..layout::TEXT_BOXES {
            assert!(l.text_box_text.write(part(3) + l.part_text_boxes + k * l.text_box_size, GAME_TEXT));
        }
        tick(&mut Panes, SCREEN);
        assert!(seen(3) && shown() && text(3) != GAME_TEXT, "its label written again");
        // (a text that cannot be written: no row without its label)
        let bufs = std::mem::replace(&mut lock().bufs, [0x10, 0x10]);
        lock().written = None;
        for k in 0..layout::TEXT_BOXES {
            assert!(l.text_box_text.write(part(3) + l.part_text_boxes + k * l.text_box_size, 0x10));
        }
        tick(&mut Panes, SCREEN);
        assert!(!seen(3) && !shown() && !focused(), "its row hidden again");
        lock().bufs = bufs;
        // (no text box of the game's class in the slot: its row stays the game's, hidden)
        make(2);
        for k in 0..layout::TEXT_BOXES {
            let b = part(2) + l.part_text_boxes + k * l.text_box_size;
            assert!(crate::mem::write::<u64>(b, 0, VTABLE + 0x40));
        }
        assert!(layout::BUTTON_STATE.write(button(2), layout::BUTTON_FOCUSED));
        tick(&mut Panes, SCREEN);
        assert!(!seen(2) && !shown() && !focused() && lock().shown_in.is_none(), "no row without a label");
        assert_eq!(layout::PANE_Y.read(pane(2)), Some(0.0), "nor moved");
        assert!(layout::BUTTON_STATE.write(button(2), 1));
        make(3);
        tick(&mut Panes, SCREEN);
        assert!(seen(3) && shown(), "shown once it can be");
        set_entry(None);
        tick(&mut Panes, SCREEN);
        assert!((0..3).all(seen) && !seen(3) && !shown(), "removed: its row hidden, the game's as they were");
        *lock() = State { want: None, written: None, bufs: [0; 2], shown_in: None };
    }
}
