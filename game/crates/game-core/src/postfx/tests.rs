use std::sync::{Mutex, MutexGuard};

use guest::Ctx;
use host_sys::call::CallResult;
use host_sys::fake;

use super::*;
use crate::locations::fake as locations;

/// The factors, the handlers and the copies are the process's: one test at a time has them.
static ONE: Mutex<()> = Mutex::new(());

const GAME: u64 = 0x9000_0000;
const DRAW: u64 = 0x9100_0000;
const OTHER_DRAW: u64 = 0x9200_0000;
const PROGRAMS: u64 = 0x8100_0000;
/// The first program the picker keeps in a block: the stand-in one writes there.
const PICKED: u64 = 0x4d8;

/// The game as a draw finds it: its settings, two draws' records, and what picks the programs.
fn game() -> MutexGuard<'static, ()> {
    let one = lock(&ONE);
    set(Factors::OWN);
    fake::reset();
    fake::set_build("t", crate::layout::queries::BUILD);
    locations::reset();
    *lock(&COPY) = Copies { base: 0, used: [(0, 0); COPIES] };
    fake::map(GAME, at::BLOCK_SIZE);
    fake::write(GAME, &settings());
    for draw in [DRAW, OTHER_DRAW] {
        fake::map(draw, 0x40);
        fake::write_u64(draw + 0x10, GAME);
    }
    fake::add_function(PROGRAMS, |a| {
        fake::write_u64(a[0] + PICKED, 0xabcd);
        CallResult::default()
    });
    locations::set(Location::postfx_programs, PROGRAMS);
    one
}

/// Settings with every effect on: a vignette mixed by its alpha, 0.8; an edge blur of 0.6; a depth blur of 2 halvings,
/// its other strength 3.
fn settings() -> Block {
    let mut b = [0; at::BLOCK_SIZE];
    b[at::VIGNETTE_ON] = 1;
    b[at::EDGE_ON] = 1;
    for (i, v) in [0.1, 0.2, 0.3, 0.8].into_iter().enumerate() {
        put_f32(&mut b, at::VIGNETTE_COLOR + 4 * i, v);
    }
    put_f32(&mut b, at::EDGE_STRENGTH, 0.6);
    put_f32(&mut b, at::DEPTH_LEVEL, 2.0);
    put_f32(&mut b, at::DEPTH_LEVEL_OTHER, 3.0);
    b
}

/// A view drawn: the settings the draw goes on with, and where they are. x15 and the draw's record always agree.
fn draw(record: u64) -> (Block, u64) {
    fake::write_u64(record + 0x10, GAME);
    let mut raw = Ctx::zeroed();
    raw.x[at::DRAW_REG] = record;
    raw.x[at::SETTINGS_REG] = GAME;
    raw.x[8] = 77;
    let site = SiteId::by_name(SETTINGS).expect(SETTINGS);
    let _ = chain::fake_hit(site, &mut raw);
    let at = raw.x[at::SETTINGS_REG];
    assert_eq!(fake::read(record + 0x10, 8), at.to_le_bytes(), "the draw loads the same settings again later");
    assert_eq!(raw.x[8], 77, "no other register changes");
    (fake::read(at, at::BLOCK_SIZE).try_into().expect("the block's size"), at)
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} is not {b}");
}

#[test]
fn a_view_is_drawn_with_a_changed_copy_and_the_game_s_settings_stay() {
    let _one = game();
    assert_eq!(draw(DRAW).1, GAME, "no factor: the game's own");
    set(Factors { vignette: 0.5, depth_blur: 0.5, edge_blur: 0.5, ..Factors::OWN });
    // (each draw begins at the game's own again: a hundred leave it where one does)
    for _ in 0..100 {
        let (b, at) = draw(DRAW);
        assert_ne!(at, GAME);
        near(get(&b, at::VIGNETTE_COLOR + 12), 0.4);
        near(get(&b, at::EDGE_STRENGTH), 0.3);
        near(get(&b, at::DEPTH_LEVEL), 2.5_f32.log2());
        near(get(&b, at::DEPTH_LEVEL_OTHER), 4.5_f32.log2());
        assert_eq!(b[PICKED as usize..][..2], [0xcd, 0xab], "its programs picked for it");
    }
    assert_eq!(fake::read(GAME, at::BLOCK_SIZE), settings(), "the game's settings are never written");
    set(Factors { vignette: 0.0, depth_blur: 0.0, edge_blur: 0.0, ..Factors::OWN });
    let (b, _) = draw(DRAW);
    assert_eq!((b[at::VIGNETTE_ON], b[at::EDGE_ON]), (0, 0), "all off");
    assert_eq!((get(&b, at::DEPTH_LEVEL), get(&b, at::DEPTH_LEVEL_OTHER)), (0.0, 0.0), "both of the depth blur's");
    set(Factors::OWN);
    assert_eq!(draw(DRAW).1, GAME, "given back: the game's own at the next draw");
}

