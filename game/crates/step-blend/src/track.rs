//! One thing's state at the last two steps.

/// The state of one thing at the last two steps it was drawn in.
#[derive(Clone, Debug, Default)]
pub struct Track<T> {
    step: Option<u32>,
    before: T,
    now: T,
    moving: bool,
}

impl<T: PartialEq> Track<T> {
    /// The thing is drawn in `step`. The first time it is, its state is taken: `read` puts it in the older of the two
    /// kept (its memory used again) and says whether it could, and `follows` says whether a step can lead from the one to
    /// the other. Later frames of the same step show what the first took, so that things drawn at different moments of a
    /// frame stay together.
    pub fn take(&mut self, step: u32, read: impl FnOnce(&mut T) -> bool, follows: impl FnOnce(&T, &T) -> bool) {
        if self.step == Some(step) {
            return;
        }
        let last = self.step.is_some_and(|s| s.wrapping_add(1) == step);
        std::mem::swap(&mut self.before, &mut self.now);
        let read = read(&mut self.now);
        self.step = read.then_some(step);
        self.moving = read && last && self.before != self.now && follows(&self.before, &self.now);
    }

    /// The states to show something between, the older first. `None`: what is drawn is the game's own.
    #[must_use]
    pub fn moving(&self) -> Option<(&T, &T)> {
        self.moving.then_some((&self.before, &self.now))
    }

    /// Its state at the last step it was drawn in.
    #[must_use]
    pub fn now(&self) -> &T {
        &self.now
    }

    /// The last step it was drawn in.
    #[must_use]
    pub fn step(&self) -> Option<u32> {
        self.step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(t: &mut Track<i32>, step: u32, v: i32) -> Option<(i32, i32)> {
        t.take(
            step,
            |now| {
                *now = v;
                true
            },
            |a, b| (a - b).abs() <= 10,
        );
        t.moving().map(|(a, b)| (*a, *b))
    }

    #[test]
    fn it_moves_between_the_last_two_steps() {
        let mut t = Track::default();
        assert_eq!(take(&mut t, u32::MAX, 1), None, "first seen");
        assert_eq!(take(&mut t, 0, 3), Some((1, 3)), "the count wraps");
        assert_eq!(take(&mut t, 0, 9), Some((1, 3)), "taken once a step");
        assert_eq!(take(&mut t, 1, 3), None, "it stopped");
        assert_eq!(take(&mut t, 2, 5), Some((3, 5)));
    }

    #[test]
    fn a_jump_a_gap_and_a_failed_read_are_not_blended() {
        let mut t = Track::default();
        take(&mut t, 1, 0);
        assert_eq!(take(&mut t, 2, 50), None, "farther than a step");
        assert_eq!(take(&mut t, 3, 52), Some((50, 52)), "and on from there");
        assert_eq!(take(&mut t, 5, 54), None, "not drawn in the step between");
        t.take(6, |_| false, |_, _| true);
        assert!(t.moving().is_none() && t.step().is_none());
        assert_eq!(take(&mut t, 7, 55), None, "nothing known of the step before");
    }
}
