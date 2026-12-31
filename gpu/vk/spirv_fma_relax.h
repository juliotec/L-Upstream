// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot, RX_VK_SPIRV_FMA_RELAX) Structural in-memory SPIR-V NoContraction relaxation for compute and non-DepthReplacing
// fragment shaders, strictly preserving SignedZeroInfNanPreserve and excluding vertex/mesh/tessellation/geometry/coopmat stages.
//
// Translated SPIR-V decorates individual float arithmetic ops with OpDecorate %id NoContraction, blocking FMA fusion
// (v_fma_f32) and related algebraic combines on AMD RDNA compilers. Stripping NoContraction on vertex, mesh-fallback, or
// DepthReplacing fragment shaders risks Z-fighting or depth mismatch against depth prepasses. This pass uses purely structural
// SPIR-V predicates:
// - Plain GLCompute (no CooperativeMatrix capability, <= 65536 words, PushConstant block has no f32 member and <= 1 u64 member
//   so Task/Mesh fallback compute stages are excluded structurally).
// - Non-DepthReplacing Fragment (<= 100000 words, no DepthReplacing execution mode).
//
// Plain C++ over SPIR-V words, no Vulkan. Runs right before vkCreateShaderModule (vk_draw.cpp extern_guarded_shader_module)
// so cached program records and LONGSHOT_SHADER_STAMP stay untouched. gpu/vk/tests/program/spirv_fma_relax.cpp tests it.
#pragma once

#include <cstddef>
#include <cstdint>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace spirv_fma_relax {

/// Tag XORed into longshot_module_ids.bin's stamp while RX_VK_SPIRV_FMA_RELAX is active.
constexpr uint64_t kModuleIdsTag = 0x666d6172656c3031ull;   // ("fmarel01")

constexpr uint32_t kMagic = 0x07230203u;
constexpr size_t kMinWords = 6u;
constexpr size_t kMaxComputeWords = 65536u;
constexpr size_t kMaxFragWords = 100000u;

constexpr uint32_t kHotComputeMinNoContraction = 50u;
constexpr uint32_t kHeavyComputeMinNoContraction = 500u;
constexpr uint32_t kHotFragMaxLocationInputs = 2u;
constexpr uint32_t kHotFragMinNoContraction = 150u;

enum class Mode : uint8_t {
    Off = 0,
    Heavy = 1,   // compute >= 500 NoContraction only
    Hot = 2,     // compute >= 50 NoContraction + fullscreen fragment (<= 2 Location inputs, >= 150 NoContraction, !DepthReplacing)
    All = 3,     // all eligible plain non-coopmat compute + non-DepthReplacing fragment (still excluding vertex/mesh-fallback)
};

struct Report {
    uint32_t stripped_nc = 0;
    bool is_compute = false;
    bool is_fragment = false;
};

struct HeaderStats {
    uint32_t exec_model = UINT32_MAX;   // 4 = Fragment, 5 = GLCompute
    uint32_t entry_count = 0;
    uint32_t no_contraction = 0;
    uint32_t loc_inputs = 0;
    bool depth_replacing = false;
    bool has_coopmat = false;
    bool has_software_mma = false;
    bool looks_mesh_fallback = false;
};

