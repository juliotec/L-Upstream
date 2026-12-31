// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_FOG_TEMPORAL) Wave64-coherent temporal checkerboard reprojection for volumetric froxel
// lighting injection (e.g. 27ee9883).
//
// The shader already computes a full world-space previous-frame reprojection at the end and blends 80%
// history + 20% current lighting (60% history on extinction). In LocalSize (8, 8, 8), every Wave64 owns
// one full 8x8 XY slice at constant z. By skipping full lighting for (k-1)/k of waves based on the
// Wave64-uniform parity `(z + wg.x + wg.y + frame_id) % k` (using unused driver bank word c0[3] for
// frame_id), skipped waves jump straight from world-position computation to a fast reproject-only path
// with automatic fallback to full shading on camera cuts (c5[114]==0), frustum-edge exits (`!in_frustum`),
// or empty/disoccluded history (`!cond_nonzero`, after clamping `prev_a8.r >= 0.0f` so depth-occluded
// sentinels behind walls light on frame 1 instead of staying dark). Fresh waves rescale the EMA weights
// to 0.80^k / 0.60^k so temporal convergence matches stock mathematically.
//
// Plain C++ over SPIR-V words, no Vulkan. Runs in extern_guarded_shader_module after spirv_subg_elim
// and spirv_lds_scalar, before spirv_fma_relax. Zero LONGSHOT_SHADER_STAMP change.
#pragma once

#include <bit>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "game_shaders.h"
#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_fog_temporal {

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint64_t kModuleIdsTag = 0x666f67746d703036ull;   // ("fogtmp06")
constexpr uint32_t kDepthSentinelF32Bits = 0xB9000000u;     // -2^-13 (-0.0001220703125f, exact in R16_SFLOAT)
constexpr size_t kMinWords = 2048u;
constexpr size_t kMaxWords = 100000u;
constexpr uint32_t kMaxBound = 1u << 22;

/// Only programs listed under the `fog-temporal` role in the game's shader table may be rewritten by this pass.
inline bool program_eligible(uint64_t prog_key, const lsvk::game_shaders::Table& t = lsvk::game_shaders::table()) {
    return prog_key != 0 && t.find(lsvk::game_shaders::Role::FogTemporal, prog_key) != nullptr;
}

struct Report {
    uint32_t period = 0;   // 0 = lossless sentinel-only, 2 = 1/2 rate, 4 = 1/4 rate
    uint32_t reproj_insns_cloned = 0;
    uint32_t weights_rescaled = 0;
    bool depth_sentinel_emitted = false;
};

namespace detail {

using spirv_pass_common::emit;
using spirv_pass_common::emit_vec;
using spirv_pass_common::Insn;
using spirv_pass_common::result_id_of;
using spirv_pass_common::switch_literal_words;
using spirv_pass_common::walk_ids;

}   // namespace detail

