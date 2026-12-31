"""The Direct3D 12 back end shadows a phi's arm a block cannot reach, so Mesa stops folding an abs into a select Intel's Arc
driver miscompiles.

On the A750 (driver 32.0.101.9175) the title menu's shadow texture came out white: program 5520's fragment stage translates
to DXIL whose `select -> FAbs -> select -> Log` chain the driver draws as 1s, so the menu's multiply blend painted a solid
box behind its text. The SPIR-V is a chain of diamonds over one condition: a phi in the merge, and a then-block that only the
condition's true arm reaches where the integer abs (OpBitwiseAnd 0x7fffffff) reads it. Mesa turns each phi into a select.

gpu/d3d12/d3d_shader.cpp shadow_patch gives the abs a shadow phi whose arms are both the value the then-block's edge brings
(the arms taken on edges the condition makes unreachable are never seen there), so Mesa folds it to that value and no select
wraps the abs. The abs, the log and the values every path that reaches the use sees are unchanged.

gpu/d3d12/tests/d3d12_shadow_patch_test.cpp runs the pass, cut out of its source, on modules of that shape: the two-level chain, a
block reached by an unconditional branch or a switch's case (left alone), a condition that is a phi (a loop's, left alone),
a loop's phi (never looked through: the loop computes its condition again), a live arm whose value does not dominate the dead
edge (undefined there), no abs (left alone), two reads of one phi, a module with no function and a malformed one. The patched modules are checked by
spirv-val when it is on PATH or given. The wiring is read from the source: every stage's SPIR-V goes through the pass after
Eden makes it and before finish_stage.

    python -I -B gpu/d3d12/tests/test_d3d12_shadow_patch.py [--cxx clang++] [--spirv-val spirv-val]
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
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
SHADER = ROOT / "gpu" / "d3d12" / "d3d_shader.cpp"


def wiring(fails):
    shader = SHADER.read_text(encoding="utf-8")
    block(shader, "bool shadow_patch(std::vector<uint32_t>& w, std::string& why) {")   # (a missing or doubled marker stops here)
    back = block(shader, "void translate_back(Program& p, Back& b) {")
    emitted = back.find("std::vector<uint32_t> spirv = emit_spirv(o.rt, o.t->program, bindings")
    call = back.find("shadow_patch(spirv, not_why)")
    finished = back.find("finish_stage(std::move(spirv), o.stage")
    if not (0 <= emitted < call < finished):
        fails.append("translate_back: a stage's SPIR-V is patched after Eden makes it and before finish_stage")
    if "if (!spirv_s.empty()) shadow_patch(spirv_s, not_why);" not in back:
        fails.append("translate_back: the search's own SPIR-V (RX_D3D12_GP_TABLE=4) is patched too")
    # (the pass runs on every stage, not on the vertex stage's attributes alone)
    if re.search(r"shadow_patch\(\s*spirv\s*,\s*not_why\)", back) is None:
        fails.append("translate_back: shadow_patch takes the stage's SPIR-V")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--cxx", default="c++")
    parser.add_argument("--spirv-val", default=shutil.which("spirv-val") or "")
    args = parser.parse_args()
    fails = []
    wiring(fails)
    shader = SHADER.read_text(encoding="utf-8")
    patch = block(shader, "bool shadow_patch(std::vector<uint32_t>& w, std::string& why) {")
    flags = subprocess.CREATE_NO_WINDOW | subprocess.BELOW_NORMAL_PRIORITY_CLASS if os.name == "nt" else 0
    with tempfile.TemporaryDirectory(prefix="d3d12-shadow-patch-") as temporary:
        folder = Path(temporary)
        (folder / "d3d12_shadow_patch.inc").write_text(patch + "\n", encoding="utf-8")
        exe = folder / "d3d12_shadow_patch_test.exe"
        spv = folder / "patched.spv"
        steps = [[args.cxx, "-std=c++17", "-O2", "-Wall", "-Wextra", "-Werror", "-I" + str(folder),
                  str(ROOT / "gpu" / "d3d12" / "tests" / "d3d12_shadow_patch_test.cpp"), "-o", str(exe)] + (["-static"] if os.name == "nt" else []),
                 [str(exe)]]   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
        for module in ("pattern", "chain", "loop", "computed") if args.spirv_val else ():
            steps += [[str(exe), str(spv), module], [args.spirv_val, "--target-env", "spv1.6", str(spv)]]
        for command in steps:
            result = subprocess.run(command, creationflags=flags, capture_output=True, text=True, encoding="utf-8",
                                    errors="replace", timeout=120)
            print(result.stdout, end="")
            print(result.stderr, end="", file=sys.stderr)
            if result.returncode:
                fails.append("%s exits %d" % (Path(command[0]).name, result.returncode))
                break
        if not args.spirv_val:
            print("spirv-val: not here, the patched module is not validated")
    for f in fails:
        print("FAIL: " + f)
    if fails:
        raise SystemExit(1)
    print("ok: a phi's unreachable arm is shadowed for the block that only one condition reaches")


if __name__ == "__main__":
    main()
