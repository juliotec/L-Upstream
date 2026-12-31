"""An indirect dispatch's counts written to its slot by a shader (RX_D3D12_ARGS_SHADER, docs/d3d12.md section 6), with no copy.

buffer_transition, buffer_use and dispatch_args_copied are cut out of gpu/d3d12/d3d_draw.cpp and run on a model of the command
list, which keeps each buffer's state, what no barrier has ordered yet, and the bytes. 600 dispatches, over several lists and more
than the ring's slots, each with its counts written by a dispatch right before it. It checks:
  - each reads the counts just written, through a slot in INDIRECT_ARGUMENT, the pool left in UNORDERED_ACCESS;
  - no copy is recorded, so the draw after it keeps its list; the list has the back end's own root signature again.
Then broken variants must fail. The wiring (dispatch_one: the counts before the dispatch's own root signature and pipeline, the
signature with no constants) is read from the source.

    python -I -B gpu/d3d12/tests/test_d3d12_args_shader.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
DRAW = Path(__file__).resolve().parents[3] / "gpu" / "d3d12" / "d3d_draw.cpp"

HARNESS = r"""
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <set>
#include <unordered_map>
#include <vector>
#define CHECK(c, ...) do { if (!(c)) { std::printf("FAIL: " __VA_ARGS__); std::printf("\n"); std::exit(1); } } while (0)
typedef int D3D12_RESOURCE_STATES;
enum : int { D3D12_RESOURCE_STATE_COMMON = 0, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER = 1, D3D12_RESOURCE_STATE_INDEX_BUFFER = 2,
             D3D12_RESOURCE_STATE_UNORDERED_ACCESS = 8, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT = 0x200 };
