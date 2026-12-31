//! `longshot/world` (world.c, worldstate.c, travel.c) and `player.setAge`: rays cast by the physics step, the
//! destinations and travel through the host's own map change, and the world's story state by Longshot's names.
//!
//! A ray is asked into game-core's slots and settled at a later frame's world step with its hit (or null: no world to ask,
//! or not cast in [`RAY_FRAMES`] frames). A travel or an age switch goes into the host's one queue of map changes and
//! is settled by ticket once taken (or given up after [`TRAVEL_WAIT_FRAMES`]). `game.playEvent`'s asks go the same
//! way through the game's queue of events (sent from Link's update, as a teleport is; given up after
//! [`EVENT_WAIT_NS`]). With nothing asked, a frame costs a load.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use game_api::GameParts;
use game_sites::MainThread;

use crate::bindings::{CastOptions, GameMode, Permission, RayKind, RayOptions, TravelOptions, Vec3, WorldApi, resolve};
use crate::call::{CallCx, ModId, Promise};
use crate::error::{ApiError, ApiResult, ErrorClass};
use crate::journal::{FlagKind, Write};
use crate::value::Json;

use super::Services;

/// Rays a mod may ask in one frame.
pub const RAYS_A_FRAME: usize = 64;
/// Frames a ray waits for a step before it settles null.
pub const RAY_FRAMES: i64 = 4;
/// Frames an ask of travel waits to be taken (30 s at 60) before it is cancelled.
pub const TRAVEL_WAIT_FRAMES: i64 = 1800;
/// How long an event asked for waits to be sent before it is cancelled: 30 s, whatever the frame rate.
pub const EVENT_WAIT_NS: i64 = 30_000_000_000;
/// Asks of travel waiting at once (all mods).
pub const TRAVELS: usize = 8;

/// One part of the world's state: a few of the game's own saved switches, by their names' hashes, and the value
/// each has when the part is on. The fake game has the same table (`lib/services.js` `WORLD_STATES`).
struct WorldState {
    name: &'static str,
    flags: &'static [(u32, bool)],
}

const STATES: [WorldState; 13] = [
    // (the two blockers of the forest's exit, off)
    WorldState { name: "openForest", flags: &[(0xe5dc_5674, false), (0xf0fd_e374, false)] },
    WorldState { name: "openDoorOfTime", flags: &[(0x727c_2cbd, true)] },
    WorldState { name: "kakarikoGate", flags: &[(0x1989_8d14, true)] },
    WorldState { name: "gerudoCard", flags: &[(0x0e62_64c7, true)] },
    WorldState { name: "ganonCastleGate", flags: &[(0x8f89_5a5c, true)] },
    WorldState { name: "trialForest", flags: &[(0x6c72_86ee, true)] },
    WorldState { name: "trialFire", flags: &[(0x5be5_ac4d, true)] },
    WorldState { name: "trialWater", flags: &[(0x0942_ae9c, true)] },
    WorldState { name: "trialShadow", flags: &[(0xba2e_06e0, true)] },
    WorldState { name: "trialSpirit", flags: &[(0xbe1b_a489, true)] },
    WorldState { name: "trialLight", flags: &[(0x444d_4c74, true)] },
    WorldState { name: "trialsCleared", flags: &[(0x36aa_dc2d, true)] },
    WorldState { name: "ganonBossKey", flags: &[(0x2fd5_9293, true)] },
];

struct Ray {
    owner: ModId,
    promise: Promise,
    slot: usize,
    frame: i64,
    /// What was asked: its settle, a list or one hit, a ray's hits or a shape's.
    cast: Cast,
    /// The asker holds `actors.read`: its hits name their actors.
    keys: bool,
}

/// One of the world's casts: the function's resolver, and how its answer is given.
#[derive(Clone, Copy)]
struct Cast {
    settle: fn(Promise, Json),
    /// Every hit, as a list (`rayAll`, `cast` with `all`, `overlap`).
    list: bool,
    /// A shape's: its hits are ShapeHits (with `center`).
    shape: bool,
}

/// The largest radius or half extent of a shape, in metres.
const SHAPE_MAX: f64 = 50.0;
/// The largest height of a capsule, in metres.
const HEIGHT_MAX: f64 = 100.0;

struct TravelScope {
    owner: ModId,
    runner: Option<u64>,
    /// Only the setup that made this request may keep using its own grant, for this run alone.
    setup: bool,
    save: u32,
}

struct Travel {
    promise: Promise,
    /// `world.travel`'s or `player.setAge`'s resolver.
    settle: fn(Promise, Json),
    ticket: game_core::travel::Ticket,
    /// Only a guarded trip belongs to the originating mod instance and working save.
    while_here: Option<TravelScope>,
    frames: i64,
}

/// Held by one script instance and the world service. A fault can stop the script after the
/// loader's reap, even after the world's step. Withdraw its ticket at the stop itself, without
/// borrowing services, running callbacks or taking a live runner's reply away.
#[derive(Default)]
pub struct TravelStop {
    stopped: Cell<bool>,
    waiting: Cell<Option<game_core::travel::Ticket>>,
}

impl TravelStop {
    /// Only the latest request can still be waiting in the game's single slot.
    pub fn stop(&self) {
        self.stopped.set(true);
        if let Some(ticket) = self.waiting.take() {
            game_core::travel::cancel(ticket);
        }
    }
}

