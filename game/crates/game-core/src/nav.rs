//! The mods' navmesh queries: the point on the navmesh closest to a position, asked on the main thread at the acquire
//! phase and made on the navmesh manager's update job's thread, after its update. The mods' `nav.closest` uses it.
//! docs/dev/reference/nav.md has what was read of the game, and what a run showed.
//!
//! Why not on the main thread: the game's query (`nav.closest`, f_80542dc0) takes the navmesh manager's reader/writer
//! lock shared, and the manager's update (f_80781b00, run as a job) holds it exclusively while it steps the navmesh
//! world, which may wait on job batches the main thread runs. A query from the main thread could wait on an update that
//! waits on the main thread. So the query is made by the update's own thread, at its return (`nav.updated`), with every
//! lock it took released and the navmesh as that update left it; the game's own readers (the AI's query nodes, the
//! movement code) take the same lock shared at the same time, as they always do.
//!
//! The hand-over is the rays' ([`crate::rays`]): a fixed array of slots, no lock: the main thread writes a slot's ask and
//! makes it asked (a release store); the update takes asked slots (a compare-and-swap to querying), queries, writes
//! the answer and makes it done; the main thread reads a done slot's answer (an acquire load) and frees it. An asker
//! that gives up ([`cancel`]) frees an asked slot at once, or marks a querying one dropped for the update to free. With
//! nothing asked the site is off; while it is on, an update with nothing asked reads one word.
//!
//! The request is built as the game's own callers build it on their stack ([`crate::layout::nav`]): a character type,
//! the position, how far to look, the game's default face filter, no navmesh object of the asker's, no flags. A mod has
//! no actor asking, so its character type is the map's first (0), and no cut of its own is passed over.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use game_sites::chain::{self, Handler};
use game_sites::{MainThread, SiteCx, SiteId};
use guest::GuestCtx;

use crate::call;
use crate::layout::nav as layout;
use crate::locations::Location;
use crate::lock;
use crate::mem;

/// Queries waiting or being made at once, every asker's together.
pub const QUERIES: usize = 128;

/// Most closest points made by one update; the remainder wait for a later update.
const QUERIES_PER_UPDATE: usize = 32;

/// The site the queries are made at.
const SITE: &str = "nav.updated";

/// One query: the point on the navmesh closest to `position`, looked for within `radius` metres; or, with `to`, the
/// path along it from `position` to `to` (each end's face looked for within `radius`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ask {
    /// Where to look from (a path's start), in metres.
    pub position: [f32; 3],
    /// How far to look, in metres, along the ground and up and down alike.
    pub radius: f32,
    /// A path's goal: `None` for the closest point.
    pub to: Option<[f32; 3]>,
}

/// A query's answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Answer {
    /// The game has no navmesh manager now (the title screen, a load), or the call was refused.
    #[default]
    NoNavMesh,
    /// No navmesh within the radius (a path: no face at an end, or no way at all).
    Nothing,
    /// The closest point on the navmesh.
    Point([f32; 3]),
    /// A path along the navmesh.
    Path {
        /// Its points, from its start to its end.
        points: Vec<[f32; 3]>,
        /// Whether it reaches the goal (else it ends as near it as the search came).
        complete: bool,
    },
}

/// This build has the closest-point query, the manager's variable and the update's site (the bit of [`features`]).
pub const CLOSEST: u32 = 1 << 0;
/// This build has Havok's path search and what it needs (the input's and output's constructors, the allocator, the
/// release), besides [`CLOSEST`]'s.
pub const PATH: u32 = 1 << 1;

/// Most paths made by one update, besides its closest points.
const PATHS_PER_UPDATE: usize = 4;
/// An update makes no more paths once their searches have taken this long: they run on the game's own thread, one after
/// the other, and a search that opens many nodes can take most of it alone. What waits is made by the next ones. The
/// closest points are made all the same: a long path keeps none of them waiting.
const PATHS_TIME: Duration = Duration::from_millis(1);
/// The most points a path answers with (the rest left out: a path that long is cut, not complete).
pub const PATH_POINTS: usize = 256;
/// The most nodes a mod's path search opens: past it the search ends as near the goal as it came, not complete. The
/// navigator's own limit: 40 m on Hyrule Field can take 9,400 (docs/dev/reference/nav.md has the runs and their cost).
const PATH_ITERATIONS: i32 = 10_000;

/// What this build provides (`game_nav_features`): [`CLOSEST`] and [`PATH`], or less.
#[must_use]
pub fn features() -> u32 {
    if test_navmesh_on() {
        return CLOSEST | PATH;
    }
    let base =
        Location::nav_closest.func().is_some() && Location::nav_manager.addr() != 0 && SiteId::by_name(SITE).is_some();
    // (the path search's functions, its allocator and its structs' fields: each a row)
    let fields = layout::Path::of_build().err().unwrap_or_default();
    let lacking: Vec<&str> =
        [Location::nav_findPath, Location::nav_pathInput, Location::nav_pathOutput, Location::nav_release]
            .into_iter()
            .filter(|l| l.func().is_none())
            .chain((Location::nav_allocator.addr() == 0).then_some(Location::nav_allocator))
            .map(Location::name)
            .chain(fields)
            .collect();
    let path = base && lacking.is_empty();
    if base && !path {
        // (a build with no entry for one of its rows: the path search is off, the closest point still answers)
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            host_sys::log::info(&format!(
                "nav: nav.path is off on this game build: no entry for {} (a mod's paths fall back to its own walk)",
                lacking.join(", ")
            ));
        });
    }
    (u32::from(base) * CLOSEST) | (u32::from(path) * PATH)
}

fn put<T: mem::Scalar>(at: u64, off: u64, v: T) -> Option<()> {
    mem::write(at, off, v).then_some(())
}

