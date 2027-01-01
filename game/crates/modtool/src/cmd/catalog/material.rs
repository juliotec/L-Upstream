//! How the game's models are drawn: each `material` of each model, and each `shader` with the options its materials set.
//! A mod wears a material by name (`content.model`'s `from` and `wears`); it can't set a shader's options, so an option
//! is found here by the materials that have it. The settings' values are read again when a material is picked.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use content::assets::bfres;
use content::assets::material_read::{self, Names, Param, Shading};
use content::plan::{game_name_ok, names_a_word};
use serde_json::{Map, Value, json};

use super::kind::{Game, Kind, Row, To, file, noted};

/// The materials.
pub(crate) struct Materials;
/// The shaders, and each of their options.
pub(crate) struct Shaders;

const FOLDER: (&str, &str) = ("game/materials", ".json");
const END: &str = ".bfres.zs";
/// The file of the words the options and parameters are named by.
const WORDS: &str = "Shader/ExternalBinaryString.bfres.zs";
/// The most models a shader's row names.
const EXAMPLES: usize = 24;

/// One pass over the game's models, for both kinds.
#[derive(Default)]
pub(crate) struct Scan {
    /// Each shader, `archive/shader`, and how many materials it draws.
    shaders: Vec<(String, usize)>,
    /// Each value of an option a material sets: the shader's place, the option, the value; and how many set it.
    settings: Vec<(usize, String, String, usize)>,
    materials: Vec<Found>,
    /// The models that don't read, and the materials of the others that don't: the file, the entry's name, why.
    unread: Vec<(String, String, String)>,
}

struct Found {
    from: String,
    name: String,
    shader: Option<usize>,
    /// Places in [`Scan::settings`].
    settings: Vec<u32>,
    pictures: Vec<String>,
    how: String,
}

fn model_of(from: &str) -> &str {
    from.strip_prefix("Model/").and_then(|n| n.strip_suffix(END)).unwrap_or(from)
}

/// The words, or none when the game's file of them doesn't read: a setting then has its hash for a name.
fn words(game: &mut Game<'_>) -> Rc<Names> {
    if let Some(names) = &game.words {
        return Rc::clone(names);
    }
    let names = Rc::new(game.reader.read(WORDS).ok().and_then(|b| Names::read(&b).ok()).unwrap_or_default());
    game.words = Some(Rc::clone(&names));
    names
}

/// The textures that one material alone of a model names. None when a material of it doesn't read: it may name any.
fn own_pictures(all: &[Option<Shading>]) -> HashSet<&str> {
    let mut by: HashMap<&str, (usize, bool)> = HashMap::new();
    for (i, m) in all.iter().enumerate() {
        let Some(m) = m else { return HashSet::new() };
        for (_, t) in &m.pictures {
            let first = by.entry(t).or_insert((i, true));
            first.1 &= first.0 == i;
        }
    }
    by.into_iter().filter(|(_, (_, alone))| *alone).map(|(t, _)| t).collect()
}

/// The line that wears material `i` of a model: `wears` finds a shape by a texture its material names, the first that
/// does, so only a texture no other material names (`own`) will do. Empty when there is none, when no shape has the
/// material, or when `content.model` takes no such name.
fn how(model: &str, shapes: &[usize], own: &HashSet<&str>, m: &Shading, i: usize) -> String {
    let own = m.pictures.iter().map(|p| p.1.as_str()).find(|t| own.contains(t) && game_name_ok(t));
    let line =
        |wears: &str| format!("model({{ id: \"<Yours>\", gltf: \"models/<yours>.glb\", from: \"{model}\"{wears} }})");
    let (a, b) = model.split_once('.').unwrap_or((model, model));
    match own {
        _ if !shapes.contains(&i) || !game_name_ok(a) || !game_name_ok(b) || names_a_word(model) => String::new(),
        _ if shapes.len() == 1 => line(""),
        Some(t) => line(&format!(", wears: \"{t}\"")),
        None => String::new(),
    }
}

