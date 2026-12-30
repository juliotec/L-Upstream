//! Makes the modules of the games' own button prompts, `$OUT_DIR/packages.rs`: one for each
//! `games/<id>/prompts/src/lib.rs`, by the folder's name (`_` for `-`), and the list of their `PROMPTS`.

use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let games = here.join("../../../games").canonicalize().expect("games/ is there");
    println!("cargo::rerun-if-changed={}", games.display());
    let mut ids: Vec<String> = std::fs::read_dir(&games)
        .unwrap_or_else(|e| panic!("{}: {e}", games.display()))
        .filter_map(Result::ok)
        .filter(|e| e.path().join("prompts/src/lib.rs").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    let (mut modules, mut rows) = (String::new(), String::new());
    for id in &ids {
        let name = id.replace('-', "_");
        let file = games.join(id).join("prompts/src/lib.rs");
        modules += &format!("#[path = {:?}]\npub mod {name};\n", file.display().to_string());
        rows += &format!("    ({id:?}, &{name}::PROMPTS),\n");
    }
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let list = "/// Each game's button prompts, by its package's id.\npub const GAMES: &[(&str, &Prompts)]";
    std::fs::write(Path::new(&out).join("packages.rs"), format!("{modules}\n{list} = &[\n{rows}];\n"))
        .expect("packages.rs is written");
}
