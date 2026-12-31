// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_MISC_GPU_OPT) Load-time SPIR-V optimization pass for miscellaneous hot GPU shaders:
//
//   Target 2A (16x16x1 cubemap -> SH reduction compute shader, e.g. ab7699ee, inf dB lossless):
//     Allocates 128 bytes of Workgroup LDS (`vec4<f32> wg_sum[8]`), replaces the per-warp elected-lane
//     global CAS float-add on `ssbo0` with an LDS store to `wg_sum[warp_id]`, executes a fully-converged
//     Workgroup barrier reached unconditionally by all 256 threads, and has only thread `linear_lid == 0`
//     sum `wg_sum[0..7]` and issue the 4 global CAS float-adds once per workgroup (8x lower global atomic
//     contention, zero deadlock risk).
//
//   Target 2B (volumetric fog + sky composite fragment shader, >65 dB; bit-exact achromatic Exp2):
//     (a) Eliminates duplicate froxel-Z `w` calculation (4x Log2 + 1x Exp2 + 2x FDiv) in the main opaque
//         fog block (%104) by forwarding the already-computed `w` from %68 via dominance-safe OpPhi at %103
//         (sky pixels that bypassed %68 fall back cleanly to computing `w`).
//     (b) Bit-exact achromatic Exp2 fast path on the 3x Exp2(-ext.rgb) triples in %104 (and %106): when
//         all 3 RGB extinction inputs are equal, compute 1x Exp2 instead of 3x.
//     (c) Algebraic identity: replaces `Exp2(Log2(x) * 0.5)` with `Sqrt(x)` when `x` is provably >= 0
//         (sign-bit masked / FAbs), saving Log2 + FMul + Exp2 -> 1x Sqrt.
//
//   Target 3A (SMAA Pass 1 edge-list compute shader, e.g. 26fe0c70, inf dB lossless):
//     (a) Replaces the 515-insn 32x OpGroupNonUniformBroadcast masked ballot-sum chain in %2523 with a
//         2-cycle OpGroupNonUniformAny early wave-exit on zero edge-masks + OpGroupNonUniformIAdd Reduce
//         on non-empty waves.
//     (b) Flips OpExecutionMode DenormPreserve 32 -> DenormFlushToZero 32 (declaring DenormFlushToZero).
//     (c) Clears DontInline on entry-called SSBO store helpers (e.g. %164) so ACO inlines fast paths.
//     (d) Intra-block CSE on duplicate OpImageQueryLevels / OpImageQuerySizeLod.
//
//   Target 3B (8x8x1 Fluid PDE compute shader, e.g. 48590e0b, inf dB lossless, Wave64-safe):
//     (a) Sinks the obstacle ripple slice (5x Sin, 1x Cos, 5th cs_tex0_28 fetch + unpack/FMA) into a plain
//         scalar `if (flag != 0)` structured branch (zero subgroup ops -> stays unpinned Wave64).
//     (b) Intra-block CSE collapsing 7x OpImageQuerySizeLod -> 1 and 6x OpImageQueryLevels -> 1.
//
//   Target 3C (8x8x1 2D Wind / Actor Wake compute shader, e.g. 35de103a, inf dB lossless, Wave64-safe):
//     (a) Computes a workgroup-uniform 8x8 tile AABB in %76 and injects scalar workgroup-uniform AABB
//         fast-reject branches on Loop 3 (c6, 4-way capsule loop) and Loop 2 (c5, shifted-ellipse loop),
//         skipping texture fetches, rsqrt/sqrt/div, and hit branches with zero subgroup ops (Wave64-safe).
//     (b) Folds redundant Sqrt(x) dominated by InverseSqrt(x) into Select(x == 0, 0, x * rsqrt(x)).
//     (c) Intra-block CSE on duplicate OpImageQueryLevels / OpImageQuerySizeLod on cs_tex0_50.
//
// Plain C++20 over SPIR-V words, no Vulkan. Runs in extern_guarded_shader_module (vk_draw.cpp) so
// cached program records and LONGSHOT_SHADER_STAMP stay untouched.
#pragma once

#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_misc_gpu_opt {

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint64_t kModuleIdsTag = 0x6d69736367703034ull;   // ("miscgp04")
constexpr size_t kMinWords = 64u;
constexpr size_t kMaxWords = 65536u;
constexpr uint32_t kMaxBound = 1u << 22;

struct Options {
    bool allow_32lane_subg = true;       // Target 2A & 3A assume 32-lane compute subgroups (native 32 or sg32_stages pin)
    bool allow_subg_vote_arith = true;   // Target 3A emits OpGroupNonUniformAny + OpGroupNonUniformIAdd
    bool allow_ftz_f32 = true;           // Target 3A flips DenormPreserve 32 -> DenormFlushToZero 32
    uint64_t max_32lane_invocations = UINT64_MAX;   // Max workgroup invocations allowed for 32-lane subgroup opts
};

struct Report {
    bool sh_lds_reduced = false;
    uint32_t sh_atomics_reduced = 0;

    bool fog_comp_matched = false;
    bool fog_w_reused = false;
    uint32_t fog_achrom_blocks = 0;
    uint32_t fog_sqrt_folded = 0;

    bool smaa_matched = false;
    bool smaa_ballot_sum_replaced = false;
    bool smaa_ftz_flipped = false;
    uint32_t smaa_dontinline_cleared = 0;
    uint32_t smaa_image_queries_cse = 0;

    bool fluid_pde_matched = false;
    uint32_t fluid_ripple_insns_guarded = 0;
    uint32_t fluid_image_queries_cse = 0;

    bool wind_matched = false;
    uint32_t wind_loops_tiled = 0;
    uint32_t wind_sqrt_rsqrt_folded = 0;
    uint32_t wind_image_queries_cse = 0;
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

    uint32_t exec_model = UINT32_MAX;   // 4 = Fragment, 5 = GLCompute
    uint32_t entry_fn = 0;
    uint32_t entry_idx = UINT32_MAX;
    uint32_t glsl450_id = 0;
    uint32_t wg_x = 0, wg_y = 0, wg_z = 0;
    uint32_t first_cap_idx = UINT32_MAX;
    uint32_t first_decor_idx = UINT32_MAX;
    uint32_t first_fn_idx = UINT32_MAX;
    uint32_t entry_start = UINT32_MAX;
    uint32_t entry_end = UINT32_MAX;
    uint32_t fn_count = 0;
    bool has_workgroup_var = false;
    bool has_cube_tex = false;
    bool has_subgroup_op_or_cap = false;
    uint32_t n_tex3d = 0;

    uint32_t bool_ty = 0;
    uint32_t u32_ty = 0;
    uint32_t f32_ty = 0;
    uint32_t f32x3_ty = 0;
    uint32_t f32x4_ty = 0;
    uint32_t u32x3_ty = 0;
    uint32_t ptr_in_u32_ty = 0;
    uint32_t const_true = 0;
    uint32_t const_false = 0;

    uint32_t wg_id_var = 0;
    uint32_t lid_var = 0;
    uint32_t subg_id_var = 0;
    uint32_t subg_lid_var = 0;

    std::unordered_set<uint32_t> caps;
    std::unordered_map<uint32_t, uint32_t> const_u32;
    std::unordered_map<uint32_t, uint32_t> const_f32_bits;
    std::unordered_map<uint32_t, uint32_t> builtin_of;
    std::unordered_map<uint32_t, uint32_t> bind_of;
    std::unordered_map<uint32_t, std::pair<uint32_t, uint32_t>> fn_ranges;

    uint32_t arg(const Insn& in, uint32_t k) const { return code[in.off + 1u + k]; }

    const Insn* def_of(uint32_t id) const {
        if (id == 0u || id >= bound || def_idx[id] < 0) return nullptr;
        return &insns[(size_t)def_idx[id]];
    }

    uint32_t block_end(uint32_t lbl_idx, uint32_t limit_end) const {
        uint32_t e = lbl_idx + 1u;
        while (e < limit_end && insns[e].op != 248u && insns[e].op != 56u) e++;
        return e;
    }

    uint32_t block_label_of(uint32_t insn_idx, uint32_t limit_start) const {
        uint32_t p = insn_idx;
        while (p > limit_start && insns[p].op != 248u) p--;
        return (insns[p].op == 248u) ? p : UINT32_MAX;
    }
};

inline uint32_t switch_literal_words(const ParsedModule& m, const Insn& in) {
    return spirv_pass_common::switch_literal_words(m.insns, m.def_idx, m.code, m.bound, in);
}

template <class F>
inline bool walk_ids(const ParsedModule& m, const Insn& in, F&& f) {
    return spirv_pass_common::walk_ids(m.code + in.off, in.wc, switch_literal_words(m, in), std::forward<F>(f));
}

inline bool parse_module(const uint32_t* code, size_t words, ParsedModule& m) {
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

    uint32_t cur_fn = 0, cur_fn_start = UINT32_MAX;
    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];
        if (in.op == 17u && in.wc == 2u) {
            if (m.first_cap_idx == UINT32_MAX) m.first_cap_idx = i;
            const uint32_t cap = m.arg(in, 0);
            m.caps.insert(cap);
            if (cap >= 61u && cap <= 69u) m.has_subgroup_op_or_cap = true;
        } else if (in.op >= 333u && in.op <= 366u) {
            m.has_subgroup_op_or_cap = true;
        }
        if (in.op == 11u && is_glsl_std_450(code + in.off, in.wc)) {
            m.glsl450_id = m.arg(in, 0);
        } else if (in.op == 15u && in.wc >= 4u) {
            if (m.entry_fn != 0u) return false;   // single entry point only
            m.exec_model = m.arg(in, 0);
            if (m.exec_model != 4u && m.exec_model != 5u) return false;
            m.entry_fn = m.arg(in, 1);
            m.entry_idx = i;
        } else if (in.op == 16u && in.wc >= 6u && m.arg(in, 1) == 17u) {   // LocalSize
            m.wg_x = m.arg(in, 2);
            m.wg_y = m.arg(in, 3);
            m.wg_z = m.arg(in, 4);
        } else if (in.op == 71u && in.wc >= 3u) {
            if (m.first_decor_idx == UINT32_MAX) m.first_decor_idx = i;
            if (in.wc >= 4u) {
                if (m.arg(in, 1) == 11u) {
                    const uint32_t bi = m.arg(in, 2);
                    m.builtin_of[m.arg(in, 0)] = bi;
                    if (bi >= 36u && bi <= 44u) m.has_subgroup_op_or_cap = true;
                }
                if (m.arg(in, 1) == 33u) m.bind_of[m.arg(in, 0)] = m.arg(in, 2);
            }
        } else if (in.op == 20u && in.wc == 2u) {
            m.bool_ty = m.arg(in, 0);
        } else if (in.op == 21u && in.wc == 4u && m.arg(in, 1) == 32u && m.arg(in, 2) == 0u) {
            m.u32_ty = m.arg(in, 0);
        } else if (in.op == 22u && in.wc == 3u && m.arg(in, 1) == 32u) {
            m.f32_ty = m.arg(in, 0);
        } else if (in.op == 23u && in.wc == 4u) {
            if (m.arg(in, 1) == m.f32_ty && m.arg(in, 2) == 3u) m.f32x3_ty = m.arg(in, 0);
            if (m.arg(in, 1) == m.f32_ty && m.arg(in, 2) == 4u) m.f32x4_ty = m.arg(in, 0);
            if (m.arg(in, 1) == m.u32_ty && m.arg(in, 2) == 3u) m.u32x3_ty = m.arg(in, 0);
        } else if (in.op == 32u && in.wc == 4u && m.arg(in, 1) == 1u && m.u32_ty != 0u && m.arg(in, 2) == m.u32_ty) {
            m.ptr_in_u32_ty = m.arg(in, 0);
        } else if (in.op == 41u && in.wc == 3u && m.arg(in, 0) == m.bool_ty) {
            m.const_true = m.arg(in, 1);
        } else if (in.op == 42u && in.wc == 3u && m.arg(in, 0) == m.bool_ty) {
            m.const_false = m.arg(in, 1);
        } else if (in.op == 43u && in.wc == 4u) {
            if (m.arg(in, 0) == m.u32_ty) m.const_u32[m.arg(in, 1)] = m.arg(in, 2);
            else if (m.arg(in, 0) == m.f32_ty) m.const_f32_bits[m.arg(in, 1)] = m.arg(in, 2);
        } else if (in.op == 59u && in.wc >= 4u) {
            const uint32_t sc = m.arg(in, 2), vid = m.arg(in, 1);
            if (sc == 4u) m.has_workgroup_var = true;
            else if (sc == 1u) {
                auto it = m.builtin_of.find(vid);
                if (it != m.builtin_of.end()) {
                    if (it->second == 26u) m.wg_id_var = vid;      // WorkgroupId
                    if (it->second == 27u) m.lid_var = vid;        // LocalInvocationId
                    if (it->second == 40u) m.subg_id_var = vid;    // SubgroupId
                    if (it->second == 41u) m.subg_lid_var = vid;   // SubgroupLocalInvocationId
                }
            } else if (sc == 0u) {
                const Insn* pt = m.def_of(m.arg(in, 0));
                if (pt && pt->op == 32u) {
                    const Insn* obj = m.def_of(m.arg(*pt, 2));
                    if (obj && obj->op == 27u) {   // OpTypeSampledImage
                        const Insn* im = m.def_of(m.arg(*obj, 1));
                        if (im && im->op == 25u) {
                            const uint32_t dim = m.arg(*im, 2);
                            if (dim == 3u) m.has_cube_tex = true;   // Cube
                            if (dim == 2u) m.n_tex3d++;             // 3D
                        }
                    }
                }
            }
        } else if (in.op == 54u) {
            m.fn_count++;
            if (m.first_fn_idx == UINT32_MAX) m.first_fn_idx = i;
            cur_fn = m.arg(in, 1);
            cur_fn_start = i;
            if (cur_fn == m.entry_fn) m.entry_start = i;
        } else if (in.op == 56u) {
            if (cur_fn != 0u) m.fn_ranges[cur_fn] = {cur_fn_start, i};
            if (cur_fn == m.entry_fn) m.entry_end = i;
            cur_fn = 0;
        }
    }

    if (!m.entry_fn || !m.glsl450_id || !m.bool_ty || !m.u32_ty || !m.f32_ty) return false;
    if (m.first_fn_idx == UINT32_MAX || m.entry_start == UINT32_MAX || m.entry_end == UINT32_MAX) return false;

    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                if (!is_def && id < bound) m.use_count[id]++;
            }))
            return false;
    }
    return true;
}

inline bool is_const_f32_bits(const ParsedModule& m, uint32_t id, uint32_t want_bits) {
    auto it = m.const_f32_bits.find(id);
    return it != m.const_f32_bits.end() && it->second == want_bits;
}

inline bool is_const_u32(const ParsedModule& m, uint32_t id, uint32_t want_val) {
    auto it = m.const_u32.find(id);
    return it != m.const_u32.end() && it->second == want_val;
}

inline bool is_pure_op(uint16_t op) {
    switch (op) {
    case 12u:    // OpExtInst
    case 61u:    // OpLoad (caller verifies storage class)
    case 65u: case 66u:
    case 79u: case 80u: case 81u: case 82u: case 83u:
    case 109u: case 110u: case 111u: case 112u: case 113u: case 114u: case 115u: case 116u:
    case 124u:
    case 126u: case 127u: case 128u: case 129u: case 130u: case 131u: case 132u: case 133u:
    case 134u: case 135u: case 136u: case 137u: case 138u: case 139u: case 140u: case 141u:
    case 156u: case 157u: case 158u: case 159u: case 160u:
    case 164u: case 165u: case 166u: case 167u: case 168u: case 169u:
    case 170u: case 171u: case 172u: case 173u: case 174u: case 175u: case 176u: case 177u:
    case 178u: case 179u: case 180u: case 181u: case 182u: case 183u: case 184u: case 185u:
    case 186u: case 187u: case 188u: case 189u: case 190u: case 191u:
    case 194u: case 195u: case 196u: case 197u: case 198u: case 199u: case 200u:
    case 201u: case 202u: case 203u: case 204u: case 205u:
        return true;
    default:
        return false;
    }
}

inline bool is_uniform_ptr(const ParsedModule& m, uint32_t ptr_id) {
    const Insn* cur = m.def_of(ptr_id);
    for (int d = 0; d < 8 && cur; d++) {
        if (cur->op == 59u && cur->wc >= 4u) return m.arg(*cur, 2) == 2u;   // Uniform
        if ((cur->op == 65u || cur->op == 66u) && cur->wc >= 4u) {
            cur = m.def_of(m.arg(*cur, 2));
            continue;
        }
        break;
    }
    return false;
}

