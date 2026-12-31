//! The pause menu's controls page's leader lines (`ControllerGuide_Pro_00` and `_01`, BC4, white on black, drawn
//! over the controller's picture): from the labels' bars to the picture's parts, routed round the other parts with
//! the fewest bends, one line per pad input for each Switch button's label, chosen by the controls when the game
//! serves the texture.

use build_assets::prompts::controllers::{Parts, ends};
use build_assets::prompts::faces::{DEFAULT, PADS, sw};
use build_assets::prompts::lines::{self, DOWN, Grid, LEFT, Pt, RIGHT, UP, whole};
use build_assets::raster::{Filter, Image};
use std::rc::Rc;

/// The page's two textures of lines that follow the controls.
pub const GUIDES: [&str; 2] = ["ControllerGuide_Pro_00", "ControllerGuide_Pro_01"];
/// The page's line textures a face may give by hand (02 to 04: ZR, the d-pad, L and R, over the game's bars).
pub const HAND_GUIDES: [&str; 5] = [
    "ControllerGuide_Pro_00",
    "ControllerGuide_Pro_01",
    "ControllerGuide_Pro_02",
    "ControllerGuide_Pro_03",
    "ControllerGuide_Pro_04",
];
/// The picture's pixels to the lines' pixels: scale, then offset.
const GUIDE_SCALE: f64 = 1.1136;
const GUIDE_AT: (f64, f64) = (131.3, 462.6);
/// The labels' bars: the left ones' right edge, the right ones' left edge.
pub const BARS: (i64, i64) = (147, 1407);

