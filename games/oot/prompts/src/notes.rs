//! The ocarina's note icons: a disc with an arrow cut out, for a note on a way of the right stick, as the N64's C buttons
//! were drawn (kingo's look, #1303), and one with the N64's A cut out, for the low D with N64 ocarina button prompts on. In
//! texts they are icons of the prompts' font ([`icons`]), on the staff pictures of the notes' textures (textures.rs).

use build_assets::font::outline::{Contour, Outline, Seg};
use build_assets::prompts::glyphs::{Bounds, K, contour, square_of};

/// How many there are: the right stick's ways (up, down, left, right: `HOS_PAD_RS_UP` on), then the N64's A.
const ICONS: usize = 5;

/// The font's icons of the notes ([`disc`]), each in the box `b`. game-core's prompts.rs `font_write` points each note's code
/// of the ocarina's hint at its icon's (`DISC_BASE`).
pub fn icons(b: Bounds) -> Vec<(String, Outline)> {
    (0..ICONS).map(|icon| (format!("note_disc_{icon}"), disc(icon, b))).collect()
}

/// The N64's A as a note icon cuts it out of its disc ([`disc`]'s fifth, textures.rs `a_note`): its outline, x right and
/// y up, in the disc's radii from its centre. Its legs' sides are parallel; its counter is [`N64_A_COUNTER`].
pub const N64_A: [(f64, f64); 8] = [
    (-0.08, 0.55),
    (0.08, 0.55),
    (0.41, -0.55),
    (0.23, -0.55),
    (0.155, -0.3),
    (-0.155, -0.3),
    (-0.23, -0.55),
    (-0.41, -0.55),
];
/// The N64's A's counter, the triangle inside it above its bar ([`N64_A`]'s units).
pub const N64_A_COUNTER: [(f64, f64); 3] = [(0.0, 0.217), (0.107, -0.14), (-0.107, -0.14)];

/// A note icon in the box of the game's icon `b` (`icon`: the right stick's way, 0 up, 1 down, 2 left, 3 right; 4 the
/// N64's A): a disc with an arrow cut out pointing that way, as textures.rs `arrow_note` draws the staff's, or with the
/// N64's A cut out, as its `a_note`.
fn disc(icon: usize, b: Bounds) -> Outline {
    let (side, cx, cy) = square_of(b);
    let r = side / 2.0;
    let k = K * r;
    let mut o = Outline::default();
    let circle = Contour {
        start: (cx + r, cy),
        segs: vec![
            Seg::Cubic((cx + r, cy + k), (cx + k, cy + r), (cx, cy + r)),
            Seg::Cubic((cx - k, cy + r), (cx - r, cy + k), (cx - r, cy)),
            Seg::Cubic((cx - r, cy - k), (cx - k, cy - r), (cx, cy - r)),
            Seg::Cubic((cx + k, cy - r), (cx + r, cy - k), (cx + r, cy)),
        ],
    };
    contour(&mut o, 1.0, circle);
    if icon == 4 {
        // (the A cut out, its counter left white)
        let at = |ps: &[(f64, f64)]| {
            let mut pts = ps.iter().map(|&(x, y)| (cx + x * r, cy + y * r));
            let start = pts.next().unwrap_or((cx, cy));
            Contour { start, segs: pts.chain([start]).map(Seg::Line).collect() }
        };
        contour(&mut o, -1.0, at(&N64_A));
        contour(&mut o, 1.0, at(&N64_A_COUNTER));
        return o;
    }
    // (y up here: up is +y; the triangle's half length and half width as arrow_note's, a little off centre toward its tip)
    let tip: (f64, f64) = [(0.0, 1.0), (0.0, -1.0), (-1.0, 0.0), (1.0, 0.0)][icon.min(3)];
    let a = side * 0.26;
    let side_way = (-tip.1, tip.0);
    let (tx, ty) = (cx + tip.0 * a / 6.0, cy + tip.1 * a / 6.0);
    let arrow = Contour {
        start: (tx + tip.0 * a, ty + tip.1 * a),
        segs: vec![
            Seg::Line((tx - tip.0 * a + side_way.0 * a, ty - tip.1 * a + side_way.1 * a)),
            Seg::Line((tx - tip.0 * a - side_way.0 * a, ty - tip.1 * a - side_way.1 * a)),
            Seg::Line((tx + tip.0 * a, ty + tip.1 * a)),
        ],
    };
    contour(&mut o, -1.0, arrow);
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(c: &Contour) -> Bounds {
        Outline { contours: vec![c.clone()] }.bounds().unwrap()
    }

    #[test]
    fn a_note_disc_is_a_disc_with_its_way_cut_out() {
        for way in 0..4 {
            let o = disc(way, (0.0, 0.0, 100.0, 100.0));
            let areas: Vec<f64> = o.contours.iter().map(Outline::contour_area).collect();
            assert!(areas.len() == 2 && areas[0] > 0.0 && areas[1] < 0.0, "{way}: {areas:?}");
            let (x0, y0, x1, y1) = bounds(&o.contours[1]);
            // (the arrow reaches further toward its tip than away from it; y up)
            let (to, from) =
                [(y1 - 50.0, 50.0 - y0), (50.0 - y0, y1 - 50.0), (50.0 - x0, x1 - 50.0), (x1 - 50.0, 50.0 - x0)][way];
            assert!(to > from + 3.0, "{way}: {to} to its tip, {from} away");
            assert!(x0 > 0.0 && y0 > 0.0 && x1 < 100.0 && y1 < 100.0, "{way}: inside its disc");
        }
    }

    #[test]
    fn the_n64_a_note_is_a_disc_with_an_a_cut_out() {
        // (the fifth icon: the disc, the A cut out (wound the other way), its counter white again (wound as the disc))
        let o = disc(4, (0.0, 0.0, 100.0, 100.0));
        let areas: Vec<f64> = o.contours.iter().map(Outline::contour_area).collect();
        assert!(areas.len() == 3 && areas[0] > 0.0 && areas[1] < 0.0 && areas[2] > 0.0, "{areas:?}");
        let (x0, y0, x1, y1) = bounds(&o.contours[1]);
        assert!(x0 > 0.0 && y0 > 0.0 && x1 < 100.0 && y1 < 100.0, "the A inside its disc");
        assert!((x0 + x1 - 100.0).abs() < 0.01 && y1 > 70.0 && y0 < 30.0, "centred across, tall: {x0} {y0} {x1} {y1}");
        let (cx0, cy0, cx1, cy1) = bounds(&o.contours[2]);
        assert!(cx0 > x0 && cx1 < x1 && cy0 > y0 && cy1 < y1, "the counter inside the A");
        // (its legs' sides parallel: the outline's and the counter's edges on each side)
        let slope = |(ax, ay): (f64, f64), (bx, by): (f64, f64)| (bx - ax) / (by - ay);
        assert!((slope(N64_A[7], N64_A[0]) - slope(N64_A[6], N64_A[5])).abs() < 0.01, "the left leg");
        assert!((slope(N64_A[6], N64_A[5]) - slope(N64_A_COUNTER[2], N64_A_COUNTER[0])).abs() < 0.02, "its counter");
    }
}
