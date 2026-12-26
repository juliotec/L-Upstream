//! `game.titleMenu`'s entry (permission `ui.titlemenu`): an entry of a mod's own in the title screen's list, and the
//! presses it gets. The list shows it and says whether it has the focus (`game_core::title_menu::entry`, from the menu
//! screens' update); this side holds whose entry it is, its label and its capture, keeps the entry's buttons from the
//! game through the input service's set (`InputService::title_take`, so the two never publish over each other), and
//! hands the presses and the focus's changes to the entry's mod at the acquire phase, after the input's events.
//!
//! The list has one place: the first mod to set an entry has it until it removes it or stops.

use game_sites::MainThread;

use crate::bindings::{TitleEntryButton, TitleEntryFocus, TitleEntryPress};
use crate::call::ModId;
use crate::script::ScriptHost;
use crate::value::ToValue;

use crate::services::Services;

/// The API's button bits (`input.pad`'s order): A, B, the d-pad's left, up, right and down.
const A: u32 = 1 << 0;
const B: u32 = 1 << 1;
const LEFT: u32 = 1 << 12;
const UP: u32 = 1 << 13;
const RIGHT: u32 = 1 << 14;
const DOWN: u32 = 1 << 15;
/// How far the left stick goes to count as left, right, up or down.
const STICK: f32 = 0.6;
/// How near its rest the stick comes before a way it was pushed is let go.
const STICK_LET_GO: f32 = 0.3;
/// The longest label, in characters.
pub(super) const LABEL_CHARS: usize = 60;
/// The presses an entry hears, in the order they are told.
const BUTTONS: [(u32, TitleEntryButton); 6] = [
    (A, TitleEntryButton::A),
    (B, TitleEntryButton::B),
    (LEFT, TitleEntryButton::Left),
    (RIGHT, TitleEntryButton::Right),
    (UP, TitleEntryButton::Up),
    (DOWN, TitleEntryButton::Down),
];

/// The entry, and what the step saw last.
#[derive(Debug, Default)]
pub(crate) struct TitleEntryService {
    /// The entry: whose it is, and its label.
    pub(super) entry: Option<(ModId, String)>,
    /// B, up and down come to the mod too.
    pub(super) capture: bool,
    /// It had the focus at the last step.
    pub(super) focused: bool,
    /// The buttons held at the last step (the left stick's ways as the d-pad's).
    pub(super) held: u32,
    /// What this frame's step found, told after the input's events: whose entry it was, its focus when that changed, and
    /// the buttons pressed on it.
    tell: Option<(ModId, Option<bool>, u32)>,
}

/// The left stick's axes (sideways, up and down) the entry keeps from the game with the buttons `take`: those whose ways
/// are its presses.
fn axes(take: u32) -> [bool; 2] {
    [take & (LEFT | RIGHT) != 0, take & (UP | DOWN) != 0]
}

/// The buttons the entry keeps from the game while it has the focus.
fn taken(capture: bool) -> u32 {
    A | LEFT | RIGHT | if capture { B | UP | DOWN } else { 0 }
}

/// The player's buttons now, the left stick's ways as the d-pad's: a way counts from [`STICK`] on, one of `held` until the
/// stick is back within [`STICK_LET_GO`]. None before the game read the controller; `None` for a torn read.
fn buttons_now(held: u32) -> Option<u32> {
    match game_core::pad::last() {
        game_core::pad::PadRead::Read(p) => {
            let [x, y, ..] = p.stick;
            let way = |far: f32, bit: u32| {
                let on = far > if held & bit != 0 { STICK_LET_GO } else { STICK };
                if on { bit } else { 0 }
            };
            Some(p.buttons & 0xffff | way(-x, LEFT) | way(x, RIGHT) | way(y, UP) | way(-y, DOWN))
        }
        game_core::pad::PadRead::NotYet => Some(0),
        game_core::pad::PadRead::Torn => None,
    }
}

impl Services {
    /// The input service watches the controller while a mod has an entry, and until what one kept from the game is let go.
    pub(crate) fn title_entry_wants_pad(&self) -> bool {
        self.title_entry.borrow().entry.is_some() || self.input.borrow().title_take != 0
    }

