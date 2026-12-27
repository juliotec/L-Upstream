//! The layout of the settings the game draws its own screen effects with, as [`crate::postfx`] changes a copy of them,
//! of the supported build (e0f3ccfa), and its sites' registers: docs/dev/reference/post-effects.md.

use crate::mem::Field;

/// The settings one view's effects are drawn with: every byte the draw and what picks its programs read.
pub const BLOCK_SIZE: usize = 0x588;
/// The vignette is on (a byte) ...
pub const VIGNETTE_ON: usize = 0x78;
/// ... how it is laid over the picture (an i32: 0 mixed by its alpha, 1 added, 2 multiplied, 3 screened) ...
pub const VIGNETTE_BLEND: usize = 0x380;
/// ... and its colour (four floats).
pub const VIGNETTE_COLOR: usize = 0x3a0;
/// The edge blur is on (a byte) ...
pub const EDGE_ON: usize = 0x98;
/// ... and its strength, which the game holds to 0..1.
pub const EDGE_STRENGTH: usize = 0x360;
/// What is nearer than the sharp part is blurred (a byte) ...
pub const NEAR_ON: usize = 0x18;
/// ... and what is farther (a byte).
pub const FAR_ON: usize = 0x38;
/// The depth blur's strength, in halvings of the picture (2: as soft as a picture a quarter of its size) ...
pub const DEPTH_LEVEL: usize = 0x238;
/// ... and the halving that two more steps of making the softened pictures read, which only some settings turn on.
pub const DEPTH_LEVEL_OTHER: usize = 0x258;

/// postfx.settings' registers: the draw's own record ...
pub const DRAW_REG: usize = 2;
/// ... and the settings, just loaded.
pub const SETTINGS_REG: usize = 15;
/// The draw's record: the settings, loaded again after each call the draw makes.
pub const DRAW_SETTINGS: Field<u64> = Field::new(0x10);

/// postfx.defeat's registers: whether the dark filter is on ...
pub const DEFEAT_ON_REG: usize = 10;
/// ... and its strength (a vector register's float).
pub const DEFEAT_STRENGTH_REG: usize = 0;
