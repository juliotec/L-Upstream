use super::motion::{Drawn, Generation, Goes, LEAST_SLOTS, Noted, pick, slots_for};
use super::population::{fade_exponent, player_share, quota, room_for};
use super::*;
use game_renderer::fake::{self, Asked};
use game_renderer::lists::Room;
use game_renderer::{READ_WORDS, frame};

/// Where a test's list and its two pools are.
const LIST: u64 = 0x1_0010;
const POOLS: [u64; 2] = [0x900_0000, 0xa00_0020];
const LINK: [f32; 3] = [100.0, 2.0, -480.0];

fn here(file: &str) -> String {
    format!("{}/../../../games/oot/renderer/{file}", env!("CARGO_MANIFEST_DIR"))
}

fn bank3(byte: u32, word: u32) {
    fake::with(|f| f.constants.insert((false, 3, byte), word));
}

/// The package keeps its state in a static: one test of it at a time, and nothing left for the next.
struct Turn(#[expect(dead_code, reason = "held")] MutexGuard<'static, ()>);
static TURN: Mutex<()> = Mutex::new(());
impl Drop for Turn {
    fn drop(&mut self) {
        *lock(&GRASS.kept) = Kept::NONE;
        *lock(&GRASS.motion) = motion::Kept::NONE;
    }
}

/// The renderer, with grass on and the camera four behind Link in a field of two tiles and three patches.
fn field() -> Turn {
    let turn = Turn(lock(&TURN));
    assert!(fake::start(&RENDERER));
    fake::with(|f| {
        f.frame = 1;
        f.player = Some(LINK);
        for (key, v) in [("renderer", 1), ("blades", 55), ("reach", 41), ("fade_start", 0)] {
            f.settings.insert(format!("sim_turf_actor_{key}"), v);
        }
        for (byte, at) in [(0x30, LIST), (0x40, 0x5000), (0x60, POOLS[0]), (0x70, POOLS[1])] {
            f.constants.insert((false, 0, byte), at as u32);
        }
        f.memory.extend([(0x5000, 0x6010), (0x5004, 0)]);
        // (eight words of header, two tiles' origins, where each one's patches begin and all there are, then those)
        let atlas = [4, 2, 0, 0, 0, 0, 0, 0, 7, 8, 0, 1, 3].into_iter().chain([9; 9]);
        f.memory.extend(atlas.enumerate().map(|(i, w)| (0x6010 + i as u64 * 4, w)));
    });
    for (byte, v) in [(64, LINK[0]), (68, LINK[1] + 1.5), (72, LINK[2] - 4.0), (152, 8.0), (312, 1.0), (316, 3.0)] {
        bank3(byte, v.to_bits());
    }
    bank3(0x60, 0x2_d00a);
    room(&BLADES, LIST, 143_360);
    for pool in POOLS {
        room(&POOL, pool, 138_240);
    }
    GRASS.settings();
    turn
}

fn room(list: &'static List, at: u64, records: u32) {
    let buffer = Buffer::game(at, 64 + u64::from(records) * u64::from(list.stride), true).unwrap();
    fake::with(|f| f.rooms.insert((list.name, at), Room { buffer, records, filled: true }));
}

/// A frame's two dispatches; the work asked for them.
fn grass() -> Vec<Asked> {
    fake::with(|f| f.frame += 1);
    assert!(!fake::dispatch("grass-list", &[48.0], 0), "the game's list is left out");
    assert!(fake::dispatch("grass-pools", &[], LIST), "the game sorts it");
    fake::asked()
}

/// The push constants and groups of the population's passes.
fn passes(asked: &[Asked]) -> Vec<(&[u32], [u32; 3])> {
    asked
        .iter()
        .filter_map(|a| if let Asked::Compute { push, groups, .. } = a { Some((&push[..], *groups)) } else { None })
        .collect()
}

/// The names of a push constant block's words, in its order.
fn block(file: &str, start: &str) -> Vec<String> {
    let text = std::fs::read_to_string(here(file)).unwrap();
    let (_, body) = text.split_once(start).unwrap();
    let (body, _) = body.split_once("} pc;").unwrap();
    let mut words = Vec::new();
    for field in body.lines().filter_map(|l| l.split("//").next()?.trim().strip_suffix(';')) {
        let (kind, name) = field.split_once(' ').unwrap();
        let n = match kind {
            "vec2" => 2,
            "vec3" => 3,
            _ => 1,
        };
        words.extend(std::iter::repeat_n(name.to_owned(), n));
    }
    words
}

#[test]
fn the_shaders_read_the_words_where_they_are_put() {
    let names = "link link camera camera link_weight pitch reach fade_start_fraction patch_radius_min patch_radius_step \
                 inverse_reference_radius tile_count terrain_base quota budget list_base dispatch_base mode fade_power layout_word";
    assert_eq!(block("shaders/population.comp", "uniform Controls {").join(" "), names);
    let c = Controls {
        player: [1.0, 2.0],
        camera: [3.0, 4.0],
        player_share: 5.0,
        pitch: 6.0,
        reach: 7.0,
        fade_start: 8.0,
        patch_radius_min: 9.0,
        patch_radius_step: 10.0,
        inverse_reference_radius: 11.0,
        tiles: 12,
        terrain_base: 13,
        quota: 14,
        budget: 15,
        list_base: 16,
        dispatch_base: 17,
        mode: Mode::Write,
        fade_exponent: 19.0,
        layout_word: 20,
    };
    let f = |v: u16| f32::from(v).to_bits();
    let words =
        [f(1), f(2), f(3), f(4), f(5), f(6), f(7), f(8), f(9), f(10), f(11), 12, 13, 14, 15, 16, 17, 2, f(19), 20];
    assert_eq!(c.words(), words);

    let names = "eye_now eye_now eye_now records_at eye_then eye_then eye_then count_at origin_now origin_now origin_now capacity \
                 origin_then origin_then origin_then type shape_now shape_now shape_now flat_now shape_then shape_then \
                 shape_then flat_then cut tolerance reach mode";
    assert_eq!(block("shaders/motion.glsl", "uniform P {").join(" "), names);
}

/// The share of the grass round Link for each 5 cm between him and the camera from 10 to 20, which
/// tests/population_reach.cpp puts the shader's circles by.
#[test]
fn the_shares_the_shader_is_tested_with_are_these() {
    let shares = (0..=200_u16).map(|i| player_share([10.0 + f32::from(i) * 0.05, 9.0, 0.0], [0.0; 3]));
    let lines: String = shares.map(|s| format!("{s:?}\n")).collect();
    let path = here("tests/shares.txt");
    if std::env::var_os("LONGSHOT_WRITE_TABLES").is_some() {
        std::fs::write(&path, &lines).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        kept == lines,
        "{path} is of another player_share: LONGSHOT_WRITE_TABLES=1 cargo test -p game-renderers writes it again"
    );
}

#[test]
fn a_finer_atlas_gets_fewer_blades_a_patch() {
    let of = |density, pitch: f32| quota(density, Some(pitch));
    assert_eq!(
        [of(150, 0.25), of(150, 0.125), of(55, 0.125), of(150, 0.5), of(1, 0.125), of(0, 0.125)],
        [150, 38, 14, 150, 1, 0]
    );
    assert_eq!(quota(150, None), 150);
}

#[test]
fn the_grass_goes_from_link_to_the_camera_without_a_jump() {
    let at = |away: f32| {
        let camera = [LINK[0], LINK[1] + 4.0, LINK[2] + away];
        let share = player_share(camera, LINK);
        (share, population::centre(camera, LINK, share))
    };
    // (play's camera, up to 10 away: his place exactly; a fly-over's: the camera's)
    for near in [0.0, 4.0, 10.0] {
        assert_eq!(at(near), (1.0, LINK));
    }
    assert_eq!(at(56.0), (0.0, [100.0, 6.0, -424.0]));
    assert_eq!(at(15.0), (0.5, [100.0, 4.0, -472.5]));
    // (above him is not away from him; no place is no place)
    assert_eq!(player_share([0.0, 30.0, 0.0], [0.0; 3]), 1.0);
    assert_eq!(player_share([f32::NAN, 0.0, 0.0], [0.0; 3]), 0.0);
    let (mut share, mut centre) = at(0.0);
    for cm in 1..3000_u16 {
        let (s, c) = at(f32::from(cm) / 100.0);
        assert!(s <= share && share - s < 0.002 && c[2] >= centre[2] && c[2] - centre[2] < 0.04, "{cm} cm");
        (share, centre) = (s, c);
    }
}

#[test]
fn the_fade_is_steeper_while_the_draws_are_too_many() {
    let settings = Settings { density: 150, reach: 100, fade_start: 43 };
    let mut fade = AutoFade::NEW;
    assert_eq!(fade.begin(settings, 100), 1);
    assert!(!fade.observe(settings, 1, 101, 4096, 4096));
    assert!(fade.observe(settings, 1, 102, 4097, 4096));
    assert_eq!(fade.begin(settings, 103), 2);
    // (a frame drawn before the change, or with the fade of then, says nothing)
    assert!(!fade.observe(settings, 1, 103, 9000, 4096) && !fade.observe(settings, 2, 101, 9000, 4096));
    assert!(fade.observe(settings, 2, 103, 5000, 4096) && fade.observe(settings, 3, 104, 5000, 4096));
    assert_eq!(fade.begin(settings, 105), 4);
    assert_eq!(fade.begin(Settings { reach: 50, ..settings }, 106), 1);
    assert_eq!((fade_exponent(1), fade_exponent(4)), (1.25, 4.25));
}

#[test]
fn the_fade_goes_to_another_in_small_steps() {
    let settings = Settings { density: 150, reach: 100, fade_start: 43 };
    let mut fade = AutoFade::NEW;
    fade.begin(settings, 0);
    assert_eq!(fade.exponent(), (1.25, true));
    let walk = |fade: &mut AutoFade, mut last: f32, to: f32, longest: f32| {
        (1..2000).find(|_| {
            let (now, there) = fade.exponent();
            assert!((now - last).abs() <= longest * last / 100.0 * 1.001, "{last} to {now}");
            last = now;
            assert_eq!(there, now == to);
            there
        })
    };
    assert!(fade.observe(settings, 1, 0, 2, 1));
    let steeper = walk(&mut fade, 1.25, 2.25, 0.75).unwrap();
    let power = fade.begin(settings, 1);
    assert!((0..AutoFade::PATIENCE).any(|_| fade.observe(settings, power, 1, 1, 3)));
    let back = walk(&mut fade, 2.25, 1.25, 0.25).unwrap();
    assert!((60..90).contains(&steeper) && (220..250).contains(&back), "{steeper} frames there, {back} back");
    // (other settings are drawn at once)
    fade.observe(settings, 1, 1000, 2, 1);
    fade.exponent();
    fade.begin(Settings { reach: 50, ..settings }, 1001);
    assert_eq!(fade.exponent(), (1.25, true));
}

#[test]
fn the_fade_eases_once_there_has_been_room_to_spare_for_a_while() {
    let settings = Settings { density: 150, reach: 100, fade_start: 43 };
    let mut fade = AutoFade::NEW;
    let mut power = fade.begin(settings, 0);
    while fade.observe(settings, power, 0, 2, 1) {
        power = fade.begin(settings, 0);
    }
    assert_eq!(power, 64);
    let spare = |fade: &mut AutoFade, power, n: u32| (0..n).any(|_| fade.observe(settings, power, 0, 1000, 3000));
    // (one count with less to spare, and it waits as long again)
    assert!(!spare(&mut fade, power, AutoFade::PATIENCE - 1) && !fade.observe(settings, power, 0, 1001, 3000));
    let mut powers = vec![power];
    while !spare(&mut fade, power, AutoFade::PATIENCE - 1) && spare(&mut fade, power, 1) {
        power = fade.begin(settings, 0);
        powers.push(power);
    }
    assert_eq!(powers, [64, 43, 29, 20, 14, 10, 7, 5, 4, 3, 2, 1], "to the settings' own and no further");
    // (the blades on even ground: the integral of (1 - r)^e over the disc)
    let blades = |power| 2.0 / ((fade_exponent(power) + 1.0) * (fade_exponent(power) + 2.0));
    assert!(powers.windows(2).all(|p| blades(p[1]) < 2.25 * blades(p[0])));
}

#[test]
fn with_the_setting_off_the_game_draws_its_own() {
    let _turn = field();
    fake::with(|f| f.settings.insert("sim_turf_actor_renderer".into(), 0));
    GRASS.settings();
    assert!(fake::dispatch("grass-list", &[48.0], 0) && fake::dispatch("grass-pools", &[], LIST));
    assert_eq!(fake::asked(), []);
    // (switched on after the game's list of the frame was made: its pools are still the game's)
    fake::with(|f| f.settings.insert("sim_turf_actor_renderer".into(), 1));
    GRASS.settings();
    assert!(fake::dispatch("grass-pools", &[], LIST));
    assert_eq!(fake::asked(), []);
    // (and off again after it was made by Longshot: that one is still Longshot's, the next is not)
    assert!(!fake::dispatch("grass-list", &[48.0], 0));
    fake::with(|f| f.settings.insert("sim_turf_actor_renderer".into(), 0));
    GRASS.settings();
    assert!(fake::dispatch("grass-pools", &[], LIST) && !fake::asked().is_empty());
    assert!(fake::dispatch("grass-list", &[48.0], 0) && fake::dispatch("grass-pools", &[], LIST));
    assert_eq!(fake::asked(), []);
}

#[test]
fn the_list_is_filled_from_the_atlas_before_the_game_sorts_it() {
    let _turn = field();
    room(&POOL, POOLS[1], 200_000);
    let asked = grass();
    let any = Asked::Barrier(By::Any, By::Any);
    let list = fake::with(|f| f.rooms[&(BLADES.name, LIST)]).buffer;
    // (the variant's range is from Link: the list's first words)
    assert_eq!(asked[0], Asked::Write(list, LINK.map(f32::to_bits).to_vec()));
    assert!(matches!(&asked[1], Asked::Fill(rings, 0) if rings.size() == RING_BYTES) && asked[2] == any);
    let passes = passes(&asked);
    let modes: Vec<_> = passes.iter().map(|(push, groups)| (push[17], groups[0])).collect();
    assert_eq!(
        modes,
        [(0, 2), (1, 1), (2, 2), (3, 1), (3, 1), (4, 2160), (4, 2160)],
        "count, place, write; then each pool's limit, and each one's edge"
    );
    assert!(asked[3..9].iter().skip(1).step_by(2).all(|a| *a == any), "each waits for the last");
    let Asked::Compute { buffers, .. } = &asked[3] else { panic!() };
    // (0x6010 is bound from 0x6000: the atlas begins at word 4)
    assert_eq!((buffers[0].skip(), buffers[0].size(), buffers[2]), (16, 16 + 13 * 4 + 36, list));
    let push = passes[0].0;
    let f = |v: f32| v.to_bits();
    assert_eq!(
        push[..11],
        [f(100.0), f(-480.0), f(100.0), f(-480.0), f(1.0), f(0.25), f(41.0), 0, f(1.0), f(2.0 / 255.0), f(0.5)]
    );
    assert_eq!(push[11..17], [2, 4, 55, 138_240, (16 + 16) / 4, 4], "the smallest list is the budget");
    assert_eq!(push[18..], [f(1.25), 0x2_d00a]);
    assert_eq!(passes[3].0[14], max_mesh_groups());
    // (the second pool's edge: its records in its own buffer, its count in the game's)
    let edge = asked.iter().rfind(|a| matches!(a, Asked::Compute { .. }));
    let Some(Asked::Compute { buffers, push, .. }) = edge else { panic!() };
    assert_eq!(buffers[2], fake::with(|f| f.rooms[&(POOL.name, POOLS[1])]).buffer);
    let Asked::Compute { buffers: count, .. } = &asked[3] else { panic!() };
    assert_eq!(buffers[0], count[0], "and the atlas its blades are of");
    assert_eq!(
        (push[..11] == passes[0].0[..11], push[14], push[15], push[16]),
        (true, 138_240, (0x20 + 16) / 4, 0x20 / 4)
    );
    // (a list that no pool's draw can be too big of)
    room(&BLADES, LIST, max_mesh_groups() * 32);
    assert_eq!(self::passes(&grass()).iter().map(|p| p.0[17]).collect::<Vec<_>>(), [0, 1, 2, 4, 4]);
}

#[test]
fn a_camera_away_from_link_has_the_grass_round_it() {
    let _turn = field();
    let circles = |camera: [f32; 3]| {
        for (byte, v) in [64, 68, 72].into_iter().zip(camera) {
            bank3(byte, v.to_bits());
        }
        let asked = grass();
        let Asked::Write(_, middle) = &asked[0] else { panic!() };
        let float = |w: &[u32]| w.iter().map(|w| f32::from_bits(*w)).collect::<Vec<_>>();
        (float(&passes(&asked)[0].0[..5]), float(middle))
    };
    assert_eq!(circles([156.0, 12.0, -480.0]), (vec![156.0, -480.0, 156.0, -480.0, 0.0], vec![156.0, 12.0, -480.0]));
    assert_eq!(circles([100.0, 6.0, -465.0]), (vec![100.0, -480.0, 100.0, -465.0, 0.5], vec![100.0, 4.0, -472.5]));
    // (words that are no place: there is no camera yet)
    for bad in [f32::NAN, f32::INFINITY, 2e6] {
        assert_eq!(circles([100.0, bad, -465.0]), (vec![100.0, -480.0, 100.0, -480.0, 1.0], LINK.to_vec()));
    }
}

#[test]
fn without_an_atlas_or_a_player_the_list_is_empty_and_without_a_list_nothing_is_drawn() {
    let _turn = field();
    fake::with(|f| f.memory.insert(0x6010, 5));
    assert_eq!(
        passes(&grass()).iter().map(|p| p.0[17]).collect::<Vec<_>>(),
        [1, 3, 3, 4, 4],
        "no tile, and a count of none"
    );
    fake::with(|f| (f.memory.insert(0x6010, 4), f.player.take()));
    assert_eq!(passes(&grass()).iter().map(|p| p.0[17]).collect::<Vec<_>>(), [1, 3, 3, 4, 4]);
    fake::with(|f| f.rooms.clear());
    assert!(!fake::dispatch("grass-list", &[48.0], 0) && !fake::dispatch("grass-pools", &[], LIST));
    assert_eq!(fake::asked(), []);
}

#[test]
fn an_atlas_that_does_not_add_up_is_not_read() {
    for (word, wrong) in [(1, 0), (1, 70_000), (12, 513), (12, 4)] {
        let _turn = field();
        fake::with(|f| f.memory.insert(0x6010 + word * 4, wrong));
        assert_eq!(passes(&grass())[0].0[11], 0, "word {word} as {wrong}");
    }
}

#[test]
fn the_lists_grow_and_the_fade_steepens_by_what_the_gpu_counted() {
    let _turn = field();
    let asked = grass();
    let Some(Asked::ReadBack(from)) = asked.iter().find(|a| matches!(a, Asked::ReadBack(_))) else {
        panic!("{asked:?}")
    };
    assert_eq!(from.iter().map(|b| b.size()).collect::<Vec<_>>(), [16, 16, 4]);
    let mut words = [0; READ_WORDS];
    (words[0], words[4], words[8]) = (100, max_mesh_groups() + 1, 150_000);
    fake::with(|f| f.reads = vec![words]);
    // (not there yet)
    assert_eq!(passes(&grass())[0].0[18], 1.25_f32.to_bits());
    assert!(fake::with(|f| f.wanted.is_empty()));
    fake::with(|f| f.gpu_done = true);
    let steeper = 1.25 + 0.75 * 1.25 / 41.0;
    assert_eq!(passes(&grass())[0].0[18], f32::to_bits(steeper), "on the way to 2.25");
    let want = room_for(150_000);
    assert_eq!(want, 196_608);
    let wanted = fake::with(|f| core::mem::take(&mut f.wanted));
    assert_eq!(
        wanted,
        [((BLADES.name, LIST), want), ((POOL.name, POOLS[0]), want), ((POOL.name, POOLS[1]), want)].into()
    );
    // (the list starts a dispatch: no more than one of those runs)
    (words[0], words[4], words[8]) = (0, 0, 5_000_000);
    fake::with(|f| f.reads = vec![words]);
    grass();
    assert_eq!(
        fake::with(|f| (f.wanted[&(BLADES.name, LIST)], f.wanted[&(POOL.name, POOLS[0])])),
        (max_groups() * 64, room_for(5_000_000))
    );
    assert_eq!((room_for(65_536), room_for(u32::MAX)), (131_072, u32::MAX));
}

#[test]
fn how_far_blades_get_their_own_motion_is_an_option() {
    let default = Some(Drawn::DEFAULT);
    assert_eq!([Drawn::parse(""), Drawn::parse("motion=1"), Drawn::parse("motion=far")], [default; 3]);
    assert_eq!(Drawn::parse("x,motion=0"), None);
    assert_eq!(Drawn::parse("motion=35.5"), Some(Drawn { reach: 35.5, show: false }));
    assert_eq!(Drawn::parse("motion=all"), Some(Drawn { reach: 0.0, show: false }));
    assert_eq!(Drawn::parse("motion=show"), Some(Drawn { reach: 20.0, show: true }));
}

#[test]
fn a_pool_is_taken_once_by_its_draw_into_the_scene() {
    let noted = |pool, depth, room| Noted {
        pool,
        ribbon: false,
        depth,
        records: Buffer::NONE,
        room,
        counts: Buffer::NONE,
        goes: Goes::default(),
        cut: 0.0,
    };
    let of = |list: &[(u64, u64)]| {
        let all: Vec<_> = list.iter().enumerate().map(|(i, (p, d))| noted(*p, *d, i as u32)).collect();
        pick(&all, 9).iter().map(|n| n.room).collect::<Vec<_>>()
    };
    assert_eq!(of(&[(1, 0), (2, 9), (1, 9), (2, 9), (1, 9)]), [2, 1]);
    assert_eq!(of(&[(1, 0), (2, 0), (3, 0), (4, 0), (5, 9)]), [0, 1, 2, 3]);
    assert_eq!([slots_for(1), slots_for(138_240 * 2), slots_for(1 << 30)], [LEAST_SLOTS, 20, 22]);
}

/// One draw of each kind of blade in a new frame, and the motion's work. `history`: the upscaler has the frame before.
fn motion_of(sway: f32, history: bool) -> Vec<Asked> {
    fake::with(|f| {
        f.frame += 1;
        f.constants.insert((false, 3, 47 * 4), sway.to_bits());
        f.constants.insert((true, 5, 108 * 4), 0.5_f32.to_bits());
    });
    for (tag, pool) in [("grass-blade", POOLS[0]), ("grass-ribbon", POOLS[1])] {
        fake::with(|f| f.constants.insert((false, 0, 0x770), pool as u32));
        fake::drawn(tag, &[], 9);
    }
    let last = if history { frame() - 1 } else { 0 };
    fake::motion(Motion { depth: 9, frame: frame(), last, tolerance: 64 });
    fake::asked()
}
fn drawn(asked: &[Asked]) -> Vec<(&[Buffer], &[u32], u64)> {
    let of = |a| {
        if let &Asked::DrawMotion { ref buffers, ref push, vertices, .. } = a {
            Some((&buffers[..], &push[..], vertices.size()))
        } else {
            None
        }
    };
    asked.iter().filter_map(of).collect()
}

#[test]
fn a_blade_is_drawn_with_where_it_was_the_frame_before() {
    let _turn = field();
    let first = motion_of(1.0, true);
    assert_eq!(drawn(&first), [], "there is no frame before to pair with");
    let keys = |asked: &[Asked]| -> Vec<(Vec<Buffer>, Vec<u32>, u32)> {
        let of = |a: &Asked| {
            if let Asked::Compute { buffers, push, groups, .. } = a {
                Some((buffers.clone(), push.clone(), groups[0]))
            } else {
                None
            }
        };
        asked.iter().filter_map(of).collect()
    };
    let of_first = keys(&first);
    assert_eq!(of_first.iter().map(|k| k.2).collect::<Vec<_>>(), [2160, 2160]);

    let second = motion_of(2.0, true);
    let draws = drawn(&second);
    assert_eq!(draws.len(), 2);
    let (buffers, push, vertices) = draws[1];
    // (the ribbons' pool, at 0x20 of its binding: records from 0x30, counted in word 11; the table the frame before filled)
    assert_eq!((push[3], push[7], push[11], push[15], vertices), (0x30, 11, 138_240, 1, 16));
    assert_eq!((push[0], push[4]), (2.0_f32.to_bits(), 1.0_f32.to_bits()), "the camera now and then");
    assert_eq!((push[24], push[25], push[26]), (0.5_f32.to_bits(), 64, 20.0_f32.to_bits()));
    assert_eq!(push[27], 2 | 1 << 8 | LEAST_SLOTS << 16 | 2 << 24, "paired, its second pool, the second generation");
    assert_eq!(buffers[2], of_first[1].0[2]);
    assert_eq!(keys(&second)[0].0[3], buffers[2], "and this frame's goes into the other one");

    // (the upscaler lost its history: nothing is paired. A second upscale of a frame: nothing is done)
    assert_eq!(drawn(&motion_of(3.0, false)), []);
    fake::drawn("grass-blade", &[], 9);
    fake::motion(Motion { depth: 9, frame: frame(), last: frame() - 1, tolerance: 64 });
    assert_eq!(fake::asked(), []);
}

#[test]
fn the_games_own_pool_is_read_while_the_game_fills_it() {
    let _turn = field();
    fake::with(|f| f.rooms.values_mut().for_each(|r| (r.filled, r.records) = (false, 500_000)));
    motion_of(1.0, true);
    let asked = motion_of(1.0, true);
    assert_eq!(drawn(&asked)[0].1[11], 138_240);
}

#[test]
fn the_log_says_once_why_blades_have_no_motion_of_their_own() {
    let _turn = field();
    for _ in 0..3 {
        fake::with(|f| {
            f.frame += 1;
            f.constants.insert((false, 0, 0x770), 0);
        });
        fake::drawn("grass-blade", &[], 9);
        fake::motion(Motion { depth: 9, frame: frame(), last: frame() - 1, tolerance: 64 });
    }
    assert_eq!(fake::asked(), []);
    let said = fake::with(|f| f.said.clone());
    let why: Vec<_> = said.iter().filter(|l| l.starts_with("grass motion: none")).collect();
    assert_eq!(why, ["grass motion: none of the blades' own: the draw's program names no pool"]);
}

#[test]
fn a_table_is_cleared_once_in_255_frames() {
    let mut g = Generation::NEW;
    let of: Vec<_> = (0..258).map(|frame| (g.next(frame & 1), g.now)).collect();
    assert_eq!(of[..3], [(true, 1), (true, 2), (false, 3)]);
    assert!(of[2..255].iter().all(|(clears, _)| !clears));
    assert_eq!(of[254..], [(false, 255), (true, 1), (true, 2), (false, 3)]);

    let _turn = field();
    let clears =
        |asked: &[Asked]| asked.iter().filter(|a| matches!(a, Asked::Fill(b, 0) if b.size() > 1 << 20)).count();
    assert_eq!([1.0, 2.0, 3.0].map(|sway| clears(&motion_of(sway, true))), [1, 1, 0]);
}

#[test]
fn the_blades_are_counted_now_and_then() {
    let _turn = field();
    fake::with(|f| (f.gpu_done, f.reads) = (true, vec![[0; READ_WORDS]; 3]));
    let counted: Vec<usize> = (0..33)
        .filter(|_| {
            let asked = motion_of(1.0, true);
            let read = asked.iter().any(|a| matches!(a, Asked::ReadBack(_)));
            assert_eq!(passes(&asked)[0].0[27] >> 2 & 1, u32::from(read), "the shader counts what is read");
            read
        })
        .collect();
    assert_eq!(counted, [0, 16, 32]);
}

#[test]
fn the_motions_tables_grow_with_the_blades_in_reach() {
    let _turn = field();
    let slots = |asked: &[Asked]| passes(asked)[0].0[27] >> 16 & 31;
    let mut words = [0; READ_WORDS];
    (words[0], words[1]) = (800_000, 300_000);
    fake::with(|f| (f.gpu_done, f.reads) = (true, vec![words]));
    assert_eq!(slots(&motion_of(1.0, true)), LEAST_SLOTS);
    let grown = motion_of(1.0, true);
    assert_eq!((slots(&grown), drawn(&grown).len()), (20, 0), "new tables have no frame before");
    assert_eq!(drawn(&motion_of(1.0, true)).len(), 2);
}
