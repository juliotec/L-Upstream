//! Where each control is in the pictures of the controls page: the game's Pro Controller, and each face's hand-made one
//! (`prompts/faces/`).

/// Where each pad input is in a face's picture (picture pixels), for the page's leader lines: a stick's centre (its
/// line ends on it), a button's centre and radius (its line ends just off the edge it comes from), a shoulder's top
/// edge (radius 0); and boxes (x0, y0, x1, y1) the lines keep off (a screen, a touchpad).
#[derive(Clone, Debug)]
pub struct Parts {
    /// (pad input, (x, y, r)).
    pub points: Vec<(&'static str, (f64, f64, f64))>,
    /// Boxes to keep off.
    pub boxes: Vec<(f64, f64, f64, f64)>,
}

impl Parts {
    /// A pad input's place.
    pub fn get(&self, pad: &str) -> Option<(f64, f64, f64)> {
        self.points.iter().find(|p| p.0 == pad).map(|p| p.1)
    }

    /// A picture's parts: `axis` (x plus its mirror's x), the sticks ((x, y, r) left, right), the d-pad (x, y, an
    /// arm's distance, its r), the face buttons ((x, y) north, west, east, south, r), back ((x, y, r); start
    /// mirrored), home, the shoulders ((x, y) trigger, bumper; the right ones mirrored), and boxes.
    #[allow(clippy::too_many_arguments)]
    fn new(
        axis: f64,
        sticks: [(f64, f64, f64); 2],
        dpad: (f64, f64, f64, f64),
        face: ([(f64, f64); 4], f64),
        small: (f64, f64, f64),
        home: (f64, f64, f64),
        shoulders: [(f64, f64); 2],
        boxes: Vec<(f64, f64, f64, f64)>,
    ) -> Parts {
        let (dx, dy, arm, ar) = dpad;
        let ([n, w, e, s], fr) = face;
        let (bx, by, br) = small;
        let [(tx, ty), (sx, sy)] = shoulders;
        let points = vec![
            ("lstick", sticks[0]),
            ("rstick", sticks[1]),
            ("up", (dx, dy - arm, ar)),
            ("down", (dx, dy + arm, ar)),
            ("left", (dx - arm, dy, ar)),
            ("right", (dx + arm, dy, ar)),
            ("north", (n.0, n.1, fr)),
            ("west", (w.0, w.1, fr)),
            ("east", (e.0, e.1, fr)),
            ("south", (s.0, s.1, fr)),
            ("back", (bx, by, br)),
            ("start", (axis - bx, by, br)),
            ("guide", home),
            ("ltrigger", (tx, ty, 0.0)),
            ("lshoulder", (sx, sy, 0.0)),
            ("rtrigger", (axis - tx, ty, 0.0)),
            ("rshoulder", (axis - sx, sy, 0.0)),
        ];
        Parts { points, boxes }
    }
}

/// The game's Pro Controller's parts (the Switch face's picture).
pub fn switch_parts() -> Parts {
    Parts::new(
        1159.0,
        [(348.0, 227.0, 48.0), (683.0, 348.0, 48.0)],
        (455.0, 348.0, 45.0, 17.0),
        ([(800.0, 168.0), (731.0, 227.0), (869.0, 227.0), (800.0, 286.0)], 32.0),
        (477.0, 161.0, 19.0),
        (631.0, 227.0, 21.0),
        [(375.0, 39.0), (290.0, 60.0)],
        vec![],
    )
}

/// The PlayStation faces' picture, drawn by hand (the same DualSense for both).
fn dualsense() -> Parts {
    Parts::new(
        1158.0,
        [(442.0, 334.0, 44.0), (716.0, 334.0, 44.0)],
        (312.0, 213.0, 45.0, 21.0),
        ([(848.0, 146.0), (786.0, 213.0), (910.0, 213.0), (848.0, 279.0)], 27.0),
        (379.0, 115.0, 11.0),
        (579.0, 327.0, 26.0),
        [(340.0, 49.0), (265.0, 68.0)],
        vec![(413.0, 57.0, 751.0, 240.0), (559.0, 376.0, 599.0, 388.0)],
    )
}

/// The Xbox face's picture, drawn by hand (an Xbox One pad); a bumper's end is under its trigger's, as the Menu line
/// leaves no other way to RB without a crossing.
fn xbox() -> Parts {
    Parts::new(
        1158.0,
        [(357.0, 202.0, 44.0), (695.0, 335.0, 44.0)],
        (462.0, 346.0, 41.0, 17.0),
        ([(805.0, 146.0), (746.0, 205.0), (865.0, 206.0), (805.0, 260.0)], 28.0),
        (516.0, 203.0, 18.0),
        (581.0, 116.0, 31.0),
        [(425.0, 39.0), (385.0, 69.0)],
        vec![],
    )
}

/// The Steam Deck face's picture, drawn by hand (L2 and R2 inward of View and Menu, so their lines don't cross).
fn steamdeck() -> Parts {
    Parts::new(
        1162.0,
        [(287.0, 241.0, 35.0), (874.0, 241.0, 35.0)],
        (206.0, 228.0, 20.0, 9.0),
        ([(955.0, 200.0), (930.0, 225.0), (981.0, 225.0), (955.0, 250.0)], 12.0),
        (255.0, 196.0, 8.0),
        (303.0, 409.0, 10.0),
        [(272.0, 162.0), (212.0, 162.0)],
        vec![
            (355.0, 197.0, 810.0, 482.0),
            (231.0, 288.0, 326.0, 383.0),
            (834.0, 288.0, 929.0, 383.0),
            (836.0, 399.0, 883.0, 418.0),
        ],
    )
}

/// A face's picture's parts (the Switch: the game's Pro Controller); `None` for the keyboard.
pub fn parts(face: &str) -> Option<Parts> {
    Some(match face {
        "switch" => switch_parts(),
        "xbox" => xbox(),
        "ps4" | "ps5" => dualsense(),
        "steamdeck" => steamdeck(),
        _ => return None,
    })
}
