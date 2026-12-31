// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) Tests for gpu/vk/spirv_page_coalesce.h: all-stage 64-bit guest page-table walk coalescing and soundness guards.
#include "check.h"
#include "source_text.h"
#include "spirv_operands.h"
#include "spirv_pass_common.h"

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "cut/spirv_page_coalesce_pass.inc"

namespace {

using Words = std::vector<uint32_t>;

void emit(Words& out, uint16_t op, std::initializer_list<uint32_t> args) {
    out.push_back(((uint32_t)(1u + args.size()) << 16) | op);
    for (uint32_t a : args) out.push_back(a);
}

void emit_str(Words& out, uint16_t op, std::initializer_list<uint32_t> prefix, const char* s,
              std::initializer_list<uint32_t> suffix = {}) {
    const size_t len = std::strlen(s) + 1u;
    const size_t sw = (len + 3u) / 4u;
    out.push_back(((uint32_t)(1u + prefix.size() + sw + suffix.size()) << 16) | op);
    for (uint32_t a : prefix) out.push_back(a);
    for (size_t i = 0; i < sw; i++) {
        uint32_t w = 0;
        for (size_t b = 0; b < 4u && i * 4u + b < len; b++) w |= (uint32_t)(uint8_t)s[i * 4u + b] << (b * 8u);
        out.push_back(w);
    }
    for (uint32_t a : suffix) out.push_back(a);
}

Words wrap_module(uint32_t bound, const Words& body, uint32_t version = 0x00010600u) {
    Words m;
    m.reserve(5u + body.size());
    m.push_back(0x07230203u);
    m.push_back(version);
    m.push_back(0u);
    m.push_back(bound);
    m.push_back(0u);
    m.insert(m.end(), body.begin(), body.end());
    return m;
}

void validate_spirv(const Words& spv) {
#ifdef CHECK_SPIRV_VAL
    TempDir dir;
    const std::string p = dir / "m.spv";
    write_file(p, spv.data(), spv.size() * 4u);
    CHECK(spirv_valid(p));
#else
    (void)spv;
#endif
}

struct BuiltFixture {
    // Fixed IDs shared by the fixture's Eden-like 43-insn page-table helpers and entry function.
    static constexpr uint32_t kVoid = 1;
    static constexpr uint32_t kBool = 2;
    static constexpr uint32_t kU32 = 3;
    static constexpr uint32_t kU64 = 4;
    static constexpr uint32_t kUVec2 = 5;
    static constexpr uint32_t kUVec4 = 6;
    static constexpr uint32_t kFnVoid = 7;
    static constexpr uint32_t kFnU32 = 8;
    static constexpr uint32_t kFnUVec4 = 9;
    static constexpr uint32_t kPcStruct = 10;
    static constexpr uint32_t kPtrPcStruct = 11;
    static constexpr uint32_t kPtrPcU64 = 12;
    static constexpr uint32_t kPcVar = 13;
    static constexpr uint32_t kPsbU64Struct = 14;
    static constexpr uint32_t kPtrPsbU64Struct = 15;
    static constexpr uint32_t kPtrPsbU64 = 16;
    static constexpr uint32_t kPsbU32Struct = 17;
    static constexpr uint32_t kPtrPsbU32Struct = 18;
    static constexpr uint32_t kPtrPsbU32 = 19;
    static constexpr uint32_t kPsbV4Struct = 20;
    static constexpr uint32_t kPtrPsbV4Struct = 21;
    static constexpr uint32_t kPtrPsbV4 = 22;
    static constexpr uint32_t kC0U32 = 23;
    static constexpr uint32_t kC1U32 = 24;
    static constexpr uint32_t kC0U64 = 25;
    static constexpr uint32_t kCFFF = 26;
    static constexpr uint32_t kC12 = 27;
    static constexpr uint32_t kC16 = 28;
    static constexpr uint32_t kC3 = 29;
    static constexpr uint32_t kC0V4 = 30;
    static constexpr uint32_t kU32PairStruct = 31;   // for OpIAddCarry result {u32, u32}
    static constexpr uint32_t kFnUVec2 = 32;
    static constexpr uint32_t kPsbV2Struct = 33;
    static constexpr uint32_t kPtrPsbV2Struct = 34;
    static constexpr uint32_t kPtrPsbV2 = 35;
    static constexpr uint32_t kC0V2 = 36;
    static constexpr uint32_t kPtU32Fn = 40;
    static constexpr uint32_t kPtV4Fn = 90;
    static constexpr uint32_t kSideFxFn = 140;
    static constexpr uint32_t kEntryFn = 150;
    static constexpr uint32_t kUboStruct = 151;
    static constexpr uint32_t kPtrUboStruct = 152;
    static constexpr uint32_t kPtrUboUVec2 = 153;
    static constexpr uint32_t kUboVar = 154;
    static constexpr uint32_t kPtV2Fn = 160;   // 160..200 (43 insns) when cfg.include_uvec2_helper
    static constexpr uint32_t kNextId = 210;
};

// Emit an exact 43-instruction straight-line Eden page-table load helper matching spirv_page_coalesce.h's signature.
void emit_pt_helper(Words& b, uint32_t base_id, uint32_t ret_ty, uint32_t fn_ty, uint32_t ptr_struct_ty,
                    uint32_t ptr_elem_ty, uint32_t zero_ret, uint32_t fn_ctrl = 1u /*Inline*/) {
    using F = BuiltFixture;
    // Indices 0..42 (43 instructions total -> rng.second - rng.first == 42).
    emit(b, 54u, {ret_ty, base_id + 0u, fn_ctrl, fn_ty});                               // 0: OpFunction
    emit(b, 55u, {F::kU64, base_id + 1u});                                              // 1: OpFunctionParameter %addr
    emit(b, 248u, {base_id + 2u});                                                      // 2: OpLabel
    emit(b, 65u, {F::kPtrPcU64, base_id + 3u, F::kPcVar, F::kC0U32});                   // 3: OpAccessChain pt
    emit(b, 61u, {F::kU64, base_id + 4u, base_id + 3u});                                // 4: OpLoad pt_base
    emit(b, 124u, {F::kUVec2, base_id + 5u, base_id + 1u});                             // 5: OpBitcast uvec2
    emit(b, 81u, {F::kU32, base_id + 6u, base_id + 5u, 0u});                            // 6: lo
    emit(b, 81u, {F::kU32, base_id + 7u, base_id + 5u, 1u});                            // 7: hi
    // 8..22: page-table index math (15 instructions, all TR ops).
    emit(b, 199u, {F::kU32, base_id + 8u, base_id + 7u, F::kCFFF});                     // 8
    emit(b, 170u, {F::kBool, base_id + 9u, base_id + 8u, F::kC0U32});                   // 9: OpIEqual
    emit(b, 194u, {F::kU32, base_id + 10u, base_id + 6u, F::kC12});                     // 10: shr 12
    emit(b, 196u, {F::kU32, base_id + 11u, base_id + 10u, F::kC3});                     // 11: shl 3
    emit(b, 113u, {F::kU64, base_id + 12u, base_id + 11u});                             // 12: UConvert
    emit(b, 128u, {F::kU64, base_id + 13u, base_id + 4u, base_id + 12u});               // 13: pt + off
    emit(b, 169u, {F::kU64, base_id + 14u, base_id + 9u, base_id + 13u, base_id + 4u}); // 14: OpSelect
    emit(b, 120u, {F::kPtrPsbU64Struct, base_id + 15u, base_id + 14u});                 // 15: OpConvertUToPtr
    emit(b, 65u, {F::kPtrPsbU64, base_id + 16u, base_id + 15u, F::kC0U32});             // 16: OpAccessChain
    emit(b, 61u, {F::kU64, base_id + 17u, base_id + 16u, 2u, 8u});                      // 17: OpLoad Aligned 8
    emit(b, 171u, {F::kBool, base_id + 18u, base_id + 17u, F::kC0U64});                 // 18: OpINotEqual
    emit(b, 167u, {F::kBool, base_id + 19u, base_id + 9u, base_id + 18u});              // 19: OpLogicalAnd
    emit(b, 169u, {F::kU64, base_id + 20u, base_id + 19u, base_id + 17u, base_id + 4u});// 20: OpSelect
    emit(b, 120u, {F::kPtrPsbU64Struct, base_id + 21u, base_id + 20u});                 // 21: OpConvertUToPtr
    emit(b, 65u, {F::kPtrPsbU64, base_id + 22u, base_id + 21u, F::kC0U32});             // 22: OpAccessChain
    emit(b, 199u, {F::kU32, base_id + 23u, base_id + 6u, F::kCFFF});                    // 23: OpBitwiseAnd & 0xFFF
    emit(b, 113u, {F::kU64, base_id + 24u, base_id + 23u});                             // 24: UConvert
    emit(b, 128u, {F::kU64, base_id + 25u, base_id + 24u, F::kC0U64});                  // 25: IAdd
    emit(b, 128u, {F::kU64, base_id + 26u, base_id + 25u, F::kC0U64});                  // 26: IAdd
    emit(b, 128u, {F::kU64, base_id + 27u, base_id + 26u, F::kC0U64});                  // 27: IAdd
    emit(b, 128u, {F::kU64, base_id + 28u, base_id + 27u, F::kC0U64});                  // 28: IAdd
    emit(b, 128u, {F::kU64, base_id + 29u, base_id + 28u, F::kC0U64});                  // 29: IAdd
    emit(b, 128u, {F::kU64, base_id + 30u, base_id + 29u, F::kC0U64});                  // 30: IAdd
    emit(b, 61u, {F::kU64, base_id + 31u, base_id + 22u, 2u, 8u});                      // 31: OpLoad phys page
    emit(b, 171u, {F::kBool, base_id + 32u, base_id + 31u, F::kC0U64});                 // 32: OpINotEqual 0
    emit(b, 167u, {F::kBool, base_id + 33u, base_id + 19u, base_id + 32u});             // 33: valid
    emit(b, 128u, {F::kU64, base_id + 34u, base_id + 31u, base_id + 24u});              // 34: phys + off
    emit(b, 128u, {F::kU64, base_id + 35u, base_id + 34u, F::kC0U64});                  // 35
    emit(b, 169u, {F::kU64, base_id + 36u, base_id + 33u, base_id + 35u, base_id + 4u});// 36: OpSelect
    emit(b, 120u, {ptr_struct_ty, base_id + 37u, base_id + 36u});                       // 37: OpConvertUToPtr
    emit(b, 65u, {ptr_elem_ty, base_id + 38u, base_id + 37u, F::kC0U32});               // 38: OpAccessChain
    emit(b, 61u, {ret_ty, base_id + 39u, base_id + 38u, 2u, 4u});                       // 39: OpLoad Aligned 4
    emit(b, 169u, {ret_ty, base_id + 40u, base_id + 33u, base_id + 39u, zero_ret});     // 40: OpSelect
    emit(b, 254u, {base_id + 40u});                                                     // 41: OpReturnValue
    emit(b, 56u, {});                                                                   // 42: OpFunctionEnd
}

struct ModuleCfg {
    uint32_t exec_model = 5u;   // 5=GLCompute, 4=Fragment
    uint32_t helper_ctrl = 1u;  // 1=Inline, 2=DontInline
    bool duplicate_entry = false;
    bool include_sidefx_helper = false;
    bool include_uvec2_helper = false;
    bool include_psb_cap = true;
};

// Build a valid SPIR-V header + helpers + caller-supplied entry body; returns full module.
template <class EmitBody>
Words build_test_module(const ModuleCfg& cfg, EmitBody&& emit_body) {
    using F = BuiltFixture;
    Words b;
    emit(b, 17u, {1u});      // Shader
    emit(b, 17u, {11u});     // Int64
    if (cfg.include_psb_cap) emit(b, 17u, {5347u});   // PhysicalStorageBufferAddresses
    if (cfg.include_psb_cap) emit_str(b, 10u, {}, "SPV_KHR_physical_storage_buffer");
    emit(b, 14u, {cfg.include_psb_cap ? 5348u : 0u, 1u});   // PhysicalStorageBuffer64 / Logical, GLSL450
    emit_str(b, 15u, {cfg.exec_model, F::kEntryFn}, "main", {F::kPcVar, F::kUboVar});
    if (cfg.duplicate_entry) emit_str(b, 15u, {cfg.exec_model, F::kEntryFn}, "main2", {F::kPcVar, F::kUboVar});
    if (cfg.exec_model == 5u) emit(b, 16u, {F::kEntryFn, 17u, 8u, 8u, 1u});   // LocalSize
    else if (cfg.exec_model == 4u) emit(b, 16u, {F::kEntryFn, 7u});          // OriginUpperLeft

    // Decorations
    emit(b, 71u, {F::kPcStruct, 2u});            // Block
    emit(b, 72u, {F::kPcStruct, 0u, 35u, 0u});   // Offset 0
    emit(b, 71u, {F::kPsbU64Struct, 2u});
    emit(b, 72u, {F::kPsbU64Struct, 0u, 35u, 0u});
    emit(b, 71u, {F::kPsbU32Struct, 2u});
    emit(b, 72u, {F::kPsbU32Struct, 0u, 35u, 0u});
    emit(b, 71u, {F::kPsbV4Struct, 2u});
    emit(b, 72u, {F::kPsbV4Struct, 0u, 35u, 0u});
    if (cfg.include_uvec2_helper) {
        emit(b, 71u, {F::kPsbV2Struct, 2u});
        emit(b, 72u, {F::kPsbV2Struct, 0u, 35u, 0u});
    }
    emit(b, 71u, {F::kUboStruct, 2u});
    emit(b, 72u, {F::kUboStruct, 0u, 35u, 0u});
    emit(b, 72u, {F::kUboStruct, 1u, 35u, 8u});
    emit(b, 72u, {F::kUboStruct, 2u, 35u, 16u});
    emit(b, 71u, {F::kUboVar, 34u, 0u});   // DescriptorSet 0
    emit(b, 71u, {F::kUboVar, 33u, 0u});   // Binding 0

    // Types & Constants
    emit(b, 19u, {F::kVoid});
    emit(b, 20u, {F::kBool});
    emit(b, 21u, {F::kU32, 32u, 0u});
    emit(b, 21u, {F::kU64, 64u, 0u});
    emit(b, 23u, {F::kUVec2, F::kU32, 2u});
    emit(b, 23u, {F::kUVec4, F::kU32, 4u});
    emit(b, 33u, {F::kFnVoid, F::kVoid});
    emit(b, 33u, {F::kFnU32, F::kU32, F::kU64});
    emit(b, 33u, {F::kFnUVec4, F::kUVec4, F::kU64});
    emit(b, 30u, {F::kPcStruct, F::kU64});
    emit(b, 32u, {F::kPtrPcStruct, 9u, F::kPcStruct});
    emit(b, 32u, {F::kPtrPcU64, 9u, F::kU64});
    emit(b, 59u, {F::kPtrPcStruct, F::kPcVar, 9u});
    emit(b, 30u, {F::kPsbU64Struct, F::kU64});
    emit(b, 32u, {F::kPtrPsbU64Struct, 5349u, F::kPsbU64Struct});
    emit(b, 32u, {F::kPtrPsbU64, 5349u, F::kU64});
    emit(b, 30u, {F::kPsbU32Struct, F::kU32});
    emit(b, 32u, {F::kPtrPsbU32Struct, 5349u, F::kPsbU32Struct});
    emit(b, 32u, {F::kPtrPsbU32, 5349u, F::kU32});
    emit(b, 30u, {F::kPsbV4Struct, F::kUVec4});
    emit(b, 32u, {F::kPtrPsbV4Struct, 5349u, F::kPsbV4Struct});
    emit(b, 32u, {F::kPtrPsbV4, 5349u, F::kUVec4});
    if (cfg.include_uvec2_helper) {
        emit(b, 33u, {F::kFnUVec2, F::kUVec2, F::kU64});
        emit(b, 30u, {F::kPsbV2Struct, F::kUVec2});
        emit(b, 32u, {F::kPtrPsbV2Struct, 5349u, F::kPsbV2Struct});
        emit(b, 32u, {F::kPtrPsbV2, 5349u, F::kUVec2});
    }
    emit(b, 30u, {F::kUboStruct, F::kUVec2, F::kUVec2, F::kUVec2});
    emit(b, 32u, {F::kPtrUboStruct, 2u, F::kUboStruct});
    emit(b, 32u, {F::kPtrUboUVec2, 2u, F::kUVec2});
    emit(b, 59u, {F::kPtrUboStruct, F::kUboVar, 2u});
    emit(b, 30u, {F::kU32PairStruct, F::kU32, F::kU32});

    emit(b, 43u, {F::kU32, F::kC0U32, 0u});
    emit(b, 43u, {F::kU32, F::kC1U32, 1u});
    emit(b, 43u, {F::kU64, F::kC0U64, 0u, 0u});
    emit(b, 43u, {F::kU32, F::kCFFF, 0xFFFu});
    emit(b, 43u, {F::kU32, F::kC12, 12u});
    emit(b, 43u, {F::kU32, F::kC16, 16u});
    emit(b, 43u, {F::kU32, F::kC3, 3u});
    emit(b, 44u, {F::kUVec4, F::kC0V4, F::kC0U32, F::kC0U32, F::kC0U32, F::kC0U32});
    if (cfg.include_uvec2_helper) emit(b, 44u, {F::kUVec2, F::kC0V2, F::kC0U32, F::kC0U32});

    uint32_t next_id = F::kNextId;
    Words extra_consts, entry_insns;
    emit_body(extra_consts, entry_insns, next_id);
    b.insert(b.end(), extra_consts.begin(), extra_consts.end());

    emit_pt_helper(b, F::kPtU32Fn, F::kU32, F::kFnU32, F::kPtrPsbU32Struct, F::kPtrPsbU32, F::kC0U32, cfg.helper_ctrl);
    emit_pt_helper(b, F::kPtV4Fn, F::kUVec4, F::kFnUVec4, F::kPtrPsbV4Struct, F::kPtrPsbV4, F::kC0V4, cfg.helper_ctrl);
    if (cfg.include_uvec2_helper)
        emit_pt_helper(b, F::kPtV2Fn, F::kUVec2, F::kFnUVec2, F::kPtrPsbV2Struct, F::kPtrPsbV2, F::kC0V2, cfg.helper_ctrl);
    if (cfg.include_sidefx_helper) {
        emit(b, 54u, {F::kVoid, F::kSideFxFn, 2u, F::kFnVoid});
        emit(b, 248u, {F::kSideFxFn + 1u});
        emit(b, 253u, {});
        emit(b, 56u, {});
    }

    emit(b, 54u, {F::kVoid, F::kEntryFn, 0u, F::kFnVoid});
    b.insert(b.end(), entry_insns.begin(), entry_insns.end());
    emit(b, 56u, {});
    return wrap_module(next_id, b);
}

uint32_t count_calls_to(const Words& spv, uint32_t callee) {
    uint32_t n = 0;
    size_t i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (op == 57u && wc >= 4u && spv[i + 3u] == callee) n++;
        i += wc;
    }
    return n;
}

