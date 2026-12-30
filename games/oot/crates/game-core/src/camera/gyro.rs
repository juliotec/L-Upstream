//! The custom gyro on the player camera (the Motion page's Motion style on Custom). The host gathers the controller's turn
//! (host/gyro_aim.c, through [`host_sys::gyro`]); this adds it to the game's camera stick.
//!
//! The camera's input update holds the processed stick in s1 (across) and s0 (up) before its first store (+0x538 and +0x53c
//! of its object: `camera.gyroStick`). The turn goes in there, so it passes through the game's own inversion, idle test,
//! camera speed and the aiming that turns Link with the stick, as the right stick's own part does. A processed stick of 1
//! turns the camera 1 degree up, or 1.78 degrees sideways, each 60 Hz frame, times the frames the engine steps (its global
//! step, 60 / its rate, or the frame's own time above a 60 cap) and times the Camera speed row: the turn is divided by both,
//! so a degree of the controller turns the same angle at every frame rate and camera speed.
//!
//! `camera.gyroActivity` is the same update's last store of its flags: a slow turn of the controller stays under the game's
//! idle threshold, and an update the gyro moved in is not idle.

use std::cell::Cell;
use std::sync::atomic::{AtomicI64, Ordering};

use game_sites::SiteCx;
use guest::GuestCtx;
use host_sys::gyro::{self, Counts};

use crate::layout::camera::input as layout;
use crate::locations::Location;
use crate::mem;

/// A processed stick of 1, degrees sideways a frame (1 up).
const DEG_PER_STICK_X: f64 = 1.78;

thread_local! {
    /// The gyro moved the camera in the input update under way on this thread.
    static MOVED: Cell<bool> = const { Cell::new(false) };
}

/// The build's named places.
#[derive(Debug, Clone, Copy)]
struct Places {
    actor_manager: u64,
    link_class: u64,
    global_step: u64,
}

impl Places {
    /// `None` in a build without one of them: the gyro then turns no camera.
    fn get() -> Option<Self> {
        let at = Self {
            actor_manager: Location::camera_gyroActorManager.addr(),
            link_class: Location::camera_gyroLinkClass.addr(),
            global_step: Location::camera_gyroGlobalStep.addr(),
        };
        (at.actor_manager != 0 && at.link_class != 0 && at.global_step != 0).then_some(at)
    }

    /// The controlled Link, his class checked.
    fn link(&self) -> Option<u64> {
        let link = layout::TO_LINK.iter().try_fold(self.actor_manager, |p, &off| mem::read_ptr(p, off))?;
        (mem::read_ptr(link, 0)? == self.link_class).then_some(link)
    }
}

/// `camera.gyroStick`.
pub(crate) fn on_stick(cx: &mut SiteCx<'_, '_>) -> i32 {
    MOVED.set(false);
    let g = cx.guest();
    let places = Places::get();
    let allowed = places.as_ref().is_some_and(|at| match gyro::counts() {
        Counts::No => false,
        Counts::Always => true,
        Counts::Aiming => aims(at, g.x(layout::OBJECT_REG)),
    });
    // (asked at every update: the host gathers by it)
    let turn = gyro::take(allowed);
    if let (Some(at), Some(turn)) = (places, turn)
        && add(g, turn, at.global_step, crate::video::camera_scale())
    {
        MOVED.set(true);
        gyro::turned();
    }
    0
}

/// `camera.gyroActivity`.
pub(crate) fn on_activity(cx: &mut SiteCx<'_, '_>) -> i32 {
    if MOVED.replace(false) {
        let g = cx.guest();
        g.set_x(layout::IDLE_REG, g.x(layout::IDLE_REG) & !layout::IDLE);
    }
    0
}

/// Whether the game aims now, by the camera's input object and Link; a change is logged.
fn aims(at: &Places, object: u64) -> bool {
    static LAST: AtomicI64 = AtomicI64::new(-1);
    let link = at.link();
    let of = |f: mem::Field<u32>| link.and_then(|l| f.read(l)).unwrap_or(0);
    let item = of(layout::LINK_ITEM);
    let aiming = aiming(layout::SETTINGS.read(object).unwrap_or(0), item, of(layout::LINK_FISHING));
    if LAST.swap(i64::from(aiming), Ordering::Relaxed) != i64::from(aiming) {
        let what = if aiming { "the game aims: the custom gyro turns the camera" } else { "no aim" };
        host_sys::log::info(&format!("gyro: {what} (Link's item in use {item})"));
    }
    aiming
}

fn aiming(settings: u64, item: u32, fishing: u32) -> bool {
    settings & layout::SETTINGS_AIMING != 0
        || matches!(item, 3..=5)
        || fishing & layout::FISHING_AIM == layout::FISHING_AIM
}

