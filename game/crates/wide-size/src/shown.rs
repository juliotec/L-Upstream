//! What the start and the running game's mods tell each other of a picture that is not 16:9: how wide it is, and what the
//! renderer shows beside a menu. A game's widescreen mod reads the one and sets the other.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::{Ratio, Size};

/// What shows around the middle 16:9 of a picture of another shape (`game.h`'s `GameWideSides`): beside it on a wider
/// one, above and below it on a narrower one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sides {
    /// The middle 16:9's left edge, a share of the width (its right edge is `1 - x0`); 0 with no sides.
    pub x0: f32,
    /// The middle 16:9's top edge, a share of the height (its bottom edge is `1 - y0`), on a picture narrower than it; 0
    /// with nothing above and below.
    pub y0: f32,
    /// 0 no sides, 1 out of focus, 2 black.
    pub side: i32,
    /// The sides may show: the renderer keeps its scale pass ready for them.
    pub possible: bool,
}

impl Sides {
    /// No sides: the picture as the game draws it.
    pub const NONE: Sides = Sides { x0: 0.0, y0: 0.0, side: 0, possible: false };

    /// The sides of a picture `k` times as wide as 16:9: out of focus (1), black (2) or none now (0).
    #[must_use]
    pub fn of(k: f32, side: i32) -> Sides {
        if k <= 1.0 {
            return Sides::NONE;
        }
        Sides { x0: if side == 0 { 0.0 } else { (1.0 - 1.0 / k) / 2.0 }, side, possible: true, ..Sides::NONE }
    }

    /// As [`Sides::of`], and on a narrower picture what is above and below its middle 16:9: a movie's bars.
    #[must_use]
    pub fn around(k: f32, side: i32) -> Sides {
        if k >= 1.0 || k <= 0.0 {
            return Sides::of(k, side);
        }
        Sides { y0: if side == 0 { 0.0 } else { (1.0 - k) / 2.0 }, side, possible: true, ..Sides::NONE }
    }
}

/// The values of a game's Ultrawide menus row. Its key, its default and the name of 0 are the game's own.
pub mod menus {
    /// The menus in the middle 16:9, what is beside them out of focus.
    pub const BLURRED: i64 = 1;
    /// The menus in the middle 16:9, black beside them.
    pub const BLACK: i64 = 2;
    /// The menus drawn out to the picture's edges.
    pub const EXTENDED: i64 = 3;

    /// What the renderer shows beside a menu (`Sides::side`): 0 is the game's own picture.
    #[must_use]
    pub fn side(value: i64) -> i32 {
        match value {
            BLURRED => 1,
            BLACK => 2,
            _ => 0,
        }
    }
}

/// The picture's width over a 16:9 one's of its height, an f32's bits.
static WIDER: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
/// The picture's width, its height in the high half.
static PICTURE: AtomicU64 = AtomicU64::new(0);
/// The sides set: the bits of `x0` or `y0`, `side` over them (2 bits), `possible` over that, whether it is `y0` over that.
static SIDES: AtomicU64 = AtomicU64::new(0);

/// The room a game needs for its render targets in a picture `size`, when it has `bytes` for one of `game`: as many times as
/// the pixels, up to a whole MB; never less than its own.
#[must_use]
pub fn for_pixels(bytes: u64, game: Size, size: Size) -> u64 {
    const MB: u64 = 1 << 20;
    let pixels = |(w, h): Size| u64::from(w) * u64::from(h);
    let (of, to) = (pixels(game), pixels(size));
    if of == 0 || to <= of {
        return bytes;
    }
    bytes.saturating_mul(to).div_ceil(of).next_multiple_of(MB)
}

/// How much of the canvas, made for 16:9, shows across and up on a picture `k` times as wide as 16:9 when the 2D keeps its
/// shape: more across on a wider one, more up and down on a narrower one. (The 2D's projection is divided by them.)
#[must_use]
pub fn canvas(k: f32) -> [f32; 2] {
    if k > 1.0 {
        [k, 1.0]
    } else if k > 0.0 {
        [1.0, 1.0 / k]
    } else {
        [1.0, 1.0]
    }
}

/// A camera's vertical angle, degrees, for the game's `degrees` on a picture `k` times as wide as 16:9: a wider one keeps
/// it and shows more at the sides; a narrower one is opened up and down, so its sides show what they do at 16:9.
#[must_use]
pub fn angle(degrees: f32, k: f32) -> f32 {
    if k <= 0.0 || k >= 1.0 {
        return degrees;
    }
    (((degrees.to_radians() / 2.0).tan() / k).atan() * 2.0).to_degrees()
}

