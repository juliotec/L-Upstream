// The memory new to every pool (gpu/vk/pools_ever.h), whose copy in a mirror made before the pool may be stale: each page
// is told once, when a pool first holds it, whatever pools come and go over it.
#include "check.h"
#include "gpu/vk/pools_ever.h"

#include <random>
#include <utility>
#include <vector>

using Ranges = std::vector<std::pair<uint64_t, uint64_t>>;
static Ranges added(PoolsEver& p, uint64_t lo, uint64_t hi) {
    Ranges got;
    p.add(lo, hi, [&](uint64_t a, uint64_t b) { got.push_back({a, b}); });
    return got;
}

TEST_CASE("a pool's memory is new once") {
    PoolsEver p;
    CHECK(added(p, 100, 200) == Ranges{{100, 200}});
    CHECK(added(p, 100, 200).empty());     // (the same pool made again)
    CHECK(added(p, 120, 150).empty());     // (one inside it)
    CHECK(added(p, 200, 250) == Ranges{{200, 250}});   // (its neighbour, after it)
    CHECK(added(p, 50, 100) == Ranges{{50, 100}});     // (and before)
    CHECK(added(p, 50, 250).empty());      // (one over all three)
}

TEST_CASE("only the parts between older pools are new") {
    PoolsEver p;
    added(p, 100, 200), added(p, 300, 400), added(p, 500, 600);
    CHECK(added(p, 150, 550) == Ranges{{200, 300}, {400, 500}});
    CHECK(added(p, 0, 700) == Ranges{{0, 100}, {600, 700}});
}

TEST_CASE("any pools in any order: each page exactly once") {
    std::mt19937 rng(7);
    for (int round = 0; round < 200; round++) {
        PoolsEver p;
        std::vector<int> want(256), told(256);
        for (int k = 0; k < 24; k++) {
            const uint64_t lo = rng() % 250, hi = lo + 1 + rng() % (256 - lo);
            uint64_t last = lo;
            for (const auto& [a, b] : added(p, lo, hi)) {
                CHECK((a >= last && a < b && b <= hi));
                last = b;
                for (uint64_t i = a; i < b; i++) told[i]++;
            }
            for (uint64_t i = lo; i < hi; i++) want[i] = 1;
            CHECK(told == want);
        }
    }
}
