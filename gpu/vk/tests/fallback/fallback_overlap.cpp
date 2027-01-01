// The mesh fallback's batches (gpu/vk/fallback_overlap.h, RX_VK_FALLBACK_OVERLAP): the slices, their room and which
// draws take one; and the stride shift's wiring through the stages, the pushes and the batch's end.
#include "check.h"
#include "gpu/vk/fallback_overlap.h"
#include "gpu/vk/mesh_area.h"
#include "std_all.h"

TEST_CASE("the batches' slices, their room and the draws that take one") {
    using namespace fallback_overlap;
    constexpr uint32_t kHeader = 8, kArea = 32u << 20;   // (emit_spirv.h MESH_FALLBACK_HEADER_WORDS, MESH_FALLBACK_RECORD_WORDS)
    // (the slices: a power of two, 2 to 16; none under 2)
    CHECK((slice_shift(0) == 0 && slice_shift(1) == 0));
    CHECK((slice_shift(2) == 1 && slice_shift(3) == 1 && slice_shift(4) == 2 && slice_shift(7) == 2 && slice_shift(8) == 3));
    CHECK((slice_shift(16) == 4 && slice_shift(17) == 4 && slice_shift(1000) == kMaxShift));
    for (uint32_t shift = 0; shift <= kMaxShift; shift++) {
        const uint64_t bytes = slice_bytes(kHeader, kArea, shift);
        // (each slice starts 16-byte aligned: the records' vector accesses promise it)
        CHECK(bytes % 16 == 0);
        // (2^shift slices fit the records buffer: the area and a header a slice, which vk_draw.cpp's 4096 bytes of room cover)
        CHECK((bytes << shift) <= (uint64_t)(kHeader + kArea) * 4 + 4096);
        for (uint32_t words = 1; words <= 64; words++) {
            // (a slice's records, as the stages lay them out (Soa: line l of record r at H + l * fit + r), never pass the slice:
            // the last word of the last line of the last record is within the area's words >> shift)
            const uint64_t fit = slice_fit(kArea, words, shift);
            CHECK(fit * words <= (uint64_t)(kArea >> shift));
            CHECK(kHeader * 4 + fit * words * 4 <= bytes);
        }
    }
    // (the bound: a task workgroup's threads each start at most one mesh workgroup; no task stage, the groups are mesh workgroups)
    CHECK(records_bound(true, 2, 32, 378) == 2ull * 32 * 378);
    CHECK(records_bound(false, 7, 32, 378) == 7ull * 378);
    CHECK((records_bound(true, -1, 32, 378) == 0 && records_bound(true, 3, 0, 10) == 30));
    // (Zora's River's plants: 2 task workgroups of 32 threads, 378 records a mesh workgroup at most, 24 words a record: a slice
    // of 16 holds them)
    CHECK(fits_slice(false, true, 2, 32, 378, 24, kArea, 4));
    // (an indirect draw never: its workgroups are the GPU's count)
    CHECK(!fits_slice(true, true, 2, 32, 378, 24, kArea, 1));
    // (a draw whose records may pass the slice: the floor grass's 433 tasks of 32)
    CHECK(!fits_slice(false, true, 433, 32, 378, 22, kArea, 3));
    // (at the edge: exactly a slice's records fit, one more does not)
    const uint64_t fit = slice_fit(kArea, 10, 3);
    CHECK(fits_slice(false, false, (int32_t)fit, 32, 1, 10, kArea, 3));
    CHECK(!fits_slice(false, false, (int32_t)fit + 1, 32, 1, 10, kArea, 3));

    // (default batch width: 4 on <= 3.5 GiB discrete GPUs matching slice_shift's floor, 8 elsewhere)
    constexpr uint64_t MB = 1ull << 20;
    CHECK(default_draws(false, false, 2048 * MB) == 0);
    CHECK(default_draws(true, false, 0) == 8);
    CHECK(default_draws(true, true, 2048 * MB) == 8);
    CHECK(default_draws(true, false, 2048 * MB) == 4);
    CHECK(default_draws(true, false, 2560 * MB) == 4);
    CHECK(default_draws(true, false, 3072 * MB) == 4);
    CHECK(default_draws(true, false, 3584 * MB) == 4);
    CHECK(default_draws(true, false, 3585 * MB) == 8);
    CHECK(default_draws(true, false, 4096 * MB) == 8);

    // (scaled low-VRAM areas: 8 Mi words (32 MiB) and 24 Mi words (96 MiB) with kHeader = 16 stay 16-byte aligned and fit)
    for (uint32_t area : {8u << 20, 24u << 20}) {
        constexpr uint32_t kHdr = 16;
        for (uint32_t shift = 0; shift <= 2; shift++) {
            const uint64_t bytes = slice_bytes(kHdr, area, shift);
            CHECK(bytes % 16 == 0);
            CHECK((bytes << shift) <= (uint64_t)(kHdr + area) * 4 + 4096);
            CHECK(fits_slice(false, true, 2, 32, 378, 24, area, shift));
        }
    }
}

