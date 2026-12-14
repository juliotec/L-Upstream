"""The non-native fallback for DemoteToHelperInvocation must discard the invocation directly.

The demote is only ever emitted inside the demote If's body (whose condition is the demote
condition, OR'ed by the combination pass) or unconditionally, so by the time the emitter runs
the condition is already true. The fallback therefore must emit OpKill directly, with no branch
on a constant (the buggy code emitted OpSelectionMerge + OpBranchConditional(ctx.true_value, ...),
a redundant branch that always fell through to OpKill).

Because OpKill is a terminator and the demote If's EndIf emits its closing OpBranch into the same
SPIR-V block (Traverse, emit_spirv.cpp), the fallback must also emit an OpLabel after the OpKill so
that the closing OpBranch lands in a fresh block. Without it the module is invalid (spirv-val:
"Branch must appear in a block").

The fixture cuts the emitter from the real source and models the demote inside an If whose body
continues with the EndIf's closing OpBranch, then validates the module with spirv-val.

    python -I -B tests/py/test_demote_helper_invocation.py [--cxx g++] [--headers <SPIRV-Headers/include>] [--spirv-val spirv-val]
"""
import argparse
import os
from pathlib import Path
import shutil
import shlex
import struct
import subprocess
import sys
import unittest
import tempfile

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from tests.py.support import block   # noqa: E402
VK = ROOT / "gpu" / "vk"
SPIRV = VK / "eden" / "shader_recompiler" / "backend" / "spirv"

FIXTURE = r"""
#include <cstdint>
#include <cstdio>
#include <stdexcept>
#include <vector>
#include <sirit/sirit.h>
#include "shader_recompiler/profile.h"
#include "shader_recompiler/stage.h"
using Sirit::Id;
using Shader::Stage;
struct EmitContext : Sirit::Module {
    using Sirit::Module::Module;
    Shader::Profile profile{};
    Stage stage{Stage::Fragment};
    Id U1{};
    Id U32{};
    Id true_value{};
    Id false_value{};
};
@@DEMOTE@@
int main(int argc, char** argv) {
    // (mode, output)
    if (argc < 3) return 2;
    EmitContext ctx{0x00010600};
    ctx.stage = Stage::Fragment;
    ctx.profile.supported_spirv = 0x00010600;
    ctx.profile.support_demote_to_helper_invocation = argv[1][0] == '1';
    ctx.AddCapability(spv::Capability::Shader);
    if (ctx.profile.support_demote_to_helper_invocation) {
        ctx.AddCapability(spv::Capability::DemoteToHelperInvocation);
    }
    ctx.SetMemoryModel(spv::AddressingModel::Logical, spv::MemoryModel::GLSL450);
    ctx.U1 = ctx.TypeBool();
    ctx.U32 = ctx.TypeInt(32, false);
    ctx.true_value = ctx.ConstantTrue(ctx.U1);
    ctx.false_value = ctx.ConstantFalse(ctx.U1);
    const Id void_t{ctx.TypeVoid()};
    const Id main_id{ctx.OpFunction(void_t, spv::FunctionControlMask::MaskNone, ctx.TypeFunction(void_t))};
    // entry block: a Function-scope local that survives the demote (as Traverse leaves a live local)
    const Id ptr_t{ctx.TypePointer(spv::StorageClass::Function, ctx.U32)};
    const Id zero{ctx.Constant(ctx.U32, 0u)};
    const Id one{ctx.Constant(ctx.U32, 1u)};
    const Id l0{ctx.OpLabel()};
    const Id body{ctx.OpLabel()};
    const Id endif{ctx.OpLabel()};
    ctx.AddLabel(l0);
    const Id local{ctx.AddLocalVariable(ptr_t, spv::StorageClass::Function, zero)};
    ctx.OpStore(local, one);
    // the demote If (Traverse: If emits SelectionMerge + BranchConditional in the current block)
    ctx.OpSelectionMerge(endif, spv::SelectionControlMask::MaskNone);
    ctx.OpBranchConditional(ctx.true_value, body, endif);
    // demote body block (Traverse Block: AddLabel then the demote instruction)
    ctx.AddLabel(body);
    Shader::Backend::SPIRV::EmitDemoteToHelperInvocation(ctx);
    // Traverse EndIf: if (current_block) OpBranch(merge) -- emitted in the demote body block, no AddLabel
    ctx.OpBranch(endif);
    // merge block: continue with another instruction, then return
    ctx.AddLabel(endif);
    const Id v{ctx.OpLoad(ctx.U32, local)};
    ctx.OpStore(local, v);
    ctx.OpReturn();
    ctx.OpFunctionEnd();
    ctx.AddExecutionMode(main_id, spv::ExecutionMode::OriginUpperLeft);
    ctx.AddEntryPoint(spv::ExecutionModel::Fragment, main_id, "main", {});
    const std::vector<u32> code{ctx.Assemble()};
    FILE* f = std::fopen(argv[2], "wb");
    if (!f) return 3;
    if (std::fwrite(code.data(), 4, code.size(), f) != code.size()) {
        std::fclose(f);
        return 4;
    }
    if (std::fclose(f) != 0) return 5;
    return 0;
}
"""

