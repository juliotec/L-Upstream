// What of a texture the GPU drew is not in its guest memory yet (texture_flush_to_guest, vk_texture.cpp).
//
// A flush is asked for a range, which may hold only a part of a texture: a smaller texture over the same memory read by the CPU, a
// page about to be mapped elsewhere. The rest is still in the image alone, so it stays to be flushed. The part written is not
// written again for the same drawing: its memory may be the CPU's, or another texture's, by then.
//
// Once nothing is left the memory is the texture's content, as after one flush of all of it, whichever flush was the last:
//
//   after a flush                         | left      | listed | the image stays the content (gpu_written)
//   the read-back did not come            | as before | yes    | yes
//   a part of it                          | the rest  | yes    | yes
//   the last part, or all of it           | nothing   | no     | no: CPU writes count, those since the first part too
//   the last part, some of it not mapped  | nothing   | no     | yes, until it is drawn again: those texels are nowhere else
//   drawn again, whatever came before     | all of it | yes    | yes
#pragma once
#include <algorithm>
#include <cstdint>
#include <utility>
#include <vector>

namespace lsvk {

class FlushLeft {
public:
    using Range = std::pair<uint64_t, uint64_t>;   // [first, second), GPU addresses

    /// Drawn anew: all of it is left
    void reset() { part = lost = false, ranges.clear(); }
    /// Whether some of it was written since the drawing
    bool in_part() const { return part; }
    /// Whether all of it is in memory
    bool finished() const { return part && !lost && ranges.empty(); }
    /// The memory generation the first part was written at (in_part): a page written later has more than the image
    uint64_t since() const { return first; }
    /// What is left within [lo, hi) of a texture whose storage is `all`
    std::vector<Range> within(Range all, uint64_t lo, uint64_t hi) const {
        std::vector<Range> out;
        const auto add = [&](const Range& r) {
            const Range cut{std::max(r.first, lo), std::min(r.second, hi)};
            if (cut.first < cut.second) out.push_back(cut);
        };
        if (!part) add(all);
        for (const Range& r : ranges) add(r);
        return out;
    }
    /// `done` was written at memory generation `gen`; `whole`: with no texel left out (its page not mapped)
    void take(Range all, Range done, bool whole, uint64_t gen) {
        if (!part) part = true, first = gen, ranges = {all};
        lost |= !whole;
        std::vector<Range> rest;
        for (const Range& r : ranges) {
            if (r.first < std::min(r.second, done.first)) rest.push_back({r.first, std::min(r.second, done.first)});
            if (std::max(r.first, done.second) < r.second) rest.push_back({std::max(r.first, done.second), r.second});
        }
        ranges = std::move(rest);
    }

private:
    bool lost = false;            // (some of what was taken had no memory)
    uint64_t first = 0;
    bool part = false;            // (false: all of it is left, and `ranges` is empty)
    std::vector<Range> ranges;
};

} // namespace lsvk
