// SPDX-License-Identifier: GPL-3.0-or-later
// Letters kept as coverage pictures and drawn larger (ir_opt/letters_pass.h): the pass on a program of an interface's shape (one
// sample of a texture times a colour), its IR interpreted here at every pixel of a small letter drawn at each size. The letter is
// this file's own: a stem, a bar, a round and a line fainter than half.
#include "check.h"
#include <cmath>
#include <cstdio>
#include <stdexcept>
#include <unordered_map>
#include <vector>
#include "shader_recompiler/frontend/ir/ir_emitter.h"
#include "shader_recompiler/frontend/ir/program.h"
#include "shader_recompiler/object_pool.h"
#include "shader_recompiler/ir_opt/letters_pass.h"

using namespace Shader;

constexpr int kSide = 32;

/// The letter's coverage at a texel; `faint`: the thin line alone, 0.4 of a texel wide
float texel(int x, int y, bool faint) {
    if (x < 0 || y < 0 || x >= kSide || y >= kSide) return 0;
    if (faint) return y == 15 && x >= 6 && x < 26 ? 0.4f : 0.0f;
    float in = 0;
    for (int j = 0; j < 8; j++)
        for (int i = 0; i < 8; i++) {
            const float px = x + (i + 0.5f) / 8, py = y + (j + 0.5f) / 8, r = std::hypot(px - 19.3f, py - 19.6f);
            in += (px > 5.3f && px < 8.1f && py > 4.2f && py < 27.4f) || (px > 5.3f && px < 21.7f && py > 4.2f && py < 6.7f) ||
                  (r < 7.2f && r > 4.6f);
        }
    return in / 64;
}

/// The letter with a border 3.9 texels wide about it, in the one channel: the border to half, the letter from there to full
float bordered(int x, int y) {
    static const std::vector<float> all = [] {
        const auto in = [](float px, float py) { return texel(int(std::floor(px)), int(std::floor(py)), false) > 0.5f; };
        std::vector<float> c(kSide * kSide);
        for (int i = 0; i < kSide * kSide; i++) {
            float near = 0;
            for (int j = 0; j < 16; j++) {
                bool hit = false;
                const float px = i % kSide + (j % 4 + 0.5f) / 4, py = i / kSide + (j / 4 + 0.5f) / 4;
                for (int k = 0; k < 24 && !hit; k++) hit = in(px + 3.9f * std::cos(k * 0.2618f), py + 3.9f * std::sin(k * 0.2618f)) || in(px, py);
                near += hit;
            }
            c[i] = std::fmax(near / 16, texel(i % kSide, i / kSide, false)) / 2 + texel(i % kSide, i / kSide, false) / 2;
        }
        return c;
    }();
    return x < 0 || y < 0 || x >= kSide || y >= kSide ? 0 : all[y * kSide + x];
}

struct Built {
    ObjectPool<IR::Inst> insts{256};
    ObjectPool<IR::Block> blocks{4};
    IR::Program program;
    std::array<IR::Inst*, 4> writes{};
};
/// (the program's kinds: as an interface draws, a biased sample, one whose coverage is not taken out, one that draws from a
/// layer of the texture: the second, where the bordered letter is)
enum class Shape { Interface, Biased, RedOnly, Layer };
void build(Built& b, Shape shape, u32 slot = 0) {
    IR::Block* block = b.blocks.Create(b.insts);
    b.program.blocks.push_back(block);
    b.program.post_order_blocks.push_back(block);
    b.program.stage = Stage::Fragment;
    IR::IREmitter ir{*block};
    IR::TextureInstInfo info{};
    info.type.Assign(shape == Shape::Layer ? TextureType::ColorArray2D : TextureType::Color2D);
    info.descriptor_index.Assign(slot);
    const IR::F32 u = ir.GetAttribute(IR::Attribute::Generic1X), v = ir.GetAttribute(IR::Attribute::Generic1Y);
    const IR::Value uv = shape == Shape::Layer ? ir.CompositeConstruct(u, v, ir.Imm32(1.0f)) : ir.CompositeConstruct(u, v);
    const IR::Value bias = shape == Shape::Biased ? IR::Value{ir.Imm32(1.0f)} : IR::Value{};
    const IR::Value read{&*block->PrependNewInst(block->end(), IR::Opcode::ImageSampleImplicitLod, {IR::Value{}, uv, bias, IR::Value{}},
                                                 std::bit_cast<u32>(info))};
    for (u32 c = 0; c < (shape == Shape::RedOnly ? 3u : 4u); c++)
        ir.SetFragColor(0, c, ir.FPMul(IR::F32{ir.CompositeExtract(read, c)}, ir.GetAttribute(IR::Attribute(int(IR::Attribute::Generic0X) + c))));
    for (IR::Inst& inst : block->Instructions())
        if (inst.GetOpcode() == IR::Opcode::SetFragColor) b.writes[inst.Arg(1).U32()] = &inst;
}
size_t length(const Built& b) {
    size_t n = 0;
    for (const IR::Inst& inst : b.program.blocks[0]->Instructions()) (void)inst, n++;
    return n;
}

