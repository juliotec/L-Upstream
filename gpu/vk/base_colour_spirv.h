// A lit fragment program's base colour tinted where bands of its colours are: the recolour of parts of a material (a
// tunic's cloth and, apart, its trim) where the game's lighting meets them, so their shading, shadows, fog and time of day
// stay the game's own. Nothing of Vulkan here, so a test can run it alone on a module. The selection is ootrr's (its
// randomizer/game/src/tex/shift.rs Tint, which repaints the files once): here it runs on each pixel, live.
//
// Where. rt_roles_spirv.h finds a lit program's base colour A_r, A_g, A_b: the loop-invariant factor that meets each light
// in the lighting loop (its Roles::albedo_id, the module's own ids). Right after the last of the three is made this puts,
// for each layer i in turn (BaseColour, base_colour_push.h; up to four),
//     A <- A + w_i * (T_i * luma(A0) / B_i - A)
// and has every later use of A_c read the last A_c instead: A0 the game's own colour, T_i the layer's colour (linear), B_i
// its part's own mean luma, so a pixel keeps its brightness against the part's; w_i the pixel's weight in the layer, its hue
// band times its chroma ramp times its lightness window, read on sqrt(A0) (near sRGB, where ootrr's bands are measured),
// times 0 while the layer is off (T_i's red below 0). The bands are constants of the patched module (a new band is a new
// module); the draw gives the four colours, twelve numbers, in push constants (base_colour_push.h).
//
// What it refuses, leaving the module as it was (*why says): ids it cannot find, channels without a safe insertion point, a use of one
// before the last is made, a use in an instruction whose ids it cannot tell from its literals, no 32-bit float type, no layer.
#pragma once

#include <algorithm>
#include <cstdint>
#include <cstring>
#include <utility>
#include <vector>

#include "base_colour_push.h"
#include "rt_roles_lift.h"
#include "rt_refl_spirv.h"   // (detail::ids_of: which words of an instruction are ids)

