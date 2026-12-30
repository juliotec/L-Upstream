// vk_draw.cpp box_reads_true and model_bounds, cut: the bounds of a draw's vertices hold every vertex the GPU can draw, and are
// read again, or not known, once the memory they came from can have changed.
#include "check.h"
#include "gpu/render/rx_nvn.h"
#include "gpu/vk/draw_box.h"
#include "gpu/vk/draw_key.h"
#include "std_all.h"

namespace {
struct NvnState {   // (the fields of vk_state.h's NvnState that model_bounds reads)
    uint32_t vattr[16]{};
    int nvattr = 0;
    nvn_vs_st vstream[16]{};
    NVNbufferRange vbuf[16]{};
    bool restart = false;
    uint32_t restart_index = 0;
};
#include "cut/hm_draw_args.inc"
;
constexpr uint64_t kVertices = 0x10000, kIndices = 0x20000;
std::vector<uint8_t> memory(0x30000);
uint64_t generation = 1, written_at = 0, gpu_done = 10, gpu_write = 0;   // (the CPU's last write, the GPU's progress and its last write)
bool mirrored = true, update_pending = false;
int reads = 0;
struct Host { uint64_t gpu_guest(uint64_t at) const { return at; } } the_host;
const Host* host = &the_host;
bool memory_written_since(uint64_t, uint64_t, uint64_t gen) { return written_at > gen; }
uint64_t memory_generation() { return generation; }
bool memory_gpu_wrote_after(uint64_t at, uint64_t, uint64_t value) { return at == kVertices && gpu_write > value; }   // (the vertices alone)
uint64_t memory_gpu_done() { return gpu_done; }
bool memory_mirrored(uint64_t, uint64_t) { return mirrored; }
bool ahead_updated(uint64_t, uint64_t) { return update_pending; }
bool memory_read_as_submitted(uint64_t at, void* to, uint64_t n) {
    std::memcpy(to, memory.data() + at, n), reads++;
    return true;
}
using lsvk::mix;
namespace draw_box = lsvk::draw_box;
#include "cut/box_model.inc"

void vertex(uint32_t i, float x, float y, float z) {
    const float v[3] = {x, y, z};
    std::memcpy(memory.data() + kVertices + i * 12, v, sizeof v);
}
void indices(const std::vector<uint16_t>& v) { std::memcpy(memory.data() + kIndices, v.data(), v.size() * 2); }
NvnState s;
DrawArgs d;
/// Four vertices, the first far from the others, and a list of the last three
void fresh() {
    s = {}, d = {};
    const nvn_va_st a{NVN_FORMAT_RGB32F, 0, 0};
    std::memcpy(&s.vattr[0], &a, sizeof a);
    s.nvattr = 1, s.vstream[0].stride = 12, s.vbuf[0].address = kVertices, s.vbuf[0].size = 48;
    vertex(0, -100, 0, 0), vertex(1, 1, 2, 3), vertex(2, 4, 5, 6), vertex(3, 7, 8, 9);
    indices({1, 2, 3});
    d.prim = NVN_DRAW_PRIMITIVE_TRIANGLES, d.indexed = true, d.itype = 1, d.count = 3, d.ibuf = kIndices;
    written_at = ++generation, ++generation;   // (what an earlier case left is read again)
    gpu_done = 10, gpu_write = 0, mirrored = true, update_pending = false, reads = 0;
}
}   // namespace

TEST_CASE("the bounds are those of the vertices the indices name") {
    fresh();
    const draw_box::Bounds* b = model_bounds(s, d, 0);
    REQUIRE(b);
    CHECK((b->lo[0] == 1 && b->lo[1] == 2 && b->lo[2] == 3 && b->hi[0] == 7 && b->hi[1] == 8 && b->hi[2] == 9));
    CHECK(!model_bounds(s, d, 1));   // (no such attribute)
    d.base_vertex = 1;
    CHECK(!model_bounds(s, d, 0));   // (past the buffer's end)
}
TEST_CASE("a list draws the vertex its restart index names") {
    fresh();
    indices({0, 2, 3});
    s.restart = true, s.restart_index = 0;
    const draw_box::Bounds* b = model_bounds(s, d, 0);
    REQUIRE(b);
    CHECK(b->lo[0] == -100);
}
TEST_CASE("a strip's all-ones restart is past its vertices: no bounds") {
    fresh();
    d.prim = NVN_DRAW_PRIMITIVE_TRIANGLE_STRIP, d.count = 4;
    indices({1, 2, 3, 0xffff});
    s.restart = true, s.restart_index = 0xffff;
    CHECK(!model_bounds(s, d, 0));
}
TEST_CASE("bounds are kept until the CPU or the GPU writes the memory") {
    fresh();
    REQUIRE(model_bounds(s, d, 0));
    const int once = reads;
    REQUIRE(model_bounds(s, d, 0));
    CHECK(reads == once);
    vertex(3, 70, 8, 9), written_at = ++generation, ++generation;
    CHECK(model_bounds(s, d, 0)->hi[0] == 70);
    gpu_write = 12;                  // (a GPU write not done yet: guest memory has not its bytes)
    CHECK(!model_bounds(s, d, 0));
    vertex(3, 700, 8, 9), gpu_done = 12;
    REQUIRE(model_bounds(s, d, 0));
    CHECK(model_bounds(s, d, 0)->hi[0] == 700);
}
TEST_CASE("memory the GPU reads in place, or under an update of the stream, has none") {
    fresh();
    mirrored = false;
    CHECK(!model_bounds(s, d, 0));
    mirrored = true, update_pending = true;
    CHECK(!model_bounds(s, d, 0));
    update_pending = false;
    CHECK(model_bounds(s, d, 0));
}
