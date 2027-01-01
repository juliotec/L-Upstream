// Cold-path DEVICE_LOCAL retry ladder for create_image (vram_spill_retry.h):
// dedicated retry, reaper reclaim, synchronous target-pool drain, idle VRAM staging drain,
// cold texture eviction, non-target scope, exhaustion fallback, and kill switch.
#include "check.h"
#include <cstdint>
#include <string>
#include <vector>
#include "gpu/vk/vram_spill_retry.h"

namespace {
using vram_spill_retry::Outcome;
using vram_spill_retry::outcome_name;
using vram_spill_retry::try_device_local;

constexpr uint64_t kWant = 23658496ull;   // 2432x2432 D32_SFLOAT
constexpr uint64_t kPoolFreed = 8ull << 20;
constexpr uint64_t kStagingFreed = 32ull << 20;
constexpr uint64_t kEvictFreed = 24ull << 20;

struct Trace {
    std::vector<bool> alloc_dedicated;
    std::vector<uint64_t> reap_wants;
    std::vector<uint64_t> pool_wants;
    std::vector<uint64_t> staging_wants;
    std::vector<uint64_t> evict_wants;
};
}  // namespace

TEST_CASE("1: dedicated DEVICE_LOCAL succeeds on first try without reclaim") {
    Trace t;
    const Outcome out = try_device_local(
        true, false, true, kWant,
        [&](bool ded) { t.alloc_dedicated.push_back(ded); return ded; },
        [&](uint64_t w) { t.reap_wants.push_back(w); return kWant; },
        [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
        [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
        [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
    CHECK(out == Outcome::dedicated);
    CHECK(std::string(outcome_name(out)) == "dedicated");
    CHECK(t.alloc_dedicated == std::vector<bool>{true});
    CHECK(t.reap_wants.empty());
    CHECK(t.pool_wants.empty());
    CHECK(t.staging_wants.empty());
    CHECK(t.evict_wants.empty());
}

TEST_CASE("2: dedicated fails, reap_now frees enough, later steps skipped") {
    SUBCASE("succeeds with dedicated retry after reap") {
        Trace t;
        int tries = 0;
        const Outcome out = try_device_local(
            true, false, true, kWant,
            [&](bool ded) { t.alloc_dedicated.push_back(ded); return ++tries == 2; },
            [&](uint64_t w) { t.reap_wants.push_back(w); return kWant; },
            [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
            [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
            [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
        CHECK(out == Outcome::reap_dedicated);
        CHECK(std::string(outcome_name(out)) == "reap+dedicated");
        CHECK(t.alloc_dedicated == std::vector<bool>{true, true});
        CHECK(t.reap_wants == std::vector<uint64_t>{kWant});
        CHECK(t.pool_wants.empty());
        CHECK(t.staging_wants.empty());
        CHECK(t.evict_wants.empty());
    }
    SUBCASE("succeeds with default retry after reap") {
        Trace t;
        int tries = 0;
        const Outcome out = try_device_local(
            true, false, true, kWant,
            [&](bool ded) { t.alloc_dedicated.push_back(ded); return ++tries == 3; },
            [&](uint64_t w) { t.reap_wants.push_back(w); return kWant; },
            [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
            [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
            [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
        CHECK(out == Outcome::reap_default);
        CHECK(std::string(outcome_name(out)) == "reap+default");
        CHECK(t.alloc_dedicated == std::vector<bool>{true, true, false});
        CHECK(t.reap_wants == std::vector<uint64_t>{kWant});
        CHECK(t.pool_wants.empty());
        CHECK(t.staging_wants.empty());
        CHECK(t.evict_wants.empty());
    }
}

TEST_CASE("3: dedicated and reap_now insufficient, target-pool drain rescues target") {
    Trace t;
    int tries = 0;
    const Outcome out = try_device_local(
        true, false, true, kWant,
        [&](bool ded) { t.alloc_dedicated.push_back(ded); return ++tries == 2; },
        [&](uint64_t w) { t.reap_wants.push_back(w); return uint64_t{0}; },
        [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
        [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
        [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
    CHECK(out == Outcome::pool_dedicated);
    CHECK(std::string(outcome_name(out)) == "target-pool+dedicated");
    CHECK(t.alloc_dedicated == std::vector<bool>{true, true});
    CHECK(t.reap_wants == std::vector<uint64_t>{kWant});
    CHECK(t.pool_wants == std::vector<uint64_t>{kWant});
    CHECK(t.staging_wants.empty());
    CHECK(t.evict_wants.empty());
}

TEST_CASE("4: pool frees only 8 MB, idle VRAM staging drain rescues target") {
    SUBCASE("staging rescues via dedicated, cold-tex eviction skipped") {
        Trace t;
        int tries = 0;
        const Outcome out = try_device_local(
            true, false, true, kWant,
            [&](bool ded) { t.alloc_dedicated.push_back(ded); return ++tries == 4; },
            [&](uint64_t w) { t.reap_wants.push_back(w); return uint64_t{0}; },
            [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
            [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
            [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
        CHECK(out == Outcome::staging_dedicated);
        CHECK(std::string(outcome_name(out)) == "staging+dedicated");
        CHECK(t.alloc_dedicated == std::vector<bool>{true, true, false, true});
        CHECK(t.reap_wants == std::vector<uint64_t>{kWant});
        CHECK(t.pool_wants == std::vector<uint64_t>{kWant});
        CHECK(t.staging_wants == std::vector<uint64_t>{kWant});
        CHECK(t.evict_wants.empty());
    }
    SUBCASE("cold-tex eviction rescues when staging also insufficient") {
        Trace t;
        int tries = 0;
        const Outcome out = try_device_local(
            true, false, true, kWant,
            [&](bool ded) { t.alloc_dedicated.push_back(ded); return ++tries == 7; },
            [&](uint64_t w) { t.reap_wants.push_back(w); return uint64_t{0}; },
            [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
            [&](uint64_t w) { t.staging_wants.push_back(w); return uint64_t{16ull << 20}; },
            [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
        CHECK(out == Outcome::evict_default);
        CHECK(std::string(outcome_name(out)) == "cold-tex+default");
        CHECK(t.alloc_dedicated == std::vector<bool>{true, true, false, true, false, true, false});
        CHECK(t.evict_wants == std::vector<uint64_t>{kWant});
    }
}

TEST_CASE("5: non-target skips dedicated retry and all target reclaim") {
    Trace t;
    const Outcome out = try_device_local(
        true, false, false, kWant,
        [&](bool ded) { t.alloc_dedicated.push_back(ded); return true; },
        [&](uint64_t w) { t.reap_wants.push_back(w); return kWant; },
        [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
        [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
        [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
    CHECK(out == Outcome::failed);
    CHECK(t.alloc_dedicated.empty());
    CHECK(t.reap_wants.empty());
    CHECK(t.pool_wants.empty());
    CHECK(t.staging_wants.empty());
    CHECK(t.evict_wants.empty());
}

TEST_CASE("6: total VRAM exhaustion returns failed cleanly with bounded attempts") {
    SUBCASE("all reclaim steps return 0") {
        Trace t;
        const Outcome out = try_device_local(
            true, false, true, kWant,
            [&](bool ded) { t.alloc_dedicated.push_back(ded); return false; },
            [&](uint64_t w) { t.reap_wants.push_back(w); return uint64_t{0}; },
            [&](uint64_t w) { t.pool_wants.push_back(w); return uint64_t{0}; },
            [&](uint64_t w) { t.staging_wants.push_back(w); return uint64_t{0}; },
            [&](uint64_t w) { t.evict_wants.push_back(w); return uint64_t{0}; });
        CHECK(out == Outcome::failed);
        CHECK(std::string(outcome_name(out)) == "failed");
        CHECK(t.alloc_dedicated == std::vector<bool>{true});
        CHECK(t.reap_wants.size() == 1);
        CHECK(t.pool_wants.size() == 1);
        CHECK(t.staging_wants.size() == 1);
        CHECK(t.evict_wants.size() == 1);
    }
    SUBCASE("reclaim frees bytes but retries still fail") {
        Trace t;
        const Outcome out = try_device_local(
            true, true, true, kWant,
            [&](bool ded) { t.alloc_dedicated.push_back(ded); return false; },
            [&](uint64_t w) { t.reap_wants.push_back(w); return kWant; },
            [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
            [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
            [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
        CHECK(out == Outcome::failed);
        CHECK(t.alloc_dedicated == std::vector<bool>{true, false, true, false, true, false, true, false});
        CHECK(t.reap_wants.size() == 1);
        CHECK(t.pool_wants.size() == 1);
        CHECK(t.staging_wants.size() == 1);
        CHECK(t.evict_wants.size() == 1);
    }
}

TEST_CASE("7: kill switch disabled skips dedicated retry and reclaim") {
    Trace t;
    const Outcome out = try_device_local(
        false, false, true, kWant,
        [&](bool ded) { t.alloc_dedicated.push_back(ded); return true; },
        [&](uint64_t w) { t.reap_wants.push_back(w); return kWant; },
        [&](uint64_t w) { t.pool_wants.push_back(w); return kPoolFreed; },
        [&](uint64_t w) { t.staging_wants.push_back(w); return kStagingFreed; },
        [&](uint64_t w) { t.evict_wants.push_back(w); return kEvictFreed; });
    CHECK(out == Outcome::failed);
    CHECK(t.alloc_dedicated.empty());
    CHECK(t.reap_wants.empty());
    CHECK(t.pool_wants.empty());
    CHECK(t.staging_wants.empty());
    CHECK(t.evict_wants.empty());
}
