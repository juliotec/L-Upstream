//! The layout of the line a shot is aimed along: the aim camera, and the range and width of the bow or slingshot in
//! Link's hands, as the game's launch (f_82def820) and its aim functions (f_82bafa80 the bow's and the slingshot's,
//! f_82bb4c50 the boomerang's) read them. Build e0f3ccfa.

use crate::mem::Field;

/// What `Location::shots_cameraHolder` leads to (the slot, then the pointer there): an actor link to the aim camera.
pub const HOLDER_CAMERA: u64 = 0x230;
/// In the camera actor's components: its aim camera part.
pub const COMPONENTS_CAMERA: Field<u64> = Field::new(0x360);
/// Of the part: its class's vtable (`Location::shots_cameraVtable`).
pub const CAMERA_VTABLE: Field<u64> = Field::new(0);
/// ... the eye, three floats, and ...
pub const CAMERA_EYE: u64 = 0xaa8;
/// ... the point it looks at, three floats.
pub const CAMERA_TARGET: u64 = 0xab4;
/// ... its settings, and in them how near to the eye a shot may start.
pub const CAMERA_SETTINGS: Field<u64> = Field::new(0x38);
/// See [`CAMERA_SETTINGS`].
pub const SETTINGS_NEAR: Field<f32> = Field::new(0xbc);

/// In Link's components: what he holds, and in it the actor link to the weapon.
pub const COMPONENTS_HELD: Field<u64> = Field::new(0x200);
/// See [`COMPONENTS_HELD`].
pub const HELD_WEAPON: u64 = 0x68;
/// Of UIPointerScreen, the game's flat mark (the byte's low bit): a mini-game has lent Link what he shoots, so the count
/// beside the mark is of that (f_83417e50 keeps it at each update, f_83417fd0 asks the pouch with it).
pub const POINTER_LENT: Field<u8> = Field::new(0x2d8);
/// In the weapon's components: its shooting part; in that its parameters' resource; in that the parameters.
pub const WEAPON_PARAM: [Field<u64>; 3] = [Field::new(0x180), Field::new(0x10), Field::new(0x150)];

/// Of the parameters: their class's vtable (`Location::shots_bowParamVtable`).
pub const PARAM_VTABLE: Field<u64> = Field::new(0);
/// A number of the parameters': its value, and the byte whose bit 0 says it is set here. One not set is the parent's
/// (f_82d45f70 and f_82d2a160 walk them so); with no parent it is the value all the same.
#[derive(Debug, Clone, Copy)]
pub struct Param {
    /// The value.
    pub value: Field<f32>,
    /// Bit 0: set here.
    pub set: Field<u8>,
}
/// How far it shoots, in metres.
pub const PARAM_RANGE: Param = Param { value: Field::new(0x144), set: Field::new(0x165) };
/// The radius of the ball its aim is swept with, in metres.
pub const PARAM_WIDTH: Param = Param { value: Field::new(0x14c), set: Field::new(0x170) };
/// Their link to a parent: a word, 0 with none; its handle; its id, the handle's [`PARENT_HANDLE_ID`] while it lives.
pub const PARENT_ANY: Field<u64> = Field::new(0x10);
/// See [`PARENT_ANY`].
pub const PARENT_HANDLE: Field<u64> = Field::new(0x18);
/// See [`PARENT_ANY`].
pub const PARENT_ID: Field<u32> = Field::new(0x20);
/// Of a parent's handle: the parent's parameters.
pub const PARENT_HANDLE_PARAM: Field<u64> = Field::new(0);
/// Of a parent's handle: its id.
pub const PARENT_HANDLE_ID: Field<u32> = Field::new(0xc);

/// The shot starts beside this height over Link's position, in metres (typed in both functions).
pub const CHEST: f32 = 1.4;
/// The range the boomerang's is given (typed at its call, 0x82a2b27c).
pub const THROW_RANGE: f32 = 10.0;

/// Of the hookshot's aim check, as the site `shots.hookshotAim` has it (f_80629fa0, just after the game's own update): its
/// state, ...
pub const HOOK_STATE: Field<u16> = Field::new(0x94);
/// ... whose bit 0 says it has an answer, ...
pub const HOOK_ANSWERED: u16 = 1;
/// ... and bits 2 and 3 that something is in reach, ...
pub const HOOK_IN_REACH: u16 = 4 | 8;
/// ... and the point it reaches, three floats: with nothing in reach, the far end.
pub const HOOK_END: u64 = 0x98;