/// A `game.playEvent` ask waiting to be sent: settled once the game says what came of it.
struct EventWait {
    owner: ModId,
    promise: Promise,
    ticket: game_api::events::Ticket,
    /// When it was asked ([`EVENT_WAIT_NS`]).
    asked_at: i64,
    /// The save it was asked in ([`crate::storage`]'s serial): not sent into another one.
    save: u32,
}

/// The world service's state.
#[derive(Default)]
pub(crate) struct WorldService {
    rays: Vec<Ray>,
    travels: Vec<Travel>,
    scripts: BTreeMap<ModId, Rc<TravelStop>>,
    events: Vec<EventWait>,
}

fn event_json(played: bool, why: Option<&str>) -> Json {
    Json::from_value(&serde_json::json!({ "played": played, "why": why })).unwrap_or_else(|_| Json::null())
}

/// An actor's key (`actors.list`'s `key`: `<id>.<generation>`) as the list's handle.
fn key_handle(key: &str) -> Option<game_api::actors::Handle> {
    let (id, generation) = key.split_once('.')?;
    Some(game_api::actors::Handle { id: id.parse().ok()?, generation: generation.parse().ok()? })
}

fn find_state(name: &str) -> ApiResult<&'static WorldState> {
    STATES.iter().find(|s| s.name == name).ok_or_else(|| {
        let shown: String = name.chars().take(60).collect();
        ApiError::new(
            ErrorClass::UnknownName,
            format!("{shown:?} is no part of the world's state the host knows (world.states() lists them)"),
        )
    })
}

fn travel_json(done: bool, map: Option<&str>, why: Option<&str>) -> Json {
    let v = serde_json::json!({ "done": done, "map": map, "why": why });
    Json::from_value(&v).unwrap_or_else(|_| Json::null())
}

fn v3(v: &[f32; 3]) -> serde_json::Value {
    serde_json::json!({ "x": v[0], "y": v[1], "z": v[2] })
}

/// One hit as a RayHit: its kind, and its actor's key when the asker may read the actors (`keys`, the listed actors'
/// keys by their bodies' handles).
fn hit_value(h: &game_api::rays::Hit, keys: Option<&[(u64, String)]>, shape: bool) -> Option<serde_json::Value> {
    let fin = |v: &[f32; 3]| v.iter().all(|c| c.is_finite());
    if !fin(&h.position) || !fin(&h.normal) || !fin(&h.center) || !h.distance.is_finite() {
        return None;
    }
    let kind = RayKind::ALL.get(h.kind as usize).map(|k| k.name());
    let actor = keys.and_then(|k| k.iter().find(|(handle, _)| h.body != 0 && *handle == h.body)).map(|(_, key)| key);
    let mut v = serde_json::json!({
        "hit": true,
        "position": v3(&h.position),
        "normal": v3(&h.normal),
        "distance": h.distance.max(0.0),
        "kind": kind,
        "actorKey": actor,
        "inside": h.inside,
    });
    if shape {
        v["center"] = v3(&h.center);
    }
    Some(v)
}

/// A single cast's answer (`ray`, `cast`): its nearest hit, a miss (the end, the whole length), or null (not
/// cast, unreadable).
fn ray_json(a: &game_api::rays::Answer, keys: Option<&[(u64, String)]>, shape: bool) -> Json {
    let v = match a.hit {
        None => return Json::null(),
        Some(true) => match a.hits().first().and_then(|h| hit_value(h, keys, shape)) {
            Some(v) => v,
            None => return Json::null(),
        },
        Some(false) => {
            if !a.position.iter().all(|c| c.is_finite()) || !a.distance.is_finite() {
                return Json::null();
            }
            let mut v = serde_json::json!({
                "hit": false, "position": v3(&a.position), "normal": null, "distance": a.distance.max(0.0),
                "kind": null, "actorKey": null, "inside": false,
            });
            if shape {
                v["center"] = v3(&a.position);
            }
            v
        }
    };
    Json::from_value(&v).unwrap_or_else(|_| Json::null())
}

/// A list's answer (`rayAll`, `cast` with `all`, `overlap`): its hits, nearest first (none: an empty list), or null (not
/// cast).
fn ray_all_json(a: &game_api::rays::Answer, keys: Option<&[(u64, String)]>, shape: bool) -> Json {
    if a.hit.is_none() {
        return Json::null();
    }
    let list: Vec<serde_json::Value> = a.hits().iter().filter_map(|h| hit_value(h, keys, shape)).collect();
    Json::from_value(&serde_json::Value::Array(list)).unwrap_or_else(|_| Json::null())
}

/// The listed actors' bodies' handles, each with the actor's key (`actors.list`'s), for the hits' `actorKey`.
fn actor_keys(main: &MainThread, game: &GameParts) -> Vec<(u64, String)> {
    game.actors
        .list(main)
        .into_iter()
        .flat_map(|a| {
            let key = format!("{}.{}", a.handle.id, a.handle.generation);
            game.rays.bodies(a.address).into_iter().map(move |h| (h, key.clone()))
        })
        .collect()
}

impl Services {
    /// Register the actual script before its entry runs. Native and content-only parents
    /// have no script to stop and retain their normal loader lifetime.
    pub fn travel_watch(&self, id: &ModId, stop: &Rc<TravelStop>) {
        self.world.borrow_mut().scripts.insert(id.clone(), Rc::clone(stop));
    }

