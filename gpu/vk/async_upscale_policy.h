// (longshot) Pure, game-free rules for async compute upscaling (DLSS on NVIDIA, FSR 3.1 on AMD/NVIDIA):
// queue family selection (without colliding with RX_VK_PRESENT_QUEUE), compute-only barrier mask stripping,
// dual-timeline image retirement, and async compute UBO ring slot acquisition.
#pragma once

#include <algorithm>
#include <cstdint>

#include <vulkan/vulkan.h>

namespace lsvk::async_upscale_policy {

constexpr uint32_t kVendorNvidia = 0x10DE;
constexpr uint32_t kVendorAmd = 0x1002;
constexpr uint64_t kAsyncRingSize = 8;

struct QueuePick {
    uint32_t family = UINT32_MAX;
    uint32_t index = 0;
};

/// Vendors supported by RX_VK_ASYNC_FSR (AMD and NVIDIA; other vendors such as Intel remain off in v1).
inline bool fsr3_async_supported(uint32_t vendor_id) {
    return vendor_id == kVendorAmd || vendor_id == kVendorNvidia;
}

/// Default value for RX_VK_ASYNC_FSR when unset: on for supported vendors (AMD and NVIDIA), off elsewhere (Intel).
inline bool fsr3_async_default(uint32_t vendor_id) {
    return fsr3_async_supported(vendor_id);
}

/// Resolves RX_VK_ASYNC_FSR: env_state < 0 means unset (uses fsr3_async_default), 0 means explicit off,
/// > 0 means explicit on on supported vendors (AMD and NVIDIA).
inline bool fsr3_async_resolved(int env_state, uint32_t vendor_id) {
    if (env_state >= 0) return env_state != 0 && fsr3_async_supported(vendor_id);
    return fsr3_async_default(vendor_id);
}

/// Whether the device should request a dedicated compute-only queue for async upscaling.
/// NVIDIA keeps default-on async DLSS (when NGX is built) and default-on async FSR 3.1 (RX_VK_ASYNC_FSR=0 disables).
/// AMD requests the compute-only queue for default-on async FSR 3.1 (RX_VK_ASYNC_FSR=0 disables).
inline bool queue_wanted(uint32_t vendor_id, bool dlss_built, bool dlss_async_wanted, bool fsr3_async_wanted) {
    if (vendor_id == kVendorNvidia) return (dlss_built && dlss_async_wanted) || fsr3_async_wanted;
    if (vendor_id == kVendorAmd) return fsr3_async_wanted;
    return false;
}

/// Picks a queue from a compute-only family (COMPUTE without GRAPHICS), skipping queue index 0 of
/// `present_compute_family` (RX_VK_PRESENT_QUEUE) and `sparse_bind_family` (pre-25.1 RADV dma-buf sparse binds)
/// so the async compute queue never aliases another queue's VkQueue handle.
inline QueuePick pick_compute_queue(const VkQueueFamilyProperties* families, uint32_t count,
                                    uint32_t present_compute_family,
                                    uint32_t sparse_bind_family = UINT32_MAX) {
    if (!families) return {};
    for (uint32_t i = 0; i < count; i++) {
        const bool shared_zero = (i == present_compute_family) || (i == sparse_bind_family);
        const uint32_t at = shared_zero ? 1u : 0u;
        const VkQueueFlags mask = VK_QUEUE_COMPUTE_BIT | VK_QUEUE_GRAPHICS_BIT;
        if ((families[i].queueFlags & mask) == VK_QUEUE_COMPUTE_BIT && families[i].queueCount > at)
            return {i, at};
    }
    return {};
}

struct BarrierMasks {
    VkPipelineStageFlags2 src_stage = 0;
    VkAccessFlags2 src_access = 0;
    VkPipelineStageFlags2 dst_stage = 0;
    VkAccessFlags2 dst_access = 0;
};

/// Entry memory barrier before FSR 3.1 clears/dispatches.
/// On the dedicated compute-only queue, strips graphics-only attachment access masks and stages
/// (cross-queue visibility from the graphics producer is already provided by the timeline semaphore wait).
inline BarrierMasks fsr3_entry_barrier_masks(bool compute_only) {
    if (compute_only) {
        return {
            VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_2_TRANSFER_BIT,
            VK_ACCESS_2_SHADER_WRITE_BIT | VK_ACCESS_2_TRANSFER_WRITE_BIT,
            VK_PIPELINE_STAGE_2_TRANSFER_BIT | VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT,
            VK_ACCESS_2_SHADER_READ_BIT | VK_ACCESS_2_SHADER_WRITE_BIT | VK_ACCESS_2_TRANSFER_WRITE_BIT,
        };
    }
    return {
        VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,
        VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT | VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT |
            VK_ACCESS_2_SHADER_WRITE_BIT | VK_ACCESS_2_TRANSFER_WRITE_BIT,
        VK_PIPELINE_STAGE_2_TRANSFER_BIT | VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT,
        VK_ACCESS_2_SHADER_READ_BIT | VK_ACCESS_2_SHADER_WRITE_BIT | VK_ACCESS_2_TRANSFER_WRITE_BIT,
    };
}

/// Dual-timeline retirement record: retired resources wait for BOTH the graphics timeline and any
/// in-flight/queued async compute timeline value before destruction.
struct DualRetirement {
    uint64_t graphics_value = 0;
    uint64_t async_value = 0;
};

inline bool dual_retirement_ready(DualRetirement r, uint64_t graphics_done, uint64_t async_done) {
    if (!r.graphics_value || graphics_done < r.graphics_value) return false;
    if (r.async_value && async_done < r.async_value) return false;
    return true;
}

inline uint64_t align_up(uint64_t n, uint64_t align) {
    const uint64_t a = align ? align : 1;
    return (n + a - 1) / a * a;
}

struct RingSlot {
    bool available = false;
    uint64_t slot = 0;
    uint64_t offset = 0;
    uint64_t size = 0;
    uint64_t stride = 0;
};

inline bool ring_has_slot(uint64_t sent, uint64_t completed, uint64_t ring_size) {
    return ring_size != 0 && !(sent >= completed && (sent - completed) >= ring_size);
}

/// Computes the compute-owned UBO ring slot for job `sent` once `sent - completed < ring_size`.
inline RingSlot acquire_ubo_slot(uint64_t sent, uint64_t completed, uint64_t ring_size, uint64_t frame_stride,
                                 uint64_t min_ubo_align, uint64_t non_coherent_atom = 1) {
    if (!frame_stride || !ring_has_slot(sent, completed, ring_size)) return {};
    const uint64_t align = std::max<uint64_t>({256, min_ubo_align, non_coherent_atom});
    const uint64_t stride = align_up(frame_stride, align);
    const uint64_t slot = sent % ring_size;
    return {true, slot, slot * stride, frame_stride, stride};
}

} // namespace lsvk::async_upscale_policy
