"""The targets of draws D3D12 has no plain render target for (gpu/d3d12/d3d_texture.cpp attachment_of, gpu/d3d12/d3d_draw.cpp
draw_targets_or_bare; docs/d3d12.md section 8.9).

blocks_format, attachment_of, draw_targets and draw_targets_or_bare cut out of the sources and run with stand-ins:
- a raw view of a block-compressed 3D texture (the game's two BC4 noise volumes, RGBA16UI) draws into a target of the level's
  size in blocks, the view's slice of it, and names the texture its blocks go back to; a view of another block size, of a 2D
  texture or of the texture's own format does not;
- a draw with no target bound runs over the viewport's area; one whose target could not be made is left out.
And read from the sources: the replay binds through attachment_of, the blocks go back after a draw and a clear, and a draw into
a compressed volume is never left out while its pipeline is made.

    python -I -B gpu/d3d12/tests/test_d3d12_block_targets.py [--cxx clang++]
"""
import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

D3D12 = Path(__file__).resolve().parents[1]

PROGRAM = r'''
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <memory>

using UINT = unsigned;
enum DXGI_FORMAT { DXGI_FORMAT_UNKNOWN, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_UINT, DXGI_FORMAT_R32G32B32A32_UINT,
                   DXGI_FORMAT_D32_FLOAT };
enum { NVN_TEXTURE_TARGET_2D = 1, NVN_TEXTURE_TARGET_3D = 2 };
enum { RGBA8 = 1, RGBA16UI, RGBA32UI, BC4, BC5, ASTC };
struct D3D12_CPU_DESCRIPTOR_HANDLE { size_t ptr = 0; };
struct nvn_texdesc { int target = 0, format = 0; uint32_t width = 0, height = 0, depth = 1, levels = 1; int samples = 1; };
struct nvn_tex { uint64_t gpu = 0; nvn_texdesc d; };
struct nvn_view { bool set_levels, set_format, set_layers; int format, base_level, min_layer, nlayers; };
struct Target { nvn_texdesc d; bool depth = false; DXGI_FORMAT format = DXGI_FORMAT_UNKNOWN; };
static int fmt_bpb(int f, int* bw, int* bh) {
    *bw = *bh = f >= BC4 ? 4 : 1;
    return f == RGBA8 ? 4 : f == RGBA16UI || f == BC4 ? 8 : 16;
}
static struct { int (*fmt_bpb)(int, int*, int*); } host_s{fmt_bpb}, *host = &host_s;
struct SampleFormat { bool astc; };
static SampleFormat sample_format(int f) { return {f == ASTC}; }
static DXGI_FORMAT dxgi_format(int f, bool* depth, bool*) {
    *depth = false;
    return f == RGBA8 ? DXGI_FORMAT_R8G8B8A8_UNORM : f == RGBA16UI ? DXGI_FORMAT_R16G16B16A16_UINT
         : f == RGBA32UI ? DXGI_FORMAT_R32G32B32A32_UINT : DXGI_FORMAT_UNKNOWN;
}
static bool is_integer(DXGI_FORMAT f) { return f == DXGI_FORMAT_R16G16B16A16_UINT || f == DXGI_FORMAT_R32G32B32A32_UINT; }
static uint8_t color_type(DXGI_FORMAT f) { return is_integer(f) ? 2 : 1; }
static const D3D12_CPU_DESCRIPTOR_HANDLE null_rtv{1};

@STRUCTS@
struct State { float viewport[16][4]{}; };

static Target made;
static nvn_view through;
static Target* target_for(const nvn_tex* t) {   // (a target of any format with one: not of a compressed one)
    bool depth = false;
    if (!t || dxgi_format(t->d.format, &depth, &depth) == DXGI_FORMAT_UNKNOWN) return nullptr;
    made = {t->d, false, dxgi_format(t->d.format, &depth, &depth)};
    return &made;
}
static Attachment target_view(Target* t, const nvn_view* v) {
    Attachment a;
    through = v ? *v : nvn_view{};
    if (t) a.t = t, a.format = t->format, a.view.ptr = 7;
    return a;
}
@CUT@

static void show(const char* name, const Attachment& a) {
    std::printf("%s:", name);
    if (a.t) std::printf(" %ux%ux%u levels %u", a.t->d.width, a.t->d.height, a.t->d.depth, a.t->d.levels);
    if (a.blocks) std::printf(" slice %d+%d of level %u slice %u format %d", through.min_layer, through.nlayers, a.blocks->level,
                              a.blocks->slice, a.blocks->tex.d.format);
    std::printf("%s\n", a.missing ? " missing" : "");
}

int main() {
    nvn_tex noise{0x1000, {NVN_TEXTURE_TARGET_3D, BC4, 64, 64, 64, 3}};
    nvn_view raw{true, true, true, RGBA16UI, 0, 37, 1};
    show("slice", attachment_of(&noise, &raw));
    raw.base_level = 1, raw.min_layer = 99;
    show("mip", attachment_of(&noise, &raw));
    nvn_tex odd = noise;
    odd.d.width = 30;
    raw.base_level = 0, raw.min_layer = 0;
    show("odd", attachment_of(&odd, &raw));
    raw.format = RGBA32UI;
    show("wide", attachment_of(&noise, &raw));
    raw.format = RGBA16UI;
    nvn_tex flat = noise;
    flat.d.target = NVN_TEXTURE_TARGET_2D;
    show("flat", attachment_of(&flat, &raw));
    nvn_tex astc = noise;
    astc.d.format = ASTC, raw.format = RGBA32UI;
    show("astc", attachment_of(&astc, &raw));
    show("own", attachment_of(&noise, nullptr));
    nvn_tex plain{0x2000, {NVN_TEXTURE_TARGET_2D, RGBA8, 640, 360, 1, 1}};
    show("plain", attachment_of(&plain, nullptr));
    show("none", attachment_of(nullptr, nullptr));

    State s;
    s.viewport[0][0] = 8, s.viewport[0][2] = 120, s.viewport[0][1] = 64, s.viewport[0][3] = -64;
    const auto targets = [&](const char* name, const Attachment& c, const Attachment& z) {
        const Attachment color[8] = {c};
        DrawTargets g;
        const bool ok = draw_targets_or_bare(s, color, z, &g);
        std::printf("%s: %d %ux%u n %u once %d\n", name, ok, g.width, g.height, g.nrt, g.once);
    };
    targets("bare", {}, {});
    targets("lost", attachment_of(&noise, nullptr), {});
    targets("lost depth", {}, attachment_of(&noise, nullptr));
    targets("drawn", attachment_of(&plain, nullptr), {});
    raw.format = RGBA16UI;
    targets("volume", attachment_of(&noise, &raw), {});
}
'''