/// The closest point to `ask`'s position, made on this thread (the update's): the request and the point out built
/// below the thread's own stack, as an event's parameters are put.
fn closest(g: &mut GuestCtx<'_>, ask: &Ask) -> Option<Answer> {
    // (the variable read as it is: 0 while the game has no manager)
    let manager = mem::read::<u64>(Location::nav_manager.addr(), 0)?;
    if manager == 0 {
        return Some(Answer::NoNavMesh);
    }
    if !ask.position.iter().all(|v| v.is_finite()) || !(ask.radius.is_finite() && ask.radius > 0.0) {
        return Some(Answer::Nothing);
    }
    let req = g.sp().checked_sub(layout::REQ_SIZE + layout::OUT_SIZE + layout::STACK_GAP)? & !0xf;
    let out = req + layout::REQ_SIZE;
    mem::at(req, 0, layout::REQ_SIZE + layout::OUT_SIZE)?;
    mem::write_bytes(req, 0, &[0u8; (layout::REQ_SIZE + layout::OUT_SIZE) as usize]).then_some(())?;
    put(req, layout::REQ_TYPE, 0i32)?;
    for (k, v) in ask.position.iter().enumerate() {
        put(req, layout::REQ_POS + 4 * k as u64, *v)?;
    }
    put(req, layout::REQ_RADIUS, ask.radius)?;
    // (the filter, the object and the flags stay 0: the game's default filter, no cut passed over, no flags)
    let found = call::nav::closest(g, req, manager, req, out).ok()?;
    if found & 1 == 0 {
        return Some(Answer::Nothing);
    }
    let point: [f32; 3] = core::array::from_fn(|k| mem::read::<f32>(out, 4 * k as u64).unwrap_or(f32::NAN));
    Some(if point.iter().all(|v| v.is_finite()) { Answer::Point(point) } else { Answer::Nothing })
}

/// The path from `ask.position` to `ask.to`, made on this thread (the update's) by Havok's search, as the game's path
/// requests make it ([`crate::layout::nav`]): an input by its constructor with the start and one goal, an output
/// allocated and made as the request's, the path read off it and the output released. Each end is first brought onto
/// the navmesh, by [`closest`] within the radius: the search looks for an end's face itself, but found none for Link's
/// own position, 7 cm off the navmesh.
fn path(g: &mut GuestCtx<'_>, ask: &Ask) -> Option<Answer> {
    let to = ask.to?;
    let l = layout::Path::of_build().ok()?;
    let manager = mem::read::<u64>(Location::nav_manager.addr(), 0)?;
    if manager == 0 {
        return Some(Answer::NoNavMesh);
    }
    let world = mem::read::<u64>(manager, 0)?;
    let collection = if world == 0 { 0 } else { mem::read::<u64>(world, l.world_collection)? };
    if collection == 0 {
        return Some(Answer::NoNavMesh);
    }
    let finite = ask.position.iter().chain(to.iter()).all(|v| v.is_finite());
    if !finite || !(ask.radius.is_finite() && ask.radius > 0.0) {
        return Some(Answer::Nothing);
    }
    let table = mem::read::<u64>(Location::nav_allocator.addr(), 0)?;
    if table == 0 {
        return None;
    }
    let mut ends = [ask.position, to];
    for end in &mut ends {
        match closest(g, &Ask { position: *end, radius: ask.radius, to: None })? {
            Answer::Point(p) => *end = p,
            none => return Some(none),
        }
    }
    let size = l.input_size + l.point_size + 0x10;
    let base = g.sp().checked_sub(size + layout::STACK_GAP)? & !0xf;
    let (input, goal, size_word) = (base, base + l.input_size, base + l.input_size + l.point_size);
    mem::at(base, 0, size)?;
    mem::write_bytes(base, 0, &vec![0u8; size as usize]).then_some(())?;
    call::nav::path_input(g, base, input).ok()?;
    // (the start and the one goal, as the navigator's point maker f_81e9b320 writes each: its position, no face (its
    // face looked for), the world's up (the navigator's own: the constructor's is zero, and no face is found along
    // it), the flag byte cleared)
    let start = input + l.input_start;
    for (point, at) in [(start, ends[0]), (goal, ends[1])] {
        for (k, v) in at.iter().enumerate() {
            put(point, 4 * k as u64, *v)?;
        }
        put(point, 12, 0f32)?;
        put(point, l.point_key, u64::MAX)?;
        for (k, v) in layout::UP.iter().enumerate() {
            put(point, l.point_up + 4 * k as u64, *v)?;
        }
        put(point, l.point_flag, 0u8)?;
    }
    put(input, l.input_goals, goal)?;
    put(input, l.input_goals + 8, 1i32)?;
    put(input, l.input_goals + 12, layout::ARRAY_DONT_FREE | 1)?;
    put(input, l.input_search, ask.radius)?;
    put(input, l.input_search + 4, ask.radius)?;
    let most = mem::read::<i32>(input, l.input_iterations)?;
    put(input, l.input_iterations, if most > 0 { most.min(PATH_ITERATIONS) } else { PATH_ITERATIONS })?;
    put(size_word, 0, l.output_size)?;
    let output = call::nav::alloc(g, base, table, size_word).ok()?;
    if output == 0 {
        return None;
    }
    let answer = (|| {
        call::nav::path_output(g, base, output).ok()?;
        let began = Instant::now();
        call::nav::find_path(g, base, collection, input, output).ok()?;
        let took = began.elapsed();
        let data = mem::read::<u64>(output, l.output_path)?;
        let n = mem::read::<i32>(output, l.output_path + 8)?;
        log_results(output, l.output_results, n, took);
        let n = usize::try_from(n).unwrap_or(0);
        let points: Vec<[f32; 3]> = (0..n.min(PATH_POINTS))
            .map_while(|i| {
                let at = data + l.path_point * i as u64;
                let p: [f32; 3] = core::array::from_fn(|k| mem::read::<f32>(at, 4 * k as u64).unwrap_or(f32::NAN));
                p.iter().all(|v| v.is_finite()).then_some(p)
            })
            .collect();
        // (cut: past the most points, or a point that could not be read; found: the search's own status, 1, the goal
        // reached, docs/dev/reference/nav.md)
        let cut = n > PATH_POINTS || points.len() < n.min(PATH_POINTS);
        let found = mem::read::<u16>(output, l.output_results + RESULT_STATUS) == Some(STATUS_FOUND);
        Some(path_answer(points, cut, found, to, ask.radius))
    })();
    // (the output's arrays and itself freed by its last reference, as the request's are)
    let _ = call::nav::release(g, base, output);
    answer
}

/// In the output's results: the search's status (u16), and the status of a search that reached the goal.
const RESULT_STATUS: u64 = 0x0c;
const STATUS_FOUND: u16 = 1;

/// A path's answer from its points: none, no way; complete when the search says it reached the goal (`found`), it is
/// not cut and its last point is within the radius of the goal. (A path ending near the goal on the far side of a
/// wall, the search not having reached it, is not complete.)
fn path_answer(points: Vec<[f32; 3]>, cut: bool, found: bool, to: [f32; 3], radius: f32) -> Answer {
    let Some(last) = points.last() else { return Answer::Nothing };
    let d = ((last[0] - to[0]).powi(2) + (last[1] - to[1]).powi(2) + (last[2] - to[2]).powi(2)).sqrt();
    let complete = found && !cut && d <= radius + 0.05;
    Answer::Path { points, complete }
}

