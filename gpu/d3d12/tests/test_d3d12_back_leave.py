"""With RX_D3D12_BACK_LEAVE=1 a large home the CPU does not touch goes back to its pool's VRAM mirror alone (gpu/d3d12/d3d_draw.cpp,
gpu/vk/wb_learn.h; docs/d3d12.md section 5.3), and whatever needs the pool itself still finds the GPU's words there.

The homes, the rule and back_diffs are cut out of the source and run over a model of the memory: a pool, its mirror, the homes and
their shadows as arrays, and a GPU that runs each submit's work 0 to 4 submits late, the comparison's pass as back_diff.comp does
it (test_d3d12_back_diff.py holds the shader to that). For 1500 submits the CPU writes words, a collection finds them, homes go
live, the GPU writes words in them, and they go back. Each word belongs to one side, so what each must read is known. It checks:
  - a read through the mirror finds the GPU's newest words, in every submit;
  - most bytes are left out, and the pool then does not have them (the copies are really gone);
  - a part the CPU reads (homes_invalidated) is in the pool once the next submit ran, and always from then on;
  - a page the CPU wrote, copied from the pool into the mirror and the home, keeps the GPU's words beside the CPU's, but the first
    time, when what was left out there is given up: the page is then as the pool has it, in all three;
  - a word the CPU wrote with the value the pool had (a zero over a zero) stays, whatever the GPU had left out there, and so do
    pages the game gave back, before a collection finds the host's zeros;
  - a home whose pool the game made again goes back to it and is given up, one whose pool is gone is given up alone;
  - GPU work that uses the pool itself (leave_yield) finds all of it there, a home given up too;
  - a word the CPU wrote over the GPU's stays as the CPU wrote it as the range goes back;
  - the switch off, a table that forgot, a home long unused: all of it back, and none dropped before;
  - no range is left out with no mirror, over a page stored to in the pool, or whose pointers do not read the mirror.
Then broken variants of the source must each fail.

    python -I -B gpu/d3d12/tests/test_d3d12_back_leave.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, str(Path(__file__).resolve().parent))
from srccut import block   # noqa: E402
from test_d3d12_live_clean_back import run   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
ROOT = Path(__file__).resolve().parents[3]
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"

HARNESS = r"""
#include <algorithm>
#include <array>
#include <atomic>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <functional>
#include <map>
#include <mutex>
#include <random>
#include <vector>
#include "@ROOT@/gpu/vk/wb_learn.h"
#define CHECK(c, ...) ((c) ? (void)0 : (std::printf("FAIL: " __VA_ARGS__), std::printf("\n"), std::exit(1)))

