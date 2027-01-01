//! `content.grotto`: a hole in the ground and the way out of the cave under it, as the game makes its own.
//!
//! In this game a grotto is no map of its own: its cave is in the same map, straight under the hole. Two of the game's
//! logic modules run over a few actors placed there (the map's `AiGroups`):
//!
//! - **the way in**: an area under the hole's edge; Link falling into it, `HidingHole_Entry_01` fades the screen and puts
//!   him at the cave's arrival, a little above its floor;
//! - **the way out**: a bean leaf on the cave's floor with a rail straight up the shaft; Link standing on it,
//!   `HidingHole_Exit_01` lifts him, fades, and he jumps out beside the hole.
//!
//! Every distance here is the game's: its 58 ways out of this kind have the same parts at the same offsets, and only the
//! depth differs (docs/dev/reference/content.md#grottoes).

use super::declare::{map_files, map_name_ok, number_list, one_of};
use super::outputs::{numbers, srt_hash, triple};
use super::{Content, Decl, Kind, path_hash, path_point_hash, place_hash, str_field};
use crate::json::{Json, fmt_g};

use std::f64::consts::PI;

type R<T = ()> = Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// The game's module of a way in, and of a way out.
const WAY_IN: &str = "Gimmick_Ocarina_Appearance_01_Common/Gimmick_Ocarina_Appearance_01_Common_2983";
const WAY_OUT: &str = "Gimmick_GetOnMagicBeanLeaf_A_02_Move/Gimmick_GetOnMagicBeanLeaf_A_02_Move_65e4";
/// The leaf that carries Link out.
const LEAF: &str = "Obj_Plant_MagicBeanLeaf_A_02";
/// How far under the hole's edge Link is taken in, when the grotto does not say (m).
const DEPTH: f64 = 1.9;
/// How far over the cave's floor he arrives (m).
const ARRIVES: f64 = 3.4;
/// How far over his arrival he is taken in, at least (m): the area that takes him in is clear of where he arrives.
const CLEAR: f64 = 2.0;
/// How far the cave's floor is under the hole's edge, at least and at most (m): the game's are 15 to 77.
const UNDER: (f64, f64) = (8.0, 200.0);

/// A grotto (`{ id, map, age, hole, floor, face, depth, out, horse }`): its name, the mod's word and its id.
pub(super) fn grotto_ok(c: &Content, d: &Json) -> R<String> {
    one_of(d, &["id", "map", "age", "hole", "floor", "face", "depth", "out", "horse"], "a grotto")?;
    if !str_field(d, "map").is_some_and(|m| map_name_ok(m, str_field(d, "age"))) {
        bail!("a grotto's \"map\" is a map's name (SomeField)");
    }
    let age = str_field(d, "age");
    if d.get("age").is_some() && !matches!(age, Some("child" | "adult" | "both" | "none")) {
        bail!("a grotto's \"age\" is \"child\", \"adult\" or \"both\", or \"none\" (a map of no age)");
    }
    super::maps::own_map_age_ok(c, d, "a grotto")?;
    if !number_list(d.get("hole"), 3) {
        bail!("a grotto's \"hole\" is [x, y, z]: the middle of the hole, at the height of the ground around it");
    }
    let Some(floor) = d.get("floor").and_then(Json::as_f64) else {
        bail!("a grotto's \"floor\" is the height (y) of the cave's floor straight under the hole");
    };
    let under = numbers(d.get("hole"), 1.0, 0.0)[1] - floor;
    if !(UNDER.0..=UNDER.1).contains(&under) {
        bail!("a grotto's \"floor\" is {} to {} m under its hole (this one {} m)", UNDER.0, UNDER.1, fmt_g(under, 6));
    }
    if d.get("face").is_some_and(|f| !f.as_f64().is_some_and(|f| f.abs() <= 360.0)) {
        bail!(
            "a grotto's \"face\" is the way Link faces as he arrives and jumps out, in degrees about y (-360 to 360)"
        );
    }
    if d.get("depth").is_some_and(|n| !n.as_f64().is_some_and(|n| (0.0..=under - ARRIVES - CLEAR).contains(&n))) {
        bail!(
            "a grotto's \"depth\" is how far under the ground Link is taken in as he falls: {DEPTH} when left out, 0 \
             over ground with no hole, at most {}",
            fmt_g(under - ARRIVES - CLEAR, 6)
        );
    }
    for (key, what) in [("out", "where Link lands as he jumps out"), ("horse", "where his horse waits")] {
        if d.get(key).is_some_and(|v| !number_list(Some(v), 3)) {
            bail!("a grotto's \"{key}\" is [x, y, z]: {what}");
        }
    }
    Ok(format!("{}_{}", c.word, str_field(d, "id").unwrap_or_default()))
}

