// The deferred draw's real snapshot and resource guards, with CPU memory standing in
// for the guest pool and recording streams. Each transfer runs in command order.
#include "check.h"
#include "std_all.h"
#include <bitset>
#include "gpu/vk/vk_state.h"
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

namespace {
using lsvk::NvnState;
#include "cut/dw_buffer_ref.inc"
;
#include "cut/hm_draw_args.inc"
;
#include "cut/material_arena_ref.inc"
;
struct Bank { uint32_t index, count = 1; };
struct Stage {
    VkShaderStageFlagBits vk_stage = VK_SHADER_STAGE_VERTEX_BIT;
    struct {
        struct {
            std::bitset<16> used;
            bool Generic(int i) const { return used.test(i); }
        } loads;
        bool uses_global_memory = false;
        std::vector<int> storage_buffers_descriptors, texture_descriptors, image_descriptors,
                         texture_buffer_descriptors, image_buffer_descriptors;
        std::vector<Bank> constant_buffer_descriptors;
    } info;
};
struct Program {
    uint64_t key = 123;
    Stage stages[2];
    bool push = false;
    VkDescriptorSetLayout set_layout = VkDescriptorSetLayout(2);
    VkPipelineLayout layout = VkPipelineLayout(4);
};
struct { VkPhysicalDeviceProperties props{}; VkDevice device{}; } dev;
LsVkHost host_data{}, *host = &host_data;
uint64_t ub_prog_key;
constexpr uint64_t limit = 1u << 20;
constexpr uint64_t base = 0x10000, virt = 1ull << 40;
std::vector<uint8_t> guest(limit + 4096), first(512), second(limit + 4096);
VkBuffer buffer(std::vector<uint8_t>& v) { return reinterpret_cast<VkBuffer>(v.data()); }
struct Recording {
    VkBuffer stream;
    uint64_t used, size;
    VkDescriptorPool pool = VkDescriptorPool(1);
    std::vector<VkDescriptorPool> extra{};
    uint32_t pool_sets = 0, pool_descs[6]{};
} rec, *cur = &rec;
std::atomic<uint64_t> pools_extra{0};
VkResult allocation;
unsigned allocations, updates, binds, pushes;
std::vector<VkDescriptorBufferInfo> vertex_banks;
VkDescriptorPool make_pool() { return VK_NULL_HANDLE; }
void vkDestroyDescriptorPool(VkDevice, VkDescriptorPool, const VkAllocationCallbacks*) {}
VkResult vkAllocateDescriptorSets(VkDevice, const VkDescriptorSetAllocateInfo* ai, VkDescriptorSet* out) {
    ++allocations;
    CHECK(*ai->pSetLayouts == VkDescriptorSetLayout(2));
    if (allocation == VK_SUCCESS) *out = VkDescriptorSet(3);
    return allocation;
}
void save_writes(VkDescriptorSet set, uint32_t n, const VkWriteDescriptorSet* writes) {
    vertex_banks.clear();
    for (uint32_t i = 0; i < n; ++i) {
        const auto& w = writes[i];
        CHECK(w.dstSet == set);
        CHECK(w.dstBinding == i);
        CHECK(w.descriptorType == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER);
        CHECK(w.descriptorCount == 1);
        REQUIRE(w.pBufferInfo != nullptr);
        vertex_banks.push_back(*w.pBufferInfo);
    }
}
void vkUpdateDescriptorSets(VkDevice, uint32_t n, const VkWriteDescriptorSet* writes, uint32_t, const VkCopyDescriptorSet*) {
    ++updates;
    save_writes(VkDescriptorSet(3), n, writes);
}
void vkCmdPushDescriptorSetKHR(VkCommandBuffer, VkPipelineBindPoint bp, VkPipelineLayout layout, uint32_t set,
                               uint32_t n, const VkWriteDescriptorSet* writes) {
    ++pushes;
    CHECK(bp == VK_PIPELINE_BIND_POINT_GRAPHICS);
    CHECK(layout == VkPipelineLayout(4));
    CHECK(set == 0);
    save_writes(VK_NULL_HANDLE, n, writes);
}
void vkCmdBindDescriptorSets(VkCommandBuffer, VkPipelineBindPoint bp, VkPipelineLayout layout, uint32_t set,
                             uint32_t n, const VkDescriptorSet* sets, uint32_t, const uint32_t*) {
    ++binds;
    CHECK(bp == VK_PIPELINE_BIND_POINT_GRAPHICS);
    CHECK(layout == VkPipelineLayout(4));
    CHECK(set == 0);
    REQUIRE(n == 1);
    CHECK(sets[0] == VkDescriptorSet(3));
}
std::string events;
bool grow;
bool stream_reserve(uint64_t n, uint64_t align) {
    const uint64_t at = (cur->used + align - 1) & ~(align - 1);
    if (at + n <= cur->size) return true;
    if (!grow || cur->stream != buffer(first) || n > second.size()) return false;
    *cur = {buffer(second), 0, second.size()};
    return true;
}
BufferRef gpu_buffer_bind(uint64_t addr, uint64_t n, bool write) {
    CHECK_FALSE(write);
    if (addr < base || n > guest.size() || addr - base > guest.size() - n) return {};
    return {buffer(guest), addr - base, n, 0};
}
VkFormat vertex_format(uint32_t fmt) { return fmt ? VK_FORMAT_R32_SFLOAT : VK_FORMAT_UNDEFINED; }
uint8_t* pending_read;
void ub_reads_flush() {
    if (pending_read) std::memcpy(pending_read, guest.data() + 1536, 64);
    pending_read = nullptr;
}
VkDescriptorBufferInfo uniform_range(const NvnState&, const Stage&, uint32_t i) {
    CHECK(ub_prog_key == 123);
    if (i == 0 || i == 6) {  // driver bank and batched guest upload use the current stream
        const uint64_t at = (cur->used + 255) & ~uint64_t(255);
        if (at + 64 > cur->size) return {};
        auto* dst = reinterpret_cast<uint8_t*>(cur->stream) + at;
        if (i == 6) pending_read = dst;
        else std::memset(dst, 0x77, 64);
        cur->used = at + 64;
        return {cur->stream, at, 64};
    }
    if (i == 3) return {buffer(guest), 1280, 64};
    return {};
}
void end_pass(VkCommandBuffer) { events += 'E'; }
void full_barrier(VkCommandBuffer) { events += 'B'; }
void vkCmdCopyBuffer(VkCommandBuffer, VkBuffer src, VkBuffer dst, uint32_t n, const VkBufferCopy* c) {
    REQUIRE(n == 1);
    REQUIRE(src == buffer(guest));
    REQUIRE((dst == buffer(first) || dst == buffer(second)));
    REQUIRE(c->srcOffset + c->size <= guest.size());
    REQUIRE(c->dstOffset + c->size <= (dst == buffer(first) ? first.size() : second.size()));
    events += 'C';
    std::memcpy(reinterpret_cast<uint8_t*>(dst) + c->dstOffset,
                reinterpret_cast<uint8_t*>(src) + c->srcOffset, c->size);
}
namespace eyes {   // (one eye)
void of_draw(const NvnState&, const Stage&, uint32_t, VkDescriptorBufferInfo&) {}
bool owns(VkBuffer) { return false; }
}
#include "cut/material_inputs.inc"

struct Fixture {
    NvnState s{};
    DrawArgs d{};
    Program p{};
    GlassInputs inputs{};
    Fixture() {
        events.clear();
        pending_read = nullptr;
        grow = true;
        rec = {buffer(first), 64, first.size()};
        allocation = VK_SUCCESS;
        allocations = updates = binds = pushes = 0;
        vertex_banks.clear();
        dev.props.limits.minUniformBufferOffsetAlignment = 256;
        std::fill(first.begin(), first.end(), 0);
        std::fill(second.begin(), second.end(), 0);
        std::fill(guest.begin(), guest.end(), 0);
        d.indexed = true;
        d.ibuf = base + 48;
        d.count = 96;
        d.itype = 1;
        s.vbuf[0] = {base + 512, 256};
        s.vbuf[4] = {base + 1024, 80};
        s.vbuf[6] = {base, UINT64_MAX};  // unused
        s.nvattr = 6;
        const nvn_va_st attrs[] = {{1, 0, 0}, {1, 4, 0}, {1, 0, 4}, {1, 0, 6}, {0, 0, 6}, {1, 0, 15}};
        std::memcpy(s.vattr, attrs, sizeof attrs);
        p.stages[0].info.loads.used = 0b110111;
        p.stages[0].info.constant_buffer_descriptors = {{0}, {3}};
        p.stages[1].vk_stage = VK_SHADER_STAGE_FRAGMENT_BIT;
    }
    bool capture() { return glass_snapshot(VK_NULL_HANDLE, p, s, d, inputs); }
};

void check_bytes(VkBuffer b, uint64_t at, uint64_t n, uint8_t value) {
    REQUIRE((b == buffer(first) || b == buffer(second)));
    REQUIRE(at + n <= (b == buffer(first) ? first.size() : second.size()));
    auto* bytes = reinterpret_cast<const uint8_t*>(b) + at;
    CHECK(std::all_of(bytes, bytes + n, [value](uint8_t v) { return v == value; }));
}
}

