//! `longshot/content` (content.c, content_read.c): the content stage's declarations, the names they gave, and
//! `content.read`, the game's data as the mods left it.
//!
//! **The stage.** A mod's content module runs once while the game starts, before the game opens its first file: the
//! loader drives it at `game_init` (`crate::loader::Loader::content_stage`, on services of the stage's own):
//! [`Services::content_begin`], the module run in the content context, [`Services::content_end`] (or
//! [`Services::content_abort`] when it fails). Its calls declare what the mod adds into a `content::plan::Content`; the
//! loader makes the outputs from it, and a later start with the same files takes the plan from the cache instead of
//! running the module ([`Services::content_added`]). Every mod's declarations are given to the runtime's services at
//! the first acquire phase (`Loader::start`, [`Services::content_added`]) and kept for the session, so
//! `items.grant("owner/name:id")`, `actors.list` and the others resolve a mod's own names
//! ([`Services::content_resolve`]), `longshot/behaviour` finds the components a new actor's scripts name
//! ([`Services::content_scripts`]), and the stage's declarations are features (`has()`) from then on. A saved flag is
//! declared only by a mod that holds `save.flags` (`allow_saved`).
//!
//! **Sync reads.** The content module's `read.placementsSync`, `rowSync`, `mapParamSync` and `mapPagesSync` check
//! their names as the entry's reads do and read at the call, through the [`StageReader`] the stage gives the running module
//! ([`Services::content_reads`]): in the game, the loader's ordered view (the game's files with the changes of the mods
//! above the module, `crate::loader::view`); in a mod's tests, the fake game's data.
//!
//! **Reads.** A call checks its names and queues the read; the reader thread ("lsmod-read", made at the first call)
//! reads through the host's [`ContentReader`] and settles the Promise, which the script sees at a later frame. At most
//! [`READ_QUEUE`] reads wait, every mod's together. A read whose answer the reader makes in parts (a map's placements)
//! settles in parts ([`PartSink`]): the thread waits while more than [`PART_WAIT_BYTES`] wait to be handed to the mods
//! (woken by each settle that took answers), and stops a read whose promise was let go.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::bindings::{ContentApi, ContentReadApi, PlacementsOptions, ReadTextOptions, resolve};
use crate::call::{CallCx, ModId, Promise, Settlements};
use crate::error::{ApiError, ApiResult};
use crate::value::Json;

use super::Services;
use super::host::{ContentReader, PART_WAIT_BYTES, PartSink, PartStop, ReadJob, StageReader};

/// Reads waiting, every mod's together.
pub const READ_QUEUE: usize = 64;
/// A row's key or a label, at most.
pub const LABEL_MAX: usize = 256;

/// A read for the reader thread: the job, its promise and what settles the promise with the answer.
type ReadRequest = (ReadJob, Promise, fn(Promise, Json));

/// The content service's state: the running stage's declarations, every mod's kept, the reader's queue.
#[derive(Default)]
pub(crate) struct ContentService {
    running: Option<(ModId, content::plan::Content)>,
    /// What the running module's sync reads read with.
    stage_reader: Option<Rc<dyn StageReader>>,
    added: BTreeMap<ModId, content::plan::Content>,
    /// The new actors and items the merged files left out, by their game names ([`Services::content_not_added`]).
    not_added: BTreeSet<String>,
    /// Each added mod's exits, made when its content is added (they are looked at every frame of play).
    exits: BTreeMap<ModId, Vec<content::plan::Exit>>,
    /// Each added mod's adventure, made when its content is added (it is read every frame).
    adventures: BTreeMap<ModId, Rc<content::plan::Adventure>>,
    /// Whether any of `added` has an entrance: asked each frame.
    arrivals: bool,
    /// The mods in the loader's resolved load order, those with a content module alone too ([`Services::content_order`]).
    order: Vec<ModId>,
    /// Each added mod's flags bound to the clock's hours (`added`'s, those with any): their game hashes and hours,
    /// indexed once as the content is added, for the frame's [`Services::content_hour_binds`].
    hours: BTreeMap<ModId, Vec<(u32, [f64; 2])>>,
    reader: Option<Sender<ReadRequest>>,
    waiting: Arc<Mutex<usize>>,
    /// Longshot's version and the game's build for `read.version`, when the host's are not this thread's to read (the
    /// fake game's workers: its host is a thread's); `None`, the host's.
    build: Option<(String, String)>,
    /// The game names of the mods' own items and actors by their ids, kept with `added` and shared with the mod's
    /// workers' services ([`Services::content_names`]), so `":Rupee7"` names the same in a worker.
    names: ContentNames,
}

impl ContentService {
    /// After `added` changed.
    fn count_arrivals(&mut self) {
        self.arrivals = self.added.values().any(|c| c.arrivals().next().is_some());
    }
}

/// Each mod's thing in `order` (one not in it last, as it came).
fn in_load_order<T>(mut all: Vec<(ModId, T)>, order: &[ModId]) -> Vec<(ModId, T)> {
    all.sort_by_key(|(id, _)| order.iter().position(|o| o == id).unwrap_or(usize::MAX));
    all
}

/// The game names of the mods' own items and actors: by mod, by id. Shared between a mod's services and its workers'.
pub type ContentNames = Arc<std::sync::RwLock<BTreeMap<ModId, BTreeMap<String, String>>>>;

/// What a mod's services share with its workers' for `content.read` ([`Services::worker_share`]): the mods' items'
/// names by id, and the count of reads waiting (one queue's bound, and what the fake game's frame waits for).
#[derive(Clone)]
pub struct WorkerShare {
    names: ContentNames,
    waiting: Arc<Mutex<usize>>,
}

/// A mod's items' and actors' ids and game names, from its declarations.
fn names_of(c: &content::plan::Content) -> BTreeMap<String, String> {
    c.entries()
        .filter(|e| matches!(e.kind, content::plan::Kind::Item | content::plan::Kind::Actor))
        .map(|e| (e.id.to_owned(), e.name.to_owned()))
        .collect()
}

/// The mods' copies of the game's characters in the game now, handed to the game side: who their talks bring in
/// ([`game_core::cast`]).
fn hand_copies(s: &ContentService) {
    let copies = s.added.values().flat_map(|c| c.copies());
    let copies = copies.filter(|(name, _)| !s.not_added.contains(*name));
    game_core::cast::copies(copies.map(|(name, from)| (name.to_owned(), from.to_owned())));
}

/// What the reader thread waits on while it sends parts: the promises let go, and a settle's wake.
#[derive(Default)]
struct PartGate {
    gone: Mutex<Vec<u64>>,
    wake: Condvar,
}

