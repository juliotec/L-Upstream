// The echo (vk_recorder.h "The echo", echo_tables.h): an eye's pass written once into the recorder's ring and run twice, the second
// time as the right eye's. What the driver was given is compared with the two eyes' passes called directly, one after the other.
#include "cut/rec_echo_work.inc"
#include "fake_vk.h"

static void VKAPI_CALL fake_vkUpdateDescriptorSets(VkDevice d, uint32_t n, const VkWriteDescriptorSet* w, uint32_t, const VkCopyDescriptorSet*) {
    Guard g_(nullptr, "vkUpdateDescriptorSets", true);
    begin("vkUpdateDescriptorSets"), handle(d), A(w, n);
}
namespace vkx {
PFN_vkUpdateDescriptorSets vkUpdateDescriptorSets = fake_vkUpdateDescriptorSets;
}

static rec::DrainingMutex g_replay_mu;
static const VkCommandBuffer kCb = H<VkCommandBuffer>(0x100), kUpload = H<VkCommandBuffer>(0x200);
static const VkPipelineLayout kLayout = H<VkPipelineLayout>(0x300);
static const VkQueryPool kPool = H<VkQueryPool>(0x400);
static const VkDevice kDev = H<VkDevice>(0x500);
constexpr uint32_t kPoolSize = 64;

/// What differs between the eyes. right(false): the left eye
struct Eye {
    bool right = false;
    VkDescriptorBufferInfo camera() const { return right ? VkDescriptorBufferInfo{H<VkBuffer>(0xA2), 512, 256} : VkDescriptorBufferInfo{H<VkBuffer>(0xA1), 256, 256}; }
    VkImageView shadow() const { return H<VkImageView>(right ? 0xD2 : 0xD1); }
    VkDescriptorSet set() const { return H<VkDescriptorSet>(right ? 0x52 : 0x51); }
    uint32_t query(uint32_t q) const { return right ? (q + 1) % kPoolSize : q; }
};
static VkWriteDescriptorSet write(uint32_t binding, VkDescriptorType type, const VkDescriptorImageInfo* i, const VkDescriptorBufferInfo* b,
                                  uint32_t n = 1, const VkBufferView* t = nullptr, VkDescriptorSet set = VK_NULL_HANDLE) {
    return {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, nullptr, set, binding, 0, n, type, i, b, t};
}