/// One pixel: uv its place, step the texels a pixel moves by
struct Eval {
    float u, v, step_x, step_y;
    bool faint = false;
    std::unordered_map<const IR::Inst*, std::array<float, 4>> memo{};
    float one(const IR::Value& a) { return (*this)(a)[0]; }
    static float picture(int x, int y, u32 c, bool faint, float layer) {
        return c != 3 ? 1.0f : layer == 1 ? bordered(x, y) : texel(x, y, faint);
    }
    std::array<float, 4> operator()(const IR::Value& value) {
        if (value.IsImmediate()) {
            const IR::Value r = value.Resolve();
            return {r.Type() == IR::Type::F32 ? r.F32() : r.Type() == IR::Type::U1 ? float(r.U1()) : float(r.U32())};
        }
        const IR::Inst* n = value.InstRecursive();
        if (const auto it = memo.find(n); it != memo.end()) return it->second;
        const auto a = [&](size_t i) { return one(n->Arg(i)); };
        std::array<float, 4> r{};
        switch (n->GetOpcode()) {
        case IR::Opcode::GetAttribute: {
            const auto at = n->Arg(0).Attribute();
            r[0] = at == IR::Attribute::Generic1X ? u : at == IR::Attribute::Generic1Y ? v : at == IR::Attribute::Generic0W ? 0.5f : 0.25f;
            break;
        }
        case IR::Opcode::CompositeConstructF32x2: r = {a(0), a(1)}; break;
        case IR::Opcode::CompositeConstructF32x3: r = {a(0), a(1), a(2)}; break;
        case IR::Opcode::CompositeExtractF32x2:
        case IR::Opcode::CompositeExtractF32x3:
        case IR::Opcode::CompositeExtractF32x4:
        case IR::Opcode::CompositeExtractU32x4: r[0] = (*this)(n->Arg(0))[n->Arg(1).U32()]; break;
        case IR::Opcode::ImageQueryDimensions: r = {float(kSide), float(kSide)}; break;
        case IR::Opcode::ConvertF32U32: r[0] = a(0); break;
        case IR::Opcode::ImageSampleImplicitLod: {
            const auto uv = (*this)(n->Arg(1));
            const float x = uv[0] * kSide - 0.5f, y = uv[1] * kSide - 0.5f, fx = x - std::floor(x), fy = y - std::floor(y);
            const int ix = int(std::floor(x)), iy = int(std::floor(y));
            for (u32 c = 0; c < 4; c++)
                r[c] = (picture(ix, iy, c, faint, uv[2]) * (1 - fx) + picture(ix + 1, iy, c, faint, uv[2]) * fx) * (1 - fy) +
                       (picture(ix, iy + 1, c, faint, uv[2]) * (1 - fx) + picture(ix + 1, iy + 1, c, faint, uv[2]) * fx) * fy;
            break;
        }
        case IR::Opcode::ImageGather: {   // (the four about the place, which must be well inside them)
            const auto uv = (*this)(n->Arg(1));
            const float x = uv[0] * kSide - 0.5f, y = uv[1] * kSide - 0.5f;
            const int ix = int(std::floor(x)), iy = int(std::floor(y));
            const u32 c = n->Flags<IR::TextureInstInfo>().gather_component;
            if (std::fabs(x - ix - 0.5f) > 0.01f || std::fabs(y - iy - 0.5f) > 0.01f) throw std::runtime_error("a gather near its edge");
            r = {picture(ix, iy + 1, c, faint, uv[2]), picture(ix + 1, iy + 1, c, faint, uv[2]), picture(ix + 1, iy, c, faint, uv[2]), picture(ix, iy, c, faint, uv[2])};
            break;
        }
        case IR::Opcode::DPdxCoarse: r[0] = one(n->Arg(0)) == u ? step_x / kSide : 0; break;
        case IR::Opcode::DPdyCoarse: r[0] = one(n->Arg(0)) == v ? step_y / kSide : 0; break;
        case IR::Opcode::FPAdd32: r[0] = a(0) + a(1); break;
        case IR::Opcode::FPMul32: r[0] = a(0) * a(1); break;
        case IR::Opcode::FPFma32: r[0] = std::fma(a(0), a(1), a(2)); break;
        case IR::Opcode::FPNeg32: r[0] = -a(0); break;
        case IR::Opcode::FPMin32: r[0] = std::fmin(a(0), a(1)); break;
        case IR::Opcode::FPMax32: r[0] = std::fmax(a(0), a(1)); break;
        case IR::Opcode::FPFloor32: r[0] = std::floor(a(0)); break;
        case IR::Opcode::FPRecip32: r[0] = 1.0f / a(0); break;
        case IR::Opcode::FPRecipSqrt32: r[0] = 1.0f / std::sqrt(a(0)); break;
        case IR::Opcode::FPSaturate32: r[0] = std::fmin(1.0f, std::fmax(0.0f, a(0))); break;
        default: throw std::runtime_error("an opcode the fixture does not evaluate");
        }
        return memo[n] = r;
    }
};