    /// The acquire phase's step before the input's: the entry's buttons, and the stick's ways that are its presses, kept
    /// from the game while it has the focus; its focus's change and its presses noted for [`Self::title_entry_step`]. What
    /// was kept stays so until it is let go, whatever the mod did on its press (the capture ended, the entry removed, the
    /// mod stopped): the game would read a press of its own in a button still held.
    pub(crate) fn title_entry_take(&mut self) {
        let t = self.title_entry.get_mut();
        t.tell = None;
        let before = self.input.get_mut().title_take;
        // (what is really held, for the stick's slack: with an entry, `before` is the whole set the focus keeps)
        let held = if t.entry.is_some() { t.held } else { before };
        let read = buttons_now(held);
        let Some((owner, _)) = t.entry.clone() else {
            let kept = before & read.unwrap_or(before);
            self.input.get_mut().title_keep(kept, axes(kept));
            return;
        };
        let focused = game_core::title_menu::entry::focused();
        let focus_moved = focused != t.focused;
        if focus_moved {
            t.focused = focused;
            // (the focus lost: the choice the capture held is over)
            if !focused {
                t.capture = false;
            }
        }
        let take = if focused { taken(t.capture) } else { 0 };
        let now = read.unwrap_or(t.held);
        // (a button held as the focus comes was pressed on another row: a press once it is let go and pressed again)
        let pressed = if focus_moved { 0 } else { now & !t.held & take };
        t.held = now;
        if focus_moved || pressed != 0 {
            t.tell = Some((owner, focus_moved.then_some(focused), pressed));
        }
        let kept = take | before & now;
        self.input.get_mut().title_keep(kept, axes(kept));
    }

    /// The acquire phase's step after the input's events: what [`Self::title_entry_take`] noted told to the entry's mod.
    pub(crate) fn title_entry_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        let Some((owner, focus, pressed)) = self.title_entry.get_mut().tell.take() else { return };
        // (told while the entry is still this mod's: a listener, the input's before it too, may have removed it)
        let still = |s: &Self| s.title_entry.borrow().owner() == Some(&owner);
        if let Some(focused) = focus
            && still(self)
            && let Some(n) = crate::services::event_number("game.titleMenu.entryFocusChanged")
        {
            scripts.fire(main, self, n, &TitleEntryFocus { focused }.to_value(), Some(&owner));
        }
        let Some(n) = crate::services::event_number("game.titleMenu.entryPressed") else { return };
        for (bit, button) in BUTTONS {
            if pressed & bit != 0 && still(self) {
                scripts.fire(main, self, n, &TitleEntryPress { button }.to_value(), Some(&owner));
            }
        }
    }

    /// `id`'s entry removed now (it lost `ui.titlemenu`), the buttons it kept from the game given back.
    pub(crate) fn title_entry_let_go(&mut self, id: &ModId) {
        if self.title_entry.get_mut().owner() != Some(id) {
            return;
        }
        self.title_entry_gone(id);
        self.input.get_mut().title_keep(0, [false; 2]);
        host_sys::log::info(&format!("title menu: {id} no longer holds ui.titlemenu: its entry is removed"));
    }

    /// `id`'s entry removed: it asked, or it stopped. Nothing when it has none.
    pub(crate) fn title_entry_gone(&self, id: &ModId) {
        let mut t = self.title_entry.borrow_mut();
        if t.owner() == Some(id) {
            *t = TitleEntryService::default();
            game_core::title_menu::entry::set_entry(None);
        }
    }
}

