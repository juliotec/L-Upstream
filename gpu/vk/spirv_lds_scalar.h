// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_SPIRV_LDS_SCALAR) Promotes provably thread-private Workgroup scalar arrays in compute SPIR-V to Function
// variables, and drops any now-vacuous WorkgroupMemory subgroup barrier when no subgroup operation or call can follow it.
//
// Some translated compute shaders allocate a Workgroup array (`u32[N]` / `f32[N]`) solely as per-invocation scratch space,
// addressing it as `(linear_local_id * stride + 4 * slot) >> 2` with `0 <= slot < stride / 4`. Keeping that scratch in shared
// memory wastes LDS capacity, limits workgroup occupancy on GPUs with small LDS/CU budgets, and forces the Ampere lowering's
// synthetic STS->LDS subgroup barrier (`OpControlBarrier(Subgroup, Subgroup, AcquireRelease | WorkgroupMemory)`) inside hot
// loops. When the pass proves every live access is strictly invocation-private and in-bounds, rewriting those accesses to
// per-slot Function variables eliminates the shared allocation and lets the driver's compiler keep the slots in registers.
//
// Plain C++ over SPIR-V words, no Vulkan. Runs right before vkCreateShaderModule (vk_draw.cpp extern_guarded_shader_module)
// so cached program records and LONGSHOT_SHADER_STAMP stay untouched. gpu/vk/tests/program/spirv_lds_scalar.cpp tests it.
#pragma once

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "spirv_operands.h"
#include "spirv_pass_common.h"

