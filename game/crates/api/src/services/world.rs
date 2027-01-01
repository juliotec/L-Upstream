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
use game_api::clock::RATE_MAX;
use game_core::{call::OwnThread, flags, state, travel};
use game_sites::MainThread;

use crate::bindings::{CastOptions, GameMode, Permission, RayKind, RayOptions, TravelOptions, Vec3, WorldApi, resolve};
use crate::call::{CallCx, ModId, Promise};
use crate::error::{ApiError, ApiResult, ErrorClass};
use crate::journal::{FlagKind, LiveKey, Write};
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
/// Why one is given up then.
const NOT_IN_PLAY: &str = "not taken: Link was not in play (a menu, an event, a load) for 30 s";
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

/// What a travel goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TravelKind {
    /// A map (`world.travel`).
    Map,
    /// A mod's entrance (`world.travelTo`): its Promise waits until the game is known to have taken it, as its flags do.
    Entrance,
    /// The other age (`player.setAge`).
    Age,
}

struct Travel {
    promise: Promise,
    /// `world.travel`'s, `world.travelTo`'s or `player.setAge`'s resolver.
    settle: fn(Promise, Json),
    kind: TravelKind,
    ticket: travel::Ticket,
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
    waiting: Cell<Option<travel::Ticket>>,
}

impl TravelStop {
    /// Only the latest request can still be waiting in the game's single slot.
    pub fn stop(&self) {
        self.stopped.set(true);
        if let Some(ticket) = self.waiting.take() {
            travel::cancel(ticket);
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
    /// What the mods ask of the clock's speed: each mod's hold (`holdTime`) and its speed (`setTimeScale`), one of each a
    /// mod at most.
    clock: Vec<ClockAsk>,
    /// Link and the mods' exits.
    exit: ExitLatch,
    /// The travels to mods' entrances asked for and not yet taken (or not).
    arrivals: Vec<ArrivalAsk>,
    /// The entrance of a mod's Link was last taken to.
    pub(super) arrived: Option<Arrived>,
}

impl WorldService {
    /// A travel to an entrance is asked for, and not yet taken or given up.
    pub(super) fn arrivals_asked(&self) -> bool {
        !self.arrivals.is_empty()
    }

    /// The entrances asked for, with their mods' names.
    #[cfg(test)]
    pub(super) fn arrival_names(&self) -> Vec<&str> {
        self.arrivals.iter().map(|a| a.name.as_str()).collect()
    }
}

/// Whether an exit is open now, by its flag as `read` gives it: a flag that can't be read leaves it shut.
fn exit_open(e: &content::plan::Exit, read: impl Fn(&str) -> Option<bool>) -> bool {
    e.when.as_ref().is_none_or(|(flag, set)| read(flag) == Some(*set))
}

/// Frames before an exit whose travel was not taken is asked for again, Link still in it (2 s at 60).
const EXIT_AGAIN: i64 = 120;

/// Link and the mods' exits: an exit's travel is asked for once each time he steps into one, and again (after
/// [`EXIT_AGAIN`]) while he stays in it when that travel was not taken.
#[derive(Debug, Default)]
struct ExitLatch {
    /// He is in an exit whose travel was asked for, or he arrived inside one: none is asked for until he is out of every
    /// exit.
    held: bool,
    /// The frame before which no exit is asked for (the last one's travel was not taken).
    again_at: i64,
    /// Why the last ask was not taken, said once while Link stays in the exit.
    said: Option<String>,
}

impl ExitLatch {
    /// A frame in play, Link in an exit or not: whether its travel is asked for now.
    fn frame(&mut self, inside: bool, frame: i64) -> bool {
        if !inside {
            // (out of every exit: the next one he steps into is asked for at once)
            self.held = false;
            self.again_at = 0;
            self.said = None;
            return false;
        }
        if self.held || frame < self.again_at {
            return false;
        }
        self.held = true;
        true
    }

    /// A map loads: wherever Link arrives, inside an exit too (an entrance placed in one), it is not taken until he has
    /// stepped out of it.
    fn loading(&mut self) {
        self.held = true;
    }

    /// The exit's travel was not taken (refused, or Link was not in play long enough): asked for again in a while.
    fn not_taken(&mut self, frame: i64) {
        self.held = false;
        self.again_at = frame + EXIT_AGAIN;
    }

    /// Whether `why` is said now: once while Link stays in the exit, and again when it changes.
    fn say(&mut self, why: &str) -> bool {
        if self.said.as_deref() == Some(why) {
            return false;
        }
        self.said = Some(why.to_owned());
        true
    }
}

/// Link the child, from the game's data now (the travel's status cache, refreshed at most every 250 ms, is a change
/// behind after an age switch); the cache's when the data cannot be read.
pub(super) fn child_now(mgr: Option<flags::GameData>) -> bool {
    mgr.and_then(state::child).or_else(|| travel::situation().map(|s| s.child)).unwrap_or(true)
}

/// The map Link is in, from the game's data now (the cache is the last map's just after a load); the cache's when the
/// data cannot be read.
fn map_now(mgr: Option<flags::GameData>) -> Option<String> {
    mgr.and_then(state::map).filter(|m| !m.is_empty()).or_else(travel::current_map)
}

/// The mod's entrance Link was last taken to: its maps (the child's, the adult's: a save loading may be of either age),
/// and its flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Arrived {
    pub(super) maps: [Option<String>; 2],
    pub(super) flag: Option<String>,
}

impl Arrived {
    fn is_in(&self, map: &str) -> bool {
        self.maps.iter().flatten().any(|m| m == map)
    }
}

/// A travel to a mod's entrance asked for, until it is taken or not.
struct ArrivalAsk {
    ticket: travel::Ticket,
    /// The flags it changed: each one's hash, the value it had and the value it was given (put back when not taken).
    undo: Vec<(u32, bool, bool)>,
    to: Arrived,
    /// The map it goes to.
    map: String,
    /// The entrance with its mod's name, kept with the save once Link is there.
    name: String,
    /// The map asked for is the one Link was in: no load comes between.
    here: bool,
    /// An exit's.
    exit: bool,
    /// The save data it was asked in ([`crate::storage::Storage::save_serial`]).
    save: u32,
    frames: i64,
}

/// What came of a travel's ticket: `None` while it waits; taken; or not, with why (`None`: a later ask replaced it).
fn taken(state: &travel::TicketState) -> Option<Result<(), Option<String>>> {
    use travel::{Outcome, TicketState};
    match state {
        TicketState::Waiting => None,
        TicketState::Done(Outcome::Sent { accepted: true, .. } | Outcome::AlreadyThatAge) => Some(Ok(())),
        TicketState::Done(Outcome::Sent { accepted: false, .. }) => {
            Some(Err(Some("the game's event manager did not take the request".to_owned())))
        }
        TicketState::Done(Outcome::Refused(why)) => Some(Err(Some(why.to_string()))),
        TicketState::Gone => Some(Err(None)),
    }
}

/// Why a travel to an entrance cannot be asked now, as its flags would change under another travel that may still read
/// them: an earlier one to an entrance that Link's update took and has not settled (`queued`: whether each earlier one
/// still waits to be taken; one that waits is replaced, its flags put back first), or a travel the game has under way
/// (`under_way`: its 8 s guard, a map loading). `None`: it may be asked.
fn ask_blocked(queued: impl IntoIterator<Item = bool>, under_way: Option<&'static str>) -> Option<&'static str> {
    if queued.into_iter().any(|q| !q) {
        return Some("an earlier travel to an entrance is still being taken");
    }
    under_way
}

/// The flags of a map's entrances (`flags`, the target's left out) that a travel into it clears: every one, in a map Link
/// is not in. In his own (`here`), the entrance he stands at keeps its flag, or the travel is refused: the one he was last
/// taken to (`arrived`); when that is not known (he came by the game's own way, or a save loaded), every flag set now
/// (`set`) stays, and from that travel on it is known.
fn flags_cleared(
    flags: Vec<String>,
    map: &str,
    here: Option<&str>,
    arrived: Option<&Arrived>,
    set: impl Fn(&str) -> bool,
) -> Vec<String> {
    if here != Some(map) {
        return flags;
    }
    match arrived.filter(|a| a.is_in(map)) {
        Some(a) => flags.into_iter().filter(|f| a.flag.as_deref() != Some(f.as_str())).collect(),
        None => flags.into_iter().filter(|f| !set(f)).collect(),
    }
}

/// A mod's hold on the clock (`world.holdTime`), or its speed of it (`world.setTimeScale`).
struct ClockAsk {
    owner: ModId,
    /// The speed; `None` the hold: while any mod has one, the clock runs at 0.
    rate: Option<f64>,
    live: LiveKey,
}

fn event_json(played: bool, why: Option<&str>) -> Json {
    Json::from_value(&serde_json::json!({ "played": played, "why": why })).unwrap_or_else(|_| Json::null())
}

/// The speed the clock runs at for these mods' holds and speeds: 0 while one holds it, else the product of the speeds
/// (so the order the mods ran in does not matter), at most the game side's cap. A speed of 0 stops it whatever the
/// others; the others are multiplied as a sum of their logarithms, which no number of fast or slow ones overflows, nor
/// one too small for a float's full precision.
fn clock_rate_of(held: bool, rates: &[f64]) -> f64 {
    if held || rates.iter().any(|&r| r <= 0.0) {
        return 0.0;
    }
    let sum: f64 = rates.iter().map(|r| r.log2()).sum();
    sum.exp2().min(f64::from(RATE_MAX))
}

impl ClockAsk {
    /// Whether it is `id`'s hold (`hold`), or its speed.
    fn is(&self, id: &ModId, hold: bool) -> bool {
        &self.owner == id && self.rate.is_none() == hold
    }
}

/// What a mod's hold on the clock (`hold`), or its speed of it, is called in the log and the journal.
fn clock_what(hold: bool) -> &'static str {
    if hold { "a hold on the clock (world.holdTime)" } else { "a speed of the clock (world.setTimeScale)" }
}

/// A time of day as the clock takes it: at most the day's last second, so 23.9999 stays in the day.
fn seconds_of(hours: f64) -> u64 {
    (hours * 3600.0).round().min(86_399.0) as u64
}

/// How far it is from `from` on to `to` by the clock, in hours: 0 up to 24.
fn hours_on(from: f64, to: f64) -> f64 {
    (to - from).rem_euclid(24.0)
}

/// Whether `h` is in the hours `[from, to)`, over midnight where `to` is the earlier (the same: the whole day).
fn in_hours(h: f64, [from, to]: [f64; 2]) -> bool {
    if from == to {
        true
    } else if from < to {
        (from..to).contains(&h)
    } else {
        h >= from || h < to
    }
}

/// The whole hours the clock passed from `from` to `to`, in order.
pub(crate) fn hours_passed(from: f64, to: f64) -> Vec<i64> {
    let on = hours_on(from, to);
    // (set back by less than an hour, as a held clock is, is no day gone by)
    if on > 23.0 {
        return Vec::new();
    }
    let first = from.floor() + 1.0;
    (0..24).map(|k| first + f64::from(k)).take_while(|h| h - from <= on).map(|h| h.rem_euclid(24.0) as i64).collect()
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

    fn travel_queue(&self, cx: &CallCx<'_>, request: travel::Ask, while_here: bool, promise: Promise) {
        use travel::{self, Ask};
        let (kind, settle): (TravelKind, fn(Promise, Json)) = match request {
            Ask::Age { .. } | Ask::AgeAtPlayer { .. } => (TravelKind::Age, resolve::player_set_age),
            Ask::Teleport(..) => (TravelKind::Map, resolve::world_travel),
            Ask::Place(_) => (TravelKind::Entrance, resolve::world_travel_to),
        };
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
                Ask::Place(to) => Some(travel::ask_place(to)),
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
        w.travels.push(Travel { promise, settle, kind, ticket, while_here: scope, frames: 0 });
        host_sys::log::info(&format!(
            "travel: {} asked for {} (ticket {})",
            cx.mod_id,
            if kind == TravelKind::Age { "an age switch" } else { "a map change" },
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
        use travel::Ask;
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
                        travel::cancel(t.ticket);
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
                    travel::cancel(t.ticket);
                } else {
                    travel::cancel_if_left(t.ticket);
                }
            }
        }
    }

