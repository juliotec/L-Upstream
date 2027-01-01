//! The game's own actors placed in a map of a mod's, solid as they are in the game: the game bakes the shape of each
//! actor that does not move into its map's compound, and such an actor makes none by itself. Here each one's shape is read
//! from the player's own game ([`crate::phive::shapes`]), put where its placement is, and added to the map's ground,
//! each face of what the game says it is and stops (a tree's leaves stop the camera and not Link).
//!
//! Where characters walk in such a map, the same shapes are simpler: [`super::walkable`].
//!
//! What cannot be read is said and left out: a map is never without its ground for it.

use std::ops::Range;

use super::mesh::{self, Mesh};
use super::{Material, Shape, TRIANGLES, V3, has_area};
use crate::phive::shapes::{Body, Quad, RAMP_LAYER, Reader, STEPS_LAYER, Surface};

/// Objects named in one line, at most.
const NAMED: usize = 4;

/// One of the game's actors placed in the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// Its placement's id, for what is said of it.
    pub id: String,
    /// The game's actor whose shape it has.
    pub actor: String,
    /// Where it is, in metres.
    pub at: [f64; 3],
    /// How it is turned, as a placement is: radians about x, then y, then z.
    pub rotate: [f64; 3],
    /// Its size along each of its axes.
    pub scale: [f64; 3],
    /// The mod asks for the game's shape by name (`solid: true`): said when there is none.
    pub asked: bool,
    /// What its author says of it in the map's walking mesh. None: as plain as the mesh needs it.
    pub walk: Option<Word>,
}

/// An author's word on an object in the walking mesh of its map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// It stays as it is, and the others are made plainer for it.
    Whole,
    /// It is not in it: characters do not know of it.
    None,
}

impl Word {
    /// The word a placement says (`"navmesh"`).
    #[must_use]
    pub fn of(said: &str) -> Option<Word> {
        [("whole", Word::Whole), ("none", Word::None)].into_iter().find(|w| w.0 == said).map(|w| w.1)
    }
}

impl Piece {
    /// A point of its actor's space, where it is in the map.
    pub(super) fn put(&self, p: [f64; 3]) -> [f64; 3] {
        crate::phive::shapes::placed(&[[p; 4]], self.at, self.rotate, self.scale)[0][0]
    }
}

/// What was added to a map's ground.
#[derive(Debug, Default, PartialEq)]
pub struct Added {
    /// What to say of the objects that are not solid.
    pub said: Vec<String>,
    /// Each object that is, by its place in the pieces, and its triangles in the ground's.
    pub parts: Vec<(usize, Range<usize>)>,
}

impl From<&Surface> for Material {
    /// A surface as a compound's two tables hold it.
    fn from(s: &Surface) -> Material {
        let halves = |v: u64| [v as u32, (v >> 32) as u32];
        let ([tags, more], [layers, high], [sub, top]) = (halves(s.tags), halves(s.layers), halves(s.sublayers));
        Material { entry: [s.material, s.sub, tags, more], filter: [layers, high, sub, top] }
    }
}

/// What does not meet a stair's ramp: objects small and large (0 to 2), trees (9), fluids (16) and the feet of who walks
/// (`IK`, 20), by the game's table of its layers (`LayerEntityFilterTable`).
const NOT_ON_RAMP: u64 = 0b111 | 1 << 9 | 1 << 16 | 1 << 20;
/// And its steps: Link (3) and characters (4), whose controllers pass that layer by (`DefaultCharacterController`,
/// `FilterWaterCharacter`); and by the table what is solid to ground only (10), sights (11, 12), smoke and gas (17, 18).
const NOT_ON_STEPS: u64 = 0b11 << 3 | 0b111 << 10 | 0b11 << 17;

/// What a body of the game's is and stops, as a material of the ground's: that is one body on one layer, so what a layer
/// of the body's own keeps from it is kept in its filter.
fn material(b: &Body) -> Material {
    let not = match b.layer {
        RAMP_LAYER => NOT_ON_RAMP,
        STEPS_LAYER => NOT_ON_STEPS,
        _ => 0,
    };
    Material::from(&Surface { layers: b.surface.layers & !not, ..b.surface })
}

