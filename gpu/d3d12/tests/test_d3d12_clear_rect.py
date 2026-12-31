"""The game's clears are cut by scissor 0 (gpu/d3d12/d3d_replay.cpp clear_color, clear_ds), as the Vulkan back end's are.

They were given no rect, which clears the whole view: a clear of one tile of an atlas, or of one shadow cascade, wiped the others.
clear_rect is cut out of both back ends and run on the same scissors: none set, a tile, past the level's edges, before its first
texel, wholly outside, and one whose end does not fit 32 bits. The two agree, and an empty one clears nothing. The calls are
read from the source: each clear asks clear_rect of the level it draws into, and gives the view that one rect.

    python -I -B gpu/d3d12/tests/test_d3d12_clear_rect.py [--cxx clang++]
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
REPLAY, VULKAN = ROOT / "gpu" / "d3d12" / "d3d_replay.cpp", ROOT / "gpu" / "vk" / "vk_draw.cpp"

HARNESS = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
typedef int32_t LONG;
struct D3D12_RECT { LONG left, top, right, bottom; };
struct VkRect2D { struct { int32_t x, y; } offset; struct { uint32_t width, height; } extent; };
struct NvnState { int32_t scissor[4]; };
namespace vk {
@@VULKAN@@
}
@@D3D12@@
int main() {
    int bad = 0;
    const struct { int32_t s[4]; bool any; } cases[] = {
        {{0, 0, 0, 0}, true}, {{0, 0, 640, 360}, true}, {{128, 64, 128, 64}, true}, {{600, 300, 128, 128}, true},
        {{-16, -8, 32, 32}, true}, {{640, 0, 64, 64}, false}, {{-64, 0, 32, 32}, false}, {{0, 0, 64, 0}, true},
    };
    for (const auto& c : cases) {
        NvnState s;
        std::memcpy(s.scissor, c.s, sizeof s.scissor);
        const VkRect2D want = vk::clear_rect(s, 640, 360);
        D3D12_RECT r;
        const bool any = clear_rect(c.s, 640, 360, &r);
        const bool same = r.left == want.offset.x && r.top == want.offset.y && r.right - r.left == (LONG)want.extent.width &&
                          r.bottom - r.top == (LONG)want.extent.height;
        if (any != c.any || (any && !same))
            bad = 1, std::printf("scissor %d,%d %dx%d: %d,%d to %d,%d (%d)\n", c.s[0], c.s[1], c.s[2], c.s[3], r.left, r.top, r.right, r.bottom, any);
    }
    const int32_t far_end[4] = {16, 16, INT32_MAX, INT32_MAX};
    D3D12_RECT r;
    if (!clear_rect(far_end, 640, 360, &r) || r.left != 16 || r.right != 640 || r.bottom != 360) bad = 1, std::printf("a scissor to the end of 32 bits\n");
    return bad;
}
"""


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    replay, vulkan, fails = REPLAY.read_text(encoding="utf-8"), VULKAN.read_text(encoding="utf-8"), []
    for marker, level, call in (("void clear_color(Queue& q, const nvn_p_clear_color& c) {", "a.level", "ClearRenderTargetView(a.view, c.rgba, 1, &rect)"),
                                ("void clear_ds(Queue& q, const nvn_p_clear_ds& c) {", "q.depth.level", "(UINT8)c.stencil, 1, &rect)")):
        body = " ".join(block(replay, marker).split())
        if "clear_rect(q, t, %s, &rect)) return;" % level not in body or call not in body:
            fails.append("%s: cut by the scissor" % marker.split("(")[0])
    code = HARNESS.replace("@@VULKAN@@", block(vulkan, "VkRect2D clear_rect(const NvnState& s, uint32_t w, uint32_t h) {"))
    code = code.replace("@@D3D12@@", block(replay, "bool clear_rect(const int32_t scissor[4], uint32_t w, uint32_t h, D3D12_RECT* r) {"))
    with tempfile.TemporaryDirectory(prefix="d3d12-clear-rect-") as temporary:
        at, exe = Path(temporary) / "clear.cpp", Path(temporary) / "clear.exe"
        at.write_text(code, encoding="utf-8")
        static = ["-static"] if os.name == "nt" else []   # (llvm-mingw's C++ runtime is a DLL off PATH)
        for command in ([args.cxx, "-std=c++20", "-O1", str(at), "-o", str(exe)] + static, [str(exe)]):
            r = subprocess.run(command, capture_output=True, text=True, timeout=600)
            if r.returncode:
                fails.append((r.stdout + r.stderr)[:3000])
                break
    for f in fails:
        print("FAIL: " + f)
    if not fails:
        print("ok: a clear covers scissor 0's part of its level, as on Vulkan")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