/// A grotto's parts in one map file.
struct Parts<'a> {
    c: &'a Content,
    e: &'a Decl,
    file: &'a str,
    /// The way Link faces, about y, in radians.
    turn: f64,
}

impl Parts<'_> {
    fn hash(&self, part: &str) -> u64 {
        place_hash(&self.c.mod_id, self.file, &format!("{}@{part}", self.e.id))
    }

    /// `at`, and from there `side` to the left and `ahead` the way Link faces.
    fn from(&self, at: [f64; 3], side: f64, up: f64, ahead: f64) -> [f64; 3] {
        let (s, c) = self.turn.sin_cos();
        [at[0] + side * c + ahead * s, at[1] + up, at[2] - side * s + ahead * c]
    }

    /// An op that places a part.
    fn placed(&self, part: &str, actor: &str, at: [f64; 3], scale: [f64; 3], more: &str) -> String {
        let t = self.turn;
        let srt = [scale[0], scale[1], scale[2], 0.0, t, 0.0, at[0], at[1], at[2]];
        let scaled = if scale == [1.0; 3] { String::new() } else { format!(", \"Scale\": {}", triple(&scale)) };
        format!(
            "{{\"op\": \"add\", \"hash\": \"0x{:016x}\", \"value\": {{\"Gyaml\": \"{actor}\", \"SRTHash\": {}, \
             \"Translate\": {}, \"Rotate\": {}{scaled}{more}}}}}",
            self.hash(part),
            srt_hash(&srt),
            triple(&at),
            triple(&[0.0, t, 0.0])
        )
    }

    /// The actor that asks for one of the grotto's events, linked to the places the event uses.
    fn asks(&self, part: &str, event: &str, at: [f64; 3], links: &[&str]) -> String {
        let me = self.hash(part);
        let links: Vec<String> = links
            .iter()
            .map(|to| {
                format!(
                    "{{\"Dst\": \"0x{:016x}\", \"Gyaml\": \"Reference\", \"Name\": \"Reference\", \"Src\": \
                     \"0x{me:016x}\"}}",
                    self.hash(to)
                )
            })
            .collect();
        let more = format!(", \"Dynamic\": {{\"RequestEventName\": \"{event}\"}}, \"Links\": [{}]", links.join(", "));
        self.placed(part, "EventRequestActor", at, [1.0; 3], &more)
    }

    /// An op that runs one of the game's modules over parts, each by the module's name for it.
    fn group(&self, part: &str, module: &str, refs: &[(&str, &str)]) -> String {
        let hash = self.hash(part);
        let name = module.rsplit('/').next().unwrap_or(module);
        let refs: Vec<String> = refs
            .iter()
            .map(|(id, to)| {
                format!("{{\"Id\": \"{id}\", \"Path\": \"{id}\", \"Reference\": \"0x{:016x}\"}}", self.hash(to))
            })
            .collect();
        format!(
            "{{\"op\": \"add\", \"hash\": \"0x{hash:016x}\", \"group\": true, \"value\": {{\"InstanceName\": \
             \"{name}_{:04x}\", \"Logic\": \"Logic/Module/{module}.logic.module.ain\", \"References\": [{}]}}}}",
            hash & 0xffff,
            refs.join(", ")
        )
    }
}

/// The grottoes' ops in one map file: its rails', and its placements', whose last are its AI groups.
#[derive(Default)]
pub(super) struct Ops {
    pub(super) file: String,
    pub(super) rails: Vec<String>,
    pub(super) places: Vec<String>,
}

