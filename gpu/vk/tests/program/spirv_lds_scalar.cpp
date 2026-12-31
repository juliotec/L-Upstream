// Thread-private Workgroup scalar array scalarization (gpu/vk/spirv_lds_scalar.h): positive promotion to Function variables
// (3D LocalInvocationId affine linearization, LocalInvocationIndex, f32 arrays, identity phi cycles, dead helper closure,
// provably dead WorkgroupMemory subgroup barrier removal), strict rejection of every unsafe pattern (non-injective thread
// indexing, uniform/shared indexing, out-of-bounds array length, slot >= stride/4, live helpers, atomics, conflicting phis,
// volatile loads, multiple workgroup vars / entry points, non-4 ArrayStride, LocalSizeId), and module-id stamp separation.
#include "check.h"
#include "source_text.h"
#include "spirv_operands.h"
#include "spirv_pass_common.h"

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "cut/spirv_lds_scalar_pass.inc"

namespace {

using Words = std::vector<uint32_t>;

struct Arg {
    uint32_t w;
    const uint32_t* p;
    size_t n;
    Arg(uint32_t x) : w(x), p(nullptr), n(1) {}
    Arg(const Words& v) : w(0), p(v.data()), n(v.size()) {}
};

Words insn(uint16_t op, std::initializer_list<Arg> args) {
    Words out = {op};
    for (const Arg& a : args) {
        if (a.p) out.insert(out.end(), a.p, a.p + a.n);
        else out.push_back(a.w);
    }
    out[0] = ((uint32_t)out.size() << 16) | op;
    return out;
}

Words str_words(const std::string& s) {
    std::string b = s + '\0';
    while (b.size() % 4u) b += '\0';
    Words out(b.size() / 4u);
    std::memcpy(out.data(), b.data(), b.size());
    return out;
}

void cat(Words& dst, const Words& src) { dst.insert(dst.end(), src.begin(), src.end()); }

Words make_module(uint32_t bound, const Words& body, uint32_t version = 0x00010600u) {
    Words out = {0x07230203u, version, 0u, bound, 0u};
    cat(out, body);
    return out;
}

bool check_valid(const Words& spv) {
#ifdef CHECK_SPIRV_VAL
    TempDir dir;
    const std::string p = dir / "m.spv";
    write_file(p, spv.data(), spv.size() * 4u);
    return spirv_valid(p);
#else
    (void)spv;
    return true;
#endif
}

struct ParsedInsn {
    uint16_t op;
    Words args;
};

std::vector<ParsedInsn> parse_insns(const Words& spv) {
    std::vector<ParsedInsn> out;
    size_t i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        REQUIRE(wc >= 1u);
        REQUIRE(i + wc <= spv.size());
        out.push_back({op, Words(spv.begin() + (ptrdiff_t)(i + 1u), spv.begin() + (ptrdiff_t)(i + wc))});
        i += wc;
    }
    return out;
}

int count_vars_in_storage(const Words& spv, uint32_t storage) {
    int n = 0;
    for (const auto& in : parse_insns(spv)) {
        if (in.op == 59u && in.args.size() >= 3u && in.args[2] == storage) n++;
    }
    return n;
}

int count_op(const Words& spv, uint16_t op) {
    int n = 0;
    for (const auto& in : parse_insns(spv)) {
        if (in.op == op) n++;
    }
    return n;
}

bool entry_interface_contains(const Words& spv, uint32_t id) {
    for (const auto& in : parse_insns(spv)) {
        if (in.op != 15u || in.args.size() < 3u) continue;
        size_t j = 2u;
        while (j < in.args.size()) {
            const uint32_t wd = in.args[j++];
            if (!(wd & 0xFFu) || !(wd & 0xFF00u) || !(wd & 0xFF0000u) || !(wd & 0xFF000000u)) break;
        }
        for (size_t k = j; k < in.args.size(); k++) {
            if (in.args[k] == id) return true;
        }
    }
    return false;
}

