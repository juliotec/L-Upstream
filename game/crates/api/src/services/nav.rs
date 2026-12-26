//! `longshot/nav`: the game's navmesh, queried by its navmesh manager's update (game_core::nav).
//!
//! A query (a closest point, a path) is asked into game-core's slots and settled at a later frame's navmesh update
//! with its point or its path (or null: none within the radius, no way, no navmesh now, or not made in time: see
//! [`NAV_FRAMES`]). With nothing asked, a frame costs a load.

use game_sites::MainThread;

use crate::bindings::{NavApi, NavOptions, Vec3, resolve};
use crate::call::{CallCx, ModId, Promise};
use crate::error::{ApiError, ApiResult};
use crate::value::Json;

use super::Services;

/// Queries a mod may ask in one frame.
pub const NAV_A_FRAME: usize = 64;
/// Paths a mod may ask in one frame, of those: as many as one update makes at most.
pub const PATHS_A_FRAME: usize = 4;
/// Paths a mod may have waiting: long ones are made one an update, so more would wait ever longer.
pub const PATHS_WAITING: usize = 8;
/// Frames a query waits for an update before it settles null. A path's start again each time one is answered, any mod's:
/// while the updates go on it waits its turn behind the others, and a pause or a load still ends it.
pub const NAV_FRAMES: i64 = 4;
/// How far a query looks when its options say nothing, in metres.
pub const RADIUS_DEFAULT: f64 = 2.0;
/// How far a query may look, at most, in metres.
pub const RADIUS_MAX: f64 = 50.0;

struct Query {
    owner: ModId,
    promise: Promise,
    slot: usize,
    frame: i64,
    /// The position asked about, for the answer's distance.
    position: [f32; 3],
    /// A path's (its Promise settles as `nav.path`'s), else a closest point's.
    path: bool,
}

/// The navmesh service's state.
#[derive(Default)]
pub(crate) struct NavService {
    queries: Vec<Query>,
    /// The frame the last path was answered in.
    path_answered: i64,
}

impl NavService {
    /// Whether the query, not made yet, has waited its [`NAV_FRAMES`] at `frame`.
    fn late(&self, q: &Query, frame: i64) -> bool {
        let since = if q.path { q.frame.max(self.path_answered) } else { q.frame };
        frame - since >= NAV_FRAMES
    }

    /// Why the mod may not ask one more query (a path, with `path`) in this frame, if it may not.
    fn over(&self, id: &ModId, frame: i64, path: bool) -> Option<String> {
        let mine = || self.queries.iter().filter(|q| &q.owner == id && q.frame == frame);
        let (all, paths) = (mine().count(), mine().filter(|q| q.path).count());
        if path && paths >= PATHS_A_FRAME {
            return Some(format!("{paths} paths asked in one frame already: at most {PATHS_A_FRAME} a frame a mod"));
        }
        let waiting = self.queries.iter().filter(|q| q.path && &q.owner == id).count();
        if path && waiting >= PATHS_WAITING {
            return Some(format!("{waiting} paths wait for their answer already: at most {PATHS_WAITING} a mod"));
        }
        (all >= NAV_A_FRAME)
            .then(|| format!("{all} navmesh queries in one frame already: at most {NAV_A_FRAME} a frame a mod"))
    }

    fn gone(&mut self, id: &ModId, mut cancel: impl FnMut(usize), idle: impl FnOnce()) {
        self.queries.retain(|q| {
            if &q.owner == id {
                cancel(q.slot);
                false
            } else {
                true
            }
        });
        if self.queries.is_empty() {
            idle();
        }
    }
}

