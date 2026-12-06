"""The non-native fallback for DemoteToHelperInvocation must discard the invocation directly.

The demote is only ever emitted inside the demote If's body (whose condition is the demote
condition, OR'ed by the combination pass) or unconditionally, so by the time the emitter runs
the condition is already true. The fallback therefore must emit OpKill directly. The buggy
code instead emits OpSelectionMerge + OpBranchConditional(ctx.true_value, ...) with a constant
true condition, which is a redundant branch that always falls through to OpKill.

The fixture cuts the emitter from the real source and checks the opcodes it produces.

    python -I -B tests/test_demote_helper_invocation.py --headers <SPIRV-Headers/include> [--cxx g++] [--spirv-val spirv-val]
"""
import argparse
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile

RUN_ALL_ARGS = ["--cxx", "{cxx}", "--headers", "{spirv_headers}"]

ROOT = Path(__file__).resolve().parents[1]
VK = ROOT / "gpu" / "vk"
SPIRV = VK / "eden" / "shader_recompiler" / "backend" / "spirv"


def block(text, marker, start=0):
    at = text.index(marker, start)
    end = text.index("{", at) + 1
    depth = 1
    while depth:
        depth += (text[end] == "{") - (text[end] == "}")
        end += 1
    return text[at:end]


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
    ctx.SetMemoryModel(spv::AddressingModel::Logical, spv::MemoryModel::GLSL450);
    ctx.U1 = ctx.TypeBool();
    ctx.true_value = ctx.ConstantTrue(ctx.U1);
    ctx.false_value = ctx.ConstantFalse(ctx.U1);
    const Id void_t{ctx.TypeVoid()};
    const Id main_id{ctx.OpFunction(void_t, spv::FunctionControlMask::MaskNone, ctx.TypeFunction(void_t))};
    ctx.AddLabel();
    Shader::Backend::SPIRV::EmitDemoteToHelperInvocation(ctx);
    ctx.OpReturn();
    ctx.OpFunctionEnd();
    ctx.AddEntryPoint(spv::ExecutionModel::Fragment, main_id, "main", {});
    const std::vector<u32> code{ctx.Assemble()};
    FILE* f = std::fopen(argv[2], "wb");
    if (!f) return 3;
    std::fwrite(code.data(), 4, code.size(), f);
    std::fclose(f);
    return 0;
}
"""

OP_FUNCTION, OP_FUNCTION_END = 54, 56
OP_SELECTION_MERGE, OP_BRANCH_CONDITIONAL, OP_KILL, OP_DEMOTE = 247, 250, 252, 5380


def instructions(words):
    i = 5
    while i < len(words):
        n = words[i] >> 16
        yield words[i] & 0xFFFF, words[i + 1:i + n]
        i += n


def function_ops(ops):
    current, body = None, []
    for op, operands in ops:
        if op == OP_FUNCTION:
            current = operands[1]
        elif op == OP_FUNCTION_END:
            current = None
        elif current is not None:
            body.append((op, operands))
    return body


def check(name, ops, native):
    body = function_ops(ops)
    kills = [o for o, _ in body if o == OP_KILL]
    demotes = [o for o, _ in body if o == OP_DEMOTE]
    merges = [o for o, _ in body if o == OP_SELECTION_MERGE]
    branches = [o for o, _ in body if o == OP_BRANCH_CONDITIONAL]
    if native:
        if len(demotes) != 1:
            raise SystemExit("FAIL: %s: the native path must emit exactly one OpDemoteToHelperInvocation" % name)
        if kills or merges or branches:
            raise SystemExit("FAIL: %s: the native path must not emit OpKill/OpSelectionMerge/OpBranchConditional" % name)
        return "one OpDemoteToHelperInvocation"
    if len(kills) != 1:
        raise SystemExit("FAIL: %s: the fallback must emit exactly one OpKill" % name)
    if demotes:
        raise SystemExit("FAIL: %s: the fallback must not emit OpDemoteToHelperInvocation" % name)
    if merges:
        raise SystemExit("FAIL: %s: the fallback must not emit OpSelectionMerge (it branches on a constant)" % name)
    if branches:
        raise SystemExit("FAIL: %s: the fallback must not emit OpBranchConditional (it branches on a constant)" % name)
    return "one OpKill, no branch"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--headers", type=Path, required=True)
    parser.add_argument("--cxx", default="g++")
    parser.add_argument("--spirv-val", default=None)
    args = parser.parse_args()
    control = (SPIRV / "emit_spirv_control_flow.cpp").read_text(encoding="utf-8")
    demote = block(control, "void EmitDemoteToHelperInvocation(EmitContext& ctx)", 0)
    fixture = FIXTURE.replace("@@DEMOTE@@", "namespace Shader::Backend::SPIRV {\n" + demote + "\n}\n")
    sirit = VK / "sirit"
    with tempfile.TemporaryDirectory(prefix="demote-helper-invocation-") as tmp:
        tmp = Path(tmp)
        cpp, exe = tmp / "fixture.cpp", tmp / "fixture.exe"
        cpp.write_text(fixture, encoding="utf-8")
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", "-I" + str(sirit / "include"), "-I" + str(sirit / "src"),
                            "-I" + str(args.headers), "-I" + str(VK / "eden"), "-I" + str(VK / "compat"), str(cpp),
                            *map(str, sorted((sirit / "src").rglob("*.cpp"))), "-o", str(exe)],
                           capture_output=True, text=True, timeout=600)
        if r.returncode:
            print(r.stdout + r.stderr)
            raise SystemExit("FAIL: the fixture did not build")
        for name, native in (("native", "1"), ("fallback", "0")):
            spv = tmp / ("%s.spv" % name)
            r = subprocess.run([str(exe), native, str(spv)], capture_output=True, text=True, timeout=30)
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


if __name__ == "__main__":
    main()