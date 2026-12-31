"""The Direct3D 12 back end opens the game's memory before the game has it, once, and never over pages the game may be writing.

Opening guest pages as a heap (OpenExistingHeapFromAddress1) reads the first byte of each 4 KB page and writes it back. What another
thread writes to that byte meanwhile is lost: a pointer at a page's start kept its old lowest byte, and the game crashed as an area
loaded, about one start in ten on an Arc B580 (docs/d3d12.md section 5.4). The heaps of the small pools' 2 MB blocks reached over the
game's own data beside the pools, and opened as it was made. With RX_D3D12_HEAP_ONCE the host tells the back end of the game's heap,
and of the pages it maps, before the game has them (host/rx_backend.c rx_guest_heap), and heap_open_whole opens them there.

heap_open_whole and what opens a pool are cut out of d3d_memory.cpp and run on test_d3d12_pool_open_race.py's made-up guest window, its
sizes made to fit in it (a part of 4 MB, 1 MB shared, 2 MB ahead). Every page a heap opens over is compared with the pages the game has
at that moment:
  - the heap opens once, in parts; a pool of any size in it, one across two parts' edge too, is a buffer in one of them and opens nothing;
  - a page freed in it is zeroed, not decommitted, from before it opens;
  - a small piece the game maps takes the reserved pages below it with it, and never a page the game has;
  - pieces mapped there next, and one given back and mapped again, open nothing;
  - a piece that reaches past what was opened opens over itself, and nothing else the game has;
  - memory that was refused, as Windows allows too little or it failed to open, is never opened later, by a pool in it or by the block
    of one beside it, until the game gave it back and it opened before the game had it again;
  - with less than 9 GB allowed past what is used the back end does not start (heap_once_fits, asked as the device is made);
  - switched off, and on another card, nothing is opened ahead, and a pool opens its own.
And the host's side, read from its source: the heap, address regions and mapped pages are told before the game has them.

    python -I -B gpu/d3d12/tests/test_d3d12_heap_once.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import re
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402
import test_d3d12_pool_open_race as race   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]

EXTRA = r"""
static bool card = true;
bool intel_gpu() { return card; }
int env_int(const char* name, int otherwise) {
    const char* e = getenv(name);
    return e && *e ? atoi(e) : otherwise;
}
static uint64_t budget_now = 1ull << 40, used_now = 0;
bool system_memory_use(uint64_t* used, uint64_t* budget) { return *used = used_now, *budget = budget_now, true; }
"""

CASES = r"""
constexpr uint64_t M = 1u << 20;
static bool has[kPages];   // (the pages the game has: it may write them at any moment)
static int over;           // (pages opened while the game had them)
static void give(uint64_t lo, uint64_t hi, bool yes) { std::fill(has + lo / kPage, has + hi / kPage, yes); }
/// host/hos_mem.c AllocateMemoryPages, address regions, SetMemoryHeapSize: committed, told to the renderer, then the game's
static bool game_maps(uint64_t lo, uint64_t hi, bool commits = true) {
    if (commits) commit(lo, hi);
    const bool r = heap_open_whole(lo, hi);
    give(lo, hi, true);
    return r;
}