    fn travel_scope(&self, owner: ModId) -> TravelScope {
        let perms = self.perms.borrow();
        let runner = perms.runner_run(owner.as_str());
        let setup = perms
            .setup_run(owner.as_str())
            .is_some_and(|run| perms.setup_runs(Permission::StateWrite).any(|(_, r)| r == run));
        TravelScope { owner, runner, setup, save: self.storage.borrow().save_serial() }
    }

    fn travel_queue(&self, cx: &CallCx<'_>, request: game_core::travel::Ask, while_here: bool, promise: Promise) {
        use game_core::travel::{self, Ask};
        let age = matches!(request, Ask::Age { .. } | Ask::AgeAtPlayer { .. });
        let settle: fn(Promise, Json) =
            if age { crate::bindings::resolve::player_set_age } else { crate::bindings::resolve::world_travel };
        let mut w = self.world.borrow_mut();
        // Asking replaces the game's waiting trip, so check for room before asking.
        if w.travels.len() >= TRAVELS {
            settle(promise, travel_json(false, None, Some("too many travels waiting")));
            return;
        }
        let scope = while_here.then(|| self.travel_scope(cx.mod_id.clone()));
        let mut stops = [None, None];
        let ticket = if while_here {
            let perms = self.perms.borrow();
            stops[0] = w.scripts.get(cx.mod_id);
            stops[1] = perms.runner_parent(cx.mod_id.as_str()).and_then(|id| w.scripts.get(id));
            if stops.iter().flatten().any(|s| s.stopped.get()) {
                settle(promise, travel_json(false, None, Some("the script stopped")));
                return;
            }
            if self.game_mode() != GameMode::Play {
                settle(promise, travel_json(false, None, Some("not in play")));
                return;
            }
            travel::ask_while_here(request)
        } else {
            match request {
                Ask::Age { adult } => Some(travel::ask_age(adult)),
                Ask::AgeAtPlayer { .. } => None,
                Ask::Teleport(index, starter, arrive) => travel::ask_teleport_with(index, starter, arrive),
            }
        };
        let Some(ticket) = ticket.filter(|t| t.0 > 0) else {
            let why = if while_here { "no current player and map in play" } else { "the game has no such destination" };
            settle(promise, travel_json(false, None, Some(why)));
            return;
        };
        for s in stops.into_iter().flatten() {
            s.waiting.set(Some(ticket));
        }
        w.travels.push(Travel { promise, settle, ticket, while_here: scope, frames: 0 });
        host_sys::log::info(&format!(
            "travel: {} asked for {} (ticket {})",
            cx.mod_id,
            if age { "an age switch" } else { "a map change" },
            ticket.0
        ));
    }

    /// `game.playEvent`: the ask handed to the game's queue of events, settled at a later world step.
    pub(crate) fn play_event(
        &self,
        cx: &CallCx<'_>,
        name: &str,
        starter: Option<&str>,
        promise: Promise,
    ) -> ApiResult<()> {
        let main = cx.main()?;
        if !self.game.events.valid_name(name) {
            let shown: String = name.chars().take(80).collect();
            return Err(ApiError::argument(format!(
                "{shown:?} is no event's name (1 to {} letters, digits and _)",
                self.game.events.name_max()
            )));
        }
        let starter = match starter {
            None => None,
            Some(key) => {
                let Some(h) = key_handle(key) else {
                    let shown: String = key.chars().take(40).collect();
                    return Err(ApiError::argument(format!(
                        "options.starter {shown:?} is no actor's key (actors.list's `key`)"
                    )));
                };
                let Some(a) = self.game.actors.find(main, h) else {
                    resolve::game_play_event(promise, event_json(false, Some("its starter actor is not listed now")));
                    return Ok(());
                };
                Some(game_api::actors::ActorRef { address: a.address, serial: a.serial })
            }
        };
        let mut w = self.world.borrow_mut();
        let Some(ticket) = self.game.events.ask(name, starter) else {
            resolve::game_play_event(promise, event_json(false, Some("too many events asked for, waiting")));
            return Ok(());
        };
        let save = self.storage.borrow().save_serial();
        w.events.push(EventWait {
            owner: cx.mod_id.clone(),
            promise,
            ticket,
            asked_at: host_sys::time::now_ns(),
            save,
        });
        host_sys::log::info(&format!("events: {} asked for {name} (ticket {})", cx.mod_id, ticket.0));
        Ok(())
    }

    /// `player.setAge`.
    pub(crate) fn travel_age(
        &self,
        cx: &CallCx<'_>,
        age: &str,
        while_here: bool,
        keep_position: bool,
        promise: Promise,
    ) -> ApiResult<()> {
        use game_core::travel::Ask;
        if while_here && !self.feature_by_name("player.setAge.whileHere") {
            return Err(ApiError::not_available("player.setAge.whileHere"));
        }
        let adult = match age {
            "adult" => true,
            "child" => false,
            other => {
                let shown: String = other.chars().take(40).collect();
                return Err(ApiError::argument(format!("an age is \"child\" or \"adult\", not {shown:?}")));
            }
        };
        let request = if keep_position {
            if !while_here {
                return Err(ApiError::argument("keepPosition needs whileHere: true"));
            }
            if !self.feature_by_name("player.setAge.keepPosition") {
                return Err(ApiError::not_available("player.setAge.keepPosition"));
            }
            Ask::AgeAtPlayer { adult }
        } else {
            Ask::Age { adult }
        };
        self.travel_queue(cx, request, while_here, promise);
        Ok(())
    }

