// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) Tests for gpu/vk/spirv_fma_relax.h: structural NoContraction relaxation and stage/safety exclusions.
#include "check.h"

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "cut/spirv_fma_relax_pass.inc"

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

struct FmaSpec {
    uint32_t exec_model = 5u;   // 0=Vertex, 4=Fragment, 5=GLCompute
    uint32_t loc_inputs = 0u;
    uint32_t no_contractions = 60u;
    bool depth_replacing = false;
    bool coopmat = false;
    bool dot2_valve = false;
    bool software_mma = false;
    bool with_fconvert_nc = false;
    uint32_t pc_u64_count = 0u;
    bool pc_has_f32 = false;
    bool preserve_sz = true;
    bool duplicate_entry = false;
    size_t extra_nops = 0u;
};

Words make_fma_module(const FmaSpec& s) {
    Words b;
    constexpr uint32_t kVoid = 1, kF32 = 2, kU64 = 3, kFnVoid = 4, kEntry = 5, kLbl = 6, kCF1 = 7;
    constexpr uint32_t kPtrInF32 = 8, kPcStruct = 9, kPtrPc = 10, kPcVar = 11;
    uint32_t next_id = 12u;

    const uint32_t id_u32 = s.software_mma ? next_id++ : 0u;
    const uint32_t id_u32x2 = s.software_mma ? next_id++ : 0u;
    const uint32_t id_u32x4 = s.software_mma ? next_id++ : 0u;
    const uint32_t id_mma_ft = s.software_mma ? next_id++ : 0u;
    const uint32_t id_mma_fn = s.software_mma ? next_id++ : 0u;
    const uint32_t id_mma_a = s.software_mma ? next_id++ : 0u;
    const uint32_t id_mma_b = s.software_mma ? next_id++ : 0u;
    const uint32_t id_mma_c = s.software_mma ? next_id++ : 0u;
    const uint32_t id_mma_lbl = s.software_mma ? next_id++ : 0u;
    const uint32_t id_f16 = s.with_fconvert_nc ? next_id++ : 0u;
    const uint32_t id_fconv_to16 = s.with_fconvert_nc ? next_id++ : 0u;
    const uint32_t id_fconv_to32 = s.with_fconvert_nc ? next_id++ : 0u;

    std::vector<uint32_t> in_vars;
    for (uint32_t k = 0; k < s.loc_inputs; k++) in_vars.push_back(next_id++);
    std::vector<uint32_t> add_ids;
    for (uint32_t k = 0; k < s.no_contractions; k++) add_ids.push_back(next_id++);

    emit(b, 17u, {1u});   // Shader
    if (s.with_fconvert_nc) emit(b, 17u, {9u});   // Float16
    if (s.preserve_sz) emit(b, 17u, {4466u});   // CapabilitySignedZeroInfNanPreserve
    if (s.pc_u64_count > 0u) emit(b, 17u, {11u});   // Int64
    if (s.coopmat) emit(b, 17u, {6022u});   // CooperativeMatrixKHR
    if (s.dot2_valve) emit(b, 17u, {6912u});   // DotProductFloat16AccFloat32VALVE
    if (s.preserve_sz) emit_str(b, 10u, {}, "SPV_KHR_float_controls");
    emit(b, 14u, {0u, 1u});   // Logical GLSL450

    // EntryPoint interface
    Words ep_iface;
    for (uint32_t v : in_vars) ep_iface.push_back(v);
    if (s.pc_u64_count > 0u || s.pc_has_f32) ep_iface.push_back(kPcVar);
    auto emit_ep = [&](const char* name) {
        const size_t len = std::strlen(name) + 1u;
        const size_t sw = (len + 3u) / 4u;
        b.push_back(((uint32_t)(3u + sw + ep_iface.size()) << 16) | 15u);
        b.push_back(s.exec_model);
        b.push_back(kEntry);
        for (size_t i = 0; i < sw; i++) {
            uint32_t w = 0;
            for (size_t j = 0; j < 4u && i * 4u + j < len; j++) w |= (uint32_t)(uint8_t)name[i * 4u + j] << (j * 8u);
            b.push_back(w);
        }
        for (uint32_t id : ep_iface) b.push_back(id);
    };
    emit_ep("main");
    if (s.duplicate_entry) emit_ep("main2");

    if (s.exec_model == 5u) emit(b, 16u, {kEntry, 17u, 8u, 8u, 1u});
    else if (s.exec_model == 4u) emit(b, 16u, {kEntry, 7u});
    if (s.depth_replacing) emit(b, 16u, {kEntry, 12u});
    if (s.preserve_sz) emit(b, 16u, {kEntry, 4461u, 32u});

    // Decorations
    for (uint32_t k = 0; k < s.loc_inputs; k++) emit(b, 71u, {in_vars[k], 30u, k});   // Location k
    if (s.pc_u64_count > 0u || s.pc_has_f32) {
        emit(b, 71u, {kPcStruct, 2u});   // Block
        uint32_t m = 0, off = 0;
        if (s.pc_has_f32) {
            emit(b, 72u, {kPcStruct, m++, 35u, off});
            off += 8u;
        }
        for (uint32_t k = 0; k < s.pc_u64_count; k++) {
            emit(b, 72u, {kPcStruct, m++, 35u, off});
            off += 8u;
        }
    }
    for (uint32_t id : add_ids) emit(b, 71u, {id, 42u});   // NoContraction
    if (s.with_fconvert_nc) {
        emit(b, 71u, {id_fconv_to16, 42u});
        emit(b, 71u, {id_fconv_to32, 42u});
    }

    // Types & Constants
    emit(b, 19u, {kVoid});
    emit(b, 22u, {kF32, 32u});
    if (s.with_fconvert_nc) emit(b, 22u, {id_f16, 16u});
    if (s.software_mma) {
        emit(b, 21u, {id_u32, 32u, 0u});
        emit(b, 23u, {id_u32x2, id_u32, 2u});
        emit(b, 23u, {id_u32x4, id_u32, 4u});
        emit(b, 33u, {id_mma_ft, id_u32x2, id_u32x4, id_u32x2, id_u32x2});
    }
    if (s.pc_u64_count > 0u) emit(b, 21u, {kU64, 64u, 0u});
    emit(b, 33u, {kFnVoid, kVoid});
    emit(b, 43u, {kF32, kCF1, 0x3f800000u});
    if (s.loc_inputs > 0u) {
        emit(b, 32u, {kPtrInF32, 1u, kF32});
        for (uint32_t v : in_vars) emit(b, 59u, {kPtrInF32, v, 1u});
    }
    if (s.pc_u64_count > 0u || s.pc_has_f32) {
        Words sm;
        sm.push_back(kPcStruct);
        if (s.pc_has_f32) sm.push_back(kF32);
        for (uint32_t k = 0; k < s.pc_u64_count; k++) sm.push_back(kU64);
        b.push_back(((uint32_t)(1u + sm.size()) << 16) | 30u);
        b.insert(b.end(), sm.begin(), sm.end());
        emit(b, 32u, {kPtrPc, 9u, kPcStruct});
        emit(b, 59u, {kPtrPc, kPcVar, 9u});
    }

    // Function body
    if (s.software_mma) {
        emit(b, 54u, {id_u32x2, id_mma_fn, 2u, id_mma_ft});   // DontInline (mma_software.h DefineSoftwareMma)
        emit(b, 55u, {id_u32x4, id_mma_a});
        emit(b, 55u, {id_u32x2, id_mma_b});
        emit(b, 55u, {id_u32x2, id_mma_c});
        emit(b, 248u, {id_mma_lbl});
        emit(b, 254u, {id_mma_c});
        emit(b, 56u, {});
    }
    emit(b, 54u, {kVoid, kEntry, 0u, kFnVoid});
    emit(b, 248u, {kLbl});
    uint32_t acc = kCF1;
    if (s.with_fconvert_nc) {
        emit(b, 115u, {id_f16, id_fconv_to16, acc});
        emit(b, 115u, {kF32, id_fconv_to32, id_fconv_to16});
        acc = id_fconv_to32;
    }
    for (uint32_t id : add_ids) {
        emit(b, 129u, {kF32, id, acc, kCF1});   // OpFAdd
        acc = id;
    }
    for (size_t k = 0; k < s.extra_nops; k++) emit(b, 0u, {});
    emit(b, 253u, {});
    emit(b, 56u, {});

    Words m{0x07230203u, 0x00010600u, 0u, next_id, 0u};
    m.insert(m.end(), b.begin(), b.end());
    return m;
}

