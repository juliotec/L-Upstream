"""The Direct3D 12 back end's comparison of a home with its shadow (gpu/vk/shaders/back_diff.comp) writes to the pool and to
the shadow each word where the home differs from the shadow, and nothing else: a word beside it keeps what the CPU wrote.

A home of the bounce goes back to its pool as far as the views changed it (gpu/d3d12/d3d_draw.cpp back_diffs, docs/d3d12.md
section 5.1): in Zora's River the homes went back whole, 68 MB a frame over PCIe, where the views had changed 1.4 MB. The blocks
of 256 bytes they changed went back whole after that, over what the CPU had written beside a changed word. The shader's own
main() is compiled as C++ here and run as the GPU runs it, a thread for each of a group's 256 invocations and a std::barrier for
barrier(), on ranges of 1 word to several groups' tiles of
4096 words (tiles inside the range, the last tile partly past the end, and a group past it all), with blocks of 64 words that
differ in one word (the first, the last, one between), in all of them, in half of them, or in one line of 16 and a word more.
Each store to the pool is counted: a changed word has one, any other none, so a word written back as it was read, over what the
CPU wrote since, fails too. No atomics on the pool: the B580 writes the line around one back whole. A tile inside the range has a path of its own that only reads, every read before
the compares (the GPU then has them all under way at once). Then back_diffs' dispatch: its count of words and group counts
reach each word once through the shader's index (more than 65535 groups in rows), and its root UAVs are the shader's bindings in
order (u0 the home, u1 its shadow, u2 the pool, u3 the pool's VRAM mirror, which gets the same words: RX_D3D12_BACK_MIRROR). A
range left out of the pool (RX_D3D12_BACK_LEAVE) is copied to the mirror whole and nothing else is stored; one left out before
goes back but for the words the pool has not as the shadow has them, the CPU's since.

Its SPIR-V is made at build time, as every shader's (gpu/vk/shaders/recipes.toml): with glslangValidator here it compiles for the
target its row names.

The way a home goes back around it (its shadow kept as its pool has it, its generation) is gpu/d3d12/tests/test_d3d12_bounce_homes.py's.

    python -I -B gpu/d3d12/tests/test_d3d12_back_diff.py [--cxx clang++] [--glslang glslangValidator]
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
SHADERS = ROOT / "gpu" / "vk" / "shaders"
COMP = SHADERS / "back_diff.comp"
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"
ROW = '{ name = "back_diff_comp", source = "back_diff.comp", target = "vulkan1.2" }'


# (GLSL's compute built-ins and the shader's buffers, for its main() compiled as C++: an invocation a thread)
HARNESS = r"""
#include <atomic>
#include <barrier>
#include <cstdint>
#include <cstdio>
#include <random>
#include <thread>
#include <vector>

using uint = uint32_t;
struct uvec3 {
    uint x, y, z;
};
thread_local uvec3 gl_LocalInvocationID, gl_WorkGroupID;
static std::barrier<>* group_barrier;
static void barrier() { group_barrier->arrive_and_wait(); }
static void atomicOr(uint& x, uint v) { std::atomic_ref<uint>(x).fetch_or(v); }
struct Buffer {
    uint* w;
};
static Buffer home, shadow;
/// The pool: write only, each word's stores counted
struct Word {
    uint v = 0;
    std::atomic<int> stores{0};
    void operator=(uint x) { v = x, stores++; }
    operator uint() const { return v; }
};
static struct {
    Word* w;
} pool, mirror;
static struct {
    uint count, how;
} pc;
%(shared)s
static void shader_main() %(body)s

constexpr uint kGroup = %(group)s, kTile = %(tile)s;   // (a group's invocations, and the words it compares)

/// gx x gy groups of the shader, one after the other, each as kGroup threads that meet at its barriers
static void dispatch(uint gx, uint gy) {
    std::barrier<> b(kGroup);
    group_barrier = &b;
    std::vector<std::thread> lanes;
    for (uint l = 0; l < kGroup; l++)
        lanes.emplace_back([=] {
            for (uint y = 0; y < gy; y++)
                for (uint x = 0; x < gx; x++) {
                    gl_LocalInvocationID = {l, 0, 0};
                    gl_WorkGroupID = {x, y, 0};
                    shader_main();
                    barrier();   // (the next group's shared words are the same ones)
                }
        });
    for (std::thread& t : lanes) t.join();
}