/// The promises let go that the gate remembers, at most (a read looks for its own while it runs).
const GONE_KEPT: usize = 1024;

impl PartGate {
    /// The gate told by `settlements` (its hooks set once a queue).
    fn hook(self: &Arc<Self>, settlements: &Arc<Settlements>, hooked: &mut Option<Arc<Settlements>>) {
        if hooked.as_ref().is_some_and(|h| Arc::ptr_eq(h, settlements)) {
            return;
        }
        let (on_gone, on_taken) = (Arc::clone(self), Arc::clone(self));
        settlements.set_hooks(
            Box::new(move |id| {
                let mut g = on_gone.gone.lock().unwrap_or_else(PoisonError::into_inner);
                if g.len() >= GONE_KEPT {
                    g.remove(0);
                }
                g.push(id);
                on_gone.wake.notify_all();
            }),
            Box::new(move || on_taken.wake.notify_all()),
        );
        *hooked = Some(Arc::clone(settlements));
    }

    /// A read over: its promise no longer looked for.
    fn done(&self, id: u64) {
        self.gone.lock().unwrap_or_else(PoisonError::into_inner).retain(|g| *g != id);
    }
}

/// A promise's answer in parts, as the reader sends them.
struct PromiseParts<'a> {
    promise: &'a Promise,
    gate: &'a PartGate,
}

impl PartSink for PromiseParts<'_> {
    fn part(&mut self, json: &str, last: bool) -> Result<(), PartStop> {
        let id = self.promise.id();
        let settlements = self.promise.settlements();
        let mut gone = self.gate.gone.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if gone.contains(&id) {
                return Err(PartStop::Gone);
            }
            if settlements.pending_bytes() <= PART_WAIT_BYTES {
                break;
            }
            // (woken by a settle that took answers; the timeout only bounds a missed wake)
            gone = match self.gate.wake.wait_timeout(gone, Duration::from_millis(100)) {
                Ok((g, _)) => g,
                Err(p) => p.into_inner().0,
            };
        }
        drop(gone);
        let j = Json::parse(json)
            .map_err(|e| PartStop::Refused(format!("content.read: a part of the answer is no value: {}", e.message)))?;
        self.promise.part(j, last);
        Ok(())
    }
}

/// One read on the reader thread: in parts when the reader makes it so, else whole.
fn read_one(reader: &dyn ContentReader, gate: &PartGate, job: &ReadJob, promise: Promise, settle: fn(Promise, Json)) {
    let parted = reader.read_parts(job, &mut PromiseParts { promise: &promise, gate });
    gate.done(promise.id());
    match parted {
        Some(Ok(true)) => {}
        Some(Ok(false)) => settle(promise, Json::null()),
        Some(Err((class, why))) => promise.reject(ApiError::new(class, why)),
        None => match reader.read(job) {
            Ok(Some(text)) => match Json::parse(&text) {
                Ok(j) => settle(promise, j),
                Err(e) => {
                    promise.reject(ApiError::host(format!("content.read: the answer is no value: {}", e.message)))
                }
            },
            Ok(None) => settle(promise, Json::null()),
            Err((class, why)) => promise.reject(ApiError::new(class, why)),
        },
    }
}

impl ContentService {
    /// A mod's flags bound to the clock's hours indexed (or its entry let go when it has none).
    fn index_hours(&mut self, id: &ModId, c: &content::plan::Content) {
        let binds: Vec<(u32, [f64; 2])> = c.hour_binds().map(|(name, h)| (super::game::flag_hash(name), h)).collect();
        if binds.is_empty() {
            self.hours.remove(id);
        } else {
            self.hours.insert(id.clone(), binds);
        }
    }
}

fn word_ok(s: &str, max: usize, underscore: bool) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|c| c.is_ascii_alphanumeric() || (underscore && c == b'_'))
}

/// The mod whose entrances a caller names with `":id"`: a mod's tests (`tests:<id>`) name their mod's.
pub(crate) fn mod_tested(caller: &ModId) -> ModId {
    ModId::new(caller.as_str().strip_prefix("tests:").unwrap_or(caller.as_str()))
}

impl Services {
    /// (the fake game, modtool's) Waits until the reader's thread has answered every read (at most `limit`), so that
    /// what it answered is settled at this frame, as the workers' turns are: a test's frames go by faster than the
    /// game's, and a read asked at one frame would otherwise come a number of frames later that the PC's load decides.
    /// `false` when a read still waits then (as `workers_settle`).
    pub fn content_reads_settle(&self, limit: Duration) -> bool {
        let waiting = Arc::clone(&self.content.borrow().waiting);
        let t0 = std::time::Instant::now();
        loop {
            if *waiting.lock().unwrap_or_else(PoisonError::into_inner) == 0 {
                return true;
            }
            if t0.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The content stage of a mod begins: its module's declarations are kept until [`Services::content_end`].
    /// `allow_saved`: the mod holds `save.flags` (saved flags may be declared).
    pub fn content_begin(&self, id: &ModId, default_language: &str, allow_saved: bool) {
        let mut c = content::plan::Content::new(id.as_str(), default_language);
        c.allow_saved(allow_saved);
        self.content.borrow_mut().running = Some((id.clone(), c));
    }

    /// The running stage's map files (`maps/*.json`), declared after what its content module declared; what came of them.
    /// `None` with no stage running.
    pub fn content_map_files(&self, files: &[content::plan::whole::MapFile]) -> Option<content::plan::whole::MapFiles> {
        self.content.borrow_mut().running.as_mut().map(|(_, c)| c.declare_files(files))
    }

    /// What the running content module's sync reads (`read.*Sync`) read with, until its stage ends; `None`: they are
    /// not available (NotAvailableError). Set after [`Services::content_begin`].
    pub fn content_reads(&self, reader: Option<Rc<dyn StageReader>>) {
        self.content.borrow_mut().stage_reader = reader;
    }

    /// Whether a content stage has begun this session (one runs now, or one ended): the stage's declarations are
    /// features from then on.
    #[must_use]
    pub fn content_staged(&self) -> bool {
        let s = self.content.borrow();
        s.running.is_some() || !s.added.is_empty()
    }

    /// The stage of the running mod ends: its declarations, for the loader to make the outputs of (they are kept for
    /// the session's names too).
    pub fn content_end(&self) -> Option<content::plan::Content> {
        let mut s = self.content.borrow_mut();
        s.stage_reader = None;
        let (id, c) = s.running.take()?;
        s.index_hours(&id, &c);
        s.names.write().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), names_of(&c));
        s.exits.insert(id.clone(), c.exits().collect());
        s.adventures.remove(&id);
        s.adventures.extend(c.adventure().map(|a| (id.clone(), Rc::new(a))));
        s.added.insert(id, c.clone());
        s.count_arrivals();
        Some(c)
    }

