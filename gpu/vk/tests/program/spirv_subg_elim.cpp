// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) Tests for gpu/vk/spirv_subg_elim.h: vacuous uniform-subgroup elimination in GLCompute entry blocks.
#include "check.h"
#include "source_text.h"
#include "spirv_operands.h"
#include "spirv_pass_common.h"
#include "gpu/vk/fallback_lanes.h"

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "cut/spirv_subg_elim_pass.inc"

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

struct SubgSpec {
    uint32_t exec_model = 5u;   // 5=GLCompute, 4=Fragment
    uint32_t wg_x = 8u, wg_y = 8u, wg_z = 4u;
    bool use_find_umsb_idiom = true;   // Eden's FindUMsb(ballot.x & -ballot.x) vs OpGroupNonUniformBallotFindLSB
    bool emit_any_true = true;
    bool any_non_true = false;
    bool emit_shuffle = true;
    uint32_t shuffle_builtin = 27u;    // 27=LocalInvocationId, 26=WorkgroupId
    uint32_t shuffle_comp = 2u;        // 0=x, 1=y, 2=z
    bool emit_select_with_sglid = true;
    bool place_in_second_block = false;
    bool duplicate_entry = false;
    bool use_local_size_id = false;
};

Words build_subg_module(const SubgSpec& s) {
    Words b;
    constexpr uint32_t kVoid = 1, kBool = 2, kU32 = 3, kUVec3 = 4, kUVec4 = 5, kFnVoid = 6;
    constexpr uint32_t kPtrInUVec3 = 7, kPtrInU32 = 8, kGlsl = 9;
    constexpr uint32_t kTrue = 10, kFalse = 11, kC0 = 12, kC3 = 13, kC31 = 14, kC32 = 15, kC8 = 16, kC4 = 17;
    constexpr uint32_t kVarLid = 20, kVarWgid = 21, kVarSgLid = 22, kEntry = 25;
    uint32_t next_id = 30u;

    emit(b, 17u, {1u});    // Shader
    emit(b, 17u, {61u});   // GroupNonUniform
    emit(b, 17u, {62u});   // GroupNonUniformVote
    emit(b, 17u, {64u});   // GroupNonUniformBallot
    emit(b, 17u, {65u});   // GroupNonUniformShuffle
    emit_str(b, 11u, {kGlsl}, "GLSL.std.450");
    emit(b, 14u, {0u, 1u});   // Logical GLSL450

    Words iface = {kVarLid, kVarWgid};
    if (s.emit_select_with_sglid) iface.push_back(kVarSgLid);
    auto emit_ep = [&](const char* name) {
        const size_t len = std::strlen(name) + 1u;
        const size_t sw = (len + 3u) / 4u;
        b.push_back(((uint32_t)(3u + sw + iface.size()) << 16) | 15u);
        b.push_back(s.exec_model);
        b.push_back(kEntry);
        for (size_t i = 0; i < sw; i++) {
            uint32_t w = 0;
            for (size_t j = 0; j < 4u && i * 4u + j < len; j++) w |= (uint32_t)(uint8_t)name[i * 4u + j] << (j * 8u);
            b.push_back(w);
        }
        for (uint32_t id : iface) b.push_back(id);
    };
    emit_ep("main");
    if (s.duplicate_entry) emit_ep("main2");

    if (s.exec_model == 5u) {
        if (s.use_local_size_id) emit(b, 331u, {kEntry, 38u, kC8, kC8, kC4});
        else emit(b, 16u, {kEntry, 17u, s.wg_x, s.wg_y, s.wg_z});
    } else if (s.exec_model == 4u) {
        emit(b, 16u, {kEntry, 7u});
    }

    emit(b, 71u, {kVarLid, 11u, 27u});     // BuiltIn LocalInvocationId
    emit(b, 71u, {kVarWgid, 11u, 26u});    // BuiltIn WorkgroupId
    if (s.emit_select_with_sglid) emit(b, 71u, {kVarSgLid, 11u, 41u});   // BuiltIn SubgroupLocalInvocationId

    emit(b, 19u, {kVoid});
    emit(b, 20u, {kBool});
    emit(b, 21u, {kU32, 32u, 0u});
    emit(b, 23u, {kUVec3, kU32, 3u});
    emit(b, 23u, {kUVec4, kU32, 4u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 32u, {kPtrInUVec3, 1u, kUVec3});
    emit(b, 32u, {kPtrInU32, 1u, kU32});
    emit(b, 41u, {kBool, kTrue});
    emit(b, 42u, {kBool, kFalse});
    emit(b, 43u, {kU32, kC0, 0u});
    emit(b, 43u, {kU32, kC3, 3u});     // Scope::Subgroup
    emit(b, 43u, {kU32, kC31, 31u});
    emit(b, 43u, {kU32, kC32, 32u});
    emit(b, 43u, {kU32, kC8, 8u});
    emit(b, 43u, {kU32, kC4, 4u});
    emit(b, 59u, {kPtrInUVec3, kVarLid, 1u});
    emit(b, 59u, {kPtrInUVec3, kVarWgid, 1u});
    if (s.emit_select_with_sglid) emit(b, 59u, {kPtrInU32, kVarSgLid, 1u});

    emit(b, 54u, {kVoid, kEntry, 0u, kFnVoid});
    const uint32_t lbl0 = next_id++;
    emit(b, 248u, {lbl0});

    const uint32_t lid_v = next_id++, lid_x = next_id++;
    emit(b, 61u, {kUVec3, lid_v, kVarLid});
    emit(b, 81u, {kU32, lid_x, lid_v, 0u});

    uint32_t lbl_merge = 0;
    if (s.place_in_second_block) {
        const uint32_t cond = next_id++, lbl1 = next_id++;
        lbl_merge = next_id++;
        emit(b, 171u, {kBool, cond, lid_x, kC0});
        emit(b, 247u, {lbl_merge, 0u});
        emit(b, 250u, {cond, lbl1, lbl_merge});
        emit(b, 248u, {lbl1});
    }

    if (s.emit_any_true) {
        const uint32_t any_id = next_id++;
        uint32_t pred = kTrue;
        if (s.any_non_true) {
            pred = next_id++;
            emit(b, 171u, {kBool, pred, lid_x, kC0});
        }
        emit(b, 335u, {kBool, any_id, kC3, pred});
    }

    if (s.emit_shuffle) {
        const uint32_t src_var = (s.shuffle_builtin == 26u) ? kVarWgid : kVarLid;
        const uint32_t vvec = next_id++, vcomp = next_id++;
        emit(b, 61u, {kUVec3, vvec, src_var});
        emit(b, 81u, {kU32, vcomp, vvec, s.shuffle_comp});

        const uint32_t bal = next_id++;
        emit(b, 339u, {kUVec4, bal, kC3, kTrue});
        uint32_t lane = 0;
        if (s.use_find_umsb_idiom) {
            const uint32_t bx = next_id++, neg = next_id++, iso = next_id++, msb = next_id++, msk = next_id++;
            emit(b, 81u, {kU32, bx, bal, 0u});
            emit(b, 126u, {kU32, neg, bx});
            emit(b, 199u, {kU32, iso, bx, neg});
            emit(b, 12u, {kU32, msb, kGlsl, 75u, iso});   // GLSL.std.450 FindUMsb
            emit(b, 199u, {kU32, msk, msb, kC31});
            lane = msk;
        } else {
            lane = next_id++;
            emit(b, 343u, {kU32, lane, kC3, bal});        // OpGroupNonUniformBallotFindLSB
        }
        const uint32_t shuf = next_id++;
        emit(b, 345u, {kU32, shuf, kC3, vcomp, lane});
        if (s.emit_select_with_sglid) {
            const uint32_t sgl = next_id++, in_bounds = next_id++, sel = next_id++;
            emit(b, 61u, {kU32, sgl, kVarSgLid});
            emit(b, 178u, {kBool, in_bounds, sgl, kC32});
            emit(b, 169u, {kU32, sel, in_bounds, shuf, vcomp});
            const uint32_t use = next_id++;
            emit(b, 128u, {kU32, use, sel, kC0});
        } else {
            const uint32_t use = next_id++;
            emit(b, 128u, {kU32, use, shuf, kC0});
        }
    }

    if (s.place_in_second_block) {
        emit(b, 249u, {lbl_merge});
        emit(b, 248u, {lbl_merge});
    }
    emit(b, 253u, {});
    emit(b, 56u, {});

    Words m{0x07230203u, 0x00010600u, 0u, next_id, 0u};
    m.insert(m.end(), b.begin(), b.end());
    return m;
}

}   // namespace