// Builds a valid compute SPIR-V module exercising the 3D LocalInvocationId affine pattern, identity OpPhi in a loop,
// optional dead/live helpers, optional subgroup barrier & subgroup op placement, and customizable negative knobs.
struct BuilderOpts {
    uint32_t wg_x = 8, wg_y = 8, wg_z = 8;
    uint32_t arr_len = 4608;          // 512 * 9
    uint32_t stride = 36;             // 9 u32 slots
    uint32_t slot_c = 32;             // byte offset for third access (slot 8)
    uint32_t y_shift = 3;             // *8
    uint32_t z_shift = 6;             // *64
    bool omit_y = false;              // make 2D/3D indexing non-injective
    bool use_const_tid = false;       // make tid uniform constant (non-injective)
    bool use_local_index = false;     // use BuiltIn LocalInvocationIndex + OpShiftLeftLogical
    bool float_elem = false;          // use f32 Workgroup array
    bool use_inbounds_ac = false;     // use OpInBoundsAccessChain
    bool add_dead_helper = true;      // uncalled helper touching wg_var
    bool add_dead_caller = false;     // second dead helper calling the first dead helper
    bool call_helper_live = false;    // entry_fn calls helper touching wg_var
    bool add_subgroup_barrier = true; // OpControlBarrier(Subgroup, Subgroup, AcquireRelease|WorkgroupMemory) in loop
    bool add_workgroup_barrier = false;
    bool subgroup_op_before_loop = true;
    bool subgroup_op_after_barrier = false;
    bool subgroup_op_in_loop_before_barrier = false;
    bool atomic_on_ac = false;
    bool conflicting_phi = false;
    bool second_wg_var = false;
    bool vertex_stage = false;
    bool second_entry_point = false;
    bool volatile_load = false;
    bool bad_array_stride = false;
    bool use_local_size_id = false;
};

