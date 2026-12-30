//! Link's roll asked by a mod (`player.roll`), and whether he rolls (`player.state().rolling`). The rate of his rolls
//! (`player.setRollRate`) is [`crate::anim::set_roll_rate`]'s: a roll moves him by its animation.
//!
//! **How the game decides.** Each of Link's actions asks one question, "does he roll now?" (f_8081c350), before it
//! goes on to a roll: the roll button (or the moment one is asked with it), the cooldown after a hop, the prompt beside
//! something, his hands, then his lock-on, his sword and the stick. A request answers the parts of it that are the
//! player's (the button, the prompt, the lock-on, the sword, the stick) at three `jump` sites; the cooldown, the hands
//! and when the question is asked at all stay the game's own code. So a roll starts only where the game could
//! start one.
//!
//! **Where it runs.** The main thread asks ([`ask`]) and gives up ([`give_up`]); everything else is made on the thread
//! that updates Link, in his update ([`link_update`]) and at the sites, so a request never ends between two sites of
//! one question. The main thread settles a request itself only while he is not updated ([`settle`]).
//!
//! With no request and no mod's roll under way, each site and his update read one flag and do nothing. Nothing
//! of the game's is written but the roll's own "he was locked on as it began" (his action's record), so that it takes
//! a heading.
//! doc: docs/dev/reference/actors.md#links-roll

use core::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
#[cfg(not(any(test, feature = "fake")))]
use std::sync::OnceLock;

use game_sites::{MainThread, SiteFn};
use guest::GuestCtx;

use crate::layout::actors::BSA_VERB_ROLLING;
use crate::layout::player as layout;
use crate::{actors, lock, mem};

/// The sites and their callbacks (`crate::engine`): all of them placed, or the build has no `player.roll`.
pub(crate) const ENGINE_CALLBACKS: &[(&str, SiteFn)] = &[
    ("player.rollButton", |cx| on_button(cx.guest())),
    ("player.rollPrompt", |cx| on_prompt(cx.guest())),
    ("player.rollStart", |cx| on_start(cx.guest())),
    ("player.rollEnter", |cx| on_enter(cx.guest())),
    ("player.rollStick", |cx| on_stick(cx.guest())),
    ("player.rollTurn", |cx| on_turn(cx.guest())),
];

/// Link's updates a request sees at least before its time is over, however long they took (a slow frame).
pub const MIN_UPDATES: u32 = 2;
/// His updates the roll the game agreed to may take to begin, and a begun roll to be his action.
const GRACE: u32 = 2;

/// A mod's request, until the roll begins or it is given up.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Request {
    ticket: u32,
    /// The heading asked, radians as [`crate::debug::link_facing`]'s; `None` the stick's, else his facing.
    direction: Option<f32>,
    /// His updates since it was asked.
    updates: u32,
    /// His updates since the game agreed to the roll; `None` while it has not.
    granted: Option<u32>,
    /// The question asked now is answered for it: set at its first site, read at the other two.
    answering: bool,
    /// The main thread wants no roll any more.
    given_up: bool,
}

/// A mod's roll under way.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rolling {
    /// It keeps the heading it began with.
    directed: bool,
    updates: u32,
}

#[derive(Debug, Default)]
struct State {
    last_ticket: u32,
    request: Option<Request>,
    rolling: Option<Rolling>,
    /// The last request's end: its ticket, and whether he rolled.
    ended: Option<(u32, bool)>,
}

struct Shared {
    /// A request waits or a mod's roll is under way: his update's one look.
    active: AtomicBool,
    state: Mutex<State>,
}

impl Shared {
    const fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            state: Mutex::new(State { last_ticket: 0, request: None, rolling: None, ended: None }),
        }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static SHARED: Shared = Shared::new();

// (a fake game's memory is its thread's, and so is its Link's roll: the tests run fake games side by side)
#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static SHARED: Shared = const { Shared::new() };
}

fn with<R>(f: impl FnOnce(&Shared) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&SHARED)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        SHARED.with(f)
    }
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    with(|s| f(&mut lock(&s.state)))
}

/// Whether this build can start a roll: every site placed, its actions' numbers known.
#[must_use]
pub fn available() -> bool {
    known() && ENGINE_CALLBACKS.iter().all(|(s, _)| game_sites::placed(s))
}

