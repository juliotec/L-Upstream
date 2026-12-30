//! Makes the modules of the games' own code, `$OUT_DIR/packages.rs`: one for each `games/<id>/src/lib.rs`, by the folder's
//! name (`_` for `-`), and the list of their `CODE`.

use std::path::{Path, PathBuf};

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let games = dir.join("../../../games").canonicalize().expect("games/ is there");
    println!("cargo::rerun-if-changed={}", games.display());
    let mut ids: Vec<String> = std::fs::read_dir(&games)
        .unwrap_or_else(|e| panic!("{}: {e}", games.display()))
        .filter_map(Result::ok)
        .filter(|e| e.path().join("game.toml").is_file() && e.path().join("src/lib.rs").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    let (mut modules, mut rows) = (String::new(), String::new());
    for id in &ids {
        let name = id.replace('-', "_");
        let file = games.join(id).join("src/lib.rs");
        modules += &format!("#[path = {:?}]\npub mod {name};\n", file.display().to_string());
        rows += &format!("    ({id:?}, &{name}::CODE),\n");
    }
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let text = format!(
        "{modules}\n/// Each game's code, by its package's id.\npub const GAMES: &[(&str, &GameCode)] = &[\n{rows}];\n"
    );
    std::fs::write(Path::new(&out).join("packages.rs"), text).expect("packages.rs is written");
}
