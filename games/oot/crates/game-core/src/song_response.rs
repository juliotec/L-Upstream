//! A field response is selected at the game's own request, before audio submission.
//! No handler replaces an answer, advances the event, or completes a wait.

mod catalog;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use game_sites::{Handler, MainThread, SiteId, SubFlags, SubHandle, chain};
use site_table::{Arg, ArgType};

use crate::actors::ActorRef;
use crate::locations::Location;
use crate::state::Mode;
use crate::{lock, video};

/// A standard field song, in the schema's Song order, excluding the custom entry.
#[must_use]
pub const fn standard(song: u8) -> bool {
    song < crate::ocarina::SONGS - 1
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Point {
    Accepted,
    WaitResult,
    Query,
    Caller,
    Setup,
    Activated,
    Manager,
    Acknowledged,
    Release,
    Withdraw,
}
use Point::*;

// The query's conversion loses its owner. Verify it and the exact wait result before
// sharing the existing recognition site. A caller can acknowledge without setup, and
// setup can bypass activation. The manager is the last point before submission.
const POINTS: &[(Point, &str)] = &[
    (Accepted, "ocarina.responseAccepted"),
    (WaitResult, "ocarina.responseWaitResult"),
    (Query, "ocarina.responseQuery"),
    (Caller, "ocarina.responseCaller"),
    (Setup, "ocarina.responseSetup"),
    (Activated, "ocarina.responseActivated"),
    (Manager, "ocarina.responseManager"),
    (Acknowledged, "ocarina.responseAcknowledged"),
    (Release, "ocarina.responseRelease"),
    (Withdraw, "ocarina.responseWithdraw"),
];

const SHARED: &[&str] = &[
    "ocarina.waitStart",
    "ocarina.waitTick",
    "ocarina.waitMode",
    "ocarina.waitContext",
    "ocarina.waitOwner",
    "ocarina.waitDone",
    "ocarina.waitReset",
    "ocarina.melody",
    "player.update",
];

struct Site {
    id: SiteId,
    point: Point,
    first: usize,
    second: Option<usize>,
}

fn site(point: Point, name: &str) -> Option<Site> {
    let id = SiteId::by_name(name)?;
    let form = id.form()?;
    if id.is_outcome() || form.reads_answer() {
        return None;
    }
    let mut args = form.args.split_whitespace();
    let mut param = |kind| {
        let a = Arg::parse(args.next()?).ok()?;
        (a.ty == kind).then_some(usize::from(a.reg))
    };
    let first = param(ArgType::Ptr)?;
    let second = match point {
        Accepted | WaitResult | Query | Activated => Some(param(ArgType::U32)?),
        Manager => Some(param(ArgType::Ptr)?),
        _ => None,
    };
    args.next().is_none().then_some(Site { id, point, first, second })
}

fn sources(placed: impl Fn(&str) -> bool, owns: impl Fn(SiteId) -> bool) -> bool {
    SHARED.iter().all(|n| placed(n) && SiteId::by_name(n).is_some_and(&owns))
        && POINTS.iter().all(|&(p, n)| placed(n) && site(p, n).is_some())
}

/// A version report has placements, but no running engine to own the shared sites.
#[must_use]
pub fn placed() -> bool {
    sources(game_sites::placed, |id| host_sys::FAKE || chain::owner_is_engine(id))
        && crate::pause::features() & crate::pause::feature::READ != 0
        && [Location::flags_manager, Location::pause_manager, Location::actors_vtable, Location::state_eventMgr]
            .iter()
            .all(|l| l.addr() != 0)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Waiting,
    Written(u32),
    Consumed(u32),
    Queried,
    Recognised,
    Calling,
    Preparing,
    Ready,
    Submitted,
    Active,
}

#[derive(Default)]
struct Attempt {
    phase: Phase,
    input: u32,
    wait: u32,
    kind: i32,
    eligible: u16,
    owner: u64,
    result: u32,
    caller: u64,
    thread: Option<ThreadId>,
    song: u8,
    held: bool,
    resume_since: Option<i64>,
    ended: bool,
}

impl Attempt {
    fn start(input: u32, kind: i32, eligible: u16, wait: u32) -> Self {
        if input == 0 || wait == 0 || !matches!(kind, 1 | 3) || eligible == 0 {
            return Self::default();
        }
        Self { phase: Phase::Waiting, input, wait, kind, eligible, ..Self::default() }
    }

    fn keep(&mut self, mask: u16) -> bool {
        self.eligible &= mask;
        self.eligible != 0
            && (self.phase == Phase::Waiting || !self.held)
            && (matches!(
                self.phase,
                Phase::Idle | Phase::Waiting | Phase::Written(_) | Phase::Consumed(_) | Phase::Queried
            ) || self.eligible & (1 << self.song) != 0)
    }

    fn recognised(&mut self, input: u32, song: u8, buttons: bool) -> bool {
        if self.phase != Phase::Queried
            || self.input != input
            || self.held
            || !buttons
            || !standard(song)
            || self.eligible & (1 << song) == 0
        {
            return false;
        }
        self.song = song;
        self.phase = Phase::Recognised;
        true
    }

    // Only the synchronous setup call must stay on one worker. Updates and
    // release can run on a different worker.
    fn observe(&mut self, point: Point, a: u64, b: u64) -> bool {
        use Phase::*;
        let worker = std::thread::current().id();
        let same = self.thread == Some(worker);
        let owner = a != 0 && a == self.owner;
        if self.held {
            // The first poll after the song list can precede the frame that
            // revalidates the wait. Ignore it without taking an owner or result.
            // Every other callback still cancels the suspended attempt.
            return self.phase == Waiting && !self.ended && point == WaitResult;
        }
        self.phase = match (self.phase, point) {
            (Waiting, Accepted) if a != 0 => {
                self.owner = a;
                Written(b as u32)
            }
            (Waiting, WaitResult) => Waiting,
            (Written(value) | Consumed(value), WaitResult) if owner && b == u64::from(value) => Consumed(value),
            (Consumed(value), Query) if owner && b == u64::from(value) => {
                self.result = value;
                Queried
            }
            // The game can recheck the accepted result after recognition.
            // Keep the current phase without reopening or submitting anything.
            (Recognised | Calling | Preparing | Ready | Submitted | Active, Query)
                if owner && b == u64::from(self.result) =>
            {
                self.phase
            }
            (Recognised, Caller) if a != 0 => {
                self.thread = Some(worker);
                self.caller = a;
                Calling
            }
            (Calling, Setup) if same && owner => Preparing,
            (Preparing, Activated) if same && owner && b == u64::from(crate::layout::songs::RESPONSE_ACTIVE) => Ready,
            (Ready, Manager) if same && owner && b != 0 => Submitted,
            (Submitted, Acknowledged) if same && a == self.caller => Active,
            // Both native retirement paths invalidate an unbound request. An
            // unrelated setup must never acquire a pending selection either.
            _ => return false,
        };
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Context {
    save: u32,
    map: String,
    player: ActorRef,
    child: bool,
    event: bool,
    movie: bool,
    mode: Mode,
}

impl Context {
    fn read(save: u32, previous: Option<ActorRef>) -> Option<(Self, bool)> {
        use crate::pause::PauseType as P;
        let bits = crate::pause::types()?;
        let menu = bits & (P::PreGame.bit() | P::Game.bit() | P::PostGame.bit()) != 0;
        let deny = P::Debug.bit()
            | P::GameOver.bit()
            | P::Loading.bit()
            | P::SystemWhileLoading.bit()
            | P::Warp.bit()
            | P::SceneTransition.bit()
            | P::EventBancChange.bit()
            | P::SceneBeginning.bit();
        let state = crate::state::read()?;
        if bits & deny != 0
            || state.loading != Some(false)
            || !(matches!(state.mode, Mode::Play | Mode::Movie) || (menu && state.mode == Mode::Paused))
        {
            return None;
        }
        let player = crate::player::continuing_actor(previous)?;
        Some((
            Self {
                save,
                map: state.map?,
                player,
                child: state.child?,
                event: state.event?,
                movie: video::movie_playing(),
                mode: state.mode,
            },
            menu,
        ))
    }

    fn current_player(&self) -> bool {
        crate::player::continuing_actor(Some(self.player)).is_some()
    }

    fn same(&self, other: &Self) -> bool {
        self.save == other.save && self.map == other.map && self.player == other.player && self.child == other.child
    }
}

#[derive(Default)]
struct Watch {
    epoch: u64,
    sites: Vec<SubHandle>,
    mask: u16,
    attempt: Attempt,
    context: Option<Context>,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);

impl Watch {
    fn clear(&mut self) {
        if matches!(self.attempt.phase, Phase::Submitted | Phase::Active) {
            host_sys::audio_window::close();
        }
        self.attempt = Attempt::default();
        self.context = None;
    }

    fn end_wait(&mut self) {
        self.attempt.ended = true;
        if self.attempt.held {
            self.clear();
        }
    }

    fn update(&mut self, now: Context, menu: bool, poll: impl FnOnce() -> (Option<u32>, i32, i64)) {
        if self.context.as_ref().is_some_and(|c| !c.same(&now)) {
            return self.clear();
        }
        let a = &mut self.attempt;
        if !menu && !a.held {
            self.context = Some(now);
            return;
        }
        let (live, kind, time) = poll();
        let same = self.context.as_ref().is_some_and(|c| {
            c.event == now.event && c.movie == now.movie && (c.mode == now.mode || (menu && now.mode == Mode::Paused))
        });
        if !same || a.phase != Phase::Waiting || a.ended || a.kind != kind || live.is_some_and(|id| id != a.wait) {
            return self.clear();
        }
        // While the list is open the input poll may expire. After closing,
        // allow the same action to tick again only within its native stale
        // interval. Elapsed time can only cancel, never establish a resume.
        if a.resume_since.is_some_and(|start| !(0..=video::NOTE_STALE_NS).contains(&time.saturating_sub(start))) {
            return self.clear();
        }
        a.held = menu || live.is_none();
        if !menu {
            a.resume_since = a.held.then_some(a.resume_since.unwrap_or(time));
        }
    }

    fn set(&mut self, mask: u16) {
        self.mask = mask;
        if !self.attempt.keep(mask) {
            self.clear();
        }
        if mask == 0 {
            ENABLED.store(false, Ordering::Release);
            for handle in self.sites.drain(..) {
                chain::unsubscribe(handle);
            }
        }
    }

    fn accepts(&self, epoch: u64) -> bool {
        self.mask != 0 && self.epoch == epoch && self.attempt.phase != Phase::Idle
    }

    fn attach(&mut self) -> Option<()> {
        self.epoch = self.epoch.checked_add(1)?;
        let epoch = self.epoch;
        for &(point, name) in POINTS {
            let plan = site(point, name)?;
            let id = plan.id;
            let handler = Handler::Shared(Arc::new(move |cx| {
                let mut guard = lock(&WATCH);
                if let Some(w) = guard.as_mut().filter(|w| w.accepts(epoch)) {
                    let g = cx.guest();
                    let b = plan.second.map_or(0, |r| if plan.point == Manager { g.x(r) } else { u64::from(g.w(r)) });
                    if !w.attempt.observe(plan.point, g.x(plan.first), b)
                        || (plan.point == Manager
                            && (!w.context.as_ref().is_some_and(Context::current_player)
                                || !catalog::open(w.attempt.song)))
                    {
                        w.clear();
                    }
                }
                0
            }));
            self.sites.push(
                chain::subscribe(id, chain::order::SERVICE, "rules.songResponse", SubFlags::default(), handler).ok()?,
            );
        }
        Some(())
    }
}

/// Publish the union at frame end. An existing attempt can only lose songs.
pub fn publish(main: &MainThread, mask: u16, names: &[&'static str]) -> bool {
    if host_sys::FAKE {
        return true;
    }
    if mask != 0 {
        if !placed() || !host_sys::romfs::ready() {
            retain(main, 0);
            return false;
        }
        catalog::prepare(mask, names);
    }
    let mut guard = lock(&WATCH);
    let watch = guard.get_or_insert_with(Watch::default);
    if mask != 0 && watch.sites.is_empty() && watch.attach().is_none() {
        watch.set(0);
        return false;
    }
    watch.set(mask);
    ENABLED.store(mask != 0, Ordering::Release);
    true
}

/// Before permission callbacks, take away songs whose last rule was withdrawn.
pub fn retain(_main: &MainThread, mask: u16) {
    if ENABLED.load(Ordering::Acquire)
        && let Some(w) = lock(&WATCH).as_mut()
    {
        w.set(w.mask & mask);
    }
}

/// Freeze only a pre-recognition field wait across the actual song-list menu.
/// A new wait, player, save, map, or unsupported context retires the attempt.
pub fn frame(_main: &MainThread, save: u32) {
    if !ENABLED.load(Ordering::Acquire) {
        return;
    }
    let mut guard = lock(&WATCH);
    let Some(w) = guard.as_mut().filter(|w| w.attempt.phase != Phase::Idle) else { return };
    let Some((now, menu)) = Context::read(save, w.context.as_ref().map(|c| c.player)) else { return w.clear() };
    w.update(now, menu, || (video::note_wait_now(), video::note_kind(), host_sys::time::now_ns()));
}

pub(crate) fn begin(publish: impl FnOnce() -> u32) {
    if !ENABLED.load(Ordering::Acquire) {
        publish();
        return;
    }
    let mut guard = lock(&WATCH);
    let input = publish();
    if let Some(w) = guard.as_mut() {
        w.clear();
        w.attempt = Attempt::start(input, video::note_kind(), w.mask, video::note_wait_now().unwrap_or(0));
    }
}

pub(crate) fn wait_ended() {
    if ENABLED.load(Ordering::Acquire)
        && let Some(w) = lock(&WATCH).as_mut()
    {
        w.end_wait();
    }
}

pub(crate) fn recognised(input: u32, song: u8, buttons: impl FnOnce() -> bool) {
    if ENABLED.load(Ordering::Acquire)
        && let Some(w) = lock(&WATCH).as_mut()
        && !w.attempt.recognised(input, song, buttons())
    {
        w.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Phase::*;

    #[test]
    fn registration_requires_all_sites_and_cannot_reuse_a_retired_chain() {
        assert!(sources(|_| true, |_| true));
        for absent in SHARED.iter().copied().chain(POINTS.iter().map(|&(_, n)| n)) {
            assert!(!sources(|n| n != absent, |_| true), "{absent}");
        }
        for &replaced in SHARED {
            assert!(!sources(|_| true, |id| id.name() != replaced), "{replaced}");
        }
        let mut w = Watch::default();
        assert!(!w.accepts(0));
        w.attach().unwrap();
        w.set(1);
        let epoch = w.epoch;
        assert!(!w.accepts(epoch));
        w.attempt = Attempt::start(1, 1, 1, 7);
        assert!(w.accepts(epoch));
        w.set(0);
        assert!(!w.accepts(epoch));
        assert!(w.sites.is_empty());
        assert_eq!(w.attempt.phase, Idle);
        w.attach().unwrap();
        w.set(1);
        w.attempt = Attempt::start(2, 1, 1, 7);
        assert!(w.accepts(w.epoch));
        assert!(!w.accepts(epoch));
        w.set(0);
    }

    fn queried() -> Attempt {
        let mut a = Attempt::start(1, 1, 0xfff, 7);
        assert!(a.observe(Accepted, 8, 2));
        assert!(a.observe(WaitResult, 8, 2));
        assert!(a.observe(Query, 8, 2));
        a
    }

    #[test]
    fn repeat_queries_preserve_only_the_recognised_owner_and_never_resubmit() {
        let mut a = queried();
        assert!(!a.observe(Query, 8, 2), "the first result still needs recognition");
        assert!(a.recognised(1, 5, true));
        for (phase, next, caller, value) in [
            (Recognised, Caller, 7, 0),
            (Calling, Setup, 8, 0),
            (Preparing, Activated, 8, u64::from(crate::layout::songs::RESPONSE_ACTIVE)),
            (Ready, Manager, 8, 9),
            (Submitted, Acknowledged, 7, 0),
            (Active, Release, 8, 0),
        ] {
            assert_eq!(a.phase, phase);
            assert!(!a.observe(Query, 9, 2), "an unrelated owner never qualifies");
            assert!(!a.observe(Query, 8, 3), "the owner cannot change its answer");
            assert!(a.observe(Query, 8, 2), "native recheck after recognition");
            assert_eq!(a.phase, phase);
            assert_eq!(a.song, 5);
            assert!(!a.recognised(1, 6, true), "a recheck cannot select another song");
            assert_eq!(a.observe(next, caller, value), next != Release);
        }
        assert!(!a.observe(Manager, 8, 9), "the request is one-shot");
        assert!(!Attempt::default().observe(Query, 8, 2));
    }

    fn submitted(song: u8) -> Attempt {
        let mut a = queried();
        assert!(a.recognised(1, song, true));
        assert!(a.observe(Caller, 7, 0));
        assert!(a.observe(Setup, 8, 0));
        assert!(a.observe(Activated, 8, u64::from(crate::layout::songs::RESPONSE_ACTIVE)));
        assert!(a.observe(Manager, 8, 9));
        assert_eq!(a.phase, Submitted);
        a
    }

    #[test]
    fn only_a_selected_field_attempt_reaches_the_request() {
        for kind in [0, 2, 7, 9, 10, 11, 13] {
            assert_eq!(Attempt::start(1, kind, 1, 7).phase, Idle);
        }
        assert_eq!(Attempt::start(1, 1, 0, 7).phase, Idle);
        assert_eq!(Attempt::start(0, 3, 1, 7).phase, Idle);
        assert!(!queried().recognised(2, 0, true));
        assert!(!queried().recognised(1, 0, false));
        assert!(!queried().recognised(1, 12, true));
        for song in 0..12 {
            let mut a = submitted(song);
            assert!(a.observe(Acknowledged, 7, 0));
            assert_eq!(a.phase, Active);
            assert!(!a.observe(Release, 8, 0));
            assert!(!a.observe(Withdraw, 8, 0));
        }
    }

    #[test]
    fn a_different_owner_or_incomplete_setup_never_qualifies() {
        let mut a = Attempt::start(1, 3, 1, 7);
        assert!(a.observe(Accepted, 8, 2));
        assert!(!a.observe(WaitResult, 9, 2));
        assert!(!a.observe(WaitResult, 8, 1));
        let mut a = queried();
        assert!(a.recognised(1, 2, true));
        assert!(a.observe(Caller, 7, 0));
        assert!(!a.observe(Setup, 9, 0));
        assert!(a.observe(Setup, 8, 0));
        assert!(!a.observe(Manager, 8, 9));
        assert!(!submitted(6).observe(Acknowledged, 8, 0));
        assert!(!submitted(6).observe(Manager, 8, 9));
    }

    #[test]
    fn an_existing_attempt_cannot_gain_a_late_or_restored_song() {
        let mut a = queried();
        assert!(a.keep(1));
        assert!(a.keep(3));
        assert!(!a.recognised(1, 1, true));
        assert!(!submitted(6).keep(1));
        let mut w = Watch { mask: 1, attempt: Attempt::start(3, 3, 1, 7), ..Watch::default() };
        w.set(2);
        w.set(3);
        assert_eq!(w.attempt.phase, Idle);
        assert!(w.context.is_none());
        assert_eq!(Attempt::start(4, 3, w.mask, 7).phase, Waiting);
    }

    fn field() -> Context {
        Context {
            save: 1,
            map: "map".into(),
            player: ActorRef { address: 1, serial: 3 },
            child: false,
            event: true,
            movie: false,
            mode: Mode::Movie,
        }
    }

    fn at_list() -> Watch {
        let mut w = Watch { mask: 1, attempt: Attempt::start(1, 1, 1, 7), ..Watch::default() };
        w.update(field(), false, || unreachable!());
        assert!(w.attempt.observe(WaitResult, 7, 0));
        w.update(Context { mode: Mode::Paused, ..field() }, true, || (None, 1, 0));
        assert!(w.attempt.held);
        w
    }

    #[test]
    fn song_list_poll_before_resume_preserves_only_the_pending_wait() {
        let mut w = at_list();
        assert!(w.attempt.observe(WaitResult, 7, 0), "poll must not clear the held wait");
        w.update(field(), false, || (None, 1, 10));
        assert!(w.attempt.observe(WaitResult, 7, 2));
        assert_eq!(w.attempt.phase, Waiting);
        assert_eq!(w.attempt.owner, 0);
        assert!(w.attempt.held);
        assert!(!w.attempt.recognised(1, 0, true));
        w.update(field(), false, || (Some(7), 1, 20));
        let a = &mut w.attempt;
        assert!(!a.held);
        assert!(a.observe(Accepted, 8, 3));
        assert!(a.observe(WaitResult, 8, 3));
        assert!(a.observe(Query, 8, 3));
        assert!(a.recognised(1, 0, true));
        assert!(a.observe(Caller, 7, 0));
        assert!(a.observe(Setup, 8, 0));
        assert!(a.observe(Activated, 8, u64::from(crate::layout::songs::RESPONSE_ACTIVE)));
        assert!(a.observe(Manager, 8, 9));
        assert_eq!(a.phase, Submitted);
    }

    #[test]
    fn song_list_poll_does_not_restore_a_cancelled_or_withdrawn_attempt() {
        let mut w = at_list();
        for stop in [Accepted, Query, Caller, Release, Withdraw] {
            assert!(!w.attempt.observe(stop, 8, 2));
        }
        w.end_wait();
        assert_eq!(w.attempt.phase, Idle);
        assert!(!w.attempt.observe(WaitResult, 8, 2));
        let mut w = at_list();
        w.set(2);
        w.set(3);
        assert_eq!(w.attempt.phase, Idle);
        assert!(!w.attempt.observe(WaitResult, 8, 2));
        assert!(!w.attempt.recognised(1, 0, true));

        for live in [None, Some(7)] {
            let mut w = at_list();
            let closed = video::NOTE_STALE_NS * 2;
            w.update(field(), false, || (None, 1, closed));
            assert!(w.attempt.held, "time spent in the menu does not count");
            w.update(field(), false, || (live, 1, closed + video::NOTE_STALE_NS + 1));
            assert_eq!(w.attempt.phase, Idle, "never resume an expired wait");
        }
    }

    #[test]
    fn a_song_list_holds_only_a_live_wait_in_the_same_context() {
        let mut w = at_list();
        w.update(field(), false, || (Some(8), 1, 1));
        assert_eq!(w.attempt.phase, Idle, "different wait");
        let mut w = at_list();
        w.update(field(), false, || (Some(7), 3, 1));
        assert_eq!(w.attempt.phase, Idle, "different kind");
        for changed in [
            Context { save: 2, ..field() },
            Context { map: "other".into(), ..field() },
            Context { player: ActorRef { address: 1, serial: 4 }, ..field() },
            Context { player: ActorRef { address: 2, serial: 3 }, ..field() },
            Context { child: true, ..field() },
            Context { event: false, ..field() },
            Context { movie: true, ..field() },
            Context { mode: Mode::Play, ..field() },
        ] {
            let mut w = at_list();
            w.update(changed, false, || (Some(7), 1, 1));
            assert_eq!(w.attempt.phase, Idle);
        }
        let mut w = Watch { attempt: Attempt::start(1, 1, 1, 7), context: Some(field()), ..Watch::default() };
        w.end_wait();
        w.update(field(), true, || (Some(7), 1, 1));
        assert_eq!(w.attempt.phase, Idle, "ended before the menu");
        w.attempt = queried();
        w.context = Some(field());
        w.update(field(), true, || (Some(7), 1, 1));
        assert_eq!(w.attempt.phase, Idle, "only before recognition");
    }
}