#[test]
fn a_view_with_nothing_to_change_or_no_room_keeps_the_game_s_settings() {
    let _one = game();
    set(Factors { vignette: 0.5, ..Factors::OWN });
    let mut none = settings();
    none[at::VIGNETTE_ON] = 0;
    fake::write(GAME, &none);
    assert_eq!(draw(DRAW).1, GAME, "no vignette in this view: no copy");
    fake::write(GAME, &settings());
    fake::set_sys_fail(true);
    assert_eq!(draw(DRAW).1, GAME, "no memory for a copy");
    fake::set_sys_fail(false);
    locations::set(Location::postfx_programs, 0);
    assert_eq!(draw(DRAW).1, GAME, "no programs picked: a copy with the old ones is not drawn with");
    locations::set(Location::postfx_programs, PROGRAMS);
    assert_ne!(draw(DRAW).1, GAME);
    set(Factors::OWN);
}

#[test]
fn two_draws_at_once_have_a_copy_each_and_a_full_table_gives_none() {
    let _one = game();
    set(Factors { edge_blur: 0.5, ..Factors::OWN });
    let (a, b) = (draw(DRAW).1, draw(OTHER_DRAW).1);
    assert!(a != b && a.abs_diff(b) >= at::BLOCK_SIZE as u64);
    assert_eq!(draw(DRAW).1, a, "a draw's place is its own");
    set(Factors::OWN);

    let mut c = Copies { base: 0, used: [(0, 0); COPIES] };
    let places: Vec<_> = (0..COPIES as u64).map(|d| c.place(d + 1, 10).expect("room")).collect();
    assert_eq!(places, (0..COPIES).collect::<Vec<_>>());
    assert_eq!(c.place(99, 10 + COPY_KEPT), None, "every one may still be drawn with");
    assert_eq!(c.place(5, 11), Some(4));
    assert_eq!(c.place(99, 11 + COPY_KEPT), Some(0), "the one unused longest");
}

#[test]
fn two_mods_factors_multiply_each_effect_by_itself() {
    let a = Factors { vignette: 0.5, depth_blur: 0.25, edge_blur: 0.75, defeat_filter: 0.5 };
    let b = Factors { vignette: 0.5, depth_blur: 0.5, edge_blur: 0.5, defeat_filter: 0.125 };
    let both = Factors { vignette: 0.25, depth_blur: 0.125, edge_blur: 0.375, defeat_filter: 0.0625 };
    assert_eq!((a.times(b), b.times(a)), (both, both), "in either order");
    assert_eq!(a.times(Factors::OWN), a);
}

/// Each way a vignette is laid over the picture goes to the colour that leaves the picture as it is, never past it.
#[test]
fn a_vignette_goes_to_its_own_kind_of_nothing() {
    let with = |blend: i32, k: f32| {
        let mut b = settings();
        b[at::VIGNETTE_BLEND..][..4].copy_from_slice(&blend.to_le_bytes());
        let changed = vignette(&mut b, k);
        let c: [f32; 4] = std::array::from_fn(|i| get(&b, at::VIGNETTE_COLOR + 4 * i));
        (changed, b[at::VIGNETTE_ON], c)
    };
    let own = [0.1, 0.2, 0.3, 0.8];
    for (blend, half) in
        [(0, [0.1, 0.2, 0.3, 0.4]), (1, [0.1, 0.2, 0.3, 0.4]), (2, [0.55, 0.6, 0.65, 0.8]), (3, [0.05, 0.1, 0.15, 0.8])]
    {
        assert_eq!(with(blend, 1.0), (false, 1, own), "{blend}: the game's own");
        let (changed, on, c) = with(blend, 0.5);
        assert!(changed && on == 1);
        for (a, b) in c.into_iter().zip(half) {
            near(a, b);
        }
        assert_eq!(with(blend, 0.0), (true, 0, own), "{blend}: off");
    }
    assert_eq!(with(7, 0.5), (false, 1, own), "a kind not known is left alone");
}

#[test]
fn the_blurs_go_evenly_to_none() {
    let mut b = settings();
    put_f32(&mut b, at::EDGE_STRENGTH, 4.0);
    assert!(edge_blur(&mut b, 0.5));
    near(get(&b, at::EDGE_STRENGTH), 0.5);
    // (3 halvings: 8 pixels wide where sharp is 1, so half of the 7 over it leaves 4.5)
    put_f32(&mut b, at::DEPTH_LEVEL, 3.0);
    assert!(depth_blur(&mut b, at::DEPTH_LEVEL, 0.5));
    near(get(&b, at::DEPTH_LEVEL), 4.5_f32.log2());
    for v in [0.0, -1.0, f32::NAN] {
        put_f32(&mut b, at::DEPTH_LEVEL, v);
        assert!(!depth_blur(&mut b, at::DEPTH_LEVEL, 0.5), "{v}: no blur to change");
    }
}

