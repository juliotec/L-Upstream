"""RX_D3D12_GP_TABLE's default (gpu/d3d12/d3d_shader.cpp gp_table_mode, docs/d3d12.md section 3.8): unset, a global load
reads the guest page table alone or searches the storage buffers first inside ONE program, the draw's pushed word choosing
(3), and on Arc B-series the draw's pipeline (4), not in a program translated for the table alone (4's T).

Why: the game's market windows. Their program (13 draws a frame) drew them white with 4's T program and right with 3's table
branch, though both read the same memory (Arc B580). T's vertex stage was at fault; since 2026-12-29 it keeps 3's branch
(test_d3d12_gp_two_programs.py) and the windows are right. 4 is the default on Arc B-series, whose other defaults were
measured with it (docs/d3d12.md section 10.2); 3 stays on every other card, where 4 was not measured.

Cut out of the source and run: gp_table_mode with the switch unset is 3, 4 on Arc B-series, and 0, 1, 3 and 4 are kept as asked, any other
value 0 (the search in every draw).

    python -I -B gpu/d3d12/tests/test_d3d12_gp_table_default.py [--cxx clang++]
"""
import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
SHADER = ROOT / "gpu" / "d3d12" / "d3d_shader.cpp"

PROGRAM = r'''
#include <cstdio>
#include <cstdlib>
bool card = false;   // (argv: an Arc B-series one, d3d_internal.h battlemage)
bool battlemage() { return card; }
int env_int(const char* name, int unset) {
    const char* v = getenv(name);
    return v && *v ? atoi(v) : unset;
}
%(mode)s
int main(int argc, char**) {
    card = argc > 1;
    std::printf("%%d\n", gp_table_mode());
    return 0;
}
'''

# (the switch's value, or None unset, on Arc B-series or not: what gp_table_mode gives)
CASES = [(None, False, 3), (None, True, 4), ("", True, 4)] + [
    (value, card, mode) for value, mode in (("0", 0), ("1", 1), ("3", 3), ("4", 4), ("2", 0), ("7", 0)) for card in (False, True)]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cxx", default="g++")
    args = parser.parse_args()
    problems = []
    with tempfile.TemporaryDirectory(prefix="d3d12-gp-table-default-") as tmp:
        cpp = Path(tmp) / "mode.cpp"
        cpp.write_text(PROGRAM % {"mode": block(SHADER.read_text(encoding="utf-8"), "int gp_table_mode() {", where=SHADER)},
                       encoding="utf-8")
        exe = Path(tmp) / ("mode.exe" if sys.platform == "win32" else "mode")
        cmd = [args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", str(cpp), "-o", str(exe)]
        if sys.platform == "win32":
            cmd.insert(1, "-static")
        subprocess.run(cmd, check=True)
        for value, card, want in CASES:
            env = {k: v for k, v in os.environ.items() if k != "RX_D3D12_GP_TABLE"}
            if value is not None:
                env["RX_D3D12_GP_TABLE"] = value
            got = int(subprocess.run([str(exe)] + ["b"] * card, check=True, env=env, capture_output=True, text=True).stdout)
            if got != want:
                problems.append("RX_D3D12_GP_TABLE %s%s gives mode %d, not %d" % (
                    "unset" if value is None else "=" + value, " on Arc B-series" if card else "", got, want))
    for p in problems:
        print("FAIL: " + p)
    if not problems:
        print("ok: unset, a draw's global loads choose inside one program (3), on Arc B-series by the pipeline (4); 0, 1, 3 and 4 as asked")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
