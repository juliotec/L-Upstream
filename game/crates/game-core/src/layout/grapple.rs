//! The grapple caller's registers and live records on the supported build.
//! The contact receiver belongs to the projectile. Its owner is an ordinary actor link.

use crate::mem::Field;

/// Return of the surface test at this caller only.
pub const HOOKABLE: usize = 0;
/// Receiver for this impact.
pub const RECEIVER: usize = 24;
/// The projectile resolving the impact.
pub const PROJECTILE: usize = 27;
/// The caller's local result record.
pub const IMPACT: usize = 25;
/// Projectile that owns the receiver.
pub const RECEIVER_ACTOR: Field<u64> = Field::new(0x38);
/// The projectile's link to its owner.
pub const OWNER: u64 = 0x438;
/// Flags just before the caller incorporates the surface result.
pub const FLAGS: Field<u16> = Field::new(0x68);
/// The initial physical contact, with no latch set yet.
pub const INITIAL_CONTACT: u16 = 1;
/// The impact record relative to SP at this caller.
pub const IMPACT_IN_FRAME: u64 = 0x148;
