// (longshot) The Direct3D 12 back end's view of the game's memory (docs/d3d12.md, section 5): the memory pools the game made, as
// host/nvdrv.c lists them, and which of their pages the CPU wrote when (the soft write watch: what a texture's upload checks).
// A virtual pool's pages (GPU addresses from 1 TB) are checked through where each is mapped now. For M2 the GPU reads what it
// draws with from copies (d3d_draw.cpp's upload ring); the pools opened in place (OpenExistingHeapFromAddress1, which dxprobe
// measured) come with the storage buffers.
#include "d3d_internal.h"
#include "pools_ahead.h"

#include "../vk/page_table_census.h"   // (the page table's windows, as the shaders read it)
#include "../vk/retired_give_back.h"   // (when a retired pool closes: as the Vulkan back end's retired imports go back)

#include <algorithm>
#include <array>
#include <chrono>
#include <cstring>
#include <iterator>
#include <map>
#include <mutex>
#include <shared_mutex>
#include <thread>
#include <unordered_map>

namespace d3d {
namespace {

struct Pool {
    uint64_t lo, hi;
};
std::shared_mutex pools_mu;
std::vector<Pool> pools;           // sorted by lo
// (what host/nvdrv.c's maps generation was when the table was read, 0: never: written under pools_mu, read without it)
std::atomic<uint32_t> pools_gen{0};

/// The table again when host/nvdrv.c's changed (pools_mu not held)
void pools_refresh() {
    const uint32_t g = host->maps_generation();
    if (g && g == pools_gen.load(std::memory_order_acquire)) return;
    {
        std::shared_lock lk(pools_mu);
        if (g && g == pools_gen.load(std::memory_order_relaxed)) return;
    }
    std::vector<std::array<uint64_t, 2>> list(8192);
    int n = host->gpu_pools(reinterpret_cast<uint64_t(*)[2]>(list.data()), (int)list.size());
    while (n >= (int)list.size()) {   // (more than it held: again, larger)
        list.resize(list.size() * 2);
        n = host->gpu_pools(reinterpret_cast<uint64_t(*)[2]>(list.data()), (int)list.size());
    }
    std::vector<Pool> next;
    next.reserve(n > 0 ? (size_t)n : 0);
    for (int i = 0; i < n; i++)
        if (list[i][1]) next.push_back({list[i][0], list[i][0] + list[i][1]});
    std::sort(next.begin(), next.end(), [](const Pool& a, const Pool& b) { return a.lo < b.lo; });
    std::unique_lock lk(pools_mu);
    pools.swap(next);
    pools_gen.store(g, std::memory_order_release);
}

const Pool* pool_of(uint64_t gpu) {   // (pools_mu held)
    auto it = std::upper_bound(pools.begin(), pools.end(), gpu, [](uint64_t a, const Pool& p) { return a < p.lo; });
    if (it == pools.begin()) return nullptr;
    --it;
    return gpu >= it->lo && gpu < it->hi ? &*it : nullptr;
}

// The uniform buffer updates the GPU's timeline has not written to memory yet (NOP_UPDATE_UB: the retire thread writes them once
// the GPU passed the work before them, d3d_replay.cpp). The draws' copies read memory with them on top, in the stream's order:
// the game updates a uniform buffer between the draws that read it (UpdateUniformBuffer is a copy in the command buffer)
struct Overlay {
    uint64_t value, dst;
    std::vector<uint8_t> data;   // (a copy: the record it came from goes once its value is replayed)
};
// (replay_mu, as everything that reads or updates them: no lock of their own. The draws read their constant words through
// ub_read 4 bytes at a time, and its lock took about a tenth of the replay thread's time at the save)
std::vector<Overlay> overlays;      // (replay_mu) in the replay's order
uint64_t ub_lo = ~0ull, ub_hi = 0;  // (replay_mu) what the live ones cover
uint64_t pruned_at = 0;             // (replay_mu) the replayed value they were last pruned at

/// Those in memory now gone
void prune() {
    const uint64_t done = replayed_now();
    if (done == pruned_at) return;
    pruned_at = done;
    overlays.erase(std::remove_if(overlays.begin(), overlays.end(), [&](const Overlay& o) { return o.value <= done; }),
                   overlays.end());
    ub_lo = ~0ull, ub_hi = 0;
    for (const Overlay& o : overlays) ub_lo = std::min(ub_lo, o.dst), ub_hi = std::max(ub_hi, o.dst + o.data.size());
}

// The CPU's writes to guest memory, page by page (gpu/vk/vk_memory.cpp memory_collect_written, without its submit-time captures):
// each page the collection finds written is stamped with that collection's generation, and each 2 MB region with the newest of
// its pages', which lets a check skip a large texture's clean regions without looking at their pages. 0: never written. All of it
// under replay_mu: submits collect, draws check
constexpr uint64_t kPageShift = 12, kChunkPages = 1u << 16, kRegionPages = 512, kPages = 1ull << 27;   // (512 GB of guest space)
std::vector<std::unique_ptr<uint32_t[]>> gen_chunks;   // (kPages / kChunkPages, each made when a page in it is first stamped)
std::vector<uint32_t> region_gen;
std::vector<uint32_t> collected_pages;   // (sorted unique pages stamped with collected_gen; fast path for single-collect queries)
uint32_t collected_gen = 0;
uint32_t gen_now = 1;
bool watch_absent = false;   // (the host has no write watch: what the CPU writes after a texture's first upload is not seen)

void stamp_page(uint64_t p, uint32_t g) {
    if (p >= kPages) return;
    if (gen_chunks.empty()) gen_chunks.resize(kPages / kChunkPages), region_gen.assign(kPages / kRegionPages, 0);
    auto& c = gen_chunks[p / kChunkPages];
    if (!c) {
        c.reset(new uint32_t[kChunkPages]);
        std::fill(c.get(), c.get() + kChunkPages, 0u);
    }
    c[p % kChunkPages] = g;
    region_gen[p / kRegionPages] = g;
}

}  // namespace

void memory_collect_written() {
    const auto t0 = std::chrono::steady_clock::now();
    uint32_t* pages = nullptr;
    const int64_t n = host->collect_written(&pages);
    const auto t1 = std::chrono::steady_clock::now();
    auto t2 = t1;
    if (n < 0 && !watch_absent) {
        watch_absent = true;
        logf("d3d12: the host has no write watch: textures are uploaded once, and what the CPU writes into them later is not seen");
    }
    if (n > 0) {
        const uint32_t g = ++gen_now;
        collected_pages.clear();
        collected_pages.reserve((size_t)n);
        for (int64_t i = 0; i < n; i++) {
            const uint32_t p = pages[i];
            stamp_page(p, g);
            if (p < kPages) collected_pages.push_back(p);
        }
        std::sort(collected_pages.begin(), collected_pages.end());
        collected_pages.erase(std::unique(collected_pages.begin(), collected_pages.end()), collected_pages.end());
        collected_gen = g;
        t2 = std::chrono::steady_clock::now();
        homes_collected(g - 1);   // (the VRAM mirrors take what was written)
    }
    if (pages) host->free_pages(pages);
    static double ms, walk_ms, copy_ms;   // (copy_ms: the mirrors' part, homes_collected)
    static int64_t calls, found;
    const auto t3 = std::chrono::steady_clock::now();
    const int64_t took = std::chrono::duration_cast<std::chrono::nanoseconds>(t3 - t0).count();
    ms += (double)took / 1e6;
    walk_ms += std::chrono::duration<double, std::milli>(t1 - t0).count();
    if (n > 0) copy_ms += std::chrono::duration<double, std::milli>(t3 - t2).count();
    work_add(kWorkCollect, took, std::max<int64_t>(n, 0) << kPageShift);   // (the frame trace's collect_ms)
    found += std::max<int64_t>(n, 0);
    if (++calls % 600 == 0) {   // (what the collection costs a submit)
        logf("d3d12: the CPU's writes collected: %.3f ms a submit (the host's walk of its marks %.3f, the VRAM mirrors' copies %.3f), "
             "%.1f pages",
             ms / 600, walk_ms / 600, copy_ms / 600, found / 600.0);
        ms = walk_ms = copy_ms = 0, found = 0;
    }
}

uint32_t memory_generation() { return gen_now; }

bool memory_written_since(uint64_t guest, uint64_t size, uint32_t gen) {
    if (!size || gen_chunks.empty()) return false;
    const uint64_t p0 = guest >> kPageShift, p1 = std::min((guest + size - 1) >> kPageShift, kPages - 1);
    for (uint64_t r = p0 / kRegionPages; r <= p1 / kRegionPages && r < region_gen.size(); r++) {
        if (region_gen[r] <= gen) continue;
        const uint64_t a = std::max(p0, r * kRegionPages), b = std::min(p1, r * kRegionPages + kRegionPages - 1);
        const auto& c = gen_chunks[a / kChunkPages];   // (a region is within one chunk)
        if (!c) continue;
        for (uint64_t p = a; p <= b; p++)
            if (c[p % kChunkPages] > gen) return true;
    }
    return false;
}

void memory_written_runs(uint64_t guest, uint64_t size, uint32_t gen, std::vector<std::pair<uint64_t, uint64_t>>* runs) {
    if (!size || gen_chunks.empty()) return;
    const uint64_t end = guest + size, p0 = guest >> kPageShift, p1 = std::min((end - 1) >> kPageShift, kPages - 1);
    if (p0 > p1) return;
    if (gen + 1 == gen_now && collected_gen == gen_now) {
        auto it = std::lower_bound(collected_pages.begin(), collected_pages.end(), (uint32_t)p0);
        while (it != collected_pages.end() && *it <= p1) {
            const uint64_t from = *it;
            uint64_t last = from;
            while (++it != collected_pages.end() && *it <= p1 && *it == last + 1) last = *it;
            runs->push_back({std::max(from << kPageShift, guest), std::min((last + 1) << kPageShift, end)});
        }
        return;
    }
    bool open = false;
    uint64_t from = 0;
    const auto close = [&](uint64_t p) {   // (a run that ends before page p)
        if (open) runs->push_back({std::max(from, guest), std::min(p << kPageShift, end)}), open = false;
    };
    for (uint64_t r = p0 / kRegionPages; r <= p1 / kRegionPages && r < region_gen.size(); r++) {
        const uint64_t a = std::max(p0, r * kRegionPages), b = std::min(p1, r * kRegionPages + kRegionPages - 1);
        const auto& c = gen_chunks[a / kChunkPages];   // (a region is within one chunk)
        if (region_gen[r] <= gen || !c) {
            close(a);
            continue;
        }
        for (uint64_t p = a; p <= b; p++) {
            if (c[p % kChunkPages] <= gen) close(p);
            else if (!open) from = p << kPageShift, open = true;
        }
    }
    close(p1 + 1);
}

bool memory_watched() { return !watch_absent; }

// (GPU addresses from 1 TB are NVN's virtual pools': host/nvn_native.c VBASE, each 64 KiB page mapped to guest memory of its own,
// and mapped again as the game moves sparse textures and its transient render targets)
constexpr uint64_t kVirtualBase = 1ull << 40, kVirtualPage = 0x10000;

bool storage_written_since(uint64_t gpu, uint64_t size, uint32_t gen) {
    if (gpu < kVirtualBase) return memory_written_since(gpu, size, gen);
    for (uint64_t at = gpu; at < gpu + size;) {
        const uint64_t next = std::min((at & ~(kVirtualPage - 1)) + kVirtualPage, gpu + size);
        if (const uint64_t g = host->gpu_guest(at); g && memory_written_since(g, next - at, gen)) return true;
        at = next;
    }
    return false;
}

uint64_t storage_mapping(uint64_t gpu, uint64_t size) {
    if (gpu < kVirtualBase || !size) return 0;
    uint64_t h = 0xcbf29ce484222325ull;
    for (uint64_t at = gpu & ~(kVirtualPage - 1); at < gpu + size; at += kVirtualPage) h = (h ^ host->gpu_guest(at)) * 0x100000001b3ull;
    return h;
}

uint32_t vmap_generation() { return host->vmap_generation ? host->vmap_generation() : 0; }

uint64_t pool_start(uint64_t gpu) {
    pools_refresh();
    std::shared_lock lk(pools_mu);
    const Pool* p = pool_of(gpu);
    return p ? p->lo : 0;
}

uint64_t pool_end(uint64_t gpu) {
    pools_refresh();
    std::shared_lock lk(pools_mu);
    const Pool* p = pool_of(gpu);
    return p ? p->hi : 0;
}

void ub_read(uint64_t gpu, void* out, size_t n) {
    if (!host->gpu_read(gpu, out, n)) {
        std::memset(out, 0, n);
        static int logged;
        if (logged++ < 16)
            logf("d3d12: a read of %zu bytes at %#llx for the GPU is not all mapped: zeros", n, (unsigned long long)gpu);
    }
    if (overlays.empty() || gpu >= ub_hi || gpu + n <= ub_lo) return;
    prune();
    for (const Overlay& o : overlays) {
        const uint64_t lo = std::max(gpu, o.dst), hi = std::min<uint64_t>(gpu + n, o.dst + o.data.size());
        if (lo < hi) std::memcpy(static_cast<uint8_t*>(out) + (lo - gpu), o.data.data() + (lo - o.dst), hi - lo);
    }
}

// ---------------------------------------------------------------- the pools opened in place

// (docs/d3d12.md section 5; gpu/vk/vk_memory.cpp import_pool) A game pool's pages opened as a heap (ID3D12Device13::
// OpenExistingHeapFromAddress1) with one buffer placed over them: the GPU reads and writes guest memory itself, so what a shader
// stores reaches later passes, indirect arguments and the CPU, and nothing is copied for it. From the pool's start rounded down to
// 64 KB (a buffer placed in an opened range needs that start) to its end rounded up; the pages there the game never touched are
// only reserved, and are committed first (a range that reaches reserved pages does not open). Pools are opened whole (the game's
// are a few hundred MB together; dxprobe: 7-27 ms for 256 MB) and closed once the game freed them. A pool gone from the game's
// table, or made again at the same start with a larger size (which opens again), is retired: command lists may still use it.
// It closes 30 s later (2 s while the system memory DXGI counts is past 85 % of its budget, until 75 %), once the GPU passed the
// list open when it was retired, as the Vulkan back end gives back its retired imports on Windows AMD and Intel
// (gpu/vk/retired_give_back.h): its page table entries go, and once the GPU passed the list open then, its buffer and heap, and
// its page views are given back (pools_present). A pool made again at its start, no larger, before then takes it back. Kept for
// the session, as before, they were 33,644 in a 21-minute session: the 8,192 page views were all taken, and each opening, the
// loads and the system memory DXGI counts grew with them
namespace {

struct Opened {
    uint64_t lo = 0, hi = 0;      // guest addresses, 64 KB aligned
    uint64_t pool_lo = 0;         // (the start of the game's pool it was opened or taken back for)
    std::shared_ptr<struct Block> block;   // (the heap its buffer is in, shared with the pools beside it; null: heap, its own)
    Ref<ID3D12Heap> heap;
    Ref<ID3D12Resource> buf;
    std::vector<int64_t> views;   // (its page views, one per 512 MB of it, made at its first map: pages_map; -1: none)
    int64_t retired_ms = -1;      // (when the game freed its pool, on work_clock; -1: in use)
    uint64_t retired_at = 0;      // (the open list's timeline value then)
    uint64_t closed_at = 0;       // (not 0: its entries went while this value's list was open; released once the GPU passed it)
};
std::shared_mutex opened_mu;                       // (inplace_covers asks on the game's threads)
std::map<uint64_t, Opened*> opened;                // (opened_mu) by the pool's start: the newest
std::vector<std::unique_ptr<Opened>> opened_all;   // (opened_mu) every one not closed, the retired ones too
std::atomic<uint64_t> opened_gen{1};               // (bumped with each change of opened: inplace_buffer's last pool)
std::map<uint64_t, uint64_t> open_refused;         // (replay_mu) pool start -> its end, when it did not open
std::vector<Opened*> retired;                      // (replay_mu) those retired, the oldest first, until they close
std::vector<uint64_t> unsettled;                   // (replay_mu) the starts of those the game freed since pools_open_all looked
uint64_t closing_bytes = 0;                        // (replay_mu) those whose entries went, until the GPU passes them
int64_t closed_n = 0, taken_back = 0;              // (replay_mu) since the start
uint64_t closed_bytes = 0;
Ref<ID3D12Device13> dev13;                          // (dev13_have made it: any thread)
constexpr uint64_t kOpenAlign = 64 * 1024;
uint64_t opening_lo = 0, opening_hi = 0;   // (opened_mu) the pool open_pool opens now, from before its commit to its entry in opened

/// (opened_mu) How many of opened_all cover each 64 KB of guest memory (theirs start and end on 64 KB: kOpenAlign), a GB's
/// counts made as a pool first reaches it. inplace_covers, asked on the game's threads at each of the game's frees, reads those
/// of the pages freed, however many are opened: it walked opened_all, which keeps the retired pools until they close
struct Cover {
    std::vector<std::unique_ptr<int32_t[]>> gb;   // (by guest address >> 30: its 16,384 counts, or none yet)
    void add(uint64_t lo, uint64_t hi, int32_t by) {
        for (uint64_t c = lo >> 16; c < hi >> 16; c++) {
            const uint64_t g = c >> 14;
            if (g >= gb.size()) gb.resize(g + 1);
            if (!gb[g]) gb[g] = std::make_unique<int32_t[]>(1u << 14);
            gb[g][c & 0x3FFF] += by;
        }
    }
    /// Whether one covers part of [lo, hi) (hi > lo)
    bool any(uint64_t lo, uint64_t hi) const {
        for (uint64_t c = lo >> 16, e = ((hi - 1) >> 16) + 1; c < e; c++) {
            const uint64_t g = c >> 14;
            if (g >= gb.size()) return false;
            if (!gb[g])
                c |= 0x3FFF;   // (none in this GB: the next)
            else if (gb[g][c & 0x3FFF])
                return true;
        }
        return false;
    }
};
Cover& cover = *new Cover;   // (never freed: as the program ends, the blocks still held go after it and count themselves out)

/// A heap over whole 2 MB blocks of guest memory, for the small pools in them: each has its own buffer, placed in it. Opening a
/// heap is what costs (0.12 ms on an idle PC, up to 3 ms as an area loads, whatever its size up to a few MB), a buffer 0.01 ms,
/// and the game's small pools lie side by side: 10,540 of them in a walk of Kokiri Forest need 588 such heaps. Counted in cover
/// from before its pages commit until its heap is released, so the pages of it the game frees are zeroed, not decommitted. It
/// closes with the last pool in it
struct Block {
    uint64_t lo = 0, hi = 0;
    Ref<ID3D12Heap> heap;
    Block(uint64_t a, uint64_t b) : lo(a), hi(b) {
        std::unique_lock lk(opened_mu);
        cover.add(lo, hi, 1);
    }
    ~Block() {   // (opened_mu not held)
        heap.reset();
        std::unique_lock lk(opened_mu);
        cover.add(lo, hi, -1);
    }
};
constexpr uint64_t kBlock = 2ull << 20;
std::mutex blocks_mu;                             // (before opened_mu; held while a block opens: the next pool in it wants it)
std::map<uint64_t, std::weak_ptr<Block>> blocks;  // (blocks_mu) by start: the newest there
std::atomic<int64_t> blocks_made{0}, blocks_shared{0};   // (since the start: opened, and the pools placed in one opened before)
/// (blocks_mu) The game's heap, opened once before the game had it (heap_open_whole), for the run: every pool in it is a buffer
/// placed there and nothing over it opens again. Never freed with the DLL: its heaps would go after the device
std::vector<std::shared_ptr<Block>>& whole = *new std::vector<std::shared_ptr<Block>>;
std::atomic<int64_t> whole_placed{0};
/// (blocks_mu) The memory that was to be opened before the game had it and was not, [first, second): the game writes it from then on, so
/// nothing opens there any more (block_of, open_heap), and its pools' buffers are copies. Told of again, once the game gave it
/// back, it may open: what is in whole is looked for first
std::vector<std::pair<uint64_t, uint64_t>>& whole_refused = *new std::vector<std::pair<uint64_t, uint64_t>>;
/// (blocks_mu) Whether part of [lo, hi) is
bool refused_over(uint64_t lo, uint64_t hi) {
    for (const auto& [a, b] : whole_refused)
        if (a < hi && lo < b) return true;
    return false;
}
/// (blocks_mu not held) [lo, hi) is: one range with those it touches, as the game maps thousands of pieces, each right below the last
void refused_add(uint64_t lo, uint64_t hi) {
    std::lock_guard lk(blocks_mu);
    for (size_t i = whole_refused.size(); i-- > 0;)
        if (const auto [a, b] = whole_refused[i]; a <= hi && lo <= b) {
            lo = std::min(lo, a), hi = std::max(hi, b);
            whole_refused.erase(whole_refused.begin() + (std::ptrdiff_t)i);
        }
    whole_refused.push_back({lo, hi});
}
std::mutex whole_mu;       // (before blocks_mu) one part opened at a time, to its end
bool whole_over = false;   // (whole_mu) this back end did not start: the memory the game takes from there on is not opened

/// The pools a thread opened before the replay came to them (pools_ahead_main, at the file's end). Each is counted in cover from
/// before its pages commit until the replay has it, or until its heap is released
pools_ahead::Ahead<Opened> ahead;
std::atomic<int64_t> ahead_n{0}, ahead_taken{0}, ahead_dropped{0};   // since the start: opened so, the replay's since, the game's freed first

/// o retired (replay_mu): the game freed its pool, or made it again larger. unsettle: pools_open_all looks at its start again
void retire(Opened* o, bool unsettle) {
    o->retired_ms = work_clock() / 1000000, o->retired_at = dev.signaled + 1;
    retired.push_back(o);
    if (unsettle) unsettled.push_back(o->pool_lo);
}

/// o the newest opening at pool start lo (replay_mu, opened_mu held): the one there before, smaller, retired (its pages are o's)
void opened_set(uint64_t lo, Opened* o) {
    Opened*& at = opened[lo];
    if (at && at != o) retire(at, false);
    at = o;
    opened_gen.fetch_add(1, std::memory_order_release);
}

/// The pages of [p, p + n) that are only reserved, committed (false: part of it is not in the guest window's reserve)
bool commit_reserved(uint8_t* p, uint64_t n) {
    for (uint8_t* q = p; q < p + n;) {
        MEMORY_BASIC_INFORMATION mi{};
        if (VirtualQuery(q, &mi, sizeof mi) != sizeof mi || mi.State == MEM_FREE) return false;
        uint8_t* end = std::min(static_cast<uint8_t*>(mi.BaseAddress) + mi.RegionSize, p + n);
        if (mi.State == MEM_RESERVE && !VirtualAlloc(q, (SIZE_T)(end - q), MEM_COMMIT, PAGE_READWRITE)) return false;
        q = end;
    }
    return true;
}

/// The bytes of [p, p + n) that are not committed (first: where the first such page is, and its state). A heap opened over a page
/// that is not committed leaves the GPU a hole there: a page fault where a shader reads it (the debug layer's error 1112)
uint64_t not_committed(uint8_t* p, uint64_t n, uint8_t** first, DWORD* state) {
    uint64_t bytes = 0;
    for (uint8_t* q = p; q < p + n;) {
        MEMORY_BASIC_INFORMATION mi{};
        if (VirtualQuery(q, &mi, sizeof mi) != sizeof mi) {
            if (!bytes) *first = q, *state = 0;
            return bytes + (uint64_t)(p + n - q);
        }
        uint8_t* end = std::min(static_cast<uint8_t*>(mi.BaseAddress) + mi.RegionSize, p + n);
        if (mi.State != MEM_COMMIT) {
            if (!bytes) *first = q, *state = mi.State;
            bytes += (uint64_t)(end - q);
        }
        q = end;
    }
    return bytes;
}

/// The pool [lo, hi), opened as o, in guest memory's page table (d3d_draw.cpp page_table): each 4 KB page of it in the table's
/// windows points into a raw view of o's buffer, one view per 512 MB of it (a raw view's reach: 2^27 words), made at its first
/// map and kept until it closes. A pool opened again larger takes its pages over; the old one's views stay as good, over the
/// same memory, until it closes
void pages_map(Opened& o, uint64_t lo, uint64_t hi) {
    uint64_t* t = page_table();
    if (!t) return;
    constexpr uint64_t kReach = 1ull << 29;
    if (const size_t n = (size_t)((o.hi - o.lo + kReach - 1) / kReach); o.views.size() < n) o.views.resize(n, -1);
    const uint64_t m0 = std::max<uint64_t>(lo & ~0xFFFull, o.lo), m1 = std::min<uint64_t>((hi + 0xFFF) & ~0xFFFull, o.hi);
    for (uint64_t c = o.lo; c < o.hi; c += kReach) {
        const uint64_t n = std::min(o.hi - c, kReach), c0 = std::max(c, m0), c1 = std::min(c + n, m1);
        if (c0 >= c1 || lsvk::page_table_outside(c0, c1) == c1 - c0) continue;
        int64_t& h = o.views[(c - o.lo) / kReach];
        if (h < 0) h = page_view(o.buf.get(), c - o.lo, n);
        if (h < 0) {
            static bool told;
            if (!told) told = true, logf("d3d12: the page table has no view left for pool %#llx: pointers into it read 0", (unsigned long long)lo);
            return;
        }
        for (const lsvk::PageWindow& w : lsvk::kPageWindows) {
            const uint64_t a0 = std::max(c0, w.base), a1 = std::min(c1, w.base + w.bytes);
            if (a0 >= a1) continue;
            const uint64_t first = w.first + ((a0 - w.base) >> 12), count = (a1 - a0 + 0xFFF) >> 12;
            uint64_t* const shadow = page_table_shadow();   // (its twin's, made from these)
            for (uint64_t i = 0; i < count; i++) {
                const uint64_t e = (uint64_t)h << 32 | (a0 - c + (i << 12));
                t[first + i] = e;
                if (shadow) shadow[first + i] = e;
            }
            mirror_pages_range(a0, a1);
        }
    }
}

/// The page table's entries over o that point into its views gone, and its twin's: those of a pool
/// opened since over the same pages stay. Found in the table's copy the CPU wrote (the table itself is write-combined)
void pages_unmap(const Opened& o) {
    uint64_t* const t = page_table();
    uint64_t* const shadow = page_table_shadow();
    if (!t || !shadow) return;
    for (const lsvk::PageWindow& w : lsvk::kPageWindows) {
        const uint64_t a0 = std::max(o.lo, w.base), a1 = std::min(o.hi, w.base + w.bytes);
        if (a0 >= a1) continue;
        const uint64_t first = w.first + ((a0 - w.base) >> 12), count = (a1 - a0) >> 12;
        uint64_t from = count, to = 0;
        for (uint64_t i = 0; i < count; i++) {
            const uint64_t e = shadow[first + i];
            if (!e || std::find(o.views.begin(), o.views.end(), (int64_t)(e >> 32)) == o.views.end()) continue;
            t[first + i] = 0, shadow[first + i] = 0;
            from = std::min(from, i), to = i + 1;
        }
        if (from < to) mirror_pages_range(a0 + (from << 12), a0 + (to << 12));
    }
}

/// The device's ID3D12Device13, asked for once (any thread); false: the runtime has none
bool dev13_have() {
    static std::once_flag once;
    std::call_once(once, [] {
        if (FAILED(dev.dev->QueryInterface(IID_PPV_ARGS(dev13.put()))))
            logf("d3d12: no ID3D12Device13 in this runtime: guest memory is not opened in place, storage buffers are copies");
    });
    return (bool)dev13;
}

/// A heap over the guest pages [lo, hi), 64 KB aligned (any thread; the range covered since before: inplace_covers). null, or why
/// it did not open, with *hr
const char* open_pages(uint64_t lo, uint64_t hi, Ref<ID3D12Heap>& heap, HRESULT* hr) {
    if (!host->guest_base() || hi > host->guest_size()) return "it is not in the guest window";
    uint8_t* p = host->guest_base() + lo;   // (below 1 TB a pool's GPU address is its guest address)
    for (int attempt = 0;; attempt++) {
        if (!commit_reserved(p, hi - lo)) return "its pages did not commit";
        if (FAILED(*hr = dev13->OpenExistingHeapFromAddress1(p, (SIZE_T)(hi - lo), IID_PPV_ARGS(heap.put()))))
            return "OpenExistingHeapFromAddress1 refused it";
        // (a free the host checked before the range was covered may decommit a page after commit_reserved: the heap is opened
        // again over it, committed again)
        uint8_t* first = nullptr;
        DWORD state = 0;
        const uint64_t bytes = not_committed(p, hi - lo, &first, &state);
        if (!bytes) return nullptr;
        static std::atomic<int> holes_told{0};
        if (holes_told++ < 20)
            logf("d3d12: pool %#llx-%#llx: %llu bytes from %#llx were decommitted as it opened (state %#lx): opened again",
                 (unsigned long long)lo, (unsigned long long)hi, (unsigned long long)bytes,
                 (unsigned long long)(lo + (uint64_t)(first - p)), (unsigned long)state);
        heap.reset();
        if (attempt >= 3) return "its pages were decommitted each time it opened";
    }
}

/// The block that holds [lo, hi), opened when none does (any thread; opened_mu not held): the game's whole heap, where it was
/// opened (heap_open_whole). null: the range is a block's size or more, or the block did not open (part of it is not the game's,
/// say): the pool has a heap of its own
std::shared_ptr<Block> block_of(uint64_t lo, uint64_t hi) {
    {
        std::lock_guard lk(blocks_mu);
        for (const std::shared_ptr<Block>& b : whole)
            if (b->lo <= lo && hi <= b->hi) {
                whole_placed++;
                return b;
            }
    }
    if (hi - lo >= kBlock) return nullptr;
    const uint64_t blo = lo & ~(kBlock - 1), bhi = (hi + kBlock - 1) & ~(kBlock - 1);   // (one or two blocks' range)
    std::lock_guard lk(blocks_mu);
    if (refused_over(blo, bhi)) return nullptr;   // (its pages beside the pool are the game's already)
    for (const uint64_t at : {blo, blo - kBlock}) {   // (the one before may reach over this one)
        const auto it = blocks.find(at);
        if (it == blocks.end()) continue;
        if (std::shared_ptr<Block> b = it->second.lock(); b && b->hi >= bhi) {
            blocks_shared++;
            return b;
        }
    }
    auto b = std::make_shared<Block>(blo, bhi);
    HRESULT hr = S_OK;
    if (open_pages(blo, bhi, b->heap, &hr)) return nullptr;
    name_object(b->heap.get(), "guest pages %#llx-%#llx, opened in place", (unsigned long long)blo, (unsigned long long)bhi);
    blocks_made++;
    blocks[blo] = b;
    return b;
}

/// o's heap, a block's or its own, and its buffer over its pages [o.lo, o.hi) (any thread; the range covered since before). null,
/// or why it did not open, with *hr. What opened stays in o: the caller releases it while the range is still covered
const char* open_heap(Opened& o, HRESULT* hr) {
    if (!(o.block = block_of(o.lo, o.hi))) {
        {
            std::lock_guard lk(blocks_mu);
            if (refused_over(o.lo, o.hi)) return "the game had its memory before it could be opened";
        }
        if (const char* why = open_pages(o.lo, o.hi, o.heap, hr)) return why;
    }
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = o.hi - o.lo;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    rd.Flags = D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    ID3D12Heap* const in = o.block ? o.block->heap.get() : o.heap.get();
    if (FAILED(*hr = dev.dev->CreatePlacedResource(in, o.block ? o.lo - o.block->lo : 0, &rd, D3D12_RESOURCE_STATE_COMMON,
                                                   nullptr, IID_PPV_ARGS(o.buf.put()))))
        return "no buffer could be placed in it";
    return nullptr;
}

/// One opened ahead that the replay did not take, released (opened_mu not held; the GPU never had it): its buffer, its heap, and
/// only then its pages left out of the counts, as pools_close does it
void ahead_release(std::unique_ptr<Opened> o) {
    o->buf.reset(), o->heap.reset(), o->block.reset();
    std::unique_lock lk(opened_mu);
    cover.add(o->lo, o->hi, -1);
}

/// The pool [lo, hi) opened (replay_mu held; null: it did not, and why is logged)
Opened* open_pool(uint64_t lo, uint64_t hi) {
    if (!dev13_have()) return nullptr;
    // (made again at the start of a pool the game freed, no larger, before that one closed: that one is taken back, its entries
    // made again where they went)
    const uint64_t end = (hi + kOpenAlign - 1) & ~(kOpenAlign - 1);
    for (size_t i = retired.size(); i-- > 0;) {
        Opened* const back = retired[i];
        if (back->pool_lo != lo || back->hi < end) continue;
        retired.erase(retired.begin() + (std::ptrdiff_t)i);
        if (back->closed_at) closing_bytes -= back->hi - back->lo;
        back->retired_ms = -1, back->retired_at = 0, back->closed_at = 0;
        taken_back++;
        pages_map(*back, lo, hi);
        std::unique_lock lk(opened_mu);
        opened_set(lo, back);
        return back;
    }
    const auto t0 = std::chrono::steady_clock::now();
    const uint64_t olo = lo & ~(kOpenAlign - 1), ohi = end;
    // (opened ahead already, or being so: waited for. From here to the end the thread leaves this pool alone)
    struct Taking {
        ~Taking() { ahead.taken(); }
    } taking;
    std::unique_ptr<Opened> small, o = ahead.take(lo, ohi, &small);
    if (small) ahead_dropped++, ahead_release(std::move(small));
    const bool was_ahead = o != nullptr;
    // (covered from here, before its pages are committed: the host zeroes the pages of it the game frees from now on rather than
    // decommitting them, inplace_covers. The game frees pages beside its pools as they are made, the 64 KB rounding's among them;
    // one decommitted after commit_reserved and before the heap took it was a hole in the heap, and a page fault in a draw later)
    struct Opening {
        Opening(uint64_t a, uint64_t b) {
            std::unique_lock lk(opened_mu);
            opening_lo = a, opening_hi = b;
        }
        ~Opening() {
            std::unique_lock lk(opened_mu);
            opening_lo = 0, opening_hi = 0;
        }
    } opening(olo, ohi);
    const char* why = nullptr;
    HRESULT hr = S_OK;
    // (own after the opening: its heap, if one opens, goes first on every way out, while the opening still covers its pages. A
    // heap opened in place holds them, and the host's MEM_DECOMMIT of those the game frees is refused under it)
    std::unique_ptr<Opened> own = std::move(o);
    if (!own) {
        own = std::make_unique<Opened>();
        own->lo = olo, own->hi = ohi;
        why = open_heap(*own, &hr);
    }
    // (RenderDoc in the process: the buffer stays mapped. Its capture takes what the CPU writes into mapped memory at each submit,
    // and a heap opened in place is not mapped otherwise: a capture at the save took none of the game's writes into its pools,
    // mapped 79. Its replay still draws some targets otherwise than the game did: docs/d3d12-tools.md section 6.2)
    if (!why && diag_maps_pools()) {
        void* mapped = nullptr;
        const D3D12_RANGE none{0, 0};
        static bool map_told;
        if (FAILED(hr = own->buf->Map(0, &none, &mapped)) && !map_told)
            map_told = true, logf("d3d12: pool %#llx could not be mapped (%#lx): a RenderDoc capture misses the game's writes into it",
                                  (unsigned long long)lo, (unsigned long)hr);
    }
    const auto took = std::chrono::steady_clock::now() - t0;
    const double ms = std::chrono::duration<double, std::milli>(took).count();
    work_add(kWorkPoolOpen, std::chrono::duration_cast<std::chrono::nanoseconds>(took).count(), (int64_t)(own->hi - own->lo));
    static int told;
    if (why) {
        open_refused[lo] = hi;
        if (told++ < 32)
            logf("d3d12: pool %#llx (%.1f MB) is not opened in place: %s (%#lx); its storage buffers are copies",
                 (unsigned long long)lo, (double)(hi - lo) / 1048576.0, why, (unsigned long)hr);
        return nullptr;
    }
    if (was_ahead) ahead_taken++;
    else if (told++ < 32)
        logf("d3d12: pool %#llx (%.1f MB) opened in place in %.1f ms", (unsigned long long)lo, (double)(hi - lo) / 1048576.0, ms);
    if (own->heap)
        name_object(own->heap.get(), "guest pool %#llx-%#llx, opened in place", (unsigned long long)own->lo, (unsigned long long)own->hi);
    name_object(own->buf.get(), "guest pool %#llx-%#llx", (unsigned long long)own->lo, (unsigned long long)own->hi);
    own->pool_lo = lo;
    pages_map(*own, lo, hi);
    std::unique_lock lk(opened_mu);
    Opened* raw = own.get();
    cover.add(raw->lo, raw->hi, 1);
    if (was_ahead) cover.add(raw->lo, raw->hi, -1);   // (counted since before it opened)
    opened_all.push_back(std::move(own));
    opened_set(lo, raw);
    return raw;
}

}  // namespace

ID3D12Resource* inplace_buffer(uint64_t gpu, uint64_t* offset, uint64_t* avail) {
    static const bool off = env_on("RX_D3D12_NO_INPLACE");
    if (off || gpu >= kVirtualBase || dev.lost) return nullptr;
    // (the thread's last pools, while the host's maps and the opened pools stay as they were: a view in one of them takes no
    // lock. Three shared locks a view were 3 % of the replay thread's time in Zora's River. One pool kept was not enough: a draw's views go from pool to pool, and in Castle Town's market the locks of
    // those that missed it were 2-3.7 % of the replay threads' time on the CPU. Past the last eight, every pool the thread
    // looked up since, by its start: there the locks and the walk of `opened` for a ninth were still 4 % of the replay's)
    struct Last {
        uint64_t lo = 0, hi = 0;
        Opened* o = nullptr;
    };
    struct Kept {
        uint32_t maps = 0;
        uint64_t opened = 0;
        Last pools[8];
        unsigned next = 0;   // (the one the next miss takes)
        std::vector<Last> all;   // (sorted by lo, disjoint: pools of one state of the maps)
    };
    thread_local Kept kept;
    const uint32_t maps = host->maps_generation();
    const auto after = [&] {   // (the first of kept.all that starts past gpu)
        return std::upper_bound(kept.all.begin(), kept.all.end(), gpu, [](uint64_t g, const Last& l) { return g < l.lo; });
    };
    if (maps && maps == kept.maps && opened_gen.load(std::memory_order_acquire) == kept.opened) {
        const auto given = [&](const Last& last) {
            *offset = gpu - last.o->lo;
            *avail = last.o->hi - gpu;
            return last.o->buf.get();
        };
        for (const Last& last : kept.pools)
            if (last.o && gpu >= last.lo && gpu < last.hi) return given(last);
        if (const auto it = after(); it != kept.all.begin() && gpu < it[-1].hi) return given(kept.pools[kept.next++ % 8] = it[-1]);
    }
    const uint64_t opened_then = opened_gen.load(std::memory_order_acquire);
    pools_refresh();
    uint64_t lo, hi;
    {
        std::shared_lock lk(pools_mu);
        const Pool* p = pool_of(gpu);
        if (!p) return nullptr;
        lo = p->lo, hi = p->hi;
    }
    Opened* o = nullptr;
    {
        std::shared_lock lk(opened_mu);
        if (const auto it = opened.find(lo); it != opened.end() && it->second->hi >= hi) o = it->second;
    }
    if (!o) {
        if (const auto it = open_refused.find(lo); it != open_refused.end() && it->second == hi) return nullptr;
        if (!(o = open_pool(lo, hi))) return nullptr;
    }
    if (kept.maps != maps || kept.opened != opened_then) {   // (the maps or the opened pools changed: none of the kept ones holds)
        kept.all.clear();   // (its room kept)
        std::fill(std::begin(kept.pools), std::end(kept.pools), Last{});
        kept.maps = maps, kept.opened = opened_then;
    }
    if (const auto it = after(); it == kept.all.begin() || it[-1].lo != lo) kept.all.insert(it, {lo, hi, o});
    kept.pools[kept.next++ % 8] = {lo, hi, o};   // (a pool opened just now moved opened_gen past opened_then: the next view looks again)
    *offset = gpu - o->lo;
    *avail = o->hi - gpu;
    return o->buf.get();
}

bool inplace_current(ID3D12Resource* buf, uint64_t lo, uint64_t hi) {
    pools_refresh();
    static std::vector<Pool> in;   // (replay_mu) the game's pools that start in [lo, hi): a buffer starts at its pool's start
    in.clear();                    // rounded down to 64 KB
    {
        std::shared_lock lk(pools_mu);
        for (auto it = std::lower_bound(pools.begin(), pools.end(), lo, [](const Pool& p, uint64_t a) { return p.lo < a; });
             it != pools.end() && it->lo < hi; ++it)
            in.push_back(*it);
    }
    std::shared_lock lk(opened_mu);
    for (const Pool& p : in)   // (as inplace_buffer finds a pool's buffer)
        if (const auto it = opened.find(p.lo); it != opened.end() && it->second->buf.get() == buf && it->second->hi >= p.hi)
            return true;
    return false;
}

void pools_open_all() {
    static const bool off = env_on("RX_D3D12_NO_INPLACE");
    static uint32_t done = 0;
    static bool once = false;
    static int told = 0;
    // (by start, the pools the last look left opened or outside the page table: while a pool's range is the same it stays so, as
    // one opened again at their start is larger, and a look passes over it; one the game freed since, retired, is looked at
    // again (unsettled). The game maps and unmaps memory several times a frame, and the look after each change went over every
    // pool, a shared lock and two lookups each: 4-7.5 % of the replay threads' time on the CPU walking in Castle Town's market.
    // A pool made again at its start, within what is opened there, is mapped again: of its pages, those past the one before
    // pointed nowhere, or into a pool opened over them before, which closes)
    static std::vector<Pool> all, settled, next;
    if (off || dev.lost) return;
    const uint32_t g = host->maps_generation();
    if (once && g == done) return;
    once = true, done = g;
    pools_refresh();
    {
        std::shared_lock lk(pools_mu);
        all = pools;
    }
    if (!unsettled.empty()) {
        std::sort(unsettled.begin(), unsettled.end());
        settled.erase(std::remove_if(settled.begin(), settled.end(),
                                     [](const Pool& p) { return std::binary_search(unsettled.begin(), unsettled.end(), p.lo); }),
                      settled.end());
        unsettled.clear();
    }
    int made = 0, refused = 0;
    uint64_t bytes = 0;
    next.clear();
    auto s = settled.cbegin();
    for (const Pool& p : all) {
        while (s != settled.cend() && s->lo < p.lo) ++s;
        const bool same = s != settled.cend() && s->lo == p.lo && s->hi == p.hi;
        if (same || p.lo >= kVirtualBase || lsvk::page_table_outside(p.lo, p.hi) == p.hi - p.lo) {
            next.push_back(p);
            continue;
        }
        Opened* at = nullptr;
        {
            std::shared_lock lk(opened_mu);
            if (const auto it = opened.find(p.lo); it != opened.end() && it->second->hi >= p.hi) at = it->second;
        }
        if (at) {
            pages_map(*at, p.lo, p.hi);
        } else {
            if (const auto it = open_refused.find(p.lo); it != open_refused.end() && it->second == p.hi) continue;
            if (!open_pool(p.lo, p.hi)) {
                refused++;
                continue;
            }
            made++, bytes += p.hi - p.lo;
        }
        next.push_back(p);
    }
    settled.swap(next);
    if ((made || refused) && told++ < 16)
        logf("d3d12: page table: %d pools opened in place for it (%.1f MB), %d refused; %lld views of them in all", made,
             (double)bytes / 1048576.0, refused, (long long)page_views_used());
}

// doc: docs/d3d12.md#54-the-games-heap-opened-once
bool heap_once() {
    static const bool on = env_int("RX_D3D12_HEAP_ONCE", intel_gpu()) != 0;
    return on && !env_on("RX_D3D12_NO_INPLACE");
}

// doc: docs/d3d12.md#54-the-games-heap-opened-once
bool heap_once_fits() {
    // (the game's heap is 6,894 MB, 7,406 as its two parts are counted. It is opened after this, too late for Vulkan, with what
    // is used by then counted too: 1.8 GB are left for that. The builder asks the same: build-driver d3d12_gpu.rs MEMORY)
    constexpr uint64_t kLeast = 9ull << 30;
    uint64_t used = 0, budget = 0;
    if (!heap_once() || !system_memory_use(&used, &budget) || budget >= used + kLeast) return true;
    logf("d3d12: Windows lets the process hold %llu MB of system memory for the GPU, %llu of them used, and the game's memory needs %llu",
         (unsigned long long)(budget >> 20), (unsigned long long)(used >> 20), (unsigned long long)(kLeast >> 20));
    return false;
}

// doc: docs/d3d12.md#54-the-games-heap-opened-once
bool heap_open_whole(uint64_t lo, uint64_t hi) {
    lo &= ~(kOpenAlign - 1), hi = (hi + kOpenAlign - 1) & ~(kOpenAlign - 1);   // (as the host commits them)
    if (!heap_once() || hi <= lo || !dev13_have() || !host->guest_base() || hi > host->guest_size()) return false;
    // (one at a time, to its end: a thread given pages of a part that another is opening writes them only once it is open)
    std::lock_guard opening(whole_mu);
    if (whole_over) return false;
    {
        std::lock_guard lk(blocks_mu);
        for (const std::shared_ptr<Block>& b : whole)
            if (b->lo <= lo && hi <= b->hi) return true;   // (opened ahead, or given back and taken again: its heap stayed)
    }
    const uint64_t told_lo = lo;   // (what the game has once this returns)
    // (the pages the game maps come in thousands of small pieces, each right below the last, and a heap opens slower the more
    // there are: 0.2 ms with none, 43 ms with 3,300, a load of 73 s. So the pages below, that nothing has yet, are opened with it)
    constexpr uint64_t kAhead = 128ull << 20;
    if (hi - lo < kAhead && lo > kAhead) {
        uint8_t* const top = host->guest_base() + lo;
        uint8_t* from = top;   // (where the reserved pages that end at lo start, from there up)
        for (uint8_t* q = host->guest_base() + ((lo - 1) & ~(kAhead - 1)); q < top;) {
            MEMORY_BASIC_INFORMATION mi{};
            if (VirtualQuery(q, &mi, sizeof mi) != sizeof mi) break;
            if (mi.State != MEM_RESERVE) from = top;
            else if (from == top) from = q;
            q = static_cast<uint8_t*>(mi.BaseAddress) + mi.RegionSize;
        }
        lo = std::min(lo, ((uint64_t)(from - host->guest_base()) + kOpenAlign - 1) & ~(kOpenAlign - 1));
    }
    uint64_t used = 0, budget = 0;
    if (system_memory_use(&used, &budget) && used + (hi - lo) > budget) {
        static std::atomic<int> told{0};
        if (told++ < 8) logf("d3d12: the game's memory (%llu MB) is not opened once: Windows lets the process hold %llu MB of system memory for the GPU",
             (unsigned long long)((hi - lo) >> 20), (unsigned long long)(budget >> 20));
        refused_add(told_lo, hi);
        return false;
    }
    const auto t0 = std::chrono::steady_clock::now();
    // (a heap of 4 GB or more is refused. Each starts kShared before the one before it ends: a pool up to that size is whole in one)
    constexpr uint64_t kMost = 4032ull << 20, kShared = 512ull << 20;
    std::vector<std::shared_ptr<Block>> made;
    for (uint64_t at = lo;; at += kMost - kShared) {
        auto b = std::make_shared<Block>(at, std::min(at + kMost, hi));
        HRESULT hr = S_OK;
        if (const char* why = open_pages(b->lo, b->hi, b->heap, &hr)) {
            static std::atomic<int> told{0};
            if (told++ < 8) logf("d3d12: the game's memory %#llx-%#llx is not opened once: %s (%#lx)", (unsigned long long)lo,
                                 (unsigned long long)hi, why, (unsigned long)hr);
            refused_add(told_lo, hi);
            return false;
        }
        name_object(b->heap.get(), "the game's memory %#llx-%#llx, opened in place", (unsigned long long)b->lo, (unsigned long long)b->hi);
        made.push_back(b);
        if (b->hi == hi) break;
    }
    const size_t n = made.size();
    {
        std::lock_guard lk(blocks_mu);
        whole.insert(whole.end(), made.begin(), made.end());
    }
    static std::atomic<int> told{0};
    static std::atomic<uint64_t> bytes{0};
    const uint64_t all = bytes += hi - lo;
    if (const int k = ++told; k <= 32 || k % 256 == 0)
        logf("d3d12: the game's memory %#llx-%#llx (%.1f MB) opened once, before the game has it, in %zu parts: %.1f ms; %d so, %llu MB",
             (unsigned long long)lo, (unsigned long long)hi, (double)(hi - lo) / 1048576.0, n,
             std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count(), k, (unsigned long long)(all >> 20));
    return true;
}

void heap_close_whole() {
    std::vector<std::shared_ptr<Block>> gone;   // (released past the locks: ~Block takes opened_mu)
    std::lock_guard opening(whole_mu);
    whole_over = true;
    std::lock_guard lk(blocks_mu);
    gone.swap(whole);
}

void pool_spans(std::vector<VaSpan>& out) {
    std::shared_lock lk(opened_mu);
    char b[96];
    for (const auto& o : opened_all)
        if (o->buf) {
            snprintf(b, sizeof b, "pool %#llx-%#llx opened in place", (unsigned long long)o->lo, (unsigned long long)o->hi);
            out.push_back({o->buf->GetGPUVirtualAddress(), o->buf->GetGPUVirtualAddress() + (o->hi - o->lo), b});
        }
}

bool inplace_covers(uint64_t lo, uint64_t hi) {
    if (hi <= lo) return false;   // (empty: covers nothing, as vk_memory.cpp's memory_guest_imported; the host asks none)
    std::shared_lock lk(opened_mu);
    if (lo < opening_hi && opening_lo < hi) {   // (a pool being opened: its pages stay committed from before open_pool commits them)
        static std::atomic<int> told{0};
        if (told++ < 20)
            logf("d3d12: the game frees %#llx-%#llx as pool %#llx-%#llx is opened in place: zeroed, not decommitted",
                 (unsigned long long)lo, (unsigned long long)hi, (unsigned long long)opening_lo, (unsigned long long)opening_hi);
        return true;
    }
    return cover.any(lo, hi);
}

namespace {

/// (pools_present, replay_mu) The retired pools due closing: once the wait is over and the GPU passed the list open
/// when they were retired, their entries go (pages_unmap) and what d3d_draw.cpp keeps of them (pool_closing: not while a live
/// copy holds one, or its VRAM mirror is not given up yet); once the GPU passed the list open then, their buffer and heap go and
/// their page views are given back. Under pressure (the system memory DXGI counts past 85 % of its budget, asked every 16th
/// present) the wait is 2 s, until what brings it under 75 % is closing
void pools_close() {
    const uint64_t done = dev.fence->GetCompletedValue();
    const int64_t now = work_clock() / 1000000;
    uint64_t want = 0, used = 0, budget = 0;
    static uint64_t calls = 0;
    if (++calls % 16 == 0 && system_memory_use(&used, &budget))
        want = retired_give_back::want(retired_give_back::settled(used, closing_bytes), budget, 85, 75);
    static std::vector<std::unique_ptr<Opened>> gone;
    size_t kept = 0;
    for (Opened* o : retired) {
        if (o->closed_at && o->closed_at <= done) {
            pool_closed(o->buf.get());
            for (const int64_t v : o->views)
                if (v >= 0) page_view_free(v);
            closing_bytes -= o->hi - o->lo;
            closed_n++, closed_bytes += o->hi - o->lo;
            std::unique_lock lk(opened_mu);
            const auto it = std::find_if(opened_all.begin(), opened_all.end(),
                                         [o](const std::unique_ptr<Opened>& p) { return p.get() == o; });
            gone.push_back(std::move(*it));
            opened_all.erase(it);
            continue;
        }
        if (!o->closed_at && o->retired_at <= done &&
            retired_give_back::due(retired_give_back::Mode::GRACE, (uint64_t)std::max<int64_t>(0, now - o->retired_ms), 30000, 2000, want > 0) &&
            pool_closing(o->buf.get())) {
            pages_unmap(*o);
            o->closed_at = dev.signaled + 1;
            closing_bytes += o->hi - o->lo;
            want -= std::min(want, o->hi - o->lo);
        }
        retired[kept++] = o;
    }
    retired.resize(kept);
    // (released out of opened_mu: each buffer, then its heap; and only then are their pages left out of the counts inplace_covers
    // reads. A heap opened in place holds its pages: the host's MEM_DECOMMIT of those the game frees is refused under it, and they
    // kept the game's bytes where it reads zeros when it takes them again. Still counted, they are zeroed instead)
    for (const std::unique_ptr<Opened>& g : gone) g->buf.reset(), g->heap.reset(), g->block.reset();
    if (!gone.empty()) {
        std::unique_lock lk(opened_mu);
        for (const std::unique_ptr<Opened>& g : gone) cover.add(g->lo, g->hi, -1);
    }
    gone.clear();
}

}  // namespace

void pools_present(int64_t number) {
    // (a pool that did not open asked for again every 1800 presents: the driver may have refused it for a moment's lack of memory)
    if (number % 1800 == 0) open_refused.clear();
    if (dev13 && !dev.lost) {
        // (the pools the game freed since retired: those of opened whose start is not in the game's table now, the two walked
        // together by start, when the host's maps changed)
        static uint32_t walked = 0;
        static bool once = false;
        if (const uint32_t g = host->maps_generation(); !once || !g || g != walked) {
            once = true, walked = g;
            pools_refresh();
            static std::vector<uint64_t> starts;
            starts.clear();
            {
                std::shared_lock lk(pools_mu);
                for (const Pool& p : pools) starts.push_back(p.lo);
            }
            std::unique_lock lk(opened_mu);
            bool any = false;
            auto s = starts.cbegin();
            for (auto it = opened.begin(); it != opened.end();) {
                while (s != starts.cend() && *s < it->first) ++s;
                if (s != starts.cend() && *s == it->first) {
                    ++it;
                    continue;
                }
                retire(it->second, true);
                it = opened.erase(it);
                any = true;
            }
            if (any) opened_gen.fetch_add(1, std::memory_order_release);
        }
        if (!retired.empty()) pools_close();
    }
    if (number % 600 == 0) {
        size_t n = 0;
        uint64_t bytes = 0, retired_bytes = 0;
        {
            std::shared_lock lk(opened_mu);
            for (const auto& [lo, o] : opened) n++, bytes += o->hi - o->lo;
        }
        for (const Opened* o : retired) retired_bytes += o->hi - o->lo;
        size_t held = 0;
        uint64_t held_bytes = 0;
        {
            std::lock_guard lk(blocks_mu);
            for (auto it = blocks.begin(); it != blocks.end();) {   // (those closed since forgotten here)
                if (it->second.expired()) {
                    it = blocks.erase(it);
                    continue;
                }
                if (const std::shared_ptr<Block> b = it->second.lock()) held++, held_bytes += b->hi - b->lo;
                ++it;
            }
        }
        logf("d3d12: pools opened in place: %zu in use (%.1f MB), %zu retired (%.1f MB, %.1f MB of them closing as the GPU passes "
             "them); %lld closed (%.1f MB), %lld taken back; opened ahead of the replay: %lld, %lld of them taken, %lld freed "
             "first; %lld blocks of small pools opened, %zu held (%.1f MB), %lld pools placed in one opened before; page views: %lld "
             "made, %lld given back and free",
             n, (double)bytes / 1048576.0, retired.size(), (double)retired_bytes / 1048576.0, (double)closing_bytes / 1048576.0,
             (long long)closed_n, (double)closed_bytes / 1048576.0, (long long)taken_back, (long long)ahead_n.load(),
             (long long)ahead_taken.load(), (long long)ahead_dropped.load(), (long long)blocks_made.load(), held,
             (double)held_bytes / 1048576.0, (long long)blocks_shared.load(), (long long)page_views_used(), (long long)page_views_free());
    }
}

void ub_update(uint64_t value, uint64_t dst, uint64_t n, const void* data) {
    if (!n || !data) return;
    const uint8_t* b = static_cast<const uint8_t*>(data);
    prune();
    overlays.push_back({value, dst, std::vector<uint8_t>(b, b + n)});
    ub_lo = std::min(ub_lo, dst), ub_hi = std::max(ub_hi, dst + n);
}

void ub_all_written() {
    overlays.clear();
    ub_lo = ~0ull, ub_hi = 0;
}

// ---------------------------------------------------------------- the pools opened ahead

// (pools_ahead.h) A thread looks at the game's pool table as it changes and opens the pools that came, those pools_open_all would
// open before the next draw: the game makes them 10 to 100 ms earlier while an area loads, and 1,857 of them before the first
// draw. What the replay does not take because the game freed it first is released here
namespace {

/// (opened_mu held) Whether the replay has the pool [lo, end) opened, or one retired there that it would take back
bool opened_there(const std::unordered_map<uint64_t, uint64_t>& starts, uint64_t lo, uint64_t end) {
    if (const auto it = opened.find(lo); it != opened.end() && it->second->hi >= end) return true;
    const auto it = starts.find(lo);
    return it != starts.end() && it->second >= end;
}

void pools_ahead_main() {
    thread_named(L"pools");
    std::vector<Pool> all, seen, came;
    std::vector<std::unique_ptr<Opened>> gone;
    std::unordered_map<uint64_t, uint64_t> starts;   // (of those opened, the retired too: the furthest end at each start)
    const auto before = [](const Pool& a, const Pool& b) { return a.lo != b.lo ? a.lo < b.lo : a.hi < b.hi; };
    const auto round_up = [](uint64_t hi) { return (hi + kOpenAlign - 1) & ~(kOpenAlign - 1); };
    for (uint32_t done = 0; !dev.lost; Sleep(1)) {
        const uint32_t g = host->maps_generation();
        if (g == done) continue;
        done = g;
        pools_refresh();
        {
            std::shared_lock lk(pools_mu);
            all = pools;
        }
        std::sort(all.begin(), all.end(), before);   // (pools is by start alone)
        // (first what the game freed, or made again larger: its pages go back)
        gone.clear();
        ahead.drop(&gone, [&](uint64_t lo, uint64_t hi) {
            auto it = std::upper_bound(all.begin(), all.end(), lo, [](uint64_t a, const Pool& p) { return a < p.lo; });
            return it != all.begin() && (--it)->lo == lo && round_up(it->hi) <= hi;   // (the largest there)
        });
        for (auto& o : gone) ahead_dropped++, ahead_release(std::move(o));
        came.clear();
        std::set_difference(all.begin(), all.end(), seen.begin(), seen.end(), std::back_inserter(came), before);
        seen.swap(all);
        if (came.empty()) continue;
        starts.clear();
        {
            std::shared_lock lk(opened_mu);
            for (const auto& o : opened_all) {
                uint64_t& e = starts[o->pool_lo];
                e = std::max(e, o->hi);
            }
        }
        for (const Pool& p : came) {
            if (dev.lost) return;
            if (p.lo >= kVirtualBase || lsvk::page_table_outside(p.lo, p.hi) == p.hi - p.lo) continue;   // (as pools_open_all)
            if (!ahead.begin(p.lo)) continue;
            const uint64_t end = round_up(p.hi);
            std::unique_ptr<Opened> o;
            {
                std::unique_lock lk(opened_mu);   // (after begin: a pool the replay opened before it is there by now)
                if (!opened_there(starts, p.lo, end)) {
                    o = std::make_unique<Opened>();
                    o->lo = p.lo & ~(kOpenAlign - 1), o->hi = end, o->pool_lo = p.lo;
                    cover.add(o->lo, o->hi, 1);   // (from before its pages commit: open_pool's Opening)
                }
            }
            HRESULT hr = S_OK;
            if (o && open_heap(*o, &hr)) ahead_release(std::move(o));   // (the replay tries again, and says why)
            if (o) ahead_n++;
            ahead.finish(p.lo, std::move(o));
        }
    }
}

}  // namespace

void pools_ahead_start() {
    if (env_on("RX_D3D12_NO_INPLACE") || !dev13_have()) {
        logf("d3d12: the game's pools are opened in place by the replay alone");
        return;
    }
    std::thread(pools_ahead_main).detach();   // (Longshot ends in ExitProcess: nothing joins it)
    logf("d3d12: the game's pools are opened in place ahead of the replay, on a thread of their own");
}

}  // namespace d3d
