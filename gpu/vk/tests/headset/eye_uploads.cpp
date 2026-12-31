// A picture that the game's memory gives to an eyes' image (vk_texture.cpp upload_both_eyes): each level of the left eye's layer copied
// into the right's, between barriers. A correct run: the picture is in GENERAL while it is copied, a depth picture too, and an upload
// that goes out before draws already recorded leaves it as those found it.
#include "check.h"
#include <algorithm>
#include <atomic>
#include <string>
#include <vector>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

namespace lsvk {
struct Texture {
    VkImage image = (VkImage)0x11;
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    uint8_t eyes = 2;
    uint32_t width = 1032, height = 1104, levels = 1;
    VkImageLayout layout = VK_IMAGE_LAYOUT_GENERAL, layout_before_cmd = VK_IMAGE_LAYOUT_UNDEFINED;
    VkImageLayout dcc_shadow_saved_layout = VK_IMAGE_LAYOUT_UNDEFINED;
    uint64_t layout_cmd_rec = 0;
    bool dcc_shadow_live = false, dcc_shadow_dirty = false;
};
const VkCommandBuffer kUpload = (VkCommandBuffer)0x99;
VkCommandBuffer up_cmd = kUpload;
uint64_t up_rec_id = 7;
VkImageLayout really = VK_IMAGE_LAYOUT_GENERAL;   // (the image's, as the GPU has it)
std::vector<std::string> done;
std::vector<VkImageCopy> copied;
VkCommandBuffer upload_cmd() { return kUpload; }
bool is_depth_texture(const Texture* t) { return t->aspect & VK_IMAGE_ASPECT_DEPTH_BIT; }
bool is_tracked_layout_texture(const Texture* t) { return is_depth_texture(t); }
bool texture_color_dcc_on_fast() { return false; }
void texture_dcc_shadow_flush(VkCommandBuffer, Texture&, VkImageLayout, bool) {}
void emit_layout_barrier(VkCommandBuffer cmd, Texture*, VkImageLayout from, VkImageLayout to, bool) {
    CHECK((cmd == kUpload && from == really));
    really = to;
}
void full_barrier(VkCommandBuffer cmd) {
    CHECK(cmd == kUpload);
    done.push_back("barrier");
}
void vkCmdCopyImage(VkCommandBuffer cmd, VkImage from, VkImageLayout a, VkImage to, VkImageLayout b, uint32_t n, const VkImageCopy* c) {
    CHECK((cmd == kUpload && from == to && a == really && b == really));
    done.push_back("copy"), copied.assign(c, c + n);
}
namespace stereo { struct { std::atomic<int64_t> uploads; } counts; }
#include "cut/upload_layout_guard.inc"
#include "cut/upload_both_eyes.inc"
}  // namespace lsvk
using namespace lsvk;

namespace {
void run(Texture& t) {
    done.clear(), copied.clear();
    upload_both_eyes(t, true);
    CHECK((done == std::vector<std::string>{"barrier", "copy", "barrier"}));
    REQUIRE(copied.size() == t.levels);
    for (uint32_t l = 0; l < t.levels; l++) {
        const VkImageCopy& c = copied[l];
        CHECK_MESSAGE((c.srcSubresource.baseArrayLayer == 0 && c.dstSubresource.baseArrayLayer == 1), "from the left eye's layer to the right's, level ", l);
        CHECK((c.srcSubresource.layerCount == 1 && c.dstSubresource.layerCount == 1 && c.srcSubresource.aspectMask == t.aspect && c.dstSubresource.aspectMask == t.aspect));
        CHECK((c.srcSubresource.mipLevel == l && c.dstSubresource.mipLevel == l));
        CHECK_MESSAGE((c.extent.width == std::max(1u, t.width >> l) && c.extent.height == std::max(1u, t.height >> l) && c.extent.depth == 1), "the whole of level ", l);
    }
}
}  // namespace

TEST_CASE("a colour picture with levels") {
    Texture t;
    t.levels = 11, really = VK_IMAGE_LAYOUT_GENERAL;
    run(t);
    CHECK(really == VK_IMAGE_LAYOUT_GENERAL);
}
TEST_CASE("a depth picture, right after its upload") {
    Texture t;
    t.aspect = VK_IMAGE_ASPECT_DEPTH_BIT, t.layout = really = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    run(t);
    CHECK_MESSAGE(t.layout == really, "what comes next is told the layout it is in");
}
TEST_CASE("a depth picture that a pass already recorded has drawn into") {
    Texture t;
    t.aspect = VK_IMAGE_ASPECT_DEPTH_BIT, t.layout_cmd_rec = up_rec_id;
    t.layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL, t.layout_before_cmd = really = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    run(t);
    CHECK_MESSAGE(really == VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL, "as that pass will find it");
    CHECK_MESSAGE(t.layout == VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL, "and as the last pass leaves it");
}
TEST_CASE("nothing for an image of one eye, or an upload that failed") {
    Texture t;
    done.clear();
    upload_both_eyes(t, false);
    t.eyes = 1;
    upload_both_eyes(t, true);
    CHECK(done.empty());
}
