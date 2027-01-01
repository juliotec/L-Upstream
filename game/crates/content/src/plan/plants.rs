//! `content.plants`: the game's own grass, moss, stones and undergrowth, placed by the mod: its foliage system's, which the
//! renderer draws in numbers, sways in the wind and parts for Link.
//!
//! A map's parameters name its foliage scene (`FoliageScene`: the settings of each kind), and each kind's plants are a file,
//! `Foliage/Placement/Scene/<folder>/<map>.<scene>.<kind>.flnt` ([`crate::foliage`]). The plants of a map of the game's are
//! put into its own file; a map of the mod's gets a scene and files of its own, after those of the map it is like.

use super::declare::{map_name_ok, number_list};
use super::outputs::{Game, GameFiles, OutputError, OutputFile};
use super::{Content, Decl, Kind, cut, str_field};
use crate::byml::{Dict, Document, Node};
use crate::foliage::Foliage;
use crate::json::Json;

type R<T = ()> = Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// Points of one declaration, at most.
const POINTS: usize = 4096;

/// The kinds, each in the cells of the scene's one size (the undergrowths too, whose names have a number: checked on the
/// game's files, whose plants land on the turf's ground that way alone): the mod's word for each, the game's, and its cells' last byte (the undergrowth's commonest; its meaning is
/// not known).
const KINDS: [(&str, &str, u8); 5] = [
    ("turf", "Turf", 0),
    ("moss", "Moss", 0),
    ("stone", "Stone", 0),
    ("undergrowth4", "Undergrowth4", 255),
    ("undergrowth8", "Undergrowth8", 255),
];

/// The map of the mod's a declaration is in.
fn own_map<'c>(c: &'c Content, d: &Json) -> Option<&'c Decl> {
    let map = str_field(d, "map")?;
    c.decls.iter().find(|e| e.kind == Kind::Map && e.name == map)
}

/// Plants (`{ id, map, age, kind, plant, points }`): their name, the mod's word and their id.
pub(super) fn plants_ok(c: &Content, d: &Json) -> R<String> {
    for (k, _) in d.as_object().unwrap_or_default() {
        if !["id", "map", "age", "kind", "plant", "points"].contains(&k.as_str()) {
            bail!("plants have \"{}\", which is not one of id, map, age, kind, plant, points", cut(k, 40));
        }
    }
    let age = str_field(d, "age");
    if !matches!(age, Some("child" | "adult" | "none")) {
        bail!(
            "plants' \"age\" is \"child\" or \"adult\", or \"none\" (a map of no age): the two maps' plants are two files"
        );
    }
    if own_map(c, d).is_some() && age != Some("none") {
        bail!("plants in a map of the mod's have \"age\": \"none\" (a map of the mod's has one version)");
    }
    if !str_field(d, "map").is_some_and(|m| map_name_ok(m, age)) {
        bail!("plants' \"map\" is a map's name");
    }
    if !str_field(d, "kind").is_some_and(|k| KINDS.iter().any(|(n, _, _)| *n == k)) {
        let names: Vec<&str> = KINDS.iter().map(|k| k.0).collect();
        bail!("plants' \"kind\" is one of {}", names.join(", "));
    }
    if !d.get("plant").and_then(Json::as_f64).is_some_and(|n| n.fract() == 0.0 && (0.0..256.0).contains(&n)) {
        bail!(
            "plants' \"plant\" is which of the kind's list they are: a whole number from 0 (0 is turf's and moss's commonest)"
        );
    }
    let points = d.get("points").and_then(Json::as_array).unwrap_or_default();
    if points.is_empty() || points.len() > POINTS || points.iter().any(|p| !number_list(Some(p), 3)) {
        bail!("plants' \"points\" is a list of 1 to {POINTS} places, each [x, y, z]");
    }
    Ok(format!("{}_{}", c.word, str_field(d, "id").unwrap_or_default()))
}

/// A declaration's JSON as it is kept: without the points, which only its text has. A map's lawn is thousands of them, and
/// a tree of values takes tens of times their text for as long as the game runs.
pub(super) fn slim(d: Json) -> Json {
    match d {
        Json::Object(v) => Json::Object(v.into_iter().filter(|(k, _)| k != "points").collect()),
        other => other,
    }
}

