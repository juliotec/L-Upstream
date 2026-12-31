// Hardware color DCC (gpu/vk/color_dcc.h + real cuts from vk_texture.cpp and vk_draw.cpp):
// - Optimal-layout color targets (COLOR_ATTACHMENT_OPTIMAL <-> SHADER_READ_ONLY_OPTIMAL)
// - Write-only non-DCC storage shadow: preserves live DCC contents via CopyDccToShadow unless full overwrite is proven (F1)
// - handle_hits & backing-image validation across shadow/RT/storage-read state transitions (F2)
// - descriptors_disturbed preserves current draw's DCC resource lists until transitions complete (F3)
// - Graphics stretch readiness, compute fallback storage view resolution, and stand-in decline descriptor rebuild (F4)
// - UploadLayoutGuard for all-zero color clears of tracked DCC targets (F5)
// - Descriptor rebuild when fx_run drops DCC on scene_in before upscale stand-ins (F6)
// - Shadow allocation/retirement byte accounting in total_bytes (F7)
// - Eviction write-back of dirty live shadow copies from authoritative dcc_shadow_image (F15)
// - Descriptor rebuild preserves and restores ub_prog_key for program constant hooks (F16)
// - Eager end_open_pass transition, pass_start_barrier elision, and per-layer HTILE fast-clear discard
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan_core.h>
#include "check.h"
#include "gpu/vk/color_dcc.h"
#include "std_all.h"

namespace cd = lsvk::color_dcc;

