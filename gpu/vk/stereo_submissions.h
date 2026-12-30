// (longshot) Which of the game's submissions are drawn for each eye, and which picture holds one for each (vk_stereo.h). As with the rows
// no eye is shown (unseen_rows.h Submissions): each submission has the eyes of the head its own frame is drawn with, noted by its number
// at the game's submit, as its replay may stop at a wait and go on after later ones began. The replay's thread; no Vulkan, no game.
#pragma once

#include <algorithm>
#include <cstdint>
#include <utility>

namespace lsvk::stereo {

/// The eyes a frame is drawn with: each one's place sideways from the head, metres, right positive (left, right). pose: the head's
/// number (vk_headset.h Stamp); 0: the frame has no head (the title, a movie, the pause menu, a load), and one picture is both eyes'
struct Eyes {
    uint64_t pose = 0;
    float x[2] = {0, 0};
};

class Submissions {
public:
    /// (pictures in a row with no head after which only the left eye's is drawn: a gap in play shorter than that costs no refill)
    static constexpr int kOnceAfter = 30;

    /// (presents are numbered with them: a number left out between two submissions is a present's, and another picture begins)
    void note(uint64_t value, const Eyes& eyes) {
        if (value != noted_ + 1) pictures_++;
        noted_ = value;
        at_[value % kKept] = {value, eyes, false, pictures_};
    }
    /// Its replay begins, or goes on after a wait: the eyes it is drawn with (one not found has none). refill: the right eye's pictures
    /// were not kept up until now, and are to be made the left's before anything is drawn
    struct Begun {
        Eyes eyes;
        bool refill = false;
    };
    Begun begins(uint64_t value) {
        One& o = at_[value % kKept];
        const Eyes eyes = o.value == value ? o.eyes : Eyes{};
        if (o.value == value) drawing_ = o.picture;
        if (eyes.pose) o.begun = true, without_ = 0;
        const bool was = std::exchange(once_, without_ >= kOnceAfter);
        return {eyes, was && !once_};
    }
    /// Only the left eye's pictures are drawn now
    bool once() const { return once_; }
    /// The number of the picture that the submission being replayed is of
    uint64_t drawing() const { return drawing_; }
    /// The picture presented as value: whether it was drawn for each eye, by the submissions since the present before it (they and the
    /// presents are numbered together; a later one's may be replayed before a held present). With none since, it is that picture again
    bool picture(uint64_t value) {
        const uint64_t before = std::exchange(presented_, value);
        bool any = false, each = false;
        for (uint64_t v = std::max(before, value - std::min(value, kKept)) + 1; v < value; v++)
            if (const One& o = at_[v % kKept]; o.value == v) any = true, each |= o.begun;
        if (any) shown_ = each, without_ = each ? 0 : without_ + 1;
        return shown_;
    }

private:
    static constexpr uint64_t kKept = 512;
    struct One {
        uint64_t value = ~0ull;
        Eyes eyes;
        bool begun = false;   // (replayed, with a head)
        uint64_t picture = 0;
    };
    One at_[kKept];
    uint64_t presented_ = 0, noted_ = 0, pictures_ = 1, drawing_ = 1;
    int without_ = 0;     // (pictures with no head since the last with one)
    bool once_ = false, shown_ = false;
};

}  // namespace lsvk::stereo
