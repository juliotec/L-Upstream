//! The game's message box, as its flows' `EventCloseMessageDialog` step and its wait read it (build e0f3ccfa). The
//! globals and the close are named locations (`message.*`, `saves.screenMgrRef`); these are the offsets.

use crate::mem::Field;

/// The UI manager's table of layouts by hash (its vtable's [`INDEX_OF_SLOT`] answers a hash's index).
pub const MANAGER_TABLE: Field<u64> = Field::new(0x48);
/// The UI manager's count of layouts (u32): an index at or past it is 0.
pub const MANAGER_COUNT: Field<u32> = Field::new(0x8);
/// The UI manager's array of layouts (8 bytes each).
pub const MANAGER_ARRAY: Field<u64> = Field::new(0x10);
/// The table's vtable slot of its index by hash: `(table, hash)`.
pub const INDEX_OF_SLOT: u64 = 0x50;
/// A layout's vtable slot of its cast to a type: `(layout, type)`, 0 when it is not one.
pub const CAST_SLOT: u64 = 0x10;
/// The message box layout's hash.
pub const BOX_HASH: u64 = 0xf91d_f64d;
/// The box's state: 0 not shown, 1 opening, 2 shown, 3 closing.
pub const STATE: Field<u8> = Field::new(0x1a6);
/// The box's request, taken at its next update: above 0 an open asked for, below 0 a close.
pub const REQUEST: Field<i8> = Field::new(0x1a5);
