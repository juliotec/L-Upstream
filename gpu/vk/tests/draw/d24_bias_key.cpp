// (review F1) A compiled check of the draw's dynamic-state key: the same state with two different NVN depth formats
// (a D24 the device keeps as D32, and a native D32F) must not compare equal, or the fast path would carry the first
// draw's bias unit into the second. The key packs the depth's NVN format (dyn_pack, vk_draw.cpp, cut); dyn_same
// (draw_key.h, cut) is what the fast path compares.
#include "check.h"

#include <vulkan/vulkan_core.h>

#include <cstdint>
#include <cstring>

namespace d24key {
// (the cuts' types: the minimum dyn_pack reads)
struct Texture { int nvn_format = 0; };
struct NvnState {
    float viewport[16][4]{};
    float depth_near = 0.0f, depth_far = 1.0f;
    int32_t scissor[4]{};
    uint32_t stencil_ref[2]{};
    uint32_t stencil_value_mask[2]{};
    uint32_t stencil_mask[2]{};
    float poly_offset[3]{};
    float blend_color[4]{};
    bool restart = false, raster_discard = false, depth_clamp = false;
    struct { uint32_t blend_en; } color{};
    struct { uint32_t mask; } chmask{};
    struct { uint8_t a2c; } ms{};
    struct { uint32_t cull, front, mode, offset_en; } poly{};
    uint64_t ds{};
    uint64_t blend[8]{};
};
struct Targets {
    Texture* depth = nullptr;
    VkFormat depth_format = VK_FORMAT_D32_SFLOAT;
    int n = 1;
    uint32_t width = 3840, height = 2160;
    VkFormat color_format[8]{};
};
enum { NVN_FORMAT_DEPTH24 = 0x33, NVN_FORMAT_DEPTH24_STENCIL8 = 0x35, NVN_FORMAT_DEPTH32F = 0x34 };
#include "cut/dyn_same.inc"
#include "cut/d24_bias_key.inc"
}  // namespace d24key

using namespace d24key;

TEST_CASE("the dynamic-state key: the same state, a D24-as-D32 and a native D32F depth, do not compare equal") {
    Texture d24;
    d24.nvn_format = NVN_FORMAT_DEPTH24;   // (kept as D32_SFLOAT)
    Texture d32f;
    d32f.nvn_format = NVN_FORMAT_DEPTH32F;
    NvnState s;
    s.viewport[0][0] = 0.0f, s.viewport[0][1] = 0.0f, s.viewport[0][2] = 3840.0f, s.viewport[0][3] = 2160.0f;
    s.depth_near = 0.1f, s.depth_far = 1000.0f;
    s.scissor[0] = 0, s.scissor[1] = 0, s.scissor[2] = 3840, s.scissor[3] = 2160;
    s.poly_offset[0] = -0.5f, s.poly_offset[1] = -5.0f, s.poly_offset[2] = 0.25f;
    s.color.blend_en = 0, s.chmask.mask = 0xf, s.ms.a2c = 0;
    s.poly.cull = 2, s.poly.front = 0, s.poly.mode = 0, s.poly.offset_en = 1;
    s.ds = 0x1234567890abcdefull, s.blend[0] = 0xfedcba0987654321ull;
    Targets at;
    at.depth_format = VK_FORMAT_D32_SFLOAT;
    at.n = 1, at.width = 3840, at.height = 2160;
    at.color_format[0] = VK_FORMAT_B8G8R8A8_UNORM;
    uint64_t wm_sig = 0x1122334455667788ull;

    float fp1[13] = {}, fp2[13] = {};
    uint32_t up1[35] = {}, up2[35] = {};
    uint8_t raw1[160] = {}, raw2[160] = {};
    at.depth = &d24;
    int nb1 = dyn_pack(s, at, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, false, wm_sig, fp1, up1, raw1);
    at.depth = &d32f;
    int nb2 = dyn_pack(s, at, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, false, wm_sig, fp2, up2, raw2);

    CHECK(nb1 == nb2);
    // (the depth's NVN format is in the key: the two draws differ only in it)
    CHECK(up1[14] != up2[14]);
    // (the fast path's compare: they must not pass it, or the second draw keeps the first's bias unit)
    CHECK(!dyn_same(fp1, 13, up1, 35, raw1, nb1, fp2, up2, raw2));
    // (and the other way round)
    CHECK(!dyn_same(fp2, 13, up2, 35, raw2, nb2, fp1, up1, raw1));
}
