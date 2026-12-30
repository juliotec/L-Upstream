/* (longshot) The rows at the top of Third person's picture that neither eye is shown, left out of the game's draws by their
   scissor (docs/dev/reference/headset.md#the-rows-no-eye-is-shown). One symmetric picture holds both eyes, so a headset that looks
   further down than up has such rows. Plain functions and one word, no Vulkan and no OpenXR: the share of the picture comes
   with each submission (its own frame's: vk_headset.h left_out_drawn), the word is set as its replay begins and read by each
   draw's dynamic state (vk_draw.cpp), and the picture presented lacks what its own submissions left out (Submissions). 0, one
   test a draw, with the headset off, on the screen in the room and on a headset with no such rows. */
#pragma once

#include <algorithm>
#include <atomic>
#include <bit>
#include <cstdint>
#include <utility>

namespace lsvk::unseen_rows {

/// Kept past the eyes' own cuts, a share of the picture's height (32 rows of 2208): what the filters over the scene read
/// beside a row an eye is shown
constexpr float kGuard = 0.0145f;

/// What is left out of a picture whose top `share` no eye is shown: a share of its height, in whole 512ths, so a runtime whose
/// angles tremble by less moves neither the window's part nor the HUD
inline float left_out(float share) {
    return share > kGuard && share < 1 ? (float)(int)((share - kGuard) * 512) / 512 : 0;
}

/// The rows of a target (or picture) of h that hold it: whole pairs, never more than it
inline uint32_t rows(float out, uint32_t h) {
    return out > 0 && out < 1 ? (uint32_t)(out * (float)h) & ~1u : 0;
}

/// The share (its bits) and the picture's size in one word; 0 when nothing is left out
inline uint64_t pack(float out, uint32_t w, uint32_t h) {
    if (!rows(out, h) || w < 64 || h < 64 || w > 65535 || h > 65535) return 0;
    return (uint64_t)std::bit_cast<uint32_t>(out) << 32 | (uint64_t)w << 16 | (uint64_t)h;
}

/// What the draws replayed now leave out (pack; the replay's thread writes it as a submission's replay begins: run_submit)
inline std::atomic<uint64_t> now{0};
/// A submission's replay begins (or goes on): its share for the draws to come. None once the headset is off: a session can be lost
/// in mid-game, and the game goes on in the window. Whether they leave rows out
inline bool begins(bool headset, float share, uint32_t w, uint32_t h) {
    const uint64_t v = headset ? pack(share, w, h) : 0;
    if (now.load(std::memory_order_relaxed) != v) now.store(v, std::memory_order_relaxed);
    return v != 0;
}

/// The rows left out of a draw into a target of tw x th. shadow_map: a depth alone of a shadow map's format, which an eye's
/// picture can have the shape of; counted: a box the game counts the samples of, whole, so that what waits past the picture's
/// edge is in the game's lists before the head turns to it. A target takes part when it has the picture's shape, within a pixel
/// and a 128th of its width, and more than half its size: the scene's and the picture's own. The glow's and the effects' small
/// ones, and the game's 8x8 of numbers, are whole
inline uint32_t of(uint64_t v, uint32_t tw, uint32_t th, bool shadow_map, bool counted) {
    if (!v || !tw || !th || shadow_map || counted) return 0;
    const int64_t w = (int64_t)(v >> 16) & 0xFFFF, h = (int64_t)v & 0xFFFF;
    if ((int64_t)th * 2 <= h) return 0;
    const int64_t off = (int64_t)tw * h - (int64_t)th * w;   // (the scene's width is rounded: 1552x1656 for 2064x2208)
    if ((off < 0 ? -off : off) > (int64_t)(tw / 128 + 1) * h) return 0;
    return rows(std::bit_cast<float>((uint32_t)(v >> 32)), th);
}

/// Each submission's share, from the game's submit to its replay, which may stop at a wait and go on after later ones began: by
/// its value, the newest 512. One not found is drawn whole. And from its replay to its picture's present, so that the window
/// leaves out what was not drawn, however long after and with the headset gone since. The replay's thread
class Submissions {
public:
    void note(uint64_t value, float out) { at_[value % kKept] = {value, out, 0}; }
    /// Its draws, or a piece of them, are replayed without those rows (begins)
    void cut(uint64_t value) {
        One& o = at_[value % kKept];
        if (o.value == value) o.cut = o.out, newest_cut_ = std::max(newest_cut_, value);
    }
    /// What the picture presented as `value` has not: the most that any submission since the present before it left out (submissions
    /// and presents are numbered together; a later one's may be replayed before a held present). With none since, it is the
    /// picture before again. One test when nothing was cut
    float picture(uint64_t value) {
        const uint64_t before = std::exchange(presented_, value);
        if (newest_cut_ <= before && shown_ == 0) return 0;
        bool drawn = false;
        float most = 0;
        for (uint64_t v = std::max(before, value - std::min(value, kKept)) + 1; v < value; v++)
            if (const One& o = at_[v % kKept]; o.value == v) drawn = true, most = std::max(most, o.cut);
        if (drawn) shown_ = most;
        return shown_;
    }
    float of(uint64_t value) const {
        const One& o = at_[value % kKept];
        return o.value == value ? o.out : 0;
    }

private:
    static constexpr uint64_t kKept = 512;
    struct One {
        uint64_t value = ~0ull;
        float out = 0, cut = 0;   // (asked for at its submit; left out by its replay)
    };
    One at_[kKept];
    uint64_t newest_cut_ = 0, presented_ = 0;   // (the newest submission cut; the last present)
    float shown_ = 0;                           // (the last picture's)
};

/// The window's part of a picture of h rows with `top` of them left out: the rest
struct Window {
    float share = 0;   // (left out at the top, a share of the picture's height)
    /// The picture's shape `aspect`, as the window shows it (0 or less: as given)
    float shape(float aspect) const { return aspect > 0 ? aspect / (1 - share) : aspect; }
    /// The whole picture's rectangle (x y w h) from the one its shown part has in the window: its top is above it
    void whole(float rect[4]) const {
        const float h = rect[3] / (1 - share);
        rect[1] -= h - rect[3], rect[3] = h;
    }
};
/// (the presenting thread's, for the window's own drawing over the picture: vk_ui.cpp)
inline std::atomic<float> window_share{0};
inline Window window() { return {window_share.load(std::memory_order_relaxed)}; }

}  // namespace lsvk::unseen_rows
