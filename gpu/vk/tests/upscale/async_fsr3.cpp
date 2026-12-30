// AMD async compute FSR 3.1 policy, behavioral scheduler, and Vulkan hazard invariants (gpu/vk/async_upscale_policy.h,
// vk_async_upscale.cpp, vk_fsr3.cpp, vk_main.cpp, vk_temporal.cpp, vk_sharpen.cpp, vk_replay.cpp):
//  1. Vendor & default-on queue creation policy (AMD 0x1002 and NVIDIA 0x10DE default ON with RX_VK_ASYNC_FSR=0 to
//     disable, Intel off in v1, non-NGX builds cleanly enabled for AMD).
//  2. Compute-only queue selection without colliding with RX_VK_PRESENT_QUEUE or pre-25.1 RADV dma_buf_sparse_queue.
//  3. Compute-only entry barrier mask stripping (no COLOR/DEPTH attachment write bits or graphics stages on compute).
//  4. Dedicated compute UBO ring slot acquisition, alignment (incl. nonCoherentAtomSize), wrap-around, and backpressure.
//  5. Dual-timeline image retirement (real vk_fsr3.cpp drop_image/free_dead waits for BOTH graphics and async compute timelines).
//  6. Reversed tail-depth model flip for RCAS depth-aware sharpening.
//  7. Real behavioral scheduler test (cut from vk_async_upscale.cpp): normal flow, refusal before hold, refusal after hold,
//     later unrelated refusal (valid job still runs!), vkEndCommandBuffer failure + discard rollback, and timeout recovery.
//  8. Source wiring checks (CONCURRENT gated on fsr3_async_on, direct ::vkx:: compute recording, bounded idle wait, fallbacks).
#include "check.h"
#include "source_text.h"
#include "std_all.h"
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

#include "async_upscale_policy.h"
#include "world_depth.h"

namespace policy = lsvk::async_upscale_policy;

// --- Dual-timeline retirement harness using the real vk_fsr3.cpp drop_image/free_dead cut ---
namespace ret_harness {
typedef struct VmaAllocation_T* VmaAllocation;
static uint64_t g_gfx_retire = 10;
static uint64_t g_gfx_done = 0;
static uint64_t g_async_retire = 0;
static uint64_t g_async_done = 0;
static int g_destroyed_images = 0;
static int g_destroyed_views = 0;
static struct { VkDevice device = VK_NULL_HANDLE; } dev;

static void vkDestroyImageView(VkDevice, VkImageView, const VkAllocationCallbacks*) { g_destroyed_views++; }
namespace lsvk {
static void destroy_image(VkImage, VmaAllocation) { g_destroyed_images++; }
} // namespace lsvk
static uint64_t vk_retirement_value() { return g_gfx_retire; }
static uint64_t vk_timeline_completed() { return g_gfx_done; }
static uint64_t dlss_async_retirement_value() { return g_async_retire; }
static uint64_t dlss_async_completed() { return g_async_done; }

#include "cut/fsr3_drs_image.inc"
;
static struct { std::vector<std::pair<uint64_t, Image>> dead; } g;
#include "cut/fsr3_ret_backend.inc"

static void reset_harness() {
    g.dead.clear();
    g_gfx_retire = 10;
    g_gfx_done = 0;
    g_async_retire = 0;
    g_async_done = 0;
    g_destroyed_images = 0;
    g_destroyed_views = 0;
}
} // namespace ret_harness

