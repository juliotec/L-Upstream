// (longshot, MeshCountDraws) The mesh fallback's records area (vk_draw.cpp FallbackBuffers): the corners its mesh workgroups output, a
// record each, which the generated vertex stage draws. It was a fixed area a recording thread (128 MB, emit_spirv.h
// MESH_FALLBACK_RECORD_WORDS; 64 MB before #2121), and a mesh workgroup whose records did not fit was not drawn, silently
// (emit_spirv_mesh.cpp MeshFallbackEpilogue: base <= fit, taken <= fit - base). Now the area's words
// are the host's header word (MESH_FALLBACK_AREA_WORD), which every stage divides by its record's words for its fit
// (emit_spirv_mesh.cpp FallbackFit; the ray tracing scene's readers too), the census counts what did not fit and the most words a
// draw needed (MESH_CENSUS_RECORDS_NEED: with the census off, in one row for every program), and the area grows to that need, a
// power of two of words (within the device's largest buffer: words_within), in every layout but where the shared warp's or the
// attribute pool's counters lie past the first area, as long as the GPU's memory allows it: what the
// renderer's allowance says (vram_usage: on unified memory, unified_budget.h's, RAM less the process's CPU memory and a reserve, and
// what is available less a headroom; elsewhere the driver's budget). Only the draws before the area grew are cut, and counted.
// What the CPU decides, apart from Vulkan, for tests/mesh_area_test.cpp.
#pragma once

#include <cstdint>

namespace mesh_area {

constexpr uint64_t kFirstWords = 32ull << 20;            // (the first area: 128 MB, emit_spirv.h MESH_FALLBACK_RECORD_WORDS; more grows it)
constexpr uint64_t kLowVramMinWords = 8ull << 20;        // (32 MB on <= 2048 MiB discrete GPUs, ramping to kFirstWords at 3584 MiB)
constexpr uint64_t kLowVramLoHeap = 2048ull << 20;
constexpr uint64_t kLowVramHiHeap = 3584ull << 20;
// (the stages make a word's byte offset in 32 bits, emit_spirv_mesh.cpp BufferWordAt: the header's 16 words and the area within 4 GB)
constexpr uint64_t kMostWords = (1ull << 30) - 64;

/// Initial records area words by GPU heap: scales continuously from 32 MiB (8 Mi words) at <= 2048 MiB up to
/// kFirstWords (128 MiB) at >= 3584 MiB on discrete GPUs, aligned to 64 words so fallback_overlap slices stay
/// 16-byte aligned. Integrated GPUs and unknown heaps (0) keep kFirstWords unchanged.
constexpr uint64_t first_words(uint64_t vram_heap, bool integrated) {
    if (integrated || !vram_heap || vram_heap >= kLowVramHiHeap) return kFirstWords;
    if (vram_heap <= kLowVramLoHeap) return kLowVramMinWords;
    const uint64_t span = kFirstWords - kLowVramMinWords;
    const uint64_t scaled = kLowVramMinWords + (vram_heap - kLowVramLoHeap) * span / (kLowVramHiHeap - kLowVramLoHeap);
    return scaled & ~uint64_t{63};
}

/// The area's words for the most words a draw needed (the census's, 0: none yet), doubled from `base` (at most kMostWords)
constexpr uint64_t words_for_base(uint64_t need, uint64_t base) {
    const uint64_t b = base ? base : kFirstWords;
    if (need <= b) return b;
    uint64_t w = b;
    while (w < need && w < kMostWords) w <<= 1;
    return w < kMostWords ? w : kMostWords;
}

/// The area's words for the most words a draw needed (the census's, 0: none yet): the first area, else the need rounded up to a
/// power of two (a few growths, each kept: earlier recordings may still read the smaller), at most kMostWords
constexpr uint64_t words_for(uint64_t need) { return words_for_base(need, kFirstWords); }

/// Conservative pre-dispatch word bound for a cold draw (capped at kFirstWords so draws fitting in main's 128 MiB
/// baseline never lose geometry on their first dispatch before mesh_area_need() observes them).
/// Indirect and count draws have unknown GPU workgroup counts and therefore reserve kFirstWords.
constexpr uint64_t cold_draw_bound_words(bool indirect, bool count_draw, bool task, int32_t groups,
                                         uint32_t task_threads, uint32_t per_workgroup, uint32_t record_words) {
    if (indirect || count_draw) return kFirstWords;
    if (groups <= 0 || !per_workgroup) return 0;
    const uint64_t g = (uint64_t)groups;
    const uint64_t tt = task ? (task_threads ? uint64_t{task_threads} : 1) : 1;
    if (g > kFirstWords / tt) return kFirstWords;
    const uint64_t workgroups = g * tt;
    if (workgroups > kFirstWords / per_workgroup) return kFirstWords;
    const uint64_t recs = workgroups * per_workgroup;
    const uint64_t rw = record_words ? uint64_t{record_words} : 1;
    if (recs > kFirstWords / rw) return kFirstWords;
    return recs * rw;
}

/// The most area words a records buffer holds where the device allows one buffer at most `most_bytes` (the smaller of its
/// maxMemoryAllocationSize and maxBufferSize; 0: unknown), past its header's words and `extra_bytes` more (the 4096 bytes made past
/// the area, the counters): a grown area is cut to it (a create past it is invalid, and its failure lost every fallback draw of
/// the thread). Never under the first area, which is made as before; never past kMostWords
constexpr uint64_t words_within(uint64_t most_bytes, uint64_t header_words, uint64_t extra_bytes) {
    if (!most_bytes) return kMostWords;
    const uint64_t fixed = header_words * 4 + extra_bytes;
    if (most_bytes <= fixed + kFirstWords * 4) return kFirstWords;
    const uint64_t w = (most_bytes - fixed) / 4;
    return w < kMostWords ? w : kMostWords;
}

/// Whether `bytes` more of the GPU's memory may be taken: what is in use and those bytes within what is allowed (0: unknown, not
/// allowed: an area grows only on a known budget)
constexpr bool affordable(uint64_t bytes, uint64_t used, uint64_t allowed) {
    return allowed != 0 && bytes <= allowed && used <= allowed - bytes;
}

}   // namespace mesh_area