namespace base_colour_spirv {

namespace detail {
namespace rd = rt_refl_spirv::detail;
constexpr uint32_t kOpBitcast = 124;
/// Instructions that name an id without reading its value: left as they are
inline bool names_only(uint32_t op) {
    return op == rd::OpName || op == rd::OpMemberName || op == rd::OpString || op == rd::OpLine || op == rd::OpDecorate ||
           op == rd::OpMemberDecorate || op == rd::OpNoLine || op == rd::OpModuleProcessed || op == rd::OpSource ||
           op == rd::OpSourceContinued || op == rd::OpSourceExtension;
}
}   // namespace detail

/// in: a fragment module; ids: its base colour's red, green and blue (rt_roles_spirv Roles::albedo_id); layers: the bands
/// (their colours are the draw's, in push constants).
/// out: the module with the layers applied (true); else out is left alone
inline bool patch(const std::vector<uint32_t>& in, const uint32_t ids[3], const BaseColour& layers, std::vector<uint32_t>& out,
                  const char** why = nullptr) {
    namespace rd = detail::rd;
    const auto refuse = [&](const char* w) {
        if (why) *why = w;
        return false;
    };
    if (in.size() < 5 || in[0] != rd::kMagic) return refuse("not a SPIR-V module");
    if (!ids[0] || !ids[1] || !ids[2] || ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2])
        return refuse("no base colour");
    if (!layers.layers || layers.layers > BaseColour::kLayers) return refuse("no base colour layer");
    // (one walk: the float type, where the constants go, each id's block and place, the end of its block's phis)
    uint32_t float_type = 0, label = 0;
    size_t first_function = 0, first_type = 0, entry = 0;
    size_t def_at[3] = {0, 0, 0};
    uint32_t def_block[3] = {0, 0, 0}, def_type[3] = {0, 0, 0};
    std::vector<uint32_t> int32_types;   // (a channel the translator keeps as a 32-bit integer word is bit-cast in and out)
    std::vector<size_t> starts;
    uint32_t glsl = 0;
    size_t memory_model = 0;
    // (a fragment stage that has push constants already, as a game's guest-page addresses are: the tint joins that block)
    struct Pointer { uint32_t id, pointee; };
    std::vector<Pointer> push_pointers;
    uint32_t push_pointer = 0, push_variable = 0;
    std::vector<size_t> structs;
    std::vector<std::pair<uint32_t, uint32_t>> offsets_of_struct;   // (struct id, a member's byte offset)
    for (size_t p = 5; p < in.size();) {
        const uint32_t n = in[p] >> 16, op = in[p] & 0xffff;
        if (!n || p + n > in.size()) return refuse("a broken module");
        starts.push_back(p);
        if (!first_type && op >= rd::OpTypeVoid && op <= rd::OpTypeFunction) first_type = p;
        if (op == rd::OpEntryPoint) {
            if (entry || n < 4 || in[p + 1] != 4 || n == 65535) return refuse("expected one fragment entry point");
            entry = p;
        }
        if (op == rd::OpMemoryModel) memory_model = p;
        if (op == rd::OpExtInstImport && n == 6 && in[p + 2] == 0x4c534c47 && in[p + 3] == 0x6474732e && in[p + 4] == 0x3035342e) glsl = in[p + 1];
        if (op == rd::OpTypePointer && n == 4 && in[p + 2] == 9) push_pointers.push_back({in[p + 1], in[p + 3]});
        if (op == rd::OpTypeStruct) structs.push_back(p);
        if (op == rd::OpMemberDecorate && n == 5 && in[p + 3] == 35) offsets_of_struct.push_back({in[p + 1], in[p + 4]});
        if (op == rd::OpVariable && n >= 4 && in[p + 3] == 9) {
            if (push_variable) return refuse("fragment has several push constant blocks");
            push_pointer = in[p + 1];
            push_variable = in[p + 2];
        }
        if (op == rd::OpTypeFloat && n == 3 && in[p + 2] == 32) float_type = in[p + 1];
        if (op == rd::OpTypeInt && n == 4 && in[p + 2] == 32) int32_types.push_back(in[p + 1]);
        if (op == rd::OpFunction && !first_function) first_function = p;
        if (op == rd::OpLabel) label = in[p + 1];
        const rd::Shape s = rd::shape_of(op);
        if (s.result == 2 && n >= 3)
            for (int c = 0; c < 3; c++)
                if (in[p + 2] == ids[c]) def_at[c] = p, def_block[c] = label, def_type[c] = in[p + 1];
        p += n;
    }
    if (!float_type || !first_function) return refuse("no 32-bit float type");
    if (!def_at[0] || !def_at[1] || !def_at[2]) return refuse("the base colour's ids are not made in the module");
    for (const uint32_t ty : def_type)
        if (ty != float_type && std::find(int32_types.begin(), int32_types.end(), ty) == int32_types.end())
            return refuse("a channel of the base colour is not a 32-bit scalar");
    const bool split = def_block[0] != def_block[1] || def_block[1] != def_block[2];
    size_t last = std::max(def_at[0], std::max(def_at[1], def_at[2]));
    size_t insert = last + (in[last] >> 16);
    while (insert < in.size() && (in[insert] & 0xffff) == rd::OpPhi) insert += in[insert] >> 16;   // (after the block's phis)

    // (a pure copy of a channel made before the last channel is, the translator's bit-cast after each one: moved to after the
    // new values, which it then reads. Its own value must not be read before that place)
    std::vector<size_t> moved;
    for (const size_t p : starts) {
        if (p <= def_at[0] && p <= def_at[1] && p <= def_at[2]) continue;
        if (p >= insert) break;
        const uint32_t op = in[p] & 0xffff;
        if ((op == detail::kOpBitcast || op == rd::OpCopyObject) && (in[p] >> 16) == 4)
            for (int c = 0; c < 3; c++)
                if (in[p + 3] == ids[c]) moved.push_back(p);
    }
    const auto is_moved = [&moved](size_t p) { return std::find(moved.begin(), moved.end(), p) != moved.end(); };
    std::vector<size_t> copy_uses;
    for (const size_t mp : moved)
        for (const size_t p : starts) {
            if (p <= mp) continue;
            if (!split && p >= insert) break;
            if (detail::names_only(in[p] & 0xffff)) continue;
            bool reads = false;
            const rd::Shape s = rd::shape_of(in[p] & 0xffff);
            const uint32_t own = s.result == 2 ? 2u : s.result == 1 ? 1u : 0u;
            if (s.known()) rd::ids_of(in.data() + p, [&](uint32_t i) {
                if (i <= own || in[p + i] != in[mp + 2]) return;
                if (p < insert) reads = true;
                else copy_uses.push_back(p + i);
            });
            else
                for (uint32_t i = 1; i < (in[p] >> 16); i++) reads = reads || in[p + i] == in[mp + 2];
            if (reads) return refuse("cannot safely move a copy of the base colour");
        }