fn grotto(c: &Content, e: &Decl, ops: &mut Ops) {
    let d = &e.json;
    let turn = d.get("face").and_then(Json::as_f64).unwrap_or(0.0) * PI / 180.0;
    let file = ops.file.clone();
    let p = Parts { c, e, file: &file, turn };
    let hole = numbers(d.get("hole"), 1.0, 0.0);
    let floor = [hole[0], d.get("floor").and_then(Json::as_f64).unwrap_or_default(), hole[2]];
    let leaf = p.from(floor, 0.0, 0.1, 0.0);
    let depth = d.get("depth").and_then(Json::as_f64).unwrap_or(DEPTH);
    let at = |key: &str, else_at: [f64; 3]| if d.get(key).is_some() { numbers(d.get(key), 1.0, 0.0) } else { else_at };
    let one = [1.0; 3];
    let named = |n: &str| format!(", \"Name\": \"HidingHole_{n}\"");
    let round = ", \"Dynamic\": {\"RigidBodyShapeType\": 3}";
    let rail = path_hash(&c.mod_id, &file, &format!("{}@leaf", e.id));
    let anchor = |part: &str, at: [f64; 3], name: &str| p.placed(part, "DestinationAnchor", at, one, &named(name));

    ops.places.extend([
        // the way in
        anchor("edge", hole, "FieldEntranceGo"),
        anchor("arrival", p.from(floor, 0.0, ARRIVES, 0.0), "HoleEntrance"),
        p.placed("fall", "Area", p.from(hole, 0.0, -depth, 0.0), [1.0, 0.5, 1.0], round),
        p.asks("enter", "HidingHole_Entry_01", p.from(hole, 2.37, 0.85, -1.37), &["edge", "arrival", "leaf"]),
        // the way out
        p.placed(
            "leaf",
            LEAF,
            leaf,
            one,
            &format!(
                ", \"Rails\": [{{\"Dst\": \"0x{rail:016x}\", \"Gyaml\": \"Reference\", \"Name\": \"Reference\"}}]"
            ),
        ),
        p.placed("stand", "Area", floor, [0.75, 1.0, 0.75], round),
        // (the shaft he rises in: half its height and 1.5 m, 10.07 m at least, as the game's)
        p.placed("shaft", "Area", floor, [0.85, ((hole[1] - floor[1]) / 2.0 + 1.5).max(10.07), 0.85], round),
        anchor("lift", p.from(leaf, 0.0, 0.28, 0.0), "FieldExitGo"),
        anchor("top", p.from(hole, 0.0, 0.2, 0.0), "HoleExit"),
        anchor("beside", at("out", p.from(hole, 0.0, 0.0, 2.0)), "HoleExitGo"),
        anchor("horse", at("horse", p.from(hole, 0.0, 0.0, 3.52)), "HoseMovePos"),
        p.asks(
            "leave",
            "HidingHole_Exit_01",
            p.from(leaf, 0.1, 5.15, 4.11),
            &["lift", "top", "leaf", "beside", "horse"],
        ),
    ]);
    let far = fmt_g(hole[1] - floor[1], 9);
    ops.rails.push(format!(
        "{{\"op\": \"add\", \"hash\": \"0x{rail:016x}\", \"value\": {{\"IsClosed\": false, \"Points\": [{{\"Hash\": \
         \"0x{:016x}\", \"NextDistance\": {far}, \"Translate\": {}}}, {{\"Hash\": \"0x{:016x}\", \"PrevDistance\": \
         {far}, \"Translate\": {}}}]}}}}",
        path_point_hash(rail, 0),
        triple(&floor),
        path_point_hash(rail, 1),
        triple(&hole)
    ));
    ops.places.push(p.group(
        "wayIn",
        WAY_IN,
        &[
            ("DestinationAnchor_5845", "arrival"),
            ("Area_826a", "fall"),
            ("EventRequestActor_9549", "enter"),
            ("DestinationAnchor_cf5c", "edge"),
        ],
    ));
    ops.places.push(p.group(
        "wayOut",
        WAY_OUT,
        &[
            ("EventRequestActor_63b5", "leave"),
            ("Area_6575", "stand"),
            ("DestinationAnchor_9469", "lift"),
            ("DestinationAnchor_bad8", "top"),
            ("Area_c89a", "shaft"),
            ("Obj_Plant_MagicBeanLeaf_A_02_be6a", "leaf"),
        ],
    ));
}

