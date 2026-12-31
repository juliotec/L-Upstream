// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_SHADOW_PCF_OPT) Load-time SPIR-V optimization pass for fragment shadow PCF shaders:
//
//   Target 1A (deferred CSM 9-gather rotated-disk PCF + SSAO upsample, e.g. d8180bd8):
//     (a) Symmetric fully-shadowed early-out in the 3-stage 9-gather rotated-disk PCF:
//         Stock only early-outs to 1.0 on the lit bound (sum >= hi*16). We also early-out to 0.0:
//           - Stage 1 (3 gathers: asymmetric L-shape (0,0), (0,-1), (-1,0), weight 8/16):
//             Default (aggressive_zero_stage1=false): exact lossless bound `sum1 + 8.0 <= lo*16`.
//             Optional (aggressive_zero_stage1=true): `sum1 <= max(0.0, lo*16 - 8.0)` for A/B testing.
//           - Stage 2 (5 gathers: 4-fold symmetric cross (0,0),(+-1,0),(0,+-1), weight 12/16):
//             `sum2 <= max(0.0, lo*16 - 4.0)` (exact lossless when lo >= 0.25, and 20-texel symmetric
//             cross zero early-out otherwise).
//     (b) Hoist the 9 identical `OpImageQuerySizeLod(tex, 0) + OpFDiv` chains in the 3 PCF stages to 1.
//     (c) Sink the pre-sky-return `OpImageGather` block into the non-sky continuation block so sky
//         Wave64s return without executing that gather.
//
//   Target 1B (projected box 3x3 shadow mask, e.g. 3427a1db):
//     (a) Bit-exact (inf dB) fade-weight early-out: hoist the fade-weight backward slice before the
//         depth gather / normal reconstruction / light-space projection / 9 shadow samples; when
//         fade == 0.0, write (1.0, 1.0) to the two output channels and exit immediately.
//     (b) 4-corner unanimous 3x3 PCF early-out using `OpImageSampleDrefExplicitLod(..., Lod 0.0)`:
//         sample the 4 outer corners (u+-dx, v+-dy) first; when all 4 corners are unanimously shadowed
//         (s4 <= 0.0) or unanimously lit (s4 >= 4.0), skip the 5 interior taps and pass 0.0 or 9.0
//         into the original `Fma(sum, -1/9, 1.0)` blend.
//
// Plain C++20 over SPIR-V words, no Vulkan. Runs in extern_guarded_shader_module (vk_draw.cpp) so
// cached program records and LONGSHOT_SHADER_STAMP stay untouched.
#pragma once

#include <algorithm>
#include <bit>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_shadow_pcf_opt {

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint64_t kModuleIdsTag = 0x7368706366303032ull;   // ("shpcf002")
constexpr size_t kMinWords = 64u;
constexpr size_t kMaxWords = 65536u;
constexpr uint32_t kMaxBound = 1u << 22;

struct Report {
    bool csm_pcf_matched = false;
    bool csm_shadow_early_out = false;
    bool csm_aggressive_s1 = false;
    uint32_t csm_qsize_hoisted = 0;
    bool csm_sky_gather_sunk = false;

    bool box_pcf_matched = false;
    bool box_fade_early_out = false;
    bool box_4corner_pcf = false;
};

namespace detail {

using spirv_pass_common::emit;
using spirv_pass_common::emit_vec;
using spirv_pass_common::Insn;
using spirv_pass_common::result_id_of;

inline bool is_glsl_std_450(const uint32_t* w, uint32_t wc) {
    if (wc < 3u) return false;
    char buf[32]{};
    const size_t nbytes = std::min<size_t>((size_t)(wc - 2u) * 4u, sizeof(buf) - 1u);
    std::memcpy(buf, w + 2u, nbytes);
    return std::strcmp(buf, "GLSL.std.450") == 0;
}

struct ParsedModule {
    const uint32_t* code = nullptr;
    size_t words = 0;
    uint32_t bound = 0;
    std::vector<Insn> insns;
    std::vector<int32_t> def_idx;
    std::vector<uint32_t> use_count;

    uint32_t entry_fn = 0;
    uint32_t glsl450_id = 0;
    uint32_t first_fn_idx = UINT32_MAX;
    uint32_t fn_start = UINT32_MAX;
    uint32_t fn_end = UINT32_MAX;
    uint32_t fn_count = 0;

    uint32_t bool_ty = 0;
    uint32_t u32_ty = 0;
    uint32_t f32_ty = 0;
    uint32_t f32x2_ty = 0;
    uint32_t u32x2_ty = 0;

    std::unordered_map<uint32_t, uint32_t> const_u32;
    std::unordered_map<uint32_t, uint32_t> const_f32_bits;
    std::unordered_map<uint32_t, uint32_t> bind_of;
    std::unordered_map<uint32_t, uint32_t> loc_of;

    uint32_t arg(const Insn& in, uint32_t k) const { return code[in.off + 1u + k]; }

    const Insn* def_of(uint32_t id) const {
        if (id == 0u || id >= bound || def_idx[id] < 0) return nullptr;
        return &insns[(size_t)def_idx[id]];
    }

    uint32_t block_end(uint32_t lbl_idx) const {
        uint32_t e = lbl_idx + 1u;
        while (e < fn_end && insns[e].op != 248u && insns[e].op != 56u) e++;
        return e;
    }

    uint32_t block_label_of(uint32_t insn_idx) const {
        uint32_t p = insn_idx;
        while (p > fn_start && insns[p].op != 248u) p--;
        return (insns[p].op == 248u) ? p : UINT32_MAX;
    }

    uint32_t switch_lit_words(const Insn& in) const {
        return spirv_pass_common::switch_literal_words(insns, def_idx, code, bound, in);
    }
};

template <class F>
inline bool walk_ids(const ParsedModule& m, const Insn& in, F&& f) {
    return spirv_pass_common::walk_ids(m.code + in.off, in.wc, m.switch_lit_words(in), std::forward<F>(f));
}

inline bool parse_fragment_module(const uint32_t* code, size_t words, ParsedModule& m) {
    if (!code || words < kMinWords || words > kMaxWords || code[0] != kMagic) return false;
    const uint32_t bound = code[3];
    if (bound < 32u || bound >= kMaxBound) return false;

    m.code = code;
    m.words = words;
    m.bound = bound;
    m.insns.reserve(words / 4u);
    m.def_idx.assign(bound, -1);
    m.use_count.assign(bound, 0u);

    for (size_t pos = 5u; pos < words;) {
        const uint32_t wc = code[pos] >> 16;
        const uint16_t op = (uint16_t)(code[pos] & 0xFFFFu);
        if (wc == 0u || pos + wc > words) return false;
        const uint32_t idx = (uint32_t)m.insns.size();
        m.insns.push_back({op, (uint16_t)wc, (uint32_t)pos});
        const uint32_t rid = result_id_of(code + pos, wc);
        if (rid != 0u) {
            if (rid >= bound || m.def_idx[rid] >= 0) return false;
            m.def_idx[rid] = (int32_t)idx;
        }
        pos += wc;
    }

    uint32_t cur_fn = 0;
    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];
        if (in.op == 11u && is_glsl_std_450(code + in.off, in.wc)) {
            m.glsl450_id = m.arg(in, 0);
        } else if (in.op == 15u && in.wc >= 4u) {
            if (m.entry_fn != 0u || m.arg(in, 0) != 4u) return false;   // Fragment only, single entry point
            m.entry_fn = m.arg(in, 1);
        } else if (in.op == 71u && in.wc >= 4u) {
            if (m.arg(in, 1) == 33u) m.bind_of[m.arg(in, 0)] = m.arg(in, 2);
            if (m.arg(in, 1) == 30u) m.loc_of[m.arg(in, 0)] = m.arg(in, 2);
        } else if (in.op == 20u && in.wc == 2u) {
            m.bool_ty = m.arg(in, 0);
        } else if (in.op == 21u && in.wc == 4u && m.arg(in, 1) == 32u && m.arg(in, 2) == 0u) {
            m.u32_ty = m.arg(in, 0);
        } else if (in.op == 22u && in.wc == 3u && m.arg(in, 1) == 32u) {
            m.f32_ty = m.arg(in, 0);
        } else if (in.op == 23u && in.wc == 4u) {
            if (m.arg(in, 1) == m.f32_ty && m.arg(in, 2) == 2u) m.f32x2_ty = m.arg(in, 0);
            if (m.arg(in, 1) == m.u32_ty && m.arg(in, 2) == 2u) m.u32x2_ty = m.arg(in, 0);
        } else if (in.op == 43u && in.wc == 4u) {
            if (m.arg(in, 0) == m.u32_ty) m.const_u32[m.arg(in, 1)] = m.arg(in, 2);
            else if (m.arg(in, 0) == m.f32_ty) m.const_f32_bits[m.arg(in, 1)] = m.arg(in, 2);
        } else if (in.op == 54u) {
            m.fn_count++;
            if (m.first_fn_idx == UINT32_MAX) m.first_fn_idx = i;
            cur_fn = m.arg(in, 1);
            if (cur_fn == m.entry_fn) m.fn_start = i;
        } else if (in.op == 56u) {
            if (cur_fn == m.entry_fn) m.fn_end = i;
            cur_fn = 0;
        }
    }

    if (!m.entry_fn || m.fn_count != 1u || !m.glsl450_id || !m.bool_ty || !m.u32_ty || !m.f32_ty || !m.f32x2_ty)
        return false;
    if (m.first_fn_idx == UINT32_MAX || m.fn_start == UINT32_MAX || m.fn_end == UINT32_MAX) return false;

    // Count uses inside the entry function (excluding decorations/names).
    for (uint32_t i = m.fn_start; i < m.fn_end; i++) {
        const Insn& in = m.insns[i];
        if (!walk_ids(m, in, [&](uint32_t /*wi*/, uint32_t id, bool is_def) {
                if (!is_def && id < bound) m.use_count[id]++;
            }))
            return false;
    }
    return true;
}

