// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_FOG_RAYMARCH) Load-time SPIR-V pass for volumetric froxel raymarch integration (e.g. 1e2fcee3):
//   1. Strips provably redundant Private countdown loop guards (e.g. 8192 when loop bound <= 96).
//   2. Hoists the workgroup-uniform slice-thickness calculation dz(z) = depth(z+0.5) - depth(z-0.5)
//      (2x Log2 + 4x Exp2 per iteration) out of the 96-slice per-thread loop into a 96-float Workgroup
//      array computed once in parallel across the 64 workgroup lanes before any divergent early-return.
//   3. Optionally breaks out of the raymarch loop when a depth-occluded sentinel is read on the 3rd
//      3D texture (enabled only when bridged with the producer pass; off by default in lossless mode).
//
// Plain C++ over SPIR-V words, no Vulkan. Runs in extern_guarded_shader_module (vk_draw.cpp) so
// cached program records and LONGSHOT_SHADER_STAMP stay untouched.
#pragma once

#include <cstdint>
#include <cstring>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_fog_raymarch {

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint64_t kModuleIdsTag = 0x666f67726d303034ull;   // ("fogrm004")
constexpr uint32_t kDefaultSentinelThreshBits = 0xB8F12D2Cu;   // -0.000115f (triggers iff all 8 trilinear taps == -2^-13)
constexpr size_t kMinWords = 64u;
constexpr size_t kMaxWords = 16384u;
constexpr uint32_t kMaxBound = 1u << 20;

struct Report {
    bool guard_stripped = false;
    bool dz_hoisted = false;
    bool sentinel_added = false;
    bool achromatic_exp2 = false;
};

namespace detail {

using spirv_pass_common::emit;
using spirv_pass_common::emit_vec;
using spirv_pass_common::Insn;
using spirv_pass_common::result_id_of;
using spirv_pass_common::switch_literal_words;
using spirv_pass_common::walk_ids;

}   // namespace detail

