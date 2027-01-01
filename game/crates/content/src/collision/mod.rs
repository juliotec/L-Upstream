//! A map's collision made of a mod's own model on the player's PC: a static compound (`.bphsc`) whose ground is the model's
//! triangles, each of a ground of the game's (stone, grass, sand), with the water Link swims in.
//!
//! The compound is one of the game's small ones ([`TEMPLATE`], read from the player's game), its ground's shape swapped for
//! the model's and each of its other shapes made a speck (2 cm) where the game has that shape, which is far below the room:
//! its classes (Havok's, which this does not write) and its tables stay the game's. Nothing of it is in the mod. What is
//! known of the formats: docs/dev/reference/content.md#collision.
//!
//! The game's actors placed in the map are solid in it as they are in the game: [`scenery`] adds their own shapes to the
//! ground.
//!
//! [`mesh`] makes the shape, [`compound`] swaps it, [`phive`] is the container, [`walk`] says where Link can go on it. The model is a `.glb`
//! ([`crate::assets::gltf`]): its textures are not read, its materials' names say what each part is.

pub mod compound;
pub mod fewer;
pub mod mesh;
pub mod phive;
pub mod scenery;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
pub mod walk;
pub mod walkable;

use std::collections::HashSet;

use crate::assets::gltf;
use crate::json::Json;
use fewer::Fewer;
use mesh::Mesh;

/// The game's compound a mod's is made of: a small room's.
pub const TEMPLATE: &str = "Phive/StaticCompoundBody/SageRoom/SageRoom.Nin_Ounce_NVN2.bphsc.zs";
/// The game's shape a walking mesh's body is made of: the paddle ship's, whose mesh the game makes as it loads.
pub const WALK_TEMPLATE: &str = "Phive/Shape/Dcc/Obj_ShadowTemple_PaddleShip_A_01__Physical.Nin_Ounce_NVN2.bphsh.zs";
/// Triangles a walking mesh is made of, at most. The game makes it as the map loads, in its 71 MB of physics memory: of
/// 16,384 it took some 39 MB at its height, in pieces of up to 8, and some loads found no room for one and stopped the game.
/// Of 8,100, in the same village, 31 MB were free at the least in 26 loads one after the other.
pub const WALK_TRIANGLES: usize = 8_192;
/// What the author of a ground of too many can do.
pub const FEWER: &str =
    "fewer points where nobody walks, or a \"navmesh\" of your own, a plainer mesh of only where characters go";
/// The writer's version: a collision is made again when it changes (the cache's key holds it).
pub const WRITER: u32 = 6;
/// Bytes of a model, at most.
pub const FILE: usize = 64 << 20;
/// Triangles of a model, at most.
pub const TRIANGLES: usize = 500_000;
/// Boxes of water, at most.
pub const WATER: usize = 64;
/// Twice a triangle's area, squared, below which it is none (a tenth of a square millimetre).
const NONE: f32 = 1e-13;

/// A point or a size, in metres.
pub type V3 = [f32; 3];

/// Whether a file of a mod's own (`.bphsc`, decoded) is what the game loads a map's collision from.
pub fn compound_file_ok(data: &[u8]) -> R<()> {
    match phive::Phive::parse(data)?.file_type {
        2 => Ok(()),
        0 => bad("it is a shape (a .bphsh), and a map's collision is a static compound body"),
        n => bad(format!("it is no static compound body (its type is {n}, not 2)")),
    }
}

/// Why a collision cannot be made: what is wrong, in words for the mod's author.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CollisionError(pub String);

pub(crate) type R<T = ()> = Result<T, CollisionError>;

pub(crate) fn bad<T>(why: impl Into<String>) -> R<T> {
    Err(CollisionError(why.into()))
}

/// A material as a compound holds it: its entry and its filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Material {
    /// What it is (its sound and its effects), and what may be done on it.
    pub entry: [u32; 4],
    /// What it is solid to.
    pub filter: [u32; 4],
}

