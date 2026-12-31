"""With RX_D3D12_BACK_MIRROR=1 a read that takes a VRAM mirror over pages live copies went back over finds the pool's bytes there
(gpu/d3d12/d3d_draw.cpp; docs/d3d12.md section 5.2), whatever the CPU wrote meanwhile and however late the GPU runs its lists.

The mirrors' code is cut out of the source as test_d3d12_mirrors.py does (its harness, its cuts), and run with a GPU that runs
each submit's list 0 to 6 submits late. A model runs 4000 submits over four pools: the CPU writes words, a collection finds
them, and a list holds copies going back (their changed words stored to the pool and to back_mirror_of's buffer, as
back_diff.comp does), stores made in a pool itself (direct_mark), and reads that ask mirror_read. As the GPU gets to a read of
a mirror, every byte is the pool's, but for those the CPU wrote since that list's collection (which either side of the race may
have). It checks that thousands of reads over pages that went back take a mirror, none over a page stored to in the pool
itself, that a mirror made while copies back are in flight gets them, and that at the end each mirror is its pool.
Then broken variants must fail: the CPU copying those pages itself, a mirror made without them, the pages waiting never copied,
what goes back not reaching the mirror, and a store in the pool itself not marked.
And the wiring: live_prepare copies the waiting pages first, storage_view marks what it binds in place, copy_b2b its target.

    python -I -B gpu/d3d12/tests/test_d3d12_back_mirror.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_d3d12_mirrors as base   # noqa: E402
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

MAIN = r"""
int main() {
    host_table.guest_base = host_guest_base;
    host_table.collect_written = host_collect_written;
    host_table.free_pages = host_free_pages;
    host_table.maps_generation = host_maps_generation;
    const uint64_t ranges[4][2] = {{0x100000, 0x120000}, {0x200000, 0x240000}, {0x300000, 0x310000}, {0x400000, 0x480000}};
    for (int i = 0; i < 4; i++) pools[i].lo = ranges[i][0], pools[i].hi = ranges[i][1];
    std::mt19937_64 rng(2912202601);
    for (uint8_t& b : guest) b = (uint8_t)rng();
    std::vector<uint32_t> wrote(kGuestBytes / 4, 0);   // (each word: the collection that finds the CPU's last write of it)
    std::set<uint64_t> direct;                         // (the pages stored to in a pool itself)
    std::deque<std::vector<std::function<void()>>> gpu;
    uint32_t collection = 0;   // (those made so far)
    int64_t taken_back = 0, backs = 0, waited = 0, late_made = 0;
    const auto range = [&](int w, uint64_t most, uint64_t* lo, uint64_t* hi) {
        const uint64_t n = 4 * (1 + rng() % (most / 4));
        *lo = pools[w].lo + (rng() % (pools[w].hi - pools[w].lo - n) & ~3ull), *hi = *lo + n;
    };
    const auto cpu_writes = [&] {
        for (int i = (int)(rng() % 6); i > 0; i--) {
            uint64_t lo, hi;
            range((int)(rng() % 4), rng() % 4 ? 64 : 6000, &lo, &hi);
            for (uint64_t a = lo; a < hi; a += 4) {
                const uint32_t v = (uint32_t)rng();
                std::memcpy(&guest[a], &v, 4), wrote[a / 4] = collection + 1;
            }
            for (uint64_t p = lo >> 12; p <= (hi - 1) >> 12; p++) watched.insert((uint32_t)p);
        }
    };
    const auto gpu_runs = [&](size_t left) {
        while (gpu.size() > left) {
            for (auto& op : gpu.front()) op();
            gpu.pop_front(), fence.done++;
        }
    };
    open_list.mirrors = true;
    for (int submit = 0; submit < 4000; submit++) {
        cpu_writes();
        collection++;
        memory_collect_written();
        open_list.back_mirror = submit % 50 >= 5;   // (HOS_AB's other side now and then)
        for (int op = (int)(rng() % 16); op > 0; op--) {
            waited += (int64_t)mirror_sync_waiting.size();
            mirror_syncs();   // (live_prepare, before any view)
            const int kind = (int)(rng() % 8), w = (int)(rng() % 4);
            uint64_t lo, hi;
            if (kind < 3) {   // (a copy goes back: live_back's mark, back_diffs' mirror)
                range(w, 9000, &lo, &hi);
                back_mark(lo, hi);
                store_mark(lo, hi);   // (the stage's own mark, by what it may write)
                ID3D12Resource* const m = back_mirror_of(&pools[w], lo - pools[w].lo, hi - lo);
                std::vector<std::pair<uint64_t, uint32_t>> words;
                for (uint64_t a = lo; a < hi; a += 4)
                    if (rng() % 3 == 0) words.push_back({a, (uint32_t)rng()});
                const uint64_t at = pools[w].lo;
                open_cmds.ops.push_back([=] {
                    for (const auto& [a, v] : words) {
                        std::memcpy(&guest[a], &v, 4);
                        if (m) std::memcpy(bytes_of(m) + (a - at), &v, 4);
                    }
                });
                backs++, late_made += !m;
            } else if (kind == 3 && submit % 40 == 0) {   // (stored to in the pool itself, a few buffers)
                lo = pools[w].lo + 0x3000 + rng() % 16 * 4, hi = lo + 0x800;
                store_mark(lo, hi);
                direct_mark(lo, hi);
                direct.insert(lo >> 12), direct.insert((hi - 1) >> 12);
                const uint32_t v = (uint32_t)rng();
                open_cmds.ops.push_back([=] {
                    for (uint64_t a = lo; a < hi; a += 4) std::memcpy(&guest[a], &v, 4);
                });
            } else if (submit > 300 * w) {   // (each pool first read, and mirrored, once copies already go back to it)
                range(w, rng() % 3 ? 512 : 20000, &lo, &hi);
                int64_t n = 0;
                ID3D12Resource* const r = mirror_read(&pools[w], pools[w].lo, pools[w].hi, lo, hi, &n);
                if (r == &pools[w]) continue;
                taken_back += marked_in(back_pages, lo, hi);
                for (uint64_t p = lo >> 12; p <= (hi - 1) >> 12; p++)
                    check(!direct.count(p), "a read took a mirror over a page stored to in the pool itself", (long long)p);
                const uint64_t at = pools[w].lo;
                const uint32_t seen = collection;
                open_cmds.ops.push_back([=, &wrote] {
                    for (uint64_t a = lo; a < hi; a += 4)
                        if (wrote[a / 4] <= seen)
                            check(!std::memcmp(bytes_of(r) + (a - at), &guest[a], 4), "a read took a mirror that differs from its pool",
                                  (long long)a, submit);
                });
            }
        }
        gpu.push_back(std::move(open_cmds.ops)), open_cmds.ops.clear();
        dev.signaled++;
        if (rng() % 2) cpu_writes();   // (collected at the next submit)
        gpu_runs(rng() % 7);
        if (submit % 4 == 3) mirrors_make();
    }
    collection++, memory_collect_written(), mirror_syncs();
    gpu.push_back(std::move(open_cmds.ops)), open_cmds.ops.clear();
    gpu_runs(0);
    for (ID3D12Resource& p : pools) {
        const auto it = mirrors.find(&p);
        if (it == mirrors.end() || !it->second.buf.get()) {
            check(false, "a pool read has no mirror");
            continue;
        }
        for (uint64_t a = p.lo; a < p.hi; a += 4)
            if (!direct.count(a >> 12))
                check(!std::memcmp(bytes_of(it->second.buf.get()) + (a - p.lo), &guest[a], 4), "at the end a mirror is not its pool",
                      (long long)a);
    }
    check(taken_back > 5000, "too few reads over pages that went back took a mirror", (long long)taken_back);
    check(waited > 1000 && late_made > 100, "too few pages waited, or copies back before a mirror", (long long)waited, (long long)late_made);
    if (bad) return 1;
    std::printf("ok: %lld copies back, %lld reads over them from a mirror\n", (long long)backs, (long long)taken_back);
    return 0;
}
"""

BROKEN = [
    ("the CPU copying the pages itself", "        mirror_sync_waiting.push_back({pool, lo, a});", "        mirror_fill(m, lo, a);"),
    ("a mirror made without them", "        mirror_take(w.first, m, m.lo, m.hi);", "        mirror_fill(m, m.lo, m.hi);"),
    ("the pages waiting never copied", "    if (now.empty()) return;", "    return;"),
    ("what goes back not reaching the mirror", "    if (!back_mirror_wanted()) return nullptr;", "    if (back_mirror_wanted()) return nullptr;"),
    ("a store in the pool itself not marked", "mark_pages(direct_pages, lo, hi)", "lo > hi"),
]

WIRING = [
    ("void live_prepare(const State& s, const Program& p, uint64_t args, uint64_t args_n) {\n", "{\n    homes_moved();\n    mirror_syncs();"),
    ("bool storage_view(", "if (stored && viewed == in && !gpu_pool) direct_mark(base, end);"),
    ("bool copy_b2b(uint64_t dst, uint64_t src, uint64_t n, std::vector<uint8_t>* bytes) {", "direct_mark(dst, dst + n);"),
]


def check(cxx, folder, cuts, name):
    exe, error = base.build(cxx, folder, cuts, name)
    if error:
        return "it does not build:\n" + error[:3000]
    env = {k: v for k, v in os.environ.items() if not k.startswith("RX_D3D12_") and k != "HOS_AB"}
    rc, out = base.run([str(exe)], env=dict(env, RX_D3D12_BACK_MIRROR="1"))
    return out[:1200] if rc else ""


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    draw = base.DRAW.read_text(encoding="utf-8")
    cuts = base.source_cuts(draw, base.MEMORY.read_text(encoding="utf-8"), base.DEVICE.read_text(encoding="utf-8"))
    base.HARNESS = base.HARNESS[:base.HARNESS.index("int main(int argc, char** argv) {")] + MAIN
    failed = ["the wiring: %r is not in %s" % (what, where.strip()) for where, what in WIRING if what not in block(draw, where)]
    with tempfile.TemporaryDirectory(prefix="d3d12-back-mirror-") as temporary:
        folder = Path(temporary)
        problem = check(args.cxx, folder, cuts, "mirror")
        if problem:
            failed.append(problem)
        for i, (what, old, new) in enumerate(BROKEN if not problem else []):
            if cuts["mirrors"].count(old) != 1:
                failed.append("the broken variant %r no longer applies: update the test" % what)
                continue
            found = check(args.cxx, folder, dict(cuts, mirrors=cuts["mirrors"].replace(old, new)), "broken%d" % i)
            if not found or found.startswith("it does not build"):
                failed.append("the broken variant %r: %s" % (what, found or "it passes"))
    for f in failed:
        print("FAIL: " + f)
    if failed:
        return 1
    print("PASS: reads over pages live copies went back over find the pool's bytes in its mirror; %d broken variants fail" % len(BROKEN))
    return 0


if __name__ == "__main__":
    sys.exit(main())