/// Scans the SPIR-V header (up to the first OpFunction) with minimal work and classifies stage & structural predicates.
inline HeaderStats scan_header(const uint32_t* code, size_t words) {
    HeaderStats s{};
    if (!code || words < kMinWords || code[0] != kMagic) return s;

    size_t i = 5u;
    bool has_push_const = false;
    while (i < words) {
        const uint32_t wc = code[i] >> 16;
        const uint16_t op = (uint16_t)(code[i] & 0xFFFFu);
        if (wc == 0u || i + wc > words) return HeaderStats{};
        if (op == 54u) break;   // OpFunction: all capabilities, entry points, modes, decorations, types, and globals precede it
        if (op == 15u && wc >= 3u) {
            s.entry_count++;
            s.exec_model = code[i + 1u];
        } else if (op == 16u && wc >= 3u && code[i + 2u] == 12u) {   // OpExecutionMode DepthReplacing
            s.depth_replacing = true;
        } else if (op == 17u && wc >= 2u) {                          // OpCapability
            const uint32_t cap = code[i + 1u];
            if (cap == 6022u || cap == 5357u || cap == 6912u) s.has_coopmat = true;   // CooperativeMatrixKHR/NV, DotProductFloat16AccFloat32VALVE
        } else if (op == 71u && wc == 3u && code[i + 2u] == 42u) {    // OpDecorate %id NoContraction
            s.no_contraction++;
        } else if (op == 59u && wc >= 4u && code[i + 3u] == 9u) {     // OpVariable StorageClass PushConstant (9)
            has_push_const = true;
        }
        i += wc;
    }

    if (s.entry_count != 1u || s.no_contraction == 0u) return s;
    const bool is_frag = s.exec_model == 4u;
    const bool is_comp = s.exec_model == 5u;
    if (!is_frag && !is_comp) return s;

    if (is_frag) {
        std::unordered_set<uint32_t> loc_ids;
        size_t p = 5u;
        while (p < words) {
            const uint32_t wc = code[p] >> 16;
            const uint16_t op = (uint16_t)(code[p] & 0xFFFFu);
            if (wc == 0u || p + wc > words || op == 54u) break;
            if (op == 71u && wc >= 3u && code[p + 2u] == 30u) loc_ids.insert(code[p + 1u]);
            else if (op == 59u && wc >= 4u && code[p + 3u] == 1u && loc_ids.count(code[p + 2u])) s.loc_inputs++;
            p += wc;
        }
    } else if (is_comp) {
        // Structurally exclude:
        // 1. Task/Mesh fallback GLCompute stages: Eden's DefineRescalingInputPushConstant() emits an f32 downfactor member
        //    (only for non-Compute stages) AND >= 2 u64 members (payload + records, plus optional indirect input) on every
        //    mesh-fallback stage, whereas plain Compute shaders have no f32 and at most 1 u64 (guest_pages).
        // 2. Software-MMA compute shaders (mma_software.h DefineSoftwareMma): emit a DontInline OpFunction with signature
        //    (u32x4, u32x2, u32x2) -> u32x2 whose OpFConvert/OpFma NoContraction decorations keep f16 rounding bit-exact.
        std::unordered_set<uint32_t> u32_types, u32x2_types, u32x4_types, mma_fn_types;
        std::unordered_set<uint32_t> u64_types;
        std::unordered_set<uint32_t> f32_types;
        std::unordered_map<uint32_t, uint32_t> ptr_pointee;
        std::unordered_map<uint32_t, std::vector<uint32_t>> struct_members;
        std::vector<uint32_t> pc_ptr_types;
        size_t p = 5u;
        while (p < words) {
            const uint32_t wc = code[p] >> 16;
            const uint16_t op = (uint16_t)(code[p] & 0xFFFFu);
            if (wc == 0u || p + wc > words || op == 54u) break;
            if (op == 21u && wc >= 4u && code[p + 2u] == 32u && code[p + 3u] == 0u) {   // OpTypeInt %id 32 0
                u32_types.insert(code[p + 1u]);
            } else if (op == 23u && wc >= 4u && u32_types.count(code[p + 2u])) {        // OpTypeVector %id %u32 N
                if (code[p + 3u] == 2u) u32x2_types.insert(code[p + 1u]);
                else if (code[p + 3u] == 4u) u32x4_types.insert(code[p + 1u]);
            } else if (op == 33u && wc == 6u && u32x2_types.count(code[p + 2u]) && u32x4_types.count(code[p + 3u]) &&
                       u32x2_types.count(code[p + 4u]) && u32x2_types.count(code[p + 5u])) {
                mma_fn_types.insert(code[p + 1u]);
            } else if (has_push_const) {
                if (op == 21u && wc >= 4u && code[p + 2u] == 64u) {        // OpTypeInt %id 64 ...
                    u64_types.insert(code[p + 1u]);
                } else if (op == 22u && wc >= 3u && code[p + 2u] == 32u) { // OpTypeFloat %id 32
                    f32_types.insert(code[p + 1u]);
                } else if (op == 30u && wc >= 2u) {                        // OpTypeStruct %id member0 ...
                    auto& v = struct_members[code[p + 1u]];
                    v.assign(code + p + 2u, code + p + wc);
                } else if (op == 32u && wc >= 4u && code[p + 2u] == 9u) {  // OpTypePointer %id PushConstant %pointee
                    ptr_pointee[code[p + 1u]] = code[p + 3u];
                } else if (op == 59u && wc >= 4u && code[p + 3u] == 9u) {  // OpVariable %ptr_ty %id PushConstant
                    pc_ptr_types.push_back(code[p + 1u]);
                }
            }
            p += wc;
        }
        if (!mma_fn_types.empty()) {
            size_t fp = p;
            while (fp < words) {
                const uint32_t wc = code[fp] >> 16;
                const uint16_t op = (uint16_t)(code[fp] & 0xFFFFu);
                if (wc == 0u || fp + wc > words) break;
                if (op == 54u && wc == 5u && (code[fp + 3u] & 2u) != 0 && mma_fn_types.count(code[fp + 4u])) {
                    s.has_software_mma = true;
                    break;
                }
                fp += wc;
            }
        }
        for (uint32_t pt : pc_ptr_types) {
            const auto pit = ptr_pointee.find(pt);
            if (pit == ptr_pointee.end()) continue;
            const auto sit = struct_members.find(pit->second);
            if (sit == struct_members.end()) continue;
            uint32_t n_u64 = 0, n_f32 = 0;
            for (uint32_t mt : sit->second) {
                if (u64_types.count(mt)) n_u64++;
                if (f32_types.count(mt)) n_f32++;
            }
            if (n_u64 >= 2u || n_f32 >= 1u) {
                s.looks_mesh_fallback = true;
                break;
            }
        }
    }
    return s;
}

