//! Link's guard at a lock-on held down (`player.blockLockOnGuard`): with ZL held he locks on and takes his stance as
//! ever, and neither raises his shield, nor draws for it, nor (a child under a big one) crouches under it.
//!
//! His guard is not one call to refuse but four answers the game works out from his state as it goes, each at a site of
//! its own, on the thread that updates him:
//!
//! - `player.guardAnim` and `player.guardUpper`: the bit his lock-on actions set ([`layout::GUARD`]), read where his
//!   animation machine gets its inputs and where his upper body's animation is picked. The raised shield is that
//!   animation's: what blocks a hit is a mark it carries, so without it a hit lands.
//! - `player.guardDraw`: whether he draws for the guard, answered no while ZL is held. The game comes to the same
//!   answer for one more request to take his shield in hand, with ZL not held: that draw stays its own.
//! - `player.crouchGuard`: whether he crouches under his shield, asked with ZL held: read as not held there alone.
//!
//! Each site has a callback only while a block stands ([`hold`] sets and clears its owner), so with none the game pays
//! each site's flag load and nothing more. Only the register the game is about to test is changed, never its memory:
//! there is nothing to put back, and the guard is the game's again at his next update. A block only ever takes his guard
//! away. It raises none: where the game would not guard, he does not.

use core::sync::atomic::{AtomicBool, Ordering};

use game_api::LockOnGame;
use game_sites::{Handler, MainThread, SiteCx, SiteId, chain};

use crate::layout::player as layout;

/// The block's sites. One without the rest would leave him half guarding (an animation with no block, or a block with
/// none), so a build has the block only when it places them all (the API's feature `player.blockLockOnGuard`).
pub const SITES: [&str; 4] = ["player.guardAnim", "player.guardUpper", "player.guardDraw", "player.crouchGuard"];

/// Their callbacks, in [`SITES`]' order.
const CALLBACKS: [fn(&mut SiteCx<'_, '_>) -> i32; 4] = [on_anim, on_upper, on_draw, on_crouch];

#[cfg(not(any(test, feature = "fake")))]
static HELD: AtomicBool = AtomicBool::new(false);

// (a fake game's Link is its thread's, and so is his block: the tests run fake games side by side)
#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static HELD: AtomicBool = const { AtomicBool::new(false) };
}

fn with_held<R>(f: impl FnOnce(&AtomicBool) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&HELD)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        HELD.with(f)
    }
}

/// The mods hold Link's guard down from now while `held`: the main thread at the frame's serial point. His own update
/// takes it from its next one. The flag goes up before the sites' owners are set and down before they are cleared, so a
/// callback still running as the block ends changes nothing. An update of his that runs during the switch may see some
/// sites on one side of it and some on the other; his next one is whole, and nothing of it is left in the game's memory.
pub fn hold(main: &MainThread, held: bool) {
    let _ = main;
    if with_held(|h| h.load(Ordering::Relaxed)) == held {
        return;
    }
    with_held(|h| h.store(held, Ordering::Release));
    for (name, f) in SITES.iter().zip(CALLBACKS) {
        if let Some(site) = SiteId::by_name(name) {
            let _ = chain::set_owner(site, held.then_some(Handler::Fn(f)));
        }
    }
}

impl LockOnGame for crate::parts::Game {
    fn hold_guard(&self, main: &MainThread, held: bool) {
        hold(main, held);
    }
}

/// A new fake game's Link has no block held on him (the fake game, at its world's start).
#[cfg(feature = "fake")]
pub fn fake_reset() {
    with_held(|h| h.store(false, Ordering::Relaxed));
}

/// Whether the block stands for the player object at `player`: a block is held, and the object is that of a live
/// Link's: its actor's components name it back (another actor's, or a freed one's, is left alone).
fn holds(player: u64) -> bool {
    with_held(|h| h.load(Ordering::Acquire))
        && layout::PLAYER_ACTOR
            .read(player)
            .filter(|&a| a != 0)
            .and_then(|a| layout::COMPONENTS.read(a))
            .filter(|&c| c != 0)
            .and_then(|c| layout::COMPONENTS_PLAYER.read(c))
            == Some(player)
}

