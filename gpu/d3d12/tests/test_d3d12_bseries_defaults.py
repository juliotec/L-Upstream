"""The defaults only Intel Arc B-series cards (Battlemage) take (gpu/d3d12/d3d_internal.h battlemage, docs/d3d12.md section
10.2): RX_D3D12_BACK_LEAVE, RX_D3D12_BACK_MIRROR, RX_D3D12_MESH_BOUNCE (2), RX_D3D12_MESH_DIRECT and RX_D3D12_ARGS_SHADER on, RX_D3D12_GP_TABLE 4 and RX_D3D12_VRAM_SHARE 70.

They were measured on an Arc B580 alone. On an A-series card, or another maker's, each stays as it was: off, off, off, off, off, 3 and 90.

Cut out of the source and run, one process a case (each switch is read once): battlemage, env_on and env_int, list_switches,
back_mirror_wanted, leave_wanted, gp_table_mode, vram_share and textures_over. Checked:
  - unset, a B580 and a B570 take the new values, an A770, an A750, an integrated Arc, an NVIDIA and an AMD card (one with a
    B580's device number too) the old ones;
  - each switch set wins over the card, both ways; an empty value is unset; the VRAM share is held to 10 to 90;
  - setup's answers (are the mirrors kept so, are ranges left out) are the list's, or HOS_AB's when it flips one;
  - textures_over: at 90 the rule is the one before (the budget, then 90% down to 85%); at 70 they go past 70% down to 65%,
    never below 3 GB of textures for it, and past 90% as before whatever they hold; nothing by a share when what the driver
    allows is not known.
Then broken variants must fail.

    python -I -B gpu/d3d12/tests/test_d3d12_bseries_defaults.py [--cxx clang++]
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
D3D12 = ROOT / "gpu" / "d3d12"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
struct {
    uint32_t vendor = 0, device_id = 0;
    struct { bool enhanced_barriers = true; } caps;
} dev;
struct Host { int (*ab_value)(const char*, int) = nullptr; } the_host;
const Host* host = &the_host;
uint64_t flushes = 0;
std::atomic<int> memos_now{0};
bool mirrors_wanted() { return true; }
void logf(const char*, ...) {}
constexpr uint64_t kLeaveFrom = 1ull << 20;
struct { unsigned probation = 8; } leave_table;
@CUT@
constexpr uint64_t kMB = 1ull << 20;
int main(int argc, char** argv) {
    if (argc < 3) return 2;
    dev.vendor = (uint32_t)strtoul(argv[1], nullptr, 0), dev.device_id = (uint32_t)strtoul(argv[2], nullptr, 0);
    if (argc == 3) {
        const ListSwitches& w = list_switches();
        std::printf("leave %d mirror %d mesh %d direct %d args %d kept %d left %d table %d share %d\n", w.back_leave, w.back_mirror, w.mesh_bounce, w.mesh_direct, w.args_shader,
                    back_mirror_wanted(), leave_wanted(), gp_table_mode(), vram_share());
        return 0;
    }
    const auto mb = [&](int i) { return strtoull(argv[i], nullptr, 0) * kMB; };   // (held, budget, usage, allowed; the share)
    std::printf("%llu\n", (unsigned long long)(textures_over(mb(3), mb(4), mb(5), mb(6), atoi(argv[7])) / kMB));
    return 0;
}
"""

OLD = dict(leave=0, mirror=0, mesh=0, direct=0, args=0, kept=0, left=0, table=3, share=90)
NEW = dict(leave=1, mirror=1, mesh=2, direct=1, args=1, kept=1, left=1, table=4, share=70)
CARDS = [("B580", 0x8086, 0xE20B, NEW), ("B570", 0x8086, 0xE20C, NEW), ("A770", 0x8086, 0x56A0, OLD), ("A750", 0x8086, 0x56A1, OLD),
         ("an integrated Arc", 0x8086, 0x7D55, OLD), ("an NVIDIA card", 0x10DE, 0x2684, OLD),
         ("another maker's 0xE20B", 0x1002, 0xE20B, OLD)]