struct ID3D12Resource { std::vector<uint32_t> w; };
struct ID3D12GraphicsCommandList {} the_list;
ID3D12Resource pool, mirror, home_mem, shadow_mem;
struct { ID3D12Resource* p; ID3D12Resource* get() const { return p; } explicit operator bool() const { return p; } } home_buf{&home_mem}, shadow_buf{&shadow_mem};
struct { bool pso = true; } homes_diff;
struct { uint64_t signaled = 0; } dev;
void logf(const char*, ...) {}
int env_int(const char*, int) { return 1; }
bool battlemage() { return false; }   // (the B-series cards' defaults: gpu/d3d12/tests/test_d3d12_bseries_defaults.py)
void diag_aside(const char*) {}
void diag_aside_end() {}
bool homes_kept() { return true; }
bool back_mirror_wanted() { return true; }
struct { bool back_leave = true, mirrors = true; } switches;
const auto& list_switches() { return switches; }
uint64_t home_frame = 0, twin_gen = 1;
int64_t st_diffed_bytes = 0;
std::map<uint64_t, uint64_t> direct_pages;
bool marked_in(const std::map<uint64_t, uint64_t>& set, uint64_t lo, uint64_t hi) {
    for (const auto& [a, b] : set) if (a < hi && lo < b) return true;
    return false;
}
bool have_mirror = true;
int asked_mirrors = 0;
void mirror_want(ID3D12Resource* p, uint64_t lo, uint64_t hi) { CHECK(p == &pool && lo < hi, "a mirror asked for elsewhere"), asked_mirrors++; }
ID3D12Resource* back_mirror_of(ID3D12Resource*, uint64_t, uint64_t) { return have_mirror ? &mirror : nullptr; }
// (the page table: a window over the pool, one view)
namespace lsvk { struct PageWindow { uint64_t base, bytes, first; }; constexpr PageWindow kPageWindows[] = {{0, 1ull << 26, 0}}; }
constexpr uint64_t kPoolViews = 4;
struct PoolView { ID3D12Resource* buf; uint64_t offset, bytes, mirror, mirror_at; };
std::vector<PoolView> pool_views{{&pool, 0, 1ull << 26, 1, 0}};
std::vector<uint64_t> pages_shadow(1 << 14, kPoolViews << 32);
uint64_t some_entry, *mirror_pages_cpu = &some_entry;
// (the CPU's writes: each page's generation)
std::vector<uint32_t> page_gen(1 << 14, 0);
uint32_t gen_now = 0;
void memory_written_runs(uint64_t lo, uint64_t n, uint32_t since, std::vector<std::pair<uint64_t, uint64_t>>* out) {
    for (uint64_t p = lo >> 12; p <= (lo + n - 1) >> 12; p++)
        if (page_gen[p] > since) out->push_back({std::max(lo, p << 12), std::min(lo + n, (p + 1) << 12)});
}
// (the GPU: each submit's work, run later)
using Work = std::vector<std::function<void()>>;
std::deque<Work> gpu;
struct Host { uint32_t maps = 1; uint32_t maps_generation() const { return maps; } } the_host, *host = &the_host;
bool pool_now = true, pool_there = true;   // (the homes' buffer is still its pool's; the range is in a pool)
bool inplace_current(ID3D12Resource* b, uint64_t lo, uint64_t hi) { CHECK(b == &pool && !lo && lo < hi, "another buffer asked for"); return pool_now; }
uint64_t pool_start(uint64_t) { return pool_there; }
Work open_list;
ID3D12GraphicsCommandList* cmd() { return &the_list; }

@LIVE_RANGE@;
@HEAP@;
@HOME@;
@SET@;
HomeSet homes;
void leave_yield(uint64_t lo, uint64_t hi, bool whole = false);
@PART@;
void home_pages_in(ID3D12GraphicsCommandList*, Home& h, const std::vector<std::pair<uint64_t, uint64_t>>& runs) {
    for (auto [a, b] : runs) {
        CHECK(h.lo <= a && a < b && b <= h.hi, "a part copied in that is not the home's");
        open_list.push_back([a, b, off = h.pool_off + (a - h.lo), at = h.at + (a - h.lo)] {
            std::copy_n(&pool.w[off / 4], (b - a) / 4, &home_mem.w[at / 4]), std::copy_n(&pool.w[off / 4], (b - a) / 4, &shadow_mem.w[at / 4]);
        });
    }
}
void leave_given_back(uint64_t lo, uint64_t hi);
constexpr uint32_t kDiffMirrored = 1, kDiffLeave = 2, kDiffMerge = 4;
@DIFFABLE@
int64_t pool_stores = 0;
void diff_parts(ID3D12GraphicsCommandList*, const std::vector<DiffPart>& parts) {
    for (size_t a = 0; a < parts.size(); a++)
        for (size_t b = 0; b < a; b++)
            CHECK(parts[a].at >= parts[b].at + parts[b].n || parts[b].at >= parts[a].at + parts[a].n, "two parts of a pass over the same bytes");
    for (const DiffPart& r : parts)
        open_list.push_back([r] {
            for (uint64_t i = 0; i < r.n / 4; i++) {
                const uint32_t h = home_mem.w[r.at / 4 + i];
                uint32_t& s = shadow_mem.w[r.at / 4 + i];
                uint32_t& p = r.pool->w[r.pool_off / 4 + i];
                if (r.how == kDiffLeave) { r.mirror->w[r.pool_off / 4 + i] = h; continue; }
                if (h == s || ((r.how & kDiffMerge) && p != s)) continue;
                s = p = h, pool_stores++;
                if (r.how & kDiffMirrored) r.mirror->w[r.pool_off / 4 + i] = h;
            }
        });
}
@RULE@
void homes_invalidated(uint64_t guest, uint64_t n) { if (guest && leave_wanted()) leave_invalidated(guest, n, "the game read"); }

