"""The Direct3D 12 back end keeps what a copy put into a texture that becomes a render target (gpu/d3d12/d3d_texture.cpp
target_takes_copied), and upscales a frame that is late past its present (gpu/d3d12/d3d_temporal.cpp).

A copy into a texture that no render target holds goes into a texture of its own. When the game then drew into a part of it, the
new target was all zeros and the rest of the copied texels were lost; on Vulkan one image is both. target_takes_copied is cut out of
the source and run against stand-ins (no game, no GPU):
  - a texture the GPU copied into goes into the new target whole, once; the target then counts as drawn;
  - none: no such texture, one only the CPU wrote, a depth or multisampled target, another shape or format of resource, a target
    drawn at its address after the copy, or one whose texels could not be brought up to date.
And the upscaler took the next frame's picture for the one it had drawn when the frame before was upscaled past its present
(RX_D3D12_HOLD_MS): its test is cut out of the source and asked for both.
Broken variants must fail.

    python -I -B gpu/d3d12/tests/test_d3d12_target_copied.py [--cxx clang++]
"""
import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
TEXTURE = ROOT / "gpu" / "d3d12" / "d3d_texture.cpp"
TEMPORAL = ROOT / "gpu" / "d3d12" / "d3d_temporal.cpp"

PROGRAM = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <map>
#include <memory>
#include <vector>
struct D3D12_RESOURCE_DESC { int Dimension; uint64_t Width; unsigned Height; uint16_t DepthOrArraySize, MipLevels; int Format; };
struct ID3D12Resource { D3D12_RESOURCE_DESC d; int texels; };
enum D3D12_RESOURCE_STATES { D3D12_RESOURCE_STATE_COPY_DEST = 1, D3D12_RESOURCE_STATE_COPY_SOURCE = 2, OTHER = 3 };
struct Ref { ID3D12Resource* p = nullptr; ID3D12Resource* get() const { return p; } explicit operator bool() const { return p; } };
struct nvn_tex { uint64_t gpu; struct { int format, samples; unsigned width, height; } d; };
struct Target { Ref res; bool depth = false, drawn = false; uint64_t used = 0, written_present = 0; D3D12_RESOURCE_STATES state = OTHER; };
struct Tex { Ref res; uint64_t gpu_wrote = 0; D3D12_RESOURCE_STATES state = OTHER; };
struct SampleFormat { int res; };
using Key = std::pair<uint64_t, int>;
Key key_of(const nvn_tex* t, int fam) { return {t->gpu, fam}; }
SampleFormat sample_format(int f) { return {f / 10}; }
std::map<Key, std::unique_ptr<Tex>> sampled;
std::map<uint64_t, std::vector<std::unique_ptr<Target>>> targets;
D3D12_RESOURCE_DESC desc_of(ID3D12Resource* r) { return r->d; }
bool refreshes = true;
uint64_t targets_now = 3;
int copies = 0, bad = 0;
bool tex_refresh(Tex*) { return refreshes; }
void tex_used(Tex*) {}
void list_copied() {}
void transition(ID3D12Resource*, D3D12_RESOURCE_STATES& s, D3D12_RESOURCE_STATES to) { s = to; }
void target_state(Target* t, D3D12_RESOURCE_STATES to) { t->state = to; }
Tex* the_tex; Target* the_target;
struct ID3D12GraphicsCommandList {
    void CopyResource(ID3D12Resource* to, ID3D12Resource* from) {
        copies++, to->texels = from->texels;
        if (the_tex->state != D3D12_RESOURCE_STATE_COPY_SOURCE || the_target->state != D3D12_RESOURCE_STATE_COPY_DEST) bad++;
    }
} list;
ID3D12GraphicsCommandList* cmd() { return &list; }
void logf(const char*, ...) {}
@takes@

