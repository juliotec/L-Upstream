// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) Unit tests for load-time GPU SPIR-V optimization passes:
//   spirv_fog_raymarch.h, spirv_fog_temporal.h, spirv_froxel_gi_opt.h,
//   spirv_misc_gpu_opt.h, spirv_shadow_pcf_opt.h.
#include "check.h"
#include "source_text.h"
#include "spirv_operands.h"

#include <algorithm>
#include <array>
#include <bit>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <functional>
#include <initializer_list>
#include <map>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "gpu/vk/game_shaders.h"
#include "cut/spirv_pass_common_pass.inc"
#include "cut/spirv_fog_raymarch_pass.inc"
#include "cut/spirv_fog_temporal_pass.inc"
#include "cut/spirv_froxel_gi_opt_pass.inc"
#include "cut/spirv_misc_gpu_opt_pass.inc"
#include "cut/spirv_shadow_pcf_opt_pass.inc"

namespace {

using Words = std::vector<uint32_t>;

void emit(Words& out, uint16_t op, std::initializer_list<uint32_t> args) {
    out.push_back(((uint32_t)(1u + args.size()) << 16) | op);
    for (uint32_t a : args) out.push_back(a);
}

void emit_str(Words& out, uint16_t op, std::initializer_list<uint32_t> prefix, const char* s,
              const Words& suffix = {}) {
    const size_t len = std::strlen(s) + 1u;
    const size_t sw = (len + 3u) / 4u;
    out.push_back(((uint32_t)(1u + prefix.size() + sw + suffix.size()) << 16) | op);
    for (uint32_t a : prefix) out.push_back(a);
    for (size_t i = 0; i < sw; i++) {
        uint32_t w = 0;
        for (size_t b = 0; b < 4u && i * 4u + b < len; b++) w |= (uint32_t)(uint8_t)s[i * 4u + b] << (b * 8u);
        out.push_back(w);
    }
    for (uint32_t a : suffix) out.push_back(a);
}

Words finish_module(const Words& body, uint32_t bound, uint32_t version = 0x00010500u) {
    Words spv = {0x07230203u, version, 0u, bound, 0u};
    spv.insert(spv.end(), body.begin(), body.end());
    return spv;
}

uint32_t fbits(float f) { return std::bit_cast<uint32_t>(f); }

void validate_spirv(const Words& spv) {
#ifdef CHECK_SPIRV_VAL
    TempDir dir;
    const std::string p = dir / "m.spv";
    write_file(p, spv.data(), spv.size() * 4u);
    CHECK(spirv_valid(p));
#else
    (void)spv;
#endif
}

struct SpvInsn {
    uint16_t op = 0;
    uint32_t off = 0;
    uint32_t wc = 0;
    Words args;
};

std::vector<SpvInsn> parse_spv(const Words& spv) {
    std::vector<SpvInsn> out;
    if (spv.size() < 5u || spv[0] != 0x07230203u) return out;
    for (size_t i = 5u; i < spv.size();) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (wc == 0u || i + wc > spv.size()) break;
        out.push_back({op, (uint32_t)i, wc, Words(spv.begin() + (ptrdiff_t)(i + 1u), spv.begin() + (ptrdiff_t)(i + wc))});
        i += wc;
    }
    return out;
}

size_t count_op(const Words& spv, uint16_t want_op) {
    size_t n = 0;
    for (const auto& in : parse_spv(spv)) {
        if (in.op == want_op) n++;
    }
    return n;
}

Words entry_iface(const Words& spv) {
    for (const auto& in : parse_spv(spv)) {
        if (in.op != 15u || in.args.size() < 3u) continue;
        size_t j = 2u;
        while (j < in.args.size()) {
            const uint32_t w = in.args[j++];
            if (!(w & 0xFFu) || !(w & 0xFF00u) || !(w & 0xFF0000u) || !(w & 0xFF000000u)) break;
        }
        return Words(in.args.begin() + (ptrdiff_t)j, in.args.end());
    }
    return {};
}

Words builtin_vars_of(const Words& spv, uint32_t want_bi) {
    Words out;
    for (const auto& in : parse_spv(spv)) {
        if (in.op == 71u && in.args.size() >= 3u && in.args[1] == 11u && in.args[2] == want_bi) {
            out.push_back(in.args[0]);
        }
    }
    return out;
}

uint32_t var_storage_class(const Words& spv, uint32_t var_id) {
    for (const auto& in : parse_spv(spv)) {
        if (in.op == 59u && in.args.size() >= 3u && in.args[1] == var_id) return in.args[2];
    }
    return UINT32_MAX;
}

// Structural SSA verifier (runs even without CHECK_SPIRV_VAL so every mutant fails spirv_gpu_passes too):
// checks unique ID definitions, valid walk_ids grammar on every instruction, and zero dangling operand/decor IDs.
bool all_operand_ids_defined(const Words& spv) {
    if (spv.size() < 5u || spv[0] != 0x07230203u) return false;
    const uint32_t bound = spv[3];
    const auto insns = parse_spv(spv);
    std::vector<int32_t> def_idx(bound, -1);
    std::vector<spirv_pass_common::Insn> raw;
    raw.reserve(insns.size());
    for (size_t i = 0; i < insns.size(); i++) {
        raw.push_back({insns[i].op, (uint16_t)insns[i].wc, insns[i].off});
        const uint32_t rid = spirv_pass_common::result_id_of(spv.data() + insns[i].off, insns[i].wc);
        if (rid != 0u) {
            if (rid >= bound || def_idx[rid] >= 0) return false;
            def_idx[rid] = (int32_t)i;
        }
    }
    for (size_t i = 0; i < insns.size(); i++) {
        const auto& in = insns[i];
        const uint32_t sw = spirv_pass_common::switch_literal_words(raw, def_idx, spv.data(), bound, raw[i]);
        bool ok = true;
        if (!spirv_pass_common::walk_ids(
                spv.data() + in.off, in.wc, sw, [&](uint32_t, uint32_t id, bool is_def) {
                    if (!is_def && (id == 0u || id >= bound || def_idx[id] < 0)) ok = false;
                })) {
            return false;
        }
        if (!ok) return false;
    }
    return true;
}

// Verifies every OpPhi in every function has exact CFG predecessor labels and matching SSA operand types.
bool all_phis_type_and_pred_valid(const Words& spv) {
    if (spv.size() < 5u || spv[0] != 0x07230203u) return false;
    const uint32_t bound = spv[3];
    const auto insns = parse_spv(spv);
    std::vector<uint32_t> ty_of(bound, 0u);
    for (const auto& in : insns) {
        const char* f = spirv_operands::of(in.op);
        if (f && f[0] == 'T' && f[1] == 'R' && in.args.size() >= 2u && in.args[1] < bound) {
            ty_of[in.args[1]] = in.args[0];
        }
    }
    size_t i = 0;
    while (i < insns.size()) {
        if (insns[i].op != 54u) { i++; continue; }
        size_t fn_end = i + 1u;
        while (fn_end < insns.size() && insns[fn_end].op != 56u) fn_end++;
        std::unordered_map<uint32_t, std::unordered_set<uint32_t>> preds;
        uint32_t cur_lbl = 0;
        for (size_t k = i + 1u; k < fn_end; k++) {
            const auto& in = insns[k];
            if (in.op == 248u && !in.args.empty()) cur_lbl = in.args[0];
            else if (in.op == 249u && !in.args.empty()) preds[in.args[0]].insert(cur_lbl);
            else if (in.op == 250u && in.args.size() >= 3u) {
                preds[in.args[1]].insert(cur_lbl);
                preds[in.args[2]].insert(cur_lbl);
            } else if (in.op == 251u && in.args.size() >= 2u) {
                preds[in.args[1]].insert(cur_lbl);
                for (size_t p = 3u; p < in.args.size(); p += 2u) preds[in.args[p]].insert(cur_lbl);
            }
        }
        cur_lbl = 0;
        for (size_t k = i + 1u; k < fn_end; k++) {
            const auto& in = insns[k];
            if (in.op == 248u && !in.args.empty()) { cur_lbl = in.args[0]; continue; }
            if (in.op != 245u) continue;
            if (in.args.size() < 4u || (in.args.size() % 2u) != 0u) return false;
            const uint32_t phi_ty = in.args[0];
            const auto& want_preds = preds[cur_lbl];
            std::unordered_set<uint32_t> seen_preds;
            for (size_t p = 2u; p + 1u < in.args.size(); p += 2u) {
                const uint32_t val = in.args[p];
                const uint32_t plbl = in.args[p + 1u];
                if (val == 0u || val >= bound || ty_of[val] != phi_ty) return false;
                if (!want_preds.count(plbl)) return false;
                seen_preds.insert(plbl);
            }
            if (seen_preds.size() != want_preds.size()) return false;
        }
        i = fn_end + 1u;
    }
    return true;
}

void verify_valid_module(const Words& spv) {
    CHECK(all_operand_ids_defined(spv));
    CHECK(all_phis_type_and_pred_valid(spv));
    validate_spirv(spv);
}

// Minimal valid compute or fragment shader that should NOT match any specialized pass.
Words build_trivial_shader(uint32_t exec_model, uint32_t wg_x = 8u, uint32_t wg_y = 8u, uint32_t wg_z = 1u) {
    Words b;
    constexpr uint32_t kVoid = 1, kFn = 2, kEntry = 3, kLbl = 4;
    emit(b, 17u, {1u});
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {exec_model, kEntry}, "main");
    if (exec_model == 5u) emit(b, 16u, {kEntry, 17u, wg_x, wg_y, wg_z});
    else if (exec_model == 4u) emit(b, 16u, {kEntry, 7u});
    emit(b, 19u, {kVoid});
    emit(b, 33u, {kFn, kVoid});
    emit(b, 54u, {kVoid, kEntry, 0u, kFn});
    emit(b, 248u, {kLbl});
    emit(b, 253u, {});
    emit(b, 56u, {});
    return finish_module(b, 16u);
}

// ============================================================================
// 1. Target 2A (spirv_misc_gpu_opt.h): 16x16x1 Cubemap -> SH LDS Reduction
// ============================================================================
struct ShLdsSpec {
    uint32_t version = 0x00010500u;
    uint32_t wg_x = 16u, wg_y = 16u, wg_z = 1u;
    bool include_cube_tex = true;
    bool include_group_nonuniform_cap = true;
    bool include_subg_id_var = false;
    bool early_return_before_elect = false;
    uint32_t early_exit_op = 253u;   // (what that early exit is: OpReturn, or 255 OpUnreachable, 252 OpKill's place)
    bool late_return_branch_before_elect = false;
    bool existing_workgroup_var = false;
};

Words build_sh_lds_module(const ShLdsSpec& s) {
    Words b;
    constexpr uint32_t kVoid = 1, kBool = 2, kU32 = 3, kF32 = 4, kU32x3 = 5, kF32x4 = 6;
    constexpr uint32_t kFnVoid = 7;
    constexpr uint32_t kRtArrU32 = 8, kSsboStruct = 9, kPtrSsboStruct = 10, kPtrSsboU32 = 11;
    constexpr uint32_t kPtrInU32x3 = 12, kPtrInU32 = 13;
    constexpr uint32_t kImgCube = 14, kSampledCube = 15, kPtrUniformCube = 16;
    constexpr uint32_t kFnCas = 17;
    constexpr uint32_t kVarSsbo = 20, kVarLid = 21, kVarSgLid = 22, kVarCube = 23, kVarWg = 24;
    constexpr uint32_t kPtrWgU32 = 25, kVarSgId = 26;
    constexpr uint32_t kC0U = 30, kC1U = 31, kC2U = 32, kC3U = 33, kCF0 = 34, kC1Scope = 35;
    constexpr uint32_t kCasFn = 40, kCasPIdx = 41, kCasPVal = 42, kCasPSsbo = 43, kCasLbl = 44;
    constexpr uint32_t kCasPtr = 45, kCasCur = 46, kCasCurF = 47, kCasSumF = 48, kCasSumU = 49, kCasOld = 50;
    constexpr uint32_t kEntry = 60, kLblEntry = 61, kLblEarlyRet = 62, kLblElect = 63, kLblSkip = 64, kLblAtomic = 65;
    constexpr uint32_t kCondEarly = 66, kLblLateRet = 67, kLdSgId = 68;
    constexpr uint32_t kLdSgLid = 70, kCondNotElect = 71;
    constexpr uint32_t kUVal0 = 72, kUVal1 = 73, kUVal2 = 74, kUVal3 = 75;
    constexpr uint32_t kFVal0 = 80, kFVal1 = 81, kFVal2 = 82, kFVal3 = 83;
    constexpr uint32_t kNan0 = 84, kNan1 = 85, kNan2 = 86, kNan3 = 87;
    constexpr uint32_t kSel0 = 88, kSel1 = 89, kSel2 = 90, kSel3 = 91;
    constexpr uint32_t kCall0 = 92, kCall1 = 93, kCall2 = 94, kCall3 = 95, kGlsl = 96;
    constexpr uint32_t kBound = 110;

    emit(b, 17u, {1u});                                       // Shader
    emit(b, 17u, {4441u});                                    // VariablePointersStorageBuffer (OpFunctionCall takes StorageBuffer ptr)
    emit(b, 17u, {s.include_group_nonuniform_cap ? 61u : 64u});   // GroupNonUniform vs Ballot-only
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});

    Words iface = {kVarLid, kVarSgLid};
    if (s.include_subg_id_var) iface.push_back(kVarSgId);
    if (s.version >= 0x00010400u) {
        iface.push_back(kVarSsbo);
        if (s.include_cube_tex) iface.push_back(kVarCube);
        if (s.existing_workgroup_var) iface.push_back(kVarWg);
    }
    emit_str(b, 15u, {5u, kEntry}, "main", iface);
    emit(b, 16u, {kEntry, 17u, s.wg_x, s.wg_y, s.wg_z});

    emit(b, 71u, {kRtArrU32, 6u, 4u});
    emit(b, 71u, {kSsboStruct, 2u});
    emit(b, 72u, {kSsboStruct, 0u, 35u, 0u});
    emit(b, 71u, {kVarSsbo, 34u, 0u});
    emit(b, 71u, {kVarSsbo, 33u, 0u});
    emit(b, 71u, {kVarLid, 11u, 27u});
    emit(b, 71u, {kVarSgLid, 11u, 41u});
    if (s.include_subg_id_var) emit(b, 71u, {kVarSgId, 11u, 40u});   // BuiltIn SubgroupId
    if (s.include_cube_tex) {
        emit(b, 71u, {kVarCube, 34u, 0u});
        emit(b, 71u, {kVarCube, 33u, 1u});
    }

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x3, kU32, 3u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 29u, {kRtArrU32, kU32});
    emit(b, 30u, {kSsboStruct, kRtArrU32});
    emit(b, 32u, {kPtrSsboStruct, 12u, kSsboStruct});
    emit(b, 32u, {kPtrSsboU32, 12u, kU32});
    emit(b, 32u, {kPtrInU32x3, 1u, kU32x3});
    emit(b, 32u, {kPtrInU32, 1u, kU32});
    if (s.include_cube_tex) {
        emit(b, 25u, {kImgCube, kF32, 3u, 0u, 0u, 0u, 1u, 0u});
        emit(b, 27u, {kSampledCube, kImgCube});
        emit(b, 32u, {kPtrUniformCube, 0u, kSampledCube});
    }
    emit(b, 33u, {kFnCas, kF32, kU32, kF32, kPtrSsboStruct});
    if (s.existing_workgroup_var) emit(b, 32u, {kPtrWgU32, 4u, kU32});

    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC1U, 1u});
    emit(b, 43u, {kU32, kC2U, 2u});
    emit(b, 43u, {kU32, kC3U, 3u});
    emit(b, 43u, {kF32, kCF0, 0u});
    emit(b, 43u, {kU32, kC1Scope, 1u});

    emit(b, 59u, {kPtrSsboStruct, kVarSsbo, 12u});
    emit(b, 59u, {kPtrInU32x3, kVarLid, 1u});
    emit(b, 59u, {kPtrInU32, kVarSgLid, 1u});
    if (s.include_subg_id_var) emit(b, 59u, {kPtrInU32, kVarSgId, 1u});
    if (s.include_cube_tex) emit(b, 59u, {kPtrUniformCube, kVarCube, 0u});
    if (s.existing_workgroup_var) emit(b, 59u, {kPtrWgU32, kVarWg, 4u});

    // Helper: CAS float-add on ssbo
    emit(b, 54u, {kF32, kCasFn, 0u, kFnCas});
    emit(b, 55u, {kU32, kCasPIdx});
    emit(b, 55u, {kF32, kCasPVal});
    emit(b, 55u, {kPtrSsboStruct, kCasPSsbo});
    emit(b, 248u, {kCasLbl});
    emit(b, 65u, {kPtrSsboU32, kCasPtr, kCasPSsbo, kC0U, kCasPIdx});
    emit(b, 61u, {kU32, kCasCur, kCasPtr});
    emit(b, 124u, {kF32, kCasCurF, kCasCur});
    emit(b, 129u, {kF32, kCasSumF, kCasCurF, kCasPVal});
    emit(b, 124u, {kU32, kCasSumU, kCasSumF});
    emit(b, 230u, {kU32, kCasOld, kCasPtr, kC1Scope, kC0U, kC0U, kCasSumU, kCasCur});
    emit(b, 254u, {kCasSumF});
    emit(b, 56u, {});

    // Entry function
    emit(b, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(b, 248u, {kLblEntry});
    if (s.include_subg_id_var) {
        emit(b, 61u, {kU32, kLdSgId, kVarSgId});
        emit(b, 128u, {kU32, kUVal0, kLdSgId, kC1U});
    } else {
        emit(b, 128u, {kU32, kUVal0, kC0U, kC1U});
    }
    emit(b, 128u, {kU32, kUVal1, kC1U, kC1U});
    emit(b, 128u, {kU32, kUVal2, kC2U, kC1U});
    emit(b, 128u, {kU32, kUVal3, kC3U, kC1U});
    if (s.early_return_before_elect) {
        emit(b, 61u, {kU32, kLdSgLid, kVarSgLid});
        emit(b, 171u, {kBool, kCondEarly, kLdSgLid, kC0U});
        emit(b, 247u, {kLblElect, 0u});
        emit(b, 250u, {kCondEarly, kLblEarlyRet, kLblElect});
        emit(b, 248u, {kLblEarlyRet});
        emit(b, s.early_exit_op, {});
        emit(b, 248u, {kLblElect});
        emit(b, 171u, {kBool, kCondNotElect, kLdSgLid, kC0U});
    } else if (s.late_return_branch_before_elect) {
        // Out-of-order late OpReturn block placed AFTER blk_atomic (valid SPIR-V, would deadlock barrier!)
        emit(b, 61u, {kU32, kLdSgLid, kVarSgLid});
        emit(b, 171u, {kBool, kCondEarly, kLdSgLid, kC0U});
        emit(b, 247u, {kLblElect, 0u});
        emit(b, 250u, {kCondEarly, kLblLateRet, kLblElect});
        emit(b, 248u, {kLblElect});
        emit(b, 171u, {kBool, kCondNotElect, kLdSgLid, kC0U});
    } else {
        emit(b, 249u, {kLblElect});
        emit(b, 248u, {kLblElect});
        emit(b, 61u, {kU32, kLdSgLid, kVarSgLid});
        emit(b, 171u, {kBool, kCondNotElect, kLdSgLid, kC0U});
    }
    emit(b, 247u, {kLblAtomic, 0u});
    emit(b, 250u, {kCondNotElect, kLblSkip, kLblAtomic});
    emit(b, 248u, {kLblSkip});
    emit(b, 253u, {});
    emit(b, 248u, {kLblAtomic});
    emit(b, 124u, {kF32, kFVal0, kUVal0});
    emit(b, 156u, {kBool, kNan0, kFVal0});
    emit(b, 169u, {kF32, kSel0, kNan0, kCF0, kFVal0});
    emit(b, 57u, {kF32, kCall0, kCasFn, kC0U, kSel0, kVarSsbo});
    emit(b, 124u, {kF32, kFVal1, kUVal1});
    emit(b, 156u, {kBool, kNan1, kFVal1});
    emit(b, 169u, {kF32, kSel1, kNan1, kCF0, kFVal1});
    emit(b, 57u, {kF32, kCall1, kCasFn, kC1U, kSel1, kVarSsbo});
    emit(b, 124u, {kF32, kFVal2, kUVal2});
    emit(b, 156u, {kBool, kNan2, kFVal2});
    emit(b, 169u, {kF32, kSel2, kNan2, kCF0, kFVal2});
    emit(b, 57u, {kF32, kCall2, kCasFn, kC2U, kSel2, kVarSsbo});
    emit(b, 124u, {kF32, kFVal3, kUVal3});
    emit(b, 156u, {kBool, kNan3, kFVal3});
    emit(b, 169u, {kF32, kSel3, kNan3, kCF0, kFVal3});
    emit(b, 57u, {kF32, kCall3, kCasFn, kC3U, kSel3, kVarSsbo});
    emit(b, 253u, {});
    if (s.late_return_branch_before_elect) {
        emit(b, 248u, {kLblLateRet});
        emit(b, 253u, {});
    }
    emit(b, 56u, {});

    return finish_module(b, kBound, s.version);
}

// ============================================================================
// 2. Target 2B (spirv_misc_gpu_opt.h): Volumetric Fog + Sky Composite FS
// ============================================================================
struct FogCompSpec {
    bool bad_fw2_term = false;      // fw2 does not terminate in OpBranch lbl_merge2 (C5)
    bool w2_slice_escapes = false;  // OpPhi in lbl_merge2 uses an intermediate of w2_slice (C5)
    bool sqrt_in_fw2 = true;        // Exp2(Log2(FAbs(x)) * 0.5) inside fw2.blk_idx (C5)
    bool sqrt_on_exps106 = false;   // exps106[0] & exps106[2] match sqrt_fold pattern (C5)
};