int main(int argc, char**) {
    std::fill(page_state, page_state + kPages, (DWORD)MEM_RESERVE);
    watch_releases = true;
    on_heap = [](uint64_t lo, uint64_t hi) {
        for (uint64_t p = lo / kPage; p < hi / kPage; p++) over += has[p];
    };
    if (argc > 1) {   // (off: RX_D3D12_HEAP_ONCE=0, or a card it is not on for)
        card = getenv("RX_D3D12_HEAP_ONCE") != nullptr;
        budget_now = 1;
        CHECK(heap_once_fits(), "off, it starts whatever Windows allows");
        CHECK(!game_maps(0, 8 * M, false) && !opens, "off, nothing is opened ahead");
        const Opened* a = open_pool(1 * M, 1 * M + 0x1000);
        CHECK(a && opens == 1, "off, a pool opens its own");
        watch_releases = false;
        return fails ? 1 : 0;
    }
    {
        budget_now = 4 * M;
        CHECK(!game_maps(0, 8 * M, false) && !opens, "a heap past what Windows lets the process hold is not opened");
        CHECK(!open_pool(1 * M, 1 * M + 0x1000) && !open_pool(2 * M, 7 * M) && !opens, "a pool in it opens nothing later: the game writes there");
        give(0, 8 * M, false);
        budget_now = 9ull << 30;
        CHECK(heap_once_fits(), "9 GB allowed: it starts");
        used_now = 1;
        CHECK(!heap_once_fits(), "what is used already counts: it does not start");
        used_now = 0, budget_now--;
        CHECK(!heap_once_fits(), "less: it does not start");
        budget_now = 1ull << 40;
    }
    {   // refused in two pieces, the second right below the first; a pool beside them, in the same 2 MB
        budget_now = 0;
        CHECK(!game_maps(9 * M + 0x80000, 10 * M) && !game_maps(9 * M, 9 * M + 0x80000) && !opens, "pieces that do not fit are not opened");
        CHECK(whole_refused.size() == 2, "one range for both, beside the heap's (%%zu)", whole_refused.size());
        on_heap = [](uint64_t lo, uint64_t hi) { CHECK(hi <= 9 * M || lo >= 10 * M, "a heap opened over refused memory"); };
        const Opened* beside = open_pool(8 * M + 0x80000, 8 * M + 0x90000);
        CHECK(beside && !beside->block && opens == 1, "a pool beside them has a heap of its own, not their block's");
        CHECK(!open_pool(9 * M - 0x10000, 9 * M + 0x10000) && opens == 1, "one that reaches into them has none");
        close(const_cast<Opened*>(beside));
        on_heap = [](uint64_t lo, uint64_t hi) {
            for (uint64_t p = lo / kPage; p < hi / kPage; p++) over += has[p];
        };
        give(8 * M, 10 * M, false), std::fill(page_state + 8 * M / kPage, page_state + 10 * M / kPage, (DWORD)MEM_RESERVE);
        whole_refused.clear();
        refused_add(0, 8 * M);
        opens = 0;
        budget_now = 1ull << 40;
    }
    {   // the heap, [0, 8 MB): parts of 4 MB that share 1 MB: 0-4, 3-7, 6-8
        on_open = [](int n) { if (n == 1) game_frees(2 * M, 2 * M + kPage); };
        CHECK(game_maps(0, 8 * M, false) && opens == 3 && !over, "the heap opens in parts, before the game has it (%%d)", opens);
        CHECK(zeroed == 1 && page_state[2 * M / kPage] == MEM_COMMIT, "a page freed as the heap opens is zeroed, not decommitted");
        on_open = nullptr;
        const Opened* small = open_pool(1 * M + 0x3000, 1 * M + 0x5000);
        const Opened* large = open_pool(4 * M, 4 * M + 5 * M / 2);
        const Opened* edge = open_pool(4 * M - 0x80000, 4 * M + 0x40000);
        CHECK(small && large && edge && opens == 3, "a pool in the heap opens nothing (%%d heaps)", opens);
        CHECK(small->block && large->block && edge->block && small->buf->lo == small->lo && large->buf->lo == large->lo &&
              edge->buf->lo == edge->lo, "each is a buffer where its pages are");
        game_frees(5 * M, 5 * M + kPage);
        CHECK(page_state[5 * M / kPage] == MEM_COMMIT, "a page freed in the heap is zeroed, not decommitted");
        const int before = heaps_released;
        close(const_cast<Opened*>(small)), close(const_cast<Opened*>(large)), close(const_cast<Opened*>(edge));
        CHECK(heaps_released == before, "the heap stays with no pool in it");
    }
    {   // pieces mapped from the top down
        const int n = opens;
        commit(12 * M + 0x40000, 12 * M + 0x50000), give(12 * M + 0x40000, 12 * M + 0x50000, true);   // (the game's already)
        CHECK(game_maps(14 * M - 0x10000, 14 * M) && opens == n + 1 && !over, "a piece takes what nothing has below it, and no page the game has");
        CHECK(game_maps(14 * M - 0x30000, 14 * M - 0x10000) && opens == n + 1, "the next piece below is open already");
        const Opened* p = open_pool(14 * M - 0x18000, 14 * M - 0x8000);
        CHECK(p && opens == n + 1, "a pool over both opens nothing");
        game_frees(14 * M - 0x30000, 14 * M - 0x10000), give(14 * M - 0x30000, 14 * M - 0x10000, false);
        CHECK(game_maps(14 * M - 0x30000, 14 * M - 0x10000) && opens == n + 1, "pages given back and mapped again are open still");
        CHECK(game_maps(12 * M + 0x50000, 14 * M - 0x30000) && !over, "a larger piece, down to the game's own page");
        CHECK(game_maps(11 * M, 12 * M + 0x40000) && !over, "and past it");
    }
    {   // unaligned to 64 KB, as the host commits them
        CHECK(game_maps(10 * M + 0x3000, 10 * M + 0x5000) && !over, "a piece smaller than 64 KB");
        const int n = opens;
        CHECK(open_pool(10 * M + 0x3000, 10 * M + 0x5000) && opens == n, "its pool opens nothing");
    }
    CHECK(!over, "%%d pages were opened while the game had them: a byte it writes then is lost", over);
    const int kept = heaps_released;
    heap_close_whole();
    CHECK(heaps_released > kept && !released_uncovered, "given up as the back end does not start, its pages covered to the end");
    const int n = opens;
    CHECK(!game_maps(8 * M, 9 * M) && opens == n, "and what the game maps from there on, beside the Vulkan back end, is not opened");
    watch_releases = false;
    if (!fails) printf("ok: the game's memory opens before the game has it, and never again\n");
    return fails ? 1 : 0;
}
"""


def host_side(fails):
    """The host tells of the memory before the game has it, and once the back end is there"""
    mem = (ROOT / "host" / "hos_mem.c").read_text(encoding="utf-8")
    svc = (ROOT / "host" / "hos_svc.c").read_text(encoding="utf-8")
    rx = (ROOT / "host" / "rx_backend.c").read_text(encoding="utf-8")

    def order(text, what, *marks):
        at = -1
        for m in marks:
            at = text.find(m, at + 1)
            if at < 0:
                fails.append("%s: %r is not there, or not in its order" % (what, m))
                return

    order(block(mem, "HLE(_ZN2nn2os17SetMemoryHeapSizeEm) {"), "SetMemoryHeapSize", "rx_guest_heap(HOS_HEAP_BASE + hos_heap_size",
          "hos_heap_size = size;", "RET(0);")
    pages = block(mem, "HLE(_ZN2nn2os19AllocateMemoryPagesEmm) {")
    order(pages[pages.index("above 4 GB"):], "AllocateMemoryPages", "hos_commit(a, n);", "rx_guest_heap(a, a + n);", "RET(0);")
    order(mem[mem.index("if (boot_output) return found;"):], "an address region", "hos_commit(found, size);",
          "rx_guest_heap(found, found + size);", "return found;")
    order(svc[svc.index("case 0x01:"):], "SetHeapSize", "rx_guest_heap(HOS_HEAP_BASE + hos_heap_size", "hos_heap_size = c->x[1];")
    order(svc[svc.index("case 0x2C:"):], "MapPhysicalMemory", "hos_commit(", "rx_guest_heap(", "c->x[0] = R_OK;")
    order(block(rx, "int rx_start(void *hwnd) {"), "rx_start", 'load_vulkan("longshot_d3d12.dll")', '"lsvk_guest_heap"',
          "InterlockedExchange(&guest_heap_known, 1);", "d->start(hwnd)")
    api = (ROOT / "gpu" / "d3d12" / "d3d_api.cpp").read_text(encoding="utf-8")
    if not re.search(r"void lsvk_guest_heap\(uint64_t lo, uint64_t hi\) \{ d3d::heap_open_whole\(lo, hi\); \}", api):
        fails.append("d3d_api.cpp: lsvk_guest_heap opens it")
    device = (ROOT / "gpu" / "d3d12" / "d3d_device.cpp").read_text(encoding="utf-8")
    order(device[device.index("device_lacks(dev.caps.binding_tier"):], "device_create", "if (!heap_once_fits()) {",
          "start_refused = LS_RENDERER_LOW_MEMORY;", "return false;", "return true;")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    fails = []
    host_side(fails)
    src = race.MEMORY.read_text(encoding="utf-8")
    cut = [block(src, m) for m in (
        "bool dev13_have() {", "const char* open_pages(uint64_t lo, uint64_t hi, Ref<ID3D12Heap>& heap, HRESULT* hr) {",
        "std::shared_ptr<Block> block_of(uint64_t lo, uint64_t hi) {", "const char* open_heap(Opened& o, HRESULT* hr) {",
        "void ahead_release(std::unique_ptr<Opened> o) {", "Opened* open_pool(uint64_t lo, uint64_t hi) {")]
    whole = block(src, "bool heap_open_whole(uint64_t lo, uint64_t hi) {")
    for real, small in (("kMost = 4032ull << 20", "kMost = 4ull << 20"), ("kShared = 512ull << 20", "kShared = 1ull << 20"),
                        ("kAhead = 128ull << 20", "kAhead = 2ull << 20")):
        if whole.count(real) != 1:
            fails.append("heap_open_whole: %s" % real)
        whole = whole.replace(real, small)
    harness = race.HARNESS[:race.HARNESS.index("/// The small pools' shared heaps")]
    harness = harness.replace("static int opens, heaps;", "static int opens, heaps;\nstatic std::function<void(uint64_t, uint64_t)> on_heap;")
    harness = harness.replace("        *out = h;\n        return S_OK;\n    }\n};\nstatic bool placed_fails;",
                              "        if (on_heap) on_heap(h->lo, h->hi);\n        *out = h;\n        return S_OK;\n    }\n};\nstatic bool placed_fails;")
    harness = harness.replace("%(globals)s", EXTRA.replace("%", "%%") + "%(globals)s")
    commit = block(src, "bool commit_reserved(uint8_t* p, uint64_t n) {") + "\n" + \
        block(src, "uint64_t not_committed(uint8_t* p, uint64_t n, uint8_t** first, DWORD* state) {")
    code = (harness + CASES) % {
        "globals": between(src, "struct Opened {", "/// The pages of [p, p + n) that are only reserved"), "commit": commit,
        "open": "\n".join(cut),
        "covers": block(src, "bool inplace_covers(uint64_t lo, uint64_t hi) {") + "\n" + block(src, "bool heap_once() {") + "\n" +
        block(src, "bool heap_once_fits() {") + "\n" + whole + "\n" + block(src, "void heap_close_whole() {")}
    static = ["-static"] if os.name == "nt" else ["-pthread"]   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
    with tempfile.TemporaryDirectory(prefix="d3d12-heap-once-") as temporary:
        folder = Path(temporary)
        (folder / "heap_once_test.cpp").write_text(code, encoding="utf-8")
        exe = folder / "heap_once_test.exe"
        if race.run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter",
                     "-I", str(ROOT / "gpu" / "vk"), "-I", str(race.D3D12), str(folder / "heap_once_test.cpp"), "-o", str(exe)] + static):
            fails.append("heap_open_whole does not build")
        else:
            os.environ.pop("RX_D3D12_HEAP_ONCE", None)
            if race.run([str(exe)]):
                fails.append("the game's memory opened once")
            if race.run([str(exe), "off"]):
                fails.append("on a card it is not on for")
            os.environ["RX_D3D12_HEAP_ONCE"] = "0"
            if race.run([str(exe), "off"]):
                fails.append("RX_D3D12_HEAP_ONCE=0")
    for f in fails:
        print("FAIL: " + f)
    if not fails:
        print("ok: the game's memory is opened once, before the game has it")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
