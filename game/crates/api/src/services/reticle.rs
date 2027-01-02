//! The headset's reticle (docs/dev/reference/headset.md#the-reticle): in Third person, a mark in the world where the shot
//! the player aims would land. Where that is, the game's part says ([`game_api::HudGame::shot_mark`]); what it looks like,
//! the VR tab's rows; drawn by the world layer with the mods' shapes, for both eyes in Stereo 3D.
//!
//! Its picture is composed here, white with a dark outline, once for each shape and size asked; the colour and the opacity
//! are the draw's own. It is as large to the eye at any distance, and dimmed, never hidden, where something
//! stands well before it.
//!
//! With the headset off, another View or the Reticle row off, a frame costs a look at the settings.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use game_api::hud::ShotMark;
use game_sites::MainThread;
use host_sys::settings_abi::LsSettings;

use super::Services;
use super::host::{WorldDraw, WorldDrawShape, WorldImage};

/// The ids of the reticle's draws, apart from the shapes' (a handle's id and generation) and the markers'.
const IDS: u64 = 3 << 62;
/// The ids of its pictures, apart from the mods' images.
const IMAGES: u64 = 1 << 63;
/// The side of its drawing, in the units the shapes are drawn in.
const UNITS: f32 = 64.0;
/// Its side at 100 %, in metres for each metre it is away.
const SIDE: f32 = 0.072;
/// The height of the count beside it, in metres for each metre it is away: read as easily whatever the Size.
const COUNT: f32 = 0.035;
/// How the scene covers it and its count (`WorldDraw::occlude`): dimmed where the scene is nearer than a third of its
/// distance (`LSVK_WORLD_OCCLUDE_FADE_WELL`), so each pixel of the count fades as the mark's do.
const FADE_WELL: u8 = 3;

const CLASSIC: i32 = 0;
const DOT: i32 = 1;
const RING: i32 = 2;
const CROSS: i32 = 3;
const SPIN: i32 = 1;
const PULSE: i32 = 2;

/// The Colour row's: White, Gold, Green, Red, Blue, Pink.
const COLORS: [[u8; 3]; 6] = [
    [0xff, 0xff, 0xff],
    [0xff, 0xd3, 0x4d],
    [0x5e, 0xe3, 0x6a],
    [0xff, 0x4d, 0x4d],
    [0x4d, 0xa6, 0xff],
    [0xff, 0x7a, 0xd9],
];

/// What the VR tab's rows ask for.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    shape: i32,
    /// 1.0 at 100 %.
    size: f32,
    /// RGBA, 0 to 1.
    color: [f32; 4],
    animation: i32,
}

/// The reticle the settings ask for: `None` unless the headset is on, its View is Third person and the row is on.
fn look_of(s: &LsSettings) -> Option<Look> {
    if s.headset == 0 || s.headset_view != 1 || s.headset_reticle == 0 {
        return None;
    }
    let [r, g, b] = COLORS[usize::try_from(s.headset_reticle_color).unwrap_or(0).min(COLORS.len() - 1)];
    Some(Look {
        shape: s.headset_reticle_shape,
        size: s.headset_reticle_size.clamp(50, 200) as f32 / 100.0,
        color: [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            s.headset_reticle_opacity.clamp(25, 100) as f32 / 100.0,
        ],
        animation: s.headset_reticle_animation,
    })
}

/// How far (x, y) is from a shape's edge, in units from its middle: negative inside.
fn distance(shape: i32, x: f32, y: f32) -> f32 {
    let r = x.hypot(y);
    let (x, y) = (x.abs(), y.abs());
    // (a bar outwards on each side, `from` to `to` out, its ends rounded by `round`)
    let bars = |from: f32, to: f32, thick: f32, round: f32| {
        let bar = |along: f32, across: f32| {
            let qx = (along - (from + to) / 2.0).abs() - (to - from) / 2.0 + round;
            let qy = across - thick / 2.0 + round;
            qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - round
        };
        bar(x, y).min(bar(y, x))
    };
    let ring = (r - 14.0).abs() - 2.5;
    match shape {
        CLASSIC => (r - 2.2).min(bars(16.0, 28.0, 3.4, 1.7)),
        DOT => r - 5.5,
        RING => ring,
        CROSS => bars(6.0, 21.0, 3.4, 0.0),
        _ => ring.min(r - 3.5),
    }
}

