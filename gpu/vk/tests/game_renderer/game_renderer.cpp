// vk_game_renderer.cpp and vk_game_lists.cpp over a Vulkan that notes its calls, with a made-up package in C: which dispatches it is told of and
// with what, and what its services record.
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

#include "check.h"
#include "std_all.h"
#include <climits>

#include "gpu/vk/game_lists.h"
#include "gpu/vk/game_renderer.h"
#include "gpu/vk/game_shaders.h"
#include "gpu/vk/upscaler_rows.h"

namespace {
std::vector<std::string> calls;   // (the commands recorded, in order)
std::vector<std::string> lines;   // (the log's)
void note(const char* f, ...) {
    char b[256];
    va_list a;
    va_start(a, f), vsnprintf(b, sizeof b, f, a), va_end(a);
    calls.push_back(b);
}
std::vector<std::string> taken() { return std::exchange(calls, {}); }
uint64_t next_handle = 100, completed = 0, recording = 1;
template <class T> bool make(T* out) { return *out = reinterpret_cast<T>(++next_handle), true; }
unsigned long long id(const void* h) { return reinterpret_cast<uintptr_t>(h); }
std::vector<uint64_t> destroyed;
std::map<uint64_t, std::vector<uint8_t>> mapped;
} // namespace

using VmaAllocation = void*;
struct LsSettings { int blur_strength = 3; };
#define LS_SETTINGS_INTS(X) X(blur_strength, "blur_strength")
struct LsVkHost {
    const LsGameRenderer* (*game_renderer)();
    int (*player_position)(float*);
};

