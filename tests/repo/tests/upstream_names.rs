//! No file of the tree brings back the names the renderer, the UI and the host had in mkw-recomp, the project they came
//! from (gpu/PROVENANCE.md, "Names"): they named another game. They are spelled in pieces here, so this file does not
//! hold them. After siantm's check in #3080.
use regex::Regex;
use repo_checks::{Failures, line_of, read, read_lossy, tracked, walk};

const OLD: &str = concat!("mk", "w");
/// Their table; no code.
const TABLE: &str = "gpu/PROVENANCE.md";

fn old_names() -> Regex {
    // (namespace and exports, types, macros, threads, functions and cache files; the glue file; that game's own hooks)
    Regex::new(&format!(r"(?i:{OLD}_?vk|{OLD}_?ui)\w*|(?i:{OLD}_glue)|hos_game_is_{OLD}|hos_{OLD}_pacer")).unwrap()
}

fn found(text: &str) -> Vec<(usize, String)> {
    old_names().find_iter(text).map(|m| (line_of(text, m.start()), m.as_str().to_owned())).collect()
}

#[test]
fn no_file_has_an_old_name() {
    let mut bad = Failures::default();
    for f in tracked() {
        if f == TABLE || f.starts_with("third_party/") {
            continue;
        }
        for (_, name) in found(&f) {
            bad.add(format!("{f}: its path has {name}"));
        }
        let bytes = std::fs::read(repo_checks::root().join(&f)).unwrap_or_default();
        if bytes.contains(&0) {
            continue; // (a picture, a model, a packed profile)
        }
        for (line, name) in found(&String::from_utf8_lossy(&bytes)) {
            bad.add(format!("{f}:{line}: {name}"));
        }
    }
    bad.assert_none("names of mkw-recomp's: gpu/PROVENANCE.md, \"Names\", has ours");
}

#[test]
fn the_check_finds_them() {
    for s in [
        "namespace {}vk {",
        "{}Vk",
        "::{}_vk_x(",
        "L\"{}_vk recorder\"",
        "_ZN5{}vk4drawEv",
        "host/{}_glue.c",
        "{}UiInput",
        "{}_vk_pipelines.bin",
    ] {
        assert_eq!(found(&s.replace("{}", OLD)).len(), 1, "{s}");
        assert_eq!(found(&s.replace("{}", &OLD.to_uppercase())).len(), 1, "{s}");
    }
    for s in [format!("{OLD}-recomp"), format!("GONE(HOS_{}_INTERVAL", OLD.to_uppercase()), "lsvk".to_owned()] {
        assert!(found(&s).is_empty(), "{s}");
    }
}

/// The samplers and the profiling scripts take the renderer's threads by one prefix: every name gpu/vk gives a thread has it.
#[test]
fn the_renderer_s_threads_have_the_samplers_prefix() {
    let header = read("host/renderer_threads.h");
    let prefix = Regex::new(r#"#define HOS_RENDERER_THREAD "(\w+)""#).unwrap().captures(&header).unwrap()[1].to_owned();
    assert!(
        read("scripts/profiling/samples.py").contains(&format!("RENDERER = (\"{prefix}\"")),
        "samples.py: {prefix}"
    );
    let named = Regex::new(r#"(?:SetThreadDescription\([^;]*?, L|HT_THREAD_NAME\()"([^"]+)""#).unwrap();
    let (mut bad, mut n) = (Failures::default(), 0);
    for f in walk("gpu/vk", &[".cpp", ".h"], &["third_party", "eden", "sirit", "tests"]) {
        // (lsmod-: the decode threads mods' textures take, which are not the renderer's)
        for c in named.captures_iter(&read_lossy(&f)).filter(|c| !c[1].starts_with("lsmod-")) {
            n += 1;
            bad.check(c[1].starts_with(&prefix), || format!("{f}: a thread named {:?}", &c[1]));
        }
    }
    assert!(n >= 10, "only {n} thread names found: this check reads them wrong");
    bad.assert_none("a renderer's thread the samplers leave out");
}

/// The game and the builder's look at the driver's pipeline cache give a driver one application name: it may key its cache by it.
#[test]
fn the_builder_and_the_game_have_one_application_name() {
    let name = |file: &str, pattern: &str| {
        let text = read(file);
        let c = Regex::new(pattern).unwrap().captures(&text).unwrap_or_else(|| panic!("{file}: no application name"));
        c[1].to_owned()
    };
    let game = name("gpu/vk/vk_main.cpp", r#"app\.pApplicationName = "([^"]+)";"#);
    let builder =
        name("builder/crates/build-core/src/vulkan.rs", r#"application_name: if pipeline_cache \{ c"([^"]+)""#);
    assert_eq!(game, builder);
}
