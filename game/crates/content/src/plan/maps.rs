//! `content.map`, `content.entrance` and `content.exit`: maps of the mod's, places Link arrives at, and the ways there.
//!
//! **A map** is a row of the map table (`GameBancInfo`: the layout it loads), its parameters (`Banc/GameBancParam`: its
//! sky, its light, its rules), two layouts (`Banc/<map>/<map>_Static` and `_Dynamic`), its start positions
//! (`Banc/BancBasedResource/StartPos`), its baked light and its collision. A map of the mod's takes the parameters and the
//! baked light of one of the game's (`like`), or starts from a base of ours ([`settings`]), and its layouts start empty:
//! `place()` fills them.
//!
//! **An entrance** is what the game's own arrivals have: a start position of its map (looked up by the name the map change
//! gives, and placed in the map as well, as each of the game's is), and an entrance actor of that name in the map, with an anchor Link walks to as he leaves and one his horse
//! stands at. The actor registers itself as it starts, and the game holds about five that are near each other: with more,
//! an arrival at one that came later never starts. So an entrance is there only while its own flag is set, which
//! `world.travelTo` sets as it asks for the map, and clears those of the map's other entrances.
//!
//! **An exit** is a box: Link in it is taken to an entrance, by the host (the game's own loading zones are bodies baked into
//! a map's collision, tied to their entrance actor).

use super::declare::{game_name_ok, map_files, map_name_ok, number_list};
use super::outputs::{Game, GameFiles, OutputError, OutputFile, json_str, numbers, srt_hash, triple};
use super::{Content, Decl, Kind, cut, place_hash, settings, str_field};
use crate::byml::{Dict, Document, Node};
use crate::collision;
use crate::json::Json;

use std::f64::consts::PI;

type R<T = ()> = Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// The start positions' file.
const START_POS: &str = "Banc/BancBasedResource/StartPos.byml.zs";
/// The named areas' file, which has every map of the game's, one with no area with empty lists.
const LOCATION_AREA: &str = "Banc/BancBasedResource/LocationArea.byml.zs";
/// The most characters of an entrance's name in the Teleport list.
const TITLE: usize = 40;
/// The event that plays as Link arrives, when an entrance names none.
const ARRIVE: &str = "Dm_SY_BancChangeArrive";
/// What a map's parameters say of its own layout (its terrain, grass, lamps, people, foes placed by themselves, wet ground
/// and the files its ground and its walking mesh are in), which a map of the mod's has none of.
const PARAMS_LEFT_OUT: [&str; 23] = [
    "EnemyAutoPlacementParams",
    "EnvAnimalMgrParam",
    "FoliageScene",
    "HeightMapParam",
    "IsRaffleRichardAppearPos",
    "LocationalLightScenePlacement",
    "NavMeshSceneAndConditionUnits",
    "NavMeshSceneName",
    "NpcIgnoreFootIKAreaInfoArray",
    "OptimizeChangeBancUnits",
    "StaticCompoundMode",
    "StaticCompoundUnitSize",
    "TeraRigidBodyUnitSize",
    "TerrainSceneCategoryForBake",
    "TerrainSceneEnableSDS",
    "TerrainSceneName",
    "TerrainScenePosition",
    "UseNpcIgnoreFootIKArea",
    "VolumeStatsMode",
    "VolumeStatsUnitSize",
    "VolumeStatsWorldName",
    "WetAreaParam",
    "$parent",
];
/// The parameter that says how a map's walking mesh is kept, and the game's word for "in one file" (most maps'; a field's
/// is in tiles, named by their places), written as its hash.
const NAV_MODE: (&str, &str) = ("NavMeshMgrMode", "Single");
/// Parents of a map's parameters, at most (the game's have two).
const PARENTS: usize = 8;
/// How far a map's world goes from its middle, at least, in metres: as most of the game's. A small room's is 125, which a
/// mod's ground may be larger than.
const WORLD: i32 = 1000;

// ---- the checks

/// What a map itself may say, beside its settings ([`settings::SETTINGS`]) and its lists ([`super::whole::lists`]).
const MAP_KEYS: [&str; 7] = ["id", "like", "name", "collision", "navmesh", "params", "bake"];

/// A map (`{ id, like, name, collision, navmesh, params, bake }` and its settings): its game name.
pub(super) fn map_ok(c: &Content, d: &Json) -> R<String> {
    for (k, _) in d.as_object().unwrap_or_default() {
        let setting = settings::SETTINGS.iter().any(|s| s.key == k);
        if !setting && !MAP_KEYS.contains(&k.as_str()) {
            let own = MAP_KEYS.into_iter().chain(settings::SETTINGS.iter().map(|s| s.key)).collect::<Vec<_>>();
            bail!("a map has \"{}\", which is not one of {}, {}", cut(k, 40), own.join(", "), super::whole::lists());
        }
    }
    settings::ok(d)?;
    let line = |t: &str| !t.trim().is_empty() && t.chars().count() <= TITLE && !t.chars().any(char::is_control);
    let name_ok = |n: &Json| match n.as_object() {
        Some(by) => {
            !by.is_empty() && by.iter().all(|(l, t)| (1..=16).contains(&l.len()) && t.as_str().is_some_and(line))
        }
        None => n.as_str().is_some_and(line),
    };
    if d.get("name").is_some_and(|n| !name_ok(n)) {
        bail!(
            "a map's \"name\" is what the player reads: one line of at most {TITLE} characters, or an object of \
             language: line ({{ \"en\": \"The Cave\", \"fr\": \"La grotte\" }})"
        );
    }
    if let Some(of) = d.get("collision") {
        collision_ok(of)?;
    }
    if let Some(n) = d.get("navmesh") {
        let model = n.as_str().is_some_and(|f| super::declare::file_ok(f) && f.ends_with(".glb"));
        if !model && n.as_bool().is_none() {
            bail!(
                "a map's \"navmesh\", where the game's characters walk by themselves, is true (made of its collision's \
                 model, when left out), false (none), or a plainer model of the mod's to make it of (.glb)"
            );
        }
        if n.as_bool() == Some(true) && ground_model(d).is_none() {
            bail!(
                "a map's \"navmesh\": true is made of its collision's model, and it has none (.glb): give a model here"
            );
        }
    }
    if d.get("bake").is_some_and(|b| b.as_bool().is_none()) {
        bail!("a map's \"bake\" is true (the baked light of the game's map it is like, when left out) or false");
    }
    if d.get("params").is_some_and(|p| p.as_object().is_none_or(|m| m.len() > 64)) {
        bail!("a map's \"params\" is an object of at most 64 paths of its parameters and their values");
    }
    // (its files are named by its id, and a PC's file system may not tell the case apart: one map's would be the other's)
    let id = str_field(d, "id").unwrap_or_default();
    if let Some(other) = c.decls.iter().find(|e| e.kind == Kind::Map && e.id != id && e.id.eq_ignore_ascii_case(id)) {
        bail!("a map's id is its own in any case: \"{}\" is declared already", other.id);
    }
    Ok(format!("{}_{}", c.word, id))
}

/// The model a map's ground is made of, when it is made of one.
fn ground_model(d: &Json) -> Option<&str> {
    let of = d.get("collision")?;
    of.as_str().or_else(|| str_field(of, "model")).filter(|f| f.ends_with(".glb"))
}

/// The model a map's walking mesh is made of: the one it names, else its ground's; `None` for none.
fn walk_model(d: &Json) -> Option<&str> {
    match d.get("navmesh") {
        Some(Json::Bool(false)) => None,
        Some(n) if n.as_str().is_some() => n.as_str(),
        _ => ground_model(d),
    }
}

/// The game's actor a map's walking mesh is carried by: the Shadow Temple's ship, the one the game makes a mesh of as it
/// loads. With no file of a mesh named it makes one of the actor's body, which is the map's ([`collision::walking`]);
/// without its AI it stays where it is.
const CARRIER: &str = "Obj_ShadowTemple_PaddleShip_A_01";
/// How far under the map's first entrance the carrier is, in metres: the ship is out of sight there.
const UNDER: f64 = 60.0;

/// The carrier's id: no id a mod may give (they have no `_`).
fn carrier_id(map: &str) -> String {
    format!("{map}_Walk")
}

/// The body of a map's carrier, a shape file, without what a file of the game's is named by after it.
fn walk_shape(name: &str) -> String {
    format!("Phive/Shape/Dcc/{name}__Walk")
}

/// The actor a map needs beside what the mod declared: its walking mesh's carrier.
pub(super) fn carrier(d: &Json, name: &str) -> Option<String> {
    walk_model(d)?;
    Some(format!(
        "{{\"id\": \"{}\", \"from\": \"{CARRIER}\", \"components\": {{\"DynamicNavMesh\": {{\"NavMeshSourceFileName\": \
         \"\"}}, \"Physics\": {{\"ControllerSetPath/ShapeNamePathAry/1/FilePath/PhshMesh\": [{{\"PhshMeshPath\": \
         \"Work/{}.phsh\"}}]}}}}, \"remove\": [\"AIInfoRef\"]}}",
        carrier_id(str_field(d, "id").unwrap_or_default()),
        walk_shape(name)
    ))
}

/// Where a map's carrier stands: under its first entrance, on whole metres (the mesh's corners stay on their steps).
fn carrier_at(c: &Content, map: &str) -> [f64; 3] {
    let first = c.decls.iter().find(|e| e.kind == Kind::Entrance && str_field(&e.json, "map") == Some(map));
    let [x, y, z] = first.map_or([0.0; 3], |e| numbers(e.json.get("position"), 1.0, 0.0));
    [x.round(), (y - UNDER).round(), z.round()]
}

/// The game's plane a box of water is drawn by, unless it names another: flat, [`WATER_SIDE`] metres a side.
const WATER_PLANE: &str = "Obj_WaterPlane_A_01";
const WATER_SIDE: f64 = 10.0;

/// The actor that draws a box of water's surface, `None` for one the mod draws itself.
fn surface(water: &Json) -> Option<&str> {
    match water.get("surface") {
        Some(s) => s.as_str(),
        None => matches!(str_field(water, "kind"), None | Some("water")).then_some(WATER_PLANE),
    }
}

