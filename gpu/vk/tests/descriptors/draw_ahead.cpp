// RX_VK_DRAW_AHEAD (gpu/vk/ahead_draw.h): the packet logic itself, cut, on stand-ins for the slots, the textures and the buffers.
// What the helper is taught is dropped once its slot was registered anew; a packet is refused when anything it was read against
// moved; the draw after a packet that was not drawn gets that one's textures and its own descriptors whole; the ring goes round.
#include "check.h"
#include "std_all.h"
#include "vk_state.h"
#include "vk_internal.h"
#include "vk_shader.h"
#include "vk_texture.h"
#include "cut/ah_memo.inc"

using VkFormat = int;
using VkDeviceSize = uint64_t;
using VkPipelineLayout = uint64_t;
using VkCommandBuffer = uint64_t;
constexpr uint64_t VK_WHOLE_SIZE = ~0ull;
struct VkDescriptorBufferInfo { VkBuffer buffer; VkDeviceSize offset, range; };
enum { VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET = 35, VK_PIPELINE_BIND_POINT_GRAPHICS = 0 };
enum VkDescriptorType { VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER = 1, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER = 6, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER = 7 };
struct VkWriteDescriptorSet {
    int sType;
    uint32_t dstBinding, descriptorCount;
    VkDescriptorType descriptorType;
    const VkDescriptorImageInfo* pImageInfo;
    const VkDescriptorBufferInfo* pBufferInfo;
};
static std::vector<uint32_t> pushed_bindings;
static std::vector<VkBuffer> pushed_buffers;   // (0: an image's)
static void vkCmdPushDescriptorSetKHR(VkCommandBuffer, int, VkPipelineLayout, uint32_t, uint32_t n, const VkWriteDescriptorSet* w) {
    pushed_bindings.clear(), pushed_buffers.clear();
    for (uint32_t i = 0; i < n; i++) pushed_bindings.push_back(w[i].dstBinding), pushed_buffers.push_back(w[i].pBufferInfo ? w[i].pBufferInfo->buffer : 0);
}