Words build_shader(const BuilderOpts& o) {
    // Fixed IDs for readability and deterministic validation.
    enum : uint32_t {
        kVoid = 1,
        kBool = 2,
        kU32 = 3,
        kF32 = 4,
        kUVec3 = 5,
        kPtrInUVec3 = 6,
        kPtrInU32 = 7,
        kConstArrLen = 8,
        kArrTy = 9,
        kPtrWgArr = 10,
        kPtrWgElem = 11,
        kFnVoidTy = 12,
        kFnHelperTy = 13,
        kMainFn = 14,
        kMain2Fn = 15,
        kHelperFn = 16,
        kHelperCallerFn = 17,
        kLocalIdVar = 18,
        kLocalIdxVar = 19,
        kWgVar = 20,
        kWgVar2 = 21,
        kConst0 = 22,
        kConst2 = 23,
        kConstYShift = 24,
        kConstZShift = 25,
        kConstStride = 26,
        kConstSlotA = 27,   // 8 (slot 2)
        kConstSlotC = 28,   // o.slot_c
        kConstSubgroup = 29,
        kConstWorkgroup = 30,
        kConstSemWg = 31,
        kConstVal42 = 32,
        kConstFVal = 33,
        kConstTrue = 34,
        kConstWgDimX = 35,
        kConstWgDimY = 36,
        kConstWgDimZ = 37,
        kConstShiftStride = 38,
        kConstZeroSem = 39,
        kConstOne = 40,
        kConstOtherRoot = 41,
        // Labels & SSA values inside helpers and main
        kHelperParam = 50,
        kHelperLbl = 51,
        kHelperAc = 52,
        kHelperLd = 53,
        kCallerLbl = 54,
        kCallerCall = 55,
        kMain2Lbl = 56,
        kEntryLbl = 60,
        kLoopHdrLbl = 61,
        kLoopBodyLbl = 62,
        kLoopContLbl = 63,
        kLoopMergeLbl = 64,
        kLdLid = 70,
        kLx = 71,
        kLy = 72,
        kLz = 73,
        kLySh = 74,
        kLxy = 75,
        kLzSh = 76,
        kTid = 77,
        kRoot = 78,
        kSgBefore = 79,
        kCallLive = 80,
        kAddA = 81,
        kIdxA = 82,
        kAcA = 83,
        kPhiRoot = 84,
        kPhiCnt = 85,
        kSgInLoop = 86,
        kIdx0 = 87,
        kAc0 = 88,
        kLd0 = 89,
        kAddC = 90,
        kIdxC = 91,
        kAcC = 92,
        kLdC = 93,
        kAtomRes = 94,
        kCntNext = 95,
        kLoopCond = 96,
        kSgAfter = 97,
        kBound = 100
    };

    const uint32_t elem_ty = o.float_elem ? kF32 : kU32;
    const uint32_t store_val = o.float_elem ? kConstFVal : kConstVal42;
    const uint16_t ac_op = o.use_inbounds_ac ? 66u : 65u;
    const bool uses_sg_ballot = o.subgroup_op_before_loop || o.subgroup_op_after_barrier || o.subgroup_op_in_loop_before_barrier;

    Words b;
    cat(b, insn(17, {1u}));                        // OpCapability Shader
    if (uses_sg_ballot) cat(b, insn(17, {62u}));   // OpCapability GroupNonUniformVote
    cat(b, insn(14, {0u, 1u}));                    // OpMemoryModel Logical GLSL450

    // Entry point interface list (SPIR-V 1.6 requires all statically used globals).
    Words iface;
    if (o.use_local_index) iface.push_back(kLocalIdxVar);
    else iface.push_back(kLocalIdVar);
    iface.push_back(kWgVar);
    if (o.second_wg_var) iface.push_back(kWgVar2);

    cat(b, insn(15, {o.vertex_stage ? 0u : 5u, kMainFn, str_words("main"), iface}));
    if (o.second_entry_point) cat(b, insn(15, {5u, kMain2Fn, str_words("main2")}));

    if (!o.vertex_stage) {
        if (o.use_local_size_id) cat(b, insn(331, {kMainFn, 38u, kConstWgDimX, kConstWgDimY, kConstWgDimZ}));
        else cat(b, insn(16, {kMainFn, 17u, o.wg_x, o.wg_y, o.wg_z}));
        if (o.second_entry_point) cat(b, insn(16, {kMain2Fn, 17u, 1u, 1u, 1u}));
    }

    // Debug names (including on wg_var and ac result to verify dead-ID cleanup).
    cat(b, insn(5, {kWgVar, str_words("scratch_lds")}));
    cat(b, insn(5, {kAcA, str_words("slot_ptr_a")}));
    if (o.add_dead_helper) cat(b, insn(5, {kHelperFn, str_words("dead_lds_helper")}));

    // Decorations
    if (o.use_local_index) cat(b, insn(71, {kLocalIdxVar, 11u, 29u}));   // BuiltIn LocalInvocationIndex
    else cat(b, insn(71, {kLocalIdVar, 11u, 27u}));                      // BuiltIn LocalInvocationId
    if (o.bad_array_stride) cat(b, insn(71, {kArrTy, 6u, 8u}));          // ArrayStride 8

    // Types & Constants
    cat(b, insn(19, {kVoid}));
    cat(b, insn(20, {kBool}));
    cat(b, insn(21, {kU32, 32u, 0u}));
    cat(b, insn(22, {kF32, 32u}));
    cat(b, insn(23, {kUVec3, kU32, 3u}));
    cat(b, insn(32, {kPtrInUVec3, 1u, kUVec3}));
    cat(b, insn(32, {kPtrInU32, 1u, kU32}));
    cat(b, insn(43, {kU32, kConstArrLen, o.arr_len}));
    cat(b, insn(28, {kArrTy, elem_ty, kConstArrLen}));
    cat(b, insn(32, {kPtrWgArr, 4u, kArrTy}));
    cat(b, insn(32, {kPtrWgElem, 4u, elem_ty}));
    cat(b, insn(33, {kFnVoidTy, kVoid}));
    cat(b, insn(33, {kFnHelperTy, kVoid, kU32}));

    cat(b, insn(43, {kU32, kConst0, 0u}));
    cat(b, insn(43, {kU32, kConst2, 2u}));
    cat(b, insn(43, {kU32, kConstYShift, o.y_shift}));
    cat(b, insn(43, {kU32, kConstZShift, o.z_shift}));
    cat(b, insn(43, {kU32, kConstStride, o.stride}));
    cat(b, insn(43, {kU32, kConstSlotA, 8u}));
    cat(b, insn(43, {kU32, kConstSlotC, o.slot_c}));
    cat(b, insn(43, {kU32, kConstSubgroup, 3u}));
    cat(b, insn(43, {kU32, kConstWorkgroup, 2u}));
    cat(b, insn(43, {kU32, kConstSemWg, 0x108u}));
    cat(b, insn(43, {kU32, kConstVal42, 42u}));
    cat(b, insn(43, {kF32, kConstFVal, 0x3F800000u}));   // 1.0f
    cat(b, insn(41, {kBool, kConstTrue}));
    cat(b, insn(43, {kU32, kConstWgDimX, o.wg_x}));
    cat(b, insn(43, {kU32, kConstWgDimY, o.wg_y}));
    cat(b, insn(43, {kU32, kConstWgDimZ, o.wg_z}));
    cat(b, insn(43, {kU32, kConstShiftStride, 4u}));   // << 4 == * 16 (4 slots)
    cat(b, insn(43, {kU32, kConstZeroSem, 0u}));
    cat(b, insn(43, {kU32, kConstOne, 1u}));
    cat(b, insn(43, {kU32, kConstOtherRoot, 0u}));

    // Global variables
    if (o.use_local_index) cat(b, insn(59, {kPtrInU32, kLocalIdxVar, 1u}));
    else cat(b, insn(59, {kPtrInUVec3, kLocalIdVar, 1u}));
    cat(b, insn(59, {kPtrWgArr, kWgVar, 4u}));
    if (o.second_wg_var) cat(b, insn(59, {kPtrWgArr, kWgVar2, 4u}));

    // Optional helper touching wg_var
    if (o.add_dead_helper || o.call_helper_live) {
        cat(b, insn(54, {kVoid, kHelperFn, 0u, kFnHelperTy}));
        cat(b, insn(55, {kU32, kHelperParam}));
        cat(b, insn(248, {kHelperLbl}));
        cat(b, insn(65, {kPtrWgElem, kHelperAc, kWgVar, kHelperParam}));
        cat(b, insn(61, {elem_ty, kHelperLd, kHelperAc}));
        cat(b, insn(253, {}));
        cat(b, insn(56, {}));
    }
    if (o.add_dead_caller && o.add_dead_helper) {
        cat(b, insn(54, {kVoid, kHelperCallerFn, 0u, kFnVoidTy}));
        cat(b, insn(248, {kCallerLbl}));
        cat(b, insn(57, {kVoid, kCallerCall, kHelperFn, kConst0}));
        cat(b, insn(253, {}));
        cat(b, insn(56, {}));
    }
    if (o.second_entry_point) {
        cat(b, insn(54, {kVoid, kMain2Fn, 0u, kFnVoidTy}));
        cat(b, insn(248, {kMain2Lbl}));
        cat(b, insn(253, {}));
        cat(b, insn(56, {}));
    }

    // Entry function
    cat(b, insn(54, {kVoid, kMainFn, 0u, kFnVoidTy}));
    cat(b, insn(248, {kEntryLbl}));
    if (o.use_const_tid) {
        cat(b, insn(132, {kU32, kRoot, kConstOne, kConstStride}));
    } else if (o.use_local_index) {
        cat(b, insn(61, {kU32, kTid, kLocalIdxVar}));
        cat(b, insn(196, {kU32, kRoot, kTid, kConstShiftStride}));   // tid << 4
    } else {
        cat(b, insn(61, {kUVec3, kLdLid, kLocalIdVar}));
        cat(b, insn(81, {kU32, kLx, kLdLid, 0u}));
        cat(b, insn(81, {kU32, kLy, kLdLid, 1u}));
        cat(b, insn(81, {kU32, kLz, kLdLid, 2u}));
        if (o.omit_y) {
            cat(b, insn(196, {kU32, kLzSh, kLz, kConstZShift}));
            cat(b, insn(128, {kU32, kTid, kLzSh, kLx}));
        } else {
            cat(b, insn(196, {kU32, kLySh, kLy, kConstYShift}));
            cat(b, insn(128, {kU32, kLxy, kLySh, kLx}));
            cat(b, insn(196, {kU32, kLzSh, kLz, kConstZShift}));
            cat(b, insn(128, {kU32, kTid, kLzSh, kLxy}));
        }
        cat(b, insn(132, {kU32, kRoot, kTid, kConstStride}));
    }
    if (o.subgroup_op_before_loop) {
        cat(b, insn(335, {kBool, kSgBefore, kConstSubgroup, kConstTrue}));   // OpGroupNonUniformAny
    }
    if (o.call_helper_live) {
        cat(b, insn(57, {kVoid, kCallLive, kHelperFn, kConst0}));
    }
    // Store to slot 2 (offset 8) before loop
    cat(b, insn(128, {kU32, kAddA, kRoot, kConstSlotA}));
    cat(b, insn(195, {kU32, kIdxA, kAddA, kConst2}));
    cat(b, insn(ac_op, {kPtrWgElem, kAcA, kWgVar, kIdxA}));
    cat(b, insn(62, {kAcA, store_val}));
    cat(b, insn(249, {kLoopHdrLbl}));

    // Loop header with identity OpPhi carrying kRoot (or conflicting root)
    cat(b, insn(248, {kLoopHdrLbl}));
    if (o.conflicting_phi) {
        cat(b, insn(245, {kU32, kPhiRoot, kRoot, kEntryLbl, kConstOtherRoot, kLoopContLbl}));
    } else {
        cat(b, insn(245, {kU32, kPhiRoot, kRoot, kEntryLbl, kPhiRoot, kLoopContLbl}));
    }
    cat(b, insn(245, {kU32, kPhiCnt, kConst0, kEntryLbl, kCntNext, kLoopContLbl}));
    cat(b, insn(246, {kLoopMergeLbl, kLoopContLbl, 0u}));
    cat(b, insn(249, {kLoopBodyLbl}));

    // Loop body
    cat(b, insn(248, {kLoopBodyLbl}));
    if (o.subgroup_op_in_loop_before_barrier) {
        cat(b, insn(335, {kBool, kSgInLoop, kConstSubgroup, kConstTrue}));
    }
    if (o.add_subgroup_barrier) {
        cat(b, insn(224, {kConstSubgroup, kConstSubgroup, kConstSemWg}));
    }
    if (o.add_workgroup_barrier) {
        cat(b, insn(224, {kConstWorkgroup, kConstWorkgroup, kConstSemWg}));
    }
    // Load slot 0 (no IAdd)
    cat(b, insn(194, {kU32, kIdx0, kPhiRoot, kConst2}));
    cat(b, insn(ac_op, {kPtrWgElem, kAc0, kWgVar, kIdx0}));
    if (o.volatile_load) cat(b, insn(61, {elem_ty, kLd0, kAc0, 0x1u}));
    else cat(b, insn(61, {elem_ty, kLd0, kAc0}));

    // Access slot C (offset o.slot_c)
    cat(b, insn(128, {kU32, kAddC, kPhiRoot, kConstSlotC}));
    cat(b, insn(195, {kU32, kIdxC, kAddC, kConst2}));
    cat(b, insn(ac_op, {kPtrWgElem, kAcC, kWgVar, kIdxC}));
    if (o.atomic_on_ac) {
        cat(b, insn(234, {kU32, kAtomRes, kAcC, kConstWorkgroup, kConstZeroSem, kConstOne}));   // OpAtomicIAdd
    } else {
        cat(b, insn(62, {kAcC, kLd0}));
        cat(b, insn(61, {elem_ty, kLdC, kAcC}));
    }
    cat(b, insn(249, {kLoopContLbl}));

    // Loop continue
    cat(b, insn(248, {kLoopContLbl}));
    cat(b, insn(128, {kU32, kCntNext, kPhiCnt, kConstOne}));
    cat(b, insn(176, {kBool, kLoopCond, kCntNext, kConst2}));   // OpULessThan
    cat(b, insn(250, {kLoopCond, kLoopHdrLbl, kLoopMergeLbl}));

    // Merge / exit
    cat(b, insn(248, {kLoopMergeLbl}));
    if (o.subgroup_op_after_barrier) {
        cat(b, insn(335, {kBool, kSgAfter, kConstSubgroup, kConstTrue}));
    }
    cat(b, insn(253, {}));
    cat(b, insn(56, {}));

    return make_module(kBound, b);
}

}   // namespace

