// A scene copy can outlive the queue that first used it.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/program_hooks.h"

namespace fixture {
using VkImageView = int;
using VkCommandBuffer = int;
struct nvn_tex { uint64_t gpu; struct { uint64_t size; } L; };
struct nvn_view {};
struct {
    bool gpu_ptr(uint64_t, uint64_t*) { return false; }
    uint64_t gpu_guest(uint64_t) { return 0; }
} mapping, *host = &mapping;
uint64_t texture_frame_no() { return 7; }
struct NvnState {
    struct { const nvn_tex* depth = nullptr; bool has_dview = false; nvn_view dview{}; } rt;
};
program_hooks::GlassDepth glass_depth;
struct Pending {
    NvnState state{};
    struct {
        program_hooks::GlassDepth::Mesh mesh{};
        program_hooks::Material material{};
    } ready;
};
struct Texture { uint64_t id; uint32_t width = 1280, height = 720; int samples = 1; } camera{123}, other{456};
constexpr int VK_SAMPLE_COUNT_1_BIT = 1, VK_FORMAT_D32_SFLOAT = 2;
struct Targets {
    Texture* color[1] = {&other};
    Texture* depth = &camera;
    uint32_t width = 1280, height = 720, depth_level = 0, depth_layer = 0;
    int samples = VK_SAMPLE_COUNT_1_BIT, depth_format = VK_FORMAT_D32_SFLOAT;
};
bool program_is_world_composite(uint64_t key) { return key == 11; }
struct GlassBatch {
    bool composited = false;
    uint64_t frame = 7, depth_id = other.id;
    uint32_t width = 1280, height = 720, depth_level = 0, depth_layer = 0;
    bool same_color(const Targets& at) const { return at.color[0] == &other; }
    std::vector<Pending> draws;
    bool replaying = false;
    nvn_tex color{}, depth{};
#include "cut/material_track.inc"
} glass_batch;
std::vector<int> invalidated;
namespace reactive {
void material_invalidate(VkImageView view) { invalidated.push_back(view); }
}
void glass_flush(VkCommandBuffer, const char*) { glass_batch.draws.clear(); }

struct Descriptor { bool is_written; uint32_t count; };
struct Stage {
    struct { std::vector<Descriptor> image_buffer_descriptors, image_descriptors; } info;
};
struct Program {
    std::atomic<bool> ready{true};
    bool failed = false;
    Stage stages[1];
};
uint32_t handle_of(const NvnState&, const Stage&, const Descriptor&, uint32_t i) { return i + 1; }
constexpr nvn_tex a{100, {8}}, b{200, {8}}, c{300, {8}};
bool texture_of(int h, nvn_tex* t, nvn_view*, bool*) {
    if (h > 2) return false;
    *t = h == 1 ? a : b;
    return true;
}
bool writes_memory(const Program&) { return true; }
void jobs_wait(const std::atomic<bool>&) { std::abort(); }
int st_waits = 0;
double st_wait_ms = 0;
#include "cut/material_writes.inc"
void dispatch(VkCommandBuffer cmd, const NvnState& s, const Program* cp) {
#include "cut/material_dispatch.inc"
}
void composite([[maybe_unused]] const NvnState& s, [[maybe_unused]] const Targets& at) {
    struct { uint64_t key; } world{11};
    const auto* cp = &world;
#include "cut/material_composite.inc"
}
void reset() {
    invalidated.clear();
    glass_batch = {};
    glass_batch.track(1, a);
    glass_batch.track(2, b);
}
}

TEST_CASE("water sees the replacement in both its background copy and its camera depth") {
    using namespace fixture;
    reset();
    glass_batch.color = a;
    glass_batch.depth = b;
    glass_batch.draws.resize(2);
    glass_depth = {};
    auto& ready = glass_batch.draws.back().ready;
    ready.mesh = {100, 200, 36, 16, 1280, 720, 0, 1};
    ready.material.index_hash = 42;
    glass_depth.pending_frame = texture_frame_no();
    glass_depth.held[glass_depth.pending++] = {ready.mesh, {camera.id, 0, 0}, ready.material.index_hash};
    NvnState s;
    s.rt.depth = &c;
    s.rt.has_dview = true;
    Targets at;
    bool verified = true;
    SUBCASE("same scene and verified camera") {}
    SUBCASE("an unrelated depth of the same size") { at.depth = &other; verified = false; }
    SUBCASE("without a pending write") { glass_depth.pending = 0; verified = false; }
    SUBCASE("a pending write to a different layer") { glass_depth.held[0].target.layer = 1; verified = false; }
    SUBCASE("a pending write for different geometry") { ready.mesh.vertices++; verified = false; }
    SUBCASE("a pending write for different index bytes") { ready.material.index_hash++; verified = false; }
    SUBCASE("a previous prepass") { glass_depth.pending_frame--; verified = false; }
    SUBCASE("a different scene") { at.color[0] = &camera; verified = false; }
    Texture different = camera;
    SUBCASE("a larger depth image") { different.width++; at.depth = &different; verified = false; }
    SUBCASE("a multisampled depth image") { different.samples = 4; at.depth = &different; verified = false; }
    SUBCASE("a different layer") { at.depth_layer = 1; verified = false; }
    SUBCASE("a different frame") { glass_batch.frame--; verified = false; }
    composite(s, at);
    REQUIRE(glass_pending());
    CHECK(glass_batch.depth.gpu == (verified ? c.gpu : b.gpu));
    CHECK(glass_batch.depth_id == (verified ? camera.id : other.id));
    for (auto& draw : glass_batch.draws) CHECK(draw.state.rt.has_dview == verified);
    // Reusing lighting depth starts the copy water will refract. Replaying
    // later loses submerged objects even when the camera depth is correct.
    glass_before_target(1, &b);
    CHECK_FALSE(glass_pending());
}

TEST_CASE("replay protects the camera depth as well as the original lighting allocation") {
    using namespace fixture;
    reset();
    glass_batch.color = a;
    glass_batch.depth = c;
    glass_batch.draws.emplace_back();
    glass_before_target(1, &c);
    CHECK_FALSE(glass_pending());
}

TEST_CASE("tracking a surviving scene twice leaves room for the next reservation") {
    using namespace fixture;
    reset();
    glass_before_target(1, &a);
    glass_batch.track(2, b);
    glass_batch.track(3, c);
    glass_before_target(1, &c);
    glass_before_target(1, &b);
    CHECK(invalidated == std::vector<int>{1, 3, 2});
}

TEST_CASE("shader writes invalidate both captured backgrounds even when the queue drains") {
    using namespace fixture;
    reset();
    Program p;
    p.stages[0].info.image_descriptors.push_back({true, 2});
    SUBCASE("queue drained before the dispatch") {}
    SUBCASE("the first descriptor flushes the last queued draw") {
        glass_batch.color = a;
        glass_batch.depth = c;
        glass_batch.draws.emplace_back();
    }
    dispatch(1, {}, &p);
    CHECK_FALSE(glass_pending());
    CHECK(invalidated == std::vector<int>{1, 2});
}

TEST_CASE("an unresolved image write cannot leave a previous snapshot usable") {
    using namespace fixture;
    reset();
    glass_before_target(1, &a);
    glass_before_target(1, &b);
    glass_batch.track(3, c);
    Program p;
    p.stages[0].info.image_buffer_descriptors.push_back({true, 3});
    dispatch(1, {}, &p);
    CHECK(invalidated == std::vector<int>{1, 2, 3});
}