fn scan(game: &mut Game<'_>) -> Rc<Scan> {
    if let Some(s) = &game.shading {
        return Rc::clone(s);
    }
    let names = words(game);
    let mut s = Scan::default();
    let mut shader_at: HashMap<String, usize> = HashMap::new();
    let mut setting_at: HashMap<(usize, String, String), u32> = HashMap::new();
    let files = game.reader.under("Model").into_iter();
    for from in files.filter(|f| f.ends_with(END) && !model_of(f).ends_with(".anim")) {
        let read = game.reader.read(&from).map_err(|e| e.to_string());
        let read = read.and_then(|b| {
            let all = material_read::read(&b, &names).map_err(|e| e.to_string())?;
            // (a model whose shapes don't read has its materials listed still, with no line that wears one)
            Ok((all, bfres::shapes(&b).unwrap_or_default()))
        });
        let (all, shapes) = match read {
            Ok(read) => read,
            Err(why) => {
                let name = model_of(&from).to_owned();
                s.unread.push((from, name, format!("not read: {why}")));
                continue;
            }
        };
        let shapes: Vec<usize> = shapes.iter().map(|x| x.material).collect();
        let mut read = Vec::with_capacity(all.len());
        for (name, m) in all {
            read.push(match m {
                Ok(m) => Some(m),
                Err(why) => {
                    s.unread.push((from.clone(), format!("{}/{name}", model_of(&from)), format!("not read: {why}")));
                    None
                }
            });
        }
        let own = own_pictures(&read);
        for (i, m) in read.iter().enumerate().filter_map(|(i, m)| Some((i, m.as_ref()?))) {
            let shader = m.shader.as_ref().map(|(archive, shader)| {
                let name = format!("{archive}/{shader}");
                let at = *shader_at.entry(name.clone()).or_insert_with(|| {
                    s.shaders.push((name, 0));
                    s.shaders.len() - 1
                });
                s.shaders[at].1 += 1;
                at
            });
            let mut settings = Vec::new();
            for (option, value) in &m.options {
                let Some(shader) = shader else { break };
                let at = *setting_at.entry((shader, option.clone(), value.clone())).or_insert_with(|| {
                    s.settings.push((shader, option.clone(), value.clone(), 0));
                    u32::try_from(s.settings.len() - 1).unwrap_or(u32::MAX)
                });
                if let Some(x) = s.settings.get_mut(at as usize) {
                    x.3 += 1;
                    settings.push(at);
                }
            }
            let mut pictures: Vec<String> = m.pictures.iter().map(|p| p.1.clone()).collect();
            pictures.sort();
            pictures.dedup();
            let how = how(model_of(&from), &shapes, &own, m, i);
            s.materials.push(Found { from: from.clone(), name: m.name.clone(), shader, settings, pictures, how });
        }
    }
    let s = Rc::new(s);
    game.shading = Some(Rc::clone(&s));
    s
}

impl Scan {
    /// The value most materials give each option: the shader's place and the option to the value.
    fn usual(&self) -> HashMap<(usize, &str), &str> {
        let mut most: HashMap<(usize, &str), (&str, usize)> = HashMap::new();
        for (shader, option, value, n) in &self.settings {
            let have = most.entry((*shader, option.as_str())).or_insert((value.as_str(), *n));
            if (*n, have.0) > (have.1, value.as_str()) {
                *have = (value.as_str(), *n);
            }
        }
        most.into_iter().map(|(k, v)| (k, v.0)).collect()
    }
}