TEST_CASE("3D LocalInvocationId thread-private Workgroup array promotes cleanly to Function scalars") {
    const BuilderOpts o{};
    const Words orig = build_shader(o);
    REQUIRE(check_valid(orig));

    Words out;
    spirv_lds_scalar::Report rep{};
    REQUIRE(spirv_lds_scalar::scalarize(orig.data(), orig.size(), out, &rep));
    CHECK(rep.slots == 3u);   // slots 0, 2, 8 accessed
    CHECK(rep.barriers_removed == 1u);
    CHECK(rep.dead_helpers == 1u);
    CHECK(count_vars_in_storage(out, 4u) == 0);   // 0 Workgroup vars
    CHECK(count_vars_in_storage(out, 7u) == 3);   // 3 Function vars
    CHECK(count_op(out, 224u) == 0);              // dead subgroup barrier dropped
    CHECK(count_op(out, 54u) == 1);               // only entry_fn survives
    CHECK(!entry_interface_contains(out, 20u));   // wg_var stripped from OpEntryPoint
    CHECK(check_valid(out));

    // Idempotent: a second pass sees no Workgroup variable and leaves output untouched.
    Words second;
    CHECK(!spirv_lds_scalar::scalarize(out.data(), out.size(), second));
    CHECK(second.empty());
}

