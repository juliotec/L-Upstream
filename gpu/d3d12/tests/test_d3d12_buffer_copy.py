"""A buffer copy of the op stream is made where the stream has it (gpu/d3d12/d3d_draw.cpp copy_b2b, d3d_replay.cpp NOP_COPY_B2B).

It was a note for the retire thread, which read the source from guest memory once the GPU had passed the submit: by then the
game may have written the next frame's bytes there, and a draw later in the same submit still read the old destination.
  - copy_b2b and late_write_over are cut out of the source and run on made-up pools, whose copies are made when the made-up
    list runs, after the game wrote the source again:
      a source the CPU writes is copied as the replay saw it; one GPU work writes, as the GPU finds it; both before the draw
      after them on the list; inside one pool too, one range over the other either way, in parts;
      the destination is read in place from then on, and the homes over it are given up;
      a side outside the pools opened in place records nothing, and is made by the CPU in its place;
  - a write still to make from the CPU over either side keeps the copy on the CPU, after it; the copies made on the GPU do not;
  - the replay shows the copied bytes to the uniforms it reads on the CPU, and marks the pages written once the GPU passed:
    touch_memory, run with the host's own hos_mark_written, sets the soft marks a texture's upload looks at.

    python -I -B gpu/d3d12/tests/test_d3d12_buffer_copy.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
ROOT = Path(__file__).resolve().parents[3]
DRAW, REPLAY = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp", ROOT / "gpu" / "d3d12" / "d3d_replay.cpp"
HOST = ROOT / "host" / "hos_mem.c"
COPY = "bool copy_b2b(uint64_t dst, uint64_t src, uint64_t n, std::vector<uint8_t>* bytes) {"
LATE = "bool late_write_over(uint64_t lo, uint64_t n, bool updates) {"

HARNESS = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <vector>

enum D3D12_RESOURCE_STATES { COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS };
struct ID3D12Resource { std::vector<uint8_t> m; D3D12_RESOURCE_STATES state = COMMON; bool upload = false; };
static int bad;
#define CHECK(x) ((x) ? (void)0 : (void)(bad = 1, std::printf("not so, line %d: %s\n", __LINE__, #x)))
struct ID3D12GraphicsCommandList {
    std::vector<std::function<void()>> ops;
    void CopyBufferRegion(ID3D12Resource* to, uint64_t t, ID3D12Resource* from, uint64_t f, uint64_t n) {
        CHECK(to->state == D3D12_RESOURCE_STATE_COPY_DEST);
        CHECK(from->upload || from->state == D3D12_RESOURCE_STATE_COPY_SOURCE);
        CHECK(to != from && t + n <= to->m.size() && f + n <= from->m.size());
        ops.push_back([=] { std::memcpy(&to->m[t], &from->m[f], n); });
    }
    void run() { for (auto& f : ops) f(); ops.clear(); }
};
struct BarrierBatch {
    void add(ID3D12GraphicsCommandList*, ID3D12Resource* r, D3D12_RESOURCE_STATES to) { CHECK(!r->upload); r->state = to; }
    void send(ID3D12GraphicsCommandList*) {}
};
template <class T> struct Ref { T* p; T* get() const { return p; } };

// (guest memory: two pools of 64 KB at 0x10000 and 0x20000 opened in place, nothing else)
static ID3D12Resource pool[2], ring, scratch;
static Ref<ID3D12Resource> upload_buf{&ring};
static ID3D12GraphicsCommandList list;
static std::vector<std::pair<uint64_t, uint64_t>> gpu_written, marked;
static uint64_t ring_at;
static bool ring_full;
static ID3D12Resource* inplace_buffer(uint64_t gpu, uint64_t* at, uint64_t* avail) {
    if (gpu < 0x10000 || gpu >= 0x30000) return nullptr;
    *at = gpu & 0xffff, *avail = 0x10000 - *at;
    return &pool[gpu >= 0x20000];
}
static ID3D12GraphicsCommandList* cmd() { return &list; }
static int went_back;
static void live_back_all(ID3D12GraphicsCommandList*) { went_back++; }
static bool mirrors_wanted() { return true; }
static void leave_yield(uint64_t, uint64_t, bool = false) {}   // (RX_D3D12_BACK_LEAVE: test_d3d12_back_leave.py)
static void direct_mark(uint64_t, uint64_t) {}   // (RX_D3D12_BACK_MIRROR: test_d3d12_back_mirror.py)
static bool gpu_wrote(uint64_t lo, uint64_t hi) {
    for (auto [a, b] : gpu_written) if (a < hi && lo < b) return true;
    return false;
}
static uint8_t* ring_upload(uint64_t n, uint64_t, ID3D12Resource** b, uint64_t* at) {
    if (ring_full) return nullptr;
    *b = &ring, *at = ring_at, ring_at += n;
    return &ring.m[*at];
}
static uint8_t* guest(uint64_t gpu) { return &pool[gpu >= 0x20000].m[gpu & 0xffff]; }
static void ub_read(uint64_t gpu, void* out, size_t n) { std::memcpy(out, guest(gpu), n); }
static struct Homes {
    std::vector<uint64_t> over(uint64_t lo, uint64_t) { return {lo}; }
    void drop(uint64_t lo) { dropped = lo; }
    uint64_t dropped = 0;
} homes;
static void list_copied() {}
static uint64_t mirror_mark(uint64_t lo, uint64_t hi) { return marked.push_back({lo, hi}), gpu_written.push_back({lo, hi}), 0; }
static int64_t b2b_now, b2b_in_place, b2b_cpu;
constexpr uint64_t kB2bNow = 0x8000, kB2bBetween = 256;
static ID3D12Resource* b2b_scratch() { return &scratch; }
@@COPY@@
@@DEFERRED@@
static std::mutex retire_mu;
static std::deque<std::unique_ptr<Retire>> retire_q;
static std::vector<std::unique_ptr<Retire>> retire_open;
static const Retire* retiring;
@@LATE@@

// (the host's soft marks, a byte a page and a summary byte a group, set by its own hos_mark_written: what every upload looks at.
// Guest memory at GPU address 0x100000, 64 pages; its eighth page is not mapped)
constexpr uintptr_t HOS_GUEST_SPACE = 64 * 4096, A64_DIRTY_PAGES = 64, A64_DIRTY_SUM_SHIFT = 4, A64_DIRTY_SUMS = 4;
alignas(4096) static uint8_t A64_MEM[HOS_GUEST_SPACE];
static uint8_t A64_DIRTY[A64_DIRTY_PAGES + A64_DIRTY_SUMS];
@@MARK@@
struct Host {
    uint8_t* (*gpu_ptr)(uint64_t gpu, uint64_t* avail);
    void (*mark_written)(const void* p, uint64_t n);
};
static uint8_t* host_ptr(uint64_t gpu, uint64_t* avail) {
    const uint64_t at = gpu - 0x100000, hole = 8 * 4096;
    if (gpu < 0x100000 || at >= HOS_GUEST_SPACE || (at >= hole && at < hole + 4096)) return *avail = 0, nullptr;
    *avail = (at < hole ? hole : HOS_GUEST_SPACE) - at;
    return A64_MEM + at;
}
static const Host host_table{host_ptr, [](const void* p, uint64_t n) { hos_mark_written(p, (size_t)n); }};
static const Host* host = &host_table;
@@TOUCH@@
static void marks() {
    const auto pages = [] {
        std::vector<int> out;
        for (int i = 0; i < (int)A64_DIRTY_PAGES; i++) if (A64_DIRTY[i]) out.push_back(i);
        std::memset(A64_DIRTY, 0, sizeof A64_DIRTY);
        return out;
    };
    touch_memory(0x100000 + 2 * 4096 + 100, 4096);      // (over a page's end: both pages)
    CHECK(A64_DIRTY[A64_DIRTY_PAGES] && (pages() == std::vector<int>{2, 3}));
    touch_memory(0x100000 + 7 * 4096 + 4000, 2 * 4096);  // (across the hole: what is mapped, either side)
    CHECK((pages() == std::vector<int>{7, 9}));
    touch_memory(0x100000 + 5 * 4096, 4096);             // (one page to its end, not the next)
    CHECK(pages() == std::vector<int>{5});
    touch_memory(0x100000 + 5 * 4096, 0);
    CHECK(pages().empty());
}

static void fill() {
    for (int i = 0; i < 0x10000; i++) pool[0].m[i] = (uint8_t)(i * 7 + (i >> 8)), pool[1].m[i] = 0;
}
int main() {
    for (auto& p : pool) p.m.resize(0x10000);
    ring.m.resize(1 << 20), ring.upload = true, scratch.m.resize(kB2bBetween);
    std::vector<uint8_t> bytes, want, seen(300);
    // (the CPU's source, written again before the GPU comes to the copy; a draw after it on the list reads the destination)
    fill();
    want.assign(guest(0x10100), guest(0x10100) + 300);
    CHECK(copy_b2b(0x20040, 0x10100, 300, &bytes) && bytes == want && b2b_now == 1 && went_back == 1);
    list.ops.push_back([&] { std::memcpy(seen.data(), guest(0x20040), 300); });
    std::memset(guest(0x10100), 0xee, 300);
    list.run();
    CHECK(seen == want);
    CHECK(marked.size() == 1 && marked[0].first == 0x20040 && marked[0].second == 0x20040 + 300 && homes.dropped == 0x20040);
    CHECK(pool[1].state == D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    // (GPU work's source: what the list wrote there before the copy)
    fill();
    gpu_written = {{0x10000, 0x11000}};
    list.ops.push_back([] { std::memset(guest(0x10100), 0x55, 300); });
    CHECK(copy_b2b(0x20040, 0x10100, 300, &bytes) && bytes.empty() && b2b_in_place == 1);
    list.run();
    CHECK(*guest(0x20040) == 0x55 && *guest(0x20040 + 299) == 0x55 && *guest(0x20040 + 300) == 0);
    // (inside one pool, over itself, in more parts than one)
    for (const uint64_t to : {0x10180u, 0x10080u, 0x14000u}) {
        fill();
        gpu_written = {{0x10000, 0x20000}};
        want.assign(guest(0x10100), guest(0x10100) + 1000);
        CHECK(copy_b2b(to, 0x10100, 1000, &bytes));
        list.run();
        CHECK(!std::memcmp(guest(to), want.data(), 1000));
    }
    // (no room in the ring: in place, not left out; outside the pools: the CPU's)
    fill(), gpu_written.clear(), ring_full = true;
    CHECK(copy_b2b(0x20040, 0x10100, 300, &bytes) && bytes.empty());
    list.run();
    const int64_t cpu = b2b_cpu;
    CHECK(!copy_b2b(0x40000, 0x10100, 300, &bytes) && !copy_b2b(0x20040, 0x40000, 300, &bytes) && b2b_cpu == cpu + 2);
    CHECK(!copy_b2b(0x2ff00, 0x10100, 300, &bytes) && bytes.empty() && list.ops.empty());

    // (the CPU's late writes)
    retire_q.push_back(std::make_unique<Retire>());
    auto& ops = retire_q.back()->ops;
    ops.push_back({Deferred::copied, 0, 0x100, 64, nullptr});
    CHECK(!late_write_over(0x100, 64, true));
    ops.push_back({Deferred::write, 0, 0x200, 64, nullptr});
    CHECK(!late_write_over(0x200, 64, false) && late_write_over(0x200, 64, true) && !late_write_over(0x240, 64, true));
    ops.push_back({Deferred::write32, 7, 0x300, 0x1000, nullptr});
    CHECK(late_write_over(0x2fd, 4, false) && !late_write_over(0x304, 4, false));
    retire_open.push_back(std::make_unique<Retire>());   // (a submit still being replayed)
    retire_open.back()->ops.push_back({Deferred::fill, 0, 0x6000, 16, nullptr});
    CHECK(late_write_over(0x600f, 4, false) && !late_write_over(0x6010, 4, false));
    Retire now;
    now.ops.push_back({Deferred::fill, 0, 0x5000, 16, nullptr});
    retiring = &now;
    CHECK(late_write_over(0x5008, 4, false));
    marks();
    return bad;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    draw, replay, fails = DRAW.read_text(encoding="utf-8"), REPLAY.read_text(encoding="utf-8"), []
    if COPY not in draw or LATE not in replay:
        print("FAIL: a buffer copy waits for the retire thread, which reads its source after the GPU passed the submit")
        return 1
    case = between(replay, "    case NOP_COPY_B2B:", "    case NOP_UPDATE_UB:")
    for what, piece in (("behind the CPU's late writes", "!late_write_over(c->src, c->size, false) && !late_write_over(c->dst, c->size, true) &&"),
                        ("its bytes shown to the CPU's reads", "ub_update(p.value, c->dst, bytes.size(), bytes.data());"),
                        ("its pages marked once the GPU passed", "p.retire->ops.push_back({Deferred::copied,"),
                        ("the CPU's otherwise, at its place (copy_now)", "copy_now(*p.retire, c->dst, c->src, c->size);")):
        if piece not in case:
            fails.append("NOP_COPY_B2B: not " + what)
    if "case Deferred::copied: touch_memory(d.dst, d.size); break;" not in replay:
        fails.append("apply: the pages a GPU copy wrote are not marked written")
    code = HARNESS.replace("@@TOUCH@@", block(replay, "void touch_memory(uint64_t dst, uint64_t size) {"))
    mark = block(HOST.read_text(encoding="utf-8"), "void hos_mark_written(const void *p, size_t n) {")
    code = code.replace("@@MARK@@", mark)
    code = code.replace("@@COPY@@", block(draw, COPY)).replace("@@LATE@@", block(replay, LATE))
    code = code.replace("@@DEFERRED@@", between(replay, "struct Deferred {", "struct Pending {"))
    with tempfile.TemporaryDirectory(prefix="d3d12-buffer-copy-") as temporary:
        at, exe = Path(temporary) / "copy.cpp", Path(temporary) / "copy.exe"
        at.write_text(code, encoding="utf-8")
        static = ["-static"] if os.name == "nt" else []   # (llvm-mingw's C++ runtime is a DLL off PATH)
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", str(at), "-o", str(exe)] + static, capture_output=True, text=True,
                           timeout=600)
        if r.returncode:
            print(r.stderr[:3000])
            fails.append("copy_b2b does not build")
        else:
            r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
            if r.returncode:
                fails.append("the wrong bytes: " + r.stdout.strip())
    for f in fails:
        print("FAIL: " + f)
    if fails:
        return 1
    print("PASS: buffer copies are made on the GPU in the stream's order, from the CPU's bytes as the replay came to them")
    return 0


if __name__ == "__main__":
    sys.exit(main())
