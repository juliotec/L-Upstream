"""The Direct3D 12 back end's V-Sync and Frame generation rows (gpu/d3d12/d3d_settings.cpp options_vsync_present and
fg_note_for, the latter LsRendererStatus.fg_note, which game/mods/graphics/mod.toml's Frame generation row words).

Both are cut out of the source and run. It checks:
  - V-Sync: Auto presents at once and never tears (the flip model's own: as before the row was read); On waits for a refresh
    (sync interval 1); Off presents at once and tears where the swapchain allows it, and never where it does not (no
    ALLOW_TEARING, or XeSS-FG's proxy in between);
  - Frame generation's line: none at Off, and none for a row turned on with XeSS-FG not started this run (the restart's own
    line says that, LS_FG_WAITS_RESTART); one that failed says so (2); started, it needs Intel XeSS on the Upscaler row to
    make frames (1); Auto with XeSS says its fixed one (3); a number with XeSS has none (the row's own line).
Then broken variants must fail: tearing without the swapchain's flag, On without a wait, a failure told as needing XeSS,
frames promised without XeSS, Auto's line dropped.

    python -I -B gpu/d3d12/tests/test_d3d12_frame_rows.py [--cxx clang++] [-v]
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
SETTINGS = ROOT / "gpu" / "d3d12" / "d3d_settings.cpp"

HARNESS = r"""
#include <cstdio>
#include <cstring>

int bad = 0;
#define CHECK(c, ...)                \
    do {                             \
        if (!(c)) {                  \
            bad++;                   \
            printf("FAIL: ");        \
            printf(__VA_ARGS__);     \
            printf("\n");            \
        }                            \
    } while (0)

%(vsync)s
%(note)s

void vsync(int row, bool tearing, unsigned want_sync, bool want_tear) {
    unsigned sync = 7;
    bool tear = !want_tear;
    options_vsync_present(row, tearing, &sync, &tear);
    CHECK(sync == want_sync && tear == want_tear, "V-Sync row %%d, tearing %%s: sync %%u tear %%d, not %%u and %%d", row,
          tearing ? "allowed" : "not allowed", sync, (int)tear, want_sync, (int)want_tear);
}

int main() {
    vsync(0, true, 0, false);    // (Auto: at once, never torn)
    vsync(0, false, 0, false);
    vsync(1, true, 1, false);    // (On: a refresh's wait)
    vsync(1, false, 1, false);
    vsync(2, true, 0, true);     // (Off: torn where it can)
    vsync(2, false, 0, false);

    for (int fg = 0; fg < 3; fg++)
        for (int x = 0; x < 2; x++) CHECK(fg_note_for(0, fg, x) == 0, "Off has a line (state %%d, XeSS %%d)", fg, x);
    for (int v = 1; v <= 8; v++)
        for (int x = 0; x < 2; x++) {
            CHECK(fg_note_for(v, 0, x) == 0, "%%d, not started: line %%d, not none", v, fg_note_for(v, 0, x));
            CHECK(fg_note_for(v, 2, x) == 2, "%%d, failed: line %%d, not 2", v, fg_note_for(v, 2, x));
        }
    for (int v = 1; v <= 8; v++) CHECK(fg_note_for(v, 1, false) == 1, "%%d without XeSS: line %%d, not 1", v,
                                       fg_note_for(v, 1, false));
    CHECK(fg_note_for(1, 1, true) == 3, "Auto with XeSS: line %%d, not 3", fg_note_for(1, 1, true));
    for (int v = 2; v <= 8; v++) CHECK(fg_note_for(v, 1, true) == 0, "%%d with XeSS: line %%d, not none", v,
                                       fg_note_for(v, 1, true));
    return bad ? 1 : 0;
}
"""

BROKEN = [
    ("tearing without the swapchain's flag", "vsync", "row == 2 && tearing", "row == 2"),
    ("On without a wait", "vsync", "row == 1 ? 1u : 0u", "row == 2 ? 1u : 0u"),
    ("a failure told as needing XeSS", "note", "    if (fg == 2) return 2;", "    if (fg == 2) return 1;"),
    ("frames promised without XeSS", "note", "    if (!xess) return 1;\n", ""),
    ("Auto's line dropped", "note", "v == 1 ? 3 : 0", "0"),
]


def run(command):
    r = subprocess.run(command, capture_output=True, text=True, timeout=300)
    return r.returncode, (r.stdout + r.stderr).strip()


def check(cxx, folder, cuts, name):
    """What is wrong with the rows built from these cuts (none: they do what the docstring says)"""
    (folder / (name + ".cpp")).write_text(HARNESS % cuts, encoding="utf-8")
    exe = folder / (name + ".exe")
    rc, out = run([cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter", str(folder / (name + ".cpp")),
                   "-o", str(exe)] + (["-static"] if os.name == "nt" else []))   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
    if rc:
        return ["it does not build:\n" + out[:3000]]
    rc, out = run([str(exe)])
    return [out[:1500] or "exit %d" % rc] if rc else []


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    p.add_argument("-v", "--verbose", action="store_true", help="each broken variant's first failure")
    args = p.parse_args()
    cuts = {
        "vsync": block(SETTINGS.read_text(encoding="utf-8"),
                       "void options_vsync_present(int row, bool tearing, unsigned* sync, bool* tear) {"),
        "note": block(SETTINGS.read_text(encoding="utf-8"), "int fg_note_for(int v, int fg, bool xess) {"),
    }
    failed = []
    with tempfile.TemporaryDirectory(prefix="d3d12-frame-rows-") as temporary:
        folder = Path(temporary)
        problems = check(args.cxx, folder, cuts, "rows")
        failed += ["the rows: " + x for x in problems]
        if not problems:
            for i, (what, part, old, new) in enumerate(BROKEN):
                if cuts[part].count(old) != 1:
                    failed.append("the broken variant %r no longer applies (%r is not in the source once): update the test"
                                  % (what, old))
                    continue
                found = check(args.cxx, folder, dict(cuts, **{part: cuts[part].replace(old, new)}), "broken%d" % i)
                if not found:
                    failed.append("a broken variant passes: " + what)
                elif found[0].startswith("it does not build"):   # (a variant must fail by what it does)
                    failed.append("the broken variant %r does not build: update the test\n%s" % (what, found[0]))
                elif args.verbose:
                    print("%s: %s" % (what, found[0].splitlines()[0]))
    for f in failed:
        print("FAIL: " + f)
    if failed:
        return 1
    print("PASS: V-Sync's Auto, On and Off present as the row says; Frame generation's notes say "
          "why XeSS-FG makes no frames; %d broken variants fail" % len(BROKEN))
    return 0


if __name__ == "__main__":
    sys.exit(main())
