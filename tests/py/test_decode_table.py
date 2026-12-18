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
self-written linear scan over the real encodings (the reference), (b) the
decoder's own fallback path lines up with the reference's match path field for
field (a valid NOP - a real match - is told from a decode miss - the no-match
fallback - by the flags, not by the returned opcode), and (c) the most
comparisons any one field took is below the 283 a full scan takes. The linear
scan hits 283 on a field that matches no opcode (NOP); the table hits at most
the size of the biggest group.

    python -I -B tests/py/test_decode_table.py [--cxx g++]
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from tests.py.support import block   # noqa: E402

SRC = ROOT / "gpu" / "vk" / "eden" / "shader_recompiler" / "frontend" / "maxwell" / "decode.cpp"
MAXWELL = ROOT / "gpu" / "vk" / "eden" / "shader_recompiler" / "frontend" / "maxwell"

FIXTURE = r"""
#include <array>
#include <chrono>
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
// Set by the cut Decode's no-match fallback (its ASSERT_MSG line), so the
// fixture can record whether the decoder itself took the fallback path for
// a field - not just what it returned.
int g_fallback = 0;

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
// The reference reports whether it matched, so the fixture can compare the
// decoder's own fallback flag (g_fallback) against the reference's matched
// flag for every field: a decoder that takes the fallback on a field the
// reference matches (a dropped entry) is caught, not just a wrong opcode.
struct ReferenceResult {
    bool matched;
    Opcode opcode;
};

ReferenceResult ReferenceDecode(u64 insn) {
#define INST(name, cute, encode) \
    if (auto const p = MaskValueFromEncoding(encode); (insn & p.first) == p.second) \
        return { true, Opcode::name };
#include "maxwell.inc"
#undef INST
    return { false, Opcode::NOP };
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
    int fallback_on_match = 0;
    int match_on_fallback = 0;
    int nop_by_match = 0;
    int nop_by_miss = 0;
    int real_matches = 0;
    for (u32 f = 0; f < 65536; ++f) {
        u64 insn = u64(f) << 48;
        g_comparisons = 0;
        g_fallback = 0;
        auto a = DecodeCounted(P(insn));
        auto b = ReferenceDecode(insn);
        if (a != b.opcode) {
            if (mismatches < 8)
                std::printf("mismatch field %u: cut=%d ref=%d\n", f, int(a), int(b.opcode));
            mismatches++;
        }
        // Compare the decoder's own fallback flag against the reference's
        // matched flag, for every field. The a == b.opcode check above cannot
        // tell a valid NOP (a real match) from a decode miss (the no-match
        // fallback) - both return Opcode::NOP - but these flags can: a decoder
        // that drops the real NOP entry takes the fallback on a field the
        // reference matches, and a decoder that matches a field the reference
        // misses would be a table entry the linear scan does not have.
        if (g_fallback && b.matched)
            fallback_on_match++;
        if (!g_fallback && !b.matched)
            match_on_fallback++;
        if (a == Opcode::NOP) {
            if (b.matched)
                nop_by_match++;
            else
                nop_by_miss++;
        } else {
            real_matches++;
        }
        if (size_t(g_comparisons) > max_comparisons)
            max_comparisons = size_t(g_comparisons);
    }
    if (mismatches) {
        std::printf("FAIL: %d of 65536 fields decode differently from the linear scan\n", mismatches);
        return 1;
    }
    // The decoder's fallback path must line up with the reference's match
    // path, field for field - a dropped entry (fallback where the reference
    // matches) or a spurious one (a match where the reference misses) is a
    // table/scan divergence the opcode equality above would miss.
    if (fallback_on_match) {
        std::printf("FAIL: the decoder took the no-match fallback on %d fields the linear scan matches (a dropped table entry)\n", fallback_on_match);
        return 1;
    }
    if (match_on_fallback) {
        std::printf("FAIL: the decoder matched %d fields the linear scan misses (a spurious table entry)\n", match_on_fallback);
        return 1;
    }
    // The real NOP encoding must decode via a match, not the fallback, and
    // there must be at least one decode miss (the fallback path is exercised).
    if (nop_by_match == 0) {
        std::printf("FAIL: no field decoded to NOP via a real match (the real NOP encoding is missing or wrong)\n");
        return 1;
    }
    if (nop_by_miss == 0) {
        std::printf("FAIL: no field decoded to NOP via the no-match fallback (the fallback path is not exercised)\n");
        return 1;
    }
    std::printf("all 65536 fields agree with the linear scan; max comparisons per field: %zu of %zu\n",
                max_comparisons, total);
    std::printf("  %d real matches, %d NOP via match, %d NOP via no-match fallback\n",
                real_matches, nop_by_match, nop_by_miss);
    if (max_comparisons >= total) {
        std::printf("FAIL: the worst field took %zu comparisons, a full scan of all %zu opcodes\n",
                    max_comparisons, total);
        return 1;
    }
    // A wall-clock timing of Decode, main's linear scan against the table (-O2, several runs):
    // a count of comparisons is not a time, and a scan of immediates and a table of loads differ
    // in more than the count. The corpus is the whole 16-bit opcode space (65536 fields), the same
    // as the equality check above; each side is timed over several runs and the best kept, so a
    // noisy run does not move the figure.
    {
        u64 corpus[65536];
        for (u32 f = 0; f < 65536; ++f)
            corpus[f] = u64(f) << 48;
        constexpr int runs = 8;
        auto best_scan = std::chrono::nanoseconds::max();
        auto best_table = std::chrono::nanoseconds::max();
        for (int r = 0; r < runs; ++r) {
            auto t0 = std::chrono::steady_clock::now();
            volatile size_t sink = 0;   // (volatile: -O2 must not fold the loop away)
            for (u32 f = 0; f < 65536; ++f)
                sink += (size_t)ReferenceDecode(corpus[f]).opcode;
            auto t1 = std::chrono::steady_clock::now();
            if (t1 - t0 < best_scan)
                best_scan = t1 - t0;
            t0 = std::chrono::steady_clock::now();
            for (u32 f = 0; f < 65536; ++f)
                sink += (size_t)DecodeCounted(P(corpus[f]));
            t1 = std::chrono::steady_clock::now();
            if (t1 - t0 < best_table)
                best_table = t1 - t0;
            (void)sink;
        }
        std::printf("timing over 65536 fields, best of %d runs (-O2): linear scan %lld ns, table %lld ns\n",
                    runs, (long long)best_scan.count(), (long long)best_table.count());
    }
    return 0;
}
"""


