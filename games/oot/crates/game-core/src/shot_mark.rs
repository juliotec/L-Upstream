//! Where the shot Link aims would land, for the reticle drawn in the world in the headset's Third person
//! (docs/dev/reference/headset.md#the-reticle): the game's own mark is flat, in the middle of a picture that turns with
//! the head, and the shot goes where the game's aim camera looks.
//!
//! - **Bow, slingshot, boomerang:** the line is read ([`shot_line`]) and asked about each frame ([`rays::shot_ask`]), cast
//!   in the physics step, and its answer taken the next frame. What is kept of an answer is how far along the line the mark
//!   is: drawn on the new frame's line, it stays in the line while Link walks and turns.
//! - **Hookshot, Longshot:** with something in reach the game draws a dot of its own there, and there is no mark. With
//!   nothing in reach, the mark is at the far end the game's own check holds, read as the game has updated it (the site
//!   `shots.hookshotAim`).
//!
//! The game's aim check, its launch and its aim functions are never called: at another time than the game's own they read
//! what is not there. Every read of what the game may give back is a copy that never faults, and one that is empty gives no
//! mark, never a guess.
//!
//! With no mark wanted nothing is read, asked or attached.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use game_api::StateGame;
use game_api::hud::ShotMark;
use game_sites::chain::{self, Handler};
use game_sites::{MainCell, MainThread, SiteCx, SiteId};

use crate::camera::head::{self, Drawn};
use crate::flags::{FlagKind, GameData, hash};
use crate::layout::shot_line as layout;
use crate::locations::Location;
use crate::shot_line::{self, Aimed};
use crate::{items, lock, player, rays};

/// The hookshot's check, just after the game updated it.
const HOOK_SITE: &str = "shots.hookshotAim";
/// Frames an answer is drawn with no newer one: the physics may step less often than frames are drawn.
const KEPT_FRAMES: u8 = 4;
/// Frames in a row he aims with nothing known of the shot before the game's flat mark is back: an answer comes the next
/// frame, so that many without one are a question nobody answers.
const UNANSWERED_FRAMES: u8 = 30;
/// A mark is no nearer to the eye than this, in metres: nearer, the eyes cross.
const NEAREST: f32 = 1.0;

/// What the hookshot's check had when the game last updated it.
static HOOK: Mutex<Option<Hook>> = Mutex::new(None);
static POINTER_HIDDEN: AtomicBool = AtomicBool::new(false);
/// When the game's flat mark last counted what a mini-game lent (the host's clock); 0: its last update did not.
static LENT_AT: AtomicI64 = AtomicI64::new(0);
/// How long that holds with no newer update of it: the screen is updated each frame while it lives.
const LENT_NS: i64 = 250_000_000;
static MARK: MainCell<Mark> = MainCell::new(Mark::NEW);

/// What the hookshot's check holds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hook {
    /// Nothing in reach: the far end.
    End([f32; 3]),
    /// Something in reach: the game's own dot is on it.
    InReach,
    /// No answer.
    Unknown,
}

/// Where a mark is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Found {
    /// This far along the line from the aim camera's eye.
    Along(f32),
    /// At this point.
    At([f32; 3]),
}

struct Mark {
    /// The question asked last: of whom, of what, and the eye of its line.
    asked: Option<(u64, Aimed, [f32; 3])>,
    /// The newest answer: of whom, of what, and the frames it may still be drawn.
    found: Option<(u64, Aimed, Found, u8)>,
    /// The hookshot's site is attached.
    hook: bool,
    /// The hookshot's check has answered since: with no more from it, the hook flies.
    hook_answered: bool,
    /// The frames in a row he has aimed with no answer.
    unanswered: u8,
}

/// Whether this build has all a mark needs: without any of it the game's own mark stays.
fn available() -> bool {
    let line = [Location::shots_cameraHolder, Location::shots_cameraVtable, Location::shots_bowParamVtable];
    line.iter().all(|l| l.addr() != 0)
        && rays::features() & (rays::ON | rays::SHAPES) == rays::ON | rays::SHAPES
        && game_sites::placed(HOOK_SITE)
        && game_sites::placed(crate::hud::lock_on::SCREEN_SITE)
}

/// Whether the game's flat mark is left undrawn now, with the count beside it (its screen's update: the widescreen mod's
/// `hud_update_begin`). Any thread.
#[must_use]
pub fn pointer_hidden() -> bool {
    POINTER_HIDDEN.load(Ordering::Relaxed)
}

