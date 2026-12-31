"""The Direct3D 12 back end's bounce for mesh draws (RX_D3D12_MESH_BOUNCE, docs/d3d12.md section 5): a storage buffer a mesh
draw's task or mesh stage writes runs on a home in VRAM for that draw alone, and goes back to its pool right after it.

Two mesh programs of Hyrule Field add to one counter once a workgroup, 906 of them; on the B580 an atomic add in system memory
takes about a microsecond, one after another. A draw's bounce (test_d3d12_draw_bounce.py) refuses them, as other stages of
theirs load global memory, and a copy live to the list's end would send their own global loads through the search.

LiveRange, LiveSet, the homes, home_take, live_back, live_settle, bounce_alone, live_prepare, the page table's rule, mesh_bounces
and MeshBounce are cut out of gpu/d3d12/d3d_draw.cpp and run over a pool and the homes' buffer as bytes, with a model of
storage_view and of a mesh draw. It checks:
  - a draw whose vertex stage loads global memory: its counter in a home, the pool right after the draw, no search; the next
    draw takes the home again with nothing copied in; what the CPU wrote between is copied in;
  - a stage that stores global memory (its atomics search the buffers it binds): in a home at 2, in place at 1 and with
    RX_VK_FOLLOW_STORES; a store of its into another buffer it binds reaches the pool;
  - in place: the switch off, another view over part of the buffer, one over the cap;
  - a copy a dispatch wrote on the same list goes back before the draw; a draw left out changes nothing;
  - random runs of dispatches, mesh draws, the CPU's writes and lists' ends: every view and every global load reads what a
    replay with no bounce reads, but the draw's own writes, and the pool holds what a draw with global memory wrote right after it.
Then broken variants must fail. The wiring (storage_view, mesh_one) is read from the source.

    python -I -B gpu/d3d12/tests/test_d3d12_mesh_bounce.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402
from test_d3d12_live_clean_back import run   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
DRAW = Path(__file__).resolve().parents[3] / "gpu" / "d3d12" / "d3d_draw.cpp"

HARNESS = r"""
#include <algorithm>
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <random>
#include <utility>
#include <vector>
#define CHECK(c, ...) do { if (!(c)) { std::printf("FAIL: " __VA_ARGS__); std::printf("\n"); std::exit(1); } } while (0)
typedef int D3D12_RESOURCE_STATES;
enum : int { D3D12_RESOURCE_STATE_UNORDERED_ACCESS = 8, D3D12_RESOURCE_STATE_COPY_DEST = 0x400, D3D12_RESOURCE_STATE_COPY_SOURCE = 0x800 };
struct ID3D12Resource { std::vector<uint8_t> b; };
struct ID3D12GraphicsCommandList {
    void CopyBufferRegion(ID3D12Resource* d, uint64_t at, ID3D12Resource* s, uint64_t from, uint64_t n) {
        std::memcpy(d->b.data() + at, s->b.data() + from, n);
    }
};
constexpr uint64_t kMem = 4ull << 20;
constexpr int kUav = 2;
struct State {};
namespace Shader {
struct StorageBufferDescriptor { uint32_t cbuf_index = 0, cbuf_offset = 0, count = 1; bool is_written = false; uint64_t lo = 0, hi = 0; };
struct Info {
    std::vector<StorageBufferDescriptor> storage_buffers_descriptors;
    bool uses_global_memory = false, stores_global_memory = false;
};
}
struct Stage {
    static constexpr uint16_t kNoReg = 0xFFFF;
    Shader::Info info;
    std::vector<uint16_t> ssbo_reg;
    uint32_t count[4]{};
    bool storage_atomics = true;
};
struct Program { std::vector<Stage> stages, mesh_cs; uint64_t key = 0; std::vector<uint64_t> stores; };   // (stores: its mesh
// stage's global stores' addresses)
bool inplace_range(const State&, const Stage&, const Shader::StorageBufferDescriptor& d, uint32_t, uint64_t* lo, uint64_t* hi) {
    return *lo = d.lo, *hi = d.hi, true;
}
bool storage_bound(const State&, const Stage&, const Shader::StorageBufferDescriptor& d, uint32_t, uint64_t* a, uint64_t* n, bool* bare) {
    return *a = d.lo, *n = d.hi - d.lo, *bare = false, true;
}
ID3D12GraphicsCommandList list_object;
ID3D12GraphicsCommandList* cmd() { return &list_object; }
struct BarrierBatch { void add(ID3D12GraphicsCommandList*, ID3D12Resource*, int) {} void send(ID3D12GraphicsCommandList*) {} };
void list_copied() {}
struct Fence { uint64_t GetCompletedValue() { return 0; } } fence_object;
struct { uint64_t signaled = 0; Fence* fence = &fence_object; } dev;
struct Ptr { ID3D12Resource* p; ID3D12Resource* get() { return p; } explicit operator bool() const { return p; } };
ID3D12Resource pool, home_memory;
Ptr home_buf{&home_memory}, bounce_buf{nullptr};
uint32_t generation = 0;
uint64_t home_frame = 0;
struct Written { uint64_t lo, hi; uint32_t gen; };
std::vector<Written> cpu;
uint32_t memory_generation() { return generation; }
void memory_written_runs(uint64_t lo, uint64_t n, uint32_t gen, std::vector<std::pair<uint64_t, uint64_t>>* out) {
    for (const Written& w : cpu)
        if (w.gen > gen && w.lo < lo + n && lo < w.hi) out->push_back({std::max(lo, w.lo), std::min(lo + n, w.hi)});
}
int live_mode() { return 1; }
bool mirrors_wanted() { return false; }
void leave_yield(uint64_t, uint64_t, bool = false) {}   // (RX_D3D12_BACK_LEAVE: test_d3d12_back_leave.py)
ID3D12Resource* back_mirror_of(ID3D12Resource*, uint64_t, uint64_t) { return nullptr; }
void homes_moved() {}
void mirror_syncs() {}
void mark_back(uint64_t, uint64_t) {}
void mark_view(const Stage&, const Shader::StorageBufferDescriptor&, uint32_t, uint64_t, uint64_t, uint64_t) {}
bool diag_aside(const char*) { return false; }
void diag_aside_end() {}
int64_t live_back_bytes = 0, live_in_bytes = 0;
void back_diffs(ID3D12GraphicsCommandList*, const std::vector<struct LiveRange>&, std::vector<uint8_t>&) {}
void shadow_copy(ID3D12GraphicsCommandList*, uint64_t, uint64_t) {}
namespace lsvk { bool page_table_outside(uint64_t, uint64_t) { return false; } }
struct { int mesh_bounce = 2; } switches;
bool follow = false;
#define env_on(name) follow
const auto& list_switches() { return switches; }
@CUT@
// ---- storage_view's part (the wiring test reads the real one), and a draw: views, then stores, then its end
struct View { ID3D12Resource* r; uint64_t at; };
View view(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& d) {
    const bool gp_on = st.info.uses_global_memory;
    if (LiveRange* r = live.holding(d.lo, d.hi)) {
        if (gp_on && bounce_mesh && r->fresh) gp_in_place(false, d.lo, d.hi, false, false, false);
        else if (gp_on) gp_live_copy(d.is_written, st.info.stores_global_memory, r->dirty, d.lo, d.hi);
        if (d.is_written || st.info.stores_global_memory) r->dirty = true;
        return {copy_buf(*r), r->at + (d.lo - r->lo)};
    }
    if (d.is_written) for (uint64_t lo : homes.over(d.lo, d.hi)) homes.drop(lo);
    if (bounce_draw && d.is_written && d.hi - d.lo <= kMeshBounceCap && bounce_alone(s, st, d, 0, d.lo, d.hi))
        if (Home* h = homes.make(d.lo, d.hi, &pool, d.lo, home_frame, 0)) {
            CHECK(live.add({d.lo, d.hi, &pool, d.lo, h->at, &home_memory, true, true}), "a bounce over a live copy");
            list_object.CopyBufferRegion(&home_memory, h->at, &pool, d.lo, d.hi - d.lo);
            live_in_bytes += (int64_t)(d.hi - d.lo);
            h->gen = memory_generation(), h->live = true, fresh_n++;
            return {&home_memory, h->at};
        }
    return {&pool, d.lo};
}
std::vector<uint8_t> truth;
Stage stage(bool global, std::vector<Shader::StorageBufferDescriptor> ds) {
    Stage st;
    st.info.uses_global_memory = global, st.info.storage_buffers_descriptors = ds;
    for (size_t i = 0; i < ds.size(); i++) st.ssbo_reg.push_back((uint16_t)i);
    st.count[kUav] = (uint32_t)ds.size();
    return st;
}
Shader::StorageBufferDescriptor buf(uint64_t lo, uint64_t n, bool w) { return {0, 0, 1, w, lo, lo + n}; }
struct Did { bool vram = false, search = false; };
Did mesh_draw(const Program& p, bool drawn = true) {
    State s;
    Did did;
    MeshBounce bounced(p);
    live_prepare(s, p, 0, 0);
    gp_rule.search = false, gp_rule.clean.clear();
    std::vector<std::pair<View, const Shader::StorageBufferDescriptor*>> views;
    for (const auto* stages : {&p.mesh_cs, &p.stages})
        for (const Stage& st : *stages)
            for (const auto& d : st.info.storage_buffers_descriptors) views.push_back({view(s, st, d), &d});
    did.search = gp_rule.search;
    for (const auto& [lo, hi] : gp_rule.clean)
        if (const LiveRange* r = live.holding(lo, hi); r && r->dirty) did.search = true;
    if (!drawn) return did;
    for (const auto& [v, d] : views)
        CHECK(!std::memcmp(v.r->b.data() + v.at, truth.data() + d->lo, d->hi - d->lo), "a view at %#llx reads stale bytes", (unsigned long long)d->lo);
    bool global = false;
    for (const auto* stages : {&p.mesh_cs, &p.stages})
        for (const Stage& st : *stages) global |= st.info.uses_global_memory;
    if (global && !did.search) CHECK(pool.b == truth, "a global load with no search: the pool is not memory as the draw began");
    for (const auto& [v, d] : views)
        if (d->is_written) {
            did.vram |= v.r == &home_memory;
            for (uint64_t i = 0; i < d->hi - d->lo; i += 44) v.r->b[v.at + i]++, truth[d->lo + i]++;
        }
    for (const uint64_t at : p.stores)   // (define_body: the first buffer its stage binds that holds the address)
        for (const auto& [v, d] : views)
            if (d->lo <= at && at < d->hi) {
                v.r->b[v.at + (at - d->lo)] ^= 0x33, truth[at] ^= 0x33;
                break;
            }
    bounced.recorded = true;
    return did;
}
void dispatch(uint64_t lo, uint64_t n) {   // (one that writes, on a home: live to the list's end)
    State s;
    Program p;
    p.stages = {stage(false, {buf(lo, n, true)})};
    live_prepare(s, p, 0, 0);
    View v{&pool, lo};
    if (LiveRange* r = live.holding(lo, lo + n)) r->dirty = true, v = {copy_buf(*r), r->at + (lo - r->lo)};
    else {
        for (uint64_t o : homes.over(lo, lo + n)) homes.drop(o);
        if (Home* h = homes.make(lo, lo + n, &pool, lo, 0, 0)) {
            list_object.CopyBufferRegion(&home_memory, h->at, &pool, lo, n);
            live.add({lo, lo + n, &pool, lo, h->at, &home_memory, true, false});
            h->gen = generation, h->live = true, v = {&home_memory, h->at};
        }
    }
    v.r->b[v.at + 3] ^= 0x5A, truth[lo + 3] ^= 0x5A;
}
void list_end() { live_back_all(&list_object), dev.signaled++; }
void reset() {
    live.v.clear(), homes.m.clear(), homes.heap.reset(kMem), cpu.clear(), generation = 0, fresh_n = 0, live_in_bytes = 0;
    pool.b.resize(kMem), home_memory.b.assign(kMem, 0xEE), switches.mesh_bounce = 2, follow = false;
    for (size_t i = 0; i < kMem; i++) pool.b[i] = (uint8_t)(i * 7);
    truth = pool.b;
}
int main() {
    constexpr uint64_t C = 0x10000, N = 0x1840;
    Program p;
    p.mesh_cs = {stage(true, {}), stage(true, {buf(0x40000, 0x100, false), buf(C, N, true)})};
    p.stages = {stage(true, {})};
    {
        reset();
        Did d = mesh_draw(p);
        CHECK(d.vram, "a mesh draw's counter stayed in system memory");
        CHECK(!d.search, "a mesh draw's global loads search for its own copy");
        CHECK(pool.b == truth, "the pool after the draw is not what it wrote");
        CHECK(live_in_bytes == (int64_t)N, "the first draw copied in %lld bytes", (long long)live_in_bytes);
        d = mesh_draw(p);
        CHECK(d.vram && !d.search && pool.b == truth, "the next draw with it");
        CHECK(live_in_bytes == (int64_t)N, "the next draw copied its counter in again");
        generation++, cpu.push_back({C + 0x100, C + 0x140, generation});
        for (uint64_t i = C + 0x100; i < C + 0x140; i++) pool.b[i] = truth[i] = 0;
        d = mesh_draw(p);
        CHECK(d.vram && pool.b == truth && live_in_bytes == (int64_t)N + 0x40, "after the CPU wrote 0x40 bytes: %lld copied in", (long long)live_in_bytes);
        list_end(), mesh_draw(p);
        CHECK(pool.b == truth && live_in_bytes == (int64_t)N + 0x40, "the next list copied it in again");
    }
    {
        reset(), switches.mesh_bounce = 0;
        CHECK(!mesh_draw(p).vram && pool.b == truth && homes.m.empty(), "the switch off: a copy made");
        reset();
        Program q = p;
        q.mesh_cs[1].info.stores_global_memory = true;   // (its global atomics: into the counter, and into the other buffer it binds)
        for (const uint64_t at : std::initializer_list<uint64_t>{C + 0x40, 0x40000ull + 0x20}) q.stores.push_back(at);
        Did d = mesh_draw(q);
        CHECK(d.vram && !d.search, "2, a stage that stores global memory: its counter stayed in system memory");
        CHECK(pool.b == truth, "2, a stage that stores global memory: the pool after the draw is not what it wrote");
        CHECK(mesh_draw(q).vram && pool.b == truth, "the next draw of it");
        reset(), switches.mesh_bounce = 1;
        CHECK(mesh_draw(p).vram && pool.b == truth, "1, no stage that stores global memory: no copy made");
        reset(), switches.mesh_bounce = 1;
        CHECK(!mesh_draw(q).vram && homes.m.empty() && pool.b == truth, "1, a stage that stores global memory: a copy made");
        q.mesh_cs[0] = stage(true, {buf(C + 0x800, 0x100, false)}), reset();
        CHECK(!mesh_draw(q).vram && homes.m.empty() && pool.b == truth, "2, the task stage's view over part of it: a copy made");
        q = p, q.mesh_cs[1].info.stores_global_memory = true, reset(), follow = true;
        CHECK(!mesh_draw(q).vram && homes.m.empty(), "RX_VK_FOLLOW_STORES, a stage that stores global memory: a copy made");
        CHECK(mesh_draw(p).vram, "RX_VK_FOLLOW_STORES, no stage that stores global memory: no copy made");
        q = p, q.stages[0] = stage(false, {buf(C + 0x800, 0x100, false)}), reset();
        CHECK(!mesh_draw(q).vram && homes.m.empty(), "another stage's view over part of it: a copy made");
        q = p, q.mesh_cs[0] = stage(true, {buf(C + 0x800, 0x100, false)}), reset();
        CHECK(!mesh_draw(q).vram && homes.m.empty(), "the task stage's view over part of it: a copy made");
        q = p, q.mesh_cs[1] = stage(true, {buf(C, kMeshBounceCap + 16, true)}), reset();
        CHECK(!mesh_draw(q).vram && homes.m.empty(), "a buffer over the cap: a copy made");
    }
    {
        reset(), dispatch(C, N);
        CHECK(pool.b != truth, "the dispatch's copy is live");
        CHECK(!mesh_draw(p).search && pool.b == truth, "a dispatch's copy went back before the draw");
        mesh_draw(p, false);
        CHECK(pool.b == truth, "a draw left out changed the pool");
        for (const LiveRange& r : live.v) CHECK(!r.dirty && !r.fresh, "a draw left out leaves a written or fresh copy");
        CHECK(mesh_draw(p).vram && pool.b == truth, "the draw after one left out");
    }
    std::mt19937 rng(1);
    int vram = 0;
    for (int round = 0; round < 150; round++) {
        reset();
        for (int n = 0; n < 60; n++) {
            const uint64_t lo = (rng() % 24) * 0x400, len = 0x400 * (1 + rng() % 4);
            const int what = rng() % 10;
            if (what == 0) list_end();
            else if (what < 3) dispatch(lo, len);
            else if (what == 3) {
                bool dirty = false;
                for (const LiveRange& r : live.v) dirty |= r.dirty;
                if (dirty) continue;   // (a whole copy back would lose it: back_diffs' part, test_d3d12_back_diff.py)
                generation++, cpu.push_back({lo, lo + 0x40, generation});
                for (uint64_t i = lo; i < lo + 0x40; i++) pool.b[i] = truth[i] = (uint8_t)rng();
            } else {
                Program q;
                const uint64_t other = (rng() % 24) * 0x400;
                q.mesh_cs = {stage(rng() % 2, {}), stage(rng() % 2, {buf(lo, len, true)})};
                q.stages = {stage(rng() % 2, {buf(other, 0x400, false)})};
                if (rng() % 3 == 0) q.mesh_cs[1].info.stores_global_memory = q.mesh_cs[1].info.uses_global_memory = true, q.stores = {lo + rng() % len};
                const bool drawn = rng() % 6 != 0;
                const Did did = mesh_draw(q, drawn);
                vram += did.vram;
                if (!drawn) continue;
                for (const LiveRange& r : live.v) CHECK(!r.fresh, "a copy still fresh after its draw");
                // (a copy a dispatch wrote before on the list, which holds the draw's view, stays live when no stage has global memory)
                std::vector<uint8_t> now = pool.b;
                for (const LiveRange& r : live.v)
                    if (r.dirty) std::memcpy(now.data() + r.lo, home_memory.b.data() + r.at, r.hi - r.lo);
                CHECK(now == truth, "memory after a mesh draw (round %d)", round);
                // (or a dispatch's written copy that holds all the draw's view, which each stage with global memory binds: the
                // draw wrote it there and searched, and it goes back at the list's end)
                bool held = false;
                for (const LiveRange& r : live.v) held |= r.dirty && r.lo <= lo && lo + len <= r.hi;
                if (held) CHECK(did.search || !(q.mesh_cs[0].info.uses_global_memory || q.mesh_cs[1].info.uses_global_memory || q.stages[0].info.uses_global_memory),
                                "a written copy live after a mesh draw that did not search (round %d)", round);
                else if (q.mesh_cs[0].info.uses_global_memory || q.mesh_cs[1].info.uses_global_memory || q.stages[0].info.uses_global_memory)
                    CHECK(!std::memcmp(pool.b.data() + lo, truth.data() + lo, len), "the pool after a mesh draw (round %d)", round);
            }
        }
        list_end();
        CHECK(pool.b == truth, "the pool at round %d's end", round);
    }
    CHECK(vram > 1000, "the random runs bounced %d draws", vram);
    std::printf("ok\n");
}
"""

CUT = ["struct LiveRange {", "struct LiveSet {", "LiveSet live;", "struct HomeHeap {", "struct Home {", "struct HomeSet {",
       "HomeSet homes;", "bool homes_on() { return homes.heap.size != 0; }\nbool homes_kept() { return true; }",
       "const Program* bounce_draw; bool bounce_mesh; int fresh_n; constexpr uint64_t kMeshBounceCap = 1ull << 20;",
       "ID3D12Resource* copy_buf(const LiveRange& r) { return r.buf ? static_cast<ID3D12Resource*>(r.buf) : bounce_buf.get(); }",
       "enum GpWhy {", "struct GpRule {", "GpRule gp_rule;", "void gp_note(GpWhy why) {",
       "void gp_live_copy(bool written, bool stores, bool dirty, uint64_t lo, uint64_t hi) {",
       "void gp_in_place(bool bounced, uint64_t lo, uint64_t hi, bool pointer_pool, bool mirrored, bool twin) {",
       "void live_back(ID3D12GraphicsCommandList* l, std::vector<LiveRange>& out) {",
       "void home_pages_in(ID3D12GraphicsCommandList* l, Home& h, const std::vector<std::pair<uint64_t, uint64_t>>& runs) {",
       "LiveRange* home_take(ID3D12GraphicsCommandList* l, Home& h) {", "void live_back_all(ID3D12GraphicsCommandList* l) {",
       "void live_settle(bool drawn) {", "bool mesh_bounces(const Program& p) {", "struct MeshBounce {",
       "bool bounce_alone(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& self, uint32_t self_k,",
       "void live_prepare(const State& s, const Program& p, uint64_t args, uint64_t args_n) {"]

# (each must fail a check: what the change rests on, undone)
BROKEN = [
    ("the copies stay live to the list's end", "if (recorded) live.take_if(", "if (false) live.take_if("),
    ("a stage with global memory sends the draw's own copy back", "(keep_fresh && r.fresh)", "(false && keep_fresh)"),
    ("other stages' global loads keep it in place, as a draw's", "t.info.uses_global_memory && !bounce_mesh", "t.info.uses_global_memory"),
    ("the mesh program's own stages not looked at", "for (const Stage& t : bounce_draw->mesh_cs)\n        if (!alone_in(t)) return false;", ""),
    ("a stage that stores global memory let through at 1", "(mode < 2 || follow_stores)", "follow_stores"),
    ("a stage that stores global memory left in place at 2", "(mode < 2 || follow_stores)", "true"),
    ("its stores through the page table let through", "(mode < 2 || follow_stores)", "mode < 2"),
]


def cut(src):
    out = []
    for c in CUT:
        whole = not c.rstrip().endswith("{") and not c.endswith(",")
        t = c if whole else block(src, c)
        out.append(t if whole or c.startswith(("void", "bool", "LiveRange*")) else t.rstrip().rstrip(";") + ";")
    # (a switch read once, here read at each draw: the run sets it both ways)
    return "\n".join(out).replace("static const bool follow_stores = env_on(", "const bool follow_stores = env_on(")


def wiring(src, fails):
    view = block(src, "bool storage_view(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k,")
    mesh = block(src, "static bool mesh_one(const State& s, const Attachment color[8], const Attachment& depth, const MeshArgs& m) {")
    for want in ("if (gp_on && bounce_mesh && r->fresh) gp_in_place(false, base, end, false, false, false);",
                 "else if (gp_on) gp_live_copy(d.is_written, st.info.stores_global_memory, r->dirty, base, end);",
                 "words * 4 <= (bounce_mesh ? std::min(bounce_cap(), kMeshBounceCap) : bounce_cap())",
                 "gp_in_place(copied && !bounce_mesh, base, end, gpu_pool && !copied, mirrored, mirror_pages_on());"):
        if want not in view:
            fails.append("storage_view: no " + want)
    guard = mesh.find("MeshBounce bounced(*p);")
    if not 0 <= guard < mesh.find("live_prepare(s, *p,") < mesh.find("}, bounced.on ? 2 : 0);"):
        fails.append("mesh_one: the bounce set before live_prepare, and its take on a list of its own after a copy")
    if "if (writes) mesh_batch_emit(), gpu_writes++, bounced.recorded = true;" not in mesh or \
            mesh.count("bounced.recorded = true;") != 2:
        fails.append("mesh_one: recorded set at both its ways to draw")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = parser.parse_args()
    src, fails = DRAW.read_text(encoding="utf-8"), []
    wiring(src, fails)
    piece = cut(src)
    with tempfile.TemporaryDirectory(prefix="d3d12-mesh-bounce-") as temporary:
        folder = Path(temporary)
        found = run(args.cxx, folder, "test", HARNESS.replace("@CUT@", piece))
        if found:
            fails.append(found)
        for i, (name, old, new) in enumerate(BROKEN):
            if piece.count(old) != 1:
                fails.append("the broken variant (%s): its line is not there once (update the test)" % name)
                continue
            found = run(args.cxx, folder, "broken%d" % i, HARNESS.replace("@CUT@", piece.replace(old, new)))
            if not found or not found.startswith("FAIL:"):
                fails.append("the broken variant (%s) %s" % (name, "passes" if not found else "fails otherwise:\n" + found[:1500]))
            else:
                print("broken as it should be (%s): %s" % (name, found[6:].splitlines()[0]))
    for f in fails:
        print("FAIL: " + f if not f.startswith("FAIL:") else f)
    if not fails:
        print("ok: a mesh draw's written buffers run in VRAM for that draw; the broken variants fail")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
