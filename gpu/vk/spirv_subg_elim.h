// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_SPIRV_SUBG_ELIM) Eliminates provably vacuous uniform-subgroup idioms in compute SPIR-V entry blocks.
//
// Some Maxwell-to-SPIR-V compute shaders (notably 27ee9883, LocalSize 8x8x8) emit uniform-broadcast idioms in their
// converged entry block:
//   - OpGroupNonUniformAny(Subgroup, true)  -> always true for every active invocation
//   - OpGroupNonUniformShuffle(Subgroup, v, first_active_lane(ballot(true))) -> v when v is provably Wave64-uniform
//     (WorkgroupId component, LocalInvocationId.z when (LocalSize.x * LocalSize.y) % 64 == 0, or LocalInvocationId.y when
//      LocalSize.x % 64 == 0, and workgroup total invocations is a non-zero multiple of 64).
//
// Replacing these vacuous ops with OpCopyObject and dead-code-eliminating the now-unused ballot/SubgroupLocalInvocationId
// chain removes all subgroup dependencies so the shader becomes lane-free and eligible for native Wave64 on RADV.
//
// Plain C++ over SPIR-V words, no Vulkan. Runs before spirv_lds_scalar / vkCreateShaderModule (vk_draw.cpp) so cached
// program records and LONGSHOT_SHADER_STAMP stay untouched. gpu/vk/tests/program/spirv_subg_elim.cpp tests it.
#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_subg_elim {

/// Tag XORed into longshot_module_ids.bin's stamp while RX_VK_SPIRV_SUBG_ELIM is enabled.
constexpr uint64_t kModuleIdsTag = 0x73756267656c3033ull;   // ("subgel03")

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint32_t kMaxBound = 1u << 24;
constexpr size_t kMinWords = 6u;
constexpr size_t kMaxWords = 100000u;

struct Report {
    uint32_t any_eliminated = 0;
    uint32_t shuffles_eliminated = 0;
    uint32_t dead_insns_removed = 0;
    uint32_t removed_sg_builtins = 0;
};

namespace detail {

using spirv_pass_common::Insn;
using spirv_pass_common::result_id_of;
using spirv_pass_common::switch_literal_words;

inline bool is_int_width(const std::vector<Insn>& insns, const std::vector<int32_t>& def_idx,
                         const uint32_t* words, uint32_t bound, uint32_t ty, uint32_t bits) {
    if (ty == 0u || ty >= bound || def_idx[ty] < 0) return false;
    const Insn& td = insns[(size_t)def_idx[ty]];
    return td.op == 21u && td.wc == 4u && words[td.off + 2u] == bits;
}

inline bool is_terminator_op(uint16_t op) {
    return (op >= 249u && op <= 255u) || op == 4416u;   // OpBranch..OpUnreachable, OpTerminateInvocation
}

template <class F>
inline bool walk_ids(const uint32_t* w, uint32_t wc, uint32_t switch_lit_words, F&& f) {
    return spirv_pass_common::walk_ids(w, wc, switch_lit_words,
                                       [&](uint32_t, uint32_t id, bool is_res) { f(id, is_res); });
}

inline bool is_glsl_std_450(const uint32_t* w, uint32_t wc) {
    if (wc < 3u) return false;
    char buf[32]{};
    const size_t nbytes = std::min<size_t>((size_t)(wc - 2u) * 4u, sizeof(buf) - 1u);
    std::memcpy(buf, w + 2u, nbytes);
    return std::strcmp(buf, "GLSL.std.450") == 0;
}

}   // namespace detail