namespace lsvk {
struct NvnState { uint32_t word = 0; bool lists = false; };
struct Descriptor { uint32_t cbuf_offset; };
struct Stage { int nvn_stage; struct { std::vector<Descriptor> storage_buffers_descriptors; } info{}; };
struct Program { uint64_t key; uint64_t codes[3]{}; std::vector<Stage> stages{{0}, {1}}; };
uint32_t program_roles(const Program& p) { return game_shaders::table().roles({p.key, p.codes[0], p.codes[1], p.codes[2]}); }
struct {
    VkDevice device = nullptr;
    bool push_descriptor = true;
    uint32_t max_push_descriptors = 32, max_mesh_groups = 100;
    bool uses_mesh_fallback(bool) const { return false; }
    struct { VkPhysicalDeviceLimits limits{}; } props;
} dev;
const LsVkHost* host = nullptr;
LsSettings settings_values;
const LsSettings& settings_now() { return settings_values; }
#define ON_SETTINGS(name, ...) void settings_moved()
int upscaler = upscaler_rows::DLSS;
bool made_frames = false;
bool temporal_wanted() { return upscaler != upscaler_rows::GAME; }   // (as vk_temporal.cpp has it, by the mode)
bool temporal_fg_inputs() { return !temporal_wanted() && made_frames; }
uint64_t frame_now = 7;
uint64_t texture_frame_no() { return frame_now; }
uint64_t vk_timeline_completed() { return completed; }
uint64_t vk_retirement_value() { return recording; }
uint32_t storage_binding_align() { return 64; }
uint64_t gpu_pool_end(uint64_t a) { return a < 0x10000 ? 0x10000 : 0; }
int memory_read_as_submitted(uint64_t, void*, uint32_t) { return 0; }
void logf(const char* f, ...) {
    char b[256];
    va_list a;
    va_start(a, f), vsnprintf(b, sizeof b, f, a), va_end(a);
    lines.push_back(b);
}
struct BufferRef { VkBuffer buffer; uint64_t offset; explicit operator bool() const { return buffer; } };
BufferRef gpu_buffer_bind(uint64_t address, uint64_t, bool) { return {reinterpret_cast<VkBuffer>(uintptr_t{1}), address}; }
bool no_memory = false;
int asked_for_memory = 0;
bool create_device_buffer(uint64_t, VkBufferUsageFlags, VkBuffer& b, VmaAllocation& m) { return asked_for_memory++, !no_memory && make(&b) && make(&m); }
bool create_buffer(uint64_t size, VkBufferUsageFlags, bool, VkBuffer& b, VmaAllocation& m, void** map) {
    make(&b), make(&m);
    mapped[id(b)].resize(size);
    return *map = mapped[id(b)].data(), true;
}
bool create_buffer_cached(uint64_t size, VkBufferUsageFlags u, VkBuffer& b, VmaAllocation& m, void** map) { return create_buffer(size, u, true, b, m, map); }
void flush_mapped(VmaAllocation, uint64_t) {}
void invalidate_mapped(VmaAllocation, uint64_t) {}
void destroy_buffer(VkBuffer b, VmaAllocation) { destroyed.push_back(id(b)); }
struct IntelDriverGate { IntelDriverGate() {} };
struct BuiltinSpv { const uint32_t* code; size_t size; };
BuiltinSpv builtin_spv(const char*, const uint32_t* code, size_t size) { return {code, size}; }
VkResult extern_guarded_shader_module(const VkShaderModuleCreateInfo*, VkShaderModule* m) { return make(m), VK_SUCCESS; }
VkResult texture_compute_pipeline(const VkComputePipelineCreateInfo&, VkPipeline& p) { return note("pipeline"), make(&p), VK_SUCCESS; }
bool temporal_motion_pipeline(const BuiltinSpv&, const BuiltinSpv&, VkPipelineLayout, VkPipeline* p) { return note("motion pipeline"), make(p); }
void end_pass(VkCommandBuffer) { note("end pass"); }
void full_barrier(VkCommandBuffer, const char*) { note("full barrier"); }
void stage_barrier(VkCommandBuffer, VkPipelineStageFlags2 from, VkAccessFlags2, VkPipelineStageFlags2 to, VkAccessFlags2, const char* = nullptr) {
    note("barrier %llx %llx", (unsigned long long)from, (unsigned long long)to);
}
void descriptors_disturbed() { note("disturbed"); }
namespace dlss_actor { constexpr uint32_t kHeadWords = 36; }

VkResult vkCreateDescriptorSetLayout(VkDevice, const VkDescriptorSetLayoutCreateInfo*, const VkAllocationCallbacks*, VkDescriptorSetLayout* p) { return make(p), VK_SUCCESS; }
void vkDestroyDescriptorSetLayout(VkDevice, VkDescriptorSetLayout, const VkAllocationCallbacks*) {}
VkResult vkCreatePipelineLayout(VkDevice, const VkPipelineLayoutCreateInfo*, const VkAllocationCallbacks*, VkPipelineLayout* p) { return make(p), VK_SUCCESS; }
void vkDestroyShaderModule(VkDevice, VkShaderModule, const VkAllocationCallbacks*) {}
void vkCmdBindPipeline(VkCommandBuffer, VkPipelineBindPoint, VkPipeline) {}
void VKAPI_CALL push(VkCommandBuffer, VkPipelineBindPoint, VkPipelineLayout, uint32_t, uint32_t n, const VkWriteDescriptorSet* w) {
    std::string s = "push";
    for (uint32_t i = 0; i < n; i++)
        s += w[i].pBufferInfo ? " " + std::to_string(w[i].dstBinding) + ":" + std::to_string(id(w[i].pBufferInfo->buffer)) + "+" + std::to_string(w[i].pBufferInfo->offset)
                              : " " + std::to_string(w[i].dstBinding) + ":image";
    calls.push_back(s);
}
PFN_vkCmdPushDescriptorSetKHR vkCmdPushDescriptorSetKHR = push;
void vkCmdPushConstants(VkCommandBuffer, VkPipelineLayout, VkShaderStageFlags, uint32_t, uint32_t bytes, const void* p) { note("constants %u %u", bytes, *(const uint32_t*)p); }
void vkCmdDispatch(VkCommandBuffer, uint32_t x, uint32_t y, uint32_t z) { note("dispatch %u %u %u", x, y, z); }
void vkCmdFillBuffer(VkCommandBuffer, VkBuffer b, VkDeviceSize at, VkDeviceSize n, uint32_t v) { note("fill %llu %llu %llu %u", id(b), (unsigned long long)at, (unsigned long long)n, v); }
void vkCmdUpdateBuffer(VkCommandBuffer, VkBuffer b, VkDeviceSize, VkDeviceSize n, const void*) { note("write %llu %llu", id(b), (unsigned long long)n); }
VkBufferCopy last_copy{};
void vkCmdCopyBuffer(VkCommandBuffer, VkBuffer, VkBuffer to, uint32_t, const VkBufferCopy* c) {
    note("copy %llu", (unsigned long long)c->size);
    last_copy = *c;
    if (!mapped.count(id(to))) return;
    for (uint64_t i = 0; i < c->size / 4; i++) ((uint32_t*)(mapped[id(to)].data() + c->dstOffset))[i] = uint32_t(c->srcOffset / 4 + i);
}
void vkCmdBeginRendering(VkCommandBuffer, const VkRenderingInfo*) { note("begin"); }
void vkCmdEndRendering(VkCommandBuffer) { note("end"); }
void vkCmdSetViewport(VkCommandBuffer, uint32_t, uint32_t, const VkViewport*) {}
void vkCmdSetScissor(VkCommandBuffer, uint32_t, uint32_t, const VkRect2D*) {}
void vkCmdDrawIndirect(VkCommandBuffer, VkBuffer b, VkDeviceSize at, uint32_t, uint32_t) { note("draw %llu+%llu", id(b), (unsigned long long)at); }
} // namespace lsvk

