// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_FROXEL_GI_OPT) Load-time SPIR-V optimization pass for Froxel Pass 0 SH GI Probes
// + Occlusion/Cluster Mask (e.g. ee7764a6, LocalSize 8x4x4).
//
// Combines two orthogonal optimizations:
//
//   Part A (always enabled, 100% unconditionally bit-exact / inf dB on EVERY GPU and memory layout):
//     Adds a 2-entry thread-private 4 KB page-translation cache (`va & ~0xFFF` -> `guest_pages[idx]`)
//     shared across all read-only page-table walk helpers (both `spirv_page_coalesce`'s `fn_xlate_page`
//     when present and Eden's 43-instruction `%113`/`%343`/`%544` helpers). Unlike 16 MB chunk assumptions
//     (which are unsound under 4 MB discrete-GPU chunks, pool boundaries, mirror trimming, sparse mirrors,
//     or virtual pools), 4 KB same-page caching is unconditionally bit-exact everywhere and collapses
//     repeated walks across the 5 dynamic table loads in `%752` and adjacent GI probes in `%966`.
//
//   Part B (`half_z_gi == true`, zero temporal lag, 100% bit-exact `cs_img0_a8` occlusion mask):
//     Froxel Pass 0 shades two consecutive Z-slices (`2*z` and `2*z+1`) per thread, writing smooth SH GI
//     irradiance to `cs_img0_98`/`cs_img0_a0` and computing the shared occlusion/cluster mask `cs_img0_a8`
//     in `%1183..%1235`. Exact backward-slice + symbolic loop-entry Phi analysis proves `cs_img0_a8` has
//     ZERO dependency on the odd-Z surface-clip hammock (`%967..%1169`, 203 blocks + 4 `cs_tex0_90`
//     samples) or the 51 odd-Z GI probe loads in `%1170/%1180/%1182` (only the 4 shadow/cloud samples in
//     `%1182` feed `cs_img0_a8`). Part B writes even-Z's SH GI values to BOTH `(x, y, 2*z)` and
//     `(x, y, 2*z+1)` directly in `%966`, severs the provably dead Maxwell loop-entry Phi operand in
//     `%1184`, bypasses `%967..%1169`, and runs exact iterative DCE — removing ~203 blocks, 4 texture
//     samples, all 51 odd-Z GI probe walks (or 30 post-coalesce calls), and ~3,180 instructions while
//     keeping all 4 shadow/cloud samples and `cs_img0_a8` 100% bit-exact.
//
// Plain C++ over SPIR-V words, no Vulkan. Runs in `extern_guarded_shader_module` after `spirv_subg_elim`,
// `spirv_lds_scalar`, and `spirv_page_coalesce` (and also works standalone without `spirv_page_coalesce`).
// Zero LONGSHOT_SHADER_STAMP change.
#pragma once

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_froxel_gi_opt {

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint64_t kModuleIdsTag = 0x6672786769303032ull;   // ("frxgi002")
constexpr size_t kMinWords = 2048u;
constexpr size_t kMaxWords = 100000u;
constexpr uint32_t kMaxBound = 1u << 24;

struct Report {
    uint32_t pt_helpers_cached = 0;         // # of page-table walk helpers routed through 2-entry 4 KB cache
    uint32_t dead_blocks_removed = 0;       // # of dead odd-Z GI blocks removed (203 on ee7764a6)
    uint32_t dead_insns_removed = 0;        // # of dead instructions eliminated by iterative DCE
    uint32_t dead_pt_calls_removed = 0;     // # of dead read-only PT calls removed
    uint32_t dead_tex_samples_removed = 0;  // # of dead texture samples removed (4 cs_tex0_90 samples)
    bool page_cache_added = false;
    bool half_z_gi_applied = false;
};

namespace detail {

using spirv_pass_common::emit;
using spirv_pass_common::emit_vec;
using spirv_pass_common::has_type_and_result;
using spirv_pass_common::Insn;
using spirv_pass_common::result_id_of;
using spirv_pass_common::switch_literal_words;

inline bool is_side_effect_op(uint16_t op) {
    switch (op) {
    case 62u:    // OpStore
    case 63u:    // OpCopyMemory
    case 64u:    // OpCopyMemorySized
    case 99u:    // OpImageWrite
    case 224u:   // OpControlBarrier
    case 225u:   // OpMemoryBarrier
    case 252u:   // OpKill
    case 253u:   // OpReturn
    case 254u:   // OpReturnValue
    case 255u:   // OpUnreachable
    case 4416u:  // OpTerminateInvocation
        return true;
    default:
        if ((op >= 227u && op <= 242u) || op == 318u || op == 319u || op == 5614u || op == 5615u) return true;
        return false;
    }
}

inline bool is_terminator_or_ctrl(uint16_t op) {
    return op == 54u || op == 55u || op == 56u || op == 59u || op == 246u || op == 247u || op == 248u ||
           op == 249u || op == 250u || op == 251u || op == 252u || op == 253u || op == 254u || op == 255u ||
           op == 4416u;
}

inline bool is_tex_sample_op(uint16_t op) {
    return (op >= 87u && op <= 97u);
}

// Collect all SSA/label ID operands read by an instruction (skipping ResultType, ResultId, and literals).
// Uses the shared grammar-backed walker so 64-bit OpSwitch and all operand masks are handled safely.
inline bool for_each_use_id(const std::vector<Insn>& insns, const std::vector<int32_t>& def_idx, const uint32_t* code,
                            uint32_t bound, const Insn& in, auto&& fn) {
    const bool has_tr = has_type_and_result(in.op);
    const uint32_t sw = switch_literal_words(insns, def_idx, code, bound, in);
    return spirv_pass_common::walk_ids(code + in.off, in.wc, sw, [&](uint32_t widx, uint32_t id, bool is_def) {
        if (is_def) return;
        if (has_tr && widx == 1u) return;
        fn(id);
    });
}

struct PtHelper {
    uint32_t fn_id = 0, start_idx = 0, end_idx = 0;
    uint32_t param_id = 0, label_id = 0;
    uint32_t ret_ty = 0, u64_ty = 0, u32_ty = 0, uvec2_ty = 0, bool_ty = 0;
    uint32_t pt_ptr_ty = 0, pt_var = 0, pt_field_const = 0;
    uint32_t const_0xfff = 0, zero_u32 = 0, zero_u64 = 0, zero_ret = 0;
    uint32_t ptr_struct_ty = 0, ptr_elem_ty = 0;
    std::vector<uint32_t> load_mem_ops;
};

}   // namespace detail

inline bool optimize(const uint32_t* code, size_t words, std::vector<uint32_t>& out,
                     bool half_z_gi = true, Report* report = nullptr) {
    using detail::Insn;
    if (report) *report = {};
    if (!code || words < kMinWords || words > kMaxWords || code[0] != kMagic) return false;
    const uint32_t bound = code[3];
    if (bound < 64u || bound >= kMaxBound) return false;

    // 0. Fast zero-allocation header screen: require PhysicalStorageBufferAddresses (5347),
    //    single GLCompute EntryPoint, LocalSize (8, 4, 4).
    {
        bool has_psb = false, has_ls844 = false;
        uint32_t entry_cnt = 0;
        size_t scan = 5u;
        while (scan < words) {
            const uint32_t wc = code[scan] >> 16;
            const uint16_t op = (uint16_t)(code[scan] & 0xFFFFu);
            if (wc == 0u || scan + wc > words) return false;
            if (op == 54u) break;
            if (op == 17u && wc >= 2u && code[scan + 1u] == 5347u) has_psb = true;
            else if (op == 15u && wc >= 4u) {
                if (code[scan + 1u] != 5u) return false;
                entry_cnt++;
            } else if (op == 16u && wc >= 6u && code[scan + 2u] == 17u) {
                if (code[scan + 3u] == 8u && code[scan + 4u] == 4u && code[scan + 5u] == 4u) has_ls844 = true;
            }
            scan += wc;
        }
        if (!has_psb || entry_cnt != 1u || !has_ls844) return false;
    }

    // 1. Parse instruction stream.
    std::vector<Insn> insns;
    insns.reserve(words / 4u);
    std::vector<int32_t> def_idx(bound, -1);
    uint32_t first_fn_idx = UINT32_MAX;
    for (size_t pos = 5u; pos < words;) {
        const uint32_t wc = code[pos] >> 16;
        const uint16_t op = (uint16_t)(code[pos] & 0xFFFFu);
        if (wc == 0u || pos + wc > words) return false;
        const uint32_t idx = (uint32_t)insns.size();
        if (op == 54u && first_fn_idx == UINT32_MAX) first_fn_idx = idx;
        insns.push_back({op, (uint16_t)wc, (uint32_t)pos});
        const uint32_t rid = detail::result_id_of(code + pos, wc);
        if (rid != 0u) {
            if (rid >= bound || def_idx[rid] >= 0) return false;
            def_idx[rid] = (int32_t)idx;
        }
        pos += wc;
    }
    if (first_fn_idx == UINT32_MAX) return false;

    auto arg = [&](const Insn& in, uint32_t k) -> uint32_t { return code[in.off + 1u + k]; };
    auto def_of = [&](uint32_t id) -> const Insn* {
        if (id == 0u || id >= bound || def_idx[id] < 0) return nullptr;
        return &insns[(size_t)def_idx[id]];
    };

    uint32_t entry_fn = 0, entry_ep_idx = UINT32_MAX;
    uint32_t u32_ty = 0, f32_ty = 0, bool_ty = 0, v3u32_ty = 0;
    std::unordered_map<uint32_t, uint64_t> const_vals;
    std::unordered_map<uint32_t, std::pair<uint32_t, uint32_t>> fn_ranges;
    std::vector<uint32_t> sto3d_img_vars;
    uint32_t cur_fn = 0, cur_fn_start = 0;

    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        const Insn& in = insns[i];
        const uint32_t nargs = (uint32_t)in.wc - 1u;
        if (in.op == 15u && nargs >= 3u) {
            entry_fn = arg(in, 1);
            entry_ep_idx = i;
        } else if (in.op == 20u && in.wc == 2u) {
            bool_ty = arg(in, 0);
        } else if (in.op == 21u && in.wc == 4u && arg(in, 1) == 32u && arg(in, 2) == 0u) {
            u32_ty = arg(in, 0);
        } else if (in.op == 22u && in.wc == 3u && arg(in, 1) == 32u) {
            f32_ty = arg(in, 0);
        } else if (in.op == 23u && in.wc == 4u && arg(in, 1) == u32_ty && arg(in, 2) == 3u) {
            v3u32_ty = arg(in, 0);
        } else if (in.op == 43u && nargs >= 3u) {
            uint64_t v = arg(in, 2);
            if (nargs >= 4u) v |= (uint64_t)arg(in, 3) << 32;
            const_vals[arg(in, 1)] = v;
        } else if (in.op == 59u && nargs >= 3u && arg(in, 2) == 0u) {   // UniformConstant
            const Insn* pt = def_of(arg(in, 0));
            if (pt && pt->op == 32u) {
                const Insn* im = def_of(arg(*pt, 2));
                if (im && im->op == 25u && arg(*im, 2) == 2u /*3D*/ && arg(*im, 6) == 2u /*Storage*/)
                    sto3d_img_vars.push_back(arg(in, 1));
            }
        } else if (in.op == 54u && nargs >= 2u) {
            cur_fn = arg(in, 1);
            cur_fn_start = i;
        } else if (in.op == 56u && cur_fn) {
            fn_ranges[cur_fn] = {cur_fn_start, i};
            cur_fn = 0;
        }
    }

    if (!entry_fn || entry_ep_idx == UINT32_MAX || !fn_ranges.count(entry_fn)) return false;
    if (!u32_ty || !f32_ty || !bool_ty || !v3u32_ty || sto3d_img_vars.size() != 3u) return false;

    // 2. Identify Eden's 43-instruction read-only PT load helpers AND optional `spirv_page_coalesce` `fn_xlate_page`.
    std::unordered_map<uint32_t, detail::PtHelper> pt_helpers;
    uint32_t template_helper_id = 0;
    uint32_t xlate_page_fn = 0, xlate_page_start = 0, xlate_page_end = 0, xlate_page_param = 0;

    for (const auto& [fid, rng] : fn_ranges) {
        if (fid == entry_fn) continue;
        const uint32_t s = rng.first;
        const uint32_t len = rng.second - rng.first;
        if (len == 42u) {
            if (insns[s + 0].op != 54u || insns[s + 1].op != 55u || insns[s + 2].op != 248u ||
                insns[s + 3].op != 65u || insns[s + 4].op != 61u || insns[s + 5].op != 124u ||
                insns[s + 6].op != 81u || insns[s + 7].op != 81u || insns[s + 23].op != 199u ||
                insns[s + 31].op != 61u || insns[s + 32].op != 171u || insns[s + 33].op != 167u ||
                insns[s + 36].op != 169u || insns[s + 37].op != 120u || insns[s + 38].op != 65u ||
                insns[s + 39].op != 61u || insns[s + 40].op != 169u || insns[s + 41].op != 254u ||
                insns[s + 42].op != 56u)
                continue;
            const auto it_fff = const_vals.find(arg(insns[s + 23], 3));
            const auto it_z64 = const_vals.find(arg(insns[s + 32], 3));
            const auto it_z32 = const_vals.find(arg(insns[s + 38], 3));
            if (it_fff == const_vals.end() || it_fff->second != 0xFFFull) continue;
            if (it_z64 == const_vals.end() || it_z64->second != 0ull) continue;
            if (it_z32 == const_vals.end() || it_z32->second != 0ull) continue;
            if (arg(insns[s + 3], 1) != arg(insns[s + 4], 2)) continue;
            if (arg(insns[s + 31], 1) != arg(insns[s + 32], 2)) continue;
            if (arg(insns[s + 33], 1) != arg(insns[s + 40], 2)) continue;
            if (arg(insns[s + 39], 1) != arg(insns[s + 40], 3)) continue;
            if (arg(insns[s + 40], 1) != arg(insns[s + 41], 0)) continue;
            bool clone_ok = true;
            for (uint32_t k = 3u; k <= 33u; k++) {
                if (!detail::has_type_and_result(insns[s + k].op) || insns[s + k].wc < 3u) {
                    clone_ok = false;
                    break;
                }
            }
            if (!clone_ok) continue;
            if (template_helper_id &&
                !spirv_pass_common::page_walk_matches(insns, code, const_vals, pt_helpers[template_helper_id].start_idx, s))
                return false;
            detail::PtHelper h{};
            h.fn_id = fid;
            h.start_idx = s;
            h.end_idx = rng.second;
            h.param_id = arg(insns[s + 1], 1);
            h.label_id = arg(insns[s + 2], 0);
            h.ret_ty = arg(insns[s + 0], 0);
            h.u64_ty = arg(insns[s + 1], 0);
            h.u32_ty = arg(insns[s + 6], 0);
            h.uvec2_ty = arg(insns[s + 5], 0);
            h.bool_ty = arg(insns[s + 33], 0);
            h.pt_ptr_ty = arg(insns[s + 3], 0);
            h.pt_var = arg(insns[s + 3], 2);
            h.pt_field_const = arg(insns[s + 3], 3);
            h.const_0xfff = arg(insns[s + 23], 3);
            h.zero_u32 = arg(insns[s + 38], 3);
            h.zero_u64 = arg(insns[s + 32], 3);
            h.zero_ret = arg(insns[s + 40], 4);
            h.ptr_struct_ty = arg(insns[s + 37], 0);
            h.ptr_elem_ty = arg(insns[s + 38], 0);
            for (uint32_t k = 3u; k < (uint32_t)insns[s + 39].wc - 1u; k++) h.load_mem_ops.push_back(arg(insns[s + 39], k));
            pt_helpers[fid] = std::move(h);
            if (!template_helper_id) template_helper_id = fid;
        } else if (len == 36u && !xlate_page_fn) {
            // Optional `spirv_page_coalesce` `fn_xlate_page(u64) -> u64`
            if (insns[s + 0].op == 54u && insns[s + 1].op == 55u && insns[s + 2].op == 248u &&
                insns[s + 3].op == 65u && insns[s + 4].op == 61u && insns[s + 5].op == 124u &&
                insns[s + 23].op == 199u && insns[s + 31].op == 61u && insns[s + 32].op == 171u &&
                insns[s + 33].op == 167u && insns[s + 34].op == 169u && insns[s + 35].op == 254u &&
                insns[s + 36].op == 56u) {
                const auto it_fff = const_vals.find(arg(insns[s + 23], 3));
                const auto it_z64 = const_vals.find(arg(insns[s + 32], 3));
                if (it_fff != const_vals.end() && it_fff->second == 0xFFFull &&
                    it_z64 != const_vals.end() && it_z64->second == 0ull &&
                    arg(insns[s + 0], 0) == arg(insns[s + 1], 0) &&
                    arg(insns[s + 34], 1) == arg(insns[s + 35], 0)) {
                    xlate_page_fn = fid;
                    xlate_page_start = s;
                    xlate_page_end = rng.second;
                    xlate_page_param = arg(insns[s + 1], 1);
                }
            }
        }
    }
    if (pt_helpers.empty() || !template_helper_id) return false;
    const detail::PtHelper& tmpl = pt_helpers[template_helper_id];
    if (xlate_page_fn &&
        !spirv_pass_common::page_walk_matches(insns, code, const_vals, tmpl.start_idx, xlate_page_start))
        return false;

    // 3. Compute exact set of pure read-only helper functions (for safe DCE in Part B).
    std::unordered_set<uint32_t> pure_callees;
    for (const auto& [fid, rng] : fn_ranges) {
        if (fid == entry_fn) continue;
        bool has_se = false;
        for (uint32_t i = rng.first + 1u; i < rng.second; i++) {
            const uint16_t op = insns[i].op;
            if (op != 254u && detail::is_side_effect_op(op)) { has_se = true; break; }
        }
        if (!has_se) pure_callees.insert(fid);
    }
    for (bool ch = true; ch;) {
        ch = false;
        for (auto it = pure_callees.begin(); it != pure_callees.end();) {
            const auto [s, e] = fn_ranges[*it];
            bool ok = true;
            for (uint32_t i = s + 1u; i < e; i++) {
                if (insns[i].op == 57u && !pure_callees.count(arg(insns[i], 2))) { ok = false; break; }
            }
            if (!ok) { it = pure_callees.erase(it); ch = true; }
            else ++it;
        }
    }

    // 4. Structural match of Froxel Pass 0 (ee7764a6):
    //    Exactly 10 OpImageWrite instructions in entry_fn:
    //      - 2 writes in blkA (%966) to (img0, img1) at (x, y, z_even)
    //      - 2 writes in blkB (%1182) to (img0, img1) at (x, y, z_odd), where z_odd == z_even + 1 and z_even == z_half << 1
    //      - 1 write in blkC (%1235) to img2 at (x, y, z_half)
    //      - 5 writes in blkD (%1237) early-out (img0/1 at z_even, img0/1 at z_odd, img2 at z_half)
    const auto [entry_start, entry_end] = fn_ranges[entry_fn];

    struct BlockInfo {
        uint32_t lbl = 0;
        uint32_t start = 0;   // index of OpLabel
        uint32_t end = 0;     // exclusive index (next OpLabel or entry_end)
        uint32_t sel_merge = 0;
    };
    std::vector<BlockInfo> blocks;
    std::unordered_map<uint32_t, uint32_t> blk_pos_of_lbl;
    std::vector<int32_t> blk_of_insn(insns.size(), -1);
    for (uint32_t i = entry_start; i <= entry_end; i++) {
        if (insns[i].op == 248u) {
            if (!blocks.empty()) blocks.back().end = i;
            const uint32_t bpos = (uint32_t)blocks.size();
            const uint32_t lbl = arg(insns[i], 0);
            blocks.push_back({lbl, i, entry_end, 0u});
            blk_pos_of_lbl[lbl] = bpos;
        }
        if (!blocks.empty() && i < entry_end) {
            blk_of_insn[i] = (int32_t)(blocks.size() - 1u);
            if (insns[i].op == 247u) blocks.back().sel_merge = arg(insns[i], 0);
        }
    }
    if (blocks.size() < 20u) return false;

    struct ImgWriteInfo {
        uint32_t idx = 0;
        uint32_t bpos = 0;
        uint32_t img_var = 0;
        uint32_t img_ty = 0;
        uint32_t coord_id = 0;
        uint32_t val_id = 0;
        uint32_t cx = 0, cy = 0, cz = 0;
    };
    std::vector<ImgWriteInfo> iws;
    for (uint32_t i = entry_start; i < entry_end; i++) {
        if (insns[i].op != 99u) continue;
        const Insn* im_ld = def_of(arg(insns[i], 0));
        const Insn* cc = def_of(arg(insns[i], 1));
        if (!im_ld || im_ld->op != 61u || !cc || cc->op != 80u || cc->wc != 6u) return false;
        iws.push_back({i, (uint32_t)blk_of_insn[i], arg(*im_ld, 2), arg(*im_ld, 0), arg(insns[i], 1),
                       arg(insns[i], 2), arg(*cc, 2), arg(*cc, 3), arg(*cc, 4)});
    }
    if (iws.size() != 10u) return false;

    // Verify exact 2 + 2 + 1 + 5 pattern!
    const ImgWriteInfo& iw_e0 = iws[0];
    const ImgWriteInfo& iw_e1 = iws[1];
    const ImgWriteInfo& iw_o0 = iws[2];
    const ImgWriteInfo& iw_o1 = iws[3];
    const ImgWriteInfo& iw_m = iws[4];
    if (iw_e0.bpos != iw_e1.bpos || iw_o0.bpos != iw_o1.bpos) return false;
    if (iw_e0.bpos >= iw_o0.bpos || iw_o0.bpos >= iw_m.bpos || iw_m.bpos >= iws[5].bpos) return false;
    if (iw_e0.img_var != iw_o0.img_var || iw_e1.img_var != iw_o1.img_var) return false;
    if (iw_e0.img_var == iw_e1.img_var || iw_m.img_var == iw_e0.img_var || iw_m.img_var == iw_e1.img_var) return false;
    if (iw_e0.cx != iw_e1.cx || iw_e0.cy != iw_e1.cy || iw_e0.cz != iw_e1.cz) return false;
    if (iw_o0.cx != iw_o1.cx || iw_o0.cy != iw_o1.cy || iw_o0.cz != iw_o1.cz) return false;
    if (iw_e0.cx != iw_o0.cx || iw_e0.cy != iw_o0.cy) return false;
    for (uint32_t k = 5u; k < 10u; k++) {
        if (iws[k].bpos != iws[5].bpos) return false;
    }

    // Verify z_odd == z_even + 1, z_even == z_half << 1, and (cx, cy, z_odd) all dominate blkA!
    const uint32_t blkA = iw_e0.bpos;
    const uint32_t blkB = iw_o0.bpos;
    const uint32_t z_even = iw_e0.cz;
    const uint32_t z_odd = iw_o0.cz;
    if (def_idx[iw_e0.cx] < 0 || def_idx[iw_e0.cy] < 0 || def_idx[z_even] < 0 || def_idx[z_odd] < 0) return false;
    if ((uint32_t)def_idx[iw_e0.cx] >= blocks[blkA].start || (uint32_t)def_idx[iw_e0.cy] >= blocks[blkA].start ||
        (uint32_t)def_idx[z_odd] >= blocks[blkA].start)
        return false;

    bool z_rel_ok = false;
    if (const Insn* dz_odd = def_of(z_odd); dz_odd && dz_odd->op == 128u && dz_odd->wc == 5u) {
        const uint32_t a = arg(*dz_odd, 2), b = arg(*dz_odd, 3);
        const bool is_plus1 = (a == z_even && const_vals.count(b) && const_vals[b] == 1ull) ||
                              (b == z_even && const_vals.count(a) && const_vals[a] == 1ull);
        if (is_plus1) {
            if (const Insn* dz_ev = def_of(z_even); dz_ev && dz_ev->op == 196u && dz_ev->wc == 5u) {
                const auto it1 = const_vals.find(arg(*dz_ev, 3));
                if (it1 != const_vals.end() && it1->second == 1ull) z_rel_ok = true;
            }
        }
    }
    if (!z_rel_ok) return false;

    // 5. Part B analysis (when half_z_gi == true):
    //    - Verify SelectionMerge chain from blkA reaches blkB.
    //    - Symbolically prove dead Maxwell initial loop-entry Phi operand(s) in the post-blkB loop (%1184).
    //    - Find furthest safe bypass target (%1170) on the SelectionMerge chain + exact live instruction set!
    bool apply_half_z = false;
    uint32_t bypass_target_bpos = UINT32_MAX;
    std::unordered_map<uint32_t, uint32_t> dead_phi_edge;   // insn_idx -> operand index k in OpPhi to replace with u32(0)
    std::vector<uint8_t> live_insn(insns.size(), 1u);
    std::unordered_set<uint32_t> removed_ids;
    uint32_t dead_blocks_removed = 0, dead_insns_removed = 0, dead_pt_calls_removed = 0, dead_tex_samples_removed = 0;

    if (half_z_gi) {
        // 5a. Build SelectionMerge chain from blkA -> ... -> blkB
        std::vector<uint32_t> sm_chain;
        {
            uint32_t cur = blkA;
            sm_chain.push_back(cur);
            while (cur != blkB && sm_chain.size() < 64u) {
                const uint32_t sm_lbl = blocks[cur].sel_merge;
                if (!sm_lbl) break;
                auto it = blk_pos_of_lbl.find(sm_lbl);
                if (it == blk_pos_of_lbl.end() || it->second <= cur) break;
                cur = it->second;
                sm_chain.push_back(cur);
            }
        }

        // 5b. Locate loop header (%1184) right after blkB (%1182 -> %1183 -> %1184 -> %1185) and prove dead Phi operand!
        const BlockInfo& bB = blocks[blkB];
        if (sm_chain.size() >= 3u && sm_chain.back() == blkB && bB.end >= bB.start + 3u &&
            insns[bB.end - 2u].op == 247u && insns[bB.end - 1u].op == 250u) {
            const uint32_t prehdr_lbl = arg(insns[bB.end - 1u], 1);
            auto it_pre = blk_pos_of_lbl.find(prehdr_lbl);
            if (it_pre != blk_pos_of_lbl.end()) {
                const BlockInfo& bPre = blocks[it_pre->second];
                if (bPre.end >= bPre.start + 2u && insns[bPre.end - 1u].op == 249u) {
                    const uint32_t hdr_lbl = arg(insns[bPre.end - 1u], 0);
                    auto it_hdr = blk_pos_of_lbl.find(hdr_lbl);
                    if (it_hdr != blk_pos_of_lbl.end()) {
                        const BlockInfo& bHdr = blocks[it_hdr->second];
                        if (bHdr.end >= bHdr.start + 3u && insns[bHdr.end - 2u].op == 246u &&
                            insns[bHdr.end - 1u].op == 249u) {
                            const uint32_t loop_merge_lbl = arg(insns[bHdr.end - 2u], 0);
                            const uint32_t body_lbl = arg(insns[bHdr.end - 1u], 0);
                            auto it_body = blk_pos_of_lbl.find(body_lbl);
                            auto it_lmerge = blk_pos_of_lbl.find(loop_merge_lbl);
                            if (it_body != blk_pos_of_lbl.end() && it_lmerge != blk_pos_of_lbl.end() &&
                                it_body->second < it_lmerge->second) {
                                // Find selector u32 load in body (%8440)
                                const BlockInfo& bBody = blocks[it_body->second];
                                uint32_t sel_id = 0;
                                for (uint32_t i = bBody.start + 1u; i < bBody.end; i++) {
                                    if (insns[i].op == 61u && arg(insns[i], 0) == u32_ty) {
                                        sel_id = arg(insns[i], 1);
                                        break;
                                    }
                                }

                                // Collect all u32 constants compared via OpINotEqual in the loop body plus {0..3}
                                // and one fresh representative `shape_other >= 4` distinct from every u32 constant
                                // in `const_vals`, partitioning all 2^32 possible values of `sel_id`.
                                std::unordered_set<uint32_t> all_const_u32;
                                for (const auto& kv : const_vals) {
                                    if (kv.second <= UINT32_MAX) all_const_u32.insert((uint32_t)kv.second);
                                }
                                std::vector<uint32_t> shape_test_vals = {0u, 1u, 2u, 3u};
                                std::unordered_set<uint32_t> shape_test_set = {0u, 1u, 2u, 3u};
                                for (uint32_t i = blocks[it_body->second].start; i < blocks[it_lmerge->second].start; i++) {
                                    const Insn& in = insns[i];
                                    if (in.op == 171u && in.wc == 5u) {
                                        for (uint32_t side = 2u; side <= 3u; side++) {
                                            auto cit = const_vals.find(arg(in, side));
                                            if (cit != const_vals.end() && cit->second <= UINT32_MAX) {
                                                const uint32_t cv = (uint32_t)cit->second;
                                                if (shape_test_set.insert(cv).second) shape_test_vals.push_back(cv);
                                            }
                                        }
                                    }
                                }
                                uint32_t shape_other = 4u;
                                while (all_const_u32.count(shape_other)) shape_other++;
                                shape_test_vals.push_back(shape_other);

                                // Exact symbolic prover: verifies `phi_id`'s preheader initial value NEVER reaches any
                                // non-OpPhi instruction, loop backedge, or post-loop block for ALL u32 values of `sel_id`!
                                auto prove_phi_overwritten = [&](uint32_t phi_insn_idx, uint32_t phi_id) -> bool {
                                    if (!sel_id) return false;
                                    // Must not be a self-carrying loop-invariant Phi
                                    const Insn& p_in = insns[phi_insn_idx];
                                    for (uint32_t k = 2u; k + 1u < (uint32_t)p_in.wc - 1u; k += 2u) {
                                        if (arg(p_in, k) == phi_id) return false;
                                    }
                                    for (uint32_t shape_v : shape_test_vals) {
                                        std::unordered_set<uint32_t> tainted = {phi_id};
                                        std::unordered_map<uint32_t, bool> known_bool;
                                        std::unordered_set<uint32_t> sel_aliases = {sel_id};
                                        uint32_t cur_bp = it_body->second;
                                        uint32_t prev_lbl = hdr_lbl;
                                        uint32_t steps = 0;
                                        while (cur_bp < it_lmerge->second && steps++ < 64u) {
                                            const BlockInfo& bb = blocks[cur_bp];
                                            uint32_t nxt_lbl = 0;
                                            bool hit_unknown_br = false;
                                            for (uint32_t i = bb.start + 1u; i < bb.end; i++) {
                                                const Insn& in = insns[i];
                                                if (in.op == 245u) {   // OpPhi
                                                    const uint32_t dst = arg(in, 1);
                                                    uint32_t chosen = 0;
                                                    for (uint32_t k = 2u; k + 1u < (uint32_t)in.wc - 1u; k += 2u) {
                                                        if (arg(in, k + 1u) == prev_lbl) { chosen = arg(in, k); break; }
                                                    }
                                                    if (!chosen) return false;
                                                    if (tainted.count(chosen)) tainted.insert(dst);
                                                    else tainted.erase(dst);
                                                    if (sel_aliases.count(chosen)) sel_aliases.insert(dst);
                                                } else if (in.op == 171u && in.wc == 5u) {   // OpINotEqual
                                                    const uint32_t a = arg(in, 2), b = arg(in, 3);
                                                    if (sel_aliases.count(a) && const_vals.count(b))
                                                        known_bool[arg(in, 1)] = (shape_v != (uint32_t)const_vals[b]);
                                                    else if (sel_aliases.count(b) && const_vals.count(a))
                                                        known_bool[arg(in, 1)] = (shape_v != (uint32_t)const_vals[a]);
                                                } else if (in.op == 168u && in.wc == 4u) {   // OpLogicalNot
                                                    if (auto kb = known_bool.find(arg(in, 2)); kb != known_bool.end())
                                                        known_bool[arg(in, 1)] = !kb->second;
                                                } else if (in.op == 249u) {   // OpBranch
                                                    nxt_lbl = arg(in, 0);
                                                } else if (in.op == 250u) {   // OpBranchConditional
                                                    const auto kb = known_bool.find(arg(in, 0));
                                                    if (kb != known_bool.end()) {
                                                        nxt_lbl = kb->second ? arg(in, 1) : arg(in, 2);
                                                    } else {
                                                        hit_unknown_br = true;
                                                        break;
                                                    }
                                                } else if (in.op == 247u || in.op == 246u) {
                                                    continue;
                                                } else {
                                                    bool leaked = false;
                                                    if (!detail::for_each_use_id(insns, def_idx, code, bound, in, [&](uint32_t uid) {
                                                            if (tainted.count(uid)) leaked = true;
                                                        }))
                                                        return false;
                                                    if (leaked) return false;
                                                }
                                            }
                                            if (hit_unknown_br) {
                                                // Verify NO remaining instruction in [bb.start .. entry_end) uses any tainted ID!
                                                for (uint32_t j = bb.start + 1u; j < entry_end; j++) {
                                                    bool leaked = false;
                                                    if (!detail::for_each_use_id(insns, def_idx, code, bound, insns[j], [&](uint32_t uid) {
                                                            if (tainted.count(uid)) leaked = true;
                                                        }))
                                                        return false;
                                                    if (leaked) return false;
                                                }
                                                // Verify NO loop-header backedge OpPhi carries a tainted ID!
                                                for (uint32_t j = bHdr.start + 1u; j < bHdr.end && insns[j].op == 245u; j++) {
                                                    const Insn& hp = insns[j];
                                                    for (uint32_t k = 2u; k + 1u < (uint32_t)hp.wc - 1u; k += 2u) {
                                                        if (arg(hp, k + 1u) != prehdr_lbl && tainted.count(arg(hp, k)))
                                                            return false;
                                                    }
                                                }
                                                break;
                                            }
                                            if (!nxt_lbl) return false;
                                            auto it_n = blk_pos_of_lbl.find(nxt_lbl);
                                            if (it_n == blk_pos_of_lbl.end() || it_n->second <= cur_bp) return false;
                                            prev_lbl = bb.lbl;
                                            cur_bp = it_n->second;
                                        }
                                        if (steps >= 64u) return false;
                                    }
                                    return true;
                                };

                                // Collect ALL proven-overwritten dead u32 OpPhis in bHdr whose preheader operand is in [blkA+1 .. blkB]
                                for (uint32_t i = bHdr.start + 1u; i < bHdr.end; i++) {
                                    if (insns[i].op != 245u) break;
                                    if (arg(insns[i], 0) != u32_ty) continue;
                                    const uint32_t phi_id = arg(insns[i], 1);
                                    for (uint32_t k = 2u; k + 1u < (uint32_t)insns[i].wc - 1u; k += 2u) {
                                        if (arg(insns[i], k + 1u) != prehdr_lbl) continue;
                                        const uint32_t init_v = arg(insns[i], k);
                                        if (init_v < bound && def_idx[init_v] >= (int32_t)blocks[blkA].end &&
                                            def_idx[init_v] < (int32_t)bB.end && prove_phi_overwritten(i, phi_id)) {
                                            dead_phi_edge[i] = k;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 5c. Find the furthest safe bypass target on `sm_chain` (strictly between blkA and blkB)
        //     where dropping (blkA, cand) + deleting iw_o0/iw_o1 + severing dead_phi_edge leaves ZERO dangling refs!
        if (!dead_phi_edge.empty() && sm_chain.size() >= 3u && sm_chain.back() == blkB) {
            auto test_bypass = [&](uint32_t cand_bp, std::vector<uint8_t>& live_out) -> bool {
                // 1) Verify ZERO side-effecting instructions in blocks (blkA .. cand_bp)
                for (uint32_t bp = blkA + 1u; bp < cand_bp; bp++) {
                    for (uint32_t i = blocks[bp].start + 1u; i < blocks[bp].end; i++) {
                        const uint16_t op = insns[i].op;
                        if (detail::is_side_effect_op(op)) return false;
                        if (op == 57u && !pure_callees.count(arg(insns[i], 2))) return false;
                    }
                }

                // 2) Exact backward liveness pass over kept blocks (excluding blocks (blkA .. cand_bp) and iw_o0/iw_o1)
                live_out.assign(insns.size(), 0u);
                std::vector<uint32_t> worklist;
                auto mark = [&](uint32_t idx) {
                    if (!live_out[idx]) {
                        live_out[idx] = 1u;
                        worklist.push_back(idx);
                    }
                };
                auto is_dropped_blk = [&](uint32_t bp) { return bp > blkA && bp < cand_bp; };

                mark(entry_start);
                mark(entry_end);
                for (uint32_t bp = 0; bp < (uint32_t)blocks.size(); bp++) {
                    if (is_dropped_blk(bp)) continue;
                    const BlockInfo& bb = blocks[bp];
                    mark(bb.start);   // OpLabel
                    for (uint32_t i = bb.start + 1u; i < bb.end; i++) {
                        if (i == iw_o0.idx || i == iw_o1.idx) continue;   // moved to blkA!
                        if (bp == blkA && i >= bb.end - 2u) continue;     // replaced by OpBranch cand_lbl!
                        const uint16_t op = insns[i].op;
                        if (detail::is_side_effect_op(op) || detail::is_terminator_or_ctrl(op) ||
                            (op == 57u && !pure_callees.count(arg(insns[i], 2)))) {
                            mark(i);
                        }
                    }
                }
                // Also mark the values written by the two new odd-Z writes in blkA (iw_e0/e1 values + x,y,z_odd)
                for (uint32_t id : {iw_e0.val_id, iw_e1.val_id, iw_e0.cx, iw_e0.cy, z_odd}) {
                    if (id < bound && def_idx[id] >= (int32_t)entry_start) mark((uint32_t)def_idx[id]);
                }

                bool bad_ref = false;
                while (!worklist.empty() && !bad_ref) {
                    const uint32_t idx = worklist.back();
                    worklist.pop_back();
                    const Insn& in = insns[idx];
                    // If this is a proven-dead Phi, skip its severed incoming operand!
                    if (auto dp_it = dead_phi_edge.find(idx); dp_it != dead_phi_edge.end()) {
                        for (uint32_t k = 2u; k + 1u < (uint32_t)in.wc - 1u; k += 2u) {
                            const uint32_t val_id = arg(in, k);
                            const uint32_t pred_lbl = arg(in, k + 1u);
                            if (k != dp_it->second && val_id < bound && def_idx[val_id] >= (int32_t)entry_start) {
                                const uint32_t di = (uint32_t)def_idx[val_id];
                                if (is_dropped_blk((uint32_t)blk_of_insn[di])) { bad_ref = true; break; }
                                mark(di);
                            }
                            if (pred_lbl < bound && def_idx[pred_lbl] >= (int32_t)entry_start) {
                                const uint32_t di = (uint32_t)def_idx[pred_lbl];
                                if (is_dropped_blk((uint32_t)blk_of_insn[di])) { bad_ref = true; break; }
                                mark(di);
                            }
                        }
                        continue;
                    }
                    if (!detail::for_each_use_id(insns, def_idx, code, bound, in, [&](uint32_t uid) {
                            if (bad_ref || uid == 0u || uid >= bound || def_idx[uid] < (int32_t)entry_start) return;
                            const uint32_t di = (uint32_t)def_idx[uid];
                            const uint32_t dbp = (uint32_t)blk_of_insn[di];
                            if (is_dropped_blk(dbp)) { bad_ref = true; return; }
                            // Any live OpPhi inside `cand_bp` would reference dropped predecessor labels -> reject!
                            if (dbp == cand_bp && insns[di].op == 245u) { bad_ref = true; return; }
                            mark(di);
                        })) {
                        bad_ref = true;
                    }
                }
                return !bad_ref;
            };

            // Pick the furthest valid bypass target strictly between blkA and blkB (on ee7764a6: %1170!)
            for (size_t ci = sm_chain.size() - 2u; ci >= 1u; ci--) {
                std::vector<uint8_t> cand_live;
                if (test_bypass(sm_chain[ci], cand_live)) {
                    bypass_target_bpos = sm_chain[ci];
                    live_insn.swap(cand_live);
                    apply_half_z = true;
                    break;
                }
            }
        }
    }

    if (apply_half_z) {
        dead_blocks_removed = bypass_target_bpos - blkA - 1u;
        for (uint32_t i = entry_start + 1u; i < entry_end; i++) {
            if (!live_insn[i]) {
                dead_insns_removed++;
                const Insn& in = insns[i];
                if (in.op == 57u && pure_callees.count(arg(in, 2))) dead_pt_calls_removed++;
                if (detail::is_tex_sample_op(in.op)) dead_tex_samples_removed++;
                const uint32_t rid = detail::result_id_of(code + in.off, in.wc);
                if (rid) removed_ids.insert(rid);
            }
        }
    }

    // 6. Part A: Record old internal IDs of rewritten PT helpers into `removed_ids` so stale decorations/names strip cleanly.
    if (xlate_page_fn) {
        for (uint32_t i = xlate_page_start + 3u; i < xlate_page_end; i++) {
            if (const uint32_t rid = detail::result_id_of(code + insns[i].off, insns[i].wc)) removed_ids.insert(rid);
        }
    }
    for (const auto& [fid, h] : pt_helpers) {
        for (uint32_t i = h.start_idx + 3u; i < h.end_idx; i++) {
            if (const uint32_t rid = detail::result_id_of(code + insns[i].off, insns[i].wc)) removed_ids.insert(rid);
        }
    }

    // 7. Allocate fresh IDs for Part A (2-entry 4 KB page cache) & Part B (odd-Z writes in blkA).
    //    Reuse existing `OpTypePointer Private %u64` or `OpTypeFunction %u64 %u64` if already declared
    //    (e.g. `spirv_page_coalesce` emits `OpTypeFunction %u64 %u64`; duplicate non-aggregate types are illegal in SPIR-V!).
    uint32_t existing_ptr_priv_u64 = 0, existing_fn_u64_u64 = 0;
    for (uint32_t i = 0; i < first_fn_idx; i++) {
        const Insn& in = insns[i];
        if (in.op == 32u && in.wc == 4u && arg(in, 1) == 6u /*Private*/ && arg(in, 2) == tmpl.u64_ty)
            existing_ptr_priv_u64 = arg(in, 0);
        else if (in.op == 33u && in.wc == 4u && arg(in, 1) == tmpl.u64_ty && arg(in, 2) == tmpl.u64_ty)
            existing_fn_u64_u64 = arg(in, 0);
    }

    uint32_t next_id = bound;
    auto alloc = [&]() -> uint32_t { return next_id++; };

    // Part A types, constants, Private cache variables, and helpers
    const uint32_t ty_ptr_priv_u64 = existing_ptr_priv_u64 ? existing_ptr_priv_u64 : alloc();
    const uint32_t ty_fn_u64_u64 = existing_fn_u64_u64 ? existing_fn_u64_u64 : alloc();
    const uint32_t c_u64_page_mask = alloc();
    const uint32_t c_u64_off_mask = alloc();
    const uint32_t c_u64_invalid = alloc();
    const uint32_t var_va0 = alloc(), var_pa0 = alloc(), var_va1 = alloc(), var_pa1 = alloc();
    const uint32_t fn_xlate_raw = alloc();
    const uint32_t fn_xlate_cached = alloc();

    // Part B new IDs (odd-Z OpImageWrite coords/loads in blkA + u32(0) constant)
    const uint32_t id_u32_zero_b = alloc();
    const uint32_t id_odd_coord0 = alloc(), id_odd_im0 = alloc();
    const uint32_t id_odd_coord1 = alloc(), id_odd_im1 = alloc();

    // Build `new_types_vars` and `new_fns`
    std::vector<uint32_t> new_types_vars;
    if (!existing_ptr_priv_u64) detail::emit(new_types_vars, 32u, {ty_ptr_priv_u64, 6u /*Private*/, tmpl.u64_ty});
    if (!existing_fn_u64_u64) detail::emit(new_types_vars, 33u, {ty_fn_u64_u64, tmpl.u64_ty, tmpl.u64_ty});
    detail::emit(new_types_vars, 43u, {u32_ty, id_u32_zero_b, 0u});
    detail::emit(new_types_vars, 43u, {tmpl.u64_ty, c_u64_page_mask, 0xFFFFF000u, 0xFFFFFFFFu});
    detail::emit(new_types_vars, 43u, {tmpl.u64_ty, c_u64_off_mask, 0x00000FFFu, 0x00000000u});
    detail::emit(new_types_vars, 43u, {tmpl.u64_ty, c_u64_invalid, 0xFFFFFFFFu, 0xFFFFFFFFu});
    detail::emit(new_types_vars, 59u, {ty_ptr_priv_u64, var_va0, 6u, c_u64_invalid});
    detail::emit(new_types_vars, 59u, {ty_ptr_priv_u64, var_pa0, 6u, tmpl.zero_u64});
    detail::emit(new_types_vars, 59u, {ty_ptr_priv_u64, var_va1, 6u, c_u64_invalid});
    detail::emit(new_types_vars, 59u, {ty_ptr_priv_u64, var_pa1, 6u, tmpl.zero_u64});

    std::vector<uint32_t> new_fns;
    // fn_xlate_raw(u64 p_addr) -> u64
    {
        std::unordered_map<uint32_t, uint32_t> remap;
        const uint32_t s = tmpl.start_idx;
        const uint32_t p_addr = alloc(), lbl0 = alloc();
        remap[arg(insns[s + 1], 1)] = p_addr;
        remap[arg(insns[s + 2], 0)] = lbl0;
        for (uint32_t k = 3u; k <= 33u; k++) remap[arg(insns[s + k], 1)] = alloc();
        detail::emit(new_fns, 54u, {tmpl.u64_ty, fn_xlate_raw, 1u /*Inline*/, ty_fn_u64_u64});
        detail::emit(new_fns, 55u, {tmpl.u64_ty, p_addr});
        detail::emit(new_fns, 248u, {lbl0});
        for (uint32_t k = 3u; k <= 33u; k++) {
            const Insn& in = insns[s + k];
            new_fns.push_back(code[in.off]);
            new_fns.push_back(arg(in, 0));
            new_fns.push_back(remap[arg(in, 1)]);
            const uint32_t nargs = (uint32_t)in.wc - 1u;
            const uint32_t id_hi = (in.op == 81u || in.op == 61u) ? std::min(nargs, 3u) : nargs;
            for (uint32_t j = 2u; j < nargs; j++) {
                uint32_t w = arg(in, j);
                if (j < id_hi) {
                    if (auto it = remap.find(w); it != remap.end()) w = it->second;
                }
                new_fns.push_back(w);
            }
        }
        const uint32_t phys_raw = remap[arg(insns[s + 31], 1)];
        const uint32_t valid_id = remap[arg(insns[s + 33], 1)];
        const uint32_t res_id = alloc();
        detail::emit(new_fns, 169u, {tmpl.u64_ty, res_id, valid_id, phys_raw, tmpl.zero_u64});
        detail::emit(new_fns, 254u, {res_id});
        detail::emit(new_fns, 56u, {});
    }

    // fn_xlate_cached(u64 p_addr) -> u64: 2-entry 4 KB page-translation cache (100% unconditionally bit-exact!)
    {
        const uint32_t p_addr = alloc();
        const uint32_t lbl_ent = alloc(), lbl_hit0 = alloc(), lbl_miss0 = alloc();
        const uint32_t lbl_hit1 = alloc(), lbl_miss1 = alloc(), lbl_m1 = alloc(), lbl_m0 = alloc();
        const uint32_t pva = alloc(), va0 = alloc(), hit0 = alloc(), pa0_h = alloc();
        const uint32_t va1 = alloc(), hit1 = alloc(), pa1_h = alloc();
        const uint32_t pa_miss = alloc(), pa0_old = alloc(), pa_m1 = alloc(), pa_out = alloc();

        detail::emit(new_fns, 54u, {tmpl.u64_ty, fn_xlate_cached, 1u /*Inline*/, ty_fn_u64_u64});
        detail::emit(new_fns, 55u, {tmpl.u64_ty, p_addr});
        detail::emit(new_fns, 248u, {lbl_ent});
        detail::emit(new_fns, 199u, {tmpl.u64_ty, pva, p_addr, c_u64_page_mask});
        detail::emit(new_fns, 61u, {tmpl.u64_ty, va0, var_va0});
        detail::emit(new_fns, 170u, {tmpl.bool_ty, hit0, pva, va0});
        detail::emit(new_fns, 247u, {lbl_m0, 0u});
        detail::emit(new_fns, 250u, {hit0, lbl_hit0, lbl_miss0});

        detail::emit(new_fns, 248u, {lbl_hit0});
        detail::emit(new_fns, 61u, {tmpl.u64_ty, pa0_h, var_pa0});
        detail::emit(new_fns, 249u, {lbl_m0});

        detail::emit(new_fns, 248u, {lbl_miss0});
        detail::emit(new_fns, 61u, {tmpl.u64_ty, va1, var_va1});
        detail::emit(new_fns, 170u, {tmpl.bool_ty, hit1, pva, va1});
        detail::emit(new_fns, 247u, {lbl_m1, 0u});
        detail::emit(new_fns, 250u, {hit1, lbl_hit1, lbl_miss1});

        detail::emit(new_fns, 248u, {lbl_hit1});
        detail::emit(new_fns, 61u, {tmpl.u64_ty, pa1_h, var_pa1});
        detail::emit(new_fns, 249u, {lbl_m1});

        detail::emit(new_fns, 248u, {lbl_miss1});
        detail::emit(new_fns, 57u, {tmpl.u64_ty, pa_miss, fn_xlate_raw, p_addr});
        detail::emit(new_fns, 61u, {tmpl.u64_ty, pa0_old, var_pa0});
        detail::emit(new_fns, 62u, {var_va1, va0});
        detail::emit(new_fns, 62u, {var_pa1, pa0_old});
        detail::emit(new_fns, 62u, {var_va0, pva});
        detail::emit(new_fns, 62u, {var_pa0, pa_miss});
        detail::emit(new_fns, 249u, {lbl_m1});

        detail::emit(new_fns, 248u, {lbl_m1});
        detail::emit(new_fns, 245u, {tmpl.u64_ty, pa_m1, pa1_h, lbl_hit1, pa_miss, lbl_miss1});
        detail::emit(new_fns, 249u, {lbl_m0});

        detail::emit(new_fns, 248u, {lbl_m0});
        detail::emit(new_fns, 245u, {tmpl.u64_ty, pa_out, pa0_h, lbl_hit0, pa_m1, lbl_m1});
        detail::emit(new_fns, 254u, {pa_out});
        detail::emit(new_fns, 56u, {});
    }

    // Pre-build rewritten bodies for `xlate_page_fn` and each Eden `PtHelper`
    std::unordered_map<uint32_t, std::pair<uint32_t, std::vector<uint32_t>>> replaced_fn_spans;
    uint32_t helpers_cached = 0;
    if (xlate_page_fn) {
        std::vector<uint32_t> body;
        const uint32_t res = alloc();
        detail::emit(body, 57u, {tmpl.u64_ty, res, fn_xlate_cached, xlate_page_param});
        detail::emit(body, 254u, {res});
        replaced_fn_spans[xlate_page_start + 3u] = {xlate_page_end, std::move(body)};
        helpers_cached++;
    }
    for (const auto& [fid, h] : pt_helpers) {
        std::vector<uint32_t> body;
        const uint32_t pa = alloc(), valid = alloc(), off = alloc(), addr_ok = alloc();
        const uint32_t pt_ptr = alloc(), pt_base = alloc(), phys = alloc();
        const uint32_t ptr_s = alloc(), ptr_e = alloc(), val = alloc(), res = alloc();
        detail::emit(body, 57u, {h.u64_ty, pa, fn_xlate_cached, h.param_id});
        detail::emit(body, 171u, {h.bool_ty, valid, pa, h.zero_u64});
        detail::emit(body, 199u, {h.u64_ty, off, h.param_id, c_u64_off_mask});
        detail::emit(body, 128u, {h.u64_ty, addr_ok, pa, off});
        detail::emit(body, 65u, {h.pt_ptr_ty, pt_ptr, h.pt_var, h.pt_field_const});
        detail::emit(body, 61u, {h.u64_ty, pt_base, pt_ptr});
        detail::emit(body, 169u, {h.u64_ty, phys, valid, addr_ok, pt_base});
        detail::emit(body, 120u, {h.ptr_struct_ty, ptr_s, phys});
        detail::emit(body, 65u, {h.ptr_elem_ty, ptr_e, ptr_s, h.zero_u32});
        body.push_back(((uint32_t)(4u + h.load_mem_ops.size()) << 16) | 61u);
        body.push_back(h.ret_ty);
        body.push_back(val);
        body.push_back(ptr_e);
        for (uint32_t m : h.load_mem_ops) body.push_back(m);
        detail::emit(body, 169u, {h.ret_ty, res, valid, val, h.zero_ret});
        detail::emit(body, 254u, {res});
        replaced_fn_spans[h.start_idx + 3u] = {h.end_idx, std::move(body)};
        helpers_cached++;
    }

    if (next_id >= kMaxBound) return false;

    // 8. Emit rewritten SPIR-V stream!
    out.clear();
    out.reserve(words + new_types_vars.size() + new_fns.size() + 64u);
    out.insert(out.end(), code, code + 5u);
    out[3] = next_id;

    const uint32_t blkA_end = blocks[blkA].end;
    const uint32_t bypass_lbl = apply_half_z ? blocks[bypass_target_bpos].lbl : 0u;

    for (uint32_t i = 0; i < (uint32_t)insns.size(); i++) {
        const Insn& in = insns[i];

        // Splice new types/consts/Private vars + cache helpers right before first OpFunction
        if (i == first_fn_idx) {
            out.insert(out.end(), new_types_vars.begin(), new_types_vars.end());
            out.insert(out.end(), new_fns.begin(), new_fns.end());
        }

        // Append our 4 Private cache variables to OpEntryPoint interface list (SPIR-V 1.4+ requirement)
        if (i == entry_ep_idx) {
            if (code[1] >= 0x00010400u) {
                out.push_back((((uint32_t)in.wc + 4u) << 16) | 15u);
                for (uint32_t k = 1u; k < (uint32_t)in.wc; k++) out.push_back(code[in.off + k]);
                out.push_back(var_va0);
                out.push_back(var_pa0);
                out.push_back(var_va1);
                out.push_back(var_pa1);
            } else {
                out.insert(out.end(), code + in.off, code + in.off + in.wc);
            }
            continue;
        }

        // Strip OpName / OpMemberName / OpDecorate* targeting any removed SSA ID!
        if ((in.op == 5u || in.op == 6u || in.op == 71u || in.op == 72u || in.op == 332u || in.op == 5632u ||
             in.op == 5633u) &&
            in.wc >= 2u && removed_ids.count(arg(in, 0))) {
            continue;
        }

        // Replace rewritten PT helper function bodies in place
        if (auto it = replaced_fn_spans.find(i); it != replaced_fn_spans.end()) {
            out.insert(out.end(), it->second.second.begin(), it->second.second.end());
            i = it->second.first - 1u;   // next iteration emits OpFunctionEnd at `it->second.first`
            continue;
        }

        // Part B edits inside entry_fn
        if (apply_half_z && i > entry_start && i < entry_end) {
            // Replace blkA's SelectionMerge + BranchConditional with direct OpBranch %bypass_lbl
            if (i == blkA_end - 2u) {
                detail::emit(out, 249u, {bypass_lbl});
                i = blkA_end - 1u;
                continue;
            }
            if (!live_insn[i]) continue;

            // Sever any proven-dead Maxwell loop-entry Phi operand in %1184 -> u32(0)
            if (auto dp_it = dead_phi_edge.find(i); dp_it != dead_phi_edge.end()) {
                std::vector<uint32_t> ops(in.wc - 1u);
                for (uint32_t k = 0; k < (uint32_t)in.wc - 1u; k++) ops[k] = arg(in, k);
                ops[dp_it->second] = id_u32_zero_b;
                detail::emit_vec(out, 245u, ops);
                continue;
            }

            // Copy kept instruction, and right after iw_e1 (2nd even-Z write in blkA) emit the 2 odd-Z writes!
            out.insert(out.end(), code + in.off, code + in.off + in.wc);
            if (i == iw_e1.idx) {
                detail::emit(out, 80u, {v3u32_ty, id_odd_coord0, iw_e0.cx, iw_e0.cy, z_odd});
                detail::emit(out, 61u, {iw_e0.img_ty, id_odd_im0, iw_e0.img_var});
                detail::emit(out, 99u, {id_odd_im0, id_odd_coord0, iw_e0.val_id});
                detail::emit(out, 80u, {v3u32_ty, id_odd_coord1, iw_e1.cx, iw_e1.cy, z_odd});
                detail::emit(out, 61u, {iw_e1.img_ty, id_odd_im1, iw_e1.img_var});
                detail::emit(out, 99u, {id_odd_im1, id_odd_coord1, iw_e1.val_id});
            }
            continue;
        }

        out.insert(out.end(), code + in.off, code + in.off + in.wc);
    }

    if (report) {
        report->pt_helpers_cached = helpers_cached;
        report->dead_blocks_removed = dead_blocks_removed;
        report->dead_insns_removed = dead_insns_removed;
        report->dead_pt_calls_removed = dead_pt_calls_removed;
        report->dead_tex_samples_removed = dead_tex_samples_removed;
        report->page_cache_added = true;
        report->half_z_gi_applied = apply_half_z;
    }
    return true;
}

}   // namespace spirv_froxel_gi_opt