struct Drawn {
    double ink = 0;      // the letter's area, in texels
    int soft = 0;        // pixels that are neither the letter nor the ground
    float most = 0;
    bool colours = true;   // (the other channels are the vertex colour's)
};
/// The letter drawn `sx` by `sy` times its size
Drawn draw(Built& b, float sx, float sy, bool faint = false) {
    Drawn d;
    for (int y = 0; y < int(kSide * sy); y++)
        for (int x = 0; x < int(kSide * sx); x++) {
            Eval e{(x + 0.37f) / sx / kSide, (y + 0.61f) / sy / kSide, 1 / sx, 1 / sy, faint};
            const float a = e.one(b.writes[3]->Arg(2)) * 2;   // (over the vertex colour's half)
            d.ink += a / (sx * sy), d.soft += a > 0.04f && a < 0.96f, d.most = std::fmax(d.most, a);
            for (int c = 0; c < 3; c++) d.colours &= std::fabs(e.one(b.writes[c]->Arg(2)) - 0.25f) < 1e-6f;
        }
    return d;
}

TEST_CASE("a letter drawn larger keeps its thickness and has a sharp edge") {
    Built plain, sharp;
    build(plain, Shape::Interface), build(sharp, Shape::Interface);
    CHECK(Optimization::LettersPass(sharp.program, 1, 3) == 1);
    CHECK(sharp.program.info.uses_derivatives);
    for (const float s : {1.1f, 1.25f, 1.5f, 1.8f, 2.0f, 3.0f}) {
        CAPTURE(s);
        const Drawn was = draw(plain, s, s), is = draw(sharp, s, s);
        std::printf("%.2fx: ink %+.2f %%, soft pixels %d of %d\n", s, 100 * (is.ink / was.ink - 1), is.soft, was.soft);
        CHECK(std::fabs(is.ink / was.ink - 1) < 0.03);
        CHECK(is.soft < was.soft);
        if (s >= 1.5f) CHECK(is.soft * s < was.soft * 1.25);   // (an edge a pixel wide, in place of one s wide)
        CHECK(is.colours);
    }
    {   // (stretched: by the side enlarged least)
        const Drawn was = draw(plain, 1.5f, 2.0f), is = draw(sharp, 1.5f, 2.0f);
        CHECK(std::fabs(is.ink / was.ink - 1) < 0.03);
        CHECK(is.soft < was.soft);
        CHECK(draw(sharp, 1.0f, 2.0f).ink == draw(plain, 1.0f, 2.0f).ink);
        CHECK(draw(sharp, 2.0f, 1.0f).ink == draw(plain, 2.0f, 1.0f).ink);
    }
}

