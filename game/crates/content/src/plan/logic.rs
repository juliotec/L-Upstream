//! What a placement's `links` and `logic` name (`content.place`), looked for in the player's game: the logic module, its
//! parts, and the placements of the game's.
//!
//! A module may run others inside it: their parts have a path (`_d396/Area_32ae`), and each inner module has a line of its
//! own in the map's AI group, made here (docs/dev/reference/content.md#logic-modules).

use super::declare::{link_to, map_files, own_place, placement_id};
use super::outputs::{Game, GameFiles, OutputError};
use super::{Content, Decl, Kind, str_field};
use crate::ainb::Ainb;
use crate::byml::{Document, Node};
use crate::json::Json;

type R<T = ()> = Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// The parts of a module read, at most.
const PARTS: usize = 512;
/// Modules inside a module, at most (the game's go 4 deep).
const DEEP: usize = 8;

/// The modules inside the one a placement's `logic` names.
pub(super) struct Module {
    /// The placement's id.
    pub(super) place: String,
    pub(super) inner: Vec<Inner>,
}

/// A module inside another: its line's path (`_d396/AiGroup`), the name the outer one has for it, and its own.
pub(super) struct Inner {
    pub(super) path: String,
    pub(super) instance: String,
    pub(super) logic: String,
}

/// What a module names: its parts, and the modules it runs inside it, each by its path.
#[derive(Default)]
struct Parts {
    slots: Vec<String>,
    inner: Vec<Inner>,
}

/// The four hex digits a game's name ends with after a `_`, and what is before them.
fn numbered(name: &str) -> Option<(&str, &str)> {
    let (stem, id) = name.rsplit_once('_')?;
    (!stem.is_empty() && id.len() == 4 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
        .then_some((stem, id))
}

/// A module's file.
fn module_file(logic: &str) -> String {
    format!("Logic/{logic}.logic.module.ainb")
}

/// Every module and every placement of the game's that the mod's placements name, looked for in the player's game, where
/// there is one to read; what the modules have inside them.
pub(super) fn read(c: &Content, g: &Game<'_>) -> Result<Vec<Module>, OutputError> {
    let Some(files) = g.files.filter(|f| f.reads_files()) else { return Ok(Vec::new()) };
    let mut placed = Placed::default();
    let mut out = Vec::new();
    for e in c.decls.iter().filter(|e| e.kind == Kind::Place) {
        let fail = |why: String| OutputError::Tied { id: e.id.clone(), why };
        let links = e.json.get("links").and_then(Json::as_array).into_iter().flatten().map(link_to);
        there(c, e, links, files, &mut placed).map_err(|why| fail(format!("its links: {why}")))?;
        let Some(logic) = e.json.get("logic") else { continue };
        let parts = logic.get("parts").and_then(Json::as_object).into_iter().flatten().map(|(_, v)| v);
        there(c, e, parts, files, &mut placed).map_err(|why| fail(format!("its logic's parts: {why}")))?;
        let inner = module(files, logic).map_err(|why| fail(format!("its logic: {why}")))?;
        out.push(Module { place: e.id.clone(), inner });
    }
    Ok(out)
}

/// Each placement named is the mod's own, or one the game has in every file the placement `e` goes into.
fn there<'j>(
    c: &Content,
    e: &Decl,
    named: impl Iterator<Item = &'j Json>,
    files: &dyn GameFiles,
    placed: &mut Placed,
) -> R {
    let of = map_files(
        str_field(&e.json, "map").unwrap_or_default(),
        str_field(&e.json, "age"),
        str_field(&e.json, "layer"),
    );
    for id in named.filter_map(Json::as_str) {
        let Some(hash) = placement_id(id).filter(|_| own_place(c, id).is_none()) else { continue };
        for file in &of {
            if !placed.of(files, file)?.contains(&hash) {
                bail!("{file} has no placement {id}");
            }
        }
    }
    Ok(())
}

/// The modules inside a placement's `logic`, each of its parts taken and no other.
fn module(files: &dyn GameFiles, d: &Json) -> R<Vec<Inner>> {
    let logic = str_field(d, "module").unwrap_or_default();
    let mut module = Parts::default();
    parts(files, logic, "", DEEP, &mut module)?;
    let others = d.get("parts").and_then(Json::as_object).into_iter().flatten().map(|(part, _)| part.as_ref());
    let given: Vec<&str> = str_field(d, "as").into_iter().chain(others).collect();
    if let Some(other) = given.iter().find(|s| !module.slots.iter().any(|m| m == *s)) {
        bail!("{logic} has no part \"{other}\": it has {}", module.slots.join(", "));
    }
    let left: Vec<&str> = module.slots.iter().map(String::as_str).filter(|s| !given.contains(s)).collect();
    if !left.is_empty() {
        bail!("{logic} has parts with no placement: {}", left.join(", "));
    }
    Ok(module.inner)
}

