//! A map's whole definition as one object: `content.map`'s `{ id, like, ..., entrances, exits, models, places, lights,
//! plants, grottoes }`, which is also a file of the mod's, `maps/<name>.json`, that needs no code
//! (docs/modding/content.md#a-map-by-its-json). Each entry of a list is what that list's own call takes, and is declared
//! by it: one set of checks for the file, for `map()` and for the calls by themselves.
//!
//! What an entry may leave out or write shorter, since it stands in a map's definition:
//!
//! - its `map` and its `age`: the definition's map, of no age. With a `map` of its own it stands in that one: another map of
//!   the mod's by its id, or one of the game's;
//! - an exit's `to`: an entrance of the mod's by its id alone (`"Gate"`), as well as `":Gate"` and another mod's;
//! - a place's `actor`: an actor of the mod's by its id, or one of `models` (the actor made to wear it);
//! - a place's links and logic parts: an earlier place of the same list by its id.

use super::{Content, DECLS, DeclareError, Kind, id_ok, str_field};
use crate::json::{self, Json};

/// A definition's lists, in the order they are declared (what an entry names is there before it), and each one's call.
const LISTS: [(&str, &str); 7] = [
    ("entrances", "entrance"),
    ("models", "model"),
    ("places", "place"),
    ("lights", "light"),
    ("exits", "exit"),
    ("plants", "plants"),
    ("grottoes", "grotto"),
];
/// What a definition may hold that is not the map's: the tools' notes, an editor's schema, and the [`ADVENTURE`].
const NOT_THE_MAPS: [&str; 3] = ["made", "$schema", ADVENTURE];
/// The mod's adventure, in the file of the map it begins in: what `content.adventure` takes, its `start` an entrance of
/// the mod's by its id.
const ADVENTURE: &str = "adventure";
/// The actor that wears a part of a map's look, when a model names none: a plain piece of the game's scenery.
pub const LOOK: &str = "Land_Kakariko_FlagStone_A_05";
/// How far away a part worn by [`LOOK`] is drawn, in metres: that is a stone of one metre, drawn within 80, and a part is as
/// large as a piece of the game's ground or a wall (the middle one of its 840 pieces of scenery 16 to 32 m wide).
const LOOK_DRAWN: f64 = 540.0;
/// The JSON Schema of a map's file (draft 2020-12), for an editor: `mod schema map`'s, and served as [`SCHEMA_URL`].
pub const SCHEMA: &str = include_str!("map.schema.json");
/// Its copy in a mod's folder, for an editor with no network (`mod init` and `mod types` write it).
pub const LOCAL_FILE: &str = "types/map.schema.json";
/// Where the site serves [`SCHEMA`] (`website/public/schemas/`).
pub const SCHEMA_URL: &str = "https://longshot.magicbean.dev/schemas/map.schema.json";
/// Bytes of a map's file, at most (every file a mod reads).
pub const FILE_MAX: usize = 4 << 20;
/// The folder of a mod's maps.
pub const FOLDER: &str = "maps";

/// The names of a definition's lists, as [`super::maps`] says them.
pub(super) fn lists() -> String {
    LISTS.map(|(l, _)| l).join(", ")
}

/// Whether `d` holds more than the map itself: declared by [`Content::declare_whole`].
pub(super) fn is_whole(d: &Json) -> bool {
    d.as_object()
        .unwrap_or_default()
        .iter()
        .any(|(k, _)| NOT_THE_MAPS.contains(&k.as_str()) || LISTS.iter().any(|(list, _)| list == k))
}

/// A file of the mod's read as a map's definition.
#[derive(Debug, Clone, PartialEq)]
pub struct MapFile {
    /// Its path in the mod's folder.
    pub path: String,
    def: Json,
}

