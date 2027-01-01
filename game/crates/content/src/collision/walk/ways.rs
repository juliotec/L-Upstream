//! What an object made plainer does to those who walk in a map: the places it takes from them, and the places they no longer
//! get to past it ([`super::super::walkable`] chooses by it). An estimate by the same cells as the walk.

use std::cell::Cell as Left;
use std::collections::{BTreeMap, BTreeSet};

use super::{At, Cell, FLOOR, Ground, HUG, STEP, Walked, dot, height, meets, normal, over};
use crate::collision::V3;

/// How high over one's floor what stops one is at least, and at most.
const KNEE: f32 = STEP;
const BROW: f32 = 1.5;
/// How far a floor of an object may be from where it was for who stands there.
const FOOT: f32 = 0.2;
/// Squares a side a place is looked at by.
const PARTS: i32 = 4;
/// How many places nobody gets to at least for it to be a way that closes, and no corner of one: two square metres.
const WAY: usize = 8;
/// How far about what closes a way round it is looked for first, in cells.
const ROUND: i32 = 24;
/// Floors gone over to see what is cut off, at most, for a map: what would take more counts as a way that closes.
const LOOKS: usize = 32 << 20;
/// What one of those counts as, in places.
const UNKNOWN: usize = 1 << 24;

/// How high over the floors a step is looked at for what is across it: a wall is thin, and fills no place.
const ACROSS: [f32; 3] = [KNEE + 0.05, 1.0, BROW - 0.05];
/// The cells beside one.
const BESIDE: [Cell; 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

type Triangle = [V3; 3];
/// A step from a place to one beside it, whichever way: the first of the two in the ground's list, then the other.
type Step = (At, At);

fn step(a: At, b: At) -> Step {
    (a.min(b), a.max(b))
}

/// What an object is in the way of: of each place people come to, the squares it stands in, a bit each.
#[derive(Debug, Default)]
pub struct Taken {
    of: BTreeMap<At, u16>,
    /// The places that are on the object itself, and how far each is from it.
    on: BTreeMap<At, f32>,
    /// The steps it is across.
    across: BTreeSet<Step>,
}

/// What a plainer make of an object does.
#[derive(Debug, Default, Clone)]
pub struct Harm {
    /// The places it stands in that were free.
    pub closed: BTreeSet<At>,
    /// The places that are on the other side of those, apart from most of the map.
    pub cut: BTreeSet<At>,
    /// The steps it is across that were free.
    across: BTreeSet<Step>,
    /// Those of them that were on it, and have no floor any more.
    gone: BTreeSet<At>,
    /// How many places are on it that are no more where they were: who stands there floats, or sinks in.
    moved: usize,
    /// Too much to look at: it counts as a way that closes.
    unknown: bool,
}

impl Harm {
    /// One of so many places moved and so many gone, for a test.
    #[cfg(test)]
    pub fn of(moved: usize, gone: usize) -> Harm {
        Harm { moved, gone: (0..gone).collect(), ..Harm::default() }
    }

    /// How many places are lost. What was too much to look at: more than any other.
    #[must_use]
    pub fn places(&self) -> usize {
        if self.unknown { UNKNOWN } else { self.closed.len() + self.cut.len() + self.moved }
    }

    /// Whether a way closes by it, and not only a corner.
    #[must_use]
    pub fn closes(&self) -> bool {
        self.behind() >= WAY
    }

    /// Whether a way closes by it, and more is behind than by another.
    #[must_use]
    pub fn closes_more(&self, than: &Harm) -> bool {
        self.closes() && self.behind() > than.behind()
    }

    /// How many places are past what it closes.
    fn behind(&self) -> usize {
        if self.unknown { UNKNOWN } else { self.cut.len() + self.gone.len() }
    }
}

/// A way that is closed.
#[derive(Debug, PartialEq)]
pub struct Lost {
    /// A place just past where it closes.
    pub at: V3,
    /// How many square metres are past it, apart from most of the map.
    pub metres: f32,
    /// What closes it, by its place in what was asked of.
    pub by: Vec<usize>,
}

/// A map people walk in, for what its objects do to them.
pub struct Ways<'g> {
    ground: &'g Ground,
    /// The ground without the objects.
    own: &'g Ground,
    walked: &'g Walked,
    /// Of each floor, which of the cells beside it one steps to from it and back, a bit each.
    open: Vec<u8>,
    /// Of each floor somebody gets to step by step, which part of the map it is in: one gets from any place of a part to any.
    part: Vec<u32>,
    looks: Left<usize>,
}