TEST_CASE("LocalInvocationIndex + OpShiftLeftLogical + f32 array + OpInBoundsAccessChain") {
    BuilderOpts o{};
    o.wg_x = 64;
    o.wg_y = 1;
    o.wg_z = 1;
    o.arr_len = 256;       // 64 * 4
    o.stride = 16;         // unused under use_local_index (uses << 4)
    o.slot_c = 12;         // slot 3
    o.use_local_index = true;
    o.float_elem = true;
    o.use_inbounds_ac = true;
    o.add_dead_helper = false;
    o.subgroup_op_before_loop = false;
    const Words orig = build_shader(o);
    REQUIRE(check_valid(orig));

    Words out;
    spirv_lds_scalar::Report rep{};
    REQUIRE(spirv_lds_scalar::scalarize(orig.data(), orig.size(), out, &rep));
    CHECK(rep.slots == 3u);
    CHECK(rep.barriers_removed == 1u);
    CHECK(rep.dead_helpers == 0u);
    CHECK(count_vars_in_storage(out, 4u) == 0);
    CHECK(count_vars_in_storage(out, 7u) == 3);
    CHECK(check_valid(out));
}

TEST_CASE("barriers are kept when Workgroup-scoped or when a subgroup op is reachable after them") {
    {   // Workgroup barrier is never dropped even when no subgroup op follows, while the Subgroup barrier is dropped.
        BuilderOpts o{};
        o.add_subgroup_barrier = true;
        o.add_workgroup_barrier = true;
        o.subgroup_op_before_loop = true;
        o.subgroup_op_after_barrier = false;
        const Words orig = build_shader(o);
        REQUIRE(check_valid(orig));

        Words out;
        spirv_lds_scalar::Report rep{};
        REQUIRE(spirv_lds_scalar::scalarize(orig.data(), orig.size(), out, &rep));
        CHECK(rep.slots == 3u);
        CHECK(rep.barriers_removed == 1u);
        CHECK(count_op(out, 224u) == 1);   // Workgroup barrier kept, Subgroup barrier removed
        CHECK(check_valid(out));
    }
    {   // Subgroup barrier before a post-loop subgroup op is kept alongside any Workgroup barrier.
        BuilderOpts o{};
        o.add_workgroup_barrier = true;
        o.subgroup_op_before_loop = false;
        o.subgroup_op_after_barrier = true;
        const Words orig = build_shader(o);
        REQUIRE(check_valid(orig));

        Words out;
        spirv_lds_scalar::Report rep{};
        REQUIRE(spirv_lds_scalar::scalarize(orig.data(), orig.size(), out, &rep));
        CHECK(rep.slots == 3u);
        CHECK(rep.barriers_removed == 0u);
        CHECK(count_op(out, 224u) == 2);   // both barriers preserved
        CHECK(check_valid(out));
    }
    {   // Subgroup op earlier in the SAME loop as the subgroup barrier is reachable via loop back-edge -> barrier kept.
        BuilderOpts o{};
        o.subgroup_op_before_loop = false;
        o.subgroup_op_in_loop_before_barrier = true;
        const Words orig = build_shader(o);
        REQUIRE(check_valid(orig));

        Words out;
        spirv_lds_scalar::Report rep{};
        REQUIRE(spirv_lds_scalar::scalarize(orig.data(), orig.size(), out, &rep));
        CHECK(rep.barriers_removed == 0u);
        CHECK(count_op(out, 224u) == 1);
        CHECK(check_valid(out));
    }
}

