// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) Letters a game keeps as pictures of their coverage, drawn larger than those pictures (the role `letters`,
// gpu/vk/game_shaders.h; vk_shader.cpp letters_of): the plain linear sample spreads each edge over as many pixels as the
// letter is enlarged by, and the text is soft on every screen larger than the one it was drawn for. This pass gives the
// sample's coverage an edge one pixel wide again, where the letter's own edge is.
//
// The coverage: the 16 texels around, through the cubic (Catmull-Rom) that keeps a curve round, then a ramp as much steeper
// as the letter is enlarged, about one half, which is where the edge is: the strokes keep their thickness. A stroke thinner
// than a texel has no texel of full coverage, and a ramp about one half would thin it or lose it: the ramp is the steeper
// the more the texels around differ, and plain where they differ by half or less.
// A letter kept with its border has both in the one channel: the border from none to half, the letter from half to full. Each half is
// a coverage of its own then, with an edge and a ramp of its own.
// At 1:1 and below the sample is the game's own, to the bit; from there to 1.12x it goes over to the ramp.
//
// Which textures hold letters is the caller's to know. The enlargement is read from the coordinate's own derivatives, so it
// is right for any place on the screen, any output size and a text the game makes larger or smaller as it moves.

#pragma once

#include <array>
#include <bit>

#include "shader_recompiler/frontend/ir/ir_emitter.h"
#include "shader_recompiler/frontend/ir/program.h"

