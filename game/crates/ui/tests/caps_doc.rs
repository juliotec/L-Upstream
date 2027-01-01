//! The UI guide (docs/modding/ui.md) names the caps a mod's trees are held to, with the numbers of `game_ui::caps`: a
//! mod past one has its whole batch refused, so its author has to know them.
use std::path::Path;

/// A number as the guides write it: `4,000`.
fn told(n: usize) -> String {
    if n < 1000 { n.to_string() } else { format!("{},{:03}", n / 1000, n % 1000) }
}

#[test]
fn the_guide_names_the_caps_of_a_mods_trees() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/modding/ui.md");
    let guide = String::from_utf8(std::fs::read(&path).expect("docs/modding/ui.md")).expect("UTF-8");
    // (the guide's lines are wrapped: a phrase may cross one)
    let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    let missing: Vec<String> = [
        format!("at most **{} nodes** at once", told(game_ui::caps::NODES)),
        format!("A tree is at most {} deep", told(game_ui::caps::DEPTH)),
        format!("at most {} bytes of UTF-8", told(game_ui::caps::TEXT_BYTES)),
    ]
    .into_iter()
    .filter(|says| !guide.contains(says.as_str()))
    .collect();
    assert!(missing.is_empty(), "docs/modding/ui.md does not say {missing:?} (game_ui::caps)");
}