/// What the maps' own parts are: each map's carrier, and the surfaces of its water, by the map file they go into.
fn parts(c: &Content) -> FileOps {
    let mut out: FileOps = Vec::new();
    for e in c.decls.iter().filter(|e| e.kind == Kind::Map) {
        let file = |layer: &str| map_files(&e.name, Some("none"), Some(layer)).remove(0);
        if walk_model(&e.json).is_some() {
            let (file, id) = (file("dynamic"), carrier_id(&e.id));
            let hash = place_hash(&c.mod_id, &file, &id);
            let made = c.decls.iter().find(|d| d.made && d.id == id);
            let actor = made.map_or("", |d| d.name.as_str());
            op_into(&mut out, file, placed(hash, actor, "Walk", carrier_at(c, &e.name), 0.0, ""));
        }
        let water = e.json.get("collision").and_then(|of| of.get("water")).and_then(Json::as_array);
        for (k, w) in water.unwrap_or_default().iter().enumerate() {
            let Some(actor) = surface(w) else { continue };
            let file = file("static");
            let hash = place_hash(&c.mod_id, &file, &format!("{}@water{k}", e.id));
            let size = numbers(w.get("size"), 1.0 / WATER_SIDE, 0.0);
            let turn = w.get("face").and_then(Json::as_f64).unwrap_or(0.0) * PI / 180.0;
            let at = numbers(w.get("top"), 1.0, 0.0);
            let more = format!(", \"Scale\": {}", triple(&[size[0], 1.0, size[2]]));
            op_into(&mut out, file, placed(hash, actor, &format!("Water{k}"), at, turn, &more));
        }
    }
    out
}

/// A map's collision: a file the game reads, or a model and what its parts are.
fn collision_ok(of: &Json) -> R {
    let file_ok = super::declare::file_ok;
    let model = |f: &str| file_ok(f) && f.ends_with(".glb");
    if let Some(f) = of.as_str() {
        if !model(f) && !(file_ok(f) && (f.ends_with(".bphsc") || f.ends_with(".bphsc.zs"))) {
            bail!(
                "a map's \"collision\" is a model of the mod's (.glb), or a static compound body the game reads (.bphsc), \
                 or {{ model, ground, materials, water }}"
            );
        }
        return Ok(());
    }
    for (k, _) in of.as_object().unwrap_or_default() {
        if !["model", "ground", "materials", "water"].contains(&k.as_str()) {
            bail!("a map's collision has \"{}\", which is not one of model, ground, materials, water", cut(k, 40));
        }
    }
    if !str_field(of, "model").is_some_and(model) {
        bail!("a map's collision's \"model\" is a file of the mod's: a .glb model");
    }
    let grounds = || collision::GROUNDS.map(|(n, _)| n).join(", ");
    if of.get("ground").is_some_and(|g| !g.as_str().is_some_and(|g| collision::ground_of(g).is_some())) {
        bail!("a map's collision's \"ground\" is one of {}", grounds());
    }
    let materials = of.get("materials");
    if materials.is_some_and(|m| m.as_object().is_none_or(|m| m.len() > 256)) {
        bail!("a map's collision's \"materials\" is an object of the model's materials' names and their grounds");
    }
    for (k, g) in materials.and_then(Json::as_object).unwrap_or_default() {
        if !g.as_str().is_some_and(|g| g == collision::NO_GROUND || collision::ground_of(g).is_some()) {
            bail!("a map's collision's material \"{}\" is one of {}, or none", cut(k, 60), grounds());
        }
    }
    let water = of.get("water");
    if water.is_some_and(|w| w.as_array().is_none_or(|w| w.len() > collision::WATER)) {
        bail!("a map's collision's \"water\" is a list of at most {} boxes of water", collision::WATER);
    }
    for w in water.and_then(Json::as_array).unwrap_or_default() {
        for (k, _) in w.as_object().unwrap_or_default() {
            if !["top", "size", "face", "kind", "surface"].contains(&k.as_str()) {
                bail!("a box of water has \"{}\", which is not one of top, size, face, kind, surface", cut(k, 40));
            }
        }
        let sides = w.get("size").and_then(Json::as_array).unwrap_or_default();
        let positive = sides.iter().all(|v| v.as_f64().is_some_and(|v| (v as f32) > 0.0));
        if !number_list(w.get("top"), 3) || !number_list(w.get("size"), 3) || !positive {
            bail!(
                "a box of water has \"top\", the middle of its surface ([x, y, z]), and \"size\", its sides ([across, deep, \
                 across], each above 0)"
            );
        }
        if w.get("face").is_some_and(|f| !f.as_f64().is_some_and(|f| f.abs() <= 360.0)) {
            bail!("a box of water's \"face\" is the way it is turned, in degrees about y (-360 to 360)");
        }
        if w.get("kind").is_some_and(|k| !k.as_str().is_some_and(|k| collision::water_of(k).is_some())) {
            bail!("a box of water's \"kind\" is \"water\" (when left out), \"lava\" or \"bog\"");
        }
        if w.get("surface").is_some_and(|s| *s != Json::Bool(false) && !s.as_str().is_some_and(game_name_ok)) {
            bail!(
                "a box of water's \"surface\" is the game's actor that draws it, flat and 10 m a side ({WATER_PLANE} for \
                 water, when left out), or false (you draw it yourself)"
            );
        }
    }
    Ok(())
}

/// A map's collision, in the stage's folder.
fn ground_file(name: &str) -> String {
    format!("romfs/Phive/StaticCompoundBody/{name}/{name}.Nin_Ounce_NVN2.bphsc.zs")
}

/// The recipe of a map's collision, or the file it is.
fn collision_from(e: &Decl, of: &Json) -> String {
    let file = of.as_str().or_else(|| str_field(of, "model")).unwrap_or_default();
    if !file.ends_with(".glb") {
        return if file.ends_with(".zs") { file.to_owned() } else { format!("zs:{file}") };
    }
    let mut spec = format!("{{\"map\": \"{}\"", e.name);
    for key in ["ground", "materials", "water"] {
        if let Some(v) = of.get(key) {
            spec.push_str(&format!(", \"{key}\": {}", e.raw(v)));
        }
    }
    spec.push('}');
    crate::assets::recipe::collision(&spec, file)
}

/// The recipe of a map's walking mesh: its ground's, seen from where the carrier stands (`walk`). Of its ground's own
/// model, what is not solid is not walked on either.
fn walk_from(e: &Decl, model: &str, at: [f64; 3]) -> String {
    let mut spec = format!("{{\"map\": \"{}\", \"walk\": [{:?}, {:?}, {:?}]", e.name, at[0], at[1], at[2]);
    if let Some(v) =
        e.json.get("collision").and_then(|of| of.get("materials")).filter(|_| ground_model(&e.json) == Some(model))
    {
        spec.push_str(&format!(", \"materials\": {}", e.raw(v)));
    }
    spec.push('}');
    crate::assets::recipe::collision(&spec, model)
}

/// The maps a declaration is in, by the names the game has for them, a child's first: `<map>_Child` and `<map>_Adult`, or
/// the map of no age.
fn map_names(d: &Json) -> [Option<String>; 2] {
    let map = str_field(d, "map").unwrap_or_default();
    let age = str_field(d, "age");
    if age == Some("none") {
        let name = map.rsplit('/').next().unwrap_or(map).to_owned();
        return [Some(name.clone()), Some(name)];
    }
    let of = |suffix: &str, other: &str| (age != Some(other)).then(|| format!("{map}_{suffix}"));
    [of("Child", "adult"), of("Adult", "child")]
}

pub(super) fn map_and_age_ok(c: &Content, d: &Json, what: &str) -> R {
    let age = str_field(d, "age");
    if d.get("age").is_some() && !matches!(age, Some("child" | "adult" | "both" | "none")) {
        bail!("{what}'s \"age\" is \"child\", \"adult\" or \"both\", or \"none\" (a map of no age)");
    }
    if !str_field(d, "map").is_some_and(|m| map_name_ok(m, age)) {
        bail!(
            "{what}'s \"map\" is a map's name (SomeVillage; with age \"none\" one of map()'s, SomeDungeon or Folder/SomeMap)"
        );
    }
    own_map_age_ok(c, d, what)
}

/// A map of the mod's own has one layout, of no age: `<map>_Child` and `<map>_Adult` are maps nothing makes.
pub(super) fn own_map_age_ok(c: &Content, d: &Json, what: &str) -> R {
    let map = str_field(d, "map").unwrap_or_default();
    if str_field(d, "age") != Some("none") && c.decls.iter().any(|e| e.kind == Kind::Map && e.name == map) {
        bail!("{what} in a map of the mod's own has \"age\": \"none\": the map is one for both ages");
    }
    Ok(())
}

/// An entrance (`{ id, map, age, position, face, leave, boot, always, title,
/// listed }`): the start position's name.
pub(super) fn entrance_ok(c: &Content, d: &Json) -> R<String> {
    for (k, _) in d.as_object().unwrap_or_default() {
        if !["id", "map", "age", "position", "face", "leave", "boot", "always", "title", "listed"].contains(&k.as_str())
        {
            bail!(
                "an entrance has \"{}\", which is not one of id, map, age, position, face, leave, boot, always, title, \
                 listed",
                cut(k, 40)
            );
        }
    }
    map_and_age_ok(c, d, "an entrance")?;
    if !number_list(d.get("position"), 3) {
        bail!("an entrance's \"position\" is [x, y, z]: where Link arrives");
    }
    if d.get("face").is_some_and(|f| !f.as_f64().is_some_and(|f| f.abs() <= 360.0)) {
        bail!("an entrance's \"face\" is the way Link faces as he arrives, in degrees about y (-360 to 360)");
    }
    if d.get("leave").is_some_and(|l| !number_list(Some(l), 3)) {
        bail!("an entrance's \"leave\" is [x, y, z]: where Link walks to as he leaves by it");
    }
    if d.get("boot").is_some_and(|b| !b.as_str().is_some_and(game_name_ok)) {
        bail!("an entrance's \"boot\" is the event that plays as Link arrives ({ARRIVE} when left out)");
    }
    if d.get("always").is_some_and(|a| a.as_bool().is_none()) {
        bail!(
            "an entrance's \"always\" is true (there without world.travelTo: an exit of the game's leads to it) or false"
        );
    }
    let title_ok = |t: &str| !t.trim().is_empty() && t.chars().count() <= TITLE && !t.chars().any(char::is_control);
    if d.get("title").is_some_and(|t| !t.as_str().is_some_and(title_ok)) {
        bail!("an entrance's \"title\" is its name in the Teleport list: one line of at most {TITLE} characters");
    }
    if d.get("listed").is_some_and(|l| l.as_bool().is_none()) {
        bail!("an entrance's \"listed\" is true (in the Cheats tab's Teleport list) or false");
    }
    let name = format!("{}_{}", c.word, str_field(d, "id").unwrap_or_default());
    Ok(name)
}

