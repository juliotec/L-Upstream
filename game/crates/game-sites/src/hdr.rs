//! HDR for a game that makes its own HDR10 picture and asks the display's paper white and peak once only: whether the Insert
//! menu's rows for the two have moved since, so that a site where the game decides to ask can have it ask again. A game that
//! asks each frame needs none of this (`docs/dev/reference/hdr.md`).

use std::sync::atomic::{AtomicU64, Ordering};

/// The paper white and the peak as last looked at, by one site.
#[derive(Debug, Default)]
pub struct Rows(AtomicU64);

impl Rows {
    /// Before the first look.
    #[must_use]
    pub const fn new() -> Rows {
        Rows(AtomicU64::new(0))
    }

    /// Whether a row has moved since the last look. The first says no: the game asks by itself at its start.
    pub fn moved(&self) -> bool {
        host_sys::settings_link::now().is_some_and(|s| self.look(s.hdr_paper_white, s.hdr_peak_brightness))
    }

    fn look(&self, white: i32, peak: i32) -> bool {
        let now = u64::from(white.unsigned_abs()) << 32 | u64::from(peak.unsigned_abs());
        let before = self.0.swap(now, Ordering::Relaxed);
        before != 0 && before != now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_told_once() {
        let rows = Rows::new();
        assert!(!rows.look(200, 1000), "the game asked by itself at the start");
        assert!(!rows.look(200, 1000));
        assert!(rows.look(300, 1000));
        assert!(!rows.look(300, 1000));
        assert!(rows.look(300, 600));
    }
}
