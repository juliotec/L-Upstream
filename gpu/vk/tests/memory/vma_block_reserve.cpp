// Unit tests for the pressure-gated async VMA VkDeviceMemory block reserve (gpu/vk/vma_block_reserve.h)
// and its Vulkan pNext parsing/rebuilding + renderer wiring in vk_vma.cpp, vk_texture.cpp, vk_main.cpp, switches.def.
#include <vulkan/vulkan.h>
#include "check.h"
#include "source_text.h"
#include "gpu/vk/vma_block_reserve.h"

#include <atomic>
#include <cstring>
#include <mutex>
#include <thread>
#include <vector>

using namespace lsvk::vma_block_reserve;

namespace {
constexpr uint64_t kMB = 1ull << 20;
constexpr uint64_t kGB = 1ull << 30;
constexpr uint64_t kBlk = 32 * kMB;
constexpr uint32_t kDevMask = 1u << 0;

BlockKey make_key(uint64_t size = kBlk, uint32_t mem_type = 0, uint32_t flags = kAllowedAllocFlags,
                  bool has_prio = false, float prio = 0.5f) {
    BlockKey k{};
    k.size = size;
    k.memory_type = mem_type;
    k.alloc_flags = flags;
    k.device_mask = 0;
    k.has_priority = has_prio;
    k.priority_bits = has_prio ? float_bits(prio) : 0u;
    return k;
}
}  // namespace

TEST_CASE("parse_max_blocks and deck_default_blocks") {
    CHECK(deck_default_blocks(0) == 0);
    CHECK(deck_default_blocks(32 * kMB) == 8);
    CHECK(deck_default_blocks(64 * kMB) == 4);
    CHECK(deck_default_blocks(128 * kMB) == 2);
    CHECK(deck_default_blocks(256 * kMB) == 1);
    CHECK(deck_default_blocks(512 * kMB) == 0);
    CHECK(deck_default_blocks(1024 * kMB) == 0);
    CHECK(deck_default_blocks(8 * kMB) == kMaxBlocks);

    CHECK(parse_max_blocks(nullptr, true, 32 * kMB) == 8);
    CHECK(parse_max_blocks("", true, 32 * kMB) == 8);
    CHECK(parse_max_blocks(nullptr, false, 32 * kMB) == 0);
    CHECK(parse_max_blocks("", false, 32 * kMB) == 0);

    CHECK(parse_max_blocks("0", true, 32 * kMB) == 0);
    CHECK(parse_max_blocks("-4", true, 32 * kMB) == 0);
    CHECK(parse_max_blocks("abc", true, 32 * kMB) == 0);
    CHECK(parse_max_blocks("8", true, 0) == 0);

    CHECK(parse_max_blocks("1", false, 32 * kMB) == 1);
    CHECK(parse_max_blocks("6", false, 32 * kMB) == 6);
    CHECK(parse_max_blocks("99", false, 32 * kMB) == kMaxBlocks);
}

TEST_CASE("target_block_bytes matches image_block when reserve is enabled") {
    constexpr uint64_t kLimit = 8 * kGB;
    CHECK(target_block_bytes(6 * kGB, 32 * kMB, kLimit, false) == 16 * kMB);
    CHECK(target_block_bytes(8 * kGB, 32 * kMB, kLimit, false) == 16 * kMB);
    CHECK(target_block_bytes(16 * kGB, 32 * kMB, kLimit, false) == 32 * kMB);
    CHECK(target_block_bytes(6 * kGB, 8 * kMB, kLimit, false) == 8 * kMB);

    CHECK(target_block_bytes(6 * kGB, 32 * kMB, kLimit, true) == 32 * kMB);
    CHECK(target_block_bytes(8 * kGB, 32 * kMB, kLimit, true) == 32 * kMB);
    CHECK(target_block_bytes(6 * kGB, 64 * kMB, kLimit, true) == 64 * kMB);
}

