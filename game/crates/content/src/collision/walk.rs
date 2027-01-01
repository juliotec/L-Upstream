//! Where Link can go on a map's collision, as near as a grid says: what a mod's content in the map is checked against as its
//! collision is made ([`crate::plan::Content::ground_notes`]). An estimate, for a line in the log: the game's own rules (a
//! slope's grip, a jump's length, what he may climb) are its own.
//!
//! The ground is cells of half a metre (up to a metre for a large map), each with the floors over its middle. From a floor he goes to
//! one of the eight cells beside it: up a ledge of at most [`CLIMB`], over a wall no higher than one, down any fall that ends
//! on a floor, unless a wall is in the way at his chest. A slope too steep to stand on (a bank) is no edge and hides what is under it: he goes down it, or up
//! it as far as a ledge, to the first floor over it or past it.

use std::collections::{BTreeMap, VecDeque};

use super::{Shape, V3};

pub mod ways;

/// The smallest cell, in metres, the largest, and how many a side there are at most: a wider map is not walked, as in larger
/// cells a slope he goes up would rise past a ledge from one to the next.
const CELL: f32 = 0.5;
const CELL_MOST: f32 = 1.0;
const SIDE: f32 = 2048.0;
/// How far about the model water is swum in, in metres: what is past it is more of the same.
const SEA: f32 = 100.0;
/// The steepest a floor is: its up part.
const FLOOR: f32 = 0.5;
/// A triangle that faces down as level as this is in nobody's way: its up part.
const LEVEL: f32 = -0.99;
/// The highest ledge Link climbs, and the highest step that is none, in metres.
const CLIMB: f32 = 2.2;
const STEP: f32 = 0.6;
/// How high over its ground an entrance may be, in metres.
pub const DROP: f32 = 1.5;
/// How high his chest is.
const CHEST: f32 = 0.9;
/// What is nearer a floor than this is in nobody's way, and how high over it what is in the way is at most, in metres.
const HUG: f32 = 0.25;
const HEAD: f32 = 2.5;
/// Floors nearer each other than this are one.
const SAME: f32 = 0.05;
/// Floors and walls a ground holds, at most, its triangles' and its water's (12 bytes each): a larger one is not walked.
/// It bounds the walk too: each floor is taken once, eight ways.
const ENTRIES: usize = 6 << 20;
/// Cells under the triangles' and the water's boxes, at most: each is tested once as the ground is made. A floor over a
/// model's whole side is two triangles over about `SIDE`² cells each.
const BOXES: usize = 32 << 20;
/// Steps of a walk, at most (cells found, floors compared and walls tested): a ground that takes more is not checked.
const WORK: usize = 192 << 20;
/// What finding a cell's floors and its walls counts as, in steps.
const FIND: usize = 4;
/// The farthest cell from the middle, either way: a place farther is in it (it has no floor). Well inside an `i32`, so a
/// cell's neighbours and a span's width are no overflow.
const FARTHEST: f32 = (1 << 28) as f32;

type Cell = (i32, i32);
/// A floor: its place in the ground's list.
pub type At = usize;

/// A map's ground in cells: one list of floors and one of walls, each sorted by cell (the floors of a cell from the lowest
/// up).
pub struct Ground {
    cell: f32,
    /// The highest ledge that is climbed on it.
    climb: f32,
    floors: Vec<(Cell, f32)>,
    /// The steep triangles over each cell, by their place in `steep`.
    walls: Vec<(Cell, u32)>,
    steep: Vec<[V3; 3]>,
    /// The box round it on the plan, x and z: its triangles' corners and the water's reach.
    lo: [f32; 2],
    hi: [f32; 2],
    /// Where each cell's floors and walls start in their lists.
    starts: Starts,
    /// Where water that goes on was left off, on the plan: low x and z, then high.
    sea: Option<[f32; 4]>,
    /// The most bytes its lists held as it was made.
    most: usize,
}

/// The first floor and the first wall of each cell of a box ([`NOT`] for none), so a walk finds a cell's in one step; those
/// of a cell out of it (a pool far from the model) are found by halving.
#[derive(Default)]
struct Starts {
    lo: Cell,
    sides: [i32; 2],
    of: Vec<[u32; 2]>,
}

/// No floor, or no wall, of a cell's.
const NOT: u32 = u32::MAX;

impl Starts {
    fn new(lo: Cell, hi: Cell, floors: &[(Cell, f32)], walls: &[(Cell, u32)]) -> Starts {
        let sides = [hi.0.saturating_sub(lo.0).saturating_add(1), hi.1.saturating_sub(lo.1).saturating_add(1)];
        let cells = (sides[0].max(0) as usize).saturating_mul(sides[1].max(0) as usize);
        if cells > ENTRIES {
            return Starts::default();
        }
        let mut s = Starts { lo, sides, of: vec![[NOT; 2]; cells] };
        let (floors, walls) = (floors.iter().map(|f| f.0), walls.iter().map(|w| w.0));
        for (c, k, i) in floors.enumerate().map(|(i, c)| (c, 0, i)).chain(walls.enumerate().map(|(i, c)| (c, 1, i))) {
            if let Some(at) = s.at(c)
                && s.of[at][k] == NOT
            {
                s.of[at][k] = i as u32;
            }
        }
        s
    }

    fn at(&self, c: Cell) -> Option<usize> {
        let (x, z) = (c.0.checked_sub(self.lo.0)?, c.1.checked_sub(self.lo.1)?);
        let inside = (0..self.sides[0]).contains(&x) && (0..self.sides[1]).contains(&z);
        inside.then(|| x as usize * self.sides[1] as usize + z as usize)
    }

    /// The entries of a cell in a list (0: the floors, 1: the walls), and where they start.
    fn of<'l, T>(&self, k: usize, list: &'l [(Cell, T)], c: Cell) -> (usize, &'l [(Cell, T)]) {
        let Some(at) = self.at(c) else { return of_cell(list, list.partition_point(|e| e.0 < c), c) };
        match self.of[at][k] {
            NOT => (0, &[]),
            lo => of_cell(list, lo as usize, c),
        }
    }
}

/// Where a bank leads.
enum Past {
    Floor(At),
    /// Down to its end, with nothing below.
    Nothing,
    /// Something is in the way, or it goes up too far.
    Blocked,
}

/// Where a walk has been: one bit a floor, and the places he walks off with no floor below.
pub struct Walked {
    seen: Vec<u64>,
    count: usize,
    /// The places walked off.
    pub off: Vec<V3>,
}

