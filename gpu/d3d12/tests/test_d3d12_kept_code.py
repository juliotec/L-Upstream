"""A program the game frees keeps its code while a recording still binds it (gpu/d3d12/d3d_shader.cpp, docs/d3d12.md section 3).

program_released let the code go, and a recording made before the release and replayed after it read the stages from the
program's memory again, where the game may have written another shader, or which it may have given back.
  - program_released, programs_kept_drop, kept_control, codes_of and read_stage_bytes are cut out of the source and run on a
    made-up memory and a made-up host:
      released while a recording binds it, then its memory written: the draw gets the code as it was, drawn with before or not;
      the compute layout's control section is the kept one; released twice, the first release's bytes stay;
      bound by nothing: let go at once, and the memory read again if a draw asks;
      a stage whose bytes were gone at the release has no code, never what is there now;
      let go at a present only once no recording and no queue's state binds it;
  - the layout (d3d_bank.cpp) asks for the kept control section, and the present lets go.

    python -I -B gpu/d3d12/tests/test_d3d12_kept_code.py [--cxx clang++]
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
D3D12 = Path(__file__).resolve().parents[1]
CUTS = ["bool read_stage_bytes(const nvn_stage_data& sd, StageBytes& b, int (*read)(uint64_t gpu, void* dst, uint64_t n)) {",
        "const std::vector<Code>& codes_of(const State& s) {", "void program_released(const nvn_prog* p) {",
        "void programs_kept_drop(bool (*bound)(uint64_t serial)) {",
        "int kept_control(uint64_t serial, uint16_t stage, uint8_t* ctl, size_t n) {"]

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>
constexpr uint32_t kControlSize = 0xd8;
struct nvn_stage_data { uint64_t data = 0, control = 0; };
struct nvn_prog { uint64_t serial = 0; uint32_t nstage = 0; nvn_stage_data sd[6]; };
struct State { bool has_prog = true; nvn_prog prog; };
struct Code { bool ok = true; int stage = 5; std::string why; int byte = 0; };
static std::vector<uint8_t> mem(0x4000);
static bool given_back;   // (the memory decommitted: no read works)
static int live_reads, binds;
static int gpu_read(uint64_t a, void* d, uint64_t n) { return live_reads++, given_back ? 0 : (std::memcpy(d, &mem[a], n), 1); }
static int snapshot(uint64_t a, void* d, uint64_t n) { return given_back ? 0 : (std::memcpy(d, &mem[a], n), 1); }
static int program_bound(uint64_t) { return binds; }
struct Host {
    int (*gpu_read)(uint64_t, void*, uint64_t);
    int (*nvn_program_bound)(uint64_t);
    int (*nvn_gpu_snapshot)(uint64_t, void*, uint64_t);
};
static const Host table{gpu_read, program_bound, snapshot};
static const Host* host = &table;
static void logf(const char*, ...) {}
static bool control_end(const uint8_t* ctl, uint32_t* end) { return ctl[0] == 0x34 && (*end = 16, true); }
static Code parse_code(const uint8_t*, const std::vector<uint8_t>& area) { Code c; return c.byte = area[0], c; }
struct StageBytes {
    uint8_t control[kControlSize];
    std::vector<uint8_t> area;
};
std::mutex shader_mu, kept_mu;
std::unordered_map<uint64_t, std::vector<Code>> codes;
std::unordered_map<uint64_t, std::vector<StageBytes>> kept;
std::atomic<size_t> kept_n{0};
@@CUTS@@
static int bad;
#define CHECK(x) ((x) ? (void)0 : (void)(bad = 1, std::printf("not so, line %d: %s\n", __LINE__, #x)))
static State program(uint64_t serial, uint8_t code, uint8_t layout) {
    State s;
    s.prog.serial = serial, s.prog.nstage = 1;
    s.prog.sd[0].data = 0x2000, s.prog.sd[0].control = 0x1000;
    std::memset(&mem[0x1000], 0, kControlSize);
    mem[0x1000] = 0x34, mem[0x1000 + 0x56] = 5, mem[0x1000 + 0xb1] = layout;
    std::memset(&mem[0x2000], code, 16);
    return s;
}
static int byte_of(const State& s) { const auto& v = codes_of(s); return v.empty() ? -1 : v[0].byte; }
static bool none(uint64_t) { return false; }
static bool some(uint64_t) { return true; }
int main() {
    uint8_t ctl[0xb8];
    // (freed before any draw, a recording binding it, its memory another shader's since)
    State s = program(1, 11, 3);
    binds = 2;
    CHECK(kept_control(1, 5, ctl, sizeof ctl) == -1);
    program_released(&s.prog);
    program(1, 99, 7);
    const int reads = live_reads;
    CHECK(byte_of(s) == 11 && live_reads == reads);
    CHECK(kept_control(1, 5, ctl, sizeof ctl) == 1 && ctl[0xb1] == 3 && kept_control(1, 1, ctl, sizeof ctl) == 0);
    program_released(&s.prog);   // (again)
    codes.clear();
    CHECK(byte_of(s) == 11);
    // (let go once neither a recording nor a queue's state binds it)
    programs_kept_drop(none);
    CHECK(kept.size() == 1);
    binds = 1;
    programs_kept_drop(some);
    CHECK(kept.size() == 1);
    programs_kept_drop(none);
    CHECK(kept.empty() && codes.empty() && kept_n == 0 && kept_control(1, 5, ctl, sizeof ctl) == -1);
    // (drawn with before: that code stays)
    s = program(2, 22, 1), binds = 2;
    CHECK(byte_of(s) == 22);
    program_released(&s.prog);
    program(2, 99, 7);
    CHECK(byte_of(s) == 22);
    // (bound by nothing: gone)
    s = program(3, 33, 1), binds = 0;
    CHECK(byte_of(s) == 33);
    program_released(&s.prog);
    CHECK(!kept.count(3) && !codes.count(3));
    // (its bytes gone by the release: no code, whatever is there later)
    s = program(4, 44, 1), binds = 2, given_back = true;
    program_released(&s.prog);
    given_back = false;
    CHECK(byte_of(s) == -1);
    return bad;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    src, fails = (D3D12 / "d3d_shader.cpp").read_text(encoding="utf-8"), []
    missing = [c for c in CUTS if c not in src]
    if missing:
        print("FAIL: a freed program's code is read from its memory again: no %s" % missing[0])
        return 1
    if "kept_control(s.prog.serial, 5, ctl, sizeof ctl) > 0) l = cs_layout_of(ctl + 0x58);" not in (
            D3D12 / "d3d_bank.cpp").read_text(encoding="utf-8"):
        fails.append("cs_layout: a freed program's layout read from its memory")
    if "programs_released_drop();" not in (D3D12 / "d3d_present.cpp").read_text(encoding="utf-8"):
        fails.append("the present: the kept code never let go")
    with tempfile.TemporaryDirectory(prefix="d3d12-kept-code-") as temporary:
        at, exe = Path(temporary) / "kept.cpp", Path(temporary) / "kept.exe"
        at.write_text(HARNESS.replace("@@CUTS@@", "\n".join(block(src, c) for c in CUTS)), encoding="utf-8")
        static = ["-static"] if os.name == "nt" else []   # (llvm-mingw's C++ runtime is a DLL off PATH)
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", str(at), "-o", str(exe)] + static, capture_output=True, text=True,
                           timeout=600)
        if r.returncode:
            print(r.stderr[:3000])
            fails.append("the kept code does not build")
        else:
            r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
            if r.returncode:
                fails.append("the wrong code: " + r.stdout.strip())
    for f in fails:
        print("FAIL: " + f)
    if fails:
        return 1
    print("PASS: a freed program draws with the code it had while a recording or a queue binds it, and is let go after")
    return 0


if __name__ == "__main__":
    sys.exit(main())