inline bool is_pure_side_effect_free_op(uint16_t op) {
    switch (op) {
    case 61u:    // OpLoad (caller must verify pointer is Uniform/UniformConstant/Input)
    case 65u:    // OpAccessChain
    case 66u:    // OpInBoundsAccessChain
    case 79u:    // OpVectorShuffle
    case 80u:    // OpCompositeConstruct
    case 81u:    // OpCompositeExtract
    case 82u:    // OpCompositeInsert
    case 83u:    // OpCopyObject
    case 96u:    // OpImageGather (no implicit derivatives!)
    case 100u:   // OpImage
    case 103u:   // OpImageQuerySizeLod
    case 109u: case 110u: case 111u: case 112u: case 113u: case 114u: case 115u: case 116u:
    case 124u:   // OpBitcast
    case 126u: case 127u: case 128u: case 129u: case 130u: case 131u: case 132u: case 133u:
    case 134u: case 135u: case 136u: case 137u: case 138u: case 139u: case 140u: case 141u:
    case 142u: case 148u:
    case 154u: case 155u: case 156u: case 157u: case 158u: case 159u: case 160u:
    case 164u: case 165u: case 166u: case 167u: case 168u: case 169u:
    case 170u: case 171u: case 172u: case 173u: case 174u: case 175u: case 176u: case 177u:
    case 178u: case 179u: case 180u: case 181u: case 182u: case 183u: case 184u: case 185u:
    case 186u: case 187u: case 188u: case 189u: case 190u: case 191u:
    case 194u: case 195u: case 196u: case 197u: case 198u: case 199u: case 200u:
    case 201u: case 202u: case 203u: case 204u: case 205u:
    case 12u:    // OpExtInst (GLSL.std.450 pure math)
        return true;
    default:
        return false;
    }
}

inline bool is_readonly_storage_ptr(const ParsedModule& m, uint32_t ptr_id) {
    const Insn* cur = m.def_of(ptr_id);
    for (int depth = 0; depth < 8 && cur; depth++) {
        if (cur->op == 59u && cur->wc >= 4u) {   // OpVariable
            const uint32_t sc = m.arg(*cur, 2);
            return sc == 0u || sc == 1u || sc == 2u;   // UniformConstant, Input, Uniform
        }
        if ((cur->op == 65u || cur->op == 66u) && cur->wc >= 4u) {
            cur = m.def_of(m.arg(*cur, 2));
            continue;
        }
        break;
    }
    return false;
}

inline bool is_const_f32_bits(const ParsedModule& m, uint32_t id, uint32_t want_bits) {
    auto it = m.const_f32_bits.find(id);
    return it != m.const_f32_bits.end() && it->second == want_bits;
}

inline bool is_const_u32(const ParsedModule& m, uint32_t id, uint32_t want_val) {
    auto it = m.const_u32.find(id);
    return it != m.const_u32.end() && it->second == want_val;
}