/// The first paths' results logged as the output holds them (its counters, its length, its status; its points'
/// count), with the search's time: what docs/dev/reference/nav.md says of them was read so. After those, each search
/// that takes [`PATHS_TIME`] or more and is the longest yet.
fn log_results(output: u64, results: u64, n: i32, took: Duration) {
    static LOGGED: AtomicU32 = AtomicU32::new(0);
    static LONGEST: AtomicU32 = AtomicU32::new(0);
    let us = u32::try_from(took.as_micros()).unwrap_or(u32::MAX);
    let longest = us > LONGEST.fetch_max(us, Ordering::Relaxed) && took >= PATHS_TIME;
    if LOGGED.fetch_add(1, Ordering::Relaxed) >= 4 && !longest {
        return;
    }
    let words: Vec<String> =
        (0..4).map(|k| format!("{:08x}", mem::read::<u32>(output, results + 4 * k).unwrap_or(0))).collect();
    host_sys::log::info(&format!("nav: a path's results {} ({n} points, {us} us)", words.join(" ")));
}

// ---- the slots ----

/// A slot's state.
const FREE: u32 = 0;
const ASKED: u32 = 1;
const QUERYING: u32 = 2;
const DONE: u32 = 3;
const DROPPED: u32 = 4;
/// Asked, for a path: a state of its own, so an update takes each kind by its own limit and in its own turn.
const ASKED_PATH: u32 = 5;

/// The state of a slot that asks `a`.
const fn asked(a: &Ask) -> u32 {
    if a.to.is_some() { ASKED_PATH } else { ASKED }
}

/// One slot: its state, the ask (the main thread's, before it is asked) and the answer (the update's, before it is
/// done). Which side may touch the ask and the answer is the state's: their locks are never contended.
struct Slot {
    state: AtomicU32,
    ask: Mutex<Ask>,
    answer: Mutex<Answer>,
}

impl Slot {
    const fn new() -> Self {
        Self {
            state: AtomicU32::new(FREE),
            ask: Mutex::new(Ask { position: [0.0; 3], radius: 0.0, to: None }),
            answer: Mutex::new(Answer::NoNavMesh),
        }
    }

    fn put_ask(&self, a: &Ask) {
        *lock(&self.ask) = *a;
    }

    fn get_ask(&self) -> Ask {
        *lock(&self.ask)
    }

    fn put_answer(&self, a: Answer) {
        *lock(&self.answer) = a;
    }

    fn get_answer(&self) -> Answer {
        lock(&self.answer).clone()
    }
}

/// Every slot, and how many are asked and not yet taken by an update.
struct Queries {
    slots: [Slot; QUERIES],
    waiting: AtomicU32,
    /// Where the next update starts among the closest points, and among the paths.
    next: AtomicUsize,
    next_path: AtomicUsize,
    /// (the main thread's: whether the site is on)
    site_on: AtomicBool,
}

static QUERIES_NOW: Queries = Queries::new();

impl Queries {
    const fn new() -> Self {
        Self {
            slots: [const { Slot::new() }; QUERIES],
            waiting: AtomicU32::new(0),
            next: AtomicUsize::new(0),
            next_path: AtomicUsize::new(0),
            site_on: AtomicBool::new(false),
        }
    }

    /// The main thread: a free slot asked, its number; `None` when every slot is taken.
    fn ask(&self, a: &Ask) -> Option<usize> {
        let (i, slot) = self.slots.iter().enumerate().find(|(_, s)| s.state.load(Ordering::Acquire) == FREE)?;
        slot.put_ask(a);
        self.waiting.fetch_add(1, Ordering::AcqRel);
        slot.state.store(asked(a), Ordering::Release);
        Some(i)
    }

    /// The update's thread: a bounded batch, its paths' time by the clock ([`Self::update_by`]).
    fn update(&self, g: &mut GuestCtx<'_>, query: impl FnMut(&mut GuestCtx<'_>, &Ask) -> Option<Answer>) {
        let began = Instant::now();
        self.update_by(g, query, || began.elapsed());
    }

    /// A bounded batch: [`QUERIES_PER_UPDATE`] closest points, then [`PATHS_PER_UPDATE`] paths or as many as start
    /// within [`PATHS_TIME`] of the first (`now`: the time since any fixed moment). Each kind starts after the last slot
    /// of its own made, so waiting slots get a turn and neither kind keeps the other waiting.
    fn update_by(
        &self,
        g: &mut GuestCtx<'_>,
        mut query: impl FnMut(&mut GuestCtx<'_>, &Ask) -> Option<Answer>,
        mut now: impl FnMut() -> Duration,
    ) {
        if self.waiting.load(Ordering::Acquire) == 0 {
            return;
        }
        self.batch(ASKED, &self.next, |slot, made| {
            self.make(g, slot, &mut query);
            made < QUERIES_PER_UPDATE
        });
        let paths_from = now();
        self.batch(ASKED_PATH, &self.next_path, |slot, made| {
            self.make(g, slot, &mut query);
            made < PATHS_PER_UPDATE && now().saturating_sub(paths_from) < PATHS_TIME
        });
    }

    /// Takes the slots in the state `asked`, from the one `next` names on and around, and hands each to `make` with how
    /// many that is, until it answers no more; `next` is then the one after the last taken.
    fn batch(&self, asked: u32, next: &AtomicUsize, mut make: impl FnMut(&Slot, usize) -> bool) {
        let start = next.load(Ordering::Relaxed) % QUERIES;
        let mut made = 0;
        for offset in 0..QUERIES {
            let slot = &self.slots[(start + offset) % QUERIES];
            if slot.state.compare_exchange(asked, QUERYING, Ordering::AcqRel, Ordering::Acquire).is_err() {
                continue;
            }
            self.waiting.fetch_sub(1, Ordering::AcqRel);
            next.store((start + offset + 1) % QUERIES, Ordering::Relaxed);
            made += 1;
            if !make(slot, made) {
                break;
            }
        }
    }

    /// A taken slot's query made and answered.
    fn make(
        &self,
        g: &mut GuestCtx<'_>,
        slot: &Slot,
        query: &mut impl FnMut(&mut GuestCtx<'_>, &Ask) -> Option<Answer>,
    ) {
        slot.put_answer(query(g, &slot.get_ask()).unwrap_or_default());
        if slot.state.compare_exchange(QUERYING, DONE, Ordering::Release, Ordering::Acquire).is_err() {
            // (dropped: its asker gave up)
            slot.state.store(FREE, Ordering::Release);
        }
    }

    /// The main thread: a done slot's answer, and the slot freed; `None` while it waits or is being made.
    fn take(&self, i: usize) -> Option<Answer> {
        let slot = self.slots.get(i)?;
        if slot.state.load(Ordering::Acquire) != DONE {
            return None;
        }
        let out = slot.get_answer();
        slot.state.store(FREE, Ordering::Release);
        Some(out)
    }

    /// The main thread: the slot given up, freed now or by the update that makes it.
    fn cancel(&self, i: usize) {
        let Some(slot) = self.slots.get(i) else { return };
        // (which kind it asks is the main thread's to know: it wrote the ask)
        match slot.state.compare_exchange(asked(&slot.get_ask()), FREE, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                self.waiting.fetch_sub(1, Ordering::AcqRel);
            }
            Err(QUERYING) => {
                if let Err(DONE) = slot.state.compare_exchange(QUERYING, DROPPED, Ordering::AcqRel, Ordering::Acquire) {
                    slot.state.store(FREE, Ordering::Release);
                }
            }
            Err(DONE) => slot.state.store(FREE, Ordering::Release),
            Err(_) => {}
        }
    }

    fn waiting(&self) -> u32 {
        self.waiting.load(Ordering::Acquire)
    }

    /// The main thread, for the test navmesh: an asked slot answered at once, as an update would.
    fn answer_now(&self, i: usize, answer: Answer) {
        let Some(slot) = self.slots.get(i) else { return };
        let asked = asked(&slot.get_ask());
        if slot.state.compare_exchange(asked, QUERYING, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            self.waiting.fetch_sub(1, Ordering::AcqRel);
            slot.put_answer(answer);
            slot.state.store(DONE, Ordering::Release);
        }
    }
}