// --- Behavioral async scheduler harness executing the real vk_async_upscale.cpp cut over stubbed Vulkan ---
namespace sched_harness {
struct SubRec {
    VkCommandBuffer cmd = VK_NULL_HANDLE;
    uint64_t wait_val = 0;
    uint64_t signal_val = 0;
};
struct FakeVk {
    uint64_t next_handle = 0x100;
    uint64_t tl_counter = 0;
    uint64_t rec_sent = 0;
    uint64_t frame_no = 1;
    uint64_t last_wait_on = 0;
    VkResult end_cb_result = VK_SUCCESS;
    VkResult submit_result = VK_SUCCESS;
    bool device_lost_called = false;
    std::vector<SubRec> submitted;
    std::vector<uint64_t> cpu_signals;
    std::vector<uint64_t> waited_tl;
};
static FakeVk fk;

struct { VkDevice device = reinterpret_cast<VkDevice>(uintptr_t(0x1)); } dev;
static VkQueue g_dlss_async_queue = reinterpret_cast<VkQueue>(uintptr_t(0x2));
static uint32_t g_dlss_async_family = 1;
static std::atomic<bool> g_dlss_async_live{false};
static VkSemaphore g_rec_tl = reinterpret_cast<VkSemaphore>(uintptr_t(0x3));

static uint64_t dlss_async_rec_sent() { return fk.rec_sent; }
static VkSemaphore dlss_async_rec_timeline() { return g_rec_tl; }
static void dlss_async_wait_on(uint64_t v) { fk.last_wait_on = v; }
static uint64_t texture_frame_no() { return fk.frame_no; }
static void logf(const char*, ...) {}
static void device_lost(const char* = nullptr) { fk.device_lost_called = true; }
static std::chrono::milliseconds async_due_timeout() { return std::chrono::milliseconds(5); }

namespace vkx {
static VkResult vkCreateCommandPool(VkDevice, const VkCommandPoolCreateInfo*, const VkAllocationCallbacks*,
                                    VkCommandPool* out) {
    *out = reinterpret_cast<VkCommandPool>(uintptr_t(++fk.next_handle));
    return VK_SUCCESS;
}
static VkResult vkAllocateCommandBuffers(VkDevice, const VkCommandBufferAllocateInfo*, VkCommandBuffer* out) {
    *out = reinterpret_cast<VkCommandBuffer>(uintptr_t(++fk.next_handle));
    return VK_SUCCESS;
}
static VkResult vkCreateSemaphore(VkDevice, const VkSemaphoreCreateInfo*, const VkAllocationCallbacks*,
                                  VkSemaphore* out) {
    *out = reinterpret_cast<VkSemaphore>(uintptr_t(++fk.next_handle));
    return VK_SUCCESS;
}
static VkResult vkResetCommandPool(VkDevice, VkCommandPool, VkCommandPoolResetFlags) { return VK_SUCCESS; }
static VkResult vkBeginCommandBuffer(VkCommandBuffer, const VkCommandBufferBeginInfo*) { return VK_SUCCESS; }
static VkResult vkEndCommandBuffer(VkCommandBuffer) { return fk.end_cb_result; }
static void vkCmdPipelineBarrier2(VkCommandBuffer, const VkDependencyInfo*) {}
static VkResult vkGetSemaphoreCounterValue(VkDevice, VkSemaphore, uint64_t* out) {
    *out = fk.tl_counter;
    return VK_SUCCESS;
}
static VkResult vkWaitSemaphores(VkDevice, const VkSemaphoreWaitInfo* wi, uint64_t) {
    const uint64_t v = wi->pValues[0];
    fk.waited_tl.push_back(v);
    if (fk.tl_counter < v) fk.tl_counter = v;   // (prior compute jobs complete before CPU signal)
    return VK_SUCCESS;
}
static VkResult vkSignalSemaphore(VkDevice, const VkSemaphoreSignalInfo* gi) {
    fk.cpu_signals.push_back(gi->value);
    if (gi->value > fk.tl_counter) fk.tl_counter = gi->value;
    return VK_SUCCESS;
}
static VkResult vkQueueSubmit2(VkQueue, uint32_t, const VkSubmitInfo2* si, VkFence) {
    if (fk.submit_result != VK_SUCCESS) return fk.submit_result;
    SubRec r{};
    r.cmd = si->pCommandBufferInfos[0].commandBuffer;
    r.wait_val = si->pWaitSemaphoreInfos[0].value;
    r.signal_val = si->pSignalSemaphoreInfos[0].value;
    fk.submitted.push_back(r);
    if (r.signal_val > fk.tl_counter) fk.tl_counter = r.signal_val;   // (simulated GPU completion)
    return VK_SUCCESS;
}
} // namespace vkx

void dlss_async_due(uint64_t sent);
bool dlss_async_submit_move(const char* engine_label, const char* why_not, bool ready,
                            const std::function<bool(VkCommandBuffer, uint64_t)>& record,
                            std::function<void()> on_discard = {});
namespace async_upscale_policy = ::lsvk::async_upscale_policy;
} // namespace sched_harness