namespace Shader::Optimization {
namespace letters_detail {

/// Catmull-Rom's weights of the four texels in a row, `f` past the second
inline std::array<IR::F32, 4> Cubic(IR::IREmitter& ir, const IR::F32& f) {
    const auto poly = [&](float c3, float c2, float c1, float c0) {
        return IR::F32{ir.FPFma(ir.FPFma(ir.FPFma(ir.Imm32(c3), f, ir.Imm32(c2)), f, ir.Imm32(c1)), f, ir.Imm32(c0))};
    };
    return {poly(-0.5f, 1.0f, -0.5f, 0.0f), poly(1.5f, -2.5f, 0.0f, 1.0f), poly(-1.5f, 2.0f, 0.5f, 0.0f),
            poly(0.5f, -0.5f, 0.0f, 0.0f)};
}

/// Whether the pass can take this sample: a plain 2D one or a layer's, with no bias, clamp or offset
inline bool Plain(const IR::Inst& read) {
    const auto info = read.Flags<IR::TextureInstInfo>();
    return read.GetOpcode() == IR::Opcode::ImageSampleImplicitLod && (info.type == TextureType::Color2D || info.type == TextureType::ColorArray2D) &&
           !info.is_depth && !info.has_bias && !info.has_lod_clamp && read.Arg(2).IsEmpty() && read.Arg(3).IsEmpty();
}

/// The coverage of `read`'s place, emitted right after it; `border`: the letters are kept with their border
inline IR::F32 Coverage(IR::Block& block, IR::Inst& read, u32 channel, bool border) {
    const auto after = std::next(IR::Block::InstructionList::s_iterator_to(read));
    IR::IREmitter ir{block, after};
    const auto image = [&](IR::Opcode op, std::initializer_list<IR::Value> args) {
        auto info = read.Flags<IR::TextureInstInfo>();
        info.gather_component.Assign(channel);
        return IR::Value{&*block.PrependNewInst(after, op, args, std::bit_cast<u32>(info))};
    };
    const auto clamp01 = [&](const IR::F32& v) { return IR::F32{ir.FPSaturate(v)}; };
    const IR::Value own_handle{read.Arg(0)};
    const IR::F32 own{ir.CompositeExtract(IR::Value{&read}, channel)};

    // the place, in texels
    const IR::Value size{image(IR::Opcode::ImageQueryDimensions, {own_handle, ir.Imm32(0u), ir.Imm1(true)})};
    const std::array<IR::F32, 2> texels{IR::F32{ir.ConvertUToF(32, 32, IR::U32{ir.CompositeExtract(size, 0)})},
                                        IR::F32{ir.ConvertUToF(32, 32, IR::U32{ir.CompositeExtract(size, 1)})}};
    std::array<IR::F32, 2> base, part, across, down;
    for (u32 i = 0; i < 2; i++) {
        const IR::F32 uv{ir.CompositeExtract(read.Arg(1), i)};
        const IR::F32 at{ir.FPAdd(ir.FPMul(uv, texels[i]), ir.Imm32(-0.5f))};
        base[i] = IR::F32{ir.FPFloor(at)};
        part[i] = IR::F32{ir.FPAdd(at, IR::F32{ir.FPNeg(base[i])})};
        across[i] = IR::F32{ir.FPMul(ir.DPdxCoarse(uv), texels[i])};
        down[i] = IR::F32{ir.FPMul(ir.DPdyCoarse(uv), texels[i])};
    }
    // pixels a texel is drawn over, by the side it is enlarged least
    const auto square = [&](const std::array<IR::F32, 2>& v) {
        return IR::F32{ir.FPFma(v[0], v[0], IR::F32{ir.FPMul(v[1], v[1])})};
    };
    const IR::F32 step{ir.FPMax(IR::F32{ir.FPMax(square(across), square(down))}, ir.Imm32(1.0f / 256.0f))};   // (16x at most)
    const IR::F32 scale{ir.FPRecipSqrt(step)};

    // the 16 texels, four a gather: (0, 1) (1, 1) (1, 0) (0, 0)
    std::array<std::array<IR::F32, 4>, 4> t;   // (by row)
    const bool layers = read.Flags<IR::TextureInstInfo>().type == TextureType::ColorArray2D;
    const IR::F32 layer = layers ? IR::F32{ir.CompositeExtract(read.Arg(1), 2)} : IR::F32{};
    const std::array<IR::F32, 2> texel{IR::F32{ir.FPRecip(texels[0])}, IR::F32{ir.FPRecip(texels[1])}};
    for (u32 y = 0; y < 4; y += 2)
        for (u32 x = 0; x < 4; x += 2) {
            const IR::F32 u{ir.FPMul(IR::F32{ir.FPAdd(base[0], ir.Imm32(float(x)))}, texel[0])};
            const IR::F32 v{ir.FPMul(IR::F32{ir.FPAdd(base[1], ir.Imm32(float(y)))}, texel[1])};
            const IR::Value at{layers ? ir.CompositeConstruct(u, v, layer) : ir.CompositeConstruct(u, v)};
            const IR::Value four{image(IR::Opcode::ImageGather, {own_handle, at, IR::Value{}, IR::Value{}})};
            t[y + 1][x] = IR::F32{ir.CompositeExtract(four, 0)};
            t[y + 1][x + 1] = IR::F32{ir.CompositeExtract(four, 1)};
            t[y][x + 1] = IR::F32{ir.CompositeExtract(four, 2)};
            t[y][x] = IR::F32{ir.CompositeExtract(four, 3)};
        }
    const auto wx = Cubic(ir, part[0]), wy = Cubic(ir, part[1]);
    IR::F32 cubic, least = t[0][0], most = t[0][0];
    for (u32 y = 0; y < 4; y++) {
        IR::F32 row{ir.FPMul(t[y][0], wx[0])};
        for (u32 x = 0; x < 4; x++) {
            if (x) row = IR::F32{ir.FPFma(t[y][x], wx[x], row)};
            if (x || y) least = IR::F32{ir.FPMin(least, t[y][x])}, most = IR::F32{ir.FPMax(most, t[y][x])};
        }
        cubic = y ? IR::F32{ir.FPFma(row, wy[y], cubic)} : IR::F32{ir.FPMul(row, wy[0])};
    }

    // the ramp about one half, of a coverage, the least and the most of it around
    const auto ramp = [&](const IR::F32& at, const IR::F32& low, const IR::F32& high) {
        const IR::F32 differ{ir.FPAdd(high, IR::F32{ir.FPNeg(low)})};
        const IR::F32 sure{clamp01(IR::F32{ir.FPFma(differ, ir.Imm32(2.0f), ir.Imm32(-1.0f))})};
        const IR::F32 steep{ir.FPFma(IR::F32{ir.FPAdd(scale, ir.Imm32(-1.0f))}, sure, ir.Imm32(1.0f))};
        return clamp01(IR::F32{ir.FPFma(IR::F32{ir.FPAdd(at, ir.Imm32(-0.5f))}, steep, ir.Imm32(0.5f))});
    };
    // (kept within what is around it: over the border's level the cubic's overshoot would be some of the letter, beside no letter)
    const IR::F32 level = border ? IR::F32{ir.FPMin(ir.FPMax(cubic, least), most)} : cubic;
    const auto half = [&](float from) {   // (what is kept from `from` to a half past it, as a coverage of its own)
        const auto of = [&](const IR::F32& v) { return IR::F32{ir.FPFma(v, ir.Imm32(2.0f), ir.Imm32(-2.0f * from))}; };
        return ramp(of(level), clamp01(of(least)), clamp01(of(most)));
    };
    const IR::F32 edge = border ? IR::F32{ir.FPMul(IR::F32{ir.FPAdd(half(0.0f), half(0.5f))}, ir.Imm32(0.5f))} : ramp(cubic, least, most);
    // (0 to 1.02x, 1 from 1.12x)
    const IR::F32 much{clamp01(IR::F32{ir.FPFma(scale, ir.Imm32(10.0f), ir.Imm32(-10.2f))})};
    return IR::F32{ir.FPFma(much, IR::F32{ir.FPAdd(edge, IR::F32{ir.FPNeg(own)})}, own)};
}

} // namespace letters_detail

/// The samples of the texture descriptors in `letters` (a bit each) take their coverage, `channel`, through the filter: how many.
/// `border`: the letters are kept with their border in that channel, which is its lower half
inline u32 LettersPass(IR::Program& program, u32 letters, u32 channel, bool border = false) {
    if (program.stage != Stage::Fragment || !letters || channel > 3) return 0;
    std::vector<std::pair<IR::Block*, IR::Inst*>> reads;
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions())
            if (letters_detail::Plain(inst)) {
                const u32 slot = inst.Flags<IR::TextureInstInfo>().descriptor_index;
                if (slot < 32 && (letters >> slot & 1)) reads.emplace_back(block, &inst);
            }
    u32 taken = 0;
    for (const auto& [block, read] : reads) {
        std::vector<IR::Inst*> uses;   // (the coverage as the program takes it out)
        for (IR::Block* b : program.blocks)
            for (IR::Inst& inst : b->Instructions())
                if (inst.GetOpcode() == IR::Opcode::CompositeExtractF32x4 && inst.Arg(1).U32() == channel &&
                    !inst.Arg(0).IsImmediate() && inst.Arg(0).InstRecursive() == read)
                    uses.push_back(&inst);
        if (uses.empty()) continue;
        const IR::F32 coverage{letters_detail::Coverage(*block, *read, channel, border)};
        for (IR::Inst* use : uses) use->ReplaceUsesWith(coverage);
        taken++;
    }
    if (taken) program.info.uses_derivatives = true;
    return taken;
}

} // namespace Shader::Optimization
