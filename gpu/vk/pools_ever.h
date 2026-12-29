// The memory that has been in one of the game's pools at some time (vk_memory.cpp, memory_sync).
//
// A store marks its page as written only where the GPU maps it (host/mark_bitmap.c), so what the game writes to memory
// before it makes a pool of it is never reported. A pool's import reads that memory as it is, but a mirror covers whole
// chunks of several MB around what was bound: where a neighbour's mirror was made before the pool, its copy of the pool's
// memory is older than what the game wrote there, and nothing says so. The part that is new to every pool is
// where that can be: the marks have told of every write since a page's first pool.
#pragma once

#include <algorithm>
#include <cstdint>
#include <map>

class PoolsEver {
public:
    /// [lo, hi) is a pool's now. first(a, b) gets each part of it that was in no pool before, in address order
    template <class First> void add(uint64_t lo, uint64_t hi, First first) {
        auto it = runs_.upper_bound(lo);
        if (it != runs_.begin() && std::prev(it)->second >= lo) --it;   // (the run that holds lo, or ends there)
        if (it != runs_.end() && it->first <= lo && it->second >= hi) return;
        uint64_t at = lo, start = lo, end = hi;
        while (it != runs_.end() && it->first <= hi) {
            if (it->first > at) first(at, it->first);
            at = std::max(at, it->second);
            start = std::min(start, it->first), end = std::max(end, it->second);
            it = runs_.erase(it);
        }
        if (at < hi) first(at, hi);
        runs_[start] = end;
    }

private:
    std::map<uint64_t, uint64_t> runs_;   // (start -> end, none touching another)
};