    // (every use: a known instruction's id operand, never its result or type; one before `insert` is one the new values
    // cannot reach)
    std::vector<size_t> uses;   // (word indexes to rewrite)
    for (const size_t p : starts) {
        const uint32_t op = in[p] & 0xffff, n = in[p] >> 16;
        if (p == def_at[0] || p == def_at[1] || p == def_at[2] || detail::names_only(op)) continue;
        const rd::Shape s = rd::shape_of(op);
        bool unknown_hit = false;
        if (!s.known()) {
            for (uint32_t i = 1; i < n; i++)
                for (int c = 0; c < 3; c++) unknown_hit = unknown_hit || in[p + i] == ids[c];
            if (unknown_hit) return refuse("the base colour is read by an instruction this cannot read");
            continue;
        }
        const uint32_t own = s.result == 2 ? 2u : s.result == 1 ? 1u : 0u;
        bool bad = false;
        rd::ids_of(in.data() + p, [&](uint32_t i) {
            if (i <= own && s.result) return;   // (its type and result)
            for (int c = 0; c < 3; c++)
                if (in[p + i] == ids[c]) {
                    if (p < insert && !is_moved(p)) bad = true;
                    uses.push_back(p + i);
                }
        });
        if (bad) return refuse("the base colour is read before all three channels are made");
    }

    if (!entry || !first_type || !first_function) return refuse("missing fragment entry point, type or function");
    // Wet hair joins the channels at successive selection merges. Instruction order alone does not prove that the
    // last definition sees the other two, or that its tint reaches every use. A phi reads on its incoming edge.
    if (split) {
        namespace roles = rt_roles_spirv::detail;
        roles::Mod mod;
        roles::Cfg cfg(mod);
        if (roles::read_module(in.data(), in.size(), mod) != rt_roles_spirv::Reason::kFound || !cfg.read())
            return refuse("cannot trace the base colour's blocks");
        const auto block = [&](size_t p) { return cfg.block_of[std::lower_bound(starts.begin(), starts.end(), p) - starts.begin()]; };
        const uint32_t here = block(last);
        if (here >= cfg.b.size()) return refuse("base colour outside the entry function");
        for (const size_t p : def_at) {
            const uint32_t from = block(p);
            if (from >= cfg.b.size() || !cfg.dominates(from, here)) return refuse("a channel does not reach the tint");
        }
        // The copies themselves move beside the tint. Check their consumers at the original use sites.
        for (const size_t word : uses) {
            if (word < insert) continue;   // already checked above: only a moved copy
            copy_uses.push_back(word);
        }
        for (const size_t word : copy_uses) {
            const size_t p = *std::prev(std::upper_bound(starts.begin(), starts.end(), word));
            uint32_t to = block(p);
            if ((in[p] & 0xffff) == rd::OpPhi) {
                if (word + 1 >= p + (in[p] >> 16)) return refuse("incomplete phi");
                to = cfg.block_of_label(in[word + 1]);
            }
            if (to >= cfg.b.size() || !cfg.dominates(here, to)) return refuse("the tint does not reach a channel use");
        }
    }

