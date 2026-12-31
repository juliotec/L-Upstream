//! `game.skipPrompt`: the game's skip prompt over a mod's cutscene, shown and answered with the game's own buttons
//! (`game_api::SkipPromptGame`, a game's own: its screen; `game_api::skip_prompt`: the input). Prompts are counted here, all mods together; while
//! one is open, each frame reads the player's buttons as the player holds them (before any mod's filter: a scene keeps
//! the controller from the game) and steps the controller's input: the top face button shows the prompt, Plus while
//! it shows skips. With Debug > Skip cinematics on (the developer mod's `skip_cinematics`), the prompts skip by
//! themselves once open for the grace that setting leaves the game's own events (`SkipPromptGame::skips_after`), so a
//! mod's scene follows the player's setting as the game's do. While the prompt shows, Plus is its own: the input
//! service keeps it from the game (`Services::skip_prompt_takes`), and a press of it until it is let go, or the skip
//! would open the pause menu too. A skip fires every open prompt's `skipped` and closes
//! them; the last prompt closed takes the screen away.

use game_api::skip_prompt::{Prompt, Step};
use game_sites::MainThread;
use host_sys::input::PadRead;

use crate::bindings::{EventId, GameMode, HandleType, Permission, SkipPromptApi, SkipPromptEvent};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::script::ScriptHost;
use crate::value::{Handle, ToValue};

use super::Services;
use super::slots::Slots;

/// Prompts open at once, all mods together.
pub const PROMPTS_MAX: usize = 8;

/// The player's buttons the prompt answers (the API's order, `PadButton`): the top face button, Plus.
const SHOW_BUTTON: u32 = 1 << 2;
const SKIP_BUTTON: u32 = 1 << 8;

pub(crate) struct SkipPrompts {
    open: Slots<LiveKey>,
    input: Prompt,
    /// The screen shown by this (to be taken away when the prompts close).
    shown: bool,
    /// The screen shown is a closed prompt's: another opened before a frame took it away.
    left_over: bool,
    /// The two buttons as the controller's last good read had them (the top face button, Plus), `None` before one.
    held: Option<(bool, bool)>,
    /// Plus is kept from the game: the prompt shows, or a Plus down while it was kept is not let go yet.
    keeps: bool,
}

impl Default for SkipPrompts {
    fn default() -> Self {
        Self {
            open: Slots::new(HandleType::SkipPrompt, PROMPTS_MAX),
            input: Prompt::default(),
            shown: false,
            left_over: false,
            held: None,
            keeps: false,
        }
    }
}

impl SkipPrompts {
    /// The two buttons now, before any mod's filter: a torn read keeps the last good one's, and the first good read is
    /// where the presses start from (a button already down is held, not pressed).
    fn buttons(&mut self, read: PadRead) -> (bool, bool) {
        match read {
            PadRead::Read(p) => {
                let now = (p.buttons & SHOW_BUTTON != 0, p.buttons & SKIP_BUTTON != 0);
                if self.held.is_none() {
                    self.input.hold(now.0, now.1);
                }
                self.held = Some(now);
                now
            }
            PadRead::NotYet => {
                self.held = None;
                (false, false)
            }
            PadRead::Torn => self.held.unwrap_or_default(),
        }
    }

    /// The buttons kept from the game from now until the next frame, before this frame's step: Plus from the press that
    /// shows the prompt for as long as it shows, then while a Plus down since then is still held, whatever closed the
    /// prompt (let through there, the game would take it as pressed anew).
    fn takes(&mut self, read: PadRead, playing: bool) -> u32 {
        let open = self.open.iter().next().is_some();
        let (show, skip) = self.buttons(read);
        self.keeps = (open && playing && self.input.shows_with(show)) || (self.keeps && skip);
        if self.keeps { SKIP_BUTTON } else { 0 }
    }

    /// The first prompt opens: nothing shown (the screen of one closed since the last frame is left over), and the
    /// buttons down now are held.
    fn begin(&mut self, read: PadRead) {
        self.left_over = self.shown;
        self.held = None;
        let (show, skip) = self.buttons(read);
        self.input.reset(show, skip);
    }

    /// The screen no longer this one's, and what that asks for: its close, once, when a prompt here showed it (one the
    /// game shows is the game's to close). An event of the game's that begins under it may want its own prompt on that
    /// screen: its controller opens it again at its next update (the game's own `skip_prompt`), so the close costs it
    /// nothing, whatever the player pressed.
    fn take_away(&mut self) -> Step {
        if std::mem::take(&mut self.shown) { Step::Hide } else { Step::Stay }
    }

    /// Before a frame's input: the screen of prompts all closed, taken away, also when another opened since.
    fn closed(&mut self) -> Step {
        let left_over = std::mem::take(&mut self.left_over);
        if left_over || self.open.iter().next().is_none() { self.take_away() } else { Step::Stay }
    }

