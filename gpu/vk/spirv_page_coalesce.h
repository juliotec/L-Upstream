// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_SPIRV_PAGE_COALESCE) Generic all-stage 64-bit guest page-table walk coalescer over SPIR-V words.
//
// Translated compute, fragment, mesh-fallback, and vertex shaders that read structured guest-memory tables (such as global
// illumination probe blocks, scene material/light tables, or meshlet tables) through Eden's 43-instruction
// PhysicalStorageBuffer64 page-table load helpers frequently execute repeated 2-level software page-table walks against
// closely spaced offsets from the same base address. This pass recognizes Patterns A (uvec2 base + u64 imm), B (base +
// (root + K) * 16), and C (base_lo/base_hi + 32-bit offset with constant delta via OpIAddCarry), identifies groups of calls
// within a <= 2048-byte span dominated by an anchor call, translates the 2-page span once (reusing the first page when the
// span stays within one 4 KB page), and replaces each member call with a direct PhysicalStorageBuffer load at its original
// program point — plus single-base burst fast paths for exact 6-field probe bursts (within 84 bytes, e.g. ee77) and exact
// 5-field scene fragment bursts (within 72 bytes, e.g. 773f/9380/f28b/e3be) when no intervening store/barrier/call exists.
//
// Patterns B and C add K in 32 bits, so near the end of the range some members of a group wrap and the others don't. A
// member that wraps lies exactly 2^32 or 2^36 bytes below its place in the unwrapped span: a whole number of pages, so its
// offset in the page is the same. In a group whose offsets grow with K a read going up the span passes at most two borders,
// the page's and the wrap's, so three pages hold every member, and a member's page is the number of borders below it. The
// group's walk tests once whether any member wraps; only then does its loop, which else walks the second page of a span that
// crosses one, go on to the wrapped pages.
//
// Plain C++ over SPIR-V words, no Vulkan. Runs right before vkCreateShaderModule (vk_draw.cpp extern_guarded_shader_module)
// so cached program records and LONGSHOT_SHADER_STAMP stay untouched. gpu/vk/tests/program/spirv_page_coalesce.cpp tests it.
#pragma once

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <initializer_list>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_page_coalesce {

/// Tag XORed into longshot_module_ids.bin's stamp while RX_VK_SPIRV_PAGE_COALESCE is enabled, so module identifiers learned
/// from raw SPIR-V never bypass the rewrite on warm caches and disabling the switch never reuses coalesced module identifiers.
constexpr uint64_t kModuleIdsTag = 0x7067636f616c3034ull;   // ("pgcoal04")

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint32_t kMaxBound = 1u << 24;
constexpr size_t kMinWords = 64u;
constexpr size_t kMaxWords = 100000u;
constexpr size_t kDefaultMinWalks = 4u;
constexpr int64_t kMaxSpanBytes = 2048;

struct Report {
    uint32_t walks_eliminated = 0;
    uint32_t groups = 0;
    uint32_t probe6_groups = 0;
    uint32_t probe5_groups = 0;
    uint32_t total_walks = 0;
};

namespace detail {

using spirv_pass_common::Insn;
using spirv_pass_common::has_type_and_result;

inline bool blocks_probe6_hoist(uint16_t op, uint32_t callee_if_call,
                                const std::unordered_set<uint32_t>& pt_helper_ids) {
    if (op == 57u) return !pt_helper_ids.count(callee_if_call);   // OpFunctionCall to any non-read-helper
    if (op == 62u || op == 63u || op == 64u) return true;         // OpStore / OpCopyMemory / OpCopyMemorySized
    if (op == 99u) return true;                                   // OpImageWrite
    if (op == 224u || op == 225u) return true;                    // OpControlBarrier / OpMemoryBarrier
    if ((op >= 227u && op <= 242u) || op == 6035u || op == 6036u) return true;   // OpAtomic*
    return false;
}

inline void emit_op(std::vector<uint32_t>& dst, uint16_t op, std::initializer_list<uint32_t> ops) {
    dst.push_back(((uint32_t)(1u + ops.size()) << 16) | op);
    for (uint32_t w : ops) dst.push_back(w);
}

}   // namespace detail

/// Attempts to coalesce repeated 64-bit guest page-table load walks in `code[0..words)`.
/// Returns true and fills `out` when at least `min_walks` page-table walks are eliminated; otherwise returns false and leaves
/// `out` untouched (zero heap allocation on the fast-reject path).
inline bool coalesce(const uint32_t* code, size_t words, std::vector<uint32_t>& out,
                     size_t min_walks = kDefaultMinWalks, Report* rep = nullptr) {
    if (rep) *rep = {};
    if (!code || words < kMinWords || words > kMaxWords || code[0] != kMagic) return false;
    const uint32_t bound = code[3];
    if (bound < 4u || bound >= kMaxBound) return false;
    if (min_walks == 0u) min_walks = 1u;

    // Zero-allocation fast header check: require PhysicalStorageBufferAddresses (5347) and a single OpEntryPoint.
    bool has_psb = false;
    uint32_t entry_count = 0;
    size_t scan = 5u;
    while (scan < words) {
        const uint32_t wc = code[scan] >> 16;
        const uint16_t op = (uint16_t)(code[scan] & 0xFFFFu);
        if (wc == 0u || scan + wc > words) return false;
        if (op == 54u) break;   // OpFunction
        if (op == 17u && wc >= 2u && code[scan + 1u] == 5347u) has_psb = true;
        else if (op == 15u && wc >= 3u) entry_count++;
        scan += wc;
    }
    if (!has_psb || entry_count != 1u) return false;

    std::vector<detail::Insn> insns;
    insns.reserve(words / 4u);
    size_t pos = 5u;
    uint32_t first_fn_idx = UINT32_MAX;
    while (pos < words) {
        const uint32_t wc = code[pos] >> 16;
        const uint16_t op = (uint16_t)(code[pos] & 0xFFFFu);
        if (wc == 0u || pos + wc > words) return false;
        if (op == 54u && first_fn_idx == UINT32_MAX) first_fn_idx = (uint32_t)insns.size();
        insns.push_back({op, (uint16_t)wc, (uint32_t)pos});
        pos += wc;
    }
    if (first_fn_idx == UINT32_MAX) return false;

    auto arg = [&](const detail::Insn& in, uint32_t k) -> uint32_t { return code[in.off + 1u + k]; };

    std::unordered_map<uint32_t, uint64_t> const_vals;
    std::unordered_map<uint32_t, uint32_t> type_bytes;
    std::vector<uint32_t> id_type(bound + 1u, 0u);
    std::unordered_map<uint32_t, std::pair<uint32_t, uint32_t>> fn_ranges;
    uint32_t entry_fn = 0, cur_fn = 0, cur_fn_start = 0;
    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const detail::Insn& in = insns[idx];
        const uint32_t nargs = (uint32_t)in.wc - 1u;
        if (detail::has_type_and_result(in.op) && nargs >= 2u && arg(in, 1) < bound)
            id_type[arg(in, 1)] = arg(in, 0);
        if (in.op == 15u && nargs >= 2u) {
            entry_fn = arg(in, 1);
        } else if (in.op == 21u && in.wc >= 4u) {   // OpTypeInt
            const uint32_t width = arg(in, 1);
            if (width > 0u && (width % 8u) == 0u) type_bytes[arg(in, 0)] = width / 8u;
        } else if (in.op == 22u && in.wc >= 3u) {   // OpTypeFloat
            const uint32_t width = arg(in, 1);
            if (width > 0u && (width % 8u) == 0u) type_bytes[arg(in, 0)] = width / 8u;
        } else if (in.op == 23u && in.wc >= 4u) {   // OpTypeVector
            const auto it_e = type_bytes.find(arg(in, 1));
            const uint32_t cnt = arg(in, 2);
            if (it_e != type_bytes.end() && cnt > 0u && cnt <= 16u) type_bytes[arg(in, 0)] = it_e->second * cnt;
        } else if (in.op == 43u && nargs >= 3u) {
            uint64_t v = arg(in, 2);
            if (nargs >= 4u) v |= (uint64_t)arg(in, 3) << 32;
            const_vals[arg(in, 1)] = v;
        } else if (in.op == 54u && nargs >= 2u) {
            cur_fn = arg(in, 1), cur_fn_start = idx;
        } else if (in.op == 56u && cur_fn) {
            fn_ranges[cur_fn] = {cur_fn_start, idx};
            cur_fn = 0;
        }
    }
    if (!entry_fn || !fn_ranges.count(entry_fn)) return false;

    // 1. Identify Eden's 43-instruction straight-line guest page-table load helpers (both Inline and DontInline).
    struct PtHelper {
        uint32_t fn_id = 0, start_idx = 0, fn_ctrl = 1u;
        uint32_t ret_ty = 0, ret_bytes = 0, u64_ty = 0, u32_ty = 0, uvec2_ty = 0, bool_ty = 0;
        uint32_t pt_ptr_ty = 0, pt_var = 0, pt_field_const = 0;
        uint32_t const_0xfff = 0, zero_u32 = 0, zero_u64 = 0, zero_ret = 0;
        uint32_t ptr_struct_ty = 0, ptr_elem_ty = 0;
        std::vector<uint32_t> load_mem_ops;
    };
    std::unordered_map<uint32_t, PtHelper> pt_helpers;
    std::unordered_set<uint32_t> pt_helper_ids;
    uint32_t template_helper_id = 0;
    std::vector<uint32_t> fn_ids;
    fn_ids.reserve(fn_ranges.size());
    for (const auto& [fid, _] : fn_ranges) fn_ids.push_back(fid);
    std::sort(fn_ids.begin(), fn_ids.end());
    for (uint32_t fid : fn_ids) {
        const auto& rng = fn_ranges[fid];
        if (fid == entry_fn || rng.second - rng.first != 42u) continue;
        const uint32_t s = rng.first;
        if (insns[s + 0].op != 54u || insns[s + 1].op != 55u || insns[s + 2].op != 248u ||
            insns[s + 3].op != 65u || insns[s + 4].op != 61u || insns[s + 5].op != 124u ||
            insns[s + 6].op != 81u || insns[s + 7].op != 81u || insns[s + 23].op != 199u ||
            insns[s + 31].op != 61u || insns[s + 32].op != 171u || insns[s + 33].op != 167u ||
            insns[s + 36].op != 169u || insns[s + 37].op != 120u || insns[s + 38].op != 65u ||
            insns[s + 39].op != 61u || insns[s + 40].op != 169u || insns[s + 41].op != 254u ||
            insns[s + 42].op != 56u)
            continue;
        if (insns[s + 3].wc < 5u || insns[s + 4].wc < 4u || insns[s + 23].wc < 5u || insns[s + 31].wc < 4u ||
            insns[s + 32].wc < 5u || insns[s + 33].wc < 5u || insns[s + 37].wc < 4u || insns[s + 38].wc < 5u ||
            insns[s + 39].wc < 4u || insns[s + 40].wc < 6u || insns[s + 41].wc < 2u)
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
        PtHelper h{};
        h.fn_id = fid;
        h.start_idx = s;
        h.fn_ctrl = arg(insns[s + 0], 2);
        h.ret_ty = arg(insns[s + 0], 0);
        if (const auto it_tb = type_bytes.find(h.ret_ty); it_tb != type_bytes.end()) h.ret_bytes = it_tb->second;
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
        if (template_helper_id && !spirv_pass_common::page_walk_matches(insns, code, const_vals, pt_helpers[template_helper_id].start_idx, s))
            return false;
        pt_helpers[fid] = h;
        pt_helper_ids.insert(fid);
        if (!template_helper_id) template_helper_id = fid;
    }
    if (pt_helpers.empty() || !template_helper_id) return false;

    // 2. Scan entry_fn: collect SSA defs, CFG successors, and OpFunctionCalls to pt_helpers.
    const auto [entry_start, entry_end] = fn_ranges[entry_fn];
    std::vector<int32_t> def_idx(bound + 1u, -1);
    std::unordered_map<uint32_t, std::vector<uint32_t>> cfg_succ;
    struct CallSite {
        uint32_t idx = 0, blk = 0, res_id = 0, callee = 0, arg_id = 0;
        int64_t off = 0;
        uint32_t bk_kind = 0;
        uint32_t peel_root0 = 0, peel_root1 = 0;
        uint32_t peel_k0 = 0, peel_k1 = 0;
        uint32_t peel_limit = 0xFFFFFFFFu;
    };
    std::vector<CallSite> calls;
    uint32_t cur_blk = 0, entry_blk = 0;
    for (uint32_t idx = entry_start; idx <= entry_end; idx++) {
        const detail::Insn& in = insns[idx];
        const uint32_t nargs = (uint32_t)in.wc - 1u;
        if (in.op == 248u && nargs >= 1u) {
            cur_blk = arg(in, 0);
            if (!entry_blk) entry_blk = cur_blk;
            cfg_succ[cur_blk];
        } else if (in.op == 249u && nargs >= 1u) {
            cfg_succ[cur_blk].push_back(arg(in, 0));
        } else if (in.op == 250u && nargs >= 3u) {
            cfg_succ[cur_blk].push_back(arg(in, 1));
            cfg_succ[cur_blk].push_back(arg(in, 2));
        } else if (in.op == 251u && nargs >= 2u) {
            cfg_succ[cur_blk].push_back(arg(in, 1));
            if (nargs > 2u) {
                const uint32_t sel = arg(in, 0);
                const auto it_sb = sel < bound ? type_bytes.find(id_type[sel]) : type_bytes.end();
                if (it_sb == type_bytes.end() ||
                    (it_sb->second != 1u && it_sb->second != 2u && it_sb->second != 4u && it_sb->second != 8u))
                    return false;
                const uint32_t lit_words = it_sb->second == 8u ? 2u : 1u;
                const uint32_t step = lit_words + 1u;
                if ((nargs - 2u) % step != 0u) return false;
                for (uint32_t k = 2u + lit_words; k < nargs; k += step) cfg_succ[cur_blk].push_back(arg(in, k));
            }
        }
        if (detail::has_type_and_result(in.op) && nargs >= 2u && arg(in, 1) < bound) def_idx[arg(in, 1)] = (int32_t)idx;
        if (in.op == 57u && nargs == 4u && pt_helpers.count(arg(in, 2)))
            calls.push_back({idx, cur_blk, arg(in, 1), arg(in, 2), arg(in, 3), 0});
    }
    if (calls.size() < 2u || !entry_blk) return false;

    // Precompute blocks reachable from entry_blk so unreachable dead blocks never create bogus dominance edges.
    std::unordered_set<uint32_t> reachable;
    {
        std::vector<uint32_t> q;
        q.push_back(entry_blk);
        reachable.insert(entry_blk);
        for (size_t qi = 0; qi < q.size(); qi++) {
            const auto it = cfg_succ.find(q[qi]);
            if (it == cfg_succ.end()) continue;
            for (uint32_t v : it->second) {
                if (reachable.insert(v).second) q.push_back(v);
            }
        }
    }

    // 3. Canonicalize each reachable call's 64-bit guest address into (kind, a, b, c) + byte offset.
    struct BaseKey {
        uint32_t kind = 0, a = 0, b = 0, c = 0;
        bool operator==(const BaseKey& o) const { return kind == o.kind && a == o.a && b == o.b && c == o.c; }
    };
    struct BaseKeyHash {
        size_t operator()(const BaseKey& k) const {
            const uint64_t h = ((uint64_t)k.kind << 48) ^ ((uint64_t)k.a * 0x9e3779b97f4a7c15ull) ^
                               ((uint64_t)k.b * 0xbf58476d1ce4e5b9ull) ^ (uint64_t)k.c;
            return (size_t)(h ^ (h >> 29));
        }
    };
    auto def_of = [&](uint32_t id) -> const detail::Insn* {
        return (id < bound && def_idx[id] >= 0) ? &insns[(size_t)def_idx[id]] : nullptr;
    };
    auto is_const_eq = [&](uint32_t id, uint64_t v) -> bool {
        const auto it = const_vals.find(id);
        return it != const_vals.end() && it->second == v;
    };
    auto is_carry_of = [&](uint32_t ac_id, uint32_t cid) -> bool {
        const detail::Insn* dc = def_of(cid);
        if (!dc) return false;
        if (dc->op == 81u && dc->wc == 5u && arg(*dc, 2) == ac_id && arg(*dc, 3) == 1u) return true;
        if (dc->op == 169u && dc->wc == 6u && is_const_eq(arg(*dc, 3), 1ull) && is_const_eq(arg(*dc, 4), 0ull)) {
            const detail::Insn* dcond = def_of(arg(*dc, 2));
            if (dcond && dcond->op == 171u && dcond->wc == 5u) {   // OpINotEqual(Extract(ac, 1), 0)
                const uint32_t c0 = arg(*dcond, 2), c1 = arg(*dcond, 3);
                auto is_ex1 = [&](uint32_t x) {
                    const detail::Insn* de = def_of(x);
                    return de && de->op == 81u && de->wc == 5u && arg(*de, 2) == ac_id && arg(*de, 3) == 1u;
                };
                return (is_ex1(c0) && is_const_eq(c1, 0ull)) || (is_ex1(c1) && is_const_eq(c0, 0ull));
            }
        }
        return false;
    };
    // Strictly unsigned 32-bit matchers for Eden's XMAD high-word multiply-by-16 sequence (umul_hi(m0, 16) == m0 >> 28).
    auto bfe_u_src = [&](uint32_t id, uint64_t off, uint64_t cnt) -> uint32_t {
        const detail::Insn* d = def_of(id);
        if (d && d->op == 203u && d->wc == 6u && is_const_eq(arg(*d, 3), off) && is_const_eq(arg(*d, 4), cnt))
            return arg(*d, 2);
        return 0u;
    };
    auto is_bfe_u = [&](uint32_t id, uint32_t src, uint64_t off, uint64_t cnt) -> bool {
        return src != 0u && bfe_u_src(id, off, cnt) == src;
    };
    auto is_lo16_of = [&](uint32_t id, uint32_t src) -> bool {
        if (!src) return false;
        if (is_bfe_u(id, src, 0ull, 16ull)) return true;
        const detail::Insn* d = def_of(id);
        return d && d->op == 199u && d->wc == 5u &&
               ((arg(*d, 2) == src && is_const_eq(arg(*d, 3), 0xFFFFull)) ||
                (arg(*d, 3) == src && is_const_eq(arg(*d, 2), 0xFFFFull)));
    };
    auto hi16_src = [&](uint32_t id) -> uint32_t {
        if (const uint32_t s = bfe_u_src(id, 16ull, 16ull)) return s;
        const detail::Insn* d = def_of(id);
        if (d && d->op == 194u && d->wc == 5u && is_const_eq(arg(*d, 3), 16ull)) return arg(*d, 2);
        return 0u;
    };
    auto is_hi16_of = [&](uint32_t id, uint32_t src) -> bool {
        return src != 0u && hi16_src(id) == src;
    };
    auto mul16_src = [&](uint32_t id) -> uint32_t {
        const detail::Insn* d = def_of(id);
        if (!d || d->wc != 5u) return 0u;
        if (d->op == 132u) {
            if (is_const_eq(arg(*d, 3), 16ull)) return arg(*d, 2);
            if (is_const_eq(arg(*d, 2), 16ull)) return arg(*d, 3);
        } else if (d->op == 196u && is_const_eq(arg(*d, 3), 4ull)) {
            return arg(*d, 2);
        }
        return 0u;
    };
    auto is_xmad_mid = [&](uint32_t mid_id, uint32_t m0) -> bool {
        const detail::Insn* d = def_of(mid_id);
        if (!d || d->op != 128u || d->wc != 5u) return false;
        auto match_ab = [&](uint32_t a, uint32_t b) -> bool {
            const uint32_t a1 = mul16_src(a);
            if (!a1 || !is_hi16_of(a1, m0)) return false;
            const uint32_t p0 = hi16_src(b);
            if (!p0) return false;
            const uint32_t a0 = mul16_src(p0);
            return a0 != 0u && is_lo16_of(a0, m0);
        };
        const uint32_t op0 = arg(*d, 2), op1 = arg(*d, 3);
        return match_ab(op0, op1) || match_ab(op1, op0);
    };
    auto is_xmad_umulhi16 = [&](uint32_t hi_off, uint32_t m0) -> bool {
        auto is_4byte = [&](uint32_t id) -> bool {
            if (!id || id >= bound) return false;
            const auto it = type_bytes.find(id_type[id]);
            return it != type_bytes.end() && it->second == 4u;
        };
        if (!is_4byte(m0) || !is_4byte(hi_off)) return false;
        if (is_bfe_u(hi_off, m0, 28ull, 4ull)) return true;
        if (const uint32_t mid = hi16_src(hi_off); mid && is_xmad_mid(mid, m0)) return true;
        const detail::Insn* d = def_of(hi_off);
        if (d && d->op == 128u && d->wc == 5u) {
            auto match_xy = [&](uint32_t x, uint32_t y) -> bool {
                const uint32_t mid = hi16_src(y);
                if (!mid || !is_xmad_mid(mid, m0)) return false;
                if (is_const_eq(x, 0ull)) return true;
                const detail::Insn* dx = def_of(x);
                return dx && dx->op == 194u && dx->wc == 5u && is_const_eq(arg(*dx, 3), 16ull) &&
                       is_lo16_of(arg(*dx, 2), mid);
            };
            const uint32_t op0 = arg(*d, 2), op1 = arg(*d, 3);
            if (match_xy(op0, op1) || match_xy(op1, op0)) return true;
        }
        return false;
    };
    auto canonicalize = [&](CallSite& cs) -> BaseKey {
        cs.off = 0;
        cs.bk_kind = 0;
        cs.peel_root0 = 0;
        cs.peel_root1 = 0;
        cs.peel_k0 = 0;
        cs.peel_k1 = 0;
        cs.peel_limit = 0xFFFFFFFFu;
        const uint32_t arg_id = cs.arg_id;
        int64_t& off_out = cs.off;
        uint32_t a = arg_id;
        if (const detail::Insn* d = def_of(a); d && d->op == 128u && d->wc == 5u) {
            const uint32_t x = arg(*d, 2), y = arg(*d, 3);
            if (auto it = const_vals.find(y); it != const_vals.end() && it->second <= 4095ull) {
                off_out += (int64_t)it->second;
                a = x;
            } else if (auto it2 = const_vals.find(x); it2 != const_vals.end() && it2->second <= 4095ull) {
                off_out += (int64_t)it2->second;
                a = y;
            }
        }
        if (const detail::Insn* d = def_of(a); d && d->op == 124u && d->wc == 4u) a = arg(*d, 2);
        const detail::Insn* cc = def_of(a);
        if (!cc || cc->op != 80u || cc->wc != 5u) return {0, arg_id, 0, 0};
        const uint32_t lo = arg(*cc, 2), hi = arg(*cc, 3);
        const detail::Insn* dlo = def_of(lo);
        const detail::Insn* dhi = def_of(hi);
        // Pattern A: base_u64 = CompositeConstruct(Extract(v, 0), Extract(v, 1))
        if (dlo && dhi && dlo->op == 81u && dhi->op == 81u && dlo->wc == 5u && dhi->wc == 5u &&
            arg(*dlo, 2) == arg(*dhi, 2) && arg(*dlo, 3) == 0u && arg(*dhi, 3) == 1u) {
            cs.bk_kind = 1u;
            return {1, arg(*dlo, 2), 0, 0};
        }
        // Pattern B: base_u64 + ((root + K) * 16), where lo = Extract(IAddCarry(mul, base_lo), 0)
        // and hi = (disp_hi + base_hi) + carry, with base_lo/base_hi from the same uvec2.
        if (dlo && dlo->op == 81u && dlo->wc == 5u && arg(*dlo, 3) == 0u) {
            const uint32_t ac_id = arg(*dlo, 2);
            const detail::Insn* ac = def_of(ac_id);
            if (ac && ac->op == 149u && ac->wc == 5u) {
                const uint32_t p0 = arg(*ac, 2), p1 = arg(*ac, 3);
                const uint32_t pairs[2][2] = {{p0, p1}, {p1, p0}};
                for (const auto& pr : pairs) {
                    const uint32_t disp = pr[0], blo = pr[1];
                    const detail::Insn* dmul = def_of(disp);
                    if (!dmul || dmul->op != 132u || dmul->wc != 5u) continue;
                    const uint32_t m0 = arg(*dmul, 2), m1 = arg(*dmul, 3);
                    const auto it_stride = const_vals.find(m1);
                    if (it_stride == const_vals.end() || it_stride->second != 0x10ull) continue;
                    const detail::Insn* dblo = def_of(blo);
                    if (!dblo || dblo->op != 81u || dblo->wc != 5u || arg(*dblo, 3) != 0u) continue;
                    const uint32_t base_vec = arg(*dblo, 2);
                    bool hi_matches = false;
                    uint32_t hi_off = 0u;
                    if (dhi && dhi->op == 128u && dhi->wc == 5u) {
                        for (uint32_t k = 2u; k <= 3u && !hi_matches; k++) {
                            if (!is_carry_of(ac_id, arg(*dhi, 5u - k))) continue;
                            const detail::Insn* dh2 = def_of(arg(*dhi, k));
                            if (dh2 && dh2->op == 128u && dh2->wc == 5u) {
                                for (uint32_t j = 2u; j <= 3u; j++) {
                                    const detail::Insn* dbhi = def_of(arg(*dh2, j));
                                    if (dbhi && dbhi->op == 81u && dbhi->wc == 5u &&
                                        arg(*dbhi, 2) == base_vec && arg(*dbhi, 3) == 1u) {
                                        const uint32_t cand_hi_off = arg(*dh2, 5u - j);
                                        if (cand_hi_off != 0u) {
                                            hi_off = cand_hi_off;
                                            hi_matches = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if (!hi_matches) continue;
                    uint32_t hi_kind = 2u;
                    if (!hi_off || is_const_eq(hi_off, 0ull)) {
                        hi_kind = 0u;
                    } else if (const detail::Insn* dho = def_of(hi_off)) {
                        if (dho->op == 194u && dho->wc == 5u &&
                            arg(*dho, 2) == m0 && is_const_eq(arg(*dho, 3), 28ull)) {
                            hi_kind = 1u;
                        } else if (dho->op == 81u && dho->wc == 5u && arg(*dho, 3) == 1u) {
                            const detail::Insn* dum = def_of(arg(*dho, 2));
                            if (dum && dum->op == 151u && dum->wc == 5u &&
                                ((arg(*dum, 2) == m0 && is_const_eq(arg(*dum, 3), 16ull)) ||
                                 (arg(*dum, 3) == m0 && is_const_eq(arg(*dum, 2), 16ull)))) {
                                hi_kind = 1u;
                            }
                        }
                        if (hi_kind == 2u && is_xmad_umulhi16(hi_off, m0)) hi_kind = 1u;
                    }
                    if (hi_kind == 2u) {
                        cs.bk_kind = 5u;
                        return {5u, blo, m0, hi_off};
                    }
                    const uint32_t bk_kind = (hi_kind == 0u) ? 2u : 4u;
                    cs.bk_kind = bk_kind;
                    cs.peel_limit = (hi_kind == 0u) ? 0x0FFFFFFFu : 0xFFFFFFFFu;
                    const detail::Insn* dadd = def_of(m0);
                    if (dadd && dadd->op == 128u && dadd->wc == 5u) {
                        const uint32_t r0 = arg(*dadd, 2), r1 = arg(*dadd, 3);
                        if (auto ik = const_vals.find(r1); ik != const_vals.end() && ik->second <= 64ull) {
                            off_out += (int64_t)(ik->second * 16ull);
                            cs.peel_root0 = r0;
                            cs.peel_k0 = (uint32_t)ik->second;
                            return {bk_kind, blo, r0, 0u};
                        }
                        if (auto ik2 = const_vals.find(r0); ik2 != const_vals.end() && ik2->second <= 64ull) {
                            off_out += (int64_t)(ik2->second * 16ull);
                            cs.peel_root0 = r1;
                            cs.peel_k0 = (uint32_t)ik2->second;
                            return {bk_kind, blo, r1, 0u};
                        }
                    }
                    cs.peel_root0 = m0;
                    cs.peel_k0 = 0u;
                    return {bk_kind, blo, m0, 0u};
                }
            }
        }
        // Pattern C: 64-bit base + 32-bit offset with constant delta (scene fragment / vertex PSB table reads):
        //   lo = Extract(IAddCarry(base_lo, off_u32), 0)
        //   hi = IAdd(base_hi, Extract(ac, 1))  OR  IAdd(base_hi, Select(INotEqual(Extract(ac, 1), 0), 1, 0))
        //   off_u32 = root  OR  IAdd(root, K) with K <= 4095
        if (dlo && dlo->op == 81u && dlo->wc == 5u && arg(*dlo, 3) == 0u && dhi && dhi->op == 128u && dhi->wc == 5u) {
            const uint32_t ac_id = arg(*dlo, 2);
            const detail::Insn* ac = def_of(ac_id);
            if (ac && ac->op == 149u && ac->wc == 5u) {
                uint32_t base_hi = 0;
                if (is_carry_of(ac_id, arg(*dhi, 3))) base_hi = arg(*dhi, 2);
                else if (is_carry_of(ac_id, arg(*dhi, 2))) base_hi = arg(*dhi, 3);
                if (base_hi) {
                    const uint32_t p0 = arg(*ac, 2), p1 = arg(*ac, 3);
                    auto split_add = [&](uint32_t id, uint32_t& root, int64_t& k) {
                        root = id;
                        k = 0;
                        if (const detail::Insn* da = def_of(id); da && da->op == 128u && da->wc == 5u) {
                            const uint32_t x = arg(*da, 2), y = arg(*da, 3);
                            if (auto it = const_vals.find(y); it != const_vals.end() && it->second <= 4095ull) {
                                root = x;
                                k = (int64_t)it->second;
                            } else if (auto it2 = const_vals.find(x); it2 != const_vals.end() && it2->second <= 4095ull) {
                                root = y;
                                k = (int64_t)it2->second;
                            }
                        }
                    };
                    uint32_t r0 = 0, r1 = 0;
                    int64_t k0 = 0, k1 = 0;
                    split_add(p0, r0, k0);
                    split_add(p1, r1, k1);
                    if (k0 + k1 <= 4095) {
                        if (r0 > r1 || (r0 == r1 && k0 > k1)) {
                            std::swap(r0, r1);
                            std::swap(k0, k1);
                        }
                        off_out += k0 + k1;
                        cs.bk_kind = 3u;
                        cs.peel_root0 = r0;
                        cs.peel_k0 = (uint32_t)k0;
                        cs.peel_root1 = r1;
                        cs.peel_k1 = (uint32_t)k1;
                        cs.peel_limit = 0xFFFFFFFFu;
                        return {3u, base_hi, r0, r1};
                    }
                }
            }
        }
        return {0, arg_id, 0, 0};
    };

    std::unordered_map<BaseKey, std::vector<size_t>, BaseKeyHash> raw_groups;
    for (size_t ci = 0; ci < calls.size(); ci++) {
        if (!reachable.count(calls[ci].blk)) continue;
        const BaseKey bk = canonicalize(calls[ci]);
        if (bk.kind != 0u) raw_groups[bk].push_back(ci);
    }

    // 4. Dominance check & split into valid coalesced groups (max_delta <= kMaxSpanBytes).
    auto dominates = [&](uint32_t dom, uint32_t target) -> bool {
        if (!reachable.count(dom) || !reachable.count(target)) return false;
        if (dom == target || dom == entry_blk) return true;
        std::unordered_set<uint32_t> vis;
        std::vector<uint32_t> q;
        q.push_back(entry_blk);
        vis.insert(entry_blk);
        for (size_t qi = 0; qi < q.size(); qi++) {
            const uint32_t u = q[qi];
            if (u == target) return false;
            const auto it = cfg_succ.find(u);
            if (it == cfg_succ.end()) continue;
            for (uint32_t v : it->second) {
                if (v == dom || !vis.insert(v).second) continue;
                q.push_back(v);
            }
        }
        return true;
    };

    enum class BurstKind : uint8_t { None = 0, Probe6 = 1, Probe5 = 2 };
    struct CoalGroup {
        size_t anchor_ci = 0;
        int64_t min_off = 0, max_delta = 0;
        uint32_t span_id = 0, min_addr_id = 0;
        BurstKind burst = BurstKind::None;
        std::vector<size_t> members;
        // The one 32-bit sum (root + K) that may wrap for some members (0: none). It wraps where root > wrap_limit - K and
        // then puts the member wrap_bytes lower.
        uint32_t wrap_root = 0, wrap_limit = 0, wrap_max_k = 0;
        bool wrap_use_k1 = false;
        uint64_t wrap_bytes = 0;
        uint32_t root_cast_id = 0, root_id = 0, xlate_fn = 0;
        uint32_t burst_max_root[6] = {};
    };
    std::vector<CoalGroup> groups;
    std::unordered_map<uint32_t, size_t> call_idx_to_group;
    std::unordered_map<uint32_t, uint32_t> call_idx_to_delta;
    std::unordered_map<uint32_t, uint32_t> call_idx_to_burst_slot;
    std::unordered_map<uint32_t, uint32_t> call_idx_to_max_root;
    std::unordered_set<uint32_t> used_callees, wrap_callees;
    size_t walks_eliminated = 0;

    static constexpr uint32_t kP6Deltas[6] = {0u, 4u, 32u, 48u, 64u, 68u};
    static constexpr bool kP6IsVec4[6] = {false, true, false, false, false, true};
    static constexpr uint32_t kP6FastLimit = 4013u;   // 4096 - (68 + 16 - 1)

    static constexpr uint32_t kP5Deltas[5] = {0u, 16u, 32u, 48u, 68u};
    static constexpr bool kP5IsVec4[5] = {true, true, true, true, false};
    static constexpr uint32_t kP5FastLimit = 4025u;   // 4096 - (68 + 4 - 1)

    uint32_t p6_u32_callee = 0, p6_uvec4_callee = 0;
    uint32_t p5_u32_callee = 0, p5_uvec4_callee = 0;
    size_t p6_groups = 0, p5_groups = 0;
    bool p6_any_wrap = false, p5_any_wrap = false;

    const PtHelper& tmpl = pt_helpers[template_helper_id];

    auto is_4byte_val = [&](uint32_t id) -> bool {
        if (!id || id >= bound) return false;
        const uint32_t ty = id_type[id];
        if (ty == tmpl.u32_ty) return true;
        const auto it_tb = type_bytes.find(ty);
        return it_tb != type_bytes.end() && it_tb->second == 4u;
    };

    // The largest root for which this member's own sum does not wrap.
    auto member_max_root = [&](const CoalGroup& g, const CallSite& cs) -> uint32_t {
        return g.wrap_limit - (g.wrap_use_k1 ? cs.peel_k1 : cs.peel_k0);
    };

    auto static_u32_max = [&](auto&& self, uint32_t id, int depth) -> uint32_t {
        if (depth > 4 || id >= bound) return 0xFFFFFFFFu;
        const auto it_tb = type_bytes.find(id_type[id]);
        if (it_tb == type_bytes.end() || it_tb->second != 4u) return 0xFFFFFFFFu;
        if (const auto it = const_vals.find(id); it != const_vals.end())
            return (it->second <= 0xFFFFFFFFull) ? (uint32_t)it->second : 0xFFFFFFFFu;
        const detail::Insn* d = def_of(id);
        if (!d) return 0xFFFFFFFFu;
        if (d->op == 199u && d->wc == 5u)   // OpBitwiseAnd
            return std::min(self(self, arg(*d, 2), depth + 1), self(self, arg(*d, 3), depth + 1));
        if (d->op == 194u && d->wc == 5u) {   // OpShiftRightLogical
            const auto it_s = const_vals.find(arg(*d, 3));
            if (it_s != const_vals.end() && it_s->second > 0ull && it_s->second < 32ull)
                return self(self, arg(*d, 2), depth + 1) >> (uint32_t)it_s->second;
        }
        if (d->op == 203u && d->wc == 6u) {   // OpBitFieldUExtract
            const auto it_c = const_vals.find(arg(*d, 4));
            if (it_c != const_vals.end()) {
                if (it_c->second == 0ull) return 0u;
                if (it_c->second < 32ull) return (1u << (uint32_t)it_c->second) - 1u;
            }
        }
        if (d->op == 134u && d->wc == 5u) {   // OpUDiv
            const auto it_d = const_vals.find(arg(*d, 3));
            if (it_d != const_vals.end() && it_d->second > 0ull && it_d->second <= 0xFFFFFFFFull)
                return self(self, arg(*d, 2), depth + 1) / (uint32_t)it_d->second;
        }
        if (d->op == 137u && d->wc == 5u) {   // OpUMod
            const auto it_m = const_vals.find(arg(*d, 3));
            if (it_m != const_vals.end() && it_m->second > 0ull && it_m->second <= 0xFFFFFFFFull)
                return (uint32_t)it_m->second - 1u;
        }
        if (d->op == 83u && d->wc == 4u)   // OpCopyObject
            return self(self, arg(*d, 2), depth + 1);
        return 0xFFFFFFFFu;
    };

    auto match_burst = [&](CoalGroup& g, const CallSite& anchor, uint32_t last_idx, size_t n_slots,
                           const uint32_t* deltas, const bool* is_vec4, uint32_t& u32_callee, uint32_t& v4_callee) -> bool {
        if (g.members.size() != n_slots || g.max_delta != (int64_t)deltas[n_slots - 1u]) return false;
        for (uint32_t scan_i = anchor.idx + 1u; scan_i < last_idx; scan_i++) {
            const detail::Insn& mid = insns[scan_i];
            const uint32_t callee_id = (mid.op == 57u && mid.wc >= 4u) ? arg(mid, 2) : 0u;
            if (detail::blocks_probe6_hoist(mid.op, callee_id, pt_helper_ids)) return false;
        }
        uint32_t slot_ci[6] = {UINT32_MAX, UINT32_MAX, UINT32_MAX, UINT32_MAX, UINT32_MAX, UINT32_MAX};
        uint32_t u32_c = 0, v4_c = 0;
        for (size_t ci : g.members) {
            const uint32_t d = (uint32_t)(calls[ci].off - g.min_off);
            int slot = -1;
            for (size_t s = 0; s < n_slots; s++) {
                if (deltas[s] == d) {
                    slot = (int)s;
                    break;
                }
            }
            if (slot < 0 || slot_ci[slot] != UINT32_MAX) return false;
            slot_ci[slot] = (uint32_t)ci;
            if (is_vec4[slot]) {
                if (!v4_c) v4_c = calls[ci].callee;
                else if (v4_c != calls[ci].callee) return false;
            } else {
                if (!u32_c) u32_c = calls[ci].callee;
                else if (u32_c != calls[ci].callee) return false;
            }
        }
        if (!u32_c || !v4_c || u32_c == v4_c) return false;
        if (pt_helpers[u32_c].ret_bytes != 4u || pt_helpers[v4_c].ret_bytes != 16u) return false;
        if (u32_callee && (u32_callee != u32_c || v4_callee != v4_c)) return false;
        u32_callee = u32_c;
        v4_callee = v4_c;
        for (size_t s = 0; s < n_slots; s++) {
            call_idx_to_burst_slot[calls[slot_ci[s]].idx] = (uint32_t)s;
            if (g.wrap_root) g.burst_max_root[s] = member_max_root(g, calls[slot_ci[s]]);
        }
        return true;
    };

    for (auto& [bk, cis] : raw_groups) {
        if (cis.size() < 2u) continue;
        std::vector<uint8_t> taken(cis.size(), 0);
        for (size_t a = 0; a < cis.size(); a++) {
            if (taken[a]) continue;
            const CallSite& anchor = calls[cis[a]];
            std::vector<size_t> mem;
            mem.push_back(cis[a]);
            taken[a] = 1;
            int64_t min_o = anchor.off, max_o = anchor.off;
            for (size_t b = a + 1u; b < cis.size(); b++) {
                if (taken[b]) continue;
                const CallSite& cand = calls[cis[b]];
                const int64_t nmin = std::min(min_o, cand.off);
                const int64_t nmax = std::max(max_o, cand.off);
                if (nmax - nmin > kMaxSpanBytes) continue;
                if (!dominates(anchor.blk, cand.blk)) continue;
                mem.push_back(cis[b]);
                taken[b] = 1;
                min_o = nmin, max_o = nmax;
            }
            if (mem.size() < 2u) continue;
            CoalGroup g{};
            g.anchor_ci = cis[a];
            g.min_off = min_o;
            g.max_delta = max_o - min_o;
            g.members = std::move(mem);
            const uint32_t root0 = anchor.peel_root0;
            const uint32_t root1 = anchor.peel_root1;
            const uint32_t limit = anchor.peel_limit;
            uint32_t min_k0 = anchor.peel_k0, max_k0 = min_k0;
            uint32_t min_k1 = anchor.peel_k1, max_k1 = min_k1;
            for (size_t ci : g.members) {
                min_k0 = std::min(min_k0, calls[ci].peel_k0);
                max_k0 = std::max(max_k0, calls[ci].peel_k0);
                min_k1 = std::min(min_k1, calls[ci].peel_k1);
                max_k1 = std::max(max_k1, calls[ci].peel_k1);
            }
            // Members differ only by their Ks, so a sum whose K is the same for all of them wraps for all or none.
            auto may_wrap = [&](uint32_t root, uint32_t min_k, uint32_t max_k) {
                return root && min_k < max_k && static_u32_max(static_u32_max, root, 0) > limit - max_k;
            };
            const bool wrap0 = may_wrap(root0, min_k0, max_k0), wrap1 = may_wrap(root1, min_k1, max_k1);
            if (wrap0 && wrap1) continue;   // (two sums that wrap apart: seen in no program)
            if (wrap0 || wrap1) {
                g.wrap_root = wrap1 ? root1 : root0;
                if (!is_4byte_val(g.wrap_root)) continue;
                g.wrap_use_k1 = wrap1;
                g.wrap_max_k = wrap1 ? max_k1 : max_k0;
                auto k_of = [&](size_t ci) { return wrap1 ? calls[ci].peel_k1 : calls[ci].peel_k0; };
                bool in_order = true;
                for (size_t x : g.members)
                    for (size_t y : g.members) in_order = in_order && !(k_of(x) < k_of(y) && calls[x].off > calls[y].off);
                if (!in_order) continue;   // (seen in no program)
                g.wrap_limit = limit;
                g.wrap_bytes = (anchor.bk_kind == 4u) ? 1ull << 36 : 1ull << 32;   // (4: all bits of (root + K) * 16)
            }
            const size_t gid = groups.size();
            bool same_blk = true;
            uint32_t last_idx = anchor.idx;
            for (size_t ci : g.members) {
                call_idx_to_group[calls[ci].idx] = gid;
                call_idx_to_delta[calls[ci].idx] = (uint32_t)(calls[ci].off - min_o);
                if (g.wrap_root) call_idx_to_max_root[calls[ci].idx] = member_max_root(g, calls[ci]);
                (g.wrap_root ? wrap_callees : used_callees).insert(calls[ci].callee);
                if (calls[ci].blk != anchor.blk) same_blk = false;
                if (calls[ci].idx > last_idx) last_idx = calls[ci].idx;
            }
            if (same_blk) {
                if (match_burst(g, anchor, last_idx, 6u, kP6Deltas, kP6IsVec4, p6_u32_callee, p6_uvec4_callee)) {
                    g.burst = BurstKind::Probe6;
                    p6_groups++;
                    if (g.wrap_root) p6_any_wrap = true;
                } else if (match_burst(g, anchor, last_idx, 5u, kP5Deltas, kP5IsVec4, p5_u32_callee, p5_uvec4_callee)) {
                    g.burst = BurstKind::Probe5;
                    p5_groups++;
                    if (g.wrap_root) p5_any_wrap = true;
                }
            }
            walks_eliminated += g.members.size() - 1u;
            groups.push_back(std::move(g));
        }
    }
    if (walks_eliminated < min_walks) return false;
    // A burst function shared by groups that may wrap and groups that can't reads as the first kind.
    if (p6_any_wrap) wrap_callees.insert({p6_u32_callee, p6_uvec4_callee});
    if (p5_any_wrap) wrap_callees.insert({p5_u32_callee, p5_uvec4_callee});

    // 5. Allocate IDs and emit new types/constants and helper functions.
    uint32_t next_id = bound;
    auto alloc = [&]() { return next_id++; };

    std::vector<uint32_t> new_types_consts;
    const uint32_t ty_span = alloc();
    detail::emit_op(new_types_consts, 30u, {ty_span, tmpl.u64_ty, tmpl.u64_ty, tmpl.u32_ty});   // { u64 p0, p1; u32 off0; }
    const uint32_t ty_fn_xlate_page = alloc();
    detail::emit_op(new_types_consts, 33u, {ty_fn_xlate_page, tmpl.u64_ty, tmpl.u64_ty});
    const uint32_t ty_fn_xlate_span = alloc();
    detail::emit_op(new_types_consts, 33u, {ty_fn_xlate_span, ty_span, tmpl.u64_ty, tmpl.u32_ty});

    std::unordered_map<uint32_t, uint32_t> ty_fn_read_for;
    std::unordered_map<uint32_t, uint32_t> fn_read_for;
    for (uint32_t cid : used_callees) {
        const uint32_t tf = alloc();
        detail::emit_op(new_types_consts, 33u, {tf, pt_helpers[cid].ret_ty, ty_span, tmpl.u32_ty});
        ty_fn_read_for[cid] = tf;
        fn_read_for[cid] = alloc();
    }
    std::unordered_map<uint32_t, uint32_t> ty_fn_read_wrap_for;
    std::unordered_map<uint32_t, uint32_t> fn_read_wrap_for;

    bool any_wrap = false;
    for (const CoalGroup& g : groups) any_wrap = any_wrap || g.wrap_root != 0u;
    uint32_t ty_wspan = 0, ty_fn_rest = 0, ty_fn_wspan = 0, c_undef64 = 0;
    if (any_wrap) {
        ty_wspan = alloc();   // { u64 page with no, one and two borders below; u32 off0; }
        detail::emit_op(new_types_consts, 30u, {ty_wspan, tmpl.u64_ty, tmpl.u64_ty, tmpl.u64_ty, tmpl.u32_ty});
        ty_fn_rest = alloc();
        detail::emit_op(new_types_consts, 33u,
                        {ty_fn_rest, ty_wspan, tmpl.u64_ty, tmpl.u64_ty, tmpl.u32_ty, tmpl.bool_ty, tmpl.u64_ty,
                         tmpl.bool_ty, tmpl.bool_ty});
        ty_fn_wspan = alloc();
        detail::emit_op(new_types_consts, 33u, {ty_fn_wspan, ty_wspan, tmpl.u64_ty, tmpl.u32_ty});
        for (uint32_t cid : wrap_callees) {
            const uint32_t tf = alloc();
            detail::emit_op(new_types_consts, 33u,
                            {tf, pt_helpers[cid].ret_ty, ty_wspan, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty});
            ty_fn_read_wrap_for[cid] = tf;
            fn_read_wrap_for[cid] = alloc();
        }
        c_undef64 = alloc();
        detail::emit_op(new_types_consts, 1u, {tmpl.u64_ty, c_undef64});   // (pages no read picks)
    }

    uint32_t ty_probe6 = 0, ty_fn_probe6 = 0, fn_probe6 = 0;
    if (p6_groups > 0u) {
        const uint32_t t32 = pt_helpers[p6_u32_callee].ret_ty;
        const uint32_t tv4 = pt_helpers[p6_uvec4_callee].ret_ty;
        ty_probe6 = alloc();
        detail::emit_op(new_types_consts, 30u, {ty_probe6, t32, tv4, t32, t32, t32, tv4});
        ty_fn_probe6 = alloc();
        if (p6_any_wrap) {
            detail::emit_op(new_types_consts, 33u,
                            {ty_fn_probe6, ty_probe6, tmpl.u64_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u64_ty,
                             tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty});
        } else {
            detail::emit_op(new_types_consts, 33u, {ty_fn_probe6, ty_probe6, tmpl.u64_ty});
        }
        fn_probe6 = alloc();
    }
    uint32_t ty_probe5 = 0, ty_fn_probe5 = 0, fn_probe5 = 0;
    if (p5_groups > 0u) {
        const uint32_t t32 = pt_helpers[p5_u32_callee].ret_ty;
        const uint32_t tv4 = pt_helpers[p5_uvec4_callee].ret_ty;
        ty_probe5 = alloc();
        detail::emit_op(new_types_consts, 30u, {ty_probe5, tv4, tv4, tv4, tv4, t32});
        ty_fn_probe5 = alloc();
        if (p5_any_wrap) {
            detail::emit_op(new_types_consts, 33u,
                            {ty_fn_probe5, ty_probe5, tmpl.u64_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u64_ty,
                             tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty, tmpl.u32_ty});
        } else {
            detail::emit_op(new_types_consts, 33u, {ty_fn_probe5, ty_probe5, tmpl.u64_ty});
        }
        fn_probe5 = alloc();
    }

    std::unordered_map<uint32_t, uint32_t> u32_const_id;
    std::unordered_map<uint64_t, uint32_t> u64_const_id;
    auto get_u32_const = [&](uint32_t v) -> uint32_t {
        auto [it, ins] = u32_const_id.emplace(v, 0u);
        if (ins) {
            it->second = alloc();
            detail::emit_op(new_types_consts, 43u, {tmpl.u32_ty, it->second, v});
        }
        return it->second;
    };
    auto get_u64_const = [&](uint64_t v) -> uint32_t {
        auto [it, ins] = u64_const_id.emplace(v, 0u);
        if (ins) {
            it->second = alloc();
            detail::emit_op(new_types_consts, 43u,
                            {tmpl.u64_ty, it->second, (uint32_t)(v & 0xFFFFFFFFull), (uint32_t)(v >> 32)});
        }
        return it->second;
    };

    const uint32_t c_4096_u32 = get_u32_const(4096u);
    const uint32_t c_4096_u64 = get_u64_const(4096ull);
    const uint32_t c_0_u32 = any_wrap ? get_u32_const(0u) : 0u;
    const uint32_t c_1_u32 = any_wrap ? get_u32_const(1u) : 0u;
    const uint32_t c_2_u32 = any_wrap ? get_u32_const(2u) : 0u;
    const uint32_t c_3_u32 = any_wrap ? get_u32_const(3u) : 0u;
    uint32_t c_p6_limit = 0, c_p5_limit = 0;
    if (p6_groups > 0u) {
        c_p6_limit = get_u32_const(kP6FastLimit);
        for (uint32_t d : kP6Deltas) {
            (void)get_u32_const(d);
            if (d) (void)get_u64_const((uint64_t)d);
        }
    }
    if (p5_groups > 0u) {
        c_p5_limit = get_u32_const(kP5FastLimit);
        for (uint32_t d : kP5Deltas) {
            (void)get_u32_const(d);
            if (d) (void)get_u64_const((uint64_t)d);
        }
    }
    for (CoalGroup& g : groups) {
        g.span_id = alloc();
        const CallSite& anchor = calls[g.anchor_ci];
        if (anchor.off > g.min_off) {
            g.min_addr_id = alloc();
            (void)get_u64_const((uint64_t)(-(int64_t)(anchor.off - g.min_off)));
        }
        (void)get_u32_const((uint32_t)g.max_delta);
        if (g.wrap_root) {
            if (id_type[g.wrap_root] != tmpl.u32_ty) g.root_cast_id = alloc();
            const bool masked = g.wrap_limit != 0xFFFFFFFFu;
            g.root_id = masked ? alloc() : g.root_cast_id ? g.root_cast_id : g.wrap_root;
            if (masked) (void)get_u32_const(g.wrap_limit);
            (void)get_u32_const(g.wrap_limit - g.wrap_max_k);
            (void)get_u64_const(g.wrap_bytes);
            for (size_t s = 0; s < 6u; s++) (void)get_u32_const(g.burst_max_root[s]);
        }
        for (size_t ci : g.members) {
            (void)get_u32_const((uint32_t)(calls[ci].off - g.min_off));
            if (g.wrap_root) (void)get_u32_const(call_idx_to_max_root[calls[ci].idx]);
        }
    }

    // Build new helper functions: fn_xlate_page, fn_xlate_span, the wrap helpers, fn_read_<callee>, and fn_probe6/5.
    std::vector<uint32_t> new_fns;
    const uint32_t fn_xlate_page = alloc();
    {
        std::unordered_map<uint32_t, uint32_t> remap;
        const uint32_t s = tmpl.start_idx;
        const uint32_t p_addr = alloc(), lbl0 = alloc();
        remap[arg(insns[s + 1], 1)] = p_addr;
        remap[arg(insns[s + 2], 0)] = lbl0;
        for (uint32_t k = 3u; k <= 33u; k++) remap[arg(insns[s + k], 1)] = alloc();
        detail::emit_op(new_fns, 54u, {tmpl.u64_ty, fn_xlate_page, tmpl.fn_ctrl, ty_fn_xlate_page});
        detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_addr});
        detail::emit_op(new_fns, 248u, {lbl0});
        for (uint32_t k = 3u; k <= 33u; k++) {
            const detail::Insn& in = insns[s + k];
            new_fns.push_back(code[in.off]);
            new_fns.push_back(arg(in, 0));
            new_fns.push_back(remap[arg(in, 1)]);
            const uint32_t nargs = (uint32_t)in.wc - 1u;
            const uint32_t id_hi = (in.op == 81u || in.op == 61u) ? std::min(nargs, 3u) : nargs;
            for (uint32_t j = 2u; j < nargs; j++) {
                uint32_t w = arg(in, j);
                if (j < id_hi) {
                    const auto it = remap.find(w);
                    if (it != remap.end()) w = it->second;
                }
                new_fns.push_back(w);
            }
        }
        const uint32_t phys_raw = remap[arg(insns[s + 31], 1)];
        const uint32_t valid_id = remap[arg(insns[s + 33], 1)];
        const uint32_t res_id = alloc();
        detail::emit_op(new_fns, 169u, {tmpl.u64_ty, res_id, valid_id, phys_raw, tmpl.zero_u64});
        detail::emit_op(new_fns, 254u, {res_id});
        detail::emit_op(new_fns, 56u, {});
    }

    const uint32_t fn_xlate_span = alloc();
    {
        const uint32_t p_addr = alloc(), p_maxd = alloc();
        const uint32_t lbl_ent = alloc(), lbl_slow = alloc(), lbl_merge = alloc();
        const uint32_t p0 = alloc(), bc = alloc(), lo = alloc(), off0 = alloc();
        const uint32_t end_off = alloc(), crosses = alloc();
        const uint32_t addr1 = alloc(), p1_slow = alloc(), p1 = alloc(), ret = alloc();
        detail::emit_op(new_fns, 54u, {ty_span, fn_xlate_span, tmpl.fn_ctrl, ty_fn_xlate_span});
        detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_addr});
        detail::emit_op(new_fns, 55u, {tmpl.u32_ty, p_maxd});
        detail::emit_op(new_fns, 248u, {lbl_ent});
        detail::emit_op(new_fns, 57u, {tmpl.u64_ty, p0, fn_xlate_page, p_addr});
        detail::emit_op(new_fns, 124u, {tmpl.uvec2_ty, bc, p_addr});
        detail::emit_op(new_fns, 81u, {tmpl.u32_ty, lo, bc, 0u});
        detail::emit_op(new_fns, 199u, {tmpl.u32_ty, off0, lo, tmpl.const_0xfff});
        detail::emit_op(new_fns, 128u, {tmpl.u32_ty, end_off, off0, p_maxd});
        detail::emit_op(new_fns, 174u, {tmpl.bool_ty, crosses, end_off, c_4096_u32});
        detail::emit_op(new_fns, 247u, {lbl_merge, 0u});
        detail::emit_op(new_fns, 250u, {crosses, lbl_slow, lbl_merge});
        detail::emit_op(new_fns, 248u, {lbl_slow});
        detail::emit_op(new_fns, 128u, {tmpl.u64_ty, addr1, p_addr, c_4096_u64});
        detail::emit_op(new_fns, 57u, {tmpl.u64_ty, p1_slow, fn_xlate_page, addr1});
        detail::emit_op(new_fns, 249u, {lbl_merge});
        detail::emit_op(new_fns, 248u, {lbl_merge});
        detail::emit_op(new_fns, 245u, {tmpl.u64_ty, p1, p0, lbl_ent, p1_slow, lbl_slow});
        detail::emit_op(new_fns, 80u, {ty_span, ret, p0, p1, off0});
        detail::emit_op(new_fns, 254u, {ret});
        detail::emit_op(new_fns, 56u, {});
    }

    // One member's load. With %root and %max (wrap) it counts its borders in a ty_wspan, else it picks p0 or p1 of a ty_span.
    auto emit_read_fn = [&](uint32_t cid, bool wrap) {
        const PtHelper& h = pt_helpers[cid];
        const uint32_t p_span = alloc(), p_delta = alloc(), lbl = alloc();
        const uint32_t p_root = wrap ? alloc() : 0u, p_max = wrap ? alloc() : 0u;
        const uint32_t p0 = alloc(), p1 = alloc(), off0 = alloc();
        const uint32_t o = alloc(), in_p0 = alloc(), page = alloc(), poff = alloc();
        const uint32_t valid = alloc(), poff64 = alloc(), addr_ok = alloc();
        const uint32_t pt_ptr = alloc(), pt_base = alloc(), phys = alloc();
        const uint32_t ptr_s = alloc(), ptr_e = alloc(), val = alloc(), out_v = alloc();
        if (wrap) detail::emit_op(new_fns, 54u, {h.ret_ty, fn_read_wrap_for[cid], h.fn_ctrl, ty_fn_read_wrap_for[cid]});
        else detail::emit_op(new_fns, 54u, {h.ret_ty, fn_read_for[cid], h.fn_ctrl, ty_fn_read_for[cid]});
        detail::emit_op(new_fns, 55u, {wrap ? ty_wspan : ty_span, p_span});
        detail::emit_op(new_fns, 55u, {h.u32_ty, p_delta});
        if (wrap) {
            detail::emit_op(new_fns, 55u, {h.u32_ty, p_root});
            detail::emit_op(new_fns, 55u, {h.u32_ty, p_max});
        }
        detail::emit_op(new_fns, 248u, {lbl});
        detail::emit_op(new_fns, 81u, {h.u64_ty, p0, p_span, 0u});
        detail::emit_op(new_fns, 81u, {h.u64_ty, p1, p_span, 1u});
        detail::emit_op(new_fns, 81u, {h.u32_ty, off0, p_span, wrap ? 3u : 2u});
        detail::emit_op(new_fns, 128u, {h.u32_ty, o, off0, p_delta});
        detail::emit_op(new_fns, 176u, {h.bool_ty, in_p0, o, c_4096_u32});
        if (wrap) {
            const uint32_t p2 = alloc(), stays = alloc(), below = alloc(), past = alloc();
            detail::emit_op(new_fns, 81u, {h.u64_ty, p2, p_span, 2u});
            detail::emit_op(new_fns, 178u, {h.bool_ty, stays, p_root, p_max});
            // (one select in the other: combined, the conditions of many reads stay in lane masks, and RADV spills them)
            detail::emit_op(new_fns, 169u, {h.u64_ty, below, stays, p0, p1});
            detail::emit_op(new_fns, 169u, {h.u64_ty, past, stays, p1, p2});
            detail::emit_op(new_fns, 169u, {h.u64_ty, page, in_p0, below, past});
        } else {
            detail::emit_op(new_fns, 169u, {h.u64_ty, page, in_p0, p0, p1});
        }
        detail::emit_op(new_fns, 199u, {h.u32_ty, poff, o, h.const_0xfff});
        detail::emit_op(new_fns, 171u, {h.bool_ty, valid, page, h.zero_u64});
        detail::emit_op(new_fns, 113u, {h.u64_ty, poff64, poff});
        detail::emit_op(new_fns, 128u, {h.u64_ty, addr_ok, page, poff64});
        detail::emit_op(new_fns, 65u, {h.pt_ptr_ty, pt_ptr, h.pt_var, h.pt_field_const});
        detail::emit_op(new_fns, 61u, {h.u64_ty, pt_base, pt_ptr});
        detail::emit_op(new_fns, 169u, {h.u64_ty, phys, valid, addr_ok, pt_base});
        detail::emit_op(new_fns, 120u, {h.ptr_struct_ty, ptr_s, phys});
        detail::emit_op(new_fns, 65u, {h.ptr_elem_ty, ptr_e, ptr_s, h.zero_u32});
        new_fns.push_back(((uint32_t)(4u + h.load_mem_ops.size()) << 16) | 61u);
        new_fns.push_back(h.ret_ty);
        new_fns.push_back(val);
        new_fns.push_back(ptr_e);
        for (uint32_t m : h.load_mem_ops) new_fns.push_back(m);
        detail::emit_op(new_fns, 169u, {h.ret_ty, out_v, valid, val, h.zero_ret});
        detail::emit_op(new_fns, 254u, {out_v});
        detail::emit_op(new_fns, 56u, {});
    };
    for (uint32_t cid : used_callees) emit_read_fn(cid, false);
    for (uint32_t cid : wrap_callees) emit_read_fn(cid, true);

    uint32_t fn_rest = 0;
    // Whether some member wraps before the span's page border (so the wrapped first page comes before the second one).
    auto emit_wraps_first = [&](uint32_t root, uint32_t off0, const std::vector<std::pair<uint32_t, uint32_t>>& max_delta) {
        uint32_t any = 0;
        for (const auto& [max_id, delta_id] : max_delta) {
            const uint32_t wraps = alloc(), o = alloc(), in_p0 = alloc(), both = alloc();
            detail::emit_op(new_fns, 172u, {tmpl.bool_ty, wraps, root, max_id});
            detail::emit_op(new_fns, 128u, {tmpl.u32_ty, o, off0, delta_id});
            detail::emit_op(new_fns, 176u, {tmpl.bool_ty, in_p0, o, c_4096_u32});
            detail::emit_op(new_fns, 167u, {tmpl.bool_ty, both, wraps, in_p0});
            const uint32_t prev = any;
            any = both;
            if (prev) detail::emit_op(new_fns, 166u, {tmpl.bool_ty, any = alloc(), prev, both});
        }
        return any;
    };
    if (any_wrap) {
        // The pages of a span beyond the anchor's own (p0). Nothing wraps: just the second one. Else all three, from the
        // span's unwrapped start. A loop, so the walk stands here once.
        fn_rest = alloc();
        {
            const uint32_t p_addr = alloc(), p_p0 = alloc(), p_off0 = alloc(), p_awraps = alloc(), p_bytes = alloc();
            const uint32_t p_nowrap = alloc(), p_wfirst = alloc();
            const uint32_t l_ent = alloc(), l_head = alloc(), l_body = alloc(), l_cont = alloc(), l_exit = alloc();
            const uint32_t up = alloc(), start = alloc(), w0 = alloc(), w1 = alloc(), d1 = alloc(), may = alloc();
            const uint32_t i = alloc(), i_next = alloc(), is1 = alloc(), is2 = alloc(), is3 = alloc();
            const uint32_t d23 = alloc(), d = alloc(), a = alloc(), p = alloc(), left = alloc(), more = alloc();
            uint32_t q[3]{}, qn[3]{};
            for (uint32_t j = 0; j < 3u; j++) q[j] = alloc(), qn[j] = alloc();
            detail::emit_op(new_fns, 54u, {ty_wspan, fn_rest, tmpl.fn_ctrl, ty_fn_rest});
            detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_addr});
            detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_p0});
            detail::emit_op(new_fns, 55u, {tmpl.u32_ty, p_off0});
            detail::emit_op(new_fns, 55u, {tmpl.bool_ty, p_awraps});
            detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_bytes});
            detail::emit_op(new_fns, 55u, {tmpl.bool_ty, p_nowrap});
            detail::emit_op(new_fns, 55u, {tmpl.bool_ty, p_wfirst});
            detail::emit_op(new_fns, 248u, {l_ent});
            detail::emit_op(new_fns, 169u, {tmpl.u64_ty, up, p_awraps, p_bytes, tmpl.zero_u64});
            detail::emit_op(new_fns, 128u, {tmpl.u64_ty, start, p_addr, up});
            detail::emit_op(new_fns, 130u, {tmpl.u64_ty, w0, tmpl.zero_u64, p_bytes});
            detail::emit_op(new_fns, 130u, {tmpl.u64_ty, w1, c_4096_u64, p_bytes});
            detail::emit_op(new_fns, 169u, {tmpl.u64_ty, d1, p_wfirst, w0, c_4096_u64});
            detail::emit_op(new_fns, 168u, {tmpl.bool_ty, may, p_nowrap});
            detail::emit_op(new_fns, 249u, {l_head});
            detail::emit_op(new_fns, 248u, {l_head});
            detail::emit_op(new_fns, 245u, {tmpl.u32_ty, i, c_1_u32, l_ent, i_next, l_cont});
            for (uint32_t j = 0; j < 3u; j++)
                detail::emit_op(new_fns, 245u, {tmpl.u64_ty, q[j], j ? c_undef64 : p_p0, l_ent, qn[j], l_cont});
            detail::emit_op(new_fns, 246u, {l_exit, l_cont, 2u /*DontUnroll*/});
            detail::emit_op(new_fns, 249u, {l_body});
            detail::emit_op(new_fns, 248u, {l_body});
            detail::emit_op(new_fns, 170u, {tmpl.bool_ty, is1, i, c_1_u32});
            detail::emit_op(new_fns, 170u, {tmpl.bool_ty, is2, i, c_2_u32});
            detail::emit_op(new_fns, 170u, {tmpl.bool_ty, is3, i, c_3_u32});
            detail::emit_op(new_fns, 169u, {tmpl.u64_ty, d23, is2, w1, tmpl.zero_u64});
            detail::emit_op(new_fns, 169u, {tmpl.u64_ty, d, is1, d1, d23});
            detail::emit_op(new_fns, 128u, {tmpl.u64_ty, a, start, d});
            detail::emit_op(new_fns, 57u, {tmpl.u64_ty, p, fn_xlate_page, a});
            const uint32_t is_j[3] = {is3, is1, is2};
            for (uint32_t j = 0; j < 3u; j++) detail::emit_op(new_fns, 169u, {tmpl.u64_ty, qn[j], is_j[j], p, q[j]});
            detail::emit_op(new_fns, 176u, {tmpl.bool_ty, left, i, c_3_u32});
            detail::emit_op(new_fns, 167u, {tmpl.bool_ty, more, left, may});
            detail::emit_op(new_fns, 250u, {more, l_cont, l_exit});
            detail::emit_op(new_fns, 248u, {l_cont});
            detail::emit_op(new_fns, 128u, {tmpl.u32_ty, i_next, i, c_1_u32});
            detail::emit_op(new_fns, 249u, {l_head});
            detail::emit_op(new_fns, 248u, {l_exit});
            const uint32_t ret = alloc();
            detail::emit_op(new_fns, 80u, {ty_wspan, ret, qn[0], qn[1], qn[2], p_off0});
            detail::emit_op(new_fns, 254u, {ret});
            detail::emit_op(new_fns, 56u, {});
        }
    }

    // fn_xlate_span for a group with a member that may wrap.
    for (CoalGroup& g : groups) {
        if (!g.wrap_root || g.burst != BurstKind::None) continue;
        std::vector<std::pair<uint32_t, uint32_t>> max_delta;
        for (size_t ci : g.members)
            max_delta.push_back({get_u32_const(member_max_root(g, calls[ci])), get_u32_const((uint32_t)(calls[ci].off - g.min_off))});
        const uint32_t p_addr = alloc(), p_root = alloc(), l_ent = alloc(), l_rest = alloc(), l_merge = alloc();
        const uint32_t p0 = alloc(), bc = alloc(), lo = alloc(), off0 = alloc(), end_off = alloc(), one_page = alloc();
        const uint32_t nowrap = alloc(), quick = alloc(), a_wraps = alloc(), sp_quick = alloc(), sp_rest = alloc(), ret = alloc();
        g.xlate_fn = alloc();
        detail::emit_op(new_fns, 54u, {ty_wspan, g.xlate_fn, tmpl.fn_ctrl, ty_fn_wspan});
        detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_addr});
        detail::emit_op(new_fns, 55u, {tmpl.u32_ty, p_root});
        detail::emit_op(new_fns, 248u, {l_ent});
        detail::emit_op(new_fns, 57u, {tmpl.u64_ty, p0, fn_xlate_page, p_addr});
        detail::emit_op(new_fns, 124u, {tmpl.uvec2_ty, bc, p_addr});
        detail::emit_op(new_fns, 81u, {tmpl.u32_ty, lo, bc, 0u});
        detail::emit_op(new_fns, 199u, {tmpl.u32_ty, off0, lo, tmpl.const_0xfff});
        detail::emit_op(new_fns, 128u, {tmpl.u32_ty, end_off, off0, get_u32_const((uint32_t)g.max_delta)});
        detail::emit_op(new_fns, 176u, {tmpl.bool_ty, one_page, end_off, c_4096_u32});
        detail::emit_op(new_fns, 178u, {tmpl.bool_ty, nowrap, p_root, get_u32_const(g.wrap_limit - g.wrap_max_k)});
        detail::emit_op(new_fns, 167u, {tmpl.bool_ty, quick, one_page, nowrap});
        detail::emit_op(new_fns, 80u, {ty_wspan, sp_quick, p0, c_undef64, c_undef64, off0});
        detail::emit_op(new_fns, 247u, {l_merge, 0u});
        detail::emit_op(new_fns, 250u, {quick, l_merge, l_rest});
        detail::emit_op(new_fns, 248u, {l_rest});
        detail::emit_op(new_fns, 172u, {tmpl.bool_ty, a_wraps, p_root, get_u32_const(member_max_root(g, calls[g.anchor_ci]))});
        const uint32_t wfirst = emit_wraps_first(p_root, off0, max_delta);
        detail::emit_op(new_fns, 57u, {ty_wspan, sp_rest, fn_rest, p_addr, p0, off0, a_wraps, get_u64_const(g.wrap_bytes), nowrap, wfirst});
        detail::emit_op(new_fns, 249u, {l_merge});
        detail::emit_op(new_fns, 248u, {l_merge});
        detail::emit_op(new_fns, 245u, {ty_wspan, ret, sp_quick, l_ent, sp_rest, l_rest});
        detail::emit_op(new_fns, 254u, {ret});
        detail::emit_op(new_fns, 56u, {});
    }

    // Shared emitter for same-block single-page burst fast paths (probe6 and probe5).
    auto emit_burst_fn = [&](uint32_t ty_ret, uint32_t ty_fn, uint32_t fn_id, uint32_t c_limit, size_t n_slots,
                             const uint32_t* deltas, const bool* is_vec4, uint32_t u32_c, uint32_t v4_c,
                             bool with_wrap_guard) {
        const PtHelper& h32 = pt_helpers[u32_c];
        const PtHelper& hv4 = pt_helpers[v4_c];
        const uint32_t p_addr = alloc();
        const uint32_t p_root = with_wrap_guard ? alloc() : 0u, p_max = with_wrap_guard ? alloc() : 0u;
        const uint32_t p_amax = with_wrap_guard ? alloc() : 0u, p_bytes = with_wrap_guard ? alloc() : 0u;
        const uint32_t nowrap = with_wrap_guard ? alloc() : 0u;
        uint32_t p_smax[6]{};
        for (size_t s = 0; with_wrap_guard && s < n_slots; s++) p_smax[s] = alloc();
        const uint32_t lbl_ent = alloc(), lbl_fast = alloc(), lbl_slow = alloc(), lbl_merge = alloc();
        const uint32_t p0 = alloc(), bc = alloc(), lo = alloc(), off0 = alloc();
        const uint32_t p0_ok = alloc(), in_pg = alloc(), fast0 = alloc();
        const uint32_t fast = with_wrap_guard ? alloc() : fast0;
        detail::emit_op(new_fns, 54u, {ty_ret, fn_id, tmpl.fn_ctrl, ty_fn});
        detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_addr});
        if (with_wrap_guard) {
            detail::emit_op(new_fns, 55u, {tmpl.u32_ty, p_root});
            detail::emit_op(new_fns, 55u, {tmpl.u32_ty, p_max});
            detail::emit_op(new_fns, 55u, {tmpl.u32_ty, p_amax});
            detail::emit_op(new_fns, 55u, {tmpl.u64_ty, p_bytes});
            for (size_t s = 0; s < n_slots; s++) detail::emit_op(new_fns, 55u, {tmpl.u32_ty, p_smax[s]});
        }
        detail::emit_op(new_fns, 248u, {lbl_ent});
        detail::emit_op(new_fns, 57u, {tmpl.u64_ty, p0, fn_xlate_page, p_addr});
        detail::emit_op(new_fns, 124u, {tmpl.uvec2_ty, bc, p_addr});
        detail::emit_op(new_fns, 81u, {tmpl.u32_ty, lo, bc, 0u});
        detail::emit_op(new_fns, 199u, {tmpl.u32_ty, off0, lo, tmpl.const_0xfff});
        detail::emit_op(new_fns, 171u, {tmpl.bool_ty, p0_ok, p0, tmpl.zero_u64});
        detail::emit_op(new_fns, 176u, {tmpl.bool_ty, in_pg, off0, c_limit});
        detail::emit_op(new_fns, 167u, {tmpl.bool_ty, fast0, p0_ok, in_pg});
        if (with_wrap_guard) {
            detail::emit_op(new_fns, 178u, {tmpl.bool_ty, nowrap, p_root, p_max});
            detail::emit_op(new_fns, 167u, {tmpl.bool_ty, fast, fast0, nowrap});
        }
        detail::emit_op(new_fns, 247u, {lbl_merge, 0u});
        detail::emit_op(new_fns, 250u, {fast, lbl_fast, lbl_slow});

        detail::emit_op(new_fns, 248u, {lbl_fast});
        const uint32_t off64 = alloc(), base = alloc();
        detail::emit_op(new_fns, 113u, {tmpl.u64_ty, off64, off0});
        detail::emit_op(new_fns, 128u, {tmpl.u64_ty, base, p0, off64});
        uint32_t fv[6]{};
        for (size_t s = 0; s < n_slots; s++) {
            const PtHelper& hs = is_vec4[s] ? hv4 : h32;
            uint32_t addr_s = base;
            if (deltas[s] != 0u) {
                addr_s = alloc();
                detail::emit_op(new_fns, 128u, {tmpl.u64_ty, addr_s, base, get_u64_const((uint64_t)deltas[s])});
            }
            const uint32_t ps = alloc(), pe = alloc(), lv = alloc();
            detail::emit_op(new_fns, 120u, {hs.ptr_struct_ty, ps, addr_s});
            detail::emit_op(new_fns, 65u, {hs.ptr_elem_ty, pe, ps, hs.zero_u32});
            new_fns.push_back(((uint32_t)(4u + hs.load_mem_ops.size()) << 16) | 61u);
            new_fns.push_back(hs.ret_ty);
            new_fns.push_back(lv);
            new_fns.push_back(pe);
            for (uint32_t m : hs.load_mem_ops) new_fns.push_back(m);
            fv[s] = lv;
        }
        const uint32_t ret_fast = alloc();
        new_fns.push_back(((uint32_t)(3u + n_slots) << 16) | 80u);
        new_fns.push_back(ty_ret);
        new_fns.push_back(ret_fast);
        for (size_t s = 0; s < n_slots; s++) new_fns.push_back(fv[s]);
        detail::emit_op(new_fns, 249u, {lbl_merge});

        detail::emit_op(new_fns, 248u, {lbl_slow});
        uint32_t sp = 0, wsp = 0;
        if (with_wrap_guard) {
            wsp = alloc();
            std::vector<std::pair<uint32_t, uint32_t>> max_delta;
            for (size_t s = 0; s < n_slots; s++) max_delta.push_back({p_smax[s], get_u32_const(deltas[s])});
            const uint32_t a_wraps = alloc(), wfirst = emit_wraps_first(p_root, off0, max_delta);
            detail::emit_op(new_fns, 172u, {tmpl.bool_ty, a_wraps, p_root, p_amax});
            detail::emit_op(new_fns, 57u, {ty_wspan, wsp, fn_rest, p_addr, p0, off0, a_wraps, p_bytes, nowrap, wfirst});
        } else {
            const uint32_t addr1 = alloc(), p1 = alloc();
            sp = alloc();
            detail::emit_op(new_fns, 128u, {tmpl.u64_ty, addr1, p_addr, c_4096_u64});
            detail::emit_op(new_fns, 57u, {tmpl.u64_ty, p1, fn_xlate_page, addr1});
            detail::emit_op(new_fns, 80u, {ty_span, sp, p0, p1, off0});
        }
        uint32_t sv[6]{};
        for (size_t s = 0; s < n_slots; s++) {
            const uint32_t cid = is_vec4[s] ? v4_c : u32_c;
            sv[s] = alloc();
            if (with_wrap_guard)
                detail::emit_op(new_fns, 57u, {pt_helpers[cid].ret_ty, sv[s], fn_read_wrap_for[cid], wsp, get_u32_const(deltas[s]), p_root, p_smax[s]});
            else
                detail::emit_op(new_fns, 57u, {pt_helpers[cid].ret_ty, sv[s], fn_read_for[cid], sp, get_u32_const(deltas[s])});
        }
        const uint32_t ret_slow = alloc();
        new_fns.push_back(((uint32_t)(3u + n_slots) << 16) | 80u);
        new_fns.push_back(ty_ret);
        new_fns.push_back(ret_slow);
        for (size_t s = 0; s < n_slots; s++) new_fns.push_back(sv[s]);
        detail::emit_op(new_fns, 249u, {lbl_merge});

        detail::emit_op(new_fns, 248u, {lbl_merge});
        const uint32_t phi_ret = alloc();
        detail::emit_op(new_fns, 245u, {ty_ret, phi_ret, ret_fast, lbl_fast, ret_slow, lbl_slow});
        detail::emit_op(new_fns, 254u, {phi_ret});
        detail::emit_op(new_fns, 56u, {});
    };

    if (p6_groups > 0u)
        emit_burst_fn(ty_probe6, ty_fn_probe6, fn_probe6, c_p6_limit, 6u, kP6Deltas, kP6IsVec4,
                      p6_u32_callee, p6_uvec4_callee, p6_any_wrap);
    if (p5_groups > 0u)
        emit_burst_fn(ty_probe5, ty_fn_probe5, fn_probe5, c_p5_limit, 5u, kP5Deltas, kP5IsVec4,
                      p5_u32_callee, p5_uvec4_callee, p5_any_wrap);

    if (next_id >= kMaxBound) return false;

    // 6. Rewrite SPIR-V stream: splice new types/consts + new helpers before first OpFunction,
    // and replace each coalesced OpFunctionCall in entry_fn.
    out.clear();
    out.reserve(words + new_types_consts.size() + new_fns.size() + groups.size() * 28u + calls.size() * 10u);
    out.insert(out.end(), code, code + 5u);
    out[3] = next_id;
    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        if (idx == first_fn_idx) {
            out.insert(out.end(), new_types_consts.begin(), new_types_consts.end());
            out.insert(out.end(), new_fns.begin(), new_fns.end());
        }
        const auto it_g = call_idx_to_group.find(idx);
        if (it_g != call_idx_to_group.end()) {
            const CoalGroup& g = groups[it_g->second];
            const detail::Insn& in = insns[idx];
            if (calls[g.anchor_ci].idx == idx) {
                if (g.wrap_root) {
                    uint32_t r = g.wrap_root;
                    if (g.root_cast_id) {
                        detail::emit_op(out, 124u, {tmpl.u32_ty, g.root_cast_id, r});
                        r = g.root_cast_id;
                    }
                    if (g.root_id != r) detail::emit_op(out, 199u, {tmpl.u32_ty, g.root_id, r, get_u32_const(g.wrap_limit)});
                }
                uint32_t min_addr = arg(in, 3);
                if (g.min_addr_id) {
                    const uint32_t neg_c = get_u64_const((uint64_t)(-(int64_t)(calls[g.anchor_ci].off - g.min_off)));
                    detail::emit_op(out, 128u, {tmpl.u64_ty, g.min_addr_id, min_addr, neg_c});
                    min_addr = g.min_addr_id;
                }
                // The wrap arguments: root, the largest root for which nothing wraps, the same for the anchor alone, the distance.
                std::vector<uint32_t> a = {min_addr};
                auto add_wrap_args = [&]() {
                    if (g.wrap_root)
                        a.insert(a.end(), {g.root_id, get_u32_const(g.wrap_limit - g.wrap_max_k),
                                           get_u32_const(member_max_root(g, calls[g.anchor_ci])), get_u64_const(g.wrap_bytes)});
                    else
                        a.insert(a.end(), {c_0_u32, c_0_u32, c_0_u32, tmpl.zero_u64});
                };
                uint32_t ty = ty_span, fn = fn_xlate_span;
                if (g.burst != BurstKind::None) {
                    const bool six = g.burst == BurstKind::Probe6;
                    ty = six ? ty_probe6 : ty_probe5, fn = six ? fn_probe6 : fn_probe5;
                    if (six ? p6_any_wrap : p5_any_wrap) {
                        add_wrap_args();
                        for (size_t s = 0; s < (six ? 6u : 5u); s++) a.push_back(g.wrap_root ? get_u32_const(g.burst_max_root[s]) : c_0_u32);
                    }
                } else {
                    if (g.wrap_root) ty = ty_wspan, fn = g.xlate_fn;
                    a.push_back(g.wrap_root ? g.root_id : get_u32_const((uint32_t)g.max_delta));
                }
                out.push_back((uint32_t)(4u + a.size()) << 16 | 57u);
                out.insert(out.end(), {ty, g.span_id, fn});
                out.insert(out.end(), a.begin(), a.end());
            }
            if (g.burst != BurstKind::None) {
                detail::emit_op(out, 81u, {arg(in, 0), arg(in, 1), g.span_id, call_idx_to_burst_slot[idx]});
            } else {
                if (g.wrap_root)
                    detail::emit_op(out, 57u, {arg(in, 0), arg(in, 1), fn_read_wrap_for[arg(in, 2)], g.span_id,
                                             get_u32_const(call_idx_to_delta[idx]), g.root_id, get_u32_const(call_idx_to_max_root[idx])});
                else
                    detail::emit_op(out, 57u, {arg(in, 0), arg(in, 1), fn_read_for[arg(in, 2)], g.span_id, get_u32_const(call_idx_to_delta[idx])});
            }
            continue;
        }
        const detail::Insn& in = insns[idx];
        out.insert(out.end(), code + in.off, code + in.off + in.wc);
    }

    if (rep) {
        rep->walks_eliminated = (uint32_t)walks_eliminated;
        rep->groups = (uint32_t)groups.size();
        rep->probe6_groups = (uint32_t)p6_groups;
        rep->probe5_groups = (uint32_t)p5_groups;
        rep->total_walks = (uint32_t)calls.size();
    }
    return true;
}

}   // namespace spirv_page_coalesce
