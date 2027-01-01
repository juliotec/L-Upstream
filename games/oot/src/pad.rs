//! What the game's own controls make of a read of the controller ([`CODE`](super::CODE)'s `pad`).
//!
//! The order is part of the rules, each reading what the ones before it left:
//!
//! 1. **Invert aiming**, by the ZR the game is given.
//! 2. **Double-tap to fly**: two presses of Jump take off or land, and the one that lands is kept from the game.
//! 3. **The free camera**, else **the flight**, takes its buttons and sticks from the game.
//! 4. **Sprint**, from the buttons left.
//! 5. **The Hookshot's** squeeze to fire and let go to cancel. Last: it lets go of ZR and presses the cancel button, which
//!    nothing before it may take for the player's.
//!
//! What comes before them (Toggles, the In play controls, the item row) and after (the mods' controller, the ocarina's
//! notes) is the host's (`host/nn_hid.c` `npad_states`).

use std::sync::{Mutex, PoisonError};

use crate::pad::{PadRead, RowPlay, Rows};
use game_core::controls::{self, Role};
use game_core::triggers::{Assist, Give, Item, Read};
use game_core::video::{NoteWait, note_wait, note_wait_poll};
use game_core::{debug, menus, triggers};
use host_sys::settings_link;
use sysmod_sprint_walk::{Blocked, InputRead};

const L: u64 = 1 << 6;
const R: u64 = 1 << 7;
const ZR: u64 = 1 << 9;

/// Two presses of Jump within this are a double tap.
const DOUBLE_TAP_NS: i64 = 300_000_000;

/// The ocarina's five note controls, while it waits for the note buttons.
pub const NOTES: RowPlay = RowPlay {
    rows: &[("note_l", "l"), ("note_r", "r"), ("note_a", "a"), ("note_y", "y"), ("note_x", "x")],
    waits: || note_wait() == NoteWait::Buttons,
    poll: || note_wait_poll() == NoteWait::Buttons,
    read: game_core::ocarina::notes,
};

/// `None`: a replay gives the game this frame, and the player's read counts for nothing.
pub fn read(pad: Option<&mut PadRead>, rows: Rows) {
    static RULES: Mutex<Rules> = Mutex::new(Rules::new());
    let mut rules = RULES.lock().unwrap_or_else(PoisonError::into_inner);
    match pad {
        Some(pad) => rules.apply(pad, rows),
        // (or a ZR held before it would be let go after it, which cancels the aim)
        None => rules.hookshot = None,
    }
}

/// What the rules keep from one read to the next.
struct Rules {
    tap: DoubleTap,
    /// [`PadRead::sprint_resets`] at the last read.
    sprint_resets: u32,
    /// The Hookshot's assist, and the button its cancel presses while it does.
    hookshot: Option<(Assist, Option<u64>)>,
}

impl Rules {
    const fn new() -> Self {
        Self { tap: DoubleTap::new(), sprint_resets: 0, hookshot: None }
    }

    fn apply(&mut self, pad: &mut PadRead, rows: Rows) {
        invert_aim(pad);
        let on = |key| (rows.get)(key) != 0;
        let cheats = on("debug_tools");
        let camera = cheats && on("free_camera");
        let flying = self.tap.flying(pad, rows, cheats && !camera);
        // (a menu of the game's has its own use for L, R, Back and the sticks, and the ocarina for its notes and Cancel)
        pad.own_menu = menus::up_now();
        if camera && !pad.menu_open && !pad.own_menu {
            fly_camera(pad);
        } else if flying && !pad.menu_open && note_wait() == NoteWait::Off && !pad.own_menu {
            fly(pad);
        }
        pad.buttons = sysmod_sprint_walk::input(self.sprint(pad));
        self.hookshot(pad);
    }

    /// Sprint's read (`games/oot/mods/sprint-walk`, which holds the game's dash input and never touches A).
    fn sprint(&mut self, pad: &PadRead) -> InputRead {
        let reset = std::mem::replace(&mut self.sprint_resets, pad.sprint_resets) != pad.sprint_resets;
        let down = pad.sprint && pad.sprint_down;
        let toggle = pad.sprint && pad.sprint_toggle;
        let mut blocked = 0;
        // (a script's own Sprint counts though it keeps the player's out)
        if pad.menu_open || note_wait() == NoteWait::Buttons || (pad.script && !down) {
            blocked |= Blocked::BLOCKED;
        }
        if toggle && pad.away {
            blocked |= Blocked::AWAY;
        }
        if pad.pause {
            blocked |= Blocked::PAUSE;
        }
        InputRead {
            buttons: pad.buttons,
            on: pad.sprint,
            down,
            l3: down && pad.sprint_l3,
            toggle,
            reset,
            blocked: Blocked(blocked),
        }
    }