// ---- the pieces of an eye's pass, each with only one kind of thing that differs between the eyes
static void draw_with_camera(const Eye& e) {   // the camera at its place in the buffer; beside it a buffer and a place of no eye's
    const VkDescriptorBufferInfo b[3] = {e.camera(), {H<VkBuffer>(0xA1), 4096, 64}, {H<VkBuffer>(0xA9), 256, 64}};
    const VkBufferView texels = H<VkBufferView>(0xE1);
    const VkWriteDescriptorSet w[3] = {write(0, VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER, nullptr, nullptr, 1, &texels),
                                       write(1, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, nullptr, b, 2),
                                       write(3, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, nullptr, b + 2)};
    vkCmdPushDescriptorSetKHR(kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 0, 3, w);
    vkCmdDraw(kCb, 3, 1, 0, 0);
}
static void draw_with_shadow_map(const Eye& e) {   // an eye's picture, and a texture both eyes share
    const VkDescriptorImageInfo i[2] = {{H<VkSampler>(0xC1), H<VkImageView>(0xD9), VK_IMAGE_LAYOUT_GENERAL}, {H<VkSampler>(0xC2), e.shadow(), VK_IMAGE_LAYOUT_GENERAL}};
    const VkWriteDescriptorSet w = write(0, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, i, nullptr, 2);
    vkCmdPushDescriptorSetKHR(kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 0, 1, &w);
    vkCmdDraw(kCb, 4, 1, 0, 0);
}
static void draw_counted(const Eye& e) {   // two occlusion queries, the second the pool's last number (its right eye's: the first)
    for (const uint32_t q : {10u, kPoolSize - 1}) {
        vkCmdBeginQuery(kCb, kPool, e.query(q), VK_QUERY_CONTROL_PRECISE_BIT);
        vkCmdDraw(kCb, 5, 1, 0, q);
        vkCmdEndQuery(kCb, kPool, e.query(q));
    }
}
static void draw_with_set(const Eye& e) {   // a program too big for a push
    const VkDescriptorBufferInfo b = e.camera();
    const VkDescriptorImageInfo i = {H<VkSampler>(0xC1), e.shadow(), VK_IMAGE_LAYOUT_GENERAL};
    const VkWriteDescriptorSet w[2] = {write(0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, nullptr, &b, 1, nullptr, e.set()),
                                       write(1, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, &i, nullptr, 1, nullptr, e.set())};
    if (rec::range_open(kCb)) {
        rec::bind_set_pair(kDev, e.set(), Eye{true}.set(), kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 2, w);
    } else {
        const VkDescriptorSet s = e.set();
        ::vkx::vkUpdateDescriptorSets(kDev, 2, w, 0, nullptr);
        vkCmdBindDescriptorSets(kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 0, 1, &s, 0, nullptr);
    }
    vkCmdDraw(kCb, 6, 1, 0, 0);
}
static void every_shared_state(const Eye&) {   // the calls that are the same for both eyes, fast packets and closures
    vkCmdBindPipeline(kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, H<VkPipeline>(0x800));
    const VkViewport v[17] = {{0, 0, 1000, 800, 0, 1}, {5, 800, 1000, -800, 0, 1}};
    const VkRect2D s[17] = {{{0, 0}, {1000, 800}}, {{7, 3}, {10, 20}}};
    vkCmdSetViewportWithCount(kCb, 2, v);
    vkCmdSetScissorWithCount(kCb, 2, s);
    vkCmdSetViewportWithCount(kCb, 17, v);   // (over the fast packet's cap)
    vkCmdSetScissorWithCount(kCb, 17, s);
    vkCmdSetViewport(kCb, 1, 1, v + 1);
    vkCmdSetScissor(kCb, 0, 2, s);
    const VkClearAttachment depth{VK_IMAGE_ASPECT_DEPTH_BIT, 0, {}};
    const VkClearRect r{s[1], 0, 1};
    vkCmdClearAttachments(kCb, 1, &depth, 1, &r);
    vkCmdBindIndexBuffer(kCb, H<VkBuffer>(0xB1), 128, VK_INDEX_TYPE_UINT16);
    vkCmdBindIndexBuffer2KHR(kCb, H<VkBuffer>(0xB1), 128, 64, VK_INDEX_TYPE_UINT16);
    VkBuffer vb[17];
    VkDeviceSize at[17];
    for (int i = 0; i < 17; i++) vb[i] = H<VkBuffer>(0x9000 + i), at[i] = 64ull * i;
    vkCmdBindVertexBuffers2(kCb, 0, 3, vb, at, nullptr, nullptr);
    vkCmdBindVertexBuffers2(kCb, 0, 17, vb, at, nullptr, nullptr);   // (over the fast packet's cap)
    uint8_t pc[300];
    for (int i = 0; i < 300; i++) pc[i] = (uint8_t)i;
    vkCmdPushConstants(kCb, kLayout, VK_SHADER_STAGE_ALL_GRAPHICS, 0, 64, pc);
    vkCmdPushConstants(kCb, kLayout, VK_SHADER_STAGE_ALL_GRAPHICS, 0, 300, pc);
    const float blend[4] = {1, 2, 3, 4};
    vkCmdSetBlendConstants(kCb, blend);
    vkCmdSetStencilReference(kCb, VK_STENCIL_FACE_FRONT_BIT, 7);
    vkCmdSetStencilCompareMask(kCb, VK_STENCIL_FACE_FRONT_BIT, 8);
    vkCmdSetStencilWriteMask(kCb, VK_STENCIL_FACE_FRONT_BIT, 9);
    vkCmdSetStencilOp(kCb, VK_STENCIL_FACE_FRONT_BIT, VK_STENCIL_OP_KEEP, VK_STENCIL_OP_ZERO, VK_STENCIL_OP_REPLACE, VK_COMPARE_OP_LESS);
    vkCmdSetDepthBias(kCb, 1, 2, 3);
    vkCmdSetDepthBiasEnable(kCb, VK_TRUE);
    vkCmdSetLineWidth(kCb, 2);
    vkCmdSetDepthBoundsTestEnable(kCb, VK_FALSE);
    vkCmdSetCullMode(kCb, VK_CULL_MODE_BACK_BIT);
    vkCmdSetFrontFace(kCb, VK_FRONT_FACE_CLOCKWISE);
    vkCmdSetPrimitiveTopology(kCb, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP);
    vkCmdSetPrimitiveRestartEnable(kCb, VK_TRUE);
    vkCmdSetDepthTestEnable(kCb, VK_TRUE);
    vkCmdSetDepthWriteEnable(kCb, VK_TRUE);
    vkCmdSetDepthCompareOp(kCb, VK_COMPARE_OP_GREATER);
    vkCmdSetStencilTestEnable(kCb, VK_TRUE);
    vkCmdSetRasterizerDiscardEnable(kCb, VK_FALSE);
    vkCmdSetPolygonModeEXT(kCb, VK_POLYGON_MODE_LINE);
    vkCmdSetDepthClampEnableEXT(kCb, VK_TRUE);
    vkCmdSetAlphaToCoverageEnableEXT(kCb, VK_TRUE);
    const VkBool32 on[2] = {VK_TRUE, VK_FALSE};
    const VkColorComponentFlags mask[2] = {0xF, 0x7};
    const VkColorBlendEquationEXT eq{VK_BLEND_FACTOR_ONE, VK_BLEND_FACTOR_ZERO, VK_BLEND_OP_ADD, VK_BLEND_FACTOR_ONE, VK_BLEND_FACTOR_ZERO, VK_BLEND_OP_MAX};
    vkCmdSetColorBlendEnableEXT(kCb, 0, 2, on);
    vkCmdSetColorWriteMaskEXT(kCb, 0, 2, mask);
    vkCmdSetColorBlendEquationEXT(kCb, 0, 1, &eq);
    const VkExtent2D rate{2, 2};
    const VkFragmentShadingRateCombinerOpKHR ops[2] = {VK_FRAGMENT_SHADING_RATE_COMBINER_OP_KEEP_KHR, VK_FRAGMENT_SHADING_RATE_COMBINER_OP_KEEP_KHR};
    vkCmdSetFragmentShadingRateKHR(kCb, &rate, ops);
    const VkDescriptorSet material = H<VkDescriptorSet>(0x5A);
    vkCmdBindDescriptorSets(kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 1, 1, &material, 0, nullptr);
    vkCmdDrawIndexed(kCb, 36, 1, 0, -4, 0);
    vkCmdDrawMeshTasksEXT(kCb, 4, 1, 1);
    vkCmdDrawIndirect(kCb, H<VkBuffer>(0xF1), 16, 2, 16);
    vkCmdDrawIndexedIndirect(kCb, H<VkBuffer>(0xF1), 32, 2, 20);
    vkCmdDrawIndexedIndirectCount(kCb, H<VkBuffer>(0xF1), 0, H<VkBuffer>(0xF2), 4, 8, 20);
}