/// In no part.
const NONE: u32 = u32::MAX;

impl<'g> Ways<'g> {
    /// The ground with the objects on it, the ground alone, and where those who start at `starts` get to on the first.
    #[must_use]
    pub fn new(ground: &'g Ground, own: &'g Ground, walked: &'g Walked, starts: &[At]) -> Ways<'g> {
        let n = ground.floors.len();
        let mut w = Ways { ground, own, walked, open: Vec::new(), part: vec![NONE; n], looks: Left::new(LOOKS) };
        w.open = (0..n).map(|at| if walked.has(at) { w.opens(at) } else { 0 }).collect();
        let starts = starts.iter().copied().filter(|at| walked.has(*at));
        w.part = w.parts(starts, &Harm::default(), None).unwrap_or_else(|| vec![NONE; n]);
        w
    }

    /// What triangles of an object are in the way of, and which places are on them.
    #[must_use]
    pub fn taken(&self, of: &[Triangle]) -> Taken {
        let g = self.ground;
        let side = g.cell / PARTS as f32;
        let mut out = Taken::default();
        for t in of {
            let n = normal(t);
            let up = n[1] / dot(n, n).sqrt().max(1e-12);
            let y = t.map(|p| p[1]);
            let (low, high) = (y.into_iter().fold(f32::MAX, f32::min), y.into_iter().fold(f32::MIN, f32::max));
            let plane = |x: f32, z: f32| t[0][1] - (n[0] * (x - t[0][0]) + n[2] * (z - t[0][2])) / n[1];
            let ((x0, z0), (x1, z1)) = g.span(t);
            for c in (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| (x, z))) {
                let (start, floors) = g.floors_of(c);
                let here = || floors.iter().enumerate().map(|(k, f)| (start + k, f.1)).filter(|f| self.walked.has(f.0));
                if up >= FLOOR
                    && let Some(y) = height(t, g.middle(c.0), g.middle(c.1))
                {
                    for (at, h) in here().filter(|(_, h)| (h - y).abs() <= STEP) {
                        let off = out.on.entry(at).or_insert(f32::MAX);
                        *off = off.min((h - y).abs());
                    }
                }
                if !here().any(|(_, h)| high > h + KNEE && low < h + BROW) {
                    continue;
                }
                // (the steps from here to the cells beside: what is across one is over one of its two cells)
                for (at, h) in here() {
                    for d in BESIDE {
                        let next = (c.0 + d.0, c.1 + d.1);
                        let Some((b, to)) = self.step_to(h, next) else { continue };
                        let up = |c: Cell, y: f32| [g.middle(c.0), y, g.middle(c.1)];
                        if ACROSS.iter().any(|k| meets(t, up(c, h + k), up(next, to + k))) {
                            out.across.insert(step(at, b));
                        }
                    }
                }
                for k in 0..PARTS * PARTS {
                    let at = |c: i32, k: i32| (c as f32 + (k as f32 + 0.5) / PARTS as f32) * g.cell;
                    let (x, z) = (at(c.0, k / PARTS), at(c.1, k % PARTS));
                    if !over(t, x, z, side / 2.0) {
                        continue;
                    }
                    // (as high as it is there. One that is upright: all of it)
                    let (a, b) = if up.abs() < 0.05 {
                        (low, high)
                    } else {
                        let (y, more) = (plane(x, z), side / 2.0 * (n[0].abs() + n[2].abs()) / n[1].abs());
                        ((y - more).max(low), (y + more).min(high))
                    };
                    for (at, h) in here() {
                        if b > h + KNEE && a < h + BROW {
                            *out.of.entry(at).or_default() |= 1 << k;
                        }
                    }
                }
            }
        }
        out
    }

    /// What is lost when an object that took `was` takes `now`.
    #[must_use]
    pub fn harm(&self, was: &Taken, now: &Taken) -> Harm {
        // (a place is closed when more than half of what was free of it is not)
        let less = |(at, bits): (&At, &u16)| {
            let free = !was.of.get(at).copied().unwrap_or(0);
            ((free & !bits).count_ones() * 2 < free.count_ones()).then_some(*at)
        };
        let mut closed: BTreeSet<At> = now.of.iter().filter_map(less).collect();
        // (and one on the object, where the ground has none of its own, when nothing is under it any more)
        let (mut gone, mut moved) = (BTreeSet::new(), 0);
        for (at, _) in was.on.iter().filter(|(at, off)| **off <= FOOT && !self.on_ground(**at)) {
            match now.on.get(at) {
                None => _ = gone.insert(*at),
                Some(off) => moved += usize::from(*off > FOOT),
            }
        }
        closed.extend(&gone);
        let across = now.across.difference(&was.across).copied().collect();
        Harm { moved, gone, ..self.past(closed, across) }
    }