TEST_CASE("compact indirect mesh-fallback overlap policy, slicing and VRAM budget") {
    using namespace fallback_overlap;
    constexpr uint32_t kHeader = 16;
    constexpr uint64_t kArea = 32ull << 20;   // 128 MB default records area (32M words)
    constexpr uint32_t kCap = 65535;          // emit_spirv.h MESH_FALLBACK_CAPACITY

    // Policy cap: defaults to 4 when overlap is on, 0 when off or asked < 2, floored to power of 2 in {0, 2, 4}
    CHECK(indirect_overlap_draws(false, 4) == 0);
    CHECK(indirect_overlap_draws(true, 0) == 0);
    CHECK(indirect_overlap_draws(true, 1) == 0);
    CHECK(indirect_overlap_draws(true, 2) == 2);
    CHECK(indirect_overlap_draws(true, 3) == 2);   // floored to power of 2 via shift
    CHECK(indirect_overlap_draws(true, 4) == 4);
    CHECK(indirect_overlap_draws(true, 8) == 4);   // capped at 1 << kMaxIndirectShift = 4

    // F1: Indirect draws MUST satisfy a provable conservative upper bound (capacity * per_workgroup <= slice_fit).
    // Unknown / large worst-case indirect draws (e.g. typical foliage meshlet shader with 378 verts/wg, 24 words/rec,
    // or anything whose worst-case exceeds a 2-way slice) MUST NOT be sliced into a smaller-than-full area!
    CHECK(indirect_slice_shift(4, kArea, kCap, 378, 24) == 0);   // 65535*378*24 words >> 64 MB half -> MUST run alone!
    CHECK(indirect_slice_shift(4, kArea, kCap, 192, 5) == 0);    // depth-only 64-tri meshlet: ~240 MB worst case -> MUST run alone!
    CHECK(indirect_slice_shift(4, kArea, kCap, 24, 16) == 0);    // 25.1M words > 16M half -> MUST run alone!
    CHECK(indirect_slice_shift(4, kArea, kCap, 0, 16) == 0);     // invalid 0 per_workgroup -> rejected
    CHECK(indirect_slice_shift(4, kArea, kCap, 24, 0) == 0);     // invalid 0 record_words -> rejected
    CHECK(indirect_slice_shift(4, kArea, 0, 24, 5) == 0);        // invalid 0 capacity -> rejected

    // Only when the conservative bound provably fits a slice (0 possible lost records) is slicing permitted:
    // Quarter slice (shift=2): 8,388,608 words -> at 5 words/rec holds 1,677,721 records -> 65535 * 25 = 1,638,375 fits!
    CHECK(indirect_slice_shift(4, kArea, kCap, 25, 5) == 2);
    // 65535 * 26 = 1,703,910 > 1,677,721 (quarter), but <= 3,355,443 (half, shift=1) -> steps down to 2 slices!
    CHECK(indirect_slice_shift(4, kArea, kCap, 26, 5) == 1);
    // 65535 * 51 = 3,342,285 <= 3,355,443 (half) -> 2 slices; 65535 * 52 = 3,407,820 > half -> 0 (alone on full area)!
    CHECK(indirect_slice_shift(4, kArea, kCap, 51, 5) == 1);
    CHECK(indirect_slice_shift(4, kArea, kCap, 52, 5) == 0);
    // Exact boundary at 1-record precision:
    const uint64_t q_words = indirect_slice_area_words(kArea, 2);
    const uint64_t q_fit = indirect_slice_fit(q_words, 8);   // 1,048,576 records
    CHECK(indirect_fits_area(q_words, (uint32_t)q_fit, 1, 8));
    CHECK(!indirect_fits_area(q_words, (uint32_t)q_fit + 1, 1, 8));
    // Bounded by draws=2 even when quarter fits
    CHECK(indirect_slice_shift(2, kArea, kCap, 25, 5) == 1);
    CHECK(indirect_slice_shift(0, kArea, kCap, 25, 5) == 0);

    // Every indirect slice is 16-byte aligned and fits completely inside slot 0's existing records buffer
    for (uint32_t shift = 1; shift <= kMaxIndirectShift; shift++) {
        const uint64_t aw = indirect_slice_area_words(kArea, shift);
        CHECK((aw * 4) % 16 == 0);
        const uint32_t count = 1u << shift;
        for (uint32_t i = 0; i < count; i++) {
            const uint64_t off = indirect_slice_offset(i, kHeader, aw);
            CHECK(off % 16 == 0);
            const uint64_t end = off + (uint64_t)kHeader * 4 + aw * 4;
            CHECK(end <= (uint64_t)kHeader * 4 + kArea * 4 + 4096);
            if (i > 0) CHECK(off >= indirect_slice_offset(i - 1, kHeader, aw) + (uint64_t)kHeader * 4 + aw * 4);
        }
    }

    // Direct and indirect draws never mix in a batch
    CHECK(batch_has_room(true, 0, false, false, 16, 4));
    CHECK(batch_has_room(true, 0, true, false, 16, 4));
    CHECK(batch_has_room(false, 2, false, false, 16, 4));
    CHECK(!batch_has_room(false, 2, true, false, 16, 4));   // cannot append indirect to direct batch
    CHECK(!batch_has_room(false, 2, false, true, 16, 4));   // cannot append direct to indirect batch
    CHECK(batch_has_room(false, 3, true, true, 16, 4));
    CHECK(!batch_has_room(false, 4, true, true, 16, 4));    // indirect cap reached
    CHECK(!batch_has_room(true, 0, true, false, 16, 0));    // indirect disabled

    // F5: Hard 18 MB VRAM budget counts BOTH live AND retired-but-uncompleted payload allocations!
    constexpr uint64_t kNormalPayload = 2359296;      // ~2.25 MB (1-line task payload)
    constexpr uint64_t kMidPayload = 5505024;         // ~5.25 MB (medium task payload)
    constexpr uint64_t kHugePayload = 17039360;       // ~16.25 MB (25-line worst-case payload)
    CHECK(indirect_payload_within_budget(0, 0, 0));
    CHECK(indirect_payload_within_budget(0, 0, kNormalPayload));
    CHECK(indirect_payload_within_budget(2 * kNormalPayload, 0, kNormalPayload));   // 3 extra slots = 6.75 MB <= 18 MB
    CHECK(indirect_payload_within_budget(2 * kMidPayload, 0, kMidPayload));         // 3 extra slots = 15.75 MB <= 18 MB
    CHECK(indirect_payload_within_budget(0, 0, kHugePayload));                      // 1 extra slot = 16.25 MB <= 18 MB (2-way)
    CHECK(!indirect_payload_within_budget(kHugePayload, 0, kHugePayload));          // replacing while old still allocated = 32.5 MB > 18 MB!
    CHECK(!indirect_payload_within_budget(kMidPayload, 2 * kMidPayload, kMidPayload)); // 5.25 live + 10.5 retired + 5.25 new = 21 MB > 18 MB!
    CHECK(indirect_payload_within_budget(kMidPayload, kMidPayload, kMidPayload));   // 5.25 live + 5.25 retired + 5.25 new = 15.75 MB <= 18 MB
    CHECK(!indirect_payload_within_budget(0, 0, kIndirectPayloadBudgetBytes + 1));  // single slot > 18 MB (rejected!)
}
#include "fn_text.h"