TEST_CASE("Vacuous entry-block Any(true) and uniform Shuffle(LocalInvocationId.z) are eliminated and become lane-free") {
    for (bool find_umsb : {true, false}) {
        SubgSpec s{};
        s.wg_x = 8u; s.wg_y = 8u; s.wg_z = 8u;   // x*y == 64 -> LocalInvocationId.z is Wave64-uniform!
        s.use_find_umsb_idiom = find_umsb;
        const Words spv = build_subg_module(s);
        validate_spirv(spv);
        CHECK_FALSE(fallback_lanes::spirv_lane_free(spv.data(), spv.size()));

        Words out;
        spirv_subg_elim::Report rep{};
        REQUIRE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out, &rep));
        CHECK(rep.any_eliminated == 1u);
        CHECK(rep.shuffles_eliminated == 1u);
        CHECK(rep.dead_insns_removed > 0u);
        CHECK(rep.removed_sg_builtins == 1u);
        CHECK(fallback_lanes::spirv_lane_free(out.data(), out.size()));
        validate_spirv(out);

        // Idempotent: second pass finds nothing left to remove.
        Words out2;
        CHECK_FALSE(spirv_subg_elim::eliminate(out.data(), out.size(), out2));
    }
}

TEST_CASE("WorkgroupId is Wave64-uniform even when x*y is not divisible by 64, while LocalInvocationId.z requires x*y%32==0") {
    // LocalSize 4x4x4 = 64 total, but x*y = 16 (NOT divisible by 32 -> not uniform within a 32-lane warp).
    SUBCASE("LocalInvocationId.z in 4x4x4 is NOT 32-lane-uniform -> shuffle NOT eliminated") {
        SubgSpec s{};
        s.wg_x = 4u; s.wg_y = 4u; s.wg_z = 4u;
        s.emit_any_true = false;
        s.shuffle_builtin = 27u;
        s.shuffle_comp = 2u;
        const Words spv = build_subg_module(s);
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out));
    }

    // LocalSize 8x4x4 = 128 total: x*y = 32 -> constant across each 32-lane Maxwell warp half.
    SUBCASE("LocalInvocationId.z in 8x4x4 IS 32-lane-uniform -> shuffle eliminated") {
        SubgSpec s{};
        s.wg_x = 8u; s.wg_y = 4u; s.wg_z = 4u;
        s.emit_any_true = false;
        s.shuffle_builtin = 27u;
        s.shuffle_comp = 2u;
        const Words spv = build_subg_module(s);
        validate_spirv(spv);
        Words out;
        spirv_subg_elim::Report rep{};
        REQUIRE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out, &rep));
        CHECK(rep.shuffles_eliminated == 1u);
        CHECK(fallback_lanes::spirv_lane_free(out.data(), out.size()));
        validate_spirv(out);
    }

    SUBCASE("WorkgroupId.x in 8x4x4 IS Wave64-uniform -> shuffle eliminated") {
        SubgSpec s{};
        s.wg_x = 8u; s.wg_y = 4u; s.wg_z = 4u;
        s.emit_any_true = false;
        s.shuffle_builtin = 26u;
        s.shuffle_comp = 0u;
        const Words spv = build_subg_module(s);
        validate_spirv(spv);
        Words out;
        spirv_subg_elim::Report rep{};
        REQUIRE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out, &rep));
        CHECK(rep.shuffles_eliminated == 1u);
        CHECK(fallback_lanes::spirv_lane_free(out.data(), out.size()));
        validate_spirv(out);
    }

    SUBCASE("LocalInvocationId.x is never Wave64-uniform") {
        SubgSpec s{};
        s.wg_x = 64u; s.wg_y = 1u; s.wg_z = 1u;
        s.emit_any_true = false;
        s.shuffle_builtin = 27u;
        s.shuffle_comp = 0u;
        const Words spv = build_subg_module(s);
        Words out;
        CHECK_FALSE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out));
    }
}

