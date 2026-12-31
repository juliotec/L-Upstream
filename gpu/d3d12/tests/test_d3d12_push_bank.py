"""What the Direct3D 12 back end keeps of the pushed constants and the bound handles, and what its programs read of them
(gpu/d3d12/d3d_replay.cpp bind, d3d_bank.cpp driver_bank_word): as gpu/vk/vk_replay.cpp and vk_bank.cpp have it.

The host records PushGraphicsConstants and PushComputeConstants as one op (rx_nvn.h nvn_p_push_const `graphics`), and a separate
texture's bind as a combined one's (nvn_p_bind_handles `separate`). A back end that reads neither field builds, and draws wrong:
a graphics push lands on the compute programs' constants, a separate texture on the combined one's slot.

The two cases of bind, cs_layout_of and driver_bank_word are cut out of the source and run on ops made here:
  - a graphics push leaves compute's constants, a compute push the graphics programs'; a push of the same bytes changes no
    generation, a graphics push that changes something every stage's; one past the area, or longer than its op, is left out;
  - combined textures, separate textures and samplers of the same slot stay apart, in c2 and in compute's c0, whose tables lie
    one after the other by the control section's counts, the images last.
Each broken variant must fail.

    python -I -B gpu/d3d12/tests/test_d3d12_push_bank.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
D3D12 = ROOT / "gpu" / "d3d12"

HARNESS = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <vector>
#include "push_area.h"
#include "rx_nvn.h"

@stages@
@bank_bytes@
@state@
@payload@
uint64_t bind_clock = 0;
void bind(State& s, const nvn_op_hdr* h) {
    switch (h->op) {
    @handles@
    @push@
    default: break;
    }
}
@layout@;
@layout_of@
CsLayout now;   // (the bound program's)
CsLayout cs_layout(const State&) { return now; }
struct PointerEntry { uint64_t addr, size; };
constexpr uint32_t kPointerTable = 0x880, kPointerEntries = 3;
const PointerEntry* pointer_table(const State&, int) { static const PointerEntry none[kPointerEntries]{}; return none; }
@ssbo_table@
@word@

int fails = 0;
#define CHECK(ok, ...) do { if (!(ok)) { fails++; printf("FAIL: " __VA_ARGS__); printf("\n"); } } while (0)

std::vector<uint64_t> op_mem;
template <class P> void send(State& s, int op, const P& p, const void* data = nullptr, size_t n = 0) {
    const size_t size = sizeof(nvn_op_hdr) + sizeof p + n;
    op_mem.assign(size / 8 + 2, 0);
    auto* h = reinterpret_cast<nvn_op_hdr*>(op_mem.data());
    h->op = (decltype(h->op))op, h->size = (decltype(h->size))size;
    std::memcpy(h + 1, &p, sizeof p);
    if (n) std::memcpy(reinterpret_cast<uint8_t*>(h + 1) + sizeof p, data, n);
    bind(s, h);
}
void push(State& s, uint32_t graphics, uint32_t offset, std::vector<uint32_t> w, uint32_t claims = 0) {
    nvn_p_push_const p{};
    p.offset = offset, p.size = claims ? claims : (uint32_t)w.size() * 4, p.graphics = graphics;
    send(s, NOP_PUSH_CONST, p, w.data(), w.size() * 4);
}
void handles(State& s, int op, int stage, int first, int n, uint64_t h, int separate = 0) {
    nvn_p_bind_handles p{};
    p.stage = stage, p.first = first, p.n = n, p.separate = separate;
    for (int i = 0; i < n && i < 32; i++) p.h[i] = h + i;
    send(s, op, p);
}

int main() {
    static State s;
    uint8_t c[0x60]{};   // (a control section from +0x58)
    c[0xa9 - 0x58] = 8, c[0xb1 - 0x58] = 1, c[0xb2 - 0x58] = 2, c[0xb3 - 0x58] = 3, c[0xb4 - 0x58] = 4, c[0xb5 - 0x58] = 5, c[0xb6 - 0x58] = 6;
    now = cs_layout_of(c);
    // the pushes
    push(s, 0, 0, {11, 12, 13});
    push(s, 1, 0, {21, 22, 23, 24});
    const auto cs = [&](uint32_t o) { return driver_bank_word(s, 0, 5, 0x10 + o); };
    CHECK(cs(0) == 11 && cs(4) == 12 && cs(8) == 13 && cs(12) == 0, "a compute program reads %u %u %u %u, not what was pushed for it", cs(0), cs(4), cs(8), cs(12));
    CHECK(s.gfx_push.word(0) == 21 && s.gfx_push.word(12) == 24, "a graphics program's constants are not what was pushed for it");
    uint64_t g = s.bind_gen, t1 = s.tex_gen[1];
    push(s, 1, 0, {21, 22, 23, 24}), push(s, 0, 4, {12});
    CHECK(s.bind_gen == g && s.tex_gen[1] == t1, "a push of the same bytes changed the generations");
    push(s, 0, 4, {99});
    CHECK(s.bind_gen > g && s.tex_gen[1] == t1 && cs(4) == 99, "a compute push that changed a word");
    g = s.bind_gen;
    push(s, 1, 8, {77});
    bool all = true;
    for (int k = 0; k < kNvnStages; k++) all &= s.tex_gen[k] == s.bind_gen;
    CHECK(s.bind_gen > g && all && s.gfx_push.word(8) == 77 && cs(8) == 13, "a graphics push that changed a word");
    g = s.bind_gen;
    push(s, 1, 0x3fc, {5, 6}), push(s, 0, 0, {5}, 64);
    CHECK(s.bind_gen == g && cs(0) == 99 - 88, "a push past the area, or past its op's end, was taken");
    // the handles
    for (int stage : {1, 5}) {
        handles(s, NOP_BIND_TEX, stage, 0, 3, 0x100);
        handles(s, NOP_BIND_TEX, stage, 0, 4, 0x200, 1);
        handles(s, NOP_BIND_SAMP, stage, 0, 5, 0x300);
        handles(s, NOP_BIND_IMG, stage, 0, 6, 0x400);
        CHECK(s.tex_gen[stage] == s.bind_gen, "a bind did not move stage %d's generation", stage);
    }
    const auto c2 = [&](uint32_t o) { return driver_bank_word(s, 2, 1, o); };
    CHECK(c2(0x20) == 0x100 && c2(0x168) == 0x200 && c2(0x568) == 0x300 && c2(0x120) == 0x400,
          "c2 has %#x %#x %#x %#x for slot 0 of the combined textures, separate textures, samplers and images", c2(0x20), c2(0x168), c2(0x568), c2(0x120));
    CHECK(now.end() == 0x10u + 32 + 16 * 3 + 8 * (3 + 4 + 5 + 6), "compute's c0 ends at %#x", now.end());
    uint32_t at = 0x10 + 32 + 16 * 3;
    const int n[4] = {3, 4, 5, 6};
    for (int k = 0; k < 4; k++)
        for (int i = 0; i < n[k]; i++, at += 8)
            CHECK(driver_bank_word(s, 0, 5, at) == 0x100u * (k + 1) + i, "compute's c0 +%#x: %#x", at, driver_bank_word(s, 0, 5, at));
    handles(s, NOP_BIND_TEX, 1, 126, 4, 0x500, 1);   // (the last two slots there are)
    handles(s, NOP_BIND_TEX, 1, 30, 4, 0x600);
    CHECK(c2(0x168 + 8 * 127) == 0x501 && c2(0x20 + 8 * 31) == 0x601 && c2(0x168) == 0x200, "a bind past the last slot");
    if (!fails) printf("ok\n");
    return fails ? 1 : 0;
}
"""

