"""The Direct3D 12 back end's live copies do not outlive a submit that recorded nothing: what the CPU writes after it is in the
home the next submit's work takes, and stays in guest memory when that home goes back (gpu/d3d12/d3d_draw.cpp, homes_collected).

A home taken with nothing to copy in asks for no command list (home_take). When its draw or dispatch was then left out and
nothing else opened a list, cmd_flush had no list to close, so no copy went back: the home was live in the next submit too, which
took it as it was, without the pages the CPU had written since (they are copied in as a home goes live). The work read the old
bytes, and a block of 256 bytes it changed went back whole (its changed words alone do now), the CPU's words in it as they were
before.

LiveRange, LiveSet, HomeHeap, Home, HomeSet, home_take, live_back, live_back_all, live_prepare, homes_collected and
memory_written_runs are cut out of their sources and run over buffers of bytes, a copy made as it is recorded. It checks:
  - the case above, its left-out work's view written or not: the next submit's work reads the CPU's word, and the word is still
    in guest memory after that work's block went back;
  - a counter cleared by the CPU between two passes of one submit: the second reads the clear, its home given up;
  - a list still open as writes are collected (a queue that goes on after a wait), or a mesh batch waiting: the live copies and
    what was written in them stay, and go back with the list.

    python -I -B gpu/d3d12/tests/test_d3d12_live_unsent.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import CutError, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"
MEMORY = ROOT / "gpu" / "d3d12" / "d3d_memory.cpp"
REPLAY = ROOT / "gpu" / "d3d12" / "d3d_replay.cpp"

HARNESS = r"""
#include <algorithm>
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <memory>
#include <utility>
#include <vector>

#define CHECK(c, ...) do { if (!(c)) { std::printf("FAIL: " __VA_ARGS__); std::printf("\n"); std::exit(1); } } while (0)

enum D3D12_RESOURCE_STATES : int {
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS = 0x8,
    D3D12_RESOURCE_STATE_COPY_DEST = 0x400,
    D3D12_RESOURCE_STATE_COPY_SOURCE = 0x800,
};
struct ID3D12Resource {
    std::vector<uint8_t> b;
};
struct ID3D12GraphicsCommandList {   // (a copy is made as it is recorded)
    void CopyBufferRegion(ID3D12Resource* dst, uint64_t at, ID3D12Resource* src, uint64_t from, uint64_t n) {
        std::memmove(dst->b.data() + at, src->b.data() + from, n);
    }
};

// ---- d3d_memory.cpp's page stamps
constexpr uint64_t kPageShift = 12, kChunkPages = 1u << 16, kRegionPages = 512, kPages = 1ull << 27;
std::vector<std::unique_ptr<uint32_t[]>> gen_chunks;
std::vector<uint32_t> region_gen, collected_pages;
uint32_t collected_gen = 0, gen_now = 1;
uint32_t memory_generation() { return gen_now; }
bool memory_watched() { return true; }

// ---- a program: one stage, its storage buffers' ranges
constexpr int kUav = 2;
namespace Shader {
struct StorageBufferDescriptor {
    uint64_t lo = 0, hi = 0;
    uint32_t count = 1;
    bool is_written = false;
};
struct Info {
    std::vector<StorageBufferDescriptor> storage_buffers_descriptors;
    bool uses_global_memory = false, stores_global_memory = false;
};
}  // namespace Shader
struct State {};
struct Stage {
    static constexpr uint16_t kNoReg = 0xFFFF;
    Shader::Info info;
    std::vector<uint16_t> ssbo_reg;
    uint32_t count[4]{};
};
struct Program {
    std::vector<Stage> stages, mesh_cs;
    uint64_t key = 0;
};
bool inplace_range(const State&, const Stage&, const Shader::StorageBufferDescriptor& d, uint32_t, uint64_t* lo, uint64_t* hi) {
    return *lo = d.lo, *hi = d.hi, true;
}

// ---- d3d_device.cpp's open list: cmd opens it, and a mesh batch waiting opens it as it is recorded (cmd, cmd_open)
struct {
    uint64_t signaled = 7;
} dev;
ID3D12GraphicsCommandList list_object;
bool list_is_open = false, mesh_batch_pending = false;
ID3D12GraphicsCommandList* cmd() { return mesh_batch_pending = false, list_is_open = true, &list_object; }
ID3D12GraphicsCommandList* cmd_open() {
    if (mesh_batch_pending) cmd();
    return list_is_open ? &list_object : nullptr;
}