uint32_t count_opcode(const Words& spv, uint16_t target_op) {
    uint32_t n = 0;
    size_t i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (op == target_op) n++;
        i += wc;
    }
    return n;
}

bool has_ule_with_const(const Words& spv, uint32_t expected_const) {
    std::unordered_map<uint32_t, uint32_t> u32_consts;
    size_t i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (op == 43u && wc == 4u) u32_consts[spv[i + 2u]] = spv[i + 3u];
        i += wc;
    }
    i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (op == 178u && wc == 5u) {   // OpULessThanEqual
            const auto it = u32_consts.find(spv[i + 4u]);
            if (it != u32_consts.end() && it->second == expected_const) return true;
        }
        i += wc;
    }
    return false;
}

bool entry_call_passes_arg(const Words& spv, uint32_t target_arg_id) {
    bool in_entry = false;
    size_t i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (op == 54u && wc >= 3u) in_entry = (spv[i + 2u] == BuiltFixture::kEntryFn);
        else if (op == 56u) in_entry = false;
        else if (in_entry && op == 57u && wc >= 5u) {
            for (uint32_t k = 4u; k < wc; k++) {
                if (spv[i + k] == target_arg_id) return true;
            }
        }
        i += wc;
    }
    return false;
}

uint32_t count_entry_calls(const Words& spv) {
    uint32_t n = 0;
    bool in_entry = false;
    size_t i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (op == 54u && wc >= 3u) in_entry = (spv[i + 2u] == BuiltFixture::kEntryFn);
        else if (op == 56u) in_entry = false;
        else if (in_entry && op == 57u) n++;
        i += wc;
    }
    return n;
}

// Runs a fixture's entry function on made-up memory. What it reads is what the module's walks and loads give: the page table
// maps the 4 KB page of the low address word to a scattered frame if the high word's low 12 bits are 0, and one page in 8
// is absent. Every value remembers whether it was ever set: an OpUndef may be passed on, but not computed with.
struct Interp {
    struct V {
        uint64_t u = 0;
        bool undef = false;
        std::vector<V> c;
    };
    static constexpr uint64_t kPc = 0x2000u, kUbo = 0x100u, kPt = 1ull << 44, kL2 = 2ull << 44, kFrames = 3ull << 44;
    const Words& m;
    uint32_t ubo[6]{};
    std::unordered_map<uint32_t, V> val;
    std::unordered_map<uint32_t, uint32_t> bits, elems, fns, labels;   // int width, vector size, id -> word offset
    std::unordered_map<uint32_t, uint32_t> elem_ty, ptr_ty;

