// (longshot) The Insert menu's panel between the presenting thread and the headset's (vk_headset_panel.h): whether it is up,
// and its pictures, a few images drawn in turn. The laser and the holds that open the menu are vk_headset_controls.cpp's.
// Made as the menu first opens with the headset on; nothing here is called with it off.
#include "vk_headset_panel.h"

#include <atomic>
#include <mutex>

#include "headset_panel.h"
#include "headset_rules.h"

namespace lsvk::headset::panel {
namespace {

// (one being read, the newest done, and two the GPU has yet to do; made as they are needed)
constexpr int kSlots = 4;

struct Slot {
    VkImage image = VK_NULL_HANDLE;
    VmaAllocation memory = nullptr;
    VkImageView view = VK_NULL_HANDLE;
};

struct State {
    std::atomic<bool> running{false};
    std::atomic<uint64_t> opening{0};
    uint64_t openings = 0;     // (the presenting thread's: the menu's openings so far)
    Slot slots[kSlots];        // (the presenting thread's; the headset's reads the one in reading)
    std::atomic<VkSemaphore> timeline{VK_NULL_HANDLE};   // (a window's presents: signalled as each picture is done)
    uint64_t signalled = 0;    // (the presenting thread's: the last value a present was given to signal)
    std::mutex mu;             // (a leaf: what follows)
    uint64_t values[kSlots]{};
    uint64_t opened[kSlots]{};   // (which opening each picture is of)
    int reading = -1;
    headset_panel::Handover moved;   // (its own lock, a leaf too)
};
State& st() {
    static State& s = *new State;   // (never destroyed: the headset's thread may still ask at exit)
    return s;
}

/// The timeline the pictures are done on. Headless they are drawn in the replay's own recording, which signals the replay's. A
/// window's are in the present's copy, which goes to the queue after it and signals none of that one: a timeline of their own
VkSemaphore timeline() { return dev.offscreen ? vk_timeline() : st().timeline.load(std::memory_order_acquire); }
uint64_t done() {
    if (dev.offscreen) return vk_timeline_completed();
    const VkSemaphore own = timeline();
    uint64_t v = 0;
    return own && vkGetSemaphoreCounterValue(dev.device, own, &v) == VK_SUCCESS ? v : 0;
}

bool make_timeline() {
    State& s = st();
    if (dev.offscreen || s.timeline.load(std::memory_order_relaxed)) return true;
    VkSemaphoreTypeCreateInfo ti{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO};
    ti.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE;
    const VkSemaphoreCreateInfo ci{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, &ti};
    VkSemaphore made = VK_NULL_HANDLE;
    if (vkCreateSemaphore(dev.device, &ci, nullptr, &made) != VK_SUCCESS) return false;
    s.timeline.store(made, std::memory_order_release);
    return true;
}

bool make(Slot& sl, VkFormat format) {
    if (sl.view) return true;
    VkImageCreateInfo ci{VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
    ci.imageType = VK_IMAGE_TYPE_2D;
    ci.format = format;
    ci.extent = {headset_panel::kWide, headset_panel::kHigh, 1};
    ci.mipLevels = ci.arrayLayers = 1;
    ci.samples = VK_SAMPLE_COUNT_1_BIT;
    ci.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
    if (!create_image(ci, sl.image, sl.memory)) return sl = {}, false;
    VkImageViewCreateInfo vi{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
    vi.image = sl.image, vi.viewType = VK_IMAGE_VIEW_TYPE_2D, vi.format = format;
    vi.subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
    if (vkCreateImageView(dev.device, &vi, nullptr, &sl.view) == VK_SUCCESS) return true;
    destroy_image(sl.image, sl.memory);
    return sl = {}, false;
}

}  // namespace

bool open(bool menu) {
    State& s = st();
    const bool up = menu && s.running.load(std::memory_order_acquire);
    if (up != (s.opening.load(std::memory_order_relaxed) != 0)) s.opening.store(up ? ++s.openings : 0, std::memory_order_release);
    return up;
}

// doc: docs/dev/reference/headset.md#the-menus-panel
bool target(Target& out) {
    State& s = st();
    const VkFormat format = picture_format();
    const uint64_t now = done();
    int k;
    {
        std::lock_guard lk(s.mu);
        k = headset_rules::free_slot(s.values, kSlots, now, s.reading);
        if (k < 0) return false;
        s.values[k] = 0;
    }
    if (!make_timeline() || !make(s.slots[k], format)) {
        static bool told;
        if (!told) told = true, logf_at(log_warn, "vk: headset: no memory for the menu's panel");
        return false;
    }
    out = {s.slots[k].image, s.slots[k].view, format, k};
    return true;
}

VkSemaphoreSubmitInfo drawn(const Target& t, uint64_t replay_value, bool whole) {
    State& s = st();
    VkSemaphoreSubmitInfo signal{VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO};
    signal.semaphore = timeline();
    signal.value = replay_value ? replay_value : ++s.signalled;
    signal.stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    std::lock_guard lk(s.mu);
    s.values[t.slot] = signal.value;
    s.opened[t.slot] = whole ? s.opening.load(std::memory_order_relaxed) : 0;   // (0: no opening's)
    return signal;
}

bool moved(headset_panel::Saved& out) { return st().moved.take(out); }
void put(const headset_panel::Saved& spot) { st().moved.put(spot); }
void reset() { st().moved.reset(); }
bool reset_asked() { return st().moved.reset_asked(); }

void running(bool yes) { st().running.store(yes, std::memory_order_release); }
uint64_t opening() {
    const State& s = st();
    return s.running.load(std::memory_order_relaxed) ? s.opening.load(std::memory_order_acquire) : 0;
}

bool picture_take(uint64_t opening, uint64_t after, Picture& out) {
    State& s = st();
    const uint64_t now = done();
    std::lock_guard lk(s.mu);
    const int k = headset_rules::newest_slot(s.values, kSlots, now);
    if (k < 0 || s.values[k] <= after || s.opened[k] != opening) return false;
    s.reading = k;
    out = {s.slots[k].image, headset_panel::kWide, headset_panel::kHigh, s.values[k], timeline(), {}};
    return true;
}
void picture_give() {
    State& s = st();
    std::lock_guard lk(s.mu);
    s.reading = -1;
}

}  // namespace lsvk::headset::panel
