"""The Direct3D 12 back end lets go of the render targets of textures the game finalized, while VRAM is short
(gpu/d3d12/d3d_texture.cpp targets_pressure, docs/d3d12.md section 8.4).

Why: the game's nvn_texture_released went nowhere here (api_texture_released was empty), and the dead targets' rule lets one
go only when another is drawn over its storage. Nothing draws over the shadow maps of an area the game left: a route of six
areas (Arc B580, 2560x1440, Shadow resolution 3072) held 6 of 3072 x 3072 and 400 to 850 MB of targets unused 600 presents, an
hour's play 18 and 800 MB, with the process past what the driver allowed it and the sampled textures going in their place
(19,824 let go, 9,814 made again). With the release taken, the same route let 110 such targets go (854 MB).

Read from the source: the host's release reaches the back end (api_texture_released calls target_released_note), and the
present runs targets_pressure after textures_frame. Cut out and run: released_idle, which target may go: one finalized, not
used since, kReleasedIdle presents ago or more; never one not finalized, one used after it was finalized (a new texture over
the same storage draws or samples it), or one finalized more lately.

    python -I -B gpu/d3d12/tests/test_d3d12_finalized_targets.py [--cxx clang++]
"""
import argparse
import re
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
D3D = ROOT / "gpu" / "d3d12"

PROGRAM = r'''
#include <cstdint>
#include <cstdio>
constexpr uint64_t kReleasedIdle = %(idle)s;
%(fn)s
int main() {
    struct Case { int64_t released; uint64_t used, now; bool want; const char* what; };
    const Case cases[] = {
        {-1, 0, 100000, false, "not finalized"},
        {100, 100, 100 + kReleasedIdle - 1, false, "finalized a present too lately"},
        {100, 100, 100 + kReleasedIdle, true, "finalized, unused since, kReleasedIdle presents ago"},
        {100, 40, 100 + kReleasedIdle + 5, true, "last used before it was finalized"},
        {100, 101, 100 + 10 * kReleasedIdle, false, "used after it was finalized"},
        {0, 0, kReleasedIdle, true, "finalized at the first present"},
    };
    int bad = 0;
    for (const Case& c : cases)
        if (released_idle(c.released, c.used, c.now) != c.want) std::printf("FAIL: %%s\n", c.what), bad++;
    return bad;
}
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args()
    problems = []
    api = (D3D / "d3d_api.cpp").read_text(encoding="utf-8")
    if not re.search(r"void api_texture_released\(const nvn_tex\* t\) \{[^}]*target_released_note\(t\)", api):
        problems.append("api_texture_released does not hand the game's release to target_released_note: a finalized texture's "
                        "render target is never let go")
    present = (D3D / "d3d_present.cpp").read_text(encoding="utf-8")
    frame, pressure = present.find("textures_frame(number);"), present.find("targets_pressure(number);")
    if frame < 0 or pressure < frame:
        problems.append("present does not run targets_pressure after textures_frame")
    texture = (D3D / "d3d_texture.cpp").read_text(encoding="utf-8")
    idle = re.search(r"constexpr uint64_t kReleasedIdle = (\d+);", texture)
    if not idle or "bool released_idle(" not in texture:
        problems.append("d3d_texture.cpp has no released_idle (which finalized target may go)")
    else:
        with tempfile.TemporaryDirectory(prefix="d3d12-finalized-") as tmp:
            cpp = Path(tmp) / "idle.cpp"
            fn = block(texture, "bool released_idle(int64_t released, uint64_t used, uint64_t now) {", where="d3d_texture.cpp")
            cpp.write_text(PROGRAM % {"idle": idle.group(1), "fn": fn}, encoding="utf-8")
            exe = Path(tmp) / ("idle.exe" if sys.platform == "win32" else "idle")
            cmd = [args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", str(cpp), "-o", str(exe)]
            if sys.platform == "win32":
                cmd.insert(1, "-static")
            subprocess.run(cmd, check=True)
            r = subprocess.run([str(exe)], capture_output=True, text=True)
            problems += [line[len("FAIL: "):] for line in r.stdout.splitlines() if line.startswith("FAIL: ")]
            if r.returncode and not r.stdout.strip():
                problems.append("the cut released_idle did not run (exit %d)" % r.returncode)
    for p in problems:
        print("FAIL: " + p)
    if not problems:
        print("ok: the game's release reaches the render targets, and one finalized and unused since goes while VRAM is short")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
