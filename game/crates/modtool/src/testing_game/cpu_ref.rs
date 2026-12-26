//! `game.cpuScale`: the fastest of several runs of a fixed script now, over a calibrated reference time, at least 1. A
//! cost test's ceiling is multiplied by it, so a busy PC (a CI runner, a build beside, the other half of a core's SMT
//! pair busy) moves the ceiling with the mod's time. It is a scale, not a proof: under heavy load a mod that costs too much
//! can pass now and then (a counter that draws everything twice did in one of six such runs, and in none without load).
//!
//! The work is a script (fake.js's `scriptWork`), run by the engine that runs the mods and timed on the OS's thread CPU
//! clock, its least of several runs kept, at each read. It has to be a script: a walk through a large table, which it
//! was before, told how fast the memory is, and a mod's cost is the interpreter's. On a server with a large cache, or
//! with a PC's other cores busy, the two part, and a ceiling failed a mod that had not changed.
//!
//! Exactly: `scale = max(1, its time / REFERENCE_NS)`, and a test passes when its reduced cost (a median of frames, or
//! the least of several samples) is under `ceiling * scale`. A thread CPU clock leaves out time the thread is switched out,
//! but not a slower core, a lower clock speed or a busy SMT sibling: those slow the work and the mod alike, which is
//! what the scale is for. A scale of 1.18 lets a 2.5 ms ceiling pass 2.95 ms; the cost tests print the scale beside
//! their numbers.

/// The reference: the work's thread CPU time at a scale of 1 (ns). It is no PC's own quiet time: it is calibrated from
/// the FPS counter's cost test (ceiling 2 ms), measured on two PCs without added load, so that the ceiling is midway, in
/// ratio, between the counter's highest reading (1.73 ms) and the lowest of a counter that draws everything twice
/// (2.32 ms).
pub const REFERENCE_NS: i64 = 1_340_000;

thread_local! {
    /// Whether a read of the scale is refused on this thread: its tests run beside others (tests.rs's shards).
    static REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Refuse every later read of the scale on this thread (a test that runs beside others; the fake game's hooks run on
/// the thread that runs the mod's tests).
#[cfg(test)]
pub fn refuse() {
    REFUSED.with(|r| r.set(true));
}

/// Whether [`refuse`] was called on this thread.
pub fn refused() -> bool {
    REFUSED.with(std::cell::Cell::get)
}

/// A debug build's scale: a factor no debug build's slowness reaches, so a ceiling times it never fails.
pub const DEBUG_SCALE: f64 = 1e6;

/// The scale when nothing has to be timed for it: a debug build's. Its script runs many times slower than the release
/// build the ceilings are set for: there the scale is DEBUG_SCALE, so no cost ceiling fails while every other assertion
/// of a timed test still does (`rust-release` enforces the ceilings).
#[must_use]
pub fn untimed() -> Option<f64> {
    cfg!(debug_assertions).then_some(DEBUG_SCALE)
}

/// The scale (at least 1) of the work's time, ns: measured at each read, beside the samples it scales, so a neighbour
/// busy since the last read (the other half of the test thread's core) is in it.
#[must_use]
pub fn scale_of(ns: i64) -> f64 {
    #[allow(clippy::cast_precision_loss, reason = "ns of a few ms")]
    (ns as f64 / REFERENCE_NS as f64).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::{REFERENCE_NS, scale_of};

    #[test]
    fn a_scale_only_loosens_a_ceiling() {
        assert_eq!([scale_of(1), scale_of(REFERENCE_NS), scale_of(3 * REFERENCE_NS)], [1.0, 1.0, 3.0]);
    }
}