namespace spirv_lds_scalar {

/// Tag XORed into longshot_module_ids.bin's stamp while RX_VK_SPIRV_LDS_SCALAR is enabled, so module identifiers learned from
/// raw SPIR-V never bypass the rewrite on warm caches and turning the switch off never reuses scalarized module identifiers.
constexpr uint64_t kModuleIdsTag = 0x6c64737363616c32ull;   // ("ldsscal2")

constexpr uint32_t kMagic = 0x07230203u;
constexpr uint32_t kMaxBound = 1u << 24;
constexpr size_t kMaxWords = 100000u;   // matches spirv_profile::kMinWords: avoid multi-second cold compiles on huge shaders
constexpr uint32_t kMaxSlots = 16u;
constexpr uint32_t kMaxWorkgroupSize = 65536u;

// SPIR-V opcodes and enum values used by the pass (SPIR-V 1.6 core specification)
constexpr uint16_t kOpName = 5;
constexpr uint16_t kOpMemberName = 6;
constexpr uint16_t kOpEntryPoint = 15;
constexpr uint16_t kOpExecutionMode = 16;
constexpr uint16_t kOpTypeInt = 21;
constexpr uint16_t kOpTypeFloat = 22;
constexpr uint16_t kOpTypeArray = 28;
constexpr uint16_t kOpTypePointer = 32;
constexpr uint16_t kOpConstant = 43;
constexpr uint16_t kOpFunction = 54;
constexpr uint16_t kOpFunctionEnd = 56;
constexpr uint16_t kOpFunctionCall = 57;
constexpr uint16_t kOpVariable = 59;
constexpr uint16_t kOpLoad = 61;
constexpr uint16_t kOpStore = 62;
constexpr uint16_t kOpAccessChain = 65;
constexpr uint16_t kOpInBoundsAccessChain = 66;
constexpr uint16_t kOpDecorate = 71;
constexpr uint16_t kOpMemberDecorate = 72;
constexpr uint16_t kOpCompositeExtract = 81;
constexpr uint16_t kOpCopyObject = 83;
constexpr uint16_t kOpBitcast = 124;
constexpr uint16_t kOpIAdd = 128;
constexpr uint16_t kOpIMul = 132;
constexpr uint16_t kOpShiftRightLogical = 194;
constexpr uint16_t kOpShiftRightArithmetic = 195;
constexpr uint16_t kOpShiftLeftLogical = 196;
constexpr uint16_t kOpControlBarrier = 224;
constexpr uint16_t kOpPhi = 245;
constexpr uint16_t kOpLabel = 248;
constexpr uint16_t kOpBranch = 249;
constexpr uint16_t kOpBranchConditional = 250;
constexpr uint16_t kOpSwitch = 251;
constexpr uint16_t kOpKill = 252;
constexpr uint16_t kOpReturn = 253;
constexpr uint16_t kOpReturnValue = 254;
constexpr uint16_t kOpUnreachable = 255;
constexpr uint16_t kOpExecutionModeId = 331;
constexpr uint16_t kOpDecorateId = 332;
constexpr uint16_t kOpTerminateInvocation = 4416;
constexpr uint16_t kOpDecorateString = 5632;
constexpr uint16_t kOpMemberDecorateString = 5633;

constexpr uint32_t kExecModelGLCompute = 5;
constexpr uint32_t kExecModeLocalSize = 17;
constexpr uint32_t kExecModeLocalSizeId = 38;
constexpr uint32_t kStorageInput = 1;
constexpr uint32_t kStorageWorkgroup = 4;
constexpr uint32_t kStorageFunction = 7;
constexpr uint32_t kDecArrayStride = 6;
constexpr uint32_t kDecBuiltIn = 11;
constexpr uint32_t kDecVolatile = 21;
constexpr uint32_t kBuiltInLocalInvocationId = 27;
constexpr uint32_t kBuiltInLocalInvocationIndex = 29;
constexpr uint32_t kScopeSubgroup = 3;
constexpr uint32_t kMemSemSubgroupWorkgroup = 0x108u;   // AcquireRelease (0x8) | WorkgroupMemory (0x100)

struct Report {
    uint32_t slots = 0;
    uint32_t barriers_removed = 0;
    uint32_t dead_helpers = 0;
};

namespace detail {

using spirv_pass_common::Insn;
using spirv_pass_common::result_id_of;
using spirv_pass_common::switch_literal_words;

inline bool is_group_or_subgroup_op(uint16_t op) {
    return (op >= 264u && op <= 297u) ||       // OpGroup*
           (op >= 333u && op <= 366u) ||       // OpGroupNonUniform*
           (op >= 4456u && op <= 4460u) ||     // OpType/Load/Store/MulAdd CooperativeMatrixKHR
           op == 5296u ||                      // OpGroupNonUniformPartitionEXT
           op == 5574u ||                      // OpSubgroupShuffleXorINTEL
           (op >= 6405u && op <= 6408u);       // OpGroup*KHR
}

inline bool is_terminator_op(uint16_t op) {
    return (op >= kOpBranch && op <= kOpUnreachable) || op == kOpTerminateInvocation;
}

template <class F>
inline bool walk_ids(const uint32_t* w, uint32_t wc, uint32_t switch_lit_words, F&& f) {
    return spirv_pass_common::walk_ids(w, wc, switch_lit_words,
                                       [&](uint32_t, uint32_t id, bool is_res) { f(id, is_res); });
}

inline bool is_int_width(const std::vector<Insn>& insns, const std::vector<int32_t>& def_idx, const uint32_t* words,
                         uint32_t bound, uint32_t type_id, uint32_t want_bits) {
    if (type_id == 0 || type_id >= bound || def_idx[type_id] < 0) return false;
    const Insn& d = insns[(size_t)def_idx[type_id]];
    return d.op == kOpTypeInt && d.wc == 4u && words[d.off + 2u] == want_bits;
}

inline bool is_scalar32_type(const std::vector<Insn>& insns, const std::vector<int32_t>& def_idx, const uint32_t* words,
                             uint32_t bound, uint32_t type_id) {
    if (type_id == 0 || type_id >= bound || def_idx[type_id] < 0) return false;
    const Insn& d = insns[(size_t)def_idx[type_id]];
    if (d.op == kOpTypeInt && d.wc == 4u && words[d.off + 2u] == 32u) return true;
    if (d.op == kOpTypeFloat && (d.wc == 3u || d.wc == 4u) && words[d.off + 2u] == 32u) return true;
    return false;
}

inline bool get_const_u32(const std::vector<Insn>& insns, const std::vector<int32_t>& def_idx, const uint32_t* words,
                          uint32_t bound, uint32_t id, uint32_t& val) {
    if (id == 0 || id >= bound || def_idx[id] < 0) return false;
    const Insn& d = insns[(size_t)def_idx[id]];
    if (d.op != kOpConstant || d.wc != 4u) return false;
    if (!is_int_width(insns, def_idx, words, bound, words[d.off + 1u], 32u)) return false;
    val = words[d.off + 3u];
    return true;
}

}   // namespace detail

/// Attempts to scalarize a single thread-private Workgroup scalar array in a compute SPIR-V module.
/// Returns true and writes the rewritten SPIR-V into `out` only when every safety invariant is proven;
/// otherwise returns false and leaves `out` untouched.
inline bool scalarize(const uint32_t* words, size_t count, std::vector<uint32_t>& out, Report* report = nullptr) {
    if (!words || count < 6u || count > kMaxWords || words[0] != kMagic) return false;
    uint32_t bound = words[3];
    if (bound == 0 || bound > kMaxBound) return false;

    // Fast zero-allocation pre-scan of the header and global declarations before the first OpFunction.
    // Non-compute modules and modules without exactly one Workgroup OpVariable bail out immediately.
    uint32_t entry_count = 0, entry_fn = 0;
    uint32_t wg_var = 0, wg_var_count = 0;
    uint32_t wg_x = 0, wg_y = 0, wg_z = 0;
    bool has_local_size = false;
    {
        size_t at = 5u;
        while (at < count) {
            const uint32_t wc = words[at] >> 16;
            const uint16_t op = (uint16_t)(words[at] & 0xFFFFu);
            if (wc == 0 || wc > count - at) return false;
            if (op == kOpFunction) break;
            if (op == kOpEntryPoint) {
                entry_count++;
                if (entry_count > 1u || wc < 4u || words[at + 1u] != kExecModelGLCompute) return false;
                entry_fn = words[at + 2u];
            } else if (op == kOpExecutionMode && wc == 6u && words[at + 2u] == kExecModeLocalSize) {
                if (entry_fn && words[at + 1u] == entry_fn) {
                    wg_x = words[at + 3u];
                    wg_y = words[at + 4u];
                    wg_z = words[at + 5u];
                    has_local_size = true;
                }
            } else if (op == kOpExecutionModeId && wc >= 3u && words[at + 2u] == kExecModeLocalSizeId) {
                return false;   // runtime/specialization-constant local size: not statically proven
            } else if (op == kOpVariable && wc >= 4u && words[at + 3u] == kStorageWorkgroup) {
                if (wc != 4u) return false;   // Workgroup variable with initializer
                wg_var = words[at + 2u];
                wg_var_count++;
                if (wg_var_count > 1u) return false;
            }
            at += wc;
        }
    }
    if (entry_count != 1u || !entry_fn || wg_var_count != 1u || !wg_var || !has_local_size) return false;
    if (wg_x == 0 || wg_y == 0 || wg_z == 0) return false;
    const uint64_t wg_xy = (uint64_t)wg_x * (uint64_t)wg_y;
    if (wg_xy > kMaxWorkgroupSize) return false;
    const uint64_t wg_total = wg_xy * (uint64_t)wg_z;
    if (wg_total == 0 || wg_total > kMaxWorkgroupSize) return false;

    // Full linear parse of all instructions, definitions, decorations, and function boundaries.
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
    std::unordered_map<uint32_t, std::pair<uint32_t, uint32_t>> fn_ranges;
    std::unordered_map<uint32_t, std::vector<uint32_t>> fn_callees;
    std::unordered_set<uint32_t> local_id_vars;
    std::unordered_set<uint32_t> local_idx_vars;
    uint32_t cur_fn = 0, cur_fn_start = 0;

    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const Insn& in = insns[idx];
        const uint32_t rid = detail::result_id_of(words + in.off, in.wc);
        if (rid != 0) {
            if (rid >= bound || def_idx[rid] >= 0) return false;
            def_idx[rid] = (int32_t)idx;
        }
        if (in.op == kOpFunction) {
            if (cur_fn != 0 || in.wc != 5u) return false;
            cur_fn = arg(in, 1);
            cur_fn_start = idx;
        } else if (in.op == kOpFunctionEnd) {
            if (cur_fn == 0 || in.wc != 1u) return false;
            fn_ranges[cur_fn] = {cur_fn_start, idx};
            cur_fn = 0;
        } else if (in.op == kOpFunctionCall) {
            if (cur_fn == 0 || in.wc < 4u) return false;
            fn_callees[cur_fn].push_back(arg(in, 2));
        } else if (in.op == kOpVariable && cur_fn != 0 && in.wc >= 4u && arg(in, 2) == kStorageWorkgroup) {
            return false;   // Workgroup variable inside function body is invalid
        } else if (in.op == kOpEntryPoint && idx > 0) {
            // Confirm no second OpEntryPoint appeared after OpFunction
            if (arg(in, 1) != entry_fn) return false;
        } else if (in.op == kOpDecorate && in.wc >= 4u && arg(in, 1) == kDecBuiltIn) {
            if (arg(in, 2) == kBuiltInLocalInvocationId) local_id_vars.insert(arg(in, 0));
            else if (arg(in, 2) == kBuiltInLocalInvocationIndex) local_idx_vars.insert(arg(in, 0));
        }
    }
    if (cur_fn != 0) return false;
    if (entry_fn >= bound || !fn_ranges.count(entry_fn)) return false;
    if (wg_var >= bound || def_idx[wg_var] < 0) return false;
    const auto [entry_start, entry_end] = fn_ranges[entry_fn];

