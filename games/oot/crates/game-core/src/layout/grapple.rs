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
/// The primary and submaterial words of the property the caller passes to its
/// surface predicate. The pointer advances inside the current impact record.
pub const SURFACE_MATERIAL: Field<u64> = Field::new(0x48);
/// Flags just before the caller incorporates the surface result.
pub const FLAGS: Field<u16> = Field::new(0x68);
/// The initial physical contact, with no latch set yet.
pub const INITIAL_CONTACT: u16 = 1;
/// The impact record relative to SP at this caller.
pub const IMPACT_IN_FRAME: u64 = 0x148;

// The player's current held query. The camera and world state are never modified.
/// Native sight component in the current player.
pub const SIGHT_COMPONENT: Field<u64> = Field::new(0x3d8);
/// Owner of this held record.
pub const SIGHT_OWNER: usize = 24;
/// Current contact result before the sight branch.
pub const SIGHT_VALID: usize = 8;
/// Adjacent held result flags for validation.
// The held cast copies its first material pair and surface flags together.
pub const SIGHT_FLAGS: Field<u16> = Field::new(0xbd);
/// Primary material and submaterial from the first held collision.
pub const SIGHT_PAIR: Field<u64> = Field::new(0x90);
/// First collision flags copied with its material.
pub const SIGHT_TAGS: Field<u64> = Field::new(0x98);
/// Disposable operand of the presentation test.
pub const SIGHT_OPERAND: usize = 9;
/// Register holding the native sight test mask.
pub const SIGHT_MASK_REG: usize = 8;
/// Expected mask from the stock material predicate.
pub const SIGHT_MASK: u64 = 0x110000000000;

/// The player for whom the game is constructing the grapple vector.
pub const AIM_PLAYER: usize = 23;
/// The unsquared tool range before the three vector components consume it.
pub const REACH: usize = 9;
/// The initial limit on outward travel, independent of the chosen distance.
pub const FLIGHT_TIMER: usize = 8;
/// Native outward time limit at this launch site on the supported build.
pub const OUTBOUND_TICKS: u16 = 90;
/// The head that just launched.
pub const LAUNCH_SOURCE: usize = 26;

/// The native attachment state that owns the post-contact timer.
pub const HOLD_STATE: usize = 19;
/// The actor this state is running on.
pub const HOLD_HEAD: Field<u64> = Field::new(0x18);
/// The initial duration word before the game stores it in the new state.
pub const HOLD_TIMER: usize = 8;

/// In the grappling head model, the first joint in the chain, after the head's bones.
pub const CHAIN_FIRST: u16 = 8;
/// One row of joints and a matching row of skin bones, one for each section of the chain.
pub const CHAIN_LINKS: u16 = 60;