    /// A mod's declarations kept for the session's names (one whose plan came from the cache, its module not run; and
    /// at the first acquire phase, every stage's for the runtime's services).
    pub fn content_added(&self, id: &ModId, c: content::plan::Content) {
        let mut s = self.content.borrow_mut();
        s.index_hours(id, &c);
        s.names.write().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), names_of(&c));
        s.exits.insert(id.clone(), c.exits().collect());
        s.adventures.remove(id);
        s.adventures.extend(c.adventure().map(|a| (id.clone(), Rc::new(a))));
        s.added.insert(id.clone(), c);
        s.count_arrivals();
        hand_copies(&s);
        drop(s);
        self.places_publish();
    }

    /// What a worker's services share with these ([`Services::for_worker`]): the mods' items' and actors' game names
    /// by id (`":id"` names the same in a worker), and the reads waiting (counted together).
    #[must_use]
    pub fn worker_share(&self) -> WorkerShare {
        let c = self.content.borrow();
        WorkerShare { names: Arc::clone(&c.names), waiting: Arc::clone(&c.waiting) }
    }

    /// The new actors and items the layers leave out now (`content::merge::Merged::not_added`), in the place of those
    /// before: declared, but with nothing of theirs in the game, so their names do not resolve.
    pub fn content_not_added(&self, names: BTreeSet<String>) {
        let mut s = self.content.borrow_mut();
        s.not_added = names;
        hand_copies(&s);
    }

    /// The game's hashes of the running mods' content flags bound to `to` (`content.flag`'s `bind`, such as
    /// `"ocarina.sung"`), by mod id, each mod's in its declarations' order.
    pub(crate) fn content_binds(&self, to: &str) -> Vec<u32> {
        let s = self.content.borrow();
        let running = self.running.borrow();
        s.added
            .iter()
            .filter(|(id, _)| running.contains_key(*id))
            .flat_map(|(_, c)| c.binds().filter(|(_, b)| *b == to).map(|(name, _)| super::game::flag_hash(name)))
            .collect()
    }

    /// Whether a mod's content is followed as it is played: the mod runs, or has no script to (its content module or its map files alone).
    fn content_on(&self, id: &ModId) -> bool {
        let runs = self.running.borrow().contains_key(id);
        runs || self.manifest(id.as_str()).is_some_and(|m| m.entry.is_none() && m.adds_content())
    }

    /// Whether the map `map` (by the game's name) is there, as far as the mods go: one of a mod's own is when that mod's
    /// content is in the game. Asked for one it has not, the game loads for ever.
    pub(crate) fn content_map_there(&self, map: &str) -> bool {
        content::plan::word_of(map).is_none() || self.content.borrow().added.values().any(|c| c.has_map(map))
    }

    /// Whether a mod's content has an entrance.
    pub(crate) fn content_has_arrivals(&self) -> bool {
        self.content.borrow().arrivals
    }

    /// The mods in the loader's resolved load order, with a script or a content module alone: the order adventures are
    /// chosen in.
    pub fn content_order(&self, order: Vec<ModId>) {
        self.content.borrow_mut().order = order;
        self.places_publish();
    }

    /// The running mods' adventures, each with its mod, in the loader's load order ([`Services::content_order`]).
    pub(crate) fn content_adventures(&self) -> Vec<(ModId, Rc<content::plan::Adventure>)> {
        let s = self.content.borrow();
        let on = s.adventures.iter().filter(|(id, _)| self.content_on(id));
        in_load_order(on.map(|(id, a)| (id.clone(), Rc::clone(a))).collect(), &s.order)
    }

    /// Each running mod's flag bound to the hours of the clock, to `each` as its game hash and its hours, by mod id. From
    /// the index made as the mods' content was added: with none, a frame looks at nothing more; with some, nothing is
    /// parsed, hashed or made.
    pub(crate) fn content_hour_binds(&self, mut each: impl FnMut(u32, [f64; 2])) {
        let s = self.content.borrow();
        if s.hours.is_empty() {
            return;
        }
        let running = self.running.borrow();
        for (_, binds) in s.hours.iter().filter(|(id, _)| running.contains_key(*id)) {
            for &(flag, hours) in binds {
                each(flag, hours);
            }
        }
    }

    /// The running stage ends with nothing kept: its module failed.
    pub fn content_abort(&self) {
        let mut s = self.content.borrow_mut();
        s.running = None;
        s.stage_reader = None;
    }

    /// A mod's declarations let go: its outputs could not be made, so nothing of its content is in the game.
    pub fn content_forget(&self, id: &ModId) {
        let mut s = self.content.borrow_mut();
        s.hours.remove(id);
        s.names.write().unwrap_or_else(PoisonError::into_inner).remove(id);
        s.exits.remove(id);
        s.added.remove(id);
        s.count_arrivals();
        s.adventures.remove(id);
        hand_copies(&s);
        drop(s);
        self.places_publish();
    }

    /// The `[type, component]` pairs of a mod's content declarations (content.actor's `scripts`): each new actor's
    /// game name and a scripted component it names, in the declarations' order (`longshot/behaviour`'s `attached()`).
    #[must_use]
    pub fn content_scripts(&self, id: &ModId) -> Vec<(String, String)> {
        let s = self.content.borrow();
        let Some(c) = s.added.get(id) else { return Vec::new() };
        let mut out = Vec::new();
        for (i, e) in c.entries().enumerate() {
            if s.not_added.contains(e.name) {
                continue;
            }
            for k in 0.. {
                let Some(script) = c.script(i, k) else { break };
                out.push((e.name.to_owned(), script.to_owned()));
            }
        }
        out
    }

    /// A mod's own item or actor by its id (`"owner/name:id"`, `":id"` the caller's own, its tests' their mod's): its
    /// game name. `None` for one the merged files left out.
    #[must_use]
    pub fn content_resolve(&self, caller: &ModId, reference: &str) -> Option<String> {
        let (owner, id) = reference.split_once(':')?;
        if id.is_empty() {
            return None;
        }
        let owner = ModId::new(if owner.is_empty() { super::items::owner_of(caller) } else { owner });
        let s = self.content.borrow();
        let names = s.names.read().unwrap_or_else(PoisonError::into_inner);
        names.get(&owner)?.get(id).filter(|n| !s.not_added.contains(n.as_str())).cloned()
    }

    /// Whether a mod's content declared an item (content.item) of this game name: its pouch content is in the game this
    /// session. Not one the merged files left out (its mesh's model not made): the game cannot make it.
    #[must_use]
    pub(crate) fn content_item(&self, name: &str) -> bool {
        let s = self.content.borrow();
        !s.not_added.contains(name)
            && s.added.values().any(|c| c.entries().any(|e| e.kind == content::plan::Kind::Item && e.name == name))
    }

    /// Whether a mod's content declared an item or actor of this game name (`Obj_M37444242_Rupee7`): its content is in
    /// the game this session. Not one the merged files left out (its mesh's model not made): the game has no pack of it.
    #[must_use]
    pub fn content_declares(&self, name: &str) -> bool {
        let s = self.content.borrow();
        !s.not_added.contains(name)
            && s.added.values().any(|c| {
                c.entries()
                    .any(|e| matches!(e.kind, content::plan::Kind::Item | content::plan::Kind::Actor) && e.name == name)
            })
    }

    /// A mod's entrance by its id (`"owner/name:id"`, `":id"` the caller's own), or the caller's own by the name
    /// `entrance()` gave it, as an exit's `to` takes it.
    pub(crate) fn content_arrival(&self, caller: &ModId, reference: &str) -> Option<content::plan::Arrival> {
        let caller = mod_tested(caller);
        let Some((owner, id)) = reference.split_once(':') else {
            return self.content.borrow().added.get(&caller)?.arrival_named(reference);
        };
        let owner = if owner.is_empty() { caller.clone() } else { ModId::new(owner) };
        // (a mod that is off has no place to arrive at, for another. The save's own, asked by none, is still taken: what
        // the mod added is in the game until it is started again)
        if owner != caller && !caller.as_str().is_empty() && !self.content_on(&owner) {
            return None;
        }
        self.content.borrow().added.get(&owner)?.arrival(id)
    }

    /// The id of the mod's own entrance of the name `entrance()` gave it.
    pub(crate) fn content_arrival_id(&self, owner: &ModId, name: &str) -> Option<String> {
        self.content.borrow().added.get(owner)?.arrival_id(name).map(str::to_owned)
    }

    /// The flags of the mods' entrances in the map `map` (by the game's name), but for `but`: every mod's whose content
    /// was added, a stopped one's too (its flags stay in the game's data, and one left set holds its entrance there).
    pub(crate) fn content_arrival_flags(&self, map: &str, but: Option<&str>) -> Vec<String> {
        let s = self.content.borrow();
        s.added
            .values()
            .flat_map(content::plan::Content::arrivals)
            .filter(|a| a.maps.iter().flatten().any(|m| m == map))
            .filter_map(|a| a.flag)
            .filter(|f| Some(f.as_str()) != but)
            .collect()
    }

    /// The Teleport list's places of the mods ([`crate::mod_places`]): the entrances listed of the mods whose content is on
    /// (running, or content alone: a map needs no script) and whose map is there, in the loader's load order.
    pub(crate) fn places(&self) -> Vec<crate::mod_places::ModPlace> {
        let s = self.content.borrow();
        let on = s.added.iter().filter(|(id, _)| self.content_on(id)).map(|(id, c)| {
            let there = |(entrance, _): &(String, String)| {
                c.arrival(entrance).is_some_and(|a| a.maps.iter().flatten().all(|m| self.content_map_there(m)))
            };
            let of = |(entrance, name)| crate::mod_places::ModPlace { mod_id: id.as_str().into(), entrance, name };
            (id.clone(), c.places().filter(there).map(of).collect::<Vec<_>>())
        });
        in_load_order(on.collect(), &s.order).into_iter().flat_map(|(_, p)| p).collect()
    }

    /// The Teleport list goes on with [`Services::places`] from now: told as a mod starts, stops or its content changes.
    pub(super) fn places_publish(&self) {
        crate::mod_places::publish(self.places());
    }

    /// Whether a mod has an exit that may be open ([`Services::content_exits`]).
    pub(crate) fn content_has_exits(&self) -> bool {
        self.content.borrow().exits.values().any(|x| !x.is_empty())
    }

    /// The exits in the map `map` (by the game's name) of the mods whose content is on, each with its mod: from the
    /// records made when their content was added, in the mods' order: of two at one place, the first's takes him. A map
    /// of the mod's own keeps its exits when its script has stopped: it stays in the game, and Link may be in it.
    pub(crate) fn content_exits(&self, map: &str) -> Vec<(ModId, content::plan::Exit)> {
        let s = self.content.borrow();
        let own = |id: &ModId| s.added.get(id).is_some_and(|c| c.has_map(map));
        let on = s.exits.iter().filter(|(id, x)| !x.is_empty() && (self.content_on(id) || own(id)));
        let here = |e: &&content::plan::Exit| e.maps.iter().flatten().any(|m| m == map);
        let of = on.flat_map(|(id, x)| x.iter().filter(here).map(move |e| (id.clone(), e.clone())));
        in_load_order(of.collect(), &s.order)
    }

    fn declare(&self, kind: &str, def: &str) -> ApiResult<String> {
        let mut s = self.content.borrow_mut();
        let Some((_, c)) = s.running.as_mut() else {
            return Err(ApiError::context(format!("content.{kind}(): the content stage is over")));
        };
        c.declare(kind, def.as_bytes()).map_err(|e| ApiError::argument(format!("content.{kind}(): {e}")))
    }

    fn read_enqueue(&self, job: ReadJob, promise: Promise, settle: fn(Promise, Json)) -> ApiResult<()> {
        let Some(reader) = self.hosts().reader.clone() else {
            return Err(ApiError::not_available("content.read (no reader of the game's data in this build)"));
        };
        let mut s = self.content.borrow_mut();
        {
            let mut w = s.waiting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if *w >= READ_QUEUE {
                return Err(ApiError::limit(format!(
                    "{READ_QUEUE} reads wait already, every mod's together: ask again at a later frame"
                )));
            }
            *w += 1;
        }
        if s.reader.is_none() {
            let (tx, rx) = channel::<(ReadJob, Promise, fn(Promise, Json))>();
            let waiting = Arc::clone(&s.waiting);
            let made = std::thread::Builder::new().name("lsmod-read".into()).stack_size(1 << 20).spawn(move || {
                let gate = Arc::new(PartGate::default());
                let mut hooked = None;
                for (job, promise, settle) in rx {
                    gate.hook(promise.settlements(), &mut hooked);
                    read_one(reader.as_ref(), &gate, &job, promise, settle);
                    let mut w = waiting.lock().unwrap_or_else(PoisonError::into_inner);
                    *w = w.saturating_sub(1);
                }
            });
            if made.is_err() {
                give_back(&s.waiting); // (no thread to count it down)
                return Err(ApiError::host("the reader thread could not be started"));
            }
            s.reader = Some(tx);
        }
        if let Some(tx) = &s.reader
            && let Err(e) = tx.send((job, promise, settle))
        {
            give_back(&s.waiting); // (the read never reached the thread)
            (e.0).1.reject(ApiError::host("the reader thread is gone"));
        }
        Ok(())
    }

    fn named(&self, cx: &CallCx<'_>, s: &str) -> String {
        if s.contains(':') { self.content_resolve(cx.mod_id, s).unwrap_or_else(|| s.to_owned()) } else { s.to_owned() }
    }

    /// A sync read of the content module's, read at the call by the stage's reader.
    fn read_now(&self, job: &ReadJob) -> ApiResult<Json> {
        // (the reader taken out of the borrow: it may take long, and nothing it does reaches the services)
        let reader = self.content.borrow().stage_reader.clone();
        let Some(reader) = reader else {
            return Err(ApiError::not_available(
                "content.read's sync reads (no reader of the game's data in this run)",
            ));
        };
        // (kept as the reader's text, of any size: a map's placements reach 8 MiB as JSON, past what a value made from
        // text holds, and the reader keeps each answer within its own limit; never a tree, whose keys are sorted, so
        // the module's value is the async form's, key for key)
        match reader.read(job) {
            Ok(Some(text)) => Json::answer(&text)
                .map_err(|e| ApiError::host(format!("content.read: the answer is no value: {}", e.message))),
            Ok(None) => Ok(Json::null()),
            Err((class, why)) => Err(ApiError::new(class, why)),
        }
    }
}

