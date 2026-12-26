//! How much more a reader takes from a file: what keeps a small file from asking for a lot.
//!
//! A table of a file may point thousands of entries at the same bytes, each of them valid. What is made of every entry
//! is counted against one [`Room`] for the whole file, set from its size, before it is copied.

use std::cell::Cell;

/// What is left to take, of bytes or of entries.
#[derive(Debug)]
pub struct Room(Cell<u64>);

impl Room {
    /// Room for `n` in all.
    #[must_use]
    pub const fn new(n: u64) -> Self {
        Self(Cell::new(n))
    }

    /// Room for as many bytes as `b` has.
    #[must_use]
    pub const fn of(b: &[u8]) -> Self {
        Self::new(b.len() as u64)
    }

    /// Takes `n`; `false` when less is left, and then nothing is taken: a smaller part after it may still fit.
    #[must_use]
    pub fn take(&self, n: u64) -> bool {
        let left = self.0.get().checked_sub(n);
        self.0.set(left.unwrap_or(self.0.get()));
        left.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_fit_takes_nothing() {
        let room = Room::of(b"12345");
        assert!(room.take(3));
        assert!(!room.take(3), "2 left");
        assert!(!room.take(u64::MAX));
        assert!(room.take(2) && room.take(0) && !room.take(1));
    }
}