/// Whether this is the build whose actions' numbers are known ([`BSA_VERB_ROLLING`]).
#[must_use]
pub fn known() -> bool {
    let is = || host_sys::info::build_id() == crate::layout::anim::BUILD;
    // (asked at each `player.state()`: the build looked at once)
    #[cfg(not(any(test, feature = "fake")))]
    {
        static KNOWN: OnceLock<bool> = OnceLock::new();
        *KNOWN.get_or_init(is)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        is()
    }
}

/// Whether `actor`'s action is the game's roll (its `Rolling`): Link's own rolls and a mod's, a bump into a wall that
/// ends one too, and no hop, flip or jump. `None` when his action cannot be read. Bounded reads, any thread.
#[must_use]
pub fn is_rolling(actor: u64) -> Option<bool> {
    if !known() {
        return None;
    }
    components_rolling(layout::COMPONENTS.read_ptr(actor)?)
}

/// [`is_rolling`] by his components.
pub(crate) fn components_rolling(components: u64) -> Option<bool> {
    actors::verb_of(components).map(|v| v == BSA_VERB_ROLLING)
}

/// Asks that Link roll (`player.roll`), `direction` radians (0 toward +z, a quarter turn toward +x) or `None`: his
/// ticket for [`ended`], or `None` while another request waits or this build cannot. Main thread.
pub fn ask(_main: &MainThread, direction: Option<f32>) -> Option<u32> {
    if !available() {
        return None;
    }
    let ticket = state(|s| {
        if s.request.is_some() {
            return None;
        }
        s.last_ticket = s.last_ticket.wrapping_add(1);
        s.request = Some(Request {
            ticket: s.last_ticket,
            direction,
            updates: 0,
            granted: None,
            answering: false,
            given_up: false,
        });
        s.ended = None;
        Some(s.last_ticket)
    })?;
    with(|s| s.active.store(true, Ordering::Release));
    Some(ticket)
}

/// His updates since the request was asked, `None` once it has ended. Main thread.
#[must_use]
pub fn updates(ticket: u32) -> Option<u32> {
    state(|s| s.request.filter(|r| r.ticket == ticket).map(|r| r.updates))
}

/// The request is wanted no more: no question is answered for it from now, and it ends at his next update unless the
/// game agreed to the roll already. Main thread.
pub fn give_up(ticket: u32) {
    state(|s| {
        if let Some(r) = s.request.as_mut().filter(|r| r.ticket == ticket) {
            r.given_up = true;
        }
    });
}

/// How the request ended: he rolled, or he did not; `None` while it has not. Main thread.
#[must_use]
pub fn ended(ticket: u32) -> Option<bool> {
    state(|s| s.ended.filter(|e| e.0 == ticket).map(|e| e.1))
}

/// Once a frame while anything of a roll is up ([`active`]): a request given up ends here while Link is not updated (a
/// pause, a load), but for one the game agreed to: its roll may begin when he goes on, so it ends then, or here once he
/// is `left` behind (a load, the title: asked for such a request alone). A mod's roll stays through a pause, as the roll
/// does; his first updates after a load end it. Main thread.
pub fn settle(_main: &MainThread, left: impl FnOnce() -> bool) {
    let absent = crate::player::actor().is_none();
    let idle = state(|s| {
        if absent && let Some(r) = s.request.take_if(|r| r.given_up && (r.granted.is_none() || left())) {
            s.ended = Some((r.ticket, false));
        }
        s.request.is_none() && s.rolling.is_none()
    });
    if idle {
        with(|s| s.active.store(false, Ordering::Release));
    }
}

/// Whether a request waits or a mod's roll is under way.
#[must_use]
pub fn active() -> bool {
    with(|s| s.active.load(Ordering::Acquire))
}

/// Link's update (`crate::debug::player_update`, on his thread): the request's updates counted, one given up ended,
/// and a mod's roll over once his action is another.
pub fn link_update(components: u64) {
    if !active() {
        return;
    }
    let rolling = components_rolling(components) == Some(true);
    state(|s| {
        if let Some(r) = s.request.as_mut() {
            r.updates = r.updates.saturating_add(1);
            // (the game agreed and went on to something else: the request waits again)
            r.granted = r.granted.map(|n| n + 1).filter(|&n| n <= GRACE);
        }
        if let Some(r) = s.request.take_if(|r| r.given_up && r.granted.is_none()) {
            s.ended = Some((r.ticket, false));
        }
        if let Some(r) = s.rolling.as_mut() {
            r.updates = r.updates.saturating_add(1);
            if !rolling && r.updates > GRACE {
                s.rolling = None;
            }
        }
    });
}

