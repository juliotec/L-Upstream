// The CPU upload's sparse slice (vk_texture.cpp upload_inner, cut): a run that zeroes a block already bound must still
// record its copy, a row whose only non-zero byte is past the last whole word must queue its block, and a bind that fails
// must make the upload return false (the retry re-queues it, not record it half-bound). The slice is cut out of the source
// (cuts.toml upload_sparse_slice) and compiled against stand-ins that record what it does: the blocks it queues, and
// whether it records a copy.
#include "self_run.h"
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "std_all.h"
#include <array>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <vector>

typedef struct VmaAllocation_T* VmaAllocation;

namespace fixture {
void require(bool ok, const char* why) {
    if (!ok) {
        fprintf(stderr, "FAIL: %s\n", why);
        std::exit(1);
    }
}
// ---- the texture (vk_texture.h's, the fields the slice touches) ----
struct Texture {
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    uint32_t width = 64, height = 64, levels = 1, layers = 1;
    int block_w = 1, block_h = 1;
    bool sparse = true;
    bool astc = false;
    std::vector<std::vector<uint8_t>> tiles;
    std::vector<uint8_t> tail_bound;
    VkSparseImageMemoryRequirements sparse_req{};
};
// ---- the level geometry and the staging (vk_texture.cpp's) ----
struct LevelGeo {
    uint32_t w = 64, h = 64, d = 1;
    uint32_t tw = 64;
};
struct Staging {
    VkBuffer buffer = VK_NULL_HANDLE;
    uint64_t offset = 0;
    uint8_t* data = nullptr;
    VmaAllocation allocation = nullptr;
};
// (a real granularity and mip tail lod so the cut's divisions are well-defined: level 0 stays on the tiled path)
void set_sparse_req(Texture& tex) {
    tex.sparse_req.formatProperties.imageGranularity = {8, 8, 1};
    tex.sparse_req.imageMipTailFirstLod = 1;
}
// ---- the slice's calls, recorded ----
static std::vector<std::array<uint32_t, 6>> g_queue;   // (level, layer, x, y, w, h)
static bool g_queue_fail = false;
bool texture_resident_queue(Texture* tex, uint32_t level, uint32_t layer, uint32_t x, uint32_t y, uint32_t w, uint32_t h) {
    (void)tex;
    g_queue.push_back({level, layer, x, y, w, h});
    return !g_queue_fail;
}
static int g_flushes = 0;
void flush_mapped_range(VmaAllocation allocation, uint64_t offset, uint64_t size) {
    (void)allocation; (void)offset; (void)size;
    g_flushes++;
}
std::mutex sparse_mu;   // (the slice's lock_guard holds it)

// ---- the slice under test (cut out of gpu/vk/vk_texture.cpp), in a loop because it contains a continue; ----
bool upload_sparse_run(Texture& tex, const LevelGeo& g, uint32_t level, uint32_t layer, uint32_t y0, uint32_t th,
                       uint32_t px_h, uint64_t out_bytes, int out_bpb, VkImageAspectFlags aspect, uint8_t* out,
                       const Staging& st, std::vector<VkBufferImageCopy>& copies, bool& sparse_fail) {
    for (int _run = 0; _run < 1; _run++) {
        [[maybe_unused]] const bool d24s8_as_d32 = false;
        [[maybe_unused]] const uint64_t s_off = 0, s_bytes = 0;
#include "cut/upload_sparse_slice.inc"
        copies.push_back(c);
    }
    return !sparse_fail;
}

static int run_case_body(const char* name) {
    g_queue.clear();
    g_queue_fail = false;
    g_flushes = 0;
    if (std::string(name) == "zero_bound_block_copies") {
        // (a run that zeroes a block already bound must still record its copy: the old texels stay visible otherwise)
        Texture tex;
        set_sparse_req(tex);
        tex.tiles = std::vector<std::vector<uint8_t>>(1, std::vector<uint8_t>(1, 1));   // (the block is bound)
        LevelGeo g;
        Staging st;
        std::vector<uint8_t> out(64, 0);   // (a zero row: the per-block hit is all zero)
        st.data = out.data();
        std::vector<VkBufferImageCopy> copies;
        bool sparse_fail = false;
        const bool ok = upload_sparse_run(tex, g, 0, 0, 0, 1, 64, 64, 1, VK_IMAGE_ASPECT_COLOR_BIT, out.data(), st, copies, sparse_fail);
        require(ok, "the zero run into a bound block uploads");
        require(copies.size() == 1, "the copy is recorded (the old texels must not stay visible)");
        require(g_queue.size() == 1, "the bound block is re-queued");
        return 0;
    }
    if (std::string(name) == "trailing_byte_queues") {
        // (an R8 row of 1025 texels whose only non-zero byte is in the trailing word must queue that block)
        Texture tex;
        set_sparse_req(tex);
        tex.tiles = std::vector<std::vector<uint8_t>>(1, std::vector<uint8_t>(1, 0));   // (the block is unbound)
        LevelGeo g;
        g.tw = 1025;
        Staging st;
        std::vector<uint8_t> out(1025, 0);
        out[1024] = 1;   // (the only non-zero byte: past the last whole 8-byte word)
        st.data = out.data();
        std::vector<VkBufferImageCopy> copies;
        bool sparse_fail = false;
        const bool ok = upload_sparse_run(tex, g, 0, 0, 0, 1, 1025, 1025, 1, VK_IMAGE_ASPECT_COLOR_BIT, out.data(), st, copies, sparse_fail);
        require(ok, "the trailing-byte row uploads");
        require(g_queue.size() == 1, "the block is queued (its only non-zero byte is in the trailing word)");
        require(copies.size() == 1, "the copy is recorded");
        return 0;
    }
    if (std::string(name) == "bind_failure_returns_false") {
        // (a bind that fails must make the upload return false: the retry re-queues it, not record it half-bound)
        Texture tex;
        set_sparse_req(tex);
        tex.tiles = std::vector<std::vector<uint8_t>>(1, std::vector<uint8_t>(1, 1));
        LevelGeo g;
        Staging st;
        std::vector<uint8_t> out(64, 1);
        st.data = out.data();
        std::vector<VkBufferImageCopy> copies;
        bool sparse_fail = false;
        g_queue_fail = true;
        const bool ok = upload_sparse_run(tex, g, 0, 0, 0, 1, 64, 64, 1, VK_IMAGE_ASPECT_COLOR_BIT, out.data(), st, copies, sparse_fail);
        require(!ok, "the failed bind makes the upload return false");
        require(sparse_fail, "the failure is accumulated");
        return 0;
    }
    fprintf(stderr, "unknown case: %s\n", name);
    return 2;
}
}   // namespace fixture

static int run_case(const char* c) {
    std::string s(c);
    const size_t colon = s.find(':');
    const std::string route = colon == std::string::npos ? s : s.substr(0, colon);
    const std::string name = colon == std::string::npos ? "" : s.substr(colon + 1);
    if (route != "upload") return 2;
    return fixture::run_case_body(name.c_str());
}

TEST_CASE("the CPU upload's sparse slice: the zero bound block, the trailing byte, the failed bind") {
    const char* cases[] = {"upload:zero_bound_block_copies", "upload:trailing_byte_queues", "upload:bind_failure_returns_false"};
    for (const char* c : cases) {
        CAPTURE(c);
        CHECK(run_self(c).status == 0);
    }
}
LS_SELF_MAIN(run_case)
