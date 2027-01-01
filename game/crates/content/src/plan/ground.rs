//! A mod's content in a map of its own against the map's ground, as its collision is made: entrances with nothing under them,
//! exits, people and doors that cannot be walked to, and places Link walks off the map. Lines for the log, nothing refused:
//! the walk is an estimate ([`crate::collision::walk`]).

use std::cell::Cell;
use std::f64::consts::PI;

use super::declare::{kit_names, own_actor};
use super::outputs::numbers;
use super::{Content, Decl, Exit, Kind, str_field};
use crate::collision::scenery::{self, Piece, Word};
use crate::collision::walk::{DROP, Ground};
use crate::collision::{Shape, V3, WaterBox, walk_at, walkable};
use crate::json::Json;

/// How near a floor he reaches is to what is reached: on the plan, and up or down.
const NEAR: f32 = 1.5;
const LEVEL: f32 = 2.5;
/// Lines of one kind a map is given, at most.
const LINES: usize = 4;
/// Places looked at for the exits, the people and the doors of a map, at most: one that takes more is not checked further.
const LOOKS: usize = 64 << 20;

fn at(e: &Decl, key: &str) -> V3 {
    numbers(e.json.get(key), 1.0, 0.0).map(|v| v as f32)
}

/// Whether something is walked up to: people, and doors.
fn visited(c: &Content, e: &Decl) -> bool {
    let actor = str_field(&e.json, "actor").unwrap_or_default();
    let from = c.decls.iter().find(|d| d.kind.is_actor() && d.name == actor);
    let of = from.and_then(|d| str_field(&d.json, "from")).unwrap_or(actor);
    of.starts_with("Npc_") || of.contains("Door")
}

/// The places walked off are said once for each 4 m of an edge ([`Ground::walked`]).
const EDGE: f64 = 4.0;

/// Whether a place is over an exit's box.
fn under(x: &Exit, p: V3) -> bool {
    let p = p.map(f64::from);
    p[1] >= x.center[1] - x.half[1] && x.holds([p[0], x.center[1], p[2]])
}

/// Whether he falls into an exit from a place he walks off: its box is under the edge there.
fn fallen_in(x: &Exit, p: V3) -> bool {
    let mut wide = x.clone();
    (wide.half[0], wide.half[2]) = (x.half[0] + EDGE, x.half[2] + EDGE);
    under(&wide, p)
}

/// Whether a place is at the top of a box of water.
fn is_top(w: &WaterBox, p: V3) -> bool {
    (p[1] - w.top[1]).abs() < 0.1 && w.over(p[0], p[2])
}

impl Content {
    /// What [`Self::ground_notes`] looks at beside a map's ground, as text: the ground made of the same model is good for
    /// as long as this is the same.
    #[must_use]
    pub fn ground_seen(&self, map: &str) -> String {
        let mut out = String::new();
        for e in self.decls.iter().filter(|e| str_field(&e.json, "map") == Some(map)) {
            let seen = match e.kind {
                Kind::Entrance | Kind::Exit => true,
                Kind::Place => visited(self, e),
                _ => false,
            };
            if seen {
                out.push_str(e.kind.name());
                out.push_str(&e.def);
                out.push('\n');
            }
        }
        for p in self.scenery(map) {
            out.push_str(&format!("{p:?}\n"));
        }
        out
    }