B580, A750 = CARDS[0], CARDS[3]
# (the card, the environment, what differs from the card's own values)
CASES = [(c, {}, {}) for c in CARDS] + [
    (B580, {"RX_D3D12_BACK_LEAVE": "0"}, dict(leave=0, mirror=0, kept=0, left=0)),
    (B580, {"RX_D3D12_BACK_LEAVE": "0", "RX_D3D12_BACK_MIRROR": "1"}, dict(leave=0, left=0)),
    (B580, {"RX_D3D12_MESH_BOUNCE": "0"}, dict(mesh=0)),
    (B580, {"RX_D3D12_MESH_BOUNCE": "1"}, dict(mesh=1)),
    (B580, {"RX_D3D12_ARGS_SHADER": "0"}, dict(args=0)),
    (B580, {"RX_D3D12_MESH_DIRECT": "0"}, dict(direct=0)),
    (A750, {"RX_D3D12_MESH_DIRECT": "1"}, dict(direct=1)),
    (A750, {"RX_D3D12_ARGS_SHADER": "1"}, dict(args=1)),
    (B580, {"RX_D3D12_GP_TABLE": "3"}, dict(table=3)),
    (B580, {"RX_D3D12_GP_TABLE": "0"}, dict(table=0)),
    (B580, {"RX_D3D12_VRAM_SHARE": "90"}, dict(share=90)),
    (B580, {"RX_D3D12_VRAM_SHARE": "100"}, dict(share=90)),
    (B580, {"RX_D3D12_VRAM_SHARE": "1"}, dict(share=10)),
    (B580, {k: "" for k in ("RX_D3D12_BACK_LEAVE", "RX_D3D12_MESH_BOUNCE", "RX_D3D12_GP_TABLE", "RX_D3D12_VRAM_SHARE")}, {}),
    (A750, {"RX_D3D12_BACK_LEAVE": "1"}, dict(leave=1, mirror=1, kept=1, left=1)),
    (A750, {"RX_D3D12_BACK_MIRROR": "1"}, dict(mirror=1, kept=1)),
    (A750, {"RX_D3D12_MESH_BOUNCE": "1"}, dict(mesh=1)),
    (A750, {"RX_D3D12_GP_TABLE": "4"}, dict(table=4)),
    (A750, {"RX_D3D12_VRAM_SHARE": "70"}, dict(share=70)),
    (A750, {"HOS_AB": "RX_D3D12_BACK_LEAVE=1,3,240"}, dict(kept=1, left=1)),
    (B580, {"HOS_AB": "RX_D3D12_BACK_LEAVE=0,3,240"}, {}),
]
# (MB held, the budget, used and allowed, the share: the MB to let go)
OVER = [
    ((7000, 7068, 9000, 11300, 90), 0), ((7100, 7068, 9000, 11300, 90), 473), ((7000, 7068, 10300, 11300, 90), 695),
    ((5000, 7068, 7800, 11300, 70), 0), ((5000, 7068, 8000, 11300, 70), 655), ((3500, 7068, 9500, 11300, 70), 428),
    ((3000, 7068, 9500, 11300, 70), 0), ((3000, 7068, 10300, 11300, 70), 695), ((5000, 7068, 9000, 0, 70), 0),
    ((7100, 7068, 9000, 0, 70), 473),
]
BROKEN = [
    ("every Intel card", " && (dev.device_id & 0xFF00u) == 0xE200u", ""),
    ("a B580's number on any maker's card", "dev.vendor == 0x8086 && ", ""),
    ("the buffers left out on every card", 'back_leave = env_int("RX_D3D12_BACK_LEAVE", battlemage())',
     'back_leave = env_int("RX_D3D12_BACK_LEAVE", 1)'),
    ("the buffers' switch ignored", 'back_leave = env_int("RX_D3D12_BACK_LEAVE", battlemage()) != 0', "back_leave = battlemage()"),
    ("setup not told of the card's mirrors", 'env_int("RX_D3D12_BACK_LEAVE", battlemage()) != 0 ||\n', 'env_on("RX_D3D12_BACK_LEAVE") ||\n'),
    ("setup not told of the card's ranges", 'back_mirror_wanted() && (env_int("RX_D3D12_BACK_LEAVE", battlemage()) != 0',
     'back_mirror_wanted() && (env_on("RX_D3D12_BACK_LEAVE")'),
    ("a mesh draw's buffers off", 'env_int("RX_D3D12_MESH_BOUNCE", battlemage() ? 2 : 0)', 'env_int("RX_D3D12_MESH_BOUNCE", 0)'),
    ("the counts by a shader on every card", 'env_int("RX_D3D12_ARGS_SHADER", battlemage()) != 0', 'env_int("RX_D3D12_ARGS_SHADER", 1) != 0'),
    ("the counts read in place on every card", 'env_int("RX_D3D12_MESH_DIRECT", battlemage()) != 0', 'env_int("RX_D3D12_MESH_DIRECT", 1) != 0'),
    ("two programs on every card", "battlemage() ? 4 : 3", "4"),
    ("the share on every card", "battlemage() ? 70 : 90", "70"),
    ("no floor under the textures", "held > kTexturesKept ? held - kTexturesKept : 0", "held"),
    ("the floor at the driver's limit too", "if (usage > allowed / 10 * 9)", "if (share == 90 && usage > allowed / 10 * 9)"),
    ("a share of an allowance not known", "if (!allowed) return over;", ""),
]


