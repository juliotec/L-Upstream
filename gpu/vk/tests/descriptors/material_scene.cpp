// A material may bind its descriptor before lighting, and consume it in another recording.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/material_keys.h"
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

namespace fixture {
namespace material_keys = mkwvk::material_keys;
struct Image {
    VkImage image{};
    void* memory{};
    VkImageView view{};
    VkFormat format{};
    uint32_t width = 0, height = 0;
    bool ready = false;
};
struct Texture {
    VkImage image;
    uint32_t id;
    VkFormat format = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkSampleCountFlagBits samples = VK_SAMPLE_COUNT_1_BIT;
    uint32_t levels = 2, layers = 3, width = 1280, height = 720;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    VkImageLayout layout = VK_IMAGE_LAYOUT_GENERAL;
};
struct Compute { VkSampler point{}; };
struct State {
    std::mutex mu;
    material_keys::SceneCopies<VkImage, Image> backgrounds;
    Compute merge;
    Image material_depth, merged_depth;
    Texture attachment{};
    uint64_t depth_frame = ~0ull;
    uint32_t camera_id = 0;
    struct Dead { uint64_t frame, value; std::function<void()> free; };
    std::vector<Dead> dead;
} state;
State& st() { return state; }
struct { VkDevice device{}; } dev;
struct Recorded {
    int allocations = 0, transitions = 0, commands = 0, releases = 0;
    bool fail = false;
    uint64_t frame = 4;
    uint64_t completed = 0;
    std::vector<std::pair<VkCommandBuffer, VkImage>> copies;
    unsigned merges = 0;
} rec;
void reset() {
    state.backgrounds = {};
    state.material_depth = state.merged_depth = {};
    state.attachment = {};
    state.depth_frame = ~0ull;
    state.dead.clear();
    rec = {};
}
uint64_t texture_frame_no() { return rec.frame; }
bool temporal_scene_format(VkFormat format) { return format == VK_FORMAT_B10G11R11_UFLOAT_PACK32; }
uint64_t vk_retirement_value() { return 12; }
uint64_t vk_timeline_completed() { return rec.completed; }
bool create_image(const VkImageCreateInfo&, VkImage& image, void*&) {
    if (rec.fail) return false;
    image = VkImage(uintptr_t(++rec.allocations));
    return true;
}
void destroy_image(VkImage, void*) { ++rec.releases; }
VkResult vkCreateImageView(VkDevice, const VkImageViewCreateInfo* info, const VkAllocationCallbacks*, VkImageView* out) {
    CHECK(info->subresourceRange.aspectMask == (info->format == VK_FORMAT_D32_SFLOAT ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT));
    *out = VkImageView(info->image);
    return VK_SUCCESS;
}
void vkDestroyImageView(VkDevice, VkImageView, const VkAllocationCallbacks*) {}
void vkCmdPipelineBarrier2(VkCommandBuffer, const VkDependencyInfo*) { ++rec.transitions; ++rec.commands; }
void vkCmdClearColorImage(VkCommandBuffer, VkImage, VkImageLayout, const VkClearColorValue*, uint32_t, const VkImageSubresourceRange*) {
    ++rec.commands;
}
void end_pass(VkCommandBuffer) { ++rec.commands; }
void flush_pending_clears(VkCommandBuffer) { ++rec.commands; }
void full_barrier(VkCommandBuffer) { ++rec.commands; }
void logf(const char*, ...) {}
void vkCmdCopyImage(VkCommandBuffer cmd, VkImage source, VkImageLayout src, VkImage dst, VkImageLayout layout,
                    uint32_t, const VkImageCopy* region) {
    if (region->srcSubresource.aspectMask == VK_IMAGE_ASPECT_DEPTH_BIT) {
        CHECK(region->dstSubresource.aspectMask == VK_IMAGE_ASPECT_DEPTH_BIT);
        CHECK(src == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
        CHECK(layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        CHECK(dst == state.material_depth.image);
        CHECK(region->extent.width == 1707);
        CHECK(region->extent.height == 960);
    } else {
        CHECK(region->srcSubresource.mipLevel == 1);
        CHECK(region->srcSubresource.baseArrayLayer == 2);
        CHECK(region->extent.width == 640);
        CHECK(region->extent.height == 360);
    }
    rec.copies.emplace_back(cmd, source);
    ++rec.commands;
}
bool make_pipeline(Compute&, bool depth) { return depth; }
void texture_transition_layout(VkCommandBuffer, Texture* t, VkImageLayout layout, bool = false) { t->layout = layout; }
void bind_images(VkCommandBuffer, const Compute&, const VkDescriptorImageInfo* info, uint32_t count) {
    REQUIRE(count == 3);
    CHECK(info[0].imageView == VkImageView(11));
    CHECK(info[1].imageView == state.material_depth.view);
    CHECK(info[2].imageView == state.merged_depth.view);
    CHECK(info[2].imageLayout == VK_IMAGE_LAYOUT_GENERAL);
}
void vkCmdDispatch(VkCommandBuffer, uint32_t x, uint32_t y, uint32_t z) {
    CHECK(x == 214);
    CHECK(y == 120);
    CHECK(z == 1);
    ++rec.merges;
}
#include "cut/material_scene.inc"
// Older versions held the two images for the process lifetime.
template<class... Args> void material_collect(Args...) {}
// The old eager copy had no further work to do at draw time or on a conflict.
template<class... Args> void material_capture(Args...) {}
template<class... Args> void material_invalidate(Args...) {
    // The first deferred implementation invalidated both views at once.
    if constexpr (sizeof...(Args)) material_invalidate();
}
VkImageView reserve(Texture& target) {
    return material_background(VkCommandBuffer(1), &target, 1, 2, 640, 360);
}
}

TEST_CASE("material depth is only merged for the same camera and frame and retires behind the timeline") {
    using namespace fixture;
    reset();
    Texture camera{VkImage(11), 51, VK_FORMAT_D32_SFLOAT};
    camera.width = 1707;
    camera.height = 960;
    camera.layers = camera.levels = 1;
    camera.usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    VkImageView view{};
    auto* depth = material_depth_begin(VkCommandBuffer(1), &camera, view);
    REQUIRE(depth);
    CHECK(depth != &camera);
    CHECK(depth->image != camera.image);
    CHECK(depth->aspect == VK_IMAGE_ASPECT_DEPTH_BIT);
    CHECK(view == state.material_depth.view);
    CHECK(rec.copies.size() == 1);
    camera.layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
    bool match = false;
    SUBCASE("same camera") { match = true; }
    SUBCASE("different camera") { ++camera.id; }
    SUBCASE("stale frame") { ++rec.frame; }
    SUBCASE("camera still attached") { camera.layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL; }
    const auto merged = material_depth_merge(VkCommandBuffer(2), &camera, VkImageView(11));
    CHECK(merged == (match ? state.merged_depth.view : VK_NULL_HANDLE));
    CHECK(rec.merges == unsigned(match));
    material_collect(false);
    CHECK(state.dead.size() == 2);
    CHECK(rec.releases == 0);
    rec.frame += 5;
    rec.completed = 12;
    material_collect(false);
    CHECK(rec.releases == 2);
}

TEST_CASE("reserving two scene views records nothing and each copy uses its first consuming command buffer") {
    using namespace fixture;
    reset();
    Texture a{VkImage(11), 51}, b{VkImage(12), 52};
    const auto va = reserve(a), vb = reserve(b);
    REQUIRE(va);
    REQUIRE(vb);
    CHECK(va != vb);
    CHECK(reserve(a) == va);
    CHECK(rec.commands == 0);
    material_capture(VkCommandBuffer(2), vb);
    material_capture(VkCommandBuffer(3), va);
    const int commands = rec.commands;
    material_capture(VkCommandBuffer(4), vb);
    CHECK(rec.commands == commands);
    REQUIRE(rec.copies.size() == 2);
    CHECK(rec.copies[0] == std::make_pair(VkCommandBuffer(2), b.image));
    CHECK(rec.copies[1] == std::make_pair(VkCommandBuffer(3), a.image));
    CHECK(rec.transitions == 2);
}

TEST_CASE("an invalidated scene must be captured again without freeing the image in flight") {
    using namespace fixture;
    reset();
    Texture target{VkImage(11), 51};
    const auto view = reserve(target);
    REQUIRE(view);
    material_capture(VkCommandBuffer(2), view);
    material_invalidate(view);
    material_capture(VkCommandBuffer(3), view);
    CHECK(rec.copies.size() == 1);
    REQUIRE(reserve(target) == view);
    material_capture(VkCommandBuffer(4), view);
    REQUIRE(rec.copies.size() == 2);
    CHECK(rec.copies.back().first == VkCommandBuffer(4));
    CHECK(rec.allocations == 1);
    CHECK(rec.transitions == 1);
    CHECK(state.dead.empty());
    CHECK(rec.releases == 0);
}

TEST_CASE("invalidating one scene leaves the other capture or reservation intact") {
    using namespace fixture;
    reset();
    Texture a{VkImage(11), 51}, b{VkImage(12), 52};
    const auto va = reserve(a), vb = reserve(b);
    REQUIRE(va);
    REQUIRE(vb);
    material_capture(VkCommandBuffer(2), va);
    SUBCASE("other scene is still waiting for its first draw") {}
    SUBCASE("other scene is already captured") { material_capture(VkCommandBuffer(3), vb); }
    material_invalidate(va);
    material_capture(VkCommandBuffer(4), vb);
    REQUIRE(rec.copies.size() == 2);
    CHECK(rec.copies.back().second == b.image);
    REQUIRE(reserve(b) == vb);
    material_capture(VkCommandBuffer(5), vb);
    CHECK(rec.copies.size() == 2);
    REQUIRE(reserve(a) == va);
    material_capture(VkCommandBuffer(6), va);
    REQUIRE(rec.copies.size() == 3);
    CHECK(rec.copies.back() == std::make_pair(VkCommandBuffer(6), a.image));
    CHECK(rec.allocations == 2);
    CHECK(state.dead.empty());
}

TEST_CASE("removing the last material retires both scene copies and collects them without another draw") {
    using namespace fixture;
    reset();
    Texture a{VkImage(11), 51}, b{VkImage(12), 52};
    const auto va = reserve(a), vb = reserve(b);
    REQUIRE(va);
    REQUIRE(vb);
    material_capture(VkCommandBuffer(2), va);
    material_invalidate(vb);
    material_collect(true);
    CHECK(state.dead.empty());
    material_collect(false);
    material_collect(false);
    REQUIRE(state.dead.size() == 2);
    CHECK(rec.releases == 0);
    SUBCASE("frame delay alone cannot retire images in flight") {
        rec.frame += 5;
        rec.completed = 11;
    }
    SUBCASE("the timeline alone cannot skip the frame delay") {
        rec.completed = 12;
    }
    material_collect(false);
    CHECK(rec.releases == 0);
    rec.frame = 10;
    rec.completed = 12;
    material_collect(false);
    CHECK(rec.releases == 2);
    CHECK(state.dead.empty());
    CHECK(reserve(a) != va);
    CHECK(rec.allocations == 3);
}

TEST_CASE("a failed reservation and stale frame never record a material copy") {
    using namespace fixture;
    reset();
    Texture target{VkImage(11), 51};
    rec.fail = true;
    CHECK_FALSE(reserve(target));
    rec.fail = false;
    const auto view = reserve(target);
    REQUIRE(view);
    ++rec.frame;
    material_capture(VkCommandBuffer(2), view);
    CHECK(rec.commands == 0);
    REQUIRE(reserve(target) == view);
    material_capture(VkCommandBuffer(3), view);
    REQUIRE(rec.copies.size() == 1);
    CHECK(rec.copies[0].first == VkCommandBuffer(3));
}
