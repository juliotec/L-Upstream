// vk_draw.cpp draw_hazards, draw_apart, draw_box_note and box_reads_own, cut: a draw that reads and writes the depth stays in the
// pass while its box and every box before it are known and apart, and starts a pass of its own otherwise.
#include "check.h"
#include "gpu/vk/draw_box.h"
#include <algorithm>
#include <memory>
#include <vector>
#include <vulkan/vulkan_core.h>

namespace {
struct Texture { uint32_t width = 1280, height = 720, levels = 1, layers = 1; };
namespace Shader { struct TextureDescriptor { uint32_t cbuf_index = 2, cbuf_offset = 0, count = 1; }; }
struct Info { std::vector<Shader::TextureDescriptor> texture_descriptors; };
struct Stage { Info info; std::shared_ptr<const lsvk::draw_shape::Shape> shape; };
struct Program { uint64_t key = 0; };
struct NvnState {};
struct Targets {
    Texture *color[8]{}, *depth = nullptr;
    VkImageView color_view[8]{}, depth_view = VK_NULL_HANDLE;
    uint32_t depth_level = 0, depth_layer = 0, width = 1280, height = 720;
    int n = 1;
    uint64_t rt_serial = 1;
};
struct Pending { bool active = false; uint32_t color_mask = 0, ds_aspect = 0; };
struct Pass {
    bool open = true;
    VkImageView color[8]{}, depth = VK_NULL_HANDLE;
    int n = 1, draws = 0;
    uint32_t width = 1280, height = 720;
    uint16_t sampled_targets = 0, written = 0;
    uint64_t rt_serial = 1;
    lsvk::draw_box::Seen boxes;
    Pending pending;
} g_pass;
Pass& pass() { return g_pass; }
std::vector<const Texture*> g_sampled;
std::vector<Texture*> g_depth;
std::vector<const Shader::TextureDescriptor*> g_by;
std::vector<const Texture*>& gfx_sampled() { return g_sampled; }
std::vector<Texture*>& gfx_depth_sampled() { return g_depth; }
std::vector<const Shader::TextureDescriptor*>& gfx_depth_by() { return g_by; }
bool cmd_fast_on() { return true; }
bool pending_targets_match(const Pending&, const Targets&) { return false; }
bool target_write_mask(const Program&, const NvnState&, int) { return true; }
bool g_depth_write = true;
bool depth_writes_enabled(const NvnState&, const Targets&) { return g_depth_write; }
bool writes_sampled_target(uint16_t writes, uint16_t sampled) { return (writes & sampled) != 0; }
void logf(const char*, ...) {}
namespace perf_lines { enum class PassEnd { Hazard }; void why(PassEnd) {} }
int g_passes = 1;
void end_pass(VkCommandBuffer) { g_passes++, g_pass = {}; }
bool dump_on() { return false; }
int dump_seq() { return 0; }
float g_scale[2] = {1.0f / 1280, 1.0f / 720};
bool box_constants(const Program&, const NvnState&, int stage, uint32_t bank, uint32_t words, std::vector<float>& out) {
    out.assign(words, 0);
    if (stage != 1 || bank != 3 || words != 76) return false;
    out[74] = g_scale[0], out[75] = g_scale[1];
    return true;
}
enum BoxWhy { BOX_OK, BOX_PROGRAM };
struct DrawBox { BoxWhy why = BOX_PROGRAM; lsvk::draw_box::Rect r; };
bool g_draw_boxes = true;
DrawBox g_box;
const DrawBox& draw_box_now(const Program&, const NvnState&, const Targets&) { return g_box; }
namespace draw_box = lsvk::draw_box;
namespace draw_shape = lsvk::draw_shape;
template <class... T> void dcc_draw_hazards_note(T...) {}
#include "cut/apart_reads.inc"
#include "cut/apart_rule.inc"
#include "cut/cmdfast_hazards.inc"

Texture g_z, g_c;
Targets targets() {
    Targets at;
    at.color[0] = &g_c, at.depth = &g_z;
    return at;
}
/// A draw as draw() has it: the hazard asked, then its marks left on the pass; the pass it was in
int draw(const DrawBox& box, bool reads_depth = true) {
    const Targets at = targets();
    const Program p;
    const NvnState s;
    g_box = box;
    g_depth.clear();
    if (reads_depth) g_depth.push_back(&g_z);
    uint16_t samples = 0;
    const uint16_t writes = draw_hazards(VK_NULL_HANDLE, p, s, at, samples);
    g_pass.sampled_targets |= samples, g_pass.written |= writes, g_pass.draws++;
    draw_box_note(p, s, at, writes, samples);
    return g_passes;
}
void fresh() { g_pass = {}, g_passes = 1, g_draw_boxes = true, g_depth_write = true, g_sampled.clear(); }
DrawBox at(int x) { return {BOX_OK, {x, 0, x + 16, 16}}; }
}   // namespace

