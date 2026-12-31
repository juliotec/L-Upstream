//! What is drawn between two steps of a game that advances in fixed ones: each object's poses at the last two steps, and
//! the pose between them. The game's own state stays its steps': only what is drawn is blended.

mod pose;
mod poses;
mod track;

pub use pose::{Pose, blend, lerp, near};
pub use poses::Poses;
pub use track::Track;

/// What a frame shows: between two steps of the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The step it goes to, counted by one each time the game has advanced (it wraps).
    pub step: u32,
    /// How far it is there from the step before: 0 to 1.
    pub t: f32,
}