    /// One frame while a prompt is open: what to do, and whether Skip cinematics (`auto`: after how long) did it. Out of play the
    /// screen goes and the input starts over, so nothing skips a scene without the prompt on the screen: not a Plus
    /// after a menu, nor the Plus that closed it.
    fn frame(&mut self, read: PadRead, playing: bool, auto: Option<f64>, dt: f64) -> (Step, bool) {
        let (show, skip) = self.buttons(read);
        if !playing {
            self.input.reset(show, skip);
            return (self.take_away(), false);
        }
        if self.input.skips_by_itself(auto, dt) {
            self.input.reset(show, skip);
            return (Step::Skipped, true);
        }
        match self.input.step(show, skip, dt) {
            Step::Hide => (self.take_away(), false),
            step => (step, false),
        }
    }

    /// What the game answered to showing the screen: not shown, the input starts over (Plus skips only while the
    /// player sees it).
    fn showed(&mut self, shown: bool) {
        self.shown = shown;
        if !shown {
            let (show, skip) = self.held.unwrap_or_default();
            self.input.reset(show, skip);
        }
    }
}

impl Services {
    /// The screen closed ([`Step::Hide`]); any other step, nothing.
    fn skip_prompt_screen(&self, main: &MainThread, step: Step) {
        if step == Step::Hide {
            self.game.skip_prompt.hide(main);
        }
    }

    /// `game.skipPrompt`.
    pub(crate) fn skip_prompt_open(&self, cx: &CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        if !self.game.skip_prompt.available() {
            return Err(ApiError::not_available("game.skipPrompt"));
        }
        if self.game_mode() != GameMode::Play {
            return Err(ApiError::context("a skip prompt is opened in play (over the mod's scene)"));
        }
        let id = cx.mod_id.clone();
        let h = {
            let mut s = self.skip_prompts.borrow_mut();
            if s.open.iter().count() == 0 {
                s.begin(host_sys::input::pad_read());
            }
            let Some(h) = s.open.insert(&id, LiveKey::default()) else {
                return Err(ApiError::limit(format!(
                    "{PROMPTS_MAX} skip prompts are open at once, all mods together: close one first"
                )));
            };
            h
        };
        let owner = id.clone();
        let key =
            self.live_add(main, &id, "the game's skip prompt over a scene (game.skipPrompt)".into(), move |s, _| {
                s.skip_prompt_give(&owner, h);
            });
        if let Some(k) = self.skip_prompts.borrow_mut().open.get_mut(&id, h) {
            *k = key;
        }
        Ok(h)
    }

    /// Whether the prompts need the player's buttons watched: one is open, or a Plus it kept is not let go yet.
    pub(crate) fn skip_prompts_listen(&mut self) -> bool {
        let s = self.skip_prompts.get_mut();
        s.keeps || s.open.iter().next().is_some()
    }

    /// The buttons the prompts keep from the game this frame (the input service's, before [`Self::skip_prompt_step`]).
    /// With none open and no Plus kept, nothing is read.
    pub(crate) fn skip_prompt_takes(&mut self) -> u32 {
        if !self.skip_prompts_listen() {
            return 0;
        }
        let playing = self.game_mode() == GameMode::Play;
        self.skip_prompts.get_mut().takes(host_sys::input::pad_read(), playing)
    }

    fn skip_prompt_give(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        self.skip_prompts.borrow_mut().open.remove(id, h)
    }

    /// Once a frame, in the acquire phase (the game's own thread): the controller's input stepped while a prompt is
    /// open, the screen shown or taken away, and a skip told to every open prompt; with none open, the screen this
    /// showed taken away.
    pub(crate) fn skip_prompt_step(&mut self, main: &MainThread, dt: f64, scripts: &mut dyn ScriptHost) {
        let mut open: Vec<(ModId, Handle)> =
            self.skip_prompts.borrow().open.iter().map(|(h, id, _)| (id.clone(), h)).collect();
        // (a permission taken back holds from the frame it is: that mod's prompt closes)
        open.retain(|(id, h)| {
            let holds = self.holds_p(id, Permission::CameraWrite);
            if !holds && let Some(key) = self.skip_prompt_give(id, *h) {
                self.live_end(key);
            }
            holds
        });
        if open.is_empty() && !self.skip_prompts.borrow().shown {
            return;
        }
        let playing = self.game_mode() == GameMode::Play;
        let closed = self.skip_prompts.borrow_mut().closed();
        self.skip_prompt_screen(main, closed);
        if open.is_empty() {
            return;
        }
        let (step, by_itself) = self.skip_prompts.borrow_mut().frame(
            host_sys::input::pad_read(),
            playing,
            self.game.skip_prompt.skips_after(),
            dt,
        );
        match step {
            Step::Stay | Step::Hide => self.skip_prompt_screen(main, step),
            Step::Show => {
                let shown = self.game.skip_prompt.show(main);
                if !shown {
                    host_sys::log::warn("mods: the game's skip prompt is not there to show (its screen not found)");
                }
                self.skip_prompts.borrow_mut().showed(shown);
            }
            Step::Skipped => {
                let screen = self.skip_prompts.borrow_mut().take_away();
                self.skip_prompt_screen(main, screen);
            }
        }
        if step == Step::Skipped {
            let frame = self.frame_no();
            let mods = open.iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>().join(", ");
            host_sys::log::info(&if by_itself {
                format!("mods: Skip cinematics skipped the scene of {mods} (the game's skip prompt, after its grace)")
            } else {
                format!("mods: the player skipped the scene of {mods} (the game's skip prompt)")
            });
            for (id, h) in &open {
                scripts.fire_handle(
                    main,
                    self,
                    EventId::SkipPromptSkipped as u16,
                    *h,
                    &SkipPromptEvent { frame }.to_value(),
                );
                if let Some(key) = self.skip_prompt_give(id, *h) {
                    self.live_end(key);
                }
            }
        }
    }
}