TEST_CASE("draws apart share a pass, one that meets another starts the next") {
    fresh();
    CHECK(draw(at(0)) == 1);
    CHECK(draw(at(16)) == 1);
    CHECK(draw(at(64)) == 1);
    CHECK(draw(at(16)) == 2);
    CHECK(draw(at(64)) == 2);    // (the new pass has the last draw's box alone)
    CHECK(draw({BOX_OK, {}}) == 2);
}
TEST_CASE("a draw with no box is apart from none, before or after") {
    fresh();
    CHECK(draw(at(0)) == 1);
    CHECK(draw({}) == 2);
    CHECK(draw(at(64)) == 3);
    fresh();
    CHECK(draw({}, false) == 1);   // (a plain draw that writes the depth)
    CHECK(draw(at(0)) == 1);       // (as before: it writes what it samples, and none sampled it yet)
    CHECK(draw(at(64)) == 2);
}
TEST_CASE("a pass whose colour an earlier draw read ends all the same") {
    fresh();
    CHECK(draw(at(0)) == 1);
    g_pass.sampled_targets |= 1;
    CHECK(draw(at(64)) == 2);
}
TEST_CASE("switched off, each draw has its own pass") {
    fresh();
    g_draw_boxes = false;
    CHECK(draw(at(0)) == 1);
    CHECK(draw(at(64)) == 2);
    CHECK(draw(at(128)) == 3);
}
TEST_CASE("the reads of the depth are at the fragment's own pixel, or the draw has no box") {
    fresh();
    Stage frag;
    frag.info.texture_descriptors = {{2, 0x50, 1}, {2, 0x30, 1}, {2, 0x58, 1}, {2, 0x60, 4}};
    draw_shape::Shape shape;
    shape.own = {{2, 0x50, 3, 74, 75}, {2, 0x58, 3, 74, 75}, {2, 0x60, 3, 74, 75}};
    frag.shape = std::make_shared<const draw_shape::Shape>(shape);
    const auto own = [&](std::vector<size_t> by, Targets t = targets()) {
        g_depth.assign(by.size(), &g_z), g_by.clear();
        for (const size_t i : by) g_by.push_back(&frag.info.texture_descriptors[i]);
        return box_reads_own({}, {}, t, frag);
    };
    CHECK(own({0}));
    CHECK(own({0, 2}));
    CHECK(!own({1}));
    CHECK(!own({0, 1}));
    CHECK(!own({3}));       // (an array of textures)
    CHECK(!own({}));
    g_sampled = {&g_z};
    CHECK(own({0}));
    g_sampled = {&g_z, &g_z};
    CHECK(!own({0}));       // (read once more by something that is no texture descriptor)
    g_sampled.clear();
    const Shader::TextureDescriptor vertex_stage{2, 0x50, 1};
    g_depth = {&g_z}, g_by = {&vertex_stage};
    CHECK(!box_reads_own({}, {}, targets(), frag));
    Targets half = targets();
    half.width = 640;
    CHECK(!own({0}, half));
    g_z.levels = 3;         // (a sample may take another level than the attachment's)
    CHECK(!own({0}));
    g_z.levels = 1, g_z.layers = 2;
    CHECK(!own({0}));
    g_z.layers = 1;
    CHECK(own({0}));
    g_scale[0] = NAN;
    CHECK(!own({0}));
    g_scale[0] = 1.0f / 1281;
    CHECK(!own({0}));
    g_scale[0] = 1.0f / 1280;
}