// ============================================================================
// Target 2A: 16x16x1 Cubemap -> SH Reduction (8-warp LDS reduction before CAS)
// ============================================================================
inline bool try_optimize_sh_lds_reduce(const ParsedModule& m, const Options& opts, std::vector<uint32_t>& out,
                                       Report* report) {
    if (!opts.allow_32lane_subg || 256ull > opts.max_32lane_invocations) return false;
    if (m.exec_model != 5u) return false;   // GLCompute only
    if (m.wg_x != 16u || m.wg_y != 16u || m.wg_z != 1u) return false;
    if (m.has_workgroup_var || !m.has_cube_tex) return false;
    if (!m.caps.count(61u /*GroupNonUniform*/)) return false;
    if (!m.lid_var || !m.subg_lid_var || !m.f32x4_ty || !m.u32x3_ty || m.first_decor_idx == UINT32_MAX) return false;
    if (m.subg_id_var != 0u) {
        const Insn* svd = m.def_of(m.subg_id_var);
        const Insn* spt = svd ? m.def_of(m.arg(*svd, 0)) : nullptr;
        if (!spt || spt->op != 32u || m.arg(*spt, 1) != 1u || m.arg(*spt, 2) != m.u32_ty) return false;
    }

    const uint32_t* code = m.code;

    // 1. Locate the elected-lane guard block (blk_elect, %234) and atomic tail block (blk_atomic, %237).
    //    Scan backward from entry_end for the 4 OpFunctionCall instructions in blk_atomic.
    std::vector<uint32_t> call_idxs;
    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (m.insns[i].op == 57u) call_idxs.push_back(i);   // OpFunctionCall
    }
    if (call_idxs.size() != 4u) return false;

    const uint32_t blk_atomic = m.block_label_of(call_idxs[0], m.entry_start);
    if (blk_atomic == UINT32_MAX) return false;
    const uint32_t atomic_end = m.block_end(blk_atomic, m.entry_end);
    for (uint32_t ci : call_idxs) {
        if (ci <= blk_atomic || ci >= atomic_end) return false;
    }
    // blk_atomic must have no OpPhi and must terminate in OpReturn (directly or 1-hop)
    if (blk_atomic + 1u < atomic_end && m.insns[blk_atomic + 1u].op == 245u) return false;
    {
        const Insn& term = m.insns[atomic_end - 1u];
        bool ok_ret = (term.op == 253u);
        if (!ok_ret && term.op == 249u) {
            const uint32_t rl = m.arg(term, 0);
            if (rl < m.bound && m.def_idx[rl] >= 0) {
                const uint32_t ridx = (uint32_t)m.def_idx[rl];
                const uint32_t rend = m.block_end(ridx, m.entry_end);
                if (rend == ridx + 2u && m.insns[ridx + 1u].op == 253u) ok_ret = true;
            }
        }
        if (!ok_ret) return false;
    }

    const uint32_t lbl_atomic = m.arg(m.insns[blk_atomic], 0);

    // 2. Verify all 4 OpFunctionCall target the same CAS-float-add helper and same StorageBuffer variable.
    const uint32_t cas_fn = m.arg(m.insns[call_idxs[0]], 2);
    if (m.insns[call_idxs[0]].wc != 7u) return false;   // %f32 %res %cas_fn %idx %val %ssbo
    const uint32_t ssbo_var = m.arg(m.insns[call_idxs[0]], 5);
    const Insn* ssbo_def = m.def_of(ssbo_var);
    if (!ssbo_def || ssbo_def->op != 59u || m.arg(*ssbo_def, 2) != 12u) return false;   // StorageBuffer (12)

    // Verify cas_fn (depth <= 2) performs OpAtomicCompareExchange (230) + OpFAdd (129).
    auto fn_has_cas_fadd = [&](uint32_t fid) -> bool {
        bool has_cas = false, has_fadd = false;
        std::vector<uint32_t> wl{fid};
        std::unordered_set<uint32_t> seen;
        while (!wl.empty()) {
            const uint32_t cur = wl.back();
            wl.pop_back();
            if (!seen.insert(cur).second) continue;
            auto it = m.fn_ranges.find(cur);
            if (it == m.fn_ranges.end()) continue;
            for (uint32_t i = it->second.first; i < it->second.second; i++) {
                const uint16_t op = m.insns[i].op;
                if (op == 230u) has_cas = true;
                if (op == 129u) has_fadd = true;
                if (op == 57u && seen.size() < 6u) wl.push_back(m.arg(m.insns[i], 2));
            }
        }
        return has_cas && has_fadd;
    };
    if (!fn_has_cas_fadd(cas_fn)) return false;

    // 3. Locate blk_elect (%234): the unique block with OpSelectionMerge %lbl_atomic; OpBranchConditional %cond %lbl_skip %lbl_atomic.
    uint32_t blk_elect = UINT32_MAX, elect_end = UINT32_MAX;
    uint32_t cond_not_elect = 0, lbl_skip = 0;
    for (uint32_t bi = m.entry_start + 1u; bi < blk_atomic;) {
        if (m.insns[bi].op != 248u) { bi++; continue; }
        const uint32_t be = m.block_end(bi, m.entry_end);
        if (be >= bi + 3u && m.insns[be - 2u].op == 247u && m.insns[be - 1u].op == 250u &&
            m.arg(m.insns[be - 2u], 0) == lbl_atomic && m.arg(m.insns[be - 1u], 2) == lbl_atomic) {
            if (blk_elect != UINT32_MAX) return false;
            blk_elect = bi;
            elect_end = be;
            cond_not_elect = m.arg(m.insns[be - 1u], 0);
            lbl_skip = m.arg(m.insns[be - 1u], 1);
        }
        bi = be;
    }
    if (blk_elect == UINT32_MAX || !cond_not_elect || !lbl_skip) return false;

    // Verify cond_not_elect is OpINotEqual comparing SubgroupLocalInvocationId against first-active-lane from Ballot.
    const Insn* cond_def = m.def_of(cond_not_elect);
    if (!cond_def || cond_def->op != 171u || cond_def->wc != 5u) return false;   // OpINotEqual
    auto is_subg_lid_load = [&](uint32_t id) -> bool {
        const Insn* d = m.def_of(id);
        return d && d->op == 61u && m.arg(*d, 2) == m.subg_lid_var;
    };
    if (!is_subg_lid_load(m.arg(*cond_def, 2)) && !is_subg_lid_load(m.arg(*cond_def, 3))) return false;

    // Verify lbl_skip returns unconditionally (OpReturn or 1-hop -> OpReturn).
    if (lbl_skip >= m.bound || m.def_idx[lbl_skip] < 0) return false;
    {
        const uint32_t si = (uint32_t)m.def_idx[lbl_skip];
        const uint32_t se = m.block_end(si, m.entry_end);
        bool skip_ret = (se == si + 2u && m.insns[si + 1u].op == 253u);
        if (!skip_ret && se == si + 2u && m.insns[si + 1u].op == 249u) {
            const uint32_t rl = m.arg(m.insns[si + 1u], 0);
            if (rl < m.bound && m.def_idx[rl] >= 0) {
                const uint32_t ridx = (uint32_t)m.def_idx[rl];
                const uint32_t rend = m.block_end(ridx, m.entry_end);
                if (rend == ridx + 2u && m.insns[ridx + 1u].op == 253u) skip_ret = true;
            }
        }
        if (!skip_ret) return false;
    }

    // 4. DEADLOCK SAFETY PROOF:
    //      (blk_elect gets a workgroup barrier: an invocation that ended before it would never arrive, and its warp's sum would be
    //      missing.)
    //    - ZERO OpReturn / OpReturnValue / OpKill / OpTerminateInvocation / OpLoopMerge in entry_fn before blk_elect!
    //    - OpUnreachable is no such exit: running one is undefined with or without this rewrite. The probe program
    //      (ab7699ee7f536755) has one, the translator's "none of the targets" arm of an indirect branch over a clamped table index.
    //    - EVERY OpSelectionMerge / OpBranch / OpBranchConditional / OpSwitch before blk_elect targets a label in (entry_start, blk_elect]!
    //    - No OpPhi in entry_fn references blk_elect's label!
    const uint32_t lbl_elect = m.arg(m.insns[blk_elect], 0);
    auto target_in_prefix = [&](uint32_t tgt) -> bool {
        if (tgt >= m.bound || m.def_idx[tgt] < 0) return false;
        const uint32_t ti = (uint32_t)m.def_idx[tgt];
        return ti > m.entry_start && ti <= blk_elect && m.insns[ti].op == 248u;
    };
    for (uint32_t i = m.entry_start; i < blk_elect; i++) {
        const Insn& in = m.insns[i];
        if (in.op == 253u || in.op == 254u || in.op == 252u || in.op == 4416u || in.op == 246u)
            return false;
        if (in.op == 247u) {
            if (in.wc < 2u || !target_in_prefix(m.arg(in, 0))) return false;
        } else if (in.op == 249u) {
            if (in.wc < 2u || !target_in_prefix(m.arg(in, 0))) return false;
        } else if (in.op == 250u) {
            if (in.wc < 4u || !target_in_prefix(m.arg(in, 1)) || !target_in_prefix(m.arg(in, 2))) return false;
        } else if (in.op == 251u) {
            const uint32_t lw = switch_literal_words(m, in);
            if (lw == 0u || in.wc < 3u) return false;
            if (!target_in_prefix(m.arg(in, 1))) return false;
            const uint32_t step = lw + 1u;
            if ((in.wc - 3u) % step != 0u) return false;
            for (uint32_t k = 2u; k < (uint32_t)in.wc - 1u; k += step) {
                if (!target_in_prefix(m.arg(in, k + lw))) return false;
            }
        }
    }
    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (m.insns[i].op != 245u) continue;
        for (uint32_t k = 3u; k < (uint32_t)m.insns[i].wc - 1u; k += 2u) {
            if (m.arg(m.insns[i], k) == lbl_elect) return false;
        }
    }

    // 5. Inspect the 4 OpFunctionCalls in blk_atomic:
    //    - Each value arg is Select(IsNan(f_k), 0.0, f_k) where f_k = Bitcast %f32 %u_k (in blk_atomic)
    //      and %u_k is defined strictly BEFORE elect_end - 2 (dominates our LDS store in blk_elect!).
    //    - Each index arg depends ONLY on Uniform loads & constants (workgroup-uniform address!).
    //    - None of the 4 OpFunctionCall results are used.
    uint32_t bitcast_idx[4]{};
    uint32_t bitcast_res[4]{};
    uint32_t warp_u_val[4]{};
    for (int k = 0; k < 4; k++) {
        const Insn& call = m.insns[call_idxs[k]];
        if (call.wc != 7u || m.arg(call, 0) != m.f32_ty || m.arg(call, 2) != cas_fn || m.arg(call, 5) != ssbo_var)
            return false;
        if (m.use_count[m.arg(call, 1)] != 0u) return false;

        const uint32_t idx_id = m.arg(call, 3);
        const uint32_t val_id = m.arg(call, 4);

        // Verify val_id = Select(IsNan(f_k), 0.0, f_k) and f_k = Bitcast %f32 %u_k
        const Insn* sel = m.def_of(val_id);
        if (!sel || sel->op != 169u || sel->wc != 6u) return false;
        const Insn* isn = m.def_of(m.arg(*sel, 2));
        const uint32_t fk_id = m.arg(*sel, 4);
        if (!isn || isn->op != 156u || m.arg(*isn, 2) != fk_id || !is_const_f32_bits(m, m.arg(*sel, 3), 0u))
            return false;
        const Insn* bc = m.def_of(fk_id);
        if (!bc || bc->op != 124u || bc->wc != 4u || m.arg(*bc, 0) != m.f32_ty) return false;
        const uint32_t bci = (uint32_t)m.def_idx[fk_id];
        if (bci <= blk_atomic || bci >= atomic_end) return false;
        const uint32_t uk_id = m.arg(*bc, 2);
        if (uk_id >= m.bound || m.def_idx[uk_id] < 0 || (uint32_t)m.def_idx[uk_id] >= elect_end - 2u) return false;

        bitcast_idx[k] = bci;
        bitcast_res[k] = fk_id;
        warp_u_val[k] = uk_id;

        // Verify idx_id's backward dependency slice uses ONLY Uniform loads, constants, and pure ops!
        std::vector<uint32_t> wl{idx_id};
        std::unordered_set<uint32_t> seen;
        while (!wl.empty()) {
            const uint32_t id = wl.back();
            wl.pop_back();
            if (!seen.insert(id).second) continue;
            if (id >= m.bound || m.def_idx[id] < 0) continue;
            const uint32_t di = (uint32_t)m.def_idx[id];
            if (di < m.entry_start) continue;   // constant / type / global
            const Insn& d = m.insns[di];
            if (!is_pure_op(d.op)) return false;
            if (d.op == 61u && !is_uniform_ptr(m, m.arg(d, 2))) return false;
            if (!walk_ids(m, d, [&](uint32_t, uint32_t opnd, bool is_def) {
                    if (!is_def) wl.push_back(opnd);
                }))
                return false;
        }
    }

    // 6. Allocate fresh SSA IDs for Workgroup vec4[8] LDS reduction.
    uint32_t next_id = m.bound;
    auto alloc_id = [&]() -> uint32_t { return next_id++; };

    uint32_t id_u32_c[9]{};   // constants 0..8
    for (int i = 0; i <= 8; i++) id_u32_c[i] = alloc_id();
    const uint32_t id_u32_264 = alloc_id();   // AcquireRelease(8) | WorkgroupMemory(256)
    const uint32_t id_f32_0 = alloc_id();

    const uint32_t id_arr8_ty = alloc_id();
    const uint32_t id_ptr_wg_arr = alloc_id();
    const uint32_t id_ptr_wg_v4 = alloc_id();
    const uint32_t id_wg_sum = alloc_id();
    const bool need_subg_id_var = (m.subg_id_var == 0u);
    const bool need_ptr_in_u32 = need_subg_id_var && (m.ptr_in_u32_ty == 0u);
    const uint32_t id_ptr_in_u32 = need_ptr_in_u32 ? alloc_id() : m.ptr_in_u32_ty;
    const uint32_t subg_id_var = need_subg_id_var ? alloc_id() : m.subg_id_var;

    const uint32_t id_lid_v = alloc_id();
    const uint32_t id_lx = alloc_id();
    const uint32_t id_ly = alloc_id();
    const uint32_t id_ly16 = alloc_id();
    const uint32_t id_lin = alloc_id();
    const uint32_t id_warp = alloc_id();
    const uint32_t id_elected = alloc_id();
    const uint32_t id_lbl_store = alloc_id();
    const uint32_t id_lbl_barrier = alloc_id();
    uint32_t id_fk[4]{}, id_nk[4]{}, id_sk[4]{};
    for (int k = 0; k < 4; k++) {
        id_fk[k] = alloc_id();
        id_nk[k] = alloc_id();
        id_sk[k] = alloc_id();
    }
    const uint32_t id_pack = alloc_id();
    const uint32_t id_wptr = alloc_id();
    const uint32_t id_not_t0 = alloc_id();

    uint32_t id_rptr[8]{}, id_rv[8]{};
    for (int w = 0; w < 8; w++) {
        id_rptr[w] = alloc_id();
        id_rv[w] = alloc_id();
    }
    const uint32_t id_s01 = alloc_id(), id_s23 = alloc_id(), id_s45 = alloc_id(), id_s67 = alloc_id();
    const uint32_t id_s03 = alloc_id(), id_s47 = alloc_id(), id_tot = alloc_id();

    std::unordered_map<uint32_t, uint32_t> bitcast_to_comp;
    std::unordered_set<uint32_t> drop_decor_ids;
    for (uint32_t k = 0; k < 4u; k++) {
        bitcast_to_comp[bitcast_idx[k]] = k;
        drop_decor_ids.insert(bitcast_res[k]);
    }

    // 7. Emit rewritten module into `out`.
    out.clear();
    out.reserve(m.words + 256u);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];

        if (need_subg_id_var && i == m.first_decor_idx) {
            emit(out, 71u, {subg_id_var, 11u /*BuiltIn*/, 40u /*SubgroupId*/});
        }

        if (i == m.first_fn_idx) {
            for (uint32_t c = 0; c <= 8u; c++) emit(out, 43u, {m.u32_ty, id_u32_c[c], c});
            emit(out, 43u, {m.u32_ty, id_u32_264, 264u});
            emit(out, 43u, {m.f32_ty, id_f32_0, 0x00000000u});
            emit(out, 28u, {id_arr8_ty, m.f32x4_ty, id_u32_c[8]});          // OpTypeArray f32x4 8
            emit(out, 32u, {id_ptr_wg_arr, 4u, id_arr8_ty});                // OpTypePointer Workgroup
            emit(out, 32u, {id_ptr_wg_v4, 4u, m.f32x4_ty});                 // OpTypePointer Workgroup f32x4
            emit(out, 59u, {id_ptr_wg_arr, id_wg_sum, 4u});                 // OpVariable Workgroup
            if (need_ptr_in_u32) emit(out, 32u, {id_ptr_in_u32, 1u, m.u32_ty});   // OpTypePointer Input u32
            if (need_subg_id_var) emit(out, 59u, {id_ptr_in_u32, subg_id_var, 1u});   // OpVariable Input SubgroupId
        }

        if (i == m.entry_idx) {
            // Unconditionally include SubgroupId Input var in OpEntryPoint interface (all SPIR-V versions),
            // and append id_wg_sum Workgroup var only in SPIR-V 1.4+.
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
            uint32_t iface_start = 2u;
            while (iface_start < (uint32_t)ops.size()) {
                const uint32_t w = ops[iface_start++];
                if ((w & 0xFFu) == 0 || ((w >> 8) & 0xFFu) == 0 || ((w >> 16) & 0xFFu) == 0 || ((w >> 24) & 0xFFu) == 0)
                    break;
            }
            bool has_subg_id = false;
            for (uint32_t k = iface_start; k < (uint32_t)ops.size(); k++) {
                if (ops[k] == subg_id_var) has_subg_id = true;
            }
            if (!has_subg_id) ops.push_back(subg_id_var);
            if (code[1] >= 0x00010400u) ops.push_back(id_wg_sum);
            emit_vec(out, 15u, ops);
            continue;
        }

        if (in.op == 71u && in.wc >= 2u && drop_decor_ids.count(m.arg(in, 0))) continue;

        // Replace blk_elect's final OpSelectionMerge + OpBranchConditional with:
        //   elected lane stores vec4 warp sum to wg_sum[warp_id] -> converged Workgroup barrier -> linear_lid != 0 returns
        if (i == elect_end - 2u) {
            emit(out, 61u, {m.u32x3_ty, id_lid_v, m.lid_var});
            emit(out, 81u, {m.u32_ty, id_lx, id_lid_v, 0u});
            emit(out, 81u, {m.u32_ty, id_ly, id_lid_v, 1u});
            emit(out, 196u, {m.u32_ty, id_ly16, id_ly, id_u32_c[4]});        // ly << 4
            emit(out, 128u, {m.u32_ty, id_lin, id_ly16, id_lx});            // linear_lid = ly*16 + lx (0..255)
            emit(out, 61u, {m.u32_ty, id_warp, subg_id_var});               // warp_id = SubgroupId (0..7)
            emit(out, 168u, {m.bool_ty, id_elected, cond_not_elect});
            emit(out, 247u, {id_lbl_barrier, 0u});
            emit(out, 250u, {id_elected, id_lbl_store, id_lbl_barrier});

            emit(out, 248u, {id_lbl_store});
            for (int k = 0; k < 4; k++) {
                emit(out, 124u, {m.f32_ty, id_fk[k], warp_u_val[k]});
                emit(out, 156u, {m.bool_ty, id_nk[k], id_fk[k]});
                emit(out, 169u, {m.f32_ty, id_sk[k], id_nk[k], id_f32_0, id_fk[k]});
            }
            emit(out, 80u, {m.f32x4_ty, id_pack, id_sk[0], id_sk[1], id_sk[2], id_sk[3]});
            emit(out, 65u, {id_ptr_wg_v4, id_wptr, id_wg_sum, id_warp});
            emit(out, 62u, {id_wptr, id_pack});
            emit(out, 249u, {id_lbl_barrier});

            emit(out, 248u, {id_lbl_barrier});
            emit(out, 224u, {id_u32_c[2], id_u32_c[2], id_u32_264});        // Workgroup barrier (all 256 threads!)
            emit(out, 171u, {m.bool_ty, id_not_t0, id_lin, id_u32_c[0]});   // linear_lid != 0
            emit(out, 247u, {lbl_atomic, 0u});
            emit(out, 250u, {id_not_t0, lbl_skip, lbl_atomic});

            i = elect_end - 1u;   // skip original OpBranchConditional too
            continue;
        }

        // Replace each of the 4 OpBitcast %f32 %u_k in blk_atomic with OpCompositeExtract %f32 %id_tot k
        if (auto it = bitcast_to_comp.find(i); it != bitcast_to_comp.end()) {
            emit(out, 81u, {m.f32_ty, bitcast_res[it->second], id_tot, it->second});
            continue;
        }

        for (uint32_t k = 0; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);

        // Right after OpLabel %lbl_atomic: thread 0 loads & sums wg_sum[0..7] into id_tot (f32x4)
        if (i == blk_atomic) {
            for (int w = 0; w < 8; w++) {
                emit(out, 65u, {id_ptr_wg_v4, id_rptr[w], id_wg_sum, id_u32_c[w]});
                emit(out, 61u, {m.f32x4_ty, id_rv[w], id_rptr[w]});
            }
            emit(out, 129u, {m.f32x4_ty, id_s01, id_rv[0], id_rv[1]});
            emit(out, 129u, {m.f32x4_ty, id_s23, id_rv[2], id_rv[3]});
            emit(out, 129u, {m.f32x4_ty, id_s45, id_rv[4], id_rv[5]});
            emit(out, 129u, {m.f32x4_ty, id_s67, id_rv[6], id_rv[7]});
            emit(out, 129u, {m.f32x4_ty, id_s03, id_s01, id_s23});
            emit(out, 129u, {m.f32x4_ty, id_s47, id_s45, id_s67});
            emit(out, 129u, {m.f32x4_ty, id_tot, id_s03, id_s47});
        }
    }

    if (report) {
        report->sh_lds_reduced = true;
        report->sh_atomics_reduced = 4u;
    }
    return true;
}

