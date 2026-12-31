"""The FPS counter's numbers on the Direct3D 12 back end (gpu/d3d12/d3d_fps.cpp): the Breakdown's parts, the render thread's
and the Dev lines, which showed the whole frame as the game's and "-" for every Dev line but VRAM.

The measuring half of d3d_fps.cpp (its namespace lsvk) and its Dev lines (dev_lines) are cut out of the source and built over
the real fps_stats.h, vk_fps.h and vk_api.h, on a made-up clock and made-up counters. It checks:
  - with nothing showing the Breakdown, a frame has its time and no parts, and the host is not asked to time its sleeps; from
    the Breakdown's first whole frame on the parts add up to the frame;
  - a frame's waits each in their own part: the renderer's entries less the waits in them, the GPU's (a recording slot's), the
    pacing's, the main thread's; the game's fence waits by whether the work was replayed when they began; those of another of
    the game's threads out of the game's part, and that thread's time in the renderer in no part;
  - the render thread's lane: its work, its waits for the GPU and for work; one wait for work that goes on over many frames
    is idle in each of them, not work, though it has not ended;
  - the shaders built and draws left out, what they grew by; a pipeline from the store is no shader built;
  - the Dev lines: "-" before a stretch was measured, then the counts a frame, a dispatch not counted as a draw too; the same
    lines within the half second; no stretch from before when Dev was off for a while.
Then broken variants must fail: every GPU wait the game's (as it was), other threads' time in the renderer in the frame's part,
the idle wait counted at its end only, the store's pipelines counted as shaders built, a dispatch counted as a draw.
That the watcher's waits, the GPU waits and the present's note are wired is read from the source.

    python -I -B gpu/d3d12/tests/test_d3d12_frame_stats.py [--cxx clang++]
"""
import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
ROOT = Path(__file__).resolve().parents[3]
D3D12 = ROOT / "gpu" / "d3d12"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iterator>
#include <mutex>
#include <string>
#include <thread>
#include "fps_stats.h"
#include "vk_fps.h"
#include "../../game/game.h"

int64_t clock_ns = 1000000000;
void ms(double n) { clock_ns += (int64_t)(n * 1e6); }

namespace d3d {
struct Host { void (*slept_ns)(int64_t out[2]); void (*fps_timing)(int on); };
int64_t slept[2], gpu_total;
int timing = -1;
Host host_now{[](int64_t out[2]) { out[0] = slept[0], out[1] = slept[1]; }, [](int on) { timing = on; }};
Host* host = &host_now;
@WORK@
@TOTALS@
WorkTotals totals;
WorkTotals work_totals() { return totals; }
int64_t gpu_time_total() { return gpu_total; }
bool xefg_making() { return false; }
struct DevCounts {
    int64_t passes = 0, back_bytes = 0;
    uint64_t textures = 0, texture_bytes = 0;
} held;
DevCounts dev_counts() { return held; }
int64_t dispatched, drawn_all, left_all, submits;
int64_t dispatches_recorded() { return dispatched; }
int64_t draws_skipped() { return left_all; }
int64_t submit_ns() { return submits; }
void draw_stats(int64_t* d, int64_t*, int64_t*, int64_t*) { *d = drawn_all; }
}  // namespace d3d

@MEASURE@

namespace d3d {
namespace fs = lsvk::fps_stats;
@DEV@
}  // namespace d3d

int bad = 0;
#define CHECK(c, ...) do { if (!(c)) { bad++; printf("FAIL: " __VA_ARGS__); printf("\n"); } } while (0)
bool near(double a, double b) { return std::fabs(a - b) < 0.011; }
namespace fs = lsvk::fps_stats;
fs::Frame frame() {
    lsvk::fps_presented();
    return lsvk::fps_last_frame();
}
void parts(const char* what, const fs::Frame& f, double game, double render, double gpu, double pace, double wr, double wg, double wm) {
    const double want[fs::kParts] = {game, render, gpu, pace, wr, wg, wm};
    double sum = 0;
    for (int p = 0; p < fs::kParts; p++) {
        sum += f.part[p];
        CHECK(near(f.part[p], want[p]), "%s: part %d is %.2f, not %.2f", what, p, f.part[p], want[p]);
    }
    CHECK(near(sum, f.ms), "%s: the parts add up to %.2f of %.2f", what, sum, f.ms);
}

