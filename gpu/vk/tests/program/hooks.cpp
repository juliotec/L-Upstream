// The mods' program hooks (gfx.programs, program_hooks.h; LsVkHost 72, CURVE and HISTORY 73): matching and patching run
// game-free; the ABI and the draw path's asks read in the source; gpu/vk names no game's program, tone map or shadow tweak.
#include "check.h"
#include "source_text.h"
#include <cmath>
#include <filesystem>
#include <map>
#include <regex>
#include <set>
#include "gpu/vk/program_hooks.h"
#include "gpu/vk/material_keys.h"
#include "gpu/vk/material_spirv.h"
#define T(...) CHECK((__VA_ARGS__))
using program_hooks::Bias;
using program_hooks::Targets;

GameTargetShape any_shape() { return {GAME_HOOK_ANY, GAME_HOOK_ANY, GAME_HOOK_ANY, 0, 0}; }

GameProgramHook hook(uint32_t kind, uint64_t program) {
    GameProgramHook h{};
    h.id = program ^ kind;
    h.kind = kind;
    h.program = program;
    h.shape = any_shape();
    h.factor = 1.0f;
    h.power = 1;
    return h;
}

const uint32_t kIdentity[4][4] = {{GAME_CURVE_ADD, 3, 3, 0}, {GAME_CURVE_MUL, 0, 3, 0}, {GAME_CURVE_MUL, 1, 3, 0},
                                  {GAME_CURVE_MUL, 2, 3, 0}};

GameProgramHook curve(const float* find, uint32_t finds, const uint32_t* ops, uint32_t n) {
    GameProgramHook h = hook(GAME_HOOK_CURVE, 0);
    h.id = 77;
    h.curve_find = find, h.curve_find_count = finds;
    h.curve_weights[0] = 0.3f, h.curve_weights[1] = 0.6f, h.curve_weights[2] = 0.1f;
    h.curve_ops = ops, h.curve_op_count = n;
    return h;
}

GameProgramHook constant(uint64_t program, uint32_t buffer, uint32_t word, float factor, int32_t power) {
    GameProgramHook h = hook(GAME_HOOK_CONSTANT, program);
    h.buffer = buffer, h.word = word, h.factor = factor, h.power = power;
    return h;
}

GameProgramHook history(uint64_t program, float weight, uint32_t radius, uint32_t channels) {
    GameProgramHook h = hook(GAME_HOOK_HISTORY, program);
    h.history_weight = weight, h.history_radius = radius, h.history_channels = channels;
    return h;
}

std::shared_ptr<const program_hooks::Table> table(const std::vector<GameProgramHook>& hooks, uint64_t gen = 1) {
    const GameProgramHookList l{gen, (uint32_t)hooks.size(), hooks.data()};
    return program_hooks::take(&l);
}

TEST_CASE("no list is an empty table") {
    T(program_hooks::take(nullptr)->empty());
    T(table({})->empty());
}

TEST_CASE("base colours are copied, a program's hooks are its layers, four at most, and a bad tint is refused") {
    auto h = hook(GAME_HOOK_BASE_COLOUR, 12);
    h.base_colour[0] = 0.5f, h.base_colour[11] = 0.75f;
    auto second = hook(GAME_HOOK_BASE_COLOUR, 12);
    second.base_colour[0] = 0.25f;
    const auto t = table({h, second});
    T(!t->empty() && t->base_colour(12, 0) && t->base_colour(12, 0)->layers == 2);
    T(t->base_colour(12, 0)->shape[0][8] == 0.75f && t->base_colour(12, 0)->colour[0] == 0.5f && t->base_colour(12, 0)->colour[3] == 0.25f);
    T(t->base_colour(12, 0)->colour[6] < 0);   // (a layer not made is off)
    T(!t->base_colour(13, 0));
    T(table({h, h, h, h, h})->refused.size() == 1 && table({h, h, h, h, h})->base_colour(12, 0)->layers == 4);
    // (a hook that names a draw count: those draws take its layers alone, the program's others the rest)
    auto hammer = hook(GAME_HOOK_BASE_COLOUR, 12);
    hammer.base_colour[0] = 0.125f, hammer.base_colour_draw = 900;
    const auto d = table({h, h, h, h, hammer});
    T(d->refused.empty() && d->base_colour(12, 900)->layers == 1 && d->base_colour(12, 900)->colour[0] == 0.125f);
    T(d->base_colour(12, 36)->layers == 4 && d->base_colour(12, 0)->layers == 4 && d->has_colour(12) && !d->has_colour(13));
    T(table({hammer})->base_colour(12, 900) && !table({hammer})->base_colour(12, 36));
    h.base_colour[11] = INFINITY;
    T(table({h, hook(GAME_HOOK_BASE_COLOUR, 0)})->refused.size() == 2);
}

TEST_CASE("a program or model whose layers are all cleared is drawn as the game draws it") {
    auto off = hook(GAME_HOOK_BASE_COLOUR, 12);
    off.base_colour[0] = -1;
    auto on = hook(GAME_HOOK_BASE_COLOUR, 12);
    on.base_colour[0] = 0.5f;
    T(!table({off, off})->base_colour(12, 0));
    T(table({off, on})->base_colour(12, 0)->layers == 2);   // (one of them on: all go, each at its own place)
    // (a cleared model takes no other hook's layers, and a cleared program leaves a model its own)
    auto model = off;
    model.base_colour_draw = 900;
    T(!table({on, model})->base_colour(12, 900) && table({on, model})->base_colour(12, 36));
    model.base_colour[0] = 0.25f;
    T(table({off, model})->base_colour(12, 900) && !table({off, model})->base_colour(12, 36));
    T(table({off})->has_colour(12));   // (still hooked: its draws are named in the log)
}

