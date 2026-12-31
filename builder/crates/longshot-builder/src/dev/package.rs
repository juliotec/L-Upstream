//! `longshot-builder dev package <games/id> [--image <dir>]`: a game's package checked before a build is: its `game.toml`'s
//! values, its switches, its `texts.toml`, and its `sites.toml` as the lift reads it, a line each with what to do about it. With the image
//! of the game (`dev image`'s, a build's), also that the package is made for it and that its sites are where it says.
//! Exits 1 when something is wrong.
//!
//! It reads the folder, never the packages this program was built with, so a package that cannot be read is said.

use build_core::game_env::switches;
use games::Game;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: longshot-builder dev package <games/id> [--image <dir>]";

/// Runs the command on its arguments (after `package`).
pub fn run(args: &[String]) -> ExitCode {
    let (folder, image) = match args {
        [folder] => (folder, None),
        [folder, flag, image] if flag == "--image" => (folder, Some(Path::new(image))),
        _ => {
            crate::output::error(format_args!("{USAGE}"));
            return ExitCode::from(2);
        }
    };
    let problems = problems(Path::new(folder), image);
    for p in &problems {
        crate::output::error(format_args!("{folder}: {p}"));
    }
    if !problems.is_empty() {
        return ExitCode::FAILURE;
    }
    crate::output::stdout(format_args!("{folder}: nothing wrong found"));
    ExitCode::SUCCESS
}

/// What is wrong with the package in `folder`, for the game in the folder `image` when one is given.
fn problems(folder: &Path, image: Option<&Path>) -> Vec<String> {
    let game = match std::fs::read_to_string(folder.join("game.toml")) {
        Ok(text) => match toml::from_str::<Game>(&text) {
            Ok(game) => game,
            Err(e) => return vec![format!("game.toml: {e}")],
        },
        Err(e) => return vec![format!("game.toml: {e}: a package is a folder with one (docs/dev/porting-a-game.md)")],
    };
    let mut out = values(&game, &folder.file_name().unwrap_or_default().to_string_lossy());
    out.extend(strangers(&game, &tables(folder).join("mods")));
    if let Err(e) = build_assets::texts::strings(folder) {
        out.push(e.to_string());
    }
    let sites = match its_sites(&game, folder) {
        Ok(sites) => sites,
        Err(e) => {
            out.push(e);
            return out;
        }
    };
    out.extend(read(&game, folder, &sites));
    if let Some(image) = image.filter(|_| out.is_empty()) {
        out.extend(in_image(&game, folder, image, !sites.is_empty()));
    }
    out
}

/// `game.toml`'s values, for a package in a folder named `name`.
fn values(game: &Game, name: &str) -> Vec<String> {
    let hex = |s: &str| s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    let mut out = Vec::new();
    // (the id is the name of a module of the game's Rust too)
    if !sites::is_name(&game.id) || game.id.contains('.') || game.id != name {
        out.push(format!(
            "id is {:?}: it is the folder's name ({name:?}), lower-case letters and digits, a letter first",
            game.id
        ));
    }
    const LOG: &str = "a build's log says it, on its line `the game: ...`";
    if game.title.len() != 16 || !hex(&game.title) {
        out.push(format!("title is {:?}: it is the game's program id, 16 lower-case hex digits ({LOG})", game.title));
    }
    if game.builds.is_empty() {
        out.push(format!("builds is empty: it needs the build id of each version the package is made for ({LOG})"));
    }
    for b in game.builds.iter().filter(|b| !matches!(b.len(), 32 | 40) || !hex(b)) {
        out.push(format!("builds has {b:?}: a build id is 32 or 40 lower-case hex digits ({LOG})"));
    }
    if (game.versions.len(), game.updates.len()) != (game.builds.len(), game.builds.len()) {
        out.push(format!(
            "versions has {} and updates {}, for {} in builds: one of each for a build, which a player with another one is told",
            game.versions.len(),
            game.updates.len(),
            game.builds.len()
        ));
    }
    if game.needs.iter().any(|n| n.names().is_empty()) {
        out.push("a [[needs]] names no file and no folder: no RomFS has it".into());
    }
    for (switch, value) in &game.switches {
        if let Some(stranger) = switches::stranger(switch) {
            out.push(format!("[switches]: {stranger} (docs/dev/reference/switches.md)"));
        } else if switches::find(switch).is_some_and(|row| !switches::parses(row.ty, value)) {
            out.push(format!("[switches]: {switch} is {value:?}, and takes a number"));
        }
    }
    out
}

