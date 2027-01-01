//! The output size at its sites (games/oot/sites.toml's `output.*`): the Insert menu's Output resolution (the host's
//! `hos_output_size`, 2560 x 1440 as the game ships) in the window's and the frame's sizes, the 3D's largest size
//! scaled with it, and the render targets' GPU pool (`hos_rt_pool_size`, the host's policy with the sun shadows' room)
//! with the "Graphics" heap that holds it grown by as much. These were the builder's hand patches
//! (builder/crates/edits' `patches.rs`); each callback does what its patch's code did, over the same host values. The
//! native output's deferred rebuild (`output.nativeRebuild`) stays the host's C (host/nvn_native.c holds its state):
//! [`crate::engine`] installs it.
//!
//! Without the output's change (2560 x 1440 and the game's own pool), every callback leaves the game's values as they
//! are.

use game_sites::{SiteCx, SiteFn};

use crate::layout::output as layout;

/// The size the frame is drawn at.
fn output() -> (u32, u32) {
    frame_size(host_sys::features::output_size(), host_sys::info::wide_out(), host_sys::features::output_chosen())
}

/// The frame's size for the Output resolution `size`: the widescreen picture's (`wide`, 0 x 0 for none) where a size is
/// `chosen`, as a 16:9 size with the Aspect ratio at the monitor's shape draws that shape (2560 x 1440 on a 32:9 monitor:
/// 5120 x 1440). At its 16:9 size the frame was stretched across to the picture's shape. The game's own size keeps
/// its frame.
#[must_use]
pub fn frame_size(size: (u32, u32), wide: (u32, u32), chosen: bool) -> (u32, u32) {
    if chosen && wide.0 != 0 && wide.1 != 0 { wide } else { size }
}

/// The site where the render targets' pool is made.
const RT_POOL: &str = "output.rtPool";

/// The render targets' pool the running game ships with, in bytes; `None` for a game whose pool the host does not size
/// (its package places no `output.rtPool`).
#[must_use]
pub fn shipped_pool() -> Option<u64> {
    game_sites::placed(RT_POOL).then_some(layout::POOL)
}

/// How much the pool grows by for this output (wrapping as the patch's 64-bit subtract did).
fn growth() -> u64 {
    pool_growth(host_sys::features::rt_pool_size(layout::POOL))
}

/// `pool - POOL`: the pool's growth from the shipped size.
#[must_use]
pub fn pool_growth(pool: u64) -> u64 {
    pool.wrapping_sub(layout::POOL)
}

/// Whether the output differs from the shipped 2560 x 1440.
#[must_use]
pub fn resized(out: (u32, u32)) -> bool {
    out != layout::SHIPPED
}

/// The display size as nnMain's x8 holds it: the width, the height in the high 32 bits.
#[must_use]
pub fn window_size(out: (u32, u32)) -> u64 {
    u64::from(out.0) | u64::from(out.1) << 32
}

/// A size `v` of the shipped `shipped` scaled to the output's `out` (32-bit, as the game's registers: `v * out /
/// shipped`, the product wrapping).
#[must_use]
pub fn scaled(v: u32, out: u32, shipped: u32) -> u32 {
    v.wrapping_mul(out) / shipped
}

/// The 3D's largest size as a float constant's bits: 3/4 of the output's side (`(float)(uint64_t)(out * 3 / 4)`).
#[must_use]
pub fn three_quarters_bits(out: u32) -> u32 {
    ((out.wrapping_mul(3) / 4) as f32).to_bits()
}

/// The Graphics heap's size, grown by the pool's `growth`; any other module heap's as it is.
#[must_use]
pub fn graphics_heap(size: u64, growth: u64) -> u64 {
    if size == layout::GRAPHICS_HEAP || size == layout::GRAPHICS_HEAP_KEPT { size.wrapping_add(growth) } else { size }
}

/// A module heap's use as its budget (`budget`, the configured size) is charged with it: the Graphics heap's counts as
/// the shipped one (less the growth), when it is more than the growth.
#[must_use]
pub fn heap_use(budget: u64, used: u64, growth: u64) -> u64 {
    let graphics = budget == layout::GRAPHICS_HEAP || budget == layout::GRAPHICS_HEAP_KEPT;
    if graphics && used > growth { used - growth } else { used }
}

/// The heap made of what the Graphics heap can still give: its shipped size, the growth taken off when it has more.
#[must_use]
pub fn after_graphics_heap(size: u64, growth: u64) -> u64 {
    if size > growth { size - growth } else { size }
}

/// `output.windowSize` (after nnMain's movk): the output's size in the framework's create argument.
fn on_window_size(cx: &mut SiteCx<'_, '_>) -> i32 {
    cx.guest().set_x(layout::WINDOW_SIZE_REG, window_size(output()));
    0
}