TEST_CASE("a colour that changes on every present makes its variant once") {
    auto a = hook(GAME_HOOK_BASE_COLOUR, 12), b = hook(GAME_HOOK_BASE_COLOUR, 5), off = hook(GAME_HOOK_BASE_COLOUR, 20);
    a.base_colour[0] = b.base_colour[0] = 0.5f, off.base_colour[0] = -1;
    std::map<uint64_t, int> asked;
    bool loaded = false;   // (whether program 5 is: until it is, its variant cannot be made)
    program_hooks::WarmList warm;
    const auto present = [&](const std::shared_ptr<const program_hooks::Table>& t) {
        warm.take(t.get());
        warm.step(*t, [&](const program_hooks::Table::Colour& c) { return asked[c.program]++, c.program != 5 || loaded; });
    };
    for (int i = 0; i < 60; i++) a.base_colour[0] = 0.01f * (i + 1), present(table({a, b, off}));
    T(asked[12] == 1);   // (made at the first look, and never asked for again)
    T(asked[5] == 2);    // (not to be had yet: a look every 30 presents)
    T(!asked.count(20));   // (nothing to show)
    loaded = true;
    for (int i = 0; i < 60; i++) present(table({a, b, off}));
    T(asked[5] == 3);
    a.base_colour[3] += 0.1f;   // (another band: another shape, looked for at once)
    present(table({a, b, off}));
    T(asked[12] == 2);
    warm.take(nullptr);
    present(table({a}));
    T(asked[12] == 3);
}

TEST_CASE("many colour programs, listed out of order, are each found with their own layers") {
    // (the table is searched by program: a list of several programs in any order, each program's draws apart)
    std::vector<GameProgramHook> hooks;
    for (uint64_t program : {900u, 5u, 70000u, 12u, 3u}) {
        auto h = hook(GAME_HOOK_BASE_COLOUR, program);
        h.base_colour[0] = float(program) / 100000.0f;
        hooks.push_back(h);
        h.base_colour_draw = 77;
        h.base_colour[0] = float(program) / 100000.0f + 0.5f;
        hooks.push_back(h);
    }
    const auto t = table(hooks);
    for (uint64_t program : {900u, 5u, 70000u, 12u, 3u}) {
        T(t->has_colour(program));
        T(t->base_colour(program, 0)->layers == 1 && t->base_colour(program, 0)->colour[0] == float(program) / 100000.0f);
        T(t->base_colour(program, 77)->colour[0] == float(program) / 100000.0f + 0.5f);
        T(t->base_colour(program, 78)->colour[0] == float(program) / 100000.0f);
    }
    for (uint64_t other : {0u, 4u, 13u, 901u, 70001u}) T(!t->has_colour(other) && !t->base_colour(other, 0));
}

// Tiny constant material. The renderer must own validated bytes even if
// a mod releases its handle while the worker is preparing a pipeline.
static std::vector<uint32_t> constant_material(bool params = false, int extra_offset = -1) {
    using namespace rt_refl_spirv::detail;
    std::vector<uint32_t> data{kMagic, 0x10000, 0, 10, 0};
    Out o{data};
    o.op(OpCapability, {1});
    o.op(OpMemoryModel, {0, 1});
    o.op(OpEntryPoint, {kFragment, 1, 0x6e69616d, 0, 5});
    o.op(OpExecutionMode, {1, 7});
    o.op(OpDecorate, {5, 30, 0});
    if (params) {
        data[3] = 13;
        o.op(OpDecorate, {10, 2}); // Block
        o.op(OpDecorate, {12, 34, 1}); // DescriptorSet
        o.op(OpDecorate, {12, 33, 1}); // Binding
        for (uint32_t m = 0; m < 13; ++m) o.op(OpMemberDecorate, {10, m, 35, m * 16});
        if (extra_offset >= 0) o.op(OpMemberDecorate, {10, uint32_t(extra_offset), 35, 0});
    }
    o.op(OpTypeVoid, {2});
    o.op(OpTypeFloat, {3, 32});
    o.op(OpTypeVector, {4, 3, 4});
    if (params) {
        o.op(OpTypeStruct, {10, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4});
        o.op(OpTypePointer, {11, 2, 10});
        o.op(OpVariable, {11, 12, 2});
    }
    o.op(OpTypePointer, {6, 3, 4});
    o.op(OpVariable, {6, 5, 3});
    o.op(OpTypeFunction, {7, 2});
    o.op(OpConstantNull, {4, 8});
    o.op(OpFunction, {2, 1, 0, 7});
    o.op(OpLabel, {9});
    o.op(OpStore, {5, 8});
    o.op(OpReturn, {});
    o.op(OpFunctionEnd, {});
    return data;
}

TEST_CASE("a material has exactly one offset for each of its thirteen members") {
    const auto accepted = [](const std::vector<uint32_t>& code) {
        FxShaderInfo info{};
        return material_spirv_check(code.data(), code.size(), &info, nullptr, 0) != 0;
    };
    REQUIRE(accepted(constant_material(true)));
    CHECK_FALSE(accepted(constant_material(true, 0)));  // even a repeat of the correct offset
    CHECK_FALSE(accepted(constant_material(true, 13))); // no fourteenth member
}

static GameProgramHook material_hook(uint64_t program, uint32_t indices) {
    static const auto code = constant_material();
    auto h = hook(GAME_HOOK_MATERIAL, program);
    h.material_spirv = code.data();
    h.material_words = uint32_t(code.size());
    h.material_indices = indices;
    return h;
}

static GameProgramHook preload_hook(uint64_t program) {
    auto h = material_hook(program, 0);
    h.kind = GAME_HOOK_MATERIAL_PRELOAD;
    return h;
}

static bool zero_indices(uint64_t, void* dst, size_t n) {
    std::memset(dst, 0, n);
    return true;
}

static uint64_t owner(program_hooks::GlassDepth& depth, const program_hooks::GlassDepth::Mesh& mesh,
                      const program_hooks::Table& active, uint64_t frame) {
    return depth.suppress(mesh, active, frame, {1, 0, 0}, zero_indices);
}

TEST_CASE("a preload owns validated shader code but never publishes a draw hook") {
    auto h = preload_hook(17);
    auto code = constant_material();
    h.material_spirv = code.data();
    const auto t = table({h, h});
    CHECK(t->empty());
    CHECK(t->refused.empty());
    CHECK(t->materials.empty());
    CHECK_FALSE(t->material(17, 0));
    CHECK_FALSE(t->material(17, 36));
    REQUIRE(t->material_preloads.size() == 2);
    CHECK(t->material_preloads[0].words == t->material_preloads[1].words);
    code[0] = 0;
    CHECK(*t->material_preloads[0].words == constant_material());
    CHECK(table({h})->refused.size() == 1);
    auto malformed = preload_hook(0);
    CHECK(table({malformed})->refused.size() == 1);
    malformed.program = 17;
    malformed.material_indices = 36;
    CHECK(table({malformed})->refused.size() == 1);
    malformed.material_indices = 0;
    malformed.material_spirv = nullptr;
    CHECK(table({malformed})->refused.size() == 1);

    program_hooks::GlassDepth depth;
    const program_hooks::GlassDepth::Mesh mesh{1024, 2048, 36, 24, 3440, 1440, 0, 1};
    const uint16_t indices[36]{};
    const auto hash = program_hooks::hash_on(indices, sizeof indices, program_hooks::hash_start);
    depth.remember(mesh, 17, 100, hash);
    CHECK(owner(depth, mesh, *t, 101) == 0);
    auto replacement = material_hook(17, 36);
    replacement.material_hash = hash;
    replacement.material_stride = mesh.stride;
    const GameProgramHookList l{2, 1, &replacement};
    const auto enabled = program_hooks::take(&l, t.get());
    REQUIRE(enabled->material(17, 36));
    CHECK(enabled->material(17, 36)->words == t->material_preloads[0].words);
    CHECK(owner(depth, mesh, *enabled, 101) == 17);
}

