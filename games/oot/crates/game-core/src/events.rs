//! Events asked for by name (`game.playEvent`): one of the game's events, or a mod's (an EventSetting row a content
//! patch added), started the way the game's own flows start one (`OneShotEventMemberRequestEventByEventName`): the
//! same event request a teleport sends ([`crate::travel::send_request`]), with the event's name and its starter actor,
//! and no arguments. A minigame's host speaking to Link as a round is won, a scene's talk, an item-get after a puzzle.
//!
//! An ask comes from the API's thread and waits in a short queue; Link's update ([`crate::debug::player_update`], on
//! the game's thread that updates him, where the teleport's request is made) sends one at a time, while no event plays
//! and no map loads. The starter is Link unless the ask names an actor (by its address and serial, checked again when
//! it is sent: one gone by then is refused). The event manager refuses an event at some moments of play and takes the
//! same one a few frames later (seen in the game: right after another event, as a skip prompt shows), so one refused is
//! sent again for a while ([`AGAIN_FOR_NS`]). An event the player skips is marked over for two frames before its end plays,
//! in the dark, some seconds more: one refused in those waits for that end ([`GOES_ON_NS`]). A name the game has no event
//! of is refused at once, unsent ([`known`]).
//! What came of each ask is kept by its [`Ticket`] ([`state`]).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use game_api::EventsGame;
pub use game_api::events::Ticket;
use guest::GuestCtx;
use host_sys::log;

use crate::actors::ActorRef;
use crate::flags::GameData;
use crate::layout::travel as layout;
use crate::locations::Location;
use crate::mem;

/// An event's name, at most this long (the request's buffer holds 80 bytes with its nul).
pub const NAME_MAX: usize = 79;
/// Asks waiting at once (every mod together).
pub const WAITING_MAX: usize = 8;
/// Outcomes kept for their askers.
const DONE_KEPT: usize = 32;

/// Why an asked event was not started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// This build lacks one of the calls the request needs.
    #[error("this game build cannot send an event request")]
    NoRequest,
    /// The starter actor named is gone (removed, being deleted, another actor in its place).
    #[error("its starter actor is gone")]
    StarterGone,
    /// The request's arg could not be built (the name does not fit its buffer).
    #[error("the game's event request could not be built")]
    NotBuilt,
    /// The game has no event of that name ([`known`]).
    #[error("the game has no event of that name")]
    NoEvent,
    /// The game's event manager answered 0 each time, for [`AGAIN_FOR_NS`]: it would not start it now.
    #[error("the game's event manager did not take it (none it starts now)")]
    NotTaken,
}

/// What came of an ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Sent, and the event manager took it: the event starts.
    Started,
    /// Not started, and why.
    Refused(Refusal),
}

/// Where an ask is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Waiting for Link's update in play, out of an event and a load.
    Waiting,
    /// Taken, and what came of it.
    Done(Outcome),
    /// Cancelled, or no such ticket (or its outcome dropped, [`DONE_KEPT`] later).
    Gone,
}

#[derive(Debug, Clone)]
struct Ask {
    ticket: i32,
    name: String,
    starter: Option<ActorRef>,
    /// When the event manager first refused it, and last: sent again until it is taken, or [`AGAIN_FOR_NS`] is over.
    refused: Option<(i64, i64)>,
}

/// How long an event the game took is given to be seen playing before the next ask is sent (the game may mark it a
/// frame or more later: a second sent before then would land on top of it).
pub(crate) const BEGIN_NS: i64 = 500_000_000;
/// How long an ask the event manager refused is sent again, and how far apart.
pub(crate) const AGAIN_FOR_NS: i64 = 2_000_000_000;
pub(crate) const AGAIN_EVERY_NS: i64 = 100_000_000;
/// An event seen playing this soon after an ask was first refused is why it was: the ask waits behind it, as one asked
/// while it plays, and its time to be sent again starts after it. (16 ms in the game, a skipped event going on to its end.)
pub(crate) const GOES_ON_NS: i64 = 100_000_000;

