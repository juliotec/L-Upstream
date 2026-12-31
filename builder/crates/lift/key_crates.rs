// The lifter's key's sources (build.rs's LIFTER_SOURCES), included by build.rs and by the test that checks the list
// against lift's dependencies (src/tests.rs: a crate lift depends on that is in neither list fails it).

/// The crates whose sources shape the lifted code: all of each one's src/.
const CRATES: &[&str] = &["a64", "cfg", "sem", "mir", "passes", "llvm", "profile", "lift"];

/// Single files of other crates: the image as the lift reads it (image's lib.rs), and the edits' translation into mid IR
/// (code.rs: statements and wrappers). (What the edits are, each site's code and each patch's, is in each function's own
/// key, FunctionEdits::key: one patch changed is not a new lifter.)
const FILES: &[&str] = &["image/src/lib.rs", "edits/src/code.rs"];

/// The crates lift depends on that are not in the lifter's key, and why.
#[allow(dead_code)]
const NOT_IN_KEY: &[(&str, &str)] = &[
    ("edits", "EDITS_SOURCES, in the whole lift's key, and each function's edits in its own (code.rs is in FILES)"),
    ("sites", "EDITS_SOURCES, in the whole lift's key, and each function's edits in its own"),
    ("site-table", "EDITS_SOURCES (the tables' reader), in the whole lift's key; the tables themselves are in it too"),
    ("build-base", "the keys' hashing and the file writes: neither is in the lifted code"),
    ("build-core", "the reports and the worker count: neither is in the lifted code"),
    ("wire", "build-core's: the bytes of the game's connections to its builder; not in the lifted code"),
    ("build-tools", "build-base's: the checks of a path in a tree; not in the lifted code"),
    ("launcher-profile", "build-core's: a profile's file names (the user and save folders' choice); not in the lifted code"),
    ("image", "its reader, lib.rs, is in FILES; its build (build.rs) makes image.bin and image.json, the lift's input, not its code"),
    ("game-files", "the image's build reads the exefs and the patches with it: the lift's input, not its code"),
];

/// The sources below `dir` (`.rs`, `.c`, `.h`), its tests left out.
fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if name != "tests" {
                files(&p, out);
            }
        } else if name != "tests.rs" && (name.ends_with(".rs") || name.ends_with(".c") || name.ends_with(".h")) {
            out.push(p);
        }
    }
}

/// The folders whose sources are in the lifter's key: each of [`CRATES`]' src/ in `crates` (builder/crates), and the
/// runtime's (builder/rt).
fn source_dirs(crates: &Path) -> Vec<PathBuf> {
    let rt = crates.parent().expect("builder/").join("rt");
    CRATES.iter().map(|c| crates.join(c).join("src")).chain([rt]).collect()
}

/// The lifter's key's sources, each with its name in the key: its path from builder/, never the folder the builder was
/// built in, so that builders of one source built in two folders have one key.
fn sources(crates: &Path) -> Vec<(String, PathBuf)> {
    let mut all: Vec<PathBuf> = FILES.iter().map(|f| crates.join(f)).collect();
    for d in source_dirs(crates) {
        files(&d, &mut all);
    }
    let builder = crates.parent().expect("builder/");
    let name = |p: &Path| {
        let rel = p.strip_prefix(builder).expect("the lifter's sources are in builder/");
        rel.to_string_lossy().replace('\\', "/")
    };
    all.into_iter().map(|p| (name(&p), p)).collect()
}