fn parts(files: &dyn GameFiles, logic: &str, at: &str, deep: usize, out: &mut Parts) -> R {
    let file = module_file(logic);
    let Some(bytes) = files.file(&file) else { bail!("the game has no logic module {logic} ({file})") };
    let tree = Ainb::read(&bytes).map_err(|e| format!("{file} cannot be read: {e}"))?;
    for name in tree.instances() {
        // (an inner module's name is the module's own, numbered, with a number after it)
        let inner = numbered(&name).filter(|(m, _)| numbered(m).is_some() && files.has(&module_file(m)));
        if let Some((module, number)) = inner {
            if deep == 0 {
                bail!("{logic} has modules inside modules past {DEEP}");
            }
            let path = format!("{at}_{number}/");
            if out.inner.iter().any(|i| i.path == format!("{path}AiGroup")) {
                bail!("{logic} has two modules of the number {number} inside it: their parts cannot be told apart");
            }
            out.inner.push(Inner { path: format!("{path}AiGroup"), instance: name.clone(), logic: module.to_owned() });
            parts(files, module, &path, deep - 1, out)?;
        } else {
            out.slots.push(format!("{at}{name}"));
        }
        if out.slots.len() + out.inner.len() > PARTS {
            bail!("{logic} has more than {PARTS} parts");
        }
    }
    Ok(())
}

/// The placements of the map files looked at, each file read once.
#[derive(Default)]
struct Placed(Vec<(String, R<Vec<u64>>)>);

impl Placed {
    fn of(&mut self, files: &dyn GameFiles, file: &str) -> R<&[u64]> {
        let at = self.0.iter().position(|(f, _)| f == file).unwrap_or_else(|| {
            self.0.push((file.to_owned(), read_placed(files, file)));
            self.0.len() - 1
        });
        self.0[at].1.as_deref().map_err(Clone::clone)
    }
}

