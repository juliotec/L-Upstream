//! The controllers' pictures, Longshot's own drawings (`controllers/` beside this crate's sources), and where each control is
//! in one: for a game whose pictures show the controller itself. All are drawn alike, 1160 x 680 in the greys [`BODY`],
//! [`BUTTON`] and [`MARK`] with black lines, so a game's own look is a matter of its colours ([`super::guide`]).

use super::lines::{DIRS, DOWN, Goal, LEFT, RIGHT, UP};
use crate::raster::Image;
use build_base::Result;

/// A controller's body.
pub const BODY: u8 = 0x33;
/// What is on it: buttons, sticks, a touchpad, a screen.
pub const BUTTON: u8 = 0x64;
/// The letters on the buttons.
pub const MARK: u8 = 0xcc;

/// Where each pad input is in a controller's picture (its pixels): a stick's centre (a line ends on it), a button's centre and
/// radius (a line ends just off the edge it comes from), a shoulder's top edge (radius 0); and what else lines keep off.
#[derive(Clone, Debug)]
pub struct Parts {
    /// (pad input, (x, y, r)).
    pub points: Vec<(&'static str, (f64, f64, f64))>,
    /// Boxes (x0, y0, x1, y1) to keep off: a screen, a touchpad.
    pub boxes: Vec<(f64, f64, f64, f64)>,
    /// From where to where the left and the right shoulder's top edge is.
    pub shoulders: [(f64, f64); 2],
}

/// The sides of a picture's controls, for [`Parts::new`]: the right one of a pair is the left one's mirror image.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// x plus its mirror's x.
    pub axis: f64,
    /// The left and the right stick (x, y, r).
    pub sticks: [(f64, f64, f64); 2],
    /// The D-pad: its centre, an arm's distance and radius.
    pub dpad: (f64, f64, f64, f64),
    /// The face buttons (north, west, east, south) and their radius.
    pub face: ([(f64, f64); 4], f64),
    /// Back (start is its mirror image).
    pub back: (f64, f64, f64),
    /// Home.
    pub home: (f64, f64, f64),
    /// The left trigger and bumper: where a line ends.
    pub shoulders: [(f64, f64); 2],
    /// From where to where the left shoulder's top edge is.
    pub shoulder: (f64, f64),
    /// Boxes to keep off.
    pub boxes: Vec<(f64, f64, f64, f64)>,
}

impl Parts {
    /// A picture's parts.
    #[must_use]
    pub fn new(at: Places) -> Parts {
        let (dx, dy, arm, ar) = at.dpad;
        let ([n, w, e, s], fr) = at.face;
        let (bx, by, br) = at.back;
        let [(tx, ty), (sx, sy)] = at.shoulders;
        let points = vec![
            ("lstick", at.sticks[0]),
            ("rstick", at.sticks[1]),
            ("up", (dx, dy - arm, ar)),
            ("down", (dx, dy + arm, ar)),
            ("left", (dx - arm, dy, ar)),
            ("right", (dx + arm, dy, ar)),
            ("north", (n.0, n.1, fr)),
            ("west", (w.0, w.1, fr)),
            ("east", (e.0, e.1, fr)),
            ("south", (s.0, s.1, fr)),
            ("back", (bx, by, br)),
            ("start", (at.axis - bx, by, br)),
            ("guide", at.home),
            ("ltrigger", (tx, ty, 0.0)),
            ("lshoulder", (sx, sy, 0.0)),
            ("rtrigger", (at.axis - tx, ty, 0.0)),
            ("rshoulder", (at.axis - sx, sy, 0.0)),
        ];
        let (x0, x1) = at.shoulder;
        Parts { points, boxes: at.boxes, shoulders: [(x0, x1), (at.axis - x1, at.axis - x0)] }
    }

    /// A pad input's place.
    #[must_use]
    pub fn get(&self, pad: &str) -> Option<(f64, f64, f64)> {
        self.points.iter().find(|p| p.0 == pad).map(|p| p.1)
    }

    /// Whether a line keeps off `point`, by what of the picture is there but the inputs `own`: `at` is where a part is for
    /// the line, `clear` how far it keeps off (half of it off a stick and a box).
    pub fn blocks(
        &self,
        (x, y): (f64, f64),
        at: impl Fn((f64, f64, f64)) -> (f64, f64, f64),
        clear: f64,
        own: &[&str],
    ) -> bool {
        let near = clear / 2.0;
        let boxed = self.boxes.iter().any(|&(x0, y0, x1, y1)| {
            let (a, c) = (at((x0, y0, 0.0)), at((x1, y1, 0.0)));
            x > a.0 - near && x < c.0 + near && y > a.1 - near && y < c.1 + near
        });
        boxed
            || self.points.iter().filter(|(p, _)| !own.contains(p)).any(|&(p, part)| {
                let (px, py, r) = at(part);
                let clear = if is_stick(p) { near } else { clear };
                (x - px).powi(2) + (y - py).powi(2) < (r + clear).powi(2)
            })
    }
}

fn is_stick(pad: &str) -> bool {
    pad == "lstick" || pad == "rstick"
}

