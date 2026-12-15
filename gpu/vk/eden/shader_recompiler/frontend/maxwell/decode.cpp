// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: Copyright 2021 yuzu Emulator Project
// SPDX-License-Identifier: GPL-2.0-or-later

#include <algorithm>
#include <array>
#include <bit>
#include <memory>
#include <ranges>
#include <string_view>

#include "common/assert.h"
#include "common/common_types.h"
#include "shader_recompiler/exception.h"
#include "shader_recompiler/frontend/maxwell/decode.h"
#include "shader_recompiler/frontend/maxwell/opcodes.h"

namespace Shader::Maxwell {

consteval std::pair<u64, u64> MaskValueFromEncoding(const char data[20]) noexcept {
    u64 mask = 0, value = 0, bit = u64(1) << 63;
    for (int i = 0; i < 20; ++i)
        switch (data[i]) {
        case '0':
            mask |= bit;
            bit >>= 1;
            break;
        case '1':
            mask |= bit;
            value |= bit;
            bit >>= 1;
            break;
        case '-':
            bit >>= 1;
            break;
        default:
            break;
        }
    return { mask, value };
}

namespace {

// The number of opcodes, derived from the X-macro list itself, so the table
// arrays track the list: removing or adding an opcode resizes them, instead
// of leaving a zero-initialized entry behind.
constexpr size_t CountOpcodes() {
    size_t n = 0;
#define INST(name, cute, encode) ++n;
#include "maxwell.inc"
#undef INST
    return n;
}
constexpr size_t const NUM_OPCODES = CountOpcodes();

// The decode table: one entry per opcode, in X-macro order, with its mask and value
// precomputed at compile time. Every opcode's encoding specifies the top 3 bits of the
// 16-bit opcode field (bits 63, 62, 61 of the insn), so an insn can only match an opcode
// in the group its own top 3 bits select. The entries are stable-sorted by that group,
// so each group is a contiguous run of the sorted array in X-macro order: Decode scans
// just that run, the first match winning, instead of all 283 opcodes.
struct Entry {
    u64 mask;
    u64 value;
    Opcode opcode;
};

constexpr Entry const ENTRIES[NUM_OPCODES] = {
#define INST(name, cute, encode) { MaskValueFromEncoding(encode).first, MaskValueFromEncoding(encode).second, Opcode::name },
#include "maxwell.inc"
#undef INST
};

// The 8 groups, each a (start, count) run into SORTED: the entries whose value's top 3
// bits equal the group index, in X-macro order. Built at compile time from ENTRIES, so it
// tracks the X-macro order and the encodings without being written by hand.
struct Group {
    size_t start;
    size_t count;
};

constexpr std::array<Group, 8> BuildGroups() {
    size_t count[8] = { 0, 0, 0, 0, 0, 0, 0, 0 };
    for (const auto& e : ENTRIES) {
        count[(e.value >> 61) & 7]++;
    }
    std::array<Group, 8> groups{};
    size_t start = 0;
    for (int g = 0; g < 8; ++g) {
        groups[g] = { start, count[g] };
        start += count[g];
    }
    return groups;
}

constexpr std::array<Group, 8> const GROUPS = BuildGroups();

// ENTRIES stable-sorted by group: the entries of group g, in X-macro order, occupy
// SORTED[GROUPS[g].start .. GROUPS[g].start + GROUPS[g].count).
constexpr std::array<Entry, NUM_OPCODES> BuildSorted() {
    std::array<Entry, NUM_OPCODES> sorted{};
    size_t pos[8] = { 0, 0, 0, 0, 0, 0, 0, 0 };
    for (const auto& e : ENTRIES) {
        auto const g = (e.value >> 61) & 7;
        sorted[GROUPS[g].start + pos[g]++] = e;
    }
    return sorted;
}

constexpr std::array<Entry, NUM_OPCODES> const SORTED = BuildSorted();

// F5: the grouping holds only if every encoding fixes the top 3 bits of the
// opcode field (bits 63, 62, 61 of the insn) - a wildcard there would let one
// encoding be reachable from more than one group, which the table cannot
// represent. Check it at compile time.
constexpr bool AllMasksFixGroupBits() {
    for (const auto& e : ENTRIES) {
        if (((e.mask >> 61) & 7) != 7)
            return false;
    }
    return true;
}
static_assert(AllMasksFixGroupBits(),
              "every opcode's encoding must fix the top 3 bits of the opcode field (the group bits)");
}   // namespace

Opcode Decode(u64 insn) {
    auto const g = (insn >> 61) & 7;
    auto const& group = GROUPS[g];
    for (size_t i = group.start; i < group.start + group.count; ++i) {
        auto const& e = SORTED[i];
        if ((insn & e.mask) == e.value) {
            return e.opcode;
        }
    }
    ASSERT_MSG(false, "Invalid insn {:#016x}", insn);
    return Opcode::NOP;
}

} // namespace Shader::Maxwell
