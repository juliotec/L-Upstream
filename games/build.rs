//! Makes the list of packages, `$OUT_DIR/packages.rs`: every folder here with a `game.toml`, the default one first, the
//! others by name, each with the system mods in its `mods/` and its `shaders.txt`. A game is added by its folder alone.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    println!("cargo::rerun-if-changed={dir}");
    let mut found: Vec<(bool, String)> = folders_with(Path::new(&dir), "game.toml")
        .into_iter()
        .map(|id| {
            let file = Path::new(&dir).join(&id).join("game.toml");
            let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            (!is_default(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display())), id)
        })
        .collect();
    found.sort();
    assert_eq!(
        found.iter().filter(|(other, _)| !other).count(),
        1,
        "games/: one package is the default, not {found:?}"
    );
    let rows: String = found
        .iter()
        .map(|(_, id)| {
            let mods = mods_of(&Path::new(&dir).join(id));
            let shaders = Path::new(&dir).join(id).join("shaders.txt");
            let shaders = if shaders.is_file() {
                std::fs::read_to_string(shaders).expect("shaders.txt is read")
            } else {
                String::new()
            };
            format!(
                "    ({id:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {:?})), &{mods:?}, {shaders:?}),\n",
                format!("/{id}/game.toml")
            )
        })
        .collect();
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    std::fs::write(
        Path::new(&out).join("packages.rs"),
        format!("/// Each package's folder, its file, the system mods in it and its shader programs.\nconst FILES: &[(&str, &str, &[&str], &str)] = &[\n{rows}];\n"),
    )
    .expect("packages.rs is written");
}

/// Whether a package's `game.toml` says `default = true`, in any way TOML has of writing it.
pub(crate) fn is_default(text: &str) -> Result<bool, toml::de::Error> {
    let file: toml::Table = text.parse()?;
    Ok(file.get("default").and_then(toml::Value::as_bool) == Some(true))
}

/// The ids of the system mods in a package, sorted; none when it has no `mods/`. Any other failure to read it stops the
/// build: a mod missing here would show in every game (`Game::takes_mod`).
pub(crate) fn mods_of(package: &Path) -> Vec<String> {
    let mods = package.join("mods");
    if !is_there(&mods) {
        return Vec::new();
    }
    let mut ids: Vec<String> =
        folders_with(&mods, "mod.toml").into_iter().map(|name| format!("system/{name}")).collect();
    ids.sort();
    ids
}

/// The names of the folders in `dir` that have the file `name`. Panics, naming the path, on what cannot be read.
fn folders_with(dir: &Path, name: &str) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let folders: Vec<PathBuf> =
        entries.map(|e| e.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path()).collect();
    let having = folders.iter().filter(|f| is_there(&f.join(name)));
    having.map(|f| f.file_name().expect("a folder's entry has a name").to_string_lossy().into_owned()).collect()
}

/// Whether there is something at `path`. Panics, naming it, when that cannot be told.
fn is_there(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(_) => true,
        // (the second: `path` is asked for in a file, as the README.md beside the packages)
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => false,
        Err(e) => panic!("{}: {e}", path.display()),
    }
}