    // Load the block once. Scalar members need no extra vector types or index constants.
    uint32_t bound = in[3];
    constexpr uint32_t push = 9, block_decoration = 2, offset_decoration = 35;
    uint32_t block = 0, variable = 0, first_member = 0;
    size_t struct_at = 0;
    std::vector<uint32_t> decorations, declarations;
    if (push_variable) {
        // (the tint's twelve floats become the last members of the block's struct, at their own offsets)
        for (const Pointer& pt : push_pointers)
            if (pt.id == push_pointer) block = pt.pointee;
        for (const size_t sp : structs)
            if (in[sp + 1] == block) struct_at = sp;
        if (!struct_at) return refuse("the push constant block is not a struct");
        first_member = (in[struct_at] >> 16) - 2;
        for (const auto& [id, offset] : offsets_of_struct)
            if (id == block && ((offset + 4 > base_colour_push::first && offset < base_colour_push::first + 16) ||
                                offset + 4 > base_colour_push::rest))
                return refuse("the push constant block uses the tint's bytes");
        variable = push_variable;
        for (uint32_t i = 0; i < 12; i++)
            decorations.insert(decorations.end(), {5u << 16 | rd::OpMemberDecorate, block, first_member + i, offset_decoration, base_colour_push::offset(i)});
    } else {
        block = bound++;
        const uint32_t pointer = bound++;
        variable = bound++;
        decorations = {3u << 16 | rd::OpDecorate, block, block_decoration};
        declarations = {14u << 16 | rd::OpTypeStruct, block};
        for (uint32_t i = 0; i < 12; i++) {
            decorations.insert(decorations.end(), {5u << 16 | rd::OpMemberDecorate, block, i, offset_decoration, base_colour_push::offset(i)});
            declarations.push_back(float_type);
        }
        declarations.insert(declarations.end(), {4u << 16 | rd::OpTypePointer, pointer, push, block,
                                                  4u << 16 | rd::OpVariable, pointer, variable, push});
    }
    const uint32_t loaded = bound++;
    uint32_t k[12];
    for (uint32_t& c : k) c = bound++;
    uint32_t channel[3];
    std::vector<uint32_t> body;
    const auto op = [&body](uint32_t code, std::initializer_list<uint32_t> w) {
        body.push_back((uint32_t)(w.size() + 1) << 16 | code);
        body.insert(body.end(), w);
    };
    op(rd::OpLoad, {block, loaded, variable});
    for (uint32_t i = 0; i < 12; i++) op(rd::OpCompositeExtract, {float_type, k[i], loaded, first_member + i});
    uint32_t src[3];
    for (int c = 0; c < 3; c++) {
        src[c] = ids[c];
        if (def_type[c] != float_type) {
            src[c] = bound++;
            op(detail::kOpBitcast, {float_type, src[c], ids[c]});
        }
    }
    uint32_t value[3];   // (the new channels as floats)
    std::vector<uint32_t> ext_import;
    {
        if (!glsl) {
            if (!memory_model) return refuse("no memory model to put an import before");
            glsl = bound++;
            ext_import = {6u << 16 | rd::OpExtInstImport, glsl, 0x4c534c47, 0x6474732e, 0x3035342e, 0};
        }
        const auto fc = [&](float v) {
            const uint32_t id = bound++;
            uint32_t bits;
            std::memcpy(&bits, &v, 4);
            declarations.insert(declarations.end(), {4u << 16 | rd::OpConstant, float_type, id, bits});
            return id;
        };
        const auto f2 = [&](uint32_t code, uint32_t a, uint32_t b) {
            const uint32_t id = bound++;
            op(code, {float_type, id, a, b});
            return id;
        };
        constexpr uint32_t Sqrt = 31, FMin = 37, FMax = 40;
        const auto ext = [&](uint32_t inst, std::initializer_list<uint32_t> a) {
            const uint32_t id = bound++;
            std::vector<uint32_t> w{float_type, id, glsl, inst};
            w.insert(w.end(), a);
            body.push_back((uint32_t)(w.size() + 1) << 16 | rd::OpExtInst);
            body.insert(body.end(), w.begin(), w.end());
            return id;
        };
        constexpr uint32_t FAdd = rd::OpFAdd, FMul = rd::OpFMul, FSub = 131, FDiv = 136;
        const uint32_t zero = fc(0.0f), one = fc(1.0f), half = fc(0.5f), eps = fc(1e-6f), edge = fc(1.0f / 0.06f);
        const uint32_t lr = fc(0.2126f), lg = fc(0.7152f), lb = fc(0.0722f), root = fc(0.8660254f), on = fc(1e6f);
        const auto clamp01 = [&](uint32_t x) { return ext(FMin, {ext(FMax, {x, zero}), one}); };
        const auto luma = [&](uint32_t r, uint32_t g, uint32_t b) {
            return f2(FAdd, f2(FAdd, f2(FMul, r, lr), f2(FMul, g, lg)), f2(FMul, b, lb));
        };
        // (of the game's own colour, once: its place on ootrr's hue hexagon, its chroma and lightness in sqrt space)
        uint32_t sq[3];
        for (int c = 0; c < 3; c++) sq[c] = ext(Sqrt, {ext(FMax, {src[c], zero})});
        const uint32_t a = f2(FSub, sq[0], f2(FMul, half, f2(FAdd, sq[1], sq[2])));
        const uint32_t b = f2(FMul, root, f2(FSub, sq[1], sq[2]));
        const uint32_t chroma = ext(Sqrt, {f2(FAdd, f2(FMul, a, a), f2(FMul, b, b))});
        const uint32_t inv_chroma = f2(FDiv, one, ext(FMax, {chroma, eps}));
        const uint32_t na = f2(FMul, a, inv_chroma), nb = f2(FMul, b, inv_chroma);
        const uint32_t l = luma(sq[0], sq[1], sq[2]);
        const uint32_t lum = luma(src[0], src[1], src[2]);
        uint32_t cur[3] = {src[0], src[1], src[2]};
        for (uint32_t i = 0; i < layers.layers; i++) {
            const float* sh = layers.shape[i];   // (B, hue cos, sin, cos full, cos zero, chroma floor, full, light low, high)
            const float B = std::max(sh[0], 1e-6f), ramp_span = std::max(sh[6] - sh[5], 1e-6f), hue_span = std::max(sh[3] - sh[4], 1e-6f);
            const uint32_t* t = k + 3 * i;
            const uint32_t enable = clamp01(f2(FAdd, f2(FMul, t[0], on), one));   // (red below 0: off)
            const uint32_t ramp = clamp01(f2(FMul, f2(FSub, chroma, fc(sh[5])), fc(1.0f / ramp_span)));
            const uint32_t cosd = f2(FAdd, f2(FMul, na, fc(sh[1])), f2(FMul, nb, fc(sh[2])));
            const uint32_t by_hue = clamp01(f2(FMul, f2(FSub, cosd, fc(sh[4])), fc(1.0f / hue_span)));
            const uint32_t up = clamp01(f2(FAdd, f2(FMul, f2(FSub, l, fc(sh[7])), edge), half));
            const uint32_t down = clamp01(f2(FAdd, f2(FMul, f2(FSub, fc(sh[8]), l), edge), half));
            const uint32_t weight = f2(FMul, f2(FMul, f2(FMul, by_hue, ramp), f2(FMul, up, down)), enable);
            const uint32_t scale = f2(FMul, lum, fc(1.0f / B));
            for (int c = 0; c < 3; c++) {
                const uint32_t flat = f2(FMul, ext(FMax, {t[c], zero}), scale);
                cur[c] = f2(FAdd, cur[c], f2(FMul, weight, f2(FSub, flat, cur[c])));
            }
        }
        for (int c = 0; c < 3; c++) value[c] = cur[c];
    }
    for (int c = 0; c < 3; c++) {
        channel[c] = value[c];
        if (def_type[c] != float_type) {
            channel[c] = bound++;
            op(detail::kOpBitcast, {def_type[c], channel[c], value[c]});
        }
    }
    std::vector<uint32_t> w(in);
    for (const size_t u : uses)
        for (int c = 0; c < 3; c++)
            if (w[u] == ids[c]) {
                w[u] = channel[c];
                break;
            }
    if (insert >= w.size()) return refuse("the base colour is made at the module's end");
    for (const size_t p : moved) body.insert(body.end(), w.begin() + (std::ptrdiff_t)p, w.begin() + (std::ptrdiff_t)(p + 4));
    // (the module again: the declarations before the first function, the body (and the moved copies) after the last channel is
    // made, the moved copies left out of their old places)
    std::vector<uint32_t> o(w.begin(), w.begin() + 5);
    o[3] = bound;
    o.reserve(w.size() + declarations.size() + decorations.size() + 1 + body.size());
    for (const size_t p : starts) {
        if (p == entry && !push_variable && in[1] >= 0x10400) {   // (SPIR-V 1.4 includes push constants in the interface)
            o.push_back(w[p] + (1u << 16));
            o.insert(o.end(), w.begin() + p + 1, w.begin() + p + (w[p] >> 16));
            o.push_back(variable);
            continue;
        }
        if (p == memory_model && !ext_import.empty()) o.insert(o.end(), ext_import.begin(), ext_import.end());
        if (p == first_type) o.insert(o.end(), decorations.begin(), decorations.end());
        if (p == first_function) o.insert(o.end(), declarations.begin(), declarations.end());
        if (p == insert) o.insert(o.end(), body.begin(), body.end());
        if (p == struct_at) {   // (the block's struct with twelve floats more)
            o.push_back(w[p] + (12u << 16));
            o.insert(o.end(), w.begin() + (std::ptrdiff_t)p + 1, w.begin() + (std::ptrdiff_t)(p + (w[p] >> 16)));
            o.insert(o.end(), 12, float_type);
        } else if (!is_moved(p)) {
            o.insert(o.end(), w.begin() + (std::ptrdiff_t)p, w.begin() + (std::ptrdiff_t)(p + (w[p] >> 16)));
        }
    }
    out.swap(o);
    return true;
}

}   // namespace base_colour_spirv
