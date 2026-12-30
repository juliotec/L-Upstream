// (longshot) A picture for each eye of the headset (vk_stereo.h): the images with a layer for each eye, and a second view beside each
// of their views, and which submissions are drawn for both. The cameras' copies: stereo_uniforms.h; the right eye's passes:
// stereo_echo.h; both in vk_draw.cpp.
#include "vk_stereo.h"

#include <chrono>
#include <mutex>
#include <unordered_set>
#include <utility>

#include "echo_tables.h"
#include "settings/options.h"
#include "settings/output.h"
#include "stereo_rules.h"
#include "vk_draw.h"
#include "vk_headset.h"
#include "vk_internal.h"
#include "vk_recorder.h"
#include "vk_texture.h"
#include "vk_work.h"   // (after the others: counts the commands that do GPU work, for full_barrier)

namespace lsvk::stereo {

alignas(64) std::atomic<bool> started{false};   // (asked at every draw and buffer: beside nothing that is written meanwhile)
rec::ViewTable* right_views = nullptr;
Counts counts;

namespace {
Submissions submissions;
std::atomic<Apart> places{};
static_assert(std::atomic<Apart>::is_always_lock_free);

std::mutex images_mu;   // (a leaf)
std::unordered_set<VkImage> images;   // (the ones with a layer for each eye, alive)
std::atomic<int64_t> views_made{0}, views_gone{0}, views_failed{0}, views_other{0};
PFN_vkCreateImageView make_one = nullptr;
PFN_vkDestroyImageView drop_one = nullptr;

struct Sizes {
    uint32_t out_w = 0, out_h = 0, scene_w = 0, scene_h = 0;
};
/// The picture's size and the 3D's (0: the game's own dynamic size)
Sizes sizes() {
    Sizes s;
    game_size(1, s.out_w, s.out_h);
    upscale_input_largest(s.out_w, s.out_h, false, s.scene_w, s.scene_h);
    return s;
}

/// vkCreateImageView with two eyes: a view of an eyes' image is of the left's layer, and the right's is made with it. Done here, not
/// where each view is made: they are made in some sixty places, and one forgotten would show the left eye's picture to both
VKAPI_ATTR VkResult VKAPI_CALL make_views(VkDevice device, const VkImageViewCreateInfo* ci, const VkAllocationCallbacks* a, VkImageView* out) {
    bool eyes;
    {
        std::lock_guard lk(images_mu);
        eyes = images.contains(ci->image);
    }
    if (!eyes) return make_one(device, ci, a, out);
    VkImageViewCreateInfo one = *ci;
    if (one.subresourceRange.layerCount == VK_REMAINING_ARRAY_LAYERS) one.subresourceRange.layerCount = 1;   // (the layers it is known to have)
    const VkResult r = make_one(device, &one, a, out);
    if (r != VK_SUCCESS) return r;
    if (one.subresourceRange.baseArrayLayer != 0 || one.subresourceRange.layerCount != 1) return views_other++, r;   // (made for both eyes)
    one.subresourceRange.baseArrayLayer = 1;
    VkImageView right = VK_NULL_HANDLE;
    if (make_one(device, &one, a, &right) != VK_SUCCESS) right = VK_NULL_HANDLE;
    if (right && right_views->put((uint64_t)*out, (uint64_t)right)) return views_made++, r;
    if (right) drop_one(device, right, a);
    right_views->put((uint64_t)*out, 0);   // (an eye's view with no twin: the recorder counts it)
    if (views_failed++ < 4) logf_at(log_warn, "vk: stereo: a view for the right eye could not be made or kept: it sees the left's");
    return r;
}
VKAPI_ATTR void VKAPI_CALL drop_views(VkDevice device, VkImageView v, const VkAllocationCallbacks* a) {
    uint64_t right = 0;
    if (v) {   // (before the left's: its handle may be another view's at once)
        if (right_views->find((uint64_t)v, right) != rec::ViewTable::Found::twin) right = 0;
        right_views->drop((uint64_t)v);
    }
    drop_one(device, v, a);
    if (right) views_gone++, drop_one(device, (VkImageView)right, a);
}
}  // namespace

void start() {
    const LsSettings& at = settings_start();
    // (the row is Third person's: with the View on Screen in the room it is not shown, and the upscalers it keeps out stay)
    if (on() || !at.headset || at.headset_view != 1 || !at.headset_stereo) return;
    const char* const why = !headset::on()                  ? "no headset"
                            : rec::mode() != rec::THREAD || !replay_render_thread_on() ? "Threaded rendering is off, and the recorder thread draws the right eye"
                            : !rec::fast_active()           ? "RX_VK_RECORDER_FAST=0"
                                                            : nullptr;
    if (why) return logf_at(log_warn, "vk: stereo: one picture for both eyes: %s", why);
    right_views = new rec::ViewTable;
    make_one = ::vkx::vkCreateImageView, drop_one = ::vkx::vkDestroyImageView;
    ::vkx::vkCreateImageView = make_views, ::vkx::vkDestroyImageView = drop_views;
    occ_per_draw = 2;
    started.store(true, std::memory_order_release);
    logf("vk: stereo: a picture for each eye");
}

bool one_history(bool wanted) { return wanted && !on(); }
Eyes eyes_now() { return on() ? headset::eyes_drawn() : Eyes{}; }
void submitted(uint64_t value, const Eyes& eyes) {
    if (on()) submissions.note(value, eyes);
}
bool submission_begins(uint64_t value) {
    if (!on()) return false;
    const bool was = submissions.once();
    const Submissions::Begun b = submissions.begins(value);
    set_apart({{b.eyes.x[0], b.eyes.x[1]}});
    if (was != submissions.once())
        logf("vk: stereo: submission %llu: %s", (unsigned long long)value, was ? "drawn for each eye from here" : "no head: drawn once from here");
    return b.refill;
}
uint32_t picture_layers(uint64_t value, const Texture* shown) {
    return on() && (submissions.picture(value) & (shown && shown->eyes == 2)) ? 2 : 1;
}
bool drawn_once() { return submissions.once(); }
void dispatch_right(VkCommandBuffer cmd, VkPipelineLayout layout, uint32_t n, const VkWriteDescriptorSet* w, uint32_t x, uint32_t y) {
    if (!on() || drawn_once()) return;
    VkWriteDescriptorSet right[4];
    VkDescriptorImageInfo images[4];   // (one image each; a stand-in has two or three)
    if (n > std::size(right)) return;
    bool writes = false;
    for (uint32_t i = 0; i < n; i++) {
        if (!w[i].pImageInfo) return;
        right[i] = w[i], images[i] = *w[i].pImageInfo, right[i].pImageInfo = &images[i];
        images[i].imageView = right_view(images[i].imageView);
        writes |= w[i].descriptorType == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE && images[i].imageView != w[i].pImageInfo->imageView;
    }
    if (!writes) return;
    full_barrier(cmd);   // (an image of its own may be both's)
    vkCmdPushDescriptorSetKHR(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, 0, n, right);
    vkCmdDispatch(cmd, x, y, 1);
    counts.dispatches.fetch_add(1, std::memory_order_relaxed);
}

void set_apart(const Apart& now) { places.store(now, std::memory_order_relaxed); }
Apart apart() { return places.load(std::memory_order_relaxed); }

bool eye_size(uint32_t w, uint32_t h) {
    const Sizes s = sizes();
    return stereo_rules::eye_image({w, h, 1, 1, 1, 1, true, true}, s.out_w, s.out_h, s.scene_w, s.scene_h);
}

VkImageView right_view(VkImageView left) {
    uint64_t right = 0;
    return on() && right_views->find((uint64_t)left, right) == rec::ViewTable::Found::twin ? (VkImageView)right : left;
}

uint32_t eyes_of(const VkImageCreateInfo& ci, bool as_target, bool sparse) {
    if (!on() || sparse) return 1;
    const Sizes s = sizes();
    const bool texels = !(ci.flags & VK_IMAGE_CREATE_BLOCK_TEXEL_VIEW_COMPATIBLE_BIT);
    const stereo_rules::Image i{ci.extent.width, ci.extent.height, ci.extent.depth, ci.arrayLayers, ci.mipLevels, (uint32_t)ci.samples,
                                ci.imageType == VK_IMAGE_TYPE_2D && texels, as_target};
    const bool yes = stereo_rules::eye_image(i, s.out_w, s.out_h, s.scene_w, s.scene_h);
    if (yes || (as_target && texels)) {   // (each kind said once: no shadow map may be the eyes', and every picture of the view must)
        static std::mutex mu;
        static std::unordered_set<uint64_t> told;
        const uint64_t kind = (uint64_t)i.w << 40 ^ (uint64_t)i.h << 20 ^ (uint64_t)i.layers << 12 ^ (uint64_t)ci.format << 2 ^ (uint64_t)as_target << 1 ^ (uint64_t)yes;
        std::lock_guard lk(mu);
        if (told.size() < 200 && told.insert(kind).second)
            logf("vk: stereo: %s %ux%ux%u x%u levels %u samples %u format %d, %s (picture %ux%u, 3D %ux%u)", yes ? "an eye's image" : "not an eye's",
                 i.w, i.h, i.depth, i.layers, i.levels, i.samples, (int)ci.format, as_target ? "drawn into" : "sampled or stored into",
                 s.out_w, s.out_h, s.scene_w, s.scene_h);
    }
    return yes ? 2 : 1;
}
void image_made(VkImage image, uint32_t eyes) {
    if (eyes != 2 || !image) return;
    std::lock_guard lk(images_mu);
    images.insert(image);
}
void image_gone(VkImage image) {
    if (!on()) return;
    std::lock_guard lk(images_mu);
    images.erase(image);
}

uint64_t picture() { return submissions.drawing(); }
void tell() {
    if (!on()) return;
    using Clock = std::chrono::steady_clock;
    static Clock::time_point said = Clock::now();
    static int64_t pictures = 0;
    pictures++;
    if (Clock::now() - said < std::chrono::seconds(10)) return;
    said = Clock::now();
    const double f = (double)std::exchange(pictures, 0);
    const auto take = [&](std::atomic<int64_t>& a) { return (double)a.exchange(0, std::memory_order_relaxed) / f; };
    logf("vk: stereo: a frame's passes for both eyes %.1f, the left's alone %.1f, ended for the ring %.2f; dispatches %.1f, the left's alone "
         "%.1f; buffers for each %.1f, not made %.1f; copies %.1f, a left depth attached before %.1f; descriptors built again %.1f",
         take(counts.passes), take(counts.passes_left), take(counts.passes_long), take(counts.dispatches), take(counts.dispatches_left),
         take(counts.buffers), take(counts.buffers_left), take(counts.copies), take(counts.depth_again), take(counts.built_again));
    size_t alive;
    {
        std::lock_guard lk(images_mu);
        alive = images.size();
    }
    logf("vk: stereo: a frame of %.0f: %.0f draws into the eyes' images, %.1f of them into others too; cameras copied %.1f, "
         "used again %.0f; not copied: written by the GPU %.1f, no room %.1f; uploads for both eyes %.2f",
         f, take(counts.draws), take(counts.draws_mixed), take(counts.made), take(counts.again), take(counts.gpu_wrote),
         take(counts.no_room), take(counts.uploads));
    logf("vk: stereo: %zu eyes' images alive; the right eye's views: %lld made, %lld gone, %lld refused; %lld views of both layers", alive,
         (long long)views_made.load(), (long long)views_gone.load(), (long long)views_failed.load(), (long long)views_other.load());
}

}  // namespace lsvk::stereo
