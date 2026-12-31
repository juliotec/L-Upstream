//! `game.titleMenu` (permission `ui.titlemenu`): the title screen's Continue taken over by a mod, over
//! [`game_api::TitleMenuGame`], which counts its presses and answers it for a load; the services' frame hands each
//! press to its button's `pressed`, and gives the button back when the player takes the permission away. And a mod's
//! own entry in the title's list ([`entry`]) and its own logo, video and music ([`look`]).

pub(crate) mod entry;
pub(crate) mod look;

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
        // (the logo, video and music a mod set too)
        if let Some(holder) = self.title_look.get_mut().holder.clone()
            && !self.holds_p(&holder, Permission::UiTitlemenu)
        {
            self.title_look_let_go(&holder);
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
        if let Some(holder) = self.title_look.get_mut().holder.clone()
            && holder.as_str() == id
        {
            self.title_look_let_go(&holder);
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
        let on_title = self.game_mode() == GameMode::Title;
        let frame = self.frame_no();
        for _ in 0..self.game.title_menu.frame(main, key_of(h), on_title) {
            let payload = TitleMenuPress { frame }.to_value();
            scripts.fire_handle(main, self, EventId::TitleMenuButtonPressed as u16, h, &payload);
        }
    }

    /// The button given back: its live effect's key, if it was the mod's.
    fn title_button_give(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut t = self.title_menu.borrow_mut();
        let live = t.buttons.remove(id, h)?;
        t.taken = None;
        self.game.title_menu.release_button(key_of(h));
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
            if !self.game.title_menu.take_button(key_of(h)) {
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
            self.game.title_menu.set_entry(Some(label));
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
            shown: self.game.title_menu.entry_shown(),
            focused: t.focused,
            capture: t.capture,
        }))
    }

    // ---- a mod's own logo, video and music (look) ----

    fn set_logo(&self, cx: &mut CallCx<'_>, image: &str) -> ApiResult<bool> {
        if !self.title_look.borrow().may(cx.mod_id) || !crate::textures::title_logo_swappable() {
            return Ok(false);
        }
        let png = self.files_now(cx, image)?;
        self.title_logo_show(cx, image, png)
    }

    fn reset_logo(&self, cx: &mut CallCx<'_>) -> ApiResult<()> {
        let mut t = self.title_look.borrow_mut();
        if t.logo && t.holder.as_ref() == Some(cx.mod_id) {
            t.logo = false;
            crate::textures::set_title_logo(None);
            t.settle();
        }
        Ok(())
    }

    fn set_video(&self, cx: &mut CallCx<'_>, video: &str) -> ApiResult<bool> {
        if !self.title_look.borrow().may(cx.mod_id) {
            return Ok(false);
        }
        let file = self.files_host_file(cx, video)?;
        self.title_video_show(cx, video, file)
    }

    fn reset_video(&self, cx: &mut CallCx<'_>) -> ApiResult<()> {
        let mut t = self.title_look.borrow_mut();
        if t.video && t.holder.as_ref() == Some(cx.mod_id) {
            t.video = false;
            if crate::title_media::set_video(None) {
                host_sys::log::info(&format!("title screen: {} put the game's video back", cx.mod_id));
            }
            t.settle();
        }
        Ok(())
    }

    fn set_music(&self, cx: &mut CallCx<'_>, music: &str) -> ApiResult<bool> {
        if !self.title_look.borrow().may(cx.mod_id) {
            return Ok(false);
        }
        let lower = music.to_ascii_lowercase();
        if !lower.ends_with(".ogg") && !lower.ends_with(".wav") {
            return Err(ApiError::argument(format!(
                "{music}: the title's music is an Ogg Vorbis (.ogg) or WAV (.wav) file"
            )));
        }
        let file = self.files_host_file(cx, music)?;
        let Some(title) = self.game.title_menu.music() else {
            host_sys::log::warn(&format!(
                "title screen: {}'s music ({music}) is not played: none is known here",
                cx.mod_id
            ));
            return Ok(false);
        };
        if let Err(e) = crate::title_media::music_replaceable(title) {
            host_sys::log::warn(&format!("title screen: {}'s music ({music}) is not played: {e}", cx.mod_id));
            return Ok(false);
        }
        Ok(self.title_music_play(cx, title, music, file))
    }

    fn reset_music(&self, cx: &mut CallCx<'_>) -> ApiResult<()> {
        let mut t = self.title_look.borrow_mut();
        if t.music && t.holder.as_ref() == Some(cx.mod_id) {
            t.music = false;
            crate::title_media::set_music(None);
            host_sys::log::info(&format!("title screen: {} put the game's music back", cx.mod_id));
            t.settle();
        }
        Ok(())
    }
}

impl TitleMenuButtonApi for Services {
    fn load(&self, cx: &mut CallCx<'_>, button: Handle, slot: i64) -> ApiResult<()> {
        cx.main()?;
        let slot = u32::try_from(slot).map_err(|_| ApiError::argument("a save slot is 0 or more"))?;
        if self.title_menu.borrow().buttons.get(cx.mod_id, button).is_none() {
            return Err(ApiError::stale("title menu button"));
        }
        if !self.holds_p(cx.mod_id, Permission::UiTitlemenu) {
            return Err(ApiError::permission(Permission::UiTitlemenu.name()));
        }
        if self.game_mode() != GameMode::Title {
            return Err(ApiError::context("a save is loaded from the title screen"));
        }
        self.game.title_menu.load(slot).map_err(|e| ApiError::refused("titleMenuButton.load", e))
    }

    fn release(&self, cx: &mut CallCx<'_>, button: Handle) -> ApiResult<()> {
        cx.main()?;
        self.live_end(self.title_button_give(cx.mod_id, button));
        Ok(())
    }
}