Words build_fog_comp_module(const FogCompSpec& s) {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kF32x3 = id(), kF32x4 = id(), kFnVoid = id();
    const uint32_t kArrF16 = id(), kUboSt = id(), kPtrUniSt = id(), kPtrUniF = id();
    const uint32_t kImg3D = id(), kSamp3D = id(), kPtrUniImg = id();
    const uint32_t kPtrInF4 = id(), kPtrOutF4 = id();
    const uint32_t kVarUbo = id(), kVarTex0 = id(), kVarTex1 = id(), kVarTex2 = id();
    const uint32_t kVarIn = id(), kVarOut = id();

    const uint32_t kC0U = id(), kC1U = id(), kC2U = id(), kC3U = id(), kC16U = id();
    const uint32_t kCAbsMask = id(), kCSignMask = id();
    const uint32_t kCF0 = id(), kCF05 = id(), kCF1 = id();
    const uint32_t kEntry = id();

    Words body;
    const uint32_t kLblHdr1 = id(), kLblFw1 = id(), kLblTail1 = id(), kLblMerge1 = id();
    const uint32_t kLblFw2 = id(), kLblMerge2 = id(), kLbl106 = id(), kLbl107 = id();
    const uint32_t kLblFw2Arm = id(), kLblFw2Sub = id();

    // Helper: emit froxel-Z w calculation in current block, returning {w_id, nmin_id}
    auto emit_froxel_w = [&](uint32_t z_val) -> std::pair<uint32_t, uint32_t> {
        auto ld_cbuf = [&](uint32_t idx_c) {
            const uint32_t ac = id(), v = id();
            emit(body, 65u, {kPtrUniF, ac, kVarUbo, kC0U, idx_c});
            emit(body, 61u, {kF32, v, ac});
            return v;
        };
        const uint32_t v_near = ld_cbuf(kC0U);
        const uint32_t v_far = ld_cbuf(kC1U);
        const uint32_t v_pow = ld_cbuf(kC2U);
        const uint32_t v_scale = ld_cbuf(kC3U);
        const uint32_t nmax = id(), nmin = id(), ratio = id();
        emit(body, 12u, {kF32, nmax, kGlsl, 80u /*NMax*/, z_val, v_near});
        emit(body, 12u, {kF32, nmin, kGlsl, 79u /*NMin*/, nmax, v_far});
        emit(body, 136u, {kF32, ratio, nmin, v_near});
        const uint32_t ru = id(), rau = id(), rabs = id();
        emit(body, 124u, {kU32, ru, ratio});
        emit(body, 199u, {kU32, rau, ru, kCAbsMask});
        emit(body, 124u, {kF32, rabs, rau});
        const uint32_t lg = id(), invp = id(), pm = id(), ex = id(), w = id();
        emit(body, 12u, {kF32, lg, kGlsl, 30u /*Log2*/, rabs});
        emit(body, 136u, {kF32, invp, kCF1, v_pow});
        emit(body, 133u, {kF32, pm, lg, invp});
        emit(body, 12u, {kF32, ex, kGlsl, 29u /*Exp2*/, pm});
        emit(body, 133u, {kF32, w, ex, v_scale});
        return {w, nmin};
    };

    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLblHdr1});
    const uint32_t vin = id(), vx = id(), vy = id(), vz = id(), c1 = id(), c2 = id();
    emit(body, 61u, {kF32x4, vin, kVarIn});
    emit(body, 81u, {kF32, vx, vin, 0u});
    emit(body, 81u, {kF32, vy, vin, 1u});
    emit(body, 81u, {kF32, vz, vin, 2u});
    emit(body, 186u, {kBool, c1, vz, kCF0});
    emit(body, 186u, {kBool, c2, vx, kCF0});
    emit(body, 247u, {kLblMerge1, 0u});
    emit(body, 250u, {c1, kLblFw1, kLblMerge1});

    // fw1 -> tail1 -> merge1
    emit(body, 248u, {kLblFw1});
    const auto [w1, nmin1] = emit_froxel_w(vz);
    (void)nmin1;
    const uint32_t cc1 = id(), t1 = id(), s1 = id(), s1x = id();
    emit(body, 80u, {kF32x3, cc1, vx, vy, w1});
    emit(body, 61u, {kSamp3D, t1, kVarTex0});
    emit(body, 87u, {kF32x4, s1, t1, cc1});
    emit(body, 81u, {kF32, s1x, s1, 0u});
    emit(body, 249u, {kLblTail1});

    emit(body, 248u, {kLblTail1});
    emit(body, 249u, {kLblMerge1});

    // merge1 -> fw2 / merge2
    emit(body, 248u, {kLblMerge1});
    const uint32_t m1_phi = id();
    emit(body, 245u, {kF32, m1_phi, kCF0, kLblHdr1, s1x, kLblTail1});
    emit(body, 247u, {kLblMerge2, 0u});
    emit(body, 250u, {c2, kLblFw2, kLblMerge2});

    // fw2 (%104)
    emit(body, 248u, {kLblFw2});
    const auto [w2, nmin2] = emit_froxel_w(vz);
    const uint32_t cc2 = id(), t2 = id(), s2 = id();
    emit(body, 80u, {kF32x3, cc2, vx, vy, w2});
    emit(body, 61u, {kSamp3D, t2, kVarTex1});
    emit(body, 87u, {kF32x4, s2, t2, cc2});
    const uint32_t s2x = id(), s2y = id(), s2z = id();
    emit(body, 81u, {kF32, s2x, s2, 0u});
    emit(body, 81u, {kF32, s2y, s2, 1u});
    emit(body, 81u, {kF32, s2z, s2, 2u});
    const uint32_t tau0 = id(), tau1 = id(), tau2 = id();
    emit(body, 124u, {kU32, tau0, s2x});
    emit(body, 124u, {kU32, tau1, s2y});
    emit(body, 124u, {kU32, tau2, s2z});

    // 3x Xor -> Bitcast -> Exp2 (2B-(b) in %104)
    uint32_t e104[3]{};
    const uint32_t taus[3] = {tau0, tau1, tau2};
    for (int k = 0; k < 3; k++) {
        const uint32_t x = id(), bc = id(), ex = id();
        emit(body, 198u, {kU32, x, taus[k], kCSignMask});
        emit(body, 124u, {kF32, bc, x});
        emit(body, 12u, {kF32, ex, kGlsl, 29u, bc});
        e104[k] = ex;
    }
    const uint32_t sum104a = id(), sum104b = id();
    emit(body, 129u, {kF32, sum104a, e104[0], e104[1]});
    emit(body, 129u, {kF32, sum104b, sum104a, e104[2]});

    uint32_t fw2_out = sum104b;
    if (s.sqrt_in_fw2) {
        const uint32_t fa = id(), lg = id(), hm = id(), sq = id(), comb = id();
        emit(body, 12u, {kF32, fa, kGlsl, 4u /*FAbs*/, vz});
        emit(body, 12u, {kF32, lg, kGlsl, 30u /*Log2*/, fa});
        emit(body, 133u, {kF32, hm, lg, kCF05});
        emit(body, 12u, {kF32, sq, kGlsl, 29u /*Exp2*/, hm});
        emit(body, 129u, {kF32, comb, sum104b, sq});
        fw2_out = comb;
    }

    uint32_t m2_pred = kLblFw2;
    if (s.bad_fw2_term) {
        emit(body, 247u, {kLblFw2Sub, 0u});
        emit(body, 250u, {c1, kLblFw2Arm, kLblFw2Sub});
        emit(body, 248u, {kLblFw2Arm});
        emit(body, 249u, {kLblFw2Sub});
        emit(body, 248u, {kLblFw2Sub});
        emit(body, 249u, {kLblMerge2});
        m2_pred = kLblFw2Sub;
    } else {
        emit(body, 249u, {kLblMerge2});
    }

    // merge2 (%105)
    emit(body, 248u, {kLblMerge2});
    const uint32_t m2_phi = id();
    emit(body, 245u, {kF32, m2_phi, m1_phi, kLblMerge1, s.w2_slice_escapes ? nmin2 : fw2_out, m2_pred});
    emit(body, 247u, {kLbl107, 0u});
    emit(body, 250u, {c2, kLbl106, kLbl107});

    // %106: 3 post-sample Exp2 (2B-(b) in %106)
    emit(body, 248u, {kLbl106});
    const uint32_t cc3 = id(), t3 = id(), s3 = id();
    emit(body, 80u, {kF32x3, cc3, vx, vy, vz});
    emit(body, 61u, {kSamp3D, t3, kVarTex2});
    emit(body, 87u, {kF32x4, s3, t3, cc3});
    uint32_t a106[3]{}, e106[3]{};
    for (int k = 0; k < 3; k++) {
        a106[k] = id();
        emit(body, 81u, {kF32, a106[k], s3, (uint32_t)k});
    }
    if (s.sqrt_on_exps106) {
        // Make exps106[0] and exps106[2] match Exp2(Log2(FAbs(x)) * 0.5) so is_sqrt_protected MUST protect them!
        for (int k = 0; k < 3; k++) {
            if (k == 0 || k == 2) {
                const uint32_t fa = id(), lg = id(), hm = id();
                emit(body, 12u, {kF32, fa, kGlsl, 4u /*FAbs*/, a106[k]});
                emit(body, 12u, {kF32, lg, kGlsl, 30u /*Log2*/, fa});
                emit(body, 133u, {kF32, hm, lg, kCF05});
                a106[k] = hm;
            }
        }
    }
    for (int k = 0; k < 3; k++) {
        e106[k] = id();
        emit(body, 12u, {kF32, e106[k], kGlsl, 29u, a106[k]});
    }
    const uint32_t sum106a = id(), sum106b = id();
    emit(body, 129u, {kF32, sum106a, e106[0], e106[1]});
    emit(body, 129u, {kF32, sum106b, sum106a, e106[2]});
    emit(body, 249u, {kLbl107});

    // %107: merge + outside-fw2 sqrt_fold + store
    emit(body, 248u, {kLbl107});
    const uint32_t m3_phi = id();
    emit(body, 245u, {kF32, m3_phi, m2_phi, kLblMerge2, sum106b, kLbl106});
    const uint32_t fa_o = id(), lg_o = id(), hm_o = id(), sq_o = id(), out_v = id();
    emit(body, 12u, {kF32, fa_o, kGlsl, 4u /*FAbs*/, m3_phi});
    emit(body, 12u, {kF32, lg_o, kGlsl, 30u /*Log2*/, fa_o});
    emit(body, 133u, {kF32, hm_o, lg_o, kCF05});
    emit(body, 12u, {kF32, sq_o, kGlsl, 29u /*Exp2*/, hm_o});
    emit(body, 80u, {kF32x4, out_v, sq_o, m3_phi, m2_phi, kCF1});
    emit(body, 62u, {kVarOut, out_v});
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {4u, kEntry}, "main", {kVarIn, kVarOut, kVarUbo, kVarTex0, kVarTex1, kVarTex2});
    emit(b, 16u, {kEntry, 7u});

    emit(b, 71u, {kArrF16, 6u, 16u});
    emit(b, 71u, {kUboSt, 2u});
    emit(b, 72u, {kUboSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarUbo, 34u, 0u});
    emit(b, 71u, {kVarUbo, 33u, 0u});
    emit(b, 71u, {kVarTex0, 34u, 0u});
    emit(b, 71u, {kVarTex0, 33u, 1u});
    emit(b, 71u, {kVarTex1, 34u, 0u});
    emit(b, 71u, {kVarTex1, 33u, 2u});
    emit(b, 71u, {kVarTex2, 34u, 0u});
    emit(b, 71u, {kVarTex2, 33u, 3u});
    emit(b, 71u, {kVarIn, 30u, 0u});
    emit(b, 71u, {kVarOut, 30u, 0u});

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kF32x3, kF32, 3u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kU32, kC16U, 16u});
    emit(b, 28u, {kArrF16, kF32, kC16U});
    emit(b, 30u, {kUboSt, kArrF16});
    emit(b, 32u, {kPtrUniSt, 2u, kUboSt});
    emit(b, 32u, {kPtrUniF, 2u, kF32});
    emit(b, 25u, {kImg3D, kF32, 2u /*3D*/, 0u, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp3D, kImg3D});
    emit(b, 32u, {kPtrUniImg, 0u, kSamp3D});
    emit(b, 32u, {kPtrInF4, 1u, kF32x4});
    emit(b, 32u, {kPtrOutF4, 3u, kF32x4});

    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC1U, 1u});
    emit(b, 43u, {kU32, kC2U, 2u});
    emit(b, 43u, {kU32, kC3U, 3u});
    emit(b, 43u, {kU32, kCAbsMask, 0x7FFFFFFFu});
    emit(b, 43u, {kU32, kCSignMask, 0x80000000u});
    emit(b, 43u, {kF32, kCF0, 0x00000000u});
    emit(b, 43u, {kF32, kCF05, 0x3F000000u});
    emit(b, 43u, {kF32, kCF1, 0x3F800000u});

    emit(b, 59u, {kPtrUniSt, kVarUbo, 2u});
    emit(b, 59u, {kPtrUniImg, kVarTex0, 0u});
    emit(b, 59u, {kPtrUniImg, kVarTex1, 0u});
    emit(b, 59u, {kPtrUniImg, kVarTex2, 0u});
    emit(b, 59u, {kPtrInF4, kVarIn, 1u});
    emit(b, 59u, {kPtrOutF4, kVarOut, 3u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id);
}

// ============================================================================
// 3. Target 3A (spirv_misc_gpu_opt.h): SMAA Pass 1 Ballot-Sum + FTZ + Inline + CSE
// ============================================================================
Words build_smaa_pass1_module(uint32_t wg_x = 8u, uint32_t wg_y = 8u, uint32_t wg_z = 1u) {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kU32x2 = id(), kU32x4 = id(), kFnVoid = id(), kFnStore = id();
    const uint32_t kRtArrU = id(), kSsboSt = id(), kPtrSsboSt = id(), kPtrSsboU = id();
    const uint32_t kPtrInU = id(), kImg2D = id(), kSamp2D = id(), kPtrUniTex = id();
    const uint32_t kVarSsbo = id(), kVarSgLid = id(), kVarTex = id();
    const uint32_t kTrue = id();
    uint32_t kCU[32]{};
    for (int i = 0; i < 32; i++) kCU[i] = id();

    const uint32_t kHelperFn = id(), kHelperParam = id(), kHelperLbl = id(), kHelperPtr = id();
    const uint32_t kEntry = id(), kLbl0 = id(), kLblRet = id(), kLblCont = id();

    Words body;
    // Helper with DontInline (bit 1 = 2u)
    emit(body, 54u, {kVoid, kHelperFn, 2u /*DontInline*/, kFnStore});
    emit(body, 55u, {kU32, kHelperParam});
    emit(body, 248u, {kHelperLbl});
    emit(body, 65u, {kPtrSsboU, kHelperPtr, kVarSsbo, kCU[0], kCU[0]});
    emit(body, 62u, {kHelperPtr, kHelperParam});
    emit(body, 253u, {});
    emit(body, 56u, {});

    // Entry function
    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLbl0});
    // Duplicate OpImageQueryLevels + OpImageQuerySizeLod for intra-block CSE (2 redundant queries)
    const uint32_t tld1 = id(), img1 = id(), lvl1 = id(), sz1 = id();
    const uint32_t tld2 = id(), img2 = id(), lvl2 = id(), sz2 = id();
    emit(body, 61u, {kSamp2D, tld1, kVarTex});
    emit(body, 100u, {kImg2D, img1, tld1});
    emit(body, 106u, {kU32, lvl1, img1});
    emit(body, 103u, {kU32x2, sz1, img1, kCU[0]});
    emit(body, 61u, {kSamp2D, tld2, kVarTex});
    emit(body, 100u, {kImg2D, img2, tld2});
    emit(body, 106u, {kU32, lvl2, img2});
    emit(body, 103u, {kU32x2, sz2, img2, kCU[0]});
    const uint32_t sz1x = id(), sz2x = id(), qsum = id(), bits_id = id(), val_id = id();
    emit(body, 81u, {kU32, sz1x, sz1, 0u});
    emit(body, 81u, {kU32, sz2x, sz2, 0u});
    emit(body, 128u, {kU32, qsum, lvl1, lvl2});
    emit(body, 128u, {kU32, bits_id, qsum, sz1x});
    emit(body, 205u, {kU32, val_id, bits_id});   // OpBitCount

    const uint32_t bal = id(), mask = id();
    emit(body, 339u, {kU32x4, bal, kCU[3], kTrue});   // OpGroupNonUniformBallot
    emit(body, 81u, {kU32, mask, bal, 0u});

    uint32_t acc = 0u;
    for (uint32_t lane = 0; lane < 32u; lane++) {
        const uint32_t t_not = id(), t_lid = id(), t_and0 = id(), t_and31 = id(), t_hi = id();
        const uint32_t t_k = id(), t_k2 = id(), t_lo = id(), t_cmp = id(), t_bcast = id();
        const uint32_t t_sel = id(), t_shr = id(), t_bit = id(), t_neg = id(), t_val = id();
        emit(body, 200u, {kU32, t_not, kCU[0]});
        emit(body, 61u, {kU32, t_lid, kVarSgLid});
        emit(body, 199u, {kU32, t_and0, t_lid, kCU[0]});
        emit(body, 199u, {kU32, t_and31, kCU[31], t_not});
        emit(body, 197u, {kU32, t_hi, t_and0, t_and31});
        emit(body, 199u, {kU32, t_k, kCU[lane], kCU[31]});
        emit(body, 199u, {kU32, t_k2, t_k, t_not});
        emit(body, 197u, {kU32, t_lo, t_k2, t_and0});
        emit(body, 179u, {kBool, t_cmp, t_lo, t_hi});
        emit(body, 337u, {kU32, t_bcast, kCU[3], val_id, kCU[lane]});
        emit(body, 169u, {kU32, t_sel, t_cmp, t_bcast, val_id});
        emit(body, 194u, {kU32, t_shr, mask, kCU[lane]});
        emit(body, 199u, {kU32, t_bit, t_shr, kCU[1]});
        emit(body, 126u, {kU32, t_neg, t_bit});
        emit(body, 199u, {kU32, t_val, t_sel, t_neg});
        if (lane == 0u) {
            acc = t_val;
        } else {
            const uint32_t nacc = id();
            emit(body, 128u, {kU32, nacc, acc, t_val});
            acc = nacc;
        }
    }
    const uint32_t nz_sum = id(), is_zero = id();
    emit(body, 171u, {kBool, nz_sum, acc, kCU[0]});
    emit(body, 168u, {kBool, is_zero, nz_sum});
    emit(body, 247u, {kLblCont, 0u});
    emit(body, 250u, {is_zero, kLblRet, kLblCont});

    emit(body, 248u, {kLblRet});
    emit(body, 253u, {});

    emit(body, 248u, {kLblCont});
    const uint32_t out_u = id(), call_r = id();
    emit(body, 128u, {kU32, out_u, acc, sz2x});
    emit(body, 57u, {kVoid, call_r, kHelperFn, out_u});
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});      // Shader
    emit(b, 17u, {50u});     // ImageQuery
    emit(b, 17u, {61u});     // GroupNonUniform
    emit(b, 17u, {64u});     // GroupNonUniformBallot
    emit(b, 17u, {4464u});   // DenormPreserve
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {5u, kEntry}, "main", {kVarSgLid, kVarSsbo, kVarTex});
    emit(b, 16u, {kEntry, 17u, wg_x, wg_y, wg_z});
    emit(b, 16u, {kEntry, 4459u /*DenormPreserve*/, 32u});

    emit(b, 71u, {kRtArrU, 6u, 4u});
    emit(b, 71u, {kSsboSt, 2u});
    emit(b, 72u, {kSsboSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarSsbo, 34u, 0u});
    emit(b, 71u, {kVarSsbo, 33u, 0u});
    emit(b, 71u, {kVarTex, 34u, 0u});
    emit(b, 71u, {kVarTex, 33u, 1u});
    emit(b, 71u, {kVarSgLid, 11u, 41u});

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x2, kU32, 2u});
    emit(b, 23u, {kU32x4, kU32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 33u, {kFnStore, kVoid, kU32});
    emit(b, 29u, {kRtArrU, kU32});
    emit(b, 30u, {kSsboSt, kRtArrU});
    emit(b, 32u, {kPtrSsboSt, 12u, kSsboSt});
    emit(b, 32u, {kPtrSsboU, 12u, kU32});
    emit(b, 32u, {kPtrInU, 1u, kU32});
    emit(b, 25u, {kImg2D, kF32, 1u /*2D*/, 0u, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp2D, kImg2D});
    emit(b, 32u, {kPtrUniTex, 0u, kSamp2D});

    emit(b, 41u, {kBool, kTrue});
    for (uint32_t i = 0; i < 32u; i++) emit(b, 43u, {kU32, kCU[i], i});

    emit(b, 59u, {kPtrSsboSt, kVarSsbo, 12u});
    emit(b, 59u, {kPtrInU, kVarSgLid, 1u});
    emit(b, 59u, {kPtrUniTex, kVarTex, 0u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id);
}

// ============================================================================
// 4. Target 3B (spirv_misc_gpu_opt.h): 8x8x1 Fluid PDE Ripple Guard + CSE
// ============================================================================
Words build_fluid_pde_module() {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kU32x2 = id(), kF32x4 = id(), kFnVoid = id();
    const uint32_t kArrU8 = id(), kUboSt = id(), kPtrUniSt = id(), kPtrUniU = id();
    const uint32_t kRtArrF = id(), kSsboSt = id(), kPtrSsboSt = id(), kPtrSsboF = id();
    const uint32_t kImg2D = id(), kSamp2D = id(), kPtrUniTex = id();
    const uint32_t kVarUbo = id(), kVarSsbo = id(), kVarTex = id();
    const uint32_t kC0U = id(), kC1U = id(), kC8U = id(), kCF05 = id(), kCF025 = id();
    const uint32_t kEntry = id(), kLbl0 = id();

    Words body;
    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLbl0});

    // Duplicate ImageQueryLevels & ImageQuerySizeLod for CSE (2 redundant queries)
    const uint32_t t1 = id(), im1 = id(), lv1 = id(), sz1 = id();
    const uint32_t t2 = id(), im2 = id(), lv2 = id(), sz2 = id();
    emit(body, 61u, {kSamp2D, t1, kVarTex});
    emit(body, 100u, {kImg2D, im1, t1});
    emit(body, 106u, {kU32, lv1, im1});
    emit(body, 103u, {kU32x2, sz1, im1, kC0U});
    emit(body, 61u, {kSamp2D, t2, kVarTex});
    emit(body, 100u, {kImg2D, im2, t2});
    emit(body, 106u, {kU32, lv2, im2});
    emit(body, 103u, {kU32x2, sz2, im2, kC0U});
    const uint32_t sz1x = id(), sz2x = id(), base_y = id(), base_x = id();
    emit(body, 81u, {kU32, sz1x, sz1, 0u});
    emit(body, 81u, {kU32, sz2x, sz2, 0u});
    const uint32_t q1 = id(), q2 = id();
    emit(body, 128u, {kU32, q1, lv1, sz1x});
    emit(body, 128u, {kU32, q2, lv2, sz2x});
    emit(body, 112u, {kF32, base_y, q1});
    emit(body, 112u, {kF32, base_x, q2});

    // flag_u32, f_flag, m = f_flag * 0.5
    const uint32_t ac_fl = id(), flag_u = id(), f_flag = id(), m_val = id();
    emit(body, 65u, {kPtrUniU, ac_fl, kVarUbo, kC0U, kC0U});
    emit(body, 61u, {kU32, flag_u, ac_fl});
    emit(body, 112u, {kF32, f_flag, flag_u});
    emit(body, 133u, {kF32, m_val, f_flag, kCF05});

    // Angle from integer ubo load -> Sin & Cos
    const uint32_t ac_ang = id(), ang_u = id(), ang_f = id(), ang = id(), s_ang = id(), c_ang = id();
    emit(body, 65u, {kPtrUniU, ac_ang, kVarUbo, kC0U, kC1U});
    emit(body, 61u, {kU32, ang_u, ac_ang});
    emit(body, 112u, {kF32, ang_f, ang_u});
    emit(body, 133u, {kF32, ang, ang_f, kCF025});
    emit(body, 12u, {kF32, s_ang, kGlsl, 13u /*Sin*/, ang});
    emit(body, 12u, {kF32, c_ang, kGlsl, 14u /*Cos*/, ang});

    // Ripple texture fetch + 4 Sins -> sum0, sum1 -> p0, p1 -> y1/y2 & x1/x2
    const uint32_t ft_c = id(), t3 = id(), im3 = id(), ft = id();
    emit(body, 80u, {kU32x2, ft_c, kC0U, kC0U});
    emit(body, 61u, {kSamp2D, t3, kVarTex});
    emit(body, 100u, {kImg2D, im3, t3});
    emit(body, 95u, {kF32x4, ft, im3, ft_c, 2u /*Lod*/, kC0U});
    uint32_t sins[4]{};
    for (uint32_t k = 0; k < 4u; k++) {
        const uint32_t ex = id(), sn = id();
        emit(body, 81u, {kF32, ex, ft, k});
        emit(body, 12u, {kF32, sn, kGlsl, 13u /*Sin*/, ex});
        sins[k] = sn;
    }
    const uint32_t sum0 = id(), sum1 = id(), p0 = id(), p1 = id();
    emit(body, 129u, {kF32, sum0, sins[0], sins[1]});
    emit(body, 129u, {kF32, sum1, sins[2], sins[3]});
    emit(body, 133u, {kF32, p0, m_val, sum0});
    emit(body, 133u, {kF32, p1, m_val, sum1});
    const uint32_t y1 = id(), y2 = id(), x1 = id(), x2 = id();
    emit(body, 12u, {kF32, y1, kGlsl, 50u /*Fma*/, s_ang, p0, base_y});
    emit(body, 12u, {kF32, y2, kGlsl, 50u /*Fma*/, s_ang, p1, y1});
    emit(body, 12u, {kF32, x1, kGlsl, 50u /*Fma*/, c_ang, p0, base_x});
    emit(body, 12u, {kF32, x2, kGlsl, 50u /*Fma*/, c_ang, p1, x1});

    const uint32_t sp0 = id(), sp1 = id();
    emit(body, 65u, {kPtrSsboF, sp0, kVarSsbo, kC0U, kC0U});
    emit(body, 62u, {sp0, y2});
    emit(body, 65u, {kPtrSsboF, sp1, kVarSsbo, kC0U, kC1U});
    emit(body, 62u, {sp1, x2});
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});
    emit(b, 17u, {50u});
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {5u, kEntry}, "main", {kVarUbo, kVarSsbo, kVarTex});
    emit(b, 16u, {kEntry, 17u, 8u, 8u, 1u});

    emit(b, 71u, {kArrU8, 6u, 16u});
    emit(b, 71u, {kUboSt, 2u});
    emit(b, 72u, {kUboSt, 0u, 35u, 0u});
    emit(b, 71u, {kRtArrF, 6u, 4u});
    emit(b, 71u, {kSsboSt, 2u});
    emit(b, 72u, {kSsboSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarUbo, 34u, 0u});
    emit(b, 71u, {kVarUbo, 33u, 0u});
    emit(b, 71u, {kVarSsbo, 34u, 0u});
    emit(b, 71u, {kVarSsbo, 33u, 1u});
    emit(b, 71u, {kVarTex, 34u, 0u});
    emit(b, 71u, {kVarTex, 33u, 2u});

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x2, kU32, 2u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kU32, kC8U, 8u});
    emit(b, 28u, {kArrU8, kU32, kC8U});
    emit(b, 30u, {kUboSt, kArrU8});
    emit(b, 32u, {kPtrUniSt, 2u, kUboSt});
    emit(b, 32u, {kPtrUniU, 2u, kU32});
    emit(b, 29u, {kRtArrF, kF32});
    emit(b, 30u, {kSsboSt, kRtArrF});
    emit(b, 32u, {kPtrSsboSt, 12u, kSsboSt});
    emit(b, 32u, {kPtrSsboF, 12u, kF32});
    emit(b, 25u, {kImg2D, kF32, 1u, 0u, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp2D, kImg2D});
    emit(b, 32u, {kPtrUniTex, 0u, kSamp2D});

    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC1U, 1u});
    emit(b, 43u, {kF32, kCF05, fbits(0.5f)});
    emit(b, 43u, {kF32, kCF025, fbits(0.25f)});

    emit(b, 59u, {kPtrUniSt, kVarUbo, 2u});
    emit(b, 59u, {kPtrSsboSt, kVarSsbo, 12u});
    emit(b, 59u, {kPtrUniTex, kVarTex, 0u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id);
}