/// The ops of the grottoes, by the map file they are for, in the order the files are first named.
pub(super) fn ops(c: &Content) -> Vec<Ops> {
    let mut files: Vec<Ops> = Vec::new();
    for e in c.decls.iter().filter(|e| e.kind == Kind::Grotto) {
        let map = str_field(&e.json, "map").unwrap_or_default();
        for file in map_files(map, str_field(&e.json, "age"), Some("static")) {
            let k = files.iter().position(|o| o.file == file).unwrap_or_else(|| {
                files.push(Ops { file, ..Ops::default() });
                files.len() - 1
            });
            grotto(c, e, &mut files[k]);
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byml::{Dict, Document, Node};
    use crate::patch::{Patch, PatchUse, apply};

    /// The patches the stage writes for these grottoes of one mod: each one's path and text.
    fn made_by(mod_id: &str, defs: &[&str]) -> Result<Vec<(String, String)>, String> {
        let mut c = Content::new(mod_id, "");
        for def in defs {
            c.declare("grotto", def.as_bytes()).map_err(|e| e.to_string())?;
        }
        Ok(super::super::outputs::grotto_patches(&c))
    }

    fn made(def: &str) -> Result<Vec<(String, String)>, String> {
        made_by("a/b", &[def])
    }

    /// A map with a grotto's patches applied, each of which must apply whole.
    fn map_with(def: &str) -> Node {
        map_of(&made(def).unwrap())
    }

    fn map_of(patches: &[(String, String)]) -> Node {
        let mut root = Dict::new();
        root.set("Actors", Node::Array(Vec::new()));
        let mut doc = Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) };
        for (path, text) in patches {
            let patch = Patch::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{path}: {e}: {text}"));
            let done = apply(&mut doc, &[PatchUse { patch: &patch, layer: 0 }]);
            assert!(done.failures.is_empty(), "{path}: {:?}", done.failures);
        }
        doc.root.unwrap()
    }

    fn list<'n>(n: &'n Node, key: &str) -> &'n [Node] {
        n.get(key).and_then(Node::as_array).map(Vec::as_slice).unwrap_or_default()
    }

    fn at(n: &Node) -> [f64; 3] {
        let v = list(n, "Translate");
        std::array::from_fn(|k| v[k].as_f64().unwrap())
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
    }

    const DEF: &str =
        r#"{"id": "Den", "map": "Field", "age": "child", "hole": [10, 100, 20], "floor": 60, "face": 90}"#;

    #[test]
    fn a_grotto_has_the_games_parts_where_the_game_has_them() {
        let map = map_with(DEF);
        let actors = list(&map, "Actors");
        assert_eq!(actors.len(), 12);
        let named = |n: &str| {
            let is = |a: &&Node| a.get("Name").and_then(Node::text) == Some(n);
            at(actors.iter().find(is).unwrap_or_else(|| panic!("{n}")))
        };
        assert!(near(named("HidingHole_FieldEntranceGo"), [10.0, 100.0, 20.0]));
        assert!(near(named("HidingHole_HoleEntrance"), [10.0, 63.4, 20.0]));
        assert!(near(named("HidingHole_FieldExitGo"), [10.0, 60.38, 20.0]));
        assert!(near(named("HidingHole_HoleExit"), [10.0, 100.2, 20.0]));
        // (ahead of him as he faces, x at 90 degrees)
        assert!(near(named("HidingHole_HoleExitGo"), [12.0, 100.0, 20.0]));
        assert!(near(named("HidingHole_HoseMovePos"), [13.52, 100.0, 20.0]));
        // (a placement's hash of where it is has its turn: the hole's edge, at one place whichever way he faces)
        let edge = |map: &Node| {
            let is = |a: &&Node| a.get("Name").and_then(Node::text) == Some("HidingHole_FieldEntranceGo");
            list(map, "Actors").iter().find(is).and_then(|a| a.get("SRTHash")).cloned().unwrap()
        };
        assert_ne!(edge(&map), edge(&map_with(&DEF.replace("\"face\": 90", "\"face\": 45"))));
    }

    /// The part a module's name for it, or an event's, stands for, by what it is: a name on another part is seen.
    #[test]
    fn each_part_is_the_one_its_module_means() {
        let map = map_with(DEF);
        let actors = list(&map, "Actors");
        let hash = |n: &Node, key: &str| match n.get(key) {
            Some(Node::UInt64(h)) => *h,
            other => panic!("{key} is a uint64: {other:?}"),
        };
        let part = |module: usize, id: &str| {
            let refs = list(&list(&map, "AiGroups")[module], "References");
            let r =
                refs.iter().find(|r| r.get("Id").and_then(Node::text) == Some(id)).unwrap_or_else(|| panic!("{id}"));
            actors.iter().find(|a| hash(a, "Hash") == hash(r, "Reference")).unwrap()
        };
        let scale = |a: &Node| -> [f64; 3] {
            let v = list(a, "Scale");
            std::array::from_fn(|k| v.get(k).map_or(1.0, |n| n.as_f64().unwrap()))
        };
        let name = |a: &Node| a.get("Name").and_then(Node::text).unwrap_or_default().to_owned();
        let event = |a: &Node| {
            a.get("Dynamic").and_then(|d| d.get("RequestEventName")).and_then(Node::text).unwrap_or_default().to_owned()
        };
        // (the way in: taken in 1.9 m under the edge, by an area 1 m wide)
        let fall = part(0, "Area_826a");
        assert!(near(at(fall), [10.0, 98.1, 20.0]) && near(scale(fall), [1.0, 0.5, 1.0]));
        assert_eq!(name(part(0, "DestinationAnchor_5845")), "HidingHole_HoleEntrance");
        assert_eq!(name(part(0, "DestinationAnchor_cf5c")), "HidingHole_FieldEntranceGo");
        assert_eq!(event(part(0, "EventRequestActor_9549")), "HidingHole_Entry_01");
        // (the way out: the area on the leaf, and the shaft's, half its 40 m and 1.5)
        let (stand, shaft) = (part(1, "Area_6575"), part(1, "Area_c89a"));
        assert!(near(at(stand), [10.0, 60.0, 20.0]) && near(scale(stand), [0.75, 1.0, 0.75]));
        assert!(near(at(shaft), [10.0, 60.0, 20.0]) && near(scale(shaft), [0.85, 21.5, 0.85]));
        let leaf = part(1, "Obj_Plant_MagicBeanLeaf_A_02_be6a");
        assert_eq!(leaf.get("Gyaml").and_then(Node::text), Some(LEAF));
        assert!(near(at(leaf), [10.0, 60.1, 20.0]));
        assert_eq!(name(part(1, "DestinationAnchor_9469")), "HidingHole_FieldExitGo");
        assert_eq!(name(part(1, "DestinationAnchor_bad8")), "HidingHole_HoleExit");
        assert_eq!(event(part(1, "EventRequestActor_63b5")), "HidingHole_Exit_01");
        // (a shallow cave's shaft is the game's shortest)
        let low = map_with(&DEF.replace("\"floor\": 60", "\"floor\": 92"));
        assert!(list(&low, "Actors").iter().any(|a| near(scale(a), [0.85, 10.07, 0.85])));
    }

    /// Two grottoes of a mod, and another mod's of the same id, in one map: no id is another's.
    #[test]
    fn grottoes_of_one_map_keep_apart() {
        let two = DEF.replace("Den", "Den2");
        let mut all = made_by("a/b", &[DEF, &two]).unwrap();
        assert_eq!(all.len(), 2, "one map file: its rails, and its placements with its groups");
        all.extend(made_by("c/d", &[DEF]).unwrap());
        let map = map_of(&all);
        for (key, each) in [("Actors", 12), ("Rails", 1), ("AiGroups", 2)] {
            let mut ids: Vec<u64> = list(&map, key)
                .iter()
                .map(|n| match n.get("Hash") {
                    Some(Node::UInt64(h)) => *h,
                    other => panic!("{key}: {other:?}"),
                })
                .collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), 3 * each, "{key}");
        }
        assert!(made_by("a/b", &[DEF, DEF]).is_err(), "an id is one grotto's");
    }

    /// More grottoes than one patch holds are several patches, each of a size the loader reads, and all apply.
    #[test]
    fn many_grottoes_are_several_patches() {
        let defs: Vec<String> = (0..400).map(|n| DEF.replace("Den", &format!("Den{n}"))).collect();
        let made = made_by("a/b", &defs.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        assert!(made.iter().filter(|(path, _)| path.contains("-places-")).count() > 1);
        assert_eq!(list(&map_of(&made), "Actors").len(), 400 * 12);
    }

    /// Every hash that names a part (a link's, a module's, the leaf's rail) is the game's type and finds what it names.
    #[test]
    fn every_part_named_is_there() {
        let map = map_with(DEF);
        let hash = |n: &Node, key: &str| match n.get(key) {
            Some(Node::UInt64(h)) => *h,
            other => panic!("{key} is a uint64: {other:?}"),
        };
        let actors = list(&map, "Actors");
        let there: Vec<u64> = actors.iter().map(|a| hash(a, "Hash")).collect();
        let mut links = 0;
        for a in actors {
            for l in list(a, "Links") {
                assert_eq!(hash(l, "Src"), hash(a, "Hash"));
                assert!(there.contains(&hash(l, "Dst")));
                links += 1;
            }
        }
        assert_eq!(links, 3 + 5);
        let groups = list(&map, "AiGroups");
        assert_eq!(groups.iter().map(|g| list(g, "References").len()).collect::<Vec<_>>(), [4, 6]);
        assert!(groups.iter().flat_map(|g| list(g, "References")).all(|r| there.contains(&hash(r, "Reference"))));
        let rail = &list(&map, "Rails")[0];
        let leaf = actors.iter().find(|a| a.get("Gyaml").and_then(Node::text) == Some(LEAF)).unwrap();
        assert_eq!(hash(&list(leaf, "Rails")[0], "Dst"), hash(rail, "Hash"));
        assert!(near(at(&list(rail, "Points")[1]), [10.0, 100.0, 20.0]));
    }

    #[test]
    fn a_grotto_says_what_it_changes_of_the_games() {
        let def = DEF.replace("\"face\": 90", "\"depth\": 0, \"out\": [1, 2, 3], \"horse\": [4, 5, 6]");
        let map = map_with(&def);
        let of = |f: &dyn Fn(&Node) -> bool| at(list(&map, "Actors").iter().find(|a| f(a)).unwrap());
        assert!(near(of(&|a| a.get("Name").and_then(Node::text) == Some("HidingHole_HoleExitGo")), [1.0, 2.0, 3.0]));
        assert!(near(of(&|a| a.get("Name").and_then(Node::text) == Some("HidingHole_HoseMovePos")), [4.0, 5.0, 6.0]));
        assert!(near(of(&|a| a.get("Gyaml").and_then(Node::text) == Some("Area")), [10.0, 100.0, 20.0]));
    }

    /// Both of a map's ages when none is said, each with ids of its own; a map of no age has one file.
    #[test]
    fn a_grotto_is_in_the_maps_of_its_ages() {
        let both = made(&DEF.replace("\"age\": \"child\", ", "")).unwrap();
        assert_eq!(both.len(), 4, "each age: its rails, then its placements with their groups");
        assert!(both[0].1.contains("Banc/Field/Field_Child_Static.bcett.byml.zs"));
        assert!(both[2].1.contains("Banc/Field/Field_Adult_Static.bcett.byml.zs"));
        let first = |n: usize| both[n].1.split("0x").nth(1).unwrap()[..16].to_owned();
        assert!(both[1].1.contains("placements") && both[3].1.contains("placements"));
        assert_ne!(first(1), first(3), "a placement's own id in each");
        let adult = made(&DEF.replace("child", "adult")).unwrap();
        assert!(adult.len() == 2 && adult[0].1.contains("Field_Adult_Static"));
        let none = made(&DEF.replace("child", "none")).unwrap();
        assert!(none[0].1.contains("Banc/Field/Field_Static.bcett.byml.zs"));
        assert_eq!(none.len(), 2);
    }

    #[test]
    fn what_no_grotto_can_be_is_refused() {
        let why = |from: &str, to: &str| made(&DEF.replace(from, to)).unwrap_err();
        assert!(why("\"floor\": 60", "\"floor\": 95").contains("8 to 200 m under its hole (this one 5 m)"));
        assert!(why("\"floor\": 60, ", "").contains("\"floor\" is the height"));
        assert!(why("\"face\": 90", "\"depth\": 35").contains("at most 34.6"));
        assert!(why("[10, 100, 20]", "[10, 100]").contains("\"hole\" is [x, y, z]"));
        assert!(why("\"face\"", "\"turn\"").contains("turn"));
        assert!(why("\"floor\": 60", "\"floor\": -101").contains("(this one 201 m)"));
        assert!(why("\"face\": 90", "\"face\": 361").contains("-360 to 360"));
        assert!(why("\"face\": 90", "\"depth\": -1").contains("\"depth\" is how far"));
        assert!(why("child", "old").contains("\"age\" is"));
        assert!(why("\"Field\"", "\"../Field\"").contains("\"map\" is a map's name"));
        assert!(why("\"face\": 90", "\"out\": [1, 2]").contains("\"out\" is [x, y, z]"));
        assert!(why("\"face\": 90", "\"horse\": 3").contains("\"horse\" is [x, y, z]"));
    }
}
