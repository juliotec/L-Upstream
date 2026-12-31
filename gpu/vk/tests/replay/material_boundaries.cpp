// Replay the actual attachment and transfer cases. Stand in for the deferred draw's
// target matcher and record exactly when it runs relative to the destructive op.
#include "check.h"
#include "source_text.h"
#include "gpu/vk/vk_state.h"
#include <cstring>
#include <initializer_list>
#include <string>
#include "cut/occ_payload.inc"

namespace {
using lsvk::NvnState;
using VkCommandBuffer = int;
nvn_tex color{}, depth{}, other{};
std::string events;
[[maybe_unused]] void glass_before_target(VkCommandBuffer, const nvn_tex* t) {
    if (t == &color) events += 'C';
    if (t == &depth) events += 'D';
}
void texture_admit(VkCommandBuffer&, std::initializer_list<const nvn_tex*>) {}
void copy_b2t(VkCommandBuffer&, NvnState&, const nvn_p_copy_bt&, bool to_image) { events += to_image ? 'b' : 'r'; }
void copy_t2t(VkCommandBuffer, NvnState&, const nvn_p_copy_tt&) { events += 't'; }
void eval_dlss(VkCommandBuffer, NvnState&, const nvn_p_dlss&) { events += 'e'; }
void clear_tex(VkCommandBuffer, NvnState&, const nvn_p_clear_tex&) { events += 'x'; }
void clear_color_target(VkCommandBuffer, NvnState&, int, const float*, uint32_t) { events += 'c'; }
void clear_depth_stencil(VkCommandBuffer, NvnState&, float, bool, uint32_t, uint32_t) { events += 'd'; }

template <typename P>
std::string run(NvnState& s, uint32_t op, const P& payload_data) {
    VkCommandBuffer cmd = 1;
    const uint8_t* a = reinterpret_cast<const uint8_t*>(&payload_data);
    const uint32_t avail = sizeof payload_data;
    events.clear();
    const struct { uint32_t op; } h{op};
    switch (h.op) {
#include "cut/material_boundary_ops.inc"
    default: break;
    }
    return events;
}
}

TEST_CASE("a real attachment clear is a material boundary, including partial channel clears") {
    NvnState s{};
    s.rt.n = 2;
    s.rt.color[0] = &other;
    s.rt.color[1] = &color;
    s.rt.depth = &depth;
    nvn_p_clear_color c{};
    c.mask = 1;
    CHECK(run(s, NOP_CLEAR_COLOR, c) == "c");
    c.index = 1;
    CHECK(run(s, NOP_CLEAR_COLOR, c) == "Cc");
    c.mask = 0;
    CHECK(run(s, NOP_CLEAR_COLOR, c) == "c");
    c.index = -1;
    c.mask = 15;
    CHECK(run(s, NOP_CLEAR_COLOR, c) == "c");
    nvn_p_clear_ds d{};
    CHECK(run(s, NOP_CLEAR_DS, d) == "d");
    d.depth_mask = 1;
    CHECK(run(s, NOP_CLEAR_DS, d) == "Dd");
    s.render_enabled = false;
    c.index = 1;
    CHECK(run(s, NOP_CLEAR_COLOR, c).empty());
    CHECK(run(s, NOP_CLEAR_DS, d).empty());
}

TEST_CASE("only writes to the material targets end the late pass") {
    NvnState s{};
    nvn_p_copy_bt bt{};
    bt.tex = &color;
    CHECK(run(s, NOP_COPY_B2T, bt) == "Cb");
    CHECK(run(s, NOP_COPY_T2B, bt) == "r");
    nvn_p_copy_tt tt{};
    tt.src = &color;
    tt.dst = &other;
    CHECK(run(s, NOP_COPY_T2T, tt) == "t");
    tt.dst = &depth;
    CHECK(run(s, NOP_COPY_T2T, tt) == "Dt");
    nvn_p_clear_tex x{};
    x.tex = &color;
    CHECK(run(s, NOP_CLEAR_TEX, x) == "Cx");
}

TEST_CASE("replay checks explicit buffer writes before recording or issuing them") {
    const std::string replay = read_repo_file("gpu/vk/vk_replay.cpp");
    const auto before = [&](const char* op, const char* check, const char* write) {
        CAPTURE(op);
        const auto body = src_block(replay, op);
        REQUIRE(body.find(write) != std::string::npos);
        CHECK(body.find(check) < body.find(write));
    };
    before("case NOP_COPY_B2B: {", "glass_before_write(cmd, c.dst, c.size)", "gpu_buffer_bind(");
    before("case NOP_CLEAR_BUF: {", "glass_before_write(cmd, c0.dst, c0.size)", "guest_cpu_write(");
    before("case NOP_SIGNAL_EVENT: {", "glass_before_write(cmd, e.gpu, 4)", "gpu_write(cmd,");
    before("case NOP_REPORT_COUNTER: {", "glass_before_write(cmd,", "guest_cpu_write(");
    before("case NOP_REPORT_VALUE: {", "glass_before_write(cmd,", "guest_cpu_write(");
}

TEST_CASE("a game's own DLSS is a material boundary of the texture it writes, not of those it reads") {
    NvnState s{};
    nvn_p_dlss p{};
    p.copy.src = &other, p.copy.dst = &color, p.depth = &depth;
    CHECK(run(s, NOP_EVAL_DLSS, p) == "Ce");
}