// ============================================================================
// Target 1A: Deferred CSM 9-Gather Rotated-Disk Soft Shadow + SSAO Upsample
// ============================================================================
inline bool try_optimize_csm_9gather(const ParsedModule& m, std::vector<uint32_t>& out,
                                     Report* report, bool aggressive_zero_stage1) {
    const uint32_t* code = m.code;

    // 1. Collect all OpImageDrefGather instructions (opcode 97) in the entry function.
    struct GatherInfo {
        uint32_t insn_idx = 0;
        uint32_t blk_idx = 0;
        uint32_t tex_var = 0;
        uint32_t dref_id = 0;
    };
    std::vector<GatherInfo> gathers;
    for (uint32_t i = m.fn_start; i < m.fn_end; i++) {
        const Insn& in = m.insns[i];
        if (in.op == 97u && in.wc >= 6u) {   // OpImageDrefGather
            const Insn* ld = m.def_of(m.arg(in, 2));
            if (!ld || ld->op != 61u) continue;
            const uint32_t b = m.block_label_of(i);
            if (b == UINT32_MAX) continue;
            gathers.push_back({i, b, m.arg(*ld, 2), m.arg(in, 4)});
        }
    }
    if (gathers.size() != 9u) return false;

    // All 9 gathers must target the exact same depth texture variable and dref, partitioned 3 + 2 + 4 across 3 blocks.
    const uint32_t tex_var = gathers[0].tex_var;
    const uint32_t dref_id = gathers[0].dref_id;
    for (const auto& g : gathers) {
        if (g.tex_var != tex_var || g.dref_id != dref_id) return false;
    }
    const uint32_t blk_s1 = gathers[0].blk_idx;
    const uint32_t blk_s2 = gathers[3].blk_idx;
    const uint32_t blk_s3 = gathers[5].blk_idx;
    if (blk_s1 == blk_s2 || blk_s2 == blk_s3 || blk_s1 == blk_s3) return false;
    for (uint32_t k = 0; k < 3u; k++) if (gathers[k].blk_idx != blk_s1) return false;
    for (uint32_t k = 3u; k < 5u; k++) if (gathers[k].blk_idx != blk_s2) return false;
    for (uint32_t k = 5u; k < 9u; k++) if (gathers[k].blk_idx != blk_s3) return false;

    const uint32_t lbl_s1 = m.arg(m.insns[blk_s1], 0);
    const uint32_t lbl_s2 = m.arg(m.insns[blk_s2], 0);
    const uint32_t lbl_s3 = m.arg(m.insns[blk_s3], 0);
    const uint32_t s1_end = m.block_end(blk_s1);
    const uint32_t s2_end = m.block_end(blk_s2);
    const uint32_t s3_end = m.block_end(blk_s3);

    // 2. Verify the exact 3-stage selection cascade:
    //    blk_s1 -> (is_lit1 ? s1_t : s1_m1) -> s1_m1 (phi_s1, not_lit1 ? blk_s2 : s1_m2)
    //    blk_s2 -> (is_lit2 ? s2_t : s2_m1) -> s2_m1 (phi_s2, not_lit2 ? blk_s3 : s2_m2)
    //    blk_s3 -> s2_m2 -> s1_m2
    struct StageMatch {
        uint32_t cmp_idx = 0;
        uint32_t is_lit_id = 0;
        uint32_t sum_id = 0;
        uint32_t hi16_id = 0;
        uint32_t br1_idx = 0;
        uint32_t lbl_t = 0;
        uint32_t lbl_m1 = 0;
        uint32_t phi_idx = 0;
        uint32_t phi_id = 0;
        uint32_t const_1f_u32 = 0;
        uint32_t not_idx = 0;
        uint32_t lbl_m2 = 0;
    };

    auto match_stage = [&](uint32_t blk_idx, uint32_t blk_end_idx, uint32_t blk_lbl, uint32_t want_next_lbl,
                           StageMatch& st) -> bool {
        if (blk_end_idx < blk_idx + 4u) return false;
        const Insn& sm1 = m.insns[blk_end_idx - 2u];
        const Insn& br1 = m.insns[blk_end_idx - 1u];
        if (sm1.op != 247u || br1.op != 250u) return false;
        st.br1_idx = blk_end_idx - 1u;
        st.is_lit_id = m.arg(br1, 0);
        st.lbl_t = m.arg(br1, 1);
        st.lbl_m1 = m.arg(br1, 2);
        if (m.arg(sm1, 0) != st.lbl_m1) return false;

        // is_lit must be OpFOrdGreaterThanEqual %bool %sum %hi16 inside this block
        const Insn* cmp = m.def_of(st.is_lit_id);
        if (!cmp || cmp->op != 190u || cmp->wc != 5u) return false;
        st.cmp_idx = (uint32_t)m.def_idx[st.is_lit_id];
        if (st.cmp_idx <= blk_idx || st.cmp_idx >= blk_end_idx - 2u) return false;
        st.sum_id = m.arg(*cmp, 2);
        st.hi16_id = m.arg(*cmp, 3);

        // lbl_t must be a trivial OpBranch %lbl_m1
        if (st.lbl_t >= m.bound || m.def_idx[st.lbl_t] < 0) return false;
        const uint32_t t_idx = (uint32_t)m.def_idx[st.lbl_t];
        const uint32_t t_end = m.block_end(t_idx);
        if (t_end != t_idx + 2u || m.insns[t_idx + 1u].op != 249u || m.arg(m.insns[t_idx + 1u], 0) != st.lbl_m1)
            return false;

        // lbl_m1 must have: OpPhi %u32 ..., OpLogicalNot %bool %is_lit, OpSelectionMerge %lbl_m2, OpBranchConditional %not %want_next %lbl_m2
        if (st.lbl_m1 >= m.bound || m.def_idx[st.lbl_m1] < 0) return false;
        const uint32_t m1_idx = (uint32_t)m.def_idx[st.lbl_m1];
        const uint32_t m1_end = m.block_end(m1_idx);
        if (m1_end != m1_idx + 5u) return false;
        const Insn& phi = m.insns[m1_idx + 1u];
        const Insn& lnot = m.insns[m1_idx + 2u];
        const Insn& sm2 = m.insns[m1_idx + 3u];
        const Insn& br2 = m.insns[m1_idx + 4u];
        if (phi.op != 245u || phi.wc != 7u || m.arg(phi, 0) != m.u32_ty) return false;
        if (lnot.op != 168u || lnot.wc != 4u || m.arg(lnot, 2) != st.is_lit_id) return false;
        if (sm2.op != 247u || br2.op != 250u) return false;
        if (m.arg(br2, 0) != m.arg(lnot, 1) || m.arg(br2, 1) != want_next_lbl || m.arg(br2, 2) != m.arg(sm2, 0))
            return false;

        uint32_t val_t = 0;
        if (m.arg(phi, 3) == blk_lbl && m.arg(phi, 5) == st.lbl_t) {
            val_t = m.arg(phi, 4);
        } else if (m.arg(phi, 5) == blk_lbl && m.arg(phi, 3) == st.lbl_t) {
            val_t = m.arg(phi, 2);
        } else {
            return false;
        }
        if (!is_const_u32(m, val_t, 0x3F800000u)) return false;   // 1.0f bit pattern

        // is_lit must ONLY be used by br1 and lnot
        if (m.use_count[st.is_lit_id] != 2u) return false;

        st.phi_idx = m1_idx + 1u;
        st.phi_id = m.arg(phi, 1);
        st.const_1f_u32 = val_t;
        st.not_idx = m1_idx + 2u;
        st.lbl_m2 = m.arg(sm2, 0);
        return true;
    };

    StageMatch st1{}, st2{};
    if (!match_stage(blk_s1, s1_end, lbl_s1, lbl_s2, st1)) return false;
    if (!match_stage(blk_s2, s2_end, lbl_s2, lbl_s3, st2)) return false;
    if (st1.hi16_id != st2.hi16_id) return false;

    // Verify blk_s3 branches to st2.lbl_m2, st2.lbl_m2 has 1 Phi referencing st2.phi_id and branches to st1.lbl_m2,
    // and st1.lbl_m2 has 1 Phi referencing st1.phi_id.
    if (s3_end < blk_s3 + 10u || m.insns[s3_end - 1u].op != 249u || m.arg(m.insns[s3_end - 1u], 0) != st2.lbl_m2)
        return false;
    if (st2.lbl_m2 >= m.bound || m.def_idx[st2.lbl_m2] < 0 || st1.lbl_m2 >= m.bound || m.def_idx[st1.lbl_m2] < 0)
        return false;
    const uint32_t m2_2_idx = (uint32_t)m.def_idx[st2.lbl_m2];
    const uint32_t m2_1_idx = (uint32_t)m.def_idx[st1.lbl_m2];
    if (m.block_end(m2_2_idx) != m2_2_idx + 3u || m.insns[m2_2_idx + 1u].op != 245u ||
        m.insns[m2_2_idx + 2u].op != 249u || m.arg(m.insns[m2_2_idx + 2u], 0) != st1.lbl_m2)
        return false;
    if (m.insns[m2_1_idx + 1u].op != 245u) return false;
    if (m.use_count[st1.phi_id] != 1u || m.use_count[st2.phi_id] != 1u) return false;

    // 3. Extract uniform buffer c_f32_var, ptr_uni_f32, struct_zero_u32, f32_16_id from hi16_id,
    //    and extract lo_idx_id (c4[254]) from blk_s3's final `Fma(sum, 0.0625, -lo)` remap!
    const Insn* hi16_def = m.def_of(st1.hi16_id);
    if (!hi16_def || hi16_def->op != 133u || hi16_def->wc != 5u) return false;   // OpFMul
    uint32_t hi_ld_id = 0, f32_16_id = 0;
    if (is_const_f32_bits(m, m.arg(*hi16_def, 3), 0x41800000u)) {   // 16.0f
        hi_ld_id = m.arg(*hi16_def, 2);
        f32_16_id = m.arg(*hi16_def, 3);
    } else if (is_const_f32_bits(m, m.arg(*hi16_def, 2), 0x41800000u)) {
        hi_ld_id = m.arg(*hi16_def, 3);
        f32_16_id = m.arg(*hi16_def, 2);
    } else {
        return false;
    }
    const Insn* hi_ld = m.def_of(hi_ld_id);
    if (!hi_ld || hi_ld->op != 61u) return false;
    const Insn* hi_ac = m.def_of(m.arg(*hi_ld, 2));
    if (!hi_ac || hi_ac->op != 65u || hi_ac->wc != 6u) return false;
    const uint32_t ptr_uni_f32_ty = m.arg(*hi_ac, 0);
    const uint32_t c_f32_var = m.arg(*hi_ac, 2);
    const uint32_t struct_zero_u32 = m.arg(*hi_ac, 3);
    const uint32_t hi_idx_id = m.arg(*hi_ac, 4);
    auto bit_f = m.bind_of.find(c_f32_var);
    if (bit_f == m.bind_of.end()) return false;
    const uint32_t cbuf_binding = bit_f->second;

    uint32_t lo_idx_id = 0, s3_sum_id = 0, s3_fma_id = 0, s3_neg_lo_id = 0;
    for (uint32_t i = blk_s3 + 1u; i < s3_end; i++) {
        const Insn& in = m.insns[i];
        // OpExtInst %f32 %glsl Fma(50) %sum %f32_0_0625 %neg_lo
        if (in.op != 12u || in.wc != 8u || m.arg(in, 2) != m.glsl450_id || m.arg(in, 3) != 50u) continue;
        uint32_t cand_sum = 0;
        if (is_const_f32_bits(m, m.arg(in, 5), 0x3D800000u)) cand_sum = m.arg(in, 4);
        else if (is_const_f32_bits(m, m.arg(in, 4), 0x3D800000u)) cand_sum = m.arg(in, 5);
        else continue;
        const Insn* neg_bc = m.def_of(m.arg(in, 6));
        if (!neg_bc || neg_bc->op != 124u) continue;
        const Insn* neg_xor = m.def_of(m.arg(*neg_bc, 2));
        if (!neg_xor || neg_xor->op != 198u || neg_xor->wc != 5u) continue;
        uint32_t lo_u_ld_id = 0;
        if (is_const_u32(m, m.arg(*neg_xor, 3), 0x80000000u)) lo_u_ld_id = m.arg(*neg_xor, 2);
        else if (is_const_u32(m, m.arg(*neg_xor, 2), 0x80000000u)) lo_u_ld_id = m.arg(*neg_xor, 3);
        else continue;
        const Insn* lo_ld = m.def_of(lo_u_ld_id);
        if (!lo_ld || lo_ld->op != 61u) continue;
        const Insn* lo_ac = m.def_of(m.arg(*lo_ld, 2));
        if (!lo_ac || lo_ac->op != 65u || lo_ac->wc != 6u) continue;
        auto bit_u = m.bind_of.find(m.arg(*lo_ac, 2));
        if (bit_u == m.bind_of.end() || bit_u->second != cbuf_binding) continue;
        if (m.arg(*lo_ac, 4) != hi_idx_id && m.const_u32.count(m.arg(*lo_ac, 4))) {
            lo_idx_id = m.arg(*lo_ac, 4);
            s3_sum_id = cand_sum;
            s3_fma_id = m.arg(in, 1);
            s3_neg_lo_id = m.arg(in, 6);
            break;
        }
    }
    if (!lo_idx_id || !s3_sum_id || !s3_fma_id) return false;

    // 3b. Prove BOTH sound-early-out invariants before injecting early-out-to-0.0f:
    //     (a) Remaining tap weights: sum2 = sum1 + delta2 with 0 <= delta2 <= 4.0,
    //         and s3_sum = sum2 + delta3 with 0 <= delta3 <= 4.0 (so remaining after Stage 1 <= 8.0).
    //     (b) blk_s3's Fma(s3_sum, 0.0625, -lo) output is clamped >= 0.0f (NMax/FMax/NClamp/FClamp)
    //         before feeding st2.lbl_m2's merge OpPhi!
    struct DeltaBound {
        bool valid = false;
        bool has_prev = false;
        double min_d = 0.0;
        double max_d = 0.0;
    };
    auto eval_stage_delta = [&](uint32_t root_id, uint32_t prev_sum_id, uint32_t stage_blk, uint32_t stage_end,
                                const std::unordered_set<uint32_t>& stage_gathers) -> DeltaBound {
        std::unordered_map<uint32_t, DeltaBound> memo;
        auto eval = [&](auto& self, uint32_t id, int depth) -> DeltaBound {
            if (depth > 32) return {};
            if (auto it = memo.find(id); it != memo.end()) return it->second;
            if (id == prev_sum_id) return memo[id] = {true, true, 0.0, 0.0};
            if (auto cf = m.const_f32_bits.find(id); cf != m.const_f32_bits.end()) {
                const float v = std::bit_cast<float>(cf->second);
                if (!std::isfinite(v)) return {};
                return memo[id] = {true, false, (double)v, (double)v};
            }
            const Insn* d = m.def_of(id);
            if (!d) return {};
            const uint32_t di = (uint32_t)m.def_idx[id];
            if (di <= stage_blk || di >= stage_end) return {};

            auto add_b = [](DeltaBound a, DeltaBound b) -> DeltaBound {
                if (!a.valid || !b.valid || (a.has_prev && b.has_prev)) return {};
                return {true, a.has_prev || b.has_prev, a.min_d + b.min_d, a.max_d + b.max_d};
            };
            auto mul_b = [](DeltaBound a, DeltaBound b) -> DeltaBound {
                if (!a.valid || !b.valid || a.has_prev || b.has_prev) return {};
                const bool a_const = (a.min_d == a.max_d && a.min_d >= 0.0);
                const bool b_const = (b.min_d == b.max_d && b.min_d >= 0.0);
                if (a_const) return {true, false, a.min_d * b.min_d, a.min_d * b.max_d};
                if (b_const) return {true, false, b.min_d * a.min_d, b.min_d * a.max_d};
                return {};
            };

            DeltaBound res{};
            if (d->op == 83u && d->wc == 4u) {   // OpCopyObject
                res = self(self, m.arg(*d, 2), depth + 1);
            } else if (d->op == 81u && d->wc == 5u) {   // OpCompositeExtract %f32 %vec comp
                const uint32_t vec_id = m.arg(*d, 2);
                const uint32_t comp = m.arg(*d, 3);
                auto eval_vec_comp = [&](auto& vself, uint32_t vid, uint32_t c, int vdepth) -> DeltaBound {
                    if (vdepth > 16 || c >= 4u) return {};
                    if (stage_gathers.count(vid)) return {true, false, 0.0, 1.0};
                    const Insn* vd = m.def_of(vid);
                    if (!vd) return {};
                    if (vd->op == 44u && vd->wc == 7u) {   // OpConstantComposite vec4
                        auto it = m.const_f32_bits.find(m.arg(*vd, 2u + c));
                        if (it == m.const_f32_bits.end()) return {};
                        const float v = std::bit_cast<float>(it->second);
                        if (!std::isfinite(v)) return {};
                        return {true, false, (double)v, (double)v};
                    }
                    const uint32_t vdi = (uint32_t)m.def_idx[vid];
                    if (vdi <= stage_blk || vdi >= stage_end) return {};
                    if (vd->op == 129u && vd->wc == 5u)   // OpFAdd vec4
                        return add_b(vself(vself, m.arg(*vd, 2), c, vdepth + 1), vself(vself, m.arg(*vd, 3), c, vdepth + 1));
                    if (vd->op == 133u && vd->wc == 5u)   // OpFMul vec4
                        return mul_b(vself(vself, m.arg(*vd, 2), c, vdepth + 1), vself(vself, m.arg(*vd, 3), c, vdepth + 1));
                    if (vd->op == 142u && vd->wc == 5u)   // OpVectorTimesScalar
                        return mul_b(vself(vself, m.arg(*vd, 2), c, vdepth + 1), self(self, m.arg(*vd, 3), depth + 1));
                    return {};
                };
                res = eval_vec_comp(eval_vec_comp, vec_id, comp, 0);
            } else if (d->op == 129u && d->wc == 5u) {   // OpFAdd
                res = add_b(self(self, m.arg(*d, 2), depth + 1), self(self, m.arg(*d, 3), depth + 1));
            } else if (d->op == 133u && d->wc == 5u) {   // OpFMul
                res = mul_b(self(self, m.arg(*d, 2), depth + 1), self(self, m.arg(*d, 3), depth + 1));
            } else if (d->op == 12u && d->wc == 8u && m.arg(*d, 2) == m.glsl450_id && m.arg(*d, 3) == 50u) {   // Fma
                res = add_b(mul_b(self(self, m.arg(*d, 4), depth + 1), self(self, m.arg(*d, 5), depth + 1)),
                            self(self, m.arg(*d, 6), depth + 1));
            } else if (d->op == 148u && d->wc == 5u) {   // OpDot(vec4, vec4)
                const uint32_t a = m.arg(*d, 2), b = m.arg(*d, 3);
                uint32_t g_id = 0, w_id = 0;
                if (stage_gathers.count(a)) { g_id = a; w_id = b; }
                else if (stage_gathers.count(b)) { g_id = b; w_id = a; }
                if (g_id) {
                    const Insn* wd = m.def_of(w_id);
                    if (wd && wd->op == 44u && wd->wc == 7u) {   // OpConstantComposite vec4
                        double wsum = 0.0;
                        bool ok = true;
                        for (uint32_t c = 0; c < 4u; c++) {
                            auto it = m.const_f32_bits.find(m.arg(*wd, 2u + c));
                            if (it == m.const_f32_bits.end()) { ok = false; break; }
                            const float wv = std::bit_cast<float>(it->second);
                            if (!std::isfinite(wv) || wv < 0.0f) { ok = false; break; }
                            wsum += (double)wv;
                        }
                        if (ok) res = {true, false, 0.0, wsum};
                    }
                }
            }
            return memo[id] = res;
        };
        return eval(eval, root_id, 0);
    };

    std::unordered_set<uint32_t> s2_gathers, s3_gathers;
    for (uint32_t k = 3u; k < 5u; k++) s2_gathers.insert(m.arg(m.insns[gathers[k].insn_idx], 1));
    for (uint32_t k = 5u; k < 9u; k++) s3_gathers.insert(m.arg(m.insns[gathers[k].insn_idx], 1));
    const DeltaBound d2 = eval_stage_delta(st2.sum_id, st1.sum_id, blk_s2, s2_end, s2_gathers);
    const DeltaBound d3 = eval_stage_delta(s3_sum_id, st2.sum_id, blk_s3, s3_end, s3_gathers);
    if (!d2.valid || !d2.has_prev || d2.min_d < -1e-5 || d2.max_d > 4.0 + 1e-4) return false;
    if (!d3.valid || !d3.has_prev || d3.min_d < -1e-5 || d3.max_d > 4.0 + 1e-4) return false;
    if (d2.max_d + d3.max_d > 8.0 + 1e-4) return false;

    // Verify blk_s3's output into st2.lbl_m2's OpPhi comes from s3_fma_id through a >= 0.0f clamp.
    const Insn& m2_2_phi = m.insns[m2_2_idx + 1u];
    uint32_t s3_phi_val = 0;
    for (uint32_t k = 2u; k + 1u < (uint32_t)m2_2_phi.wc - 1u; k += 2u) {
        if (m.arg(m2_2_phi, k + 1u) == lbl_s3) { s3_phi_val = m.arg(m2_2_phi, k); break; }
    }
    if (!s3_phi_val) return false;

    auto is_f32_zero = [&](uint32_t id) -> bool {
        auto it = m.const_f32_bits.find(id);
        return it != m.const_f32_bits.end() && (it->second == 0x00000000u || it->second == 0x80000000u);
    };
    auto is_f32_nonneg_const = [&](uint32_t id) -> bool {
        auto it = m.const_f32_bits.find(id);
        if (it == m.const_f32_bits.end()) return false;
        const float v = std::bit_cast<float>(it->second);
        return std::isfinite(v) && v >= 0.0f;
    };
    auto is_nonneg_scale = [&](auto& sself, uint32_t id, int depth) -> bool {
        if (depth > 8) return false;
        if (is_f32_nonneg_const(id)) return true;
        const Insn* d = m.def_of(id);
        if (!d) return false;
        if (d->op == 12u && d->wc == 6u && m.arg(*d, 2) == m.glsl450_id && m.arg(*d, 3) == 4u /*FAbs*/) return true;
        if (d->op == 12u && d->wc == 7u && m.arg(*d, 2) == m.glsl450_id &&
            (m.arg(*d, 3) == 80u /*NMax*/ || m.arg(*d, 3) == 40u /*FMax*/)) {
            return is_f32_nonneg_const(m.arg(*d, 4)) || is_f32_nonneg_const(m.arg(*d, 5));
        }
        if (d->op == 136u && d->wc == 5u) {   // OpFDiv(pos_const, hi - lo)
            if (!is_f32_nonneg_const(m.arg(*d, 2))) return false;
            const Insn* den = m.def_of(m.arg(*d, 3));
            if (den && den->op == 131u && den->wc == 5u && m.arg(*den, 2) == hi_ld_id) return true;   // FSub(hi, lo)
            if (den && den->op == 129u && den->wc == 5u &&
                ((m.arg(*den, 2) == hi_ld_id && m.arg(*den, 3) == s3_neg_lo_id) ||
                 (m.arg(*den, 3) == hi_ld_id && m.arg(*den, 2) == s3_neg_lo_id)))
                return true;
            return sself(sself, m.arg(*d, 3), depth + 1);
        }
        if (d->op == 133u && d->wc == 5u)
            return sself(sself, m.arg(*d, 2), depth + 1) && sself(sself, m.arg(*d, 3), depth + 1);
        return false;
    };
    auto check_clamped_from_fma = [&](auto& self, uint32_t cur, bool seen_ge0_clamp, int depth) -> bool {
        if (depth > 16) return false;
        if (cur == s3_fma_id) return seen_ge0_clamp;
        const Insn* d = m.def_of(cur);
        if (!d) return false;
        const uint32_t di = (uint32_t)m.def_idx[cur];
        if (di <= blk_s3 || di >= s3_end) return false;
        if (d->op == 124u && d->wc == 4u) return self(self, m.arg(*d, 2), seen_ge0_clamp, depth + 1);   // OpBitcast
        if (d->op == 83u && d->wc == 4u) return self(self, m.arg(*d, 2), seen_ge0_clamp, depth + 1);    // OpCopyObject
        if (d->op == 169u && d->wc == 6u) {   // OpSelect(IsNan(x), 0.0f, x)
            const Insn* isn = m.def_of(m.arg(*d, 2));
            if (isn && isn->op == 156u && m.arg(*isn, 2) == m.arg(*d, 4) && is_f32_zero(m.arg(*d, 3)))
                return self(self, m.arg(*d, 4), seen_ge0_clamp, depth + 1);
            return false;
        }
        if (d->op == 12u && m.arg(*d, 2) == m.glsl450_id) {
            const uint32_t op = m.arg(*d, 3);
            if ((op == 80u /*NMax*/ || op == 40u /*FMax*/) && d->wc == 7u) {
                if (is_f32_zero(m.arg(*d, 4))) return self(self, m.arg(*d, 5), true, depth + 1);
                if (is_f32_zero(m.arg(*d, 5))) return self(self, m.arg(*d, 4), true, depth + 1);
                return false;
            }
            if ((op == 79u /*NMin*/ || op == 37u /*FMin*/) && d->wc == 7u) {
                if (is_f32_nonneg_const(m.arg(*d, 4))) return self(self, m.arg(*d, 5), seen_ge0_clamp, depth + 1);
                if (is_f32_nonneg_const(m.arg(*d, 5))) return self(self, m.arg(*d, 4), seen_ge0_clamp, depth + 1);
                return false;
            }
            if ((op == 81u /*NClamp*/ || op == 43u /*FClamp*/) && d->wc == 8u) {
                if (is_f32_zero(m.arg(*d, 5)) && is_f32_nonneg_const(m.arg(*d, 6)))
                    return self(self, m.arg(*d, 4), true, depth + 1);
                return false;
            }
            if (op == 50u /*Fma*/ && d->wc == 8u && seen_ge0_clamp && is_f32_zero(m.arg(*d, 6))) {
                if (is_nonneg_scale(is_nonneg_scale, m.arg(*d, 5), 0))
                    return self(self, m.arg(*d, 4), true, depth + 1);
                if (is_nonneg_scale(is_nonneg_scale, m.arg(*d, 4), 0))
                    return self(self, m.arg(*d, 5), true, depth + 1);
            }
            return false;
        }
        if (seen_ge0_clamp && d->op == 133u && d->wc == 5u) {   // OpFMul by nonneg scale before clamp
            if (is_nonneg_scale(is_nonneg_scale, m.arg(*d, 3), 0))
                return self(self, m.arg(*d, 2), true, depth + 1);
            if (is_nonneg_scale(is_nonneg_scale, m.arg(*d, 2), 0))
                return self(self, m.arg(*d, 3), true, depth + 1);
            return false;
        }
        if (seen_ge0_clamp && d->op == 136u && d->wc == 5u) {   // OpFDiv by nonneg scale before clamp
            if (is_nonneg_scale(is_nonneg_scale, m.arg(*d, 3), 0))
                return self(self, m.arg(*d, 2), true, depth + 1);
            return false;
        }
        return false;
    };
    if (!check_clamped_from_fma(check_clamped_from_fma, s3_phi_val, false, 0)) return false;

    // 4. Opt 1A-(b): Find the 9 identical `OpLoad -> OpImage -> OpImageQuerySizeLod -> OpConvertUToF -> OpFDiv`
    //    chains for tex_var across {blk_s1, blk_s2, blk_s3}.
    struct QSizeChain {
        uint32_t start_idx = 0;   // OpLoad
        uint32_t res_id = 0;      // OpFDiv result
        uint32_t ids[5] = {};
        uint32_t lod_id = 0;
        uint32_t num_id = 0;
    };
    std::vector<QSizeChain> qchains;
    const std::pair<uint32_t, uint32_t> pcf_ranges[3] = {{blk_s1, s1_end}, {blk_s2, s2_end}, {blk_s3, s3_end}};
    for (auto [bs, be] : pcf_ranges) {
        for (uint32_t i = bs + 1u; i + 4u < be; i++) {
            const Insn& i0 = m.insns[i];
            const Insn& i1 = m.insns[i + 1u];
            const Insn& i2 = m.insns[i + 2u];
            const Insn& i3 = m.insns[i + 3u];
            const Insn& i4 = m.insns[i + 4u];
            if (i0.op != 61u || m.arg(i0, 2) != tex_var) continue;
            if (i1.op != 100u || m.arg(i1, 2) != m.arg(i0, 1)) continue;
            if (i2.op != 103u || m.arg(i2, 2) != m.arg(i1, 1)) continue;
            if (i3.op != 112u || m.arg(i3, 2) != m.arg(i2, 1)) continue;
            if (i4.op != 136u || m.arg(i4, 3) != m.arg(i3, 1)) continue;
            qchains.push_back(
                {i, m.arg(i4, 1), {m.arg(i0, 1), m.arg(i1, 1), m.arg(i2, 1), m.arg(i3, 1), m.arg(i4, 1)},
                 m.arg(i2, 3), m.arg(i4, 2)});
        }
    }

    std::unordered_map<uint32_t, uint32_t> id_remap;
    std::unordered_set<uint32_t> skip_insns;
    std::unordered_set<uint32_t> dead_ids;
    uint32_t qsize_hoisted = 0;
    if (qchains.size() >= 2u && qchains[0].start_idx > blk_s1 && qchains[0].start_idx < s1_end) {
        const uint32_t keep_id = qchains[0].res_id;
        const uint32_t want_lod = qchains[0].lod_id;
        const uint32_t want_num = qchains[0].num_id;
        for (size_t k = 1u; k < qchains.size(); k++) {
            const auto& qc = qchains[k];
            if (qc.lod_id != want_lod || qc.num_id != want_num) continue;
            // Verify intermediates 0..3 are single-use (used only by the next instruction in this 5-insn chain).
            bool safe = true;
            for (int t = 0; t < 4; t++) {
                if (m.use_count[qc.ids[t]] != 1u) safe = false;
            }
            if (!safe) continue;
            for (uint32_t t = 0; t < 5u; t++) {
                skip_insns.insert(qc.start_idx + t);
                dead_ids.insert(qc.ids[t]);
            }
            id_remap[qc.res_id] = keep_id;
            qsize_hoisted++;
        }
    }

    // 5. Opt 1A-(c): Find the pre-sky-return block (e.g. %68) containing OpImageGather whose sky branch
    //    exits via OpReturn without using any of its results, and sink its body into the non-sky merge block (%71).
    uint32_t sink_src_start = UINT32_MAX, sink_src_end = UINT32_MAX;   // exclusive of SelectionMerge+BranchCond
    uint32_t sink_dst_lbl_idx = UINT32_MAX;
    bool do_sky_sink = false;
    for (uint32_t bi = m.fn_start + 1u; bi < blk_s1;) {
        if (m.insns[bi].op != 248u) { bi++; continue; }
        const uint32_t be = m.block_end(bi);
        const uint32_t blk_lbl = m.arg(m.insns[bi], 0);
        if (be >= bi + 4u && m.insns[be - 2u].op == 247u && m.insns[be - 1u].op == 250u) {
            const uint32_t merge_lbl = m.arg(m.insns[be - 2u], 0);
            const uint32_t cond_id = m.arg(m.insns[be - 1u], 0);
            const uint32_t t_lbl = m.arg(m.insns[be - 1u], 1);
            const uint32_t f_lbl = m.arg(m.insns[be - 1u], 2);
            uint32_t sky_lbl = 0;
            if (f_lbl == merge_lbl && t_lbl != merge_lbl) sky_lbl = t_lbl;
            else if (t_lbl == merge_lbl && f_lbl != merge_lbl) sky_lbl = f_lbl;

            if (sky_lbl && sky_lbl < m.bound && m.def_idx[sky_lbl] >= 0 && merge_lbl < m.bound &&
                m.def_idx[merge_lbl] >= 0) {
                const uint32_t sky_idx = (uint32_t)m.def_idx[sky_lbl];
                const uint32_t sky_end = m.block_end(sky_idx);
                const uint32_t merge_idx = (uint32_t)m.def_idx[merge_lbl];
                const uint32_t merge_end = m.block_end(merge_idx);

                // Verify sky_lbl returns unconditionally (OpReturn or OpBranch -> OpReturn-only block)
                uint32_t sky_ret_idx = UINT32_MAX, sky_ret_end = UINT32_MAX;
                bool sky_returns = false;
                if (sky_end > sky_idx + 1u) {
                    const Insn& sky_term = m.insns[sky_end - 1u];
                    if (sky_term.op == 253u) {
                        sky_returns = true;
                    } else if (sky_term.op == 249u) {
                        const uint32_t rl = m.arg(sky_term, 0);
                        if (rl < m.bound && m.def_idx[rl] >= 0) {
                            const uint32_t ridx = (uint32_t)m.def_idx[rl];
                            const uint32_t rend = m.block_end(ridx);
                            if (rend == ridx + 2u && m.insns[ridx + 1u].op == 253u) {
                                sky_returns = true;
                                sky_ret_idx = ridx;
                                sky_ret_end = rend;
                            }
                        }
                    }
                }

                // Verify merge_lbl has no OpPhi and no OpPhi in the entire function references blk_lbl
                bool merge_has_phi = (merge_idx + 1u < merge_end && m.insns[merge_idx + 1u].op == 245u);
                bool any_phi_refs_src = false;
                if (sky_returns && !merge_has_phi) {
                    for (uint32_t k = m.fn_start; k < m.fn_end && !any_phi_refs_src; k++) {
                        if (m.insns[k].op != 245u) continue;
                        for (uint32_t p = 3u; p < (uint32_t)m.insns[k].wc - 1u; p += 2u) {
                            if (m.arg(m.insns[k], p) == blk_lbl) any_phi_refs_src = true;
                        }
                    }
                }

                if (sky_returns && !merge_has_phi && !any_phi_refs_src) {
                    // Check all body insns of bi: must contain OpImageGather, all must be pure & readonly,
                    // and none of their defined IDs may be used by cond_id or inside sky_lbl / sky_ret.
                    bool has_gather = false, all_pure = true;
                    std::unordered_set<uint32_t> src_defs;
                    for (uint32_t k = bi + 1u; k < be - 2u; k++) {
                        const Insn& in = m.insns[k];
                        if (in.op == 96u) has_gather = true;
                        if (!is_pure_side_effect_free_op(in.op)) { all_pure = false; break; }
                        if (in.op == 61u && !is_readonly_storage_ptr(m, m.arg(in, 2))) { all_pure = false; break; }
                        const uint32_t rid = result_id_of(code + in.off, in.wc);
                        if (rid) src_defs.insert(rid);
                    }
                    if (has_gather && all_pure && !src_defs.count(cond_id)) {
                        bool used_in_sky = false;
                        auto check_range = [&](uint32_t rs, uint32_t re) {
                            for (uint32_t k = rs; k < re && !used_in_sky; k++) {
                                if (!walk_ids(m, m.insns[k], [&](uint32_t, uint32_t id, bool is_def) {
                                        if (!is_def && src_defs.count(id)) used_in_sky = true;
                                    }))
                                    used_in_sky = true;
                            }
                        };
                        check_range(sky_idx + 1u, sky_end);
                        if (sky_ret_idx != UINT32_MAX) check_range(sky_ret_idx + 1u, sky_ret_end);
                        if (!used_in_sky) {
                            sink_src_start = bi + 1u;
                            sink_src_end = be - 2u;
                            sink_dst_lbl_idx = merge_idx;
                            do_sky_sink = true;
                            break;
                        }
                    }
                }
            }
        }
        bi = be;
    }

    // 6. Allocate fresh SSA IDs for Target 1A rewrite.
    uint32_t next_id = m.bound;
    auto alloc_id = [&]() -> uint32_t { return next_id++; };

    const uint32_t id_u32_0 = alloc_id();
    const uint32_t id_f32_0 = alloc_id();
    const uint32_t id_f32_8 = !aggressive_zero_stage1 ? alloc_id() : 0u;
    const uint32_t id_f32_n8 = aggressive_zero_stage1 ? alloc_id() : 0u;
    const uint32_t id_f32_n4 = alloc_id();

    const uint32_t id_lo_ac = alloc_id();
    const uint32_t id_lo_ld = alloc_id();
    const uint32_t id_lo16 = alloc_id();
    const uint32_t id_s1_aux = alloc_id();
    const uint32_t id_s1_th = aggressive_zero_stage1 ? alloc_id() : 0u;
    const uint32_t id_z1 = alloc_id();
    const uint32_t id_early1 = alloc_id();
    const uint32_t id_val1 = alloc_id();

    const uint32_t id_th2_raw = alloc_id();
    const uint32_t id_th2 = alloc_id();
    const uint32_t id_z2 = alloc_id();
    const uint32_t id_early2 = alloc_id();
    const uint32_t id_val2 = alloc_id();

    // 7. Emit rewritten module into `out`.
    out.clear();
    out.reserve(m.words + 128u);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    auto emit_remapped = [&](const Insn& in) {
        if (id_remap.empty()) {
            for (uint32_t k = 0; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);
            return;
        }
        std::vector<uint32_t> ops(in.wc - 1u);
        for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
        walk_ids(m, in, [&](uint32_t wi, uint32_t id, bool is_def) {
            if (!is_def) {
                auto it = id_remap.find(id);
                if (it != id_remap.end()) ops[wi - 1u] = it->second;
            }
        });
        emit_vec(out, in.op, ops);
    };

    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];

        if (i == m.first_fn_idx) {
            emit(out, 43u, {m.u32_ty, id_u32_0, 0u});
            emit(out, 43u, {m.f32_ty, id_f32_0, 0x00000000u});
            if (!aggressive_zero_stage1) {
                emit(out, 43u, {m.f32_ty, id_f32_8, 0x41000000u});    // +8.0f
            } else {
                emit(out, 43u, {m.f32_ty, id_f32_n8, 0xC1000000u});   // -8.0f
            }
            emit(out, 43u, {m.f32_ty, id_f32_n4, 0xC0800000u});       // -4.0f
        }

        // Drop OpDecorate / OpName on dead hoisted QSize IDs
        if ((in.op == 71u || in.op == 5u) && in.wc >= 2u && dead_ids.count(m.arg(in, 0))) continue;

        // Skip hoisted QSize chains and sunk sky-gather source insns
        if (skip_insns.count(i)) continue;
        if (do_sky_sink && i >= sink_src_start && i < sink_src_end) continue;

        // Stage 1: inject lo16 + fully-shadowed early-out right before OpSelectionMerge %146
        if (i == s1_end - 2u) {
            emit(out, 65u, {ptr_uni_f32_ty, id_lo_ac, c_f32_var, struct_zero_u32, lo_idx_id});
            emit(out, 61u, {m.f32_ty, id_lo_ld, id_lo_ac});
            emit(out, 133u, {m.f32_ty, id_lo16, id_lo_ld, f32_16_id});
            if (!aggressive_zero_stage1) {
                emit(out, 129u, {m.f32_ty, id_s1_aux, st1.sum_id, id_f32_8});            // sum1 + 8.0
                emit(out, 188u, {m.bool_ty, id_z1, id_s1_aux, id_lo16});                 // <= lo*16 (lossless)
            } else {
                emit(out, 129u, {m.f32_ty, id_s1_aux, id_lo16, id_f32_n8});              // lo*16 - 8.0
                emit(out, 12u, {m.f32_ty, id_s1_th, m.glsl450_id, 80u, id_f32_0, id_s1_aux});   // NMax(0, lo*16 - 8)
                emit(out, 188u, {m.bool_ty, id_z1, st1.sum_id, id_s1_th});               // sum1 <= th1
            }
            emit(out, 166u, {m.bool_ty, id_early1, st1.is_lit_id, id_z1});               // is_lit1 || is_z1
            emit(out, 169u, {m.u32_ty, id_val1, st1.is_lit_id, st1.const_1f_u32, id_u32_0});
        }
        if (i == st1.br1_idx) {
            emit(out, 250u, {id_early1, st1.lbl_t, st1.lbl_m1});
            continue;
        }
        if (i == st1.phi_idx) {
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
            if (ops[3] == st1.lbl_t) ops[2] = id_val1;
            else ops[4] = id_val1;
            emit_vec(out, 245u, ops);
            continue;
        }
        if (i == st1.not_idx) {
            emit(out, 168u, {m.bool_ty, m.arg(in, 1), id_early1});
            continue;
        }

        // Stage 2: inject symmetric-cross fully-shadowed early-out right before OpSelectionMerge %149
        if (i == s2_end - 2u) {
            emit(out, 129u, {m.f32_ty, id_th2_raw, id_lo16, id_f32_n4});                 // lo*16 - 4.0
            emit(out, 12u, {m.f32_ty, id_th2, m.glsl450_id, 80u, id_f32_0, id_th2_raw}); // NMax(0, lo*16 - 4)
            emit(out, 188u, {m.bool_ty, id_z2, st2.sum_id, id_th2});                     // sum2 <= th2
            emit(out, 166u, {m.bool_ty, id_early2, st2.is_lit_id, id_z2});               // is_lit2 || is_z2
            emit(out, 169u, {m.u32_ty, id_val2, st2.is_lit_id, st2.const_1f_u32, id_u32_0});
        }
        if (i == st2.br1_idx) {
            emit(out, 250u, {id_early2, st2.lbl_t, st2.lbl_m1});
            continue;
        }
        if (i == st2.phi_idx) {
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
            if (ops[3] == st2.lbl_t) ops[2] = id_val2;
            else ops[4] = id_val2;
            emit_vec(out, 245u, ops);
            continue;
        }
        if (i == st2.not_idx) {
            emit(out, 168u, {m.bool_ty, m.arg(in, 1), id_early2});
            continue;
        }

        emit_remapped(in);

        // Emit sunk sky-gather instructions immediately after OpLabel %71
        if (do_sky_sink && i == sink_dst_lbl_idx) {
            for (uint32_t k = sink_src_start; k < sink_src_end; k++) {
                emit_remapped(m.insns[k]);
            }
        }
    }

    if (report) {
        report->csm_pcf_matched = true;
        report->csm_shadow_early_out = true;
        report->csm_aggressive_s1 = aggressive_zero_stage1;
        report->csm_qsize_hoisted = qsize_hoisted;
        report->csm_sky_gather_sunk = do_sky_sink;
    }
    return true;
}

