// A picture for each eye on its way to the headset (vk_headset_picture.cpp present, vk_headset.cpp show_newest and third_views):
// from the present, through the copies and the swapchain, to the view the runtime is given. Every image here is a colour a layer,
// and a layout a layer: a barrier over the left eye's layer alone would leave the right's where no copy may touch it.
// Correct: the left view shows the left eye's colour and the right view the right's, each view placed where its picture was drawn
// from; a picture for both eyes is what both views show, placed where the eyes are now, as before pictures for each eye.
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <memory>
#include <mutex>
#include <vector>
#include "check.h"

#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#define XR_NO_PROTOTYPES
#define XR_USE_GRAPHICS_API_VULKAN
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>

#include "gpu/vk/headset_rules.h"

namespace {
// ---- the GPU: an image is a colour for each layer, each command done at once
constexpr int kUnwritten = -1, kBlack = 0;
struct Image { uint32_t w, h; std::vector<int> colours; std::vector<VkImageLayout> layouts; };
std::vector<std::unique_ptr<Image>> images;
int images_made = 0;
VkImage new_image(uint32_t w, uint32_t h, uint32_t layers, VkImageLayout layout = VK_IMAGE_LAYOUT_UNDEFINED) {
    images.push_back(std::make_unique<Image>(Image{w, h, std::vector<int>(layers, kUnwritten), std::vector<VkImageLayout>(layers, layout)}));
    return (VkImage)images.back().get();
}
Image& at(VkImage i) { return *(Image*)i; }
void in_layout(VkImage i, uint32_t layer, VkImageLayout want) {
    const VkImageLayout seen = at(i).layouts.at(layer);
    REQUIRE_MESSAGE(seen == want, "layer ", layer, " in the wrong layout, expected ", (int)want, ", seen ", (int)seen);
}
void vkCmdPipelineBarrier2(VkCommandBuffer, const VkDependencyInfo* d) {
    const VkImageMemoryBarrier2& b = *d->pImageMemoryBarriers;
    const VkImageSubresourceRange& r = b.subresourceRange;
    const uint32_t end = r.layerCount == VK_REMAINING_ARRAY_LAYERS ? (uint32_t)at(b.image).layouts.size() : r.baseArrayLayer + r.layerCount;
    for (uint32_t l = r.baseArrayLayer; l < end; l++) {
        if (b.oldLayout != VK_IMAGE_LAYOUT_UNDEFINED) in_layout(b.image, l, b.oldLayout);
        at(b.image).layouts.at(l) = b.newLayout;
    }
}
void copy_layers(VkImage from, VkImageLayout from_in, const VkImageSubresourceLayers& a, VkImage to, VkImageLayout to_in, const VkImageSubresourceLayers& b) {
    REQUIRE_MESSAGE(a.baseArrayLayer + a.layerCount <= at(from).colours.size(), "a copy reads past the picture's layers");
    REQUIRE_MESSAGE(b.baseArrayLayer + b.layerCount <= at(to).colours.size(), "a copy writes past the image's layers");
    for (uint32_t l = 0; l < a.layerCount; l++) {
        in_layout(from, a.baseArrayLayer + l, from_in), in_layout(to, b.baseArrayLayer + l, to_in);
        at(to).colours[b.baseArrayLayer + l] = at(from).colours[a.baseArrayLayer + l];
    }
}
void vkCmdBlitImage(VkCommandBuffer, VkImage from, VkImageLayout from_in, VkImage to, VkImageLayout to_in, uint32_t, const VkImageBlit* b, VkFilter) {
    copy_layers(from, from_in, b->srcSubresource, to, to_in, b->dstSubresource);
}
void vkCmdCopyImage(VkCommandBuffer, VkImage from, VkImageLayout from_in, VkImage to, VkImageLayout to_in, uint32_t, const VkImageCopy* c) {
    copy_layers(from, from_in, c->srcSubresource, to, to_in, c->dstSubresource);
}
void vkCmdClearColorImage(VkCommandBuffer, VkImage i, VkImageLayout in, const VkClearColorValue*, uint32_t, const VkImageSubresourceRange* r) {
    for (uint32_t l = 0; l < r->layerCount; l++) in_layout(i, r->baseArrayLayer + l, in), at(i).colours.at(r->baseArrayLayer + l) = kBlack;
}

// ---- the runtime: swapchains of one image
std::vector<XrSwapchainCreateInfo> chains;
std::vector<VkImage> chain_images;
XrResult xrCreateSwapchain(XrSession, const XrSwapchainCreateInfo* ci, XrSwapchain* out) {
    chains.push_back(*ci), chain_images.push_back(new_image(ci->width, ci->height, ci->arraySize));
    return *out = (XrSwapchain)(uintptr_t)chains.size(), XR_SUCCESS;
}
XrResult xrDestroySwapchain(XrSwapchain) { return XR_SUCCESS; }
XrResult xrEnumerateSwapchainImages(XrSwapchain c, uint32_t cap, uint32_t* n, XrSwapchainImageBaseHeader* out) {
    *n = 1;
    if (cap) ((XrSwapchainImageVulkanKHR*)out)->image = chain_images[(uintptr_t)c - 1];
    return XR_SUCCESS;
}
XrResult xrLocateSpace(XrSpace, XrSpace, XrTime, XrSpaceLocation*) { return XR_ERROR_RUNTIME_FAILURE; }   // (the 10 s line's alone)
}  // namespace

