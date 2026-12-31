//! The example of docs/dev/reference/game-renderer.md: a game that takes its exposure from the picture's average
//! brightness gets it from the median, which a bright sky does not move.

use game_renderer::{Buffer, By, GameRenderer, Package, Program, Shader, Work, spirv};

/// The histogram's 256 counts, and the one number the game's program makes of them.
static MEDIAN: Shader = Shader::compute(c"example_median", spirv!("example/median.comp"), 2, 2);

/// What the renderer calls: this package names one program and brings one shader.
pub static RENDERER: Package = Package::new(&["exposure"], &[&MEDIAN], &Exposure);

struct Exposure;

impl GameRenderer for Exposure {
    /// The game's dispatch, with everything it reads finished: the median's in its place.
    fn before(&self, work: &mut Work<'_>, program: &Program<'_>) -> bool {
        if !MEDIAN.ready() {
            return true; // (it cannot run here: the game's own does)
        }
        // (its line in shaders.txt says where its constants have the two addresses)
        let [counts_at, result_at] = [0, 1].map(|i| work.address(0, program.values[i] as u32));
        let (Some(counts), Some(result)) = (Buffer::game(counts_at, 1024, false), Buffer::game(result_at, 4, true))
        else {
            return true; // (the game's own runs)
        };
        let begins = [counts, result].map(|b| (b.skip() / 4) as u32);
        work.compute(&MEDIAN, &[counts, result], &begins, [1, 1, 1]);
        work.barrier(By::Compute, By::Any); // (what the game does next waits for it)
        false // (the game's is left out)
    }
}
