"""upload_unswizzle_gpu leaves sparse textures to the CPU path, and tells the draw state its compute bindings are gone right after its bind.

gpu/vk/vk_texture.cpp's upload_unswizzle_gpu unswizzles a texture with a compute shader that stores into a storage view of
its image. A sparse image has no memory in a block until sparse_flush binds it, and a store into an unbound block is
dropped: those textures must go through the CPU path, which binds their blocks. The function also binds unsw_pipe and pushes
its descriptors on the upload command buffer, so the draw state is told its compute bindings are gone right after the bind
(descriptors_disturbed, defensive: the descriptor cache forgets whatever was pushed there), not only at the end.
This cuts the function out of the source with tests/tools/cuts.py and compiles it against stand-ins that record what it does:
a sparse texture is refused before any command buffer is touched, a non-sparse one reaches the bind with the descriptors
marked disturbed right after it and before its first view attempt, and a refused view leaves that invalidation behind
before the early return.

python -I -B tests/py/test_unswizzle_gpu_guards.py [--source <checkout>] [--cxx <compiler>]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import shutil
import unittest
import tempfile

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from tests.py.support import block   # noqa: E402


HARNESS = r"""
#include <cassert>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <algorithm>
#include <atomic>
#include <bit>
#include <utility>
#include <vector>
#include <unordered_map>

// ---- Vulkan stand-ins (the function records commands; nothing is executed) ----
#define VK_NULL_HANDLE 0u
typedef uint32_t VkResult;
typedef uint32_t VkFormat;
typedef uint32_t VkImageType;
typedef uint32_t VkImageUsageFlags;
typedef uint32_t VkImageAspectFlags;
typedef uint32_t VkShaderStageFlags;
typedef uint32_t VkPipelineBindPoint;
typedef uint32_t VkDescriptorType;
typedef uint32_t VkStructureType;
typedef uint64_t VkDeviceSize;
typedef uint64_t VkDeviceAddress;
typedef void* VkCommandBuffer;
typedef void* VkPipeline;
typedef void* VkPipelineLayout;
typedef void* VkImageView;
typedef void* VkBuffer;
typedef void* VkImage;
typedef uint32_t VkImageLayout;
typedef void* VkDevice;
typedef void* VkPhysicalDevice;
typedef uint32_t VkImageViewType;
typedef struct { uint32_t r, g, b, a; } VkComponentMapping;
typedef struct { VkBuffer buffer; VkDeviceSize offset, range; } VkDescriptorBufferInfo;
typedef struct { VkImage image; VkImageView view; VkImageLayout layout; } VkDescriptorImageInfo;
struct VkWriteDescriptorSet {
    VkStructureType sType = 0;
    void* dstSet = nullptr;
    uint32_t dstBinding = 0, dstArrayElement = 0;
    VkDescriptorType descriptorType = 0;
    uint32_t descriptorCount = 0;
    const VkDescriptorImageInfo* pImageInfo = nullptr;
    const VkDescriptorBufferInfo* pBufferInfo = nullptr;
    const VkDeviceAddress* pTexelBufferView = nullptr;
};
typedef struct { uint32_t minStorageBufferOffsetAlignment; uint64_t maxStorageBufferRange; uint32_t maxComputeWorkGroupCount[3]; } VkLimits;
typedef struct { VkLimits limits; } VkPhysicalDeviceProperties;
#define VK_IMAGE_TYPE_2D 1u
#define VK_IMAGE_USAGE_STORAGE_BIT 1u
#define VK_PIPELINE_BIND_POINT_COMPUTE 1u
#define VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET 1u
#define VK_DESCRIPTOR_TYPE_STORAGE_BUFFER 1u
#define VK_DESCRIPTOR_TYPE_STORAGE_IMAGE 2u
#define VK_SHADER_STAGE_COMPUTE_BIT 1u
#define VK_IMAGE_LAYOUT_GENERAL 1u
#define VK_IMAGE_VIEW_TYPE_2D_ARRAY 1u
#define VK_IMAGE_ASPECT_COLOR_BIT 1u
#define VK_ERROR_FORMAT_NOT_SUPPORTED 1u
#define VK_FORMAT_R8_UINT 1u
#define VK_FORMAT_R16_UINT 2u
#define VK_FORMAT_R32_UINT 3u
#define VK_FORMAT_R32G32_UINT 4u
#define VK_FORMAT_R32G32B32A32_UINT 5u
#define VK_FORMAT_R8G8B8A8_UINT 6u
// (the function's calls, recorded: the counts, and the order of bind, invalidation and view attempt)
static int g_bind_calls = 0, g_disturbed_calls = 0, g_cmd_calls = 0;
static std::vector<int> g_events;   // (1 bind, 2 invalidation, 3 view attempt)
static VkCommandBuffer g_cmd = (VkCommandBuffer)0x1;
void vkCmdBindPipeline(VkCommandBuffer c, VkPipelineBindPoint b, VkPipeline p) { (void)c; (void)b; (void)p; g_bind_calls++; g_events.push_back(1); }
void vkCmdPushDescriptorSetKHR(VkCommandBuffer c, VkPipelineBindPoint b, VkPipelineLayout l, uint32_t s, uint32_t n, const VkWriteDescriptorSet* w) { (void)c; (void)b; (void)l; (void)s; (void)n; (void)w; }
void vkCmdPushConstants(VkCommandBuffer c, VkPipelineLayout l, VkShaderStageFlags s, uint32_t o, uint32_t sz, const void* p) { (void)c; (void)l; (void)s; (void)o; (void)sz; (void)p; }
void vkCmdDispatch(VkCommandBuffer c, uint32_t x, uint32_t y, uint32_t z) { (void)c; (void)x; (void)y; (void)z; }
void vkDestroyImageView(VkDevice d, VkImageView v, const void* a) { (void)d; (void)v; (void)a; }
void descriptors_disturbed() { g_disturbed_calls++; g_events.push_back(2); }
VkCommandBuffer upload_cmd() { g_cmd_calls++; return g_cmd; }
void full_barrier(VkCommandBuffer c, const char* why = "barrier (other)") { (void)c; (void)why; }
void checkpoint_mark(VkCommandBuffer c, uint64_t g, char k) { (void)c; (void)g; (void)k; }
void logf(const char* f, ...) { (void)f; }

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
static inline int nvn_tex_is_linear(const nvn_texdesc* d) { return (d->flags & 0x50) != 0; }
static bool is_bc(VkFormat f) { return f >= 100 && f <= 107; }
static bool is_astc(VkFormat f) { return f >= 108 && f <= 127; }
static bool is_depth_format(VkFormat f) { return f >= 200 && f <= 205; }
struct VkFormatInfo { VkFormat format; };
static VkFormatInfo vk_format(int n) { (void)n; VkFormatInfo fi; fi.format = 0; return fi; }
static VkFormat widened(VkFormat f, int* from_bpb) { *from_bpb = 0; return f; }

