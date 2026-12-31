// The Direct3D 12 back end's shadow_patch (gpu/d3d12/d3d_shader.cpp), cut out of its source by
// gpu/d3d12/tests/test_d3d12_shadow_patch.py into d3d12_shadow_patch.inc, run on SPIR-V modules shaped like the shadow shader Intel's
// Arc driver miscompiles (program 5520 of the game's title: a phi whose arm a block cannot reach, a select around FAbs
// in Mesa's DXIL, and a solid box behind the menu's text). No game, GPU or Direct3D: the pass rewrites a module, and the
// modules it makes are read back here, then checked by spirv-val when the check is given it.
//
//     d3d12_shadow_patch_test                (the checks)
//     d3d12_shadow_patch_test patched.spv pattern|chain|loop|computed    (writes that module, patched, for spirv-val)
#include <array>
#include <cstdint>
#include <cstdio>
#include <functional>
#include <map>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "d3d12_shadow_patch.inc"

namespace {

enum : uint32_t {
    OpUndef = 1, OpLoopMerge = 246, OpCapability = 17, OpMemoryModel = 14, OpEntryPoint = 15, OpExecutionMode = 16, OpTypeVoid = 19, OpTypeBool = 20,
    OpTypeInt = 21, OpTypeFunction = 33, OpConstantTrue = 41, OpConstant = 43, OpFunction = 54, OpFunctionEnd = 56,
    OpIAdd = 128, OpIEqual = 170, OpBitwiseAnd = 199, OpPhi = 245, OpSelectionMerge = 247, OpLabel = 248, OpBranch = 249,
    OpBranchConditional = 250, OpSwitch = 251, OpReturn = 253,
    // (the ids every module's declarations use)
    t_void = 1, t_bool = 2, t_int = 3, f_main = 4, fn_t = 5, c_zero = 6, c_mask = 7, c_a = 8, c_b = 9, c_true = 10,
    // (the pattern's own; the chain's labels and results replace them)
    b0 = 11, b1 = 12, b2 = 13, b3 = 14, b4 = 15, p = 16, u = 17, q = 18, cond_phi = 19, u2 = 20,
};

int failures = 0;
void check(bool ok, const std::string& what) {
    if (!ok) std::printf("FAIL: %s\n", what.c_str()), failures++;
}

void op(std::vector<uint32_t>& w, uint32_t code, std::initializer_list<uint32_t> args) {
    w.push_back(((uint32_t)args.size() + 1) << 16 | code);
    w.insert(w.end(), args.begin(), args.end());
}

/// The declarations every module shares, up to the entry block: `bound` is the module's id bound.
std::vector<uint32_t> head(uint32_t bound, bool cond_constant = true) {
    std::vector<uint32_t> w{0x07230203, 0x00010600, 0, bound, 0};
    op(w, OpCapability, {1});                           // (Shader)
    op(w, OpMemoryModel, {0, 1});                       // (Logical, GLSL450)
    op(w, OpEntryPoint, {4, f_main, 0x6E69616D, 0});    // (Fragment "main")
    op(w, OpExecutionMode, {f_main, 7});                // (OriginUpperLeft)
    op(w, OpTypeVoid, {t_void});
    op(w, OpTypeBool, {t_bool});
    op(w, OpTypeInt, {t_int, 32, 1});
    op(w, OpTypeFunction, {fn_t, t_void});
    op(w, OpConstant, {t_int, c_zero, 0});
    op(w, OpConstant, {t_int, c_mask, 0x7FFFFFFF});
    op(w, OpConstant, {t_int, c_a, 1});
    op(w, OpConstant, {t_int, c_b, 2});
    if (cond_constant) op(w, OpConstantTrue, {t_bool, c_true});
    op(w, OpFunction, {t_void, f_main, 0, fn_t});
    op(w, OpLabel, {b0});
    return w;
}

/// The shape: one condition, a diamond whose false arm only reaches the merge, the merge's phi, and a then-block that only
/// the condition's true arm reaches, where an integer abs reads the phi; the merge after it keeps the phi as its other arm.
///   plain_branch: the then-block is reached by an unconditional branch (no condition to follow)
///   switch_edge:  the then-block is a switch's case (no condition to follow)
///   phi_cond:     the merge's condition is a phi (a loop's value, which the pass does not follow)
///   no_abs:       the then-block adds rather than takes an abs
///   twice:        the then-block reads the phi twice (one shadow serves both)
std::vector<uint32_t> pattern(bool plain_branch = false, bool switch_edge = false, bool phi_cond = false, bool no_abs = false,
                              bool twice = false) {
    std::vector<uint32_t> w = head(22, !phi_cond);
    const uint32_t cond = phi_cond ? cond_phi : c_true;
    op(w, OpSelectionMerge, {b2, 0});
    op(w, OpBranchConditional, {c_true, b1, b2});
    op(w, OpLabel, {b1});
    op(w, OpBranch, {b2});
    op(w, OpLabel, {b2});
    if (phi_cond) op(w, OpPhi, {t_bool, cond_phi, c_true, b0, c_true, b1});   // (a condition that is a phi)
    op(w, OpPhi, {t_int, p, c_a, b0, c_b, b1});
    if (plain_branch) op(w, OpBranch, {b3});
    else if (switch_edge) op(w, OpSwitch, {c_zero, b4, 0, b3});
    else {
        op(w, OpSelectionMerge, {b4, 0});
        op(w, OpBranchConditional, {cond, b3, b4});
    }
    op(w, OpLabel, {b3});
    if (no_abs) op(w, OpIAdd, {t_int, u, p, c_b});
    else op(w, OpBitwiseAnd, {t_int, u, p, c_mask});
    if (twice) op(w, OpBitwiseAnd, {t_int, u2, p, c_mask});
    op(w, OpBranch, {b4});
    op(w, OpLabel, {b4});
    op(w, OpPhi, {t_int, q, p, b2, u, b3});
    op(w, OpReturn, {});
    op(w, OpFunctionEnd, {});
    return w;
}

/// The same with the phi's true arm a phi of its own (5520's two levels): the merge's phi reads a phi whose false arm comes
/// from the block its edge skips, so the pass shadows both.
std::vector<uint32_t> chain() {
    enum : uint32_t { cb0 = 11, cb1 = 12, cb2 = 13, cb3 = 14, cb4 = 15, cb5 = 16, cb6 = 17, cp2 = 18, cp = 19, cu = 20, cq = 21 };
    std::vector<uint32_t> w = head(22);
    op(w, OpSelectionMerge, {cb2, 0});
    op(w, OpBranchConditional, {c_true, cb1, cb2});
    op(w, OpLabel, {cb1});
    op(w, OpBranch, {cb2});
    op(w, OpLabel, {cb2});
    op(w, OpPhi, {t_int, cp2, c_a, cb0, c_b, cb1});                  // (its false arm comes from cb0: skipped)
    op(w, OpSelectionMerge, {cb4, 0});
    op(w, OpBranchConditional, {c_true, cb3, cb4});
    op(w, OpLabel, {cb3});
    op(w, OpBranch, {cb4});
    op(w, OpLabel, {cb4});
    op(w, OpPhi, {t_int, cp, cp2, cb2, cp2, cb3});                   // (its true arm is the phi above)
    op(w, OpSelectionMerge, {cb6, 0});
    op(w, OpBranchConditional, {c_true, cb5, cb6});
    op(w, OpLabel, {cb5});
    op(w, OpBitwiseAnd, {t_int, cu, cp, c_mask});
    op(w, OpBranch, {cb6});
    op(w, OpLabel, {cb6});
    op(w, OpPhi, {t_int, cq, cp, cb4, cu, cb5});
    op(w, OpReturn, {});
    op(w, OpFunctionEnd, {});
    return w;
}

/// do { if (t) x = f(x); } while (c); y = abs(x);  as Eden emits it: c, no phi, is computed again each time round, and the block
/// after the loop is reached when it is false, the back edge taken when it was true. x at the header is a loop's phi: its back
/// edge is no dead arm. `inside`: the abs reads the loop's inner phi, whose arm is the header's
std::vector<uint32_t> loop(bool inside = false) {
    enum : uint32_t { pre = 11, header = 12, body = 13, then = 14, merge = 15, latch = 16, after = 17, x = 18, fx = 19, x2 = 20,
                      c = 21, y = 22 };
    std::vector<uint32_t> w = head(23);
    op(w, OpBranch, {header});
    op(w, OpLabel, {header});
    op(w, OpPhi, {t_int, x, c_a, pre, x2, latch});
    op(w, OpLoopMerge, {after, latch, 0});
    op(w, OpBranch, {body});
    op(w, OpLabel, {body});
    op(w, OpSelectionMerge, {merge, 0});
    op(w, OpBranchConditional, {c_true, then, merge});
    op(w, OpLabel, {then});
    op(w, OpIAdd, {t_int, fx, x, c_b});
    op(w, OpBranch, {merge});
    op(w, OpLabel, {merge});
    op(w, OpPhi, {t_int, x2, x, body, fx, then});
    op(w, OpBranch, {latch});
    op(w, OpLabel, {latch});
    op(w, OpIEqual, {t_bool, c, x2, c_b});
    op(w, OpBranchConditional, {c, header, after});
    op(w, OpLabel, {after});
    op(w, OpBitwiseAnd, {t_int, y, inside ? x2 : x, c_mask});
    op(w, OpReturn, {});
    op(w, OpFunctionEnd, {});
    return w;
}

/// The shape with the true arm's value computed in its own block: it does not dominate the edge that skips that block
std::vector<uint32_t> computed() {
    std::vector<uint32_t> w = pattern();
    std::vector<uint32_t> out(w.begin(), w.begin() + 5);
    for (size_t i = 5; i < w.size(); i += w[i] >> 16) {
        out.insert(out.end(), w.begin() + (long)i, w.begin() + (long)(i + (w[i] >> 16)));
        if ((w[i] & 0xFFFF) == OpLabel && w[i + 1] == b1) op(out, OpIAdd, {t_int, u2, c_a, c_b});
        if ((w[i] & 0xFFFF) == OpPhi && w[i + 2] == p) out[out.size() - 2] = u2;   // (its arm from b1)
    }
    return out;
}

struct Ins {
    size_t at;
    uint32_t n, op;
};

std::vector<Ins> instructions(const std::vector<uint32_t>& w) {
    std::vector<Ins> out;
    for (size_t i = 5; i < w.size();) {
        const uint32_t n = w[i] >> 16;
        if (!n || i + n > w.size()) return {};
        out.push_back({i, n, w[i] & 0xFFFF});
        i += n;
    }
    return out;
}

/// The instruction whose result id (its second operand) is `result`, or null.
const Ins* by_result(const std::vector<Ins>& mod, const std::vector<uint32_t>& w, uint32_t result) {
    for (const Ins& i : mod)
        if (i.n >= 3 && w[i.at + 2] == result) return &i;
    return nullptr;
}

std::vector<std::pair<uint32_t, uint32_t>> arms(const std::vector<uint32_t>& w, const Ins& phi) {
    std::vector<std::pair<uint32_t, uint32_t>> out;
    for (uint32_t k = 2; k + 1 < phi.n; k += 2) out.push_back({w[phi.at + 1 + k], w[phi.at + 2 + k]});
    return out;
}

const std::vector<std::pair<uint32_t, uint32_t>> none;

/// Runs the pass on `w`, then the checks a patched module gets: the bound and the length for `shadows` new two-arm phis, and
/// a module that still parses to its OpFunctionEnd. `untouched` expects no change at all.
void run(const char* name, std::vector<uint32_t>& w, bool untouched, uint32_t shadows) {
    const std::vector<uint32_t> before = w;
    const uint32_t old_bound = w[3];
    std::string why;
    const bool ok = shadow_patch(w, why);
    check(ok, std::string(name) + ": the pass accepts the module");
    if (!ok) return;
    if (untouched) {
        check(w == before, std::string(name) + ": the module is left as it was");
        return;
    }
    check(w[3] == old_bound + shadows, std::string(name) + ": the bound takes each shadow phi's id");
    check(w.size() == before.size() + 7 * shadows, std::string(name) + ": one two-arm phi per shadow");
    const auto mod = instructions(w);
    check(!mod.empty() && mod.back().op == OpFunctionEnd, std::string(name) + ": the module still parses to its end");
}

void tests() {
    {   // (the shape: the abs reads a shadow whose arms are both the value its true edge brings)
        std::vector<uint32_t> w = pattern();
        run("pattern", w, false, 1);
        const auto mod = instructions(w);
        const Ins* shadow = by_result(mod, w, 22);
        check(shadow && shadow->op == OpPhi, "pattern: the shadow is a phi");
        check(shadow && w[shadow->at + 1] == t_int, "pattern: the shadow keeps the phi's type");
        const auto a = shadow ? arms(w, *shadow) : none;
        check(a.size() == 2 && a[0] == std::pair<uint32_t, uint32_t>{c_b, b0} && a[1] == std::pair<uint32_t, uint32_t>{c_b, b1},
              "pattern: both arms are the value the true edge brings");
        const Ins* abs = by_result(mod, w, u);
        check(abs && abs->op == OpBitwiseAnd && w[abs->at + 3] == 22, "pattern: the abs reads the shadow");
        const Ins* phi = by_result(mod, w, p);
        const auto pa = phi ? arms(w, *phi) : none;
        check(pa.size() == 2 && pa[0] == std::pair<uint32_t, uint32_t>{c_a, b0} && pa[1] == std::pair<uint32_t, uint32_t>{c_b, b1},
              "pattern: the phi the merge's other arm keeps is unchanged");
        const Ins* merge = by_result(mod, w, q);
        const auto qa = merge ? arms(w, *merge) : none;
        check(qa.size() == 2 && qa[0] == std::pair<uint32_t, uint32_t>{p, b2}, "pattern: the merge still takes the phi");
        check(shadow && phi && shadow->at == phi->at + phi->n, "pattern: the shadow follows the phi in its block");
    }
    {   // (the chain: the phi's true arm is a phi of its own, so both are shadowed and the outer reads the inner)
        std::vector<uint32_t> w = chain();
        run("chain", w, false, 2);
        const auto mod = instructions(w);
        const Ins* outer = by_result(mod, w, 22);
        const Ins* inner = by_result(mod, w, 23);
        check(outer && outer->op == OpPhi && inner && inner->op == OpPhi, "chain: both shadows are phis");
        const auto ia = inner ? arms(w, *inner) : none;
        check(ia.size() == 2 && ia[0] == std::pair<uint32_t, uint32_t>{c_b, 11} && ia[1] == std::pair<uint32_t, uint32_t>{c_b, 12},
              "chain: the inner phi's dead arm is the value its true edge brings");
        const auto oa = outer ? arms(w, *outer) : none;
        check(oa.size() == 2 && oa[0] == std::pair<uint32_t, uint32_t>{23, 13} && oa[1] == std::pair<uint32_t, uint32_t>{23, 14},
              "chain: the outer phi's arms are the inner shadow");
        const Ins* abs = by_result(mod, w, 20);
        check(abs && w[abs->at + 3] == 22, "chain: the abs reads the outer shadow");
    }
    {   // (a block reached by an unconditional branch: no condition to follow)
        std::vector<uint32_t> w = pattern(true);
        run("plain branch", w, true, 0);
    }
    {   // (a switch's case: no condition to follow)
        std::vector<uint32_t> w = pattern(false, true);
        run("switch case", w, true, 0);
    }
    {   // (a condition that is a phi: a loop's value may change between the phi's edge and the branch)
        std::vector<uint32_t> w = pattern(false, false, true);
        run("phi condition", w, true, 0);
    }
    {   // (a loop's phi: the back edge's value is what the reader after the loop sees)
        std::vector<uint32_t> w = loop();
        run("loop", w, true, 0);
    }
    {   // (a phi inside the loop, read after it: shadowed or not, its arms are its own, the header's phi as it is)
        std::vector<uint32_t> w = loop(true);
        run("loop, inside", w, false, 1);
        const auto mod = instructions(w);
        const Ins* shadow = by_result(mod, w, 23);
        const auto a = shadow ? arms(w, *shadow) : none;
        check(a.size() == 2 && a[0] == std::pair<uint32_t, uint32_t>{18, 13} && a[1] == std::pair<uint32_t, uint32_t>{19, 14},
              "loop, inside: both arms are kept");
    }
    {   // (the live arm's value not defined on the dead edge: undefined there, and the module stays valid)
        std::vector<uint32_t> w = computed();
        const std::vector<uint32_t> before = w;
        std::string why;
        check(shadow_patch(w, why), "computed: the pass accepts the module");
        check(w[3] == before[3] + 2 && w.size() == before.size() + 7 + 3, "computed: a shadow phi and an undefined value");
        const auto mod = instructions(w);
        const Ins* abs = by_result(mod, w, u);
        const Ins* shadow = abs ? by_result(mod, w, w[abs->at + 3]) : nullptr;
        const auto a = shadow ? arms(w, *shadow) : none;
        const Ins* undefined = a.size() == 2 ? by_result(mod, w, a[0].first) : nullptr;
        check(undefined && undefined->op == OpUndef && a[1] == std::pair<uint32_t, uint32_t>{u2, b1},
              "computed: the edge that skips the value's block brings an undefined one");
    }
    {   // (no abs: nothing to shadow)
        std::vector<uint32_t> w = pattern(false, false, false, true);
        run("no abs", w, true, 0);
    }
    {   // (two reads of the phi in the block: one shadow, both rewritten)
        std::vector<uint32_t> w = pattern(false, false, false, false, true);
        run("two reads", w, false, 1);
        const auto mod = instructions(w);
        const Ins* first = by_result(mod, w, u);
        const Ins* second = by_result(mod, w, u2);
        check(first && w[first->at + 3] == 22, "two reads: the first reads the shadow");
        check(second && w[second->at + 3] == 22, "two reads: the second reads the same shadow");
    }
    {   // (a module with no function: nothing to do)
        std::vector<uint32_t> w = head(11);
        op(w, OpFunctionEnd, {});
        const std::vector<uint32_t> before = w;
        std::string why;
        check(shadow_patch(w, why) && w == before, "no function: the module is left as it was");
    }
    {   // (a malformed instruction: refused, never read past its end)
        std::vector<uint32_t> w = head(11);
        w.push_back(0);
        std::string why;
        check(!shadow_patch(w, why) && !why.empty(), "a malformed instruction is refused");
    }
    {
        std::vector<uint32_t> w{0x07230203, 0x00010600};
        std::string why;
        check(!shadow_patch(w, why) && why == "no module", "a module shorter than a header is refused");
    }
}

}  // namespace

int main(int argc, char** argv) {
    if (argc > 2) {   // (a patched module, for spirv-val)
        const std::string which = argv[2];
        std::vector<uint32_t> w = which == "chain" ? chain() : which == "loop" ? loop(true) : which == "computed" ? computed() : pattern();
        std::string why;
        if (!shadow_patch(w, why)) {
            std::printf("FAIL: the pattern module is refused: %s\n", why.c_str());
            return 1;
        }
        if (FILE* f = std::fopen(argv[1], "wb")) {
            std::fwrite(w.data(), 4, w.size(), f);
            std::fclose(f);
        } else {
            std::printf("FAIL: cannot write %s\n", argv[1]);
            return 1;
        }
    }
    tests();
    if (failures) {
        std::printf("%d failure(s)\n", failures);
        return 1;
    }
    std::printf("ok: a phi's unreachable arm is shadowed for the block that only one condition reaches\n");
    return 0;
}
