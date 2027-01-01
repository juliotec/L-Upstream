//! A surface made of fewer triangles, never further than a distance from what it was: an author's own ground in a map's
//! walking mesh ([`super::walkable`]), which the game makes of few triangles only.
//!
//! A corner goes to the other end of one of its sides, the nearest first, while that end is within the distance of every
//! plane that met in the corner (and in those that went to it before: it does not add up). No corner is anywhere the model
//! has none. What is left open stays where it was along its edge, no triangle turns over, a floor stays a floor and a wall
//! a wall.
//!
//! All that is round a corner is looked at again each time it changes. So that a large mesh takes a time in proportion to
//! its triangles and not to their square, whatever its form (a flat disc is all round one corner), no corner gets more round
//! it than [`MOST`], and one that has more from the start stays where it is. What is looked at in all has an end too: there
//! the surface is left as it is then, whole and no further off, only of more triangles.

use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use super::V3;
use super::mesh::{Mesh, welded};

/// How steep a floor is at most: the part of a triangle's normal that is up.
const FLOOR: f64 = 0.5;
/// How much a triangle may turn: the cosine.
const TURN: f64 = 0.5;

/// How much there may be. What real maps come to is far less: a village of the game's objects 33 triangles round a corner and
/// 131 planes, a wide flat field 122 triangles, and under 150 looks.
const MOST: Most = Most { near: 256, planes: 1024, looks: 1024 };

#[derive(Debug, Clone, Copy)]
struct Most {
    /// Triangles round it.
    near: usize,
    /// Planes that met in it, and in those that went to it.
    planes: usize,
    /// Looks at a triangle as one round a corner, for each triangle of the mesh.
    looks: usize,
}

/// A surface made of fewer triangles.
#[derive(Debug)]
pub struct Fewer {
    /// The surface.
    pub mesh: Mesh,
    /// It took too long to be made as plain as it could be: the corner of it where the most triangles met, and how many.
    pub crowded: Option<(V3, usize)>,
}

/// What it took, by count: a time is another on each PC.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Work {
    /// The steps put in the queue, and the most in it at once.
    steps: usize,
    queue: usize,
    /// How often a triangle was looked at as one round a corner.
    looks: usize,
}

type D3 = [f64; 3];
/// A plane: its normal, and how far the middle of the map is from it.
type Plane = [f64; 4];
/// A corner to go to another: how far off that is, the two, and how often each had changed.
type Step = Reverse<(u64, u32, u32, u32, u32)>;

fn cross(a: D3, b: D3) -> D3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: D3, b: D3) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

fn minus(a: D3, b: D3) -> D3 {
    core::array::from_fn(|k| a[k] - b[k])
}

/// A direction of length 1; none for what has no length.
fn unit(a: D3) -> Option<D3> {
    let l = dot(a, a).sqrt();
    (l > 1e-9).then(|| a.map(|v| v / l))
}

fn through(n: D3, p: D3) -> Plane {
    [n[0], n[1], n[2], -dot(n, p)]
}

/// A side as one of its triangles has it: that one's third corner, the side's ends in its order, its normal, and whether
/// all the side's triangles have the same third corner.
type Side = (u32, [u32; 2], D3, bool);

struct Surface {
    at: Vec<D3>,
    /// The triangles, and whether each is still there.
    faces: Vec<([u32; 3], bool)>,
    /// A corner's triangles, those gone among them.
    of: Vec<Vec<u32>>,
    /// How many of them are there.
    near: Vec<usize>,
    planes: Vec<Vec<Plane>>,
    /// How often a corner has changed: what was reckoned before counts no more. None: it is gone, or stays where it is.
    changed: Vec<Option<u32>>,
    most: Most,
    looks: Cell<usize>,
}