/// Adds `turn` (degrees right and up) to the processed stick; `false` while the camera takes no input.
fn add(g: &mut GuestCtx<'_>, turn: [f64; 2], global_step: u64, speed: f32) -> bool {
    let paused = layout::RESET_TIMER.read(g.x(layout::OBJECT_REG)).is_some_and(|t| t > 0.0);
    if g.x(layout::FLAGS_REG) & 1 != 0 || paused {
        return false;
    }
    let step = mem::read::<f32>(global_step, 0).filter(|s| *s > 0.0 && *s < 16.0).unwrap_or(1.0);
    let per = f64::from(step) * f64::from(speed);
    let sticks = [turn[0] / DEG_PER_STICK_X / per, turn[1] / per];
    for (vreg, by) in layout::STICK_VREGS.into_iter().zip(sticks) {
        #[allow(clippy::cast_possible_truncation, reason = "the stick is an f32")]
        g.set_vreg_f32(vreg, g.vreg_f32(vreg) + by as f32);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::fake;

    const OBJECT: u64 = 0x9000_0000;
    const STEP: u64 = 0x9000_1000;
    const MANAGER: u64 = 0x9000_2000;
    const CLASS: u64 = 0x8f00_0000;

    fn ctx() -> guest::Ctx {
        let mut raw = guest::Ctx::zeroed();
        raw.x[layout::OBJECT_REG] = OBJECT;
        raw.vreg[1] = [u64::from(0.25f32.to_bits()), 7];
        raw.vreg[0] = [u64::from((-0.5f32).to_bits()), 7];
        raw
    }

    fn world(step: f32) {
        fake::reset();
        fake::map(OBJECT, 0x8000);
        fake::write(STEP, &step.to_le_bytes());
    }

    fn sticks(raw: &guest::Ctx) -> [f32; 2] {
        layout::STICK_VREGS.map(|v| f32::from_bits(raw.vreg[v][0] as u32))
    }

    /// The same angle at every rate and camera speed: a stick of 1 is 1.78 degrees across and 1 up a step.
    #[test]
    fn a_turn_is_the_same_angle_at_every_rate_and_speed() {
        for (step, speed, want) in [(1.0, 1.0, [1.25, 1.5]), (2.0, 1.0, [0.75, 0.5]), (0.5, 4.0, [0.75, 0.5])] {
            world(step);
            let mut raw = ctx();
            assert!(add(&mut GuestCtx::new(&mut raw), [1.78, 2.0], STEP, speed));
            assert_eq!(sticks(&raw), want, "step {step}, speed {speed}");
            assert_eq!((raw.vreg[0][1], raw.vreg[1][1]), (0, 0), "as the lift writes an s register");
        }
        // (a step that is none is one frame's)
        for step in [0.0, -1.0, 16.0, f32::NAN, f32::INFINITY] {
            world(step);
            let mut raw = ctx();
            assert!(add(&mut GuestCtx::new(&mut raw), [1.78, 2.0], STEP, 1.0));
            assert_eq!(sticks(&raw), [1.25, 1.5], "step {step}");
        }
    }

    #[test]
    fn a_camera_that_takes_no_input_is_not_turned() {
        world(1.0);
        let mut raw = ctx();
        raw.x[layout::FLAGS_REG] = 1;
        assert!(!add(&mut GuestCtx::new(&mut raw), [1.0, 1.0], STEP, 1.0));
        raw.x[layout::FLAGS_REG] = 2;
        fake::write(OBJECT + 0x5e0, &3.0f32.to_le_bytes());
        assert!(!add(&mut GuestCtx::new(&mut raw), [1.0, 1.0], STEP, 1.0), "the pause after a camera reset");
        assert_eq!(sticks(&raw), [0.25, -0.5]);
    }

    #[test]
    fn the_aims_are_the_items_and_the_rods() {
        assert!(aiming(1 << 32, 0, 0), "the hookshot's camera");
        for (item, aims) in [(0, false), (1, false), (2, false), (3, true), (4, true), (5, true), (6, false)] {
            assert_eq!(aiming(0, item, 0), aims, "item {item}: a sword's swing is no aim");
        }
        assert!(!aiming(1 << 30 | 1 << 47, 0, 0), "a shot's moment, a lock-on");
        assert!(!aiming(0, 0, 0x400) && !aiming(0, 0, 0x0100_0000), "the rod held, or ZR without it");
        assert!(aiming(0, 0, 0x0100_0400), "the rod's cast aimed");
    }

    #[test]
    fn link_is_found_by_the_chain_and_his_class() {
        world(1.0);
        let at = Places { actor_manager: MANAGER, link_class: CLASS, global_step: STEP };
        assert_eq!(at.link(), None);
        // ([[[[[[slot]]+0x470]+0x18]+0x270]+0x358], as seen in the game: written out, not from the layout's list)
        let [holder, manager, a, b, c, from] = [1, 2, 3, 4, 5, 6].map(|i| MANAGER + 0x800 * i);
        fake::write_u64(MANAGER, holder);
        fake::write_u64(holder, manager);
        fake::write_u64(manager + 0x470, a);
        fake::write_u64(a + 0x18, b);
        fake::write_u64(b + 0x270, c);
        fake::write_u64(c + 0x358, from);
        assert_eq!(at.link(), None, "of no class");
        fake::write_u64(from, CLASS + 8);
        assert_eq!(at.link(), None, "of another class");
        fake::write_u64(from, CLASS);
        assert_eq!(at.link(), Some(from));
        assert!(!aims(&at, OBJECT));
        fake::write_u32(from + 0xf84, 3);
        assert!(aims(&at, OBJECT));
    }
}