OP_FUNCTION_END = 56
OP_LABEL, OP_SELECTION_MERGE, OP_BRANCH, OP_BRANCH_CONDITIONAL = 248, 247, 249, 250
OP_KILL, OP_RETURN, OP_DEMOTE = 252, 253, 5380
TERMINATORS = {OP_BRANCH, OP_BRANCH_CONDITIONAL, OP_KILL, OP_RETURN}


def instructions(words):
    i = 5
    while i < len(words):
        n = words[i] >> 16
        yield words[i] & 0xFFFF, words[i + 1:i + n]
        i += n


def function_blocks(ops):
    # the function's SPIR-V blocks: a block starts at its OpLabel and ends at its terminator
    blocks, current = [], None
    for op, operands in ops:
        if op == OP_FUNCTION_END:
            current = None
        elif op == OP_LABEL:
            current = [(op, operands)]
            blocks.append(current)
        elif current is not None:
            current.append((op, operands))
            if op in TERMINATORS:
                current = None
    return blocks


def check(name, ops, native):
    # the demote body block is the emitter's (the fixture opens it with AddLabel(body), the block
    # after the entry): the buggy code put its OpSelectionMerge + OpBranchConditional(ctx.true_value,
    # ...) there, a branch on a constant that always fell through to the OpKill
    blocks = function_blocks(ops)
    emitter_block = blocks[1]
    if native:
        # (count the opcodes in the raw stream, not blocks: two consecutive demotes in one block
        # would count as one block, not two demotes)
        demotes = [op for op, _ in ops if op == OP_DEMOTE]
        if len(demotes) != 1:
            raise SystemExit("FAIL: %s: the native path must emit exactly one OpDemoteToHelperInvocation" % name)
        # the emitter block is the demote body (the fixture opens it with AddLabel(body)): the native
        # path must not emit OpKill there (the fixture's own OpSelectionMerge/OpBranchConditional live in
        # the entry block, so they are not checked here)
        if any(op == OP_KILL for op, _ in emitter_block[1:]):
            raise SystemExit("FAIL: %s: the native path must not emit OpKill in the demote body" % name)
        return "one OpDemoteToHelperInvocation, no OpKill in the body"
    kills = [op for op, _ in ops if op == OP_KILL]
    if len(kills) != 1:
        raise SystemExit("FAIL: %s: the fallback must emit exactly one OpKill" % name)
    if any(op == OP_DEMOTE for op, _ in ops):
        raise SystemExit("FAIL: %s: the fallback must not emit OpDemoteToHelperInvocation" % name)
    bad = [op for op, _ in emitter_block[1:] if op in (OP_SELECTION_MERGE, OP_BRANCH_CONDITIONAL, OP_DEMOTE)]
    if bad:
        raise SystemExit("FAIL: %s: the fallback must not branch on a constant (OpSelectionMerge/"
                         "OpBranchConditional) or emit OpDemoteToHelperInvocation" % name)
    # the OpKill is a terminator: the If's EndIf emits its closing OpBranch into the same SPIR-V block
    # (Traverse), so the fallback must emit an OpLabel after the OpKill for the branch to land in a
    # fresh block. (Checked on the raw stream, so it holds even without spirv-val: if the AddLabel
    # were missing, the closing OpBranch would follow the OpKill in the same block and the module
    # would be invalid.)
    i = next(k for k, (op, _) in enumerate(ops) if op == OP_KILL)
    label = next((op for op, _ in ops[i+1:] if op == OP_LABEL), None)
    if label is None:
        raise SystemExit("FAIL: %s: the fallback must emit an OpLabel after the OpKill (the EndIf's closing "
                         "OpBranch must land in a fresh block, not after the terminator)" % name)
    j = next(k for k, (op, _) in enumerate(ops) if op == OP_LABEL and k > i)
    branch = next((op for op, _ in ops[j+1:] if op == OP_BRANCH), None)
    if branch is None:
        raise SystemExit("FAIL: %s: the fixture's closing OpBranch must follow the OpKill's fresh OpLabel "
                         "(the EndIf's branch must land in a fresh block)" % name)
    return "one OpKill, no branch, closing label"