/// An exit (`{ id, map, age, center, size, face, to, when }`): its name, the mod's word and its id.
pub(super) fn exit_ok(c: &Content, d: &Json) -> R<String> {
    for (k, _) in d.as_object().unwrap_or_default() {
        if !["id", "map", "age", "center", "size", "face", "to", "when"].contains(&k.as_str()) {
            bail!("an exit has \"{}\", which is not one of id, map, age, center, size, face, to, when", cut(k, 40));
        }
    }
    map_and_age_ok(c, d, "an exit")?;
    if !number_list(d.get("center"), 3) {
        bail!("an exit's \"center\" is [x, y, z]: the middle of its box");
    }
    let size = d.get("size");
    let positive =
        size.and_then(Json::as_array).unwrap_or_default().iter().all(|v| v.as_f64().is_some_and(|v| v > 0.0));
    if !number_list(size, 3) || !positive {
        bail!("an exit's \"size\" is [x, y, z]: its box's sides, each above 0");
    }
    if d.get("face").is_some_and(|f| !f.as_f64().is_some_and(|f| f.abs() <= 360.0)) {
        bail!("an exit's \"face\" is the way its box is turned, in degrees about y (-360 to 360)");
    }
    super::declare::when_ok(c, d, "an exit's \"when\"")?;
    let to = str_field(d, "to").unwrap_or_default();
    let own = |f: &dyn Fn(&Decl) -> bool| c.decls.iter().any(|e| e.kind == Kind::Entrance && f(e));
    let found = match to.split_once(':') {
        None => own(&|e| e.name == to),
        Some(("", id)) => own(&|e| e.id == id),
        // (this mod by its own id: one of its entrances, as ":Id")
        Some((owner, id)) if owner == c.mod_id => own(&|e| e.id == id),
        Some((owner, id)) => mod_manifest::is_mod_id(owner) && super::id_ok(id),
    };
    if !found {
        bail!(
            "an exit's \"to\" is an entrance: entrance()'s result or \":Id\", one of this mod's declared before it, or \
             another mod's (\"owner/name:Id\")"
        );
    }
    if to.len() > 200 {
        bail!("an exit's \"to\" is at most 200 bytes");
    }
    Ok(format!("{}_{}", c.word, str_field(d, "id").unwrap_or_default()))
}

// ---- what the host reads: the arrivals and the exits

/// Where a mod's entrance is, for a travel to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    /// The maps it is in, by the game's names: the child's, the adult's.
    pub maps: [Option<String>; 2],
    /// Its start position.
    pub start: String,
    /// The event that plays as Link arrives.
    pub boot: String,
    /// The flag it is there by, if any.
    pub flag: Option<String>,
}

/// A mod's exit.
#[derive(Debug, Clone, PartialEq)]
pub struct Exit {
    /// The maps it is in, by the game's names.
    pub maps: [Option<String>; 2],
    /// Its box's middle.
    pub center: [f64; 3],
    /// Half its box's sides.
    pub half: [f64; 3],
    /// The way its box is turned, about y, in radians.
    pub turn: f64,
    /// The entrance it leads to: `":Id"` of this mod's, or `"owner/name:Id"`.
    pub to: String,
    /// The flag it is open by, by the game's name for it, and whether set or clear.
    pub when: Option<(String, bool)>,
}

impl Exit {
    /// Whether a point is in its box.
    #[must_use]
    pub fn holds(&self, p: [f64; 3]) -> bool {
        let d: [f64; 3] = std::array::from_fn(|k| p[k] - self.center[k]);
        let (s, c) = self.turn.sin_cos();
        // (the point turned back by the box's turn)
        let local = [d[0] * c - d[2] * s, d[1], d[0] * s + d[2] * c];
        (0..3).all(|k| local[k].abs() <= self.half[k])
    }

    /// Whether Link, his feet at `feet` (`player.state().position`), is in its box: the point [`LINK_FEET_UP`] above
    /// them, so an exit set on a floor holds him standing on it (the game puts his feet a hair under the floor).
    #[must_use]
    pub fn holds_link(&self, feet: [f64; 3]) -> bool {
        self.holds([feet[0], feet[1] + LINK_FEET_UP, feet[2]])
    }
}

/// How far above Link's feet an exit looks for him (m).
pub const LINK_FEET_UP: f64 = 0.1;

/// The flag an entrance is there by: `<word>.Arrive_<id>`, which no `content.flag` of the mod's can be (a flag's id is
/// letters and digits).
fn flag_of(c: &Content, e: &Decl) -> Option<String> {
    (e.json.get("always") != Some(&Json::Bool(true))).then(|| format!("{}.Arrive_{}", c.word, e.id))
}

fn arrival(c: &Content, e: &Decl) -> Arrival {
    Arrival {
        maps: map_names(&e.json),
        start: e.name.clone(),
        boot: str_field(&e.json, "boot").unwrap_or(ARRIVE).to_owned(),
        flag: flag_of(c, e),
    }
}

impl Content {
    /// Whether an output (its path in the stage's folder) is the collision of a map of the mod's: without it Link falls
    /// through the map.
    #[must_use]
    pub fn is_map_ground(&self, path: &str) -> bool {
        self.decls
            .iter()
            .any(|e| e.kind == Kind::Map && e.json.get("collision").is_some() && path == ground_file(&e.name))
    }

    /// Whether the mod declared a map of this name of the game's (`M37444242_Cave`).
    #[must_use]
    pub fn has_map(&self, name: &str) -> bool {
        self.decls.iter().any(|e| e.kind == Kind::Map && e.name == name)
    }

    /// The mod's entrance of an id.
    #[must_use]
    pub fn arrival(&self, id: &str) -> Option<Arrival> {
        self.decls.iter().find(|e| e.kind == Kind::Entrance && e.id == id).map(|e| arrival(self, e))
    }

    /// The mod's entrance of the name `entrance()` gave it.
    #[must_use]
    pub fn arrival_named(&self, name: &str) -> Option<Arrival> {
        self.decls.iter().find(|e| e.kind == Kind::Entrance && e.name == name).map(|e| arrival(self, e))
    }

    /// The id of the mod's entrance of the name `entrance()` gave it.
    #[must_use]
    pub fn arrival_id(&self, name: &str) -> Option<&str> {
        self.decls.iter().find(|e| e.kind == Kind::Entrance && e.name == name).map(|e| e.id.as_str())
    }

    /// The mod's entrances, in their order.
    pub fn arrivals(&self) -> impl Iterator<Item = Arrival> + '_ {
        self.decls.iter().filter(|e| e.kind == Kind::Entrance).map(|e| arrival(self, e))
    }

    /// The name of the map `name` (the game's name for it) the player reads, in the mod's own language, else English, else
    /// the first it has.
    fn map_title(&self, name: &str) -> Option<&str> {
        let n = self.decls.iter().find(|e| e.kind == Kind::Map && e.name == name)?.json.get("name")?;
        let Some(by) = n.as_object() else { return n.as_str() };
        let of = |lang: &str| by.iter().find(|(l, _)| !lang.is_empty() && l.starts_with(lang)).map(|(_, t)| t);
        let own = self.lang.split(['-', '_']).next().unwrap_or_default();
        of(&self.lang).or_else(|| of(own)).or_else(|| of("en")).or_else(|| by.first().map(|(_, t)| t))?.as_str()
    }

    /// The mod's entrances the Teleport list shows, in their order: each one's id and its name there: its `title`, else
    /// its map's `name` (with its id when the map has several), else its id.
    pub fn places(&self) -> impl Iterator<Item = (String, String)> + '_ {
        let listed = |e: &&Decl| e.kind == Kind::Entrance && e.json.get("listed") != Some(&Json::Bool(false));
        let several = move |map: &str| {
            self.decls.iter().filter(listed).filter(|e| str_field(&e.json, "map") == Some(map)).count() > 1
        };
        self.decls.iter().filter(listed).map(move |e| {
            let map = str_field(&e.json, "map").unwrap_or_default();
            let title = match (str_field(&e.json, "title"), self.map_title(map)) {
                (Some(title), _) => title.to_owned(),
                (None, Some(name)) if several(map) => format!("{name}: {}", e.id),
                (None, Some(name)) => name.to_owned(),
                (None, None) => e.id.clone(),
            };
            (e.id.clone(), title)
        })
    }

    /// The mod's exits, in their order.
    pub fn exits(&self) -> impl Iterator<Item = Exit> + '_ {
        self.decls.iter().filter(|e| e.kind == Kind::Exit).map(|e| {
            let to = str_field(&e.json, "to").unwrap_or_default();
            let own = self.decls.iter().find(|x| x.kind == Kind::Entrance && x.name == to);
            Exit {
                maps: map_names(&e.json),
                center: numbers(e.json.get("center"), 1.0, 0.0),
                half: numbers(e.json.get("size"), 0.5, 0.0),
                turn: e.json.get("face").and_then(Json::as_f64).unwrap_or(0.0) * PI / 180.0,
                to: own.map_or_else(|| to.to_owned(), |x| format!(":{}", x.id)),
                when: e.json.get("when").and_then(|w| {
                    let flag = crate::evfl::flag_name(&self.mod_id, str_field(w, "flag")?)?;
                    Some((flag, w.get("not").and_then(Json::as_bool) != Some(true)))
                }),
            }
        })
    }
}

/// The flags of the mod's entrances, as the ops of the flag list's patch.
pub(super) fn flag_ops(c: &Content) -> Vec<String> {
    let of = |e: &Decl| flag_of(c, e);
    let flags = c.decls.iter().filter(|e| e.kind == Kind::Entrance).filter_map(of);
    flags.map(|f| format!("{{\"op\": \"add\", \"name\": {}, \"kind\": \"bool\"}}", json_str(f.as_bytes()))).collect()
}

// ---- what is made

/// An op that adds a placement of the stage's own.
fn placed(hash: u64, actor: &str, name: &str, at: [f64; 3], turn: f64, more: &str) -> String {
    let rot = [0.0, turn, 0.0];
    let srt = [1.0, 1.0, 1.0, 0.0, turn, 0.0, at[0], at[1], at[2]];
    format!(
        "{{\"op\": \"add\", \"hash\": \"0x{hash:016x}\", \"value\": {{\"Gyaml\": \"{actor}\", \"Name\": \"{name}\", \
         \"SRTHash\": {}, \"Translate\": {}, \"Rotate\": {}{more}}}}}",
        srt_hash(&srt),
        triple(&at),
        triple(&rot)
    )
}

/// A file of the entrances' placements, and its ops.
type FileOps = Vec<(String, Vec<String>)>;

fn op_into(list: &mut FileOps, file: String, op: String) {
    match list.iter_mut().find(|(f, _)| *f == file) {
        Some((_, ops)) => ops.push(op),
        None => list.push((file, vec![op])),
    }
}

