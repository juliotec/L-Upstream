"""The Direct3D 12 back end's single storage buffers as one array, searched in loops (mma_layout.h storage_search_loop,
emit_spirv.h StorageArrayMode, docs/d3d12.md section 3.9), through the real SPIR-V back end, without game files or a GPU.

gpu/d3d12/tests/storage_search_loop_ir.cpp emits compute stages with 49 global accesses under the D3D12 profile, the switch off and on:
- many (13 singles in two banks, then five tables): on, the singles are one array variable (ssbo_array) and the search over
  them adds loops the compiler is asked not to unroll; its SPIR-V is at least 15 % smaller; off, no array, as before;
- few (2 singles): on is off's SPIR-V byte for byte (StorageArrayMode false; its other rules are
  gpu/d3d12/tests/test_d3d12_ssbo_array_registers.py's).
- group (float adds, one after an early return): with profile.group_f32_adds on, the program keeps the workgroup's sums and has
  the two group barriers around it (GroupF32Adds); off, neither.
Every module passes spirv-val. What Mesa and the driver make of it is measured offline (section 3.9).

    python -I -B gpu/d3d12/tests/test_d3d12_storage_search_loop.py --headers <SPIRV-Headers/include> [--spirv-val spirv-val] [--cxx g++] [--jobs N]
"""
import argparse
import concurrent.futures
import os
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

RUN_ALL_ARGS = ["--cxx", "{cxx}", "--headers", "{spirv_headers}", "--spirv-val", "{spirv_val}"]
RUN_ALL_SKIP = {"windows": "builds the SPIR-V back end with POSIX compiler flags and needs spirv-val: checked on Linux"}

ROOT = Path(__file__).resolve().parents[3]
VK = ROOT / "gpu" / "vk"

OP_NAME, OP_CONTROL_BARRIER, OP_LOOP_MERGE, DONT_UNROLL = 5, 224, 246, 0x2


