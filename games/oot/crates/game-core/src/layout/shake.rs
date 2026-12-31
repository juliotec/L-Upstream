//! The camera shake manager's layout (`crate::call::shake`; the manager is at the location `shake.manager`), and the
//! two records the binding hands it: the start's request and the stop node's record (build e0f3ccfa).

/// The manager's flags (a u16): [`ENABLED`] set when it takes shakes.
pub const FLAGS: u64 = 0x250;
/// The flags' bit set while the manager takes shakes.
pub const ENABLED: u16 = 1 << 13;
/// The manager's slots: [`SLOT_COUNT`] pointers from here.
pub const SLOTS: u64 = 0x200;
/// How many shakes the manager holds at once.
pub const SLOT_COUNT: i32 = 8;
/// A slot's generation (an id / 10, an i32).
pub const SLOT_GENERATION: u64 = 0x7c;
/// A slot's in-use byte (1 while its shake is active, its ease-out included).
pub const SLOT_IN_USE: u64 = 0x8c;
/// How many patterns the manager has: a request's pattern is 0 to this, less one.
pub const PATTERN_COUNT: u32 = game_api::camera::SHAKE_PATTERNS;

/// The request the start reads (0x3c bytes; a flow's node fills its own on its stack).
pub mod request {
    /// Its size, rounded up to 16.
    pub const SIZE: usize = 0x40;
    /// How the camera moves (0, the default: along [`Y_DIR`]).
    pub const APPLY_TYPE: usize = 0x00;
    /// 1 when an event asked; 0 from elsewhere, where the manager also refuses while the game's state says so.
    pub const FROM_EVENT: usize = 0x04;
    /// The direction the camera moves along (three floats).
    pub const Y_DIR: usize = 0x10;
    /// Where the shake is (three floats), read only with [`FALLOFF`].
    pub const POS: usize = 0x1c;
    /// The distance falloff's range (a float), read only with [`FALLOFF`].
    pub const RANGE: usize = 0x28;
    /// How strong (a float).
    pub const POWER: usize = 0x2c;
    /// How many times the pattern plays (a u32, at least 1), unless [`ENDURING`].
    pub const LOOPS: usize = 0x30;
    /// The pattern (a u32, below [`super::PATTERN_COUNT`]).
    pub const PATTERN: usize = 0x34;
    /// A byte: 1 until stopped, instead of [`LOOPS`] times.
    pub const ENDURING: usize = 0x38;
    /// A byte: 1 with distance falloff (from [`POS`] over [`RANGE`]).
    pub const FALLOFF: usize = 0x39;
    /// A byte: 1 with the controller rumbling.
    pub const RUMBLE: usize = 0x3a;
}

/// The stop node's record (`shake.stopNode`, `(node)`): it reads the id at `[[node + ID]]` and the ease-out frames (a
/// float) at `[[node + DAMP]]`, then calls the manager's stop with them; it writes its status word.
pub mod node {
    /// Its size.
    pub const SIZE: u64 = 0x40;
    /// The status word the node writes.
    pub const STATUS: u64 = 0x18;
    /// The pointer to the id.
    pub const ID: u64 = 0x20;
    /// The pointer to the ease-out frames.
    pub const DAMP: u64 = 0x28;
    /// Where the binding puts the id [`ID`] points at.
    pub const ID_VALUE: u64 = 0x30;
    /// Where the binding puts the ease-out frames [`DAMP`] points at.
    pub const DAMP_VALUE: u64 = 0x38;
}