namespace lsvk::headset {
namespace {
namespace rules = headset_rules;
struct Stamp { uint64_t pose = 0; float p00 = 0, p11 = 0; };                                  // (vk_headset.h's)
struct Source { VkImage image; uint32_t w, h, layers; const int* crop; Stamp head = {}; };
#include "cut/headset_eyes_type.inc"
#include "cut/headset_eyes_layouts.inc"
uint64_t gpu_done = 0;   // (the replay's timeline now)
uint64_t vk_timeline_completed() { return gpu_done; }
VkSemaphore vk_timeline() { return VK_NULL_HANDLE; }
enum LogLevel { log_warn };
void logf(const char*, ...) {}
void logf_at(LogLevel, const char*, ...) {}

namespace copies {   // ---- the presenting thread's side (vk_headset_picture.cpp)
using VmaAllocation = int*;
constexpr int kSlots = 6;
struct PresentSourceRect { uint32_t x, y, w, h; };
struct PresentRect { uint32_t w, h; };
struct PresentAspect { float shape; };
PresentSourceRect present_source_rect(uint32_t w, uint32_t h, const int*) { return {0, 0, w, h}; }
PresentRect present_rect(uint32_t w, uint32_t h, const int*, uint32_t, uint32_t, PresentAspect) { return {w, h}; }
struct Host { float (*aspect_ratio)(); };
Host* host = nullptr;
namespace unseen_rows { struct Window { float shape(float s) { return s; } }; Window window() { return {}; } }
bool fx_output_on() { return false; }
bool create_image(const VkImageCreateInfo& ci, VkImage& out, VmaAllocation&) {
    return images_made++, out = new_image(ci.extent.width, ci.extent.height, ci.arrayLayers), true;
}
void destroy_image(VkImage, VmaAllocation) {}
#include "cut/headset_eyes_copies.inc"
}  // namespace copies
using copies::picture_take, copies::picture_give;

namespace frame {   // ---- the headset thread's side (vk_headset.cpp)
#define ok(r, what) ((r) == XR_SUCCESS)
#define HELD(call, ...) call(__VA_ARGS__)
constexpr int kPoses = 64;
#include "cut/headset_eyes_kept.inc"
struct State {
    XrSession session = XR_NULL_HANDLE;
    XrSpace room = XR_NULL_HANDLE, head = XR_NULL_HANDLE;
    VkFormat format = VK_FORMAT_R8G8B8A8_UNORM;
    VkCommandBuffer cmd = VK_NULL_HANDLE;
    bool fov_fixed = false, fixed_turned = false, eyes_known = true;
    rules::Fov eye_fov[2];
    rules::Quat eye_turn[2];
    rules::Vec3 eye_place[2];
    Screen screen;
    uint64_t shown = 0, first_shown = 0;
    int64_t lead = 0;
    struct { double after_ms, turned, turned_most; int frames, past; } said{};
#include "cut/headset_eyes_shown.inc"
};
State* now;
State& st() { return *now; }
struct Third { std::mutex mu; HeadPose poses[kPoses]; uint64_t newest = 0; };
Third* poses;
Third& third() { return *poses; }
rules::Quat quat(const XrQuaternionf& q) { return {q.x, q.y, q.z, q.w}; }
XrQuaternionf xr(const rules::Quat& q) { return {q.x, q.y, q.z, q.w}; }
XrFovf xr(const rules::Fov& f) { return {f.left, f.right, f.up, f.down}; }
#include "cut/headset_eyes_barrier.inc"
/// (the acquire, the wait, the submit and the release: headset_close_gpu.cpp and the fake runtime's checks)
template <class Draw> bool write(Screen& c, const Picture*, Draw draw) {
    State& s = st();
    const VkImage dst = c.images[0];
#include "cut/headset_eyes_write.inc"
    return true;
}
void place_of(uint64_t n, const rules::Pose& head, XrTime at) {   // (third_head's last lines, the pose already located)
    State& s = st();
    Third& t = third();
#include "cut/headset_eyes_pose.inc"
}
#include "cut/headset_eyes_frame.inc"
#undef ok
}  // namespace frame

// ---- one game and one headset
constexpr float kLeft = -0.032f, kRight = 0.032f;   // (the eyes' places, metres)
struct Run {
    frame::State state;
    frame::Third kept;
    uint64_t presents = 0;
    Run() {
        frame::now = &state, frame::poses = &kept;
        images.clear(), chains.clear(), chain_images.clear(), images_made = 0, gpu_done = 0;
        for (auto& sl : copies::st().slots) sl = {};
        std::fill(std::begin(copies::st().values), std::end(copies::st().values), 0);
        copies::st().reading = -1, copies::st().wanted = true, copies::st().any = false;
        copies::st().max_w = copies::st().max_h = 4096;
        for (int e = 0; e < 2; e++) state.eye_fov[e] = {-0.8f, 0.8f, 0.8f, -0.8f};
        eyes_at(kLeft, kRight);
    }
    void eyes_at(float left, float right) { state.eye_place[0] = {left, 0, 0}, state.eye_place[1] = {right, 0, 0}; }
    /// The head located for pose n, at x metres to the right of the room's middle
    void head(uint64_t n, float x) { frame::place_of(n, {{0, 0, 0, 1}, {x, 0, 0}}, 1000 * (int64_t)n); }
    /// The game presents a picture with these layers' colours, drawn with pose n (0: none), and the GPU has done it
    void present(std::vector<int> colours, uint64_t n, uint32_t w = 1000, uint32_t h = 1000) {
        const VkImage i = new_image(w, h, (uint32_t)colours.size(), VK_IMAGE_LAYOUT_GENERAL);
        at(i).colours = colours;
        copies::present(VK_NULL_HANDLE, {i, w, h, (uint32_t)colours.size(), nullptr, {n, 0.9f, 0.9f}}, ++presents);
        gpu_done = presents;
    }
    /// The frame's two views, with the newest picture. false: the screen in the room
    XrCompositionLayerProjectionView views[2];
    bool shown() {
        REQUIRE_MESSAGE(frame::show_newest(), "expected the newest picture in the swapchain");
        return frame::third_views(0, views);
    }
    int colour(int e) {
        const auto& sub = views[e].subImage;
        const Image& i = at(chain_images[(uintptr_t)sub.swapchain - 1]);
        REQUIRE_MESSAGE(sub.imageArrayIndex < i.colours.size(), "a view of a layer the swapchain does not have");
        in_layout(chain_images[(uintptr_t)sub.swapchain - 1], sub.imageArrayIndex, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);   // (XR_KHR_vulkan_enable2: at its release)
        return i.colours[sub.imageArrayIndex];
    }
    void expect(int left, int right, float left_x, float right_x) {
        CHECK_MESSAGE(colour(0) == left, "the left view's colour, expected ", left, ", seen ", colour(0));
        CHECK_MESSAGE(colour(1) == right, "the right view's colour, expected ", right, ", seen ", colour(1));
        CHECK_MESSAGE(views[0].pose.position.x == doctest::Approx(left_x), "the left view's place, expected ", left_x, " m, seen ", views[0].pose.position.x);
        CHECK_MESSAGE(views[1].pose.position.x == doctest::Approx(right_x), "the right view's place, expected ", right_x, " m, seen ", views[1].pose.position.x);
    }
};
}  // namespace
}  // namespace lsvk::headset