namespace Shader {   // (shader_info.h's)
constexpr uint32_t kListStorage = 1u << 31, kListStorageMade = 1u << 30;
bool IsListStorage(const lsvk::Descriptor& d) { return d.cbuf_offset >> 31; }
uint32_t ListStorageList(uint32_t o) { return o >> 16 & 0xff; }
uint32_t StorageOffset(const lsvk::Descriptor& d) { return d.cbuf_offset & 0xffff; }
}

using namespace lsvk;
#include "cut/game_lists_head.inc"
} // namespace lsvk::game_lists
#include "cut/game_renderer_head.inc"
} // namespace lsvk::game_renderer
#include "cut/game_renderer_unit.inc"
} // namespace lsvk
#include "cut/game_lists_unit.inc"
} // namespace lsvk
namespace lsvk { uint32_t stage_cbuf_word(const NvnState& s, const Stage& st, uint32_t bank, uint32_t byte) {
    if (s.lists) return byte == 0x60 ? 0x4040 : byte == 0x70 ? 0x9000 : 0;
    return s.word + st.nvn_stage * 1000 + bank * 100 + byte;
} }

namespace {
// ---- the package ----
const LsServices* ls;
std::function<int(LsWork*, const LsProgram*, int)> on_dispatch;
std::function<void(LsWork*, const LsMotion*)> on_motion;
std::vector<uint64_t> drawn_into;
std::vector<uint32_t> drawn_with;   // (a word of the draw's own stage, and of its fragment stage)
int strength;

const char* const kTags[] = {"blur", "leaf"};
const uint32_t kCode[2]{};
const LsShader kShaders[] = {{"blur", kCode, nullptr, 8, 0, 2, 4}, {"leaf", kCode, kCode, 8, 8, 1, 0}, {"greedy", kCode, nullptr, 8, 0, 9, 0}};
const LsList kLists[] = {{"leaves", 16, 8, 100}};
const LsRecords kFills[] = {{0, 0x60, 0, 1}, {0, 0x70, 0, 1}};
const LsVariant kVariants[] = {{"blur", kFills, 2, nullptr}};
const LsLists kAllLists{"variant", kLists, 1, kVariants, 1};
const LsGameRenderer kPackage{
    .tags = kTags, .tags_n = 2, .shaders = kShaders, .shaders_n = 3,
    .start = [](const LsServices* s) { return ls = s, 1; },
    .settings = [] { strength = ls->setting("blur_strength"); },
    .submitted = [](LsState* s) { s->words[0] = 42; },
    .dispatch = [](LsWork* w, const LsProgram* p, int m) { return on_dispatch(w, p, m); },
    .drawn = [](LsWork* w, const LsProgram* p) { drawn_into.push_back(p->depth), drawn_with = {ls->constant(w, 0, 3, 8), ls->constant(w, 1, 3, 8)}; },
    .motion = [](LsWork* w, const LsMotion* m) { on_motion(w, m); },
    .lists = &kAllLists,
};
const LsVkHost kHost{[] { return &kPackage; }, nullptr};
const VkCommandBuffer kCmd = reinterpret_cast<VkCommandBuffer>(uintptr_t{9});
const Program kBlur{0x11}, kLeaf{0x22}, kOther{0x33}, kUnknown{0x44};

void started() {
    static const bool once = [] {
        setenv("LONGSHOT_GAME_SHADERS", "own:blur 0000000000000011 at=0x40 size=2;own:leaf 0000000000000022;own:gone 0000000000000044", 1);
        dev.props.limits.maxStorageBufferRange = 1 << 20;
        dev.props.limits.minStorageBufferOffsetAlignment = 64;
        dev.props.limits.maxPushConstantsSize = 128;
        host = &kHost;
        game_renderer::begin();
        return true;
    }();
    (void)once;
    calls.clear();
}
/// The three moments of a dispatch, as vk_draw.cpp tells them: how many were reached
int dispatch(const Program& p, const NvnState& s = {}) {
    game_renderer::Dispatch d(s, p, 0x500, game_renderer::submitted());
    if (!d.found(kCmd)) return 1;
    if (!d.before(kCmd)) return 2;
    d.after(kCmd);
    return 3;
}
/// A dispatch of the package's program in which `work` is asked for
void in_a_call(const std::function<void(LsWork*)>& work) {
    on_dispatch = [&](LsWork* w, const LsProgram*, int m) { return m == LS_DISPATCH_FOUND ? work(w), 0 : 1; };
    dispatch(kBlur);
}
using Calls = std::vector<std::string>;
} // namespace