// ---- running them
using Echo = rec::EchoCount;
using Pass = void (*)(const Eye&);
static std::vector<Call> called_directly(std::initializer_list<std::pair<Pass, Eye>> passes) {
    rec::set_mode(rec::OFF);
    g_log.clear();
    for (const auto& [pass, eye] : passes) pass(eye);
    return std::exchange(g_log, {});
}
static void wait_all() { rec::boundary(rec::B_vkDeviceWaitIdle); }
struct Tables {
    rec::PlaceTable places;
    rec::ViewTable views;
    Tables() {
        const auto l = Eye{}.camera(), r = Eye{true}.camera();
        REQUIRE(places.put({(uint64_t)(uintptr_t)l.buffer, l.offset}, {(uint64_t)(uintptr_t)r.buffer, r.offset}));
        REQUIRE(views.put((uint64_t)(uintptr_t)Eye{}.shadow(), (uint64_t)(uintptr_t)Eye{true}.shadow()));
    }
    rec::Swaps swaps() const { return {&places, &views, kPool, 1, kPoolSize}; }
};
/// f run with the recorder thread, on the producer; what the driver was given
template <class F>
static std::vector<Call> with_recorder(F f) {
    rec::g_stats_log = false;
    rec::set_mode(rec::THREAD);
    g_log.clear();
    rec::echo_counts_take();
    {
        std::lock_guard lk(g_replay_mu);
        f();
        wait_all();
    }
    rec::set_mode(rec::OFF);
    return std::exchange(g_log, {});
}
struct RingSize {   // (a small ring for one case)
    const size_t bytes = rec::g_ring_bytes, room = rec::g_ring_room;
    RingSize(size_t b, size_t r) { rec::g_rec.stop(), rec::g_ring_bytes = b, rec::g_ring_room = r; }
    ~RingSize() { rec::g_rec.stop(), rec::g_ring_bytes = bytes, rec::g_ring_room = room; }
};