/// Whether the question is Link's and one a request may answer: asked of him, neither with the button taken as pressed
/// (`w2`: a landing's own) nor with the prompt and his hands left out (`w3`).
fn asked_of_link(actor: u64, with_button: u32, forced: u32) -> bool {
    with_button & 1 == 0 && forced & 1 == 0 && is_link(actor)
}

/// [`asked_of_link`] of the registers at the question's sites, with a request or a roll up at all.
fn question(g: &GuestCtx<'_>) -> bool {
    active() && asked_of_link(g.x(0), g.w(2), g.w(3))
}

fn is_link(actor: u64) -> bool {
    crate::player::is_links(actor)
}

/// The question's first site: a request waits, so the button counts as pressed. The other two follow this answer.
fn button() -> bool {
    state(|s| {
        s.request.as_mut().is_some_and(|r| {
            r.answering = !r.given_up;
            r.answering
        })
    })
}

/// The question's last site: with the first one's answer, he rolls.
fn start() -> bool {
    state(|s| {
        s.request.as_mut().is_some_and(|r| {
            if r.answering {
                r.granted = Some(0);
            }
            core::mem::take(&mut r.answering)
        })
    })
}

/// The heading a request's roll takes when none was asked: the stick's when it is pushed, else his facing.
fn own_heading(actor: u64) -> Option<f32> {
    let components = layout::COMPONENTS.read_ptr(actor)?;
    let player = layout::COMPONENTS_PLAYER.read_ptr(components)?;
    let at = |f: mem::Field<u64>| f.read_ptr(player).and_then(|p| mem::read::<f32>(p, 0)).filter(|v| v.is_finite());
    if at(layout::STICK_TILT).is_some_and(|t| t > layout::STICK_PUSHED) {
        return at(layout::STICK_YAW);
    }
    crate::debug::link_facing(actor)
}

/// Link's roll begins: a request's, which ends with it (its heading when it can be read), or the player's own. A roll
/// that begins some other way (a landing's) while a request waits is the request's too: he rolls, its way.
fn enter(actor: u64) -> Option<f32> {
    let asked = state(|s| {
        let r = s.request.take_if(|r| !r.given_up || r.granted.is_some());
        if let Some(r) = r {
            s.ended = Some((r.ticket, true));
        }
        s.rolling = r.map(|r| Rolling { directed: r.direction.is_some(), updates: 0 });
        r
    })?;
    asked.direction.or_else(|| own_heading(actor))
}

/// `player.rollButton`: x0 the actor asked about, w2 and w3 the question's ways.
fn on_button(g: &mut GuestCtx<'_>) -> i32 {
    i32::from(question(g) && button())
}

/// `player.rollPrompt`: past what the game offers beside him.
fn on_prompt(g: &mut GuestCtx<'_>) -> i32 {
    i32::from(question(g) && state(|s| s.request.is_some_and(|r| r.answering)))
}

/// `player.rollStart`: past his lock-on, his sword and the stick, to the game's own yes.
fn on_start(g: &mut GuestCtx<'_>) -> i32 {
    i32::from(question(g) && start())
}

/// `player.rollEnter`: x19 the roll's record, x21 whose it is; jumps past the stick's yaw with the request's in s0.
fn on_enter(g: &mut GuestCtx<'_>) -> i32 {
    let (record, actor) = (g.x(19), g.x(21));
    if !active() || !is_link(actor) {
        return 0;
    }
    let Some(yaw) = enter(actor) else { return 0 };
    if !layout::ROLL_LOCKED.write(record, 0) {
        return 0;
    }
    g.set_vreg_f32(0, yaw);
    1
}

/// `player.rollStick`: a mod's roll goes as with the stick pushed all the way (s8), wherever it is.
fn on_stick(g: &mut GuestCtx<'_>) -> i32 {
    if active() && is_link(g.x(19)) && state(|s| s.rolling.is_some()) {
        g.set_vreg_f32(8, 1.0);
    }
    0
}

/// `player.rollTurn`: a mod's roll with a direction is not turned by the stick.
fn on_turn(g: &mut GuestCtx<'_>) -> i32 {
    let actor = g.x(20);
    i32::from(active() && is_link(actor) && state(|s| s.rolling.is_some_and(|r| r.directed)))
}

/// Nothing asked and no roll, for a fake game's new world (the feature `fake`).
#[cfg(feature = "fake")]
pub fn fake_reset() {
    with(|s| s.active.store(false, Ordering::Release));
    state(|s| *s = State::default());
}