    /// A withdrawal ends the old trip even when another switch grants the permission back before the next update.
    pub(super) fn travel_permissions(&mut self) {
        let trips = self.world.get_mut().travels.as_slice();
        if trips.is_empty() {
            return;
        }
        for (id, granted) in self.perms.get_mut().changes_to(Permission::StateWrite) {
            if !granted {
                for t in trips {
                    if t.while_here.as_ref().is_some_and(|scope| scope.owner.as_str() == id && !scope.setup) {
                        game_core::travel::cancel(t.ticket);
                    }
                }
            }
        }
    }

    /// A test runner may use the grants of a loaded parent which has no script to start.
    fn travel_owner(&self, id: &ModId) -> bool {
        self.writes_from(id)
            || self.perms.borrow().runner_parent(id.as_str()).is_some_and(|p| self.loaded_no_code.borrow().contains(p))
    }

    /// Check before callbacks on a new save and again after the frame's calls. The game also checks
    /// the live origin when it takes the ticket, independently of these observations.
    pub(super) fn check_travel(&self) {
        for t in &self.world.borrow().travels {
            if let Some(scope) = &t.while_here {
                let lost = scope.save != self.storage.borrow().save_serial()
                    || !self.travel_owner(&scope.owner)
                    || (!scope.setup && !self.holds_p(&scope.owner, Permission::StateWrite))
                    || self.perms.borrow().runner_run(scope.owner.as_str()) != scope.runner;
                if lost {
                    game_core::travel::cancel(t.ticket);
                } else {
                    game_core::travel::cancel_if_left(t.ticket);
                }
            }
        }
    }

    /// The world's frame (after `update`, before the Promises settle): the rays answered or given up, and the travels
    /// taken settled.
    pub(crate) fn world_step(&mut self, main: &MainThread) {
        self.check_travel();
        let running = !self.running.get_mut().is_empty();
        let frame = self.frame_no();
        let w = self.world.get_mut();
        if !w.rays.is_empty() {
            let rays = std::mem::take(&mut w.rays);
            // (the actors' keys by their bodies: read once a frame, when an answer that names them came)
            let mut keys: Option<Vec<(u64, String)>> = None;
            for r in rays {
                let (settle, c) = (r.cast.settle, r.cast);
                if let Some(a) = self.game.rays.take(main, r.slot) {
                    let named = r.keys && a.hits().iter().any(|h| h.body != 0);
                    let keys = named.then(|| keys.get_or_insert_with(|| actor_keys(main, &self.game)).as_slice());
                    let v = if c.list { ray_all_json(&a, keys, c.shape) } else { ray_json(&a, keys, c.shape) };
                    settle(r.promise, v);
                } else if !running || frame - r.frame >= RAY_FRAMES {
                    self.game.rays.cancel(main, r.slot);
                    settle(r.promise, Json::null());
                } else {
                    w.rays.push(r);
                }
            }
            if w.rays.is_empty() {
                self.game.rays.idle(main);
            }
        }
        let travels = std::mem::take(&mut w.travels);
        for mut t in travels {
            use game_core::travel::{Outcome, TicketState};
            match game_core::travel::ticket_state(t.ticket) {
                TicketState::Waiting => {
                    t.frames += 1;
                    if t.frames < TRAVEL_WAIT_FRAMES {
                        w.travels.push(t);
                        continue;
                    }
                    game_core::travel::cancel(t.ticket);
                    let why = "not taken: Link was not in play (a menu, an event, a load) for 30 s";
                    (t.settle)(t.promise, travel_json(false, None, Some(why)));
                }
                TicketState::Done(Outcome::Sent { map, accepted }) => {
                    let why = (!accepted).then_some("the game's event manager did not take the request");
                    (t.settle)(t.promise, travel_json(true, Some(&map), why));
                }
                TicketState::Done(Outcome::AlreadyThatAge) => {
                    (t.settle)(t.promise, travel_json(true, None, None));
                }
                TicketState::Done(Outcome::Refused(why)) => {
                    (t.settle)(t.promise, travel_json(false, None, Some(&why.to_string())));
                }
                TicketState::Gone => {
                    let why = if t.while_here.is_some() {
                        "the trip was replaced or its original play context ended"
                    } else {
                        "replaced by a later travel (a mod's, the Debug tab's or the control bridge's)"
                    };
                    (t.settle)(t.promise, travel_json(false, None, Some(why)));
                }
            }
        }
        let events = std::mem::take(&mut w.events);
        let save = if events.is_empty() { 0 } else { self.storage.get_mut().save_serial() };
        let now = if events.is_empty() { 0 } else { host_sys::time::now_ns() };
        for e in events {
            use game_api::events::State;
            match self.game.events.state(e.ticket) {
                // (a permission taken back holds from the frame it is: an ask not sent yet is not)
                State::Waiting if !self.perms.get_mut().holds_p(e.owner.as_str(), Permission::StateWrite) => {
                    self.game.events.cancel(e.ticket);
                    let why = "not sent: the player took back the permission state.write";
                    resolve::game_play_event(e.promise, event_json(false, Some(why)));
                }
                State::Waiting if e.save != save => {
                    self.game.events.cancel(e.ticket);
                    let why = "not sent: another save was loaded";
                    resolve::game_play_event(e.promise, event_json(false, Some(why)));
                }
                State::Waiting => {
                    if now - e.asked_at < EVENT_WAIT_NS {
                        w.events.push(e);
                        continue;
                    }
                    self.game.events.cancel(e.ticket);
                    let why = "not sent: Link was not in play (a menu, an event, a load) for 30 s";
                    resolve::game_play_event(e.promise, event_json(false, Some(why)));
                }
                State::Started => {
                    self.game.events.cancel(e.ticket);
                    resolve::game_play_event(e.promise, event_json(true, None));
                }
                State::Refused(why) => {
                    self.game.events.cancel(e.ticket);
                    resolve::game_play_event(e.promise, event_json(false, Some(&why)));
                }
                State::Gone => resolve::game_play_event(e.promise, event_json(false, Some("cancelled"))),
            }
        }
    }

