//! The game's own screen effects softened or turned off for the mods (`longshot/gfx`'s `setPost`): the vignette, the
//! blur of what is out of focus, the blur at the picture's edges, and the dark that closes in on defeat. What was read
//! of the game: docs/dev/reference/post-effects.md.
//!
//! One [`Factors`], the product of every mod's (the API composes them), from 1, the game's own effect, to 0, none.
//! The game's own data is never written:
//!
//! - `postfx.settings` ([`on_settings`]): the depth of field draw, which draws the edge blur and the vignette too, has
//!   loaded the settings it draws a view with. It is given a copy with the strengths changed, and the copy the programs
//!   the game itself picks for those strengths: an effect at 0 is left out by the game's own choice.
//! - `postfx.defeat` ([`on_defeat`]): the dark filter's strength, on its way to the last shader.
//!
//! The two callbacks are on their sites only while a factor of theirs is not 1: with no mod asking, a site is the test
//! of its flag. The player's Depth of field Off returns before every one of these but the defeat's (`dof.enable`), so no
//! mod turns on what the player turned off.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use game_sites::chain::{self, HandlerHandle};
use game_sites::{Handler, SiteCx, SiteFn, SiteId};
use guest::GuestCtx;

use crate::layout::postfx as at;
use crate::locations::Location;
use crate::{call, lock, mem};

/// The settings' site.
const SETTINGS: &str = "postfx.settings";
/// The defeat's dark filter's.
const DEFEAT: &str = "postfx.defeat";
/// Every site the effects need: without one, a factor would be taken and do nothing in some scene.
pub const SITES: &[&str] = &[SETTINGS, DEFEAT];
/// The least a factor over 0 is: as good as nothing of the effect. It is not 0, which is another picture: a depth blur of
/// 0 leaves the edge blur whole, and a small one weakens it.
const LEAST: f32 = 0.001;

/// How much of each effect is left: 1, the game's own, to 0, none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Factors {
    /// The darkened corners.
    pub vignette: f32,
    /// The blur of what is out of focus.
    pub depth_blur: f32,
    /// The blur at the picture's edges.
    pub edge_blur: f32,
    /// The dark that closes in on defeat.
    pub defeat_filter: f32,
}

impl Factors {
    /// The game's own effects.
    pub const OWN: Self = Self { vignette: 1.0, depth_blur: 1.0, edge_blur: 1.0, defeat_filter: 1.0 };

    /// Both together: each effect as far down as one takes it of what the other leaves.
    #[must_use]
    pub fn times(self, o: Self) -> Self {
        Self {
            vignette: self.vignette * o.vignette,
            depth_blur: self.depth_blur * o.depth_blur,
            edge_blur: self.edge_blur * o.edge_blur,
            defeat_filter: self.defeat_filter * o.defeat_filter,
        }
    }

    fn each(self, f: impl Fn(f32) -> f32) -> Self {
        Self {
            vignette: f(self.vignette),
            depth_blur: f(self.depth_blur),
            edge_blur: f(self.edge_blur),
            defeat_filter: f(self.defeat_filter),
        }
    }
}

/// The factors as the sites read them, a float's bits each. One load an effect: a frame whose view reads one effect's
/// before a change and another's after it shows nothing a frame of either would not.
static NOW: [AtomicU32; 4] = [const { AtomicU32::new(0x3f80_0000) }; 4];

/// What the game draws with now: the last [`set`].
#[must_use]
pub fn now() -> Factors {
    let [vignette, depth_blur, edge_blur, defeat_filter] =
        std::array::from_fn(|i| f32::from_bits(NOW[i].load(Ordering::Relaxed)));
    Factors { vignette, depth_blur, edge_blur, defeat_filter }
}

/// The two callbacks' handles while they are on their sites.
struct On {
    settings: Option<HandlerHandle>,
    defeat: Option<HandlerHandle>,
}
static ON: Mutex<On> = Mutex::new(On { settings: None, defeat: None });

/// Whether this build places every site, and names what picks the programs.
#[must_use]
pub fn available() -> bool {
    SITES.iter().all(|s| game_sites::placed(s)) && Location::postfx_programs.func().is_some()
}

