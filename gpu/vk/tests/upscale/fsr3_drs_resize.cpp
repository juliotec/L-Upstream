// FSR 3.1's resources (vk_fsr3.cpp prepare, prepare_sizes, upscale) with Dynamic Resolution Scaling: made once at the
// largest render size, so a resize within it allocates and drops nothing; small images get only legal mip levels and
// still every pyramid binding. The real functions over spied Vulkan calls.
#include "check.h"
#include "std_all.h"
#include <cfloat>
#include <initializer_list>
#include <utility>
#define VK_NO_PROTOTYPES
#define VK_USE_64_BIT_PTR_DEFINES 0
#include <vulkan/vulkan.h>

using VmaAllocation = void*;

static int checks = 0, failures = 0;
#define EXPECT(cond) do { \
    checks++; \
    if (!(cond)) { \
        failures++; \
        std::fprintf(stderr, "FAIL fsr3_drs_resize line %d: %s\n", __LINE__, #cond); \
    } \
} while (0)

namespace mkwvk {
struct Options { int resolution = 0; };   // (settings/options.h: 0 is Render resolution = Auto, else a fixed share of the output)
static Options opts;
static bool render_resolution_auto() { return opts.resolution == 0; }

namespace fsr3 {

struct Camera {
    float device_to_view_depth[4]{1.0f, 0.0f, 0.0f, 0.0f};
    float tan_half_fov_x = 0.5f;
};

struct Inputs {
    VkImageView color = VK_NULL_HANDLE;
    VkImageView depth = VK_NULL_HANDLE;
    VkImageView motion = VK_NULL_HANDLE;
    VkImageView reactive = VK_NULL_HANDLE;
    VkImageView output = VK_NULL_HANDLE;
    uint32_t render_width = 0, render_height = 0;
    uint32_t upscale_width = 0, upscale_height = 0;
    float jitter[2]{0.0f, 0.0f};
    float motion_scale[2]{1.0f, 1.0f};
    uint32_t jitter_phases = 8;
    float frame_time_ms = 16.667f;
    bool reset = false;
    bool use_prepared_sizes = false;
    VkFormat output_format = VK_FORMAT_UNDEFINED;
    Camera camera{};
};

static bool supported() { return true; }
static VkFormat default_output_format() { return VK_FORMAT_B10G11R11_UFLOAT_PACK32; }
static void logf(const char*, ...) {}
static void temporal_later(std::function<void()>) {}

struct UniformBinding {
    VkBuffer buffer = VK_NULL_HANDLE;
    VkDeviceSize offset = 0;
    VkDeviceSize size = 0;
    explicit operator bool() const { return buffer != VK_NULL_HANDLE; }
};
struct UniformUpload {
    UniformBinding binding;
    VmaAllocation memory = nullptr;
    uint8_t* mapped = nullptr;
};

static uint8_t g_uniform_mem[4096];
static UniformUpload uniform_upload(VkDeviceSize sz) {
    UniformUpload u{};
    u.binding.buffer = (VkBuffer)(uintptr_t)0x9000;
    u.binding.offset = 0;
    u.binding.size = sz;
    u.mapped = g_uniform_mem;
    return u;
}
static void flush_mapped_range(VmaAllocation, VkDeviceSize, VkDeviceSize) {}

namespace {
enum PassId : size_t {
    P_PREPARE_INPUTS,
    P_PREPARE_INPUTS_LDS,
    P_LUMA_PYRAMID,
    P_LUMA_PYRAMID_NOWAVE,
    P_SHADING_CHANGE_PYRAMID,
    P_SHADING_CHANGE_PYRAMID_NOWAVE,
    P_SHADING_CHANGE,
    P_PREPARE_REACTIVITY,
    P_PREPARE_REACTIVITY_NO_REACTIVE,
    P_LUMA_INSTABILITY,
    P_ACCUMULATE,
    P_ACCUMULATE_FP16,
    kPassCount
};
static constexpr int PASSES[kPassCount]{0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11};
static bool g_want_accum_fp16 = false;
static bool g_fail_accum_fp16 = false;
static size_t g_last_accum_pass = 0;
constexpr uint32_t kSpdStoredMips = 6;
constexpr VkImageSubresourceRange ALL_LEVELS{VK_IMAGE_ASPECT_COLOR_BIT, 0, VK_REMAINING_MIP_LEVELS, 0, 1};
#include "cut/fsr3_drs_pipeline.inc"
;
#include "cut/fsr3_drs_image.inc"
;
#include "cut/fsr3_drs_constants.inc"
;
#include "cut/fsr3_drs_spd_constants.inc"
;
#include "cut/fsr3_drs_resource.inc"
;
#include "cut/fsr3_drs_state.inc"
;

static State g;
static uint64_t next_img_id = 0x1000;
struct AllocEvent { Image* slot; uint32_t w, h, levels; VkFormat fmt; };
static std::vector<AllocEvent> allocs;
static std::vector<Image*> drops;
static std::vector<VkImage> barrier_images;
static std::vector<VkImage> cleared_images;
static int clear_calls = 0;
static int lut_copies = 0;
static int dispatch_passes = 0;
static std::vector<size_t> dispatched;
static bool test_sec_fast = true;
static bool sec_fast() { return test_sec_fast; }
static int fail_alloc_at = -1;
static int alloc_counter = 0;

static void reset_spies() {
    allocs.clear();
    drops.clear();
    barrier_images.clear();
    cleared_images.clear();
    clear_calls = 0;
    lut_copies = 0;
    dispatch_passes = 0;
    dispatched.clear();
    fail_alloc_at = -1;
    alloc_counter = 0;
}

static void make_uniform_layout() {
    g.slot_fsr = 256;
    g.slot_spd = 256;
    g.frame_stride = 1024;
}
static bool make_samplers() { return true; }
static bool make_pipeline(Pipeline& p, int pass_id) {
    if (g_fail_accum_fp16 && pass_id == (int)P_ACCUMULATE_FP16) return false;
    p.pipeline = (VkPipeline)(uintptr_t)0x6000;
    return true;
}
static bool accum_fp16_wanted() { return g_want_accum_fp16; }
static void free_dead() {}

static void drop_image(Image& t) {
    if (t.image) drops.push_back(&t);
    t = Image{};
}

static bool make_image(Image& t, VkFormat fmt, uint32_t w, uint32_t h, uint32_t levels = 1) {
    drop_image(t);
    if (fail_alloc_at >= 0 && alloc_counter++ == fail_alloc_at) return false;
    t.image = (VkImage)(uintptr_t)(next_img_id += 0x10);
    t.view = (VkImageView)(uintptr_t)(next_img_id + 1);
    t.width = std::max(1u, w), t.height = std::max(1u, h), t.level_count = std::max(1u, levels), t.format = fmt;
    t.levels.clear();
    if (t.level_count > 1) {
        for (uint32_t l = 0; l < t.level_count; l++)
            t.levels.push_back((VkImageView)(uintptr_t)(next_img_id + 2 + l));
    }
    allocs.push_back({&t, t.width, t.height, t.level_count, fmt});
    return true;
}

static void memory_barrier(VkCommandBuffer, VkPipelineStageFlags2, VkAccessFlags2, VkPipelineStageFlags2, VkAccessFlags2) {}
static void record_pass(VkCommandBuffer, size_t pass, const Resource*, size_t, uint32_t, uint32_t) {
    EXPECT(g.passes[pass].pipeline != VK_NULL_HANDLE);
    dispatch_passes++;
    dispatched.push_back(pass);
    if (pass == P_ACCUMULATE || pass == P_ACCUMULATE_FP16) g_last_accum_pass = pass;
}
static void vkCmdPipelineBarrier2(VkCommandBuffer, const VkDependencyInfo* di) {
    for (uint32_t i = 0; i < di->imageMemoryBarrierCount; i++)
        barrier_images.push_back(di->pImageMemoryBarriers[i].image);
}
static void vkCmdClearColorImage(VkCommandBuffer, VkImage image, VkImageLayout, const VkClearColorValue*, uint32_t,
                                 const VkImageSubresourceRange*) {
    cleared_images.push_back(image);
    clear_calls++;
}
static void vkCmdCopyBufferToImage(VkCommandBuffer, VkBuffer, VkImage, VkImageLayout, uint32_t, const VkBufferImageCopy*) {
    lut_copies++;
}
#include "cut/fsr3_drs_prepare.inc"
}   // namespace
#include "cut/fsr3_drs_upscale.inc"

}   // namespace fsr3
}   // namespace mkwvk