impl Walked {
    /// Whether a floor was reached.
    #[must_use]
    pub fn has(&self, at: At) -> bool {
        self.seen.get(at / 64).is_some_and(|w| w >> (at % 64) & 1 == 1)
    }

    /// How many floors were reached.
    #[must_use]
    pub fn count(&self) -> usize {
        self.count
    }

    /// A floor reached: whether it was new.
    fn take(&mut self, at: At) -> bool {
        let Some(w) = self.seen.get_mut(at / 64) else { return false };
        let bit = 1u64 << (at % 64);
        let new = *w & bit == 0;
        *w |= bit;
        self.count += usize::from(new);
        new
    }
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: V3, b: V3) -> V3 {
    core::array::from_fn(|k| a[k] - b[k])
}

fn dot(a: V3, b: V3) -> f32 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

/// A triangle's height over a point of the plan, when it is over it.
fn height(t: &[V3; 3], x: f32, z: f32) -> Option<f32> {
    let side = |a: V3, b: V3| (b[0] - a[0]) * (z - a[2]) - (b[2] - a[2]) * (x - a[0]);
    let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
    let area = s[0] + s[1] + s[2];
    if area == 0.0 || !(s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)) {
        return None;
    }
    Some((s[1] * t[0][1] + s[2] * t[1][1] + s[0] * t[2][1]) / area)
}

/// The triangle's normal, as long as twice its area.
fn normal(t: &[V3; 3]) -> V3 {
    cross(sub(t[1], t[0]), sub(t[2], t[0]))
}

/// Whether a triangle's outline on the plan meets a square (its middle, and half its side): no line along one of its sides
/// is between them. One that is upright is a line there. (The square's own sides: the caller looks at the cells of its box.)
fn over(t: &[V3; 3], x: f32, z: f32, half: f32) -> bool {
    (0..3).all(|k| {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        let (nx, nz) = (b[2] - a[2], a[0] - b[0]);
        let far = |p: &V3| (p[0] - x) * nx + (p[2] - z) * nz;
        let (d, reach) = (t.each_ref().map(far), half * 1.001 * (nx.abs() + nz.abs()));
        d.iter().any(|d| *d <= reach) && d.iter().any(|d| *d >= -reach)
    })
}

/// Whether the way from `a` to `b` meets a triangle.
fn meets(t: &[V3; 3], a: V3, b: V3) -> bool {
    let (d, e1, e2) = (sub(b, a), sub(t[1], t[0]), sub(t[2], t[0]));
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-9 {
        return false;
    }
    let s = sub(a, t[0]);
    let u = dot(s, p) / det;
    let q = cross(s, e1);
    let v = dot(d, q) / det;
    let k = dot(e2, q) / det;
    u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&k)
}

/// The entries of a cell in a list sorted by cell, from where they start.
fn of_cell<T>(list: &[(Cell, T)], lo: usize, c: Cell) -> (usize, &[(Cell, T)]) {
    // (a cell's are few: looked for from its first, not by halving all that is left)
    let rest = &list[lo..];
    let mut most = 1;
    while most < rest.len() && rest[most - 1].0 == c {
        most *= 2;
    }
    let n = rest[..most.min(rest.len())].partition_point(|e| e.0 == c);
    (lo, &rest[..n])
}

