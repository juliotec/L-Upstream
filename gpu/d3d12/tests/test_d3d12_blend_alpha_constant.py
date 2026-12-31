"""The Direct3D 12 back end sets the blend constant's alpha in every channel where a draw's colour blend factors take the
constant's alpha alone (gpu/d3d12/d3d_draw.cpp blend_factor_of, docs/d3d12.md section 4.3).

D3D12's colour factor BLEND_FACTOR is the constant's colour; its alpha there needs a device feature, so NVN's CONSTANT_ALPHA
in a colour factor took the whole constant. The title menu's buttons blend white by a constant of (1, 1, 1, a): on D3D12
they were solid boxes behind their text. blend_factor_of is cut out of the source and run here against gpu/render's NVN
headers:
  - a colour factor CONSTANT_ALPHA or ONE_MINUS_CONSTANT_ALPHA on a target that blends: (a, a, a, a);
  - none of them, a target that does not blend, or MIN or MAX (no factors): the constant as given;
  - CONSTANT_COLOR in a colour factor beside CONSTANT_ALPHA in another: the constant as given;
  - CONSTANT_ALPHA in an alpha factor alone: the constant as given (an alpha factor reads its alpha either way);
  - RX_D3D12_BLEND_ALPHA_CONSTANT=0: the constant as given.
And read from the source: targets_set sets blend_factor_of's factor for a State, and bind_targets keeps it for a mesh batch.

    python -I -B gpu/d3d12/tests/test_d3d12_blend_alpha_constant.py [--cxx clang++]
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
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"

HARNESS = r"""
#include <cstdint>
#include <cstdio>
#include <cstring>
#include "gpu/render/rx_nvn.h"

static int env_value = 1;
int env_int(const char*, int) { return env_value; }
static int logged = 0;
void logf(const char*, ...) { logged++; }
struct State {
    float blend_color[4]{};
    nvn_color_st color{};
    nvn_blend_st blend[8]{};
};

@CUT@

static int fails = 0;
static void check(const State& s, const float want[4], const char* what) {
    float got[4];
    blend_factor_of(s, got);
    if (std::memcmp(got, want, 16)) {
        std::printf("FAIL: %s: got (%g, %g, %g, %g), want (%g, %g, %g, %g)\n", what, got[0], got[1], got[2], got[3], want[0],
                    want[1], want[2], want[3]);
        fails++;
    }
}
static State menu(uint32_t src, uint32_t dst) {
    State s;
    const float c[4] = {1, 1, 1, 0.25f};
    std::memcpy(s.blend_color, c, 16);
    s.color.blend_en = 1;
    s.blend[0].src_rgb = src, s.blend[0].dst_rgb = dst;
    s.blend[0].src_a = NVN_BLEND_FUNC_ONE, s.blend[0].dst_a = NVN_BLEND_FUNC_ZERO;
    s.blend[0].eq_rgb = NVN_BLEND_EQUATION_ADD, s.blend[0].eq_a = NVN_BLEND_EQUATION_ADD;
    return s;
}

