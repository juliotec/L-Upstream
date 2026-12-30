//! Where the banner's movie is read from, at the driver's own end.

use build_core::report::{Format, Reporter};
use build_driver::assets::hero_in_game;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("banner-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn reporter() -> Reporter {
    Reporter::to(Format::Text, Box::new(Vec::new()))
}

#[test]
fn a_nup_game_reads_through_its_index_not_a_missing_romfs_folder() {
    let game = scratch("nup-index");
    std::fs::create_dir_all(game.join("data")).unwrap();
    std::fs::write(game.join("data/image.bin"), b"").unwrap(); // (an organized game: its files are under data/)
    std::fs::write(game.join("data/longshot_romfs.idx"), b"not an index").unwrap();
    let err = hero_in_game(&game, &reporter()).unwrap_err().to_string();
    assert!(err.contains("longshot_romfs.idx"), "the command must try the .nup index first, said: {err}");
    assert!(!game.join("romfs").exists(), "there is no folder to fall back to");
}
