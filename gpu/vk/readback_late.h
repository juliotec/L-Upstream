// (longshot) RX_VK_READBACK_LATE=<rule>[,<rule>...]: the CPU reads of GPU results that do not wait for their write-back
// (vk_replay.cpp invalidate). The CPU then reads what guest memory holds: the newest write-back already made, the frame
// before's. Every other read waits. Any rule is enough:
//   newest       the range's writer is the newest submission handed out: the game reads it right after submitting the work
//                that fills it, so it cannot count on that work being done;
//   auto         `newest` on the Steam Deck and handhelds (device_policy.h readback_late_newest: +20% on a Steam Deck OLED),
//                nothing on other PCs;
//   <hex size>   every range of exactly that many bytes, whoever wrote it. Such a size is a game's own, so its package has it
//                (games/<id>/game.toml [switches], as auto,<size>).
// Unset: auto. =0: no rule, every read waits. RX_VK_LOG_READBACK_RANGES=1 logs the ranges, to find the ones worth a rule. Not a
// rule for every range: a late read of an exposure meter is white flashes (invalidate's comment).
#pragma once
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <vector>

namespace readback_late {

struct Rules {
    bool newest = false;
    std::vector<uint64_t> sizes;
    bool any() const { return newest || !sizes.empty(); }
};

/// The rules of `text`, `auto` being `newest` where auto_newest
inline Rules parse(const char* text, bool auto_newest) {
    Rules r;
    for (const char* p = text; p && *p;) {
        if (!strncmp(p, "newest", 6)) r.newest = true;
        else if (!strncmp(p, "auto", 4)) r.newest |= auto_newest;
        else if (const uint64_t n = strtoull(p, nullptr, 16)) r.sizes.push_back(n);
        p = strchr(p, ',');
        if (p) p++;
    }
    return r;
}

inline bool wanted(const Rules& r, uint64_t size, bool newest) {
    if (newest && r.newest) return true;
    for (const uint64_t s : r.sizes)
        if (s == size) return true;
    return false;
}

} // namespace readback_late