// ============================================================================
// 5. Target 3C (spirv_misc_gpu_opt.h): 8x8x1 2D Wind Wake (Loop 2 c5 + Sqrt fold + CSE)
// ============================================================================
Words build_wind_wake_module() {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kU32x2 = id(), kU32x3 = id(), kFnVoid = id();
    const uint32_t kArrF64 = id(), kUboFSt = id(), kPtrUniFSt = id(), kPtrUniF = id();
    const uint32_t kArrU2_32 = id(), kUboU2St = id(), kPtrUniU2St = id(), kPtrUniU2 = id();
    const uint32_t kRtArrU = id(), kSsboSt = id(), kPtrSsboSt = id(), kPtrSsboU = id();
    const uint32_t kPtrInU3 = id(), kImg2D = id(), kSamp2D = id(), kPtrUniTex = id();
    const uint32_t kVarWgId = id(), kVarLid = id(), kVarUboF = id(), kVarUboU2 = id();
    const uint32_t kVarSsbo = id(), kVarTex = id();

    const uint32_t kC0U = id(), kC1U = id(), kC2U = id(), kC3U = id(), kC4U = id();
    const uint32_t kC16U = id(), kC32U = id(), kC44U = id(), kC64U = id(), kCSign = id();
    const uint32_t kCF0 = id(), kCF04 = id(), kCF05 = id(), kCF1 = id(), kCF2 = id();
    const uint32_t kEntry = id();

    Words body;
    const uint32_t kLbl0 = id(), kLblHdr = id(), kLblBody = id(), kLblHit = id();
    const uint32_t kLblTail = id(), kLblCont = id(), kLblMerge = id();

    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLbl0});

    // Duplicate OpImageQueryLevels for CSE (1 redundant query)
    const uint32_t t1 = id(), im1 = id(), lv1 = id(), t2 = id(), im2 = id(), lv2 = id();
    emit(body, 61u, {kSamp2D, t1, kVarTex});
    emit(body, 100u, {kImg2D, im1, t1});
    emit(body, 106u, {kU32, lv1, im1});
    emit(body, 61u, {kSamp2D, t2, kVarTex});
    emit(body, 100u, {kImg2D, im2, t2});
    emit(body, 106u, {kU32, lv2, im2});

    // world_x, world_y = ((ConvertUToF((wg.c << 3) + lid.c) + 0.5) + off_c) * (1.0 / scale)
    const uint32_t wg_v = id(), wg_x = id(), wg_y = id(), lid_v = id(), lid_x = id(), lid_y = id();
    emit(body, 61u, {kU32x3, wg_v, kVarWgId});
    emit(body, 81u, {kU32, wg_x, wg_v, 0u});
    emit(body, 81u, {kU32, wg_y, wg_v, 1u});
    emit(body, 61u, {kU32x3, lid_v, kVarLid});
    emit(body, 81u, {kU32, lid_x, lid_v, 0u});
    emit(body, 81u, {kU32, lid_y, lid_v, 1u});
    const uint32_t ac_sc = id(), sc_f = id(), inv_sc = id();
    const uint32_t ac_ox = id(), off_x = id(), ac_oy = id(), off_y = id();
    emit(body, 65u, {kPtrUniF, ac_sc, kVarUboF, kC0U, kC0U});
    emit(body, 61u, {kF32, sc_f, ac_sc});
    emit(body, 136u, {kF32, inv_sc, kCF1, sc_f});
    emit(body, 65u, {kPtrUniF, ac_ox, kVarUboF, kC0U, kC1U});
    emit(body, 61u, {kF32, off_x, ac_ox});
    emit(body, 65u, {kPtrUniF, ac_oy, kVarUboF, kC0U, kC2U});
    emit(body, 61u, {kF32, off_y, ac_oy});

    auto emit_axis = [&](uint32_t wgc, uint32_t lidc, uint32_t offc) {
        const uint32_t sh = id(), gi = id(), gf = id(), gp5 = id(), gpo = id(), wf = id(), wu = id();
        emit(body, 196u, {kU32, sh, wgc, kC3U});
        emit(body, 128u, {kU32, gi, sh, lidc});
        emit(body, 112u, {kF32, gf, gi});
        emit(body, 129u, {kF32, gp5, gf, kCF05});
        emit(body, 129u, {kF32, gpo, gp5, offc});
        emit(body, 133u, {kF32, wf, gpo, inv_sc});
        emit(body, 124u, {kU32, wu, wf});
        return wu;
    };
    const uint32_t wx_u0 = emit_axis(wg_x, lid_x, off_x);
    const uint32_t wy_u0 = emit_axis(wg_y, lid_y, off_y);
    emit(body, 249u, {kLblHdr});

    // Loop header: idx_phi, wx_phi, wy_phi, 4 mutable accumulators
    const uint32_t idx_phi = id(), idx_next = id(), wx_phi = id(), wy_phi = id();
    uint32_t acc_phi[4]{}, acc_back[4]{};
    for (int k = 0; k < 4; k++) { acc_phi[k] = id(); acc_back[k] = id(); }
    emit(body, 248u, {kLblHdr});
    emit(body, 245u, {kU32, idx_phi, kC0U, kLbl0, idx_next, kLblCont});
    emit(body, 245u, {kU32, wx_phi, wx_u0, kLbl0, wx_phi, kLblCont});
    emit(body, 245u, {kU32, wy_phi, wy_u0, kLbl0, wy_phi, kLblCont});
    for (int k = 0; k < 4; k++) {
        emit(body, 245u, {kU32, acc_phi[k], kC0U, kLbl0, acc_back[k], kLblCont});
    }
    emit(body, 246u, {kLblMerge, kLblCont, 0u});
    emit(body, 249u, {kLblBody});

    // Loop body: base_off = ((idx << 1) + idx) << 4
    emit(body, 248u, {kLblBody});
    const uint32_t b0 = id(), b1 = id(), base_off = id(), cont_cond = id();
    emit(body, 196u, {kU32, b0, idx_phi, kC1U});
    emit(body, 128u, {kU32, b1, b0, idx_phi});
    emit(body, 196u, {kU32, base_off, b1, kC4U});
    emit(body, 128u, {kU32, idx_next, idx_phi, kC1U});
    emit(body, 176u, {kBool, cont_cond, idx_next, kC4U});

    // Load C0 (base+16 >> 3), D (base+32 >> 3), R (base+44 >> 2)
    auto ld_u2 = [&](uint32_t boff) -> std::pair<uint32_t, uint32_t> {
        const uint32_t ad = id(), sh = id(), ac = id(), lv = id(), ex = id(), ey = id();
        emit(body, 128u, {kU32, ad, base_off, boff});
        emit(body, 194u, {kU32, sh, ad, kC3U});
        emit(body, 65u, {kPtrUniU2, ac, kVarUboU2, kC0U, sh});
        emit(body, 61u, {kU32x2, lv, ac});
        emit(body, 81u, {kU32, ex, lv, 0u});
        emit(body, 81u, {kU32, ey, lv, 1u});
        return {ex, ey};
    };
    const auto [c0x, c0y] = ld_u2(kC16U);
    const auto [dxu, dyu] = ld_u2(kC32U);
    const uint32_t rad = id(), rsh = id(), rac = id(), r_val = id();
    emit(body, 128u, {kU32, rad, base_off, kC44U});
    emit(body, 194u, {kU32, rsh, rad, kC2U});
    emit(body, 65u, {kPtrUniF, rac, kVarUboF, kC0U, rsh});
    emit(body, 61u, {kF32, r_val, rac});

    const uint32_t dxf = id(), dyf = id(), dy2 = id(), dd = id(), rsq = id(), red_sq = id();
    emit(body, 124u, {kF32, dxf, dxu});
    emit(body, 124u, {kF32, dyf, dyu});
    emit(body, 133u, {kF32, dy2, dyf, dyf});
    emit(body, 12u, {kF32, dd, kGlsl, 50u, dxf, dxf, dy2});
    emit(body, 12u, {kF32, rsq, kGlsl, 32u /*InverseSqrt*/, dd});
    emit(body, 12u, {kF32, red_sq, kGlsl, 31u /*Sqrt*/, dd});   // redundant Sqrt(dd) dominated by InverseSqrt(dd)!

    const uint32_t r_shift = id();
    emit(body, 133u, {kF32, r_shift, r_val, kCF04});

    auto emit_w_comp = [&](uint32_t w_phi, uint32_t c0_u, uint32_t d_f) {
        const uint32_t uc = id(), c0f = id(), ctr = id(), ctru = id(), nctru = id(), nctrf = id();
        const uint32_t wf = id(), rel = id(), par = id(), paru = id(), nparu = id(), nparf = id();
        const uint32_t perp = id(), wc = id();
        emit(body, 133u, {kF32, uc, d_f, rsq});
        emit(body, 124u, {kF32, c0f, c0_u});
        emit(body, 12u, {kF32, ctr, kGlsl, 50u, uc, r_shift, c0f});
        emit(body, 124u, {kU32, ctru, ctr});
        emit(body, 198u, {kU32, nctru, ctru, kCSign});
        emit(body, 124u, {kF32, nctrf, nctru});
        emit(body, 124u, {kF32, wf, w_phi});
        emit(body, 129u, {kF32, rel, wf, nctrf});
        emit(body, 133u, {kF32, par, rel, uc});
        emit(body, 124u, {kU32, paru, par});
        emit(body, 198u, {kU32, nparu, paru, kCSign});
        emit(body, 124u, {kF32, nparf, nparu});
        emit(body, 129u, {kF32, perp, rel, nparf});
        emit(body, 12u, {kF32, wc, kGlsl, 50u, perp, kCF2, par});
        return wc;
    };
    const uint32_t w_x = emit_w_comp(wx_phi, c0x, dxf);
    const uint32_t w_y = emit_w_comp(wy_phi, c0y, dyf);
    const uint32_t wy2 = id(), w2 = id(), dist = id(), lt_r = id(), gt_0 = id(), hit_cond = id();
    emit(body, 133u, {kF32, wy2, w_y, w_y});
    emit(body, 12u, {kF32, w2, kGlsl, 50u, w_x, w_x, wy2});
    emit(body, 12u, {kF32, dist, kGlsl, 31u /*Sqrt*/, w2});
    emit(body, 184u, {kBool, lt_r, dist, r_val});
    emit(body, 186u, {kBool, gt_0, dist, kCF0});
    emit(body, 167u, {kBool, hit_cond, lt_r, gt_0});
    emit(body, 247u, {kLblTail, 0u});
    emit(body, 250u, {hit_cond, kLblHit, kLblTail});

    emit(body, 248u, {kLblHit});
    const uint32_t rsq_u = id();
    emit(body, 124u, {kU32, rsq_u, red_sq});
    uint32_t acc_hit[4]{};
    for (int k = 0; k < 4; k++) {
        acc_hit[k] = id();
        emit(body, 128u, {kU32, acc_hit[k], acc_phi[k], (k == 0) ? rsq_u : kC1U});
    }
    emit(body, 249u, {kLblTail});

    emit(body, 248u, {kLblTail});
    for (int k = 0; k < 4; k++) {
        emit(body, 245u, {kU32, acc_back[k], acc_phi[k], kLblBody, acc_hit[k], kLblHit});
    }
    emit(body, 249u, {kLblCont});

    emit(body, 248u, {kLblCont});
    emit(body, 250u, {cont_cond, kLblHdr, kLblMerge});

    emit(body, 248u, {kLblMerge});
    const uint32_t s01 = id(), s23 = id(), s03 = id(), qm = id(), tot = id(), sp = id();
    emit(body, 128u, {kU32, s01, acc_back[0], acc_back[1]});
    emit(body, 128u, {kU32, s23, acc_back[2], acc_back[3]});
    emit(body, 128u, {kU32, s03, s01, s23});
    emit(body, 128u, {kU32, qm, lv1, lv2});
    emit(body, 128u, {kU32, tot, s03, qm});
    emit(body, 65u, {kPtrSsboU, sp, kVarSsbo, kC0U, kC0U});
    emit(body, 62u, {sp, tot});
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});
    emit(b, 17u, {50u});
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {5u, kEntry}, "main", {kVarWgId, kVarLid, kVarUboF, kVarUboU2, kVarSsbo, kVarTex});
    emit(b, 16u, {kEntry, 17u, 8u, 8u, 1u});

    emit(b, 71u, {kArrF64, 6u, 16u});
    emit(b, 71u, {kUboFSt, 2u});
    emit(b, 72u, {kUboFSt, 0u, 35u, 0u});
    emit(b, 71u, {kArrU2_32, 6u, 16u});
    emit(b, 71u, {kUboU2St, 2u});
    emit(b, 72u, {kUboU2St, 0u, 35u, 0u});
    emit(b, 71u, {kRtArrU, 6u, 4u});
    emit(b, 71u, {kSsboSt, 2u});
    emit(b, 72u, {kSsboSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarWgId, 11u, 26u});
    emit(b, 71u, {kVarLid, 11u, 27u});
    emit(b, 71u, {kVarUboF, 34u, 0u});
    emit(b, 71u, {kVarUboF, 33u, 0u});
    emit(b, 71u, {kVarUboU2, 34u, 0u});
    emit(b, 71u, {kVarUboU2, 33u, 1u});
    emit(b, 71u, {kVarSsbo, 34u, 0u});
    emit(b, 71u, {kVarSsbo, 33u, 2u});
    emit(b, 71u, {kVarTex, 34u, 0u});
    emit(b, 71u, {kVarTex, 33u, 3u});

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x2, kU32, 2u});
    emit(b, 23u, {kU32x3, kU32, 3u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kU32, kC64U, 64u});
    emit(b, 43u, {kU32, kC32U, 32u});
    emit(b, 28u, {kArrF64, kF32, kC64U});
    emit(b, 30u, {kUboFSt, kArrF64});
    emit(b, 32u, {kPtrUniFSt, 2u, kUboFSt});
    emit(b, 32u, {kPtrUniF, 2u, kF32});
    emit(b, 28u, {kArrU2_32, kU32x2, kC32U});
    emit(b, 30u, {kUboU2St, kArrU2_32});
    emit(b, 32u, {kPtrUniU2St, 2u, kUboU2St});
    emit(b, 32u, {kPtrUniU2, 2u, kU32x2});
    emit(b, 29u, {kRtArrU, kU32});
    emit(b, 30u, {kSsboSt, kRtArrU});
    emit(b, 32u, {kPtrSsboSt, 12u, kSsboSt});
    emit(b, 32u, {kPtrSsboU, 12u, kU32});
    emit(b, 32u, {kPtrInU3, 1u, kU32x3});
    emit(b, 25u, {kImg2D, kF32, 1u, 0u, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp2D, kImg2D});
    emit(b, 32u, {kPtrUniTex, 0u, kSamp2D});

    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC1U, 1u});
    emit(b, 43u, {kU32, kC2U, 2u});
    emit(b, 43u, {kU32, kC3U, 3u});
    emit(b, 43u, {kU32, kC4U, 4u});
    emit(b, 43u, {kU32, kC16U, 16u});
    emit(b, 43u, {kU32, kC44U, 44u});
    emit(b, 43u, {kU32, kCSign, 0x80000000u});
    emit(b, 43u, {kF32, kCF0, fbits(0.0f)});
    emit(b, 43u, {kF32, kCF04, fbits(0.4f)});
    emit(b, 43u, {kF32, kCF05, fbits(0.5f)});
    emit(b, 43u, {kF32, kCF1, fbits(1.0f)});
    emit(b, 43u, {kF32, kCF2, fbits(2.0f)});

    emit(b, 59u, {kPtrInU3, kVarWgId, 1u});
    emit(b, 59u, {kPtrInU3, kVarLid, 1u});
    emit(b, 59u, {kPtrUniFSt, kVarUboF, 2u});
    emit(b, 59u, {kPtrUniU2St, kVarUboU2, 2u});
    emit(b, 59u, {kPtrSsboSt, kVarSsbo, 12u});
    emit(b, 59u, {kPtrUniTex, kVarTex, 0u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id);
}

// ============================================================================
// 6. spirv_fog_raymarch.h: Volumetric Froxel Raymarch CS
// ============================================================================
struct FogRaymarchSpec {
    uint32_t version = 0x00010500u;
    bool with_guard = true;
    bool with_cont_phi = false;
    bool with_achrom = true;
    bool late_return_before_limz = false;
};