/// What a line ends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// A Switch button's label: the part of the pad input bound to it.
    Switch(&'static str),
    /// A pad input's (fixed: the sticks).
    Pad(&'static str),
}

/// Each line: its texture, bar (0 left, 1 right), row (its top; 6 pixels thick) and end.
pub const GUIDE_LINES: [(usize, usize, i64, End); 6] = [
    (0, 0, 333, End::Switch("zl")),
    (1, 0, 561, End::Switch("minus")),
    (0, 0, 667, End::Pad("lstick")),
    (0, 1, 558, End::Switch("plus")),
    (0, 1, 713, End::Switch("a")),
    (0, 1, 1225, End::Pad("rstick")),
];
/// The groups a line frames, ending on the frame, when its pad input is one of them; Switch A's label always frames
/// one: the d-pad when A is on it, else the face buttons.
pub const GUIDE_GROUPS: [[&str; 4]; 2] = [["north", "west", "east", "south"], ["up", "left", "right", "down"]];
const GUIDE_FACE: &str = "a";
/// The router: a grid of this many pixels; a bend costs `BEND` pixels of length, crossing a line that stays `CROSS`,
/// coming to a part other than from above `SIDE`; a line keeps `CLEAR` pixels off the other parts (sticks half).
const GRID: i64 = 8;
const BEND: i64 = 64;
const CROSS: i64 = 40;
const SIDE: i64 = 48;
const CLEAR: f64 = 16.0;

fn bar_x(bar: usize) -> i64 {
    if bar == 0 { BARS.0 } else { BARS.1 }
}

/// A part (picture pixels: x, y, r) in the lines' pixels.
pub fn guide_at(p: (f64, f64, f64)) -> (f64, f64, f64) {
    (p.0 * GUIDE_SCALE + GUIDE_AT.0, p.1 * GUIDE_SCALE + GUIDE_AT.1, p.2 * GUIDE_SCALE)
}

/// A group's frame: its centre and its corners' distance from it (the lines' pixels).
fn frame_at(parts: &Parts, group: &[&str; 4]) -> (f64, f64, f64) {
    let pts: Vec<(f64, f64, f64)> = group.iter().filter_map(|p| parts.get(p)).map(guide_at).collect();
    let cx = pts.iter().map(|p| p.0).sum::<f64>() / 4.0;
    let cy = pts.iter().map(|p| p.1).sum::<f64>() / 4.0;
    let e = pts.iter().map(|&(x, y, r)| (x - cx).abs().max((y - cy).abs()) + r).fold(f64::MIN, f64::max);
    (cx, cy, e + 8.0) // (from the centre to a corner, as the game's)
}

/// The lines that stay, widened: the same image for every line drawn over it, so widened once.
#[derive(Default)]
pub struct Widened {
    last: Option<(Rc<Image>, Image)>,
}

impl Widened {
    fn of(&mut self, stays: &Rc<Image>) -> &Image {
        if !self.last.as_ref().is_some_and(|(k, _)| Rc::ptr_eq(k, stays)) {
            self.last = Some((stays.clone(), stays.rank(9, true)));
        }
        &self.last.as_ref().expect("just made").1
    }
}

/// The way of a line from a bar's row to the pad input's part, round the picture's other parts and with the fewest
/// bends, crossing the lines that stay as little as it can: to a stick's centre, to a part's edge (from above best),
/// or to a frame's corner (`frame`: centre, corners' distance).
#[allow(clippy::too_many_arguments)]
fn route(
    size: (usize, usize),
    bar: usize,
    row: i64,
    parts: &Parts,
    pad: &str,
    stays: &Rc<Image>,
    frame: Option<(f64, f64, f64)>,
    widened: &mut Widened,
) -> Option<Vec<Pt>> {
    let grid = Grid {
        area: (BARS.0, 250, BARS.1, (size.1 as i64 - 20).min(1420)),
        step: GRID,
        bend: BEND,
        cross: CROSS,
        stub: 5,
        early: false,
    };
    let (x0, y0) = (bar_x(bar), row + 3);
    let own: Vec<&str> = match frame {
        Some(_) => GUIDE_GROUPS.iter().find(|grp| grp.contains(&pad)).map_or(vec![], |grp| grp.to_vec()),
        None => vec![pad],
    };
    let all = |grp: &[&str; 4]| grp.iter().all(|p| parts.get(p).is_some());
    let frames: Vec<(bool, (f64, f64, f64))> =
        GUIDE_GROUPS.iter().filter(|grp| all(grp)).map(|grp| (grp.contains(&pad), frame_at(parts, grp))).collect();
    let blocked = |x: f64, y: f64| {
        let mut b = parts.blocks((x, y), guide_at, CLEAR, &own);
        for &(mine, (cx, cy, e)) in &frames {
            // (a group: inside its frame, which another line may draw, its own inside it)
            b |= if frame.is_some() && mine {
                (x - cx).powi(2) + (y - cy).powi(2) < (e - 8.0).powi(2)
            } else {
                (x - cx).abs() + (y - cy).abs() < 1.15 * e + CLEAR
            };
        }
        // (off the bars but on its own row)
        b | (((x as i64 - BARS.0).abs() < 14 || (x as i64 - BARS.1).abs() < 14) && y as i64 != y0)
    };
    let mut goals = Vec::new();
    if let Some((cx, cy, e)) = frame {
        // (a corner, or beside it on the grid's nearest line, along the frame's side)
        let g = GRID;
        for k in 0..2 {
            let sy = (y0 + g * (((cy - y0 as f64) / g as f64).floor() as i64 + k)) as f64 - cy;
            let sx = (x0 + g * (((cx - x0 as f64) / g as f64).floor() as i64 + k)) as f64 - cx;
            goals.push(((cx + e - sy.abs(), cy + sy), LEFT, 0));
            goals.push(((cx + sx, cy - e + sx.abs()), DOWN, SIDE));
            goals.push(((cx - e + sy.abs(), cy + sy), RIGHT, SIDE));
            goals.push(((cx + sx, cy + e - sx.abs()), UP, SIDE));
        }
    } else {
        goals = ends(pad, guide_at(parts.get(pad)?), SIDE);
    }
    lines::route(&grid, (x0, y0), if bar == 0 { RIGHT } else { LEFT }, &blocked, widened.of(stays), &goals)
}

/// A line along its way (6 pixels thick, square corners), ending on a dot.
fn draw(size: (usize, usize), way: &[Pt], dot: bool) -> Image {
    let mut im = lines::draw(size, way, 6);
    if dot && let Some(&(x, y)) = way.last() {
        im.fill_regular_polygon((whole(x) as f64, whole(y) as f64, 11.0), 5, 18.0, 255);
    }
    im
}

/// A leader line from a bar's row to the pad input's part, ending on a dot.
fn line(
    size: (usize, usize),
    bar: usize,
    row: i64,
    parts: &Parts,
    pad: &str,
    stays: &Rc<Image>,
    w: &mut Widened,
) -> Image {
    let way = route(size, bar, row, parts, pad, stays, None, w).unwrap_or_else(|| {
        // (no way round: straight along the row, then up or down to the part's edge)
        let (x, mut y, r) = parts.get(pad).map(guide_at).unwrap_or_default();
        let e = if pad == "lstick" || pad == "rstick" { 0.0 } else { (r - 2.0).max(0.0) };
        y += if (row as f64) < y { -e } else { e };
        vec![(bar_x(bar) as f64, (row + 3) as f64), (x, (row + 3) as f64), (x, y)]
    });
    draw(size, &way, true)
}

/// A group's frame (a square on its corner, rounded, round its parts) and its line from a bar's row.
fn frame(
    size: (usize, usize),
    bar: usize,
    row: i64,
    parts: &Parts,
    group: &[&str; 4],
    stays: &Rc<Image>,
    w: &mut Widened,
) -> Image {
    let (cx, cy, e) = frame_at(parts, group);
    let ss = 4.0;
    let round_ = 0.36 * e;
    let a = (e + (2f64.sqrt() - 1.0) * round_) / 2f64.sqrt();
    let n = (2.0 * a * ss) as usize + 8;
    let mut sq = Image::grey(n, n);
    sq.outline_rounded_rect((4.0, 4.0, n as f64 - 4.0, n as f64 - 4.0), round_ * ss, 6.0 * ss, 255);
    let sq = sq.rotate_bicubic(45.0);
    let sq = sq.resize(sq.width / 4, sq.height / 4, Filter::Lanczos);
    let mut im = Image::grey(size.0, size.1);
    im.place(&sq, whole(cx - sq.width as f64 / 2.0), whole(cy - sq.height as f64 / 2.0));
    let way = route(size, bar, row, parts, group[0], stays, Some((cx, cy, e - 3.0)), w).unwrap_or_else(|| {
        let x = if bar == 1 { cx + e - 3.0 } else { cx - e + 3.0 };
        vec![(bar_x(bar) as f64, (row + 3) as f64), (x, (row + 3) as f64)]
    });
    im.lighter(&draw(size, &way, false))
}

/// Where the game's line from `bar` at `row` is drawn in `im` (a guide texture): the shape it makes between the bars,
/// a little wider for its soft edge. `None` when none is found near the label.
fn game_line(im: &Image, bar: usize, row: i64) -> Option<Image> {
    let (x0, x1) = (BARS.0 + 3, BARS.1 - 3); // (off the bars: they join the lines of one side)
    let lit = im.map(|v| if v > 24 { 255 } else { 0 });
    let mut inner = Image::grey(im.width, im.height);
    inner.place(&lit.crop(x0, 0, x1, im.height as i64), x0, 0);
    let x = if bar == 0 { x0 + 2 } else { x1 - 3 } as usize;
    let y = (row - 12..row + 13)
        .filter(|&y| y >= 0 && (y as usize) < im.height && inner.at(x, y as usize) > 0)
        .min_by_key(|&y| (y - row).abs())?;
    inner.flood(x, y as usize, 128);
    let found = inner.map(|v| if v == 128 { 255 } else { 0 }).rank(7, true);
    let mut out = Image::grey(im.width, im.height);
    out.place(&found.crop(BARS.0 + 1, 0, BARS.1, im.height as i64), BARS.0 + 1, 0);
    Some(out)
}

/// For each of the two textures, each Switch button's line for each pad input (those with no part have none); a
/// line shared by several pad inputs (a frame) is one picture.
pub type Moving = Vec<Vec<(&'static str, Vec<(&'static str, Rc<Image>)>)>>;

