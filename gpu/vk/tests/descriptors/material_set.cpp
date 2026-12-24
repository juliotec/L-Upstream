// The material descriptor path from vk_draw.cpp with submitted uniforms and a finite recording pool.
#include "check.h"
#include "std_all.h"
#include <new>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

namespace {
constexpr int kNvnStages = 6;
struct Binding { uint64_t addr = 4096, size = 44; };
struct NvnState { Binding ubo[kNvnStages][16]{}; };
struct Stage {
    VkShaderStageFlagBits vk_stage = VK_SHADER_STAGE_FRAGMENT_BIT;
    int nvn_stage = 4;
    struct { uint32_t constant_buffer_used_sizes[19]{}; } info;
};
struct Program { Stage stages[1]; };
struct Targets { int color[1]{}, color_level[1]{}, color_layer[1]{}, width = 640, height = 480; };
namespace program_hooks {
struct Material { float params[32]{}; bool rigid_view = false; uint32_t buffer = 5, word = 8; };
}
struct Pools : std::vector<VkDescriptorPool> {
    bool reject = false;
    void push_back(VkDescriptorPool p) {
        if (reject) throw std::bad_alloc();
        std::vector<VkDescriptorPool>::push_back(p);
    }
};
struct Recording {
    VkDescriptorPool pool = VkDescriptorPool(1);
    Pools extra;
    uint32_t pool_sets = 0, pool_descs[6]{};
    VkBuffer stream = VkBuffer(1);
    uint8_t mapped[208]{};
} recording, *cur = &recording;
struct {
    VkDevice device{};
    struct { struct { uint64_t minUniformBufferOffsetAlignment = 16; } limits; } props;
} dev;
std::atomic<uint64_t> pools_extra{0};
struct Fixture {
    Program program;
    NvnState state;
    program_hooks::Material hook;
    float rgb[3]{0.25f, 0.5f, 0.75f};
    bool readable = true, space = true, create = true, scene = true;
    int backgrounds = 0, writes = 0, uploads = 0, made = 0, destroyed = 0;
    VkResult first = VK_SUCCESS, retry = VK_SUCCESS;
    std::vector<VkDescriptorPool> attempts;
    VkDescriptorSet bind();
} f;
void reset() {
    f = Fixture{};
    f.program.stages[0].info.constant_buffer_used_sizes[5] = 44;
    recording = Recording{};
    pools_extra = 0;
}
bool ub_read(uint64_t at, void* dst, uint64_t bytes) {
    if (!f.readable || at < 4128 || at > 4140 || bytes > 4140 - at) return false;
    std::memcpy(dst, reinterpret_cast<const uint8_t*>(f.rgb) + (at - 4128), bytes);
    return true;
}
// The legacy word reader returns zero for both an unreadable word and a genuine zero.
[[maybe_unused]] uint32_t stage_cbuf_word(const NvnState&, const Stage&, uint32_t, uint32_t offset) {
    uint32_t word = 0;
    ub_read(4096 + offset, &word, sizeof word);
    return word;
}
bool glass_view(const NvnState&, float*) { return false; }
VkDescriptorSetLayout glass_layout() { return VkDescriptorSetLayout(1); }
namespace reactive {
VkImageView material_background(VkCommandBuffer, int, int, int, int, int) {
    ++f.backgrounds;
    return f.scene ? VkImageView(1) : VK_NULL_HANDLE;
}
}
[[maybe_unused]] bool stream_reserve(uint64_t, uint64_t) { return f.space; }
uint64_t stream_alloc(uint64_t n, uint64_t) {
    if (!f.space || n != sizeof recording.mapped) return UINT64_MAX;
    ++f.uploads;
    return 0;
}
[[maybe_unused]] VkDescriptorPool make_pool() { ++f.made; return f.create ? VkDescriptorPool(2) : VK_NULL_HANDLE; }
[[maybe_unused]] void vkDestroyDescriptorPool(VkDevice, VkDescriptorPool pool, const VkAllocationCallbacks*) {
    CHECK(pool == VkDescriptorPool(2));
    ++f.destroyed;
}
VkResult vkAllocateDescriptorSets(VkDevice, const VkDescriptorSetAllocateInfo* ai, VkDescriptorSet* out) {
    f.attempts.push_back(ai->descriptorPool);
    const VkResult result = ai->descriptorPool == recording.pool ? f.first : f.retry;
    if (result == VK_SUCCESS) *out = VkDescriptorSet(3);
    return result;
}
void vkUpdateDescriptorSets(VkDevice, uint32_t n, const VkWriteDescriptorSet* writes, uint32_t, const VkCopyDescriptorSet*) {
    REQUIRE(n == 2);
    CHECK(writes[0].descriptorType == VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER);
    CHECK(writes[1].descriptorType == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER);
    ++f.writes;
}
#include "cut/material_set.inc"
VkDescriptorSet Fixture::bind() {
    return glass_set(VK_NULL_HANDLE, program, state, Targets{}, hook);
}
}

