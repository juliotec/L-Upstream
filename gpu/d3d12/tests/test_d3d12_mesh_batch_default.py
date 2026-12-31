"""RX_D3D12_MESH_BATCH's default (gpu/d3d12/d3d_draw.cpp mesh_batch_default, docs/d3d12.md section 7.2): unset, the mesh
draws are batched 4 at a time, but not at all where the driver allows the process under 8 GB of VRAM, the Vulkan back end's
line for its damped squeeze (gpu/vk/device_policy.h squeeze_damped, gpu/vk/vram_compact.h GLOBAL_MIN_GRAPHICS_REQ).

Why: each member of a batch writes records of its own, 128 MB kept for the run, 512 MB at 4. On an A750 (7.0 GB allowed,
Kokiri walks) that was room the textures' budget took from the textures: 5 walks without the batches against 4 with them
made 941 textures again against 2,164 and held a queue for the GPU 113 times against 203, at the same frame rate.

Cut out of the source and run, over the real vram_compact.h: 7.0 GB, 6 GB and 4 GB allowed give 0 (none batched); 8 GB,
12 GB and 16 GB give 4; 0 (not known) gives 4, as before. And mesh_batch_most reads the switch with that default, by what
the driver allowed at the start (vram_allowed_at_start).

    python -I -B gpu/d3d12/tests/test_d3d12_mesh_batch_default.py [--cxx clang++]
"""
import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"
VK = ROOT / "gpu" / "vk"

PROGRAM = r'''
#include <cstdint>
#include <cstdio>
#include "vram_compact.h"
%(rule)s
int main(int argc, char** argv) {
    for (int i = 1; i < argc; i++) std::printf("%%d\n", mesh_batch_default((uint64_t)std::strtoull(argv[i], nullptr, 10) << 20));
    return 0;
}
'''

# (MB the driver allows: the batch's most by default)
CASES = [(7052, 0), (6144, 0), (4096, 0), (8191, 0), (8192, 4), (12288, 4), (16384, 4), (0, 4)]
MOST_READS = 'env_int("RX_D3D12_MESH_BATCH", mesh_batch_default(vram_allowed_at_start()))'


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args()
    problems = []
    draw = DRAW.read_text(encoding="utf-8")
    most = block(draw, "uint32_t mesh_batch_most() {", where=DRAW)
    if MOST_READS not in most:
        problems.append("mesh_batch_most does not read RX_D3D12_MESH_BATCH with mesh_batch_default(vram_allowed_at_start())")
    with tempfile.TemporaryDirectory(prefix="d3d12-mesh-batch-default-") as tmp:
        cpp = Path(tmp) / "rule.cpp"
        rule = block(draw, "int mesh_batch_default(uint64_t allowed) {", where=DRAW)
        cpp.write_text("#include <cstdlib>\n" + PROGRAM % {"rule": rule}, encoding="utf-8")
        exe = Path(tmp) / ("rule.exe" if sys.platform == "win32" else "rule")
        cmd = [args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-I", str(VK), str(cpp), "-o", str(exe)]
        if sys.platform == "win32":
            cmd.insert(1, "-static")
        subprocess.run(cmd, check=True)
        out = subprocess.run([str(exe)] + [str(mb) for mb, _ in CASES], check=True, capture_output=True, text=True).stdout
        for (mb, want), got in zip(CASES, out.split()):
            if int(got) != want:
                problems.append("%d MB allowed gives batches of %s at most by default, not %d" % (mb, got, want))
    for p in problems:
        print("FAIL: " + p)
    if not problems:
        print("ok: no mesh batches by default under 8 GB of VRAM allowed, 4 from 8 GB and when not known")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
