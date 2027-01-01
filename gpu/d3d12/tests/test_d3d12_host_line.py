"""What the Direct3D 12 back end tells the host and takes from the menu as the Vulkan one does, game-free.

- The held keys that move through a menu's list are the Keyboard layout's (LsUiOutput.moves): with W A S D written in, AZERTY's
  Z and Q did not repeat and its A, a tab key there, did. repeat_keys and repeat_moves are cut out of d3d_ui.cpp and run on
  made-up keys; ui_tick hands the moves over right after ui_present fills them.
- pipeline_builds (the host's `vi: slow for` line, host/slow_stretch.c): the workers' jobs under way, asked before the
  pipelines made, as a job leaves only once its pipeline is counted. api_pipeline_builds is cut out of d3d_api.cpp and run;
  jobs_pending itself is test_d3d12_workers.py's.

    python -I -B gpu/d3d12/tests/test_d3d12_host_line.py [--cxx clang++]
"""
import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
D3D12 = ROOT / "gpu" / "d3d12"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <iterator>
#include <vector>
#include "gpu/vk/ui_draw.h"
#include "gpu/vk/vk_ui_keys.h"
#ifndef VK_UP
enum { VK_PRIOR = 0x21, VK_NEXT, VK_LEFT = 0x25, VK_UP, VK_RIGHT, VK_DOWN };
#endif
static bool held[256];
static short key_state(int vk) { return held[vk] ? (short)0x8000 : (short)0; }
#define GetAsyncKeyState key_state
namespace ui_keys = lsvk::ui_keys;
static std::atomic<uint32_t> asked{0};
static int fails = 0;
#define CHECK(c) do { if (!(c)) fails++, std::printf("FAIL: line %%d: %%s\n", __LINE__, #c); } while (0)
%(nav)s
%(keys)s
%(repeat)s
%(moves)s

enum Work { kWorkPipeline, kWorkCompute, kWorkStored, kWorkRemade, kWorkOther, kWorkN };
struct WorkTotals { int64_t n[kWorkN]; };
static int asks = 0, jobs_at = 0, totals_at = 0;
static int jobs_pending() { jobs_at = ++asks; return 3; }
static WorkTotals work_totals() { totals_at = ++asks; return {{1, 20, 300, 4000, 50000}}; }
%(builds)s

static int64_t at = 0;
static bool repeats(int vk) {   // (pressed, held 0.4 s, let go)
    const int64_t ms = 1000000;
    LsUiInput in{};
    std::vector<uint16_t> keys{(uint16_t)vk};
    held[vk] = true;
    repeat_keys(in, keys, true, (at += 1000) * ms);
    keys.clear();
    repeat_keys(in, keys, true, (at += 400) * ms);
    const bool got = std::count(keys.begin(), keys.end(), (uint16_t)vk) == 1;
    held[vk] = false, keys.clear();
    repeat_keys(in, keys, true, (at += 100) * ms);
    return got;
}

int main() {
    const uint8_t us[4] = {0, 0, 0, 0}, azerty[4] = {'Z', 'Q', 'S', 'D'};
    repeat_moves(us);
    CHECK(repeats('W') && repeats('A') && repeats('S') && repeats('D') && repeats(VK_UP) && repeats(VK_NEXT));
    CHECK(!repeats('Z') && !repeats('Q'));
    repeat_moves(azerty);
    CHECK(repeats('Z') && repeats('Q') && repeats('S') && repeats('D') && repeats(VK_UP) && repeats(VK_NEXT));
    CHECK(!repeats('A') && !repeats('W'));
    // (a slot's old key held as the layout changes: the new key, down already, does not repeat from it)
    repeat_moves(us);
    LsUiInput in{};
    std::vector<uint16_t> keys{'W'};
    held['W'] = true;
    repeat_keys(in, keys, true, (at += 1000) * 1000000);
    repeat_moves(azerty);
    held['W'] = false, held['Z'] = true, keys.clear();
    repeat_keys(in, keys, true, (at += 2000) * 1000000);
    CHECK(keys.empty());

    int64_t built = 0;
    CHECK(api_pipeline_builds(&built) == 3 && built == 4321);
    CHECK(jobs_at < totals_at);
    return fails != 0;
}
"""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cxx", default="clang++")
    cxx = ap.parse_args().cxx
    ui = (D3D12 / "d3d_ui.cpp").read_text(encoding="utf-8")
    api = (D3D12 / "d3d_api.cpp").read_text(encoding="utf-8")
    fails = []
    tick = ui[ui.index("host->ui_present(&in, tw, th, &out)"):]
    if "repeat_moves(out.moves);" not in tick[:200]:
        fails.append("ui_tick does not hand UI's moves to the repeats after ui_present")
    if ".pipeline_builds = api_pipeline_builds," not in api:
        fails.append("the renderer's table has no pipeline_builds")
    source = HARNESS % {
        "nav": block(ui, "uint32_t nav_of(int vk) {"),
        "keys": between(ui, "int repeat_vks[] =", "int64_t last_tick"),
        "repeat": block(ui, "void repeat_keys("),
        "moves": block(ui, "void repeat_moves("),
        "builds": block(api, "int api_pipeline_builds(int64_t* built) {"),
    }
    with tempfile.TemporaryDirectory() as tmp:
        cpp, exe = Path(tmp) / "host_line.cpp", Path(tmp) / "host_line.exe"
        cpp.write_text(source, encoding="utf-8")
        made = subprocess.run([cxx, "-std=c++23", "-O1", "-Wall", "-Wno-unused-function", "-I", str(ROOT), str(cpp), "-o", str(exe)],
                              capture_output=True, text=True)
        if made.returncode:
            fails.append("the cut code does not build:\n" + made.stderr[:3000])
        else:
            ran = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
            if ran.returncode:
                fails.append(ran.stdout + ran.stderr)
    for f in fails:
        print("FAIL: " + f)
    if not fails:
        print("ok: the menu's held keys follow the keyboard layout, and the host hears of the shader work under way")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