namespace lsvk {
struct PipeEntry {};
struct Program { VkPipelineLayout layout = 1; uint64_t key = 0; };
struct Targets { Texture* depth = nullptr; int n = 0; };
struct nvn_tex { struct { int format = 0, samples = 0, target = 0; } d; uint64_t gpu = 0; };
struct nvn_view {
    bool set_levels = false, set_layers = false, set_format = false, set_target = false, set_swizzle = false, stencil = false;
    int base_level = 0, nlevels = 0, target = 0, min_layer = 0, nlayers = 0, format = 0, swz[4]{};
};
struct nvn_p_set_rt { int n = 0; const nvn_tex* color[8]{}; const nvn_tex* depth = nullptr; bool has_cview[8]{}, has_dview = false; nvn_view cview[8]{}, dview; };
struct AheadReads { int n = 0; bool over = false; struct { uint64_t at; uint32_t n; } r[16]; };
static void ahead_pause() {}
namespace program_hooks { struct Table { uint64_t generation = 0; }; }

// the game's side, as the helper and the render thread see it
static program_hooks::Table hooks;
static const program_hooks::Table* program_hooks_now() { return &hooks; }
static uint64_t reg_gen = 1, samp_gen = 1, destroy_gen = 1;
static uint32_t epoch = 1;
static uint64_t pack_gen = 1;
uint64_t texture_pack_generation() { return pack_gen; }
static std::atomic<uint64_t> ahead_ident{1};
static bool tail_open = false;
static struct { nvn_tex t; uint32_t ver = 0; } slots[16];
static bool register_while_read = false;   // (the slot registered anew between the version's look and the slot's)
static void register_slot(int id, uint64_t gpu) { slots[id].t.gpu = gpu, slots[id].ver++, reg_gen++; }
static uint32_t texture_slot_version(int id) { return slots[id].ver; }
static bool texture_of(int id, nvn_tex* t, nvn_view*, bool* has) {
    if (register_while_read) register_while_read = false, register_slot(id, 0xB000);
    *t = slots[id].t, *has = false;
    return t->gpu != 0;
}
static uint64_t registrations_generation() { return reg_gen; }
static uint64_t sampler_registrations_generation() { return samp_gen; }
static uint64_t texture_destroy_generation() { return destroy_gen; }
static uint32_t texture_epoch() { return epoch; }
static bool texture_still_resolved(uint32_t, uint64_t, uint64_t) { return false; }
static bool memory_tail_open() { return tail_open; }
static bool depth_writes_enabled(const NvnState&, const Targets&) { return true; }
static std::vector<const Texture*> touched;
[[maybe_unused]] static bool upload_defer_ok = false;
static bool pack_changes_at_touch = false;   // (the touch uploads a texture whose override goes)
static bool texture_touch_quick(Texture* t, bool) {
    if (pack_changes_at_touch) pack_changes_at_touch = false, pack_gen++;
    return touched.push_back(t), true;
}
static void texture_touch(Texture*, bool) {}
static bool ahead_pools_ready(const void* const*, const uint64_t*, int) { return true; }
static BufferRef gpu_buffer_bind(uint64_t, uint64_t, bool) { return {}; }
static bool ub_active_may_overlap(uint64_t, uint64_t) { return false; }
static bool ahead_updated(uint64_t, uint64_t) { return false; }
static uint64_t stream_alloc(uint64_t, uint64_t) { return 0; }
static bool stream_reserve(uint64_t, uint64_t) { return true; }
static uint64_t ub_overlay(uint64_t, uint64_t, uint8_t*, uint64_t (*)(uint64_t, uint64_t), uint64_t) { return ~0ull; }
static struct { struct { struct { uint64_t minUniformBufferOffsetAlignment = 64; } limits; } props; } dev;
static struct { uint8_t* mapped = nullptr; VkBuffer stream = 7; } recording, *cur = &recording;
static bool two_eyes = false;
namespace stereo { static bool on() { return two_eyes; } }
namespace eyes {   // (the camera is what is bound at stage 0's c4: its left eye's copy is in buffer 70)
static bool drawing = false;
static VkDescriptorBufferInfo uniform(uint64_t addr, uint64_t size, int ns, uint32_t slot, uint64_t n, uint64_t) {
    if (!drawing || ns || slot != 4 || addr != 0xC000 || size != 512) return {0, 0, 0};
    return {70, 256, n};
}
}
struct Pushed { VkCommandBuffer cmd = 0; VkPipelineLayout layout = 0; size_t n = 0; };
static std::array<Pushed, 2>& pushed() { static std::array<Pushed, 2> p; return p; }
struct PipeTls { std::unordered_map<uint64_t, PipeEntry*> mine; };
static PipeTls& pipe_fast_tls() { static PipeTls t; return t; }

namespace ah {
#include "cut/ah_types.inc"
#include "cut/ah_learn.inc"
#include "cut/ah_effects.inc"
#include "cut/ah_usable.inc"
static void resolve(const Special&, VkDescriptorBufferInfo&) {}
#include "cut/ah_eye_copies.inc"
#include "cut/ah_bind_desc.inc"
}   // namespace ah
#include "cut/ah_ring.inc"
}   // namespace lsvk
using namespace lsvk;