TEST_CASE("preloads have an independent limit from material replacements") {
    std::vector<GameProgramHook> hooks(65, preload_hook(17));
    for (uint32_t count = 3; count < 68; ++count) hooks.push_back(material_hook(17, count));
    const auto t = table(hooks);
    CHECK(t->material_preloads.size() == 64);
    CHECK(t->materials.size() == 64);
    CHECK(t->refused.size() == 2);
}

TEST_CASE("preloads and keyed replacements share work across generations until the last release") {
    using lsvk::material_keys::Preloads;
    Preloads requests;
    std::vector<Preloads::Ticket> jobs;
    const auto submit = [&](const auto& k, auto ticket) {
        CHECK(k.program == 17);
        jobs.push_back(ticket);
    };
    auto h = preload_hook(17);
    auto body = material_hook(17, 36);
    auto mesh = material_hook(0, 12);
    mesh.material_hash = 9;
    mesh.material_stride = 16;
    requests.update(*table({h, h, body, material_hook(17, 12), mesh}));
    CHECK(requests.poll(0, submit) == 30);
    REQUIRE(jobs.size() == 1);
    body.material_params[1] = 0.6f;
    requests.update(*table({body}, 2));
    CHECK(requests.poll(30, submit) == 60); // worker still busy
    REQUIRE(jobs.size() == 1);
    CHECK_FALSE(jobs.front().expired());
    Preloads::finish(jobs.front(), false);
    requests.update(*table({h}, 3));
    CHECK(requests.poll(60, submit) == UINT64_MAX);
    CHECK(jobs.size() == 1);
    requests.update(*table({mesh}, 4));
    CHECK(jobs.front().expired());
    CHECK(requests.poll(61, submit) == UINT64_MAX);

    requests.update(*table({h}, 5));
    CHECK(requests.poll(70, submit) == 100);
    REQUIRE(jobs.size() == 2);
    requests.update(*table({}, 6));
    CHECK(jobs.back().expired());
    Preloads::finish(jobs.back(), true);
    CHECK(requests.poll(100, submit) == UINT64_MAX);
}

TEST_CASE("an empty cache retries only three times even with changing parameters") {
    using lsvk::material_keys::Preloads;
    Preloads requests;
    unsigned queued = 0;
    Preloads::Ticket job;
    const auto submit = [&](const auto&, auto ticket) { job = ticket; ++queued; };
    requests.update(*table({preload_hook(17)}));
    CHECK(requests.poll(0, submit) == 30);
    Preloads::finish(job, true);
    requests.update(*table({material_hook(17, 36)}, 2));
    CHECK(requests.poll(29, submit) == 30);
    CHECK(requests.poll(30, submit) == 150);
    Preloads::finish(job, true);
    CHECK(requests.poll(150, submit) == 750);
    Preloads::finish(job, true);
    CHECK(requests.poll(750, submit) == UINT64_MAX);
    Preloads::finish(job, true);
    CHECK(requests.poll(4096, submit) == UINT64_MAX);
    CHECK(queued == 4);
}

TEST_CASE("a material owns its shader and selectors, not a game's sampler") {
    auto h = material_hook(17, 36);
    h.material_params[1] = 0.6f;
    h.buffer = 5;
    h.word = 16381;
    const auto t = table({h, h});
    REQUIRE(t->materials.size() == 1);
    CHECK(t->refused.size() == 1);
    REQUIRE(t->material(17, 36));
    CHECK(t->material(17, 36)->params[1] == 0.6f);
    CHECK_FALSE(t->material(18, 36));
    CHECK_FALSE(t->material(17, 12));
    auto other = material_hook(17, 12);
    auto both = table({h, other});
    REQUIRE(both->materials.size() == 2);
    CHECK(both->materials[0].words == both->materials[1].words);
    h.material_params[1] = 0;
    GameProgramHookList l{2, 1, &h};
    auto changed = program_hooks::take(&l, t.get());
    REQUIRE(changed->materials.size() == 1);
    CHECK(changed->materials[0].words == t->materials[0].words);
    CHECK(changed->materials[0].params[1] == 0);
    h.word++;
    CHECK(table({h})->empty());
    h.word = 0;
    h.material_params[0] = std::nanf("");
    CHECK(table({h})->empty());
    h.material_params[0] = 0;
    h.material_words--;
    CHECK(table({h})->empty());
    h.material_words++;
    h.program = 0;
    CHECK(table({h})->empty());
    h.material_hash = 42;
    CHECK(table({h})->empty());
    h.material_stride = 16;
    auto mesh = table({h});
    REQUIRE(mesh->material(7, 36));
    CHECK(mesh->material(7, 36)->matches(36, 16, 1));
    CHECK_FALSE(mesh->material(7, 36)->matches(36, 20, 1));
    CHECK_FALSE(mesh->material(7, 36)->matches(36, 16, 2));
}

