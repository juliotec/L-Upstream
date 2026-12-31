// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) Shared SPIR-V instruction/operand walker and page-table helper equivalence check for load-time passes.
// Plain C++20 over SPIR-V words, no Vulkan.
#pragma once

#include <algorithm>
#include <cstdint>
#include <initializer_list>
#include <unordered_map>
#include <vector>

#include "spirv_operands.h"

namespace spirv_pass_common {

// Bumped whenever shared SPIR-V walker / helper logic changes so spirv_module_ids_tag() invalidates warm caches.
inline constexpr uint64_t kModuleIdsTag = 0x737076636f6d3031ull;   // "spvcom01"

struct Insn {
    uint16_t op = 0;
    uint16_t wc = 0;
    uint32_t off = 0;
};

inline uint32_t result_id_of(const uint32_t* w, uint32_t wc) {
    if (wc < 2u) return 0u;
    const char* f = spirv_operands::of((uint16_t)(w[0] & 0xFFFFu));
    if (!f || !f[0]) return 0u;
    if (f[0] == 'R') return w[1];
    if (f[0] == 'T' && f[1] == 'R' && wc >= 3u) return w[2];
    return 0u;
}

inline bool has_type_and_result(uint16_t op) {
    const char* f = spirv_operands::of(op);
    return f && f[0] == 'T' && f[1] == 'R';
}

inline void emit(std::vector<uint32_t>& out, uint16_t op, std::initializer_list<uint32_t> ops) {
    out.push_back((((uint32_t)ops.size() + 1u) << 16) | op);
    for (uint32_t v : ops) out.push_back(v);
}

inline void emit_vec(std::vector<uint32_t>& out, uint16_t op, const std::vector<uint32_t>& ops) {
    out.push_back((((uint32_t)ops.size() + 1u) << 16) | op);
    for (uint32_t v : ops) out.push_back(v);
}

/// Returns the word width (1 or 2) of OpSwitch's case literals from the selector's OpTypeInt width, or 0 if unknown/invalid.
inline uint32_t switch_literal_words(const std::vector<Insn>& insns, const std::vector<int32_t>& def_idx,
                                     const uint32_t* code, uint32_t bound, const Insn& in) {
    if (in.op != 251u || in.wc < 3u) return 0u;
    if (in.wc == 3u) return 1u;
    const uint32_t sel = code[in.off + 1u];
    if (sel == 0u || sel >= bound || def_idx[sel] < 0) return 0u;
    const Insn& sd = insns[(size_t)def_idx[sel]];
    const char* k = spirv_operands::of(sd.op);
    if (!k || k[0] != 'T' || sd.wc < 2u) return 0u;
    const uint32_t ty = code[sd.off + 1u];
    if (ty == 0u || ty >= bound || def_idx[ty] < 0) return 0u;
    const Insn& td = insns[(size_t)def_idx[ty]];
    if (td.op != 21u || td.wc != 4u) return 0u;   // OpTypeInt
    const uint32_t bits = code[td.off + 2u];
    if (bits == 8u || bits == 16u || bits == 32u) return 1u;
    if (bits == 64u) return 2u;
    return 0u;
}

/// Walks every SSA/label ID operand of SPIR-V instruction `w[0..wc)`, invoking `f(word_idx, id, is_result_def)`.
/// Correctly handles 32-bit and 64-bit OpSwitch case literals via `switch_lit_words` (returning false on malformed/unknown ops).
template <class F>
inline bool walk_ids(const uint32_t* w, uint32_t wc, uint32_t switch_lit_words, F&& f) {
    if (wc < 1u) return false;
    const uint16_t op = (uint16_t)(w[0] & 0xFFFFu);
    if (op == 16u || op == 71u || op == 5632u) {
        if (wc < 3u) return false;
        f(1u, w[1], false);
        return true;
    }
    if (op == 72u || op == 5633u) {
        if (wc < 4u) return false;
        f(1u, w[1], false);
        return true;
    }
    if (op == 331u || op == 332u) {
        if (wc < 3u) return false;
        f(1u, w[1], false);
        for (uint32_t i = 3u; i < wc; i++) f(i, w[i], false);
        return true;
    }
    if (op == 251u) {
        if (wc < 3u) return false;
        f(1u, w[1], false);
        f(2u, w[2], false);
        if (wc == 3u) return true;
        if (switch_lit_words != 1u && switch_lit_words != 2u) return false;
        const uint32_t step = switch_lit_words + 1u;
        if ((wc - 3u) % step != 0u) return false;
        for (uint32_t i = 3u; i < wc; i += step) f(i + switch_lit_words, w[i + switch_lit_words], false);
        return true;
    }
    const char* k = spirv_operands::of(op);
    if (!k) return false;
    uint32_t i = 1u;
    for (const char* p = k; *p; p++) {
        const char c = *p;
        const bool many = p[1] == '*', opt = p[1] == '?';
        if (many || opt) p++;
        do {
            if (i >= wc) {
                if (many || opt) break;
                return false;
            }
            switch (c) {
            case 'T': f(i, w[i], false); i++; break;
            case 'R': f(i, w[i], true); i++; break;
            case 'i': f(i, w[i], false); i++; break;
            case 'l':
            case 'e': i++; break;
            case 's': {
                bool nul = false;
                while (i < wc) {
                    const uint32_t x = w[i++];
                    if (!(x & 0xFFu) || !(x & 0xFF00u) || !(x & 0xFF0000u) || !(x & 0xFF000000u)) {
                        nul = true;
                        break;
                    }
                }
                if (!nul) return false;
                break;
            }
            case 'c': i = wc; break;
            case 'P':
                if (i + 1u >= wc) return false;
                f(i, w[i], false); i++;
                f(i, w[i], false); i++;
                break;
            case 'Q':
                if (i + 1u >= wc) return false;
                i++;
                f(i, w[i], false); i++;
                break;
            case 'q':
                if (i + 1u >= wc) return false;
                f(i, w[i], false); i++;
                i++;
                break;
            case 'M': {
                const uint32_t m = w[i++];
                if (m & ~0x3Fu) return false;
                if (m & 0x2u) { if (i >= wc) return false; i++; }
                if (m & 0x8u) { if (i >= wc) return false; f(i, w[i], false); i++; }
                if (m & 0x10u) { if (i >= wc) return false; f(i, w[i], false); i++; }
                break;
            }
            case 'G': {
                const uint32_t m = w[i++];
                if (m & ~0x17FFFu) return false;
                for (uint32_t b = 0; b < 17u; b++) {
                    if (!(m & (1u << b)) || (b >= 10u && b <= 14u)) continue;
                    const uint32_t reps = (b == 2u) ? 2u : 1u;
                    for (uint32_t r = 0; r < reps; r++) {
                        if (i >= wc) return false;
                        f(i, w[i], false); i++;
                    }
                }
                break;
            }
            case 'L': {
                const uint32_t m = w[i++];
                if (m & ~0x1FFu) return false;
                for (uint32_t b = 3u; b <= 8u; b++) {
                    if (m & (1u << b)) {
                        if (i >= wc) return false;
                        i++;
                    }
                }
                break;
            }
            default: return false;
            }
        } while (many && i < wc);
    }
    return i == wc;
}

/// Verifies that two matched 43-instruction guest page-table load helpers (starting at `ts` and `hs`) execute the exact
/// same 31-instruction page-table walk (same opcodes, types, page-table variable/field, and shift/window constants).
inline bool page_walk_matches(const std::vector<Insn>& insns, const uint32_t* code,
                              const std::unordered_map<uint32_t, uint64_t>& const_vals, uint32_t ts, uint32_t hs) {
    if (ts + 33u >= insns.size() || hs + 33u >= insns.size()) return false;
    auto arg = [&](const Insn& in, uint32_t k) -> uint32_t { return code[in.off + 1u + k]; };
    std::unordered_map<uint32_t, uint32_t> h_to_t;
    h_to_t[arg(insns[hs + 1u], 1u)] = arg(insns[ts + 1u], 1u);
    for (uint32_t k = 3u; k <= 33u; k++) {
        const Insn& ti = insns[ts + k];
        const Insn& hi = insns[hs + k];
        if (ti.op != hi.op || ti.wc != hi.wc || arg(ti, 0u) != arg(hi, 0u)) return false;
        const uint32_t nargs = (uint32_t)ti.wc - 1u;
        const uint32_t id_hi = (ti.op == 81u || ti.op == 61u) ? std::min(nargs, 3u) : nargs;
        for (uint32_t j = 2u; j < nargs; j++) {
            uint32_t hw = arg(hi, j);
            const uint32_t tw = arg(ti, j);
            if (j < id_hi) {
                if (const auto it = h_to_t.find(hw); it != h_to_t.end()) hw = it->second;
            }
            if (hw != tw) {
                if (j >= id_hi) return false;
                const auto it_h = const_vals.find(hw), it_t = const_vals.find(tw);
                if (it_h == const_vals.end() || it_t == const_vals.end() || it_h->second != it_t->second) return false;
            }
        }
        h_to_t[arg(hi, 1u)] = arg(ti, 1u);
    }
    return true;
}

}   // namespace spirv_pass_common