    static uint64_t mix(uint64_t x) {
        x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9ull;
        x = (x ^ (x >> 27)) * 0x94D049BB133111EBull;
        return x ^ (x >> 31);
    }
    explicit Interp(const Words& mod) : m(mod) {
        bool in_fn = false;
        for (size_t i = 5u; i < m.size(); i += m[i] >> 16) {
            const uint32_t wc = m[i] >> 16, op = m[i] & 0xFFFFu;
            if (op == 21u) bits[m[i + 1u]] = m[i + 2u];
            else if (op == 23u) elem_ty[m[i + 1u]] = m[i + 2u], elems[m[i + 1u]] = m[i + 3u];
            else if (op == 32u) ptr_ty[m[i + 1u]] = m[i + 3u];
            else if (op == 43u) val[m[i + 2u]].u = m[i + 3u] | (wc > 4u ? (uint64_t)m[i + 4u] << 32 : 0ull);
            else if (op == 44u) {
                V v;
                for (uint32_t k = 3u; k < wc; k++) v.c.push_back(val.at(m[i + k]));
                val[m[i + 2u]] = v;
            } else if (op == 1u && !in_fn) val[m[i + 2u]].undef = true;
            else if (op == 59u) val[m[i + 2u]].u = m[i + 2u] == BuiltFixture::kPcVar ? kPc : kUbo;
            else if (op == 54u) fns[m[i + 2u]] = (uint32_t)i, in_fn = true;
            else if (op == 56u) in_fn = false;
            else if (op == 248u) labels[m[i + 1u]] = (uint32_t)i;
        }
    }
    uint64_t load(uint64_t a, uint32_t w) {
        if (a == kPc) return kPt;
        if (a >= kUbo && a < kUbo + 24u) return ubo[(a - kUbo) / 4u];
        if (w == 64u && a >= kPt && a < kPt + (8ull << 20)) return kL2 + (a - kPt);
        if (w == 64u) {
            const uint64_t h = mix(a);
            return h % 8u ? kFrames + ((h >> 8) % (1u << 24)) * 4096u : 0ull;
        }
        return (uint32_t)mix(a);
    }
    V load_ty(uint32_t ty, uint64_t a) {
        V v;
        const auto e = elems.find(ty);
        if (e == elems.end()) v.u = load(a, bits.at(ty));
        else
            for (uint32_t k = 0; k < e->second; k++) v.c.push_back(load_ty(elem_ty.at(ty), a + k * 4u));
        return v;
    }
    uint64_t num(uint32_t id) {
        const V& v = val.at(id);
        if (v.undef || !v.c.empty()) FAIL("computes with a value that was never set: %", id);
        return v.u;
    }
    V call(uint32_t fn, const std::vector<V>& args) {
        size_t i = fns.at(fn), np = 0;
        uint32_t cur = 0, prev = 0;
        auto go = [&](uint32_t l) {
            prev = cur;
            i = labels.at(l);
        };
        for (i += m[i] >> 16;;) {
            const uint32_t* w = &m[i];
            const uint32_t op = w[0] & 0xFFFFu, wc = w[0] >> 16;
            i += wc;
            if (op == 55u) val[w[2]] = args.at(np++);
            else if (op == 248u) {
                cur = w[1];
                // A block's phis read their values together.
                std::vector<std::pair<uint32_t, V>> phis;
                for (; (m[i] & 0xFFFFu) == 245u; i += m[i] >> 16)
                    for (uint32_t k = 3u; k < m[i] >> 16; k += 2u)
                        if (m[i + k + 1u] == prev) phis.push_back({m[i + 2u], val.at(m[i + k])});
                for (auto& [id, v] : phis) val[id] = v;
            } else if (op == 246u || op == 247u) continue;
            else if (op == 249u) go(w[1]);
            else if (op == 250u) go(num(w[1]) ? w[2] : w[3]);
            else if (op == 253u) return {};
            else if (op == 254u) return val.at(w[1]);
            else if (op == 57u) {
                std::vector<V> a;
                for (uint32_t k = 4u; k < wc; k++) a.push_back(val.at(w[k]));
                const V r = call(w[3], a);   // (no recursion, so one table of values is enough)
                val[w[2]] = r;
            } else {
                V r;
                const auto b = bits.find(w[1]);
                auto n = [&](uint32_t k) { return num(w[k]); };
                switch (op) {
                case 61: r = load_ty(w[1], n(3)); break;
                case 65: r.u = n(3) + (n(3) == kUbo ? n(4) * 8u : 0u); break;
                case 80: for (uint32_t k = 3u; k < wc; k++) r.c.push_back(val.at(w[k])); break;
                case 81: r = val.at(w[3]).c.at(w[4]); break;
                case 113: case 120: r.u = n(3); break;
                case 124: {
                    const V& v = val.at(w[3]);
                    if (elems.count(w[1]) && v.c.empty()) r.c = {V{(uint32_t)n(3), false, {}}, V{n(3) >> 32, false, {}}};
                    else if (!v.c.empty()) r.u = v.c[0].u | v.c[1].u << 32;
                    else r = v;
                    break;
                }
                case 128: r.u = n(3) + n(4); break;
                case 130: r.u = n(3) - n(4); break;
                case 132: r.u = n(3) * n(4); break;
                case 149: r.c = {V{(uint32_t)(n(3) + n(4)), false, {}}, V{(n(3) + n(4)) >> 32, false, {}}}; break;
                case 151: r.c = {V{(uint32_t)(n(3) * n(4)), false, {}}, V{(n(3) * n(4)) >> 32, false, {}}}; break;
                case 165: r.u = n(3) != n(4); break;
                case 166: r.u = n(3) | n(4); break;
                case 167: r.u = n(3) & n(4); break;
                case 168: r.u = !n(3); break;
                case 169: r = val.at(n(3) ? w[4] : w[5]); break;
                case 170: r.u = n(3) == n(4); break;
                case 171: r.u = n(3) != n(4); break;
                case 172: r.u = n(3) > n(4); break;
                case 174: r.u = n(3) >= n(4); break;
                case 176: r.u = n(3) < n(4); break;
                case 178: r.u = n(3) <= n(4); break;
                case 194: r.u = n(3) >> n(4); break;
                case 196: r.u = n(3) << n(4); break;
                case 197: r.u = n(3) | n(4); break;
                case 199: r.u = n(3) & n(4); break;
                case 203: r.u = (n(3) >> n(4)) & ((1ull << n(5)) - 1u); break;
                default: FAIL("opcode the interpreter does not know: ", op);
                }
                if (b != bits.end() && b->second == 32u) r.u = (uint32_t)r.u;
                val[w[2]] = r;
            }
        }
    }
};

bool same(const Interp::V& a, const Interp::V& b) {
    if (a.undef || b.undef || a.u != b.u || a.c.size() != b.c.size()) return false;
    for (size_t k = 0; k < a.c.size(); k++)
        if (!same(a.c[k], b.c[k])) return false;
    return true;
}

// Every read of the entry function gives the same value before and after the pass, for bases and roots at and around the
// places where the 32-bit sums wrap and where the span crosses a page.
void check_same_reads(const Words& before, const Words& after) {
    std::vector<uint32_t> reads;
    bool in_entry = false;
    for (size_t i = 5u; i < before.size(); i += before[i] >> 16) {
        const uint32_t op = before[i] & 0xFFFFu;
        if (op == 54u) in_entry = before[i + 2u] == BuiltFixture::kEntryFn;
        else if (in_entry && op == 57u) reads.push_back(before[i + 2u]);
    }
    REQUIRE(reads.size() > 1u);
    const Interp first(before), second(after);
    uint64_t seed = 1u;
    auto rnd = [&](uint32_t n) { return (uint32_t)(Interp::mix(seed++) % n); };
    const uint32_t ends[] = {0u, 0x10000000u, 0x80000000u};
    uint32_t bad = 0;
    for (uint32_t t = 0; t < 800u; t++) {
        const uint32_t root = ends[rnd(3u)] + rnd(160u) - 130u;
        // The high word so that the lower or the upper side of a wrap is mapped, the low word so that a page border is near.
        const uint32_t his[] = {0u, 0u, 0xFFFu, 0xFF0u, 0x1000u};
        const uint32_t ubo[6] = {rnd(1u << 20) * 4096u + 4u * rnd(1024u), his[rnd(5u)], root, 0u, rnd(1u << 30), 0u};
        Interp a = first, b = second;
        std::copy(ubo, ubo + 6, a.ubo);
        std::copy(ubo, ubo + 6, b.ubo);
        a.call(BuiltFixture::kEntryFn, {});
        b.call(BuiltFixture::kEntryFn, {});
        for (uint32_t id : reads) bad += !same(a.val.at(id), b.val.at(id));
    }
    CHECK(bad == 0u);
}

}   // namespace

TEST_CASE("Pattern A coalesces across compute and DontInline fragment stages") {
    using F = BuiltFixture;
    for (uint32_t exec_model : {5u, 4u}) {
        ModuleCfg cfg{};
        cfg.exec_model = exec_model;
        cfg.helper_ctrl = (exec_model == 4u) ? 2u : 1u;   // DontInline on fragment, Inline on compute
        const Words spv = build_test_module(cfg, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c4 = id++, c8 = id++, c12 = id++, c16 = id++, c32 = id++;
            emit(c, 43u, {F::kU64, c4, 4u, 0u});
            emit(c, 43u, {F::kU64, c8, 8u, 0u});
            emit(c, 43u, {F::kU64, c12, 12u, 0u});
            emit(c, 43u, {F::kU64, c16, 16u, 0u});
            emit(c, 43u, {F::kU64, c32, 32u, 0u});
            const uint32_t lbl = id++, ptr = id++, vec = id++, lo = id++, hi = id++, cc = id++, base = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, vec, ptr});
            emit(body, 81u, {F::kU32, lo, vec, 0u});
            emit(body, 81u, {F::kU32, hi, vec, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            for (uint32_t off : {0u, c4, c8, c12, c16, c32}) {
                uint32_t addr = base;
                if (off) {
                    addr = id++;
                    emit(body, 128u, {F::kU64, addr, base, off});
                }
                const uint32_t r = id++;
                emit(body, 57u, {F::kU32, r, F::kPtU32Fn, addr});
            }
            emit(body, 253u, {});
        });
        validate_spirv(spv);
        Words out;
        spirv_page_coalesce::Report rep{};
        REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
        CHECK(rep.total_walks == 6u);
        CHECK(rep.walks_eliminated == 5u);
        CHECK(rep.groups == 1u);
        CHECK(rep.probe6_groups == 0u);
        CHECK(count_calls_to(out, F::kPtU32Fn) == 0u);
        validate_spirv(out);

        // Idempotent: second pass finds no remaining original helper calls.
        Words out2;
        CHECK_FALSE(spirv_page_coalesce::coalesce(out.data(), out.size(), out2, 1u));
    }
}

TEST_CASE("Pattern B burst-6 probe fast path and memory-hazard soundness guard") {
    using F = BuiltFixture;
    const auto build_probe6 = [](bool insert_sidefx_call, bool mismatch_hi) {
        ModuleCfg cfg{};
        cfg.include_sidefx_helper = insert_sidefx_call;
        return build_test_module(cfg, [&](Words& c, Words& body, uint32_t& id) {
            const uint32_t c4 = id++, c32 = id++, c48 = id++, c64 = id++, c68 = id++;
            emit(c, 43u, {F::kU64, c4, 4u, 0u});
            emit(c, 43u, {F::kU64, c32, 32u, 0u});
            emit(c, 43u, {F::kU64, c48, 48u, 0u});
            emit(c, 43u, {F::kU64, c64, 64u, 0u});
            emit(c, 43u, {F::kU64, c68, 68u, 0u});
            const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, v0, ptr0});
            emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
            emit(body, 61u, {F::kUVec2, v1, ptr1});
            const uint32_t blo = id++, bhi = id++, root = id++, idx_k = id++, mul = id++, carry = id++;
            const uint32_t lo = id++, cbit = id++, hsum = id++, hi = id++, cc = id++, base = id++;
            emit(body, 81u, {F::kU32, blo, v0, 0u});
            emit(body, 81u, {F::kU32, bhi, mismatch_hi ? v1 : v0, 1u});
            emit(body, 81u, {F::kU32, root, v1, 0u});
            emit(body, 128u, {F::kU32, idx_k, root, F::kC1U32});
            emit(body, 132u, {F::kU32, mul, idx_k, F::kC16});
            emit(body, 149u, {F::kU32PairStruct, carry, mul, blo});   // OpIAddCarry
            emit(body, 81u, {F::kU32, lo, carry, 0u});
            emit(body, 81u, {F::kU32, cbit, carry, 1u});
            emit(body, 128u, {F::kU32, hsum, F::kC0U32, bhi});
            emit(body, 128u, {F::kU32, hi, hsum, cbit});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});

            const uint32_t offs[6] = {0u, c4, c32, c48, c64, c68};
            const bool is_v4[6] = {false, true, false, false, false, true};
            for (int k = 0; k < 6; k++) {
                if (k == 3 && insert_sidefx_call) {
                    const uint32_t vr = id++;
                    emit(body, 57u, {F::kVoid, vr, F::kSideFxFn});
                }
                uint32_t addr = base;
                if (offs[k]) {
                    addr = id++;
                    emit(body, 128u, {F::kU64, addr, base, offs[k]});
                }
                const uint32_t r = id++;
                emit(body, 57u, {is_v4[k] ? F::kUVec4 : F::kU32, r, is_v4[k] ? F::kPtV4Fn : F::kPtU32Fn, addr});
            }
            emit(body, 253u, {});
        });
    };

    SUBCASE("clean burst-6 triggers fn_probe6 fast path and passes spirv-val") {
        const Words spv = build_probe6(false, false);
        validate_spirv(spv);
        Words out;
        spirv_page_coalesce::Report rep{};
        REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
        CHECK(rep.walks_eliminated == 5u);
        CHECK(rep.groups == 1u);
        CHECK(rep.probe6_groups == 1u);
        validate_spirv(out);
    }

    SUBCASE("intervening side-effect call forbids probe6 hoisting while allowing in-place span coalescing") {
        const Words spv = build_probe6(true, false);
        validate_spirv(spv);
        Words out;
        spirv_page_coalesce::Report rep{};
        REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
        CHECK(rep.walks_eliminated == 5u);
        CHECK(rep.groups == 1u);
        CHECK(rep.probe6_groups == 0u);   // MUST NOT hoist loads across side-effect call!
        validate_spirv(out);
    }

    SUBCASE("Pattern B with mismatched hi base vector is rejected") {
        // Two distinct Pattern B index offsets ((root + 1) * 16 and (root + 2) * 16) with mismatched hi base vector,
        // tested both unmasked and statically masked (no wrap-guard path).
        for (bool mask_root : {false, true}) {
            const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c2 = id++, cmask = id++;
                emit(c, 43u, {F::kU32, c2, 2u});
                emit(c, 43u, {F::kU32, cmask, 0xFFFFu});
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t blo = id++, bhi_bad = id++, raw_root = id++;
                emit(body, 81u, {F::kU32, blo, v0, 0u});
                emit(body, 81u, {F::kU32, bhi_bad, v1, 1u});   // mismatched vector (v1 instead of v0!)
                emit(body, 81u, {F::kU32, raw_root, v1, 0u});
                uint32_t root = raw_root;
                if (mask_root) {
                    root = id++;
                    emit(body, 199u, {F::kU32, root, raw_root, cmask});
                }
                for (uint32_t ck : {F::kC1U32, c2}) {
                    const uint32_t idx_k = id++, mul = id++, carry = id++, lo = id++, cbit = id++;
                    const uint32_t hsum = id++, hi = id++, cc = id++, addr = id++, res = id++;
                    emit(body, 128u, {F::kU32, idx_k, root, ck});
                    emit(body, 132u, {F::kU32, mul, idx_k, F::kC16});
                    emit(body, 149u, {F::kU32PairStruct, carry, mul, blo});
                    emit(body, 81u, {F::kU32, lo, carry, 0u});
                    emit(body, 81u, {F::kU32, cbit, carry, 1u});
                    emit(body, 128u, {F::kU32, hsum, F::kC0U32, bhi_bad});
                    emit(body, 128u, {F::kU32, hi, hsum, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, addr, cc});
                    emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
        }
    }
}