/// The settings it names that no mod in `mods`, every game's, has. None said of a folder that is not in a checkout.
fn strangers(game: &Game, mods: &Path) -> Vec<String> {
    let there = |id: &str, key: &str| {
        let text = std::fs::read_to_string(mods.join(id.strip_prefix("system/")?).join("mod.toml")).ok()?;
        let settings = text.parse::<toml::Table>().ok()?;
        settings.get("settings")?.as_array()?.iter().any(|r| r["id"].as_str() == Some(key)).then_some(())
    };
    if !mods.is_dir() {
        return Vec::new();
    }
    let named = [("[own]", game.own.settings.iter().collect::<Vec<_>>()), ("[names]", game.names.keys().collect())];
    let named = named.into_iter().flat_map(|(place, l)| l.into_iter().map(move |s| (place, s)));
    named
        .filter(|(_, s)| s.split_once(':').and_then(|(id, key)| there(id, key)).is_none())
        .map(|(place, s)| {
            format!("{place} has {s:?}: no setting of game/mods is that (system/<mod>:<setting's id>, as system/controls:bind_a)")
        })
        .collect()
}

/// The tables of the checkout the package is in.
fn tables(folder: &Path) -> PathBuf {
    folder.join("../../game")
}

/// The definitions of its `sites.toml`.
fn its_sites(game: &Game, folder: &Path) -> Result<Vec<toml::Table>, String> {
    let owner = format!("{}{}", sites::PACKAGE, game.id);
    let all = sites::Tables::new(tables(folder)).owned_definitions().map_err(|e| e.to_string())?;
    Ok(all.into_iter().filter(|(o, _)| *o == owner).map(|(_, row)| row).collect())
}

/// Its sites, read for each build as the lift reads them.
fn read(game: &Game, folder: &Path, mine: &[toml::Table]) -> Vec<String> {
    let tables = sites::Tables::new(tables(folder));
    let mut out = Vec::new();
    for build in game.builds.iter().filter(|_| !mine.is_empty()) {
        match tables.host().and_then(|host| sites::load(&tables, build, host.as_ref())) {
            Ok(Some(_)) => {}
            Ok(None) => {
                out.push(format!("sites.toml: no site has a place in build {build} (builds.<its first 8 digits>)"))
            }
            Err(e) => out.push(e.to_string()),
        }
    }
    out
}