Words build_fog_raymarch_module(const FogRaymarchSpec& s) {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kU32x3 = id(), kU32x4 = id(), kF32x3 = id(), kF32x4 = id(), kBoolx4 = id();
    const uint32_t kFnVoid = id();
    const uint32_t kArrU16 = id(), kUboSt = id(), kPtrUniSt = id(), kPtrUniU = id();
    const uint32_t kPtrInU3 = id(), kPtrPrivU = id();
    const uint32_t kImg3DSamp = id(), kSamp3D = id(), kPtrUniSamp = id();
    const uint32_t kImg3DSto = id(), kPtrUniSto = id();
    const uint32_t kVarWgId = id(), kVarLid = id(), kVarUbo = id(), kVarGuard = id();
    const uint32_t kVarTex0 = id(), kVarTex1 = id(), kVarTex2 = id();
    const uint32_t kVarImg0 = id(), kVarImg1 = id(), kVarImg2 = id();

    const uint32_t kC0U = id(), kC1U = id(), kC16U = id(), kC96U = id(), kC8192U = id();
    const uint32_t kCSign = id(), kCSign2 = id();
    const uint32_t kCF0 = id(), kCF05 = id(), kCFm05 = id(), kCF1 = id(), kCZeroV4 = id();
    const uint32_t kEntry = id();

    Words body;
    const uint32_t kLblEntry = id(), kLblLimZ = id(), kLblOobRet = id(), kLblPre = id();
    const uint32_t kLblHdr = id(), kLblBody = id(), kLblCont = id(), kLblMerge = id();
    const uint32_t kLblLateRet = id();

    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLblEntry});
    const uint32_t wg_v = id(), wg_x = id(), wg_y = id(), lid_v = id(), lid_x = id(), lid_y = id();
    const uint32_t cx = id(), cy = id(), ac_dz = id(), dim_z = id();
    emit(body, 61u, {kU32x3, wg_v, kVarWgId});
    emit(body, 81u, {kU32, wg_x, wg_v, 0u});
    emit(body, 81u, {kU32, wg_y, wg_v, 1u});
    emit(body, 61u, {kU32x3, lid_v, kVarLid});
    emit(body, 81u, {kU32, lid_x, lid_v, 0u});
    emit(body, 81u, {kU32, lid_y, lid_v, 1u});
    emit(body, 128u, {kU32, cx, wg_x, lid_x});
    emit(body, 128u, {kU32, cy, wg_y, lid_y});
    emit(body, 65u, {kPtrUniU, ac_dz, kVarUbo, kC0U, kC0U});
    emit(body, 61u, {kU32, dim_z, ac_dz});

    if (s.late_return_before_limz) {
        const uint32_t c_late = id();
        emit(body, 171u, {kBool, c_late, lid_x, kC0U});
        emit(body, 247u, {kLblLimZ, 0u});
        emit(body, 250u, {c_late, kLblLateRet, kLblLimZ});
        emit(body, 248u, {kLblLimZ});
    }

    const uint32_t lim_z_init = id(), c_oob = id();
    emit(body, 12u, {kU32, lim_z_init, kGlsl, 39u /*SMin*/, dim_z, kC96U});
    emit(body, 172u, {kBool, c_oob, cx, kC96U});
    emit(body, 247u, {kLblPre, 0u});
    emit(body, 250u, {c_oob, kLblOobRet, kLblPre});

    emit(body, 248u, {kLblOobRet});
    emit(body, 253u, {});

    // Preheader block (pre_lbl)
    emit(body, 248u, {kLblPre});
    const uint32_t max_z_init = id(), dim_zf = id(), inv_dim_z_init = id();
    emit(body, 130u, {kU32, max_z_init, dim_z, kC1U});
    emit(body, 111u, {kF32, dim_zf, dim_z});
    emit(body, 136u, {kF32, inv_dim_z_init, kCF1, dim_zf});
    if (s.with_guard) emit(body, 62u, {kVarGuard, kC8192U});
    emit(body, 249u, {kLblHdr});

    // Loop header
    const uint32_t z_phi = id(), z_next = id(), lim_z_phi = id(), max_z_phi = id(), inv_dz_phi = id();
    const uint32_t extra_hdr_phi = id(), cont_extra_phi = id();
    uint32_t acc_phi[3]{}, acc_next[3]{};
    for (int k = 0; k < 3; k++) { acc_phi[k] = id(); acc_next[k] = id(); }
    emit(body, 248u, {kLblHdr});
    emit(body, 245u, {kU32, z_phi, kC0U, kLblPre, z_next, kLblCont});
    emit(body, 245u, {kU32, lim_z_phi, lim_z_init, kLblPre, lim_z_phi, kLblCont});
    emit(body, 245u, {kU32, max_z_phi, max_z_init, kLblPre, max_z_phi, kLblCont});
    emit(body, 245u, {kF32, inv_dz_phi, inv_dim_z_init, kLblPre, inv_dz_phi, kLblCont});
    if (s.with_cont_phi) {
        emit(body, 245u, {kU32, extra_hdr_phi, kC0U, kLblPre, cont_extra_phi, kLblCont});
    }
    for (int k = 0; k < 3; k++) {
        emit(body, 245u, {kU32, acc_phi[k], kC0U, kLblPre, acc_next[k], kLblCont});
    }
    emit(body, 246u, {kLblMerge, kLblCont, 0u});
    emit(body, 249u, {kLblBody});

    // Loop body
    emit(body, 248u, {kLblBody});
    const uint32_t z_clamped = id(), zf = id();
    emit(body, 12u, {kU32, z_clamped, kGlsl, 39u /*SMin*/, z_phi, max_z_phi});
    emit(body, 111u, {kF32, zf, z_clamped});

    // 3x OpImageSampleExplicitLod with exact 4-insn prefix (Bitcast, Bitcast, CompositeConstruct, Load)
    auto emit_sample3d = [&](uint32_t tex_var) {
        const uint32_t fx = id(), fy = id(), cc = id(), ld = id(), res = id();
        emit(body, 124u, {kF32, fx, cx});
        emit(body, 124u, {kF32, fy, cy});
        emit(body, 80u, {kF32x3, cc, fx, fy, zf});
        emit(body, 61u, {kSamp3D, ld, tex_var});
        emit(body, 88u, {kF32x4, res, ld, cc, 2u /*Lod*/, kCF0});
        return res;
    };
    const uint32_t smp0 = emit_sample3d(kVarTex0);
    const uint32_t smp1 = emit_sample3d(kVarTex1);
    const uint32_t smp2 = emit_sample3d(kVarTex2);
    const uint32_t s2_id = id(), s0_x = id(), s1_x = id();
    emit(body, 81u, {kF32, s2_id, smp2, 0u});
    emit(body, 81u, {kF32, s0_x, smp0, 0u});
    emit(body, 81u, {kF32, s1_x, smp1, 0u});

    // dz(z) DAG: 2x Log2 + 4x Exp2 -> FAdd(neg_d0, d1)
    const uint32_t zf_p05 = id(), zf_m05 = id();
    emit(body, 129u, {kF32, zf_p05, zf, kCF05});
    emit(body, 129u, {kF32, zf_m05, zf, kCFm05});
    const uint32_t p1 = id(), l1 = id(), e1a = id(), d1 = id();
    const uint32_t m1 = id(), l2 = id(), e2a = id(), d0 = id();
    const uint32_t d0u = id(), nd0u = id(), neg_d0 = id(), dz_id = id();
    emit(body, 133u, {kF32, p1, zf_p05, inv_dz_phi});
    emit(body, 12u, {kF32, l1, kGlsl, 30u, p1});
    emit(body, 12u, {kF32, e1a, kGlsl, 29u, l1});
    emit(body, 12u, {kF32, d1, kGlsl, 29u, e1a});
    emit(body, 133u, {kF32, m1, zf_m05, inv_dz_phi});
    emit(body, 12u, {kF32, l2, kGlsl, 30u, m1});
    emit(body, 12u, {kF32, e2a, kGlsl, 29u, l2});
    emit(body, 12u, {kF32, d0, kGlsl, 29u, e2a});
    emit(body, 124u, {kU32, d0u, d0});
    emit(body, 198u, {kU32, nd0u, d0u, kCSign});
    emit(body, 124u, {kF32, neg_d0, nd0u});
    emit(body, 129u, {kF32, dz_id, neg_d0, d1});

    // 3x post-dz Xor -> Bitcast -> Exp2 triples
    const uint32_t t0f = id(), t1f = id(), t2f = id();
    const uint32_t t0u = id(), t1u = id(), t2u = id();
    emit(body, 133u, {kF32, t0f, dz_id, s0_x});
    emit(body, 133u, {kF32, t1f, dz_id, s1_x});
    emit(body, 133u, {kF32, t2f, dz_id, s2_id});
    emit(body, 124u, {kU32, t0u, t0f});
    emit(body, 124u, {kU32, t1u, t1f});
    emit(body, 124u, {kU32, t2u, t2f});
    const uint32_t t_us[3] = {t0u, t1u, t2u};
    uint32_t exps[3]{};
    for (int k = 0; k < 3; k++) {
        const uint32_t x = id(), bc = id(), ex = id();
        const uint32_t smask = (!s.with_achrom && k == 2) ? kCSign2 : kCSign;
        emit(body, 198u, {kU32, x, t_us[k], smask});
        emit(body, 124u, {kF32, bc, x});
        emit(body, 12u, {kF32, ex, kGlsl, 29u, bc});
        exps[k] = ex;
    }
    for (int k = 0; k < 3; k++) {
        const uint32_t eu = id();
        emit(body, 124u, {kU32, eu, exps[k]});
        emit(body, 128u, {kU32, acc_next[k], acc_phi[k], eu});
    }

    // 3x OpImageWrite
    const uint32_t img_vars[3] = {kVarImg0, kVarImg1, kVarImg2};
    for (int k = 0; k < 3; k++) {
        const uint32_t cc_c = id(), cc_v = id(), bc_v = id(), nan_v = id(), sel_v = id(), im_ld = id();
        emit(body, 80u, {kU32x3, cc_c, cx, cy, z_phi});
        emit(body, 80u, {kU32x4, cc_v, acc_next[0], acc_next[1], acc_next[2], kC0U});
        emit(body, 124u, {kF32x4, bc_v, cc_v});
        emit(body, 156u, {kBoolx4, nan_v, bc_v});
        emit(body, 169u, {kF32x4, sel_v, nan_v, kCZeroV4, bc_v});
        emit(body, 61u, {kImg3DSto, im_ld, img_vars[k]});
        emit(body, 99u, {im_ld, cc_c, sel_v});
    }

    const uint32_t z_cmp = id(), real_cond = id();
    emit(body, 128u, {kU32, z_next, z_phi, kC1U});
    emit(body, 175u, {kBool, z_cmp, z_next, lim_z_phi});
    emit(body, 168u, {kBool, real_cond, z_cmp});
    emit(body, 249u, {kLblCont});

    // Continue block
    emit(body, 248u, {kLblCont});
    if (s.with_guard) {
        const uint32_t g0 = id(), g1 = id(), g2 = id(), g3 = id();
        emit(body, 61u, {kU32, g0, kVarGuard});
        emit(body, 130u, {kU32, g1, g0, kC1U});
        emit(body, 62u, {kVarGuard, g1});
        emit(body, 175u, {kBool, g2, g1, kC0U});
        emit(body, 167u, {kBool, g3, real_cond, g2});
        emit(body, 250u, {g3, kLblHdr, kLblMerge});
    } else {
        if (s.with_cont_phi) {
            emit(body, 245u, {kU32, cont_extra_phi, z_next, kLblBody});
        }
        emit(body, 250u, {real_cond, kLblHdr, kLblMerge});
    }

    emit(body, 248u, {kLblMerge});
    emit(body, 253u, {});
    if (s.late_return_before_limz) {
        emit(body, 248u, {kLblLateRet});
        emit(body, 253u, {});
    }
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    Words iface = {kVarWgId, kVarLid};
    if (s.version >= 0x00010400u) {
        iface.push_back(kVarUbo);
        iface.push_back(kVarTex0);
        iface.push_back(kVarTex1);
        iface.push_back(kVarTex2);
        iface.push_back(kVarImg0);
        iface.push_back(kVarImg1);
        iface.push_back(kVarImg2);
        if (s.with_guard) iface.push_back(kVarGuard);
    }
    emit_str(b, 15u, {5u, kEntry}, "main", iface);
    emit(b, 16u, {kEntry, 17u, 8u, 8u, 1u});

    emit(b, 71u, {kArrU16, 6u, 16u});
    emit(b, 71u, {kUboSt, 2u});
    emit(b, 72u, {kUboSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarWgId, 11u, 26u});
    emit(b, 71u, {kVarLid, 11u, 27u});
    emit(b, 71u, {kVarUbo, 34u, 0u});
    emit(b, 71u, {kVarUbo, 33u, 0u});
    const uint32_t bvars[6] = {kVarTex0, kVarTex1, kVarTex2, kVarImg0, kVarImg1, kVarImg2};
    for (uint32_t i = 0; i < 6u; i++) {
        emit(b, 71u, {bvars[i], 34u, 0u});
        emit(b, 71u, {bvars[i], 33u, i + 1u});
    }

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x3, kU32, 3u});
    emit(b, 23u, {kU32x4, kU32, 4u});
    emit(b, 23u, {kF32x3, kF32, 3u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 23u, {kBoolx4, kBool, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kU32, kC16U, 16u});
    emit(b, 28u, {kArrU16, kU32, kC16U});
    emit(b, 30u, {kUboSt, kArrU16});
    emit(b, 32u, {kPtrUniSt, 2u, kUboSt});
    emit(b, 32u, {kPtrUniU, 2u, kU32});
    emit(b, 32u, {kPtrInU3, 1u, kU32x3});
    emit(b, 32u, {kPtrPrivU, 6u, kU32});
    emit(b, 25u, {kImg3DSamp, kF32, 2u, 0u, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp3D, kImg3DSamp});
    emit(b, 32u, {kPtrUniSamp, 0u, kSamp3D});
    emit(b, 25u, {kImg3DSto, kF32, 2u, 0u, 0u, 0u, 2u, 1u /*Rgba32f*/});
    emit(b, 32u, {kPtrUniSto, 0u, kImg3DSto});

    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC1U, 1u});
    emit(b, 43u, {kU32, kC96U, 96u});
    emit(b, 43u, {kU32, kC8192U, 8192u});
    emit(b, 43u, {kU32, kCSign, 0x80000000u});
    emit(b, 43u, {kU32, kCSign2, 0x80000001u});
    emit(b, 43u, {kF32, kCF0, fbits(0.0f)});
    emit(b, 43u, {kF32, kCF05, fbits(0.5f)});
    emit(b, 43u, {kF32, kCFm05, fbits(-0.5f)});
    emit(b, 43u, {kF32, kCF1, fbits(1.0f)});
    emit(b, 44u, {kF32x4, kCZeroV4, kCF0, kCF0, kCF0, kCF0});

    emit(b, 59u, {kPtrInU3, kVarWgId, 1u});
    emit(b, 59u, {kPtrInU3, kVarLid, 1u});
    emit(b, 59u, {kPtrUniSt, kVarUbo, 2u});
    emit(b, 59u, {kPtrUniSamp, kVarTex0, 0u});
    emit(b, 59u, {kPtrUniSamp, kVarTex1, 0u});
    emit(b, 59u, {kPtrUniSamp, kVarTex2, 0u});
    emit(b, 59u, {kPtrUniSto, kVarImg0, 0u});
    emit(b, 59u, {kPtrUniSto, kVarImg1, 0u});
    emit(b, 59u, {kPtrUniSto, kVarImg2, 0u});
    if (s.with_guard) emit(b, 59u, {kPtrPrivU, kVarGuard, 6u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id, s.version);
}

// ============================================================================
// 7. spirv_fog_temporal.h: 8x8x8 Temporal Checkerboard Reprojection CS
// ============================================================================
struct FogTemporalSpec {
    int int_tex_idx = -1;   // 0=tex_prev2, 1=tex_prev0, 2=tex_prev1 uses u32 sampled image (is_integer variant)
    int int_img_idx = -1;   // 0=img0, 1=img1, 2=img2 uses u32 storage image (is_integer variant)
};

Words build_fog_temporal_module(const FogTemporalSpec& s = {}) {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kU32x3 = id(), kU32x4 = id(), kF32x3 = id(), kF32x4 = id(), kBoolx4 = id();
    const uint32_t kFnVoid = id();
    const uint32_t kArrU16 = id(), kC0St = id(), kPtrC0St = id();
    const uint32_t kArrU160 = id(), kC5USt = id(), kPtrC5USt = id(), kPtrUniU = id();
    const uint32_t kArrF160 = id(), kC5FSt = id(), kPtrC5FSt = id(), kPtrUniF = id();
    const uint32_t kPtrInU3 = id();
    const uint32_t kImg3DSamp = id(), kSamp3D = id(), kPtrUniSamp = id();
    const uint32_t kImg3DSto = id(), kPtrUniSto = id();
    const uint32_t kImg3DSampU = (s.int_tex_idx >= 0) ? id() : 0u;
    const uint32_t kSamp3DU = (s.int_tex_idx >= 0) ? id() : 0u;
    const uint32_t kPtrUniSampU = (s.int_tex_idx >= 0) ? id() : 0u;
    const uint32_t kImg3DStoU = (s.int_img_idx >= 0) ? id() : 0u;
    const uint32_t kPtrUniStoU = (s.int_img_idx >= 0) ? id() : 0u;

    const uint32_t kVarWgId = id(), kVarLid = id();
    const uint32_t kVarC0U = id(), kVarC5U = id(), kVarC5F = id();
    const uint32_t kVarTex2 = id(), kVarTex0 = id(), kVarTex1 = id();
    const uint32_t kVarImg0 = id(), kVarImg1 = id(), kVarImg2 = id();

    const uint32_t kC0U = id(), kC1U = id(), kC16U = id(), kC114U = id(), kC127U = id(), kC160U = id();
    const uint32_t kCF0 = id(), kCF08 = id(), kCF06 = id(), kCF1 = id(), kCZeroV4 = id();
    const uint32_t kCZeroV4U = (s.int_img_idx >= 0) ? id() : 0u;
    const uint32_t kEntry = id();

    Words body;
    const uint32_t kLblEntry = id(), kLblEarlyOcc = id(), kLblAnchor = id(), kLblLit = id();
    const uint32_t kLbl1166 = id(), kLbl1167 = id(), kLbl1168 = id(), kLbl1169 = id();
    const uint32_t kLbl1170 = id(), kLbl1171 = id(), kLbl1172 = id();

    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLblEntry});
    const uint32_t wg_v = id(), lid_v = id(), cx = id(), cy = id(), z0 = id(), c_occ = id();
    emit(body, 61u, {kU32x3, wg_v, kVarWgId});
    emit(body, 61u, {kU32x3, lid_v, kVarLid});
    emit(body, 81u, {kU32, cx, lid_v, 0u});
    emit(body, 81u, {kU32, cy, lid_v, 1u});
    emit(body, 81u, {kU32, z0, lid_v, 2u});
    emit(body, 170u, {kBool, c_occ, z0, kC16U});
    emit(body, 247u, {kLblAnchor, 0u});
    emit(body, 250u, {c_occ, kLblEarlyOcc, kLblAnchor});

    // Depth-occluded early-out writing all-zero uvec4 bitcast to img2 (cs_img0_d0)
    emit(body, 248u, {kLblEarlyOcc});
    const uint32_t ec_c = id(), ec_v = id(), ec_bc = id(), ec_nan = id(), ec_sel = id(), ec_im = id();
    emit(body, 80u, {kU32x3, ec_c, cx, cy, z0});
    emit(body, 80u, {kU32x4, ec_v, kC0U, kC0U, kC0U, kC0U});
    emit(body, 124u, {kF32x4, ec_bc, ec_v});
    emit(body, 156u, {kBoolx4, ec_nan, ec_bc});
    if (s.int_img_idx == 2) {
        emit(body, 169u, {kU32x4, ec_sel, ec_nan, kCZeroV4U, ec_v});
        emit(body, 61u, {kImg3DStoU, ec_im, kVarImg2});
        emit(body, 99u, {ec_im, ec_c, ec_sel});
    } else {
        emit(body, 169u, {kF32x4, ec_sel, ec_nan, kCZeroV4, ec_bc});
        emit(body, 61u, {kImg3DSto, ec_im, kVarImg2});
        emit(body, 99u, {ec_im, ec_c, ec_sel});
    }
    emit(body, 253u, {});

    // Anchor block (%745): defines worldPos u32 coords wp0, wp1, wp2
    emit(body, 248u, {kLblAnchor});
    const uint32_t wp0 = id(), wp1 = id(), wp2 = id(), c_lit = id();
    emit(body, 128u, {kU32, wp0, cx, kC1U});
    emit(body, 128u, {kU32, wp1, cy, kC1U});
    emit(body, 128u, {kU32, wp2, z0, kC1U});
    emit(body, 171u, {kBool, c_lit, cx, kC0U});
    emit(body, 247u, {kLbl1166, 0u});
    emit(body, 250u, {c_lit, kLblLit, kLbl1166});

    // Lit block (padded cleanly to exceed kMinWords = 2048)
    emit(body, 248u, {kLblLit});
    uint32_t pad = wp0;
    for (int i = 0; i < 420; i++) {
        const uint32_t np = id();
        emit(body, 128u, {kU32, np, pad, kC1U});
        pad = np;
    }
    emit(body, 249u, {kLbl1166});

    // %1166
    emit(body, 248u, {kLbl1166});
    const uint32_t wp0_phi = id(), wp1_phi = id(), wp2_phi = id(), z_phi = id();
    emit(body, 245u, {kU32, wp0_phi, wp0, kLblAnchor, wp0, kLblLit});
    emit(body, 245u, {kU32, wp1_phi, wp1, kLblAnchor, wp1, kLblLit});
    emit(body, 245u, {kU32, wp2_phi, wp2, kLblAnchor, wp2, kLblLit});
    emit(body, 245u, {kU32, z_phi, z0, kLblAnchor, z0, kLblLit});
    const uint32_t ac114 = id(), ld114 = id(), cond_temp = id();
    emit(body, 65u, {kPtrUniU, ac114, kVarC5U, kC0U, kC114U});
    emit(body, 61u, {kU32, ld114, ac114});
    emit(body, 171u, {kBool, cond_temp, ld114, kC0U});
    emit(body, 247u, {kLbl1172, 0u});
    emit(body, 250u, {cond_temp, kLbl1167, kLbl1172});

    // %1167: bitcast worldPos + OpVectorShuffle with 0xFFFFFFFFu undef literal (C8 test!) -> cond_frustum
    emit(body, 248u, {kLbl1167});
    const uint32_t wx = id(), wy = id(), wz = id();
    emit(body, 124u, {kF32, wx, wp0_phi});
    emit(body, 124u, {kF32, wy, wp1_phi});
    emit(body, 124u, {kF32, wz, wp2_phi});
    const uint32_t v4tmp = id(), shuf = id(), shuf0 = id(), u_cl = id(), cond_frust = id();
    emit(body, 80u, {kF32x4, v4tmp, wx, wy, wz, kCF1});
    emit(body, 79u, {kF32x4, shuf, v4tmp, v4tmp, 0u, 1u, 2u, 0xFFFFFFFFu});   // OpVectorShuffle with undef literal!
    emit(body, 81u, {kF32, shuf0, shuf, 0u});
    emit(body, 129u, {kF32, u_cl, shuf0, wy});
    emit(body, 186u, {kBool, cond_frust, u_cl, kCF0});
    emit(body, 247u, {kLbl1171, 0u});
    emit(body, 250u, {cond_frust, kLbl1168, kLbl1171});

    // %1168: prev_uvw + sample tex_prev2 & tex_prev0 + prev2_ext
    emit(body, 248u, {kLbl1168});
    const uint32_t uvw = id(), t2ld = id(), s_prev2 = id(), t0ld = id(), s_prev0 = id();
    const uint32_t p2r = id(), cond_nz = id();
    emit(body, 80u, {kF32x3, uvw, u_cl, wy, wz});
    if (s.int_tex_idx == 0) {
        const uint32_t s_raw = id();
        emit(body, 61u, {kSamp3DU, t2ld, kVarTex2});
        emit(body, 88u, {kU32x4, s_raw, t2ld, uvw, 2u /*Lod*/, kCF0});
        emit(body, 124u, {kF32x4, s_prev2, s_raw});
    } else {
        emit(body, 61u, {kSamp3D, t2ld, kVarTex2});
        emit(body, 88u, {kF32x4, s_prev2, t2ld, uvw, 2u /*Lod*/, kCF0});
    }
    emit(body, 81u, {kF32, p2r, s_prev2, 0u});
    if (s.int_tex_idx == 1) {
        const uint32_t s_raw = id();
        emit(body, 61u, {kSamp3DU, t0ld, kVarTex0});
        emit(body, 88u, {kU32x4, s_raw, t0ld, uvw, 2u /*Lod*/, kCF0});
        emit(body, 124u, {kF32x4, s_prev0, s_raw});
    } else {
        emit(body, 61u, {kSamp3D, t0ld, kVarTex0});
        emit(body, 88u, {kF32x4, s_prev0, t0ld, uvw, 2u /*Lod*/, kCF0});
    }
    emit(body, 186u, {kBool, cond_nz, p2r, kCF0});
    emit(body, 247u, {kLbl1170, 0u});
    emit(body, 250u, {cond_nz, kLbl1169, kLbl1170});

    // %1169: sample tex_prev1 + c5_f32[127] + 0.80/0.60 EMA Fmas
    emit(body, 248u, {kLbl1169});
    const uint32_t t1ld = id(), s_prev1 = id(), ac127 = id(), ld127 = id();
    const uint32_t p0r = id(), p1r = id(), fma0 = id(), fma1 = id();
    if (s.int_tex_idx == 2) {
        const uint32_t s_raw = id();
        emit(body, 61u, {kSamp3DU, t1ld, kVarTex1});
        emit(body, 88u, {kU32x4, s_raw, t1ld, uvw, 2u /*Lod*/, kCF0});
        emit(body, 124u, {kF32x4, s_prev1, s_raw});
    } else {
        emit(body, 61u, {kSamp3D, t1ld, kVarTex1});
        emit(body, 88u, {kF32x4, s_prev1, t1ld, uvw, 2u /*Lod*/, kCF0});
    }
    emit(body, 65u, {kPtrUniF, ac127, kVarC5F, kC0U, kC127U});
    emit(body, 61u, {kF32, ld127, ac127});
    emit(body, 81u, {kF32, p0r, s_prev0, 0u});
    emit(body, 81u, {kF32, p1r, s_prev1, 0u});
    emit(body, 12u, {kF32, fma0, kGlsl, 50u /*Fma*/, p0r, kCF08, ld127});
    emit(body, 12u, {kF32, fma1, kGlsl, 50u /*Fma*/, p1r, kCF06, fma0});
    emit(body, 249u, {kLbl1170});

    emit(body, 248u, {kLbl1170});
    const uint32_t p1170 = id();
    emit(body, 245u, {kF32, p1170, kCF0, kLbl1168, fma1, kLbl1169});
    emit(body, 249u, {kLbl1171});

    emit(body, 248u, {kLbl1171});
    const uint32_t p1171 = id();
    emit(body, 245u, {kF32, p1171, kCF0, kLbl1167, p1170, kLbl1170});
    emit(body, 249u, {kLbl1172});

    // %1172: 3 final OpImageWrites
    emit(body, 248u, {kLbl1172});
    const uint32_t p1172 = id();
    emit(body, 245u, {kF32, p1172, kCF0, kLbl1166, p1171, kLbl1171});
    const uint32_t out_vars[3] = {kVarImg0, kVarImg1, kVarImg2};
    for (int k = 0; k < 3; k++) {
        const uint32_t cc_c = id(), v4 = id(), nan = id(), sel = id(), im = id();
        emit(body, 80u, {kU32x3, cc_c, cx, cy, z_phi});
        emit(body, 80u, {kF32x4, v4, p1172, kCF0, kCF0, kCF0});
        emit(body, 156u, {kBoolx4, nan, v4});
        if (s.int_img_idx == k) {
            const uint32_t v4u = id();
            emit(body, 124u, {kU32x4, v4u, v4});
            emit(body, 169u, {kU32x4, sel, nan, kCZeroV4U, v4u});
            emit(body, 61u, {kImg3DStoU, im, out_vars[k]});
            emit(body, 99u, {im, cc_c, sel});
        } else {
            emit(body, 169u, {kF32x4, sel, nan, kCZeroV4, v4});
            emit(body, 61u, {kImg3DSto, im, out_vars[k]});
            emit(body, 99u, {im, cc_c, sel});
        }
    }
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {5u, kEntry}, "main",
             {kVarWgId, kVarLid, kVarC0U, kVarC5U, kVarC5F, kVarTex2, kVarTex0, kVarTex1, kVarImg0, kVarImg1, kVarImg2});
    emit(b, 16u, {kEntry, 17u, 8u, 8u, 8u});

    emit(b, 71u, {kArrU16, 6u, 16u});
    emit(b, 71u, {kC0St, 2u});
    emit(b, 72u, {kC0St, 0u, 35u, 0u});
    emit(b, 71u, {kArrU160, 6u, 16u});
    emit(b, 71u, {kC5USt, 2u});
    emit(b, 72u, {kC5USt, 0u, 35u, 0u});
    emit(b, 71u, {kArrF160, 6u, 16u});
    emit(b, 71u, {kC5FSt, 2u});
    emit(b, 72u, {kC5FSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarWgId, 11u, 26u});
    emit(b, 71u, {kVarLid, 11u, 27u});
    emit(b, 71u, {kVarC0U, 34u, 0u});
    emit(b, 71u, {kVarC0U, 33u, 0u});
    emit(b, 71u, {kVarC5U, 34u, 0u});
    emit(b, 71u, {kVarC5U, 33u, 3u});
    emit(b, 71u, {kVarC5F, 34u, 1u});
    emit(b, 71u, {kVarC5F, 33u, 3u});
    const uint32_t tvs[6] = {kVarTex2, kVarTex0, kVarTex1, kVarImg0, kVarImg1, kVarImg2};
    for (uint32_t i = 0; i < 6u; i++) {
        emit(b, 71u, {tvs[i], 34u, 0u});
        emit(b, 71u, {tvs[i], 33u, 10u + i});
    }

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x3, kU32, 3u});
    emit(b, 23u, {kU32x4, kU32, 4u});
    emit(b, 23u, {kF32x3, kF32, 3u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 23u, {kBoolx4, kBool, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kU32, kC16U, 16u});
    emit(b, 43u, {kU32, kC160U, 160u});
    emit(b, 28u, {kArrU16, kU32, kC16U});
    emit(b, 30u, {kC0St, kArrU16});
    emit(b, 32u, {kPtrC0St, 2u, kC0St});
    emit(b, 28u, {kArrU160, kU32, kC160U});
    emit(b, 30u, {kC5USt, kArrU160});
    emit(b, 32u, {kPtrC5USt, 2u, kC5USt});
    emit(b, 32u, {kPtrUniU, 2u, kU32});
    emit(b, 28u, {kArrF160, kF32, kC160U});
    emit(b, 30u, {kC5FSt, kArrF160});
    emit(b, 32u, {kPtrC5FSt, 2u, kC5FSt});
    emit(b, 32u, {kPtrUniF, 2u, kF32});
    emit(b, 32u, {kPtrInU3, 1u, kU32x3});
    emit(b, 25u, {kImg3DSamp, kF32, 2u, 0u, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp3D, kImg3DSamp});
    emit(b, 32u, {kPtrUniSamp, 0u, kSamp3D});
    emit(b, 25u, {kImg3DSto, kF32, 2u, 0u, 0u, 0u, 2u, 1u});
    emit(b, 32u, {kPtrUniSto, 0u, kImg3DSto});
    if (s.int_tex_idx >= 0) {
        emit(b, 25u, {kImg3DSampU, kU32, 2u, 0u, 0u, 0u, 1u, 0u});
        emit(b, 27u, {kSamp3DU, kImg3DSampU});
        emit(b, 32u, {kPtrUniSampU, 0u, kSamp3DU});
    }
    if (s.int_img_idx >= 0) {
        emit(b, 25u, {kImg3DStoU, kU32, 2u, 0u, 0u, 0u, 2u, 30u /*Rgba32ui*/});
        emit(b, 32u, {kPtrUniStoU, 0u, kImg3DStoU});
    }

    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC1U, 1u});
    emit(b, 43u, {kU32, kC114U, 114u});
    emit(b, 43u, {kU32, kC127U, 127u});
    emit(b, 43u, {kF32, kCF0, fbits(0.0f)});
    emit(b, 43u, {kF32, kCF08, 0x3F4CCCCDu});
    emit(b, 43u, {kF32, kCF06, 0x3F19999Au});
    emit(b, 43u, {kF32, kCF1, fbits(1.0f)});
    emit(b, 44u, {kF32x4, kCZeroV4, kCF0, kCF0, kCF0, kCF0});
    if (s.int_img_idx >= 0) emit(b, 44u, {kU32x4, kCZeroV4U, kC0U, kC0U, kC0U, kC0U});

    emit(b, 59u, {kPtrInU3, kVarWgId, 1u});
    emit(b, 59u, {kPtrInU3, kVarLid, 1u});
    emit(b, 59u, {kPtrC0St, kVarC0U, 2u});
    emit(b, 59u, {kPtrC5USt, kVarC5U, 2u});
    emit(b, 59u, {kPtrC5FSt, kVarC5F, 2u});
    emit(b, 59u, {s.int_tex_idx == 0 ? kPtrUniSampU : kPtrUniSamp, kVarTex2, 0u});
    emit(b, 59u, {s.int_tex_idx == 1 ? kPtrUniSampU : kPtrUniSamp, kVarTex0, 0u});
    emit(b, 59u, {s.int_tex_idx == 2 ? kPtrUniSampU : kPtrUniSamp, kVarTex1, 0u});
    emit(b, 59u, {s.int_img_idx == 0 ? kPtrUniStoU : kPtrUniSto, kVarImg0, 0u});
    emit(b, 59u, {s.int_img_idx == 1 ? kPtrUniStoU : kPtrUniSto, kVarImg1, 0u});
    emit(b, 59u, {s.int_img_idx == 2 ? kPtrUniStoU : kPtrUniSto, kVarImg2, 0u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id);
}