TEST_CASE("vram_pressed hysteresis, exact pct_of remainder, and can_refill_more bounds") {
    // Non-multiple-of-100 remainder check.
    CHECK(pct_of(199, 82) == 163);
    CHECK(pct_of(99, 50) == 49);
    CHECK(pct_of(UINT64_MAX - 10, 82) > 0);

    constexpr uint64_t kAllowed = 5400 * kMB;
    CHECK_FALSE(vram_pressed(4000 * kMB, 0, false));
    CHECK_FALSE(vram_pressed(4000 * kMB, 0, true));

    const uint64_t enter = pct_of(kAllowed, kVramPressEnterPct);
    const uint64_t clear = pct_of(kAllowed, kVramPressClearPct);
    CHECK_FALSE(vram_pressed(enter, kAllowed, false));
    CHECK(vram_pressed(enter + 1, kAllowed, false));

    // Hysteresis: draining 256 MB from 82% (~77.3%) stays pressed until strictly below 74%.
    CHECK(vram_pressed(enter - 256 * kMB, kAllowed, true));
    CHECK(vram_pressed(clear, kAllowed, true));
    CHECK_FALSE(vram_pressed(clear - 1, kAllowed, true));

    CHECK(can_refill_more(false, 3000 * kMB, kAllowed, kBlk, 0, 8));
    CHECK_FALSE(can_refill_more(true, 3000 * kMB, kAllowed, kBlk, 0, 8));
    CHECK_FALSE(can_refill_more(false, 3000 * kMB, kAllowed, kBlk, 8, 8));
    CHECK_FALSE(can_refill_more(false, 3000 * kMB, kAllowed, kBlk, 0, 0));
    CHECK_FALSE(can_refill_more(false, 3000 * kMB, kAllowed, 0, 0, 8));
    CHECK_FALSE(can_refill_more(false, enter - 16 * kMB, kAllowed, kBlk, 0, 8));
    CHECK(can_refill_more(false, enter - 32 * kMB, kAllowed, kBlk, 0, 8));
    CHECK_FALSE(can_refill_more(false, UINT64_MAX - 16 * kMB, kAllowed, kBlk, 0, 8));
    CHECK(can_refill_more(false, 0, 0, kBlk, 3, 8));
}