impl TitleEntryService {
    /// The mod whose entry it is.
    pub(super) fn owner(&self) -> Option<&ModId> {
        self.entry.as_ref().map(|(id, _)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mod that loses `ui.titlemenu` (the player switched it off) loses its entry at once, and the buttons it kept
    /// from the game; another mod's entry is left alone.
    #[test]
    fn an_entry_whose_mod_loses_the_permission_is_removed() {
        host_sys::fake::reset();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let me = ModId::new("local/story");
        s.perms.borrow_mut().started(me.as_str(), crate::perms::Grants::from_names(["ui.titlemenu"]));
        {
            let t = s.title_entry.get_mut();
            t.entry = Some((me.clone(), "Story".into()));
            t.capture = true;
        }
        s.input.get_mut().title_keep(A | B, [true; 2]);
        s.title_menu_revoked("local/other", "ui.titlemenu");
        assert_eq!(s.title_entry.get_mut().owner(), Some(&me), "another mod's switch");
        s.title_menu_revoked(me.as_str(), "ui.titlemenu");
        let t = s.title_entry.get_mut();
        assert!(t.entry.is_none() && !t.capture, "{t:?}");
        let i = s.input.get_mut();
        assert_eq!((i.title_take, i.title_axes), (0, [false; 2]), "its buttons and the stick given back");
        // (the frame's check gives it back too, once the permission is gone)
        {
            let t = s.title_entry.get_mut();
            t.entry = Some((me.clone(), "Story".into()));
        }
        s.perms.borrow_mut().started(me.as_str(), crate::perms::Grants::from_names(["state.read"]));
        s.title_menu_check();
        assert!(s.title_entry.get_mut().entry.is_none());
    }

    /// The list's one place is the first mod's to set an entry, whichever of the two that is, until it removes it or
    /// stops: meanwhile the other's calls change nothing of it.
    #[test]
    fn the_lists_one_place_is_the_first_mods_until_it_removes_its_entry_or_stops() {
        use crate::bindings::GameTitleMenuApi as Api;
        use crate::call::{CallCx, TestHost};
        let main = MainThread::for_tests();
        let (a, b) = (ModId::new("a/x"), ModId::new("b/y"));
        for (first, second) in [(&a, &b), (&b, &a)] {
            host_sys::fake::reset();
            let s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
            let (mut h1, mut h2) = (TestHost::default(), TestHost::default());
            let mut one = CallCx::on_main(&main, first, &mut h1);
            let mut two = CallCx::on_main(&main, second, &mut h2);
            let label = |cx: &mut CallCx<'_>| Api::entry(&s, cx).unwrap().map(|e| e.label);
            assert!(Api::set_entry(&s, &mut one, "First").unwrap());
            assert!(!Api::set_entry(&s, &mut two, "Second").unwrap(), "taken");
            Api::remove_entry(&s, &mut two).unwrap();
            s.title_entry_gone(second);
            assert_eq!((label(&mut one), label(&mut two)), (Some("First".to_owned()), None));
            assert!(Api::set_entry(&s, &mut one, "First, again").unwrap(), "its text changed in place");
            assert_eq!(label(&mut one).as_deref(), Some("First, again"));
            Api::remove_entry(&s, &mut one).unwrap();
            assert!(Api::set_entry(&s, &mut two, "Second").unwrap(), "free once removed");
            s.title_entry_gone(second);
            assert!(Api::set_entry(&s, &mut one, "First").unwrap(), "free once its mod stopped");
        }
    }

    /// The capture is for a choice made on the entry: its own mod turns it on, only while the entry has the focus. A mod
    /// that stops leaves no entry behind.
    #[test]
    fn a_capture_is_the_entrys_own_mods_while_it_has_the_focus() {
        use crate::bindings::GameTitleMenuApi as Api;
        use crate::call::{CallCx, TestHost};
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let (me, other) = (ModId::new("a/x"), ModId::new("b/y"));
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let (mut h1, mut h2) = (TestHost::default(), TestHost::default());
        let mut mine = CallCx::on_main(&main, &me, &mut h1);
        let mut theirs = CallCx::on_main(&main, &other, &mut h2);
        assert!(Api::set_entry(&s, &mut mine, "Story").unwrap());
        Api::set_capture(&s, &mut mine, true).unwrap();
        assert!(!s.title_entry.borrow().capture, "another row has the focus");
        s.title_entry.borrow_mut().focused = true;
        Api::set_capture(&s, &mut theirs, true).unwrap();
        assert!(!s.title_entry.borrow().capture, "another mod's call");
        Api::set_capture(&s, &mut mine, true).unwrap();
        assert!(Api::entry(&s, &mut mine).unwrap().is_some_and(|e| e.capture && e.focused));
        s.mod_stopped(&main, &other);
        assert_eq!(s.title_entry.borrow().owner(), Some(&me), "another mod stopped");
        s.mod_stopped(&main, &me);
        assert!(s.title_entry.borrow().entry.is_none() && !s.title_entry.borrow().capture);
        assert_eq!(game_core::title_menu::entry::wanted(), None, "the list shows none");
    }

    /// A label the list can't show is refused, and changes nothing.
    #[test]
    fn a_label_of_no_text_too_long_or_with_control_characters_is_refused() {
        use crate::bindings::GameTitleMenuApi as Api;
        use crate::call::{CallCx, TestHost};
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let me = ModId::new("a/x");
        let s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &me, &mut h);
        for bad in [String::new(), "é".repeat(LABEL_CHARS + 1), "two\nlines".to_owned()] {
            let refused = Api::set_entry(&s, &mut cx, &bad).err().map(|e| e.class);
            assert_eq!(refused, Some(crate::error::ErrorClass::Argument), "{bad:?}");
        }
        assert!(Api::entry(&s, &mut cx).unwrap().is_none());
        assert!(Api::set_entry(&s, &mut cx, &"é".repeat(LABEL_CHARS)).unwrap());
    }
}