    fn hookshot(&mut self, pad: &mut PadRead) {
        let (deep_fire, cancel) =
            settings_link::now().map_or((false, false), |s| (s.hookshot_deep_fire != 0, s.hookshot_cancel != 0));
        if pad.menu_open || pad.zr_lost || !(deep_fire || cancel) {
            self.hookshot = None;
            return;
        }
        let read = Read {
            now_ns: host_sys::time::now_ns(),
            hookshot: triggers::read().is_some_and(|a| a.item == Item::AimTool),
            pull: pad.zr_pull.clamp(0, 1000).unsigned_abs(),
            zr: pad.buttons & ZR != 0,
            deep_fire,
            cancel,
        };
        let (assist, pressing) = self.hookshot.get_or_insert_with(|| (Assist::default(), None));
        let give = assist.apply(read);
        if give != Give::CancelPress {
            *pressing = None;
        }
        match give {
            Give::Own => {}
            Give::LetGo => pad.buttons &= !ZR,
            // (one cancel presses one button, whatever becomes of Swap Jump Controls meanwhile)
            Give::CancelPress => {
                pad.buttons |= ZR | *pressing.get_or_insert_with(|| controls::button(Role::Cancel));
            }
            Give::CancelEnd => pad.buttons |= ZR,
        }
    }
}

/// While ZR holds a slingshot, bow, hookshot or longshot, the right stick goes as Invert aiming's rows say: 0 Same as
/// camera, 1 Off, 2 On. The gamepads' stick comes with Invert camera in it, so it turns where the two differ. An axis a
/// mouse, a key or a script has moved past theirs is left as it is.
fn invert_aim(pad: &mut PadRead) {
    let Some(s) = settings_link::now() else { return };
    let rows = [(s.invert_aim_x, s.invert_camera_x), (s.invert_aim_y, s.invert_camera_y)];
    if rows.iter().all(|&(aim, _)| aim == 0)
        || pad.buttons & ZR == 0
        || !triggers::read().is_some_and(|a| matches!(a.item, Item::Bow | Item::AimTool))
    {
        return;
    }
    for ((aim, camera), (given, &pads)) in rows.into_iter().zip(pad.stick[2..].iter_mut().zip(&pad.pads_right)) {
        if aim != 0 && (aim == 2) != (camera != 0) && *given == pads {
            *given = -*given;
        }
    }
}

/// Double-tap to fly: a row of its own, since a double press in play is easy to make by accident.
struct DoubleTap {
    first: Option<i64>,
    held: bool,
    /// The press that landed, kept from the game until it is let go.
    landing: bool,
}

impl DoubleTap {
    const fn new() -> Self {
        Self { first: None, held: false, landing: false }
    }

    /// Whether Link flies, by the shortcut or by the No-clip flight row itself. `may`: the cheats are on, and not the free
    /// camera.
    fn flying(&mut self, pad: &mut PadRead, rows: Rows, may: bool) -> bool {
        const FLIGHT: &str = "no-clip_flight";
        let mut flying = may && (rows.get)(FLIGHT) != 0;
        if !may
            || (rows.get)("double-tap_to_fly") == 0
            || pad.menu_open
            || note_wait() != NoteWait::Off
            || !debug::flight_shortcut_ready()
            || !pad.front
        {
            // (a press held through it is not the first of two)
            *self = Self { first: None, held: true, landing: false };
            return flying;
        }
        let jump = controls::button(Role::Jump);
        let down = pad.buttons & jump != 0;
        if down && !self.held {
            let now = host_sys::time::now_ns();
            if self.first.is_some_and(|first| now - first <= DOUBLE_TAP_NS) {
                flying = !flying;
                (rows.set)(FLIGHT, flying.into());
                let state = if flying { "on" } else { "off" };
                host_sys::log::info(&format!("hid: double-tap of Jump: no-clip flight {state}"));
                self.first = None;
                self.landing = !flying;
            } else {
                self.first = Some(now);
            }
        } else if !down {
            self.landing = false;
        }
        self.held = down;
        if self.landing {
            pad.buttons &= !jump;
        }
        flying
    }
}