/// The game's question as a fake game asks it of Link (the feature `fake`): `can` is whether the parts that stay the
/// game's (his hands, the cooldown) allow a roll. With yes, the roll begins: its heading, or `None` where it has none
/// of a request's.
#[cfg(feature = "fake")]
pub fn fake_question(link: u64, can: bool) -> Option<Option<f32>> {
    let yes = active() && is_link(link) && button() && can && start();
    yes.then(|| enter(link))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locations::{Location, fake as locations};
    use host_sys::fake;

    const LINK: u64 = 0x8000_0000;
    const COMPONENTS: u64 = 0x8001_0000;
    const MOVEMENT: u64 = 0x8002_0000;
    const VTABLE: u64 = 0x8003_0000;
    const PLAYER: u64 = 0x8004_0000;
    const BSA: u64 = 0x8005_0000;
    const ACTION: u64 = 0x8006_0000;
    const STICK: u64 = 0x8007_0000;

    /// Link in play, facing +x, the stick released, his action no roll; and nothing asked.
    fn link() -> MainThread {
        use crate::layout::actors as al;
        fake::reset();
        locations::reset();
        fake::set_build("t", crate::layout::anim::BUILD);
        for a in [LINK, COMPONENTS, MOVEMENT, VTABLE, PLAYER, BSA, ACTION, STICK] {
            fake::map(a, 0x2000);
        }
        locations::set(Location::actors_vtable, VTABLE);
        fake::write_u64(LINK, VTABLE);
        fake::write_u64(LINK + layout::COMPONENTS.offset(), COMPONENTS);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_MOVEMENT.offset(), MOVEMENT);
        fake::write_u64(MOVEMENT + layout::MOVEMENT_ACTOR.offset(), LINK);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_PLAYER.offset(), PLAYER);
        fake::write_u64(COMPONENTS + al::BSA.offset(), BSA);
        fake::write_u64(BSA + al::BSA_SLOT.offset(), ACTION);
        fake::write_u64(PLAYER + layout::STICK_TILT.offset(), STICK);
        fake::write_u64(PLAYER + layout::STICK_YAW.offset(), STICK + 0x10);
        assert!(crate::layout::debug::ACTOR_FACING_X.write(LINK, 1.0));
        assert!(crate::layout::debug::ACTOR_FACING_Z.write(LINK, 0.0));
        action(1);
        // (his update seen at 0 is none)
        fake::set_now(1_000);
        with(|s| s.active.store(false, Ordering::Release));
        state(|s| *s = State::default());
        crate::player::seen(LINK);
        MainThread::for_tests()
    }

    fn action(verb: u32) {
        fake::write_u32(ACTION + crate::layout::actors::BSA_VERB.offset(), verb);
    }

    fn update() {
        crate::player::seen(LINK);
        link_update(COMPONENTS);
    }

    /// A request put up as [`ask`] does, without a build's site table.
    fn asked(direction: Option<f32>) -> u32 {
        state(|s| {
            s.last_ticket += 1;
            let ticket = s.last_ticket;
            s.request =
                Some(Request { ticket, direction, updates: 0, granted: None, answering: false, given_up: false });
        });
        with(|s| s.active.store(true, Ordering::Release));
        state(|s| s.last_ticket)
    }

    #[test]
    fn his_action_says_whether_he_rolls() {
        let _main = link();
        assert_eq!(is_rolling(LINK), Some(false));
        // (a side hop, a backflip: no roll)
        for verb in [8, 10] {
            action(verb);
            assert_eq!(is_rolling(LINK), Some(false), "{verb}");
        }
        action(BSA_VERB_ROLLING);
        assert_eq!(is_rolling(LINK), Some(true));
        fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert_eq!(is_rolling(LINK), None, "another build's actions are not known");
    }

    #[test]
    fn a_request_answers_only_links_own_question() {
        let _main = link();
        assert!(!button(), "nothing asked");
        let t = asked(None);
        assert!(asked_of_link(LINK, 0, 0));
        assert!(!asked_of_link(VTABLE, 0, 0), "another actor's");
        assert!(!asked_of_link(LINK, 1, 0), "a landing's own");
        assert!(!asked_of_link(LINK, 0, 1), "one that leaves his hands out");
        assert!(!start(), "the first site was not asked");
        assert!(button());
        assert!(start(), "both: he rolls");
        assert!(!start(), "one answer a question");
        assert_eq!(ended(t), None, "agreed, not begun");
        assert!(enter(LINK).is_some());
        assert_eq!(ended(t), Some(true));
    }

    /// The question's three sites over its registers: the actor in x0, its ways in w2 and w3; the last two follow the
    /// first.
    #[test]
    fn the_questions_sites_read_the_actor_and_its_ways() {
        let _main = link();
        let mut raw = guest::Ctx::zeroed();
        let mut g = GuestCtx::new(&mut raw);
        g.set_x(0, LINK);
        assert_eq!([on_button(&mut g), on_prompt(&mut g), on_start(&mut g)], [0; 3], "nothing asked");
        asked(None);
        assert_eq!([on_prompt(&mut g), on_start(&mut g)], [0; 2], "the first site did not answer");
        g.set_x(0, VTABLE);
        assert_eq!(on_button(&mut g), 0, "another actor's question");
        g.set_x(0, LINK);
        for w in [2, 3] {
            g.set_w(w, 1);
            assert_eq!(on_button(&mut g), 0, "w{w}");
            g.set_w(w, 0);
        }
        assert_eq!([on_button(&mut g), on_prompt(&mut g), on_start(&mut g)], [1; 3]);
        assert_eq!([on_prompt(&mut g), on_start(&mut g)], [0; 2], "one answer a question");
    }

    /// The roll's three sites over their registers: a request's roll begins unlocked with its heading in s0, goes at
    /// the pace of a full stick (s8), and keeps its heading when one was asked; the player's own roll and another
    /// actor's are left as they are.
    #[test]
    fn the_rolls_sites_change_a_mods_roll_alone() {
        const RECORD: u64 = STICK + 0x100;
        let _main = link();
        let mut raw = guest::Ctx::zeroed();
        let mut g = GuestCtx::new(&mut raw);
        let enters = |g: &mut GuestCtx<'_>, actor: u64| {
            assert!(layout::ROLL_LOCKED.write(RECORD, 1));
            g.set_x(19, RECORD);
            g.set_x(21, actor);
            g.set_vreg_f32(0, 9.0);
            (on_enter(g), g.vreg_f32(0), layout::ROLL_LOCKED.read(RECORD))
        };
        let stick = |g: &mut GuestCtx<'_>, actor: u64| {
            g.set_x(19, actor);
            g.set_vreg_f32(8, 0.25);
            (on_stick(g), g.vreg_f32(8))
        };
        let turn = |g: &mut GuestCtx<'_>, actor: u64| {
            g.set_x(20, actor);
            on_turn(g)
        };
        let t = asked(Some(0.5));
        assert_eq!(enters(&mut g, VTABLE), (0, 9.0, Some(1)), "another actor's roll");
        assert_eq!(ended(t), None);
        assert_eq!(enters(&mut g, LINK), (1, 0.5, Some(0)));
        assert_eq!((stick(&mut g, LINK), turn(&mut g, LINK)), ((0, 1.0), 1));
        host_sys::fake::set_now(host_sys::time::now_ns() + 10_000_000_000);
        assert_eq!(crate::player::actor(), None);
        assert_eq!((stick(&mut g, LINK), turn(&mut g, LINK)), ((0, 1.0), 1), "his first update after a pause");
        assert_eq!((stick(&mut g, VTABLE), turn(&mut g, VTABLE)), ((0, 0.25), 0), "another actor's");
        asked(None);
        assert_eq!(enters(&mut g, LINK).0, 1);
        assert_eq!((stick(&mut g, LINK), turn(&mut g, LINK)), ((0, 1.0), 0), "no direction: the stick turns it");
        assert_eq!(enters(&mut g, LINK), (0, 9.0, Some(1)), "the player's own");
        assert_eq!((stick(&mut g, LINK), turn(&mut g, LINK)), ((0, 0.25), 0));
    }

    /// A question under way when the request is given up is answered to its end, and the roll it starts is the
    /// request's: the mod is never told "no" of a roll that comes.
    #[test]
    fn a_request_given_up_mid_question_ends_as_what_happens() {
        let _main = link();
        let t = asked(Some(0.5));
        assert!(button());
        give_up(t);
        assert!(start(), "the question goes on as it began");
        update();
        assert_eq!(ended(t), None, "the game agreed: the roll may still begin");
        assert_eq!(enter(LINK), Some(0.5));
        assert_eq!(ended(t), Some(true));
        // (given up between questions: no more are answered, a roll that begins is not its, and his next update ends it)
        let t = asked(None);
        give_up(t);
        assert!(!button());
        assert_eq!(enter(LINK), None);
        assert_eq!(ended(t), None);
        update();
        assert_eq!(ended(t), Some(false));
        assert_eq!(updates(t), None);
    }

    /// The game agreed and Link did something else: the request waits again, and can be given up.
    #[test]
    fn a_roll_agreed_to_that_never_begins_is_asked_again() {
        let _main = link();
        let t = asked(None);
        assert!(button() && start());
        give_up(t);
        for _ in 0..=GRACE {
            assert_eq!(ended(t), None);
            update();
        }
        assert_eq!(ended(t), Some(false));
    }

    #[test]
    fn a_roll_heads_where_it_was_asked_else_by_the_stick_else_ahead() {
        let _main = link();
        asked(Some(-2.0));
        assert_eq!(enter(LINK), Some(-2.0), "the direction asked");
        asked(None);
        let ahead = enter(LINK).expect("his facing");
        assert!((ahead - core::f32::consts::FRAC_PI_2).abs() < 1e-6, "the stick released: ahead, {ahead}");
        assert!(mem::write::<f32>(STICK, 0, 1.0) && mem::write::<f32>(STICK, 0x10, 3.0));
        asked(None);
        assert_eq!(enter(LINK), Some(3.0), "the stick's");
        assert_eq!(enter(LINK), None, "the player's own roll takes the game's heading");
        assert!(state(|s| s.rolling.is_none()), "and is no mod's");
    }

    #[test]
    fn a_mods_roll_lasts_as_long_as_his_action() {
        let main = link();
        asked(Some(0.0));
        assert!(enter(LINK).is_some());
        assert!(state(|s| s.rolling.is_some_and(|r| r.directed)));
        // (his action's record may turn to the roll an update after the roll began)
        update();
        assert!(state(|s| s.rolling.is_some()));
        action(BSA_VERB_ROLLING);
        for _ in 0..30 {
            update();
        }
        settle(&main, || false);
        assert!(active(), "he still rolls");
        action(1);
        update();
        settle(&main, || false);
        assert!(!active(), "over: nothing of it is left");
    }

    /// A pause in the middle of a mod's roll: the roll is there after it, and so is its heading.
    #[test]
    fn a_mods_roll_outlasts_a_pause() {
        let main = link();
        asked(Some(1.0));
        assert_eq!(enter(LINK), Some(1.0));
        action(BSA_VERB_ROLLING);
        update();
        fake::advance(crate::state::PLAYER_PRESENT_NS + 1);
        settle(&main, || false);
        assert!(active() && state(|s| s.rolling.is_some_and(|r| r.directed)));
        update();
        action(1);
        update();
        update();
        settle(&main, || false);
        assert!(!active());
    }

    /// The game agreed and a pause came before the roll began: the request is given up, but the roll that begins after
    /// the pause is its, its way; it ends with him left behind for a load.
    #[test]
    fn a_roll_agreed_to_before_a_pause_begins_after_it() {
        let main = link();
        for left in [false, true] {
            let t = asked(Some(0.5));
            assert!(button() && start());
            give_up(t);
            fake::advance(crate::state::PLAYER_PRESENT_NS + 1);
            settle(&main, || false);
            assert_eq!(ended(t), None, "the roll may still begin");
            if left {
                settle(&main, || true);
                assert_eq!(ended(t), Some(false));
                assert!(!active());
            } else {
                update();
                assert_eq!(enter(LINK), Some(0.5));
                assert_eq!(ended(t), Some(true));
                state(|s| s.rolling = None);
            }
            crate::player::seen(LINK);
        }
    }

    /// A pause or a load stops his updates: a request given up then ends all the same.
    #[test]
    fn a_request_ends_while_link_is_not_updated() {
        let main = link();
        let given_up = asked(None);
        give_up(given_up);
        settle(&main, || false);
        assert_eq!(ended(given_up), None, "he is updated: his own update ends it, never the main thread");
        update();
        assert_eq!(ended(given_up), Some(false));
        let t = asked(None);
        fake::advance(crate::state::PLAYER_PRESENT_NS + 1);
        settle(&main, || false);
        assert_eq!(ended(t), None, "not given up yet");
        give_up(t);
        settle(&main, || false);
        assert_eq!(ended(t), Some(false));
        assert!(!active());
    }
}