impl MapFile {
    /// The file's text: `None` for one that is no map's (neither an `id` nor a `like`: a list the mod's own code reads).
    /// Else the definition, or why it is none.
    #[must_use]
    pub fn read(path: &str, text: &[u8]) -> Option<Result<MapFile, String>> {
        let def = match json::parse_sized(text, DECLS, FILE_MAX) {
            Ok(def) => def,
            Err(e) => return Some(Err(format!("{path}: not JSON: {e}"))),
        };
        if def.get("id").is_none() && def.get("like").is_none() {
            return None;
        }
        Some(if str_field(&def, "id").is_some_and(id_ok) {
            Ok(MapFile { path: path.to_owned(), def })
        } else {
            Err(format!("{path}: {}", DeclareError::BadId))
        })
    }

    fn id(&self) -> &str {
        str_field(&self.def, "id").unwrap_or_default()
    }

    /// The mod's files it names, each with the key that names it.
    pub fn files<'f>(&'f self) -> Vec<(String, &'f str)> {
        let mut out = Vec::new();
        let mut add = |key: String, v: Option<&'f Json>| out.extend(v.and_then(Json::as_str).map(|f| (key, f)));
        let ground = self.def.get("collision");
        add("\"collision\"".to_owned(), ground);
        add("\"collision\"'s \"model\"".to_owned(), ground.and_then(|g| g.get("model")));
        add("\"navmesh\"".to_owned(), self.def.get("navmesh"));
        for (i, m) in entries(&self.def, "models").iter().enumerate() {
            let of = called("models", i, m);
            add(format!("{of}: \"gltf\""), m.get("gltf"));
            for (texture, v) in m.get("skin").and_then(Json::as_object).unwrap_or_default() {
                add(format!("{of}: \"skin\" {texture}"), Some(v.get("file").unwrap_or(v)));
            }
        }
        out
    }

    /// Why the map cannot be made of the files it names: the first `there` does not have.
    pub fn lacks(&self, there: impl Fn(&str) -> bool) -> Option<String> {
        let (key, file) = self.files().into_iter().find(|(_, f)| super::declare::file_ok(f) && !there(f))?;
        Some(format!("{}: {key} is {file}, and the mod has no such file", self.path))
    }

    /// Whether it gives an entrance this id.
    fn has_entrance(&self, id: &str) -> bool {
        entries(&self.def, "entrances").iter().any(|e| str_field(e, "id") == Some(id))
    }
}

/// What came of a mod's map files ([`Content::declare_files`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapFiles {
    /// The files whose map is declared.
    pub made: Vec<String>,
    /// What is wrong, each said with its file, its key and why: a file refused adds nothing of its map.
    pub wrong: Vec<String>,
    /// What is as the mod has it and may surprise its author.
    pub notes: Vec<String>,
}

fn entries<'d>(def: &'d Json, list: &str) -> &'d [Json] {
    def.get(list).and_then(Json::as_array).unwrap_or_default()
}

fn wrong(why: String) -> DeclareError {
    DeclareError::Invalid { why }
}

fn set(d: &mut Vec<(String, Json)>, key: &str, v: Json) {
    match d.iter_mut().find(|(k, _)| k == key) {
        Some((_, old)) => *old = v,
        None => d.push((key.to_owned(), v)),
    }
}

/// An entry as its author knows it: its list and its id, or its number.
fn called(list: &str, i: usize, e: &Json) -> String {
    str_field(e, "id").map_or_else(|| format!("{list} {}", i + 1), |id| format!("{list} \"{}\"", super::cut(id, 40)))
}

impl Content {
    /// A map's whole definition (`content.map`'s with its lists): all of it, or nothing when a part is refused. The map's
    /// game name.
    pub(super) fn declare_whole(&mut self, def: Json) -> Result<String, DeclareError> {
        let (had, bytes) = (self.decls.len(), self.def_bytes);
        let all = self.declare_map(&def).and_then(|name| {
            for (list, _) in LISTS {
                self.declare_list(&def, &name, list, &mut |_| None)?;
            }
            self.declare_adventure(&def)?;
            Ok(name)
        });
        if all.is_err() {
            self.decls.truncate(had);
            self.def_bytes = bytes;
        }
        all
    }