/// The game's flat mark, at `screen`, is about to be updated, undrawn: whether its count is of what a mini-game lent.
pub fn pointer_updated(screen: u64) {
    let lent = layout::POINTER_LENT.copy(screen).is_some_and(|b| b & 1 != 0);
    LENT_AT.store(if lent { host_sys::time::now_ns().max(1) } else { 0 }, Ordering::Relaxed);
}

/// Whether the game's flat mark counts what a mini-game lent, as its newest update had it: `false` with none lately (no
/// such screen yet, or no more).
fn lent() -> bool {
    let at = LENT_AT.load(Ordering::Relaxed);
    at != 0 && (0..LENT_NS).contains(&(host_sys::time::now_ns() - at))
}

/// The flat mark the game has up now is for a shot this marks: not the fishing rod's, which stays. `false` when it cannot
/// be told.
fn pointer_is_a_shots() -> bool {
    GameData::current()
        .and_then(|flags| flags.number(FlagKind::Enum, hash(b"PlayerStatus.CurrentReticleUI")))
        .is_some_and(|mark| mark != i64::from(hash(b"Fishing")))
}

/// [`game_api::HudGame::shot_aimed`].
pub(crate) fn aims() -> bool {
    player::now_actor_copied().is_some_and(|link| shot_line::aimed(link).is_some())
}

/// [`game_api::HudGame::shot_mark`].
pub(crate) fn frame(main: &MainThread, on: bool) -> Option<ShotMark> {
    let mut mark = MARK.borrow(main);
    // (a mod that hides the HUD hides the game's flat mark with it: this one too)
    let view = if on && available() && !crate::pause::hud_hidden() { head::drawn() } else { None };
    let hide = |on: bool| POINTER_HIDDEN.store(on && view.is_some() && pointer_is_a_shots(), Ordering::Relaxed);
    let aimed = view.and_then(|view| {
        let link = player::now_actor_copied().filter(|_| crate::Game.in_play() && !crate::session::loading())?;
        Some((view, link, shot_line::aimed(link)?))
    });
    let Some((view, link, what)) = aimed else {
        hide(true);
        mark.rest(main);
        return None;
    };
    let at = mark.point(main, link, what);
    hide(mark.unanswered < UNANSWERED_FRAMES);
    let at = at?;
    place(view, at, if what == Aimed::Bow { ammo(link) } else { None })
}

/// How much is left of what the bow or slingshot in Link's hands shoots: of his own, or in a mini-game of what it lent him.
fn ammo(link: u64) -> Option<u32> {
    let (name, own) = (shot_line::ammunition(link)?, &mut crate::call::OwnThread);
    let held = if lent() { items::pouch_count_lent(own, name) } else { items::pouch_count(own, name) }?;
    u32::try_from(held).ok()
}

/// The mark of a point, as the eye of `view` sees it.
fn place(view: Drawn, at: [f32; 3], ammo: Option<u32>) -> Option<ShotMark> {
    let to: [f32; 3] = core::array::from_fn(|i| at[i] - view.eye[i]);
    let away = length(to);
    if !(away.is_finite() && away > 1e-3) {
        return None;
    }
    let (at, away) = if away < NEAREST {
        (core::array::from_fn(|i| view.eye[i] + to[i] / away * NEAREST), NEAREST)
    } else {
        (at, away)
    };
    Some(ShotMark { at, away, right: view.right, up: view.up, ammo })
}

fn length(v: [f32; 3]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>().sqrt()
}

impl Mark {
    const NEW: Self = Self { asked: None, found: None, hook: false, hook_answered: false, unanswered: 0 };

    /// Nothing is marked: what was asked is dropped, and the site let go.
    fn rest(&mut self, main: &MainThread) {
        self.found = None;
        self.unanswered = 0;
        self.forget(main);
        self.watch_hook(false);
    }

    /// No line is asked about: the physics steps are let go, too.
    fn forget(&mut self, main: &MainThread) {
        self.asked = None;
        rays::shot_drop(main);
    }

    /// The site of the hookshot's check attached, or let go.
    fn watch_hook(&mut self, on: bool) {
        if self.hook == on {
            return;
        }
        self.hook = on;
        self.hook_answered = false;
        *lock(&HOOK) = None;
        let Some(site) = SiteId::by_name(HOOK_SITE) else { return };
        if let Err(e) = chain::set_owner(site, on.then_some(Handler::Fn(on_hookshot_aim))) {
            host_sys::log::warn(&format!("the reticle: {e}"));
        }
    }