struct Queue {
    next: i32,
    waiting: VecDeque<Ask>,
    /// The ask Link's update took and is sending now (out of `waiting`, its outcome not in `done` yet): still
    /// [`State::Waiting`] to its asker; `true` once cancelled meanwhile (its outcome then dropped).
    sending: Option<(i32, bool)>,
    done: VecDeque<(i32, Outcome)>,
    /// When the game took the last event, until one is seen playing.
    begun_at: Option<i64>,
}

static QUEUE: Mutex<Queue> =
    Mutex::new(Queue { next: 0, waiting: VecDeque::new(), sending: None, done: VecDeque::new(), begun_at: None });
/// Whether an ask waits: Link's every update reads this one word, not the lock.
static ASKED: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, Queue> {
    crate::lock(&QUEUE)
}

/// Whether `name` can be an event's: 1 to [`NAME_MAX`] bytes of ASCII letters, digits and `_` (the game's events and
/// EventSetting rows are named so: `Dm_SY_BancChangeGo`, a mod's `Mbf5939a7_Talk_diver`).
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The most nodes a look for one event goes through (a balanced tree of 2^32 names is at most 64 deep).
const DEEPEST: usize = 64;

/// Whether the game has an event of this name, looked up as its event request does before all else (that request
/// answers the same 0 for no such event as for one it does not start now). `None` when that cannot be told: this build
/// does not name the events' table, or it is empty or cannot be read.
fn known(name: &str) -> Option<bool> {
    let events = mem::read_ptr(mem::read_ptr(Location::events_settings.addr(), 0)?, 0)?;
    if layout::SETTINGS_FILLED.read(events)? == 0 {
        return None;
    }
    let hash = crate::flags::hash(name.as_bytes());
    let mut node = layout::SETTINGS_ROOT.read_ptr(events)?;
    for _ in 0..DEEPEST {
        let next = match hash.cmp(&layout::SETTING_HASH.read(node)?) {
            std::cmp::Ordering::Equal => return Some(true),
            std::cmp::Ordering::Less => layout::SETTING_SMALLER,
            std::cmp::Ordering::Greater => layout::SETTING_GREATER,
        };
        node = match next.read(node)? {
            0 => return Some(false),
            next => next,
        };
    }
    None
}

/// Asks for the event `name`, its starter `starter` (`None`: Link): sent at Link's next update in play, out of an
/// event and a load. `None` for a name that cannot be an event's, or when [`WAITING_MAX`] asks wait already.
pub fn ask(name: &str, starter: Option<ActorRef>) -> Option<Ticket> {
    if !valid_name(name) {
        return None;
    }
    let mut q = lock();
    if q.waiting.len() >= WAITING_MAX {
        return None;
    }
    q.next = q.next.wrapping_add(1).max(1);
    let ticket = q.next;
    q.waiting.push_back(Ask { ticket, name: name.to_owned(), starter, refused: None });
    ASKED.store(true, Ordering::Release);
    Some(Ticket(ticket))
}

/// Where an ask is.
#[must_use]
pub fn state(t: Ticket) -> State {
    let q = lock();
    if let Some((_, o)) = q.done.iter().find(|(d, _)| *d == t.0) {
        return State::Done(*o);
    }
    let sending = q.sending.is_some_and(|(s, cancelled)| s == t.0 && !cancelled);
    if sending || q.waiting.iter().any(|a| a.ticket == t.0) { State::Waiting } else { State::Gone }
}

/// Drops an ask not sent yet (its asker gave up waiting, or stopped), and forgets its outcome.
pub fn cancel(t: Ticket) {
    let mut q = lock();
    q.waiting.retain(|a| a.ticket != t.0);
    q.done.retain(|(d, _)| *d != t.0);
    if let Some((s, cancelled)) = &mut q.sending
        && *s == t.0
    {
        *cancelled = true;
    }
    if q.waiting.is_empty() {
        ASKED.store(false, Ordering::Release);
    }
}

impl EventsGame for crate::Game {
    fn name_max(&self) -> usize {
        NAME_MAX
    }

    fn valid_name(&self, name: &str) -> bool {
        valid_name(name)
    }