    /// The map alone, without its lists, each looked at for its shape.
    fn declare_map(&mut self, def: &Json) -> Result<String, DeclareError> {
        for (list, _) in LISTS {
            if def.get(list).is_some_and(|l| l.as_array().is_none()) {
                return Err(wrong(format!("a map's \"{list}\" is a list")));
            }
        }
        let own: Vec<_> = def
            .as_object()
            .unwrap_or_default()
            .iter()
            .filter(|(k, _)| !NOT_THE_MAPS.contains(&k.as_str()) && !LISTS.iter().any(|(list, _)| list == k))
            .cloned()
            .collect();
        self.declare("map", Json::Object(own).to_text().as_bytes())
    }

    /// The entries of one list of a definition, in the map named `map`; `skip` says why one is left out.
    fn declare_list(
        &mut self,
        def: &Json,
        map: &str,
        list: &str,
        skip: &mut dyn FnMut(&Json) -> Option<String>,
    ) -> Result<Vec<String>, DeclareError> {
        let kind = LISTS.iter().find(|(l, _)| *l == list).map_or("", |(_, k)| k);
        let mut left = Vec::new();
        for (i, e) in entries(def, list).iter().enumerate() {
            let at = |e2: DeclareError| wrong(format!("{}: {e2}", called(list, i, e)));
            let Some(fields) = e.as_object() else { return Err(at(DeclareError::NotObject)) };
            if let Some(why) = skip(e) {
                left.push(format!("{} is left out: {why}", called(list, i, e)));
                continue;
            }
            if kind == "model" {
                self.declare_look(fields).map_err(at)?;
                continue;
            }
            let mut d = fields.to_vec();
            let own = match str_field(e, "map") {
                None if e.get("map").is_none() => Some(map.to_owned()),
                named => named.and_then(|m| self.named(Kind::Map, m)),
            };
            if let Some(own) = own {
                set(&mut d, "map", Json::String(own));
                if e.get("age").is_none() {
                    set(&mut d, "age", Json::String("none".to_owned()));
                }
            }
            match kind {
                "exit" => {
                    if let Some(to) = str_field(e, "to").filter(|to| self.named(Kind::Entrance, to).is_some()) {
                        set(&mut d, "to", Json::String(format!(":{}", to.trim_start_matches(':'))));
                    }
                }
                "place" => {
                    if let Some(actor) = str_field(e, "actor").and_then(|a| self.named(Kind::Actor, a)) {
                        set(&mut d, "actor", Json::String(actor));
                    }
                    self.name_places(&mut d, &entries(def, list)[..i]);
                }
                _ => {}
            }
            self.declare(kind, Json::Object(d).to_text().as_bytes()).map_err(at)?;
        }
        Ok(left)
    }

    /// A part of a map's look: the model, and the actor that wears it (`actor`, the game's it is made from, drawn as far
    /// away as that one is; [`LOOK`] when left out, drawn [`LOOK_DRAWN`] away).
    fn declare_look(&mut self, fields: &[(String, Json)]) -> Result<(), DeclareError> {
        let (base, model): (Vec<_>, Vec<_>) = fields.iter().cloned().partition(|(k, _)| k == "actor");
        let named = base.into_iter().next().map(|(_, v)| v);
        let drawn = named.is_none().then(|| Json::Object(vec![("drawn".to_owned(), Json::Number(LOOK_DRAWN))]));
        let model = Json::Object(model);
        let name = self.declare("model", model.to_text().as_bytes())?;
        let id = str_field(&model, "id").unwrap_or_default().to_owned();
        let mut actor = vec![
            ("id".to_owned(), Json::String(id)),
            ("from".to_owned(), named.unwrap_or_else(|| Json::String(LOOK.to_owned()))),
            ("model".to_owned(), Json::String(name)),
        ];
        actor.extend(drawn.map(|r| ("range".to_owned(), r)));
        self.declare("actor", Json::Object(actor).to_text().as_bytes()).map(|_| ())
    }

