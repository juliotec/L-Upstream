"""A pool the Direct3D 12 back end opens in place never takes a page the game frees as it opens: the GPU would fault there.

gpu/d3d12/d3d_memory.cpp opens a game pool's pages as a heap (OpenExistingHeapFromAddress1) from its start rounded down to 64 KB to
its end rounded up, committing the pages there that are only reserved first (commit_reserved). The game frees pages beside its pools
as it makes them, the rounding's among them, on its own threads: host/hos_mem.c FreeMemoryPages asks the back end
(LsVkRenderer.guest_imported, inplace_covers) and decommits the pages unless a pool opened in place covers them, where it zeroes
them. A pool was covered only once it was open, so a page freed while it opened was decommitted: after commit_reserved, the heap took
it as a hole (the debug layer's error 1112, "protection 0"), and a draw reading it later removed the device with a page fault (three
runs of three over Zora River, 15 to 40 s after walking on).

open_pool, open_heap, commit_reserved, inplace_covers (and not_committed, where the source has it) are cut out of d3d_memory.cpp and run here
on a made-up guest window whose pages are reserved or committed, with what the game does while the heap is opened modelled in the
stand-in for OpenExistingHeapFromAddress1, which takes the pages as they are then:
  - the game frees a page of the pool's rounding as it opens (its free asks inplace_covers then): no hole, the page zeroed;
  - a free the host checked before the open decommits a page during it: no hole in the heap kept;
  - a page decommitted at every open: no heap kept with a hole;
  - a page freed in a pool once it is open is zeroed, and one outside every pool decommitted;
  - no buffer can be placed in the heap opened: the heap is released while every page of it is still covered. A heap opened in
    place holds its pages, and the host's MEM_DECOMMIT of those the game frees under it is refused (docs/d3d12.md section 5):
    before the fix the opening's cover went first, as the function returned, and the heap a moment after, and a free the host
    checked between had its decommit refused (the host then zeroes and marks the pages itself).
And with the small pools' shared heaps (block_of), the cases above being run without:
  - pools side by side share one heap, each with its buffer where its pages are; it goes with the last of them, and until then no
    page of it is decommitted;
  - a pool across two blocks, one whose block is partly not the game's, and one of a block's size.
It does not model threads: each free happens at one point of the open, as a free on another thread could.

    python -I -B gpu/d3d12/tests/test_d3d12_pool_open_race.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
MEMORY = ROOT / "gpu" / "d3d12" / "d3d_memory.cpp"
API = ROOT / "gpu" / "d3d12" / "d3d_api.cpp"
D3D12 = ROOT / "gpu" / "d3d12"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <shared_mutex>
#include <vector>
#include "pools_ahead.h"         // (those a thread opened before: gpu/d3d12)
#include "retired_give_back.h"   // (the pools retired, closed and taken back: gpu/vk)

typedef unsigned long DWORD;
typedef size_t SIZE_T;
typedef long HRESULT;
#define S_OK ((HRESULT)0)
#define FAILED(h) ((HRESULT)(h) < 0)
#define SUCCEEDED(h) ((HRESULT)(h) >= 0)
#define IID_PPV_ARGS(pp) (pp)
enum : DWORD { MEM_COMMIT = 0x1000, MEM_RESERVE = 0x2000, MEM_FREE = 0x10000, PAGE_READWRITE = 0x04 };
struct MEMORY_BASIC_INFORMATION {
    void* BaseAddress;
    void* AllocationBase;
    DWORD AllocationProtect;
    SIZE_T RegionSize;
    DWORD State, Protect, Type;
};

// the guest window: 16 MB of pages, each reserved or committed (their states only: nothing here reads the memory, and a page is its
// offset in the window, whatever the window's own alignment)
constexpr uint64_t kPage = 4096, kWindow = 16u << 20, kPages = kWindow / kPage;
static uint8_t window[kWindow];
static DWORD page_state[kPages];
SIZE_T VirtualQuery(const void* q, MEMORY_BASIC_INFORMATION* mi, SIZE_T) {
    const uint8_t* b = static_cast<const uint8_t*>(q);
    *mi = {};
    if (b < window || b >= window + kWindow) {
        mi->BaseAddress = const_cast<void*>(q), mi->RegionSize = kPage, mi->State = MEM_FREE;
        return sizeof *mi;
    }
    const size_t i = (size_t)(b - window) / kPage;
    size_t j = i;
    while (j < kPages && page_state[j] == page_state[i]) j++;
    mi->BaseAddress = window + i * kPage, mi->RegionSize = (j - i) * kPage, mi->State = page_state[i];
    mi->Protect = page_state[i] == MEM_COMMIT ? PAGE_READWRITE : 0;
    return sizeof *mi;
}
void* VirtualAlloc(void* q, SIZE_T n, DWORD type, DWORD) {
    uint8_t* b = static_cast<uint8_t*>(q);
    if (type != MEM_COMMIT || b < window || b + n > window + kWindow) return nullptr;
    for (size_t i = (size_t)(b - window) / kPage; i < (size_t)(b + n - window + kPage - 1) / kPage; i++) page_state[i] = MEM_COMMIT;
    return q;
}

struct ID3D12Heap;
void released(ID3D12Heap* h);   // (the checks': below)
template <class T> void released(T*) {}
template <class T> struct Ref {
    T* p = nullptr;
    Ref() = default;
    Ref(const Ref&) = delete;
    Ref& operator=(const Ref&) = delete;
    ~Ref() { reset(); }
    T** put() { reset(); return &p; }
    T* get() const { return p; }
    T* operator->() const { return p; }
    explicit operator bool() const { return p != nullptr; }
    void reset() {
        if (p) released(p);
        delete p, p = nullptr;
    }
};
struct ID3D12Heap {
    int id;
    bool hole;         // (made over a page that was not committed: the GPU faults where it reads it)
    uint64_t lo, hi;   // (its pages: offsets in the window)
};
struct D3D12_RANGE {
    SIZE_T Begin, End;
};
struct ID3D12Resource {
    int id;
    uint64_t lo;   // (where in the window it starts: its heap's start and its offset there)
    HRESULT Map(unsigned, const D3D12_RANGE*, void** out) {   // (open_pool maps the pools while RenderDoc is in the process)
        *out = nullptr;
        return S_OK;
    }
};
enum { D3D12_RESOURCE_DIMENSION_BUFFER = 1, D3D12_TEXTURE_LAYOUT_ROW_MAJOR = 1, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS = 0x4,
       D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER = 0x10, D3D12_RESOURCE_STATE_COMMON = 0 };
struct D3D12_RESOURCE_DESC {
    int Dimension;
    uint64_t Alignment, Width;
    unsigned Height;
    unsigned short DepthOrArraySize, MipLevels;
    int Format;
    struct {
        unsigned Count, Quality;
    } SampleDesc;
    int Layout, Flags;
};
static std::function<void(int)> on_open;   // (what the game does while the n-th heap is opened)
static int opens, heaps;
struct ID3D12Device13 {
    HRESULT OpenExistingHeapFromAddress1(const void* p, SIZE_T n, ID3D12Heap** out) {
        ++opens;
        if (on_open) on_open(opens);
        const uint8_t* b = static_cast<const uint8_t*>(p);   // (the heap takes the pages as they are now)
        auto* h = new ID3D12Heap{++heaps, false, (uint64_t)(b - window), (uint64_t)(b + n - window)};
        for (size_t i = (size_t)(b - window) / kPage; i < (size_t)(b + n - window) / kPage; i++)
            if (page_state[i] != MEM_COMMIT) h->hole = true;
        *out = h;
        return S_OK;
    }
};
static bool placed_fails;   // (no buffer can be placed in a heap: CreatePlacedResource refuses)
struct ID3D12Device {
    HRESULT QueryInterface(ID3D12Device13** out) {
        *out = new ID3D12Device13;
        return S_OK;
    }
    HRESULT CreatePlacedResource(ID3D12Heap* h, uint64_t at, const D3D12_RESOURCE_DESC*, int, void*, ID3D12Resource** out) {
        if (placed_fails) {
            *out = nullptr;
            return (HRESULT)-1;
        }
        *out = new ID3D12Resource{0, h->lo + at};
        return S_OK;
    }
};
struct Dev {
    ID3D12Device* dev;
    uint64_t signaled;   // (the timeline's last value sent: when a pool is retired)
} dev{new ID3D12Device, 0};
struct Host {
    uint8_t* guest_base() { return window; }
    uint64_t guest_size() { return kWindow; }
} host_object;
Host* host = &host_object;
static bool quiet = true;
void logf(const char* f, ...) {
    if (quiet) return;
    va_list a;
    va_start(a, f);
    vprintf(f, a);
    va_end(a);
    putchar('\n');
}
template <class... A> void name_object(const void*, const char*, A...) {}

namespace d3d {
bool env_on(const char* name) {
    const char* e = getenv(name);
    return e && *e && strcmp(e, "0") != 0;
}
int64_t work_clock() { return 0; }
bool diag_maps_pools() { return false; }   // (RenderDoc is not in the process)
enum Work { kWorkPoolOpen };   // (d3d_internal.h's: the pools opened in place, the frame trace's pool_open_ms)
void work_add(Work, int64_t, int64_t = 0) {}
%(globals)s
namespace {   // (the globals outside it here: those the pools' closing alone reads would be unused)
%(commit)s
void pages_map(const Opened&, uint64_t, uint64_t) {}
%(open)s
}  // namespace
%(covers)s
}  // namespace d3d

using namespace d3d;
static int fails;
#define CHECK(c, ...) do { if (!(c)) { fails++; printf("FAIL: " __VA_ARGS__); putchar('\n'); } } while (0)

static int zeroed;
static bool watch_releases;          // (while the cases run: not at the program's end, as the globals go)
static int heaps_released, released_uncovered;
/// A heap released: every page of it still covered then? (under it the host's MEM_DECOMMIT is refused: they must be zeroed instead)
void released(ID3D12Heap* h) {
    if (!watch_releases) return;
    heaps_released++;
    for (uint64_t a = h->lo; a < h->hi; a += 0x10000)   // (64 KB at a time, the cover's grain: inplace_covers says whether any is)
        if (!inplace_covers(a, a + 0x10000 < h->hi ? a + 0x10000 : h->hi)) {
            released_uncovered++;
            break;
        }
}
/// host/hos_mem.c FreeMemoryPages: pages a pool opened in place covers are zeroed, the rest decommitted
static void game_frees(uint64_t lo, uint64_t hi) {
    if (inplace_covers(lo, hi)) {
        zeroed++;
        return;
    }
    for (uint64_t a = lo; a < hi; a += kPage) page_state[a / kPage] = MEM_RESERVE;
}
static void commit(uint64_t lo, uint64_t hi) {
    for (uint64_t a = lo; a < hi; a += kPage) page_state[a / kPage] = MEM_COMMIT;
}
static void start(uint64_t lo, uint64_t hi) {   // (a pool the game made: [lo, hi) and the page after it its own, the rest reserved)
    std::fill(page_state, page_state + kPages, (DWORD)MEM_RESERVE);
    commit(lo, hi + kPage);
    on_open = nullptr, opens = 0, zeroed = 0;
}

/// A pool closed as pools_close does it
static void close(Opened* o) {
    o->buf.reset(), o->heap.reset(), o->block.reset();
    std::unique_lock lk(opened_mu);
    cover.add(o->lo, o->hi, -1);
}
/// The small pools' shared heaps
static int blocks_main() {
    constexpr uint64_t M = 1u << 20;
    watch_releases = true;
    {   // two pools side by side, sharing a 64 KB page, and one further on in the same 2 MB
        start(4 * M + 0x10000, 4 * M + 0x13000);
        Opened* a = open_pool(4 * M + 0x10000, 4 * M + 0x13000);
        Opened* b = open_pool(4 * M + 0x13000, 4 * M + 0x15000);
        Opened* c = open_pool(4 * M + 0x150000, 4 * M + 0x151000);
        CHECK(a && b && c && opens == 1, "the small pools of a block share one heap (%%d opened)", opens);
        CHECK(a->buf->lo == a->lo && b->buf->lo == b->lo && c->buf->lo == c->lo, "each pool's buffer starts where its pages do");
        CHECK(a->block && !a->block->heap->hole, "a block's reserved pages are committed before its heap opens");
        game_frees(4 * M + 0x100000, 4 * M + 0x101000);
        CHECK(page_state[(4 * M + 0x100000) / kPage] == MEM_COMMIT, "a page freed in a block beside its pools is zeroed, not decommitted");
        const int before = heaps_released;
        close(a), close(c);
        CHECK(heaps_released == before, "a block stays while a pool is in it");
        game_frees(4 * M + 0x10000, 4 * M + 0x11000);
        CHECK(page_state[(4 * M + 0x10000) / kPage] == MEM_COMMIT, "a closed pool's page is kept from being decommitted while its block is open");
        close(b);
        CHECK(heaps_released == before + 1, "a block closes with its last pool");
        game_frees(4 * M + 0x10000, 4 * M + 0x11000);
        CHECK(page_state[(4 * M + 0x10000) / kPage] == MEM_RESERVE, "a page of a block closed is decommitted");
        Opened* d = open_pool(4 * M + 0x160000, 4 * M + 0x161000);
        CHECK(d && opens == 2 && !d->block->heap->hole, "a block closed is opened again for the next pool");
    }
    {   // a pool over the edge of two blocks: both in one heap, which the next pool in the second shares
        start(8 * M - 0x8000, 8 * M + 0x8000);
        Opened* a = open_pool(8 * M - 0x8000, 8 * M + 0x8000);
        Opened* b = open_pool(8 * M + 0x20000, 8 * M + 0x21000);
        CHECK(a && b && opens == 1 && b->block == a->block && b->buf->lo == b->lo, "a pool across two blocks and the next share one heap");
    }
    {   // part of the block is not the game's: the pool has a heap of its own
        start(12 * M + 0x10000, 12 * M + 0x12000);
        for (uint64_t p = 13 * M / kPage; p < 14 * M / kPage; p++) page_state[p] = MEM_FREE;
        const Opened* a = open_pool(12 * M + 0x10000, 12 * M + 0x12000);
        CHECK(a && a->heap && !a->block && !a->heap->hole, "a pool whose block does not open has a heap of its own");
        commit(12 * M + 0x80000, 12 * M + 0x81000);
        game_frees(12 * M + 0x80000, 12 * M + 0x81000);
        CHECK(page_state[(12 * M + 0x80000) / kPage] == MEM_RESERVE, "a block that did not open keeps no page from being decommitted");
    }
    {   // a pool of 2 MB or more has its own
        start(0, 2 * M);
        const Opened* a = open_pool(0, 2 * M);
        CHECK(a && a->heap && !a->block, "a pool of a block's size has a heap of its own");
    }
    CHECK(!released_uncovered, "a block's heap released after its pages were left to the host's decommit: %%d of %%d", released_uncovered,
          heaps_released);
    watch_releases = false;
    if (!fails) printf("ok: small pools share heaps, which stay while a pool is in them and keep their pages meanwhile\n");
    fflush(stdout);
    return fails ? 1 : 0;
}

int main(int argc, char**) {
    if (argc < 2) return blocks_main();
    no_blocks = true;
    watch_releases = true;
    {   // the game frees the page after the pool, in its 64 KB rounding, while the heap is opened: its free asks then
        start(0x20000, 0x2A000);
        on_open = [](int n) { if (n == 1) game_frees(0x2A000, 0x2B000); };
        const Opened* o = open_pool(0x20000, 0x2A000);
        CHECK(o && o->heap && !o->heap->hole, "a page the game freed as the pool opened is a hole in the heap kept (a GPU page fault)");
        CHECK(zeroed == 1 && page_state[0x2A] == MEM_COMMIT, "a page freed as the pool opens is zeroed, not decommitted");
    }
    {   // a free the host checked before the open (nothing covered it then) decommits the page during the open
        start(0x40000, 0x4A000);
        on_open = [](int n) { if (n == 1) page_state[0x4A] = MEM_RESERVE; };
        const Opened* o = open_pool(0x40000, 0x4A000);
        CHECK(o && o->heap && !o->heap->hole, "a page decommitted during the open is a hole in the heap kept");
    }
    {   // decommitted at every open: no heap with a hole is kept
        start(0x60000, 0x6A000);
        on_open = [](int) { page_state[0x6A] = MEM_RESERVE; };
        const Opened* o = open_pool(0x60000, 0x6A000);
        CHECK(!o || (o->heap && !o->heap->hole), "a pool whose page is decommitted at each open is kept with a hole");
        CHECK(opens < 10, "open_pool gives up after a few opens (%%d)", opens);
    }
    {   // once open: a page the game frees in it is zeroed; one outside every pool is decommitted
        start(0x80000, 0x8A000);
        const Opened* o = open_pool(0x80000, 0x8A000);
        CHECK(o && o->heap && !o->heap->hole, "a pool opened with nothing freed has no hole");
        game_frees(0x84000, 0x85000);
        CHECK(zeroed == 1 && page_state[0x84] == MEM_COMMIT, "a page freed in an open pool is zeroed, not decommitted");
        commit(0xC0000, 0xC1000);
        game_frees(0xC0000, 0xC1000);
        CHECK(page_state[0xC0] == MEM_RESERVE, "a page freed outside every pool is decommitted");
    }
    {   // no buffer can be placed in the heap opened: the heap goes while its pages are still covered
        start(0xD0000, 0xDA000);
        placed_fails = true;
        const int before = heaps_released;
        const Opened* o = open_pool(0xD0000, 0xDA000);
        placed_fails = false;
        CHECK(!o, "a pool whose buffer could not be placed is not opened");
        CHECK(heaps_released == before + 1, "its heap is released (%%d)", heaps_released - before);
    }
    {   // opened ahead on the thread (pools_ahead_main's steps): the replay takes it with no second open, and it stays covered
        start(0xE0000, 0xEA000);
        CHECK(ahead.begin(0xE0000), "the thread may open a pool nothing opened");
        auto mine = std::make_unique<Opened>();
        mine->lo = 0xE0000, mine->hi = 0xF0000, mine->pool_lo = 0xE0000;
        cover.add(mine->lo, mine->hi, 1);
        on_open = [](int n) { if (n == 1) game_frees(0xEA000, 0xEB000); };
        HRESULT hr = S_OK;
        CHECK(!open_heap(*mine, &hr) && !mine->heap->hole, "a page the game freed as the thread opened the pool is a hole in its heap");
        ahead.finish(0xE0000, std::move(mine));
        on_open = nullptr;
        game_frees(0xE4000, 0xE5000);
        CHECK(page_state[0xE4] == MEM_COMMIT, "a page freed in a pool opened ahead, not taken yet, is zeroed, not decommitted");
        const int opened_before = opens;
        const Opened* o = open_pool(0xE0000, 0xEA000);
        CHECK(o && o->heap && opens == opened_before, "the replay takes the pool opened ahead, and opens nothing");
        game_frees(0xE5000, 0xE6000);
        CHECK(page_state[0xE5] == MEM_COMMIT, "a page freed in a pool the replay took is zeroed, not decommitted");
    }
    {   // opened ahead, then made again larger by the game: the replay opens the larger one, and the small one's heap goes covered
        start(0x10000, 0x2A000);
        ahead.begin(0x10000);
        auto mine = std::make_unique<Opened>();
        mine->lo = 0x10000, mine->hi = 0x20000, mine->pool_lo = 0x10000;
        cover.add(mine->lo, mine->hi, 1);
        HRESULT hr = S_OK;
        open_heap(*mine, &hr);
        ahead.finish(0x10000, std::move(mine));
        const int before = heaps_released;
        const Opened* o = open_pool(0x10000, 0x2A000);
        CHECK(o && o->hi == 0x30000 && heaps_released == before + 1, "a pool made again larger than it was opened ahead is opened whole");
    }
    CHECK(!released_uncovered, "a heap opened in place released after its pages were left to the host's decommit (inplace_covers): "
          "%%d of %%d", released_uncovered, heaps_released);
    watch_releases = false;
    if (!fails) printf("ok: a pool opened in place never takes a page the game frees as it opens\n");
    fflush(stdout);
    return fails ? 1 : 0;
}
"""