TEST_CASE("the package is told of its own programs alone, with their line and the submission's state") {
    started();
    CHECK(strength == 3);
    CHECK(std::any_of(lines.begin(), lines.end(), [](const std::string& l) { return l.find("no tag gone") != l.npos; }));
    std::vector<int> moments;
    on_dispatch = [&](LsWork* w, const LsProgram* p, int m) {
        moments.push_back(m);
        CHECK(p->tag == 0);
        REQUIRE(p->values_n == 2);
        CHECK((p->values[0] == 0x40 && p->values[1] == 2 && p->indirect == 0x500 && p->state.words[0] == 42));
        CHECK(ls->constant(w, 0, 3, 8) == 5 + 308);
        CHECK(ls->constant(w, 1, 3, 8) == 5 + 1308);
        return 1;
    };
    CHECK(dispatch(kBlur, {5}) == 3);
    CHECK(moments == std::vector<int>{LS_DISPATCH_FOUND, LS_DISPATCH_BEFORE, LS_DISPATCH_AFTER});
    CHECK(dispatch(kOther) == 3);
    CHECK(dispatch(kUnknown) == 3);
    CHECK(moments.size() == 3);
    on_dispatch = [](LsWork*, const LsProgram*, int m) { return m != LS_DISPATCH_BEFORE; };
    CHECK(dispatch(kBlur) == 2);
}

TEST_CASE("a program named by its code's key is told of over the package's lists too, where its own key is another") {
    started();
    CHECK(game_lists::variant_key(0x1234, true) != 0x1234);
    for (const bool own_lists : {false, true}) {
        Program p{game_lists::variant_key(0x1234, own_lists)};
        p.codes[0] = 0x22;
        CHECK(game_renderer::named(p));
        drawn_into.clear();
        game_renderer::drawn({}, p, reinterpret_cast<void*>(uintptr_t{0x99}));
        CHECK(drawn_into == std::vector<uint64_t>{0x99});
    }
    drawn_into.clear();
}

