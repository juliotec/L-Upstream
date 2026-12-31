"""The scene camera's block as gpu/d3d12/scene_camera.h reads it for the temporal upscalers: a made-up block with known planes,
field of view and jitter, put at the offsets the game writes. A wrong offset shows in the game only as ghosting.

    python -I -B gpu/d3d12/tests/test_d3d12_scene_camera.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
ROOT = Path(__file__).resolve().parents[3]

PROGRAM = r"""
#include "scene_camera.h"
#include <cstdio>
using lsvk::scene_camera::Camera;
int bad = 0;
void near_to(double got, double want, double by, const char* what) {
    if (!(std::fabs(got - want) <= by)) std::printf("FAIL: %s: %g, not %g\n", what, got, want), bad++;
}
int main() {
    const double n = 0.1, f = 1000.0, fov = 0.9, aspect = 16.0 / 9.0;
    float c[lsvk::scene_camera::kBytes / 4]{};
    for (int i = 0; i < 16; i++) c[0x30 / 4 + i] = 100.0f + (float)i;   // (the view-projection: any numbers)
    float* const p = c + 0x70 / 4;
    p[5] = (float)(1.0 / std::tan(fov / 2)), p[0] = (float)(p[5] / aspect);
    p[2] = 0.001f, p[6] = -0.002f;   // (the jitter: 2 * the frustum's offset)
    p[10] = (float)(-(f + n) / (f - n)), p[11] = (float)(-2 * f * n / (f - n));
    p[14] = -1.0f;
    c[0x120 / 4] = 1280.0f, c[0x124 / 4] = 720.0f;
    Camera k;
    if (!lsvk::scene_camera::parse(c, 1280, 720, &k)) return std::puts("FAIL: the scene camera's block refused"), 1;
    near_to(k.near_z, n, 1e-4, "the near plane");
    near_to(k.far_z, f, 5.0, "the far plane");
    near_to(k.fov_y, fov, 1e-5, "the field of view");
    near_to(k.jitter[0], -0.001, 1e-7, "the jitter across");
    near_to(k.jitter[1], 0.002, 1e-7, "the jitter down");
    for (int i = 0; i < 16; i++) {
        near_to(k.current[i], 100.0 + i, 0, "the view-projection");
        near_to(k.projection[i], p[i], 0, "the projection");
    }
    Camera other;
    if (lsvk::scene_camera::parse(c, 1920, 1080, &other)) std::puts("FAIL: taken for a target of another size"), bad++;
    p[14] = 0.0f, p[15] = 1.0f;
    if (lsvk::scene_camera::parse(c, 1280, 720, &other)) std::puts("FAIL: an orthographic camera taken"), bad++;
    return bad ? 1 : 0;
}
"""


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    cxx = a.parse_args().cxx
    static = ["-static"] if os.name == "nt" else []
    with tempfile.TemporaryDirectory(prefix="scene-camera-") as tmp:
        src, exe = Path(tmp) / "t.cpp", Path(tmp) / "t.exe"
        src.write_text(PROGRAM, encoding="utf-8")
        for cmd in ([cxx, "-std=c++20", "-Wall", "-Wextra", "-Werror", "-I", str(ROOT / "gpu" / "d3d12"), str(src), "-o", str(exe)]
                    + static, [str(exe)]):
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=300)
            if r.returncode:
                print((r.stdout + r.stderr).strip())
                print("FAIL: the scene camera's block")
                return 1
    print("PASS: the scene camera's planes, field of view, jitter and matrices read from their offsets")
    return 0


if __name__ == "__main__":
    sys.exit(main())