TEST_CASE("transitive unreachable callers of a dead Workgroup helper are also dropped cleanly") {
    BuilderOpts o{};
    o.add_dead_helper = true;
    o.add_dead_caller = true;
    const Words orig = build_shader(o);
    REQUIRE(check_valid(orig));

    Words out;
    spirv_lds_scalar::Report rep{};
    REQUIRE(spirv_lds_scalar::scalarize(orig.data(), orig.size(), out, &rep));
    CHECK(rep.dead_helpers == 2u);
    CHECK(count_op(out, 54u) == 1);   // only entry_fn remains
    CHECK(check_valid(out));
}

TEST_CASE("unsafe or non-private patterns are strictly rejected without mutating out") {
    auto must_reject = [](const BuilderOpts& o, const char* why) {
        CAPTURE(why);
        const Words orig = build_shader(o);
        Words out = {0xDEADBEEFu};
        spirv_lds_scalar::Report rep{99u, 99u, 99u};
        CHECK(!spirv_lds_scalar::scalarize(orig.data(), orig.size(), out, &rep));
        CHECK(out.size() == 1u);
        CHECK(out[0] == 0xDEADBEEFu);
    };

    {   // Missing Y axis on 8x8x8 workgroup: invocations (x, y1, z) and (x, y2, z) share slots!
        BuilderOpts o{};
        o.omit_y = true;
        must_reject(o, "non-injective: missing LocalInvocationId.y");
    }
    {   // Overlapping affine strides on 8x8x8: y << 2 (*4) collides with x in [0..7]!
        BuilderOpts o{};
        o.y_shift = 2;
        must_reject(o, "non-injective: colliding y stride");
    }
    {   // Uniform/constant thread ID shared by all invocations!
        BuilderOpts o{};
        o.use_const_tid = true;
        must_reject(o, "non-injective: constant/uniform base");
    }
    {   // Array length too small for workgroup_size * n_slots (4607 < 512 * 9)
        BuilderOpts o{};
        o.arr_len = 4607;
        must_reject(o, "out-of-bounds array length");
    }
    {   // Slot byte offset exceeds stride (slot 9 >= 36/4)
        BuilderOpts o{};
        o.slot_c = 36;
        must_reject(o, "slot index >= n_slots");
    }
    {   // Live helper function accesses wg_var
        BuilderOpts o{};
        o.add_dead_helper = false;
        o.call_helper_live = true;
        must_reject(o, "live helper touches wg_var");
    }
    {   // OpAtomicIAdd on wg_var access chain
        BuilderOpts o{};
        o.atomic_on_ac = true;
        must_reject(o, "atomic op on access chain");
    }
    {   // OpPhi merges two distinct bases (root vs constant 0)
        BuilderOpts o{};
        o.conflicting_phi = true;
        must_reject(o, "conflicting OpPhi incoming edge");
    }
    {   // Two Workgroup variables
        BuilderOpts o{};
        o.second_wg_var = true;
        must_reject(o, "multiple Workgroup variables");
    }
    {   // Non-compute stage
        BuilderOpts o{};
        o.vertex_stage = true;
        must_reject(o, "non-compute execution model");
    }
    {   // Multiple entry points
        BuilderOpts o{};
        o.second_entry_point = true;
        must_reject(o, "multiple OpEntryPoint instructions");
    }
    {   // Volatile OpLoad on access chain
        BuilderOpts o{};
        o.volatile_load = true;
        must_reject(o, "Volatile OpLoad");
    }
    {   // Non-4 ArrayStride on Workgroup array
        BuilderOpts o{};
        o.bad_array_stride = true;
        must_reject(o, "ArrayStride != 4");
    }
    {   // Runtime/specialization LocalSizeId
        BuilderOpts o{};
        o.use_local_size_id = true;
        must_reject(o, "OpExecutionModeId LocalSizeId");
    }
    {   // Truncated / malformed words and oversized modules (> kMaxWords)
        Words bad = {0x07230203u, 0x00010600u, 0u, 10u, 0u, (99u << 16) | 17u};
        Words out;
        CHECK(!spirv_lds_scalar::scalarize(bad.data(), bad.size(), out));
        CHECK(!spirv_lds_scalar::scalarize(nullptr, 0, out));

        Words huge = build_shader(BuilderOpts{});
        huge.reserve(spirv_lds_scalar::kMaxWords + 16u);
        // Append OpNop (1 word each) inside the entry function's last block? Place before final OpReturn/OpFunctionEnd.
        const Words tail(huge.end() - 2, huge.end());
        huge.resize(huge.size() - 2u);
        while (huge.size() + tail.size() <= spirv_lds_scalar::kMaxWords) huge.push_back((1u << 16) | 0u);
        cat(huge, tail);
        REQUIRE(huge.size() > spirv_lds_scalar::kMaxWords);
        CHECK(!spirv_lds_scalar::scalarize(huge.data(), huge.size(), out));
    }
}

