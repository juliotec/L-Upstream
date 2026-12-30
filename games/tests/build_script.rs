//! The build script's reading of the packages (`build.rs`).

#[path = "../build.rs"]
#[allow(dead_code, reason = "its main runs at the build")]
mod build_script;

use build_script::{is_default, mods_of};
use std::path::Path;

#[test]
fn the_default_flag_is_read_as_toml() {
    for text in ["default = true", "default=true", "default = true # used by the tools", "id = \"x\"\ndefault\t=  true"]
    {
        assert!(is_default(text).unwrap(), "{text}");
    }
    for text in
        ["", "default = false", "# default = true", "[own]\ndefault = true", "name = \"\"\"\ndefault = true\n\"\"\""]
    {
        assert!(!is_default(text).unwrap(), "{text}");
    }
    assert!(is_default("default = ").is_err());
}

#[test]
fn a_package_without_mods_has_none_and_mods_that_cannot_be_read_stop_the_build() {
    let package = Path::new(env!("CARGO_TARGET_TMPDIR")).join("package");
    let _ = std::fs::remove_dir_all(&package);
    std::fs::create_dir_all(&package).unwrap();
    assert_eq!(mods_of(&package), Vec::<String>::new());

    let mods = package.join("mods");
    for name in ["b", "a", "empty"] {
        std::fs::create_dir_all(mods.join(name)).unwrap();
    }
    for name in ["b", "a"] {
        std::fs::write(mods.join(name).join("mod.toml"), "").unwrap();
    }
    std::fs::write(mods.join("README.md"), "").unwrap();
    assert_eq!(mods_of(&package), ["system/a", "system/b"]);

    std::fs::remove_dir_all(&mods).unwrap();
    std::fs::write(&mods, "a file, which cannot be read as a folder").unwrap();
    let why = std::panic::catch_unwind(|| mods_of(&package)).unwrap_err();
    let why = why.downcast_ref::<String>().unwrap();
    assert!(why.contains(&mods.display().to_string()), "it names the path: {why}");
}