    // Confirm entry_fn has a body (at least one OpLabel) and compute live functions reachable from entry_fn.
    bool entry_has_label = false;
    for (uint32_t idx = entry_start; idx <= entry_end; idx++) {
        if (insns[idx].op == kOpLabel) {
            entry_has_label = true;
            break;
        }
    }
    if (!entry_has_label) return false;

    std::unordered_set<uint32_t> live_fns;
    {
        std::vector<uint32_t> stack = {entry_fn};
        live_fns.insert(entry_fn);
        while (!stack.empty()) {
            const uint32_t f = stack.back();
            stack.pop_back();
            auto it = fn_callees.find(f);
            if (it == fn_callees.end()) continue;
            for (uint32_t callee : it->second) {
                if (callee == entry_fn) return false;   // recursive call to entry point
                if (live_fns.insert(callee).second) stack.push_back(callee);
            }
        }
    }

    // Verify wg_var has type OpTypePointer Workgroup (OpTypeArray scalar32 N) with constant N > 0.
    uint32_t wg_ptr_type = 0, arr_id = 0, elem_type = 0, arr_len = 0;
    {
        const Insn& dv = insns[(size_t)def_idx[wg_var]];
        if (dv.op != kOpVariable || dv.wc != 4u || arg(dv, 2) != kStorageWorkgroup) return false;
        wg_ptr_type = arg(dv, 0);
        if (wg_ptr_type == 0 || wg_ptr_type >= bound || def_idx[wg_ptr_type] < 0) return false;
        const Insn& dp = insns[(size_t)def_idx[wg_ptr_type]];
        if (dp.op != kOpTypePointer || dp.wc != 4u || arg(dp, 1) != kStorageWorkgroup) return false;
        arr_id = arg(dp, 2);
        if (arr_id == 0 || arr_id >= bound || def_idx[arr_id] < 0) return false;
        const Insn& da = insns[(size_t)def_idx[arr_id]];
        if (da.op != kOpTypeArray || da.wc != 4u) return false;
        elem_type = arg(da, 1);
        if (!detail::is_scalar32_type(insns, def_idx, words, bound, elem_type)) return false;
        if (!detail::get_const_u32(insns, def_idx, words, bound, arg(da, 2), arr_len)) return false;
        if (arr_len == 0 || (arr_len & 0x80000000u) != 0) return false;
    }

