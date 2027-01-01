// Cold-path DEVICE_LOCAL retry ladder for create_image before spilling to system memory.
// Pure policy header with no Vulkan or VMA dependency so it can be unit-tested directly.
#pragma once
#include <cstdint>

namespace vram_spill_retry {

enum class Outcome {
    failed,
    dedicated,
    reap_dedicated,
    reap_default,
    pool_dedicated,
    pool_default,
    staging_dedicated,
    staging_default,
    evict_dedicated,
    evict_default,
};

inline const char* outcome_name(Outcome o) {
    switch (o) {
    case Outcome::dedicated: return "dedicated";
    case Outcome::reap_dedicated: return "reap+dedicated";
    case Outcome::reap_default: return "reap+default";
    case Outcome::pool_dedicated: return "target-pool+dedicated";
    case Outcome::pool_default: return "target-pool+default";
    case Outcome::staging_dedicated: return "staging+dedicated";
    case Outcome::staging_default: return "staging+default";
    case Outcome::evict_dedicated: return "cold-tex+dedicated";
    case Outcome::evict_default: return "cold-tex+default";
    case Outcome::failed: break;
    }
    return "failed";
}

// Escalate render targets after target/default pools (with and without WITHIN_BUDGET_BIT) have failed:
// 1. Exact-size dedicated DEVICE_LOCAL (when a budget-free dedicated attempt has not already run).
// 2. Reclaim in ascending cost order: queued reaper frees -> oldest idle VRAM target-pool entries ->
//    idle VRAM staging arenas -> cold non-written textures. After each step that frees > 0 bytes, retry dedicated then default.
// Non-target images skip this ladder so small textures cannot burn through maxMemoryAllocationCount with dedicated allocations.
template <class TryAlloc, class Reap, class DrainPool, class DrainStaging, class EvictCold>
Outcome try_device_local(bool enabled, bool already_dedicated, bool target, uint64_t want_bytes,
                         TryAlloc&& try_alloc, Reap&& reap_vram, DrainPool&& drain_pool,
                         DrainStaging&& drain_staging, EvictCold&& evict_cold) {
    if (!enabled || !target) return Outcome::failed;
    if (!already_dedicated && try_alloc(true)) return Outcome::dedicated;
    const auto retry_after = [&](uint64_t freed, Outcome on_ded, Outcome on_def) -> Outcome {
        if (!freed) return Outcome::failed;
        if (try_alloc(true)) return on_ded;
        if (try_alloc(false)) return on_def;
        return Outcome::failed;
    };
    if (const Outcome r = retry_after(reap_vram(want_bytes), Outcome::reap_dedicated, Outcome::reap_default); r != Outcome::failed) return r;
    if (const Outcome r = retry_after(drain_pool(want_bytes), Outcome::pool_dedicated, Outcome::pool_default); r != Outcome::failed) return r;
    if (const Outcome r = retry_after(drain_staging(want_bytes), Outcome::staging_dedicated, Outcome::staging_default); r != Outcome::failed) return r;
    if (const Outcome r = retry_after(evict_cold(want_bytes), Outcome::evict_dedicated, Outcome::evict_default); r != Outcome::failed) return r;
    return Outcome::failed;
}

}  // namespace vram_spill_retry