TEST_CASE("depth suppression verifies live indices and repairs only the matching depth subresource once") {
    using namespace program_hooks;
    uint16_t data[] = {0, 1, 2, 0, 2, 3};
    auto h = material_hook(17, 6);
    h.material_stride = 24;
    h.material_hash = hash_on(data, sizeof data, hash_start);
    const auto t = table({h});
    GlassDepth depth;
    const GlassDepth::Mesh m{4096, 8192, 6, 24, 1920, 1080, 0, 1};
    const GlassDepth::Target target{7, 0, 0};
    auto read = [&](uint64_t address, void* dst, size_t n) {
        if (address != m.indices || n != sizeof data) return false;
        std::memcpy(dst, data, n);
        return true;
    };
    const auto* matched = t->material(17, m.count);
    REQUIRE(matched);
    depth.remember(m, 17, 10, h.material_hash);
    const auto unreadable = [](uint64_t, void*, size_t) { return false; };
    CHECK_FALSE(depth.take_held(m, matched, 10, target, read));
    CHECK_FALSE(depth.suppress(m, *t, 11, target, unreadable));
    data[3] = 1;
    CHECK(depth.suppress(m, *t, 11, target, read) == 0);
    CHECK_FALSE(depth.take_held(m, matched, 11, target, read));
    data[3] = 0;
    CHECK(depth.suppress(m, *t, 11, target, read) == 17);
    CHECK_FALSE(depth.take_held(m, matched, 12, target, read));
    CHECK_FALSE(depth.take_held(m, matched, 11, {7, 0, 1}, read));
    CHECK_FALSE(depth.take_held(m, matched, 11, {8, 0, 0}, read));
    CHECK_FALSE(depth.take_held(m, nullptr, 11, target, unreadable));
    auto other = *matched;
    other.index_hash ^= 1;
    CHECK_FALSE(depth.take_held(m, &other, 11, target, read));
    CHECK(depth.take_held(m, matched, 11, target, unreadable)); // already verified by color selection
    CHECK_FALSE(depth.take_held(m, matched, 11, target, read));
}

TEST_CASE("unhashed and unselected fades preserve depth even when the game changes programs") {
    using namespace program_hooks;
    const GlassDepth::Mesh mesh{1024, 2048, 3, 24, 1920, 1080, 0, 1};
    const GlassDepth::Target target{7, 0, 0};
    uint16_t data[]{0, 1, 2};
    const auto hash = hash_on(data, sizeof data, hash_start);
    unsigned reads = 0;
    const auto read = [&](uint64_t address, void* dst, size_t n) {
        ++reads;
        if (address != mesh.indices || n != sizeof data) return false;
        std::memcpy(dst, data, n);
        return true;
    };
    auto body = material_hook(17, mesh.count);
    auto fade = material_hook(18, mesh.count);
    fade.id++;
    fade.material_flags = 1;
    const auto generic = table({body, fade});
    GlassDepth depth;
    depth.remember(mesh, 17, 9, 0);
    CHECK_FALSE(depth.suppress(mesh, *generic, 10, target, read));
    CHECK_FALSE(depth.take_held(mesh, generic->material(18, mesh.count), 10, target, read));
    CHECK_FALSE(depth.take_held(mesh, nullptr, 10, target, read));
    CHECK(reads == 0);

    // Prior opaque draws used a hash. The current program either has no
    // hook at all or uses an unhashed hook whose pipeline can be cold.
    body.material_stride = mesh.stride;
    body.material_hash = hash;
    const auto hooks = table({body, fade});
    REQUIRE(hooks->material(18, mesh.count));
    REQUIRE_FALSE(hooks->material(19, mesh.count));
    depth.remember(mesh, 17, 10, hash);
    for (unsigned program : {18u, 19u}) {
        const auto* selected = hooks->material(program, mesh.count);
        REQUIRE(depth.suppress(mesh, *hooks, 11, target, read) == 17);
        data[1] = 2;
        CHECK_FALSE(depth.take_held(mesh, selected, 11, target, read));
        data[1] = 1;
        CHECK(depth.take_held(mesh, selected, 11, target, read));
        const auto before = reads;
        CHECK_FALSE(depth.take_held(mesh, selected, 11, target, read));
        CHECK(reads == before);
    }
}

TEST_CASE("each instance of a shared mesh retains its own depth write through a fade") {
    using namespace program_hooks;
    GlassDepth depth;
    const GlassDepth::Mesh mesh{1024, 2048, 3, 24, 1920, 1080, 0, 1};
    const GlassDepth::Target a{7, 0, 0}, b{7, 1, 0};
    const uint16_t data[]{0, 1, 2};
    auto body = material_hook(17, 3);
    body.material_stride = 24;
    const auto hash = body.material_hash = hash_on(data, sizeof data, hash_start);
    auto fade = body;
    fade.id++;
    fade.program = 18;
    fade.material_flags = 1;
    const auto active = table({body, fade});
    const auto* opaque = active->material(17, mesh.count);
    REQUIRE(opaque);
    const auto* fading = active->material(18, mesh.count);
    REQUIRE(fading);
    auto read = [&](uint64_t address, void* dst, size_t n) {
        if (address != mesh.indices || n != sizeof data) return false;
        std::memcpy(dst, data, n);
        return true;
    };
    depth.remember(mesh, 17, 9, hash);
    REQUIRE(depth.suppress(mesh, *active, 10, a, read) == 17);
    REQUIRE(depth.suppress(mesh, *active, 10, b, read) == 17);
    REQUIRE(depth.suppress(mesh, *active, 10, a, read) == 17);
    CHECK(depth.take_held(mesh, fading, 10, a, read));
    CHECK(depth.take_held(mesh, opaque, 10, a, read));
    CHECK_FALSE(depth.take_held(mesh, opaque, 10, a, read));
    CHECK(depth.take_held(mesh, fading, 10, b, read));
    CHECK_FALSE(depth.take_held(mesh, fading, 10, b, read));
    // At capacity, leave subsequent prepasses intact. The next frame starts empty.
    for (unsigned i = 0; i < 128; ++i) REQUIRE(depth.suppress(mesh, *active, 10, a, read) == 17);
    CHECK_FALSE(depth.suppress(mesh, *active, 10, a, read));
    CHECK_FALSE(depth.take_held(mesh, opaque, 11, a, read));
    CHECK(depth.suppress(mesh, *active, 11, a, read) == 17);
    CHECK(depth.take_held(mesh, fading, 11, a, read));
    CHECK_FALSE(depth.take_held(mesh, opaque, 11, a, read));
}

TEST_CASE("a failed material bind leaves the queued attachment and view untouched") {
    struct Attachment {
        int depth, depth_view;
        unsigned depth_level, depth_layer;
        uint64_t rt_serial;
    };
    const Attachment water{8, 2, 1, 3, 5};
    Attachment original{7, 1, 0, 0, 4};
    program_hooks::GlassDepth::select_attachment(original, &water, false);
    CHECK(original.depth == 7);
    CHECK(original.depth_view == 1);
    CHECK(original.depth_level == 0);
    CHECK(original.depth_layer == 0);
    CHECK(original.rt_serial == 4);
    program_hooks::GlassDepth::select_attachment(original, &water, true);
    CHECK(original.depth == 8);
    CHECK(original.depth_view == 2);
    CHECK(original.depth_level == 1);
    CHECK(original.depth_layer == 3);
    CHECK(original.rt_serial == ~0ull);
}