WANT = """slice: 16x16x64 levels 1 slice 37+1 of level 0 slice 37 format 4
mip: 8x8x32 levels 1 slice 31+1 of level 1 slice 31 format 4
odd: 8x16x64 levels 1 slice 0+1 of level 0 slice 0 format 4
wide: missing
flat: missing
astc: missing
own: missing
plain: 640x360x1 levels 1
none:
bare: 1 128x128 n 0 once 0
lost: 0 0x0 n 0 once 0
lost depth: 0 0x0 n 0 once 0
drawn: 1 640x360 n 1 once 0
volume: 1 16x16 n 1 once 1"""


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default="c++")
    a = p.parse_args()
    fails = []
    draw, texture, internal, replay = ((D3D12 / n).read_text(encoding="utf-8")
                                       for n in ("d3d_draw.cpp", "d3d_texture.cpp", "d3d_internal.h", "d3d_replay.cpp"))
    structs = [block(internal, "struct BlockSlice {") + ";", block(internal, "struct Attachment {\n") + ";",
               block(draw, "struct DrawTargets {") + ";"]
    cuts = [block(texture, "DXGI_FORMAT blocks_format("), block(texture, "Attachment attachment_of("),
            block(draw, "bool draw_targets("), block(draw, "bool draw_targets_or_bare(")]
    if between(replay, "case NOP_SET_RT:\n        if", "case NOP_CLEAR_COLOR:").count("attachment_of(") != 2:
        fails.append("d3d_replay.cpp: NOP_SET_RT binds the colour targets and the depth through attachment_of")
    if "blocks_back(a);" not in block(replay, "void clear_color("):
        fails.append("d3d_replay.cpp clear_color: a compressed volume's blocks go back after a clear")
    one = block(draw, "static bool draw_one(")
    if not 0 < one.rfind("DrawInstanced(") < one.find("blocks_back(color[i])"):
        fails.append("d3d_draw.cpp draw_one: a compressed volume's blocks go back after the draw")
    if "if (g.once) return false;" not in block(draw, "bool targets_persistent("):
        fails.append("d3d_draw.cpp targets_persistent: a draw into a compressed volume is never left out meanwhile")
    with tempfile.TemporaryDirectory(prefix="d3d12-block-targets-") as tmp:
        cpp, exe = Path(tmp) / "targets.cpp", Path(tmp) / "targets.exe"
        cpp.write_text(PROGRAM.replace("@STRUCTS@", "\n".join(structs)).replace("@CUT@", "\n".join(cuts)), encoding="utf-8")
        c = subprocess.run([a.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Wno-missing-field-initializers", str(cpp), "-o",
                            str(exe)] + (["-static"] if sys.platform == "win32" else []), capture_output=True, text=True)
        if c.returncode:
            print(c.stdout + c.stderr)
            raise SystemExit("FAIL: the harness does not build")
        r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
        got = r.stdout.strip()
        if r.returncode or got != WANT:
            fails.append("the targets (exit %d):\n%s\nnot:\n%s" % (r.returncode, got, WANT))
    for f in fails:
        print("FAIL: " + f)
    if fails:
        raise SystemExit(1)
    print("ok: compressed volumes drawn a texel a block into targets of their blocks, which go back after each draw and clear; a "
          "draw with no target runs over its viewport")


if __name__ == "__main__":
    main()