using namespace mkwvk::fsr3;
using mkwvk::opts;

static Inputs make_inputs(uint32_t rw, uint32_t rh, uint32_t uw, uint32_t uh, bool reset = false) {
    Inputs in{};
    in.color = (VkImageView)(uintptr_t)0xA001;
    in.depth = (VkImageView)(uintptr_t)0xA002;
    in.motion = (VkImageView)(uintptr_t)0xA003;
    in.render_width = rw, in.render_height = rh;
    in.upscale_width = uw, in.upscale_height = uh;
    in.reset = reset;
    return in;
}

TEST_CASE("FSR 3.1's resources at the largest render size: a resize within it makes none, legal mips, every binding") {
    const VkCommandBuffer cmd = (VkCommandBuffer)(uintptr_t)1;

    // 1. Initial prepare at 1280x720 -> 1920x1080 allocates once at max_render_size = 1920x1080 and returns 2.
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);
    EXPECT(allocs.size() == 22);
    EXPECT(g.accumulation[0].width == 1920 && g.accumulation[0].height == 1080);
    EXPECT(g.dilated_motion_vectors.width == 1920 && g.dilated_motion_vectors.height == 1080);
    EXPECT(g.shading_change.width == 960 && g.shading_change.height == 540);
    EXPECT(g.output.width == 1920 && g.output.height == 1080);

    // First upscale records initial layout transitions + LUT upload and sets frame_index = 0.
    reset_spies();
    EXPECT(upscale(cmd, make_inputs(1280, 720, 1920, 1080)));
    EXPECT(allocs.size() == 0 && drops.size() == 0);
    EXPECT(barrier_images.size() == 22);
    EXPECT(lut_copies == 1);
    EXPECT(dispatch_passes == 7);
    EXPECT(clear_calls == 27);   // 22 first-frame + previous_nearest_depth + spd_atomic + 2 reset + spd_atomic between pyramids
    EXPECT(std::count(cleared_images.begin(), cleared_images.end(), g.spd_mips.image) == 1);
    EXPECT(!g.first_evaluation && g.lut_uploaded);
    {
        Constants k{};
        std::memcpy(&k, g_uniform_mem, sizeof k);
        EXPECT(k.render_size[0] == 1280 && k.render_size[1] == 720);
        EXPECT(k.previous_render_size[0] == 1280 && k.previous_render_size[1] == 720);
        EXPECT(k.max_render_size[0] == 1920 && k.max_render_size[1] == 1080);
        EXPECT(k.frame_index == 0.0f);
    }
    const VkImage keep_accum0 = g.accumulation[0].image;
    const VkImage keep_out = g.output.image;
    const uint32_t parity_after_f0 = g.parity;

    // 2. DRS step UP 1280x720 -> 1440x810 within 1920x1080: NO reallocation, NO history reset, prepare_sizes == 1.
    reset_spies();
    EXPECT(prepare_sizes(1440, 810, 1920, 1080) == 1);
    EXPECT(allocs.size() == 0 && drops.size() == 0);
    EXPECT(!g.first_evaluation && g.lut_uploaded && g.parity == parity_after_f0);
    EXPECT(g.accumulation[0].image == keep_accum0 && g.output.image == keep_out);
    EXPECT(upscale(cmd, make_inputs(1440, 810, 1920, 1080)));
    EXPECT(allocs.size() == 0 && drops.size() == 0);
    EXPECT(barrier_images.size() == 0 && lut_copies == 0);
    EXPECT(dispatch_passes == 7 && clear_calls == 3);   // sec_fast skips spd_mips clear on step-up
    EXPECT(std::count(cleared_images.begin(), cleared_images.end(), g.spd_mips.image) == 0);
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_INPUTS_LDS) != dispatched.end());
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_REACTIVITY_NO_REACTIVE) != dispatched.end());
    {
        Constants k{};
        std::memcpy(&k, g_uniform_mem, sizeof k);
        EXPECT(k.render_size[0] == 1440 && k.render_size[1] == 810);
        EXPECT(k.previous_render_size[0] == 1280 && k.previous_render_size[1] == 720);
        EXPECT(k.max_render_size[0] == 1920 && k.max_render_size[1] == 1080);
        EXPECT(k.frame_index == 1.0f);
    }

    // 3. DRS step UP to 100% (1920x1080) and step DOWN to 58% (1114x626): still 0 allocs, 0 drops, history intact.
    // The step-down clears spd_mips once so luma_pyramid's unbounded mip-5 tail reads never see stale texels;
    // the next frame at the same reduced size skips the spd_mips clear again.
    reset_spies();
    EXPECT(prepare_sizes(1920, 1080, 1920, 1080) == 1);
    EXPECT(upscale(cmd, make_inputs(1920, 1080, 1920, 1080)));
    EXPECT(clear_calls == 3);
    reset_spies();
    EXPECT(prepare_sizes(1114, 626, 1920, 1080) == 1);
    EXPECT(upscale(cmd, make_inputs(1114, 626, 1920, 1080)));
    EXPECT(clear_calls == 4);
    EXPECT(std::count(cleared_images.begin(), cleared_images.end(), g.spd_mips.image) == 1);
    EXPECT(allocs.size() == 0 && drops.size() == 0);
    EXPECT(barrier_images.size() == 0 && lut_copies == 0);
    {
        Constants k{};
        std::memcpy(&k, g_uniform_mem, sizeof k);
        EXPECT(k.render_size[0] == 1114 && k.render_size[1] == 626);
        EXPECT(k.previous_render_size[0] == 1920 && k.previous_render_size[1] == 1080);
        EXPECT(k.max_render_size[0] == 1920 && k.max_render_size[1] == 1080);
        EXPECT(k.frame_index == 3.0f);
    }
    reset_spies();
    EXPECT(upscale(cmd, make_inputs(1114, 626, 1920, 1080)));
    EXPECT(clear_calls == 3);
    EXPECT(std::count(cleared_images.begin(), cleared_images.end(), g.spd_mips.image) == 0);
    // Single-axis shrink (spd_x down 18 -> 16 while spd_y up 10 -> 12) must still clear spd_mips.
    reset_spies();
    EXPECT(prepare_sizes(1024, 768, 1920, 1080) == 1);
    EXPECT(upscale(cmd, make_inputs(1024, 768, 1920, 1080)));
    EXPECT(clear_calls == 4);
    EXPECT(std::count(cleared_images.begin(), cleared_images.end(), g.spd_mips.image) == 1);
    // 3b. With a reactive mask bound, sec_fast auto-falls back to stock prepare_reactivity.
    reset_spies();
    Inputs with_reactive = make_inputs(1024, 768, 1920, 1080);
    with_reactive.reactive = (VkImageView)(uintptr_t)0xA004;
    EXPECT(upscale(cmd, with_reactive));
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_INPUTS_LDS) != dispatched.end());
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_REACTIVITY) != dispatched.end());
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_REACTIVITY_NO_REACTIVE) == dispatched.end());
    // 3c. Escape hatch (RX_VK_FSR3_SEC_FAST=0) on a fresh prepare(): builds stock passes and clears spd_mips every frame.
    test_sec_fast = false;
    g.tried = false;
    g.ok = false;
    for (Pipeline& p : g.passes) p = Pipeline{};
    reset_spies();
    EXPECT(prepare_sizes(1024, 768, 1920, 1080) == 1);
    EXPECT(g.passes[P_PREPARE_INPUTS].pipeline != VK_NULL_HANDLE);
    EXPECT(g.passes[P_PREPARE_REACTIVITY].pipeline != VK_NULL_HANDLE);
    EXPECT(g.passes[P_PREPARE_INPUTS_LDS].pipeline == VK_NULL_HANDLE);
    EXPECT(g.passes[P_PREPARE_REACTIVITY_NO_REACTIVE].pipeline == VK_NULL_HANDLE);
    EXPECT(upscale(cmd, make_inputs(1024, 768, 1920, 1080)));
    EXPECT(clear_calls == 4);
    EXPECT(std::count(cleared_images.begin(), cleared_images.end(), g.spd_mips.image) == 1);
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_INPUTS) != dispatched.end());
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_REACTIVITY) != dispatched.end());
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_INPUTS_LDS) == dispatched.end());
    EXPECT(std::find(dispatched.begin(), dispatched.end(), P_PREPARE_REACTIVITY_NO_REACTIVE) == dispatched.end());
    test_sec_fast = true;
    g.tried = false;
    g.ok = false;
    for (Pipeline& p : g.passes) p = Pipeline{};

    // 4. Upscale size change (1920x1080 -> 2560x1440) MUST rebuild all 22 images and reset history.
    reset_spies();
    EXPECT(prepare_sizes(1715, 965, 2560, 1440) == 2);
    EXPECT(allocs.size() == 22 && drops.size() == 22);
    EXPECT(g.first_evaluation && !g.lut_uploaded && g.parity == 0);
    EXPECT(g.accumulation[0].width == 2560 && g.accumulation[0].height == 1440);
    EXPECT(g.output.width == 2560 && g.output.height == 1440);

    // 5. Supersampling edge case (render_size > upscale_size) rebuilds with max_render_size >= render_size.
    reset_spies();
    EXPECT(prepare_sizes(2560, 1440, 1920, 1080) == 2);
    EXPECT(allocs.size() == 22);
    EXPECT(g.accumulation[0].width == 2560 && g.accumulation[0].height == 1440);
    EXPECT(g.output.width == 1920 && g.output.height == 1080);

    // 6. Partial allocation failure cleans up all images and returns 0.
    reset_spies();
    fail_alloc_at = 5;
    EXPECT(prepare_sizes(1920, 1080, 3840, 2160) == 0);
    EXPECT(g.render_width == 0 && g.render_height == 0 && g.upscale_width == 0 && g.upscale_height == 0);
    EXPECT(g.max_render_width == 0 && g.max_render_height == 0);
    for (const Image* t : all_images()) EXPECT(t->image == VK_NULL_HANDLE);

    // 7. release() lets every image go and zeroes the cached sizes (render, max render and upscale).
    release();
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);
    EXPECT(max_render_width() == 1920 && max_render_height() == 1080);
    reset_spies();
    release();
    EXPECT(drops.size() == 22);
    EXPECT(g.render_width == 0 && g.render_height == 0 && g.upscale_width == 0 && g.upscale_height == 0);
    EXPECT(g.max_render_width == 0 && g.max_render_height == 0);
    EXPECT(max_render_width() == 0 && max_render_height() == 0);
    for (const Image* t : all_images()) EXPECT(t->image == VK_NULL_HANDLE);

    // 8. A fixed render scale (Render resolution is not Auto) makes the images at the render size alone: 1280x720, not the
    // output size, and a size change makes them again.
    opts.resolution = 1;
    EXPECT(!dynamic_render_size());
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);
    EXPECT(allocs.size() == 22);
    EXPECT(g.max_render_width == 1280 && g.max_render_height == 720);
    EXPECT(g.accumulation[0].width == 1280 && g.accumulation[0].height == 720);
    EXPECT(g.dilated_motion_vectors.width == 1280 && g.dilated_motion_vectors.height == 720);
    EXPECT(g.shading_change.width == 640 && g.shading_change.height == 360);
    EXPECT(g.spd_mips.level_count == 6);
    EXPECT(g.internal_upscaled[0].width == 1920 && g.internal_upscaled[0].height == 1080);
    EXPECT(g.output.width == 1920 && g.output.height == 1080);
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 1);
    EXPECT(allocs.size() == 0 && drops.size() == 0);
    EXPECT(upscale(cmd, make_inputs(1280, 720, 1920, 1080)));
    {
        Constants k{};
        std::memcpy(&k, g_uniform_mem, sizeof k);
        EXPECT(k.render_size[0] == 1280 && k.render_size[1] == 720);
        EXPECT(k.max_render_size[0] == 1280 && k.max_render_size[1] == 720);
    }
    reset_spies();
    EXPECT(prepare_sizes(1440, 810, 1920, 1080) == 2);   // (a fixed row picked another scale: not a dynamic step)
    EXPECT(allocs.size() == 22 && drops.size() == 22);
    EXPECT(g.max_render_width == 1440 && g.max_render_height == 810);

    // 9. Auto -> fixed gives back the larger images straight away, and fixed -> Auto makes them as large as a step can reach.
    release();
    opts.resolution = 0;
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);
    EXPECT(g.max_render_width == 1920 && g.max_render_height == 1080);
    EXPECT(g.accumulation[0].width == 1920 && g.accumulation[0].height == 1080);
    opts.resolution = 1;
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);   // (the same render size, but the images are Auto-sized: made again)
    EXPECT(allocs.size() == 22 && drops.size() == 22);
    EXPECT(g.max_render_width == 1280 && g.max_render_height == 720);
    EXPECT(g.accumulation[0].width == 1280 && g.accumulation[0].height == 720);
    EXPECT(g.output.width == 1920 && g.output.height == 1080);
    opts.resolution = 0;
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);   // (grow immediately on entering Auto)
    EXPECT(allocs.size() == 22 && drops.size() == 22);
    EXPECT(g.max_render_width == 1920 && g.max_render_height == 1080);
    reset_spies();
    EXPECT(prepare_sizes(1440, 810, 1920, 1080) == 1);
    EXPECT(prepare_sizes(1114, 626, 1920, 1080) == 1);
    EXPECT(prepare_sizes(1920, 1080, 1920, 1080) == 1);
    EXPECT(allocs.size() == 0 && drops.size() == 0);

    // A menu change between chain preparation and evaluation applies on the next preparation, not mid-frame.
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 1);
    opts.resolution = 1;
    reset_spies();
    Inputs prepared = make_inputs(1280, 720, 1920, 1080);
    prepared.use_prepared_sizes = true;
    EXPECT(upscale(cmd, prepared));
    EXPECT(allocs.empty() && drops.empty());
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);

    // 10. Non-direct RGBA16F chain_evaluate after prepare_sizes (req_out_fmt=UNDEFINED) must not thrash across frames.
    release();
    opts.resolution = 0;
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 2);
    EXPECT(g.output.format == VK_FORMAT_B10G11R11_UFLOAT_PACK32);
    Inputs nondirect_hdr = make_inputs(1280, 720, 1920, 1080);
    nondirect_hdr.use_prepared_sizes = true;
    nondirect_hdr.output_format = VK_FORMAT_R16G16B16A16_SFLOAT;
    reset_spies();
    EXPECT(upscale(cmd, nondirect_hdr));
    EXPECT(g.output.format == VK_FORMAT_R16G16B16A16_SFLOAT && allocs.size() == 22 && drops.size() == 22);
    // Subsequent frames: prepare_sizes() preserves g.output.format (RGBA16F), and upscale() does 0 reallocations.
    reset_spies();
    EXPECT(prepare_sizes(1280, 720, 1920, 1080) == 1);
    EXPECT(upscale(cmd, nondirect_hdr));
    EXPECT(allocs.empty() && drops.empty() && !g.first_evaluation && g.output.format == VK_FORMAT_R16G16B16A16_SFLOAT);

    // Small images have only legal mip levels and still supply every pyramid binding.
    release();
    reset_spies();
    EXPECT(prepare_sizes(2, 2, 2, 2) == 2);
    EXPECT(g.spd_mips.level_count == 1);
    EXPECT(upscale(cmd, make_inputs(2, 2, 2, 2)));

    CAPTURE(checks);
    CHECK(failures == 0);
}