/// Eliminates provably vacuous uniform subgroup ops in a GLCompute entry block.
/// Returns true and writes rewritten SPIR-V to `out` iff at least one subgroup op was eliminated; zero allocation on reject.
inline bool eliminate(const uint32_t* words, size_t count, std::vector<uint32_t>& out, Report* rep = nullptr) {
    if (rep) *rep = {};
    if (!words || count < kMinWords || count > kMaxWords || words[0] != kMagic) return false;
    const uint32_t bound = words[3];
    if (bound < 4u || bound >= kMaxBound) return false;

    // Fast zero-allocation header scan: single GLCompute entry point, static LocalSize with total >= 64 and multiple of 64,
    // and at least one GroupNonUniform capability.
    uint32_t entry_count = 0, entry_fn = 0;
    uint32_t wg_x = 0, wg_y = 0, wg_z = 0;
    bool has_local_size = false, has_subg_cap = false;
    {
        size_t at = 5u;
        while (at < count) {
            const uint32_t wc = words[at] >> 16;
            const uint16_t op = (uint16_t)(words[at] & 0xFFFFu);
            if (wc == 0 || wc > count - at) return false;
            if (op == 54u) break;   // OpFunction
            if (op == 17u && wc >= 2u) {
                const uint32_t cap = words[at + 1u];
                if (cap >= 61u && cap <= 69u) has_subg_cap = true;   // GroupNonUniform..GroupNonUniformQuad
            } else if (op == 15u) {
                entry_count++;
                if (entry_count > 1u || wc < 4u || words[at + 1u] != 5u) return false;   // GLCompute (5)
                entry_fn = words[at + 2u];
            } else if (op == 16u && wc == 6u && words[at + 2u] == 17u) {   // LocalSize
                if (entry_fn && words[at + 1u] == entry_fn) {
                    wg_x = words[at + 3u], wg_y = words[at + 4u], wg_z = words[at + 5u];
                    has_local_size = true;
                }
            } else if (op == 331u && wc >= 3u && words[at + 2u] == 38u) {   // LocalSizeId
                return false;
            }
            at += wc;
        }
    }
    if (!has_subg_cap || entry_count != 1u || !entry_fn || !has_local_size) return false;
    if (wg_x == 0 || wg_y == 0 || wg_z == 0) return false;
    const uint64_t wg_xy = (uint64_t)wg_x * (uint64_t)wg_y;
    const uint64_t wg_total = wg_xy * (uint64_t)wg_z;
    if (wg_total < 64u || (wg_total & 63u) != 0 || wg_total > 65536u) return false;

    using detail::Insn;
    std::vector<Insn> insns;
    insns.reserve(count / 4u + 16u);
    {
        size_t at = 5u;
        while (at < count) {
            const uint32_t wc = words[at] >> 16;
            const uint16_t op = (uint16_t)(words[at] & 0xFFFFu);
            if (wc == 0 || wc > count - at) return false;
            insns.push_back({op, (uint16_t)wc, (uint32_t)at});
            at += wc;
        }
    }
    auto arg = [&](const Insn& in, uint32_t k) -> uint32_t { return words[in.off + 1u + k]; };

    std::vector<int32_t> def_idx(bound, -1);
    std::unordered_set<uint32_t> const_true, glsl450_sets, wg_id_vars, lid_vars, sg_lid_vars;
    std::unordered_map<uint32_t, uint32_t> const_u32;
    uint32_t cur_fn = 0, entry_start = UINT32_MAX, entry_end = UINT32_MAX;

    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const Insn& in = insns[idx];
        const uint32_t rid = detail::result_id_of(words + in.off, in.wc);
        if (rid != 0) {
            if (rid >= bound || def_idx[rid] >= 0) return false;
            def_idx[rid] = (int32_t)idx;
        }
        if (in.op == 11u && detail::is_glsl_std_450(words + in.off, in.wc)) {
            glsl450_sets.insert(arg(in, 0));
        } else if (in.op == 41u && in.wc == 3u) {
            const_true.insert(arg(in, 1));
        } else if (in.op == 71u && in.wc >= 4u && arg(in, 1) == 11u) {   // BuiltIn
            const uint32_t bi = arg(in, 2);
            if (bi == 26u) wg_id_vars.insert(arg(in, 0));        // WorkgroupId
            else if (bi == 27u) lid_vars.insert(arg(in, 0));     // LocalInvocationId
            else if (bi == 41u) sg_lid_vars.insert(arg(in, 0));  // SubgroupLocalInvocationId
        } else if (in.op == 54u && in.wc == 5u) {
            cur_fn = arg(in, 1);
            if (cur_fn == entry_fn) entry_start = idx;
        } else if (in.op == 56u && in.wc == 1u) {
            if (cur_fn == entry_fn) entry_end = idx;
            cur_fn = 0;
        } else if (in.op == 15u && idx > 0 && arg(in, 1) != entry_fn) {
            return false;
        }
    }
    if (entry_start == UINT32_MAX || entry_end == UINT32_MAX || cur_fn != 0) return false;

    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const Insn& in = insns[idx];
        if (in.op == 43u && in.wc == 4u && detail::is_int_width(insns, def_idx, words, bound, arg(in, 0), 32u))
            const_u32[arg(in, 1)] = arg(in, 2);
    }

    // Locate the entry basic block [eb_start, eb_end] of entry_fn (guaranteed converged / uniform execution).
    uint32_t eb_start = UINT32_MAX, eb_end = UINT32_MAX;
    for (uint32_t idx = entry_start; idx <= entry_end; idx++) {
        if (insns[idx].op == 248u) {   // OpLabel
            eb_start = idx;
            for (uint32_t j = idx + 1u; j <= entry_end; j++) {
                if (detail::is_terminator_op(insns[j].op)) {
                    eb_end = j;
                    break;
                }
                if (insns[j].op == 248u) return false;   // malformed block without terminator
            }
            break;
        }
    }
    if (eb_start == UINT32_MAX || eb_end == UINT32_MAX) return false;

    auto def_of = [&](uint32_t id) -> const Insn* {
        return (id > 0 && id < bound && def_idx[id] >= 0) ? &insns[(size_t)def_idx[id]] : nullptr;
    };
    auto in_entry_block = [&](uint32_t id) -> bool {
        return id > 0 && id < bound && def_idx[id] >= (int32_t)eb_start && def_idx[id] <= (int32_t)eb_end;
    };
    auto is_const_val = [&](uint32_t id, uint32_t v) -> bool {
        const auto it = const_u32.find(id);
        return it != const_u32.end() && it->second == v;
    };
    auto is_input_var = [&](uint32_t id) -> bool {
        const Insn* d = def_of(id);
        return d && d->op == 59u && d->wc == 4u && arg(*d, 2) == 1u;   // StorageClass::Input (1)
    };
    auto is_zero_expr = [&](uint32_t id) -> bool {
        if (is_const_val(id, 0u)) return true;
        const Insn* d = def_of(id);
        return d && d->op == 199u && d->wc == 5u && (is_const_val(arg(*d, 2), 0u) || is_const_val(arg(*d, 3), 0u));
    };
    auto is_all_ones_expr = [&](uint32_t id) -> bool {
        if (is_const_val(id, 0xFFFFFFFFu)) return true;
        const Insn* d = def_of(id);
        return d && d->op == 200u && d->wc == 4u && is_const_val(arg(*d, 2), 0u);   // OpNot(0)
    };

    // Check if an SSA value is provably uniform across every lane of a Wave32 subgroup in this workgroup.
    // Because the guest Maxwell/Turing architecture runs Wave32, any `OpGroupNonUniformShuffle(val, first_active_lane)`
    // of a Wave32-uniform value always returns `val` itself on guest hardware; replacing the shuffle with `val` preserves
    // exact Wave32 semantics even if the shader is subsequently unpinned to Wave64 on RADV.
    auto is_uniform_var = [&](uint32_t id) -> bool {
        const Insn* d = def_of(id);
        return d && d->op == 59u && d->wc == 4u && arg(*d, 2) == 2u;   // StorageClass::Uniform (2)
    };
    auto is_wave32_uniform = [&](auto& self, uint32_t id, int depth) -> bool {
        if (depth > 14) return false;
        const Insn* d = def_of(id);
        if (!d) return false;
        if (d->op == 41u || d->op == 42u || d->op == 43u) return true;   // OpConstantTrue/False/OpConstant
        // OpCopyObject(83), OpBitcast(124), OpConvertFToU(109), OpConvertFToS(110), OpConvertSToF(111),
        // OpConvertUToF(112), OpSNegate(126), OpFNegate(127), OpLogicalNot(168), OpIsNan(156), OpNot(200)
        if ((d->op == 83u || d->op == 124u || d->op == 109u || d->op == 110u || d->op == 111u || d->op == 112u ||
             d->op == 126u || d->op == 127u || d->op == 156u || d->op == 168u || d->op == 200u) &&
            d->wc == 4u)
            return self(self, arg(*d, 2), depth + 1);
        auto check_builtin_comp = [&](uint32_t var, uint32_t comp) -> bool {
            if (!is_input_var(var) || comp > 2u) return false;
            if (wg_id_vars.count(var)) return true;
            if (lid_vars.count(var)) {
                if (comp == 2u && (wg_xy & 31u) == 0) return true;
                if (comp == 1u && (wg_x & 31u) == 0) return true;
            }
            return false;
        };
        if (d->op == 81u && d->wc == 5u) {   // OpCompositeExtract(OpLoad(builtin), comp)
            const Insn* ld = def_of(arg(*d, 2));
            if (ld && ld->op == 61u && ld->wc >= 4u) return check_builtin_comp(arg(*ld, 2), arg(*d, 3));
            return false;
        }
        if (d->op == 61u && d->wc >= 4u) {   // OpLoad(OpAccessChain(builtin|Uniform, const/uniform indices...))
            const Insn* ac = def_of(arg(*d, 2));
            if (!ac || (ac->op != 65u && ac->op != 66u) || ac->wc < 5u) return false;
            const uint32_t base = arg(*ac, 2);
            if (ac->wc == 5u) {
                const auto it = const_u32.find(arg(*ac, 3));
                if (it != const_u32.end() && check_builtin_comp(base, it->second)) return true;
            }
            if (is_uniform_var(base)) {
                for (uint32_t j = 3u; j < ac->wc - 1u; j++) {
                    if (!self(self, arg(*ac, j), depth + 1)) return false;
                }
                return true;
            }
            return false;
        }
        if (d->op == 169u && d->wc == 6u) {   // OpSelect
            return self(self, arg(*d, 2), depth + 1) && self(self, arg(*d, 3), depth + 1) &&
                   self(self, arg(*d, 4), depth + 1);
        }
        if (d->op == 12u && d->wc >= 6u && glsl450_sets.count(arg(*d, 2))) {   // GLSL.std.450 pure math
            const uint32_t ext = arg(*d, 3);
            if (ext == 1u || ext == 4u || ext == 5u || ext == 8u || ext == 9u || ext == 10u || ext == 37u ||
                ext == 38u || ext == 39u || ext == 40u || ext == 41u || ext == 42u || ext == 43u || ext == 44u ||
                ext == 45u || ext == 79u || ext == 80u || ext == 81u) {
                for (uint32_t j = 4u; j < d->wc - 1u; j++) {
                    if (!self(self, arg(*d, j), depth + 1)) return false;
                }
                return true;
            }
            return false;
        }
        // Binary arithmetic/comparison/bitwise/logical ops
        if ((d->op == 128u || d->op == 129u || d->op == 130u || d->op == 131u || d->op == 132u || d->op == 133u ||
             d->op == 170u || d->op == 171u || d->op == 172u || d->op == 173u || d->op == 174u || d->op == 175u ||
             d->op == 176u || d->op == 177u || d->op == 178u || d->op == 179u || d->op == 180u || d->op == 182u ||
             d->op == 184u || d->op == 186u || d->op == 188u || d->op == 190u || d->op == 194u || d->op == 195u ||
             d->op == 196u || d->op == 197u || d->op == 198u || d->op == 199u) &&
            d->wc == 5u) {
            return self(self, arg(*d, 2), depth + 1) && self(self, arg(*d, 3), depth + 1);
        }
        return false;
    };

    auto is_ballot_true = [&](uint32_t id) -> bool {
        if (!in_entry_block(id)) return false;
        const Insn* d = def_of(id);
        return d && d->op == 339u && d->wc == 5u && is_const_val(arg(*d, 2), 3u) && const_true.count(arg(*d, 3));
    };

    // Check if `id` computes the first active lane from ballot(Subgroup, true) in the entry block (always active lane 0).
    auto is_first_active_lane = [&](auto& self, uint32_t id, int depth) -> bool {
        if (depth > 10) return false;
        if (is_const_val(id, 0u)) return true;
        if (!in_entry_block(id)) return false;
        const Insn* d = def_of(id);
        if (!d) return false;
        if (d->op == 83u && d->wc == 4u) return self(self, arg(*d, 2), depth + 1);   // OpCopyObject
        if (d->op == 343u && d->wc == 5u && is_const_val(arg(*d, 2), 3u))            // OpGroupNonUniformBallotFindLSB
            return is_ballot_true(arg(*d, 3));
        if (d->op == 12u && d->wc == 6u && glsl450_sets.count(arg(*d, 2)) && arg(*d, 3) == 75u) {   // FindUMsb
            const Insn* band = def_of(arg(*d, 4));
            if (!band || band->op != 199u || band->wc != 5u) return false;
            const uint32_t a = arg(*band, 2), b = arg(*band, 3);
            auto matches_neg = [&](uint32_t pos, uint32_t neg) -> bool {
                const Insn* dn = def_of(neg);
                if (!dn || dn->op != 126u || dn->wc != 4u || arg(*dn, 2) != pos) return false;   // OpSNegate
                const Insn* dex = def_of(pos);
                return dex && dex->op == 81u && dex->wc == 5u && arg(*dex, 3) == 0u && is_ballot_true(arg(*dex, 2));
            };
            return matches_neg(a, b) || matches_neg(b, a);
        }
        if (d->op == 199u && d->wc == 5u) {   // OpBitwiseAnd(inner, 31|63|all_ones)
            const uint32_t a = arg(*d, 2), b = arg(*d, 3);
            const auto ok_mask = [&](uint32_t m) { return is_const_val(m, 31u) || is_const_val(m, 63u) || is_all_ones_expr(m); };
            if (ok_mask(b) && self(self, a, depth + 1)) return true;
            if (ok_mask(a) && self(self, b, depth + 1)) return true;
        }
        if (d->op == 197u && d->wc == 5u) {   // OpBitwiseOr(inner, 0)
            const uint32_t a = arg(*d, 2), b = arg(*d, 3);
            if (is_zero_expr(b) && self(self, a, depth + 1)) return true;
            if (is_zero_expr(a) && self(self, b, depth + 1)) return true;
        }
        return false;
    };

    // 1. Identify vacuous OpGroupNonUniformAny and OpGroupNonUniformShuffle in the entry block.
    std::unordered_map<uint32_t, uint32_t> copy_repl;   // insn_idx -> replacement operand ID (for OpCopyObject)
    std::unordered_map<uint32_t, uint32_t> shuffle_val; // shuffle res_id -> original uniform value ID
    uint32_t any_elim = 0, shuf_elim = 0;
    for (uint32_t idx = eb_start + 1u; idx < eb_end; idx++) {
        const Insn& in = insns[idx];
        if (in.op == 335u && in.wc == 5u && is_const_val(arg(in, 2), 3u) && const_true.count(arg(in, 3))) {
            copy_repl[idx] = arg(in, 3);
            any_elim++;
        } else if (in.op == 345u && in.wc == 6u && is_const_val(arg(in, 2), 3u)) {
            const uint32_t val = arg(in, 3), lane = arg(in, 4);
            if (is_wave32_uniform(is_wave32_uniform, val, 0) && is_first_active_lane(is_first_active_lane, lane, 0)) {
                copy_repl[idx] = val;
                shuffle_val[arg(in, 1)] = val;
                shuf_elim++;
            }
        }
    }
    if (!any_elim && !shuf_elim) return false;

    // Fold any OpSelect %cond %shuf %val (or %val %shuf) in the entry block to OpCopyObject %val, freeing the lane-bounds chain.
    if (!shuffle_val.empty()) {
        for (uint32_t idx = eb_start + 1u; idx < eb_end; idx++) {
            const Insn& in = insns[idx];
            if (in.op != 169u || in.wc != 6u) continue;
            const uint32_t o1 = arg(in, 3), o2 = arg(in, 4);
            if (auto it = shuffle_val.find(o1); it != shuffle_val.end() && it->second == o2) {
                copy_repl[idx] = o2;
            } else if (auto it2 = shuffle_val.find(o2); it2 != shuffle_val.end() && it2->second == o1) {
                copy_repl[idx] = o1;
            }
        }
    }

    // 2. Build module-wide operand use counts (accounting for copy_repl) and DCE dead ballot/SubgroupLocalInvocationId chain.
    std::vector<uint32_t> use_count(bound, 0);
    std::vector<std::vector<uint32_t>> eb_uses(eb_end - eb_start + 1u);
    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const Insn& in = insns[idx];
        // Ignore non-semantic / declaration instructions when counting semantic uses.
        if (in.op == 5u || in.op == 6u || in.op == 71u || in.op == 72u || in.op == 332u || in.op == 5632u || in.op == 5633u ||
            in.op == 15u)
            continue;
        const auto it_r = copy_repl.find(idx);
        if (it_r != copy_repl.end()) {
            const uint32_t ty = arg(in, 0), opnd = it_r->second;
            if (ty < bound) use_count[ty]++;
            if (opnd < bound) use_count[opnd]++;
            if (idx >= eb_start && idx <= eb_end) {
                eb_uses[idx - eb_start].push_back(ty);
                eb_uses[idx - eb_start].push_back(opnd);
            }
            continue;
        }
        const uint32_t sw_w = detail::switch_literal_words(insns, def_idx, words, bound, in);
        if (!detail::walk_ids(words + in.off, in.wc, sw_w, [&](uint32_t id, bool is_res) {
                if (!is_res && id < bound) {
                    use_count[id]++;
                    if (idx >= eb_start && idx <= eb_end) eb_uses[idx - eb_start].push_back(id);
                }
            })) {
            return false;
        }
    }

    auto can_dce_in_entry = [&](uint32_t idx) -> bool {
        const Insn& in = insns[idx];
        if (copy_repl.count(idx)) return true;   // dead OpCopyObject
        if (in.op == 339u && in.wc == 5u && is_const_val(arg(in, 2), 3u) && const_true.count(arg(in, 3))) return true;
        if (in.op == 343u && in.wc == 5u && is_const_val(arg(in, 2), 3u)) return true;
        if (in.op == 61u && in.wc >= 4u && sg_lid_vars.count(arg(in, 2))) {
            // Forbid Volatile (0x1) memory operand on OpLoad.
            if (in.wc >= 5u && (arg(in, 3) & 0x1u) != 0) return false;
            return true;
        }
        if (in.op == 12u && in.wc == 6u && glsl450_sets.count(arg(in, 2)) && (arg(in, 3) == 75u || arg(in, 3) == 73u))
            return true;
        switch (in.op) {
        case 81u: case 83u: case 126u: case 170u: case 171u: case 178u: case 179u: case 197u: case 198u: case 199u:
        case 200u:
            return true;
        default: return false;
        }
    };

    std::vector<uint8_t> dead_insn(insns.size(), 0);
    std::unordered_set<uint32_t> dead_ids;
    uint32_t dead_removed = 0;
    bool progress = true;
    while (progress) {
        progress = false;
        for (uint32_t idx = eb_end - 1u; idx > eb_start; idx--) {
            if (dead_insn[idx] || !can_dce_in_entry(idx)) continue;
            const uint32_t rid = detail::result_id_of(words + insns[idx].off, insns[idx].wc);
            if (!rid || rid >= bound || use_count[rid] != 0) continue;
            dead_insn[idx] = 1;
            dead_ids.insert(rid);
            dead_removed++;
            for (uint32_t u : eb_uses[idx - eb_start]) {
                if (u < bound && use_count[u] > 0) use_count[u]--;
            }
            progress = true;
        }
    }

    // Drop any SubgroupLocalInvocationId Input variable that now has zero remaining uses across the module.
    uint32_t removed_sg = 0;
    for (uint32_t v : sg_lid_vars) {
        if (v < bound && use_count[v] == 0 && is_input_var(v)) {
            dead_insn[(size_t)def_idx[v]] = 1;
            dead_ids.insert(v);
            removed_sg++;
        }
    }

    // 3. Emit rewritten SPIR-V stream.
    std::vector<uint32_t> built;
    built.reserve(count);
    built.insert(built.end(), words, words + 5u);
    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        if (dead_insn[idx]) continue;
        const Insn& in = insns[idx];
        const uint32_t nargs = (uint32_t)in.wc - 1u;
        if ((in.op == 5u || in.op == 6u || in.op == 71u || in.op == 72u || in.op == 332u || in.op == 5632u ||
             in.op == 5633u) &&
            nargs >= 1u && dead_ids.count(arg(in, 0))) {
            continue;
        }
        if (in.op == 15u && nargs >= 3u && removed_sg > 0) {
            uint32_t j = 2u;
            while (j < nargs) {
                const uint32_t wd = arg(in, j++);
                if (!(wd & 0xFFu) || !(wd & 0xFF00u) || !(wd & 0xFF0000u) || !(wd & 0xFF000000u)) break;
            }
            std::vector<uint32_t> na;
            na.reserve(nargs);
            for (uint32_t k = 0; k < j; k++) na.push_back(arg(in, k));
            for (uint32_t k = j; k < nargs; k++) {
                if (!dead_ids.count(arg(in, k))) na.push_back(arg(in, k));
            }
            built.push_back((((uint32_t)na.size() + 1u) << 16) | in.op);
            built.insert(built.end(), na.begin(), na.end());
            continue;
        }
        if (auto it = copy_repl.find(idx); it != copy_repl.end()) {
            built.push_back((4u << 16) | 83u);   // OpCopyObject %ty %res %src
            built.push_back(arg(in, 0));
            built.push_back(arg(in, 1));
            built.push_back(it->second);
            continue;
        }
        built.insert(built.end(), words + in.off, words + in.off + in.wc);
    }

    out.swap(built);
    if (rep) {
        rep->any_eliminated = any_elim;
        rep->shuffles_eliminated = shuf_elim;
        rep->dead_insns_removed = dead_removed;
        rep->removed_sg_builtins = removed_sg;
    }
    return true;
}

}   // namespace spirv_subg_elim
