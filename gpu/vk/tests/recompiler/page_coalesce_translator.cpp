// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) Feeds real EmitSPIRV guest page-table global load helpers straight into spirv_page_coalesce::coalesce()
// and spirv-val across Compute (Inline) and Fragment/VertexB (DontInline) stages, verifying real-translator compatibility
// and preservation of FunctionControl (prevents fragment register-pressure regressions).
#include "check.h"
#include "spirv_page_coalesce.h"

#include <array>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

#include <spirv/unified1/spirv.hpp>
#include "shader_recompiler/backend/spirv/emit_spirv.h"
#include "shader_recompiler/backend/spirv/mma_layout.h"
#include "shader_recompiler/environment.h"
#include "shader_recompiler/frontend/ir/ir_emitter.h"
#include "shader_recompiler/ir_opt/passes.h"
#include "shader_recompiler/object_pool.h"

namespace {

using namespace Shader;
using Shader::Backend::SPIRV::EmitSPIRV;

struct TestEnvironment final : Environment {
    explicit TestEnvironment(Stage s) { stage = s; }
    u64 ReadInstruction(u32) override { return 0; }
    u32 ReadCbufValue(u32, u32) override { return 0; }
    TextureType ReadTextureType(u32) override { return TextureType::Color2D; }
    TexturePixelFormat ReadTexturePixelFormat(u32) override { return TexturePixelFormat::R8_UNORM; }
    bool IsTexturePixelFormatInteger(u32) override { return false; }
    u32 ReadViewportTransformState() override { return 0; }
    u32 TextureBoundBuffer() const override { return 0; }
    u32 LocalMemorySize() const override { return 0; }
    u32 SharedMemorySize() const override { return 0; }
    std::array<u32, 3> WorkgroupSize() const override { return {8, 8, 1}; }
    bool HasHLEMacroState() const override { return false; }
    std::optional<ReplaceConstant> GetReplaceConstBuffer(u32, u32) override { return std::nullopt; }
    void Dump(u64, u64) override {}
};

std::vector<u32> emit_real_global_loads(Stage stage, int n_loads) {
    ObjectPool<IR::Inst> inst_pool;
    IR::Block block{inst_pool};
    IR::Program program;
    program.stage = stage;
    program.workgroup_size = {8, 8, 1};
    program.blocks.push_back(&block);
    program.post_order_blocks.push_back(&block);
    IR::AbstractSyntaxNode node{};
    node.type = IR::AbstractSyntaxNode::Type::Block;
    node.data.block = &block;
    program.syntax_list.push_back(node);
    program.syntax_list.push_back({.type = IR::AbstractSyntaxNode::Type::Return});

    IR::IREmitter ir{block};
    // Dynamic 64-bit guest base unpacked as uvec2 (mirrors Maxwell LDC.64 -> Pattern A) + n_loads sequential LoadGlobal32.
    const IR::U32 raw_lo{ir.GetCbuf(ir.Imm32(0u), ir.Imm32(0u))};
    const IR::U32 raw_hi{ir.GetCbuf(ir.Imm32(0u), ir.Imm32(4u))};
    const IR::U64 raw64{ir.PackUint2x32(ir.CompositeConstruct(raw_lo, raw_hi))};
    const IR::Value base_vec{ir.UnpackUint2x32(raw64)};
    const IR::U32 lo{ir.CompositeExtract(base_vec, 0u)};
    const IR::U32 hi{ir.CompositeExtract(base_vec, 1u)};
    const IR::U64 base{ir.PackUint2x32(ir.CompositeConstruct(lo, hi))};
    IR::U32 acc{ir.Imm32(0u)};
    for (int k = 0; k < n_loads; k++) {
        const IR::U64 addr = (k == 0) ? base : IR::U64{ir.IAdd(base, ir.Imm64(static_cast<u64>(k * 4u)))};
        const IR::U32 v{ir.LoadGlobal32(addr)};
        acc = ir.IAdd(acc, v);
    }
    if (stage == Stage::Fragment) {
        ir.SetFragColor(0u, 0u, ir.BitCast<IR::F32>(acc));
    } else if (stage == Stage::VertexB) {
        ir.SetAttribute(IR::Attribute::PositionX, ir.BitCast<IR::F32>(acc), ir.Imm32(0u));
    }
    ir.Epilogue();

    TestEnvironment env{stage};
    Optimization::CollectShaderInfoPass(env, program);
    REQUIRE(program.info.uses_global_memory);

    Profile profile{};
    profile.supported_spirv = 0x00010600;
    profile.support_int64 = true;
    profile.unified_descriptor_binding = true;

    RuntimeInfo runtime_info{};
    Backend::Bindings bindings{};
    const int prev_gtl = Backend::SPIRV::graphics_table_loads;
    Backend::SPIRV::graphics_table_loads = 1;
    std::vector<u32> spv = EmitSPIRV(profile, runtime_info, program, bindings);
    Backend::SPIRV::graphics_table_loads = prev_gtl;
    return spv;
}

void validate_spv(const std::vector<u32>& spv, const char* name) {
    TempDir dir;
    const std::string p = dir / (std::string(name) + ".spv");
    write_file(p, spv.data(), spv.size() * sizeof(u32));
    CHECK_MESSAGE(spirv_valid(p), name);
}

std::unordered_map<uint32_t, uint32_t> function_controls(const std::vector<u32>& spv) {
    std::unordered_map<uint32_t, uint32_t> ctrls;
    for (size_t pos = 5u; pos < spv.size();) {
        const uint32_t wc = spv[pos] >> 16;
        const uint16_t op = (uint16_t)(spv[pos] & 0xFFFFu);
        if (op == 54u && wc == 5u) ctrls[spv[pos + 2u]] = spv[pos + 3u];
        pos += wc;
    }
    return ctrls;
}

}   // namespace

