// A program that reads NVN2's graphics push constants, bank 24, past every uniform buffer's bank (synthetic IR through the
// real shader-info pass and EmitSPIRV): the bank is counted in its own place, and the module names it and validates. The
// lists held 18 banks, and it was counted and defined past their end.
#include <filesystem>
#include <fstream>
#include "check.h"
#include "gpu/vk/push_area.h"
#include "shader_recompiler/backend/spirv/emit_spirv.h"
#include "shader_recompiler/environment.h"
#include "shader_recompiler/frontend/ir/ir_emitter.h"
#include "shader_recompiler/ir_opt/passes.h"
#include "shader_recompiler/object_pool.h"

using namespace Shader;

namespace {
struct TestEnvironment final : Environment {
    TestEnvironment() { stage = Stage::Fragment; }
    u64 ReadInstruction(u32) override { return 0; }
    u32 ReadCbufValue(u32, u32) override { return 0; }
    TextureType ReadTextureType(u32) override { return TextureType::Color2D; }
    TexturePixelFormat ReadTexturePixelFormat(u32) override { return {}; }
    bool IsTexturePixelFormatInteger(u32) override { return false; }
    u32 ReadViewportTransformState() override { return 1; }
    u32 TextureBoundBuffer() const override { return 0; }
    u32 LocalMemorySize() const override { return 0; }
    u32 SharedMemorySize() const override { return 0; }
    std::array<u32, 3> WorkgroupSize() const override { return {1, 1, 1}; }
    bool HasHLEMacroState() const override { return false; }
    std::optional<ReplaceConstant> GetReplaceConstBuffer(u32, u32) override { return std::nullopt; }
    void Dump(u64, u64) override {}
};
}

TEST_CASE("a program reads the graphics push constants from a bank of their own") {
    constexpr u32 bank = lsvk::kGraphicsPushBank;
    ObjectPool<IR::Inst> pool;
    IR::Block block{pool};
    IR::Program program;
    program.stage = Stage::Fragment;
    program.blocks.push_back(&block);
    program.post_order_blocks.push_back(&block);
    IR::AbstractSyntaxNode node{}, ret{};
    node.type = IR::AbstractSyntaxNode::Type::Block, node.data.block = &block;
    ret.type = IR::AbstractSyntaxNode::Type::Return;
    program.syntax_list = {node, ret};
    IR::IREmitter ir{block};
    for (u32 i = 0; i < 4; i++) ir.SetFragColor(0, i, ir.GetFloatCbuf(ir.Imm32(bank), ir.Imm32(4 * i)));
    ir.Epilogue();

    TestEnvironment env;
    Optimization::CollectShaderInfoPass(env, program);
    const Info& info = program.info;
    REQUIRE(info.constant_buffer_used_sizes.size() > bank);
    CHECK(info.constant_buffer_used_sizes[bank] == 16);
    CHECK(info.constant_buffer_mask == 1u << bank);
    REQUIRE(info.constant_buffer_descriptors.size() == 1);
    CHECK(info.constant_buffer_descriptors[0].index == bank);

    Profile profile{};
    profile.supported_spirv = 0x00010600;
    profile.support_descriptor_aliasing = true;
    const std::vector<u32> code = Backend::SPIRV::EmitSPIRV(profile, program);
    TempDir dir;
    const auto path = dir.path / "push_bank.spv";
    std::ofstream(path, std::ios::binary).write(reinterpret_cast<const char*>(code.data()), std::streamsize(code.size() * 4));
    CHECK(spirv_valid(path.string(), "--uniform-buffer-standard-layout"));
}
