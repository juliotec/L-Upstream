// (review F3) A compiled check of dynamic_state's D24 bias block: a source cut of the bias setup (the mods' hooks and the
// clamp-0-without-the-feature), the bias_unorm decision and the command issue, run against Vulkan command stubs. The text
// check in tests/py/test_d24_depth_bias.py could not see whether the representation struct is linked to the info (removing
// &rep from the initializer left it passing); this runs the block and reads what the command received.
#include "check.h"

#include <vulkan/vulkan_core.h>

#include <cstdint>
#include <cstring>

namespace d24bias {
// (the cut's types: the minimum the block reads)
struct Texture { int nvn_format = 0; };
struct NvnState {
    struct { uint32_t offset_en; } poly{};
    float poly_offset[3]{};
};
struct Targets {
    Texture* depth = nullptr;
    VkFormat depth_format = VK_FORMAT_D32_SFLOAT;
    uint32_t n = 1, width = 3840, height = 2160;
};
struct Program { uint64_t key = 0x123; };
struct DynState {
    float bias[3]{};
    VkBool32 bias_en = VK_FALSE;
    VkBool32 bias_unorm = VK_FALSE;
};
struct CmdBound {
    DynState dyn{};
    bool dyn_valid = false;
} cb;
struct { bool depth_bias_control = false, depth_bias_clamp = false; } dev;
bool depth_aspect(VkFormat) { return true; }
namespace program_hooks {
struct Targets { uint32_t colors = 0; bool depth = false; uint32_t width = 0, height = 0; };
struct Bias { float constant, clamp, slope; bool on; };
struct Table {
    bool bias_match = false;
    Bias bias_val{0.0f, 0.0f, 0.0f, false};
    bool bias(uint64_t, const Targets&, Bias& b) const { return bias_match && (b = bias_val, true); }
};
}  // namespace program_hooks
enum { NVN_FORMAT_DEPTH24 = 0x33, NVN_FORMAT_DEPTH24_STENCIL8 = 0x35 };

// (the command stubs: what the device would receive; the namespace shadows the loader's functions)
struct Bias2 {
    bool called = false;
    float constant = 0.0f, clamp = 0.0f, slope = 0.0f;
    bool rep_linked = false;
    uint32_t rep = 0;   // (the representation; the enum's value)
};
struct Bias1 {
    bool called = false;
    float constant = 0.0f, clamp = 0.0f, slope = 0.0f;
};
Bias2 bias2;
Bias1 bias1;
int enable_calls = 0;
VkBool32 enable_last = VK_FALSE;
void vkCmdSetDepthBias(int, float c, float cl, float s) { bias1.called = true, bias1.constant = c, bias1.clamp = cl, bias1.slope = s; }
void vkCmdSetDepthBiasEnable(int, VkBool32 e) { enable_calls++, enable_last = e; }
void vkCmdSetDepthBias2EXT_stub(int, const VkDepthBiasInfoEXT* i) {
    bias2.called = true;
    bias2.constant = i->depthBiasConstantFactor, bias2.clamp = i->depthBiasClamp, bias2.slope = i->depthBiasSlopeFactor;
    if (i->pNext) {
        const auto* r = reinterpret_cast<const VkDepthBiasRepresentationInfoEXT*>(i->pNext);
        if (r->sType == VK_STRUCTURE_TYPE_DEPTH_BIAS_REPRESENTATION_INFO_EXT) {
            bias2.rep_linked = true;
            bias2.rep = (uint32_t)r->depthBiasRepresentation;
        }
    }
}
using PFN_vkCmdSetDepthBias2EXT = void (*)(int, const VkDepthBiasInfoEXT*);
PFN_vkCmdSetDepthBias2EXT vkCmdSetDepthBias2EXT = nullptr;   // (the loader's pointer: set in the cases that take the 2EXT path)

enum { FC_DYN_CALLS };
#define FINE_X(c, n) ((void)0)
#define FINE_N(c, n) ((void)0)
#include "cut/tie_dyn_types.inc"   // (the DYN_CHANGED macro, over the cb.dyn snapshot)

static void reset() {
    bias2 = {};
    bias1 = {};
    enable_calls = 0;
    enable_last = VK_FALSE;
    cb = {};
    vkCmdSetDepthBias2EXT = nullptr;
}

// Run the cut's bias block once with the given state. The command stubs record what the device would receive.
void run(const NvnState& s, const Targets& at, const Program& p, const program_hooks::Table* hooks, bool pipeline_hooks,
         bool depth) {
    const int cmd = 1;
    DynState d;
    std::memset(&d, 0, sizeof d);
    #include "cut/d24_bias_tail.inc"
}
}  // namespace d24bias

using namespace d24bias;

TEST_CASE("the D24 bias command block: the 2EXT path, the fallback and the clamp after a matching hook") {
    Texture tex;
    tex.nvn_format = NVN_FORMAT_DEPTH24;
    Targets at;
    at.depth = &tex;
    at.depth_format = VK_FORMAT_D32_SFLOAT;
    Program p;
    NvnState s;
    s.poly.offset_en = 1;
    s.poly_offset[0] = -0.5f, s.poly_offset[1] = -5.0f, s.poly_offset[2] = 0.25f;   // (slope, constant, clamp in the game's order)
    const bool depth = at.depth && depth_aspect(at.depth_format);

    SUBCASE("a D24 kept as D32 on a device with the extension issues vkCmdSetDepthBias2EXT, FORCE_UNORM, factors linked") {
        reset();
        dev.depth_bias_control = true;
        dev.depth_bias_clamp = true;
        d24bias::vkCmdSetDepthBias2EXT = vkCmdSetDepthBias2EXT_stub;
        run(s, at, p, nullptr, false, depth);
        CHECK(bias2.called);
        CHECK(!bias1.called);
        CHECK(bias2.constant == -5.0f);
        CHECK(bias2.clamp == 0.25f);
        CHECK(bias2.slope == -0.5f);
        CHECK(bias2.rep_linked);
        CHECK(bias2.rep == (uint32_t)VK_DEPTH_BIAS_REPRESENTATION_LEAST_REPRESENTABLE_VALUE_FORCE_UNORM_EXT);
    }

    SUBCASE("the same state without the extension falls back to vkCmdSetDepthBias") {
        reset();
        dev.depth_bias_control = false;
        dev.depth_bias_clamp = true;
        d24bias::vkCmdSetDepthBias2EXT = nullptr;
        run(s, at, p, nullptr, false, depth);
        CHECK(bias1.called);
        CHECK(!bias2.called);
        CHECK(bias1.constant == -5.0f);
        CHECK(bias1.clamp == 0.25f);
        CHECK(bias1.slope == -0.5f);
    }

    SUBCASE("a matching hook overrides the bias, and the clamp is 0 without the depthBiasClamp feature") {
        reset();
        dev.depth_bias_control = true;
        dev.depth_bias_clamp = false;   // (the feature is off: the clamp must be 0)
        d24bias::vkCmdSetDepthBias2EXT = vkCmdSetDepthBias2EXT_stub;
        program_hooks::Table hooks;
        hooks.bias_match = true;
        hooks.bias_val = {1.5f, 0.75f, 2.5f, true};   // (constant, clamp, slope, on)
        run(s, at, p, &hooks, true, depth);
        CHECK(bias2.called);
        CHECK(bias2.constant == 1.5f);
        CHECK(bias2.clamp == 0.0f);   // (the hook's 0.75 clamp is 0'd without the feature)
        CHECK(bias2.slope == 2.5f);
        CHECK(bias2.rep_linked);
    }
}