// ============================================================================
// 8. spirv_froxel_gi_opt.h: Froxel Pass 0 4 KB Page Cache + Half-Z GI DCE
// ============================================================================
struct FroxelGiSpec {
    uint32_t version = 0x00010500u;
    bool with_f32_phi = false;         // non-u32 OpPhi in bHdr referencing dropped odd-Z slice (C9)
    bool leak_on_shape_other = false;  // out-of-range sel_id >= 4 leaks phi_dead (C9)
    bool second_mismatched_pt = false; // 2nd 43-insn PT helper reading a different UBO field (page_walk_matches guard)
};

Words build_froxel_gi_module(const FroxelGiSpec& s) {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kU64 = id(), kF32 = id();
    const uint32_t kU32x2 = id(), kU32x3 = id(), kF32x4 = id();
    const uint32_t kFnVoid = id(), kFnPt = id();
    const uint32_t kPtUboSt = id(), kPtrUniPtSt = id(), kPtrUniU64 = id(), kPtrUniU32 = id();
    const uint32_t kPsbU64St = id(), kPtrPsbU64St = id(), kPtrPsbU64 = id();
    const uint32_t kPsbU32St = id(), kPtrPsbU32St = id(), kPtrPsbU32 = id();
    const uint32_t kPtrInU3 = id();
    const uint32_t kImg3DSto = id(), kPtrUniSto = id();

    const uint32_t kVarLid = id(), kVarPtUbo = id();
    const uint32_t kVarImg0 = id(), kVarImg1 = id(), kVarImg2 = id();

    const uint32_t kCFalse = id();
    const uint32_t kC0U = id(), kC1U = id(), kC2U = id(), kC3U = id();
    const uint32_t kC10U = id(), kC11U = id(), kC12U = id(), kC13U = id(), kC14U = id();
    const uint32_t kC0U64 = id(), kC0xFFF64 = id(), kCAlign8 = id();
    const uint32_t kCF0 = id(), kCF1 = id(), kCZeroV4 = id();
    const uint32_t kPtFn = id(), kPtFn2 = s.second_mismatched_pt ? id() : 0u, kEntry = id();

    Words body;
    // Exact 43-instruction Eden PT helper (s+0 .. s+42, len == 42)
    auto emit_pt_helper = [&](uint32_t fn_id, uint32_t field_const_id) {
        const uint32_t p_addr = id(), hlbl = id();
        emit(body, 54u, {kU32, fn_id, 0u, kFnPt});                       // s+0
        emit(body, 55u, {kU64, p_addr});                                 // s+1
        emit(body, 248u, {hlbl});                                        // s+2
        const uint32_t t3 = id(), t4 = id(), t5 = id(), t6 = id(), t7 = id();
        emit(body, 65u, {kPtrUniU64, t3, kVarPtUbo, field_const_id});    // s+3
        emit(body, 61u, {kU64, t4, t3});                                 // s+4
        emit(body, 124u, {kU32x2, t5, p_addr});                          // s+5
        emit(body, 81u, {kU32, t6, t5, 0u});                             // s+6
        emit(body, 81u, {kU32, t7, t5, 1u});                             // s+7
        uint32_t acc64 = t4;
        for (int k = 8; k <= 22; k++) {                                  // s+8 .. s+22 (15 ops)
            const uint32_t nx = id();
            emit(body, 128u, {kU64, nx, acc64, kC0U64});
            acc64 = nx;
        }
        const uint32_t t23 = id();
        emit(body, 199u, {kU64, t23, p_addr, kC0xFFF64});                // s+23
        for (int k = 24; k <= 28; k++) {                                 // s+24 .. s+28 (5 ops)
            const uint32_t nx = id();
            emit(body, 199u, {kU64, nx, acc64, kCAlign8});
            acc64 = nx;
        }
        const uint32_t t29 = id(), t30 = id(), t31 = id(), t32 = id(), t33 = id();
        const uint32_t t34 = id(), t35 = id(), t36 = id(), t37 = id(), t38 = id();
        const uint32_t t39 = id(), t40 = id();
        emit(body, 120u, {kPtrPsbU64St, t29, acc64});                    // s+29
        emit(body, 65u, {kPtrPsbU64, t30, t29, kC0U});                   // s+30
        emit(body, 61u, {kU64, t31, t30, 2u /*Aligned*/, 8u});           // s+31
        emit(body, 171u, {kBool, t32, t31, kC0U64});                     // s+32
        emit(body, 167u, {kBool, t33, t32, t32});                        // s+33
        emit(body, 128u, {kU64, t34, t31, t23});                         // s+34
        emit(body, 128u, {kU64, t35, t34, kC0U64});                      // s+35
        emit(body, 169u, {kU64, t36, t33, t35, t4});                     // s+36
        emit(body, 120u, {kPtrPsbU32St, t37, t36});                      // s+37
        emit(body, 65u, {kPtrPsbU32, t38, t37, kC0U});                   // s+38
        emit(body, 61u, {kU32, t39, t38, 2u /*Aligned*/, 4u});           // s+39
        emit(body, 169u, {kU32, t40, t33, t39, kC0U});                   // s+40
        emit(body, 254u, {t40});                                         // s+41
        emit(body, 56u, {});                                             // s+42
    };
    emit_pt_helper(kPtFn, kC0U);
    if (s.second_mismatched_pt) emit_pt_helper(kPtFn2, kC2U);

    // Entry function (>= 20 blocks, exact 2 + 2 + 1 + 5 OpImageWrites)
    const uint32_t kLblEntry = id(), kLblBlkA = id(), kLblOddWork = id(), kLblMid = id();
    const uint32_t kLblMidArm = id(), kLblBlkB = id(), kLblPreHdr = id(), kLblHdr = id();
    const uint32_t kLblLBody = id(), kLblC0 = id(), kLblC0Dead = id(), kLblC0M = id();
    const uint32_t kLblE0 = id(), kLblC1 = id(), kLblE1 = id();
    const uint32_t kLblC2 = id(), kLblE2 = id(), kLblC3 = id(), kLblE3 = id();
    const uint32_t kLblM3 = id(), kLblM2 = id(), kLblM1 = id(), kLblM0 = id();
    const uint32_t kLblLCont = id(), kLblLMerge = id(), kLblBlkC = id(), kLblBlkD = id(), kLblExit = id();

    auto emit_iw = [&](uint32_t img_var, uint32_t cx, uint32_t cy, uint32_t cz, uint32_t val_v4) {
        const uint32_t cc = id(), im = id();
        emit(body, 80u, {kU32x3, cc, cx, cy, cz});
        emit(body, 61u, {kImg3DSto, im, img_var});
        emit(body, 99u, {im, cc, val_v4});
    };

    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLblEntry});
    const uint32_t lid_v = id(), cx = id(), cy = id(), z_half = id(), z_even = id(), z_odd = id();
    const uint32_t c_oob = id(), c_s = id(), c_loop = id();
    emit(body, 61u, {kU32x3, lid_v, kVarLid});
    emit(body, 81u, {kU32, cx, lid_v, 0u});
    emit(body, 81u, {kU32, cy, lid_v, 1u});
    emit(body, 81u, {kU32, z_half, lid_v, 2u});
    emit(body, 196u, {kU32, z_even, z_half, kC1U});   // z_half << 1
    emit(body, 128u, {kU32, z_odd, z_even, kC1U});    // z_even + 1
    emit(body, 172u, {kBool, c_oob, cx, kC10U});
    emit(body, 171u, {kBool, c_s, cy, kC0U});
    emit(body, 171u, {kBool, c_loop, z_half, kC10U});
    // Pad module cleanly above kMinWords (2048 words)
    uint32_t pad = cx;
    for (int i = 0; i < 380; i++) {
        const uint32_t np = id();
        emit(body, 128u, {kU32, np, pad, kC1U});
        pad = np;
    }
    const uint32_t ev_f = id(), ev_v4 = id();
    emit(body, 124u, {kF32, ev_f, pad});
    emit(body, 80u, {kF32x4, ev_v4, ev_f, kCF0, kCF0, kCF1});
    emit(body, 247u, {kLblExit, 0u});
    emit(body, 250u, {c_oob, kLblBlkD, kLblBlkA});

    // blkA: 2 even-Z writes + branch to dropped lbl_odd_work -> lbl_mid
    emit(body, 248u, {kLblBlkA});
    emit_iw(kVarImg0, cx, cy, z_even, ev_v4);
    emit_iw(kVarImg1, cx, cy, z_even, ev_v4);
    emit(body, 247u, {kLblMid, 0u});
    emit(body, 250u, {c_s, kLblOddWork, kLblMid});

    // lbl_odd_work (dropped by half-Z GI bypass!): calls pure kPtFn
    emit(body, 248u, {kLblOddWork});
    const uint32_t odd_pt = id();
    emit(body, 57u, {kU32, odd_pt, kPtFn, kC0U64});
    emit(body, 249u, {kLblMid});

    // lbl_mid (bypass_target_bpos): dead OpPhi carrying odd_pt -> blkB
    emit(body, 248u, {kLblMid});
    const uint32_t mid_phi = id();
    emit(body, 245u, {kU32, mid_phi, kC0U, kLblBlkA, odd_pt, kLblOddWork});
    emit(body, 247u, {kLblBlkB, 0u});
    emit(body, 250u, {c_s, kLblMidArm, kLblBlkB});

    emit(body, 248u, {kLblMidArm});
    emit(body, 249u, {kLblBlkB});

    // blkB: 2 odd-Z writes + dead initial value(s) for loop header
    emit(body, 248u, {kLblBlkB});
    const uint32_t odd_f = id(), odd_v4 = id(), dead_u_init = id(), dead_f_init = id();
    emit(body, 128u, {kU32, dead_u_init, mid_phi, kC1U});
    emit(body, 124u, {kF32, odd_f, dead_u_init});
    if (s.with_f32_phi) emit(body, 129u, {kF32, dead_f_init, odd_f, kCF1});
    emit(body, 80u, {kF32x4, odd_v4, odd_f, kCF0, kCF0, kCF1});
    emit_iw(kVarImg0, cx, cy, z_odd, odd_v4);
    emit_iw(kVarImg1, cx, cy, z_odd, odd_v4);
    emit(body, 247u, {kLblBlkC, 0u});
    emit(body, 250u, {c_loop, kLblPreHdr, kLblBlkC});

    // Preheader -> loop header (%1184)
    emit(body, 248u, {kLblPreHdr});
    emit(body, 249u, {kLblHdr});

    const uint32_t phi_dead = id(), p0 = id();
    const uint32_t phi_f32 = id(), pf0 = id();
    emit(body, 248u, {kLblHdr});
    emit(body, 245u, {kU32, phi_dead, dead_u_init, kLblPreHdr, p0, kLblLCont});
    if (s.with_f32_phi) {
        emit(body, 245u, {kF32, phi_f32, dead_f_init, kLblPreHdr, pf0, kLblLCont});
    }
    emit(body, 246u, {kLblLMerge, kLblLCont, 0u});
    emit(body, 249u, {kLblLBody});

    // Loop body: load sel_id (u32), dispatch on 0, 1, 2, 3, and >=4 (shape_other)
    emit(body, 248u, {kLblLBody});
    const uint32_t ac_sel = id(), sel_id = id(), ne0 = id();
    emit(body, 65u, {kPtrUniU32, ac_sel, kVarPtUbo, kC1U});
    emit(body, 61u, {kU32, sel_id, ac_sel});
    emit(body, 171u, {kBool, ne0, sel_id, kC0U});
    emit(body, 247u, {kLblM0, 0u});
    emit(body, 250u, {ne0, kLblE0, kLblC0});

    const uint32_t pc0_f = id();
    emit(body, 248u, {kLblC0});
    if (s.with_f32_phi) {
        // Thread phi_f32 through a dead-when-ne0==false arm so phi_f32 is syntactically live in backward
        // liveness while still semantically overwritten for every u32 value of sel_id!
        emit(body, 247u, {kLblC0M, 0u});
        emit(body, 250u, {ne0, kLblC0Dead, kLblC0M});
        emit(body, 248u, {kLblC0Dead});
        emit(body, 249u, {kLblC0M});
        emit(body, 248u, {kLblC0M});
        emit(body, 245u, {kF32, pc0_f, kCF0, kLblC0, phi_f32, kLblC0Dead});
    }
    emit(body, 249u, {kLblM0});

    emit(body, 248u, {kLblE0});
    const uint32_t ne1 = id();
    emit(body, 171u, {kBool, ne1, sel_id, kC1U});
    emit(body, 247u, {kLblM1, 0u});
    emit(body, 250u, {ne1, kLblE1, kLblC1});

    emit(body, 248u, {kLblC1});
    emit(body, 249u, {kLblM1});

    emit(body, 248u, {kLblE1});
    const uint32_t ne2 = id();
    emit(body, 171u, {kBool, ne2, sel_id, kC2U});
    emit(body, 247u, {kLblM2, 0u});
    emit(body, 250u, {ne2, kLblE2, kLblC2});

    emit(body, 248u, {kLblC2});
    emit(body, 249u, {kLblM2});

    emit(body, 248u, {kLblE2});
    const uint32_t ne3 = id();
    emit(body, 171u, {kBool, ne3, sel_id, kC3U});
    emit(body, 247u, {kLblM3, 0u});
    emit(body, 250u, {ne3, kLblE3, kLblC3});

    emit(body, 248u, {kLblC3});
    emit(body, 249u, {kLblM3});

    emit(body, 248u, {kLblE3});
    uint32_t e3_val = kC14U;
    if (s.leak_on_shape_other) {
        e3_val = id();
        emit(body, 128u, {kU32, e3_val, phi_dead, kC1U});   // leaks phi_dead when sel_id >= 4!
    }
    emit(body, 249u, {kLblM3});

    const uint32_t p3 = id(), p2 = id(), p1 = id();
    const uint32_t pf3 = id(), pf2 = id(), pf1 = id();
    emit(body, 248u, {kLblM3});
    emit(body, 245u, {kU32, p3, kC13U, kLblC3, e3_val, kLblE3});
    if (s.with_f32_phi) emit(body, 245u, {kF32, pf3, kCF0, kLblC3, kCF1, kLblE3});
    emit(body, 249u, {kLblM2});

    emit(body, 248u, {kLblM2});
    emit(body, 245u, {kU32, p2, kC12U, kLblC2, p3, kLblM3});
    if (s.with_f32_phi) emit(body, 245u, {kF32, pf2, kCF0, kLblC2, pf3, kLblM3});
    emit(body, 249u, {kLblM1});

    emit(body, 248u, {kLblM1});
    emit(body, 245u, {kU32, p1, kC11U, kLblC1, p2, kLblM2});
    if (s.with_f32_phi) emit(body, 245u, {kF32, pf1, kCF0, kLblC1, pf2, kLblM2});
    emit(body, 249u, {kLblM0});

    emit(body, 248u, {kLblM0});
    emit(body, 245u, {kU32, p0, kC10U, s.with_f32_phi ? kLblC0M : kLblC0, p1, kLblM1});
    if (s.with_f32_phi) emit(body, 245u, {kF32, pf0, pc0_f, kLblC0M, pf1, kLblM1});
    emit(body, 249u, {kLblLCont});

    emit(body, 248u, {kLblLCont});
    emit(body, 250u, {kCFalse, kLblHdr, kLblLMerge});

    emit(body, 248u, {kLblLMerge});
    emit(body, 249u, {kLblBlkC});

    // blkC: 1 write to img2 at z_half using loop results
    emit(body, 248u, {kLblBlkC});
    const uint32_t m_phi = id(), mf_phi = id(), m_f = id(), m_v4 = id();
    emit(body, 245u, {kU32, m_phi, kC0U, kLblBlkB, p0, kLblLMerge});
    if (s.with_f32_phi) emit(body, 245u, {kF32, mf_phi, kCF0, kLblBlkB, pf0, kLblLMerge});
    emit(body, 124u, {kF32, m_f, m_phi});
    emit(body, 80u, {kF32x4, m_v4, m_f, s.with_f32_phi ? mf_phi : kCF0, kCF0, kCF1});
    emit_iw(kVarImg2, cx, cy, z_half, m_v4);
    emit(body, 249u, {kLblExit});

    // blkD: 5 early-out writes (img0/1 at z_even, img0/1 at z_odd, img2 at z_half)
    emit(body, 248u, {kLblBlkD});
    emit_iw(kVarImg0, cx, cy, z_even, kCZeroV4);
    emit_iw(kVarImg1, cx, cy, z_even, kCZeroV4);
    emit_iw(kVarImg0, cx, cy, z_odd, kCZeroV4);
    emit_iw(kVarImg1, cx, cy, z_odd, kCZeroV4);
    emit_iw(kVarImg2, cx, cy, z_half, kCZeroV4);
    emit(body, 249u, {kLblExit});

    emit(body, 248u, {kLblExit});
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});      // Shader
    emit(b, 17u, {11u});     // Int64
    emit(b, 17u, {5347u});   // PhysicalStorageBufferAddresses
    if (s.version < 0x00010500u) emit_str(b, 10u, {}, "SPV_KHR_physical_storage_buffer");
    emit(b, 14u, {5348u /*PhysicalStorageBuffer64*/, 1u});
    Words iface = {kVarLid};
    if (s.version >= 0x00010400u) {
        iface.push_back(kVarPtUbo);
        iface.push_back(kVarImg0);
        iface.push_back(kVarImg1);
        iface.push_back(kVarImg2);
    }
    emit_str(b, 15u, {5u, kEntry}, "main", iface);
    emit(b, 16u, {kEntry, 17u, 8u, 4u, 4u});

    emit(b, 71u, {kPtUboSt, 2u});
    emit(b, 72u, {kPtUboSt, 0u, 35u, 0u});
    emit(b, 72u, {kPtUboSt, 1u, 35u, 8u});
    if (s.second_mismatched_pt) emit(b, 72u, {kPtUboSt, 2u, 35u, 16u});
    emit(b, 71u, {kPsbU64St, 2u});
    emit(b, 72u, {kPsbU64St, 0u, 35u, 0u});
    emit(b, 71u, {kPsbU32St, 2u});
    emit(b, 72u, {kPsbU32St, 0u, 35u, 0u});
    emit(b, 71u, {kVarLid, 11u, 27u});
    emit(b, 71u, {kVarPtUbo, 34u, 0u});
    emit(b, 71u, {kVarPtUbo, 33u, 0u});
    emit(b, 71u, {kVarImg0, 34u, 0u});
    emit(b, 71u, {kVarImg0, 33u, 1u});
    emit(b, 71u, {kVarImg1, 34u, 0u});
    emit(b, 71u, {kVarImg1, 33u, 2u});
    emit(b, 71u, {kVarImg2, 34u, 0u});
    emit(b, 71u, {kVarImg2, 33u, 3u});

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 21u, {kU64, 64u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x2, kU32, 2u});
    emit(b, 23u, {kU32x3, kU32, 3u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 33u, {kFnPt, kU32, kU64});
    if (s.second_mismatched_pt) emit(b, 30u, {kPtUboSt, kU64, kU32, kU64});
    else emit(b, 30u, {kPtUboSt, kU64, kU32});
    emit(b, 32u, {kPtrUniPtSt, 2u, kPtUboSt});
    emit(b, 32u, {kPtrUniU64, 2u, kU64});
    emit(b, 32u, {kPtrUniU32, 2u, kU32});
    emit(b, 30u, {kPsbU64St, kU64});
    emit(b, 32u, {kPtrPsbU64St, 5349u, kPsbU64St});
    emit(b, 32u, {kPtrPsbU64, 5349u, kU64});
    emit(b, 30u, {kPsbU32St, kU32});
    emit(b, 32u, {kPtrPsbU32St, 5349u, kPsbU32St});
    emit(b, 32u, {kPtrPsbU32, 5349u, kU32});
    emit(b, 32u, {kPtrInU3, 1u, kU32x3});
    emit(b, 25u, {kImg3DSto, kF32, 2u, 0u, 0u, 0u, 2u, 1u});
    emit(b, 32u, {kPtrUniSto, 0u, kImg3DSto});

    emit(b, 42u, {kBool, kCFalse});
    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC1U, 1u});
    emit(b, 43u, {kU32, kC2U, 2u});
    emit(b, 43u, {kU32, kC3U, 3u});
    emit(b, 43u, {kU32, kC10U, 10u});
    emit(b, 43u, {kU32, kC11U, 11u});
    emit(b, 43u, {kU32, kC12U, 12u});
    emit(b, 43u, {kU32, kC13U, 13u});
    emit(b, 43u, {kU32, kC14U, 14u});
    emit(b, 43u, {kU64, kC0U64, 0u, 0u});
    emit(b, 43u, {kU64, kC0xFFF64, 0xFFFu, 0u});
    emit(b, 43u, {kU64, kCAlign8, 0xFFFFFFF8u, 0xFFFFFFFFu});
    emit(b, 43u, {kF32, kCF0, fbits(0.0f)});
    emit(b, 43u, {kF32, kCF1, fbits(1.0f)});
    emit(b, 44u, {kF32x4, kCZeroV4, kCF0, kCF0, kCF0, kCF0});

    emit(b, 59u, {kPtrInU3, kVarLid, 1u});
    emit(b, 59u, {kPtrUniPtSt, kVarPtUbo, 2u});
    emit(b, 59u, {kPtrUniSto, kVarImg0, 0u});
    emit(b, 59u, {kPtrUniSto, kVarImg1, 0u});
    emit(b, 59u, {kPtrUniSto, kVarImg2, 0u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id, s.version);
}