TEST_CASE("Soundness guards: non-multiple-of-64 workgroup, divergent block, non-true Any, non-compute, duplicate entry, LocalSizeId") {
    SUBCASE("workgroup < 64 or non-multiple of 64 is rejected") {
        for (uint32_t x : {32u, 48u, 96u}) {
            SubgSpec s{};
            s.wg_x = x; s.wg_y = 1u; s.wg_z = 1u;
            s.shuffle_builtin = 26u;
            const Words spv = build_subg_module(s);
            Words out;
            CHECK_FALSE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out));
        }
    }

    SUBCASE("subgroup ops inside a non-entry conditional block are never rewritten") {
        SubgSpec s{};
        s.place_in_second_block = true;
        const Words spv = build_subg_module(s);
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out));
    }

    SUBCASE("OpGroupNonUniformAny with non-true predicate is never rewritten") {
        SubgSpec s{};
        s.emit_shuffle = false;
        s.any_non_true = true;
        const Words spv = build_subg_module(s);
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_subg_elim::eliminate(spv.data(), spv.size(), out));
    }

    SUBCASE("Fragment stage, duplicate entry points, and LocalSizeId are rejected") {
        SubgSpec sf{};
        sf.exec_model = 4u;
        Words out;
        CHECK_FALSE(spirv_subg_elim::eliminate(build_subg_module(sf).data(), build_subg_module(sf).size(), out));

        SubgSpec sd{};
        sd.duplicate_entry = true;
        const Words d = build_subg_module(sd);
        CHECK_FALSE(spirv_subg_elim::eliminate(d.data(), d.size(), out));

        SubgSpec sl{};
        sl.use_local_size_id = true;
        const Words l = build_subg_module(sl);
        CHECK_FALSE(spirv_subg_elim::eliminate(l.data(), l.size(), out));
    }
}

TEST_CASE("renderer wiring and switch registration for RX_VK_SPIRV_SUBG_ELIM") {
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    const std::string switches = read_repo_file("gpu/vk/switches.def");
    CHECK(src_has(switches, "SW(RX_VK_SPIRV_SUBG_ELIM, hw, bool,"));
    const std::string on_fn = src_block(draw, "bool spirv_subg_elim_on() {");
    CHECK(src_has(on_fn, "RX_VK_SPIRV_SUBG_ELIM"));
    CHECK(src_has(on_fn, "dev.policy.spirv_load_passes"));
    CHECK(src_has(src_block(draw, "uint64_t spirv_module_ids_tag() {"), "spirv_subg_elim::kModuleIdsTag"));
    CHECK(src_has(src_block(draw, "VkResult extern_guarded_shader_module("), "spirv_subg_elim::eliminate("));
}