/// The picture the game draws, from its start.
#[allow(clippy::cast_possible_truncation, reason = "a ratio of two sizes")]
pub fn set_picture(size: Size) {
    let game = Ratio::GAME.to_f64();
    let k = if Ratio::of(size) == Ratio::NONE { 1.0 } else { Ratio::of(size).to_f64() / game };
    // (16:9 to a rounding of its sides to 8 pixels)
    let k = if (k - 1.0).abs() > 0.01 { k } else { 1.0 };
    WIDER.store((k as f32).to_bits(), Ordering::Relaxed);
    PICTURE.store(u64::from(size.0) | u64::from(size.1) << 32, Ordering::Relaxed);
}

/// The picture's size; 0 either way: the game's own.
#[must_use]
pub fn picture() -> Size {
    let s = PICTURE.load(Ordering::Relaxed);
    let low = |v: u64| u32::try_from(v & 0xffff_ffff).unwrap_or(0);
    (low(s), low(s >> 32))
}

/// How many times as wide as 16:9 the picture is: 1 for the game's own, under 1 for a narrower one.
#[must_use]
pub fn wider() -> f32 {
    f32::from_bits(WIDER.load(Ordering::Relaxed))
}

/// The sides from the next present on.
pub fn set_sides(s: Sides) {
    let side = u64::from(s.side.clamp(0, 2).unsigned_abs());
    let down = s.y0 > 0.0;
    let edge = if down { s.y0 } else { s.x0 };
    SIDES.store(
        u64::from(edge.to_bits()) | side << 32 | u64::from(s.possible) << 34 | u64::from(down) << 35,
        Ordering::Relaxed,
    );
}

/// The sides set last.
#[must_use]
pub fn sides() -> Sides {
    let s = SIDES.load(Ordering::Relaxed);
    let low = |v: u64| u32::try_from(v & 0xffff_ffff).unwrap_or(0);
    let (edge, down) = (f32::from_bits(low(s)), s >> 35 & 1 != 0);
    Sides {
        x0: if down { 0.0 } else { edge },
        y0: if down { edge } else { 0.0 },
        side: i32::from((s >> 32 & 1) != 0) + 2 * i32::from((s >> 33 & 1) != 0),
        possible: s >> 34 & 1 != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_wider_or_the_games_own() {
        for (size, k) in
            [((0, 0), 1.0), ((2560, 1440), 1.0), ((1360, 768), 1.0), ((5120, 1440), 2.0), ((2304, 1440), 0.9)]
        {
            set_picture(size);
            assert!((wider() - k).abs() < 1e-6, "{size:?}: {}", wider());
        }
        set_picture((0, 0));
    }

    #[test]
    fn a_larger_picture_needs_more_room() {
        const MB: u64 = 1 << 20;
        let of = |bytes, size| for_pixels(bytes, (2560, 1440), size);
        assert_eq!([of(100 * MB, (3840, 2160)), of(MB + 1, (3840, 2160))], [225 * MB, 3 * MB]);
        assert_eq!([(2560, 1440), (1920, 1080), (0, 0)].map(|s| of(MB + 1, s)), [MB + 1; 3], "never less");
        assert_eq!(for_pixels(MB, (0, 0), (3840, 2160)), MB);
    }

    #[test]
    fn the_centred_menus_have_sides() {
        assert_eq!([0, menus::BLURRED, menus::BLACK, menus::EXTENDED, 9].map(menus::side), [0, 1, 2, 0, 0]);
    }

    #[test]
    fn the_whole_canvas_shows_on_any_shape() {
        assert_eq!([2.0, 1.0, 0.75, 0.0].map(canvas), [[2.0, 1.0], [1.0, 1.0], [1.0, 1.0 / 0.75], [1.0, 1.0]]);
    }

    #[test]
    fn a_narrow_picture_is_opened_up_and_down() {
        assert_eq!([angle(50.0, 2.0), angle(50.0, 1.0), angle(50.0, 0.0)], [50.0; 3]);
        let taller = angle(60.0, 0.75);
        assert!(((taller.to_radians() / 2.0).tan() * 0.75 - 30f32.to_radians().tan()).abs() < 1e-5, "{taller}");
    }

    #[test]
    fn the_sides_are_told_as_they_are_set() {
        assert_eq!(sides(), Sides::NONE);
        for s in [Sides::of(2.0, 1), Sides::of(1.25, 2), Sides::of(2.0, 0), Sides::of(1.0, 1), Sides::around(0.75, 2)] {
            set_sides(s);
            assert_eq!(sides(), s);
        }
        assert_eq!((Sides::of(2.0, 1).x0, Sides::of(1.0, 1)), (0.25, Sides::NONE));
        assert_eq!(Sides::of(0.75, 1), Sides::NONE, "a menu fills a narrower picture");
        assert_eq!(Sides::around(0.75, 2), Sides { x0: 0.0, y0: 0.125, side: 2, possible: true });
        assert_eq!((Sides::around(2.0, 2), Sides::around(1.0, 2)), (Sides::of(2.0, 2), Sides::NONE));
        set_sides(Sides::NONE);
    }
}