/// A declaration's points, read from its text.
fn points_of(e: &Decl) -> Vec<[f64; 3]> {
    let d = crate::json::parse(e.def.as_bytes()).unwrap_or(Json::Null);
    let points = d.get("points").and_then(Json::as_array).unwrap_or_default();
    let axis = |p: &Json, k: usize| p.as_array().and_then(|p| p.get(k)).and_then(Json::as_f64).unwrap_or(0.0);
    points.iter().map(|p| [0, 1, 2].map(|k| axis(p, k))).collect()
}

/// A map's parameter of a name, its parents' where it has none of its own (`$parent`).
fn param(f: &dyn GameFiles, map: &str, key: &str) -> Option<Node> {
    let mut at = map.to_owned();
    for _ in 0..8 {
        let doc = Document::read(&f.file(&format!("Banc/GameBancParam/{at}.game__banc__GameBancParam.bgyml"))?).ok()?;
        let root = doc.root?;
        if let Some(v) = root.get(key) {
            return Some(v.clone());
        }
        let parent = root.get("$parent").and_then(Node::text)?;
        at = parent.rsplit('/').next()?.split('.').next()?.to_owned();
    }
    None
}

/// A foliage scene's name, as a map's parameters give it.
fn scene_of(f: &dyn GameFiles, map: &str) -> Option<String> {
    let v = param(f, map, "FoliageScene")?;
    let name = v.text()?.rsplit('/').next()?.split('.').next()?.to_owned();
    (!name.is_empty()).then_some(name)
}

fn scene_file(name: &str) -> String {
    format!("Foliage/ResFoliageScene/{name}.game__foliage__ResFoliageScene.bgyml")
}

/// The folder of a game map's files: its layout's.
fn folder_of(f: &dyn GameFiles, map: &str) -> Option<String> {
    let banc = param(f, map, "Banc")?;
    let main = banc.get("Main")?.text()?.to_owned();
    main.rsplit('/').nth(1).map(str::to_owned)
}

/// The size of a scene's cells, in metres: 4 where it says none. (No scene of the game's has a parent to take one from,
/// and only Hyrule Field's two say theirs, 8.)
fn grid_of(scene: &Document) -> f64 {
    match scene.root.as_ref().and_then(|r| r.get("GridSize")) {
        Some(Node::Float(v)) => f64::from(*v),
        Some(Node::Int(v)) => f64::from(*v),
        _ => 4.0,
    }
}

/// One map's plants: where they come from and where they go.
struct Site {
    /// The map they are in.
    map: String,
    /// The game's map whose settings and plants they are like (itself, for a map of the game's).
    like: String,
    /// A map of the mod's.
    own: bool,
}

fn site(c: &Content, e: &Decl) -> Site {
    if let Some(m) = own_map(c, &e.json) {
        return Site { map: m.name.clone(), like: super::settings::base_of(&m.json).to_owned(), own: true };
    }
    let map = str_field(&e.json, "map").unwrap_or_default();
    let name = match str_field(&e.json, "age") {
        Some("child") => format!("{map}_Child"),
        Some("adult") => format!("{map}_Adult"),
        _ => map.rsplit('/').next().unwrap_or(map).to_owned(),
    };
    Site { map: name.clone(), like: name, own: false }
}

/// The foliage scene a map of the mod's has plants by: its parameters' `FoliageScene`.
pub(super) fn scene_param(c: &Content, map: &str) -> Option<String> {
    let has = c.decls.iter().any(|e| e.kind == Kind::Plants && str_field(&e.json, "map") == Some(map));
    has.then(|| format!("Work/Foliage/ResFoliageScene/{map}.game__foliage__ResFoliageScene.gyml"))
}

/// One file of plants: a map's kind, with every declaration of it, in their order.
struct Group<'c> {
    site: Site,
    kind: &'c str,
    list: Vec<&'c Decl>,
}

impl Group<'_> {
    /// What the file is made of beside the game's: the writer, where the plants go, and each declaration as it is.
    fn key(&self, grid: f64) -> String {
        let mut h = crate::fnv::mix_part(crate::fnv::SEED, &WRITER.to_le_bytes());
        h = crate::fnv::mix_part(h, self.site.map.as_bytes());
        h = crate::fnv::mix_part(h, self.kind.as_bytes());
        for e in &self.list {
            h = crate::fnv::mix_part(crate::fnv::mix_part(h, e.name.as_bytes()), e.def.as_bytes());
        }
        format!("{h:016x}-{grid}")
    }
}