// Provide ::vkx:: aliases pointing at sched_harness::vkx so the cut compiles verbatim.
namespace vkx {
using sched_harness::vkx::vkAllocateCommandBuffers;
using sched_harness::vkx::vkBeginCommandBuffer;
using sched_harness::vkx::vkCmdPipelineBarrier2;
using sched_harness::vkx::vkCreateCommandPool;
using sched_harness::vkx::vkCreateSemaphore;
using sched_harness::vkx::vkEndCommandBuffer;
using sched_harness::vkx::vkGetSemaphoreCounterValue;
using sched_harness::vkx::vkQueueSubmit2;
using sched_harness::vkx::vkResetCommandPool;
using sched_harness::vkx::vkSignalSemaphore;
using sched_harness::vkx::vkWaitSemaphores;
} // namespace vkx

namespace sched_harness {
#include "cut/async_upscale_scheduler.inc"

static void reset_scheduler() {
    fk = FakeVk{};
    g_dlss_async_live.store(false, std::memory_order_relaxed);
    AsyncUpscale& a = async_state();
    a.failed.store(false, std::memory_order_relaxed);
    a.tl.store(VK_NULL_HANDLE, std::memory_order_relaxed);
    a.sent = 0;
    a.due = 0;
    for (uint64_t& s : a.aborted_seqs) s = 0;
    a.aborted_head = 0;
    a.on_discard = {};
    a.pending = false;
    a.live_since = 0;
}

static void warm_up_8_frames() {
    for (int f = 0; f < 8; f++) {
        fk.frame_no++;
        CHECK(!dlss_async_submit_move("FSR 3.1", nullptr, true,
                                      [](VkCommandBuffer, uint64_t) { return true; }));
    }
}
} // namespace sched_harness

TEST_CASE("AMD and NVIDIA async compute queue creation and default policy") {
    // Default RX_VK_ASYNC_FSR policy: ON on supported vendors (AMD and NVIDIA), OFF elsewhere (Intel);
    // explicit RX_VK_ASYNC_FSR=0 disables on AMD and NVIDIA.
    CHECK(policy::fsr3_async_default(policy::kVendorAmd));
    CHECK(policy::fsr3_async_default(policy::kVendorNvidia));
    CHECK(!policy::fsr3_async_default(0x8086));
    CHECK(policy::fsr3_async_resolved(-1, policy::kVendorAmd));
    CHECK(!policy::fsr3_async_resolved(0, policy::kVendorAmd));
    CHECK(policy::fsr3_async_resolved(1, policy::kVendorAmd));
    CHECK(policy::fsr3_async_resolved(-1, policy::kVendorNvidia));
    CHECK(!policy::fsr3_async_resolved(0, policy::kVendorNvidia));
    CHECK(policy::fsr3_async_resolved(1, policy::kVendorNvidia));
    CHECK(!policy::fsr3_async_resolved(-1, 0x8086));
    CHECK(!policy::fsr3_async_resolved(1, 0x8086));

    // Queue creation combines vendor, DLSS availability/switch, and resolved FSR 3.1 async state.
    const bool amd_default = policy::fsr3_async_resolved(-1, policy::kVendorAmd);
    const bool amd_off = policy::fsr3_async_resolved(0, policy::kVendorAmd);
    const bool nv_default = policy::fsr3_async_resolved(-1, policy::kVendorNvidia);
    const bool nv_fsr_off = policy::fsr3_async_resolved(0, policy::kVendorNvidia);

    // AMD: default-on even without NGX; RX_VK_ASYNC_FSR=0 disables queue creation.
    CHECK(policy::queue_wanted(policy::kVendorAmd, false, false, amd_default));
    CHECK(policy::queue_wanted(policy::kVendorAmd, true, true, amd_default));
    CHECK(!policy::queue_wanted(policy::kVendorAmd, false, false, amd_off));
    CHECK(!policy::queue_wanted(policy::kVendorAmd, true, true, amd_off));

    // NVIDIA: default-on for both DLSS (when built) and FSR 3.1; disabling both skips the queue.
    CHECK(policy::queue_wanted(policy::kVendorNvidia, true, true, nv_default));
    CHECK(policy::queue_wanted(policy::kVendorNvidia, false, false, nv_default));
    CHECK(policy::queue_wanted(policy::kVendorNvidia, true, false, nv_default));
    CHECK(policy::queue_wanted(policy::kVendorNvidia, true, true, nv_fsr_off));
    CHECK(!policy::queue_wanted(policy::kVendorNvidia, false, false, nv_fsr_off));
    CHECK(!policy::queue_wanted(policy::kVendorNvidia, true, false, nv_fsr_off));

    // Other vendors (e.g. Intel 0x8086): disabled in v1.
    CHECK(!policy::queue_wanted(0x8086, true, true, true));
}