static int fails = 0;
static void check(bool ok, const char* what, long long a = 0, long long b = 0) {
    if (!ok && fails++ < 20) std::printf("FAIL: %%s (%%lld, %%lld)\n", what, a, b);
}

int main() {
    std::mt19937_64 rng(5376);
    const uint counts[] = {1, 5, 63, 64, 65, 255, 256, 257, 700, 1024, 1041, 2048 + 64 * 3 + 9, 4095, 4096, 4097,
                           2 * 4096 + 64 * 5 + 3};
    const uint kGuard = 300;   // (words past the range in each buffer: never touched)
    for (int round = 0; round < 4; round++)
        for (uint count : counts) {
            const uint n = count + kGuard;
            std::vector<uint> h(n), s(n), p0(n);
            std::vector<Word> p(n), m(n);   // (m: the pool's mirror, stored to when there is one)
            const uint how = (uint)(rng() %% 6);   // (mirrored; left out; merged, mirrored or not)
            const bool mirrored = how & 1, leave = how == 2, merge = how & 4;
            for (uint i = 0; i < n; i++) h[i] = (uint)rng(), p[i].v = m[i].v = p0[i] = (uint)rng();
            const std::vector<uint> m0 = p0;
            s = h;
            std::vector<int> differs((count + 63) / 64, 0);   // (each block of the range: how its shadow differs)
            for (size_t k = 0; k < differs.size(); k++) {
                const uint lo = (uint)k * 64, hi = std::min(count, lo + 64);
                switch (differs[k] = (int)(rng() %% 7)) {
                    case 1: s[lo] ^= 1u; break;                                      // (its first word)
                    case 2: s[hi - 1] ^= 0x80000000u; break;                         // (its last word)
                    case 3: s[lo + (uint)(rng() %% (hi - lo))] += 1u; break;         // (one between)
                    case 4: for (uint i = lo; i < hi; i++) s[i] = ~h[i]; break;     // (all of it)
                    case 5: for (uint i = lo; i < hi; i++) s[i] ^= (uint)(rng() & 1); break;   // (half of it)
                    case 6:                                                          // (a line, and the word past it)
                        for (uint i = lo + 16; i < std::min(hi, lo + 33); i++) s[i] = ~h[i];
                        break;
                    default: break;                                                  // (none)
                }
            }
            for (uint i = count; i < n; i++) s[i] = (uint)rng();   // (past the range: the shadow differs, and stays so)
            const std::vector<uint> h0 = h, s0 = s;
            home.w = h.data(), shadow.w = s.data(), pool.w = p.data(), mirror.w = m.data(), pc.count = count, pc.how = leave ? 2 : how & 5;
            if (merge)   // (the pool as the shadow has it, but for the words the CPU wrote since)
                for (uint i = 0; i < n; i++) if (rng() %% 4) p[i].v = p0[i] = s0[i];
            const uint groups = (count + kTile - 1) / kTile;
            dispatch(groups + (round %% 2), 1);   // (odd rounds: a group past the range too)
            for (uint i = 0; i < n; i++) {
                const bool changed = i < count && !leave && h0[i] != s0[i] && (!merge || p0[i] == s0[i]);
                const bool to_mirror = leave ? i < count : changed && mirrored;
                check(h[i] == h0[i], "the home is only read", count, i);
                check(p[i].stores == (changed ? 1 : 0), "stores to the pool: one for a changed word, none for another", count, i);
                check(p[i].v == (changed ? h0[i] : p0[i]), changed ? "a changed word reaches the pool"
                                                                : "an unchanged word, or one past the range, stays in the pool",
                      count, i);
                check(m[i].stores == (to_mirror ? 1 : 0) && m[i].v == (to_mirror ? h0[i] : m0[i]),
                      "the mirror gets each changed word once, all of a range left out, none without a mirror", count, i);
                check(s[i] == (changed ? h0[i] : s0[i]), changed ? "a changed word reaches the shadow"
                                                                : "an unchanged word, or one past the range, stays in the shadow",
                      count, i);
            }
        }
    if (fails) return 1;
    std::printf("ok: back_diff.comp\n");
    return 0;
}
"""


def run_shader(cxx, text, fails):
    group = re.search(r"layout\(local_size_x = (\d+)\) in;", text)
    shared = re.findall(r"^shared (uint \w+\[\d+\];)", text, re.M)
    if not group or len(shared) != 2:
        fails.append("back_diff.comp: a group of local_size_x invocations, its lines' bits and its words in shared memory")
        return
    if re.search(r"atomic\w+\((pool|mirror|shadow|home)\.", text):
        fails.append("back_diff.comp: no atomics on its buffers (the B580 writes the line around one back whole)")
    tile = re.search(r"const uint tile = \(gl_WorkGroupID\.x \+ gl_WorkGroupID\.y \* 65535u\) \* (\d+)u;", text)
    if int(group.group(1)) != 256 or not tile or int(tile.group(1)) != 4096 or \
            "for (uint k = 0u; k < 16u; k++) {" not in text:
        fails.append("back_diff.comp: 256 invocations a group, 16 words each, a tile of 4096 words")
        return
    whole = "if (tile + 4096u <= pc.count) {"
    reads = block(text, whole) if whole in text else ""
    if "home.w[tile + k * 256u + lane]" not in reads or "shadow.w[tile + k * 256u + lane]" not in reads or \
            any(x in reads for x in ("!=", "pool.", "= w[")):
        fails.append("back_diff.comp: a tile inside the range has a path of its own that reads the home's and the shadow's "
                     "words, every one before the compares, and does nothing else")
    body = block(text, "void main() {")[len("void main() "):]
    src = HARNESS % {"shared": "\n".join("static " + x for x in shared), "body": body, "group": group.group(1),
                     "tile": tile.group(1)}
    flags = subprocess.CREATE_NO_WINDOW | subprocess.BELOW_NORMAL_PRIORITY_CLASS if os.name == "nt" else 0
    with tempfile.TemporaryDirectory(prefix="d3d12-back-diff-") as temporary:
        folder = Path(temporary)
        (folder / "test.cpp").write_text(src, encoding="utf-8")
        exe = folder / "d3d12_back_diff_test.exe"
        steps = [[cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", str(folder / "test.cpp"),
                  "-o", str(exe)] + (["-static"] if os.name == "nt" else ["-pthread"]),
                 [str(exe)]]
        for command in steps:
            result = subprocess.run(command, creationflags=flags, capture_output=True, text=True, encoding="utf-8",
                                    errors="replace", timeout=300)
            print(result.stdout, end="")
            print(result.stderr, end="", file=sys.stderr)
            if result.returncode:
                fails.append("%s exits %d" % (Path(command[0]).name, result.returncode))
                break


def dispatch_checks(text, fails):
    src = DRAW.read_text(encoding="utf-8")
    diffs = block(src, "void diff_parts(ID3D12GraphicsCommandList* l, const std::vector<DiffPart>& parts) {")
    if "constexpr uint32_t kDiffMirrored = 1, kDiffLeave = 2, kDiffMerge = 4;" not in src or "pc.how == 2u" not in text or \
            "(pc.how & 4u) != 0u" not in text or "(pc.how & 1u) != 0u" not in text:
        fails.append("diff_parts: the bits of the shader's `how`")
    if "push[0] = (uint32_t)(r.n / 4);" not in diffs or "push[1] = r.how;" not in diffs or not re.search(r"layout\(push_constant\) uniform P \{ uint count; uint how; \} pc;",
                                                                     text):
        fails.append("back_diffs: the shader's count (its push block's first word) is the range's words")
    # (its buffers in the order of the shader's bindings, as root UAVs: through views the B580 writes the pool word by word)
    uavs = [("home_buf", 2, "r.at", "binding = 0) buffer Home"), ("shadow_buf", 3, "r.at", "binding = 1) buffer Shadow"),
            ("r.pool", 4, "r.pool_off", "binding = 2) buffer Pool")]
    for res, param, at, binding in uavs:
        if "l->SetComputeRootUnorderedAccessView(%d, %s->GetGPUVirtualAddress() + %s);" % (param, res, at) not in diffs or \
                binding not in text:
            fails.append("back_diffs: %s from %s at root parameter %d, the shader's %s" % (res, at, param, binding))
    root = block(src, "ID3D12RootSignature* back_diff_root() {")
    if "l->SetComputeRootUnorderedAccessView(5, r.mirror ? r.mirror->GetGPUVirtualAddress() + r.pool_off :" not in diffs or \
            "binding = 3) buffer Mirror" not in text or "for (UINT i = 0; i < 4; i++) {" not in root:
        fails.append("back_diffs: the pool's mirror, from the pool's own offset, at root parameter 5, the shader's binding 3")
    for part in ("params[2 + i].ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV;", "params[2 + i].Descriptor.ShaderRegister = i;",
                 "params[2 + i].Descriptor.RegisterSpace = kClassSpace[kUav];"):
        if part not in root:
            fails.append("back_diff_root: u0 to u2 are root UAVs from parameter 2: " + part)
    # (its groups: the shader's index reaches each word once)
    g = re.search(r"const uint64_t groups = \(r\.n / 4 \+ (\d+)\) / (\d+);", diffs)
    xy = re.search(r"gx = \(uint32_t\)std::min<uint64_t>\(groups, (\d+)\), gy = \(uint32_t\)\(\(groups \+ (\d+)\) / (\d+)\);",
                   diffs)
    index = re.search(r"const uint tile = \(gl_WorkGroupID\.x \+ gl_WorkGroupID\.y \* (\d+)u\) \* (\d+)u;", text)
    if not g or not xy or not index or "const uint i = tile + k * 256u + lane;" not in text:
        fails.append("back_diffs: its group counts, and the shader's index, as this check reads them")
        return
    per, row = int(index.group(2)), int(index.group(1))
    if int(g.group(1)) != per - 1 or int(g.group(2)) != per or int(xy.group(1)) != row or int(xy.group(2)) != row - 1 or \
            int(xy.group(3)) != row:
        fails.append("back_diffs: a tile of %s words a group, in rows of %s: the shader's" % (per, row))
    for words in (1, 4095, 4096, 4097, 65535 * 4096, 65535 * 4096 + 1, 3 * 65535 * 4096 + 77, 1 << 27):
        groups = (words + per - 1) // per
        gx, gy = min(groups, row), (groups + row - 1) // row
        if gx > 65535 or gy > 65535:
            fails.append("back_diffs: %d words take more groups than a dispatch's dimension" % words)
        # (group (x, y) is index x + y * row: with gx == row the indexes are 0 to gx * gy - 1, each once; one row is 0 to gx - 1)
        if (gy == 1 and gx != groups) or (gy > 1 and (gx != row or gx * gy < groups)):
            fails.append("back_diffs: %d words: groups %d x %d do not reach each of its %d groups once" % (words, gx, gy, groups))


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default="c++")
    p.add_argument("--glslang", default="glslangValidator")
    a = p.parse_args()
    fails = []
    if ROW not in (SHADERS / "recipes.toml").read_text(encoding="utf-8"):
        fails.append("gpu/vk/shaders/recipes.toml: back_diff.comp's row")
    text = COMP.read_text(encoding="utf-8")
    run_shader(a.cxx, text, fails)
    dispatch_checks(text, fails)
    glslang = shutil.which(a.glslang)
    compiled = "its compile not checked (no %s)" % a.glslang
    if glslang:
        with tempfile.TemporaryDirectory(prefix="d3d12-back-diff-") as tmp:
            r = subprocess.run([glslang, "-V", "--target-env", "vulkan1.2", "-o", str(Path(tmp) / "out.spv"), str(COMP)],
                               capture_output=True, text=True)
        compiled = "it compiles"
        if r.returncode:
            fails.append("back_diff.comp does not compile:\n" + r.stdout + r.stderr)
    for f in fails:
        print("FAIL: " + f)
    if fails:
        raise SystemExit(1)
    print("ok: back_diff.comp writes the words where the home differs from its shadow, and nothing else; %s" % compiled)


if __name__ == "__main__":
    main()
