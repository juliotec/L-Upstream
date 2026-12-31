// Where a picture made in place of a game's own DLSS, or of its network after it, is put (vk_temporal.cpp put_given, cut): a blit
// converts to the format an image was made for, so a picture for an image made for another format goes by one of its own, and its
// texels are copied. Blitted, they were noise: a game turned to HDR while it ran, with FSR 3.1, and turned back.
#include <vulkan/vulkan_core.h>
#include "check.h"
#include "std_all.h"

namespace {
struct Texture { VkFormat format; VkImage image; bool color_dcc = false; };
struct Image { VkImage image; VkFormat format = VK_FORMAT_UNDEFINED; uint32_t width = 0, height = 0; VkImageUsageFlags usage = 0; };
struct State { Image given_output{(VkImage)(uintptr_t)9}; };
std::string did;
bool made = true;
bool make_image(VkCommandBuffer, Image&, VkFormat f, uint32_t w, uint32_t h, VkImageUsageFlags) {
    did += "make " + std::to_string((int)f) + " " + std::to_string(w) + "x" + std::to_string(h) + ", ";
    return made;
}
void full_barrier(VkCommandBuffer) {}
bool is_dcc_color_texture(const Texture* t) { return t->color_dcc; }
void texture_transition_layout(VkCommandBuffer, Texture*, VkImageLayout to) { did += to == VK_IMAGE_LAYOUT_GENERAL ? "general, " : "?, "; }
void given_blit(VkCommandBuffer, VkImage, const int32_t[2], uint32_t, uint32_t, VkImage out, const int32_t base[2], uint32_t, uint32_t) {
    did += "blit to " + std::to_string((int)(uintptr_t)out) + " at " + std::to_string(base[0]);
}
void copied(VkImage from, VkImage to, const VkImageCopy& c) {
    did += ", copy " + std::to_string((int)(uintptr_t)from) + " to " + std::to_string((int)(uintptr_t)to) + " at " + std::to_string(c.dstOffset.x);
}
#define vkCmdCopyImage(cmd, from, from_layout, to, to_layout, n, c) copied(from, to, *(c))
#include "cut/dlss_put_given.inc"

std::string put(VkFormat as, VkFormat image, bool compressed = false) {
    State s;
    const Texture out{image, (VkImage)(uintptr_t)5, compressed};
    const int32_t base[2]{16, 0};
    did.clear();
    if (!put_given(VK_NULL_HANDLE, s, (VkImage)(uintptr_t)1, 64, 32, &out, as, base, 128, 64)) did += "nothing";
    return did;
}
}   // namespace

TEST_CASE("a picture goes into an image made for another format by its texels") {
    constexpr VkFormat unorm = VK_FORMAT_R8G8B8A8_UNORM, light = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
    CHECK(put(light, light) == "blit to 5 at 16");
    CHECK(put(unorm, unorm) == "blit to 5 at 16");
    CHECK(put(VK_FORMAT_R8G8B8A8_SRGB, unorm) == "blit to 5 at 16");   // (encoded already: as it is)
    CHECK(put(light, unorm) == "make 122 128x64, blit to 9 at 0, copy 9 to 5 at 16");
    CHECK(put(unorm, light) == "make 37 128x64, blit to 9 at 0, copy 9 to 5 at 16");
    // (a target kept compressed is in a layout of its own: a blit or a copy in GENERAL would not be one the driver allows)
    CHECK(put(light, light, true) == "general, blit to 5 at 16");
    CHECK(put(light, unorm, true) == "general, make 122 128x64, blit to 9 at 0, copy 9 to 5 at 16");
    made = false;
    CHECK(put(light, unorm) == "make 122 128x64, nothing");
}

TEST_CASE("an image of the chain's stays only where it has the uses asked for") {
    constexpr VkImageUsageFlags to = VK_IMAGE_USAGE_TRANSFER_DST_BIT, from = VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
    constexpr VkFormat half = VK_FORMAT_R16G16B16A16_SFLOAT;
    Image im{(VkImage)(uintptr_t)1, half, 64, 32, VK_IMAGE_USAGE_STORAGE_BIT | to};
    CHECK(image_does(im, half, 64, 32, to));
    CHECK_FALSE(image_does(im, half, 64, 32, to | from));   // (an engine's own output, then blitted from)
    im.usage |= from;
    CHECK(image_does(im, half, 64, 32, to));
    CHECK_FALSE(image_does(im, half, 64, 31, to));
    CHECK_FALSE(image_does(im, VK_FORMAT_R8G8B8A8_UNORM, 64, 32, to));
    im.image = VK_NULL_HANDLE;
    CHECK_FALSE(image_does(im, half, 64, 32, to));
}