TEST_CASE("a letter kept with its border has both sharp, each as thick as it was") {
    Built plain, sharp, one;
    build(plain, Shape::Layer), build(sharp, Shape::Layer), build(one, Shape::Layer);
    CHECK(Optimization::LettersPass(sharp.program, 1, 3, true) == 1);
    CHECK(Optimization::LettersPass(one.program, 1, 3, false) == 1);
    // (`from`: the half of the channel, as the game's program takes the border or the letter out of it)
    const auto part = [](Built& b, float s, float from) {
        Drawn d;
        for (int y = 0; y < int(kSide * s); y++)
            for (int x = 0; x < int(kSide * s); x++) {
                Eval e{(x + 0.37f) / s / kSide, (y + 0.61f) / s / kSide, 1 / s, 1 / s};
                const float a = std::fmin(1.0f, std::fmax(0.0f, (e.one(b.writes[3]->Arg(2)) * 2 - from) * 2));
                d.ink += a / (s * s), d.soft += a > 0.04f && a < 0.96f;
            }
        return d;
    };
    for (const float s : {1.33f, 1.5f, 2.0f, 3.0f})
        for (const float from : {0.0f, 0.5f}) {
            CAPTURE(s);
            CAPTURE(from);
            const Drawn was = part(plain, s, from), is = part(sharp, s, from);
            std::printf("%s at %.2fx: ink %+.2f %%, soft pixels %d of %d\n", from ? "the letter" : "with its border", s,
                        100 * (is.ink / was.ink - 1), is.soft, was.soft);
            CHECK(std::fabs(is.ink / was.ink - 1) < 0.03);
            if (s >= 1.5f) CHECK(is.soft * s < was.soft * 1.25);
        }
    // (the border's outer corners: no speck of the letter there, where none of it is near)
    const auto near = [](float x, float y) {
        for (int j = -1; j <= 2; j++)
            for (int i = -1; i <= 2; i++)
                if (texel(int(std::floor(x - 0.5f)) + i, int(std::floor(y - 0.5f)) + j, false) > 0) return true;
        return false;
    };
    for (const float s : {1.25f, 1.33f, 2.0f}) {
        float most = 0;
        for (int y = 0; y < int(kSide * s); y++)
            for (int x = 0; x < int(kSide * s); x++) {
                const float u = (x + 0.37f) / s, v = (y + 0.61f) / s;
                if (near(u, v)) continue;
                Eval e{u / kSide, v / kSide, 1 / s, 1 / s};
                most = std::fmax(most, e.one(sharp.writes[3]->Arg(2)) * 2);
            }
        CAPTURE(s);
        CHECK(most < 0.505f);
    }
    // (as letters with no border, the ramp is about the border's own level: neither edge is one)
    for (const float from : {0.0f, 0.5f}) CHECK(part(one, 2.0f, from).soft > part(sharp, 2.0f, from).soft * 1.3);
}

TEST_CASE("at the size it is kept, and smaller, the sample is the game's own to the bit") {
    Built plain, sharp;
    build(plain, Shape::Interface), build(sharp, Shape::Interface);
    CHECK(Optimization::LettersPass(sharp.program, 1, 3) == 1);
    for (const float s : {1.0f, 1.01f, 0.75f, 0.5f})
        for (int i = 0; i < 400; i++) {
            Eval a{(3.13f + 0.061f * i) / kSide, (4.4f + 0.057f * i) / kSide, 1 / s, 1 / s}, c = a;
            CHECK(a.one(plain.writes[3]->Arg(2)) == c.one(sharp.writes[3]->Arg(2)));
        }
}

TEST_CASE("a line fainter than half is kept") {
    Built plain, sharp;
    build(plain, Shape::Interface), build(sharp, Shape::Interface);
    Optimization::LettersPass(sharp.program, 1, 3);
    for (const float s : {1.25f, 2.0f}) {
        const Drawn was = draw(plain, s, s, true), is = draw(sharp, s, s, true);
        std::printf("the faint line at %.2fx: ink %+.1f %%, at most %.2f (%.2f)\n", s, 100 * (is.ink / was.ink - 1), is.most, was.most);
        CHECK(std::fabs(is.ink / was.ink - 1) < 0.15);
        CHECK(is.most > 0.35f);
    }
}

TEST_CASE("what is no letter is left as it is") {
    const auto left = [](Shape shape, u32 slot, u32 letters, u32 channel) {
        Built b;
        build(b, shape, slot);
        const size_t before = length(b);
        CHECK(Optimization::LettersPass(b.program, letters, channel) == 0);
        CHECK(length(b) == before);
        CHECK_FALSE(b.program.info.uses_derivatives);
    };
    left(Shape::Interface, 0, 0, 3);        // no texture of letters
    left(Shape::Interface, 1, 1u << 0, 3);  // another descriptor's
    left(Shape::Biased, 0, 1, 3);
    left(Shape::RedOnly, 0, 1, 3);          // (its coverage is not read)
    left(Shape::Interface, 0, 1, 4);
    Built other;
    build(other, Shape::Interface, 5);
    CHECK(Optimization::LettersPass(other.program, 1u << 5, 3) == 1);
}