/// His state's flags as `player.guardAnim` and `player.guardUpper` hand them on: without his guard's bit while the
/// block stands, every other bit as it was.
#[must_use]
pub fn flags(player: u64, flags: u32) -> u32 {
    if flags & layout::GUARD != 0 && holds(player) { flags & !layout::GUARD } else { flags }
}

/// What `player.guardDraw` answers: bit 0 set (no draw) while the block stands and his target button is held, else the
/// game's own answer (the site is not the lock-on's alone).
#[must_use]
pub fn no_draw(player: u64, no: u32) -> u32 {
    if no & 1 == 0 && holds(player) && target_held(player) { no | 1 } else { no }
}

/// Whether the target button is held, as his own update reads it from the player object at `player`.
fn target_held(player: u64) -> bool {
    layout::BUTTONS
        .read(player)
        .filter(|&b| b != 0)
        .and_then(|b| layout::BUTTONS_HELD.read(b))
        .is_some_and(|b| u32::from(b) & layout::TARGET_HELD != 0)
}

/// His target button as `player.crouchGuard` hands it on: not held ([`layout::TARGET_HELD`]) while the block stands.
#[must_use]
pub fn crouch_button(player: u64, held: u32) -> u32 {
    if held & layout::TARGET_HELD != 0 && holds(player) { held & !layout::TARGET_HELD } else { held }
}

/// `player.guardAnim`: x19 his player object, w8 its flags.
fn on_anim(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let w = flags(g.x(19), g.w(8));
    g.set_w(8, w);
    0
}

/// `player.guardUpper`: x20 his player object, w8 its flags.
fn on_upper(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let w = flags(g.x(20), g.w(8));
    g.set_w(8, w);
    0
}

/// `player.guardDraw`: x22 his player object, w8 the game's answer.
fn on_draw(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let w = no_draw(g.x(22), g.w(8));
    g.set_w(8, w);
    0
}

