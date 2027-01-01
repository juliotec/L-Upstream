//! The game's objects ([`super::scenery`]) in what a map's walking mesh is made of, as simple as it takes: the game makes
//! one of few triangles ([`super::WALK_TRIANGLES`]), and its objects' own shapes are made for what touches them, not for
//! where someone walks. Nothing is changed while they fit. Else, no further than it takes:
//!
//! 1. What no one who walks comes to is left out: a roof, the inside of a rock, what is in the ground or flat on it.
//! 2. The mod's own ground is made of fewer triangles, nowhere further than 5 cm from what it was ([`super::fewer`]). One that is
//!    too much by itself goes as far as it takes, to 80 cm: without, nobody would walk in its map.
//! 3. Each object can be plainer in several ways: nowhere further than 5 to 30 cm from what it was, its corners near each
//!    other made one, or the box round it. What each of them takes from who walks is found first ([`Ways`]): the places it then
//!    stands in, all that is behind them when a doorway closes, and the floors on it that are no more where they were. Of
//!    all the objects' ways, the one that costs the fewest places for the triangles it saves is taken, again and again
//!    until they fit; of those that cost none, the one least far from what the object was, and of the largest. One that
//!    closes a way, or a larger one, is taken only when no other is left, whatever it saves. What room is left then goes to
//!    what cost the most.
//! 4. When a way closes by it, the same is tried with the ground within 10 cm of what it was, then within 20, and what
//!    takes the least is kept. A way that closes all the same is said, with where it is.
//! 5. What still does not fit is left out.
//!
//! An object of no more triangles than a box has is never changed; each object that was is named, and so is the ground. An
//! author has the last word on each ([`Word`]). The same map is always made the same: nothing goes by time or by chance.
//! What Link is stopped by is another shape.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::ops::Range;

use super::mesh::{self, Mesh};
use super::scenery::{Piece, Word};
use super::walk::ways::{Harm, Lost, Ways};
use super::walk::{At, Ground, Walked};
use super::{Shape, V3, WALK_TRIANGLES, crowded, few, fewer::fewer, has_area};

/// How far the mod's own ground may be from what it was, in metres, a step plainer each: the first before an object is
/// changed, the others after.
pub const GROUND: [f32; 5] = [0.05, 0.1, 0.2, 0.5, 0.8];
/// As many of those are for one that fits by itself: it is not made rougher than that for the objects on it.
pub(super) const FINE: usize = 3;
/// How far an object may be from what it was, in metres.
const PLAIN: [f32; 4] = [0.05, 0.1, 0.2, 0.3];
/// How near corners are to be one, in metres.
const COARSE: [f32; 4] = [0.2, 0.4, 0.8, 1.6];
/// The least a side of an object is after its corners are made fewer, of what it was: a post that is gone stops no one.
const LEAST: f32 = 0.6;
/// A box's triangles.
const BOXED: usize = 12;
/// Ways that close said in full, at most.
const SAID: usize = 4;

type Triangle = [V3; 3];

/// How an object is made plainer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    Whole,
    /// Nowhere further than this from what it was.
    Plain(f32),
    /// With the corners this near each other made one.
    Coarse(f32),
    Box,
}

impl How {
    /// How far what it is made of may be from what it was.
    fn off(self) -> f32 {
        match self {
            How::Whole => 0.0,
            How::Plain(m) | How::Coarse(m) => m,
            How::Box => f32::INFINITY,
        }
    }
}

/// One of the things an object may be made.
struct Make {
    how: How,
    now: Vec<Triangle>,
    /// How many triangles the game gets of it.
    n: usize,
    harm: Harm,
}

/// An object, and what it may be: whole first, then of fewer triangles each.
struct Part {
    piece: usize,
    makes: Vec<Make>,
    /// Its author wants it whole.
    kept: bool,
}

/// A change to an object that saves triangles.
struct Change {
    kept: bool,
    /// A way closes by it that is open as the object is now, or more is behind it.
    closes: bool,
    /// The places it costs more than what the object is now, and the triangles it saves.
    costs: i64,
    saves: i64,
    off: f32,
    /// How many triangles the object has.
    of: usize,
    to: usize,
}

impl Change {
    /// The one to take first is less: an author's word, then a way that stays open, then the places lost for a
    /// triangle, then how far it is.
    fn order(&self, o: &Change) -> Ordering {
        let places = (self.costs * o.saves).cmp(&(o.costs * self.saves));
        self.kept
            .cmp(&o.kept)
            .then(self.closes.cmp(&o.closes))
            .then(places)
            .then(self.off.total_cmp(&o.off))
            .then(o.of.cmp(&self.of))
    }
    /// The one to take back first is more: an author's word, then a way that opens again, then the places that come back (all
    /// there is room for is there to be used), then the fewest triangles for them.
    fn back(&self, o: &Change) -> Ordering {
        let ways = self.kept.cmp(&o.kept).then(self.closes.cmp(&o.closes));
        ways.then(self.costs.cmp(&o.costs)).then(o.saves.cmp(&self.saves))
    }
}

/// The box round triangles, along the plain axes.
fn round(of: &[Triangle]) -> [V3; 2] {
    let all = |f: fn(f32, f32) -> f32, start: f32| {
        of.iter().flatten().fold([start; 3], |b, p| core::array::from_fn(|k| f(b[k], p[k])))
    };
    [all(f32::min, f32::MAX), all(f32::max, f32::MIN)]
}