TEST_CASE("compute-only queue selection avoids RX_VK_PRESENT_QUEUE and dma_buf_sparse_queue collisions") {
    VkQueueFamilyProperties radeon_860m[3]{};
    radeon_860m[0].queueFlags = VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT;
    radeon_860m[0].queueCount = 1;
    radeon_860m[1].queueFlags = VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT | VK_QUEUE_SPARSE_BINDING_BIT;
    radeon_860m[1].queueCount = 8;
    radeon_860m[2].queueFlags = VK_QUEUE_TRANSFER_BIT;
    radeon_860m[2].queueCount = 2;

    const auto p0 = policy::pick_compute_queue(radeon_860m, 3, UINT32_MAX, UINT32_MAX);
    CHECK(p0.family == 1);
    CHECK(p0.index == 0);

    const auto p1 = policy::pick_compute_queue(radeon_860m, 3, 1, UINT32_MAX);
    CHECK(p1.family == 1);
    CHECK(p1.index == 1);

    const auto p_sparse = policy::pick_compute_queue(radeon_860m, 3, UINT32_MAX, 1);
    CHECK(p_sparse.family == 1);
    CHECK(p_sparse.index == 1);

    VkQueueFamilyProperties single_compute[2]{};
    single_compute[0].queueFlags = VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT;
    single_compute[0].queueCount = 4;
    single_compute[1].queueFlags = VK_QUEUE_COMPUTE_BIT | VK_QUEUE_SPARSE_BINDING_BIT;
    single_compute[1].queueCount = 1;
    CHECK(policy::pick_compute_queue(single_compute, 2, 1, UINT32_MAX).family == UINT32_MAX);
    CHECK(policy::pick_compute_queue(single_compute, 2, UINT32_MAX, 1).family == UINT32_MAX);

    VkQueueFamilyProperties two_compute[3]{};
    two_compute[0].queueFlags = VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT;
    two_compute[0].queueCount = 1;
    two_compute[1].queueFlags = VK_QUEUE_COMPUTE_BIT;
    two_compute[1].queueCount = 1;
    two_compute[2].queueFlags = VK_QUEUE_COMPUTE_BIT;
    two_compute[2].queueCount = 2;
    const auto p3 = policy::pick_compute_queue(two_compute, 3, 1, UINT32_MAX);
    CHECK(p3.family == 2);
    CHECK(p3.index == 0);
}

TEST_CASE("compute-only entry barrier strips graphics attachment access masks") {
    const auto gfx = policy::fsr3_entry_barrier_masks(false);
    CHECK((gfx.src_access & VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT) != 0);
    CHECK((gfx.src_access & VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT) != 0);
    CHECK((gfx.src_access & VK_ACCESS_2_SHADER_WRITE_BIT) != 0);
    CHECK((gfx.src_access & VK_ACCESS_2_TRANSFER_WRITE_BIT) != 0);

    const auto comp = policy::fsr3_entry_barrier_masks(true);
    constexpr VkAccessFlags2 kGraphicsOnlyAccess =
        VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT |
        VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_READ_BIT | VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT;
    CHECK((comp.src_access & kGraphicsOnlyAccess) == 0);
    CHECK((comp.dst_access & kGraphicsOnlyAccess) == 0);
    CHECK((comp.src_stage & VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT) == 0);
    CHECK((comp.dst_stage & VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT) == 0);
    CHECK((comp.src_access & VK_ACCESS_2_SHADER_WRITE_BIT) != 0);
    CHECK((comp.src_access & VK_ACCESS_2_TRANSFER_WRITE_BIT) != 0);
    CHECK((comp.dst_stage & VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT) != 0);
    CHECK((comp.dst_stage & VK_PIPELINE_STAGE_2_TRANSFER_BIT) != 0);
}