/// The side in pixels of a picture of that size: somewhat more than the headset's picture has there, and odd, so that a
/// thin line through the middle is on a row of them and not between two.
fn side_of(size: f32) -> u32 {
    (96.0 * size) as u32 | 1
}

/// A shape drawn `side` pixels wide: RGBA8, white, with a dark outline so that it reads on snow and in a cave alike.
fn picture(shape: i32, side: u32) -> Arc<[u8]> {
    let unit = UNITS / side as f32;
    let at = |i: u32| (i as f32 + 0.5) * unit - UNITS / 2.0;
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let d = distance(shape, at(x), at(y));
            let covered = |d: f32| (0.5 - d / unit).clamp(0.0, 1.0);
            let ink = covered(d);
            let alpha = ink + (1.0 - ink) * covered(d - 2.0) * 0.8;
            let white = if alpha > 0.0 { ink / alpha } else { 0.0 };
            let [white, alpha] = [white, alpha].map(|v| (v * 255.0).round() as u8);
            out.extend([white, white, white, alpha]);
        }
    }
    out.into()
}

/// The animation at `ns`: its turn, and its size's factor.
fn motion(animation: i32, ns: i64) -> (f32, f32) {
    // (in f64: a run is hours long)
    let t = ns as f64 / 1e9;
    match animation {
        // (a quarter turn a second)
        SPIN => (((t / 4.0).fract() as f32) * 4.0 * FRAC_PI_2, 1.0),
        PULSE => (0.0, 1.0 + 0.12 * (((t * 1.1).fract() as f32) * TAU).sin()),
        _ => (0.0, 1.0),
    }
}

/// The reticle at a mark, and beside it the ammunition left, as the game has it beside its own.
fn draws(look: &Look, image: &WorldImage, mark: &ShotMark, ns: i64) -> Vec<WorldDraw> {
    let (turn, breath) = motion(look.animation, ns);
    let side = SIDE * look.size * mark.away;
    let draw = |id, color, shape| WorldDraw {
        id: IDS | id,
        shape,
        color,
        width: 0.0,
        occlude: FADE_WELL,
        max_distance: 0.0,
        fade: 0.0,
    };
    let billboard = |at, text, image, size, turn| WorldDrawShape::Billboard {
        at,
        text,
        image,
        background: [0.0; 4],
        size,
        pixels: false,
        centred: true,
        turn,
    };
    let mut out = vec![draw(0, look.color, billboard(mark.at, None, Some(image.clone()), side * breath, turn))];
    if let Some(ammo) = mark.ammo {
        let high = COUNT * mark.away;
        let beside = |right: f32, up: f32| -> [f32; 3] {
            std::array::from_fn(|i| mark.at[i] + mark.right[i] * right + mark.up[i] * up)
        };
        let (right, up) = (side / 2.0 + high * 0.7, side * 0.4);
        let off = high * 0.06;
        let text = |at| billboard(at, Some(ammo.to_string()), None, high, 0.0);
        out.push(draw(1, [0.0, 0.0, 0.0, 0.8], text(beside(right + off, up - off))));
        out.push(draw(2, [1.0; 4], text(beside(right, up))));
    }
    out
}

/// Frames with nothing aimed after which a renderer that did not draw the reticle is tried again: two seconds, longer than
/// between two shots, so that the game's own mark does not come and go with each. (Two slingshot shots are a fifth of a
/// second less apart than the button is let go, and none with it let go for less.)
const PUT_AWAY_FRAMES: u8 = 120;

/// The reticle between two frames.
#[derive(Default)]
pub(crate) struct ReticleService {
    /// The game's part was asked for a mark the last frame.
    on: bool,
    /// One was drawn the last frame.
    drawn: bool,
    /// The game's own mark stays for this aim, the renderer not having drawn this one: the frames it still does.
    kept_back: u8,
    /// The picture last made, and what it is of.
    image: Option<((i32, u32), WorldImage)>,
    /// Pictures made so far.
    made: u64,
}

impl ReticleService {
    fn image(&mut self, look: &Look) -> WorldImage {
        let of = (look.shape, side_of(look.size));
        if let Some((was, image)) = &self.image
            && *was == of
        {
            return image.clone();
        }
        self.made += 1;
        let (shape, side) = of;
        let image = WorldImage { id: IMAGES | self.made, rgba: picture(shape, side), width: side, height: side };
        self.image = Some((of, image.clone()));
        image
    }
}