TEST_CASE("key_eligible and Vulkan pNext parse_alloc_key / AllocChain round-trip") {
    static_assert(kAllowedAllocFlags == VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT);
    CHECK(kAllowedAllocFlags == 0x2u);

    const BlockKey ok = make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT);
    CHECK(key_eligible(ok, kBlk, kDevMask, false));
    CHECK(key_eligible(make_key(kBlk, 0, 0, true, 0.25f), kBlk, kDevMask, false));

    // Reject DEVICE_MASK_BIT (0x1u), CAPTURE_REPLAY_BIT (0x4u), unknown pNext, wrong size/type/device_mask.
    CHECK_FALSE(key_eligible(make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_MASK_BIT), kBlk, kDevMask, false));
    CHECK_FALSE(key_eligible(make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_CAPTURE_REPLAY_BIT), kBlk, kDevMask, false));
    CHECK_FALSE(key_eligible(ok, kBlk, kDevMask, true));
    CHECK_FALSE(key_eligible(ok, 0, kDevMask, false));
    CHECK_FALSE(key_eligible(make_key(16 * kMB), kBlk, kDevMask, false));
    CHECK_FALSE(key_eligible(make_key(kBlk, 1), kBlk, kDevMask, false));
    CHECK_FALSE(key_eligible(make_key(kBlk, 32), kBlk, 0xFFFFFFFFu, false));
    BlockKey dm = ok;
    dm.device_mask = 1;
    CHECK_FALSE(key_eligible(dm, kBlk, kDevMask, false));

    // Real Vulkan pNext parsing + AllocChain round-trip.
    VkMemoryAllocateFlagsInfo flags_info{}; flags_info.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO;
    flags_info.flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT;
    VkMemoryPriorityAllocateInfoEXT prio_info{}; prio_info.sType = VK_STRUCTURE_TYPE_MEMORY_PRIORITY_ALLOCATE_INFO_EXT;
    prio_info.priority = 0.25f;
    prio_info.pNext = &flags_info;
    VkMemoryAllocateInfo ai{}; ai.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    ai.allocationSize = kBlk;
    ai.memoryTypeIndex = 0;
    ai.pNext = &prio_info;

    BlockKey parsed{};
    bool unknown = false;
    REQUIRE(parse_alloc_key(&ai, &parsed, &unknown));
    CHECK_FALSE(unknown);
    CHECK(parsed.size == kBlk);
    CHECK(parsed.memory_type == 0);
    CHECK(parsed.alloc_flags == VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT);
    CHECK(parsed.has_priority);
    CHECK(parsed.priority_bits == float_bits(0.25f));
    CHECK(key_eligible(parsed, kBlk, kDevMask, unknown));

    // Round-trip via AllocChain produces an identical parsed BlockKey.
    AllocChain rebuilt(parsed);
    BlockKey reparsed{};
    bool unknown2 = false;
    REQUIRE(parse_alloc_key(&rebuilt.ai, &reparsed, &unknown2));
    CHECK_FALSE(unknown2);
    CHECK(reparsed == parsed);

    // Reject dedicated allocation pNext.
    VkMemoryDedicatedAllocateInfo ded{}; ded.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO;
    ded.pNext = &flags_info;
    ai.pNext = &ded;
    CHECK_FALSE(parse_alloc_key(&ai, &parsed, &unknown));
    CHECK(unknown);

    // Reject duplicate flags or priority pNext structs.
    VkMemoryAllocateFlagsInfo flags_dup{}; flags_dup.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO;
    flags_dup.flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT;
    flags_dup.pNext = &flags_info;
    ai.pNext = &flags_dup;
    CHECK_FALSE(parse_alloc_key(&ai, &parsed, &unknown));
    CHECK(unknown);

    VkMemoryPriorityAllocateInfoEXT prio_dup{}; prio_dup.sType = VK_STRUCTURE_TYPE_MEMORY_PRIORITY_ALLOCATE_INFO_EXT;
    prio_dup.priority = 1.0f;
    prio_dup.pNext = &prio_info;
    ai.pNext = &prio_dup;
    CHECK_FALSE(parse_alloc_key(&ai, &parsed, &unknown));
    CHECK(unknown);

    CHECK_FALSE(parse_alloc_key(nullptr, &parsed, &unknown));
}