/// The entrances' placements: each map file's ops, and the start positions' ops.
fn entrances(c: &Content) -> (FileOps, Vec<String>) {
    let (mut files, mut starts): (FileOps, Vec<String>) = (Vec::new(), Vec::new());
    // (the start positions' own placements, in the maps' other layout: after the entrances' files)
    let mut points: FileOps = Vec::new();
    // (the maps of the mod's, whose rows are made here; the game's have theirs)
    let own: Vec<&str> = c.decls.iter().filter(|e| e.kind == Kind::Map).map(|e| e.name.as_str()).collect();
    let mut rows: Vec<(String, Vec<(String, String)>)> = own.iter().map(|m| ((*m).to_owned(), Vec::new())).collect();
    for e in c.decls.iter().filter(|e| e.kind == Kind::Entrance) {
        let (map, age) = (str_field(&e.json, "map").unwrap_or_default(), str_field(&e.json, "age"));
        let at = numbers(e.json.get("position"), 1.0, 0.0);
        let turn = e.json.get("face").and_then(Json::as_f64).unwrap_or(0.0) * PI / 180.0;
        // (the way he faces is into the map: the anchor he leaves by is behind him, the horse's before him)
        let ahead = |d: f64| [at[0] + turn.sin() * d, at[1], at[2] + turn.cos() * d];
        let leave = if e.json.get("leave").is_some() { numbers(e.json.get("leave"), 1.0, 0.0) } else { ahead(-13.6) };
        let presence = flag_of(c, e)
            .map(|f| {
                format!(", \"Presence\": {{\"FlagName\": \"{f}\", \"IsCheckLazy\": false, \"IsNegation\": false}}")
            })
            .unwrap_or_default();
        let names: Vec<String> = match age {
            Some("child") => map_names(&e.json)[0].iter().cloned().collect(),
            Some("adult") => map_names(&e.json)[1].iter().cloned().collect(),
            Some("none") => map_names(&e.json)[0].iter().cloned().collect(),
            _ => map_names(&e.json).into_iter().flatten().collect(),
        };
        for file in map_files(map, age, Some("dynamic")) {
            let hash = place_hash(&c.mod_id, &file, &format!("{}@start", e.id));
            op_into(&mut points, file, placed(hash, "StartPos", &e.name, at, turn, ""));
        }
        for (file, name) in map_files(map, age, Some("static")).into_iter().zip(&names) {
            let hash = |part: &str| place_hash(&c.mod_id, &file, &format!("{}@{part}", e.id));
            let (go, horse) = (hash("go"), hash("horse"));
            let link = |to: u64| {
                format!(
                    "{{\"Dst\": \"0x{to:016x}\", \"Gyaml\": \"Reference\", \"Name\": \"Reference\", \"Src\": \
                     \"0x{:016x}\"}}",
                    hash("entrance")
                )
            };
            let more = format!(
                ", \"Dynamic\": {{\"FirstEventName\": \"Dm_SY_BancChangeGo\", \"NextBancParamNameAdult\": \"{name}\", \
                 \"NextBancParamNameChild\": \"{name}\", \"NextEventName\": \"{ARRIVE}\", \"NextStartPosName\": \
                 \"{start}\"}}, \"Links\": [{}, {}]{presence}",
                link(go),
                link(horse),
                start = e.name
            );
            // (where the game's own entrances put the parts, from reading them: the actor above the ground Link
            // arrives on, here 1 m; the anchor he walks to as he leaves the map where the entrance says, else behind
            // him, 13.6 m, within the game's own range; his horse's ahead of him, 5 m, as the game's own entrances have it)
            let up = [at[0], at[1] + 1.0, at[2]];
            let ops = [
                placed(hash("entrance"), "FieldAndDungeonEntranceEventRequestActor", &e.name, up, turn, &more),
                placed(go, "DestinationAnchor", "FieldDungeonEntranceGo", leave, turn, &presence),
                placed(horse, "DestinationAnchor", "HorsePos", ahead(5.0), turn, &presence),
            ];
            for op in ops {
                op_into(&mut files, file.clone(), op);
            }
            let row = format!("{{\"Rot\": {}, \"Trans\": {}}}", floats([0.0, turn, 0.0]), floats(at));
            match rows.iter_mut().find(|(m, _)| m == name) {
                Some((_, list)) => list.push((e.name.clone(), row)),
                None => starts.push(format!("{{\"op\": \"add\", \"path\": \"{name}/{}\", \"value\": {row}}}", e.name)),
            }
        }
    }
    for (map, list) in rows {
        // (the map's default is its first entrance)
        let first = list.first().map_or_else(
            || format!("{{\"Rot\": {}, \"Trans\": {}}}", floats([0.0; 3]), floats([0.0; 3])),
            |(_, r)| r.clone(),
        );
        let mut all = vec![format!("\"\": {first}")];
        all.extend(list.iter().map(|(n, r)| format!("\"{n}\": {r}")));
        starts.push(format!("{{\"op\": \"add\", \"path\": \"{map}\", \"value\": {{{}}}}}", all.join(", ")));
    }
    files.extend(points);
    (files, starts)
}

/// Three floats as a patch's JSON: a whole number is written with its point, or it would be an int.
fn floats(v: [f64; 3]) -> String {
    format!("[{:?}, {:?}, {:?}]", v[0], v[1], v[2])
}

/// The patches of the maps, the entrances and the start positions: each one's path and text.
pub(super) fn patches(c: &Content, g: &Game<'_>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let patch = |what: &str, target: &str, kind: &str, ops: &[String]| {
        format!(
            "{{\"description\": \"the content stage: {what}\", \"target\": {}, \"{kind}\": [\n  {}\n]}}\n",
            json_str(target.as_bytes()),
            ops.join(",\n  ")
        )
    };
    let (files, starts) = entrances(c);
    for (k, (file, ops)) in files.iter().enumerate() {
        out.push((format!("patches/entrance-{k}.json"), patch("entrances", file, "placements", ops)));
    }
    for (k, (file, ops)) in parts(c).iter().enumerate() {
        out.push((format!("patches/map-{k}.json"), patch("the maps' own parts", file, "placements", ops)));
    }
    if !starts.is_empty() {
        out.push(("patches/starts.json".to_owned(), patch("start positions", START_POS, "ops", &starts)));
    }
    let areas: Vec<String> = c
        .decls
        .iter()
        .filter(|e| e.kind == Kind::Map)
        .map(|e| {
            format!(
                "{{\"op\": \"add\", \"path\": \"{}\", \"value\": {{\"Dungeon\": [], \"LargeZone\": [], \"Zone\": []}}}}",
                e.name
            )
        })
        .collect();
    if !areas.is_empty() {
        out.push(("patches/areas.json".to_owned(), patch("the maps' named areas", LOCATION_AREA, "ops", &areas)));
    }
    let rows: Vec<String> = c
        .decls
        .iter()
        .filter(|e| e.kind == Kind::Map)
        .map(|e| {
            // (its sound is in its row too, with what the game plays by the hour there: the row of the map it sounds as)
            let main = format!("{{\"BancMain\": \"Work/Banc/Scene/{0}/{0}.bcett.json\"}}", e.name);
            let row = match settings::of(&e.json, "sound").or_else(|| settings::game_map(&e.json)) {
                Some(from) => format!("\"from\": {}, \"set\": {main}", json_str(from.as_bytes())),
                None => format!("\"value\": {main}"),
            };
            format!("{{\"op\": \"add\", \"key\": \"{}\", {row}}}", e.name)
        })
        .collect();
    if let Some(table) = g.banc_info.filter(|_| !rows.is_empty()) {
        out.push(("patches/rows-GameBancInfo.json".to_owned(), patch("maps", table, "rows", &rows)));
    }
    out
}

/// The maps of the game's map table (`bytes`, the file `table`), by their rows' keys (`__RowId`), as the row patch finds
/// them.
fn map_keys(bytes: Option<Vec<u8>>, table: &str) -> Result<Vec<String>, String> {
    let doc = bytes.and_then(|b| Document::read(&b).ok());
    let Some(rows) = doc.as_ref().and_then(|d| d.root.as_ref()).and_then(Node::as_array) else {
        return Err(format!("the game's map table ({table}) cannot be read"));
    };
    let key = |r: &Node| r.get("__RowId").and_then(Node::as_bytes).map(|k| String::from_utf8_lossy(k).into_owned());
    Ok(rows.iter().filter_map(key).collect())
}

/// Whether the entrances and exits are in maps there are: a map of the mod's, or one of the game's map table (`keys`, or
/// why it is not read). A name with another mod's word in it is that mod's to have, and is looked for as Link is taken
/// there. Else the game would be asked for a map it has not, and its load never ends.
fn ways_ok(c: &Content, keys: &Result<Vec<String>, String>) -> Result<(), OutputError> {
    let other = |m: &str| super::word_of(m).is_some_and(|w| w != c.word);
    let row_ok = |map: &str| row_ok(keys.as_ref().map_err(Clone::clone)?, map);
    for e in c.decls.iter().filter(|e| matches!(e.kind, Kind::Entrance | Kind::Exit)) {
        for map in map_names(&e.json).iter().flatten() {
            if other(map) || c.decls.iter().any(|m| m.kind == Kind::Map && m.name == *map) {
                continue;
            }
            row_ok(map).map_err(|why| {
                let what = if e.kind == Kind::Exit { "exit" } else { "entrance" };
                let hint = c.own_map_hint(str_field(&e.json, "map").unwrap_or_default());
                OutputError::Map { map: map.clone(), why: format!("the {what} {}: {why}{hint}", e.id) }
            })?;
        }
    }
    // (an adventure's maps of the game's are compared with the map Link is in, as the game writes it)
    for e in c.decls.iter().filter(|e| e.kind == Kind::Adventure) {
        for map in e.json.get("also").and_then(Json::as_array).unwrap_or_default().iter().filter_map(Json::as_str) {
            if !other(map) {
                row_ok(map).map_err(|why| OutputError::Map {
                    map: map.to_owned(),
                    why: format!("the adventure {}: {why}", e.id),
                })?;
            }
        }
    }
    Ok(())
}

/// Whether the game's map table has the row `like`: else why not, naming the row in the game's case when it has one in
/// another.
fn row_ok(keys: &[String], like: &str) -> Result<(), String> {
    if keys.iter().any(|k| k == like) {
        return Ok(());
    }
    Err(match keys.iter().find(|k| k.eq_ignore_ascii_case(like)) {
        Some(k) => format!("the game's map table has no row {like}: it is {k}, in the game's case"),
        None => format!("the game's map table has no row {like}"),
    })
}

const NO_TABLE: &str = "the game has no map table this reads (RSDB/GameBancInfo.Product.*)";