/// `output.displayList` (after f_810a7b70 keeps its config): the docked size list's first entry the output's, when it
/// is the shipped 2560 wide and the output differs, and the handheld one's the same size as the docked.
fn on_display_list(cx: &mut SiteCx<'_, '_>) -> i32 {
    let out = output();
    let config = cx.guest().x(layout::DISPLAY_CONFIG_REG);
    if resized(out) && layout::DISPLAY_FIRST_WIDTH.read(config) == Some(layout::SHIPPED.0) {
        let _ = layout::DISPLAY_FIRST_WIDTH.write(config, out.0);
        let _ = layout::DISPLAY_FIRST_HEIGHT.write(config, out.1);
    }
    if layout::HANDHELD_FIRST.read(config) == Some(layout::HANDHELD_SHIPPED) {
        let _ = layout::HANDHELD_FIRST.write(config, window_size(out));
    }
    0
}

/// `output.displayMost` (after the ldp of the display's size): the console's own screen's is the docked display's.
fn on_display_most(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    if window_size((g.w(layout::MOST_WIDTH_REG), g.w(layout::MOST_HEIGHT_REG))) == layout::HANDHELD_SHIPPED {
        g.set_w(layout::MOST_WIDTH_REG, layout::DOCKED_MOST.0);
        g.set_w(layout::MOST_HEIGHT_REG, layout::DOCKED_MOST.1);
    }
    0
}

/// The 3D's largest size in a mode's parameters made the output's: the handheld one's (the console's screen) is the docked one's.
fn scene_size(size: (u32, u32), out: (u32, u32)) -> (u32, u32) {
    let (w, h) = if window_size(size) == layout::HANDHELD_SHIPPED { layout::SHIPPED } else { size };
    if resized(out) { (scaled(w, out.0, layout::SHIPPED.0), scaled(h, out.1, layout::SHIPPED.1)) } else { (w, h) }
}

/// `output.sceneSize` (after the ldp of BaseResolution): the 3D's largest size scaled with the output.
fn on_scene_size(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let (w, h) = scene_size((g.w(layout::SCENE_WIDTH_REG), g.w(layout::SCENE_HEIGHT_REG)), output());
    g.set_x(layout::SCENE_WIDTH_REG, u64::from(w));
    g.set_x(layout::SCENE_HEIGHT_REG, u64::from(h));
    0
}

/// `output.sceneWidth` (after `mov w8, #1920.0`): 3/4 of the output's width.
fn on_scene_width(cx: &mut SiteCx<'_, '_>) -> i32 {
    cx.guest().set_x(layout::SCENE_CONSTANT_REG, u64::from(three_quarters_bits(output().0)));
    0
}

/// `output.sceneHeight` (after `mov w8, #1080.0`): 3/4 of the output's height.
fn on_scene_height(cx: &mut SiteCx<'_, '_>) -> i32 {
    cx.guest().set_x(layout::SCENE_CONSTANT_REG, u64::from(three_quarters_bits(output().1)));
    0
}

/// `output.rtPool` (before the graphics config's pool is read): the host's pool for this output, where the config
/// holds the shipped one.
fn on_rt_pool(cx: &mut SiteCx<'_, '_>) -> i32 {
    let config = cx.guest().x(layout::POOL_CONFIG_REG);
    if layout::POOL_SIZE.read(config) == Some(layout::POOL) {
        let _ = layout::POOL_SIZE.write(config, host_sys::features::rt_pool_size(layout::POOL));
    }
    0
}

/// `output.graphicsHeap` (before a module heap is made): the Graphics heap grown by as much as the pool.
fn on_graphics_heap(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let size = g.x(layout::HEAP_SIZE_REG);
    if size == layout::GRAPHICS_HEAP || size == layout::GRAPHICS_HEAP_KEPT {
        g.set_x(layout::HEAP_SIZE_REG, graphics_heap(size, growth()));
    }
    0
}

/// `output.graphicsHeapUse` (before a module heap's use is taken off its budget): the Graphics heap's use as shipped.
fn on_graphics_heap_use(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let (budgets, index) = (g.x(layout::BUDGETS_REG), g.x(layout::BUDGET_INDEX_REG));
    let Some(budget) = crate::mem::read::<u64>(budgets.wrapping_add(index.wrapping_shl(3)), 0) else { return 0 };
    let used = g.x(layout::HEAP_SIZE_REG);
    g.set_x(layout::HEAP_SIZE_REG, heap_use(budget, used, growth()));
    0
}

/// `output.afterGraphicsHeap` (before the heap of what the Graphics heap can still give is made): its shipped size.
fn on_after_graphics_heap(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let size = g.x(layout::HEAP_SIZE_REG);
    g.set_x(layout::HEAP_SIZE_REG, after_graphics_heap(size, growth()));
    0
}