TEST_CASE("color_dcc policy: formats, create eligibility, and shadow_discard_allowed") {
    VkFormat pair[2]{};
    CHECK(cd::srgb_pair(VK_FORMAT_R8G8B8A8_UNORM, pair));
    CHECK((pair[0] == VK_FORMAT_R8G8B8A8_UNORM && pair[1] == VK_FORMAT_R8G8B8A8_SRGB));
    CHECK(cd::srgb_pair(VK_FORMAT_B8G8R8A8_SRGB, pair));
    CHECK((pair[0] == VK_FORMAT_B8G8R8A8_UNORM && pair[1] == VK_FORMAT_B8G8R8A8_SRGB));
    CHECK(!cd::srgb_pair(VK_FORMAT_B10G11R11_UFLOAT_PACK32, pair));

    CHECK(cd::format_compatible(VK_FORMAT_B10G11R11_UFLOAT_PACK32, VK_FORMAT_B10G11R11_UFLOAT_PACK32));
    CHECK(!cd::format_compatible(VK_FORMAT_B10G11R11_UFLOAT_PACK32, VK_FORMAT_E5B9G9R9_UFLOAT_PACK32));
    CHECK(cd::format_compatible(VK_FORMAT_R8G8B8A8_UNORM, VK_FORMAT_R8G8B8A8_SRGB));
    CHECK(!cd::format_compatible(VK_FORMAT_R8G8B8A8_UNORM, VK_FORMAT_R32_UINT));

    cd::CreateDesc d{};
    d.feature_on = true, d.as_target = true, d.type = VK_IMAGE_TYPE_2D, d.samples = VK_SAMPLE_COUNT_1_BIT;
    d.sparse = false, d.width = 1280, d.height = 800, d.format = VK_FORMAT_B10G11R11_UFLOAT_PACK32, d.opted_out = false;
    CHECK(cd::create_eligible(d));
    d.width = 255; CHECK(!cd::create_eligible(d)); d.width = 256; CHECK(cd::create_eligible(d));
    d.height = 127; CHECK(!cd::create_eligible(d)); d.height = 128; CHECK(cd::create_eligible(d));
    d.opted_out = true; CHECK(!cd::create_eligible(d)); d.opted_out = false;
    d.sparse = true; CHECK(!cd::create_eligible(d)); d.sparse = false;
    d.as_target = false; CHECK(!cd::create_eligible(d)); d.as_target = true;
    d.samples = VK_SAMPLE_COUNT_4_BIT; CHECK(!cd::create_eligible(d)); d.samples = VK_SAMPLE_COUNT_1_BIT;
    d.format = VK_FORMAT_R32_UINT; CHECK(!cd::create_eligible(d));

    // F1: shadow_discard_allowed requires UNDEFINED layout OR proven full single-mip single-layer overwrite
    CHECK(cd::shadow_discard_allowed(false, 640, 400, 1280, 800, 3, 2, 1, VK_IMAGE_LAYOUT_UNDEFINED));
    CHECK(cd::shadow_discard_allowed(true, 1280, 800, 1280, 800, 1, 1, 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(!cd::shadow_discard_allowed(false, 1280, 800, 1280, 800, 1, 1, 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(!cd::shadow_discard_allowed(true, 1280, 720, 1280, 800, 1, 1, 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(!cd::shadow_discard_allowed(true, 1280, 800, 1280, 800, 2, 1, 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(!cd::shadow_discard_allowed(true, 1280, 800, 1280, 800, 1, 2, 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(!cd::shadow_discard_allowed(true, 1280, 800, 1280, 800, 1, 1, 1, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
}

TEST_CASE("color_dcc policy: write-only shadow preservation (F1), handle_hit_valid (F2), and view routing") {
    CHECK(cd::shadow_image_eligible(true, VK_IMAGE_TYPE_2D, VK_SAMPLE_COUNT_1_BIT, false, 1280, 800));
    CHECK(!cd::shadow_image_eligible(true, VK_IMAGE_TYPE_2D, VK_SAMPLE_COUNT_1_BIT, false, 512, 512));
    CHECK(!cd::shadow_image_eligible(false, VK_IMAGE_TYPE_2D, VK_SAMPLE_COUNT_1_BIT, false, 1280, 800));

    cd::ViewDesc v{};
    v.color_dcc = true, v.shadow_feature_on = true, v.direct_sample_on = true;
    v.type = VK_IMAGE_TYPE_2D, v.samples = VK_SAMPLE_COUNT_1_BIT, v.width = 1280, v.height = 800;
    v.base_format = VK_FORMAT_B10G11R11_UFLOAT_PACK32, v.view_format = VK_FORMAT_B10G11R11_UFLOAT_PACK32;

    // Write-only storage bind on 1280x800 uses the non-DCC shadow
    v.is_storage = true, v.storage_reads = false, v.shadow_live = false;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::UseShadow);
    // Read or read+write storage bind while shadow is NOT live drops DCC cleanly
    v.storage_reads = true, v.shadow_live = false;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::DropDcc);
    // Read storage bind while shadow IS already live stays on shadow
    v.storage_reads = true, v.shadow_live = true;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::UseShadow);
    // Small target storage bind drops DCC instead of allocating a shadow
    v.storage_reads = false, v.shadow_live = false, v.width = 512, v.height = 512;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::DropDcc);
    v.width = 1280, v.height = 800;

    // Sampled reads: live shadow -> UseShadowDirectSample unless active RT; non-live -> UseDcc; incompatible -> DropDcc
    v.is_storage = false, v.is_sample = true, v.has_shadow_image = true, v.shadow_live = true, v.is_active_rt = false;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::UseShadowDirectSample);
    v.is_active_rt = true;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::UseDcc);
    v.is_active_rt = false, v.shadow_live = false;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::UseDcc);
    v.view_format = VK_FORMAT_E5B9G9R9_UFLOAT_PACK32;
    CHECK(cd::decide_view_action(v) == cd::ViewAction::DropDcc);

    // F1: Shadow enter state machine — unproven write-only MUST copy DCC -> shadow to preserve untouched texels!
    CHECK(cd::decide_shadow_enter(true, true, false, false, true, false, false, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL) ==
          cd::ShadowEnterAction::CopyDccToShadow);
    CHECK(cd::decide_shadow_enter(true, true, false, false, true, true, false, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL) ==
          cd::ShadowEnterAction::CopyDccToShadow);
    // Proven full-image overwrite or UNDEFINED contents may safely discard
    CHECK(cd::decide_shadow_enter(true, true, false, false, true, false, true, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL) ==
          cd::ShadowEnterAction::DiscardWriteOnly);
    CHECK(cd::decide_shadow_enter(true, true, false, false, true, false, false, VK_IMAGE_LAYOUT_UNDEFINED) ==
          cd::ShadowEnterAction::DiscardWriteOnly);
    // Read+write NEVER discards even if full_overwrite is claimed
    CHECK(cd::decide_shadow_enter(true, true, false, false, true, true, true, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL) ==
          cd::ShadowEnterAction::CopyDccToShadow);
    CHECK(cd::decide_shadow_enter(true, true, true, true, false, true) == cd::ShadowEnterAction::ReadBarrierOnly);
    CHECK(cd::decide_shadow_enter(true, true, true, false, false, true) == cd::ShadowEnterAction::None);
    CHECK(!cd::shadow_needs_enter(true, true, true, false, false, true));
    CHECK(cd::shadow_needs_enter(true, true, true, true, false, true));
    CHECK(cd::shadow_needs_enter(true, true, false, false, true, false));
    CHECK(cd::shadow_needs_enter(true, true, false, false, true, true));
    CHECK(cd::decide_shadow_enter(true, true, true, false, true, false) == cd::ShadowEnterAction::MarkDirtyOnly);

    CHECK(cd::decide_shadow_flush(false, false, false) == cd::ShadowFlushAction::None);
    CHECK(cd::decide_shadow_flush(true, true, true) == cd::ShadowFlushAction::SkipDiscardDirty);
    CHECK(cd::decide_shadow_flush(true, false, false) == cd::ShadowFlushAction::ClearLiveClean);
    CHECK(cd::decide_shadow_flush(true, true, false) == cd::ShadowFlushAction::CopyShadowToDcc);

    // F2: handle_hit_valid checks backing image, shadow live/gen, active RT, and storage read requirement
    const VkImage img_main = reinterpret_cast<VkImage>(0x1111);
    const VkImage img_shad = reinterpret_cast<VkImage>(0x2222);
    cd::HandleHitCheck hc{};
    hc.has_tex = true, hc.tex_color_dcc = true, hc.tex_has_shadow = true, hc.tex_shadow_live = false;
    hc.direct_sample_on = true, hc.is_sample = true, hc.cached_color_dcc = true, hc.cached_dcc_shadow = false;
    hc.cached_shadow_gen = 5, hc.cur_shadow_gen = 5, hc.cached_backing = img_main;
    hc.main_image = img_main, hc.shadow_image = img_shad;
    CHECK(cd::handle_hit_valid(hc));
    hc.tex_shadow_live = true;
    CHECK(!cd::handle_hit_valid(hc));   // shadow became live -> old main-image view is stale
    hc.cached_dcc_shadow = true, hc.cached_backing = img_shad;
    CHECK(cd::handle_hit_valid(hc));
    hc.cur_shadow_gen = 6;
    CHECK(!cd::handle_hit_valid(hc));   // shadow_gen moved -> must re-resolve
    hc.cur_shadow_gen = 5, hc.is_active_rt = true;
    CHECK(!cd::handle_hit_valid(hc));   // bound as active RT -> must not use shadow view
    hc.is_active_rt = false, hc.is_sample = false, hc.is_storage = true;
    hc.tex_shadow_live = false, hc.req_storage_reads = false, hc.cached_storage_reads = false;
    CHECK(cd::handle_hit_valid(hc));
    hc.req_storage_reads = true;
    CHECK(!cd::handle_hit_valid(hc));   // storage read while !live must miss so DCC can drop
    hc.tex_shadow_live = true;
    CHECK(cd::handle_hit_valid(hc));
}

TEST_CASE("color_dcc policy: eager end_open_pass transition, pass_start_barrier elision, and layer HTILE discard") {
    CHECK(cd::should_eager_transition_on_pass_end(true, true, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(!cd::should_eager_transition_on_pass_end(true, false, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(!cd::should_eager_transition_on_pass_end(true, true, VK_IMAGE_LAYOUT_GENERAL));
    CHECK(!cd::should_eager_transition_on_pass_end(false, true, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));

    CHECK(cd::can_elide_pass_start_barrier_after_dcc(true, false, false, false));
    CHECK(!cd::can_elide_pass_start_barrier_after_dcc(false, false, false, false));
    CHECK(!cd::can_elide_pass_start_barrier_after_dcc(true, true, false, false));
    CHECK(!cd::can_elide_pass_start_barrier_after_dcc(true, false, true, false));
    CHECK(!cd::can_elide_pass_start_barrier_after_dcc(true, false, false, true));

    cd::LayerHtileDiscardDesc ld{};
    ld.feature_on = true, ld.is_depth = true, ld.has_image = true;
    ld.clear_aspect = VK_IMAGE_ASPECT_DEPTH_BIT, ld.tex_aspect = VK_IMAGE_ASPECT_DEPTH_BIT;
    ld.pass_w = 1600, ld.pass_h = 1600, ld.tex_w = 1600, ld.tex_h = 1600;
    ld.tex_levels = 1, ld.tex_layers = 3, ld.level = 0, ld.layer = 1;
    CHECK(cd::decide_depth_clear_discard(ld) == cd::DepthClearDiscard::SingleSubresource);
    ld.tex_layers = 1, ld.layer = 0;
    CHECK(cd::decide_depth_clear_discard(ld) == cd::DepthClearDiscard::WholeImage);
    ld.tex_layers = 3, ld.layer = 1, ld.feature_on = false;
    CHECK(cd::decide_depth_clear_discard(ld) == cd::DepthClearDiscard::None);
    ld.feature_on = true, ld.pass_w = 800;
    CHECK(cd::decide_depth_clear_discard(ld) == cd::DepthClearDiscard::None);

    // Graphics stretch and 1:1 present copy policy checks
    cd::StretchGfxDesc sg{true, false, 0, false, true, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT,
                          VK_SAMPLE_COUNT_1_BIT, 1, 1, true};
    CHECK(cd::stretch_gfx_eligible(sg));
    sg.mako = true;
    CHECK(!cd::stretch_gfx_eligible(sg));
    sg.mako = false, sg.same_texture = true;
    CHECK(!cd::stretch_gfx_eligible(sg));
    sg.same_texture = false, sg.has_attach_view = false;
    CHECK(!cd::stretch_gfx_eligible(sg));

    cd::PresentCopyDesc pc{true, true, true, false, false, false, false, false, false, false, false, false,
                           VK_FORMAT_R8G8B8A8_UNORM, VK_FORMAT_R8G8B8A8_UNORM, 1280, 800, 1280, 800};
    CHECK(cd::present_copy_1to1_eligible(pc));
    pc.swap_w = 1920;
    CHECK(!cd::present_copy_1to1_eligible(pc));
    pc.swap_w = 1280, pc.swap_format = VK_FORMAT_B8G8R8A8_UNORM;
    CHECK(!cd::present_copy_1to1_eligible(pc));
    CHECK(cd::present_copy_rect_matches(VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1280, 800, 1280, 800));
    CHECK(!cd::present_copy_rect_matches(VK_IMAGE_LAYOUT_GENERAL, 1280, 800, 1280, 800));
    CHECK(!cd::present_copy_rect_matches(VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1280, 800, 1920, 1080));

    // F15: flush_uses_shadow routes write-back directly from live shadow image
    CHECK(cd::flush_uses_shadow(true, true, true));
    CHECK(!cd::flush_uses_shadow(true, true, false));
    CHECK(!cd::flush_uses_shadow(true, false, true));
    CHECK(!cd::flush_uses_shadow(false, true, true));
}

namespace tex_cuts {
using namespace lsvk;
typedef struct VmaAllocation_T* VmaAllocation;
enum class ViewUse { Sample, Attachment, Storage };
namespace upscaler_rows { constexpr int OFF = 1; }
struct Texture {
    uint32_t id = 1;
    uint64_t gpu = 0x10000;
    VkImage image = VK_NULL_HANDLE;
    VmaAllocation allocation = nullptr;
    std::unordered_map<uint64_t, VkImageView> views;
    VkImage dcc_shadow_image = VK_NULL_HANDLE;
    VmaAllocation dcc_shadow_alloc = nullptr;
    std::unique_ptr<std::unordered_map<uint64_t, VkImageView>> dcc_shadow_views;
    uint64_t bytes = 0, pad = 0, dcc_shadow_bytes = 0, guest_size = 0;
    uint64_t last_frame = 0, last_written = 0, last_value = 0;
    uint64_t live_key = 0, pool_key = 0;
    bool released = false, retiring = false, gpu_written = false, uploaded = false;
    int bpb = 4, block_w = 1, block_h = 1;
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkFormat format = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
    VkSampleCountFlagBits samples = VK_SAMPLE_COUNT_1_BIT;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    VkImageCreateFlags create_flags = 0;
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    VkImageLayout layout = VK_IMAGE_LAYOUT_GENERAL;
    uint32_t width = 1280, height = 800, depth = 1, levels = 1, layers = 1;
    bool cube = false;
    uint64_t layout_cmd_rec = 0;
    VkImageLayout layout_before_cmd = VK_IMAGE_LAYOUT_GENERAL;
    bool color_dcc = false;
    bool dcc_sampled_after_write = false;
    bool dcc_shadow_live = false;
    bool dcc_shadow_dirty = false;
    bool dcc_shadow_need_read_barrier = false;
    VkImageLayout dcc_shadow_saved_layout = VK_IMAGE_LAYOUT_UNDEFINED;
    uint64_t dcc_shadow_flushed_rec = 0;
};
struct Dead {
    uint64_t value = 0;
    VkImage image = VK_NULL_HANDLE;
    VmaAllocation allocation = nullptr;
    std::vector<VkImageView> views;
    std::vector<int> extra;
};
std::vector<Dead> dead;
uint64_t total_bytes = 0;
bool g_color_dcc_on = true;
bool texture_color_dcc_on_fast() { return g_color_dcc_on; }
bool g_layer_htile_discard = true;
bool layer_htile_discard_enabled() { return g_layer_htile_discard; }
bool is_depth_texture(const Texture* t) {
    return t && (t->aspect & (VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT)) != 0;
}
bool is_dcc_color_texture(const Texture* t) { return texture_color_dcc_on_fast() && t && t->color_dcc; }
bool is_tracked_layout_texture(const Texture* t) { return is_depth_texture(t) || is_dcc_color_texture(t); }
VkCommandBuffer up_cmd = reinterpret_cast<VkCommandBuffer>(0x99);
VkCommandBuffer upload_cmd() { return up_cmd; }
uint64_t up_rec_id = 5;
std::atomic<uint64_t> g_dcc_shadow_gen{1};
std::atomic<int32_t> g_dcc_shadow_live_count{0};
std::atomic<int64_t> st_dcc_shadow_made{0}, st_dcc_to_shadow_wo_skip{0}, st_dcc_to_shadow_copy{0}, st_shadow_to_dcc{0},
    st_shadow_discard_skip{0}, st_dcc_drop_storage{0}, st_dcc_drop_format{0};
std::mutex dcc_optout_mu, pool_mu;
std::unordered_set<uint64_t> dcc_optout_gpus;
uint64_t rec_value = 100, frame_no = 500;
VkCommandBuffer dcc_drop_cmd = reinterpret_cast<VkCommandBuffer>(0x77);
int dcc_drop_prepare_calls = 0;
std::vector<VkCommandBuffer> full_barrier_cmds;
VkCommandBuffer draw_prepare_for_dcc_drop() {
    dcc_drop_prepare_calls++;
    return dcc_drop_cmd;
}
void pool_live_add(uint64_t, int) {}
std::vector<uint32_t> gone_ids;
void gone_note(uint32_t id) { gone_ids.push_back(id); }
void full_barrier(VkCommandBuffer c, const char* = nullptr) { full_barrier_cmds.push_back(c); }
std::vector<VkImageMemoryBarrier2> barriers;
std::vector<VkCommandBuffer> barrier_cmds;
struct CopyCall {
    VkImage src, dst;
    VkImageLayout src_layout, dst_layout;
    uint32_t region_count;
};
std::vector<CopyCall> copies;
struct ClearColorCall {
    VkImage image;
    VkImageLayout layout;
};
std::vector<ClearColorCall> color_clears;
std::vector<VkImageLayout> depth_clears;
uint64_t fake_alloc_bytes = 0;
uint64_t next_shadow_img = 0x5000;
VkImageUsageFlags last_created_usage = 0;
bool create_image(const VkImageCreateInfo& ci, VkImage& img, VmaAllocation& alloc, bool, bool) {
    last_created_usage = ci.usage;
    img = reinterpret_cast<VkImage>(++next_shadow_img);
    alloc = reinterpret_cast<VmaAllocation>(next_shadow_img + 0x10000);
    return true;
}
uint64_t allocation_size(VmaAllocation a) { return a ? fake_alloc_bytes : 0; }
void logf(const char*, ...) {}
void vkCmdPipelineBarrier2(VkCommandBuffer c, const VkDependencyInfo* di) {
    for (uint32_t i = 0; i < di->imageMemoryBarrierCount; i++) {
        barriers.push_back(di->pImageMemoryBarriers[i]);
        barrier_cmds.push_back(c);
    }
}
void vkCmdCopyImage(VkCommandBuffer, VkImage src, VkImageLayout sl, VkImage dst, VkImageLayout dl, uint32_t rc,
                    const VkImageCopy*) {
    copies.push_back({src, dst, sl, dl, rc});
}
void vkCmdClearDepthStencilImage(VkCommandBuffer, VkImage, VkImageLayout l, const VkClearDepthStencilValue*, uint32_t,
                                 const VkImageSubresourceRange*) {
    depth_clears.push_back(l);
}
void vkCmdClearColorImage(VkCommandBuffer, VkImage img, VkImageLayout l, const VkClearColorValue*, uint32_t,
                          const VkImageSubresourceRange*) {
    color_clears.push_back({img, l});
}
void texture_dcc_shadow_flush(VkCommandBuffer cmd, Texture& t, VkImageLayout target, bool discard);
void texture_transition_layout(VkCommandBuffer cmd, Texture* tex, VkImageLayout target, bool discard = false);
void texture_dcc_shadow_enter(VkCommandBuffer cmd, Texture* tex, bool is_written, bool is_read, bool full_overwrite = false);
#include "cut/dcc_tex_ops.inc"

void run_upload_all_zero_clear(Texture& tex) {
    const VkCommandBuffer ucmd = upload_cmd_for(tex);
    const VkImageSubresourceRange range{tex.aspect, 0, VK_REMAINING_MIP_LEVELS, 0, VK_REMAINING_ARRAY_LAYERS};
#include "cut/dcc_upload_zero_clear.inc"
}

// F15 stubs and real cuts: flush_copy_image, flush_record, retire_record
struct LevelGeo {
    uint32_t w = 1, h = 1, d = 1, tw = 1, th = 1, td = 1;
};
LevelGeo level_geo(const Texture& t, uint32_t level) {
    const uint32_t w = std::max(1u, t.width >> level);
    const uint32_t h = std::max(1u, t.height >> level);
    const uint32_t d = std::max(1u, t.depth >> level);
    return {w, h, d, w, h, d};
}
struct Flush {
    Texture* t = nullptr;
    uint64_t clip_lo = 0, clip_hi = 0;
    struct Part { uint32_t level, layer; uint64_t at, n; LevelGeo g; };
    std::vector<Part> parts;
    uint64_t total = 0;
    VkBuffer buf = VK_NULL_HANDLE;
    VmaAllocation alloc = nullptr;
    void* map = nullptr;
    uint64_t ring = UINT64_MAX;
    bool ok = false;
};
namespace evict_retire {
struct Then { uint64_t last_frame = 0, last_written = 0; bool released = false; };
} // namespace evict_retire
struct Retiring {
    uint64_t value = 0;
    uint64_t frame = 0;
    Flush f;
    uint32_t id = 0;
    evict_retire::Then then;
    uint64_t bytes = 0;
    bool remapped = false;
};
namespace rec {
uint64_t ring_mark() { return 77; }
} // namespace rec
VkCommandBuffer rb_cmd = reinterpret_cast<VkCommandBuffer>(0x88);
std::deque<Retiring> retiring;
uint64_t retiring_bytes = 0, retiring_staging = 0;
uint8_t fake_flush_map[64]{};
bool create_buffer_cached(uint64_t, VkBufferUsageFlags, VkBuffer& buf, VmaAllocation& alloc, void** map) {
    buf = reinterpret_cast<VkBuffer>(0xB001);
    alloc = reinterpret_cast<VmaAllocation>(0xA001);
    *map = fake_flush_map;
    return true;
}
void destroy_buffer(VkBuffer, VmaAllocation) {}
struct CopyToBufCall {
    VkCommandBuffer cmd;
    VkImage src;
    VkImageLayout layout;
    VkBuffer dst;
    uint32_t region_count;
    size_t barriers_before;
};
std::vector<CopyToBufCall> copy_to_bufs;
void vkCmdCopyImageToBuffer(VkCommandBuffer cmd, VkImage src, VkImageLayout layout, VkBuffer dst, uint32_t count,
                            const VkBufferImageCopy*) {
    copy_to_bufs.push_back({cmd, src, layout, dst, count, barriers.size()});
}
#include "cut/dcc_evict_writeback.inc"

struct Targets {
    int n = 0;
    Texture* color[8]{};
    VkImageView color_view[8]{};
    VkFormat color_format[8]{};
    uint8_t color_dcc_mask = 0;
    Texture* depth = nullptr;
    VkImageLayout depth_layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    uint32_t depth_level = 0, depth_layer = 0;
    uint32_t width = 1280, height = 800;
};
struct PendingClears {
    bool active = false;
    Targets at{};
    uint8_t color_mask = 0;
};
struct Pass {
    int n = 0;
    bool open = false;
    uint8_t color_dcc_mask = 0;
    bool has_block_images = false;
    bool wrote_memory = false;
    uint16_t written = 0;
    VkImageView color[8]{};
    Texture* tex[8]{};
    PendingClears pending{};
};
Pass g_pass{};
Pass& pass() { return g_pass; }
bool pending_targets_match(const PendingClears&, const Targets&) { return false; }
int end_pass_calls = 0;
void end_pass(VkCommandBuffer) {
    end_pass_calls++;
    g_pass.open = false;
    g_pass.pending.active = false;
}
int clean_dcc_calls = 0;
void note_pass_start_clean_dcc(VkCommandBuffer) { clean_dcc_calls++; }
#include "cut/dcc_pass_end.inc"

struct PushedState { VkCommandBuffer cmd = VK_NULL_HANDLE; };
PushedState g_pushed[2]{};
PushedState* pushed() { return g_pushed; }
int push_const_disturbed_calls = 0;
void push_constants_disturbed() { push_const_disturbed_calls++; }
struct DescWriter {
    struct TexRef { Texture* tex; size_t img_index; };
    struct DccStorageBind { Texture* tex; bool is_written; bool is_read; };
    std::vector<TexRef> depth_samples;
    std::vector<TexRef> color_dcc_samples;
    std::vector<DccStorageBind> dcc_storage_binds;
};
DescWriter g_dw{};
DescWriter& dw() { return g_dw; }
std::vector<Texture*> g_gfx_dcc_sampled;
std::vector<DescWriter::DccStorageBind> g_gfx_dcc_storage;
std::vector<Texture*>& gfx_color_dcc_sampled() { return g_gfx_dcc_sampled; }
std::vector<DescWriter::DccStorageBind>& gfx_dcc_storage_binds() { return g_gfx_dcc_storage; }
bool g_has_gfx_color_dcc_sampled = false;
bool g_has_gfx_dcc_storage_binds = false;
bool texture_dcc_shadow_needs_enter(const Texture* tex, bool is_written, bool is_read) {
    return tex && color_dcc::shadow_needs_enter(tex->color_dcc, tex->dcc_shadow_image != VK_NULL_HANDLE,
                                                tex->dcc_shadow_live, tex->dcc_shadow_need_read_barrier,
                                                is_written, is_read);
}
#include "cut/dcc_draw_sync_and_disturbed.inc"

// F4, F6 & F16 stubs and cuts
struct NvnState {
    uint64_t rt_serial = 1;
    struct { uint32_t mask = 0; } chmask;
    struct { uint32_t eq_rgb = 0; } blend[8];
};
struct Program { uint64_t key = 0; };
bool layer_htile_discard_on() { return g_layer_htile_discard; }
uint64_t targets_serial = ~0ull;
Targets cached_targets{};
int resolve_targets_calls = 0;
Targets g_resolved_targets{};
Targets targets(NvnState& s) {
    if (targets_serial == s.rt_serial) return cached_targets;
    resolve_targets_calls++;
    Targets at = g_resolved_targets;
    if (at.n > 0 && at.color[0])
        at.color_view[0] = reinterpret_cast<VkImageView>(reinterpret_cast<uintptr_t>(at.color[0]->image) | 0x100000u);
    targets_serial = s.rt_serial;
    cached_targets = at;
    return at;
}
Targets bare_targets(const NvnState&, Targets at) { return at; }
#include "cut/dcc_pass_and_rt.inc"
uint64_t ub_prog_key = 0;
bool grid_patch_want = false;
uint64_t grid_patch_at = UINT64_MAX;
bool last_build_grid_patch_want = false;
uint64_t last_build_grid_patch_at = 0;
uint64_t g_destroy_gen = 1;
uint64_t texture_destroy_generation() { return g_destroy_gen; }
bool tl_dispatch_off_gfx = false;
bool tl_dispatch_off_gfx_attached = false;
bool g_stretch_gfx_on = true;
bool g_stretch_gfx_ready = true;
bool g_temporal_wanted = false;
bool g_temporal_spatial = true;
int g_temporal_row = upscaler_rows::OFF;
bool g_storage_reads_flag = false;
Texture* g_view_tex = nullptr;
const VkImageView kAttachView = reinterpret_cast<VkImageView>(0xAAA1);
const VkImageView kStorageView = reinterpret_cast<VkImageView>(0xBBB2);
bool temporal_stretch_gfx_on() { return g_stretch_gfx_on; }
bool temporal_stretch_gfx_ready(bool) { return g_stretch_gfx_ready; }
bool temporal_wanted() { return g_temporal_wanted; }
bool temporal_spatial() { return g_temporal_spatial; }
int temporal_row() { return g_temporal_row; }
bool temporal_colour_pair(VkFormat, VkFormat) { return false; }
void texture_dcc_set_storage_reads(bool r) { g_storage_reads_flag = r; }
std::vector<ViewUse> view_uses_requested;
VkImageView texture_view_of(uint32_t, VkImageViewType, ViewUse use, VkFormat = VK_FORMAT_UNDEFINED,
                            Texture** tex_out = nullptr, uint32_t* level_out = nullptr) {
    view_uses_requested.push_back(use);
    if (tex_out) *tex_out = g_view_tex;
    if (level_out) *level_out = 0;
    return use == ViewUse::Attachment ? kAttachView : kStorageView;
}
struct UpscaleCall { VkImageView out_view, out_attach_view; };
std::vector<UpscaleCall> upscale_calls;
bool g_gfx_upscale_succeeds = true;
bool g_compute_upscale_succeeds = true;
bool temporal_upscale(VkCommandBuffer, uint64_t, bool, Texture*, VkImageView, Texture*, VkImageView out_view,
                      uint32_t, VkImageView out_attach_view) {
    upscale_calls.push_back({out_view, out_attach_view});
    if (out_attach_view && !out_view) return g_gfx_upscale_succeeds;
    return out_view != VK_NULL_HANDLE && g_compute_upscale_succeeds;
}
int dispatch_build_calls = 0;
bool g_build_bumps_dgen_once = false;
std::vector<uint64_t> build_desc_prog_keys;
void build_descriptors(const NvnState&, const Program&) {
    dispatch_build_calls++;
    build_desc_prog_keys.push_back(ub_prog_key);
    last_build_grid_patch_want = grid_patch_want;
    last_build_grid_patch_at = grid_patch_at;
    if (g_build_bumps_dgen_once) {
        g_build_bumps_dgen_once = false;
        g_destroy_gen++;
    }
}
#include "cut/dcc_stretch_and_fx.inc"

constexpr int LSVK_FX_BEFORE_UPSCALE = 0;
struct BoundStub {
    int resets = 0;
    void reset() { resets++; }
} g_bound;
BoundStub& bound() { return g_bound; }
bool g_fx_drops_dcc = false;
bool fx_run(VkCommandBuffer, int, Texture*, VkFormat, bool) {
    if (g_fx_drops_dcc) g_destroy_gen++;
    return true;
}
bool fsr3_stand_in(VkCommandBuffer, const NvnState&, const Program&) { return false; }
bool g_temporal_stand_in_takes = false;
int g_rebuilds_seen_before_temporal = 0;
bool temporal_stand_in(VkCommandBuffer, const NvnState&, const Program&) {
    g_rebuilds_seen_before_temporal = dispatch_build_calls;
    return g_temporal_stand_in_takes;
}
void finish_upscale_picture(VkCommandBuffer, Texture*, uint32_t, Texture*, bool, bool) {}
int64_t st_dispatches = 0;
bool dlss_async_tail_any() { return false; }
template <class Fn> void dlss_async_tail_add(Fn&&) {}
struct { bool vrs = false; } dev;
struct FocalSnapshot {};
void vrs_note_upscale_dispatch(const NvnState&, const Program&, Texture**, VkImageView*, VkFormat*) {}
void vrs_dispatch_adaptive(VkCommandBuffer, const Texture*, VkImageView, VkFormat, const FocalSnapshot&) {}

void run_dispatch_fx_and_fallback(VkCommandBuffer cmd, NvnState& s, const Program& p, Texture* picture,
                                  uint32_t picture_level, Texture* scene_in, VkFormat scene_format,
                                  bool sharpen_only, bool scene_swizzled, bool fx_on, uint64_t pre_fx_dgen,
                                  bool& off_gfx_used_attach, uint64_t indirect = 0) {
    Texture* vrs_in = nullptr;
    VkImageView vrs_in_view = VK_NULL_HANDLE;
    VkFormat vrs_in_format = VK_FORMAT_UNDEFINED;
    FocalSnapshot focal_state{};
#include "cut/dcc_dispatch_fx_and_fallback.inc"
}
} // namespace tex_cuts

TEST_CASE("color_dcc real cuts (F1, F5, F7): shadow preservation copy vs proven discard, UploadLayoutGuard zero-clear, and shadow budget") {
    using namespace tex_cuts;
    const VkCommandBuffer cmd = reinterpret_cast<VkCommandBuffer>(0x10);
    Texture t{};
    t.image = reinterpret_cast<VkImage>(0x100);
    t.color_dcc = true;
    t.width = 1280, t.height = 800, t.depth = 1, t.levels = 2, t.layers = 1;
    t.bytes = 4ull << 20;
    t.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;

    // F7: ensure_dcc_shadow adds shadow allocation bytes to total_bytes, and retire_dcc_shadow subtracts them cleanly
    dead.clear();
    total_bytes = t.bytes;
    fake_alloc_bytes = 5ull << 20;
    REQUIRE(ensure_dcc_shadow(t));
    CHECK(t.dcc_shadow_bytes == (5ull << 20));
    CHECK(total_bytes == (9ull << 20));
    retire_dcc_shadow(t, 42);
    CHECK(t.dcc_shadow_bytes == 0);
    CHECK(t.dcc_shadow_image == VK_NULL_HANDLE);
    CHECK(total_bytes == t.bytes);
    CHECK(dead.size() == 1);

    // Re-allocate shadow for F1 tests
    REQUIRE(ensure_dcc_shadow(t));
    CHECK(total_bytes == (9ull << 20));

    // F1 (a): Unproven write-only storage bind on live DCC image MUST preserve contents via CopyDccToShadow!
    barriers.clear(), copies.clear();
    const uint64_t g0 = g_dcc_shadow_gen.load();
    const int32_t live0 = g_dcc_shadow_live_count.load();
    texture_dcc_shadow_enter(cmd, &t, true, false, false);
    REQUIRE(copies.size() == 1);
    CHECK((copies[0].src == t.image && copies[0].dst == t.dcc_shadow_image &&
           copies[0].src_layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL &&
           copies[0].dst_layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL &&
           copies[0].region_count == 2u));
    CHECK((t.dcc_shadow_live && t.dcc_shadow_dirty && t.dcc_shadow_need_read_barrier &&
           t.dcc_shadow_saved_layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL &&
           g_dcc_shadow_gen.load() > g0 && g_dcc_shadow_live_count.load() == live0 + 1));

    // Read barrier clears need_read_barrier once, then no-ops on subsequent read
    barriers.clear();
    texture_dcc_shadow_enter(cmd, &t, false, true);
    REQUIRE(barriers.size() == 1);
    CHECK((barriers[0].oldLayout == VK_IMAGE_LAYOUT_GENERAL && barriers[0].newLayout == VK_IMAGE_LAYOUT_GENERAL &&
           !t.dcc_shadow_need_read_barrier));
    barriers.clear();
    texture_dcc_shadow_enter(cmd, &t, false, true);
    CHECK(barriers.empty());

    // F1 (b): Proven full-image overwrite discards shadow UNDEFINED -> GENERAL with 0 copies
    t.dcc_shadow_live = false, t.dcc_shadow_dirty = false, t.dcc_shadow_need_read_barrier = false;
    t.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    barriers.clear(), copies.clear();
    texture_dcc_shadow_enter(cmd, &t, true, false, true);
    CHECK(copies.empty());
    REQUIRE(barriers.size() == 1);
    CHECK((barriers[0].image == t.dcc_shadow_image && barriers[0].oldLayout == VK_IMAGE_LAYOUT_UNDEFINED &&
           barriers[0].newLayout == VK_IMAGE_LAYOUT_GENERAL && t.dcc_shadow_live && t.dcc_shadow_dirty));

    // F5: upload_all_zero on a tracked DCC color texture uses UploadLayoutGuard + TRANSFER_DST_OPTIMAL (never GENERAL!)
    Texture ztex{};
    ztex.image = reinterpret_cast<VkImage>(0x777);
    ztex.aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    ztex.color_dcc = true;
    ztex.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    ztex.layout_cmd_rec = up_rec_id;
    ztex.layout_before_cmd = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    barriers.clear(), color_clears.clear();
    run_upload_all_zero_clear(ztex);
    REQUIRE(color_clears.size() == 1);
    CHECK(color_clears[0].layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    REQUIRE(barriers.size() == 2);
    CHECK((barriers[0].oldLayout == VK_IMAGE_LAYOUT_UNDEFINED && barriers[0].newLayout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    CHECK((barriers[1].oldLayout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL &&
           barriers[1].newLayout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));

    // Eager dcc_on_pass_end + pass_start_barrier elision
    t.dcc_shadow_live = false, t.dcc_shadow_dirty = false;
    t.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    t.dcc_sampled_after_write = true;
    Pass ps{};
    ps.n = 1;
    ps.color[0] = reinterpret_cast<VkImageView>(0x300);
    ps.color_dcc_mask = 1u;
    ps.tex[0] = &t;
    ps.written = 1u;
    barriers.clear(), clean_dcc_calls = 0;
    dcc_on_pass_end(cmd, ps);
    REQUIRE(barriers.size() == 1);
    CHECK((barriers[0].oldLayout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL &&
           barriers[0].newLayout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL &&
           t.layout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL && clean_dcc_calls == 1 &&
           ps.color_dcc_mask == 0u));
    t.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    ps.color_dcc_mask = 1u;
    ps.written = (uint16_t)(1u | (1u << 8));
    barriers.clear(), clean_dcc_calls = 0;
    dcc_on_pass_end(cmd, ps);
    CHECK((barriers.size() == 1 && clean_dcc_calls == 0));
    t.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    ps.color_dcc_mask = 1u;
    ps.written = 1u, ps.wrote_memory = true;
    barriers.clear(), clean_dcc_calls = 0;
    dcc_on_pass_end(cmd, ps);
    CHECK((barriers.size() == 1 && clean_dcc_calls == 0));

    // Per-layer HTILE discard
    Texture depth_arr{};
    depth_arr.image = reinterpret_cast<VkImage>(0x400);
    depth_arr.aspect = VK_IMAGE_ASPECT_DEPTH_BIT;
    depth_arr.levels = 1, depth_arr.layers = 3;
    barriers.clear();
    texture_discard_subresource(cmd, &depth_arr, 0, 2, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    REQUIRE(barriers.size() == 1);
    CHECK((barriers[0].image == depth_arr.image && barriers[0].oldLayout == VK_IMAGE_LAYOUT_UNDEFINED &&
           barriers[0].newLayout == VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL &&
           barriers[0].subresourceRange.baseArrayLayer == 2 && barriers[0].subresourceRange.layerCount == 1));
}

TEST_CASE("color_dcc real cuts (F3, F4, F6): descriptors_disturbed preserves draw lists, stretch fallback resolves storage, and fx_run rebuilds descriptors") {
    using namespace tex_cuts;
    const VkCommandBuffer cmd = reinterpret_cast<VkCommandBuffer>(0x20);

    // F3: descriptors_disturbed runs AFTER dcc_draw_sync_sampled and BEFORE dcc_draw_transition_sampled_and_shadows;
    // it must invalidate pushed descriptors WITHOUT wiping the current draw's sampled DCC / storage shadow lists.
    Texture sampled_dcc{}, shadow_dcc{};
    sampled_dcc.image = reinterpret_cast<VkImage>(0x801);
    sampled_dcc.color_dcc = true;
    sampled_dcc.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    shadow_dcc.image = reinterpret_cast<VkImage>(0x802);
    shadow_dcc.dcc_shadow_image = reinterpret_cast<VkImage>(0x803);
    shadow_dcc.color_dcc = true;
    shadow_dcc.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;

    g_dw = {};
    g_dw.color_dcc_samples.push_back({&sampled_dcc, 0});
    g_dw.dcc_storage_binds.push_back({&shadow_dcc, true, false});
    dcc_draw_sync_sampled();
    REQUIRE((g_has_gfx_color_dcc_sampled && g_has_gfx_dcc_storage_binds));

    g_pushed[0].cmd = cmd, g_pushed[1].cmd = cmd;
    push_const_disturbed_calls = 0;
    descriptors_disturbed();
    CHECK((g_pushed[0].cmd == VK_NULL_HANDLE && g_pushed[1].cmd == VK_NULL_HANDLE && push_const_disturbed_calls == 1));
    CHECK((g_has_gfx_color_dcc_sampled && g_has_gfx_dcc_storage_binds));

    g_pass = {};
    barriers.clear(), copies.clear();
    Targets at{};
    dcc_draw_transition_sampled_and_shadows(cmd, at, false, false);
    CHECK(sampled_dcc.layout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
    CHECK((shadow_dcc.dcc_shadow_live && copies.size() == 1));

    // F4 (a): dcc_storage_view_of MUST NOT bind an attachment-only view when graphics stretch pipeline is NOT ready
    Texture out_tex{};
    out_tex.image = reinterpret_cast<VkImage>(0x901);
    out_tex.color_dcc = true;
    out_tex.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    g_view_tex = &out_tex;
    tl_dispatch_off_gfx = true, tl_dispatch_off_gfx_attached = false;
    g_stretch_gfx_ready = false;
    view_uses_requested.clear();
    const VkImageView v_not_ready = dcc_storage_view_of(7, VK_IMAGE_VIEW_TYPE_2D, VK_FORMAT_UNDEFINED, false, nullptr, nullptr);
    CHECK((v_not_ready == kStorageView && !tl_dispatch_off_gfx_attached));

    // When graphics stretch IS ready, dcc_storage_view_of returns the attachment view and marks tl_dispatch_off_gfx_attached
    g_stretch_gfx_ready = true;
    const VkImageView v_ready = dcc_storage_view_of(7, VK_IMAGE_VIEW_TYPE_2D, VK_FORMAT_UNDEFINED, false, nullptr, nullptr);
    CHECK((v_ready == kAttachView && tl_dispatch_off_gfx_attached));

    // F4 (b): temporal_stand_in_upscale tries graphics stretch with out_view=NULL; if it declines, it resolves a real
    // ViewUse::Storage view before falling back to compute stretch (never binding attachment-only view as storage!)
    Texture in_tex{};
    in_tex.image = reinterpret_cast<VkImage>(0x902);
    g_stretch_gfx_on = true, g_stretch_gfx_ready = true, g_gfx_upscale_succeeds = false, g_compute_upscale_succeeds = true;
    upscale_calls.clear(), view_uses_requested.clear();
    const bool ok = temporal_stand_in_upscale(cmd, 1, true, 7, VK_FORMAT_B10G11R11_UFLOAT_PACK32, &in_tex,
                                              kAttachView, &out_tex, kAttachView, 0);
    CHECK(ok);
    REQUIRE(upscale_calls.size() == 2);
    CHECK((upscale_calls[0].out_view == VK_NULL_HANDLE && upscale_calls[0].out_attach_view == kAttachView));
    CHECK((upscale_calls[1].out_view == kStorageView && upscale_calls[1].out_attach_view == VK_NULL_HANDLE));

    // F4 (c): if RX_VK_STRETCH_GFX=0 (g_stretch_gfx_on=false) and out_view was attachment-only, resolve real storage view
    g_stretch_gfx_on = false;
    upscale_calls.clear();
    const bool ok_off = temporal_stand_in_upscale(cmd, 1, true, 7, VK_FORMAT_B10G11R11_UFLOAT_PACK32, &in_tex,
                                                  kAttachView, &out_tex, kAttachView, 0);
    CHECK(ok_off);
    REQUIRE(upscale_calls.size() == 1);
    CHECK((upscale_calls[0].out_view == kStorageView && upscale_calls[0].out_attach_view == VK_NULL_HANDLE));

    // F4 (d): when graphics-stretch stand-in declines after attachment-only binding, dispatch rebuilds descriptors!
    NvnState s{};
    Program p{};
    p.key = 0x1122334455667788ull;
    g_dw = {};
    g_fx_drops_dcc = false, g_temporal_stand_in_takes = false, g_build_bumps_dgen_once = false;
    dispatch_build_calls = 0, ub_prog_key = 0;
    build_desc_prog_keys.clear();
    bool off_gfx_used_attach = true;
    run_dispatch_fx_and_fallback(cmd, s, p, nullptr, 0, nullptr, VK_FORMAT_UNDEFINED, false, false, false,
                                 g_destroy_gen, off_gfx_used_attach);
    CHECK(dispatch_build_calls == 1);
    REQUIRE(build_desc_prog_keys.size() == 1);
    CHECK(build_desc_prog_keys[0] == p.key);
    CHECK(ub_prog_key == 0);

    // F6: when fx_run drops DCC on scene_in (bumping destroy_gen), dispatch MUST rebuild descriptors BEFORE temporal_stand_in!
    g_fx_drops_dcc = true, g_temporal_stand_in_takes = true;
    dispatch_build_calls = 0, g_rebuilds_seen_before_temporal = 0, ub_prog_key = 0;
    build_desc_prog_keys.clear();
    off_gfx_used_attach = false;
    const uint64_t pre_dgen = g_destroy_gen;
    run_dispatch_fx_and_fallback(cmd, s, p, &out_tex, 0, &in_tex, VK_FORMAT_B10G11R11_UFLOAT_PACK32, false, false, true,
                                 pre_dgen, off_gfx_used_attach);
    CHECK(g_rebuilds_seen_before_temporal == 1);
    CHECK(dispatch_build_calls == 1);
    REQUIRE(build_desc_prog_keys.size() == 1);
    CHECK(build_desc_prog_keys[0] == p.key);
    CHECK(ub_prog_key == 0);

    // F16: dispatch_rebuild_descriptors preserves p.key across build_descriptors retries and restores prior ub_prog_key
    constexpr uint64_t kPrevKey = 0xfeedfacecafebeefull;
    p.key = 0xdeadbeef01020304ull;
    ub_prog_key = kPrevKey;
    dispatch_build_calls = 0;
    g_build_bumps_dgen_once = true;
    build_desc_prog_keys.clear();
    dispatch_rebuild_descriptors(cmd, s, p);
    CHECK(dispatch_build_calls == 2);
    REQUIRE(build_desc_prog_keys.size() == 2);
    CHECK((build_desc_prog_keys[0] == p.key && build_desc_prog_keys[1] == p.key));
    CHECK(ub_prog_key == kPrevKey);
    ub_prog_key = 0;
}

TEST_CASE("color_dcc real cuts (F15): eviction write-back via retire_record on upload_cmd preserves dirty live shadow") {
    using namespace tex_cuts;

    // 1) Evicting a color DCC texture with a dirty live shadow via retire_record() (which records onto upload_cmd()
    // where emit_layout_barrier skips flushing live shadows) MUST emit a GENERAL->GENERAL shadow memory barrier and
    // copy directly from dcc_shadow_image in VK_IMAGE_LAYOUT_GENERAL — never from the stale main image.
    Texture shadow_tex{};
    shadow_tex.id = 42;
    shadow_tex.gpu = 0x200000;
    shadow_tex.guest_size = 4ull << 20;
    shadow_tex.bytes = 4ull << 20;
    shadow_tex.dcc_shadow_bytes = 4ull << 20;
    shadow_tex.image = reinterpret_cast<VkImage>(0xC100);
    shadow_tex.dcc_shadow_image = reinterpret_cast<VkImage>(0xC200);
    shadow_tex.color_dcc = true;
    shadow_tex.dcc_shadow_live = true;
    shadow_tex.dcc_shadow_dirty = true;
    shadow_tex.layout = VK_IMAGE_LAYOUT_UNDEFINED;
    shadow_tex.dcc_shadow_saved_layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    shadow_tex.width = 1280, shadow_tex.height = 800, shadow_tex.depth = 1, shadow_tex.levels = 2, shadow_tex.layers = 1;

    barriers.clear(), copy_to_bufs.clear(), retiring.clear();
    retiring_bytes = 0, retiring_staging = 0;
    const int64_t flushes_before = st_shadow_to_dcc.load();
    VkCommandBuffer cmd = VK_NULL_HANDLE;
    REQUIRE(retire_record(&shadow_tex, cmd));
    CHECK(cmd == up_cmd);
    CHECK(st_shadow_to_dcc.load() == flushes_before);
    REQUIRE(copy_to_bufs.size() == 1);
    CHECK((copy_to_bufs[0].cmd == up_cmd && copy_to_bufs[0].src == shadow_tex.dcc_shadow_image &&
           copy_to_bufs[0].layout == VK_IMAGE_LAYOUT_GENERAL && copy_to_bufs[0].region_count == 2u));
    REQUIRE(barriers.size() == 1);
    CHECK(copy_to_bufs[0].barriers_before == 1u);
    CHECK((barriers[0].image == shadow_tex.dcc_shadow_image &&
           barriers[0].oldLayout == VK_IMAGE_LAYOUT_GENERAL &&
           barriers[0].newLayout == VK_IMAGE_LAYOUT_GENERAL &&
           (barriers[0].srcAccessMask & VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT) != 0 &&
           barriers[0].dstStageMask == VK_PIPELINE_STAGE_2_COPY_BIT &&
           barriers[0].dstAccessMask == VK_ACCESS_2_TRANSFER_READ_BIT));
    // Live shadow state and main layout remain intact in case retirement is later cancelled.
    CHECK((shadow_tex.dcc_shadow_live && shadow_tex.dcc_shadow_dirty &&
           shadow_tex.layout == VK_IMAGE_LAYOUT_UNDEFINED &&
           shadow_tex.dcc_shadow_saved_layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK((shadow_tex.retiring && retiring.size() == 1 && retiring_bytes == (8ull << 20)));

    // 2) Evicting a non-shadow DCC texture on upload_cmd() transitions the main image to TRANSFER_SRC_OPTIMAL and copies it.
    Texture plain_dcc{};
    plain_dcc.id = 43;
    plain_dcc.gpu = 0x600000;
    plain_dcc.guest_size = 2ull << 20;
    plain_dcc.bytes = 2ull << 20;
    plain_dcc.image = reinterpret_cast<VkImage>(0xC300);
    plain_dcc.dcc_shadow_image = reinterpret_cast<VkImage>(0xC400);
    plain_dcc.color_dcc = true;
    plain_dcc.dcc_shadow_live = false;
    plain_dcc.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    plain_dcc.width = 1280, plain_dcc.height = 800, plain_dcc.depth = 1, plain_dcc.levels = 1, plain_dcc.layers = 1;

    barriers.clear(), copy_to_bufs.clear();
    REQUIRE(retire_record(&plain_dcc, cmd));
    REQUIRE(barriers.size() == 1);
    CHECK((barriers[0].image == plain_dcc.image &&
           barriers[0].oldLayout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL &&
           barriers[0].newLayout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
    REQUIRE(copy_to_bufs.size() == 1);
    CHECK((copy_to_bufs[0].src == plain_dcc.image &&
           copy_to_bufs[0].layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL &&
           plain_dcc.layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));

    // 3) Evicting a non-DCC texture copies main image in GENERAL with no extra barrier.
    Texture non_dcc{};
    non_dcc.id = 44;
    non_dcc.gpu = 0x900000;
    non_dcc.guest_size = 1ull << 20;
    non_dcc.bytes = 1ull << 20;
    non_dcc.image = reinterpret_cast<VkImage>(0xC500);
    non_dcc.color_dcc = false;
    non_dcc.layout = VK_IMAGE_LAYOUT_GENERAL;
    non_dcc.width = 256, non_dcc.height = 256, non_dcc.depth = 1, non_dcc.levels = 1, non_dcc.layers = 1;

    barriers.clear(), copy_to_bufs.clear();
    REQUIRE(retire_record(&non_dcc, cmd));
    CHECK(barriers.empty());
    REQUIRE(copy_to_bufs.size() == 1);
    CHECK((copy_to_bufs[0].src == non_dcc.image && copy_to_bufs[0].layout == VK_IMAGE_LAYOUT_GENERAL));
}

TEST_CASE("color_dcc NVIDIA fast path (!texture_color_dcc_on_fast()): zero-overhead bypass on non-DCC devices") {
    using namespace tex_cuts;
    const VkCommandBuffer cmd = reinterpret_cast<VkCommandBuffer>(0x30);
    g_color_dcc_on = false;

    // 1) dcc_on_pass_end skips all eager transitions and pass-start barrier elision
    Texture t{};
    t.image = reinterpret_cast<VkImage>(0xD100);
    t.color_dcc = true;
    t.dcc_sampled_after_write = true;
    t.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    Pass ps{};
    ps.n = 1, ps.color[0] = reinterpret_cast<VkImageView>(0xD200), ps.tex[0] = &t, ps.written = 1u;
    barriers.clear(), clean_dcc_calls = 0;
    dcc_on_pass_end(cmd, ps);
    CHECK((barriers.empty() && clean_dcc_calls == 0));

    // 2) dcc_draw_sync_sampled and dcc_draw_transition_sampled_and_shadows are immediate no-ops
    g_dw = {};
    g_dw.color_dcc_samples.push_back({&t, 0});
    g_gfx_dcc_sampled.clear(), g_gfx_dcc_storage.clear();
    g_has_gfx_color_dcc_sampled = false, g_has_gfx_dcc_storage_binds = false;
    dcc_draw_sync_sampled();
    CHECK((!g_has_gfx_color_dcc_sampled && !g_has_gfx_dcc_storage_binds));
    Targets at{};
    dcc_draw_transition_sampled_and_shadows(cmd, at, false, false);
    CHECK(barriers.empty());

    // 3) dcc_storage_view_of calls ViewUse::Storage directly without attachment probing or storage_reads TLS writes
    tl_dispatch_off_gfx = true, tl_dispatch_off_gfx_attached = false;
    g_stretch_gfx_ready = true, g_storage_reads_flag = false;
    view_uses_requested.clear();
    const VkImageView sv = dcc_storage_view_of(9, VK_IMAGE_VIEW_TYPE_2D, VK_FORMAT_UNDEFINED, true, nullptr, nullptr);
    CHECK((sv == kStorageView && !tl_dispatch_off_gfx_attached && !g_storage_reads_flag));
    REQUIRE(view_uses_requested.size() == 1);
    CHECK(view_uses_requested[0] == ViewUse::Storage);

    // 4) dispatch_build_descriptors and fx_run do not trigger spurious descriptor rebuilds on non-DCC destroy_gen bumps
    NvnState s{};
    Program p{};
    p.key = 0x123456789abcdef0ull;
    dispatch_build_calls = 0, g_build_bumps_dgen_once = true;
    dispatch_build_descriptors(s, p);
    CHECK(dispatch_build_calls == 1);
    g_build_bumps_dgen_once = false;

    g_fx_drops_dcc = true, g_temporal_stand_in_takes = true;
    dispatch_build_calls = 0, g_rebuilds_seen_before_temporal = 0;
    bool off_gfx_used_attach = false;
    const uint64_t pre_dgen = g_destroy_gen;
    run_dispatch_fx_and_fallback(cmd, s, p, &t, 0, &t, VK_FORMAT_B10G11R11_UFLOAT_PACK32, false, false, true,
                                 pre_dgen, off_gfx_used_attach);
    CHECK((g_rebuilds_seen_before_temporal == 0 && dispatch_build_calls == 0));

    // 5) emit_layout_barrier skips shadow flush when !texture_color_dcc_on_fast()
    Texture d{};
    d.image = reinterpret_cast<VkImage>(0xD300);
    d.aspect = VK_IMAGE_ASPECT_DEPTH_BIT;
    d.layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    d.dcc_shadow_live = true;
    const int64_t sf_before = st_shadow_to_dcc.load();
    barriers.clear();
    emit_layout_barrier(cmd, &d, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                        VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL, false);
    CHECK((st_shadow_to_dcc.load() == sf_before && barriers.size() == 1));

    g_color_dcc_on = true;
}

TEST_CASE("color_dcc real cuts: texture_dcc_shadow_flush, texture_drop_color_dcc, UploadLayoutGuard shadow upload, RT DCC storage, and dispatch shadow deferral") {
    using namespace tex_cuts;
    const VkCommandBuffer cmd = reinterpret_cast<VkCommandBuffer>(0x40);
    g_color_dcc_on = true;

    // 1) Real texture_dcc_shadow_flush: copies dcc_shadow_image -> main image, transitions shadow back to GENERAL
    //    and main image to target layout, and clears live/dirty/need_read_barrier flags + live count + gen.
    Texture t{};
    t.id = 71, t.gpu = 0x710000, t.bytes = 4ull << 20;
    t.image = reinterpret_cast<VkImage>(0xE100);
    t.color_dcc = true, t.width = 1280, t.height = 800, t.depth = 1, t.levels = 2, t.layers = 1;
    t.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    dead.clear(), total_bytes = t.bytes, fake_alloc_bytes = 4ull << 20;
    REQUIRE(ensure_dcc_shadow(t));
    texture_dcc_shadow_enter(cmd, &t, true, false, false);
    REQUIRE((t.dcc_shadow_live && t.dcc_shadow_dirty));
    const int32_t live_before = g_dcc_shadow_live_count.load();
    const uint64_t gen_before = g_dcc_shadow_gen.load();
    barriers.clear(), copies.clear();
    texture_dcc_shadow_flush(cmd, t, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, false);
    REQUIRE(copies.size() == 1);
    CHECK((copies[0].src == t.dcc_shadow_image && copies[0].dst == t.image &&
           copies[0].src_layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL &&
           copies[0].dst_layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL && copies[0].region_count == 2u));
    CHECK((!t.dcc_shadow_live && !t.dcc_shadow_dirty && !t.dcc_shadow_need_read_barrier &&
           t.layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL &&
           g_dcc_shadow_live_count.load() == live_before - 1 && g_dcc_shadow_gen.load() > gen_before));
    REQUIRE(barriers.size() == 4);
    CHECK((barriers[2].image == t.dcc_shadow_image && barriers[2].newLayout == VK_IMAGE_LAYOUT_GENERAL));
    CHECK((barriers[3].image == t.image && barriers[3].newLayout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));

    // 2) Real texture_drop_color_dcc: recreates image with STORAGE_BIT, copies existing contents from old image,
    //    retires old image + shadow, clears color_dcc, sets GENERAL layout, and opts out t.gpu.
    const VkImage old_img = t.image;
    t.gpu_written = true;
    t.layout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    t.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    barriers.clear(), copies.clear(), dead.clear(), gone_ids.clear();
    dcc_optout_gpus.clear();
    REQUIRE(texture_drop_color_dcc(t, true, t.format));
    CHECK((!t.color_dcc && t.image != old_img && t.layout == VK_IMAGE_LAYOUT_GENERAL));
    CHECK((t.usage & VK_IMAGE_USAGE_STORAGE_BIT) != 0);
    CHECK((last_created_usage & VK_IMAGE_USAGE_STORAGE_BIT) != 0);
    CHECK((t.dcc_shadow_image == VK_NULL_HANDLE && t.dcc_shadow_bytes == 0 && dcc_optout_gpus.count(t.gpu) == 1));
    REQUIRE(copies.size() == 1);
    CHECK((copies[0].src == old_img && copies[0].dst == t.image && copies[0].region_count == 2u));
    CHECK((dead.size() == 2 && gone_ids.size() == 1 && gone_ids[0] == t.id));

    // 3) UploadLayoutGuard onto a live shadow target:
    //    (a) Whole upload (discard=true): drops live shadow without copying shadow->main, transitions main -> TRANSFER_DST.
    Texture u{};
    u.id = 72, u.gpu = 0x720000, u.bytes = 4ull << 20;
    u.image = reinterpret_cast<VkImage>(0xE200);
    u.color_dcc = true, u.width = 1280, u.height = 800, u.depth = 1, u.levels = 1, u.layers = 1;
    u.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    u.layout_cmd_rec = up_rec_id - 1;
    REQUIRE(ensure_dcc_shadow(u));
    texture_dcc_shadow_enter(up_cmd, &u, true, false, true);
    REQUIRE((u.dcc_shadow_live && u.dcc_shadow_dirty && u.layout == VK_IMAGE_LAYOUT_UNDEFINED));
    barriers.clear(), copies.clear();
    {
        UploadLayoutGuard lg(up_cmd, &u, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, true);
    }
    CHECK((copies.empty() && !u.dcc_shadow_live && !u.dcc_shadow_dirty &&
           u.layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    REQUIRE(barriers.size() == 1);
    CHECK((barriers[0].image == u.image && barriers[0].oldLayout == VK_IMAGE_LAYOUT_UNDEFINED &&
           barriers[0].newLayout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));

    //    (b) Partial upload (discard=false): flushes dirty live shadow -> main BEFORE upload writes into TRANSFER_DST!
    u.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    u.layout_cmd_rec = up_rec_id - 1;
    texture_dcc_shadow_enter(up_cmd, &u, true, false, true);
    REQUIRE((u.dcc_shadow_live && u.dcc_shadow_dirty));
    barriers.clear(), copies.clear();
    {
        UploadLayoutGuard lg(up_cmd, &u, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, false);
    }
    REQUIRE(copies.size() == 1);
    CHECK((copies[0].src == u.dcc_shadow_image && copies[0].dst == u.image));
    CHECK((!u.dcc_shadow_live && !u.dcc_shadow_dirty && u.layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));

    //    (c) Shadow live from earlier recording, then r.cmd copied the shadow back in this recording (#174723):
    //        layout_before_cmd is saved as dcc_shadow_saved_layout (never UNDEFINED), dcc_shadow_flushed_rec == up_rec_id,
    //        so upload_cmd_for(u) routes the later upload onto main cmd (dcc_drop_cmd) AFTER the copy-back with a full_barrier
    //        (never onto up_cmd before r.cmd's copy-back!), and even an UNDEFINED restore on up_cmd never emits newLayout=UNDEFINED!
    u.layout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    u.layout_cmd_rec = up_rec_id - 1;
    u.dcc_shadow_flushed_rec = 0;
    texture_dcc_shadow_enter(up_cmd, &u, true, false, true);
    REQUIRE((u.dcc_shadow_live && u.dcc_shadow_saved_layout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL));
    texture_transition_layout(cmd, &u, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, false);
    CHECK((u.layout_cmd_rec == up_rec_id && u.layout_before_cmd == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL &&
           u.dcc_shadow_flushed_rec == up_rec_id));
    barriers.clear(), barrier_cmds.clear(), full_barrier_cmds.clear();
    const VkCommandBuffer post_flush_ucmd = upload_cmd_for(u);
    CHECK((post_flush_ucmd == dcc_drop_cmd && post_flush_ucmd != up_cmd));
    CHECK((full_barrier_cmds.size() == 1 && full_barrier_cmds[0] == dcc_drop_cmd));
    {
        UploadLayoutGuard lg(post_flush_ucmd, &u, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, true);
    }
    REQUIRE(barriers.size() == 1);
    CHECK((barrier_cmds[0] == dcc_drop_cmd && barriers[0].newLayout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL &&
           u.layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    u.dcc_shadow_flushed_rec = 0;
    CHECK(upload_cmd_for(u) == up_cmd);
    u.layout_before_cmd = VK_IMAGE_LAYOUT_UNDEFINED;
    u.dcc_shadow_saved_layout = VK_IMAGE_LAYOUT_UNDEFINED;
    barriers.clear(), barrier_cmds.clear();
    {
        UploadLayoutGuard lg(up_cmd, &u, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, true);
    }
    for (const auto& b : barriers) CHECK(b.newLayout != VK_IMAGE_LAYOUT_UNDEFINED);

    // 4) Real dcc_pass_transition_colors_slow (full_clear -> discard=true drops dirty shadow) & dcc_pass_transition_depth_slow
    u.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    texture_dcc_shadow_enter(cmd, &u, true, false, true);
    REQUIRE((u.dcc_shadow_live && u.dcc_shadow_dirty));
    Targets pat{};
    pat.n = 1, pat.color[0] = &u, pat.color_dcc_mask = 1u, pat.width = 1280, pat.height = 800;
    barriers.clear(), copies.clear();
    dcc_pass_transition_colors_slow(cmd, pat, 1u);
    CHECK((!u.dcc_shadow_live && copies.empty() && u.layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));

    Texture darr{};
    darr.image = reinterpret_cast<VkImage>(0xE300);
    darr.aspect = VK_IMAGE_ASPECT_DEPTH_BIT;
    darr.width = 1600, darr.height = 1600, darr.levels = 1, darr.layers = 3;
    darr.layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
    pat.depth = &darr, pat.depth_layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    pat.depth_level = 0, pat.depth_layer = 2, pat.width = 1600, pat.height = 1600;
    barriers.clear();
    dcc_pass_transition_depth_slow(cmd, pat, VK_IMAGE_ASPECT_DEPTH_BIT, false);
    REQUIRE(barriers.size() == 2);
    CHECK((barriers[1].image == darr.image && barriers[1].oldLayout == VK_IMAGE_LAYOUT_UNDEFINED &&
           barriers[1].subresourceRange.baseArrayLayer == 2 && barriers[1].subresourceRange.layerCount == 1));

    // 5) Real rt_ensure_dcc_storage_slow: drops DCC to STORAGE_BIT + GENERAL on RT light mask and lit colour,
    //    invalidates targets_serial (even for a brand-new never-written gpu_written=false target: #174721/#174722),
    //    and re-resolves targets so the fresh VkImageView is returned instead of stale cached_targets!
    Texture rt_mask{}, rt_lit{};
    rt_mask.id = 80, rt_mask.gpu = 0x800000, rt_mask.image = reinterpret_cast<VkImage>(0xE400);
    rt_mask.format = VK_FORMAT_R8G8B8A8_UNORM, rt_mask.color_dcc = true, rt_mask.gpu_written = true;
    rt_mask.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    rt_lit.id = 81, rt_lit.gpu = 0x810000, rt_lit.image = reinterpret_cast<VkImage>(0xE500);
    rt_lit.format = VK_FORMAT_B10G11R11_UFLOAT_PACK32, rt_lit.color_dcc = true, rt_lit.gpu_written = false, rt_lit.uploaded = false;
    rt_lit.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    NvnState rs{};
    rs.rt_serial = 42, rs.chmask.mask = 1u, rs.blend[0].eq_rgb = 4u;
    Targets rta{};
    rta.n = 1, rta.color[0] = &rt_mask, rta.color_format[0] = VK_FORMAT_R8G8B8A8_UNORM;
    rta.color_view[0] = reinterpret_cast<VkImageView>(0x10E400);
    g_resolved_targets = rta;
    targets_serial = rs.rt_serial, cached_targets = rta;
    end_pass_calls = 0, resolve_targets_calls = 0, dcc_drop_prepare_calls = 0;
    rt_ensure_dcc_storage_slow(cmd, rs, rta);
    CHECK((!rt_mask.color_dcc && (rt_mask.usage & VK_IMAGE_USAGE_STORAGE_BIT) != 0 &&
           rt_mask.layout == VK_IMAGE_LAYOUT_GENERAL && end_pass_calls == 1 && resolve_targets_calls == 1 &&
           rta.color_view[0] != reinterpret_cast<VkImageView>(0x10E400)));

    // Never-written (gpu_written=false, uploaded=false) B10G11R11 target with stale cached_targets (#174721/#174722):
    // texture_drop_color_dcc calls draw_prepare_for_dcc_drop() unconditionally AND rt_ensure_dcc_storage_slow resets
    // targets_serial = ~0ull so targets(rs) MUST NOT return the stale retired view!
    const VkImageView stale_lit_view = reinterpret_cast<VkImageView>(0x10E500);
    rta.color[0] = &rt_lit, rta.color_format[0] = VK_FORMAT_B10G11R11_UFLOAT_PACK32, rta.color_view[0] = stale_lit_view;
    rs.rt_serial = 43, rs.chmask.mask = 0u, rs.blend[0].eq_rgb = 0u;
    g_resolved_targets = rta;
    targets_serial = rs.rt_serial, cached_targets = rta;
    end_pass_calls = 0, resolve_targets_calls = 0, dcc_drop_prepare_calls = 0;
    rt_ensure_dcc_storage_slow(cmd, rs, rta);
    CHECK((!rt_lit.color_dcc && (rt_lit.usage & VK_IMAGE_USAGE_STORAGE_BIT) != 0 &&
           rt_lit.layout == VK_IMAGE_LAYOUT_GENERAL && end_pass_calls == 1 && resolve_targets_calls == 1 &&
           dcc_drop_prepare_calls == 1 && rta.color_view[0] != stale_lit_view));

    // 6) Deferred dispatch shadow entry: dispatch_post_descriptors does NOT copy main -> shadow before upscaler stand-ins,
    //    dispatch_enter_dcc_shadows drops DCC + rebuilds descriptors if the same texture is both sampled and written,
    //    and indirect dispatch rebuilds arm grid_patch_want around dispatch_build_descriptors (#174725)!
    Texture ups{}, both{};
    ups.id = 82, ups.gpu = 0x820000, ups.image = reinterpret_cast<VkImage>(0xE600);
    ups.color_dcc = true, ups.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    REQUIRE(ensure_dcc_shadow(ups));
    g_dw = {};
    g_dw.dcc_storage_binds.push_back({&ups, true, false});
    copies.clear();
    (void)dispatch_post_descriptors(cmd);
    CHECK((!ups.dcc_shadow_live && copies.empty()));
    Program dp{};
    dp.key = 0x5555ull;
    dispatch_enter_dcc_shadows(cmd, rs, dp);
    CHECK((ups.dcc_shadow_live && copies.size() == 1));

    both.id = 83, both.gpu = 0x830000, both.image = reinterpret_cast<VkImage>(0xE700);
    both.color_dcc = true, both.layout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    REQUIRE(ensure_dcc_shadow(both));
    g_dw = {};
    g_dw.color_dcc_samples.push_back({&both, 0});
    g_dw.dcc_storage_binds.push_back({&both, true, false});
    dispatch_build_calls = 0, grid_patch_want = false, grid_patch_at = 123, last_build_grid_patch_want = false, last_build_grid_patch_at = 0;
    dispatch_enter_dcc_shadows(cmd, rs, dp, true);
    CHECK((!both.color_dcc && (both.usage & VK_IMAGE_USAGE_STORAGE_BIT) != 0 && dispatch_build_calls == 1));
    CHECK((last_build_grid_patch_want && last_build_grid_patch_at == UINT64_MAX && !grid_patch_want));
}
