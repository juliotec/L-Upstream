//! The packages' code is formatted as the rest: `cargo fmt` does not find it, since no `mod` in a source file names it.

use std::process::Command;

#[test]
fn the_packages_code_is_formatted() {
    let root = format!("{}/../../..", env!("CARGO_MANIFEST_DIR"));
    let code: Vec<_> = game_renderers::GAMES
        .iter()
        .map(|(id, _)| format!("{root}/games/{id}/renderer/src/lib.rs"))
        .chain([format!("{root}/game/crates/game-renderers/example/src/lib.rs")])
        .collect();
    let args = ["--edition", "2024", "--config-path", &root];
    let out = Command::new("rustfmt").arg("--check").args(args).args(&code).output().expect("rustfmt runs");
    assert!(
        out.status.success(),
        "{}\nrustfmt --edition 2024 --config-path . {} formats it",
        String::from_utf8_lossy(&out.stdout),
        code.join(" ").replace(&format!("{root}/"), "")
    );
}