    /// What is lost when places are closed, and steps.
    fn past(&self, closed: BTreeSet<At>, across: BTreeSet<Step>) -> Harm {
        let shut = Harm { closed, across, ..Harm::default() };
        let is = |at: &At| self.part[*at] != NONE && !shut.closed.contains(at);
        let ends = shut.across.iter().flat_map(|s| [s.0, s.1]);
        let ring: BTreeSet<At> =
            shut.closed.iter().flat_map(|at| self.beside(*at)).chain(ends).filter(|at| is(at)).collect();
        let Some(first) = ring.first() else { return shut };
        // (most often one just goes round it: seen from near, and the whole map is not gone over)
        if let Some(near) = self.parts([*first].into_iter(), &shut, Some(self.box_of(&ring)))
            && ring.iter().all(|at| near[*at] != NONE)
        {
            return shut;
        }
        let here = (0..self.part.len()).filter(is);
        let Some(now) = self.parts(here.clone(), &shut, None) else { return Harm { unknown: true, ..shut } };
        // (a part that is two now: the larger one is where people are, and what is lost is the other. Where they start
        // says nothing: one who starts in a house whose door is gone is shut in)
        let mut sizes: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for at in here.clone() {
            *sizes.entry((self.part[at], now[at])).or_default() += 1;
        }
        let mut stays: BTreeMap<u32, (usize, u32)> = BTreeMap::new();
        for ((was, is), n) in sizes {
            let most = stays.entry(was).or_insert((n, is));
            if n > most.0 {
                *most = (n, is);
            }
        }
        let cut = here.filter(|at| stays.get(&self.part[*at]).is_some_and(|s| s.1 != now[*at])).collect();
        Harm { cut, ..shut }
    }

    /// What is lost by several objects together: how many places, and the ways that close, the most behind them first.
    #[must_use]
    pub fn together(&self, all: &[&Harm]) -> (usize, Vec<Lost>) {
        // (looked at whatever was before it: it goes over the map once)
        self.looks.set(LOOKS);
        let closed = all.iter().flat_map(|h| &h.closed).copied().collect();
        let harm = self.past(closed, all.iter().flat_map(|h| &h.across).copied().collect());
        let places = harm.places() + all.iter().map(|h| h.moved).sum::<usize>();
        // (the floor of a house that is its box is lost with the way in)
        let (mut left, mut out) = (harm.cut.clone(), Vec::new());
        left.extend(all.iter().flat_map(|h| &h.gone));
        while let Some(first) = left.pop_first() {
            let (mut todo, mut lost) = (vec![first], BTreeSet::from([first]));
            while let Some(here) = todo.pop() {
                for b in self.beside(here).filter(|b| left.remove(b)) {
                    lost.insert(b);
                    todo.push(b);
                }
            }
            if lost.len() < WAY {
                continue;
            }
            // (where one went in: from a place that is closed, or over a step that is)
            let (mut edge, mut steps, mut at) = (BTreeSet::new(), BTreeSet::new(), None);
            for here in &lost {
                for b in self.beside(*here).filter(|b| !lost.contains(b)) {
                    let over = harm.across.contains(&step(*here, b));
                    if over {
                        steps.insert(step(*here, b));
                    } else if harm.closed.contains(&b) {
                        edge.insert(b);
                    } else {
                        continue;
                    }
                    at.get_or_insert(*here);
                }
            }
            let shuts =
                |h: &Harm| !h.closed.is_disjoint(&edge) || !h.across.is_disjoint(&steps) || !h.gone.is_disjoint(&lost);
            let by = (0..all.len()).filter(|i| shuts(all[*i])).collect();
            let metres = lost.len() as f32 * self.ground.cell * self.ground.cell;
            out.push(Lost { at: self.ground.place(at.unwrap_or(first)), metres, by });
        }
        out.sort_by(|a, b| b.metres.total_cmp(&a.metres));
        (places, out)
    }