TEST_CASE("compute UBO ring slot acquisition, alignment, wrap-around, and backpressure") {
    const auto s0 = policy::acquire_ubo_slot(0, 0, policy::kAsyncRingSize, 640, 64, 128);
    CHECK(s0.available);
    CHECK(s0.slot == 0);
    CHECK(s0.offset == 0);
    CHECK(s0.stride == 768);
    CHECK(s0.size == 640);

    const auto s1 = policy::acquire_ubo_slot(1, 0, policy::kAsyncRingSize, 640, 512, 64);
    CHECK(s1.available);
    CHECK(s1.slot == 1);
    CHECK(s1.stride == 1024);
    CHECK(s1.offset == 1024);

    const auto s2 = policy::acquire_ubo_slot(2, 0, policy::kAsyncRingSize, 640, 256, 1024);
    CHECK(s2.available);
    CHECK(s2.stride == 1024);
    CHECK(s2.offset == 2048);

    const auto full = policy::acquire_ubo_slot(8, 0, policy::kAsyncRingSize, 640, 256);
    CHECK(!full.available);

    const auto wrapped = policy::acquire_ubo_slot(8, 1, policy::kAsyncRingSize, 640, 256);
    CHECK(wrapped.available);
    CHECK(wrapped.slot == 0);
    CHECK(wrapped.offset == 0);
}

TEST_CASE("dual-timeline image retirement waits for both graphics and async compute timelines") {
    using namespace ret_harness;
    reset_harness();

    CHECK(!policy::dual_retirement_ready({0, 5}, 100, 100));
    CHECK(!policy::dual_retirement_ready({10, 5}, 9, 5));
    CHECK(!policy::dual_retirement_ready({10, 5}, 10, 4));
    CHECK(policy::dual_retirement_ready({10, 5}, 10, 5));
    CHECK(policy::dual_retirement_ready({10, 0}, 10, 0));

    g_gfx_retire = 20;
    g_async_retire = 7;
    Image im{};
    im.image = reinterpret_cast<VkImage>(uintptr_t(0x1234));
    im.view = reinterpret_cast<VkImageView>(uintptr_t(0x5678));
    im.levels = {reinterpret_cast<VkImageView>(uintptr_t(0x5679))};
    drop_image(im);
    CHECK(g.dead.size() == 1);
    CHECK(g.dead[0].second.async_retire == 7);

    // Case A: async compute completes before graphics -> MUST NOT destroy while graphics is pending (catches mutant).
    g_gfx_done = 19;
    g_async_done = 10;
    free_dead();
    CHECK(g_destroyed_images == 0);
    CHECK(g_destroyed_views == 0);
    CHECK(g.dead.size() == 1);

    // Case B: graphics completes past 20 while async compute is only at 6 -> MUST NOT destroy while compute is pending!
    g_gfx_done = 50;
    g_async_done = 6;
    free_dead();
    CHECK(g_destroyed_images == 0);
    CHECK(g_destroyed_views == 0);
    CHECK(g.dead.size() == 1);

    // Case C: both timelines reach their targets -> now safe to destroy both views and image.
    g_async_done = 7;
    free_dead();
    CHECK(g_destroyed_images == 1);
    CHECK(g_destroyed_views == 2);
    CHECK(g.dead.empty());
}

TEST_CASE("reversed FSR 3.1 tail depth model flip matches original scene view distances") {
    const float n = 0.1f, f = 1000.0f;
    float p[16]{};
    p[0] = 1.0f, p[5] = 1.0f;
    p[10] = -(f + n) / (f - n);
    p[11] = -(2.0f * f * n) / (f - n);
    p[14] = -1.0f;

    const world_depth::Model orig = world_depth::model_of(p);
    REQUIRE(orig.ok);
    world_depth::Model flipped = orig;
    flipped.a = 1.0 - orig.a;
    flipped.b = -orig.b;

    for (double v : {0.2, 1.0, 5.0, 40.0, 250.0, 900.0}) {
        const double d = world_depth::device_depth(orig, v);
        const double d_fsr = 1.0 - d;
        const double v_back = world_depth::view_distance(flipped, d_fsr);
        CHECK(std::fabs(v_back - v) < v * 1e-4);
    }
    CHECK(world_depth::view_distance(flipped, 0.0) > 990.0);
    CHECK(world_depth::view_distance(flipped, 1.0) < 0.2);
}