def cut():
    text = {n: (D3D12 / n).read_text(encoding="utf-8") for n in ("d3d_internal.h", "d3d_device.cpp", "d3d_draw.cpp", "d3d_shader.cpp",
                                                                 "d3d_texture.cpp")}
    draw, device, tex = text["d3d_draw.cpp"], text["d3d_device.cpp"], text["d3d_texture.cpp"]
    return "\n".join([
        block(device, "bool env_on(const char* name) {"), block(device, "int env_int(const char* name, int otherwise) {"),
        block(text["d3d_internal.h"], "inline bool battlemage() {"),
        block(draw, "struct ListSwitches {") + ";", block(draw, "const ListSwitches& list_switches() {"),
        block(draw, "bool back_mirror_wanted() {"), block(draw, "bool leave_wanted() {"),
        block(text["d3d_shader.cpp"], "int gp_table_mode() {"), block(tex, "int vram_share() {"),
        between(tex, "constexpr uint64_t kTexturesKept", "\n"), block(tex, "uint64_t textures_over("),
    ])


def check(cxx, folder, name, code):
    """What is wrong with the code cut (the first few), or that it does not build"""
    cpp, exe = Path(folder) / (name + ".cpp"), Path(folder) / (name + ".exe")
    cpp.write_text(HARNESS.replace("@CUT@", code), encoding="utf-8")
    cmd = [cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", str(cpp), "-o", str(exe)]
    if sys.platform == "win32":
        cmd.insert(1, "-static")
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode:
        return ["it does not build:\n" + r.stderr[:2000]], True
    base = {k: v for k, v in os.environ.items() if not k.startswith(("RX_", "HOS_"))}
    bad = []
    for (card, vendor, device, own), env, differs in CASES:
        want = " ".join("%s %d" % kv for kv in {**own, **differs}.items())
        got = subprocess.run([str(exe), hex(vendor), hex(device)], env={**base, **env}, capture_output=True, text=True).stdout.strip()
        if got != want:
            bad.append("%s with %s: %s, not %s" % (card, env or "nothing set", got, want))
    for args, want in OVER:
        got = subprocess.run([str(exe), "0", "0", *map(str, args)], env=base, capture_output=True, text=True).stdout.strip()
        if got != str(want):
            bad.append("held, budget, used, allowed, share %s: %s MB let go, not %d" % (args, got, want))
    return bad, False


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--cxx", default=os.environ.get("CXX", "clang++"))
    a = ap.parse_args()
    code = cut()
    problems = []
    with tempfile.TemporaryDirectory(prefix="d3d12-bseries-") as tmp:
        problems += check(a.cxx, tmp, "real", code)[0]

        def broken(item):
            i, (what, old, new) = item
            if code.count(old) != 1:
                return "the broken variant '%s': its text is there %d times" % (what, code.count(old))
            bad, unbuilt = check(a.cxx, tmp, "broken%d" % i, code.replace(old, new))
            return "the broken variant '%s' %s" % (what, bad[0] if unbuilt else "passes") if unbuilt or not bad else None
        if not problems:
            with ThreadPoolExecutor(4) as pool:
                problems += [p for p in pool.map(broken, enumerate(BROKEN)) if p]
    for p in problems:
        print("FAIL: " + p)
    if not problems:
        print("ok: the B580's defaults on Arc B-series alone, each switch over them; %d broken variants fail" % len(BROKEN))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