def run(command, env=None):
    r = subprocess.run(command, capture_output=True, text=True, timeout=300, env=env)
    out = (r.stdout + r.stderr).strip()
    if out:
        print(out)
    return r.returncode


def wiring(fails):
    api = API.read_text(encoding="utf-8")
    if not re.search(r"int api_guest_imported\(uint64_t lo, uint64_t hi\) \{\s*if \(!inplace_covers\(lo, hi\)\) return 0;[^}]*return 1;\s*\}", api):
        fails.append("d3d_api.cpp: the host's guest_imported is inplace_covers")
    opens = sum(p.read_text(encoding="utf-8").count("OpenExistingHeapFromAddress1(") for p in sorted(D3D12.glob("*.cpp")))
    if opens != 1:
        fails.append("gpu/d3d12: heaps are opened from guest memory in open_pages alone (%d calls)" % opens)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    fails = []
    wiring(fails)
    src = MEMORY.read_text(encoding="utf-8")
    globals_ = between(src, "struct Opened {", "/// The pages of [p, p + n) that are only reserved")
    commit = block(src, "bool commit_reserved(uint8_t* p, uint64_t n) {")
    if "uint64_t not_committed(" in src:   # (open_pool's check of the pages it opened, where the source has it)
        commit += "\n" + block(src, "uint64_t not_committed(uint8_t* p, uint64_t n, uint8_t** first, DWORD* state) {")
    opening = "\n".join(block(src, marker) for marker in (
        "bool dev13_have() {", "const char* open_pages(uint64_t lo, uint64_t hi, Ref<ID3D12Heap>& heap, HRESULT* hr) {",
        "std::shared_ptr<Block> block_of(uint64_t lo, uint64_t hi) {", "const char* open_heap(Opened& o, HRESULT* hr) {", "void ahead_release(std::unique_ptr<Opened> o) {",
        "Opened* open_pool(uint64_t lo, uint64_t hi) {"))
    size = "if (hi - lo >= kBlock) return nullptr;"
    if opening.count(size) != 1:
        fails.append("block_of: a pool of a block's size or more has a heap of its own")
    opening = "static bool no_blocks = false;   // (the cases of a pool's own heap)\n" + opening.replace(size, "if (no_blocks || hi - lo >= kBlock) return nullptr;")
    code = HARNESS % {"globals": globals_, "commit": commit, "open": opening,
                      "covers": block(src, "bool inplace_covers(uint64_t lo, uint64_t hi) {")}
    static = ["-static"] if os.name == "nt" else ["-pthread"]   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
    with tempfile.TemporaryDirectory(prefix="d3d12-pool-open-") as temporary:
        folder = Path(temporary)
        (folder / "pool_open_test.cpp").write_text(code, encoding="utf-8")
        exe = folder / "d3d12_pool_open_test.exe"
        if run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter",
                "-I", str(ROOT / "gpu" / "vk"), "-I", str(D3D12), str(folder / "pool_open_test.cpp"), "-o", str(exe)] + static):
            fails.append("open_pool and inplace_covers do not build")
        else:
            if run([str(exe), "alone"]):   # (each pool a heap of its own)
                fails.append("a pool opened in place takes a page the game frees as it opens, or lets its pages go under its heap")
            if run([str(exe)]):
                fails.append("the small pools' shared heaps")
    for f in fails:
        print("FAIL: " + f)
    if not fails:
        print("ok: pools opened in place are covered from before their pages commit until their heap is released, and never "
              "kept with a hole")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
