"""D3D12 mesh fallback shared-warp selection (gpu/d3d12/d3d_shader.cpp) and records counter tail sizing (d3d_draw.cpp).

On GPUs whose wave width is not fixed at 32 lanes (Intel Arc A750: 8..32, B580: 16..32), Mesa's spirv_to_dxil cannot pin compute
wave size to 32 and Intel's driver compiles heavy mesh fallback stages at 8 or 16 lanes, splitting each 32-lane guest warp
and making foliage flicker/jump every frame. Enabling Shader::Backend::SPIRV::mesh_fallback_shared_warp moves mesh fallback
ballots, votes and shuffles into workgroup memory across all 32 guest lanes, and allocates WARP_COUNTER_BYTES at the tail of
each fallback records buffer.

Cuts mesh_shared_warp_wanted out of gpu/d3d12/d3d_shader.cpp and fallback_records_bytes out of gpu/d3d12/d3d_draw.cpp,
compiles them into a C++ harness, and checks translator_init, translator_stamp, fallback_ready and batch_slot wiring.

    python -I -B gpu/d3d12/tests/test_d3d12_mesh_shared_warp.py [--cxx g++]
"""
import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from srccut import block

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
SHADER_CPP = ROOT / "gpu" / "d3d12" / "d3d_shader.cpp"
DRAW_CPP = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"

HARNESS = r"""
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>

namespace Shader::Backend::SPIRV {
constexpr uint32_t MESH_FALLBACK_HEADER_WORDS = 8;
constexpr uint32_t MESH_FALLBACK_RECORD_WORDS = 33554424;
constexpr uint32_t WARP_COUNTER_BYTES = 16;
bool g_counters = false;
bool MeshFallbackCounters() { return g_counters; }
}  // namespace Shader::Backend::SPIRV

// ---- cut from gpu/d3d12/d3d_shader.cpp ----
@WANTED_FN@

// ---- cut from gpu/d3d12/d3d_draw.cpp ----
@RECORDS_FN@

int main() {
    struct Case {
        uint32_t wave_min;
        uint32_t wave_max;
        const char* env;
        bool want;
        const char* why;
    };
    const Case cases[] = {
        {8,  32, nullptr, true,  "Intel Arc A750 (8..32 waves) defaults to shared warp"},
        {16, 32, nullptr, false, "Intel Arc B580 (16..32 waves) defaults to the GPU's own waves"},
        {16, 32, "1",     true,  "RX_D3D12_MESH_SHARED_WARP=1 forces shared warp on a B580"},
        {32, 64, nullptr, true,  "mixed 32/64-lane waves default to shared warp"},
        {64, 64, nullptr, true,  "64-lane waves default to shared warp"},
        {32, 32, nullptr, false, "fixed 32-lane waves keep native subgroup ops"},
        {32, 32, "",      false, "empty override leaves fixed-32 detection in control"},
        {8,  32, "",      true,  "empty override leaves A750 detection in control"},
        {8,  32, "0",     false, "RX_D3D12_MESH_SHARED_WARP=0 turns shared warp off"},
        {8,  32, "off",   false, "RX_D3D12_MESH_SHARED_WARP=off turns shared warp off"},
        {16, 32, "false", false, "RX_D3D12_MESH_SHARED_WARP=false turns shared warp off"},
        {16, 32, "no",    false, "RX_D3D12_MESH_SHARED_WARP=no turns shared warp off"},
        {32, 32, "1",     true,  "RX_D3D12_MESH_SHARED_WARP=1 forces shared warp on"},
        {32, 32, "on",    true,  "RX_D3D12_MESH_SHARED_WARP=on forces shared warp on"},
    };
    int fails = 0;
    for (const Case& c : cases) {
        const bool got = mesh_shared_warp_wanted(c.wave_min, c.wave_max, c.env);
        if (got != c.want) {
            std::fprintf(stderr, "FAIL: (%u..%u, env=%s): got %d, want %d (%s)\n",
                         c.wave_min, c.wave_max, c.env ? c.env : "<null>", (int)got, (int)c.want, c.why);
            fails++;
        }
    }

    const uint64_t base = (uint64_t)(Shader::Backend::SPIRV::MESH_FALLBACK_HEADER_WORDS +
                                     Shader::Backend::SPIRV::MESH_FALLBACK_RECORD_WORDS) * 4;
    Shader::Backend::SPIRV::g_counters = false;
    if (fallback_records_bytes() != base) {
        std::fprintf(stderr, "FAIL: fallback_records_bytes without counters: got %llu, want %llu\n",
                     (unsigned long long)fallback_records_bytes(), (unsigned long long)base);
        fails++;
    }
    Shader::Backend::SPIRV::g_counters = true;
    const uint64_t with_counters = base + Shader::Backend::SPIRV::WARP_COUNTER_BYTES;
    if (fallback_records_bytes() != with_counters) {
        std::fprintf(stderr, "FAIL: fallback_records_bytes with counters: got %llu, want %llu\n",
                     (unsigned long long)fallback_records_bytes(), (unsigned long long)with_counters);
        fails++;
    }
    return fails ? 1 : 0;
}
"""


