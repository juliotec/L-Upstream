//! The macOS renderer's link leaves to the game program every function that host/posix/win32_posix.c declares weak: the renderer
//! has its own copy of that file, and Mach-O refuses a weak function defined nowhere unless the link names it (`-U`).
use regex::Regex;
use repo_checks::read;
use std::collections::BTreeSet;

/// The functions a C file declares weak (a declaration ends at its `;`, whichever side of the name the attribute is on).
fn weak_functions(source: &str) -> BTreeSet<String> {
    const WEAK: &str = "__attribute__((weak))";
    let source = Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(source, "");
    let name = Regex::new(r"\b(\w+)\(").unwrap();
    source
        .split([';', '{', '}'])
        .filter(|declaration| declaration.contains(WEAK))
        .map(|declaration| name.captures(&declaration.replace(WEAK, "")).expect("a weak function's name")[1].to_owned())
        .collect()
}

#[test]
fn weak_functions_reads_both_places_of_the_attribute() {
    let source = "__attribute__((weak)) void a(void);   /* (absent; or not) */\nint b(const char *t)\n    __attribute__((weak));\nvoid c(void);\n";
    assert_eq!(weak_functions(source), ["a", "b"].map(String::from).into());
}

#[test]
fn the_macos_renderer_link_leaves_the_weak_functions_to_the_game_program() {
    let build = read("builder/crates/build-compile/src/lib.rs");
    let start = build.find("fn link_renderer(").expect("build-compile's link_renderer");
    let link = &build[start..start + build[start..].find("\n}\n").expect("link_renderer's end")];
    let named: BTreeSet<String> = Regex::new(r#""-U"\.into\(\),\s*"_(\w+)"\.into\(\)"#)
        .unwrap()
        .captures_iter(link)
        .map(|m| m[1].to_owned())
        .collect();
    let weak = weak_functions(&read("host/posix/win32_posix.c"));
    assert!(!weak.is_empty(), "host/posix/win32_posix.c declares no weak function: this check reads nothing");
    assert_eq!(named, weak, "link_renderer's -U names (left) are not win32_posix.c's weak functions (right)");
}
