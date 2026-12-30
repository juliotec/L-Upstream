//! Calls into the game for the mods' navmesh queries: the closest point on the navmesh to a position.
//!
//! They run on the navmesh manager's update job's thread, after its update (the `nav.updated` site), on the stack below
//! the request, which lies below the thread's own stack.

use crate::call::{self, Caller, GameCallError};
use crate::locations::Location;

/// The point on the navmesh closest to the request's (x0 the manager, x1 the request, x2 the point out, x3 0), running
/// on the stack at `sp`: w0 says whether one was found within its radius.
pub fn closest(caller: &mut impl Caller, sp: u64, manager: u64, request: u64, out: u64) -> Result<u64, GameCallError> {
    call::at_sp(caller, Location::nav_closest, sp, &[manager, request, out, 0])
}

/// A path search's input made by the game's constructor at `input` ([`crate::layout::nav::Path`]'s `input_size` bytes): every
/// default the game's own searches start from (its limits, no goal, no search buffers).
pub fn path_input(caller: &mut impl Caller, sp: u64, input: u64) -> Result<u64, GameCallError> {
    call::at_sp(caller, Location::nav_pathInput, sp, &[input])
}

/// A path search's output made by the game's constructor at `output` (allocated by [`alloc`]: it is reference
/// counted, and [`release`] deletes it).
pub fn path_output(caller: &mut impl Caller, sp: u64, output: u64) -> Result<u64, GameCallError> {
    call::at_sp(caller, Location::nav_pathOutput, sp, &[output])
}

/// Havok's path search over the navmesh (x0 the streaming collection, x1 the input, x2 the output).
pub fn find_path(
    caller: &mut impl Caller,
    sp: u64,
    collection: u64,
    input: u64,
    output: u64,
) -> Result<u64, GameCallError> {
    call::at_sp(caller, Location::nav_findPath, sp, &[collection, input, output])
}

/// A Havok object's reference released: its last deletes it (through its own allocator).
pub fn release(caller: &mut impl Caller, sp: u64, object: u64) -> Result<u64, GameCallError> {
    call::at_sp(caller, Location::nav_release, sp, &[object])
}

/// Havok's allocation of `*size_word` bytes, as the game's path request allocates its output: the allocator table's
/// first function (`table`, read from `Location::nav_allocator`), w0 0, x1 the size's word, w2 0. The block, or 0.
pub fn alloc(caller: &mut impl Caller, sp: u64, table: u64, size_word: u64) -> Result<u64, GameCallError> {
    let f = crate::mem::read::<u64>(table, 0).unwrap_or(0);
    let f = call::fixed(guest::GameFn(f), "Havok's allocator")?;
    Ok(caller.call_at(f, sp, &[0, size_word, 0])?)
}
