//! Link's rolls (`player.roll`, `player.setRollRate`): the one roll the mods ask for at a time, handed to the core
//! (`game_core::roll`), which starts it where the game could start one, and settled once he rolls or the time for it is
//! up; and each mod's rate of his rolls, multiplied into the core's (`game_core::anim::set_roll_rate`).

use game_sites::MainThread;

use crate::bindings::GameMode;
use crate::call::{CallCx, ModId, Promise};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::Json;

use super::Services;

/// How long a roll asked for waits for the game to allow it, in seconds of play: as long as the roll's own button is
/// remembered (`game_core::in_play`).
const WAIT_SECS: f64 = 0.1;
/// The bounds of a rate, and of every mod's together.
const RATE: core::ops::RangeInclusive<f64> = 0.25..=4.0;

/// What `player.roll` gives as its `why`.
const NOT_IN_PLAY: &str = "Link is not in play (a menu, an event, a load)";
const NO_LIFE: &str = "Link has no health left";
const TAKEN: &str = "another roll is asked for already";
const NOT_ALLOWED: &str = "the game did not let Link roll now";
const NOT_HERE: &str = "this version of the game has no roll to start";

/// The mods' roll asked for, and their rates.
#[derive(Default)]
pub(crate) struct Rolls {
    asked: Option<Asked>,
    rates: Vec<RateHold>,
}

struct Asked {
    owner: ModId,
    promise: Promise,
    ticket: u32,
    /// The seconds of play it has waited, from the first step after the call: that step's `dt` is time before it.
    waited: Option<f64>,
    /// Why it was given up, once it was.
    why: Option<&'static str>,
}

struct RateHold {
    owner: ModId,
    rate: f64,
    live: LiveKey,
}

/// Whether the Link who was asked is left behind: at the title, over a load. Out of a pause or a movie he goes on.
fn leaves_link(mode: GameMode) -> bool {
    matches!(mode, GameMode::Title | GameMode::Loading)
}

/// `direction` (degrees, any finite number) as the core's heading, radians within half a turn. Whole turns are taken
/// out first: added to a large number, half a turn is lost in its rounding.
#[allow(clippy::cast_possible_truncation, reason = "within half a turn")]
fn heading(direction: f64) -> f32 {
    ((direction % 360.0 + 180.0).rem_euclid(360.0) - 180.0).to_radians() as f32
}

fn answer(promise: Promise, why: Option<&str>) {
    let v = serde_json::json!({ "done": why.is_none(), "why": why });
    crate::bindings::resolve::player_roll(promise, Json::from_value(&v).unwrap_or_else(|_| Json::null()));
}

/// The mods' rates together: their product within [`RATE`], from the sum of their logarithms, so that no product of
/// many overflows and rates that cancel do so exactly.
#[allow(clippy::cast_possible_truncation, reason = "within RATE")]
fn together(rates: impl Iterator<Item = f64>) -> f32 {
    rates.map(f64::ln).sum::<f64>().exp().clamp(*RATE.start(), *RATE.end()) as f32
}

