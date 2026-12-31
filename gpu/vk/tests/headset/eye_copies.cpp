// The game's copies and clears of an eyes' image (vk_xfer.cpp), and what a depth one needs before a copy fills it (vk_texture.cpp). A
// correct run: what goes into the left eye's layer goes into the right's too, from the right's where the source has one; and on a driver
// that would go on testing the left depth against an old clear, the left layer is attached in a pass of nothing before every kind of fill.
#include "check.h"
#include <algorithm>
#include <atomic>
#include <map>
#include <memory>
#include <string>
#include <vector>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

namespace lsvk {
struct Texture {
    VkImage image = (VkImage)0x11;
    VkFormat format = VK_FORMAT_D32_SFLOAT_S8_UINT;
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT;
    uint8_t eyes = 2;
    uint32_t width = 1552, height = 1656, levels = 1;
    VkImageLayout layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL, layout_before_cmd = VK_IMAGE_LAYOUT_UNDEFINED;
    VkImageLayout dcc_shadow_saved_layout = VK_IMAGE_LAYOUT_UNDEFINED;
    uint64_t layout_cmd_rec = 0;
    bool gpu_written = true, dcc_shadow_live = false, dcc_shadow_dirty = false;
};
struct { VkDevice device = nullptr; struct { bool depth_left_attached = true; } policy; } dev;
const VkCommandBuffer kFrame = (VkCommandBuffer)0x98, kUpload = (VkCommandBuffer)0x99;
VkCommandBuffer up_cmd = VK_NULL_HANDLE;
uint64_t up_rec_id = 7;
VkImageLayout really;   // (the image's, as the GPU has it)
std::vector<std::string> did;
std::vector<VkRenderingInfo> passes;
VkRenderingAttachmentInfo attached{};
VkClearRect cleared{};
VkImageViewCreateInfo made{};
bool views_fail = false;
VkCommandBuffer upload_cmd() { return kUpload; }
bool is_depth_texture(const Texture* t) { return t->aspect & VK_IMAGE_ASPECT_DEPTH_BIT; }
bool is_tracked_layout_texture(const Texture* t) { return is_depth_texture(t); }
bool texture_color_dcc_on_fast() { return false; }
void texture_dcc_shadow_flush(VkCommandBuffer, Texture&, VkImageLayout, bool) {}
void emit_layout_barrier(VkCommandBuffer, Texture*, VkImageLayout from, VkImageLayout to, bool) {
    CHECK_MESSAGE(from == really, "the barrier's old layout is the image's");
    really = to;
}
void texture_transition_layout(VkCommandBuffer cmd, Texture* t, VkImageLayout to) {
    if (is_depth_texture(t) && t->layout != to) emit_layout_barrier(cmd, t, t->layout, to, false), t->layout = to;
}
void full_barrier(VkCommandBuffer) { did.push_back("barrier"); }
void logf(const char*, ...) {}
uint64_t mix(uint64_t a, uint64_t b) { return a * 31 + b; }
template <class Make> VkImageView cached_image_view(Texture*, uint64_t, Make&& make) {
    VkResult r = VK_SUCCESS;
    return make(&r);
}
VkResult vkCreateImageView(VkDevice, const VkImageViewCreateInfo* ci, const void*, VkImageView* v) {
    made = *ci, *v = views_fail ? VK_NULL_HANDLE : (VkImageView)0x101;
    return views_fail ? VK_ERROR_OUT_OF_DEVICE_MEMORY : VK_SUCCESS;
}
void vkCmdBeginRendering(VkCommandBuffer, const VkRenderingInfo* ri) {
    did.push_back("begin"), passes.push_back(*ri);
    attached = ri->pDepthAttachment ? *ri->pDepthAttachment : ri->pStencilAttachment ? *ri->pStencilAttachment : *ri->pColorAttachments;
}
void vkCmdEndRendering(VkCommandBuffer) { did.push_back("end"); }
void vkCmdClearAttachments(VkCommandBuffer, uint32_t, const VkClearAttachment*, uint32_t, const VkClearRect* r) { did.push_back("clear"), cleared = *r; }
std::vector<VkImageCopy> copied;
void vkCmdCopyImage(VkCommandBuffer, VkImage from, VkImageLayout a, VkImage to, VkImageLayout b, uint32_t n, const VkImageCopy* c) {
    CHECK((from == to && a == VK_IMAGE_LAYOUT_GENERAL && b == VK_IMAGE_LAYOUT_GENERAL));
    did.push_back("copy"), copied.assign(c, c + n);
}
std::map<int, std::unique_ptr<Texture>> textures;
namespace stereo {
struct { std::atomic<int64_t> copies, depth_again; } counts;
VkImageView right_view(VkImageView v) { return (VkImageView)((uint64_t)v + 0x100); }
}
#include "cut/upload_layout_guard.inc"
#include "cut/eye_depth_fill.inc"
#include "cut/eye_regions.inc"
}  // namespace lsvk
using namespace lsvk;