TEST_CASE("fallback_keep wiring enforces conservative indirect bound on slot 0 and slot > 0 (F1)") {
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    const std::string keep = fn_text(draw, "bool fallback_keep(");
    CHECK(!keep.empty());
    CHECK(keep.find("mesh_area_need()") == std::string::npos);
    CHECK(keep.find("fallback_overlap::indirect_slice_shift(usable, f->area_words, capacity,") !=
          std::string::npos);
    CHECK(keep.find("fallback_overlap::indirect_fits_area(fallback_batch_ind_area, capacity, p.fallback_vertices_per_workgroup,") !=
          std::string::npos);
    // (#3412 F2/F3: fallback_keep takes the indirect input buffer's device address, so it must never accept a stream copy)
    CHECK(keep.find("gpu_buffer_bind(d.indirect, 8, false, false)") != std::string::npos);
}

// F5 real-code cut test: retired-but-uncompleted slot payloads MUST stay counted against the 18 MB cap until
// vk_timeline_completed() passes their retirement value and fallback_slot_reap() destroys them.
namespace f5_slot_budget {
using VkBuffer = uint64_t;
using VkCommandBuffer = void*;
using VkDeviceSize = uint64_t;
using VkBufferUsageFlags = uint32_t;
struct Allocation { uint64_t bytes = 0; };
using VmaAllocation = Allocation*;
constexpr VkBuffer VK_NULL_HANDLE = 0;
constexpr VkBufferUsageFlags VK_BUFFER_USAGE_STORAGE_BUFFER_BIT = 1;
constexpr VkBufferUsageFlags VK_BUFFER_USAGE_TRANSFER_DST_BIT = 2;
constexpr VkBufferUsageFlags VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT = 4;
constexpr VkBufferUsageFlags VK_BUFFER_USAGE_TRANSFER_SRC_BIT = 8;
constexpr int VK_STRUCTURE_TYPE_MEMORY_BARRIER_2 = 1;
constexpr int VK_STRUCTURE_TYPE_DEPENDENCY_INFO = 2;
constexpr uint64_t VK_PIPELINE_STAGE_2_COPY_BIT = 1;
constexpr uint64_t VK_PIPELINE_STAGE_2_HOST_BIT = 2;
constexpr uint64_t VK_ACCESS_2_TRANSFER_WRITE_BIT = 1;
constexpr uint64_t VK_ACCESS_2_HOST_READ_BIT = 2;
struct VkBufferCopy { VkDeviceSize srcOffset, dstOffset, size; };
struct VkMemoryBarrier2 { int sType; uint64_t srcStageMask, srcAccessMask, dstStageMask, dstAccessMask; };
struct VkDependencyInfo { int sType; uint32_t memoryBarrierCount; const VkMemoryBarrier2* pMemoryBarriers; };

namespace Shader::Backend::SPIRV {
constexpr uint32_t MESH_FALLBACK_CAPACITY = 65535;
constexpr uint64_t MESH_FALLBACK_PAYLOAD_BASE = 0;
constexpr uint32_t MESH_FALLBACK_DROPPED_WORD = 64;
constexpr uint64_t MeshFallbackPayloadBytes(uint32_t, uint32_t payload_words) {
    return (uint64_t)payload_words * 4;
}
}
namespace mesh_area {
constexpr bool affordable(uint64_t, uint64_t, uint64_t) { return true; }
}
struct Program {
    bool fallback_task = true;
    uint32_t fallback_task_threads = 32;
    uint32_t fallback_payload_words = 0;
    uint32_t fallback_vertices_per_workgroup = 25;
    uint32_t fallback_record_words = 5;
    bool batchable = true;
};
struct NvnState {
    bool has_prog = true;
    struct {
        uint64_t serial = 0;
        uint32_t nstage = 2, magic = 0x1234;
        struct { uint64_t data = 0, control = 0; } sd[6]{};
    } prog;
};
static std::unordered_map<VkBuffer, Allocation> allocs;
static uint64_t next_buf = 1;
static uint64_t allocated_bytes = 0, peak_allocated_bytes = 0;
static uint64_t retire_val = 1, completed_val = 0, fake_frame = 1;

static uint64_t vk_retirement_value() { return retire_val; }
static uint64_t vk_timeline_completed() { return completed_val; }
static uint64_t texture_frame_no() { return fake_frame; }
static bool vram_usage(uint64_t*, uint64_t*) { return false; }
static uint64_t fallback_buffer_address(VkBuffer b) { return b * 4096; }
static bool create_buffer(uint64_t size, VkBufferUsageFlags, bool, VkBuffer& buf, VmaAllocation& mem, void**) {
    buf = next_buf++;
    auto [it, ok] = allocs.emplace(buf, Allocation{size});
    if (!ok) return false;
    mem = &it->second;
    allocated_bytes += size;
    if (allocated_bytes > peak_allocated_bytes) peak_allocated_bytes = allocated_bytes;
    return true;
}
static void destroy_buffer(VkBuffer buf, VmaAllocation) {
    auto it = allocs.find(buf);
    if (it != allocs.end()) {
        allocated_bytes -= it->second.bytes;
        allocs.erase(it);
    }
}
struct FallbackBuffers;
static bool fallback_buffers_of(const Program&, FallbackBuffers*& out);

#include "cut/fallback_indirect_slots.inc"

static FallbackBuffers g_slot0{0x100, VK_NULL_HANDLE, nullptr, nullptr, 0x10000, 0, 128ull << 20, 0, 32ull << 20, true, false};
static bool fallback_buffers_of(const Program&, FallbackBuffers*& out) {
    out = &g_slot0;
    return true;
}

// Stubs for fallback_batch_room & fallback_dropped real cuts (#174734)
static std::vector<int> g_fake_batch;
static std::vector<int>& fallback_batch() { return g_fake_batch; }
static bool fallback_batch_indirect = true;
static uint32_t fallback_batch_ind_cap = 4;
static uint64_t fallback_batch_ind_area = fallback_overlap::indirect_slice_area_words(32ull << 20, 2);
static uint32_t fallback_overlap_draws() { return 8; }
static uint32_t fallback_indirect_overlap_draws() { return 4; }
static bool fallback_compute_batchable(const Program& p) { return p.batchable; }

static uint32_t g_dropped_host_buf[16]{};
static Allocation g_dropped_alloc{sizeof(g_dropped_host_buf)};
static std::unordered_map<VkBuffer, uint32_t> g_gpu_dropped_vals;
static std::vector<VkBuffer> g_copied_srcs;
static int g_host_barriers = 0;
static uint64_t g_last_logged_dropped = 0;
static bool create_buffer_cached(uint64_t, VkBufferUsageFlags, VkBuffer& buf, VmaAllocation& mem, void** mapped) {
    buf = 0x9000;
    mem = &g_dropped_alloc;
    *mapped = g_dropped_host_buf;
    return true;
}
static void flush_mapped(VmaAllocation, uint64_t) {}
static void invalidate_mapped(VmaAllocation, uint64_t) {}
static void vkCmdCopyBuffer(VkCommandBuffer, VkBuffer src, VkBuffer dst, uint32_t n, const VkBufferCopy* r) {
    if (dst == 0x9000 && n == 1) {
        g_copied_srcs.push_back(src);
        const uint32_t idx = (uint32_t)(r[0].dstOffset / 4);
        if (idx < 16) g_dropped_host_buf[idx] = g_gpu_dropped_vals[src];
    }
}
static void vkCmdPipelineBarrier2(VkCommandBuffer, const VkDependencyInfo* di) {
    if (di && di->memoryBarrierCount == 1 && di->pMemoryBarriers[0].dstStageMask == VK_PIPELINE_STAGE_2_HOST_BIT)
        g_host_barriers++;
}
static void logf(const char*, unsigned long long total, ...) { g_last_logged_dropped = total; }

#include "cut/fallback_room_and_dropped.inc"
}   // namespace f5_slot_budget