// ============================================================================
// 9. spirv_shadow_pcf_opt.h: Target 1B Box 3x3 Shadow PCF FS
// ============================================================================
Words build_box_3x3_pcf_module() {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kF32x2 = id(), kF32x4 = id(), kFnVoid = id();
    const uint32_t kArrF16 = id(), kUboSt = id(), kPtrUniSt = id(), kPtrUniF = id();
    const uint32_t kImg2DDepth = id(), kSamp2DDepth = id(), kPtrUniTex = id();
    const uint32_t kPtrOutF4 = id(), kPtrOutF = id();
    const uint32_t kVarUbo = id(), kVarTex = id(), kVarOut = id();

    uint32_t kCU[12]{};
    for (int i = 0; i < 12; i++) kCU[i] = id();
    const uint32_t kC16U = id();
    const uint32_t kCF1 = id(), kCFNegInv9 = id(), kCFPosD = id(), kCFNegD = id();
    const uint32_t kEntry = id(), kLblMain = id();

    Words body;
    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLblMain});

    auto ld_u = [&](uint32_t idx_c) {
        const uint32_t ac = id(), v = id();
        emit(body, 65u, {kPtrUniF, ac, kVarUbo, kCU[0], idx_c});
        emit(body, 61u, {kF32, v, ac});
        return v;
    };
    const uint32_t u_c = ld_u(kCU[0]), v_c = ld_u(kCU[1]), w = ld_u(kCU[2]);
    const uint32_t inv_w = ld_u(kCU[3]), dref = ld_u(kCU[4]);
    const uint32_t fade_a = ld_u(kCU[5]), fade_b = ld_u(kCU[6]);
    const uint32_t wt_a = ld_u(kCU[7]), wt_b = ld_u(kCU[8]);

    // 3x3 grid coordinates: (u_c +- w*d) * inv_w, (v_c +- w*d) * inv_w
    const uint32_t um = id(), up = id(), vm = id(), vp = id();
    emit(body, 12u, {kF32, um, kGlsl, 50u /*Fma*/, w, kCFNegD, u_c});
    emit(body, 12u, {kF32, up, kGlsl, 50u /*Fma*/, w, kCFPosD, u_c});
    emit(body, 12u, {kF32, vm, kGlsl, 50u /*Fma*/, w, kCFNegD, v_c});
    emit(body, 12u, {kF32, vp, kGlsl, 50u /*Fma*/, w, kCFPosD, v_c});
    uint32_t ux[3]{}, vy[3]{};
    const uint32_t unums[3] = {um, u_c, up};
    const uint32_t vnums[3] = {vm, v_c, vp};
    for (int k = 0; k < 3; k++) {
        ux[k] = id();
        vy[k] = id();
        emit(body, 133u, {kF32, ux[k], unums[k], inv_w});
        emit(body, 133u, {kF32, vy[k], vnums[k], inv_w});
    }

    // 9 OpImageSampleDrefImplicitLod taps
    uint32_t taps[9]{};
    for (int j = 0; j < 3; j++) {
        for (int i = 0; i < 3; i++) {
            const uint32_t cc = id(), ld = id(), s = id();
            emit(body, 80u, {kF32x2, cc, ux[i], vy[j]});
            emit(body, 61u, {kSamp2DDepth, ld, kVarTex});
            emit(body, 89u, {kF32, s, ld, cc, dref});
            taps[j * 3 + i] = s;
        }
    }

    // 8-OpFAdd sum -> sum9
    uint32_t sum9 = taps[0];
    for (int k = 1; k < 9; k++) {
        const uint32_t ns = id();
        emit(body, 129u, {kF32, ns, sum9, taps[k]});
        sum9 = ns;
    }

    const uint32_t inv_shadow = id(), neg_inv = id();
    emit(body, 12u, {kF32, inv_shadow, kGlsl, 50u /*Fma*/, sum9, kCFNegInv9, kCF1});
    emit(body, 127u, {kF32, neg_inv, inv_shadow});   // OpFNegate

    // Common fade weight fade_w = fade_a * fade_b feeding both output blends
    const uint32_t fade_w = id(), wa = id(), wb = id(), out_a = id(), out_b = id();
    emit(body, 133u, {kF32, fade_w, fade_a, fade_b});
    emit(body, 133u, {kF32, wa, fade_w, wt_a});
    emit(body, 133u, {kF32, wb, fade_w, wt_b});
    emit(body, 12u, {kF32, out_a, kGlsl, 50u /*Fma*/, wa, neg_inv, kCF1});
    emit(body, 12u, {kF32, out_b, kGlsl, 50u /*Fma*/, wb, neg_inv, kCF1});

    const uint32_t oa0 = id(), oa1 = id();
    emit(body, 65u, {kPtrOutF, oa0, kVarOut, kCU[0]});
    emit(body, 62u, {oa0, out_a});
    emit(body, 65u, {kPtrOutF, oa1, kVarOut, kCU[1]});
    emit(body, 62u, {oa1, out_b});
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {4u, kEntry}, "main", {kVarOut, kVarUbo, kVarTex});
    emit(b, 16u, {kEntry, 7u});

    emit(b, 71u, {kArrF16, 6u, 16u});
    emit(b, 71u, {kUboSt, 2u});
    emit(b, 72u, {kUboSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarUbo, 34u, 0u});
    emit(b, 71u, {kVarUbo, 33u, 0u});
    emit(b, 71u, {kVarTex, 34u, 0u});
    emit(b, 71u, {kVarTex, 33u, 1u});
    emit(b, 71u, {kVarOut, 30u, 0u});

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kF32x2, kF32, 2u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kU32, kC16U, 16u});
    emit(b, 28u, {kArrF16, kF32, kC16U});
    emit(b, 30u, {kUboSt, kArrF16});
    emit(b, 32u, {kPtrUniSt, 2u, kUboSt});
    emit(b, 32u, {kPtrUniF, 2u, kF32});
    emit(b, 25u, {kImg2DDepth, kF32, 1u /*2D*/, 1u /*Depth*/, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp2DDepth, kImg2DDepth});
    emit(b, 32u, {kPtrUniTex, 0u, kSamp2DDepth});
    emit(b, 32u, {kPtrOutF4, 3u, kF32x4});
    emit(b, 32u, {kPtrOutF, 3u, kF32});

    for (uint32_t i = 0; i < 12u; i++) emit(b, 43u, {kU32, kCU[i], i});
    emit(b, 43u, {kF32, kCF1, fbits(1.0f)});
    emit(b, 43u, {kF32, kCFNegInv9, fbits(-1.0f / 9.0f)});
    emit(b, 43u, {kF32, kCFPosD, fbits(0.01f)});
    emit(b, 43u, {kF32, kCFNegD, fbits(-0.01f)});

    emit(b, 59u, {kPtrUniSt, kVarUbo, 2u});
    emit(b, 59u, {kPtrUniTex, kVarTex, 0u});
    emit(b, 59u, {kPtrOutF4, kVarOut, 3u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id);
}

}   // namespace

TEST_CASE("all 5 SPIR-V passes reject null, bad magic, truncated, and trivial non-matching modules") {
    const Words bad_magic = {0xDEADBEEFu, 0x00010500u, 0u, 16u, 0u};
    const Words trivial_cs = build_trivial_shader(5u, 8u, 8u, 1u);
    const Words trivial_fs = build_trivial_shader(4u);
    verify_valid_module(trivial_cs);
    verify_valid_module(trivial_fs);

    Words out;
    CHECK_FALSE(spirv_fog_raymarch::optimize(nullptr, 0u, out));
    CHECK_FALSE(spirv_fog_raymarch::optimize(bad_magic.data(), bad_magic.size(), out));
    CHECK_FALSE(spirv_fog_raymarch::optimize(trivial_cs.data(), trivial_cs.size(), out));
    CHECK_FALSE(spirv_fog_raymarch::optimize(trivial_fs.data(), trivial_fs.size(), out));

    CHECK_FALSE(spirv_fog_temporal::rewrite(nullptr, 0u, 2u, out));
    CHECK_FALSE(spirv_fog_temporal::rewrite(trivial_cs.data(), trivial_cs.size(), 1u, out));
    CHECK_FALSE(spirv_fog_temporal::rewrite(trivial_cs.data(), trivial_cs.size(), 3u, out));
    CHECK_FALSE(spirv_fog_temporal::rewrite(trivial_cs.data(), trivial_cs.size(), 0u, out, nullptr, false));
    CHECK_FALSE(spirv_fog_temporal::rewrite(trivial_cs.data(), trivial_cs.size(), 2u, out));

    CHECK_FALSE(spirv_froxel_gi_opt::optimize(nullptr, 0u, out));
    CHECK_FALSE(spirv_froxel_gi_opt::optimize(bad_magic.data(), bad_magic.size(), out));
    CHECK_FALSE(spirv_froxel_gi_opt::optimize(trivial_cs.data(), trivial_cs.size(), out));

    CHECK_FALSE(spirv_shadow_pcf_opt::optimize(nullptr, 0u, out));
    CHECK_FALSE(spirv_shadow_pcf_opt::optimize(bad_magic.data(), bad_magic.size(), out));
    CHECK_FALSE(spirv_shadow_pcf_opt::optimize(trivial_cs.data(), trivial_cs.size(), out));
    CHECK_FALSE(spirv_shadow_pcf_opt::optimize(trivial_fs.data(), trivial_fs.size(), out));

    CHECK_FALSE(spirv_misc_gpu_opt::optimize(nullptr, 0u, out));
    CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad_magic.data(), bad_magic.size(), out));
    CHECK_FALSE(spirv_misc_gpu_opt::optimize(trivial_cs.data(), trivial_cs.size(), out));
    CHECK_FALSE(spirv_misc_gpu_opt::optimize(trivial_fs.data(), trivial_fs.size(), out));
}

TEST_CASE("spirv_misc_gpu_opt Target 2A: SH cubemap LDS reduction uses SubgroupId and enforces C2/C3/C6/C17") {
    const Words src = build_sh_lds_module({});
    verify_valid_module(src);

    Words out;
    spirv_misc_gpu_opt::Report rep{};
    REQUIRE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out, &rep));
    CHECK(rep.sh_lds_reduced);
    CHECK(rep.sh_atomics_reduced == 4u);
    CHECK(count_op(out, 224u) >= 1u);
    // C2: must load BuiltIn SubgroupId (40) instead of linear_lid >> 5 (OpShiftRightLogical 194).
    const Words sg_ids = builtin_vars_of(out, 40u);
    REQUIRE(sg_ids.size() == 1u);
    CHECK(count_op(out, 194u) == 0u);
    bool loaded_subg_id = false;
    for (const auto& in : parse_spv(out)) {
        if (in.op == 61u && in.args.size() >= 3u && in.args[2] == sg_ids[0]) loaded_subg_id = true;
    }
    CHECK(loaded_subg_id);
    verify_valid_module(out);

    // C2: pre-existing BuiltIn SubgroupId must be reused (no duplicate BuiltIn 40).
    {
        ShLdsSpec s;
        s.include_subg_id_var = true;
        const Words src2 = build_sh_lds_module(s);
        verify_valid_module(src2);
        Words out2;
        spirv_misc_gpu_opt::Report rep2{};
        REQUIRE(spirv_misc_gpu_opt::optimize(src2.data(), src2.size(), out2, &rep2));
        CHECK(rep2.sh_lds_reduced);
        CHECK(builtin_vars_of(out2, 40u).size() == 1u);
        verify_valid_module(out2);
    }

    // C17: SPIR-V 1.3 must list SubgroupId (Input) in OpEntryPoint, NOT Workgroup wg_sum.
    {
        ShLdsSpec s;
        s.version = 0x00010300u;
        const Words src13 = build_sh_lds_module(s);
        verify_valid_module(src13);
        Words out13;
        spirv_misc_gpu_opt::Report rep13{};
        REQUIRE(spirv_misc_gpu_opt::optimize(src13.data(), src13.size(), out13, &rep13));
        CHECK(rep13.sh_lds_reduced);
        const Words ep_if = entry_iface(out13);
        const Words sg13 = builtin_vars_of(out13, 40u);
        REQUIRE(sg13.size() == 1u);
        CHECK(std::find(ep_if.begin(), ep_if.end(), sg13[0]) != ep_if.end());
        for (uint32_t vid : ep_if) CHECK(var_storage_class(out13, vid) != 4u);
        verify_valid_module(out13);
    }

    // C3: allow_32lane_subg=false or max_32lane_invocations < 256 MUST skip Target 2A cleanly.
    {
        Words out_no32;
        spirv_misc_gpu_opt::Options opts{};
        opts.allow_32lane_subg = false;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out_no32, nullptr, opts));

        opts.allow_32lane_subg = true;
        opts.max_32lane_invocations = 128u;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out_no32, nullptr, opts));

        opts.max_32lane_invocations = 256u;
        CHECK(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out_no32, nullptr, opts));
    }

    // C2: missing explicit GroupNonUniform (61) capability MUST be rejected.
    {
        ShLdsSpec s;
        s.include_group_nonuniform_cap = false;
        const Words bad = build_sh_lds_module(s);
        verify_valid_module(bad);
        Words out2;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad.data(), bad.size(), out2));
    }

    // C6: in-order OpReturn AND out-of-order late OpReturn branched to before blk_elect MUST be rejected.
    for (bool late : {false, true}) {
        ShLdsSpec s;
        if (late) s.late_return_branch_before_elect = true;
        else s.early_return_before_elect = true;
        const Words bad = build_sh_lds_module(s);
        verify_valid_module(bad);
        Words out2;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad.data(), bad.size(), out2));
    }

    // An OpUnreachable arm before blk_elect (an indirect branch's "none of its targets") is no exit: still rewritten.
    {
        ShLdsSpec s;
        s.early_return_before_elect = true;
        s.early_exit_op = 255u;
        const Words src255 = build_sh_lds_module(s);
        verify_valid_module(src255);
        Words out255;
        spirv_misc_gpu_opt::Report rep255{};
        REQUIRE(spirv_misc_gpu_opt::optimize(src255.data(), src255.size(), out255, &rep255));
        CHECK(rep255.sh_lds_reduced);
        verify_valid_module(out255);
    }

    // Wrong LocalSize, missing cubemap, existing Workgroup variable MUST be rejected.
    {
        ShLdsSpec s;
        s.wg_x = 8u;
        s.wg_y = 8u;
        const Words bad = build_sh_lds_module(s);
        verify_valid_module(bad);
        Words out2;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad.data(), bad.size(), out2));
    }
    {
        ShLdsSpec s;
        s.include_cube_tex = false;
        const Words bad = build_sh_lds_module(s);
        verify_valid_module(bad);
        Words out2;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad.data(), bad.size(), out2));
    }
    {
        ShLdsSpec s;
        s.existing_workgroup_var = true;
        const Words bad = build_sh_lds_module(s);
        verify_valid_module(bad);
        Words out2;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad.data(), bad.size(), out2));
    }
}

TEST_CASE("spirv_misc_gpu_opt Target 2B: fog composite w-reuse, achromatic Exp2, sqrt fold, and C5 guards") {
    // Positive: exercises w-reuse, achromatic Exp2 in both %104 & %106, AND in-fw2 + post-fw2 sqrt folds.
    {
        const Words src = build_fog_comp_module({});
        verify_valid_module(src);
        Words out;
        spirv_misc_gpu_opt::Report rep{};
        REQUIRE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out, &rep));
        CHECK(rep.fog_comp_matched);
        CHECK(rep.fog_w_reused);
        CHECK(rep.fog_achrom_blocks == 2u);
        CHECK(rep.fog_sqrt_folded == 2u);
        verify_valid_module(out);
    }

    // C5: sqrt_fold pattern overlapping exps106[0] and exps106[2] must NOT delete mul_id referenced by achromatic branch.
    {
        FogCompSpec s;
        s.sqrt_on_exps106 = true;
        const Words src = build_fog_comp_module(s);
        verify_valid_module(src);
        Words out;
        spirv_misc_gpu_opt::Report rep{};
        REQUIRE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out, &rep));
        CHECK(rep.fog_comp_matched);
        CHECK(rep.fog_achrom_blocks == 2u);
        CHECK(rep.fog_sqrt_folded == 2u);
        verify_valid_module(out);
    }

    // C5: fw2 NOT terminating in OpBranch lbl_merge2 MUST be rejected.
    {
        FogCompSpec s;
        s.bad_fw2_term = true;
        const Words bad = build_fog_comp_module(s);
        verify_valid_module(bad);
        Words out;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad.data(), bad.size(), out));
    }

    // C5: w2_slice intermediate escaping to downstream OpPhi in lbl_merge2 MUST be rejected.
    {
        FogCompSpec s;
        s.w2_slice_escapes = true;
        const Words bad = build_fog_comp_module(s);
        verify_valid_module(bad);
        Words out;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(bad.data(), bad.size(), out));
    }
}

TEST_CASE("spirv_misc_gpu_opt Target 3A: SMAA Pass 1 ballot-sum replacement, FTZ, inline, CSE, and C3 limit") {
    const Words src = build_smaa_pass1_module(8u, 8u, 1u);
    verify_valid_module(src);

    Words out;
    spirv_misc_gpu_opt::Report rep{};
    REQUIRE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out, &rep));
    CHECK(rep.smaa_matched);
    CHECK(rep.smaa_ballot_sum_replaced);
    CHECK(rep.smaa_ftz_flipped);
    CHECK(rep.smaa_dontinline_cleared == 1u);
    CHECK(rep.smaa_image_queries_cse == 2u);
    CHECK(count_op(out, 335u) == 1u);   // OpGroupNonUniformAny
    CHECK(count_op(out, 349u) == 1u);   // OpGroupNonUniformIAdd
    CHECK(count_op(out, 337u) == 0u);   // 32x OpGroupNonUniformBroadcast removed
    verify_valid_module(out);

    // C3: wg_x * wg_y * wg_z > max_32lane_invocations MUST reject Target 3A.
    {
        Words out2;
        spirv_misc_gpu_opt::Options opts{};
        opts.max_32lane_invocations = 32u;
        CHECK_FALSE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out2, nullptr, opts));

        opts.max_32lane_invocations = 64u;
        CHECK(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out2, nullptr, opts));
    }
}

TEST_CASE("spirv_misc_gpu_opt Target 3B: Fluid PDE ripple guard and ImageQuery CSE") {
    const Words src = build_fluid_pde_module();
    verify_valid_module(src);

    Words out;
    spirv_misc_gpu_opt::Report rep{};
    REQUIRE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out, &rep));
    CHECK(rep.fluid_pde_matched);
    CHECK(rep.fluid_ripple_insns_guarded >= 15u);
    CHECK(rep.fluid_image_queries_cse == 2u);
    verify_valid_module(out);
}

TEST_CASE("spirv_misc_gpu_opt Target 3C: 2D Wind tile AABB fast-reject, Sqrt/RSqrt fold, and CSE") {
    const Words src = build_wind_wake_module();
    verify_valid_module(src);

    Words out;
    spirv_misc_gpu_opt::Report rep{};
    REQUIRE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out, &rep));
    CHECK(rep.wind_matched);
    CHECK(rep.wind_loops_tiled == 1u);
    CHECK(rep.wind_sqrt_rsqrt_folded == 1u);
    CHECK(rep.wind_image_queries_cse == 1u);
    verify_valid_module(out);
}

TEST_CASE("spirv_fog_raymarch: LDS dz hoist, sentinel break, achromatic Exp2, cont_lbl OpPhi, C6 & C17") {
    // Full positive rewrite (with guard stripped, sentinel, and achromatic Exp2)
    {
        const Words src = build_fog_raymarch_module({});
        verify_valid_module(src);
        Words out;
        spirv_fog_raymarch::Report rep{};
        REQUIRE(spirv_fog_raymarch::optimize(src.data(), src.size(), out,
                                             spirv_fog_raymarch::kDefaultSentinelThreshBits, &rep));
        CHECK(rep.guard_stripped);
        CHECK(rep.dz_hoisted);
        CHECK(rep.sentinel_added);
        CHECK(rep.achromatic_exp2);
        CHECK(count_op(out, 224u) >= 1u);
        verify_valid_module(out);
    }

    // C6: cont_lbl OpPhi predecessor rewrite across all 3 combinations (sentinel-only, achrom-only, both).
    for (int mode = 0; mode < 3; mode++) {
        FogRaymarchSpec s;
        s.with_guard = false;
        s.with_cont_phi = true;
        s.with_achrom = (mode != 0);
        const uint32_t thresh = (mode == 1) ? 0u : spirv_fog_raymarch::kDefaultSentinelThreshBits;
        const Words src = build_fog_raymarch_module(s);
        verify_valid_module(src);
        Words out;
        spirv_fog_raymarch::Report rep{};
        REQUIRE(spirv_fog_raymarch::optimize(src.data(), src.size(), out, thresh, &rep));
        CHECK(rep.dz_hoisted);
        CHECK(rep.sentinel_added == (thresh != 0u));
        CHECK(rep.achromatic_exp2 == s.with_achrom);
        verify_valid_module(out);
    }

    // C6: out-of-order late OpReturn branched to before lim_z_blk MUST be rejected.
    {
        FogRaymarchSpec s;
        s.late_return_before_limz = true;
        const Words bad = build_fog_raymarch_module(s);
        verify_valid_module(bad);
        Words out;
        CHECK_FALSE(spirv_fog_raymarch::optimize(bad.data(), bad.size(), out));
    }

    // C17: SPIR-V 1.3 MUST NOT append Workgroup id_wg_dz to OpEntryPoint interface.
    {
        FogRaymarchSpec s;
        s.version = 0x00010300u;
        const Words src13 = build_fog_raymarch_module(s);
        verify_valid_module(src13);
        Words out13;
        REQUIRE(spirv_fog_raymarch::optimize(src13.data(), src13.size(), out13));
        for (uint32_t vid : entry_iface(out13)) CHECK(var_storage_class(out13, vid) != 4u);
        verify_valid_module(out13);
    }
}

TEST_CASE("spirv_fog_temporal: period=4 reprojection, depth sentinel, C8 literal preservation, and C16 cleanup") {
    const Words src = build_fog_temporal_module();
    verify_valid_module(src);

    Words out;
    spirv_fog_temporal::Report rep{};
    REQUIRE(spirv_fog_temporal::rewrite(src.data(), src.size(), 4u, out, &rep, true));
    CHECK(rep.period == 4u);
    CHECK(rep.depth_sentinel_emitted);
    CHECK(rep.reproj_insns_cloned > 0u);
    CHECK(rep.weights_rescaled == 2u);
    // C8: cloned OpVectorShuffle MUST preserve its 0xFFFFFFFFu undef component literal intact!
    size_t shuf_with_undef = 0;
    for (const auto& in : parse_spv(out)) {
        if (in.op == 79u && in.args.size() == 8u && in.args[7] == 0xFFFFFFFFu) shuf_with_undef++;
    }
    CHECK(shuf_with_undef == 2u);
    // C16: unused kDepthValidMinF32Bits (0xB727C5ACu) constant must not be emitted.
    bool has_unused_valid_min = false;
    for (const auto& in : parse_spv(out)) {
        if (in.op == 43u && in.args.size() >= 3u && in.args[2] == 0xB727C5ACu) has_unused_valid_min = true;
    }
    CHECK_FALSE(has_unused_valid_min);
    verify_valid_module(out);

    // Integer texture and storage-image variants (translator's is_integer) MUST be rejected so we never
    // emit float OpImageSampleExplicitLod / OpImageWrite on integer images (VUID-VkShaderModuleCreateInfo-pCode-08737).
    for (int tex_i = 0; tex_i < 3; tex_i++) {
        FogTemporalSpec s{};
        s.int_tex_idx = tex_i;
        const Words bad = build_fog_temporal_module(s);
        verify_valid_module(bad);
        Words out_bad;
        CHECK_FALSE(spirv_fog_temporal::rewrite(bad.data(), bad.size(), 4u, out_bad, nullptr, true));
        CHECK_FALSE(spirv_fog_temporal::rewrite(bad.data(), bad.size(), 0u, out_bad, nullptr, true));
    }
    for (int img_i = 0; img_i < 3; img_i++) {
        FogTemporalSpec s{};
        s.int_img_idx = img_i;
        const Words bad = build_fog_temporal_module(s);
        verify_valid_module(bad);
        Words out_bad;
        CHECK_FALSE(spirv_fog_temporal::rewrite(bad.data(), bad.size(), 4u, out_bad, nullptr, true));
        CHECK_FALSE(spirv_fog_temporal::rewrite(bad.data(), bad.size(), 0u, out_bad, nullptr, true));
    }

    // Only programs whose dispatches populate c0[3] frame_id are eligible (never unkeyed lookalikes like 0a55781f46174010).
    const auto tbl = lsvk::game_shaders::parse("fog-temporal 1122334455667788\n");
    CHECK(spirv_fog_temporal::program_eligible(0x1122334455667788ull, tbl));
    CHECK_FALSE(spirv_fog_temporal::program_eligible(0x0a55781f46174010ull, tbl));
    CHECK_FALSE(spirv_fog_temporal::program_eligible(0ull, tbl));
}