/// The triangles with the corners of each cube of side `near` made one, their middle. Flat ones and repeated ones go.
fn coarser(of: &[Triangle], near: f32) -> Vec<Triangle> {
    let cube = |p: &V3| p.map(|v| (v / near).floor() as i64);
    let mut corners: BTreeMap<[i64; 3], ([f64; 3], u32)> = BTreeMap::new();
    for p in of.iter().flatten() {
        let (sum, n) = corners.entry(cube(p)).or_default();
        *sum = core::array::from_fn(|k| sum[k] + f64::from(p[k]));
        *n += 1;
    }
    let middle = |c: &[i64; 3]| corners.get(c).map_or([0.0; 3], |(sum, n)| sum.map(|v| (v / f64::from(*n)) as f32));
    let mut seen = BTreeSet::new();
    of.iter()
        .filter_map(|t| {
            let mut c = t.each_ref().map(cube);
            // (the same triangle whichever corner it starts from)
            let first = (0..3).min_by_key(|k| c[*k]).unwrap_or(0);
            c.rotate_left(first);
            let t = c.each_ref().map(middle);
            (has_area(t) && seen.insert(c)).then_some(t)
        })
        .collect()
}

/// Whether what an object became is still about as large as it was.
fn stands(now: &[Triangle], whole: &[Triangle]) -> bool {
    let ([a, b], [c, d]) = (round(now), round(whole));
    !now.is_empty() && (0..3).all(|k| b[k] - a[k] >= LEAST * (d[k] - c[k]))
}

/// The box round triangles, turned as their object is.
fn boxed(of: &[Triangle], p: &Piece) -> Vec<Triangle> {
    let turned = Piece { at: [0.0; 3], scale: [1.0; 3], ..p.clone() };
    let axes: [[f64; 3]; 3] =
        core::array::from_fn(|k| turned.put(core::array::from_fn(|j| f64::from(u8::from(j == k)))));
    let along = |v: &V3| axes.map(|a| (0..3).map(|k| a[k] * f64::from(v[k])).sum::<f64>());
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for v in of.iter().flatten().map(along) {
        lo = core::array::from_fn(|k| lo[k].min(v[k]));
        hi = core::array::from_fn(|k| hi[k].max(v[k]));
    }
    let corner = |i: usize| -> V3 {
        let c: [f64; 3] = core::array::from_fn(|k| if i >> k & 1 == 1 { hi[k] } else { lo[k] });
        core::array::from_fn(|j| (0..3).map(|k| c[k] * axes[k][j]).sum::<f64>() as f32)
    };
    // (its corners by bits, x y z; each face counter-clockwise from outside)
    const FACES: [[usize; 4]; 6] = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
    let halves = FACES.iter().flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]]);
    halves.map(|t| t.map(corner)).filter(|t| has_area(*t)).collect()
}

impl Part {
    /// An object of what matters of it, and all it may be made for those who walk.
    fn new(piece: usize, whole: Vec<Triangle>, p: &Piece, ways: Option<&Ways>) -> Part {
        let mesh = mesh_of(&whole);
        let (few, n) = (whole.len() <= BOXED, count(&mesh));
        let was = ways.map(|w| (w, w.taken(&whole)));
        let make = |how: How| {
            let now = match how {
                How::Whole => return None,
                How::Plain(within) => {
                    let m = fewer(&mesh, within).mesh;
                    m.triangles.iter().map(|t| t.map(|i| m.vertices[i as usize])).collect()
                }
                How::Coarse(near) => coarser(&whole, near),
                How::Box => boxed(&whole, p),
            };
            let n = Some(count(&mesh_of(&now))).filter(|k| *k < n && *k > 0)?;
            if how != How::Box && !stands(&now, &whole) {
                return None;
            }
            let harm = was.as_ref().map(|(w, was)| w.harm(was, &w.taken(&now))).unwrap_or_default();
            Some(Make { how, now, n, harm })
        };
        let hows = PLAIN.map(How::Plain).into_iter().chain(COARSE.map(How::Coarse)).chain([How::Box]);
        let mut all: Vec<Make> = if few { Vec::new() } else { hows.filter_map(make).collect() };
        // (no one that another is as good as in all there is to it)
        let keys: Vec<_> = all.iter().map(|m| (m.n, m.how.off(), m.harm.closes(), m.harm.places())).collect();
        let beats = |a: usize, b: usize| {
            let (p, q) = (keys[a], keys[b]);
            a != b && p.0 <= q.0 && p.1 <= q.1 && p.2 <= q.2 && p.3 <= q.3 && (a < b || p != q)
        };
        let mut at = 0..keys.len();
        all.retain(|_| at.next().is_some_and(|k| !(0..keys.len()).any(|o| beats(o, k))));
        all.insert(0, Make { how: How::Whole, now: whole, n, harm: Harm::default() });
        Part { piece, makes: all, kept: p.walk == Some(Word::Whole) }
    }

    /// The change from one of the things it may be to one of fewer triangles.
    fn from(&self, from: usize, to: usize) -> Option<Change> {
        let (is, m) = (&self.makes[from], &self.makes[to]);
        let costs = m.harm.places() as i64 - is.harm.places() as i64;
        let closes = m.harm.closes_more(&is.harm);
        let (kept, off) = (self.kept, m.how.off());
        (m.n < is.n).then(|| Change { kept, closes, costs, saves: (is.n - m.n) as i64, off, of: is.n, to })
    }

    /// The best change to it from what it is now.
    fn change(&self, now: usize) -> Option<Change> {
        (0..self.makes.len()).filter_map(|to| self.from(now, to)).min_by(Change::order)
    }

    /// The worst change to what it is now that there is room to take back, and from what.
    fn back(&self, now: usize, room: usize) -> Option<(usize, Change)> {
        let all = (0..self.makes.len()).filter_map(|from| Some((from, self.from(from, now)?)));
        all.filter(|(_, c)| c.saves as usize <= room && (c.costs > 0 || c.kept)).max_by(|a, b| a.1.back(&b.1))
    }
}