// ---- the rest of it (stand-ins)
struct BarrierBatch {
    void add(ID3D12GraphicsCommandList* l, ID3D12Resource*, D3D12_RESOURCE_STATES) { CHECK(l, "a transition with no list"); }
    void send(ID3D12GraphicsCommandList*) {}
};
int live_mode() { return 1; }
bool mirrors_wanted() { return false; }
void mirrors_collected(uint32_t) {}
void leave_yield(uint64_t, uint64_t, bool = false) {}   // (RX_D3D12_BACK_LEAVE: test_d3d12_back_leave.py)
void leave_collected(uint32_t) {}
ID3D12Resource* back_mirror_of(ID3D12Resource*, uint64_t, uint64_t) { return nullptr; }   // (RX_D3D12_BACK_MIRROR: test_d3d12_back_mirror.py)
void homes_moved() {}
void mirror_syncs() {}
std::map<uint64_t, uint64_t> back_pages;
bool back_mirror_wanted() { return false; }
bool marked_in(const std::map<uint64_t, uint64_t>&, uint64_t, uint64_t) { return false; }
void mark_back(uint64_t, uint64_t) {}
void mark_view(const Stage&, const Shader::StorageBufferDescriptor&, uint32_t, uint64_t, uint64_t, uint64_t) {}
bool diag_aside(const char*) { return false; }
void logf(const char*, ...) {}
void diag_aside_end() {}
void list_copied() {}
int64_t live_back_bytes = 0, live_in_bytes = 0;
uint64_t home_frame = 0;
const Program* bounce_draw = nullptr;
int fresh_n = 0;
bool bounce_mesh = false;   // (RX_D3D12_MESH_BOUNCE: test_d3d12_mesh_bounce.py)
constexpr uint64_t kLo = 0x10000, kSize = 0x2000;
ID3D12Resource pool{std::vector<uint8_t>(kSize)}, home_vram{std::vector<uint8_t>(kSize)}, shadow{std::vector<uint8_t>(kSize)};
struct {
    ID3D12Resource* get() { return &home_vram; }
    explicit operator bool() const { return true; }
} home_buf;

@STRUCTS@
HomeSet homes;
LiveSet live;
bool homes_on() { return true; }
bool keep_homes = true;
bool homes_kept() { return keep_homes; }
ID3D12Resource* copy_buf(const LiveRange& r) { return static_cast<ID3D12Resource*>(r.buf); }
void shadow_copy(ID3D12GraphicsCommandList*, uint64_t at, uint64_t n) {
    std::copy_n(home_vram.b.begin() + (long)at, n, shadow.b.begin() + (long)at);
}
void back_diffs(ID3D12GraphicsCommandList* l, const std::vector<LiveRange>& out, std::vector<uint8_t>& diffed) {   // (back_diff.comp)
    CHECK(l, "back_diffs with no list");
    for (size_t i = 0; i < out.size(); i++) {
        const LiveRange& r = out[i];
        if (!r.dirty) continue;
        diffed[i] = 1;
        for (uint64_t b = 0; b < r.hi - r.lo; b += 256)
            if (std::memcmp(&home_vram.b[r.at + b], &shadow.b[r.at + b], 256)) {
                std::memcpy(&pool.b[r.pool_off + b], &home_vram.b[r.at + b], 256);
                std::memcpy(&shadow.b[r.at + b], &home_vram.b[r.at + b], 256);
            }
    }
}

ID3D12Resource upload;
uint8_t* ring_upload(uint64_t n, uint64_t, ID3D12Resource** buffer, uint64_t* offset) {
    upload.b.assign(n, 0xEE);
    return *buffer = &upload, *offset = 0, upload.b.data();
}
ID3D12Resource* inplace_buffer(uint64_t gpu, uint64_t* offset, uint64_t* avail) {
    return *offset = gpu - kLo, *avail = kSize - *offset, &pool;
}

// ---- cut from the sources
@CUT@

