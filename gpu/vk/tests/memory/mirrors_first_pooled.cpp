// mirrors_first_pooled (gpu/vk/vk_memory.cpp): a model the game wrote and then made a pool of, in a chunk whose mirror a
// neighbouring pool had made before, was drawn from what that memory held earlier for as long as it was loaded (a dark
// slab over the road): its pages had no write mark, as the GPU did not map them. The cut is the real code; the pools and
// the pages' generations are stand-ins.
#include "check.h"

#include "std_all.h"

namespace {
constexpr uint64_t kPageShift = 12, PAGE = 4096;
struct Pool {
    uint64_t lo = 0, hi = 0, synced_gen = 0;
    enum : uint8_t { MIRROR_NONE, MIRROR_WANTED, MIRROR_ON, MIRROR_REFUSED } mstate = MIRROR_NONE;
    bool inherit_pending = false;
};
std::map<uint64_t, Pool> imported;
std::deque<std::map<uint64_t, Pool>::node_type> retired_pools;
std::map<uint64_t, uint64_t> gens;   // page -> generation
uint64_t gen_now = 10;
int views_bumped;
uint64_t page_gen(uint64_t p) { return gens.count(p) ? gens[p] : 0; }
void stamp_page(uint64_t p, uint64_t g) { gens[p] = g; }
void cap_view_bump() { views_bumped++; }
void logf(const char*, ...) {}

#include "cut/mirrors_first_pooled.inc"

/// Pages 100 to 199 imported as one chunk, with a mirror up to date
Pool& chunk(uint64_t first_page = 100) {
    Pool& p = imported[first_page * PAGE];
    p.lo = first_page * PAGE, p.hi = (first_page + 100) * PAGE, p.mstate = Pool::MIRROR_ON, p.synced_gen = gen_now;
    return p;
}
void reset() { imported.clear(), retired_pools.clear(), gens.clear(), views_bumped = 0; }
using Pages = std::vector<uint32_t>;
} // namespace

TEST_CASE("what a new pool holds is read again where a mirror has a copy") {
    reset();
    const Pool& p = chunk();
    CHECK(mirrors_first_pooled({{150 * PAGE, 153 * PAGE}}) == Pages{150, 151, 152});
    for (uint64_t page = 100; page < 200; page++) CHECK((page_gen(page) > p.synced_gen) == (page >= 150 && page < 153));
    CHECK(views_bumped == 1);
}

TEST_CASE("only the part of the pool inside the mirror") {
    reset();
    chunk();
    CHECK(mirrors_first_pooled({{0, 101 * PAGE}, {199 * PAGE, 5000 * PAGE}}) == Pages{100, 199});
}

TEST_CASE("a page stamped since the sync keeps its stamp, so its capture still answers for it") {
    reset();
    const Pool& p = chunk();
    gens[151] = ++gen_now;
    const uint64_t captured = gens[151];
    CHECK(mirrors_first_pooled({{150 * PAGE, 153 * PAGE}}) == Pages{150, 152});
    CHECK((gens[151] == captured && captured > p.synced_gen));
}

TEST_CASE("a pool with no mirror reads its memory in place: nothing to do") {
    reset();
    chunk().mstate = Pool::MIRROR_WANTED;
    const uint64_t before = gen_now;
    CHECK(mirrors_first_pooled({{150 * PAGE, 153 * PAGE}}).empty());
    CHECK((gen_now == before && views_bumped == 0));
}

TEST_CASE("a retired pool's mirror a new one is still to take over") {
    reset();
    chunk().inherit_pending = true;
    retired_pools.push_back(imported.extract(imported.begin()));
    CHECK(mirrors_first_pooled({{150 * PAGE, 151 * PAGE}}) == Pages{150});
    reset();
    chunk();   // (taken over, or never to be)
    retired_pools.push_back(imported.extract(imported.begin()));
    CHECK(mirrors_first_pooled({{150 * PAGE, 151 * PAGE}}).empty());
}