TEST_CASE("behavioral async scheduler: refusal before/after hold, unrelated refusal, end-cb failure, and timeout") {
    using namespace sched_harness;

    // 1. Unrelated failure before the first upscale must NOT disable async for the run; normal job still runs.
    reset_scheduler();
    dlss_async_abort(3);
    warm_up_8_frames();
    int discards = 0;
    fk.frame_no++;
    CHECK(dlss_async_submit_move(
        "FSR 3.1", nullptr, true, [](VkCommandBuffer, uint64_t slot) { CHECK(slot == 0); return true; },
        [&] { discards++; }));
    CHECK(dlss_async_pending());
    CHECK(dlss_async_next() == 1);
    CHECK(dlss_async_retirement_value() == 1);
    dlss_async_hold(10);
    CHECK(fk.submitted.empty());
    fk.rec_sent = 10;
    dlss_async_due(fk.rec_sent);
    REQUIRE(fk.submitted.size() == 1);
    CHECK(fk.submitted[0].wait_val == 10);
    CHECK(fk.submitted[0].signal_val == 1);
    CHECK(fk.cpu_signals.empty());
    CHECK(discards == 0);
    CHECK(dlss_async_sent() == 1);

    // 2. Refusal BEFORE hold: job 2 (input seq 20) is aborted before hold(20) -> skipped, CPU-signals tl=2 to release
    //    the held tail, fires discard callback, and leaves async enabled for later frames!
    fk.frame_no++;
    CHECK(dlss_async_submit_move(
        "FSR 3.1", nullptr, true, [](VkCommandBuffer, uint64_t slot) { CHECK(slot == 1); return true; },
        [&] { discards++; }));
    CHECK(dlss_async_next() == 2);
    dlss_async_abort(20);
    dlss_async_hold(20);
    CHECK(fk.submitted.size() == 1);   // (job 2 was NOT submitted to compute queue)
    REQUIRE(fk.cpu_signals.size() == 1);
    CHECK(fk.cpu_signals[0] == 2);     // (tail waiting on tl=2 is released!)
    CHECK(discards == 1);
    CHECK(dlss_async_sent() == 2);
    CHECK(dlss_async_retirement_value() == 2);
    CHECK(dlss_async_completed() == 2);

    // 3. Refusal AFTER hold: job 3 (input seq 30) is held, then seq 30 fails -> skipped, clears due, CPU-signals tl=3.
    fk.frame_no++;
    CHECK(dlss_async_submit_move(
        "FSR 3.1", nullptr, true, [](VkCommandBuffer, uint64_t slot) { CHECK(slot == 2); return true; },
        [&] { discards++; }));
    CHECK(dlss_async_next() == 3);
    dlss_async_hold(30);
    CHECK(fk.submitted.size() == 1);
    dlss_async_abort(30);
    CHECK(fk.submitted.size() == 1);
    REQUIRE(fk.cpu_signals.size() == 2);
    CHECK(fk.cpu_signals[1] == 3);     // (tail waiting on tl=3 is released!)
    CHECK(discards == 2);
    CHECK(dlss_async_sent() == 3);
    CHECK(dlss_async_retirement_value() == 3);
    CHECK(dlss_async_completed() == 3);

    // 4. Later UNRELATED refusal before hold: input seq 40 succeeds (rec_sent=40), later non-tail seq 42 fails before
    //    hold(40) -> valid job 4 (seq 40) MUST still submit and run cleanly!
    fk.frame_no++;
    CHECK(dlss_async_submit_move(
        "FSR 3.1", nullptr, true, [](VkCommandBuffer, uint64_t slot) { CHECK(slot == 3); return true; },
        [&] { discards++; }));
    CHECK(dlss_async_next() == 4);
    fk.rec_sent = 40;
    dlss_async_abort(42);              // (unrelated later recording failed!)
    dlss_async_hold(40);               // (seq 40 succeeded -> must submit job 4!)
    REQUIRE(fk.submitted.size() == 2);
    CHECK(fk.submitted[1].wait_val == 40);
    CHECK(fk.submitted[1].signal_val == 4);
    CHECK(fk.cpu_signals.size() == 2); // (no spurious CPU abort!)
    CHECK(discards == 2);
    CHECK(dlss_async_sent() == 4);

    // 5. vkEndCommandBuffer failure: returns false, invokes discard rollback synchronously, no job queued.
    reset_scheduler();
    warm_up_8_frames();
    int end_discards = 0;
    fk.end_cb_result = VK_ERROR_OUT_OF_HOST_MEMORY;
    fk.frame_no++;
    CHECK(!dlss_async_submit_move(
        "FSR 3.1", nullptr, true, [](VkCommandBuffer, uint64_t) { return true; }, [&] { end_discards++; }));
    CHECK(end_discards == 1);
    CHECK(!dlss_async_pending());
    CHECK(fk.submitted.empty());

    // 6. Timeout waiting on a.due: clears a.due, CPU-signals tl = a.sent + 1 to release tail, fires discard, unblocks retirement.
    reset_scheduler();
    warm_up_8_frames();
    int timeout_discards = 0;
    fk.frame_no++;
    CHECK(dlss_async_submit_move(
        "FSR 3.1", nullptr, true, [](VkCommandBuffer, uint64_t) { return true; }, [&] { timeout_discards++; }));
    CHECK(dlss_async_next() == 1);
    dlss_async_hold(50);               // (rec_sent stays 0 -> never submitted!)
    CHECK(dlss_async_retirement_value() == 1);
    fk.frame_no++;
    CHECK(!dlss_async_submit_move(
        "FSR 3.1", nullptr, true, [](VkCommandBuffer, uint64_t) { return true; }));
    CHECK(fk.submitted.empty());
    REQUIRE(fk.cpu_signals.size() == 1);
    CHECK(fk.cpu_signals[0] == 1);     // (tail waiting on tl=1 is released on timeout!)
    CHECK(timeout_discards == 1);
    CHECK(dlss_async_sent() == 1);
    CHECK(dlss_async_retirement_value() == 1);
    CHECK(dlss_async_completed() == 1);
    CHECK(!fk.device_lost_called);
}

