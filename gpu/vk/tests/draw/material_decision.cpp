// Run draw()'s actual selector with one translated pipeline and a fallible scene/tint reservation.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/program_hooks.h"
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

namespace {
int target;
struct NvnState {
    struct { int* color[1] = {&target}; } rt;
    struct { uint32_t mask = 15; } chmask;
    struct { bool dt = true, dw = true, st = false; int df = 2; } ds;
    struct { int blend_en = 0; } color;
    struct { uint64_t address = 123; } vbuf[1];
    struct { int stride = 16; } vstream[1];
};
struct DrawArgs {
    bool indexed = true, indirect = false, mesh = false, occ_pool = false, pause_body = false;
    int count = 36, instances = 1, base_vertex = 0, itype = 1;
    uint64_t ibuf = 567;
};
struct Texture {
    uint64_t id = 1;
    uint32_t width = 1280, height = 720;
    VkImageLayout layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
} texture, isolated{2};
struct Targets {
    int n = 1;
    Texture *depth = &texture, *color[3] = {&texture};
    bool private_depth = false;
    uint32_t color_level[3]{}, color_layer[3]{};
    VkImageView depth_view = VK_NULL_HANDLE;
    uint64_t rt_serial = 0;
    uint32_t samples = VK_SAMPLE_COUNT_1_BIT, width = 1280, height = 720, depth_level = 0, depth_layer = 0;
    VkFormat depth_format = VK_FORMAT_D32_SFLOAT, color_format[3]{};
};
struct Descriptor { bool is_written = false; };
namespace Shader { enum class TextureType { Color2D, ColorArray2D }; }
struct Sample {
    bool is_depth = false, is_integer = false;
    Shader::TextureType type = Shader::TextureType::Color2D;
};
struct Stage {
    int vk_stage = VK_SHADER_STAGE_FRAGMENT_BIT;
    struct {
        uint32_t stores_frag_color[8]{}, frag_color_components[8]{};
        std::vector<Sample> texture_descriptors;
        bool stores_global_memory = false;
        std::vector<Descriptor> storage_buffers_descriptors, image_buffer_descriptors, image_descriptors;
    } info;
};
struct Program {
    bool compute = false, layout = true, failed = false;
    uint64_t key = 123;
    Stage stages[2]{};
} stock, replacement;
struct PipeEntry { std::atomic<bool> ready{true}, pipeline{true}; } pipeline;
#include "cut/draw_writes_memory.inc"
bool available, color, reserved, tint_valid;
bool glass_tint(const Program&, const NvnState&, const program_hooks::Material&, float*) { return tint_valid; }
int native_draws, replacements, holds, suppressions, captures, repairs;
uint64_t frame_number = 8;
uint16_t indices[36]{};
program_hooks::Table table;
program_hooks::GlassDepth glass_depth;
namespace rt { Program* material_variant(const Program&, const program_hooks::Material&) {
    return available ? &replacement : nullptr;
} }
namespace reactive { void material_capture(VkCommandBuffer, VkImageView view) { CHECK(view != VK_NULL_HANDLE); ++captures; } }
struct ScopedGlassDepth {
    void set(NvnState&, bool color_write) { if (color_write) ++repairs; else ++suppressions; }
    void restore() {}
};
constexpr bool rt_capture_only = false, kMacPaths = false;
void logf(const char*, ...) {}
bool memory_read_as_submitted(uint64_t address, void* out, size_t bytes) {
    if (address != DrawArgs{}.ibuf || bytes != sizeof indices) return false;
    std::memcpy(out, indices, bytes);
    return true;
}
bool temporal_scene_format(VkFormat) { return true; }
bool program_world_composite_told() { return true; }
uint64_t texture_frame_no() { return frame_number; }
constexpr int NVN_DEPTH_FUNC_LESS = 2, NVN_DEPTH_FUNC_LEQUAL = 4;
struct DescWriter {
    struct Tap { Texture* tex; size_t img_index; };
    std::vector<Tap> depth_samples;
    std::vector<VkDescriptorImageInfo> imgs;
};
void end_pass(VkCommandBuffer) {}
void descriptors_disturbed() {}
bool private_available;
int copies, merges;
namespace reactive {
Texture* material_depth_begin(VkCommandBuffer, Texture* src, VkImageView& view) {
    CHECK(src == &texture);
    ++copies;
    view = VkImageView(8);
    return private_available ? &isolated : nullptr;
}
VkImageView material_depth_merge(VkCommandBuffer, Texture* src, VkImageView view) {
    CHECK(src == &texture);
    CHECK(view == VkImageView(9));
    ++merges;
    return VkImageView(10);
}
}
#include "cut/material_reductions.inc"
GlassReductions glass_reductions;

void ensure_layout(Program&) {}
int pipeline_topology(const Program&, int t) { return t; }
PipeEntry* graphics_pipeline(Program&, const NvnState&, const Targets&, int, const uint8_t*) { return &pipeline; }
VkDescriptorSet glass_set(VkCommandBuffer, const Program&, const NvnState&, const Targets&, const program_hooks::Material&,
                          VkImageView* view = nullptr) {
    if (view) *view = VkImageView(1);
    return reserved ? VkDescriptorSet(1) : VK_NULL_HANDLE;
}
#include "cut/material_ready.inc"
bool defer = true;
bool provoking_may(const Program&, const DrawArgs&, int) { return false; }
bool glass_can_defer(const Program&) { return defer; }
struct Batch {
    GlassReady saved{};
    const GlassReady* active = nullptr;
    bool replaying = false;
    uint64_t composite_frame = texture_frame_no() - 1;
    const Targets* scene = nullptr;
    void track(VkImageView, int) {}
    bool hold(VkCommandBuffer, const NvnState&, const DrawArgs&, const Targets&, const GlassReady& r) {
        saved = r;
        ++holds;
        return true;
    }
} glass_batch;
void decide(bool query = false, bool fade = false, bool registered = true) {
    const auto* material_hooks = registered ? &table : nullptr;
    const GlassReady* replay = glass_batch.active;
    stock.stages[1].info.stores_frag_color[0] = color;
    NvnState s;
    DrawArgs d;
    d.occ_pool = query;
    s.color.blend_en = fade;
    Targets at;
    const Program* cp = &stock;
    PipeEntry* lit_pipe = nullptr;
    VkCommandBuffer cmd{};
    int topo = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, lit_topo = 0;
    uint8_t types[8]{};
#include "cut/material_decision.inc"
    if (cp == &stock) ++native_draws;
    else {
        CHECK(glass != VK_NULL_HANDLE);
        CHECK(lit_pipe == &pipeline);
        CHECK(lit_topo == topo);
        ++replacements;
    }
}
void reset() {
    stock = {};
    available = color = reserved = defer = tint_valid = true;
    pipeline.ready = true;
    private_available = false;
    copies = merges = 0;
    glass_reductions = {};
    frame_number = 8;
    indices[0] = 0;
    table.materials.assign(1, {});
    auto& hook = table.materials.front();
    hook.program = stock.key;
    hook.indices = std::size(indices);
    hook.stride = 16;
    hook.index_hash = program_hooks::hash_on(indices, sizeof indices, program_hooks::hash_start);
    hook.blend = true;
    glass_depth = {};
    repairs = 0;
    native_draws = replacements = holds = suppressions = captures = 0;
    glass_batch = {};
}
TEST_CASE("camera depth is merged once for just the full and half resolution depth taps") {
    reset();
    private_available = true;
    NvnState s;
    Targets a;
    bool eligible = true;
    SUBCASE("two reductions") {}
    SUBCASE("stencil") { s.ds.st = true; eligible = false; }
    SUBCASE("reversed projection") { s.ds.df = 5; eligible = false; }
    SUBCASE("a different layer") { a.depth_layer = 1; eligible = false; }
    SUBCASE("a different extent") { a.width++; eligible = false; }
    SUBCASE("no scratch image") { private_available = false; eligible = false; }
    auto b = a;
    CHECK(glass_reductions.redirect({}, s, a) == eligible);
    if (!eligible) {
        CHECK_FALSE(a.private_depth);
        CHECK(a.depth == &texture);
        return;
    }
    REQUIRE(glass_reductions.redirect({}, s, b));
    CHECK(a.private_depth);
    CHECK(a.depth == &isolated);
    CHECK(a.depth_view == VkImageView(8));
    CHECK(b.depth == a.depth);
    CHECK(copies == 1);

    Targets full, half;
    full.depth = nullptr;
    half.width /= 2;
    half.height /= 2;
    full.color_format[0] = half.color_format[0] = VK_FORMAT_R32_SFLOAT;
    half.n = 3;
    half.color[2] = &texture;
    half.color_format[2] = VK_FORMAT_R16_SFLOAT;
    CHECK_FALSE(glass_reductions.reduction(half, stock));
    auto& tap = stock.stages[1].info.texture_descriptors.emplace_back();
    tap.is_depth = true;
    CHECK_FALSE(glass_reductions.reduction(full, stock));
    tap.is_depth = false;
    tap.is_integer = true;
    CHECK_FALSE(glass_reductions.reduction(full, stock));
    tap.is_integer = false;
    tap.type = Shader::TextureType::ColorArray2D;
    CHECK_FALSE(glass_reductions.reduction(full, stock));
    tap.type = Shader::TextureType::Color2D;
    REQUIRE(glass_reductions.reduction(full, stock));
    DescWriter desc;
    desc.imgs.resize(3);
    desc.imgs[1] = desc.imgs[2] = {VK_NULL_HANDLE, VkImageView(9), texture.layout};
    desc.depth_samples = {{&texture, 1}, {&isolated, 2}};
    CHECK_FALSE(glass_reductions.substitute({}, desc));
    CHECK(merges == 0);
    CHECK(desc.imgs[1].imageView == VkImageView(9));
    desc.depth_samples[1].tex = &texture;
    auto next = desc;
    REQUIRE(glass_reductions.substitute({}, desc));
    CHECK(desc.imgs[0].imageView == VK_NULL_HANDLE);
    CHECK(desc.imgs[1].imageView == VkImageView(10));
    CHECK(desc.imgs[2].imageLayout == VK_IMAGE_LAYOUT_GENERAL);
    CHECK_FALSE(glass_reductions.reduction(full, stock));
    REQUIRE(glass_reductions.reduction(half, stock));
    ++frame_number;
    CHECK_FALSE(glass_reductions.reduction(half, stock));
    --frame_number;
    CHECK(glass_reductions.substitute({}, next));
    CHECK(next.imgs[1].imageView == VkImageView(10));
    CHECK(merges == 1);
    CHECK_FALSE(glass_reductions.reduction(half, stock));
}

void previous_binding() {
    glass_depth.remember({123, 567, 36, 16, 1280, 720, 0, 1}, stock.key, frame_number - 1, table.materials.front().index_hash);
}
TEST_CASE("a draw without a material table stays native") {
    reset();
    decide(false, false, false);
    CHECK(native_draws == 1);
    CHECK(holds == 0);
    CHECK(captures == 0);
    CHECK(repairs == 0);
}

TEST_CASE("a named composite that has not been drawn keeps colour, fades and depth native") {
    for (bool stale : {false, true}) {
        reset();
        previous_binding();
        glass_batch.composite_frame = stale ? texture_frame_no() - 2 : ~uint64_t(0);
        color = false;
        decide();
        color = true;
        decide();
        decide(false, true);
        CHECK(native_draws == 3);
        CHECK(suppressions == 0);
        CHECK(holds == 0);
        CHECK(captures == 0);
    }
}
TEST_CASE("the native return frame identifies the mesh for the first lit replacement") {
    for (bool wildcard : {false, true}) {
        for (bool matched : {false, true}) {
            reset();
            if (wildcard) table.materials.front().program = 0;
            glass_batch.composite_frame = frame_number - 6;
            color = false;
            decide();
            color = true;
            indices[0] = matched ? 0 : 1;
            decide();
            CHECK(native_draws == 2);
            CHECK(suppressions == 0);
            CHECK(holds == 0);
            CHECK(captures == 0);

            // Lighting returns after the native colour draw. Only a verified
            // colour match can hold the next prepass, even at the same address.
            glass_batch.composite_frame = frame_number++;
            indices[0] = 0;
            color = false;
            decide();
            CHECK(suppressions == int(matched));
            if (!matched) continue;
            color = true;
            decide();
            CHECK(holds == 1);
            CHECK(captures == 0);
            glass_batch.composite_frame = frame_number;
            glass_batch.active = &glass_batch.saved;
            glass_batch.replaying = true;
            decide();
            CHECK(captures == 1);
            CHECK(replacements == 1);
            CHECK(glass_depth.pending == 0);
        }
    }
}
TEST_CASE("a shader that warms up after lighting waits for an unobstructed background") {
    reset();
    table.materials.front().program = 0;
    for (bool ready : {false, true}) {
        ++frame_number;
        glass_batch.composite_frame = frame_number - 1;
        pipeline.ready = ready;
        color = false;
        decide();
        color = true;
        decide();
        CHECK(suppressions == 0);
        CHECK(holds == 0);
    }
    CHECK(native_draws == 4);
    ++frame_number;
    glass_batch.composite_frame = frame_number - 1;
    color = false;
    decide();
    color = true;
    decide();
    CHECK(suppressions == 1);
    CHECK(holds == 1);
}

TEST_CASE("an ineligible native return draw never suppresses a prepass") {
    reset();
    glass_batch.composite_frame = frame_number - 6;
    SUBCASE("cannot queue") { defer = false; }
    SUBCASE("invalid tint") { table.materials.front().buffer = 3; tint_valid = false; }
    SUBCASE("missing pipeline") { pipeline.ready = false; }
    decide();
    glass_batch.composite_frame = frame_number++;
    color = false;
    decide();
    CHECK(suppressions == 0);
    CHECK(holds == 0);
}
TEST_CASE("an occlusion query rules out both deferred and inline replacements") {
    for (bool fade : {false, true}) {
        reset();
        glass_batch.composite_frame = texture_frame_no();
        decide(true, fade);
        CHECK(native_draws == 1);
        CHECK(holds == 0);
        CHECK(captures == 0);
        CHECK(replacements == 0);
    }
}
TEST_CASE("a shader writer keeps its native colour and depth behaviour") {
    for (int i = 0; i < 2; ++i) {
        reset();
        previous_binding();
        if (i) stock.stages[i].info.storage_buffers_descriptors.push_back({true});
        else stock.stages[i].info.stores_global_memory = true;
        CHECK(writes_memory(stock));
        decide();
        color = false;
        decide();
        CHECK(native_draws == 2);
        CHECK(holds == 0);
        CHECK(suppressions == 0);
    }
}
TEST_CASE("a writer switching in after a held prepass still recovers its native depth") {
    reset();
    previous_binding();
    color = false;
    decide();
    CHECK(suppressions == 1);
    color = true;
    stock.stages[1].info.stores_global_memory = true;
    decide();
    CHECK(native_draws == 2);
    CHECK(holds == 0);
    CHECK(repairs == 1);
    CHECK(glass_depth.pending == 0);
}
TEST_CASE("failed descriptor or scene preparation selects native before lighting") {
    reset();
    reserved = false;
    decide();
    CHECK(native_draws == 1);
    CHECK(holds == 0);
    CHECK(captures == 0);
}
TEST_CASE("a ready material waits for lighting without sampling an early image") {
    reset();
    decide();
    CHECK(holds == 1);
    CHECK(captures == 0);
    CHECK(native_draws == 0);
    // After acceptance neither the mod table nor a fresh allocation may
    // cause a late native draw. The prepared set and pipeline still work.
    available = reserved = false;
    glass_batch.active = &glass_batch.saved;
    glass_batch.replaying = true;
    decide(false, false, false);   // The hook was removed between admission and replay.
    CHECK(holds == 1);
    CHECK(captures == 1);
    CHECK(replacements == 1);
    CHECK(native_draws == 0);
}
TEST_CASE("a vertex shader with mutable inputs cannot be held") {
    reset();
    defer = false;
    decide();
    CHECK(holds == 0);
    CHECK(native_draws == 1);
}
}