// ============================================================================
// Target 2B: Volumetric Fog + Sky Composite FS
// ============================================================================
inline bool try_optimize_fog_composite(const ParsedModule& m, std::vector<uint32_t>& out, Report* report) {
    if (m.exec_model != 4u || m.fn_count != 1u) return false;   // single-function Fragment shader
    if (m.n_tex3d < 3u || !m.f32x3_ty) return false;            // must sample 3D volumetric froxel textures

    const uint32_t* code = m.code;

    // Helper: extract (cbuf_var, idx_u32_val) from a Uniform f32 load.
    auto uniform_f32_load_key = [&](uint32_t id, uint32_t& cbuf_out, uint32_t& idx_out) -> bool {
        const Insn* ld = m.def_of(id);
        if (!ld || ld->op != 61u) return false;
        const Insn* ac = m.def_of(m.arg(*ld, 2));
        if (!ac || ac->op != 65u || ac->wc != 6u) return false;
        const uint32_t cv = m.arg(*ac, 2);
        const Insn* cvd = m.def_of(cv);
        if (!cvd || cvd->op != 59u || m.arg(*cvd, 2) != 2u) return false;   // Uniform
        auto it = m.const_u32.find(m.arg(*ac, 4));
        if (it == m.const_u32.end()) return false;
        cbuf_out = cv;
        idx_out = it->second;
        return true;
    };

    // Helper: unwrap abs(z) = Sqrt(z^2 * (rx^2 + ry^2 + 1)) * InverseSqrt(rx^2 + ry^2 + 1) -> z
    auto unwrap_ray_z_magnitude = [&](uint32_t id) -> uint32_t {
        // Expect Bitcast(Xor(Bitcast(FMul(Sqrt(d2), neg_inv_r)), 0x80000000)) -> FMul(Sqrt, -InverseSqrt)
        const Insn* bc1 = m.def_of(id);
        if (!bc1 || bc1->op != 124u) return id;
        const Insn* x1 = m.def_of(m.arg(*bc1, 2));
        if (!x1 || x1->op != 198u || !is_const_u32(m, m.arg(*x1, 3), 0x80000000u)) return id;
        const Insn* bc2 = m.def_of(m.arg(*x1, 2));
        if (!bc2 || bc2->op != 124u) return id;
        const Insn* mul = m.def_of(m.arg(*bc2, 2));
        if (!mul || mul->op != 133u || mul->wc != 5u) return id;

        // Find Sqrt(len2_view) and -InverseSqrt(len2_ray)
        const Insn* d0 = m.def_of(m.arg(*mul, 2));
        const Insn* d1 = m.def_of(m.arg(*mul, 3));
        const Insn* sq = nullptr;
        const Insn* isq_neg = nullptr;
        if (d0 && d0->op == 12u && m.arg(*d0, 2) == m.glsl450_id && m.arg(*d0, 3) == 31u) { sq = d0; isq_neg = d1; }
        else if (d1 && d1->op == 12u && m.arg(*d1, 2) == m.glsl450_id && m.arg(*d1, 3) == 31u) { sq = d1; isq_neg = d0; }
        if (!sq || !isq_neg) return id;

        // Verify isq_neg is negated InverseSqrt(len2_ray)
        const Insn* isq = nullptr;
        if (isq_neg->op == 124u) {
            const Insn* xn = m.def_of(m.arg(*isq_neg, 2));
            if (xn && xn->op == 198u && is_const_u32(m, m.arg(*xn, 3), 0x80000000u)) {
                const Insn* bcn = m.def_of(m.arg(*xn, 2));
                if (bcn && bcn->op == 124u) isq = m.def_of(m.arg(*bcn, 2));
            }
        }
        if (!isq || isq->op != 12u || m.arg(*isq, 2) != m.glsl450_id || m.arg(*isq, 3) != 32u /*InverseSqrt*/)
            return id;

        // len2_ray = FAdd(Fma(rx, rx, FMul(ry, ry)), 1.0)
        const Insn* rsum1 = m.def_of(m.arg(*isq, 4));
        if (!rsum1 || rsum1->op != 129u) return id;
        uint32_t rxy2_id = is_const_f32_bits(m, m.arg(*rsum1, 3), 0x3F800000u) ? m.arg(*rsum1, 2)
                         : is_const_f32_bits(m, m.arg(*rsum1, 2), 0x3F800000u) ? m.arg(*rsum1, 3) : 0u;
        const Insn* rxy2 = m.def_of(rxy2_id);
        if (!rxy2 || rxy2->op != 12u || m.arg(*rxy2, 3) != 50u /*Fma*/) return id;
        const uint32_t rx = m.arg(*rxy2, 4);
        if (m.arg(*rxy2, 5) != rx) return id;
        const Insn* ry2 = m.def_of(m.arg(*rxy2, 6));
        if (!ry2 || ry2->op != 133u || m.arg(*ry2, 2) != m.arg(*ry2, 3)) return id;
        const uint32_t ry = m.arg(*ry2, 2);

        // len2_view = Fma(z, z, Fma(z*rx, z*rx, FMul(z*ry, z*ry)))
        const Insn* vsum = m.def_of(m.arg(*sq, 4));
        if (!vsum || vsum->op != 12u || m.arg(*vsum, 3) != 50u) return id;
        const uint32_t z = m.arg(*vsum, 4);
        if (m.arg(*vsum, 5) != z) return id;
        const Insn* vxy2 = m.def_of(m.arg(*vsum, 6));
        if (!vxy2 || vxy2->op != 12u || m.arg(*vxy2, 3) != 50u) return id;
        const uint32_t vx = m.arg(*vxy2, 4);
        if (m.arg(*vxy2, 5) != vx) return id;
        const Insn* vy2 = m.def_of(m.arg(*vxy2, 6));
        if (!vy2 || vy2->op != 133u || m.arg(*vy2, 2) != m.arg(*vy2, 3)) return id;
        const uint32_t vy = m.arg(*vy2, 2);

        auto is_mul_of = [&](uint32_t mid, uint32_t a, uint32_t b) -> bool {
            const Insn* md = m.def_of(mid);
            return md && md->op == 133u &&
                   ((m.arg(*md, 2) == a && m.arg(*md, 3) == b) || (m.arg(*md, 2) == b && m.arg(*md, 3) == a));
        };
        if ((is_mul_of(vx, z, rx) && is_mul_of(vy, z, ry)) || (is_mul_of(vx, z, ry) && is_mul_of(vy, z, rx))) {
            return z;
        }
        return id;
    };

    // Helper: match a froxel-Z `w` calculation feeding a 3D OpImageSampleImplicitLod inside a block!
    struct FroxelW {
        uint32_t blk_idx = UINT32_MAX;
        uint32_t blk_end = UINT32_MAX;
        uint32_t w_id = 0;
        uint32_t w_def_idx = 0;
        uint32_t cbuf_var = 0;
        uint32_t near_idx = 0, far_idx = 0, pow_idx = 0, scale_idx = 0;
        uint32_t z_raw = 0;
        uint32_t z_canonical = 0;
    };

    auto match_froxel_w_in_block = [&](uint32_t bi, uint32_t be, FroxelW& fw) -> bool {
        for (uint32_t i = bi + 1u; i < be; i++) {
            const Insn& s = m.insns[i];
            if (s.op != 87u) continue;   // OpImageSampleImplicitLod
            const Insn* cc = m.def_of(m.arg(s, 3));
            if (!cc || cc->op != 80u || cc->wc != 6u || m.arg(*cc, 0) != m.f32x3_ty) continue;
            const uint32_t wid = m.arg(*cc, 4);
            if (wid >= m.bound || m.def_idx[wid] < 0) continue;
            const uint32_t wdi = (uint32_t)m.def_idx[wid];
            if (wdi <= bi || wdi >= be) continue;

            // wid = FMul(Exp2(FMul(Log2(abs(ratio)), 1/cbuf[pow])), cbuf[scale])
            const Insn* wmul = m.def_of(wid);
            if (!wmul || wmul->op != 133u || wmul->wc != 5u) continue;
            uint32_t exp_id = 0, cbuf_s = 0, scale_idx = 0;
            if (uniform_f32_load_key(m.arg(*wmul, 3), cbuf_s, scale_idx)) exp_id = m.arg(*wmul, 2);
            else if (uniform_f32_load_key(m.arg(*wmul, 2), cbuf_s, scale_idx)) exp_id = m.arg(*wmul, 3);
            else continue;

            const Insn* expd = m.def_of(exp_id);
            if (!expd || expd->op != 12u || expd->wc != 6u || m.arg(*expd, 2) != m.glsl450_id || m.arg(*expd, 3) != 29u)
                continue;
            const Insn* pmul = m.def_of(m.arg(*expd, 4));
            if (!pmul || pmul->op != 133u || pmul->wc != 5u) continue;

            auto is_inv_cbuf = [&](uint32_t id, uint32_t& cb, uint32_t& idx) -> bool {
                const Insn* dv = m.def_of(id);
                if (!dv || dv->op != 136u || dv->wc != 5u || !is_const_f32_bits(m, m.arg(*dv, 2), 0x3F800000u))
                    return false;
                return uniform_f32_load_key(m.arg(*dv, 3), cb, idx);
            };
            uint32_t log_id = 0, cbuf_p = 0, pow_idx = 0;
            if (is_inv_cbuf(m.arg(*pmul, 3), cbuf_p, pow_idx)) log_id = m.arg(*pmul, 2);
            else if (is_inv_cbuf(m.arg(*pmul, 2), cbuf_p, pow_idx)) log_id = m.arg(*pmul, 3);
            else continue;
            if (cbuf_p != cbuf_s) continue;

            const Insn* logd = m.def_of(log_id);
            if (!logd || logd->op != 12u || logd->wc != 6u || m.arg(*logd, 2) != m.glsl450_id || m.arg(*logd, 3) != 30u)
                continue;
            // abs(ratio) = Bitcast(And(Bitcast(ratio), 0x7FFFFFFF))
            const Insn* abc1 = m.def_of(m.arg(*logd, 4));
            if (!abc1 || abc1->op != 124u) continue;
            const Insn* aand = m.def_of(m.arg(*abc1, 2));
            if (!aand || aand->op != 199u || !is_const_u32(m, m.arg(*aand, 3), 0x7FFFFFFFu)) continue;
            const Insn* abc2 = m.def_of(m.arg(*aand, 2));
            if (!abc2 || abc2->op != 124u) continue;

            // Walk backward inside this block from ratio to find NMin(NMax(z_raw, cbuf[near]), cbuf[far])
            uint32_t near_idx = 0, far_idx = 0, z_raw = 0;
            bool found_clamp = false;
            std::vector<uint32_t> wl{m.arg(*abc2, 2)};
            std::unordered_set<uint32_t> seen;
            while (!wl.empty() && !found_clamp) {
                const uint32_t id = wl.back();
                wl.pop_back();
                if (!seen.insert(id).second) continue;
                if (id >= m.bound || m.def_idx[id] < 0) continue;
                const uint32_t di = (uint32_t)m.def_idx[id];
                if (di <= bi || di >= be) continue;
                const Insn& d = m.insns[di];
                if (d.op == 12u && d.wc == 7u && m.arg(d, 2) == m.glsl450_id && m.arg(d, 3) == 79u /*NMin*/) {
                    uint32_t cb_f = 0, fi = 0, nmax_id = 0;
                    if (uniform_f32_load_key(m.arg(d, 5), cb_f, fi)) nmax_id = m.arg(d, 4);
                    else if (uniform_f32_load_key(m.arg(d, 4), cb_f, fi)) nmax_id = m.arg(d, 5);
                    if (nmax_id && cb_f == cbuf_s) {
                        const Insn* nm = m.def_of(nmax_id);
                        if (nm && nm->op == 12u && nm->wc == 7u && m.arg(*nm, 2) == m.glsl450_id &&
                            m.arg(*nm, 3) == 80u /*NMax*/) {
                            uint32_t cb_n = 0, ni = 0, zr = 0;
                            if (uniform_f32_load_key(m.arg(*nm, 5), cb_n, ni)) zr = m.arg(*nm, 4);
                            else if (uniform_f32_load_key(m.arg(*nm, 4), cb_n, ni)) zr = m.arg(*nm, 5);
                            if (zr && cb_n == cbuf_s && ni != fi) {
                                near_idx = ni;
                                far_idx = fi;
                                z_raw = zr;
                                found_clamp = true;
                                break;
                            }
                        }
                    }
                }
                if (!walk_ids(m, d, [&](uint32_t, uint32_t opnd, bool is_def) {
                        if (!is_def) wl.push_back(opnd);
                    }))
                    return false;
            }
            if (!found_clamp) continue;

            fw = {bi, be, wid, wdi, cbuf_s, near_idx, far_idx, pow_idx, scale_idx, z_raw,
                  unwrap_ray_z_magnitude(z_raw)};
            return true;
        }
        return false;
    };

    // 1. Scan blocks to find the matching producer/consumer pair (fw1 in %68, fw2 in %104).
    std::vector<FroxelW> fws;
    for (uint32_t bi = m.entry_start + 1u; bi < m.entry_end;) {
        if (m.insns[bi].op != 248u) { bi++; continue; }
        const uint32_t be = m.block_end(bi, m.entry_end);
        FroxelW fw{};
        if (match_froxel_w_in_block(bi, be, fw)) fws.push_back(fw);
        bi = be;
    }
    if (fws.size() < 2u) return false;

    // Find (fw1, fw2) with identical cbuf & (near, far, pow, scale) and z_canonical, linked via:
    //   blk_hdr1 (%67): OpSelectionMerge %blk_merge1; OpBranchConditional %c1 %fw1 %blk_merge1
    //   blk_merge1 (%103): OpPhi(..., %blk_hdr1, ..., %blk_tail1); OpSelectionMerge %blk_merge2; OpBranchConditional %c2 %fw2 %blk_merge2
    bool found_pair = false;
    FroxelW fw1{}, fw2{};
    uint32_t blk_hdr1 = UINT32_MAX, lbl_hdr1 = 0;
    uint32_t blk_tail1 = UINT32_MAX, lbl_tail1 = 0;
    uint32_t blk_merge1 = UINT32_MAX, lbl_merge1 = 0, merge1_end = UINT32_MAX;
    uint32_t blk_merge2 = UINT32_MAX, lbl_merge2 = 0, merge2_end = UINT32_MAX;

    for (size_t a = 0; a < fws.size() && !found_pair; a++) {
        for (size_t b = a + 1u; b < fws.size() && !found_pair; b++) {
            const FroxelW& p = fws[a];
            const FroxelW& q = fws[b];
            if (p.cbuf_var != q.cbuf_var || p.near_idx != q.near_idx || p.far_idx != q.far_idx ||
                p.pow_idx != q.pow_idx || p.scale_idx != q.scale_idx)
                continue;
            if (p.z_canonical != q.z_canonical) continue;

            const uint32_t lbl_p = m.arg(m.insns[p.blk_idx], 0);
            const uint32_t lbl_q = m.arg(m.insns[q.blk_idx], 0);

            // Find blk_hdr1 branching directly to lbl_p and some merge1
            for (uint32_t hi = m.entry_start + 1u; hi < p.blk_idx;) {
                if (m.insns[hi].op != 248u) { hi++; continue; }
                const uint32_t he = m.block_end(hi, m.entry_end);
                if (he >= hi + 3u && m.insns[he - 2u].op == 247u && m.insns[he - 1u].op == 250u &&
                    m.arg(m.insns[he - 1u], 1) == lbl_p && m.arg(m.insns[he - 1u], 2) == m.arg(m.insns[he - 2u], 0)) {
                    const uint32_t ml1 = m.arg(m.insns[he - 2u], 0);
                    if (ml1 >= m.bound || m.def_idx[ml1] < 0) { hi = he; continue; }
                    const uint32_t mi1 = (uint32_t)m.def_idx[ml1];
                    const uint32_t me1 = m.block_end(mi1, m.entry_end);
                    if (mi1 <= p.blk_idx || mi1 >= q.blk_idx) { hi = he; continue; }
                    // Verify merge1 branches to lbl_q and merge2
                    if (me1 < mi1 + 3u || m.insns[me1 - 2u].op != 247u || m.insns[me1 - 1u].op != 250u ||
                        m.arg(m.insns[me1 - 1u], 1) != lbl_q ||
                        m.arg(m.insns[me1 - 1u], 2) != m.arg(m.insns[me1 - 2u], 0)) {
                        hi = he;
                        continue;
                    }
                    const uint32_t ml2 = m.arg(m.insns[me1 - 2u], 0);
                    if (ml2 >= m.bound || m.def_idx[ml2] < 0) { hi = he; continue; }
                    const uint32_t mi2 = (uint32_t)m.def_idx[ml2];
                    const uint32_t me2 = m.block_end(mi2, m.entry_end);

                    // Verify merge1's predecessors in the entire CFG are EXACTLY {lbl_hdr1, lbl_tail1}
                    // where lbl_tail1 is strictly inside (p.blk_idx, mi1), and NO block outside [p.blk_idx, mi1)
                    // jumps into (p.blk_idx, mi1) — guaranteeing p.blk_idx dominates lbl_tail1!
                    const uint32_t l_hdr1 = m.arg(m.insns[hi], 0);
                    std::unordered_set<uint32_t> m1_preds;
                    bool external_entry = false;
                    for (uint32_t bi = m.entry_start + 1u; bi < m.entry_end;) {
                        if (m.insns[bi].op != 248u) { bi++; continue; }
                        const uint32_t be = m.block_end(bi, m.entry_end);
                        const uint32_t bl = m.arg(m.insns[bi], 0);
                        const Insn& term = m.insns[be - 1u];
                        auto check_target = [&](uint32_t tgt) {
                            if (tgt == ml1) m1_preds.insert(bl);
                            if (bi < p.blk_idx || bi >= mi1) {
                                if (tgt < m.bound && m.def_idx[tgt] >= 0) {
                                    const uint32_t ti = (uint32_t)m.def_idx[tgt];
                                    if (ti > p.blk_idx && ti < mi1) external_entry = true;
                                }
                            }
                        };
                        if (term.op == 249u) check_target(m.arg(term, 0));
                        else if (term.op == 250u) { check_target(m.arg(term, 1)); check_target(m.arg(term, 2)); }
                        else if (term.op == 251u) {
                            const uint32_t lw = switch_literal_words(m, term);
                            if (lw == 0u || term.wc < 3u || (term.wc - 3u) % (lw + 1u) != 0u) {
                                external_entry = true;
                            } else {
                                check_target(m.arg(term, 1));
                                const uint32_t step = lw + 1u;
                                for (uint32_t k = 2u; k < (uint32_t)term.wc - 1u; k += step) {
                                    check_target(m.arg(term, k + lw));
                                }
                            }
                        }
                        bi = be;
                    }
                    if (!external_entry && m1_preds.size() == 2u && m1_preds.count(l_hdr1) &&
                        q.blk_end > q.blk_idx + 1u && m.insns[q.blk_end - 1u].op == 249u &&
                        m.arg(m.insns[q.blk_end - 1u], 0) == ml2) {
                        uint32_t l_t1 = 0;
                        for (uint32_t pr : m1_preds) if (pr != l_hdr1) l_t1 = pr;
                        if (l_t1 && l_t1 < m.bound && m.def_idx[l_t1] >= 0) {
                            const uint32_t ti1 = (uint32_t)m.def_idx[l_t1];
                            if (ti1 > p.blk_idx && ti1 < mi1) {
                                found_pair = true;
                                fw1 = p;
                                fw2 = q;
                                blk_hdr1 = hi;
                                lbl_hdr1 = l_hdr1;
                                blk_tail1 = ti1;
                                lbl_tail1 = l_t1;
                                blk_merge1 = mi1;
                                lbl_merge1 = ml1;
                                merge1_end = me1;
                                blk_merge2 = mi2;
                                lbl_merge2 = ml2;
                                merge2_end = me2;
                                break;
                            }
                        }
                    }
                }
                hi = he;
            }
        }
    }
    if (!found_pair) return false;
    (void)blk_hdr1;
    (void)blk_tail1;
    (void)lbl_merge1;
    (void)lbl_merge2;

    // 2. Compute the backward slice of fw2.w_id inside fw2.blk_idx (%104) and verify isolation & purity.
    std::unordered_set<uint32_t> w2_slice_idxs;
    std::unordered_set<uint32_t> w2_slice_defs;
    {
        std::vector<uint32_t> wl{fw2.w_id};
        std::unordered_set<uint32_t> seen;
        while (!wl.empty()) {
            const uint32_t id = wl.back();
            wl.pop_back();
            if (!seen.insert(id).second) continue;
            if (id >= m.bound || m.def_idx[id] < 0) continue;
            const uint32_t di = (uint32_t)m.def_idx[id];
            if (di <= fw2.blk_idx || di >= fw2.blk_end) continue;
            const Insn& in = m.insns[di];
            if (!is_pure_op(in.op)) return false;
            if (in.op == 61u && !is_uniform_ptr(m, m.arg(in, 2))) return false;
            w2_slice_idxs.insert(di);
            w2_slice_defs.insert(id);
            if (!walk_ids(m, in, [&](uint32_t, uint32_t opnd, bool is_def) {
                    if (!is_def) wl.push_back(opnd);
                }))
                return false;
        }
    }
    if (w2_slice_idxs.size() < 8u) return false;

    // Verify NO instruction in entry_fn outside w2_slice_idxs uses any ID in w2_slice_defs other than fw2.w_id!
    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (w2_slice_idxs.count(i)) continue;
        bool bad = false;
        if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                if (!is_def && id != fw2.w_id && w2_slice_defs.count(id)) bad = true;
            }))
            return false;
        if (bad) return false;
    }
    // Verify fw2.w_id is not used before fw2.w_def_idx (guaranteed by SSA) and fw2.blk_idx has no OpPhi.
    if (fw2.blk_idx + 1u < fw2.blk_end && m.insns[fw2.blk_idx + 1u].op == 245u) return false;

    std::vector<uint32_t> w2_slice_sorted(w2_slice_idxs.begin(), w2_slice_idxs.end());
    std::sort(w2_slice_sorted.begin(), w2_slice_sorted.end());
    if (w2_slice_sorted.back() != fw2.w_def_idx) return false;

    // 3. Opt 2B-(b): Locate the 3x Exp2(-ext.rgb) triples in fw2.blk_idx (%104) AND optionally in %106!
    struct XorExpTriple {
        uint32_t xor_idx = 0, bc_idx = 0, exp_idx = 0;
        uint32_t tau_u = 0, sign_mask = 0, exp_id = 0;
    };
    XorExpTriple exps104[3]{};
    uint32_t n_exp104 = 0;
    for (uint32_t i = fw2.w_def_idx + 1u; i < fw2.blk_end && n_exp104 < 3u; i++) {
        const Insn& in = m.insns[i];
        if (in.op == 12u && in.wc == 6u && m.arg(in, 2) == m.glsl450_id && m.arg(in, 3) == 29u /*Exp2*/ &&
            i >= fw2.w_def_idx + 3u && m.insns[i - 1u].op == 124u && m.insns[i - 2u].op == 198u &&
            m.arg(m.insns[i - 1u], 1) == m.arg(in, 4) && m.arg(m.insns[i - 2u], 1) == m.arg(m.insns[i - 1u], 2)) {
            exps104[n_exp104++] = {i - 2u, i - 1u, i, m.arg(m.insns[i - 2u], 2), m.arg(m.insns[i - 2u], 3),
                                   m.arg(in, 1)};
        }
    }
    bool do_achrom_104 = false;
    if (n_exp104 == 3u && exps104[0].sign_mask == exps104[1].sign_mask &&
        exps104[1].sign_mask == exps104[2].sign_mask) {
        bool safe = true;
        // Verify intermediates of triples 1 & 2 are single-use and exp1/exp2 aren't used before exps104[2].exp_idx
        for (int t = 1; t <= 2; t++) {
            if (m.use_count[m.arg(m.insns[exps104[t].xor_idx], 1)] != 1u ||
                m.use_count[m.arg(m.insns[exps104[t].bc_idx], 1)] != 1u)
                safe = false;
        }
        for (uint32_t i = exps104[1].exp_idx + 1u; i <= exps104[2].exp_idx && safe; i++) {
            if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                    if (!is_def && id == exps104[1].exp_id) safe = false;
                }))
                safe = false;
        }
        if (safe) do_achrom_104 = true;
    }

    // Also check %106 (branch target of blk_merge2, transparent-layer fog path) for 3 post-sample Exp2(f32)
    struct DirectExp {
        uint32_t exp_idx = 0;
        uint32_t arg_f32 = 0;
        uint32_t exp_id = 0;
    };
    uint32_t blk_106 = UINT32_MAX, end_106 = UINT32_MAX, blk_107 = UINT32_MAX, end_107 = UINT32_MAX;
    uint32_t lbl_106 = 0;
    DirectExp exps106[3]{};
    bool do_achrom_106 = false;
    if (merge2_end >= blk_merge2 + 3u && m.insns[merge2_end - 2u].op == 247u &&
        m.insns[merge2_end - 1u].op == 250u &&
        m.arg(m.insns[merge2_end - 1u], 2) == m.arg(m.insns[merge2_end - 2u], 0)) {
        const uint32_t l106 = m.arg(m.insns[merge2_end - 1u], 1);
        const uint32_t l107 = m.arg(m.insns[merge2_end - 2u], 0);
        if (l106 < m.bound && m.def_idx[l106] >= 0 && l107 < m.bound && m.def_idx[l107] >= 0) {
            const uint32_t i106 = (uint32_t)m.def_idx[l106];
            const uint32_t e106 = m.block_end(i106, m.entry_end);
            const uint32_t i107 = (uint32_t)m.def_idx[l107];
            const uint32_t e107 = m.block_end(i107, m.entry_end);
            // Find last OpImageSampleImplicitLod in %106, then collect all Exp2 after it
            uint32_t last_samp = 0;
            for (uint32_t i = i106 + 1u; i < e106; i++) {
                if (m.insns[i].op == 87u) last_samp = i;
            }
            if (last_samp > i106 && m.insns[e106 - 1u].op == 249u && m.arg(m.insns[e106 - 1u], 0) == l107) {
                std::vector<DirectExp> cands;
                for (uint32_t i = last_samp + 1u; i < e106; i++) {
                    const Insn& in = m.insns[i];
                    if (in.op == 12u && in.wc == 6u && m.arg(in, 2) == m.glsl450_id && m.arg(in, 3) == 29u) {
                        cands.push_back({i, m.arg(in, 4), m.arg(in, 1)});
                    }
                }
                if (cands.size() == 3u) {
                    // Verify all 3 inputs are defined before cands[0].exp_idx and cands[1].exp_id not used before cands[2].exp_idx
                    bool safe = true;
                    for (int t = 0; t < 3; t++) {
                        const uint32_t aid = cands[t].arg_f32;
                        if (aid >= m.bound || m.def_idx[aid] < 0 || (uint32_t)m.def_idx[aid] >= cands[0].exp_idx)
                            safe = false;
                    }
                    for (uint32_t i = cands[1].exp_idx + 1u; i <= cands[2].exp_idx && safe; i++) {
                        if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                                if (!is_def && id == cands[1].exp_id) safe = false;
                            }))
                            safe = false;
                    }
                    if (safe) {
                        blk_106 = i106;
                        end_106 = e106;
                        lbl_106 = l106;
                        blk_107 = i107;
                        end_107 = e107;
                        for (int t = 0; t < 3; t++) exps106[t] = cands[t];
                        do_achrom_106 = true;
                    }
                }
            }
        }
    }

    // Build achromatic skip sets & initial dropped decorations BEFORE scanning sqrt_folds so folds never collide with 2B-(b).
    std::unordered_set<uint32_t> drop_decor_ids;
    drop_decor_ids.insert(fw2.w_id);
    std::unordered_set<uint32_t> skip_a104_idxs;
    if (do_achrom_104) {
        for (int t = 1; t <= 2; t++) {
            skip_a104_idxs.insert(exps104[t].xor_idx);
            skip_a104_idxs.insert(exps104[t].bc_idx);
            skip_a104_idxs.insert(exps104[t].exp_idx);
            drop_decor_ids.insert(m.arg(m.insns[exps104[t].xor_idx], 1));
            drop_decor_ids.insert(m.arg(m.insns[exps104[t].bc_idx], 1));
            drop_decor_ids.insert(exps104[t].exp_id);
        }
    }
    std::unordered_set<uint32_t> skip_a106_idxs;
    if (do_achrom_106) {
        skip_a106_idxs.insert(exps106[1].exp_idx);
        skip_a106_idxs.insert(exps106[2].exp_idx);
        drop_decor_ids.insert(exps106[1].exp_id);
        drop_decor_ids.insert(exps106[2].exp_id);
    }
    auto is_sqrt_protected = [&](uint32_t idx) -> bool {
        if (w2_slice_idxs.count(idx) || skip_a104_idxs.count(idx) || skip_a106_idxs.count(idx)) return true;
        if (do_achrom_104 &&
            (idx == exps104[0].xor_idx || idx == exps104[0].bc_idx || idx == exps104[0].exp_idx))
            return true;
        if (do_achrom_106 && idx == exps106[0].exp_idx) return true;
        return false;
    };

    // 4. Opt 2B-(c): Find all provably-nonnegative `Exp2(Log2(x) * 0.5) -> Sqrt(x)` sites in entry_fn.
    struct SqrtFold {
        uint32_t log_idx = 0, mul_idx = 0, exp_idx = 0;
        uint32_t log_id = 0, mul_id = 0, exp_id = 0, x_id = 0;
    };
    std::vector<SqrtFold> sqrt_folds;
    std::unordered_set<uint32_t> sqrt_skip_idxs;
    std::unordered_map<uint32_t, uint32_t> sqrt_exp_to_x;

    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (is_sqrt_protected(i)) continue;
        const Insn& ein = m.insns[i];
        if (ein.op != 12u || ein.wc != 6u || m.arg(ein, 2) != m.glsl450_id || m.arg(ein, 3) != 29u /*Exp2*/)
            continue;
        const uint32_t mul_id = m.arg(ein, 4);
        if (mul_id >= m.bound || m.def_idx[mul_id] < 0 || m.use_count[mul_id] != 1u) continue;
        const uint32_t mi = (uint32_t)m.def_idx[mul_id];
        if (is_sqrt_protected(mi)) continue;
        const Insn& min = m.insns[mi];
        if (min.op != 133u || min.wc != 5u) continue;   // OpFMul
        uint32_t log_id = 0;
        if (is_const_f32_bits(m, m.arg(min, 3), 0x3F000000u)) log_id = m.arg(min, 2);       // * 0.5f
        else if (is_const_f32_bits(m, m.arg(min, 2), 0x3F000000u)) log_id = m.arg(min, 3);
        else continue;
        if (log_id >= m.bound || m.def_idx[log_id] < 0 || m.use_count[log_id] != 1u) continue;
        const uint32_t li = (uint32_t)m.def_idx[log_id];
        if (is_sqrt_protected(li)) continue;
        const Insn& lin = m.insns[li];
        if (lin.op != 12u || lin.wc != 6u || m.arg(lin, 2) != m.glsl450_id || m.arg(lin, 3) != 30u /*Log2*/)
            continue;
        const uint32_t x_id = m.arg(lin, 4);

        // Verify x_id is provably non-negative: Bitcast(BitwiseAnd(u, 0x7FFFFFFF)) or ExtInst FAbs(4)
        bool nonneg = false;
        if (const Insn* xd = m.def_of(x_id)) {
            if (xd->op == 12u && xd->wc == 6u && m.arg(*xd, 2) == m.glsl450_id && m.arg(*xd, 3) == 4u /*FAbs*/) {
                nonneg = true;
            } else if (xd->op == 124u && xd->wc == 4u) {
                if (const Insn* ad = m.def_of(m.arg(*xd, 2)); ad && ad->op == 199u && ad->wc == 5u &&
                    (is_const_u32(m, m.arg(*ad, 3), 0x7FFFFFFFu) || is_const_u32(m, m.arg(*ad, 2), 0x7FFFFFFFu))) {
                    nonneg = true;
                }
            }
        }
        if (!nonneg) continue;

        sqrt_folds.push_back({li, mi, i, log_id, mul_id, m.arg(ein, 1), x_id});
        sqrt_skip_idxs.insert(li);
        sqrt_skip_idxs.insert(mi);
        sqrt_exp_to_x[i] = x_id;
        drop_decor_ids.insert(log_id);
        drop_decor_ids.insert(mul_id);
    }

    // 5. Allocate fresh SSA IDs.
    uint32_t next_id = m.bound;
    auto alloc_id = [&]() -> uint32_t { return next_id++; };

    const uint32_t id_f32_0 = alloc_id();
    const bool need_true = (m.const_true == 0u);
    const bool need_false = (m.const_false == 0u);
    const uint32_t id_true = need_true ? alloc_id() : m.const_true;
    const uint32_t id_false = need_false ? alloc_id() : m.const_false;

    // 2B-(a): OpPhi at blk_merge1 + conditional w calculation in fw2.blk_idx
    const uint32_t id_has_w = alloc_id();
    const uint32_t id_w68 = alloc_id();
    const uint32_t id_z_nonneg = alloc_id();
    const uint32_t id_reuse_w = alloc_id();
    const uint32_t id_lbl_w_calc = alloc_id();
    const uint32_t id_lbl_w_merge = alloc_id();
    const uint32_t id_w_calc = alloc_id();

    // 2B-(b) in %104:
    const uint32_t id_a1_eq01 = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_eq12 = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_and = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_lbl_a1_chrom = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_lbl_a1_merge = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_c1_xor = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_c1_bc = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_c1_exp = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_c2_xor = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_c2_bc = do_achrom_104 ? alloc_id() : 0u;
    const uint32_t id_a1_c2_exp = do_achrom_104 ? alloc_id() : 0u;

    // 2B-(b) in %106:
    const uint32_t id_a2_eq01 = do_achrom_106 ? alloc_id() : 0u;
    const uint32_t id_a2_eq12 = do_achrom_106 ? alloc_id() : 0u;
    const uint32_t id_a2_and = do_achrom_106 ? alloc_id() : 0u;
    const uint32_t id_lbl_a2_chrom = do_achrom_106 ? alloc_id() : 0u;
    const uint32_t id_lbl_a2_merge = do_achrom_106 ? alloc_id() : 0u;
    const uint32_t id_a2_c1_exp = do_achrom_106 ? alloc_id() : 0u;
    const uint32_t id_a2_c2_exp = do_achrom_106 ? alloc_id() : 0u;

    const uint32_t lbl_w2 = m.arg(m.insns[fw2.blk_idx], 0);
    const uint32_t final_lbl_104 = do_achrom_104 ? id_lbl_a1_merge : id_lbl_w_merge;

    // Locate the insertion index in blk_merge1 right after its last existing OpPhi
    uint32_t merge1_after_phis = blk_merge1 + 1u;
    while (merge1_after_phis < merge1_end && m.insns[merge1_after_phis].op == 245u) merge1_after_phis++;

    auto emit_raw = [&](uint32_t idx) {
        const Insn& in = m.insns[idx];
        for (uint32_t k = 0; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);
    };
    auto emit_with_sqrt_fold = [&](uint32_t idx) {
        if (sqrt_skip_idxs.count(idx)) return;
        if (auto it = sqrt_exp_to_x.find(idx); it != sqrt_exp_to_x.end()) {
            emit(out, 12u, {m.f32_ty, m.arg(m.insns[idx], 1), m.glsl450_id, 31u /*Sqrt*/, it->second});
            return;
        }
        emit_raw(idx);
    };

    // 6. Emit rewritten module into `out`.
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
            emit(out, 43u, {m.f32_ty, id_f32_0, 0x00000000u});
            if (need_true) emit(out, 41u, {m.bool_ty, id_true});
            if (need_false) emit(out, 42u, {m.bool_ty, id_false});
        }

        if ((in.op == 71u || in.op == 5u) && in.wc >= 2u && drop_decor_ids.count(m.arg(in, 0))) continue;

        // 2B-(a): inject (id_has_w, id_w68) OpPhis at blk_merge1 (%103) right after existing OpPhis
        if (i == merge1_after_phis) {
            emit(out, 245u, {m.bool_ty, id_has_w, id_false, lbl_hdr1, id_true, lbl_tail1});
            emit(out, 245u, {m.f32_ty, id_w68, id_f32_0, lbl_hdr1, fw1.w_id, lbl_tail1});
        }

        // 2B-(c): skip dead Log2/FMul and replace Exp2 with Sqrt(x)
        if (sqrt_skip_idxs.count(i)) continue;
        if (auto it = sqrt_exp_to_x.find(i); it != sqrt_exp_to_x.end()) {
            emit(out, 12u, {m.f32_ty, m.arg(in, 1), m.glsl450_id, 31u /*Sqrt*/, it->second});
            continue;
        }

        // 2B-(a) + 2B-(b): rewrite fw2.blk_idx (%104)
        if (i == fw2.blk_idx) {
            emit_raw(fw2.blk_idx);   // OpLabel %104
            // Emit non-w2_slice instructions before fw2.w_def_idx (u, v clamping & scaling)
            for (uint32_t k = fw2.blk_idx + 1u; k < fw2.w_def_idx; k++) {
                if (!w2_slice_idxs.count(k)) emit_with_sqrt_fold(k);
            }
            // Bypass w2_slice when %68 already computed w and z >= 0!
            emit(out, 190u, {m.bool_ty, id_z_nonneg, fw2.z_canonical, id_f32_0});   // z >= 0.0
            emit(out, 167u, {m.bool_ty, id_reuse_w, id_has_w, id_z_nonneg});
            emit(out, 247u, {id_lbl_w_merge, 0u});
            emit(out, 250u, {id_reuse_w, id_lbl_w_merge, id_lbl_w_calc});

            emit(out, 248u, {id_lbl_w_calc});
            for (uint32_t si : w2_slice_sorted) {
                if (si == fw2.w_def_idx) {
                    const Insn& wi = m.insns[si];
                    std::vector<uint32_t> ops(wi.wc - 1u);
                    for (uint32_t k = 0; k < (uint32_t)wi.wc - 1u; k++) ops[k] = m.arg(wi, k);
                    ops[1] = id_w_calc;
                    emit_vec(out, wi.op, ops);
                } else {
                    emit_raw(si);
                }
            }
            emit(out, 249u, {id_lbl_w_merge});

            emit(out, 248u, {id_lbl_w_merge});
            emit(out, 245u, {m.f32_ty, fw2.w_id, id_w68, lbl_w2, id_w_calc, id_lbl_w_calc});

            // Emit rest of %104, injecting 2B-(b) achromatic Exp2 at exps104[2].exp_idx
            for (uint32_t k = fw2.w_def_idx + 1u; k < fw2.blk_end; k++) {
                if (w2_slice_idxs.count(k)) continue;
                if (do_achrom_104 && skip_a104_idxs.count(k)) {
                    if (k == exps104[2].exp_idx) {
                        emit(out, 170u, {m.bool_ty, id_a1_eq01, exps104[0].tau_u, exps104[1].tau_u});
                        emit(out, 170u, {m.bool_ty, id_a1_eq12, exps104[1].tau_u, exps104[2].tau_u});
                        emit(out, 167u, {m.bool_ty, id_a1_and, id_a1_eq01, id_a1_eq12});
                        emit(out, 247u, {id_lbl_a1_merge, 0u});
                        emit(out, 250u, {id_a1_and, id_lbl_a1_merge, id_lbl_a1_chrom});

                        emit(out, 248u, {id_lbl_a1_chrom});
                        emit(out, 198u, {m.u32_ty, id_a1_c1_xor, exps104[1].tau_u, exps104[1].sign_mask});
                        emit(out, 124u, {m.f32_ty, id_a1_c1_bc, id_a1_c1_xor});
                        emit(out, 12u, {m.f32_ty, id_a1_c1_exp, m.glsl450_id, 29u, id_a1_c1_bc});
                        emit(out, 198u, {m.u32_ty, id_a1_c2_xor, exps104[2].tau_u, exps104[2].sign_mask});
                        emit(out, 124u, {m.f32_ty, id_a1_c2_bc, id_a1_c2_xor});
                        emit(out, 12u, {m.f32_ty, id_a1_c2_exp, m.glsl450_id, 29u, id_a1_c2_bc});
                        emit(out, 249u, {id_lbl_a1_merge});

                        emit(out, 248u, {id_lbl_a1_merge});
                        emit(out, 245u,
                             {m.f32_ty, exps104[1].exp_id, exps104[0].exp_id, id_lbl_w_merge, id_a1_c1_exp,
                              id_lbl_a1_chrom});
                        emit(out, 245u,
                             {m.f32_ty, exps104[2].exp_id, exps104[0].exp_id, id_lbl_w_merge, id_a1_c2_exp,
                              id_lbl_a1_chrom});
                    }
                    continue;
                }
                emit_with_sqrt_fold(k);
            }

            i = fw2.blk_end - 1u;
            continue;
        }

        // Update OpPhis in blk_merge2 (%105): incoming label lbl_w2 (%104) -> final_lbl_104
        if (i > blk_merge2 && i < merge2_end && in.op == 245u) {
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
            for (uint32_t k = 3u; k < (uint32_t)ops.size(); k += 2u) {
                if (ops[k] == lbl_w2) ops[k] = final_lbl_104;
            }
            emit_vec(out, 245u, ops);
            continue;
        }

        // 2B-(b) in %106: bit-exact achromatic Exp2 on the 3 post-sample Exp2(f32)
        if (do_achrom_106 && i > blk_106 && i < end_106 && skip_a106_idxs.count(i)) {
            if (i == exps106[2].exp_idx) {
                emit(out, 180u, {m.bool_ty, id_a2_eq01, exps106[0].arg_f32, exps106[1].arg_f32});   // OpFOrdEqual
                emit(out, 180u, {m.bool_ty, id_a2_eq12, exps106[1].arg_f32, exps106[2].arg_f32});
                emit(out, 167u, {m.bool_ty, id_a2_and, id_a2_eq01, id_a2_eq12});
                emit(out, 247u, {id_lbl_a2_merge, 0u});
                emit(out, 250u, {id_a2_and, id_lbl_a2_merge, id_lbl_a2_chrom});

                emit(out, 248u, {id_lbl_a2_chrom});
                emit(out, 12u, {m.f32_ty, id_a2_c1_exp, m.glsl450_id, 29u, exps106[1].arg_f32});
                emit(out, 12u, {m.f32_ty, id_a2_c2_exp, m.glsl450_id, 29u, exps106[2].arg_f32});
                emit(out, 249u, {id_lbl_a2_merge});

                emit(out, 248u, {id_lbl_a2_merge});
                emit(out, 245u, {m.f32_ty, exps106[1].exp_id, exps106[0].exp_id, lbl_106, id_a2_c1_exp, id_lbl_a2_chrom});
                emit(out, 245u, {m.f32_ty, exps106[2].exp_id, exps106[0].exp_id, lbl_106, id_a2_c2_exp, id_lbl_a2_chrom});
            }
            continue;
        }

        // Update OpPhis in blk_107 (%107): incoming label lbl_106 -> id_lbl_a2_merge
        if (do_achrom_106 && i > blk_107 && i < end_107 && in.op == 245u) {
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
            for (uint32_t k = 3u; k < (uint32_t)ops.size(); k += 2u) {
                if (ops[k] == lbl_106) ops[k] = id_lbl_a2_merge;
            }
            emit_vec(out, 245u, ops);
            continue;
        }

        emit_raw(i);
    }

    if (report) {
        report->fog_comp_matched = true;
        report->fog_w_reused = true;
        report->fog_achrom_blocks = (do_achrom_104 ? 1u : 0u) + (do_achrom_106 ? 1u : 0u);
        report->fog_sqrt_folded = (uint32_t)sqrt_folds.size();
    }
    return true;
}