TEST_CASE("ReserveState lifecycle: seed cap, balanced in-flight refill, LIFO pop, recycle, backoff, pressure, drain, stop") {
    ReserveState<uint64_t> st;
    st.configure(kBlk, kDevMask, 4);

    const BlockKey k_tex = make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT, true, 0.25f);
    const BlockKey k_tgt = make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT, true, 1.0f);

    CHECK(st.seed_key(k_tex));
    CHECK_FALSE(st.seed_key(k_tex));  // deduplicated
    CHECK(st.seed_key(k_tgt));

    // Multi-in-flight balancing: requesting 2 concurrent refills before either completes picks both keys.
    BlockKey kf1{}, kf2{};
    REQUIRE(st.next_refill_key(&kf1, 2000 * kMB, 5400 * kMB));
    REQUIRE(st.next_refill_key(&kf2, 2000 * kMB, 5400 * kMB));
    CHECK(st.in_flight == 2);
    CHECK(kf1 == k_tex);
    CHECK(kf2 == k_tgt);
    CHECK(st.finish_refill(kf1, 100, true));
    CHECK(st.finish_refill(kf2, 101, true));
    CHECK(st.in_flight == 0);

    // Fill remaining 2 slots (2 tex + 2 tgt).
    BlockKey k{};
    uint64_t next_h = 102;
    for (int i = 0; i < 2; i++) {
        REQUIRE(st.next_refill_key(&k, 2000 * kMB, 5400 * kMB));
        CHECK(st.finish_refill(k, next_h++, true));
    }
    CHECK_FALSE(st.next_refill_key(&k, 2000 * kMB, 5400 * kMB));  // full
    CHECK(st.cached_count() == 4);
    CHECK(st.cached_bytes() == 4 * kBlk);
    CHECK(st.st_refilled == 4);

    // finish_refill rejects when ok==false or when already at max_blocks.
    CHECK_FALSE(st.finish_refill(k_tex, 999, false));
    CHECK_FALSE(st.finish_refill(k_tex, 998, true));
    CHECK(st.cached_count() == 4);

    // Pop matches exact priority key, LIFO order.
    uint64_t h1 = 0, h2 = 0, h3 = 0;
    CHECK(st.try_pop(k_tex, &h1));
    CHECK(st.try_pop(k_tex, &h2));
    CHECK(h1 > h2);  // LIFO
    CHECK_FALSE(st.try_pop(k_tex, &h3));  // tex tier empty, tgt tier untouched
    CHECK(st.cached_count() == 2);
    CHECK(st.st_hits == 2);

    // Direct miss is tracked and recycled back on free; ineligible direct alloc is not tracked.
    st.record_direct_alloc(554, make_key(16 * kMB));
    CHECK(st.issued.find(554) == st.issued.end());
    st.record_direct_alloc(555, k_tex);
    CHECK(st.st_misses == 2);
    bool tracked = false;
    CHECK_FALSE(st.try_recycle(9999, &tracked));
    CHECK_FALSE(tracked);
    // Backoff suppresses recycling even when unpressed and below cap (B5).
    CHECK_FALSE(st.try_recycle(555, &tracked, true));
    CHECK(tracked);
    CHECK(st.cached_count() == 2);
    // Re-issue and recycle cleanly without backoff.
    st.record_direct_alloc(556, k_tex);
    CHECK(st.try_recycle(556, &tracked, false));
    CHECK(tracked);
    CHECK(st.st_recycled == 1);
    CHECK(st.cached_count() == 3);

    // Recycle obeys max_blocks cap.
    CHECK(st.try_recycle(h1, &tracked));
    CHECK(st.cached_count() == 4);
    CHECK_FALSE(st.try_recycle(h2, &tracked));  // cap full -> caller frees
    CHECK(tracked);
    CHECK(st.cached_count() == 4);

    // Independent Linux and VRAM pressure flags + try_recycle suppressed while pressed.
    CHECK(st.set_pressure(true, true));
    CHECK(st.set_pressure(false, true));
    CHECK(st.is_pressed());
    CHECK_FALSE(st.next_refill_key(&k, 2000 * kMB, 5400 * kMB));
    std::vector<uint64_t> freed;
    // Exact block-multiple drain takes exactly 1 block.
    CHECK(st.drain_take(kBlk, freed) == kBlk);
    CHECK(freed.size() == 1);

    // F8: 1-block reserve rebalancing on alternating texture and render-target misses.
    {
        ReserveState<uint64_t> one;
        one.configure(kBlk, /*dev_local_mask=*/0x1u, /*cap_blocks=*/1);
        one.seed_key(k_tex);
        BlockKey rk{};
        REQUIRE(one.next_refill_key(&rk, 2000 * kMB, 5400 * kMB));
        CHECK(rk == k_tex);
        CHECK(one.finish_refill(rk, 1001, true));
        // Render-target misses when the 1-block reserve holds k_tex: evicts k_tex and refills k_tgt.
        uint64_t evicted = 0;
        CHECK(one.record_direct_alloc(2001, k_tgt, &evicted));
        CHECK(evicted == 1001);
        REQUIRE(one.next_refill_key(&rk, 2000 * kMB, 5400 * kMB));
        CHECK(rk == k_tgt);
        CHECK(one.finish_refill(rk, 1002, true));
        uint64_t got = 0;
        CHECK(one.try_pop(k_tgt, &got));
        CHECK(got == 1002);
        // Refill k_tgt again, then texture misses: evicts k_tgt and refills k_tex.
        REQUIRE(one.next_refill_key(&rk, 2000 * kMB, 5400 * kMB));
        CHECK(one.finish_refill(rk, 1003, true));
        evicted = 0;
        CHECK(one.record_direct_alloc(2002, k_tex, &evicted));
        CHECK(evicted == 1003);
        REQUIRE(one.next_refill_key(&rk, 2000 * kMB, 5400 * kMB));
        CHECK(rk == k_tex);
        CHECK(one.finish_refill(rk, 1004, true));
        CHECK(one.try_pop(k_tex, &got));
        CHECK(got == 1004);
    }
    CHECK(st.cached_count() == 3);
    st.record_direct_alloc(600, k_tex);
    CHECK_FALSE(st.try_recycle(600, &tracked));  // pressed -> must NOT recycle even with free slot!
    CHECK(tracked);
    CHECK(st.cached_count() == 3);

    // Non-multiple partial drain (50 MB -> 2 blocks = 64 MB) then full drain.
    CHECK(st.drain_take(50 * kMB, freed) == 2 * kBlk);
    CHECK(freed.size() == 3);
    CHECK(st.cached_count() == 1);
    CHECK(st.drain_take(UINT64_MAX, freed) == kBlk);
    CHECK(freed.size() == 4);
    CHECK(st.cached_count() == 0);
    CHECK(st.st_drained == 4);

    // Refill finishing after pressure became active is rejected.
    CHECK_FALSE(st.set_pressure(false, false));
    REQUIRE(st.next_refill_key(&k, 2000 * kMB, 5400 * kMB));
    CHECK(st.set_pressure(true, false));
    CHECK_FALSE(st.finish_refill(k, 777, true));
    CHECK(st.cached_count() == 0);
    CHECK(st.in_flight == 0);

    // kMaxSeedKeys cap enforced.
    CHECK_FALSE(st.set_pressure(false, false));
    CHECK(st.seed_key(make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT, true, 0.5f)));
    CHECK(st.seed_key(make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT, true, 0.75f)));
    CHECK(st.seeded_keys.size() == kMaxSeedKeys);
    CHECK_FALSE(st.seed_key(make_key(kBlk, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT, true, 0.9f)));

    // Stopping blocks try_pop, record_direct_alloc, and finish_refill.
    REQUIRE(st.next_refill_key(&k, 2000 * kMB, 5400 * kMB));
    CHECK(st.finish_refill(k, 800, true));
    REQUIRE(st.next_refill_key(&k, 2000 * kMB, 5400 * kMB));
    st.stopping = true;
    CHECK_FALSE(st.try_pop(k, &h3));
    st.record_direct_alloc(801, k_tex);
    CHECK(st.issued.find(801) == st.issued.end());
    CHECK_FALSE(st.finish_refill(k, 802, true));
}