BROKEN = [
    ("a graphics push taken for compute's", "(u.graphics ? s.gfx_push : s.cs_push)", "s.cs_push"),
    ("a separate texture taken for a combined one", "h->op == NOP_BIND_TEX && b.separate", "false"),
    ("a graphics push moves no stage's generation", "if (u.graphics)", "if (false)"),
    ("c2's separate textures the combined ones", "lo(s.sep_tex[stage][(offset - 0x168) / 8])", "lo(s.tex[stage][(offset - 0x168) / 8 % 32])"),
    ("the separate textures and samplers not in c0's layout", "return samp_at() + 8 * samp;", "return tex_at() + 8 * tex;"),
    ("a push longer than its op", "avail < sizeof u || u.size > avail - sizeof u", "false"),
]


def harness():
    replay = (D3D12 / "d3d_replay.cpp").read_text(encoding="utf-8")
    bank = (D3D12 / "d3d_bank.cpp").read_text(encoding="utf-8")
    internal = (D3D12 / "d3d_internal.h").read_text(encoding="utf-8")
    cuts = {
        "stages": between(internal, "constexpr int kNvnStages", ";") + ";",
        "bank_bytes": between(internal, "constexpr uint32_t kBankBytes", ";") + ";",
        "state": block(internal, "struct State {") + ";",
        "payload": "template <class T>\n" + block(replay, "T payload_or_zero(const nvn_op_hdr* h) {"),
        "handles": block(replay, "case NOP_BIND_TEX: case NOP_BIND_SAMP: case NOP_BIND_IMG: {"),
        "push": block(replay, "case NOP_PUSH_CONST: {"),
        "layout": block(bank, "struct CsLayout {"),
        "layout_of": block(bank, "CsLayout cs_layout_of(const uint8_t* c) {"),
        "ssbo_table": between(bank, "constexpr uint32_t kSsboTable[", ";") + ";",
        "word": block(bank, "uint32_t driver_bank_word(const State& s, int bank, int stage, uint32_t offset) {"),
    }
    code = HARNESS
    for name, cut in cuts.items():
        marker = "@" + name + "@"
        assert code.count(marker) == 1, marker
        code = code.replace(marker, cut)
    return code


def run(cxx, code, folder, name):
    cpp, exe = folder / (name + ".cpp"), folder / (name + ".exe")
    cpp.write_text(code, encoding="utf-8")
    built = subprocess.run([cxx, "-std=c++20", "-O1", "-w", "-I", str(ROOT / "gpu" / "render"), "-I", str(ROOT / "gpu" / "vk"),
                            str(cpp), "-o", str(exe)] + (["-static"] if os.name == "nt" else []), capture_output=True, text=True)
    if built.returncode:
        return None, built.stderr[-3000:]
    r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
    return r.returncode, r.stdout + r.stderr


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    code, bad = harness(), 0
    with tempfile.TemporaryDirectory(prefix="d3d12-push-bank-") as temporary:
        rc, out = run(args.cxx, code, Path(temporary), "whole")
        if rc != 0:
            print("FAIL: " + ("does not build\n" if rc is None else "") + out)
            return 1
        for i, (what, old, new) in enumerate(BROKEN):
            assert code.count(old) == 1, "%s: %d places" % (what, code.count(old))
            rc, out = run(args.cxx, code.replace(old, new), Path(temporary), "broken%d" % i)
            if not rc:
                print("FAIL: broken variant %s: %s" % ("does not build:\n" + out if rc is None else "passes", what))
                bad = 1
    if not bad:
        print("ok: pushed constants and handles are kept apart and read where a program looks; %d broken variants fail" % len(BROKEN))
    return bad


if __name__ == "__main__":
    sys.exit(main())
