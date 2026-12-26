//! What the game's cast of an event is read from (docs/dev/reference/hooks.md, `event.cast*`): the flow's actor and who
//! started the event.

use crate::mem::Field;

/// The register of the flow's actor being cast, at the sites.
pub const MEMBER_REG: usize = 9;
/// The register of the actor that started the event, at the sites.
pub const STARTER_REG: usize = 1;
/// The flow's actor: its name, and its instance's (each a length of [`TEXT`] bytes, then the text).
pub const MEMBER_NAME: Field<u64> = Field::new(0);
/// See [`MEMBER_NAME`].
pub const MEMBER_INSTANCE: Field<u64> = Field::new(8);
/// The length before a flow's text.
pub const TEXT: u64 = 2;
/// An actor: its actor file's name.
pub const ACTOR_NAME: Field<u64> = Field::new(608);
/// An actor file's name, its NUL left out.
pub const NAME_MAX: usize = 63;