int main() {
    using namespace lsvk;
    frame(), ms(10);
    fs::Frame f = frame();
    CHECK(near(f.ms, 10) && !f.part[fs::kGame] && d3d::timing != 1, "off: a frame's time alone, the host's sleeps not timed");
    fps_level_now = fs::kBreakdown;
    ms(10), f = frame();
    CHECK(near(f.ms, 10) && !f.part[fs::kGame] && d3d::timing == 1, "the Breakdown's first present has no whole frame yet");
    d3d::totals.n[d3d::kWorkPipeline] = 5, d3d::totals.n[d3d::kWorkStored] = 100;
    ms(4);   // (the game's)
    {
        FpsRender entry;
        ms(2);
        { FpsRender within; ms(1); }                        // (an entry in an entry: once)
        fps_wait(fs::kGpuWait, 1500000), ms(1.5);           // (a recording slot)
        { FpsWait w(fs::kWaitMain); ms(0.5); }
    }
    {
        FpsFenceWait kind(true);
        FpsRender entry;
        FpsWait w(fps_gpu_wait_kind());
        ms(2);
    }
    {
        FpsFenceWait kind(false);
        FpsWait w(fps_gpu_wait_kind());
        ms(1);
    }
    { FpsWait w(fs::kPace); ms(0.25); }
    d3d::slept[1] += 250000, ms(0.25);
    d3d::gpu_total += 9000000, d3d::totals.n[d3d::kWorkLeftPending] += 3;
    f = frame();
    parts("each its own", f, 4, 3, 1.5, 0.5, 1, 2, 0.5);
    CHECK(near(f.gpu_ms, 9) && f.pipelines == 5 && f.left_out == 3, "the GPU's %.2f ms, %d shaders built, %d left out", f.gpu_ms,
          f.pipelines, f.left_out);
    // (another of the game's threads: its fence wait is the game's part's, its time in the renderer nobody's)
    std::thread([] {
        FpsFenceWait kind(true);
        FpsRender entry;
        ms(1);
        FpsWait w(fps_gpu_wait_kind());
        ms(3);
    }).join();
    ms(2), f = frame();
    parts("another thread's", f, 3, 0, 0, 0, 0, 3, 0);
    CHECK(!f.pipelines && !f.left_out, "a frame that built nothing");
    CHECK(!f.rt[0] && !f.rt[1] && !f.rt[2], "no render thread yet");
    // (the watcher: 2 ms of work, 1 for the GPU, then idle for the rest of this frame, two whole ones and 3 ms of a fourth)
    std::atomic<int> step{0}, at{0};
    const auto until = [&](int n) { while (at < n) std::this_thread::yield(); };
    const auto go = [&](int n) { step = n; until(n); };
    std::thread watcher([&] {
        const auto wait = [&](int n) { while (step < n) std::this_thread::yield(); };
        fps_render_thread();
        at = 1;
        wait(2);
        ms(2);
        { FpsRtWait gpu(fs::kRtGpu); ms(1); }
        {
            FpsRtWait idle(fs::kRtIdle);
            at = 2;
            wait(3);
            ms(3);
        }
        ms(5);
        at = 3;
    });
    until(1), go(2);
    ms(7), f = frame();
    CHECK(near(f.rt[0], 2) && near(f.rt[1], 1) && near(f.rt[2], 7), "the lane: %.2f work, %.2f GPU, %.2f idle", f.rt[0], f.rt[1], f.rt[2]);
    for (int i = 0; i < 2; i++) {
        ms(10), f = frame();
        CHECK(near(f.rt[0], 0) && near(f.rt[2], 10), "idle through a frame: %.2f work, %.2f idle", f.rt[0], f.rt[2]);
    }
    go(3), f = frame();
    CHECK(near(f.rt[0], 5) && near(f.rt[2], 3), "the wait's end: %.2f work, %.2f idle", f.rt[0], f.rt[2]);
    watcher.join();
    // the Dev lines
    LsFrameStats o{};
    const auto dev = [&] { d3d::dev_lines(clock_ns, &o); };
    const auto is = [&](int line, const char* want, const char* what) {
        CHECK(!strcmp(o.dev[line], want), "%s: %s is \"%s\", not \"%s\"", what, fs::dev_name(line), o.dev[line], want);
    };
    d3d::drawn_all = 7000, d3d::dispatched = 1000;
    dev();
    is(fs::kDraws, "-", "first"), is(fs::kUploads, "-", "first"), is(fs::kWriteBack, "-", "first");
    const auto play = [&](int frames) {
        for (int i = 0; i < frames; i++) {
            ms(10);
            d3d::drawn_all += 2500 + 118, d3d::dispatched += 118, d3d::held.passes += 150, d3d::left_all += 2;
            d3d::totals.amount[d3d::kWorkUpload] += 1 << 20, d3d::totals.ns[d3d::kWorkRingWait] += 20000, d3d::totals.ns[d3d::kWorkSlotWait] += 30000;
            d3d::submits += 400000, d3d::held.back_bytes += 17 << 20;
            frame();
        }
    };
    d3d::held.textures = 3659, d3d::held.texture_bytes = 9ull << 29;
    play(40), dev();
    is(fs::kDraws, "-", "within the half second");
    play(10), dev();
    const auto all = [&](const char* what) {
        is(fs::kVram, "0.0 GB", what), is(fs::kTextures, "3659, 4.5 GB", what), is(fs::kDraws, "2500", what), is(fs::kDispatches, "118", what);
        is(fs::kPasses, "150", what), is(fs::kSkipped, "2", what), is(fs::kUploads, "100.0 MB/s", what), is(fs::kPipelines, "105", what);
        is(fs::kSlotWait, "0.05 ms", what), is(fs::kQueueSubmit, "0.40 ms", what), is(fs::kWriteBack, "17.0 MB", what);
    };
    all("measured");
    play(3), o = LsFrameStats{}, dev(), all("another reader's");
    play(300), dev();
    is(fs::kDraws, "-", "Dev again after 3 s");
    play(50), dev(), all("and then");
    if (!bad) puts("ok");
    return bad ? 1 : 0;
}
"""

VRAM = ("        Ref<IDXGIAdapter3> a3;\n", "        if (known) used")   # (Windows' answer: none here)

BROKEN = [
    ("every GPU wait the game's", "int fps_gpu_wait_kind() { return tt.gpu_kind; }", "int fps_gpu_wait_kind() { return 0; }"),
    ("another thread's time in the renderer in the frame's part", "thread_local ThreadTimes tt;", "ThreadTimes tt;"),
    ("the idle wait counted at its end only", "kind == fs::kRtIdle ? rt_idle_at.load() : 0;", "0;"),
    ("the store's pipelines shaders built", "c.pipes = w.n[d3d::kWorkPipeline]", "c.pipes = w.n[d3d::kWorkStored] + w.n[d3d::kWorkPipeline]"),
    ("a dispatch a draw too", "{drawn - dispatches, ", "{drawn, "),
]


def wired():
    """What only the source shows: the waits, the note and the entries in their places"""
    read = lambda name: (D3D12 / name).read_text(encoding="utf-8")   # noqa: E731
    watcher = block(read("d3d_replay.cpp"), "void watcher() {")
    wait = block(read("d3d_device.cpp"), "void gpu_wait(uint64_t value, bool slot) {")
    bad = []
    if "fps_render_thread();" not in watcher or watcher.count("FpsRtWait idle(lsvk::fps_stats::kRtIdle);") != watcher.count("watch_cv.wait"):
        bad.append("the watcher is not the render thread, or a wait of its is not timed as idle")
    if not 0 < wait.find("FpsRtWait rt(lsvk::fps_stats::kRtGpu)") < wait.find("SetEventOnCompletion") < wait.find("lsvk::fps_wait("):
        bad.append("gpu_wait is not timed for the counter")
    if read("d3d_present.cpp").count("lsvk::fps_wait(lsvk::fps_stats::kWaitRender, ") != 2:
        bad.append("the present's waits for the replay's lock are not the render thread's")
    if "dev_counts_note();" not in read("d3d_present.cpp"):
        bad.append("the present does not note the Dev lines' counts")
    return bad


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cxx", default="clang++")
    a = ap.parse_args()
    bad = wired()
    for b in bad:
        print("FAIL:", b)
    src = (D3D12 / "d3d_fps.cpp").read_text(encoding="utf-8")
    internal = (D3D12 / "d3d_internal.h").read_text(encoding="utf-8")
    measure = between(src, "namespace lsvk {\n", "}  // namespace lsvk\n") + "}\n"
    measure = measure.replace(block(measure, "int64_t fps_clock() {"), "int64_t fps_clock() { return clock_ns; }")
    dev = block(src, "void dev_lines(int64_t now, LsFrameStats* out) {")
    dev = dev.replace(between(dev, *VRAM), "        const bool known = false;\n        struct { uint64_t CurrentUsage = 0, Budget = 0; } local;\n")
    code = (HARNESS.replace("@WORK@", block(internal, "enum Work {") + ";").replace("@TOTALS@", block(internal, "struct WorkTotals {") + ";")
            .replace("@MEASURE@", measure).replace("@DEV@", dev))
    static = ["-static"] if sys.platform == "win32" else ["-pthread"]
    with tempfile.TemporaryDirectory(prefix="d3d12-frame-stats-") as tmp:
        def run(name, text):
            cpp, exe = Path(tmp) / (name + ".cpp"), Path(tmp) / (name + ".exe")
            cpp.write_text(text, encoding="utf-8")
            r = subprocess.run([a.cxx, "-std=c++20", "-O1", "-Wall", "-Werror", "-Wno-unused-function", "-I", str(ROOT / "gpu" / "vk"),
                                str(cpp), "-o", str(exe)] + static, capture_output=True, text=True)
            if r.returncode:
                return None, r.stderr[-3000:]
            r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
            return r.returncode, r.stdout + r.stderr
        rc, said = run("real", code)
        if rc != 0:
            print("FAIL: the frame statistics%s:\n%s" % (" do not build" if rc is None else "", said))
            return 1
        for i, (what, old, new) in enumerate(BROKEN):
            if code.count(old) != 1:
                print("FAIL: the broken variant '%s' does not apply" % what)
                return 1
            rc, said = run("broken%d" % i, code.replace(old, new))
            if rc != 1 or "FAIL" not in said:
                print("FAIL: the broken variant '%s' %s" % (what, "does not build:\n" + said if rc is None else "passes"))
                return 1
    if bad:
        return 1
    print("ok: every wait in its part, the watcher's lane and the Dev lines as made up; %d broken variants fail" % len(BROKEN))
    return 0


if __name__ == "__main__":
    sys.exit(main())
