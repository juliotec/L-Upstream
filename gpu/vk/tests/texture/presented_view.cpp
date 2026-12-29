// The view a present's passes read the game's picture through (vk_texture.cpp presented_view, cut): its bytes as they are, which
// the display shows, also where the game's window is an sRGB texture. Read through its own view, such a picture was decoded
// before the HDR pass decoded it: Expanded was far too dark.
#include <vulkan/vulkan_core.h>
#include "check.h"
#include "gpu/render/nvn_api.h"

namespace {
struct Texture {};
struct nvn_tex { struct { int format; } d; };
struct nvn_view { bool set_format; int format; };
enum class ViewUse { Sample };
int asked = 0;
VkImageView texture_view(Texture*, const nvn_tex*, const nvn_view* v, VkImageViewType, ViewUse, VkFormat*) {
    return asked = v->set_format ? v->format : -1, VK_NULL_HANDLE;
}
#include "cut/tex_presented_view.inc"

int read_as(int format) {
    nvn_tex t{{format}};
    presented_view(nullptr, &t, nullptr);
    return asked;
}
}   // namespace

TEST_CASE("a presented picture is read as its bytes are") {
    CHECK(read_as(NVN_FORMAT_RGBA8_SRGB) == NVN_FORMAT_RGBA8);
    CHECK(read_as(NVN_FORMAT_RGBX8_SRGB) == NVN_FORMAT_RGBX8);
    CHECK(read_as(NVN_FORMAT_BGRA8_SRGB) == NVN_FORMAT_BGRA8);
    CHECK(read_as(NVN_FORMAT_BGRX8_SRGB) == NVN_FORMAT_BGRX8);
    for (int same : {(int)NVN_FORMAT_RGBA8, (int)NVN_FORMAT_BGRA8, (int)NVN_FORMAT_RGB10A2}) CHECK(read_as(same) == same);
}