/// A flat walkable area of a test navmesh: from `min` to `max` (x and z, metres) at height `y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestArea {
    /// Its lowest x and z.
    pub min: [f32; 2],
    /// Its highest x and z.
    pub max: [f32; 2],
    /// Its height.
    pub y: f32,
}

/// The test navmesh (`mod test`'s fake game: `game.navmesh(areas)`): `None` in the game.
static TEST_NAVMESH: Mutex<Option<Vec<TestArea>>> = Mutex::new(None);

fn test_navmesh_on() -> bool {
    host_sys::FAKE && lock(&TEST_NAVMESH).is_some()
}

/// The fake game's navmesh: flat areas the queries are answered from, at once (`Some(vec![])`: a map with none);
/// `None` puts the game's own back. Never set in the game.
pub fn set_test_navmesh(areas: Option<Vec<TestArea>>) {
    *lock(&TEST_NAVMESH) = areas;
}

/// The test navmesh's answer to `ask`: the closest point of its areas within the radius; `None` without a test
/// navmesh (the game's update answers).
fn test_answer(ask: &Ask) -> Option<Answer> {
    if !test_navmesh_on() {
        return None;
    }
    let areas = lock(&TEST_NAVMESH);
    let areas = areas.as_ref()?;
    if areas.is_empty() {
        return Some(Answer::NoNavMesh);
    }
    if let Some(to) = ask.to {
        return Some(test_path(areas, ask.position, to, ask.radius));
    }
    Some(match test_closest(areas, ask.position, ask.radius) {
        Some((_, p)) => Answer::Point(p),
        None => Answer::Nothing,
    })
}

/// The test navmesh's closest point to `at` within `radius`: its area's index and the point.
fn test_closest(areas: &[TestArea], at: [f32; 3], radius: f32) -> Option<(usize, [f32; 3])> {
    let [x, y, z] = at;
    let (d, i, p) = areas
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let p = [x.clamp(a.min[0], a.max[0]), a.y, z.clamp(a.min[1], a.max[1])];
            let d = ((p[0] - x).powi(2) + (p[1] - y).powi(2) + (p[2] - z).powi(2)).sqrt();
            (d, i, p)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    (d <= radius).then_some((i, p))
}

/// Where two test areas meet (their edges touching or overlapping, at heights within half a metre): the middle of
/// what they share, at the higher's height.
fn test_door(a: &TestArea, b: &TestArea) -> Option<[f32; 3]> {
    let lo = [a.min[0].max(b.min[0]), a.min[1].max(b.min[1])];
    let hi = [a.max[0].min(b.max[0]), a.max[1].min(b.max[1])];
    if lo[0] > hi[0] || lo[1] > hi[1] || (a.y - b.y).abs() > 0.5 {
        return None;
    }
    Some([(lo[0] + hi[0]) / 2.0, a.y.max(b.y), (lo[1] + hi[1]) / 2.0])
}

/// The test navmesh's path: each end on its closest area, then through the areas that meet (fewest first), by the
/// middle of each meeting; nothing when an end has no area within the radius or no way joins them. Cut at
/// [`PATH_POINTS`] and not complete then, as the game's.
fn test_path(areas: &[TestArea], from: [f32; 3], to: [f32; 3], radius: f32) -> Answer {
    let (Some((a, start)), Some((b, goal))) = (test_closest(areas, from, radius), test_closest(areas, to, radius))
    else {
        return Answer::Nothing;
    };
    let mut came = vec![usize::MAX; areas.len()];
    came[a] = a;
    let mut queue = std::collections::VecDeque::from([a]);
    while let Some(i) = queue.pop_front() {
        for j in 0..areas.len() {
            if came[j] == usize::MAX && test_door(&areas[i], &areas[j]).is_some() {
                came[j] = i;
                queue.push_back(j);
            }
        }
    }
    if came[b] == usize::MAX {
        return Answer::Nothing;
    }
    let mut doors = Vec::new();
    let mut i = b;
    while i != a {
        let j = came[i];
        doors.extend(test_door(&areas[j], &areas[i]));
        i = j;
    }
    doors.reverse();
    let mut points = vec![start];
    points.extend(doors);
    points.push(goal);
    let cut = points.len() > PATH_POINTS;
    points.truncate(PATH_POINTS);
    path_answer(points, cut, true, to, radius)
}

/// Turns the update's site on or off.
fn site(on: bool) {
    let Some(id) = SiteId::by_name(SITE) else { return };
    let handler = on.then_some(Handler::Fn(on_nav_updated));
    if let Err(e) = chain::set_owner(id, handler) {
        host_sys::log::warn(&format!("mods: nav: {e}"));
    }
}

