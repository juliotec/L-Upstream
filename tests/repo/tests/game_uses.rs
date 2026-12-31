//! The game side (`game/`) is every game's, and a game's own crates are in its package (`games/<id>/crates`): shared code
//! reaches them through traits a game implements, not by name. What still names one is counted here, a number a crate,
//! which only goes down: at none left, the crate is every game's. The host and the renderer are counted by the words of one
//! game in their code.
use regex::Regex;
use repo_checks::{read, walk};
use std::collections::BTreeMap;

/// The paths into those crates (`game_core::...`) left in each shared crate, its tests' among them.
const LEFT: &[(&str, usize)] = &[
    ("game/crates/api", 596),
    ("game/crates/longshot-game", 131),
    ("game/crates/modtool", 333),
    ("game/mods/controls", 1),
];

/// How many paths into a game's crate `text` has, comments aside.
fn uses(re: &Regex, text: &str) -> usize {
    text.lines().filter(|l| !l.trim_start().starts_with("//")).map(|l| re.find_iter(l).count()).sum()
}

/// The games' own crates, as Rust names them.
fn games_crates() -> Vec<String> {
    let mut names: Vec<String> = walk("games", &["Cargo.toml"], &[])
        .iter()
        .map(|rel| rel.split('/').collect::<Vec<_>>())
        .filter_map(|at| (at.len() == 5 && at[2] == "crates").then(|| at[3].replace('-', "_")))
        .collect();
    names.sort();
    names
}

fn paths() -> Regex {
    let names = games_crates().join("|");
    // (not another module of the name: `super::progress::`, `services::progress::`)
    Regex::new(&format!(r"(?:^|[^\w:])(?:::)?(?:{names})::")).unwrap()
}

#[test]
fn shared_crates_name_no_more_of_one_games_crates() {
    let re = paths();
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for rel in walk("game", &[".rs"], &[]) {
        let n = uses(&re, &read(&rel));
        if n > 0 {
            *found.entry(rel.split('/').take(3).collect::<Vec<_>>().join("/")).or_default() += n;
        }
    }
    let left: BTreeMap<String, usize> = LEFT.iter().map(|&(k, n)| (k.to_owned(), n)).collect();
    let rows: String = found.iter().map(|(k, n)| format!("    ({k:?}, {n}),\n")).collect();
    assert_eq!(
        found, left,
        "more than LEFT says: reach the game through a trait it implements; fewer: lower LEFT to\n{rows}"
    );
}

#[test]
fn what_is_counted() {
    let re = paths();
    assert_eq!(uses(&re, "use game_core::map;\n let a = f(game_core::x(), ::progress::y());"), 3);
    assert_eq!(uses(&re, "// game_core::map\n    //! game_core::map\nsuper::progress::x(); my_game_core::x()"), 0);
    assert!(games_crates().contains(&"game_core".to_owned()));
}

/// The lines of the host's and the renderer's code with a word of one game's, comments aside, a number a file.
const WORDS_LEFT: &[(&str, usize)] = &[
    ("gpu/vk/switches.def", 7),
    ("gpu/vk/vk_api.h", 2),
    ("host/input_movie.c", 9),
    ("host/prompts.c", 10),
    ("host/prompts_binds.c", 4),
    ("host/prompts_parts.h", 3),
];

/// A word of one game's: its people, things and places, and the names its controls and settings have.
fn words() -> Regex {
    Regex::new(r"(?i:ocarina|hyrule|kokiri|epona|hookshot|rupee)|\bLink's\b|N64|_n64|OC_NOTE|Talk ring").unwrap()
}

/// `text` without its C comments, its lines kept. (A string with `//` in it loses its end: no matter here.)
fn code(text: &str) -> String {
    let comment = Regex::new(r"(?s)/\*.*?\*/|//[^\n]*").unwrap();
    comment.replace_all(text, |c: &regex::Captures<'_>| "\n".repeat(c[0].matches('\n').count())).into_owned()
}

#[test]
fn the_host_and_the_renderer_name_no_more_of_one_game() {
    let re = words();
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for top in ["host", "gpu/vk"] {
        for rel in walk(top, &[".c", ".cpp", ".h", ".def", ".comp", ".frag", ".vert", ".glsl"], &["tests", "eden"]) {
            let n = code(&read(&rel)).lines().filter(|l| re.is_match(l)).count();
            if n > 0 {
                found.insert(rel, n);
            }
        }
    }
    let left: BTreeMap<String, usize> = WORDS_LEFT.iter().map(|&(k, n)| (k.to_owned(), n)).collect();
    let rows: String = found.iter().map(|(k, n)| format!("    ({k:?}, {n}),\n")).collect();
    assert_eq!(
        found, left,
        "more than WORDS_LEFT says: it belongs in the game's package (games/<id>); fewer: lower WORDS_LEFT to\n{rows}"
    );
}

#[test]
fn which_words_are_counted() {
    let re = words();
    let n = |text: &str| code(text).lines().filter(|l| re.is_match(l)).count();
    assert_eq!(n("int a; /* Link's\n rupees */\nlog(\"Link's age\");\nHOS_KEY_OC_NOTE_L // Epona"), 2);
    assert_eq!(n("link(a, b); fopen64(p); un64(x); the_links();"), 0);
}