    fn ask(&self, name: &str, starter: Option<ActorRef>) -> Option<Ticket> {
        ask(name, starter)
    }

    fn state(&self, ticket: Ticket) -> game_api::events::State {
        use game_api::events::State as Said;
        match state(ticket) {
            State::Waiting => Said::Waiting,
            State::Done(Outcome::Started) => Said::Started,
            State::Done(Outcome::Refused(why)) => Said::Refused(why.to_string()),
            State::Gone => Said::Gone,
        }
    }

    fn cancel(&self, ticket: Ticket) {
        cancel(ticket);
    }
}

/// One test of the queue at a time: it is the process's.
#[cfg(test)]
pub(crate) fn alone_for_tests() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = crate::lock(&ALONE);
    fake_reset();
    alone
}

/// Every ask dropped, waiting or done: the fake game's, at a new game (the queue is the process's, and a test's game
/// must not find the asks the test before left waiting).
pub fn fake_reset() {
    let mut q = lock();
    q.waiting.clear();
    q.sending = None;
    q.done.clear();
    q.begun_at = None;
    ASKED.store(false, Ordering::Release);
}

/// The event request's calls, by which `game.playEvent` is there: none is made, the fake game's Link having no update,
/// and a test settles what was asked ([`finish_waiting`]).
#[cfg(any(test, feature = "fake"))]
pub fn fake_request() {
    for f in [layout::MAKE_ARG, layout::REQUEST, layout::SET_LINK, layout::RELEASE_LINK] {
        host_sys::fake::add_function(f.0, |_| host_sys::call::CallResult::default());
    }
}

/// The asks waiting, oldest first: each its name and its starter (`None`: Link). For the fake game (`events`).
#[must_use]
pub fn waiting() -> Vec<(String, Option<ActorRef>)> {
    lock().waiting.iter().map(|a| (a.name.clone(), a.starter)).collect()
}

/// Every ask waiting taken, with `outcome`, as Link's update would take them one a frame: the fake game's
/// (`playEvents`), whose Link has no update. Answers how many.
pub fn finish_waiting(outcome: Outcome) -> usize {
    let mut q = lock();
    let taken: Vec<i32> = q.waiting.drain(..).map(|a| a.ticket).collect();
    ASKED.store(false, Ordering::Release);
    for t in &taken {
        finish(&mut q, *t, outcome);
    }
    taken.len()
}

/// The oldest ask waiting, taken to be sent: [`State::Waiting`] still until [`settle`] gives its outcome. `None` too
/// while the oldest was refused less than [`AGAIN_EVERY_NS`] before `now`: the others wait behind it, in their order.
fn take_next(now: i64) -> Option<Ask> {
    let mut q = lock();
    if q.waiting.front().and_then(|a| a.refused).is_some_and(|(_, last)| now - last < AGAIN_EVERY_NS) {
        return None;
    }
    let a = q.waiting.pop_front();
    if q.waiting.is_empty() {
        ASKED.store(false, Ordering::Release);
    }
    q.sending = a.as_ref().map(|a| (a.ticket, false));
    a
}

/// The outcome of the ask [`take_next`] took: kept for its asker, unless it was cancelled while it was sent.
fn settle(ticket: i32, outcome: Outcome) {
    let mut q = lock();
    let cancelled = match q.sending.take() {
        Some((t, cancelled)) if t == ticket => cancelled,
        other => {
            q.sending = other;
            false
        }
    };
    if !cancelled {
        finish(&mut q, ticket, outcome);
    }
}

/// The ask [`take_next`] took, back at the queue's front to be sent again: the event manager refused it at `now`, and
/// first did less than [`AGAIN_FOR_NS`] ago. False, with nothing kept, when that time is over. (One cancelled while it
/// was sent is dropped.)
fn again(mut a: Ask, now: i64) -> bool {
    let first = a.refused.map_or(now, |(first, _)| first);
    if now - first >= AGAIN_FOR_NS {
        return false;
    }
    a.refused = Some((first, now));
    let mut q = lock();
    if !q.sending.take().is_some_and(|(t, cancelled)| t == a.ticket && cancelled) {
        q.waiting.push_front(a);
        ASKED.store(true, Ordering::Release);
    }
    true
}