TEST_CASE("F5: retired-but-uncompleted indirect slot payloads count against 18 MB cap until reaped") {
    using namespace f5_slot_budget;
    constexpr uint32_t kWords5MB = (5u << 20) / 4;
    constexpr uint32_t kWords10MB = (10u << 20) / 4;
    constexpr uint32_t kWords12MB = (12u << 20) / 4;

    // Reset state
    completed_val = 1000;
    fallback_slot_reap();
    retire_val = 10;
    completed_val = 9;
    allocated_bytes = 0;
    peak_allocated_bytes = 0;
    st_fb_ind_refused.store(0);
    auto& slots = fallback_slot_buffers();
    for (size_t i = 0; i < slots.slot.size(); i++) fallback_slot_retire(slots.slot[i], 1);
    slots.slot.clear();
    slots.used.clear();
    slots.refuse.clear();
    fake_frame = 1;
    completed_val = 1000;
    fallback_slot_reap();
    completed_val = 9;
    allocated_bytes = 0;
    peak_allocated_bytes = 0;

    Program p5{true, 32, kWords5MB};
    Program p10{true, 32, kWords10MB};
    Program p12{true, 32, kWords12MB};
    FallbackBuffers* out = nullptr;

    // 1. Slot 1 takes 5 MB (live=5, retired=0, total=5 <= 18 MB)
    REQUIRE(fallback_indirect_slot_buffers_of(p5, out, 1));
    CHECK(allocated_bytes == (5ull << 20));
    CHECK(fallback_live_payload_bytes.load() == (5ull << 20));
    CHECK(fallback_retired_payload_bytes.load() == 0);

    // 2. Slot 1 grows to 10 MB at recording 10 -> old 5 MB is RETIRED (still allocated until completed >= 10!).
    //    live=10 MB, retired=5 MB, total outstanding = 15 MB <= 18 MB.
    retire_val = 10;
    REQUIRE(fallback_indirect_slot_buffers_of(p10, out, 1));
    CHECK(allocated_bytes == (15ull << 20));
    CHECK(fallback_live_payload_bytes.load() == (10ull << 20));
    CHECK(fallback_retired_payload_bytes.load() == (5ull << 20));

    // 3. Before recording 10 completes (completed_val == 9):
    //    - Slot 2 asking for 5 MB would put outstanding at 10 live + 5 retired + 5 new = 20 MB > 18 MB -> MUST FAIL!
    //    - Slot 1 trying to grow to 12 MB would put outstanding at 10 + 5 + 12 = 27 MB > 18 MB -> MUST FAIL!
    CHECK(!fallback_indirect_slot_buffers_of(p5, out, 2));
    CHECK(!fallback_indirect_slot_buffers_of(p12, out, 1));
    CHECK(st_fb_ind_refused.load() >= 2);
    CHECK(peak_allocated_bytes <= fallback_overlap::kIndirectPayloadBudgetBytes);

    // 4. Recording 10 completes! Without manual reap, fallback_indirect_slot_buffers_of() MUST reap the retired 5 MB
    //    buffer first, reclaiming its budget so slot 2's 5 MB allocation now succeeds (10 live + 5 new = 15 MB <= 18 MB)!
    completed_val = 10;
    retire_val = 11;
    REQUIRE(fallback_indirect_slot_buffers_of(p5, out, 2));
    CHECK(fallback_retired_payload_bytes.load() == 0);
    CHECK(fallback_live_payload_bytes.load() == (15ull << 20));
    CHECK(allocated_bytes == (15ull << 20));
    CHECK(peak_allocated_bytes <= fallback_overlap::kIndirectPayloadBudgetBytes);

    // 5. Lasting budget refusal cooldown (#173272): 16 MB payload fills slot 1, then slot 2 is refused (live=16 MB,
    //    retired=0 -> 32 MB > 18 MB). Refusal is remembered for kIndirectRefuseFrames (600) so slot 2 stays capped at 2
    //    usable slots, and a 16 MB refusal on slot 1 returns 0 usable slots (no 1-draw batch!).
    for (size_t i = 0; i < slots.slot.size(); i++) fallback_slot_retire(slots.slot[i], 11);
    slots.slot.clear();
    slots.used.clear();
    slots.refuse.clear();
    completed_val = 11;
    fallback_slot_reap();
    fake_frame = 100;
    constexpr uint32_t kWords16MB = (16u << 20) / 4;
    Program p16{true, 32, kWords16MB};
    REQUIRE(fallback_indirect_slot_buffers_of(p16, out, 1));
    CHECK(fallback_indirect_usable_slots(p16, 4) == 4);
    CHECK(!fallback_indirect_slot_buffers_of(p16, out, 2));
    CHECK(fallback_indirect_slot_cooling(slots, p16, 2));
    CHECK(fallback_indirect_usable_slots(p16, 4) == 2);   // slot 1 live, slot 2 cooling -> capped to 2-draw batches
    Program p1{true, 32, (1u << 20) / 4};
    CHECK(!fallback_indirect_slot_cooling(slots, p1, 2));   // smaller payload is NOT blocked
    completed_val = 999;
    fake_frame = 699;
    CHECK(fallback_indirect_slot_cooling(slots, p16, 2));   // still cooling at +599 frames even as timeline advances
    fake_frame = 700;
    CHECK(!fallback_indirect_slot_cooling(slots, p16, 2));   // expires at +600 frames
    // Simulate a 2nd thread where slot 1 itself is refused (no live payload on slot 1) -> usable_slots == 0 (no batch!)
    fallback_indirect_refuse(slots, 1, 16ull << 20, false);
    FallbackBuffers saved_s1 = slots.slot[0];
    slots.slot[0] = FallbackBuffers{};
    CHECK(fallback_indirect_slot_cooling(slots, p16, 1));
    CHECK(fallback_indirect_usable_slots(p16, 4) == 0);
    slots.slot[0] = saved_s1;
    // Retire and reap the 16 MB slot from step 5 before starting the direct-vs-indirect budget check.
    for (size_t i = 0; i < slots.slot.size(); i++) fallback_slot_retire(slots.slot[i], 900);
    slots.slot.clear();
    slots.used.clear();
    slots.refuse.clear();
    completed_val = 900;
    fallback_slot_reap();
    CHECK(fallback_live_payload_bytes.load() == 0);
    // 6. Direct-batch slot payloads MUST NOT consume the 18 MB indirect budget (#174733):
    //    allocate 7 direct slots (slots 1..7 via fallback_slot_buffers_of -> ~2.1 MB total), then verify a 16.25 MB
    //    indirect slot 1 STILL succeeds and fallback_live_payload_bytes counts only the indirect payload!
    constexpr uint32_t kWordsDirect = (300u << 10) / 4 / fallback_overlap::kSlotTaskGroups;   // ~300 KB per direct slot
    Program p_dir{true, 32, kWordsDirect};
    for (uint32_t sl = 1; sl <= 7; sl++) REQUIRE(fallback_slot_buffers_of(p_dir, out, sl));
    CHECK(fallback_live_payload_bytes.load() == 0);
    constexpr uint32_t kWords1625 = (16640u << 10) / 4;   // 16.25 MB
    Program p1625{true, 32, kWords1625};
    REQUIRE(fallback_indirect_slot_buffers_of(p1625, out, 1));
    CHECK(fallback_live_payload_bytes.load() == (16640ull << 10));

    // Cleanup for thread exit
    for (size_t i = 0; i < slots.slot.size(); i++) fallback_slot_retire(slots.slot[i], 1000);
    slots.slot.clear();
    slots.used.clear();
    slots.refuse.clear();
    completed_val = 1000;
    fallback_slot_reap();
    CHECK(allocated_bytes == 0);
    CHECK(fallback_live_payload_bytes.load() == 0);
    CHECK(fallback_retired_payload_bytes.load() == 0);
}

