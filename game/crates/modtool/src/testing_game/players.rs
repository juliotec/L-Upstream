//! The fake game's players and their controllers (`longshot/players-host`): the game's own rules ([`players::Seats`]) over
//! the controllers a test opens (`game.players`).

use std::cell::RefCell;

use players::{Ask, Pad, Seats};
use serde_json::{Value as J, json};

thread_local! {
    /// None: a game for one player.
    static SEATS: RefCell<Option<Seats>> = const { RefCell::new(None) };
}

/// The host part.
pub struct Fake;

impl api::services::host::PlayersHost for Fake {
    fn with(&self, f: &mut dyn FnMut(&mut Seats)) {
        SEATS.with_borrow_mut(|s| {
            if let Some(s) = s {
                f(s);
            }
        });
    }
}

/// No players: a new session's.
pub fn reset() {
    SEATS.set(None);
}

/// `game.players.put(pads, { most, ask })`.
pub fn put(a: &J) -> Result<J, String> {
    let number = |v: &J| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let most = number(&a["most"]).ok_or("players.put: most, a number")?;
    let pads = a["pads"].as_array().ok_or("players.put: a list of controllers")?;
    let open: Vec<Pad> = pads
        .iter()
        .map(|p| Pad {
            id: number(&p["id"]).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            name: p["name"].as_str().unwrap_or("Controller").to_owned(),
            pressed: p["pressed"] == true,
            ..Pad::default()
        })
        .collect();
    let ask = a["ask"].as_array().and_then(|r| Some(Ask { min: number(r.first()?)?, max: number(r.get(1)?)? }));
    SEATS.with_borrow_mut(|s| {
        let s = match s {
            Some(s) if s.most() == most => s,
            other => other.insert(Seats::new(most)),
        };
        s.poll(&open);
        Ok(ask.map_or(J::Null, |ask| json!(s.ask(ask))))
    })
}