/// A primitive's triangles: two, or one when its last two corners are the same.
fn triangles(q: &Quad) -> impl Iterator<Item = [V3; 3]> {
    let [a, b, c, d] = q.map(|p| p.map(|v| v as f32));
    [[a, b, c], [a, c, d]].into_iter().filter(|t| has_area(*t))
}

/// Bodies placed, as triangles of the ground's: each one's material a place in `materials`, added to it when it is new.
fn placed(bodies: &[Body], p: &Piece, materials: &mut Vec<Material>) -> Mesh {
    let mut out = Mesh::default();
    for b in bodies {
        let of = material(b);
        let Ok(tag) = u16::try_from(materials.iter().position(|m| *m == of).unwrap_or(materials.len())) else {
            continue;
        };
        if usize::from(tag) == materials.len() {
            materials.push(of);
        }
        for t in b.placed(p.at, p.rotate, p.scale).quads.iter().flat_map(triangles) {
            let k = out.vertices.len() as u32;
            out.vertices.extend(t);
            out.triangles.push([k, k + 1, k + 2]);
            out.materials.push(tag);
        }
    }
    out
}

/// A list of ids for a line: the first few, and how many more.
fn named(ids: &[&str]) -> String {
    let first = ids.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
    if ids.len() > NAMED { format!("{first} and {} more", ids.len() - NAMED) } else { first }
}