/// A read of a service's own (`longshot/progress`' placements), counted among the reads waiting until it is dropped:
/// the fake game's frame waits for it as for a mod's ([`Services::content_reads_settle`]).
pub struct ReadHold(Arc<Mutex<usize>>);

impl Drop for ReadHold {
    fn drop(&mut self) {
        give_back(&self.0);
    }
}

impl Services {
    /// Made a worker's services (`longshot/worker`): `content.read` through `reader` (the game's, shared with its mod's),
    /// the mods' own items named by id and its reads counted as `share` says (its mod's services' [`Services::worker_share`]), under the
    /// permissions its mod held as it started the worker (`grants`, of those a worker's calls need). A
    /// worker's reads count in a queue of its own, and settle into its runtime at its next turn.
    pub fn for_worker(
        &mut self,
        id: &ModId,
        reader: Option<Arc<dyn super::host::ContentReader>>,
        share: WorkerShare,
        grants: &[crate::bindings::Permission],
    ) {
        self.set_hosts(super::host::Hosts { reader, ..super::host::Hosts::default() });
        let c = self.content.get_mut();
        c.build = None;
        c.names = share.names;
        c.waiting = share.waiting;
        self.perms.get_mut().started(id.as_str(), crate::perms::Grants::from_names(grants.iter().map(|p| p.name())));
    }

