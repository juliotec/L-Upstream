//! A dynamic navmesh takes its actor's place even when the actor was placed before the navmesh was added
//! (nav.transformUnadded).
//!
//! An actor's DynamicNavMesh component holds its navmesh in a holder that the navmesh manager adds to its world on its
//! own update, a few frames after the actor asks: the add places the navmesh with the transform the holder holds then.
//! The component's transform update copies the actor's body transform into the holder, but drops it while the holder is
//! not yet added (its runtime index -1), and again while it was added only this update; a still actor runs that update
//! only in its first few frames. When each of those came before the navmesh was added and settled, the navmesh stayed
//! at the origin for the session: the carrier of a mod's map's walking mesh, which never moves, answered no query in about one
//! session of three. At the site, the drop of a not-yet-added holder's update is not taken: the update copies the body's
//! transform into the holder, the add places the navmesh with it, and the copy's own request (the transform set again)
//! is refused by the manager as a no-op while the holder is not added. The drop of a holder added only this update
//! stays as the game has it (the manager's add of it is then in flight). A moving actor's later updates are unchanged.

use game_sites::{SiteCx, SiteFn};

/// nav.transformUnadded (allow, the update's `b.eq` past it when the holder's runtime index is -1): never taken.
pub(crate) fn on_transform_unadded(_cx: &mut SiteCx<'_, '_>) -> i32 {
    0
}

/// This module's engine callbacks, by site (for `engine::install`).
pub(crate) const ENGINE_CALLBACKS: &[(&str, SiteFn)] = &[("nav.transformUnadded", on_transform_unadded)];