/// `period` must be 0 (sentinel-only lossless mode), 2 (50% update rate), or 4 (25% update rate).
/// If `emit_depth_sentinel` is true, writes `-2^-13` (exact in R16_SFLOAT) to cs_img0_d0 on the
/// depth-occluded early-out (bit0==1) and clamps next-frame `prev_a8.r >= 0.0f` in both normal shading
/// and skipped waves; skipped waves also fall through to full shading whenever `cond_nonzero` is false
/// (empty or disoccluded history) so newly revealed froxels light immediately on frame 1.
inline bool rewrite(const uint32_t* code, size_t words, uint32_t period, std::vector<uint32_t>& out,
                    Report* report = nullptr, bool emit_depth_sentinel = false) {
    using detail::Insn;
    if (period != 0u && period != 2u && period != 4u) return false;
    if (period == 0u && !emit_depth_sentinel) return false;
    if (!code || words < kMinWords || words > kMaxWords || code[0] != kMagic) return false;
    const uint32_t bound = code[3];
    if (bound < 64u || bound >= kMaxBound) return false;

    std::vector<Insn> insns;
    insns.reserve(words / 4u);
    std::vector<int32_t> def_idx(bound, -1);
    for (size_t pos = 5u; pos < words;) {
        const uint32_t wc = code[pos] >> 16;
        const uint16_t op = (uint16_t)(code[pos] & 0xFFFFu);
        if (wc == 0u || pos + wc > words) return false;
        const uint32_t idx = (uint32_t)insns.size();
        insns.push_back({op, (uint16_t)wc, (uint32_t)pos});
        const uint32_t rid = detail::result_id_of(code + pos, wc);
        if (rid != 0u) {
            if (rid >= bound || def_idx[rid] >= 0) return false;
            def_idx[rid] = (int32_t)idx;
        }
        pos += wc;
    }

    auto arg = [&](const Insn& in, uint32_t k) -> uint32_t { return code[in.off + 1u + k]; };
    auto def_of = [&](uint32_t id) -> const Insn* {
        if (id == 0u || id >= bound || def_idx[id] < 0) return nullptr;
        return &insns[(size_t)def_idx[id]];
    };
    auto sampled_type_of_image_ty = [&](uint32_t ty_id) -> uint32_t {
        const Insn* td = def_of(ty_id);
        if (td && td->op == 27u && td->wc == 3u) td = def_of(arg(*td, 1));   // OpTypeSampledImage -> OpTypeImage
        if (!td || td->op != 25u || td->wc < 3u) return 0u;                   // OpTypeImage
        return arg(*td, 1);                                                   // Sampled Type
    };

    // 1. Structural match: GLCompute, LocalSize (8, 8, 8), 3D storage image writes + temporal reprojection tail.
    uint32_t entry_fn = 0, glsl450_id = 0;
    uint32_t wg_x = 0, wg_y = 0, wg_z = 0;
    uint32_t u32_ty = 0, f32_ty = 0, bool_ty = 0, v3u32_ty = 0, v4u32_ty = 0, v4f32_ty = 0, v4bool_ty = 0;
    uint32_t ptr_uni_u32_ty = 0, ptr_uni_f32_ty = 0;
    uint32_t wg_id_var = 0, lid_var = 0;
    uint32_t c0_u32_var = 0, c5_u32_var = 0, c5_f32_var = 0;
    uint32_t first_fn_idx = UINT32_MAX, entry_fn_start = UINT32_MAX, entry_fn_end = UINT32_MAX;
    std::unordered_map<uint32_t, uint32_t> const_u32, const_f32_bits;
    std::unordered_map<uint32_t, uint32_t> builtin_of, bind_of;
    std::vector<uint32_t> uniform_vars;

    uint32_t cur_fn = 0;
    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        const Insn& in = insns[i];
        if (in.op == 11u && in.wc >= 4u) {
            if (std::memcmp(&code[in.off + 2u], "GLSL.std.450", 12) == 0) glsl450_id = arg(in, 0);
        } else if (in.op == 15u && in.wc >= 4u) {
            if (entry_fn != 0 || arg(in, 0) != 5u) return false;
            entry_fn = arg(in, 1);
        } else if (in.op == 16u && in.wc >= 6u && arg(in, 1) == 17u) {
            wg_x = arg(in, 2);
            wg_y = arg(in, 3);
            wg_z = arg(in, 4);
        } else if (in.op == 71u && in.wc >= 4u) {
            if (arg(in, 1) == 11u) builtin_of[arg(in, 0)] = arg(in, 2);
            if (arg(in, 1) == 33u) bind_of[arg(in, 0)] = arg(in, 2);
        } else if (in.op == 20u && in.wc == 2u) {
            bool_ty = arg(in, 0);
        } else if (in.op == 21u && in.wc == 4u && arg(in, 1) == 32u && arg(in, 2) == 0u) {
            u32_ty = arg(in, 0);
        } else if (in.op == 22u && in.wc == 3u && arg(in, 1) == 32u) {
            f32_ty = arg(in, 0);
        } else if (in.op == 23u && in.wc == 4u) {
            if (arg(in, 1) == u32_ty && arg(in, 2) == 3u) v3u32_ty = arg(in, 0);
            if (arg(in, 1) == u32_ty && arg(in, 2) == 4u) v4u32_ty = arg(in, 0);
            if (arg(in, 1) == f32_ty && arg(in, 2) == 4u) v4f32_ty = arg(in, 0);
            if (arg(in, 1) == bool_ty && arg(in, 2) == 4u) v4bool_ty = arg(in, 0);
        } else if (in.op == 32u && in.wc == 4u && arg(in, 1) == 2u) {   // Uniform ptr
            if (arg(in, 2) == u32_ty) ptr_uni_u32_ty = arg(in, 0);
            if (arg(in, 2) == f32_ty) ptr_uni_f32_ty = arg(in, 0);
        } else if (in.op == 43u && in.wc == 4u) {
            if (arg(in, 0) == u32_ty) const_u32[arg(in, 1)] = arg(in, 2);
            else if (arg(in, 0) == f32_ty) const_f32_bits[arg(in, 1)] = arg(in, 2);
        } else if (in.op == 59u && in.wc >= 4u) {
            const uint32_t sc = arg(in, 2), vid = arg(in, 1);
            if (sc == 1u) {
                if (auto it = builtin_of.find(vid); it != builtin_of.end()) {
                    if (it->second == 26u) wg_id_var = vid;
                    if (it->second == 27u) lid_var = vid;
                }
            } else if (sc == 2u) {
                uniform_vars.push_back(vid);
            }
        } else if (in.op == 54u) {
            if (first_fn_idx == UINT32_MAX) first_fn_idx = i;
            cur_fn = arg(in, 1);
            if (cur_fn == entry_fn) entry_fn_start = i;
        } else if (in.op == 56u) {
            if (cur_fn == entry_fn) entry_fn_end = i;
            cur_fn = 0;
        }
    }

    if (wg_x != 8u || wg_y != 8u || wg_z != 8u) return false;
    if (!entry_fn || !glsl450_id || !u32_ty || !f32_ty || !bool_ty || !v3u32_ty || !v4u32_ty || !v4f32_ty || !v4bool_ty)
        return false;
    if (!ptr_uni_u32_ty || !ptr_uni_f32_ty || !wg_id_var || !lid_var) return false;
    if (entry_fn_start == UINT32_MAX || entry_fn_end == UINT32_MAX) return false;

    // Identify u32 view of binding 0 (c0) and u32/f32 views of binding 3 (c5)
    for (uint32_t vid : uniform_vars) {
        auto bit = bind_of.find(vid);
        if (bit == bind_of.end()) continue;
        const Insn* vd = def_of(vid);
        if (!vd) continue;
        const Insn* pt = def_of(arg(*vd, 0));
        if (!pt || pt->op != 32u) continue;
        const Insn* st = def_of(arg(*pt, 2));
        if (!st || st->op != 30u || st->wc < 3u) continue;
        const Insn* arr = def_of(arg(*st, 1));
        if (!arr || arr->op != 28u) continue;
        const uint32_t elem = arg(*arr, 1);
        if (bit->second == 0u && elem == u32_ty) c0_u32_var = vid;
        if (bit->second == 3u && elem == u32_ty) c5_u32_var = vid;
        if (bit->second == 3u && elem == f32_ty) c5_f32_var = vid;
    }
    if (!c0_u32_var || !c5_u32_var || !c5_f32_var) return false;

    // 2. Locate the final block (%1172) ending with 3 OpImageWrite + OpBranch + OpReturn, and the 3-deep
    //    temporal reprojection nest (%1166 -> %1167 -> %1168 -> %1169 -> %1170 -> %1171 -> %1172).
    //    Scan backward from entry_fn_end for the 3 final OpImageWrite instructions.
    uint32_t final_iw[3] = {0, 0, 0};
    int found_iw = 0;
    for (uint32_t i = entry_fn_end; i > entry_fn_start && found_iw < 3; i--) {
        if (insns[i].op == 99u) final_iw[2 - found_iw++] = i;
    }
    if (found_iw != 3) return false;

    // Find the label of the final write block (%1172)
    uint32_t blk1172_idx = final_iw[0];
    while (blk1172_idx > entry_fn_start && insns[blk1172_idx].op != 248u) blk1172_idx--;
    if (insns[blk1172_idx].op != 248u) return false;
    const uint32_t lbl1172 = arg(insns[blk1172_idx], 0);
    // Ensure all 3 final OpImageWrite are in %1172 and grab their 3 storage image vars + z_phi!
    uint32_t img_vars[3] = {0, 0, 0};
    uint32_t img_types[3] = {0, 0, 0};
    uint32_t z_phi_final = 0, zero_v4f32 = 0;
    for (int k = 0; k < 3; k++) {
        if (final_iw[k] < blk1172_idx) return false;
        const uint32_t im_ld_id = arg(insns[final_iw[k]], 0);
        const uint32_t coord_id = arg(insns[final_iw[k]], 1);
        const uint32_t val_id = arg(insns[final_iw[k]], 2);
        const Insn* im_ld = def_of(im_ld_id);
        if (!im_ld || im_ld->op != 61u) return false;
        img_types[k] = arg(*im_ld, 0);
        img_vars[k] = arg(*im_ld, 2);
        if (sampled_type_of_image_ty(img_types[k]) != f32_ty) return false;
        if (k == 0) {
            const Insn* cc = def_of(coord_id);
            if (!cc || cc->op != 80u || cc->wc != 6u) return false;
            z_phi_final = arg(*cc, 4);
            // Grab the vec4(0) constant used in OpSelect(IsNan, zero_v4f32, val)
            const Insn* vs = def_of(val_id);
            if (vs && vs->op == 169u && vs->wc == 6u && arg(*vs, 0) == v4f32_ty) zero_v4f32 = arg(*vs, 3);
        }
    }
    if (!z_phi_final || !zero_v4f32) return false;
    if (const Insn* zv = def_of(zero_v4f32); !zv || arg(*zv, 0) != v4f32_ty) return false;

    // Walk backward from blk1172_idx to find %1171, %1170, %1169, %1168, %1167, %1166!
    auto prev_label_before = [&](uint32_t pos) -> uint32_t {
        if (pos <= entry_fn_start) return UINT32_MAX;
        uint32_t j = pos - 1u;
        while (j > entry_fn_start && insns[j].op != 248u) j--;
        return insns[j].op == 248u ? j : UINT32_MAX;
    };
    const uint32_t blk1171_idx = prev_label_before(blk1172_idx);
    const uint32_t blk1170_idx = prev_label_before(blk1171_idx);
    const uint32_t blk1169_idx = prev_label_before(blk1170_idx);
    const uint32_t blk1168_idx = prev_label_before(blk1169_idx);
    const uint32_t blk1167_idx = prev_label_before(blk1168_idx);
    const uint32_t blk1166_idx = prev_label_before(blk1167_idx);
    if (blk1166_idx == UINT32_MAX) return false;

    const uint32_t lbl1171 = arg(insns[blk1171_idx], 0);
    const uint32_t lbl1170 = arg(insns[blk1170_idx], 0);
    const uint32_t lbl1169 = arg(insns[blk1169_idx], 0);
    const uint32_t lbl1168 = arg(insns[blk1168_idx], 0);
    const uint32_t lbl1167 = arg(insns[blk1167_idx], 0);

    // Verify exact 3-deep selection nesting:
    //   end of %1166: OpSelectionMerge %1172; OpBranchConditional %cond1166 %1167 %1172
    //   end of %1167: OpSelectionMerge %1171; OpBranchConditional %in_frust %1168 %1171
    //   end of %1168: OpSelectionMerge %1170; OpBranchConditional %non_zero %1169 %1170
    auto check_sel_br = [&](uint32_t end_excl, uint32_t want_merge, uint32_t want_t, uint32_t want_f,
                            uint32_t& cond_out) -> bool {
        if (end_excl < 2u) return false;
        const Insn& sm = insns[end_excl - 2u];
        const Insn& br = insns[end_excl - 1u];
        if (sm.op != 247u || br.op != 250u) return false;
        if (arg(sm, 0) != want_merge || arg(br, 1) != want_t || arg(br, 2) != want_f) return false;
        cond_out = arg(br, 0);
        return true;
    };
    uint32_t cond_temporal = 0, cond_frustum = 0, cond_nonzero = 0;
    if (!check_sel_br(blk1167_idx, lbl1172, lbl1167, lbl1172, cond_temporal)) return false;
    if (!check_sel_br(blk1168_idx, lbl1171, lbl1168, lbl1171, cond_frustum)) return false;
    if (!check_sel_br(blk1169_idx, lbl1170, lbl1169, lbl1170, cond_nonzero)) return false;

    // Verify cond_temporal checks c5[114] != 0 (camera-cut guard)
    uint32_t temporal_flag_idx = 0;
    if (const Insn* cd = def_of(cond_temporal); cd && cd->op == 171u && cd->wc == 5u) {   // OpINotEqual
        const uint32_t a = arg(*cd, 2), b = arg(*cd, 3);
        const uint32_t ld_id = (const_u32.count(a) && const_u32[a] == 0u) ? b : a;
        const Insn* ld = def_of(ld_id);
        if (ld && ld->op == 61u) {
            const Insn* ac = def_of(arg(*ld, 2));
            if (ac && ac->op == 65u && ac->wc == 6u && arg(*ac, 2) == c5_u32_var) {
                auto it = const_u32.find(arg(*ac, 4));
                if (it != const_u32.end() && it->second == 114u) temporal_flag_idx = it->second;
            }
        }
    }
    if (temporal_flag_idx != 114u) return false;

    // 3. Extract the 3 worldPos SSA inputs read in %1167 (all are loop-invariant OpPhis!) and trace them back
    //    to their definitions in the pre-lighting anchor block (%745), along with z_phi_final -> z0 (%1317).
    auto trace_invariant_phi = [&](uint32_t id) -> uint32_t {
        uint32_t cur = id;
        for (int hop = 0; hop < 8; hop++) {
            const Insn* d = def_of(cur);
            if (!d || d->op != 245u || d->wc != 7u) break;
            const uint32_t v0 = arg(*d, 2), v1 = arg(*d, 4);
            if (v1 == cur) {
                cur = v0;
            } else if (v0 == cur) {
                cur = v1;
            } else {
                // Take the earlier-defined incoming operand (the loop-bypass edge from %745!)
                const int32_t i0 = (v0 < bound) ? def_idx[v0] : -1;
                const int32_t i1 = (v1 < bound) ? def_idx[v1] : -1;
                if (i0 >= 0 && (i1 < 0 || i0 < i1)) cur = v0;
                else if (i1 >= 0) cur = v1;
                else break;
            }
        }
        return cur;
    };

    // Collect external IDs read by %1167 (excluding constants, globals, types, ext_set, and %1167 locals)
    std::unordered_set<uint32_t> local_1167;
    std::unordered_map<uint32_t, uint32_t> reproj_ext_remap;
    std::vector<uint32_t> world_pos_srcs;
    for (uint32_t i = blk1167_idx + 1u; i < blk1168_idx - 2u; i++) {
        const Insn& in = insns[i];
        const uint32_t rid = detail::result_id_of(code + in.off, in.wc);
        if (rid) local_1167.insert(rid);
        // Only OpBitcast %f32 %ext_u32 reads worldPos coordinates in %1167
        if (in.op == 124u && in.wc == 4u && arg(in, 0) == f32_ty) {
            const uint32_t src = arg(in, 2);
            if (!local_1167.count(src) && !reproj_ext_remap.count(src)) {
                const uint32_t orig = trace_invariant_phi(src);
                if (orig == src || def_idx[orig] < 0) return false;
                reproj_ext_remap[src] = orig;
                world_pos_srcs.push_back(orig);
            }
        }
    }
    if (world_pos_srcs.size() != 3u) return false;

    const uint32_t z0_id = trace_invariant_phi(z_phi_final);
    if (!z0_id || def_idx[z0_id] < 0) return false;

    // Find the anchor block containing the latest definition among world_pos_srcs (this is %745!)
    uint32_t max_wp_def = 0;
    for (uint32_t wp : world_pos_srcs) {
        if ((uint32_t)def_idx[wp] > max_wp_def) max_wp_def = (uint32_t)def_idx[wp];
    }
    uint32_t anchor_lbl_idx = max_wp_def;
    while (anchor_lbl_idx > entry_fn_start && insns[anchor_lbl_idx].op != 248u) anchor_lbl_idx--;
    if (insns[anchor_lbl_idx].op != 248u) return false;
    const uint32_t anchor_lbl = arg(insns[anchor_lbl_idx], 0);
    // Find end of anchor block (must end with OpSelectionMerge + OpBranchConditional)
    uint32_t anchor_end = max_wp_def + 1u;
    while (anchor_end < entry_fn_end && insns[anchor_end].op != 248u) anchor_end++;
    if (anchor_end < 2u || insns[anchor_end - 2u].op != 247u || insns[anchor_end - 1u].op != 250u) return false;
    // Verify z0_id and all world_pos_srcs dominate anchor_end (defined before anchor_end)
    if ((uint32_t)def_idx[z0_id] >= anchor_end) return false;

    // 4. Identify in %1168 and %1169 the exact sampled previous-frame textures & outputs:
    //    In %1168:
    //      - 1st OpImageSampleExplicitLod -> cs_tex0_a8 (extra, .0)
    //      - 2nd OpImageSampleExplicitLod -> cs_tex0_98 (inscatter, .0, .1, .2)
    //      - prev_uvw = OpCompositeConstruct %f32x3 %u %v %w (coord of both samples!)
    //    In %1169:
    //      - 1st OpImageSampleExplicitLod -> cs_tex0_a0 (ext, .0, .1, .2)
    //      - Exposure multiplier c5_0[127] applied to prev98.rgb
    //      - EMA weight constants 0.80 / -0.80 / 0.60 / -0.60
    uint32_t tex_prev2_res = 0, tex_prev0_res = 0, prev_uvw_id = 0;
    uint32_t tex_prev2_ty = 0, tex_prev0_ty = 0;
    uint32_t tex_prev1_var = 0, tex_prev1_ty = 0, tex_prev1_res_ty = 0;
    for (uint32_t i = blk1168_idx + 1u; i < blk1169_idx - 2u; i++) {
        const Insn& in = insns[i];
        if (in.op == 88u) {   // OpImageSampleExplicitLod
            const Insn* smp_src = def_of(arg(in, 2));
            const uint32_t smp_ty = (smp_src && (smp_src->op == 61u || smp_src->op == 86u)) ? arg(*smp_src, 0) : 0u;
            if (!tex_prev2_res) {
                if (arg(in, 0) != v4f32_ty) return false;
                tex_prev2_res = arg(in, 1);
                tex_prev2_ty = smp_ty;
                prev_uvw_id = arg(in, 3);
            } else if (!tex_prev0_res) {
                if (arg(in, 0) != v4f32_ty) return false;
                tex_prev0_res = arg(in, 1);
                tex_prev0_ty = smp_ty;
            }
        }
    }
    if (!tex_prev2_res || !tex_prev0_res || !prev_uvw_id) return false;
    if (sampled_type_of_image_ty(tex_prev2_ty) != f32_ty || sampled_type_of_image_ty(tex_prev0_ty) != f32_ty)
        return false;

    uint32_t exp_mul_cbuf_idx = 0;
    for (uint32_t i = blk1169_idx + 1u; i < blk1170_idx; i++) {
        const Insn& in = insns[i];
        if (!tex_prev1_var && in.op == 88u) {
            const Insn* ld = def_of(arg(in, 2));
            if (ld && ld->op == 61u) {
                tex_prev1_res_ty = arg(in, 0);
                tex_prev1_ty = arg(*ld, 0);
                tex_prev1_var = arg(*ld, 2);
            }
        }
        if (!exp_mul_cbuf_idx && in.op == 65u && in.wc == 6u && arg(in, 2) == c5_f32_var) {
            if (auto it = const_u32.find(arg(in, 4)); it != const_u32.end() && it->second == 127u)
                exp_mul_cbuf_idx = 127u;
        }
    }
    if (!tex_prev1_var || !tex_prev1_ty || tex_prev1_res_ty != v4f32_ty ||
        sampled_type_of_image_ty(tex_prev1_ty) != f32_ty || exp_mul_cbuf_idx != 127u)
        return false;

    // 4b. If emit_depth_sentinel is requested, locate:
    //     (a) the depth-occluded early-out OpImageWrite to img_vars[2] (cs_img0_d0) BEFORE anchor_lbl_idx,
    //         whose value comes from OpCompositeConstruct %v4u32 %z %z %z %z (all zeros);
    //     (b) the OpCompositeExtract %f32 %tex_prev2_res 0 inside %1168 (prev_a8.r), so we clamp it >= 0.0f!
    uint32_t early_d0_cc_idx = UINT32_MAX;
    uint32_t prev2_ext_idx = UINT32_MAX, prev2_ext_id = 0;
    if (emit_depth_sentinel) {
        for (uint32_t i = entry_fn_start + 1u; i < anchor_lbl_idx; i++) {
            if (insns[i].op != 99u) continue;   // OpImageWrite
            const Insn* im_ld = def_of(arg(insns[i], 0));
            if (!im_ld || im_ld->op != 61u || arg(*im_ld, 2) != img_vars[2]) continue;
            // Trace value -> Select(IsNan, zero, Bitcast(CompositeConstruct(u0, u1, u2, u3)))
            uint32_t v = arg(insns[i], 2);
            if (const Insn* vs = def_of(v); vs && vs->op == 169u) v = arg(*vs, 4);
            if (const Insn* vb = def_of(v); vb && vb->op == 124u) v = arg(*vb, 2);
            if (const Insn* vc = def_of(v); vc && vc->op == 80u && vc->wc == 7u && arg(*vc, 0) == v4u32_ty) {
                bool all_zero = true;
                for (uint32_t k = 2u; k < 6u; k++) {
                    auto it = const_u32.find(arg(*vc, k));
                    if (it == const_u32.end() || it->second != 0u) all_zero = false;
                }
                if (all_zero) {
                    early_d0_cc_idx = (uint32_t)def_idx[v];
                    break;
                }
            }
        }
        for (uint32_t i = blk1168_idx + 1u; i < blk1169_idx - 2u; i++) {
            const Insn& in = insns[i];
            if (in.op == 81u && in.wc == 5u && arg(in, 0) == f32_ty && arg(in, 2) == tex_prev2_res && arg(in, 3) == 0u) {
                prev2_ext_idx = i;
                prev2_ext_id = arg(in, 1);
                break;
            }
        }
        if (early_d0_cc_idx == UINT32_MAX || prev2_ext_idx == UINT32_MAX) {
            if (period == 0u) return false;
            emit_depth_sentinel = false;
        }
    }

    // Locate constant IDs for 0.0f, 100000.0f, u32 0, u32 3, u32 114, u32 127 (or create fresh ones!)
    // Also verify all external IDs used inside %1168 are constants/globals/types or defined in %1167 (no post-anchor locals!)
    std::unordered_set<uint32_t> local_1168;
    for (uint32_t i = blk1168_idx + 1u; i < blk1169_idx - 2u; i++) {
        const uint32_t rid = detail::result_id_of(code + insns[i].off, insns[i].wc);
        if (rid) local_1168.insert(rid);
    }
    auto sw_lit = [&](const Insn& in) -> uint32_t {
        return detail::switch_literal_words(insns, def_idx, code, bound, in);
    };
    auto check_clone_deps = [&](uint32_t start, uint32_t end_excl,
                                const std::unordered_set<uint32_t>& allowed_local) -> bool {
        for (uint32_t i = start; i < end_excl; i++) {
            const Insn& in = insns[i];
            bool ok = true;
            if (!detail::walk_ids(code + in.off, in.wc, sw_lit(in), [&](uint32_t, uint32_t opnd, bool is_def) {
                    if (is_def || !ok) return;
                    if (allowed_local.count(opnd) || reproj_ext_remap.count(opnd)) return;
                    if (opnd == 0u || opnd >= bound) { ok = false; return; }
                    const int32_t di = def_idx[opnd];
                    // Must be a global/constant/type (before first_fn_idx) OR defined before anchor_end!
                    if (di >= (int32_t)anchor_end) ok = false;
                }))
                return false;
            if (!ok) return false;
        }
        return true;
    };
    if (!check_clone_deps(blk1167_idx + 1u, blk1168_idx - 2u, local_1167)) return false;
    std::unordered_set<uint32_t> allowed_1168 = local_1167;
    allowed_1168.insert(local_1168.begin(), local_1168.end());
    if (!check_clone_deps(blk1168_idx + 1u, blk1169_idx - 2u, allowed_1168)) return false;

    // 5. Allocate fresh IDs for constants, wave-uniform parity check, cloned %1167 + %1168, and fast write block.
    uint32_t next_id = bound;
    auto alloc_id = [&]() -> uint32_t { return next_id++; };

    const uint32_t id_u32_0 = alloc_id();
    const uint32_t id_u32_3 = alloc_id();
    const uint32_t id_u32_114 = alloc_id();
    const uint32_t id_u32_127 = alloc_id();
    const uint32_t id_u32_mask = alloc_id();   // period - 1 (1 or 3)
    const uint32_t id_u32_sentinel = alloc_id();
    const uint32_t id_f32_0 = alloc_id();
    const uint32_t id_f32_100k = alloc_id();
    const uint32_t id_prev2_raw = alloc_id();
    const uint32_t id_clone_prev2_raw = alloc_id();
    const uint32_t id_p2_r_raw = alloc_id();

    // Rescaled EMA weight constants for fresh waves: 0.80^period and 0.60^period
    const float w80 = period > 0u ? std::pow(0.80f, (float)period) : 0.80f;
    const float w60 = period > 0u ? std::pow(0.60f, (float)period) : 0.60f;
    const uint32_t id_f32_w80_pos = alloc_id();
    const uint32_t id_f32_w80_neg = alloc_id();
    const uint32_t id_f32_w60_pos = alloc_id();
    const uint32_t id_f32_w60_neg = alloc_id();

    // Parity & temporal-flag check IDs
    const uint32_t id_ac_tflag = alloc_id();
    const uint32_t id_ld_tflag = alloc_id();
    const uint32_t id_tflag_on = alloc_id();
    const uint32_t id_ac_frame = alloc_id();
    const uint32_t id_ld_frame = alloc_id();
    const uint32_t id_wg_ld = alloc_id();
    const uint32_t id_wg_x = alloc_id();
    const uint32_t id_wg_y = alloc_id();
    const uint32_t id_sum1 = alloc_id();
    const uint32_t id_sum2 = alloc_id();
    const uint32_t id_sum3 = alloc_id();
    const uint32_t id_masked = alloc_id();
    const uint32_t id_is_skip = alloc_id();
    const uint32_t id_do_reproj = alloc_id();

    // Labels for our clean structured fast-reproj nest
    const uint32_t lbl_reproj_entry = alloc_id();
    const uint32_t lbl_reproj_uvw = alloc_id();
    const uint32_t lbl_reproj_write = alloc_id();
    const uint32_t lbl_reproj_done2 = alloc_id();
    const uint32_t lbl_reproj_done1 = alloc_id();
    const uint32_t lbl_fallthrough = alloc_id();

    // Clone ID map for %1167 and %1168
    std::unordered_map<uint32_t, uint32_t> cmap = reproj_ext_remap;
    for (uint32_t i = blk1167_idx + 1u; i < blk1168_idx - 2u; i++) {
        if (const uint32_t rid = detail::result_id_of(code + insns[i].off, insns[i].wc)) cmap[rid] = alloc_id();
    }
    for (uint32_t i = blk1168_idx + 1u; i < blk1169_idx - 2u; i++) {
        if (const uint32_t rid = detail::result_id_of(code + insns[i].off, insns[i].wc)) cmap[rid] = alloc_id();
    }

    // Fast-write block IDs
    const uint32_t id_t1_ld = alloc_id();
    const uint32_t id_t1_smp = alloc_id();
    const uint32_t id_exp_ac = alloc_id();
    const uint32_t id_exp_ld = alloc_id();
    const uint32_t id_p0_r = alloc_id(), id_p0_g = alloc_id(), id_p0_b = alloc_id();
    const uint32_t id_p0_rm = alloc_id(), id_p0_gm = alloc_id(), id_p0_bm = alloc_id();
    const uint32_t id_p0_rc0 = alloc_id(), id_p0_gc0 = alloc_id(), id_p0_bc0 = alloc_id();
    const uint32_t id_p0_rc1 = alloc_id(), id_p0_gc1 = alloc_id(), id_p0_bc1 = alloc_id();
    const uint32_t id_p1_r = alloc_id(), id_p1_g = alloc_id(), id_p1_b = alloc_id();
    const uint32_t id_p1_rc0 = alloc_id(), id_p1_gc0 = alloc_id(), id_p1_bc0 = alloc_id();
    const uint32_t id_p1_rc1 = alloc_id(), id_p1_gc1 = alloc_id(), id_p1_bc1 = alloc_id();
    const uint32_t id_p2_r = alloc_id();
    const uint32_t id_lid_ld = alloc_id(), id_lid_x = alloc_id(), id_lid_y = alloc_id();
    const uint32_t id_wx_sh = alloc_id(), id_cx = alloc_id(), id_wy_sh = alloc_id(), id_cy = alloc_id();
    const uint32_t id_coord = alloc_id();
    const uint32_t id_v0 = alloc_id(), id_v0_nan = alloc_id(), id_v0_clean = alloc_id(), id_im0 = alloc_id();
    const uint32_t id_v1 = alloc_id(), id_v1_nan = alloc_id(), id_v1_clean = alloc_id(), id_im1 = alloc_id();
    const uint32_t id_v2 = alloc_id(), id_v2_nan = alloc_id(), id_v2_clean = alloc_id(), id_im2 = alloc_id();

    auto emit_cloned = [&](uint32_t idx) {
        const Insn& in = insns[idx];
        std::vector<uint32_t> tmp(in.wc);
        for (uint32_t k = 0; k < (uint32_t)in.wc; k++) tmp[k] = code[in.off + k];
        detail::walk_ids(tmp.data(), in.wc, sw_lit(in), [&](uint32_t pos, uint32_t id, bool) {
            if (auto it = cmap.find(id); it != cmap.end()) tmp[pos] = it->second;
        });
        for (uint32_t w : tmp) out.push_back(w);
    };

    // 6. Emit rewritten SPIR-V module!
    out.clear();
    out.reserve(words + 512u);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    uint32_t weights_rescaled = 0;
    const uint32_t reproj_cloned = period > 0u ? ((blk1168_idx - 2u - (blk1167_idx + 1u)) + (blk1169_idx - 2u - (blk1168_idx + 1u))) : 0u;

    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        const Insn& in = insns[i];
        if (i == first_fn_idx) {
            detail::emit(out, 43u, {u32_ty, id_u32_0, 0u});
            detail::emit(out, 43u, {u32_ty, id_u32_3, 3u});
            detail::emit(out, 43u, {u32_ty, id_u32_114, 114u});
            detail::emit(out, 43u, {u32_ty, id_u32_127, 127u});
            detail::emit(out, 43u, {u32_ty, id_u32_mask, period > 0u ? (period - 1u) : 0u});
            detail::emit(out, 43u, {u32_ty, id_u32_sentinel, kDepthSentinelF32Bits});
            detail::emit(out, 43u, {f32_ty, id_f32_0, 0x00000000u});
            detail::emit(out, 43u, {f32_ty, id_f32_100k, std::bit_cast<uint32_t>(100000.0f)});
            detail::emit(out, 43u, {f32_ty, id_f32_w80_pos, std::bit_cast<uint32_t>(w80)});
            detail::emit(out, 43u, {f32_ty, id_f32_w80_neg, std::bit_cast<uint32_t>(-w80)});
            detail::emit(out, 43u, {f32_ty, id_f32_w60_pos, std::bit_cast<uint32_t>(w60)});
            detail::emit(out, 43u, {f32_ty, id_f32_w60_neg, std::bit_cast<uint32_t>(-w60)});
        }

        // Depth-occluded early-out: write -2^-13 sentinel in R channel of cs_img0_d0 (R16_SFLOAT)
        if (emit_depth_sentinel && i == early_d0_cc_idx) {
            detail::emit(out, 80u, {v4u32_ty, arg(in, 1), id_u32_sentinel, arg(in, 3), arg(in, 4), arg(in, 5)});
            continue;
        }

        // Clamp next-frame prev_a8.r >= 0.0f in %1168 so normal shading never blends a negative sentinel!
        if (emit_depth_sentinel && i == prev2_ext_idx) {
            detail::emit(out, 81u, {f32_ty, id_prev2_raw, tex_prev2_res, 0u});
            detail::emit(out, 12u, {f32_ty, prev2_ext_id, glsl450_id, 80u /*NMax*/, id_prev2_raw, id_f32_0});
            continue;
        }

        // Insert our Wave64-coherent temporal skip nest right before anchor block's OpSelectionMerge!
        if (period > 0u && i == anchor_end - 2u) {
            // Check c5[114] != 0
            detail::emit(out, 65u, {ptr_uni_u32_ty, id_ac_tflag, c5_u32_var, id_u32_0, id_u32_114});
            detail::emit(out, 61u, {u32_ty, id_ld_tflag, id_ac_tflag});
            detail::emit(out, 171u, {bool_ty, id_tflag_on, id_ld_tflag, id_u32_0});
            // Load frame_id from unused driver bank c0[3]
            detail::emit(out, 65u, {ptr_uni_u32_ty, id_ac_frame, c0_u32_var, id_u32_0, id_u32_3});
            detail::emit(out, 61u, {u32_ty, id_ld_frame, id_ac_frame});
            // Compute Wave64-uniform parity: ((z0 + wg.x + wg.y + frame_id) & (period - 1)) != 0
            detail::emit(out, 61u, {v3u32_ty, id_wg_ld, wg_id_var});
            detail::emit(out, 81u, {u32_ty, id_wg_x, id_wg_ld, 0u});
            detail::emit(out, 81u, {u32_ty, id_wg_y, id_wg_ld, 1u});
            detail::emit(out, 128u, {u32_ty, id_sum1, z0_id, id_wg_x});
            detail::emit(out, 128u, {u32_ty, id_sum2, id_sum1, id_wg_y});
            detail::emit(out, 128u, {u32_ty, id_sum3, id_sum2, id_ld_frame});
            detail::emit(out, 199u, {u32_ty, id_masked, id_sum3, id_u32_mask});
            detail::emit(out, 171u, {bool_ty, id_is_skip, id_masked, id_u32_0});
            detail::emit(out, 167u, {bool_ty, id_do_reproj, id_tflag_on, id_is_skip});

            detail::emit(out, 247u, {lbl_fallthrough, 0u});
            detail::emit(out, 250u, {id_do_reproj, lbl_reproj_entry, lbl_fallthrough});

            // lbl_reproj_entry: cloned %1167 (prevViewProj * worldPos -> in_frustum)
            detail::emit(out, 248u, {lbl_reproj_entry});
            for (uint32_t j = blk1167_idx + 1u; j < blk1168_idx - 2u; j++) emit_cloned(j);
            detail::emit(out, 247u, {lbl_reproj_done1, 0u});
            detail::emit(out, 250u, {cmap[cond_frustum], lbl_reproj_uvw, lbl_reproj_done1});

            // lbl_reproj_uvw: cloned %1168 (prev_uvw + sample tex_prev2 & tex_prev0 + cond_nonzero);
            // when emit_depth_sentinel is active, clamp prev2_ext_id >= 0.0f BEFORE cond_nonzero so a
            // previous-frame depth-occluded sentinel (-2^-13) evaluates as empty history and falls through
            // to full lighting on frame 1!
            detail::emit(out, 248u, {lbl_reproj_uvw});
            for (uint32_t j = blk1168_idx + 1u; j < blk1169_idx - 2u; j++) {
                if (emit_depth_sentinel && j == prev2_ext_idx) {
                    detail::emit(out, 81u, {f32_ty, id_clone_prev2_raw, cmap[tex_prev2_res], 0u});
                    detail::emit(out, 12u, {f32_ty, cmap[prev2_ext_id], glsl450_id, 80u /*NMax*/, id_clone_prev2_raw, id_f32_0});
                } else {
                    emit_cloned(j);
                }
            }
            detail::emit(out, 247u, {lbl_reproj_done2, 0u});
            detail::emit(out, 250u, {cmap[cond_nonzero], lbl_reproj_write, lbl_reproj_done2});

            // lbl_reproj_write: sample tex_prev1 (cs_tex0_a0), apply exposure c5_0[127], clamp [0,100000], write 3 images, OpReturn!
            detail::emit(out, 248u, {lbl_reproj_write});
            detail::emit(out, 61u, {tex_prev1_ty, id_t1_ld, tex_prev1_var});
            detail::emit(out, 88u, {v4f32_ty, id_t1_smp, id_t1_ld, cmap[prev_uvw_id], 2u /*Lod*/, id_f32_0});
            detail::emit(out, 65u, {ptr_uni_f32_ty, id_exp_ac, c5_f32_var, id_u32_0, id_u32_127});
            detail::emit(out, 61u, {f32_ty, id_exp_ld, id_exp_ac});

            // prev0 (cs_tex0_98) * exposure, clamped [0, 100000] -> cs_img0_c0
            detail::emit(out, 81u, {f32_ty, id_p0_r, cmap[tex_prev0_res], 0u});
            detail::emit(out, 81u, {f32_ty, id_p0_g, cmap[tex_prev0_res], 1u});
            detail::emit(out, 81u, {f32_ty, id_p0_b, cmap[tex_prev0_res], 2u});
            detail::emit(out, 133u, {f32_ty, id_p0_rm, id_p0_r, id_exp_ld});
            detail::emit(out, 133u, {f32_ty, id_p0_gm, id_p0_g, id_exp_ld});
            detail::emit(out, 133u, {f32_ty, id_p0_bm, id_p0_b, id_exp_ld});
            detail::emit(out, 12u, {f32_ty, id_p0_rc0, glsl450_id, 80u /*NMax*/, id_f32_0, id_p0_rm});
            detail::emit(out, 12u, {f32_ty, id_p0_gc0, glsl450_id, 80u, id_f32_0, id_p0_gm});
            detail::emit(out, 12u, {f32_ty, id_p0_bc0, glsl450_id, 80u, id_f32_0, id_p0_bm});
            detail::emit(out, 12u, {f32_ty, id_p0_rc1, glsl450_id, 79u /*NMin*/, id_p0_rc0, id_f32_100k});
            detail::emit(out, 12u, {f32_ty, id_p0_gc1, glsl450_id, 79u, id_p0_gc0, id_f32_100k});
            detail::emit(out, 12u, {f32_ty, id_p0_bc1, glsl450_id, 79u, id_p0_bc0, id_f32_100k});

            // prev1 (cs_tex0_a0), clamped [0, 100000] -> cs_img0_c8
            detail::emit(out, 81u, {f32_ty, id_p1_r, id_t1_smp, 0u});
            detail::emit(out, 81u, {f32_ty, id_p1_g, id_t1_smp, 1u});
            detail::emit(out, 81u, {f32_ty, id_p1_b, id_t1_smp, 2u});
            detail::emit(out, 12u, {f32_ty, id_p1_rc0, glsl450_id, 80u, id_f32_0, id_p1_r});
            detail::emit(out, 12u, {f32_ty, id_p1_gc0, glsl450_id, 80u, id_f32_0, id_p1_g});
            detail::emit(out, 12u, {f32_ty, id_p1_bc0, glsl450_id, 80u, id_f32_0, id_p1_b});
            detail::emit(out, 12u, {f32_ty, id_p1_rc1, glsl450_id, 79u, id_p1_rc0, id_f32_100k});
            detail::emit(out, 12u, {f32_ty, id_p1_gc1, glsl450_id, 79u, id_p1_gc0, id_f32_100k});
            detail::emit(out, 12u, {f32_ty, id_p1_bc1, glsl450_id, 79u, id_p1_bc0, id_f32_100k});

            // prev2 (cs_tex0_a8).r -> cs_img0_d0 (clamped >= 0.0f when sentinel enabled)
            detail::emit(out, 81u, {f32_ty, id_p2_r_raw, cmap[tex_prev2_res], 0u});
            detail::emit(out, 12u, {f32_ty, id_p2_r, glsl450_id, 80u /*NMax*/, id_p2_r_raw, id_f32_0});

            // Output coord (wg.x*8 + lid.x, wg.y*8 + lid.y, z0)
            detail::emit(out, 61u, {v3u32_ty, id_lid_ld, lid_var});
            detail::emit(out, 81u, {u32_ty, id_lid_x, id_lid_ld, 0u});
            detail::emit(out, 81u, {u32_ty, id_lid_y, id_lid_ld, 1u});
            detail::emit(out, 196u, {u32_ty, id_wx_sh, id_wg_x, id_u32_3});   // wg.x << 3
            detail::emit(out, 128u, {u32_ty, id_cx, id_wx_sh, id_lid_x});
            detail::emit(out, 196u, {u32_ty, id_wy_sh, id_wg_y, id_u32_3});   // wg.y << 3
            detail::emit(out, 128u, {u32_ty, id_cy, id_wy_sh, id_lid_y});
            detail::emit(out, 80u, {v3u32_ty, id_coord, id_cx, id_cy, z0_id});

            // Write cs_img0_c0
            detail::emit(out, 80u, {v4f32_ty, id_v0, id_p0_rc1, id_p0_gc1, id_p0_bc1, id_f32_0});
            detail::emit(out, 156u, {v4bool_ty, id_v0_nan, id_v0});
            detail::emit(out, 169u, {v4f32_ty, id_v0_clean, id_v0_nan, zero_v4f32, id_v0});
            detail::emit(out, 61u, {img_types[0], id_im0, img_vars[0]});
            detail::emit(out, 99u, {id_im0, id_coord, id_v0_clean});

            // Write cs_img0_c8
            detail::emit(out, 80u, {v4f32_ty, id_v1, id_p1_rc1, id_p1_gc1, id_p1_bc1, id_f32_0});
            detail::emit(out, 156u, {v4bool_ty, id_v1_nan, id_v1});
            detail::emit(out, 169u, {v4f32_ty, id_v1_clean, id_v1_nan, zero_v4f32, id_v1});
            detail::emit(out, 61u, {img_types[1], id_im1, img_vars[1]});
            detail::emit(out, 99u, {id_im1, id_coord, id_v1_clean});

            // Write cs_img0_d0
            detail::emit(out, 80u, {v4f32_ty, id_v2, id_p2_r, id_f32_0, id_f32_0, id_f32_0});
            detail::emit(out, 156u, {v4bool_ty, id_v2_nan, id_v2});
            detail::emit(out, 169u, {v4f32_ty, id_v2_clean, id_v2_nan, zero_v4f32, id_v2});
            detail::emit(out, 61u, {img_types[2], id_im2, img_vars[2]});
            detail::emit(out, 99u, {id_im2, id_coord, id_v2_clean});

            detail::emit(out, 253u, {});   // OpReturn!

            // Merge blocks & fallthrough label (lbl_reproj_write returns directly, so empty/disoccluded or
            // out-of-frustum lanes fall through to full lighting on frame 1)
            detail::emit(out, 248u, {lbl_reproj_done2});
            detail::emit(out, 249u, {lbl_reproj_done1});
            detail::emit(out, 248u, {lbl_reproj_done1});
            detail::emit(out, 249u, {lbl_fallthrough});
            detail::emit(out, 248u, {lbl_fallthrough});
        }

        // Update any OpPhi referencing anchor_lbl -> lbl_fallthrough!
        if (period > 0u && in.op == 245u && i >= anchor_end) {
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = arg(in, k);
            for (uint32_t k = 3u; k < (uint32_t)ops.size(); k += 2u) {
                if (ops[k] == anchor_lbl) ops[k] = lbl_fallthrough;
            }
            detail::emit_vec(out, 245u, ops);
            continue;
        }

        // Rescale EMA history weight constants inside %1169 ONLY so fresh waves match stock's temporal decay rate!
        if (period > 0u && i > blk1169_idx && i < blk1170_idx && in.op == 12u && arg(in, 2) == glsl450_id && arg(in, 3) == 50u /*Fma*/) {
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = arg(in, k);
            bool changed = false;
            for (uint32_t k = 4u; k < (uint32_t)ops.size(); k++) {
                auto it = const_f32_bits.find(ops[k]);
                if (it == const_f32_bits.end()) continue;
                if (it->second == 0x3F4CCCCDu) { ops[k] = id_f32_w80_pos; changed = true; }
                else if (it->second == 0xBF4CCCCDu) { ops[k] = id_f32_w80_neg; changed = true; }
                else if (it->second == 0x3F19999Au) { ops[k] = id_f32_w60_pos; changed = true; }
                else if (it->second == 0xBF19999Au) { ops[k] = id_f32_w60_neg; changed = true; }
            }
            if (changed) {
                weights_rescaled++;
                detail::emit_vec(out, 12u, ops);
                continue;
            }
        }

        for (uint32_t k = 0; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);
    }

    if (report) {
        report->period = period;
        report->reproj_insns_cloned = reproj_cloned;
        report->weights_rescaled = weights_rescaled;
        report->depth_sentinel_emitted = emit_depth_sentinel;
    }
    return true;
}

}   // namespace spirv_fog_temporal