/// Where a line to the input `pad` may end, its part at (x, y, r): a stick's centre, or a part's edge, 2 pixels into it, from
/// above for nothing and from its other `side`s for that much.
#[must_use]
pub fn ends(pad: &str, (x, y, r): (f64, f64, f64), side: i64) -> Vec<Goal> {
    if is_stick(pad) {
        return (0..DIRS.len()).map(|d| ((x, y), d, 0)).collect();
    }
    let e = (r - 2.0).max(0.0);
    [((x, y - e), DOWN, 0), ((x, y + e), UP, side), ((x - e, y), RIGHT, side), ((x + e, y), LEFT, side)]
        .into_iter()
        .filter(|&(_, d, _)| r != 0.0 || d >= DOWN)
        .collect()
}

/// The DualSense, the PlayStation faces' controller.
fn dualsense() -> Parts {
    Parts::new(Places {
        axis: 1158.0,
        sticks: [(442.0, 334.0, 44.0), (716.0, 334.0, 44.0)],
        dpad: (312.0, 213.0, 45.0, 21.0),
        face: ([(848.0, 146.0), (786.0, 213.0), (910.0, 213.0), (848.0, 279.0)], 27.0),
        back: (379.0, 115.0, 11.0),
        home: (579.0, 327.0, 26.0),
        shoulders: [(340.0, 49.0), (265.0, 68.0)],
        shoulder: (250.0, 366.0),
        boxes: vec![(413.0, 57.0, 751.0, 240.0), (559.0, 376.0, 599.0, 388.0)],
    })
}

/// An Xbox One pad; a bumper's end is under its trigger's, as the Menu line leaves no other way to RB without a crossing.
fn xbox() -> Parts {
    Parts::new(Places {
        axis: 1158.0,
        sticks: [(357.0, 202.0, 44.0), (695.0, 335.0, 44.0)],
        dpad: (462.0, 346.0, 41.0, 17.0),
        face: ([(805.0, 146.0), (746.0, 205.0), (865.0, 206.0), (805.0, 260.0)], 28.0),
        back: (516.0, 203.0, 18.0),
        home: (581.0, 116.0, 31.0),
        shoulders: [(425.0, 39.0), (385.0, 69.0)],
        shoulder: (279.0, 450.0),
        boxes: vec![],
    })
}

/// The Steam Deck (L2 and R2 inward of View and Menu, so their lines don't cross).
fn steamdeck() -> Parts {
    Parts::new(Places {
        axis: 1162.0,
        sticks: [(287.0, 241.0, 35.0), (874.0, 241.0, 35.0)],
        dpad: (206.0, 228.0, 20.0, 9.0),
        face: ([(955.0, 200.0), (930.0, 225.0), (981.0, 225.0), (955.0, 250.0)], 12.0),
        back: (255.0, 196.0, 8.0),
        home: (303.0, 409.0, 10.0),
        shoulders: [(272.0, 162.0), (212.0, 162.0)],
        shoulder: (172.0, 286.0),
        boxes: vec![
            (355.0, 197.0, 810.0, 482.0),
            (231.0, 288.0, 326.0, 383.0),
            (834.0, 288.0, 929.0, 383.0),
            (836.0, 399.0, 883.0, 418.0),
        ],
    })
}

/// The parts of a face's picture; `None` for a face with none of ours: the Switch's, whose pictures are the game's, and the
/// keyboard.
#[must_use]
pub fn parts(face: &str) -> Option<Parts> {
    Some(match face {
        "xbox" => xbox(),
        "ps4" | "ps5" => dualsense(),
        "steamdeck" => steamdeck(),
        _ => return None,
    })
}

/// A face's picture, a PNG; `None` as [`parts`]. Both PlayStation faces have the same.
#[must_use]
pub fn png(face: &str) -> Option<&'static [u8]> {
    Some(match face {
        "xbox" => include_bytes!("../../controllers/xbox.png"),
        "ps4" | "ps5" => include_bytes!("../../controllers/dualsense.png"),
        "steamdeck" => include_bytes!("../../controllers/steamdeck.png"),
        _ => return None,
    })
}

/// A face's picture (RGBA); `None` as [`parts`].
pub fn drawing(face: &str) -> Result<Option<Image>> {
    png(face).map(|b| Image::from_png(b, 4, face)).transpose()
}

#[cfg(test)]
mod tests {
    use super::super::faces::{PADDLE, PADS, all_faces};
    use super::*;

    #[test]
    fn each_control_is_where_its_drawing_has_it() {
        let mut drawn = 0;
        for face in all_faces() {
            let (Some(parts), Some(im)) = (parts(face), drawing(face).unwrap()) else {
                assert!(["switch", "keyboard"].contains(&face), "{face}");
                continue;
            };
            drawn += 1;
            assert_eq!(im.size(), (1160, 680), "{face}");
            assert_eq!(parts.points.len(), PADDLE);
            for pad in &PADS[..PADDLE] {
                let (x, y, r) = parts.get(pad).unwrap_or_else(|| panic!("{face} has no {pad}"));
                // (a shoulder: where a line ends, its top edge or beside it)
                let near = |v: f64, by: usize| v as usize - by..v as usize + by + 1;
                let mut rows = near(y, if r == 0.0 { 24 } else { 6 });
                let button = rows.any(|y| near(x, 6).any(|x| im.px(x, y)[..3] == [BUTTON; 3]));
                assert!(button, "{face}: no button at {pad}");
            }
        }
        assert_eq!(drawn, 4);
    }
}