// ============================================================================
// Shared Helpers for Targets 3A / 3B / 3C
// ============================================================================
inline bool is_uniform_or_tex_ptr(const ParsedModule& m, uint32_t ptr_id) {
    const Insn* cur = m.def_of(ptr_id);
    for (int d = 0; d < 8 && cur; d++) {
        if (cur->op == 59u && cur->wc >= 4u) {
            const uint32_t sc = m.arg(*cur, 2);
            return sc == 0u || sc == 2u;   // UniformConstant or Uniform
        }
        if ((cur->op == 65u || cur->op == 66u) && cur->wc >= 4u) {
            cur = m.def_of(m.arg(*cur, 2));
            continue;
        }
        break;
    }
    return false;
}

inline void emit_remapped(std::vector<uint32_t>& out, const ParsedModule& m, const Insn& in,
                          const std::unordered_map<uint32_t, uint32_t>& remap, uint32_t new_res_id = 0u) {
    const uint32_t* code = m.code;
    if (remap.empty() && new_res_id == 0u) {
        for (uint32_t k = 0; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);
        return;
    }
    std::vector<uint32_t> tmp(in.wc);
    for (uint32_t k = 0; k < (uint32_t)in.wc; k++) tmp[k] = code[in.off + k];
    spirv_pass_common::walk_ids(tmp.data(), in.wc, switch_literal_words(m, in),
                                [&](uint32_t pos, uint32_t id, bool is_def) {
        if (is_def) {
            if (new_res_id != 0u) tmp[pos] = new_res_id;
        } else {
            auto it = remap.find(id);
            if (it != remap.end()) tmp[pos] = it->second;
        }
    });
    for (uint32_t w : tmp) out.push_back(w);
}

inline uint32_t trace_uniform_const_tex_var(const ParsedModule& m, uint32_t img_id) {
    const Insn* cur = m.def_of(img_id);
    if (cur && cur->op == 100u && cur->wc == 4u) {   // OpImage
        cur = m.def_of(m.arg(*cur, 2));
    }
    if (cur && cur->op == 61u && cur->wc >= 4u) {    // OpLoad
        const uint32_t pid = m.arg(*cur, 2);
        const Insn* vd = m.def_of(pid);
        if (vd && vd->op == 59u && vd->wc >= 4u && m.arg(*vd, 2) == 0u) return pid;   // UniformConstant
    }
    return 0u;
}

inline uint64_t canonical_lod_key(const ParsedModule& m, uint32_t lod_id) {
    // Unwrap trivial OpSelect(cond, x, x) -> x (common Vulkan/guest bounds-check idiom)
    if (const Insn* sd = m.def_of(lod_id); sd && sd->op == 169u && sd->wc == 6u && m.arg(*sd, 3) == m.arg(*sd, 4)) {
        lod_id = m.arg(*sd, 3);
    }
    auto it = m.const_u32.find(lod_id);
    if (it != m.const_u32.end()) return (1ull << 32) | (uint64_t)it->second;
    return (uint64_t)lod_id;
}

inline uint32_t collect_intrablock_image_query_cse(const ParsedModule& m, uint32_t start_idx, uint32_t end_idx,
                                                   std::unordered_set<uint32_t>& skip_idxs,
                                                   std::unordered_map<uint32_t, uint32_t>& id_remap,
                                                   std::unordered_set<uint32_t>& drop_decor_ids) {
    struct SizeKey {
        uint32_t tex_var = 0;
        uint32_t res_ty = 0;
        uint64_t lod_key = 0;
        bool operator==(const SizeKey& o) const {
            return tex_var == o.tex_var && res_ty == o.res_ty && lod_key == o.lod_key;
        }
    };
    struct SizeKeyHash {
        size_t operator()(const SizeKey& k) const {
            uint64_t h = ((uint64_t)k.tex_var << 32) ^ (uint64_t)k.res_ty;
            h ^= k.lod_key * 0x9e3779b97f4a7c15ull;
            return (size_t)h;
        }
    };

    uint32_t count = 0;
    for (uint32_t bi = start_idx; bi < end_idx;) {
        if (m.insns[bi].op != 248u) { bi++; continue; }
        const uint32_t be = m.block_end(bi, end_idx);
        std::unordered_map<uint64_t, uint32_t> first_levels;
        std::unordered_map<SizeKey, uint32_t, SizeKeyHash> first_size;
        for (uint32_t i = bi + 1u; i < be; i++) {
            const Insn& in = m.insns[i];
            if (in.op == 106u && in.wc == 4u) {   // OpImageQueryLevels %ty %res %img
                const uint32_t tv = trace_uniform_const_tex_var(m, m.arg(in, 2));
                if (!tv) continue;
                const uint64_t key = ((uint64_t)tv << 32) | (uint64_t)m.arg(in, 0);
                auto it = first_levels.find(key);
                if (it != first_levels.end()) {
                    skip_idxs.insert(i);
                    id_remap[m.arg(in, 1)] = it->second;
                    drop_decor_ids.insert(m.arg(in, 1));
                    count++;
                } else {
                    first_levels[key] = m.arg(in, 1);
                }
            } else if (in.op == 103u && in.wc == 5u) {   // OpImageQuerySizeLod %ty %res %img %lod
                const uint32_t tv = trace_uniform_const_tex_var(m, m.arg(in, 2));
                if (!tv) continue;
                const SizeKey key{tv, m.arg(in, 0), canonical_lod_key(m, m.arg(in, 3))};
                auto it = first_size.find(key);
                if (it != first_size.end()) {
                    skip_idxs.insert(i);
                    id_remap[m.arg(in, 1)] = it->second;
                    drop_decor_ids.insert(m.arg(in, 1));
                    count++;
                } else {
                    first_size[key] = m.arg(in, 1);
                }
            }
        }
        bi = be;
    }
    return count;
}

inline bool is_const_f32_val(const ParsedModule& m, uint32_t id, float& val_out) {
    auto it = m.const_f32_bits.find(id);
    if (it == m.const_f32_bits.end()) return false;
    float f = 0.0f;
    std::memcpy(&f, &it->second, sizeof(f));
    if (!std::isfinite(f)) return false;
    val_out = f;
    return true;
}

inline bool match_binop_unordered(const ParsedModule& m, const Insn& in, uint32_t a, uint32_t b) {
    return (m.arg(in, 2) == a && m.arg(in, 3) == b) || (m.arg(in, 2) == b && m.arg(in, 3) == a);
}

inline uint32_t unwrap_bitcast_u32_to_f32(const ParsedModule& m, uint32_t f_id) {
    const Insn* d = m.def_of(f_id);
    if (d && d->op == 124u && d->wc == 4u && m.arg(*d, 0) == m.f32_ty) return m.arg(*d, 2);
    return 0u;
}

inline uint32_t unwrap_neg_f32_from_u32(const ParsedModule& m, uint32_t f_id) {
    // Match Bitcast<f32>(BitwiseXor(u32_val, 0x80000000)) -> u32_val
    const uint32_t u = unwrap_bitcast_u32_to_f32(m, f_id);
    if (!u) return 0u;
    const Insn* xd = m.def_of(u);
    if (!xd || xd->op != 198u || xd->wc != 5u) return 0u;
    if (is_const_u32(m, m.arg(*xd, 3), 0x80000000u)) return m.arg(*xd, 2);
    if (is_const_u32(m, m.arg(*xd, 2), 0x80000000u)) return m.arg(*xd, 3);
    return 0u;
}

inline bool match_fsub_u32_bits(const ParsedModule& m, uint32_t f_id, uint32_t a_u32, uint32_t b_u32) {
    // Match FAdd(Bitcast<f32>(a_u32), Bitcast<f32>(Xor(b_u32, 0x80000000))) in either operand order
    const Insn* d = m.def_of(f_id);
    if (!d || d->op != 129u || d->wc != 5u) return false;
    const uint32_t op0 = m.arg(*d, 2), op1 = m.arg(*d, 3);
    if (unwrap_bitcast_u32_to_f32(m, op0) == a_u32 && unwrap_neg_f32_from_u32(m, op1) == b_u32) return true;
    if (unwrap_bitcast_u32_to_f32(m, op1) == a_u32 && unwrap_neg_f32_from_u32(m, op0) == b_u32) return true;
    return false;
}

// ============================================================================
// Target 3A: SMAA Pass 1 (e.g. 26fe0c70)
//   - Replace 515-insn 32x OpGroupNonUniformBroadcast masked ballot-sum chain
//     with OpGroupNonUniformAny early wave-exit + OpGroupNonUniformIAdd Reduce
//   - Flip OpExecutionMode DenormPreserve 32 -> DenormFlushToZero 32
//   - Clear DontInline on entry-called SSBO store helpers (e.g. %164)
//   - Intra-block OpImageQueryLevels / OpImageQuerySizeLod CSE
// ============================================================================
inline bool try_optimize_smaa_pass1(const ParsedModule& m, const Options& opts, std::vector<uint32_t>& out,
                                    Report* report) {
    if (m.exec_model != 5u) return false;
    if (!opts.allow_32lane_subg || !opts.allow_subg_vote_arith) return false;
    if (m.wg_x == 0u || m.wg_y == 0u || m.wg_z == 0u) return false;
    const uint64_t wg_xy = (uint64_t)m.wg_x * (uint64_t)m.wg_y;
    if (wg_xy > opts.max_32lane_invocations || (uint64_t)m.wg_z > opts.max_32lane_invocations / wg_xy) return false;
    if (!m.subg_lid_var || !m.const_true || !m.caps.count(64u /*GroupNonUniformBallot*/)) return false;

    const uint32_t* code = m.code;

    // 1. Structurally match the 32-lane OpGroupNonUniformBroadcast masked ballot-sum chain in entry_fn.
    bool matched = false;
    uint32_t blk_idx = 0, blk_end = 0;
    uint32_t bitcnt_idx = 0, val_id = 0, bits_id = 0;
    uint32_t ballot_idx = 0, chain_end_idx = 0;
    uint32_t u32_0_id = 0, u32_3_id = 0;
    uint32_t final_sum_id = 0, nz_sum_idx = 0, nz_sum_id = 0, is_zero_idx = 0, is_zero_id = 0;
    uint32_t lbl_cont = 0, cont_idx = 0;
    std::unordered_set<uint32_t> drop_insn_idxs;
    std::unordered_set<uint32_t> drop_decor_ids;

    for (uint32_t bi = m.entry_start + 1u; bi < m.entry_end && !matched;) {
        if (m.insns[bi].op != 248u) { bi++; continue; }
        const uint32_t be = m.block_end(bi, m.entry_end);
        for (uint32_t i = bi + 1u; i + 510u < be && !matched; i++) {
            const Insn& bal = m.insns[i];
            if (bal.op != 339u || bal.wc != 5u) continue;   // OpGroupNonUniformBallot
            if (!is_const_u32(m, m.arg(bal, 2), 3u) || m.arg(bal, 3) != m.const_true) continue;
            const uint32_t ballot_id = m.arg(bal, 1);
            const uint32_t scope3 = m.arg(bal, 2);

            const Insn& ext = m.insns[i + 1u];
            if (ext.op != 81u || ext.wc != 5u || m.arg(ext, 0) != m.u32_ty || m.arg(ext, 2) != ballot_id ||
                m.arg(ext, 3) != 0u)
                continue;
            const uint32_t mask_id = m.arg(ext, 1);

            uint32_t p = i + 2u;
            uint32_t cand_val_id = 0;
            uint32_t acc_id = 0;
            bool ok = true;
            for (uint32_t lane = 0; lane < 32u && ok; lane++) {
                const uint32_t need = (lane == 0u) ? 15u : 16u;
                if (p + need >= be) { ok = false; break; }
                const Insn& i0 = m.insns[p + 0u];   // OpNot 0
                const Insn& i1 = m.insns[p + 1u];   // OpLoad SubgroupLocalInvocationId
                const Insn& i2 = m.insns[p + 2u];   // BitwiseAnd(lid, 0)
                const Insn& i3 = m.insns[p + 3u];   // BitwiseAnd(31, not0)
                const Insn& i4 = m.insns[p + 4u];   // BitwiseOr(and0, and31)
                const Insn& i5 = m.insns[p + 5u];   // BitwiseAnd(lane, 31)
                const Insn& i6 = m.insns[p + 6u];   // BitwiseAnd(k, not0)
                const Insn& i7 = m.insns[p + 7u];   // BitwiseOr(k2, and0)
                const Insn& i8 = m.insns[p + 8u];   // SLessThanEqual(lo, hi) -> always true (lane <= 31)
                const Insn& i9 = m.insns[p + 9u];   // OpGroupNonUniformBroadcast(3, val, lane)
                const Insn& i10 = m.insns[p + 10u]; // OpSelect(cmp, bcast, val)
                const Insn& i11 = m.insns[p + 11u]; // ShiftRightLogical(mask, lane)
                const Insn& i12 = m.insns[p + 12u]; // BitwiseAnd(shr, 1)
                const Insn& i13 = m.insns[p + 13u]; // SNegate(bit)
                const Insn& i14 = m.insns[p + 14u]; // BitwiseAnd(sel, neg)

                if (i0.op != 200u || i0.wc != 4u || !is_const_u32(m, m.arg(i0, 2), 0u)) { ok = false; break; }
                const uint32_t t_not = m.arg(i0, 1);
                if (i1.op != 61u || i1.wc < 4u || m.arg(i1, 2) != m.subg_lid_var) { ok = false; break; }
                const uint32_t t_lid = m.arg(i1, 1);
                if (i2.op != 199u || i2.wc != 5u ||
                    !((m.arg(i2, 2) == t_lid && is_const_u32(m, m.arg(i2, 3), 0u)) ||
                      (m.arg(i2, 3) == t_lid && is_const_u32(m, m.arg(i2, 2), 0u)))) { ok = false; break; }
                const uint32_t t_and0 = m.arg(i2, 1);
                if (i3.op != 199u || i3.wc != 5u ||
                    !((m.arg(i3, 3) == t_not && is_const_u32(m, m.arg(i3, 2), 31u)) ||
                      (m.arg(i3, 2) == t_not && is_const_u32(m, m.arg(i3, 3), 31u)))) { ok = false; break; }
                const uint32_t t_and31 = m.arg(i3, 1);
                if (i4.op != 197u || i4.wc != 5u || !match_binop_unordered(m, i4, t_and0, t_and31)) { ok = false; break; }
                const uint32_t t_hi = m.arg(i4, 1);
                if (i5.op != 199u || i5.wc != 5u ||
                    !((is_const_u32(m, m.arg(i5, 2), lane) && is_const_u32(m, m.arg(i5, 3), 31u)) ||
                      (is_const_u32(m, m.arg(i5, 3), lane) && is_const_u32(m, m.arg(i5, 2), 31u)))) { ok = false; break; }
                const uint32_t t_k = m.arg(i5, 1);
                if (i6.op != 199u || i6.wc != 5u || !match_binop_unordered(m, i6, t_k, t_not)) { ok = false; break; }
                const uint32_t t_k2 = m.arg(i6, 1);
                if (i7.op != 197u || i7.wc != 5u || !match_binop_unordered(m, i7, t_k2, t_and0)) { ok = false; break; }
                const uint32_t t_lo = m.arg(i7, 1);
                if (i8.op != 179u || i8.wc != 5u || m.arg(i8, 2) != t_lo || m.arg(i8, 3) != t_hi) { ok = false; break; }
                const uint32_t t_cmp = m.arg(i8, 1);

                if (i9.op != 337u || i9.wc != 6u || m.arg(i9, 0) != m.u32_ty ||
                    !is_const_u32(m, m.arg(i9, 2), 3u) || !is_const_u32(m, m.arg(i9, 4), lane)) { ok = false; break; }
                if (lane == 0u) cand_val_id = m.arg(i9, 3);
                else if (m.arg(i9, 3) != cand_val_id) { ok = false; break; }
                const uint32_t t_bcast = m.arg(i9, 1);

                if (i10.op != 169u || i10.wc != 6u || m.arg(i10, 2) != t_cmp || m.arg(i10, 3) != t_bcast ||
                    m.arg(i10, 4) != cand_val_id) { ok = false; break; }
                const uint32_t t_sel = m.arg(i10, 1);

                if (i11.op != 194u || i11.wc != 5u || m.arg(i11, 2) != mask_id || !is_const_u32(m, m.arg(i11, 3), lane)) {
                    ok = false; break;
                }
                const uint32_t t_shr = m.arg(i11, 1);
                if (i12.op != 199u || i12.wc != 5u ||
                    !((m.arg(i12, 2) == t_shr && is_const_u32(m, m.arg(i12, 3), 1u)) ||
                      (m.arg(i12, 3) == t_shr && is_const_u32(m, m.arg(i12, 2), 1u)))) { ok = false; break; }
                const uint32_t t_bit = m.arg(i12, 1);
                if (i13.op != 126u || i13.wc != 4u || m.arg(i13, 2) != t_bit) { ok = false; break; }
                const uint32_t t_neg = m.arg(i13, 1);
                if (i14.op != 199u || i14.wc != 5u || !match_binop_unordered(m, i14, t_sel, t_neg)) { ok = false; break; }
                const uint32_t t_val = m.arg(i14, 1);

                if (lane == 0u) {
                    acc_id = t_val;
                    p += 15u;
                } else {
                    const Insn& i15 = m.insns[p + 15u];
                    if (i15.op != 128u || i15.wc != 5u || !match_binop_unordered(m, i15, acc_id, t_val)) {
                        ok = false; break;
                    }
                    acc_id = m.arg(i15, 1);
                    p += 16u;
                }
            }
            if (!ok || !cand_val_id || !acc_id) continue;

            // Verify cand_val_id = OpBitCount %u32 %bits_id in same block before ballot_idx
            const Insn* bcd = m.def_of(cand_val_id);
            if (!bcd || bcd->op != 205u || bcd->wc != 4u || m.arg(*bcd, 0) != m.u32_ty) continue;
            const uint32_t cand_bc_idx = (uint32_t)m.def_idx[cand_val_id];
            if (cand_bc_idx <= bi || cand_bc_idx >= i) continue;
            const uint32_t cand_bits_id = m.arg(*bcd, 2);

            const uint32_t cand_chain_end = p - 1u;

            // Verify ZERO external uses of any intermediate ID defined in [i, cand_chain_end] except acc_id!
            std::unordered_set<uint32_t> chain_defs;
            for (uint32_t k = i; k <= cand_chain_end; k++) {
                const uint32_t rid = result_id_of(code + m.insns[k].off, m.insns[k].wc);
                if (rid && rid != acc_id) chain_defs.insert(rid);
            }
            bool ext_leak = false;
            for (uint32_t k = m.entry_start; k < m.entry_end && !ext_leak; k++) {
                if (k >= i && k <= cand_chain_end) continue;
                if (!walk_ids(m, m.insns[k], [&](uint32_t, uint32_t id, bool is_def) {
                        if (!is_def && chain_defs.count(id)) ext_leak = true;
                    }))
                    ext_leak = true;
            }
            if (ext_leak) continue;

            // Verify cand_val_id has ZERO uses inside (cand_bc_idx, be) outside [i, cand_chain_end]
            bool val_used_early = false;
            for (uint32_t k = cand_bc_idx + 1u; k < be && !val_used_early; k++) {
                if (k >= i && k <= cand_chain_end) continue;
                if (!walk_ids(m, m.insns[k], [&](uint32_t, uint32_t id, bool is_def) {
                        if (!is_def && id == cand_val_id) val_used_early = true;
                    }))
                    val_used_early = true;
            }
            if (val_used_early) continue;

            // Optional zero-add: %shl = OpShiftLeftLogical(0, _); %sum = OpIAdd(%shl, acc_id)
            uint32_t tail_p = p;
            uint32_t cand_final_sum = acc_id;
            std::unordered_set<uint32_t> cand_drops;
            std::unordered_set<uint32_t> cand_drop_decors = chain_defs;
            for (uint32_t k = i; k <= cand_chain_end; k++) cand_drops.insert(k);
            cand_drops.insert(cand_bc_idx);

            if (p + 2u < be && m.insns[p].op == 196u && m.insns[p].wc == 5u && is_const_u32(m, m.arg(m.insns[p], 2), 0u) &&
                m.insns[p + 1u].op == 128u && m.insns[p + 1u].wc == 5u &&
                match_binop_unordered(m, m.insns[p + 1u], m.arg(m.insns[p], 1), acc_id) &&
                m.use_count[acc_id] == 1u && m.use_count[m.arg(m.insns[p], 1)] == 1u) {
                cand_drops.insert(p);
                cand_drops.insert(p + 1u);
                cand_drop_decors.insert(acc_id);
                cand_drop_decors.insert(m.arg(m.insns[p], 1));
                cand_final_sum = m.arg(m.insns[p + 1u], 1);
                tail_p = p + 2u;
            }

            // Match exact tail of block bi:
            //   tail_p+0: OpINotEqual %bool %nz_sum %final_sum %u32_0
            //   tail_p+1: OpLogicalNot %bool %is_zero %nz_sum
            //   tail_p+2: OpSelectionMerge %lbl_cont 0
            //   tail_p+3: OpBranchConditional %is_zero %lbl_ret %lbl_cont  (== be - 1)
            if (tail_p + 4u != be) continue;
            const Insn& in_ne = m.insns[tail_p];
            const Insn& in_not = m.insns[tail_p + 1u];
            const Insn& in_sm = m.insns[tail_p + 2u];
            const Insn& in_bc = m.insns[tail_p + 3u];
            if (in_ne.op != 171u || in_ne.wc != 5u) continue;
            uint32_t cand_u32_0 = 0;
            if (m.arg(in_ne, 2) == cand_final_sum && is_const_u32(m, m.arg(in_ne, 3), 0u)) cand_u32_0 = m.arg(in_ne, 3);
            else if (m.arg(in_ne, 3) == cand_final_sum && is_const_u32(m, m.arg(in_ne, 2), 0u)) cand_u32_0 = m.arg(in_ne, 2);
            else continue;

            const uint32_t cand_nz_sum = m.arg(in_ne, 1);
            if (in_not.op != 168u || in_not.wc != 4u || m.arg(in_not, 2) != cand_nz_sum) continue;
            const uint32_t cand_is_zero = m.arg(in_not, 1);
            if (m.use_count[cand_is_zero] != 1u) continue;
            if (in_sm.op != 247u || in_bc.op != 250u) continue;
            const uint32_t cand_lbl_cont = m.arg(in_sm, 0);
            const uint32_t cand_lbl_ret = m.arg(in_bc, 1);
            if (m.arg(in_bc, 0) != cand_is_zero || m.arg(in_bc, 2) != cand_lbl_cont) continue;

            // Verify cand_lbl_ret returns unconditionally (0-hop or 1-hop -> OpReturn) without reading anything
            if (cand_lbl_ret >= m.bound || m.def_idx[cand_lbl_ret] < 0) continue;
            {
                const uint32_t ri = (uint32_t)m.def_idx[cand_lbl_ret];
                const uint32_t re = m.block_end(ri, m.entry_end);
                bool pure_ret = (re == ri + 2u && m.insns[ri + 1u].op == 253u);
                if (!pure_ret && re == ri + 2u && m.insns[ri + 1u].op == 249u) {
                    const uint32_t r2 = m.arg(m.insns[ri + 1u], 0);
                    if (r2 < m.bound && m.def_idx[r2] >= 0) {
                        const uint32_t r2i = (uint32_t)m.def_idx[r2];
                        const uint32_t r2e = m.block_end(r2i, m.entry_end);
                        if (r2e == r2i + 2u && m.insns[r2i + 1u].op == 253u) pure_ret = true;
                    }
                }
                if (!pure_ret) continue;
            }

            // Verify cand_lbl_cont has no OpPhi and its ONLY predecessor in entry_fn is bi!
            if (cand_lbl_cont >= m.bound || m.def_idx[cand_lbl_cont] < 0) continue;
            const uint32_t cand_cont_idx = (uint32_t)m.def_idx[cand_lbl_cont];
            const uint32_t cand_cont_end = m.block_end(cand_cont_idx, m.entry_end);
            if (cand_cont_idx + 1u < cand_cont_end && m.insns[cand_cont_idx + 1u].op == 245u) continue;
            uint32_t cont_preds = 0;
            for (uint32_t b2 = m.entry_start + 1u; b2 < m.entry_end;) {
                if (m.insns[b2].op != 248u) { b2++; continue; }
                const uint32_t b2e = m.block_end(b2, m.entry_end);
                const Insn& term = m.insns[b2e - 1u];
                if (term.op == 249u && m.arg(term, 0) == cand_lbl_cont) cont_preds++;
                else if (term.op == 250u) {
                    if (m.arg(term, 1) == cand_lbl_cont) cont_preds++;
                    if (m.arg(term, 2) == cand_lbl_cont) cont_preds++;
                }
                b2 = b2e;
            }
            if (cont_preds != 1u) continue;

            cand_drops.insert(tail_p);   // nz_sum moved into lbl_cont

            matched = true;
            blk_idx = bi;
            blk_end = be;
            bitcnt_idx = cand_bc_idx;
            val_id = cand_val_id;
            bits_id = cand_bits_id;
            ballot_idx = i;
            chain_end_idx = cand_chain_end;
            u32_0_id = cand_u32_0;
            u32_3_id = scope3;
            final_sum_id = cand_final_sum;
            nz_sum_idx = tail_p;
            nz_sum_id = cand_nz_sum;
            is_zero_idx = tail_p + 1u;
            is_zero_id = cand_is_zero;
            lbl_cont = cand_lbl_cont;
            cont_idx = cand_cont_idx;
            drop_insn_idxs = std::move(cand_drops);
            drop_decor_ids = std::move(cand_drop_decors);
        }
        bi = be;
    }
    if (!matched) return false;
    (void)blk_idx;
    (void)blk_end;
    (void)bitcnt_idx;
    (void)ballot_idx;
    (void)chain_end_idx;
    (void)nz_sum_idx;
    (void)lbl_cont;

    // 2. Check DenormPreserve 32 -> DenormFlushToZero 32 opportunity.
    bool flip_ftz_32 = false;
    uint32_t other_denorm_preserve = 0;
    if (opts.allow_ftz_f32) {
        for (uint32_t i = 0; i < m.first_fn_idx; i++) {
            const Insn& in = m.insns[i];
            if (in.op == 16u && in.wc == 4u && m.arg(in, 0) == m.entry_fn && m.arg(in, 1) == 4459u /*DenormPreserve*/) {
                if (m.arg(in, 2) == 32u) flip_ftz_32 = true;
                else other_denorm_preserve++;
            }
        }
    }

    // 3. Identify helper functions called from entry_fn whose DontInline (bit 1) can be cleared.
    std::unordered_set<uint32_t> called_fns;
    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (m.insns[i].op == 57u && m.insns[i].wc >= 4u) called_fns.insert(m.arg(m.insns[i], 2));
    }

    // 4. Intra-block OpImageQueryLevels / OpImageQuerySizeLod CSE in entry_fn.
    std::unordered_map<uint32_t, uint32_t> cse_remap;
    const uint32_t cse_count = collect_intrablock_image_query_cse(m, m.entry_start, m.entry_end, drop_insn_idxs,
                                                                  cse_remap, drop_decor_ids);

    // 5. Allocate 2 fresh IDs for the early wave-exit check.
    uint32_t next_id = m.bound;
    const uint32_t id_lane_nz = next_id++;
    const uint32_t id_any_nz = next_id++;

    const bool need_cap_vote = !m.caps.count(62u /*GroupNonUniformVote*/);
    const bool need_cap_arith = !m.caps.count(63u /*GroupNonUniformArithmetic*/);
    const bool need_cap_ftz = flip_ftz_32 && !m.caps.count(4465u /*DenormFlushToZero*/);
    const bool drop_cap_preserve = flip_ftz_32 && (other_denorm_preserve == 0u);

    uint32_t dontinline_cleared = 0;
    out.clear();
    out.reserve(m.words);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    const uint32_t cap_ins_idx = (m.first_cap_idx != UINT32_MAX) ? m.first_cap_idx : 0u;
    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];

        if (i == cap_ins_idx) {
            if (need_cap_vote) emit(out, 17u, {62u});
            if (need_cap_arith) emit(out, 17u, {63u});
            if (need_cap_ftz) emit(out, 17u, {4465u});
        }

        if (drop_cap_preserve && in.op == 17u && in.wc == 2u && m.arg(in, 0) == 4464u) continue;

        if (flip_ftz_32 && in.op == 16u && in.wc == 4u && m.arg(in, 0) == m.entry_fn &&
            m.arg(in, 1) == 4459u && m.arg(in, 2) == 32u) {
            emit(out, 16u, {m.entry_fn, 4460u /*DenormFlushToZero*/, 32u});
            continue;
        }

        if ((in.op == 71u || in.op == 5u) && in.wc >= 2u && drop_decor_ids.count(m.arg(in, 0))) continue;

        if (in.op == 54u && in.wc == 5u && called_fns.count(m.arg(in, 1)) && (m.arg(in, 2) & 2u) != 0u) {
            emit(out, 54u, {m.arg(in, 0), m.arg(in, 1), m.arg(in, 2) & ~2u, m.arg(in, 3)});
            dontinline_cleared++;
            continue;
        }

        if (drop_insn_idxs.count(i)) continue;

        if (i == is_zero_idx) {
            emit(out, 171u, {m.bool_ty, id_lane_nz, bits_id, u32_0_id});             // bits != 0
            emit(out, 335u, {m.bool_ty, id_any_nz, u32_3_id, id_lane_nz});           // OpGroupNonUniformAny
            emit(out, 168u, {m.bool_ty, is_zero_id, id_any_nz});                     // !any
            continue;
        }

        emit_remapped(out, m, in, cse_remap);

        if (i == cont_idx) {
            emit(out, 205u, {m.u32_ty, val_id, bits_id});                            // OpBitCount
            emit(out, 349u, {m.u32_ty, final_sum_id, u32_3_id, 0u /*Reduce*/, val_id}); // OpGroupNonUniformIAdd
            emit(out, 171u, {m.bool_ty, nz_sum_id, final_sum_id, u32_0_id});         // sum != 0
        }
    }

    if (report) {
        report->smaa_matched = true;
        report->smaa_ballot_sum_replaced = true;
        report->smaa_ftz_flipped = flip_ftz_32;
        report->smaa_dontinline_cleared = dontinline_cleared;
        report->smaa_image_queries_cse = cse_count;
    }
    return true;
}

