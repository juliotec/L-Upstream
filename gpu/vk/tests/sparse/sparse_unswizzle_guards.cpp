// upload_unswizzle_gpu leaves sparse textures to the CPU path, and tells the draw state its compute bindings are gone right
// after its bind (vk_texture.cpp). A sparse image has no memory in a block until sparse_flush binds it, and a store into an
// unbound block is dropped: those textures must go through the CPU path, which binds their blocks. The function binds unsw_pipe
// and pushes its descriptors on the upload command buffer, so the draw state is told its compute bindings are gone right after
// the bind (descriptors_disturbed, defensive: the descriptor cache forgets whatever was pushed there), not only at the end.
// The function is cut out of the source (cuts.toml unswizzle_gpu) and compiled against stand-ins that record what it does: a
// sparse texture is refused before any command buffer is touched, a non-sparse one reaches the bind with the descriptors marked
// disturbed right after it and before its first view attempt, and a refused view leaves that invalidation behind before the
// early return.
#include "self_run.h"
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "std_all.h"
#include <atomic>
#include <bit>
#include <utility>
#include <vector>

namespace fixture {
void require(bool ok, const char* why) {
    if (!ok) {
        fprintf(stderr, "FAIL: %s\n", why);
        std::exit(1);
    }
}

// ---- the function's calls, recorded: the counts, and the order of bind, invalidation and view attempt ----
static int g_bind_calls = 0, g_disturbed_calls = 0, g_cmd_calls = 0;
static std::vector<int> g_events;   // (1 bind, 2 invalidation, 3 view attempt)
static VkCommandBuffer g_cmd = (VkCommandBuffer)0x1;
void vkCmdBindPipeline(VkCommandBuffer c, VkPipelineBindPoint b, VkPipeline p) {
    (void)c; (void)b; (void)p;
    g_bind_calls++;
    g_events.push_back(1);
}
void vkCmdPushDescriptorSetKHR(VkCommandBuffer c, VkPipelineBindPoint b, VkPipelineLayout l, uint32_t s, uint32_t n,
                               const VkWriteDescriptorSet* w) {
    (void)c; (void)b; (void)l; (void)s; (void)n; (void)w;
}
void vkCmdPushConstants(VkCommandBuffer c, VkPipelineLayout l, VkShaderStageFlags s, uint32_t o, uint32_t sz, const void* p) {
    (void)c; (void)l; (void)s; (void)o; (void)sz; (void)p;
}
void vkCmdDispatch(VkCommandBuffer c, uint32_t x, uint32_t y, uint32_t z) {
    (void)c; (void)x; (void)y; (void)z;
}
void descriptors_disturbed() {
    g_disturbed_calls++;
    g_events.push_back(2);
}
VkCommandBuffer upload_cmd() {
    g_cmd_calls++;
    return g_cmd;
}
void full_barrier(VkCommandBuffer c, const char* why = "barrier (other)") {
    (void)c; (void)why;
}
void checkpoint_mark(VkCommandBuffer c, uint64_t g, char k) {
    (void)c; (void)g; (void)k;
}
void logf(const char* f, ...) {
    (void)f;
}

// ---- the game's texture descriptor and layout (rx_nvn.h's, as the function reads them) ----
typedef struct {
    int target, format, flags, samples;
    uint32_t width, height, depth, levels, stride;
    signed int pkg_block_h : 8;
    unsigned int swizzle_r : 3, swizzle_g : 3, swizzle_b : 3, swizzle_a : 3, swizzle_pad : 12;
} nvn_texdesc;
typedef struct {
    uint64_t size, layer_size;
    uint32_t align, layers, bpb;
    unsigned tileH, tileD;
} nvn_texlayout;
static inline int nvn_tex_is_linear(const nvn_texdesc* d) {
    return (d->flags & 0x50) != 0;
}
static bool is_bc(VkFormat f) {
    return f >= 100 && f <= 107;
}
static bool is_astc(VkFormat f) {
    return f >= 108 && f <= 127;
}
static bool is_depth_format(VkFormat f) {
    return f >= 200 && f <= 205;
}
struct VkFormatInfo {
    VkFormat format;
};
static VkFormatInfo vk_format(int n) {
    (void)n;
    VkFormatInfo fi;
    fi.format = VK_FORMAT_UNDEFINED;
    return fi;
}
static VkFormat widened(VkFormat f, int* from_bpb) {
    *from_bpb = 0;
    return f;
}

// ---- the device and its limits (vk_internal.h's Device, as the function reads it) ----
struct Device {
    VkPhysicalDevice physical = VK_NULL_HANDLE;
    VkPhysicalDeviceProperties props{};
};
static Device dev;

// ---- the texture (vk_texture.h's, the fields the function touches) ----
struct Texture {
    VkImage image = VK_NULL_HANDLE;
    VkFormat format = VK_FORMAT_UNDEFINED;
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkImageUsageFlags usage = 0;
    uint32_t width = 1, height = 1, depth = 1, levels = 1, layers = 1;
    bool sparse = false;
    bool astc = false;
    bool bc = false;
    int block_w = 1, block_h = 1, bpb = 0;
    uint64_t gpu = 0;
    nvn_texdesc d{};
    nvn_texlayout L{};
    int nvn_format = 0;
    std::unordered_map<uint64_t, VkImageView> views;
    uint64_t view_failed_frame = 0;
};

// ---- the level geometry and the byte ranges (vk_texture.cpp's) ----
struct LevelGeo {
    uint64_t offset;
    uint32_t w, h, d;
    uint32_t tw, th, td;
    unsigned tile_h, tile_d;
    uint64_t swizzled;
};
static LevelGeo level_geo(const Texture& tex, uint32_t level) {
    (void)level;
    LevelGeo g{};
    g.offset = 0;
    g.w = tex.width;
    g.h = tex.height;
    g.d = 1;
    g.tw = (g.w + tex.block_w - 1) / tex.block_w;
    g.th = (g.h + tex.block_h - 1) / tex.block_h;
    g.td = 1;
    g.tile_h = 0;
    g.tile_d = 0;
    g.swizzled = (uint64_t)g.tw * g.th * (uint64_t)tex.bpb * (uint64_t)tex.layers;
    return g;
}
using Ranges = std::vector<std::pair<uint64_t, uint64_t>>;
static bool overlaps(const Ranges* dirty, uint64_t a, uint64_t b) {
    if (!dirty) return true;
    for (const auto& r : *dirty)
        if (r.first < b && a < r.second) return true;
    return false;
}

// ---- the unswizzle's shape test (vk_texture.cpp's, the function's guard) ----
bool unswizzle_shape(VkImageType type, bool astc, VkFormat image, VkFormat source, bool linear, uint64_t total, int bw, int bh,
                     int bpb, VkFormat* vf) {
    if (type != VK_IMAGE_TYPE_2D || astc || is_bc(image) || is_astc(image) || is_depth_format(image) || linear) return false;
    if (total < (8u << 20) || bw != 1 || bh != 1) return false;
    int widen_from = 0;
    widened(source, &widen_from);
    if (widen_from) return false;
    switch (bpb) {
    case 1:
        *vf = VK_FORMAT_R8_UINT;
        break;
    case 2:
        *vf = VK_FORMAT_R16_UINT;
        break;
    case 4:
        *vf = VK_FORMAT_R32_UINT;
        break;
    case 8:
        *vf = VK_FORMAT_R32G32_UINT;
        break;
    case 16:
        *vf = VK_FORMAT_R32G32B32A32_UINT;
        break;
    default:
        return false;
    }
    return true;
}

// ---- the unswizzle's state (vk_texture.cpp's) ----
struct UnswizzlePush {
    uint32_t origin[3], band_rows;
    int32_t destination[3];
    uint32_t bytes_per_block_log2, layer_stride, block_size, x_shift, block_height, block_height_mask, native_tiling;
};
static bool unswizzle_ready() {
    return true;
}
static VkPipeline unsw_pipe = VK_NULL_HANDLE;
static VkPipelineLayout unsw_layout = VK_NULL_HANDLE;
int64_t st_bytes = 0;
static uint64_t frame_no = 1;
static uint64_t mix(uint64_t h, uint64_t v) {
    h ^= v + 0x9e3779b97f4a7c15ull + (h << 6) + (h >> 2);
    return h * 0xff51afd7ed558ccdull;
}
void unswizzle_window(UnswizzlePush& pc, uint32_t first, uint32_t rows, uint32_t layer) {
    (void)pc; (void)first; (void)rows; (void)layer;
}
template <class Dispatch>
void unswizzle_windows(const LevelGeo& g, uint64_t stride, uint32_t layers, int bpb, const Ranges* dirty, Dispatch dispatch) {
    (void)stride; (void)bpb; (void)dirty;
    dispatch(0, g.th, 0, layers);
}

// ---- the guest memory and its views (vk_texture.cpp's) ----
static bool memory_guest_imported(uint64_t a, uint64_t b) {
    (void)a; (void)b;
    return true;
}
struct BufferRef {
    VkBuffer buffer = VK_NULL_HANDLE;
    uint64_t offset = 0, size = 0;
    explicit operator bool() const {
        return buffer != VK_NULL_HANDLE;
    }
};
static BufferRef gpu_buffer(uint64_t gpu, uint64_t size) {
    (void)gpu;
    BufferRef r;
    r.buffer = (VkBuffer)0x1;
    r.offset = 0;
    r.size = size;
    return r;
}
static VkImageView make_view(Texture* tex, VkImageViewType type, VkFormat f, VkImageAspectFlags aspect, uint32_t level0,
                             uint32_t nlevels, uint32_t layer0, uint32_t nlayers, const VkComponentMapping& cm,
                             VkImageUsageFlags usage, VkResult* result = nullptr) {
    (void)tex; (void)type; (void)f; (void)aspect; (void)level0; (void)nlevels; (void)layer0; (void)nlayers; (void)cm;
    (void)usage;
    g_events.push_back(3);
    if (result) *result = VK_SUCCESS;
    return (VkImageView)0x1;
}
template <class Make>
static VkImageView cached_image_view(Texture* tex, uint64_t key, Make&& make) {
    if (auto it = tex->views.find(key); it != tex->views.end()) return it->second;
    if (tex->view_failed_frame == frame_no) return VK_NULL_HANDLE;
    VkResult result = VK_SUCCESS;
    const VkImageView view = make(&result);
    if (!view && result == VK_ERROR_FORMAT_NOT_SUPPORTED) {
        tex->view_failed_frame = frame_no;
        return VK_NULL_HANDLE;
    }
    auto [it, inserted] = tex->views.emplace(key, view);
    (void)inserted;
    return view;
}

// ---- the SegXfer's spans and arena (vk_internal.h's, as the function reads them) ----
struct SpanPiece {
    VkBuffer buffer = VK_NULL_HANDLE;
    uint64_t offset = 0, size = 0;
    VkDeviceAddress address = 0;
    uint64_t guest = 0;
};
struct SpanRef {
    static constexpr uint32_t kInline = 4;
    uint64_t guest = 0, size = 0;
    uint32_t count = 0;
    SpanPiece inline_piece[kInline];
    std::vector<SpanPiece> more;
    explicit operator bool() const {
        return count != 0;
    }
    const SpanPiece& at(uint32_t i) const {
        return i < kInline ? inline_piece[i] : more[i - kInline];
    }
    void push(const SpanPiece& p) {
        if (count < kInline) inline_piece[count] = p;
        else more.push_back(p);
        count++;
    }
    void clear() {
        count = 0, more.clear();
    }
};
static bool gpu_span_any() {
    return false;
}
static SpanRef gpu_span(uint64_t gpu, uint64_t size) {
    (void)gpu; (void)size;
    SpanRef r;
    return r;
}
struct SegArenaRef {
    VkBuffer buffer = VK_NULL_HANDLE;
    uint64_t offset = 0, size = 0;
    VkDeviceAddress address = 0;
    explicit operator bool() const {
        return buffer != VK_NULL_HANDLE;
    }
};
static SegArenaRef seg_arena_take(uint64_t n, uint64_t align) {
    (void)align;
    SegArenaRef r;
    r.buffer = (VkBuffer)0x2;   // (the arena takes the whole source: the gather has somewhere to land it)
    r.offset = 0;
    r.size = n;
    return r;
}
void seg_gather(VkCommandBuffer cmd, const SpanRef& src, const SegArenaRef& dst, uint64_t at) {
    (void)cmd; (void)src; (void)dst; (void)at;
}
void seg_xfer_refused(const char* what, uint64_t gpu, uint64_t size, const char* why) {
    (void)what; (void)gpu; (void)size; (void)why;
}

// ---- the function under test (cut out of gpu/vk/vk_texture.cpp) ----
#include "cut/unswizzle_gpu.inc"

static Texture make_tex(bool sparse) {
    Texture tex{};
    tex.sparse = sparse;
    tex.usage = VK_IMAGE_USAGE_STORAGE_BIT;
    tex.bpb = 4;
    tex.width = 64;
    tex.height = 64;
    tex.layers = 1;
    tex.levels = 1;
    tex.d.width = 64;
    tex.d.height = 64;
    tex.L.layer_size = 1024;
    return tex;
}

bool run(const char* name) {
    // (the device limits the function checks against; sane values so the non-sparse texture gets past them to the bind)
    dev.props.limits.minStorageBufferOffsetAlignment = 16;
    dev.props.limits.maxStorageBufferRange = 0x80000000u;   // (uint32_t in the header: 2 GB, past any level range)
    dev.props.limits.maxComputeWorkGroupCount[0] = 1024;
    dev.props.limits.maxComputeWorkGroupCount[1] = 1024;
    dev.props.limits.maxComputeWorkGroupCount[2] = 64;
    if (std::string(name) == "sparse_refused_before_cmd") {
        // (a sparse texture is refused before any command buffer is touched: the CPU path binds its blocks)
        Texture tex = make_tex(true);
        const int before = g_cmd_calls;
        require(!upload_unswizzle_gpu(tex, 16u << 20, nullptr, nullptr), "the sparse texture must go the CPU's way");
        require(g_cmd_calls == before, "no command buffer is touched for a sparse texture");
        return true;
    }
    if (std::string(name) == "bind_then_disturbed_then_view") {
        // (a non-sparse texture reaches the bind: the guard lets it through, and the descriptors are marked disturbed right
        // after it, before the first view attempt)
        Texture tex = make_tex(false);
        const int bind_before = g_bind_calls;
        const int disturbed_before = g_disturbed_calls;
        const bool ok = upload_unswizzle_gpu(tex, 16u << 20, nullptr, nullptr);
        require(ok, "the non-sparse texture unswizzles on the GPU");
        require(g_bind_calls == bind_before + 1, "the pipeline is bound");
        require(g_disturbed_calls == disturbed_before + 1, "the descriptors are marked disturbed");
        // (the invalidation is right after the bind, before the first view attempt)
        const size_t ev0 = g_events.size() - 3;
        require(g_events[ev0] == 1 && g_events[ev0 + 1] == 2 && g_events[ev0 + 2] == 3,
                "bind, then the invalidation, then the view attempt");
        return true;
    }
    if (std::string(name) == "refused_view_leaves_invalidation") {
        // (a refused view: the upload is refused, but the invalidation is already behind it, before the early return)
        Texture tex = make_tex(false);
        tex.view_failed_frame = frame_no;   // (cached_image_view refuses without calling make_view)
        const size_t ev0 = g_events.size();
        const bool ok = upload_unswizzle_gpu(tex, 16u << 20, nullptr, nullptr);
        require(!ok, "the refused view refuses the upload");
        require(g_events.size() == ev0 + 2, "the bind and the invalidation, and no view attempt");
        require(g_events[ev0] == 1 && g_events[ev0 + 1] == 2, "bind, then the invalidation");
        return true;
    }
    fprintf(stderr, "unknown case: %s\n", name);
    return false;
}
}   // namespace fixture

static int run_case(const char* c) {
    std::string s(c);
    const size_t colon = s.find(':');
    const std::string route = colon == std::string::npos ? s : s.substr(0, colon);
    const std::string name = colon == std::string::npos ? "" : s.substr(colon + 1);
    if (route != "guards") return 2;
    return fixture::run(name.c_str()) ? 0 : 1;
}

TEST_CASE("upload_unswizzle_gpu's sparse and descriptor guards") {
    const char* cases[] = {"guards:sparse_refused_before_cmd", "guards:bind_then_disturbed_then_view",
                          "guards:refused_view_leaves_invalidation"};
    for (const char* c : cases) {
        CAPTURE(c);
        CHECK(run_self(c).status == 0);
    }
}
LS_SELF_MAIN(run_case)