def words_of(path):
    data = path.read_bytes()
    return list(struct.unpack("<%dI" % (len(data) // 4), data))


def shape(words):
    """(names, loops the compiler is asked not to unroll) of a SPIR-V module"""
    names, loops, i = set(), 0, 5
    while i < len(words):
        n, op = words[i] >> 16, words[i] & 0xFFFF
        if n == 0:
            break
        if op == OP_NAME:
            raw = struct.pack("<%dI" % (n - 2), *words[i + 2:i + n])
            names.add(raw.split(b"\0", 1)[0].decode("utf-8", "replace"))
        elif op == OP_LOOP_MERGE and n >= 4 and words[i + 3] & DONT_UNROLL:
            loops += 1
        i += n
    return names, loops


def cxx_std(cxx):
    """-std=c++23 where the compiler has it, else -std=c++2b: gpu/vk/compat/common/assert.h needs C++23's static in a
    constexpr function (g++ 13 refuses it under -std=c++20)"""
    probe = "constexpr int f(int n){if(n<0){static int x=0;return ++x;}return n;} static_assert(f(1)==1);"
    for std in ("-std=c++23", "-std=c++2b"):
        if subprocess.run([cxx, std, "-x", "c++", "-fsyntax-only", "-"], input=probe, text=True, capture_output=True).returncode == 0:
            return std
    sys.exit("FAIL: %s has no C++23 mode: the recompiler needs one" % cxx)


def flags(args):
    out = [cxx_std(args.cxx), "-include", str(VK / "compat" / "longshot_env.h"), "-O1", "-w", "-D_CRT_SECURE_NO_WARNINGS",
           "-DVK_NO_PROTOTYPES", "-DLSVK_INCLUDES=2", "-DNDEBUG"]
    for header in ("algorithm", "cstdio", "cstdlib", "cstring", "functional", "string", "vector"):
        out += ["-include", header]
    return out + ["-I" + str(p) for p in (VK, VK / "compat", ROOT / "gpu/compat", VK / "eden",
                                          VK / "sirit/include", VK / "sirit/src", args.headers)]


def build(args, folder):
    sources = sorted({p for d in ("eden/shader_recompiler/backend/spirv", "eden/shader_recompiler/frontend/ir",
                                  "eden/shader_recompiler/ir_opt", "sirit/src") for p in (VK / d).rglob("*.cpp")})
    f = flags(args)
    all_sources = [ROOT / "gpu" / "d3d12" / "tests" / "storage_search_loop_ir.cpp", *sources]
    objs = [folder / ("%03d-%s.o" % (i, s.stem)) for i, s in enumerate(all_sources)]
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        results = list(pool.map(lambda so: subprocess.run([args.cxx, *f, "-c", str(so[0]), "-o", str(so[1])],
                                                          capture_output=True, text=True), zip(all_sources, objs)))
    for source, result in zip(all_sources, results):
        if result.returncode:
            print(result.stdout, result.stderr, end="")
            return None, "%s does not compile" % source.name
    exe = folder / "storage_search_loop_ir.exe"
    linked = subprocess.run([args.cxx, *f, *map(str, objs), "-o", str(exe)], capture_output=True, text=True)
    if linked.returncode:
        print(linked.stdout, linked.stderr, end="")
        return None, "the fixture does not link"
    return exe, None


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--headers", type=Path, required=True)
    p.add_argument("--spirv-val", default="spirv-val")
    p.add_argument("--cxx", default="g++")
    p.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 4))
    a = p.parse_args()
    fails = []
    with tempfile.TemporaryDirectory(prefix="storage-search-loop-") as tmp:
        tmp = Path(tmp)
        exe, why = build(a, tmp)
        if exe is None:
            sys.exit("FAIL: " + str(why))
        modules = tmp / "modules"
        modules.mkdir()
        r = subprocess.run([str(exe), str(modules)], capture_output=True, text=True)
        print(r.stdout.strip())
        if r.returncode:
            fails.append("the fixture (exit %d)%s" % (r.returncode, ": " + r.stderr.strip() if r.stderr.strip() else ""))
        spvs = {spv.stem: spv for spv in sorted(modules.glob("*.spv"))}
        for name, spv in spvs.items():
            val = subprocess.run([a.spirv_val, "--target-env", "spv1.6", "--uniform-buffer-standard-layout", str(spv)],
                                 capture_output=True, text=True)
            if val.returncode:
                fails.append("%s: spirv-val: %s" % (name, (val.stdout + val.stderr).strip()[:400]))
        if len(spvs) != 6:
            fails.append("%d modules, not 6" % len(spvs))
        else:
            off, on = words_of(spvs["many_off"]), words_of(spvs["many_on"])
            (off_names, off_loops), (on_names, on_loops) = shape(off), shape(on)
            if "ssbo_array" in off_names:
                fails.append("many, off: the singles are an array")
            if "ssbo_array" not in on_names:
                fails.append("many, on: the singles are not one array")
            if on_loops <= off_loops:
                fails.append("many, on: %d loops not unrolled, off %d: the singles' search is not a loop" % (on_loops, off_loops))
            if len(on) > len(off) * 0.85:
                fails.append("many, on: %d words of SPIR-V against %d off, less than 15 %% smaller" % (len(on), len(off)))
            if spvs["few_on"].read_bytes() != spvs["few_off"].read_bytes():
                fails.append("few: on is not off's SPIR-V (StorageArrayMode must be false)")
            for name, want in (("group_off", 0), ("group_on", 2)):
                words = words_of(spvs[name])
                barriers, i = 0, 5
                while i < len(words) and words[i] >> 16:
                    barriers += words[i] & 0xFFFF == OP_CONTROL_BARRIER
                    i += words[i] >> 16
                if barriers != want or ("group_f32_sums" in shape(words)[0]) != bool(want):
                    fails.append("%s: %d group barriers, not %d, or its sums' variable" % (name, barriers, want))
            print("many: %d words off, %d on; loops not unrolled %d off, %d on" % (len(off), len(on), off_loops, on_loops))
    if fails:
        print("\n".join("FAIL: " + f for f in fails))
        sys.exit(1)
    print("PASS: 6 modules spirv-val clean; with 13 singles the search over them is one array in loops, smaller; with 2 "
          "the SPIR-V is as before")


if __name__ == "__main__":
    main()