    /// Longshot's version and the game's build `read.version` names, in place of the host's: the fake game's workers,
    /// whose host's are their threads' own.
    pub fn set_read_build(&mut self, longshot: String, build: String) {
        self.content.get_mut().build = Some((longshot, build));
    }

    /// A read counted from now until the hold is dropped.
    #[must_use]
    pub fn content_read_hold(&self) -> ReadHold {
        let waiting = Arc::clone(&self.content.borrow().waiting);
        *waiting.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        ReadHold(waiting)
    }
}

/// A read counted in `waiting` that will not reach the reader's thread: its count given back.
fn give_back(waiting: &Mutex<usize>) {
    let mut w = waiting.lock().unwrap_or_else(PoisonError::into_inner);
    *w = w.saturating_sub(1);
}

/// `content.read.version`'s token from what `read` answers from: the game's build, Longshot's version (its own data
/// with it), the game's language (as its text archive names it) and the mods' layers' fingerprint: 16 hex digits.
fn read_version(build: &str, longshot: &str, language: &str, layers: u64) -> String {
    let lang = content::read::archive_code(language).unwrap_or(language);
    let parts = [build.as_bytes(), longshot.as_bytes(), lang.as_bytes(), &layers.to_le_bytes()];
    let h = parts.iter().fold(content::fnv::SEED, |h, part| content::fnv::mix(content::fnv::mix(h, part), &[0xff]));
    format!("{h:016x}")
}

fn language(o: &ReadTextOptions) -> ApiResult<Option<String>> {
    match &o.language {
        None => Ok(None),
        Some(l) => content::read::archive_code(l).map(|c| Some(c.to_owned())).ok_or_else(|| {
            ApiError::argument(format!(
                "no text archive of the language {:?} in this game (an archive's code such as USen, or a language such as en-GB)",
                l.chars().take(40).collect::<String>()
            ))
        }),
    }
}

fn label_ok(what: &str, s: &str) -> ApiResult<()> {
    if s.is_empty() || s.len() > LABEL_MAX || s.contains('\0') {
        return Err(ApiError::argument(format!("{what} is 1 to {LABEL_MAX} bytes of text")));
    }
    Ok(())
}

impl Services {
    /// `row`'s read, its names checked (an id of a mod's own actor resolved).
    fn row_job(&self, cx: &CallCx<'_>, table: &str, key: &str) -> ApiResult<ReadJob> {
        if !word_ok(table, 64, false) {
            return Err(ApiError::argument("a table's name is 1 to 64 letters and digits, as ActorInfo"));
        }
        label_ok("a row's key", key)?;
        Ok(ReadJob::Row { table: table.to_owned(), key: self.named(cx, key) })
    }
}

/// `mapParam`'s read, its page checked.
fn map_param_job(page: &str) -> ApiResult<ReadJob> {
    if !word_ok(page, 63, true) {
        return Err(ApiError::argument(
            "a map page is a map's name, 1 to 63 letters, digits and _: KokiriForest_Child, InsideTheDekuTree",
        ));
    }
    Ok(ReadJob::MapParam { page: page.to_owned() })
}

/// `placements`' read, its map and filter checked.
fn placements_job(map: &str, options: &PlacementsOptions) -> ApiResult<ReadJob> {
    if !word_ok(map, 63, true) {
        return Err(ApiError::argument(
            "a map's name is 1 to 63 letters, digits and _, as state().map names it: KokiriForest_Child",
        ));
    }
    if options.param.as_deref().is_some_and(|p| !word_ok(p, 64, true)) {
        return Err(ApiError::argument("a parameter's key is 1 to 64 letters, digits and _, as Drop__DropActor"));
    }
    if options.actor.as_deref().is_some_and(|a| !word_ok(a, 63, true)) {
        return Err(ApiError::argument("an actor's name is 1 to 63 letters, digits and _, as Obj_TreasureBox"));
    }
    Ok(ReadJob::Placements {
        map: map.to_owned(),
        param: options.param.clone(),
        actor: options.actor.clone(),
        whole: false,
    })
}