/// Rewrites a volumetric froxel raymarch compute shader (`LocalSize 8x8x1`, single Z-slice loop
/// computing `dz(z) = exp2(...) - exp2(...)` per slice, bounded by `SMin(..., 96)`) to precompute
/// `dz[0..limZ-1]` once per workgroup in LDS and drop redundant Private countdown loop guards.
/// If `sentinel_thresh_bits` is non-zero (e.g. bitcast of `-0.5f`), also adds a depth-occluded
/// early-out check on the 3rd sampled 3D texture (`s2 < thresh`).
inline bool optimize(const uint32_t* code, size_t words, std::vector<uint32_t>& out,
                     uint32_t sentinel_thresh_bits = 0u, Report* report = nullptr) {
    using detail::Insn;
    if (!code || words < kMinWords || words > kMaxWords || code[0] != kMagic) return false;
    const uint32_t bound = code[3];
    if (bound < 32u || bound >= kMaxBound) return false;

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
    auto sw_lit = [&](const Insn& in) -> uint32_t {
        return detail::switch_literal_words(insns, def_idx, code, bound, in);
    };

    // 1. Structural match: GLCompute, LocalSize (8, 8, 1), 1 EntryPoint, 1 OpLoopMerge, no Workgroup vars,
    //    3 SampledImage(3D) + 3 StorageImage(3D) + 1 Uniform buffer.
    uint32_t entry_fn = 0, entry_idx = UINT32_MAX;
    uint32_t glsl450_id = 0;
    uint32_t wg_x = 0, wg_y = 0, wg_z = 0;
    uint32_t u32_ty = 0, f32_ty = 0, bool_ty = 0, v3u32_ty = 0;
    uint32_t wg_id_var = 0, lid_var = 0;
    uint32_t n_loops = 0, loop_merge_idx = UINT32_MAX;
    uint32_t cbuf_var = 0;
    std::unordered_map<uint32_t, uint32_t> const_u32;
    std::unordered_map<uint32_t, uint32_t> const_f32_bits;
    std::unordered_map<uint32_t, uint32_t> builtin_of;
    std::unordered_map<uint32_t, uint32_t> bind_of;
    uint32_t n_tex3d = 0, n_img3d = 0;

    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        const Insn& in = insns[i];
        if (in.op == 11u && in.wc >= 4u) {   // OpExtInstImport
            if (std::memcmp(&code[in.off + 2u], "GLSL.std.450", 12) == 0) glsl450_id = arg(in, 0);
        } else if (in.op == 15u && in.wc >= 4u) {   // OpEntryPoint
            if (entry_fn != 0 || arg(in, 0) != 5u) return false;   // GLCompute only
            entry_fn = arg(in, 1);
            entry_idx = i;
        } else if (in.op == 16u && in.wc >= 6u && arg(in, 1) == 17u) {   // LocalSize
            wg_x = arg(in, 2);
            wg_y = arg(in, 3);
            wg_z = arg(in, 4);
        } else if (in.op == 71u && in.wc >= 4u) {
            if (arg(in, 1) == 11u) builtin_of[arg(in, 0)] = arg(in, 2);   // BuiltIn
            if (arg(in, 1) == 33u) bind_of[arg(in, 0)] = arg(in, 2);      // Binding
        } else if (in.op == 20u && in.wc == 2u) {
            bool_ty = arg(in, 0);
        } else if (in.op == 21u && in.wc == 4u && arg(in, 1) == 32u && arg(in, 2) == 0u) {
            u32_ty = arg(in, 0);
        } else if (in.op == 22u && in.wc == 3u && arg(in, 1) == 32u) {
            f32_ty = arg(in, 0);
        } else if (in.op == 23u && in.wc == 4u && arg(in, 2) == 3u && arg(in, 1) == u32_ty) {
            v3u32_ty = arg(in, 0);
        } else if (in.op == 43u && in.wc == 4u) {
            if (arg(in, 0) == u32_ty) const_u32[arg(in, 1)] = arg(in, 2);
            else if (arg(in, 0) == f32_ty) const_f32_bits[arg(in, 1)] = arg(in, 2);
        } else if (in.op == 59u && in.wc >= 4u) {
            const uint32_t sc = arg(in, 2);
            const uint32_t vid = arg(in, 1);
            if (sc == 4u) return false;   // already has Workgroup memory
            if (sc == 1u) {
                auto it = builtin_of.find(vid);
                if (it != builtin_of.end()) {
                    if (it->second == 26u) wg_id_var = vid;   // WorkgroupId
                    if (it->second == 27u) lid_var = vid;     // LocalInvocationId
                }
            } else if (sc == 2u) {
                if (cbuf_var) return false;
                cbuf_var = vid;
            } else if (sc == 0u) {   // UniformConstant
                const Insn* pt = def_of(arg(in, 0));
                if (pt && pt->op == 32u) {
                    const Insn* obj = def_of(arg(*pt, 2));
                    if (obj && obj->op == 27u) {   // SampledImage
                        const Insn* im = def_of(arg(*obj, 1));
                        if (im && im->op == 25u && arg(*im, 2) == 2u) n_tex3d++;
                    } else if (obj && obj->op == 25u && arg(*obj, 2) == 2u && arg(*obj, 6) == 2u) {
                        n_img3d++;
                    }
                }
            }
        } else if (in.op == 246u) {   // OpLoopMerge
            n_loops++;
            loop_merge_idx = i;
        }
    }

    if (wg_x != 8u || wg_y != 8u || wg_z != 1u) return false;
    if (!entry_fn || !glsl450_id || !u32_ty || !f32_ty || !bool_ty || !v3u32_ty) return false;
    if (!wg_id_var || !lid_var || !cbuf_var) return false;
    if (n_loops != 1u || n_tex3d != 3u || n_img3d != 3u) return false;

    // 2. Locate loop header, loop body, continue block, and merge block.
    const uint32_t merge_lbl = arg(insns[loop_merge_idx], 0);
    const uint32_t cont_lbl = arg(insns[loop_merge_idx], 1);
    if (loop_merge_idx + 1u >= insns.size() || insns[loop_merge_idx + 1u].op != 249u) return false;
    const uint32_t body_lbl = arg(insns[loop_merge_idx + 1u], 0);
    // Find header label (scan backward to OpLabel)
    uint32_t hdr_idx = loop_merge_idx;
    while (hdr_idx > 0u && insns[hdr_idx].op != 248u) hdr_idx--;
    if (insns[hdr_idx].op != 248u) return false;
    const uint32_t hdr_lbl = arg(insns[hdr_idx], 0);
    if (def_idx[body_lbl] < 0 || def_idx[cont_lbl] < 0 || def_idx[merge_lbl] < 0) return false;
    const uint32_t body_idx = (uint32_t)def_idx[body_lbl];
    const uint32_t cont_idx = (uint32_t)def_idx[cont_lbl];
    // Find end of body block and end of cont block
    uint32_t body_end = body_idx + 1u;
    while (body_end < insns.size() && insns[body_end].op != 248u && insns[body_end].op != 56u) body_end++;
    uint32_t cont_end = cont_idx + 1u;
    while (cont_end < insns.size() && insns[cont_end].op != 248u && insns[cont_end].op != 56u) cont_end++;
    if (body_end <= body_idx + 20u || cont_end <= cont_idx + 1u) return false;

    // 3. Identify the loop induction variable `z` (Phi(0, pre_lbl, z_next, cont_lbl)) and its bound `limZ` (<= 96).
    uint32_t z_phi = 0, z_next = 0, lim_z_phi = 0, lim_z_init = 0, pre_lbl = 0;
    uint32_t real_cond_id = 0;
    for (uint32_t i = hdr_idx + 1u; i < loop_merge_idx; i++) {
        const Insn& phi = insns[i];
        if (phi.op != 245u || phi.wc != 7u) continue;
        // 2 incoming pairs: (v0, b0), (v1, b1)
        uint32_t init_v = 0, back_v = 0, init_b = 0;
        if (arg(phi, 3) == cont_lbl) {
            back_v = arg(phi, 2);
            init_v = arg(phi, 4);
            init_b = arg(phi, 5);
        } else if (arg(phi, 5) == cont_lbl) {
            init_v = arg(phi, 2);
            init_b = arg(phi, 3);
            back_v = arg(phi, 4);
        } else {
            continue;
        }
        pre_lbl = init_b;
        auto it0 = const_u32.find(init_v);
        if (it0 != const_u32.end() && it0->second == 0u) {
            const Insn* bn = def_of(back_v);
            if (bn && bn->op == 128u && bn->wc == 5u &&
                ((arg(*bn, 2) == arg(phi, 1) && const_u32.count(arg(*bn, 3)) && const_u32[arg(*bn, 3)] == 1u) ||
                 (arg(*bn, 3) == arg(phi, 1) && const_u32.count(arg(*bn, 2)) && const_u32[arg(*bn, 2)] == 1u))) {
                z_phi = arg(phi, 1);
                z_next = back_v;
            }
        }
    }
    if (!z_phi || !z_next || !pre_lbl) return false;

    // Find SGreaterThanEqual(z_next, lim_z_phi) + LogicalNot in body
    for (uint32_t i = body_idx + 1u; i < body_end; i++) {
        const Insn& in = insns[i];
        if (in.op == 175u && in.wc == 5u && arg(in, 2) == z_next) {   // OpSGreaterThanEqual
            lim_z_phi = arg(in, 3);
            const uint32_t cmp_id = arg(in, 1);
            for (uint32_t j = i + 1u; j < body_end; j++) {
                if (insns[j].op == 168u && insns[j].wc == 4u && arg(insns[j], 2) == cmp_id) {
                    real_cond_id = arg(insns[j], 1);
                    break;
                }
            }
            break;
        }
    }
    if (!lim_z_phi || !real_cond_id) return false;
    // Resolve lim_z_phi -> preheader value, and prove it is SMin(..., <= 96)
    if (const Insn* lpd = def_of(lim_z_phi); lpd && lpd->op == 245u && lpd->wc == 7u) {
        lim_z_init = (arg(*lpd, 3) == pre_lbl) ? arg(*lpd, 2) : arg(*lpd, 4);
    } else {
        lim_z_init = lim_z_phi;
    }
    uint32_t max_slices = 0;
    if (const Insn* ld = def_of(lim_z_init);
        ld && ld->op == 12u && ld->wc == 7u && arg(*ld, 2) == glsl450_id && arg(*ld, 3) == 39u) {   // SMin
        auto it1 = const_u32.find(arg(*ld, 4));
        auto it2 = const_u32.find(arg(*ld, 5));
        if (it1 != const_u32.end() && it1->second > 0u && it1->second <= 96u) max_slices = it1->second;
        if (it2 != const_u32.end() && it2->second > 0u && it2->second <= 96u) max_slices = it2->second;
    }
    if (max_slices != 96u) return false;

    // 4. Identify the exact dz(z) expression inside the loop body:
    //    z_clamped = SMin(z_phi, maxZ_phi)
    //    zf = ConvertSToF(z_clamped)
    //    ... 2x Log2 + 4x Exp2 -> dz = FAdd(bitcast(Xor(bitcast(d0), 0x80000000)), d1) (or FSub(d1, d0))
    // Find z_clamped and zf, plus maxZ_phi, invDimZ_phi, logNear_phi, logRange_phi, zExp_cbuf_idx.
    uint32_t z_clamped = 0, max_z_phi = 0, zf_id = 0;
    for (uint32_t i = body_idx + 1u; i < body_end; i++) {
        const Insn& in = insns[i];
        if (!z_clamped && in.op == 12u && in.wc == 7u && arg(in, 2) == glsl450_id && arg(in, 3) == 39u) {
            if (arg(in, 4) == z_phi) {
                z_clamped = arg(in, 1);
                max_z_phi = arg(in, 5);
            } else if (arg(in, 5) == z_phi) {
                z_clamped = arg(in, 1);
                max_z_phi = arg(in, 4);
            }
        } else if (z_clamped && !zf_id && in.op == 111u && in.wc == 4u && arg(in, 2) == z_clamped) {
            zf_id = arg(in, 1);
            break;
        }
    }
    if (!z_clamped || !max_z_phi || !zf_id) return false;

    // Find the dz calculation: FAdd(zf, +0.5) and FAdd(zf, -0.5) -> ... -> dz_id
    uint32_t zf_p05 = 0, zf_m05 = 0;
    uint32_t dz_start_idx = UINT32_MAX, dz_end_idx = UINT32_MAX, dz_id = 0;
    for (uint32_t i = body_idx + 1u; i < body_end; i++) {
        const Insn& in = insns[i];
        if (in.op == 129u && in.wc == 5u) {   // OpFAdd
            const uint32_t a = arg(in, 2), b = arg(in, 3);
            uint32_t other = (a == zf_id) ? b : (b == zf_id) ? a : 0u;
            if (other && const_f32_bits.count(other)) {
                const uint32_t bits = const_f32_bits[other];
                if (bits == 0x3F000000u) {   // +0.5f
                    zf_p05 = arg(in, 1);
                    if (dz_start_idx == UINT32_MAX) dz_start_idx = i;
                } else if (bits == 0xBF000000u) {   // -0.5f
                    zf_m05 = arg(in, 1);
                    if (dz_start_idx == UINT32_MAX) dz_start_idx = i;
                }
            }
        }
    }
    if (!zf_p05 || !zf_m05 || dz_start_idx == UINT32_MAX) return false;

    // Collect transitive closure of instructions inside body starting from {zf_p05, zf_m05} up to the FAdd combining the two Exp2 results.
    // All instructions in the dz DAG depend ONLY on zf_id, loop-invariant Phis, constants, and Uniform loads.
    std::unordered_set<uint32_t> dz_set;
    dz_set.insert(zf_p05);
    dz_set.insert(zf_m05);
    std::vector<uint32_t> dz_insns;
    // Also track which loop-header Phis are referenced by the dz DAG so we can resolve their preheader values!
    std::unordered_map<uint32_t, uint32_t> phi_to_pre;
    for (uint32_t i = hdr_idx + 1u; i < loop_merge_idx; i++) {
        const Insn& phi = insns[i];
        if (phi.op != 245u || phi.wc != 7u) continue;
        const uint32_t init_v = (arg(phi, 3) == pre_lbl) ? arg(phi, 2) : arg(phi, 4);
        const uint32_t back_v = (arg(phi, 3) == pre_lbl) ? arg(phi, 4) : arg(phi, 2);
        if (back_v == arg(phi, 1)) phi_to_pre[arg(phi, 1)] = init_v;   // loop-invariant Phi!
    }
    if (!phi_to_pre.count(max_z_phi)) return false;

    // Scan from dz_start_idx forward to find all ops belonging purely to dz(z) until we hit the final FAdd(neg_d0, d1)
    uint32_t exp2_count = 0, log2_count = 0;
    for (uint32_t i = dz_start_idx; i < body_end; i++) {
        const Insn& in = insns[i];
        // Stop if we hit Image ops or Fma using texture sample results (non-uniform)
        if (in.op == 88u || in.op == 99u) break;
        const uint32_t rid = detail::result_id_of(code + in.off, in.wc);
        if (!rid) break;

        // Check if this instruction uses only dz_set / loop-invariant Phis / constants / Uniform ptrs / zf_id
        bool uses_dz = (rid == zf_p05 || rid == zf_m05);
        bool ok_uniform = true;
        const char* f = spirv_operands::of(in.op);
        const bool has_tr = (f && f[0] == 'T' && f[1] == 'R');
        if (!detail::walk_ids(code + in.off, in.wc, sw_lit(in), [&](uint32_t widx, uint32_t opnd, bool is_def) {
                if (is_def || !ok_uniform) return;
                if (has_tr && widx == 1u) return;
                if (in.op == 12u && widx == 3u) return;
                if (dz_set.count(opnd)) {
                    uses_dz = true;
                } else if (opnd == zf_id || phi_to_pre.count(opnd) || const_u32.count(opnd) ||
                           const_f32_bits.count(opnd) || opnd == cbuf_var) {
                    return;
                } else {
                    // Check if opnd is an AccessChain into cbuf_var
                    const Insn* od = def_of(opnd);
                    if (od && od->op == 65u && arg(*od, 2) == cbuf_var) return;
                    ok_uniform = false;
                }
            }))
            return false;
        // Allow AccessChain into cbuf_var and Load from it inside the dz range
        if (in.op == 65u && arg(in, 2) == cbuf_var) {
            dz_set.insert(rid);
            dz_insns.push_back(i);
            continue;
        }
        if (in.op == 61u && dz_set.count(arg(in, 2))) {
            dz_set.insert(rid);
            dz_insns.push_back(i);
            continue;
        }
        if (in.op == 124u && phi_to_pre.count(arg(in, 2))) {   // OpBitcast of loop-invariant Phi
            dz_set.insert(rid);
            dz_insns.push_back(i);
            continue;
        }
        if (!uses_dz || !ok_uniform) break;

        dz_set.insert(rid);
        dz_insns.push_back(i);
        if (in.op == 12u && arg(in, 2) == glsl450_id) {
            if (arg(in, 3) == 29u) exp2_count++;
            if (arg(in, 3) == 30u) log2_count++;
        }
        if (in.op == 129u && exp2_count == 4u && log2_count == 2u) {
            dz_id = rid;
            dz_end_idx = i;
            break;
        }
    }
    if (!dz_id || exp2_count != 4u || log2_count != 2u || dz_insns.empty()) return false;

    // Verify no instruction outside dz_insns uses any intermediate ID in dz_set except dz_id itself.
    std::unordered_set<uint32_t> dz_insn_set(dz_insns.begin(), dz_insns.end());
    for (uint32_t i = body_idx + 1u; i < body_end; i++) {
        if (dz_insn_set.count(i)) continue;
        const Insn& in = insns[i];
        bool bad = false;
        if (!detail::walk_ids(code + in.off, in.wc, sw_lit(in), [&](uint32_t, uint32_t opnd, bool is_def) {
                if (!is_def && opnd != dz_id && dz_set.count(opnd)) bad = true;
            }))
            return false;
        if (bad) return false;
    }

    // 5. Check Private countdown loop guard in continue block:
    //    %g0 = OpLoad %u32 %guard_var
    //    %g1 = OpISub %u32 %g0 %u32_1
    //    OpStore %guard_var %g1
    //    %g2 = OpSGreaterThanEqual %u1 %g1 %u32_0
    //    %g3 = OpLogicalAnd %u1 %real_cond %g2
    //    OpBranchConditional %g3 %hdr_lbl %merge_lbl
    uint32_t guard_var = 0;
    bool strip_guard = false;
    if (cont_end - cont_idx == 7u) {
        const Insn& c1 = insns[cont_idx + 1u];
        const Insn& c2 = insns[cont_idx + 2u];
        const Insn& c3 = insns[cont_idx + 3u];
        const Insn& c4 = insns[cont_idx + 4u];
        const Insn& c5 = insns[cont_idx + 5u];
        const Insn& c6 = insns[cont_idx + 6u];
        if (c1.op == 61u && c2.op == 130u && c3.op == 62u && c4.op == 175u && c5.op == 167u && c6.op == 250u &&
            arg(c1, 2) == arg(c3, 0) && arg(c2, 2) == arg(c1, 1) && arg(c3, 1) == arg(c2, 1) &&
            arg(c4, 2) == arg(c2, 1) &&
            ((arg(c5, 2) == real_cond_id && arg(c5, 3) == arg(c4, 1)) ||
             (arg(c5, 3) == real_cond_id && arg(c5, 2) == arg(c4, 1))) &&
            arg(c6, 0) == arg(c5, 1) && arg(c6, 1) == hdr_lbl && arg(c6, 2) == merge_lbl) {
            const uint32_t gv = arg(c1, 2);
            const Insn* gvd = def_of(gv);
            if (gvd && gvd->op == 59u && arg(*gvd, 2) == 6u) {   // Private
                guard_var = gv;
                strip_guard = true;
            }
        }
    }

    // 6. Find the workgroup-uniform insertion point for the LDS dz[96] precompute loop!
    //    CRITICAL: Must run BEFORE any divergent `x >= limX || y >= limY` OpReturn!
    //    In 1e2fcee3, preheader block `pre_lbl` runs AFTER the divergent `x >= limX || y >= limY` return,
    //    so we MUST NOT put OpControlBarrier inside `pre_lbl`!
    //    Instead, we compute logNear, logRange, invDimZ, maxZ, and s_dz[0..limZ-1] RIGHT AT THE POINT
    //    where `lim_z_init` (`SMin(dimZ+1, 96)`) is defined — wait: is `lim_z_init` BEFORE the first divergent
    //    early-return (`%56: OpReturn`)? Let's verify that NO OpReturn precedes `lim_z_init`!
    if (def_idx[lim_z_init] < 0) return false;
    const uint32_t lim_z_def_idx = (uint32_t)def_idx[lim_z_init];
    // Find entry function start
    uint32_t fn_start = UINT32_MAX;
    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        if (insns[i].op == 54u && arg(insns[i], 1) == entry_fn) {
            fn_start = i;
            break;
        }
    }
    if (fn_start == UINT32_MAX || lim_z_def_idx <= fn_start) return false;
    uint32_t lim_z_blk_idx = lim_z_def_idx;
    while (lim_z_blk_idx > fn_start && insns[lim_z_blk_idx].op != 248u) lim_z_blk_idx--;
    if (insns[lim_z_blk_idx].op != 248u) return false;
    const uint32_t lim_z_blk_lbl = arg(insns[lim_z_blk_idx], 0);
    auto target_in_prefix = [&](uint32_t tgt) -> bool {
        if (tgt >= bound || def_idx[tgt] < 0) return false;
        const uint32_t ti = (uint32_t)def_idx[tgt];
        return ti > fn_start && ti <= lim_z_blk_idx && insns[ti].op == 248u;
    };
    for (uint32_t i = fn_start; i <= lim_z_def_idx; i++) {
        const Insn& in = insns[i];
        if (in.op == 253u || in.op == 254u || in.op == 252u || in.op == 4416u || in.op == 255u || in.op == 246u)
            return false;
        if (i < lim_z_blk_idx) {
            if (in.op == 247u) {
                if (in.wc < 2u || !target_in_prefix(arg(in, 0))) return false;
            } else if (in.op == 249u) {
                if (in.wc < 2u || !target_in_prefix(arg(in, 0))) return false;
            } else if (in.op == 250u) {
                if (in.wc < 4u || !target_in_prefix(arg(in, 1)) || !target_in_prefix(arg(in, 2))) return false;
            } else if (in.op == 251u) {
                const uint32_t lw = sw_lit(in);
                if (lw == 0u || in.wc < 3u) return false;
                if (!target_in_prefix(arg(in, 1))) return false;
                const uint32_t step = lw + 1u;
                if ((in.wc - 3u) % step != 0u) return false;
                for (uint32_t k = 2u; k < (uint32_t)in.wc - 1u; k += step) {
                    if (!target_in_prefix(arg(in, k + lw))) return false;
                }
            }
        }
    }
    // Also check all preheader inputs used by dz_insns:
    //   - max_z_init = phi_to_pre[max_z_phi]  (it's dimZ - 1, where dimZ is defined before lim_z_init!)
    //   - invDimZ_init, logNear_init, logRange_init: defined in pre_lbl from dimZ and cbuf[96], cbuf[97]!
    // Let's verify how invDimZ, logNear, logRange are computed in pre_lbl, OR even cleaner:
    // Collect the exact uniform sub-DAG in pre_lbl feeding phi_to_pre[p] for every Phi p referenced in dz_insns!
    std::unordered_set<uint32_t> pre_needed;
    for (uint32_t idx : dz_insns) {
        const Insn& in = insns[idx];
        if (!detail::walk_ids(code + in.off, in.wc, sw_lit(in), [&](uint32_t, uint32_t opnd, bool is_def) {
                if (is_def) return;
                if (auto it = phi_to_pre.find(opnd); it != phi_to_pre.end()) pre_needed.insert(it->second);
            }))
            return false;
    }
    pre_needed.insert(phi_to_pre[max_z_phi]);

    // Walk backward within pre_lbl from pre_needed to collect all pre_lbl instructions they depend on.
    const uint32_t pre_idx = (uint32_t)def_idx[pre_lbl];
    uint32_t pre_end = pre_idx + 1u;
    while (pre_end < insns.size() && insns[pre_end].op != 248u && insns[pre_end].op != 56u) pre_end++;
    std::unordered_set<uint32_t> pre_clone_ids;
    std::vector<uint32_t> worklist(pre_needed.begin(), pre_needed.end());
    while (!worklist.empty()) {
        const uint32_t id = worklist.back();
        worklist.pop_back();
        if (id == 0u || id >= bound) return false;
        if (def_idx[id] < 0) continue;
        const uint32_t di = (uint32_t)def_idx[id];
        if (di <= pre_idx || di >= pre_end) {
            // Must be defined BEFORE lim_z_def_idx (or be a constant/global)!
            if (di > lim_z_def_idx && di >= fn_start) return false;
            continue;
        }
        if (!pre_clone_ids.insert(id).second) continue;
        const Insn& in = insns[di];
        const char* f = spirv_operands::of(in.op);
        const bool has_tr = (f && f[0] == 'T' && f[1] == 'R');
        if (!detail::walk_ids(code + in.off, in.wc, sw_lit(in), [&](uint32_t widx, uint32_t opnd, bool is_def) {
                if (is_def) return;
                if (has_tr && widx == 1u) return;
                if (in.op == 12u && widx == 3u) return;
                if (opnd != cbuf_var) worklist.push_back(opnd);
            }))
            return false;
    }
    std::vector<uint32_t> pre_clone_insns;
    for (uint32_t i = pre_idx + 1u; i < pre_end; i++) {
        const uint32_t rid = detail::result_id_of(code + insns[i].off, insns[i].wc);
        if (rid && pre_clone_ids.count(rid)) pre_clone_insns.push_back(i);
    }

    // 6b. Locate the 3 OpImageWrite instructions, their input loop-header Phis, the 3 samples (for t2-first
    //     depth-occluded early-out), and the 3 post-dz Exp2(-tau) triples (for bit-exact achromatic fast path).
    uint32_t s0_start_idx = UINT32_MAX, s2_start_idx = UINT32_MAX, s2_end_idx = UINT32_MAX;
    uint32_t s2_id = 0;
    uint32_t img_write_idxs[3] = {UINT32_MAX, UINT32_MAX, UINT32_MAX};
    uint32_t n_iw = 0;
    {
        uint32_t sample_n = 0;
        for (uint32_t i = body_idx + 1u; i < body_end; i++) {
            const Insn& in = insns[i];
            if (in.op == 88u) {   // OpImageSampleExplicitLod
                sample_n++;
                if (sample_n == 1u && i >= body_idx + 5u && insns[i - 4u].op == 124u && insns[i - 3u].op == 124u &&
                    insns[i - 2u].op == 80u && insns[i - 1u].op == 61u) {
                    s0_start_idx = i - 4u;
                } else if (sample_n == 3u && i >= body_idx + 5u && i + 1u < body_end &&
                           insns[i - 4u].op == 124u && insns[i - 3u].op == 124u && insns[i - 2u].op == 80u &&
                           insns[i - 1u].op == 61u && insns[i + 1u].op == 81u &&
                           arg(insns[i + 1u], 2) == arg(in, 1) && arg(insns[i + 1u], 3) == 0u) {
                    s2_start_idx = i - 4u;
                    s2_end_idx = i + 1u;
                    s2_id = arg(insns[i + 1u], 1);
                }
            } else if (in.op == 99u && n_iw < 3u) {
                img_write_idxs[n_iw++] = i;
            }
        }
    }

    // Build map: loop back-edge value -> loop-header Phi ID (for boundary write on sentinel break!)
    std::unordered_map<uint32_t, uint32_t> back_to_phi;
    for (uint32_t i = hdr_idx + 1u; i < loop_merge_idx; i++) {
        const Insn& phi = insns[i];
        if (phi.op != 245u || phi.wc != 7u) continue;
        const uint32_t bv = (arg(phi, 3) == cont_lbl) ? arg(phi, 2) : arg(phi, 4);
        back_to_phi[bv] = arg(phi, 1);
    }

    // Extract storage image info & loop-header Phis for the 3 OpImageWrites
    bool do_sentinel = false;
    uint32_t iw_img_vars[3] = {}, iw_img_tys[3] = {};
    uint32_t iw_phi_comps[3][4] = {};
    uint32_t iw_coord_comps[3] = {};
    uint32_t v4u32_ty = 0, v4f32_ty = 0, v4bool_ty = 0, zero_v4f32 = 0, zero_u32_id = 0;
    uint32_t merge_lbl_idx = (uint32_t)def_idx[merge_lbl];
    bool merge_has_phi = (merge_lbl_idx + 1u < insns.size() && insns[merge_lbl_idx + 1u].op == 245u);
    auto sampled_type_of_image_ty = [&](uint32_t ty_id) -> uint32_t {
        const Insn* td = def_of(ty_id);
        if (td && td->op == 27u && td->wc == 3u) td = def_of(arg(*td, 1));
        if (!td || td->op != 25u || td->wc < 3u) return 0u;
        return arg(*td, 1);
    };
    if (sentinel_thresh_bits != 0u && s0_start_idx != UINT32_MAX && s2_start_idx != UINT32_MAX &&
        s2_start_idx > s0_start_idx && n_iw == 3u && !merge_has_phi) {
        bool ok = arg(insns[s2_end_idx], 0) == f32_ty;
        if (ok) {
            const Insn& s2_smp = insns[s2_end_idx - 1u];
            const Insn* s2_src = def_of(arg(s2_smp, 2));
            if (!s2_src || (s2_src->op != 61u && s2_src->op != 86u) ||
                sampled_type_of_image_ty(arg(*s2_src, 0)) != f32_ty)
                ok = false;
        }
        for (int k = 0; ok && k < 3; k++) {
            const Insn& iw = insns[img_write_idxs[k]];
            const Insn* im_ld = def_of(arg(iw, 0));
            const Insn* cc_coord = def_of(arg(iw, 1));
            const Insn* sel = def_of(arg(iw, 2));
            if (!im_ld || im_ld->op != 61u || !cc_coord || cc_coord->op != 80u || cc_coord->wc != 6u ||
                !sel || sel->op != 169u || sel->wc != 6u) {
                ok = false;
                break;
            }
            iw_img_tys[k] = arg(*im_ld, 0);
            iw_img_vars[k] = arg(*im_ld, 2);
            if (sampled_type_of_image_ty(iw_img_tys[k]) != f32_ty) { ok = false; break; }
            if (k == 0) {
                iw_coord_comps[0] = arg(*cc_coord, 2);
                iw_coord_comps[1] = arg(*cc_coord, 3);
                iw_coord_comps[2] = arg(*cc_coord, 4);
                if (iw_coord_comps[2] != z_phi) { ok = false; break; }
                v4f32_ty = arg(*sel, 0);
                zero_v4f32 = arg(*sel, 3);
                const Insn* isn = def_of(arg(*sel, 2));
                if (!isn || isn->op != 156u) { ok = false; break; }
                v4bool_ty = arg(*isn, 0);
            } else if (arg(*sel, 0) != v4f32_ty || arg(*cc_coord, 2) != iw_coord_comps[0] ||
                       arg(*cc_coord, 3) != iw_coord_comps[1] || arg(*cc_coord, 4) != z_phi) {
                ok = false;
                break;
            }
            const Insn* bc = def_of(arg(*sel, 4));
            if (!bc || bc->op != 124u) { ok = false; break; }
            const Insn* cc_val = def_of(arg(*bc, 2));
            if (!cc_val || cc_val->op != 80u || cc_val->wc != 7u) { ok = false; break; }
            v4u32_ty = arg(*cc_val, 0);
            for (int c = 0; c < 4; c++) {
                const uint32_t cid = arg(*cc_val, 2u + (uint32_t)c);
                if (auto it = back_to_phi.find(cid); it != back_to_phi.end()) {
                    iw_phi_comps[k][c] = it->second;
                } else if (const_u32.count(cid) && const_u32[cid] == 0u) {
                    iw_phi_comps[k][c] = cid;
                    zero_u32_id = cid;
                } else {
                    ok = false;
                }
            }
        }
        if (ok && v4u32_ty && v4f32_ty && v4bool_ty && zero_v4f32 && zero_u32_id) do_sentinel = true;
    }

    // Locate the 3 post-dz Exp2(-tau) triples inside loop body for bit-exact achromatic fast path:
    //   each triple is: Xor(tau_u, sign_mask) -> Bitcast -> Exp2
    struct ExpTriple {
        uint32_t xor_idx = 0, bc_idx = 0, exp_idx = 0;
        uint32_t tau_u = 0, sign_mask = 0, exp_id = 0;
    };
    ExpTriple exps[3];
    uint32_t n_exp = 0;
    for (uint32_t i = dz_end_idx + 1u; i < body_end && n_exp < 3u; i++) {
        const Insn& in = insns[i];
        if (in.op == 12u && in.wc == 6u && arg(in, 2) == glsl450_id && arg(in, 3) == 29u /*Exp2*/ &&
            i >= dz_end_idx + 3u && insns[i - 1u].op == 124u && insns[i - 2u].op == 198u /*OpBitwiseXor*/ &&
            arg(insns[i - 1u], 1) == arg(in, 4) && arg(insns[i - 2u], 1) == arg(insns[i - 1u], 2)) {
            exps[n_exp++] = {i - 2u, i - 1u, i, arg(insns[i - 2u], 2), arg(insns[i - 2u], 3), arg(in, 1)};
        }
    }
    bool do_achrom = false;
    if (n_exp == 3u && exps[0].sign_mask == exps[1].sign_mask && exps[1].sign_mask == exps[2].sign_mask) {
        // Verify exps[0].exp_id is NOT used before exps[2].exp_idx (so moving exps[0] into the branch at exps[2] is dominance-safe!)
        bool early_use = false;
        for (uint32_t i = exps[0].exp_idx + 1u; i <= exps[2].exp_idx; i++) {
            const Insn& in = insns[i];
            if (!detail::walk_ids(code + in.off, in.wc, sw_lit(in), [&](uint32_t, uint32_t opnd, bool is_def) {
                    if (!is_def && opnd == exps[0].exp_id) early_use = true;
                })) {
                return false;
            }
        }
        if (!early_use) do_achrom = true;
    }

    // When do_sentinel or do_achrom splits body_lbl, require body_lbl to terminate with OpBranch cont_lbl so
    // cont_lbl's OpPhis can cleanly remap incoming label body_lbl -> final_body_lbl.
    if (do_sentinel || do_achrom) {
        const Insn& body_term = insns[body_end - 1u];
        const bool body_br_cont = (body_term.op == 249u && body_term.wc == 2u && arg(body_term, 0) == cont_lbl);
        if (!body_br_cont) {
            do_sentinel = false;
            do_achrom = false;
        } else if (do_sentinel && do_achrom && !(s0_start_idx < exps[0].xor_idx)) {
            do_achrom = false;
        }
    }

    // 7. Allocate fresh SSA IDs for our Workgroup float[96] array + parallel precompute loop + LDS load.
    uint32_t next_id = bound;
    auto alloc_id = [&]() -> uint32_t { return next_id++; };

    const uint32_t id_c96 = alloc_id();
    const uint32_t id_c64 = alloc_id();
    const uint32_t id_c8 = alloc_id();
    const uint32_t id_c2 = alloc_id();     // Scope::Workgroup (2)
    const uint32_t id_c264 = alloc_id();   // MemorySemantics: AcquireRelease(8) | WorkgroupMemory(256) = 264
    const uint32_t id_c0_u32 = alloc_id();
    const uint32_t id_arr96_ty = alloc_id();
    const uint32_t id_ptr_wg_arr = alloc_id();
    const uint32_t id_ptr_wg_f32 = alloc_id();
    const uint32_t id_wg_dz = alloc_id();

    // Precompute loop labels & IDs
    const uint32_t id_lid_v = alloc_id();
    const uint32_t id_lid_x = alloc_id();
    const uint32_t id_lid_y = alloc_id();
    const uint32_t id_lid_y8 = alloc_id();
    const uint32_t id_tid = alloc_id();
    const uint32_t id_lbl_pre_hdr = alloc_id();
    const uint32_t id_lbl_pre_body = alloc_id();
    const uint32_t id_lbl_pre_cont = alloc_id();
    const uint32_t id_lbl_pre_merge = alloc_id();
    const uint32_t id_k_phi = alloc_id();
    const uint32_t id_k_next = alloc_id();
    const uint32_t id_k_cmp = alloc_id();
    const uint32_t id_k_clamped = alloc_id();
    const uint32_t id_kf = alloc_id();
    const uint32_t id_pre_ac = alloc_id();
    const uint32_t id_dz_ac = alloc_id();

    // Sentinel early-out IDs (tight fill loop writes frozen integral across all remaining slices z_phi..lim_z_phi-1)
    const uint32_t id_c1_u32 = alloc_id();
    const uint32_t id_f32_0 = alloc_id();
    const uint32_t id_f32_thresh = alloc_id();
    const uint32_t id_is_occ = alloc_id();
    const uint32_t id_lbl_occ = alloc_id();
    const uint32_t id_lbl_occ_hdr = alloc_id();
    const uint32_t id_lbl_occ_body = alloc_id();
    const uint32_t id_lbl_occ_cont = alloc_id();
    const uint32_t id_lbl_occ_done = alloc_id();
    const uint32_t id_lbl_open = alloc_id();
    const uint32_t id_s2_clean = alloc_id();
    const uint32_t id_occ_z = alloc_id();
    const uint32_t id_occ_z_next = alloc_id();
    const uint32_t id_occ_cmp = alloc_id();
    const uint32_t id_occ_coord = alloc_id();
    uint32_t id_occ_cc[3], id_occ_ld[3], id_occ_bc[3], id_occ_nan[3], id_occ_sel[3];
    for (int k = 0; k < 3; k++) {
        id_occ_cc[k] = alloc_id();
        id_occ_ld[k] = alloc_id();
        id_occ_bc[k] = alloc_id();
        id_occ_nan[k] = alloc_id();
        id_occ_sel[k] = alloc_id();
    }

    // Achromatic Exp2 fast-path IDs
    const uint32_t id_eq_01 = alloc_id();
    const uint32_t id_eq_12 = alloc_id();
    const uint32_t id_achrom = alloc_id();
    const uint32_t id_lbl_chrom = alloc_id();
    const uint32_t id_lbl_exp_merge = alloc_id();
    const uint32_t id_c0_xor = alloc_id(), id_c0_bc = alloc_id(), id_c0_exp = alloc_id();
    const uint32_t id_c2_xor = alloc_id(), id_c2_bc = alloc_id(), id_c2_exp = alloc_id();

    // Find the terminator of lim_z_blk_idx so we know which downstream OpPhis reference lim_z_blk_lbl!
    uint32_t lim_z_blk_end = lim_z_def_idx + 1u;
    while (lim_z_blk_end < insns.size() && insns[lim_z_blk_end].op != 248u && insns[lim_z_blk_end].op != 56u)
        lim_z_blk_end++;

    // Build clone ID map for pre_clone_insns and dz_insns (executed inside id_lbl_pre_body!)
    std::unordered_map<uint32_t, uint32_t> pre_map;
    for (uint32_t idx : pre_clone_insns) {
        const uint32_t rid = detail::result_id_of(code + insns[idx].off, insns[idx].wc);
        pre_map[rid] = alloc_id();
    }
    std::unordered_map<uint32_t, uint32_t> dz_map;
    dz_map[zf_id] = id_kf;
    for (const auto& [phi_id, init_id] : phi_to_pre) {
        dz_map[phi_id] = pre_map.count(init_id) ? pre_map[init_id] : init_id;
    }
    for (uint32_t idx : dz_insns) {
        const uint32_t rid = detail::result_id_of(code + insns[idx].off, insns[idx].wc);
        dz_map[rid] = alloc_id();
    }

    // 8. Rewrite module into `out`!
    // Find insertion point for new types/constants/globals (right before the first OpFunction).
    uint32_t first_fn_idx = UINT32_MAX;
    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        if (insns[i].op == 54u) {
            first_fn_idx = i;
            break;
        }
    }
    if (first_fn_idx == UINT32_MAX) return false;

    // Also identify any OpStore into guard_var and OpVariable of guard_var to drop if strip_guard.
    std::unordered_set<uint32_t> skip_insns;
    if (strip_guard) {
        for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
            const Insn& in = insns[i];
            if (in.op == 59u && arg(in, 1) == guard_var) skip_insns.insert(i);
            else if (in.op == 62u && arg(in, 0) == guard_var) skip_insns.insert(i);
            else if ((in.op == 5u || in.op == 71u) && arg(in, 0) == guard_var) skip_insns.insert(i);
        }
        // Cont block instructions c1..c5 are dropped; c6 becomes OpBranchConditional %real_cond_id %hdr_lbl %merge_lbl
        for (uint32_t i = cont_idx + 1u; i <= cont_idx + 5u; i++) skip_insns.insert(i);
    }
    // Drop NoContraction decorations on removed dz_insns (they're dead in body)
    std::unordered_set<uint32_t> dead_body_ids;
    for (uint32_t idx : dz_insns) {
        const uint32_t rid = detail::result_id_of(code + insns[idx].off, insns[idx].wc);
        if (rid != dz_id) dead_body_ids.insert(rid);
        skip_insns.insert(idx);
    }
    if (do_sentinel) {
        // Original s2 sample block is hoisted before s0_start_idx; skip it at its old location
        for (uint32_t idx = s2_start_idx; idx <= s2_end_idx; idx++) skip_insns.insert(idx);
    }
    if (do_achrom) {
        // exps[0] and exps[2] triples are moved into the conditional chromatic branch at exps[2].exp_idx
        skip_insns.insert(exps[0].xor_idx);
        skip_insns.insert(exps[0].bc_idx);
        skip_insns.insert(exps[0].exp_idx);
        skip_insns.insert(exps[2].xor_idx);
        skip_insns.insert(exps[2].bc_idx);
        skip_insns.insert(exps[2].exp_idx);
        dead_body_ids.insert(arg(insns[exps[0].xor_idx], 1));
        dead_body_ids.insert(arg(insns[exps[0].bc_idx], 1));
        dead_body_ids.insert(arg(insns[exps[2].xor_idx], 1));
        dead_body_ids.insert(arg(insns[exps[2].bc_idx], 1));
    }

    // Pre-verify walk_ids on every instruction we will clone or remap before mutating `out`.
    for (uint32_t idx : pre_clone_insns) {
        if (!detail::walk_ids(code + insns[idx].off, insns[idx].wc, sw_lit(insns[idx]),
                              [](uint32_t, uint32_t, bool) {}))
            return false;
    }
    for (uint32_t idx : dz_insns) {
        if (!detail::walk_ids(code + insns[idx].off, insns[idx].wc, sw_lit(insns[idx]),
                              [](uint32_t, uint32_t, bool) {}))
            return false;
    }
    if (do_sentinel) {
        for (uint32_t i = s0_start_idx + 1u; i < body_end; i++) {
            if (skip_insns.count(i)) continue;
            if (!detail::walk_ids(code + insns[i].off, insns[i].wc, sw_lit(insns[i]),
                                  [](uint32_t, uint32_t, bool) {}))
                return false;
        }
    }

    auto emit_cloned_insn = [&](uint32_t idx, const std::unordered_map<uint32_t, uint32_t>& idmap) {
        const Insn& in = insns[idx];
        std::vector<uint32_t> tmp(in.wc);
        for (uint32_t k = 0; k < (uint32_t)in.wc; k++) tmp[k] = code[in.off + k];
        detail::walk_ids(tmp.data(), in.wc, sw_lit(in), [&](uint32_t pos, uint32_t id, bool) {
            if (auto it = idmap.find(id); it != idmap.end()) tmp[pos] = it->second;
        });
        for (uint32_t w : tmp) out.push_back(w);
    };

    out.clear();
    out.reserve(words + 256u);
    out.push_back(code[0]);
    out.push_back(code[1]);
    out.push_back(code[2]);
    out.push_back(next_id);
    out.push_back(code[4]);

    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        const Insn& in = insns[i];
        if (i == first_fn_idx) {
            // Emit new constants, Workgroup float[96] type & variable
            detail::emit(out, 43u, {u32_ty, id_c96, 96u});
            detail::emit(out, 43u, {u32_ty, id_c64, 64u});
            detail::emit(out, 43u, {u32_ty, id_c8, 8u});
            detail::emit(out, 43u, {u32_ty, id_c2, 2u});
            detail::emit(out, 43u, {u32_ty, id_c264, 264u});
            detail::emit(out, 43u, {u32_ty, id_c0_u32, 0u});
            if (do_sentinel) {
                detail::emit(out, 43u, {u32_ty, id_c1_u32, 1u});
                detail::emit(out, 43u, {f32_ty, id_f32_0, 0x00000000u});
                detail::emit(out, 43u, {f32_ty, id_f32_thresh, sentinel_thresh_bits});
            }
            detail::emit(out, 28u, {id_arr96_ty, f32_ty, id_c96});             // OpTypeArray f32 96
            detail::emit(out, 32u, {id_ptr_wg_arr, 4u, id_arr96_ty});          // OpTypePointer Workgroup
            detail::emit(out, 32u, {id_ptr_wg_f32, 4u, f32_ty});               // OpTypePointer Workgroup f32
            detail::emit(out, 59u, {id_ptr_wg_arr, id_wg_dz, 4u});             // OpVariable Workgroup
        }

        if (i == entry_idx) {
            // Update OpEntryPoint interface: drop guard_var (if stripped) and append id_wg_dz (SPIR-V 1.4+)
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = arg(in, k);
            // Skip past execution model (0), entry fn (1), and null-terminated name string (2..)
            uint32_t iface_start = 2u;
            while (iface_start < ops.size()) {
                const uint32_t w = ops[iface_start++];
                if ((w & 0xFFu) == 0 || ((w >> 8) & 0xFFu) == 0 || ((w >> 16) & 0xFFu) == 0 || ((w >> 24) & 0xFFu) == 0)
                    break;
            }
            std::vector<uint32_t> new_ops(ops.begin(), ops.begin() + iface_start);
            for (uint32_t k = iface_start; k < (uint32_t)ops.size(); k++) {
                if (strip_guard && ops[k] == guard_var) continue;
                new_ops.push_back(ops[k]);
            }
            if (code[1] >= 0x00010400u) new_ops.push_back(id_wg_dz);
            detail::emit_vec(out, 15u, new_ops);
            continue;
        }

        // Drop decorations on dead dz intermediates
        if (in.op == 71u && (dead_body_ids.count(arg(in, 0)) || arg(in, 0) == dz_id)) continue;

        // Hoist s2 (R16_SFLOAT) sample BEFORE s0/s1 and emit depth-occluded break sentinel!
        if (do_sentinel && i == s0_start_idx) {
            for (uint32_t si = s2_start_idx; si <= s2_end_idx; si++) {
                for (uint32_t k = 0; k < (uint32_t)insns[si].wc; k++) out.push_back(code[insns[si].off + k]);
            }
            detail::emit(out, 184u /*OpFOrdLessThan*/, {bool_ty, id_is_occ, s2_id, id_f32_thresh});
            detail::emit(out, 247u /*OpSelectionMerge*/, {id_lbl_open, 0u});
            detail::emit(out, 250u /*OpBranchConditional*/, {id_is_occ, id_lbl_occ, id_lbl_open});

            // id_lbl_occ: prepare frozen running-Phi outputs once, fill all remaining slices [z_phi, lim_z_phi)
            // so deeper slices never retain stale prior-frame data on reused storage images, then break!
            detail::emit(out, 248u, {id_lbl_occ});
            for (int k = 0; k < 3; k++) {
                detail::emit(out, 80u, {v4u32_ty, id_occ_cc[k], iw_phi_comps[k][0], iw_phi_comps[k][1], iw_phi_comps[k][2], iw_phi_comps[k][3]});
                detail::emit(out, 61u, {iw_img_tys[k], id_occ_ld[k], iw_img_vars[k]});
                detail::emit(out, 124u, {v4f32_ty, id_occ_bc[k], id_occ_cc[k]});
                detail::emit(out, 156u, {v4bool_ty, id_occ_nan[k], id_occ_bc[k]});
                detail::emit(out, 169u, {v4f32_ty, id_occ_sel[k], id_occ_nan[k], zero_v4f32, id_occ_bc[k]});
            }
            detail::emit(out, 249u, {id_lbl_occ_hdr});

            detail::emit(out, 248u, {id_lbl_occ_hdr});
            detail::emit(out, 245u, {u32_ty, id_occ_z, z_phi, id_lbl_occ, id_occ_z_next, id_lbl_occ_cont});
            detail::emit(out, 177u /*OpSLessThan*/, {bool_ty, id_occ_cmp, id_occ_z, lim_z_phi});
            detail::emit(out, 246u /*OpLoopMerge*/, {id_lbl_occ_done, id_lbl_occ_cont, 0u});
            detail::emit(out, 250u, {id_occ_cmp, id_lbl_occ_body, id_lbl_occ_done});

            detail::emit(out, 248u, {id_lbl_occ_body});
            detail::emit(out, 80u, {v3u32_ty, id_occ_coord, iw_coord_comps[0], iw_coord_comps[1], id_occ_z});
            for (int k = 0; k < 3; k++) {
                detail::emit(out, 99u, {id_occ_ld[k], id_occ_coord, id_occ_sel[k]});
            }
            detail::emit(out, 249u, {id_lbl_occ_cont});

            detail::emit(out, 248u, {id_lbl_occ_cont});
            detail::emit(out, 128u /*OpIAdd*/, {u32_ty, id_occ_z_next, id_occ_z, id_c1_u32});
            detail::emit(out, 249u, {id_lbl_occ_hdr});

            detail::emit(out, 248u, {id_lbl_occ_done});
            detail::emit(out, 249u, {merge_lbl});   // break out of outer raymarch loop!

            // id_lbl_open: clamp s2 >= 0.0f for boundary taps, then proceed with s0/s1/dz!
            detail::emit(out, 248u, {id_lbl_open});
            detail::emit(out, 12u, {f32_ty, id_s2_clean, glsl450_id, 80u /*NMax*/, s2_id, id_f32_0});
        }

        if (skip_insns.count(i)) {
            if (i == dz_end_idx) {
                // Replace the entire dz(z) DAG in loop body with 1 LDS load: dz_id = s_dz[z_phi]
                detail::emit(out, 65u, {id_ptr_wg_f32, id_dz_ac, id_wg_dz, z_phi});
                detail::emit(out, 61u, {f32_ty, dz_id, id_dz_ac});
            } else if (do_achrom && i == exps[2].exp_idx) {
                // Bit-exact achromatic Exp2 fast path: if tau_0 == tau_1 == tau_2, reuse exps[1].exp_id!
                const uint32_t cur_pred = do_sentinel ? id_lbl_open : body_lbl;
                detail::emit(out, 170u /*OpIEqual*/, {bool_ty, id_eq_01, exps[0].tau_u, exps[1].tau_u});
                detail::emit(out, 170u /*OpIEqual*/, {bool_ty, id_eq_12, exps[1].tau_u, exps[2].tau_u});
                detail::emit(out, 167u /*OpLogicalAnd*/, {bool_ty, id_achrom, id_eq_01, id_eq_12});
                detail::emit(out, 247u /*OpSelectionMerge*/, {id_lbl_exp_merge, 0u});
                detail::emit(out, 250u /*OpBranchConditional*/, {id_achrom, id_lbl_exp_merge, id_lbl_chrom});

                detail::emit(out, 248u, {id_lbl_chrom});
                detail::emit(out, 198u, {u32_ty, id_c0_xor, exps[0].tau_u, exps[0].sign_mask});
                detail::emit(out, 124u, {f32_ty, id_c0_bc, id_c0_xor});
                detail::emit(out, 12u, {f32_ty, id_c0_exp, glsl450_id, 29u /*Exp2*/, id_c0_bc});
                detail::emit(out, 198u, {u32_ty, id_c2_xor, exps[2].tau_u, exps[2].sign_mask});
                detail::emit(out, 124u, {f32_ty, id_c2_bc, id_c2_xor});
                detail::emit(out, 12u, {f32_ty, id_c2_exp, glsl450_id, 29u /*Exp2*/, id_c2_bc});
                detail::emit(out, 249u, {id_lbl_exp_merge});

                detail::emit(out, 248u, {id_lbl_exp_merge});
                detail::emit(out, 245u, {f32_ty, exps[0].exp_id, exps[1].exp_id, cur_pred, id_c0_exp, id_lbl_chrom});
                detail::emit(out, 245u, {f32_ty, exps[2].exp_id, exps[1].exp_id, cur_pred, id_c2_exp, id_lbl_chrom});
            }
            continue;
        }

        // Rewrite continue block's BranchConditional when guard is stripped
        if (strip_guard && i == cont_idx + 6u) {
            detail::emit(out, 250u, {real_cond_id, hdr_lbl, merge_lbl});
            continue;
        }

        // Rewrite any downstream OpPhi that referenced lim_z_blk_lbl -> id_lbl_pre_merge (because we split lim_z_blk_lbl!),
        // and any OpPhi in cont_lbl that referenced body_lbl -> final_body_lbl (when do_sentinel || do_achrom splits body_lbl!).
        if (in.op == 245u && (i > lim_z_blk_end || ((do_sentinel || do_achrom) && i > cont_idx && i < cont_end))) {
            const uint32_t final_body_lbl = do_achrom ? id_lbl_exp_merge : id_lbl_open;
            std::vector<uint32_t> ops(in.wc - 1u);
            for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = arg(in, k);
            for (uint32_t k = 3u; k < (uint32_t)ops.size(); k += 2u) {
                if (i > lim_z_blk_end && ops[k] == lim_z_blk_lbl) ops[k] = id_lbl_pre_merge;
                if ((do_sentinel || do_achrom) && i > cont_idx && i < cont_end && ops[k] == body_lbl)
                    ops[k] = final_body_lbl;
            }
            detail::emit_vec(out, 245u, ops);
            continue;
        }

        // Emit the original instruction (remapping s2_id -> id_s2_clean inside loop body when sentinel enabled)
        if (do_sentinel && i > s0_start_idx && i < body_end) {
            std::vector<uint32_t> tmp(in.wc);
            for (uint32_t k = 0; k < (uint32_t)in.wc; k++) tmp[k] = code[in.off + k];
            detail::walk_ids(tmp.data(), in.wc, sw_lit(in), [&](uint32_t pos, uint32_t id, bool is_def) {
                if (!is_def && id == s2_id) tmp[pos] = id_s2_clean;
            });
            for (uint32_t w : tmp) out.push_back(w);
        } else {
            for (uint32_t k = 0; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);
        }

        // Right after `lim_z_init` is defined (before any divergent early-return!), split block to run the
        // converged 64-lane parallel precompute of s_dz[0..lim_z_init-1] + Workgroup barrier!
        if (i == lim_z_def_idx) {
            // Emit cloned uniform preheader setup (invDimZ, logNear, logRange, maxZ)
            for (uint32_t pi : pre_clone_insns) emit_cloned_insn(pi, pre_map);
            // Compute tid = lid.y * 8 + lid.x
            detail::emit(out, 61u, {v3u32_ty, id_lid_v, lid_var});
            detail::emit(out, 81u, {u32_ty, id_lid_x, id_lid_v, 0u});
            detail::emit(out, 81u, {u32_ty, id_lid_y, id_lid_v, 1u});
            detail::emit(out, 132u, {u32_ty, id_lid_y8, id_lid_y, id_c8});
            detail::emit(out, 128u, {u32_ty, id_tid, id_lid_y8, id_lid_x});
            detail::emit(out, 249u, {id_lbl_pre_hdr});

            // Precompute loop header: for (k = tid; k < lim_z_init; k += 64)
            detail::emit(out, 248u, {id_lbl_pre_hdr});
            detail::emit(out, 245u, {u32_ty, id_k_phi, id_tid, lim_z_blk_lbl, id_k_next, id_lbl_pre_cont});
            detail::emit(out, 177u, {bool_ty, id_k_cmp, id_k_phi, lim_z_init});   // OpSLessThan
            detail::emit(out, 246u, {id_lbl_pre_merge, id_lbl_pre_cont, 0u});     // OpLoopMerge
            detail::emit(out, 250u, {id_k_cmp, id_lbl_pre_body, id_lbl_pre_merge});

            // Precompute loop body:
            detail::emit(out, 248u, {id_lbl_pre_body});
            const uint32_t max_z_pre = pre_map.count(phi_to_pre[max_z_phi]) ? pre_map[phi_to_pre[max_z_phi]] : phi_to_pre[max_z_phi];
            detail::emit(out, 12u, {u32_ty, id_k_clamped, glsl450_id, 39u, id_k_phi, max_z_pre});   // SMin
            detail::emit(out, 111u, {f32_ty, id_kf, id_k_clamped});                                  // ConvertSToF
            for (uint32_t di : dz_insns) emit_cloned_insn(di, dz_map);
            detail::emit(out, 65u, {id_ptr_wg_f32, id_pre_ac, id_wg_dz, id_k_phi});
            detail::emit(out, 62u, {id_pre_ac, dz_map[dz_id]});
            detail::emit(out, 249u, {id_lbl_pre_cont});

            // Continue block: k += 64
            detail::emit(out, 248u, {id_lbl_pre_cont});
            detail::emit(out, 128u, {u32_ty, id_k_next, id_k_phi, id_c64});
            detail::emit(out, 249u, {id_lbl_pre_hdr});

            // Merge block: converged Workgroup barrier, then continue original block!
            detail::emit(out, 248u, {id_lbl_pre_merge});
            detail::emit(out, 224u, {id_c2, id_c2, id_c264});   // OpControlBarrier(Workgroup, Workgroup, AcqRel|Workgroup)
        }
    }

    if (report) {
        report->guard_stripped = strip_guard;
        report->dz_hoisted = true;
        report->sentinel_added = do_sentinel;
        report->achromatic_exp2 = do_achrom;
    }
    return true;
}

}   // namespace spirv_fog_raymarch
