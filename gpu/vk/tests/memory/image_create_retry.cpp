// create_image of vk_vma.cpp (cut), against a stand-in VMA that refuses the calls a case asks it to: an image the images' 8 MB
// blocks refuse is asked once more as a memory object of its own (only beside those blocks, and not when the caller asked for
// one already), and a refused retry goes on to VMA's own blocks; each such retry is told in the log, a pool's success is not.
// Also covers the cold-path target VRAM rescue ladder, kill switch invariance, and non-target exclusion.
#include "self_run.h"
#include "std_all.h"
#include "gpu/vk/memory_priority.h"
#include "gpu/vk/vram_spill_retry.h"
constexpr int VK_SUCCESS = 0, VK_ERROR_OUT_OF_DEVICE_MEMORY = -2;
constexpr uint32_t VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT = 1;
constexpr uint32_t VMA_ALLOCATION_CREATE_WITHIN_BUDGET_BIT = 2, VMA_ALLOCATION_CREATE_DEDICATED_MEMORY_BIT = 4;
constexpr int VMA_MEMORY_USAGE_UNKNOWN = 0, VMA_MEMORY_USAGE_AUTO = 1, VMA_MEMORY_USAGE_AUTO_PREFER_DEVICE = 2;
#define VK_NULL_HANDLE nullptr
using VkResult = int;
using VkDeviceSize = uint64_t;
using VkImage = void*;
struct Pool { int unused; };
using VmaPool = Pool*;
struct Allocation { int unused; };
using VmaAllocation = Allocation*;
struct VkMemoryRequirements { VkDeviceSize size, alignment; uint32_t memoryTypeBits; };
struct VkImageCreateInfo {
    struct { uint32_t width, height, depth = 1; } extent{};
    int format{};
    uint32_t arrayLayers = 1, samples = 1;
};
struct VmaAllocationCreateInfo {
    uint32_t flags{}, requiredFlags{};
    int usage{};
    float priority{};
    VmaPool pool{};
    void* pUserData{};
};
int req_calls = 0;
struct ImageNeed {
    const VkImageCreateInfo* ci;
    const VkMemoryRequirements* get() { req_calls++; static const VkMemoryRequirements mr{8ull << 20, 4096, 1}; return &mr; }
};
bool image_requirements(const VkImageCreateInfo&, VkMemoryRequirements* out) { req_calls++; *out = {8ull << 20, 4096, 1}; return true; }
struct { bool memory_budget = true; } dev;
int vma;
Pool the_pool, the_target_pool;
Allocation the_allocation;
VmaPool target_image_pool{};
bool image_pool_small = true;
bool refuse_pool, refuse_own, refuse_default, refuse_no_budget, refuse_sysmem;
int succeed_at_call = 0;
struct Call { VmaPool pool; uint32_t flags; int usage; };
Call calls[24];
int ncalls, told, rescued_told;
VmaPool images_pool() { return &the_pool; }
VmaPool image_pool_if_made() { return &the_pool; }
VmaPool textures_pool() { return nullptr; }
VmaPool target_images_pool() { return target_image_pool; }
VmaPool textures_pool_for(const VkImageCreateInfo&, ImageNeed*) { return nullptr; }
bool target_pool_takes(const VkImageCreateInfo&, ImageNeed*) { return true; }
uint64_t allocation_size(VmaAllocation) { return 8ull << 20; }
bool allocation_in_vram(VmaAllocation) { return true; }
char target_blocks_tag;
std::atomic<uint64_t> image_bytes[2]{};
struct TargetReclaim {
    uint64_t (*drain_pool)(uint64_t) = nullptr;
    uint64_t (*drain_staging)(uint64_t) = nullptr;
    uint64_t (*evict_cold)(uint64_t) = nullptr;
};
std::atomic<const TargetReclaim*> target_reclaim_fns{nullptr};
bool retry_enabled = true;
bool target_vram_retry_on() { return retry_enabled; }
uint64_t reap_held_vram = 0, reap_ret_bytes = 0;
int reap_calls = 0, pool_calls = 0, staging_calls = 0, evict_calls = 0;
void reaper_bytes(uint64_t images[2], uint64_t buffers[2]) {
    images[0] = reap_held_vram;
    images[1] = buffers[0] = buffers[1] = 0;
}
uint64_t reap_now(uint64_t, bool) {
    reap_calls++;
    reap_held_vram = 0;
    return reap_ret_bytes;
}
const memory_priority::Tiers& memory_tiers() { static const memory_priority::Tiers t{}; return t; }
void logf(const char* f, ...) {
    told += std::strstr(f, "not taken by the images' pool") != nullptr;
    rescued_told += std::strstr(f, "VRAM tight: rescued") != nullptr;
}
int vmaCreateImage(int, const VkImageCreateInfo*, const VmaAllocationCreateInfo* ai, VkImage* image, VmaAllocation* a, void*) {
    calls[ncalls++] = {ai->pool, ai->flags, ai->usage};
    if (succeed_at_call && ncalls == succeed_at_call) {
        *image = &the_allocation, *a = &the_allocation;
        return VK_SUCCESS;
    }
    const bool own = ai->flags & VMA_ALLOCATION_CREATE_DEDICATED_MEMORY_BIT;
    const bool budget = ai->flags & VMA_ALLOCATION_CREATE_WITHIN_BUDGET_BIT;
    const bool sysmem = ai->usage == VMA_MEMORY_USAGE_AUTO;
    if (sysmem ? refuse_sysmem : ai->pool ? refuse_pool : own ? refuse_own : budget ? refuse_default : refuse_no_budget)
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    *image = &the_allocation, *a = &the_allocation;
    return VK_SUCCESS;
}
#include "cut/image_create_retry.inc"
#define REQ(x) do { if (!(x)) { std::printf("FAIL %s: %s\n", c, #x); return 1; } } while (0)
static int run_case(const char* c) {
    const uint32_t own = VMA_ALLOCATION_CREATE_DEDICATED_MEMORY_BIT;
    const uint32_t bud = VMA_ALLOCATION_CREATE_WITHIN_BUDGET_BIT;
    target_image_pool = nullptr;
    refuse_pool = std::strcmp(c, "pool-ok") != 0;
    refuse_own = !std::strcmp(c, "both-refused") || !std::strcmp(c, "asked-own-refused");
    image_pool_small = std::strcmp(c, "override-blocks") != 0;
    const bool asked_own = !std::strncmp(c, "asked-own", 9);
    const bool is_target_case = !std::strncmp(c, "target-", 7);
    const bool is_non_target_oom = !std::strcmp(c, "non-target-no-dedicated");

    VkImageCreateInfo ci;
    ci.extent = {1024, 1024, 1};
    VkImage image{};
    VmaAllocation a{};
    if (is_target_case || is_non_target_oom) {
        image_pool_small = false;
        refuse_pool = refuse_default = refuse_no_budget = refuse_own = true;
        static const TargetReclaim kReclaim{
            [](uint64_t) -> uint64_t { pool_calls++; return 8ull << 20; },
            [](uint64_t) -> uint64_t { staging_calls++; return 32ull << 20; },
            [](uint64_t) -> uint64_t { evict_calls++; return 24ull << 20; },
        };
        target_reclaim_fns.store(&kReclaim, std::memory_order_release);
        if (!std::strcmp(c, "target-dedicated-rescue")) {
            target_image_pool = &the_target_pool;
            succeed_at_call = 4;   // pool, default+budget, default-no-budget, then dedicated DEVICE_LOCAL
            REQ(create_image(ci, image, a, false, true, false, nullptr));
            REQ(ncalls == 4 && (calls[3].flags & own) && !(calls[3].flags & bud) && rescued_told == 1);
            REQ(reap_calls == 0 && pool_calls == 0 && staging_calls == 0 && evict_calls == 0);
        } else if (!std::strcmp(c, "target-reclaim-dispatch")) {
            target_image_pool = &the_target_pool;
            reap_held_vram = 8ull << 20;   // reap_now returns 0 (suballocated), delta reports 8 MB!
            reap_ret_bytes = 0;
            succeed_at_call = 6;   // 1:pool, 2:def+bud, 3:def, 4:ded, 5:reap->ded, 6:reap->pool retry
            REQ(create_image(ci, image, a, false, true, false, nullptr));
            REQ(ncalls == 6 && calls[5].pool == &the_target_pool && !(calls[5].flags & bud) && rescued_told == 1);
            REQ(reap_calls == 1 && pool_calls == 0 && staging_calls == 0 && evict_calls == 0);
        } else if (!std::strcmp(c, "target-retry-off")) {
            target_image_pool = &the_target_pool;
            retry_enabled = false;
            REQ(create_image(ci, image, a, false, true, false, nullptr));
            REQ(ncalls == 4 && calls[3].usage == VMA_MEMORY_USAGE_AUTO && rescued_told == 0);
            REQ(req_calls == 0 && reap_calls == 0 && pool_calls == 0 && staging_calls == 0 && evict_calls == 0);
        } else if (!std::strcmp(c, "target-sysmem-fallback")) {
            target_image_pool = &the_target_pool;
            REQ(create_image(ci, image, a, false, true, false, nullptr));
            REQ(calls[ncalls - 1].usage == VMA_MEMORY_USAGE_AUTO && rescued_told == 0);
            REQ(reap_calls == 1 && pool_calls == 1 && staging_calls == 1 && evict_calls == 1);
        } else if (is_non_target_oom) {
            REQ(create_image(ci, image, a, false, false, false, nullptr));
            REQ(ncalls == 4 && calls[3].usage == VMA_MEMORY_USAGE_AUTO && !(calls[3].flags & own) && rescued_told == 0);
            REQ(req_calls == 0 && reap_calls == 0 && pool_calls == 0 && staging_calls == 0 && evict_calls == 0);
        }
        return 0;
    }

    const bool ok = create_image(ci, image, a, asked_own, false, false, nullptr);
    REQ(ok);
    if (!std::strcmp(c, "pool-ok")) {
        REQ(ncalls == 1 && calls[0].pool == &the_pool && !(calls[0].flags & own) && told == 0);
    } else if (!std::strcmp(c, "own-memory")) {   // (the 8 MB blocks refuse it: one of its own, no pool, and told)
        REQ(ncalls == 2 && calls[0].pool == &the_pool && !(calls[0].flags & own));
        REQ(calls[1].pool == nullptr && (calls[1].flags & own) && told == 1);
    } else if (!std::strcmp(c, "both-refused")) {   // (and then VMA's own blocks: no pool, not dedicated)
        REQ(ncalls == 3 && calls[1].pool == nullptr && (calls[1].flags & own));
        REQ(calls[2].pool == nullptr && !(calls[2].flags & own) && told == 1);
    } else if (!std::strcmp(c, "override-blocks")) {   // (an override pool's refusal goes straight on to VMA's blocks)
        REQ(ncalls == 2 && calls[0].pool == &the_pool && calls[1].pool == nullptr && !(calls[1].flags & own) && told == 0);
    } else if (!std::strcmp(c, "asked-own")) {   // (the caller's own memory object first, made: nothing more)
        REQ(ncalls == 1 && calls[0].pool == nullptr && (calls[0].flags & own) && told == 0);
    } else if (!std::strcmp(c, "asked-own-refused")) {   // (refused: the pool, with no retry of its own, then VMA's blocks)
        REQ(ncalls == 3 && calls[1].pool == &the_pool && calls[2].pool == nullptr && !(calls[2].flags & own) && told == 0);
    }
    return 0;
}

TEST_CASE("create_image: the pool, the memory object of its own beside the 8 MB blocks, VMA's blocks last") {
    for (const char* c : {"pool-ok", "own-memory", "both-refused", "override-blocks", "asked-own", "asked-own-refused",
                          "target-dedicated-rescue", "target-reclaim-dispatch", "target-retry-off", "target-sysmem-fallback",
                          "non-target-no-dedicated"}) {
        CAPTURE(c);
        const SelfRun r = run_self(c);
        CHECK_MESSAGE(r.status == 0, r.out);
    }
}

LS_SELF_MAIN(run_case)