/// What each object is made, for all of them to fit in `room` triangles if they can. Only the object that changed is looked
/// at again each time, as a map may have many thousands of them.
fn pick(parts: &[Part], room: usize) -> Vec<usize> {
    let mut at = vec![0; parts.len()];
    let first = |a: &Turn, b: &Turn| b.change.order(&a.change).then(b.part.cmp(&a.part));
    let next = |part: usize, at: usize| Some(Turn { change: parts[part].change(at)?, part, from: at, more: first });
    let mut turns: BinaryHeap<Turn> = (0..parts.len()).filter_map(|i| next(i, 0)).collect();
    let mut all: usize = parts.iter().map(|p| p.makes[0].n).sum();
    while all > room
        && let Some(Turn { change, part, .. }) = turns.pop()
    {
        all -= change.saves as usize;
        at[part] = change.to;
        turns.extend(next(part, change.to));
    }
    // (the last changes saved more than it took)
    let Some(mut spare) = room.checked_sub(all) else { return at };
    let worst = |a: &Turn, b: &Turn| a.change.back(&b.change).then(a.part.cmp(&b.part));
    let back = |part: usize, at: usize, spare: usize| {
        let (from, change) = parts[part].back(at, spare)?;
        Some(Turn { change, part, from, more: worst })
    };
    let mut turns: BinaryHeap<Turn> = at.iter().enumerate().filter_map(|(i, k)| back(i, *k, spare)).collect();
    while let Some(Turn { change, part, from, .. }) = turns.pop() {
        // (there was room for it before another was taken back, and may be none now: what there is room for is looked for again)
        if let Some(left) = spare.checked_sub(change.saves as usize) {
            spare = left;
            at[part] = from;
        }
        turns.extend(back(part, at[part], spare));
    }
    at
}

/// A change that waits for its turn: the object it is to, by its place among them, and what that one is before it. More is
/// the one to take first, by a rule that all in a queue have.
struct Turn {
    change: Change,
    part: usize,
    from: usize,
    more: fn(&Turn, &Turn) -> Ordering,
}

impl Ord for Turn {
    fn cmp(&self, o: &Turn) -> Ordering {
        (self.more)(self, o)
    }
}
impl PartialOrd for Turn {
    fn partial_cmp(&self, o: &Turn) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl PartialEq for Turn {
    fn eq(&self, o: &Turn) -> bool {
        self.cmp(o).is_eq()
    }
}
impl Eq for Turn {}

/// How many triangles the game gets of these: its wide ones are cut first.
fn count(of: &Mesh) -> usize {
    if of.triangles.is_empty() {
        return 0;
    }
    match mesh::cut(of, WALK_TRIANGLES) {
        Ok(m) if few(&m) => m.triangles.len(),
        _ => WALK_TRIANGLES + 1,
    }
}

fn mesh_of(of: &[Triangle]) -> Mesh {
    let triangles = (0..of.len() as u32).map(|k| [3 * k, 3 * k + 1, 3 * k + 2]).collect();
    Mesh { vertices: of.as_flattened().to_vec(), triangles, materials: vec![0; of.len()] }
}

/// The ground as it is made for the objects on it, and what they are made on it.
struct Plan {
    ground: Mesh,
    /// How far the ground is from what it was.
    off: Option<f32>,
    room: usize,
    at: Vec<usize>,
    /// How many triangles there is no room for, and how many places are lost.
    over: usize,
    places: usize,
    lost: Vec<Lost>,
}

/// The objects added to a map's ground (`parts`: each one's place in `pieces`, and its triangles, after the ground's own)
/// made as simple as its walking mesh needs them, for those who start at `starts` ([`Ground::under`] them). What to say of
/// them. A ground that is too much by itself, however plain, keeps none of them: it is refused, and said, where the mesh is
/// made.
pub fn simplify(shape: &mut Shape, parts: &[(usize, Range<usize>)], pieces: &[Piece], starts: &[V3]) -> Vec<String> {
    let Some(own) = parts.first().map(|p| p.1.start) else { return Vec::new() };
    let ground = Shape {
        mesh: Mesh {
            vertices: shape.mesh.vertices.clone(),
            triangles: shape.mesh.triangles[..own].to_vec(),
            materials: shape.mesh.materials[..own].to_vec(),
        },
        materials: shape.materials.clone(),
        water: shape.water.clone(),
    };
    let here = parts.iter().filter(|(piece, _)| pieces[*piece].walk != Some(Word::None));
    let mut whole: Vec<(usize, Vec<Triangle>)> = here
        .map(|(piece, faces)| {
            let stops = faces.clone().filter(|k| shape.stops_link(*k));
            (*piece, stops.map(|k| shape.triangle(k)).collect())
        })
        .collect();
    let room_on = |ground: &Mesh| WALK_TRIANGLES.saturating_sub(count(ground));
    let left = |of: &[(usize, Vec<Triangle>)]| of.iter().map(|p| count(&mesh_of(&p.1))).sum::<usize>();
    let room = room_on(&ground.mesh);
    let mut seen = None;
    if left(&whole) > room {
        seen = walked(shape, &ground, starts);
        if let Some((g, own, walked, _)) = &seen {
            for p in &mut whole {
                p.1.retain(|t| g.in_the_way(own, walked, t));
            }
        }
    }
    let fits = left(&whole) <= room;
    let ways = seen.as_ref().filter(|_| !fits).map(|(g, own, walked, starts)| Ways::new(g, own, walked, starts));
    let part = |(piece, of): (usize, Vec<Triangle>)| {
        if fits {
            let (n, now) = (count(&mesh_of(&of)), of);
            let makes = vec![Make { how: How::Whole, now, n, harm: Harm::default() }];
            return Part { piece, makes, kept: false };
        }
        Part::new(piece, of, &pieces[piece], ways.as_ref())
    };
    let parts: Vec<Part> = whole.into_iter().map(part).collect();
    let plan = |ground: Mesh, off: Option<f32>| {
        let room = room_on(&ground);
        let at = pick(&parts, room);
        let makes = || parts.iter().zip(&at).map(|(p, k)| &p.makes[*k]);
        let (places, lost) = match &ways {
            Some(w) => w.together(&makes().map(|m| &m.harm).collect::<Vec<_>>()),
            None => (0, Vec::new()),
        };
        let over = makes().map(|m| m.n).sum::<usize>().saturating_sub(room);
        Plan { ground, off, room, at, over, places, lost }
    };
    let (mut best, mut crowd): (Option<Plan>, _) = (None, None);
    if !fits {
        for (k, within) in GROUND.iter().enumerate() {
            let good = best.as_ref().is_some_and(|b| b.over == 0 && b.lost.is_empty());
            // (rougher than the fine ones only when it does not fit by itself)
            if good || crowd.is_some() || (k >= FINE && (room > 0 || best.is_some())) {
                break;
            }
            // (a ground that is as plain as it can be stays as it is, and nothing is said of it)
            let plain = fewer(&ground.mesh, *within);
            crowd = plain.crowded;
            let plain = plain.mesh;
            if plain.triangles.len() < ground.mesh.triangles.len() && room_on(&plain) > 0 {
                let now = plan(plain, Some(*within));
                let value = |p: &Plan| (p.over, p.lost.len(), p.places);
                if best.as_ref().is_none_or(|b| value(&now) < value(b)) {
                    best = Some(now);
                }
            }
        }
    }
    let Plan { ground: mut out, off, room, at, lost, .. } = best.unwrap_or_else(|| plan(ground.mesh, None));
    // (still too many: as many as there is room for, those to be kept whole first)
    let mut chosen: Vec<(&Part, &Make)> = parts.iter().zip(&at).map(|(p, k)| (p, &p.makes[*k])).collect();
    chosen.sort_by_key(|(p, _)| !p.kept);
    let mut used = 0;
    // (what is said of them, the least change first: how far at most, and which)
    let mut changed: [(f32, Vec<&str>); 4] = Default::default();
    for (p, make) in chosen.into_iter().filter(|(_, m)| m.n > 0) {
        let left_out = used + make.n > room;
        let line = match make.how {
            _ if left_out => 3,
            How::Whole => usize::MAX,
            How::Plain(_) => 0,
            How::Coarse(_) => 1,
            How::Box => 2,
        };
        if let Some((off, ids)) = changed.get_mut(line) {
            *off = off.max(make.how.off());
            ids.push(&pieces[p.piece].id);
        }
        if left_out {
            continue;
        }
        used += make.n;
        let (m, k) = (mesh_of(&make.now), out.vertices.len() as u32);
        out.vertices.extend(m.vertices);
        out.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + k)));
        out.materials.extend(m.materials);
    }
    shape.mesh = out;
    if room == 0 {
        return Vec::new();
    }
    let line = |what: String| format!("in its walking mesh ({WALK_TRIANGLES} triangles at most) {what}");
    let own = off.map(|d| format!("plainer, up to {:.0} cm off: its own ground", d * 100.0));
    let what = |(k, (off, ids)): (usize, (f32, Vec<&str>))| {
        let how = match k {
            0 => format!("plainer, up to {:.0} cm off", off * 100.0),
            1 => format!("with corners within {off} m made one"),
            2 => "as the box round each, which characters go round".to_owned(),
            _ => "not at all, and characters walk into them".to_owned(),
        };
        (!ids.is_empty()).then(|| format!("{how}: {}", ids.join(", ")))
    };
    let shut = |l: &Lost| {
        let by: Vec<&str> = l.by.iter().map(|i| pieces[parts[*i].piece].id.as_str()).collect();
        let [x, y, z] = l.at;
        let by = match by.as_slice() {
            [] => String::new(),
            by => format!(
                ", by: {}. \"navmesh\": \"whole\" on a place keeps its object as it is, and \"none\" leaves it out",
                by.join(", ")
            ),
        };
        format!(
            "a way is closed at ({x:.1}, {y:.1}, {z:.1}), and characters do not get to {:.0} square metres past it{by}",
            l.metres
        )
    };
    let more = lost.len().checked_sub(SAID + 1).map(|n| format!("{} more ways are closed", n + 1));
    let ways = lost.iter().take(SAID).map(shut).chain(more);
    let crowd = crowd.map(|c| format!("its own ground no plainer, as that takes too long: {}", crowded(c)));
    own.into_iter().chain(crowd).chain(changed.into_iter().enumerate().filter_map(what)).chain(ways).map(line).collect()
}