bool has_signed_zero_preserve(const Words& spv) {
    size_t i = 5u;
    while (i < spv.size()) {
        const uint32_t wc = spv[i] >> 16;
        const uint16_t op = (uint16_t)(spv[i] & 0xFFFFu);
        if (op == 54u) break;
        if (op == 16u && wc >= 4u && spv[i + 2u] == 4461u) return true;
        i += wc;
    }
    return false;
}

}   // namespace

TEST_CASE("Plain compute relaxation strips NoContraction and keeps SignedZeroInfNanPreserve") {
    FmaSpec s{};
    s.exec_model = 5u;
    s.no_contractions = 60u;
    s.pc_u64_count = 1u;   // guest_pages u64 is normal on plain compute!
    const Words spv = make_fma_module(s);
    validate_spirv(spv);

    Words out;
    spirv_fma_relax::Report rep{};
    CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::Off, out));
    CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::Heavy, out));
    REQUIRE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::Hot, out, &rep));
    CHECK(rep.stripped_nc == 60u);
    CHECK(rep.is_compute);
    CHECK_FALSE(rep.is_fragment);
    CHECK(has_signed_zero_preserve(out));
    validate_spirv(out);
}

TEST_CASE("Mesh fallback compute, coopmat compute, and oversized compute are strictly excluded") {
    SUBCASE("2+ u64 PushConstant members identify mesh-fallback compute and block relaxation even in Mode::All") {
        FmaSpec s{};
        s.exec_model = 5u;
        s.no_contractions = 600u;
        s.pc_u64_count = 2u;   // payload + records
        const Words spv = make_fma_module(s);
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::All, out));
    }

    SUBCASE("f32 PushConstant downfactor member identifies mesh-fallback compute and blocks relaxation") {
        FmaSpec s{};
        s.exec_model = 5u;
        s.no_contractions = 600u;
        s.pc_has_f32 = true;
        const Words spv = make_fma_module(s);
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::All, out));
    }

    SUBCASE("CooperativeMatrix compute is excluded even in Mode::All") {
        FmaSpec s{};
        s.exec_model = 5u;
        s.no_contractions = 600u;
        s.coopmat = true;
        const Words spv = make_fma_module(s);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::All, out));
    }

    SUBCASE("Software-MMA and VALVE mixed-dot2 compute shaders are excluded even in Mode::All") {
        FmaSpec sm{};
        sm.exec_model = 5u;
        sm.no_contractions = 600u;
        sm.software_mma = true;
        const Words mspv = make_fma_module(sm);
        validate_spirv(mspv);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(mspv.data(), mspv.size(), spirv_fma_relax::Mode::All, out));

        FmaSpec sd{};
        sd.exec_model = 5u;
        sd.no_contractions = 600u;
        sd.dot2_valve = true;
        const Words dspv = make_fma_module(sd);
        CHECK_FALSE(spirv_fma_relax::relax(dspv.data(), dspv.size(), spirv_fma_relax::Mode::All, out));
    }

    SUBCASE("OpFConvert NoContraction is preserved even while OpFAdd NoContraction is stripped") {
        FmaSpec s{};
        s.exec_model = 5u;
        s.no_contractions = 60u;
        s.with_fconvert_nc = true;
        const Words spv = make_fma_module(s);
        validate_spirv(spv);
        Words out;
        spirv_fma_relax::Report rep{};
        REQUIRE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::All, out, &rep));
        CHECK(rep.stripped_nc == 60u);
        uint32_t remaining_nc = 0;
        for (size_t i = 5u; i < out.size();) {
            const uint32_t wc = out[i] >> 16;
            const uint16_t op = (uint16_t)(out[i] & 0xFFFFu);
            if (op == 54u) break;
            if (op == 71u && wc == 3u && out[i + 2u] == 42u) remaining_nc++;
            i += wc;
        }
        CHECK(remaining_nc == 2u);
        validate_spirv(out);
    }

    SUBCASE("Oversized compute (> kMaxComputeWords) is skipped") {
        FmaSpec s{};
        s.exec_model = 5u;
        s.no_contractions = 600u;
        s.extra_nops = spirv_fma_relax::kMaxComputeWords;
        const Words spv = make_fma_module(s);
        REQUIRE(spv.size() > spirv_fma_relax::kMaxComputeWords);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::All, out));
    }
}

