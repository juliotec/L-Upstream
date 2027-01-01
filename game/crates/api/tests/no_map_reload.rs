//! Nothing of the mod API's own takes the player to a map (Longshot #3148: dev mode's reload entered through an entrance
//! and started a cutscene): only the world service (a mod's `world.travel` and `world.travelTo`, its exits,
//! `player.setAge`) asks game_core::travel's `ask_teleport`, `ask_teleport_by`,
//! `ask_while_here`, `ask_place` or `ask_age`. Its `arrival_ask` is also asked by a mod's adventure (`services/adventure.rs`),
//! which takes Link to its start and keeps him in its maps: that mod's declaration, in saves of its own. The crate's unit tests (`tests.rs`)
//! may ask.
use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") && p.file_name().is_some_and(|n| n != "tests.rs") {
            out.push(p);
        }
    }
}

#[test]
fn only_the_world_service_asks_for_a_map_change() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let asks = regex::Regex::new(r"\bask_(teleport(_by)?|place|age|while_here)\b").unwrap();
    // An import into any other API source is a request too, including a renamed import.
    for entry in ["ask_teleport", "ask_teleport_by", "ask_place", "ask_age", "ask_while_here"] {
        assert!(asks.is_match(&format!("use game_core::travel::{entry} as ask;")), "{entry} escapes the check");
    }
    let mut files = Vec::new();
    walk(&src, &mut files);
    let mut asked: Vec<String> = files
        .iter()
        .filter(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            let code = text.lines().map(|l| l.split("//").next().unwrap()).collect::<Vec<_>>().join("\n");
            asks.is_match(&code)
        })
        .map(|p| p.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    asked.sort();
    assert_eq!(asked, ["services/world.rs"], "a map change is asked outside the world service");
    let arrivals = regex::Regex::new(r"\barrival_ask\b").unwrap();
    let mut by: Vec<String> = files
        .iter()
        .filter(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            text.lines().any(|l| arrivals.is_match(l.split("//").next().unwrap()))
        })
        .map(|p| p.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    by.sort();
    assert_eq!(by, ["services/adventure.rs", "services/world.rs"], "an arrival is asked by neither");
}