fn read_placed(files: &dyn GameFiles, file: &str) -> R<Vec<u64>> {
    let Some(b) = files.file(file) else {
        bail!("the game has no map file {file} (a placement of your own is named after its place())")
    };
    let map = Document::read(&b).map_err(|e| format!("{file} cannot be read: {e}"))?;
    let Some(actors) = map.root.as_ref().and_then(|r| r.get("Actors")).and_then(Node::as_array) else {
        bail!("{file} has no placements (no Actors list)");
    };
    Ok(actors
        .iter()
        .filter_map(|a| match a.get("Hash") {
            Some(&Node::UInt64(h)) => Some(h),
            Some(&Node::Int64(h)) => Some(h as u64),
            _ => None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ainb::model::tests::logic;
    use crate::byml::Dict;
    use crate::patch::{Patch, PatchUse, apply};
    use crate::plan::outputs::{GameModel, GameSchedule, OutputFile};
    use std::collections::BTreeMap;

    const CHILD: &str = "Banc/Field/Field_Child_Static.bcett.byml.zs";
    const ADULT: &str = "Banc/Field/Field_Adult_Static.bcett.byml.zs";
    const THERE: u64 = 0x00a1_b2c3_d4e5_f607;

    struct Files(BTreeMap<String, Vec<u8>>);

    impl GameFiles for Files {
        fn model_of(&self, name: &str) -> Result<GameModel, String> {
            Err(name.to_owned())
        }
        fn file(&self, path: &str) -> Option<Vec<u8>> {
            self.0.get(path).cloned()
        }
        fn schedule_of(&self, actor: &str) -> Result<GameSchedule, String> {
            Err(actor.to_owned())
        }
        fn animations_of(&self, actor: &str) -> Result<Vec<String>, String> {
            Err(actor.to_owned())
        }
        fn plays(&self, _: &[String], _: &[&str]) -> bool {
            false
        }
    }

    fn map(hash: u64) -> Vec<u8> {
        let mut actor = Dict::new();
        actor.set("Gyaml", Node::string("Obj_Door"));
        actor.set("Hash", Node::UInt64(hash));
        let mut root = Dict::new();
        root.set("Actors", Node::Array(vec![Node::Dict(actor)]));
        Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().unwrap()
    }

    /// A field with a door in the child's, a gate's module (a door and an area) and one that runs it with a lamp.
    fn game() -> Files {
        Files(BTreeMap::from([
            (CHILD.to_owned(), map(THERE)),
            (ADULT.to_owned(), map(1)),
            ("Banc/Field/Field_Child_Dynamic.bcett.byml.zs".to_owned(), map(2)),
            ("Banc/Field/Field_Adult_Dynamic.bcett.byml.zs".to_owned(), map(3)),
            ("Logic/Gate_00aa.logic.module.ainb".to_owned(), logic(&["Door_1111", "Area_2222", "Door_1111"])),
            ("Logic/Yard_00bb.logic.module.ainb".to_owned(), logic(&["Lamp_3333", "Gate_00aa_44cc"])),
            ("Logic/Glow_00cc.logic.module.ainb".to_owned(), logic(&["Lamp_3333"])),
        ]))
    }

    fn content(defs: &[(&str, &str)]) -> Result<Content, String> {
        let mut c = Content::new("a/b", "");
        for (call, def) in defs {
            c.declare(call, def.as_bytes()).map_err(|e| e.to_string())?;
        }
        Ok(c)
    }

    /// The patches the stage writes for these, in the order they are applied.
    fn made(defs: &[(&str, &str)], files: Option<&Files>) -> Result<Vec<(String, String)>, String> {
        let g = Game { files: files.map(|f| f as &dyn GameFiles), ..Game::default() };
        let out = content(defs)?.outputs(&g).map_err(|e| e.to_string())?;
        let text = |f: crate::plan::outputs::Output| match f.file {
            OutputFile::Bytes(b) => (f.path, String::from_utf8(b.to_vec()).unwrap()),
            other => panic!("{}: {other:?}", f.path),
        };
        Ok(out.into_iter().filter(|f| f.path.starts_with("patches/")).map(text).collect())
    }

    /// A map file after the patches for it, each of which must apply whole.
    fn patched(patches: &[(String, String)], file: &str) -> Node {
        let mut doc = Document::read(&map(THERE)).unwrap();
        for (path, text) in patches.iter().filter(|(_, t)| t.contains(file)) {
            let patch = Patch::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{path}: {e}: {text}"));
            let done = apply(&mut doc, &[PatchUse { patch: &patch, layer: 0 }]);
            assert!(done.failures.is_empty(), "{path}: {:?}", done.failures);
        }
        doc.root.unwrap()
    }

    fn list<'n>(n: &'n Node, key: &str) -> &'n [Node] {
        n.get(key).and_then(Node::as_array).map(Vec::as_slice).unwrap_or_default()
    }

    fn hash(n: &Node, key: &str) -> u64 {
        match n.get(key) {
            Some(Node::UInt64(h)) => *h,
            other => panic!("{key} is a uint64: {other:?}"),
        }
    }

    fn text<'n>(n: &'n Node, key: &str) -> &'n str {
        n.get(key).and_then(Node::text).unwrap_or_default()
    }

    fn placement(id: &str, more: &str) -> String {
        format!(
            r#"{{"id": "{id}", "map": "Field", "actor": "Obj_{id}", "position": [1, 2, 3], "layer": "static"{more}}}"#
        )
    }

    /// The id place() returns for one.
    fn id_of(def: &str) -> String {
        content(&[("place", def)]).unwrap().decls[0].name.clone()
    }

    #[test]
    fn a_module_inside_another_has_a_line_of_its_own() {
        let area = placement("Area", r#", "age": "child""#);
        let lamp = placement(
            "Lamp",
            &format!(
                r#", "age": "child", "logic": {{"module": "Yard_00bb", "as": "Lamp_3333",
                   "parts": {{"_44cc/Door_1111": "0x00a1b2c3d4e5f607", "_44cc/Area_2222": "{}"}}}}"#,
                id_of(&area)
            ),
        );
        let made = made(&[("place", &area), ("place", &lamp)], Some(&game())).unwrap();
        let map = patched(&made, CHILD);
        let g = &list(&map, "AiGroups")[0];
        let refs = list(g, "References");
        let paths: Vec<_> = refs.iter().map(|r| (text(r, "Id"), text(r, "Path"))).collect();
        assert_eq!(
            paths,
            [
                ("Lamp_3333", "Lamp_3333"),
                ("Door_1111", "_44cc/Door_1111"),
                ("Area_2222", "_44cc/Area_2222"),
                ("AiGroup", "_44cc/AiGroup")
            ]
        );
        assert_eq!(hash(&refs[1], "Reference"), THERE, "a placement of the game's, by its id");
        assert_eq!(text(&refs[3], "InstanceName"), "Gate_00aa_44cc");
        assert_eq!(text(&refs[3], "Logic"), "Logic/Module/Gate/Gate_00aa.logic.module.ain");
        assert_ne!(hash(&refs[3], "Reference"), hash(g, "Hash"));
    }

    #[test]
    fn a_module_of_one_part_needs_no_others() {
        let lamp = placement("Lamp", r#", "logic": {"module": "Glow_00cc", "as": "Lamp_3333"}"#);
        let made = made(&[("place", &lamp)], Some(&game())).unwrap();
        for file in [CHILD, ADULT] {
            let map = patched(&made, file);
            let lamp = list(&map, "Actors").iter().find(|p| text(p, "Gyaml") == "Obj_Lamp").unwrap();
            let refs = list(&list(&map, "AiGroups")[0], "References");
            assert_eq!(refs.len(), 1);
            assert_eq!(hash(&refs[0], "Reference"), hash(lamp, "Hash"));
        }
    }

    #[test]
    fn a_module_is_checked_against_the_players_game() {
        let game = game();
        let door = |module: &str, parts: &str, age: &str| {
            let logic = format!(
                r#", "age": "{age}", "logic": {{"module": "{module}", "as": "Door_1111", "parts": {{{parts}}}}}"#
            );
            made(&[("place", &placement("Door", &logic))], Some(&game))
        };
        let area = r#""Area_2222": "0x00a1b2c3d4e5f607""#;
        assert!(door("Gate_00aa", area, "child").is_ok());
        let e = door("Gate_00ab", area, "child").unwrap_err();
        assert!(e.contains("the placement Door: its logic: the game has no logic module Gate_00ab"), "{e}");
        let e = door("Gate_00aa", &area.replace("2222", "9999"), "child").unwrap_err();
        assert!(e.contains("Gate_00aa has no part \"Area_9999\": it has Door_1111, Area_2222"), "{e}");
        let e = door("Gate_00aa", "", "child").unwrap_err();
        assert!(e.contains("Gate_00aa has parts with no placement: Area_2222"), "{e}");
        for age in ["adult", "both"] {
            let e = door("Gate_00aa", area, age).unwrap_err();
            assert!(e.contains(&format!("{ADULT} has no placement 0x00a1b2c3d4e5f607")), "{e}");
        }
        // (with no game to read, the fake game's: taken as given)
        let lone = placement("Door", r#", "logic": {"module": "Gate_00ab", "as": "Door_1111"}"#);
        assert!(made(&[("place", &lone)], None).is_ok());
        // (and a module that runs itself)
        let mut game = self::game();
        game.0.insert("Logic/Gate_00aa.logic.module.ainb".to_owned(), logic(&["Gate_00aa_1234"]));
        let lone = placement("Door", r#", "logic": {"module": "Gate_00aa", "as": "Door_1111"}"#);
        let e = made(&[("place", &lone)], Some(&game)).unwrap_err();
        assert!(e.contains("modules inside modules past 8"), "{e}");
    }

    #[test]
    fn a_placement_is_linked_to_others() {
        let sign = placement("Sign", "");
        let s = id_of(&sign);
        let ask = placement(
            "Ask",
            &format!(
                r#", "links": ["{s}", {{"to": "{s}", "name": "ForSale"}}, {{"to": "{s}", "name": "Asked", "kind": "AskLink"}}]"#
            ),
        );
        let made = made(&[("place", &sign), ("place", &ask)], Some(&game())).unwrap();
        for file in [CHILD, ADULT] {
            let map = patched(&made, file);
            let actor = |n: &str| list(&map, "Actors").iter().find(|p| text(p, "Gyaml") == n).unwrap();
            let links = list(actor("Obj_Ask"), "Links");
            let words: Vec<_> = links.iter().map(|l| (text(l, "Name"), text(l, "Gyaml"))).collect();
            assert_eq!(words, [("Reference", "Reference"), ("ForSale", "Reference"), ("Asked", "AskLink")]);
            for l in links {
                assert_eq!(hash(l, "Dst"), hash(actor("Obj_Sign"), "Hash"));
                assert_eq!(hash(l, "Src"), hash(actor("Obj_Ask"), "Hash"));
            }
            assert!(list(actor("Obj_Sign"), "Links").is_empty());
        }
    }

    #[test]
    fn what_no_placement_is_linked_to_is_refused() {
        let ask = |links: &str| placement("Ask", &format!(r#", "age": "child", "links": {links}"#));
        let game = game();
        let why = |links: &str| made(&[("place", &ask(links))], Some(&game)).unwrap_err();
        assert!(made(&[("place", &ask(r#"["00a1b2c3d4e5f607"]"#))], Some(&game)).is_ok());
        let e = why(r#"["00a1b2c3d4e5f608"]"#);
        assert!(e.contains("the placement Ask: its links: ") && e.contains("has no placement 00a1b2c3d4e5f608"), "{e}");
        assert!(why("3").contains("\"links\" is a list"));
        assert!(why("[3]").contains("is a placement: place()'s result"));
        assert!(why(r#"[{"to": "00a1b2c3d4e5f607", "name": "a b"}]"#).contains("\"name\" is a word"));
        assert!(why(r#"[{"of": "00a1b2c3d4e5f607"}]"#).contains("of"));
        let many = vec!["\"00a1b2c3d4e5f607\""; 65].join(", ");
        assert!(why(&format!("[{many}]")).contains("1 to 64"));
    }
}
