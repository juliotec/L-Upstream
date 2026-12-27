// #1514: render enable gates 3D work (draws and clears), never compute dispatches. Cuts the real NOP_DISPATCH and
// NOP_DISPATCH_INDIRECT cases and the dry-pass walk case from gpu/vk/vk_replay.cpp.
#include "check.h"
#include "gpu/vk/vk_state.h"
#include <cstdint>
#include <vector>
#include "cut/occ_payload.inc"

namespace {
using mkwvk::NvnState;
using VkCommandBuffer = int;
struct DispatchCall { uint32_t x, y, z; uint64_t indirect; };
std::vector<DispatchCall> dispatches;
int skip_tails = 0;
void skip_tail_before_dispatch(VkCommandBuffer, NvnState&) { skip_tails++; }
void dispatch(VkCommandBuffer, NvnState&, uint32_t x, uint32_t y, uint32_t z, uint64_t indirect, const void*, const void*) {
    dispatches.push_back({x, y, z, indirect});
}
bool dlss_async_on() { return false; }
bool dlss_async_pending() { return false; }
void dlss_async_split(VkCommandBuffer) {}
int64_t st_dispatches_render_off = 0;

template <typename P>
void run_replay(NvnState& s, uint32_t op, const P& payload_data) {
    VkCommandBuffer cmd = 1;
    const uint8_t* a = reinterpret_cast<const uint8_t*>(&payload_data);
    const uint32_t avail = sizeof payload_data;
    const void* turf_actor = nullptr;
    const void* focal_state = nullptr;
    const struct { uint32_t op; } h{op};
    switch (h.op) {
#include "cut/render_enable_dispatch_ops.inc"
    default: break;
    }
}

bool run_walk(NvnState& s, uint32_t op, bool pass) {
    (void)s;
    const struct { uint32_t op; } h{op};
    switch (h.op) {
#include "cut/render_enable_walk_dispatch.inc"
    default: break;
    }
    return pass;
}
}  // namespace

TEST_CASE("compute dispatches run when render enable is off") {
    NvnState s{};
    const nvn_p_dispatch d{2, 3, 4, 0};
    const nvn_p_dispatch_indirect ind{0x12340};

    s.render_enabled = false;
    dispatches.clear();
    skip_tails = 0;
    st_dispatches_render_off = 0;
    run_replay(s, NOP_DISPATCH, d);
    run_replay(s, NOP_DISPATCH_INDIRECT, ind);
    REQUIRE(dispatches.size() == 2);
    CHECK(dispatches[0].x == 2);
    CHECK(dispatches[0].y == 3);
    CHECK(dispatches[0].z == 4);
    CHECK(dispatches[0].indirect == 0);
    CHECK(dispatches[1].indirect == 0x12340);
    CHECK(skip_tails == 2);
    CHECK(st_dispatches_render_off == 2);

    s.render_enabled = true;
    dispatches.clear();
    skip_tails = 0;
    st_dispatches_render_off = 0;
    run_replay(s, NOP_DISPATCH, d);
    run_replay(s, NOP_DISPATCH_INDIRECT, ind);
    CHECK(dispatches.size() == 2);
    CHECK(skip_tails == 2);
    CHECK(st_dispatches_render_off == 0);
}

TEST_CASE("dry pass closes an open render pass on compute dispatches even when render enable is off") {
    NvnState s{};
    s.render_enabled = false;
    CHECK(run_walk(s, NOP_DISPATCH, true) == false);
    CHECK(run_walk(s, NOP_DISPATCH_INDIRECT, true) == false);
    s.render_enabled = true;
    CHECK(run_walk(s, NOP_DISPATCH, true) == false);
    CHECK(run_walk(s, NOP_DISPATCH_INDIRECT, true) == false);
}