/// A query asked, on the main thread (`game_nav_ask`): its slot, or `None` when every slot is taken or the build has
/// no navmesh queries. The first ask turns the update's site on.
pub fn ask(_main: &MainThread, ask: &Ask) -> Option<usize> {
    if features() & if ask.to.is_some() { PATH } else { CLOSEST } == 0 {
        return None;
    }
    let slot = QUERIES_NOW.ask(ask)?;
    if let Some(answer) = test_answer(ask) {
        // (the fake game's navmesh: made now, as an update would, and taken at the frame's end)
        QUERIES_NOW.answer_now(slot, answer);
        return Some(slot);
    }
    if !QUERIES_NOW.site_on.swap(true, Ordering::Relaxed) {
        site(true);
    }
    Some(slot)
}

/// The slot's answer, on the main thread (`game_nav_take`): once made, the answer (the slot freed); `None` while it
/// waits or is being made.
#[must_use]
pub fn take(_main: &MainThread, slot: usize) -> Option<Answer> {
    QUERIES_NOW.take(slot)
}

/// The asker gives the slot up, on the main thread (`game_nav_cancel`): freed now, or by the update that makes it.
pub fn cancel(_main: &MainThread, slot: usize) {
    QUERIES_NOW.cancel(slot);
}

/// Queries asked and not yet taken by an update (`game_nav_waiting`): any thread, one load.
#[must_use]
pub fn waiting() -> u32 {
    QUERIES_NOW.waiting()
}

/// The update's site off, on the main thread, once nothing waits (`game_nav_idle`): the asker calls it when it has no
/// query left.
pub fn idle(_main: &MainThread) {
    if !QUERIES_NOW.site_on.load(Ordering::Relaxed) || QUERIES_NOW.waiting() != 0 {
        return;
    }
    QUERIES_NOW.site_on.store(false, Ordering::Relaxed);
    site(false);
}

