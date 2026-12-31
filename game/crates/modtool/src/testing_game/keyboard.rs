//! The fake game's software keyboard (`longshot/keyboard-host`): the game's own rules ([`keyboard::Desk`]) over the
//! question a test asks (`game.keyboard`).

use std::cell::RefCell;

use keyboard::{Answer, Ask, Checked, Desk, Refused};
use serde_json::{Value as J, json};

thread_local! {
    static DESK: RefCell<Desk> = RefCell::default();
}

/// The host part.
pub struct Fake;

impl api::services::host::KeyboardHost for Fake {
    fn with(&self, f: &mut dyn FnMut(&mut Desk)) {
        DESK.with_borrow_mut(f);
    }
}

/// Nothing asked: a new session's.
pub fn reset() {
    DESK.take();
}

/// `game.keyboard.ask(ask)`: false while another question is open.
pub fn ask(a: &J) -> Result<J, String> {
    let text = |k: &str| a[k].as_str().unwrap_or("").to_owned();
    let number = |k: &str| a[k].as_u64().and_then(|n| usize::try_from(n).ok());
    let on = |k: &str| a[k] == true;
    let ask = Ask {
        header: text("header"),
        sub: text("sub"),
        guide: text("guide"),
        initial: text("initial"),
        ok: text("ok"),
        least: number("least").unwrap_or(0),
        most: number("most").unwrap_or(500),
        digits: on("digits"),
        password: on("password"),
        lines: on("lines"),
        refused: Refused(if on("noSpace") { Refused::SPACE } else { 0 }),
    };
    Ok(json!(DESK.with_borrow_mut(|d| {
        let took = d.ask(ask);
        if took && on("steam") {
            d.set_steam(true);
        }
        took
    })))
}

/// `game.keyboard.answer(says)`: the player's answer, null while there is none. A text is checked as `says` has it
/// (`{ bad }` or `{ sure }`, a message): the question then stays; else it is closed.
pub fn answer(says: &J) -> J {
    DESK.with_borrow_mut(|d| {
        let Some(answer) = d.taken() else { return J::Null };
        let said = |k: &str| says[k].as_str().map(str::to_owned);
        let found = said("bad").map(Checked::Bad).or_else(|| said("sure").map(Checked::Sure));
        let out = match (answer, found) {
            (Answer::Text(text), Some(found)) => {
                d.checked(found);
                return json!({ "text": text, "taken": false });
            }
            (Answer::Text(text) | Answer::Sure(text), _) => json!({ "text": text, "taken": true }),
            (Answer::Cancelled, _) => json!({ "text": null, "taken": true }),
        };
        d.close();
        out
    })
}