TEST_CASE("a compute pass binds what it is given, and nothing is read as zeros") {
    started();
    const uint32_t word = 6;
    for (int i = 0; i < 2; i++)
        in_a_call([&](LsWork* w) {
            const LsBuffer picture = ls->game_buffer(0x1050, 256, 1);
            CHECK((picture.offset == 0x1040 && picture.skip == 0x10 && picture.size == 256 + 0x10));
            const LsBuffer with[2] = {picture, {}};
            ls->compute(w, 0, with, &word, 8, 4, 1);
            ls->barrier(w, LS_COMPUTE, LS_ANY);
        });
    const Calls c = taken();
    REQUIRE(c.size() == 11);   // (the pipeline once)
    CHECK(c[0] == "pipeline");
    CHECK(c[1].starts_with("push 0:1+4160 1:"));
    CHECK(!c[1].ends_with("1:0+0"));
    CHECK(Calls(c.begin() + 2, c.begin() + 6) == Calls{"disturbed", "constants 4 6", "dispatch 8 4 1", "full barrier"});
    in_a_call([&](LsWork* w) { ls->compute(w, 2, nullptr, nullptr, 1, 1, 1); });
    CHECK((!ls->ready(2) && !ls->ready(99)));
    CHECK(taken().empty());   // (more buffers than there may be: it does nothing)
}

TEST_CASE("a buffer freed is destroyed once the GPU has passed what may use it") {
    started();
    CHECK(!ls->buffer(2 << 20).buffer);
    const LsBuffer b = ls->buffer(4096);
    REQUIRE(b.buffer);
    recording = 5, completed = 4;
    ls->free(b);
    ls->free(b);
    ls->buffer(16);
    CHECK(destroyed.empty());
    completed = 5;
    ls->buffer(16);
    CHECK(destroyed == std::vector<uint64_t>{b.buffer});
}

TEST_CASE("words read back come once the GPU has written them, and their room is used again") {
    started();
    recording = 8, completed = 7;
    uint32_t read = 0, words[LS_READ_WORDS]{};
    const LsBuffer from[2] = {{1, 40, 16, 0}, {1, 400, 4, 0}};
    in_a_call([&](LsWork* w) { read = ls->read_back(w, from, 2); });
    REQUIRE(read);
    CHECK(taken() == Calls{"copy 16", "copy 4", "barrier 1000 4800"});   // (there for the CPU, and before what writes next)
    CHECK(ls->read_done(read, words) == 0);
    completed = 8;
    CHECK(ls->read_done(read, words) == 5);
    CHECK((words[0] == 10 && words[3] == 13 && words[4] == 100));
    CHECK(ls->read_done(read, words) == 0);
    const LsBuffer much{1, 0, 4 * (LS_READ_WORDS + 1), 0}, none{};
    int made = 0;
    in_a_call([&](LsWork* w) {
        CHECK((!ls->read_back(w, &much, 1) && !ls->read_back(w, &none, 1)));
        while (ls->read_back(w, from, 2) && made < 1000) made++;
    });
    CHECK(made == 64);
}

TEST_CASE("a draw is told of with its mesh stage's constants, with mesh shaders or without, for each upscaler") {
    started();
    const std::pair<std::vector<Stage>, int> programs[] = {
        {{{0}, {1}}, 0},             // (a vertex program)
        {{{7}, {1}}, 7},             // (mesh shaders)
        {{{6}, {7}, {1}}, 7},        // (with a task stage)
        {{{7}, {0}, {1}}, 7},        // (none: the generated vertex stage after the mesh stage)
        {{{6}, {7}, {0}, {1}}, 7},
    };
    for (int row = 0; row < upscaler_rows::kUpscalers; row++)
        for (const bool frames : {false, true})
            for (const auto& [stages, asked] : programs) {
                upscaler = row, made_frames = frames;
                Program p = kLeaf;
                p.stages = stages;
                drawn_into.clear(), drawn_with.clear();
                game_renderer::drawn({5}, p, reinterpret_cast<void*>(uintptr_t{0x55}));
                const bool told = row != upscaler_rows::GAME || frames;
                CHECK(drawn_into.size() == (told ? 1u : 0u));
                if (told) CHECK(drawn_with == std::vector<uint32_t>{5u + asked * 1000 + 308, 5u + 1000 + 308});
            }
    upscaler = upscaler_rows::DLSS, made_frames = false;
    drawn_into.clear();
}

