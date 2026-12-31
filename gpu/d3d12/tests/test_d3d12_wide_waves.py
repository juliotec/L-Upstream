"""The guest's 32-lane warps on a GPU whose waves can be wider (gpu/d3d12/d3d_shader.cpp host_warp_max and profile()).

The Direct3D 12 back end told the translator that the host's waves are the guest's 32 lanes, whatever the GPU: with
warp_size_potentially_larger_than_guest false and max_subgroup_size 32, a GPU that runs 64-lane waves (AMD's range is 32
to 64) runs two guest warps as one wave, and their votes, ballots and shuffles mix. The Vulkan back end sets both from the
GPU (vk_shader.cpp, dev.policy.warp64), so Eden lowers them as partitioned 32-lane guest warps there. Yeetbot90's port of
the same back end, #3777 (F29), did the same from the adapter's wave range and showed the market drawn on an RX 9070 XT.
  - host_warp_max is cut out of the source and run here: a range up to 32 lanes (Intel Arc's 8 to 32 and 16 to 32, a
    fixed 32) gives 32, as before; a range that can go wider gives its widest wave;
  - profile() takes max_subgroup_size from it and warp_size_potentially_larger_than_guest from that being past 32, so
    Intel Arc's programs translate as before and the program cache it prepared is still good;
  - translator_stamp has the wave range, so a cache made on a GPU of another range is not taken.

    python -I -B gpu/d3d12/tests/test_d3d12_wide_waves.py [--cxx c++]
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

ROOT = Path(__file__).resolve().parents[3]
SHADER = ROOT / "gpu" / "d3d12" / "d3d_shader.cpp"
FN = "uint32_t host_warp_max(uint32_t wave_max) {"

HARNESS = r"""
#include <cstdint>
#include <cstdio>

@@FN@@

int main() {
    struct Case { uint32_t wave_min, wave_max, want; const char* what; };
    const Case cases[] = {
        {8, 32, 32, "Intel Arc A750 (8 to 32 lanes)"},
        {16, 32, 32, "Intel Arc B580 (16 to 32 lanes)"},
        {32, 32, 32, "a fixed 32-lane wave (NVIDIA)"},
        {32, 64, 64, "AMD RDNA (32 to 64 lanes)"},
        {64, 64, 64, "a fixed 64-lane wave"},
        {4, 128, 128, "a range up to 128 lanes"},
    };
    int failures = 0;
    for (const Case& c : cases) {
        const uint32_t got = host_warp_max(c.wave_max);
        const bool partitioned = got > 32;
        if (got != c.want) {
            std::printf("FAIL: %s: the widest wave for the guest's warps is %u, not %u\n", c.what, got, c.want);
            failures++;
        }
        if (partitioned != (c.wave_max > 32)) {
            std::printf("FAIL: %s: the warps are %s\n", c.what, partitioned ? "partitioned" : "not partitioned");
            failures++;
        }
    }
    std::printf("%d failures\n", failures);
    return failures ? 1 : 0;
}
"""


def wiring(src):
    fails = []
    profile = block(src, "const Shader::Profile& profile() {", where=SHADER)
    if "q.max_subgroup_size = host_warp_max(dev.caps.wave_max);" not in profile:
        fails.append("profile() does not take max_subgroup_size from host_warp_max(dev.caps.wave_max)")
    if "q.warp_size_potentially_larger_than_guest = q.max_subgroup_size > 32;" not in profile:
        fails.append("profile() does not set warp_size_potentially_larger_than_guest from a widest wave past 32")
    if src.index(FN) > src.index("const Shader::Profile& profile() {"):
        fails.append("host_warp_max comes after profile(), which calls it")
    stamp = block(src, "uint64_t translator_stamp() {", where=SHADER)
    for need in ("dev.caps.wave_min", "dev.caps.wave_max"):
        if need not in stamp:
            fails.append("translator_stamp does not hash %s: a cache made on a GPU of another range is taken" % need)
    return fails


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    src = SHADER.read_text(encoding="utf-8")
    if FN not in src:
        print("FAIL: d3d_shader.cpp has no host_warp_max: the guest's warps are 32 lanes whatever the GPU's waves")
        return 1
    fails = wiring(src)
    with tempfile.TemporaryDirectory(prefix="d3d12-wide-waves-") as temporary:
        folder = Path(temporary)
        (folder / "wide_waves.cpp").write_text(HARNESS.replace("@@FN@@", block(src, FN, where=SHADER)), encoding="utf-8")
        exe = folder / "wide_waves.exe"
        static = ["-static"] if os.name == "nt" else []
        for command in ([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", str(folder / "wide_waves.cpp"),
                         "-o", str(exe)] + static, [str(exe)]):
            r = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)
            print(r.stdout + r.stderr, end="")
            if r.returncode:
                fails.append("%s exited with %d" % (Path(command[0]).name, r.returncode))
                break
    for f in fails:
        print("FAIL: " + f)
    if fails:
        return 1
    print("PASS: a GPU whose waves can be wider than 32 lanes has the guest's warps partitioned; Intel Arc's are as before")
    return 0


if __name__ == "__main__":
    sys.exit(main())
