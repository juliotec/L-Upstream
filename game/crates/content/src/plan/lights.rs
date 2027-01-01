//! `content.light`: a point light in a map, one of the game's own kind.
//!
//! The game's maps have a scene of lights beside their actors (`LocationalLightScenePlacement`: a torch's glow, a door's
//! highlight, a lava pool's), named by the map's parameters, each light's look in a file of its own
//! (`LocationalLightPointSetting`). They light every model the game draws there, Link among them.
//!
//! Many maps share one scene (a map's child and adult versions, a boss's stage and its temple), and a few have none. So a
//! map that gets a light has a scene of its own from then on: a copy of the one it had, [`scene_of`] its name, the same
//! for every mod, whose lights then add up in it. A map that has its lights through that map's parameters (its
//! `$parent`) would have the new ones too: it gets a copy of its own of what it had ([`Maps::borrowers`]).

use super::declare::{game_name_ok, hex_color, number_list, one_of};
use super::outputs::{Game, GameFiles, OutputError, json_str, numbers};
use super::{Content, Decl, Kind, place_hash, str_field};
use crate::byml::{Dict, Document, Node};
use crate::json::Json;

use std::cell::RefCell;
use std::collections::BTreeMap;

type R<T = ()> = Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// Where the scenes and the lights' looks are.
const DIR: &str = "System/GameGraphics";
/// Where the maps' parameters are.
const PARAMS: &str = "Banc/GameBancParam";
/// The parameter of a map that names its scene.
pub(super) const SCENE: &str = "LocationalLightScenePlacement";
/// A scene of the game's with no light: what a map with none gets its own from.
const EMPTY: &str = "HountedWasteland_Child";
/// A map's parameters and their parents, at most, looked through for its scene.
const PARENTS: usize = 8;
/// Lights of one patch of a scene, at most: each is four ops of under 1.1 KiB together (a name is at most 63 bytes).
const LIGHTS: usize = 800;
const _: () = assert!(LIGHTS * 1100 < crate::patch::MAX && LIGHTS * 4 < crate::patch::OPS);
/// A fire's flicker, as most of the game's have it: how much of the light it takes, and its speed.
const FLICKER: (f64, f64) = (0.2, 0.25);

/// A light (`{ id, map, age, position, intensity, color, temperature, radius, flicker }`): its name, the mod's word and
/// its id.
pub(super) fn light_ok(c: &Content, d: &Json) -> R<String> {
    one_of(d, &["id", "map", "age", "position", "intensity", "color", "temperature", "radius", "flicker"], "a light")?;
    if !str_field(d, "map").is_some_and(game_name_ok) {
        bail!("a light's \"map\" is a map's name (SomeVillage)");
    }
    let age = str_field(d, "age");
    if d.get("age").is_some() && !matches!(age, Some("child" | "adult" | "both" | "none")) {
        bail!("a light's \"age\" is \"child\", \"adult\" or \"both\", or \"none\" (a map of no age)");
    }
    super::maps::own_map_age_ok(c, d, "a light")?;
    if !number_list(d.get("position"), 3) {
        bail!("a light's \"position\" is [x, y, z]");
    }
    let within = |key: &str, low: f64, high: f64| {
        d.get(key).is_none_or(|v| v.as_f64().is_some_and(|v| (low..=high).contains(&v)))
    };
    if !within("intensity", 0.0, 10000.0) {
        bail!("a light's \"intensity\" is 0 to 10000 (a door's highlight is 3, a torch 10, a lava pool 500)");
    }
    if d.get("color").is_some() && !str_field(d, "color").is_some_and(|c| c.len() == 7 && hex_color(c).is_some()) {
        bail!("a light's \"color\" is \"#rrggbb\"");
    }
    if !within("temperature", 1000.0, 20000.0) {
        bail!("a light's \"temperature\" is its colour in kelvins, 1000 to 20000 (a fire 2000, daylight 6500)");
    }
    if d.get("color").is_some() && d.get("temperature").is_some() {
        bail!("a light has \"color\" or \"temperature\", one of them");
    }
    if !within("radius", 0.01, 50.0) {
        bail!("a light's \"radius\" is the size of what shines, 0.01 to 50 m (0.2 when left out)");
    }
    if d.get("flicker").is_some_and(|f| f.as_bool().is_none()) {
        bail!("a light's \"flicker\" is true (as a fire's) or false");
    }
    let id = str_field(d, "id").unwrap_or_default();
    // (its settings are a file of its name, and a file's name has no case: `Lamp` and `lamp` would share one)
    if let Some(e) = c.decls.iter().find(|e| e.kind == Kind::Light && e.id.eq_ignore_ascii_case(id)) {
        bail!("the mod's light \"{}\" has this name in other letters: a light's file is named by it", e.id);
    }
    Ok(format!("{}_{id}", c.word))
}

