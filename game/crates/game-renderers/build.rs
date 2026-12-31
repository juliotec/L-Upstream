//! Makes the modules of the games' own rendering, `$OUT_DIR/packages.rs`: one for each `games/<id>/renderer/src/lib.rs`,
//! by the folder's name (`_` for `-`), and the list of their `RENDERER`. Their shaders, compiled by gen-shaders, are put in
//! `$OUT_DIR/spirv/<id>/` for `game_renderer::spirv!`, and the docs' example's for its test.

use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let root = here.join("../../..").canonicalize().expect("the tree is there");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    for path in [root.join("games"), here.join("example"), root.join("tools.lock"), root.join("gen/shaders/STAMP")] {
        println!("cargo::rerun-if-changed={}", path.display());
    }
    println!("cargo::rerun-if-env-changed=LONGSHOT_GLSLANG");
    println!("cargo::rerun-if-env-changed=LONGSHOT_REQUIRE_SHADERS");
    // (as api's build script: a game build is never made with a shader left out)
    let game = std::env::var("LONGSHOT_REQUIRE_SHADERS").is_ok_and(|v| v == "1")
        || schema::system_mods::game_profile(&out.to_string_lossy());
    let needed = gen_shaders::current_for_build(&root) || game;
    let shaders = |package: &Path, id: &str| {
        let to = out.join("spirv").join(id);
        std::fs::create_dir_all(&to).expect("OUT_DIR takes a folder");
        for file in names(&package.join("shaders")).iter().filter(|f| !f.ends_with(".glsl")) {
            let code = gen_shaders::game_shader(&root, id, file, needed).unwrap_or_else(|why| panic!("{why}"));
            std::fs::write(to.join(format!("{file}.spv")), code).expect("OUT_DIR takes a file");
        }
    };
    let (mut modules, mut rows) = (String::new(), String::new());
    for id in names(&root.join("games")) {
        let package = root.join("games").join(&id).join("renderer");
        let code = package.join("src/lib.rs");
        if code.is_file() {
            let name = id.replace('-', "_");
            modules += &format!("#[path = {:?}]\npub mod {name};\n", code.display().to_string());
            rows += &format!("    ({id:?}, &{name}::RENDERER),\n");
            shaders(&package, &id);
        }
    }
    shaders(&here.join("example"), "example");
    let list = "/// Each game's rendering, by its package's id.\npub const GAMES: &[(&str, &Package)]";
    std::fs::write(out.join("packages.rs"), format!("{modules}\n{list} = &[\n{rows}];\n"))
        .expect("OUT_DIR takes a file");
}

/// The names in a folder, sorted; none when it is not there.
fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}