// ============================================================================
// Target 3B: 8x8x1 Fluid PDE (e.g. 48590e0b, Wave64-safe — zero subgroup ops!)
//   - Sinks the dead-when-zero obstacle ripple slice (5x Sin, 1x Cos, 5th array
//     texture fetch + angle/unpack/FMA) into a scalar `if (flag != 0)` branch
//   - Intra-block OpImageQueryLevels / OpImageQuerySizeLod CSE (7->1, 6->1)
// ============================================================================
inline bool try_optimize_fluid_pde(const ParsedModule& m, std::vector<uint32_t>& out, Report* report) {
    if (m.exec_model != 5u || m.fn_count != 1u) return false;
    if (m.wg_x != 8u || m.wg_y != 8u || m.wg_z != 1u) return false;
    if (m.has_subgroup_op_or_cap) return false;

    const uint32_t* code = m.code;

    // Locate entry block (%55)
    uint32_t bi = m.entry_start + 1u;
    while (bi < m.entry_end && m.insns[bi].op != 248u) bi++;
    if (bi >= m.entry_end) return false;
    const uint32_t be = m.block_end(bi, m.entry_end);
    const uint32_t lbl_bi = m.arg(m.insns[bi], 0);

    auto is_glsl_ext = [&](const Insn* d, uint32_t ext_op, uint32_t want_wc) -> bool {
        return d && d->op == 12u && d->wc == want_wc && m.arg(*d, 2) == m.glsl450_id && m.arg(*d, 3) == ext_op;
    };

    // Helper: verify id is FAdd(Sin, Sin)
    auto is_sum_of_two_sins = [&](uint32_t id) -> bool {
        const Insn* d = m.def_of(id);
        if (!d || d->op != 129u || d->wc != 5u) return false;
        const Insn* a = m.def_of(m.arg(*d, 2));
        const Insn* b = m.def_of(m.arg(*d, 3));
        return is_glsl_ext(a, 13u /*Sin*/, 6u) && is_glsl_ext(b, 13u /*Sin*/, 6u);
    };

    // Helper: verify angle of Sin/Cos traces through finite const FMuls to ConvertSToF/ConvertUToF
    auto is_finite_int_angle = [&](uint32_t id) -> bool {
        uint32_t cur = id;
        for (int depth = 0; depth < 6; depth++) {
            const Insn* d = m.def_of(cur);
            if (!d) return false;
            if (d->op == 111u || d->op == 112u) return true;   // OpConvertSToF / OpConvertUToF
            if (d->op == 133u && d->wc == 5u) {                // OpFMul by finite const
                float c = 0.0f;
                if (is_const_f32_val(m, m.arg(*d, 3), c)) { cur = m.arg(*d, 2); continue; }
                if (is_const_f32_val(m, m.arg(*d, 2), c)) { cur = m.arg(*d, 3); continue; }
            }
            return false;
        }
        return false;
    };

    // 1. Match y2 = Fma(Sin, m*sum1, Fma(Sin, m*sum0, base_y))
    //      and x2 = Fma(Cos, m*sum1, Fma(Cos, m*sum0, base_x))
    //    where m = ConvertSToF/UToF(flag_u32) * const_scale.
    uint32_t y2_idx = 0, x2_idx = 0;
    uint32_t y2_id = 0, x2_id = 0, base_y = 0, base_x = 0;
    uint32_t flag_u32 = 0, f_flag_id = 0, sum0_id = 0, sum1_id = 0;
    uint32_t p0_id = 0, p1_id = 0, m_id = 0, y1_id = 0, x1_id = 0;
    bool found = false;

    for (uint32_t i = bi + 1u; i < be && !found; i++) {
        const Insn& fy2 = m.insns[i];
        if (!is_glsl_ext(&fy2, 50u /*Fma*/, 8u)) continue;
        const uint32_t y1 = m.arg(fy2, 6);
        const Insn* fy1 = m.def_of(y1);
        if (!is_glsl_ext(fy1, 50u, 8u) || m.use_count[y1] != 1u) continue;
        if ((uint32_t)m.def_idx[y1] <= bi || (uint32_t)m.def_idx[y1] >= be) continue;

        // Identify shared s_ang = Sin(...) across fy2 and fy1
        uint32_t s_ang = 0, cand_p1 = 0, cand_p0 = 0;
        const uint32_t a2 = m.arg(fy2, 4), b2 = m.arg(fy2, 5);
        const uint32_t a1 = m.arg(*fy1, 4), b1 = m.arg(*fy1, 5);
        if (a2 == a1) { s_ang = a2; cand_p1 = b2; cand_p0 = b1; }
        else if (a2 == b1) { s_ang = a2; cand_p1 = b2; cand_p0 = a1; }
        else if (b2 == a1) { s_ang = b2; cand_p1 = a2; cand_p0 = b1; }
        else if (b2 == b1) { s_ang = b2; cand_p1 = a2; cand_p0 = a1; }
        else continue;

        const Insn* sd = m.def_of(s_ang);
        if (!is_glsl_ext(sd, 13u /*Sin*/, 6u) || !is_finite_int_angle(m.arg(*sd, 4))) continue;

        // Match p0 = m * sum0, p1 = m * sum1
        const Insn* dp0 = m.def_of(cand_p0);
        const Insn* dp1 = m.def_of(cand_p1);
        if (!dp0 || dp0->op != 133u || dp0->wc != 5u || !dp1 || dp1->op != 133u || dp1->wc != 5u) continue;
        uint32_t cand_m = 0, cand_s0 = 0, cand_s1 = 0;
        if (m.arg(*dp0, 2) == m.arg(*dp1, 2)) { cand_m = m.arg(*dp0, 2); cand_s0 = m.arg(*dp0, 3); cand_s1 = m.arg(*dp1, 3); }
        else if (m.arg(*dp0, 2) == m.arg(*dp1, 3)) { cand_m = m.arg(*dp0, 2); cand_s0 = m.arg(*dp0, 3); cand_s1 = m.arg(*dp1, 2); }
        else if (m.arg(*dp0, 3) == m.arg(*dp1, 2)) { cand_m = m.arg(*dp0, 3); cand_s0 = m.arg(*dp0, 2); cand_s1 = m.arg(*dp1, 3); }
        else if (m.arg(*dp0, 3) == m.arg(*dp1, 3)) { cand_m = m.arg(*dp0, 3); cand_s0 = m.arg(*dp0, 2); cand_s1 = m.arg(*dp1, 2); }
        else continue;

        if (!is_sum_of_two_sins(cand_s0) || !is_sum_of_two_sins(cand_s1)) continue;

        // Match m = ConvertSToF/UToF(flag_u32) * finite_const
        const Insn* dm = m.def_of(cand_m);
        if (!dm || dm->op != 133u || dm->wc != 5u) continue;
        float scale_v = 0.0f;
        uint32_t cand_ff = 0;
        if (is_const_f32_val(m, m.arg(*dm, 3), scale_v)) cand_ff = m.arg(*dm, 2);
        else if (is_const_f32_val(m, m.arg(*dm, 2), scale_v)) cand_ff = m.arg(*dm, 3);
        else continue;
        const Insn* dff = m.def_of(cand_ff);
        if (!dff || (dff->op != 111u && dff->op != 112u) || dff->wc != 4u) continue;
        const uint32_t cand_flag = m.arg(*dff, 2);
        if (cand_flag >= m.bound || m.def_idx[cand_flag] < 0) continue;
        if ((uint32_t)m.def_idx[cand_flag] <= bi || (uint32_t)m.def_idx[cand_flag] >= be) continue;

        // Find matching Cos partner x2 = Fma(Cos, cand_p1, Fma(Cos, cand_p0, base_x)) in same block!
        for (uint32_t j = bi + 1u; j < be; j++) {
            if (j == i) continue;
            const Insn& fx2 = m.insns[j];
            if (!is_glsl_ext(&fx2, 50u /*Fma*/, 8u)) continue;
            const uint32_t x1 = m.arg(fx2, 6);
            const Insn* fx1 = m.def_of(x1);
            if (!is_glsl_ext(fx1, 50u, 8u) || m.use_count[x1] != 1u) continue;
            if ((uint32_t)m.def_idx[x1] <= bi || (uint32_t)m.def_idx[x1] >= be) continue;

            uint32_t c_ang = 0, xp1 = 0, xp0 = 0;
            const uint32_t xa2 = m.arg(fx2, 4), xb2 = m.arg(fx2, 5);
            const uint32_t xa1 = m.arg(*fx1, 4), xb1 = m.arg(*fx1, 5);
            if (xa2 == xa1) { c_ang = xa2; xp1 = xb2; xp0 = xb1; }
            else if (xa2 == xb1) { c_ang = xa2; xp1 = xb2; xp0 = xa1; }
            else if (xb2 == xa1) { c_ang = xb2; xp1 = xa2; xp0 = xb1; }
            else if (xb2 == xb1) { c_ang = xb2; xp1 = xa2; xp0 = xa1; }
            else continue;

            if (xp0 != cand_p0 || xp1 != cand_p1) continue;
            const Insn* cd = m.def_of(c_ang);
            if (!is_glsl_ext(cd, 14u /*Cos*/, 6u) || !is_finite_int_angle(m.arg(*cd, 4))) continue;

            // Verify p0, p1, m have NO external uses outside {p0, p1, y1, y2, x1, x2}
            if (m.use_count[cand_p0] != 2u || m.use_count[cand_p1] != 2u || m.use_count[cand_m] != 2u) continue;

            y2_idx = i;
            x2_idx = j;
            y2_id = m.arg(fy2, 1);
            x2_id = m.arg(fx2, 1);
            base_y = m.arg(*fy1, 6);
            base_x = m.arg(*fx1, 6);
            flag_u32 = cand_flag;
            f_flag_id = cand_ff;
            sum0_id = cand_s0;
            sum1_id = cand_s1;
            p0_id = cand_p0;
            p1_id = cand_p1;
            m_id = cand_m;
            y1_id = y1;
            x1_id = x1;
            found = true;
            break;
        }
    }
    if (!found) return false;
    (void)sum0_id;
    (void)p0_id;
    (void)p1_id;
    (void)m_id;
    (void)y1_id;
    (void)x1_id;

    // 2. Check optional dead OpBitcast %u32 %sum1 (%616) whose only downstream use is a dead false-edge Phi!
    uint32_t bc_dead_idx = 0, bc_dead_id = 0;
    {
        // Build block-guard map: for every block B whose sole pred is a branch on cond C into true-branch B
        // (SelectionMerge M; BranchConditional C B M), record true_guard_of[B] = C and merge_guard_of[M] = (C, B).
        std::unordered_map<uint32_t, uint32_t> true_guard_of_blk;
        std::unordered_map<uint32_t, std::pair<uint32_t, uint32_t>> merge_guard_of_blk;
        for (uint32_t b = m.entry_start + 1u; b < m.entry_end;) {
            if (m.insns[b].op != 248u) { b++; continue; }
            const uint32_t b_end = m.block_end(b, m.entry_end);
            if (b_end >= b + 3u && m.insns[b_end - 2u].op == 247u && m.insns[b_end - 1u].op == 250u) {
                const uint32_t ml = m.arg(m.insns[b_end - 2u], 0);
                const uint32_t c = m.arg(m.insns[b_end - 1u], 0);
                const uint32_t t = m.arg(m.insns[b_end - 1u], 1);
                const uint32_t f = m.arg(m.insns[b_end - 1u], 2);
                if (f == ml && t != ml) {
                    true_guard_of_blk[t] = c;
                    merge_guard_of_blk[ml] = {c, t};
                }
            }
            b = b_end;
        }

        // Build per-ID user instruction list in entry_fn
        std::vector<std::vector<uint32_t>> raw_users(m.bound);
        for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
            if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                    if (!is_def && id < m.bound) raw_users[id].push_back(i);
                }))
                return false;
        }

        for (uint32_t u : raw_users[sum1_id]) {
            if (u <= bi || u >= be) continue;
            const Insn& in = m.insns[u];
            if (in.op != 124u || in.wc != 4u || m.arg(in, 0) != m.u32_ty) continue;
            const uint32_t cand = m.arg(in, 1);
            if (raw_users[cand].size() != 1u) continue;
            const uint32_t phi_u = raw_users[cand][0];
            if (m.insns[phi_u].op != 245u || m.insns[phi_u].wc != 7u) continue;
            const uint32_t phi_blk_idx = m.block_label_of(phi_u, m.entry_start);
            if (phi_blk_idx == UINT32_MAX) continue;
            const uint32_t phi_blk_lbl = m.arg(m.insns[phi_blk_idx], 0);
            auto mgit = merge_guard_of_blk.find(phi_blk_lbl);
            if (mgit == merge_guard_of_blk.end()) continue;
            const uint32_t guard_cond = mgit->second.first;
            const uint32_t guard_then = mgit->second.second;

            // Verify cand arrives ONLY on the non-then (false) edge of phi_u!
            const Insn& p0 = m.insns[phi_u];
            const bool on_false_edge =
                (m.arg(p0, 2) == cand && m.arg(p0, 3) == lbl_bi && m.arg(p0, 5) == guard_then && m.arg(p0, 4) != cand) ||
                (m.arg(p0, 4) == cand && m.arg(p0, 5) == lbl_bi && m.arg(p0, 3) == guard_then && m.arg(p0, 2) != cand);
            if (!on_false_edge) continue;

            // BFS all transitive uses of phi_u: every use must either be inside a block guarded by guard_cond==true
            // OR an OpPhi at a guard_cond-merge where our ID arrives ONLY on the false edge!
            bool dead_ok = true;
            std::vector<uint32_t> wl{m.arg(p0, 1)};
            std::unordered_set<uint32_t> seen;
            while (!wl.empty() && dead_ok) {
                const uint32_t vid = wl.back();
                wl.pop_back();
                if (!seen.insert(vid).second) continue;
                for (uint32_t ui : raw_users[vid]) {
                    const uint32_t ublk_idx = m.block_label_of(ui, m.entry_start);
                    if (ublk_idx == UINT32_MAX) { dead_ok = false; break; }
                    const uint32_t ublk_lbl = m.arg(m.insns[ublk_idx], 0);
                    if (auto tgit = true_guard_of_blk.find(ublk_lbl);
                        tgit != true_guard_of_blk.end() && tgit->second == guard_cond) {
                        continue;   // only read when guard_cond == true (where vid was overwritten!)
                    }
                    if (m.insns[ui].op == 245u && m.insns[ui].wc == 7u) {
                        auto m2 = merge_guard_of_blk.find(ublk_lbl);
                        if (m2 != merge_guard_of_blk.end() && m2->second.first == guard_cond) {
                            const uint32_t t2 = m2->second.second;
                            const Insn& pu = m.insns[ui];
                            const bool f_only =
                                (m.arg(pu, 2) == vid && m.arg(pu, 3) != t2 && m.arg(pu, 5) == t2 && m.arg(pu, 4) != vid) ||
                                (m.arg(pu, 4) == vid && m.arg(pu, 5) != t2 && m.arg(pu, 3) == t2 && m.arg(pu, 2) != vid);
                            if (f_only) {
                                wl.push_back(m.arg(pu, 1));
                                continue;
                            }
                        }
                    }
                    dead_ok = false;
                    break;
                }
            }
            if (dead_ok) {
                bc_dead_idx = u;
                bc_dead_id = cand;
                break;
            }
        }
    }

    // 3. Intra-block OpImageQueryLevels / OpImageQuerySizeLod CSE in entry_fn.
    std::unordered_set<uint32_t> cse_skip;
    std::unordered_map<uint32_t, uint32_t> cse_remap;
    std::unordered_set<uint32_t> drop_decor_ids;
    const uint32_t cse_count =
        collect_intrablock_image_query_cse(m, m.entry_start, m.entry_end, cse_skip, cse_remap, drop_decor_ids);

    // 4. Compute maximal pure/read-only backward slice inside block bi feeding ONLY {y2, x2, bc_dead}!
    const uint32_t max_root_idx = std::max(std::max(y2_idx, x2_idx), bc_dead_idx);
    std::vector<std::vector<uint32_t>> users_after_cse(m.bound);
    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (cse_skip.count(i)) continue;
        if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                if (is_def) return;
                auto it = cse_remap.find(id);
                const uint32_t eff = (it != cse_remap.end()) ? it->second : id;
                if (eff < m.bound) users_after_cse[eff].push_back(i);
            }))
            return false;
    }

    auto is_sinkable = [&](const Insn& in) -> bool {
        if (in.op == 61u) return in.wc >= 4u && is_uniform_or_tex_ptr(m, m.arg(in, 2));
        if (is_pure_op(in.op)) return true;
        return in.op == 95u /*OpImageFetch*/ || in.op == 100u /*OpImage*/ ||
               in.op == 103u /*OpImageQuerySizeLod*/ || in.op == 106u /*OpImageQueryLevels*/;
    };

    std::vector<uint8_t> in_sink(m.insns.size(), 0u);
    in_sink[y2_idx] = 1u;
    in_sink[x2_idx] = 1u;
    if (bc_dead_idx) in_sink[bc_dead_idx] = 1u;

    for (uint32_t k = max_root_idx; k > bi; k--) {
        if (cse_skip.count(k) || in_sink[k]) continue;
        const Insn& in = m.insns[k];
        const uint32_t rid = result_id_of(code + in.off, in.wc);
        if (!rid || rid == base_y || rid == base_x || rid == flag_u32 || rid == f_flag_id) continue;
        if (!is_sinkable(in)) continue;
        const auto& us = users_after_cse[rid];
        if (us.empty()) continue;
        bool all_in = true;
        for (uint32_t u : us) {
            if (u > max_root_idx || !in_sink[u]) { all_in = false; break; }
        }
        if (all_in) in_sink[k] = 1u;
    }

    // Verify we actually captured the ripple workload (>= 5 Sin, >= 1 Cos, >= 1 OpImageFetch)
    uint32_t n_sin = 0, n_cos = 0, n_fetch = 0, n_sunk = 0;
    for (uint32_t k = bi + 1u; k <= max_root_idx; k++) {
        if (!in_sink[k] || cse_skip.count(k)) continue;
        n_sunk++;
        const Insn& in = m.insns[k];
        if (is_glsl_ext(&in, 13u, 6u)) n_sin++;
        if (is_glsl_ext(&in, 14u, 6u)) n_cos++;
        if (in.op == 95u) n_fetch++;
    }
    if (n_sin < 5u || n_cos < 1u || n_fetch < 1u) return false;

    // Defer any non-sink instructions in (bi, max_root_idx] that transitively consume {y2_id, x2_id, bc_dead_id}
    // (e.g. %701 = OpBitcast %700 sitting between %700 and %702) until right after %lbl_merge's OpPhis!
    std::vector<uint8_t> defer_after_merge(m.insns.size(), 0u);
    {
        std::unordered_set<uint32_t> post_merge_defs{y2_id, x2_id};
        if (bc_dead_id) post_merge_defs.insert(bc_dead_id);
        for (uint32_t k = bi + 1u; k <= max_root_idx; k++) {
            if (cse_skip.count(k) || in_sink[k]) continue;
            bool uses_post = false;
            if (!walk_ids(m, m.insns[k], [&](uint32_t, uint32_t id, bool is_def) {
                    if (is_def) return;
                    auto it = cse_remap.find(id);
                    const uint32_t eff = (it != cse_remap.end()) ? it->second : id;
                    if (post_merge_defs.count(eff)) uses_post = true;
                }))
                return false;
            if (uses_post) {
                defer_after_merge[k] = 1u;
                const uint32_t rid = result_id_of(code + m.insns[k].off, m.insns[k].wc);
                if (rid) post_merge_defs.insert(rid);
            }
        }
        // Sanity: no instruction in_sink may depend on a deferred instruction
        for (uint32_t k = bi + 1u; k <= max_root_idx; k++) {
            if (!in_sink[k] || cse_skip.count(k)) continue;
            bool bad = false;
            if (!walk_ids(m, m.insns[k], [&](uint32_t, uint32_t id, bool is_def) {
                    if (is_def) return;
                    auto it = cse_remap.find(id);
                    const uint32_t eff = (it != cse_remap.end()) ? it->second : id;
                    if (eff < m.bound && m.def_idx[eff] >= 0 && defer_after_merge[(size_t)m.def_idx[eff]]) bad = true;
                }))
                return false;
            if (bad) return false;
        }
    }

    // 5. Allocate fresh SSA IDs and emit rewritten Wave64-safe module.
    uint32_t next_id = m.bound;
    const uint32_t id_u32_0 = next_id++;
    const uint32_t id_cond_nz = next_id++;
    const uint32_t id_lbl_ripple = next_id++;
    const uint32_t id_lbl_merge = next_id++;
    const uint32_t id_y2_calc = next_id++;
    const uint32_t id_x2_calc = next_id++;
    const uint32_t id_bc_calc = bc_dead_id ? next_id++ : 0u;

    drop_decor_ids.insert(y2_id);
    drop_decor_ids.insert(x2_id);
    if (bc_dead_id) drop_decor_ids.insert(bc_dead_id);

    out.clear();
    out.reserve(m.words + 48u);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];

        if (i == m.first_fn_idx) emit(out, 43u, {m.u32_ty, id_u32_0, 0u});
        if ((in.op == 71u || in.op == 5u) && in.wc >= 2u && drop_decor_ids.count(m.arg(in, 0))) continue;

        if (i == bi) {
            // Emit OpLabel %bi and all non-sunk, non-deferred instructions up to max_root_idx
            emit_remapped(out, m, m.insns[bi], cse_remap);
            for (uint32_t k = bi + 1u; k <= max_root_idx; k++) {
                if (cse_skip.count(k) || in_sink[k] || defer_after_merge[k]) continue;
                emit_remapped(out, m, m.insns[k], cse_remap);
            }
            // Scalar per-lane `if (flag_u32 != 0)` (ZERO subgroup ops -> stays unpinned Wave64!)
            emit(out, 171u, {m.bool_ty, id_cond_nz, flag_u32, id_u32_0});
            emit(out, 247u, {id_lbl_merge, 0u});
            emit(out, 250u, {id_cond_nz, id_lbl_ripple, id_lbl_merge});

            emit(out, 248u, {id_lbl_ripple});
            for (uint32_t k = bi + 1u; k <= max_root_idx; k++) {
                if (!in_sink[k] || cse_skip.count(k)) continue;
                uint32_t new_rid = 0u;
                if (k == y2_idx) new_rid = id_y2_calc;
                else if (k == x2_idx) new_rid = id_x2_calc;
                else if (bc_dead_id && k == bc_dead_idx) new_rid = id_bc_calc;
                emit_remapped(out, m, m.insns[k], cse_remap, new_rid);
            }
            emit(out, 249u, {id_lbl_merge});

            emit(out, 248u, {id_lbl_merge});
            emit(out, 245u, {m.f32_ty, y2_id, base_y, lbl_bi, id_y2_calc, id_lbl_ripple});
            emit(out, 245u, {m.f32_ty, x2_id, base_x, lbl_bi, id_x2_calc, id_lbl_ripple});
            if (bc_dead_id) emit(out, 245u, {m.u32_ty, bc_dead_id, id_u32_0, lbl_bi, id_bc_calc, id_lbl_ripple});

            for (uint32_t k = bi + 1u; k <= max_root_idx; k++) {
                if (!defer_after_merge[k] || cse_skip.count(k)) continue;
                emit_remapped(out, m, m.insns[k], cse_remap);
            }
            for (uint32_t k = max_root_idx + 1u; k < be; k++) {
                if (cse_skip.count(k)) continue;
                emit_remapped(out, m, m.insns[k], cse_remap);
            }
            i = be - 1u;
            continue;
        }

        if (cse_skip.count(i)) continue;

        // Update incoming label lbl_bi -> id_lbl_merge on any downstream OpPhi
        if (i >= be && i < m.entry_end && in.op == 245u) {
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
            for (uint32_t k = 2u; k + 1u < (uint32_t)ops.size(); k += 2u) {
                if (auto it = cse_remap.find(ops[k]); it != cse_remap.end()) ops[k] = it->second;
                if (ops[k + 1u] == lbl_bi) ops[k + 1u] = id_lbl_merge;
            }
            emit_vec(out, 245u, ops);
            continue;
        }

        emit_remapped(out, m, in, cse_remap);
    }

    if (report) {
        report->fluid_pde_matched = true;
        report->fluid_ripple_insns_guarded = n_sunk;
        report->fluid_image_queries_cse = cse_count;
    }
    return true;
}