enum { D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_BARRIER_TYPE_UAV };
constexpr unsigned D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES = ~0u;
enum { kBarrierBuffer, kBarrierGeoStorage, kBarrierUav };
void count_barriers(int, int) {}
struct ID3D12Resource {
    std::vector<uint32_t> w = std::vector<uint32_t>(4096);
    int state = 0;
    bool unordered = false;   // (stored to with no barrier since)
    uint64_t GetGPUVirtualAddress();
};
std::map<uint64_t, ID3D12Resource*> at_va;
uint64_t ID3D12Resource::GetGPUVirtualAddress() {
    for (auto& [va, r] : at_va) if (r == this) return va;
    const uint64_t va = 0x10000ull * (at_va.size() + 1);
    return at_va[va] = this, va;
}
struct D3D12_RESOURCE_BARRIER {
    int Type;
    struct { ID3D12Resource* pResource; unsigned Subresource; int StateBefore, StateAfter; } Transition;
};
struct ID3D12RootSignature {} own_root, args_root;
struct ID3D12PipelineState {} args_pso;
struct ID3D12GraphicsCommandList {
    ID3D12RootSignature* root = nullptr;
    ID3D12PipelineState* pso = nullptr;
    uint64_t uav[8]{};
    void ResourceBarrier(unsigned n, const D3D12_RESOURCE_BARRIER* b) {
        for (unsigned i = 0; i < n; i++) {
            if (b[i].Type == D3D12_RESOURCE_BARRIER_TYPE_UAV) { for (auto& [va, r] : at_va) r->unordered = false; continue; }
            auto& t = b[i].Transition;
            CHECK(t.StateBefore == t.pResource->state, "a transition from %#x of a buffer in %#x", t.StateBefore, t.pResource->state);
            t.pResource->state = t.StateAfter, t.pResource->unordered = false;
        }
    }
    void SetComputeRootSignature(ID3D12RootSignature* r) { root = r, std::memset(uav, 0, sizeof uav); }
    void SetComputeRootUnorderedAccessView(unsigned p, uint64_t va) { uav[p] = va; }
    static ID3D12Resource* of(uint64_t va, uint64_t* off) {
        auto it = std::prev(at_va.upper_bound(va));
        return *off = va - it->first, it->second;
    }
    static void takes(ID3D12Resource* r, int state, const char* what) {
        if (r->state == D3D12_RESOURCE_STATE_COMMON) r->state = state;   // (promoted)
        CHECK(r->state == state, "%s in state %#x", what, r->state);
    }
    void Dispatch(unsigned x, unsigned y, unsigned z) {   // (args_copy.comp)
        CHECK(root == &args_root && pso == &args_pso && x == 1 && y == 1 && z == 1, "the counts' shader not bound");
        uint64_t so = 0, to = 0;
        ID3D12Resource *s = of(uav[2], &so), *d = of(uav[3], &to);
        takes(s, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, "the game's counts"), takes(d, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, "the slot");
        CHECK(!s->unordered, "the counts read with no barrier after what wrote them");
        std::memcpy(&d->w[to / 4], &s->w[so / 4], 12);
        d->unordered = true;
    }
};
template <class T> struct Ref { T* p = nullptr; T* get() const { return p; } T* operator->() const { return p; } };
uint64_t flushes = 0, compute_root_at = ~0ull;
Ref<ID3D12RootSignature> root_compute{&own_root};
void set_pso(ID3D12GraphicsCommandList* l, ID3D12PipelineState* p) { l->pso = p; }
constexpr D3D12_RESOURCE_STATES kGeometryRead = D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER | D3D12_RESOURCE_STATE_INDEX_BUFFER;
struct BufferUse { uint64_t list = ~0ull; int state = 0; };
std::unordered_map<ID3D12Resource*, BufferUse> uses;
BufferUse& buffer_use_of(ID3D12Resource* r) { return uses[r]; }
constexpr uint32_t kIndirectSlots = 256, kIndirectStride = 24;
struct ArgsCopy { Ref<ID3D12PipelineState> pso; Ref<ID3D12RootSignature> root; Ref<ID3D12Resource> slots; uint32_t next = 0; } args_copy;
@CUT@
int main() {
    ID3D12Resource pool, slots;
    pool.GetGPUVirtualAddress(), slots.GetGPUVirtualAddress();
    args_copy.pso.p = &args_pso, args_copy.root.p = &args_root, args_copy.slots.p = &slots;
    ID3D12GraphicsCommandList list;
    std::set<uint64_t> seen;
    for (uint32_t i = 0; i < 600; i++) {
        if (i % 37 == 36) {   // (the list sent: each buffer back in COMMON)
            flushes++, list = {};
            for (auto& [va, r] : at_va) r->state = 0, r->unordered = false;
        }
        const uint64_t off = 16 * (i % 50) + 4;
        buffer_use(&list, &pool, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);   // (a dispatch writes its counts)
        if (pool.state == 0) pool.state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        for (uint32_t k = 0; k < 3; k++) pool.w[off / 4 + k] = 1000 * i + k + 1;
        pool.unordered = true;
        const uint64_t slot = dispatch_args_copied(&list, &pool, off);
        CHECK(slot + 12 <= (uint64_t)kIndirectSlots * kIndirectStride && !(slot & 3), "slot %llu", (unsigned long long)slot);
        seen.insert(slot);
        ID3D12GraphicsCommandList::takes(&slots, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, "the slot as it is read");
        CHECK(!slots.unordered, "the slot read with no barrier after the shader");
        for (uint32_t k = 0; k < 3; k++) CHECK(slots.w[slot / 4 + k] == 1000 * i + k + 1, "dispatch %u reads count %u wrong", i, k);
        CHECK(pool.state == D3D12_RESOURCE_STATE_UNORDERED_ACCESS, "the pool left in %#x", pool.state);
        CHECK(list.root == &own_root && compute_root_at == flushes, "the back end's root signature not back");
    }
    CHECK(seen.size() == kIndirectSlots, "%zu slots used", seen.size());
    std::puts("ok");
}
"""

BROKEN = [
    ("no barrier after the counts' writer", "    l->ResourceBarrier(1, &before);\n", ""),
    ("the slot not made readable", "    buffer_use(l, m.slots.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);\n", ""),
    ("the slots not made writable again", "    buffer_use(l, m.slots.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);", "    "),
    ("the counts' offset forgotten", "src->GetGPUVirtualAddress() + off", "src->GetGPUVirtualAddress()"),
    ("the slot's offset forgotten", "m.slots->GetGPUVirtualAddress() + slot", "m.slots->GetGPUVirtualAddress()"),
    ("the root signature left", "    l->SetComputeRootSignature(root_compute.get());\n", ""),
    ("one slot for all", "m.next++ % kIndirectSlots", "0"),
]


def run(cxx, folder, name, code):
    cpp, exe = Path(folder) / (name + ".cpp"), Path(folder) / (name + ".exe")
    cpp.write_text(HARNESS.replace("@CUT@", code), encoding="utf-8")
    cmd = [cxx, "-std=c++20", "-O1", str(cpp), "-o", str(exe)] + (["-static"] if sys.platform == "win32" else [])
    b = subprocess.run(cmd, capture_output=True, text=True)
    if b.returncode:
        return "does not build: " + b.stderr[:1500]
    r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
    return "" if r.returncode == 0 and r.stdout.strip() == "ok" else (r.stdout.strip() or "exit %d" % r.returncode)


def wiring(src):
    fails = []
    fn = block(src, "uint64_t dispatch_args_copied(")
    if "CopyBufferRegion" in fn or "list_copied" in fn:
        fails.append("dispatch_args_copied: a copy on the list")
    one = block(src, "static bool dispatch_one(const State& s, uint64_t indirect = 0) {")
    order = ["live_source(indirect, 12, &args, &arg_off);", "list_switches().args_shader && args_copy_ready();",
             "dispatch_args_copied(l, args, arg_off)", "set_pso(l, pso);", "if (by_shader) {",
             "l->ExecuteIndirect(groups_signature.get(), 1, args_copy.slots.get(), shader_slot, nullptr, 0);",
             "} else if (indirect) {", "dispatch_args_from(l, args, arg_off);"]
    at = [one.find(o) for o in order]
    if min(at) < 0 or at != sorted(at):
        fails.append("dispatch_one: the counts, then the dispatch's own pipeline, then the dispatch; else the copies (%s)" % at)
    return fails


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cxx", default=os.environ.get("CXX", "clang++"))
    a = ap.parse_args()
    src = DRAW.read_text(encoding="utf-8")
    code = "\n".join(block(src, h) for h in (
        "bool buffer_transition(ID3D12Resource* r, D3D12_RESOURCE_STATES to, D3D12_RESOURCE_BARRIER* out) {",
        "void buffer_use(ID3D12GraphicsCommandList* l, ID3D12Resource* r, D3D12_RESOURCE_STATES to) {",
        "uint64_t dispatch_args_copied(ID3D12GraphicsCommandList* l, ID3D12Resource* src, uint64_t off) {"))
    fails = wiring(src)
    with tempfile.TemporaryDirectory() as folder:
        why = run(a.cxx, folder, "right", code)
        if why:
            fails.append(why)
        for i, (name, was, now) in enumerate(BROKEN):
            if code.count(was) != 1:
                fails.append("broken variant '%s': its text is there %d times" % (name, code.count(was)))
                continue
            why = run(a.cxx, folder, "broken%d" % i, code.replace(was, now))
            if not why or why.startswith("does not build"):
                fails.append("broken variant '%s' %s" % (name, why or "passes"))
    for f in fails:
        print("FAIL:", f)
    if not fails:
        print("ok: an indirect dispatch's counts written by a shader, %d broken variants fail" % len(BROKEN))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
