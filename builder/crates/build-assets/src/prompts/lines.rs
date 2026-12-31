//! Leader lines of a controller's picture: from a label to the control its button is on, level and upright, round what is in
//! the way and with the fewest bends. What is in the way, where a line may end and how it is drawn are the caller's.

use crate::raster::Image;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// A point of a way.
pub type Pt = (f64, f64);

/// The ways a line goes: right, left, down, up.
pub const DIRS: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
/// [`DIRS`]' numbers.
pub const RIGHT: usize = 0;
/// Left.
pub const LEFT: usize = 1;
/// Down.
pub const DOWN: usize = 2;
/// Up.
pub const UP: usize = 3;

/// How lines go: on a grid of `step` pixels from their start, inside `area` (x0, y0, x1, y1, whole). A bend costs `bend`
/// pixels of length, each step over a line that stays `cross`.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    /// Where lines may be.
    pub area: (i64, i64, i64, i64),
    /// The grid's step.
    pub step: i64,
    /// A bend's cost.
    pub bend: i64,
    /// A crossing's, each step.
    pub cross: i64,
    /// How many steps a line goes from its label before it turns.
    pub stub: i64,
    /// Whether it turns there, of the ways that are as good, not on its way.
    pub early: bool,
}

/// A place a line may end at, going this way ([`DIRS`]), and what ending there costs.
pub type Goal = (Pt, usize, i64);

/// The way from `start`, going `toward` first, to the cheapest of `goals`, off every point that is `blocked`. `stays`: the
/// lines that stay, lit and a little wider. `None`: there is no way.
pub fn route(
    grid: &Grid,
    start: (i64, i64),
    toward: usize,
    blocked: &dyn Fn(f64, f64) -> bool,
    stays: &Image,
    goals: &[Goal],
) -> Option<Vec<Pt>> {
    let (g, (x0, y0)) = (grid.step, start);
    let (ilo, ihi) = (-(x0 - grid.area.0).div_euclid(g), (grid.area.2 - x0).div_euclid(g));
    let (jlo, jhi) = (-(y0 - grid.area.1).div_euclid(g), (grid.area.3 - y0).div_euclid(g));
    let (ni, nj) = ((ihi - ilo + 1).max(0) as usize, (jhi - jlo + 1).max(0) as usize);
    let xy = |i: i64, j: i64| ((x0 + g * i) as f64, (y0 + g * j) as f64);
    let mut walls = vec![false; ni * nj];
    for i in ilo..=ihi {
        for j in jlo..=jhi {
            let (x, y) = xy(i, j);
            walls[((i - ilo) as usize) * nj + (j - jlo) as usize] = blocked(x, y);
        }
    }
    let pen = |i: i64, j: i64| {
        let (x, y) = xy(i, j);
        let cx = (x as i64).clamp(0, stays.width as i64 - 1) as usize;
        let cy = (y as i64).clamp(0, stays.height as i64 - 1) as usize;
        if stays.at(cx, cy) > 0 { grid.cross } else { 0 }
    };
    let inside = |i: i64, j: i64| ilo <= i && i <= ihi && jlo <= j && j <= jhi;
    let is_wall = |i: i64, j: i64| walls[((i - ilo) as usize) * nj + (j - jlo) as usize];
    // (the last two steps to a goal are its own: they go straight in)
    let mut ends: Vec<((i64, i64, usize), Pt, i64)> = Vec::new();
    for &((ex, ey), d, extra) in goals {
        let i = whole((ex - x0 as f64) / g as f64) - 2 * DIRS[d].0;
        let j = whole((ey - y0 as f64) / g as f64) - 2 * DIRS[d].1;
        if (0..2).all(|k| {
            let (ci, cj) = (i + k * DIRS[d].0, j + k * DIRS[d].1);
            inside(ci, cj) && !is_wall(ci, cj)
        }) {
            ends.push(((i, j, d), (ex, ey), extra));
        }
    }
    // (of two that come to one place on the grid, the last)
    let end = |at| ends.iter().rev().find(|e| e.0 == at);
    let level = DIRS[toward].0 != 0;
    let first = (0i64, 0i64, toward);
    let state = |(i, j, d): (i64, i64, usize)| (((i - ilo) as usize) * nj + (j - jlo) as usize) * 4 + d;
    if !inside(0, 0) {
        return None;
    }
    let mut best = vec![i64::MAX; ni * nj * 4];
    let mut came = vec![first; ni * nj * 4];
    best[state(first)] = 0;
    let mut heap = BinaryHeap::from([Reverse((0i64, first))]);
    while let Some(Reverse((c, (i, j, d)))) = heap.pop() {
        if c > best[state((i, j, d))] {
            continue;
        }
        if let Some(&(_, (ex, ey), _)) = end((i, j, d)) {
            let mut way = vec![(i, j, d)];
            while way[way.len() - 1] != first {
                way.push(came[state(way[way.len() - 1])]);
            }
            way.reverse();
            let mut pts = vec![xy(way[0].0, way[0].1)];
            for w in way.windows(2) {
                if w[0].2 != w[1].2 {
                    pts.push(xy(w[0].0, w[0].1));
                }
            }
            // (one leg: on its row or column)
            let off = if level { (ey - y0 as f64).abs() } else { (ex - x0 as f64).abs() };
            pts.push(match pts.len() {
                1 if off <= g as f64 && level => (ex, y0 as f64),
                1 if off <= g as f64 => (x0 as f64, ey),
                _ => (ex, ey),
            });
            if pts.len() > 2 {
                // (the last leg's corner moved onto the end's line: its leg before only longer or shorter)
                let n = pts.len();
                let (cx, cy) = pts[n - 2];
                pts[n - 2] = if DIRS[d].0 != 0 { (cx, ey) } else { (ex, cy) };
            }
            return Some(square(&pts));
        }
        let stub = if level { j == 0 && i.abs() < grid.stub } else { i == 0 && j.abs() < grid.stub };
        for (nd, &(dx, dy)) in DIRS.iter().enumerate() {
            if nd == d ^ 1 || (nd != d && stub) {
                continue; // (no turning back; the label's stub first)
            }
            let (ni, nj) = (i + dx, j + dy);
            if !inside(ni, nj) || is_wall(ni, nj) {
                continue;
            }
            let extra = end((ni, nj, nd)).map_or(0, |e| e.2);
            let late = i64::from(grid.early && if level { nj == 0 } else { ni == 0 });
            let nc = c + g + late + pen(ni, nj) + if nd != d { grid.bend } else { 0 } + extra;
            let to = state((ni, nj, nd));
            if nc < best[to] {
                best[to] = nc;
                came[to] = (i, j, d);
                heap.push(Reverse((nc, (ni, nj, nd))));
            }
        }
    }
    None
}