/// The package against the game itself: its build and, when it `has_sites`, where they are.
fn in_image(game: &Game, folder: &Path, image: &Path, has_sites: bool) -> Vec<String> {
    let build = match image::Image::load(image) {
        Ok(i) => i.module("main").map(|m| m.build_id.clone()).unwrap_or_default(),
        Err(e) => return vec![e.to_string()],
    };
    if !game.builds.iter().any(|b| sites::names_build(&build, b)) {
        return vec![format!(
            "the image is of build {build}, which builds does not have: another version of the game?"
        )];
    }
    // (finding the image's functions takes seconds: only for sites)
    if !has_sites {
        return Vec::new();
    }
    super::sites_cmd::placed(image, &tables(folder)).err().into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    /// The template (docs/dev/game-template) copied to a package named `racer` in a checkout of its own, each of `fill`'s
    /// placeholders filled in.
    fn racer(test: &str, fill: &[(&str, &str)]) -> PathBuf {
        let checkout = re_index::testkit::scratch(test);
        let folder = checkout.join("games/racer");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::create_dir_all(checkout.join("game")).unwrap();
        for file in ["game.toml", "README.md", "sites.toml", "src/lib.rs"] {
            let mut text = std::fs::read_to_string(root().join("docs/dev/game-template").join(file)).unwrap();
            for (placeholder, value) in fill {
                text = text.replace(placeholder, value);
            }
            std::fs::write(folder.join(file), text).unwrap();
        }
        folder
    }

    const FILLED: [(&str, &str); 4] = [
        ("GAME_ID", "racer"),
        ("GAME_NAME", "A Racing Game"),
        ("TITLE_ID", "0100000000001000"),
        ("BUILD_ID", "00112233445566778899aabbccddeeff"),
    ];

    #[test]
    fn every_package_of_the_tree_is_right() {
        for g in games::games() {
            assert_eq!(problems(&root().join("games").join(&g.id), None), [""; 0], "{}", g.id);
        }
    }

    #[test]
    fn the_template_filled_in_is_a_package() {
        assert_eq!(problems(&racer("template-filled", &FILLED), None), [""; 0]);
    }

    /// A package that is its `game.toml` alone, in a folder with nothing else.
    #[test]
    fn a_game_toml_alone_is_a_package() {
        let folder = racer("template-alone", &FILLED);
        for file in ["README.md", "sites.toml", "src/lib.rs"] {
            std::fs::remove_file(folder.join(file)).unwrap();
        }
        std::fs::remove_dir(folder.join("src")).unwrap();
        assert_eq!(problems(&folder, None), [""; 0]);
        // its own names, a switch and a setting of its own, in a checkout with the mods they are of
        let mods = folder.join("../../game/mods/controls");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::copy(root().join("game/mods/controls/mod.toml"), mods.join("mod.toml")).unwrap();
        let text = std::fs::read_to_string(folder.join("game.toml")).unwrap();
        let more = "RX_VK_PREPARE_VARIANTS = \"1\"\n[own]\nsettings = [\"system/controls:mouse_sensitivity\"]\n\
                    [names]\n\"system/controls:bind_a\" = \"A: Accelerate\"\n";
        std::fs::write(folder.join("game.toml"), format!("{text}{more}")).unwrap();
        assert_eq!(problems(&folder, None), [""; 0]);
        let typed = more.replace("bind_a", "bind_q").replace("controls:mouse", "control:mouse");
        std::fs::write(folder.join("game.toml"), format!("{}{typed}", text.replace("updates = [0]", ""))).unwrap();
        let said = problems(&folder, None);
        for want in ["updates 0, for 1", "[names] has \"system/controls:bind_q\"", "[own] has \"system/control:"] {
            assert!(said.iter().any(|p| p.contains(want)), "{want}: {said:?}");
        }
        assert_eq!(said.len(), 3, "{said:?}");
    }

    #[test]
    fn a_placeholder_left_in_is_said() {
        let said = problems(&racer("template-as-it-is", &[]), None);
        for value in ["GAME_ID", "TITLE_ID", "BUILD_ID"] {
            assert!(said.iter().any(|p| p.contains(value)), "{value}: {said:?}");
        }
    }

    /// What is said of the filled-in template once `more` is written at the end of one of its files.
    fn said(test: &str, file: &str, more: &str) -> String {
        let folder = racer(test, &FILLED);
        let text = std::fs::read_to_string(folder.join(file)).unwrap();
        std::fs::write(folder.join(file), text + more).unwrap();
        problems(&folder, None).join("\n")
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (more, want) in [
            ("RX_VK_BATCH_INFLIGH = \"5000\"\n", "RX_VK_BATCH_INFLIGH is set, and is not a switch"),
            ("RX_VK_BATCH_INFLIGHT = \"long\"\n", "RX_VK_BATCH_INFLIGHT is \"long\", and takes a number"),
            ("[[needs]]\nfile = []\n", "names no file"),
            ("[feature]\n", "unknown field `feature`"),
        ] {
            let said = said("template-wrong", "game.toml", more);
            assert!(said.contains(want), "{more}: {said}");
        }
        let site =
            |build: &str| format!("[[site]]\nname = \"racer.fov\"\nbuilds.{build} = {{ fn = \"f_80001000\" }}\n{SITE}");
        const SITE: &str = "doc = \"The camera's field of view\"\nshape = \"data\"\nthread = \"worker\"\nargs = []\n\
                            signature = \"d280004a f2c0078a\"\n";
        assert_eq!(said("template-site", "sites.toml", &site("00112233")), "");
        assert!(
            said("template-site-elsewhere", "sites.toml", &site("ffffffff")).contains("no site has a place in build")
        );
        assert!(said("template-site-wrong", "sites.toml", "[[site]]\nname = \"fov\"\nwhere = 1\n").contains("where"));
    }

    /// The package of another build than the image's.
    #[test]
    fn another_version_s_image_is_said() {
        let folder = racer("template-image", &FILLED);
        let image = folder.join("../../image");
        re_index::testkit::write_image(&image);
        let said = problems(&folder, Some(&image));
        assert!(said.len() == 1 && said[0].contains("another version of the game"), "{said:?}");
        let mine =
            racer("template-image", &[FILLED[0], FILLED[1], FILLED[2], ("BUILD_ID", re_index::testkit::BUILD_ID)]);
        re_index::testkit::write_image(&image);
        assert_eq!(problems(&mine, Some(&image)), [""; 0]);
    }
}
