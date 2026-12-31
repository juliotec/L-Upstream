// A guarded failure in a replacement must leave the game's modules and pipelines usable.
// Exercise the real material builder, module guard, pipeline gate and fault file with a fake driver.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/base_colour_push.h"
#include "gpu/vk/driver_faults.h"
#include "gpu/vk/fallback_lanes.h"
#include "gpu/vk/fallback_size_policy.h"
#include "gpu/vk/material_keys.h"

namespace {
namespace material_keys = lsvk::material_keys;
using VkResult = int;
using VkShaderModule = int;
using VkPipeline = int;
using VkPipelineCache = int;
using VkPrimitiveTopology = int;
constexpr int VK_NULL_HANDLE = 0, VK_SUCCESS = 0, VK_ERROR_UNKNOWN = -13, kDriverFault = -77;
constexpr int VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO = 1, VK_SHADER_STAGE_VERTEX_BIT = 1, VK_SHADER_STAGE_FRAGMENT_BIT = 2;
constexpr int VK_PIPELINE_CREATE_DISABLE_OPTIMIZATION_BIT = 1, VK_PIPELINE_COMPILE_REQUIRED = 2, NVN_DEPTH_FUNC_LEQUAL = 3;
struct {
    struct { unsigned vendorID = 1, driverVersion = 2; } props;
    bool task_mesh_fallback = false;
    int device = 0;
} dev;
void logf(const char*, ...) {}

std::string path;
std::unique_ptr<driver_faults::Quarantine> quarantine;
std::string driver_faults_path() { return path; }
bool enabled = true;
bool driver_faults_on() { return enabled; }
auto& fault_quarantine() { return *quarantine; }
uint64_t module_program = 0, journal_module_program = 0;
thread_local bool pending_module_is_game = false;
thread_local uint64_t pending_module_program = 0;
uint64_t spirv_module_ids_tag() { return 0; }
bool journal_wanted() { return true; }
#include "cut/material_fault_records.inc"

struct VkShaderModuleCreateInfo { int type; size_t codeSize = 0; const uint32_t* pCode = nullptr; };
struct IntelDriverGate { IntelDriverGate(bool, bool) {} bool busy = false; };
int module_calls, fail_module;
VkResult extern_guarded_shader_module(const VkShaderModuleCreateInfo*, VkShaderModule* m) {
    if (++module_calls == fail_module) return kDriverFault;
    *m = module_calls;
    return VK_SUCCESS;
}
void vkDestroyShaderModule(int, VkShaderModule, void*) {}
#include "cut/material_fault_module.inc"

struct Stage {
    int vk_stage, module = 0, code_at = 0, code_words = 0;
    uint32_t words = 0, phis = 0, calls = 0;
    bool lane_free = false;
    struct {
        std::vector<int> constant_buffer_descriptors{1}, storage_buffers_descriptors{2},
                         texture_buffer_descriptors{3}, image_buffer_descriptors{4},
                         texture_descriptors{5}, image_descriptors{6};
        uint32_t constant_buffer_used_sizes[6]{0, 0, 0, 0, 0, 44};
    } info{};
};
struct Program {
    uint64_t key = 123, variant = 5;
    bool failed = false, compute = false, mesh = false, fallback = false, rt_gi = false, refractive = false, base_colour = false;
    uint64_t base_colour_shape = 0, plain_variant = 0;
    int rt_refl = 0, coat_set = 0, layout = 1;
    std::atomic<bool> ready{false};
    std::vector<Stage> stages{{VK_SHADER_STAGE_VERTEX_BIT}, {VK_SHADER_STAGE_FRAGMENT_BIT}};
};
auto snapshot(const Program& plain) {
    auto v = std::make_unique<Program>();
    v->key = plain.key, v->variant = plain.variant, v->stages = plain.stages;
    return v;
}
using Code = std::vector<uint32_t>;
bool program_cache_stage_code(const Program&, size_t, Code& out) { out = {1}; return true; }
namespace material_spirv { bool prepare(Code&, Code&) { return true; } }
constexpr int kCoat = 4;
uint64_t lit_mark(int bits, uint64_t shape = 0) { return uint64_t(bits) << 48 ^ shape; }
bool gi_patch_fragment(Code&) { return true; }
int refl_patch_fragment(Code&, bool) { return 0; }
namespace coat {
bool patch_fragment(Code&, bool) { return false; }
bool patched_set(Code&, uint32_t) { return false; }
}
struct TintPlace {   // (where a tint goes, vk_rt_lit.cpp: found in any program here)
    explicit TintPlace(const Code&) {}
    bool patch(Code&, const BaseColour&, uint64_t) { return true; }
};
#include "cut/material_fault_variant.inc"

struct NvnState { struct { int dt, dw, df; } ds; };
struct Targets { int color_format[1]{}; };
struct PipeNote { NvnState s{}; int topo = 0; uint64_t key = 0; };
bool driver_cache_only = false, quick_build = false, gate_busy = false, slow_full_build = false, ask_start_first = false;
int pcache = 1, driver_ask_cache = 0, build_graphics_result, pipeline_calls;
bool gpl_libs_cached() { return false; }
int test_slow_ms() { return 0; }
struct PipelineInfo { int flags = 0; };
VkResult pipeline_result;
VkResult graphics_with(int, PipelineInfo*, VkPipeline* pl) {
    ++pipeline_calls;
    if (pipeline_result == VK_SUCCESS) *pl = 1;
    return pipeline_result;
}
VkPipeline build_graphics(const Program& p, const NvnState&, const Targets&, int, int part = -1, bool* cold = nullptr) {
    PipelineInfo ci;
    VkPipeline pl = VK_NULL_HANDLE;
#include "cut/material_fault_pipeline.inc"
    return pl;
}
Targets note_targets(const PipeNote&) { return {}; }
bool programs_material_note(const Program& p, PipeNote& n) { n.key = p.variant; return true; }
bool temporal_scene_format(int) { return true; }
uint64_t pipeline_key(const Program& p, const NvnState&, const Targets&, int) { return p.variant; }
bool pipeline_keep_ready(uint64_t, VkPipeline) { return true; }
#include "cut/material_fault_preload.inc"

auto replacement(const Program& plain, uint32_t shader) {
    const Code words{shader};
    std::unordered_set<uint64_t> used;
    Replacement m{words, material_keys::claim({plain.key, plain.variant, shader, {}}, used, [](int bits) { return lit_mark(bits); })};
    return make(plain, 0, &m);
}

TEST_CASE("a fault's log line names the game's program, and which variant of it") {
    Program p;
    CHECK(material_keys::fault_note(p).empty());
    p.base_colour = true, p.variant = 9;
    char key[17];
    std::snprintf(key, sizeof key, "%016llx", (unsigned long long)material_keys::fault_key(p));
    CHECK(material_keys::fault_note(p) == std::string(", its tint variant (on record as ") + key + ")");
    p.base_colour = false, p.refractive = true;
    CHECK(material_keys::fault_note(p).find("its material variant") != std::string::npos);
}

TEST_CASE("a material keeps vertex bindings and tint metadata without the old fragment resources") {
    Program plain;
    quarantine = std::make_unique<driver_faults::Quarantine>();
    module_calls = fail_module = 0;
    auto glass = replacement(plain, 17);
    REQUIRE(glass);
    const auto& fs = glass->stages[1].info;
    CHECK(fs.constant_buffer_descriptors.empty());
    CHECK(fs.storage_buffers_descriptors.empty());
    CHECK(fs.texture_buffer_descriptors.empty());
    CHECK(fs.image_buffer_descriptors.empty());
    CHECK(fs.texture_descriptors.empty());
    CHECK(fs.image_descriptors.empty());
    CHECK(fs.constant_buffer_used_sizes[5] == 44);
    CHECK_FALSE(glass->stages[0].info.constant_buffer_descriptors.empty());
    CHECK_FALSE(plain.stages[1].info.texture_descriptors.empty());

    // Removing earlier bindings would renumber the vertex shader. These
    // programs are ineligible for deferral and retain the original layout.
    std::swap(plain.stages[0], plain.stages[1]);
    auto reversed = replacement(plain, 17);
    REQUIRE(reversed);
    CHECK_FALSE(reversed->stages[0].info.texture_descriptors.empty());
}

TEST_CASE("a driver fault quarantines only the material after release and restart") {
    TempDir tmp;
    path = (tmp.path / "faults.txt").string();
    quarantine = std::make_unique<driver_faults::Quarantine>();
    enabled = true;
    module_calls = fail_module = pipeline_calls = 0;
    pipeline_result = VK_SUCCESS;
    bool early = false;
    Program plain;
    SUBCASE("replacement vertex module") { fail_module = 1; }
    SUBCASE("replacement fragment module") { fail_module = 2; }
    SUBCASE("draw pipeline") { pipeline_result = kDriverFault; }
    SUBCASE("preload pipeline") { pipeline_result = kDriverFault; early = true; }

    {
        auto glass = replacement(plain, 17);
        if (fail_module) {
            REQUIRE_FALSE(glass);
            CHECK(module_calls == fail_module);
        } else {
            REQUIRE(glass);
            CHECK(glass->key == plain.key);
            CHECK(glass->variant != plain.variant);
            if (early) CHECK_FALSE(prepare_glass_pipeline(plain, *glass));
            else CHECK_FALSE(build_graphics(*glass, {}, {}, 0));
            CHECK_FALSE(build_graphics(*glass, {}, {}, 0));
            CHECK(pipeline_calls == 1);
            CHECK_FALSE(gate_busy);
            CHECK_FALSE(ask_start_first);
        }
    }

    pipeline_result = VK_SUCCESS;
    for (bool restart : {false, true}) {
        CAPTURE(restart);
        if (restart) {
            std::ifstream file(path);
            REQUIRE(file.good());
            std::ostringstream text;
            text << file.rdbuf();
            quarantine = std::make_unique<driver_faults::Quarantine>();
            quarantine->load(driver_faults::parse(text.str(), dev.props.vendorID, dev.props.driverVersion));
        }
        const int before = module_calls;
        CHECK_FALSE(replacement(plain, 17));
        CHECK(module_calls == before);
        CHECK(make_module({1}, plain.key, nullptr));
        CHECK(journal_module_program == plain.key);
        CHECK(build_graphics(plain, {}, {}, 0));
        CHECK(build_graphics_result == VK_SUCCESS);
        CHECK(replacement(plain, 18));
        Program other;
        ++other.key;
        CHECK(replacement(other, 17));
        enabled = false;
        CHECK(replacement(plain, 17));
        enabled = true;
    }
}

TEST_CASE("a driver fault in a tint's shader takes away the tint alone") {
    TempDir tmp;
    path = (tmp.path / "faults.txt").string();
    quarantine = std::make_unique<driver_faults::Quarantine>();
    enabled = true;
    module_calls = 0, fail_module = 2;
    const float red[12] = {1, 0, 0, 0.5f};
    BaseColour tint;
    REQUIRE(tint.add(red));
    Program plain;
    CHECK_FALSE(make(plain, 8, nullptr, &tint));
    CHECK(module_calls == 2);
    fail_module = 0;
    CHECK_FALSE(make(plain, 8, nullptr, &tint));
    CHECK(module_calls == 2);
    CHECK(make_module({1}, plain.key, nullptr));
    CHECK(make(plain, 1));
}

TEST_CASE("ordinary pipelines and lighting variants still honor the game program's quarantine") {
    Program plain;
    enabled = true;
    quarantine = std::make_unique<driver_faults::Quarantine>();
    quarantine->load({plain.key});
    CHECK_FALSE(make(plain, 1));
    CHECK_FALSE(build_graphics(plain, {}, {}, 0));
    ++plain.variant;
    CHECK_FALSE(build_graphics(plain, {}, {}, 0));
}
} // namespace