TEST_CASE("fallback_batch_room early peek fit/refusal check and fallback_dropped slot summation (#174734)") {
    using namespace f5_slot_budget;
    auto& slots = fallback_slot_buffers();
    slots.slot.clear(), slots.used.clear(), slots.refuse.clear();
    g_fake_batch = {1};   // 1 draw currently in an open indirect batch (next draw would be slot 1)
    fallback_batch_indirect = true;
    fallback_batch_ind_cap = 4;
    fallback_batch_ind_area = fallback_overlap::indirect_slice_area_words(32ull << 20, 2);   // 8M words quarter slice
    fake_frame = 200;

    auto make_state = [](uint64_t serial) {
        NvnState s{};
        s.has_prog = true, s.prog.serial = serial, s.prog.sd[0].data = serial * 17;
        return s;
    };
    auto sig_of = [](const NvnState& s) {
        uint64_t sig = ((uint64_t)s.prog.nstage << 32) | s.prog.magic;
        for (int i = 0; i < 6; i++) sig = sig * 1099511628211ull ^ s.prog.sd[i].data ^ (s.prog.sd[i].control << 1);
        return sig ^ s.prog.serial;
    };

    // 1. Unfit program (378 verts/wg, 24 words/rec -> worst case >> quarter slice): fallback_batch_room MUST return false!
    Program p_unfit{true, 32, (1u << 20) / 4, 378, 24, true};
    const NvnState s_unfit = make_state(101);
    fallback_prog_peek_note(s_unfit.prog.serial, sig_of(s_unfit), &p_unfit);
    CHECK(!fallback_batch_room(s_unfit, true));

    // 2. Fitting program whose slot-1 payload (16 MB) is cooling from a budget refusal: fallback_batch_room MUST return false!
    Program p_cool{true, 32, (16u << 20) / 4, 25, 5, true};
    const NvnState s_cool = make_state(102);
    fallback_prog_peek_note(s_cool.prog.serial, sig_of(s_cool), &p_cool);
    fallback_indirect_refuse(slots, 1, 16ull << 20, false);
    CHECK(!fallback_batch_room(s_cool, true));

    // 3. Fitting program with small payload (1 MB < 16 MB refused) and batchable: fallback_batch_room returns true!
    Program p_ok{true, 32, (1u << 20) / 4, 25, 5, true};
    const NvnState s_ok = make_state(103);
    fallback_prog_peek_note(s_ok.prog.serial, sig_of(s_ok), &p_ok);
    CHECK(fallback_batch_room(s_ok, true));
    slots.refuse.clear();
    g_fake_batch.clear();

    // 4. fallback_dropped reads and sums MESH_FALLBACK_DROPPED_WORD from slot 0 AND extra overlap slots 1..N!
    fallback_buffers().clear();
    FallbackBuffers b0{};
    b0.payload = 0x7001, b0.dropped_cleared = true;
    fallback_buffers().push_back(b0);
    FallbackBuffers b1{}, b2{};
    b1.payload = 0x7002, b1.dropped_cleared = true;
    b2.payload = 0x7003, b2.dropped_cleared = true;
    slots.slot = {b1, b2};
    slots.used = {10, 10};
    g_gpu_dropped_vals = {{0x7001, 7u}, {0x7002, 5u}, {0x7003, 3u}};
    g_copied_srcs.clear(), g_host_barriers = 0, g_last_logged_dropped = 0;
    fake_frame = 450, retire_val = 50, completed_val = 49;
    fallback_dropped(reinterpret_cast<VkCommandBuffer>(0x1));
    CHECK((g_copied_srcs.size() == 3 && g_host_barriers == 1));
    CHECK((g_copied_srcs[0] == 0x7001 && g_copied_srcs[1] == 0x7002 && g_copied_srcs[2] == 0x7003));
    fake_frame = 451, completed_val = 50;
    fallback_dropped(reinterpret_cast<VkCommandBuffer>(0x1));
    CHECK(g_last_logged_dropped == 15ull);
    slots.slot.clear(), slots.used.clear(), fallback_buffers().clear();
}