impl SkipPromptApi for Services {
    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        cx.main()?;
        if let Some(key) = self.skip_prompt_give(cx.mod_id, this) {
            self.live_end(key);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 30.0;

    fn read(buttons: u32) -> PadRead {
        PadRead::Read(host_sys::input::Pad { connected: 1, buttons, ..Default::default() })
    }

    /// A prompt opened with nothing down, then shown by the top face button.
    fn shown() -> SkipPrompts {
        let mut s = SkipPrompts::default();
        s.begin(read(0));
        assert_eq!(s.frame(read(SHOW_BUTTON), true, None, DT), (Step::Show, false));
        s.showed(true);
        s
    }

    #[test]
    fn a_menu_over_the_prompt_takes_its_state_too() {
        let mut s = shown();
        assert_eq!(s.frame(read(0), false, None, DT).0, Step::Hide, "the map opened: the screen goes");
        assert_eq!(s.frame(read(0), false, None, DT).0, Step::Stay, "taken away once");
        assert_eq!(s.frame(read(0), true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(SKIP_BUTTON), true, None, DT).0, Step::Stay, "back in play, Plus alone skips nothing");
        // (the Plus that closed the menu, still down in the first frame back)
        let mut s = shown();
        assert_eq!(s.frame(read(SKIP_BUTTON), false, None, DT).0, Step::Hide);
        assert_eq!(s.frame(read(SKIP_BUTTON), true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(0), true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(SHOW_BUTTON), true, None, DT).0, Step::Show, "it shows again when asked");
        s.showed(true);
        assert_eq!(s.frame(read(SKIP_BUTTON), true, None, DT).0, Step::Skipped);
    }

    #[test]
    fn a_screen_the_game_did_not_show_skips_nothing() {
        let mut s = SkipPrompts::default();
        s.begin(read(0));
        assert_eq!(s.frame(read(SHOW_BUTTON), true, None, DT).0, Step::Show);
        s.showed(false);
        assert_eq!(s.frame(read(SHOW_BUTTON | SKIP_BUTTON), true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(0), true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(SHOW_BUTTON), true, None, DT).0, Step::Show, "asked for again");
    }

    #[test]
    fn a_torn_read_is_no_press_and_the_first_read_is_the_start() {
        let mut s = SkipPrompts::default();
        s.begin(read(SKIP_BUTTON));
        assert_eq!(s.frame(read(SKIP_BUTTON | SHOW_BUTTON), true, None, DT).0, Step::Show);
        s.showed(true);
        assert_eq!(s.frame(PadRead::Torn, true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(SKIP_BUTTON), true, None, DT).0, Step::Stay, "Plus was held all along");
        assert_eq!(s.frame(read(0), true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(SKIP_BUTTON), true, None, DT).0, Step::Skipped);
        // (nothing watched the controller before: the button down at its first read is held)
        let mut s = SkipPrompts::default();
        s.begin(PadRead::NotYet);
        assert_eq!(s.frame(PadRead::NotYet, true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(SHOW_BUTTON), true, None, DT).0, Step::Stay, "held before it was watched");
        assert_eq!(s.frame(read(0), true, None, DT).0, Step::Stay);
        assert_eq!(s.frame(read(SHOW_BUTTON), true, None, DT).0, Step::Show);
    }

    #[test]
    fn skip_cinematics_skips_by_itself_in_play_only() {
        let mut s = SkipPrompts::default();
        s.begin(read(0));
        assert_eq!(s.frame(read(0), false, Some(0.75), 10.0), (Step::Stay, false), "a menu's time does not count");
        assert_eq!(s.frame(read(0), true, Some(0.75), 0.1), (Step::Stay, false));
        assert_eq!(s.frame(read(0), true, Some(0.75), 10.0), (Step::Skipped, true));
    }
}