TEST_CASE("renderer wiring and longshot_module_ids.bin stamp separation") {
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    const std::string programs = read_repo_file("gpu/vk/vk_programs.cpp");
    const std::string switches = read_repo_file("gpu/vk/switches.def");

    CHECK(src_has(switches, "SW(RX_VK_SPIRV_LDS_SCALAR, hw, bool,"));
    const std::string on_fn = src_block(draw, "bool spirv_lds_scalar_on() {");
    CHECK(src_has(on_fn, "RX_VK_SPIRV_LDS_SCALAR"));
    CHECK(src_has(on_fn, "env_value_off("));
    CHECK(src_has(on_fn, "dev.policy.spirv_load_passes"));

    const std::string ext_fn = src_block(draw, "VkResult extern_guarded_shader_module(");
    CHECK(src_has(ext_fn, "spirv_lds_scalar_on()"));
    CHECK(src_has(ext_fn, "spirv_lds_scalar::scalarize("));

    const std::string tag_fn = src_block(draw, "uint64_t spirv_module_ids_tag() {");
    CHECK(src_has(tag_fn, "spirv_lds_scalar_on()"));
    CHECK(src_has(tag_fn, "spirv_lds_scalar::kModuleIdsTag"));
    CHECK(src_has(tag_fn, "spirv_page_coalesce::kModuleIdsTag"));
    CHECK(src_has(tag_fn, "spirv_fma_relax::kModuleIdsTag"));

    const std::string ids_fn = src_block(programs, "bool ids_ready() {");
    CHECK(src_has(ids_fn, "pipeline_cache_stamp()"));
    CHECK(src_has(ids_fn, "pipeline_cache_stamp_ok"));
}
