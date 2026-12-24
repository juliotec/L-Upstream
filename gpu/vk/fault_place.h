// What a device fault's address is in (vk_draw.cpp device_fault_report). gpu/vk/tests/fatal/fault_place.cpp
//
// A lost device's report gives the address the GPU could not read or write and nothing of what was there (issues 4021, 2722: "read
// invalid at 0x426d7f000", the last useful line of a player's log). Two ledgers of GPU addresses are kept here for it, each with
// what is live and the last ones that went:
// - buffers(), always: the buffers the renderer asks the address of, told by vk_vma.cpp and vk_memory.cpp as they are made and
//   destroyed. The address is then in one destroyed (freed while still reached), in a live one, or in none: a texture, a buffer
//   that is only bound, an upscaler's or the driver's own memory, or an address computed wrong. For a sparse mirror it does not
//   say whether that block had memory.
// - driver(), with RX_VK_LOG_ADDR=1 where the driver has VK_EXT_device_address_binding_report: every object's ranges, textures too,
//   as the driver says them (vk_main.cpp addr_report).
// Apart from Vulkan for the test.
#pragma once

#include <bit>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <deque>
#include <map>
#include <mutex>
#include <string>
#include <utility>
#include <vector>

namespace mkwvk::fault_place {

/// The ranges said of each sort (live, gone) for one address
inline constexpr size_t kSaid = 4;

struct Range {
    uint64_t lo = 0, hi = 0;    // ([lo, hi) on the GPU)
    const char* what = "";      // (a string literal)
    uint64_t id = 0;            // (said after it: the game memory a buffer is for, or the driver's object; 0: none)
    int64_t at_ms = 0;          // (when it was told of; for one that went, when it went)
};
/// The object, and which of its ranges
using Key = std::pair<uint64_t, uint64_t>;

inline int64_t now_ms() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
}

/// Told and read from any thread. Its lock is a leaf: no Vulkan call and no other lock under it
class Ledger {
public:
    /// things: what it holds, for "in none of the N ..."; keep: the ranges remembered once gone, the newest
    Ledger(const char* things, size_t keep) : things_(things), keep_(keep) {}

    /// A range made, or one already told of under another name
    void made(Key key, const Range& r) {
        if (!key.first || !r.lo || r.hi <= r.lo) return;
        std::lock_guard lk(mu_);
        live_[key] = r;
        told_ = true;
    }
    /// About to go (before it does: its handle and its addresses may be another's right after). unseen: the range where the ledger
    /// was never told of it (the driver's word), else left out
    void gone(Key key, int64_t at_ms, const Range* unseen = nullptr) {
        std::lock_guard lk(mu_);
        const auto it = live_.find(key);
        if (it == live_.end() && !unseen) return;
        Range r = it != live_.end() ? it->second : *unseen;
        if (it != live_.end()) live_.erase(it);
        r.at_ms = at_ms;
        gone_.push_back(r);
        if (gone_.size() > keep_) gone_.pop_front();
        told_ = true;
    }
    /// What a fault at `address` is in, known to `precision` bytes (a power of two; else the address is taken as exact): lines to log,
    /// the newest gone first. None when nothing was ever told
    std::vector<std::string> place(uint64_t address, uint64_t precision, int64_t now) const {
        const uint64_t mask = std::has_single_bit(precision) ? precision - 1 : 0;
        const uint64_t first = address & ~mask, last = address | mask;
        const auto in = [&](const Range& r) { return r.lo <= last && r.hi > first; };
        std::vector<std::string> out;
        std::lock_guard lk(mu_);
        if (!told_) return out;
        const Range *below = nullptr, *above = nullptr;
        size_t live = 0, was = 0;
        for (const auto& [key, r] : live_) {
            if (in(r)) {
                if (live++ < kSaid) out.push_back("in " + text(r, first) + ", there for " + seconds(now - r.at_ms));
            } else if (r.hi <= first) {
                if (!below || r.hi > below->hi) below = &r;
            } else if (!above || r.lo < above->lo) above = &r;
        }
        if (live > kSaid) out.push_back("in " + std::to_string(live - kSaid) + " more");
        for (auto r = gone_.rbegin(); r != gone_.rend() && was < kSaid; ++r)
            if (in(*r)) was++, out.push_back("was in " + text(*r, first) + ", gone " + seconds(now - r->at_ms) + " before this report");
        if (live) return out;
        out.push_back("in none of the " + std::to_string(live_.size()) + " " + things_);
        if (below) out.push_back("the one before it: " + text(*below, first));
        if (above) out.push_back("the one after it: " + text(*above, first));
        return out;
    }

private:
    static std::string seconds(int64_t ms) {
        char s[32];
        std::snprintf(s, sizeof s, "%.3f s", (double)ms / 1000.0);
        return s;
    }
    static std::string text(const Range& r, uint64_t at) {
        char s[256], id[24] = "";
        if (r.id) std::snprintf(id, sizeof id, " %#llx", (unsigned long long)r.id);
        std::snprintf(s, sizeof s, "%s%s at %#llx..%#llx (the address is %#llx %s its start)", r.what, id, (unsigned long long)r.lo,
                      (unsigned long long)r.hi, (unsigned long long)(at < r.lo ? r.lo - at : at - r.lo), at < r.lo ? "before" : "past");
        return s;
    }

    const char* const things_;
    const size_t keep_;
    mutable std::mutex mu_;
    std::map<Key, Range> live_;
    std::deque<Range> gone_;   // (oldest first)
    bool told_ = false;
};

// (neither is ever destroyed: buffers still go, and the driver still calls back, on other threads at the exit)
inline Ledger& buffers() {
    static Ledger& l = *new Ledger("live buffers with an address (a texture, a buffer only bound, an upscaler's or the driver's own memory?)", 4096);
    return l;
}
inline Ledger& driver() {
    static Ledger& l = *new Ledger("ranges the driver has bound", 65536);   // (some 3 MB, only with RX_VK_LOG_ADDR)
    return l;
}

/// A buffer at GPU address `address`, or one told of before under another name. what: a string literal; guest: the start of the game
/// memory it is for (0: none)
inline void buffer_made(uint64_t buffer, uint64_t address, uint64_t size, const char* what, uint64_t guest = 0) {
    buffers().made({buffer, 0}, {address, address + size, what, guest, now_ms()});
}
/// A buffer about to be destroyed (one never told of: nothing)
inline void buffer_gone(uint64_t buffer) { buffers().gone({buffer, 0}, now_ms()); }

/// The report's lines for one faulting address
inline std::vector<std::string> lines(uint64_t address, uint64_t precision) {
    const int64_t now = now_ms();
    std::vector<std::string> out = buffers().place(address, precision, now);
    for (const std::string& l : driver().place(address, precision, now)) out.push_back("by the driver's reports, " + l);
    return out;
}

}  // namespace mkwvk::fault_place