impl Material {
    /// Whether Link is stopped by it (the entity layer `Player`, 3): a tree's leaves stop only the camera.
    #[must_use]
    pub fn stops_link(&self) -> bool {
        self.filter[0] >> 3 & 1 == 1
    }
}

/// Solid to all, as a compound has it.
const ALL: [u32; 4] = [0x003F_FFFF, 0, 0xEEFF_FFFF, 0x07FF_FFFF];

const fn ground(id: u32, flags: u32) -> Material {
    Material { entry: [id, 0, flags, 0], filter: ALL }
}

/// The grounds a mod names, as the game's own compounds have them.
pub const GROUNDS: [(&str, Material); 8] = [
    ("stone", ground(7, 0x200)),
    ("dirt", ground(1, 0)),
    ("grass", ground(2, 0)),
    ("sand", ground(3, 0)),
    ("snow", ground(5, 0)),
    ("metal", ground(10, 0x200)),
    ("wood", ground(14, 0)),
    ("ice", ground(15, 0x200)),
];
/// A part of the model that is no ground.
pub const NO_GROUND: &str = "none";
/// The waters a mod names.
pub const WATERS: [(&str, u32); 3] = [("water", 28), ("lava", 31), ("bog", 43)];

/// Water Link swims in: a box, its top the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterBox {
    /// Its surface's middle.
    pub top: V3,
    /// Across, deep, across.
    pub size: V3,
    /// The way it is turned about y, in radians.
    pub turn: f32,
    /// What it is of ([`WATERS`]).
    pub material: u32,
}

impl WaterBox {
    /// Whether Link swims in it: lava and bog are not swum.
    #[must_use]
    pub fn swum(&self) -> bool {
        Some(self.material) == water_of("water")
    }

    /// Whether a place on the plan is over it, by the way it is turned.
    #[must_use]
    pub fn over(&self, x: f32, z: f32) -> bool {
        let (s, c) = self.turn.sin_cos();
        let (dx, dz) = (x - self.top[0], z - self.top[2]);
        let (lx, lz) = (dx * c - dz * s, dx * s + dz * c);
        lx.abs() <= self.size[0] / 2.0 && lz.abs() <= self.size[2] / 2.0
    }
}

/// A ground's place in [`GROUNDS`].
#[must_use]
pub fn ground_of(name: &str) -> Option<usize> {
    GROUNDS.iter().position(|(n, _)| *n == name)
}

/// A water's material.
#[must_use]
pub fn water_of(name: &str) -> Option<u32> {
    WATERS.iter().find(|(n, _)| *n == name).map(|(_, m)| *m)
}

/// What a map's collision is of: the model's ground with the game's scenery on it, and the water.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// The triangles, each one's material a place in `materials`.
    pub mesh: Mesh,
    /// What they are of.
    pub materials: Vec<Material>,
    /// The boxes of water.
    pub water: Vec<WaterBox>,
}

impl Shape {
    /// Whether a triangle stops Link.
    fn stops_link(&self, k: usize) -> bool {
        let of = self.mesh.materials.get(k).and_then(|m| self.materials.get(usize::from(*m)));
        of.is_none_or(Material::stops_link)
    }

    /// A triangle's corners.
    fn triangle(&self, k: usize) -> [V3; 3] {
        self.mesh.triangles[k].map(|i| self.mesh.vertices[i as usize])
    }

    /// The corners of the triangles that stop Link.
    pub fn solid(&self) -> impl Iterator<Item = [V3; 3]> + '_ {
        (0..self.mesh.triangles.len()).filter(|k| self.stops_link(*k)).map(|k| self.triangle(k))
    }
}

fn text(j: &Json, key: &str) -> Option<String> {
    j.get(key).and_then(Json::as_str).map(str::to_owned)
}

