// (longshot) Whether the headset's reticle, when the game side lists it for the world layer, really comes to be drawn: told
// back to it each present (game/game.h game_world_draws), for it leaves its own flat reticle out only while that is so. That a
// list is asked for says nothing of it: a picture whose format cannot be blended into, or a pipeline that was not made, is
// asked for lists and draws none. No Vulkan: vk_world_layer.cpp says what came of each picture, gpu/vk/tests/world/ runs it.
#pragma once

#include <atomic>
#include <cstdint>

namespace world_shown {

/// Presents in a row with the marks listed before the word is no. Few refusals: the picture or the pipeline is what it is.
/// More with the marks not drawn for no lasting reason (no scene this frame, no room for their picture yet): the first
/// frames of a mark are no failure
constexpr uint32_t kRefused = 3, kMissed = 10;

class Shown {
public:
    /// The marks were drawn into a picture, for both eyes
    void took() {
        uint8_t none = kNone;
        last_.compare_exchange_strong(none, kTook, std::memory_order_relaxed);
    }
    /// A picture could not be drawn on, and none like it can, or there was no room for the quads: counts over another
    /// picture's took() the same present
    void refused() { last_.store(kNot, std::memory_order_relaxed); }
    /// The marks can never be drawn by this device. True the first time
    bool never() { return !never_.exchange(true, std::memory_order_relaxed); }

    /// One present, `marks` whether the newest list has the marks: whether they are drawn. A no stands while they are
    /// listed, so that the game side hears it; it lists them no more then, and with none listed all is as new: nothing is
    /// looked at or counted until it lists them again. (By one thread; the others by any)
    bool present(bool marks) {
        const uint8_t last = last_.exchange(kNone, std::memory_order_relaxed);
        if (!marks) bad_ = missed_ = 0, failed_ = false;
        else if (last == kTook) bad_ = missed_ = 0;
        else if (last == kNot ? ++bad_ >= kRefused : ++missed_ >= kMissed) failed_ = true;
        return !failed_ && !never_.load(std::memory_order_relaxed);
    }

private:
    enum : uint8_t { kNone, kTook, kNot };
    std::atomic<uint8_t> last_{kNone};
    std::atomic<bool> never_{false};
    uint32_t bad_ = 0, missed_ = 0;
    bool failed_ = false;
};

}  // namespace world_shown
