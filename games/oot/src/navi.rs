//! `longshot/navi` (navi.toml): Navi's voice, one of her lines played at a mod's ask.

use std::cell::RefCell;
use std::collections::HashMap;

use api::bindings::{GameMode, NaviApi, NaviSayOptions};
use api::call::{CallCx, ModId};
use api::error::{ApiError, ApiResult};
use api::services::{GameService, Services};

#[cfg(not(any(test, feature = "fake")))]
use game_core::map::{navi_lines as lines, navi_say as say};
#[cfg(any(test, feature = "fake"))]
use testing::{lines, say};

/// A mod's lines are this far apart at least, in nanoseconds.
const GAP_NS: i64 = 2_000_000_000;

/// The service: when each mod's last line was, on the host's clock.
#[derive(Default)]
pub struct Navi(RefCell<HashMap<ModId, i64>>);

impl GameService for Navi {
    fn mod_stopped(&self, id: &ModId) {
        self.0.borrow_mut().remove(id);
    }
}

impl NaviApi for Navi {
    fn lines(&self, _services: &Services, cx: &mut CallCx<'_>) -> ApiResult<Vec<String>> {
        cx.main()?;
        Ok(lines())
    }

    fn say(&self, services: &Services, cx: &mut CallCx<'_>, line: &str, options: &NaviSayOptions) -> ApiResult<bool> {
        cx.main()?;
        if !lines().iter().any(|l| l == line) {
            return Err(ApiError::unknown_name("naviLines", line));
        }
        let now = host_sys::time::now_ns();
        let mut said = self.0.borrow_mut();
        if services.game_mode() != GameMode::Play || said.get(cx.mod_id).is_some_and(|&t| now - t < GAP_NS) {
            return Ok(false);
        }
        let played = say(line, options.if_idle == Some(true));
        if played {
            said.insert(cx.mod_id.clone(), now);
        }
        Ok(played)
    }
}

/// Her voice in the fake game, which a mod's test gives its lines and asks what she said.
#[cfg(any(test, feature = "fake"))]
pub mod testing {
    use std::cell::RefCell;

    use serde_json::{Value, json};

    /// The lines until a test gives others.
    const LINES: [&str; 4] = ["hey", "listen", "look", "watchOut"];

    #[derive(Default)]
    struct Voice {
        lines: Option<Vec<String>>,
        said: Vec<Value>,
    }

    thread_local! {
        static VOICE: RefCell<Voice> = RefCell::default();
    }

    pub(super) fn lines() -> Vec<String> {
        VOICE.with_borrow(|v| v.lines.clone().unwrap_or_else(|| LINES.map(str::to_owned).to_vec()))
    }

    pub(super) fn say(line: &str, if_idle: bool) -> bool {
        VOICE.with_borrow_mut(|v| v.said.push(json!({ "line": line, "ifIdle": if_idle })));
        true
    }

    /// Her voice as at the start.
    pub fn reset() {
        VOICE.take();
    }

    /// `game.map.naviLines(lines)`: her lines from now on.
    pub fn set_lines(lines: &Value) {
        let lines = lines.as_array().into_iter().flatten().filter_map(|l| l.as_str().map(str::to_owned)).collect();
        VOICE.with_borrow_mut(|v| v.lines = Some(lines));
    }

    /// `game.map.naviSaid`: what she was asked to say, in order: `{ line, ifIdle }`.
    pub fn said() -> Value {
        VOICE.with_borrow(|v| Value::Array(v.said.clone()))
    }
}
