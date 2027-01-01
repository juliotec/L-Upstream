//! A map's definition for editors (`map.schema.json`, [`content::plan::whole::SCHEMA`]) says what Longshot's own reader
//! takes: the same keys, the same words, and the examples' maps.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use content::plan::settings::{BASES, SETTINGS, Takes};
use content::plan::{Content, whole};
use serde_json::{Value as J, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn schema() -> J {
    serde_json::from_str(whole::SCHEMA).expect("JSON")
}

/// A checker of one of the definition's objects, or of a whole map's file (`None`).
fn checker(of: Option<&str>) -> jsonschema::Validator {
    let mut s = schema();
    if let Some(name) = of {
        s = json!({"$schema": s["$schema"], "$defs": s["$defs"], "$ref": format!("#/$defs/{name}")});
    }
    jsonschema::draft202012::new(&s).expect("the definition compiles")
}

/// A mod's content with what the entries below name.
fn content() -> (Content, String) {
    let mut c = Content::new("a/b", "");
    let map = c.declare("map", br#"{"id": "Cave"}"#).expect("a map");
    c.declare(
        "entrance",
        format!(r#"{{"id": "Mouth", "map": "{map}", "age": "none", "position": [0, 0, 0]}}"#).as_bytes(),
    )
    .expect("an entrance");
    (c, map)
}

/// What the reader says of `d`, an object of the definition's `name`: `Ok`, or why it is refused.
fn read(name: &str, d: &J) -> Result<(), String> {
    let (mut c, map) = content();
    let in_map = |d: &J| {
        let mut d = d.clone();
        d["map"] = json!(map);
        d["age"] = json!("none");
        d
    };
    let place = |key: &str, v: J| in_map(&json!({"id": "A", "actor": "Obj_A", "position": [0, 0, 0], key: v}));
    let (kind, d) = match name {
        "Map" => ("map", d.clone()),
        "Collision" => ("map", json!({"id": "A", "collision": d})),
        "Water" => ("map", json!({"id": "A", "collision": {"model": "a.glb", "water": [d]}})),
        "Model" => {
            let mut d = d.clone();
            // (the actor that wears it is its own declaration's)
            d.as_object_mut().expect("an object").remove("actor");
            ("model", d)
        }
        "SkinTexture" => ("model", json!({"id": "A", "gltf": "a.glb", "from": "Obj_A", "skin": {"T": d}})),
        "When" => ("place", place("when", d.clone())),
        "PlaceLink" => ("place", place("links", json!([d]))),
        "Logic" => {
            let mut p = place("logic", d.clone());
            p["layer"] = json!("static");
            ("place", p)
        }
        "Adventure" => ("adventure", d.clone()),
        "Entrance" => ("entrance", in_map(d)),
        "Exit" => ("exit", in_map(d)),
        "Place" => ("place", in_map(d)),
        "Light" => ("light", in_map(d)),
        "Plants" => ("plants", in_map(d)),
        "Grotto" => ("grotto", in_map(d)),
        other => panic!("{other}: the definition has an object this test does not read"),
    };
    c.declare(kind, d.to_string().as_bytes()).map(|_| ()).map_err(|e| e.to_string())
}

/// The least an object of the definition's may say, which both take.
fn least(name: &str) -> J {
    match name {
        "Map" => json!({"id": "A"}),
        "Collision" => json!({"model": "a.glb"}),
        "Water" => json!({"top": [0, 0, 0], "size": [1, 1, 1]}),
        "Model" => json!({"id": "A", "gltf": "a.glb", "from": "Obj_A"}),
        "SkinTexture" => json!({"file": "a.png"}),
        "When" => json!({"flag": "SomeFlag"}),
        "PlaceLink" => json!({"to": "0x0123456789abcdef"}),
        "Logic" => json!({"module": "SomeDoorSet_de9c", "as": "Door_2733"}),
        "Adventure" => json!({"id": "A", "start": format!("{}_Mouth", word())}),
        "Entrance" | "Light" => json!({"id": "A", "position": [0, 0, 0]}),
        "Exit" => json!({"id": "A", "center": [0, 0, 0], "size": [1, 1, 1], "to": ":Mouth"}),
        "Place" => json!({"id": "A", "actor": "Obj_A", "position": [0, 0, 0]}),
        "Plants" => json!({"id": "A", "kind": "turf", "plant": 0, "points": [[0, 0, 0]]}),
        "Grotto" => json!({"id": "A", "hole": [0, 0, 0], "floor": -20}),
        other => panic!("{other}"),
    }
}

/// The word a mod's names begin with.
fn word() -> String {
    content().1.trim_end_matches("_Cave").to_owned()
}

/// Every object the definition names, with its keys' own definitions.
fn objects(v: &J, out: &mut Vec<(String, J)>) {
    if let (Some(title), Some(p)) = (v["title"].as_str(), v.get("properties")) {
        out.push((title.to_owned(), p.clone()));
    }
    match v {
        J::Object(o) => o.values().for_each(|v| objects(v, out)),
        J::Array(a) => a.iter().for_each(|v| objects(v, out)),
        _ => {}
    }
}

fn all() -> Vec<(String, J)> {
    let mut out = Vec::new();
    objects(&schema(), &mut out);
    assert_eq!(out.iter().map(|(n, _)| n).collect::<BTreeSet<_>>().len(), out.len(), "a name is one object's");
    out
}

#[test]
fn the_definition_is_one_an_editor_reads() {
    let whole = schema();
    jsonschema::draft202012::meta::validate(&whole).expect("a valid draft 2020-12 schema");
    for (name, keys) in all() {
        for (key, v) in keys.as_object().expect("keys") {
            let of = v["$ref"].as_str().and_then(|r| r.strip_prefix("#/$defs/"));
            let said = v.get("description").or_else(|| whole["$defs"][of?].get("description"));
            assert!(said.and_then(J::as_str).is_some_and(|s| !s.is_empty()), "{name}'s {key} says nothing of itself");
        }
    }
}

#[test]
fn its_keys_are_the_readers() {
    for (name, keys) in all() {
        let mut ours: BTreeSet<String> = keys.as_object().expect("keys").keys().cloned().collect();
        let mut d = least(&name);
        d["zz"] = json!(1);
        let said = read(&name, &d).expect_err(&name);
        if name == "SkinTexture" {
            // (one check of every model's pictures, which says the key alone)
            assert!(said.contains("does not take") && ours.len() == 2, "{said}");
            continue;
        }
        let (_, list) = said.split_once("not one of ").unwrap_or_else(|| panic!("{name}: {said}"));
        let theirs: BTreeSet<String> =
            list.split([',', ' ', ')', '(']).filter(|w| !w.is_empty()).map(str::to_owned).collect();
        match &*name {
            // (what its tools keep in the file, and the adventure, are read apart)
            "Map" => ["$schema", "made", "adventure"].iter().for_each(|k| assert!(ours.remove(*k), "{k}")),
            "Model" => assert!(ours.remove("actor")),
            _ => {}
        }
        assert_eq!(ours, theirs, "{name}: {said}");
    }
}

/// The API's schema names the same keys: each call's in its parameter's line, and its type's.
#[test]
fn the_calls_take_its_keys() {
    let api = std::fs::read_to_string(root().join("game/modapi/schema/content.toml")).expect("the API's schema");
    let between = |from: &str, to: &str| {
        let (_, rest) = api.split_once(from).unwrap_or_else(|| panic!("no {from}"));
        rest.split_once(to).unwrap_or_else(|| panic!("{from} has no end")).0
    };
    let objects = all();
    let keys = |name: &str| objects.iter().find(|(n, _)| n == name).and_then(|(_, k)| k.as_object()).expect(name);
    for (name, call) in [
        ("Map", "map"),
        ("Entrance", "entrance"),
        ("Exit", "exit"),
        ("Place", "placement"),
        ("Light", "light"),
        ("Plants", "plants"),
        ("Grotto", "grotto"),
        ("Adventure", "adventure"),
    ] {
        // (what the tools keep in the file is no call's)
        let own = keys(name)
            .iter()
            .filter(|(k, _)| !(name == "Map" && ["$schema", "made", "adventure"].contains(&k.as_str())));
        let (lists, plain): (Vec<_>, Vec<_>) = own.partition(|(_, v)| name == "Map" && v["type"] == "array");
        let words = |it: Vec<(&String, &J)>| it.into_iter().map(|(k, _)| k.clone()).collect::<BTreeSet<String>>();
        let (lists, plain) = (words(lists), words(plain));
        let word = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_owned();
        let line: BTreeSet<String> = between(&format!("The {call}: `{{"), "}`").split(',').map(word).collect();
        assert_eq!(line, plain, "the line of {call}()");
        let body = between(&format!("export type Content{name} = {{\n"), "\n};");
        let typed: BTreeSet<String> = body
            .lines()
            .filter_map(|l| l.strip_prefix("  readonly ")?.split([':', '?']).next().map(str::to_owned))
            .collect();
        assert_eq!(typed, plain.union(&lists).cloned().collect(), "the type of {call}()");
    }
}

#[test]
fn its_words_are_the_readers() {
    for (name, keys) in all().into_iter().filter(|(n, _)| n != "Map") {
        let checks = (name != "SkinTexture" && name != "PlaceLink").then(|| checker(Some(&name)));
        let ok = |d: &J| checks.as_ref().is_none_or(|c| c.is_valid(d));
        let least = least(&name);
        assert!(ok(&least), "{name}");
        read(&name, &least).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (key, v) in keys.as_object().expect("keys") {
            // (the age of an entry is for a map of the game's: `read` has them all in one of the mod's)
            let words = v["enum"].as_array().filter(|_| key != "age");
            for w in words.into_iter().flatten() {
                let mut d = least.clone();
                d[key] = w.clone();
                assert!(ok(&d), "{name}'s {key} {w}");
                read(&name, &d).unwrap_or_else(|e| panic!("{name}'s {key} {w}: {e}"));
            }
            if let Some(words) = words {
                let mut d = least.clone();
                d[key] = json!("zz");
                let said = read(&name, &d).expect_err("a word of no list");
                assert!(!ok(&d) || checks.is_none(), "{name}'s {key}");
                for w in words.iter().filter_map(J::as_str) {
                    assert!(said.contains(w), "{name}'s {key}: {w} is not among what is said: {said}");
                }
            }
            if let Some(default) = v.get("default") {
                let mut d = least.clone();
                d[key] = default.clone();
                assert!(ok(&d), "{name}'s {key}: its default");
                read(&name, &d).unwrap_or_else(|e| panic!("{name}'s {key}, its default: {e}"));
            }
        }
    }
}

#[test]
fn its_settings_are_the_readers() {
    let keys = &schema()["properties"];
    let like: Vec<&str> =
        keys["like"]["anyOf"][0]["enum"].as_array().expect("words").iter().filter_map(J::as_str).collect();
    assert_eq!(like, BASES.map(|(b, _)| b));
    let said = keys["like"]["description"].as_str().expect("a sentence");
    for (base, about) in BASES {
        assert!(said.contains(&format!("{base}: {about}")), "{base}");
    }
    for s in &SETTINGS {
        let v = &keys[s.key];
        assert!(v["description"].as_str().is_some_and(|d| d.starts_with(s.about)), "{}", s.key);
        match s.takes {
            Takes::Words(w) => assert_eq!(v["enum"], json!(w), "{}", s.key),
            Takes::GameMap => assert_eq!(v["$ref"], "#/$defs/GameMap", "{}", s.key),
        }
    }
}

#[test]
fn its_examples_and_the_guides_maps_pass() {
    let whole = checker(None);
    let why = |c: &jsonschema::Validator, v: &J| {
        c.iter_errors(v).map(|e| format!("{e} at {}", e.instance_path)).collect::<Vec<_>>().join("; ")
    };
    for (name, v) in schema()["$defs"].as_object().expect("objects") {
        for example in v["examples"].as_array().into_iter().flatten() {
            assert_eq!(why(&checker(Some(name)), example), "", "{name}'s example {example}");
        }
    }
    let examples = root().join("docs/modding/examples");
    let mut seen = 0;
    for example in std::fs::read_dir(&examples).expect("the examples").flatten() {
        for file in std::fs::read_dir(example.path().join("maps")).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let text = std::fs::read(&path).expect("read");
            let Some(map) = whole::MapFile::read("maps/a.json", &text) else { continue };
            map.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let v: J = serde_json::from_slice(&text).expect("JSON");
            assert_eq!(why(&whole, &v), "", "{}", path.display());
            assert_eq!(v["$schema"], whole::SCHEMA_URL, "{}", path.display());
            seen += 1;
        }
    }
    assert!(seen > 0, "no map among the examples");
}