// ---- the model
constexpr uint64_t kBytes = 16ull << 20;
std::mt19937_64 rng(3994);
std::vector<uint32_t> truth;   // (each word as the stream has it)
bool cpus(uint64_t i) { return i % 8 == 3; }   // (the CPU's words, the others the GPU's)
void submit() { gpu.push_back(std::move(open_list)), open_list.clear(), dev.signaled++; }
void run_gpu(size_t leave) {
    while (gpu.size() > leave) { for (auto& f : gpu.front()) f(); gpu.pop_front(); }
}
// (at this place of the list: every GPU word of [lo, hi) in `where` is what the stream wrote)
void expect(ID3D12Resource* where, uint64_t lo, uint64_t hi, const char* what) {
    std::vector<uint32_t> want(truth.begin() + (ptrdiff_t)(lo / 4), truth.begin() + (ptrdiff_t)(hi / 4));
    open_list.push_back([=, want = std::move(want)] {
        for (uint64_t i = 0; i < want.size(); i++)
            CHECK(cpus(lo / 4 + i) || where->w[lo / 4 + i] == want[i], "%s: word %#llx", what, (unsigned long long)(lo + i * 4));
    });
}
struct R { uint64_t lo, hi; };
const R ranges[] = {{0x100000, 0x300000}, {0x400080, 0x5C0040}, {0x600000, 0x780000}, {0x800000, 0x810000}};
std::vector<uint64_t> written;   // (pages the CPU wrote, not collected yet)
void cpu_write(uint64_t word, uint32_t v) { pool.w[word] = truth[word] = v, written.push_back(word >> 10); }
int64_t given_up = 0;
void collect() {
    if (written.empty()) return;
    const uint32_t g = ++gen_now;
    std::sort(written.begin(), written.end()), written.erase(std::unique(written.begin(), written.end()), written.end());
    // (one written the first time in a home left out: from here on it is as the pool has it, once all before it ran)
    std::vector<uint64_t> first;
    for (uint64_t p : written)
        if (!homes.left_over(p << 12, (p + 1) << 12).empty() && !leave_table.touched(p << 12, (p + 1) << 12)) first.push_back(p);
    if (!first.empty()) {
        submit(), run_gpu(0);
        for (uint64_t p : first)
            for (uint64_t i = p << 10; i < (p + 1) << 10; i++) given_up += truth[i] != pool.w[i], truth[i] = pool.w[i];
    }
    for (uint64_t p : written) page_gen[p] = g;
    leave_collected(g - 1);
}
void syncs() {   // (mirror_syncs: what went before, then the pages the CPU wrote)
    leave_flush();
    for (uint64_t p : written) open_list.push_back([p] { std::copy_n(&pool.w[p << 10], 1024, &mirror.w[p << 10]); });
    written.clear();
}
void use(const R& r, bool writes) {
    Home* h = homes.holding(r.lo, r.hi);
    std::vector<std::pair<uint64_t, uint64_t>> in;
    if (!h) h = homes.make(r.lo, r.hi, &pool, r.lo, home_frame, dev.signaled), CHECK(h, "no home"), in.push_back({r.lo, r.hi});
    else memory_written_runs(r.lo, r.hi - r.lo, h->gen, &in);
    h->gen = gen_now, h->used = home_frame, h->live = true;
    for (auto [a, b] : in)
        open_list.push_back([a, b, at = h->at + (a - r.lo)] {
            std::copy_n(&pool.w[a / 4], (b - a) / 4, &home_mem.w[at / 4]), std::copy_n(&pool.w[a / 4], (b - a) / 4, &shadow_mem.w[at / 4]);
        });
    if (writes)
        for (int k = 0; k < 300; k++) {
            const uint64_t i = r.lo / 4 + rng() % ((r.hi - r.lo) / 4);
            if (cpus(i)) continue;
            const uint32_t v = truth[i] = (uint32_t)rng();
            open_list.push_back([at = h->at / 4 + i - r.lo / 4, v] { home_mem.w[at] = v; });
        }
    std::vector<LiveRange> out{{r.lo, r.hi, &pool, r.lo, h->at, home_buf.get(), writes, false}};
    std::vector<uint8_t> diffed(1, 0);
    if (writes) back_diffs(&the_list, out, diffed), CHECK(diffed[0], "a home not compared");
    h->live = false, h->busy = dev.signaled + 1;
}
void begin() {
    for (ID3D12Resource* r : {&pool, &mirror, &home_mem, &shadow_mem}) r->w.assign(kBytes / 4, 0);
    for (auto& v : pool.w) v = (uint32_t)rng();
    mirror.w = truth = pool.w;
    homes.heap.reset(kBytes);
}
void frame_end() { home_frame++, homes.stale(home_frame, 120), leave_line(); }
void frames(int n) { for (int i = 0; i < n; i++) { syncs(); for (const R& r : ranges) use(r, true); submit(), run_gpu(0), frame_end(); } }
void all_back(const char* what) { syncs(); for (const R& r : ranges) expect(&pool, r.lo, r.hi, what); submit(), run_gpu(0); }

