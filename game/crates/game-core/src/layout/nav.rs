//! The layout of the navmesh's closest-point request, as the game's own callers build it on their stack (the AI node
//! QueryGetClosestNavMeshPoint's f_80545ca0, the movement code's f_80855f80, f_8041dc20) for the call
//! `Location::nav_closest` (f_80542dc0: x0 the navmesh manager, x1 the request, x2 the point out, x3 0).
//!
//! Offsets read from those callers and from f_80542dc0, which copies them into the query it hands the manager's query
//! object (docs/dev/reference/nav.md). The request is [`REQ_SIZE`] bytes; the point out, three floats.

use crate::locations::{self, Location};

/// The request's size (its last field is a 16-bit word at [`REQ_FLAGS`]).
pub const REQ_SIZE: u64 = 0x30;
/// Bytes left free between the caller's stack pointer and the request and the point (the call runs below them).
pub const STACK_GAP: u64 = 0x40;

/// The asker's character type, a signed 32-bit index into the map's character types (an actor's path-finding
/// component's `+0xc0`): its radius and the materials it may stand on.
pub const REQ_TYPE: u64 = 0x00;
/// The position: three floats.
pub const REQ_POS: u64 = 0x04;
/// How far to look, in metres, along the ground and up and down alike: a float.
pub const REQ_RADIUS: u64 = 0x10;
/// A face filter: 0 for the game's default (the call puts its own, `0x84eaeea0`, in its place).
pub const REQ_FILTER: u64 = 0x18;
/// The asker's own navmesh object, whose cuts the query passes over: 0 for none.
pub const REQ_OBJECT: u64 = 0x20;
/// 16 bits of flags, 0 as the AI node gives them.
pub const REQ_FLAGS: u64 = 0x28;

/// The point out's size: three floats (the call writes 12 bytes).
pub const OUT_SIZE: u64 = 0x10;

const _: () = assert!(REQ_FLAGS + 2 <= REQ_SIZE && REQ_POS + 12 == REQ_RADIUS);

// ---- the path search (hkaiPathfindingUtil::findPath, `Location::nav_findPath`) ----
//
// Its structs' fields are the build's rows (game/sites/sites.toml's `nav.*` `[[location]]`s, `{ field = <offset> }`
// entries), read as [`Path`]: a build that gives one none has no path search. Read of build e0f3ccfa: the navigator's
// request and the world's request processing, which make an input by its constructor, set its start and goals,
// allocate an output (Havok's allocator) made by its constructor, call findPath(collection, input, output) and take
// the output's path (docs/dev/reference/nav.md).

/// The path search's fields and sizes in this build, each its row's entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Path {
    /// In the navmesh manager's world (`[manager]`, the hkaiWorld its update steps): its streaming collection, what
    /// the search walks (`nav.worldCollection`).
    pub world_collection: u64,
    /// The input's size (FindPathInput, as the navigator allocates it: `nav.inputSize`).
    pub input_size: u64,
    /// In the input: the start point (a point's bytes; its up vector the constructor's default: `nav.inputStart`).
    pub input_start: u64,
    /// In the input: the goals, a Havok array (its data pointer, its size (i32), its capacity and flags (u32)).
    pub input_goals: u64,
    /// In the input: how far from a start or goal its face is looked for, across and up and down (two floats; the
    /// navigator writes its agent's).
    pub input_search: u64,
    /// In the input: the most nodes the search opens (an i32).
    pub input_iterations: u64,
    /// A point of the input (start or goal): its position (a 16-byte vector), its face's key, its up vector, a flag
    /// byte: its size.
    pub point_size: u64,
    /// In a point: its face's packed key (u64, -1 for none: looked for by the search).
    pub point_key: u64,
    /// In a point: its up vector (16 bytes).
    pub point_up: u64,
    /// In a point: a flag byte the navigator clears (set, the point's key is taken as its face, not looked for).
    pub point_flag: u64,
    /// The output's size (FindPathOutput, as the request allocates it).
    pub output_size: u64,
    /// In the output: the path, a Havok array of [`Self::path_point`]-byte points, the start first.
    pub output_path: u64,
    /// In the output: the search's results the constructor sets (iterations, path length, status), logged as read.
    pub output_results: u64,
    /// A path point's size (hkaiPath::PathPoint: its position, its normal, its edge's data, its section, its flags).
    pub path_point: u64,
}

/// [`Path`]'s rows, in its fields' order.
pub const PATH_ROWS: [Location; 14] = [
    Location::nav_worldCollection,
    Location::nav_inputSize,
    Location::nav_inputStart,
    Location::nav_inputGoals,
    Location::nav_inputSearch,
    Location::nav_inputIterations,
    Location::nav_pointSize,
    Location::nav_pointKey,
    Location::nav_pointUp,
    Location::nav_pointFlag,
    Location::nav_outputSize,
    Location::nav_outputPath,
    Location::nav_outputResults,
    Location::nav_pathPoint,
];

impl Path {
    /// This build's, from its rows: `Err` the names of those it gives no entry for (or whose entries overlap).
    pub fn of_build() -> Result<Self, Vec<&'static str>> {
        let [
            world_collection,
            input_size,
            input_start,
            input_goals,
            input_search,
            input_iterations,
            point_size,
            point_key,
            point_up,
            point_flag,
            output_size,
            output_path,
            output_results,
            path_point,
        ] = locations::fields(PATH_ROWS)?;
        let p = Self {
            world_collection,
            input_size,
            input_start,
            input_goals,
            input_search,
            input_iterations,
            point_size,
            point_key,
            point_up,
            point_flag,
            output_size,
            output_path,
            output_results,
            path_point,
        };
        // (what the search writes must fit where it is written: the start before the goals, the counts inside the
        // input, each point's fields inside the point)
        let fits = p.input_start + p.point_size <= p.input_goals
            && p.input_goals + 16 <= p.input_size
            && p.input_search + 8 <= p.input_size
            && p.input_iterations + 4 <= p.input_size
            && p.point_up + 16 <= p.point_size
            && p.point_key + 8 <= p.point_size
            && p.point_flag < p.point_size
            && p.output_path + 12 <= p.output_size
            && p.output_results + 16 <= p.output_size;
        if fits { Ok(p) } else { Err(PATH_ROWS.map(Location::name).to_vec()) }
    }
}

/// The up vector a point is given: the game's world is Y-up (the navigator's own up, `[navigator + 16]`; the input's
/// constructor leaves its start's zero, and no face is found along a zero up).
pub const UP: [f32; 4] = [0.0, 1.0, 0.0, 0.0];

/// A Havok array's capacity word's flag: its data is not the array's to free.
pub const ARRAY_DONT_FREE: u32 = 0x8000_0000;
