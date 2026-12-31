//! `longshot/keyboard-host`: the console's software keyboard as a game asks for it, for the system mod that draws it
//! (`system/keyboard`, TypeScript), over [`keyboard::Desk`] through the host part [`super::host::KeyboardHost`] that
//! `longshot-game` gives. Its permission is the Insert menu's, `settings.host`: a system mod's alone.

use game_sites::MainThread;
use keyboard::{Desk, Problem};
use serde_json::json;

use crate::bindings::{KeyboardHostApi, KeyboardHostChanged, Permission};
use crate::call::CallCx;
use crate::error::ApiResult;
use crate::script::ScriptHost;
use crate::value::{Json, ToValue};

use super::Services;

impl Services {
    /// `f` over the keyboard; `None` with no game behind.
    fn desk<R>(&self, f: impl FnOnce(&mut Desk) -> R) -> Option<R> {
        let host = self.hosts.borrow().keyboard.clone()?;
        let (mut f, mut out) = (Some(f), None);
        host.with(&mut |d| out = f.take().map(|f| f(d)));
        out
    }

    pub(crate) fn keyboard_host_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        if !self.held_by_any_p(Permission::SettingsHost) {
            return;
        }
        let Some((serial, asked)) = self.desk(|d| (d.serial(), d.asked().is_some())) else { return };
        if self.keyboard_told.replace(serial) != serial
            && let Some(n) = super::event_number("keyboardHost.changed")
        {
            scripts.fire(main, self, n, &KeyboardHostChanged { asked }.to_value(), None);
        }
    }
}

impl KeyboardHostApi for Services {
    fn state(&self, _cx: &mut CallCx<'_>) -> ApiResult<Json> {
        let state = self.desk(|d| {
            d.see();
            let (id, steam) = (d.id(), d.steam());
            d.asked().map(|(a, said)| {
                json!({
                    "asked": {
                        "id": id,
                        "header": a.header, "sub": a.sub, "guide": a.guide, "initial": a.initial, "ok": a.ok,
                        "least": a.least, "most": a.most, "digits": a.digits, "password": a.password, "lines": a.lines,
                    },
                    "steam": steam,
                    "said": said.map(|s| json!({ "text": s.text, "question": s.question })),
                })
            })
        });
        Json::from_value(&state.flatten().unwrap_or_else(|| json!({ "asked": null, "steam": false, "said": null })))
    }

    fn problem(&self, _cx: &mut CallCx<'_>, text: &str) -> ApiResult<String> {
        let found = self.desk(|d| d.asked().and_then(|(a, _)| a.problem(text))).flatten();
        Ok(match found {
            None => String::new(),
            Some(Problem::Short) => "short".into(),
            Some(Problem::Long) => "long".into(),
            Some(Problem::Character(c)) => c.into(),
        })
    }

    fn accept(&self, _cx: &mut CallCx<'_>, text: &str) -> ApiResult<bool> {
        Ok(self.desk(|d| d.accept(text)).unwrap_or(false))
    }

    fn cancel(&self, _cx: &mut CallCx<'_>) -> ApiResult<bool> {
        Ok(self.desk(Desk::cancel).unwrap_or(false))
    }

    fn own_keys(&self, _cx: &mut CallCx<'_>) -> ApiResult<()> {
        self.desk(|d| d.set_steam(false));
        Ok(())
    }

    fn go_on(&self, _cx: &mut CallCx<'_>, yes: bool) -> ApiResult<bool> {
        Ok(self.desk(|d| d.go_on(yes)).unwrap_or(false))
    }
}