    /// The game's objects placed in the mod's map of a name that are solid in it as they are in the game: all but those
    /// that say they are not (`solid: false`), those there by a flag (their shape would stay once they are gone), and the mod's
    /// own actors that do not look as the game's they are made from. `solid: true` takes the last two as well.
    #[must_use]
    pub fn scenery(&self, map: &str) -> Vec<Piece> {
        let here = |e: &&Decl| e.kind == Kind::Place && str_field(&e.json, "map") == Some(map);
        let places = self.decls.iter().filter(here);
        places
            .filter_map(|e| {
                let solid = e.json.get("solid").and_then(Json::as_bool);
                if solid == Some(false) || (solid.is_none() && e.json.get("when").is_some()) {
                    return None;
                }
                let asked = solid == Some(true);
                Some(Piece {
                    id: e.id.clone(),
                    actor: self.shaped_as(str_field(&e.json, "actor")?, asked)?.to_owned(),
                    at: numbers(e.json.get("position"), 1.0, 0.0),
                    rotate: numbers(e.json.get("rotation"), PI / 180.0, 0.0),
                    scale: numbers(e.json.get("scale"), 1.0, 1.0),
                    asked,
                    walk: str_field(&e.json, "navmesh").and_then(Word::of),
                })
            })
            .collect()
    }