TEST_CASE("spirv_page_coalesce matches real EmitSPIRV helpers and preserves stage FunctionControl") {
    struct StageCase {
        Stage stage;
        const char* name;
        uint32_t expected_ctrl;   // 1 = Inline (Compute), 2 = DontInline (Fragment / VertexB)
    };
    const StageCase cases[] = {
        {Stage::Compute, "compute_real_pt", 1u},
        {Stage::Fragment, "fragment_real_pt", 2u},
        {Stage::VertexB, "vertex_real_pt", 2u},
    };
    for (const auto& tc : cases) {
        CAPTURE(tc.name);
        const std::vector<u32> src = emit_real_global_loads(tc.stage, 6);
        REQUIRE(src.size() >= 64u);
        validate_spv(src, (std::string(tc.name) + "_src").c_str());

        const auto src_ctrls = function_controls(src);
        uint32_t helper_ctrl_matches = 0;
        for (const auto& [fid, ctrl] : src_ctrls) {
            if (ctrl == tc.expected_ctrl) helper_ctrl_matches++;
        }
        CHECK(helper_ctrl_matches >= 1u);

        std::vector<uint32_t> out;
        spirv_page_coalesce::Report rep{};
        REQUIRE(spirv_page_coalesce::coalesce(src.data(), src.size(), out, 4u, &rep));
        CHECK(rep.groups >= 1u);
        CHECK(rep.walks_eliminated >= 4u);
        validate_spv(out, (std::string(tc.name) + "_opt").c_str());

        // Every newly emitted coalescer helper must preserve the translator's stage FunctionControl!
        const uint32_t orig_bound = src[3];
        const auto out_ctrls = function_controls(out);
        uint32_t new_helpers = 0;
        for (const auto& [fid, ctrl] : out_ctrls) {
            if (fid >= orig_bound) {
                CHECK(ctrl == tc.expected_ctrl);
                new_helpers++;
            }
        }
        CHECK(new_helpers >= 2u);
    }
}