/// The maps a light is in, by the game's names, a child's first. Of a map of the game's, those the game has; one it does
/// not have may be a mod's, and is as the light says.
fn maps(d: &Json, g: &Maps<'_>) -> R<Vec<String>> {
    let map = str_field(d, "map").unwrap_or_default();
    let of = |age: &str| g.spelled(&format!("{map}{age}"));
    let (child, adult, plain) = (of("_Child"), of("_Adult"), of(""));
    let all = match str_field(d, "age") {
        Some("none") => vec![&plain],
        Some("child") => vec![&child],
        Some("adult") => vec![&adult],
        _ => vec![&child, &adult],
    };
    let there = |m: &(String, bool)| m.1;
    if ![&child, &adult, &plain].into_iter().any(there) {
        return Ok(all.into_iter().map(|(name, _)| name.clone()).collect());
    }
    let has: Vec<String> = all.into_iter().filter(|m| there(m)).map(|(name, _)| name.clone()).collect();
    if has.is_empty() {
        let ages: Vec<&str> = [("\"child\"", &child), ("\"adult\"", &adult), ("\"none\"", &plain)]
            .into_iter()
            .filter_map(|(age, m)| there(m).then_some(age))
            .collect();
        bail!("the game's {map} is of the age {}: say so with \"age\"", ages.join(" or "));
    }
    Ok(has)
}

/// The scene a map with a mod's light has: one name for every mod.
fn scene_of(map: &str) -> String {
    format!("Longshot_{map}")
}

fn scene_file(scene: &str) -> String {
    format!("{DIR}/{SCENE}/{scene}.game__gfx__{SCENE}.bgyml")
}

fn params_file(map: &str) -> String {
    format!("{PARAMS}/{map}.game__banc__GameBancParam.bgyml")
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The name in a `Work/<folders>/<name>.<kind>.gyml` path.
fn stem(path: &str) -> Option<&str> {
    path.rsplit('/').next()?.split('.').next().filter(|s| game_name_ok(s))
}

/// What a map's own parameters say of its lights: the scene they name, and the parameters they come after.
type Params = (Option<String>, Option<String>);

/// The lights a map has now.
#[derive(Default)]
struct Scene {
    /// The scene it is, by name; `None`: no lights.
    name: Option<String>,
    /// The map's own parameters name it, not a parent's.
    own: bool,
}

/// The maps of the player's game, as their parameters have them, each read once.
struct Maps<'g> {
    files: Option<&'g dyn GameFiles>,
    read: RefCell<BTreeMap<String, Option<Params>>>,
}

