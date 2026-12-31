//! `gpu/vk/game_renderer.h` and `game_lists.h` in Rust: the same structs, field for field (`tests/header.rs` holds them to it).
#![allow(missing_docs)]

use core::ffi::{c_char, c_int, c_void};

#[repr(C)]
#[derive(Debug)]
pub struct LsWork {
    _inside: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LsBuffer {
    pub buffer: u64,
    pub offset: u64,
    pub size: u64,
    pub skip: u64,
}

#[repr(C)]
#[derive(Debug)]
pub struct LsShader {
    pub name: *const c_char,
    pub code: *const u32,
    pub fragment: *const u32,
    pub code_bytes: u32,
    pub fragment_bytes: u32,
    pub buffers: u32,
    pub push: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LsState {
    pub words: [u64; 2],
}

#[repr(C)]
#[derive(Debug)]
pub struct LsProgram {
    pub tag: u32,
    pub values_n: u32,
    pub values: *const f32,
    pub indirect: u64,
    pub depth: u64,
    pub state: LsState,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LsMotion {
    pub depth: u64,
    pub frame: u64,
    pub last: u64,
    pub tolerance: u32,
}

pub const LS_DISPATCH_FOUND: c_int = 0;
pub const LS_DISPATCH_BEFORE: c_int = 1;
pub const LS_DISPATCH_AFTER: c_int = 2;

pub const LS_COPY: c_int = 1;
pub const LS_COMPUTE: c_int = 2;
pub const LS_DRAW: c_int = 4;
pub const LS_ANY: c_int = 8;

pub const LS_READ_WORDS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LsServices {
    pub max_groups: u32,
    pub max_mesh_groups: u32,
    pub options: *const c_char,
    pub log: unsafe extern "C" fn(*const c_char),
    pub frame: unsafe extern "C" fn() -> u64,
    pub setting: unsafe extern "C" fn(*const c_char) -> i32,
    pub player: unsafe extern "C" fn(*mut f32) -> c_int,
    pub constant: unsafe extern "C" fn(*mut LsWork, c_int, u32, u32) -> u32,
    pub read_game: unsafe extern "C" fn(u64, *mut c_void, u32) -> c_int,
    pub left: unsafe extern "C" fn(u64) -> u64,
    pub game_buffer: unsafe extern "C" fn(u64, u64, c_int) -> LsBuffer,
    pub buffer: unsafe extern "C" fn(u64) -> LsBuffer,
    pub free: unsafe extern "C" fn(LsBuffer),
    pub ready: unsafe extern "C" fn(u32) -> c_int,
    pub barrier: unsafe extern "C" fn(*mut LsWork, c_int, c_int),
    pub fill: unsafe extern "C" fn(*mut LsWork, LsBuffer, u32),
    pub write: unsafe extern "C" fn(*mut LsWork, LsBuffer, *const c_void, u32),
    pub compute: unsafe extern "C" fn(*mut LsWork, u32, *const LsBuffer, *const c_void, u32, u32, u32),
    pub draw_motion: unsafe extern "C" fn(*mut LsWork, u32, *const LsBuffer, *const c_void, LsBuffer),
    pub read_back: unsafe extern "C" fn(*mut LsWork, *const LsBuffer, u32) -> u32,
    pub read_done: unsafe extern "C" fn(u32, *mut u32) -> u32,
    pub lists: *const LsListServices,
}

// SAFETY: its strings are never written, and its functions are for any of the renderer's threads.
unsafe impl Send for LsServices {}
// SAFETY: as Send.
unsafe impl Sync for LsServices {}

#[repr(C)]
#[derive(Debug)]
pub struct LsGameRenderer {
    pub tags: *const *const c_char,
    pub tags_n: u32,
    pub shaders: *const LsShader,
    pub shaders_n: u32,
    pub start: Option<unsafe extern "C" fn(*const LsServices) -> c_int>,
    pub settings: Option<unsafe extern "C" fn()>,
    pub submitted: Option<unsafe extern "C" fn(*mut LsState)>,
    pub dispatch: Option<unsafe extern "C" fn(*mut LsWork, *const LsProgram, c_int) -> c_int>,
    pub drawn: Option<unsafe extern "C" fn(*mut LsWork, *const LsProgram)>,
    pub motion: Option<unsafe extern "C" fn(*mut LsWork, *const LsMotion)>,
    pub lists: *const LsLists,
}

#[repr(C)]
#[derive(Debug)]
pub struct LsList {
    pub name: *const c_char,
    pub header: u32,
    pub stride: u32,
    pub records: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LsRecords {
    pub list: u32,
    pub at: u32,
    pub less: u32,
    pub stores: u32,
}
pub const LS_LIST_READ: u32 = 0xffff;
pub const LS_MOST_LISTS: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LsPoint {
    pub bank: u32,
    pub from: u32,
    pub scale: u32,
    pub bias: u32,
}

#[repr(C)]
#[derive(Debug)]
pub struct LsVariant {
    pub tag: *const c_char,
    pub records: *const LsRecords,
    pub records_n: u32,
    pub point: *const LsPoint,
}

#[repr(C)]
#[derive(Debug)]
pub struct LsLists {
    pub name: *const c_char,
    pub lists: *const LsList,
    pub lists_n: u32,
    pub variants: *const LsVariant,
    pub variants_n: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LsListRoom {
    pub buffer: LsBuffer,
    pub records: u32,
    pub filled: u32,
}

#[repr(C)]
#[derive(Debug)]
pub struct LsListServices {
    pub take: unsafe extern "C" fn(u64, *const LsState),
    pub leave: unsafe extern "C" fn(u64),
    pub room: unsafe extern "C" fn(u32, u64) -> LsListRoom,
    pub want: unsafe extern "C" fn(u32, u64, u32),
}