/// A map's model as its collision is made of it: its triangles and its materials' names, no texture.
fn read(model: &[u8]) -> R<gltf::Model> {
    let limits = gltf::Limits {
        file_bytes: FILE,
        triangles: TRIANGLES,
        vertices: 3 * TRIANGLES,
        textures: 0,
        maps: false,
        // (a floor exported as many separate tiles is a node each)
        nodes: 16384,
        parts: 8192,
        bytes: 256 << 20,
        ..gltf::Limits::default()
    };
    let mut none = |_: &str, _: usize| Err("a collision's model is one .glb file, with its data in it".to_owned());
    let model = gltf::read(model, &mut none, &limits).map_err(|e| CollisionError(e.to_string()))?;
    if model.skipped > 0 {
        return bad(format!(
            "the model has {} primitives that are no triangles (strips, fans, lines or points): triangulate it before it is exported",
            model.skipped
        ));
    }
    Ok(model)
}

/// Whether a map's collision can be made of a model, as far as the model alone says (a mod's check, with no game).
pub fn model_ok(model: &[u8]) -> R {
    mesh_of(&read(model)?, GROUNDS[0].0, &[]).map(|_| ())
}

/// What the mod says of a map's collision (`{ map, ground, materials, water }`, checked as it was declared) and its model.
pub fn shape(spec: &Json, model: &[u8]) -> R<Shape> {
    let model = read(model)?;
    let usual = text(spec, "ground").unwrap_or_else(|| "stone".to_owned());
    let named = spec.get("materials").and_then(Json::as_object).unwrap_or_default();
    // (a name the model does not have is a mistake worth saying: its part would be the usual ground)
    let have: HashSet<&str> = model.materials.iter().map(String::as_str).collect();
    if let Some((k, _)) = named.iter().find(|(k, _)| !have.contains(k.as_str())) {
        let mut names: Vec<&str> = have.into_iter().collect();
        names.sort_unstable();
        return bad(format!("the model has no material \"{k}\" (its materials: {})", names.join(", ")));
    }
    let (mesh, grounds) = mesh_of(&model, &usual, named)?;
    let water = spec.get("water").and_then(Json::as_array).unwrap_or_default();
    let water = water
        .iter()
        .map(|w| WaterBox {
            top: floats(w.get("top")),
            size: floats(w.get("size")),
            turn: w.get("face").and_then(Json::as_f64).unwrap_or(0.0).to_radians() as f32,
            material: text(w, "kind").and_then(|k| water_of(&k)).unwrap_or(WATERS[0].1),
        })
        .collect();
    Ok(Shape { mesh, materials: grounds.iter().map(|g| GROUNDS[*g].1).collect(), water })
}

/// The collision of a map, from the game's [`TEMPLATE`], what the mod says of it and its model.
pub fn make(template: &[u8], spec: &Json, model: &[u8]) -> R<Vec<u8>> {
    build(template, spec, &shape(spec, model)?)
}

/// The collision of a map from its [`Shape`] (read once, for the compound and for whatever else looks at it).
pub fn build(template: &[u8], spec: &Json, shape: &Shape) -> R<Vec<u8>> {
    let mut p = compound::open(template)?;
    // (in each shape's own place: the template's are over 50 m under its room)
    let speck = speck();
    for section in compound::SHAPES..compound::SHAPES + compound::shapes(&p) {
        for which in 0..compound::count(&p, section)? {
            if (section, which) == (compound::SHAPES, 0) {
                compound::swap(&mut p, section, which, &shape.mesh, Some(&shape.materials))?;
            } else {
                compound::swap(&mut p, section, which, &speck, None)?;
            }
        }
    }
    compound::set_water(&mut p, &shape.water)?;
    compound::set_name(&mut p, &text(spec, "map").unwrap_or_default())?;
    Ok(p.to_bytes())
}

/// Where the carrier of a walking mesh stands, for a spec that is a walking mesh's and no ground's.
#[must_use]
pub fn walk_at(spec: &Json) -> Option<V3> {
    spec.get("walk").map(|at| floats(Some(at)))
}