/// The version of what [`made`] writes: another makes every file again.
const WRITER: u32 = 1;

fn groups(c: &Content) -> Vec<Group<'_>> {
    let mut groups: Vec<Group<'_>> = Vec::new();
    for e in c.decls.iter().filter(|e| e.kind == Kind::Plants) {
        let (s, kind) = (site(c, e), str_field(&e.json, "kind").unwrap_or_default());
        // (a map's name in another case is the same map: the game's files are found whatever the case, and their
        //  outputs are one file there)
        match groups.iter_mut().find(|g| g.site.map.eq_ignore_ascii_case(&s.map) && g.kind == kind) {
            Some(g) => g.list.push(e),
            None => groups.push(Group { site: s, kind, list: vec![e] }),
        }
    }
    groups
}

/// The recipe of a file of plants (`OutputFile::Copy`'s `from`), of the game's file at `source`: a map's list is up to
/// 28 MB, so it is made once and kept, not at each start.
fn recipe(key: &str, source: &str) -> String {
    format!("plants:{key}:{source}")
}

/// The key and the game's file of a `plants:` recipe.
#[must_use]
pub fn recipe_of(from: &str) -> Option<(&str, &str)> {
    from.strip_prefix("plants:")?.split_once(':')
}

/// A file of plants made by its recipe's key, of the game's file (`source`, its bytes), and what is wrong with the
/// plants: one that cannot be placed is left out, and the others stay.
pub fn made(c: &Content, key: &str, source: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let grid: f64 = key.rsplit_once('-').and_then(|(_, g)| g.parse().ok()).ok_or("not a file of plants")?;
    let g = groups(c).into_iter().find(|g| g.key(grid) == key).ok_or("no plants of the mod's are in it")?;
    let (s, kind) = (&g.site, g.kind);
    let mut said = Vec::new();
    let last = KINDS.iter().find(|(n, _, _)| *n == kind).map_or(0, |k| k.2);
    // (a game map's file is served whole with the plants added: one this would not write back as it was is left
    // alone; a map of the mod's only takes plants of it)
    let Some(game) = (if s.own { Foliage::read(source) } else { Foliage::read_exact(source) }) else {
        said.push(format!(
            "content.plants {}: the game's {kind} of {} cannot be read (a layout of the file this does not write back \
             the same): none is placed",
            g.list[0].name, s.like
        ));
        return Ok((if s.own { Foliage::default().write() } else { source.to_vec() }, said));
    };
    let mut made = if s.own { Foliage { ranges: game.ranges, ..Foliage::default() } } else { game.clone() };
    // (the game's records of each plant, found once for the batches of one plant)
    let mut templates: std::collections::BTreeMap<u8, Vec<crate::foliage::Record>> = std::collections::BTreeMap::new();
    for e in &g.list {
        let plant = e.json.get("plant").and_then(Json::as_f64).unwrap_or(0.0) as u8;
        let likes = templates.entry(plant).or_insert_with(|| game.records_of(plant));
        if likes.is_empty() {
            let has: std::collections::BTreeSet<u8> = game.cells.values().flatten().map(|r| r[5]).collect();
            said.push(format!(
                "content.plants {}: the game's map {} has no {kind} of plant {plant}: it has {has:?}. They are left out",
                e.name, s.like
            ));
            continue;
        }
        let mut far = Vec::new();
        for (n, at) in points_of(e).into_iter().enumerate() {
            // (which of the game's it is like: spread over them, the same at every start)
            let pick = crate::fnv::hash32(format!("{}@{n}", e.name).as_bytes()) as usize % likes.len();
            if !made.put(at, grid, &likes[pick], last) {
                far.push(n + 1);
            }
        }
        if let Some(first) = far.first() {
            said.push(format!(
                "content.plants {}: {} of its points are farther out than the map's plants can be (the first is point \
                 {first}): they are left out",
                e.name,
                far.len()
            ));
        }
    }
    Ok((made.write(), said))
}