inline bool eligible(Mode mode, const HeaderStats& s, size_t words) {
    if (mode == Mode::Off || s.entry_count != 1u || s.no_contraction == 0u) return false;
    if (s.exec_model == 5u) {   // GLCompute
        if (words > kMaxComputeWords || s.has_coopmat || s.looks_mesh_fallback) return false;
        if (s.has_software_mma) return false;
        if (mode == Mode::Heavy) return s.no_contraction >= kHeavyComputeMinNoContraction;
        if (mode == Mode::Hot) return s.no_contraction >= kHotComputeMinNoContraction;
        return true;   // Mode::All
    }
    if (s.exec_model == 4u) {   // Fragment
        if (words > kMaxFragWords || s.depth_replacing) return false;
        if (mode == Mode::Heavy) return false;
        if (mode == Mode::Hot) return s.loc_inputs <= kHotFragMaxLocationInputs && s.no_contraction >= kHotFragMinNoContraction;
        return true;   // Mode::All
    }
    return false;
}

/// Strips OpDecorate %id NoContraction (preserving SignedZeroInfNanPreserve and all other decorations/instructions) when the
/// module satisfies `mode`'s structural predicates. Zero allocation when rejected.
inline bool relax(const uint32_t* code, size_t words, Mode mode, std::vector<uint32_t>& out, Report* rep = nullptr) {
    if (rep) *rep = {};
    if (mode == Mode::Off || !code || words < kMinWords || code[0] != kMagic) return false;
    const HeaderStats s = scan_header(code, words);
    if (!eligible(mode, s, words)) return false;

    // Never strip NoContraction from OpFConvert (op 115): software precision-narrowing round trips rely on it.
    std::unordered_set<uint32_t> fconvert_ids;
    for (size_t p = 5u; p < words;) {
        const uint32_t wc = code[p] >> 16;
        const uint16_t op = (uint16_t)(code[p] & 0xFFFFu);
        if (wc == 0u || p + wc > words) return false;
        if (op == 115u && wc == 4u) fconvert_ids.insert(code[p + 2u]);
        p += wc;
    }

    out.clear();
    out.reserve(words);
    out.insert(out.end(), code, code + 5u);
    size_t i = 5u;
    uint32_t stripped = 0;
    while (i < words) {
        const uint32_t wc = code[i] >> 16;
        const uint16_t op = (uint16_t)(code[i] & 0xFFFFu);
        if (wc == 0u || i + wc > words) {
            out.clear();
            return false;
        }
        if (op == 54u) {   // OpFunction: all decorations precede the first function
            out.insert(out.end(), code + i, code + words);
            break;
        }
        if (op == 71u && wc == 3u && code[i + 2u] == 42u && fconvert_ids.count(code[i + 1u])) {
            out.insert(out.end(), code + i, code + i + wc);
            i += wc;
            continue;
        }
        if (op == 71u && wc == 3u && code[i + 2u] == 42u) {   // OpDecorate %id NoContraction
            stripped++;
        } else {
            out.insert(out.end(), code + i, code + i + wc);
        }
        i += wc;
    }
    if (!stripped) {
        out.clear();
        return false;
    }
    if (rep) {
        rep->stripped_nc = stripped;
        rep->is_compute = s.exec_model == 5u;
        rep->is_fragment = s.exec_model == 4u;
    }
    return true;
}

}   // namespace spirv_fma_relax