TEST_CASE("camera depth matches only recent draws whose material is still enabled") {
    auto body = material_hook(17, 96);
    const uint16_t indices[96]{};
    body.material_stride = 24;
    body.material_hash = program_hooks::hash_on(indices, sizeof indices, program_hooks::hash_start);
    auto metals = body;
    metals.id++;
    metals.program = 18;
    const auto both = table({body, metals});
    const auto one = table({body});
    const auto none = table({});
    using Mesh = program_hooks::GlassDepth::Mesh;
    program_hooks::GlassDepth pass;
    const Mesh a{1024, 2048, 96, 24, 3440, 1440, 0, 1};
    const Mesh b{4096, 8192, 96, 24, 3440, 1440, 0, 1};
    CHECK(owner(pass, a,*both,100) == 0);
    pass.remember(a,17,100,body.material_hash);
    pass.remember(b,18,100,body.material_hash);
    CHECK(owner(pass, a,*both,101) == 17);
    CHECK(owner(pass, b,*both,101) == 18);
    CHECK(pass.take_held(a, both->material(17, a.count), 101, {1, 0, 0}, zero_indices));
    CHECK(owner(pass, b,*one,101) == 0);
    CHECK(owner(pass, a,*none,101) == 0);
    CHECK(owner(pass, a,*both,99) == 0);
    CHECK(owner(pass, a,*both,103) == 0);
    auto no = [&](Mesh mesh) { CHECK(owner(pass, mesh,*both,101) == 0); };
    auto other = a;
    other.vertices++; no(other);
    other = a; other.indices++; no(other);
    other = a; other.stride++; no(other);
    other = a; other.count = 312; no(other);
    other = a; other.type++; no(other);
    other = a; other.base++; no(other);
    other = a; other.width--; no(other);
    other = a; other.height--; no(other);
    other = a; other.width = other.height = 128;
    pass.remember(other,17,101,body.material_hash); no(other);
    other = a; other.vertices = 0;
    pass.remember(other,17,101,body.material_hash); no(other);
    pass.remember(a,17,102,body.material_hash);
    CHECK(owner(pass, a,*both,103) == 17);
    CHECK(owner(pass, b,*both,103) == 0);
    body.material_indices = 312;
    CHECK(owner(pass, a,*table({body}),103) == 0);
}

TEST_CASE("the original vertex transform can relay position without overwriting a varying") {
    using namespace rt_refl_spirv::detail;
    const auto stage = [](bool vertex, uint32_t loc) {
        material_spirv::Words data{kMagic, 0x10600, 0, 100, 0};
        Out o{data};
        o.op(OpEntryPoint, {vertex ? 0u : kFragment, 1, 0});
        o.op(OpDecorate, {9, 30, 0});
        o.op(OpDecorate, {10, 30, loc});
        o.op(OpTypeFloat, {2, 32});
        o.op(OpTypeVector, {3, 2, 4});
        o.op(OpTypePointer, {4, 1, 3});
        o.op(OpTypePointer, {5, 3, 3});
        o.op(OpVariable, {vertex ? 4u : 5u, 9, vertex ? 1u : 3u});
        o.op(OpVariable, {vertex ? 5u : 4u, 10, vertex ? 3u : 1u});
        o.op(OpFunction, {11, 1, 0, 12});
        o.op(OpLabel, {13});
        o.op(OpReturn, {});
        o.op(OpFunctionEnd, {});
        return data;
    };
    auto vs = stage(true, 3);
    const auto initial = vs, fs = stage(false, 3);
    CHECK_FALSE(material_spirv::prepare(vs, stage(false, 4)));
    auto occupied = stage(true, 8);
    CHECK_FALSE(material_spirv::prepare(occupied, stage(false, 8)));
    auto kill = fs;
    Out{kill}.op(OpKill, {});
    CHECK_FALSE(material_spirv::prepare(vs, kill));
    CHECK(vs == initial);
    REQUIRE(material_spirv::prepare(vs, fs));
    CHECK(vs[3] == 102);
    const auto once = vs;
    CHECK_FALSE(material_spirv::prepare(vs, fs));
    CHECK(vs == once);
}

TEST_CASE("draw skips follow the current hooks") {
    const auto t = table({hook(GAME_HOOK_SKIP_DRAWS, 20), hook(GAME_HOOK_SKIP_DRAWS, 10),
                          hook(GAME_HOOK_SKIP_DRAWS, 20), hook(GAME_HOOK_SKIP_DRAWS, 0)});
    T(!t->empty());
    T(t->skipped_draws == std::vector<uint64_t>{10, 20});
    T(t->skips_draws(10) && t->skips_draws(20) && !t->skips_draws(15));
    T(t->refused.size() == 1);
    const auto next = table({hook(GAME_HOOK_SKIP_DRAWS, 20)}, 2);
    T(!next->skips_draws(10) && next->skips_draws(20));
}

TEST_CASE("a constant word is scaled where it is positive") {
    constexpr uint64_t radius = 0x1111, fade = 0x2222, other = 0x3333;
    const auto t = table({constant(radius, 3, 75, 4.0f, 1), constant(fade, 3, 46, 4.0f, -1), constant(fade, 3, 47, 4.0f, -1)});
    T(t->has_constants(radius, 3, 400) && t->has_constants(fade, 3, 400) && !t->has_constants(other, 3, 400));
    T(!t->has_constants(radius, 4, 400));
    T(!t->has_constants(radius, 3, 75 * sizeof(float)));
    T(t->has_constants(radius, 3, 76 * sizeof(float)));
    T(t->has_constants(fade, 3, 47 * sizeof(float)));
    for (uint64_t key : {radius, fade, other}) {
        float data[100];
        for (float& v : data) v = 12.0f;
        int told = 0;
        const int n = t->patch(key, 3, data, sizeof data, [&](uint32_t, float, float) { told++; });
        for (unsigned i = 0; i < 100; i++) {
            const float want = key == radius && i == 75 ? 48.0f : key == fade && (i == 46 || i == 47) ? 3.0f : 12.0f;
            T(data[i] == want);
        }
        T(n == told && n == (key == radius ? 1 : key == fade ? 2 : 0));
    }
    float data[100] = {};
    data[46] = -4.0f, data[47] = 8.0f, data[75] = 8.0f;
    auto never = [](uint32_t, float, float) { FAIL(""); };
    T(t->patch(radius, 4, data, sizeof data, never) == 0);
    T(t->patch(fade, 3, data, 47 * sizeof(float), never) == 0);
    T(data[46] == -4.0f && data[47] == 8.0f && data[75] == 8.0f);
    data[75] = INFINITY;
    T(t->patch(radius, 3, data, sizeof data, never) == 0);
}

