// (longshot) Vendor- and NGX-independent async compute upscaling scheduler (used by NVIDIA DLSS and AMD/NVIDIA FSR 3.1).
// Owns the dedicated compute-only command pool ring, timeline semaphore, submission handoff (hold/due/send), and bounded idle drain.
// All Vulkan calls on the compute command buffer/queue go directly through ::vkx:: so vk_work.h / RX_VK_RECORDER never
// cross-contaminate graphics recording state.
#include "vk_dlss.h"
#include "async_upscale_policy.h"
#include "vk_internal.h"
#include "vk_loader.h"
#include "vk_texture.h"

#include <atomic>
#include <chrono>
#include <functional>
#include <mutex>
#include <thread>

namespace lsvk {

namespace {
inline std::chrono::milliseconds async_due_timeout() { return std::chrono::seconds(2); }
} // namespace

// ---- async_upscale_scheduler_cut_begin ----
namespace {

struct AsyncUpscale {
    std::atomic<bool> failed{false};
    static constexpr uint64_t RING = async_upscale_policy::kAsyncRingSize;
    static constexpr size_t kAbortedCap = 32;
    VkCommandPool pool[RING]{};
    VkCommandBuffer cmd[RING]{};
    std::atomic<VkSemaphore> tl{VK_NULL_HANDLE};
    std::recursive_mutex mu;             // (guards sent, due, pending, aborted_seqs, on_discard across threads)
    uint64_t sent = 0, due = 0;          // (jobs sent; the kept job's value on the recordings' timeline, 0 none kept)
    uint64_t aborted_seqs[kAbortedCap]{};
    size_t aborted_head = 0;
    std::function<void()> on_discard;    // (engine callback fired if the recorded job is discarded instead of submitted)
    bool pending = false;
    uint64_t live_since = 0;             // (the frame g_dlss_async_live was set at)
};

AsyncUpscale& async_state() {
    static AsyncUpscale x;
    return x;
}

bool seq_aborted_locked(const AsyncUpscale& a, uint64_t seq) {
    if (!seq) return false;
    for (uint64_t s : a.aborted_seqs)
        if (s == seq) return true;
    return false;
}

void note_aborted_seq_locked(AsyncUpscale& a, uint64_t seq) {
    if (!seq) return;
    a.aborted_seqs[a.aborted_head++ % AsyncUpscale::kAbortedCap] = seq;
}

bool async_fail_impl(const char* why, unsigned code = 0) {
    async_state().failed.store(true, std::memory_order_release);
    logf("vk: async upscale: off for this run: %s (%#x)", why, code);
    return false;
}

void async_barrier_impl(VkCommandBuffer c) {
    VkMemoryBarrier2 b{VK_STRUCTURE_TYPE_MEMORY_BARRIER_2};
    b.srcStageMask = b.dstStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    b.srcAccessMask = VK_ACCESS_2_MEMORY_WRITE_BIT;
    b.dstAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    VkDependencyInfo d{VK_STRUCTURE_TYPE_DEPENDENCY_INFO};
    d.memoryBarrierCount = 1, d.pMemoryBarriers = &b;
    (::vkx::vkCmdPipelineBarrier2)(c, &d);
}

bool async_start() {
    AsyncUpscale& a = async_state();
    if (a.tl.load(std::memory_order_acquire)) return true;
    if (!g_dlss_async_queue) return async_fail_impl("the device has no queue of a compute-only family");
    if (!dlss_async_rec_timeline()) return async_fail_impl("the recordings have no timeline (RX_VK_PER_QUEUE_FENCES=0)");
    for (uint64_t i = 0; i < AsyncUpscale::RING; i++) {
        VkCommandPoolCreateInfo pc{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
        pc.queueFamilyIndex = g_dlss_async_family;
        if ((::vkx::vkCreateCommandPool)(dev.device, &pc, nullptr, &a.pool[i]) != VK_SUCCESS)
            return async_fail_impl("no command pool");
        VkCommandBufferAllocateInfo ai{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
        ai.commandPool = a.pool[i], ai.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, ai.commandBufferCount = 1;
        if ((::vkx::vkAllocateCommandBuffers)(dev.device, &ai, &a.cmd[i]) != VK_SUCCESS)
            return async_fail_impl("no command buffer");
    }
    VkSemaphoreTypeCreateInfo ty{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO};
    ty.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE;
    VkSemaphoreCreateInfo sc{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, &ty};
    VkSemaphore sem = VK_NULL_HANDLE;
    if ((::vkx::vkCreateSemaphore)(dev.device, &sc, nullptr, &sem) != VK_SUCCESS)
        return async_fail_impl("no timeline");
    a.tl.store(sem, std::memory_order_release);
    return true;
}

/// Discards the kept job, fires its engine discard callback, and CPU-signals the next timeline value (a.sent + 1) after
/// prior compute jobs complete so any held frame tail and retired images unblock. Only disables async for the rest of the
/// run when `disable_run` is true (compute-side error / timeout; transient graphics input refusal only drops that job).
/// Caller holds a.mu.
void async_abort_locked(const char* why, bool disable_run, unsigned code = 0) {
    AsyncUpscale& a = async_state();
    a.due = 0;
    a.pending = false;
    auto discard = std::move(a.on_discard);
    a.on_discard = {};
    if (discard) discard();
    if (disable_run) async_fail_impl(why, code);
    else logf("vk: async upscale: skipping one compute job: %s (%#x)", why, code);
    const VkSemaphore tl = a.tl.load(std::memory_order_acquire);
    if (tl) {
        VkSemaphoreWaitInfo wi{VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO};
        wi.semaphoreCount = 1, wi.pSemaphores = &tl, wi.pValues = &a.sent;
        VkSemaphoreSignalInfo gi{VK_STRUCTURE_TYPE_SEMAPHORE_SIGNAL_INFO};
        gi.semaphore = tl, gi.value = a.sent + 1;
        if ((::vkx::vkWaitSemaphores)(dev.device, &wi, 2000000000ull) != VK_SUCCESS ||
            (::vkx::vkSignalSemaphore)(dev.device, &gi) != VK_SUCCESS)
            device_lost("the graphics driver refused the upscaler's submit on the compute queue");
    }
    a.sent++;
}

/// The kept job to the compute queue, behind the recording with its inputs (after, on the recordings' timeline).
/// Caller holds a.mu.
void async_send(uint64_t after) {
    AsyncUpscale& a = async_state();
    a.due = 0;
    const VkSemaphore tl = a.tl.load(std::memory_order_acquire);
    VkSemaphoreSubmitInfo w{VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO}, g{VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO};
    w.semaphore = dlss_async_rec_timeline(), w.value = after, w.stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    g.semaphore = tl, g.value = a.sent + 1, g.stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    VkCommandBufferSubmitInfo cb{VK_STRUCTURE_TYPE_COMMAND_BUFFER_SUBMIT_INFO};
    cb.commandBuffer = a.cmd[a.sent % AsyncUpscale::RING];
    VkSubmitInfo2 si{VK_STRUCTURE_TYPE_SUBMIT_INFO_2};
    si.waitSemaphoreInfoCount = si.signalSemaphoreInfoCount = si.commandBufferInfoCount = 1;
    si.pWaitSemaphoreInfos = &w, si.pSignalSemaphoreInfos = &g, si.pCommandBufferInfos = &cb;
    const VkResult r = (::vkx::vkQueueSubmit2)(g_dlss_async_queue, 1, &si, VK_NULL_HANDLE);
    if (r == VK_ERROR_DEVICE_LOST) device_lost();
    if (r != VK_SUCCESS) {   // (the frame's tail waits for its value: given from the CPU after the jobs before it, the picture one frame old)
        async_abort_locked("its submit failed", true, (unsigned)r);
        return;
    }
    a.on_discard = {};
    a.sent++;
}

} // namespace

void dlss_async_release() { g_dlss_async_live.store(false, std::memory_order_relaxed); }

bool dlss_async_fail(const char* why, unsigned code) { return async_fail_impl(why, code); }

bool dlss_async_submit_move(const char* engine_label, const char* why_not, bool ready,
                            const std::function<bool(VkCommandBuffer, uint64_t)>& record,
                            std::function<void()> on_discard) {
    AsyncUpscale& a = async_state();
    const char* why = why_not;
    if (a.failed.load(std::memory_order_acquire)) why = "it failed earlier";
    bool moved = false;
    VkSemaphore tl = a.tl.load(std::memory_order_acquire);
    if (!(!tl && (why || !async_start()))) {
        tl = a.tl.load(std::memory_order_acquire);
        // (the job of the frame before, if it is still kept: sent now, once the submit it waits for is made. The recorder may
        // send it meanwhile: the lock only for each look)
        const auto timeout = async_due_timeout();
        for (const auto t0 = std::chrono::steady_clock::now(); !a.failed.load(std::memory_order_acquire);) {
            {
                std::lock_guard lk(a.mu);
                if (!a.due) break;
            }
            dlss_async_due(dlss_async_rec_sent());
            if (std::chrono::steady_clock::now() - t0 > timeout) {
                std::lock_guard lk(a.mu);
                if (a.due) async_abort_locked("the recording its inputs are from was never submitted", true);
                else async_fail_impl("the recording its inputs are from was never submitted");
                break;
            }
            std::this_thread::yield();
        }
        if (a.failed.load(std::memory_order_acquire)) why = "it failed earlier";
        uint64_t sent_now = 0;
        {
            std::lock_guard lk(a.mu);
            sent_now = a.sent;
        }
        // (this recording waits for every job so far: it writes the images the one before last read)
        if (sent_now) dlss_async_wait_on(sent_now);
        if (why) g_dlss_async_live.store(false, std::memory_order_relaxed);
        if (!why && ready) {
            // (what the GPU writes is tracked from here on: on this queue once every frame that may still be on the GPU was)
            const uint64_t now = texture_frame_no();
            if (!g_dlss_async_live.exchange(true, std::memory_order_relaxed)) a.live_since = now;
            if (now - a.live_since >= 8) {
                uint64_t done = 0;
                if ((::vkx::vkGetSemaphoreCounterValue)(dev.device, tl, &done) == VK_SUCCESS &&
                    async_upscale_policy::ring_has_slot(sent_now, done, AsyncUpscale::RING)) {
                    const uint64_t slot = sent_now % AsyncUpscale::RING;
                    const VkCommandBuffer c = a.cmd[slot];
                    (::vkx::vkResetCommandPool)(dev.device, a.pool[slot], 0);
                    VkCommandBufferBeginInfo bi{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
                    bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
                    (::vkx::vkBeginCommandBuffer)(c, &bi);
                    async_barrier_impl(c);
                    const bool ok = record(c, slot);
                    const bool ended = (::vkx::vkEndCommandBuffer)(c) == VK_SUCCESS;
                    if (ok && !ended) {
                        if (on_discard) on_discard();
                        async_fail_impl("its commands were not recorded");
                    }
                    moved = ok && ended;
                    std::lock_guard lk(a.mu);
                    a.pending = moved;
                    a.on_discard = moved ? std::move(on_discard) : std::function<void()>{};
                }
            }
        }
    }
    static const char* told_why = "";
    static const char* told_engine = "";
    static int lines = 0;
    if ((moved || why_not) && (told_why != why_not || told_engine != engine_label) && lines < 40) {
        told_why = why_not, told_engine = engine_label, lines++;
        if (why_not) logf("vk: async upscale (%s): on the graphics queue now: %s", engine_label, why_not);
        else logf("vk: async upscale (%s): on the compute queue, beside the next frame", engine_label);
    }
    return moved;
}

bool dlss_async_pending() {
    std::lock_guard lk(async_state().mu);
    return async_state().pending;
}
uint64_t dlss_async_next() {
    std::lock_guard lk(async_state().mu);
    return async_state().sent + 1;
}
uint64_t dlss_async_sent() {
    std::lock_guard lk(async_state().mu);
    return async_state().sent;
}
VkSemaphore dlss_async_timeline() { return async_state().tl.load(std::memory_order_acquire); }

uint64_t dlss_async_completed() {
    const VkSemaphore tl = async_state().tl.load(std::memory_order_acquire);
    if (!tl || !dev.device) return 0;
    uint64_t done = 0;
    return (::vkx::vkGetSemaphoreCounterValue)(dev.device, tl, &done) == VK_SUCCESS ? done : 0;
}

uint64_t dlss_async_retirement_value() {
    AsyncUpscale& a = async_state();
    if (!a.tl.load(std::memory_order_acquire)) return 0;
    std::lock_guard lk(a.mu);
    return a.sent + ((a.pending || a.due) ? 1u : 0u);
}

VkResult dlss_async_wait_idle() {
    if (!g_dlss_async_queue) return VK_SUCCESS;
    AsyncUpscale& a = async_state();
    const VkSemaphore tl = a.tl.load(std::memory_order_acquire);
    if (!tl) return VK_SUCCESS;
    uint64_t target = 0;
    {
        std::lock_guard lk(a.mu);
        target = a.sent;
    }
    if (!target) return VK_SUCCESS;
    // Bounded timeline wait (2 s) instead of unbounded vkQueueWaitIdle: cannot deadlock under dev.present_mu if a prior
    // graphics submit failed (e.g. VK_ERROR_OUT_OF_DEVICE_MEMORY / RX_VK_TEST_SUBMIT_REFUSE), and requires no queue lock.
    VkSemaphoreWaitInfo wi{VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO};
    wi.semaphoreCount = 1, wi.pSemaphores = &tl, wi.pValues = &target;
    return (::vkx::vkWaitSemaphores)(dev.device, &wi, 2000000000ull);
}

void dlss_async_hold(uint64_t due) {
    AsyncUpscale& a = async_state();
    std::lock_guard lk(a.mu);
    a.pending = false;
    if (due && seq_aborted_locked(a, due)) {
        async_abort_locked("the recording its inputs are from failed to submit", false);
        return;
    }
    a.due = due;
    dlss_async_due(dlss_async_rec_sent());
}

void dlss_async_due(uint64_t sent) {
    AsyncUpscale& a = async_state();
    std::lock_guard lk(a.mu);
    if (a.due && sent >= a.due) async_send(a.due);
}

void dlss_async_abort(uint64_t seq) {
    AsyncUpscale& a = async_state();
    std::lock_guard lk(a.mu);
    note_aborted_seq_locked(a, seq);
    if (a.due && a.due == seq) async_abort_locked("the recording its inputs are from failed to submit", false);
}
// ---- async_upscale_scheduler_cut_end ----

} // namespace lsvk