/// The files of the plants: each one's path in the stage's folder, and what it holds.
pub(super) fn files(c: &Content, g: &Game<'_>) -> Result<Vec<(String, OutputFile)>, OutputError> {
    let mut out: Vec<(String, OutputFile)> = Vec::new();
    let Some(f) = g.files.filter(|f| f.reads_files()) else { return Ok(out) };
    let groups = groups(c);
    let mut scenes: Vec<(String, Vec<&str>)> = Vec::new();
    for g in &groups {
        let (s, kind) = (&g.site, g.kind);
        let fail = |why: String| OutputError::Plants { plants: g.list[0].name.clone(), why };
        let game_kind = KINDS.iter().find(|(n, _, _)| *n == kind).map_or(KINDS[0].1, |k| k.1);
        if let Some((base, _)) = super::settings::BASES.iter().find(|(b, _)| s.own && *b == s.like) {
            return Err(fail(format!(
                "its map is like \"{base}\", which has no plants: give its \"like\" one of the game's maps that has them \
                 (KokiriForest_Child)"
            )));
        }
        let scene = scene_of(f, &s.like).ok_or_else(|| fail(format!("the game's map {} has no foliage", s.like)))?;
        let folder = folder_of(f, &s.like).ok_or_else(|| fail(format!("the game's map {} has no layout", s.like)))?;
        let settings = f
            .file(&scene_file(&scene))
            .and_then(|b| Document::read(&b).ok())
            .ok_or_else(|| fail(format!("the game's {} cannot be read", scene_file(&scene))))?;
        let source = format!("Foliage/Placement/Scene/{folder}/{}.{scene}.{game_kind}.flnt.zs", s.like);
        if !f.has(&source) {
            return Err(fail(format!("the game's map {} has no {kind} ({source})", s.like)));
        }
        let from = recipe(&g.key(grid_of(&settings)), &source);
        let path =
            if s.own { format!("Foliage/Placement/Scene/{0}/{0}.{0}.{game_kind}.flnt.zs", s.map) } else { source };
        out.push((format!("romfs/{path}"), OutputFile::Copy { from }));
        if s.own {
            match scenes.iter_mut().find(|(m, _)| *m == s.map) {
                Some((_, kinds)) => kinds.push(game_kind),
                None => scenes.push((s.map.clone(), vec![game_kind])),
            }
        }
    }
    // (the scene of a map of the mod's: the settings of the map it is like, with the kinds that are there)
    for (map, kinds) in scenes {
        let Some(g) = groups.iter().find(|g| g.site.map == map) else { continue };
        let Some(scene) = scene_of(f, &g.site.like) else { continue };
        let Some(mut doc) = f.file(&scene_file(&scene)).and_then(|b| Document::read(&b).ok()) else { continue };
        let grid = grid_of(&doc);
        let mut root = match doc.root.take() {
            Some(Node::Dict(d)) => d,
            _ => Dict::new(),
        };
        // (every kind off but those placed: the game's scenes switch the grid kinds, Forest and Frost; any other a
        // scene has is off too, as its files are the map it is like's)
        let switches: Vec<Vec<u8>> =
            root.iter().map(|(k, _)| k).filter(|k| k.starts_with(b"IsEnable")).map(<[u8]>::to_vec).collect();
        for k in switches {
            root.set(k, Node::Bool(false));
        }
        for (_, kind, _) in KINDS {
            root.set(format!("IsEnable{kind}"), Node::Bool(kinds.contains(&kind)));
        }
        for kind in ["Forest", "Frost"] {
            root.set(format!("IsEnable{kind}"), Node::Bool(false));
        }
        // (no height map under them: their own heights hold; and the cells' size said, not a parent's)
        root.set("DisableLieError", Node::Bool(true));
        root.set("GridSize", Node::Float(grid as f32));
        doc.root = Some(Node::Dict(root));
        let bytes = doc.write().map_err(|_| OutputError::Plants {
            plants: g.list[0].name.clone(),
            why: "their settings are too large".to_owned(),
        })?;
        out.push((format!("romfs/{}", scene_file(&map)), OutputFile::Bytes(bytes)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_plants_refuse() {
        let mut c = Content::new("a/b", "");
        let cases = [
            (r#""kind": "turf", "plant": 0, "points": [[0, 0, 0]]"#, "\"age\" is"),
            (r#""age": "child", "kind": "tree", "plant": 0, "points": [[0, 0, 0]]"#, "\"kind\" is one of"),
            (r#""age": "child", "kind": "turf", "plant": 0.5, "points": [[0, 0, 0]]"#, "\"plant\" is which"),
            (r#""age": "child", "kind": "turf", "plant": 0, "points": []"#, "a list of 1 to 4096"),
            (r#""age": "child", "kind": "turf", "plant": 0, "points": [[0, 0]]"#, "each [x, y, z]"),
        ];
        for (def, why) in cases {
            let def = format!(r#"{{"id": "Lawn", "map": "Village", {def}}}"#);
            let said = c.declare("plants", def.as_bytes()).unwrap_err().to_string();
            assert!(said.contains(why), "{def}: {said}");
        }
        let fine =
            r#"{"id": "Lawn", "map": "Village", "age": "child", "kind": "turf", "plant": 0, "points": [[0, 1, 2]]}"#;
        c.declare("plants", fine.as_bytes()).unwrap();
        assert!(files(&c, &Game::default()).unwrap().is_empty(), "no game to read: nothing made");
        let glade = c.declare("map", br#"{"id": "Glade", "like": "Village_Child"}"#).unwrap();
        let def = format!(
            r#"{{"id": "G", "map": "{glade}", "age": "child", "kind": "turf", "plant": 0, "points": [[0, 0, 0]]}}"#
        );
        let said = c.declare("plants", def.as_bytes()).unwrap_err().to_string();
        assert!(said.contains("\"age\": \"none\""), "{said}");
    }

    /// A game of hand-made files: a map `Village_Child` whose parameters name its foliage through a parent, its scene, and
    /// its turf (plants 0 and 2, two cells) and moss files.
    struct Files(Vec<(String, Vec<u8>)>);

    impl GameFiles for Files {
        fn model_of(&self, _: &str) -> Result<super::super::GameModel, String> {
            Err(String::new())
        }
        fn file(&self, path: &str) -> Option<Vec<u8>> {
            // (the game's files are found whatever the case of a name)
            self.0.iter().find(|(p, _)| p.eq_ignore_ascii_case(path)).map(|(_, b)| b.clone())
        }
        fn schedule_of(&self, actor: &str) -> Result<super::super::GameSchedule, String> {
            Ok(super::super::GameSchedule::named(actor))
        }
        fn animations_of(&self, _: &str) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
        fn plays(&self, _: &[String], _: &[&str]) -> bool {
            true
        }
    }

    const TURF: &str = "Foliage/Placement/Scene/Village/Village_Child.VillageScene.Turf.flnt.zs";
    const MOSS: &str = "Foliage/Placement/Scene/Village/Village_Child.VillageScene.Moss.flnt.zs";

    fn doc(entries: Vec<(&str, Node)>) -> Vec<u8> {
        let mut d = Dict::new();
        for (k, v) in entries {
            d.set(k, v);
        }
        Document { big_endian: false, version: 7, root: Some(Node::Dict(d)) }.write().unwrap()
    }

    fn turf() -> Foliage {
        let mut f = Foliage { ranges: [0.5, 0.25, 0.0, 0.0, 0.0, 0.0], ..Foliage::default() };
        let rec = |plant: u8, k: u8| [k, k, k, 1, 2, plant, 0, 255, 51, 0, 0, 4];
        f.cells.insert([127, 140, 127, 0], vec![rec(0, 1), rec(2, 2), rec(0, 3)]);
        f.cells.insert([128, 140, 127, 0], vec![rec(0, 4)]);
        f
    }

    fn game(turf_bytes: Vec<u8>) -> Files {
        let mut banc = Dict::new();
        banc.set("Main", Node::string("Work/Banc/Scene/Village/Village_Child.bcett.json"));
        Files(vec![
            (
                "Banc/GameBancParam/Village_Child.game__banc__GameBancParam.bgyml".to_owned(),
                doc(vec![
                    ("$parent", Node::string("Work/Banc/GameBancParam/VillageBase.game__banc__GameBancParam.gyml")),
                    ("Banc", Node::Dict(banc)),
                ]),
            ),
            (
                "Banc/GameBancParam/VillageBase.game__banc__GameBancParam.bgyml".to_owned(),
                doc(vec![(
                    "FoliageScene",
                    Node::string("Work/Foliage/ResFoliageScene/VillageScene.game__foliage__ResFoliageScene.gyml"),
                )]),
            ),
            (
                scene_file("VillageScene"),
                doc(vec![
                    ("GridSize", Node::Float(4.0)),
                    ("IsEnableTurf", Node::Bool(true)),
                    ("IsEnableMoss", Node::Bool(true)),
                    ("IsEnableForest", Node::Bool(true)),
                    ("IsEnableTallGrass", Node::Bool(true)),
                ]),
            ),
            (TURF.to_owned(), turf_bytes),
            (MOSS.to_owned(), [5u8, 0, 0, 0].to_vec()),
        ])
    }

    fn lawn(c: &mut Content, id: &str, plant: u8, points: &str) {
        let def = format!(
            r#"{{"id": "{id}", "map": "Village", "age": "child", "kind": "turf", "plant": {plant}, "points": {points}}}"#
        );
        c.declare("plants", def.as_bytes()).unwrap();
    }

    /// The files, each recipe's made as the content stage does; or what is said of them.
    fn made(c: &Content, f: &Files) -> Result<Vec<(String, OutputFile)>, String> {
        let mut out = files(c, &Game { files: Some(f), ..Game::default() }).map_err(|e| e.to_string())?;
        for (_, file) in &mut out {
            let OutputFile::Copy { from } = file else { continue };
            let (key, source) = recipe_of(from).expect("a recipe");
            let (bytes, said) = super::made(c, key, &f.file(source).expect("the game's file"))?;
            if !said.is_empty() {
                return Err(said.join("; "));
            }
            *file = OutputFile::Bytes(bytes);
        }
        Ok(out)
    }

    /// One that cannot be placed is left out and the others stay; and a file is known by all it is made of.
    #[test]
    fn a_plant_the_map_has_not_leaves_the_others() {
        let f = game(turf().write());
        let of = |points: &str| {
            let mut c = Content::new("a/b", "");
            lawn(&mut c, "Bad", 7, "[[0, 53, 0]]");
            lawn(&mut c, "Good", 0, points);
            let out = files(&c, &Game { files: Some(&f), ..Game::default() }).unwrap();
            let [(_, OutputFile::Copy { from })] = &out[..] else { panic!("{out:?}") };
            (c, from.clone())
        };
        let (c, from) = of("[[1, 53, 1], [5000, 53, 1]]");
        let (key, source) = recipe_of(&from).unwrap();
        assert_eq!(source, TURF);
        let (bytes, said) = super::made(&c, key, &turf().write()).unwrap();
        assert_eq!(Foliage::read(&bytes).unwrap().records_of(0).len(), 3 + 1);
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!(of("[[1, 53, 1], [5000, 53, 1]]").1, from, "the same at every start");
        assert_ne!(of("[[1, 53, 1], [5000, 53, 2]]").1, from, "a point moved");
        assert!(super::made(&c, "0-4", &turf().write()).is_err());
    }

    fn bytes(out: &[(String, OutputFile)], path: &str) -> Vec<u8> {
        match out.iter().find(|(p, _)| p == path) {
            Some((_, OutputFile::Bytes(b))) => b.clone(),
            _ => panic!("no {path}: {:?}", out.iter().map(|(p, _)| p).collect::<Vec<_>>()),
        }
    }

    #[test]
    fn plants_go_into_the_game_maps_own_file_found_through_its_parameters() {
        let f = game(turf().write());
        let mut c = Content::new("a/b", "");
        // (cells of 4 m, 127 at the middle: [1, 53, 1] is the cell [z 127, y 140, x 127] the file has, [-1, 53, 1] a new one)
        lawn(&mut c, "A", 0, "[[1, 53, 1], [1.5, 53, 1]]");
        lawn(&mut c, "B", 2, "[[-1, 53, 1]]");
        let out = made(&c, &f).unwrap();
        assert_eq!(out.len(), 1, "two declarations of one kind of one map: one file");
        let back = Foliage::read(&bytes(&out, &format!("romfs/{TURF}"))).unwrap();
        assert_eq!(back.records_of(0).len(), 3 + 2);
        assert_eq!(back.records_of(2).len(), 1 + 1);
        assert_eq!(back.cells.len(), 3, "a point in a cell it has, and one in a new cell");
        assert_eq!(back.cells[&[127, 140, 127, 0]].len(), 3 + 2);
        assert_eq!(back.ranges, turf().ranges, "the game's file's own");
        // (what is not added is as it was)
        let mut without = back.clone();
        without.cells.get_mut(&[127, 140, 127, 0]).unwrap().truncate(3);
        without.cells.remove(&[127, 140, 126, 0]);
        assert_eq!(without.write(), turf().write());
        // (the same at every start)
        assert_eq!(made(&c, &f).unwrap(), out);
    }

    /// A map's name in two cases is one map: its plants are one file, not two that the game's layers fold into one.
    #[test]
    fn a_maps_name_in_two_cases_is_one_file() {
        let f = game(turf().write());
        let mut c = Content::new("a/b", "");
        let def = |id: &str, map: &str, x: u32| {
            format!(
                r#"{{"id": "{id}", "map": "{map}", "age": "child", "kind": "turf", "plant": 0, "points": [[{x}, 53, 1]]}}"#
            )
        };
        c.declare("plants", def("A", "Village", 1).as_bytes()).unwrap();
        c.declare("plants", def("B", "village", 2).as_bytes()).unwrap();
        let out = made(&c, &f).unwrap();
        assert_eq!(out.len(), 1, "one file for both spellings");
        let back = Foliage::read(&bytes(&out, &format!("romfs/{TURF}"))).unwrap();
        assert_eq!(back.records_of(0).len(), 3 + 2, "the plants of both declarations");
    }

    /// A planting split in batches of one plant is read back from the game's file once for each plant: the same result.
    #[test]
    fn batches_of_one_plant_give_what_one_batch_does() {
        let f = game(turf().write());
        let pts =
            |a: u32, b: u32| format!("[{}]", (a..b).map(|n| format!("[{n}, 53, 1]")).collect::<Vec<_>>().join(", "));
        let mut one = Content::new("a/b", "");
        lawn(&mut one, "A", 0, &pts(0, 6));
        let mut two = Content::new("a/b", "");
        lawn(&mut two, "A", 0, &pts(0, 3));
        lawn(&mut two, "B", 0, &pts(3, 6));
        let (a, b) = (made(&one, &f).unwrap(), made(&two, &f).unwrap());
        let (a, b) = (
            Foliage::read(&bytes(&a, &format!("romfs/{TURF}"))).unwrap(),
            Foliage::read(&bytes(&b, &format!("romfs/{TURF}"))).unwrap(),
        );
        assert_eq!(a.records_of(0).len(), b.records_of(0).len());
    }

    /// A map of the mod's takes the scene made for its plants: a `FoliageScene` of its params would leave them unused.
    #[test]
    fn a_map_with_plants_refuses_a_foliage_scene_of_its_own() {
        let mut c = Content::new("a/b", "");
        let glade = c
            .declare(
                "map",
                br#"{"id": "Glade", "like": "Village_Child", "params": {"FoliageScene": "Work/Foliage/ResFoliageScene/Other.game__foliage__ResFoliageScene.gyml"}}"#,
            )
            .unwrap();
        let def = format!(
            r#"{{"id": "G", "map": "{glade}", "age": "none", "kind": "turf", "plant": 2, "points": [[0, 3, 0]]}}"#
        );
        c.declare("plants", def.as_bytes()).unwrap();
        let e = c.outputs(&Game::default()).unwrap_err().to_string();
        assert!(e.contains("FoliageScene"), "{e}");
    }

    /// 4,096 points of ordinary coordinates are one declaration, and its plan reads back.
    #[test]
    fn a_declaration_of_4096_points_is_declared_and_read_back_from_its_plan() {
        let points: Vec<String> =
            (0..4096).map(|n| format!("[{}.{:03},150.123,-123.456]", 100 + n % 20, n % 1000)).collect();
        let def = |id: &str| {
            format!(
                r#"{{"id": "{id}", "map": "Village", "age": "child", "kind": "turf", "plant": 0, "points": [{}]}}"#,
                points.join(",")
            )
        };
        assert!(
            def("Big").len() > super::super::DEF_MAX,
            "{} bytes: more than another kind's declaration",
            def("Big").len()
        );
        let mut c = Content::new("a/b", "");
        c.declare("plants", def("Big").as_bytes()).unwrap();
        let again = Content::from_plan("a/b", "", c.plan().as_bytes()).unwrap();
        assert_eq!(again.plan(), c.plan());
        // (batches of them: a plan past a content file's 1 MiB is read back too)
        for n in 0..12 {
            c.declare("plants", def(&format!("Big{n}")).as_bytes()).unwrap();
        }
        assert!(c.plan().len() > 1 << 20, "{} bytes: more than 1 MiB", c.plan().len());
        let again = Content::from_plan("a/b", "", c.plan().as_bytes()).unwrap();
        assert_eq!(again.plan(), c.plan());
    }

    #[test]
    fn plants_say_what_is_wrong() {
        let f = game(turf().write());
        let mut c = Content::new("a/b", "");
        lawn(&mut c, "A", 7, "[[0, 50, 0]]");
        let e = made(&c, &f).unwrap_err();
        assert!(e.contains("has no turf of plant 7: it has {0, 2}"), "{e}");
        let mut c = Content::new("a/b", "");
        lawn(&mut c, "A", 0, "[[5000, 50, 0]]");
        let e = made(&c, &f).unwrap_err();
        assert!(e.contains("the first is point 1"), "{e}");
        let mut c = Content::new("a/b", "");
        let def = r#"{"id": "M", "map": "Village", "age": "child", "kind": "moss", "plant": 0, "points": [[0, 0, 0]]}"#;
        c.declare("plants", def.as_bytes()).unwrap();
        let e = made(&c, &f).unwrap_err();
        assert!(e.contains("cannot be read"), "{e}");
        let mut c = Content::new("a/b", "");
        let def =
            r#"{"id": "S", "map": "Village", "age": "child", "kind": "stone", "plant": 0, "points": [[0, 0, 0]]}"#;
        c.declare("plants", def.as_bytes()).unwrap();
        let e = made(&c, &f).unwrap_err();
        assert!(e.contains("has no stone"), "{e}");
        // (a game file this would not write back as it was: left alone, the plants refused)
        let mut odd = turf().write();
        let first: [u8; 4] = odd[0x20..0x24].try_into().unwrap();
        odd.copy_within(0x24..0x28, 0x20);
        odd[0x24..0x28].copy_from_slice(&first);
        let mut c = Content::new("a/b", "");
        lawn(&mut c, "A", 0, "[[0, 50, 0]]");
        let e = made(&c, &game(odd)).unwrap_err();
        assert!(e.contains("does not write back the same"), "{e}");
    }

    #[test]
    fn a_map_of_the_mods_gets_files_and_a_scene_of_its_own() {
        let f = game(turf().write());
        let mut c = Content::new("a/b", "");
        let glade = c.declare("map", br#"{"id": "Glade", "like": "Village_Child"}"#).unwrap();
        let def = format!(
            r#"{{"id": "G", "map": "{glade}", "age": "none", "kind": "turf", "plant": 2, "points": [[0, 3, 0]]}}"#
        );
        c.declare("plants", def.as_bytes()).unwrap();
        let out = made(&c, &f).unwrap();
        let own =
            Foliage::read(&bytes(&out, &format!("romfs/Foliage/Placement/Scene/{glade}/{glade}.{glade}.Turf.flnt.zs")))
                .unwrap();
        assert_eq!(own.records_of(2).len(), 1, "its own plants alone");
        assert_eq!(own.cells.values().flatten().count(), 1);
        assert_eq!(own.ranges, turf().ranges);
        let scene = Document::read(&bytes(&out, &format!("romfs/{}", scene_file(&glade)))).unwrap().root.unwrap();
        let on = |k: &str| scene.get(k).cloned();
        assert_eq!(on("IsEnableTurf"), Some(Node::Bool(true)));
        for k in ["IsEnableMoss", "IsEnableForest", "IsEnableFrost", "IsEnableTallGrass", "IsEnableStone"] {
            assert_eq!(on(k), Some(Node::Bool(false)), "{k}");
        }
        assert_eq!(on("GridSize"), Some(Node::Float(4.0)));
        assert_eq!(on("DisableLieError"), Some(Node::Bool(true)));
        assert_eq!(
            scene_param(&c, &glade),
            Some(format!("Work/Foliage/ResFoliageScene/{glade}.game__foliage__ResFoliageScene.gyml"))
        );
    }
}