TEST_CASE("the flower update keeps its 60 Hz blend on short frames, even as the frame rate changes") {
    constexpr uint64_t flowers = 7, other = 8;
    constexpr float blend = 1.0f - 0.866f;
    const auto t = table({constant(flowers, 3, 42, blend, 0)});
    for (float fps : {60.f, 90.f, 97.f, 120.f, 144.f, 240.f, 30.f, 60.f}) {
        float data[44] = {};
        const float step = 60.f / fps;
        const float original = data[42] = 1.f - std::pow(0.866f, step);
        const float damping = data[43] = std::pow(0.99f, step);
        const auto patch = [&](uint64_t key) {
            return t->patch(key, 3, data, sizeof data, [](uint32_t, float, float) {});
        };
        T(patch(other) == 0 && data[42] == original);
        T(patch(flowers) == (fps > 60.f ? 1 : 0));
        T(data[42] == (fps > 60.f ? blend : original));
        T(data[43] == damping);
        T(patch(flowers) == 0);
    }
}

TEST_CASE("two hooks on a word both apply in order") {
    const auto t = table({constant(7, 5, 2, 2.0f, 1), constant(7, 5, 2, 3.0f, 1)});
    float data[4] = {1, 1, 1, 1};
    T(t->patch(7, 5, data, sizeof data, [](uint32_t, float, float) {}) == 2);
    T(data[2] == 6.0f);
}

TEST_CASE("bad hooks are refused with a reason") {
    GameProgramHook nan_bias = hook(GAME_HOOK_PIPELINE, 9);
    nan_bias.bias_constant = NAN;
    const float find[2] = {2.5f, 0.5f};
    const uint32_t early[3][4] = {{GAME_CURVE_ADD, 0, 6, 0}, {GAME_CURVE_IMM, 0, 0, 0}, {GAME_CURVE_IMM, 0, 0, 0}};
    const uint32_t typed[3][4] = {{GAME_CURVE_GT, 0, 1, 0}, {GAME_CURVE_ADD, 5, 0, 0}, {GAME_CURVE_IMM, 0, 0, 0}};
    const uint32_t unknown[3][4] = {{99, 0, 0, 0}, {GAME_CURVE_IMM, 0, 0, 0}, {GAME_CURVE_IMM, 0, 0, 0}};
    const uint32_t bool_out[3][4] = {{GAME_CURVE_IMM, 0, 0, 0}, {GAME_CURVE_IMM, 0, 0, 0}, {GAME_CURVE_LT, 0, 1, 0}};
    const auto bad_curve = [&](const uint32_t (*ops)[4], uint32_t n, uint32_t finds = 2, float w1 = 0.6f) {
        GameProgramHook h = curve(&find[0], finds, &ops[0][0], n);
        h.curve_weights[1] = w1;
        return h;
    };
    const std::vector<GameProgramHook> bad = {
        hook(GAME_HOOK_WATCH, 0),             // no program
        constant(9, 2, 0, 2.0f, 1),           // a driver bank, not a uniform buffer
        constant(9, 19, 0, 2.0f, 1),          // past the 16 uniform buffers
        constant(9, 3, 16384, 2.0f, 1),       // past 64 KiB
        constant(9, 3, 0, 0.0f, 1),           // factor 0
        constant(9, 3, 0, 1e9f, 1),           // factor out of range
        constant(9, 3, 0, 2.0f, 2),           // power neither 1 nor -1
        nan_bias,
        bad_curve(early, 3), bad_curve(typed, 3), bad_curve(unknown, 3), bad_curve(bool_out, 3),
        bad_curve(early, 2),                  // fewer than three operations
        bad_curve(kIdentity, 4, 1),           // one constant to find
        bad_curve(kIdentity, 4, 2, 0.3f),     // two channels' weights the same
        hook(99, 9),                          // unknown kind
        history(0, 0.5f, 0, 0xF),             // no program
        history(9, 0.0f, 0, 0xF),             // weight 0
        history(9, 0.96f, 0, 0xF),            // weight past 0.95
        history(9, NAN, 0, 0xF),              // weight not a number
        history(9, 0.5f, 5, 0xF),             // radius past 4
        history(9, 0.5f, 0, 0),               // no channel
        history(9, 0.5f, 0, 0x10),            // a channel past A
    };
    for (const GameProgramHook& h : bad) T(program_hooks::refuse(h) != nullptr);
    const auto t = table(bad);
    T(t->empty());
    T(t->refused.size() == bad.size());
}

TEST_CASE("watched programs are sorted once") {
    const auto t = table({hook(GAME_HOOK_WATCH, 30), hook(GAME_HOOK_WATCH, 10), hook(GAME_HOOK_WATCH, 30)});
    T((t->watched == std::vector<uint64_t>{10, 30}));
    T(t->is_watched(10) && t->is_watched(30) && !t->is_watched(20));
}

TEST_CASE("depth bias by program and by shape") {
    GameProgramHook by_prog = hook(GAME_HOOK_PIPELINE, 0xabc);
    by_prog.bias_constant = 3, by_prog.bias_slope = 4;
    GameProgramHook square_small = hook(GAME_HOOK_PIPELINE, 0);   // (the characters' maps: square, depth only, up to 768)
    square_small.by_shape = 1;
    square_small.shape = {0, 1, 1, 0, 768};
    square_small.bias_constant = 250000;
    GameProgramHook replace = hook(GAME_HOOK_PIPELINE, 0xdef);
    replace.bias_replace = 1;   // (no bias at all for it)
    const auto t = table({by_prog, square_small, replace});
    const Targets map512{0, true, 512, 512}, map2048{0, true, 2048, 2048}, scene{1, true, 1920, 1080};
    Bias b{1, 0, 1, true};
    T(t->bias(0xabc, scene, b));
    T(b.constant == 4 && b.slope == 5 && b.on);
    b = {};
    T(t->bias(0x123, map512, b));
    T(b.constant == 250000 && b.slope == 0 && b.on);
    b = {};
    T(!t->bias(0x123, map2048, b) && !b.on);
    b = {};
    T(t->bias(0xabc, map512, b));   // (both: the program's, then the shape's)
    T(b.constant == 250003 && b.slope == 4);
    b = {5, 1, 5, true};
    T(t->bias(0xdef, scene, b));
    T(!b.on && b.constant == 0 && b.slope == 0 && b.clamp == 0);
}