using lsvk::headset::Run, lsvk::headset::kLeft, lsvk::headset::kRight;

TEST_CASE("each eye is shown its own picture, from its own place") {
    Run run;
    run.head(1, 2);
    run.present({10, 20}, 1);
    REQUIRE(run.shown());
    run.expect(10, 20, 2 + kLeft, 2 + kRight);
}

TEST_CASE("a picture for each eye stays where it was drawn from when the eyes' distance is changed before it is shown") {
    Run run;
    run.head(1, 2);
    run.present({10, 20}, 1);
    run.eyes_at(-0.036f, 0.036f);   // (the headset's wheel turned)
    REQUIRE(run.shown());
    run.expect(10, 20, 2 + kLeft, 2 + kRight);
    run.head(2, 2);
    run.present({11, 21}, 2);
    REQUIRE(run.shown());
    run.expect(11, 21, 2 - 0.036f, 2 + 0.036f);
}

TEST_CASE("one picture for both eyes: one layer all the way, and both views at the eyes' places now") {
    Run run;
    run.head(1, 2);
    run.present({10}, 1);
    run.eyes_at(-0.036f, 0.036f);
    REQUIRE(run.shown());
    run.expect(10, 10, 2 - 0.036f, 2 + 0.036f);
    for (const auto& c : chains) CHECK_MESSAGE(c.arraySize == 1, "a swapchain's layers with no picture for each eye, expected 1, seen ", c.arraySize);
    for (const auto& s : lsvk::headset::copies::st().slots) CHECK_MESSAGE(s.layers <= 1, "a copy's layers with no picture for each eye, expected 1, seen ", s.layers);
}

