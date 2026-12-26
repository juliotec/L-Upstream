// (longshot) RX_VK_DRAW_AHEAD: one helper thread walks the command stream ahead of the render thread and works out what each plain draw
// needs: its program, pipeline, descriptors (what changed since the draw before) and vertex / index buffers. It records nothing and
// makes no pipeline, texture or buffer (a variant of a program not seen before it may ask for, as the render thread would). What it does not know it names in the packet: the render thread makes that draw itself,
// as without it, and tells it the answer. Every packet says what it was read against (registrations, textures gone, buffers, the
// submission's part), and draw() takes it only while all of that still holds. 1: on, 2: checked (nothing taken, everything compared)
#pragma once
#include <atomic>
#include <cstdint>
#include <thread>
#if defined(_MSC_VER) && !defined(__clang__)
#include <intrin.h>
#endif
#include "vk_draw.h"
#include "vk_state.h"
namespace mkwvk {
/// A moment's rest in a short wait for the other thread, on every CPU (LONGSHOT_PAUSE is x86's alone)
inline void ahead_pause() {
#if defined(_MSC_VER) && !defined(__clang__) && (defined(_M_X64) || defined(_M_IX86))
    _mm_pause();
#elif defined(__x86_64__) || defined(__i386__)
    __builtin_ia32_pause();
#elif defined(__aarch64__)
    __asm__ __volatile__("yield");
#else
    std::this_thread::yield();
#endif
}
/// The render thread's wait for the helper: a draw's length at most, so short rests; the core given up once it takes longer (the
/// helper not running, or at a program's translation)
template <class F>
inline void ahead_wait(F&& busy) {
    for (int i = 0; busy(); i++) i < 4096 ? ahead_pause() : std::this_thread::yield();
}
// ahead_draw.h (in vk_draw.cpp), called by vk_replay.cpp
void ahead_job_begin();                                                                     // (the helper: a new walk)
void ahead_prepare(const NvnState& s, const DrawArgs& d, const uint8_t* op, bool likely);   // (the helper: one draw)
bool ahead_room();                                                                          // (the helper: a free packet)
void ahead_take(const uint8_t* op);                                                         // (the render thread: before draw())
void ahead_drop();                                                                          // (the render thread: after draw())
void ahead_reset(int level);                                                                // (the render thread, the helper idle: before a walk)
void ahead_finish();                                                                        // (and after it)
void ahead_report(double frames);
// vk_memory.cpp: a read binding without side effects; false: the render thread must make it. pool: the one it is in
bool ahead_bind(uint64_t guest, uint64_t size, VkBuffer* buf, uint64_t* off, const void** pool);
// (the render thread) the packet's pools noted as used, bytes of each; whether all that have a mirror are copied in, in this part
bool ahead_pools_ready(const void* const* pools, const uint64_t* bytes, int n);
inline std::atomic<uint64_t> ahead_ident{1};                // (moves when a range may get another buffer; not with each part, as gpu_bind_stamp)
/// While one lives the helper is not inside a draw: the render thread frees or rebuilds something it may be reading (textures, a
/// part's pools). Free of cost with the helper never started
struct AheadHold {
    AheadHold();
    ~AheadHold();
    AheadHold(const AheadHold&) = delete;
    AheadHold& operator=(const AheadHold&) = delete;
};
// the memory the helper's handles were read from (ub_read adds to it on that thread)
struct AheadReads {
    int n = 0;
    bool over = false;
    struct { uint64_t at; uint32_t n; } r[16];
};
inline thread_local AheadReads* ahead_reads = nullptr;
bool ahead_updated(uint64_t addr, uint64_t n);              // (vk_replay.cpp: under an update the stream made before here)
// what each render condition came to when the render thread last read it: (its address << 1 | on), a guess for the helper
inline std::atomic<uint64_t> ahead_cond[1 << 16];
inline std::atomic<uint64_t>& ahead_cond_at(uint64_t addr) { return ahead_cond[(addr * 0x9E3779B97F4A7C15ull) >> 48]; }
}