/// The lines of the page for a face's picture, from the game's (`game`: the two textures decoded): each texture's
/// lines that stay (the Switch face: the game's), and the lines that move ([`Moving`]). `log` hears of a game line
/// not found.
pub fn guide_layers(
    game: &[Image; 2],
    face: &str,
    parts: &Parts,
    log: &mut dyn FnMut(String),
) -> (Vec<Rc<Image>>, Moving) {
    let size = game[0].size();
    let mut w = Widened::default();
    let mut keep: Vec<Rc<Image>> = game
        .iter()
        .map(|im| {
            if face == "switch" {
                return Rc::new(im.clone());
            }
            // (the game's bars)
            let mut k = Image::grey(size.0, size.1);
            k.place(&im.crop(0, 0, BARS.0, size.1 as i64), 0, 0);
            k.place(&im.crop(BARS.1, 0, size.0 as i64, size.1 as i64), BARS.1, 0);
            Rc::new(k)
        })
        .collect();
    // (the lines that stay first: those that move keep off them)
    for &(tx, bar, row, end) in &GUIDE_LINES {
        if let End::Pad(pad) = end
            && face != "switch"
        {
            let l = line(size, bar, row, parts, pad, &keep[tx], &mut w);
            keep[tx] = Rc::new(keep[tx].lighter(&l));
        }
    }
    let mut moving: Moving = vec![Vec::new(), Vec::new()];
    for &(tx, bar, row, end) in &GUIDE_LINES {
        let End::Switch(end) = end else { continue };
        let stays = keep[tx].clone();
        let mut frames: Vec<(&str, Rc<Image>)> = Vec::new();
        for group in &GUIDE_GROUPS {
            if group.iter().all(|p| parts.get(p).is_some()) {
                let im = Rc::new(frame(size, bar, row, parts, group, &stays, &mut w));
                frames.extend(group.iter().map(|&p| (p, im.clone())));
            }
        }
        let framed = |p: &str| frames.iter().find(|f| f.0 == p).map(|f| f.1.clone());
        let mut lines: Vec<(&'static str, Rc<Image>)> = Vec::new();
        for pad in PADS {
            if parts.get(pad).is_none() {
                continue;
            }
            let im = match framed(pad) {
                Some(f) => f,
                None if end == GUIDE_FACE && framed("south").is_some() => framed("south").expect("just found"),
                None => Rc::new(line(size, bar, row, parts, pad, &stays, &mut w)),
            };
            lines.push((pad, im));
        }
        if face == "switch" {
            // (the game's own line where the pad input's is longshot's default's: taken out of what stays)
            let default = DEFAULT[sw(end)];
            let own = lines.iter().find(|l| l.0 == default).map(|l| l.1.clone());
            let around = game_line(&game[tx], bar, row).unwrap_or_else(|| {
                log(format!("prompts: no game line from bar {bar} at row {row}: nothing taken out there"));
                Image::grey(size.0, size.1)
            });
            let game_own = Rc::new(game[tx].multiply(&around));
            if let Some(own) = own {
                for l in &mut lines {
                    if Rc::ptr_eq(&l.1, &own) {
                        l.1 = game_own.clone();
                    }
                }
            }
            keep[tx] = Rc::new(keep[tx].subtract(&around));
        }
        moving[tx].push((end, lines));
    }
    (keep, moving)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_face_s_lines_route_round_its_parts() {
        let parts = super::super::parts::switch_parts();
        let stays = Rc::new(Image::grey(1500, 1500));
        let mut w = Widened::default();
        let way = route((1500, 1500), 0, 667, &parts, "lstick", &stays, None, &mut w).expect("a way");
        assert_eq!(way[0], (BARS.0 as f64, 670.0));
        assert!(way.windows(2).all(|p| p[0].0 == p[1].0 || p[0].1 == p[1].1));
        let again = route((1500, 1500), 0, 667, &parts, "lstick", &stays, None, &mut w).unwrap();
        assert_eq!(way, again);
    }
}