    // Check decorations on wg_var and arr_id.
    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const Insn& in = insns[idx];
        if (in.op == kOpDecorate && in.wc >= 3u) {
            if (arg(in, 0) == wg_var && arg(in, 1) == kDecVolatile) return false;
            if (arg(in, 0) == arr_id && arg(in, 1) == kDecArrayStride) {
                if (in.wc < 4u || arg(in, 2) != 4u) return false;
            }
        } else if ((in.op == kOpDecorateId || in.op == kOpDecorateString) && in.wc >= 3u && arg(in, 0) == wg_var) {
            return false;
        }
    }

    // Map each instruction index inside a function to its owning function ID.
    auto owner_fn = [&](uint32_t idx) -> uint32_t {
        if (idx >= entry_start && idx <= entry_end) return entry_fn;
        for (const auto& [fid, rng] : fn_ranges) {
            if (idx >= rng.first && idx <= rng.second) return fid;
        }
        return 0;
    };

    // Inspect EVERY reference to wg_var across the entire module via spirv_operands.h.
    // Every non-decoration/non-entry-point reference must be a 1-index Op[InBounds]AccessChain inside a function.
    struct AcInfo {
        uint32_t idx;
        uint32_t res_id;
        uint32_t idx_id;
    };
    std::vector<AcInfo> entry_acs;
    std::unordered_set<uint32_t> dead_fns;
    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const Insn& in = insns[idx];
        if (in.op == kOpVariable && idx == (uint32_t)def_idx[wg_var]) continue;
        if (in.op == kOpName && in.wc >= 3u && arg(in, 0) == wg_var) continue;
        if (in.op == kOpDecorate && in.wc >= 3u && arg(in, 0) == wg_var) continue;
        if (in.op == kOpEntryPoint) continue;
        if ((in.op == kOpAccessChain || in.op == kOpInBoundsAccessChain) && in.wc == 5u && arg(in, 2) == wg_var) {
            const uint32_t owner = owner_fn(idx);
            if (!owner) return false;
            if (owner != entry_fn) {
                if (live_fns.count(owner)) return false;   // live helper accesses wg_var
                dead_fns.insert(owner);
            } else {
                // Verify the access chain result pointer type is ptr(Workgroup, elem_type).
                const uint32_t ac_ptr_ty = arg(in, 0);
                if (ac_ptr_ty == 0 || ac_ptr_ty >= bound || def_idx[ac_ptr_ty] < 0) return false;
                const Insn& dp = insns[(size_t)def_idx[ac_ptr_ty]];
                if (dp.op != kOpTypePointer || dp.wc != 4u || arg(dp, 1) != kStorageWorkgroup || arg(dp, 2) != elem_type) {
                    return false;
                }
                entry_acs.push_back({idx, arg(in, 1), arg(in, 3)});
            }
            continue;
        }
        bool refs_wg = false;
        const uint32_t sw_w = detail::switch_literal_words(insns, def_idx, words, bound, in);
        if (!detail::walk_ids(words + in.off, in.wc, sw_w, [&](uint32_t id, bool is_res) {
                if (!is_res && id == wg_var) refs_wg = true;
            })) {
            return false;
        }
        if (refs_wg) return false;
    }
    if (entry_acs.empty()) return false;

    // Trace every access chain's index to (single_root + 4 * slot) >> 2, separating phi back-edge cycles from invalid edges.
    constexpr uint32_t kCycle = 0xFFFFFFFEu;
    constexpr uint32_t kInvalid = 0xFFFFFFFFu;
    std::unordered_set<uint32_t> phi_visiting;
    auto trace_root = [&](auto& self, uint32_t vid) -> uint32_t {
        if (vid == 0 || vid >= bound || def_idx[vid] < 0) return kInvalid;
        const Insn& d = insns[(size_t)def_idx[vid]];
        if (d.op == kOpCopyObject && d.wc == 4u) return self(self, arg(d, 2));
        if (d.op != kOpPhi) return vid;
        if (!phi_visiting.insert(vid).second) return kCycle;
        uint32_t found = 0;
        if (d.wc < 5u || ((d.wc - 3u) & 1u) != 0) {
            phi_visiting.erase(vid);
            return kInvalid;
        }
        for (uint32_t k = 2u; k + 1u < (uint32_t)(d.wc - 1u); k += 2u) {
            const uint32_t t = self(self, arg(d, k));
            if (t == kCycle) continue;
            if (t == kInvalid) {
                phi_visiting.erase(vid);
                return kInvalid;
            }
            if (found == 0) found = t;
            else if (found != t) {
                phi_visiting.erase(vid);
                return kInvalid;
            }
        }
        phi_visiting.erase(vid);
        return found ? found : kInvalid;
    };

    std::unordered_map<uint32_t, uint32_t> ac_slot;
    uint32_t single_root = 0, max_slot = 0;
    for (const AcInfo& ac : entry_acs) {
        if (ac.idx_id == 0 || ac.idx_id >= bound || def_idx[ac.idx_id] < 0) return false;
        const Insn& sh = insns[(size_t)def_idx[ac.idx_id]];
        uint32_t sh_amt = 0;
        if ((sh.op != kOpShiftRightLogical && sh.op != kOpShiftRightArithmetic) || sh.wc != 5u) return false;
        if (!detail::is_int_width(insns, def_idx, words, bound, arg(sh, 0), 32u)) return false;
        if (!detail::get_const_u32(insns, def_idx, words, bound, arg(sh, 3), sh_amt) || sh_amt != 2u) return false;
        uint32_t base = arg(sh, 2), slot = 0;
        if (base == 0 || base >= bound || def_idx[base] < 0) return false;
        const Insn& bd = insns[(size_t)def_idx[base]];
        if (bd.op == kOpIAdd && bd.wc == 5u && detail::is_int_width(insns, def_idx, words, bound, arg(bd, 0), 32u)) {
            uint32_t c = 0;
            if (detail::get_const_u32(insns, def_idx, words, bound, arg(bd, 3), c) && (c & 3u) == 0) {
                base = arg(bd, 2);
                slot = c >> 2;
            } else if (detail::get_const_u32(insns, def_idx, words, bound, arg(bd, 2), c) && (c & 3u) == 0) {
                base = arg(bd, 3);
                slot = c >> 2;
            } else {
                return false;
            }
        }
        phi_visiting.clear();
        const uint32_t root = trace_root(trace_root, base);
        if (root == 0 || root == kCycle || root == kInvalid) return false;
        if (single_root != 0 && single_root != root) return false;
        single_root = root;
        ac_slot[ac.res_id] = slot;
        if (slot > max_slot) max_slot = slot;
    }

    // Verify single_root is defined in entry_fn as tid * stride (OpIMul or OpShiftLeftLogical) with 4 <= stride <= 64.
    if (single_root == 0 || single_root >= bound || def_idx[single_root] < 0) return false;
    const uint32_t root_idx = (uint32_t)def_idx[single_root];
    if (root_idx < entry_start || root_idx > entry_end) return false;
    const Insn& rd = insns[root_idx];
    uint32_t stride = 0, tid_id = 0;
    if (rd.op == kOpIMul && rd.wc == 5u && detail::is_int_width(insns, def_idx, words, bound, arg(rd, 0), 32u)) {
        uint32_t c = 0;
        if (detail::get_const_u32(insns, def_idx, words, bound, arg(rd, 3), c)) {
            stride = c;
            tid_id = arg(rd, 2);
        } else if (detail::get_const_u32(insns, def_idx, words, bound, arg(rd, 2), c)) {
            stride = c;
            tid_id = arg(rd, 3);
        } else {
            return false;
        }
    } else if (rd.op == kOpShiftLeftLogical && rd.wc == 5u &&
               detail::is_int_width(insns, def_idx, words, bound, arg(rd, 0), 32u)) {
        uint32_t s = 0;
        if (!detail::get_const_u32(insns, def_idx, words, bound, arg(rd, 3), s) || s < 2u || s > 6u) return false;
        stride = 1u << s;
        tid_id = arg(rd, 2);
    } else {
        return false;
    }
    if (stride == 0 || (stride & 3u) != 0) return false;
    const uint32_t n_slots = stride >> 2;
    if (n_slots == 0 || n_slots > kMaxSlots || max_slot >= n_slots) return false;

    // Prove tid_id is strictly injective across all invocations of the workgroup (LocalInvocationIndex, or an injective
    // mixed-radix affine combination of LocalInvocationId components) and compute its upper bound max_tid.
    auto is_input_var = [&](uint32_t vid) -> bool {
        if (vid == 0 || vid >= bound || def_idx[vid] < 0) return false;
        const Insn& d = insns[(size_t)def_idx[vid]];
        return d.op == kOpVariable && d.wc == 4u && arg(d, 2) == kStorageInput;
    };
    auto is_local_index_expr = [&](auto& self, uint32_t vid, int depth) -> bool {
        if (depth > 8 || vid == 0 || vid >= bound || def_idx[vid] < 0) return false;
        const Insn& d = insns[(size_t)def_idx[vid]];
        if ((d.op == kOpCopyObject || d.op == kOpBitcast) && d.wc == 4u &&
            detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            return self(self, arg(d, 2), depth + 1);
        }
        if (d.op == kOpLoad && d.wc >= 4u && detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            const uint32_t ptr = arg(d, 2);
            return local_idx_vars.count(ptr) != 0 && is_input_var(ptr);
        }
        return false;
    };
    struct Affine3 {
        uint64_t c[3] = {0, 0, 0};
    };
    auto eval_local_id_affine = [&](auto& self, uint32_t vid, Affine3& a, int depth) -> bool {
        if (depth > 16 || vid == 0 || vid >= bound || def_idx[vid] < 0) return false;
        const Insn& d = insns[(size_t)def_idx[vid]];
        if ((d.op == kOpCopyObject || d.op == kOpBitcast) && d.wc == 4u &&
            detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            return self(self, arg(d, 2), a, depth + 1);
        }
        if (d.op == kOpCompositeExtract && d.wc == 5u &&
            detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            const uint32_t comp = arg(d, 3);
            if (comp > 2u) return false;
            const uint32_t vec_id = arg(d, 2);
            if (vec_id == 0 || vec_id >= bound || def_idx[vec_id] < 0) return false;
            const Insn& ld = insns[(size_t)def_idx[vec_id]];
            if (ld.op != kOpLoad || ld.wc < 4u) return false;
            const uint32_t ptr = arg(ld, 2);
            if (!local_id_vars.count(ptr) || !is_input_var(ptr)) return false;
            a = {};
            a.c[comp] = 1u;
            return true;
        }
        if (d.op == kOpLoad && d.wc >= 4u && detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            const uint32_t ptr = arg(d, 2);
            if (ptr == 0 || ptr >= bound || def_idx[ptr] < 0) return false;
            const Insn& ac = insns[(size_t)def_idx[ptr]];
            uint32_t comp = 0;
            if ((ac.op == kOpAccessChain || ac.op == kOpInBoundsAccessChain) && ac.wc == 5u &&
                local_id_vars.count(arg(ac, 2)) && is_input_var(arg(ac, 2)) &&
                detail::get_const_u32(insns, def_idx, words, bound, arg(ac, 3), comp) && comp <= 2u) {
                a = {};
                a.c[comp] = 1u;
                return true;
            }
            return false;
        }
        if (d.op == kOpIAdd && d.wc == 5u && detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            Affine3 lhs, rhs;
            if (!self(self, arg(d, 2), lhs, depth + 1) || !self(self, arg(d, 3), rhs, depth + 1)) return false;
            for (int i = 0; i < 3; i++) {
                if (lhs.c[i] > (1ull << 24) || rhs.c[i] > (1ull << 24)) return false;
                a.c[i] = lhs.c[i] + rhs.c[i];
            }
            return true;
        }
        if (d.op == kOpIMul && d.wc == 5u && detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            uint32_t k = 0, src = 0;
            if (detail::get_const_u32(insns, def_idx, words, bound, arg(d, 3), k)) src = arg(d, 2);
            else if (detail::get_const_u32(insns, def_idx, words, bound, arg(d, 2), k)) src = arg(d, 3);
            else return false;
            if (k == 0 || k > (1u << 20)) return false;
            Affine3 sub;
            if (!self(self, src, sub, depth + 1)) return false;
            for (int i = 0; i < 3; i++) {
                if (sub.c[i] > (1ull << 20)) return false;
                a.c[i] = sub.c[i] * k;
            }
            return true;
        }
        if (d.op == kOpShiftLeftLogical && d.wc == 5u &&
            detail::is_int_width(insns, def_idx, words, bound, arg(d, 0), 32u)) {
            uint32_t s = 0;
            if (!detail::get_const_u32(insns, def_idx, words, bound, arg(d, 3), s) || s > 20u) return false;
            Affine3 sub;
            if (!self(self, arg(d, 2), sub, depth + 1)) return false;
            for (int i = 0; i < 3; i++) {
                if (sub.c[i] > (1ull << 20)) return false;
                a.c[i] = sub.c[i] << s;
            }
            return true;
        }
        return false;
    };

    uint64_t max_tid = 0;
    if (is_local_index_expr(is_local_index_expr, tid_id, 0)) {
        max_tid = wg_total - 1u;
    } else {
        Affine3 af;
        if (!eval_local_id_affine(eval_local_id_affine, tid_id, af, 0)) return false;
        const uint32_t dims[3] = {wg_x, wg_y, wg_z};
        std::array<std::pair<uint64_t, uint32_t>, 3> active{};
        size_t n_active = 0;
        for (int i = 0; i < 3; i++) {
            if (dims[i] > 1u) active[n_active++] = {af.c[i], dims[i]};
        }
        if (n_active >= 2u && active[1] < active[0]) std::swap(active[0], active[1]);
        if (n_active == 3u) {
            if (active[2] < active[1]) std::swap(active[1], active[2]);
            if (active[1] < active[0]) std::swap(active[0], active[1]);
        }
        uint64_t max_below = 0;
        for (size_t i = 0; i < n_active; i++) {
            const uint64_t coef = active[i].first;
            const uint64_t extent = active[i].second;
            if (coef <= max_below) return false;   // non-injective: two distinct invocations collide
            if (coef > (1ull << 24)) return false;
            max_below += coef * (extent - 1u);
            if (max_below > (1ull << 24)) return false;
        }
        max_tid = max_below;
    }
    // Guarantee zero 32-bit signed/unsigned wrap (even under OpShiftRightArithmetic) and strict in-bounds indexing.
    if ((max_tid + 1u) * (uint64_t)stride > 0x7FFFFFFFull) return false;
    if ((max_tid + 1u) * (uint64_t)n_slots > (uint64_t)arr_len) return false;

    // Verify EVERY use of every entry_acs result across the module is strictly OpLoad (pointer) or OpStore (pointer),
    // with no Volatile / MakePointerAvailable / MakePointerVisible / NonPrivatePointer memory operands.
    auto safe_mem_operands = [&](const Insn& in, uint32_t mask_arg_idx, uint32_t forbidden_bits) -> bool {
        if (in.wc <= mask_arg_idx + 1u) return true;
        const uint32_t mask = arg(in, mask_arg_idx);
        if (mask & forbidden_bits) return false;
        if ((mask & 0x2u) != 0) {   // Aligned
            if (in.wc <= mask_arg_idx + 2u) return false;
            const uint32_t align = arg(in, mask_arg_idx + 1u);
            if (align == 0 || align > 4u || (align & (align - 1u)) != 0) return false;
        }
        return true;
    };

    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        const Insn& in = insns[idx];
        if ((in.op == kOpAccessChain || in.op == kOpInBoundsAccessChain) && in.wc == 5u && ac_slot.count(arg(in, 1))) {
            continue;
        }
        if (in.op == kOpName && in.wc >= 3u && ac_slot.count(arg(in, 0))) continue;
        if (in.op == kOpDecorate && in.wc >= 3u && ac_slot.count(arg(in, 0))) {
            if (arg(in, 1) == kDecVolatile) return false;
            continue;
        }
        bool uses_ac = false;
        const uint32_t sw_w = detail::switch_literal_words(insns, def_idx, words, bound, in);
        if (!detail::walk_ids(words + in.off, in.wc, sw_w, [&](uint32_t id, bool is_res) {
                if (!is_res && ac_slot.count(id)) uses_ac = true;
            })) {
            return false;
        }
        if (!uses_ac) continue;
        if (idx < entry_start || idx > entry_end) return false;
        if (in.op == kOpLoad && in.wc >= 4u && arg(in, 0) == elem_type && ac_slot.count(arg(in, 2))) {
            if (!safe_mem_operands(in, 3u, 0x31u)) return false;   // forbid Volatile(0x1)|MakePointerVisible(0x10)|NonPrivate(0x20)
            continue;
        }
        if (in.op == kOpStore && in.wc >= 3u && ac_slot.count(arg(in, 0)) && !ac_slot.count(arg(in, 1))) {
            if (!safe_mem_operands(in, 2u, 0x29u)) return false;   // forbid Volatile(0x1)|MakePointerAvailable(0x8)|NonPrivate(0x20)
            continue;
        }
        return false;
    }

    // Transitively include any unreachable function that calls a dead helper so no dangling OpFunctionCall survives.
    bool grew = true;
    while (grew) {
        grew = false;
        for (const auto& [fid, callees] : fn_callees) {
            if (dead_fns.count(fid)) continue;
            for (uint32_t callee : callees) {
                if (dead_fns.count(callee)) {
                    if (live_fns.count(fid)) return false;
                    dead_fns.insert(fid);
                    grew = true;
                    break;
                }
            }
        }
    }

    // Collect all dead instructions and all dead IDs, then verify zero surviving instructions reference any dead ID.
    std::unordered_set<uint32_t> dead_ids;
    dead_ids.insert(wg_var);
    for (const auto& [rid, _] : ac_slot) dead_ids.insert(rid);
    std::vector<uint8_t> dead_insn(insns.size(), 0);
    for (uint32_t fid : dead_fns) {
        const auto [s, e] = fn_ranges[fid];
        for (uint32_t k = s; k <= e; k++) {
            dead_insn[k] = 1;
            const uint32_t rid = detail::result_id_of(words + insns[k].off, insns[k].wc);
            if (rid != 0) dead_ids.insert(rid);
        }
    }
    for (const AcInfo& ac : entry_acs) dead_insn[ac.idx] = 1;

    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        if (dead_insn[idx]) continue;
        const Insn& in = insns[idx];
        if (in.op == kOpVariable && idx == (uint32_t)def_idx[wg_var]) continue;
        if (in.op == kOpEntryPoint) continue;
        if ((in.op == kOpName || in.op == kOpMemberName || in.op == kOpDecorate || in.op == kOpMemberDecorate ||
             in.op == kOpDecorateString || in.op == kOpMemberDecorateString) &&
            in.wc >= 3u && dead_ids.count(arg(in, 0))) {
            continue;
        }
        if (in.op == kOpDecorateId && in.wc >= 3u && dead_ids.count(arg(in, 0))) continue;
        if (in.op == kOpLoad && in.wc >= 4u && ac_slot.count(arg(in, 2))) continue;
        if (in.op == kOpStore && in.wc >= 3u && ac_slot.count(arg(in, 0))) continue;
        bool dangling = false;
        const uint32_t sw_w = detail::switch_literal_words(insns, def_idx, words, bound, in);
        if (!detail::walk_ids(words + in.off, in.wc, sw_w, [&](uint32_t id, bool is_res) {
                if (!is_res && dead_ids.count(id)) dangling = true;
            })) {
            return false;
        }
        if (dangling) return false;
    }

    // Identify dead synthetic WorkgroupMemory subgroup barriers in entry_fn via forward CFG reachability.
    // Once wg_var is promoted to Function scope, no Workgroup variable remains in the module; a barrier with
    // (Subgroup, Subgroup, AcquireRelease | WorkgroupMemory) has no memory left to order, and can only be
    // observed as an execution barrier if a subgroup/group op or OpFunctionCall is reachable after it.
    std::vector<uint8_t> dead_barrier(insns.size(), 0);
    uint32_t barriers_removed = 0;
    {
        struct Block {
            uint32_t start = 0, end = 0;
            bool has_sg_or_call = false;
            std::vector<uint32_t> succs;
        };
        std::vector<Block> blocks;
        std::unordered_map<uint32_t, uint32_t> label_to_block;
        std::vector<uint32_t> insn_block(entry_end - entry_start + 1u, UINT32_MAX);
        bool cfg_ok = true;

        for (uint32_t idx = entry_start; idx <= entry_end; idx++) {
            const Insn& in = insns[idx];
            if (in.op == kOpLabel && in.wc == 2u) {
                const uint32_t bi = (uint32_t)blocks.size();
                label_to_block[arg(in, 0)] = bi;
                blocks.push_back({idx, idx, false, {}});
            }
            if (!blocks.empty()) {
                blocks.back().end = idx;
                insn_block[idx - entry_start] = (uint32_t)blocks.size() - 1u;
                if (in.op == kOpFunctionCall || detail::is_group_or_subgroup_op(in.op)) blocks.back().has_sg_or_call = true;
            }
        }
        for (Block& b : blocks) {
            uint32_t term_idx = b.end;
            if (term_idx == entry_end && insns[term_idx].op == kOpFunctionEnd && term_idx > b.start) term_idx--;
            const Insn& t = insns[term_idx];
            if (!detail::is_terminator_op(t.op)) {
                cfg_ok = false;
                break;
            }
            auto add_succ = [&](uint32_t lbl) {
                auto it = label_to_block.find(lbl);
                if (it == label_to_block.end()) cfg_ok = false;
                else b.succs.push_back(it->second);
            };
            if (t.op == kOpBranch && t.wc == 2u) {
                add_succ(arg(t, 0));
            } else if (t.op == kOpBranchConditional && t.wc >= 4u) {
                add_succ(arg(t, 1));
                add_succ(arg(t, 2));
            } else if (t.op == kOpSwitch && t.wc >= 3u) {
                add_succ(arg(t, 1));
                const uint32_t sw_w = detail::switch_literal_words(insns, def_idx, words, bound, t);
                if (t.wc > 3u && sw_w != 1u && sw_w != 2u) {
                    cfg_ok = false;
                    break;
                }
                if (t.wc > 3u) {
                    const uint32_t step = sw_w + 1u;
                    for (uint32_t w = 3u; w < t.wc; w += step) add_succ(words[t.off + w + sw_w]);
                }
            }
        }
        if (cfg_ok && !blocks.empty()) {
            std::vector<uint8_t> visited(blocks.size(), 0);
            std::vector<uint32_t> stack;
            for (uint32_t idx = entry_start; idx <= entry_end; idx++) {
                const Insn& in = insns[idx];
                if (in.op != kOpControlBarrier || in.wc != 4u) continue;
                uint32_t sc = 0, msc = 0, sem = 0;
                if (!detail::get_const_u32(insns, def_idx, words, bound, arg(in, 0), sc) ||
                    !detail::get_const_u32(insns, def_idx, words, bound, arg(in, 1), msc) ||
                    !detail::get_const_u32(insns, def_idx, words, bound, arg(in, 2), sem)) {
                    continue;
                }
                if (sc != kScopeSubgroup || msc != kScopeSubgroup || sem != kMemSemSubgroupWorkgroup) continue;
                const uint32_t bi = insn_block[idx - entry_start];
                if (bi == UINT32_MAX) continue;
                bool reachable = false;
                for (uint32_t k = idx + 1u; k <= blocks[bi].end; k++) {
                    if (insns[k].op == kOpFunctionCall || detail::is_group_or_subgroup_op(insns[k].op)) {
                        reachable = true;
                        break;
                    }
                }
                if (!reachable) {
                    std::fill(visited.begin(), visited.end(), 0);
                    stack.clear();
                    for (uint32_t s : blocks[bi].succs) {
                        if (!visited[s]) {
                            visited[s] = 1;
                            stack.push_back(s);
                        }
                    }
                    while (!stack.empty() && !reachable) {
                        const uint32_t u = stack.back();
                        stack.pop_back();
                        if (blocks[u].has_sg_or_call) {
                            reachable = true;
                            break;
                        }
                        for (uint32_t v : blocks[u].succs) {
                            if (!visited[v]) {
                                visited[v] = 1;
                                stack.push_back(v);
                            }
                        }
                    }
                }
                if (!reachable) {
                    dead_barrier[idx] = 1;
                    barriers_removed++;
                }
            }
        }
    }

    // Allocate Function pointer type and one Function variable per actually-accessed slot (sorted by slot index).
    std::vector<uint32_t> used_slots;
    used_slots.reserve(n_slots);
    for (const auto& [_, s] : ac_slot) used_slots.push_back(s);
    std::sort(used_slots.begin(), used_slots.end());
    used_slots.erase(std::unique(used_slots.begin(), used_slots.end()), used_slots.end());

    const uint32_t ptr_fn_elem = bound++;
    std::array<uint32_t, kMaxSlots> slot_var{};
    for (uint32_t s : used_slots) slot_var[s] = bound++;

    // Emit rewritten SPIR-V module.
    std::vector<uint32_t> built;
    built.reserve(count + 4u + used_slots.size() * 4u);
    built.push_back(words[0]);
    built.push_back(words[1]);
    built.push_back(words[2]);
    built.push_back(bound);
    built.push_back(words[4]);

    bool inserted_ptr = false, inserted_vars = false;
    for (uint32_t idx = 0; idx < (uint32_t)insns.size(); idx++) {
        if (dead_insn[idx] || dead_barrier[idx]) continue;
        const Insn& in = insns[idx];
        const uint32_t nargs = (uint32_t)in.wc - 1u;
        if ((in.op == kOpName || in.op == kOpMemberName || in.op == kOpDecorate || in.op == kOpMemberDecorate ||
             in.op == kOpDecorateId || in.op == kOpDecorateString || in.op == kOpMemberDecorateString) &&
            nargs >= 1u && dead_ids.count(arg(in, 0))) {
            continue;
        }
        if (in.op == kOpEntryPoint && nargs >= 3u) {
            uint32_t j = 2u;
            while (j < nargs) {
                const uint32_t wd = arg(in, j++);
                if (!(wd & 0xFFu) || !(wd & 0xFF00u) || !(wd & 0xFF0000u) || !(wd & 0xFF000000u)) break;
            }
            std::vector<uint32_t> na;
            na.reserve(nargs);
            for (uint32_t k = 0; k < j; k++) na.push_back(arg(in, k));
            for (uint32_t k = j; k < nargs; k++) {
                if (arg(in, k) != wg_var) na.push_back(arg(in, k));
            }
            built.push_back((((uint32_t)na.size() + 1u) << 16) | in.op);
            built.insert(built.end(), na.begin(), na.end());
            continue;
        }
        if (in.op == kOpVariable && idx == (uint32_t)def_idx[wg_var]) {
            built.push_back((4u << 16) | kOpTypePointer);
            built.push_back(ptr_fn_elem);
            built.push_back(kStorageFunction);
            built.push_back(elem_type);
            inserted_ptr = true;
            continue;
        }
        const size_t base_out = built.size();
        built.insert(built.end(), words + in.off, words + in.off + in.wc);
        if (in.op == kOpLoad && nargs >= 3u) {
            auto it = ac_slot.find(arg(in, 2));
            if (it != ac_slot.end()) built[base_out + 1u + 2u] = slot_var[it->second];
        } else if (in.op == kOpStore && nargs >= 2u) {
            auto it = ac_slot.find(arg(in, 0));
            if (it != ac_slot.end()) built[base_out + 1u + 0u] = slot_var[it->second];
        }
        if (in.op == kOpLabel && idx >= entry_start && idx <= entry_end && !inserted_vars) {
            for (uint32_t s : used_slots) {
                built.push_back((4u << 16) | kOpVariable);
                built.push_back(ptr_fn_elem);
                built.push_back(slot_var[s]);
                built.push_back(kStorageFunction);
            }
            inserted_vars = true;
        }
    }
    if (!inserted_ptr || !inserted_vars) return false;

    out.swap(built);
    if (report) {
        report->slots = (uint32_t)used_slots.size();
        report->barriers_removed = barriers_removed;
        report->dead_helpers = (uint32_t)dead_fns.size();
    }
    return true;
}

}   // namespace spirv_lds_scalar