int failures = 0;
#define CHECK(c) do { if (!(c)) printf("check failed, line %d: %s\n", __LINE__, #c), failures++; } while (0)
const D3D12_RESOURCE_DESC kDesc{3, 64, 32, 1, 1, 2};
// (a texture copied into at `wrote`, then a new target of the same: whether its texels came along)
template <class F> bool taken(F change) {
    sampled.clear(), targets.clear(), refreshes = true, copies = bad = 0;
    ID3D12Resource from{kDesc, 7}, to{kDesc, 0};
    nvn_tex t{0x1000, {25, 0, 64, 32}};
    auto& x = sampled[{0x1000, 2}] = std::make_unique<Tex>();
    x->res.p = &from, x->gpu_wrote = 5;
    Target n;
    n.res.p = &to, the_tex = x.get(), the_target = &n;
    change(t, *x, n);
    target_takes_copied(n, &t);
    const bool all = to.texels == 7;
    CHECK(all == n.drawn && n.written_present == (all ? 3u : 0u) && copies == all && !bad);
    if (all) {   // (once: it is the target's from there on)
        to.texels = 0;
        target_takes_copied(n, &t);
        CHECK(copies == 1 && !to.texels);
    }
    return all;
}
bool late(int64_t last, int64_t now, int64_t at, bool scene) {   // (true: taken for drawn already)
    struct { int64_t last_frame; int64_t last_out; struct { bool valid; } scene; } s{last, 9, {scene}};
    struct { int64_t gpu; } out{at};
    @late@
    return false;
}
int main() {
    CHECK(taken([](nvn_tex&, Tex&, Target&) {}));
    CHECK(taken([](nvn_tex&, Tex&, Target&) { targets[0x1000].push_back(std::make_unique<Target>()), targets[0x1000][0]->used = 4; }));
    CHECK(!taken([](nvn_tex&, Tex&, Target&) { targets[0x1000].push_back(std::make_unique<Target>()), targets[0x1000][0]->used = 6; }));
    CHECK(!taken([](nvn_tex&, Tex& x, Target&) { x.gpu_wrote = 0; }));
    CHECK(!taken([](nvn_tex& t, Tex&, Target&) { t.gpu = 0x2000; }));
    CHECK(!taken([](nvn_tex& t, Tex&, Target&) { t.d.samples = 4; }));
    CHECK(!taken([](nvn_tex&, Tex&, Target& n) { n.depth = true; }));
    CHECK(!taken([](nvn_tex&, Tex&, Target&) { refreshes = false; }));
    CHECK(!taken([](nvn_tex&, Tex& x, Target&) { x.res.p->d.MipLevels = 2; }));
    CHECK(!taken([](nvn_tex&, Tex& x, Target&) { x.res.p->d.Format = 3; }));
    CHECK(!taken([](nvn_tex&, Tex& x, Target&) { x.res.p->d.DepthOrArraySize = 6; }));
    CHECK(late(3, 3, 9, false));    // (a later pass of the network into the frame's picture)
    CHECK(!late(3, 3, 9, true));    // (the next frame's scene, before another present is counted)
    CHECK(!late(2, 3, 9, true) && !late(2, 3, 9, false) && !late(3, 3, 8, false) && !late(0, 0, 9, false));
    return failures ? 1 : 0;
}
"""

BROKEN = [
    ("a texture only the CPU wrote", " || !it->second->gpu_wrote", ""),
    ("a target drawn since", "if (y->used > from.gpu_wrote) return;", ";"),
    ("taken again", "from.gpu_wrote = 0;", ""),
    ("not counted as drawn", "x.drawn = true, ", ""),
    ("the levels not compared", "a.MipLevels != b.MipLevels || ", ""),
    ("the format not compared", " || a.Format != b.Format", ""),
    ("the texels not brought up to date", "if (!tex_refresh(&from)) return;", ""),
    ("the next frame taken for the one drawn", " && !s.scene.valid", ""),
]


def run(cxx, takes, late, tmp, name):
    src, exe = Path(tmp) / (name + ".cpp"), Path(tmp) / (name + ".exe")
    src.write_text(PROGRAM.replace("@takes@", takes).replace("@late@", late), encoding="utf-8")
    r = subprocess.run([cxx, "-std=c++20", "-O1", "-w", str(src), "-o", str(exe)], capture_output=True, text=True)
    if r.returncode:
        return None, r.stderr[-3000:]
    r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
    return r.returncode == 0, r.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args()
    texture = TEXTURE.read_text(encoding="utf-8")
    takes = block(texture, "void target_takes_copied(Target& x, const nvn_tex* t) {", where=TEXTURE)
    late = between(TEMPORAL.read_text(encoding="utf-8"), "if (s.last_frame == now", "\n", where=TEMPORAL)
    problems = []
    target_for = block(texture, "Target* target_for(const nvn_tex* t) {", where=TEXTURE)
    if not -1 < target_for.rfind("ClearRenderTargetView") < target_for.find("target_takes_copied(*x, t);") < target_for.find("push_back"):
        problems.append("target_for does not take the copied texels after its clears and before the target is in the map")
    with tempfile.TemporaryDirectory(prefix="d3d12-target-copied-") as tmp:
        ok, out = run(args.cxx, takes, late, tmp, "target_copied")
        if not ok:
            problems.append(("the program does not build\n" if ok is None else "the program fails\n") + out)
        for i, (what, old, new) in enumerate(BROKEN):
            if takes.count(old) + late.count(old) != 1:
                problems.append("the broken variant %r no longer applies: update the test" % what)
                continue
            bad, out = run(args.cxx, takes.replace(old, new), late.replace(old, new), tmp, "broken%d" % i)
            if bad is None:
                problems.append("the broken variant %r does not build: update the test\n%s" % (what, out))
            elif bad:
                problems.append("a broken variant passes: " + what)
    for p in problems:
        print("FAIL: " + p)
    if not problems:
        print("ok: a new render target keeps what was copied into its texture, a late frame is upscaled; %d broken variants fail" % len(BROKEN))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