TEST_CASE("a range run again gives the driver the right eye's calls") {
    const Tables t;
    const auto both_eyes = [&](const char* what, Pass pass) {
        const auto want = called_directly({{pass, Eye{}}, {pass, Eye{true}}});
        const auto got = with_recorder([&] {
            REQUIRE(rec::range_begin(kCb));
            pass(Eye{});
            REQUIRE(rec::range_end());
            REQUIRE(rec::range_echo(t.swaps()));
        });
        compare(what, want, got);
        const rec::EchoCounts c = rec::echo_counts_take();
        CHECK(c[Echo::ranges] == 1); CHECK(c[Echo::echoes] == 1); CHECK(c[Echo::refused] + c[Echo::lost] + c[Echo::unknown] + c[Echo::direct] + c[Echo::no_twin] + c[Echo::others] == 0);
        CHECK(c[Echo::packets] > 0); CHECK(c[Echo::bytes] > 0);
        return c;
    };
    SUBCASE("buffer places: the camera's place becomes the right eye's; the same buffer elsewhere and the same offset in another stay") {
        CHECK(both_eyes("places", draw_with_camera)[Echo::places] == 1);
    }
    SUBCASE("image views: the left layer's view becomes the right layer's; a shared texture stays") {
        CHECK(both_eyes("views", draw_with_shadow_map)[Echo::views] == 1);
    }
    SUBCASE("query numbers: each the next one, the pool's last the first") { CHECK(both_eyes("queries", draw_counted)[Echo::queries] == 2); }
    SUBCASE("descriptor sets: the twin set written with the right eye's place and view, and bound") {
        const auto c = both_eyes("sets", draw_with_set);
        CHECK(c[Echo::sets] == 1); CHECK(c[Echo::places] == 1); CHECK(c[Echo::views] == 1);
    }
    SUBCASE("the state both eyes share, fast packets and closures: unchanged") { CHECK(both_eyes("shared state", every_shared_state)[Echo::same_sets] == 1); }
    SUBCASE("all of it in a pass for each eye, the right eye's begin between the two runs") {
        const auto pass = [](const Eye& e) {
            VkRenderingInfo ri{VK_STRUCTURE_TYPE_RENDERING_INFO};
            VkRenderingAttachmentInfo color{VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
            color.imageView = H<VkImageView>(e.right ? 0x72 : 0x71);
            ri.colorAttachmentCount = 1, ri.pColorAttachments = &color, ri.layerCount = 1;
            vkCmdBeginRendering(kCb, &ri);
        };
        static constexpr Pass all[] = {every_shared_state, draw_with_camera, draw_with_shadow_map, draw_counted, draw_with_set};
        rec::set_mode(rec::OFF);
        g_log.clear();
        for (const bool right : {false, true}) {
            pass(Eye{right});
            for (const Pass p : all) p(Eye{right});
            vkCmdEndRendering(kCb);
        }
        const auto want = std::exchange(g_log, {});
        const auto got = with_recorder([&] {
            pass(Eye{});
            REQUIRE(rec::range_begin(kCb));
            for (const Pass p : all) p(Eye{});
            REQUIRE(rec::range_end());
            vkCmdEndRendering(kCb);
            pass(Eye{true});
            REQUIRE(rec::range_echo(t.swaps()));
            vkCmdEndRendering(kCb);
        });
        compare("a pass for each eye", want, got);
    }
}

TEST_CASE("another command buffer's packets inside a range run once") {
    const Tables t;
    const auto upload = [](const Eye&) {
        const VkBufferCopy c{0, 0, 16};
        vkCmdCopyBuffer(kUpload, H<VkBuffer>(0x61), H<VkBuffer>(0x62), 1, &c);
        vkCmdDraw(kUpload, 1, 1, 0, 0);   // (a fast packet)
    };
    const auto want = called_directly({{draw_with_camera, Eye{}}, {upload, Eye{}}, {draw_with_camera, Eye{}}, {draw_with_camera, Eye{true}}, {draw_with_camera, Eye{true}}});
    const auto got = with_recorder([&] {
        REQUIRE(rec::range_begin(kCb));
        CHECK(rec::range_open(kCb)); CHECK(!rec::range_open(kUpload));
        draw_with_camera(Eye{}), upload(Eye{}), draw_with_camera(Eye{});
        REQUIRE(rec::range_end());
        REQUIRE(rec::range_echo(t.swaps()));
    });
    compare("an upload in the range", want, got);
    CHECK(rec::echo_counts_take()[Echo::others] == 2);
}

TEST_CASE("an eye's view without a twin keeps the left eye's, and is counted") {
    Tables t;
    REQUIRE(t.views.put((uint64_t)(uintptr_t)Eye{}.shadow(), 0));
    const auto want = called_directly({{draw_with_shadow_map, Eye{}}, {draw_with_shadow_map, Eye{}}});
    const auto got = with_recorder([&] {
        REQUIRE(rec::range_begin(kCb));
        draw_with_shadow_map(Eye{});
        REQUIRE(rec::range_end());
        REQUIRE(rec::range_echo(t.swaps()));
    });
    compare("no twin", want, got);
    CHECK(rec::echo_counts_take()[Echo::no_twin] == 1);
}

TEST_CASE("a held range survives a full ring") {
    // a 16 KB ring and a recorder slower than the producer: the producer meets its own ranges, not yet run again, at every turn
    const RingSize small(16384, 1024);
    const auto draws = [](int round, int n, uint32_t tag) {
        for (int i = 0; i < n; i++) vkCmdDraw(kCb, (uint32_t)i, tag, (uint32_t)round, 0);
    };
    constexpr int kRounds = 100, kInRange = 90, kAfter = 200;   // (64 bytes a draw: a range 5.6 KB, what follows it 12.5 KB)
    rec::set_mode(rec::OFF);
    g_log.clear();
    for (int r = 0; r < kRounds; r++) draws(r, kInRange, 1), draws(r, kInRange, 1), draws(r, kAfter, 2);
    const auto want = std::exchange(g_log, {});
    g_delay_ns = 1000;
    const auto got = with_recorder([&] {
        for (int r = 0; r < kRounds; r++) {
            REQUIRE(rec::range_begin(kCb));
            draws(r, kInRange, 1);
            CHECK(!rec::range_long());
            REQUIRE(rec::range_end());
            REQUIRE(rec::range_echo({}));
            draws(r, kAfter, 2);
        }
    });
    g_delay_ns = 0;
    compare("ranges through a full ring", want, got);
    const rec::EchoCounts c = rec::echo_counts_take();
    CHECK(c[Echo::echoes] == kRounds); CHECK(c[Echo::packets] == kRounds * kInRange); CHECK(c[Echo::lost] == 0);
}

TEST_CASE("a range as long as the ring is let go, never waited for") {
    const RingSize small(16384, 1024);
    const auto draws = [](const Eye&) {
        for (uint32_t i = 0; i < 1000; i++) vkCmdDraw(kCb, i, 1, 0, 0);   // (64 KB of packets)
    };
    const auto want = called_directly({{draws, Eye{}}});
    bool was_long = false;
    const auto got = with_recorder([&] {
        REQUIRE(rec::range_begin(kCb));
        for (uint32_t i = 0; i < 1000; i++) {
            vkCmdDraw(kCb, i, 1, 0, 0);
            was_long |= rec::range_long();
        }
        CHECK(!rec::range_open(kCb));
        CHECK(!rec::range_end());
        CHECK(!rec::range_echo({}));
    });
    CHECK(was_long);   // (the caller was told in time)
    compare("each draw once", want, got);
    const rec::EchoCounts c = rec::echo_counts_take();
    CHECK(c[Echo::lost] == 1); CHECK(c[Echo::echoes] == 0);
}

TEST_CASE("a call the echo does not know: the range is refused and counted, the left eye's calls all made") {
    const Tables t;
    const auto refused = [&](const std::string& what, Pass odd, uint64_t unknown, uint64_t direct) {
        CAPTURE(what);
        const auto want = called_directly({{draw_with_camera, Eye{}}, {odd, Eye{}}, {draw_with_camera, Eye{}}});
        bool ended = true, echoed = true;
        const auto got = with_recorder([&] {
            REQUIRE(rec::range_begin(kCb));
            draw_with_camera(Eye{}), odd(Eye{}), draw_with_camera(Eye{});
            ended = rec::range_end();
            echoed = rec::range_echo(t.swaps());
        });
        CHECK_MESSAGE(!ended, "range_end took a range it cannot run again: ", what);
        CHECK(!echoed);
        compare(what.c_str(), want, got);
        const rec::EchoCounts c = rec::echo_counts_take();
        CHECK(c[Echo::refused] == 1); CHECK(c[Echo::echoes] == 0);
        CHECK_MESSAGE(c[Echo::unknown] == unknown, "the unknown call counted: ", what);
        CHECK_MESSAGE(c[Echo::direct] == direct, "the direct call counted: ", what);
    };
    refused("a barrier", [](const Eye&) {
        const VkDependencyInfo d{VK_STRUCTURE_TYPE_DEPENDENCY_INFO};
        vkCmdPipelineBarrier2(kCb, &d);
    }, 1, 0);
    refused("a copy", [](const Eye&) {
        const VkBufferCopy c{0, 0, 16};
        vkCmdCopyBuffer(kCb, H<VkBuffer>(0x61), H<VkBuffer>(0x62), 1, &c);
    }, 1, 0);
    refused("a timestamp", [](const Eye&) { vkCmdWriteTimestamp2(kCb, VK_PIPELINE_STAGE_2_NONE, kPool, 3); }, 1, 0);
    refused("a dispatch inside a pass", [](const Eye&) { vkCmdDispatch(kCb, 1, 1, 1); }, 1, 0);
    refused("a push of raw bytes by a template", [](const Eye&) {
        static const uint8_t bytes[32] = {1, 2, 3};
        rec::g_template_bytes = sizeof bytes;
        vkCmdPushDescriptorSetWithTemplateKHR(kCb, H<VkDescriptorUpdateTemplate>(0x55), kLayout, 0, bytes);
        rec::g_template_bytes = 0;
    }, 1, 0);
    refused("a set for each eye with a chained write", [](const Eye& e) {
        VkWriteDescriptorSetInlineUniformBlock block{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_INLINE_UNIFORM_BLOCK};
        VkWriteDescriptorSet w = write(0, VK_DESCRIPTOR_TYPE_INLINE_UNIFORM_BLOCK, nullptr, nullptr, 0, nullptr, e.set());
        w.pNext = &block;
        const VkDescriptorSet s = e.set();
        if (rec::range_open(kCb)) return rec::bind_set_pair(kDev, s, Eye{true}.set(), kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 1, &w);
        ::vkx::vkUpdateDescriptorSets(kDev, 1, &w, 0, nullptr);
        vkCmdBindDescriptorSets(kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 0, 1, &s, 0, nullptr);
    }, 0, 1);
    static const auto one_set = [](const Eye& e, VkDescriptorSet twin) {
        const VkDescriptorBufferInfo b = e.camera();
        const VkWriteDescriptorSet w = write(0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, nullptr, &b, 1, nullptr, e.set());
        const VkDescriptorSet s = e.set();
        if (rec::range_open(kCb)) return rec::bind_set_pair(kDev, s, twin, kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 1, &w);
        ::vkx::vkUpdateDescriptorSets(kDev, 1, &w, 0, nullptr);
        vkCmdBindDescriptorSets(kCb, VK_PIPELINE_BIND_POINT_GRAPHICS, kLayout, 0, 1, &s, 0, nullptr);
    };
    refused("the left eye's set as the right's", [](const Eye& e) { one_set(e, e.set()); }, 0, 1);
    refused("no set for the right eye", [](const Eye& e) { one_set(e, VK_NULL_HANDLE); }, 0, 1);
    {
        const RingSize small(16384, 256);
        refused("a call too big for the ring, made directly", [](const Eye&) {
            const uint8_t pc[512] = {};
            vkCmdPushConstants(kCb, kLayout, VK_SHADER_STAGE_ALL_GRAPHICS, 0, sizeof pc, pc);
        }, 0, 1);
    }
}

/// A range with one draw for each number, counted by a query with that number
static void draws_counted(const std::vector<uint32_t>& numbers) {
    for (const uint32_t q : numbers) vkCmdBeginQuery(kCb, kPool, q, 0), vkCmdDraw(kCb, 5, 1, 0, 0), vkCmdEndQuery(kCb, kPool, q);
}
static std::string list(const std::vector<uint32_t>& numbers) {
    std::string s;
    for (const uint32_t q : numbers) s += (s.empty() ? "" : " ") + std::to_string(q);
    return s;
}

TEST_CASE("the right eye's queries: taken when each has a number that none of the left's has, refused otherwise") {
    struct Shift {
        std::vector<uint32_t> left;   // (in a pool of 64: numbers 0 to 63)
        uint32_t add;
        std::vector<uint32_t> right;   // (the numbers the right eye's are to have; none: refused)
    };
    const Shift shifts[] = {
        {{10, 11}, 0, {}},                      // each its own right one
        {{10, 11}, kPoolSize, {}},              // the same, once round the pool
        {{10, 11}, 1, {}},                      // 10 becomes 11, which the left has begun
        {{11, 10}, 1, {}},                      // the same, begun in the other order
        {{62, 63, 0, 1}, 2, {}},                // round the pool's end: 62 becomes 0
        {{70}, 1, {}},                          // no query of the pool
        {{10, 11}, 2, {12, 13}},                // right after the left's (and nothing left of the range before)
        {{10, 12, 14}, 1, {11, 13, 15}},        // between the left's
        {{61, 62, 63}, 3, {0, 1, 2}},           // round the pool's end
        {{62, 63, 0, 1}, 4, {2, 3, 4, 5}},      // the left's round the end, the right's after them
        {{62, 63, 0, 1}, 60, {58, 59, 60, 61}}, // and before them
    };
    for (const Shift& s : shifts) {
        const std::string what = "a query shift of " + std::to_string(s.add) + " with the left's " + list(s.left);
        rec::set_mode(rec::OFF), g_log.clear();
        draws_counted(s.left), draws_counted(s.right);
        const auto want = std::exchange(g_log, {});
        bool taken = false;
        const auto got = with_recorder([&] {
            REQUIRE(rec::range_begin(kCb));
            draws_counted(s.left);
            REQUIRE(rec::range_end());
            taken = rec::range_echo({nullptr, nullptr, kPool, s.add, kPoolSize});
        });
        const std::string did = taken ? "took " : "refused ";
        CHECK_MESSAGE(taken == !s.right.empty(), "range_echo ", did, what);
        compare(what.c_str(), want, got);
        const rec::EchoCounts c = rec::echo_counts_take();
        CHECK(c[Echo::refused] == s.right.empty()); CHECK(c[Echo::echoes] == !s.right.empty());
    }
}

TEST_CASE("another pool's numbers for the right eye's queries: refused") {
    const auto got = with_recorder([&] {
        REQUIRE(rec::range_begin(kCb));
        draws_counted({10});
        REQUIRE(rec::range_end());
        CHECK_MESSAGE(!rec::range_echo({nullptr, nullptr, H<VkQueryPool>(0x401), 1, kPoolSize}), "range_echo took another pool's numbers");
    });
    CHECK(got.size() == 3);   // (the left eye's alone: begin, draw, end)
    CHECK(rec::echo_counts_take()[Echo::refused] == 1);
}

TEST_CASE("more queries in a range than are first made room for") {
    constexpr uint32_t kMany = 3000;
    const auto got = with_recorder([&] {
        REQUIRE(rec::range_begin(kCb));
        for (uint32_t q = 0; q < kMany; q++) draws_counted({q});
        REQUIRE(rec::range_end());
        CHECK(!rec::range_echo({nullptr, nullptr, kPool, kMany - 1, 2 * kMany}));   // (the first becomes the last)
        REQUIRE(rec::range_begin(kCb));
        for (uint32_t q = 0; q < kMany; q++) draws_counted({q});
        REQUIRE(rec::range_end());
        CHECK(rec::range_echo({nullptr, nullptr, kPool, kMany, 2 * kMany}));
    });
    CHECK(got.size() == 3 * 3 * kMany);   // (the left eye's twice, the right's once)
}

TEST_CASE("a query not begun and ended in the range: refused as the range ends") {
    const auto refused = [](const std::string& what, auto calls) {
        const auto got = with_recorder([&] {
            REQUIRE(rec::range_begin(kCb));
            calls();
            CHECK_MESSAGE(!rec::range_end(), "range_end took ", what);
            CHECK(!rec::range_echo({nullptr, nullptr, kPool, 1, kPoolSize}));
        });
        CHECK(!got.empty());
        const rec::EchoCounts c = rec::echo_counts_take();
        CHECK(c[Echo::refused] == 1); CHECK(c[Echo::unknown] == 1);
    };
    refused("a query that was begun before the range", [] { vkCmdEndQuery(kCb, kPool, 10); });
    refused("a query that is not ended", [] { vkCmdBeginQuery(kCb, kPool, 10, 0); });
    refused("the end of another query", [] { vkCmdBeginQuery(kCb, kPool, 10, 0), vkCmdEndQuery(kCb, kPool, 20); });
}

TEST_CASE("more ranges waiting for their echo's run than are held apart: the ring kept for every one") {
    // (each range 100 bytes, its echo's packet ending 150 after its start; the recorder at every place in turn)
    constexpr uint64_t kRanges = rec::Recorder::kHeld + 20, kEach = 200, kUntil = 150;
    const auto g = std::make_unique<rec::Recorder>();
    for (uint64_t i = 0; i < kRanges; i++) g->hold(i * kEach, i * kEach + kUntil);
    uint64_t written_over = 0, held_back = 0;
    for (uint64_t r = 0; r <= kRanges * kEach; r++) {
        const uint64_t i = r / kEach, free_to = g->free_to(r);
        written_over += r % kEach < kUntil && free_to > i * kEach;   // (range i's echo has not run)
        held_back += i < rec::Recorder::kHeld - 1 && r % kEach >= kUntil && free_to != r;   // (it has, and no other waits)
    }
    CHECK_MESSAGE(written_over == 0, "more ranges than are held apart: one let go before its echo has run");
    CHECK(held_back == 0);
    CHECK(g->free_to(kRanges * kEach) == kRanges * kEach);   // (all run: the whole ring free again)
}

TEST_CASE("dispatches outside a pass, in a range of their own kind") {
    const Tables t;
    const auto light = [](const Eye& e) {
        const VkDescriptorBufferInfo b = e.camera();
        const VkWriteDescriptorSet w = write(0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, nullptr, &b);
        vkCmdPushDescriptorSetKHR(kCb, VK_PIPELINE_BIND_POINT_COMPUTE, kLayout, 0, 1, &w);
        vkCmdDispatch(kCb, 8, 8, 1);
        vkCmdDispatchIndirect(kCb, H<VkBuffer>(0xF1), 64);
    };
    const auto want = called_directly({{light, Eye{}}, {light, Eye{true}}});
    const auto got = with_recorder([&] {
        REQUIRE(rec::range_begin(kCb, rec::RangeOf::dispatches));
        light(Eye{});
        REQUIRE(rec::range_end());
        REQUIRE(rec::range_echo(t.swaps()));
    });
    compare("dispatches", want, got);
}

TEST_CASE("an indirect dispatch with each eye's own group counts") {
    const Tables t;
    const rec::Place left{0xF1, 64}, right{0xF2, 4};
    const auto edges = [&](const Eye& e) {
        const rec::Place& at = e.right ? right : left;
        vkCmdDispatchIndirect(kCb, H<VkBuffer>(at.buffer), at.offset);
    };
    rec::set_mode(rec::OFF);
    g_log.clear();
    edges(Eye{}), edges(Eye{true});
    const auto want = std::exchange(g_log, {});
    const auto got = with_recorder([&] {
        REQUIRE(rec::range_begin(kCb, rec::RangeOf::dispatches));
        rec::dispatch_indirect_pair(kCb, left, right);
        REQUIRE(rec::range_end());
        REQUIRE(rec::range_echo(t.swaps()));
    });
    compare("group counts", want, got);
    const rec::EchoCounts c = rec::echo_counts_take();
    CHECK(c[Echo::places] == 1); CHECK(c[Echo::unknown] + c[Echo::refused] == 0);
}

TEST_CASE("no range where nothing could run it again") {
    rec::set_mode(rec::OFF);
    {
        std::lock_guard lk(g_replay_mu);
        CHECK(!rec::range_begin(kCb));
        CHECK(!rec::range_open(kCb));
    }
    rec::set_mode(rec::THREAD);
    CHECK(!rec::range_begin(kCb));   // (a thread without the replay's lock)
    std::lock_guard lk(g_replay_mu);
    const auto taken = [] {   // (whether a range begins now; none left open)
        const bool yes = rec::range_begin(kCb);
        rec::range_drop();
        return yes;
    };
    CHECK(taken());
    rec::g_fast = false;
    CHECK(!taken());
    rec::g_fast = true;
    CHECK(taken());
    rec::g_poison = true;   // (each packet overwritten once run)
    CHECK(!taken());
    rec::g_poison = false;
    REQUIRE(rec::range_begin(kCb));
    rec::range_drop();
    CHECK(!rec::range_open(kCb)); CHECK(!rec::range_end());
    rec::set_mode(rec::OFF);
}

TEST_CASE("the table of places") {
    rec::PlaceTable t;
    rec::Place to;
    CHECK(!t.find({1, 0}, t.now(), to));
    for (uint64_t i = 0; i < rec::PlaceTable::kMost; i++) REQUIRE(t.put({1 + i % 3, i * 256}, {9, i}));
    CHECK(!t.put({7, 7}, {9, 9}));   // (full)
    for (uint64_t i = 0; i < rec::PlaceTable::kMost; i++) {
        REQUIRE(t.find({1 + i % 3, i * 256}, t.now(), to));
        REQUIRE(to == rec::Place{9, i});
    }
    CHECK(t.put({1, 0}, {9, 0}));    // (the same pair again)
    CHECK(!t.put({1, 0}, {9, 1}));   // (another partner: refused)
    CHECK(!t.find({1, 1}, t.now(), to));
    t.clear();
    CHECK(!t.find({1, 0}, t.now(), to));   // (the slot used again: the last recording's pairs gone)
    CHECK(t.size() == 0);
    REQUIRE(t.put({1, 0}, {9, 1}));
    rec::PlaceTable same;   // (one offset in many buffers, the table near full: pairs side by side, told apart by their buffer)
    for (uint64_t i = 1; i <= rec::PlaceTable::kMost; i++) REQUIRE(same.put({i, 64}, {i, 128}));
    for (uint64_t i = 1; i <= rec::PlaceTable::kMost; i++) REQUIRE((same.find({i, 64}, same.now(), to) && to == rec::Place{i, 128}));
    CHECK(t.find({1, 0}, t.now(), to)); CHECK(to == rec::Place{9, 1});
}

TEST_CASE("the table of views") {
    using Found = rec::ViewTable::Found;
    rec::ViewTable t;
    uint64_t to = 0;
    CHECK(t.find(1, to) == Found::nothing);
    for (uint64_t i = 1; i <= rec::ViewTable::kMost; i++) REQUIRE(t.put(i, i + 100000));
    CHECK(!t.put(50000, 1));   // (full)
    for (uint64_t i = 1; i <= rec::ViewTable::kMost; i++) REQUIRE((t.find(i, to) == Found::twin && to == i + 100000));
    t.drop(5);
    CHECK(t.find(5, to) == Found::nothing);   // (a destroyed image's: its handle may come back as another view)
    REQUIRE(t.put(5, 77));
    CHECK(t.find(5, to) == Found::twin); CHECK(to == 77);
    REQUIRE(t.put(6, 0));
    CHECK(t.find(6, to) == Found::no_twin);
    rec::ViewTable churn;   // (views made and destroyed for ever, 1000 alive at a time: their places are used again)
    for (uint64_t i = 1; i <= 100000; i++) {
        REQUIRE(churn.put(i, i + 1));
        if (i > 1000) churn.drop(i - 1000);
        if (i % 1000) continue;
        for (uint64_t k = i - 999; k <= i; k++) REQUIRE((churn.find(k, to) == Found::twin && to == k + 1));
        if (i > 1000) CHECK(churn.find(i - 1000, to) == Found::nothing);
    }
}

/// Pairs of view numbers whose slots are the same, so that the second goes behind the first
static std::vector<std::pair<uint64_t, uint64_t>> colliding_views(size_t n) {
    std::vector<uint64_t> first(rec::ViewTable::kSlots);
    std::vector<std::pair<uint64_t, uint64_t>> out;
    for (uint64_t v = 1; out.size() < n; v++) {
        uint64_t& f = first[rec::echo_hash(v) & (rec::ViewTable::kSlots - 1)];
        if (f) out.push_back({std::exchange(f, 0), v});
        else f = v;
    }
    return out;
}

TEST_CASE("the table of views has room for the most alive, however many were dropped before them") {
    using Found = rec::ViewTable::Found;
    constexpr size_t kMost = rec::ViewTable::kMost;
    rec::ViewTable t;
    uint64_t to = 0;
    const auto pairs = colliding_views(kMost);
    for (size_t i = 0; i + 1 < kMost; i++) {   // (the first of each pair dropped, its slot in the way of the second's)
        REQUIRE_MESSAGE(t.put(pairs[i].first, 1), "a view not taken with ", i, " alive");
        REQUIRE_MESSAGE(t.put(pairs[i].second, i + 1), "a view not taken with ", i + 1, " alive");
        t.drop(pairs[i].first);
    }
    const auto& [last, over] = pairs[kMost - 1];
    REQUIRE(t.put(last, kMost));
    CHECK_MESSAGE(!t.put(over, 1), "one more than the most taken");
    CHECK(t.put(last, kMost));   // (one that is in the table already: taken)
    for (size_t i = 0; i + 1 < kMost; i++) {
        REQUIRE((t.find(pairs[i].second, to) == Found::twin && to == i + 1));
        REQUIRE(t.find(pairs[i].first, to) == Found::nothing);
    }
    for (size_t i = 0; i < 100; i++) t.drop(pairs[i].second), t.drop(pairs[i].second);
    for (size_t i = 0; i < 100; i++) REQUIRE(t.put(pairs[i].second, i + 1));   // (dropped before, and back)
    CHECK_MESSAGE(!t.put(over, 1), "one more than the most taken after views were dropped twice");
}

TEST_CASE("a lookup while the table of views is written anew finds what is alive") {
    constexpr uint64_t kAlive = 1000, kChurn = 400000;
    rec::ViewTable t;
    for (uint64_t v = 1; v <= kAlive; v++) REQUIRE(t.put(v, v + 7));
    std::atomic<bool> done{false};
    uint64_t looked = 0, missed = 0;
    std::thread recorder([&] {
        for (uint64_t v = 1; !done.load(std::memory_order_relaxed); v = v % kAlive + 1, looked++) {
            uint64_t to = 0;
            missed += t.find(v, to) != rec::ViewTable::Found::twin || to != v + 7;
        }
    });
    uint64_t refused = 0;
    for (uint64_t v = kAlive + 1; v <= kAlive + kChurn; v++) refused += !t.put(v, 1), t.drop(v);
    done.store(true, std::memory_order_relaxed);
    recorder.join();
    CHECK(refused == 0); CHECK(looked > 0);
    CHECK_MESSAGE(missed == 0, "a view alive all along was not found: ", missed, " of ", looked, " lookups");
}