impl Ground {
    /// The ground of a shape; `None` for one too large to walk here.
    #[must_use]
    pub fn new(shape: &Shape) -> Option<Ground> {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in shape.solid().flatten() {
            for (k, c) in [v[0], v[2]].into_iter().enumerate() {
                lo[k] = lo[k].min(c);
                hi[k] = hi[k].max(c);
            }
        }
        let cell = CELL.max((hi[0] - lo[0]).max(hi[1] - lo[1]) / SIDE);
        if cell > CELL_MOST {
            return None;
        }
        let tris = || shape.solid();
        let up_of = |n: V3| n[1] / dot(n, n).sqrt().max(1e-12);
        // (room for its floors at once, by their area on the plan: a list that grows holds its old and its new together)
        let area: f32 = tris().map(|t| normal(&t)).filter(|n| up_of(*n) >= FLOOR).map(|n| n[1] / 2.0).sum();
        let room = ((area / (cell * cell) * 1.02) as usize + 64).min(ENTRIES);
        let floors = Vec::with_capacity(room);
        let mut g = Ground {
            cell,
            climb: CLIMB,
            floors,
            walls: Vec::new(),
            steep: Vec::new(),
            lo,
            hi,
            starts: Starts::default(),
            sea: None,
            most: 0,
        };
        let mut boxes = 0usize;
        // (counted as pushed: the memory they take, not their boxes)
        let full = |g: &Ground| g.floors.len() + g.walls.len() > ENTRIES;
        for t in tris() {
            let up = up_of(normal(&t));
            // (the underside of a floor, a ceiling: what he does at his chest's height is level too, and never meets it)
            if up <= LEVEL {
                continue;
            }
            let ((x0, z0), (x1, z1)) = g.span(&t);
            boxes = boxes.saturating_add((x1 - x0 + 1) as usize * (z1 - z0 + 1) as usize);
            if boxes > BOXES {
                return None;
            }
            if up < FLOOR {
                g.steep.push(t);
            }
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if up < FLOOR {
                        if over(&t, g.middle(x), g.middle(z), cell / 2.0) {
                            g.walls.push(((x, z), g.steep.len() as u32 - 1));
                        }
                    } else if let Some(h) = height(&t, g.middle(x), g.middle(z)) {
                        g.floors.push(((x, z), h));
                    }
                }
                if full(&g) {
                    return None;
                }
            }
        }
        // (water is swum on: a floor at its top; its cells counted as a triangle's are. Lava and bog are not swum)
        let near = [lo[0] - SEA, lo[1] - SEA, hi[0] + SEA, hi[1] + SEA];
        for w in shape.water.iter().filter(|w| w.swum()) {
            let round = w.size[0].hypot(w.size[2]) / 2.0;
            let mut b = [w.top[0] - round, w.top[2] - round, w.top[0] + round, w.top[2] + round];
            // (a sea about an island: as much of it as says he is in it. One apart from the model is taken whole)
            let meets = (0..2).all(|k| b[k] <= near[k + 2] && b[k + 2] >= near[k]);
            if meets && (0..2).any(|k| b[k] < near[k] || b[k + 2] > near[k + 2]) {
                b = core::array::from_fn(|k| if k < 2 { b[k].max(near[k]) } else { b[k].min(near[k]) });
                g.sea = Some(near);
            }
            for k in 0..2 {
                g.lo[k] = g.lo[k].min(b[k]);
                g.hi[k] = g.hi[k].max(b[k + 2]);
            }
            // (counted as numbers first: a box as wide as a number can be is no overflow)
            let sides = [b[2] - b[0], b[3] - b[1]].map(|v| ((v / cell) as usize).saturating_add(2));
            boxes = boxes.saturating_add(sides[0].saturating_mul(sides[1]));
            if boxes > BOXES {
                return None;
            }
            let ((x0, z0), (x1, z1)) = (g.of(b[0], b[1]), g.of(b[2], b[3]));
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if w.over(g.middle(x), g.middle(z)) {
                        g.floors.push(((x, z), w.top[1]));
                    }
                }
                if full(&g) {
                    return None;
                }
            }
        }
        // (one that grew past its room held the old beside the new: half as much again)
        let held = |cap: usize, room: usize, of: usize| if cap > room { cap / 2 * 3 * of } else { cap * of };
        g.most = held(g.floors.capacity(), g.floors.capacity().min(room), size_of::<(Cell, f32)>())
            + held(g.walls.capacity(), 0, size_of::<(Cell, u32)>())
            + held(g.steep.capacity(), 0, size_of::<[V3; 3]>());
        g.floors.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        g.floors.dedup_by(|a, b| a.0 == b.0 && a.1 - b.1 < SAME);
        g.floors.shrink_to_fit();
        g.walls.sort_unstable();
        g.walls.shrink_to_fit();
        // (the model's box, and as much of a sea as is walked)
        let round = g.sea.unwrap_or([lo[0], lo[1], hi[0], hi[1]]);
        g.starts = Starts::new(g.of(round[0], round[1]), g.of(round[2], round[3]), &g.floors, &g.walls);
        g.most = g.most.max(g.held());
        Some(g)
    }

    /// The same for those who climb no ledge: the game's characters.
    #[must_use]
    pub fn for_people(self) -> Ground {
        Ground { climb: STEP, ..self }
    }

    /// Whether a triangle of this ground is one for who walked on it: a floor they come to that `own`, the ground without
    /// the objects on it, has not already; or a wall or a ceiling in their way.
    #[must_use]
    pub fn in_the_way(&self, own: &Ground, walked: &Walked, t: &[V3; 3]) -> bool {
        let n = normal(t);
        let floor = n[1] / dot(n, n).sqrt().max(1e-12) >= FLOOR;
        let (low, high) = (t[0][1].min(t[1][1]).min(t[2][1]), t[0][1].max(t[1][1]).max(t[2][1]));
        let reached = |c: Cell| {
            let (start, floors) = self.floors_of(c);
            floors.iter().enumerate().filter(move |(k, _)| walked.has(start + k)).map(|(_, f)| f.1)
        };
        let ((x0, z0), (x1, z1)) = self.span(t);
        let cells = (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| (x, z)));
        let mut cells = cells.filter(|c| over(t, self.middle(c.0), self.middle(c.1), self.cell / 2.0));
        cells.any(|c| {
            let (x, z) = (self.middle(c.0), self.middle(c.1));
            let meets = |h: f32| {
                if !floor {
                    return high > h + HUG && low < h + HEAD;
                }
                // (its height there, and at its edge where the cell's middle is past it)
                let y = (t[0][1] - (n[0] * (x - t[0][0]) + n[2] * (z - t[0][2])) / n[1]).clamp(low, high);
                let is = |f: f32| (f - y).abs() <= HUG;
                is(h) && !own.floors_of(own.of(x, z)).1.iter().any(|f| is(f.1))
            };
            if reached(c).next().is_some() {
                return reached(c).any(meets);
            }
            // (nobody comes there, past a wall or the ground's edge: what is there is in the way of those beside it)
            [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|d| reached((c.0 + d.0, c.1 + d.1)).any(meets))
        })
    }

    /// The most bytes its lists held as it was made (what they keep is less).
    #[must_use]
    pub fn most_bytes(&self) -> usize {
        self.most
    }

    fn held(&self) -> usize {
        self.floors.len() * size_of::<(Cell, f32)>()
            + self.walls.len() * size_of::<(Cell, u32)>()
            + self.steep.len() * size_of::<[V3; 3]>()
            + self.starts.of.len() * size_of::<[u32; 2]>()
    }

    fn floors_of(&self, c: Cell) -> (usize, &[(Cell, f32)]) {
        self.starts.of(0, &self.floors, c)
    }

    fn walls_of(&self, c: Cell) -> (Cell, &[(Cell, u32)]) {
        (c, self.starts.of(1, &self.walls, c).1)
    }

    /// A cell's side, in metres.
    #[must_use]
    pub fn cell(&self) -> f32 {
        self.cell
    }

    fn of(&self, x: f32, z: f32) -> Cell {
        // (a place that is no number is far out too: `as` would make it the middle's cell, 0)
        let k = |v: f32| {
            let c = (v / self.cell).floor();
            if c.is_nan() { FARTHEST as i32 } else { c.clamp(-FARTHEST, FARTHEST) as i32 }
        };
        (k(x), k(z))
    }

    fn middle(&self, k: i32) -> f32 {
        (k as f32 + 0.5) * self.cell
    }

    /// The cells a triangle's box is over.
    fn span(&self, t: &[V3; 3]) -> (Cell, Cell) {
        let least = |k: usize| t[0][k].min(t[1][k]).min(t[2][k]);
        let most = |k: usize| t[0][k].max(t[1][k]).max(t[2][k]);
        (self.of(least(0), least(2)), self.of(most(0), most(2)))
    }

    /// Where a floor is.
    #[must_use]
    pub fn place(&self, at: At) -> V3 {
        let ((x, z), h) = self.floors.get(at).copied().unwrap_or(((0, 0), 0.0));
        [self.middle(x), h, self.middle(z)]
    }

    /// The floor under a point (one a little over it counts), and how far down it is.
    #[must_use]
    pub fn under(&self, p: V3) -> Option<(At, f32)> {
        // (a place out of the ground's box, or that is no number, has none: far enough out, its cell would be the farthest
        // one, and the floors of that cell another place's)
        let inside = |v: f32, k: usize| v >= self.lo[k] - self.cell && v <= self.hi[k] + self.cell;
        if !inside(p[0], 0) || !inside(p[2], 1) {
            return None;
        }
        let at = self.of(p[0], p[2]);
        let near = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (at.0 + x, at.1 + z)));
        let floor = |c: Cell| {
            let (start, floors) = self.floors_of(c);
            let k = floors.iter().rposition(|f| f.1 <= p[1] + STEP)?;
            Some((start + k, p[1] - floors[k].1))
        };
        // (its own cell's, as one beside it may be past a wall; else the nearest to it of the cells' beside it: a cell at a
        // ledge's edge may have only what is below the ledge)
        let own = floor(at).filter(|f| f.1 <= DROP);
        let found = own.or_else(|| near.filter_map(floor).min_by(|a, b| a.1.abs().total_cmp(&b.1.abs())));
        found.map(|(at, down)| (at, down.max(0.0)))
    }

    /// The floors whose cells are within `reach` of a place on the plan, each way: a column of cells at a time, found by
    /// halving. Only columns that have floors are gone to: water far from the ground may be millions of columns away.
    pub fn about(&self, p: V3, reach: f32) -> impl Iterator<Item = At> + '_ {
        let ((x0, z0), (x1, z1)) = (self.of(p[0] - reach, p[2] - reach), self.of(p[0] + reach, p[2] + reach));
        let to = |from: At, c: Cell| from + self.floors[from..].partition_point(|f| f.0 < c);
        let mut at = to(0, (x0, z0));
        core::iter::from_fn(move || {
            loop {
                let (x, z) = self.floors.get(at)?.0;
                if x > x1 {
                    return None;
                }
                if z < z0 {
                    at = to(at, (x, z0));
                } else if z > z1 {
                    at = to(at, (x + 1, z0));
                } else {
                    at += 1;
                    return Some(at - 1);
                }
            }
        })
    }

    /// Whether a wall of either cell's is between two places at a height.
    fn wall(&self, a: (Cell, &[(Cell, u32)]), b: (Cell, &[(Cell, u32)]), h: f32) -> bool {
        let from = [self.middle(a.0.0), h, self.middle(a.0.1)];
        let to = [self.middle(b.0.0), h, self.middle(b.0.1)];
        a.1.iter().chain(b.1).any(|&(_, w)| meets(&self.steep[w as usize], from, to))
    }

    /// Whether a wall is in his way at his chest that he does not go over as he goes over a ledge: it is higher, or it leans
    /// over him on one side of it.
    fn barred(&self, a: (Cell, &[(Cell, u32)]), b: (Cell, &[(Cell, u32)]), h: f32) -> bool {
        let (chest, top) = (h + CHEST, h + self.climb.max(CHEST) + SAME);
        let over = |c: (Cell, &[(Cell, u32)])| {
            let at = |y: f32| [self.middle(c.0.0), y, self.middle(c.0.1)];
            c.1.iter().any(|&(_, w)| meets(&self.steep[w as usize], at(chest), at(top)))
        };
        self.wall(a, b, chest) && (self.wall(a, b, top) || over(a) || over(b))
    }

    /// Whether a place is at the end of the water that was left off there: he swims on.
    fn at_sea(&self, p: V3) -> bool {
        let more = 2.0 * self.cell;
        self.sea.is_some_and(|b| p[0] < b[0] + more || p[2] < b[1] + more || p[0] > b[2] - more || p[2] > b[3] - more)
    }

    /// The bank he comes to in the cell beside his, where he stands at `h`: its height over the cell's middle (a slope that
    /// faces up, too steep to stand on), the highest within `reach` that he is over. One he is under (a roof's eaves, a
    /// tent's side from within) is none.
    fn bank(
        &self,
        here: (Cell, &[(Cell, u32)]),
        h: f32,
        there: (Cell, &[(Cell, u32)]),
        reach: f32,
        work: &mut usize,
    ) -> Option<f32> {
        let up = |w: u32| Some(&self.steep[w as usize]).filter(|t| normal(t)[1] > 0.0);
        let (x, z) = (self.middle(there.0.0), self.middle(there.0.1));
        *work = work.saturating_add(there.1.len());
        let over = there.1.iter().filter_map(|&(_, w)| height(up(w)?, x, z));
        let mut tops: Vec<f32> = over.filter(|b| *b <= reach).collect();
        tops.sort_unstable_by(|a, b| b.total_cmp(a));
        let chest = [self.middle(here.0.0), h + CHEST, self.middle(here.0.1)];
        tops.into_iter().find(|b| {
            // (over it: it is lower than he stands, or it is between his chest and a place just under it. The callers stop
            // at the most work)
            *b <= h || *work > WORK || {
                *work = work.saturating_add(here.1.len() + there.1.len());
                let mut slopes = here.1.iter().chain(there.1).filter_map(|&(_, w)| up(w));
                slopes.any(|t| meets(t, chest, [x, b - 0.01, z]))
            }
        })
    }

    /// What is past a bank, on the way from a floor (its cell and height) one cell at a time: down the bank as far as it
    /// goes, up it as far as a ledge.
    fn past(&self, from: Cell, h: f32, way: (i32, i32), work: &mut usize) -> Past {
        let (mut cell, mut y, mut low) = (from, h, h);
        loop {
            let next = (cell.0 + way.0, cell.1 + way.1);
            let here = self.walls_of(cell);
            let there = self.walls_of(next);
            *work = work.saturating_add(FIND + here.1.len() + there.1.len());
            let reach = low + self.climb;
            let bank = self.bank(here, y, there, reach, work);
            if *work > WORK {
                return Past::Blocked;
            }
            let (start, floors) = self.floors_of(next);
            let floor = floors.partition_point(|f| f.1 <= reach).checked_sub(1);
            // (a floor under the bank is not the one past it)
            let floor = floor.filter(|&k| bank.is_none_or(|b| b <= floors[k].1 + SAME));
            let Some(to) = floor.map(|k| floors[k].1).or(bank) else {
                // (an edge, when he came down to it: one at the top of a bank is as often the map's rim)
                let edge = y <= h && !self.wall(here, there, y + CHEST);
                return if edge { Past::Nothing } else { Past::Blocked };
            };
            // (over what he stands on at either end, as a ledge is climbed)
            if self.wall(here, there, y.max(to) + CHEST) {
                return Past::Blocked;
            }
            if let Some(k) = floor {
                return Past::Floor(start + k);
            }
            (cell, y, low) = (next, to, low.min(to));
        }
    }

    /// Where he can go from these floors: every floor reached, and the places he walks off with no floor below. `None` when
    /// it takes more than [`WORK`] steps (floors compared and walls tested), so the checks say nothing of it.
    #[must_use]
    pub fn walked(&self, from: &[At]) -> Option<Walked> {
        let mut to = Walked { seen: vec![0u64; self.floors.len().div_ceil(64)], count: 0, off: Vec::new() };
        let mut todo: VecDeque<At> = VecDeque::new();
        for &at in from.iter().filter(|at| **at < self.floors.len()) {
            if to.take(at) {
                todo.push_back(at);
            }
        }
        let mut off = BTreeMap::new();
        let mut work = 0usize;
        while let Some(at) = todo.pop_front() {
            let (cell, h) = self.floors[at];
            let here = self.walls_of(cell);
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let next = (cell.0 + dx, cell.1 + dz);
                let (start, floors) = self.floors_of(next);
                let there = self.walls_of(next);
                let cost = 1 + 3 * (here.1.len() + there.1.len());
                // (counted before each test it pays for: one cell's walls may be many)
                work = work.saturating_add(cost + FIND);
                if work > WORK {
                    return None;
                }
                let wall = self.barred(here, there, h);
                let reach = h + self.climb;
                // (the floors are sorted: the one he walks on is the highest within a step, the ones he climbs to are those
                // above a step and within a ledge)
                let walk = floors.partition_point(|f| f.1 <= h + STEP);
                let top = floors.partition_point(|f| f.1 <= reach);
                // (and none of them under a bank he comes to: he is on the bank there)
                let bank = self.bank(here, h, there, reach, &mut work);
                if work > WORK {
                    return None;
                }
                let least = bank.map_or(0, |b| floors.partition_point(|f| f.1 + SAME < b));
                if let Some(k) = walk.checked_sub(1).filter(|k| *k >= least)
                    && !wall
                    && to.take(start + k)
                {
                    todo.push_back(start + k);
                }
                for (k, f) in floors.iter().enumerate().take(top).skip(walk.max(least)) {
                    // (a ledge is climbed over its low face, not through a wall at the height he lands at)
                    work = work.saturating_add(cost);
                    if work > WORK {
                        return None;
                    }
                    if !self.wall(here, there, f.1 + CHEST) && to.take(start + k) {
                        todo.push_back(start + k);
                    }
                }
                if top > least {
                    continue;
                }
                let edge = if bank.is_some() {
                    let past = self.past(cell, h, (dx, dz), &mut work);
                    if work > WORK {
                        return None;
                    }
                    if let Past::Floor(at) = past
                        && to.take(at)
                    {
                        todo.push_back(at);
                    }
                    matches!(past, Past::Nothing)
                } else {
                    !wall
                };
                if edge && (dx == 0 || dz == 0) {
                    // (one for each 4 m: an edge is many)
                    let p = self.place(at);
                    if self.at_sea(p) {
                        continue;
                    }
                    off.entry(((p[0] / 4.0).floor() as i32, (p[2] / 4.0).floor() as i32)).or_insert(p);
                }
            }
        }
        to.off = off.into_values().collect();
        Some(to)
    }
}