/// `nav.updated`, while queries are asked: a batch made on the update's thread (every register kept).
pub(crate) fn on_nav_updated(cx: &mut SiteCx<'_, '_>) -> i32 {
    QUERIES_NOW.update(cx.guest(), |g, ask| if ask.to.is_some() { path(g, ask) } else { closest(g, ask) });
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locations::fake as locations;
    use host_sys::call::CallResult;
    use host_sys::fake;

    const ASK: Ask = Ask { position: [1.0, 120.0, -3.0], radius: 2.0, to: None };

    fn ctx() -> guest::Ctx {
        guest::Ctx::zeroed()
    }

    #[test]
    fn a_query_is_asked_made_and_taken() {
        let q = Queries::new();
        let i = q.ask(&ASK).unwrap();
        assert_eq!(q.waiting(), 1);
        assert_eq!(q.take(i), None, "waits");
        let mut raw = ctx();
        let mut g = GuestCtx::new(&mut raw);
        q.update(&mut g, |_, a| {
            assert_eq!(*a, ASK);
            Some(Answer::Point([1.0, 118.5, -3.0]))
        });
        assert_eq!(q.waiting(), 0);
        assert_eq!(q.take(i), Some(Answer::Point([1.0, 118.5, -3.0])));
        assert_eq!(q.take(i), None, "the slot freed");
        // (a query the game refused reads as no navmesh)
        let i = q.ask(&ASK).unwrap();
        q.update(&mut g, |_, _| None);
        assert_eq!(q.take(i), Some(Answer::NoNavMesh));
    }

    #[test]
    fn a_cancelled_query_is_freed_or_dropped_for_the_update() {
        let q = Queries::new();
        let i = q.ask(&ASK).unwrap();
        q.cancel(i);
        assert_eq!(q.waiting(), 0, "freed at once");
        let mut raw = ctx();
        let mut g = GuestCtx::new(&mut raw);
        let mut made = 0;
        q.update(&mut g, |_, _| {
            made += 1;
            Some(Answer::Nothing)
        });
        assert_eq!(made, 0, "not made");
        // (given up while being made: dropped, then freed by the update)
        let i = q.ask(&ASK).unwrap();
        q.update(&mut g, |_, _| {
            q.cancel(i);
            Some(Answer::Nothing)
        });
        assert_eq!(q.slots[i].state.load(Ordering::Acquire), FREE);
        assert_eq!(q.take(i), None);
    }

    #[test]
    fn every_slot_taken_refuses_an_ask() {
        let q = Queries::new();
        for _ in 0..QUERIES {
            assert!(q.ask(&ASK).is_some());
        }
        assert_eq!(q.ask(&ASK), None);
    }

    #[test]
    fn updates_bound_batches_and_give_later_slots_a_turn() {
        let q = Queries::new();
        let slots: Vec<_> = (0..QUERIES).map(|_| q.ask(&ASK).unwrap()).collect();
        let mut raw = ctx();
        let mut g = GuestCtx::new(&mut raw);
        for batch in 0..QUERIES / QUERIES_PER_UPDATE {
            let mut made = 0;
            q.update(&mut g, |_, _| {
                made += 1;
                Some(Answer::Nothing)
            });
            assert_eq!(made, QUERIES_PER_UPDATE);
            for &i in &slots[batch * QUERIES_PER_UPDATE..(batch + 1) * QUERIES_PER_UPDATE] {
                assert_eq!(q.take(i), Some(Answer::Nothing));
                // Refill earlier slots; they must not starve the later ones.
                assert_eq!(q.ask(&ASK), Some(i));
            }
        }
    }

    const WAY: Ask = Ask { to: Some([4.0, 0.0, 8.5]), ..ASK };

    /// One update of `q` by a made-up clock on which each path takes `path` and each point no time: how many points and
    /// how many paths it made.
    fn made(q: &Queries, path: Duration) -> (usize, usize) {
        let mut raw = ctx();
        let mut g = GuestCtx::new(&mut raw);
        let clock = std::cell::Cell::new(Duration::from_secs(7));
        let (mut points, mut paths) = (0, 0);
        q.update_by(
            &mut g,
            |_, a| {
                if a.to.is_some() {
                    paths += 1;
                    clock.set(clock.get() + path);
                } else {
                    points += 1;
                }
                Some(Answer::Nothing)
            },
            || clock.get(),
        );
        (points, paths)
    }

    /// Path searches cost the game's own thread: none after the one that brings them to [`PATHS_TIME`], the rest made by
    /// the next updates in turn.
    #[test]
    fn an_update_stops_once_its_path_searches_have_taken_their_time() {
        let q = Queries::new();
        let slots: Vec<_> = (0..6).map(|_| q.ask(&WAY).unwrap()).collect();
        for &i in &slots[..3] {
            assert_eq!(made(&q, PATHS_TIME), (0, 1), "one long search an update");
            assert_eq!(q.take(i), Some(Answer::Nothing), "in turn");
            // (asked again at once: it waits for the others)
            assert_eq!(q.ask(&WAY), Some(i));
        }
        assert_eq!(made(&q, PATHS_TIME / 2), (0, 2), "the second brings them to their time");
        assert_eq!((q.take(slots[3]), q.take(slots[4])), (Some(Answer::Nothing), Some(Answer::Nothing)), "in turn");
    }

    /// Short searches: as many as the update's count of paths allows.
    #[test]
    fn an_update_makes_four_short_path_searches() {
        let q = Queries::new();
        assert!((0..6).all(|_| q.ask(&WAY).is_some()));
        assert_eq!(made(&q, Duration::ZERO), (0, PATHS_PER_UPDATE));
        assert_eq!(made(&q, Duration::ZERO), (0, 6 - PATHS_PER_UPDATE), "the rest at the next");
        assert_eq!(q.waiting(), 0);
    }

    /// Long paths asked first keep no closest point waiting (one not made in time reads as no navmesh there), and many
    /// points keep no path waiting; neither kind goes over its own count.
    #[test]
    fn paths_and_points_do_not_keep_each_other_waiting() {
        let q = Queries::new();
        let paths: Vec<_> = (0..4).map(|_| q.ask(&WAY).unwrap()).collect();
        let point = q.ask(&ASK).unwrap();
        assert_eq!(made(&q, PATHS_TIME * 10), (1, 1), "the point with the first long path");
        assert_eq!((q.take(point), q.take(paths[0])), (Some(Answer::Nothing), Some(Answer::Nothing)));
        assert!(paths[1..].iter().all(|&i| q.take(i).is_none()), "the other paths wait");

        let q = Queries::new();
        assert!((0..QUERIES_PER_UPDATE + 8).all(|_| q.ask(&ASK).is_some()));
        assert!((0..PATHS_PER_UPDATE + 1).all(|_| q.ask(&WAY).is_some()));
        assert_eq!(made(&q, Duration::ZERO), (QUERIES_PER_UPDATE, PATHS_PER_UPDATE), "each its own count");
        assert_eq!(made(&q, Duration::ZERO), (8, 1));
    }

    #[test]
    fn a_waiting_path_given_up_is_freed_at_once() {
        let q = Queries::new();
        let i = q.ask(&WAY).unwrap();
        q.cancel(i);
        assert_eq!(q.waiting(), 0);
        assert_eq!(made(&q, Duration::ZERO), (0, 0), "not made");
        assert_eq!(q.ask(&ASK), Some(i), "the slot is free");
    }

    /// A made-up navmesh manager whose query finds the floor 1.5 m below a position within 2 m, and records each
    /// request as the game's call would read it.
    fn game(stack: u64, manager: u64) -> std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>> {
        const VAR: u64 = 0x8100_0000;
        fake::reset();
        locations::reset();
        fake::map(stack, 0x2000);
        fake::map(VAR, 0x100);
        fake::write_u64(VAR, manager);
        locations::set(Location::nav_manager, VAR);
        locations::set(Location::nav_closest, 0x8400_0000);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = std::rc::Rc::clone(&seen);
        fake::add_function(0x8400_0000, move |a| {
            assert_eq!(a[0], 0x8800_0000, "the manager");
            assert_eq!(a[3], 0, "no face info asked");
            let req = fake::read(a[1], layout::REQ_SIZE as usize);
            log.borrow_mut().push(req.clone());
            let f = |o: u64| f32::from_le_bytes(req[o as usize..o as usize + 4].try_into().unwrap());
            let (x, y, z, r) =
                (f(layout::REQ_POS), f(layout::REQ_POS + 4), f(layout::REQ_POS + 8), f(layout::REQ_RADIUS));
            if r < 1.5 {
                return CallResult::default();
            }
            for (k, v) in [x, y - 1.5, z].iter().enumerate() {
                fake::write_u32(a[2] + 4 * k as u64, v.to_bits());
            }
            CallResult { x0: 1, ..CallResult::default() }
        });
        seen
    }

    #[test]
    fn the_request_is_built_as_the_games_callers_build_it() {
        const STACK: u64 = 0x8000_0000;
        let seen = game(STACK, 0x8800_0000);
        let mut raw = ctx();
        raw.x[31] = STACK + 0x2000;
        let mut g = GuestCtx::new(&mut raw);
        assert_eq!(closest(&mut g, &ASK), Some(Answer::Point([1.0, 118.5, -3.0])));
        let req = seen.borrow()[0].clone();
        let i32_at = |o: u64| i32::from_le_bytes(req[o as usize..o as usize + 4].try_into().unwrap());
        let u64_at = |o: u64| u64::from_le_bytes(req[o as usize..o as usize + 8].try_into().unwrap());
        let f = |o: u64| f32::from_le_bytes(req[o as usize..o as usize + 4].try_into().unwrap());
        assert_eq!(i32_at(layout::REQ_TYPE), 0, "the map's first character type");
        assert_eq!([f(layout::REQ_POS), f(layout::REQ_POS + 4), f(layout::REQ_POS + 8)], ASK.position);
        assert_eq!(f(layout::REQ_RADIUS), 2.0);
        assert_eq!((u64_at(layout::REQ_FILTER), u64_at(layout::REQ_OBJECT)), (0, 0), "the default filter, no object");
        assert_eq!(&req[layout::REQ_FLAGS as usize..layout::REQ_FLAGS as usize + 2], &[0, 0], "no flags");
        // (below the stack, 16-byte aligned, clear of the caller's frame)
        let at = (STACK + 0x2000 - layout::REQ_SIZE - layout::OUT_SIZE - layout::STACK_GAP) & !0xf;
        assert_eq!(fake::read(at + layout::REQ_RADIUS, 4), 2.0f32.to_le_bytes());
    }

    #[test]
    fn nothing_near_no_manager_and_a_bad_ask_answer_without_a_point() {
        const STACK: u64 = 0x8000_0000;
        let seen = game(STACK, 0x8800_0000);
        let mut raw = ctx();
        raw.x[31] = STACK + 0x2000;
        let mut g = GuestCtx::new(&mut raw);
        // (too small a radius for the made-up floor: none found)
        assert_eq!(closest(&mut g, &Ask { radius: 1.0, ..ASK }), Some(Answer::Nothing));
        // (a position or radius that is no number: not asked of the game)
        let n = seen.borrow().len();
        assert_eq!(closest(&mut g, &Ask { position: [f32::NAN, 0.0, 0.0], ..ASK }), Some(Answer::Nothing));
        assert_eq!(closest(&mut g, &Ask { radius: 0.0, ..ASK }), Some(Answer::Nothing));
        assert_eq!(seen.borrow().len(), n, "not asked of the game");
        // (no manager now: the title screen, a load)
        fake::write_u64(0x8100_0000, 0);
        assert_eq!(closest(&mut g, &ASK), Some(Answer::NoNavMesh));
        assert_eq!(seen.borrow().len(), n, "not asked of the game");
    }

    #[test]
    fn the_test_navmesh_answers_a_path_through_the_areas_that_meet() {
        let room = TestArea { min: [0.0, 0.0], max: [10.0, 10.0], y: 1.0 };
        let hall = TestArea { min: [10.0, 4.0], max: [30.0, 6.0], y: 1.0 };
        let far = TestArea { min: [50.0, 0.0], max: [60.0, 10.0], y: 1.0 };
        let areas = [room, hall, far];
        // (one area: straight)
        assert_eq!(
            test_path(&areas, [1.0, 1.0, 1.0], [9.0, 1.0, 9.0], 2.0),
            Answer::Path { points: vec![[1.0, 1.0, 1.0], [9.0, 1.0, 9.0]], complete: true }
        );
        // (the room to the hall's end: by the middle of the edge they share)
        assert_eq!(
            test_path(&areas, [2.0, 1.0, 2.0], [29.0, 1.0, 5.0], 2.0),
            Answer::Path { points: vec![[2.0, 1.0, 2.0], [10.0, 1.0, 5.0], [29.0, 1.0, 5.0]], complete: true }
        );
        // (no way to the far room, an end off the navmesh)
        assert_eq!(test_path(&areas, [2.0, 1.0, 2.0], [55.0, 1.0, 5.0], 2.0), Answer::Nothing);
        assert_eq!(test_path(&areas, [2.0, 1.0, 2.0], [40.0, 1.0, 5.0], 2.0), Answer::Nothing);
    }

    /// The fake game cuts a long path as the game's reader does, so a mod's test sees one that ends short.
    #[test]
    fn the_test_navmesh_cuts_a_path_at_its_most_points() {
        // (rooms of 1 m in a row: a path through all of them has their doors and its two ends)
        let row = |n: usize| -> Vec<TestArea> {
            (0..n).map(|i| TestArea { min: [i as f32, 0.0], max: [i as f32 + 1.0, 1.0], y: 0.0 }).collect()
        };
        let through = |n: usize| test_path(&row(n), [0.5, 0.0, 0.5], [n as f32 - 0.5, 0.0, 0.5], 2.0);
        let Answer::Path { points, complete } = through(PATH_POINTS - 1) else { panic!("a path") };
        assert_eq!((points.len(), complete), (PATH_POINTS, true), "as many as a path answers with");
        let Answer::Path { points, complete } = through(PATH_POINTS) else { panic!("a path") };
        assert_eq!((points.len(), complete), (PATH_POINTS, false), "one more: cut there");
    }

    #[test]
    fn a_path_is_complete_when_it_ends_at_the_goal() {
        assert_eq!(path_answer(vec![], false, true, [0.0; 3], 1.0), Answer::Nothing);
        let near = path_answer(vec![[0.0; 3], [5.0, 0.0, 0.5]], false, true, [5.0, 0.0, 0.0], 1.0);
        assert_eq!(near, Answer::Path { points: vec![[0.0; 3], [5.0, 0.0, 0.5]], complete: true });
        let short = path_answer(vec![[0.0; 3], [3.0, 0.0, 0.0]], false, true, [5.0, 0.0, 0.0], 1.0);
        assert!(matches!(short, Answer::Path { complete: false, .. }), "ends 2 m short");
        let cut = path_answer(vec![[0.0; 3], [5.0, 0.0, 0.0]], true, true, [5.0, 0.0, 0.0], 1.0);
        assert!(matches!(cut, Answer::Path { complete: false, .. }), "cut at the most points");
        // (near the goal, but the search did not reach it: beyond a wall within the radius)
        let beyond = path_answer(vec![[0.0; 3], [5.0, 0.0, 0.5]], false, false, [5.0, 0.0, 0.0], 1.0);
        assert!(matches!(beyond, Answer::Path { complete: false, .. }), "the search's status not found");
    }

    fn read_u64(at: u64) -> u64 {
        u64::from_le_bytes(fake::read(at, 8).try_into().unwrap())
    }

    fn read_u32(at: u64) -> u32 {
        u32::from_le_bytes(fake::read(at, 4).try_into().unwrap())
    }

    /// A made-up game for the path search: its constructors, allocator and release as functions, and a search that
    /// records the input it is given and answers three points; the record of what it saw.
    fn path_game(stack: u64) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
        const VAR: u64 = 0x8100_0000;
        const MGR: u64 = 0x8800_0000;
        const WORLD: u64 = 0x8810_0000;
        const COLL: u64 = 0x8820_0000;
        const HEAP: u64 = 0x8900_0000;
        const TABLE: u64 = 0x8a00_0000;
        fake::reset();
        locations::reset();
        // (the path search's fields, as the core's table gives them for the build it was read on)
        locations::set_fields(crate::layout::queries::BUILD);
        let l = layout::Path::of_build().expect("the table's nav rows");
        fake::map(stack, 0x4000);
        for (at, size) in [(VAR, 0x100), (MGR, 0x100), (WORLD, 0x200), (HEAP, 0x1000), (TABLE, 0x100)] {
            fake::map(at, size);
        }
        fake::write_u64(VAR, MGR);
        fake::write_u64(VAR + 8, TABLE);
        fake::write_u64(MGR, WORLD);
        fake::write_u64(WORLD + l.world_collection, COLL);
        fake::write_u64(TABLE, 0x8400_0100);
        locations::set(Location::nav_manager, VAR);
        locations::set(Location::nav_allocator, VAR + 8);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let fns: [(Location, u64); 4] = [
            (Location::nav_pathInput, 0x8400_0200),
            (Location::nav_pathOutput, 0x8400_0300),
            (Location::nav_findPath, 0x8400_0400),
            (Location::nav_release, 0x8400_0500),
        ];
        for (l, at) in fns {
            locations::set(l, at);
        }
        // (the closest point: the ground at 0, below or above)
        locations::set(Location::nav_closest, 0x8400_0600);
        let log = std::rc::Rc::clone(&seen);
        fake::add_function(0x8400_0600, move |a| {
            let f = |o: u64| f32::from_bits(read_u32(a[1] + o));
            let (x, y, z) = (f(layout::REQ_POS), f(layout::REQ_POS + 4), f(layout::REQ_POS + 8));
            log.borrow_mut().push(format!("closest to {x},{y},{z} within {}", f(layout::REQ_RADIUS)));
            for (k, v) in [x, 0.0, z].iter().enumerate() {
                fake::write_u32(a[2] + 4 * k as u64, v.to_bits());
            }
            CallResult { x0: u64::from(y.abs() <= f(layout::REQ_RADIUS)), ..CallResult::default() }
        });
        let log = std::rc::Rc::clone(&seen);
        fake::add_function(0x8400_0100, move |a| {
            log.borrow_mut().push(format!("alloc {:#x}", read_u64(a[1])));
            CallResult { x0: HEAP, ..CallResult::default() }
        });
        // (the input's constructor: its limit as the game's sets it, its start's up left zero and a stale flag)
        fake::add_function(0x8400_0200, move |a| {
            fake::write_u32(a[0] + l.input_iterations, 100_000);
            fake::write_u32(a[0] + l.input_start + l.point_flag, 1);
            CallResult::default()
        });
        let log = std::rc::Rc::clone(&seen);
        fake::add_function(0x8400_0300, move |a| {
            log.borrow_mut().push(format!("output {:#x}", a[0]));
            CallResult::default()
        });
        let log = std::rc::Rc::clone(&seen);
        fake::add_function(0x8400_0400, move |a| {
            assert_eq!(a[0], COLL, "the world's streaming collection");
            let (input, out) = (a[1], a[2]);
            let f = |at: u64| f32::from_bits(read_u32(at));
            let start = input + l.input_start;
            let goals = read_u64(input + l.input_goals);
            log.borrow_mut().push(format!(
                "find from {},{},{} key {:#x} to {},{},{} key {:#x} up {} {} flags {} {} goals {} cap {:#x} search {} {} iterations {}",
                f(start), f(start + 4), f(start + 8), read_u64(start + l.point_key),
                f(goals), f(goals + 4), f(goals + 8), read_u64(goals + l.point_key),
                f(start + l.point_up + 4), f(goals + l.point_up + 4),
                read_u32(start + l.point_flag) & 0xff, read_u32(goals + l.point_flag) & 0xff,
                read_u32(input + l.input_goals + 8), read_u32(input + l.input_goals + 12),
                f(input + l.input_search), f(input + l.input_search + 4),
                read_u32(input + l.input_iterations),
            ));
            // (three points, in the output's array, the game's stride)
            let data = HEAP + 0x200;
            for (i, p) in [[1.0f32, 0.0, 1.0], [4.0, 0.0, 1.0], [4.0, 0.0, 8.0]].iter().enumerate() {
                for (k, v) in p.iter().enumerate() {
                    fake::write_u32(data + l.path_point * i as u64 + 4 * k as u64, v.to_bits());
                }
            }
            fake::write_u64(out + l.output_path, data);
            fake::write_u32(out + l.output_path + 8, 3);
            // (the status: found)
            fake::write_u32(out + l.output_results + 12, 1);
            CallResult::default()
        });
        let log = std::rc::Rc::clone(&seen);
        fake::add_function(0x8400_0500, move |a| {
            log.borrow_mut().push(format!("release {:#x}", a[0]));
            CallResult::default()
        });
        seen
    }

    #[test]
    fn a_path_is_searched_as_the_games_requests_search_and_its_output_released() {
        const STACK: u64 = 0x8000_0000;
        let seen = path_game(STACK);
        let mut raw = ctx();
        raw.x[31] = STACK + 0x4000;
        let mut g = GuestCtx::new(&mut raw);
        let ask = Ask { position: [1.0, 0.2, 1.0], radius: 1.5, to: Some([4.0, 0.0, 8.5]) };
        assert_eq!(
            path(&mut g, &ask),
            Some(Answer::Path { points: vec![[1.0, 0.0, 1.0], [4.0, 0.0, 1.0], [4.0, 0.0, 8.0]], complete: true })
        );
        assert_eq!(
            *seen.borrow(),
            [
                "closest to 1,0.2,1 within 1.5".to_owned(),
                "closest to 4,0,8.5 within 1.5".to_owned(),
                "alloc 0x90".to_owned(),
                "output 0x89000000".to_owned(),
                "find from 1,0,1 key 0xffffffffffffffff to 4,0,8.5 key 0xffffffffffffffff up 1 1 flags 0 0 goals 1 cap 0x80000001 \
                 search 1.5 1.5 iterations 10000"
                    .to_owned(),
                "release 0x89000000".to_owned(),
            ]
        );
        // (an end off the navmesh: nothing searched)
        seen.borrow_mut().clear();
        assert_eq!(path(&mut g, &Ask { to: Some([4.0, 9.0, 8.5]), ..ask }), Some(Answer::Nothing));
        assert!(seen.borrow().iter().all(|s| s.starts_with("closest")), "{:?}", seen.borrow());
        // (no manager: the title screen, a load)
        fake::write_u64(0x8100_0000, 0);
        assert_eq!(path(&mut g, &ask), Some(Answer::NoNavMesh));
    }

    #[test]
    fn the_feature_needs_the_call_the_manager_and_the_site() {
        fake::reset();
        locations::reset();
        assert_eq!(features(), 0);
        fake::add_function(0x8400_0000, |_| CallResult::default());
        locations::set(Location::nav_closest, 0x8400_0000);
        locations::set(Location::nav_manager, 0x8100_0000);
        assert_eq!(features() & CLOSEST != 0, SiteId::by_name(SITE).is_some());
    }

    /// The path search is each of its rows: its functions, its allocator and its structs' fields. A build with no
    /// entry for one has none (the closest point still answers); with every one, it has it.
    #[test]
    fn the_path_needs_every_row_its_fields_too() {
        fake::reset();
        locations::reset();
        for (at, l) in [
            (0x8400_0000, Location::nav_closest),
            (0x8400_0200, Location::nav_pathInput),
            (0x8400_0300, Location::nav_pathOutput),
            (0x8400_0400, Location::nav_findPath),
            (0x8400_0500, Location::nav_release),
        ] {
            fake::add_function(at, |_| CallResult::default());
            locations::set(l, at);
        }
        locations::set(Location::nav_manager, 0x8100_0000);
        locations::set(Location::nav_allocator, 0x8100_0008);
        if SiteId::by_name(SITE).is_none() {
            return;
        }
        assert_eq!(features(), CLOSEST, "no field rows: no path");
        assert_eq!(layout::Path::of_build().unwrap_err().len(), layout::PATH_ROWS.len());
        locations::set_fields(crate::layout::queries::BUILD);
        assert_eq!(features(), CLOSEST | PATH);
        // (rows that overlap are no layout either)
        locations::set(Location::nav_inputGoals, 0x24);
        assert_eq!(features(), CLOSEST);
    }
}