namespace {
Texture tex_a, tex_b;
constexpr VkImageViewType k2D = VK_IMAGE_VIEW_TYPE_2D;
void fresh() {
    for (auto& s : slots) s = {};
    tex_a = {}, tex_b = {}, tex_a.id = 1, tex_b.id = 2;
    tail_open = register_while_read = false;
    touched.clear(), pushed_bindings.clear();
    pushed() = {};
    ah::owed.clear(), ah::desc_seq = 0, ah::over_prev = 0;
    destroy_gen++, epoch++;
}
/// The render thread tells the helper that what slot `id` holds now is texture t
void teach(int id, Texture& t) {
    ah::teach({1, (uint32_t)id, (uint8_t)k2D, 0, 0, slots[id].ver, destroy_gen, (void*)0x51, (void*)(uintptr_t)(0x1000 + t.id), &t, t.id, samp_gen, pack_gen});
}
/// The texture the helper takes for slot `id`, as descriptors() asks: by its number, then by what the slot holds
const Texture* found(ah::Helper& H, int id, const Texture** sampled = nullptr) {
    tex_desc_memo::sync_generations(*H.tex, reg_gen, samp_gen, texture_slot_version, true);
    tex_desc_memo::HitResult hr{};
    const auto look = [&] {
        return tex_desc_memo::lookup<false>(*H.tex, (uint32_t)id, k2D, false, true, 1, destroy_gen, true, (VkImageView)9, hr, texture_still_resolved,
                                            [](bool) { return (VkSampler)0; }, [](tex_desc_memo::State&, tex_desc_memo::Entry&, uint32_t, bool) {}, texture_slot_version);
    };
    if (!look() && !(ah::by_content(H, (uint32_t)id, k2D, 0, destroy_gen) && look())) return nullptr;
    if (sampled) *sampled = hr.sampled_tex;
    return hr.tex;
}
std::unique_ptr<ah::Helper> helper() {
    auto H = std::make_unique<ah::Helper>();
    H->sgen = samp_gen, H->pack = pack_gen;
    return H;
}

uint8_t ops[4096];
/// A prepared packet for the op at `at`: two textures' writes, `changed` of them against the packet before
ah::Pkt& prepare(int at, uint8_t changed, bool full = false) {
    const uint64_t seq = ah::sh.head.load() + 1;
    ah::Pkt& k = ah::sh.ring[seq % ah::kRing];
    std::memset(static_cast<void*>(&k), 0, sizeof k);
    k.at = ops + at, k.seq = seq, k.desc_prev = seq - 1, k.desc_ok = 1, k.vb_ok = 1, k.full = full;
    k.reg = reg_gen, k.sgen = samp_gen, k.dgen = destroy_gen, k.epoch = epoch, k.stamp = ahead_ident, k.hooks = hooks.generation, k.pack = pack_gen;
    k.n_w = 2, k.w[0] = {0, 3, 1, 0}, k.w[1] = {1, 3, 1, 1}, k.n_info = 2;
    k.n_d = changed;
    for (uint8_t i = 0; i < changed; i++) k.d[i] = {i, 3, 1, i};
    ah::sh.head.store(seq);
    return k;
}
ah::Pkt* take(int at) { return ahead_take(ops + at), ah::now; }
}   // namespace

TEST_CASE("a texture taught before its slot was registered anew is not kept as the new one's") {
    fresh();
    auto H = helper();
    register_slot(5, 0xA000), teach(5, tex_a);
    SUBCASE("still the slot's: found by its number, and by what it is under another") {
        ah::learn_drain(*H);
        CHECK(found(*H, 5) == &tex_a);
        register_slot(6, 0xA000);
        CHECK(found(*H, 6) == &tex_a);
    }
    SUBCASE("registered anew before the helper hears of it") {
        register_slot(5, 0xB000);
        ah::learn_drain(*H);
        CHECK_MESSAGE(found(*H, 5) == nullptr, "the old texture under the new registration");
        register_slot(6, 0xB000);
        CHECK_MESSAGE(found(*H, 6) == nullptr, "the old texture under the new registration");
        teach(5, tex_b), ah::learn_drain(*H);
        CHECK(found(*H, 5) == &tex_b);
    }
    SUBCASE("registered anew while the helper reads it") {
        register_while_read = true;
        ah::learn_drain(*H);
        CHECK_FALSE(register_while_read);
        CHECK_MESSAGE(found(*H, 5) == nullptr, "the texture of a slot registered meanwhile");
    }
}

TEST_CASE("a view taught before a pack's image changed is not kept") {
    fresh();
    auto H = helper();
    register_slot(5, 0xA000), teach(5, tex_a);
    SUBCASE("changed before the helper hears of it") {
        pack_gen++, H->pack = pack_gen;
        ah::learn_drain(*H);
        CHECK_MESSAGE(found(*H, 5) == nullptr, "the old image's view");
        teach(5, tex_b), ah::learn_drain(*H);
        CHECK(found(*H, 5) == &tex_b);
    }
    SUBCASE("changed while the helper prepares a draw") {
        ah::learn_drain(*H);
        CHECK(found(*H, 5) == &tex_a);
        pack_gen++;   // (after H.pack was read, before the table's sync)
        CHECK_MESSAGE(found(*H, 5) == nullptr, "the old image's view");
    }
}

TEST_CASE("the helper's look leaves gpu_written to the render thread") {
    fresh();
    auto H = helper();
    register_slot(5, 0xA000), teach(5, tex_a), ah::learn_drain(*H);
    tex_a.gpu_written = true;
    const Texture* sampled = &tex_b;
    CHECK(found(*H, 5, &sampled) == &tex_a);
    CHECK(sampled == nullptr);
}