#[cfg(test)]
mod tests {
    use super::super::WaterBox;
    use super::super::mesh::Mesh;
    use super::*;

    /// A floor from a corner to another at a height.
    fn floor(m: &mut Mesh, a: [f32; 2], b: [f32; 2], h: f32) {
        let k = m.vertices.len() as u32;
        m.vertices.extend([[a[0], h, a[1]], [a[0], h, b[1]], [b[0], h, b[1]], [b[0], h, a[1]]]);
        m.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
        m.materials.extend([0, 0]);
    }

    /// A wall along z at an x, of a material.
    fn wall(m: &mut Mesh, x: f32, z: [f32; 2], h: [f32; 2], mat: u16) {
        let k = m.vertices.len() as u32;
        m.vertices.extend([[x, h[0], z[0]], [x, h[0], z[1]], [x, h[1], z[1]], [x, h[1], z[0]]]);
        m.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
        m.materials.extend([mat, mat]);
    }

    fn shape(mesh: Mesh) -> Shape {
        Shape { mesh, materials: vec![super::super::GROUNDS[0].1], water: Vec::new() }
    }

    fn reaches(g: &Ground, from: V3, to: V3) -> bool {
        let start = g.under(from).unwrap().0;
        g.walked(&[start]).unwrap().has(g.under(to).unwrap().0)
    }

