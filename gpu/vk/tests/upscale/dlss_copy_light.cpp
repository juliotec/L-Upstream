// What an evaluation of a game's own DLSS becomes (vk_xfer.cpp eval_dlss, cut): the engine's picture first; else a scaled copy,
// which hands on light where the game reads the colour as sRGB and takes light from the output, whatever else is missing: a copy
// of the bytes there is encoded twice, a washed-out picture. And which takes the texels as the format they are in now, not as the
// one their image was made for: a game turned to HDR while it ran was noise.
#include <vulkan/vulkan_core.h>
#include "check.h"
#include "std_all.h"

namespace {
struct Texture {
    uint32_t id = 1;
    VkFormat format, read;   // (what its image was made for, and what its view reads)
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    uint32_t width = 64, height = 32, skip = 0, level = 0, layer = 0;   // (level, layer: what its view selects)
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkSampleCountFlagBits samples = VK_SAMPLE_COUNT_1_BIT;
    bool bc = false;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_SAMPLED_BIT;
};
using nvn_tex = Texture;
struct nvn_view {};
struct NVNcopyRegion {};
struct nvn_p_copy_tt {
    nvn_tex *src, *dst;
    nvn_view sv, dv;
    uint8_t has_sv, has_dv;
    NVNcopyRegion sr, dr;
};
struct nvn_p_dlss {
    nvn_p_copy_tt copy;
    nvn_tex *motion, *depth, *mask;
    nvn_view mv, dpv, maskv;
    uint8_t has_mv, has_dpv, has_maskv;
    int32_t depth_base[2], motion_base[2], mask_base[2];
    float jitter[2], motion_scale[2];
    int32_t flags, reset;
};
struct NvnState {};
struct Sub {
    Texture* tex;
    uint32_t level, layer, w, h;
    int32_t x, y;
};
struct TemporalGiven {
    Texture *color = nullptr, *depth = nullptr, *motion = nullptr, *output = nullptr;
    const Texture* mask = nullptr;
    VkImageView motion_view = VK_NULL_HANDLE, mask_view = VK_NULL_HANDLE;
    int32_t color_base[2]{}, depth_base[2]{}, motion_base[2]{}, mask_base[2]{}, output_base[2]{};
    uint32_t render_w = 0, render_h = 0, out_w = 0, out_h = 0;
    float jitter[2]{}, motion_scale[2]{};
    bool reset = false, depth_reversed = false, hdr = false;
    VkFormat color_as = VK_FORMAT_UNDEFINED;
    bool linear_output = false;
    VkFormat output_as = VK_FORMAT_UNDEFINED;
    bool output_takes = false;
};
enum class ViewUse { Sample };
std::string did;
bool engine = false, light_ok = true;
bool resolve(Texture* t, const nvn_view*, bool, const NVNcopyRegion&, Sub& s) { return s = {t, t->level, t->layer, t->width >> t->level, t->height >> t->level, 0, 0}, true; }
VkImageView texture_view(Texture* t, Texture*, const nvn_view*, VkImageViewType, ViewUse, VkFormat* read = nullptr) {
    if (read) *read = t->read;
    return (VkImageView)(uintptr_t)1;
}
bool dump_on() { return false; }
int dump_seq() { return 0; }
void logf(const char*, ...) {}
void end_pass(VkCommandBuffer) {}
void texture_written(Texture*) { did += " written"; }
bool temporal_given(VkCommandBuffer, const TemporalGiven& g) { return engine && (did += g.mask_view ? "engine, masked," : "engine", true); }
bool temporal_given_scaled(VkCommandBuffer, const TemporalGiven& g) { return light_ok && (did += g.linear_output ? "light" : "texels", true); }
void copy_t2t(VkCommandBuffer, NvnState&, const nvn_p_copy_tt&) { did += "bytes"; }
#include "cut/dlss_eval.inc"

std::string run(VkFormat colour, VkFormat out_made, VkFormat out_read, bool inputs = true, VkFormat made = VK_FORMAT_R8G8B8A8_UNORM,
                Texture* mask = nullptr, int32_t mask_at = 0, uint32_t depth_level = 0, uint32_t depth_layer = 0, uint32_t motion_level = 0) {
    Texture c{.format = made, .read = colour}, o{.id = 2, .format = out_made, .read = out_read};
    Texture m{.format = VK_FORMAT_R16G16_SNORM, .read = VK_FORMAT_R16G16_SNORM, .level = motion_level};
    Texture d{.format = VK_FORMAT_D32_SFLOAT, .read = VK_FORMAT_D32_SFLOAT, .aspect = VK_IMAGE_ASPECT_DEPTH_BIT, .level = depth_level, .layer = depth_layer};
    nvn_p_dlss p{};
    p.copy.src = &c, p.copy.dst = &o, p.flags = 2 | 8;
    if (inputs) p.motion = &m, p.depth = &d;
    p.mask = mask, p.mask_base[0] = mask_at;
    NvnState s;
    did.clear();
    eval_dlss(VK_NULL_HANDLE, s, p);
    return did;
}
}   // namespace