TEST_CASE("packed4 layout is compatible with RX_VK_FALLBACK_OVERLAP and keeps 16-byte vec4 alignment") {
    using namespace fallback_overlap;
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    const std::string able = fn_text(draw, "bool fallback_overlap_able() {");
    CHECK(!able.empty());
    CHECK(able.find("all_fallback") != std::string::npos);
    CHECK(able.find("mesh_fallback_layout() != 2") == std::string::npos);

    // Packed4 vec4 record accesses (emit_spirv_mesh.cpp WritePackedRecords/EmitFallbackVertex) read/write
    // MESH_FALLBACK_HEADER_WORDS (16 words = 64 B) + 4*g*fit + 4*r words = 64 + 16*g*fit + 16*r bytes from slice base:
    // verify 16-byte alignment and in-bounds end across 32 MiB, non-Po2 scaled low-VRAM (2560 MiB), and 128 MiB areas.
    constexpr uint32_t kHdr = 16;
    const uint32_t mid_area = (uint32_t)::mesh_area::first_words(2560ull << 20, false);
    for (uint32_t area : {8u << 20, mid_area, 32u << 20}) {
        for (uint32_t shift = 0; shift <= kMaxShift; shift++) {
            const uint64_t sb = slice_bytes(kHdr, area, shift);
            CHECK(sb % 16 == 0);
            CHECK((sb << shift) <= (uint64_t)(kHdr + area) * 4 + 4096);
            const uint64_t slice_w = area >> shift;
            for (uint32_t vlines : {4u, 7u, 8u, 12u, 21u, 26u}) {
                const uint64_t fit = slice_w / vlines;
                const uint32_t groups = vlines / 4;
                for (uint32_t g = 0; g < groups; g++) {
                    const uint64_t col_words = kHdr + 4ull * g * fit;
                    CHECK((col_words * 4) % 16 == 0);
                }
                CHECK((kHdr + fit * vlines) * 4 <= sb);
            }
        }
        for (uint32_t shift = 1; shift <= kMaxIndirectShift; shift++) {
            const uint64_t aw = indirect_slice_area_words(area, shift);
            CHECK((aw * 4) % 16 == 0);
            for (uint32_t slot = 0; slot < (1u << shift); slot++) {
                CHECK(indirect_slice_offset(slot, kHdr, aw) % 16 == 0);
            }
        }
    }
}