impl Surface {
    fn new(m: &Mesh, most: Most) -> Surface {
        let at: Vec<D3> = m.vertices.iter().map(|v: &V3| v.map(f64::from)).collect();
        let n = at.len();
        let mut s = Surface {
            at,
            faces: m.triangles.iter().map(|t| (*t, true)).collect(),
            of: vec![Vec::new(); n],
            near: vec![0; n],
            planes: vec![Vec::new(); n],
            changed: vec![Some(0); n],
            most,
            looks: Cell::new(0),
        };
        m.triangles.iter().flatten().for_each(|v| s.near[*v as usize] += 1);
        for (changed, _) in s.changed.iter_mut().zip(&s.near).filter(|(_, near)| **near > most.near) {
            *changed = None;
        }
        // (each side by its two corners: one of its triangles, and whether all have the same third corner)
        let mut sides: BTreeMap<(u32, u32), Side> = BTreeMap::new();
        for i in 0..s.faces.len() {
            let t = s.faces[i].0;
            let Some(normal) = s.normal(t) else {
                s.faces[i].1 = false;
                t.iter().for_each(|v| s.near[*v as usize] -= 1);
                continue;
            };
            let plane = through(normal, s.at[t[0] as usize]);
            for k in 0..3 {
                let (a, b, third) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                s.of[a as usize].push(i as u32);
                s.add(a, plane);
                let side = sides.entry((a.min(b), a.max(b))).or_insert((third, [a, b], normal, true));
                side.3 &= side.0 == third;
            }
        }
        // (a side with triangles on one hand only, one or the same from above and below, is an end of the surface: a plane
        // stands on it, so it stays where it is)
        for (_, [a, b], normal, _) in sides.into_values().filter(|side| side.3) {
            let (p, q) = (s.at[a as usize], s.at[b as usize]);
            if let Some(out) = unit(cross(minus(q, p), normal)) {
                s.add(a, through(out, p));
                s.add(b, through(out, p));
            }
        }
        s
    }

    /// A plane that meets in a corner. One that stays where it is needs none.
    fn add(&mut self, corner: u32, plane: Plane) {
        let (have, changed) = (&mut self.planes[corner as usize], &mut self.changed[corner as usize]);
        if changed.is_none() {
            return;
        }
        if !have.iter().any(|p| (0..4).all(|k| (p[k] - plane[k]).abs() < 1e-5)) {
            have.push(plane);
        }
        if have.len() > self.most.planes {
            *changed = None;
        }
    }

    fn normal(&self, t: [u32; 3]) -> Option<D3> {
        let [a, b, c] = t.map(|i| self.at[i as usize]);
        unit(cross(minus(b, a), minus(c, a)))
    }

    /// The triangles that are there around a corner.
    fn around(&self, corner: u32) -> impl Iterator<Item = u32> + '_ {
        let all = self.of[corner as usize].iter().copied().inspect(|_| self.looks.set(self.looks.get() + 1));
        all.filter(|i| self.faces[*i as usize].1)
    }

    fn beside(&self, corner: u32) -> BTreeSet<u32> {
        self.around(corner).flat_map(|i| self.faces[i as usize].0).filter(|v| *v != corner).collect()
    }

    /// How far off the surface is at most with a corner gone to another.
    fn off(&self, from: u32, to: u32) -> f64 {
        let p = self.at[to as usize];
        self.planes[from as usize].iter().map(|n| (dot([n[0], n[1], n[2]], p) + n[3]).abs()).fold(0.0, f64::max)
    }

    /// Whether the surface is whole, and no triangle turned over, with a corner gone to another, and that one has not too
    /// much round it then.
    fn may(&self, from: u32, to: u32) -> bool {
        if self.planes[from as usize].len() + self.planes[to as usize].len() > self.most.planes {
            return false;
        }
        let (mut shared, mut moved) = (0, 0);
        // (most that may not are known by one of their first triangles)
        for t in self.around(from).map(|i| self.faces[i as usize].0) {
            if t.contains(&to) {
                shared += 1;
                continue;
            }
            moved += 1;
            let (was, is) = (self.normal(t), self.normal(t.map(|v| if v == from { to } else { v })));
            let same = |was: D3, is: D3| dot(was, is) >= TURN && (was[1] >= FLOOR) == (is[1] >= FLOOR);
            if !was.zip(is).is_some_and(|(was, is)| same(was, is)) {
                return false;
            }
        }
        // (two corners that have more beside them in common than their side's triangles: parts that touch would be one)
        let common = || self.beside(from).intersection(&self.beside(to)).count();
        // (nor does a part go that is only the triangles of that side)
        shared > 0 && moved > 0 && self.near[to as usize] + moved <= self.most.near + shared && common() <= shared
    }

    fn go(&mut self, from: u32, to: u32) {
        let mine: Vec<u32> = self.around(from).collect();
        // (those gone are not looked at again)
        let Surface { of, faces, near, .. } = self;
        of[to as usize].retain(|i| faces[*i as usize].1);
        for i in mine {
            let (t, there) = &mut faces[i as usize];
            if t.contains(&to) {
                *there = false;
                t.iter().for_each(|v| near[*v as usize] -= 1);
            } else {
                *t = t.map(|v| if v == from { to } else { v });
                of[to as usize].push(i);
                near[to as usize] += 1;
            }
        }
        for p in core::mem::take(&mut self.planes[from as usize]) {
            self.add(to, p);
        }
        self.changed[from as usize] = None;
        self.changed[to as usize] = self.changed[to as usize].map(|n| n + 1);
    }
}