TEST_CASE("Soundness guards: dominance, span cap, unreachable block, entry count, size cap") {
    using F = BuiltFixture;

    SUBCASE("sibling non-dominating branches are not coalesced") {
        const Words spv = build_test_module({}, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c4 = id++, c8 = id++;
            emit(c, 43u, {F::kU64, c4, 4u, 0u});
            emit(c, 43u, {F::kU64, c8, 8u, 0u});
            const uint32_t lbl_ent = id++, lbl_t = id++, lbl_f = id++, lbl_m = id++;
            const uint32_t ptr = id++, vec = id++, lo = id++, hi = id++, cc = id++, base = id++, cond = id++;
            emit(body, 248u, {lbl_ent});
            emit(body, 65u, {F::kPtrUboUVec2, ptr, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, vec, ptr});
            emit(body, 81u, {F::kU32, lo, vec, 0u});
            emit(body, 81u, {F::kU32, hi, vec, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            emit(body, 170u, {F::kBool, cond, lo, F::kC0U32});
            emit(body, 247u, {lbl_m, 0u});
            emit(body, 250u, {cond, lbl_t, lbl_f});
            emit(body, 248u, {lbl_t});
            const uint32_t a1 = id++, r1 = id++;
            emit(body, 128u, {F::kU64, a1, base, c4});
            emit(body, 57u, {F::kU32, r1, F::kPtU32Fn, a1});
            emit(body, 249u, {lbl_m});
            emit(body, 248u, {lbl_f});
            const uint32_t a2 = id++, r2 = id++;
            emit(body, 128u, {F::kU64, a2, base, c8});
            emit(body, 57u, {F::kU32, r2, F::kPtU32Fn, a2});
            emit(body, 249u, {lbl_m});
            emit(body, 248u, {lbl_m});
            emit(body, 253u, {});
        });
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
    }

    SUBCASE("offsets spanning > 2048 bytes are not grouped together") {
        const Words spv = build_test_module({}, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c2052 = id++;
            emit(c, 43u, {F::kU64, c2052, 2052u, 0u});
            const uint32_t lbl = id++, ptr = id++, vec = id++, lo = id++, hi = id++, cc = id++, base = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, vec, ptr});
            emit(body, 81u, {F::kU32, lo, vec, 0u});
            emit(body, 81u, {F::kU32, hi, vec, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            const uint32_t r0 = id++, a1 = id++, r1 = id++;
            emit(body, 57u, {F::kU32, r0, F::kPtU32Fn, base});
            emit(body, 128u, {F::kU64, a1, base, c2052});
            emit(body, 57u, {F::kU32, r1, F::kPtU32Fn, a1});
            emit(body, 253u, {});
        });
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
    }

    SUBCASE("unreachable dead block calls are ignored") {
        const Words spv = build_test_module({}, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c4 = id++;
            emit(c, 43u, {F::kU64, c4, 4u, 0u});
            const uint32_t lbl_ent = id++, lbl_dead = id++;
            const uint32_t ptr = id++, vec = id++, lo = id++, hi = id++, cc = id++, base = id++;
            emit(body, 248u, {lbl_ent});
            emit(body, 65u, {F::kPtrUboUVec2, ptr, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, vec, ptr});
            emit(body, 81u, {F::kU32, lo, vec, 0u});
            emit(body, 81u, {F::kU32, hi, vec, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            emit(body, 253u, {});
            emit(body, 248u, {lbl_dead});
            const uint32_t r0 = id++, a1 = id++, r1 = id++;
            emit(body, 57u, {F::kU32, r0, F::kPtU32Fn, base});
            emit(body, 128u, {F::kU64, a1, base, c4});
            emit(body, 57u, {F::kU32, r1, F::kPtU32Fn, a1});
            emit(body, 253u, {});
        });
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
    }

    SUBCASE("multiple entry points and oversized modules are rejected") {
        ModuleCfg cfg{};
        cfg.duplicate_entry = true;
        const Words spv = build_test_module(cfg, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c4 = id++, c8 = id++;
            emit(c, 43u, {F::kU64, c4, 4u, 0u});
            emit(c, 43u, {F::kU64, c8, 8u, 0u});
            const uint32_t lbl = id++, ptr = id++, vec = id++, lo = id++, hi = id++, cc = id++, base = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, vec, ptr});
            emit(body, 81u, {F::kU32, lo, vec, 0u});
            emit(body, 81u, {F::kU32, hi, vec, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            const uint32_t r0 = id++, a1 = id++, r1 = id++, a2 = id++, r2 = id++;
            emit(body, 57u, {F::kU32, r0, F::kPtU32Fn, base});
            emit(body, 128u, {F::kU64, a1, base, c4});
            emit(body, 57u, {F::kU32, r1, F::kPtU32Fn, a1});
            emit(body, 128u, {F::kU64, a2, base, c8});
            emit(body, 57u, {F::kU32, r2, F::kPtU32Fn, a2});
            emit(body, 253u, {});
        });
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));

        // Oversized (> kMaxWords) padded with OpNop inside entry function is skipped.
        Words big = build_test_module({}, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c4 = id++, c8 = id++;
            emit(c, 43u, {F::kU64, c4, 4u, 0u});
            emit(c, 43u, {F::kU64, c8, 8u, 0u});
            const uint32_t lbl = id++, ptr = id++, vec = id++, lo = id++, hi = id++, cc = id++, base = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, vec, ptr});
            emit(body, 81u, {F::kU32, lo, vec, 0u});
            emit(body, 81u, {F::kU32, hi, vec, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            const uint32_t r0 = id++, a1 = id++, r1 = id++, a2 = id++, r2 = id++;
            emit(body, 57u, {F::kU32, r0, F::kPtU32Fn, base});
            emit(body, 128u, {F::kU64, a1, base, c4});
            emit(body, 57u, {F::kU32, r1, F::kPtU32Fn, a1});
            emit(body, 128u, {F::kU64, a2, base, c8});
            emit(body, 57u, {F::kU32, r2, F::kPtU32Fn, a2});
            for (size_t k = 0; k < spirv_page_coalesce::kMaxWords; k++) emit(body, 0u, {});
            emit(body, 253u, {});
        });
        REQUIRE(big.size() > spirv_page_coalesce::kMaxWords);
        CHECK_FALSE(spirv_page_coalesce::coalesce(big.data(), big.size(), out, 1u));
    }
}

TEST_CASE("Pattern C burst-5 probe fast path (scene fragment PSB table reads) and carry guards") {
    using F = BuiltFixture;
    const auto build_pattern_c = [](bool use_select_carry, bool bad_select_const, bool mismatch_hi,
                                    bool insert_sidefx_call, bool sixth_call) {
        ModuleCfg cfg{};
        cfg.exec_model = 4u;    // Fragment
        cfg.helper_ctrl = 2u;   // DontInline
        cfg.include_sidefx_helper = insert_sidefx_call;
        return build_test_module(cfg, [&](Words& c, Words& body, uint32_t& id) {
            const uint32_t c2 = id++, c32 = id++, c48 = id++, c68 = id++, c80 = id++;
            emit(c, 43u, {F::kU32, c2, 2u});
            emit(c, 43u, {F::kU32, c32, 32u});
            emit(c, 43u, {F::kU32, c48, 48u});
            emit(c, 43u, {F::kU32, c68, 68u});
            emit(c, 43u, {F::kU32, c80, 80u});
            const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, v0, ptr0});
            emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
            emit(body, 61u, {F::kUVec2, v1, ptr1});
            const uint32_t base_lo = id++, base_hi = id++, alt_hi = id++, root_off = id++;
            emit(body, 81u, {F::kU32, base_lo, v0, 0u});
            emit(body, 81u, {F::kU32, base_hi, v0, 1u});
            emit(body, 81u, {F::kU32, alt_hi, v1, 1u});
            emit(body, 81u, {F::kU32, root_off, v1, 0u});

            // 5 scene-fragment loads at deltas {0, 16, 32, 48, 68} with types {v4, v4, v4, v4, u32}.
            const uint32_t k_ids[6] = {0u, F::kC16, c32, c48, c68, c80};
            const bool is_v4[6] = {true, true, true, true, false, false};
            const int n_calls = sixth_call ? 6 : 5;
            for (int k = 0; k < n_calls; k++) {
                if (k == 2 && insert_sidefx_call) {
                    const uint32_t vr = id++;
                    emit(body, 57u, {F::kVoid, vr, F::kSideFxFn});
                }
                uint32_t off_k = root_off;
                if (k_ids[k]) {
                    off_k = id++;
                    emit(body, 128u, {F::kU32, off_k, root_off, k_ids[k]});
                }
                const uint32_t ac = id++, lo = id++, cbit = id++;
                emit(body, 149u, {F::kU32PairStruct, ac, base_lo, off_k});   // OpIAddCarry
                emit(body, 81u, {F::kU32, lo, ac, 0u});
                emit(body, 81u, {F::kU32, cbit, ac, 1u});
                uint32_t carry = cbit;
                if (use_select_carry) {
                    const uint32_t cmp = id++, sel = id++;
                    emit(body, 171u, {F::kBool, cmp, cbit, F::kC0U32});   // OpINotEqual(cbit, 0)
                    emit(body, 169u, {F::kU32, sel, cmp, bad_select_const ? c2 : F::kC1U32, F::kC0U32});
                    carry = sel;
                }
                const uint32_t hi = id++, cc = id++, addr = id++, res = id++;
                const uint32_t use_hi = (mismatch_hi && k == 3) ? alt_hi : base_hi;
                emit(body, 128u, {F::kU32, hi, use_hi, carry});
                emit(body, 80u, {F::kUVec2, cc, lo, hi});
                emit(body, 124u, {F::kU64, addr, cc});
                emit(body, 57u, {is_v4[k] ? F::kUVec4 : F::kU32, res, is_v4[k] ? F::kPtV4Fn : F::kPtU32Fn, addr});
            }
            emit(body, 253u, {});
        });
    };

    SUBCASE("clean Pattern C burst-5 (direct carry and OpSelect carry) triggers fn_probe5 fast path") {
        for (bool sel : {false, true}) {
            const Words spv = build_pattern_c(sel, false, false, false, false);
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.total_walks == 5u);
            CHECK(rep.walks_eliminated == 4u);
            CHECK(rep.groups == 1u);
            CHECK(rep.probe5_groups == 1u);
            CHECK(rep.probe6_groups == 0u);
            CHECK(count_calls_to(out, F::kPtV4Fn) == 0u);
            CHECK(count_calls_to(out, F::kPtU32Fn) == 0u);
            validate_spirv(out);
        }
    }

    SUBCASE("Pattern C with intervening side-effect call forbids probe5 hoisting while keeping span coalescing") {
        const Words spv = build_pattern_c(true, false, false, true, false);
        validate_spirv(spv);
        Words out;
        spirv_page_coalesce::Report rep{};
        REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
        CHECK(rep.walks_eliminated == 4u);
        CHECK(rep.groups == 1u);
        CHECK(rep.probe5_groups == 0u);
        validate_spirv(out);
    }

    SUBCASE("Pattern C rejects non-(1,0) OpSelect carry constants and splits mismatched base_hi") {
        const Words bad_carry = build_pattern_c(true, true, false, false, false);
        validate_spirv(bad_carry);
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(bad_carry.data(), bad_carry.size(), out, 1u));

        const Words bad_hi = build_pattern_c(false, false, true, false, false);
        validate_spirv(bad_hi);
        spirv_page_coalesce::Report rep{};
        // Only 4 loads share base_hi (3 walks eliminated < min_walks=4), and must not match probe5.
        CHECK_FALSE(spirv_page_coalesce::coalesce(bad_hi.data(), bad_hi.size(), out, 4u, &rep));
        REQUIRE(spirv_page_coalesce::coalesce(bad_hi.data(), bad_hi.size(), out, 1u, &rep));
        CHECK(rep.walks_eliminated == 3u);
        CHECK(rep.probe5_groups == 0u);
    }

    SUBCASE("Pattern C with 6 loads coalesces via general span without firing probe5") {
        const Words spv = build_pattern_c(true, false, false, false, true);
        validate_spirv(spv);
        Words out;
        spirv_page_coalesce::Report rep{};
        REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
        CHECK(rep.walks_eliminated == 5u);
        CHECK(rep.probe5_groups == 0u);
        validate_spirv(out);
    }
}