// ============================================================================
// Target 1B: Projected Box 3x3 Shadow Mask (9x OpImageSampleDrefImplicitLod)
// ============================================================================
inline bool try_optimize_box_3x3_pcf(const ParsedModule& m, std::vector<uint32_t>& out, Report* report) {
    const uint32_t* code = m.code;

    // 1. Find a block containing EXACTLY 9 OpImageSampleDrefImplicitLod (opcode 89) on the same depth texture & dref.
    struct SampleTap {
        uint32_t cc_idx = 0;     // OpCompositeConstruct %f32x2 %x %y
        uint32_t ld_idx = 0;     // OpLoad %si_ty %tex_var
        uint32_t samp_idx = 0;   // OpImageSampleDrefImplicitLod
        uint32_t samp_id = 0;
        uint32_t x_id = 0;
        uint32_t y_id = 0;
        bool is_corner = false;
    };

    uint32_t blk_main = UINT32_MAX, blk_main_end = UINT32_MAX;
    std::vector<SampleTap> taps;
    uint32_t tex_var = 0, dref_id = 0;

    for (uint32_t bi = m.fn_start + 1u; bi < m.fn_end;) {
        if (m.insns[bi].op != 248u) { bi++; continue; }
        const uint32_t be = m.block_end(bi);
        std::vector<SampleTap> cand;
        bool ok = true;
        uint32_t tv = 0, dr = 0;

        for (uint32_t i = bi + 1u; i < be; i++) {
            const Insn& in = m.insns[i];
            if (in.op == 245u) { ok = false; break; }   // no OpPhi
            if (in.op == 89u) {                          // OpImageSampleDrefImplicitLod
                if (in.wc != 6u) { ok = false; break; }
                const uint32_t ld_id = m.arg(in, 2);
                const uint32_t cc_id = m.arg(in, 3);
                const uint32_t dr_id = m.arg(in, 4);
                const Insn* ld = m.def_of(ld_id);
                const Insn* cc = m.def_of(cc_id);
                if (!ld || ld->op != 61u || !cc || cc->op != 80u || cc->wc != 5u) { ok = false; break; }
                const uint32_t ldi = (uint32_t)m.def_idx[ld_id];
                const uint32_t cci = (uint32_t)m.def_idx[cc_id];
                if (ldi <= bi || ldi >= be || cci <= bi || cci >= be) { ok = false; break; }
                if (m.use_count[ld_id] != 1u || m.use_count[cc_id] != 1u) { ok = false; break; }
                if (!tv) { tv = m.arg(*ld, 2); dr = dr_id; }
                else if (m.arg(*ld, 2) != tv || dr_id != dr) { ok = false; break; }
                cand.push_back({cci, ldi, i, m.arg(in, 1), m.arg(*cc, 2), m.arg(*cc, 3), false});
            } else if (in.op == 87u || in.op == 91u || in.op == 93u ||
                       (in.op >= 207u && in.op <= 215u) ||   // derivatives
                       in.op == 252u || in.op == 5380u || in.op == 4416u || in.op == 99u ||
                       (in.op >= 224u && in.op <= 242u) || in.op == 57u) {
                ok = false;
                break;
            }
        }
        if (ok && cand.size() == 9u) {
            // Verify block terminates via OpBranch %ret (where %ret is OpReturn-only) or OpReturn
            const Insn& term = m.insns[be - 1u];
            bool valid_term = false;
            if (term.op == 253u) {
                valid_term = true;
            } else if (term.op == 249u) {
                const uint32_t rl = m.arg(term, 0);
                if (rl < m.bound && m.def_idx[rl] >= 0) {
                    const uint32_t ridx = (uint32_t)m.def_idx[rl];
                    const uint32_t rend = m.block_end(ridx);
                    if (rend == ridx + 2u && m.insns[ridx + 1u].op == 253u) valid_term = true;
                }
            }
            if (valid_term) {
                blk_main = bi;
                blk_main_end = be;
                taps = std::move(cand);
                tex_var = tv;
                dref_id = dr;
                break;
            }
        }
        bi = be;
    }
    if (blk_main == UINT32_MAX || !tex_var || !dref_id) return false;

    // 2. Verify the 9 taps form a 3x3 grid and structurally identify (u_center, v_center) -> 4 outer corners.
    std::unordered_map<uint32_t, uint32_t> x_cnt, y_cnt;
    for (const auto& t : taps) {
        x_cnt[t.x_id]++;
        y_cnt[t.y_id]++;
    }
    if (x_cnt.size() != 3u || y_cnt.size() != 3u) return false;
    for (const auto& [k, v] : x_cnt) if (v != 3u) return false;
    for (const auto& [k, v] : y_cnt) if (v != 3u) return false;

    auto find_grid_center = [&](const std::unordered_map<uint32_t, uint32_t>& cnts) -> uint32_t {
        // Each grid coordinate is FMul(num_i, inv_w). The center's num_c is the addend (3rd arg)
        // of the Fma producing BOTH other coordinates' numerators (num_c +- w * d).
        uint32_t ids[3]{}, nums[3]{};
        int n = 0;
        uint32_t shared_scale = 0;
        for (const auto& [cid, _] : cnts) {
            ids[n] = cid;
            const Insn* d = m.def_of(cid);
            if (!d || d->op != 133u || d->wc != 5u) return 0u;   // OpFMul
            const uint32_t a = m.arg(*d, 2), b = m.arg(*d, 3);
            if (n == 0) {
                // Tentatively defer picking which operand is shared_scale
                nums[0] = a;
                shared_scale = b;
            } else {
                if (b == shared_scale) {
                    nums[n] = a;
                } else if (a == shared_scale) {
                    nums[n] = b;
                } else if (n == 1 && (a == nums[0] || b == nums[0])) {
                    const uint32_t old_a = nums[0];
                    nums[0] = shared_scale;
                    shared_scale = old_a;
                    nums[1] = (a == shared_scale) ? b : a;
                } else {
                    return 0u;
                }
            }
            n++;
        }
        uint32_t center_id = 0;
        for (int c = 0; c < 3; c++) {
            bool is_base_of_others = true;
            for (int o = 0; o < 3; o++) {
                if (o == c) continue;
                const Insn* od = m.def_of(nums[o]);
                if (!od || od->op != 12u || od->wc != 8u || m.arg(*od, 2) != m.glsl450_id || m.arg(*od, 3) != 50u) {
                    is_base_of_others = false;
                    break;
                }
                if (m.arg(*od, 6) != nums[c]) {
                    is_base_of_others = false;
                    break;
                }
            }
            if (is_base_of_others) {
                if (center_id != 0u) return 0u;
                center_id = ids[c];
            }
        }
        return center_id;
    };

    const uint32_t u_center = find_grid_center(x_cnt);
    const uint32_t v_center = find_grid_center(y_cnt);
    if (!u_center || !v_center) return false;

    uint32_t n_corners = 0;
    std::unordered_set<uint32_t> tap_insn_idxs;
    std::unordered_set<uint32_t> tap_samp_ids;
    uint32_t first_tap_idx = UINT32_MAX, last_tap_idx = 0;
    for (auto& t : taps) {
        t.is_corner = (t.x_id != u_center && t.y_id != v_center);
        if (t.is_corner) n_corners++;
        tap_insn_idxs.insert(t.cc_idx);
        tap_insn_idxs.insert(t.ld_idx);
        tap_insn_idxs.insert(t.samp_idx);
        tap_samp_ids.insert(t.samp_id);
        first_tap_idx = std::min({first_tap_idx, t.cc_idx, t.ld_idx, t.samp_idx});
        last_tap_idx = std::max({last_tap_idx, t.cc_idx, t.ld_idx, t.samp_idx});
    }
    if (n_corners != 4u) return false;

    // Collect any non-tap instructions interleaved in [first_tap_idx, last_tap_idx] (e.g. %610 = v-dy)
    // and verify they do NOT depend on any tap result!
    std::vector<uint32_t> interleaved_insns;
    for (uint32_t i = first_tap_idx; i <= last_tap_idx; i++) {
        if (tap_insn_idxs.count(i)) continue;
        bool dep_tap = false;
        if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                if (!is_def && tap_samp_ids.count(id)) dep_tap = true;
            }))
            return false;
        if (dep_tap) return false;
        interleaved_insns.push_back(i);
    }

    // 3. Locate the 8-OpFAdd reduction summing all 9 tap_samp_ids into sum9_id (%742).
    std::unordered_set<uint32_t> sum_set = tap_samp_ids;
    std::vector<uint32_t> sum_add_idxs;
    uint32_t sum9_id = 0;
    for (uint32_t i = last_tap_idx + 1u; i < blk_main_end; i++) {
        const Insn& in = m.insns[i];
        if (in.op == 129u && in.wc == 5u && m.arg(in, 0) == m.f32_ty) {   // OpFAdd %f32
            const uint32_t a = m.arg(in, 2), b = m.arg(in, 3);
            if (sum_set.count(a) && sum_set.count(b)) {
                sum_add_idxs.push_back(i);
                sum9_id = m.arg(in, 1);
                sum_set.insert(sum9_id);
            }
        }
    }
    if (sum_add_idxs.size() != 8u || !sum9_id) return false;
    // Verify all 9 taps + 7 intermediate sums are used ONLY inside sum_add_idxs!
    std::unordered_set<uint32_t> sum_add_idx_set(sum_add_idxs.begin(), sum_add_idxs.end());
    for (uint32_t id : sum_set) {
        if (id == sum9_id) continue;
        if (m.use_count[id] != 1u) return false;
    }
    for (uint32_t i = blk_main + 1u; i < blk_main_end; i++) {
        if (sum_add_idx_set.count(i)) continue;
        bool bad = false;
        if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                if (!is_def && id != sum9_id && sum_set.count(id)) bad = true;
            }))
            return false;
        if (bad) return false;
    }

    // 4. Match the shadow blend + common fade weight `fade_w` (%718) + the 2 output stores!
    //    inv_shadow = Fma(sum9_id, -1/9, 1.0)
    //    neg_inv = -inv_shadow (Bitcast(Xor(Bitcast(inv_shadow), 0x80000000)))
    //    out_a = Fma(w_a, neg_inv, 1.0), out_b = Fma(w_b, neg_inv, 1.0)
    //    where w_a and w_b share common multiplicative factor fade_w (%718)!
    uint32_t inv_shadow_id = 0;
    for (uint32_t i = sum_add_idxs.back() + 1u; i < blk_main_end; i++) {
        const Insn& in = m.insns[i];
        if (in.op == 12u && in.wc == 8u && m.arg(in, 2) == m.glsl450_id && m.arg(in, 3) == 50u) {   // Fma
            const uint32_t a = m.arg(in, 4), b = m.arg(in, 5), c = m.arg(in, 6);
            if (!is_const_f32_bits(m, c, 0x3F800000u)) continue;   // +1.0f
            uint32_t k_id = (a == sum9_id) ? b : (b == sum9_id) ? a : 0u;
            if (!k_id) continue;
            auto it = m.const_f32_bits.find(k_id);
            if (it == m.const_f32_bits.end()) continue;
            const float kv = std::bit_cast<float>(it->second);
            if (std::fabs(kv + (1.0f / 9.0f)) < 1e-5f) {
                inv_shadow_id = m.arg(in, 1);
                break;
            }
        }
    }
    if (!inv_shadow_id) return false;

    auto is_neg_of = [&](uint32_t id, uint32_t src) -> bool {
        const Insn* d = m.def_of(id);
        if (!d) return false;
        if (d->op == 127u && m.arg(*d, 2) == src) return true;   // OpFNegate
        if (d->op == 124u) {
            const Insn* x = m.def_of(m.arg(*d, 2));
            if (x && x->op == 198u && x->wc == 5u) {
                uint32_t u = is_const_u32(m, m.arg(*x, 3), 0x80000000u) ? m.arg(*x, 2)
                           : is_const_u32(m, m.arg(*x, 2), 0x80000000u) ? m.arg(*x, 3) : 0u;
                const Insn* bc = m.def_of(u);
                if (bc && bc->op == 124u && m.arg(*bc, 2) == src) return true;
            }
        }
        return false;
    };

    // Find the two final output FMAs: Fma(w_k, -inv_shadow, 1.0)
    struct OutBlend {
        uint32_t fma_id = 0;
        uint32_t weight_id = 0;
    };
    std::vector<OutBlend> blends;
    for (uint32_t i = (uint32_t)m.def_idx[inv_shadow_id] + 1u; i < blk_main_end; i++) {
        const Insn& in = m.insns[i];
        if (in.op == 12u && in.wc == 8u && m.arg(in, 2) == m.glsl450_id && m.arg(in, 3) == 50u) {
            const uint32_t a = m.arg(in, 4), b = m.arg(in, 5), c = m.arg(in, 6);
            if (!is_const_f32_bits(m, c, 0x3F800000u)) continue;
            if (is_neg_of(a, inv_shadow_id)) blends.push_back({m.arg(in, 1), b});
            else if (is_neg_of(b, inv_shadow_id)) blends.push_back({m.arg(in, 1), a});
        }
    }
    if (blends.size() != 2u) return false;

    // Collect all multiplicative factors of a weight expression (recursing through OpFMul)
    auto collect_mul_factors = [&](uint32_t id, std::unordered_set<uint32_t>& out_set) {
        std::vector<uint32_t> wl{id};
        while (!wl.empty()) {
            const uint32_t cur = wl.back();
            wl.pop_back();
            if (!out_set.insert(cur).second) continue;
            const Insn* d = m.def_of(cur);
            if (d && d->op == 133u && d->wc == 5u) {   // OpFMul
                wl.push_back(m.arg(*d, 2));
                wl.push_back(m.arg(*d, 3));
            }
        }
    };
    std::unordered_set<uint32_t> f0, f1;
    collect_mul_factors(blends[0].weight_id, f0);
    collect_mul_factors(blends[1].weight_id, f1);

    // Pick the latest common multiplicative factor (in blk_main) shared by both weights: that is fade_w (%718)!
    uint32_t fade_w = 0;
    uint32_t best_def = 0;
    for (uint32_t id : f0) {
        if (!f1.count(id)) continue;
        if (id >= m.bound || m.def_idx[id] < 0) continue;
        const uint32_t di = (uint32_t)m.def_idx[id];
        if (di > blk_main && di < blk_main_end && di > best_def) {
            best_def = di;
            fade_w = id;
        }
    }
    if (!fade_w) return false;

    // Collect ALL OpStores in blk_main (must be exactly 2 stores feeding from blends[0] and blends[1]!).
    // The hoisted early-out checks `fade_w == 0.0` (OpFOrdEqual), guaranteeing Fma(w_k, -inv_shadow, 1.0) == 1.0
    // without assuming fade_w >= 0.0.
    auto unwrap_eden_clamp = [&](uint32_t id) -> uint32_t {
        uint32_t cur = id;
        for (int iter = 0; iter < 4; iter++) {
            const Insn* sel = m.def_of(cur);
            if (!sel || sel->op != 169u || sel->wc != 6u) break;   // OpSelect
            const Insn* isn = m.def_of(m.arg(*sel, 2));
            const Insn* nmin = m.def_of(m.arg(*sel, 4));
            if (!isn || isn->op != 156u || !nmin || nmin->op != 12u || nmin->wc != 7u ||
                m.arg(*nmin, 2) != m.glsl450_id || m.arg(*nmin, 3) != 79u /*NMin*/)
                break;
            const Insn* nmax = m.def_of(m.arg(*nmin, 4));
            if (!nmax || nmax->op != 12u || nmax->wc != 7u || m.arg(*nmax, 2) != m.glsl450_id ||
                m.arg(*nmax, 3) != 80u /*NMax*/)
                break;
            const uint32_t inner = m.arg(*nmax, 4);
            if (m.arg(*isn, 2) != inner) break;
            // Verify clamp bounds contain 1.0f
            auto it_hi = m.const_f32_bits.find(m.arg(*nmin, 5));
            auto it_lo = m.const_f32_bits.find(m.arg(*nmax, 5));
            if (it_hi == m.const_f32_bits.end() || it_lo == m.const_f32_bits.end()) break;
            if (std::bit_cast<float>(it_lo->second) > 1.0f || std::bit_cast<float>(it_hi->second) < 1.0f) break;
            cur = inner;
        }
        return cur;
    };

    struct OutStore {
        uint32_t ptr_ty = 0;
        uint32_t out_var = 0;
        uint32_t comp_idx = 0;
        uint32_t blend_src = 0;
    };
    std::vector<OutStore> stores;
    for (uint32_t i = blk_main + 1u; i < blk_main_end; i++) {
        const Insn& in = m.insns[i];
        if (in.op != 62u) continue;   // OpStore
        const Insn* ac = m.def_of(m.arg(in, 0));
        if (!ac || ac->op != 65u || ac->wc != 5u) return false;
        const Insn* ov = m.def_of(m.arg(*ac, 2));
        if (!ov || ov->op != 59u || m.arg(*ov, 2) != 3u) return false;   // Output storage class
        const uint32_t root = unwrap_eden_clamp(m.arg(in, 1));
        if (root != blends[0].fma_id && root != blends[1].fma_id) return false;
        stores.push_back({m.arg(*ac, 0), m.arg(*ac, 2), m.arg(*ac, 3), root});
    }
    if (stores.size() != 2u || stores[0].blend_src == stores[1].blend_src) return false;

    // 5. Compute the backward dependency slice of fade_w inside blk_main!
    //    Verify it is completely pure, does NOT depend on any of the 9 shadow samples,
    //    and find hoist_after_idx (latest in-block instruction outside the slice that the slice depends on,
    //    or blk_main if zero in-block dependencies -> hoists ALL the way to the top of blk_main!).
    std::unordered_set<uint32_t> fade_slice_idxs;
    std::vector<uint32_t> wl{fade_w};
    std::unordered_set<uint32_t> visited;
    while (!wl.empty()) {
        const uint32_t id = wl.back();
        wl.pop_back();
        if (!visited.insert(id).second) continue;
        if (id >= m.bound || m.def_idx[id] < 0) continue;
        const uint32_t di = (uint32_t)m.def_idx[id];
        if (di <= blk_main || di >= blk_main_end) continue;   // defined before blk_main or global/const!
        if (tap_insn_idxs.count(di) || tap_samp_ids.count(id)) return false;
        const Insn& in = m.insns[di];
        if (!is_pure_side_effect_free_op(in.op)) return false;
        if (in.op == 61u && !is_readonly_storage_ptr(m, m.arg(in, 2))) return false;
        fade_slice_idxs.insert(di);
        if (!walk_ids(m, in, [&](uint32_t, uint32_t opnd, bool is_def) {
                if (!is_def) wl.push_back(opnd);
            }))
            return false;
    }
    if (fade_slice_idxs.empty()) return false;

    // Sort fade_slice_idxs in original instruction order (preserves topological SSA order!)
    std::vector<uint32_t> fade_slice(fade_slice_idxs.begin(), fade_slice_idxs.end());
    std::sort(fade_slice.begin(), fade_slice.end());

    // Since we put every in-block dependency of fade_w into fade_slice, every input to fade_slice is
    // defined strictly BEFORE blk_main! Verify this holds (so hoisting to top of blk_main dominates everything!).
    for (uint32_t di : fade_slice) {
        bool ok = true;
        if (!walk_ids(m, m.insns[di], [&](uint32_t, uint32_t opnd, bool is_def) {
                if (is_def || opnd >= m.bound || m.def_idx[opnd] < 0) return;
                const uint32_t odi = (uint32_t)m.def_idx[opnd];
                if (odi > blk_main && odi < blk_main_end && !fade_slice_idxs.count(odi)) ok = false;
            }))
            return false;
        if (!ok) return false;
    }

    // Also verify no OpPhi in the function references blk_main's label (since we split blk_main).
    const uint32_t blk_main_lbl = m.arg(m.insns[blk_main], 0);
    for (uint32_t i = m.fn_start; i < m.fn_end; i++) {
        if (m.insns[i].op != 245u) continue;
        for (uint32_t k = 3u; k < (uint32_t)m.insns[i].wc - 1u; k += 2u) {
            if (m.arg(m.insns[i], k) == blk_main_lbl) return false;
        }
    }

    // 6. Allocate fresh SSA IDs.
    uint32_t next_id = m.bound;
    auto alloc_id = [&]() -> uint32_t { return next_id++; };

    const uint32_t id_f32_0 = alloc_id();
    const uint32_t id_f32_1 = alloc_id();
    const uint32_t id_f32_4 = alloc_id();
    const uint32_t id_f32_9 = alloc_id();

    const uint32_t id_fade_zero = alloc_id();
    const uint32_t id_lbl_fade_zero = alloc_id();
    const uint32_t id_lbl_fade_active = alloc_id();
    const uint32_t id_lbl_fade_merge = alloc_id();
    const uint32_t id_out_ac0 = alloc_id();
    const uint32_t id_out_ac1 = alloc_id();

    const uint32_t id_s01 = alloc_id();
    const uint32_t id_s23 = alloc_id();
    const uint32_t id_s4 = alloc_id();
    const uint32_t id_all_dark = alloc_id();
    const uint32_t id_all_lit = alloc_id();
    const uint32_t id_skip5 = alloc_id();
    const uint32_t id_fast_s9 = alloc_id();
    const uint32_t id_lbl_pcf_inner = alloc_id();
    const uint32_t id_lbl_pcf_merge = alloc_id();

    const uint32_t id_in01 = alloc_id();
    const uint32_t id_in23 = alloc_id();
    const uint32_t id_in03 = alloc_id();
    const uint32_t id_in5 = alloc_id();
    const uint32_t id_full_s9 = alloc_id();

    // Dead IDs whose decorations/names must be dropped (all 8 original OpFAdd results, including sum9_id which becomes OpPhi!)
    std::unordered_set<uint32_t> drop_decor_ids;
    for (uint32_t idx : sum_add_idxs) {
        drop_decor_ids.insert(m.arg(m.insns[idx], 1));
    }

    // Separate the 4 corner taps and 5 interior taps
    std::vector<const SampleTap*> corners, interiors;
    for (const auto& t : taps) {
        if (t.is_corner) corners.push_back(&t);
        else interiors.push_back(&t);
    }
    if (corners.size() != 4u || interiors.size() != 5u) return false;

    auto emit_raw = [&](uint32_t idx) {
        const Insn& in = m.insns[idx];
        for (uint32_t k = 0; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);
    };

    auto emit_tap_explicit_lod0 = [&](const SampleTap* t) {
        emit_raw(t->cc_idx);
        emit_raw(t->ld_idx);
        const Insn& si = m.insns[t->samp_idx];
        // OpImageSampleDrefExplicitLod (90): %f32 %res %ld %coord %dref 0x2(Lod) %f32_0
        emit(out, 90u, {m.arg(si, 0), m.arg(si, 1), m.arg(si, 2), m.arg(si, 3), m.arg(si, 4), 2u, id_f32_0});
    };

    // 7. Rewrite module into `out`.
    out.clear();
    out.reserve(m.words + 160u);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];

        if (i == m.first_fn_idx) {
            emit(out, 43u, {m.f32_ty, id_f32_0, 0x00000000u});   // 0.0f
            emit(out, 43u, {m.f32_ty, id_f32_1, 0x3F800000u});   // 1.0f
            emit(out, 43u, {m.f32_ty, id_f32_4, 0x40800000u});   // 4.0f
            emit(out, 43u, {m.f32_ty, id_f32_9, 0x41100000u});   // 9.0f
        }

        // Drop decorations/names on removed/phi-converted sum9 tree IDs
        if ((in.op == 71u || in.op == 5u) && in.wc >= 2u && drop_decor_ids.count(m.arg(in, 0))) continue;

        if (i == blk_main) {
            // Rewrite the entire blk_main (%62) into:
            //   %62 (hoisted fade_w slice -> fade == 0 branch)
            //   %lbl_fade_zero (store 1.0, 1.0 -> %lbl_fade_merge)
            //   %lbl_fade_active (pre-sample work + 4 corner explicit-LOD taps -> unanimous early-out)
            //   %lbl_pcf_inner (5 interior explicit-LOD taps -> full sum9)
            //   %lbl_pcf_merge (sum9 OpPhi + remaining blend & stores -> %lbl_fade_merge)
            //   %lbl_fade_merge (original terminator of %62)
            emit_raw(blk_main);   // OpLabel %62

            for (uint32_t di : fade_slice) emit_raw(di);
            emit(out, 180u, {m.bool_ty, id_fade_zero, fade_w, id_f32_0});   // OpFOrdEqual
            emit(out, 247u, {id_lbl_fade_merge, 0u});
            emit(out, 250u, {id_fade_zero, id_lbl_fade_zero, id_lbl_fade_active});

            // %lbl_fade_zero: bit-exact (1.0, 1.0) output
            emit(out, 248u, {id_lbl_fade_zero});
            emit(out, 65u, {stores[0].ptr_ty, id_out_ac0, stores[0].out_var, stores[0].comp_idx});
            emit(out, 62u, {id_out_ac0, id_f32_1});
            emit(out, 65u, {stores[1].ptr_ty, id_out_ac1, stores[1].out_var, stores[1].comp_idx});
            emit(out, 62u, {id_out_ac1, id_f32_1});
            emit(out, 249u, {id_lbl_fade_merge});

            // %lbl_fade_active: all pre-sample work + interleaved coord math + 4 outer corners
            emit(out, 248u, {id_lbl_fade_active});
            for (uint32_t k = blk_main + 1u; k < first_tap_idx; k++) {
                if (fade_slice_idxs.count(k)) continue;
                emit_raw(k);
            }
            for (uint32_t k : interleaved_insns) {
                if (!fade_slice_idxs.count(k)) emit_raw(k);
            }
            for (const SampleTap* c : corners) emit_tap_explicit_lod0(c);

            emit(out, 129u, {m.f32_ty, id_s01, corners[0]->samp_id, corners[1]->samp_id});
            emit(out, 129u, {m.f32_ty, id_s23, corners[2]->samp_id, corners[3]->samp_id});
            emit(out, 129u, {m.f32_ty, id_s4, id_s01, id_s23});
            emit(out, 188u, {m.bool_ty, id_all_dark, id_s4, id_f32_0});      // s4 <= 0.0
            emit(out, 190u, {m.bool_ty, id_all_lit, id_s4, id_f32_4});       // s4 >= 4.0
            emit(out, 166u, {m.bool_ty, id_skip5, id_all_dark, id_all_lit});
            emit(out, 169u, {m.f32_ty, id_fast_s9, id_all_lit, id_f32_9, id_f32_0});
            emit(out, 247u, {id_lbl_pcf_merge, 0u});
            emit(out, 250u, {id_skip5, id_lbl_pcf_merge, id_lbl_pcf_inner});

            // %lbl_pcf_inner: 5 interior taps + sum
            emit(out, 248u, {id_lbl_pcf_inner});
            for (const SampleTap* itap : interiors) emit_tap_explicit_lod0(itap);
            emit(out, 129u, {m.f32_ty, id_in01, interiors[0]->samp_id, interiors[1]->samp_id});
            emit(out, 129u, {m.f32_ty, id_in23, interiors[2]->samp_id, interiors[3]->samp_id});
            emit(out, 129u, {m.f32_ty, id_in03, id_in01, id_in23});
            emit(out, 129u, {m.f32_ty, id_in5, id_in03, interiors[4]->samp_id});
            emit(out, 129u, {m.f32_ty, id_full_s9, id_s4, id_in5});
            emit(out, 249u, {id_lbl_pcf_merge});

            // %lbl_pcf_merge: OpPhi for sum9_id + post-sample work & stores
            emit(out, 248u, {id_lbl_pcf_merge});
            emit(out, 245u, {m.f32_ty, sum9_id, id_fast_s9, id_lbl_fade_active, id_full_s9, id_lbl_pcf_inner});
            for (uint32_t k = last_tap_idx + 1u; k < blk_main_end - 1u; k++) {
                if (fade_slice_idxs.count(k) || sum_add_idx_set.count(k)) continue;
                emit_raw(k);
            }
            emit(out, 249u, {id_lbl_fade_merge});

            // %lbl_fade_merge: original terminator (OpBranch %63 / OpReturn)
            emit(out, 248u, {id_lbl_fade_merge});
            emit_raw(blk_main_end - 1u);

            i = blk_main_end - 1u;
            continue;
        }

        emit_raw(i);
    }

    if (report) {
        report->box_pcf_matched = true;
        report->box_fade_early_out = true;
        report->box_4corner_pcf = true;
    }
    return true;
}

}   // namespace detail

/// Optimizes fragment shadow PCF shaders (Target 1A: deferred CSM 9-gather rotated-disk PCF,
/// Target 1B: projected box 3x3 shadow mask). Returns true iff the shader matched and was rewritten.
inline bool optimize(const uint32_t* code, size_t words, std::vector<uint32_t>& out,
                     Report* report = nullptr, bool aggressive_zero_stage1 = false) {
    if (report) *report = {};
    detail::ParsedModule m;
    if (!detail::parse_fragment_module(code, words, m)) return false;

    if (detail::try_optimize_csm_9gather(m, out, report, aggressive_zero_stage1)) return true;
    if (detail::try_optimize_box_3x3_pcf(m, out, report)) return true;
    return false;
}

}   // namespace spirv_shadow_pcf_opt
