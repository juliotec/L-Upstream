// (longshot) Pure decision/policy helpers for lean RDNA2 hardware color DCC:
// - Optimal-layout color render targets (COLOR_ATTACHMENT_OPTIMAL <-> SHADER_READ_ONLY_OPTIMAL)
// - Write-only non-DCC storage shadow + direct sampling (dropping DCC on read/read-write storage binds)
// - Eager end_open_pass transition (zero mid-pass splits) and duplicate pass_start_barrier elision
// - Per-layer HTILE fast-clear discard for multi-layer depth arrays
#pragma once

#include <cstdint>

#include <vulkan/vulkan.h>

namespace lsvk::color_dcc {

inline constexpr uint32_t kMinDccWidth = 256u;
inline constexpr uint32_t kMinDccHeight = 128u;
inline constexpr uint32_t kMinShadowWidth = 1024u;
inline constexpr uint32_t kMinShadowHeight = 512u;

/// Returns true and writes {UNORM, SRGB} into `out` when `f` belongs to a DCC-compatible 8-bit UNORM/SRGB pair.
inline bool srgb_pair(VkFormat f, VkFormat out[2]) noexcept {
    if (f == VK_FORMAT_R8G8B8A8_UNORM || f == VK_FORMAT_R8G8B8A8_SRGB) {
        out[0] = VK_FORMAT_R8G8B8A8_UNORM;
        out[1] = VK_FORMAT_R8G8B8A8_SRGB;
        return true;
    }
    if (f == VK_FORMAT_B8G8R8A8_UNORM || f == VK_FORMAT_B8G8R8A8_SRGB) {
        out[0] = VK_FORMAT_B8G8R8A8_UNORM;
        out[1] = VK_FORMAT_B8G8R8A8_SRGB;
        return true;
    }
    return false;
}

/// Color formats eligible for RDNA2 hardware color DCC.
inline bool eligible_format(VkFormat f) noexcept {
    switch (f) {
    case VK_FORMAT_B10G11R11_UFLOAT_PACK32:
    case VK_FORMAT_R8G8B8A8_UNORM:
    case VK_FORMAT_R8G8B8A8_SRGB:
    case VK_FORMAT_B8G8R8A8_UNORM:
    case VK_FORMAT_B8G8R8A8_SRGB:
    case VK_FORMAT_R16G16B16A16_SFLOAT:
    case VK_FORMAT_R16G16_SFLOAT:
    case VK_FORMAT_R16_SFLOAT:
    case VK_FORMAT_R32_SFLOAT:
    case VK_FORMAT_R8G8_UNORM:
    case VK_FORMAT_R8_UNORM:
        return true;
    default:
        return false;
    }
}

/// Whether viewing a `base`-format DCC image as `view` preserves hardware DCC compatibility (identical or sRGB pair).
inline bool format_compatible(VkFormat base, VkFormat view) noexcept {
    if (base == view) return true;
    VkFormat pair[2]{};
    return srgb_pair(base, pair) && (view == pair[0] || view == pair[1]);
}

struct CreateDesc {
    bool feature_on = false;
    bool as_target = false;
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkSampleCountFlagBits samples = VK_SAMPLE_COUNT_1_BIT;
    bool sparse = false;
    uint32_t width = 0;
    uint32_t height = 0;
    VkFormat format = VK_FORMAT_UNDEFINED;
    bool opted_out = false;
};

/// Whether a newly created color render target should omit STORAGE_BIT / incompatible mutable views to enable hardware DCC.
inline bool create_eligible(const CreateDesc& d) noexcept {
    return d.feature_on && d.as_target && d.type == VK_IMAGE_TYPE_2D && d.samples == VK_SAMPLE_COUNT_1_BIT &&
           !d.sparse && d.width >= kMinDccWidth && d.height >= kMinDccHeight && eligible_format(d.format) &&
           !d.opted_out;
}

/// Whether a DCC color texture is large enough and structurally eligible to keep a non-DCC write-only storage shadow image.
inline bool shadow_image_eligible(bool shadow_feature_on, VkImageType type, VkSampleCountFlagBits samples,
                                  bool sparse, uint32_t width, uint32_t height) noexcept {
    return shadow_feature_on && type == VK_IMAGE_TYPE_2D && samples == VK_SAMPLE_COUNT_1_BIT && !sparse &&
           width >= kMinShadowWidth && height >= kMinShadowHeight;
}

/// Whether sampling a live write-only DCC shadow image directly is safe (must not be currently bound as an active render target).
inline bool direct_live_sample_allowed(bool color_dcc, bool has_shadow_image, bool shadow_live,
                                       bool direct_sample_on, bool is_active_rt) noexcept {
    return color_dcc && has_shadow_image && shadow_live && direct_sample_on && !is_active_rt;
}

struct ViewDesc {
    bool color_dcc = false;
    bool has_shadow_image = false;
    bool shadow_live = false;
    bool direct_sample_on = false;
    bool is_active_rt = false;
    bool shadow_feature_on = false;
    bool is_storage = false;
    bool storage_reads = false;
    bool is_sample = false;
    VkFormat base_format = VK_FORMAT_UNDEFINED;
    VkFormat view_format = VK_FORMAT_UNDEFINED;
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkSampleCountFlagBits samples = VK_SAMPLE_COUNT_1_BIT;
    bool sparse = false;
    uint32_t width = 0;
    uint32_t height = 0;
};

enum class ViewAction : uint8_t {
    UseDcc,
    UseShadow,
    UseShadowDirectSample,
    DropDcc,
};

/// Lean view routing:
/// - Write-only storage binds (or storage binds while shadow is already live) on large targets use the non-DCC shadow.
/// - Read/read+write storage binds while shadow is NOT live cleanly drop DCC.
/// - Sampled reads while shadow is live sample the shadow directly (when not an active RT); incompatible formats drop DCC.
inline ViewAction decide_view_action(const ViewDesc& d) noexcept {
    if (!d.color_dcc) return ViewAction::UseDcc;
    if (d.is_storage) {
        if ((!d.storage_reads || d.shadow_live) &&
            shadow_image_eligible(d.shadow_feature_on, d.type, d.samples, d.sparse, d.width, d.height)) {
            return ViewAction::UseShadow;
        }
        return ViewAction::DropDcc;
    }
    if (d.is_sample) {
        if (direct_live_sample_allowed(d.color_dcc, d.has_shadow_image, d.shadow_live, d.direct_sample_on,
                                       d.is_active_rt)) {
            return ViewAction::UseShadowDirectSample;
        }
        if (!format_compatible(d.base_format, d.view_format)) return ViewAction::DropDcc;
        return ViewAction::UseDcc;
    }
    if (!format_compatible(d.base_format, d.view_format)) return ViewAction::DropDcc;
    return ViewAction::UseDcc;
}

struct HandleHitCheck {
    bool has_tex = false;
    bool tex_color_dcc = false;
    bool tex_has_shadow = false;
    bool tex_shadow_live = false;
    bool direct_sample_on = false;
    bool is_active_rt = false;
    bool is_sample = false;
    bool is_storage = false;
    bool req_storage_reads = false;
    bool cached_color_dcc = false;
    bool cached_dcc_shadow = false;
    bool cached_storage_reads = false;
    uint64_t cached_shadow_gen = 0;
    uint64_t cur_shadow_gen = 0;
    VkImage cached_backing = VK_NULL_HANDLE;
    VkImage main_image = VK_NULL_HANDLE;
    VkImage shadow_image = VK_NULL_HANDLE;
};

/// Validates a cached handle_hits entry against the texture's current backing image, shadow state, and storage read access.
inline bool handle_hit_valid(const HandleHitCheck& c) noexcept {
    if (!c.has_tex) return !c.cached_color_dcc && !c.cached_dcc_shadow;
    if (c.tex_color_dcc != c.cached_color_dcc) return false;
    if (!c.tex_color_dcc) return !c.cached_dcc_shadow && c.cached_backing == c.main_image;
    if (c.is_sample) {
        const bool want_shadow =
            direct_live_sample_allowed(c.tex_color_dcc, c.tex_has_shadow, c.tex_shadow_live,
                                       c.direct_sample_on, c.is_active_rt);
        if (want_shadow != c.cached_dcc_shadow) return false;
        const VkImage want_img = want_shadow ? c.shadow_image : c.main_image;
        if (c.cached_backing != want_img) return false;
        if (want_shadow && (!c.tex_has_shadow || c.cached_shadow_gen != c.cur_shadow_gen)) return false;
        return true;
    }
    if (c.is_storage) {
        if (c.req_storage_reads && !c.tex_shadow_live) return false;
        if (c.req_storage_reads != c.cached_storage_reads && !c.tex_shadow_live) return false;
        if (!c.cached_dcc_shadow || !c.tex_has_shadow || c.cached_backing != c.shadow_image ||
            c.cached_shadow_gen != c.cur_shadow_gen)
            return false;
        return true;
    }
    return !c.cached_dcc_shadow && c.cached_backing == c.main_image;
}

/// Whether a storage write is proven to overwrite every texel of every mip level and array layer of the target,
/// or the image already has UNDEFINED contents so discarding existing data when entering the shadow is safe.
inline bool shadow_discard_allowed(bool known_full_write, uint32_t write_w, uint32_t write_h,
                                   uint32_t tex_w, uint32_t tex_h, uint32_t tex_levels, uint32_t tex_layers,
                                   uint32_t write_level, VkImageLayout cur_layout) noexcept {
    if (cur_layout == VK_IMAGE_LAYOUT_UNDEFINED) return true;
    return known_full_write && write_level == 0u && tex_levels == 1u && tex_layers == 1u &&
           tex_w > 0u && tex_h > 0u && write_w == tex_w && write_h == tex_h;
}

/// Whether entering the DCC shadow requires ending an active render pass or emitting a barrier/copy.
inline bool shadow_needs_enter(bool color_dcc, bool has_shadow_image, bool shadow_live, bool need_read_barrier,
                               bool is_written, bool is_read) noexcept {
    if (!color_dcc || !has_shadow_image) return false;
    if (!shadow_live) return is_written;
    if (is_written) return true;
    return is_read && need_read_barrier;
}

enum class ShadowEnterAction : uint8_t {
    None,
    DiscardWriteOnly,
    CopyDccToShadow,
    ReadBarrierOnly,
    MarkDirtyOnly,
};

/// Decides the exact synchronization work when a shader binds a DCC texture's storage shadow image.
/// Only discards existing contents when `full_overwrite` is proven or `cur_layout == VK_IMAGE_LAYOUT_UNDEFINED`;
/// otherwise preserves untouched texels/mips/layers by copying the main DCC image into the shadow first.
inline ShadowEnterAction decide_shadow_enter(bool color_dcc, bool has_shadow_image, bool shadow_live,
                                             bool need_read_barrier, bool is_written, bool is_read,
                                             bool full_overwrite = false,
                                             VkImageLayout cur_layout = VK_IMAGE_LAYOUT_GENERAL) noexcept {
    if (!color_dcc || !has_shadow_image) return ShadowEnterAction::None;
    if (!shadow_live) {
        if (!is_written) return ShadowEnterAction::None;
        if (!is_read && (full_overwrite || cur_layout == VK_IMAGE_LAYOUT_UNDEFINED))
            return ShadowEnterAction::DiscardWriteOnly;
        return ShadowEnterAction::CopyDccToShadow;
    }
    if (is_read && need_read_barrier) return ShadowEnterAction::ReadBarrierOnly;
    if (is_written) return ShadowEnterAction::MarkDirtyOnly;
    return ShadowEnterAction::None;
}

enum class ShadowFlushAction : uint8_t {
    None,
    ClearLiveClean,
    SkipDiscardDirty,
    CopyShadowToDcc,
};

/// Decides whether transitioning a DCC texture back to its main image can discard/clear live state or must copy back.
inline ShadowFlushAction decide_shadow_flush(bool shadow_live, bool shadow_dirty, bool discard) noexcept {
    if (!shadow_live) return ShadowFlushAction::None;
    if (discard && shadow_dirty) return ShadowFlushAction::SkipDiscardDirty;
    if (discard || !shadow_dirty) return ShadowFlushAction::ClearLiveClean;
    return ShadowFlushAction::CopyShadowToDcc;
}

/// Whether GPU-to-guest write-back/readback should copy directly from the live non-DCC shadow image (which stays in
/// VK_IMAGE_LAYOUT_GENERAL and holds the authoritative GPU-written texels) instead of the stale main DCC image.
inline bool flush_uses_shadow(bool color_dcc, bool has_shadow_image, bool shadow_live) noexcept {
    return color_dcc && has_shadow_image && shadow_live;
}

/// Whether end_open_pass should eagerly transition a DCC color target from COLOR_ATTACHMENT_OPTIMAL to
/// SHADER_READ_ONLY_OPTIMAL so subsequent passes sampling it never split mid-pass.
inline bool should_eager_transition_on_pass_end(bool color_dcc, bool sampled_after_write,
                                                VkImageLayout cur_layout) noexcept {
    return color_dcc && sampled_after_write && cur_layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
}

/// Whether the next render pass can skip its duplicate pass_start_barrier because every attachment written in the
/// closing pass was a DCC color target synchronized by emit_layout_barrier (and no depth, block, or shader writes ran).
inline bool can_elide_pass_start_barrier_after_dcc(bool all_written_colors_transitioned, bool had_depth_write,
                                                   bool had_block_images, bool had_shader_write) noexcept {
    return all_written_colors_transitioned && !had_depth_write && !had_block_images && !had_shader_write;
}

struct StretchGfxDesc {
    bool feature_on = false;
    bool mako = false;
    uint32_t out_level = 0;
    bool same_texture = false;
    bool out_color_dcc = false;
    VkImageUsageFlags out_usage = 0;
    VkSampleCountFlagBits out_samples = VK_SAMPLE_COUNT_1_BIT;
    uint32_t out_levels = 1;
    uint32_t out_layers = 1;
    bool has_attach_view = false;
};

/// Whether Upscaler=Off can write directly to a DCC color target via the 1-triangle fullscreen graphics pass.
inline bool stretch_gfx_eligible(const StretchGfxDesc& d) noexcept {
    return d.feature_on && !d.mako && d.out_level == 0 && !d.same_texture && d.out_color_dcc &&
           (d.out_usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) != 0 && d.out_samples == VK_SAMPLE_COUNT_1_BIT &&
           d.out_levels == 1 && d.out_layers == 1 && d.has_attach_view;
}

struct PresentCopyDesc {
    bool feature_on = false;
    bool has_tex = false;
    bool tex_color_dcc = false;
    bool offscreen = false;
    bool has_shots = false;
    bool direct_scale = false;
    bool hudless_view = false;
    bool fg_after = false;
    bool framegen_on = false;
    bool headset_on = false;
    bool pause_active = false;
    bool shot_ask_busy = false;
    VkFormat tex_format = VK_FORMAT_UNDEFINED;
    VkFormat swap_format = VK_FORMAT_UNDEFINED;
    uint32_t src_w = 0;
    uint32_t src_h = 0;
    uint32_t swap_w = 0;
    uint32_t swap_h = 0;
};

/// Whether a present can keep the DCC source in TRANSFER_SRC_OPTIMAL and use vkCmdCopyImage instead of GENERAL + blit.
inline bool present_copy_1to1_eligible(const PresentCopyDesc& d) noexcept {
    return d.feature_on && d.has_tex && d.tex_color_dcc && !d.offscreen && !d.has_shots && !d.direct_scale &&
           !d.hudless_view && !d.fg_after && !d.framegen_on && !d.headset_on && !d.pause_active &&
           !d.shot_ask_busy && d.tex_format == d.swap_format && d.src_w > 0 && d.src_h > 0 &&
           d.src_w == d.swap_w && d.src_h == d.swap_h;
}

/// Whether the present draw step's source layout and destination rectangle admit an exact 1:1 vkCmdCopyImage.
inline bool present_copy_rect_matches(VkImageLayout src_layout, uint32_t src_w, uint32_t src_h,
                                      uint32_t rect_w, uint32_t rect_h) noexcept {
    return src_layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL && src_w > 0 && src_h > 0 &&
           src_w == rect_w && src_h == rect_h;
}

struct LayerHtileDiscardDesc {
    bool feature_on = false;
    bool is_depth = false;
    bool has_image = false;
    VkImageAspectFlags clear_aspect = 0;
    VkImageAspectFlags tex_aspect = 0;
    uint32_t pass_w = 0;
    uint32_t pass_h = 0;
    uint32_t tex_w = 0;
    uint32_t tex_h = 0;
    uint32_t tex_levels = 1;
    uint32_t tex_layers = 1;
    uint32_t level = 0;
    uint32_t layer = 0;
};

enum class DepthClearDiscard : uint8_t {
    None,
    WholeImage,
    SingleSubresource,
};

/// Decides whether a full-slice depth/stencil pass clear discards the whole image or a single array/mip slice for HTILE fast clear.
inline DepthClearDiscard decide_depth_clear_discard(const LayerHtileDiscardDesc& d) noexcept {
    if (!d.is_depth || !d.has_image || !d.clear_aspect || d.clear_aspect != d.tex_aspect ||
        d.tex_w == 0u || d.tex_h == 0u || d.level >= d.tex_levels || d.layer >= d.tex_layers)
        return DepthClearDiscard::None;
    const uint32_t lw = (d.tex_w >> d.level) > 0u ? (d.tex_w >> d.level) : 1u;
    const uint32_t lh = (d.tex_h >> d.level) > 0u ? (d.tex_h >> d.level) : 1u;
    if (d.pass_w != lw || d.pass_h != lh) return DepthClearDiscard::None;
    if (d.tex_levels == 1u && d.tex_layers == 1u) return DepthClearDiscard::WholeImage;
    return d.feature_on ? DepthClearDiscard::SingleSubresource : DepthClearDiscard::None;
}

/// Validates a single-subresource UNDEFINED -> layout discard barrier for multi-layer/multi-mip depth textures.
inline bool discard_subresource_valid(bool feature_on, bool is_depth, bool has_image, uint32_t level,
                                      uint32_t levels, uint32_t layer, uint32_t layers) noexcept {
    return feature_on && is_depth && has_image && level < levels && layer < layers;
}

} // namespace lsvk::color_dcc