    /// A runner can outlive its parent. Withdraw only its waiting ticket on the stop itself,
    /// even if grants return before a frame. Keep the reply, including a trip the game took.
    pub(super) fn travel_followers(&mut self, _main: &MainThread, id: &ModId) {
        let perms = self.perms.get_mut();
        for t in &self.world.get_mut().travels {
            if let Some(scope) = &t.while_here
                && perms.runner_parent(scope.owner.as_str()) == Some(id.as_str())
            {
                game_core::travel::cancel(t.ticket);
            }
        }
    }

    /// A stopped recipient's own rays and guarded trips let go.
    pub(crate) fn world_gone(&self, main: &MainThread, id: &ModId) {
        let mut w = self.world.borrow_mut();
        w.scripts.remove(id);
        w.travels.retain(|t| {
            let Some(scope) = &t.while_here else { return true };
            if &scope.owner == id {
                game_core::travel::cancel(t.ticket);
                return false;
            }
            true
        });
        // (its events not sent yet are not sent: its Promises go with it)
        w.events.retain(|e| {
            if &e.owner == id {
                self.game.events.cancel(e.ticket);
                false
            } else {
                true
            }
        });
        w.rays.retain(|r| {
            if &r.owner == id {
                self.game.rays.cancel(main, r.slot);
                false
            } else {
                true
            }
        });
    }
}

impl Services {
    /// The rays and the shapes: the kinds the options leave on (all but Link by default), the ignored actor's group, the
    /// ask handed to the game side (a shape's, swept or put at `from`).
    #[allow(clippy::too_many_arguments, reason = "each of the world's casts says its own")]
    fn cast_ask(
        &self,
        cx: &mut CallCx<'_>,
        from: &Vec3,
        to: &Vec3,
        options: &RayOptions,
        promise: Promise,
        cast: Cast,
        shape: Option<game_api::rays::Shape>,
        overlap: bool,
    ) -> ApiResult<()> {
        use game_api::rays::Kind;
        let main = cx.main()?;
        let frame = self.frame_no();
        let mut w = self.world.borrow_mut();
        let mine = w.rays.iter().filter(|r| &r.owner == cx.mod_id && r.frame == frame).count();
        if mine >= RAYS_A_FRAME {
            return Err(ApiError::limit(format!(
                "{mine} rays in one frame already: at most {RAYS_A_FRAME} a frame a mod"
            )));
        }
        let on = [
            (options.ground, true, Kind::Ground),
            (options.objects, true, Kind::Object),
            (options.characters, true, Kind::Character),
            (options.water, true, Kind::Water),
            (options.player, false, Kind::Player),
        ];
        let kinds = on.iter().filter(|(v, d, _)| v.unwrap_or(*d)).fold(0u8, |m, (_, _, k)| m | k.bit());
        // (an actor's key, "id.generation": its bodies, as the actor is now; a key of no listed actor, none)
        let past =
            options.ignore.as_deref().and_then(|key| Some(self.game.actors.find(main, key_handle(key)?)?.address));
        let ask = game_api::rays::Ask {
            from: [from.x as f32, from.y as f32, from.z as f32],
            to: [to.x as f32, to.y as f32, to.z as f32],
            kinds,
            past,
            all: cast.list,
            shape,
            overlap,
        };
        let slot = self.game.rays.ask(main, &ask).ok_or_else(|| {
            ApiError::limit(format!("the game has {} rays waiting already, every mod's together", game_api::rays::RAYS))
        })?;
        let keys = self.holds_p(cx.mod_id, Permission::ActorsRead);
        w.rays.push(Ray { owner: cx.mod_id.clone(), promise, slot, frame, cast, keys });
        Ok(())
    }
}

/// A shape's radius: more than 0, at most [`SHAPE_MAX`].
fn radius_of(radius: f64) -> ApiResult<f32> {
    let converted = radius as f32;
    if !(radius > 0.0 && radius <= SHAPE_MAX && converted.is_finite() && converted > 0.0) {
        return Err(ApiError::argument(format!(
            "a shape's radius is more than 0 and at most {SHAPE_MAX} m, not {radius}"
        )));
    }
    Ok(converted)
}

/// An upright capsule of `radius` and whole `height` (one of twice the radius or less: a sphere).
fn capsule_of(radius: f64, height: f64) -> ApiResult<game_api::rays::Shape> {
    let r = radius_of(radius)?;
    if !(height.is_finite() && (0.0..=HEIGHT_MAX).contains(&height)) {
        return Err(ApiError::argument(format!("a capsule's height is 0 to {HEIGHT_MAX} m, not {height}")));
    }
    let half_height = (height / 2.0 - radius).max(0.0) as f32;
    Ok(if half_height > 0.0 {
        game_api::rays::Shape::Capsule { radius: r, half_height }
    } else {
        game_api::rays::Shape::Sphere { radius: r }
    })
}