// ---- the device and its limits (vk_internal.h's Device, as the function reads it) ----
struct Device {
    VkPhysicalDevice physical = VK_NULL_HANDLE;
    VkPhysicalDeviceProperties props{};
};
static Device dev;

// ---- the texture (vk_texture.h's, the fields the function touches) ----
struct Texture {
    VkImage image = VK_NULL_HANDLE;
    VkFormat format = VK_FORMAT_R8G8B8A8_UINT;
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
    g.w = tex.width; g.h = tex.height; g.d = 1;
    g.tw = (g.w + tex.block_w - 1) / tex.block_w;
    g.th = (g.h + tex.block_h - 1) / tex.block_h;
    g.td = 1;
    g.tile_h = 0; g.tile_d = 0;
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

// ---- the unswizzle's state (vk_texture.cpp's) ----
struct UnswizzlePush {
    uint32_t origin[3], band_rows;
    int32_t destination[3];
    uint32_t bytes_per_block_log2, layer_stride, block_size, x_shift, block_height, block_height_mask, native_tiling;
};
static bool unswizzle_ready() { return true; }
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
template<class Dispatch>
void unswizzle_windows(const LevelGeo& g, uint64_t stride, uint32_t layers, int bpb, const Ranges* dirty, Dispatch dispatch) {
    (void)stride; (void)bpb; (void)dirty;
    dispatch(0, g.th, 0, layers);
}


// ---- the guest memory and its views (vk_texture.cpp's) ----
static bool memory_guest_imported(uint64_t a, uint64_t b) { (void)a; (void)b; return true; }
struct BufferRef {
    VkBuffer buffer = VK_NULL_HANDLE;
    uint64_t offset = 0, size = 0;
    explicit operator bool() const { return buffer != VK_NULL_HANDLE; }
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
    (void)tex; (void)type; (void)f; (void)aspect; (void)level0; (void)nlevels; (void)layer0; (void)nlayers; (void)cm; (void)usage;
    g_events.push_back(3);
    if (result) *result = 0;
    return (VkImageView)0x1;
}
template<class Make>
static VkImageView cached_image_view(Texture* tex, uint64_t key, Make&& make) {
    if (auto it = tex->views.find(key); it != tex->views.end()) return it->second;
    if (tex->view_failed_frame == frame_no) return VK_NULL_HANDLE;
    VkResult result = 0;
    const VkImageView view = make(&result);
    if (!view && result == VK_ERROR_FORMAT_NOT_SUPPORTED) {
        tex->view_failed_frame = frame_no;
        return VK_NULL_HANDLE;
    }
    auto [it, inserted] = tex->views.emplace(key, view);
    (void)inserted;
    return view;
}

// ---- the function under test (cut out of gpu/vk/vk_texture.cpp) ----
@FUNC@

int main() {
    // (the device limits the function checks against; sane values so the non-sparse texture gets past them to the bind)
    dev.props.limits.minStorageBufferOffsetAlignment = 16;
    dev.props.limits.maxStorageBufferRange = 1ull << 40;
    dev.props.limits.maxComputeWorkGroupCount[0] = 1024;
    dev.props.limits.maxComputeWorkGroupCount[1] = 1024;
    dev.props.limits.maxComputeWorkGroupCount[2] = 64;
    // (a sparse texture is refused before any command buffer is touched: the CPU path binds its blocks)
    {
        Texture tex{};
        tex.sparse = true;
        tex.usage = VK_IMAGE_USAGE_STORAGE_BIT;
        tex.bpb = 4;
        tex.width = 64; tex.height = 64; tex.layers = 1; tex.levels = 1;
        tex.d.width = 64; tex.d.height = 64;
        tex.L.layer_size = 1024;
        const int before = g_cmd_calls;
        assert(!upload_unswizzle_gpu(tex, 16u << 20, nullptr, nullptr));
        assert(g_cmd_calls == before);
    }
    // (a non-sparse texture reaches the bind: the guard lets it through, and the descriptors are marked disturbed right after it)
    {
        Texture tex{};
        tex.sparse = false;
        tex.usage = VK_IMAGE_USAGE_STORAGE_BIT;
        tex.bpb = 4;
        tex.width = 64; tex.height = 64; tex.layers = 1; tex.levels = 1;
        tex.d.width = 64; tex.d.height = 64;
        tex.L.layer_size = 1024;
        const int bind_before = g_bind_calls;
        const int disturbed_before = g_disturbed_calls;
        const bool ok = upload_unswizzle_gpu(tex, 16u << 20, nullptr, nullptr);
        (void)ok;
        assert(g_bind_calls == bind_before + 1);
        assert(g_disturbed_calls == disturbed_before + 1);
        // (the invalidation is right after the bind, before the first view attempt)
        const size_t ev0 = g_events.size() - 3;
        assert(g_events[ev0] == 1 && g_events[ev0 + 1] == 2 && g_events[ev0 + 2] == 3);
    }
    // (a refused view: the upload is refused, but the invalidation is already behind it, before the early return)
    {
        Texture tex{};
        tex.sparse = false;
        tex.usage = VK_IMAGE_USAGE_STORAGE_BIT;
        tex.bpb = 4;
        tex.width = 64; tex.height = 64; tex.layers = 1; tex.levels = 1;
        tex.d.width = 64; tex.d.height = 64;
        tex.L.layer_size = 1024;
        tex.view_failed_frame = frame_no;   // (cached_image_view refuses without calling make_view)
        const size_t ev0 = g_events.size();
        const bool ok = upload_unswizzle_gpu(tex, 16u << 20, nullptr, nullptr);
        assert(!ok);
        assert(g_events.size() == ev0 + 2);   // (the bind and the invalidation, and no view attempt)
        assert(g_events[ev0] == 1 && g_events[ev0 + 1] == 2);
    }
    printf("PASS\n");
    return 0;
}
"""


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=ROOT)
    parser.add_argument("--cxx", default="c++")
    args = parser.parse_args(argv)
    source = (args.source / 'gpu/vk/vk_texture.cpp').read_text(encoding='utf-8')
    func = block(source, 'bool upload_unswizzle_gpu(')
    text = HARNESS.replace('@FUNC@', func)
    with tempfile.TemporaryDirectory() as folder:
        cpp = Path(folder) / 'unswizzle.cpp'
        exe = Path(folder) / 'unswizzle.exe'
        cpp.write_text(text)
        subprocess.run([args.cxx, '-std=c++20', '-O2', '-Wall', '-Wextra', '-Werror', cpp, '-o', exe], check=True)
        subprocess.run([exe], check=True)
    print("PASS")
    return 0


class UnswizzleGpuGuards(unittest.TestCase):
    def test_upload_unswizzle_gpu_sparse_guards(self):
        cxx = os.environ.get("CXX", "")
        cxx = cxx if "clang" in os.path.basename(cxx) else shutil.which("clang++")
        self.assertTrue(cxx, "needs clang++ on PATH (or $CXX)")
        self.assertEqual(main(["--cxx", cxx]), 0)


if __name__ == '__main__':
    sys.exit(main())
