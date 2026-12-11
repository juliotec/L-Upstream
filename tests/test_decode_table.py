"""The Maxwell insn Decode must not scan all 283 opcodes for every insn.

Decode turns a 64-bit insn into an Opcode. Every opcode's 16-bit encoding
specifies the top 3 bits of the opcode field (bits 63, 62, 61 of the insn), so
an insn can only match an opcode in the group its own top 3 bits select. The
change replaces the linear scan over all 283 opcodes with a two-level table:
the 283 (mask, value, opcode) entries, precomputed at compile time, stable
sorted by that group, so each group is a contiguous run and Decode scans only
its own run (the first match winning).

The fixture cuts the real Decode (and the table it reads) from the source and
compiles it against a counting proxy for the insn: every (insn & mask) ==
value comparison the cut code makes is counted. It then decodes every one of
the 65536 16-bit fields and checks (a) the cut Decode agrees with a
self-written linear scan over the real encodings (the reference), and (b) the
most comparisons any one field took is below the 283 a full scan takes. The
linear scan hits 283 on a field that matches no opcode (NOP); the table hits
at most the size of the biggest group.

    python -I -B tests/test_decode_table.py [--cxx g++]
"""
import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "gpu" / "vk" / "eden" / "shader_recompiler" / "frontend" / "maxwell" / "decode.cpp"
MAXWELL = ROOT / "gpu" / "vk" / "eden" / "shader_recompiler" / "frontend" / "maxwell"

FIXTURE = r"""
#include <array>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <utility>

#include "common/assert.h"
#include "common/common_types.h"

namespace Shader::Maxwell {

// Stand-in for the Opcode enum: the real opcodes.h pulls in fmt. It is the
// same X-macro over maxwell.inc, so the names (and their order) match.
enum class Opcode {
#define INST(name, cute, encode) name,
#include "maxwell.inc"
#undef INST
};

@@MASK@@

// A counting proxy for the insn. Decode is cut with its parameter typed as
// this, so every (insn & mask) == value comparison it makes goes through
// P2::operator==, which counts. P has no conversion to u64, so the built-in
// operators never compete with the proxy's.
int g_comparisons = 0;

struct P2 {
    u64 v;
    bool operator==(u64 o) const {
        g_comparisons++;
        return v == o;
    }
};

struct P {
    u64 v;
    P(u64 x) : v(x) {}
    u64 operator>>(int n) const { return v >> n; }
    P2 operator&(u64 m) const { return { v & m }; };
};

@@TABLE@@

@@DECODE@@

// The ground truth: a linear scan over the encodings, in X-macro order, the
// first match winning, as Decode did before the table. It uses the real
// consteval MaskValueFromEncoding, so it is the same reference the cut code
// is measured against.
Opcode ReferenceDecode(u64 insn) {
#define INST(name, cute, encode) \
    if (auto const p = MaskValueFromEncoding(encode); (insn & p.first) == p.second) \
        return Opcode::name;
#include "maxwell.inc"
#undef INST
    return Opcode::NOP;
}

} // namespace Shader::Maxwell

int main() {
    using namespace Shader::Maxwell;
    size_t total = 0;
#define INST(name, cute, encode) ++total;
#include "maxwell.inc"
#undef INST
    size_t max_comparisons = 0;
    int mismatches = 0;
    for (u32 f = 0; f < 65536; ++f) {
        u64 insn = u64(f) << 48;
        g_comparisons = 0;
        auto a = DecodeCounted(P(insn));
        auto b = ReferenceDecode(insn);
        if (a != b) {
            if (mismatches < 8)
                std::printf("mismatch field %u: cut=%d ref=%d\n", f, int(a), int(b));
            mismatches++;
        }
        if (size_t(g_comparisons) > max_comparisons)
            max_comparisons = size_t(g_comparisons);
    }
    if (mismatches) {
        std::printf("FAIL: %d of 65536 fields decode differently from the linear scan\n", mismatches);
        return 1;
    }
    std::printf("all 65536 fields agree with the linear scan; max comparisons per field: %zu of %zu\n",
                max_comparisons, total);
    if (max_comparisons >= total) {
        std::printf("FAIL: the worst field took %zu comparisons, a full scan of all %zu opcodes\n",
                    max_comparisons, total);
        return 1;
    }
    return 0;
}
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args()
    source = SRC.read_text(encoding="utf-8")
    mask = block(source, "consteval std::pair<u64, u64> MaskValueFromEncoding")
    # The table lives in the anonymous namespace, which only the table branch has;
    # on the linear-scan source the cut is empty and Decode scans the X-macro.
    try:
        table = block(source, "namespace {")
    except SystemExit:
        table = ""
    decode = block(source, "Opcode Decode(u64 insn)").replace(
        "Opcode Decode(u64 insn)", "Opcode DecodeCounted(P insn)", 1)
    fixture = FIXTURE.replace("@@MASK@@", mask).replace("@@TABLE@@", table).replace("@@DECODE@@", decode)
    vk = ROOT / "gpu" / "vk"
    with tempfile.TemporaryDirectory(prefix="decode-table-") as tmp:
        tmp = Path(tmp)
        cpp, exe = tmp / "fixture.cpp", tmp / "fixture.exe"
        cpp.write_text(fixture, encoding="utf-8")
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra",
                            "-I" + str(vk / "compat"), "-I" + str(vk / "eden"),
                            "-I" + str(MAXWELL), str(cpp), "-o", str(exe)],
                           capture_output=True, text=True, timeout=600)
        if r.returncode:
            print(r.stdout + r.stderr)
            raise SystemExit("FAIL: the fixture did not build")
        r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
        print(r.stdout, end="")
        if r.returncode:
            print(r.stderr, end="")
            out_lines = r.stdout.strip().splitlines()
            raise SystemExit(out_lines[-1] if out_lines else "FAIL: the fixture failed")
    print("PASS: the decode table decodes every field as the linear scan does, in fewer comparisons")


if __name__ == "__main__":
    main()
