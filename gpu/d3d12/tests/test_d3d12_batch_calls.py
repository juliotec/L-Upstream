"""Batch descriptor copies (ViewCopyScope / ViewCopyBatch) and buffer state barriers (BarrierBatch).

1. gpu/d3d12/d3d_recorder.h + d3d_draw.cpp: stage_tables() and program_tables() wrap single-descriptor CBV/SRV/UAV
   copies inside ViewCopyScope, batching them into ID3D12Device::CopyDescriptors instead of emitting one
   CopyDescriptorsSimple(1, ...) recorder packet per view. When a cache slot holding a queued source handle is
   overwritten mid-scope (view_cbv / view_srv / view_uav), flush_if_src() flushes pending copies first so earlier
   destinations keep the old descriptor value.
2. gpu/d3d12/d3d_draw.cpp: BarrierBatch coalesces multiple buffer_transition() barriers (in draw_one geometry pools,
   live_back, home_pages_in, dispatch_args_from) into a single ID3D12GraphicsCommandList::ResourceBarrier call.

    python -I -B gpu/d3d12/tests/test_d3d12_batch_calls.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
REC_H = ROOT / "gpu" / "d3d12" / "d3d_recorder.h"
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"

HARNESS = r"""
#include <algorithm>
#include <array>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <random>
#include <unordered_map>
#include <vector>

namespace d3d {

using UINT = unsigned int;
using UINT64 = unsigned long long;
using SIZE_T = size_t;

struct D3D12_CPU_DESCRIPTOR_HANDLE { UINT64 ptr = 0; };
enum D3D12_DESCRIPTOR_HEAP_TYPE { D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV = 0 };
using D3D12_RESOURCE_STATES = int;
enum : int {
    D3D12_RESOURCE_STATE_COMMON = 0,
    D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER = 0x1,
    D3D12_RESOURCE_STATE_INDEX_BUFFER = 0x2,
    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE = 0x40,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE = 0x80,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS = 0x8,
    D3D12_RESOURCE_STATE_COPY_DEST = 0x400,
    D3D12_RESOURCE_STATE_COPY_SOURCE = 0x800,
};
enum { D3D12_RESOURCE_BARRIER_TYPE_TRANSITION = 0 };
constexpr UINT D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES = ~0u;
struct D3D12_CONSTANT_BUFFER_VIEW_DESC { UINT64 BufferLocation = 0; UINT SizeInBytes = 0; };
struct D3D12_SHADER_RESOURCE_VIEW_DESC { int Format = 0; };
struct D3D12_UNORDERED_ACCESS_VIEW_DESC { int Format = 0; };
struct D3D12_RENDER_TARGET_VIEW_DESC { int Format = 0; };
struct D3D12_DEPTH_STENCIL_VIEW_DESC { int Format = 0; };
struct D3D12_SAMPLER_DESC { int Filter = 0; };

struct ID3D12Resource {
    void AddRef() {}
    void Release() {}
};

struct D3D12_RESOURCE_TRANSITION_BARRIER {
    ID3D12Resource* pResource = nullptr;
    UINT Subresource = 0;
    D3D12_RESOURCE_STATES StateBefore = D3D12_RESOURCE_STATE_COMMON;
    D3D12_RESOURCE_STATES StateAfter = D3D12_RESOURCE_STATE_COMMON;
};
struct D3D12_RESOURCE_BARRIER {
    int Type = 0;
    D3D12_RESOURCE_TRANSITION_BARRIER Transition{};
};

// Mock descriptor heap slots indexed by handle.ptr
std::array<uint64_t, 512> heap_values{};
int copy_calls = 0;
int copy_descs_total = 0;

struct ID3D12Device {
    void CreateConstantBufferView(const D3D12_CONSTANT_BUFFER_VIEW_DESC* d, D3D12_CPU_DESCRIPTOR_HANDLE h) {
        heap_values[h.ptr] = d ? d->BufferLocation : 0;
    }
    void CreateShaderResourceView(ID3D12Resource*, const D3D12_SHADER_RESOURCE_VIEW_DESC* d, D3D12_CPU_DESCRIPTOR_HANDLE h) {
        heap_values[h.ptr] = d ? (uint64_t)d->Format : 0;
    }
    void CreateUnorderedAccessView(ID3D12Resource*, ID3D12Resource*, const D3D12_UNORDERED_ACCESS_VIEW_DESC* d,
                                   D3D12_CPU_DESCRIPTOR_HANDLE h) {
        heap_values[h.ptr] = d ? (uint64_t)d->Format : 0;
    }
    void CreateRenderTargetView(ID3D12Resource*, const D3D12_RENDER_TARGET_VIEW_DESC*, D3D12_CPU_DESCRIPTOR_HANDLE) {}
    void CreateDepthStencilView(ID3D12Resource*, const D3D12_DEPTH_STENCIL_VIEW_DESC*, D3D12_CPU_DESCRIPTOR_HANDLE) {}
    void CreateSampler(const D3D12_SAMPLER_DESC*, D3D12_CPU_DESCRIPTOR_HANDLE) {}
    void CopyDescriptorsSimple(UINT n, D3D12_CPU_DESCRIPTOR_HANDLE dst, D3D12_CPU_DESCRIPTOR_HANDLE src,
                               D3D12_DESCRIPTOR_HEAP_TYPE) {
        copy_calls++;
        copy_descs_total += (int)n;
        for (UINT i = 0; i < n; i++) heap_values[dst.ptr + i] = heap_values[src.ptr + i];
    }
    void CopyDescriptors(UINT nd, const D3D12_CPU_DESCRIPTOR_HANDLE* d, const UINT* ds, UINT ns,
                         const D3D12_CPU_DESCRIPTOR_HANDLE* s, const UINT* ss, D3D12_DESCRIPTOR_HEAP_TYPE) {
        copy_calls++;
        copy_descs_total += (int)nd;
        if (nd != ns || ds != nullptr || ss != nullptr) return;
        for (UINT i = 0; i < nd; i++) heap_values[d[i].ptr] = heap_values[s[i].ptr];
    }
} dev_obj;

struct {
    struct DevWrap { ID3D12Device* get() { return &dev_obj; } } dev;
} dev;

namespace rec {
struct Producer { bool on = false; } prod;
struct Pack {
    explicit Pack(size_t) {}
    template <class T> const T* put(const T* src, size_t) { return src; }
    template <class F> void call(const F& f) { f(); }
};
}  // namespace rec

%(views)s

uint64_t flushes = 1;
enum { kBarrierBuffer, kBarrierGeoStorage, kBarrierUav };
void count_barriers(int, int64_t) {}
void live_source(uint64_t, uint64_t, ID3D12Resource**, uint64_t*) {}
struct ID3D12GraphicsCommandList {
    int calls = 0;
    UINT last_count = 0;
    void ResourceBarrier(UINT n, const D3D12_RESOURCE_BARRIER*) {
        calls++;
        last_count = n;
    }
} list_obj;

std::atomic<int> memos_now{127};   // (RX_D3D12_MEMOS: 64 NodeSlots)
%(buffer_use)s
%(pool_closed)s

}  // namespace d3d