    #[test]
    fn floors_ledges_and_walls() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 0.0);
        floor(&mut m, [10.0, 0.0], [20.0, 10.0], 2.0);
        wall(&mut m, 10.0, [0.0, 10.0], [0.0, 2.0], 0);
        floor(&mut m, [20.0, 0.0], [30.0, 10.0], 6.0);
        wall(&mut m, 20.0, [0.0, 10.0], [2.0, 6.0], 0);
        let g = Ground::new(&shape(m.clone())).unwrap();
        let (low, mid, high) = ([5.0, 0.0, 5.0], [15.0, 2.0, 5.0], [25.0, 6.0, 5.0]);
        assert!(reaches(&g, low, mid), "a ledge of two metres is climbed");
        assert!(!reaches(&g, mid, high), "one of four is not");
        assert!(reaches(&g, high, low), "and down is a fall");
    }

    #[test]
    fn a_wall_is_in_the_way_until_there_is_a_gap_in_it() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [20.0, 10.0], 0.0);
        wall(&mut m, 10.1, [-1.0, 11.0], [0.0, 5.0], 0);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(!reaches(&g, [5.0, 0.0, 5.0], [15.0, 0.0, 5.0]));
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [20.0, 10.0], 0.0);
        wall(&mut m, 10.1, [-1.0, 7.0], [0.0, 5.0], 0);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(reaches(&g, [5.0, 0.0, 5.0], [15.0, 0.0, 5.0]));
    }

    /// A slope along x from a place to another, across z.
    fn slope(m: &mut Mesh, a: [f32; 2], b: [f32; 2], z: [f32; 2]) {
        let k = m.vertices.len() as u32;
        m.vertices.extend([[a[0], a[1], z[0]], [a[0], a[1], z[1]], [b[0], b[1], z[1]], [b[0], b[1], z[0]]]);
        m.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
        m.materials.extend([0, 0]);
    }

    #[test]
    fn a_bank_too_steep_to_stand_on_is_no_edge() {
        // (63 degrees, two metres up, between two floors that end in walls)
        let room = |up: f32| {
            let mut m = Mesh::default();
            floor(&mut m, [0.0, 0.0], [10.0, 10.0], 0.0);
            slope(&mut m, [10.0, 0.0], [10.0 + up / 2.0, up], [0.0, 10.0]);
            floor(&mut m, [10.0 + up / 2.0, 0.0], [30.0, 10.0], up);
            Ground::new(&shape(m)).unwrap()
        };
        let g = room(2.0);
        let (low, high) = ([5.0, 0.0, 5.0], [25.0, 2.0, 5.0]);
        assert!(reaches(&g, high, low), "down the bank");
        assert!(reaches(&g, low, high), "and up it, as a ledge of that height");
        let walked = g.walked(&[g.under(low).unwrap().0]).unwrap();
        let bank = |p: &V3| (p[0] - 10.5).abs() < 1.0 && (1.0..9.0).contains(&p[2]);
        assert!(!walked.off.iter().any(bank), "neither its foot nor its top is walked off: {:?}", walked.off);
        assert!(!walked.off.is_empty(), "the floors' own edges are");
        let g = room(8.0);
        assert!(!reaches(&g, [5.0, 0.0, 5.0], [25.0, 8.0, 5.0]), "one of eight metres is not gone up");
        assert!(reaches(&g, [25.0, 8.0, 5.0], [5.0, 0.0, 5.0]), "but down");
        let walked = g.walked(&[g.under([5.0, 0.0, 5.0]).unwrap().0]).unwrap();
        assert!(!walked.off.iter().any(bank), "and it is no edge: {:?}", walked.off);
        // (one down to nothing, an island's skirt, is an edge)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 0.0);
        slope(&mut m, [10.0, 0.0], [14.0, -8.0], [0.0, 10.0]);
        let g = Ground::new(&shape(m)).unwrap();
        let off = g.walked(&[g.under([5.0, 0.0, 5.0]).unwrap().0]).unwrap().off;
        assert!(off.iter().any(|p| p[0] > 9.0 && (4.0..8.0).contains(&p[2])), "{off:?}");
        // (a wall that leans, with a floor on its other side, is a wall still)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [20.0, 10.0], 0.0);
        slope(&mut m, [10.1, 0.0], [10.6, 5.0], [-1.0, 11.0]);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(!reaches(&g, [5.0, 0.0, 5.0], [15.0, 0.0, 5.0]));
        assert!(!reaches(&g, [15.0, 0.0, 5.0], [5.0, 0.0, 5.0]));
    }

    #[test]
    fn a_bank_hides_the_floor_and_the_water_under_it() {
        // (a mound two metres high set on a floor that runs on under it, across the whole way)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [30.0, 10.0], 0.0);
        slope(&mut m, [10.0, 0.0], [11.0, 2.0], [0.0, 10.0]);
        floor(&mut m, [11.0, 0.0], [20.0, 10.0], 2.0);
        slope(&mut m, [20.0, 2.0], [21.0, 0.0], [0.0, 10.0]);
        let g = Ground::new(&shape(m)).unwrap();
        let (near, top, far) = ([5.0, 0.0, 5.0], [15.0, 2.0, 5.0], [25.0, 0.0, 5.0]);
        for (from, to) in [(near, top), (top, near), (far, top), (top, far), (near, far), (far, near)] {
            assert!(reaches(&g, from, to), "{from:?} to {to:?}");
        }
        // (a steep shore, its water's box reaching under the land)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 2.0);
        slope(&mut m, [10.0, 2.0], [14.0, -6.0], [0.0, 10.0]);
        let mut s = shape(m);
        s.water.push(WaterBox { top: [20.0, 0.0, 5.0], size: [40.0, 5.0, 10.0], turn: 0.0, material: 28 });
        let g = Ground::new(&s).unwrap();
        let (land, sea) = ([5.0, 2.0, 5.0], [30.0, 0.0, 5.0]);
        assert!(reaches(&g, land, sea), "into the water");
        assert!(reaches(&g, sea, land), "and out of it");
        // (a steep roof, its eaves about two metres over the floor, is walked under)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [20.0, 10.0], 0.0);
        slope(&mut m, [10.1, 1.75], [12.1, 5.75], [0.0, 10.0]);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(reaches(&g, [5.0, 0.0, 5.0], [15.0, 0.0, 5.0]), "in under the eaves");
        assert!(reaches(&g, [15.0, 0.0, 5.0], [5.0, 0.0, 5.0]), "and out");
    }

    #[test]
    fn what_is_under_and_what_is_walked_off() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        let mut s = shape(m);
        let g = Ground::new(&s).unwrap();
        assert!((g.under([5.0, 3.0, 5.0]).unwrap().1 - 2.0).abs() < 1e-3);
        assert!(g.under([5.0, 0.0, 5.0]).is_none(), "the floor is over it");
        assert!(g.under([40.0, 3.0, 5.0]).is_none());
        // (at a ledge's edge, its cell's middle past it: the ledge is under him, not what is below it)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.1, 10.0], 9.0);
        floor(&mut m, [0.0, 0.0], [20.0, 10.0], 0.0);
        let ledge = Ground::new(&shape(m)).unwrap();
        assert!(ledge.under([10.05, 9.0, 5.0]).unwrap().1 < 1e-3);
        assert!((ledge.under([15.0, 9.0, 5.0]).unwrap().1 - 9.0).abs() < 1e-3);
        // (beside a thin wall, its own side's floor, not a nearer one past the wall)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 0.0);
        wall(&mut m, 10.0, [0.0, 10.0], [0.0, 4.0], 0);
        floor(&mut m, [10.0, 0.0], [20.0, 10.0], 0.2);
        let two = Ground::new(&shape(m)).unwrap();
        assert!((two.under([9.9, 0.3, 5.0]).unwrap().1 - 0.3).abs() < 1e-3);
        let off = g.walked(&[g.under([5.0, 1.0, 5.0]).unwrap().0]).unwrap().off;
        assert!(off.len() >= 8 && off.len() <= 16, "its four edges: {}", off.len());
        // water about it
        s.water.push(WaterBox { top: [5.0, 0.0, 5.0], size: [200.0, 5.0, 200.0], turn: 0.0, material: 28 });
        let g = Ground::new(&s).unwrap();
        let walked = g.walked(&[g.under([5.0, 1.0, 5.0]).unwrap().0]).unwrap();
        assert!(walked.count() > 100_000, "it is swum in");
        assert!(walked.off.iter().all(|p| p[0].abs() > 90.0 || p[2].abs() > 90.0), "only its own edges are walked off");
    }

    #[test]
    fn a_ground_too_large_is_not_walked() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        let mut s = shape(m);
        // (a lake of 10 km apart from a small floor: its cells alone are past the most)
        s.water.push(WaterBox { top: [9000.0, 0.0, 5.0], size: [10_000.0, 5.0, 10_000.0], turn: 0.0, material: 28 });
        assert!(Ground::new(&s).is_none(), "water counts");
        s.water.clear();
        // (a map so wide that its cells would be more than a metre)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 0.0);
        floor(&mut m, [2100.0, 0.0], [2110.0, 10.0], 0.0);
        assert!(Ground::new(&shape(m)).is_none(), "a wide one");
        // (floors over more cells than the most)
        let mut m = Mesh::default();
        for k in 0..40 {
            floor(&mut m, [0.0, 0.0], [1000.0, 1000.0], k as f32);
        }
        assert!(Ground::new(&shape(m)).is_none(), "triangles count");
        assert!(Ground::new(&s).is_some());
    }

    #[test]
    fn a_wall_stops_a_climb_and_lava_is_not_swum() {
        // (a platform 1 m up beside a floor, a wall the height of a room between them)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 0.0);
        floor(&mut m, [10.0, 0.0], [20.0, 10.0], 1.0);
        wall(&mut m, 10.0, [0.0, 10.0], [0.0, 4.0], 0);
        let g = Ground::new(&shape(m.clone())).unwrap();
        assert!(!reaches(&g, [5.0, 0.0, 5.0], [15.0, 1.0, 5.0]), "a wall is no ledge");
        // (a ledge's own low face is none)
        let mut low = Mesh::default();
        floor(&mut low, [0.0, 0.0], [10.0, 10.0], 0.0);
        floor(&mut low, [10.0, 0.0], [20.0, 10.0], 1.0);
        wall(&mut low, 10.0, [0.0, 10.0], [0.0, 1.0], 0);
        let g = Ground::new(&shape(low)).unwrap();
        assert!(reaches(&g, [5.0, 0.0, 5.0], [15.0, 1.0, 5.0]));
        // (a pool of lava between two floors is not crossed, one of water is)
        let mut two = Mesh::default();
        floor(&mut two, [0.0, 0.0], [10.0, 10.0], 0.0);
        floor(&mut two, [30.0, 0.0], [40.0, 10.0], 0.0);
        let mut s = shape(two);
        let pool = |material| WaterBox { top: [20.0, 0.0, 5.0], size: [20.0, 3.0, 10.0], turn: 0.0, material };
        s.water = vec![pool(super::super::water_of("lava").unwrap())];
        let g = Ground::new(&s).unwrap();
        assert!(!reaches(&g, [5.0, 0.0, 5.0], [35.0, 0.0, 5.0]), "lava");
        s.water = vec![pool(super::super::water_of("water").unwrap())];
        let g = Ground::new(&s).unwrap();
        assert!(reaches(&g, [5.0, 0.0, 5.0], [35.0, 0.0, 5.0]), "water");
    }

    #[test]
    fn a_tall_stack_of_floors_is_walked_in_its_range() {
        // (2,000 floors a metre apart over 2 m: each takes the floors within its reach, not all)
        let mut m = Mesh::default();
        for k in 0..2000 {
            floor(&mut m, [0.0, 0.0], [2.0, 2.0], k as f32);
        }
        let g = Ground::new(&shape(m)).unwrap();
        let start = g.under([1.0, 0.0, 1.0]).unwrap().0;
        assert!(g.walked(&[start]).is_some());
    }

    #[test]
    fn a_place_far_out_has_no_floor_and_no_overflow() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        let g = Ground::new(&shape(m)).unwrap();
        for far in [1e12, -1e12, f32::MAX, f32::MIN, f32::INFINITY, f32::NAN] {
            assert!(g.under([far, 3.0, far]).is_none(), "{far}");
            assert!(g.under([5.0, 3.0, far]).is_none(), "{far}");
        }
        // (a ground far out: in the farthest cell, with no floor there)
        let mut m = Mesh::default();
        floor(&mut m, [1e12, 1e12], [1e12 + 10.0, 1e12 + 10.0], 0.0);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(g.under([1e12 + 5.0, 1.0, 1e12 + 5.0]).is_none());
        assert!(g.walked(&[]).is_some_and(|w| w.count() == 0));
    }

    #[test]
    fn a_place_farther_than_the_farthest_cell_is_not_in_that_cells_water() {
        // (water at the farthest cell the ground counts: a place ten thousand times as far has that cell too)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        let mut s = shape(m);
        let far = FARTHEST * CELL;
        s.water.push(WaterBox { top: [far, 0.0, 5.0], size: [10.0, 5.0, 10.0], turn: 0.0, material: 28 });
        let g = Ground::new(&s).unwrap();
        assert!(g.under([far, 1.0, 5.0]).is_some(), "the water's own place");
        assert!(g.under([1e12, 1.0, 5.0]).is_none());
        assert!(g.under([5.0, 2.0, 5.0]).is_some_and(|(_, down)| (down - 1.0).abs() < 1e-3), "the floor's");
    }

    #[test]
    fn the_floors_about_a_place_are_those_of_its_cells() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 5.0);
        let g = Ground::new(&shape(m)).unwrap();
        let about = |p: V3, reach: f32| g.about(p, reach).map(|at| g.place(at)).collect::<Vec<_>>();
        let near = about([5.25, 0.0, 5.25], 0.5);
        assert_eq!(near.len(), 2 * 9, "three cells each way, of two storeys");
        assert!(near.iter().all(|p| (p[0] - 5.25).abs() <= 0.5 && (p[2] - 5.25).abs() <= 0.5));
        assert_eq!(about([5.0, 0.0, 5.0], 1e7).len(), 2 * 20 * 20, "all of it, however far the reach");
        assert!(about([50.0, 0.0, 5.0], 1.5).is_empty());
    }

    #[test]
    fn floors_far_apart_are_found_without_a_look_at_what_is_between() {
        // (a pool a hundred thousand km off: two hundred million columns of cells between it and the floor)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        let mut s = shape(m);
        s.water.push(WaterBox { top: [1e8, 0.0, 5.0], size: [64.0, 5.0, 10.0], turn: 0.0, material: 28 });
        let g = Ground::new(&s).unwrap();
        let start = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(g.about([5.0, 0.0, 5.0], 1e7).count(), 20 * 20);
            assert!(g.about([5.0, 0.0, 5.0], 2e8).count() > 20 * 20, "the pool's too");
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "{:?}", start.elapsed());
    }

    #[test]
    fn a_floor_over_the_whole_side_is_a_ground() {
        // (two triangles over about 2,000 x 2,000 cells: their boxes are twice the floors they hold)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [1000.0, 1000.0], 0.0);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(g.under([500.0, 1.0, 500.0]).is_some_and(|(_, down)| (down - 1.0).abs() < 1e-3));
    }

    #[test]
    fn a_closed_slab_holds_no_more_than_its_floor_and_its_outline() {
        // (its underside faces down, level: in nobody's way. A wall across it is in the cells it crosses, not its box's)
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [100.0, 100.0], 0.0);
        let sheet = Ground::new(&shape(m.clone())).unwrap().floors.len();
        let k = m.vertices.len() as u32;
        m.vertices.extend([[0.0, -1.0, 0.0], [0.0, -1.0, 100.0], [100.0, -1.0, 100.0], [100.0, -1.0, 0.0]]);
        m.triangles.extend([[k, k + 2, k + 1], [k, k + 3, k + 2]]);
        m.materials.extend([0, 0]);
        let under = Ground::new(&shape(m.clone())).unwrap();
        assert_eq!((under.floors.len(), under.walls.len()), (sheet, 0));
        // (12 bytes a floor, and 8 a cell for where its floors start)
        assert!(under.most_bytes() < sheet * 21, "its list is made once: {}", under.most_bytes());
        let (a, b) = ([-1.0, -0.8], [101.0, 101.2]);
        m.vertices.extend([[a[0], 0.0, a[1]], [b[0], 0.0, b[1]], [b[0], 4.0, b[1]], [a[0], 4.0, a[1]]]);
        m.triangles.extend([[k + 4, k + 5, k + 6], [k + 4, k + 6, k + 7]]);
        m.materials.extend([0, 0]);
        let g = Ground::new(&shape(m)).unwrap();
        assert!((200..2000).contains(&g.walls.len()), "a diagonal wall across 204 cells: {}", g.walls.len());
        assert!(!reaches(&g, [90.0, 0.0, 80.0], [80.0, 0.0, 90.0]), "and it is a wall all the way");
    }

    #[test]
    fn a_walk_given_no_floor_of_its_own_takes_none() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(g.walked(&[usize::MAX]).is_some_and(|w| w.count() == 0));
    }

    #[test]
    fn an_island_in_a_wide_sea_is_walked_and_the_sea_has_no_edge() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [10.0, 10.0], 1.0);
        let mut s = shape(m);
        for turn in [0.0, 0.5] {
            s.water = vec![WaterBox { top: [5.0, 0.0, 5.0], size: [20_000.0, 5.0, 20_000.0], turn, material: 28 }];
            let g = Ground::new(&s).unwrap();
            let walked = g.walked(&[g.under([5.0, 1.0, 5.0]).unwrap().0]).unwrap();
            assert!(walked.count() > 100_000, "it is swum in");
            assert!(walked.off.is_empty(), "and goes on: {:?}", walked.off.first());
        }
        // (a pool that ends in sight has an edge still)
        s.water = vec![WaterBox { top: [5.0, 0.0, 5.0], size: [50.0, 5.0, 50.0], turn: 0.0, material: 28 }];
        let g = Ground::new(&s).unwrap();
        assert!(!g.walked(&[g.under([5.0, 1.0, 5.0]).unwrap().0]).unwrap().off.is_empty());
    }

    /// A low wall is climbed wherever it is in its cell: its top may be over no cell's middle.
    #[test]
    fn a_thin_low_wall_is_gone_over_and_a_high_one_is_not() {
        let room = |x: f32, high: f32| {
            let mut m = Mesh::default();
            floor(&mut m, [0.0, 0.0], [20.0, 10.0], 0.0);
            wall(&mut m, x, [-1.0, 11.0], [0.0, high], 0);
            wall(&mut m, x + 0.4, [-1.0, 11.0], [0.0, high], 0);
            floor(&mut m, [x, -1.0], [x + 0.4, 11.0], high);
            Ground::new(&shape(m)).unwrap()
        };
        let (here, there) = ([5.0, 0.0, 5.0], [15.0, 0.0, 5.0]);
        for x in [10.1, 10.3] {
            for (high, over) in [(1.0, true), (2.0, true), (2.6, false), (5.0, false)] {
                let g = room(x, high);
                assert_eq!((reaches(&g, here, there), reaches(&g, there, here)), (over, over), "{high} m at {x}");
            }
        }
    }

    /// A slope of 45 degrees is gone up in the largest cells too.
    #[test]
    fn a_ramp_is_gone_up_on_a_wide_map() {
        let mut m = Mesh::default();
        floor(&mut m, [0.0, 0.0], [20.0, 40.0], 0.0);
        slope(&mut m, [20.0, 0.0], [40.0, 20.0], [0.0, 40.0]);
        floor(&mut m, [40.0, 0.0], [60.0, 40.0], 20.0);
        floor(&mut m, [2000.0, 0.0], [2040.0, 40.0], 0.0);
        let g = Ground::new(&shape(m)).unwrap();
        assert!(g.cell() > 0.99, "{}", g.cell());
        assert!(reaches(&g, [5.0, 0.0, 20.0], [55.0, 20.0, 20.0]));
    }

    /// The time and the memory of grounds near their most, for the pull request's Measurements:
    /// `cargo test -p content --release --lib collision::walk -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn grounds_near_their_most_are_measured() {
        // (open floors, then one with a second storey over a third of it and 40 walls of 1 km, 4 m high: its lists' memory
        // is counted at its most, before they are cut to what they hold)
        for (side, walls) in [(256.0, 0), (512.0, 0), (1000.0, 0), (2000.0, 0), (1200.0, 40)] {
            let mut m = Mesh::default();
            floor(&mut m, [0.0, 0.0], [side, side], 0.0);
            if walls > 0 {
                floor(&mut m, [0.0, 0.0], [side, side / 3.0], 3.0);
            }
            for k in 0..walls {
                wall(&mut m, 10.0 + 29.0 * k as f32, [0.0, 1000.0], [0.0, 4.0], 0);
            }
            let t = std::time::Instant::now();
            let g = Ground::new(&shape(m)).unwrap();
            let made = t.elapsed();
            let start = g.under([side / 2.0, 1.0, side / 2.0]).unwrap().0;
            let t = std::time::Instant::now();
            let to = g.walked(&[start]);
            let walked = t.elapsed();
            // (a bit a floor, and at the very most every floor waiting)
            let walk_bytes = g.floors.len() / 8 + g.floors.len() * size_of::<At>();
            println!(
                "{side} m, {walls} walls: floors {} and walls {} made in {made:?}, {} MB at its most; walked in {walked:?} \
                 ({:?} floors), at most {} MB more",
                g.floors.len(),
                g.walls.len(),
                g.most_bytes() >> 20,
                to.map(|w| w.count()),
                walk_bytes >> 20
            );
        }
    }
}
