// The menu panel's pictures between the presenting thread and the headset's (vk_headset_panel.cpp): the headset is given the
// newest picture the GPU has done of the opening it asks for, never one of another opening nor one that was not drawn whole,
// and the one it reads is not drawn into meanwhile. Headless: done as the replay's timeline says.
#include <atomic>
#include <cstdint>
#include <mutex>
#include "check.h"

#include "gpu/vk/headset_panel_move.h"

// (Vulkan as the cut code uses it)
using VkImage = int*;
using VkImageView = int*;
using VkSemaphore = int*;
using VmaAllocation = int*;
enum VkFormat { VK_FORMAT_UNDEFINED, kFormat };
enum VkStructureType { VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO = 1 };
constexpr unsigned long long VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT = 0x10000;
#define VK_NULL_HANDLE nullptr
struct VkSemaphoreSubmitInfo { VkStructureType sType; const void* pNext; VkSemaphore semaphore; uint64_t value; unsigned long long stageMask; unsigned deviceIndex; };

namespace lsvk::headset::panel {
struct Target { VkImage image; VkImageView view; VkFormat format; int slot = -1; };   // (vk_headset_panel.h's)
struct Stamp {};
struct Picture { VkImage image; uint32_t w, h; uint64_t value; VkSemaphore done; Stamp head; };   // (vk_headset_picture.h's)
struct Slot;
static int images[8], replay_timeline;
static uint64_t gpu_done = 0;   // (the replay's timeline now)
VkSemaphore timeline() { return &replay_timeline; }
uint64_t done() { return gpu_done; }
VkFormat picture_format() { return kFormat; }
bool make_timeline() { return true; }
bool make(Slot& sl, VkFormat format);
enum LogLevel { log_warn };
void logf_at(LogLevel, const char*, ...) {}
#include "cut/headset_panel_picture.inc"
bool make(Slot& sl, VkFormat) {
    static int made = 0;
    if (!sl.image) sl.image = sl.view = &images[made++];
    return true;
}
}  // namespace lsvk::headset::panel

namespace {
using namespace lsvk::headset::panel;
/// A picture drawn, done when the timeline reaches value: its image, none when every one is in use
VkImage draw(uint64_t value, bool whole = true) {
    Target t{};
    if (!target(t)) return nullptr;
    drawn(t, value, whole);
    return t.image;
}
}  // namespace

TEST_CASE("the panel's pictures: the newest done, of the opening asked for, whole, not drawn into while read") {
    Picture p{};
    CHECK_MESSAGE(!open(true), "no session: expected no panel");
    running(true);
    REQUIRE(open(true));
    const uint64_t first = opening();
    CHECK_MESSAGE(first != 0, "the menu open: expected an opening");
    const VkImage a = draw(5);
    gpu_done = 4;
    CHECK_MESSAGE(!picture_take(first, 0, p), "not done yet: expected none");
    gpu_done = 5;
    REQUIRE(picture_take(first, 0, p));
    CHECK_MESSAGE((p.image == a && p.value == 5), "done: expected that picture");

    // (it is read until picture_give: every other image is drawn into, never that one)
    for (uint64_t v = 6; v < 12; v++) {
        const VkImage other = draw(v);
        CAPTURE(v);
        CHECK_MESSAGE(other != a, "being read: expected another image drawn into");
        gpu_done = v;
    }
    CHECK_MESSAGE(!picture_take(first, 11, p), "none newer than the last: expected none");
    REQUIRE(picture_take(first, 5, p));
    CHECK_MESSAGE(p.value == 11, "expected the newest");
    picture_give();

    // (the menu closed and opened again)
    open(false);
    CHECK_MESSAGE(opening() == 0, "the menu closed: expected no opening");
    open(true);
    const uint64_t second = opening();
    CHECK_MESSAGE((second != 0 && second != first), "opened again: expected another opening");
    CHECK_MESSAGE(!picture_take(second, 0, p), "opened again, nothing drawn since: expected none of the last opening's pictures");
    draw(12, false), gpu_done = 12;
    CHECK_MESSAGE(!picture_take(second, 0, p), "a picture not drawn whole: expected none");
    draw(13), gpu_done = 13;
    CHECK_MESSAGE(picture_take(second, 0, p), "drawn whole: expected it");
    picture_give();

    int waiting = 0;   // (none done any more: the images run out, and the newest done stays for the headset)
    for (uint64_t v = 14; draw(v); v++) REQUIRE(++waiting < 8);
    CHECK_MESSAGE((picture_take(second, 0, p) && p.value == 13), "every other image in use: expected the newest done still");
    picture_give();
    running(false);
    CHECK_MESSAGE(opening() == 0, "the session over: expected no opening");
}