/// The pieces' own shapes added to a map's ground; `read` reads a file of the player's game by its RomFS path, decoded.
/// The smallest first, as many as the ground has room for ([`TRIANGLES`] with its own).
pub fn add(shape: &mut Shape, pieces: &[Piece], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Added {
    let Added { mut said, mut parts } = Added::default();
    let mut reader = Reader::new(read);
    let (mut bare, mut unread): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    let mut with: Vec<(usize, usize)> = Vec::new();
    for (at, p) in pieces.iter().enumerate() {
        match reader.bodies(&p.actor) {
            Ok(b) if b.iter().all(|b| b.quads.is_empty()) => {
                if p.asked {
                    bare.push(&p.id);
                }
            }
            Ok(b) => with.push((b.iter().map(|b| b.quads.len()).sum(), at)),
            Err(why) => {
                // (once an actor: a wall placed forty times is one thing to say)
                if !unread.contains(&p.actor.as_str()) {
                    said.push(format!("{} is not solid: the game's shape of {} cannot be read ({why})", p.id, p.actor));
                    unread.push(&p.actor);
                }
            }
        }
    }
    if !bare.is_empty() {
        said.push(format!("the game has no solid shape for {} (\"solid\": true)", named(&bare)));
    }
    // (a ground that cannot be made is said where it is made)
    let own = if with.is_empty() { None } else { mesh::cut(&shape.mesh, TRIANGLES).ok() };
    let Some(own) = own.map(|m| m.triangles.len()).filter(|n| *n > 0) else { return Added { said, parts } };
    with.sort_by_key(|(n, _)| *n);
    let mut room = TRIANGLES - own;
    let (mut large, mut far): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    for (n, at) in with {
        let p = &pieces[at];
        let Ok(bodies) = reader.bodies(&p.actor) else { continue };
        // (nearly every primitive is a triangle at least: so many do not fit, and are not worth placing)
        if n > room {
            large.push(&p.id);
            continue;
        }
        let m = placed(bodies, p, &mut shape.materials);
        if m.triangles.is_empty() {
            continue;
        }
        match mesh::cut(&m, room) {
            Err(_) => far.push(&p.id),
            Ok(m) if m.triangles.is_empty() || m.triangles.len() > room => large.push(&p.id),
            Ok(m) => {
                room -= m.triangles.len();
                let (k, from) = (shape.mesh.vertices.len() as u32, shape.mesh.triangles.len());
                shape.mesh.vertices.extend(m.vertices);
                shape.mesh.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + k)));
                shape.mesh.materials.extend(m.materials);
                parts.push((at, from..shape.mesh.triangles.len()));
            }
        }
    }
    if !large.is_empty() {
        said.push(format!("not solid, its ground would be over {TRIANGLES} triangles: {}", named(&large)));
    }
    if !far.is_empty() {
        said.push(format!("not solid, too far from the map's middle: {}", named(&far)));
    }
    Added { said, parts }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::testkit::{game_with, glb, small};
    use super::super::{GROUNDS, compound};
    use super::*;
    use crate::json;

    type Files = BTreeMap<String, Vec<u8>>;

    fn piece(id: &str, actor: &str, at: [f64; 3]) -> Piece {
        let (id, actor) = (id.to_owned(), actor.to_owned());
        Piece { id, actor, at, rotate: [0.0; 3], scale: [1.0; 3], asked: false, walk: None }
    }

    fn ground() -> Shape {
        super::super::shape(&json::parse(br#"{"map": "M", "materials": {"Wall": "metal"}}"#).unwrap(), &glb()).unwrap()
    }

    /// The box round the triangles from one on, to a hundredth of a metre.
    fn round(s: &Shape, from: usize) -> [[f32; 3]; 2] {
        let corners = || s.mesh.triangles[from..].iter().flatten().map(|i| s.mesh.vertices[*i as usize]);
        let of =
            |f: fn(f32, f32) -> f32, start: f32| corners().fold([start; 3], |b, p| [0, 1, 2].map(|k| f(b[k], p[k])));
        [of(f32::min, f32::MAX), of(f32::max, f32::MIN)].map(|b| b.map(|v| (v * 100.0).round() / 100.0))
    }

    #[test]
    fn an_object_of_the_games_is_solid_where_it_stands_as_it_is_turned_and_sized() {
        let files = game_with(&[("Land_Shed", "Wood")]);
        let mut s = ground();
        let own = s.mesh.triangles.len();
        // (a quarter turn about y: its 3 m along x; twice as high)
        let turned = Piece {
            rotate: [0.0, std::f64::consts::FRAC_PI_2, 0.0],
            scale: [1.0, 2.0, 1.0],
            ..piece("Shed", "Land_Shed", [10.0, 5.0, -4.0])
        };
        assert!(add(&mut s, &[turned], &|f| files.get(f).cloned()).said.is_empty());
        assert_eq!(s.mesh.triangles.len(), own + 12, "a box's twelve triangles");
        assert_eq!(round(&s, own), [[8.5, 5.0, -4.5], [11.5, 9.0, -3.5]]);
        // (what the game says it is, beside the model's own grounds)
        assert_eq!(s.materials[..2], [GROUNDS[0].1, GROUNDS[5].1]);
        let of = s.materials[usize::from(s.mesh.materials[own])];
        assert_eq!((s.materials.len(), of.entry[0], of.stops_link()), (3, 1, true));
        // (and it goes into the map's compound: the template's three materials, then these)
        let spec = json::parse(br#"{"map": "M"}"#).unwrap();
        let p = compound::open(&super::super::build(&small().to_bytes(), &spec, &s).unwrap()).unwrap();
        assert_eq!(p.sections[5].len(), 6 * 16);
        assert_eq!(p.sections[5][80..84], 1u32.to_le_bytes());
    }

    #[test]
    fn leaves_stop_the_camera_and_not_link() {
        let files = game_with(&[("Land_Shed", "Wood"), ("Land_Leaves", "Leaves")]);
        let own = ground();
        let (mut leaves, mut shed) = (ground(), ground());
        assert!(add(&mut leaves, &[piece("A", "Land_Leaves", [0.0; 3])], &|f| files.get(f).cloned()).said.is_empty());
        assert_eq!(leaves.mesh.triangles.len(), own.mesh.triangles.len() + 12, "they are in the map");
        assert_eq!(leaves.solid().count(), own.solid().count(), "and nothing he stands on");
        assert!(add(&mut shed, &[piece("B", "Land_Shed", [0.0; 3])], &|f| files.get(f).cloned()).said.is_empty());
        assert_eq!(shed.solid().count(), own.solid().count() + 12);
    }

    /// A stair's two shapes, as the game has them: who walks meets the ramp and his feet the steps, in the map's own file too.
    #[test]
    fn who_walks_meets_a_stairs_ramp_and_his_feet_its_steps() {
        let quad = |y: f64| [[0.0, y, 0.0], [0.0, y, 2.0], [2.0, y, 2.0], [2.0, y, 0.0]];
        let on = |layer, y| Body { quads: vec![quad(y)], surface: Surface::GROUND, layer, persistence: 1 };
        let bodies = [on(6, 1.0), on(RAMP_LAYER, 2.0), on(STEPS_LAYER, 3.0)];
        let mut s = ground();
        let m = placed(&bodies, &piece("Stair", "Land_Stair", [0.0; 3]), &mut s.materials);
        assert_eq!((s.materials.len(), m.materials), (5, vec![2, 2, 3, 3, 4, 4]), "three of their own");
        let k = s.mesh.vertices.len() as u32;
        s.mesh.vertices.extend(m.vertices);
        s.mesh.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + k)));
        s.mesh.materials.extend([2, 2, 3, 3, 4, 4]);
        // (the file's: the template's three materials, then the ground's)
        let spec = json::parse(br#"{"map": "M"}"#).unwrap();
        let p = compound::open(&super::super::build(&small().to_bytes(), &spec, &s).unwrap()).unwrap();
        let hits = |k: usize| crate::bin::u32_at(&p.sections[compound::FILTERS], 16 * (3 + k)).unwrap();
        // (Link, characters, the camera, feet)
        let meets = |k: usize| [3, 4, 13, 20].map(|layer| hits(k) >> layer & 1 == 1);
        assert_eq!([2, 3, 4].map(meets), [[true; 4], [true, true, true, false], [false, false, true, true]]);
        assert!(s.materials[3].stops_link() && !s.materials[4].stops_link());
    }

    #[test]
    fn what_cannot_be_made_solid_is_said_and_the_ground_stays() {
        let mut files = game_with(&[("Land_Shed", "Wood"), ("Land_Odd", "Cheese")]);
        let made = |files: &Files, pieces: &[Piece]| {
            let mut s = ground();
            let said = add(&mut s, pieces, &|f| files.get(f).cloned()).said;
            (s.mesh.triangles.len() - ground().mesh.triangles.len(), said)
        };
        let odd =
            [piece("A", "Land_Odd", [0.0; 3]), piece("B", "Land_Odd", [9.0; 3]), piece("C", "Land_Shed", [0.0; 3])];
        let (more, said) = made(&files, &odd);
        assert_eq!((more, said.len()), (12, 1), "once an actor, and the others are made: {said:?}");
        assert!(said[0].starts_with("A is not solid: the game's shape of Land_Odd cannot be read ("), "{said:?}");
        assert!(said[0].contains("Cheese"), "{said:?}");
        // (an actor with no shape is as the game has it: said only when the mod asks for it)
        let plain = piece("D", "Obj_Pot", [0.0; 3]);
        assert_eq!(made(&files, std::slice::from_ref(&plain)), (0, Vec::new()));
        let (_, said) = made(&files, &[Piece { asked: true, ..plain }]);
        assert_eq!(said, ["the game has no solid shape for D (\"solid\": true)"]);
        let (more, said) = made(&files, &[piece("Far", "Land_Shed", [1e6, 0.0, 0.0])]);
        assert_eq!(more, 0);
        assert_eq!(said, ["not solid, too far from the map's middle: Far"]);
        // (a game whose physics settings are not there: no object, and the ground all the same)
        files.remove("Pack/Bootup.Nin_Ounce_NVN2.pack.zs");
        let (more, said) = made(&files, &odd[2..]);
        assert_eq!((more, said.len()), (0, 1), "{said:?}");
    }

    /// Past the ground's limit the largest are left out, and named: a map keeps its ground.
    #[test]
    fn the_largest_are_left_out_past_the_grounds_limit() {
        let files = game_with(&[("Land_Shed", "Wood")]);
        let mut s = ground();
        // (a ground eighteen triangles short of the limit: one box more, not two)
        let t = s.mesh.triangles[0];
        s.mesh.triangles.resize(TRIANGLES - 18, t);
        s.mesh.materials.resize(TRIANGLES - 18, 0);
        let pieces = ["A", "B"].map(|n| piece(n, "Land_Shed", [0.0; 3]));
        let added = add(&mut s, &pieces, &|f| files.get(f).cloned());
        assert_eq!(s.mesh.triangles.len(), TRIANGLES - 6);
        assert_eq!(added.parts, [(0, TRIANGLES - 18..TRIANGLES - 6)]);
        assert_eq!(added.said, [format!("not solid, its ground would be over {TRIANGLES} triangles: B")]);
    }

    #[test]
    fn a_long_list_is_cut() {
        assert_eq!(named(&["A", "B"]), "A, B");
        assert_eq!(named(&["A", "B", "C", "D", "E", "F"]), "A, B, C, D and 2 more");
    }
}