/// The game's file a spec's is made of.
#[must_use]
pub fn template_of(spec: &Json) -> &'static str {
    if walk_at(spec).is_some() { WALK_TEMPLATE } else { TEMPLATE }
}

/// The body a walking mesh is made of by the game: the triangles as a shape of the game's, seen from `at`, where its
/// carrier stands. It is solid to nothing: it is only walked on. A model that can't be one (or why it can't be read) is a
/// speck: its map has no walking mesh, and that is said, as is a ground made plainer for it.
pub fn walking(template: &[u8], model: R<Mesh>, at: V3) -> R<(Vec<u8>, Option<String>)> {
    let away = |e: CollisionError| Some(format!("its characters do not find their way in it by themselves: {e}"));
    let mut none = false;
    let (walked, mut said) = match model.and_then(|m| walked(&m)) {
        Ok((mut m, off)) => {
            for v in &mut m.vertices {
                *v = core::array::from_fn(|k| v[k] - at[k]);
            }
            let plainer = |off| {
                format!(
                    "its characters walk on a plainer make of its ground, up to {:.0} cm off: it has over {WALK_TRIANGLES} triangles",
                    off * 100.0
                )
            };
            (m, off.map(plainer))
        }
        Err(e) => {
            none = true;
            (speck(), away(e))
        }
    };
    let mut p = phive::Phive::parse(template)?;
    if p.file_type != 0 || p.sections.len() < 3 {
        return bad("the game's shape a walking mesh is made of is not one this build reads");
    }
    let tag = phive::tagfile(&p.sections[0])?;
    // (one whose triangles are all too small for the game's shape is none either: only a speck's own fault is the game's)
    let built = match mesh::build(&walked, &tag, 1) {
        Err(e) if !none => {
            said = away(e);
            mesh::build(&speck(), &tag, 1)?
        }
        built => built?,
    };
    p.sections[0] = phive::tagfile_bytes(&tag.with_objects(built.data, &built.items));
    p.sections[1] = GROUNDS[0].1.entry.iter().flat_map(|w| w.to_le_bytes()).collect();
    p.sections[2] = vec![0; 16];
    Ok((p.to_bytes(), said))
}

/// Whether a mesh that was cut is one the game takes: some triangles, and not too many.
fn few(cut: &Mesh) -> bool {
    (1..=WALK_TRIANGLES).contains(&cut.triangles.len())
}

/// A model as a walking mesh takes it, of one material: its wide triangles cut first, as its limit is on what the game
/// gets. One of too many is made of fewer, no further from the model than it takes ([`walkable::GROUND`]).
fn walked(m: &Mesh) -> R<(Mesh, Option<f32>)> {
    walked_by(m, fewer::fewer)
}

/// [`walked`], made plainer by `fewer`.
fn walked_by(m: &Mesh, fewer: impl Fn(&Mesh, f32) -> Fewer) -> R<(Mesh, Option<f32>)> {
    // (none: too many. A model that is no good is an error before anything is made of it)
    let fits = |m: &Mesh, off: Option<f32>| match mesh::cut(m, WALK_TRIANGLES) {
        Ok(cut) => few(&cut).then(|| Ok((Mesh { materials: vec![0; cut.triangles.len()], ..cut }, off))),
        Err(e) => Some(Err(e)),
    };
    if let Some(fits) = fits(m, None) {
        return fits;
    }
    for within in walkable::GROUND {
        let plainer = fewer(m, within);
        if let Some(fits) = fits(&plainer.mesh, Some(within)) {
            return fits;
        }
        if let Some(crowd) = plainer.crowded {
            return bad(format!(
                "the model has {} triangles, and could not be made plain enough for a walking mesh in the time there is: {}. \
                 Or: {FEWER}",
                m.triangles.len(),
                crowded(crowd)
            ));
        }
    }
    let most = walkable::GROUND[walkable::GROUND.len() - 1] * 100.0;
    let has = m.triangles.len();
    let wide = if has > WALK_TRIANGLES { "" } else { " (more once those over 120 m wide are cut)" };
    bad(format!(
        "the model has {has} triangles{wide}, and is too much for a walking mesh even when it is made plainer, up to \
         {most:.0} cm off. Aim for at most {WALK_TRIANGLES} triangles: {FEWER}"
    ))
}