/// A box of half extents along the world's axes, each more than 0, at most [`SHAPE_MAX`].
fn box_of(h: [f64; 3]) -> ApiResult<game_api::rays::Shape> {
    let converted = h.map(|v| v as f32);
    if !h.iter().all(|v| *v > 0.0 && *v <= SHAPE_MAX) || !converted.iter().all(|v| v.is_finite() && *v > 0.0) {
        return Err(ApiError::argument(format!("a box's half extents are each more than 0 and at most {SHAPE_MAX} m")));
    }
    Ok(game_api::rays::Shape::Box { half: converted })
}

/// A `CastShape`: `{ kind: "sphere", radius }`, `{ kind: "capsule", radius, height }` or `{ kind: "box", halfExtents }`,
/// no other field (a misspelt one would be left out unseen).
fn shape_of(shape: &Json) -> ApiResult<game_api::rays::Shape> {
    let v = shape.to_value()?;
    let kind = v.get("kind").and_then(serde_json::Value::as_str).unwrap_or_default();
    let fields: &[&str] = match kind {
        "sphere" => &["kind", "radius"],
        "capsule" => &["kind", "radius", "height"],
        "box" => &["kind", "halfExtents"],
        _ => return Err(ApiError::argument("a shape is { kind: \"sphere\" | \"capsule\" | \"box\", ... }")),
    };
    if let Some((k, _)) = v.as_object().into_iter().flatten().find(|(k, _)| !fields.contains(&k.as_str())) {
        let shown: String = k.chars().take(40).collect();
        return Err(ApiError::argument(format!("a {kind} has no field {shown:?}: it has {}", fields[1..].join(", "))));
    }
    let number = |v: Option<&serde_json::Value>, name: &str| {
        v.and_then(serde_json::Value::as_f64)
            .ok_or_else(|| ApiError::argument(format!("a {kind}'s {name} is a number")))
    };
    match kind {
        "sphere" => Ok(game_api::rays::Shape::Sphere { radius: radius_of(number(v.get("radius"), "radius")?)? }),
        "capsule" => capsule_of(number(v.get("radius"), "radius")?, number(v.get("height"), "height")?),
        _ => {
            let h = v.get("halfExtents");
            let axis = |a: &str| {
                h.and_then(|h| h.get(a))
                    .and_then(serde_json::Value::as_f64)
                    .ok_or_else(|| ApiError::argument("a box's halfExtents is { x, y, z }, each a number"))
            };
            box_of([axis("x")?, axis("y")?, axis("z")?])
        }
    }
}

/// A function's cast: its resolver, a list or one hit, a shape's or a ray's.
const fn cast(settle: fn(Promise, Json), list: bool, shape: bool) -> Cast {
    Cast { settle, list, shape }
}

impl WorldApi for Services {
    fn ray(
        &self,
        cx: &mut CallCx<'_>,
        from: &Vec3,
        to: &Vec3,
        options: &RayOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        self.cast_ask(cx, from, to, options, promise, cast(resolve::world_ray, false, false), None, false)
    }

    fn ray_all(
        &self,
        cx: &mut CallCx<'_>,
        from: &Vec3,
        to: &Vec3,
        options: &RayOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        self.cast_ask(cx, from, to, options, promise, cast(resolve::world_ray_all, true, false), None, false)
    }

    fn cast(
        &self,
        cx: &mut CallCx<'_>,
        shape: &Json,
        from: &Vec3,
        to: &Vec3,
        options: &CastOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        let shape = shape_of(shape)?;
        let CastOptions { ground, objects, characters, water, player, ignore, all } = options.clone();
        let options = RayOptions { ground, objects, characters, water, player, ignore };
        let answer = cast(resolve::world_cast, all.unwrap_or(false), true);
        self.cast_ask(cx, from, to, &options, promise, answer, Some(shape), false)
    }

    fn overlap(
        &self,
        cx: &mut CallCx<'_>,
        shape: &Json,
        at: &Vec3,
        options: &RayOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        let shape = shape_of(shape)?;
        self.cast_ask(cx, at, at, options, promise, cast(resolve::world_overlap, true, true), Some(shape), true)
    }

    fn destinations(&self, _cx: &mut CallCx<'_>) -> ApiResult<Json> {
        let list: Vec<serde_json::Value> = (0..)
            .map_while(|i| {
                Some((game_core::travel::DESTINATIONS.get(i)?.name, game_core::travel::destination_maps(i)?))
            })
            .map(|(name, (child, adult))| serde_json::json!({ "name": name, "child": child, "adult": adult }))
            .collect();
        Json::from_value(&serde_json::Value::Array(list))
    }