def spirv_headers():
    """A SPIRV-Headers include dir: $LONGSHOT_SPIRV_HEADERS, else tools.lock's, else the CPM cache."""
    env = os.environ.get("LONGSHOT_SPIRV_HEADERS")
    if env:
        return Path(env)
    for base in (os.environ.get("LONGSHOT_HEADERS"), ROOT / "tools" / "headers"):
        d = Path(base or "") / "spirv-headers"
        if base and d.is_dir():
            inc = sorted(d.iterdir())[-1] / "include"
            if (inc / "spirv" / "unified1" / "spirv.h").exists():
                return inc
    inc = ROOT / "_deps" / "spirv-headers" / "include"
    if (inc / "spirv" / "unified1" / "spirv.h").exists():
        return inc
    cpm = Path(os.environ.get("CPM_SOURCE_CACHE", "")) / "spirv-headers"
    if cpm.is_dir():
        for d in sorted(cpm.iterdir()):
            inc = d / "include"
            if (inc / "spirv" / "unified1" / "spirv.h").exists():
                return inc
    return None


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--headers", type=Path, default=None)
    parser.add_argument("--cxx", default=None)
    parser.add_argument("--spirv-val", default=None)
    args = parser.parse_args(argv)
    if args.headers is None:
        args.headers = spirv_headers()
    if args.headers is None or not (args.headers / "spirv" / "unified1" / "spirv.h").exists():
        raise SystemExit("FAIL: no SPIRV-Headers include dir (pass --headers)")
    control = (SPIRV / "emit_spirv_control_flow.cpp").read_text(encoding="utf-8")
    cxx = args.cxx if args.cxx is not None else os.environ.get("CXX") or "g++"
    cxx_cmd = shlex.split(cxx)   # (honors a command with arguments, e.g. CXX='ccache clang++')
    demote = block(control, "void EmitDemoteToHelperInvocation(EmitContext& ctx)")
    fixture = FIXTURE.replace("@@DEMOTE@@", "namespace Shader::Backend::SPIRV {\n" + demote + "\n}\n")
    sirit = VK / "sirit"
    with tempfile.TemporaryDirectory(prefix="demote-helper-invocation-") as tmp:
        tmp = Path(tmp)
        cpp, exe = tmp / "fixture.cpp", tmp / "fixture.exe"
        cpp.write_text(fixture, encoding="utf-8")
        r = subprocess.run([*cxx_cmd, "-std=c++20", "-O1", "-I" + str(sirit / "include"), "-I" + str(sirit / "src"),
                            "-I" + str(args.headers), "-I" + str(VK / "eden"), "-I" + str(VK / "compat"), str(cpp),
                            *map(str, sorted((sirit / "src").rglob("*.cpp"))), "-o", str(exe)],
                           capture_output=True, text=True, timeout=600)
        if r.returncode:
            print(r.stdout + r.stderr)
            raise SystemExit("FAIL: the fixture did not build")
        for name, native in (("native", "1"), ("fallback", "0")):
            spv = tmp / ("%s.spv" % name)
            r = subprocess.run([str(exe), native, spv.name], capture_output=True, text=True, timeout=30, cwd=tmp)
            if r.returncode:
                print(r.stdout + r.stderr)
                raise SystemExit("FAIL: %s: the fixture stopped" % name)
            data = spv.read_bytes()
            ops = list(instructions(list(struct.unpack("<%dI" % (len(data) // 4), data))))
            what = check(name, ops, native == "1")
            validator = args.spirv_val or shutil.which("spirv-val")
            if validator:
                r = subprocess.run([validator, "--target-env", "vulkan1.3", str(spv)], capture_output=True, text=True,
                                   timeout=60)
                if r.returncode:
                    print(r.stdout + r.stderr)
                    raise SystemExit("FAIL: %s: spirv-val" % name)
            print("%s: %s, %s" % (name, what, "spirv-val ok" if validator else "spirv-val unavailable"))
    print("PASS: the demote fallback discards directly, with no branch on a constant")
    return 0


class DemoteHelperInvocation(unittest.TestCase):
    def test_demote_fallback_discards_directly(self):
        # (a CXX with arguments, e.g. 'ccache clang++', is honored: main splits it with shlex)
        cxx = os.environ.get("CXX") or shutil.which("clang++") or shutil.which("g++")
        headers = spirv_headers()
        if not cxx or headers is None:
            self.skipTest("needs a C++ compiler (CXX, clang++ or g++) and a SPIRV-Headers include dir")
        self.assertEqual(main(["--cxx", cxx, "--headers", str(headers)]), 0)


if __name__ == "__main__":
    sys.exit(main())