TEST_CASE("the snapshot owns indices, only consumed vertex streams, and each used vertex uniform") {
    Fixture f;
    std::fill_n(guest.begin() + 48, 192, 0x11);
    std::fill_n(guest.begin() + 512, 256, 0x22);
    std::fill_n(guest.begin() + 1024, 80, 0x33);
    std::fill_n(guest.begin() + 1280, 64, 0x44);
    REQUIRE(f.capture());
    CHECK(events == "EBCCCCB");
    CHECK(ub_prog_key == 0);
    std::fill(guest.begin(), guest.end(), 0xff);  // the next command overwrites every binding
    const auto& in = f.inputs;
    CHECK((in.indices.buffer == buffer(first) && in.indices.size == 192));
    CHECK((in.vertex[0].buffer == buffer(first) && in.vertex[0].size == 256));
    CHECK((in.vertex[4].buffer == buffer(second) && in.vertex[4].size == 80));
    CHECK_FALSE(bool(in.vertex[6]));
    check_bytes(in.indices.buffer, in.indices.offset, 192, 0x11);
    check_bytes(in.vertex[0].buffer, in.vertex[0].offset, 256, 0x22);
    check_bytes(in.vertex[4].buffer, in.vertex[4].offset, 80, 0x33);
    const auto& uploaded = in.uniforms[0];
    const auto& bound = in.uniforms[3];
    CHECK((uploaded.buffer == buffer(second) && uploaded.offset == 256 && uploaded.range == 64));
    CHECK((bound.offset % 256 == 0 && bound.range == 64));
    check_bytes(uploaded.buffer, uploaded.offset, 64, 0x77);
    check_bytes(bound.buffer, bound.offset, 64, 0x44);
}

