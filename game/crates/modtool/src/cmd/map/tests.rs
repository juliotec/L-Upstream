//! `mod map` without Blender: the map made of a scene, the files an export may touch, and the command around a stand-in
//! for Blender.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use content::json::{self, Json};

use super::make::{Files, KINDS, LISTS, Made, degrees, face, is_id, make, point};
use super::{files, glb, start};
use crate::cmd::blender::scene::{Given, Lamp, Material, Mesh, Props, Scene, Thing, inside};
use crate::cmd::blender::start::What;
use crate::error::{Error, Result};
use crate::files::Shipped;
use crate::testing::{FakeBuilder, Scratch};

type Turn = [[f64; 3]; 3];
type Triangle = (&'static str, [[f64; 3]; 3]);
const STILL: Turn = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
const NOTHING: [String; 0] = [];

fn mul(a: Turn, b: Turn) -> Turn {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn about(axis: char, degrees: f64) -> Turn {
    let (s, c) = degrees.to_radians().sin_cos();
    match axis {
        'x' => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
        'y' => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        _ => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
    }
}

/// A JSON text's value.
fn j(text: &str) -> Json {
    json::parse(text.as_bytes()).expect("JSON")
}

fn props(text: &str) -> Props {
    j(text).as_object().expect("an object").to_vec()
}

/// An object of a scene, and the triangles of its mesh: each a material's name and its corners.
struct T(Thing, Vec<Triangle>);

fn thing(name: &str, at: [f64; 3], own: &str) -> T {
    let of = Thing {
        name: name.into(),
        props: props(own),
        matrix: STILL.map(|[a, b, c]| [a, b, c, 0.0]),
        normals: STILL,
        at,
        turn: STILL,
        scale: [1.0; 3],
        bounds: Some([[-1.0; 3], [1.0; 3]]),
        ..Thing::default()
    };
    T(of, vec![])
}

impl T {
    fn turned(mut self, degrees: f64) -> T {
        self.0.turn = about('z', degrees);
        self
    }
    fn scaled(mut self, scale: [f64; 3]) -> T {
        self.0.scale = scale;
        self
    }
    fn lamp(mut self, change: impl FnOnce(&mut Lamp)) -> T {
        let watts = 40.0 * std::f64::consts::PI;
        let mut lamp = Lamp { kind: "POINT".into(), watts, color: [1.0, 0.215_860_5, 0.0], kelvin: 0.0, radius: 0.3 };
        change(&mut lamp);
        self.0.lamp = Some(lamp);
        self
    }
    fn faces(mut self, faces: impl IntoIterator<Item = Triangle>) -> T {
        self.1.extend(faces);
        self
    }
}

/// A square of a material, `half` to each side of the middle, seen from above.
fn square(material: &'static str, half: f64, z: f64) -> [Triangle; 2] {
    let [a, b, c, d] = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| [x * half, y * half, z]);
    [(material, [a, b, c]), (material, [a, c, d])]
}

fn material(name: &str, own: &str) -> Material {
    // (linear: #336699)
    let color = [0.033_104_77, 0.132_868_32, 0.318_546_8];
    Material { name: name.into(), props: props(own), color, rough: 0.5, inputs: vec![] }
}

fn with(mut m: Material, inputs: &[(&str, Given)]) -> Material {
    m.inputs = inputs.iter().map(|(k, g)| ((*k).to_owned(), g.clone())).collect();
    m
}

fn png(text: &str) -> Given {
    Given::Png(text.as_bytes().into())
}

fn kept(path: &str) -> Given {
    Given::Kept(path.into())
}

/// A normal map of Blender's, two pixels: one leaning to +X, one up the picture.
fn bumpy() -> Given {
    let rgba = [200, 128, 230, 255, 128, 200, 230, 255];
    Given::Png(content::assets::png::encode_rgba(2, 1, &rgba).expect("a picture").into())
}

fn scene(things: impl IntoIterator<Item = T>, materials: impl IntoIterator<Item = Material>, own: &str) -> Scene {
    let materials = materials.into_iter().collect();
    let mut out = Scene { props: props(own), unit: 1.0, materials, ..Scene::default() };
    for T(mut t, faces) in things {
        if !faces.is_empty() {
            let (mut mesh, mut slots, mut uv) = (Mesh::default(), Vec::<Rc<str>>::new(), Vec::new());
            for (material, corners) in faces {
                let n = mesh.points.len() as u32;
                mesh.points.extend(corners.map(|p| p.map(|v| v as f32)));
                mesh.normals.extend([[0.0, 0.0, 1.0]; 3]);
                uv.extend(corners.map(|p| [p[0] as f32, p[1] as f32]));
                mesh.triangles.push([n, n + 1, n + 2]);
                mesh.corners.push([n, n + 1, n + 2]);
                let slot = slots.iter().position(|s| &**s == material).unwrap_or(slots.len());
                if slot == slots.len() {
                    slots.push(material.into());
                }
                mesh.materials.push(slot as u32);
            }
            mesh.uv = Some(uv);
            t.slots = slots.into_iter().map(Some).collect();
            t.mesh = Some(out.meshes.len());
            out.meshes.push(mesh);
        }
        out.things.push(t);
    }
    out
}

fn made(scene: &Scene, folder: &str) -> Made {
    make(scene, folder).unwrap_or_else(|bad| panic!("{bad:?}"))
}

fn wrong(scene: &Scene) -> String {
    make(scene, "maps/cave").expect_err("something is wrong").join("\n")
}

/// The value at a path of keys and numbers: `places/0/id`.
fn at<'j>(v: &'j Json, path: &str) -> &'j Json {
    path.split('/').fold(v, |v, k| match v {
        Json::Array(list) => &list[k.parse::<usize>().expect("a number")],
        v => v.get(k).unwrap_or_else(|| panic!("{path}: no {k}")),
    })
}

fn list<'j>(v: &'j Json, path: &str) -> &'j [Json] {
    at(v, path).as_array().expect("a list")
}

fn said<'j>(v: &'j Json, path: &str) -> &'j str {
    at(v, path).as_str().expect("a text")
}

/// A `.glb` read: its JSON, and its numbers.
struct Glb(Json, Vec<u8>);

impl Glb {
    fn read(data: &[u8]) -> Glb {
        let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes")) as usize;
        assert_eq!((&data[..4], word(4), word(8)), (&b"glTF"[..], 2, data.len()));
        let head = word(12);
        let doc = json::parse(&data[20..20 + head]).expect("its JSON");
        let body = data[28 + head..].to_vec();
        assert_eq!(at(&doc, "buffers/0/byteLength").as_whole(), Some(body.len() as i64));
        Glb(doc, body)
    }
    fn names(&self) -> Vec<&str> {
        list(&self.0, "materials").iter().map(|m| said(m, "name")).collect()
    }
    /// The numbers of the accessor a path names, in its groups.
    fn values(&self, path: &str) -> Vec<Vec<f64>> {
        let a = at(&self.0, &format!("accessors/{}", at(&self.0, path)));
        let n = match said(a, "type") {
            "SCALAR" => 1,
            "VEC2" => 2,
            _ => 3,
        };
        let from = at(&self.0, &format!("bufferViews/{}/byteOffset", at(a, "bufferView"))).as_whole().expect("a place");
        let count = at(a, "count").as_whole().expect("a count") as usize * n;
        let whole = at(a, "componentType").as_whole() == Some(5125);
        let one =
            |b: &[u8; 4]| if whole { f64::from(u32::from_le_bytes(*b)) } else { f64::from(f32::from_le_bytes(*b)) };
        let all: Vec<f64> = self.1[from as usize..].as_chunks::<4>().0.iter().take(count).map(one).collect();
        all.chunks(n).map(<[f64]>::to_vec).collect()
    }
}

#[test]
fn a_turn_is_the_games_about_x_then_y_then_z() {
    let game = |[x, y, z]: [f64; 3]| mul(about('z', z), mul(about('y', y), about('x', x)));
    // (the game's turn in Blender's axes: x, -z, y)
    let to_game = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]];
    let back = [0, 1, 2].map(|i| [0, 1, 2].map(|k: usize| to_game[k][i]));
    for turn in [
        [0.0, 0.0, 0.0],
        [10.0, 20.0, 30.0],
        [0.0, 135.0, 0.0],
        [0.0, -170.0, 0.0],
        [80.0, -60.0, 170.0],
        [90.0, 0.0, 0.0],
        [0.0, 90.0, 0.0],
    ] {
        let said = degrees(mul(back, mul(game(turn), to_game)));
        for (a, b) in game(turn).as_flattened().iter().zip(game(said).as_flattened()) {
            assert!((a - b).abs() < 1e-4, "{turn:?}: {said:?}");
        }
    }
    assert_eq!(degrees(about('z', 135.0)), [0.0, 135.0, 0.0]);
}

