// (longshot, RX_VK_VMA_BLOCK_RESERVE) Pressure-gated asynchronous VkDeviceMemory block reserve for VMA image pools.
// Pure policy and state machine, no Vulkan headers required unless VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO is already
// visible; tested by gpu/vk/tests/memory/vma_block_reserve.cpp.
//
// On Linux UMA handhelds (Steam Deck RADV / amdgpu), synchronous 16-32 MB vkAllocateMemory calls on the replay thread
// stall for 6-54 ms during gameplay (and 100-338 ms during area-load reclaim) whenever texture_small_pool, texture_pool,
// or target_image_pool grows by a block or re-allocates blocks previously returned by VRAM compaction. Keeping a small
// reserve of matching pure DEVICE_LOCAL (non-host-visible) blocks refilled on a background thread (outside VMA locks)
// and recycling freed blocks up to the cap turns those allocations into lock-protected pops without pinning memory via
// VMA minBlockCount: under Linux RAM pressure, >82% VRAM usage, mem_account asks, or driver OOM, the reserve drains
// immediately to 0 MB and suppresses recycling during backoff.
#pragma once

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <unordered_map>
#include <vector>

namespace lsvk::vma_block_reserve {

/// Default maximum bytes held in the reserve on Steam Deck Linux UMA (256 MB = 8 x 32 MB blocks).
inline constexpr uint64_t kDeckDefaultBytes = 256ull << 20;
/// Hard ceiling on reserve blocks when explicitly configured via RX_VK_VMA_BLOCK_RESERVE.
inline constexpr size_t kMaxBlocks = 16;
/// Legacy render-target pool block cap on <= 8 GB GPUs when the reserve is off.
inline constexpr uint64_t kSmallGpuTargetBlockBytes = 16ull << 20;
/// VRAM usage thresholds (%) with hysteresis: drain & pause refills above 82%, resume below 74% (8% band > 256 MB on Deck).
inline constexpr uint64_t kVramPressEnterPct = 82;
inline constexpr uint64_t kVramPressClearPct = 74;
/// Allowed VkMemoryAllocateFlags bit (VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT = 0x2; 0x1 is DEVICE_MASK_BIT).
inline constexpr uint32_t kAllowedAllocFlags = 0x2u;
/// Maximum distinct BlockKeys tracked for balanced background prefill (e.g. texture priority + target priority).
inline constexpr size_t kMaxSeedKeys = 4;

/// Overflow-safe floor(value * pct / 100).
constexpr uint64_t pct_of(uint64_t value, uint64_t pct) {
    return (value / 100) * pct + ((value % 100) * pct) / 100;
}

/// Bitwise float -> uint32_t helper for exact priority comparison without UB.
inline uint32_t float_bits(float v) {
    uint32_t u = 0;
    std::memcpy(&u, &v, sizeof u);
    return u;
}

/// Bitwise uint32_t -> float helper for reconstructing exact VkMemoryPriorityAllocateInfoEXT.
inline float bits_float(uint32_t u) {
    float v = 0.0f;
    std::memcpy(&v, &u, sizeof v);
    return v;
}

/// Default block count for a given block size on Steam Deck Linux UMA (enforces the 256 MB ceiling; 0 if block_bytes > 256 MB).
constexpr size_t deck_default_blocks(uint64_t block_bytes) {
    if (!block_bytes) return 0;
    const uint64_t n = kDeckDefaultBytes / block_bytes;
    return (size_t)std::min<uint64_t>(n, kMaxBlocks);
}

/// Maximum cached blocks from RX_VK_VMA_BLOCK_RESERVE: unset uses deck_default_blocks on Deck UMA and 0 elsewhere;
/// <= 0 disables (kill switch); positive values clamp to [1, kMaxBlocks].
inline size_t parse_max_blocks(const char* env, bool deck_default, uint64_t block_bytes) {
    if (!block_bytes) return 0;
    if (!env || !*env) return deck_default ? deck_default_blocks(block_bytes) : 0;
    char* end = nullptr;
    const long long v = std::strtoll(env, &end, 10);
    if (end == env || v <= 0) return 0;
    return (size_t)std::min<long long>(v, (long long)kMaxBlocks);
}

/// Render-target pool block size: matches image_block_bytes (32 MB) when the block reserve is enabled so >16 MB
/// shadow targets stay in target_image_pool (instead of spilling to dedicated vkAllocateMemory) and share the reserve;
/// preserves the legacy <= 16 MB cap on <= 8 GB GPUs when disabled.
constexpr uint64_t target_block_bytes(uint64_t heap_bytes, uint64_t image_block_bytes, uint64_t small_gpu_limit,
                                      bool reserve_enabled) {
    if (reserve_enabled) return image_block_bytes;
    return heap_bytes <= small_gpu_limit ? std::min<uint64_t>(image_block_bytes, kSmallGpuTargetBlockBytes) : image_block_bytes;
}

/// Hysteresis VRAM pressure detector for the reserve: enters above 82% of allowed, clears below 74%.
constexpr bool vram_pressed(uint64_t used, uint64_t allowed, bool was_pressed) {
    if (!allowed) return false;
    if (was_pressed) return used >= pct_of(allowed, kVramPressClearPct);
    return used > pct_of(allowed, kVramPressEnterPct);
}

/// Whether the background refill worker may allocate one more block without crossing the VRAM pressure line.
constexpr bool can_refill_more(bool pressed, uint64_t used, uint64_t allowed, uint64_t block_bytes, size_t cur_blocks,
                               size_t max_blocks) {
    if (pressed || !block_bytes || !max_blocks || cur_blocks >= max_blocks) return false;
    if (!allowed) return true;
    if (used > UINT64_MAX - block_bytes) return false;
    return used + block_bytes <= pct_of(allowed, kVramPressEnterPct);
}

/// Exact Vulkan allocation signature matched bit-for-bit by the reserve.
struct BlockKey {
    uint64_t size = 0;
    uint32_t memory_type = 0;
    uint32_t alloc_flags = 0;
    uint32_t device_mask = 0;
    uint32_t priority_bits = 0;
    bool has_priority = false;
    bool operator==(const BlockKey&) const = default;
};

/// Whether a VkMemoryAllocateInfo signature is eligible for block-reserve caching/recycling.
/// `pure_device_local_type_mask` must include ONLY pure DEVICE_LOCAL (non-HOST_VISIBLE) memory types so VMA's
/// mapping hysteresis can never leave a recycled handle host-mapped (VUID-vkMapMemory-memory-00678).
constexpr bool key_eligible(const BlockKey& k, uint64_t block_bytes, uint32_t pure_device_local_type_mask, bool has_unknown_pnext) {
    if (has_unknown_pnext || !block_bytes || k.size != block_bytes) return false;
    if (k.memory_type >= 32 || ((pure_device_local_type_mask >> k.memory_type) & 1u) == 0) return false;
    if (k.device_mask != 0) return false;
    if ((k.alloc_flags & ~kAllowedAllocFlags) != 0) return false;
    return true;
}

#ifdef VK_VERSION_1_0
static_assert(kAllowedAllocFlags == VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT,
              "kAllowedAllocFlags must equal VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT");

/// Extracts an exact BlockKey from a VkMemoryAllocateInfo pNext chain; rejects unknown or duplicate pNext structs.
inline bool parse_alloc_key(const VkMemoryAllocateInfo* info, BlockKey* out, bool* unknown_pnext) {
    *out = {};
    *unknown_pnext = false;
    if (!info) return false;
    out->size = info->allocationSize;
    out->memory_type = info->memoryTypeIndex;
    bool seen_flags = false;
    bool seen_prio = false;
    for (const VkBaseInStructure* p = static_cast<const VkBaseInStructure*>(info->pNext); p; p = p->pNext) {
        if (p->sType == VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO) {
            if (seen_flags) {
                *unknown_pnext = true;
                return false;
            }
            seen_flags = true;
            const auto* f = reinterpret_cast<const VkMemoryAllocateFlagsInfo*>(p);
            out->alloc_flags = f->flags;
            out->device_mask = f->deviceMask;
        } else if (p->sType == VK_STRUCTURE_TYPE_MEMORY_PRIORITY_ALLOCATE_INFO_EXT) {
            if (seen_prio) {
                *unknown_pnext = true;
                return false;
            }
            seen_prio = true;
            const auto* pr = reinterpret_cast<const VkMemoryPriorityAllocateInfoEXT*>(p);
            out->has_priority = true;
            out->priority_bits = float_bits(pr->priority);
        } else {
            *unknown_pnext = true;
            return false;
        }
    }
    return true;
}

/// Self-contained Vulkan pNext chain reconstructed verbatim from a BlockKey for background vkAllocateMemory refills.
struct AllocChain {
    VkMemoryAllocateInfo ai{};
    VkMemoryAllocateFlagsInfo fi{};
    VkMemoryPriorityAllocateInfoEXT pri{};

