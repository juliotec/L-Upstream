//! `longshot/players-host`: which controller plays for whom, for the system mod that draws the Players page
//! (`system/players`, TypeScript), over [`players::Seats`] through the host part [`super::host::PlayersHost`] that
//! `longshot-game` gives. Its permission is the Insert menu's,
//! `settings.host`: a system mod's alone.

use game_sites::MainThread;
use players::Seats;
use serde_json::json;

use crate::bindings::{Permission, PlayersHostApi, PlayersHostChanged};
use crate::call::CallCx;
use crate::error::ApiResult;
use crate::script::ScriptHost;
use crate::value::{Json, ToValue};

use super::Services;

/// A player as the mod counts them (from 1; 0 nobody) as the seats' index, `Err` for one there is not.
fn index(player: i64) -> Result<Option<usize>, ()> {
    if player == 0 {
        return Ok(None);
    }
    usize::try_from(player - 1).map(Some).map_err(|_| ())
}

impl Services {
    /// `f` over the players; `None` in a game for one.
    fn seats<R>(&self, f: impl FnOnce(&mut Seats) -> R) -> Option<R> {
        let host = self.hosts.borrow().players.clone()?;
        let (mut f, mut out) = (Some(f), None);
        host.with(&mut |s| out = f.take().map(|f| f(s)));
        out
    }

    pub(crate) fn players_host_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        if !self.held_by_any_p(Permission::SettingsHost) {
            return;
        }
        let Some((serial, asked)) = self.seats(|s| (s.serial(), s.asked().is_some())) else { return };
        if self.players_told.replace(serial) != serial
            && let Some(n) = super::event_number("playersHost.changed")
        {
            scripts.fire(main, self, n, &PlayersHostChanged { asked }.to_value(), None);
        }
    }
}

impl PlayersHostApi for Services {
    fn state(&self, _cx: &mut CallCx<'_>) -> ApiResult<Json> {
        let state = self.seats(|s| {
            let pads: Vec<_> = s
                .pads()
                .map(|(p, player)| json!({ "id": p.id, "name": p.name, "player": player.map_or(0, |n| n + 1) }))
                .collect();
            json!({
                "most": s.most(), "divided": s.divided(), "pads": pads, "last": s.last(), "there": s.count(),
                "asked": s.asked().map(|a| json!({ "min": a.min, "max": a.max })),
            })
        });
        Json::from_value(&state.unwrap_or_else(
            || json!({ "most": 1, "divided": false, "pads": [], "last": 0, "there": 1, "asked": null }),
        ))
    }

    fn divide(&self, _cx: &mut CallCx<'_>, each: bool) -> ApiResult<()> {
        self.seats(|s| s.divide(each));
        Ok(())
    }

    fn give(&self, _cx: &mut CallCx<'_>, pad: i64, player: i64) -> ApiResult<bool> {
        let (Ok(pad), Ok(player)) = (u32::try_from(pad), index(player)) else { return Ok(false) };
        Ok(self.seats(|s| s.give(pad, player)).unwrap_or(false))
    }

    fn settle(&self, _cx: &mut CallCx<'_>, yes: bool) -> ApiResult<bool> {
        Ok(self.seats(|s| s.settle(yes)).unwrap_or(false))
    }
}