    /// The adventure a definition holds, when it holds one: named as the map when it has no `id`.
    fn declare_adventure(&mut self, def: &Json) -> Result<(), DeclareError> {
        let Some(a) = def.get(ADVENTURE) else { return Ok(()) };
        let at = |e: DeclareError| wrong(format!("\"{ADVENTURE}\": {e}"));
        let mut d = a.as_object().ok_or_else(|| at(DeclareError::NotObject))?.to_vec();
        if a.get("id").is_none() {
            set(&mut d, "id", def.get("id").cloned().unwrap_or(Json::Null));
        }
        if let Some(start) = str_field(a, "start").and_then(|s| self.named(Kind::Entrance, s)) {
            set(&mut d, "start", Json::String(start));
        }
        self.declare(ADVENTURE, Json::Object(d).to_text().as_bytes()).map_err(at).map(|_| ())
    }

    /// The game's name of a thing of this mod's by its id (`"Gate"`, `":Gate"`), `None` when it has none of that id.
    fn named(&self, kind: Kind, id: &str) -> Option<String> {
        let id = id.strip_prefix(':').unwrap_or(id);
        let of = |e: &super::Decl| !e.made && e.id == id && (e.kind == kind || (kind.is_actor() && e.kind.is_actor()));
        self.decls.iter().find(|e| of(e)).map(|e| e.name.clone())
    }