    /// Where the shot of `what` that `link` aims would land, as far as it is known this frame.
    fn point(&mut self, main: &MainThread, link: u64, what: Aimed) -> Option<[f32; 3]> {
        // (an answer about another weapon is none about this one)
        self.found = self
            .found
            .filter(|&(of, was, _, left)| (of, was) == (link, what) && left > 0)
            .map(|(of, was, found, left)| (of, was, found, left - 1));
        self.watch_hook(what == Aimed::Hookshot);
        self.unanswered = self.unanswered.saturating_add(1);
        let at = if what == Aimed::Hookshot { self.hook_end(main, link) } else { self.on_line(main, link, what) };
        if at.is_some() || self.hook_answered {
            self.unanswered = 0;
        }
        at
    }

    /// The hookshot's: the far end its check holds.
    fn hook_end(&mut self, main: &MainThread, link: u64) -> Option<[f32; 3]> {
        self.forget(main);
        if let Some(held) = lock(&HOOK).take() {
            self.found = match held {
                Hook::End(p) => Some((link, Aimed::Hookshot, Found::At(p), KEPT_FRAMES)),
                Hook::InReach | Hook::Unknown => None,
            };
            self.hook_answered |= held != Hook::Unknown;
        }
        match self.found?.2 {
            Found::At(p) => Some(p),
            Found::Along(_) => None,
        }
    }

    /// The others': the last frame's answer on this frame's line, which is asked about for the next.
    fn on_line(&mut self, main: &MainThread, link: u64, what: Aimed) -> Option<[f32; 3]> {
        if let Some(answer) = rays::shot_take(main)
            && let Some((of, was, eye)) = self.asked.take()
            && (of, was) == (link, what)
        {
            let far = |mark: [f32; 3]| length(core::array::from_fn(|i| mark[i] - eye[i]));
            self.found = answer.map(|shot| (link, what, Found::Along(far(shot.mark)), KEPT_FRAMES));
        }
        let Some(line) = shot_line::now(link) else {
            self.found = None;
            self.forget(main);
            return None;
        };
        if rays::shot_ask(main, line, link) {
            self.asked = Some((link, what, line.eye));
        }
        match self.found?.2 {
            Found::Along(d) => Some(core::array::from_fn(|i| line.eye[i] + line.dir[i] * d)),
            Found::At(_) => None,
        }
    }
}

/// `shots.hookshotAim`, while a mark for the hookshot is wanted: what the check holds, read on the game's own thread.
fn on_hookshot_aim(cx: &mut SiteCx<'_, '_>) -> i32 {
    let held = held_by(cx.guest().x(19));
    *lock(&HOOK) = Some(held);
    0
}

/// What the hookshot's check at `check` holds.
fn held_by(check: u64) -> Hook {
    match layout::HOOK_STATE.copy(check) {
        Some(s) if s & layout::HOOK_ANSWERED == 0 => Hook::Unknown,
        Some(s) if s & layout::HOOK_IN_REACH != 0 => Hook::InReach,
        Some(_) => shot_line::floats(check, layout::HOOK_END).map_or(Hook::Unknown, Hook::End),
        None => Hook::Unknown,
    }
}