TEST_CASE("ReserveState concurrent pop/recycle/refill/drain stress") {
    std::mutex mu;
    ReserveState<uint64_t> st;
    st.configure(kBlk, kDevMask, 6);
    const BlockKey key = make_key();
    st.seed_key(key);

    std::atomic<uint64_t> gen{1};
    std::atomic<bool> done{false};
    std::atomic<int64_t> live_handles{0};

    std::thread worker([&] {
        while (!done.load(std::memory_order_relaxed)) {
            BlockKey k{};
            bool ok = false;
            {
                std::lock_guard lk(mu);
                ok = st.next_refill_key(&k, 2000 * kMB, 5400 * kMB);
            }
            if (!ok) {
                std::this_thread::yield();
                continue;
            }
            const uint64_t h = gen.fetch_add(1, std::memory_order_relaxed);
            live_handles.fetch_add(1, std::memory_order_relaxed);
            bool kept = false;
            {
                std::lock_guard lk(mu);
                kept = st.finish_refill(k, h, true);
            }
            if (!kept) live_handles.fetch_sub(1, std::memory_order_relaxed);
        }
    });

    std::vector<uint64_t> held;
    for (int iter = 0; iter < 500; iter++) {
        uint64_t h = 0;
        bool hit = false;
        {
            std::lock_guard lk(mu);
            hit = st.try_pop(key, &h);
        }
        if (!hit) {
            h = gen.fetch_add(1, std::memory_order_relaxed);
            live_handles.fetch_add(1, std::memory_order_relaxed);
            std::lock_guard lk(mu);
            st.record_direct_alloc(h, key);
        }
        held.push_back(h);
        if (held.size() > 8) {
            const uint64_t old = held.front();
            held.erase(held.begin());
            bool recycled = false;
            {
                std::lock_guard lk(mu);
                recycled = st.try_recycle(old);
            }
            if (!recycled) live_handles.fetch_sub(1, std::memory_order_relaxed);
        }
        if (iter % 100 == 50) {
            std::vector<uint64_t> drained;
            {
                std::lock_guard lk(mu);
                st.set_pressure(true, false);
                st.drain_take(UINT64_MAX, drained);
            }
            live_handles.fetch_sub((int64_t)drained.size(), std::memory_order_relaxed);
            {
                std::lock_guard lk(mu);
                st.set_pressure(false, false);
            }
        }
    }

    done.store(true, std::memory_order_relaxed);
    worker.join();

    std::vector<uint64_t> drained;
    {
        std::lock_guard lk(mu);
        st.stopping = true;
        st.drain_take(UINT64_MAX, drained);
    }
    live_handles.fetch_sub((int64_t)drained.size(), std::memory_order_relaxed);
    for (uint64_t h : held) {
        bool recycled = false;
        {
            std::lock_guard lk(mu);
            recycled = st.try_recycle(h);
        }
        CHECK_FALSE(recycled);
        live_handles.fetch_sub(1, std::memory_order_relaxed);
    }
    CHECK(live_handles.load() == 0);
    CHECK(st.cached_count() == 0);
    CHECK(st.issued.empty());
}