TEST_CASE("FSR 3.1 accumulate_fp16 gate, selection and FP32 fallback") {
    // Verify the exact capability + switch predicate across all (float16, int16) pairs and env_on=false.
    CHECK(!accum_fp16_allowed(true, false, false));
    CHECK(!accum_fp16_allowed(true, true, false));
    CHECK(!accum_fp16_allowed(true, false, true));
    CHECK(accum_fp16_allowed(true, true, true));
    CHECK(!accum_fp16_allowed(false, true, true));

    const VkCommandBuffer cmd = (VkCommandBuffer)(uintptr_t)1;
    // Reset pipeline init state via a fresh pass run for each case: off, on, and on with pipeline failure fallback.
    struct Case { bool want; bool fail_fp16; bool expect_fp16; size_t expect_pass; };
    const Case cases[] = {
        {false, false, false, P_ACCUMULATE},
        {true, false, true, P_ACCUMULATE_FP16},
        {true, true, false, P_ACCUMULATE},
    };
    for (const Case& c : cases) {
        release();
        g = State{};
        g_want_accum_fp16 = c.want;
        g_fail_accum_fp16 = c.fail_fp16;
        g_last_accum_pass = 0;
        reset_spies();
        REQUIRE(prepare_sizes(1280, 720, 1920, 1080) == 2);
        CHECK(g.accum_fp16 == c.expect_fp16);
        CHECK(g.passes[P_ACCUMULATE].pipeline == (c.expect_pass == P_ACCUMULATE ? (VkPipeline)(uintptr_t)0x6000 : VK_NULL_HANDLE));
        CHECK(g.passes[P_ACCUMULATE_FP16].pipeline == (c.expect_pass == P_ACCUMULATE_FP16 ? (VkPipeline)(uintptr_t)0x6000 : VK_NULL_HANDLE));
        REQUIRE(upscale(cmd, make_inputs(1280, 720, 1920, 1080)));
        CHECK(g_last_accum_pass == c.expect_pass);
    }
    g_want_accum_fp16 = false;
    g_fail_accum_fp16 = false;
}
