// Which of the pictures a game hands its own upscaler in a frame is the scene, for frame generation (vk_fsr3_inputs.cpp
// prepare_given): the largest. A game may upscale a portrait or a small view beside it, before or after.
#pragma once

#include <cstdint>

namespace lsvk::given_frame {

/// The picture taken last: the frame it was handed over in, its size, and when, in milliseconds
struct Last {
    bool any = false;
    uint64_t frame = 0;
    uint32_t width = 0, height = 0;
    double at = 0.0;
};
/// How many frames on the last one still tells: past them the game stopped, or drew at another size
inline constexpr uint64_t kFrames = 2;

struct Choice {
    bool take = false;         ///< this picture is the frame's scene (as far as the frame has come)
    bool reset = false;        ///< nothing before it to move from
    float frame_ms = 16.667f;  ///< since the one before
};

/// A picture of width by height handed over in `frame`. Smaller than the last one's a frame or two before, it is not the scene: taken,
/// it would start the history again at each of the two. A scene that is drawn smaller from now on is taken when the larger one is old
inline Choice choose(const Last& last, uint64_t frame, uint32_t width, uint32_t height, bool asked_reset, double now) {
    const bool fresh = last.any && frame - last.frame <= kFrames;
    const uint64_t area = (uint64_t)width * height, before = (uint64_t)last.width * last.height;
    if (fresh && (before > area || (before == area && last.frame == frame))) return {};
    Choice c;
    c.take = true;
    c.reset = asked_reset || !fresh || last.width != width || last.height != height;
    if (!c.reset) c.frame_ms = (float)(now - last.at < 250.0 ? now - last.at : 250.0);
    return c;
}

} // namespace lsvk::given_frame