/// The ground with the objects on it, the ground alone, where one who walks gets to on the first, and the floors they
/// start from. None when they are too large to be walked here, or nobody starts on them.
fn walked(all: &Shape, own: &Shape, starts: &[V3]) -> Option<(Ground, Ground, Walked, Vec<At>)> {
    let g = Ground::new(all)?.for_people();
    let starts: Vec<_> = starts.iter().filter_map(|p| g.under(*p)).map(|(at, _)| at).collect();
    let walked = g.walked(&starts)?;
    let own = Ground::new(own)?;
    (walked.count() > 0).then_some((g, own, walked, starts))
}

#[cfg(test)]
mod tests {
    use super::super::{GROUNDS, Material};
    use super::*;

    /// A sheet of `n` by `n` squares from a corner along two sides, facing `v` x `u`.
    fn sheet(at: V3, u: V3, v: V3, n: usize) -> Vec<Triangle> {
        let p = |i: usize, j: usize| -> V3 {
            core::array::from_fn(|k| at[k] + u[k] * i as f32 / n as f32 + v[k] * j as f32 / n as f32)
        };
        let squares = (0..n).flat_map(|i| (0..n).map(move |j| (i, j)));
        squares
            .flat_map(|(i, j)| [[p(i, j), p(i, j + 1), p(i + 1, j + 1)], [p(i, j), p(i + 1, j + 1), p(i + 1, j)]])
            .collect()
    }

    fn floor(x: f32, y: f32, z: f32, side: f32, n: usize) -> Vec<Triangle> {
        sheet([x, y, z], [side, 0.0, 0.0], [0.0, 0.0, side], n)
    }