// ---- a submit's parts
void collect() { homes_collected(gen_now - 1); }   // (memory_collect_written, which stamped the pages: cpu_write)
void cpu_write(uint64_t at, uint32_t v) {
    std::memcpy(&pool.b[at - kLo], &v, 4);
    if (gen_chunks.empty()) gen_chunks.resize(kPages / kChunkPages), region_gen.assign(kPages / kRegionPages, 0);
    const uint64_t p = at >> 12;
    auto& c = gen_chunks[p / kChunkPages];
    if (!c) c.reset(new uint32_t[kChunkPages]());
    c[p % kChunkPages] = region_gen[p / kRegionPages] = ++gen_now;
}
void flush() {   // (cmd_flush: only an open list is closed, its live copies back first)
    if (!cmd_open()) return;
    live_back_all(&list_object);
    list_is_open = false, dev.signaled++;
}
uint32_t* view(uint64_t at, bool written) {   // (storage_view, inside a live copy)
    LiveRange* r = live.holding(at, at + 4);
    CHECK(r, "no live copy holds the view");
    r->dirty |= written;
    return reinterpret_cast<uint32_t*>(&home_vram.b[r->at + (at - r->lo)]);
}
uint32_t in_pool(uint64_t at) {
    uint32_t v;
    return std::memcpy(&v, &pool.b[at - kLo], 4), v;
}
void start(uint32_t word, uint32_t beside) {   // (a home of the pool's first page, not live, holding what the pool holds)
    live.v.clear(), homes = HomeSet{}, gen_chunks.clear(), region_gen.clear(), list_is_open = mesh_batch_pending = false;
    homes.heap.reset(kSize);
    std::fill(pool.b.begin(), pool.b.end(), 0);
    std::memcpy(&pool.b[0], &word, 4), std::memcpy(&pool.b[16], &beside, 4);
    home_vram.b = shadow.b = pool.b;
    Home* h = homes.make(kLo, kLo + 0x1000, &pool, 0, 0, dev.signaled);
    CHECK(h && h->at == 0, "the home");
    h->gen = gen_now;
}