    fn travel(&self, cx: &mut CallCx<'_>, map: &str, options: &TravelOptions, promise: Promise) -> ApiResult<()> {
        if options.while_here == Some(true) && !self.feature_by_name("world.travel.whileHere") {
            return Err(ApiError::not_available("world.travel.whileHere"));
        }
        use game_core::travel::BadTravel;
        let (i, arrive) = match game_core::travel::request(map, options.entrance.as_deref()) {
            Ok(to) => to,
            Err(BadTravel::Argument(why)) => return Err(ApiError::argument(why)),
            Err(BadTravel::Unknown(why)) => return Err(ApiError::new(ErrorClass::UnknownName, why)),
            Err(BadTravel::OtherAge(why)) => {
                resolve::world_travel(promise, travel_json(false, None, Some(&why)));
                return Ok(());
            }
        };
        // (the actor that starts its event: a doorway's entrance actor, as at the game's own doors)
        let starter = match options.starter.as_deref() {
            None => None,
            Some(key) => {
                let Some(h) = key_handle(key) else {
                    let shown: String = key.chars().take(40).collect();
                    return Err(ApiError::argument(format!(
                        "options.starter {shown:?} is no actor's key (actors.list's `key`)"
                    )));
                };
                let Some(a) = self.game.actors.find(cx.main()?, h) else {
                    resolve::world_travel(
                        promise,
                        travel_json(false, None, Some("its starter actor is not listed now")),
                    );
                    return Ok(());
                };
                Some(game_api::actors::ActorRef { address: a.address, serial: a.serial })
            }
        };
        self.travel_queue(
            cx,
            game_core::travel::Ask::Teleport(i, starter, arrive),
            options.while_here.unwrap_or(false),
            promise,
        );
        Ok(())
    }

    fn states(&self, _cx: &mut CallCx<'_>) -> ApiResult<Vec<String>> {
        Ok(STATES.iter().map(|s| s.name.to_owned()).collect())
    }

