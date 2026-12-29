// The Ampere -> Maxwell lowering takes TXD with its handle in a uniform register (0xf6c) to Maxwell TXD.B, the handle before the
// coordinates, and PLOP3 with two results (each its own LUT) to one combination for each, never one that changes the other's source.
#include "check.h"
#include "model_lower.h"

static bool has(const Shader::Ampere::LoweredProgram& r, uint64_t want) {
    return std::find(r.instructions.begin(), r.instructions.end(), want) != r.instructions.end();
}
static uint64_t mov(uint32_t to, uint32_t from) {
    return 0x5c98000000070000ULL | to | (15ULL << 39) | (uint64_t{from} << 20);
}

TEST_CASE("TXD with a uniform handle lowers to TXD.B") {
    // TXD.B ARRAY_2D RGBA: R18, R16 <- (R20, R21, R22) with the gradients in R16.., the handle in UR4
    const auto r = lower(insn(0x14127f6c, 0xa0000410, 0x081e0f10, 0x001f4200));
    REQUIRE(r);
    CHECK(has(r, mov(249, 20)));
    CHECK(has(r, mov(250, 21)));
    CHECK(has(r, mov(251, 22)));
    // (its second pair does not follow the first: to R248.., then moved)
    CHECK(has(r, 0xde40000000070000ULL | 248 | (248ULL << 8) | (16ULL << 20) | (3ULL << 28) | (0xfULL << 31) | (7ULL << 51)));
    CHECK(has(r, mov(18, 248)));
    CHECK(has(r, mov(17, 251)));
    CHECK(r.required_texture_buffer == ~0U);
    CHECK(!lower(insn(0x14127f6c, 0xa0000410, 0x001e0f10, 0x001f4200)));   // without bit 91: no uniform handle
    CHECK(!lower(insn(0x14127f6c, 0x60000410, 0x081e0f10, 0x001f4200)));   // a cube
    // the bound form as before: the coordinates where they are
    CHECK(has(lower(insn(0x14127b6c, 0x20800010, 0x001e03ff, 0x001f4200)),
              0xde00000000070000ULL | 18 | (20ULL << 8) | (16ULL << 20) | (2ULL << 28) | (3ULL << 31) | (0ULL << 36) | (7ULL << 51)));
}

static uint32_t plop3(uint32_t t0, uint32_t t1, uint32_t a, uint32_t b, uint32_t c, uint32_t lut) {   // (words[2])
    return (lut & 7) | (c << 4) | ((lut >> 3) << 8) | (b << 13) | (t0 << 17) | (t1 << 20) | (a << 23);
}
TEST_CASE("PLOP3 with two results") {
    const auto and_or = [](uint32_t t, uint32_t a, uint32_t b, uint32_t c, bool or_) {   // PSETP: LUTs 0xfe and 0x80
        return 0x5090000000070000ULL | (uint64_t{t} << 3) | 7 | (uint64_t{a} << 12) | (or_ ? 1ULL << 24 : 0) |
               (uint64_t{b} << 29) | (uint64_t{c} << 39) | (or_ ? 1ULL << 45 : 0);
    };
    const auto at = [](const Shader::Ampere::LoweredProgram& r, uint64_t want) {
        return std::find(r.instructions.begin(), r.instructions.end(), want) - r.instructions.begin();
    };
    // P0 = P2 | P3 | P4, P1 = P2 & P3 & P4
    auto r = lower(insn(0x0080781c, 0, plop3(0, 1, 2, 3, 4, 0xfe), 0x000fc400));
    REQUIRE(r);
    CHECK(has(r, and_or(0, 2, 3, 4, true)));
    CHECK(has(r, and_or(1, 2, 3, 4, false)));
    // P2 is a source: P1 comes first
    r = lower(insn(0x0080781c, 0, plop3(2, 1, 2, 3, 4, 0xfe), 0x000fc400));
    REQUIRE(r);
    CHECK(at(r, and_or(1, 2, 3, 4, false)) < at(r, and_or(2, 2, 3, 4, true)));
    CHECK(at(r, and_or(2, 2, 3, 4, true)) < (long)r.instructions.size());
    // both are sources: one LOP3.LUT for each, from registers the sources were put in before
    r = lower(insn(0x0080781c, 0, plop3(2, 3, 2, 3, 4, 0xfe), 0x000fc400));
    REQUIRE(r);
    const auto lop3 = [](uint64_t lut, uint64_t t) {
        return 0x5be0000000070000ULL | 255 | (250ULL << 8) | (251ULL << 20) | (lut << 28) | (3ULL << 36) | (252ULL << 39) | (t << 48);
    };
    CHECK(has(r, lop3(0xfe, 2)));
    CHECK(has(r, lop3(0x80, 3)));
    CHECK(has(lower(insn(0x00c8781c, 0, plop3(0, 7, 2, 3, 4, 0xfe), 0x000fc400)), and_or(0, 2, 3, 4, true)));   // one result
}

TEST_CASE("surface atomics and reductions of 3D images") {
    // SUATOM.3D.ADD R8 <- [R0, R1, R2], R7; SURED.3D.ADD [R0..], R3
    const auto atomic = [](uint32_t w1) { return lower(insn(0x00087593, w1, 0x001ee000, 0x000ea400)); };
    const auto r = atomic(0xa0002407);
    REQUIRE(r);
    CHECK(has(r, 0xea00000000070000ULL | 8 | (0ULL << 8) | (7ULL << 20) | (5ULL << 33) | (0x24ULL << 36)));
    CHECK(has(atomic(0x00002407), 0xea00000000070000ULL | 8 | (7ULL << 20) | (0x24ULL << 36)));   // 1D as before
    CHECK(!atomic(0x20002407));                                                                   // (a buffer: refused)
    const auto s = lower(insn(0x0000759f, 0xa0002203, 0x0010e000, 0x0011e600));
    REQUIRE(s);
    CHECK(has(s, 0xeb40000000070000ULL | 3 | (5ULL << 33) | (0x22ULL << 36) | (1ULL << 51)));
    CHECK(!lower(insn(0x0000759f, 0x00002203, 0x0010e000, 0x0011e600)));                          // 1D: refused
}