TEST_CASE("source wiring: CONCURRENT gated on fsr3_async_on, ::vkx:: compute recording, bounded idle wait, and fallbacks") {
    const std::string fsr3 = read_repo_file("gpu/vk/vk_fsr3.cpp");
    const std::string async_up = read_repo_file("gpu/vk/vk_async_upscale.cpp");
    const std::string temporal = read_repo_file("gpu/vk/vk_temporal.cpp");
    const std::string sharpen = read_repo_file("gpu/vk/vk_sharpen.cpp");
    const std::string replay = read_repo_file("gpu/vk/vk_replay.cpp");

    const std::string mk_img = src_block(fsr3, "bool make_image(");
    CHECK(src_has(mk_img, "fsr3_async_on()"));
    CHECK(src_has(mk_img, "VK_SHARING_MODE_CONCURRENT"));
    CHECK(src_has(src_block(fsr3, "void record_pass("), "(::vkx::vkCmdDispatch)"));
    CHECK(src_has(src_block(fsr3, "void record_pass("), "(::vkx::vkCmdBindPipeline)"));
    CHECK(src_has(src_block(fsr3, "void record_pass("), "(::vkx::vkCmdPushDescriptorSetKHR)"));
    CHECK(src_has(src_block(fsr3, "void memory_barrier("), "(::vkx::vkCmdPipelineBarrier2)"));
    CHECK(src_has(src_block(fsr3, "bool fsr3_async_move("), "save_async_snapshot()"));
    CHECK(src_has(src_block(fsr3, "bool fsr3_async_move("), "mark_async_discarded()"));
    CHECK(src_has(src_block(async_up, "VkResult dlss_async_wait_idle()"), "vkWaitSemaphores"));
    CHECK(!src_has(async_up, "B_DIRECT"));
    CHECK(src_has(src_block(replay, "static VkResult renderer_queues_wait_idle()"), "dlss_async_wait_idle()"));
    CHECK(src_has(src_block(sharpen, "VkImageView scene_depth("), "tail_reversed"));
    const std::string draw_eng = src_block(temporal, "bool draw_engine(");
    CHECK(src_has(draw_eng, "fsr3_async_wanted()"));
    CHECK(src_has(draw_eng, "framegen_on() || dlssg_loaded()"));
    CHECK(src_has(draw_eng, "dlss_nr_running()"));
    CHECK(src_has(draw_eng, "reactive::wanted()"));
    CHECK(src_has(draw_eng, "reshade::enabled"));
    CHECK(src_has(draw_eng, "!dlss_async_can_split()"));
}