    /// A travel to a mod's entrance asked for: its flag set, and the flags of the map's other entrances cleared
    /// ([`flags_cleared`]: in the map Link is in, the entrance he stands at keeps its own). What it changed is put back
    /// when the travel is not taken ([`Services::arrivals_settle`]). `name`: the entrance with its mod's, kept with the
    /// save once the travel is taken. Why not, when it cannot be asked for: no flag is changed while another travel
    /// could still read them ([`ask_blocked`]).
    pub(crate) fn arrival_ask(
        &self,
        name: &str,
        a: &content::plan::Arrival,
        exit: bool,
    ) -> Result<travel::Ticket, &'static str> {
        let mgr = flags::GameData::current().ok_or("no save is loaded")?;
        let queued: Vec<bool> = self.world.borrow().arrivals.iter().map(|w| travel::queued(w.ticket)).collect();
        if let Some(why) = ask_blocked(queued, travel::under_way()) {
            return Err(why);
        }
        let child = child_now(Some(mgr));
        let map = a.maps[usize::from(!child)].as_deref().ok_or("the entrance has no map for Link's age")?;
        if !self.content_map_there(map) {
            return Err(
                "the entrance is in another mod's map, which is not there (that mod is off, or has no such map)",
            );
        }
        let to = travel::place(map, &a.start, &a.boot).ok_or("the entrance's names are too long")?;
        // (an earlier travel to an entrance that still waits to be taken is replaced by this one: its flags are put back
        // first, so this one's are set over the game's own; one Link's update took meanwhile is left to settle)
        self.arrivals_withdraw();
        if !self.world.borrow().arrivals.is_empty() {
            return Err("an earlier travel to an entrance is still being taken");
        }
        let had = |flag: &str| {
            let h = super::game::flag_hash(flag);
            mgr.bool(h).map(|v| (h, v))
        };
        let mut undo = Vec::new();
        let mut set = |(h, was): (u32, bool), v: bool| {
            let done = mgr.set_bool(h, v).is_ok();
            if done && was != v {
                undo.push((h, was, v));
            }
            done
        };
        // (the target's first: without it there is nothing to ask, and nothing is changed)
        if let Some(f) = &a.flag
            && !had(f).is_some_and(|h| set(h, true))
        {
            return Err("the game has no flag of the entrance's (its content was not added)");
        }
        let here = map_now(Some(mgr));
        let arrived = self.world.borrow().arrived.clone();
        let all = self.content_arrival_flags(map, a.flag.as_deref());
        let is_set = |f: &str| had(f).is_some_and(|(_, v)| v);
        for f in flags_cleared(all, map, here.as_deref(), arrived.as_ref(), is_set) {
            if let Some(h) = had(&f) {
                set(h, false);
            }
        }
        let ticket = travel::ask_place(to);
        let mut w = self.world.borrow_mut();
        let to = Arrived { maps: a.maps.clone(), flag: a.flag.clone() };
        let (name, here, map) = (name.to_owned(), here.as_deref() == Some(map), map.to_owned());
        let save = self.storage.borrow().save_serial();
        w.arrivals.push(ArrivalAsk { ticket, undo, to, map, name, here, exit, save, frames: 0 });
        Ok(ticket)
    }

    /// The travels to entrances asked for that still wait to be taken, withdrawn: each one's flags put back (each still as
    /// it left it) and an exit's asked for again. One Link's update took already is left to settle.
    fn arrivals_withdraw(&self) {
        let asks = std::mem::take(&mut self.world.borrow_mut().arrivals);
        let frame = self.frame_no();
        for a in asks {
            if travel::withdraw(a.ticket) {
                self.arrival_undo(a, frame, "replaced by a later travel");
            } else {
                self.world.borrow_mut().arrivals.push(a);
            }
        }
    }

    /// Another save was loaded, or the title screen came: the travels to entrances that wait were the last save's. Each is
    /// given up, so that Link's next updates neither send it again nor take him for its arrival, and its flags are put
    /// back. One taken is left to settle, and is no arrival of this save's.
    pub(super) fn arrivals_drop(&self) {
        let asks = std::mem::take(&mut self.world.borrow_mut().arrivals);
        let frame = self.frame_no();
        for a in asks {
            if travel::give_up(a.ticket) {
                self.arrival_undo(a, frame, "another save was loaded");
            } else {
                self.world.borrow_mut().arrivals.push(a);
            }
        }
    }

    /// A travel to an entrance not taken: the flags it changed put back (each still as it left it), and an exit's asked
    /// for again while Link stays in it.
    fn arrival_undo(&self, a: ArrivalAsk, frame: i64, why: &str) {
        if let Some(mgr) = flags::GameData::current() {
            for (h, was, given) in a.undo {
                if mgr.bool(h) == Some(given) {
                    let _ = mgr.set_bool(h, was);
                }
            }
        }
        if a.exit {
            self.world.borrow_mut().exit.not_taken(frame);
            let to = a.map;
            host_sys::log::warn(&format!("travel: an exit's travel to {to} was not taken: {why}; asked again"));
        }
    }

    /// The travels to entrances asked for, as they are taken or not: one taken is where Link arrives; one not taken has
    /// the flags it changed put back (each still as it left it), and an exit's is asked for again while he stays in it.
    /// One the event manager answered 0 to waits for the game's follow-up, which may send it once more and have it taken
    /// ([`travel::ticket_outcome`]): its flags stay until then.
    ///
    /// Before the save's moments are handled ([`Services::save_frame`]): the game may ask for a save as soon as it took the
    /// travel, before the next of these frames, and that save names the entrance.
    pub(super) fn arrivals_settle(&self, main: &MainThread) {
        if self.world.borrow().arrivals.is_empty() {
            return;
        }
        let asks = std::mem::take(&mut self.world.borrow_mut().arrivals);
        let frame = self.frame_no();
        for mut a in asks {
            // (one the event manager answered 0 to waits for the game's follow-up, which may send it once more and have it
            // taken: its flags stay until then)
            let (state, follows) = travel::ticket_outcome(a.ticket);
            let result = if follows { None } else { taken(&state) };
            let why = match result {
                // (withdrawn after 30 s, but only while it still waits for Link's update: one that update took since the
                // look above, or answered 0, the game may still take, and Link's update or another save's load ends that
                // wait)
                None if follows || a.frames < TRAVEL_WAIT_FRAMES || !travel::withdraw(a.ticket) => {
                    a.frames += i64::from(!follows);
                    self.world.borrow_mut().arrivals.push(a);
                    continue;
                }
                None => NOT_IN_PLAY.to_owned(),
                // (taken in the save that was loaded over since: no arrival of this one's)
                Some(Ok(())) if a.save != self.storage.borrow().save_serial() => continue,
                Some(Ok(())) => {
                    self.arrival_asked(main, a.name, &a.map, a.here);
                    self.world.borrow_mut().arrived = Some(a.to);
                    continue;
                }
                // (another travel replaced it, a map's or an age switch's: it will not be taken)
                Some(Err(None)) => "replaced by a later travel".to_owned(),
                Some(Err(Some(why))) => why,
            };
            self.arrival_undo(a, frame, &why);
        }
    }

    /// The mods' exits: Link in one of them is taken to its entrance.
    fn exits_step(&self) {
        // (asked first: with no exit the game's state is not read)
        if !self.content_has_exits() {
            return;
        }
        let mode = self.game_mode();
        if mode == GameMode::Loading {
            self.world.borrow_mut().exit.loading();
        }
        if mode != GameMode::Play {
            return;
        }
        let (mgr, p) = (flags::GameData::current(), game_core::player::read());
        let Some(map) = map_now(mgr) else { return };
        let Some(at) = p.pos.filter(|_| p.present) else { return };
        let at = at.map(f64::from);
        let read = |flag: &str| mgr.and_then(|m| m.bool(super::game::flag_hash(flag)));
        let inside = self.content_exits(&map).into_iter().find(|(_, e)| e.holds_link(at) && exit_open(e, read));
        let frame = self.frame_no();
        if !self.world.borrow_mut().exit.frame(inside.is_some(), frame) {
            return;
        }
        let Some((id, exit)) = inside else { return };
        let asked = match self.content_arrival(&id, &exit.to) {
            Some(a) => self.arrival_ask(&self.arrival_name(&id, &exit.to), &a, true).map(|_| ()),
            None => Err("no such entrance (its mod is off, or has none of that id)"),
        };
        match asked {
            Ok(()) => host_sys::log::info(&format!("travel: {id}: an exit in {map} to {}", exit.to)),
            Err(why) => {
                // (not asked: asked again in a while as Link stays in it, as one not taken is; said once)
                let mut w = self.world.borrow_mut();
                w.exit.not_taken(frame);
                if w.exit.say(why) {
                    host_sys::log::warn(&format!("travel: {id}: an exit in {map} to {}: {why}; asked again", exit.to));
                }
            }
        }
    }

    /// The Teleport list's place of a mod's, once it was picked ([`crate::mod_places`]): the travel there, as
    /// `world.travelTo` asks for it.
    fn place_step(&self) {
        let Some(p) = crate::mod_places::take() else { return };
        let to = format!(":{}", p.entrance);
        let asked = match self.content_arrival(&ModId::new(&*p.mod_id), &to) {
            Some(a) => self.arrival_ask(&format!("{}{to}", p.mod_id), &a, false).map(|_| ()),
            None => Err("no such entrance"),
        };
        match asked {
            Ok(()) => host_sys::log::info(&format!("travel: the Teleport list: to {}{to}", p.mod_id)),
            // (picked before the last travel is done: it goes once it is, as a press that does nothing would be a puzzle)
            Err(why) if travel::under_way().is_some() || !self.world.borrow().arrivals.is_empty() => {
                let line = format!("travel: the Teleport list: to {}{to}: {why}", p.mod_id);
                match crate::mod_places::again(p) {
                    Some(0) => host_sys::log::info(&format!("{line}; it waits")),
                    Some(_) => {}
                    None => host_sys::log::warn(&format!("{line}; let go")),
                }
            }
            Err(why) => host_sys::log::warn(&format!("travel: the Teleport list: to {}{to}: {why}", p.mod_id)),
        }
    }

    /// The clock's speed handed to the game side, from the mods' holds and speeds as they are now.
    fn clock_rate_publish(&self) {
        let w = self.world.borrow();
        let rates: Vec<f64> = w.clock.iter().filter_map(|a| a.rate).collect();
        self.game.clock.set_rate(clock_rate_of(rates.len() < w.clock.len(), &rates) as f32);
    }

    /// The mod's hold on the clock (`rate` none) or its speed of it taken: a live effect of the mod's, logged as it is
    /// first taken. One it has already stands, its speed changed.
    fn clock_take(&self, main: &MainThread, id: &ModId, rate: Option<f64>) {
        let had = match self.world.borrow_mut().clock.iter_mut().find(|a| a.is(id, rate.is_none())) {
            Some(a) => {
                a.rate = rate;
                true
            }
            None => false,
        };
        if !had {
            let (owner, hold) = (id.clone(), rate.is_none());
            let live = self.live_add(main, id, clock_what(hold).to_owned(), move |s, _| {
                s.clock_drop(&owner, hold);
            });
            self.world.borrow_mut().clock.push(ClockAsk { owner: id.clone(), rate, live });
            let at = rate.map_or_else(String::new, |r| format!(": {r}x"));
            host_sys::log::info(&format!("mods: {id}: takes {}{at}", clock_what(hold)));
        }
        self.clock_rate_publish();
    }

    /// The mod's hold on the clock (`hold`) or its speed of it ended, the clock's speed made again without it: its live
    /// effect's key, if it had one.
    fn clock_drop(&self, id: &ModId, hold: bool) -> Option<LiveKey> {
        let gone = {
            let mut w = self.world.borrow_mut();
            let i = w.clock.iter().position(|a| a.is(id, hold))?;
            w.clock.remove(i)
        };
        self.clock_rate_publish();
        host_sys::log::info(&format!("mods: {id}: lets go of {}", clock_what(hold)));
        Some(gone.live)
    }

    /// The holds on the clock and speeds of it of the mods the player took `state.write` from let go: a clock never stays
    /// stopped for a mod that may not stop it. With the permission back, the mod asks again.
    fn clock_rights_step(&self) {
        let w = self.world.borrow();
        let may_not = |a: &&ClockAsk| !self.delivers(&a.owner, Permission::StateWrite);
        let gone: Vec<(ModId, bool)> =
            w.clock.iter().filter(may_not).map(|a| (a.owner.clone(), a.rate.is_none())).collect();
        drop(w);
        for (id, hold) in gone {
            self.live_end(self.clock_drop(&id, hold));
        }
    }

    /// The running mods' flags bound to the clock's hours set as the clock has them (in play and while a map loads),
    /// before `hourPassed` is told (`hours_step`): the live value at once, so a listener and the game's next update (a
    /// map's flow) read the hour's, and the game's own setter too, so the save's copy follows. With no such flag, nothing
    /// is read (the bindings are indexed as the mods' content is added).
    pub(crate) fn clock_flags_step(&self) {
        let mut clock: Option<Option<(f64, flags::GameData)>> = None;
        let mut changed: Vec<(flags::GameData, u32, bool)> = Vec::new();
        self.content_hour_binds(|flag, hours| {
            let at = *clock
                .get_or_insert_with(|| self.game.state.read().and_then(|s| s.hours).zip(flags::GameData::current()));
            let Some((now, mgr)) = at else { return };
            let want = in_hours(now, hours);
            if mgr.bool(flag).is_some_and(|v| v != want) {
                changed.push((mgr, flag, want));
            }
        });
        // (the game's setter called with no service borrowed: it is a call into the game)
        for (mgr, flag, want) in changed {
            let _ = mgr.set_bool_queued(&mut OwnThread, flag, want);
            let _ = mgr.set_bool(flag, want);
        }
    }

    /// The world's frame (after `update`, before the Promises settle): the rays answered or given up, and the travels
    /// taken settled.
    pub(crate) fn world_step(&mut self, main: &MainThread) {
        self.check_travel();
        self.clock_rights_step();
        self.arrivals_step(main);
        self.adventure_step(main);
        self.exits_step();
        self.place_step();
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
            use travel::{Outcome, TicketState};
            let entrance = t.kind == TravelKind::Entrance;
            let (state, follows) = travel::ticket_outcome(t.ticket);
            let follows = entrance && follows;
            match if follows { TicketState::Waiting } else { state } {
                TicketState::Waiting => {
                    // (as its flags wait: `arrivals_settle`)
                    t.frames += i64::from(!follows);
                    if follows || t.frames < TRAVEL_WAIT_FRAMES || !travel::withdraw(t.ticket) {
                        w.travels.push(t);
                        continue;
                    }
                    (t.settle)(t.promise, travel_json(false, None, Some(NOT_IN_PLAY)));
                }
                TicketState::Done(Outcome::Sent { map, accepted }) => {
                    let why = (!accepted).then_some("the game's event manager did not take the request");
                    // (an entrance's not taken: its flags are put back, so Link is not on his way)
                    let done = accepted || !entrance;
                    (t.settle)(t.promise, travel_json(done, done.then_some(map.as_str()), why));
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
                travel::cancel(t.ticket);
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
                travel::cancel(t.ticket);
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
            .map_while(|i| Some((travel::DESTINATIONS.get(i)?.name, travel::destination_maps(i)?)))
            .map(|(name, (child, adult))| serde_json::json!({ "name": name, "child": child, "adult": adult }))
            .collect();
        Json::from_value(&serde_json::Value::Array(list))
    }

    fn travel(&self, cx: &mut CallCx<'_>, map: &str, options: &TravelOptions, promise: Promise) -> ApiResult<()> {
        if options.while_here == Some(true) && !self.feature_by_name("world.travel.whileHere") {
            return Err(ApiError::not_available("world.travel.whileHere"));
        }
        use travel::BadTravel;
        let (i, arrive) = match travel::request(map, options.entrance.as_deref()) {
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
        self.travel_queue(cx, travel::Ask::Teleport(i, starter, arrive), options.while_here.unwrap_or(false), promise);
        Ok(())
    }

    fn travel_to(&self, cx: &mut CallCx<'_>, entrance: &str, promise: Promise) -> ApiResult<()> {
        let Some(a) = self.content_arrival(cx.mod_id, entrance) else {
            let shown: String = entrance.chars().take(80).collect();
            return Err(ApiError::argument(format!(
                "{shown:?} is no entrance of a mod's (content.entrance): \":Id\" or entrance()'s result of this one's, \
                 \"owner/name:Id\" another's"
            )));
        };
        if self.world.borrow().travels.len() >= TRAVELS {
            resolve::world_travel_to(promise, travel_json(false, None, Some("too many travels waiting")));
            return Ok(());
        }
        match self.arrival_ask(&self.arrival_name(cx.mod_id, entrance), &a, false) {
            Ok(ticket) => {
                self.world.borrow_mut().travels.push(Travel {
                    promise,
                    settle: resolve::world_travel_to,
                    kind: TravelKind::Entrance,
                    ticket,
                    while_here: None,
                    frames: 0,
                });
            }
            Err(why) => resolve::world_travel_to(promise, travel_json(false, None, Some(why))),
        }
        Ok(())
    }

    fn set_time(&self, cx: &mut CallCx<'_>, hours: f64) -> ApiResult<bool> {
        if !(0.0..24.0).contains(&hours) {
            return Err(ApiError::argument(format!("a time of day is 0 up to 24 hours, not {hours}")));
        }
        // (a time asked for while the story holds the clock is dropped by the game, and its lock is a flag of the save's:
        // the player's Time of day lets it go, a mod's call does not)
        Ok(self.game_mode() == GameMode::Play && self.game.clock.set(cx.main()?, seconds_of(hours)))
    }

    fn hold_time(&self, cx: &mut CallCx<'_>, hold: bool) -> ApiResult<bool> {
        if !self.game.clock.rate_settable() {
            return Ok(false);
        }
        if hold {
            self.clock_take(cx.main()?, cx.mod_id, None);
        } else {
            self.live_end(self.clock_drop(cx.mod_id, true));
        }
        Ok(true)
    }

    fn set_time_scale(&self, cx: &mut CallCx<'_>, scale: f64) -> ApiResult<bool> {
        let max = f64::from(RATE_MAX);
        if !(0.0..=max).contains(&scale) {
            return Err(ApiError::argument(format!("a speed of the clock is 0 up to {max}, not {scale}")));
        }
        if !self.game.clock.rate_settable() {
            return Ok(false);
        }
        if scale == 1.0 {
            self.live_end(self.clock_drop(cx.mod_id, false));
        } else {
            self.clock_take(cx.main()?, cx.mod_id, Some(scale));
        }
        Ok(true)
    }

    fn time_scale(&self, _cx: &mut CallCx<'_>) -> ApiResult<f64> {
        Ok(f64::from(self.game.clock.rate()))
    }

    fn states(&self, _cx: &mut CallCx<'_>) -> ApiResult<Vec<String>> {
        Ok(STATES.iter().map(|s| s.name.to_owned()).collect())
    }

    fn state(&self, _cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<bool>> {
        let s = find_state(name)?;
        let Some(mgr) = flags::GameData::current() else { return Ok(None) };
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
        let Some(mgr) = flags::GameData::current() else { return Ok(false) };
        if self.game_mode() != GameMode::Play || state::loading(mgr) == Some(true) {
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
            if mgr.set_bool_queued(&mut OwnThread, *h, to).is_ok() {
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
        ) -> (travel::Ticket, Arc<Settlements>) {
            let ticket = travel::ask_age(true);
            let replies = Arc::new(Settlements::default());
            let while_here = owner.map(|id| self.travel_scope(ModId::new(id)));
            self.world.get_mut().travels.push(Travel {
                ticket,
                while_here,
                kind: TravelKind::Age,
                promise: replies.promise(1),
                settle: resolve::player_set_age,
                frames: if expiring { TRAVEL_WAIT_FRAMES - 1 } else { 0 },
            });
            (ticket, replies)
        }
    }

    #[test]
    fn a_travel_to_an_entrance_waits_while_another_could_read_its_flags() {
        assert_eq!(ask_blocked([], None), None, "none under way");
        assert_eq!(ask_blocked([true, true], None), None, "earlier ones not taken yet: replaced, their flags put back");
        assert_eq!(
            ask_blocked([true, false], None),
            Some("an earlier travel to an entrance is still being taken"),
            "one taken by Link's update and not settled: its flags stay as they are"
        );
        let busy = Some("a travel is under way (the game takes one each 8 s)");
        assert_eq!(ask_blocked([], busy), busy, "the game's travel under way: refused before any flag is changed");
    }

    /// A travel to an entrance in another map, asked for and waiting.
    fn asked_for_the_cave(s: &mut Services) -> travel::Ticket {
        let to = travel::place("Cave", "Gate", "Walk").expect("a place");
        let ticket = travel::ask_place(to);
        let save = s.storage.get_mut().save_serial();
        s.world.get_mut().arrivals.push(ArrivalAsk {
            ticket,
            undo: Vec::new(),
            to: Arrived { maps: [Some("Cave".to_owned()), None], flag: None },
            map: "Cave".to_owned(),
            name: "a/b:Gate".to_owned(),
            here: false,
            exit: false,
            save,
            frames: 0,
        });
        ticket
    }

    #[test]
    fn a_save_asked_for_as_the_game_takes_a_travel_holds_its_arrival() {
        use super::super::adventure::{ARRIVAL, STORE};
        use crate::storage::{Note, Scope};
        travel::fake::alone();
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        s.storage.get_mut().attach(&main, STORE, crate::manifest::Version::default());
        let notes = s.storage.get_mut().notes();
        notes.note(Note::Read(0));
        s.save_frame(&main, 0, None);
        let ticket = asked_for_the_cave(&mut s);
        // (between two of the host's frames: the game takes the travel, then asks for its autosave)
        travel::fake::answered(ticket, "Cave", true);
        notes.note(Note::Request);
        s.save_frame(&main, 0, None);
        notes.note(Note::Written(0));
        s.save_frame(&main, 0, None);
        notes.note(Note::Read(0));
        s.save_frame(&main, 0, None);
        let kept = s.storage.get_mut().get(&main, STORE, Scope::Save, ARRIVAL).expect("read");
        assert_eq!(kept.as_deref(), Some("\"a/b:Gate\""), "the autosave's own");
    }

    #[test]
    fn a_save_loaded_over_a_waiting_travel_keeps_its_own_arrival() {
        use super::super::adventure::{ARRIVAL, STORE};
        use crate::storage::{Note, Scope};
        travel::fake::alone();
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        s.storage.get_mut().attach(&main, STORE, crate::manifest::Version::default());
        let notes = s.storage.get_mut().notes();
        notes.note(Note::Read(0));
        s.save_frame(&main, 0, None);
        s.storage.get_mut().set(&main, STORE, Scope::Save, ARRIVAL, "\"a/b:Door\"").expect("kept");
        notes.note(Note::Request);
        notes.note(Note::Written(0));
        s.save_frame(&main, 0, None);
        // (the travel's flags: the gate's set, another entrance's cleared)
        let (gate, other) = (0x1111, 0x2222);
        flags::fake_bools(0x9100_0000, &[(gate, true), (other, false)]);
        let mgr = flags::GameData::current().expect("the game's data");
        // (that save is in the gate's map, so Link reads as arrived there; or he does not)
        for arrived in [true, false] {
            assert!(mgr.set_bool(gate, true).is_ok() && mgr.set_bool(other, false).is_ok());
            let ticket = asked_for_the_cave(&mut s);
            s.world.get_mut().arrivals[0].undo = vec![(gate, false, true), (other, true, false)];
            travel::fake::answered(ticket, "Cave", false);
            notes.note(Note::Read(0));
            s.save_frame(&main, 0, None);
            assert!(s.world.get_mut().arrivals.is_empty(), "given up as the save loads");
            assert_eq!((mgr.bool(gate), mgr.bool(other)), (Some(false), Some(true)), "before its own are set");
            travel::fake::answered(ticket, "Cave", arrived);
            s.save_frame(&main, 0, None);
            let kept = s.storage.get_mut().get(&main, STORE, Scope::Save, ARRIVAL).expect("read");
            assert_eq!(kept.as_deref(), Some("\"a/b:Door\""), "the loaded save's own");
            assert!(s.world.get_mut().arrived.is_none());
        }
    }

    /// The game takes a travel, and another save is loaded before the host's next frame: that save keeps its own arrival,
    /// though Link is in the map the travel went to.
    #[test]
    fn a_save_loaded_as_the_game_takes_a_travel_keeps_its_own_arrival() {
        use super::super::adventure::{ARRIVAL, STORE};
        use crate::storage::{Note, Scope};
        travel::fake::alone();
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        s.arrivals_step(&main);
        let notes = s.storage.get_mut().notes();
        notes.note(Note::Read(0));
        s.save_frame(&main, 0, None);
        s.storage.get_mut().set(&main, STORE, Scope::Save, ARRIVAL, "\"a/b:Door\"").expect("kept");
        notes.note(Note::Request);
        notes.note(Note::Written(0));
        s.save_frame(&main, 0, None);
        s.arrivals_step(&main);
        let kept = |s: &mut Services| s.storage.get_mut().get(&main, STORE, Scope::Save, ARRIVAL).expect("read");
        travel::fake::link_in("Cave");
        for load in [true, false] {
            let ticket = asked_for_the_cave(&mut s);
            s.world.get_mut().arrivals[0].here = true;
            travel::fake::answered(ticket, "Cave", true);
            if load {
                notes.note(Note::Read(0));
            }
            s.save_frame(&main, 0, None);
            s.arrivals_step(&main);
            let own = if load { "\"a/b:Door\"" } else { "\"a/b:Gate\"" };
            assert_eq!(kept(&mut s).as_deref(), Some(own), "a save loaded: {load}");
        }
    }

    #[test]
    fn a_travel_answered_0_keeps_its_flags_until_its_word_or_another_save() {
        use crate::storage::Note;
        travel::fake::alone();
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        s.storage.get_mut().watch(&main);
        let notes = s.storage.get_mut().notes();
        let ticket = asked_for_the_cave(&mut s);
        travel::fake::answered(ticket, "Cave", false);
        s.arrivals_settle(&main);
        assert_eq!(s.world.get_mut().arrivals.len(), 1, "the follow-up may send it again: its flags stay");
        s.world.get_mut().arrivals[0].frames = TRAVEL_WAIT_FRAMES;
        s.save_frame(&main, 0, Some(false));
        s.arrivals_settle(&main);
        assert_eq!(
            s.world.get_mut().arrivals.len(),
            1,
            "the pause menu open, however long: the game may take it after"
        );
        notes.note(Note::Read(0));
        s.save_frame(&main, 0, Some(false));
        assert!(s.world.get_mut().arrivals.is_empty(), "another save loaded: given up");
        let (state, follows) = travel::ticket_outcome(ticket);
        assert!(!follows && matches!(taken(&state), Some(Err(_))), "and not sent again behind its back");
        assert!(s.world.get_mut().arrived.is_none());
        // (one Link's update has not taken is given up after its 30 s, and by the title screen)
        for title in [false, true] {
            let ticket = asked_for_the_cave(&mut s);
            s.arrivals_settle(&main);
            assert_eq!(s.world.get_mut().arrivals.len(), 1);
            s.world.get_mut().arrivals[0].frames = if title { 0 } else { TRAVEL_WAIT_FRAMES };
            s.save_frame(&main, 0, Some(title));
            s.arrivals_settle(&main);
            assert!(s.world.get_mut().arrivals.is_empty());
            assert_eq!(travel::ticket_state(ticket), travel::TicketState::Gone);
        }
    }

    /// Link's update takes the ask between the look at it and its withdrawal after 30 s, and the game answers 0: the travel
    /// may still come, so its flags and its Promise wait on.
    #[test]
    fn a_travel_taken_as_its_time_runs_out_waits_on() {
        use crate::call::Settlements;
        use crate::value::Value;
        use travel::fake;
        fake::alone();
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let ticket = asked_for_the_cave(&mut s);
        s.world.get_mut().arrivals[0].frames = TRAVEL_WAIT_FRAMES;
        fake::after_look(|| fake::taken_and_answered("Cave", false));
        s.arrivals_settle(&main);
        assert_eq!(s.world.get_mut().arrivals.len(), 1, "its flags stay");
        assert!(travel::ticket_outcome(ticket).1, "and the follow-up looks for its word");
        s.world.get_mut().arrivals.clear();
        assert!(travel::give_up(ticket));
        // (world.travelTo's Promise, the same; and one never taken is answered with why)
        let settlements = std::sync::Arc::new(Settlements::default());
        let resolver: fn(Promise, Json) = |p, j| p.resolve(Value::String(j.as_str().to_owned()));
        for taken in [true, false] {
            let ticket = asked_for_the_cave(&mut s);
            let (promise, frames) = (settlements.promise(1), TRAVEL_WAIT_FRAMES);
            let kind = TravelKind::Entrance;
            s.world.get_mut().travels.push(Travel {
                promise,
                settle: resolver,
                kind,
                ticket,
                while_here: None,
                frames,
            });
            if taken {
                s.world.get_mut().arrivals.clear();
                fake::after_look(|| fake::taken_and_answered("Cave", false));
            }
            s.world_step(&main);
            let answers = settlements.take(&main);
            if taken {
                assert!(answers.is_empty(), "{answers:?}");
                assert!(travel::ticket_outcome(ticket).1);
                s.world.get_mut().travels.clear();
            } else {
                assert!(format!("{answers:?}").contains("Link was not in play"), "{answers:?}");
            }
        }
    }

    /// A travel the game took just before another save was loaded is that save's, not the new one's arrival.
    #[test]
    fn a_travel_taken_before_another_save_loads_is_no_arrival_of_its() {
        use crate::storage::Note;
        travel::fake::alone();
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        s.storage.get_mut().watch(&main);
        let notes = s.storage.get_mut().notes();
        s.arrivals_step(&main);
        for load in [false, true] {
            asked_for_the_cave(&mut s);
            travel::fake::taken_and_answered("Cave", true);
            if load {
                notes.note(Note::Read(0));
            }
            s.save_frame(&main, 0, Some(false));
            s.arrivals_settle(&main);
            s.arrivals_step(&main);
            assert!(s.world.get_mut().arrivals.is_empty());
            assert_eq!(s.world.get_mut().arrived.take().is_some(), !load, "another save loaded: {load}");
        }
        // (taken right after this frame's settle, just before the load: the next frame finds it asked in the last save)
        asked_for_the_cave(&mut s);
        travel::fake::taken_and_answered("Cave", true);
        s.world.get_mut().arrivals[0].save = s.storage.get_mut().save_serial().wrapping_sub(1);
        s.arrivals_settle(&main);
        assert!(s.world.get_mut().arrivals.is_empty() && s.world.get_mut().arrived.is_none());
    }

    #[test]
    fn travel_to_is_answered_once_the_game_took_the_travel_or_dropped_it() {
        use crate::call::{Settled, Settlements};
        use crate::value::Value;
        use travel::fake;
        fake::alone();
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let settlements = std::sync::Arc::new(Settlements::default());
        let resolver: fn(Promise, Json) = |p, j| p.resolve(Value::String(j.as_str().to_owned()));
        let to = travel::place("Cave", "Gate", "Walk").expect("a place");
        let asked = |s: &mut Services, kind| {
            let ticket = travel::ask_place(to);
            let promise = settlements.promise(1);
            s.world.get_mut().travels.push(Travel {
                promise,
                settle: resolver,
                kind,
                ticket,
                while_here: None,
                frames: 0,
            });
            fake::answered(ticket, "Cave", false);
            s.world_step(&main);
            (ticket, settlements.take(&main))
        };
        let said = |answers: &[(u64, Settled)], done: bool| {
            let [(1, Settled::Whole(Ok(Value::String(json))))] = answers else { return false };
            serde_json::from_str::<serde_json::Value>(json).is_ok_and(|v| v["done"] == done)
        };
        // (a map's: answered as it was sent)
        let (_, answers) = asked(&mut s, TravelKind::Map);
        assert!(said(&answers, true), "{answers:?}");
        // (an entrance's: not before the word, however long the game stands still)
        let (ticket, answers) = asked(&mut s, TravelKind::Entrance);
        assert!(answers.is_empty(), "{answers:?}");
        s.world.get_mut().travels[0].frames = TRAVEL_WAIT_FRAMES;
        s.world_step(&main);
        assert!(settlements.take(&main).is_empty());
        assert!(travel::give_up(ticket));
        s.world_step(&main);
        let answers = settlements.take(&main);
        assert!(said(&answers, false), "{answers:?}");
        // (and taken)
        let (ticket, _) = asked(&mut s, TravelKind::Entrance);
        fake::answered(ticket, "Cave", true);
        s.world_step(&main);
        let answers = settlements.take(&main);
        assert!(said(&answers, true), "{answers:?}");
    }

    #[test]
    fn an_exit_is_open_by_its_flag() {
        let exit = |when: Option<(&str, bool)>| content::plan::Exit {
            maps: [None, None],
            center: [0.0; 3],
            half: [1.0; 3],
            turn: 0.0,
            to: ":In".to_owned(),
            when: when.map(|(f, set)| (f.to_owned(), set)),
        };
        let read = |flag: &str| match flag {
            "Set" => Some(true),
            "Clear" => Some(false),
            _ => None,
        };
        let open = |when| exit_open(&exit(when), read);
        assert!(open(None) && open(Some(("Set", true))) && open(Some(("Clear", false))));
        assert!(!open(Some(("Set", false))) && !open(Some(("Clear", true))));
        assert!(!open(Some(("Gone", true))) && !open(Some(("Gone", false))), "one that can't be read: shut");
    }

    #[test]
    fn an_exit_is_asked_once_as_he_steps_in_and_again_when_not_taken() {
        let mut l = ExitLatch::default();
        assert!(!l.frame(false, 1), "outside");
        assert!(l.frame(true, 2), "stepped in: asked");
        assert!(!l.frame(true, 3), "still in: not again");
        l.not_taken(3);
        assert!(!l.frame(true, 3 + EXIT_AGAIN - 1), "refused: not at once");
        assert!(l.frame(true, 3 + EXIT_AGAIN), "refused, still in: asked again");
        assert!(!l.frame(false, 200));
        assert!(l.frame(true, 201), "out and in again: asked");
        l.loading();
        assert!(!l.frame(true, 300), "arrived inside one: not taken");
        assert!(!l.frame(false, 301));
        assert!(l.frame(true, 302), "stepped out and in");
        // (refused, then out of it and into another before the delay ends: that one is asked for at once)
        l.not_taken(400);
        assert!(!l.frame(false, 401));
        assert!(l.frame(true, 402), "the delay is the exit's he stayed in, not the next one's");
        // (why it was not asked for: said once while he stays, again after he stepped out)
        assert!(l.say("no map for his age") && !l.say("no map for his age"));
        assert!(!l.frame(false, 403));
        assert!(l.say("no map for his age"));
    }

    #[test]
    fn a_tickets_outcome_says_taken_or_why_not() {
        use travel::{Outcome, Refusal, TicketState};
        assert_eq!(taken(&TicketState::Waiting), None);
        let sent = |accepted| TicketState::Done(Outcome::Sent { map: "M".to_owned(), accepted });
        assert_eq!(taken(&sent(true)), Some(Ok(())));
        assert!(matches!(taken(&sent(false)), Some(Err(Some(_)))));
        assert_eq!(
            taken(&TicketState::Done(Outcome::Refused(Refusal::Loading))),
            Some(Err(Some(Refusal::Loading.to_string())))
        );
        assert_eq!(taken(&TicketState::Gone), Some(Err(None)), "replaced: nothing to put back");
    }

    #[test]
    fn a_travel_clears_the_maps_other_entrances_but_the_one_he_stands_at() {
        let flags = || vec!["m.ArriveA".to_owned(), "m.ArriveB".to_owned(), "m.ArriveC".to_owned()];
        let none = |_: &str| false;
        assert_eq!(flags_cleared(flags(), "Cave", Some("Field"), None, none), flags(), "another map: all");
        let at_b = Arrived { maps: [Some("Cave".to_owned()), None], flag: Some("m.ArriveB".to_owned()) };
        assert_eq!(
            flags_cleared(flags(), "Cave", Some("Cave"), Some(&at_b), none),
            ["m.ArriveA", "m.ArriveC"],
            "his map: all but the one he came by"
        );
        // (a save's kept arrival: known whichever age the save loads as)
        let adults = Arrived { maps: [Some("Field".to_owned()), Some("Cave".to_owned())], flag: at_b.flag.clone() };
        assert_eq!(
            flags_cleared(flags(), "Cave", Some("Cave"), Some(&adults), none),
            ["m.ArriveA", "m.ArriveC"],
            "the other age's map"
        );
        let always = Arrived { maps: [Some("Cave".to_owned()), None], flag: None };
        assert_eq!(
            flags_cleared(flags(), "Cave", Some("Cave"), Some(&always), none),
            flags(),
            "came by one of no flag"
        );
        let elsewhere = Arrived { maps: [Some("Field".to_owned()), None], flag: Some("m.ArriveB".to_owned()) };
        let set = |f: &str| f == "m.ArriveC";
        assert_eq!(
            flags_cleared(flags(), "Cave", Some("Cave"), Some(&elsewhere), set),
            ["m.ArriveA", "m.ArriveB"],
            "not known: those set stay"
        );
        // (travels within the map one after another: at most the target's and the one he stands at stay set)
        let mut on: Vec<String> = Vec::new();
        let mut arrived: Option<Arrived> = None;
        for to in ["m.ArriveA", "m.ArriveB", "m.ArriveC", "m.ArriveA", "m.ArriveB"] {
            let others: Vec<String> = flags().into_iter().filter(|f| f != to).collect();
            let set = |f: &str| on.iter().any(|o| o == f);
            let cleared = flags_cleared(others, "Cave", Some("Cave"), arrived.as_ref(), set);
            on.retain(|f| !cleared.contains(f));
            if !on.iter().any(|f| f == to) {
                on.push(to.to_owned());
            }
            arrived = Some(Arrived { maps: [Some("Cave".to_owned()), None], flag: Some(to.to_owned()) });
            assert!(on.len() <= 2, "{on:?}");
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

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn the_hours_passed_go_on_over_midnight_and_by_a_jump() {
        assert_eq!(hours_passed(5.9, 6.1), [6]);
        assert_eq!(hours_passed(6.0, 6.5), Vec::<i64>::new());
        assert_eq!(hours_passed(6.5, 7.0), [7]);
        assert_eq!(hours_passed(22.5, 1.2), [23, 0, 1]);
        assert_eq!(hours_passed(7.02, 7.0), Vec::<i64>::new(), "set back a little: no day gone by");
        assert_eq!(hours_passed(7.5, 6.4).len(), 23, "set to an earlier hour: the day goes by to it");
        assert_eq!(hours_passed(7.5, 7.5), Vec::<i64>::new());
    }

    #[test]
    fn hours_over_midnight() {
        assert!(in_hours(23.0, [20.0, 6.5]) && in_hours(6.0, [20.0, 6.5]));
        assert!(!in_hours(6.5, [20.0, 6.5]) && !in_hours(12.0, [20.0, 6.5]));
        assert!(in_hours(8.0, [8.0, 20.0]) && !in_hours(20.0, [8.0, 20.0]));
        assert!(in_hours(3.0, [0.0, 0.0]), "the same hour: the whole day");
        assert_eq!((hours_on(23.0, 1.0), hours_on(1.0, 23.0)), (2.0, 22.0));
        assert_eq!(seconds_of(6.5), 23_400);
        assert_eq!(seconds_of(23.9999), 86_399, "the day's last second, not the next day's midnight");
    }

    #[test]
    fn the_mods_speeds_multiply_and_a_hold_stops_the_clock() {
        assert_eq!(clock_rate_of(false, &[]), 1.0);
        // (as the game side takes it, a float)
        let rate = |rates: &[f64]| clock_rate_of(false, rates) as f32;
        assert_eq!(rate(&[0.5, 0.4]), 0.2);
        assert_eq!(rate(&[3.0, 1.0 / 3.0]), 1.0, "the game's own speed again");
        for alone in [0.2, 0.25, 1.0, 3.0, 60.0] {
            assert_eq!(rate(&[alone]), alone as f32);
        }
        // (the least an f64 has, and beside a fast one: as good as stopped, not the game's own speed)
        let least = f64::from_bits(1);
        assert_eq!(rate(&[least]), 0.0);
        assert_eq!(rate(&[least, 60.0]), 0.0);
        assert_eq!(clock_rate_of(true, &[3.0]), 0.0, "held");
        let max = f64::from(RATE_MAX);
        assert_eq!(clock_rate_of(false, &[max, max]), max, "capped");
        // (174 mods at 60 overflow an f64's plain product: a 0 after them still stops the clock, and slower ones after
        // them still bring it back down)
        let mut many = vec![60.0; 200];
        many.push(0.0);
        assert_eq!(clock_rate_of(false, &many), 0.0, "a 0 after an overflow");
        many.pop();
        many.extend([1.0 / 60.0; 200]);
        assert!((clock_rate_of(false, &many) - 1.0).abs() < 1e-9, "{}", clock_rate_of(false, &many));
        assert_eq!(clock_rate_of(false, &[1e-3; 400]), 0.0, "underflows to stopped");
    }

    /// Each mod's hold and its speed are live effects of its own: taken, changed and let go one by one, and gone with
    /// its stop, the other mods' left as they are.
    #[test]
    fn a_mods_hold_and_speed_of_the_clock_end_with_its_stop() {
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let (a, b) = (ModId::new("local/a"), ModId::new("local/b"));
        let clock = std::sync::Arc::clone(&s.game.clock);
        let rate = || clock.rate();
        clock.set_rate(1.0);
        s.clock_take(&main, &a, Some(0.5));
        s.clock_take(&main, &b, Some(3.0));
        assert_eq!(rate(), 1.5);
        s.clock_take(&main, &a, Some(0.25));
        assert_eq!((rate(), s.world.borrow().clock.len()), (0.75, 2), "a's call again changes its speed");
        s.clock_take(&main, &a, None);
        s.clock_take(&main, &a, None);
        assert_eq!((rate(), s.world.borrow().clock.len()), (0.0, 3), "a's hold beside its speed, once");
        assert!(s.live_end(s.clock_drop(&a, true)), "a lets the clock go");
        assert!(!s.live_end(s.clock_drop(&a, true)), "it holds it no more");
        assert_eq!(rate(), 0.75, "a's speed stands");
        s.clock_take(&main, &a, None);
        s.mod_stopped(&main, &a);
        assert_eq!((rate(), s.world.borrow().clock.len()), (3.0, 1), "a's stop ends its hold and its speed, not b's");
        s.mod_stopped(&main, &b);
        assert_eq!((rate(), s.world.borrow().clock.len()), (1.0, 0), "the game's own speed again");
    }

    /// An entrance in another mod's map, which is off, was refused or lost that map: the game would load for ever.
    #[test]
    fn a_place_in_another_mods_map_needs_that_mod() {
        let s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let (owner, guest) = (ModId::new("a/maps"), ModId::new("b/guest"));
        let mut maps = content::plan::Content::new("a/maps", "en");
        let cave = maps.declare("map", br#"{"id": "Cave", "like": "Shrine"}"#).expect("a map");
        let mut c = content::plan::Content::new("b/guest", "en");
        let gate = format!(r#"{{"id": "Gate", "map": "{cave}", "age": "none", "position": [0, 0, 0]}}"#);
        c.declare("entrance", gate.as_bytes()).expect("declared");
        s.content_added(&guest, c);
        s.running.borrow_mut().insert(guest.clone(), false);
        let a = s.content_arrival(&guest, ":Gate").expect("its own");
        let ask = || s.arrival_ask("b/guest:Gate", &a, false).err();
        travel::fake::alone();
        let gone =
            Some("the entrance is in another mod's map, which is not there (that mod is off, or has no such map)");
        flags::fake_bools(0x9100_0000, &[(super::super::game::flag_hash(a.flag.as_deref().unwrap()), false)]);
        assert_eq!((ask(), s.places().len()), (gone, 0));
        let mgr = flags::GameData::current().expect("the game's data");
        assert_eq!(mgr.bool(super::super::game::flag_hash(a.flag.as_deref().unwrap())), Some(false), "no flag is set");
        s.content_added(&owner, maps);
        assert!(s.content_map_there(&cave) && s.content_map_there("Field"));
        assert_ne!(ask(), gone);
        assert_eq!(s.places().len(), 1);
        s.content_forget(&owner);
        assert_eq!((ask(), s.places().len()), (gone, 0));
    }
}