TEST_CASE("shape bias hooks leave programs to the packed state") {
    GameProgramHook shape = hook(GAME_HOOK_PIPELINE, 0);
    shape.by_shape = 1, shape.shape = {0, 1, 1, 769, 0}, shape.bias_constant = 3;
    T(!table({shape})->pipelines_by_program);   // (vk_draw.cpp's fast path holds: the shape is in its packed state)
    T(table({shape, hook(GAME_HOOK_PIPELINE, 0xabc)})->pipelines_by_program);
    GameProgramHook chars = shape, sun = shape;
    chars.shape = {0, 1, 1, 0, 768}, chars.bias_constant = 250000;
    sun.shape = {0, 1, 1, 4097, 0}, sun.bias_constant = 3, sun.bias_slope = 4;
    const auto t = table({chars, sun});
    for (uint32_t side : {256u, 512u, 768u, 769u, 2048u, 4096u, 4097u, 5120u}) {
        Bias b{};
        const bool hit = t->bias(1, {0, true, side, side}, b);
        T(hit == (side <= 768 || side > 4096));
        if (side <= 768) T(b.constant == 250000 && b.slope == 0);
        if (side > 4096) T(b.constant == 3 && b.slope == 4);   // (once: never the characters' too)
    }
    Bias b{};
    T(!t->bias(1, {1, true, 512, 512}, b));   // (a colour target: no shadow map)
    T(!t->bias(1, {0, true, 512, 256}, b));   // (not square)
}

TEST_CASE("one history a program with its options") {
    const auto t = table({history(0x77, 0.85f, 0, 0x6), history(0x77, 0.5f, 2, 0xF), history(0x88, 0.95f, 4, 0x1)});
    T(t->histories.size() == 2 && t->refused.size() == 1);
    T(!t->empty());
    const program_hooks::History* h = t->history(0x77);
    T(h && h->weight == 0.85f && h->radius == 0 && h->channels == 0x6);   // (the first in the list's order)
    h = t->history(0x88);
    T(h && h->weight == 0.95f && h->radius == 4 && h->channels == 0x1);
    T(!t->history(0x99));
}

TEST_CASE("shapes match field by field") {
    GameTargetShape s = any_shape();
    T(program_hooks::shape_matches(s, {3, false, 10, 20}));
    s.colors = 0;
    T(!program_hooks::shape_matches(s, {1, true, 10, 10}));
    s = any_shape(), s.depth = 0;
    T(!program_hooks::shape_matches(s, {0, true, 10, 10}) && program_hooks::shape_matches(s, {0, false, 10, 10}));
    s = any_shape(), s.square = 0;
    T(!program_hooks::shape_matches(s, {0, true, 10, 10}) && program_hooks::shape_matches(s, {0, true, 10, 11}));
    s = any_shape(), s.min_side = 769;
    T(!program_hooks::shape_matches(s, {0, true, 768, 768}) && program_hooks::shape_matches(s, {0, true, 769, 769}));
}

TEST_CASE("a large shader does not match a curve without its constants") {
    const float find[] = {2.5f, 0.5f, 7.25f};
    const auto t = table({curve(find, 3, &kIdentity[0][0], 4)});
    std::vector<uint8_t> code(64 * 1024 + 3);
    uint32_t word = 1;
    for (size_t i = 0; i + sizeof word <= code.size(); i += sizeof word) {
        word = word * 1664525u + 1013904223u;
        std::memcpy(code.data() + i, &word, sizeof word);
    }
    size_t held = 0;   // (none of the constants in the code)
    for (const float constant : find)
        for (size_t i = 0; i + sizeof constant <= code.size(); i += sizeof constant) held += !std::memcmp(code.data() + i, &constant, sizeof constant);
    T(held == 0);
    T(!t->curve_for(program_hooks::Words::of(code.data(), code.size())));

    std::memcpy(code.data() + 4, &find[0], sizeof find[0]);
    std::memcpy(code.data() + 16 * 1024, &find[1], sizeof find[1]);
    std::memcpy(code.data() + code.size() - 7, &find[2], sizeof find[2]);
    T(t->curve_for(program_hooks::Words::of(code.data(), code.size())) == t->curves[0]);
}

TEST_CASE("a curve takes the programs that hold its constants") {
    const float find[3] = {2.5f, 0.5f, 7.25f};
    const auto t = table({curve(find, 3, &kIdentity[0][0], 4)});
    T(t->curves.size() == 1 && t->refused.empty() && t->curves_hash != 0);
    const auto& c = *t->curves[0];
    T(c.find.size() == 3 && c.ops.size() == 16 && c.id == 77 && c.weights[1] == 0.6f);
    std::vector<uint8_t> code(64, 0);
    std::memcpy(&code[4], &find[0], 4), std::memcpy(&code[20], &find[1], 4), std::memcpy(&code[40], &find[2], 4);
    T(t->curve_for(program_hooks::Words::of(code.data(), code.size())) == t->curves[0]);
    std::memset(&code[40], 0, 4);
    T(!t->curve_for(program_hooks::Words::of(code.data(), code.size())));
    T(!t->curve_for(program_hooks::Words{}));
    std::vector<uint32_t> ops(&kIdentity[0][0], &kIdentity[0][0] + 16);
    const auto u = table({curve(find, 3, ops.data(), 4)});
    ops[1] = 2;
    T(u->curves[0]->ops[1] == 3);
    T(u->curves[0]->hash == c.hash && u->curves_hash == t->curves_hash);
    const uint32_t other[4][4] = {{GAME_CURVE_ADD, 3, 3, 0}, {GAME_CURVE_MUL, 0, 3, 0}, {GAME_CURVE_MUL, 1, 3, 0},
                                  {GAME_CURVE_MUL, 2, 4, 0}};
    const auto v = table({curve(find, 3, &other[0][0], 4)});
    T(v->curves[0]->hash != c.hash && v->curves_hash != t->curves_hash);
    T(table({})->curves_hash == 0);
}