TEST_CASE("spirv_froxel_gi_opt: 4 KB page cache, half-Z GI DCE, and C9/C17 soundness guards") {
    // Positive: Part A + Part B
    {
        const Words src = build_froxel_gi_module({});
        verify_valid_module(src);
        Words out;
        spirv_froxel_gi_opt::Report rep{};
        REQUIRE(spirv_froxel_gi_opt::optimize(src.data(), src.size(), out, true, &rep));
        CHECK(rep.page_cache_added);
        CHECK(rep.pt_helpers_cached == 1u);
        CHECK(rep.half_z_gi_applied);
        CHECK(rep.dead_blocks_removed >= 1u);
        CHECK(rep.dead_pt_calls_removed >= 1u);
        verify_valid_module(out);
    }

    // C9: non-u32 OpPhi in bHdr referencing dropped slice MUST NOT be severed with u32(0).
    {
        FroxelGiSpec s;
        s.with_f32_phi = true;
        const Words src = build_froxel_gi_module(s);
        verify_valid_module(src);
        Words out;
        spirv_froxel_gi_opt::Report rep{};
        REQUIRE(spirv_froxel_gi_opt::optimize(src.data(), src.size(), out, true, &rep));
        CHECK(rep.page_cache_added);
        CHECK_FALSE(rep.half_z_gi_applied);
        verify_valid_module(out);
    }

    // C9: out-of-range sel_id >= 4 (shape_other) leaking phi_dead MUST reject half-Z GI bypass.
    {
        FroxelGiSpec s;
        s.leak_on_shape_other = true;
        const Words src = build_froxel_gi_module(s);
        verify_valid_module(src);
        Words out;
        spirv_froxel_gi_opt::Report rep{};
        REQUIRE(spirv_froxel_gi_opt::optimize(src.data(), src.size(), out, true, &rep));
        CHECK(rep.page_cache_added);
        CHECK_FALSE(rep.half_z_gi_applied);
        verify_valid_module(out);
    }

    // C17: SPIR-V 1.3 MUST NOT append Private cache variables to OpEntryPoint interface.
    {
        FroxelGiSpec s;
        s.version = 0x00010300u;
        const Words src13 = build_froxel_gi_module(s);
        verify_valid_module(src13);
        Words out13;
        spirv_froxel_gi_opt::Report rep13{};
        REQUIRE(spirv_froxel_gi_opt::optimize(src13.data(), src13.size(), out13, true, &rep13));
        CHECK(rep13.page_cache_added);
        for (uint32_t vid : entry_iface(out13)) CHECK(var_storage_class(out13, vid) != 6u);
        verify_valid_module(out13);
    }
}

TEST_CASE("spirv_shadow_pcf_opt Target 1B: box 3x3 PCF early-out uses OpFOrdEqual (C16)") {
    const Words src = build_box_3x3_pcf_module();
    verify_valid_module(src);

    Words out;
    spirv_shadow_pcf_opt::Report rep{};
    REQUIRE(spirv_shadow_pcf_opt::optimize(src.data(), src.size(), out, &rep));
    CHECK(rep.box_pcf_matched);
    CHECK(rep.box_fade_early_out);
    CHECK(rep.box_4corner_pcf);
    // C16: fade_w early-out must use OpFOrdEqual (180), leaving only s4 <= 0.0 as OpFOrdLessThanEqual (188).
    CHECK(count_op(out, 180u) == 1u);
    CHECK(count_op(out, 188u) == 1u);
    verify_valid_module(out);
}

// ============================================================================
// 10. Lightweight SPIR-V Interpreter + Functional Equivalence / CSM / Tag Tests
// ============================================================================
namespace {

struct SpvVal {
    std::array<uint32_t, 4> w = {0u, 0u, 0u, 0u};
    float f(size_t i = 0) const { return std::bit_cast<float>(w[i]); }
    static SpvVal from_u32(uint32_t v) { return {{v, 0u, 0u, 0u}}; }
    static SpvVal from_f32(float v) { return {{std::bit_cast<uint32_t>(v), 0u, 0u, 0u}}; }
    static SpvVal from_vec4(float a, float b, float c, float d) {
        return {{std::bit_cast<uint32_t>(a), std::bit_cast<uint32_t>(b),
                 std::bit_cast<uint32_t>(c), std::bit_cast<uint32_t>(d)}};
    }
};

struct SpvRunState {
    std::array<uint32_t, 3> wg_id = {0u, 0u, 0u};
    std::array<uint32_t, 3> lid = {0u, 0u, 0u};
    // Uniform buffers keyed by (binding, index) -> u32 bits (also used for f32 UBO views)
    std::map<std::pair<uint32_t, uint32_t>, uint32_t> ubo;
    // Input variables keyed by location -> vec4 bits
    std::map<uint32_t, SpvVal> inputs;
    // Sampled textures keyed by binding: callback(coord) -> vec4
    std::map<uint32_t, std::function<SpvVal(const SpvVal&)>> tex_sample;
    // DrefGather keyed by (binding, gather_ordinal) -> vec4 in [0,1]
    std::function<SpvVal(uint32_t binding, uint32_t ordinal, const SpvVal& coord, float dref)> dref_gather;
    // Workgroup memory shared across lanes (keyed by var_id -> array)
    std::map<uint32_t, std::vector<uint32_t>> wg_mem;
    // Outputs written: (location -> vec4) and storage image writes ((binding, x, y, z) -> vec4)
    std::map<uint32_t, SpvVal> outputs;
    std::map<std::array<uint32_t, 4>, SpvVal> img_writes;
    uint32_t gather_count = 0;
};

bool run_spv_entry(const Words& spv, SpvRunState& st, uint32_t max_steps = 200000u) {
    if (spv.size() < 5u || spv[0] != 0x07230203u) return false;
    const uint32_t bound = spv[3];
    const auto insns = parse_spv(spv);
    std::unordered_map<uint32_t, uint32_t> binding_of, loc_of, builtin_of, var_sc;
    std::unordered_map<uint32_t, SpvVal> vals;
    std::unordered_map<uint32_t, uint32_t> ptr_base, ptr_idx;
    std::unordered_map<uint32_t, std::vector<uint32_t>> priv_mem;
    std::unordered_map<uint32_t, size_t> lbl_pos;
    uint32_t entry_fn = 0, glsl_id = 0;
    size_t fn_start = SIZE_MAX, fn_end = SIZE_MAX;

    for (size_t i = 0; i < insns.size(); i++) {
        const auto& in = insns[i];
        if (in.op == 11u && !in.args.empty()) glsl_id = in.args[0];
        else if (in.op == 15u && in.args.size() >= 2u) entry_fn = in.args[1];
        else if (in.op == 71u && in.args.size() >= 3u) {
            if (in.args[1] == 33u) binding_of[in.args[0]] = in.args[2];
            else if (in.args[1] == 30u) loc_of[in.args[0]] = in.args[2];
            else if (in.args[1] == 11u) builtin_of[in.args[0]] = in.args[2];
        } else if (in.op == 41u && in.args.size() >= 2u) {
            vals[in.args[1]] = SpvVal::from_u32(1u);
        } else if (in.op == 42u && in.args.size() >= 2u) {
            vals[in.args[1]] = SpvVal::from_u32(0u);
        } else if (in.op == 43u && in.args.size() >= 3u) {
            vals[in.args[1]] = SpvVal::from_u32(in.args[2]);
        } else if (in.op == 44u && in.args.size() >= 3u) {
            SpvVal v{};
            for (size_t c = 0; c < 4u && 2u + c < in.args.size(); c++) v.w[c] = vals[in.args[2u + c]].w[0];
            vals[in.args[1]] = v;
        } else if (in.op == 59u && in.args.size() >= 3u) {
            var_sc[in.args[1]] = in.args[2];
            ptr_base[in.args[1]] = in.args[1];
            ptr_idx[in.args[1]] = 0u;
            if (in.args[2] == 6u) priv_mem[in.args[1]] = {0u};
        } else if (in.op == 54u && in.args.size() >= 2u && in.args[1] == entry_fn) {
            fn_start = i;
        } else if (in.op == 56u && fn_start != SIZE_MAX && fn_end == SIZE_MAX) {
            fn_end = i;
        }
    }
    if (fn_start == SIZE_MAX || fn_end == SIZE_MAX) return false;
    for (size_t i = fn_start; i < fn_end; i++) {
        if (insns[i].op == 248u && !insns[i].args.empty()) lbl_pos[insns[i].args[0]] = i;
    }

    size_t pc = fn_start + 1u;
    while (pc < fn_end && insns[pc].op != 248u) pc++;
    if (pc >= fn_end) return false;
    uint32_t cur_lbl = insns[pc].args[0], prev_lbl = 0u;
    pc++;
    uint32_t steps = 0;
    auto jump_to = [&](uint32_t target_lbl) -> bool {
        auto it = lbl_pos.find(target_lbl);
        if (it == lbl_pos.end()) return false;
        prev_lbl = cur_lbl;
        cur_lbl = target_lbl;
        pc = it->second + 1u;
        // Evaluate all leading OpPhis simultaneously from old values before updating!
        std::vector<std::pair<uint32_t, SpvVal>> phi_updates;
        while (pc < fn_end && insns[pc].op == 245u) {
            const auto& phi = insns[pc];
            bool found = false;
            for (size_t k = 2u; k + 1u < phi.args.size(); k += 2u) {
                if (phi.args[k + 1u] == prev_lbl) {
                    phi_updates.push_back({phi.args[1], vals[phi.args[k]]});
                    found = true;
                    break;
                }
            }
            if (!found) return false;
            pc++;
        }
        for (const auto& [rid, v] : phi_updates) vals[rid] = v;
        return true;
    };

    while (pc < fn_end && steps++ < max_steps) {
        const auto& in = insns[pc++];
        const auto& a = in.args;
        switch (in.op) {
        case 246u: case 247u: case 224u: break;   // Merge / ControlBarrier (single-lane sync)
        case 249u: if (!jump_to(a[0])) return false; break;
        case 250u: if (!jump_to(vals[a[0]].w[0] ? a[1] : a[2])) return false; break;
        case 253u: return true;                   // OpReturn
        case 65u: case 66u: {                     // OpAccessChain
            const uint32_t base = ptr_base[a[2]];
            ptr_base[a[1]] = base;
            uint32_t idx = 0u;
            if (a.size() >= 5u) idx = vals[a[4]].w[0];
            else if (a.size() == 4u) idx = vals[a[3]].w[0];
            ptr_idx[a[1]] = idx;
            break;
        }
        case 61u: {                               // OpLoad
            const uint32_t ptr = a[2], base = ptr_base[ptr], idx = ptr_idx[ptr];
            const uint32_t sc = var_sc[base];
            if (sc == 1u) {                       // Input
                if (auto bi = builtin_of.find(base); bi != builtin_of.end()) {
                    if (bi->second == 26u) vals[a[1]] = {{st.wg_id[0], st.wg_id[1], st.wg_id[2], 0u}};
                    else if (bi->second == 27u) vals[a[1]] = {{st.lid[0], st.lid[1], st.lid[2], 0u}};
                } else if (auto li = loc_of.find(base); li != loc_of.end()) {
                    vals[a[1]] = st.inputs[li->second];
                }
            } else if (sc == 2u) {                // Uniform
                const uint32_t bnd = binding_of[base];
                vals[a[1]] = SpvVal::from_u32(st.ubo[{bnd, idx}]);
            } else if (sc == 4u) {                // Workgroup
                auto& vec = st.wg_mem[base];
                vals[a[1]] = SpvVal::from_u32(idx < vec.size() ? vec[idx] : 0u);
            } else if (sc == 6u) {                // Private
                auto& vec = priv_mem[base];
                vals[a[1]] = SpvVal::from_u32(idx < vec.size() ? vec[idx] : 0u);
            } else if (sc == 0u) {                // UniformConstant (sampled/storage image handle -> store binding)
                vals[a[1]] = SpvVal::from_u32(binding_of[base]);
            }
            break;
        }
        case 62u: {                               // OpStore
            const uint32_t ptr = a[0], base = ptr_base[ptr], idx = ptr_idx[ptr];
            const uint32_t sc = var_sc[base];
            const SpvVal v = vals[a[1]];
            if (sc == 3u) {                       // Output
                const uint32_t loc = loc_of[base];
                if (ptr == base) st.outputs[loc] = v;
                else st.outputs[loc].w[idx & 3u] = v.w[0];
            } else if (sc == 4u) {                // Workgroup
                auto& vec = st.wg_mem[base];
                if (idx >= vec.size()) vec.resize(idx + 1u, 0u);
                vec[idx] = v.w[0];
            } else if (sc == 6u) {                // Private
                auto& vec = priv_mem[base];
                if (idx >= vec.size()) vec.resize(idx + 1u, 0u);
                vec[idx] = v.w[0];
            }
            break;
        }
        case 79u: {                               // OpVectorShuffle
            const SpvVal v1 = vals[a[2]], v2 = vals[a[3]];
            SpvVal r{};
            for (size_t c = 0; c < 4u && 4u + c < a.size(); c++) {
                const uint32_t sel = a[4u + c];
                r.w[c] = (sel < 4u) ? v1.w[sel] : (sel < 8u ? v2.w[sel - 4u] : 0u);
            }
            vals[a[1]] = r;
            break;
        }
        case 80u: {                               // OpCompositeConstruct
            SpvVal r{};
            for (size_t c = 0; c < 4u && 2u + c < a.size(); c++) r.w[c] = vals[a[2u + c]].w[0];
            vals[a[1]] = r;
            break;
        }
        case 81u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[a[3] & 3u]); break;
        case 83u: case 124u: case 100u: vals[a[1]] = vals[a[2]]; break;
        case 103u: vals[a[1]] = {{1024u, 1024u, 0u, 0u}}; break;   // OpImageQuerySizeLod
        case 87u:
        case 88u: {                               // OpImageSampleImplicitLod / ExplicitLod
            const uint32_t bnd = vals[a[2]].w[0];
            vals[a[1]] = st.tex_sample.count(bnd) ? st.tex_sample[bnd](vals[a[3]]) : SpvVal{};
            break;
        }
        case 96u: vals[a[1]] = SpvVal::from_vec4(1.0f, 1.0f, 1.0f, 1.0f); break;   // OpImageGather
        case 97u: {                               // OpImageDrefGather
            const uint32_t bnd = vals[a[2]].w[0];
            const uint32_t ord = st.gather_count++;
            vals[a[1]] = st.dref_gather ? st.dref_gather(bnd, ord, vals[a[3]], vals[a[4]].f()) : SpvVal{};
            break;
        }
        case 99u: {                               // OpImageWrite
            const uint32_t bnd = vals[a[0]].w[0];
            const SpvVal c = vals[a[1]];
            st.img_writes[{bnd, c.w[0], c.w[1], c.w[2]}] = vals[a[2]];
            break;
        }
        case 111u: vals[a[1]] = SpvVal::from_f32((float)(int32_t)vals[a[2]].w[0]); break;
        case 112u: {
            SpvVal r{};
            for (int c = 0; c < 4; c++) r.w[c] = std::bit_cast<uint32_t>((float)vals[a[2]].w[c]);
            vals[a[1]] = r;
            break;
        }
        case 128u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] + vals[a[3]].w[0]); break;
        case 129u: vals[a[1]] = SpvVal::from_f32(vals[a[2]].f() + vals[a[3]].f()); break;
        case 130u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] - vals[a[3]].w[0]); break;
        case 131u: vals[a[1]] = SpvVal::from_f32(vals[a[2]].f() - vals[a[3]].f()); break;
        case 132u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] * vals[a[3]].w[0]); break;
        case 133u: vals[a[1]] = SpvVal::from_f32(vals[a[2]].f() * vals[a[3]].f()); break;
        case 136u: {
            SpvVal r{};
            for (int c = 0; c < 4; c++) {
                const float d = vals[a[3]].f(c);
                r.w[c] = std::bit_cast<uint32_t>(d == 0.0f ? 0.0f : vals[a[2]].f(c) / d);
            }
            vals[a[1]] = r;
            break;
        }
        case 156u: {
            SpvVal r{};
            for (int c = 0; c < 4; c++) r.w[c] = std::isnan(vals[a[2]].f(c)) ? 1u : 0u;
            vals[a[1]] = r;
            break;
        }
        case 166u: vals[a[1]] = SpvVal::from_u32((vals[a[2]].w[0] || vals[a[3]].w[0]) ? 1u : 0u); break;
        case 167u: vals[a[1]] = SpvVal::from_u32((vals[a[2]].w[0] && vals[a[3]].w[0]) ? 1u : 0u); break;
        case 168u: vals[a[1]] = SpvVal::from_u32(!vals[a[2]].w[0] ? 1u : 0u); break;
        case 169u: {                              // OpSelect (scalar or component-wise vec4)
            const SpvVal cond = vals[a[2]], t = vals[a[3]], f = vals[a[4]];
            const bool vec_cond = (a[2] < bound && insns.size() > 0 && cond.w[1] != cond.w[0]);
            SpvVal r{};
            for (int c = 0; c < 4; c++) r.w[c] = (vec_cond ? cond.w[c] : cond.w[0]) ? t.w[c] : f.w[c];
            vals[a[1]] = r;
            break;
        }
        case 170u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] == vals[a[3]].w[0] ? 1u : 0u); break;
        case 171u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] != vals[a[3]].w[0] ? 1u : 0u); break;
        case 172u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] > vals[a[3]].w[0] ? 1u : 0u); break;
        case 175u: vals[a[1]] = SpvVal::from_u32((int32_t)vals[a[2]].w[0] >= (int32_t)vals[a[3]].w[0] ? 1u : 0u); break;
        case 177u: vals[a[1]] = SpvVal::from_u32((int32_t)vals[a[2]].w[0] < (int32_t)vals[a[3]].w[0] ? 1u : 0u); break;
        case 180u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].f() == vals[a[3]].f() ? 1u : 0u); break;
        case 184u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].f() < vals[a[3]].f() ? 1u : 0u); break;
        case 186u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].f() > vals[a[3]].f() ? 1u : 0u); break;
        case 188u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].f() <= vals[a[3]].f() ? 1u : 0u); break;
        case 190u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].f() >= vals[a[3]].f() ? 1u : 0u); break;
        case 196u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] << (vals[a[3]].w[0] & 31u)); break;
        case 198u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] ^ vals[a[3]].w[0]); break;
        case 199u: vals[a[1]] = SpvVal::from_u32(vals[a[2]].w[0] & vals[a[3]].w[0]); break;
        case 12u: {                               // OpExtInst GLSL.std.450
            if (a[2] != glsl_id) return false;
            const uint32_t op = a[3];
            if (op == 4u) vals[a[1]] = SpvVal::from_f32(std::fabs(vals[a[4]].f()));
            else if (op == 29u) vals[a[1]] = SpvVal::from_f32(std::exp2(vals[a[4]].f()));
            else if (op == 30u) vals[a[1]] = SpvVal::from_f32(std::log2(vals[a[4]].f()));
            else if (op == 31u) vals[a[1]] = SpvVal::from_f32(std::sqrt(vals[a[4]].f()));
            else if (op == 39u) vals[a[1]] = SpvVal::from_u32((uint32_t)std::min((int32_t)vals[a[4]].w[0], (int32_t)vals[a[5]].w[0]));
            else if (op == 50u) vals[a[1]] = SpvVal::from_f32(std::fma(vals[a[4]].f(), vals[a[5]].f(), vals[a[6]].f()));
            else if (op == 79u || op == 37u) vals[a[1]] = SpvVal::from_f32(std::fmin(vals[a[4]].f(), vals[a[5]].f()));
            else if (op == 80u || op == 40u) vals[a[1]] = SpvVal::from_f32(std::fmax(vals[a[4]].f(), vals[a[5]].f()));
            else if (op == 81u || op == 43u)
                vals[a[1]] = SpvVal::from_f32(std::fmin(std::fmax(vals[a[4]].f(), vals[a[5]].f()), vals[a[6]].f()));
            else return false;
            break;
        }
        default: return false;
        }
    }
    return false;
}

struct Csm9GatherSpec {
    float s2_texel_weight = 0.5f;   // 2 gathers * 4 texels * 0.5 = 4.0 max delta
    float s3_texel_weight = 0.25f;  // 4 gathers * 4 texels * 0.25 = 4.0 max delta
    bool clamp_ge0 = true;          // NClamp(Fma(sum, 0.0625, -lo), 0.0, 1.0) before merge Phi
};