int main() {
    begin();
    // ---- probation, then the copies are gone
    frames(10);
    CHECK(homes.lefts == 3, "%zu homes left out after 10 frames (the three over 1 MB)", homes.lefts);
    pool_stores = 0, frames(4);
    CHECK(pool_stores < 1600, "%lld words stored to the pool in 4 frames: the large ones still go back", (long long)pool_stores);
    // ---- the CPU's word over the GPU's stays, and the words beside it are the GPU's
    {
        uint64_t i = 0;
        for (uint64_t k = ranges[0].lo / 4; k < ranges[0].hi / 4 && !i; k++) if (!cpus(k) && pool.w[k] != truth[k]) i = k;
        CHECK(i, "no word the pool lacks");
        cpu_write(i, 0xC0DE), collect(), syncs();
        expect(&pool, i * 4 & ~0xFFFull, (i * 4 & ~0xFFFull) + 4096, "the page the CPU wrote, in the pool");
        expect(&mirror, i * 4 & ~0xFFFull, (i * 4 & ~0xFFFull) + 4096, "the page the CPU wrote, in the mirror");
        submit(), run_gpu(0);
        cpu_write(i, 0xBEEF);   // (not collected yet as the home goes back whole)
        leave_yield(ranges[0].lo, ranges[0].hi, true);
        submit(), run_gpu(0);
        CHECK(pool.w[i] == 0xBEEF, "a word the CPU wrote was written over as its range went back");
        homes.drop(ranges[0].lo), collect();
    }
    // ---- the CPU's word the same as the one the pool had, the GPU's left out: the CPU's stays, through each way back
    for (int way = 0; way < 6; way++) {
        const R& r = ranges[2];
        for (const R& q : ranges) leave_yield(q.lo, q.hi, true);   // (a table that knows nothing: its pages are first ones again)
        submit(), run_gpu(0), leave_table = wb_learn::Table{}, leave_resets = 0, leave_pending.clear(), frames(12);
        uint64_t i = 0;
        for (uint64_t k = r.lo / 4 + 4096; k < r.hi / 4 - 4096 && !i; k++) if (!cpus(k) && pool.w[k] != truth[k]) i = k;
        CHECK(i && homes.m.at(r.lo).left, "no word the pool lacks");
        const uint32_t v = pool.w[i];
        const uint64_t page = i * 4 & ~0xFFFull;
        const auto whole_back = [&] { leave_yield(r.lo, r.hi, true); };
        if (way < 5) cpu_write(i, v);
        if (way == 4) homes_invalidated(page, 4096);   // (the game read there first, not back yet)
        if (way == 5) {   // (given back: the host tells, zeroes it after, and no collection found it yet)
            leave_given_back(page, page + 4096);
            for (uint64_t k = page / 4; k < page / 4 + 1024; k++) pool.w[k] = truth[k];   // (all but one word as the GPU has it)
            pool.w[i] = v, syncs(), whole_back();
        } else {
            collect();
            if (way == 0) syncs(), use(r, true);
            if (way == 1) whole_back();
            if (way == 2) switches.back_leave = false, syncs(), switches.back_leave = true;
            if (way == 3) leave_yield(page, page + 64);
            if (way == 4) syncs();
        }
        submit(), run_gpu(0);
        if (way) whole_back(), submit(), run_gpu(0);
        CHECK(way == 0 || pool.w[i] == v, "way %d: a word the CPU wrote as the pool had it was written over by what the GPU left out", way);
        CHECK(way != 0 || pool.w[i] == truth[i], "a word the CPU wrote as the pool had it is not the stream's as its home went on");
        if (way == 5) truth[i] = v, written.push_back(page >> 12), collect();   // (and the host's zeros found)
        syncs();
    }
    // ---- a pool made again, and one gone
    for (const bool there : {true, false}) {
        for (const R& q : ranges) leave_yield(q.lo, q.hi, true);
        submit(), run_gpu(0), leave_table = wb_learn::Table{}, leave_resets = 0, leave_pending.clear(), frames(12);
        CHECK(homes.lefts == 3 && !homes.m.empty(), "nothing left out before the pool is made again");
        homes_moved(), CHECK(homes.lefts == 3, "homes given up with their pool as it was");
        the_host.maps++, homes_moved(), CHECK(homes.lefts == 3, "homes given up as another pool changed");
        const std::vector<uint32_t> before = pool.w;
        pool_now = false, pool_there = there, the_host.maps++;
        homes.m.at(ranges[0].lo).live = true, homes_moved();
        CHECK(homes.m.size() == 1, "%zu homes on a buffer that is no pool's", homes.m.size());
        homes.m.at(ranges[0].lo).live = false, homes_moved(), CHECK(homes.m.empty(), "a home live at first kept for good");
        if (there) for (const R& r : ranges) expect(&pool, r.lo, r.hi, "a home given up as its pool was made again, in the pool");
        submit(), run_gpu(0);
        CHECK(there || pool.w == before, "words sent to a pool the game freed");
        pool_now = pool_there = true, mirror.w = truth = pool.w;
    }
    // ---- the same as the game reads the part and its home goes back before the next draw's look
    {
        frames(12), syncs();
        uint64_t i = 0;
        for (uint64_t k = ranges[2].lo / 4; k < ranges[2].hi / 4 && !i; k++) if (!cpus(k) && pool.w[k] != truth[k]) i = k;
        CHECK(i, "no word the pool lacks");
        homes_invalidated(i * 4, 4);
        cpu_write(i, 0xF00D);   // (not collected yet)
        std::vector<LiveRange> out{{ranges[2].lo, ranges[2].hi, &pool, ranges[2].lo, homes.m.at(ranges[2].lo).at, home_buf.get(), true, false}};
        std::vector<uint8_t> diffed(1, 0);
        back_diffs(&the_list, out, diffed), submit(), run_gpu(0);
        CHECK(pool.w[i] == 0xF00D, "a word the CPU wrote was written over as a kept part went back");
        leave_yield(ranges[2].lo, ranges[2].hi, true), submit(), run_gpu(0), homes.drop(ranges[2].lo), collect();
    }
    // (the cases above had whole ranges go back for good: a table that knows none of it, or the submits below leave little out)
    for (const R& r : ranges) leave_yield(r.lo, r.hi, true);
    submit(), run_gpu(0), leave_table = wb_learn::Table{}, leave_resets = 0, leave_pending.clear();
    // ---- 1500 submits, the GPU late
    std::vector<R> read;   // (what the CPU reads: always back)
    int64_t mirrored = 0;
    for (int n = 0; n < 1500; n++) {
        for (int k = 0; k < 6; k++) {
            const R& r = ranges[rng() % 4];
            const uint64_t i = r.lo / 4 + (rng() % 5 ? rng() % 4096 : rng() % ((r.hi - r.lo) / 4));   // (mostly the same pages)
            if (cpus(i) && n % 50 < 25) cpu_write(i, (uint32_t)rng());
        }
        if (n % 97 == 50) {
            const uint64_t a = ranges[1].lo + (rng() % 64) * 0x4000;
            homes_invalidated(a, 0x900), read.push_back({a, a + 0x900});
        }
        collect(), syncs();
        for (const R& r : read) expect(&pool, r.lo, r.hi, "a part the CPU reads, in the pool");
        for (const R& r : ranges) if (rng() % 4) use(r, rng() % 5 != 0);
        for (const R& r : read) expect(&pool, r.lo, r.hi, "a part the CPU reads, in the pool as its home went back");
        for (const R& r : ranges) expect(&mirror, r.lo, r.hi, "a read through the mirror"), mirrored++;
        if (n % 211 == 100) {   // (indirect arguments in the pool; then a home given up)
            const uint64_t a = ranges[2].lo + (rng() % 300) * 4096;
            leave_yield(a, a + 12), expect(&pool, a, a + 4096, "indirect arguments, in the pool");
        }
        size_t retires = 0;   // (the count leave_flush asks, kept as the homes change)
        for (const auto& [lo, h] : homes.m) retires += h.left && h.retire;
        CHECK(homes.retires == retires, "%zu homes counted to retire, not %zu", homes.retires, retires);
        if (n == 150) CHECK(homes.lefts == 3, "%zu of the three large homes left out in the late GPU's submits", homes.lefts);
        if (n % 211 == 150) {   // (the game's thread reads a part after the draw's look, then GPU work uses it)
            const uint64_t a = ranges[0].lo + (rng() % 500) * 4096;
            homes_invalidated(a, 4096), leave_yield(a, a + 4096), expect(&pool, a, a + 4096, "a part just read by the game, in the pool");
        }
        if (n % 503 == 400) {
            leave_yield(ranges[2].lo + 64, ranges[2].lo + 128, true);
            expect(&pool, ranges[2].lo, ranges[2].hi, "a home given up, in its pool");
            homes.drop(ranges[2].lo);
        }
        submit(), run_gpu(rng() % 5);
        if (n % 6 == 5) frame_end();
    }
    run_gpu(0);
    CHECK(homes.lefts, "nothing left out at the model's end");
    CHECK(given_up > 100, "only %lld of the GPU's words given up under the CPU's first writes", (long long)given_up);
    // ---- the switch off: all back; on again; the table forgetting; a home long unused
    switches.back_leave = false, all_back("the switch off, in the pool"), CHECK(!homes.lefts, "homes left with the switch off");
    frames(3), CHECK(!homes.lefts, "left out with the switch off"), all_back("the switch off, 3 frames on");
    switches.back_leave = true, frames(12), CHECK(homes.lefts, "nothing left out again");
    leave_table.max_seen = 1, leave_table.max_read = 1;
    { std::vector<std::pair<uint64_t, uint64_t>> k; leave_table.plan(0x900000, 0xB00000, kLeaveFrom, 1, k), leave_table.plan(0xB00000, 0xD00000, kLeaveFrom, 1, k); }
    all_back("the table forgot, in the pool");
    leave_table.max_seen = leave_table.max_read = 8192, frames(12), CHECK(homes.lefts, "nothing left out after the table forgot");
    for (int i = 0; i < 125; i++) frame_end();
    CHECK(homes.m.count(ranges[0].lo), "a home left out was dropped before its bytes went back");
    all_back("a home long unused, in the pool"), frame_end();
    CHECK(homes.m.empty() && !homes.lefts, "homes unused for long still there: %zu, %zu left", homes.m.size(), homes.lefts);
    CHECK(!homes.retires, "%zu homes still counted to retire", homes.retires);
    // ---- never left out: no mirror; a page stored to in the pool; pointers that do not read the mirror
    frames(12), CHECK(homes.lefts, "nothing left out before the last cases");
    have_mirror = false, frames(1), CHECK(!homes.lefts, "left out with no mirror"), CHECK(asked_mirrors >= 3, "no mirror asked for"), have_mirror = true;
    direct_pages = {{0x101000, 0x102000}, {0x500000, 0x501000}, {0x700000, 0x701000}}, frames(1);
    CHECK(!homes.lefts, "left out over a page stored to in the pool"), direct_pages.clear();
    pool_views[0].mirror_at = 5, twin_gen++, frames(1), CHECK(!homes.lefts, "left out while pointers read the pool");
    pool_views[0].mirror_at = 0, twin_gen++, frames(1), CHECK(homes.lefts, "not left out again");
    std::printf("ok\n");
}
"""

BROKEN = {
    "a missing mirror not asked for": ("        mirror_want(static_cast<ID3D12Resource*>(r.pool), r.lo, r.hi);\n", ""),
    "a read just noted taken as back already": ("if (r.lo < hi && lo < r.hi) return true;", "if (false && r.lo < hi) return true;"),
    "the CPU's word written over in a kept part": ("(h->left ? kDiffMerge : 0);   // (a part", "0u;   // (a part"),
    "what the CPU touched never sent back": ("    leave_parts_back(l, parts);\n    std::lock_guard", "    std::lock_guard"),
    "GPU work on the pool not waited for": ("    leave_st.yields++;\n    leave_parts_back(l, parts);", "    leave_st.yields++;"),
    "the CPU's writes not noted": ("p < to; p += 4096) leave_page_wrote(p);", "false; p += 4096) leave_page_wrote(p);"),
    "a page the CPU wrote told by its values": ("if (!in.empty()) home_pages_in(", "if (false) home_pages_in("),
    "a page the CPU wrote not the CPU's": ("leave_pending.push_back({p, end, true});", "leave_pending.push_back({p, end, false});"),
    "a page read, then written, sent back": ("for (const LeaveTouch& r : leave_pending) left |=", "for (const LeaveTouch& r : leave_pending) if (false) left |="),
    "a home given up before the CPU's pages are taken": ("if (leave_wrote_waits()) leave_flush();", ""),
    "pages given back not told": ("    leave_pending.push_back({lo, hi, true});\n", ""),
    "a home on a buffer no pool's kept": ("else gone.push_back(lo);", "else (void)gone;"),
    "a pool made again without what was left out": ("if (h.left && pool_start(lo)) leave_yield(", "if (false) leave_yield("),
    "a pool freed written to": ("if (h.left && pool_start(lo))", "if (h.left)"),
    "a home live as its pool was made again forgotten": ("if (!waits) seen = maps;", "seen = waits ? maps : maps;"),
    "the CPU's words written over": ("m, kDiffMerge | (m ?", "m, 0u | (m ?"),
    "the switch off leaves what was left out": ("all |= !list_switches().back_leave ||", "all |="),
    "the table forgetting not seen": ("all = leave_table.resets() != leave_resets;", "all = false;"),
    "a page stored to in the pool": ("if (marked_in(direct_pages, r.lo, r.hi))", "if (false)"),
    "pointers that read the pool": ("if (!twin_mirrored(*h))", "if (false)"),
    "a home left out dropped as unused": ("if (h.left) set_retire(h, h.used + keep < frame);", "if (false) ;"),
    "the homes to retire not counted": ("retires += retire ? 1 : -1;", "retires += 0;"),
    "a retired home still counted": ("set_retire(h, false), h.left = left;", "h.retire = false, h.left = left;"),
    "nothing ever left out": ("    static std::vector<std::pair<uint64_t, uint64_t>> keep;", "    return false;\n    static std::vector<std::pair<uint64_t, uint64_t>> keep;"),
    "the parts the CPU reads left out too": ("part(k.first, k.second, back)", "part(k.first, k.second, kDiffLeave)"),
}

# (each use of a pool by the GPU, or of guest memory by this back end's CPU, sends back what was left out there first)
WIRING = [
    ("void mirror_syncs() {", "    leave_flush();"),
    ("void live_prepare(const State& s, const Program& p, uint64_t args, uint64_t args_n) {", "    homes_moved();\n    mirror_syncs();"),
    ("void homes_given_back(uint64_t lo, uint64_t hi) {", "if (lo < hi) leave_given_back(lo, hi);"),
    ("void homes_collected(uint32_t before) {", "    leave_collected(before);\n    mirrors_collected(before);"),
    ("void live_prepare(const State& s, const Program& p, uint64_t args, uint64_t args_n) {", "if (args_n) leave_yield(args, args + args_n);"),
    ("bool storage_view(", "if (stored) leave_yield(base, end, true);"),
    ("bool storage_view(", "if (viewed == in) leave_yield(base, end);"),
    ("bool geometry_in_place(", "if (r == pool) leave_yield(addr, addr + bytes);"),
    ("bool ranges_in_place(", "if (b == pool) leave_yield(r[i].addr, r[i].addr + r[i].bytes);"),
    ("void homes_written_now(", "leave_yield(dst, dst + n, true);\n    for (uint64_t lo : over) homes.drop(lo);"),
    ("bool copy_b2b(", "leave_yield(src, src + n), leave_yield(dst, dst + n, true);"),
]


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = ap.parse_args()
    src = DRAW.read_text(encoding="utf-8")
    fails = []
    for head, line in WIRING:
        at = src.find("\n" + head)
        if at < 0 or line not in src[at:src.index("\n}\n", at)]:
            fails.append("%s: no '%s'" % (head.split("(")[0], line.strip()))
    api = (ROOT / "gpu" / "d3d12" / "d3d_api.cpp").read_text(encoding="utf-8")
    if "homes_invalidated(host->gpu_guest(gpu), size)" not in api or "return api_invalidate(gpu, size), 1;" not in api:
        fails.append("d3d_api.cpp: the game's reads are not noted")
    if "if (!inplace_covers(lo, hi)) return 0;\n    homes_given_back(lo, hi);\n    return 1;" not in api:
        fails.append("d3d_api.cpp: the pages the game gives back are not told")
    a = src.index("std::mutex leave_mu;")
    diffs = block(src, "void back_diffs(ID3D12GraphicsCommandList* l, const std::vector<LiveRange>& out, std::vector<uint8_t>& diffed) {")
    rule = src[a:src.index(diffs, a) + len(diffs)]
    code = HARNESS.replace("@ROOT@", ROOT.as_posix())
    for name, text in {
        "LIVE_RANGE": block(src, "struct LiveRange {"), "HEAP": block(src, "struct HomeHeap {"), "HOME": block(src, "struct Home {"),
        "SET": block(src, "struct HomeSet {"), "PART": block(src, "struct DiffPart {"),
        "DIFFABLE": block(src, "bool diffable(uint64_t n, uint64_t pool_off) {"), "RULE": rule,
    }.items():
        code = code.replace("@%s@" % name, text)
    with tempfile.TemporaryDirectory(prefix="d3d12-back-leave-") as temporary:
        folder = Path(temporary)
        found = run(args.cxx, folder, "test", code)
        if found:
            fails.append(found[:3000])
        else:
            def broken(item):
                k, (name, (old, new)) = item
                if code.count(old) != 1:
                    return "the broken variant '%s' finds its text %d times (update the test)" % (name, code.count(old))
                out = run(args.cxx, folder, "broken%d" % k, code.replace(old, new))
                if not out:
                    return "a broken variant passes: " + name
                return None if "FAIL:" in out else "the broken variant '%s' fails otherwise than by a check:\n%s" % (name, out[:1500])
            with ThreadPoolExecutor(4) as pool:
                fails += [f for f in pool.map(broken, enumerate(BROKEN.items())) if f]
    for f in fails:
        print("FAIL: " + f)
    if fails:
        return 1
    print("ok: what is left out of the copies back is found by every reader; the %d broken variants fail" % len(BROKEN))
    return 0


if __name__ == "__main__":
    sys.exit(main())