impl ContentApi for Services {
    fn item(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("item", def.as_str())
    }
    fn actor(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("actor", def.as_str())
    }
    fn model(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("model", def.as_str())
    }
    fn model_of(&self, _cx: &mut CallCx<'_>, actor_or_model: &str) -> ApiResult<String> {
        // (a name of more than 63 bytes, or a character a name has not, is refused as one by the declaration)
        let name: String =
            actor_or_model.chars().take(64).map(|c| if c == '"' || c == '\\' || c < ' ' { '?' } else { c }).collect();
        let def = serde_json::json!({ "of": name }).to_string();
        self.declare("modelOf", &def)
    }
    fn prop(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("prop", def.as_str())
    }
    fn place(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("place", def.as_str())
    }
    fn light(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("light", def.as_str())
    }
    fn change(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("change", def.as_str())
    }
    fn change_actor(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("changeActor", def.as_str())
    }
    fn text(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("text", def.as_str())
    }
    fn flag(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("flag", def.as_str())
    }
    fn tree(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("tree", def.as_str())
    }
    fn messages(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("messages", def.as_str())
    }
    fn sound(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("sound", def.as_str())
    }
    fn alias(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("alias", def.as_str())
    }
    fn serve(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("serve", def.as_str())
    }
    fn grotto(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("grotto", def.as_str())
    }
    fn animation_file(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("animationFile", def.as_str())
    }
    fn path(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("path", def.as_str())
    }
    fn patrol(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("patrol", def.as_str())
    }
    fn schedule(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("schedule", def.as_str())
    }
    fn map(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("map", def.as_str())
    }
    fn entrance(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("entrance", def.as_str())
    }
    fn exit(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("exit", def.as_str())
    }
    fn plants(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("plants", def.as_str())
    }
    fn adventure(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<String> {
        self.declare("adventure", def.as_str())
    }
    fn patch(&self, _cx: &mut CallCx<'_>, def: &Json) -> ApiResult<()> {
        self.declare("patch", def.as_str()).map(|_| ())
    }
    fn particle_limit(&self, _cx: &mut CallCx<'_>, count: i64) -> ApiResult<()> {
        let (own, most) = (game_core::particles::LIMIT_OWN, game_core::particles::LIMIT_MOST);
        let count = u32::try_from(count).ok().filter(|n| (own..=most).contains(n)).ok_or_else(|| {
            ApiError::argument(format!(
                "content.particleLimit(): count is {own} (the game's own) to {most}, not {count}"
            ))
        })?;
        if !game_core::particles::limit_available() {
            return Err(ApiError::not_available("content.particleLimit (this game build has no place for it)"));
        }
        if count == own {
            return Ok(()); // (the game's own already: no file made for it)
        }
        // (the game's lists of the effects playing follow the slots: the particles.list* sites and particles.links. Both
        // patches or neither: the slots alone would leave the effects' heap too small for them)
        let mut s = self.content.borrow_mut();
        let Some((_, c)) = s.running.as_mut() else {
            return Err(ApiError::context("content.particleLimit(): the content stage is over"));
        };
        c.declare_all("patch", &game_core::particles::limit_patches(count))
            .map_err(|e| ApiError::argument(format!("content.particleLimit(): {e}")))
    }
}

impl ContentReadApi for Services {
    fn version(&self, _cx: &mut CallCx<'_>) -> ApiResult<String> {
        // (the language a read with none reads in is the reader's: a worker's reader is its mod's)
        let language = self.hosts().reader.as_ref().map_or_else(host_sys::info::game_language, |r| r.language());
        let (longshot, build) = self
            .content
            .borrow()
            .build
            .clone()
            .unwrap_or_else(|| (host_sys::info::version(), host_sys::info::build_id()));
        Ok(read_version(&build, &longshot, &language, content::layers::LAYERS.fingerprint()))
    }

    fn row(&self, cx: &mut CallCx<'_>, table: &str, key: &str, promise: Promise) -> ApiResult<()> {
        let job = self.row_job(cx, table, key)?;
        self.read_enqueue(job, promise, resolve::content_read_row)
    }

    fn row_sync(&self, cx: &mut CallCx<'_>, table: &str, key: &str) -> ApiResult<Json> {
        self.read_now(&self.row_job(cx, table, key)?)
    }

    fn text(
        &self,
        _cx: &mut CallCx<'_>,
        file: &str,
        label: &str,
        options: &ReadTextOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        let ok = !file.is_empty()
            && file.len() <= 128
            && file.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-./".contains(&c));
        if !ok {
            return Err(ApiError::argument(
                "a message file is its path in the text archive, as ActorMsg/Enemy.msbt (letters, digits, _ - . and /)",
            ));
        }
        label_ok("a label", label)?;
        let job = ReadJob::Text {
            language: language(options)?,
            file: file.to_owned(),
            label: label.to_owned(),
            tags: options.tags == Some(true),
        };
        self.read_enqueue(job, promise, resolve::content_read_text)
    }

    fn actor_name(
        &self,
        cx: &mut CallCx<'_>,
        actor: &str,
        options: &ReadTextOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        let actor = self.named(cx, actor);
        if actor.is_empty() || actor.len() > 63 || actor.contains('\0') {
            return Err(ApiError::argument("an actor's name is 1 to 63 bytes, as Enemy_Octorok"));
        }
        let job = ReadJob::ActorName { language: language(options)?, actor, tags: options.tags == Some(true) };
        self.read_enqueue(job, promise, resolve::content_read_actor_name)
    }

    fn item(&self, cx: &mut CallCx<'_>, actor: &str, options: &ReadTextOptions, promise: Promise) -> ApiResult<()> {
        let actor = self.named(cx, actor);
        if actor.is_empty() || actor.len() > 63 || actor.contains('\0') || actor.contains('/') {
            return Err(ApiError::argument("an item's actor is 1 to 63 bytes, as Obj_HeartPiece"));
        }
        let job = ReadJob::Item { language: language(options)?, actor };
        self.read_enqueue(job, promise, resolve::content_read_item)
    }