// ============================================================================
// Target 3C: 8x8x1 2D Wind / Actor Wake (e.g. 35de103a, Wave64-safe!)
//   - Workgroup-uniform 8x8 tile AABB fast-reject on Loop 3 (c6, 4-way capsules)
//     and Loop 2 (c5, shifted ellipses), zero subgroup ops (stays Wave64!)
//   - Redundant Sqrt(x) -> Select(x == 0, 0, x * rsqrt(x)) when dominated by InverseSqrt(x)
//   - Intra-block OpImageQueryLevels / OpImageQuerySizeLod CSE on cs_tex0_50
// ============================================================================
inline bool try_optimize_wind_wake(const ParsedModule& m, std::vector<uint32_t>& out, Report* report) {
    if (m.exec_model != 5u || m.fn_count != 1u) return false;
    if (m.wg_x != 8u || m.wg_y != 8u || m.wg_z != 1u) return false;
    if (m.has_subgroup_op_or_cap || !m.wg_id_var || !m.lid_var) return false;

    const uint32_t* code = m.code;

    auto is_glsl_ext = [&](const Insn* d, uint32_t ext_op, uint32_t want_wc) -> bool {
        return d && d->op == 12u && d->wc == want_wc && m.arg(*d, 2) == m.glsl450_id && m.arg(*d, 3) == ext_op;
    };

    // Locate entry block (%76)
    uint32_t blk0 = m.entry_start + 1u;
    while (blk0 < m.entry_end && m.insns[blk0].op != 248u) blk0++;
    if (blk0 >= m.entry_end) return false;
    const uint32_t blk0_end = m.block_end(blk0, m.entry_end);

    // 1. Match exact world coordinate mapping in %76:
    //      world_c = ((ConvertUToF((wg.c << 3) + lid.c) + 0.5) + cbuf_off_c) * inv_scale
    //    where inv_scale = 1.0 / uniform_f32_load.
    struct CoordAxis {
        uint32_t wg_sh3 = 0;
        uint32_t off_f32 = 0;
        uint32_t inv_scale = 0;
        uint32_t world_f32 = 0;
        uint32_t world_u32 = 0;
    };
    CoordAxis ax_x{}, ax_y{};
    auto match_axis = [&](uint32_t mul_idx, uint32_t want_comp, CoordAxis& ax) -> bool {
        const Insn& mul = m.insns[mul_idx];
        if (mul.op != 133u || mul.wc != 5u || m.arg(mul, 0) != m.f32_ty) return false;
        for (int s = 0; s < 2; s++) {
            const uint32_t add_id = m.arg(mul, s == 0 ? 2u : 3u);
            const uint32_t inv_id = m.arg(mul, s == 0 ? 3u : 2u);
            const Insn* invd = m.def_of(inv_id);
            if (!invd || invd->op != 136u || invd->wc != 5u || !is_const_f32_bits(m, m.arg(*invd, 2), 0x3F800000u))
                continue;
            const Insn* sd = m.def_of(m.arg(*invd, 3));
            if (!sd || sd->op != 61u || !is_uniform_ptr(m, m.arg(*sd, 2))) continue;

            const Insn* add1 = m.def_of(add_id);
            if (!add1 || add1->op != 129u || add1->wc != 5u) continue;
            for (int t = 0; t < 2; t++) {
                const uint32_t p5_id = m.arg(*add1, t == 0 ? 2u : 3u);
                const uint32_t off_id = m.arg(*add1, t == 0 ? 3u : 2u);
                const Insn* offd = m.def_of(off_id);
                if (!offd || offd->op != 61u || !is_uniform_ptr(m, m.arg(*offd, 2))) continue;

                const Insn* add0 = m.def_of(p5_id);
                if (!add0 || add0->op != 129u || add0->wc != 5u) continue;
                uint32_t flt_id = 0;
                if (is_const_f32_bits(m, m.arg(*add0, 3), 0x3F000000u)) flt_id = m.arg(*add0, 2);
                else if (is_const_f32_bits(m, m.arg(*add0, 2), 0x3F000000u)) flt_id = m.arg(*add0, 3);
                else continue;

                const Insn* cvt = m.def_of(flt_id);
                if (!cvt || (cvt->op != 112u && cvt->op != 111u) || cvt->wc != 4u) continue;
                const Insn* iadd = m.def_of(m.arg(*cvt, 2));
                if (!iadd || iadd->op != 128u || iadd->wc != 5u) continue;
                for (int u = 0; u < 2; u++) {
                    const uint32_t sh_id = m.arg(*iadd, u == 0 ? 2u : 3u);
                    const uint32_t lid_id = m.arg(*iadd, u == 0 ? 3u : 2u);
                    const Insn* sh = m.def_of(sh_id);
                    const Insn* le = m.def_of(lid_id);
                    if (!sh || sh->op != 196u || sh->wc != 5u || !is_const_u32(m, m.arg(*sh, 3), 3u)) continue;
                    if (!le || le->op != 81u || le->wc != 5u || m.arg(*le, 3) != want_comp) continue;
                    const Insn* ll = m.def_of(m.arg(*le, 2));
                    if (!ll || ll->op != 61u || m.arg(*ll, 2) != m.lid_var) continue;
                    const Insn* we = m.def_of(m.arg(*sh, 2));
                    if (!we || we->op != 81u || we->wc != 5u || m.arg(*we, 3) != want_comp) continue;
                    const Insn* wl = m.def_of(m.arg(*we, 2));
                    if (!wl || wl->op != 61u || m.arg(*wl, 2) != m.wg_id_var) continue;

                    // Find OpBitcast %u32 world_f32 in blk0
                    uint32_t wu = 0;
                    const uint32_t wf = m.arg(mul, 1);
                    for (uint32_t k = mul_idx + 1u; k < blk0_end; k++) {
                        if (m.insns[k].op == 124u && m.insns[k].wc == 4u &&
                            m.arg(m.insns[k], 0) == m.u32_ty && m.arg(m.insns[k], 2) == wf) {
                            wu = m.arg(m.insns[k], 1);
                            break;
                        }
                    }
                    if (!wu) continue;
                    ax = {sh_id, off_id, inv_id, wf, wu};
                    return true;
                }
            }
        }
        return false;
    };

    for (uint32_t i = blk0 + 1u; i < blk0_end; i++) {
        if (!ax_x.world_u32) match_axis(i, 0u, ax_x);
        if (!ax_y.world_u32) match_axis(i, 1u, ax_y);
    }
    if (!ax_x.world_u32 || !ax_y.world_u32 || ax_x.inv_scale != ax_y.inv_scale) return false;

    const uint32_t aabb_after_idx = std::max({
        (uint32_t)m.def_idx[ax_x.wg_sh3], (uint32_t)m.def_idx[ax_y.wg_sh3],
        (uint32_t)m.def_idx[ax_x.off_f32], (uint32_t)m.def_idx[ax_y.off_f32],
        (uint32_t)m.def_idx[ax_x.inv_scale]
    });
    if (aabb_after_idx <= blk0 || aabb_after_idx >= blk0_end) return false;

    // Helper: prove an SSA ID resolves invariantly through OpPhis to root_u32
    auto is_invariant_of = [&](uint32_t id, uint32_t root_u32) -> bool {
        std::vector<uint32_t> wl{id};
        std::unordered_set<uint32_t> seen;
        while (!wl.empty()) {
            const uint32_t cur = wl.back();
            wl.pop_back();
            if (cur == root_u32) continue;
            if (!seen.insert(cur).second) continue;
            const Insn* d = m.def_of(cur);
            if (!d || d->op != 245u) return false;
            for (uint32_t k = 2u; k + 1u < (uint32_t)d->wc - 1u; k += 2u) {
                const uint32_t v = m.arg(*d, k);
                if (v != cur) wl.push_back(v);
            }
        }
        return true;
    };

    // Helper: match UBO u32x2 load at ((base_off + byte_off) >> 3), returning {var, ax_u, ay_u, chain_idxs}
    struct UboVec2 {
        uint32_t var = 0, x_u = 0, y_u = 0;
        std::vector<uint32_t> idxs;
    };
    auto find_ubo_vec2 = [&](uint32_t start_i, uint32_t end_i, uint32_t base_off, uint32_t byte_off,
                             uint32_t want_var, UboVec2& out_v) -> bool {
        for (uint32_t i = start_i; i < end_i; i++) {
            const Insn& ld = m.insns[i];
            if (ld.op != 61u || ld.wc < 4u) continue;
            const Insn* ac = m.def_of(m.arg(ld, 2));
            if (!ac || ac->op != 65u || ac->wc != 6u || !is_const_u32(m, m.arg(*ac, 3), 0u)) continue;
            const uint32_t var = m.arg(*ac, 2);
            if (want_var && var != want_var) continue;
            const Insn* vd = m.def_of(var);
            if (!vd || vd->op != 59u || m.arg(*vd, 2) != 2u) continue;   // Uniform
            const Insn* shr = m.def_of(m.arg(*ac, 4));
            if (!shr || shr->op != 194u || shr->wc != 5u || !is_const_u32(m, m.arg(*shr, 3), 3u)) continue;
            const Insn* add = m.def_of(m.arg(*shr, 2));
            if (!add || add->op != 128u || add->wc != 5u) continue;
            if (!((m.arg(*add, 2) == base_off && is_const_u32(m, m.arg(*add, 3), byte_off)) ||
                  (m.arg(*add, 3) == base_off && is_const_u32(m, m.arg(*add, 2), byte_off))))
                continue;
            const uint32_t lres = m.arg(ld, 1);
            uint32_t x_idx = 0, y_idx = 0, x_u = 0, y_u = 0;
            for (uint32_t k = i + 1u; k < end_i; k++) {
                if (m.insns[k].op == 81u && m.insns[k].wc == 5u && m.arg(m.insns[k], 2) == lres) {
                    if (m.arg(m.insns[k], 3) == 0u && !x_u) { x_idx = k; x_u = m.arg(m.insns[k], 1); }
                    if (m.arg(m.insns[k], 3) == 1u && !y_u) { y_idx = k; y_u = m.arg(m.insns[k], 1); }
                }
            }
            if (!x_u || !y_u) continue;
            out_v.var = var;
            out_v.x_u = x_u;
            out_v.y_u = y_u;
            out_v.idxs = {(uint32_t)m.def_idx[m.arg(*shr, 2)], (uint32_t)m.def_idx[m.arg(*ac, 4)],
                          (uint32_t)m.def_idx[m.arg(ld, 2)], i, x_idx, y_idx};
            return true;
        }
        return false;
    };

    // Helper: match UBO f32 load at ((base_off + byte_off) >> 2), returning {var, val_f, chain_idxs}
    struct UboF32 {
        uint32_t var = 0, val_f = 0;
        std::vector<uint32_t> idxs;
    };
    auto find_ubo_f32 = [&](uint32_t start_i, uint32_t end_i, uint32_t base_off, uint32_t byte_off,
                            uint32_t want_var, UboF32& out_f) -> bool {
        for (uint32_t i = start_i; i < end_i; i++) {
            const Insn& ld = m.insns[i];
            if (ld.op != 61u || ld.wc < 4u || m.arg(ld, 0) != m.f32_ty) continue;
            const Insn* ac = m.def_of(m.arg(ld, 2));
            if (!ac || ac->op != 65u || ac->wc != 6u || !is_const_u32(m, m.arg(*ac, 3), 0u)) continue;
            const uint32_t var = m.arg(*ac, 2);
            if (want_var && var != want_var) continue;
            const Insn* vd = m.def_of(var);
            if (!vd || vd->op != 59u || m.arg(*vd, 2) != 2u) continue;
            const Insn* shr = m.def_of(m.arg(*ac, 4));
            if (!shr || shr->op != 194u || shr->wc != 5u || !is_const_u32(m, m.arg(*shr, 3), 2u)) continue;
            const Insn* add = m.def_of(m.arg(*shr, 2));
            if (!add || add->op != 128u || add->wc != 5u) continue;
            if (!((m.arg(*add, 2) == base_off && is_const_u32(m, m.arg(*add, 3), byte_off)) ||
                  (m.arg(*add, 3) == base_off && is_const_u32(m, m.arg(*add, 2), byte_off))))
                continue;
            out_f.var = var;
            out_f.val_f = m.arg(ld, 1);
            out_f.idxs = {(uint32_t)m.def_idx[m.arg(*shr, 2)], (uint32_t)m.def_idx[m.arg(*ac, 4)],
                          (uint32_t)m.def_idx[m.arg(ld, 2)], i};
            return true;
        }
        return false;
    };

    // Build global user list for live-out / dead-Phi verification
    std::vector<std::vector<uint32_t>> raw_users(m.bound);
    for (uint32_t i = m.entry_start; i < m.entry_end; i++) {
        if (!walk_ids(m, m.insns[i], [&](uint32_t, uint32_t id, bool is_def) {
                if (!is_def && id < m.bound) raw_users[id].push_back(i);
            }))
            return false;
    }

    // Build simple selection-merge guard maps for dead-Phi verification
    std::unordered_map<uint32_t, uint32_t> true_guard_of_blk;
    std::unordered_map<uint32_t, std::pair<uint32_t, uint32_t>> merge_guard_of_blk;
    for (uint32_t b = m.entry_start + 1u; b < m.entry_end;) {
        if (m.insns[b].op != 248u) { b++; continue; }
        const uint32_t b_end = m.block_end(b, m.entry_end);
        if (b_end >= b + 3u && m.insns[b_end - 2u].op == 247u && m.insns[b_end - 1u].op == 250u) {
            const uint32_t ml = m.arg(m.insns[b_end - 2u], 0);
            const uint32_t c = m.arg(m.insns[b_end - 1u], 0);
            const uint32_t t = m.arg(m.insns[b_end - 1u], 1);
            const uint32_t f = m.arg(m.insns[b_end - 1u], 2);
            if (f == ml && t != ml) {
                true_guard_of_blk[t] = c;
                merge_guard_of_blk[ml] = {c, t};
            }
        }
        b = b_end;
    }

    // Helper: prove an SSA ID used ONLY outside loop is completely unobservable/dead
    auto is_dead_after_loop = [&](uint32_t id, uint32_t loop_cont_idx) -> bool {
        // Walk forward through OpPhis after loop_cont_idx until hitting a guarded Phi where it is overwritten
        // on the true edge and only read inside blocks where that same guard condition is true!
        std::vector<uint32_t> wl{id};
        std::unordered_set<uint32_t> seen;
        while (!wl.empty()) {
            const uint32_t cur = wl.back();
            wl.pop_back();
            if (!seen.insert(cur).second) continue;
            for (uint32_t ui : raw_users[cur]) {
                if (ui < loop_cont_idx) continue;   // in-loop uses are fine
                const Insn& in = m.insns[ui];
                if (in.op != 245u || in.wc != 7u) return false;
                const uint32_t ublk_idx = m.block_label_of(ui, m.entry_start);
                if (ublk_idx == UINT32_MAX) return false;
                const uint32_t ublk_lbl = m.arg(m.insns[ublk_idx], 0);
                if (auto mg = merge_guard_of_blk.find(ublk_lbl); mg != merge_guard_of_blk.end()) {
                    const uint32_t g_cond = mg->second.first;
                    const uint32_t g_then = mg->second.second;
                    const bool f_only =
                        (m.arg(in, 2) == cur && m.arg(in, 3) != g_then && m.arg(in, 5) == g_then && m.arg(in, 4) != cur) ||
                        (m.arg(in, 4) == cur && m.arg(in, 5) != g_then && m.arg(in, 3) == g_then && m.arg(in, 2) != cur);
                    if (f_only) {
                        // Verify all uses of in's result are inside g_cond-true blocks
                        const uint32_t pres = m.arg(in, 1);
                        bool all_guarded = true;
                        for (uint32_t u2 : raw_users[pres]) {
                            const uint32_t b2 = m.block_label_of(u2, m.entry_start);
                            if (b2 == UINT32_MAX) { all_guarded = false; break; }
                            const uint32_t b2l = m.arg(m.insns[b2], 0);
                            auto tg = true_guard_of_blk.find(b2l);
                            if (tg == true_guard_of_blk.end() || tg->second != g_cond) {
                                // Check if g_cond is LogicalNot(base_c) and tg->second is also LogicalNot(base_c)!
                                bool equiv = false;
                                if (tg != true_guard_of_blk.end()) {
                                    const Insn* d1 = m.def_of(g_cond);
                                    const Insn* d2 = m.def_of(tg->second);
                                    if (d1 && d2 && d1->op == 168u && d2->op == 168u && m.arg(*d1, 2) == m.arg(*d2, 2))
                                        equiv = true;
                                }
                                if (!equiv) { all_guarded = false; break; }
                            }
                        }
                        if (all_guarded) continue;
                    }
                }
                wl.push_back(m.arg(in, 1));
            }
        }
        return true;
    };

    // 2. Match Loop 2 (c5 shifted ellipses, step 1) and Loop 3 (c6 4-way capsules, step 4)!
    struct TiledLoop {
        bool is_c6 = false;   // true = 4-way capsule (c6), false = 1-way ellipse (c5)
        uint32_t hdr_idx = 0, hdr_end = 0;
        uint32_t body_idx = 0, body_end = 0, body_lbl = 0;
        uint32_t tail_idx = 0, tail_end = 0, tail_lbl = 0;
        uint32_t cont_idx = 0, cont_lbl = 0;
        uint32_t n_items = 0;
        uint32_t ax_u[4]{}, ay_u[4]{}, bx_u[4]{}, by_u[4]{}, r_f[4]{};
        std::vector<uint32_t> hoist_idxs;   // sorted ascending!
        std::unordered_set<uint32_t> hoist_set;
        std::vector<std::pair<uint32_t, uint32_t>> acc_phis;   // (hdr_res, back_val)
        uint32_t dead_liveout = 0;
        // Allocated IDs
        uint32_t lbl_slow = 0, lbl_skip = 0;
        std::vector<uint32_t> phi_acc;
        uint32_t phi_dead = 0;
    };
    std::vector<TiledLoop> loops;

    for (uint32_t lm_idx = m.entry_start + 1u; lm_idx < m.entry_end; lm_idx++) {
        if (m.insns[lm_idx].op != 246u || m.insns[lm_idx].wc < 4u) continue;   // OpLoopMerge
        if (lm_idx + 1u >= m.entry_end || m.insns[lm_idx + 1u].op != 249u) continue;
        const uint32_t merge_lbl = m.arg(m.insns[lm_idx], 0);
        const uint32_t cont_lbl = m.arg(m.insns[lm_idx], 1);
        const uint32_t body_lbl = m.arg(m.insns[lm_idx + 1u], 0);
        if (merge_lbl >= m.bound || cont_lbl >= m.bound || body_lbl >= m.bound) continue;
        if (m.def_idx[merge_lbl] < 0 || m.def_idx[cont_lbl] < 0 || m.def_idx[body_lbl] < 0) continue;

        const uint32_t hdr_idx = m.block_label_of(lm_idx, m.entry_start);
        const uint32_t body_idx = (uint32_t)m.def_idx[body_lbl];
        const uint32_t cont_idx = (uint32_t)m.def_idx[cont_lbl];
        const uint32_t merge_idx = (uint32_t)m.def_idx[merge_lbl];
        if (hdr_idx == UINT32_MAX || !(hdr_idx < body_idx && body_idx < cont_idx && cont_idx < merge_idx)) continue;
        const uint32_t hdr_end = m.block_end(hdr_idx, m.entry_end);
        const uint32_t body_end = m.block_end(body_idx, m.entry_end);
        const uint32_t cont_end = m.block_end(cont_idx, m.entry_end);

        // Verify ZERO memory stores / image writes / atomics inside [body_idx, cont_idx)
        bool has_side_fx = false;
        for (uint32_t k = body_idx; k < cont_idx; k++) {
            const uint16_t op = m.insns[k].op;
            if (op == 62u /*OpStore*/ || op == 99u /*OpImageWrite*/ || (op >= 227u && op <= 241u) /*Atomic*/ ||
                op == 224u /*ControlBarrier*/ || op == 253u /*OpReturn*/) {
                has_side_fx = true;
                break;
            }
        }
        if (has_side_fx) continue;

        // Inspect header OpPhis: find idx_phi (step 1 or 4), wy_phi, wx_phi, and 4 mutable accumulators.
        uint32_t idx_phi = 0, idx_next = 0, step = 0;
        uint32_t wy_phi = 0, wx_phi = 0;
        std::vector<std::pair<uint32_t, uint32_t>> mut_phis;
        bool phis_ok = true;
        for (uint32_t k = hdr_idx + 1u; k < lm_idx; k++) {
            const Insn& phi = m.insns[k];
            if (phi.op != 245u || phi.wc != 7u) { phis_ok = false; break; }
            uint32_t init_v = 0, back_v = 0;
            if (m.arg(phi, 3) == cont_lbl) { back_v = m.arg(phi, 2); init_v = m.arg(phi, 4); }
            else if (m.arg(phi, 5) == cont_lbl) { init_v = m.arg(phi, 2); back_v = m.arg(phi, 4); }
            else { phis_ok = false; break; }

            const uint32_t pres = m.arg(phi, 1);
            if (back_v == pres) {
                if (!wy_phi && is_invariant_of(pres, ax_y.world_u32)) wy_phi = pres;
                if (!wx_phi && is_invariant_of(pres, ax_x.world_u32)) wx_phi = pres;
                continue;
            }
            if (!idx_phi && is_const_u32(m, init_v, 0u)) {
                const Insn* ad = m.def_of(back_v);
                if (ad && ad->op == 128u && ad->wc == 5u) {
                    uint32_t cstep = 0;
                    if (m.arg(*ad, 2) == pres && m.const_u32.count(m.arg(*ad, 3))) cstep = m.const_u32.at(m.arg(*ad, 3));
                    else if (m.arg(*ad, 3) == pres && m.const_u32.count(m.arg(*ad, 2))) cstep = m.const_u32.at(m.arg(*ad, 2));
                    if (cstep == 1u || cstep == 4u) {
                        idx_phi = pres;
                        idx_next = back_v;
                        step = cstep;
                        continue;
                    }
                }
            }
            mut_phis.push_back({pres, back_v});
        }
        if (!phis_ok || !idx_phi || !wy_phi || !wx_phi || mut_phis.size() != 4u) continue;

        // Match base_off = ((idx_phi << 1) + idx_phi) << 4 at top of body_idx
        if (body_idx + 4u >= body_end) continue;
        const Insn& b0 = m.insns[body_idx + 1u];
        const Insn& b1 = m.insns[body_idx + 2u];
        const Insn& b2 = m.insns[body_idx + 3u];
        if (b0.op != 196u || b0.wc != 5u || m.arg(b0, 2) != idx_phi || !is_const_u32(m, m.arg(b0, 3), 1u)) continue;
        if (b1.op != 128u || b1.wc != 5u || !match_binop_unordered(m, b1, m.arg(b0, 1), idx_phi)) continue;
        if (b2.op != 196u || b2.wc != 5u || m.arg(b2, 2) != m.arg(b1, 1) || !is_const_u32(m, m.arg(b2, 3), 4u)) continue;
        const uint32_t base_off = m.arg(b2, 1);

        // Locate continue condition used in cont_idx:
        //   BranchConditional(LogicalAnd(cont_cond, guard_ok), hdr_lbl, merge_lbl)
        //   or BranchConditional(cont_cond, hdr_lbl, merge_lbl)
        uint32_t cont_cond_id = 0;
        {
            const Insn& cterm = m.insns[cont_end - 1u];
            if (cterm.op != 250u || m.arg(cterm, 1) != m.arg(m.insns[hdr_idx], 0) || m.arg(cterm, 2) != merge_lbl)
                continue;
            const uint32_t top_c = m.arg(cterm, 0);
            const Insn* cd = m.def_of(top_c);
            if (cd && cd->op == 167u && cd->wc == 5u) {   // OpLogicalAnd
                const uint32_t c0 = m.arg(*cd, 2), c1 = m.arg(*cd, 3);
                if (c0 < m.bound && m.def_idx[c0] >= (int32_t)body_idx && m.def_idx[c0] < (int32_t)cont_idx)
                    cont_cond_id = c0;
                else if (c1 < m.bound && m.def_idx[c1] >= (int32_t)body_idx && m.def_idx[c1] < (int32_t)cont_idx)
                    cont_cond_id = c1;
            } else if (top_c < m.bound && m.def_idx[top_c] >= (int32_t)body_idx && m.def_idx[top_c] < (int32_t)cont_idx) {
                cont_cond_id = top_c;
            }
        }
        if (!cont_cond_id) continue;

        // Collect backward slice of cont_cond_id inside [body_idx, cont_idx) — must be pure & depend only on idx_next / hdr / UBO!
        std::vector<uint32_t> hoist_list{body_idx + 1u, body_idx + 2u, body_idx + 3u};
        bool cont_hoist_ok = true;
        {
            std::vector<uint32_t> wl{cont_cond_id, idx_next};
            std::unordered_set<uint32_t> seen;
            while (!wl.empty() && cont_hoist_ok) {
                const uint32_t id = wl.back();
                wl.pop_back();
                if (!seen.insert(id).second) continue;
                if (id >= m.bound || m.def_idx[id] < 0) continue;
                const uint32_t di = (uint32_t)m.def_idx[id];
                if (di < body_idx) continue;
                if (di >= cont_idx) { cont_hoist_ok = false; break; }
                const Insn& d = m.insns[di];
                if (!is_pure_op(d.op) || (d.op == 61u && !is_uniform_ptr(m, m.arg(d, 2)))) {
                    cont_hoist_ok = false; break;
                }
                hoist_list.push_back(di);
                if (!walk_ids(m, d, [&](uint32_t, uint32_t opnd, bool is_def) {
                        if (!is_def) wl.push_back(opnd);
                    }))
                    return false;
            }
        }
        if (!cont_hoist_ok) continue;

        // Match geometry + verify EVERY branch condition inside [body_idx, cont_idx)!
        TiledLoop tl{};
        tl.is_c6 = (step == 4u);
        tl.hdr_idx = hdr_idx;
        tl.hdr_end = hdr_end;
        tl.body_idx = body_idx;
        tl.body_end = body_end;
        tl.body_lbl = body_lbl;
        tl.cont_idx = cont_idx;
        tl.cont_lbl = cont_lbl;
        tl.acc_phis = mut_phis;

        std::unordered_set<uint32_t> false_conds;
        std::unordered_set<uint32_t> true_conds;

        if (step == 4u) {
            // Loop 3 (c6, 4-way unrolled capsules): load A_k (16+48k), B_k (24+48k), R_k (44+48k)
            uint32_t u2_var = 0, f_var = 0;
            bool loads_ok = true;
            for (uint32_t k = 0; k < 4u && loads_ok; k++) {
                UboVec2 a{}, b{};
                UboF32 r{};
                if (!find_ubo_vec2(body_idx + 1u, body_end, base_off, 16u + k * 48u, u2_var, a) ||
                    !find_ubo_vec2(body_idx + 1u, body_end, base_off, 24u + k * 48u, a.var, b) ||
                    !find_ubo_f32(body_idx + 1u, cont_idx, base_off, 44u + k * 48u, f_var, r)) {
                    loads_ok = false;
                    break;
                }
                u2_var = a.var;
                f_var = r.var;
                tl.ax_u[k] = a.x_u;
                tl.ay_u[k] = a.y_u;
                tl.bx_u[k] = b.x_u;
                tl.by_u[k] = b.y_u;
                tl.r_f[k] = r.val_f;
                for (uint32_t x : a.idxs) hoist_list.push_back(x);
                for (uint32_t x : b.idxs) hoist_list.push_back(x);
                for (uint32_t x : r.idxs) hoist_list.push_back(x);
            }
            if (!loads_ok) continue;
            tl.n_items = 4u;

            // Helper: verify a branch condition C is a valid capsule hit condition for one of k=0..3!
            auto verify_c6_hit_cond = [&](uint32_t cond_id) -> bool {
                const Insn* cd = m.def_of(cond_id);
                if (!cd || cd->op != 167u || cd->wc != 5u) return false;   // LogicalAnd(rad_cmp, axial_ok)
                for (int sw = 0; sw < 2; sw++) {
                    const uint32_t rad_id = m.arg(*cd, sw == 0 ? 2u : 3u);
                    const uint32_t ax_id = m.arg(*cd, sw == 0 ? 3u : 2u);

                    // Verify rad_id = FOrdLessThan(FMul(Sqrt(perp2), FDiv(1.0, R_k)), thresh <= 1.6001)
                    const Insn* rd = m.def_of(rad_id);
                    if (!rd || rd->op != 184u || rd->wc != 5u) continue;
                    float thresh = 0.0f;
                    if (!is_const_f32_val(m, m.arg(*rd, 3), thresh) || thresh <= 0.0f || thresh > 1.6001f) continue;
                    const Insn* nmul = m.def_of(m.arg(*rd, 2));
                    if (!nmul || nmul->op != 133u || nmul->wc != 5u) continue;

                    uint32_t perp_sq_id = 0, inv_r_id = 0;
                    const Insn* m0 = m.def_of(m.arg(*nmul, 2));
                    const Insn* m1 = m.def_of(m.arg(*nmul, 3));
                    if (is_glsl_ext(m0, 31u /*Sqrt*/, 6u) && m1 && m1->op == 136u) {
                        perp_sq_id = m.arg(*nmul, 2); inv_r_id = m.arg(*nmul, 3);
                    } else if (is_glsl_ext(m1, 31u, 6u) && m0 && m0->op == 136u) {
                        perp_sq_id = m.arg(*nmul, 3); inv_r_id = m.arg(*nmul, 2);
                    } else continue;

                    const Insn* ird = m.def_of(inv_r_id);
                    if (!ird || ird->wc != 5u || !is_const_f32_bits(m, m.arg(*ird, 2), 0x3F800000u)) continue;
                    const uint32_t r_used = m.arg(*ird, 3);
                    int cap_k = -1;
                    for (int k = 0; k < 4; k++) if (tl.r_f[k] == r_used) { cap_k = k; break; }
                    if (cap_k < 0) continue;

                    // Verify axial_ok = LogicalAnd(FOrdGreaterThan(proj, 0.0), LogicalNot(FUnordGreaterThanEqual(proj, Sqrt(len2))))
                    const Insn* axd = m.def_of(ax_id);
                    if (!axd || axd->op != 167u || axd->wc != 5u) continue;
                    uint32_t proj_id = 0, len_id = 0;
                    for (int s2 = 0; s2 < 2; s2++) {
                        const Insn* gt0 = m.def_of(m.arg(*axd, s2 == 0 ? 2u : 3u));
                        const Insn* nlt = m.def_of(m.arg(*axd, s2 == 0 ? 3u : 2u));
                        if (!gt0 || gt0->op != 186u || !is_const_f32_bits(m, m.arg(*gt0, 3), 0u)) continue;
                        if (!nlt || nlt->op != 168u) continue;
                        const Insn* ge = m.def_of(m.arg(*nlt, 2));
                        if (!ge || ge->op != 191u || m.arg(*ge, 2) != m.arg(*gt0, 2)) continue;
                        proj_id = m.arg(*gt0, 2);
                        len_id = m.arg(*ge, 3);
                    }
                    if (!proj_id || !len_id) continue;

                    // Verify len_id = Sqrt(len2) where len2 = Fma(dx, dx, FMul(dy, dy)) for capsule cap_k!
                    const Insn* lend = m.def_of(len_id);
                    if (!is_glsl_ext(lend, 31u, 6u)) continue;
                    const uint32_t len2_id = m.arg(*lend, 4);
                    const Insn* l2d = m.def_of(len2_id);
                    if (!is_glsl_ext(l2d, 50u /*Fma*/, 8u) || m.arg(*l2d, 4) != m.arg(*l2d, 5)) continue;
                    const Insn* dy2 = m.def_of(m.arg(*l2d, 6));
                    if (!dy2 || dy2->op != 133u || m.arg(*dy2, 2) != m.arg(*dy2, 3)) continue;
                    const uint32_t d_a = m.arg(*l2d, 4), d_b = m.arg(*dy2, 2);
                    const bool ab_match =
                        (match_fsub_u32_bits(m, d_a, tl.bx_u[cap_k], tl.ax_u[cap_k]) &&
                         match_fsub_u32_bits(m, d_b, tl.by_u[cap_k], tl.ay_u[cap_k])) ||
                        (match_fsub_u32_bits(m, d_a, tl.by_u[cap_k], tl.ay_u[cap_k]) &&
                         match_fsub_u32_bits(m, d_b, tl.bx_u[cap_k], tl.ax_u[cap_k]));
                    if (!ab_match) continue;

                    // Verify proj_id uses (wx - ax_k) and (wy - ay_k) dotted with (d_x, d_y) * InverseSqrt(len2)
                    const Insn* prjd = m.def_of(proj_id);
                    if (!is_glsl_ext(prjd, 50u, 8u)) continue;
                    const Insn* pt2 = m.def_of(m.arg(*prjd, 6));
                    if (!pt2 || pt2->op != 133u) continue;
                    auto match_dir_dot = [&](uint32_t u_id, uint32_t v_id, uint32_t d_expect, uint32_t w_phi, uint32_t a_u) -> bool {
                        auto chk = [&](uint32_t dir, uint32_t rel) -> bool {
                            const Insn* dd = m.def_of(dir);
                            if (!dd || dd->op != 133u) return false;
                            uint32_t isq_id = 0;
                            if (m.arg(*dd, 2) == d_expect) isq_id = m.arg(*dd, 3);
                            else if (m.arg(*dd, 3) == d_expect) isq_id = m.arg(*dd, 2);
                            else return false;
                            const Insn* isqd = m.def_of(isq_id);
                            if (!is_glsl_ext(isqd, 32u /*InverseSqrt*/, 6u) || m.arg(*isqd, 4) != len2_id) return false;
                            return match_fsub_u32_bits(m, rel, w_phi, a_u);
                        };
                        return chk(u_id, v_id) || chk(v_id, u_id);
                    };
                    const uint32_t dx_id = match_fsub_u32_bits(m, d_a, tl.bx_u[cap_k], tl.ax_u[cap_k]) ? d_a : d_b;
                    const uint32_t dy_id = (dx_id == d_a) ? d_b : d_a;
                    const bool proj_ok =
                        (match_dir_dot(m.arg(*prjd, 4), m.arg(*prjd, 5), dx_id, wx_phi, tl.ax_u[cap_k]) &&
                         match_dir_dot(m.arg(*pt2, 2), m.arg(*pt2, 3), dy_id, wy_phi, tl.ay_u[cap_k])) ||
                        (match_dir_dot(m.arg(*prjd, 4), m.arg(*prjd, 5), dy_id, wy_phi, tl.ay_u[cap_k]) &&
                         match_dir_dot(m.arg(*pt2, 2), m.arg(*pt2, 3), dx_id, wx_phi, tl.ax_u[cap_k]));
                    if (!proj_ok) continue;

                    // Verify perp_sq_id = Sqrt(Fma(px_p, px_p, FMul(py_p, py_p))) where p_p = rel - dir * proj
                    const Insn* psqd = m.def_of(perp_sq_id);
                    const Insn* p2d = m.def_of(m.arg(*psqd, 4));
                    if (!is_glsl_ext(p2d, 50u, 8u) || m.arg(*p2d, 4) != m.arg(*p2d, 5)) continue;
                    const Insn* py2 = m.def_of(m.arg(*p2d, 6));
                    if (!py2 || py2->op != 133u || m.arg(*py2, 2) != m.arg(*py2, 3)) continue;
                    auto match_perp_comp = [&](uint32_t comp_id, uint32_t w_phi, uint32_t a_u) -> bool {
                        const Insn* cd2 = m.def_of(comp_id);
                        if (!is_glsl_ext(cd2, 50u, 8u)) return false;
                        if (!match_fsub_u32_bits(m, m.arg(*cd2, 6), w_phi, a_u)) return false;
                        return m.arg(*cd2, 4) == proj_id || m.arg(*cd2, 5) == proj_id;
                    };
                    const uint32_t pa = m.arg(*p2d, 4), pb = m.arg(*py2, 2);
                    const bool perp_ok =
                        (match_perp_comp(pa, wx_phi, tl.ax_u[cap_k]) && match_perp_comp(pb, wy_phi, tl.ay_u[cap_k])) ||
                        (match_perp_comp(pa, wy_phi, tl.ay_u[cap_k]) && match_perp_comp(pb, wx_phi, tl.ax_u[cap_k]));
                    if (!perp_ok) continue;

                    return true;
                }
                return false;
            };

            bool all_br_ok = true;
            for (uint32_t k = body_idx; k < cont_idx && all_br_ok; k++) {
                if (m.insns[k].op != 250u) continue;
                const uint32_t c = m.arg(m.insns[k], 0);
                if (false_conds.count(c) || true_conds.count(c)) continue;
                if (verify_c6_hit_cond(c)) {
                    false_conds.insert(c);
                } else {
                    const Insn* nd = m.def_of(c);
                    if (nd && nd->op == 168u && nd->wc == 4u && verify_c6_hit_cond(m.arg(*nd, 2))) {
                        true_conds.insert(c);
                    } else {
                        all_br_ok = false;
                    }
                }
            }
            if (!all_br_ok || false_conds.empty()) continue;
        } else {
            // Loop 2 (c5, 1-way shifted ellipse): C0 at base+16, D at base+32, R at base+44
            UboVec2 c0{}, dir_v{};
            UboF32 r{};
            if (!find_ubo_vec2(body_idx + 1u, body_end, base_off, 16u, 0u, c0) ||
                !find_ubo_vec2(body_idx + 1u, body_end, base_off, 32u, c0.var, dir_v) ||
                !find_ubo_f32(body_idx + 1u, body_end, base_off, 44u, 0u, r))
                continue;
            tl.ax_u[0] = c0.x_u;
            tl.ay_u[0] = c0.y_u;
            tl.r_f[0] = r.val_f;
            tl.n_items = 1u;
            for (uint32_t x : c0.idxs) hoist_list.push_back(x);
            for (uint32_t x : r.idxs) hoist_list.push_back(x);

            // Verify branch condition H = LogicalAnd(FOrdLessThan(dist, R2), FOrdGreaterThan(dist, 0.0))
            // where dist = Sqrt(w_x^2 + w_y^2), w = 2*perp + par, perp = rel - par, rel = P - (C0 + (R*0.4)*u), u = D*rsqrt(D.D)
            auto verify_c5_hit_cond = [&](uint32_t cond_id) -> bool {
                const Insn* cd = m.def_of(cond_id);
                if (!cd || cd->op != 167u || cd->wc != 5u) return false;
                uint32_t dist_id = 0, r_cmp_id = 0;
                for (int sw = 0; sw < 2; sw++) {
                    const Insn* lt = m.def_of(m.arg(*cd, sw == 0 ? 2u : 3u));
                    const Insn* gt = m.def_of(m.arg(*cd, sw == 0 ? 3u : 2u));
                    if (!lt || lt->op != 184u || !gt || gt->op != 186u) continue;
                    if (m.arg(*lt, 2) != m.arg(*gt, 2) || !is_const_f32_bits(m, m.arg(*gt, 3), 0u)) continue;
                    dist_id = m.arg(*lt, 2);
                    r_cmp_id = m.arg(*lt, 3);
                }
                if (!dist_id || !r_cmp_id) return false;
                // Verify r_cmp_id loads the exact same (r.var, (base_off + 44) >> 2)!
                if (r_cmp_id != r.val_f) {
                    const Insn* rld = m.def_of(r_cmp_id);
                    if (!rld || rld->op != 61u) return false;
                    const Insn* rac = m.def_of(m.arg(*rld, 2));
                    if (!rac || rac->op != 65u || rac->wc != 6u || m.arg(*rac, 2) != r.var) return false;
                    const Insn* rsh = m.def_of(m.arg(*rac, 4));
                    if (!rsh || rsh->op != 194u || !is_const_u32(m, m.arg(*rsh, 3), 2u)) return false;
                    const Insn* rad = m.def_of(m.arg(*rsh, 2));
                    if (!rad || rad->op != 128u ||
                        !((m.arg(*rad, 2) == base_off && is_const_u32(m, m.arg(*rad, 3), 44u)) ||
                          (m.arg(*rad, 3) == base_off && is_const_u32(m, m.arg(*rad, 2), 44u))))
                        return false;
                }
                // Verify dist = Sqrt(Fma(wx, wx, FMul(wy, wy)))
                const Insn* dsq = m.def_of(dist_id);
                if (!is_glsl_ext(dsq, 31u, 6u)) return false;
                const Insn* w2 = m.def_of(m.arg(*dsq, 4));
                if (!is_glsl_ext(w2, 50u, 8u) || m.arg(*w2, 4) != m.arg(*w2, 5)) return false;
                const Insn* wy2 = m.def_of(m.arg(*w2, 6));
                if (!wy2 || wy2->op != 133u || m.arg(*wy2, 2) != m.arg(*wy2, 3)) return false;
                // Check w_a = Fma(perp, 2.0, par), perp = rel - par, rel = world - center, center = Fma(u, R*0.4, C0)
                auto verify_w_comp = [&](uint32_t w_id, uint32_t w_phi, uint32_t c0_u, uint32_t d_u) -> bool {
                    const Insn* wd = m.def_of(w_id);
                    if (!is_glsl_ext(wd, 50u, 8u)) return false;
                    uint32_t perp_id = 0;
                    if (is_const_f32_bits(m, m.arg(*wd, 5), 0x40000000u)) perp_id = m.arg(*wd, 4);
                    else if (is_const_f32_bits(m, m.arg(*wd, 4), 0x40000000u)) perp_id = m.arg(*wd, 5);
                    else return false;
                    const uint32_t par_id = m.arg(*wd, 6);
                    const Insn* pd = m.def_of(perp_id);
                    if (!pd || pd->op != 129u || pd->wc != 5u) return false;
                    // perp = rel + (-par)
                    uint32_t rel_id = 0;
                    const uint32_t par_u = [&]() -> uint32_t {
                        for (uint32_t u : raw_users[par_id]) {
                            if (m.insns[u].op == 124u && m.insns[u].wc == 4u && m.arg(m.insns[u], 0) == m.u32_ty)
                                return m.arg(m.insns[u], 1);
                        }
                        return 0u;
                    }();
                    if (!par_u) return false;
                    if (unwrap_neg_f32_from_u32(m, m.arg(*pd, 3)) == par_u) rel_id = m.arg(*pd, 2);
                    else if (unwrap_neg_f32_from_u32(m, m.arg(*pd, 2)) == par_u) rel_id = m.arg(*pd, 3);
                    else return false;
                    // rel = world_f + (-center)
                    const Insn* reld = m.def_of(rel_id);
                    if (!reld || reld->op != 129u || reld->wc != 5u) return false;
                    uint32_t ctr_u = 0;
                    if (unwrap_bitcast_u32_to_f32(m, m.arg(*reld, 2)) == w_phi) ctr_u = unwrap_neg_f32_from_u32(m, m.arg(*reld, 3));
                    else if (unwrap_bitcast_u32_to_f32(m, m.arg(*reld, 3)) == w_phi) ctr_u = unwrap_neg_f32_from_u32(m, m.arg(*reld, 2));
                    else return false;
                    const Insn* cbc = m.def_of(ctr_u);
                    if (!cbc || cbc->op != 124u) return false;
                    const Insn* ctr = m.def_of(m.arg(*cbc, 2));
                    if (!is_glsl_ext(ctr, 50u, 8u)) return false;
                    if (unwrap_bitcast_u32_to_f32(m, m.arg(*ctr, 6)) != c0_u) return false;
                    // One of ctr's FMA multiplicands is R * 0.4, the other is u = d * InverseSqrt(d.d)
                    for (int s = 0; s < 2; s++) {
                        const Insn* um = m.def_of(m.arg(*ctr, s == 0 ? 4u : 5u));
                        const Insn* rm = m.def_of(m.arg(*ctr, s == 0 ? 5u : 4u));
                        if (!um || um->op != 133u || !rm || rm->op != 133u) continue;
                        float shift_c = 0.0f;
                        const bool r_ok =
                            (m.arg(*rm, 2) == r.val_f && is_const_f32_val(m, m.arg(*rm, 3), shift_c) && shift_c > 0.0f && shift_c <= 0.41f) ||
                            (m.arg(*rm, 3) == r.val_f && is_const_f32_val(m, m.arg(*rm, 2), shift_c) && shift_c > 0.0f && shift_c <= 0.41f);
                        if (!r_ok) continue;
                        const bool u_ok =
                            (unwrap_bitcast_u32_to_f32(m, m.arg(*um, 3)) == d_u && is_glsl_ext(m.def_of(m.arg(*um, 2)), 32u, 6u)) ||
                            (unwrap_bitcast_u32_to_f32(m, m.arg(*um, 2)) == d_u && is_glsl_ext(m.def_of(m.arg(*um, 3)), 32u, 6u));
                        if (u_ok) return true;
                    }
                    return false;
                };
                const uint32_t wa = m.arg(*w2, 4), wb = m.arg(*wy2, 2);
                return (verify_w_comp(wa, wx_phi, c0.x_u, dir_v.x_u) && verify_w_comp(wb, wy_phi, c0.y_u, dir_v.y_u)) ||
                       (verify_w_comp(wa, wy_phi, c0.y_u, dir_v.y_u) && verify_w_comp(wb, wx_phi, c0.x_u, dir_v.x_u));
            };

            bool all_br_ok = true;
            for (uint32_t k = body_idx; k < cont_idx && all_br_ok; k++) {
                if (m.insns[k].op != 250u) continue;
                const uint32_t c = m.arg(m.insns[k], 0);
                if (false_conds.count(c) || true_conds.count(c)) continue;
                if (verify_c5_hit_cond(c)) {
                    false_conds.insert(c);
                } else {
                    const Insn* nd = m.def_of(c);
                    if (nd && nd->op == 168u && nd->wc == 4u && verify_c5_hit_cond(m.arg(*nd, 2))) {
                        true_conds.insert(c);
                    } else {
                        all_br_ok = false;
                    }
                }
            }
            if (!all_br_ok || false_conds.empty()) continue;
        }

        // Symbolically simulate CFG from body_idx to cont_idx assuming all false_conds==false & true_conds==true!
        std::unordered_map<uint32_t, uint32_t> sym;
        for (const auto& mp : mut_phis) sym[mp.first] = mp.first;
        uint32_t cur_blk = body_idx;
        uint32_t prev_lbl = m.arg(m.insns[hdr_idx], 0);
        uint32_t tail_blk = UINT32_MAX;
        bool sim_ok = false;
        for (uint32_t steps = 0; steps < 512u; steps++) {
            const uint32_t cur_lbl = m.arg(m.insns[cur_blk], 0);
            const uint32_t cur_end = m.block_end(cur_blk, m.entry_end);
            for (uint32_t k = cur_blk + 1u; k < cur_end; k++) {
                const Insn& in = m.insns[k];
                if (in.op == 245u) {
                    for (uint32_t a = 2u; a + 1u < (uint32_t)in.wc - 1u; a += 2u) {
                        if (m.arg(in, a + 1u) == prev_lbl) {
                            const uint32_t v = m.arg(in, a);
                            auto it = sym.find(v);
                            sym[m.arg(in, 1)] = (it != sym.end()) ? it->second : v;
                            break;
                        }
                    }
                }
            }
            const Insn& term = m.insns[cur_end - 1u];
            uint32_t next_lbl = 0;
            if (term.op == 249u) next_lbl = m.arg(term, 0);
            else if (term.op == 250u) {
                const uint32_t c = m.arg(term, 0);
                if (false_conds.count(c)) next_lbl = m.arg(term, 2);
                else if (true_conds.count(c)) next_lbl = m.arg(term, 1);
                else break;
            } else break;

            if (next_lbl == cont_lbl) {
                tail_blk = cur_blk;
                sim_ok = true;
                break;
            }
            if (next_lbl >= m.bound || m.def_idx[next_lbl] < 0) break;
            const uint32_t ni = (uint32_t)m.def_idx[next_lbl];
            if (ni <= body_idx || ni >= cont_idx) break;
            prev_lbl = cur_lbl;
            cur_blk = ni;
        }
        if (!sim_ok || tail_blk == UINT32_MAX) continue;

        // Verify cont_lbl has ONLY ONE predecessor in entry_fn (tail_blk)!
        uint32_t cont_preds = 0;
        for (uint32_t b = m.entry_start + 1u; b < m.entry_end;) {
            if (m.insns[b].op != 248u) { b++; continue; }
            const uint32_t b_end = m.block_end(b, m.entry_end);
            const Insn& term = m.insns[b_end - 1u];
            if (term.op == 249u && m.arg(term, 0) == cont_lbl) cont_preds++;
            else if (term.op == 250u) {
                if (m.arg(term, 1) == cont_lbl) cont_preds++;
                if (m.arg(term, 2) == cont_lbl) cont_preds++;
            }
            b = b_end;
        }
        if (cont_preds != 1u) continue;

        // Verify ALL 4 mutable accumulator back-edges evaluate to their UNCHANGED header Phis on miss!
        bool acc_unchanged = true;
        std::unordered_set<uint32_t> expected_liveouts{idx_next, cont_cond_id};
        for (const auto& mp : mut_phis) {
            auto it = sym.find(mp.second);
            if (it == sym.end() || it->second != mp.first) { acc_unchanged = false; break; }
            expected_liveouts.insert(mp.second);
        }
        if (!acc_unchanged) continue;

        // Check ALL SSA IDs defined in [body_idx, cont_idx) used OUTSIDE [body_idx, cont_idx)!
        // Must be in expected_liveouts OR at most 1 provably dead live-out (e.g. %3836 in Loop 2).
        uint32_t extra_dead = 0;
        bool liveout_ok = true;
        for (uint32_t k = body_idx + 1u; k < cont_idx && liveout_ok; k++) {
            const uint32_t rid = result_id_of(code + m.insns[k].off, m.insns[k].wc);
            if (!rid || expected_liveouts.count(rid)) continue;
            bool used_outside = false;
            for (uint32_t u : raw_users[rid]) {
                if (u < body_idx || u >= cont_idx) { used_outside = true; break; }
            }
            if (!used_outside) continue;
            if (extra_dead == 0u && m.insns[k].op == 124u && m.arg(m.insns[k], 0) == m.u32_ty &&
                is_dead_after_loop(rid, cont_idx)) {
                extra_dead = rid;
            } else {
                liveout_ok = false;
            }
        }
        if (!liveout_ok) continue;

        // Deduplicate & sort hoist_list, and verify every operand of every hoisted insn dominates it!
        std::sort(hoist_list.begin(), hoist_list.end());
        hoist_list.erase(std::unique(hoist_list.begin(), hoist_list.end()), hoist_list.end());
        std::unordered_set<uint32_t> hoist_set(hoist_list.begin(), hoist_list.end());
        bool hoist_dom_ok = true;
        std::unordered_set<uint32_t> avail_defs;
        for (uint32_t hi : hoist_list) {
            if (hi <= body_idx || hi >= cont_idx) { hoist_dom_ok = false; break; }
            if (!walk_ids(m, m.insns[hi], [&](uint32_t, uint32_t opnd, bool is_def) {
                    if (is_def) return;
                    if (opnd < m.bound && m.def_idx[opnd] >= (int32_t)body_idx) {
                        if (!avail_defs.count(opnd)) hoist_dom_ok = false;
                    }
                }))
                hoist_dom_ok = false;
            const uint32_t rid = result_id_of(code + m.insns[hi].off, m.insns[hi].wc);
            if (rid) avail_defs.insert(rid);
        }
        if (!hoist_dom_ok) continue;

        tl.tail_idx = tail_blk;
        tl.tail_end = m.block_end(tail_blk, m.entry_end);
        tl.tail_lbl = m.arg(m.insns[tail_blk], 0);
        tl.hoist_idxs = std::move(hoist_list);
        tl.hoist_set = std::move(hoist_set);
        tl.dead_liveout = extra_dead;
        loops.push_back(std::move(tl));
    }

    if (loops.empty()) return false;

    // 3. Collect redundant Sqrt(x) -> Select(x == 0, 0, x * rsqrt(x)) dominated by InverseSqrt(x).
    std::unordered_map<uint32_t, std::vector<uint32_t>> preds_of_blk;
    for (uint32_t b = m.entry_start + 1u; b < m.entry_end;) {
        if (m.insns[b].op != 248u) { b++; continue; }
        const uint32_t be = m.block_end(b, m.entry_end);
        const Insn& term = m.insns[be - 1u];
        if (term.op == 249u) preds_of_blk[m.arg(term, 0)].push_back(b);
        else if (term.op == 250u) {
            preds_of_blk[m.arg(term, 1)].push_back(b);
            if (m.arg(term, 2) != m.arg(term, 1)) preds_of_blk[m.arg(term, 2)].push_back(b);
        }
        b = be;
    }

    // Immediate selection-merge dominator: A dominates M if A has SelectionMerge M + BranchConditional(_, T, M)
    // and preds[M] == {A, T} and preds[T] == {A}.
    std::unordered_map<uint32_t, uint32_t> imm_sel_dom;
    for (uint32_t b = m.entry_start + 1u; b < m.entry_end;) {
        if (m.insns[b].op != 248u) { b++; continue; }
        const uint32_t be = m.block_end(b, m.entry_end);
        if (be >= b + 3u && m.insns[be - 2u].op == 247u && m.insns[be - 1u].op == 250u) {
            const uint32_t ml = m.arg(m.insns[be - 2u], 0);
            const uint32_t t = m.arg(m.insns[be - 1u], 1);
            const uint32_t f = m.arg(m.insns[be - 1u], 2);
            const uint32_t arm = (f == ml) ? t : (t == ml ? f : 0u);
            if (arm && arm != ml && arm < m.bound && m.def_idx[arm] >= 0 && ml < m.bound && m.def_idx[ml] >= 0) {
                const uint32_t arm_i = (uint32_t)m.def_idx[arm];
                const auto& pm = preds_of_blk[ml];
                const auto& pa = preds_of_blk[arm];
                if (pa.size() == 1u && pa[0] == b && pm.size() == 2u &&
                    ((pm[0] == b && pm[1] == arm_i) || (pm[0] == arm_i && pm[1] == b))) {
                    imm_sel_dom[(uint32_t)m.def_idx[ml]] = b;
                }
            }
        }
        b = be;
    }

    std::unordered_map<uint32_t, std::unordered_map<uint32_t, uint32_t>> rsq_in_blk;
    struct SqrtFoldInfo {
        uint32_t x_id = 0, rsq_id = 0, res_id = 0;
        uint32_t id_eq0 = 0, id_mul = 0;
    };
    std::unordered_map<uint32_t, SqrtFoldInfo> sqrt_folds;
    std::unordered_set<uint32_t> drop_decor_ids;

    for (uint32_t b = m.entry_start + 1u; b < m.entry_end;) {
        if (m.insns[b].op != 248u) { b++; continue; }
        const uint32_t be = m.block_end(b, m.entry_end);
        auto& rmap = rsq_in_blk[b];
        const auto dom_it = imm_sel_dom.find(b);
        for (uint32_t i = b + 1u; i < be; i++) {
            const Insn& in = m.insns[i];
            if (is_glsl_ext(&in, 32u /*InverseSqrt*/, 6u)) {
                rmap.emplace(m.arg(in, 4), m.arg(in, 1));
            } else if (is_glsl_ext(&in, 31u /*Sqrt*/, 6u)) {
                const uint32_t x = m.arg(in, 4);
                uint32_t rsq = 0;
                if (auto it = rmap.find(x); it != rmap.end()) rsq = it->second;
                else if (dom_it != imm_sel_dom.end()) {
                    const auto& dmap = rsq_in_blk[dom_it->second];
                    if (auto it2 = dmap.find(x); it2 != dmap.end()) rsq = it2->second;
                }
                if (rsq) {
                    sqrt_folds[i] = {x, rsq, m.arg(in, 1), 0u, 0u};
                    drop_decor_ids.insert(m.arg(in, 1));
                }
            }
        }
        b = be;
    }

    // 4. Intra-block OpImageQueryLevels / OpImageQuerySizeLod CSE in entry_fn.
    std::unordered_set<uint32_t> cse_skip;
    std::unordered_map<uint32_t, uint32_t> cse_remap;
    const uint32_t cse_count =
        collect_intrablock_image_query_cse(m, m.entry_start, m.entry_end, cse_skip, cse_remap, drop_decor_ids);

    // 5. Allocate fresh SSA IDs.
    uint32_t next_id = m.bound;
    auto alloc_id = [&]() -> uint32_t { return next_id++; };

    const uint32_t id_u32_0 = alloc_id();
    const uint32_t id_u32_7 = alloc_id();
    const uint32_t id_f32_0 = alloc_id();
    const uint32_t id_f32_0_5 = alloc_id();
    const uint32_t id_f32_1_625 = alloc_id();   // 0x3FD00000 (c6 1.6 + ULP safety)
    const uint32_t id_f32_1_425 = alloc_id();   // 0x3FB66666 (c5 1.4 + ULP safety)
    const uint32_t id_f32_eps = alloc_id();     // 0x3C23D70A (0.01f safety margin)

    // Tile AABB IDs (computed once in %76, workgroup-uniform!)
    const uint32_t id_tx_min = alloc_id(), id_tx_max = alloc_id();
    const uint32_t id_ty_min = alloc_id(), id_ty_max = alloc_id();
    const uint32_t id_tile_valid = alloc_id();

    for (auto& kv : sqrt_folds) {
        kv.second.id_eq0 = alloc_id();
        kv.second.id_mul = alloc_id();
    }

    // Per-loop IDs + outside-loop remaps (back_acc -> phi_acc)
    std::unordered_map<uint32_t, uint32_t> outside_remap;
    std::unordered_map<uint32_t, size_t> body_to_loop;
    std::unordered_map<uint32_t, size_t> cont_to_loop;
    for (size_t li = 0; li < loops.size(); li++) {
        TiledLoop& tl = loops[li];
        tl.lbl_slow = alloc_id();
        tl.lbl_skip = alloc_id();
        tl.phi_acc.resize(tl.acc_phis.size());
        for (size_t j = 0; j < tl.acc_phis.size(); j++) {
            tl.phi_acc[j] = alloc_id();
            outside_remap[tl.acc_phis[j].second] = tl.phi_acc[j];
        }
        if (tl.dead_liveout) {
            tl.phi_dead = alloc_id();
            outside_remap[tl.dead_liveout] = tl.phi_dead;
        }
        body_to_loop[tl.body_idx] = li;
        cont_to_loop[tl.cont_idx] = li;
    }

    // Helper: emit workgroup-uniform AABB miss check for one c6 capsule or c5 ellipse, returning miss_id
    auto emit_aabb_miss = [&](std::vector<uint32_t>& buf, bool is_capsule, uint32_t ax_u, uint32_t ay_u,
                              uint32_t bx_u, uint32_t by_u, uint32_t r_f) -> uint32_t {
        const uint32_t id_rpos = alloc_id();
        const uint32_t id_marg = alloc_id();
        const uint32_t id_tx_hi = alloc_id();
        const uint32_t id_tx_lo = alloc_id();
        const uint32_t id_ty_hi = alloc_id();
        const uint32_t id_ty_lo = alloc_id();
        const uint32_t id_ax = alloc_id(), id_ay = alloc_id();

        emit(buf, 186u, {m.bool_ty, id_rpos, r_f, id_f32_0});                                   // R > 0.0
        emit(buf, 12u, {m.f32_ty, id_marg, m.glsl450_id, 50u /*Fma*/, r_f,
                        is_capsule ? id_f32_1_625 : id_f32_1_425, id_f32_eps});                 // R * scale + 0.01
        emit(buf, 129u, {m.f32_ty, id_tx_hi, id_tx_max, id_marg});                              // tx_max + margin
        emit(buf, 131u, {m.f32_ty, id_tx_lo, id_tx_min, id_marg});                              // tx_min - margin
        emit(buf, 129u, {m.f32_ty, id_ty_hi, id_ty_max, id_marg});                              // ty_max + margin
        emit(buf, 131u, {m.f32_ty, id_ty_lo, id_ty_min, id_marg});                              // ty_min - margin
        emit(buf, 124u, {m.f32_ty, id_ax, ax_u});
        emit(buf, 124u, {m.f32_ty, id_ay, ay_u});

        uint32_t m_xlo = alloc_id(), m_xhi = alloc_id(), m_ylo = alloc_id(), m_yhi = alloc_id();
        emit(buf, 184u, {m.bool_ty, m_xlo, id_tx_hi, id_ax});   // tx_max + margin < ax
        emit(buf, 186u, {m.bool_ty, m_xhi, id_tx_lo, id_ax});   // tx_min - margin > ax
        emit(buf, 184u, {m.bool_ty, m_ylo, id_ty_hi, id_ay});   // ty_max + margin < ay
        emit(buf, 186u, {m.bool_ty, m_yhi, id_ty_lo, id_ay});   // ty_min - margin > ay

        if (is_capsule) {
            const uint32_t id_bx = alloc_id(), id_by = alloc_id();
            emit(buf, 124u, {m.f32_ty, id_bx, bx_u});
            emit(buf, 124u, {m.f32_ty, id_by, by_u});
            const uint32_t bx_lo = alloc_id(), bx_hi = alloc_id(), by_lo = alloc_id(), by_hi = alloc_id();
            emit(buf, 184u, {m.bool_ty, bx_lo, id_tx_hi, id_bx});
            emit(buf, 186u, {m.bool_ty, bx_hi, id_tx_lo, id_bx});
            emit(buf, 184u, {m.bool_ty, by_lo, id_ty_hi, id_by});
            emit(buf, 186u, {m.bool_ty, by_hi, id_ty_lo, id_by});
            const uint32_t cx_lo = alloc_id(), cx_hi = alloc_id(), cy_lo = alloc_id(), cy_hi = alloc_id();
            emit(buf, 167u, {m.bool_ty, cx_lo, m_xlo, bx_lo});
            emit(buf, 167u, {m.bool_ty, cx_hi, m_xhi, bx_hi});
            emit(buf, 167u, {m.bool_ty, cy_lo, m_ylo, by_lo});
            emit(buf, 167u, {m.bool_ty, cy_hi, m_yhi, by_hi});
            m_xlo = cx_lo; m_xhi = cx_hi; m_ylo = cy_lo; m_yhi = cy_hi;
        }
        const uint32_t mx = alloc_id(), my = alloc_id(), mxy = alloc_id(), miss = alloc_id();
        emit(buf, 166u, {m.bool_ty, mx, m_xlo, m_xhi});
        emit(buf, 166u, {m.bool_ty, my, m_ylo, m_yhi});
        emit(buf, 166u, {m.bool_ty, mxy, mx, my});
        emit(buf, 167u, {m.bool_ty, miss, id_rpos, mxy});
        return miss;
    };

    // Pre-build emitted code for tile AABB and each loop's fast-reject header so next_id is final BEFORE header emission!
    std::vector<uint32_t> aabb_code;
    {
        auto emit_corner = [&](uint32_t wg_sh3, bool add7, uint32_t off_f32) -> uint32_t {
            uint32_t pix = wg_sh3;
            if (add7) {
                pix = alloc_id();
                emit(aabb_code, 197u, {m.u32_ty, pix, wg_sh3, id_u32_7});   // (wg << 3) | 7
            }
            const uint32_t flt = alloc_id(), p5 = alloc_id(), sh = alloc_id(), w = alloc_id();
            emit(aabb_code, 112u, {m.f32_ty, flt, pix});
            emit(aabb_code, 129u, {m.f32_ty, p5, flt, id_f32_0_5});
            emit(aabb_code, 129u, {m.f32_ty, sh, p5, off_f32});
            emit(aabb_code, 133u, {m.f32_ty, w, sh, ax_x.inv_scale});
            return w;
        };
        const uint32_t x0 = emit_corner(ax_x.wg_sh3, false, ax_x.off_f32);
        const uint32_t x1 = emit_corner(ax_x.wg_sh3, true, ax_x.off_f32);
        const uint32_t y0 = emit_corner(ax_y.wg_sh3, false, ax_y.off_f32);
        const uint32_t y1 = emit_corner(ax_y.wg_sh3, true, ax_y.off_f32);

        const uint32_t xl = alloc_id(), xg = alloc_id(), yl = alloc_id(), yg = alloc_id();
        emit(aabb_code, 184u, {m.bool_ty, xl, x0, x1});
        emit(aabb_code, 169u, {m.f32_ty, id_tx_min, xl, x0, x1});
        emit(aabb_code, 186u, {m.bool_ty, xg, x0, x1});
        emit(aabb_code, 169u, {m.f32_ty, id_tx_max, xg, x0, x1});
        emit(aabb_code, 184u, {m.bool_ty, yl, y0, y1});
        emit(aabb_code, 169u, {m.f32_ty, id_ty_min, yl, y0, y1});
        emit(aabb_code, 186u, {m.bool_ty, yg, y0, y1});
        emit(aabb_code, 169u, {m.f32_ty, id_ty_max, yg, y0, y1});

        // tile_valid = (x0 == x0) && (x1 == x1) && (y0 == y0) && (y1 == y1) (NaN-proof!)
        const uint32_t vx0 = alloc_id(), vx1 = alloc_id(), vy0 = alloc_id(), vy1 = alloc_id();
        const uint32_t vx = alloc_id(), vy = alloc_id();
        emit(aabb_code, 180u, {m.bool_ty, vx0, x0, x0});
        emit(aabb_code, 180u, {m.bool_ty, vx1, x1, x1});
        emit(aabb_code, 180u, {m.bool_ty, vy0, y0, y0});
        emit(aabb_code, 180u, {m.bool_ty, vy1, y1, y1});
        emit(aabb_code, 167u, {m.bool_ty, vx, vx0, vx1});
        emit(aabb_code, 167u, {m.bool_ty, vy, vy0, vy1});
        emit(aabb_code, 167u, {m.bool_ty, id_tile_valid, vx, vy});
    }

    std::vector<std::vector<uint32_t>> loop_reject_code(loops.size());
    for (size_t li = 0; li < loops.size(); li++) {
        const TiledLoop& tl = loops[li];
        auto& buf = loop_reject_code[li];
        uint32_t acc_miss = id_tile_valid;
        for (uint32_t k = 0; k < tl.n_items; k++) {
            const uint32_t mk = emit_aabb_miss(buf, tl.is_c6, tl.ax_u[k], tl.ay_u[k], tl.bx_u[k], tl.by_u[k], tl.r_f[k]);
            const uint32_t comb = alloc_id();
            emit(buf, 167u, {m.bool_ty, comb, acc_miss, mk});
            acc_miss = comb;
        }
        emit(buf, 247u, {tl.lbl_skip, 0u});
        emit(buf, 250u, {acc_miss, tl.lbl_skip, tl.lbl_slow});
        emit(buf, 248u, {tl.lbl_slow});
    }

    // 6. Emit final rewritten Wave64-safe module!
    out.clear();
    out.reserve(m.words + aabb_code.size() + 1024u);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    // Track which loop body we're currently inside (if any)
    auto loop_containing = [&](uint32_t idx) -> int {
        for (size_t li = 0; li < loops.size(); li++) {
            if (idx >= loops[li].body_idx && idx < loops[li].cont_idx) return (int)li;
        }
        return -1;
    };

    // Combined remap for instructions outside all tiled loop bodies
    std::unordered_map<uint32_t, uint32_t> outer_combined = cse_remap;
    for (const auto& kv : outside_remap) outer_combined[kv.first] = kv.second;

    for (uint32_t i = 0; i < (uint32_t)m.insns.size(); i++) {
        const Insn& in = m.insns[i];

        if (i == m.first_fn_idx) {
            emit(out, 43u, {m.u32_ty, id_u32_0, 0u});
            emit(out, 43u, {m.u32_ty, id_u32_7, 7u});
            emit(out, 43u, {m.f32_ty, id_f32_0, 0x00000000u});
            emit(out, 43u, {m.f32_ty, id_f32_0_5, 0x3F000000u});
            emit(out, 43u, {m.f32_ty, id_f32_1_625, 0x3FD00000u});
            emit(out, 43u, {m.f32_ty, id_f32_1_425, 0x3FB66666u});
            emit(out, 43u, {m.f32_ty, id_f32_eps, 0x3C23D70Au});
        }

        if ((in.op == 71u || in.op == 5u) && in.wc >= 2u && drop_decor_ids.count(m.arg(in, 0))) continue;
        if (cse_skip.count(i)) continue;

        // Right before a tiled loop's cont_idx: emit %lbl_skip merge block!
        if (auto cit = cont_to_loop.find(i); cit != cont_to_loop.end()) {
            const TiledLoop& tl = loops[cit->second];
            emit(out, 248u, {tl.lbl_skip});
            for (size_t j = 0; j < tl.acc_phis.size(); j++) {
                emit(out, 245u, {m.u32_ty, tl.phi_acc[j], tl.acc_phis[j].first, tl.body_lbl,
                                 tl.acc_phis[j].second, tl.tail_lbl});
            }
            if (tl.dead_liveout) {
                emit(out, 245u, {m.u32_ty, tl.phi_dead, id_u32_0, tl.body_lbl, tl.dead_liveout, tl.tail_lbl});
            }
            emit(out, 249u, {tl.cont_lbl});
        }

        // At a tiled loop's body_idx: emit OpLabel, hoisted insns, AABB fast-reject, and OpLabel %lbl_slow!
        if (auto bit = body_to_loop.find(i); bit != body_to_loop.end()) {
            const TiledLoop& tl = loops[bit->second];
            emit_remapped(out, m, in, cse_remap);
            for (uint32_t hi : tl.hoist_idxs) emit_remapped(out, m, m.insns[hi], cse_remap);
            for (uint32_t w : loop_reject_code[bit->second]) out.push_back(w);
            continue;
        }

        const int cur_li = loop_containing(i);
        if (cur_li >= 0) {
            const TiledLoop& tl = loops[(size_t)cur_li];
            if (tl.hoist_set.count(i)) continue;

            // Redirect tail block's OpBranch %cont_lbl -> OpBranch %lbl_skip
            if (i == tl.tail_end - 1u && in.op == 249u && m.arg(in, 0) == tl.cont_lbl) {
                emit(out, 249u, {tl.lbl_skip});
                continue;
            }

            // Patch any OpPhi inside (body_idx, cont_idx) referencing incoming block body_lbl -> lbl_slow
            if (in.op == 245u) {
                std::vector<uint32_t> ops(in.wc - 1u);
                for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = m.arg(in, k);
                for (uint32_t k = 2u; k + 1u < (uint32_t)ops.size(); k += 2u) {
                    if (auto it = cse_remap.find(ops[k]); it != cse_remap.end()) ops[k] = it->second;
                    if (ops[k + 1u] == tl.body_lbl) ops[k + 1u] = tl.lbl_slow;
                }
                emit_vec(out, 245u, ops);
                continue;
            }
        }

        // Fold redundant Sqrt(x) -> Select(x == 0, 0, x * rsqrt(x))
        if (auto sfit = sqrt_folds.find(i); sfit != sqrt_folds.end()) {
            const SqrtFoldInfo& sf = sfit->second;
            emit(out, 180u, {m.bool_ty, sf.id_eq0, sf.x_id, id_f32_0});
            emit(out, 133u, {m.f32_ty, sf.id_mul, sf.x_id, sf.rsq_id});
            emit(out, 169u, {m.f32_ty, sf.res_id, sf.id_eq0, id_f32_0, sf.id_mul});
            continue;
        }

        emit_remapped(out, m, in, (cur_li >= 0) ? cse_remap : outer_combined);

        if (i == aabb_after_idx) {
            for (uint32_t w : aabb_code) out.push_back(w);
        }
    }

    if (report) {
        report->wind_matched = true;
        report->wind_loops_tiled = (uint32_t)loops.size();
        report->wind_sqrt_rsqrt_folded = (uint32_t)sqrt_folds.size();
        report->wind_image_queries_cse = cse_count;
    }
    return true;
}

}   // namespace detail