    explicit AllocChain(const BlockKey& key) {
        ai.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
        fi.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO;
        pri.sType = VK_STRUCTURE_TYPE_MEMORY_PRIORITY_ALLOCATE_INFO_EXT;
        ai.allocationSize = key.size;
        ai.memoryTypeIndex = key.memory_type;
        if (key.alloc_flags || key.device_mask) {
            fi.flags = key.alloc_flags;
            fi.deviceMask = key.device_mask;
            fi.pNext = ai.pNext;
            ai.pNext = &fi;
        }
        if (key.has_priority) {
            pri.priority = bits_float(key.priority_bits);
            pri.pNext = ai.pNext;
            ai.pNext = &pri;
        }
    }
};
#endif

/// Lock-external state machine owning cached handles, issued-handle tracking, priority-balanced refill selection,
/// and pressure/OOM draining. Callers serialize all methods under one mutex and perform real Vulkan calls outside it.
template <class Handle>
struct ReserveState {
    struct Entry {
        BlockKey key{};
        Handle handle{};
    };

    uint64_t block_bytes = 0;
    uint32_t device_local_mask = 0;
    size_t max_blocks = 0;
    bool linux_pressed = false;
    bool vram_is_pressed = false;
    bool stopping = false;
    size_t in_flight = 0;