#[test]
fn blenders_front_is_the_games_and_a_turn_about_up_is_about_y() {
    assert_eq!(point([1.0, 2.0, 3.0]), [1.0, 3.0, -2.0]);
    assert_eq!([0.0, 90.0, 180.0, -90.0].map(|a| face(about('z', a))), [0.0, 90.0, 180.0, -90.0]);
}

#[test]
fn an_actor_is_a_place() {
    let own = r#"{"actor": "Obj_CandleStick_A_01", "params": "{\"A\": 1.5}", "when": "!:Open", "bakeable": 1,
        "layer": "static", "typo": 1, "longshot_stand_in": 1, "_RNA_UI": {}}"#;
    let torch = thing("Torch.001", [1.0, 2.0, 3.0], own).turned(90.0).scaled([2.0, 3.0, 4.0]);
    let m = made(&scene([torch], [], "{}"), "maps/cave");
    let place = r#"[{"id": "Torch001", "age": "none", "actor": "Obj_CandleStick_A_01", "position": [1, 3, -2],
        "rotation": [0, 90, 0], "scale": [2, 4, 3], "params": {"A": 1.5}, "when": {"flag": ":Open", "not": true},
        "bakeable": true, "layer": "static"}]"#;
    assert_eq!(at(&m.doc, "places"), &j(place));
    assert!(m.doc.get("collision").is_none());
    assert!(m.notes.iter().any(|n| n.starts_with("Torch.001: typo: not read (it has params, ")), "{:?}", m.notes);
}