    /// The links and the logic parts of a place that name an earlier one of `before` by its id, by its placement's.
    fn name_places(&self, d: &mut [(String, Json)], before: &[Json]) {
        let named = |v: &mut Json| {
            let id = v.as_str().filter(|id| before.iter().any(|e| str_field(e, "id") == Some(id)));
            if let Some(name) = id.and_then(|id| self.named(Kind::Place, id)) {
                *v = Json::String(name);
            }
        };
        for (k, v) in d {
            match (k.as_str(), v) {
                ("links", Json::Array(links)) => {
                    for l in links {
                        match l {
                            Json::Object(l) => l.iter_mut().filter(|(k, _)| k == "to").for_each(|(_, v)| named(v)),
                            l => named(l),
                        }
                    }
                }
                ("logic", Json::Object(logic)) => {
                    for (_, parts) in logic.iter_mut().filter(|(k, _)| k == "parts") {
                        if let Json::Object(parts) = parts {
                            parts.iter_mut().for_each(|(_, v)| named(v));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The mod's map files (`lacks` has looked at the files they name), each a map's whole definition, declared after what
    /// its content module declared: every map, then every entrance, then the rest, so that they name each other in any
    /// order. A file with a fault adds nothing of its map, and the others are as they are without it: what led there is
    /// left out, and said.
    pub fn declare_files(&mut self, files: &[MapFile]) -> MapFiles {
        let mut out = MapFiles::default();
        let (had, bytes) = (self.decls.len(), self.def_bytes);
        let mut refused: Vec<Option<String>> = vec![None; files.len()];
        for (i, f) in files.iter().enumerate() {
            let same = |id: &str| id.eq_ignore_ascii_case(f.id());
            if self.decls.iter().any(|e| e.kind == Kind::Map && same(&e.id)) {
                out.notes.push(format!(
                    "{}: the map \"{}\" is declared by the mod's code: the file is not",
                    f.path,
                    f.id()
                ));
                refused[i] = Some(String::new());
            } else if let Some(other) = files[..i].iter().find(|o| same(o.id())) {
                let why =
                    format!("the id \"{}\" is the map's of {} already: a map's id is its own", f.id(), other.path);
                refused[i] = Some(why);
            }
        }
        // (again without the one refused, until all that are left pass together)
        let left = loop {
            self.decls.truncate(had);
            self.def_bytes = bytes;
            match self.try_files(files, &refused) {
                Ok(left) => break left,
                Err((i, e)) => refused[i] = Some(e.to_string()),
            }
        };
        for (f, why) in files.iter().zip(refused) {
            match why {
                None => out.made.push(f.path.clone()),
                Some(why) if why.is_empty() => {}
                Some(why) => out.wrong.push(format!("{}: {why}", f.path)),
            }
        }
        out.wrong.extend(left);
        out
    }

    /// The files not `refused`, declared: what is left out of them, or the first that is refused and why.
    fn try_files(
        &mut self,
        files: &[MapFile],
        refused: &[Option<String>],
    ) -> Result<Vec<String>, (usize, DeclareError)> {
        let live = || files.iter().enumerate().filter(|(i, _)| refused[*i].is_none());
        // (a file of a map the code declared is not one that is missing)
        let gone: Vec<&MapFile> = files
            .iter()
            .zip(refused)
            .filter(|(_, r)| r.as_ref().is_some_and(|r| !r.is_empty()))
            .map(|(f, _)| f)
            .collect();
        let mut names = vec![String::new(); files.len()];
        for (i, f) in live() {
            names[i] = self.declare_map(&f.def).map_err(|e| (i, e))?;
        }
        let maps: Vec<String> = self.decls.iter().filter(|e| e.kind == Kind::Map).map(|e| e.id.clone()).collect();
        let mut left = Vec::new();
        for lists in [&LISTS[..1], &LISTS[1..]] {
            for (i, f) in live() {
                for (list, _) in lists {
                    let here: Vec<String> =
                        self.decls.iter().filter(|e| e.kind == Kind::Entrance).map(|e| e.id.clone()).collect();
                    let said = self
                        .declare_list(&f.def, &names[i], list, &mut |e| missing(e, &gone, &maps, &here))
                        .map_err(|e| (i, e))?;
                    left.extend(said.into_iter().map(|s| format!("{}: {s}", f.path)));
                }
            }
        }
        for (i, f) in live() {
            self.declare_adventure(&f.def).map_err(|e| (i, e))?;
        }
        Ok(left)
    }
}

/// Why an entry is left out: its map, or the entrance it leads to, is of a file that is refused.
fn missing(e: &Json, gone: &[&MapFile], maps: &[String], entrances: &[String]) -> Option<String> {
    let own = |key: &str| str_field(e, key).map(|id| id.strip_prefix(':').unwrap_or(id));
    if let Some(id) = own("map").filter(|id| !maps.iter().any(|m| m == id))
        && let Some(f) = gone.iter().find(|f| f.id() == id)
    {
        return Some(format!("its map \"{id}\" is not added ({})", f.path));
    }
    let to = own("to").filter(|id| !entrances.iter().any(|m| m == id))?;
    let f = gone.iter().find(|f| f.has_entrance(to))?;
    Some(format!("the entrance \"{to}\" it leads to is not added ({})", f.path))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "test/cave";

    fn cave(more: &str) -> String {
        format!(r#"{{"id": "Cave", "like": "BottomOfTheWell"{more}}}"#)
    }

    fn file(path: &str, text: &str) -> MapFile {
        MapFile::read(path, text.as_bytes()).expect("a map's").expect("read")
    }

    fn kinds(c: &Content) -> Vec<(&'static str, String)> {
        c.entries().map(|e| (e.kind.name(), e.id.to_owned())).collect()
    }

    /// The JSON one declaration was made of.
    fn def(c: &Content, kind: Kind, id: &str) -> String {
        c.decls.iter().find(|e| e.kind == kind && e.id == id).expect("declared").def.clone()
    }

    const FULL: &str = r#", "name": {"en": "The Cave", "fr": "La grotte"},
        "entrances": [{"id": "Gate", "position": [0, 0, 4]},
            {"id": "Yard", "map": "KakarikoVillage", "age": "adult", "position": [1, 2, 3], "listed": false}],
        "exits": [{"id": "Out", "center": [0, 1, 6], "size": [3, 2, 1], "to": "Yard"},
            {"id": "In", "map": "KakarikoVillage", "age": "adult", "center": [0, 1, 6], "size": [3, 2, 1], "to": "Gate"}],
        "models": [{"id": "Look0", "gltf": "maps/cave/look.glb", "from": "SomeRock"}],
        "places": [{"id": "Look0", "actor": "Look0", "position": [0, 0, 0], "layer": "static"},
            {"id": "Pot", "actor": "Obj_Pot", "position": [0, 0, 0], "layer": "static", "links": ["Look0"]}],
        "lights": [{"id": "Lamp", "position": [0, 2, 0]}],
        "made": {"by": "Longshot.exe mod map"}, "$schema": "x""#;

    #[test]
    fn an_adventure_begins_in_its_map() {
        let gate =
            r#", "entrances": [{"id": "Gate", "position": [0, 0, 4]}], "adventure": {"start": "Gate", "stays": false}"#;
        let mut c = Content::new(ID, "");
        let out = c.declare_files(&[file("maps/cave.json", &cave(gate))]);
        assert_eq!((out.made.len(), out.wrong), (1, vec![]));
        let a = c.adventure().expect("its adventure");
        assert!(!a.stays && a.start == ":Gate", "{a:?}");
        // (no such entrance, and a second one of the mod's: said by their file, and that map is not made)
        let lost = cave(r#", "adventure": {"start": "Nowhere"}"#);
        let out = Content::new(ID, "").declare_files(&[file("maps/cave.json", &lost)]);
        assert!(out.made.is_empty() && out.wrong[0].starts_with("maps/cave.json: \"adventure\": "), "{out:?}");
        let other = cave(gate).replace("Cave", "Hall").replace("Gate", "Door");
        let out =
            Content::new(ID, "").declare_files(&[file("maps/cave.json", &cave(gate)), file("maps/hall.json", &other)]);
        assert_eq!((out.made.len(), out.wrong.len()), (1, 1), "{out:?}");
    }

    #[test]
    fn a_whole_definition_is_its_calls() {
        let w = super::super::word(ID);
        let mut c = Content::new(ID, "");
        assert_eq!(c.declare("map", cave(FULL).as_bytes()).unwrap(), format!("{w}_Cave"));
        let of = |k: &str, id: &str| (Kind::from_name(k).unwrap().name(), id.to_owned());
        let wanted = [
            of("map", "Cave"),
            of("entrance", "Gate"),
            of("entrance", "Yard"),
            of("model", "Look0"),
            of("actor", "Look0"),
            of("place", "Look0"),
            of("place", "Pot"),
            of("light", "Lamp"),
            of("exit", "Out"),
            of("exit", "In"),
        ];
        assert_eq!(kinds(&c), wanted);
        // (in its map, of no age, unless it names another)
        let gate = def(&c, Kind::Entrance, "Gate");
        assert!(gate.contains(&format!(r#""map":"{w}_Cave","age":"none""#)), "{gate}");
        assert!(def(&c, Kind::Entrance, "Yard").contains(r#""map":"KakarikoVillage","age":"adult""#));
        assert!(def(&c, Kind::Exit, "In").contains(r#""to":":Gate""#));
        assert!(def(&c, Kind::Place, "Look0").contains(&format!(r#""actor":"Land_{w}_Look0""#)));
        assert!(def(&c, Kind::Actor, "Look0").contains(&format!(r#""from":"{LOOK}","model":"{w}_Look0""#)));
        let links = def(&c, Kind::Place, "Pot");
        assert!(links.contains(r#""links":["0x"#), "{links}");
        assert!(c.places().eq([("Gate".to_owned(), "The Cave".to_owned())]));
        // (and the plan it is kept as is the same declarations)
        let again = Content::from_plan(ID, "", c.plan().as_bytes()).unwrap();
        assert_eq!(kinds(&again), kinds(&c));
    }

    /// A part of the look is drawn as far away as the game's pieces of its size, not as the small stone it is made from; one
    /// worn by an actor the mod names, as far as that actor.
    #[test]
    fn a_part_of_the_look_is_drawn_from_afar() {
        let mut c = Content::new(ID, "");
        let models = r#", "models": [{"id": "Floor", "gltf": "a.glb", "from": "SomeRock"},
            {"id": "Shed", "gltf": "b.glb", "from": "SomeRock", "actor": "Land_Shed"}]"#;
        c.declare("map", cave(models).as_bytes()).unwrap();
        let range = |id: &str| {
            let d = json::parse(def(&c, Kind::Actor, id).as_bytes()).unwrap();
            (str_field(&d, "from").unwrap().to_owned(), super::super::declare::range_of(&d))
        };
        // (its files read sooner; where it works stays the stone's)
        assert_eq!(range("Floor"), (LOOK.to_owned(), [None, Some(540.0), Some(640.0)]));
        assert_eq!(range("Shed"), ("Land_Shed".to_owned(), [None; 3]));
    }

    /// The editor's schema takes the fields the checks take, list by list.
    #[test]
    fn the_schema_has_the_fields_the_checks_take() {
        let schema = json::parse(SCHEMA.as_bytes()).unwrap();
        assert_eq!(schema.get("$id").and_then(Json::as_str), Some(SCHEMA_URL));
        let top = schema.get("properties").unwrap();
        let keys = |v: &Json| v.as_object().unwrap().iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        // (a list's entry is one of the schema's own definitions, by its name)
        let entry = |list: &str| top.get(list)?.get("items")?.get("$ref")?.as_str()?.strip_prefix("#/$defs/");
        let fields = |list: &str| {
            let of = entry(list).and_then(|name| schema.get("$defs")?.get(name)?.get("properties"));
            keys(of.unwrap_or_else(|| panic!("{list}: no definition of its entries")))
        };
        // (a field that is taken is refused for its value here, or not at all: never for its name)
        let taken = |def: String| {
            let e = Content::new(ID, "").declare("map", def.as_bytes()).err().map_or(String::new(), |e| e.to_string());
            !(e.contains("which it does not take") || e.contains("which is not one of"))
        };
        for k in keys(top) {
            assert!(["id", "like"].contains(&k.as_str()) || taken(cave(&format!(r#", "{k}": null"#))), "{k}");
        }
        assert!(!taken(cave(r#", "lamp": null"#)));
        let all: std::collections::BTreeSet<String> = LISTS.iter().flat_map(|(l, _)| fields(l)).collect();
        for (list, _) in LISTS {
            let has = fields(list);
            for k in all.iter().filter(|k| *k != "id") {
                let gltf = if list == "models" && k != "gltf" { r#", "gltf": "a.glb""# } else { "" };
                let entry = format!(r#", "{list}": [{{"id": "X"{gltf}, "{k}": 7}}]"#);
                assert_eq!(taken(cave(&entry)), has.contains(k), "{list}: {k}");
            }
        }
    }

    #[test]
    fn a_part_that_is_refused_is_named_and_leaves_nothing() {
        for (more, why) in [
            (r#", "exits": [{"id": "Out", "center": [0, 0, 0], "size": [1, 1, 1], "to": "Yrd"}]"#, "exits \"Out\": "),
            (r#", "lights": [{"position": [0, 0, 0]}]"#, "lights 1: \"id\""),
            (r#", "places": {}"#, "a map's \"places\" is a list"),
            (r#", "places": [3]"#, "places 1: a declaration is an object"),
            (r#", "lihgts": []"#, "a map has \"lihgts\", which is not one of id, like, name"),
            (r#", "name": "", "made": {}"#, "a map's \"name\""),
        ] {
            let mut c = Content::new(ID, "");
            let e = c.declare("map", cave(more).as_bytes()).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
            assert!(c.is_empty() && c.def_bytes == 0);
        }
    }

    #[test]
    fn a_file_that_is_no_map_and_one_with_a_fault() {
        assert!(MapFile::read("maps/x.json", br#"{"places": []}"#).is_none());
        let why = |text: &str| MapFile::read("maps/x.json", text.as_bytes()).expect("a map's").unwrap_err();
        assert!(why(r#"{"like": "SomeMap"}"#).starts_with("maps/x.json: \"id\" is "));
        assert!(why("{").starts_with("maps/x.json: not JSON: "));
    }

    #[test]
    fn a_file_it_names_that_is_not_there_is_named() {
        let f = file(
            "maps/cave.json",
            &cave(
                r#", "collision": {"model": "maps/a.glb"},
            "models": [{"id": "Look", "gltf": "maps/b.glb", "from": "X", "skin": {"T_Alb": "maps/c.png"}}]"#,
            ),
        );
        assert_eq!(f.files().len(), 3);
        assert!(f.lacks(|_| true).is_none());
        let why = f.lacks(|path| path != "maps/b.glb").unwrap();
        assert_eq!(why, "maps/cave.json: models \"Look\": \"gltf\" is maps/b.glb, and the mod has no such file");
    }

    #[test]
    fn files_name_each_other_in_any_order() {
        let way = |id: &str, to: &str| {
            format!(
                r#"{{"id": "{id}", "like": "SomeMap", "entrances": [{{"id": "{id}Gate", "position": [0, 0, 0]}}],
                "exits": [{{"id": "To{to}", "center": [0, 0, 0], "size": [1, 1, 1], "to": "{to}Gate"}}]}}"#
            )
        };
        let mut c = Content::new(ID, "");
        let said = c.declare_files(&[file("maps/a.json", &way("A", "B")), file("maps/b.json", &way("B", "A"))]);
        assert_eq!((said.made.len(), said.wrong), (2, vec![]));
        assert_eq!(c.len(), 6);
    }

    #[test]
    fn a_file_with_a_fault_costs_its_map_alone() {
        let good = r#"{"id": "Good", "like": "SomeMap", "entrances": [{"id": "Here", "position": [0, 0, 0]}],
            "exits": [{"id": "ToBad", "center": [0, 0, 0], "size": [1, 1, 1], "to": "There"}]}"#;
        let bad = r#"{"id": "Bad", "like": "SomeMap", "entrances": [{"id": "There", "position": [0, 0, 0]}],
            "lights": [{"id": "Lamp", "position": "up"}]}"#;
        let mut c = Content::new(ID, "");
        let said = c.declare_files(&[file("maps/bad.json", bad), file("maps/good.json", good)]);
        assert_eq!(said.made, ["maps/good.json"]);
        assert!(said.wrong[0].starts_with("maps/bad.json: lights \"Lamp\": "), "{said:?}");
        assert!(
            said.wrong[1].starts_with("maps/good.json: exits \"ToBad\" is left out: the entrance \"There\""),
            "{said:?}"
        );
        assert_eq!(c.entries().map(|e| e.id).collect::<Vec<_>>(), ["Good", "Here"]);
    }

    #[test]
    fn two_maps_of_one_id_are_refused_by_name_and_the_codes_is_kept() {
        let one = |path: &str| file(path, &cave(""));
        let mut c = Content::new(ID, "");
        let said = c.declare_files(&[one("maps/a.json"), one("maps/b.json")]);
        assert_eq!(said.made, ["maps/a.json"]);
        assert_eq!(
            said.wrong,
            ["maps/b.json: the id \"Cave\" is the map's of maps/a.json already: a map's id is its own"]
        );
        let mut c = Content::new(ID, "");
        c.declare("map", cave(r#", "bake": false"#).as_bytes()).unwrap();
        let said = c.declare_files(&[one("maps/a.json")]);
        assert!(said.made.is_empty() && said.wrong.is_empty() && said.notes.len() == 1 && c.len() == 1, "{said:?}");
    }
}