impl Services {
    /// The reticle's draws this frame, `None` when there are none and were none the last.
    pub(crate) fn reticle_step(&self, main: &MainThread) -> Option<Vec<WorldDraw>> {
        // (where the renderer does not draw the world layer, the game's own mark stays)
        let drawn = || self.hosts().world.as_ref().is_some_and(|w| w.drawn());
        let mut r = self.reticle.borrow_mut();
        let look = host_sys::settings_link::now().and_then(look_of).filter(|_| {
            if !drawn() {
                r.kept_back = PUT_AWAY_FRAMES;
            } else if r.kept_back > 0 {
                r.kept_back = if self.game.hud.shot_aimed() { PUT_AWAY_FRAMES } else { r.kept_back - 1 };
            }
            r.kept_back == 0
        });
        if look.is_none() && !r.on {
            return None;
        }
        r.on = look.is_some();
        let mark = self.game.hud.shot_mark(main, r.on);
        let out = match (look, mark) {
            (Some(look), Some(mark)) => draws(&look, &r.image(&look), &mark, host_sys::time::now_ns()),
            _ => Vec::new(),
        };
        let was = std::mem::replace(&mut r.drawn, !out.is_empty());
        (was || r.drawn).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::MemDisk;
    use crate::services::host::{Hosts, WorldSink};
    use game_api::{GameParts, HudGame};
    use host_sys::fake;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn mark(ammo: Option<u32>) -> ShotMark {
        ShotMark { at: [1.0, 2.0, 13.0], away: 10.0, right: [-1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0], ammo }
    }

    /// The headset's Third person with the reticle's rows as they come: on, Classic, 100 %, White, 100 %, Spin.
    fn third() -> LsSettings {
        LsSettings {
            headset: 1,
            headset_view: 1,
            headset_reticle: 1,
            headset_reticle_size: 100,
            headset_reticle_opacity: 100,
            headset_reticle_animation: SPIN,
            ..LsSettings::new(1)
        }
    }

    #[test]
    fn the_rows_as_they_come_are_a_white_classic_at_100_percent_that_spins() {
        let look = look_of(&third()).expect("the Reticle row is on");
        assert_eq!(look, Look { shape: CLASSIC, size: 1.0, color: [1.0; 4], animation: SPIN });
    }

    #[test]
    fn there_is_one_only_with_the_headset_on_in_third_person_and_the_row_on() {
        for (what, s) in [
            ("no headset", LsSettings { headset: 0, ..third() }),
            ("the Screen view", LsSettings { headset_view: 0, ..third() }),
            ("the row off", LsSettings { headset_reticle: 0, ..third() }),
        ] {
            assert_eq!(look_of(&s), None, "{what}");
        }
    }

    #[test]
    fn a_setting_out_of_its_range_is_held_to_it() {
        let look = look_of(&LsSettings {
            headset_reticle_size: 9000,
            headset_reticle_opacity: 0,
            headset_reticle_color: 99,
            ..third()
        })
        .unwrap();
        assert_eq!((look.size, look.color[3]), (2.0, 0.25));
        assert_eq!(look.color[0], 1.0, "the last colour, Pink");
        assert_eq!(look_of(&LsSettings { headset_reticle_size: 0, ..third() }).unwrap().size, 0.5);
        assert_eq!(look_of(&LsSettings { headset_reticle_color: -1, ..third() }).unwrap().color, [1.0; 4]);
    }

    /// Each shape by where it is white (units from its middle, right and down) and where there is nothing.
    #[test]
    fn each_shape_is_drawn_where_it_should_be() {
        let drawn = |name: &str, shape: i32, white: &[(f32, f32)], clear: &[(f32, f32)]| {
            let picture = picture(shape, 64);
            let at = |x: f32, y: f32| &picture[((y + 32.0) as usize * 64 + (x + 32.0) as usize) * 4..][..4];
            for &(x, y) in white {
                assert_eq!(at(x, y), [255; 4], "{name}: white at ({x}, {y})");
            }
            for &(x, y) in clear {
                assert_eq!(at(x, y)[3], 0, "{name}: nothing at ({x}, {y})");
            }
        };
        let sides = [(0.0, 0.0), (22.0, 0.0), (-22.0, 0.0), (0.0, 22.0), (0.0, -22.0)];
        drawn("Classic: a point and four bars round it", CLASSIC, &sides, &[(9.0, 0.0), (16.0, 16.0)]);
        drawn("Dot", DOT, &[(0.0, 0.0), (4.0, 0.0)], &[(10.0, 0.0)]);
        drawn("Ring", RING, &[(14.0, 0.0), (0.0, -14.0), (9.9, 9.9)], &[(0.0, 0.0)]);
        drawn("Cross", CROSS, &[(12.0, 0.0), (-12.0, 0.0), (0.0, 19.0), (0.0, -8.0)], &[(0.0, 0.0), (12.0, 12.0)]);
        drawn("Ring dot", 4, &[(0.0, 0.0), (14.0, 0.0), (0.0, -14.0)], &[(8.0, 0.0)]);
    }

    #[test]
    fn a_picture_has_a_dark_outline_and_nothing_at_its_edges() {
        for (shape, size) in (0..5).flat_map(|shape| [0.5, 1.0, 2.0].map(|size| (shape, size))) {
            let side = side_of(size);
            let p = picture(shape, side);
            assert_eq!(p.len(), (side * side * 4) as usize);
            let (px, side) = (p.as_chunks::<4>().0, side as usize);
            assert!(px.iter().any(|c| c[0] < 40 && c[3] > 180), "shape {shape}, size {size}: dark round it");
            for i in 0..side {
                for at in [i, (side - 1) * side + i, i * side, i * side + side - 1] {
                    assert_eq!(px[at][3], 0, "shape {shape}, size {size}: cut by its edge");
                }
            }
        }
    }

    /// At 50 %, as wide as an eye's picture of 2064 pixels over 103 degrees shows it (825 pixels for a metre, a metre away).
    #[test]
    fn the_thinnest_stroke_at_the_smallest_size_is_a_pixel_and_a_half_of_the_eye() {
        let side = side_of(0.5);
        let eye_pixels = 825.0 * SIDE * 0.5 / side as f32;
        // (each stroke crossed from top to bottom: how far right of the middle, and from where to where down)
        for (name, shape, right, down) in [
            ("Classic's bar", CLASSIC, 22.0, -6.0..6.0),
            ("Classic's point", CLASSIC, 0.0, -6.0..6.0),
            ("Dot", DOT, 0.0, -9.0..9.0),
            ("Ring", RING, 0.0, 8.0..20.0),
            ("Cross's bar", CROSS, 13.0, -6.0..6.0),
            ("Ring dot's ring", 4, 0.0, 8.0..20.0),
            ("Ring dot's point", 4, 0.0, -6.0..6.0),
        ] {
            let p = picture(shape, side);
            let x = ((right / UNITS + 0.5) * side as f32) as u32;
            let white: f32 = (0..side)
                .filter(|&y| down.contains(&((y as f32 + 0.5) * UNITS / side as f32 - UNITS / 2.0)))
                .map(|y| &p[((y * side + x) * 4) as usize..][..4])
                .map(|c| f32::from(c[0]) * f32::from(c[3]) / (255.0 * 255.0))
                .sum();
            assert!(white * eye_pixels >= 1.5, "{name}: {:.2} pixels wide to the eye", white * eye_pixels);
        }
    }

    /// The Size row as the VR tab has it: its ends, its step and its default.
    #[test]
    fn the_size_row_starts_at_the_size_the_reticle_was_seen_and_judged_at() {
        let manifest = include_str!("../../../../mods/graphics/mod.toml");
        let table = mod_manifest::to_value(manifest.as_bytes()).expect("graphics mod.toml");
        let rows = table["settings"].as_array().expect("settings");
        let row = rows.iter().find(|s| s["id"].as_str() == Some("headset_reticle_size")).expect("the Size row");
        let n = |key: &str| row[key].as_i64().unwrap_or_else(|| panic!("{key}")) as i32;
        assert_eq!((n("min"), n("max"), n("step")), (50, 200, 25));
        let size = |percent| look_of(&LsSettings { headset_reticle_size: percent, ..third() }).unwrap().size;
        assert_eq!((size(n("min")), size(n("max"))), (0.5, 2.0), "both ends of the row are drawn");
        let drawn = SIDE * size(n("default"));
        assert!((drawn - 0.072).abs() < 1e-6, "the default is {drawn} m wide for each metre, not 0.072");
    }

    #[test]
    fn it_is_as_large_to_the_eye_at_any_distance_and_its_count_as_large_at_any_size() {
        let image = ReticleService::default().image(&look_of(&third()).unwrap());
        let sizes = |size: i32, away: f32| {
            let s = LsSettings { headset_reticle_size: size, headset_reticle_animation: 0, ..third() };
            let m = ShotMark { away, ..mark(Some(5)) };
            draws(&look_of(&s).unwrap(), &image, &m, 0)
                .iter()
                .map(|d| match &d.shape {
                    WorldDrawShape::Billboard { size, .. } => size / away,
                    other => panic!("a billboard, not {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let near = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
        for away in [1.0, 10.0, 300.0] {
            assert!(near(&sizes(100, away), &[0.072, 0.035, 0.035]), "100 %, {away} m: {:?}", sizes(100, away));
            assert!(near(&sizes(50, away), &[0.036, 0.035, 0.035]), "50 %, {away} m: {:?}", sizes(50, away));
        }
    }

    #[test]
    fn it_is_centred_on_its_point_dimmed_where_covered_with_its_count_to_the_right() {
        let look = look_of(&LsSettings { headset_reticle_color: 1, headset_reticle_opacity: 50, ..third() }).unwrap();
        let image = ReticleService::default().image(&look);
        assert_eq!(draws(&look, &image, &mark(None), 0).len(), 1, "no count: the reticle alone");
        let d = draws(&look, &image, &mark(Some(30)), 0);
        for one in &d {
            assert_eq!((one.occlude, one.max_distance), (3, 0.0), "dimmed where well covered, at any distance");
        }
        let WorldDrawShape::Billboard { at, image: Some(_), centred: true, pixels: false, .. } = &d[0].shape else {
            panic!("a centred picture: {:?}", d[0].shape);
        };
        assert_eq!((*at, d[0].color[3]), ([1.0, 2.0, 13.0], 0.5));
        let WorldDrawShape::Billboard { at, text: Some(text), turn, .. } = &d[2].shape else { panic!("its count") };
        assert_eq!((text.as_str(), *turn, d[2].color), ("30", 0.0, [1.0; 4]));
        // (half of 0.72 m wide, and the number's own half: to the picture's right, which is -x here)
        assert!(at[0] < 1.0 - 0.36 && at[1] > 2.0, "beside it, up a little: {at:?}");
    }

    #[test]
    fn spin_turns_a_quarter_a_second_and_pulse_breathes() {
        let s = 1_000_000_000;
        assert_eq!(motion(0, 7 * s), (0.0, 1.0), "Off");
        assert_eq!(motion(SPIN, 0), (0.0, 1.0));
        assert!((motion(SPIN, s).0 - FRAC_PI_2).abs() < 1e-4);
        assert!((motion(SPIN, 100_001 * s).0 - FRAC_PI_2).abs() < 1e-3, "as smooth a day later");
        let sizes: Vec<f32> = (0..1000).map(|i| motion(PULSE, i * s / 1000).1).collect();
        let (low, high) = sizes.iter().fold((2.0f32, 0.0f32), |(l, h), &v| (l.min(v), h.max(v)));
        assert!((low - 0.88).abs() < 1e-3 && (high - 1.12).abs() < 1e-3, "12 % in and out: {low} to {high}");
    }

    /// The sums that keep the ground from dimming it (gpu/vk/tests/world/world_layer.cpp) have its lowest point here.
    #[test]
    fn nothing_of_it_is_lower_than_the_ground_sums_have_it() {
        for percent in [50, 100, 200] {
            let look = look_of(&LsSettings { headset_reticle_size: percent, ..third() }).unwrap();
            let size = percent as f32 / 100.0;
            let lowest = 0.072 / 2.0 * size * 1.12;
            let image = ReticleService::default().image(&look);
            let mut mark = mark(Some(30));
            (mark.at, mark.away) = ([0.0; 3], 1.0);
            for (i, d) in draws(&look, &image, &mark, 0).iter().enumerate() {
                let WorldDrawShape::Billboard { at, size: high, .. } = &d.shape else { panic!("{:?}", d.shape) };
                // (the mark at the largest Pulse makes it)
                let grows = if i == 0 { 1.12 } else { 1.0 };
                let low = high * grows / 2.0 - at[1];
                assert!(low <= lowest + 1e-6, "{percent} %, draw {i}: expected at most {lowest} m down, seen {low}");
            }
        }
    }

    #[test]
    fn a_picture_is_made_again_only_for_another_shape_or_size() {
        let mut r = ReticleService::default();
        let look = look_of(&third()).unwrap();
        let first = r.image(&look).id;
        assert_eq!(r.image(&Look { color: [0.5; 4], animation: PULSE, ..look }).id, first, "the colour is the draw's");
        let dot = r.image(&Look { shape: DOT, ..look }).id;
        let small = r.image(&Look { shape: DOT, size: 0.5, ..look }).id;
        assert!(first != dot && dot != small, "never an old id for a new picture");
    }

    /// A game that answers what it is told to, and keeps what it was asked.
    #[derive(Default)]
    struct Hud {
        mark: Mutex<Option<ShotMark>>,
        asked: Mutex<Vec<bool>>,
    }

    impl HudGame for Hud {
        fn shot_mark(&self, _: &MainThread, on: bool) -> Option<ShotMark> {
            self.asked.lock().unwrap().push(on);
            self.mark.lock().unwrap().filter(|_| on)
        }
        fn shot_aimed(&self) -> bool {
            self.mark.lock().unwrap().is_some()
        }
    }

    /// What was published, and whether the renderer draws none of it.
    #[derive(Default)]
    struct Sink(Mutex<Vec<usize>>, AtomicBool);

    impl WorldSink for Sink {
        fn publish(&self, shapes: &[WorldDraw]) {
            self.0.lock().unwrap().push(shapes.len());
        }
        fn drawn(&self) -> bool {
            !self.1.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn it_is_published_while_there_is_a_mark_and_taken_away_once() {
        let main = MainThread::for_tests();
        let (hud, sink) = (Arc::new(Hud::default()), Arc::new(Sink::default()));
        let game = GameParts { hud: Arc::clone(&hud) as Arc<dyn HudGame>, ..GameParts::default() };
        let mut s = Services::new(crate::services::ServicesConfig {
            game,
            ..Services::config_for_tests(Arc::new(MemDisk::new()) as Arc<dyn crate::disk::Disk>)
        });
        s.set_hosts(Hosts { world: Some(Arc::clone(&sink) as Arc<dyn WorldSink>), ..Hosts::default() });
        fake::set_now(1);
        let mut frame = |on: i32, at: Option<ShotMark>| {
            let set: &'static LsSettings = Box::leak(Box::new(LsSettings { headset_reticle: on, ..third() }));
            assert!(host_sys::settings_link::apply(set, set));
            *hud.mark.lock().unwrap() = at;
            s.gfx_step(&main);
            (std::mem::take(&mut *hud.asked.lock().unwrap()), std::mem::take(&mut *sink.0.lock().unwrap()))
        };
        assert_eq!(frame(0, Some(mark(None))), (vec![], vec![]), "the row off: nothing asked, nothing published");
        assert_eq!(frame(1, None), (vec![true], vec![]), "on, nothing aimed");
        assert_eq!(frame(1, Some(mark(None))), (vec![true], vec![1]));
        assert_eq!(frame(1, Some(mark(Some(3)))), (vec![true], vec![3]), "with its count");
        assert_eq!(frame(1, None), (vec![true], vec![0]), "gone: an empty list, once");
        assert_eq!(frame(1, None), (vec![true], vec![]));
        assert_eq!(frame(1, Some(mark(None))), (vec![true], vec![1]));
        assert_eq!(frame(0, Some(mark(None))), (vec![false], vec![0]), "turned off: the game's part told, and gone");
        assert_eq!(frame(0, Some(mark(None))), (vec![], vec![]), "then nothing");
        // (a renderer that does not draw the world layer: the game's part is told, so the game's own mark is back)
        assert_eq!(frame(1, Some(mark(None))), (vec![true], vec![1]));
        sink.1.store(true, Ordering::Relaxed);
        assert_eq!(frame(1, Some(mark(None))), (vec![false], vec![0]), "not drawn: as with the row off");
        assert_eq!(frame(1, Some(mark(None))), (vec![], vec![]));
        // (told it can be again, as it is with nothing listed: not in this aim, nor between two shots, or each would come and go)
        sink.1.store(false, Ordering::Relaxed);
        for _ in 0..3 {
            assert!((0..200).all(|_| frame(1, Some(mark(None))) == (vec![], vec![])), "the same aim: the game's own");
            assert!((0..119).all(|_| frame(1, None) == (vec![], vec![])), "between two shots, just under two seconds");
        }
        assert_eq!(frame(1, Some(mark(None))), (vec![], vec![]));
        let away = (0..500).take_while(|_| frame(1, None) == (vec![], vec![])).count();
        assert_eq!(away, 119, "put away for two seconds: tried again at the 120th frame");
        assert_eq!(frame(1, Some(mark(None))), (vec![true], vec![1]), "drawn again");
    }
}