Words build_csm_9gather_module(const Csm9GatherSpec& s = {}) {
    uint32_t next_id = 1u;
    auto id = [&]() { return next_id++; };

    const uint32_t kGlsl = id();
    const uint32_t kVoid = id(), kBool = id(), kU32 = id(), kF32 = id();
    const uint32_t kU32x2 = id(), kF32x2 = id(), kF32x4 = id(), kFnVoid = id();
    const uint32_t kArrU260 = id(), kC4USt = id(), kPtrC4USt = id(), kPtrUniU = id();
    const uint32_t kArrF260 = id(), kC4FSt = id(), kPtrC4FSt = id(), kPtrUniF = id();
    const uint32_t kImg2D = id(), kSamp2D = id(), kPtrUniSamp = id();
    const uint32_t kPtrInF4 = id(), kPtrOutF4 = id();

    const uint32_t kVarC4U = id(), kVarC4F = id(), kVarTex = id(), kVarSkyTex = id();
    const uint32_t kVarIn = id(), kVarOut = id();
    const uint32_t kC0U = id(), kC254U = id(), kC255U = id(), kC260U = id();
    const uint32_t kC1FU = id(), kCSign = id();
    const uint32_t kCF0 = id(), kCF1 = id(), kCF16 = id(), kCF00625 = id();
    const uint32_t kCFS2W = id(), kCFS3W = id(), kCF2One = id();
    const uint32_t kEntry = id();

    Words body;
    const uint32_t kLblEntry = id(), kLblPreSky = id(), kLblSky = id(), kLblS1 = id(), kLblS1T = id(), kLblS1M1 = id();
    const uint32_t kLblS2 = id(), kLblS2T = id(), kLblS2M1 = id(), kLblS3 = id();
    const uint32_t kLblS2M2 = id(), kLblS1M2 = id();

    emit(body, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(body, 248u, {kLblEntry});
    const uint32_t in_v = id(), uvx = id(), uvy = id(), dref = id(), is_sky = id();
    emit(body, 61u, {kF32x4, in_v, kVarIn});
    emit(body, 81u, {kF32, uvx, in_v, 0u});
    emit(body, 81u, {kF32, uvy, in_v, 1u});
    emit(body, 81u, {kF32, dref, in_v, 2u});
    emit(body, 188u, {kBool, is_sky, dref, kCF0});
    emit(body, 249u, {kLblPreSky});

    // Pre-sky pure OpImageGather block (sunk into kLblS1 by Opt 1A-c!)
    emit(body, 248u, {kLblPreSky});
    const uint32_t sky_uv = id(), sky_ld = id(), sky_g = id(), sky_g0 = id();
    emit(body, 80u, {kF32x2, sky_uv, uvx, uvy});
    emit(body, 61u, {kSamp2D, sky_ld, kVarSkyTex});
    emit(body, 96u, {kF32x4, sky_g, sky_ld, sky_uv, kC0U});
    emit(body, 81u, {kF32, sky_g0, sky_g, 0u});
    emit(body, 247u, {kLblS1, 0u});
    emit(body, 250u, {is_sky, kLblSky, kLblS1});

    emit(body, 248u, {kLblSky});
    emit(body, 253u, {});

    auto emit_qsize_and_gather = [&](uint32_t& out_g) {
        const uint32_t l0 = id(), im0 = id(), qs = id(), qf = id(), inv = id();
        emit(body, 61u, {kSamp2D, l0, kVarTex});
        emit(body, 100u, {kImg2D, im0, l0});
        emit(body, 103u, {kU32x2, qs, im0, kC0U});
        emit(body, 112u, {kF32x2, qf, qs});
        emit(body, 136u, {kF32x2, inv, kCF2One, qf});
        const uint32_t invx = id(), ux = id(), coord = id(), tld = id(), g = id();
        emit(body, 81u, {kF32, invx, inv, 0u});
        emit(body, 129u, {kF32, ux, uvx, invx});
        emit(body, 80u, {kF32x2, coord, ux, uvy});
        emit(body, 61u, {kSamp2D, tld, kVarTex});
        emit(body, 97u, {kF32x4, g, tld, coord, dref});
        out_g = g;
    };
    auto add_weighted_gather = [&](uint32_t acc, uint32_t g, uint32_t w_const) -> uint32_t {
        for (uint32_t c = 0; c < 4u; c++) {
            const uint32_t comp = id(), nxt = id();
            emit(body, 81u, {kF32, comp, g, c});
            emit(body, 12u, {kF32, nxt, kGlsl, 50u /*Fma*/, comp, w_const, acc});
            acc = nxt;
        }
        return acc;
    };

    // Stage 1: 3 gathers + hi16 = c4[255] * 16.0
    emit(body, 248u, {kLblS1});
    const uint32_t ac_hi = id(), ld_hi = id(), hi16 = id();
    emit(body, 65u, {kPtrUniF, ac_hi, kVarC4F, kC0U, kC255U});
    emit(body, 61u, {kF32, ld_hi, ac_hi});
    emit(body, 133u, {kF32, hi16, ld_hi, kCF16});
    uint32_t s1_sum = kCF0;
    for (int k = 0; k < 3; k++) {
        uint32_t g = 0;
        emit_qsize_and_gather(g);
        s1_sum = add_weighted_gather(s1_sum, g, kCFS2W);
    }
    const uint32_t is_lit1 = id();
    emit(body, 190u, {kBool, is_lit1, s1_sum, hi16});
    emit(body, 247u, {kLblS1M1, 0u});
    emit(body, 250u, {is_lit1, kLblS1T, kLblS1M1});

    emit(body, 248u, {kLblS1T});
    emit(body, 249u, {kLblS1M1});

    emit(body, 248u, {kLblS1M1});
    const uint32_t phi_s1 = id(), not_lit1 = id();
    emit(body, 245u, {kU32, phi_s1, kC0U, kLblS1, kC1FU, kLblS1T});
    emit(body, 168u, {kBool, not_lit1, is_lit1});
    emit(body, 247u, {kLblS1M2, 0u});
    emit(body, 250u, {not_lit1, kLblS2, kLblS1M2});

    // Stage 2: 2 gathers added onto s1_sum with weight s2_texel_weight (0.5 -> max 4.0)
    emit(body, 248u, {kLblS2});
    uint32_t s2_sum = s1_sum;
    for (int k = 0; k < 2; k++) {
        uint32_t g = 0;
        emit_qsize_and_gather(g);
        s2_sum = add_weighted_gather(s2_sum, g, kCFS2W);
    }
    const uint32_t is_lit2 = id();
    emit(body, 190u, {kBool, is_lit2, s2_sum, hi16});
    emit(body, 247u, {kLblS2M1, 0u});
    emit(body, 250u, {is_lit2, kLblS2T, kLblS2M1});

    emit(body, 248u, {kLblS2T});
    emit(body, 249u, {kLblS2M1});

    emit(body, 248u, {kLblS2M1});
    const uint32_t phi_s2 = id(), not_lit2 = id();
    emit(body, 245u, {kU32, phi_s2, kC0U, kLblS2, kC1FU, kLblS2T});
    emit(body, 168u, {kBool, not_lit2, is_lit2});
    emit(body, 247u, {kLblS2M2, 0u});
    emit(body, 250u, {not_lit2, kLblS3, kLblS2M2});

    // Stage 3: 4 gathers added onto s2_sum with weight s3_texel_weight (0.25 -> max 4.0), then Fma(sum, 0.0625, -lo)
    emit(body, 248u, {kLblS3});
    uint32_t s3_sum = s2_sum;
    for (int k = 0; k < 4; k++) {
        uint32_t g = 0;
        emit_qsize_and_gather(g);
        s3_sum = add_weighted_gather(s3_sum, g, kCFS3W);
    }
    const uint32_t ac_lo = id(), ld_lo_u = id(), neg_lo_u = id(), neg_lo_f = id(), fma_s3 = id();
    emit(body, 65u, {kPtrUniU, ac_lo, kVarC4U, kC0U, kC254U});
    emit(body, 61u, {kU32, ld_lo_u, ac_lo});
    emit(body, 198u, {kU32, neg_lo_u, ld_lo_u, kCSign});
    emit(body, 124u, {kF32, neg_lo_f, neg_lo_u});
    emit(body, 12u, {kF32, fma_s3, kGlsl, 50u /*Fma*/, s3_sum, kCF00625, neg_lo_f});
    uint32_t s3_res_f = fma_s3;
    if (s.clamp_ge0) {
        const uint32_t clamped = id();
        emit(body, 12u, {kF32, clamped, kGlsl, 81u /*NClamp*/, fma_s3, kCF0, kCF1});
        s3_res_f = clamped;
    }
    const uint32_t s3_res_u = id();
    emit(body, 124u, {kU32, s3_res_u, s3_res_f});
    emit(body, 249u, {kLblS2M2});

    emit(body, 248u, {kLblS2M2});
    const uint32_t phi_m2_2 = id();
    emit(body, 245u, {kU32, phi_m2_2, phi_s2, kLblS2M1, s3_res_u, kLblS3});
    emit(body, 249u, {kLblS1M2});

    emit(body, 248u, {kLblS1M2});
    const uint32_t phi_m2_1 = id(), res_f = id(), out_v4 = id();
    emit(body, 245u, {kU32, phi_m2_1, phi_s1, kLblS1M1, phi_m2_2, kLblS2M2});
    emit(body, 124u, {kF32, res_f, phi_m2_1});
    emit(body, 80u, {kF32x4, out_v4, res_f, sky_g0, kCF0, kCF1});
    emit(body, 62u, {kVarOut, out_v4});
    emit(body, 253u, {});
    emit(body, 56u, {});

    Words b;
    emit(b, 17u, {1u});
    emit(b, 17u, {50u});   // ImageQuery (for OpImageQuerySizeLod)
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {4u, kEntry}, "main", {kVarIn, kVarOut, kVarC4U, kVarC4F, kVarTex, kVarSkyTex});
    emit(b, 16u, {kEntry, 7u});

    emit(b, 71u, {kArrU260, 6u, 16u});
    emit(b, 71u, {kC4USt, 2u});
    emit(b, 72u, {kC4USt, 0u, 35u, 0u});
    emit(b, 71u, {kArrF260, 6u, 16u});
    emit(b, 71u, {kC4FSt, 2u});
    emit(b, 72u, {kC4FSt, 0u, 35u, 0u});
    emit(b, 71u, {kVarC4U, 34u, 0u});
    emit(b, 71u, {kVarC4U, 33u, 4u});
    emit(b, 71u, {kVarC4F, 34u, 1u});
    emit(b, 71u, {kVarC4F, 33u, 4u});
    emit(b, 71u, {kVarTex, 34u, 0u});
    emit(b, 71u, {kVarTex, 33u, 1u});
    emit(b, 71u, {kVarSkyTex, 34u, 0u});
    emit(b, 71u, {kVarSkyTex, 33u, 2u});
    emit(b, 71u, {kVarIn, 30u, 0u});
    emit(b, 71u, {kVarOut, 30u, 0u});

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 22u, {kF32, 32u});
    emit(b, 23u, {kU32x2, kU32, 2u});
    emit(b, 23u, {kF32x2, kF32, 2u});
    emit(b, 23u, {kF32x4, kF32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kU32, kC260U, 260u});
    emit(b, 28u, {kArrU260, kU32, kC260U});
    emit(b, 30u, {kC4USt, kArrU260});
    emit(b, 32u, {kPtrC4USt, 2u, kC4USt});
    emit(b, 32u, {kPtrUniU, 2u, kU32});
    emit(b, 28u, {kArrF260, kF32, kC260U});
    emit(b, 30u, {kC4FSt, kArrF260});
    emit(b, 32u, {kPtrC4FSt, 2u, kC4FSt});
    emit(b, 32u, {kPtrUniF, 2u, kF32});
    emit(b, 25u, {kImg2D, kF32, 1u, 0u, 0u, 0u, 1u, 0u});
    emit(b, 27u, {kSamp2D, kImg2D});
    emit(b, 32u, {kPtrUniSamp, 0u, kSamp2D});
    emit(b, 32u, {kPtrInF4, 1u, kF32x4});
    emit(b, 32u, {kPtrOutF4, 3u, kF32x4});

    emit(b, 43u, {kU32, kC0U, 0u});
    emit(b, 43u, {kU32, kC254U, 254u});
    emit(b, 43u, {kU32, kC255U, 255u});
    emit(b, 43u, {kU32, kC1FU, 0x3F800000u});
    emit(b, 43u, {kU32, kCSign, 0x80000000u});
    emit(b, 43u, {kF32, kCF0, fbits(0.0f)});
    emit(b, 43u, {kF32, kCF1, fbits(1.0f)});
    emit(b, 43u, {kF32, kCF16, fbits(16.0f)});
    emit(b, 43u, {kF32, kCF00625, fbits(0.0625f)});
    emit(b, 43u, {kF32, kCFS2W, fbits(s.s2_texel_weight)});
    emit(b, 43u, {kF32, kCFS3W, fbits(s.s3_texel_weight)});
    emit(b, 44u, {kF32x2, kCF2One, kCF1, kCF1});

    emit(b, 59u, {kPtrC4USt, kVarC4U, 2u});
    emit(b, 59u, {kPtrC4FSt, kVarC4F, 2u});
    emit(b, 59u, {kPtrUniSamp, kVarTex, 0u});
    emit(b, 59u, {kPtrUniSamp, kVarSkyTex, 0u});
    emit(b, 59u, {kPtrInF4, kVarIn, 1u});
    emit(b, 59u, {kPtrOutF4, kVarOut, 3u});

    b.insert(b.end(), body.begin(), body.end());
    return finish_module(b, next_id);
}

uint64_t fnv1a_lf_normalized(const std::string& text) {
    uint64_t h = 0xcbf29ce484222325ull;
    for (size_t i = 0; i < text.size(); i++) {
        if (text[i] == '\r' && i + 1u < text.size() && text[i + 1u] == '\n') continue;
        h = (h ^ (uint8_t)text[i]) * 0x100000001b3ull;
    }
    return h;
}

}   // namespace

TEST_CASE("spirv_pass_common: 64-bit OpSwitch selector width and walk_ids literal handling") {
    Words b;
    constexpr uint32_t kVoid = 1, kU64 = 2, kFn = 3, kEntry = 4, kC1 = 5, kL0 = 6, kLA = 7, kLB = 8, kLM = 9;
    emit(b, 17u, {1u});
    emit(b, 17u, {11u});
    emit(b, 14u, {0u, 1u});
    emit_str(b, 15u, {5u, kEntry}, "main");
    emit(b, 16u, {kEntry, 17u, 1u, 1u, 1u});
    emit(b, 19u, {kVoid});
    emit(b, 21u, {kU64, 64u, 0u});
    emit(b, 33u, {kFn, kVoid});
    emit(b, 43u, {kU64, kC1, 1u, 0u});
    emit(b, 54u, {kVoid, kEntry, 0u, kFn});
    emit(b, 248u, {kL0});
    emit(b, 247u, {kLM, 0u});
    // 64-bit OpSwitch with two 64-bit case literals (1, 0) -> kLA and (9999, 0) -> kLB (literal 9999 >= bound!)
    emit(b, 251u, {kC1, kLM, 1u, 0u, kLA, 9999u, 0u, kLB});
    emit(b, 248u, {kLA});
    emit(b, 249u, {kLM});
    emit(b, 248u, {kLB});
    emit(b, 249u, {kLM});
    emit(b, 248u, {kLM});
    emit(b, 253u, {});
    emit(b, 56u, {});
    const Words spv = finish_module(b, 16u);
    verify_valid_module(spv);
}

TEST_CASE("spirv_shadow_pcf_opt Target 1A: CSM 9-gather verification, weight & clamp guards, and interpreter check") {
    // Positive (both default lossless Stage-1 and aggressive Stage-1)
    for (bool agg : {false, true}) {
        const Words src = build_csm_9gather_module({});
        verify_valid_module(src);
        Words out;
        spirv_shadow_pcf_opt::Report rep{};
        REQUIRE(spirv_shadow_pcf_opt::optimize(src.data(), src.size(), out, &rep, agg));
        CHECK(rep.csm_pcf_matched);
        CHECK(rep.csm_shadow_early_out);
        CHECK(rep.csm_aggressive_s1 == agg);
        CHECK(rep.csm_qsize_hoisted == 8u);
        CHECK(rep.csm_sky_gather_sunk);
        verify_valid_module(out);

        // Interpreter check: compare stock vs rewritten across fully lit, deep shadow, and penumbra cases!
        if (!agg) {
            struct Case { float lo, hi, s1, s2, s3; };
            const Case cases[] = {
                {0.55f, 0.85f, 0.0f, 0.0f, 0.0f},   // deep shadow -> Stage 1 early-out to 0.0f (exact!)
                {0.55f, 0.85f, 0.0f, 1.0f, 1.0f},   // sum1=0, even if all remaining=8.0, 0+8 <= 0.55*16=8.8 -> exact 0.0f!
                {0.25f, 0.75f, 1.0f, 1.0f, 1.0f},   // fully lit -> Stage 1 lit early-out to 1.0f
                {0.25f, 0.75f, 0.5f, 0.5f, 0.5f},   // penumbra -> runs all 3 stages, matches stock!
            };
            for (const auto& tc : cases) {
                auto eval_one = [&](const Words& mod, uint32_t& gathers_out) {
                    SpvRunState st{};
                    st.inputs[0] = SpvVal::from_vec4(0.25f, 0.25f, 0.5f, 1.0f);
                    st.ubo[{4u, 254u}] = fbits(tc.lo);
                    st.ubo[{4u, 255u}] = fbits(tc.hi);
                    st.dref_gather = [&](uint32_t, uint32_t ord, const SpvVal&, float) {
                        const float v = (ord < 3u) ? tc.s1 : (ord < 5u ? tc.s2 : tc.s3);
                        return SpvVal::from_vec4(v, v, v, v);
                    };
                    REQUIRE(run_spv_entry(mod, st));
                    gathers_out = st.gather_count;
                    return st.outputs[0].f(0);
                };
                uint32_t g_src = 0, g_opt = 0;
                const float y_src = eval_one(src, g_src);
                const float y_opt = eval_one(out, g_opt);
                CHECK(std::fabs(y_src - y_opt) < 1e-5f);
                if (tc.s1 == 0.0f && tc.lo >= 0.55f) CHECK(g_opt == 3u);   // proved Stage 1 early-out fired!
            }
        }
    }

    // Negative: Stage 2 or Stage 3 tap weights exceeding 4.0 MUST be rejected!
    {
        Csm9GatherSpec bad_w2{};
        bad_w2.s2_texel_weight = 1.0f;   // 2 gathers * 4 * 1.0 = 8.0 > 4.0!
        const Words spv = build_csm_9gather_module(bad_w2);
        verify_valid_module(spv);
        Words out;
        CHECK_FALSE(spirv_shadow_pcf_opt::optimize(spv.data(), spv.size(), out));
    }
    {
        Csm9GatherSpec bad_w3{};
        bad_w3.s3_texel_weight = 0.5f;   // 4 gathers * 4 * 0.5 = 8.0 > 4.0!
        const Words spv = build_csm_9gather_module(bad_w3);
        verify_valid_module(spv);
        Words out;
        CHECK_FALSE(spirv_shadow_pcf_opt::optimize(spv.data(), spv.size(), out));
    }

    // Negative: missing >= 0.0f clamp on blk_s3's Fma(sum, 0.0625, -lo) output MUST be rejected!
    {
        Csm9GatherSpec unclamped{};
        unclamped.clamp_ge0 = false;
        const Words spv = build_csm_9gather_module(unclamped);
        verify_valid_module(spv);
        Words out;
        CHECK_FALSE(spirv_shadow_pcf_opt::optimize(spv.data(), spv.size(), out));
    }
}

TEST_CASE("spirv_fog_raymarch interpreter: sentinel break fills ALL remaining slices z..limZ-1") {
    FogRaymarchSpec s{};
    s.with_guard = false;
    const Words src = build_fog_raymarch_module(s);
    verify_valid_module(src);
    Words out;
    spirv_fog_raymarch::Report rep{};
    REQUIRE(spirv_fog_raymarch::optimize(src.data(), src.size(), out,
                                         spirv_fog_raymarch::kDefaultSentinelThreshBits, &rep));
    REQUIRE(rep.sentinel_added);
    verify_valid_module(out);

    // Run a 64-lane workgroup through rewritten module with limZ = 6 and depth sentinel (-2^-13) on slice z >= 2.
    const uint32_t lim_z = 6u;
    SpvRunState st{};
    st.ubo[{0u, 0u}] = lim_z;
    st.tex_sample[1u] = [](const SpvVal&) { return SpvVal::from_vec4(0.25f, 0.25f, 0.25f, 0.0f); };
    st.tex_sample[2u] = [](const SpvVal&) { return SpvVal::from_vec4(0.25f, 0.25f, 0.25f, 0.0f); };
    st.tex_sample[3u] = [](const SpvVal& coord) {
        const float z = coord.f(2);
        return SpvVal::from_vec4(z >= 2.0f ? -0.0001220703125f : 0.25f, 0.0f, 0.0f, 0.0f);
    };
    // Prime Workgroup dz[0..limZ-1] by running all 64 lanes; lane (0,0) writes images at x=0, y=0, z=0..limZ-1.
    for (uint32_t ly = 0; ly < 8u; ly++) {
        for (uint32_t lx = 0; lx < 8u; lx++) {
            st.lid = {lx, ly, 0u};
            REQUIRE(run_spv_entry(out, st));
        }
    }
    // Re-run lane (0,0) now that wg_mem dz[0..5] is populated, and verify EVERY slice z=0..5 was written on all 3 images!
    st.img_writes.clear();
    st.lid = {0u, 0u, 0u};
    REQUIRE(run_spv_entry(out, st));
    for (uint32_t img_bnd : {4u, 5u, 6u}) {
        const SpvVal frozen = st.img_writes.at({img_bnd, 0u, 0u, 2u});
        for (uint32_t z = 0u; z < lim_z; z++) {
            REQUIRE(st.img_writes.count({img_bnd, 0u, 0u, z}) == 1u);
            if (z >= 2u) {
                CHECK(st.img_writes.at({img_bnd, 0u, 0u, z}).w == frozen.w);
            }
        }
    }
}

TEST_CASE("spirv_fog_temporal: period=0 desktop sentinel mode & skipped-wave disocclusion fallthrough") {
    const Words src = build_fog_temporal_module();
    verify_valid_module(src);

    // Positive period=0 (desktop lossless sentinel-only mode): emits -2^-13 sentinel & NMax clamp, no temporal skip!
    {
        Words out0;
        spirv_fog_temporal::Report rep0{};
        REQUIRE(spirv_fog_temporal::rewrite(src.data(), src.size(), 0u, out0, &rep0, true));
        CHECK(rep0.period == 0u);
        CHECK(rep0.depth_sentinel_emitted);
        CHECK(rep0.reproj_insns_cloned == 0u);
        CHECK(rep0.weights_rescaled == 0u);
        verify_valid_module(out0);
    }

    // Interpreter check on period=4, emit_depth_sentinel=true: skipped wave reuses valid history but falls through
    // to full lighting on frame 1 when prev_a8.r is 0.0f (empty) or -2^-13 (depth-occluded behind wall)!
    Words out4;
    REQUIRE(spirv_fog_temporal::rewrite(src.data(), src.size(), 4u, out4, nullptr, true));
    verify_valid_module(out4);

    auto run_temporal = [&](float prev_a8_r) {
        SpvRunState st{};
        st.wg_id = {0u, 0u, 0u};
        st.lid = {1u, 1u, 1u};   // z0 = 1, frame = 0 -> (1 + 0 + 0 + 0) & 3 == 1 != 0 -> SKIPPED WAVE!
        st.ubo[{0u, 3u}] = 0u;
        st.ubo[{3u, 114u}] = 1u;                 // temporal flag on (not a camera cut)
        st.ubo[{3u, 127u}] = fbits(2.0f);        // exposure multiplier
        st.tex_sample[10u] = [&](const SpvVal&) { return SpvVal::from_vec4(prev_a8_r, 0.0f, 0.0f, 0.0f); };
        st.tex_sample[11u] = [&](const SpvVal&) { return SpvVal::from_vec4(3.0f, 0.0f, 0.0f, 0.0f); };
        st.tex_sample[12u] = [&](const SpvVal&) { return SpvVal::from_vec4(1.0f, 0.0f, 0.0f, 0.0f); };
        REQUIRE(run_spv_entry(out4, st));
        return st.img_writes.at({13u, 1u, 1u, 1u}).f(0);
    };
    // Valid history (prev_a8.r = 0.5f): fast reproject writes prev0.r * exposure = 3.0 * 2.0 = 6.0f!
    CHECK(std::fabs(run_temporal(0.5f) - 6.0f) < 1e-4f);
    // Disoccluded cell (prev_a8.r = -2^-13 sentinel) and empty history (0.0f): fall through to full path (writes 0.0f
    // in this fixture's %1172 Phi, NOT the fast-path 6.0f)!
    CHECK(std::fabs(run_temporal(-0.0001220703125f) - 0.0f) < 1e-4f);
    CHECK(std::fabs(run_temporal(0.0f) - 0.0f) < 1e-4f);
}

TEST_CASE("spirv_froxel_gi_opt: mismatched page-table helpers rejected via page_walk_matches") {
    FroxelGiSpec s{};
    s.second_mismatched_pt = true;
    const Words bad = build_froxel_gi_module(s);
    verify_valid_module(bad);
    Words out;
    CHECK_FALSE(spirv_froxel_gi_opt::optimize(bad.data(), bad.size(), out, true));
}

TEST_CASE("spirv_misc_gpu_opt Target 2B interpreter: w-reuse, achromatic Exp2, and Sqrt fold preserve output") {
    const Words src = build_fog_comp_module({});
    Words out;
    REQUIRE(spirv_misc_gpu_opt::optimize(src.data(), src.size(), out));
    auto eval_comp = [&](const Words& mod, float d, bool achrom) {
        SpvRunState st{};
        st.inputs[0] = SpvVal::from_vec4(0.5f, 0.25f, d, 1.0f);
        st.ubo[{0u, 0u}] = fbits(0.5f);
        st.ubo[{0u, 1u}] = fbits(10.0f);
        st.ubo[{0u, 2u}] = fbits(2.0f);
        st.ubo[{0u, 3u}] = fbits(1.0f);
        st.tex_sample[1u] = [&](const SpvVal&) {
            return achrom ? SpvVal::from_vec4(0.4f, 0.4f, 0.4f, 1.0f) : SpvVal::from_vec4(0.2f, 0.4f, 0.8f, 1.0f);
        };
        st.tex_sample[2u] = st.tex_sample[1u];
        st.tex_sample[3u] = st.tex_sample[1u];
        REQUIRE(run_spv_entry(mod, st));
        return st.outputs[0];
    };
    for (float d : {0.5f, 0.0f}) {
        for (bool achrom : {true, false}) {
            const SpvVal a = eval_comp(src, d, achrom);
            const SpvVal b = eval_comp(out, d, achrom);
            for (int c = 0; c < 4; c++) CHECK(std::fabs(a.f(c) - b.f(c)) < 1e-4f);
        }
    }
}

TEST_CASE("load-time SPIR-V pass headers pin FNV-1a-64 hashes beside kModuleIdsTag and vk_draw.cpp mixes every tag") {
    struct PassHash {
        const char* path;
        uint64_t expected_hash;
        uint64_t expected_tag;
    };
    // Whenever ANY load-time SPIR-V pass header changes, bump its kModuleIdsTag (so warm caches re-warm cleanly)
    // and update its pinned hash & tag row below!
    const PassHash passes[] = {
        {"gpu/vk/spirv_pass_common.h", 0xd972db21e722b6e5ull, 0x737076636f6d3031ull},
        {"gpu/vk/spirv_subg_elim.h", 0xd9885295ef1198bbull, 0x73756267656c3033ull},
        {"gpu/vk/spirv_lds_scalar.h", 0xab423034f79a6b4cull, 0x6c64737363616c32ull},
        {"gpu/vk/spirv_page_coalesce.h", 0x46ad159d61a0885cull, 0x7067636f616c3034ull},
        {"gpu/vk/spirv_fog_raymarch.h", 0x6da7b5bde4fd2feeull, 0x666f67726d303034ull},
        {"gpu/vk/spirv_froxel_gi_opt.h", 0x57531e88cd3aa866ull, 0x6672786769303032ull},
        {"gpu/vk/spirv_fog_temporal.h", 0xc42d0a3712d6050full, 0x666f67746d703036ull},
        {"gpu/vk/spirv_shadow_pcf_opt.h", 0xb7f15f1148e37a80ull, 0x7368706366303032ull},
        {"gpu/vk/spirv_misc_gpu_opt.h", 0xd71209b671cd85f2ull, 0x6d69736367703034ull},
        {"gpu/vk/spirv_fma_relax.h", 0xba31215625383091ull, 0x666d6172656c3031ull},
    };
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    const std::string tag_fn = src_block(draw, "uint64_t spirv_module_ids_tag() {");
    std::unordered_set<uint64_t> seen_tags;
    for (const auto& p : passes) {
        const std::string src = read_repo_file(p.path);
        const uint64_t actual = fnv1a_lf_normalized(src);
        CAPTURE(p.path);
        CAPTURE(actual);
        CHECK_MESSAGE(actual == p.expected_hash,
                      "SPIR-V pass header changed without bumping its kModuleIdsTag and updating this table");
        CHECK(p.expected_tag != 0ull);
        CHECK(seen_tags.insert(p.expected_tag).second);
        char hex[32];
        std::snprintf(hex, sizeof hex, "0x%016llxull", (unsigned long long)p.expected_tag);
        CHECK(src_has(src, hex));
        // Extract namespace name from header filename (gpu/vk/<ns>.h) and verify vk_draw.cpp mixes <ns>::kModuleIdsTag
        std::string ns = p.path;
        ns = ns.substr(ns.rfind('/') + 1u);
        ns = ns.substr(0u, ns.size() - 2u);
        CHECK(src_has(tag_fn, ns + "::kModuleIdsTag"));
    }
    CHECK(seen_tags.size() == 10u);
}
