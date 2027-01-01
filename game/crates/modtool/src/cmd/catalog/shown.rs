//! What Blender is told of a catalog: `blender.json`, written at the end of every run. Which file is whose, and the box
//! each model is in: the stand-ins' script (`blender/stand_ins.py`) reads it and no other list of the catalog.
//!
//! - `actors`: an actor to its model's `file` and its `box`, two corners in Blender's axes (`null`: nothing of it is
//!   drawn; none for a file that does not read, and Blender says why when it is shown). A model of `--take` has another
//!   name than its actors': the list says whose it is.
//! - `textures`: a texture to its file. A file that is not there is in neither.
//! - `measured`, this file's own: each model's box, and what its file was then.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Map, Value, json};

use super::{Folder, kind, own_file};
use crate::error::Result;

pub(super) const FILE: &str = "blender.json";

type Files = BTreeMap<String, String>;

/// Writes what Blender is told of the catalog in `folder`, whose index is `index`.
pub(super) fn write(folder: &Folder, index: &Value) -> Result<()> {
    let list = || std::fs::read_to_string(folder.path(kind::LIST_FILE)).unwrap_or_default();
    let (mut actors, mut textures) = files(index, list);
    for all in [&mut actors, &mut textures] {
        all.retain(|_, f| own_file(f) && folder.path(f).is_file());
    }
    let was = std::fs::read(folder.path(FILE)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let was = was.unwrap_or_default();
    let mut measured = Map::new();
    for file in actors.values().collect::<BTreeSet<_>>() {
        let path = folder.path(file);
        let (of, old) = (stamp(&path), &was["measured"][file]);
        // (measured once: a catalog may have thousands)
        let now = if of.is_some() && old["of"].as_str() == of.as_deref() {
            old.clone()
        } else if let Ok(corners) = measure(&path) {
            json!({"box": corners, "of": of})
        } else {
            continue;
        };
        measured.insert(file.clone(), now);
    }
    let whole = |file: &String| match measured.get(file) {
        Some(m) => json!({"file": file, "box": m["box"]}),
        None => json!({"file": file}),
    };
    let actors: Map<String, Value> = actors.iter().map(|(a, file)| (a.clone(), whole(file))).collect();
    let doc = json!({"actors": actors, "textures": textures, "measured": measured});
    folder.put(FILE, kind::noted(&doc).as_bytes())
}

/// The files of each actor and of each texture, by the index and, for what was picked from it, by the list. A row that
/// does not read is passed over.
fn files(index: &Value, list: impl FnOnce() -> String) -> (Files, Files) {
    let of = |section: &str| index[section].as_object().into_iter().flatten();
    let mut actors: Files =
        of("actors").filter_map(|(a, v)| Some((a.clone(), v["file"].as_str()?.to_owned()))).collect();
    let mut textures: Files = of("textures").filter_map(|(t, f)| Some((t.clone(), f.as_str()?.to_owned()))).collect();
    let taken: BTreeSet<&str> =
        of("taken").map(|(k, _)| k.as_str()).filter(|k| k.starts_with("model:") || k.starts_with("texture:")).collect();
    if taken.is_empty() {
        return (actors, textures);
    }
    for line in list().lines() {
        let row = serde_json::from_str(line).ok().and_then(|v: Value| kind::Row::of(&v));
        let Some((of, row)) = row.filter(|(of, r)| taken.contains(format!("{of}:{}", r.name).as_str())) else {
            continue;
        };
        let Some(file) = row.files.first() else { continue };
        let (all, users) = if of == "texture" { (&mut textures, vec![row.name]) } else { (&mut actors, row.used) };
        for user in users {
            all.entry(user).or_insert_with(|| file.clone());
        }
    }
    (actors, textures)
}

/// What a file is known again by: its size and when it was written.
fn stamp(path: &Path) -> Option<String> {
    let at = std::fs::metadata(path).ok()?;
    let time = at.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{}:{}", at.len(), time.as_nanos()))
}

/// The corners of the box a model of the catalog is in, in Blender's axes (Z up); None when nothing of it is drawn.
/// Only the points its faces use count, as in Blender: a game's model has others. (Our models' meshes are never moved by
/// their node, and one with bones stands as its points are.)
fn measure(path: &Path) -> std::result::Result<Option<[f64; 6]>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (doc, data) = content::assets::gltf::glb(&bytes).map_err(|e| e.to_string())?;
    let doc: Value = serde_json::from_slice(doc).map_err(|e| e.to_string())?;
    let data = data.unwrap_or_default();
    let all = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut ends: Option<[f64; 6]> = None;
    for part in all(&doc["meshes"]).iter().flat_map(|m| all(&m["primitives"])) {
        let points = Items::of(&doc, data, &part["attributes"]["POSITION"], 5126, 12).ok_or("its points")?;
        let faces = Items::of(&doc, data, &part["indices"], 5125, 4).ok_or("its faces")?;
        for i in 0..faces.count {
            let word = |item: &[u8], k: usize| item[4 * k..][..4].try_into().unwrap_or_default();
            let at = faces.get(i).map(|f| u32::from_le_bytes(word(f, 0))).and_then(|at| usize::try_from(at).ok());
            let point = at.filter(|at| *at < points.count).and_then(|at| points.get(at)).ok_or("a face's point")?;
            let [x, y, z] = [0, 1, 2].map(|k| f64::from(f32::from_le_bytes(word(point, k))));
            let p = [x, -z, y];
            let e = ends.get_or_insert([p[0], p[1], p[2], p[0], p[1], p[2]]);
            for k in 0..3 {
                e[k] = e[k].min(p[k]);
                e[k + 3] = e[k + 3].max(p[k]);
            }
        }
    }
    Ok(ends)
}