/// The output size's engine callbacks, by site (`output.nativeRebuild`, the host's C, is in [`crate::engine`]).
pub(crate) const ENGINE_CALLBACKS: &[(&str, SiteFn)] = &[
    ("output.windowSize", on_window_size),
    ("output.displayList", on_display_list),
    ("output.displayMost", on_display_most),
    ("output.sceneSize", on_scene_size),
    ("output.sceneWidth", on_scene_width),
    ("output.sceneHeight", on_scene_height),
    (RT_POOL, on_rt_pool),
    ("output.graphicsHeap", on_graphics_heap),
    ("output.graphicsHeapUse", on_graphics_heap_use),
    ("output.afterGraphicsHeap", on_after_graphics_heap),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_the_hands_the_3d_may_be_as_large_as_docked() {
        for size in [(1920, 1080), layout::SHIPPED] {
            assert_eq!(scene_size(size, layout::SHIPPED), layout::SHIPPED);
            assert_eq!(scene_size(size, (3840, 2160)), (3840, 2160));
            assert_eq!(scene_size(size, (1536, 864)), (1536, 864));
        }
        assert_eq!(scene_size((1280, 720), layout::SHIPPED), (1280, 720), "any other as the game has it");
    }

    #[test]
    fn the_shipped_output_changes_nothing() {
        assert!(!resized((2560, 1440)));
        assert!(resized((3840, 2160)) && resized((2560, 1080)));
        assert_eq!(window_size((2560, 1440)), 0x0000_05a0_0000_0a00, "nnMain's own mov and movk");
        assert_eq!(three_quarters_bits(2560), 1920.0f32.to_bits());
        assert_eq!(three_quarters_bits(1440), 1080.0f32.to_bits());
        assert_eq!(three_quarters_bits(2560), 0x44f0_0000, "the game's mov w8, #0x44f00000");
        assert_eq!(three_quarters_bits(1440), 0x4487_0000, "the game's mov w8, #0x44870000");
        // (the game's own pool: no growth, every heap as it is)
        let none = pool_growth(layout::POOL);
        assert_eq!(none, 0);
        for size in [layout::GRAPHICS_HEAP, layout::GRAPHICS_HEAP_KEPT, 0x100_0000] {
            assert_eq!(graphics_heap(size, none), size);
            assert_eq!(after_graphics_heap(size, none), size);
            assert_eq!(heap_use(layout::GRAPHICS_HEAP, size, none), size);
        }
    }

    #[test]
    fn a_4k_output_scales_the_3d_and_grows_the_graphics_heap_by_the_pool() {
        let out = (3840, 2160);
        assert_eq!(window_size(out), 2160 << 32 | 3840);
        // (BaseResolution, 3/4 of 2560 x 1440, to 3/4 of the output's)
        assert_eq!((scaled(1920, out.0, 2560), scaled(1080, out.1, 1440)), (2880, 1620));
        assert_eq!(three_quarters_bits(out.0), 2880.0f32.to_bits());
        // (32-bit, as the registers: the product wraps as the patch's multiply did)
        assert_eq!(scaled(u32::MAX, 2, 1), u32::MAX - 1);
        let grown = 900 << 20;
        let g = pool_growth(grown);
        assert_eq!(g, grown - layout::POOL);
        assert_eq!(graphics_heap(layout::GRAPHICS_HEAP, g), layout::GRAPHICS_HEAP + g);
        assert_eq!(graphics_heap(layout::GRAPHICS_HEAP_KEPT, g), layout::GRAPHICS_HEAP_KEPT + g);
        assert_eq!(graphics_heap(0x1000, g), 0x1000, "another module's heap");
        // (the Graphics heap's use charged as shipped; another module's, or a use below the growth, as it is)
        assert_eq!(heap_use(layout::GRAPHICS_HEAP_KEPT, g + 5, g), 5);
        assert_eq!(heap_use(layout::GRAPHICS_HEAP, g, g), g);
        assert_eq!(heap_use(0x1000, g + 5, g), g + 5);
        assert_eq!(after_graphics_heap(g + 7, g), 7);
        assert_eq!(after_graphics_heap(g, g), g);
    }

    #[test]
    fn only_a_game_whose_package_places_the_pool_s_site_has_one_to_size() {
        host_sys::fake::reset();
        host_sys::fake::set_build("fake", crate::layout::queries::BUILD);
        assert_eq!(shipped_pool(), Some(0x1310_0000));
        host_sys::fake::set_build("fake", "another build");
        assert_eq!(shipped_pool(), None);
    }

    #[test]
    fn a_chosen_16_9_size_draws_the_monitors_shape() {
        assert_eq!(frame_size((2560, 1440), (5120, 1440), true), (5120, 1440), "32:9");
        assert_eq!(frame_size((1920, 1080), (2584, 1080), true), (2584, 1080), "21:9");
        assert_eq!(frame_size((2560, 1440), (0, 0), true), (2560, 1440), "a 16:9 picture");
        assert_eq!(frame_size((2560, 1440), (5120, 1440), false), (2560, 1440), "the game's own size");
    }

    #[test]
    fn every_callback_names_a_site() {
        for (site, _) in ENGINE_CALLBACKS {
            assert!(game_sites::SiteId::by_name(site).is_some(), "{site}");
        }
        assert!(game_sites::SiteId::by_name("output.nativeRebuild").is_some());
        assert!(game_sites::SiteId::by_name("hud.screenUpdate").is_none(), "a wrap site has no flag or slot");
    }
}