def check_wiring(shader_src, draw_src):
    fails = []
    init_body = block(shader_src, "void translator_init() {", str(SHADER_CPP))
    for need in (
        "mesh_fallback_shared_warp",
        "mesh_shared_warp_wanted",
        "dev.caps.wave_min",
        "dev.caps.wave_max",
        '"RX_D3D12_MESH_SHARED_WARP"',
    ):
        if need not in init_body:
            fails.append("translator_init is missing %s" % need)

    stamp_body = block(shader_src, "uint64_t translator_stamp() {", str(SHADER_CPP))
    if "mesh_fallback_shared_warp" not in stamp_body:
        fails.append("translator_stamp does not hash mesh_fallback_shared_warp")

    counters = block(draw_src, "void fallback_warp_counters(int64_t present) {", str(DRAW_CPP))
    if "WARP_COUNTER_WAITS" not in counters or "logf(" not in counters:
        fails.append("the shared warp's waits that gave up are not logged")
    present = (SHADER_CPP.parent / "d3d_present.cpp").read_text(encoding="utf-8")
    if not 0 < present.find("fallback_warp_counters(number);") < present.find("const uint64_t gpu = cmd_flush();"):
        fails.append("present() does not copy the shared warp's counters before the frame's lists are sent")

    for fn in ("bool fallback_ready(uint64_t payload) {", "ID3D12Resource* batch_slot(uint32_t k) {"):
        fn_body = block(draw_src, fn, str(DRAW_CPP))
        if "translator_init()" not in fn_body:
            fails.append("%s does not ensure translator_init() before sizing records" % fn)
        if "fallback_records_bytes()" not in fn_body:
            fails.append("%s does not size records via fallback_records_bytes()" % fn)
    return fails


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--cxx", default="c++")
    args = parser.parse_args()

    shader_src = SHADER_CPP.read_text(encoding="utf-8")
    draw_src = DRAW_CPP.read_text(encoding="utf-8")

    wanted_fn = block(shader_src, "bool mesh_shared_warp_wanted(", str(SHADER_CPP))
    records_fn = block(draw_src, "uint64_t fallback_records_bytes() {", str(DRAW_CPP))

    fails = check_wiring(shader_src, draw_src)
    with tempfile.TemporaryDirectory(prefix="d3d12-mesh-shared-warp-") as td:
        tmp = Path(td)
        cpp = tmp / "test.cpp"
        exe = tmp / ("test.exe" if os.name == "nt" else "test")
        cpp.write_text(
            HARNESS.replace("@WANTED_FN@", wanted_fn).replace("@RECORDS_FN@", records_fn),
            encoding="utf-8",
        )
        compile_cmd = [args.cxx, "-std=c++20", "-O2", "-Wall", "-Wextra", "-Werror", str(cpp), "-o", str(exe)]
        if os.name == "nt":
            compile_cmd.append("-static")
        for cmd in (compile_cmd, [str(exe)]):
            res = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=120)
            if res.stdout:
                print(res.stdout, end="")
            if res.stderr:
                print(res.stderr, end="", file=sys.stderr)
            if res.returncode != 0:
                fails.append("%s exited with %d" % (Path(cmd[0]).name, res.returncode))
                break

    for f in fails:
        print("FAIL: " + f, file=sys.stderr)
    if fails:
        raise SystemExit(1)
    print("ok: D3D12 mesh fallback enables shared warp on non-32-fixed wave GPUs and allocates WARP_COUNTER_BYTES")


if __name__ == "__main__":
    main()
