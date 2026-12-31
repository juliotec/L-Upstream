"""The characters' own motion for Intel XeSS on the Direct3D 12 back end (gpu/d3d12/d3d_actor.cpp): which vertex layouts are a
skinned draw's and where they keep the bones (gpu/d3d12/skin_layout.h, compiled here), the shader's format bits against
gpu/vk/dlss_actor.h's, its constants against the C++ structs', and the frame chain drawing it between the camera's motion and XeSS.
Before it, a walking character had the motion of the ground behind it, and left afterimages. No game or GPU.

python -I -B gpu/d3d12/tests/test_d3d12_actor_motion.py [--cxx g++]
"""
import argparse
import re
import subprocess
import tempfile
from pathlib import Path

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
D3D12 = ROOT / "gpu" / "d3d12"

PROGRAM = r"""
#include "gpu/d3d12/skin_layout.h"
#include <cstdio>
using namespace d3d;
using namespace dlss_actor;
enum : uint32_t { NONE, RGB32F, RGBA16F, R8, RG8, RGBA8, R8UI, RG8UI, RGBA8UI, R16UI, RGBA16UI, OTHER };
static const SkinFormats F{RGB32F, RGBA16F, R8, RG8, RGBA8, R8UI, RG8UI, RGBA8UI, R16UI, RGBA16UI};
static int bad = 0;
static void is(const char* what, bool ok) { if (!ok) bad++, std::printf("wrong: %s\n", what); }
int main() {
    SkinLayout k;
    SkinAttr a[8]{};
    a[0] = {RGB32F, 0, 0}, a[4] = {RGBA8, 12, 0}, a[6] = {RGBA8UI, 16, 0};
    is("four bones, byte joints", skin_layout(a, 7, F, &k) && k.sets == 1 && k.formats == kByteJoints && k.weights[0] == 12 && k.joints[0] == 16);
    a[5] = {R8, 21, 0}, a[7] = {R16UI, 22, 0};
    is("a fifth bone", skin_layout(a, 8, F, &k) && k.sets == 2 && k.formats == (kByteJoints | kSingle << 1) && k.weights[1] == 21 && k.joints[1] == 22);
    a[5] = {RGBA8, 24, 0}, a[7] = {RGBA16UI, 28, 0}, a[0].fmt = RGBA16F;
    is("eight bones, a half position", skin_layout(a, 8, F, &k) && k.sets == 2 && k.formats == (kHalfPosition | kByteJoints) && k.joints[1] == 28);
    SkinAttr r[8]{};
    r[0] = {RGB32F, 0, 0}, r[6] = {R8UI, 13, 0};
    is("a rigid model", skin_layout(r, 7, F, &k) && k.sets == 1 && k.formats == (kSingle | kNoWeight | kByteJoints) && k.joints[0] == 13);
    r[4] = {RG8, 14, 0}, r[6] = {RG8UI, 17, 0};
    is("two bones", skin_layout(r, 7, F, &k) && k.sets == 1 && k.formats == (kPair | kByteJoints) && k.weights[0] == 14);
    is("no joints", !skin_layout(r, 6, F, &k));
    r[6] = {OTHER, 17, 0};
    is("another format", !skin_layout(r, 7, F, &k) && !k.sets);
    a[6].stream = 1;
    is("joints in another stream", !skin_layout(a, 8, F, &k));
    a[6].stream = 0, a[0].fmt = OTHER;
    is("another position", !skin_layout(a, 8, F, &k));
    return bad != 0;
}
"""


def block(text, start, end):
    at = text.index(start) + len(start)
    return text[at:text.index(end, at)]


def words(body, sizes):
    """The 32-bit words of a block's declarations (an array's count read from its brackets)"""
    n = 0
    for decl in re.sub(r"//[^\n]*", "", body).split(";"):
        m = re.match(r"\s*(\w+)\s+(.*)", decl, re.S)
        if m:
            for name in m[2].split(","):
                count = re.search(r"\[(\d+)\]", name)
                n += sizes[m[1]] * (int(count[1]) if count else 1)
    return n


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args()
    source = (D3D12 / "d3d_actor.cpp").read_text(encoding="utf-8")
    sizes = {"int": 1, "uint": 1, "uint2": 2, "float2": 2, "float4": 4, "int32_t": 1, "uint32_t": 1, "float": 1}
    for name, shader, cpp in (("Draw", "cbuffer Draw : register(b0) {", "struct Draw {"),
                              ("Head", "cbuffer Head : register(b1) {", "struct Head {")):
        a, b = words(block(source, shader, "};"), sizes), words(block(source, cpp, "};"), sizes)
        if a != b or not a:
            raise SystemExit("%s: %d words in the shader, %d in the C++" % (name, a, b))
    header = (ROOT / "gpu" / "vk" / "dlss_actor.h").read_text(encoding="utf-8")
    for name, use in (("kHalfPosition", "formats & %du"), ("kByteJoints", "formats & (%du << s)"), ("kSingle", "formats & (%du << s)"),
                      ("kPair", "formats & (%du << s)"), ("kNoWeight", "formats & (%du << s)")):
        value = int(re.search(name + r" = (\d+)", header)[1])
        if use % value not in source:
            raise SystemExit("the shader does not read %s as %d" % (name, value))
    chain = (D3D12 / "d3d_temporal.cpp").read_text(encoding="utf-8")
    order = [chain.find(s) for s in ("const bool prepped = prepare(s.depth);", "actor_draw(actors);", "xess_execute(cmd_direct(), f)")]
    if -1 in order or order != sorted(order) or "list_state_lost();" not in chain[order[1]:order[2]]:
        raise SystemExit("the characters' motion is not drawn between the camera's motion and XeSS: %s" % order)
    # (a view goes through the recorder's thread; own_list waits for it, and the list reads the target's view as it is set)
    order = [source.find(s) for s in ("view_rtv(k.motion", "ok ? own_list()", "OMSetRenderTargets(")]
    if -1 in order or order != sorted(order):
        raise SystemExit("the target's view is not written before the recorder is waited for: %s" % order)
    with tempfile.TemporaryDirectory(prefix="d3d12-actor-") as tmp:
        src, exe = Path(tmp) / "t.cpp", Path(tmp) / "t"
        src.write_text(PROGRAM, encoding="utf-8")
        subprocess.run([args.cxx, "-std=c++20", "-Wall", "-Wextra", "-Werror", "-I", str(ROOT), str(src), "-o", str(exe)], check=True)
        subprocess.run([str(exe)], check=True)
    print("ok: a skinned draw's layouts read, the shader's constants and format bits the C++'s, the motion drawn before XeSS")


if __name__ == "__main__":
    main()
