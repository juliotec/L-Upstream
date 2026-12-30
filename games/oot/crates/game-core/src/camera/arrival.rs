//! A map's arrival, followed step by step (the mouse camera's updates, the frames of [`super::turn`]): while it plays, the
//! camera is where the game puts it, and what a mouse or a mod held in the map left does not count.

/// Steps after a load and its arrival's events in which the game still places the camera.
pub const SETTLE_UPDATES: u32 = 30;

/// What tells an arrival.
pub(crate) trait Signs {
    /// Whether a map loads now (`Sequence_IsLoadingBanc`).
    fn loading(&mut self) -> bool;
    /// Whether an event plays now (EventMgr's: a map change's arrival, a cutscene, Navi's words).
    fn event(&mut self) -> bool;
    /// The map's name's hash now (`Sequence_CurrentBanc`), `None` when not read or none.
    fn map(&mut self) -> Option<u32>;
}

/// The signs as the game has them.
pub(crate) struct Live;

impl Signs for Live {
    fn loading(&mut self) -> bool {
        crate::flags::GameData::current().and_then(crate::state::loading) == Some(true)
    }
    fn event(&mut self) -> bool {
        crate::state::event_running()
    }
    fn map(&mut self) -> Option<u32> {
        let name = crate::state::map(crate::flags::GameData::current()?)?;
        (!name.is_empty()).then(|| crate::flags::hash(name.as_bytes()))
    }
}

/// An arrival, followed step by step.
#[derive(Debug)]
pub(crate) struct Arrival {
    /// Updates left after a map's load ([`SETTLE_UPDATES`]); while a map loads or its arrival's events play it stays at
    /// the full count.
    settle: u32,
    /// Whether a load was seen and its settle has not run out.
    after_load: bool,
    /// The map's name's hash at the last update that read one.
    map: Option<u32>,
}

impl Arrival {
    pub(crate) const fn new() -> Self {
        Self { settle: 0, after_load: false, map: None }
    }

    /// Whether the camera is still the arriving map's at this update: while a map loads (or at the update its name is
    /// seen changed), while its arrival's events play, and for [`SETTLE_UPDATES`] updates after them. An event with no
    /// load before it is none.
    pub(crate) fn step(&mut self, h: &mut impl Signs) -> bool {
        // (a load between two updates, on a fast PC, shows only as the map's name changing: the camera ran within
        // 150 ms and in state 3 throughout)
        let map = h.map();
        let changed = matches!((self.map, map), (Some(a), Some(b)) if a != b);
        if map.is_some() {
            self.map = map;
        }
        if changed || h.loading() {
            self.after_load = true;
            self.settle = SETTLE_UPDATES;
            return true;
        }
        if !self.after_load {
            return false;
        }
        if h.event() {
            self.settle = SETTLE_UPDATES;
            return true;
        }
        self.settle = self.settle.saturating_sub(1);
        if self.settle == 0 {
            self.after_load = false;
        }
        true
    }

    /// The map's hash as a step read it.
    #[cfg(test)]
    pub(crate) fn seen_for_test(&mut self, map: u32) {
        self.map = Some(map);
    }

    /// A load was seen now.
    #[cfg(test)]
    pub(crate) fn loaded_for_test(&mut self) {
        self.after_load = true;
        self.settle = SETTLE_UPDATES;
    }

    /// The map's hash the last step read.
    #[cfg(test)]
    pub(crate) fn map_for_test(&self) -> Option<u32> {
        self.map
    }
}