#[test]
fn an_actor_is_solid_as_in_the_game_unless_it_says_otherwise() {
    let things = [
        thing("A", [0.0; 3], r#"{"actor": "Fake_House"}"#),
        thing("B", [0.0; 3], r#"{"actor": "Fake_House", "solid": 0}"#),
        thing("C", [0.0; 3], r#"{"actor": "Fake_House", "solid": "game", "when": "Open", "navmesh": "whole"}"#),
        thing("D", [0.0; 3], r#"{"actor": "Fake_House"}"#).faces(square("Box", 3.0, 0.0)),
    ];
    let m = made(&scene(things, [], "{}"), "m");
    let solid = |i: usize| at(&m.doc, &format!("places/{i}")).get("solid").cloned();
    assert_eq!([0, 1, 2, 3].map(solid), [None, Some(Json::Bool(false)), Some(Json::Bool(true)), None]);
    assert!(m.doc.get("collision").is_none(), "a stand-in's faces are not the ground's unless it says so");
    let walked = |i: usize| at(&m.doc, &format!("places/{i}")).get("navmesh").and_then(Json::as_str).map(str::to_owned);
    assert_eq!([0, 1, 2].map(walked), [None, None, Some("whole".to_owned())], "its word on it goes as it is");
    let bad = wrong(&scene([thing("E", [0.0; 3], r#"{"actor": "Fake_House", "solid": 1}"#)], [], "{}"));
    assert!(bad.contains("E: solid is a mesh's") && bad.contains("\"game\" for the game's shape"), "{bad}");
}

#[test]
fn arrivals_ways_out_and_holes() {
    let things = [
        thing("Mouth", [0.0, 5.0, 0.0], r#"{"entrance": 1, "leave": "Path", "listed": 0}"#).turned(180.0),
        thing("Path", [0.0, 9.0, 0.0], "{}"),
        thing("Out", [0.0, 7.0, 1.0], r#"{"exit": "Mouth"}"#).turned(90.0).scaled([2.0, 0.5, 1.0]),
        thing("Far", [0.0; 3], r#"{"exit": "me/other:Gate", "when": "!:Shut"}"#),
        thing("Den", [4.0, 0.0, 0.0], r#"{"grotto": 1, "floor": "Below", "depth": 0}"#),
        thing("Below", [4.0, 0.0, -20.0], "{}"),
    ];
    let m = made(&scene(things, [], r#"{"age": "child"}"#), "m");
    let mouth = r#"[{"id": "Mouth", "age": "child", "position": [0, 0, -5], "face": 180, "leave": [0, 0, -9],
        "listed": false}]"#;
    assert_eq!(at(&m.doc, "entrances"), &j(mouth));
    let out = r#"{"id": "Out", "age": "child", "center": [0, 1, -7], "size": [4, 2, 1], "face": 90, "to": ":Mouth"}"#;
    assert_eq!(at(&m.doc, "exits/1"), &j(out));
    assert_eq!(said(&m.doc, "exits/0/to"), "me/other:Gate");
    assert_eq!(at(&m.doc, "exits/0/when"), &j(r#"{"flag": ":Shut", "not": true}"#));
    let den = r#"[{"id": "Den", "age": "child", "hole": [4, 0, 0], "face": 0, "floor": -20, "depth": 0}]"#;
    assert_eq!(at(&m.doc, "grottoes"), &j(den));
    assert_eq!(m.notes, ["no mesh is solid: the map has no ground of its own"]);
    let said = merged(&m, None, "m.blend").1;
    assert!(!said.iter().any(|n| n.starts_with("exit ")), "{said:?}");
}

#[test]
fn a_way_out_to_no_entrance_is_said() {
    let things =
        [thing("Out", [0.0; 3], r#"{"exit": "Yard"}"#), thing("Far", [0.0; 3], r#"{"exit": "me/other:Gate"}"#)];
    let (_, said) = merged(&made(&scene(things, [], "{}"), "m"), None, "m.blend");
    let said: Vec<_> = said.iter().filter(|n| n.starts_with("exit ")).collect();
    assert!(said.len() == 1 && said[0].starts_with("exit Out: Yard is no entrance of this file"), "{said:?}");
}

#[test]
fn a_lamp_is_a_light() {
    let things = [
        thing("Lamp", [0.0, 0.0, 2.0], r#"{"flicker": 1}"#).lamp(|_| {}),
        thing("Cold", [0.0; 3], r#"{"intensity": 500}"#).lamp(|l| l.kelvin = 6500.0),
        thing("Sun", [0.0; 3], "{}").lamp(|l| l.kind = "SUN".into()),
    ];
    let m = made(&scene(things, [], "{}"), "m");
    let lights = r##"[
        {"id": "Cold", "age": "none", "position": [0, 0, 0], "intensity": 500, "temperature": 6500, "radius": 0.3},
        {"id": "Lamp", "age": "none", "position": [0, 2, 0], "intensity": 10, "color": "#ff8000", "radius": 0.3,
         "flicker": true}]"##;
    assert_eq!(at(&m.doc, "lights"), &j(lights));
    assert!(m.notes[0].contains("Sun: a sun lamp is left out"), "{:?}", m.notes);
}

#[test]
fn the_ground_keeps_its_materials_and_its_water() {
    let floor = [square("Wood.001", 4.0, 0.0), square("Slab", 2.0, 1.0), square("Leaves", 1.0, 5.0)].concat();
    let things = [
        thing("Floor", [0.0; 3], "{}").faces(floor),
        thing("Wall", [0.0; 3], r#"{"drawn": 0}"#).faces(square("Plain", 1.0, 0.0)),
        thing("Rug", [0.0; 3], r#"{"solid": 0}"#).faces(square("Carpet", 1.0, 0.0)),
        thing("Pool", [0.0, 0.0, -1.0], r#"{"water": 1, "surface": "Fake_Water"}"#)
            .turned(30.0)
            .scaled([3.0, 2.0, 1.0]),
        thing("Tar", [0.0; 3], r#"{"water": "bog", "surface": 0}"#),
        thing("House", [0.0; 3], r#"{"actor": "Fake_House", "solid": "metal"}"#).faces(square("Box", 3.0, 0.0)),
    ];
    let materials = [
        material("Wood.001", "{}"),
        material("Slab", r#"{"ground": "ice"}"#),
        material("Leaves", r#"{"ground": "none"}"#),
        material("Plain", "{}"),
        material("Carpet", "{}"),
    ];
    let m = made(&scene(things, materials, r#"{"ground": "dirt"}"#), "maps/cave");
    let ground = r#"{"model": "maps/cave/ground.glb", "ground": "dirt",
        "materials": {"Slab": "ice", "Wood.001": "wood", "metal": "metal"},
        "water": [{"top": [0, 0, 0], "size": [6, 2, 4], "face": 30, "kind": "water", "surface": "Fake_Water"},
                  {"top": [0, 1, 0], "size": [2, 2, 2], "face": 0, "kind": "bog", "surface": false}]}"#;
    assert_eq!(at(&m.doc, "collision"), &j(ground));
    // (its own faces are in the ground: not the game's shape as well)
    let house = r#"{"id": "House", "age": "none", "actor": "Fake_House", "position": [0, 0, 0], "solid": false}"#;
    assert_eq!(at(&m.doc, "places/0"), &j(house));
    assert!(m.doc.get("navmesh").is_none());
    let g = Glb::read(&m.files["maps/cave/ground.glb"]);
    assert_eq!(g.names(), ["Plain", "Slab", "Wood.001", "metal"]);
    let slab = "meshes/0/primitives/1";
    assert!(g.values(&format!("{slab}/attributes/NORMAL")).iter().all(|n| n == &[0.0, 1.0, 0.0]));
    assert_eq!(g.values(&format!("{slab}/attributes/POSITION"))[0], [-2.0, 1.0, 2.0]);
    assert_eq!(g.values(&format!("{slab}/indices")).len(), 6);
    let looks = m.files.iter().filter(|(p, _)| p.contains("/look-"));
    assert!(looks.map(|(_, d)| Glb::read(d)).all(|g| !g.names().contains(&"Plain")));
}

#[test]
fn a_part_of_the_look_keeps_its_name() {
    let long = "A very long name of a material, longer than an id";
    // (faces are where they stand in the scene)
    let tile = |name: &str, x: f64, of: &'static str| {
        let stands = |[fx, fy, fz]: [f64; 3]| [fx + x, fy + 8.0, fz];
        thing(name, [x, 8.0, 0.0], "{}").faces(square(of, 2.0, 0.0).map(|(m, f)| (m, f.map(stands))))
    };
    let materials = || ["Stone", "Wood.001", "Bark", long].map(|n| material(n, "{}"));
    let floor =
        || [tile("A", 8.0, "Stone"), tile("B", 40.0, "Stone"), tile("C", 8.0, "Wood.001"), tile("D", 8.0, long)];
    let before = made(&scene(floor(), materials(), "{}"), "maps/cave");
    // (a square before the others, of a material before theirs)
    let more = floor().into_iter().chain([tile("E", -40.0, "Bark"), tile("F", -40.0, "Stone")]);
    let after = made(&scene(more.collect::<Vec<_>>(), materials(), "{}"), "maps/cave");
    let looks = |m: &Made| m.files.keys().filter(|p| p.contains("/look-")).cloned().collect::<Vec<_>>();
    assert_eq!((looks(&before).len(), looks(&after).len()), (4, 6), "{:?}", looks(&after));
    assert!(looks(&before).contains(&"maps/cave/look-Stone-2_0.glb".to_owned()), "{:?}", looks(&before));
    for path in looks(&before) {
        assert_eq!(before.files[&path], after.files[&path], "{path}");
    }
    for list in ["models", "places"] {
        let all = |m: &Made| at(&m.doc, list).as_array().expect("a list").to_vec();
        let (old, new) = (all(&before), all(&after));
        assert!(old.iter().all(|e| new.contains(e)), "{list}: {old:?} in {new:?}");
        assert!(new.iter().all(|e| is_id(said(e, "id"))), "{new:?}");
    }
    // (the same square of another map is another part)
    let other = made(&scene(floor(), materials(), "{}"), "maps/hall");
    assert_ne!(at(&other.doc, "places/0/id"), at(&before.doc, "places/0/id"));
}

#[test]
fn where_characters_walk_is_a_mesh_of_its_own_or_none() {
    let floor = || thing("Floor", [0.0; 3], "{}").faces(square("A", 4.0, 0.0));
    let plain = || thing("Plain", [0.0; 3], r#"{"navmesh": 1}"#).faces(square("A", 2.0, 0.0));
    let m = made(&scene([floor(), plain()], [material("A", "{}")], "{}"), "m");
    assert_eq!(said(&m.doc, "navmesh"), "m/navmesh.glb");
    assert_eq!(m.notes, NOTHING);
    for (name, half) in [("navmesh", 2), ("ground", 4)] {
        let g = Glb::read(&m.files[&format!("m/{name}.glb")]);
        assert_eq!(at(&g.0, "accessors/0/max"), &j(&format!("[{half}, 0, {half}]")));
    }
    let m = made(&scene([floor(), plain()], [material("A", "{}")], r#"{"navmesh": 0}"#), "m");
    assert_eq!(at(&m.doc, "navmesh"), &Json::Bool(false));
    assert!(!m.files.contains_key("m/navmesh.glb"));
    let many = thing("Floor", [0.0; 3], "{}").faces(std::iter::repeat_n(square("A", 4.0, 0.0), 8193).flatten());
    let m = made(&scene([many], [material("A", "{}")], "{}"), "m");
    assert!(m.notes[0].contains("16386 triangles"), "{:?}", m.notes);
}

#[test]
fn a_scenes_sky_is_the_maps() {
    let sky = |own: &str| made(&scene([], [], own), "m").doc.get("sky").cloned();
    assert_eq!(sky(r#"{"sky": "HyruleField_Child"}"#), Some(j(r#""HyruleField_Child""#)));
    assert_eq!(sky("{}"), None);
    for no in ["3", r#""""#, r#""../HyruleField""#] {
        let bad = wrong(&scene([], [], &format!(r#"{{"sky": {no}}}"#)));
        assert!(bad.contains("the scene: ") && bad.contains("sky"), "{no}: {bad}");
    }
}

#[test]
fn the_look_is_models_placed_where_they_stand() {
    let far = square("Game", 1.0, 0.0).map(|(m, c)| (m, c.map(|[x, y, z]| [x + 40.0, y, z])));
    let things =
        [thing("Floor", [0.0; 3], "{}").faces(square("Own", 4.0, 0.0)), thing("Far", [0.0; 3], "{}").faces(far)];
    let materials = [
        with(material("Own", "{}"), &[("Base Color", png("PNG")), ("Normal", bumpy())]),
        material("Game", r#"{"game_texture": "CmnTex_A_Alb", "from": "Fake.Fake", "wears": "Fake_B_Alb"}"#),
    ];
    let m = made(&scene(things, materials, "{}"), "maps/cave");
    let models = list(&m.doc, "models");
    let (game, own) = (&models[0], &models[models.len() - 1]);
    assert_eq!((said(game, "from"), said(game, "wears")), ("Fake.Fake", "Fake_B_Alb"));
    let worn = r#"{"Fake_B_Alb": "CmnTex_A_Alb", "Fake_B_Nrm": "CmnTex_A_Nrm", "Fake_B_Rgh": "CmnTex_A_Rgh"}"#;
    assert_eq!(at(game, "gameTextures"), &j(worn));
    let skin: Vec<_> = at(own, "skin").as_object().expect("an object").iter().filter_map(|(_, v)| v.as_str()).collect();
    assert_eq!(skin, ["maps/cave/Own-alb.png", "maps/cave/Own-nrm.png", "maps/cave/flat-rgh-128.png"]);
    let places = list(&m.doc, "places");
    assert_eq!(places.len(), models.len());
    for (p, m) in places.iter().zip(models) {
        assert_eq!(said(p, "actor"), said(m, "id"));
        assert!(is_id(said(m, "id")));
    }
    assert_eq!(at(&places[0], "position"), &j("[40, 0, 8]"));
    let mut named = BTreeSet::new();
    files::paths(&m.doc, "maps/cave", &mut |p| {
        named.insert(p.to_owned());
    });
    assert_eq!(named, m.files.keys().cloned().collect());
    // (a corner is where it was: the place, and the model's own)
    let g = Glb::read(&m.files[said(game, "gltf")]);
    let first = &g.values("meshes/0/primitives/0/attributes/POSITION")[0];
    assert_eq!([first[0] + 40.0, first[1], first[2] + 8.0], [39.0, 0.0, 1.0]);
}

#[test]
fn plants_grow_on_a_mesh_and_a_long_list_is_several() {
    let lawn = |faces: [Triangle; 2], own: &str| thing("Lawn", [0.0; 3], own).faces(faces);
    let m = made(&scene([lawn(square("X", 25.0, 3.0), r#"{"plants": "turf", "plant": 1}"#)], [], "{}"), "m");
    let lists = list(&m.doc, "plants");
    assert_eq!(lists.iter().map(|p| said(p, "id")).collect::<Vec<_>>(), ["Lawn", "Lawnx2", "Lawnx3"]);
    assert!(lists.iter().all(|l| list(l, "points").len() <= 4096));
    let points: Vec<&Json> = lists.iter().flat_map(|l| list(l, "points")).collect();
    for p in &points {
        let n = |k: &str| at(p, k).as_f64().expect("a number");
        assert!(n("0").abs() <= 25.0 && n("1") == 3.0 && n("2").abs() <= 25.0, "{p}");
    }
    let each: BTreeSet<String> = points.iter().map(|p| p.to_text()).collect();
    assert!((9000..11000).contains(&points.len()) && each.len() == points.len(), "{}", points.len());
    let under = square("X", 25.0, 0.0).map(|(m, [a, b, c])| (m, [c, b, a]));
    assert!(wrong(&scene([lawn(under, r#"{"plants": "turf"}"#)], [], "{}")).contains("no plant fits it"));
    let wide = lawn(square("X", 900.0, 0.0), r#"{"plants": "turf"}"#);
    assert!(wrong(&scene([wide], [], "{}")).contains("a larger spacing"));
}

#[test]
fn what_is_wrong_is_all_said_by_its_object() {
    let t = |name: &str, own: &str| thing(name, [0.0; 3], own);
    let things = [
        t("1st", r#"{"actor": "Obj_A"}"#),
        t("Lamp", "{}").lamp(|_| {}),
        t("lamp.", "{}").lamp(|_| {}),
        t("Both", r#"{"actor": "Obj_A", "entrance": 1}"#),
        t("Mouth", r#"{"entrance": 1, "leave": "Nowhere"}"#),
        t("Flat", r#"{"exit": "Mouth"}"#).scaled([1.0, 1.0, 0.0]),
        t("Pool", r#"{"water": "milk"}"#),
        t("Den", r#"{"grotto": 1, "floor": -300}"#),
        t("Text", r#"{"actor": "Obj_A", "params": "{"}"#),
        t("Bare", r#"{"actor": "Obj_A", "solid": 1}"#),
    ];
    let said = wrong(&scene(things, [], r#"{"age": "old"}"#));
    for part in [
        "1st: \"1st\" is no id (a letter, then letters and digits, at most 24): rename it",
        "lamp.: Lamp has the id lamp too",
        "Both: it is actor and entrance: one of them an object",
        "Mouth: leave is the name of an object of the scene (there is no \"Nowhere\")",
        "Flat: its box is flat",
        "Pool: water is one of water, lava, bog",
        "no mesh is solid",
        "Den: its floor is 8 to 200 m under the hole (this one 300 m)",
        "Text: params is not JSON",
        "Bare: solid is a mesh's",
        "the scene's age is one of none, child, adult, both",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
}

#[test]
fn a_material_is_given_a_picture_or_a_value() {
    let of = |m: Material| scene([thing("Floor", [0.0; 3], "{}").faces(square("A", 4.0, 0.0))], [m], "{}");
    let noise = [("Roughness", Given::Node("TEX_NOISE".into()))];
    let said = "material A: Roughness is an image, or a value (not a TEX_NOISE node)";
    assert_eq!(wrong(&of(with(material("A", "{}"), &noise))), said);
    let lost = [("Base Color", Given::Unread("rock".into(), "no such file".into()))];
    let said = "material A: its picture rock does not read (no such file)";
    assert_eq!(wrong(&of(with(material("A", "{}"), &lost))), said);
    // (one drawn in the game's own texture has no other, and one nothing wears is not looked at)
    made(&of(with(material("A", r#"{"game_texture": "CmnTex_A_Alb"}"#), &noise)), "m");
    made(&of(with(material("B", "{}"), &noise)), "m");
}

#[test]
fn a_flat_picture_is_a_png() {
    let read = |d: &[u8]| content::assets::png::decode_rgba(d, 4096).expect("a PNG");
    let seen = read(&glb::flat_png([1, 2, 3]));
    assert_eq!((seen.width, seen.height), (4, 4));
    assert_eq!(seen.rgba, [1, 2, 3, 255].repeat(16));
    assert_eq!(read(&glb::flat_png([1, 2, 3, 4])).rgba, [1, 2, 3, 4].repeat(16));
}

/// The game reads a normal map's Y from alpha: each one written has it, a plain surface's and an author's. Without it
/// what faces up is lit as if it lay on its side, a floor black at noon.
#[test]
fn a_normal_map_is_in_the_games_channels() {
    let floor = thing("Floor", [0.0; 3], "{}").faces(["Plain", "Bumpy"].into_iter().flat_map(|m| square(m, 1.0, 0.0)));
    let materials = [material("Plain", "{}"), with(material("Bumpy", "{}"), &[("Normal", bumpy())])];
    let m = made(&scene([floor], materials, "{}"), "maps/cave");
    let maps: BTreeMap<&str, Vec<u8>> = (m.files.iter())
        .filter_map(|(p, d)| Some((p.strip_prefix("maps/cave/")?.strip_suffix("nrm.png")?, d)))
        .map(|(p, d)| (p, content::assets::png::decode_rgba(d, 4096).expect("a PNG").rgba))
        .collect();
    assert_eq!(maps.keys().copied().collect::<Vec<_>>(), ["Bumpy-", "flat-"]);
    assert_eq!(maps["flat-"], [128; 64]);
    // (leaning to +X, then up the picture)
    assert_eq!(maps["Bumpy-"], [[200, 200, 200, 127], [128, 128, 128, 55]].concat());

    // (one that is a file of the mod's is read for it, and one that is no picture is said)
    let s = Scratch::new("map-bumps");
    s.write("art/bumps.png", "no picture");
    let wears = |from: Given| {
        let floor = thing("Floor", [0.0; 3], "{}").faces(square("Bumpy", 1.0, 0.0));
        scene([floor], [with(material("Bumpy", "{}"), &[("Normal", from)])], "{}")
    };
    let mut own = wears(kept("art/bumps.png"));
    own.read_bumps(s.path()).expect("the file");
    assert!(wrong(&own).starts_with("material Bumpy: its Normal picture does not read ("), "{}", wrong(&own));
    assert!(wears(kept("art/none.png")).read_bumps(s.path()).is_err());
}

#[test]
fn a_mirrored_box_or_arrival_is_the_one_that_is_seen() {
    // (Blender says a mirrored thing as a scale below 0 on all three axes, and the turn that is left)
    for axis in ['x', 'y', 'z'] {
        let mut pool = thing("Pool", [0.0, 0.0, 5.0], r#"{"water": 1}"#).scaled([-3.0, -2.0, -1.0]);
        pool.0.turn = about(axis, 180.0);
        pool.0.bounds = Some([[-1.0; 3], [1.0, 1.0, 0.0]]);
        let floor = thing("Floor", [0.0; 3], "{}").faces(square("A", 4.0, 0.0));
        let m = made(&scene([pool, floor], [material("A", "{}")], "{}"), "m");
        let water = at(&m.doc, "collision/water/0");
        assert_eq!(at(water, "top"), &j(if axis == 'z' { "[0, 6, 0]" } else { "[0, 5, 0]" }), "{axis}");
        assert_eq!(at(water, "size"), &j("[6, 1, 4]"), "{axis}");
        let mut door = thing("Door", [0.0; 3], r#"{"entrance": 1}"#).scaled([-1.0; 3]);
        door.0.turn = about(axis, 180.0);
        let facing = if axis == 'y' { 180.0 } else { 0.0 };
        let m = made(&scene([door], [], "{}"), "m");
        assert_eq!(at(&m.doc, "entrances/0/face").as_f64(), Some(facing), "{axis}");
    }
}

#[test]
fn a_units_scale_is_said_and_not_taken() {
    let pot = || scene([thing("Pot", [1.0, 0.0, 0.0], r#"{"actor": "Obj_Pot"}"#)], [], "{}");
    let m = made(&Scene { unit: 0.01, ..pot() }, "m");
    assert_eq!(at(&m.doc, "places/0/position"), &j("[1, 0, 0]"));
    assert!(m.notes.iter().any(|n| n.contains("unit scale is 0.01")), "{:?}", m.notes);
    let m = made(&pot(), "m");
    assert!(!m.notes.iter().any(|n| n.contains("unit scale")), "{:?}", m.notes);
}

/// A file that is there and does not read is not one that is not there: nothing at all is written.
#[test]
fn what_does_not_read_is_not_written_over() {
    let floor = || thing("Floor", [0.0; 3], "{}").faces(square("Own", 4.0, 0.0));
    let source = files::Source { name: "cave.blend".into(), hash: None };
    let export = |s: &Scratch| match super::write(&scene([floor()], [], "{}"), s.path(), "maps/cave", &source, None) {
        Ok((json, ..)) => Ok(json),
        Err(super::Wrong::Run(e)) => Err(e.to_string()),
        Err(super::Wrong::Scene(why)) => panic!("a fault of the file's, not of the scene's: {why}"),
    };
    let all = |s: &Scratch| {
        let mut names = BTreeSet::new();
        for folder in ["maps", "maps/cave"] {
            let entries = std::fs::read_dir(s.path().join(folder)).expect("the folder");
            names.extend(entries.map(|e| format!("{folder}/{}", e.expect("an entry").file_name().to_string_lossy())));
        }
        names
    };
    let s = Scratch::new("map-unread");
    let json = export(&s).unwrap_or_else(|why| panic!("nothing in the way: {why}"));
    assert_eq!(json, s.path().join("maps/cave.json"));
    let written = all(&s);
    assert!(written.contains("maps/cave/flat-nrm.png"), "{written:?}");
    export(&s).unwrap_or_else(|why| panic!("its own files: {why}"));

    // (a folder of the file's name reads nowhere; a link to itself is a file's place that does not read either)
    let blocks: &[fn(&std::path::Path)] = &[
        |at| std::fs::create_dir(at).expect("a folder"),
        #[cfg(unix)]
        |at| std::os::unix::fs::symlink(at, at).expect("a link"),
        #[cfg(unix)]
        |at| std::os::unix::fs::symlink(at.with_extension("none"), at).expect("a link"),
    ];
    for block in blocks {
        for file in ["maps/cave/flat-nrm.png", "maps/cave/ground.glb", "maps/cave.json"] {
            let s = Scratch::new("map-unread");
            std::fs::create_dir_all(s.path().join("maps/cave")).expect("the folders");
            let at = s.path().join(file);
            block(&at);
            let before = all(&s);
            let why = export(&s).expect_err(file);
            assert!(why.contains(at.file_name().and_then(|n| n.to_str()).expect("a name")), "{why}");
            assert_eq!(all(&s), before, "{file}");
            assert!(at.symlink_metadata().is_ok(), "{file} is still there");
        }
    }
}

/// A .blend that does not read is said: whether the map is of it as it is now is not known.
#[test]
fn a_blend_that_does_not_read_is_said() {
    let s = Scratch::new("map-unread-blend");
    let by = files::MADE_BY;
    s.write(
        "maps/cave.json",
        format!(r#"{{"made": {{"by": "{by}", "sources": {{"cave.blend": {{"sha256": "00"}}}}}}}}"#),
    );
    let shipped = [Shipped { rel: "maps/cave.json".into(), path: s.path().join("maps/cave.json") }];
    assert_eq!(super::changed_since(s.path(), &shipped), []);
    std::fs::create_dir(s.path().join("maps/cave.blend")).expect("a folder");
    let said = super::changed_since(s.path(), &shipped);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].1.starts_with("whether maps/cave.json is of maps/cave.blend as it is now is not known: "),
        "{said:?}"
    );
}

#[test]
fn names_that_differ_by_case_are_two_files() {
    let look = |name: &str, color: Given| {
        let more = [("Base Color", color), ("Normal", kept("art/n.png")), ("Roughness", kept("art/r.png"))];
        with(material(name, "{}"), &more)
    };
    let floor = thing("Floor", [0.0; 3], "{}")
        .faces(["Wood", "wood", "WOOD", "Own", "Mine"].into_iter().flat_map(|m| square(m, 1.0, 0.0)));
    let materials = [
        look("Wood", png("one")),
        look("wood", png("two")),
        look("WOOD", png("one")),
        look("Own", png("three")),
        look("Mine", kept("maps/cave/own-alb.png")),
    ];
    let m = made(&scene([floor], materials, "{}"), "maps/cave");
    let small: BTreeSet<String> = m.files.keys().map(|f| f.to_lowercase()).collect();
    assert_eq!(small.len(), m.files.len());
    let worn = |d: &Json| {
        let skin = at(d, "skin").as_object().expect("an object");
        let g = Glb::read(&m.files[said(d, "gltf")]);
        (g.names()[0].to_owned(), skin[0].1.as_str().expect("a file").to_owned())
    };
    let worn: BTreeMap<String, String> = list(&m.doc, "models").iter().map(worn).collect();
    let of = |name: &str| String::from_utf8_lossy(&m.files[&worn[name]]).into_owned();
    assert_eq!(["Wood", "wood", "WOOD", "Own"].map(of), ["one", "two", "one", "three"]);
    // (a picture of the author's in the same folder is not written over)
    assert_eq!(worn["Mine"], "maps/cave/own-alb.png");
    assert!(!small.contains("maps/cave/own-alb.png"));
}

#[test]
fn a_picture_is_in_the_mod_or_not_on_another_drive_either() {
    let root = r"C:\mods\cave";
    assert_eq!(inside(r"C:\mods\cave\art\a.png", root, true).as_deref(), Some("art/a.png"));
    assert_eq!(inside(r"c:\Mods\cave\art\a.png", root, true).as_deref(), Some("art/a.png"));
    assert_eq!(inside("/mods/cave/..art/a.png", "/mods/cave", false).as_deref(), Some("..art/a.png"));
    for path in [r"D:\art\a.png", r"C:\mods\a.png", r"\\server\art\a.png", r"C:\mods\cave2\a.png"] {
        assert_eq!(inside(path, root, true), None, "{path}");
    }
    assert_eq!(inside("/Mods/cave/a.png", "/mods/cave", false), None);
}

/// The file after an export of `m` from `blend` where `old` was, and what is said.
fn merged(m: &Made, old: Option<&Json>, blend: &str) -> (Json, Vec<String>) {
    let source = files::Source { name: blend.into(), hash: Some(files::digest(blend.as_bytes())) };
    let (doc, said) = files::merged(&m.doc, old, &source, &m.files);
    assert_eq!(j(&files::written(&doc)), doc, "its text says another thing");
    (doc, said)
}

/// The record of an export that wrote `files`.
fn exported(files: &Files) -> Json {
    let digests = files.iter().map(|(p, d)| (p.clone(), Json::String(files::digest(d)))).collect();
    Json::Object(vec![("files".into(), Json::Object(digests))])
}

fn some(files: &[(&str, &str)]) -> Files {
    files.iter().map(|(p, d)| ((*p).to_owned(), d.as_bytes().to_vec())).collect()
}

/// What reads `files` as they are on the disk.
fn reads(files: &Files) -> impl Fn(&str) -> Option<Vec<u8>> + '_ {
    |p| files.get(p).cloned()
}

#[test]
fn only_an_export_is_replaced() {
    let floor = thing("Floor", [0.0; 3], "{}").faces(square("A", 4.0, 0.0));
    let m = made(&scene([floor], [material("A", "{}")], "{}"), "maps/cave");
    let (doc, _) = merged(&m, None, "cave.blend");
    assert_eq!(files::earlier(files::written(&doc).as_bytes(), "cave.json").expect("an export"), doc);
    // (a map its author began by hand is one to export into)
    assert!(files::earlier(br#"{"id": "Cave", "like": "SomeMap"}"#, "cave.json").is_ok());
    let doc = files::record(Some(&doc), "cave.blend").expect("its record").clone();
    let own: [&[u8]; 6] = [
        br#"{"models": [], "places": []}"#,
        br#"[{"id": "Sword"}]"#,
        br#""maps/cave/ground.glb""#,
        b"{",
        b"\xff\xfe\x00",
        b"",
    ];
    for own in own {
        let e = files::earlier(own, "data/items.json").expect_err("the author's").to_string();
        assert!(e.starts_with("data/items.json is there and no map (or no JSON): it is not replaced"), "{e}");
    }
    // (its own files as it wrote them, and none of that name it did not: changed since, or there before)
    let new: Files = m.files.keys().map(|p| (p.clone(), b"new".to_vec())).collect();
    assert_eq!(files::in_the_way(&m.files, Some(&doc), &reads(&m.files)), NOTHING);
    assert_eq!(files::in_the_way(&new, Some(&doc), &reads(&m.files)), NOTHING);
    let mut there = m.files.clone();
    there.insert("maps/cave/ground.glb".into(), b"another".to_vec());
    let listed = j(r#"{"files": ["maps/cave/ground.glb"]}"#);
    let number = j(r#"{"files": {"maps/cave/ground.glb": 1}}"#);
    for old in [Some(&doc), None, Some(&j("{}")), Some(&listed), Some(&number)] {
        assert_eq!(files::in_the_way(&m.files, old, &reads(&there)), ["maps/cave/ground.glb"], "{old:?}");
    }
    assert_eq!(files::in_the_way(&m.files, None, &|_| None), NOTHING);
}

#[test]
fn what_is_taken_away_is_the_export_befores_alone() {
    let ours =
        ["ground.glb", "navmesh.glb", "look-Wood-3_-2.glb", "flat-336699.png", "flat-rgh-128.png", "xflat-nrm.png"];
    let theirs = [
        "../../other/ground.glb",
        "../ground.glb",
        "in/ground.glb",
        r"..\..\ground.glb",
        r"a\ground.glb",
        "Own-alb.png",
        "my-ground.glb",
        "flat-/../look-1.glb",
        "flat-a/b.png",
        "ground.glb\n",
        "look-1.glb/../../x.png",
        "",
    ];
    let of =
        |names: &[&str]| -> Files { names.iter().map(|n| (format!("maps/cave/{n}"), n.as_bytes().to_vec())).collect() };
    let there = of(&[&ours[..], &theirs[..]].concat());
    let old = exported(&there);
    let none = (j("{}"), Files::new());
    let left = |new: &Files, there: &Files| files::left_over(Some(&old), &none.0, new, "maps/cave", &reads(there));
    assert_eq!(left(&none.1, &there), of(&ours).into_keys().collect::<Vec<_>>());
    assert_eq!(left(&of(&ours[1..]), &there), ["maps/cave/ground.glb"]);
    assert_eq!(files::left_over(None, &none.0, &none.1, "maps/cave", &reads(&there)), NOTHING);
    // (a picture of the author's that the scene used, by a name an export gives too, and one of ours changed since)
    let mut changed = there.clone();
    for p in ["maps/cave/flat-336699.png", "maps/cave/ground.glb"] {
        changed.insert(p.into(), b"mine".to_vec());
    }
    let kept = of(&["navmesh.glb", "look-Wood-3_-2.glb", "flat-rgh-128.png", "xflat-nrm.png"]);
    assert_eq!(left(&none.1, &changed), kept.into_keys().collect::<Vec<_>>());
    // (one that the file still names: its author kept the model that wears it)
    let named = j(r#"{"models": [{"skin": {"A": "maps/cave/flat-336699.png"}}]}"#);
    let left = files::left_over(Some(&old), &named, &none.1, "maps/cave", &reads(&there));
    assert!(left.len() == ours.len() - 1 && !left.iter().any(|p| p.ends_with("flat-336699.png")), "{left:?}");
}

#[test]
fn a_picture_of_the_authors_like_one_of_an_export_stays_theirs() {
    let path = "maps/cave/flat-336699.png";
    let theirs = some(&[(path, "blue")]);
    let read = reads(&theirs);
    // (there before the first export, which gives the same bytes: not in its way, and not its own)
    assert_eq!(files::in_the_way(&theirs, None, &read), NOTHING);
    assert_eq!(files::theirs_alike(&theirs, None, &read), [path]);
    // (so the export after, with another picture or none of that name, leaves it)
    let old = exported(&Files::new());
    assert_eq!(files::in_the_way(&some(&[(path, "red")]), Some(&old), &read), [path]);
    assert_eq!(files::left_over(Some(&old), &j("{}"), &Files::new(), "maps/cave", &read), NOTHING);
    assert_eq!(files::theirs_alike(&theirs, Some(&old), &read), [path]);
    // (one the export before wrote stays the export's, and one that is not there yet is written)
    assert_eq!(files::theirs_alike(&theirs, Some(&exported(&theirs)), &read), NOTHING);
    assert_eq!(files::theirs_alike(&theirs, None, &|_| None), NOTHING);
}

#[test]
fn a_definition_is_a_line_of_the_text() {
    let things = [thing("Pot", [0.0; 3], r#"{"actor": "Obj_Pot"}"#), thing("Mouth", [0.0; 3], r#"{"entrance": 1}"#)];
    let (doc, _) = merged(&made(&scene(things, [], r#"{"like": "SomeMap"}"#), "m"), None, "my-cave.blend");
    let text = files::written(&doc);
    let pot = r#"{"id": "Pot", "age": "none", "actor": "Obj_Pot", "position": [0, 0, 0]}"#;
    assert!(text.contains(&format!("\n  \"places\": [\n    {pot}\n  ],\n")), "{text}");
    assert!(text.contains("\n      \"my-cave.blend\": {\n        \"sha256\": "), "{text}");
    assert!(text.contains("\n          \"places/Pot\": \"") && text.ends_with("\n}\n"), "{text}");
    let keys: Vec<&str> = doc.as_object().expect("an object").iter().map(|(k, _)| &**k).collect();
    assert_eq!(keys[..3], ["$schema", "id", "like"]);
    assert_eq!(keys[3..], [&LISTS[..], &["made"]].concat());
    assert_eq!(said(&doc, "id"), "Mycave");
}

#[test]
fn an_export_keeps_what_its_author_wrote() {
    let pot = |x: f64| thing("Pot", [x, 0.0, 0.0], r#"{"actor": "Obj_Pot"}"#);
    let jar = || thing("Jar", [0.0; 3], r#"{"actor": "Obj_Jar"}"#);
    let export = |old: Option<&Json>, things: Vec<T>, own: &str| {
        merged(&made(&scene(things, [], own), "maps/cave"), old, "cave.blend")
    };
    let ids = |d: &Json, l: &str| -> Vec<String> { list(d, l).iter().map(|e| said(e, "id").to_owned()).collect() };
    let like = r#"{"like": "SomeMap"}"#;
    let (doc, notes) = export(None, vec![pot(1.0), jar()], like);
    assert_eq!(
        (said(&doc, "id"), said(&doc, "like"), ids(&doc, "places")),
        ("Cave", "SomeMap", vec!["Jar".into(), "Pot".into()])
    );
    assert!(!notes.iter().any(|n| n.contains("like")), "{notes:?}");
    assert_eq!(export(Some(&doc), vec![pot(1.0), jar()], like).0, doc);
    // (what Blender made and nobody changed is Blender's: the map it is like, one taken away)
    let (other, _) = export(Some(&doc), vec![pot(1.0)], r#"{"like": "Another"}"#);
    assert_eq!((said(&other, "like"), ids(&other, "places")), ("Another", vec!["Pot".into()]));

    // (by hand: a name, a way in from a map of the game's, a lamp, the Pot changed, another tool's record)
    let mut text = files::written(&doc);
    for (from, to) in [
        ("\"models\": []", r#""name": "The Cave", "minimap": {"pictures": []}, "models": []"#),
        ("\"entrances\": []", r#""entrances": [{"id": "Yard", "map": "SomeVillage", "position": [0, 0, 0]}]"#),
        ("\"lights\": []", r#""lights": [{"id": "Lamp", "position": [0, 1, 0]}]"#),
        (r#""position": [1, 0, 0]"#, r#""position": [1, 0, 0], "createRange": 40"#),
        (r#""made": {"#, r#""made": {"minimap": {"pictures": {}},"#),
    ] {
        assert!(text.contains(from), "{from}: {text}");
        text = text.replacen(from, to, 1);
    }
    let by_hand = j(&text);
    let same = |a: &Json, b: &Json| {
        for key in ["id", "like", "name", "minimap", "models", "places", "lights", "entrances"] {
            assert_eq!(at(a, key), at(b, key), "{key}");
        }
        assert_eq!(at(a, "made/minimap"), &j(r#"{"pictures": {}}"#));
    };
    let (again, notes) = export(Some(&by_hand), vec![pot(1.0), jar()], like);
    same(&again, &by_hand);
    assert!(!notes.iter().any(|n| n.contains("Pot")), "{notes:?}");
    // (changed in Blender too: the file's is kept, and it is said once; taken away there: kept, and said)
    let (again, notes) = export(Some(&by_hand), vec![pot(5.0), jar()], like);
    same(&again, &by_hand);
    let of_pot = |notes: &[String]| notes.iter().filter(|n| n.contains("places Pot ")).cloned().collect::<Vec<_>>();
    assert!(
        matches!(&of_pot(&notes)[..], [n] if n.contains("as you wrote it") && n.contains("delete it from the file"))
    );
    assert_eq!(of_pot(&export(Some(&again), vec![pot(5.0), jar()], like).1), NOTHING);
    let (gone, notes) = export(Some(&by_hand), vec![], like);
    assert_eq!(ids(&gone, "places"), ["Pot"]);
    assert!(matches!(&of_pot(&notes)[..], [n] if n.contains("no more in Blender, and stays")), "{notes:?}");
    // (deleted from the file: Blender's again, and said)
    let line = files::written(&again).lines().find(|l| l.contains("\"Pot\"")).expect("its line").to_owned();
    let without = files::written(&again).replace(&format!(",\n{line}"), "");
    let (again, notes) = export(Some(&j(&without)), vec![pot(5.0), jar()], like);
    assert_eq!(at(&again, "places/1/position"), &j("[5, 0, 0]"));
    assert!(
        matches!(&of_pot(&notes)[..], [n] if n.contains("taken out of the file, and is Blender's again")),
        "{notes:?}"
    );
}

#[test]
fn several_blend_files_make_one_map() {
    let export = |old: Option<&Json>, name: &str, blend: &str| {
        let pot = thing(name, [0.0; 3], r#"{"actor": "Obj_Pot"}"#);
        merged(&made(&scene([pot], [], "{}"), "maps/cave"), old, blend).0
    };
    let places = |d: &Json| list(d, "places").iter().map(|e| said(e, "id").to_owned()).collect::<Vec<_>>();
    let one = export(None, "Pot", "cave.blend");
    let two = export(Some(&one), "Jar", "upstairs.blend");
    assert_eq!(places(&two), ["Jar", "Pot"]);
    // (each takes away its own alone)
    assert_eq!(places(&export(Some(&two), "Urn", "upstairs.blend")), ["Urn", "Pot"]);
    assert_eq!(at(&two, "made/sources").as_object().map(<[_]>::len), Some(2));
    // (the same one from another folder is the same)
    let moved = export(Some(&two), "Urn", "../art/cave.blend");
    assert_eq!(places(&moved), ["Urn", "Jar"]);
    assert_eq!(at(&moved, "made/sources").as_object().map(<[_]>::len), Some(2));
}

#[test]
fn a_blend_saved_since_its_export_is_known() {
    for (folder, blend, name) in [
        ("maps", "maps/cave.blend", "cave.blend"),
        ("maps", "art/maps/cave.blend", "../art/maps/cave.blend"),
        ("", "cave.blend", "cave.blend"),
        ("maps/a", "maps/b/cave.blend", "../b/cave.blend"),
    ] {
        assert_eq!(files::from_folder(folder, blend), name);
        let (doc, _) = merged(&made(&scene([], [], "{}"), "m"), None, name);
        let json = if folder.is_empty() { "cave.json".to_owned() } else { format!("{folder}/cave.json") };
        let since = |bytes: &str| files::changed_since(&json, &doc, &reads(&some(&[(blend, bytes)])));
        assert_eq!(since("saved again"), [blend]);
        assert_eq!(since(name), NOTHING);
        assert_eq!(files::changed_since(&json, &doc, &|_| None), NOTHING);
    }
    // (one that was not in the mod, a path that leaves it, and a file nobody exported)
    for doc in [
        r#"{"made": {"sources": {"cave.blend": {"files": {}}}}}"#,
        r#"{"made": {"sources": {"../../cave.blend": {"sha256": "0"}, "C:/cave.blend": {"sha256": "0"}}}}"#,
        r#"{"id": "Cave", "like": "SomeMap"}"#,
    ] {
        assert_eq!(files::changed_since("maps/cave.json", &j(doc), &|_| Some(vec![])), NOTHING, "{doc}");
    }
}

#[test]
fn what_is_no_blend_file_or_not_there_is_refused() {
    let b = FakeBuilder::new("map-args");
    assert!(matches!(b.run(&["map"]).0, Err(Error::Usage(_))));
    assert!(matches!(b.run(&["map", "cave.glb"]).0, Err(Error::Usage(_))));
    let (r, _) = b.run(&["map", "no-such.blend"]);
    assert!(matches!(&r, Err(Error::Failed(t)) if t.contains("there is no such file")), "{r:?}");
}

/// A stand-in for Blender: its answer is `answer` (none when it is empty) and the scene it read `scene`; `asked` is
/// what it was given.
#[cfg(unix)]
fn blender(s: &Scratch, answer: &str, scene: &str) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    s.write("answer", answer);
    s.write("scene", scene);
    let text = format!(
        "#!/bin/sh\nfor last; do :; done\ncp \"$last\" '{0}/asked'\necho \"$@\" > '{0}/args'\nd=$(dirname \"$last\")\n\
         ls \"$d\" > '{0}/beside'\necho 'Blender said this'\necho MADE > \"$d/start.blend\"\n: > \"$d/meshes.bin\"\ncp '{0}/scene' \"$d/scene.json\"\n\
         [ ! -s '{0}/answer' ] || cp '{0}/answer' \"$d/result.json\"\n",
        s.path().display()
    );
    let path = s.write("blender", text);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("its mode");
    path.display().to_string()
}

/// What `mod blender new map` has built, as an export reads it back.
fn started(name: &str, size: f64) -> Scene {
    let start = start::describe(name, "outside", size);
    let materials = start.materials.iter().map(|m| material(m.name, "{}"));
    let things = start.objects.iter().map(|o| {
        let t = thing(&o.name, o.at, &o.props.to_string()).turned(o.turn[2]).scaled(o.scale);
        match &o.what {
            What::Empty { size, .. } => {
                let mut t = t;
                t.0.bounds = Some([[-size; 3], [*size; 3]]);
                t
            }
            What::Light { watts, .. } => t.lamp(|l| l.watts = *watts),
            What::Mesh(m) => t.faces(m.faces.iter().zip(&m.slots).flat_map(|(f, slot)| {
                let p = [0, 1, 2, 3].map(|k| m.points[f[k]]);
                [(m.materials[*slot], [p[0], p[1], p[2]]), (m.materials[*slot], [p[0], p[2], p[3]])]
            })),
        }
    });
    scene(things, materials, &start.scene.to_string())
}

#[test]
fn a_map_to_start_from_is_one_the_game_takes() {
    for (name, size) in [("cave", 24.0), ("a-very-long-name-for-a-map-of-mine", 16.0), ("wide_2", 200.0)] {
        let made = made(&started(name, size), &format!("maps/{name}"));
        let source = files::Source { name: format!("{name}.blend"), hash: None };
        let (doc, notes) = files::merged(&made.doc, Some(&start::back(name)), &source, &made.files);
        assert_eq!((&made.notes, &notes), (&vec![], &vec![]), "{name}");
        for list in ["entrances", "exits", "places", "lights"] {
            assert!(!self::list(&doc, list).is_empty(), "{name}: {list}");
        }
        assert_eq!(said(&doc, "entrances/1/map"), "KokiriForest");
        assert_eq!(said(&doc, "exits/0/to"), format!(":{}", said(&doc, "entrances/1/id")));
        let file = content::plan::whole::MapFile::read("maps/a.json", files::written(&doc).as_bytes());
        let file = file.expect("a map's").expect("read");
        let taken = content::plan::Content::new("test/start", "").declare_files(&[file]);
        assert_eq!((taken.made.len(), &taken.wrong), (1, &vec![]), "{name}");
    }
}

/// Link arrives on the ground, looks away from the way out, and is not in it; nothing stands on the pond.
#[test]
fn a_map_to_start_from_has_room_to_walk() {
    let doc = made(&started("cave", 16.0), "maps/cave").doc;
    assert_eq!((at(&doc, "entrances/0/position"), at(&doc, "entrances/0/face")), (&j("[0, 0, 4]"), &j("180")));
    assert_eq!((at(&doc, "exits/0/center"), at(&doc, "exits/0/size")), (&j("[0, 1.5, 6.5]"), &j("[3, 3, 1.2]")));
    assert_eq!(at(&doc, "collision/water/0/top"), &j("[4, -0.2, -4]"));
    assert_eq!(at(&doc, "places/0/position"), &j("[3, 0, 4]"));
}

/// What a scene says of its map: the base, and over it what its author picked alone.
#[test]
fn a_scene_says_what_its_map_starts_from_and_what_is_its_own() {
    let things = || [thing("Pot", [0.0; 3], r#"{"actor": "Obj_Pot"}"#)];
    let of = |props: &str| made(&scene(things(), [], props), "m").doc;
    let doc = of(r#"{"like": "inside", "age": "none", "camera": "wide"}"#);
    assert_eq!((said(&doc, "like"), said(&doc, "camera"), doc.get("age")), ("inside", "wide", None));
    assert_eq!(said(&doc, "places/0/age"), "none");
    for left in ["sky", "sound"] {
        assert!(doc.get(left).is_none(), "{left} is the base's");
    }
    // (with no base its things go in a map of the game's, and the age is theirs)
    let doc = of(r#"{"age": "adult"}"#);
    assert_eq!((doc.get("age"), said(&doc, "places/0/age")), (None, "adult"));
    for (props, why) in [
        (r#"{"like": "outside", "camera": "far"}"#, "one of wide, near"),
        (r#"{"like": "outside", "age": "adult"}"#, "Link keeps the age he comes in with"),
        (r#"{"like": "a map"}"#, "\"outside\", \"inside\", \"nothing\""),
        (r#"{"camera": "near"}"#, "no like"),
    ] {
        let bad = wrong(&scene([], [], props));
        assert!(bad.contains(why), "{props}: {bad}");
    }
}

/// From nothing: a slab, the way in and the way out, which a map needs to be entered and left.
#[test]
fn a_map_from_nothing_has_a_place_to_stand_a_way_in_and_a_way_out() {
    let start = start::describe("cave", "nothing", 24.0);
    let names: Vec<&str> = start.objects.iter().map(|o| &*o.name).collect();
    assert_eq!(names, ["Ground", "CaveArrival", "CaveWayOut"]);
    assert_eq!(start.scene, serde_json::json!({"like": "nothing"}));
}

/// (the marks of the game's own data, which `mod check` refuses, are never in a file to start from)
#[test]
fn a_file_to_start_from_says_what_its_objects_can_be_and_has_nothing_of_the_games() {
    for (kind, _) in KINDS {
        assert!(start::read_me().contains(&format!("\n    {kind} = ")), "{kind}");
    }
    for s in &content::plan::settings::SETTINGS {
        assert!(start::read_me().contains(s.about), "{}", s.key);
    }
    let start = start::describe("cave", "outside", 24.0);
    assert!(!serde_json::to_string(&start).expect("JSON").contains("longshot_"));
}

#[test]
fn a_file_to_start_from_is_of_a_kind_and_a_size() {
    let b = FakeBuilder::new("start-args");
    for args in [
        &["blender"][..],
        &["blender", "new", "map"],
        &["blender", "new", "boat", "a.blend"],
        &["blender", "open", "map", "a.blend"],
        &["blender", "new", "map", "a.json"],
        &["blender", "new", "map", "a.blend", "--size", "4"],
        &["blender", "new", "map", "a.blend", "--like", "../x"],
    ] {
        assert!(matches!(b.run(args).0, Err(Error::Usage(_))), "{args:?}");
    }
}

/// (also one that came after the look at what is there)
#[test]
fn a_new_file_is_looked_for_and_made_in_one_step() {
    let s = Scratch::new("start-create");
    let file = s.write("cave.json", "mine");
    assert!(crate::cmd::blender::start::create(&file, b"new").is_err());
    assert_eq!(std::fs::read_to_string(&file).expect("there"), "mine");
}

#[cfg(unix)]
#[test]
fn a_file_to_start_from_takes_the_place_of_nothing() {
    let s = Scratch::new("start-run");
    s.write("mod/mod.toml", "id = \"me/cave\"");
    let b = FakeBuilder::new("start-run");
    let scene = r#"{"scene": {"name": "Scene", "props": {"like": "SageRoom"}, "unit": 1}, "meshes": [], "materials": {},
        "images": {}, "blocks": [], "things": []}"#;
    let run = |file: &str, answer: &str| {
        let file = s.path().join(file).display().to_string();
        b.run(&["blender", "new", "map", &file, "--blender", &blender(&s, answer, scene)]).0
    };
    let fine = r#"{"blender": [4, 2, 0], "version": "4.2.0", "scene": "scene.json"}"#;
    let read = |n: &str| std::fs::read_to_string(s.path().join(n)).ok();

    assert!(run("mod/maps/cave.blend", fine).is_ok());
    assert_eq!(read("mod/maps/cave.blend").as_deref(), Some("MADE\n"));
    let map = j(&read("mod/maps/cave.json").expect("its JSON"));
    assert_eq!((said(&map, "id"), said(&map, "like"), said(&map, "entrances/0/id")), ("Cave", "SageRoom", "CaveBack"));

    s.write("mod/maps/a.json", "{}");
    s.write("mod/maps/b/note.txt", "mine");
    for (file, there) in [("cave.blend", "cave.blend"), ("a.blend", "a.json"), ("b.blend", "b")] {
        let r = run(&format!("mod/maps/{file}"), fine);
        let end = format!("{there} is there already: nothing was written");
        assert!(matches!(&r, Err(Error::Failed(t)) if t.ends_with(&end)), "{r:?}");
    }
    assert_eq!((read("mod/maps/a.json").as_deref(), read("mod/maps/a.blend")), (Some("{}"), None));
    // (a place that can't be looked at is not free: here its folder is a file. Blender is not even started)
    s.write("mod/file", "mine");
    std::fs::remove_file(s.path().join("asked")).expect("the run before");
    assert!(run("mod/file/a.blend", fine).is_err());
    assert_eq!((read("mod/file").as_deref(), read("asked")), (Some("mine"), None));
    // (nor is a link to nothing, which a write would go through)
    std::os::unix::fs::symlink(s.path().join("nowhere"), s.path().join("mod/maps/c.json")).expect("a link");
    assert!(matches!(run("mod/maps/c.blend", fine), Err(Error::Failed(t)) if t.contains("is there already")));
    assert_eq!((read("nowhere"), read("mod/maps/c.blend"), read("asked")), (None, None, None));
    assert!(matches!(run("none/a.blend", fine), Err(Error::Failed(t)) if t.contains("is in no mod's folder")));
    // (nothing stays of a run that fails, so that it can be run again)
    for answer in ["", r#"{"blender": [4, 2, 0], "fault": "no such thing"}"#, r#"{"blender": [3, 6, 0]}"#] {
        assert!(matches!(run("mod/maps/new.blend", answer), Err(Error::Failed(_))));
        assert_eq!((read("mod/maps/new.blend"), read("mod/maps/new.json")), (None, None));
    }
}

#[cfg(unix)]
#[test]
fn blender_reads_the_scene_and_the_map_is_written() {
    let s = Scratch::new("map-run");
    s.write("mod/mod.toml", "id = \"me/cave\"");
    let file = s.write("mod/maps/cave.blend", "BLENDER").display().to_string();
    let b = FakeBuilder::new("map-run");
    let scene = |props: &str, keys: &str| {
        format!(
            r#"{{"scene": {{"name": "Scene", "props": {{}}, "unit": 1}}, "meshes": [], "materials": {{}}, "images": {{}},
            "blocks": [{{"kind": "meshes", "name": "House", "keys": [{keys}]}}], "things": [{{"name": "Pot", "type":
            "EMPTY", "props": {props}, "matrix": [[1,0,0,2],[0,1,0,0],[0,0,1,0],[0,0,0,1]], "normals":
            [[1,0,0],[0,1,0],[0,0,1]], "at": [2,0,0], "turn": [[1,0,0],[0,1,0],[0,0,1]], "scale": [1,1,1], "bounds": null,
            "size": 1, "mesh": null, "slots": [], "lamp": null, "instance": null}}]}}"#
        )
    };
    let run = |answer: &str, scene: &str| b.run(&["map", &file, "--blender", &blender(&s, answer, scene)]);
    let fine = r#"{"blender": [4, 2, 0], "version": "4.2.0", "scene": "scene.json"}"#;
    let pot = scene(r#"{"actor": "Obj_Pot"}"#, "");

    let (r, text) = run(fine, &pot);
    assert!(r.is_ok(), "{r:?}");
    assert!(text.contains("note: no mesh is solid") && text.contains("cave.json: 1 places"), "{text}");
    let read = |n: &str| std::fs::read_to_string(s.path().join(n)).expect("a file");
    let asked: serde_json::Value = serde_json::from_str(&read("asked")).expect("JSON");
    assert!(asked["keep"].as_str().is_some_and(|k| k.ends_with("mod")) && asked["result"].is_string(), "{asked}");
    assert!(read("args").starts_with("--background --factory-startup --disable-autoexec "), "{}", read("args"));
    assert!(read("beside").contains("scene.py"), "{}", read("beside"));
    let map = read("mod/maps/cave.json");
    assert_eq!(at(&j(&map), "places/0/position"), &j("[2, 0, 0]"));
    // (the Blender file's own bytes, to see that it was saved since)
    assert_eq!(at(&j(&map), "made/sources/cave.blend/sha256").as_str(), Some(&*files::digest(b"BLENDER")), "{map}");

    let failed = |r: Result<()>| match r {
        Err(Error::Failed(t)) => t,
        r => panic!("{r:?}"),
    };
    let said = failed(run(fine, &scene(r#"{"actor": 1, "entrance": 1}"#, "")).0);
    assert!(said.contains("cave.blend is not exported:\n  Pot: it is actor and entrance"), "{said}");
    let said = failed(run(fine, &scene("{}", r#""longshot_catalog""#)).0);
    assert!(said.contains("the game's own data is in this file") && said.ends_with(": House (meshes)"), "{said}");
    let said = failed(run(r#"{"blender": [3, 6, 0], "version": "3.6.0", "fault": "no such thing"}"#, "").0);
    assert!(said.ends_with("Blender 3.6.0 is too old: 4.2 or later"), "{said}");
    let said = failed(run(r#"{"blender": [4, 2, 0], "fault": "Traceback:\n  line 1"}"#, "").0);
    assert!(said.contains("Traceback:\n    line 1"), "{said}");
    // (Blender stopped before the script answered: the end of what it said)
    assert!(failed(run("", "").0).contains("Blender said this"));
    assert_eq!(read("mod/maps/cave.json"), map, "nothing is written by a run that fails");
    // (one that is not an export is the author's)
    s.write("mod/maps/cave.json", "[]");
    assert!(failed(run(fine, &pot).0).contains("cave.json is there and no map"));
    assert_eq!(read("mod/maps/cave.json"), "[]");
}