impl Services {
    /// Why Link cannot be asked to roll now, `None` when he can.
    fn no_roll_now(&self) -> Option<&'static str> {
        let p = game_core::player::read();
        if self.game_mode() != GameMode::Play || !p.present || game_core::travel::event_playing() {
            Some(NOT_IN_PLAY)
        } else if p.life == Some(0) {
            Some(NO_LIFE)
        } else {
            None
        }
    }

    /// `player.roll`: Link asked to roll toward `direction` (degrees, `None` the stick's way or ahead); the promise
    /// settles with whether he did ([`Self::roll_step`]).
    pub(crate) fn player_roll(&self, cx: &CallCx<'_>, direction: Option<f64>, promise: Promise) -> ApiResult<()> {
        let main = cx.main()?;
        if let Some(why) = self.no_roll_now() {
            answer(promise, Some(why));
            return Ok(());
        }
        if !game_core::roll::available() {
            answer(promise, Some(NOT_HERE));
            return Ok(());
        }
        self.roll_ask(main, cx.mod_id, direction.map(heading), promise);
        Ok(())
    }

    /// The core asked, unless a roll asked for is not answered yet.
    fn roll_ask(&self, main: &MainThread, id: &ModId, yaw: Option<f32>, promise: Promise) {
        // (one that began or was given up since the last frame's step is answered first: its place is free)
        self.roll_answer();
        // (Link's thread may end it at any moment, also right after that look: its answer is then the next step's, and
        // its place is kept until then)
        let waits = self.actors.borrow().rolls.asked.is_some();
        match if waits { None } else { game_core::roll::ask(main, yaw) } {
            None => answer(promise, Some(TAKEN)),
            Some(ticket) => {
                let owner = id.clone();
                self.actors.borrow_mut().rolls.asked = Some(Asked { owner, promise, ticket, waited: None, why: None });
            }
        }
    }

    /// The frame's step, after every update listener and the undos: the roll asked for settled once he rolls, or given
    /// up when its time is over or he can roll no more; nothing while none is up.
    pub(crate) fn roll_step(&mut self, main: &MainThread, dt: f64) {
        if !game_core::roll::active() {
            return;
        }
        // (looked at only for a roll asked for: a mod's roll under way needs nothing here)
        let gone = if self.actors.get_mut().rolls.asked.is_some() { self.no_roll_now() } else { None };
        if let Some(a) = self.actors.get_mut().rolls.asked.as_mut() {
            let waited = a.waited.map_or(0.0, |w| w + dt);
            a.waited = Some(waited);
            let seen = game_core::roll::updates(a.ticket).is_some_and(|n| n >= game_core::roll::MIN_UPDATES);
            if a.why.is_none() && (gone.is_some() || (waited >= WAIT_SECS && seen)) {
                a.why = Some(gone.unwrap_or(NOT_ALLOWED));
                game_core::roll::give_up(a.ticket);
            }
        }
        game_core::roll::settle(main, || leaves_link(self.game_mode()));
        self.roll_answer();
    }

    /// The roll asked for answered once it has ended, with why it was given up when he did not roll.
    fn roll_answer(&self) {
        let ended = {
            let mut s = self.actors.borrow_mut();
            let rolled = s.rolls.asked.as_ref().and_then(|a| game_core::roll::ended(a.ticket));
            rolled.and_then(|rolled| Some((s.rolls.asked.take()?, rolled)))
        };
        if let Some((a, rolled)) = ended {
            answer(a.promise, (!rolled).then_some(a.why.unwrap_or(NOT_ALLOWED)));
        }
    }

    /// A stopped mod's roll asked for let go (its rate went with its live effects): one under way ends as it was
    /// asked for.
    pub(crate) fn roll_gone(&self, id: &ModId) {
        if let Some(a) = self.actors.borrow_mut().rolls.asked.take_if(|a| &a.owner == id) {
            game_core::roll::give_up(a.ticket);
        }
    }

    /// `player.setRollRate`: this mod's rate of Link's rolls from now, taken in play only.
    pub(crate) fn player_set_roll_rate(&self, cx: &CallCx<'_>, rate: f64) -> ApiResult<bool> {
        let main = cx.main()?;
        self.roll_rate_take(main, cx.mod_id, rate, self.game_mode() == GameMode::Play)
    }

    fn roll_rate_take(&self, main: &MainThread, id: &ModId, rate: f64, play: bool) -> ApiResult<bool> {
        if !RATE.contains(&rate) {
            let (least, most) = (RATE.start(), RATE.end());
            return Err(ApiError::argument(format!("the roll rate is from {least} to {most}, given {rate}")));
        }
        if !play {
            return Ok(false);
        }
        let held = match self.actors.borrow_mut().rolls.rates.iter_mut().find(|h| &h.owner == id) {
            Some(h) => {
                h.rate = rate;
                true
            }
            None => false,
        };
        if !held {
            let owner = id.clone();
            let live = self.live_add(main, id, "the rate of Link's rolls (player.setRollRate)".into(), move |s, m| {
                s.roll_rate_drop(m, &owner);
            });
            self.actors.borrow_mut().rolls.rates.push(RateHold { owner: id.clone(), rate, live });
            host_sys::log::info(&format!("mods: {id}: holds the rate of Link's rolls ({rate}x)"));
        }
        self.roll_rate_publish(main);
        Ok(true)
    }

    fn roll_rate_publish(&self, main: &MainThread) {
        let rate = together(self.actors.borrow().rolls.rates.iter().map(|h| h.rate));
        game_core::anim::set_roll_rate(main, rate);
    }

    fn roll_rate_drop(&self, main: &MainThread, id: &ModId) -> Option<LiveKey> {
        let h = {
            let mut s = self.actors.borrow_mut();
            let i = s.rolls.rates.iter().position(|h| &h.owner == id)?;
            s.rolls.rates.remove(i)
        };
        self.roll_rate_publish(main);
        host_sys::log::info(&format!("mods: {id}: lets go of the rate of Link's rolls"));
        Some(h.live)
    }

    /// `player.clearRollRate`: this mod's rate ended; true when it held one.
    pub(crate) fn player_clear_roll_rate(&self, cx: &CallCx<'_>) -> ApiResult<bool> {
        let main = cx.main()?;
        Ok(self.live_end(self.roll_rate_drop(main, cx.mod_id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::Settlements;
    use crate::error::ErrorClass;
    use std::sync::Arc;

    /// A roll asked for that is not answered yet keeps its promise, also when Link's thread ended it between the look
    /// at it and the next one asked (here: the core knows no request of its ticket, and would take another): the next
    /// is told so. A stopped mod's is let go, and leaves the core nothing.
    #[test]
    fn a_roll_asked_for_keeps_its_promise_until_it_is_answered() {
        let main = MainThread::for_tests();
        host_sys::fake::set_build("t", game_core::layout::anim::BUILD);
        game_core::roll::fake_reset();
        let mut s = Services::for_tests(Arc::new(crate::disk::MemDisk::new()));
        let (a, b) = (ModId::new("local/a"), ModId::new("local/b"));
        let to = Arc::new(Settlements::default());
        let ticket = |s: &Services| s.actors.borrow().rolls.asked.as_ref().map(|a| a.ticket);
        s.actors.borrow_mut().rolls.asked =
            Some(Asked { owner: a.clone(), promise: to.promise(1), ticket: 999, waited: None, why: None });
        s.roll_ask(&main, &b, None, to.promise(2));
        assert_eq!(ticket(&s), Some(999), "a's still waits");
        assert_eq!(to.take(&main).iter().map(|x| x.0).collect::<Vec<_>>(), [2], "b's is answered");
        assert_eq!(to.outstanding(), 1, "a's is not let go");

        s.actors.borrow_mut().rolls.asked = None;
        s.roll_ask(&main, &b, None, to.promise(3));
        assert!(ticket(&s).is_some_and(|t| t != 999), "the place is free: b's waits");
        assert!(to.take(&main).is_empty());
        s.mod_stopped(&main, &a);
        assert!(ticket(&s).is_some(), "another mod's stop");
        s.mod_stopped(&main, &b);
        assert_eq!(ticket(&s), None);
        game_core::roll::settle(&main, || false);
        assert!(!game_core::roll::active(), "nor does the core wait for it");
    }

    /// Any finite direction is its own remainder of a turn, however large (2^60 is 136 degrees and whole turns).
    #[test]
    fn a_direction_is_taken_within_half_a_turn() {
        let is = |d: f64, want: f64| (f64::from(heading(d)).to_degrees() - want).abs() < 1e-4;
        for (d, want) in [(0.0, 0.0), (90.0, 90.0), (190.0, -170.0), (-190.0, 170.0), (540.0, -180.0), (-90.0, -90.0)] {
            assert!(is(d, want), "{d}: {}", heading(d));
        }
        let large = 2f64.powi(60);
        assert!(is(large, 136.0) && is(-large, -136.0), "{}", heading(large));
        assert!(heading(f64::MAX).abs() <= core::f32::consts::PI);
    }

    #[test]
    fn he_is_left_behind_at_the_title_and_over_a_load_alone() {
        use GameMode::{Loading, Movie, Paused, Play, Title};
        assert_eq!([Title, Loading, Play, Paused, Movie].map(leaves_link), [true, true, false, false, false]);
    }

    /// `player.setRollRate`: 0.25 to 4, in play only; one rate a mod, multiplied, the product within the same bounds;
    /// a mod's stop takes its own out.
    #[test]
    fn roll_rates_are_each_mods_own_and_multiply() {
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let (a, b) = (ModId::new("local/a"), ModId::new("local/b"));
        game_core::anim::set_roll_rate(&main, 1.0);
        let is = |want: f32| (game_core::anim::roll_rate(&main) - want).abs() < 1e-5;
        for bad in [0.2, 4.5, f64::NAN, f64::INFINITY, -1.0] {
            let e = s.roll_rate_take(&main, &a, bad, true).expect_err("out of bounds");
            assert_eq!(e.class, ErrorClass::Argument, "{bad}");
        }
        assert!(!s.roll_rate_take(&main, &a, 2.0, false).unwrap(), "outside play");
        assert!(is(1.0));
        assert!(s.roll_rate_take(&main, &a, 2.0, true).unwrap());
        assert!(s.roll_rate_take(&main, &b, 1.5, true).unwrap());
        assert!(is(3.0), "2 x 1.5");
        assert!(s.roll_rate_take(&main, &a, 4.0, true).unwrap());
        assert!(is(4.0), "6 held to 4");
        assert_eq!(s.actors.borrow().rolls.rates.len(), 2, "one a mod");
        s.mod_stopped(&main, &a);
        assert!(is(1.5), "b's alone");
        s.mod_stopped(&main, &b);
        assert!(is(1.0));
        assert!(s.actors.borrow().rolls.rates.is_empty());
    }
}