/// An event plays at `now`: the oldest ask waiting, first refused less than [`GOES_ON_NS`] ago, was refused for it and
/// waits for its end as if never sent.
fn goes_on(now: i64) {
    if let Some(a) = lock().waiting.front_mut().filter(|a| a.refused.is_some_and(|(first, _)| now - first < GOES_ON_NS))
    {
        a.refused = None;
    }
}

/// The oldest ask waiting, dropped once it was first refused more than [`AGAIN_FOR_NS`] before `now` (another event or
/// a map's load kept it from being sent again meanwhile): told not taken then, never started long after its time. Its
/// name.
fn overdue(now: i64) -> Option<String> {
    let mut q = lock();
    q.waiting.front().and_then(|a| a.refused).filter(|(first, _)| now - first > AGAIN_FOR_NS)?;
    let a = q.waiting.pop_front()?;
    if q.waiting.is_empty() {
        ASKED.store(false, Ordering::Release);
    }
    finish(&mut q, a.ticket, Outcome::Refused(Refusal::NotTaken));
    Some(a.name)
}

fn finish(q: &mut Queue, ticket: i32, outcome: Outcome) {
    if q.done.len() >= DONE_KEPT {
        q.done.pop_front();
    }
    q.done.push_back((ticket, outcome));
}

/// What Link's update does with the asks: while one waits and the game can start an event (its event manager there,
/// none playing, no map loading), the oldest one sent; one a frame. `link` is his actor (a starter by default).
pub(crate) fn link_update(g: &mut GuestCtx<'_>, link: u64) {
    if !ASKED.load(Ordering::Acquire) {
        return;
    }
    let playing = crate::travel::event_playing();
    let now = host_sys::time::now_ns();
    if playing {
        goes_on(now);
    }
    // (first of all: an event playing or a load holds back what is sent, not this answer)
    if let Some(name) = overdue(now) {
        log::info(&format!("events: {name}: not started: {}", Refusal::NotTaken));
    }
    if beginning(playing, now) {
        return;
    }
    if playing || GameData::current().and_then(|m| m.bool(layout::SEQ_IS_LOADING_BANC)) == Some(true) {
        return;
    }
    let Some(events) = crate::travel::event_manager() else { return };
    // (the ask stays Waiting to its asker while it is sent: taken out of `waiting`, its outcome not given yet)
    let Some(a) = take_next(now) else { return };
    let outcome = send(g, events, link, &a);
    if outcome == Outcome::Refused(Refusal::NotTaken) && again(a.clone(), now) {
        return;
    }
    log::info(&format!(
        "events: {} ({}): {}",
        a.name,
        if a.starter.is_some() { "an actor's" } else { "Link's" },
        match outcome {
            Outcome::Started => "started".to_owned(),
            Outcome::Refused(why) => format!("not started: {why}"),
        }
    ));
    if outcome == Outcome::Started {
        lock().begun_at = Some(now);
    }
    settle(a.ticket, outcome);
}

/// Whether the last event taken is still to be seen playing, at `now`: seen (`playing`), or [`BEGIN_NS`] after it was
/// taken, it is waited for no more.
fn beginning(playing: bool, now: i64) -> bool {
    let mut q = lock();
    let waits = !playing && q.begun_at.is_some_and(|at| now - at < BEGIN_NS);
    if !waits {
        q.begun_at = None;
    }
    waits
}