impl Kind for Materials {
    fn name(&self) -> &'static str {
        "material"
    }

    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &[FOLDER]
    }

    fn writer(&self) -> u32 {
        1
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let s = scan(game);
        let usual = s.usual();
        let mut rows: Vec<Row> = Vec::with_capacity(s.materials.len() + s.unread.len());
        for m in &s.materials {
            let model = model_of(&m.from);
            let name = format!("{model}/{}", m.name);
            let files = vec![file(FOLDER.0, &name, FOLDER.1)];
            let mut row = Row {
                files,
                from: m.from.clone(),
                used: vec![model.to_owned()],
                how: m.how.clone(),
                name,
                ..Row::default()
            };
            if let Some(at) = m.shader {
                row.about.insert("shader".to_owned(), json!(s.shaders[at].0));
            }
            let settings = m.settings.iter().filter_map(|at| s.settings.get(*at as usize));
            let unusual = settings
                .filter(|(shader, option, value, _)| usual.get(&(*shader, option.as_str())) != Some(&value.as_str()));
            let unusual: Vec<String> = unusual.map(|(_, option, value, _)| format!("{option}={value}")).collect();
            row.about.insert("unusual".to_owned(), json!(unusual));
            row.about.insert("pictures".to_owned(), json!(m.pictures));
            rows.push(row);
        }
        rows.extend(s.unread.iter().map(|(from, name, why)| Row {
            name: name.clone(),
            from: from.clone(),
            unread: Some(why.clone()),
            ..Row::default()
        }));
        Ok(rows)
    }

    fn size(&self, _: &mut Game<'_>, _: &Row) -> Result<u64, String> {
        // (about 200 options and 170 parameters, a line each)
        Ok(12 << 10)
    }

    fn brings(&self) -> Option<&'static str> {
        Some("texture")
    }

    fn brought(&self, _: &mut Game<'_>, row: &Row) -> Result<Vec<String>, String> {
        Ok(row.about.get("pictures").map(super::kind::texts).unwrap_or_default())
    }

    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> Result<(), String> {
        let names = words(game);
        let b = game.file(&row.from)?;
        let all = material_read::read(&b, &names).map_err(|e| format!("not read: {e}"))?;
        let model = model_of(&row.from);
        let name = row.name.strip_prefix(model).and_then(|n| n.strip_prefix('/')).unwrap_or_default();
        let m = all.into_iter().find(|m| m.0 == name).ok_or("its model has it no more")?.1;
        let m = m.map_err(|e| format!("not read: {e}"))?;
        let texts = |all: &[(String, String)]| all.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<Map<_, _>>();
        let params: Map<String, Value> = m.params.iter().map(|(k, v)| (k.clone(), value(v))).collect();
        let shader = m.shader.as_ref().map(|(archive, shader)| format!("{archive}/{shader}"));
        let doc = json!({"material": m.name, "model": model, "shader": shader, "pictures": texts(&m.pictures),
            "options": texts(&m.options), "params": params});
        to.put(&row.files[0], noted(&doc).as_bytes())
    }
}

/// A parameter's value, to read.
fn value(p: &Param) -> Value {
    match p {
        Param::Int(n) => json!(n),
        Param::UInt(n) => json!(n),
        Param::Float(n) => json!(n),
        Param::Float3(n) => json!(n),
        Param::Float4(n) => json!(n),
        Param::Texture(mode, [sx, sy, turn, x, y]) => {
            json!({"mode": mode, "scale": [sx, sy], "rotate": turn, "move": [x, y]})
        }
        Param::Other(ty) => json!({"unknownType": ty}),
    }
}