/// The nearest whole number, a half to the even one.
#[must_use]
pub fn whole(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// A way's points with every leg level or upright (each point shares x or y with the one before).
#[must_use]
pub fn square(pts: &[Pt]) -> Vec<Pt> {
    let mut out = vec![pts[0]];
    for &(x, y) in &pts[1..] {
        let (px, py) = *out.last().expect("a point");
        if (x, y) == (px, py) {
            continue;
        }
        if x != px && y != py {
            let corner = if out.len() > 1 && out[out.len() - 2].0 == px { (px, y) } else { (x, py) };
            out.push(corner);
        }
        out.push((x, y));
    }
    out
}

/// A line along its way, white on black, `thick` pixels thick with square corners.
#[must_use]
pub fn draw(size: (usize, usize), way: &[Pt], thick: i64) -> Image {
    let mut im = Image::grey(size.0, size.1);
    let (before, after) = (thick / 2, (thick - 1) / 2);
    for w in way.windows(2) {
        let ((ax, ay), (bx, by)) = (w[0], w[1]);
        let (x0, x1) = (whole(ax.min(bx)), whole(ax.max(bx)));
        let (y0, y1) = (whole(ay.min(by)), whole(ay.max(by)));
        im.fill_rect(x0 - before, y0 - before, x1 + after, y1 + after, 255);
    }
    im
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: Grid = Grid { area: (0, 0, 200, 200), step: 4, bend: 32, cross: 20, stub: 5, early: false };

    fn way(start: (i64, i64), toward: usize, wall: (f64, f64, f64, f64), goals: &[Goal]) -> Option<Vec<Pt>> {
        let blocked = |x: f64, y: f64| x > wall.0 && y > wall.1 && x < wall.2 && y < wall.3;
        route(&GRID, start, toward, &blocked, &Image::grey(200, 200), goals)
    }

    #[test]
    fn a_way_is_level_and_upright() {
        let s = square(&[(0.0, 0.0), (10.0, 0.0), (20.0, 5.0)]);
        assert_eq!(s, [(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (20.0, 5.0)]);
    }

    #[test]
    fn a_line_goes_straight_when_it_can_and_round_what_is_in_its_way() {
        let end = [((161.0, 101.0), RIGHT, 0)];
        let none = (0.0, 0.0, 0.0, 0.0);
        assert_eq!(way((20, 100), RIGHT, none, &end).unwrap(), [(20.0, 100.0), (161.0, 100.0)], "on its label's row");
        assert_eq!(
            way((100, 20), DOWN, none, &[((99.0, 150.0), DOWN, 0)]).unwrap(),
            [(100.0, 20.0), (100.0, 150.0)],
            "on its label's column"
        );
        let round = way((20, 100), RIGHT, (80.0, 60.0, 120.0, 180.0), &end).unwrap();
        assert!(round.len() > 3 && round.last() == Some(&(161.0, 101.0)));
        assert!(round.windows(2).all(|p| p[0].0 == p[1].0 || p[0].1 == p[1].1));
        assert!(round.iter().all(|p| p.1 <= 104.0), "over the wall, the shorter way: {round:?}");
        assert!(round[1].0 >= 40.0, "it leaves its label before it turns");
        assert_eq!(way((20, 100), RIGHT, (80.0, -1.0, 120.0, 201.0), &end), None, "no way round");
    }

    #[test]
    fn a_line_turns_at_its_stub_when_told_to() {
        let grid = Grid { early: true, stub: 7, ..GRID };
        let goal = [((161.0, 60.0), RIGHT, 0)];
        let way = route(&grid, (20, 100), RIGHT, &|_, _| false, &Image::grey(200, 200), &goal).unwrap();
        assert_eq!(way, [(20.0, 100.0), (48.0, 100.0), (48.0, 60.0), (161.0, 60.0)]);
    }

    #[test]
    fn a_line_is_as_thick_as_it_is_told() {
        for thick in [3, 6] {
            let im = draw((40, 40), &[(5.0, 20.0), (30.0, 20.0)], thick);
            assert_eq!((0..40).filter(|&y| im.at(15, y) > 0).count() as i64, thick);
        }
    }
}
