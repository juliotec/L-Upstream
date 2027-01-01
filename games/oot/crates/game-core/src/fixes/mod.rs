//! The core fixes: what the game needs to run correctly on a PC. Always on (game/DESIGN.md, "Core and system mods").
//!
//! - [`heap_retry`]: the OptimizeChangeBank thread's allocations tried again in their heap's parents when it is full
//!   (heap.gpuAlloc*, heap.cpuAlloc*, heap.object*, heap.block*), the rest of a build handed to the parent that had
//!   room (heap.restOwn, heap.restEnd).
//! - [`barrier`]: the game's job barriers wait for their masks to move instead of sleeping 20 us (barrier.*).
//! - [`high_fps`]: the per-frame steps kept right above 60 fps, and the cloth's time below it (the sound job and the
//!   music, the solver's steps, a horse's jump, a moving floor's carry, Link's driven body, a jump's takeoff, the
//!   cloth, a song's notes, the steering rate). It also holds what every fix shares: the switches' rule, the
//!   `SpinCell` the sites' multi-word state is kept in, and the clock that follows an input recording.
//! - [`damaged_files`]: the three textures an incomplete dump damages, read from a whole stand-in.
//! - [`tex_compact`]: the texture heap's compaction asked for once a second, not every frame (texture.compactAsk).
//! - [`ocb_hold`]: the neighbouring map the preload thread loads, held while the game's choice only flickers
//!   (preload.choice); its hold is a setting the API sets.
//! - [`box_light`]: a box light taken again from its pool starts neutral, not with the last owner's size and dimming
//!   (light.boxAcquired).
//! - [`owned_horse`]: a held owned horse whose copy was torn down released before the scene load waits on it
//!   (owned.horseWait; the load that waited for ever after child Link registered young Epona).
//! - [`sound_queue`]: the sound stop queue's adder run under the queue's own mutex, which the game's adder leaves
//!   out (sound.stopQueueAdd, a wrap; the crash entering adult Lost Woods).
//! - [`navmesh_place`]: a dynamic navmesh takes its actor's place even when the actor was placed before the navmesh
//!   was added (nav.transformUnadded; a mod's map's walking mesh that answered no query for a session).
//! - [`text_flags`]: the list of a frame's text flag changes made longer (flags.textSetUp, flags.update; the crash after
//!   the Trial of the Hero).
//! - [`screens_pool`]: the pool the game makes its screens in made larger by the map markers' room and a spare
//!   (screens.poolSize, screens.moduleHeap*; the crash as the save list opens with a map mod).
//!
//! Each module's engine callbacks are listed in its `ENGINE_CALLBACKS` (site name, callback), for `engine::install`.
//! Most of their sites are outcome sites on the game's worker threads, reached at high rates: their paths allocate
//! nothing and take no OS lock.

pub mod barrier;
pub mod box_light;
pub mod damaged_files;
pub mod heap_retry;
pub mod high_fps;
pub mod navmesh_place;
pub mod ocb_hold;
pub mod owned_horse;
pub mod screens_pool;
pub mod sound_queue;
pub mod tex_compact;
pub mod text_flags;