    fn state(&self, _cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<bool>> {
        let s = find_state(name)?;
        let Some(mgr) = game_core::flags::GameData::current() else { return Ok(None) };
        let mut on = true;
        for (h, want) in s.flags {
            let Some(v) = mgr.bool(*h) else { return Ok(None) };
            on &= v == *want;
        }
        Ok(Some(on))
    }

    fn set_state(&self, cx: &mut CallCx<'_>, name: &str, value: bool) -> ApiResult<bool> {
        let main = cx.main()?;
        let s = find_state(name)?;
        let Some(mgr) = game_core::flags::GameData::current() else { return Ok(false) };
        if self.game_mode() != GameMode::Play || game_core::state::loading(mgr) == Some(true) {
            return Ok(false);
        }
        for (h, _) in s.flags {
            if mgr.bool(*h).is_none() {
                host_sys::log::warn(&format!("world: {}: the game has no flag {h:08x}: {} not set", cx.mod_id, s.name));
                return Ok(false);
            }
        }
        for (h, on) in s.flags {
            let was = mgr.bool(*h).unwrap_or(false);
            let to = if value { *on } else { !*on };
            if mgr.set_bool_queued(&mut game_core::call::OwnThread, *h, to).is_ok() {
                self.journal.borrow_mut().write(
                    main,
                    cx.mod_id,
                    Write::Flag {
                        hash: *h,
                        kind: FlagKind::Bool,
                        name: s.name.to_owned(),
                        before: i64::from(was),
                        after: i64::from(to),
                    },
                );
            }
        }
        host_sys::log::info(&format!("world: {} set {} {}", cx.mod_id, s.name, if value { "on" } else { "off" }));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::Settlements;
    use std::sync::Arc;

    impl Services {
        /// A live ticket with the service's bookkeeping, without a player. Loader tests check owner
        /// withdrawal before a callback. The testing game exercises submission with a real origin.
        pub(crate) fn waiting_travel(
            &mut self,
            owner: Option<&str>,
            expiring: bool,
        ) -> (game_core::travel::Ticket, Arc<Settlements>) {
            let ticket = game_core::travel::ask_age(true);
            let replies = Arc::new(Settlements::default());
            let while_here = owner.map(|id| self.travel_scope(ModId::new(id)));
            self.world.get_mut().travels.push(Travel {
                ticket,
                while_here,
                promise: replies.promise(1),
                settle: resolve::player_set_age,
                frames: if expiring { TRAVEL_WAIT_FRAMES - 1 } else { 0 },
            });
            (ticket, replies)
        }
    }

    #[test]
    fn the_states_are_named_once_and_travel_answers_are_records() {
        let mut names: Vec<_> = STATES.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), STATES.len());
        assert!(find_state("trialFire").is_ok());
        assert_eq!(find_state("nope").err().map(|e| e.class), Some(ErrorClass::UnknownName));
        assert_eq!(travel_json(false, None, Some("x")).as_str(), r#"{"done":false,"map":null,"why":"x"}"#);
    }

    #[test]
    fn a_rays_answers_as_ray_hits() {
        use game_api::rays::{Answer, Hit, Kind};
        assert_eq!(ray_json(&Answer::default(), None, false).as_str(), "null", "no world");
        assert_eq!(ray_all_json(&Answer::default(), None, false).as_str(), "null");
        let miss = Answer { hit: Some(false), position: [0.0, 1.0, 0.0], distance: 3.0, ..Answer::default() };
        let v: serde_json::Value = serde_json::from_str(ray_json(&miss, None, false).as_str()).unwrap();
        assert_eq!((v["hit"].as_bool(), v["normal"].is_null(), v["kind"].is_null()), (Some(false), true, true));
        assert_eq!(ray_all_json(&miss, None, false).as_str(), "[]");
        let keese = Hit {
            position: [0.0, 8.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            distance: 2.0,
            kind: Kind::Character,
            body: 5,
            inside: false,
            center: [0.0, 8.0, 0.0],
        };
        let ground = Hit {
            position: [0.0, 6.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            distance: 4.0,
            kind: Kind::Ground,
            body: 9,
            inside: false,
            center: [0.0, 6.0, 0.0],
        };
        let a = Answer {
            hit: Some(true),
            position: keese.position,
            normal: keese.normal,
            distance: 2.0,
            kind: Kind::Character,
            body: 5,
            inside: false,
            center: keese.position,
            more: vec![ground],
        };
        let keys = [(5u64, "12.3".to_owned())];
        let v: serde_json::Value = serde_json::from_str(ray_json(&a, Some(&keys), false).as_str()).unwrap();
        assert_eq!(
            (v["kind"].as_str(), v["actorKey"].as_str(), v["inside"].as_bool()),
            (Some("character"), Some("12.3"), Some(false))
        );
        let v: serde_json::Value = serde_json::from_str(ray_json(&a, None, false).as_str()).unwrap();
        assert!(v["actorKey"].is_null(), "no actors.read: no key");
        let v: serde_json::Value = serde_json::from_str(ray_all_json(&a, Some(&keys), false).as_str()).unwrap();
        let kinds: Vec<&str> = v.as_array().unwrap().iter().filter_map(|h| h["kind"].as_str()).collect();
        assert_eq!(kinds, ["character", "ground"]);
        assert!(v[1]["actorKey"].is_null(), "the ground is no actor's");
        assert!(v[0].get("center").is_none(), "a ray's hit has no centre");
        // (a shape's: its centre, and a miss's at the sweep's end)
        let v: serde_json::Value = serde_json::from_str(ray_json(&a, None, true).as_str()).unwrap();
        assert_eq!(v["center"]["y"].as_f64(), Some(8.0));
        let v: serde_json::Value = serde_json::from_str(ray_json(&miss, None, true).as_str()).unwrap();
        assert_eq!(v["center"]["y"].as_f64(), Some(1.0));
    }

    #[test]
    fn a_shapes_size_is_checked_and_a_short_capsule_is_a_sphere() {
        use game_api::rays::Shape;
        let shape = |v: serde_json::Value| shape_of(&Json::from_value(&v).unwrap());
        assert_eq!(
            shape(serde_json::json!({ "kind": "sphere", "radius": 0.5 })).unwrap(),
            Shape::Sphere { radius: 0.5 }
        );
        for bad in [0.0, -1.0, 1e-100, 50.5] {
            assert!(shape(serde_json::json!({ "kind": "sphere", "radius": bad })).is_err(), "{bad}");
        }
        assert!(radius_of(f64::NAN).is_err());
        let capsule = |radius: f64, height: f64| {
            shape(serde_json::json!({ "kind": "capsule", "radius": radius, "height": height }))
        };
        assert_eq!(capsule(0.3, 1.6).unwrap(), Shape::Capsule { radius: 0.3, half_height: 0.5 });
        assert_eq!(capsule(0.5, 0.8).unwrap(), Shape::Sphere { radius: 0.5 }, "twice the radius or less");
        assert!(capsule(0.5, 101.0).is_err());
        assert!(capsule(0.0, 1.0).is_err(), "a capsule's radius is checked as a sphere's");
        let boxed = |x: f64, y: f64, z: f64| {
            shape(serde_json::json!({ "kind": "box", "halfExtents": { "x": x, "y": y, "z": z } }))
        };
        assert_eq!(boxed(1.0, 2.0, 0.5).unwrap(), Shape::Box { half: [1.0, 2.0, 0.5] });
        assert!(boxed(1.0, 0.0, 1.0).is_err());
        assert!(boxed(1e-100, 1.0, 1.0).is_err());
        assert!(boxed(1.0, 1e-100, 1.0).is_err());
        assert!(boxed(1.0, 1.0, 1e-100).is_err());
        // (a shape of no kind, a field it lacks or one it does not have, a field that is no number: each an ArgumentError)
        for bad in [
            serde_json::json!({ "radius": 1.0 }),
            serde_json::json!({ "kind": "cone", "radius": 1.0 }),
            serde_json::json!({ "kind": "capsule", "radius": 1.0 }),
            serde_json::json!({ "kind": "sphere", "radius": 1.0, "height": 2.0 }),
            serde_json::json!({ "kind": "box", "halfExtents": { "x": 1.0, "y": 1.0 } }),
            serde_json::json!({ "kind": "sphere", "radius": "1" }),
            serde_json::json!(1.0),
        ] {
            assert_eq!(shape(bad.clone()).err().map(|e| e.class), Some(ErrorClass::Argument), "{bad}");
        }
        // (each says what the field is: a box's half extents, an object of three numbers)
        let said = |v: serde_json::Value| shape(v).err().map(|e| e.message).unwrap_or_default();
        let halves =
            [serde_json::json!({ "x": 1.0, "y": 1.0 }), serde_json::json!(2.0), serde_json::json!({ "x": "1" })];
        for half in halves {
            let msg = said(serde_json::json!({ "kind": "box", "halfExtents": half }));
            assert_eq!(msg, "a box's halfExtents is { x, y, z }, each a number", "{half}");
        }
        assert_eq!(said(serde_json::json!({ "kind": "sphere" })), "a sphere's radius is a number");
        assert_eq!(said(serde_json::json!({ "kind": "capsule", "radius": 1.0 })), "a capsule's height is a number");
    }
}