TEST_CASE("a small shader does not shadow a later matching curve") {
    const float missing[] = {2.5f, 0.5f}, present[] = {0.625f, 0.375f};
    auto first = curve(missing, 2, &kIdentity[0][0], 4);
    auto second = curve(present, 2, &kIdentity[0][0], 4);
    ++second.id;
    const auto t = table({first, second});
    std::vector<uint8_t> code(1024);
    uint32_t word = 395;
    for (size_t i = 0; i < code.size(); i += sizeof word) {
        word = word * 1664525u + 1013904223u;
        std::memcpy(code.data() + i, &word, sizeof word);
    }
    std::memcpy(code.data() + 128, present, sizeof present);
    T(t->curve_for(program_hooks::Words::of(code.data(), code.size())) == t->curves[1]);
}

TEST_CASE("an unmatched curve warns once and a match prevents a warning") {
    const float find[] = {2.5f, 0.5f};
    const auto t = table({curve(find, 2, &kIdentity[0][0], 4)});
    const program_hooks::Words empty;
    const auto& c = *t->curves[0];
    T(!c.take_unmatched_warning());
    uint32_t got = 0;   // (one CHECK, not one per call: the limit is 100000)
    for (uint32_t i = 1; i < program_hooks::Curve::kUnmatchedLimit; ++i) got += !!t->curve_for(empty);
    T(got == 0);
    T(!c.take_unmatched_warning());
    T(!t->curve_for(empty));
    T(c.take_unmatched_warning());
    T(!c.take_unmatched_warning());

    const auto matched = table({curve(find, 2, &kIdentity[0][0], 4)});
    const auto words = program_hooks::Words::of(reinterpret_cast<const uint8_t*>(find), sizeof find);
    T(matched->curve_for(words) == matched->curves[0]);
    got = 0;
    for (uint32_t i = 0; i < program_hooks::Curve::kUnmatchedLimit; ++i) got += !!matched->curve_for(empty);
    T(got == 0);
    T(!matched->curves[0]->take_unmatched_warning());
}

TEST_CASE("seen counts presents and carries over") {
    program_hooks::Seen s({10, 20});
    int64_t ago[2];
    s.ago(5, ago);
    T(ago[0] == -1 && ago[1] == -1);
    s.mark(10, 3);
    s.mark(15, 3);   // (not watched: nothing)
    s.ago(5, ago);
    T(ago[0] == 2 && ago[1] == -1);
    s.mark(20, 5);
    s.ago(5, ago);
    T(ago[1] == 0);
    program_hooks::Seen next({20, 30});
    next.carry(s);
    next.ago(6, ago);
    T(ago[0] == 1 && ago[1] == -1);
}

TEST_CASE("the world hook names the composite") {
    const auto none = table({hook(GAME_HOOK_WATCH, 7)});
    T(none->world == 0);
    const auto t = table({hook(GAME_HOOK_WORLD, 42)});
    T(t->world == 42 && t->refused.empty() && t->empty() && !t->is_watched(42));
    const auto bad = table({hook(GAME_HOOK_WORLD, 0)});
    T(bad->world == 0 && bad->refused.size() == 1);
}


TEST_CASE("the ABI and the draw path ask the table") {
    const std::string api = read_repo_file("gpu/vk/vk_api.h"), game = read_repo_file("game/game.h");
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    const std::string host = src_block(api, "typedef struct LsVkHost {");
    size_t at = 0;   // (the four members together, in order: nothing between them)
    for (const char* n : {"(*clipboard_put)", "(*game_program_hooks)", "(*game_programs_seen)", "(*scene_rgba16f)"}) {
        CAPTURE(n);
        const size_t next = src_at(host, n, at);
        if (at) CHECK(src_count(host.substr(at, next - at), "(*") <= 1);
        at = next + 1;
    }
    const std::string gp = src_block(game, "typedef struct GamePass {");
    CHECK(src_at(gp, "uint64_t program;") > src_at(gp, "const struct GameOutStep *out;"));   // (the passes grow at the end)
    CHECK(src_count(draw, "program_hooks_drawn(") == 2);   // (a draw's and a dispatch's)
}

TEST_CASE("gpu/vk knows no game's program, tone map or shadow tweak") {
    namespace fs = std::filesystem;
    for (const char* f : {"program_hooks.h", "vk_program_hooks.cpp", "vk_program_hooks.h", "shaders/history_blend.comp"})
        CHECK_FALSE(std::regex_search(read_repo_file(std::string("gpu/vk/") + f), std::regex("0x[0-9a-fA-F]{16}")));
    const std::vector<std::string> gone{"3427a1dbefd5e02c", "RX_VK_MASK_BLEND", "RX_VK_MASK_RADIUS", "RX_VK_SHADOW_BIAS",
        "RX_VK_CASCADE_BIAS", "RX_VK_LOG_CASCADE_BIAS", "mask_weight", "MaskGuard", "mask_stabilize", "shadow_stab",
        "scene_tonemap", "hdr_tonemap"};
    const std::regex psycho("psycho", std::regex::icase), fit(R"((^|[^\d.])(2\.51f|0\.03f|2\.43f|0\.59f|0\.14f))");
    const std::set<std::string> exts{".cpp", ".h", ".hpp", ".c", ".comp", ".frag", ".vert", ".glsl", ".def", ".inc"};
    for (const auto& e : fs::recursive_directory_iterator(repo_path("gpu/vk"))) {
        if (!e.is_regular_file() || !exts.count(e.path().extension().string()) || src_has(e.path().generic_string(), "/tests/")) continue;
        std::istringstream in(read_file(e.path().string()));
        for (std::string line; std::getline(in, line);) {
            if (line.rfind("GONE(", 0) == 0) continue;   // (a removed switch keeps its name)
            INFO(e.path().string(), ": ", line);
            const bool def = e.path().filename() == "switches.def";
            for (const auto& g : gone)
                if (src_has(line, def && g.rfind("RX_VK_", 0) == 0 ? "SW(" + g : g)) FAIL_CHECK("names " << g);
            if (std::regex_search(line, psycho)) FAIL_CHECK("names PsychoV35");
            if (std::distance(std::sregex_iterator(line.begin(), line.end(), fit), std::sregex_iterator()) >= 2) FAIL_CHECK("a tone map fit");
        }
    }
    CHECK(src_has(read_repo_file("games/oot/mods/shadows/src/draw.rs"), "pub const TREE_MASK: &str = \"3427a1dbefd5e02c\";"));
}