    /// A floor of `n` by `n` tiles with a crack of 1 cm round each, which can be no plainer: `most` triangles, some twice.
    fn tiles(side: f32, n: usize, most: usize) -> Vec<Triangle> {
        let (wide, from) = (side / n as f32, -side / 2.0);
        let squares = (0..n).flat_map(|i| (0..n).map(move |j| (i as f32, j as f32)));
        let all: Vec<Triangle> =
            squares.flat_map(|(i, j)| floor(from + i * wide, 0.0, from + j * wide, wide - 0.01, 1)).collect();
        assert!(all.len() <= most);
        all.iter().copied().cycle().take(most).collect()
    }

    /// One side of a wall along x, 8 m long, from 0.3 to 2.4 m over its height: all of it is in one's way.
    fn wall(x: f32, y: f32, z: f32, n: usize) -> Vec<Triangle> {
        sheet([x, y + 0.3, z], [8.0, 0.0, 0.0], [0.0, 2.1, 0.0], n)
    }

    fn piece(id: &str) -> Piece {
        let (id, actor) = (id.to_owned(), "Land_A".to_owned());
        Piece { id, actor, at: [0.0; 3], rotate: [0.0; 3], scale: [1.0; 3], asked: false, walk: None }
    }

    /// A ground with objects on it, simplified for who starts near its middle: each object's triangles then, and what is said.
    fn simple(own: &[Triangle], objects: &[Vec<Triangle>]) -> (Vec<Vec<Triangle>>, Vec<String>) {
        told(own, objects, &vec![None; objects.len()])
    }

    /// The same with their author's word on each.
    fn told(own: &[Triangle], objects: &[Vec<Triangle>], words: &[Option<Word>]) -> (Vec<Vec<Triangle>>, Vec<String>) {
        from(own, objects, words, &[[0.0, 0.5, 0.0]])
    }

