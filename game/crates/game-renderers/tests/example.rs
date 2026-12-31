//! The docs' example, built as a package is and called as the renderer calls it.

#[path = "../example/src/lib.rs"]
mod example;

use game_renderer::fake::{self, Asked};
use game_renderer::{Buffer, By};

#[test]
fn the_median_stands_in_for_the_games_average() {
    fake::with(|f| f.constants.extend([((false, 0, 0x10), 0x1000), ((false, 0, 0x18), 0x2050)]));
    assert!(fake::start(&example::RENDERER));
    assert!(!fake::dispatch("exposure", &[16.0, 24.0], 0), "the game's dispatch is left out");
    let buffers = vec![Buffer::game(0x1000, 1024, false).unwrap(), Buffer::game(0x2050, 4, true).unwrap()];
    let median = Asked::Compute { shader: "example_median".into(), buffers, push: vec![0, 4], groups: [1, 1, 1] };
    assert_eq!(fake::asked(), [median, Asked::Barrier(By::Compute, By::Any)]);

    fake::with(|f| f.no_shaders = true);
    assert!(fake::dispatch("exposure", &[16.0, 24.0], 0), "the median cannot run: the game's own does");
    assert_eq!(fake::asked(), []);

    fake::with(|f| (f.no_shaders = false, f.constants.clear()));
    assert!(fake::dispatch("exposure", &[16.0, 24.0], 0), "no histogram: the game's own runs");
    assert_eq!(fake::asked(), []);
}

#[test]
fn the_page_shows_it_as_it_is() {
    let page = include_str!("../../../../docs/dev/reference/game-renderer.md");
    for file in [include_str!("../example/src/lib.rs"), include_str!("../example/shaders/median.comp")] {
        assert!(
            page.contains(file),
            "docs/dev/reference/game-renderer.md shows another text than the example's:\n{file}"
        );
    }
}

#[test]
fn a_game_with_no_rendering_has_none() {
    assert!(game_renderers::of("generic").is_none());
}