/// The items of an accessor, each of `size` bytes.
struct Items<'a> {
    data: &'a [u8],
    size: usize,
    stride: usize,
    count: usize,
}

impl<'a> Items<'a> {
    fn of(doc: &Value, data: &'a [u8], accessor: &Value, kind: u64, size: usize) -> Option<Self> {
        let number = |v: &Value| usize::try_from(v.as_u64()?).ok();
        let a = doc["accessors"].get(number(accessor)?)?;
        let view = doc["bufferViews"].get(number(&a["bufferView"])?)?;
        let start = number(&view["byteOffset"]).unwrap_or(0).checked_add(number(&a["byteOffset"]).unwrap_or(0))?;
        let stride = number(&view["byteStride"]).unwrap_or(size);
        let right = a["componentType"].as_u64() == Some(kind);
        right.then_some(Self { data: data.get(start..)?, size, stride, count: number(&a["count"])? })
    }

    fn get(&self, i: usize) -> Option<&'a [u8]> {
        self.data.get(i.checked_mul(self.stride)?..)?.get(..self.size)
    }
}

#[cfg(test)]
mod tests {
    use content::assets::bfres_read::{Material, Model, Primitive};

    use super::*;
    use crate::testing::Scratch;

    /// A model of one shape, its one face over the first three of its points.
    fn model(points: &[[f32; 3]]) -> Vec<u8> {
        let shape = Primitive {
            positions: points.to_vec(),
            normals: vec![[0.0, 0.0, 1.0]; points.len()],
            uvs: vec![[0.0, 0.0]; points.len()],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let materials = vec![Material { name: "Mt".into(), textures: vec!["Pot_Alb".into()] }];
        super::super::glb("Pot", &Model { materials, primitives: vec![shape], ..Default::default() }, &[])
    }

    fn told(v: &Scratch, index: &Value) -> Value {
        let folder = Folder::open(&v.path().join("out")).expect("its folder");
        write(&folder, index).expect("written");
        serde_json::from_slice(&std::fs::read(folder.path(FILE)).expect("it")).expect("JSON")
    }

    #[test]
    fn what_was_picked_is_found_by_the_actors_that_use_it() {
        let v = Scratch::new("shown-picked");
        for f in ["models/Pot.glb", "model-files/Fake.Crab.glb", "textures/Wood_Alb.png", "textures/Sand_Alb.png"] {
            v.write(&format!("out/game/{f}"), "");
        }
        let row = |kind: &str, name: &str, used: &[&str], file: &str| {
            json!({"kind": kind, "name": name, "used": used, "files": [file]}).to_string()
        };
        let rows = [
            kind::noted(&json!({"list": 1})),
            "{".to_owned(),
            r#"{"kind": "model", "name": "Empty", "used": ["Empty"], "files": []}"#.to_owned(),
            row("model", "Fake.Crab", &["Crab", "Crab_Red", "Pot"], "game/model-files/Fake.Crab.glb"),
            row("model", "Fake.Gull", &["Gull"], "game/model-files/Fake.Gull.glb"),
            row("texture", "Sand_Alb", &["Pot"], "game/textures/Sand_Alb.png"),
            row("texture", "Mud_Alb", &[], "game/textures/Wood_Alb.png"),
        ];
        v.write("out/list.jsonl", rows.join("\n"));
        let index = json!({
            "actors": {"Pot": {"file": "game/models/Pot.glb"}, "Ghost": {"model": null}, "Odd": 3,
                "Gone": {"file": "game/models/Gone.glb"}, "Out": {"file": "../secret.glb"}},
            "textures": {"Wood_Alb": "game/textures/Wood_Alb.png"},
            "taken": {"model:Fake.Crab": {}, "model:Fake.Gull": {}, "model:Empty": {}, "texture:Sand_Alb": {},
                "sound:Tide": {}}});
        let told = told(&v, &index);
        let crab = "game/model-files/Fake.Crab.glb";
        let pot = "game/models/Pot.glb";
        assert_eq!(told["actors"], json!({"Crab": {"file": crab}, "Crab_Red": {"file": crab}, "Pot": {"file": pot}}));
        let textures = json!({"Sand_Alb": "game/textures/Sand_Alb.png", "Wood_Alb": "game/textures/Wood_Alb.png"});
        assert_eq!(told["textures"], textures, "what was picked alone");
        assert!(crate::gamedata::is_game_data(&v.path().join("out").join(FILE)), "no mod holds it");
    }

    #[test]
    fn a_models_box_is_that_of_the_points_its_faces_use() {
        let v = Scratch::new("shown-box");
        let triangle = [[0.0, 0.0, -1.0], [2.0, 0.0, 0.0], [0.0, 3.0, 0.5]];
        v.write("out/game/models/Pot.glb", model(&[triangle[0], triangle[1], triangle[2], [90.0, 90.0, 90.0]]));
        v.write("out/game/models/Fade.glb", super::super::glb("Fade", &Model::default(), &[]));
        v.write("out/game/models/Torn.glb", &model(&triangle)[..200]);
        let file = |a: &str| json!({"file": format!("game/models/{a}.glb")});
        let index = json!({"actors": {"Pot": file("Pot"), "Fade": file("Fade"), "Torn": file("Torn")}});
        let first = told(&v, &index);
        let of = |told: &Value, a: &str| told["actors"][a].clone();
        assert_eq!(of(&first, "Pot")["box"], json!([0.0, -0.5, 0.0, 2.0, 1.0, 3.0]), "Z up, without the far point");
        assert_eq!(of(&first, "Fade"), json!({"file": "game/models/Fade.glb", "box": null}), "nothing of it is drawn");
        assert_eq!(of(&first, "Torn"), json!({"file": "game/models/Torn.glb"}), "Blender says what is wrong with it");

        // (not measured again while the file is the same)
        let text = std::fs::read_to_string(v.path().join("out").join(FILE)).expect("it");
        v.write(&format!("out/{FILE}"), text.replace("3.0]", "7.0]"));
        assert_eq!(of(&told(&v, &index), "Pot")["box"][5], 7.0);
        v.write("out/game/models/Pot.glb", model(&triangle));
        assert_eq!(of(&told(&v, &index), "Pot")["box"][5], 3.0);
    }
}
