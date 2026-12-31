//! `src/ffi.rs` is `gpu/vk/game_renderer.h` and `game_lists.h`: the same structs with the same fields in the same order, and the same numbers.

use std::collections::BTreeMap;

/// A text without its comments.
fn code(text: &str, line: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("/*") {
        out += &rest[..at];
        rest = rest[at..].split_once("*/").map_or("", |(_, after)| after);
    }
    out += rest;
    out.lines().map(|l| l.split(line).next().unwrap_or("").to_owned() + "\n").collect()
}

/// The word an end of a declaration names: `int32_t (*setting)(...)`, `float x[3]`, `LsBuffer buffer`.
fn c_name(field: &str) -> &str {
    let field = field.split_once("(*").map_or(field, |(_, f)| f.split(')').next().unwrap_or(f));
    field.split('[').next().unwrap_or(field).trim().rsplit([' ', '*']).next().unwrap_or(field)
}

fn c_structs(text: &str) -> BTreeMap<String, Vec<String>> {
    text.split("typedef struct ")
        .skip(1)
        .filter_map(|s| {
            let (name, body) = s.split_once('{')?;
            let body = body.split_once(&format!("}} {};", name.trim()))?.0;
            // (a comma between two names of one type, outside a function's own list)
            let names = body
                .split(';')
                .filter(|f| !f.trim().is_empty())
                .flat_map(|f| if f.contains("(*") { vec![c_name(f)] } else { f.split(',').map(c_name).collect() });
            Some((name.trim().to_owned(), names.map(str::to_owned).collect()))
        })
        .collect()
}

fn rust_structs(text: &str) -> BTreeMap<String, Vec<String>> {
    text.split("pub struct ")
        .skip(1)
        .map(|s| {
            let (name, body) = s.split_once(" {").expect("a struct's body");
            let body = body.split_once("\n}").expect("its end").0;
            let names = body.lines().filter_map(|l| l.trim().strip_prefix("pub ")?.split(':').next());
            (name.to_owned(), names.map(str::to_owned).collect())
        })
        .collect()
}

#[test]
fn the_structs_are_the_headers() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let text = |f| std::fs::read_to_string(format!("{root}/gpu/vk/{f}")).unwrap();
    let c = code(&(text("game_renderer.h") + &text("game_lists.h")), "//");
    let rust = code(include_str!("../src/ffi.rs"), "//");
    let (in_c, mut in_rust) = (c_structs(&c), rust_structs(&rust));
    assert_eq!(in_rust.remove("LsWork"), Some(Vec::new()), "never looked into");
    assert!(in_c.len() >= 13, "{in_c:?}");
    assert_eq!(in_c, in_rust);
    for (name, value) in rust.lines().filter_map(|l| l.strip_prefix("pub const ")?.split_once(" = ")) {
        let (name, value) = (name.split(':').next().unwrap(), value.trim_end_matches(';'));
        let there = [format!("{name} = {value}"), format!("#define {name} {value}")];
        assert!(there.iter().any(|t| c.contains(t.as_str())), "{name} is not {value} in the header");
    }
}