    fn on_ground(&self, at: At) -> bool {
        let (c, h) = self.ground.floors[at];
        let c = self.own.of(self.ground.middle(c.0), self.ground.middle(c.1));
        self.own.floors_of(c).1.iter().any(|f| (f.1 - h).abs() <= HUG)
    }

    /// The box about places, with room to go round them.
    fn box_of(&self, of: &BTreeSet<At>) -> (Cell, Cell) {
        let cells = || of.iter().map(|at| self.ground.floors[*at].0);
        let all = |f: fn(i32, i32) -> i32, from: i32| cells().fold((from, from), |b, c| (f(b.0, c.0), f(b.1, c.1)));
        let (lo, hi) = (all(i32::min, i32::MAX), all(i32::max, i32::MIN));
        ((lo.0 - ROUND, lo.1 - ROUND), (hi.0 + ROUND, hi.1 + ROUND))
    }

    /// The floor one steps on from a height to a cell beside: the highest that is no more than a step up. One further down is
    /// none: characters do not jump, and there is no way back.
    fn step_to(&self, h: f32, next: Cell) -> Option<(At, f32)> {
        let (start, floors) = self.ground.floors_of(next);
        let k = floors.partition_point(|f| f.1 <= h + STEP).checked_sub(1)?;
        (floors[k].1 >= h - STEP && self.walked.has(start + k)).then(|| (start + k, floors[k].1))
    }

    /// Which of the cells beside a floor one steps to from it and back, with no wall between either way.
    fn opens(&self, at: At) -> u8 {
        let (cell, h) = self.ground.floors[at];
        let here = self.ground.walls_of(cell);
        let to = |(x, z): &Cell| {
            let next = (cell.0 + x, cell.1 + z);
            self.step_to(h, next).is_some_and(|(_, y)| {
                let there = self.ground.walls_of(next);
                self.step_to(y, cell).is_some_and(|back| back.0 == at)
                    && !self.ground.barred(here, there, h)
                    && !self.ground.barred(there, here, y)
            })
        };
        BESIDE.iter().enumerate().fold(0, |bits, (k, d)| bits | u8::from(to(d)) << k)
    }

    /// The floors a step from one, with no wall between.
    fn beside(&self, at: At) -> impl Iterator<Item = At> + '_ {
        let (cell, h) = self.ground.floors[at];
        let open = BESIDE.iter().enumerate().filter(move |(k, _)| self.open[at] >> k & 1 == 1);
        open.filter_map(move |(_, d)| self.step_to(h, (cell.0 + d.0, cell.1 + d.1)).map(|to| to.0))
    }

    /// The parts of the map that hold these places, a number each: one gets from any place of one to any other, not through
    /// what is closed and not out of a box. None when it takes too long.
    fn parts(&self, of: impl Iterator<Item = At>, shut: &Harm, within: Option<(Cell, Cell)>) -> Option<Vec<u32>> {
        let mut part = vec![NONE; self.ground.floors.len()];
        let inside = |at: At| {
            let c = self.ground.floors[at].0;
            within.is_none_or(|(lo, hi)| c.0 >= lo.0 && c.0 <= hi.0 && c.1 >= lo.1 && c.1 <= hi.1)
        };
        let (mut todo, mut looks) = (Vec::new(), self.looks.get());
        for first in of {
            if part[first] != NONE || shut.closed.contains(&first) {
                continue;
            }
            part[first] = first as u32;
            todo.push(first);
            while let Some(at) = todo.pop() {
                looks = looks.checked_sub(1).or_else(|| {
                    self.looks.set(0);
                    None
                })?;
                for b in self.beside(at) {
                    if part[b] == NONE && inside(b) && !shut.closed.contains(&b) && !shut.across.contains(&step(at, b))
                    {
                        part[b] = first as u32;
                        todo.push(b);
                    }
                }
            }
        }
        self.looks.set(looks);
        Some(part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A corner is no way; and where a small one is closed, a larger one is not free.
    #[test]
    fn a_larger_way_is_one_that_closes() {
        let harm = |cut: usize| Harm { cut: (0..cut).collect(), ..Harm::default() };
        assert!(harm(WAY).closes_more(&harm(0)) && harm(200).closes_more(&harm(WAY)));
        assert!(!harm(WAY - 1).closes_more(&harm(0)) && !harm(WAY).closes_more(&harm(WAY)));
        assert!(!harm(WAY).closes_more(&harm(200)));
    }
}