/// Optimizes miscellaneous hot GPU shaders (2A: 16x16 cubemap->SH LDS workgroup reduction,
/// 2B: volumetric fog + sky composite FS, 3A: SMAA Pass 1 wave ballot-sum / FTZ / inline,
/// 3B: 8x8 Fluid PDE ripple guard + ImageQuery CSE, 3C: 8x8 2D Wind tile AABB fast-reject + Sqrt fold).
/// Returns true iff the shader matched and was rewritten.
inline bool optimize(const uint32_t* code, size_t words, std::vector<uint32_t>& out, Report* report = nullptr,
                     const Options& opts = {}) {
    if (report) *report = {};
    detail::ParsedModule m;
    if (!detail::parse_module(code, words, m)) return false;

    if (m.exec_model == 5u) {
        if (detail::try_optimize_sh_lds_reduce(m, opts, out, report)) return true;
        if (detail::try_optimize_smaa_pass1(m, opts, out, report)) return true;
        if (detail::try_optimize_fluid_pde(m, out, report)) return true;
        if (detail::try_optimize_wind_wake(m, out, report)) return true;
        return false;
    }
    if (m.exec_model == 4u) return detail::try_optimize_fog_composite(m, out, report);
    return false;
}

}   // namespace spirv_misc_gpu_opt