TEST_CASE("the copy in place of a game's own DLSS hands on light where the game takes light") {
    constexpr VkFormat srgb = VK_FORMAT_R8G8B8A8_SRGB, unorm = VK_FORMAT_R8G8B8A8_UNORM, half = VK_FORMAT_R16G16B16A16_SFLOAT;
    CHECK(run(srgb, half, half) == "light written");
    CHECK(run(srgb, half, half, false) == "light written");   // (without the motion and the depth too)
    CHECK(run(srgb, unorm, srgb) == "bytes");                 // (encoded on both sides)
    CHECK(run(unorm, half, half) == "bytes");                 // (the game decodes it itself)
    CHECK(run(half, half, half, true, half) == "bytes");
    light_ok = false;
    CHECK(run(srgb, half, half) == "bytes");
    light_ok = true, engine = true;
    CHECK(run(srgb, half, half) == "engine written");
    CHECK(run(srgb, half, half, false) == "light written");   // (no engine without them)
}

TEST_CASE("the copy takes the texels as they are now, not as their image was made") {
    constexpr VkFormat unorm = VK_FORMAT_R8G8B8A8_UNORM, light = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
    light_ok = true, engine = false;
    CHECK(run(light, unorm, light) == "texels written");   // (both images from before the game turned to HDR)
    CHECK(run(light, unorm, light, false) == "texels written");
    CHECK(run(light, unorm, light, true, light) == "texels written");
    CHECK(run(light, light, light, true, light) == "bytes");
    CHECK(run(unorm, unorm, unorm) == "bytes");
    CHECK(run(unorm, light, unorm, true, light) == "texels written");   // (both from while it was HDR, turned back)
    CHECK(run(VK_FORMAT_R8G8B8A8_SRGB, light, VK_FORMAT_R8G8B8A8_SRGB, true, light) == "texels written");
}

TEST_CASE("the game's mask goes with its picture, and one that cannot be taken is left out") {
    constexpr VkFormat unorm = VK_FORMAT_R8G8B8A8_UNORM;
    engine = true;
    Texture mask{.id = 3, .format = VK_FORMAT_R8_UNORM, .read = VK_FORMAT_R8_UNORM}, small = mask, depth = mask;
    small.width = 32, depth.aspect = VK_IMAGE_ASPECT_DEPTH_BIT;
    CHECK(run(unorm, unorm, unorm, true, unorm, &mask) == "engine, masked, written");
    for (Texture* m : {(Texture*)nullptr, &small, &depth}) CHECK(run(unorm, unorm, unorm, true, unorm, m) == "engine written");
    CHECK(run(unorm, unorm, unorm, true, unorm, &mask, 8) == "engine written");   // (past its edge)
}

TEST_CASE("a depth, a motion or a mask that is a part of its texture") {
    constexpr VkFormat srgb = VK_FORMAT_R8G8B8A8_SRGB, unorm = VK_FORMAT_R8G8B8A8_UNORM, half = VK_FORMAT_R16G16B16A16_SFLOAT;
    engine = true, light_ok = true;
    CHECK(run(srgb, half, half) == "engine written");
    CHECK(run(srgb, half, half, true, unorm, nullptr, 0, 0, 1) == "light written");   // (another layer's depth: the scaled copy)
    CHECK(run(srgb, half, half, true, unorm, nullptr, 0, 1) == "light written");
    CHECK(run(srgb, half, half, true, unorm, nullptr, 0, 0, 0, 1) == "light written");   // (a level smaller than the picture)
    Texture mask{.id = 3, .format = VK_FORMAT_R8_UNORM, .read = VK_FORMAT_R8_UNORM, .level = 1};
    CHECK(run(srgb, half, half, true, unorm, &mask) == "engine written");
}