TEST_CASE("the original draw secures the vertex descriptors before deferral") {
    Fixture f;
    SUBCASE("a full pool refuses the snapshot without disturbing the native draw") {
        allocation = VK_ERROR_OUT_OF_POOL_MEMORY;
        CHECK_FALSE(f.capture());
        CHECK(events.empty());
        CHECK(updates == 0);
    }
    SUBCASE("a pooled vertex set consumes only its two uniform descriptors") {
        REQUIRE(f.capture());
        CHECK(cur->pool_sets == 1);
        CHECK(cur->pool_descs[0] == 2);
        CHECK(cur->pool_descs[2] == 0);
        CHECK(updates == 1);
        allocation = VK_ERROR_OUT_OF_POOL_MEMORY;
        f.inputs.bind(VK_NULL_HANDLE, f.p);
        CHECK(allocations == 1);
        CHECK(updates == 1);
        CHECK(binds == 1);
        CHECK(pushes == 0);
        REQUIRE(vertex_banks.size() == 2);
        CHECK(vertex_banks[1].offset == f.inputs.uniforms[3].offset);
    }
    SUBCASE("a pushed vertex set needs no pool") {
        allocation = VK_ERROR_OUT_OF_POOL_MEMORY;
        f.p.push = true;
        REQUIRE(f.capture());
        CHECK(cur->pool_sets == 0);
        CHECK(pushes == 0);
        const auto moved = f.inputs;
        f.inputs = {};
        moved.bind(VK_NULL_HANDLE, f.p);
        CHECK(allocations == 0);
        CHECK(pushes == 1);
        REQUIRE(vertex_banks.size() == 2);
        CHECK(vertex_banks[0].buffer == moved.uniforms[0].buffer);
        CHECK(vertex_banks[1].buffer == moved.uniforms[3].buffer);
        CHECK(vertex_banks[1].offset == moved.uniforms[3].offset);
    }
    SUBCASE("no vertex banks need no set") {
        allocation = VK_ERROR_OUT_OF_POOL_MEMORY;
        f.p.stages[0].info.constant_buffer_descriptors.clear();
        REQUIRE(f.capture());
        f.inputs.bind(VK_NULL_HANDLE, f.p);
        CHECK(allocations + pushes + binds == 0);
        CHECK(cur->pool_sets == 0);
    }
    SUBCASE("fragment bindings before the vertex stage cannot be omitted") {
        std::swap(f.p.stages[0], f.p.stages[1]);
        CHECK_FALSE(f.capture());
        CHECK(events.empty());
    }
    SUBCASE("every push write fits the fixed array") {
        f.p.stages[0].info.constant_buffer_descriptors.resize(20, {0});
        CHECK_FALSE(f.capture());
        CHECK(events.empty());
    }
}