/// `player.crouchGuard`: x8 his player object, w10 his buttons' byte.
fn on_crouch(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let w = crouch_button(g.x(8), g.w(10));
    g.set_w(10, w);
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::fake;

    const LINK: u64 = 0x1100_0000;
    const COMPONENTS: u64 = 0x1101_0000;
    const PLAYER: u64 = 0x1102_0000;
    const BUTTONS: u64 = 0x1103_0000;

    /// Link's actor, his components and his player object, each naming the next and the last naming him; ZL held.
    fn link() {
        fake::reset();
        for at in [LINK, COMPONENTS, PLAYER, BUTTONS] {
            fake::map(at, 0x2000);
        }
        fake::write_u64(LINK + layout::COMPONENTS.offset(), COMPONENTS);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_PLAYER.offset(), PLAYER);
        fake::write_u64(PLAYER + layout::PLAYER_ACTOR.offset(), LINK);
        fake::write_u64(PLAYER + layout::BUTTONS.offset(), BUTTONS);
        zl(true);
    }

    /// His target button held or not, every other button of its byte held.
    fn zl(held: bool) {
        let b: u8 = if held { 0xff } else { 0xfb };
        fake::write(BUTTONS + layout::BUTTONS_HELD.offset(), &[b]);
    }

    /// The site hit as the lifted code hits it (its owner, if it has one), its player object in `x`, `value` in `w`:
    /// what `w` holds after it. Every other register is as it was.
    fn hit(site: &str, x: usize, w: usize, player: u64, value: u32) -> u32 {
        let mut regs = guest::Ctx::zeroed();
        for (i, r) in regs.x.iter_mut().enumerate() {
            *r = 0x5a00 + i as u64;
        }
        regs.x[x] = player;
        regs.x[w] = u64::from(value);
        let before = regs.x;
        let id = SiteId::by_name(site).expect("a site of the table");
        assert_eq!(chain::fake_hit(id, &mut regs), 0, "{site}: a data site, the game's code goes on");
        for (i, (a, b)) in before.iter().zip(regs.x.iter()).enumerate() {
            assert!(i == w || a == b, "{site}: x{i} changed");
        }
        u32::try_from(regs.x[w]).expect("a W register's value")
    }

    /// One test for the owners: they are the process's, and the tests run side by side.
    #[test]
    fn his_guard_is_held_down_at_every_site_only_while_the_block_stands() {
        link();
        let main = MainThread::for_tests();
        let other = PLAYER + 0x1000; // (no actor of its own: not his player object)
        let game = |when: &str| {
            for (site, x) in [("player.guardAnim", 19), ("player.guardUpper", 20)] {
                for v in [0, layout::GUARD, u32::MAX] {
                    assert_eq!(hit(site, x, 8, PLAYER, v), v, "{when}: {site} is the game's");
                }
            }
            for v in [0, 1, 0xfe] {
                assert_eq!(hit("player.guardDraw", 22, 8, PLAYER, v), v, "{when}: the draw is the game's");
                assert_eq!(hit("player.crouchGuard", 8, 10, PLAYER, v | 4), v | 4, "{when}: the crouch is the game's");
            }
        };
        game("no block yet");
        hold(&main, true);
        for (site, x) in [("player.guardAnim", 19), ("player.guardUpper", 20)] {
            assert_eq!(hit(site, x, 8, PLAYER, u32::MAX), !layout::GUARD, "{site}: his guard's bit alone goes");
            assert_eq!(hit(site, x, 8, PLAYER, 0), 0, "{site}: never raised");
            assert_eq!(hit(site, x, 8, other, u32::MAX), u32::MAX, "{site}: another's object is left alone");
        }
        assert_eq!(hit("player.guardDraw", 22, 8, PLAYER, 0xfe), 0xff, "no draw, the other bits as they were");
        assert_eq!(hit("player.guardDraw", 22, 8, PLAYER, 1), 1, "the game's own no stays");
        assert_eq!(hit("player.guardDraw", 22, 8, other, 0), 0, "another's object is left alone");
        zl(false);
        assert_eq!(hit("player.guardDraw", 22, 8, PLAYER, 0xfe), 0xfe, "ZL not held: a draw that is not the guard's");
        zl(true);
        for nowhere in [0, 0x1200_0000] {
            fake::write_u64(PLAYER + layout::BUTTONS.offset(), nowhere);
            assert_eq!(hit("player.guardDraw", 22, 8, PLAYER, 0xfe), 0xfe, "no buttons at {nowhere:#x}: left alone");
        }
        fake::write_u64(PLAYER + layout::BUTTONS.offset(), BUTTONS);
        assert_eq!(hit("player.crouchGuard", 8, 10, PLAYER, 0xff), 0xfb, "the target button alone reads not held");
        assert_eq!(hit("player.crouchGuard", 8, 10, other, 0xff), 0xff, "another's object is left alone");
        // (his actor gone: the object names no one, or an actor whose components name another)
        fake::write_u64(PLAYER + layout::PLAYER_ACTOR.offset(), 0);
        assert_eq!(hit("player.guardAnim", 19, 8, PLAYER, u32::MAX), u32::MAX, "no actor: left alone");
        fake::write_u64(PLAYER + layout::PLAYER_ACTOR.offset(), LINK);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_PLAYER.offset(), other);
        assert_eq!(hit("player.guardAnim", 19, 8, PLAYER, u32::MAX), u32::MAX, "another's now: left alone");
        fake::write_u64(COMPONENTS + layout::COMPONENTS_PLAYER.offset(), PLAYER);
        // (held again, as the service asks every frame: the sites are not touched, so an owner taken away stays away)
        let anim = SiteId::by_name("player.guardAnim").expect("a site of the table");
        let _ = chain::set_owner(anim, None);
        hold(&main, true);
        assert_eq!(hit("player.guardAnim", 19, 8, PLAYER, u32::MAX), u32::MAX, "held again: no owner is set");
        let _ = chain::set_owner(anim, Some(Handler::Fn(on_anim)));
        assert_eq!(hit("player.guardAnim", 19, 8, PLAYER, u32::MAX), !layout::GUARD);
        hold(&main, false);
        game("released");
        // (a callback the release caught running: the flag is down, so it changes nothing)
        let mut regs = guest::Ctx::zeroed();
        (regs.x[19], regs.x[8]) = (PLAYER, u64::from(layout::GUARD));
        assert_eq!(Handler::Fn(on_anim).run_for_test(anim, &mut regs), 0);
        assert_eq!(regs.x[8], u64::from(layout::GUARD), "after the release, the game's");
    }
}
