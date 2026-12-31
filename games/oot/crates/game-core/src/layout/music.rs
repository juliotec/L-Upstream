//! The game's in-game music as its sound manager keeps it (build e0f3ccfa). The manager's slot and its stop and start
//! are named locations (`music.*`); these are the offsets.

use crate::mem::Field;

/// The count of the stops a mod's stop uses (i16): the music is suspended while it or [`COUNT_EVENTS`] is above 0.
pub const COUNT_MODS: Field<i16> = Field::new(0x4c0);
/// The count of the stops the flows' steps use (i16).
pub const COUNT_EVENTS: Field<i16> = Field::new(0x4c2);
/// `which` for [`COUNT_MODS`] in the stop's and the start's arguments.
pub const WHICH_MODS: u64 = 0;