TEST_CASE("a packet is refused once anything it was read against moved") {
    fresh();
    ahead_reset(1);
    NvnState s{};
    const Targets at;
    ah::Pkt& k = prepare(1, 2, true);
    REQUIRE(take(1) == &k);
    REQUIRE(ah::usable(k, s, at));
    SUBCASE("a mod's hooks") { hooks.generation++; }
    SUBCASE("a texture registration") { reg_gen++; }
    SUBCASE("a sampler registration") { samp_gen++; }
    SUBCASE("a texture gone") { destroy_gen++; }
    SUBCASE("a pack's image, a recolour's") { pack_gen++; }
    SUBCASE("a pack's image, by the packet's own first use of a texture") { k.touch[k.n_touch++] = &tex_a, pack_changes_at_touch = true; }
    SUBCASE("a new submission part") { epoch++; }
    SUBCASE("a range's buffer") { ahead_ident++; }
    SUBCASE("the state's bindings") { s.bind_gen++; }
    SUBCASE("the frame's tail open") { tail_open = true; }
    CHECK_MESSAGE(!ah::usable(k, s, at), "a stale packet was taken");
    ahead_finish();
}

TEST_CASE("after a packet that was not drawn, the next draw has its texture and whole descriptors") {
    fresh();
    ahead_reset(1);
    const NvnState s{};
    const Targets at;
    const Program p;
    prepare(1, 2, true);
    ah::Pkt& left_out = prepare(2, 1);   // (names the first use of tex_a)
    left_out.touch[left_out.n_touch++] = &tex_a, left_out.tex[left_out.n_tex++] = &tex_a;
    ah::Pkt& third = prepare(3, 1);
    third.tex[third.n_tex++] = &tex_a;
    prepare(4, 1);
    const auto draw = [&](int op) {
        ah::Pkt* k = take(op);
        REQUIRE(k);
        REQUIRE(ah::usable(*k, s, at));
        ah::bind_desc(1, p, *k);
    };
    draw(1);
    CHECK((pushed_bindings == std::vector<uint32_t>{0, 1}));
    CHECK(touched.empty());
    draw(3);   // (2 was not drawn)
    CHECK_MESSAGE((touched == std::vector<const Texture*>{&tex_a}), "a skipped packet's texture was not touched");
    CHECK_MESSAGE((pushed_bindings == std::vector<uint32_t>{0, 1}), "changes were pushed against a packet that was not drawn");
    draw(4);   // (right after 3: the changes are enough)
    CHECK((pushed_bindings == std::vector<uint32_t>{0}));
    CHECK(touched.size() == 1);
    ahead_finish();
}

TEST_CASE("a draw into the eyes' images binds the camera's copy, and the draw after it the game's own again") {
    fresh();
    ahead_reset(1);
    NvnState s{};
    const Targets at;
    const Program p;
    const auto draw = [&](int op, bool on, bool drawing) {
        ah::Pkt& k = prepare(op, op == 1 ? 2 : 0, op == 1);
        k.w[1] = {1, 1, 1, 1}, k.info[1].b = {7, 512, 256};   // (the second write: that uniform buffer, as the game has it)
        if (op == 1) k.d[1] = {1, 1, 1, 1};
        k.n_ubo = 1, k.ubo[0] = {0xC000, 256, 512, 1, 0, 4};
        two_eyes = on, eyes::drawing = drawing;
        ah::Pkt* const taken = take(op);
        REQUIRE(taken);
        ah::bind_desc(1, p, *taken);
        two_eyes = eyes::drawing = false;
        for (size_t i = 0; i < pushed_bindings.size(); i++)
            if (pushed_bindings[i] == 1) return pushed_buffers[i];
        return VkBuffer(0);
    };
    CHECK_MESSAGE(draw(1, true, true) == 70, "the left eye's copy");
    CHECK_MESSAGE(draw(2, true, true) == 70, "with nothing else changed: still the copy");
    CHECK_MESSAGE(draw(3, true, false) == 7, "into a shadow map: the game's");
    CHECK_MESSAGE(draw(4, true, true) == 70, "into the eyes' again");
    ahead_finish();
}

TEST_CASE("the ring goes round: each op gets its own packet, and none is written over before it was passed") {
    fresh();
    ahead_reset(1);
    int made = 0, wrong = 0;
    for (int op = 1; op < 3000; op++) {
        while (made < 3000 && ahead_room()) prepare(++made, 1);
        CHECK(made - op < (int)ah::kRing);
        if (op % 3 == 0) continue;   // (left out)
        const ah::Pkt* k = take(op);
        wrong += !k || k->at != ops + op;
    }
    CHECK(wrong == 0);
    CHECK(take(3001) == nullptr);   // (none was made)
    ahead_finish();
}