TEST_CASE("draws into the motion image share a pass, which ends before anything else") {
    started();
    game_renderer::drawn({}, kLeaf, reinterpret_cast<void*>(uintptr_t{0x77}));
    upscaler = upscaler_rows::GAME;
    game_renderer::drawn({}, kLeaf, nullptr);   // (nothing takes the motion image)
    upscaler = upscaler_rows::DLSS;
    CHECK(drawn_into == std::vector<uint64_t>{0x77});

    const float camera[16]{}, jitter[2]{};
    const LsMotionTarget target{nullptr, nullptr, nullptr, camera, camera, jitter, 64, 32};
    const LsBuffer leaves{50, 64, 16, 0};
    on_motion = [&](LsWork* w, const LsMotion* m) {
        CHECK(m->frame == 3);
        ls->draw_motion(w, 1, &leaves, nullptr, leaves);
        ls->draw_motion(w, 1, &leaves, nullptr, leaves);
        ls->barrier(w, LS_DRAW, LS_COPY);
    };
    CHECK(game_renderer::motion(kCmd, target, {0x77, 3, 2, 64}));
    Calls c = taken();
    REQUIRE(c.size() == 9);
    CHECK((c[0] == "motion pipeline" && c[2] == "begin" && c[4] == "draw 50+64" && c[6] == "draw 50+64" && c[7] == "end" && c[8].starts_with("barrier ")));
    CHECK(c[3] == c[5]);
    CHECK(c[3].find(" 1:image 2:50+64") != c[3].npos);
    on_motion = [&](LsWork* w, const LsMotion*) { ls->draw_motion(w, 1, &leaves, nullptr, leaves); };
    CHECK(game_renderer::motion(kCmd, target, {}));
    CHECK(taken().back() == "end");
    on_motion = [](LsWork*, const LsMotion*) {};
    CHECK(!game_renderer::motion(kCmd, target, {}));
}