TEST_CASE("C4 soundness: Pattern B carry/hi_off verification, burst element width, and 32-bit wrap guards") {
    using F = BuiltFixture;

    SUBCASE("Pattern B with wrong carry operand (not Extract(ac, 1)) must not coalesce") {
        const Words spv = build_test_module({}, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c2 = id++;
            emit(c, 43u, {F::kU32, c2, 2u});
            const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, v0, ptr0});
            emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
            emit(body, 61u, {F::kUVec2, v1, ptr1});
            const uint32_t blo = id++, bhi = id++, root = id++, fake_carry = id++;
            emit(body, 81u, {F::kU32, blo, v0, 0u});
            emit(body, 81u, {F::kU32, bhi, v0, 1u});
            emit(body, 81u, {F::kU32, root, v1, 0u});
            emit(body, 81u, {F::kU32, fake_carry, v1, 1u});
            for (uint32_t ck : {F::kC1U32, c2}) {
                const uint32_t idx_k = id++, mul = id++, carry = id++, lo = id++;
                const uint32_t hsum = id++, hi = id++, cc = id++, addr = id++, res = id++;
                emit(body, 128u, {F::kU32, idx_k, root, ck});
                emit(body, 132u, {F::kU32, mul, idx_k, F::kC16});
                emit(body, 149u, {F::kU32PairStruct, carry, mul, blo});
                emit(body, 81u, {F::kU32, lo, carry, 0u});
                emit(body, 128u, {F::kU32, hsum, F::kC0U32, bhi});
                emit(body, 128u, {F::kU32, hi, hsum, fake_carry});   // WRONG: not Extract(carry, 1)!
                emit(body, 80u, {F::kUVec2, cc, lo, hi});
                emit(body, 124u, {F::kU64, addr, cc});
                emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
            }
            emit(body, 253u, {});
        });
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
    }

    SUBCASE("Pattern B with distinct non-zero hi_off operands or mismatched hi_kind must not coalesce together") {
        // Two different non-zero hi_off values (hi_A vs hi_B) on both peeled and unpeeled m0.
        const Words spv = build_test_module({}, [](Words& c, Words& body, uint32_t& id) {
            const uint32_t c2 = id++, c28 = id++;
            emit(c, 43u, {F::kU32, c2, 2u});
            emit(c, 43u, {F::kU32, c28, 28u});
            const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++, ptr2 = id++, v2 = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, v0, ptr0});
            emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
            emit(body, 61u, {F::kUVec2, v1, ptr1});
            emit(body, 65u, {F::kPtrUboUVec2, ptr2, F::kUboVar, c2});
            emit(body, 61u, {F::kUVec2, v2, ptr2});
            const uint32_t blo = id++, bhi = id++, root = id++, hi_a = id++, hi_b = id++;
            emit(body, 81u, {F::kU32, blo, v0, 0u});
            emit(body, 81u, {F::kU32, bhi, v0, 1u});
            emit(body, 81u, {F::kU32, root, v1, 0u});
            emit(body, 81u, {F::kU32, hi_a, v1, 1u});
            emit(body, 81u, {F::kU32, hi_b, v2, 1u});

            auto emit_pat_b = [&](uint32_t m0_val, uint32_t hi_off_val) {
                const uint32_t mul = id++, ac = id++, lo = id++, cbit = id++;
                const uint32_t hsum = id++, hi = id++, cc = id++, addr = id++, res = id++;
                emit(body, 132u, {F::kU32, mul, m0_val, F::kC16});
                emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                emit(body, 81u, {F::kU32, lo, ac, 0u});
                emit(body, 81u, {F::kU32, cbit, ac, 1u});
                emit(body, 128u, {F::kU32, hsum, hi_off_val, bhi});
                emit(body, 128u, {F::kU32, hi, hsum, cbit});
                emit(body, 80u, {F::kUVec2, cc, lo, hi});
                emit(body, 124u, {F::kU64, addr, cc});
                emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
            };
            // Case 1: unpeeled m0 = root with hi_A vs hi_B (distinct arbitrary hi_off).
            emit_pat_b(root, hi_a);
            emit_pat_b(root, hi_b);
            // Case 2: peeled m0 = root + 1 with hi_off = 0 (hi_kind=0) vs m0 = root + 2 with hi_off = shr(m0, 28) (hi_kind=1),
            // plus non-zero arbitrary hi_A with m0 = root + 1 vs m0 = root + 2 (must not peel m0 when hi_kind == 2).
            const uint32_t m1 = id++, m2 = id++, shr2 = id++;
            emit(body, 128u, {F::kU32, m1, root, F::kC1U32});
            emit(body, 128u, {F::kU32, m2, root, c2});
            emit(body, 194u, {F::kU32, shr2, m2, c28});
            emit_pat_b(m1, F::kC0U32);
            emit_pat_b(m2, shr2);
            emit_pat_b(m1, hi_a);
            emit_pat_b(m2, hi_a);
            emit(body, 253u, {});
        });
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
    }

    SUBCASE("match_burst rejects 8-byte uvec2 helper in u32 burst slot and falls back safely to span coalescing") {
        // Test both burst-5 ({0,16,32,48,68}) and burst-6 ({0,4,32,48,64,68}) layouts with kPtV2Fn in u32 slot.
        for (bool is_p6 : {false, true}) {
            ModuleCfg cfg{};
            cfg.exec_model = is_p6 ? 5u : 4u;
            cfg.helper_ctrl = is_p6 ? 1u : 2u;
            cfg.include_uvec2_helper = true;
            const Words spv = build_test_module(cfg, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c4 = id++, c16_64 = id++, c32 = id++, c48 = id++, c64 = id++, c68 = id++;
                emit(c, 43u, {F::kU64, c4, 4u, 0u});
                emit(c, 43u, {F::kU64, c16_64, 16u, 0u});
                emit(c, 43u, {F::kU64, c32, 32u, 0u});
                emit(c, 43u, {F::kU64, c48, 48u, 0u});
                emit(c, 43u, {F::kU64, c64, 64u, 0u});
                emit(c, 43u, {F::kU64, c68, 68u, 0u});
                const uint32_t lbl = id++, ptr = id++, vec = id++, lo = id++, hi = id++, cc = id++, base = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, vec, ptr});
                emit(body, 81u, {F::kU32, lo, vec, 0u});
                emit(body, 81u, {F::kU32, hi, vec, 1u});
                emit(body, 80u, {F::kUVec2, cc, lo, hi});
                emit(body, 124u, {F::kU64, base, cc});
                const uint32_t p6_offs[6] = {0u, c4, c32, c48, c64, c68};
                const bool p6_v4[6] = {false, true, false, false, false, true};
                const uint32_t p5_offs[5] = {0u, c16_64, c32, c48, c68};
                const bool p5_v4[5] = {true, true, true, true, false};
                const int n = is_p6 ? 6 : 5;
                for (int k = 0; k < n; k++) {
                    const uint32_t off_id = is_p6 ? p6_offs[k] : p5_offs[k];
                    const bool v4 = is_p6 ? p6_v4[k] : p5_v4[k];
                    uint32_t addr = base;
                    if (off_id) {
                        addr = id++;
                        emit(body, 128u, {F::kU64, addr, base, off_id});
                    }
                    const uint32_t r = id++;
                    emit(body, 57u, {v4 ? F::kUVec4 : F::kUVec2, r, v4 ? F::kPtV4Fn : F::kPtV2Fn, addr});
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.groups == 1u);
            CHECK(rep.walks_eliminated == (is_p6 ? 5u : 4u));
            CHECK(rep.probe5_groups == 0u);
            CHECK(rep.probe6_groups == 0u);
            validate_spirv(out);
        }
    }

    SUBCASE("Pattern B and Pattern C emit runtime OpULessThanEqual wrap guards with zero orig_addr pinning") {
        // 1. Pattern B hi_kind=0 (hi_off=0) and hi_kind=1 (OpShiftRightLogical(m0, 28) / OpUMulExtended(m0, 16).hi)
        //    with unconstrained UBO root and peeled constants k in {0,1,2,3,4}:
        //    must emit OpULessThanEqual(root, limit - 4) and zero non-anchor orig_addr pinning.
        for (int hi_mode : {0, 1, 2}) {
            for (bool mask_root : {false, true}) {
                std::vector<uint32_t> call_addrs;
                const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                    const uint32_t c2 = id++, c4 = id++, c28 = id++, cmask = id++;
                    emit(c, 43u, {F::kU32, c2, 2u});
                    emit(c, 43u, {F::kU32, c4, 4u});
                    emit(c, 43u, {F::kU32, c28, 28u});
                    emit(c, 43u, {F::kU32, cmask, 0xFFFFu});
                    const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                    emit(body, 248u, {lbl});
                    emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                    emit(body, 61u, {F::kUVec2, v0, ptr0});
                    emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                    emit(body, 61u, {F::kUVec2, v1, ptr1});
                    const uint32_t blo = id++, bhi = id++, raw_root = id++;
                    emit(body, 81u, {F::kU32, blo, v0, 0u});
                    emit(body, 81u, {F::kU32, bhi, v0, 1u});
                    emit(body, 81u, {F::kU32, raw_root, v1, 0u});
                    uint32_t root = raw_root;
                    if (mask_root) {
                        root = id++;
                        emit(body, 199u, {F::kU32, root, raw_root, cmask});
                    }
                    const uint32_t ks[5] = {0u, F::kC1U32, c2, F::kC3, c4};
                    for (uint32_t ck : ks) {
                        uint32_t m0 = root;
                        if (ck) {
                            m0 = id++;
                            emit(body, 128u, {F::kU32, m0, root, ck});
                        }
                        uint32_t hi_off = F::kC0U32;
                        if (hi_mode == 1) {
                            hi_off = id++;
                            emit(body, 194u, {F::kU32, hi_off, m0, c28});
                        } else if (hi_mode == 2) {
                            const uint32_t umul = id++;
                            hi_off = id++;
                            emit(body, 151u, {F::kU32PairStruct, umul, m0, F::kC16});
                            emit(body, 81u, {F::kU32, hi_off, umul, 1u});
                        }
                        const uint32_t mul = id++, ac = id++, lo = id++, cbit = id++;
                        const uint32_t hsum = id++, hi = id++, cc = id++, addr = id++, res = id++;
                        emit(body, 132u, {F::kU32, mul, m0, F::kC16});
                        emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                        emit(body, 81u, {F::kU32, lo, ac, 0u});
                        emit(body, 81u, {F::kU32, cbit, ac, 1u});
                        emit(body, 128u, {F::kU32, hsum, hi_off, bhi});
                        emit(body, 128u, {F::kU32, hi, hsum, cbit});
                        emit(body, 80u, {F::kUVec2, cc, lo, hi});
                        emit(body, 124u, {F::kU64, addr, cc});
                        emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
                        call_addrs.push_back(addr);
                    }
                    emit(body, 253u, {});
                });
                validate_spirv(spv);
                Words out;
                spirv_page_coalesce::Report rep{};
                REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
                CHECK(rep.walks_eliminated == 4u);
                CHECK(rep.groups == 1u);
                CHECK(count_calls_to(out, F::kPtU32Fn) == 0u);
                const uint32_t expected_bound = (hi_mode != 0 ? 0xFFFFFFFFu : 0x0FFFFFFFu) - 4u;
                for (size_t k = 1u; k < call_addrs.size(); k++) CHECK_FALSE(entry_call_passes_arg(out, call_addrs[k]));
                if (mask_root) {
                    CHECK(count_opcode(out, 178u) == 0u);
                } else {
                    CHECK(has_ule_with_const(out, expected_bound));
                }
                validate_spirv(out);
                check_same_reads(spv, out);
            }
        }

        // 1b. Pattern B burst-6 with peeled k in {0, 2, 3, 4} + outer {0, 4} -> single fn_probe6 call:
        {
            std::vector<uint32_t> call_addrs;
            const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c2 = id++, c4_32 = id++, c4_64 = id++;
                emit(c, 43u, {F::kU32, c2, 2u});
                emit(c, 43u, {F::kU32, c4_32, 4u});
                emit(c, 43u, {F::kU64, c4_64, 4u, 0u});
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t blo = id++, bhi = id++, root = id++;
                emit(body, 81u, {F::kU32, blo, v0, 0u});
                emit(body, 81u, {F::kU32, bhi, v0, 1u});
                emit(body, 81u, {F::kU32, root, v1, 0u});
                const uint32_t ks[6] = {0u, 0u, c2, F::kC3, c4_32, c4_32};
                const uint32_t outers[6] = {0u, c4_64, 0u, 0u, 0u, c4_64};
                const bool is_v4[6] = {false, true, false, false, false, true};
                for (int s = 0; s < 6; s++) {
                    uint32_t m0 = root;
                    if (ks[s]) {
                        m0 = id++;
                        emit(body, 128u, {F::kU32, m0, root, ks[s]});
                    }
                    const uint32_t mul = id++, ac = id++, lo = id++, cbit = id++;
                    const uint32_t hsum = id++, hi = id++, cc = id++, base = id++;
                    emit(body, 132u, {F::kU32, mul, m0, F::kC16});
                    emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hsum, F::kC0U32, bhi});
                    emit(body, 128u, {F::kU32, hi, hsum, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, base, cc});
                    uint32_t addr = base;
                    if (outers[s]) {
                        addr = id++;
                        emit(body, 128u, {F::kU64, addr, base, outers[s]});
                    }
                    const uint32_t res = id++;
                    emit(body, 57u, {is_v4[s] ? F::kUVec4 : F::kU32, res, is_v4[s] ? F::kPtV4Fn : F::kPtU32Fn, addr});
                    call_addrs.push_back(addr);
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.walks_eliminated == 5u);
            CHECK(rep.groups == 1u);
            CHECK(rep.probe6_groups == 1u);
            CHECK(count_calls_to(out, F::kPtU32Fn) == 0u);
            CHECK(count_calls_to(out, F::kPtV4Fn) == 0u);
            CHECK(count_entry_calls(out) == 1u);   // single fn_probe6 call
            for (size_t k = 1u; k < call_addrs.size(); k++) CHECK_FALSE(entry_call_passes_arg(out, call_addrs[k]));
            validate_spirv(out);
            check_same_reads(spv, out);
        }

        // 2. Pattern C burst-5 with unconstrained UBO root_off vs statically masked root_off:
        for (bool mask_root : {false, true}) {
            std::vector<uint32_t> call_addrs;
            ModuleCfg cfg{};
            cfg.exec_model = 4u;
            cfg.helper_ctrl = 2u;
            const Words spv = build_test_module(cfg, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c32 = id++, c48 = id++, c68 = id++, cmask = id++;
                emit(c, 43u, {F::kU32, c32, 32u});
                emit(c, 43u, {F::kU32, c48, 48u});
                emit(c, 43u, {F::kU32, c68, 68u});
                emit(c, 43u, {F::kU32, cmask, 0xFFFFu});
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t base_lo = id++, base_hi = id++, raw_root = id++;
                emit(body, 81u, {F::kU32, base_lo, v0, 0u});
                emit(body, 81u, {F::kU32, base_hi, v0, 1u});
                emit(body, 81u, {F::kU32, raw_root, v1, 0u});
                uint32_t root_off = raw_root;
                if (mask_root) {
                    root_off = id++;
                    emit(body, 199u, {F::kU32, root_off, raw_root, cmask});
                }
                const uint32_t k_ids[5] = {0u, F::kC16, c32, c48, c68};
                const bool is_v4[5] = {true, true, true, true, false};
                for (int k = 0; k < 5; k++) {
                    uint32_t off_k = root_off;
                    if (k_ids[k]) {
                        off_k = id++;
                        emit(body, 128u, {F::kU32, off_k, root_off, k_ids[k]});
                    }
                    const uint32_t ac = id++, lo = id++, cbit = id++, hi = id++, cc = id++, addr = id++, res = id++;
                    emit(body, 149u, {F::kU32PairStruct, ac, base_lo, off_k});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hi, base_hi, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, addr, cc});
                    emit(body, 57u, {is_v4[k] ? F::kUVec4 : F::kU32, res, is_v4[k] ? F::kPtV4Fn : F::kPtU32Fn, addr});
                    call_addrs.push_back(addr);
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.walks_eliminated == 4u);
            CHECK(rep.groups == 1u);
            CHECK(rep.probe5_groups == 1u);
            CHECK(count_calls_to(out, F::kPtV4Fn) == 0u);
            CHECK(count_calls_to(out, F::kPtU32Fn) == 0u);
            CHECK(count_entry_calls(out) == 1u);   // single fn_probe5 call
            for (size_t k = 1u; k < call_addrs.size(); k++) CHECK_FALSE(entry_call_passes_arg(out, call_addrs[k]));
            CHECK((count_opcode(out, 178u) == 0u) == mask_root);
            validate_spirv(out);
            check_same_reads(spv, out);
        }
    }
}

