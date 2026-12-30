//! The game's navmesh: a query asked on the main thread, made on whichever thread the game steps its navmesh, its answer
//! taken at a later frame.

use game_sites::MainThread;

/// Queries waiting or being made at once, every asker's together.
pub const QUERIES: usize = 128;

/// One query: the point on the navmesh closest to `position`, looked for within `radius` metres; or, with `to`, the
/// path along it from `position` to `to` (each end's face looked for within `radius`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ask {
    /// Where to look from (a path's start), in metres.
    pub position: [f32; 3],
    /// How far to look, in metres, along the ground and up and down alike.
    pub radius: f32,
    /// A path's goal: `None` for the closest point.
    pub to: Option<[f32; 3]>,
}

/// A query's answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Answer {
    /// The game has no navmesh now (the title screen, a load), or the call was refused.
    #[default]
    NoNavMesh,
    /// No navmesh within the radius (a path: no face at an end, or no way at all).
    Nothing,
    /// The closest point on the navmesh.
    Point([f32; 3]),
    /// A path along the navmesh.
    Path {
        /// Its points, from its start to its end.
        points: Vec<[f32; 3]>,
        /// Whether it reaches the goal (else it ends as near it as the search came).
        complete: bool,
    },
}

/// A game's navmesh.
pub trait NavGame: Send + Sync {
    /// A query asked: its slot, or `None` when it cannot be made or [`QUERIES`] wait already.
    fn ask(&self, _main: &MainThread, _ask: &Ask) -> Option<usize> {
        None
    }
    /// The slot's answer once it is there, the slot free again.
    fn take(&self, _main: &MainThread, _slot: usize) -> Option<Answer> {
        None
    }
    /// The slot's query given up, the slot free again.
    fn cancel(&self, _main: &MainThread, _slot: usize) {}
    /// Nothing is asked any more.
    fn idle(&self, _main: &MainThread) {}
}