/// The effects from the next frame on (main thread): the product of every mod's factors, each 0 to 1.
pub fn set(f: Factors) {
    let f = f.each(|k| if k > 0.0 { k.clamp(LEAST, 1.0) } else { 0.0 });
    let mut on = lock(&ON);
    for (cell, k) in NOW.iter().zip([f.vignette, f.depth_blur, f.edge_blur, f.defeat_filter]) {
        cell.store(k.to_bits(), Ordering::Relaxed);
    }
    put(&mut on.settings, SETTINGS, on_settings, f.vignette.min(f.depth_blur).min(f.edge_blur) < 1.0);
    put(&mut on.defeat, DEFEAT, on_defeat, f.defeat_filter < 1.0);
}

/// A callback put on its site or taken off it, when `want` is not how it is.
fn put(have: &mut Option<HandlerHandle>, site: &'static str, f: SiteFn, want: bool) {
    if want && have.is_none() {
        *have = SiteId::by_name(site).and_then(|s| chain::add(s, 0, Handler::Fn(f)).ok());
        if have.is_none() {
            kept_own(&format!("{site} has no room for another handler"));
        }
    } else if !want && let Some(h) = have.take() {
        chain::remove(h);
    }
}

// ---- the depth of field draw's settings ----

type Block = [u8; at::BLOCK_SIZE];