int main() {
    using namespace d3d;
    // 1. Batch 10 single-descriptor copies inside ViewCopyScope, then overwrite slot 1 mid-batch (hash collision!)
    copy_calls = copy_descs_total = 0;
    {
        ViewCopyScope scope;
        for (UINT i = 0; i < 10; i++) {
            D3D12_CONSTANT_BUFFER_VIEW_DESC c{0x1000ull + i, 256};
            const D3D12_CPU_DESCRIPTOR_HANDLE slot{10 + i};
            view_cbv(&c, slot);
            view_copy(1, D3D12_CPU_DESCRIPTOR_HANDLE{100 + i}, slot, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        }
    }
    if (copy_calls != 1 || copy_descs_total != 10) {
        std::printf("FAIL: 10 view copies in ViewCopyScope made %%d CopyDescriptors calls (total %%d), expected 1 call of 10\n",
                    copy_calls, copy_descs_total);
        return 1;
    }
    for (UINT i = 0; i < 10; i++) {
        if (heap_values[100 + i] != 0x1000ull + i) {
            std::printf("FAIL: dst slot %%u got %%llu, expected %%llu\n", 100 + i,
                        (unsigned long long)heap_values[100 + i], (unsigned long long)(0x1000ull + i));
            return 1;
        }
    }

    // Cache slot collision mid-scope: write key A to slot 20, queue copy -> dst 200, then overwrite slot 20 with key B -> dst 201
    copy_calls = 0;
    {
        ViewCopyScope scope;
        D3D12_CONSTANT_BUFFER_VIEW_DESC a{0xAAAAull, 256};
        D3D12_CONSTANT_BUFFER_VIEW_DESC b{0xBBBBull, 256};
        const D3D12_CPU_DESCRIPTOR_HANDLE slot{20};
        view_cbv(&a, slot);
        view_copy(1, D3D12_CPU_DESCRIPTOR_HANDLE{200}, slot, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        view_cbv(&b, slot);
        view_copy(1, D3D12_CPU_DESCRIPTOR_HANDLE{201}, slot, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    }
    if (heap_values[200] != 0xAAAAull || heap_values[201] != 0xBBBBull) {
        std::printf("FAIL: colliding slot overwrite corrupted batched copies (dst200=0x%%llx dst201=0x%%llx)\n",
                    (unsigned long long)heap_values[200], (unsigned long long)heap_values[201]);
        return 1;
    }

    // 2. First use on the list promotes implicitly from COMMON (0 barriers); transitioning all 6 next batches into 1 call
    ID3D12Resource bufs[6];
    BarrierBatch bb;
    list_obj.calls = 0;
    list_obj.last_count = 0;
    for (int i = 0; i < 6; i++) bb.add(&list_obj, &bufs[i], D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.send(&list_obj);
    if (list_obj.calls != 0) {
        std::printf("FAIL: initial promotion from COMMON made %%d ResourceBarrier calls, expected 0\n", list_obj.calls);
        return 1;
    }
    for (int i = 0; i < 6; i++) bb.add(&list_obj, &bufs[i], D3D12_RESOURCE_STATE_COPY_SOURCE);
    bb.send(&list_obj);
    if (list_obj.calls != 1 || list_obj.last_count != 6) {
        std::printf("FAIL: 6 buffer barriers made %%d ResourceBarrier calls (last=%%u), expected 1 call of 6\n",
                    list_obj.calls, list_obj.last_count);
        return 1;
    }
    // ---- the slots (NodeSlots): the state of 600 buffers, more than there are slots, used, closed and made again over lists,
    // against a map of its own; every other list with the bit off
    {
        buffer_uses.clear();
        for (auto& e : buffer_use_slots.s) e = {};
        static ID3D12Resource many[600];
        std::unordered_map<ID3D12Resource*, BufferUse> own;
        const D3D12_RESOURCE_STATES to[3] = {D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE,
                                             D3D12_RESOURCE_STATE_UNORDERED_ACCESS};
        std::mt19937 rng(7);
        int from_slot = 0;
        for (int i = 0; i < 200000; i++) {
            if (rng() %% 200 == 0) flushes++, memos_now = flushes & 1 ? 127 : 63;
            ID3D12Resource* r = &many[rng() %% 4 ? rng() %% 12 : rng() %% 600];
            if (rng() %% 50 == 0) {
                pool_closed(r), own.erase(r);
                if (buffer_use_slots.s[buffer_use_slots.at(r)].r == r) {
                    std::printf("FAIL: a closed buffer's slot still names its freed node\n");
                    return 1;
                }
                continue;
            }
            from_slot += buffer_use_slots.find(r) != nullptr;
            const D3D12_RESOURCE_STATES want = to[rng() %% 3];
            BufferUse& u = own[r];
            if (u.list != flushes) u = {flushes, D3D12_RESOURCE_STATE_COMMON};
            const D3D12_RESOURCE_STATES from = u.state;
            u.state = want;
            const bool due = from != D3D12_RESOURCE_STATE_COMMON && from != want;
            D3D12_RESOURCE_BARRIER b{};
            const bool made = buffer_transition(r, want, &b);
            if (made != due || (made && (b.Transition.StateBefore != from || b.Transition.StateAfter != want))) {
                std::printf("FAIL: use %%d: a transition %%d where the buffer's own state asks %%d\n", i, (int)made, (int)due);
                return 1;
            }
        }
        if (from_slot < 50000) {
            std::printf("FAIL: only %%d of 200000 uses from a slot\n", from_slot);
            return 1;
        }
    }
    std::printf("ok\n");
    return 0;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    rec_h = REC_H.read_text(encoding="utf-8")
    draw = DRAW.read_text(encoding="utf-8")

    fails = []
    if "struct BarrierBatch {" not in draw:
        fails.append("d3d_draw.cpp missing BarrierBatch")
    if "struct ViewCopyScope {" not in rec_h:
        fails.append("d3d_recorder.h missing ViewCopyScope")
    for fn, call in (("bool stage_tables(", "ViewCopyScope"),
                     ("bool program_tables(", "ViewCopyScope"),
                     ("static bool draw_one(", "BarrierBatch"),
                     ("void home_pages_in(", "BarrierBatch"),
                     ("void live_back(", "BarrierBatch")):
        if fn not in draw or call not in block(draw, fn):
            fails.append(f"{fn} does not use {call}")
    if fails:
        for f in fails:
            print("FAIL:", f)
        return 1

    closed = block(draw, "void pool_closed(ID3D12Resource* buf) {")
    drop = "buffer_use_slots.drop(buf), "
    if closed.count(drop) != 1:
        print("FAIL: pool_closed does not drop the buffer's slot (its node is freed)")
        return 1
    if run(args.cxx, harness(rec_h, draw, closed)):
        return 1
    if not run(args.cxx, harness(rec_h, draw, closed.replace(drop, "")), quiet=True):
        print("FAIL: a slot kept past its buffer passes: the check does not catch it")
        return 1
    return 0


def harness(rec_h, draw, closed):
    return HARNESS % {
        "views": between(rec_h, "struct ViewCopyBatch {", "\n}  // namespace d3d"),
        "buffer_use": between(draw, "struct BufferUse {", "/// buffer_use on the open list, asked for only"),
        "pool_closed": closed,
    }


def run(cxx, code, quiet=False):
    with tempfile.TemporaryDirectory(prefix="d3d12-batch-calls-") as tmp:
        cpp = Path(tmp) / "test.cpp"
        exe = Path(tmp) / "test.exe"
        cpp.write_text(code, encoding="utf-8")
        r = subprocess.run([cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function",
                            "-Wno-unused-parameter", str(cpp), "-o", str(exe)] + (["-static"] if os.name == "nt" else []),
                           capture_output=True, text=True)
        if r.returncode:
            print("FAIL: build:", (r.stdout + r.stderr).strip())
            return 0 if quiet else 1   # (quiet: a broken variant must fail by what it does)
        r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
        out = (r.stdout + r.stderr).strip()
        if out and not quiet:
            print(out)
        return r.returncode


if __name__ == "__main__":
    sys.exit(main())