    std::vector<BlockKey> seeded_keys;
    std::vector<BlockKey> in_flight_keys;
    std::vector<Entry> free_slots;
    std::unordered_map<Handle, BlockKey> issued;

    uint64_t st_hits = 0;
    uint64_t st_misses = 0;
    uint64_t st_recycled = 0;
    uint64_t st_refilled = 0;
    uint64_t st_drained = 0;

    void configure(uint64_t blk_bytes, uint32_t dev_local_mask, size_t cap_blocks) {
        block_bytes = blk_bytes;
        device_local_mask = dev_local_mask;
        max_blocks = cap_blocks;
    }

    bool is_pressed() const { return linux_pressed || vram_is_pressed; }
    size_t cached_count() const { return free_slots.size(); }
    uint64_t cached_bytes() const { return (uint64_t)free_slots.size() * block_bytes; }

    /// Registers an eligible key for background prefill (deduplicated, capped at kMaxSeedKeys).
    bool seed_key(const BlockKey& k) {
        if (!key_eligible(k, block_bytes, device_local_mask, false)) return false;
        for (const BlockKey& existing : seeded_keys)
            if (existing == k) return false;
        if (seeded_keys.size() >= kMaxSeedKeys) return false;
        seeded_keys.push_back(k);
        return true;
    }

    /// Pops a cached handle matching `k` (LIFO for warmer pages) and tracks it in `issued`.
    bool try_pop(const BlockKey& k, Handle* out) {
        if (!out || stopping) return false;
        for (size_t i = free_slots.size(); i-- > 0;) {
            if (free_slots[i].key == k) {
                const Handle h = free_slots[i].handle;
                free_slots.erase(free_slots.begin() + (ptrdiff_t)i);
                issued[h] = k;
                st_hits++;
                *out = h;
                return true;
            }
        }
        return false;
    }

