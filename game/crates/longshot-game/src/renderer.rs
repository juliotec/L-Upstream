//! The running game's own rendering, handed to the renderer (`game.h`'s `game_renderer`).

use game_renderers::of;

/// The running game's own rendering (its package's `renderer/`: `gpu/vk/game_renderer.h`), null when it has none. Any
/// thread; what it points at is static.
#[unsafe(no_mangle)]
pub extern "C" fn game_renderer() -> *const core::ffi::c_void {
    of(games::running().id.as_str()).map_or(core::ptr::null(), |r| core::ptr::from_ref(r).cast())
}