int main(int argc, char**) {
    const float as_given[4] = {1, 1, 1, 0.25f}, splat[4] = {0.25f, 0.25f, 0.25f, 0.25f};
    if (argc > 1) {   // (the switch read once: its own run)
        env_value = 0;
        check(menu(NVN_BLEND_FUNC_CONSTANT_ALPHA, NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_ALPHA), as_given,
              "RX_D3D12_BLEND_ALPHA_CONSTANT=0: as given");
        if (!fails) std::printf("ok: RX_D3D12_BLEND_ALPHA_CONSTANT=0 sets the constant as given\n");
        return fails ? 1 : 0;
    }
    check(menu(NVN_BLEND_FUNC_CONSTANT_ALPHA, NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_ALPHA), splat,
          "the menu's buttons: CONSTANT_ALPHA and ONE_MINUS_CONSTANT_ALPHA take the constant's alpha");
    check(menu(NVN_BLEND_FUNC_SRC_ALPHA, NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_ALPHA), splat, "one colour factor of the constant's alpha");
    check(menu(NVN_BLEND_FUNC_SRC_ALPHA, NVN_BLEND_FUNC_ONE_MINUS_SRC_ALPHA), as_given, "no constant: as given");
    check(menu(NVN_BLEND_FUNC_CONSTANT_COLOR, NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_COLOR), as_given, "the constant's colour: as given");
    State both = menu(NVN_BLEND_FUNC_CONSTANT_ALPHA, NVN_BLEND_FUNC_ONE);
    both.color.blend_en = 3;
    both.blend[1] = both.blend[0];
    both.blend[1].src_rgb = NVN_BLEND_FUNC_CONSTANT_COLOR;
    logged = 0;
    check(both, as_given, "the constant's colour on one target and its alpha on another: as given");
    if (!logged) std::printf("FAIL: a blend taking both the constant's colour and its alpha is logged\n"), fails++;
    State off = menu(NVN_BLEND_FUNC_CONSTANT_ALPHA, NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_ALPHA);
    off.color.blend_en = 0;
    check(off, as_given, "no target blends: as given");
    State other = menu(NVN_BLEND_FUNC_ONE, NVN_BLEND_FUNC_ZERO);
    other.color.blend_en = 2;   // (target 0's factors are not read)
    other.blend[0].src_rgb = NVN_BLEND_FUNC_CONSTANT_ALPHA;
    other.blend[1] = menu(NVN_BLEND_FUNC_ONE, NVN_BLEND_FUNC_ZERO).blend[0];
    check(other, as_given, "a target that does not blend is not read");
    State minmax = menu(NVN_BLEND_FUNC_CONSTANT_ALPHA, NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_ALPHA);
    minmax.blend[0].eq_rgb = NVN_BLEND_EQUATION_MAX;
    check(minmax, as_given, "MAX takes no factors: as given");
    State alpha_only = menu(NVN_BLEND_FUNC_SRC_ALPHA, NVN_BLEND_FUNC_ONE_MINUS_SRC_ALPHA);
    alpha_only.blend[0].src_a = NVN_BLEND_FUNC_CONSTANT_ALPHA;
    check(alpha_only, as_given, "the constant's alpha in an alpha factor alone: as given");
    if (!fails) std::printf("ok: blend_factor_of\n");
    return fails ? 1 : 0;
}
"""


def static_problems(draw):
    out = []
    ts = block(draw, "void targets_set(ID3D12GraphicsCommandList* l, const S& s, const DrawTargets& g,")
    if "if constexpr (std::is_same_v<S, State>) blend_factor_of(s, factor);" not in ts or "l->OMSetBlendFactor(factor);" not in ts:
        out.append("targets_set does not set blend_factor_of's factor for a State")
    if "OMSetBlendFactor(s.blend_color)" in draw:
        out.append("a draw sets the blend constant as given, past blend_factor_of")
    bt = block(draw, "void bind_targets(ID3D12GraphicsCommandList* l, const State& s, const DrawTargets& g,")
    if "blend_factor_of(s, k.blend_color);" not in bt:
        out.append("bind_targets does not keep blend_factor_of's factor for a mesh batch's member")
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = parser.parse_args()
    draw = DRAW.read_text(encoding="utf-8")
    problems = static_problems(draw)
    for p in problems:
        print("FAIL:", p)
    source = HARNESS.replace("@CUT@", block(draw, "void blend_factor_of(const State& s, float out[4]) {"))
    with tempfile.TemporaryDirectory() as tmp:
        cpp, exe = os.path.join(tmp, "blend.cpp"), os.path.join(tmp, "blend")
        with open(cpp, "w", encoding="utf-8") as f:
            f.write(source)
        built = subprocess.run([args.cxx, "-std=c++17", "-I", str(ROOT), cpp, "-o", exe], capture_output=True, text=True)
        if built.returncode:
            print(built.stdout + built.stderr)
            print("FAIL: blend_factor_of does not build")
            return 1
        ran = subprocess.run([exe], capture_output=True, text=True)
        off = subprocess.run([exe, "off"], capture_output=True, text=True)
        print(ran.stdout + off.stdout, end="")
    if problems or ran.returncode or off.returncode:
        return 1
    print("ok: a draw's colour blend of the constant's alpha takes its alpha, not its colour")
    return 0


if __name__ == "__main__":
    sys.exit(main())