fn get(b: &Block, off: usize) -> f32 {
    f32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn put_f32(b: &mut Block, off: usize, v: f32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// A view's settings with the factors in them: `false` when nothing the view shows is changed.
fn soften(b: &mut Block, f: Factors) -> bool {
    let vignette = vignette(b, f.vignette);
    let edge = edge_blur(b, f.edge_blur);
    if f.depth_blur <= 0.0 && b[at::EDGE_ON] != 0 && get(b, at::DEPTH_LEVEL) > 0.0 {
        no_depth_blur_beside_the_edge_s(b);
        return true;
    }
    let depth = f.depth_blur < 1.0
        && [at::DEPTH_LEVEL, at::DEPTH_LEVEL_OTHER].map(|off| depth_blur(b, off, f.depth_blur)).contains(&true);
    vignette || edge || depth
}

/// The vignette `k` of the way from nothing: its colour toward the one that leaves the picture as it is, which its way
/// of being laid over the picture decides.
fn vignette(b: &mut Block, k: f32) -> bool {
    if k >= 1.0 || b[at::VIGNETTE_ON] == 0 {
        return false;
    }
    if k <= 0.0 {
        b[at::VIGNETTE_ON] = 0;
        return true;
    }
    let color = |i: usize| at::VIGNETTE_COLOR + 4 * i;
    let blend = &b[at::VIGNETTE_BLEND..at::VIGNETTE_BLEND + 4];
    match i32::from_le_bytes([blend[0], blend[1], blend[2], blend[3]]) {
        // (mixed or added by its alpha: none at 0)
        0 | 1 => put_f32(b, color(3), get(b, color(3)) * k),
        // (multiplied: none at white)
        2 => (0..3).for_each(|i| put_f32(b, color(i), 1.0 - (1.0 - get(b, color(i))) * k)),
        // (screened: none at black)
        3 => (0..3).for_each(|i| put_f32(b, color(i), get(b, color(i)) * k)),
        _ => return false,
    }
    true
}

fn edge_blur(b: &mut Block, k: f32) -> bool {
    if k >= 1.0 || b[at::EDGE_ON] == 0 {
        return false;
    }
    if k <= 0.0 {
        b[at::EDGE_ON] = 0;
    } else {
        // (the game holds it to 0..1 itself: a strength past 1 would else not move until k brought it under)
        put_f32(b, at::EDGE_STRENGTH, get(b, at::EDGE_STRENGTH).clamp(0.0, 1.0) * k);
    }
    true
}

/// A strength in halvings of the picture, `v`: a blur 2^v pixels wide where a sharp picture's is 1, so half the blur is
/// half of what is over that 1. At 0 the game draws no depth blur.
fn depth_blur(b: &mut Block, off: usize, k: f32) -> bool {
    let v = get(b, off);
    if v.is_nan() || v <= 0.0 {
        return false;
    }
    // (no picture has 64 halvings: past them 2^v would not hold in a float)
    let left = if k <= 0.0 { 0.0 } else { (k * (v.min(64.0).exp2() - 1.0)).ln_1p() / std::f32::consts::LN_2 };
    put_f32(b, off, left);
    true
}

/// No depth blur in a view that keeps its edge blur. The edge blur is made of the depth blur's softened pictures, as soft
/// as its strength says, so that strength stays and nothing is near or far enough to be blurred: the two switches off.
/// [`at::DEPTH_LEVEL_OTHER`] stays too: it only goes into those pictures, never into the blend that the switches decide.
fn no_depth_blur_beside_the_edge_s(b: &mut Block) {
    (b[at::NEAR_ON], b[at::FAR_ON]) = (0, 0);
}

/// The copies' room: more than the views a frame draws, on every thread that may draw one (6 seen at most).
const COPIES: usize = 32;
/// A copy's room, on a 16-byte step.
const COPY_SIZE: u64 = (at::BLOCK_SIZE as u64).next_multiple_of(16);
/// A copy not used for this many presents may be another draw's: its draw ended long before.
const COPY_KEPT: i64 = 120;

/// The copies in guest memory, each of one draw's at a time. A draw is known by its record, which is on its thread's
/// stack for as long as it runs: two at once are never the same, and a later one there is after the first has ended.
struct Copies {
    /// Where the first is, 0 before the first is asked for.
    base: u64,
    /// Each one's draw (0: none yet) and the present it was last used in.
    used: [(u64, i64); COPIES],
}
static COPY: Mutex<Copies> = Mutex::new(Copies { base: 0, used: [(0, 0); COPIES] });

impl Copies {
    /// The place for `draw`'s copy at present `now`: its own, else the one unused longest, `None` while all are in use.
    fn place(&mut self, draw: u64, now: i64) -> Option<usize> {
        let i = self.used.iter().position(|u| u.0 == draw).or_else(|| {
            let (i, u) = self.used.iter().enumerate().min_by_key(|(_, u)| if u.0 == 0 { i64::MIN } else { u.1 })?;
            (u.0 == 0 || now - u.1 > COPY_KEPT).then_some(i)
        })?;
        self.used[i] = (draw, now);
        Some(i)
    }

    fn room(&mut self, draw: u64, now: i64) -> Option<u64> {
        if self.base == 0 {
            self.base = host_sys::mem::sys_alloc(COPY_SIZE * COPIES as u64, 16)?;
        }
        Some(self.base + self.place(draw, now)? as u64 * COPY_SIZE)
    }
}

/// `postfx.settings`: the draw goes on with a changed copy of its settings, when the factors change any of them.
fn on_settings(cx: &mut SiteCx<'_, '_>) -> i32 {
    let answer = cx.next();
    let g = cx.guest();
    let (draw, own) = (g.x(at::DRAW_REG), g.x(at::SETTINGS_REG));
    if let Some(copy) = changed_copy(g, draw, own, now())
        && at::DRAW_SETTINGS.write(draw, copy)
    {
        g.set_x(at::SETTINGS_REG, copy);
    }
    answer
}

/// The copy the draw goes on with, its programs picked; `None`: it goes on with the game's own.
fn changed_copy(g: &mut GuestCtx<'_>, draw: u64, own: u64, f: Factors) -> Option<u64> {
    let mut b = [0; at::BLOCK_SIZE];
    if !mem::read_bytes(own, 0, &mut b) || !soften(&mut b, f) {
        return None;
    }
    let room = lock(&COPY).room(draw, host_sys::time::present_count());
    let Some(copy) = room.filter(|&c| mem::write_bytes(c, 0, &b)) else {
        kept_own("no room for a copy of the settings");
        return None;
    };
    // (no lock is held here: the call may wait for a core)
    if let Err(e) = call::at(g, Location::postfx_programs, &[copy]) {
        kept_own(&e.to_string());
        return None;
    }
    Some(copy)
}

/// The game's own effects drawn though a mod asked: said once (a mod that fades one calls `set` each frame).
fn kept_own(why: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        host_sys::log::warn(&format!("gfx.setPost: the game's own effects stay: {why}"));
    }
}

// ---- the dark on defeat ----

/// `postfx.defeat`: the dark filter's strength scaled, and the filter off at 0 (the shader it has without it).
fn on_defeat(cx: &mut SiteCx<'_, '_>) -> i32 {
    let answer = cx.next();
    let k = now().defeat_filter;
    let g = cx.guest();
    g.set_vreg_f32(at::DEFEAT_STRENGTH_REG, g.vreg_f32(at::DEFEAT_STRENGTH_REG) * k);
    if k <= 0.0 {
        g.set_w(at::DEFEAT_ON_REG, 0);
    }
    answer
}

#[cfg(test)]
mod tests;
