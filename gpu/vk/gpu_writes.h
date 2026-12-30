// The last recording whose GPU work writes each page of guest memory, for what the CPU works out from guest memory and keeps
// (vk_draw.cpp's boxes, draw_box.h): it holds while no write is newer than the GPU's progress when it was read. On every GPU and for
// every recording thread (ub_snapshot's guard is one thread's, on Intel alone). Pages and never forgotten: an answer errs to "written".
#pragma once
#include <algorithm>
#include <atomic>
#include <cstdint>

namespace lsvk {

class GpuWrites {
public:
    static constexpr uint64_t kNever = UINT64_MAX;   // (a write guest memory never gets: it stays in the pool's mirror)

    /// The recording of timeline value `value` writes [guest, guest + size)
    void note(uint64_t guest, uint64_t size, uint64_t value) {
        if (!size) return;
        for (uint64_t p = guest >> kShift, last = last_page(guest, size); p <= last;) {
            if (p % kRegion == 0 && p + kRegion - 1 <= last) raise(region[p / kRegion], value), p += kRegion;   // (a large one: whole regions)
            else raise(chunk(p / kChunk)[p % kChunk], value), p++;
        }
    }
    /// The newest value noted on the range's pages, 0 with none
    uint64_t newest(uint64_t guest, uint64_t size) const {
        uint64_t v = 0;
        if (!size) return v;
        for (uint64_t p = guest >> kShift, last = last_page(guest, size); p <= last; p++) {
            if (const auto* const c = chunks[p / kChunk].load(std::memory_order_acquire)) v = std::max(v, c[p % kChunk].load(std::memory_order_acquire));
            v = std::max(v, region[p / kRegion].load(std::memory_order_acquire));
        }
        return v;
    }

private:
    static constexpr uint64_t kShift = 12, kPages = 1ull << 27, kChunk = 1u << 16, kRegion = 512;
    using Value = std::atomic<uint64_t>;
    std::atomic<Value*> chunks[kPages / kChunk]{};   // (256 MB of guest memory each, made at its first write and kept)
    Value region[kPages / kRegion]{};

    static uint64_t last_page(uint64_t guest, uint64_t size) { return std::min((guest + size - 1) >> kShift, kPages - 1); }
    static void raise(Value& v, uint64_t to) {
        for (uint64_t was = v.load(std::memory_order_relaxed); was < to && !v.compare_exchange_weak(was, to, std::memory_order_release, std::memory_order_relaxed);) {}
    }
    Value* chunk(uint64_t i) {
        Value* c = chunks[i].load(std::memory_order_acquire);
        if (c) return c;
        Value* const made = new Value[kChunk]{};
        if (chunks[i].compare_exchange_strong(c, made, std::memory_order_acq_rel)) return made;
        delete[] made;
        return c;
    }
};

}   // namespace lsvk