/// What to say of a ground that took too long to be made plainer, for a corner of so many triangles.
fn crowded((at, n): (V3, usize)) -> String {
    let [x, y, z] = at;
    format!(
        "{n} of its triangles meet in one corner, at ({x:.1}, {y:.1}, {z:.1}). Make that part of a grid of squares instead"
    )
}

/// What a walking mesh is made of, before the scenery of its map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Walk {
    /// The triangles its model has.
    pub triangles: usize,
    /// How far off it is made plainer, in metres, when they are too many.
    pub off: Option<f32>,
}

impl Walk {
    /// Whether it is further off than one that fits by itself ever is: its characters may be seen over the ground or in it.
    #[must_use]
    pub fn is_rough(&self) -> bool {
        self.off.is_some_and(|off| off > walkable::GROUND[walkable::FINE - 1])
    }
}

/// Whether a model can be a map's walking mesh, as the content stage makes it, and what it then is.
pub fn walk_ok(model: &[u8]) -> R<Walk> {
    let (m, _) = mesh_of(&read(model)?, GROUNDS[0].0, &[])?;
    walked(&m).map(|(_, off)| Walk { triangles: m.triangles.len(), off })
}

/// A mesh next to nothing.
fn speck() -> Mesh {
    Mesh {
        vertices: vec![[0.0; 3], [0.0, 0.0, 0.02], [0.02, 0.0, 0.0]],
        triangles: vec![[0, 1, 2]],
        materials: vec![0],
    }
}

fn floats(v: Option<&Json>) -> V3 {
    let list = v.and_then(Json::as_array).unwrap_or_default();
    core::array::from_fn(|k| list.get(k).and_then(Json::as_f64).unwrap_or(0.0) as f32)
}

/// Whether a triangle has an area ([`NONE`]).
fn has_area([a, b, c]: [V3; 3]) -> bool {
    let (u, v): (V3, V3) = (core::array::from_fn(|k| b[k] - a[k]), core::array::from_fn(|k| c[k] - a[k]));
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    n.iter().map(|c| c * c).sum::<f32>() > NONE
}

/// The model's triangles, those with no area left out, and the grounds they are of, each once.
fn mesh_of(model: &gltf::Model, usual: &str, named: &[(String, Json)]) -> R<(Mesh, Vec<usize>)> {
    let mut mesh = Mesh::default();
    // (only the corners of the triangles kept: the model's others, a hidden part's, are no part of the shape)
    let mut place: Vec<Option<u32>> = vec![None; model.vertices.len()];
    let mut used: Vec<usize> = Vec::new();
    for part in &model.parts {
        let name = part.material.and_then(|m| model.materials.get(m as usize));
        let given = name.and_then(|n| named.iter().find(|(k, _)| k == n)).and_then(|(_, g)| g.as_str());
        let ground = given.unwrap_or(usual);
        if ground == NO_GROUND {
            continue;
        }
        let Some(of) = ground_of(ground) else { return bad(format!("\"{ground}\" is no ground")) };
        let tag = used.iter().position(|u| *u == of).unwrap_or_else(|| {
            used.push(of);
            used.len() - 1
        });
        let (from, to) = (part.first as usize, part.first as usize + part.count as usize);
        for t in model.indices[from..to].as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| model.vertices[i as usize].position);
            if has_area([a, b, c]) {
                mesh.triangles.push(t.map(|i| {
                    *place[i as usize].get_or_insert_with(|| {
                        mesh.vertices.push(model.vertices[i as usize].position);
                        (mesh.vertices.len() - 1) as u32
                    })
                }));
                mesh.materials.push(tag as u16);
            }
        }
    }
    if mesh.triangles.is_empty() {
        return bad("the model has no ground");
    }
    Ok((mesh, used))
}