def run(cxx):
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
    # Record that the cut Decode took its no-match fallback, so the fixture can
    # compare it against the reference's matched flag field for field.
    decode = decode.replace(
        'ASSERT_MSG(false, "Invalid insn {:#016x}", insn);',
        'g_fallback = 1;\n    ASSERT_MSG(false, "Invalid insn {:#016x}", insn);', 1)
    fixture = FIXTURE.replace("@@MASK@@", mask).replace("@@TABLE@@", table).replace("@@DECODE@@", decode)
    vk = ROOT / "gpu" / "vk"
    with tempfile.TemporaryDirectory(prefix="decode-table-") as tmp:
        tmp = Path(tmp)
        cpp, exe = tmp / "fixture.cpp", tmp / "fixture.exe"
        cpp.write_text(fixture, encoding="utf-8")
        r = subprocess.run([cxx, "-std=c++20", "-O2", "-Wall", "-Wextra",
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


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args(argv)
    run(args.cxx)
    return 0


class DecodeTable(unittest.TestCase):
    def test_decode_table_matches_linear_scan(self):
        cxx = os.environ.get("CXX", "")
        cxx = cxx if "clang" in os.path.basename(cxx) else shutil.which("clang++")
        self.assertTrue(cxx, "needs clang++ on PATH (or $CXX)")
        main(["--cxx", cxx])


if __name__ == "__main__":
    sys.exit(main())