    fn map_name(&self, _cx: &mut CallCx<'_>, map: &str, options: &ReadTextOptions, promise: Promise) -> ApiResult<()> {
        if !word_ok(map, 63, true) {
            return Err(ApiError::argument(
                "a map's name is 1 to 63 letters, digits and _, as state().map names it: KokiriForest_Child",
            ));
        }
        let job =
            ReadJob::MapName { language: language(options)?, map: map.to_owned(), tags: options.tags == Some(true) };
        self.read_enqueue(job, promise, resolve::content_read_map_name)
    }

    fn map_frame(&self, _cx: &mut CallCx<'_>, map: &str, promise: Promise) -> ApiResult<()> {
        if !word_ok(map, 63, true) {
            return Err(ApiError::argument(
                "a map's name is 1 to 63 letters, digits and _, as state().map names it: KokiriForest_Child",
            ));
        }
        self.read_enqueue(ReadJob::MapFrame { map: map.to_owned() }, promise, resolve::content_read_map_frame)
    }

    fn map_param(&self, _cx: &mut CallCx<'_>, page: &str, promise: Promise) -> ApiResult<()> {
        self.read_enqueue(map_param_job(page)?, promise, resolve::content_read_map_param)
    }

    fn map_param_sync(&self, _cx: &mut CallCx<'_>, page: &str) -> ApiResult<Json> {
        self.read_now(&map_param_job(page)?)
    }

    fn map_pages(&self, _cx: &mut CallCx<'_>, promise: Promise) -> ApiResult<()> {
        self.read_enqueue(ReadJob::MapPages, promise, resolve::content_read_map_pages)
    }

    fn map_pages_sync(&self, _cx: &mut CallCx<'_>) -> ApiResult<Json> {
        self.read_now(&ReadJob::MapPages)
    }

    fn component(&self, cx: &mut CallCx<'_>, actor: &str, name: &str, promise: Promise) -> ApiResult<()> {
        let actor = self.named(cx, actor);
        if !word_ok(&actor, 63, true) {
            return Err(ApiError::argument("an actor's name is 1 to 63 letters, digits and _, as Enemy_Octorok"));
        }
        if !word_ok(name, 71, false) {
            return Err(ApiError::argument("a component is named by its reference, letters and digits: Life, DropRef"));
        }
        self.read_enqueue(ReadJob::Component { actor, name: name.to_owned() }, promise, resolve::content_read_component)
    }

    fn placements(
        &self,
        _cx: &mut CallCx<'_>,
        map: &str,
        options: &PlacementsOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        self.read_enqueue(placements_job(map, options)?, promise, resolve::content_read_placements)
    }

