// The views of the scene's depth that Sharpness and the mods' screen effects sample (temporal_scene_depth_view, cut), with
// no upscaler running: every texture destroyed makes the view kept stale, and a new one is made. The old ones are destroyed
// a few frames on, and never while the GPU may still read them. Left to an upscaler's frame, they pile up without end.
#include "check.h"

#include "std_all.h"

// ---- Vulkan and the renderer, as far as the cut code asks them ----
using VkImage = uint64_t;
using VkImageView = uint64_t;
using VkCommandBuffer = int;
enum VkResult { VK_SUCCESS, VK_ERROR_OUT_OF_DEVICE_MEMORY };
constexpr uint64_t VK_NULL_HANDLE = 0;
constexpr int VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO = 0, VK_IMAGE_VIEW_TYPE_2D = 0, VK_IMAGE_ASPECT_DEPTH_BIT = 2,
              VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL = 0;
struct VkImageViewCreateInfo {
    int sType = 0;
    VkImage image = 0;
    int viewType = 0, format = 0;
    struct { int aspect, level, levels, layer, layers; } subresourceRange{};
};
struct { int device = 0; } dev;
struct Texture { VkImage image = 0; int format = 0; uint64_t last_frame = 0, last_value = 0; };

static uint64_t frame_no = 0, submitted = 0, completed = 0, destroyed = 0;
static uint64_t texture_frame_no() { return frame_no; }
static uint64_t vk_retirement_value() { return submitted + 1; }   // (the submission being recorded)
static uint64_t vk_timeline_completed() { return completed; }
static uint64_t dlss_async_retirement_value() { return 0; }   // (no async upscale here)
static uint64_t dlss_async_completed() { return 0; }
static uint64_t texture_destroy_generation() { return destroyed; }
static void texture_transition_layout(VkCommandBuffer, Texture*, int) {}

static std::map<VkImageView, uint64_t> alive;   // (each view made and not destroyed: the last submission that reads it)
static VkImageView next_view = 1;
static int destroyed_in_use = 0;
static VkResult vkCreateImageView(int, const VkImageViewCreateInfo*, const void*, VkImageView* out) {
    *out = next_view++;
    alive[*out] = 0;
    return VK_SUCCESS;
}
static void vkDestroyImageView(int, VkImageView view, const void*) {
    if (alive.at(view) > completed) destroyed_in_use++;
    alive.erase(view);
}

struct State {
#include "cut/frees_temporal_dead.inc"
    std::mutex mu;
    std::vector<Dead> dead;
    std::unordered_map<VkImage, VkImageView> depth_views;
    uint64_t depth_views_gen = 0;
};
static State& st() { static State s; return s; }
#include "cut/scene_depth_views.inc"

// Plays frames that each sample the scene's depth once, with no upscaler: a texture is destroyed every `every` frames
// (loads and cutscenes: 1), and the GPU is `behind` submissions late. The most views there were at once.
static size_t play(int frames, int every, uint64_t behind) {
    static Texture depth{.image = 7};
    size_t most = 0;
    for (int i = 0; i < frames; i++) {
        frame_no++;
        if (i % every == 0) destroyed++;
        const VkImageView view = temporal_scene_depth_view(0, &depth);
        REQUIRE_MESSAGE(alive.count(view) == 1, "the view given is one that is not destroyed");
        alive[view] = submitted + 1;
        submitted++;
        completed = std::max(completed, submitted > behind ? submitted - behind : 0);
        most = std::max(most, alive.size());
    }
    return most;
}

TEST_CASE("with no upscaler, the scene depth's old views are destroyed once the GPU is done with them") {
    // (freed from the 5th frame on: the view in use and at most 5 waiting)
    const size_t steady = play(10000, 1, 2);
    CHECK_MESSAGE(steady <= 6, "a texture destroyed every frame for 10000 frames: expected 6 views at most, seen ", steady);
    // (the GPU 48 submissions late, as with no window: as many views wait for it, and none is destroyed before)
    const size_t late = play(10000, 1, 48);
    CHECK_MESSAGE(late <= 50, "the same with the GPU 48 submissions late: expected 50 views at most, seen ", late);
    CHECK_MESSAGE(destroyed_in_use == 0, "views destroyed that the GPU may still read: expected 0, seen ", destroyed_in_use);
}

TEST_CASE("the scene depth's view is kept while no texture is destroyed") {
    destroyed++;
    play(1, 1, 2);
    const VkImageView before = next_view;
    play(100, 1000, 2);   // (its first frame destroys one)
    CHECK_MESSAGE(next_view - before == 1, "views made in 100 frames after one texture was destroyed: expected 1, seen ", next_view - before);
}