int main() {
    State s;
    Program p;
    p.stages.resize(1);
    p.stages[0].info.storage_buffers_descriptors = {{kLo, kLo + 0x1000, 1, true}};
    p.stages[0].ssbo_reg = {0}, p.stages[0].count[kUav] = 1;

    for (const bool written : {false, true}) {   // (the left-out work's view: read, or written)
        start(1, 0x1111);
        collect();
        live_prepare(s, p, 0, 0);
        view(kLo, written);
        flush();   // (its work left out: nothing was recorded, no list is open)
        cpu_write(kLo + 16, 0x2222);
        collect();
        live_prepare(s, p, 0, 0);
        const uint32_t read = *view(kLo + 16, false);
        CHECK(read == 0x2222, "a submit after one that recorded nothing (its view %s) reads %#x where the CPU wrote 0x2222",
              written ? "written" : "read", read);
        *view(kLo, true) = 2, cmd();   // (the work of this one is recorded: it changes a word 16 bytes before the CPU's)
        flush();
        CHECK(in_pool(kLo) == 2, "the word the work stored is not in guest memory");
        CHECK(in_pool(kLo + 16) == 0x2222, "the CPU's word is %#x after the block beside it went back", in_pool(kLo + 16));
        CHECK(live.v.empty() && !homes.m[kLo].live, "a copy live after its list");
    }
    for (const bool batch : {false, true}) {   // (work recorded or waiting as the CPU's writes are collected)
        start(1, 0x1111);
        live_prepare(s, p, 0, 0);
        *view(kLo, true) = 3;
        if (batch) mesh_batch_pending = true;
        else cmd();
        cpu_write(kLo + 0x800, 5);
        collect();
        CHECK(live.v.size() == 1 && live.v[0].dirty, "a copy the open list's work wrote is dropped (%s)", batch ? "a batch" : "a list");
        flush();
        CHECK(in_pool(kLo) == 3, "what the open list's work wrote is not in guest memory");
        CHECK(in_pool(kLo + 0x800) == 5, "the CPU's word in a block no view changed is lost");
    }
    for (const bool is_live : {false, true}) {   // (a small clear of a counter between two passes of one submit)
        start(1, 0);
        collect();
        live_prepare(s, p, 0, 0);
        *view(kLo, true) = 7, cmd();   // (a pass counts to 7)
        if (!is_live) flush();         // (the list sent on the way: the home is not live as the clear comes)
        const uint64_t none = 0;
        homes_written_now(kLo, 8, &none);
        CHECK(!@NOW@ || in_pool(kLo) == 0, "the GPU does not write the clear after the copy back");
        std::memset(&pool.b[0], 0, 8);   // (the clear, on the CPU: no page stamped before the next submit)
        live_prepare(s, p, 0, 0);
        const LiveRange* r = live.holding(kLo, kLo + 4);
        uint32_t read = in_pool(kLo);
        if (r) std::memcpy(&read, &home_vram.b[r->at], 4);
        CHECK(read == 0, "a pass after a counter's clear reads %u (its copy %s as it came)", read, is_live ? "live" : "kept");
    }
    if (@KEEP@) {   // (RX_D3D12_BOUNCE_KEEP=0: what a list leaves in a home reaches no later one)
        keep_homes = false;
        start(1, 0);
        live_prepare(s, p, 0, 0);
        *view(kLo, true) = 7, cmd();
        flush();
        CHECK(in_pool(kLo) == 7 && homes.m.empty() && live.v.empty(), "a home is kept past its list with the switch off");
        CHECK(homes.heap.pending.size() == 1 && homes.heap.pending[0][0] == dev.signaled, "its room is free before the GPU passed its list");
        keep_homes = true;
    }
    std::printf("ok\n");
    return 0;
}
"""


def maybe(src, marker):
    """The block, or "" where the source has none (before the rule: homes_collected then calls none)"""
    try:
        return block(src, marker) + "\n"
    except CutError:
        return ""


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = parser.parse_args()
    src, mem = DRAW.read_text(encoding="utf-8"), MEMORY.read_text(encoding="utf-8")
    structs = "".join(block(src, "struct %s {" % n) + ";\n" for n in ("LiveRange", "LiveSet", "HomeHeap", "Home", "HomeSet"))
    cut = block(mem, "void memory_written_runs(uint64_t guest, uint64_t size, uint32_t gen, "
                     "std::vector<std::pair<uint64_t, uint64_t>>* runs) {") + "\n"
    for marker in ("void live_back(ID3D12GraphicsCommandList* l, std::vector<LiveRange>& out) {",
                   "void home_pages_in(ID3D12GraphicsCommandList* l, Home& h, const std::vector<std::pair<uint64_t, uint64_t>>& runs) {",
                   "LiveRange* home_take(ID3D12GraphicsCommandList* l, Home& h) {",
                   "void live_back_all(ID3D12GraphicsCommandList* l) {",
                   "void live_prepare(const State& s, const Program& p, uint64_t args, uint64_t args_n) {"):
        cut += block(src, marker) + "\n"
    cut += maybe(src, "void live_unsent_back() {") + block(src, "void homes_collected(uint32_t before) {") + "\n"
    cut += maybe(src, "void homes_written_now(uint64_t dst, uint64_t n, const void* bytes) {") or \
        "void homes_written_now(uint64_t, uint64_t, const void*) {}\n"
    ops = REPLAY.read_text(encoding="utf-8")
    for call, write in (("homes_written_now(c.addr + at, sizeof rec - at, rec + at / 8);",
                         "host->gpu_write(c.addr + at, rec + at / 8, sizeof rec - at);"),
                        ("homes_written_now(c->dst, c->size, words);", "fill_memory(c->dst, c->size, c->value);")):
        if not 0 <= ops.find(call) < ops.find(write):
            print("FAIL: the replay writes memory in the stream's order without giving up the homes over it first: " + write)
            return 1
    code = HARNESS.replace("@STRUCTS@", structs).replace("@CUT@", cut).replace("@KEEP@", "true" if "if (!homes_kept()) homes.drop(r.lo);" in src else "false").replace("@NOW@", "true" if "void homes_written_now(" in src else "false")
    flags = subprocess.CREATE_NO_WINDOW | subprocess.BELOW_NORMAL_PRIORITY_CLASS if os.name == "nt" else 0
    with tempfile.TemporaryDirectory(prefix="d3d12-live-unsent-") as temporary:
        source, exe = Path(temporary) / "test.cpp", Path(temporary) / "d3d12_live_unsent_test.exe"
        source.write_text(code, encoding="utf-8")
        steps = [[args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter",
                  "-Wno-missing-field-initializers", str(source), "-o", str(exe)]
                 + (["-static"] if os.name == "nt" else []),   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
                 [str(exe)]]
        for command in steps:
            r = subprocess.run(command, creationflags=flags, capture_output=True, text=True, encoding="utf-8", errors="replace",
                               timeout=180)
            if r.returncode:
                print((r.stdout + r.stderr).strip() or "%s exits %d" % (command[0], r.returncode))
                return 1
    print("ok: a live copy no list was opened for goes back before the CPU's next writes are taken; an open list's stays")
    return 0


if __name__ == "__main__":
    sys.exit(main())
