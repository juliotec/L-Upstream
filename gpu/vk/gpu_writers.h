// (longshot) Which programs the GPU ran could write a guest address, kept for the crash report.
//
// A game thread that crashes on a pointer half replaced by a float (issues 3405 and 3659, Arc A750) most likely crashed on
// memory the GPU wrote: a storage buffer's words over a heap block the game had made there since. The CRASH lines show the words,
// and nothing in the log said which program had them bound. So each storage range bound to be written (vk_draw.cpp
// build_descriptors) is noted here by its start and its program, and the crash handler asks which reach the memory it dumps
// (mkwvk_gpu_writers, host/rx_backend.c hos_log_gpu_writers).
//
// The same few hundred bindings come back every frame, so a range is one entry with a count and its newest frame, not one a
// binding: 2048 entries, the oldest of a set of 4 replaced. The notes take one short lock, and a thread that finds it taken goes on
// without its note: the binding comes back next frame. The crash handler takes none, as any thread may have stopped holding it:
// each entry has a sequence number, odd while it is written, and one being written is left out.
// Not here: copies, clears, texel buffers and the textures written back into their memory. "No program" says none of the kept
// storage bindings reaches the address, not that the GPU never wrote it.
// Tests: gpu/vk/tests/memory/gpu_writers.cpp.
#pragma once
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>

namespace gpu_writers {

struct Writer {
    uint64_t lo = 0, hi = 0;   // (guest addresses [lo, hi): the farthest end it was bound with)
    uint64_t program = 0;      // (the program's key)
    uint64_t frame = 0;        // (the present it was last bound in)
    uint64_t count = 0;        // (the descriptor sets built with it so far, not the draws: a set is reused)
    uint64_t guessed = 0;      // (1: the range's length is the renderer's guess, not the game's: storage_binding's bare and wide)
};

class Table {
    static constexpr size_t kSets = 512, kWays = 4;
    struct Entry {
        std::atomic<uint32_t> seq{0};
        std::atomic<uint64_t> lo{0}, hi{0}, program{0}, frame{0}, count{0}, guessed{0};
    };
    Entry entries[kSets * kWays];
    std::mutex mu;
    std::atomic<uint64_t> newest{0};

    static size_t set_of(uint64_t lo, uint64_t program) {
        return (size_t)(((lo >> 4) ^ program) * 0x9E3779B97F4A7C15ull >> 55) * kWays;   // (the top 9 bits: kSets)
    }

public:
    void note(uint64_t lo, uint64_t hi, uint64_t program, uint64_t frame, bool guessed) {
        if (hi <= lo) return;
        constexpr auto rx = std::memory_order_relaxed;
        std::unique_lock lk(mu, std::try_to_lock);
        if (!lk) return;
        Entry* set = entries + set_of(lo, program);
        Entry* e = nullptr;
        for (size_t i = 0; i < kWays && !e; i++)
            if (set[i].count.load(rx) && set[i].lo.load(rx) == lo && set[i].program.load(rx) == program) e = &set[i];
        const bool known = e != nullptr;
        if (!e) {   // (a free one, else the one longest not bound)
            e = set;
            for (size_t i = 0; i < kWays && e->count.load(rx); i++)
                if (!set[i].count.load(rx) || set[i].frame.load(rx) < e->frame.load(rx)) e = &set[i];
        }
        const uint64_t n = known ? e->count.load(rx) + 1 : 1;
        if (known && e->hi.load(rx) > hi) hi = e->hi.load(rx), guessed = e->guessed.load(rx) != 0;   // (the farthest end, and whose)
        const uint32_t seq = e->seq.load(rx);
        e->seq.store(seq + 1, rx);
        std::atomic_thread_fence(std::memory_order_release);
        e->lo.store(lo, rx), e->hi.store(hi, rx), e->program.store(program, rx);
        e->frame.store(frame, rx), e->count.store(n, rx), e->guessed.store(guessed ? 1 : 0, rx);
        e->seq.store(seq + 2, std::memory_order_release);
        if (frame > newest.load(rx)) newest.store(frame, rx);
    }

    /// The writers whose range reaches [lo, hi), the last bound first, at most max; their number in out. No lock, no allocation
    int find(uint64_t lo, uint64_t hi, Writer* out, int max) const {
        constexpr auto rx = std::memory_order_relaxed;
        int n = 0;
        if (hi <= lo || max <= 0) return 0;
        for (const Entry& e : entries) {
            const uint32_t seq = e.seq.load(std::memory_order_acquire);
            if (!seq || (seq & 1)) continue;
            Writer w;
            w.lo = e.lo.load(rx), w.hi = e.hi.load(rx), w.program = e.program.load(rx);
            w.frame = e.frame.load(rx), w.count = e.count.load(rx), w.guessed = e.guessed.load(rx);
            std::atomic_thread_fence(std::memory_order_acquire);
            if (e.seq.load(rx) != seq || w.lo >= hi || w.hi <= lo) continue;
            int at = n;
            while (at > 0 && out[at - 1].frame < w.frame) at--;
            if (at >= max) continue;
            if (n < max) n++;
            for (int i = n - 1; i > at; i--) out[i] = out[i - 1];
            out[at] = w;
        }
        return n;
    }

    /// The newest frame any range was noted in: a writer's age is this less its own
    uint64_t newest_frame() const { return newest.load(std::memory_order_relaxed); }
};

inline Table table;   // (the renderer's)

} // namespace gpu_writers
