//! The pool the game makes its screens in is made larger while a mod may draw on the map (screens.poolSize,
//! screens.moduleHeap, screens.moduleHeapUse).
//!
//! The game makes every screen (the map, the pause menu's pages, the HUD, the save list) in one pool of 29,244 KB. With
//! the markers' room ([`crate::map::set_marker_room`]) the map screen takes 5,308 KB more of it. Beside another mod's
//! screens that could leave too little for the save list, which is made as it opens: the game wrote through a null
//! pointer (#4695). So the pool is made larger by the markers' part and [`SPARE`], and the UI module's heap, which
//! holds it, by as much: the game gives that heap 55,296 KB and has 5,569 of them left, too few for both.
//!
//! The pool is made as the game boots, before the mods start, so the mods' list says whether a mod may take the
//! markers' room ([`set_map_mod`]). The game's automatic memory total then grows by as much, so that no other heap has
//! less; in a total the player chose, the other heaps give the room. With none in the list, the game's sizes are kept,
//! and a map mod added while the game runs waits for the next start (`api::loader`).

use core::sync::atomic::{AtomicBool, Ordering};

use game_sites::{SiteCx, SiteFn};
use guest::GuestCtx;

use crate::layout::fixes::screens_pool as layout;
use crate::map::MAX_MARKERS_PER_PAGE;
use crate::mem;

/// What the map screen takes of the pool for the markers' room.
const MARKERS: u64 = MAX_MARKERS_PER_PAGE as u64 * layout::MARKER_BYTES;
/// The room made beside the markers', for what other mods add to the game's screens: a margin chosen, not measured (the
/// save list, the screen that found no room, takes 1,722 KB).
const SPARE: u64 = 8 << 20;

/// Whether a mod of the list may draw on the map.
static MAP_MOD: AtomicBool = AtomicBool::new(false);

/// Says whether a mod of the list may draw on the map: once, when the list is read, before the game's first instruction.
/// The game's automatic memory total grows by what its pool will.
pub fn set_map_mod(listed: bool) {
    MAP_MOD.store(listed, Ordering::Relaxed);
    host_sys::mem::grow_total(growth());
}

/// How much larger the pool is made in this run.
fn growth() -> u64 {
    growth_with(MAP_MOD.load(Ordering::Relaxed))
}

fn growth_with(map_mod: bool) -> u64 {
    if map_mod { MARKERS + SPARE } else { 0 }
}

/// The UI module heap's use as its budget is charged with it: as shipped, less the growth it holds. The module's first
/// heap, a small one made before the one with the pool, is charged as it is.
fn shipped_use(used: u64, growth: u64) -> u64 {
    if used > growth { used - growth } else { used }
}

/// Whether the module whose heap is made or charged at a site of f_83b7b340 is the UI's.
fn is_ui(g: &GuestCtx<'_>) -> bool {
    let mut name = [0; layout::UI.len()];
    mem::read_ptr(g.sp(), layout::MODULE_NAME).is_some_and(|at| mem::read_bytes(at, 0, &mut name))
        && name == *layout::UI
}

/// `screens.poolSize` (after the constant's `movk`): the pool made larger.
fn on_pool_size(cx: &mut SiteCx<'_, '_>) -> i32 {
    let growth = growth();
    if growth != 0 {
        let g = cx.guest();
        let size = g.x(layout::POOL_SIZE_REG);
        g.set_x(layout::POOL_SIZE_REG, size + growth);
        host_sys::log::info(&format!(
            "screens: a mod of the list may draw on the map: the screens' pool is made {} KB, the game's {} (#4695)",
            (size + growth) >> 10,
            size >> 10
        ));
    }
    0
}

/// `screens.moduleHeap` (before a module heap is made): the UI module's made larger by as much as the pool. A size of 0
/// asks for all its parent has, and stays.
fn on_module_heap(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let size = g.x(layout::MODULE_HEAP_REG);
    if size != 0 && is_ui(g) {
        g.set_x(layout::MODULE_HEAP_REG, size + growth());
    }
    0
}

/// `screens.moduleHeapUse` (before a module heap's use is taken off its budget): the UI module's as shipped.
fn on_module_heap_use(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    if is_ui(g) {
        let used = g.x(layout::MODULE_HEAP_REG);
        g.set_x(layout::MODULE_HEAP_REG, shipped_use(used, growth()));
    }
    0
}

/// This module's engine callbacks, by site (for `engine::install`).
pub(crate) const ENGINE_CALLBACKS: &[(&str, SiteFn)] = &[
    ("screens.poolSize", on_pool_size),
    ("screens.moduleHeap", on_module_heap),
    ("screens.moduleHeapUse", on_module_heap_use),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::run_site;
    use host_sys::fake;

    #[test]
    fn with_no_map_mod_the_games_sizes_are_kept() {
        assert_eq!(growth_with(false), 0);
        assert_eq!(shipped_use(0x308_feb0, 0), 0x308_feb0);
    }

    /// In an automatic total the heaps beside the UI module's lose nothing to the larger pool: the saves' pictures,
    /// which the save slots make in the same parent right after it, have the room they had (#3509).
    #[test]
    fn the_games_memory_total_grows_by_as_much_as_the_pool() {
        fake::reset();
        set_map_mod(true);
        assert_eq!(fake::total_grown(), growth());
        assert_eq!(growth(), 13_824_000);
    }

    /// The UI module's heap grows by as much as the pool in it and is charged as shipped, so its budget (55,296 KB,
    /// where a use past it ends the game) holds; another module's is left alone.
    #[test]
    fn the_ui_modules_heap_grows_with_the_pool_and_is_charged_as_shipped() {
        const STACK: u64 = 0x8000_1000;
        const NAME: u64 = 0x8000_2000;
        /// The UI module's budget, and what it uses of it as shipped: its first heap's, then the one with the pool.
        const BUDGET: u64 = 55_296 << 10;
        const FIRST: u64 = 0x1d0;
        const USED: u64 = 0x308_feb0;
        fake::reset();
        fake::map(STACK, 0x2000);
        fake::write_u64(STACK + layout::MODULE_NAME, NAME);
        set_map_mod(true);
        let run = |site: &str, module: &[u8], x0: u64| {
            fake::write(NAME, module);
            let mut regs = guest::Ctx::zeroed();
            (regs.x[0], regs.x[31]) = (x0, STACK);
            run_site(site, &mut regs);
            regs.x[0]
        };
        assert_eq!(run("screens.moduleHeap", b"UI\0", BUDGET), BUDGET + growth());
        assert_eq!(run("screens.moduleHeap", b"UI\0", 0), 0, "all its parent has");
        assert_eq!(run("screens.moduleHeapUse", b"UI\0", FIRST), FIRST);
        assert_eq!(run("screens.moduleHeapUse", b"UI\0", USED + growth()), USED);
        for other in [b"GameUI\0".as_slice(), b"UIx\0"] {
            assert_eq!(run("screens.moduleHeap", other, BUDGET), BUDGET);
            assert_eq!(run("screens.moduleHeapUse", other, USED + growth()), USED + growth());
        }
    }
}