/// The files of the maps: each one's path in the stage's folder, and what it holds.
pub(super) fn files(c: &Content, g: &Game<'_>) -> Result<Vec<(String, OutputFile)>, OutputError> {
    let mut out: Vec<(String, OutputFile)> = Vec::new();
    // (read once, for the entrances and exits too)
    let of_maps = |e: &&Decl| matches!(e.kind, Kind::Map | Kind::Entrance | Kind::Exit | Kind::Adventure);
    // (without the game, in a mod's tests, there is no table to look in, and no name is refused for that)
    let read = g.files.filter(|f| f.reads_files() && c.decls.iter().any(|e| of_maps(&e)));
    let table = read.zip(g.banc_info);
    let keys = table.map(|(f, table)| map_keys(f.file(table), table));
    // (with the game's files, its table is there to be looked in, or no map's name is known to be right)
    let no_table = || g.files.filter(|f| f.reads_files()).map(|_| Err(NO_TABLE.to_owned()));
    if let Some(keys) = keys.clone().or_else(no_table) {
        ways_ok(c, &keys)?;
    }
    for e in c.decls.iter().filter(|e| e.kind == Kind::Map) {
        let fail = |why: String| OutputError::Map { map: e.name.clone(), why };
        // (with a game, a map needs its row in the game's map table, or nothing could travel to it: refused, not made
        // half; without one, a stand-in, nothing is read)
        if g.files.is_some() && g.banc_info.is_none() {
            return Err(fail(NO_TABLE.to_owned()));
        }
        let (base, like) = (settings::base_of(&e.json), settings::game_map(&e.json));
        let (name, game) = (&e.name, g.files.filter(|f| f.reads_files()));
        // (the row its own is copied from, by its key as the row patch looks it up: no map's files are made that the patch
        // then finds no row for)
        let has_row = |from: &str| match &keys {
            Some(keys) => row_ok(keys.as_ref().map_err(|why| fail(why.clone()))?, from).map_err(fail),
            None => Ok(()),
        };
        let params = format!("Banc/GameBancParam/{base}.game__banc__GameBancParam.bgyml");
        let fresh = |root| Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) };
        let source = match (game, like) {
            (Some(f), Some(like)) => {
                // (the map table's row is found by the name as written: a file found in another case would leave the
                // map's files made and no row of it)
                let names = f.list("Banc/GameBancParam").unwrap_or_default();
                let file = format!("{like}.game__banc__GameBancParam.bgyml");
                if !names.is_empty() && !names.contains(&file) {
                    return Err(fail(format!(
                        "the game has no map {like} (a map's name in the game's case: Market_Child)"
                    )));
                }
                has_row(like)?;
                let bytes = f.file(&params).ok_or_else(|| fail(format!("the game has no map {like}")))?;
                Document::read(&bytes).map_err(|why| fail(format!("{params} cannot be read: {why}")))?
            }
            // (a base of ours; for one of the game's maps in a stand-in without the game, the map's own parameters alone)
            _ => fresh(settings::start(base).unwrap_or_default()),
        };
        if let Some(from) = settings::of(&e.json, "sound") {
            has_row(from)?;
        }
        let made = |root: Dict| {
            let doc = Document { big_endian: source.big_endian, version: source.version, root: Some(Node::Dict(root)) };
            doc.write().map(OutputFile::Bytes).map_err(|_| fail("its files are too large".to_owned()))
        };
        // its parameters, with what they take from their parents' (an adult's map from the child's, a boss's room from its
        // temple): what is left out below would come from there
        let Some(Node::Dict(mut root)) = source.root.clone() else {
            return Err(fail(format!("{params} is no map's parameters")));
        };
        with_parents(&mut root, game).map_err(fail)?;
        without_place(&mut root);
        // (before its own `params`, which may change these too)
        settings::set(&mut root, &e.json, game).map_err(fail)?;
        root.set("AreaIndex", Node::Int(0));
        let mut banc = Dict::new();
        banc.set("Main", Node::string(&format!("Work/Banc/Scene/{name}/{name}.bcett.json")));
        root.set("Banc", Node::Dict(banc));
        if let Some(scene) = super::plants::scene_param(c, name) {
            root.set("FoliageScene", Node::string(&scene));
        }
        let mut doc = Document { big_endian: source.big_endian, version: source.version, root: Some(Node::Dict(root)) };
        if let Some(set) = e.json.get("params").and_then(Json::as_object) {
            change(&mut doc, e, set).map_err(fail)?;
        }
        // (plants in the map are in the scene made for them: a `FoliageScene` of its params would leave them unused)
        if let Some(scene) = super::plants::scene_param(c, name)
            && doc.root.as_ref().and_then(|r| r.get("FoliageScene")).and_then(Node::text) != Some(scene.as_str())
        {
            return Err(fail(
                "its params set FoliageScene, which the plants placed in it make their own: leave it out".to_owned(),
            ));
        }
        // (lights in the map are in the scene made for them, too)
        let lit = c.decls.iter().any(|l| l.kind == Kind::Light && str_field(&l.json, "map") == Some(name.as_str()));
        if lit && doc.root.as_ref().is_some_and(|r| r.get(super::lights::SCENE).is_some()) {
            return Err(fail(format!(
                "its params set {}, which the lights placed in it make their own: leave it out",
                super::lights::SCENE
            )));
        }
        // (no baked light: the water's light of the game's day, made for a map that has some, would burn out)
        if let Some(f) = game.filter(|_| like.is_none() || e.json.get("bake") == Some(&Json::Bool(false)))
            && let Some(root) = doc.root.as_mut().and_then(Node::as_dict_mut)
            && let Some(theirs) = root.get("WorldMgrName").and_then(Node::text)
            && let Some((own, files)) = super::world::without_bake(f, theirs, name).map_err(fail)?
        {
            root.set("WorldMgrName", Node::string(&own));
            for (path, file) in files {
                let Node::Dict(file) = file else { continue };
                out.push((format!("romfs/{path}"), made(file)?));
            }
        }
        let bytes = doc.write().map_err(|_| fail("its parameters are too large".to_owned()))?;
        out.push((
            format!("romfs/Banc/GameBancParam/{name}.game__banc__GameBancParam.bgyml"),
            OutputFile::Bytes(bytes),
        ));
        // its layouts, empty
        for layer in ["Static", "Dynamic"] {
            let mut root = Dict::new();
            root.set("Actors", Node::Array(Vec::new()));
            root.set("FilePath", Node::string(&format!("Work/Banc/Scene/{name}/{name}.bcett.json")));
            if layer == "Static" {
                let mut header = Dict::new();
                header.set("PlacementGroups", Node::Array(Vec::new()));
                root.set("AiGroups", Node::Array(Vec::new()));
                root.set("PhiveHeader", Node::Dict(header));
            }
            out.push((format!("romfs/Banc/{name}/{name}_{layer}.bcett.byml.zs"), made(root)?));
        }
        // its collision: the mod's
        if let Some(of) = e.json.get("collision") {
            let from = collision_from(e, of);
            out.push((ground_file(name), OutputFile::Copy { from }));
        }
        // where characters walk in it: the body its carrier's mesh is made of
        if let Some(model) = walk_model(&e.json) {
            let from = walk_from(e, model, carrier_at(c, name));
            out.push((format!("romfs/{}.Nin_Ounce_NVN2.bphsh.zs", walk_shape(name)), OutputFile::Copy { from }));
        }
        // its baked light: the probes, the sky's and the scene's, under its name
        if let (Some(f), Some(like)) = (game.filter(|_| e.json.get("bake") != Some(&Json::Bool(false))), like) {
            let mut copy = |from: String, to: String| {
                out.push((format!("romfs/{to}"), OutputFile::Copy { from: format!("game:{from}") }));
            };
            let light = format!("Bake/Light/{like}.bklight.zs");
            if f.has(&light) {
                copy(light, format!("Bake/Light/{name}.bklight.zs"));
            }
            for file in f.list(&format!("Bake/Probe/Scene/{like}")).into_iter().flatten() {
                copy(format!("Bake/Probe/Scene/{like}/{file}"), format!("Bake/Probe/Scene/{name}/{file}"));
            }
            for file in f.list("Bake/Scene").into_iter().flatten() {
                if let Some(rest) = file.strip_prefix(&format!("{like}_G")).filter(|r| r.ends_with(".bkres.zs")) {
                    copy(format!("Bake/Scene/{file}"), format!("Bake/Scene/{name}_G{rest}"));
                }
            }
        }
    }
    Ok(out)
}

/// A map's parameters with what they do not say taken from their parents' (`$parent`), as the game reads them: a
/// dictionary in both is put together, anything else is the map's own.
pub(super) fn with_parents(root: &mut Dict, game: Option<&dyn GameFiles>) -> Result<(), String> {
    for _ in 0..PARENTS {
        let Some(name) = root.get("$parent").and_then(Node::text).and_then(|p| p.rsplit('/').next()?.split('.').next())
        else {
            return Ok(());
        };
        let Some(game) = game else { return Ok(()) };
        let path = format!("Banc/GameBancParam/{name}.game__banc__GameBancParam.bgyml");
        let bytes = game.file(&path).ok_or_else(|| format!("its parameters' parent {path} is not in the game"))?;
        let parent = Document::read(&bytes).map_err(|why| format!("{path} cannot be read: {why}"))?;
        let Some(Node::Dict(parent)) = parent.root else { return Err(format!("{path} is no map's parameters")) };
        root.remove("$parent");
        under(root, parent);
    }
    Err(format!("its parameters have over {PARENTS} parents"))
}

/// What `own` does not have put in from `parent`.
fn under(own: &mut Dict, parent: Dict) {
    for (key, theirs) in parent.iter() {
        match (own.get_mut(key), theirs) {
            (Some(Node::Dict(mine)), Node::Dict(theirs)) => under(mine, theirs.clone()),
            (Some(_), _) => {}
            (None, _) => own.set(key, theirs.clone()),
        }
    }
}

/// A map's parameters without what is of that map's place: its ground is in one file (not in tiles named by theirs), and
/// its world [`WORLD`] wide at least, when they say how wide it is.
fn without_place(root: &mut Dict) {
    for key in PARAMS_LEFT_OUT {
        root.remove(key);
    }
    root.set(NAV_MODE.0, Node::UInt(crate::ainb::add::murmur3(NAV_MODE.1.as_bytes())));
    for (key, sign) in [("WorldAabbMax", 1), ("WorldAabbMin", -1)] {
        let Some(Node::Dict(corner)) = root.get_mut(key) else { continue };
        for (_, v) in corner.iter_mut() {
            if let Node::Int(v) = v {
                *v = sign * (sign * *v).max(WORLD);
            }
        }
    }
}

