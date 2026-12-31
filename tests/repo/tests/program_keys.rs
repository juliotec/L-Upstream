//! The renderer names no game's shader program: a program's 16-digit key stands in its package's list
//! (games/<id>/shaders.txt) and, in gpu/vk, in tests and comments alone (docs/dev/reference/game-shaders.md).
use regex::Regex;
use repo_checks::{read_lossy, tracked};

/// The multipliers and seeds of the hashes the renderer uses, which look like keys.
const HASHES: [&str; 17] = [
    "0123456789abcdef", // (the hex digits)
    "165667b19e3779f9",
    "27d4eb2f165667c5",
    "517cc1b727220a95",
    "5851f42d4c957f2d",
    "85ebca77c2b2ae63",
    "94d049bb133111eb",
    "9e3779b185ebca87",
    "9e3779b97f4a7c15",
    "a0761d6478bd642f",
    "bf58476d1ce4e5b9",
    "c2b2ae3d27d4eb4f",
    "c4ceb9fe1a85ec53",
    "cbf29ce484222325",
    "d6e8feb86659fd93",
    "ff51afd7ed558ccd",
    "ffffffffffffffff",
];

/// Whether 16 hex digits can be a program's key: no hash's constant, no mask or instruction (a digit four times in a row, or
/// one half twice), no word in ASCII.
fn may_be_a_key(digits: &str) -> bool {
    let digits = digits.to_lowercase();
    let d = digits.as_bytes();
    let ascii = d.chunks(2).all(|b| matches!(b[0], b'2'..=b'7') || b == b"00");
    !HASHES.contains(&digits.as_str())
        && !d.windows(4).any(|w| w.iter().all(|&c| c == w[0]))
        && d[..8] != d[8..]
        && !ascii
}

/// The keys of `text`'s code, each with its line. A comment may say which program something was seen with.
fn keys(text: &str) -> Vec<(usize, String)> {
    // (not the digits of a fraction, nor a part of a longer number)
    let number = Regex::new(r"(?:^|[^0-9A-Za-z_.])(?:0[xX])?([0-9a-fA-F]{16})(?:[^0-9a-fA-F]|$)").unwrap();
    let code = |line: &str| line.split("//").next().unwrap_or("").to_owned();
    text.lines()
        .enumerate()
        .flat_map(|(n, line)| number.captures_iter(&code(line)).map(|c| (n + 1, c[1].to_owned())).collect::<Vec<_>>())
        .filter(|(_, digits)| may_be_a_key(digits))
        .collect()
}

#[test]
fn a_key_is_told_from_other_numbers() {
    for key in ["0x685adb41edc19de7ull", "\"685adb41edc19de7\"", "RX_X=ab,0775215f8da720e6"] {
        assert_eq!(keys(key).len(), 1, "{key}");
    }
    for other in [
        "// program 685adb41edc19de7",
        "0x9E3779B97F4A7C15ull",
        "0x5cf8000000000000",
        "0x0F0F0F0F0F0F0F0F",
        "0x454c4f4857544c42",
        "0.7548776662466927",
        "685adb41edc19de7685adb41edc19de7",
    ] {
        assert!(keys(other).is_empty(), "{other}");
    }
}

/// The renderer's sources, its tests left out.
fn renderer() -> impl Iterator<Item = String> {
    let sources = [".cpp", ".h", ".def", ".toml", ".comp", ".frag", ".vert", ".glsl", ".mesh", ".task"];
    tracked()
        .into_iter()
        .filter(move |f| f.starts_with("gpu/vk/") && !f.contains("/tests/") && sources.iter().any(|s| f.ends_with(s)))
}

#[test]
fn the_renderer_names_no_game_s_program() {
    let named: Vec<String> = renderer()
        .flat_map(|f| {
            keys(&read_lossy(&f)).into_iter().map(|(line, key)| format!("{f}:{line}: {key}")).collect::<Vec<_>>()
        })
        .collect();
    assert!(
        named.is_empty(),
        "a program's key belongs in its game's package, under a role (docs/dev/reference/game-shaders.md):\n  {}",
        named.join("\n  ")
    );
}

/// The simulated grass was the renderer's once. A comment may say what a rule was seen with, a removed switch its name, and
/// the capability's word is one mods use.
#[test]
fn the_renderer_knows_nothing_of_a_game_s_grass() {
    let code = |line: &str| {
        let code = line.split("//").next().unwrap_or("").replace("LS_CAP_SIM_TURF", "").to_lowercase();
        !line.starts_with("GONE(") && code.contains("turf")
    };
    let named: Vec<String> = renderer()
        .flat_map(|f| {
            let text = read_lossy(&f);
            text.lines()
                .enumerate()
                .filter(|(_, l)| code(l))
                .map(|(n, l)| format!("{f}:{}: {}", n + 1, l.trim()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        named.is_empty(),
        "it is games/oot/renderer's (docs/dev/reference/game-renderer.md):\n  {}",
        named.join("\n  ")
    );
}