fn send(g: &mut GuestCtx<'_>, events: u64, link: u64, a: &Ask) -> Outcome {
    if !crate::call::travel::has_event_request() {
        return Outcome::Refused(Refusal::NoRequest);
    }
    let starter = match a.starter {
        Some(r) if !crate::actors::is_there(r) => return Outcome::Refused(Refusal::StarterGone),
        Some(r) => r.address,
        None => link,
    };
    if known(&a.name) == Some(false) {
        return Outcome::Refused(Refusal::NoEvent);
    }
    match crate::travel::send_request(g, events, &a.name, starter, |_| true) {
        None => Outcome::Refused(Refusal::NotBuilt),
        Some(0) => Outcome::Refused(Refusal::NotTaken),
        Some(_) => Outcome::Started,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_wait_in_order_are_refused_past_the_limit_and_cancel() {
        let _alone = alone_for_tests();
        assert!(valid_name("Dm_SY_BancChangeGo"));
        assert!(valid_name("Mbf5939a7_Talk_diver"));
        assert!(!valid_name(""));
        assert!(!valid_name("a-b"), "letters, digits and _ only");
        assert!(!valid_name(&"a".repeat(NAME_MAX + 1)));
        assert_eq!(ask("no good", None), None);

        let first = ask("Mb_Won", None).expect("asked");
        assert_eq!(state(first), State::Waiting);
        let rest: Vec<Ticket> = (1..WAITING_MAX).map(|_| ask("Mb_Other", None).expect("room")).collect();
        assert_eq!(ask("Mb_OneTooMany", None), None, "past the limit");
        {
            let mut q = lock();
            let a = q.waiting.pop_front().expect("the oldest");
            assert_eq!((a.ticket, a.name.as_str()), (first.0, "Mb_Won"), "oldest first");
            finish(&mut q, a.ticket, Outcome::Refused(Refusal::NotTaken));
        }
        assert_eq!(state(first), State::Done(Outcome::Refused(Refusal::NotTaken)));
        for t in &rest {
            cancel(*t);
            assert_eq!(state(*t), State::Gone);
        }
        assert!(!ASKED.load(Ordering::Acquire), "nothing waits");
        cancel(first);
        assert_eq!(state(first), State::Gone, "its outcome forgotten");

        // (a new fake game: what the game before it left waiting, and its outcomes, are not its own)
        let left = ask("Mb_LeftWaiting", None).expect("asked");
        let done = ask("Mb_Done", None).expect("asked");
        finish(&mut lock(), done.0, Outcome::Started);
        fake_reset();
        assert!(waiting().is_empty() && !ASKED.load(Ordering::Acquire), "nothing waits in the new game");
        assert_eq!((state(left), state(done)), (State::Gone, State::Gone));

        // (an ask being sent is still waiting to its asker, never gone between its taking and its outcome)
        let sent = ask("Mb_Sent", None).expect("asked");
        let a = take_next(0).expect("taken");
        assert_eq!(a.ticket, sent.0);
        assert!(!ASKED.load(Ordering::Acquire), "none left in the queue");
        assert_eq!(state(sent), State::Waiting, "while it is sent");
        settle(a.ticket, Outcome::Started);
        assert_eq!(state(sent), State::Done(Outcome::Started));
        // (one cancelled while it is sent: gone at once, and its outcome not kept)
        let dropped = ask("Mb_Dropped", None).expect("asked");
        let a = take_next(0).expect("taken");
        cancel(dropped);
        assert_eq!(state(dropped), State::Gone);
        settle(a.ticket, Outcome::Started);
        assert_eq!(state(dropped), State::Gone, "its outcome dropped");

        // (two asked in a row: the second waits until the first is seen playing, or half a second)
        assert!(!beginning(false, 0), "none was taken");
        lock().begun_at = Some(1_000);
        assert!(beginning(false, 2_000), "taken, not seen yet");
        assert!(!beginning(true, 3_000), "seen: the event itself holds the next back now");
        assert!(!beginning(false, 4_000), "and once over, nothing does");
        lock().begun_at = Some(1_000);
        assert!(!beginning(false, 1_000 + BEGIN_NS), "never seen: the next is sent after all");
        fake_reset();
    }

    /// The game refuses an event at some moments of play and takes it a few frames later: the ask is sent again, before
    /// the ones behind it, and is refused to its asker only once the time is over.
    #[test]
    fn an_ask_the_game_refuses_is_sent_again_for_two_seconds() {
        let _alone = alone_for_tests();
        let (first, second) = (ask("Mb_Talk", None).expect("asked"), ask("Mb_Other", None).expect("asked"));
        let mut now = 5_000_000_000;
        assert!(again(take_next(now).expect("the first"), now));
        assert_eq!(state(first), State::Waiting, "refused once: not to its asker");
        assert!(take_next(now + AGAIN_EVERY_NS - 1).is_none(), "not at every frame, and none before it");
        now += AGAIN_EVERY_NS;
        let a = take_next(now).expect("again");
        assert_eq!(a.ticket, first.0, "still the first");
        settle(a.ticket, Outcome::Started);
        assert_eq!(state(first), State::Done(Outcome::Started));

        // (never taken: its asker told, and the one behind it is next)
        let mut sent = 0;
        loop {
            let a = take_next(now).expect("its turn");
            assert_eq!(a.ticket, second.0);
            sent += 1;
            if !again(a, now) {
                settle(second.0, Outcome::Refused(Refusal::NotTaken));
                break;
            }
            now += AGAIN_EVERY_NS;
        }
        assert_eq!(sent, AGAIN_FOR_NS / AGAIN_EVERY_NS + 1);
        assert_eq!(state(second), State::Done(Outcome::Refused(Refusal::NotTaken)));
        assert!(!ASKED.load(Ordering::Acquire), "nothing waits");

        // (cancelled while it is sent: not sent again)
        let dropped = ask("Mb_Dropped", None).expect("asked");
        let a = take_next(now).expect("taken");
        cancel(dropped);
        assert!(again(a, now));
        assert!(waiting().is_empty() && state(dropped) == State::Gone);
        fake_reset();
    }

    /// The game's events as its table holds them: a node by its hash's order, its two next.
    #[test]
    fn a_name_is_looked_up_among_the_games_events() {
        use host_sys::fake;
        const SLOT: u64 = 0x8101_0000;
        const TREE: u64 = SLOT + 0x100;
        fake::reset();
        assert_eq!(known("Mb_B"), None, "no table named in this build");
        fake::map(SLOT, 0x1000);
        crate::locations::fake::set(Location::events_settings, SLOT);
        assert_eq!(known("Mb_B"), None, "no table yet");
        fake::write_u64(SLOT, SLOT + 8);
        fake::write_u64(SLOT + 8, TREE);
        assert_eq!(known("Mb_B"), None, "an empty one tells nothing");

        let mut names = ["Mb_A", "Mb_B", "Mb_C"].map(|n| (crate::flags::hash(n.as_bytes()), n));
        names.sort_unstable();
        let node = |i: u64| TREE + 0x100 * (i + 1);
        for (i, (hash, _)) in (0u64..).zip(names) {
            fake::write_u32(node(i) + layout::SETTING_HASH.offset(), hash);
        }
        fake::write_u64(TREE + layout::SETTINGS_FILLED.offset(), 3);
        fake::write_u64(TREE + layout::SETTINGS_ROOT.offset(), node(1));
        fake::write_u64(node(1) + layout::SETTING_SMALLER.offset(), node(0));
        fake::write_u64(node(1) + layout::SETTING_GREATER.offset(), node(2));
        for (_, name) in names {
            assert_eq!(known(name), Some(true), "{name}");
        }
        assert_eq!(known("Mb_NoSuchEvent"), Some(false));
        // (a table that leads round in a circle, or out of the game's memory: not told, and it ends)
        for i in [0, 2] {
            fake::write_u64(node(i) + layout::SETTING_SMALLER.offset(), node(i));
            fake::write_u64(node(i) + layout::SETTING_GREATER.offset(), node(i));
        }
        assert_eq!(known("Mb_NoSuchEvent"), None);
        fake::write_u64(TREE + layout::SETTINGS_ROOT.offset(), 0x10);
        assert_eq!(known("Mb_B"), None);
    }

    #[test]
    fn a_starter_not_a_game_actor_is_gone() {
        host_sys::fake::reset();
        assert!(!crate::actors::is_there(ActorRef { address: 0x1000, serial: 3 }));
        assert!(!crate::actors::is_there(ActorRef { address: 0, serial: 0 }));
    }
}