TEST_CASE("a requested material tint needs all three submitted words in the bound fragment bank") {
    reset();
    auto& bank = f.state.ubo[4][2];
    SUBCASE("short declaration") { f.program.stages[0].info.constant_buffer_used_sizes[5] = 43; }
    SUBCASE("missing address") { bank.addr = 0; }
    SUBCASE("unknown range") { bank.size = 0; }
    SUBCASE("last byte outside the binding") { bank.size = 43; }
    SUBCASE("invalid fragment stage") { f.program.stages[0].nvn_stage = -1; }
    SUBCASE("wrapped address") { bank.addr = UINT64_MAX - 34; }
    SUBCASE("unreadable submission") { f.readable = false; }
    SUBCASE("nonfinite blue") { f.rgb[2] = INFINITY; }
    CHECK(f.bind() == VK_NULL_HANDLE);
    CHECK(f.attempts.empty());
    CHECK(f.backgrounds == 0);
    CHECK(f.uploads == 0);
    CHECK(f.writes == 0);
}

TEST_CASE("the submitted tint distinguishes black from an omitted selector") {
    reset();
    SUBCASE("exact end of binding") {}
    SUBCASE("valid black") { std::fill_n(f.rgb, 3, 0.f); }
    SUBCASE("no tint requested") { f.hook.buffer = f.hook.word = 0; f.readable = false; }
    REQUIRE(f.bind() != VK_NULL_HANDLE);
    float tint[4];
    std::memcpy(tint, recording.mapped + 128, sizeof tint);
    for (int c = 0; c < 3; ++c) CHECK(tint[c] == (f.hook.buffer ? f.rgb[c] : 0.f));
    CHECK(tint[3] == (f.hook.buffer ? 1.f : 0.f));
    CHECK(f.made == 0);
    CHECK(recording.pool_sets == 1);
    CHECK(recording.pool_descs[0] == 1);
    CHECK(recording.pool_descs[2] == 1);
}

TEST_CASE("a material continues in an extra pool and accounts for both descriptors once each") {
    reset();
    SUBCASE("exhausted") { f.first = VK_ERROR_OUT_OF_POOL_MEMORY; }
    SUBCASE("fragmented") { f.first = VK_ERROR_FRAGMENTED_POOL; }
    REQUIRE(f.bind() != VK_NULL_HANDLE);
    REQUIRE(recording.extra.size() == 1);
    CHECK(recording.extra.back() == VkDescriptorPool(2));
    REQUIRE(f.bind() != VK_NULL_HANDLE);
    REQUIRE(f.attempts.size() == 3);
    CHECK(f.attempts[0] == recording.pool);
    CHECK(f.attempts[1] == recording.extra.back());
    CHECK(f.attempts[2] == recording.extra.back());
    CHECK(f.made == 1);
    CHECK(f.destroyed == 0);
    CHECK(pools_extra.load() == 1);
    CHECK(recording.pool_sets == 2);
    CHECK(recording.pool_descs[0] == 2);
    CHECK(recording.pool_descs[2] == 2);
    CHECK(f.writes == 2);
}

TEST_CASE("failed material reservations leave no extra pool, upload or scene request") {
    reset();
    f.first = VK_ERROR_OUT_OF_POOL_MEMORY;
    SUBCASE("no stream space") { f.space = false; }
    SUBCASE("pool creation failed") { f.create = false; }
    SUBCASE("second allocation failed") { f.retry = VK_ERROR_OUT_OF_POOL_MEMORY; }
    SUBCASE("recording cannot retain the pool") { recording.extra.reject = true; }
    CHECK(f.bind() == VK_NULL_HANDLE);
    CHECK(f.made == int(f.space));
    CHECK(f.destroyed == int(f.space && f.create));
    CHECK(recording.extra.empty());
    CHECK(pools_extra.load() == 0);
    CHECK(recording.pool_sets == 0);
    CHECK(recording.pool_descs[0] == 0);
    CHECK(recording.pool_descs[2] == 0);
    CHECK(f.backgrounds == 0);
    CHECK(f.uploads == 0);
    CHECK(f.writes == 0);
}

TEST_CASE("a driver failure is not pool exhaustion") {
    reset();
    f.first = VK_ERROR_DEVICE_LOST;
    CHECK(f.bind() == VK_NULL_HANDLE);
    CHECK(f.attempts.size() == 1);
    CHECK(f.made == 0);
    CHECK(f.backgrounds == 0);
    CHECK(recording.pool_sets == 0);
}

TEST_CASE("a missing scene leaves the allocated set accounted for but no upload or writes") {
    reset();
    f.scene = false;
    CHECK(f.bind() == VK_NULL_HANDLE);
    CHECK(recording.pool_sets == 1);
    CHECK(recording.pool_descs[0] == 1);
    CHECK(recording.pool_descs[2] == 1);
    CHECK(f.uploads == 0);
    CHECK(f.writes == 0);
}