namespace {
using Did = std::vector<std::string>;
/// Drawn by the frame's own passes, not by an upload's
Texture drawn() {
    did.clear(), passes.clear(), views_fail = false, dev.policy.depth_left_attached = true;
    Texture t;
    really = t.layout;
    return t;
}
}  // namespace

TEST_CASE("a copy into an eyes' image goes into both layers") {
    Texture eye, other;
    other.eyes = 1;
    VkImageCopy c{};
    c.srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 2, 3, 1}, c.dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 1, 0, 1}, c.extent = {64, 32, 1};
    SUBCASE("from another of the eyes': each its own") {
        const EyeRegions r(c, &eye, &eye);
        CHECK(r.n == 1);
        CHECK((r.r[0].srcSubresource.layerCount == 2 && r.r[0].dstSubresource.layerCount == 2 && r.r[0].dstSubresource.baseArrayLayer == 0));
    }
    SUBCASE("from an image of one: the same into both") {
        const EyeRegions r(c, &eye, &other);
        REQUIRE(r.n == 2);
        CHECK((r.r[0].dstSubresource.baseArrayLayer == 0 && r.r[1].dstSubresource.baseArrayLayer == 1));
        CHECK_MESSAGE((r.r[1].srcSubresource.baseArrayLayer == 3 && r.r[1].extent.width == 64 && r.r[1].dstSubresource.mipLevel == 1), "all else the same");
    }
    SUBCASE("into an image of one, from the eyes': the left's, as the game asked") {
        const EyeRegions r(c, &other, &eye);
        CHECK((r.n == 1 && r.r[0].srcSubresource.layerCount == 1 && r.r[0].dstSubresource.layerCount == 1));
    }
}
TEST_CASE("a copy from a buffer goes into both layers") {
    Texture eye, other;
    other.eyes = 1;
    VkBufferImageCopy c{};
    c.bufferOffset = 4096, c.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1}, c.imageExtent = {8, 8, 1};
    const EyeRegions r(c, &eye);
    REQUIRE(r.n == 2);
    CHECK((r.r[0].imageSubresource.baseArrayLayer == 0 && r.r[1].imageSubresource.baseArrayLayer == 1 && r.r[1].bufferOffset == 4096));
    CHECK(EyeRegions(c, &other).n == 1);
}
TEST_CASE("a region's clear is made for the right eye's layer too, in a pass of its own") {
    Texture t = drawn();
    VkRenderingAttachmentInfo a{};
    a.imageView = (VkImageView)0x101, a.loadOp = VK_ATTACHMENT_LOAD_OP_LOAD;
    VkRenderingInfo ri{};
    ri.renderArea.extent = {1552, 1656};
    const VkClearRect rect{{{10, 20}, {30, 40}}, 0, 1};
    SUBCASE("colour") { ri.colorAttachmentCount = 1, ri.pColorAttachments = &a; }
    SUBCASE("depth") { ri.pDepthAttachment = &a; }
    SUBCASE("stencil") { ri.pStencilAttachment = &a; }
    clear_right(kFrame, &t, ri, a, {}, rect);
    CHECK((did == Did{"begin", "clear", "end"}));
    CHECK(attached.imageView == (VkImageView)0x201);
    CHECK((cleared.rect.offset.x == 10 && cleared.rect.extent.height == 40));
    did.clear(), t.eyes = 1;
    clear_right(kFrame, &t, ri, a, {}, rect);
    CHECK_MESSAGE(did.empty(), "an image of one eye has no right");
}
TEST_CASE("a depth picture about to be filled: its left layer attached, and nothing drawn or changed") {
    Texture t = drawn();
    texture_depth_fill_begins(kFrame, &t, 0);
    REQUIRE((did == Did{"begin", "end"}));
    CHECK((made.subresourceRange.baseArrayLayer == 0 && made.subresourceRange.layerCount == 1 && made.viewType == VK_IMAGE_VIEW_TYPE_2D));
    CHECK((attached.loadOp == VK_ATTACHMENT_LOAD_OP_LOAD && attached.storeOp == VK_ATTACHMENT_STORE_OP_STORE));
    CHECK_MESSAGE((really == VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL && attached.imageLayout == really && t.layout == really), "in the layout it is attached in");
    CHECK((passes[0].renderArea.extent.width == 1552 && passes[0].renderArea.extent.height == 1656 && passes[0].layerCount == 1));
    CHECK(passes[0].pStencilAttachment != nullptr);
}
TEST_CASE("no such pass where the driver does not need it") {
    Texture t = drawn();
    SUBCASE("another driver") { dev.policy.depth_left_attached = false; }
    SUBCASE("an image of one eye") { t.eyes = 1; }
    SUBCASE("a colour picture") { t.aspect = VK_IMAGE_ASPECT_COLOR_BIT; }
    texture_depth_fill_begins(kFrame, &t, 0);
    upload_begins(t);
    CHECK(did.empty());
    CHECK_MESSAGE(really == VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL, "its layout as it was");
}
TEST_CASE("no view of it to be had: no pass, and the copy goes on") {
    Texture t = drawn();
    views_fail = true;
    texture_depth_fill_begins(kFrame, &t, 0);
    CHECK(did.empty());
}
TEST_CASE("the same before the game's memory is put into one that was drawn into") {
    Texture t = drawn();
    t.levels = 2;
    upload_begins(t);
    CHECK_MESSAGE((did == Did{"barrier", "begin", "end", "begin", "end"}), "each level");
    CHECK((passes[1].renderArea.extent.width == 776 && passes[1].renderArea.extent.height == 828));
    CHECK_MESSAGE(really == t.layout, "what comes next is told the layout it is in");
    did.clear(), t.gpu_written = false;
    upload_begins(t);
    CHECK_MESSAGE(did.empty(), "one never drawn into has no clear to be tested against");
}
TEST_CASE("back from one picture for both: every eyes' picture's left layer into its right, no other's") {
    textures.clear(), did.clear();
    for (int i = 0; i < 3; i++) textures[i] = std::make_unique<Texture>(), textures[i]->layout = really = VK_IMAGE_LAYOUT_GENERAL;
    textures[0]->eyes = 1, textures[1]->image = VK_NULL_HANDLE, textures[2]->levels = 3;
    textures_right_from_left(kFrame);
    CHECK((did == Did{"barrier", "copy", "barrier"}));
    REQUIRE(copied.size() == 3);
    CHECK((copied[2].srcSubresource.baseArrayLayer == 0 && copied[2].dstSubresource.baseArrayLayer == 1 && copied[2].dstSubresource.mipLevel == 2 && copied[2].extent.width == 388));
    textures.clear();
}