TEST_CASE("Pattern B Eden XMAD high-word multiply-by-16 recognition and unsigned soundness guards") {
    using F = BuiltFixture;
    enum class XmadForm {
        ExactEden10,
        BfeU28_4,
        AltShrAndShlDirect,
        AltAddZero,
        BadSExtractBfe,
        BadSExtract28_4,
        BadShiftRightArithHi16,
        BadShiftRightArithOuter,
        BadMul32Lo,
        BadMul32Hi,
        BadSrcHi,
        BadSrcLo,
    };

    struct XmadConsts {
        uint32_t c4 = 0, c28 = 0, c32 = 0, cmask = 0;
    };
    auto emit_xmad_consts = [](Words& c, uint32_t& id) -> XmadConsts {
        XmadConsts xc{id++, id++, id++, id++};
        emit(c, 43u, {F::kU32, xc.c4, 4u});
        emit(c, 43u, {F::kU32, xc.c28, 28u});
        emit(c, 43u, {F::kU32, xc.c32, 32u});
        emit(c, 43u, {F::kU32, xc.cmask, 0xFFFFu});
        return xc;
    };
    auto emit_xmad_hi = [](Words& body, uint32_t& id, const XmadConsts& xc, XmadForm form, uint32_t m0,
                           uint32_t alt_src) -> uint32_t {
        if (form == XmadForm::BfeU28_4) {
            const uint32_t r = id++;
            emit(body, 203u, {F::kU32, r, m0, xc.c28, xc.c4});
            return r;
        }
        if (form == XmadForm::BadSExtract28_4) {
            const uint32_t r = id++;
            emit(body, 202u, {F::kU32, r, m0, xc.c28, xc.c4});
            return r;
        }
        if (form == XmadForm::AltShrAndShlDirect) {
            const uint32_t a0 = id++, p0 = id++, a1 = id++, a = id++, b = id++, mid = id++, hi_off = id++;
            emit(body, 199u, {F::kU32, a0, xc.cmask, m0});   // reversed operand order
            emit(body, 196u, {F::kU32, p0, a0, xc.c4});
            emit(body, 194u, {F::kU32, a1, m0, F::kC16});
            emit(body, 196u, {F::kU32, a, a1, xc.c4});
            emit(body, 194u, {F::kU32, b, p0, F::kC16});
            emit(body, 128u, {F::kU32, mid, b, a});          // reversed operand order
            emit(body, 194u, {F::kU32, hi_off, mid, F::kC16});
            return hi_off;
        }
        const uint32_t a0 = id++, p0 = id++, a1 = id++, a = id++, b = id++, mid = id++;
        emit(body, 203u, {F::kU32, a0, form == XmadForm::BadSrcLo ? alt_src : m0, F::kC0U32, F::kC16});
        emit(body, 132u, {F::kU32, p0, a0, form == XmadForm::BadMul32Lo ? xc.c32 : F::kC16});
        if (form == XmadForm::BadShiftRightArithHi16) {
            emit(body, 195u, {F::kU32, a1, m0, F::kC16});   // OpShiftRightArithmetic (195)
        } else {
            const uint16_t a1_op = (form == XmadForm::BadSExtractBfe) ? 202u : 203u;
            emit(body, a1_op, {F::kU32, a1, form == XmadForm::BadSrcHi ? alt_src : m0, F::kC16, F::kC16});
        }
        emit(body, 132u, {F::kU32, a, a1, form == XmadForm::BadMul32Hi ? xc.c32 : F::kC16});
        emit(body, 203u, {F::kU32, b, p0, F::kC16, F::kC16});
        emit(body, 128u, {F::kU32, mid, a, b});
        if (form == XmadForm::AltAddZero) {
            const uint32_t y = id++, hi_off = id++;
            emit(body, 203u, {F::kU32, y, mid, F::kC16, F::kC16});
            emit(body, 128u, {F::kU32, hi_off, y, F::kC0U32});
            return hi_off;
        }
        const uint32_t lo = id++, y = id++, x = id++, hi_off = id++;
        emit(body, 203u, {F::kU32, lo, mid, F::kC0U32, F::kC16});
        emit(body, 203u, {F::kU32, y, mid, F::kC16, F::kC16});
        emit(body, form == XmadForm::BadShiftRightArithOuter ? 195u : 194u, {F::kU32, x, lo, F::kC16});
        emit(body, 128u, {F::kU32, hi_off, x, y});
        return hi_off;
    };

    SUBCASE("Eden exact 10-instruction XMAD hi_off and unsigned equivalents coalesce peeled Pattern B with 0xFFFFFFFF wrap guard") {
        for (XmadForm form : {XmadForm::ExactEden10, XmadForm::BfeU28_4, XmadForm::AltShrAndShlDirect, XmadForm::AltAddZero}) {
            for (bool mask_root : {false, true}) {
                std::vector<uint32_t> call_addrs;
                const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                    const uint32_t c2 = id++;
                    emit(c, 43u, {F::kU32, c2, 2u});
                    const XmadConsts xc = emit_xmad_consts(c, id);
                    const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                    emit(body, 248u, {lbl});
                    emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                    emit(body, 61u, {F::kUVec2, v0, ptr0});
                    emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                    emit(body, 61u, {F::kUVec2, v1, ptr1});
                    const uint32_t blo = id++, bhi = id++, raw_root = id++;
                    emit(body, 81u, {F::kU32, blo, v0, 0u});
                    emit(body, 81u, {F::kU32, bhi, v0, 1u});
                    emit(body, 81u, {F::kU32, raw_root, v1, 0u});
                    uint32_t root = raw_root;
                    if (mask_root) {
                        root = id++;
                        emit(body, 199u, {F::kU32, root, raw_root, xc.cmask});
                    }
                    const uint32_t ks[5] = {0u, F::kC1U32, c2, F::kC3, xc.c4};
                    for (uint32_t ck : ks) {
                        uint32_t m0 = root;
                        if (ck) {
                            m0 = id++;
                            emit(body, 128u, {F::kU32, m0, root, ck});
                        }
                        const uint32_t hi_off = emit_xmad_hi(body, id, xc, form, m0, raw_root);
                        const uint32_t mul = id++, ac = id++, lo = id++, cbit = id++;
                        const uint32_t hsum = id++, hi = id++, cc = id++, addr = id++, res = id++;
                        emit(body, 132u, {F::kU32, mul, m0, F::kC16});
                        emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                        emit(body, 81u, {F::kU32, lo, ac, 0u});
                        emit(body, 81u, {F::kU32, cbit, ac, 1u});
                        emit(body, 128u, {F::kU32, hsum, hi_off, bhi});
                        emit(body, 128u, {F::kU32, hi, hsum, cbit});
                        emit(body, 80u, {F::kUVec2, cc, lo, hi});
                        emit(body, 124u, {F::kU64, addr, cc});
                        emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
                        call_addrs.push_back(addr);
                    }
                    emit(body, 253u, {});
                });
                validate_spirv(spv);
                Words out;
                spirv_page_coalesce::Report rep{};
                REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
                CHECK(rep.walks_eliminated == 4u);
                CHECK(rep.groups == 1u);
                CHECK(rep.probe6_groups == 0u);
                CHECK(count_calls_to(out, F::kPtU32Fn) == 0u);
                for (size_t k = 1u; k < call_addrs.size(); k++) CHECK_FALSE(entry_call_passes_arg(out, call_addrs[k]));
                if (mask_root) {
                    CHECK(count_opcode(out, 178u) == 0u);
                } else {
                    CHECK(has_ule_with_const(out, 0xFFFFFFFFu - 4u));
                }
                validate_spirv(out);
                check_same_reads(spv, out);
            }
        }
    }

    SUBCASE("Eden exact 10-instruction XMAD hi_off triggers probe6 burst with 0xFFFFFFFF wrap guard and mask elision") {
        for (bool mask_root : {false, true}) {
            std::vector<uint32_t> call_addrs;
            const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c2 = id++, c4_64 = id++;
                emit(c, 43u, {F::kU32, c2, 2u});
                emit(c, 43u, {F::kU64, c4_64, 4u, 0u});
                const XmadConsts xc = emit_xmad_consts(c, id);
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t blo = id++, bhi = id++, raw_root = id++;
                emit(body, 81u, {F::kU32, blo, v0, 0u});
                emit(body, 81u, {F::kU32, bhi, v0, 1u});
                emit(body, 81u, {F::kU32, raw_root, v1, 0u});
                uint32_t root = raw_root;
                if (mask_root) {
                    root = id++;
                    emit(body, 199u, {F::kU32, root, raw_root, xc.cmask});
                }
                const uint32_t ks[6] = {0u, 0u, c2, F::kC3, xc.c4, xc.c4};
                const uint32_t outers[6] = {0u, c4_64, 0u, 0u, 0u, c4_64};
                const bool is_v4[6] = {false, true, false, false, false, true};
                for (int s = 0; s < 6; s++) {
                    uint32_t m0 = root;
                    if (ks[s]) {
                        m0 = id++;
                        emit(body, 128u, {F::kU32, m0, root, ks[s]});
                    }
                    const uint32_t hi_off = emit_xmad_hi(body, id, xc, XmadForm::ExactEden10, m0, raw_root);
                    const uint32_t mul = id++, ac = id++, lo = id++, cbit = id++;
                    const uint32_t hsum = id++, hi = id++, cc = id++, base = id++;
                    emit(body, 132u, {F::kU32, mul, m0, F::kC16});
                    emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hsum, hi_off, bhi});
                    emit(body, 128u, {F::kU32, hi, hsum, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, base, cc});
                    uint32_t addr = base;
                    if (outers[s]) {
                        addr = id++;
                        emit(body, 128u, {F::kU64, addr, base, outers[s]});
                    }
                    const uint32_t res = id++;
                    emit(body, 57u, {is_v4[s] ? F::kUVec4 : F::kU32, res, is_v4[s] ? F::kPtV4Fn : F::kPtU32Fn, addr});
                    call_addrs.push_back(addr);
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.walks_eliminated == 5u);
            CHECK(rep.groups == 1u);
            CHECK(rep.probe6_groups == 1u);
            CHECK(count_calls_to(out, F::kPtU32Fn) == 0u);
            CHECK(count_calls_to(out, F::kPtV4Fn) == 0u);
            CHECK(count_entry_calls(out) == 1u);   // single fn_probe6 call
            for (size_t k = 1u; k < call_addrs.size(); k++) CHECK_FALSE(entry_call_passes_arg(out, call_addrs[k]));
            CHECK((count_opcode(out, 178u) == 0u) == mask_root);
            validate_spirv(out);
            check_same_reads(spv, out);
        }
    }

    SUBCASE("groups that may wrap read the same values as before the pass, in real shaders' layouts") {
        // 1. Eden ee7764a6-style probe6 (min_off=12, k={0,1,2,3,4,5}, outer={12,0,12,12,12,0}) + PatB hi_kind=1 & hi_kind=0:
        for (bool hi_kind1 : {false, true}) {
            std::vector<uint32_t> call_addrs;
            const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c2 = id++, c5 = id++, c12_64 = id++;
                emit(c, 43u, {F::kU32, c2, 2u});
                emit(c, 43u, {F::kU32, c5, 5u});
                emit(c, 43u, {F::kU64, c12_64, 12u, 0u});
                const XmadConsts xc = emit_xmad_consts(c, id);
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t blo = id++, bhi = id++, root = id++;
                emit(body, 81u, {F::kU32, blo, v0, 0u});
                emit(body, 81u, {F::kU32, bhi, v0, 1u});
                emit(body, 81u, {F::kU32, root, v1, 0u});
                const uint32_t ks[6] = {0u, F::kC1U32, c2, F::kC3, xc.c4, c5};
                const uint32_t outers[6] = {c12_64, 0u, c12_64, c12_64, c12_64, 0u};
                const bool is_v4[6] = {false, true, false, false, false, true};
                for (int s = 0; s < 6; s++) {
                    uint32_t m0 = root;
                    if (ks[s]) {
                        m0 = id++;
                        emit(body, 128u, {F::kU32, m0, root, ks[s]});
                    }
                    const uint32_t hi_off =
                        hi_kind1 ? emit_xmad_hi(body, id, xc, XmadForm::ExactEden10, m0, root) : F::kC0U32;
                    const uint32_t mul = id++, ac = id++, lo = id++, cbit = id++;
                    const uint32_t hsum = id++, hi = id++, cc = id++, base = id++;
                    emit(body, 132u, {F::kU32, mul, m0, F::kC16});
                    emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hsum, hi_off, bhi});
                    emit(body, 128u, {F::kU32, hi, hsum, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, base, cc});
                    uint32_t addr = base;
                    if (outers[s]) {
                        addr = id++;
                        emit(body, 128u, {F::kU64, addr, base, outers[s]});
                    }
                    const uint32_t res = id++;
                    emit(body, 57u, {is_v4[s] ? F::kUVec4 : F::kU32, res, is_v4[s] ? F::kPtV4Fn : F::kPtU32Fn, addr});
                    call_addrs.push_back(addr);
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.probe6_groups == 1u);
            CHECK(count_entry_calls(out) == 1u);
            for (size_t k = 1u; k < call_addrs.size(); k++) CHECK_FALSE(entry_call_passes_arg(out, call_addrs[k]));
            validate_spirv(out);

            check_same_reads(spv, out);
        }

        // 2. Eden 773faf76-style Pattern C probe5 with anchor at slot 4 (k=64, outer=4, anchor.off > min_off):
        {
            std::vector<uint32_t> call_addrs;
            ModuleCfg cfg{};
            cfg.exec_model = 4u;
            cfg.helper_ctrl = 2u;
            const Words spv = build_test_module(cfg, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c32 = id++, c48 = id++, c64 = id++, c4_64 = id++;
                emit(c, 43u, {F::kU32, c32, 32u});
                emit(c, 43u, {F::kU32, c48, 48u});
                emit(c, 43u, {F::kU32, c64, 64u});
                emit(c, 43u, {F::kU64, c4_64, 4u, 0u});
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t base_lo = id++, base_hi = id++, root_off = id++;
                emit(body, 81u, {F::kU32, base_lo, v0, 0u});
                emit(body, 81u, {F::kU32, base_hi, v0, 1u});
                emit(body, 81u, {F::kU32, root_off, v1, 0u});
                // Anchor is slot 4 (k=64, outer=4 -> off=68), followed by slots 0..3 (k=0,16,32,48, outer=0).
                const uint32_t k_ids[5] = {c64, 0u, F::kC16, c32, c48};
                const uint32_t outers[5] = {c4_64, 0u, 0u, 0u, 0u};
                const bool is_v4[5] = {false, true, true, true, true};
                for (int i = 0; i < 5; i++) {
                    uint32_t off_k = root_off;
                    if (k_ids[i]) {
                        off_k = id++;
                        emit(body, 128u, {F::kU32, off_k, root_off, k_ids[i]});
                    }
                    const uint32_t ac = id++, lo = id++, cbit = id++, hi = id++, cc = id++, base = id++;
                    emit(body, 149u, {F::kU32PairStruct, ac, base_lo, off_k});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hi, base_hi, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, base, cc});
                    uint32_t addr = base;
                    if (outers[i]) {
                        addr = id++;
                        emit(body, 128u, {F::kU64, addr, base, outers[i]});
                    }
                    const uint32_t res = id++;
                    emit(body, 57u, {is_v4[i] ? F::kUVec4 : F::kU32, res, is_v4[i] ? F::kPtV4Fn : F::kPtU32Fn, addr});
                    call_addrs.push_back(addr);
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.probe5_groups == 1u);
            CHECK(count_entry_calls(out) == 1u);
            for (size_t k = 1u; k < call_addrs.size(); k++) CHECK_FALSE(entry_call_passes_arg(out, call_addrs[k]));
            validate_spirv(out);

            check_same_reads(spv, out);
        }

        // 3. Pattern C with constants on both unconstrained roots: two sums wrap apart, the calls stay as they are.
        {
            std::vector<uint32_t> call_addrs;
            const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c4 = id++, c8 = id++, c8_64 = id++;
                emit(c, 43u, {F::kU32, c4, 4u});
                emit(c, 43u, {F::kU32, c8, 8u});
                emit(c, 43u, {F::kU64, c8_64, 8u, 0u});
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t r0 = id++, base_hi = id++, r1 = id++;
                emit(body, 81u, {F::kU32, r0, v0, 0u});
                emit(body, 81u, {F::kU32, base_hi, v0, 1u});
                emit(body, 81u, {F::kU32, r1, v1, 0u});
                const uint32_t k0_ids[5] = {0u, c4, c8, c4, c8};
                const uint32_t k1_ids[5] = {0u, 0u, c4, c8, c8};
                const uint32_t outers[5] = {0u, 0u, 0u, 0u, c8_64};
                for (int i = 0; i < 5; i++) {
                    uint32_t p0 = r0, p1 = r1;
                    if (k0_ids[i]) {
                        p0 = id++;
                        emit(body, 128u, {F::kU32, p0, r0, k0_ids[i]});
                    }
                    if (k1_ids[i]) {
                        p1 = id++;
                        emit(body, 128u, {F::kU32, p1, r1, k1_ids[i]});
                    }
                    const uint32_t ac = id++, lo = id++, cbit = id++, hi = id++, cc = id++, base = id++;
                    emit(body, 149u, {F::kU32PairStruct, ac, p0, p1});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hi, base_hi, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, base, cc});
                    uint32_t addr = base;
                    if (outers[i]) {
                        addr = id++;
                        emit(body, 128u, {F::kU64, addr, base, outers[i]});
                    }
                    const uint32_t res = id++;
                    emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
                    call_addrs.push_back(addr);
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
        }

        // 4. A meshlet record of 8 fields read in two blocks (ks and offsets as in 636eed4d), the anchor at either end; and
        //    the same fields with offsets that do not grow with k, which stay as they are.
        for (int form : {0, 1, 2}) {
            const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                uint32_t ks[8], outers[8];
                const uint32_t outer_v[8] = {0u, form == 2 ? 36u : 0u, 4u, 4u, 4u, 4u, 4u, 4u};
                const uint32_t k_v[8] = {0u, 1u, 1u, 2u, 3u, 4u, 5u, 6u};
                for (int s = 0; s < 8; s++) {
                    emit(c, 43u, {F::kU32, ks[s] = id++, k_v[s]});
                    emit(c, 43u, {F::kU64, outers[s] = id++, outer_v[s], 0u});
                }
                const uint32_t c28 = id++;
                emit(c, 43u, {F::kU32, c28, 28u});
                const uint32_t lbl = id++, lbl_in = id++, lbl_out = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                const uint32_t blo = id++, bhi = id++, root = id++;
                emit(body, 81u, {F::kU32, blo, v0, 0u});
                emit(body, 81u, {F::kU32, bhi, v0, 1u});
                emit(body, 81u, {F::kU32, root, v1, 0u});
                for (int n = 0; n < 8; n++) {
                    const int s = form == 1 ? 7 - n : n;
                    if (n == 5) {
                        const uint32_t always = id++;
                        emit(body, 170u, {F::kBool, always, F::kC0U32, F::kC0U32});
                        emit(body, 247u, {lbl_out, 0u});
                        emit(body, 250u, {always, lbl_in, lbl_out});
                        emit(body, 248u, {lbl_in});
                    }
                    const uint32_t m0 = id++, hi_off = id++, mul = id++, ac = id++, lo = id++, cbit = id++;
                    const uint32_t hsum = id++, hi = id++, cc = id++, base = id++, addr = id++, res = id++;
                    emit(body, 128u, {F::kU32, m0, root, ks[s]});
                    emit(body, 194u, {F::kU32, hi_off, m0, c28});
                    emit(body, 132u, {F::kU32, mul, m0, F::kC16});
                    emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hsum, hi_off, bhi});
                    emit(body, 128u, {F::kU32, hi, hsum, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, base, cc});
                    emit(body, 128u, {F::kU64, addr, base, outers[s]});
                    emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
                }
                emit(body, 249u, {lbl_out});
                emit(body, 248u, {lbl_out});
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            if (form == 2) {
                CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
                continue;
            }
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.walks_eliminated == 7u);
            CHECK(rep.probe6_groups + rep.probe5_groups == 0u);
            validate_spirv(out);
            check_same_reads(spv, out);
        }
    }

    SUBCASE("unsound or mismatched XMAD hi_off (SExtract, arithmetic shift, wrong multiplier, wrong source) is rejected") {
        for (XmadForm bad : {XmadForm::BadSExtractBfe, XmadForm::BadSExtract28_4, XmadForm::BadShiftRightArithHi16,
                             XmadForm::BadShiftRightArithOuter, XmadForm::BadMul32Lo, XmadForm::BadMul32Hi,
                             XmadForm::BadSrcHi, XmadForm::BadSrcLo}) {
            const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
                const uint32_t c2 = id++;
                emit(c, 43u, {F::kU32, c2, 2u});
                const XmadConsts xc = emit_xmad_consts(c, id);
                const uint32_t lbl = id++, ptr0 = id++, v0 = id++, ptr1 = id++, v1 = id++, ptr2 = id++, v2 = id++;
                emit(body, 248u, {lbl});
                emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
                emit(body, 61u, {F::kUVec2, v0, ptr0});
                emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
                emit(body, 61u, {F::kUVec2, v1, ptr1});
                emit(body, 65u, {F::kPtrUboUVec2, ptr2, F::kUboVar, c2});
                emit(body, 61u, {F::kUVec2, v2, ptr2});
                const uint32_t blo = id++, bhi = id++, root = id++, alt_src = id++;
                emit(body, 81u, {F::kU32, blo, v0, 0u});
                emit(body, 81u, {F::kU32, bhi, v0, 1u});
                emit(body, 81u, {F::kU32, root, v1, 0u});
                emit(body, 81u, {F::kU32, alt_src, v2, 0u});
                for (uint32_t ck : {F::kC1U32, c2}) {
                    const uint32_t m0 = id++;
                    emit(body, 128u, {F::kU32, m0, root, ck});
                    const uint32_t hi_off = emit_xmad_hi(body, id, xc, bad, m0, alt_src);
                    const uint32_t mul = id++, ac = id++, lo = id++, cbit = id++;
                    const uint32_t hsum = id++, hi = id++, cc = id++, addr = id++, res = id++;
                    emit(body, 132u, {F::kU32, mul, m0, F::kC16});
                    emit(body, 149u, {F::kU32PairStruct, ac, mul, blo});
                    emit(body, 81u, {F::kU32, lo, ac, 0u});
                    emit(body, 81u, {F::kU32, cbit, ac, 1u});
                    emit(body, 128u, {F::kU32, hsum, hi_off, bhi});
                    emit(body, 128u, {F::kU32, hi, hsum, cbit});
                    emit(body, 80u, {F::kUVec2, cc, lo, hi});
                    emit(body, 124u, {F::kU64, addr, cc});
                    emit(body, 57u, {F::kU32, res, F::kPtU32Fn, addr});
                }
                emit(body, 253u, {});
            });
            validate_spirv(spv);
            Words out;
            CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
        }
    }

    SUBCASE("64-bit OpSwitch case literals are parsed with 2-word stride for CFG dominance") {
        // Entry branches via 64-bit OpSwitch with TWO cases (6 case words = divisible by both 2 and 3):
        //   default -> lbl_a (anchor call at +0) -> lbl_m (second call at +16)
        //   case 1 (1, 0) -> lbl_b (bypasses lbl_a!) -> lbl_m
        //   case 2 (2, 0) -> lbl_a
        // With 32-bit stride (step=2), arg indices 3, 5, 7 are read (0, 2, lbl_a), completely missing lbl_b
        // so lbl_a would falsely appear to dominate lbl_m!
        const Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
            const uint32_t c16_u64 = id++;
            emit(c, 43u, {F::kU64, c16_u64, 16u, 0u});
            const uint32_t lbl_ent = id++, lbl_a = id++, lbl_b = id++, lbl_m = id++;
            const uint32_t ptr0 = id++, v0 = id++, lo = id++, hi = id++, cc = id++, base = id++;
            const uint32_t ptr1 = id++, v1 = id++, sel = id++;
            const uint32_t r0 = id++, addr1 = id++, r1 = id++;
            emit(body, 248u, {lbl_ent});
            emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, v0, ptr0});
            emit(body, 81u, {F::kU32, lo, v0, 0u});
            emit(body, 81u, {F::kU32, hi, v0, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            emit(body, 65u, {F::kPtrUboUVec2, ptr1, F::kUboVar, F::kC1U32});
            emit(body, 61u, {F::kUVec2, v1, ptr1});
            emit(body, 124u, {F::kU64, sel, v1});
            emit(body, 247u, {lbl_m, 0u});
            emit(body, 251u, {sel, lbl_a, 1u, 0u, lbl_b, 2u, 0u, lbl_a});   // two 64-bit cases
            emit(body, 248u, {lbl_a});
            emit(body, 57u, {F::kU32, r0, F::kPtU32Fn, base});
            emit(body, 249u, {lbl_m});
            emit(body, 248u, {lbl_b});
            emit(body, 249u, {lbl_m});
            emit(body, 248u, {lbl_m});
            emit(body, 128u, {F::kU64, addr1, base, c16_u64});
            emit(body, 57u, {F::kU32, r1, F::kPtU32Fn, addr1});
            emit(body, 253u, {});
        });
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 1u));
    }

    SUBCASE("page walk helpers reading different page tables are rejected") {
        // Patch the second helper (kPtV4Fn) so its first OpAccessChain reads PushConstant member 1 instead of member 0,
        // and expand kPcStruct to {u64, u64} with Offset 8 on member 1 so the module remains 100% spirv-val valid.
        Words spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
            const uint32_t c16_u64 = id++;
            emit(c, 43u, {F::kU64, c16_u64, 16u, 0u});
            const uint32_t lbl = id++, ptr0 = id++, v0 = id++, lo = id++, hi = id++, cc = id++, base = id++;
            const uint32_t r0 = id++, addr1 = id++, r1 = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, v0, ptr0});
            emit(body, 81u, {F::kU32, lo, v0, 0u});
            emit(body, 81u, {F::kU32, hi, v0, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            emit(body, 57u, {F::kU32, r0, F::kPtU32Fn, base});
            emit(body, 128u, {F::kU64, addr1, base, c16_u64});
            emit(body, 57u, {F::kUVec4, r1, F::kPtV4Fn, addr1});
            emit(body, 253u, {});
        });
        // Rewrite kPcStruct to {u64, u64}, add MemberDecorate Offset 8 on member 1, and point kPtV4Fn's access chain at kC1U32.
        Words patched;
        patched.insert(patched.end(), spv.begin(), spv.begin() + 5u);
        for (size_t pos = 5u; pos < spv.size();) {
            const uint32_t wc = spv[pos] >> 16;
            const uint16_t op = (uint16_t)(spv[pos] & 0xFFFFu);
            if (op == 72u && wc == 5u && spv[pos + 1u] == F::kPcStruct && spv[pos + 2u] == 0u) {
                patched.insert(patched.end(), spv.begin() + pos, spv.begin() + pos + wc);
                emit(patched, 72u, {F::kPcStruct, 1u, 35u, 8u});
            } else if (op == 30u && wc == 3u && spv[pos + 1u] == F::kPcStruct) {
                emit(patched, 30u, {F::kPcStruct, F::kU64, F::kU64});
            } else if (op == 65u && wc == 5u && spv[pos + 2u] == F::kPtV4Fn + 3u && spv[pos + 3u] == F::kPcVar) {
                emit(patched, 65u, {F::kPtrPcU64, F::kPtV4Fn + 3u, F::kPcVar, F::kC1U32});
            } else {
                patched.insert(patched.end(), spv.begin() + pos, spv.begin() + pos + wc);
            }
            pos += wc;
        }
        validate_spirv(patched);
        Words out;
        CHECK_FALSE(spirv_page_coalesce::coalesce(patched.data(), patched.size(), out, 1u));
    }

    SUBCASE("emitted helpers preserve DontInline on fragment/vertex stages and Inline on compute") {
        // Patch the 43-instruction helper OpFunction control word (word 3 of OpFunction) to DontInline (2u)
        // for a fragment-style helper, and verify every emitted coalescer helper keeps DontInline (2u)
        // instead of forcing Inline (1u) (prevents fragment register-pressure regressions).
        const Words base_spv = build_test_module({}, [&](Words& c, Words& body, uint32_t& id) {
            const uint32_t lbl = id++, ptr0 = id++, v0 = id++, lo = id++, hi = id++, cc = id++, base = id++;
            emit(body, 248u, {lbl});
            emit(body, 65u, {F::kPtrUboUVec2, ptr0, F::kUboVar, F::kC0U32});
            emit(body, 61u, {F::kUVec2, v0, ptr0});
            emit(body, 81u, {F::kU32, lo, v0, 0u});
            emit(body, 81u, {F::kU32, hi, v0, 1u});
            emit(body, 80u, {F::kUVec2, cc, lo, hi});
            emit(body, 124u, {F::kU64, base, cc});
            for (uint32_t k = 0; k < 5u; k++) {
                const uint32_t ck = id++, ak = id++, rk = id++;
                emit(c, 43u, {F::kU64, ck, k * 16u, 0u});
                emit(body, 128u, {F::kU64, ak, base, ck});
                emit(body, 57u, {F::kU32, rk, F::kPtU32Fn, ak});
            }
            emit(body, 253u, {});
        });
        auto patch_fn_ctrl = [&](uint32_t ctrl) {
            Words spv = base_spv;
            for (size_t pos = 5u; pos < spv.size();) {
                const uint32_t wc = spv[pos] >> 16;
                const uint16_t op = (uint16_t)(spv[pos] & 0xFFFFu);
                if (op == 54u && wc == 5u && (spv[pos + 2u] == F::kPtU32Fn || spv[pos + 2u] == F::kPtV4Fn))
                    spv[pos + 3u] = ctrl;
                pos += wc;
            }
            return spv;
        };
        auto check_emitted_ctrls = [&](uint32_t want_ctrl) {
            const Words spv = patch_fn_ctrl(want_ctrl);
            validate_spirv(spv);
            Words out;
            spirv_page_coalesce::Report rep{};
            REQUIRE(spirv_page_coalesce::coalesce(spv.data(), spv.size(), out, 4u, &rep));
            CHECK(rep.walks_eliminated >= 4u);
            validate_spirv(out);
            uint32_t new_helpers = 0;
            for (size_t pos = 5u; pos < out.size();) {
                const uint32_t wc = out[pos] >> 16;
                const uint16_t op = (uint16_t)(out[pos] & 0xFFFFu);
                if (op == 54u && wc == 5u && out[pos + 2u] >= spv[3]) {
                    CHECK(out[pos + 3u] == want_ctrl);
                    new_helpers++;
                }
                pos += wc;
            }
            CHECK(new_helpers >= 2u);
        };
        check_emitted_ctrls(2u /*DontInline*/);
        check_emitted_ctrls(1u /*Inline*/);
    }

    SUBCASE("RX_VK_SPIRV_PAGE_COALESCE=1/on/true maps to default threshold 4 while =all maps to 1, defaulting to RADV only") {
        const std::string policy = read_repo_file("gpu/vk/device_policy.h");
        const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
        CHECK(src_has(policy, "p.spirv_page_coalesce = f.radv() ? 4u : 0u;"));
        CHECK(src_has(policy, "else if (eq_ci(e, \"all\"))"));
        CHECK(src_has(policy, "p.spirv_page_coalesce = 1u"));
        CHECK(src_has(policy, "else if (std::strcmp(e, \"1\") == 0 || eq_ci(e, \"on\") || eq_ci(e, \"true\"))"));
        CHECK(src_has(policy, "p.spirv_page_coalesce = 4u"));
        CHECK(src_has(src_block(draw, "size_t spirv_page_coalesce_min_walks() {"), "dev.policy.spirv_page_coalesce"));
    }
}