/// A point as a NavPoint: the point and its distance from the position asked about; null when it is no number.
fn point_json(point: [f32; 3], from: [f32; 3]) -> Json {
    if !point.iter().all(|v| v.is_finite()) {
        return Json::null();
    }
    let d: [f32; 3] = core::array::from_fn(|k| point[k] - from[k]);
    let distance = f64::from(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let v = serde_json::json!({
        "position": { "x": point[0], "y": point[1], "z": point[2] },
        "distance": distance,
    });
    Json::from_value(&v).unwrap_or_else(|_| Json::null())
}

/// A path as a NavPath: its points, its length along them and whether it is complete; null without a point.
fn path_json(points: &[[f32; 3]], complete: bool) -> Json {
    if points.is_empty() || !points.iter().flatten().all(|v| v.is_finite()) {
        return Json::null();
    }
    let length: f64 = points
        .windows(2)
        .map(|w| {
            let d: [f64; 3] = core::array::from_fn(|k| f64::from(w[1][k]) - f64::from(w[0][k]));
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        })
        .sum();
    let points: Vec<_> = points.iter().map(|p| serde_json::json!({ "x": p[0], "y": p[1], "z": p[2] })).collect();
    let v = serde_json::json!({ "points": points, "length": length, "complete": complete });
    Json::from_value(&v).unwrap_or_else(|_| Json::null())
}

/// A position asked about as three finite numbers.
fn position_of(p: &Vec3, what: &str) -> ApiResult<[f32; 3]> {
    let p = [p.x as f32, p.y as f32, p.z as f32];
    if !p.iter().all(|v| v.is_finite()) {
        return Err(ApiError::argument(format!("a navmesh query's {what} is three numbers")));
    }
    Ok(p)
}

/// A query's radius: the options', more than 0 and at most [`RADIUS_MAX`]; [`RADIUS_DEFAULT`] when left out.
fn radius_of(options: &NavOptions) -> ApiResult<f32> {
    let r = options.radius.unwrap_or(RADIUS_DEFAULT);
    let converted = r as f32;
    if !(r > 0.0 && r <= RADIUS_MAX && converted.is_finite() && converted > 0.0) {
        return Err(ApiError::argument(format!(
            "a navmesh query's radius is more than 0 and at most {RADIUS_MAX} m, not {r}"
        )));
    }
    Ok(converted)
}

impl Services {
    /// The navmesh's frame (after `update`, before the Promises settle): the queries answered or given up.
    pub(crate) fn nav_step(&mut self, main: &MainThread) {
        let running = !self.running.get_mut().is_empty();
        let frame = self.frame_no();
        let n = self.nav.get_mut();
        if n.queries.is_empty() {
            return;
        }
        let settle = |q: Query, v: Json| {
            if q.path { resolve::nav_path(q.promise, v) } else { resolve::nav_closest(q.promise, v) }
        };
        let mut waiting = Vec::new();
        for q in std::mem::take(&mut n.queries) {
            let answer = game_core::nav::take(main, q.slot);
            if q.path && answer.is_some() {
                n.path_answered = frame;
            }
            match answer {
                Some(game_core::nav::Answer::Point(p)) if !q.path => {
                    let v = point_json(p, q.position);
                    settle(q, v);
                }
                Some(game_core::nav::Answer::Path { points, complete }) if q.path => {
                    settle(q, path_json(&points, complete))
                }
                Some(_) => settle(q, Json::null()),
                None => waiting.push(q),
            }
        }
        // (once every answer is in: a path answered this frame gives the others their time again)
        for q in waiting {
            if !running || n.late(&q, frame) {
                game_core::nav::cancel(main, q.slot);
                settle(q, Json::null());
            } else {
                n.queries.push(q);
            }
        }
        if n.queries.is_empty() {
            game_core::nav::idle(main);
        }
    }

    /// A stopped mod's queries let go.
    pub(crate) fn nav_gone(&self, main: &MainThread, id: &ModId) {
        self.nav.borrow_mut().gone(id, |slot| game_core::nav::cancel(main, slot), || game_core::nav::idle(main));
    }
}

impl NavApi for Services {
    fn closest(&self, cx: &mut CallCx<'_>, position: &Vec3, options: &NavOptions, promise: Promise) -> ApiResult<()> {
        let radius = radius_of(options)?;
        let p = position_of(position, "position")?;
        self.nav_ask(cx, game_core::nav::Ask { position: p, radius, to: None }, promise)
    }

    fn path(
        &self,
        cx: &mut CallCx<'_>,
        from: &Vec3,
        to: &Vec3,
        options: &NavOptions,
        promise: Promise,
    ) -> ApiResult<()> {
        let radius = radius_of(options)?;
        let (p, goal) = (position_of(from, "start")?, position_of(to, "goal")?);
        self.nav_ask(cx, game_core::nav::Ask { position: p, radius, to: Some(goal) }, promise)
    }
}

impl Services {
    /// A query asked of game-core's slots for the mod (at most [`NAV_A_FRAME`] a frame, [`PATHS_A_FRAME`] of them paths,
    /// and [`PATHS_WAITING`] paths waiting), settled by [`Self::nav_step`].
    fn nav_ask(&self, cx: &mut CallCx<'_>, ask: game_core::nav::Ask, promise: Promise) -> ApiResult<()> {
        let main = cx.main()?;
        let frame = self.frame_no();
        let mut n = self.nav.borrow_mut();
        let path = ask.to.is_some();
        if let Some(why) = n.over(cx.mod_id, frame, path) {
            return Err(ApiError::limit(why));
        }
        let slot = match game_core::nav::ask(main, &ask) {
            Some(slot) => slot,
            // (a build without the search: null, as a navmesh that is not there)
            None if path && game_core::nav::features() & game_core::nav::PATH == 0 => {
                resolve::nav_path(promise, Json::null());
                return Ok(());
            }
            None => {
                return Err(ApiError::limit(format!(
                    "the game has {} navmesh queries waiting already, every mod's together",
                    game_core::nav::QUERIES
                )));
            }
        };
        n.queries.push(Query { owner: cx.mod_id.clone(), promise, slot, frame, position: ask.position, path });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_reads_as_a_nav_point_with_its_distance() {
        let v = point_json([3.0, 4.0, 0.0], [0.0, 0.0, 0.0]).to_value().unwrap();
        assert_eq!(v["position"]["x"], 3.0);
        assert_eq!(v["position"]["y"], 4.0);
        assert!((v["distance"].as_f64().unwrap() - 5.0).abs() < 1e-9);
        assert!(point_json([f32::NAN, 0.0, 0.0], [0.0; 3]).to_value().unwrap().is_null(), "no number: null");
    }

    #[test]
    fn a_path_reads_as_a_nav_path_with_its_length() {
        let v = path_json(&[[0.0, 0.0, 0.0], [3.0, 0.0, 4.0], [3.0, 0.0, 10.0]], true).to_value().unwrap();
        assert_eq!(v["points"][1]["z"], 4.0);
        assert!((v["length"].as_f64().unwrap() - 11.0).abs() < 1e-9);
        assert_eq!(v["complete"], true);
        assert!(path_json(&[], true).to_value().unwrap().is_null(), "no point: null");
    }

    #[test]
    fn the_radius_is_more_than_0_and_at_most_50_two_by_default() {
        assert_eq!(radius_of(&NavOptions::default()).unwrap(), 2.0);
        assert_eq!(radius_of(&NavOptions { radius: Some(50.0) }).unwrap(), 50.0);
        for bad in [0.0, -1.0, 50.5, f64::NAN, f64::INFINITY] {
            assert!(radius_of(&NavOptions { radius: Some(bad) }).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_mod_asks_four_paths_a_frame_and_no_mod_takes_another_s() {
        use std::sync::Arc;

        let settlements = Arc::new(crate::call::Settlements::default());
        let (a, b) = (ModId::new("a/mod"), ModId::new("b/mod"));
        let mut nav = NavService::default();
        let ask = |nav: &mut NavService, owner: &ModId, frame: i64, path: bool| {
            let over = nav.over(owner, frame, path);
            if over.is_none() {
                let slot = nav.queries.len();
                let promise = settlements.promise(slot as u64);
                nav.queries.push(Query { owner: owner.clone(), promise, slot, frame, position: [0.0; 3], path });
            }
            over
        };
        for _ in 0..PATHS_A_FRAME {
            assert_eq!(ask(&mut nav, &a, 7, true), None);
        }
        assert!(ask(&mut nav, &a, 7, true).is_some_and(|why| why.contains("at most 4 a frame")));
        assert_eq!(ask(&mut nav, &b, 7, true), None, "another mod's own");
        assert_eq!(ask(&mut nav, &a, 8, true), None, "the next frame");
        for _ in PATHS_A_FRAME..NAV_A_FRAME {
            assert_eq!(ask(&mut nav, &a, 7, false), None, "closest points go on");
        }
        assert!(ask(&mut nav, &a, 7, false).is_some_and(|why| why.contains("at most 64 a frame")));
        // (a mod that asks on while its paths wait: eight of them, whatever the frame)
        for frame in [8, 8, 8] {
            assert_eq!(ask(&mut nav, &a, frame, true), None);
        }
        assert!(ask(&mut nav, &a, 9, true).is_some_and(|why| why.contains("at most 8 a mod")));
        assert_eq!(ask(&mut nav, &a, 9, false), None, "a closest point goes on");
        assert_eq!(ask(&mut nav, &b, 9, true), None, "and another mod's path");
    }

    /// Two mods' four long paths each, made one an update: the last is answered in the eighth frame, not given up.
    #[test]
    fn a_path_waits_its_turn_while_others_are_answered() {
        use std::sync::Arc;

        let settlements = Arc::new(crate::call::Settlements::default());
        let query = |slot: usize, path: bool| Query {
            owner: ModId::new(if slot < 4 { "a/mod" } else { "b/mod" }),
            promise: settlements.promise(slot as u64),
            slot,
            frame: 10,
            position: [0.0; 3],
            path,
        };
        let mut nav = NavService::default();
        let mut paths: Vec<_> = (0..8).map(|i| query(i, true)).collect();
        for frame in 11..19 {
            drop(paths.remove(0));
            nav.path_answered = frame;
            assert!(!paths.iter().any(|q| nav.late(q, frame)), "frame {frame}");
        }
        assert!(paths.is_empty(), "all eight answered");
        // (a closest point keeps its own four frames, and a path none is answered before has them too)
        assert!(nav.late(&query(8, false), 10 + NAV_FRAMES));
        assert!(!nav.late(&query(8, true), 18 + NAV_FRAMES - 1) && nav.late(&query(8, true), 18 + NAV_FRAMES));
    }

    #[test]
    fn stopping_mods_cancels_their_queries_and_idles_after_the_last() {
        use std::cell::Cell;
        use std::sync::Arc;

        let settlements = Arc::new(crate::call::Settlements::default());
        let a = ModId::new("a/mod");
        let b = ModId::new("b/mod");
        let mut nav = NavService::default();
        for (slot, owner) in [(0, &a), (1, &b)] {
            nav.queries.push(Query {
                owner: owner.clone(),
                promise: settlements.promise(slot as u64),
                slot,
                frame: 0,
                position: [0.0; 3],
                path: false,
            });
        }
        let mut cancelled = Vec::new();
        let idled = Cell::new(false);
        nav.gone(&a, |slot| cancelled.push(slot), || idled.set(true));
        assert_eq!(cancelled, [0]);
        assert!(!idled.get());
        assert_eq!(nav.queries.len(), 1);
        nav.gone(&b, |slot| cancelled.push(slot), || idled.set(true));
        assert_eq!(cancelled, [0, 1]);
        assert!(nav.queries.is_empty());
        assert!(idled.get());
    }
}