    /// The same for who starts at some places.
    fn from(
        own: &[Triangle],
        objects: &[Vec<Triangle>],
        words: &[Option<Word>],
        starts: &[V3],
    ) -> (Vec<Vec<Triangle>>, Vec<String>) {
        let mut shape = Shape { mesh: mesh_of(own), materials: vec![GROUNDS[0].1], water: Vec::new() };
        let (mut parts, mut pieces) = (Vec::new(), Vec::new());
        for (i, o) in objects.iter().enumerate() {
            let (m, from) = (mesh_of(o), shape.mesh.triangles.len());
            let k = shape.mesh.vertices.len() as u32;
            shape.mesh.vertices.extend(m.vertices);
            shape.mesh.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + k)));
            shape.mesh.materials.extend(m.materials);
            parts.push((i, from..shape.mesh.triangles.len()));
            pieces.push(Piece { walk: words[i], ..piece(&format!("P{i}")) });
        }
        let said = simplify(&mut shape, &parts, &pieces, starts);
        assert!(shape.mesh.triangles.len() <= WALK_TRIANGLES);
        assert_eq!(shape.mesh.triangles.len(), shape.mesh.materials.len());
        let all: Vec<Triangle> = (0..shape.mesh.triangles.len()).map(|k| shape.triangle(k)).collect();
        // (its own ground is as it was, or that is said)
        assert!(all.get(..own.len()) == Some(own) || said.iter().any(|s| s.ends_with("its own ground")), "{said:?}");
        // (the objects are apart: each one's are those in its box)
        let of = |o: &Vec<Triangle>| {
            let [lo, hi] = round(o);
            let inside = |p: &V3| (0..3).all(|k| (lo[k] - 0.01..=hi[k] + 0.01).contains(&p[k]));
            all.iter().filter(|t| t.iter().all(inside)).copied().collect()
        };
        (objects.iter().map(of).collect(), said)
    }

    #[test]
    fn what_fits_is_left_as_it_is() {
        let objects = [floor(2.0, 9.0, 2.0, 4.0, 8), wall(2.0, 0.0, -5.0, 8)];
        assert_eq!(simple(&floor(-20.0, 0.0, -20.0, 40.0, 4), &objects), (objects.to_vec(), Vec::new()));
    }

    /// Too many: a roof, what is flat on the ground and what is under it go, and that is enough for the wall to stay.
    #[test]
    fn what_nobody_comes_to_goes_first() {
        let objects = [
            floor(-9.0, 4.0, 2.0, 6.0, 50),
            floor(2.0, 0.1, 2.0, 6.0, 50),
            wall(-9.0, -4.0, -9.0, 50),
            wall(2.0, 0.0, -5.0, 50),
            // (a terrace, a step up)
            floor(2.0, 0.4, 10.0, 6.0, 10),
        ];
        let (now, said) = simple(&floor(-20.0, 0.0, -20.0, 40.0, 4), &objects);
        assert_eq!(now.iter().map(Vec::len).collect::<Vec<_>>(), [0, 0, 0, 5000, 200], "{said:?}");
        assert!(said.is_empty());
    }

    /// What is on a floor under another of the ground's (a cave under a hill) is no less in the way there.
    #[test]
    fn what_stands_in_a_cave_stays() {
        let mut own = floor(-20.0, 0.0, -20.0, 40.0, 4);
        own.extend(floor(-20.0, 8.0, -20.0, 40.0, 4));
        let (now, _) = simple(&own, &[wall(2.0, 0.0, -5.0, 50), floor(-9.0, 4.0, 2.0, 6.0, 80)]);
        assert_eq!([now[0].len(), now[1].len()], [5000, 0]);
    }

    /// A wall is in the way of who stands before it also where the ground behind it, in the same cell, is never come to.
    #[test]
    fn the_walls_of_a_closed_room_stay() {
        let (x, y, z, side) = (2.1, 0.3, 2.2, [6.0, 0.0, 0.0]);
        let (up, along) = ([0.0, 2.1, 0.0], [0.0, 0.0, 6.0]);
        let corners = [([x, y, z], side), ([x, y, z + 6.0], side), ([x, y, z], along), ([x + 6.0, y, z], along)];
        let room = corners.map(|(at, u)| sheet(at, u, up, 20)).concat();
        let roof = floor(-19.0, 6.0, -19.0, 12.0, 90);
        let (now, said) = simple(&floor(-20.0, 0.0, -20.0, 40.0, 4), &[room.clone(), roof]);
        assert_eq!((now[0].len(), now[1].len(), said.len()), (room.len(), 0, 0));
    }

    /// At the limit nothing is changed. One triangle past it, the object of the most triangles is, a step, and no other:
    /// not a small one, nor the ground.
    #[test]
    fn at_the_limit_the_largest_goes_first_and_no_further_than_it_takes() {
        let (large, small) = (wall(2.0, 0.0, -5.0, 40), wall(2.0, 0.0, 5.0, 20));
        let spare = WALK_TRIANGLES - large.len() - small.len();
        let objects = [small, large];
        assert_eq!(simple(&tiles(90.0, 20, spare), &objects), (objects.to_vec(), Vec::new()));
        let (now, said) = simple(&tiles(90.0, 20, spare + 1), &objects);
        assert_eq!(now[0], objects[0]);
        assert!(now[1].len() < objects[1].len() && stands(&now[1], &objects[1]), "{}", now[1].len());
        assert_eq!(said.len(), 1);
        assert!(said[0].ends_with("plainer, up to 5 cm off: P1"), "{said:?}");
    }

    /// The ground is made plainer before an object is: one of many small triangles leaves room for all there is on it.
    #[test]
    fn the_ground_is_made_plainer_first() {
        let (objects, n) = ([wall(2.0, 0.0, -5.0, 20)], WALK_TRIANGLES.isqrt());
        let (now, said) = simple(&floor(-20.0, 0.0, -20.0, 40.0, n), &objects);
        assert_eq!(now, objects);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].ends_with("plainer, up to 5 cm off: its own ground"), "{said:?}");
    }

    #[test]
    fn then_the_largest_are_made_plainer_and_stay_as_large() {
        let post = sheet([-6.0, 0.0, 6.0], [0.3, 0.0, 0.0], [0.0, 2.0, 0.0], 4);
        let objects = [wall(2.0, 0.0, -5.0, 90), wall(2.0, 0.0, 5.0, 90), post.clone()];
        let (now, said) = simple(&floor(-20.0, 0.0, -20.0, 40.0, 4), &objects);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].ends_with("up to 5 cm off: its own ground"), "{said:?}");
        assert!(said[1].ends_with("plainer, up to 5 cm off: P0, P1"), "{said:?}");
        assert_eq!(now[2], post, "a small one is not touched");
        assert!(now[0].len() < objects[0].len() / 2, "{}", now[0].len());
        assert!(now.iter().zip(&objects).all(|(now, whole)| stands(now, whole)));
    }

    /// All it may be is less than it is, a thin post is never lost, and its box is turned as the object is.
    #[test]
    fn an_objects_box_is_turned_as_it_is() {
        let p = Piece { at: [5.0, 0.0, 5.0], rotate: [0.0, std::f64::consts::FRAC_PI_4, 0.0], ..piece("Post") };
        let put = |t: Triangle| t.map(|v| p.put(v.map(f64::from)).map(|v| v as f32));
        let sides = [0.0, 0.2].map(|z| sheet([0.0, 0.0, z], [0.3, 0.0, 0.0], [0.0, 3.0, 0.0], 12));
        let whole: Vec<Triangle> = sides.into_iter().flatten().map(put).collect();
        let part = Part::new(0, whole.clone(), &p, None);
        assert!(part.makes.len() > 1);
        for m in &part.makes[1..] {
            assert!(stands(&m.now, &whole) && m.n < whole.len(), "{:?}", m.how);
        }
        let box_of = boxed(&whole, &p);
        assert_eq!(box_of.len(), BOXED);
        // (its corners are the post's own, and its faces face out)
        let near = |a: V3, b: V3| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
        for c in box_of.iter().flatten() {
            assert!(whole.iter().flatten().any(|w| near(*c, *w)), "{c:?}");
        }
        let middle = p.put([0.15, 1.5, 0.1]).map(|v| v as f32);
        for [a, b, c] in &box_of {
            let (u, v): (V3, V3) = (core::array::from_fn(|k| b[k] - a[k]), core::array::from_fn(|k| c[k] - a[k]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            assert!((0..3).map(|k| n[k] * (a[k] - middle[k])).sum::<f32>() > 0.0);
        }
    }

    /// More than there is room for however plain: as many as fit, and the others are named.
    #[test]
    fn what_does_not_fit_is_named() {
        // (a wall of two sides is four triangles at the least: room for one, and not for two)
        let own = tiles(90.0, 20, WALK_TRIANGLES - 6);
        let thick = |z: f32| [wall(2.0, 0.0, z, 6), wall(2.0, 0.0, z + 2.0, 6)].concat();
        let (now, said) = simple(&own, &[thick(-5.0), thick(5.0)]);
        assert_eq!([now[0].len(), now[1].len()], [4, 0], "{said:?}");
        assert!(said[0].contains("plainer") && said[0].ends_with(": P0"), "{said:?}");
        assert!(said[1].contains("not at all") && said[1].ends_with(": P1") && said.len() == 2, "{said:?}");
    }

    /// A sheet whose corners stand up to 12 cm off it, in waves: nothing of it is flat.
    fn rough(at: V3, u: V3, v: V3, n: usize) -> Vec<Triangle> {
        let wave = |p: V3| {
            let off = 0.12 * (p[0] * 3.1 + p[1] * 2.3).sin() * (p[2] * 2.9 + p[1]).cos();
            [p[0] + off, p[1], p[2] + off]
        };
        sheet(at, u, v, n).into_iter().map(|t| t.map(wave)).collect()
    }

    /// A house on a terrace 1.2 m high, its walls of two faces each, with a doorway 2 m wide towards a ramp; the ramp; and
    /// rocks beside them. Who starts before the ramp gets into the house up the ramp and through the doorway, and no other way.
    fn village() -> Vec<Vec<Triangle>> {
        let (top, up) = (1.2, [0.0, 3.0, 0.0]);
        let mut house = floor(2.0, top, -5.0, 10.0, 8);
        house.extend([2.0, 12.0].iter().flat_map(|x| sheet([*x, 0.0, -5.0], [0.0, 0.0, 10.0], [0.0, top, 0.0], 6)));
        house.extend([-5.0, 5.0].iter().flat_map(|z| sheet([2.0, 0.0, *z], [10.0, 0.0, 0.0], [0.0, top, 0.0], 6)));
        for thick in [0.0, 0.3] {
            let (x, z, far) = (4.0 + thick, 4.0 - thick, 11.0 - thick);
            for side in [-z, z] {
                house.extend(rough([x, top, side], [far - x, 0.0, 0.0], up, 26));
            }
            house.extend(rough([far, top, -z], [0.0, 0.0, 2.0 * z], up, 26));
            house.extend([-z, 1.0].iter().flat_map(|from| rough([x, top, *from], [0.0, 0.0, z - 1.0], up, 26)));
            house.extend(rough([x, top + 2.2, -1.0], [0.0, 0.0, 2.0], [0.0, 0.8, 0.0], 6));
        }
        let ramp = sheet([-2.0, 0.0, -1.0], [4.0, top, 0.0], [0.0, 0.0, 2.0], 10);
        let rock = |x: f32, z: f32| {
            let n = 24;
            let p = |i: usize, j: usize| -> V3 {
                let (a, b) =
                    (i as f32 / n as f32 * std::f32::consts::PI, (j % n) as f32 / n as f32 * std::f32::consts::TAU);
                let r = 1.5 + 0.2 * (4.0 * a).sin() * (5.0 * b).cos();
                [x + r * a.sin() * b.cos(), r * a.cos(), z + r * a.sin() * b.sin()]
            };
            let squares = (0..n).flat_map(|i| (0..n).map(move |j| (i, j)));
            let all = squares
                .flat_map(|(i, j)| [[p(i, j), p(i, j + 1), p(i + 1, j + 1)], [p(i, j), p(i + 1, j + 1), p(i + 1, j)]]);
            all.filter(|t| has_area(*t)).collect()
        };
        vec![house, ramp, rock(-8.0, 9.0), rock(0.0, 10.0), rock(9.0, 9.5), rock(-8.0, -9.0), rock(6.0, -10.0)]
    }

    /// Whether who starts before the ramp gets into the house on a mesh.
    fn gets_in(of: &[Vec<Triangle>], own: &[Triangle]) -> bool {
        let mesh = mesh_of(&[own.to_vec(), of.concat()].concat());
        let g = Ground::new(&Shape { mesh, materials: vec![GROUNDS[0].1], water: Vec::new() }).unwrap().for_people();
        let on = |p: V3| g.under(p).unwrap().0;
        let inside = g.under([8.25, 1.3, 0.25]).filter(|(at, _)| (g.place(*at)[1] - 1.2).abs() < 0.4);
        let walked = g.walked(&[on([-10.0, 0.5, 0.0])]).unwrap();
        inside.is_some_and(|(at, _)| walked.has(at))
    }

    /// Far too many triangles, and the doorway and the ramp are still there when they are few enough.
    #[test]
    fn a_house_keeps_its_way_in() {
        let (own, all) = (floor(-20.0, 0.0, -20.0, 40.0, 4), village());
        // (the house by itself is too much)
        assert!(all[0].len() > WALK_TRIANGLES && all.iter().map(Vec::len).sum::<usize>() > 2 * WALK_TRIANGLES);
        assert!(gets_in(&all, &own));
        // (what it must not become)
        let mut shut = all.clone();
        shut[0] = boxed(&all[0], &piece("House"));
        assert!(!gets_in(&shut, &own), "its box closes it");
        shut[0].clone_from(&all[0]);
        shut[1].clear();
        assert!(!gets_in(&shut, &own), "and there is no way but the ramp");
        let (now, said) = simple(&own, &all);
        assert!(gets_in(&now, &own), "{said:?}");
        assert!(!said.iter().any(|s| s.contains("a way is closed")), "{said:?}");
        assert!(now.iter().all(|o| !o.is_empty()), "{said:?}");
        assert_eq!(simple(&own, &all), (now, said), "and it is always the same");
    }

    /// There is no room for the house but as a box: what that closes is said, with where and by what. Kept whole by its author
    /// it is the last to change.
    #[test]
    fn a_way_that_closes_is_said() {
        let own = tiles(90.0, 20, WALK_TRIANGLES - 15);
        let all = &village()[..2];
        let (_, said) = simple(&own, all);
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said[1].contains("as the box round each") && said[1].ends_with(": P0"), "{said:?}");
        let shut = said.last().unwrap();
        let at = shut.split_once("a way is closed at (").and_then(|(_, r)| r.split_once(')')).map(|(at, _)| at);
        let at: Vec<f32> = at.unwrap_or_else(|| panic!("{said:?}")).split(", ").map(|v| v.parse().unwrap()).collect();
        assert!((2.0..12.0).contains(&at[0]) && (1.0..1.5).contains(&at[1]) && at[2].abs() < 5.0, "{said:?}");
        assert!(shut.contains("past it, by: P0. "), "{shut}");
    }

    /// The same house in two objects, its floor and the walls on it, as the game's are: a box round the walls fills no place
    /// and takes no floor, and nobody gets through it all the same. It is taken only when nothing else fits, and then said.
    #[test]
    fn a_thin_wall_across_a_doorway_closes_it() {
        let (own, mut all) = (floor(-20.0, 0.0, -20.0, 40.0, 4), village());
        let walls = all[0].split_off(8 * 8 * 2 + 4 * 6 * 6 * 2);
        all.insert(1, walls);
        assert!(gets_in(&all, &own));
        let mut shut = all.clone();
        shut[1] = boxed(&all[1], &piece("Walls"));
        assert!(!gets_in(&shut, &own), "its box closes it");
        // (also with somebody who lives in it: the door is as much one to who starts behind it)
        let (out, home) = ([0.0, 0.5, 0.0], [8.25, 1.3, 0.25]);
        for starts in [&[out][..], &[out, home], &[home, out]] {
            let (now, said) = from(&own, &all, &[None; 8], starts);
            assert!(gets_in(&now, &own) && !said.iter().any(|s| s.contains("a way is closed")), "{said:?}");
            let (now, said) = from(&tiles(90.0, 20, WALK_TRIANGLES - 26), &all[..3], &[None; 3], starts);
            assert!(!gets_in(&now, &own));
            assert!(said.iter().any(|s| s.contains("as the box round each") && s.ends_with("P1")), "{said:?}");
            let line = said.iter().find(|s| s.contains("a way is closed")).unwrap_or_else(|| panic!("{said:?}"));
            assert!(line.contains("past it, by: P1. "), "{line}");
        }
    }

    /// A change that closes a way comes after all that do not, whatever it saves; also where a smaller one is closed already.
    #[test]
    fn a_way_closes_last() {
        let change = |closes, costs, saves| Change { kept: false, closes, costs, saves, off: 0.1, of: 100, to: 1 };
        let (corner, door) = (change(false, 7, 1), change(true, 20, 500));
        assert_eq!(corner.order(&door), Ordering::Less);
        assert_eq!(Change { kept: true, ..corner }.order(&door), Ordering::Greater, "an author's word is more");
        // (taken back: the way first, then the most places)
        assert_eq!(corner.back(&door), Ordering::Less);
        assert_eq!(change(true, 30, 400).back(&door), Ordering::Greater);
    }

    /// What [`pick`] is, with every object looked at each time.
    fn pick_plainly(parts: &[Part], room: usize) -> Vec<usize> {
        let mut at = vec![0; parts.len()];
        let mut next: Vec<Option<Change>> = parts.iter().map(|p| p.change(0)).collect();
        let mut all: usize = parts.iter().map(|p| p.makes[0].n).sum();
        while all > room {
            let changes = next.iter().enumerate().filter_map(|(i, c)| Some((i, c.as_ref()?)));
            let Some((i, c)) = changes.min_by(|a, b| a.1.order(b.1)) else { break };
            all -= c.saves as usize;
            at[i] = c.to;
            next[i] = parts[i].change(at[i]);
        }
        // (the last changes saved more than it took)
        while let Some(spare) = room.checked_sub(all)
            && let backs = parts.iter().zip(&at).enumerate().filter_map(|(i, (p, k))| Some((i, p.back(*k, spare)?)))
            && let Some((i, (from, c))) = backs.max_by(|a, b| a.1.1.back(&b.1.1))
        {
            all += c.saves as usize;
            at[i] = from;
        }
        at
    }

    /// The objects are chosen from a queue as they are when all of them are looked at each time, alike ones too.
    #[test]
    fn the_queue_takes_what_looking_at_all_takes() {
        // (numbers of no order, the same each time)
        let mut seed = 7u32;
        let mut number = |below: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize % below
        };
        for round in 0..60 {
            let part = |piece: usize| {
                let mut n = 13 + number(60);
                let mut makes = vec![Make { how: How::Whole, now: Vec::new(), n, harm: Harm::default() }];
                while n > 4 && makes.len() < 7 {
                    n -= 1 + number(n / 2);
                    let how = How::Plain(PLAIN[number(4)]);
                    makes.push(Make { how, now: Vec::new(), n, harm: Harm::of(number(6), 20 * number(4)) });
                }
                Part { piece, makes, kept: number(9) == 0 }
            };
            let parts: Vec<Part> = (0..40).map(part).collect();
            let all: usize = parts.iter().map(|p| p.makes[0].n).sum();
            for room in [0, all / 8, all / 4, all / 3, all / 2, all * 3 / 4, all - 1, all] {
                assert_eq!(pick(&parts, room), pick_plainly(&parts, room), "{round}: {room} of {all}");
            }
        }
    }

    /// An author's word: one is as it was and the other is not there, whichever the largest is.
    #[test]
    fn an_author_keeps_one_whole_and_leaves_one_out() {
        let own = floor(-20.0, 0.0, -20.0, 40.0, 4);
        let objects = [wall(2.0, 0.0, -5.0, 60), wall(2.0, 0.0, 5.0, 40), wall(-12.0, 0.0, 5.0, 10)];
        let words = [Some(Word::Whole), None, Some(Word::None)];
        let (now, said) = told(&own, &objects, &words);
        assert_eq!(now[0], objects[0]);
        assert!(now[1].len() < objects[1].len() && now[2].is_empty(), "{said:?}");
        assert!(said.iter().any(|s| s.ends_with(": P1")) && !said.iter().any(|s| s.contains("P0")), "{said:?}");
        // (also where all of them fit)
        let (now, said) = told(&own, &objects[2..], &words[2..]);
        assert!(now[0].is_empty() && said.is_empty(), "{said:?}");
    }

    /// What stops only the camera (a tree's leaves) is in nobody's way.
    #[test]
    fn leaves_are_left_out() {
        let leaves = Material { filter: [1 << 21, 0, 0, 0], ..GROUNDS[0].1 };
        let own = floor(-5.0, 0.0, -5.0, 10.0, 1);
        let mut s = Shape { mesh: mesh_of(&own), materials: vec![GROUNDS[0].1, leaves], water: Vec::new() };
        s.mesh.triangles.push([0, 1, 2]);
        s.mesh.materials.push(1);
        assert_eq!(simplify(&mut s, &[(0, 2..3)], &[piece("Tree")], &[]), Vec::<String>::new());
        assert_eq!(s.mesh.triangles.len(), 2);
    }
}