#[cfg(test)]
mod tests {
    use super::testkit::{glb, shape, small};
    use super::*;
    use crate::json;

    #[test]
    fn a_model_is_made_a_maps_collision() {
        let template = small().to_bytes();
        let spec = br#"{"map": "M1_Cave", "ground": "stone", "materials": {"Wall": "metal"},
            "water": [{"top": [1, 2, 3], "size": [4, 5, 6], "kind": "lava"}]}"#;
        let made = make(&template, &json::parse(spec).unwrap(), &glb()).unwrap();
        let p = compound::open(&made).unwrap();
        // (the template's materials, then the model's two)
        assert_eq!(p.sections[5].len(), 5 * 16);
        assert_eq!(&p.sections[5][48..52], &7u32.to_le_bytes());
        assert_eq!(&p.sections[5][64..68], &10u32.to_le_bytes());
        assert_eq!(&p.sections[5][72..76], &0x200u32.to_le_bytes());
        // (a ground that is climbed is not one a mod can name: Link did not climb what this made)
        assert!(ground_of("ladder").is_none() && ground_of("vines").is_none());
        assert_eq!(&p.sections[0][0xCA20..0xCA28], b"M1_Cave\0");
        assert_eq!(&p.sections[13][0x30..0x34], &31u32.to_le_bytes());
        let none = br#"{"map": "M", "materials": {"Floor": "none", "Wall": "none"}}"#;
        let said = make(&template, &json::parse(none).unwrap(), &glb()).unwrap_err();
        assert_eq!(said.0, "the model has no ground");
        let typo = br#"{"map": "M", "materials": {"Wal": "stone"}}"#;
        let said = make(&template, &json::parse(typo).unwrap(), &glb()).unwrap_err();
        assert_eq!(said.0, "the model has no material \"Wal\" (its materials: Floor, Wall)");
        assert!(make(b"nope", &json::parse(b"{}").unwrap(), &glb()).is_err());
        assert!(make(&template, &json::parse(b"{}").unwrap(), b"nope").is_err());
    }

    /// A walking mesh's body is the model's triangles as they are seen from its carrier, of one material and solid to
    /// nothing; of more triangles than the game takes it is a speck, and that is said.
    #[test]
    fn a_walking_mesh_is_a_body_seen_from_its_carrier() {
        let (template, too_many) = (shape().to_bytes(), format!("at most {WALK_TRIANGLES} triangles"));
        let floor = |at: V3, n: usize| {
            let mesh = Mesh {
                vertices: vec![at, [at[0], at[1], at[2] + 4.0], [at[0] + 4.0, at[1], at[2]]],
                triangles: vec![[0, 1, 2]; n],
                materials: vec![1; n],
            };
            let (made, said) = walking(&template, Ok(mesh), [10.0, -55.0, -3.0]).unwrap();
            (phive::Phive::parse(&made).unwrap(), said)
        };
        let (p, said) = floor([10.0, 5.0, -3.0], 1);
        assert_eq!((p.file_type, p.sections.len(), said), (0, 4, None));
        assert_eq!(p.sections[1], GROUNDS[0].1.entry.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>());
        assert_eq!(p.sections[2], [0; 16]);
        // (the same triangle 60 m over the map's middle, seen from the middle)
        let here = Mesh {
            vertices: vec![[0.0, 60.0, 0.0], [0.0, 60.0, 4.0], [4.0, 60.0, 0.0]],
            triangles: vec![[0, 1, 2]],
            materials: vec![0],
        };
        let same = walking(&template, Ok(here.clone()), [0.0; 3]).unwrap().0;
        assert_eq!(p.sections[0], phive::Phive::parse(&same).unwrap().sections[0]);
        let (p, said) = floor([0.0; 3], WALK_TRIANGLES + 1);
        assert!(said.unwrap().contains(&too_many));
        let none = walking(&template, Ok(speck()), [0.0; 3]).unwrap().0;
        assert_eq!(p.sections[0], phive::Phive::parse(&none).unwrap().sections[0]);
        // (few triangles, wide: more than the game takes once they are cut. And a model that cannot be read)
        let wide = Mesh { vertices: vec![[-9e3, 0.0, -9e3], [-9e3, 0.0, 9e3], [9e3, 0.0, -9e3]], ..here.clone() };
        // (and one whose triangles all have an area, and none on the game's grid of 1/512 m)
        let tiny = Mesh { vertices: vec![[0.0; 3], [0.0, 0.0, 4e-4], [4e-4, 0.0, 0.0]], ..here.clone() };
        for (model, why) in
            [(Ok(wide), too_many.as_str()), (Ok(tiny), "do not find their way"), (bad("not a glTF"), "not a glTF")]
        {
            let (made, said) = walking(&template, model, [0.0; 3]).unwrap();
            assert!(said.as_ref().is_some_and(|s| s.contains(why)), "{said:?}");
            assert_eq!(p.sections[0], phive::Phive::parse(&made).unwrap().sections[0]);
        }
        assert!(walking(&small().to_bytes(), Ok(here), [0.0; 3]).is_err(), "a compound is no body's shape");
    }

    /// A ground of more triangles than the game takes is made plainer, and is one it takes.
    #[test]
    fn a_ground_of_too_many_triangles_is_made_plainer() {
        let n = (WALK_TRIANGLES as f64).sqrt() as u32 + 1;
        let corner = |i: u32| ((i % (n + 1)) as f32, (i / (n + 1)) as f32);
        let hill = |(x, z): (f32, f32)| [x, (x * 0.05).sin() * 2.0 + (z * 0.04).cos(), z];
        let squares = (0..n).flat_map(|z| (0..n).map(move |x| z * (n + 1) + x));
        let triangles: Vec<[u32; 3]> =
            squares.flat_map(|i| [[i, i + n + 1, i + n + 2], [i, i + n + 2, i + 1]]).collect();
        let vertices = (0..(n + 1) * (n + 1)).map(|i| hill(corner(i))).collect();
        let m = Mesh { vertices, materials: vec![1; triangles.len()], triangles };
        assert!(m.triangles.len() > WALK_TRIANGLES);
        let (made, off) = walked(&m).unwrap();
        assert_eq!(off, Some(walkable::GROUND[0]));
        assert!(few(&made) && made.materials.iter().all(|k| *k == 0), "{}", made.triangles.len());
        // (hills 900 m wide, a corner every 10: no nearer than it takes, and not refused)
        let wide = |v: V3| {
            let [x, _, z] = v.map(|k| k * 10.0);
            [x, 14.0 * (x / 95.0).sin() * (z / 120.0).cos() + 5.0 * (x / 31.0 + z / 43.0).sin(), z]
        };
        let hills = Mesh { vertices: m.vertices.iter().map(|v| wide(*v)).collect(), ..m };
        let (made, off) = walked(&hills).unwrap();
        assert!(few(&made) && off.is_some(), "{off:?}");
        // (one that takes too long to be made plainer: why is said, with where, and not only its size)
        let long = |m: &Mesh, _| Fewer { mesh: m.clone(), crowded: Some(([3.0, 1.0, 2.0], 90_000)) };
        let said = walked_by(&hills, long).unwrap_err().0;
        assert!(said.contains("90000 of its triangles meet in one corner, at (3.0, 1.0, 2.0). Make"), "{said}");
        let small = walk_ok(&glb()).unwrap();
        assert!(small.triangles > 0 && small.off.is_none() && !small.is_rough(), "{small:?}");
        let [fine, rough] = [0.2, 0.5].map(|off| Walk { off: Some(off), ..small });
        assert!(!fine.is_rough() && rough.is_rough());
    }
}