    /// Records a direct vkAllocateMemory miss for an eligible key so later vkFreeMemory can recycle it and refills cover its key.
    /// If the reserve is full of other signatures (0 slots for `k`), evicts one surplus slot into `evict_out` (if provided) so
    /// the background worker can rebalance a slot for `k` instead of letting one signature monopolize the reserve.
    bool record_direct_alloc(Handle h, const BlockKey& k, Handle* evict_out = nullptr) {
        st_misses++;
        if (stopping || !key_eligible(k, block_bytes, device_local_mask, false)) return false;
        issued[h] = k;
        seed_key(k);
        if (evict_out && !is_pressed() && max_blocks > 0 && free_slots.size() >= max_blocks) {
            bool has_k = false;
            for (const Entry& e : free_slots)
                if (e.key == k) {
                    has_k = true;
                    break;
                }
            if (!has_k) {
                *evict_out = free_slots.front().handle;
                free_slots.erase(free_slots.begin());
                // Promote the missed key to the front of seeded_keys so next_refill_key() breaks
                // 0-count ties in favor of `k` (essential for a 1-block reserve where eviction leaves 0 slots).
                for (size_t i = 1; i < seeded_keys.size(); i++) {
                    if (seeded_keys[i] == k) {
                        std::rotate(seeded_keys.begin(), seeded_keys.begin() + (ptrdiff_t)i,
                                    seeded_keys.begin() + (ptrdiff_t)i + 1);
                        break;
                    }
                }
                return true;
            }
        }
        return false;
    }

    /// Attempts to recycle a freed handle back into the reserve instead of calling vkFreeMemory.
    /// Suppresses recycling while stopping, pressed, or during an OOM/drain backoff window (`backed_off`).
    bool try_recycle(Handle h, bool* was_tracked = nullptr, bool backed_off = false) {
        auto it = issued.find(h);
        if (it == issued.end()) {
            if (was_tracked) *was_tracked = false;
            return false;
        }
        const BlockKey k = it->second;
        issued.erase(it);
        if (was_tracked) *was_tracked = true;
        if (stopping || is_pressed() || backed_off || !max_blocks || free_slots.size() >= max_blocks ||
            !key_eligible(k, block_bytes, device_local_mask, false))
            return false;
        free_slots.push_back({k, h});
        st_recycled++;
        return true;
    }

    /// Updates Linux and VRAM pressure flags independently; returns true if combined pressure is now active.
    bool set_pressure(bool linux_p, bool vram_p) {
        linux_pressed = linux_p;
        vram_is_pressed = vram_p;
        return is_pressed();
    }

    /// Removes cached blocks up to covering `want_bytes` (or all blocks for UINT64_MAX) into `out`.
    uint64_t drain_take(uint64_t want_bytes, std::vector<Handle>& out) {
        if (!want_bytes || free_slots.empty() || !block_bytes) return 0;
        uint64_t drained = 0;
        while (!free_slots.empty() && drained < want_bytes) {
            out.push_back(free_slots.back().handle);
            free_slots.pop_back();
            drained += block_bytes;
            st_drained++;
        }
        return drained;
    }

    /// Picks the seeded key with the fewest cached + in-flight blocks for the next background refill.
    bool next_refill_key(BlockKey* out, uint64_t used, uint64_t allowed) {
        if (!out || stopping || seeded_keys.empty()) return false;
        if (!can_refill_more(is_pressed(), used, allowed, block_bytes, free_slots.size() + in_flight, max_blocks)) return false;
        size_t best_idx = 0;
        size_t best_count = SIZE_MAX;
        for (size_t i = 0; i < seeded_keys.size(); i++) {
            size_t count = 0;
            for (const Entry& e : free_slots)
                if (e.key == seeded_keys[i]) count++;
            for (const BlockKey& fk : in_flight_keys)
                if (fk == seeded_keys[i]) count++;
            if (count < best_count) {
                best_count = count;
                best_idx = i;
            }
        }
        *out = seeded_keys[best_idx];
        in_flight++;
        in_flight_keys.push_back(*out);
        return true;
    }

    /// Completes an asynchronous refill; returns true if the handle was kept, false if the caller must free it.
    bool finish_refill(const BlockKey& k, Handle h, bool ok) {
        if (in_flight) in_flight--;
        for (size_t i = 0; i < in_flight_keys.size(); i++) {
            if (in_flight_keys[i] == k) {
                in_flight_keys.erase(in_flight_keys.begin() + (ptrdiff_t)i);
                break;
            }
        }
        if (!ok || stopping || is_pressed() || !max_blocks || free_slots.size() >= max_blocks) return false;
        free_slots.push_back({k, h});
        st_refilled++;
        return true;
    }
};

}  // namespace lsvk::vma_block_reserve