TEST_CASE("Fullscreen fragment is relaxed in Hot while world PBR, DepthReplacing, and Vertex are excluded") {
    SUBCASE("fullscreen fragment (<= 2 Location inputs, >= 150 NoContraction) relaxes in Hot") {
        FmaSpec s{};
        s.exec_model = 4u;
        s.loc_inputs = 2u;
        s.no_contractions = 180u;
        const Words spv = make_fma_module(s);
        validate_spirv(spv);
        Words out;
        spirv_fma_relax::Report rep{};
        REQUIRE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::Hot, out, &rep));
        CHECK(rep.stripped_nc == 180u);
        CHECK(rep.is_fragment);
        CHECK(has_signed_zero_preserve(out));
        validate_spirv(out);
    }

    SUBCASE("world PBR fragment (>= 3 Location inputs) is excluded in Hot") {
        FmaSpec s{};
        s.exec_model = 4u;
        s.loc_inputs = 3u;
        s.no_contractions = 300u;
        const Words spv = make_fma_module(s);
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::Hot, out));
        CHECK(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::All, out));
    }

    SUBCASE("DepthReplacing fragment is excluded even in Mode::All") {
        FmaSpec s{};
        s.exec_model = 4u;
        s.loc_inputs = 1u;
        s.no_contractions = 300u;
        s.depth_replacing = true;
        const Words spv = make_fma_module(s);
        validate_spirv(spv);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(spv.data(), spv.size(), spirv_fma_relax::Mode::All, out));
    }

    SUBCASE("Vertex stage and duplicate entry points are excluded even in Mode::All") {
        FmaSpec sv{};
        sv.exec_model = 0u;   // Vertex
        sv.no_contractions = 300u;
        const Words vspv = make_fma_module(sv);
        Words out;
        CHECK_FALSE(spirv_fma_relax::relax(vspv.data(), vspv.size(), spirv_fma_relax::Mode::All, out));

        FmaSpec sd{};
        sd.exec_model = 5u;
        sd.no_contractions = 300u;
        sd.duplicate_entry = true;
        const Words dspv = make_fma_module(sd);
        CHECK_FALSE(spirv_fma_relax::relax(dspv.data(), dspv.size(), spirv_fma_relax::Mode::All, out));
    }
}