TEST_CASE("one picture between pictures for each eye: both views show it, nothing is made anew") {
    Run run;
    run.head(1, 2);
    for (int i = 0; i < 8; i++) {   // (every copy used)
        run.present({10, 20}, 1);
        REQUIRE(run.shown());
    }
    const size_t swapchains = chains.size();
    const int copies = images_made;
    for (int i = 0; i < 8; i++) {
        run.present({30}, 1);
        REQUIRE(run.shown());
        run.expect(30, 30, 2 + kLeft, 2 + kRight);
        run.present({11, 21}, 1);
        REQUIRE(run.shown());
        run.expect(11, 21, 2 + kLeft, 2 + kRight);
    }
    CHECK_MESSAGE(chains.size() == swapchains, "swapchains made, expected none more than ", swapchains, ", seen ", chains.size());
    CHECK_MESSAGE(images_made == copies, "copies made, expected none more than ", copies, ", seen ", images_made);
}

TEST_CASE("a picture for each eye with no pose is the screen in the room, the left eye's picture on it") {
    Run run;
    run.present({10, 20}, 0);
    CHECK_MESSAGE(!run.shown(), "expected the screen in the room, seen an eye's view");
    CHECK_MESSAGE(at(chain_images.back()).colours[0] == 10, "the screen's colour (the first layer), expected the left eye's 10");
}

TEST_CASE("the black before the first picture and a picture of another size have every layer written") {
    Run run;
    REQUIRE(!run.shown());
    CHECK_MESSAGE((at(chain_images.back()).colours == std::vector<int>{kBlack}), "before the first picture: expected black");
    run.head(1, 0);
    run.present({10, 20}, 1);
    REQUIRE(run.shown());
    run.present({12, 22}, 1, 800, 900);
    REQUIRE(run.shown());
    run.expect(12, 22, kLeft, kRight);
    CHECK_MESSAGE((chains.back().width == 800 && chains.back().height == 900), "expected a swapchain of the new size");
    lsvk::headset::frame::fill(run.state.screen, nullptr);   // (black again, over both eyes' pictures)
    CHECK_MESSAGE((at(chain_images.back()).colours == std::vector<int>{kBlack, kBlack}), "black over two layers: expected both black");
}