/// A map's parameters changed: each path set where they have it, else added.
fn change(doc: &mut Document, e: &Decl, set: &[(String, Json)]) -> Result<(), String> {
    for (path, v) in set {
        let text = |op: &str| {
            let path = json_str(path.as_bytes());
            format!(
                "{{\"target\": \"params\", \"ops\": [{{\"op\": \"{op}\", \"path\": {path}, \"value\": {}}}]}}",
                e.raw(v)
            )
        };
        let mut why = String::new();
        let done = ["set", "add"].iter().any(|op| match crate::patch::Patch::parse(text(op).as_bytes()) {
            Err(e) => {
                why = e.to_string();
                false
            }
            Ok(patch) => {
                let done = crate::patch::apply(doc, &[crate::patch::PatchUse { patch: &patch, layer: 0 }]);
                why = done.failures.into_iter().next().map(|f| f.why).unwrap_or_default();
                done.applied == 1
            }
        });
        if !done {
            return Err(format!("its params' \"{}\": {why}", cut(path, 80)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_a_teleport_list_shows() {
        let mut c = Content::new("a/b", "");
        for d in [
            r#"{"id": "Mouth", "map": "M", "position": [0, 0, 0], "title": "Old Cave"}"#,
            r#"{"id": "Back", "map": "M", "position": [0, 0, 9]}"#,
            r#"{"id": "Secret", "map": "M", "position": [0, 0, 5], "listed": false}"#,
        ] {
            c.declare("entrance", d.as_bytes()).unwrap();
        }
        let of = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(c.places().collect::<Vec<_>>(), [of("Mouth", "Old Cave"), of("Back", "Back")]);
    }

    #[test]
    fn a_map_its_entrance_and_the_way_there() {
        let mut c = Content::new("a/b", "");
        let map = c.declare("map", br#"{"id": "Cave", "like": "Market_Child", "params": {"AreaIndex": 3}}"#).unwrap();
        let def = format!(r#"{{"id": "Mouth", "map": "{map}", "age": "none", "position": [1, 2, 3], "face": 90}}"#);
        let mouth = c.declare("entrance", def.as_bytes()).unwrap();
        let gate = c
            .declare(
                "entrance",
                br#"{"id": "Gate", "map": "Village", "age": "both", "position": [0, 0, 0], "always": true}"#,
            )
            .unwrap();
        let def = format!(
            r#"{{"id": "In", "map": "Village", "age": "child", "center": [5, 1, 5], "size": [4, 3, 1], "face": 90, "to": "{mouth}"}}"#
        );
        c.declare("exit", def.as_bytes()).unwrap();
        let g = Game { banc_info: Some("RSDB/GameBancInfo.byml.zs"), ..Game::default() };
        let patches = patches(&c, &g);
        let of = |path: &str| patches.iter().find(|(p, _)| p == path).map(|(_, t)| t.as_str()).unwrap();
        for (_, text) in &patches {
            crate::patch::Patch::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{e}: {text}"));
        }
        let rows = of("patches/rows-GameBancInfo.json");
        assert!(rows.contains(&format!("\"key\": \"{map}\", \"from\": \"Market_Child\"")), "{rows}");
        let cave = of("patches/entrance-0.json");
        assert!(cave.contains(&format!("Banc/{map}/{map}_Static.bcett.byml.zs")), "{cave}");
        assert!(cave.contains(&format!("\"FlagName\": \"{}.Arrive_Mouth\"", c.word)), "{cave}");
        assert_eq!(cave.matches("\"op\": \"add\"").count(), 3, "{cave}");
        let child = of("patches/entrance-1.json");
        assert!(child.contains("Village_Child_Static") && !child.contains("Presence"), "{child}");
        assert!(of("patches/entrance-2.json").contains("Village_Adult_Static"));
        // (each start position is placed too, in the map's other layout, as the game's are)
        let point = of("patches/entrance-3.json");
        assert!(point.contains(&format!("Banc/{map}/{map}_Dynamic.bcett.byml.zs")), "{point}");
        assert!(point.contains("\"Gyaml\": \"StartPos\"") && !point.contains("Presence"), "{point}");
        let areas = of("patches/areas.json");
        assert!(areas.contains(&format!("\"path\": \"{map}\", \"value\": {{\"Dungeon\": []")), "{areas}");
        let starts = of("patches/starts.json");
        assert!(starts.contains(&format!("\"path\": \"Village_Child/{gate}\"")), "{starts}");
        assert!(starts.contains(&format!("\"path\": \"{map}\", \"value\": {{\"\": {{\"Rot\": [0.0, ")), "{starts}");
        assert_eq!(
            flag_ops(&c),
            [format!("{{\"op\": \"add\", \"name\": \"{}.Arrive_Mouth\", \"kind\": \"bool\"}}", c.word)]
        );
        // (a flag of the mod's own of that look is another flag)
        let own = c.declare("flag", br#"{"id": "ArriveMouth", "kind": "bool"}"#).unwrap();
        assert_ne!(Some(own), c.arrival("Mouth").unwrap().flag);
        let a = c.arrival("Mouth").unwrap();
        assert_eq!(a.maps, [Some(map.clone()), Some(map.clone())]);
        assert_eq!((a.start.as_str(), a.boot.as_str()), (mouth.as_str(), ARRIVE));
        assert_eq!(c.arrival("Gate").unwrap().flag, None);
        assert_eq!(c.arrivals().count(), 2);
        let exit = c.exits().next().unwrap();
        assert_eq!(
            (exit.to.as_str(), exit.maps, exit.when),
            (":Mouth", [Some("Village_Child".to_owned()), None], None)
        );
        // (one that is open by a flag: the mod's own by its game name, the game's as it is)
        c.declare("flag", br#"{"id": "Burnt", "kind": "bool"}"#).unwrap();
        let mut by = |id: &str, when: &str| {
            let def = format!(
                r#"{{"id": "{id}", "map": "Village", "age": "child", "center": [0, 0, 0], "size": [1, 1, 1], "to": ":Mouth", "when": {when}}}"#
            );
            c.declare("exit", def.as_bytes())
                .map(|_| c.exits().last().unwrap().when.unwrap())
                .map_err(|e| e.to_string())
        };
        assert_eq!(by("Web", r#"{"flag": ":Burnt"}"#), Ok((format!("{}.Burnt", "M3a8e75c1"), true)));
        assert_eq!(by("Day", r#"{"flag": "Gate.Opened", "not": true}"#), Ok(("Gate.Opened".to_owned(), false)));
        assert!(by("Bad", r#"{"flag": ":No"}"#).unwrap_err().contains("an exit's \"when\""));
        assert!(by("Bad", r#"{"flag": "Gate.Opened", "at": 1}"#).is_err());
    }

    /// Where Link walks to as he leaves: what the entrance says, else 13.6 m behind him.
    #[test]
    fn an_entrance_is_left_where_it_says() {
        let anchor = |more: &str| {
            let mut c = Content::new("a/b", "");
            let def = format!(r#"{{"id": "Gate", "map": "Village", "age": "child", "position": [1, 2, 3]{more}}}"#);
            c.declare("entrance", def.as_bytes()).map(|_| patches(&c, &Game::default()).remove(0).1)
        };
        let behind = anchor("").unwrap();
        let at = triple(&[1.0, 2.0, 3.0 - 13.6]);
        assert!(behind.contains(&format!("\"Translate\": {at}")), "{behind}");
        let said = anchor(r#", "leave": [7, 8, 9]"#).unwrap();
        assert!(said.contains(&format!("\"Translate\": {}", triple(&[7.0, 8.0, 9.0]))), "{said}");
        assert!(!said.contains(&at), "{said}");
        assert!(anchor(r#", "leave": [7, 8]"#).unwrap_err().to_string().contains("leave"));
    }

    #[test]
    fn a_box_holds_what_is_in_it_as_it_is_turned() {
        let e = Exit {
            maps: [None, None],
            center: [10.0, 0.0, 0.0],
            half: [4.0, 1.0, 0.5],
            turn: PI / 2.0,
            to: String::new(),
            when: None,
        };
        assert!(e.holds([10.0, 0.5, 3.5]), "along its long side, which is z turned a quarter");
        assert!(!e.holds([13.0, 0.5, 0.0]));
        assert!(!e.holds([10.0, 1.5, 0.0]));
    }

    /// An exit set on the floor (its bottom the floor's y) holds Link standing on that floor: the game puts his feet
    /// a hair under it (round 3 in the game: y -0.00 on a floor at 0, and the exit was never taken).
    #[test]
    fn an_exit_on_the_floor_holds_link_standing_on_it() {
        let e = Exit {
            maps: [None, None],
            center: [-7.0, 1.0, 7.0],
            half: [0.75, 1.0, 0.75],
            turn: 0.0,
            to: String::new(),
            when: None,
        };
        assert!(e.holds_link([-7.0, -0.0001, 7.0]), "his feet a hair under its bottom");
        assert!(e.holds_link([-7.0, 1.5, 7.0]), "in it");
        assert!(!e.holds_link([-7.0, -0.5, 7.0]), "a floor under it");
        assert!(!e.holds_link([-7.0, 2.0, 7.0]), "his feet at its top: over it");
        assert!(!e.holds_link([-5.0, 0.0, 7.0]), "beside it");
    }

    #[test]
    fn a_map_is_its_parameters_and_empty_layouts() {
        let mut c = Content::new("a/b", "");
        let map = c
            .declare("map", br#"{"id": "Cave", "like": "Market_Child", "collision": "maps/cave.bphsc", "params": {"AreaIndex": 3}}"#)
            .unwrap();
        let made = files(&c, &Game::default()).unwrap();
        let paths: Vec<&str> = made.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            paths,
            [
                format!("romfs/Banc/GameBancParam/{map}.game__banc__GameBancParam.bgyml"),
                format!("romfs/Banc/{map}/{map}_Static.bcett.byml.zs"),
                format!("romfs/Banc/{map}/{map}_Dynamic.bcett.byml.zs"),
                format!("romfs/Phive/StaticCompoundBody/{map}/{map}.Nin_Ounce_NVN2.bphsc.zs"),
            ]
        );
        let OutputFile::Bytes(b) = &made[0].1 else { panic!() };
        let root = Document::read(b).unwrap().root.unwrap();
        assert_eq!(root.get("AreaIndex"), Some(&Node::Int(3)), "the map's own change last");
        let main = root.get("Banc").and_then(|b| b.get("Main")).and_then(Node::text).map(str::to_owned);
        assert_eq!(main, Some(format!("Work/Banc/Scene/{map}/{map}.bcett.json")));
        assert_eq!(made[3].1, OutputFile::Copy { from: "zs:maps/cave.bphsc".to_owned() });
        // of a model
        let def = br#"{"id": "Hall", "like": "Market_Child", "collision": {"model": "hall.glb", "materials": {"F": "wood"}}}"#;
        let hall = c.declare("map", def).unwrap();
        let made = files(&c, &Game::default()).unwrap();
        let from = |file: &str| match &made.iter().find(|(p, _)| p.contains(&hall) && p.contains(file)).unwrap().1 {
            OutputFile::Copy { from } => from.clone(),
            other => panic!("{other:?}"),
        };
        let spec = format!(r#"{{"map": "{hall}", "materials": {{"F": "wood"}}}}"#);
        assert_eq!(from(".bphsc"), crate::assets::recipe::collision(&spec, "hall.glb"));
        // and where characters walk in it: the same model, seen from the carrier, 60 m under where Link arrives
        let spec = format!(r#"{{"map": "{hall}", "walk": [0.0, -60.0, 0.0], "materials": {{"F": "wood"}}}}"#);
        assert_eq!(from("__Walk.Nin_Ounce_NVN2.bphsh.zs"), crate::assets::recipe::collision(&spec, "hall.glb"));
        assert_eq!(crate::assets::recipe::collision_template(&from("__Walk")), collision::WALK_TEMPLATE);
        assert_eq!(crate::assets::recipe::collision_template(&from(".bphsc")), collision::TEMPLATE);
    }

    /// A map of a model has the actor its walking mesh is carried by, once, and its plan reads back the same: the actor is
    /// the stage's, not a declaration of the mod's.
    #[test]
    fn a_maps_walking_mesh_is_carried_by_an_actor_of_the_stages_own() {
        let made = |map: &str| {
            let mut c = Content::new("a/b", "");
            let name = c.declare("map", map.as_bytes()).map_err(|e| e.to_string())?;
            let at = format!(r#"{{"id": "In", "map": "{name}", "age": "none", "position": [10.4, 5, -3]}}"#);
            c.declare("entrance", at.as_bytes()).unwrap();
            Ok::<_, String>((c, name))
        };
        let (c, name) = made(r#"{"id": "Hall", "like": "Market_Child", "collision": "hall.glb"}"#).unwrap();
        let carrier = format!("Obj_{name}_Walk");
        assert_eq!(c.copies().collect::<Vec<_>>(), [(carrier.as_str(), CARRIER)]);
        let again = Content::from_plan("a/b", "", c.plan().as_bytes()).unwrap();
        assert_eq!((again.len(), again.plan()), (c.len(), c.plan()));
        assert!(!c.plan().contains("_Walk"));
        let game = Game { banc_info: Some("RSDB/Maps.byml"), ..Game::default() };
        let place = patches(&c, &game).into_iter().find(|(p, _)| p == "patches/map-0.json").unwrap().1;
        assert!(place.contains(&format!("\"Gyaml\": \"{carrier}\"")) && place.contains("_Dynamic.bcett"), "{place}");
        assert!(place.contains("[10, -55, -3]"), "{place}");
        // of a plainer model, or none
        let spec = |map: &str| made(map).map(|(c, _)| files(&c, &Game::default()).unwrap());
        let walked = spec(r#"{"id": "Hall", "like": "M", "collision": "hall.glb", "navmesh": "plain.glb"}"#).unwrap();
        let last = walked.iter().find(|(p, _)| p.contains("__Walk")).unwrap();
        assert!(matches!(&last.1, OutputFile::Copy { from } if from.ends_with(":plain.glb")), "{last:?}");
        for none in [r#""collision": "hall.glb", "navmesh": false"#, r#""collision": "hall.bphsc""#] {
            let (c, _) = made(&format!(r#"{{"id": "Hall", "like": "M", {none}}}"#)).unwrap();
            assert_eq!(c.copies().count(), 0, "{none}");
        }
        let why = made(r#"{"id": "Hall", "like": "M", "collision": "hall.bphsc", "navmesh": true}"#).unwrap_err();
        assert!(why.contains("give a model here"), "{why}");
        assert!(made(r#"{"id": "Hall", "like": "M", "navmesh": "x.bphsc"}"#).is_err());
    }

    /// One box is the water Link swims in and the water he sees: the game's plane over its top.
    #[test]
    fn a_box_of_water_is_drawn_by_the_games_plane() {
        let mut c = Content::new("a/b", "");
        let def = br#"{"id": "Pool", "like": "M", "navmesh": false, "collision": {"model": "p.glb", "water": [
            {"top": [1, 2, 3], "size": [20, 4, 5], "face": 90},
            {"top": [0, 0, 0], "size": [1, 1, 1], "kind": "lava"},
            {"top": [0, 9, 0], "size": [10, 1, 10], "surface": "Obj_WaterPlane_Mine"},
            {"top": [0, 0, 0], "size": [1, 1, 1], "surface": false}]}}"#;
        c.declare("map", def).unwrap();
        let text = patches(&c, &Game::default()).into_iter().find(|(p, _)| p == "patches/map-0.json").unwrap().1;
        assert!(text.contains("_Static.bcett"), "{text}");
        assert_eq!(text.matches("\"op\": \"add\"").count(), 2, "{text}");
        assert!(text.contains(&format!("\"Gyaml\": \"{WATER_PLANE}\"")) && text.contains("Obj_WaterPlane_Mine"));
        assert!(text.contains("\"Scale\": [2, 1, 0.5]") && text.contains("\"Translate\": [1, 2, 3]"), "{text}");
        let bad = br#"{"id": "B", "like": "M", "collision": {"model": "p.glb", "water": [{"top": [0, 0, 0], "size": [1, 1, 1], "surface": true}]}}"#;
        assert!(c.declare("map", bad).unwrap_err().to_string().contains("surface"));
    }

    /// A game of nothing but maps' parameters: each one's name and what it says.
    struct Params(Vec<(&'static str, Dict)>);

    impl GameFiles for Params {
        fn model_of(&self, name: &str) -> Result<super::super::GameModel, String> {
            Err(name.to_owned())
        }
        fn file(&self, path: &str) -> Option<Vec<u8>> {
            let of = |n: &str| format!("Banc/GameBancParam/{n}.game__banc__GameBancParam.bgyml");
            let (_, d) = self.0.iter().find(|(n, _)| of(n) == path)?;
            Document { big_endian: false, version: 7, root: Some(Node::Dict(d.clone())) }.write().ok()
        }
        fn schedule_of(&self, actor: &str) -> Result<super::super::GameSchedule, String> {
            Err(actor.to_owned())
        }
        fn animations_of(&self, actor: &str) -> Result<Vec<String>, String> {
            Err(actor.to_owned())
        }
        fn plays(&self, _animations: &[String], _clips: &[&str]) -> bool {
            false
        }
    }

    fn dict(of: &[(&str, Node)]) -> Dict {
        let mut d = Dict::new();
        of.iter().for_each(|(k, v)| d.set(*k, v.clone()));
        d
    }

    /// A map like one that has a parent (an adult's village, a boss's room) takes the parent's rules, and nothing of its
    /// place: neither map's lamps, terrain, foes or tiles.
    #[test]
    fn a_map_takes_its_likes_rules_from_its_parents_too_and_nothing_of_their_place() {
        let parent = |of: &str| Node::string(&format!("Work/Banc/GameBancParam/{of}.game__banc__GameBancParam.gyml"));
        let place = |v: i32| Node::Dict(dict(&[("X", Node::Int(v)), ("Y", Node::Int(v)), ("Z", Node::Int(v))]));
        let game = Params(vec![
            (
                "Child",
                dict(&[
                    ("EnvSetName", Node::string("Village")),
                    ("IsEnableRide", Node::Bool(true)),
                    ("Look", Node::Dict(dict(&[("Far", Node::Int(1)), ("Near", Node::Int(2))]))),
                    ("LocationalLightScenePlacement", Node::string("Work/Lamps.gyml")),
                    ("TerrainSceneName", Node::string("Village_01")),
                    ("EnemyAutoPlacementParams", Node::Array(vec![Node::string("Work/Foes.gyml")])),
                    ("StaticCompoundMode", Node::UInt(7)),
                    ("NavMeshMgrMode", Node::UInt(7)),
                    ("WorldAabbMin", place(-125)),
                    ("WorldAabbMax", place(2000)),
                ]),
            ),
            ("Adult", dict(&[("$parent", parent("Child")), ("IsEnableRide", Node::Bool(false))])),
            ("Loop", dict(&[("$parent", parent("Loop"))])),
        ]);
        let mut root = dict(&[("$parent", parent("Adult")), ("Look", Node::Dict(dict(&[("Far", Node::Int(9))])))]);
        with_parents(&mut root, Some(&game)).unwrap();
        without_place(&mut root);
        let look = Node::Dict(dict(&[("Far", Node::Int(9)), ("Near", Node::Int(2))]));
        let single = Node::UInt(2_165_085_917);
        assert_eq!(
            root,
            dict(&[
                ("EnvSetName", Node::string("Village")),
                ("IsEnableRide", Node::Bool(false)),
                ("Look", look),
                ("NavMeshMgrMode", single),
                ("WorldAabbMin", place(-1000)),
                ("WorldAabbMax", place(2000)),
            ])
        );
        let why = |of: &str| with_parents(&mut dict(&[("$parent", parent(of))]), Some(&game)).unwrap_err();
        assert!(why("Loop").contains("over 8 parents"));
        assert!(why("Gone").contains("is not in the game"));
    }

    /// A map's `sky` is the named map's, its world of the day with it and what it does not say left out; the rest stays
    /// that of the map it is like.
    #[test]
    fn a_map_has_another_maps_sky_and_its_day() {
        let parent = Node::string("Work/Banc/GameBancParam/Ridge.game__banc__GameBancParam.gyml");
        let game = Params(vec![
            (
                "Hall",
                dict(&[
                    ("EnvSetName", Node::string("Dungeon")),
                    ("CloudEnvType", Node::UInt(1)),
                    ("WorldMgrName", Node::string("Work/Hall.gyml")),
                    ("SoundSceneryName", Node::string("hall")),
                ]),
            ),
            ("Ridge", dict(&[("WorldMgrName", Node::string("Work/Ridge.gyml")), ("EnvEffectType", Node::UInt(4))])),
            (
                "Ridge_Child",
                dict(&[
                    ("$parent", parent),
                    ("EnvSetName", Node::string("Field")),
                    ("SoundSceneryName", Node::string("ridge")),
                    ("IsSunSongMakesMiddleTime", Node::Bool(true)),
                ]),
            ),
        ]);
        let made = |more: &str| {
            let mut c = Content::new("a/b", "");
            let def = format!(r#"{{"id": "Ledge", "like": "Hall"{more}}}"#);
            c.declare("map", def.as_bytes()).unwrap();
            let mut root = game.0[0].1.clone();
            settings::set(&mut root, &c.decls[0].json, Some(&game)).map(|()| root)
        };
        assert_eq!(made("").unwrap(), game.0[0].1, "nothing said, nothing changed");
        let sky = made(r#", "sky": "Ridge_Child""#).unwrap();
        assert_eq!(
            sky,
            dict(&[
                ("EnvSetName", Node::string("Field")),
                ("EnvEffectType", Node::UInt(4)),
                ("WorldMgrName", Node::string("Work/Ridge.gyml")),
                ("SoundSceneryName", Node::string("hall")),
            ]),
            "its sky and its day, its parent's too, not its sounds or its rules"
        );
        assert!(made(r#", "sky": "Gone""#).unwrap_err().contains("its sky: the game has no map Gone"));
        // (and its `sound` alone is that map's)
        let sound = made(r#", "sound": "Ridge_Child""#).unwrap();
        assert_eq!(sound.get("SoundSceneryName"), Some(&Node::string("ridge")));
        assert_eq!(sound.get("EnvSetName"), Some(&Node::string("Dungeon")));
        // (what a map of the game's says, as its author is shown it)
        let said = settings::said_by_game(&game, "Hall").unwrap();
        let said: Vec<(&str, &str)> = said.iter().map(|(k, v)| (*k, v.as_deref().unwrap_or("-"))).collect();
        assert_eq!(said, [("sky", "Hall"), ("sound", "Hall"), ("camera", "near")]);
    }

    /// A map's row is copied from the map it sounds as; one from nothing has a row of its own.
    #[test]
    fn a_maps_row_is_the_map_it_sounds_as() {
        for (more, row) in [
            ("", r#""from": "HyruleField_Child""#),
            (r#", "like": "inside""#, r#""from": "SageRoom""#),
            (r#", "like": "Market_Child""#, r#""from": "Market_Child""#),
            (r#", "like": "Market_Child", "sound": "ForestTemple""#, r#""from": "ForestTemple""#),
            (r#", "like": "nothing""#, r#""value": {"BancMain": "#),
        ] {
            let mut c = Content::new("a/b", "");
            c.declare("map", format!(r#"{{"id": "Cave"{more}}}"#).as_bytes()).unwrap();
            let g = Game { banc_info: Some("RSDB/GameBancInfo.byml.zs"), ..Game::default() };
            let patches = patches(&c, &g);
            let (_, rows) = patches.iter().find(|(p, _)| p == "patches/rows-GameBancInfo.json").unwrap();
            crate::patch::Patch::parse(rows.as_bytes()).unwrap_or_else(|e| panic!("{e}: {rows}"));
            assert!(rows.contains(row) && rows.contains("_Cave.bcett.json"), "{more}: {rows}");
        }
    }

    #[test]
    fn a_map_is_refused_when_the_game_has_no_map_table() {
        struct NoFiles;
        impl super::super::GameFiles for NoFiles {
            fn model_of(&self, _: &str) -> Result<super::super::GameModel, String> {
                Err(String::new())
            }
            fn file(&self, _: &str) -> Option<Vec<u8>> {
                None
            }
            fn reads_files(&self) -> bool {
                false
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
        let mut c = Content::new("a/b", "");
        c.declare("map", br#"{"id": "Cave", "like": "Market_Child"}"#).unwrap();
        let g = Game { files: Some(&NoFiles), ..Game::default() };
        let e = files(&c, &g).unwrap_err();
        assert!(e.to_string().contains("no map table"), "{e}");
        let g = Game { banc_info: Some("RSDB/GameBancInfo.Product.100.rstbl.byml.zs"), ..g };
        assert!(files(&c, &g).is_ok());
        assert!(patches(&c, &g).iter().any(|(p, _)| p == "patches/rows-GameBancInfo.json"));
    }

    #[test]
    fn what_maps_refuse() {
        let mut c = Content::new("a/b", "");
        let cases = [
            ("map", r#"{"id": "A", "like": "a map"}"#, "\"like\" is what it starts from"),
            ("map", r#"{"id": "A", "like": "M", "collision": "a.bin"}"#, "a static compound body"),
            ("map", r#"{"id": "A", "like": "M", "sky": "../x"}"#, "\"sky\" is the name of one of the game's maps"),
            ("map", r#"{"id": "A", "like": "M", "collision": {"model": "a.obj"}}"#, "a .glb model"),
            (
                "map",
                r#"{"id": "A", "like": "M", "collision": {"model": "a.glb", "ground": "cheese"}}"#,
                "one of stone, dirt",
            ),
            (
                "map",
                r#"{"id": "A", "like": "M", "collision": {"model": "a.glb", "materials": {"F": "cheese"}}}"#,
                "material \"F\" is one of",
            ),
            (
                "map",
                r#"{"id": "A", "like": "M", "collision": {"model": "a.glb", "water": [{"top": [0, 0, 0]}]}}"#,
                "\"top\", the middle of its surface",
            ),
            ("entrance", r#"{"id": "A", "map": "M"}"#, "\"position\" is [x, y, z]"),
            ("entrance", r#"{"id": "A", "map": "M", "position": [0, 0, 0], "title": " "}"#, "\"title\" is its name"),
            ("entrance", r#"{"id": "A", "map": "M", "position": [0, 0, 0], "listed": 1}"#, "\"listed\" is true"),
            ("entrance", r#"{"id": "A", "map": "F/M", "position": [0, 0, 0]}"#, "\"map\" is a map's name"),
            ("exit", r#"{"id": "A", "map": "M", "center": [0, 0, 0], "size": [1, 0, 1], "to": ":B"}"#, "each above 0"),
            (
                "exit",
                r#"{"id": "A", "map": "M", "center": [0, 0, 0], "size": [1, 1, 1], "to": "B"}"#,
                "\"to\" is an entrance",
            ),
        ];
        for (kind, def, why) in cases {
            let said = c.declare(kind, def.as_bytes()).unwrap_err().to_string();
            assert!(said.contains(why), "{def}: {said}");
        }
        // (an exit's "to": this mod's entrance declared before it, or another mod's written as one can be)
        c.declare("entrance", br#"{"id": "Gate", "map": "M", "position": [0, 0, 0]}"#).unwrap();
        let exit =
            |to: &str| format!(r#"{{"id": "X", "map": "M", "center": [0, 0, 0], "size": [1, 1, 1], "to": "{to}"}}"#);
        let bad = [
            ":Missing",
            "a/b:Missing",
            "owner/name:",
            "Owner/Name:Gate",
            "owner:Gate",
            "owner/name:1Gate",
            "o/n--m:Gate",
        ];
        for to in bad {
            let said = c.declare("exit", exit(to).as_bytes()).unwrap_err().to_string();
            assert!(said.contains("\"to\" is an entrance"), "{to}: {said}");
        }
        for to in [":Gate", "a/b:Gate", "other/mod:Gate"] {
            c.declare("exit", exit(to).replace("\"X\"", &format!("\"X{}\"", to.len())).as_bytes()).unwrap();
        }
    }

    #[test]
    fn a_map_is_made_only_when_the_map_table_has_the_row_it_is_like() {
        let rows = |keys: &[&str]| {
            let rows = keys.iter().map(|k| {
                let mut d = Dict::new();
                d.set("__RowId", Node::string(k));
                Node::Dict(d)
            });
            Document { big_endian: false, version: 7, root: Some(Node::Array(rows.collect())) }.write().ok()
        };
        let t = "RSDB/GameBancInfo.Product.100.rstbl.byml";
        let row_ok = |bytes: Option<Vec<u8>>, like: &str| row_ok(&map_keys(bytes, t)?, like);
        assert_eq!(row_ok(rows(&["Field", "Market_Child"]), "Market_Child"), Ok(()));
        let said = row_ok(rows(&["Field", "market_child"]), "Market_Child").unwrap_err();
        assert!(said.contains("no row Market_Child: it is market_child"), "{said}");
        let said = row_ok(rows(&["Field"]), "Market_Child").unwrap_err();
        assert!(said.ends_with("no row Market_Child"), "{said}");
        let said = row_ok(None, "Market_Child").unwrap_err();
        assert!(said.contains("cannot be read"), "{said}");
    }

    /// An entrance or exit in a map there is not would have the game asked for a map it has not.
    #[test]
    fn an_entrance_is_in_a_map_there_is() {
        let keys = Ok(["Village_Child", "Village_Adult", "Shrine"].map(str::to_owned).to_vec());
        let with = |def: &str| {
            let mut c = Content::new("a/b", "");
            let map = c.declare("map", br#"{"id": "Cave", "like": "Shrine"}"#).unwrap();
            let def = def.replace("MAP", &map);
            c.declare("entrance", def.as_bytes()).map_err(|e| e.to_string())?;
            ways_ok(&c, &keys).map_err(|e| e.to_string())
        };
        let at = |map: &str, age: &str| {
            format!(r#"{{"id": "Gate", "map": "{map}", "age": "{age}", "position": [0, 0, 0]}}"#)
        };
        for (map, age) in [("Village", "both"), ("Village", "child"), ("Shrine", "none"), ("MAP", "none")] {
            assert_eq!(with(&at(map, age)), Ok(()), "{map} {age}");
        }
        // (the map table not read: no name of the game's is known to be right, and the mod's own are)
        let unread = |map: &str| {
            let mut c = Content::new("a/b", "");
            let own = c.declare("map", br#"{"id": "Cave", "like": "Shrine"}"#).unwrap();
            c.declare("entrance", at(&map.replace("MAP", &own), "none").as_bytes()).unwrap();
            ways_ok(&c, &Err("it cannot be read".to_owned())).map_err(|e| e.to_string())
        };
        assert!(unread("Shrine").unwrap_err().contains("the entrance Gate: it cannot be read"));
        assert_eq!(unread("MAP"), Ok(()));
        // (another mod's: that mod may be on, which is looked at as Link is taken there)
        assert_eq!(with(&at("M0badcafe_Hall", "none")), Ok(()));
        let said = with(&at("Vilage", "both")).unwrap_err();
        assert!(said.contains("the entrance Gate") && said.contains("no row Vilage_Child"), "{said}");
        // (the mod's own by its id, as its JSON names it: what a script writes)
        let said = with(&at("Cave", "none")).unwrap_err();
        assert!(said.contains("no row Cave: in a script, the mod's own map \"Cave\" is \"M"), "{said}");
        let said = with(&at("shrine", "none")).unwrap_err();
        assert!(said.contains("it is Shrine, in the game's case"), "{said}");
        // (a map of the mod's own is one for both ages)
        for age in ["both", "child"] {
            assert!(with(&at("MAP", age)).unwrap_err().contains("has \"age\": \"none\""), "{age}");
        }
        let mut c = Content::new("a/b", "");
        let map = c.declare("map", br#"{"id": "Cave", "like": "Shrine"}"#).unwrap();
        let place = format!(r#"{{"id": "Pot", "map": "{map}", "actor": "Obj_Pot", "position": [0, 0, 0]}}"#);
        assert!(
            c.declare("place", place.as_bytes()).unwrap_err().to_string().contains("a placement in a map of the mod's")
        );
    }

    #[test]
    fn two_maps_of_one_id_in_another_case_are_refused() {
        let mut c = Content::new("a/b", "");
        c.declare("map", br#"{"id": "Cave", "like": "Market_Child"}"#).unwrap();
        let said = c.declare("map", br#"{"id": "cave", "like": "Market_Child"}"#).unwrap_err().to_string();
        assert!(said.contains("its own in any case"), "{said}");
    }
}