impl Kind for Shaders {
    fn name(&self) -> &'static str {
        "shader"
    }

    /// (none: what is known of a shader is in its rows)
    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    fn owns(&self, row: &Row) -> bool {
        row.files.is_empty()
    }

    /// (nothing of it is taken, and its name is a common word)
    fn needed(&self, _: &Row, _: &super::needs::Needs) -> bool {
        false
    }

    fn writer(&self) -> u32 {
        1
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let s = scan(game);
        // (the first material that has each setting, one a mod can wear when there is one)
        let mut example: Vec<Option<&Found>> = vec![None; s.settings.len()];
        let mut rows: Vec<Row> = s
            .shaders
            .iter()
            .map(|(name, n)| {
                let mut row = Row { name: name.clone(), from: WORDS.to_owned(), ..Row::default() };
                row.about.insert("materials".to_owned(), json!(n));
                row
            })
            .collect();
        for m in &s.materials {
            for at in &m.settings {
                if let Some(e) = example.get_mut(*at as usize)
                    && e.is_none_or(|e| e.how.is_empty() && !m.how.is_empty())
                {
                    *e = Some(m);
                }
            }
            let Some(row) = m.shader.and_then(|at| rows.get_mut(at)) else { continue };
            let model = model_of(&m.from);
            if row.used.len() < EXAMPLES && row.used.last().is_none_or(|u| u != model) {
                row.used.push(model.to_owned());
            }
            if row.how.is_empty() {
                row.how.clone_from(&m.how);
            }
        }
        let mut options: BTreeMap<(usize, &str), Map<String, Value>> = BTreeMap::new();
        for ((shader, option, value, n), e) in s.settings.iter().zip(&example) {
            let e = e.map(|m| format!("{}/{}", model_of(&m.from), m.name));
            options
                .entry((*shader, option.as_str()))
                .or_default()
                .insert(value.clone(), json!({"materials": n, "example": e}));
        }
        for ((shader, option), values) in options {
            let mut row =
                Row { name: format!("{}/{option}", s.shaders[shader].0), from: WORDS.to_owned(), ..Row::default() };
            row.about.insert("values".to_owned(), Value::Object(values));
            row.about.insert("set".to_owned(), json!("not by a mod: wear a material that has the value"));
            rows.push(row);
        }
        Ok(rows)
    }

    fn size(&self, _: &mut Game<'_>, _: &Row) -> Result<u64, String> {
        Ok(0)
    }

    fn write(&self, _: &mut Game<'_>, _: &Row, _: &mut To<'_>) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use content::assets::bfres::make as model;
    use content::assets::material_read::make;
    use serde_json::{Value, json};

    use super::super::tests::{fake_game, fake_mod};
    use super::*;
    use crate::testing::{FakeBuilder, Scratch};

    fn drawn(name: &str, pictures: &[&str]) -> Shading {
        let pictures = pictures.iter().map(|p| ("_a0".to_owned(), (*p).to_owned())).collect();
        Shading { name: name.to_owned(), pictures, ..Shading::default() }
    }

    fn line(model: &str, shapes: &[usize], all: &[Shading], i: usize) -> String {
        let read: Vec<_> = all.iter().cloned().map(Some).collect();
        how(model, shapes, &own_pictures(&read), &all[i], i)
    }

    #[test]
    fn the_line_that_wears_a_material_names_a_picture_only_it_has() {
        let all = [drawn("Mt_A", &["Both_Alb", "A_Alb"]), drawn("Mt_B", &["Both_Alb"]), drawn("Mt_C", &["C_Alb"])];
        assert!(line("F.Pot", &[0, 1], &all, 0).contains("from: \"F.Pot\", wears: \"A_Alb\""));
        assert_eq!(line("F.Pot", &[0, 1], &all, 1), "", "another material has its only picture");
        assert_eq!(line("F.Pot", &[0, 1], &all, 2), "", "no shape has it");
        assert!(line("F.Pot", &[1], &all, 1).ends_with("from: \"F.Pot\" })"), "the model's one shape");
        // (one of its materials doesn't read: what it names is not known)
        let read: Vec<_> = all.iter().cloned().map(Some).chain([None]).collect();
        assert!(own_pictures(&read).is_empty() && own_pictures(&read[..3]).len() == 2);
    }

    /// A name `content.model` refuses is in no line.
    #[test]
    fn a_line_names_only_what_a_mod_may_name() {
        let long = "A".repeat(64);
        let all = [drawn("Mt_A", &["A-Alb", &long]), drawn("Mt_B", &["B-Alb", "B_Alb"])];
        assert_eq!(line("F.Pot", &[0, 1], &all, 0), "", "its pictures' names are refused");
        assert!(line("F.Pot", &[0, 1], &all, 1).contains("wears: \"B_Alb\""));
        for model in ["F-1.Pot", "F.Pot.2", "F.M0123abcd_Pot", &long] {
            assert_eq!(line(model, &[1], &all, 1), "", "{model}");
        }
    }

    /// The lines hold in the mod tools' own code: the mesh goes in the shape they name, and a line left out is one it
    /// refuses.
    #[test]
    fn a_line_is_given_where_the_game_model_takes_a_mesh() {
        let shape = |name: &'static str, material: u16| model::MadeShape {
            name,
            material,
            bone: 0,
            vertices: 3,
            skin: 0,
            lods: &[3],
            skinned: &[],
        };
        let made = model::bfres("Pot", "Fake.Pot", &["Pot_Alb"], &["Root"], 0);
        let one = model::with_shapes(made.clone(), "Mt", &[shape("Body", 0)]);
        let two = model::with_shapes(made, "Mt", &[shape("Body", 0), shape("Lid", 0)]);
        let of =
            |b: &[u8]| -> Vec<usize> { bfres::shapes(b).expect("its shapes").iter().map(|s| s.material).collect() };
        assert_eq!((of(&one), of(&two)), (vec![0], vec![0, 0]));
        let all = [drawn("Mt", &["Pot_Alb"])];
        assert!(!line("Fake.Pot", &of(&one), &all, 0).contains("wears"));
        assert!(line("Fake.Pot", &of(&two), &all, 0).contains("wears: \"Pot_Alb\""));
    }

    #[test]
    fn a_material_and_its_shader_are_listed_and_its_values_written_when_picked() {
        let v = Scratch::new("catalog-materials");
        fake_game(&v, "game", &["Obj_Fake_Bad"]);
        let zs = |b: &[u8]| build_assets::zs::compress(b);
        v.write("game/romfs/Shader/ExternalBinaryString.bfres.zs", zs(&make::names()));
        v.write("game/romfs/Model/Fake.Stone.bfres.zs", zs(&make::model()));
        v.write("game/romfs/Model/Fake.Stone.anim.bfres.zs", zs(&make::model()));
        let m = fake_mod(&v);
        let mut b = FakeBuilder::new("catalog-materials");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let dir = out.to_string_lossy().into_owned();
        let run = |args: &[&str]| b.run(&[&["catalog", &*m, "--out", &*dir][..], args].concat());

        let (r, text) = run(&["--list", "--kinds", "material,shader"]);
        assert!(r.is_ok() && text.contains("material: 2, 1 can't be read"), "{text}");
        let list = std::fs::read_to_string(out.join("list.jsonl")).expect("the list");
        let row = |name: &str| -> Value {
            let of = |l: &str| serde_json::from_str::<Value>(l).ok().filter(|r| r["name"] == name);
            list.lines().find_map(of).unwrap_or_else(|| panic!("no {name} in {list}"))
        };
        let stone = row("Fake.Stone/Mt_Stone");
        assert_eq!(stone["about"], json!({"shader": "Model/model", "unusual": [], "pictures": ["Stone_Alb"]}));
        assert_eq!(row("Model/model")["about"]["materials"], 1);
        let wet = row("Model/model/wet");
        assert_eq!(wet["about"]["values"], json!({"true": {"materials": 1, "example": "Fake.Stone/Mt_Stone"}}));
        assert_eq!(wet["how"], Value::Null, "a mod can't set it");
        assert!(row("Fake.Obj_Fake_Bad")["unread"].as_str().is_some_and(|w| w.starts_with("not read")));
        assert!(!list.contains("Stone.anim"), "a file of motions has no materials: {list}");
        let read = |r: &Value| Row {
            name: r["name"].as_str().unwrap_or_default().to_owned(),
            files: super::super::kind::texts(&r["files"]),
            ..Row::default()
        };
        assert!(Materials.owns(&read(&stone)) && Shaders.owns(&read(&wet)), "their rows are kept by the next run");
        assert!(!Shaders.owns(&read(&stone)), "a shader has no file");

        let (r, text) = run(&["--take", "material:Fake.Stone/*,shader:Model/model/wet"]);
        assert!(r.is_ok() && text.contains("wrote 1 (") && text.contains("1 have no file to write"), "{text}");
        let file =
            std::fs::read_dir(out.join("game/materials")).expect("its folder").next().expect("a file").expect("it");
        assert!(crate::gamedata::is_game_data(&file.path()), "marked as the game's");
        let doc: Value = serde_json::from_slice(&std::fs::read(file.path()).expect("it")).expect("JSON");
        assert_eq!(doc["options"], json!({"wet": "true", "cull": "back"}));
        assert_eq!(doc["params"]["glow_color"], json!([1.0, 0.5, 0.25, 1.0]));
        assert_eq!((&doc["params"]["strength"], &doc["pictures"]), (&json!(3.0), &json!({"_a0": "Stone_Alb"})));
    }

    #[test]
    fn what_most_materials_set_is_usual_and_the_rest_is_said() {
        let set = |v: &str, n: usize| (0, "wet".to_owned(), v.to_owned(), n);
        let s = Scan { settings: vec![set("true", 2), set("false", 9), set("half", 9)], ..Scan::default() };
        assert_eq!(s.usual()[&(0, "wet")], "false", "the first by name of two as common");
    }
}