/// The game makes the edge blur of the depth blur's softened pictures and draws none at a depth strength of 0: a depth blur
/// turned off beside it leaves that strength, and blurs nothing near or far.
#[test]
fn the_edge_blur_stays_when_only_the_depth_blur_is_off() {
    let soft = |edge: u8, k: f32| {
        let mut b = settings();
        (b[at::NEAR_ON], b[at::FAR_ON], b[at::EDGE_ON]) = (1, 1, edge);
        assert!(soften(&mut b, Factors { depth_blur: 0.0, edge_blur: k, ..Factors::OWN }));
        b
    };
    let b = soft(1, 1.0);
    assert_eq!((b[at::NEAR_ON], b[at::FAR_ON], b[at::EDGE_ON]), (0, 0, 1));
    assert_eq!((get(&b, at::DEPTH_LEVEL), get(&b, at::EDGE_STRENGTH)), (2.0, 0.6), "the edge blur is the game's own");
    assert_eq!(get(&b, at::DEPTH_LEVEL_OTHER), 3.0, "and what its pictures are made with");
    // (no edge blur left to keep: the strength goes, and its GPU work)
    for b in [soft(0, 1.0), soft(1, 0.0)] {
        assert_eq!((b[at::FAR_ON], get(&b, at::DEPTH_LEVEL)), (1, 0.0));
    }
}

/// Two mods' small numbers multiply to next to nothing, and are still not 0: the edge blur stays weak, not whole.
#[test]
fn a_depth_blur_next_to_0_still_weakens_the_edge_blur() {
    let _one = game();
    let small = Factors { depth_blur: 0.02, ..Factors::OWN };
    for f in [small.times(small), Factors { depth_blur: 1e-30, ..Factors::OWN }] {
        set(f);
        let b = draw(DRAW).0;
        // (a thousandth of a blur of 2 halvings, 4 pixels wide where a sharp picture's is 1)
        near(get(&b, at::DEPTH_LEVEL), 1.003_f32.log2());
        assert_eq!(b[at::EDGE_ON], 1);
    }
    set(Factors { depth_blur: 0.0, ..Factors::OWN });
    near(get(&draw(DRAW).0, at::DEPTH_LEVEL), 2.0);
}

#[test]
fn the_defeat_s_dark_is_scaled_and_off_at_0() {
    let _one = game();
    let site = SiteId::by_name(DEFEAT).expect(DEFEAT);
    let hit = |on: u32| {
        let mut raw = Ctx::zeroed();
        let mut g = GuestCtx::new(&mut raw);
        g.set_w(at::DEFEAT_ON_REG, on);
        g.set_vreg_f32(at::DEFEAT_STRENGTH_REG, 0.8);
        let _ = chain::fake_hit(site, &mut raw);
        let g = GuestCtx::new(&mut raw);
        (g.w(at::DEFEAT_ON_REG), g.vreg_f32(at::DEFEAT_STRENGTH_REG))
    };
    assert_eq!(hit(1), (1, 0.8));
    set(Factors { defeat_filter: 0.5, ..Factors::OWN });
    assert_eq!((hit(1), hit(0)), ((1, 0.4), (0, 0.4)));
    set(Factors { defeat_filter: 0.0, ..Factors::OWN });
    assert_eq!(hit(1), (0, 0.0));
    // (given back in the middle of a defeat: the game's own at the next picture)
    set(Factors::OWN);
    assert_eq!(hit(1), (1, 0.8));
}

/// The callbacks are on their sites only while a factor of theirs asks for one, and the effects need every site.
#[test]
fn the_sites_are_dormant_with_nothing_asked_and_needed_all() {
    let _one = game();
    let on = || {
        let on = lock(&ON);
        (on.settings.is_some(), on.defeat.is_some())
    };
    assert_eq!(on(), (false, false));
    set(Factors { defeat_filter: 0.5, ..Factors::OWN });
    assert_eq!(on(), (false, true));
    set(Factors { vignette: 0.5, ..Factors::OWN });
    assert_eq!(on(), (true, false));
    set(Factors::OWN);
    assert_eq!(on(), (false, false));

    assert!(available());
    locations::set(Location::postfx_programs, 0);
    assert!(!available(), "nothing to pick the programs with");
    locations::set(Location::postfx_programs, PROGRAMS);
    fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
    assert!(!available(), "no site placed");
}

/// The rows' registers are the ones the callbacks read (docs/dev/reference/hooks.md).
#[test]
fn the_callbacks_read_the_registers_their_rows_name() {
    let table = include_str!("../../../../sites/sites.toml");
    let args = |site: &str| {
        let row = table.split("[[site]]").find(|s| s.contains(&format!("name = \"{site}\"\n"))).expect(site);
        row.lines().find(|l| l.starts_with("args = ")).expect(site).to_owned()
    };
    assert_eq!(
        args(SETTINGS),
        format!("args = [\"x{}:ptr:draw\", \"x{}:ptr:settings\"]", at::DRAW_REG, at::SETTINGS_REG)
    );
    assert_eq!(
        args(DEFEAT),
        format!("args = [\"w{}:u32:on\", \"s{}:f32:strength\"]", at::DEFEAT_ON_REG, at::DEFEAT_STRENGTH_REG)
    );
}