/// The flat mark hidden or not, for a neighbour's tests.
#[cfg(any(test, feature = "fake"))]
pub fn hide_pointer_for_tests(on: bool) {
    POINTER_HIDDEN.store(on, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{actors, flags, player as player_at, rays as rays_at};
    use crate::locations::fake as locations;
    use crate::shot_line::tests as line;
    use crate::shot_line::tests::{LINK, LINK_PARTS, f32s};
    use host_sys::call::CallResult;
    use host_sys::fake;
    use host_sys::settings_abi::LsSettings;
    use std::cell::RefCell;
    use std::rc::Rc;

    const MORE: u64 = 0xa000_0000;
    const CHECK: u64 = MORE + 0x1000;
    const FILE: u64 = MORE + 0x1800;
    const FLAGS: u64 = MORE + 0x4000;
    const STACK: u64 = 0x8000_0000;
    /// The functions that work a shot's aim out in the game: the launch, the bow's and the slingshot's aim, the
    /// boomerang's, the hookshot's check, and the aim check itself.
    const NEVER_CALLED: [u64; 5] = [0x8300_c340, 0x82de_f820, 0x82ba_fa80, 0x82bb_4c50, 0x8062_9fa0];
    /// The shape query's classes: slot, builder, destructor.
    const SHAPES_AT: [(Location, Location, Location); 3] = [
        (Location::shapes_sphereClassSlot, Location::shapes_sphereBuild, Location::shapes_sphereFree),
        (Location::shapes_capsuleClassSlot, Location::shapes_capsuleBuild, Location::shapes_capsuleFree),
        (Location::shapes_boxClassSlot, Location::shapes_boxBuild, Location::shapes_boxFree),
    ];
    const BOW: u32 = 3;
    const HOOKSHOT: u32 = 4;
    const BOOMERANG: u32 = 5;

    type Calls = Rc<RefCell<Vec<u64>>>;

    /// The flag manager with these flags: a Bool (the load) and an Enum (the game's own mark).
    fn flag_manager(loading: bool, reticle: &[u8]) {
        let of = [
            (FlagKind::Bool, hash(b"Sequence_IsLoadingBanc"), u32::from(loading)),
            (FlagKind::Enum, hash(b"PlayerStatus.CurrentReticleUI"), hash(reticle)),
        ];
        fake::write_u64(FLAGS, FLAGS + 0x10);
        fake::write_u64(FLAGS + 0x10, FLAGS + 0x100);
        locations::set(Location::flags_manager, FLAGS);
        for (i, (kind, name, value)) in of.into_iter().enumerate() {
            let (c, table, entry) =
                (kind.container(), FLAGS + 0x1000 + 0x1000 * i as u64, FLAGS + 0x1100 + 0x1000 * i as u64);
            let header = FLAGS + 0x100 + c.at;
            fake::write_u32(header + flags::HEADER_COUNT.offset(), 1);
            fake::write_u32(header + flags::HEADER_SIZE.offset(), 1);
            fake::write_u64(header + flags::HEADER_TABLE.offset(), table);
            fake::write_u64(header + flags::HEADER_ENTRIES.offset(), entry);
            fake::write_u32(table, name);
            fake::write_u32(table + 4, 0);
            fake::write_u32(entry + c.value, value);
        }
    }

    /// Link at (1, 0, 0) aiming `item` in the headset's Third person, its View from (0, 2, -4) ahead along +z; the aim
    /// camera 1 m ahead of that, on the same line, and a wall across it at z `wall`. What the code calls of the game's is
    /// kept: its ray query, and the count of the pouch (50 held).
    fn world(item: u32, wall: f32) -> Calls {
        line::world(item);
        fake::map(MORE, 0x8000);
        fake::map(STACK, 0x4000);
        fake::set_build("test", crate::layout::anim::BUILD);
        // (Link, seen now, and the group of his body)
        fake::write_u64(LINK, 0x8300_0100);
        locations::set(Location::actors_vtable, 0x8300_0100);
        fake::write_u64(LINK_PARTS + player_at::COMPONENTS_MOVEMENT.offset(), MORE + 0x100);
        fake::write_u64(MORE + 0x100 + player_at::MOVEMENT_ACTOR.offset(), LINK);
        fake::write_u64(LINK_PARTS + actors::PHYSICS.offset(), MORE + 0x200);
        fake::write_u64(MORE + 0x200 + actors::PHYSICS_BODIES.offset(), MORE + 0x300);
        fake::write_u64(MORE + 0x300 + actors::BODIES_MAIN.offset(), MORE + 0x600);
        fake::write_u64(MORE + 0x600 + rays_at::BODY_GROUP_INFO, MORE + 0x800);
        fake::write_u32(MORE + 0x800 + rays_at::INFO_GROUP, 7);
        crate::menus::forget_screens();
        fake::set_now(1_000_000_000);
        player::seen(LINK);
        // (the slingshot's name)
        fake::write(FILE, b"Weapon_Range_SlingShot\0");
        fake::write_u64(line::WEAPON + actors::FILE.offset(), FILE);
        flag_manager(false, b"Bow");
        // (the settings and the view drawn: its right is -x, for it looks along +z)
        let third: &'static LsSettings =
            Box::leak(Box::new(LsSettings { headset: 1, headset_view: 1, ..LsSettings::new(1) }));
        assert!(host_sys::settings_link::apply(third, third));
        head::draw_for_tests(7, &[-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -2.0, 0.0, 0.0, -1.0, -4.0]);
        // (the hookshot's check: nothing in reach, its far end 20 m ahead)
        fake::write_u32(CHECK + layout::HOOK_STATE.offset(), 1);
        f32s(CHECK + layout::HOOK_END, &[0.0, 2.0, 16.0]);
        // (the game's functions)
        let calls = Calls::default();
        fake::write_u64(MORE, 0x8300_0000);
        locations::set(Location::rays_filterVtableSlot, MORE);
        locations::set(Location::rays_queryVtable, 0x8200_0000);
        locations::set(Location::rays_filterInit, 0x8400_0000);
        locations::set(Location::rays_execute, 0x8400_0100);
        // (the shape query's: one class for its three)
        fake::add_function(0x8400_0300, |_| CallResult::default());
        locations::set(Location::shapes_queryInit, 0x8400_0300);
        locations::set(Location::shapes_execute, 0x8400_0300);
        fake::write_u64(MORE + 0xb00, MORE + 0xc00);
        fake::write_u64(MORE + 0xc00 + rays_at::VTABLE_PLUS + rays_at::SQ_CLASS_FREE, 0x8400_0300);
        for (slot, build, free) in SHAPES_AT {
            locations::set(slot, MORE + 0xb00);
            locations::set(build, 0x8400_0300);
            locations::set(free, 0x8400_0300);
        }
        locations::set(Location::items_pouchCount, 0x8400_0200);
        locations::set(Location::items_pouchManager, MORE + 0x900);
        fake::write_u64(MORE + 0x900, MORE + 0xa00);
        fake::set_own_sp(Some(STACK + 0x3000));
        let seen = Rc::clone(&calls);
        fake::add_function(0x8400_0000, move |_| {
            seen.borrow_mut().push(0x8400_0000);
            CallResult::default()
        });
        let seen = Rc::clone(&calls);
        fake::add_function(0x8400_0100, move |a| {
            seen.borrow_mut().push(0x8400_0100);
            let z = |at: u64| f32::from_le_bytes(fake::read(a[0] + at, 4).try_into().unwrap());
            if !(z(0x10)..=z(0x1c)).contains(&wall) {
                return CallResult::default();
            }
            fake::write(a[0] + 0x20, &[1]);
            f32s(a[0] + 0x24, &[z(0x08), z(0x0c), wall, 0.0, 0.0, -1.0]);
            CallResult { x0: 1, ..CallResult::default() }
        });
        let seen = Rc::clone(&calls);
        // (50 of his own, 15 a mini-game lent)
        fake::add_function(0x8400_0200, move |a| {
            seen.borrow_mut().push(0x8400_0200);
            CallResult { x0: if a[3] & 1 == 1 { 15 } else { 50 }, ..CallResult::default() }
        });
        for at in NEVER_CALLED {
            let seen = Rc::clone(&calls);
            fake::add_function(at, move |_| {
                seen.borrow_mut().push(at);
                CallResult::default()
            });
        }
        *lock(&HOOK) = None;
        LENT_AT.store(0, Ordering::Relaxed);
        frame(&MainThread::for_tests(), false);
        calls
    }

    /// The physics' step between two frames, and the hookshot's check in it.
    fn step() {
        let mut raw = guest::Ctx::zeroed();
        raw.x[31] = STACK + 0x3000;
        rays::shot_step_for_tests(&mut guest::GuestCtx::new(&mut raw));
        *lock(&HOOK) = Some(held_by(CHECK));
    }

    /// `n` frames, a step after each: the last one's mark.
    fn frames(n: usize) -> Option<ShotMark> {
        let main = MainThread::for_tests();
        let mut last = None;
        for _ in 0..n {
            last = frame(&main, true);
            step();
        }
        last
    }

    #[test]
    fn the_slingshots_mark_is_at_the_wall_from_the_second_frame_with_its_count() {
        world(BOW, 9.0);
        assert_eq!(frames(1), None, "asked, not answered yet");
        let mark = frames(1).expect("the answer of the frame before");
        assert_eq!(mark.at, [0.0, 2.0, 9.0], "on the aim camera's line, at the wall");
        assert_eq!(mark.away, 13.0, "from the eye drawn from, not the aim camera's");
        assert_eq!((mark.right, mark.up), ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assert_eq!(mark.ammo, Some(50));
        assert!(pointer_hidden(), "the game's own mark hidden meanwhile");
    }

    #[test]
    fn a_mark_stays_on_the_line_as_the_camera_moves_before_the_next_answer() {
        world(BOW, 9.0);
        frames(2);
        // (the aim camera 1 m to the side and turned to look along +x: 12 m along its line, as the answer was)
        f32s(line::CAMERA + 0xaa8, &[1.0, 2.0, -3.0, 5.0, 2.0, -3.0]);
        let at = frame(&MainThread::for_tests(), true).unwrap().at;
        assert_eq!(at, [13.0, 2.0, -3.0]);
    }

    #[test]
    fn an_answer_is_drawn_a_few_frames_while_the_physics_does_not_step() {
        world(BOW, 9.0);
        frames(1);
        let main = MainThread::for_tests();
        let drawn = (0..10).take_while(|_| frame(&main, true).is_some()).count();
        assert_eq!(drawn, usize::from(KEPT_FRAMES) + 1, "the frame it came in and {KEPT_FRAMES} more");
    }

    #[test]
    fn the_hookshots_mark_is_the_checks_own_far_end_and_none_with_something_in_reach() {
        let calls = world(HOOKSHOT, 9.0);
        let mark = frames(2).expect("nothing in reach: marked");
        assert_eq!((mark.at, mark.ammo), ([0.0, 2.0, 16.0], None));
        for in_reach in [1 | 4, 1 | 8, 1 | 4 | 8, 0] {
            world(HOOKSHOT, 9.0);
            frames(2);
            fake::write_u32(CHECK + layout::HOOK_STATE.offset(), in_reach);
            step();
            assert_eq!(frames(1), None, "state {in_reach:#x}: the game's own dot, or no answer");
        }
        assert!(calls.borrow().is_empty(), "nothing asked of the game");
    }

    /// He aims, and nothing is known of the shot for a second: the game's flat mark is back, and gone again with the
    /// mark. It stays away with something in the hookshot's reach (the game's own dot is there) and while the hook flies.
    #[test]
    fn the_games_own_mark_is_back_when_no_answer_comes_for_a_second() {
        let main = MainThread::for_tests();
        for item in [BOW, BOOMERANG] {
            world(item, 9.0);
            assert!(frames(2).is_some() && pointer_hidden(), "item {item}: the case itself, marked");
            // (the physics does not step)
            let hidden = (0..100).take_while(|_| (frame(&main, true), pointer_hidden()).1).count();
            let most = usize::from(KEPT_FRAMES) + usize::from(UNANSWERED_FRAMES);
            assert_eq!(hidden, most, "item {item}: hidden that many frames, then the game's own mark is up");
            step();
            assert!(frames(2).is_some() && pointer_hidden(), "item {item}: answered again, marked again");
        }
        for (state, hides) in [(1, true), (1 | 4, true), (0, false)] {
            world(HOOKSHOT, 9.0);
            fake::write_u32(CHECK + layout::HOOK_STATE.offset(), state);
            frames(100);
            assert_eq!(pointer_hidden(), hides, "the hookshot's check at {state:#x}");
            // (the hook flies: its check is not updated, and he holds it still)
            assert!((0..300).all(|_| (frame(&main, true), pointer_hidden()).1 == hides), "{state:#x}, in flight");
        }
        // (its check never updated at all)
        world(HOOKSHOT, 9.0);
        let hidden = (0..100).take_while(|_| (frame(&main, true), pointer_hidden()).1).count();
        assert_eq!(hidden, usize::from(UNANSWERED_FRAMES) - 1, "no answer since he aimed it");
    }

    #[test]
    fn a_mark_is_no_nearer_to_the_eye_than_a_metre() {
        let view = Drawn { eye: [1.0, 2.0, 3.0], right: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0] };
        let near = place(view, [1.0, 2.0, 2.5], None).unwrap();
        assert_eq!((near.at, near.away), ([1.0, 2.0, 2.0], 1.0), "pushed out along the same way");
        let far = place(view, [1.0, 2.0, 1.0], None).unwrap();
        assert_eq!((far.at, far.away), ([1.0, 2.0, 1.0], 2.0), "as it is");
        assert_eq!(place(view, view.eye, None), None, "at the eye: no way to it");
        assert_eq!(place(view, [f32::NAN, 0.0, 0.0], None), None);
    }

    /// The crash this must never have: the game's own functions for a shot's aim, called at another time than the game
    /// does, read what is not there.
    #[test]
    fn the_games_aim_check_launch_and_aim_functions_are_never_called() {
        for item in [BOW, HOOKSHOT, BOOMERANG] {
            for wall in [-2.0, 9.0, 1000.0] {
                let calls = world(item, wall);
                assert!(frames(4).is_some(), "item {item}, a wall at {wall}: marked");
                let seen = calls.borrow();
                assert!(NEVER_CALLED.iter().all(|f| !seen.contains(f)), "item {item}: {seen:x?}");
                // (every call there is: the ray query's two, and the pouch's count)
                assert!(seen.iter().all(|f| (0x8400_0000..=0x8400_0200).contains(f)), "item {item}: {seen:x?}");
            }
        }
        // (nor can one be: every call goes through a location of sites.toml, and none names them)
        let sites = include_str!("../../../sites.toml");
        for block in sites.split("[[").filter(|b| b.starts_with("location]]")) {
            for f in NEVER_CALLED {
                assert!(!block.contains(&format!("f_{f:x}\"")), "a location names f_{f:x}: {block}");
            }
        }
        for source in [include_str!("shot_mark.rs"), include_str!("shot_line.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap();
            for word in ["GameFn", "call_own", ".func()", "call::at", "call::func"] {
                assert!(!code.contains(word), "{word}: a call of the game's outside a named one");
            }
        }
    }

    /// Each thing on the way gone while a mark is drawn: none from that frame on, and back when it is back.
    #[test]
    fn a_mark_is_gone_the_frame_anything_it_is_read_from_is() {
        type Gone = (&'static str, &'static [u32], fn());
        let gone: [Gone; 7] = [
            ("the item put away mid-aim", &[BOW, HOOKSHOT, BOOMERANG], || fake::write_u32(line::LINK_DATA + 0xf84, 0)),
            ("Link gone", &[BOW, HOOKSHOT, BOOMERANG], || fake::write_u64(LINK + 0x270, 0)),
            ("Link not updated", &[BOW, HOOKSHOT, BOOMERANG], || fake::advance(300_000_000)),
            ("a load while he aims", &[BOW, HOOKSHOT, BOOMERANG], || flag_manager(true, b"Bow")),
            ("the head lets the camera go", &[BOW, HOOKSHOT, BOOMERANG], || {
                head::draw_for_tests(0, &[-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -2.0, 0.0, 0.0, -1.0, -4.0]);
            }),
            ("the aim camera gone", &[BOW, BOOMERANG], || fake::write_u64(line::CAMERA_ACTOR + 0x270, 0)),
            ("no weapon in his hands", &[BOW], || fake::write_u32(line::HELD + 0x68 + 0x10, u32::MAX)),
        ];
        for (what, items, take) in gone {
            for &item in items {
                world(item, 9.0);
                assert!(frames(3).is_some(), "item {item}: marked before");
                take();
                assert_eq!(frames(1), None, "item {item}: {what}");
                assert_eq!(frames(3), None, "item {item}: {what}, and after");
            }
        }
        // (the hookshot's check read as nothing: no mark, no guess)
        world(HOOKSHOT, 9.0);
        frames(2);
        for check in [0, 0x94, 0xdead_0000, u64::MAX - 0x95] {
            assert_eq!(held_by(check), Hook::Unknown, "a check at {check:#x}");
        }
        f32s(CHECK + layout::HOOK_END, &[f32::NAN]);
        assert_eq!(held_by(CHECK), Hook::Unknown, "an end that is no number");
    }

    #[test]
    fn a_count_that_cannot_be_told_is_left_out_and_the_mark_stays() {
        for (what, name) in [("another weapon", &b"Weapon_Range_SlingShot_2\0"[..]), ("no name", b"\0")] {
            world(BOW, 9.0);
            fake::write(FILE, name);
            assert_eq!(frames(2).expect("marked").ammo, None, "{what}");
        }
        world(BOW, 9.0);
        fake::write_u64(line::WEAPON + actors::FILE.offset(), 0);
        assert_eq!(frames(2).expect("marked").ammo, None, "a name that is not there");
        world(BOOMERANG, 9.0);
        assert_eq!(frames(2).expect("marked").ammo, None, "the boomerang shoots nothing");
    }

    /// A shooting gallery lends its shots: the count is the one the game's own mark has, never Link's own bag.
    #[test]
    fn in_a_mini_game_the_count_is_of_what_it_lent() {
        const SCREEN: u64 = MORE + 0x2000;
        let count = || frames(1).expect("marked").ammo;
        let screen = |lent: u8| {
            fake::write(SCREEN + layout::POINTER_LENT.offset(), &[lent]);
            pointer_updated(SCREEN);
        };
        world(BOW, 9.0);
        frames(2);
        assert_eq!(count(), Some(50), "no screen seen yet: his own");
        screen(0);
        assert_eq!(count(), Some(50), "no mini-game: his own");
        screen(1);
        assert_eq!(count(), Some(15), "a mini-game: what it lent");
        screen(0);
        assert_eq!(count(), Some(50), "it is over: his own again");
        // (a save loaded in the gallery: the screen goes with it, and says no more)
        screen(1);
        fake::advance(LENT_NS);
        player::seen(LINK);
        assert_eq!(count(), Some(50), "the screen gone: his own");
        // (a screen that cannot be read)
        screen(1);
        pointer_updated(0xdead_0000);
        assert_eq!(count(), Some(50), "nothing there: his own");
    }

    #[test]
    fn the_games_own_mark_is_hidden_only_while_ours_stands_in_for_it() {
        let main = MainThread::for_tests();
        world(BOW, 9.0);
        frames(2);
        assert!(pointer_hidden());
        // (between two shots he aims nothing, and the game's mark is still up)
        fake::write_u32(line::LINK_DATA + 0xf84, 0);
        frames(1);
        assert!(pointer_hidden(), "between two shots");
        flag_manager(false, b"Fishing");
        frames(1);
        assert!(!pointer_hidden(), "the fishing rod's stays");
        flag_manager(false, b"Bow");
        frames(1);
        assert!(pointer_hidden());
        assert_eq!(frame(&main, false), None);
        assert!(!pointer_hidden(), "the Reticle row off: the game's own again");
        // (the screen in the room, where the picture is flat)
        world(BOW, 9.0);
        let flat: &'static LsSettings = Box::leak(Box::new(LsSettings { headset: 1, ..LsSettings::new(1) }));
        assert!(host_sys::settings_link::apply(flat, flat));
        assert_eq!(frames(3), None);
        assert!(!pointer_hidden());
        // (a build without one of the things a mark needs)
        for gone in [
            Location::rays_execute,
            Location::shapes_execute,
            Location::shapes_sphereClassSlot,
            Location::shots_cameraHolder,
            Location::shots_cameraVtable,
            Location::shots_bowParamVtable,
        ] {
            world(BOW, 9.0);
            assert!(frames(3).is_some() && pointer_hidden());
            locations::set(gone, 0);
            assert_eq!(frames(3), None, "{gone:?}");
            assert!(!pointer_hidden(), "{gone:?}: nothing to stand in for it");
        }
    }

    /// `hideGameHud` takes the game's flat mark and its count off the screen: ours go with them.
    #[test]
    fn a_mod_that_hides_the_hud_hides_the_mark_too() {
        world(BOW, 9.0);
        assert!(frames(3).is_some());
        crate::pause::hide_hud_for_tests(true);
        assert_eq!(frames(3), None, "hidden");
        crate::pause::hide_hud_for_tests(false);
        assert_eq!(frames(1), None, "shown again: asked anew");
        assert!(frames(1).is_some(), "back with the next answer");
    }

    /// The physics steps are listened to only while a line is asked about: with the weapon away they cost a flag's load.
    #[test]
    fn the_physics_steps_are_let_go_when_nothing_is_aimed_any_more() {
        let main = MainThread::for_tests();
        let heard = rays::steps_heard_for_tests;
        for item in [BOW, BOOMERANG] {
            // (put away before an answer came, with one waiting, and after one was taken)
            for aimed in 1..=3 {
                world(item, 9.0);
                assert!(!heard(), "item {item}: nothing aimed yet");
                frames(aimed);
                assert!(heard(), "item {item}: aimed for {aimed} frames");
                game_api::RaysGame::idle(&crate::Game, &main);
                assert!(heard(), "item {item}: a mod's last ray answered, he still aims");
                fake::write_u32(line::LINK_DATA + 0xf84, 0);
                frames(1);
                assert!(!heard(), "item {item}: put away after {aimed} frames");
                assert!(rays::shot_take(&main).is_none(), "item {item}: and no answer kept");
            }
            // (the Reticle row off, or View to Screen in the room, mid-aim)
            world(item, 9.0);
            frames(2);
            frame(&main, false);
            assert!(!heard(), "item {item}: the row off");
        }
        // (the hookshot asks about no line)
        world(HOOKSHOT, 9.0);
        frames(3);
        assert!(!heard());
    }

    #[test]
    fn with_no_mark_wanted_nothing_is_read_or_asked() {
        let calls = world(BOW, 9.0);
        let main = MainThread::for_tests();
        for _ in 0..3 {
            assert_eq!(frame(&main, false), None);
            step();
        }
        assert!(calls.borrow().is_empty());
        let mark = MARK.borrow(&main);
        assert!(mark.asked.is_none() && mark.found.is_none() && !mark.hook);
    }
}