TEST_CASE("batched uniform reads finish at the original draw, including on refusal") {
    Fixture f;
    std::fill_n(guest.begin() + 1536, 64, 0x55);
    auto& banks = f.p.stages[0].info.constant_buffer_descriptors;
    banks = {{6}};
    SUBCASE("recorded") {
        REQUIRE(f.capture());
        std::fill_n(guest.begin() + 1536, 64, 0xee);
        const auto& u = f.inputs.uniforms[6];
        check_bytes(u.buffer, u.offset, 64, 0x55);
    }
    SUBCASE("later descriptor missing") {
        banks.push_back({18});
        CHECK_FALSE(f.capture());
        CHECK(events.empty());
    }
    CHECK(pending_read == nullptr);
}

TEST_CASE("the copy budget includes indices and all external uniform ranges") {
    Fixture f;
    f.d.itype = 2;
    f.s.vbuf[0].size = limit - 384 - 80 - 64;
    SUBCASE("exactly one MiB, including 32-bit indices") {
        REQUIRE(f.capture());
        CHECK(f.inputs.indices.size == 384);
    }
    SUBCASE("the final uniform crosses the budget") {
        f.s.vbuf[0].size++;
        CHECK_FALSE(f.capture());
        CHECK(events.empty());
    }
}

TEST_CASE("refusal leaves the pass open and records no partial transfers") {
    Fixture f;
    SUBCASE("no room for the last vertex stream") { grow = false; }
    SUBCASE("missing last uniform") { f.p.stages[0].info.constant_buffer_descriptors.push_back({18}); }
    SUBCASE("unbounded vertex range") { f.s.vbuf[4].size = UINT64_MAX; }
    SUBCASE("empty vertex range") { f.s.vbuf[0].size = 0; }
    SUBCASE("unmapped index buffer") { f.d.ibuf = base + guest.size(); }
    SUBCASE("missing index address") { f.d.ibuf = 0; }
    CHECK_FALSE(f.capture());
    CHECK(events.empty());
    CHECK(ub_prog_key == 0);
}

TEST_CASE("only ordinary vertex banks may be consumed by a deferred vertex shader") {
    Fixture f;
    auto& vs = f.p.stages[0];
    f.p.stages[1].info.texture_descriptors.push_back(1);  // replaced fragment resources are irrelevant
    REQUIRE(glass_can_defer(f.p));
    SUBCASE("global reads") { vs.info.uses_global_memory = true; }
    SUBCASE("storage") { vs.info.storage_buffers_descriptors.push_back(1); }
    SUBCASE("textures") { vs.info.texture_descriptors.push_back(1); }
    SUBCASE("images") { vs.info.image_descriptors.push_back(1); }
    SUBCASE("texture buffers") { vs.info.texture_buffer_descriptors.push_back(1); }
    SUBCASE("image buffers") { vs.info.image_buffer_descriptors.push_back(1); }
    SUBCASE("geometry") { vs.vk_stage = VK_SHADER_STAGE_GEOMETRY_BIT; }
    SUBCASE("bank array") { vs.info.constant_buffer_descriptors.push_back({3, 2}); }
    SUBCASE("bank beyond the descriptor array") { vs.info.constant_buffer_descriptors.push_back({19}); }
    CHECK_FALSE(glass_can_defer(f.p));
}

TEST_CASE("virtual aliases conflict, adjacent ranges do not, and missing mappings fail closed") {
    host->gpu_ptr = [](uint64_t gpu, uint64_t* avail) -> uint8_t* {
        if (gpu < virt || gpu - virt >= 512) return nullptr;
        *avail = 512 - (gpu - virt);
        return guest.data() + (gpu - virt);
    };
    host->gpu_guest = [](uint64_t gpu) { return base + gpu - virt; };
    CHECK_FALSE(glass_overlaps(base, 64, base + 64, 64));
    CHECK_FALSE(glass_overlaps(virt + 64, 64, base, 64));
    CHECK(glass_overlaps(base, 64, virt + 63, 64));
    CHECK(glass_overlaps(virt + 63, 64, base, 64));
    CHECK(glass_overlaps(virt + 480, 64, base, 64));
    CHECK(glass_overlaps(base, 64, virt + 4096, 8));
    CHECK(glass_overlaps(0, 64, base, 64));
    CHECK(glass_overlaps(base, 0, base + 4096, 64));
}