    fn placements_sync(&self, _cx: &mut CallCx<'_>, map: &str, options: &PlacementsOptions) -> ApiResult<Json> {
        self.read_now(&placements_job(map, options)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_read_versions_token_stays_fnv_1a() {
        assert_eq!(read_version("0100aaaa", "1.2.3", "zz", 7), "6a9fb9161b3a2ad1");
    }
    #[test]
    fn an_entrance_is_found_by_its_id_and_the_callers_own_by_its_name() {
        let s = Services::for_tests(Arc::new(MemDisk::new()));
        let (me, other) = (ModId::new("me/maps"), ModId::new("x/y"));
        let mut c = content::plan::Content::new("me/maps", "en");
        let name =
            c.declare("entrance", br#"{"id": "Gate", "map": "Field", "position": [0, 0, 0]}"#).expect("declared");
        s.content_added(&me, c);
        let start = |caller: &ModId, to: &str| s.content_arrival(caller, to).map(|a| a.start);
        assert_eq!(start(&me, ":Gate"), Some(name.clone()));
        assert_eq!(start(&me, &name), Some(name.clone()), "what entrance() gave, as an exit's \"to\" takes it");
        assert_eq!(start(&ModId::new("tests:me/maps"), ":Gate"), Some(name.clone()), "a mod's tests are the mod");
        assert_eq!(start(&other, "me/maps:Gate"), None, "a mod that is off");
        assert_eq!(start(&ModId::new(""), "me/maps:Gate"), Some(name.clone()), "but for the save");
        s.running.borrow_mut().insert(me.clone(), false);
        assert_eq!(start(&other, "me/maps:Gate"), Some(name.clone()));
        assert_eq!(start(&other, &name), None, "another mod's is named by its mod");
        assert_eq!(start(&me, ":Door"), None);
    }

    /// A map of a mod's own stays in the game when its script stops, and Link may be in it: its exits stay open, and
    /// those in the game's maps do not.
    #[test]
    fn a_stopped_mods_own_map_keeps_its_exits() {
        let s = Services::for_tests(Arc::new(MemDisk::new()));
        let me = ModId::new("me/maps");
        let mut c = content::plan::Content::new("me/maps", "en");
        let cave = c.declare("map", br#"{"id": "Cave", "like": "Shrine"}"#).expect("a map");
        let gate = c.declare("entrance", br#"{"id": "Gate", "map": "Field", "position": [0, 0, 0]}"#).expect("a place");
        for (id, map) in [("Out", cave.as_str()), ("In", "Field")] {
            let exit = format!(
                r#"{{"id": "{id}", "map": "{map}", "age": "none", "center": [0, 0, 0], "size": [1, 1, 1], "to": "{gate}"}}"#
            );
            c.declare("exit", exit.as_bytes()).expect("an exit");
        }
        s.content_added(&me, c);
        let here = |map: &str| s.content_exits(map).len();
        s.running.borrow_mut().insert(me.clone(), false);
        assert_eq!((s.content_has_exits(), here(&cave), here("Field")), (true, 1, 1));
        s.running.borrow_mut().remove(&me);
        assert_eq!((s.content_has_exits(), here(&cave), here("Field")), (true, 1, 0), "stopped");
        assert!(s.content_arrival(&me, &gate).is_some(), "and it leads somewhere");
        s.content_forget(&me);
        assert_eq!((s.content_has_exits(), here(&cave)), (false, 0), "its map is not there");
    }

    use std::sync::mpsc::Receiver;

    use game_sites::MainThread;

    use super::super::host::Hosts;
    use crate::call::Settled;
    use crate::disk::MemDisk;
    use crate::value::Value;

    #[test]
    fn a_workers_services_name_the_mods_items_as_its_mods_do_and_count_its_reads_with_them() {
        host_sys::fake::reset();
        host_sys::fake::put_romfs(
            "RSDB/ActorInfo.Product.100.rstbl.byml.zs",
            &game_core::songs::fake::table(&["Obj_Rupee_Blue"]),
        );
        let main = Services::for_tests(Arc::new(MemDisk::new()));
        let me = ModId::new("me/items");
        // (the worker's services made before the mod's content is known, as a worker started early is)
        let mut worker = Services::for_tests(Arc::new(MemDisk::new()));
        worker.for_worker(&me, None, main.worker_share(), &[]);
        let mut c = content::plan::Content::new("me/items", "en");
        let rupee = c.declare("item", br#"{"id":"Rupee7","from":"Obj_Rupee_Blue"}"#).expect("an item");
        main.content_added(&me, c);
        assert_eq!(main.content_resolve(&me, ":Rupee7").as_deref(), Some(rupee.as_str()));
        assert_eq!(worker.content_resolve(&me, ":Rupee7").as_deref(), Some(rupee.as_str()), "the same in a worker");
        assert_eq!(worker.content_resolve(&me, ":Rupee8"), None);
        main.content_forget(&me);
        assert_eq!(worker.content_resolve(&me, ":Rupee7"), None, "let go with its mod's");
        let hold = worker.content_read_hold();
        assert!(!main.content_reads_settle(Duration::ZERO), "a worker's read waits in its mod's count");
        drop(hold);
        assert!(main.content_reads_settle(Duration::ZERO));
    }

    #[test]
    fn the_game_side_knows_each_copy_and_the_game_actor_it_comes_from() {
        use game_core::cast::copied_from;
        let main = Services::for_tests(Arc::new(MemDisk::new()));
        let (me, other) = (ModId::new("me/people"), ModId::new("me/others"));
        let mut c = content::plan::Content::new("me/people", "en");
        let boss = c.declare("actor", br#"{"id":"Boss","from":"Npc_Boss"}"#).expect("an actor");
        let twin = c.declare("actor", format!(r#"{{"id":"Twin","from":"{boss}"}}"#).as_bytes()).expect("its copy");
        c.declare("changeActor", br#"{"actor":"Npc_Worker","range":90}"#).expect("a change");
        main.content_added(&me, c);
        assert_eq!(copied_from(&boss).as_deref(), Some("Npc_Boss"));
        assert_eq!(copied_from(&twin).as_deref(), Some("Npc_Boss"), "a copy's copy: the game's own at its start");
        assert_eq!(copied_from("Npc_Worker"), None, "the game's own, changed, is no copy");
        // (another mod's come beside them, one left out of the game does not, and a mod let go takes its own away)
        let mut c = content::plan::Content::new("me/others", "en");
        let cow = c.declare("actor", br#"{"id":"Cow","from":"Animal_Cow"}"#).expect("an actor");
        main.content_added(&other, c);
        main.content_not_added(BTreeSet::from([twin.clone()]));
        assert_eq!(copied_from(&cow).as_deref(), Some("Animal_Cow"));
        assert_eq!((copied_from(&boss).is_some(), copied_from(&twin)), (true, None));
        main.content_forget(&me);
        assert_eq!((copied_from(&boss), copied_from(&cow).is_some()), (None, true));
        main.content_forget(&other);
    }

    #[test]
    fn the_read_version_changes_with_what_read_answers_from() {
        let v = read_version("0100abcd", "1.2.0 (source 1f)", "en-US", 7);
        assert_eq!(v.len(), 16);
        assert_eq!(v, read_version("0100abcd", "1.2.0 (source 1f)", "USen", 7), "a language as its archive names it");
        for other in [
            read_version("0100abce", "1.2.0 (source 1f)", "en-US", 7),
            read_version("0100abcd", "1.2.1 (source 2a)", "en-US", 7),
            read_version("0100abcd", "1.2.0 (source 1f)", "fr-FR", 7),
            read_version("0100abcd", "1.2.0 (source 1f)", "en-US", 8),
        ] {
            assert_ne!(v, other);
        }
    }

    /// A reader whose every answer waits until the test lets it go (one message on `go` a read).
    struct HeldReader {
        go: Mutex<Receiver<()>>,
    }

    impl ContentReader for HeldReader {
        fn read(&self, _: &ReadJob) -> Result<Option<String>, (crate::error::ErrorClass, String)> {
            let _ = self.go.lock().unwrap_or_else(PoisonError::into_inner).recv();
            Ok(Some("\"held\"".into()))
        }
    }

    fn answered(p: Promise, j: Json) {
        p.resolve(Value::String(j.as_str().to_owned()));
    }

    /// The fake game's frame barrier (modtool's Session::frame): while the reader holds a read, the wait says so and
    /// nothing is settled; once the reader answers, the wait ends and the answer is there to take at once, whatever the
    /// PC's load. Without the wait the answer would come at a frame the reader's thread decides.
    #[test]
    fn a_frame_waits_for_a_held_read_and_takes_its_answer_at_once() {
        let services = Services::for_tests(Arc::new(MemDisk::new()));
        let (tx, rx) = channel();
        services.set_hosts(Hosts { reader: Some(Arc::new(HeldReader { go: Mutex::new(rx) })), ..Hosts::default() });
        let main = MainThread::for_tests();
        let settlements = Arc::new(Settlements::default());
        let job = ReadJob::Text { language: None, file: "ActorMsg/Enemy.msbt".into(), label: "x".into(), tags: false };
        services.read_enqueue(job, settlements.promise(7), answered).unwrap();

        assert!(!services.content_reads_settle(Duration::from_millis(50)), "the read is held: the wait says one waits");
        assert!(settlements.take(&main).is_empty(), "nothing is answered while the reader holds it");

        let go = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            tx.send(()).unwrap();
        });
        assert!(services.content_reads_settle(Duration::from_secs(5)), "the reader answered within the wait");
        let taken = settlements.take(&main);
        assert!(
            matches!(taken.as_slice(), [(7, Settled::Whole(Ok(Value::String(s))))] if s == "\"held\""),
            "the answer is there when the wait ends: {taken:?}"
        );
        go.join().unwrap();
        assert!(services.content_reads_settle(Duration::ZERO), "nothing waits after it");
    }

    #[test]
    fn names_are_words() {
        assert!(word_ok("ActorInfo", 64, false));
        assert!(!word_ok("Actor_Info", 64, false));
        assert!(word_ok("KokiriForest_Child", 63, true));
        assert!(!word_ok("", 63, true));
    }

    #[test]
    fn adventures_are_chosen_in_the_loaders_order() {
        // (as the adventures are kept, by id; the loader's order puts the content-only z/z first)
        let all = vec![(ModId::new("a/a"), 1), (ModId::new("m/m"), 2), (ModId::new("z/z"), 3)];
        let order = [ModId::new("z/z"), ModId::new("a/a")];
        let ids: Vec<_> = in_load_order(all, &order).into_iter().map(|(_, n)| n).collect();
        assert_eq!(ids, [3, 1, 2], "one not in the order last");
    }
}