TEST_CASE("renderer wiring for RX_VK_VMA_BLOCK_RESERVE") {
    const std::string vma = read_repo_file("gpu/vk/vk_vma.cpp");
    const std::string tex = read_repo_file("gpu/vk/vk_texture.cpp");
    const std::string main_vk = read_repo_file("gpu/vk/vk_main.cpp");
    const std::string sw = read_repo_file("gpu/vk/switches.def");

    CHECK(src_has(sw, "SW(RX_VK_VMA_BLOCK_RESERVE, hw,"));
    CHECK(src_has(vma, "#include \"vma_block_reserve.h\""));
    CHECK(src_has(vma, "getenv(\"RX_VK_VMA_BLOCK_RESERVE\")"));
    CHECK(src_has(vma, "pure_device_local_types()"));
    CHECK(src_has(vma, "f.vkGetDeviceProcAddr = reserve_gdpa;"));
    CHECK(src_has(vma, "vma_block_reserve::target_block_bytes("));
    CHECK(src_has(vma, "reserve_stop_and_drain();"));
    CHECK(src_has(vma, "if (vma_block_reserve_drain(UINT64_MAX) > 0) res = reserve_real_alloc(d, pInfo, pAlloc, pMem);"));
    CHECK(src_has(vma, "vram_usage_now(&used, &allowed)"));
    CHECK(src_has(vma, "vma_bump_budget_frame();"));
    CHECK(src_has(vma, "block_reserve.try_recycle(mem, nullptr, backed_off)"));
    CHECK(src_has(tex, "add({\"block reserve\","));
    CHECK(src_has(tex, "vma_block_reserve_drain(UINT64_MAX);"));
    CHECK(src_has(tex, "vma_block_reserve_pressure("));
    CHECK(src_has(main_vk, "vma_block_reserve_close();"));
}