impl<'g> Maps<'g> {
    fn new(g: &Game<'g>) -> Maps<'g> {
        Maps { files: g.files.filter(|f| f.reads_files()), read: RefCell::default() }
    }

    /// A map's name as the game spells it, and whether the game has it.
    fn spelled(&self, map: &str) -> (String, bool) {
        let path = self.files.and_then(|f| f.spelled(&params_file(map)));
        match path.as_deref().and_then(stem) {
            Some(name) => (name.to_owned(), true),
            None => (map.to_owned(), false),
        }
    }

    fn doc(&self, path: &str) -> R<Option<Document>> {
        let Some(bytes) = self.files.and_then(|f| f.file(path)) else { return Ok(None) };
        Document::read(&bytes).map(Some).map_err(|e| format!("{path} cannot be read: {e}"))
    }

    /// A map's own parameters, `None` for a map the game does not have.
    fn params(&self, map: &str) -> R<Option<Params>> {
        if let Some(p) = self.read.borrow().get(map) {
            return Ok(p.clone());
        }
        let doc = self.doc(&params_file(map))?;
        let p = doc.map(|doc| {
            let text = |key: &str| doc.root.as_ref()?.get(key)?.text().and_then(stem).map(str::to_owned);
            (text(SCENE), text("$parent"))
        });
        self.read.borrow_mut().insert(map.to_owned(), p.clone());
        Ok(p)
    }

    /// The lights a map has: those its parameters name, their own or a parent's. A map the game does not have (a mod's)
    /// has none, and a scene with no groups is as none: there is nothing in it to add to or to keep.
    fn scene(&self, map: &str) -> R<Scene> {
        let mut at = map.to_owned();
        for depth in 0..PARENTS {
            let Some((scene, parent)) = self.params(&at)? else { break };
            if let Some(name) = scene {
                let own = depth == 0;
                let doc = self.doc(&scene_file(&name))?;
                let empty = doc.is_some_and(|d| d.root.as_ref().and_then(|r| r.get("GroupSetting")).is_none());
                return Ok(Scene { name: (!empty).then_some(name), own });
            }
            match parent {
                Some(parent) => at = parent,
                None => break,
            }
        }
        Ok(Scene::default())
    }

    /// A scene's own `Hash`, `None` when it cannot be read.
    fn hash(&self, scene: &str) -> R<Option<u32>> {
        let doc = self.doc(&scene_file(scene))?;
        Ok(match doc.as_ref().and_then(|d| d.root.as_ref()?.get("Hash")) {
            Some(&Node::UInt(h)) => Some(h),
            Some(&Node::Int(h)) => Some(h as u32),
            _ => None,
        })
    }

    /// The game's maps that have their lights through `map`'s parameters: a child's map lends the adult's its own, a
    /// temple its bosses' stages.
    fn borrowers(&self, map: &str) -> R<Vec<String>> {
        let mut out = Vec::new();
        for file in self.files.and_then(|f| f.list(PARAMS)).unwrap_or_default() {
            let Some(name) = stem(&file).filter(|n| *n != map && file == file_name(&params_file(n))) else { continue };
            let mut at = name.to_owned();
            for _ in 0..PARENTS {
                match self.params(&at)? {
                    Some((None, Some(parent))) if parent == map => {
                        out.push(name.to_owned());
                        break;
                    }
                    Some((None, Some(parent))) => at = parent,
                    _ => break,
                }
            }
        }
        out.sort_unstable();
        Ok(out)
    }
}

/// The look of a light, as the game's files of it have it.
fn look(e: &Decl) -> Node {
    let d = &e.json;
    let number = |key: &str, dflt: f64| Node::Float(d.get(key).and_then(Json::as_f64).unwrap_or(dflt) as f32);
    let mut set = Dict::new();
    if let Some([r, g, b, _]) = str_field(d, "color").and_then(hex_color) {
        let mut color = Dict::new();
        for (key, v) in [("A", 255), ("B", b), ("G", g), ("R", r)] {
            color.set(key, Node::Float(f32::from(v) / 255.0));
        }
        set.set("Color", Node::Dict(color));
    } else {
        set.set("ColorTemperature", number("temperature", 2800.0));
    }
    let flickers = d.get("flicker").and_then(Json::as_bool) == Some(true);
    if flickers {
        set.set("FlickeringIntensityRate", Node::Float(FLICKER.0 as f32));
        set.set("FlickeringSpeed", Node::Float(FLICKER.1 as f32));
    }
    set.set("Intensity", number("intensity", 3.0));
    set.set("IsEnableExposure", Node::Bool(false));
    if flickers {
        set.set("IsEnableFlickering", Node::Bool(true));
    }
    set.set("IsUseColorTemperature", Node::Bool(d.get("color").is_none()));
    set.set("Name", Node::string(&e.name));
    set.set("SourceRadius", number("radius", 0.2));
    Node::Dict(set)
}

/// The ops that put a light into a map's scene.
fn scene_ops(c: &Content, e: &Decl, map: &str) -> [String; 4] {
    let hash = |part: &str| place_hash(&c.mod_id, &scene_file(&scene_of(map)), &format!("{}@{part}", e.id)) as u32;
    let at = numbers(e.json.get("position"), 1.0, 0.0);
    let (name, group) = (&e.name, format!("GroupSetting/{}", e.name));
    [
        format!(
            "{{\"op\": \"add\", \"path\": \"{group}\", \"value\": {{\"EnableGroupOffset\": false, \
             \"PlacementSetting\": {{}}}}}}"
        ),
        format!("{{\"op\": \"add\", \"path\": \"{group}/Hash\", \"value\": {}, \"type\": \"uint\"}}", hash("group")),
        format!(
            "{{\"op\": \"add\", \"path\": \"{group}/PlacementSetting/{name}\", \"value\": {{\"PointLightSetting\": \
             \"Work/{DIR}/LocationalLightPointSetting/{name}.game__gfx__LocationalLightPointSetting.gyml\", \
             \"Position\": {{\"X\": {:?}, \"Y\": {:?}, \"Z\": {:?}}}}}}}",
            at[0], at[1], at[2]
        ),
        format!(
            "{{\"op\": \"add\", \"path\": \"{group}/PlacementSetting/{name}/RandomHash\", \"value\": {}, \"type\": \
             \"uint\"}}",
            hash("light")
        ),
    ]
}

/// The lights' files: each one's path in the stage's folder and its bytes.
pub(super) fn files(c: &Content, g: &Game<'_>) -> Result<Vec<(String, Vec<u8>)>, OutputError> {
    let game = Maps::new(g);
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut lit: Vec<(String, Vec<String>)> = Vec::new();
    for e in c.decls.iter().filter(|e| e.kind == Kind::Light) {
        let fail = |why: String| OutputError::Light { light: e.id.clone(), why };
        let doc = Document { big_endian: false, version: 7, root: Some(look(e)) };
        out.push((
            format!("romfs/{DIR}/LocationalLightPointSetting/{}.game__gfx__LocationalLightPointSetting.bgyml", e.name),
            doc.write().map_err(|_| fail("its file is too large".to_owned()))?,
        ));
        for map in maps(&e.json, &game).map_err(fail)? {
            let ops = scene_ops(c, e, &map);
            match lit.iter_mut().find(|(m, _)| *m == map) {
                Some((_, list)) => list.extend(ops),
                None => lit.push((map, ops.into())),
            }
        }
    }
    let unread = |map: &str| {
        let light = map.to_owned();
        move |why: String| OutputError::Light { light, why }
    };
    // (the maps that had their lights through one of these keep what they had, in a copy of their own)
    let mut kept: Vec<String> = Vec::new();
    for (map, _) in &lit {
        kept.extend(game.borrowers(map).map_err(unread(map))?);
    }
    for map in kept {
        if !lit.iter().any(|(m, _)| *m == map) {
            lit.push((map, Vec::new()));
        }
    }
    for (k, (map, ops)) in lit.iter_mut().enumerate() {
        let had = game.scene(map).map_err(unread(map))?;
        let from = had.name.as_deref().unwrap_or(EMPTY);
        if ops.is_empty() {
            // (a file is made by a patch with an op: its own hash, set to what it is)
            let Some(hash) = game.hash(from).map_err(unread(map))? else { continue };
            ops.push(format!("{{\"op\": \"set\", \"path\": \"Hash\", \"value\": {hash}}}"));
        }
        let scene = scene_of(map);
        for (n, ops) in ops.chunks(4 * LIGHTS).enumerate() {
            let part = if n > 0 { format!("-{n:04}") } else { String::new() };
            out.push((
                format!("patches/light-{k}-scene{part}.json"),
                format!(
                    "{{\"description\": \"the content stage: a map's lights\", \"target\": {}, \"from\": {}, \"ops\": \
                     [\n  {}\n]}}\n",
                    json_str(scene_file(&scene).as_bytes()),
                    json_str(scene_file(from).as_bytes()),
                    ops.join(",\n  ")
                )
                .into_bytes(),
            ));
        }
        out.push((
            format!("patches/light-{k}-map.json"),
            format!(
                "{{\"description\": \"the content stage: a map's own lights\", \"target\": {}, \"ops\": [{{\"op\": \
                 \"{}\", \"path\": \"{SCENE}\", \"value\": \"Work/{DIR}/{SCENE}/{scene}.game__gfx__{SCENE}.gyml\"}}]}}\n",
                json_str(params_file(map).as_bytes()),
                if had.own { "set" } else { "add" }
            )
            .into_bytes(),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::{OpKind, Patch, PatchUse, apply};
    use crate::plan::outputs::{GameFiles, GameModel, GameSchedule};

    const DEF: &str = r##"{"id": "Lamp", "map": "Village", "age": "child", "position": [1, 2.5, -3], "color": "#ff8000", "intensity": 12}"##;

    fn made(def: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut c = Content::new("a/b", "");
        c.declare("light", def.as_bytes()).map_err(|e| e.to_string())?;
        files(&c, &Game::default()).map_err(|e| e.to_string())
    }

    fn patch_of(made: &[(String, Vec<u8>)], path: &str) -> Patch {
        let (_, text) = made.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("{path}"));
        Patch::parse(text).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(text)))
    }

    #[test]
    fn a_light_is_in_its_maps_scene_as_the_games_are() {
        let made = made(DEF).unwrap();
        let patch = patch_of(&made, "patches/light-0-scene.json");
        assert!(patch.target.ends_with("/Longshot_Village_Child.game__gfx__LocationalLightScenePlacement.bgyml"));
        assert!(patch.from.as_deref().unwrap().contains(EMPTY));
        let mut root = Dict::new();
        root.set("GroupSetting", Node::Dict(Dict::new()));
        let mut doc = Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) };
        let done = apply(&mut doc, &[PatchUse { patch: &patch, layer: 0 }]);
        assert!(done.failures.is_empty(), "{:?}", done.failures);
        let name = made[0].0.rsplit('/').next().unwrap().split('.').next().unwrap().to_owned();
        let group = doc.root.as_ref().unwrap().get("GroupSetting").unwrap().get(&name).unwrap().clone();
        assert!(matches!(group.get("Hash"), Some(Node::UInt(_))));
        let light = group.get("PlacementSetting").unwrap().get(&name).unwrap();
        assert!(matches!(light.get("RandomHash"), Some(Node::UInt(_))));
        let at = light.get("Position").unwrap();
        for (key, v) in [("X", 1.0), ("Y", 2.5), ("Z", -3.0)] {
            assert_eq!(at.get(key), Some(&Node::Float(v)), "{key}");
        }
        assert!(light.get("PointLightSetting").and_then(Node::text).unwrap().contains(&name));
        // (the map then names that scene)
        let map = patch_of(&made, "patches/light-0-map.json");
        assert_eq!(map.target, "Banc/GameBancParam/Village_Child.game__banc__GameBancParam.bgyml");
        assert_eq!(map.ops[0].path, SCENE);
    }

    #[test]
    fn a_lights_look_is_a_colour_or_a_temperature() {
        let look = |def: &str| Document::read(&made(def).unwrap()[0].1).unwrap().root.unwrap();
        let colour = look(DEF);
        assert_eq!(colour.get("Color").unwrap().get("R"), Some(&Node::Float(1.0)));
        assert_eq!(colour.get("IsUseColorTemperature"), Some(&Node::Bool(false)));
        assert_eq!(colour.get("Intensity"), Some(&Node::Float(12.0)));
        assert_eq!(colour.get("IsEnableFlickering"), None);
        let fire = look(&DEF.replace("\"color\": \"#ff8000\"", "\"temperature\": 2000, \"flicker\": true"));
        assert_eq!(fire.get("Color"), None);
        assert_eq!(fire.get("ColorTemperature"), Some(&Node::Float(2000.0)));
        assert_eq!(fire.get("IsUseColorTemperature"), Some(&Node::Bool(true)));
        assert_eq!(fire.get("IsEnableFlickering"), Some(&Node::Bool(true)));
        assert_eq!(fire.get("SourceRadius"), Some(&Node::Float(0.2)));
    }

    type Map = (&'static str, Option<&'static str>, Option<&'static str>);

    /// A game's map parameters (each map, the scene it names, its parent) and its scenes that have groups.
    struct Village(Vec<Map>, Vec<(&'static str, u32)>);

    impl GameFiles for Village {
        fn model_of(&self, name: &str) -> Result<GameModel, String> {
            Err(format!("no model {name}"))
        }
        fn file(&self, path: &str) -> Option<Vec<u8>> {
            let mut root = Dict::new();
            if let Some((_, scene, parent)) = self.0.iter().find(|(map, ..)| params_file(map) == path) {
                if let Some(parent) = parent {
                    let of = format!("Work/{PARAMS}/{parent}.game__banc__GameBancParam.gyml");
                    root.set("$parent", Node::string(&of));
                }
                if let Some(scene) = scene {
                    root.set(SCENE, Node::string(&format!("Work/{DIR}/{SCENE}/{scene}.game__gfx__{SCENE}.gyml")));
                }
            } else if let Some((_, hash)) = self.1.iter().find(|(scene, _)| scene_file(scene) == path) {
                root.set("GroupSetting", Node::Dict(Dict::new()));
                root.set("Hash", Node::UInt(*hash));
            } else if path == scene_file("Bare") {
                root.set("Hash", Node::UInt(9));
            } else {
                return None;
            }
            Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().ok()
        }
        fn list(&self, dir: &str) -> Option<Vec<String>> {
            assert_eq!(dir, PARAMS);
            Some(
                self.0
                    .iter()
                    .map(|(map, ..)| file_name(&params_file(map)).to_owned())
                    .chain(["x.txt".into()])
                    .collect(),
            )
        }
        fn spelled(&self, path: &str) -> Option<String> {
            self.0.iter().map(|(map, ..)| params_file(map)).find(|p| p.eq_ignore_ascii_case(path))
        }
        fn schedule_of(&self, actor: &str) -> Result<GameSchedule, String> {
            Err(format!("no actor {actor}"))
        }
        fn animations_of(&self, actor: &str) -> Result<Vec<String>, String> {
            Err(format!("no actor {actor}"))
        }
        fn plays(&self, _: &[String], _: &[&str]) -> bool {
            false
        }
    }

    /// What a light makes in a game of these maps: each map it changes, the scene its new one is a copy of, how its
    /// parameters name it, and the new one's ops.
    fn in_game(def: &str, maps: &[Map]) -> Result<Vec<(String, String, OpKind, usize)>, String> {
        let game = Village(maps.to_vec(), vec![("Lamps", 5), ("Fires", 6), (EMPTY, 7)]);
        let mut c = Content::new("a/b", "");
        c.declare("light", def.as_bytes()).map_err(|e| e.to_string())?;
        let made = files(&c, &Game { files: Some(&game), ..Game::default() }).map_err(|e| e.to_string())?;
        let name = |path: &str| stem(path).unwrap().to_owned();
        Ok((0..(made.len() - 1) / 2)
            .map(|k| {
                let scene = patch_of(&made, &format!("patches/light-{k}-scene.json"));
                let map = patch_of(&made, &format!("patches/light-{k}-map.json"));
                assert_eq!(name(&scene.target), scene_of(&name(&map.target)));
                (name(&map.target), name(scene.from.as_deref().unwrap()), map.ops[0].op, scene.ops.len())
            })
            .collect())
    }

    /// A map keeps the lights it had: its scene is a copy of the one its parameters name, their own or a parent's, and
    /// the name of the copy is set where they had one of their own, added where a parent's was theirs.
    #[test]
    fn a_map_keeps_the_lights_it_had() {
        let now = |maps: &[Map]| {
            let made = in_game(DEF, maps).unwrap();
            assert_eq!((made.len(), made[0].0.as_str(), made[0].3), (1, "Village_Child", 4));
            (made[0].1.clone(), made[0].2)
        };
        let (own, others) = (("Village_Child", Some("Lamps"), None), ("Other", Some("Fires"), None));
        assert_eq!(now(&[own, others]), ("Lamps".to_owned(), OpKind::Set));
        let by_parent = [("Village_Child", None, Some("Village_Any")), ("Village_Any", None, Some("Other")), others];
        assert_eq!(now(&by_parent), ("Fires".to_owned(), OpKind::Add));
        assert_eq!(now(&[("Village_Child", None, None)]), (EMPTY.to_owned(), OpKind::Add), "it had none");
        assert_eq!(now(&[others]), (EMPTY.to_owned(), OpKind::Add), "a mod's map");
        let round = [("Village_Child", None, Some("Village_Child"))];
        assert_eq!(now(&round), (EMPTY.to_owned(), OpKind::Add), "its own parent: looked through no further");
        // (a scene with no groups, as the adult's Zora's Fountain: nothing to add a light to)
        assert_eq!(now(&[("Village_Child", Some("Bare"), None)]), (EMPTY.to_owned(), OpKind::Set));
        assert_eq!(now(&[("Village_Child", Some("OfAMod"), None)]), ("OfAMod".to_owned(), OpKind::Set));
    }

    /// The maps that have their lights through the one lit keep what they had, in a scene of their own.
    #[test]
    fn a_light_reaches_no_map_that_borrowed_the_lights() {
        let maps = |scene| {
            [
                ("Village_Child", scene, None),
                ("Village_Adult", None, Some("Village_Child")),
                ("Stage", None, Some("Village_Adult")),
                ("Own", Some("Fires"), Some("Village_Child")),
                ("Apart", None, None),
            ]
        };
        let of = |map: &str, from: &str, op, ops| (map.to_owned(), from.to_owned(), op, ops);
        let (set, add) = (OpKind::Set, OpKind::Add);
        let lamps =
            [of("Village_Child", "Lamps", set, 4), of("Stage", "Lamps", add, 1), of("Village_Adult", "Lamps", add, 1)];
        assert_eq!(in_game(DEF, &maps(Some("Lamps"))).unwrap(), lamps);
        // (one that had no lights lends none of the new ones)
        let none = in_game(DEF, &maps(None)).unwrap();
        assert_eq!(none[1..], [of("Stage", EMPTY, add, 1), of("Village_Adult", EMPTY, add, 1)]);
        // (the adult's alone: the child's stays as it is; both ages: each has its light)
        let adult = in_game(&DEF.replace("\"child\"", "\"adult\""), &maps(Some("Lamps"))).unwrap();
        assert_eq!(adult, [of("Village_Adult", "Lamps", add, 4), of("Stage", "Lamps", add, 1)]);
        let both = in_game(&DEF.replace("\"child\"", "\"both\""), &maps(Some("Lamps"))).unwrap();
        assert_eq!(
            both,
            [of("Village_Child", "Lamps", set, 4), of("Village_Adult", "Lamps", add, 4), of("Stage", "Lamps", add, 1)]
        );
        // (the op of a copy changes nothing: its own hash)
        let game = Village(maps(Some("Lamps")).to_vec(), vec![("Lamps", 5)]);
        let mut c = Content::new("a/b", "");
        c.declare("light", DEF.as_bytes()).unwrap();
        let made = files(&c, &Game { files: Some(&game), ..Game::default() }).unwrap();
        let had = game.file(&scene_file("Lamps")).unwrap();
        let mut doc = Document::read(&had).unwrap();
        let done = apply(&mut doc, &[PatchUse { patch: &patch_of(&made, "patches/light-1-scene.json"), layer: 0 }]);
        assert!(done.failures.is_empty(), "{:?}", done.failures);
        assert_eq!(doc.write().unwrap(), had);
    }

    /// A map of the game's has the light in the versions the game has, by its own spelling; an age it has not is refused.
    #[test]
    fn a_light_is_in_the_versions_the_game_has() {
        let maps = [("Village_Adult", Some("Lamps"), None), ("Temple", Some("Fires"), None)];
        let of = |map: &str, age: &str| {
            let made = in_game(&DEF.replace("Village", map).replace("\"age\": \"child\", ", age), &maps)?;
            Ok::<_, String>(made.into_iter().map(|m| m.0).collect::<Vec<_>>())
        };
        assert_eq!(of("Village", "").unwrap(), ["Village_Adult"]);
        assert_eq!(of("village", "").unwrap(), ["Village_Adult"], "as the game spells it");
        let why = of("Village", "\"age\": \"child\", ").unwrap_err();
        assert!(why.contains("Lamp") && why.contains("is of the age \"adult\""), "{why}");
        assert!(of("Temple", "").unwrap_err().contains("is of the age \"none\""));
        assert_eq!(of("Temple", "\"age\": \"none\", ").unwrap(), ["Temple"]);
        assert_eq!(of("Mine", "").unwrap(), ["Mine_Child", "Mine_Adult"], "a mod's map: as the light says");
    }

    /// The age picks the maps: one, both, or the map of no age.
    #[test]
    fn a_light_is_in_the_maps_of_its_ages() {
        let maps = |age: &str| {
            let made = made(&DEF.replace("\"age\": \"child\", ", age)).unwrap();
            let target = |k: usize| patch_of(&made, &format!("patches/light-{k}-map.json")).target;
            (0..(made.len() - 1) / 2).map(target).collect::<Vec<_>>()
        };
        assert_eq!(maps("\"age\": \"child\", "), [params_file("Village_Child")]);
        assert_eq!(maps("\"age\": \"adult\", "), [params_file("Village_Adult")]);
        assert_eq!(maps("\"age\": \"none\", "), [params_file("Village")]);
        for both in ["", "\"age\": \"both\", "] {
            assert_eq!(maps(both), [params_file("Village_Child"), params_file("Village_Adult")]);
        }
    }

    /// Two lights of one map are in one patch of it; both ages are two maps.
    #[test]
    fn a_maps_lights_are_together() {
        let mut c = Content::new("a/b", "");
        c.declare("light", DEF.as_bytes()).unwrap();
        c.declare("light", DEF.replace("Lamp", "Other").replace("\"age\": \"child\", ", "").as_bytes()).unwrap();
        let made = files(&c, &Game::default()).unwrap();
        assert_eq!(made.len(), 2 + 2 * 2);
        assert_eq!(patch_of(&made, "patches/light-0-scene.json").ops.len(), 8);
        assert_eq!(patch_of(&made, "patches/light-1-scene.json").ops.len(), 4);
    }

    /// Lights of one id in two mods and of two ids in one, in a map: each its own name, look and hashes, and both mods'
    /// patches apply to the map whole.
    #[test]
    fn lights_of_one_map_keep_apart() {
        let of = |mod_id: &str| {
            let mut c = Content::new(mod_id, "");
            c.declare("light", DEF.as_bytes()).unwrap();
            c.declare("light", DEF.replace("Lamp", "Lamp2").as_bytes()).unwrap();
            assert!(c.declare("light", DEF.as_bytes()).is_err(), "an id is one light's");
            files(&c, &Game::default()).unwrap()
        };
        let mods = [of("a/b"), of("c/d")];
        let new = |key: Option<&str>| {
            let mut root = Dict::new();
            if let Some(key) = key {
                root.set(key, Node::Dict(Dict::new()));
            }
            Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }
        };
        let (mut scene, mut map) = (new(Some("GroupSetting")), new(None));
        let mut looks = Vec::new();
        for made in &mods {
            for (doc, path) in [(&mut scene, "patches/light-0-scene.json"), (&mut map, "patches/light-0-map.json")] {
                let done = apply(doc, &[PatchUse { patch: &patch_of(made, path), layer: 0 }]);
                assert!(done.failures.is_empty(), "{path}: {:?}", done.failures);
            }
            looks.extend(made.iter().map(|(p, _)| p).filter(|p| p.starts_with("romfs/")));
        }
        looks.sort_unstable();
        looks.dedup();
        assert_eq!(looks.len(), 4);
        let groups = scene.root.as_ref().unwrap().get("GroupSetting").unwrap().as_dict().unwrap();
        let mut hashes: Vec<u32> = groups
            .iter()
            .map(|(_, g)| match g.get("Hash") {
                Some(Node::UInt(h)) => *h,
                other => panic!("{other:?}"),
            })
            .collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), 4);
    }

    /// More lights than one patch holds are several, each one the loader reads.
    #[test]
    fn many_lights_are_several_patches() {
        let mut c = Content::new("a/b", "");
        for n in 0..=LIGHTS {
            c.declare("light", DEF.replace("Lamp", &format!("ALampOfTheLongestName{n:03}")).as_bytes()).unwrap();
        }
        let made = files(&c, &Game::default()).unwrap();
        assert_eq!(patch_of(&made, "patches/light-0-scene.json").ops.len(), 4 * LIGHTS);
        assert_eq!(patch_of(&made, "patches/light-0-scene-0001.json").ops.len(), 4);
    }

    #[test]
    fn two_lights_of_one_name_in_other_letters_are_refused() {
        let mut c = Content::new("test/lit", "");
        let of = |id: &str, color: &str| DEF.replace("Lamp", id).replace("#ff8000", color);
        c.declare("light", of("Lamp", "#ff0000").as_bytes()).unwrap();
        let why = c.declare("light", of("lamp", "#0000ff").as_bytes()).unwrap_err().to_string();
        assert!(why.contains("the mod's light \"Lamp\" has this name in other letters"), "{why}");
        // (another mod's, and another name, are other files)
        c.declare("light", of("Lamp2", "#0000ff").as_bytes()).unwrap();
        Content::new("test/other", "").declare("light", of("lamp", "#0000ff").as_bytes()).unwrap();
    }

    #[test]
    fn what_no_light_can_be_is_refused() {
        let why = |from: &str, to: &str| made(&DEF.replace(from, to)).unwrap_err();
        assert!(why("#ff8000", "orange").contains("\"color\" is \"#rrggbb\""));
        assert!(why("\"intensity\": 12", "\"temperature\": 2000").contains("one of them"));
        assert!(why("\"intensity\": 12", "\"intensity\": -1").contains("0 to 10000"));
        assert!(why("[1, 2.5, -3]", "[1, 2.5]").contains("\"position\" is [x, y, z]"));
        assert!(why("\"intensity\": 12", "\"radius\": 0").contains("radius"));
        assert!(why("\"intensity\": 12", "\"flicker\": 1").contains("flicker"));
        assert!(why("\"color\": \"#ff8000\"", "\"temperature\": 900").contains("1000 to 20000"));
        assert!(why("child", "old").contains("\"age\" is"));
        assert!(why("Village", "../Village").contains("\"map\" is a map's name"));
        assert!(why("intensity", "strength").contains("strength"));
    }
}
