"""What the Direct3D 12 back end draws of the game's UI (gpu/d3d12/d3d_ui.cpp): its pixel shader against the reference drawer
(game/crates/ui/src/reference.rs), and a frame with no quads.

  - ps_quad, cut out of the HLSL and compiled as C++ (Clang's vector types swizzle as HLSL's do), gives at each point of
    ui_quads.txt the colour the reference gives: every kind of quad, borders, a shadow's cut-out box, a gradient's falloff,
    a cut caption's side fade, and a picture's texel, which is straight alpha (blended as premultiplied, soft edges had a
    bright fringe). reference.rs's own test keeps that file as the reference draws;
  - a frame of mesh batches alone (a mod's Canvas of paths): the game's quads pointer is then an empty Rust Vec's, not null
    and not readable. The upload's source, cut out of draw(), is never that pointer.

A compiler other than Clang has no such vectors: clang++ is looked for beside it, and without one the shader's part is skipped.

    python -I -B gpu/d3d12/tests/test_d3d12_ui_shader.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
UI = ROOT / "gpu" / "d3d12" / "d3d_ui.cpp"
QUADS = Path(__file__).resolve().parent / "ui_quads.txt"

SHADER = r"""
#include <cmath>
#include <cstdio>
#include <initializer_list>
namespace hlsl {
typedef unsigned uint;
typedef float float2 __attribute__((ext_vector_type(2)));
typedef float float3 __attribute__((ext_vector_type(3)));
typedef float float4 __attribute__((ext_vector_type(4)));
template <class T> constexpr int count_of = sizeof(T) / sizeof(float);
template <class T> T each(T v, float (*f)(float)) { for (int i = 0; i < count_of<T>; i++) v[i] = f(v[i]); return v; }
float2 mk2(float x, float y) { float2 v; v.x = x, v.y = y; return v; }
float4 mk4(float x, float y, float z, float w) { float4 v; v.x = x, v.y = y, v.z = z, v.w = w; return v; }
float4 mk4(float3 a, float w) { return mk4(a.x, a.y, a.z, w); }
#define VECTORS(X) X(float2) X(float3) X(float4)
float min(float a, float b) { return a < b ? a : b; }
float max(float a, float b) { return a > b ? a : b; }
float clamp(float v, float a, float b) { return min(max(v, a), b); }
float saturate(float v) { return clamp(v, 0, 1); }
float frac(float v) { return v - std::floor(v); }
float sign(float v) { return v > 0 ? 1.0f : v < 0 ? -1.0f : 0.0f; }
float abs(float v) { return std::fabs(v); }
float lerp(float a, float b, float t) { return a + (b - a) * t; }
using std::sqrt, std::exp, std::floor, std::pow;
#define OF(T) \
    T max(T a, float b) { for (int i = 0; i < count_of<T>; i++) a[i] = max(a[i], b); return a; } \
    T saturate(T a) { return each(a, [](float v) { return saturate(v); }); } \
    T abs(T a) { return each(a, [](float v) { return abs(v); }); } \
    T floor(T a) { return each(a, [](float v) { return std::floor(v); }); } \
    T pow(T a, float b) { for (int i = 0; i < count_of<T>; i++) a[i] = std::pow(a[i], b); return a; } \
    T lerp(T a, T b, float t) { return a + (b - a) * t; } \
    float dot(T a, T b) { float s = 0; for (int i = 0; i < count_of<T>; i++) s += a[i] * b[i]; return s; } \
    float length(T a) { return std::sqrt(dot(a, a)); }
VECTORS(OF)
float2 lerp(float2 a, float2 b, float2 t) { return a + (b - a) * t; }
template <class T> bool any(T v) { for (int i = 0; i < (int)(sizeof(T) / 4); i++) if (v[i]) return true; return false; }
template <class T> bool all(T v) { for (int i = 0; i < (int)(sizeof(T) / 4); i++) if (!v[i]) return false; return true; }
#define float2(...) mk2(__VA_ARGS__)
#define float4(...) mk4(__VA_ARGS__)
struct Quad { float4 rect, uv, color, border_color, radii, border; float blur; uint kind, clip, pad; };
struct Clip { float4 rect, round, radii; };
struct V { float2 p; uint q; };
Quad quads[1];
Clip clips[1];
uint mode = 0, tex_kind = 0;
float alpha = 1;
int smp;
struct { float4 texel; float4 Sample(int, float2) { return texel; } } tex;
@shader@
#undef float2
#undef float4
}  // namespace hlsl
using namespace hlsl;
int main(int, char** argv) {
    FILE* f = std::fopen(argv[1], "r");
    if (!f) return 2;
    int bad = 0, n = 0;
    float v[33];
    for (;; n++) {
        int got = 0;
        for (float& x : v) got += std::fscanf(f, "%f", &x) == 1;
        if (got != 33) break;
        Quad& q = quads[0];
        q = {};
        tex_kind = (uint)v[0], q.kind = (uint)v[1], q.blur = v[2];
        float4* const parts[] = {&q.rect, &q.uv, &q.color, &q.border_color, &q.radii, &q.border};
        for (int i = 0; i < 24; i++) (*parts[i / 4])[i % 4] = v[3 + i];
        hlsl::tex.texel = tex_kind == 1 ? mk4(0.4f, 0, 0, 1) : mk4(0.9f, 0.5f, 0.1f, 0.25f);
        const float4 c = ps_quad(V{mk2(v[27], v[28]), 0});
        for (int i = 0; i < 4; i++)
            if (!(std::fabs((float)c[i] - v[29 + i]) < 5e-4f)) {
                std::printf("FAIL: line %d: kind %u, texture %u, at %g, %g: %.4f %.4f %.4f %.4f, the reference %.4f %.4f %.4f %.4f\n",
                            n + 1, q.kind, tex_kind, v[27], v[28], c.x, c.y, c.z, c.w, v[29], v[30], v[31], v[32]);
                bad++;
                break;
            }
    }
    if (n < 60) return std::printf("FAIL: %d points read\n", n), 1;
    return bad ? 1 : 0;
}
"""

UPLOAD = r"""
#include <cstdint>
#include <cstdio>
struct LsUiQuad { float f[28]; };
struct LsUiClip { float f[12]; };
struct LsUiFrame { const LsUiQuad* quads; uint32_t nquads; };
const void* source; uint64_t bytes;
bool put(const void* src, uint64_t n) { source = src, bytes = n; return true; }
void upload(const LsUiFrame* f) {
    static const LsUiClip kWhole{};
    (void)kWhole;
    const uint64_t qn = (uint64_t)f->nquads * sizeof(LsUiQuad);
    @empty@
    put(@quads@);
}
int main() {
    const LsUiQuad* const dangling = reinterpret_cast<const LsUiQuad*>(4);   // (an empty Vec's as_ptr())
    const LsUiFrame none{dangling, 0};
    upload(&none);
    if (source == dangling) return std::puts("FAIL: a frame with no quads: 112 bytes read from the empty list's pointer"), 1;
    const LsUiQuad two[2]{};
    const LsUiFrame some{two, 2};
    upload(&some);
    if (source != two || bytes != sizeof two) return std::puts("FAIL: a frame's quads are not what is uploaded"), 1;
    return 0;
}
"""


def run(cxx, code, *args):
    static = ["-static"] if os.name == "nt" else []
    with tempfile.TemporaryDirectory(prefix="d3d12-ui-shader-") as tmp:
        src, exe = Path(tmp) / "t.cpp", Path(tmp) / "t.exe"
        src.write_text(code, encoding="utf-8")
        r = subprocess.run([cxx, "-std=c++20", "-O1", "-w", str(src), "-o", str(exe)] + static, capture_output=True, text=True,
                           timeout=300)
        if r.returncode:
            print(r.stderr.strip()[:4000])
            print("FAIL: the check does not build")
            return False
        r = subprocess.run([str(exe), *args], capture_output=True, text=True, timeout=60)
        print(r.stdout.strip()) if r.stdout.strip() else None
        return r.returncode == 0


def clang(cxx):
    for c in (cxx, "clang++"):
        if shutil.which(c) and "clang" in subprocess.run([c, "--version"], capture_output=True, text=True, timeout=60).stdout:
            return c
    return None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    ui = UI.read_text(encoding="utf-8")
    first = re.search(r"put\((\(?[^\n]*f->quads[^\n]*?), &qb, &qa\)", ui).group(1)
    empty = re.search(r"static const LsUiQuad \w+\{\};", ui)
    ok = run(args.cxx, UPLOAD.replace("@quads@", first).replace("@empty@", empty.group(0) if empty else ""))
    hlsl = between(ui, "// (the signed distance to a rounded rect", "struct MIn {").replace(" : SV_Target", "")
    hlsl = re.sub(r"(?<![\w.])(\d+\.\d+(?:e-?\d+)?|\d+e-?\d+)(?![\w.])", r"\1f", hlsl)   # (HLSL's literals are floats)
    c = clang(args.cxx)
    if c:
        ok = run(c, SHADER.replace("@shader@", hlsl), str(QUADS)) and ok
    if not ok:
        print("FAIL: the game's UI on Direct3D 12")
        return 1
    print("PASS: the UI's shader draws the reference's colours" if c else "PASS (the shader's part skipped: no Clang)", end="")
    print("; a frame with no quads uploads none of the game's pointer")
    return 0


if __name__ == "__main__":
    sys.exit(main())