/// The surface of fewer triangles, nowhere further than `within` metres from the planes of what it was. Each keeps its
/// material.
#[must_use]
pub fn fewer(m: &Mesh, within: f32) -> Fewer {
    counted(m, within, MOST).0
}

/// [`fewer`], and what it took.
fn counted(m: &Mesh, within: f32, most: Most) -> (Fewer, Work) {
    let m = welded(m);
    let mut s = Surface::new(&m, most);
    let crowd = s.near.iter().zip(&m.vertices).max_by_key(|(near, _)| **near).map(|(near, at)| (*at, *near));
    let end = most.looks.saturating_mul(m.triangles.len());
    // (what it costs, in the order of a whole number: the same mesh is made on every PC)
    let step = |s: &Surface, from: u32, to: u32| -> Option<Step> {
        let off = s.off(from, to);
        let (a, b) = (s.changed[from as usize]?, s.changed[to as usize]?);
        (off <= f64::from(within)).then_some(Reverse(((off * 1e6) as u64, from, to, a, b)))
    };
    let good = |s: &Surface, Reverse((_, from, to, a, b)): &Step| {
        (s.changed[*from as usize], s.changed[*to as usize]) == (Some(*a), Some(*b))
    };
    let mut steps: BinaryHeap<Step> = BinaryHeap::new();
    for v in 0..s.at.len() as u32 {
        if s.changed[v as usize].is_some() {
            steps.extend(s.beside(v).into_iter().filter_map(|to| step(&s, v, to)));
        }
    }
    let mut work = Work { steps: steps.len(), queue: steps.len(), looks: 0 };
    let mut full = 2 * steps.len();
    let mut crowded = None;
    while let Some(next) = steps.pop() {
        if s.looks.get() > end {
            crowded = crowd;
            break;
        }
        if !good(&s, &next) {
            continue;
        }
        let Reverse((_, from, to, ..)) = next;
        if !s.may(from, to) {
            continue;
        }
        s.go(from, to);
        let had = steps.len();
        for v in s.beside(to) {
            steps.extend(step(&s, to, v));
            steps.extend(step(&s, v, to));
        }
        work.steps += steps.len() - had;
        work.queue = work.queue.max(steps.len());
        // (those that count no more are most of them: out)
        if steps.len() > full {
            steps.retain(|next| good(&s, next));
            full = full.max(2 * steps.len());
        }
    }
    work.looks = s.looks.get();
    let mut out = Mesh::default();
    let mut place: BTreeMap<u32, u32> = BTreeMap::new();
    for ((t, _), material) in s.faces.iter().zip(&m.materials).filter(|((_, there), _)| *there) {
        out.triangles.push(t.map(|v| {
            *place.entry(v).or_insert_with(|| {
                out.vertices.push(m.vertices[v as usize]);
                (out.vertices.len() - 1) as u32
            })
        }));
        out.materials.push(*material);
    }
    (Fewer { mesh: out, crowded }, work)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fewer(m: &Mesh, within: f32) -> Mesh {
        let Fewer { mesh, crowded } = super::fewer(m, within);
        assert_eq!(crowded, None);
        mesh
    }

    /// A ground of `n` by `n` squares of a metre, its height by a rule.
    fn ground(n: u32, high: impl Fn(f32, f32) -> f32) -> Mesh {
        let corner = |i: u32| ((i % (n + 1)) as f32, (i / (n + 1)) as f32);
        let vertices = (0..(n + 1) * (n + 1)).map(corner).map(|(x, z)| [x, high(x, z), z]).collect();
        let squares = (0..n).flat_map(|z| (0..n).map(move |x| z * (n + 1) + x));
        let triangles: Vec<[u32; 3]> =
            squares.flat_map(|i| [[i, i + n + 1, i + n + 2], [i, i + n + 2, i + 1]]).collect();
        Mesh { vertices, materials: vec![0; triangles.len()], triangles }
    }

    /// The height of a surface at a place; none where it has no floor.
    fn height(m: &Mesh, x: f32, z: f32) -> Option<f32> {
        m.triangles.iter().find_map(|t| {
            let [a, b, c] = t.map(|i| m.vertices[i as usize]);
            let d = (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0]);
            let v = ((x - a[0]) * (c[2] - a[2]) - (z - a[2]) * (c[0] - a[0])) / d;
            let w = ((b[0] - a[0]) * (z - a[2]) - (b[2] - a[2]) * (x - a[0])) / d;
            (v >= -1e-4 && w >= -1e-4 && v + w <= 1.0001).then(|| a[1] + v * (b[1] - a[1]) + w * (c[1] - a[1]))
        })
    }

    /// The furthest a ground is from another one, every 30 cm; no floor where there was one is a fail.
    fn apart(was: &Mesh, is: &Mesh, n: u32) -> f32 {
        let places = |k: u32| (0..n * 3).map(move |i| (i as f32 * 0.3 + 0.1, k as f32 * 0.3 + 0.1));
        let all = (0..n * 3).flat_map(places).filter(|(x, z)| *x < n as f32 && *z < n as f32);
        all.map(|(x, z)| (height(was, x, z).unwrap() - height(is, x, z).expect("a hole")).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn a_plain_square_is_two_triangles() {
        let is = fewer(&ground(12, |_, _| 3.0), 0.01);
        assert_eq!((is.triangles.len(), is.vertices.len(), is.materials.len()), (2, 4, 2));
        assert!(is.vertices.iter().all(|v| [0.0, 12.0].contains(&v[0]) && [0.0, 12.0].contains(&v[2])), "{is:?}");
    }

    /// Hills: fewer the further off they may be, and never more off than asked for (what is between two planes' crossing is
    /// at most a little over it).
    #[test]
    fn hills_stay_within_the_distance() {
        let was = ground(30, |x, z| (x * 0.35).sin() * 1.2 + (z * 0.27).cos() * 0.9);
        let mut last = was.triangles.len();
        for within in [0.05, 0.1, 0.2] {
            let is = fewer(&was, within);
            assert!(is.triangles.len() < last, "{within}: {} of {last}", is.triangles.len());
            assert!(apart(&was, &is, 30) <= within * 1.5, "{within}: {}", apart(&was, &is, 30));
            last = is.triangles.len();
        }
        assert!(last * 3 < was.triangles.len(), "{last}");
    }

    /// A step of 40 cm and a wall stay a step and a wall; a hole stays one.
    #[test]
    fn a_step_a_wall_and_a_hole_stay() {
        let mut was = ground(20, |x, _| if x < 10.0 { 0.0 } else { 0.4 });
        let middle = |t: &[u32; 3], m: &Mesh| -> V3 {
            core::array::from_fn(|k| t.iter().map(|i| m.vertices[*i as usize][k]).sum::<f32>() / 3.0)
        };
        let hole = |p: V3| (4.0..6.0).contains(&p[0]) && (4.0..6.0).contains(&p[2]);
        let keep: Vec<[u32; 3]> = was.triangles.iter().copied().filter(|t| !hole(middle(t, &was))).collect();
        was.materials.truncate(keep.len());
        was.triangles = keep;
        let is = fewer(&was, 0.1);
        assert!(is.triangles.len() < 40, "{}", is.triangles.len());
        for (x, z) in [(1.1, 1.2), (8.7, 15.2), (11.2, 3.3), (18.6, 18.1)] {
            assert!((height(&is, x, z).unwrap() - if x < 10.0 { 0.0 } else { 0.4 }).abs() < 0.02, "{x} {z}");
        }
        assert_eq!(height(&is, 5.1, 4.9), None, "the hole is closed");
    }

    /// A sheet seen from above and from below keeps both faces and its ends; triangles that are there many times too.
    #[test]
    fn a_sheet_of_two_faces_keeps_its_ends() {
        let mut was = ground(8, |_, _| 1.0);
        was.triangles.extend(was.triangles.clone().iter().map(|t| [t[0], t[2], t[1]]));
        was.materials.resize(was.triangles.len(), 0);
        let is = fewer(&was, 0.05);
        assert!(is.triangles.len() < 20, "{}", is.triangles.len());
        assert!(apart(&was, &is, 8) < 1e-3);
        let same = Mesh { triangles: vec![[0, 9, 10]; 40], materials: vec![0; 40], ..ground(8, |_, _| 1.0) };
        assert_eq!(fewer(&same, 0.2).triangles.len(), 40);
    }

    /// A flat square of 100 m: round its middle a ring of corners, `n` along each side, and as many along its end. Its middle
    /// is the first corner or the last, or there are two with a side between them.
    fn disc(n: u32, middles: &[V3], first: bool) -> Mesh {
        let side = |k: u32| (k % n) as f32 * 2.0 / n as f32 - 1.0;
        let ring = |far: f32| {
            (0..4 * n).map(move |k| match k / n {
                0 => [side(k) * far, 0.0, -far],
                1 => [far, 0.0, side(k) * far],
                2 => [-side(k) * far, 0.0, far],
                _ => [-far, 0.0, -side(k) * far],
            })
        };
        let many = middles.len() as u32;
        let (at, from) = if first { (0, many) } else { (8 * n, 0) };
        let rings = ring(25.0).chain(ring(50.0));
        let vertices: Vec<V3> = if first {
            middles.iter().copied().chain(rings).collect()
        } else {
            rings.chain(middles.iter().copied()).collect()
        };
        // (of two: the second has the half to the right of the middles of two sides)
        let (up, down) = (n / 2, 2 * n + n / 2);
        let of = |k: u32| at + u32::from(many == 2 && (up..down).contains(&k));
        let round = |k: u32| {
            let (a, b) = (from + k, from + (k + 1) % (4 * n));
            [[of(k), b, a], [a, b, b + 4 * n], [a, b + 4 * n, a + 4 * n]]
        };
        let mut triangles: Vec<[u32; 3]> = (0..4 * n).flat_map(round).collect();
        if many == 2 {
            triangles.extend([[at, at + 1, from + up], [at + 1, at, from + down]]);
        }
        Mesh { vertices, materials: vec![0; triangles.len()], triangles }
    }

    /// A third of a large flat disc's corners are beside one, and would be beside the one that it goes to, with all that go
    /// there after it. What is done is counted, no time: so much for a triangle, however many there are.
    #[test]
    fn a_large_disc_takes_no_more_for_a_triangle() {
        let middle: &[V3] = &[[0.0; 3]];
        let two: &[V3] = &[[-10.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let area = |m: &Mesh| -> f64 {
            let of = |t: &[u32; 3]| {
                let [a, b, c] = t.map(|i| m.vertices[i as usize].map(f64::from));
                ((b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0])) / -2.0
            };
            m.triangles.iter().map(of).sum()
        };
        // (for a triangle: at most so many steps, and looks at one round a corner)
        let few = |w: &Work, n: usize| w.steps.max(w.queue) <= 64 * n && w.looks <= MOST.looks * n;
        for (middles, first) in [(middle, true), (middle, false), (two, true), (two, false)] {
            for n in [500, 1000] {
                let was = disc(n, middles, first);
                let (Fewer { mesh: is, crowded }, work) = counted(&was, 0.05, MOST);
                let what = format!("{} middles, first: {first}, {}: {work:?}", middles.len(), was.triangles.len());
                assert!((area(&was) - 1e4).abs() < 1.0 && (area(&is) - 1e4).abs() < 1.0, "{what}: {}", area(&is));
                assert!(few(&work, was.triangles.len()) && crowded.is_none(), "{what}");
                assert!(is.triangles.len() <= 16, "{what}: {}", is.triangles.len());
            }
            // (and no corner gets too many: a small disc is made as plain as it can be)
            assert_eq!(fewer(&disc(20, middles, first), 0.05).triangles.len(), 2, "{} {first}", middles.len());
        }
        // (with no limit both are many times that, on a smaller one)
        let most = Most { near: usize::MAX / 2, planes: usize::MAX, looks: usize::MAX };
        let small = disc(150, middle, true);
        let (_, work) = counted(&small, 0.05, most);
        let n = small.triangles.len();
        assert!(work.steps > 2 * 64 * n && work.looks > 8 * MOST.looks * n, "{work:?}");
        // (and where the looks end, it does: the disc is whole, and the corner that took them is told)
        let (was, n) = (disc(500, middle, true), 6000);
        let (Fewer { mesh: is, crowded }, work) = counted(&was, 0.05, Most { looks: 50, ..MOST });
        assert!((area(&is) - 1e4).abs() < 1.0 && (17..n).contains(&is.triangles.len()), "{}", is.triangles.len());
        assert_eq!(crowded, Some(([0.0; 3], 2000)));
        assert!(work.looks < 60 * n, "{work:?}");
    }

    #[test]
    fn it_is_the_same_each_time() {
        let was = ground(16, |x, z| (x * 0.5).sin() * (z * 0.4).cos());
        let (a, b) = (fewer(&was, 0.1), fewer(&was, 0.1));
        assert_eq!((a.vertices, a.triangles), (b.vertices, b.triangles));
    }
}
