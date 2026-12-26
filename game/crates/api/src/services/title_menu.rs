//! `game.titleMenu` (permission `ui.titlemenu`): the title screen's Continue taken over by a mod, over
//! [`game_core::title_menu`], whose sites note its presses and answer it for a load; the services' frame hands each
//! press to its button's `pressed`, and gives the button back when the player takes the permission away. And a mod's
//! own entry in the title's list ([`entry`]).

pub(crate) mod entry;

use game_core::title_menu;
use game_sites::MainThread;

use crate::bindings::{
    EventId, GameMode, GameTitleMenuApi, HandleType, Permission, TitleButton, TitleEntry, TitleMenuButtonApi,
    TitleMenuPress,
};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::script::ScriptHost;
use crate::value::{Handle, ToValue};

use super::Services;
use super::slots::Slots;

/// The button taken over: one, Continue.
pub(crate) struct TitleMenuService {
    buttons: Slots<LiveKey>,
    taken: Option<(ModId, Handle)>,
}

impl Default for TitleMenuService {
    fn default() -> Self {
        Self { buttons: Slots::new(HandleType::TitleMenuButton, 1), taken: None }
    }
}

/// [`game_core::title_menu::Route`].
fn route(graph: &[u8]) -> Option<(usize, u32)> {
    content::ainb::title::continue_route(graph).ok()
}

/// The game side's key of a handle (never 0: a handle's generation never is).
fn key_of(h: Handle) -> u64 {
    u64::from(h.id) << 32 | u64::from(h.generation)
}

impl Services {
    /// The button given back when its mod no longer holds the permission: called each frame, and as soon as the
    /// player's switches are applied.
    pub(crate) fn title_menu_check(&mut self) {
        // (a mod's own entry too, with the buttons it kept from the game)
        if let Some(owner) = self.title_entry.get_mut().owner().cloned()
            && !self.holds_p(&owner, Permission::UiTitlemenu)
        {
            self.title_entry_let_go(&owner);
        }
        let Some((id, h)) = self.title_menu.get_mut().taken.clone() else { return };
        if !self.holds_p(&id, Permission::UiTitlemenu)
            && let Some(live) = self.title_button_give(&id, h)
        {
            self.live_end(live);
        }
    }

    /// The player switched `permission` of `id` off in the Mods tab: the button goes back there and then, before the
    /// switch is applied to the running mod at the next frame, so no load asked for is answered in between.
    pub(crate) fn title_menu_revoked(&mut self, id: &str, permission: &str) {
        if permission != Permission::UiTitlemenu.name() {
            return;
        }
        if let Some(owner) = self.title_entry.get_mut().owner().cloned()
            && owner.as_str() == id
        {
            self.title_entry_let_go(&owner);
        }
        let Some((owner, h)) = self.title_menu.get_mut().taken.clone() else { return };
        if owner.as_str() == id
            && let Some(live) = self.title_button_give(&owner, h)
        {
            self.live_end(live);
        }
    }

    /// A load asked for goes on, and the presses since the last frame go to the button.
    pub(crate) fn title_menu_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        self.title_menu_check();
        let Some(h) = self.title_menu.get_mut().taken.as_ref().map(|t| t.1) else { return };
        if self.game_mode() == GameMode::Title {
            title_menu::step(&mut game_core::call::OwnThread);
        } else {
            title_menu::forget();
        }
        let frame = self.frame_no();
        for _ in 0..title_menu::presses(key_of(h)) {
            let payload = TitleMenuPress { frame }.to_value();
            scripts.fire_handle(main, self, EventId::TitleMenuButtonPressed as u16, h, &payload);
        }
    }

    /// The button given back: its live effect's key, if it was the mod's.
    fn title_button_give(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut t = self.title_menu.borrow_mut();
        let live = t.buttons.remove(id, h)?;
        t.taken = None;
        title_menu::release(key_of(h));
        Some(live)
    }
}

impl GameTitleMenuApi for Services {
    fn replace_button(&self, cx: &mut CallCx<'_>, _button: TitleButton) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let taken = || ApiError::limit("the title screen's Continue is taken already");
        let live = self.live_key();
        let h = {
            let mut t = self.title_menu.borrow_mut();
            let h = t.buttons.insert(&id, live).ok_or_else(taken)?;
            if !title_menu::take(title_menu::Owner { key: key_of(h), route }) {
                t.buttons.remove(&id, h);
                return Err(taken());
            }
            t.taken = Some((id.clone(), h));
            h
        };
        let owner = id.clone();
        self.live_hold(main, &id, live, "the title screen's Continue (game.titleMenu)".into(), move |s, _| {
            s.title_button_give(&owner, h);
        });
        Ok(h)
    }

    // ---- a mod's own entry (entry) ----

    fn set_entry(&self, cx: &mut CallCx<'_>, label: &str) -> ApiResult<bool> {
        let n = label.chars().count();
        if n == 0 || n > entry::LABEL_CHARS || label.chars().any(char::is_control) {
            return Err(ApiError::argument("label: 1 to 60 characters, with no control characters"));
        }
        let mut t = self.title_entry.borrow_mut();
        if t.owner().is_some_and(|o| o != cx.mod_id) {
            return Ok(false);
        }
        if t.entry.as_ref().is_none_or(|(_, l)| l != label) {
            t.entry = Some((cx.mod_id.clone(), label.to_owned()));
            game_core::title_menu::entry::set_entry(Some(label));
        }
        Ok(true)
    }

    fn remove_entry(&self, cx: &mut CallCx<'_>) -> ApiResult<()> {
        self.title_entry_gone(cx.mod_id);
        Ok(())
    }

    fn set_capture(&self, cx: &mut CallCx<'_>, capture: bool) -> ApiResult<()> {
        let mut t = self.title_entry.borrow_mut();
        if t.owner() == Some(cx.mod_id) {
            // (only while it has the focus: the capture is for a choice made on it)
            t.capture = capture && t.focused;
        }
        Ok(())
    }

    fn entry(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<TitleEntry>> {
        let t = self.title_entry.borrow();
        Ok(t.entry.as_ref().filter(|(o, _)| o == cx.mod_id).map(|(_, label)| TitleEntry {
            label: label.clone(),
            shown: game_core::title_menu::entry::shown(),
            focused: t.focused,
            capture: t.capture,
        }))
    }
}

impl TitleMenuButtonApi for Services {
    fn load(&self, cx: &mut CallCx<'_>, button: Handle, slot: i64) -> ApiResult<()> {
        cx.main()?;
        let slot = u32::try_from(slot)
            .ok()
            .filter(|&s| s < crate::save_start::QUEST_SLOTS)
            .ok_or_else(|| ApiError::argument("a save slot is 0 to 49"))?;
        if self.title_menu.borrow().buttons.get(cx.mod_id, button).is_none() {
            return Err(ApiError::stale("title menu button"));
        }
        if !self.holds_p(cx.mod_id, Permission::UiTitlemenu) {
            return Err(ApiError::permission(Permission::UiTitlemenu.name()));
        }
        if self.game_mode() != GameMode::Title {
            return Err(ApiError::context("a save is loaded from the title screen"));
        }
        if !title_menu::load(slot) {
            return Err(ApiError::context("a save is loaded after the player has chosen the button on the title"));
        }
        Ok(())
    }

    fn release(&self, cx: &mut CallCx<'_>, button: Handle) -> ApiResult<()> {
        cx.main()?;
        self.live_end(self.title_button_give(cx.mod_id, button));
        Ok(())
    }
}