/// The sticks, `axes` of them, as a cheat's input has them: 16 bits each.
fn packed(axes: &[i32]) -> u64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // (an axis is an i16's)
    axes.iter().rev().fold(0, |all, &axis| all << 16 | u64::from(axis as u16))
}

/// The free camera: the sticks turn and move it, L and R are its height.
fn fly_camera(pad: &mut PadRead) {
    pad.camera = packed(&pad.stick);
    pad.camera_height = i32::from(pad.buttons & R != 0) - i32::from(pad.buttons & L != 0);
    pad.stick = [0; 4];
    pad.buttons &= !(L | R);
}

/// The flight: Jump or R climbs, L descends, the left stick moves.
fn fly(pad: &mut PadRead) {
    let climb = controls::button(Role::Jump) | R;
    let vertical = i32::from(pad.buttons & climb != 0) - i32::from(pad.buttons & L != 0);
    pad.flight = packed(&[pad.stick[0], pad.stick[1], vertical]);
    pad.stick[..2].fill(0);
    pad.buttons &= !(climb | L);
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::flags::{FlagKind, GameData};
    use game_core::locations::{Location, fake as locations};
    use host_sys::fake;
    use host_sys::settings_abi::LsSettings;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::sync::MutexGuard;

    const A: u64 = 1;
    const B: u64 = 1 << 1;
    const X: u64 = 1 << 2;

    /// The item on ZR, by the game's codes.
    const BOW: u32 = 0x1e;
    const HOOKSHOT: u32 = 0x05;
    const HAMMER: u32 = 0x07;

    thread_local! {
        static ROWS: RefCell<BTreeMap<String, i32>> = const { RefCell::new(BTreeMap::new()) };
    }

    fn row(key: &str) -> i32 {
        ROWS.with(|r| r.borrow().get(key).copied().unwrap_or(0))
    }

    fn set_row(key: &str, value: i32) {
        ROWS.with(|r| r.borrow_mut().insert(key.to_owned(), value));
    }

    const FAKE_ROWS: Rows = Rows { get: row, set: set_row, held: |_| false };

    const LINK: u64 = 0x8000_0000;
    const COMPONENTS: u64 = 0x8001_0000;
    const MOVEMENT: u64 = 0x8002_0000;
    const VTABLE: u64 = 0x8003_0000;
    const PLAYER: u64 = 0x8004_0000;
    const FLAGS: u64 = 0x8010_0000;

    /// Link in play with nothing on ZR and every row off, till the guard goes: the menus and the note wait are the process's.
    fn new_game() -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        fake::reset();
        locations::reset();
        for a in [LINK, COMPONENTS, MOVEMENT, VTABLE, PLAYER] {
            fake::map(a, 0x1000);
        }
        locations::set(Location::actors_vtable, VTABLE);
        fake::write_u64(LINK, VTABLE);
        fake::write_u64(LINK + 624, COMPONENTS);
        fake::write_u64(COMPONENTS + 800, MOVEMENT);
        fake::write_u64(MOVEMENT + 24, LINK);
        fake::write_u64(COMPONENTS + 0x358, PLAYER);
        fake::set_now(1 << 50);
        ROWS.with(|r| r.borrow_mut().clear());
        settings(LsSettings::new(1));
        game_core::flags::fake_bools(FLAGS, &[(controls::JUMP_SWAP, false)]);
        game_core::video::fake_note_wait(NoteWait::Off);
        menus::fake_menu(false);
        one
    }

    fn settings(s: LsSettings) {
        let s: &'static LsSettings = Box::leak(Box::new(s));
        settings_link::apply(s, s);
    }

    fn swap_jump(on: bool) {
        let entry = GameData::current().and_then(|g| g.entry(FlagKind::Bool, controls::JUMP_SWAP)).expect("new_game's");
        fake::write(entry + FlagKind::Bool.container().value, &[on.into()]);
    }

    fn on_zr(item: u32) {
        fake::write_u32(PLAYER + 0x7d0, item);
    }

    /// Link's update, `ms` after the last one.
    fn play_on(ms: i64) {
        fake::advance(ms * 1_000_000);
        game_core::player::seen(LINK);
        game_core::session::note_player_seen();
    }

    /// What the game and the cheats got from one read: buttons, stick, flight, camera, the camera's height.
    type Got = (u64, [i32; 4], u64, u64, i32);

    /// A sequence of reads, 50 ms apart, and what each one gave.
    struct Play<'a> {
        rules: &'a mut dyn FnMut(Option<&mut PadRead>),
        /// The facts of the next reads.
        pad: PadRead,
    }

    impl Play<'_> {
        fn read(&mut self, buttons: u64, stick: [i32; 4]) -> Got {
            play_on(50);
            self.read_now(buttons, stick)
        }

        /// A read with no update of Link's before it.
        fn read_now(&mut self, buttons: u64, stick: [i32; 4]) -> Got {
            let mut p = PadRead { buttons, stick, ..self.pad.clone() };
            (self.rules)(Some(&mut p));
            (p.buttons, p.stick, p.flight, p.camera, p.camera_height)
        }
    }

    const REST: [i32; 4] = [0; 4];
    const TILT: [i32; 4] = [100, -200, 3000, -4000];
    /// `TILT`'s left stick as the flight has it, and the whole of it as the camera has it.
    const TILT_LEFT: u64 = 0xff38_0064;
    const TILT_ALL: u64 = 0xf060_0bb8_ff38_0064;
    const UP: u64 = 1 << 32;
    const DOWN: u64 = 0xffff << 32;

    fn own(buttons: u64, stick: [i32; 4]) -> Got {
        (buttons, stick, 0, 0, 0)
    }

    /// The rules one after another, each step's answer the one `host/nn_hid.c` gave before the rules came here (its own code,
    /// run on this sequence, or its tests).
    fn sequence(rules: &mut dyn FnMut(Option<&mut PadRead>)) {
        let _one = new_game();
        let mut p = Play { rules, pad: PadRead { front: true, pads_right: [3000, -4000], ..PadRead::default() } };

        // ---- nothing on: the player's own ----
        assert_eq!(p.read(A | L | R | X | ZR, TILT), own(A | L | R | X | ZR, TILT));

        // ---- Invert aiming ----
        settings(LsSettings { invert_aim_x: 1, invert_aim_y: 2, invert_camera_x: 1, ..LsSettings::new(1) });
        on_zr(BOW);
        assert_eq!(p.read(ZR, TILT), own(ZR, [100, -200, -3000, 4000]), "x Off undoes the camera's, y On turns it");
        assert_eq!(p.read(0, TILT), own(0, TILT), "no aim");
        assert_eq!(p.read(ZR, [0, 0, 32767, -4000]), own(ZR, [0, 0, 32767, 4000]), "x is a key's, past the pads'");
        on_zr(HAMMER);
        assert_eq!(p.read(ZR, TILT), own(ZR, TILT), "the hammer aims at nothing");
        on_zr(BOW);
        menus::fake_menu(true);
        assert_eq!(p.read(ZR, TILT), own(ZR, TILT), "a menu of the game's");
        menus::fake_menu(false);

        // ---- the Hookshot's options ----
        let hookshot = LsSettings { hookshot_deep_fire: 1, hookshot_cancel: 1, invert_aim_y: 2, ..LsSettings::new(1) };
        settings(hookshot);
        on_zr(HOOKSHOT);
        for _ in 0..8 {
            assert_eq!(p.read(ZR, TILT), own(ZR, [100, -200, 3000, 4000]), "aiming");
        }
        // (the ZR it holds for the cancel is not the player's: the stick is the camera's again)
        assert_eq!(p.read(0, TILT), own(ZR | B, TILT), "let go: cancelled");
        assert_eq!(p.read(0, TILT), own(ZR | B, TILT));
        assert_eq!(p.read(0, TILT), own(ZR, TILT), "its end");
        assert_eq!(p.read(0, TILT), own(0, TILT));
        p.pad.zr_pull = 500;
        assert_eq!(p.read(ZR, REST), own(ZR, REST));
        p.pad.zr_pull = 990;
        assert_eq!(p.read(ZR, REST), own(0, REST), "squeezed: fires");
        p.pad.zr_pull = 500;
        assert_eq!(p.read(ZR, REST), own(0, REST), "until let go");
        p.pad.zr_pull = 0;
        assert_eq!(p.read(0, REST), own(0, REST), "and that cancels nothing");
        // (let go for another reason: no cancel)
        for lost in 0..3 {
            for _ in 0..8 {
                p.read(ZR, REST);
            }
            match lost {
                0 => p.pad.zr_lost = true,
                1 => p.pad.menu_open = true,
                _ => (p.rules)(None),
            }
            assert_eq!(p.read(0, REST), own(0, REST), "lost {lost}");
            (p.pad.zr_lost, p.pad.menu_open) = (false, false);
            assert_eq!(p.read(0, REST), own(0, REST), "lost {lost}");
        }
        swap_jump(true);
        for _ in 0..8 {
            p.read(ZR, REST);
        }
        assert_eq!(p.read(0, REST), own(ZR | X, REST), "Swap Jump Controls: X cancels");
        swap_jump(false);
        assert_eq!(p.read(0, REST), own(ZR | X, REST), "changed in the middle: the button it began with");
        settings(LsSettings::new(1));

        // ---- Double-tap to fly ----
        let tap = |p: &mut Play<'_>, jump: u64| {
            p.read(0, REST);
            p.read(jump, REST);
            p.read(0, REST);
            p.read(jump | A, REST)
        };
        set_row("debug_tools", 1);
        assert_eq!(tap(&mut p, X), own(X | A, REST), "its row off");
        set_row("double-tap_to_fly", 1);
        assert_eq!(tap(&mut p, X), (A, REST, UP, 0, 0), "off the ground, and Jump climbs");
        assert_eq!(row("no-clip_flight"), 1);
        assert_eq!(p.read(A | R | L, TILT), (A, [0, 0, 3000, -4000], TILT_LEFT, 0, 0), "R up and L down");
        assert_eq!(p.read(L, TILT), (0, [0, 0, 3000, -4000], DOWN | TILT_LEFT, 0, 0));
        assert_eq!(tap(&mut p, X), own(A, REST), "landed, and the game sees no Jump");
        assert_eq!(row("no-clip_flight"), 0);
        assert_eq!(p.read(X | A, REST), own(A, REST), "until it is let go");
        assert_eq!(p.read(0, REST), own(0, REST));
        play_on(400);
        assert_eq!(p.read(X, REST), own(X, REST));
        assert_eq!(p.read(0, REST), own(0, REST));
        play_on(400);
        assert_eq!(p.read(X, REST), own(X, REST), "too late to be the second");
        play_on(400);
        // (none of these takes off)
        assert_eq!(tap(&mut p, B), own(B | A, REST), "B is no Jump");
        p.pad.front = false;
        assert_eq!(tap(&mut p, X), own(X | A, REST), "behind another window");
        p.pad.front = true;
        p.pad.menu_open = true;
        assert_eq!(tap(&mut p, X), own(X | A, REST), "the Insert menu");
        p.pad.menu_open = false;
        menus::fake_menu(true);
        assert_eq!(tap(&mut p, X), own(X | A, REST), "a menu of the game's");
        menus::fake_menu(false);
        game_core::video::fake_note_wait(NoteWait::Buttons);
        assert_eq!(tap(&mut p, X), own(X | A, REST), "X is a note");
        game_core::video::fake_note_wait(NoteWait::Off);
        // (held through one of them, it is not the first of two)
        assert_eq!(p.read(X, REST), own(X, REST));
        assert_eq!(p.read(0, REST), own(0, REST));
        assert_eq!(p.read(X, REST), own(X, REST));
        assert_eq!(row("no-clip_flight"), 0);
        play_on(400);
        swap_jump(true);
        assert_eq!(tap(&mut p, B), (A, REST, UP, 0, 0), "Swap Jump Controls: B jumps");

        // ---- the flight's row on without the shortcut, and with Link's update late (a hitch) ----
        set_row("double-tap_to_fly", 0);
        assert_eq!(tap(&mut p, B), (A, REST, UP, 0, 0), "Double-tap to fly off: still flying");
        assert_eq!(row("no-clip_flight"), 1, "and two presses only climb");
        set_row("double-tap_to_fly", 1);
        fake::advance(2_000_000_000);
        assert!(!debug::flight_shortcut_ready(), "Link not seen for a while");
        assert_eq!(p.read_now(R | B, TILT), (0, [0, 0, 3000, -4000], UP | TILT_LEFT, 0, 0), "none reach the game");
        play_on(50);

        // ---- the flight's row on, in what takes the buttons from it ----
        assert_eq!(p.read(X | B, TILT), (X, [0, 0, 3000, -4000], UP | TILT_LEFT, 0, 0), "X is the game's");
        menus::fake_menu(true);
        assert_eq!(p.read(L | R | B, TILT), own(L | R | B, TILT), "a menu's Back, page turns and stick");
        menus::fake_menu(false);
        game_core::video::fake_note_wait(NoteWait::Other);
        assert_eq!(p.read(L | R | B, TILT), own(L | R | B, TILT), "the ocarina's");
        game_core::video::fake_note_wait(NoteWait::Off);

        // ---- the free camera, over the flight ----
        set_row("free_camera", 1);
        assert_eq!(p.read(A | R, TILT), (A, REST, 0, TILT_ALL, 1));
        assert_eq!(p.read(A | L | B, TILT), (A | B, REST, 0, TILT_ALL, -1), "Jump is the game's");
        menus::fake_menu(true);
        assert_eq!(p.read(L | R, TILT), own(L | R, TILT), "neither has a menu's");
        menus::fake_menu(false);
        p.pad.menu_open = true;
        assert_eq!(p.read(L | R, TILT), own(L | R, TILT));
        p.pad.menu_open = false;

        // ---- the cheats off, with their rows as they were ----
        set_row("debug_tools", 0);
        assert_eq!(p.read(L | R | B, TILT), own(L | R | B, TILT));
    }

    #[test]
    fn the_rules_give_what_the_host_s_own_gave() {
        let mut rules = Rules::new();
        sequence(&mut |pad| match pad {
            Some(pad) => rules.apply(pad, FAKE_ROWS),
            None => rules.hookshot = None,
        });
    }

    /// Sprint's read by what holds its control and what keeps it from the game.
    #[test]
    fn sprint_is_told_what_holds_it_and_what_blocks_it() {
        let _one = new_game();
        let mut rules = Rules::new();
        let held = PadRead { sprint: true, sprint_down: true, sprint_toggle: true, ..PadRead::default() };
        let mut told = |pad: PadRead| {
            let r = rules.sprint(&pad);
            (r.on, r.down, r.l3, r.toggle, r.reset, r.blocked.0)
        };
        const NONE: u32 = 0;
        const BLOCKED: u32 = Blocked::BLOCKED;
        const AWAY: u32 = Blocked::AWAY;
        assert_eq!(told(held.clone()), (true, true, false, true, false, NONE));
        assert_eq!(told(PadRead { sprint_l3: true, ..held.clone() }), (true, true, true, true, false, NONE));
        assert_eq!(
            told(PadRead { sprint: false, sprint_l3: true, ..held.clone() }),
            (false, false, false, false, false, NONE),
            "its row off"
        );
        assert_eq!(
            told(PadRead { menu_open: true, away: true, ..held.clone() }),
            (true, true, false, true, false, BLOCKED | AWAY)
        );
        assert_eq!(told(PadRead { away: true, ..held.clone() }), (true, true, false, true, false, AWAY));
        assert_eq!(
            told(PadRead { away: true, sprint_toggle: false, ..held.clone() }),
            (true, true, false, false, false, NONE),
            "held, not toggled: nothing to keep"
        );
        assert_eq!(told(PadRead { pause: true, ..held.clone() }), (true, true, false, true, false, Blocked::PAUSE));
        assert_eq!(
            told(PadRead { script: true, ..held.clone() }),
            (true, true, false, true, false, NONE),
            "a script's own Sprint"
        );
        assert_eq!(
            told(PadRead { script: true, sprint_down: false, ..held.clone() }),
            (true, false, false, true, false, BLOCKED)
        );
        assert_eq!(told(PadRead { sprint_resets: 1, ..held.clone() }), (true, true, false, true, true, NONE));
        assert_eq!(told(PadRead { sprint_resets: 1, ..held.clone() }), (true, true, false, true, false, NONE), "once");
        game_core::video::fake_note_wait(NoteWait::Buttons);
        assert_eq!(
            told(PadRead { sprint_resets: 1, ..held.clone() }),
            (true, true, false, true, false, BLOCKED),
            "its input may be a note's"
        );
        game_core::video::fake_note_wait(NoteWait::Off);
    }
}