TEST_CASE("a list taken gets a buffer of the renderer's, which grows as wanted and is what the draws read") {
    started();
    const LsListServices& lists = *ls->lists;
    LsState state{};
    CHECK(game_lists::variant_of(0x11) == &kVariants[0]);
    CHECK((!game_lists::variant_of(0x22) && !game_lists::variant_of(0x33)));
    CHECK(!game_lists::taken(0x4040, state));
    const LsState given{{5, 6}};
    lists.take(0x4040, &given);
    CHECK((game_lists::taken(0x4040, state) && state.words[1] == 6 && !game_lists::taken(0x9000, state)));

    const uint32_t made = Shader::kListStorage | Shader::kListStorageMade | 0x60, other = Shader::kListStorage | Shader::kListStorageMade | 0x70;
    CHECK(game_lists::binding(0x4048, Shader::kListStorage | 0x60).buffer == VK_NULL_HANDLE);   // (read, and none is there)
    const VkDescriptorBufferInfo first = game_lists::binding(0x4048, made);
    CHECK(first.range == 8 + 64 + 100 * 8);   // (the address's place in the binding, then the list)
    CHECK(game_lists::binding(0x4048, Shader::kListStorage | 0x60).buffer == first.buffer);
    CHECK((lists.room(0, 0x4048).records == 100 && lists.room(0, 0x4048).buffer.skip == 8 && !lists.room(0, 0x5000).records));

    // more is wanted: another buffer at the next fill, and no try at each one while there is no memory
    lists.want(0, 0x4048, 300);
    lists.want(0, 0x4048, 200);
    no_memory = true, asked_for_memory = 0;
    for (frame_now = 20; frame_now < 50; frame_now++) CHECK(game_lists::binding(0x4048, made).buffer == first.buffer);
    CHECK(asked_for_memory == 1);
    no_memory = false, frame_now = 400;
    CHECK(game_lists::binding(0x4048, made).range == 8 + 64 + 300 * 8);

    // what a variant filled is read by the draws until the game's own program fills it, and is copied to the game's list
    Program variant = kBlur;
    variant.stages[0].info.storage_buffers_descriptors = {{made}, {other}};
    const NvnState s{0, true};
    game_lists::binding(0x4040, made), game_lists::binding(0x9000, other);
    lists.want(0, 0x9000, 300);
    game_lists::binding(0x9000, other);
    calls.clear();
    CHECK(!game_lists::filled(0x4040));
    const auto dispatched = [&](const Program& p, bool by_variant) {
        game_lists::dispatched(s, p, kVariants[0], by_variant);
        if (by_variant) game_lists::copy_out(kCmd, s, p);
    };
    dispatched(variant, true);
    CHECK((game_lists::filled(0x4040) && game_lists::filled(0x9000) && !game_lists::filled(0x4048)));
    CHECK(taken().empty());   // (nothing reads the game's own)
    Program draw = kBlur;
    draw.stages[0].info.storage_buffers_descriptors = {{0x770}, {Shader::kListStorage | 0x770}};
    game_lists::drawn(kCmd, 0x4040, draw);
    dispatched(variant, true);
    CHECK(taken().empty());
    // (a program with no variant: the records are there for its first draw, in no pass, and no other draw copies them)
    draw.stages[0].info.storage_buffers_descriptors = {{0x770}};
    game_lists::drawn(kCmd, 0x4040, draw);
    Calls c = taken();
    REQUIRE(c.size() == 4);
    CHECK((c[0] == "end pass" && c[1].starts_with("barrier ") && c[2] == "copy 800" && c[3].starts_with("barrier ")));
    CHECK((last_copy.srcOffset == 16 && last_copy.dstOffset == 0x4040 + 16));
    game_lists::drawn(kCmd, 0x4040, draw);
    CHECK(taken().empty());
    // (the same list at another address has a first draw of its own)
    game_lists::drawn(kCmd, 0x9000, draw);
    CHECK(taken().size() == 4);
    dispatched(variant, true);
    CHECK(taken().size() == 4);   // (a barrier before and after the two copies)
    CHECK((last_copy.srcOffset == 16 && last_copy.dstOffset == 0x9000 + 16 && last_copy.size == 800));   // (what the game's own has room for)
    dispatched(kBlur, false);
    CHECK((!game_lists::filled(0x4040) && taken().empty()));
    lists.leave(0x4040);
    CHECK(!game_lists::taken(0x4040, state));
}

TEST_CASE("what the package makes of a list after the dispatch is in the copy the game's own draws read") {
    started();
    const uint32_t made = Shader::kListStorage | Shader::kListStorageMade | 0x60;
    const NvnState s{0, true};
    Program p = kBlur, draw = kBlur;
    p.stages[0].info.storage_buffers_descriptors = {{made}}, draw.stages[0].info.storage_buffers_descriptors = {{0x770}};
    const LsState given{};
    ls->lists->take(0x4040, &given);
    game_lists::binding(0x4040, made);
    game_lists::drawn(kCmd, 0x4040, draw);
    const LsBuffer leaves{50, 64, 16, 0};
    on_dispatch = [&](LsWork* w, const LsProgram*, int m) {
        if (m != LS_DISPATCH_AFTER) return 1;
        CHECK(ls->lists->room(0, 0x4040).filled);
        ls->fill(w, leaves, 1);
        return 1;
    };
    game_renderer::Dispatch package(s, p, 0x4040, given);
    REQUIRE((package.found(kCmd) && package.before(kCmd)));
    calls.clear();
    const VkCommandBuffer cmd = kCmd;
    const LsVariant* const lists = &kVariants[0];
    const bool own_lists = true;
#include "cut/dispatch_over.inc"
    const Calls c = taken();
    REQUIRE(c.size() == 4);
    CHECK((c[0].starts_with("fill 50 ") && c[2] == "copy 800"));
    ls->lists->leave(0x4040);
}