    /// The game's objects added to the shape a map's collision or its walking mesh is made of, `spec` being its recipe's;
    /// `read` reads a file of the player's game. What to say of them. A walking mesh of a model of its own has none: it
    /// is as the mod made it.
    pub fn add_scenery(&self, spec: &Json, shape: &mut Shape, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<String> {
        let map = map_of(spec);
        let walked = walk_at(spec).is_some();
        let of = self.decls.iter().find(|e| e.kind == Kind::Map && e.name == map);
        if walked && of.is_some_and(|m| str_field(&m.json, "navmesh").is_some()) {
            return Vec::new();
        }
        let pieces = self.scenery(map);
        let added = scenery::add(shape, &pieces, read);
        if !walked {
            return added.said;
        }
        // (those who walk in it: from where Link arrives, and from where they stand)
        let here = self.decls.iter().filter(|e| str_field(&e.json, "map") == Some(map));
        let starts = here.filter(|e| e.kind == Kind::Entrance || (e.kind == Kind::Place && visited(self, e)));
        let starts: Vec<V3> = starts.map(|e| at(e, "position")).collect();
        walkable::simplify(shape, &added.parts, &pieces, &starts)
    }

    /// The game's actor whose solid shape an actor has: itself, or the one the mod's is made from. None for one whose body
    /// is the mod's (a prop's box), nor, unless it is `asked` for, for one of another model.
    fn shaped_as<'c>(&'c self, mut actor: &'c str, asked: bool) -> Option<&'c str> {
        let has = |d: &Json, keys: &[&str]| keys.iter().any(|k| d.get(k).is_some());
        let own =
            |d: &Json| kit_names(d, "Physics") || has(d, &[super::prop::BOX]) || (!asked && has(d, &["model", "mesh"]));
        // (one is made from another declared before it: this ends)
        while let Some(d) = own_actor(self, actor) {
            if own(&d.json) {
                return None;
            }
            actor = str_field(&d.json, "from")?;
        }
        let changed = self.decls.iter().find(|e| e.kind == Kind::ChangeActor && e.name == actor);
        changed.is_none_or(|d| !own(&d.json)).then_some(actor)
    }

    /// What is wrong on the ground of the mod's map of a name.
    #[must_use]
    pub fn ground_notes(&self, map: &str, shape: &Shape) -> Vec<String> {
        self.ground_notes_in(map, shape, LOOKS)
    }

    /// [`Self::ground_notes`], with at most `looks` places looked at once its ground is walked.
    fn ground_notes_in(&self, map: &str, shape: &Shape, looks: usize) -> Vec<String> {
        let Some(m) = self.decls.iter().find(|e| e.kind == Kind::Map && e.name == map) else { return Vec::new() };
        let here = |e: &&Decl| str_field(&e.json, "map") == Some(map);
        let what = format!("content.map {}", m.id);
        let Some(g) = Ground::new(shape) else {
            return vec![format!("{what}: its ground is too large for the checks of it")];
        };
        let mut out = Vec::new();
        let mut starts = Vec::new();
        for e in self.decls.iter().filter(|e| e.kind == Kind::Entrance).filter(here) {
            match g.under(at(e, "position")) {
                None => out.push(format!("{what}: there is no ground under the entrance {}: Link would fall", e.id)),
                Some((floor, down)) => {
                    starts.push(floor);
                    if down > DROP {
                        out.push(format!("{what}: the entrance {} is {down:.1} m over its ground", e.id));
                    }
                }
            }
        }
        if starts.is_empty() {
            return out;
        }
        let Some(walked) = g.walked(&starts) else {
            out.push(format!("{what}: its ground takes too long to walk for the checks of it"));
            return out;
        };
        // (one budget for all that is looked at from here on: many wide exits over a large ground look at all of it each. Spent,
        //  what was found so far is said, and nothing of what was not looked at)
        let left = Cell::new(looks);
        let spend = |n: usize| {
            left.set(left.get().saturating_sub(n));
            left.get() > 0
        };
        let spent = format!("{what}: its exits, people and doors take too long to check: some are not checked");
        // (what is reached near a place: looked up in the ground's cells, for each thing placed. `each`: what one look costs)
        let reached = |p: V3, reach: f32, each: usize, holds: &dyn Fn(V3) -> bool| {
            g.about(p, reach).take_while(|_| spend(each)).any(|f| walked.has(f) && holds(g.place(f)))
        };
        let waters: Vec<&WaterBox> = shape.water.iter().filter(|w| w.swum()).collect();
        let side = f64::from(g.cell());
        let exits: Vec<_> =
            self.exits().zip(self.decls.iter().filter(|e| e.kind == Kind::Exit)).filter(|(_, e)| here(e)).collect();
        for (exit, e) in &exits {
            // (wider by as far as a place is from its cell's middle: only the middles are looked at, and a box may be thinner
            //  than a cell. Half a cell along x and along z is, along the sides of a box that is turned, up to 0.71 of one)
            let mut wide = exit.clone();
            let more = side / 2.0 * (exit.turn.sin().abs() + exit.turn.cos().abs());
            (wide.half[0], wide.half[2]) = (wide.half[0] + more, wide.half[2] + more);
            let middle = wide.center.map(|v| v as f32);
            let reach = wide.half[0].hypot(wide.half[2]) as f32;
            let walked_in = reached(middle, reach, 1, &|p| wide.holds_link(p.map(f64::from)));
            // (dived to: it is under the top of water he swims in)
            let swum = || {
                let dive = |p: V3| under(&wide, p) && waters.iter().any(|w| is_top(w, p));
                !waters.is_empty() && reached(middle, reach, 1 + waters.len(), &dive)
            };
            let fallen = || spend(walked.off.len()) && walked.off.iter().any(|p| fallen_in(exit, *p));
            let there = walked_in || swum() || fallen();
            if left.get() == 0 {
                out.push(spent);
                return out;
            }
            if !there {
                out.push(format!("{what}: the exit {} cannot be walked to from its entrances", e.id));
            }
        }
        let far = |e: &&Decl| {
            let p = at(e, "position");
            !reached(p, NEAR, 1, &|q| (q[0] - p[0]).hypot(q[2] - p[2]) <= NEAR && (q[1] - p[1]).abs() <= LEVEL)
        };
        let placed = self.decls.iter().filter(|e| e.kind == Kind::Place).filter(here);
        for e in placed.filter(|e| visited(self, e)).filter(far).take_while(|_| left.get() > 0).take(LINES) {
            out.push(format!("{what}: {} cannot be walked to from its entrances", e.id));
        }
        if !spend(walked.off.len().saturating_mul(exits.len())) {
            out.push(spent);
            return out;
        }
        // (an exit at an edge, or under it, is what is meant there)
        let meant = |p: &V3| {
            exits.iter().any(|(x, _)| {
                if fallen_in(x, *p) {
                    return true;
                }
                let reach = x.half.iter().fold(0.0f64, |r, h| r.max(*h)) + 4.0;
                (0..3).map(|k| (f64::from(p[k]) - x.center[k]).powi(2)).sum::<f64>().sqrt() <= reach
            })
        };
        let off: Vec<V3> = walked.off.iter().copied().filter(|p| !meant(p)).collect();
        if let Some(first) = off.first() {
            out.push(format!(
                "{what}: Link can walk off its ground at {} places, with nothing below (the first at {:.0}, {:.0}, {:.0})",
                off.len(),
                first[0],
                first[1],
                first[2]
            ));
        }
        out
    }
}

/// The map a collision's recipe is of, by what it says.
#[must_use]
pub fn map_of(spec: &Json) -> &str {
    str_field(spec, "map").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::mesh::Mesh;

    /// Two grounds of 20 m, 30 m apart.
    fn shape() -> Shape {
        let mut mesh = Mesh::default();
        for x in [0.0, 50.0] {
            let k = mesh.vertices.len() as u32;
            mesh.vertices.extend([[x, 0.0, 0.0], [x, 0.0, 20.0], [x + 20.0, 0.0, 20.0], [x + 20.0, 0.0, 0.0]]);
            mesh.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
            mesh.materials.extend([0, 0]);
        }
        Shape { mesh, materials: vec![crate::collision::GROUNDS[0].1], water: Vec::new() }
    }

    /// What is solid by itself and what is when it is asked for; and the ground is made again as it changes.
    #[test]
    fn the_games_objects_in_a_map_are_solid_as_their_placements_say() {
        let mut c = Content::new("a/b", "");
        let map = c.declare("map", br#"{"id": "Cave", "like": "M", "collision": "a.glb"}"#).unwrap();
        let mut add = |kind: &str, def: &str| c.declare(kind, def.as_bytes()).unwrap();
        let plain = add("actor", r#"{"id": "Plain", "from": "Land_Shed"}"#);
        let twice = add("actor", &format!(r#"{{"id": "Twice", "from": "{plain}"}}"#));
        let look = add("model", r#"{"id": "Look", "gltf": "m.glb", "from": "Land_Stone_A"}"#);
        let drawn = add("actor", &format!(r#"{{"id": "Drawn", "from": "Land_Shed", "model": "{look}"}}"#));
        let bare = add("actor", r#"{"id": "Bare", "from": "Land_Shed", "remove": ["PhysicsRef"]}"#);
        let mut n = 0;
        let mut place = |map: &str, actor: &str, more: &str| {
            n += 1;
            let def = format!(
                r#"{{"id": "P{n}", "map": "{map}", "age": "none", "actor": "{actor}", "position": [1, 2, 3]{more}}}"#
            );
            add("place", &def);
        };
        place(&map, "Land_Shed", r#", "rotation": [0, 90, 0], "scale": [2, 1, 1]"#);
        place(&map, "Land_Shed", r#", "solid": false"#);
        place(&map, "Land_Shed", r#", "when": {"flag": "Open"}"#);
        place(&map, "Land_Shed", r#", "when": {"flag": "Open"}, "solid": true"#);
        place("M", "Land_Shed", "");
        for actor in [&twice, &drawn, &bare] {
            place(&map, actor, "");
            place(&map, actor, r#", "solid": true"#);
        }
        let of = c.scenery(&map);
        let ids: Vec<(&str, &str, bool)> = of.iter().map(|p| (p.id.as_str(), p.actor.as_str(), p.asked)).collect();
        let shed = "Land_Shed";
        assert_eq!(
            ids,
            [("P1", shed, false), ("P4", shed, true), ("P6", shed, false), ("P7", shed, true), ("P9", shed, true)]
        );
        assert_eq!((of[0].at, of[0].scale), ([1.0, 2.0, 3.0], [2.0, 1.0, 1.0]));
        assert!((of[0].rotate[1] - PI / 2.0).abs() < 1e-9 && of[1].scale == [1.0; 3]);
        // (a game's actor the mod changes: no longer the shape it looks)
        let seen = c.ground_seen(&map);
        c.declare("changeActor", format!(r#"{{"actor": "Land_Shed", "model": "{look}"}}"#).as_bytes()).unwrap();
        assert_eq!(c.scenery(&map).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["P4", "P7", "P9"]);
        assert_ne!(c.ground_seen(&map), seen);
    }

    /// The walking mesh made of the map's ground has the objects too, and one of the mod's own model is as it is.
    #[test]
    fn a_walking_mesh_has_the_games_objects_unless_it_is_the_mods_own() {
        let files = crate::collision::testkit::game_with(&[("Land_Shed", "Wood")]);
        let made = |more: &str, walk: &str| {
            let mut c = Content::new("a/b", "");
            let def = format!(r#"{{"id": "Cave", "like": "M", "collision": "a.glb"{more}}}"#);
            let map = c.declare("map", def.as_bytes()).unwrap();
            let shed = r#""id": "Shed", "age": "none", "actor": "Land_Shed", "position": [5, 0, 5]"#;
            c.declare("place", format!(r#"{{"map": "{map}", {shed}}}"#).as_bytes()).unwrap();
            let spec = crate::json::parse(format!(r#"{{"map": "{map}"{walk}}}"#).as_bytes()).unwrap();
            let mut s = shape();
            assert!(c.add_scenery(&spec, &mut s, &|f| files.get(f).cloned()).is_empty());
            s.mesh.triangles.len() - shape().mesh.triangles.len()
        };
        let walk = r#", "walk": [0, -60, 0]"#;
        assert_eq!([made("", ""), made("", walk)], [12, 12]);
        let own = r#", "navmesh": "walk.glb""#;
        assert_eq!([made(own, ""), made(own, walk)], [12, 0]);
    }

    /// An exit is reached by a fall into it, or a dive.
    #[test]
    fn an_exit_under_an_edge_or_under_water_is_reached() {
        let mut c = Content::new("a/b", "");
        let map = c.declare("map", br#"{"id": "Cave", "like": "M", "collision": "a.glb"}"#).unwrap();
        let mut add = |kind: &str, def: String| c.declare(kind, def.replace("MAP", &map).as_bytes()).unwrap();
        let gate = add("entrance", r#"{"id": "Gate", "map": "MAP", "age": "none", "position": [5, 0, 5]}"#.to_owned());
        let exit = |id: &str, at: &str| {
            format!(
                r#"{{"id": "{id}", "map": "MAP", "age": "none", "center": [{at}], "size": [6, 3, 6], "to": "{gate}"}}"#
            )
        };
        add("exit", exit("Pit", "24, -30, 10"));
        add("exit", exit("Dive", "10, -8, 28"));
        add("exit", exit("Sky", "10, 30, -4"));
        let mut s = shape();
        s.water.push(WaterBox { top: [10.0, -0.5, 30.0], size: [20.0, 12.0, 20.0], turn: 0.0, material: 28 });
        let said = c.ground_notes(&map, &s);
        let of = |id: &str| said.iter().any(|l| l.contains(&format!("the exit {id} cannot be walked to")));
        assert_eq!(["Pit", "Dive", "Sky"].map(of), [false, false, true], "{said:#?}");
        s.water.clear();
        let said = c.ground_notes(&map, &s);
        assert!(!said.iter().any(|l| l.contains("the exit Pit")), "{said:#?}");
    }

    /// A pool is where it is, by the way it is turned: an exit under a dry floor as high beside a long one is not dived to. Nor
    /// is one under lava.
    #[test]
    fn an_exit_is_dived_to_in_the_pool_alone() {
        let mut c = Content::new("a/b", "");
        let map = c.declare("map", br#"{"id": "Cave", "like": "M", "collision": "a.glb"}"#).unwrap();
        let mut add = |kind: &str, def: String| c.declare(kind, def.replace("MAP", &map).as_bytes()).unwrap();
        let gate = add("entrance", r#"{"id": "Gate", "map": "MAP", "age": "none", "position": [5, 0, 5]}"#.to_owned());
        for (id, x) in [("Dry", 6), ("Pool", -2)] {
            add(
                "exit",
                format!(
                    r#"{{"id": "{id}", "map": "MAP", "age": "none", "center": [{x}, -8, 10], "size": [2, 3, 6], "to": "{gate}"}}"#
                ),
            );
        }
        let along = WaterBox { top: [-2.0, 0.0, 10.0], size: [4.0, 12.0, 20.0], turn: 0.0, material: 28 };
        let across = WaterBox { size: [20.0, 12.0, 4.0], turn: std::f32::consts::FRAC_PI_2, ..along };
        let lava = WaterBox { top: [10.0, 0.0, 10.0], size: [20.0, 12.0, 20.0], turn: 0.0, material: 31 };
        for water in [vec![along], vec![across], vec![along, lava]] {
            let said = c.ground_notes(&map, &Shape { water, ..shape() });
            let of = |id: &str| said.iter().any(|l| l.contains(&format!("the exit {id} cannot be walked to")));
            assert_eq!(["Dry", "Pool"].map(of), [true, false], "{said:#?}");
        }
    }

    #[test]
    fn what_is_wrong_on_the_ground_is_said() {
        let mut c = Content::new("a/b", "");
        let map = c.declare("map", br#"{"id": "Cave", "like": "M", "collision": "a.glb"}"#).unwrap();
        let mut add = |kind: &str, def: String| c.declare(kind, def.replace("MAP", &map).as_bytes()).unwrap();
        let gate = add("entrance", r#"{"id": "Gate", "map": "MAP", "age": "none", "position": [5, 0, 5]}"#.to_owned());
        add("entrance", r#"{"id": "High", "map": "MAP", "age": "none", "position": [5, 9, 9]}"#.to_owned());
        add("entrance", r#"{"id": "Off", "map": "MAP", "age": "none", "position": [35, 0, 5]}"#.to_owned());
        let exit = |id: &str, x: u32| {
            format!(
                r#"{{"id": "{id}", "map": "MAP", "age": "none", "center": [{x}, 1, 10], "size": [2, 3, 2], "to": "{gate}"}}"#
            )
        };
        add("exit", exit("Near", 15));
        add("exit", exit("Far", 60));
        // (a box of 0.4 m across the way, between two cells' middles)
        add("exit", exit("Thin", 14).replace("[2, 3, 2]", "[0.4, 3, 2]"));
        // (one of 2 cm, turned by 45 degrees, where four cells meet: each of their middles is 0.35 m off along its sides)
        add("exit", exit("Turned", 14).replace("[2, 3, 2]", "[0.02, 3, 0.02], \"face\": 45"));
        let place = |id: &str, actor: &str, x: u32| {
            format!(r#"{{"id": "{id}", "map": "MAP", "age": "none", "actor": "{actor}", "position": [{x}, 0, 10]}}"#)
        };
        add("place", place("Elder", "Npc_Elder", 10));
        add("place", place("Hermit", "Npc_Hermit", 60));
        add("place", place("Pot", "Obj_Pot", 60));
        // (a ground that takes more looks than it may: what is not looked at is not called out of reach)
        let said = c.ground_notes_in(&map, &shape(), 30);
        assert!(said.iter().any(|l| l.contains("take too long to check")), "{said:#?}");
        assert!(!said.iter().any(|l| l.contains("Hermit")), "{said:#?}");
        let said = c.ground_notes(&map, &shape());
        assert_eq!(said.len(), 5, "{said:#?}");
        assert_eq!(said[0], "content.map Cave: the entrance High is 9.0 m over its ground");
        assert_eq!(said[1], "content.map Cave: there is no ground under the entrance Off: Link would fall");
        assert_eq!(said[2], "content.map Cave: the exit Far cannot be walked to from its entrances");
        assert_eq!(said[3], "content.map Cave: Hermit cannot be walked to from its entrances");
        assert!(said[4].starts_with("content.map Cave: Link can walk off its ground at "), "{}", said[4]);
        assert!(c.ground_notes("Other", &shape()).is_empty());
    }
}
