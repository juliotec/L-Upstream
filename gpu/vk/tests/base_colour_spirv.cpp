// base_colour_spirv.h alone, on modules made here (nothing of the game's): a fragment function that makes a base colour's three
// channels, with the translator's bit-cast of the first between them, and reads them after. The patch must tint them by the
// band (checked by running the straight-line module: constants, arithmetic, GLSL's sqrt, min and max, bit-casts), move the
// bit-cast after the new values, and refuse what it cannot place.
//   By hand, on modules out of a local program cache (game data: they stay local): bin/gpu/vk/tests/base_colour_spirv
//   <fragment.spv> <r id> <g id> <b id>, written beside it as <name>.colour.spv for spirv-val.
#include "std_all.h"
#include <initializer_list>
#include <map>

#include "base_colour_spirv.h"
#include "rt_roles_spirv.h"

namespace {

enum Op : uint32_t {
    OpName = 5, OpMemoryModel = 14, OpEntryPoint = 15, OpCapability = 17, OpTypeVoid = 19, OpTypeInt = 21, OpTypeFloat = 22,
    OpTypeFunction = 33, OpConstant = 43, OpFunction = 54, OpFunctionEnd = 56, OpBitcast = 124, OpIAdd = 128, OpFAdd = 129,
    OpTypeStruct = 30, OpTypePointer = 32, OpVariable = 59, OpDecorate = 71, OpMemberDecorate = 72,
    OpFMul = 133, OpPhi = 245, OpSelectionMerge = 247, OpLabel = 248, OpBranch = 249, OpBranchConditional = 250, OpReturn = 253,
};
constexpr uint32_t kVoid = 1, kFn = 2, kF = 3, kU = 4, kOne = 5, kTwo = 6, kMain = 7, kLabel = 8, kR = 9, kCopy = 10, kG = 11, kB = 12,
                   kUseRG = 13, kUseBB = 14, kUseCopy = 15, kLabel2 = 16, kBound = 17, kBlock = 17, kPointer = 18, kPush = 19;

struct Module {
    std::vector<uint32_t> w{0x07230203, 0x10000, 0, kBound, 0};
    void op(uint32_t code, std::initializer_list<uint32_t> a) {
        w.push_back((uint32_t)(a.size() + 1) << 16 | code);
        w.insert(w.end(), a);
    }
};
uint32_t bits(float f) {
    uint32_t b;
    std::memcpy(&b, &f, 4);
    return b;
}

Module preamble(uint32_t second_offset = 0) {
    Module m;
    if (second_offset) m.w[3] = kPush + 1;
    m.op(OpCapability, {1});
    m.op(OpMemoryModel, {0, 1});
    m.op(OpEntryPoint, {4, kMain, 0x6e69616d, 0});   // ("main")
    m.op(OpName, {kR, 0x72});                          // ("r": names the id, never reads it)
    if (second_offset) {   // (a push block the module has already: a float at 0 and one at second_offset)
        m.op(OpDecorate, {kBlock, 2});
        m.op(OpMemberDecorate, {kBlock, 0, 35, 0});
        m.op(OpMemberDecorate, {kBlock, 1, 35, second_offset});
    }
    m.op(OpTypeVoid, {kVoid});
    m.op(OpTypeFunction, {kFn, kVoid});
    m.op(OpTypeFloat, {kF, 32});
    m.op(OpTypeInt, {kU, 32, 0});
    if (second_offset) {
        m.op(OpTypeStruct, {kBlock, kF, kF});
        m.op(OpTypePointer, {kPointer, 9, kBlock});
        m.op(OpVariable, {kPointer, kPush, 9});
    }
    m.op(OpConstant, {kF, kOne, bits(1.0f)});
    m.op(OpConstant, {kF, kTwo, bits(2.0f)});
    return m;
}

/// The module: r = 1 + 1, its bit-cast, g = 1 + 2, b = 2 + 2, then r * g, b * b and the copy + the copy. second_block: b in a
/// block of its own. early_use: r read by a multiply before b is made
std::vector<uint32_t> made(bool second_block = false, bool early_use = false, uint32_t second_offset = 0) {
    Module m = preamble(second_offset);
    m.op(OpFunction, {kVoid, kMain, 0, kFn});
    m.op(OpLabel, {kLabel});
    m.op(OpFAdd, {kF, kR, kOne, kOne});
    if (early_use) m.op(OpFMul, {kF, kCopy, kR, kR});
    else m.op(OpBitcast, {kU, kCopy, kR});
    m.op(OpFAdd, {kF, kG, kOne, kTwo});
    if (second_block) {
        m.op(OpBranch, {kLabel2});
        m.op(OpLabel, {kLabel2});
    }
    m.op(OpFAdd, {kF, kB, kTwo, kTwo});
    m.op(OpFMul, {kF, kUseRG, kR, kG});
    m.op(OpFMul, {kF, kUseBB, kB, kB});
    m.op(early_use ? OpFAdd : OpIAdd, {early_use ? kF : kU, kUseCopy, kCopy, kCopy});
    if (!second_block) {
        m.op(OpBranch, {kLabel2});
        m.op(OpLabel, {kLabel2});
    }
    m.op(OpReturn, {});
    m.op(OpFunctionEnd, {});
    return m.w;
}

/// Each value of the straight-line module, run: constants, float adds and multiplies, bit-casts and integer adds (as words).
/// false: an id read before it is made
bool run(const std::vector<uint32_t>& w, std::map<uint32_t, uint32_t>& v, const float* colours) {
    uint8_t data[128]{};
    base_colour_push::write(data, colours);
    uint32_t offsets[32]{}, loaded = 0, variable = 0;
    for (size_t p = 5; p < w.size(); p += w[p] >> 16) {
        const uint32_t op = w[p] & 0xffff;
        const auto f = [&](size_t i, float& out) {
            const auto it = v.find(w[p + i]);
            if (it == v.end()) return false;
            std::memcpy(&out, &it->second, 4);
            return true;
        };
        float a = 0, b = 0;
        switch (op) {
        case 72:
            if (w[p + 3] == 35 && w[p + 2] < 32) offsets[w[p + 2]] = w[p + 4];
            break;
        case 59: if (w[p + 3] == 9) variable = w[p + 2]; break;
        case 61:
            if (!variable || w[p + 3] != variable) return false;
            loaded = w[p + 2];
            break;
        case 81: {
            if (!loaded || w[p + 3] != loaded || w[p + 4] >= 32) return false;
            const auto offset = offsets[w[p + 4]];
            if (offset > 124) return false;
            std::memcpy(&v[w[p + 2]], data + offset, 4);
            break;
        }
        case OpConstant: v[w[p + 2]] = w[p + 3]; break;
        case OpFAdd:
        case OpFMul:
        case 131:   // (OpFSub)
        case 136:   // (OpFDiv)
            if (!f(3, a) || !f(4, b)) return false;
            v[w[p + 2]] = bits(op == OpFAdd ? a + b : op == OpFMul ? a * b : op == 131 ? a - b : a / b);
            break;
        case 12: {   // (OpExtInst: GLSL.std.450's Sqrt, FMin and FMax)
            const uint32_t inst = w[p + 4];
            if (!f(5, a) || (inst != 31 && !f(6, b))) return false;
            const float r = inst == 31 ? std::sqrt(a) : inst == 37 ? std::min(a, b) : inst == 40 ? std::max(a, b) : NAN;
            if (std::isnan(r)) return false;
            v[w[p + 2]] = bits(r);
            break;
        }
        case OpBitcast:
            if (!v.count(w[p + 3])) return false;
            v[w[p + 2]] = v[w[p + 3]];
            break;
        case OpIAdd:
            if (!v.count(w[p + 3]) || !v.count(w[p + 4])) return false;
            v[w[p + 2]] = v[w[p + 3]] + v[w[p + 4]];
            break;
        default: break;
        }
    }
    return true;
}
float value(const std::map<uint32_t, uint32_t>& v, uint32_t id) {
    float f = 0;
    if (const auto it = v.find(id); it != v.end()) std::memcpy(&f, &it->second, 4);
    return f;
}

/// A hook's twelve numbers (colour, then band). Every pixel, toward (1, 0.5, 0) at its own brightness (the part's luma 1):
/// r' = luma, g' = luma / 2, b' = 0
const float kAll[12] = {1, 0.5f, 0, 1, 1, 0, -1.5f, -2, -1, 0, -1, 2};
/// No pixel: a chroma floor none reaches
const float kNone[12] = {1, 0.5f, 0, 1, 1, 0, -1.5f, -2, 10, 11, -1, 2};
/// Every pixel, toward blue: r' = 0, g' = 0, b' = luma
const float kBlue[12] = {0, 0, 1, 1, 1, 0, -1.5f, -2, -1, 0, -1, 2};
const float kLuma = 0.2126f * 2 + 0.7152f * 3 + 0.0722f * 4;   // (of r 2, g 3, b 4)
bool near(float a, float b) { return std::fabs(a - b) < 1e-4f * std::max(1.0f, std::fabs(b)); }

BaseColour layers_of(std::initializer_list<const float*> hooks) {
    BaseColour l;
    for (const float* h : hooks) l.add(h);
    return l;
}

int failures = 0;
void check(bool ok, const char* what) {
    if (!ok) {
        printf("FAIL: %s\n", what);
        failures++;
    }
}

/// The test module patched with these layers and run with their colours (or `colours`): its values, empty when it was not
std::map<uint32_t, uint32_t> tinted(std::initializer_list<const float*> hooks, const float* colours = nullptr) {
    const uint32_t ids[3] = {kR, kG, kB};
    const BaseColour l = layers_of(hooks);
    std::vector<uint32_t> out;
    std::map<uint32_t, uint32_t> v;
    if (!base_colour_spirv::patch(made(), ids, l, out) || !run(out, v, colours ? colours : l.colour)) v.clear();
    return v;
}

void the_tint() {
    const uint32_t ids[3] = {kR, kG, kB};   // (r 2, g 3, b 4)
    std::vector<uint32_t> out;
    const char* why = "";
    const BaseColour all = layers_of({kAll});
    check(base_colour_spirv::patch(made(), ids, all, out, &why), "the module is patched");
    if (out.empty()) return;
    check(out[3] > kBound, "new ids are added to the bound");
    std::map<uint32_t, uint32_t> v;
    check(run(out, v, all.colour), "every id is made before it is read (the copy moved after the new values)");
    check(value(v, kR) == 2 && value(v, kG) == 3 && value(v, kB) == 4, "the channels are made as before");
    check(near(value(v, kUseRG), kLuma * kLuma / 2), "r * g reads the new r (luma) and the new g (luma / 2)");
    check(value(v, kUseBB) == 0, "b * b reads the new b (0)");
    check(near(value(v, kCopy), kLuma) && v[kUseCopy] == 2 * v[kCopy], "the bit-cast reads the new r");
    v = tinted({kNone});
    check(!v.empty() && value(v, kUseRG) == 6 && value(v, kUseBB) == 16, "a band no pixel is in");
    // (r 2, g 3, b 4 in sqrt space: its hue is about 207 degrees; a band there takes it, one across the wheel does not)
    const float a = std::sqrt(2.0f) - (std::sqrt(3.0f) + 2) / 2, b = 0.8660254f * (std::sqrt(3.0f) - 2), c = std::hypot(a, b);
    const float in_band[12] = {1, 0.5f, 0, 1, a / c, b / c, 0.9f, 0.8f, -1, 0, -1, 2};
    const float across[12] = {1, 0.5f, 0, 1, -a / c, -b / c, 0.9f, 0.8f, -1, 0, -1, 2};
    v = tinted({in_band});
    check(!v.empty() && value(v, kUseBB) == 0, "a band around the pixel's hue tints it");
    v = tinted({across});
    check(!v.empty() && value(v, kUseBB) == 16, "a band across the wheel leaves it");
    const float dark[12] = {1, 0.5f, 0, 1, 1, 0, -1.5f, -2, -1, 0, 3, 4};
    v = tinted({dark});
    check(!v.empty() && value(v, kUseBB) == 16, "a lightness window above the pixel leaves it");
    auto modern = made();
    modern[1] = 0x10400;
    check(base_colour_spirv::patch(modern, ids, all, out, &why), "SPIR-V 1.4");
    uint32_t interface_id = 0;
    for (size_t p = 5; p < out.size(); p += out[p] >> 16) {
        if ((out[p] & 0xffff) == OpEntryPoint && (out[p] >> 16) == 6) interface_id = out[p + 5];
        if ((out[p] & 0xffff) == 59) check(interface_id == out[p + 2], "push variable in the interface");
        if ((out[p] & 0xffff) == OpName) check(out[p + 1] == kR, "a name is left as it was");
    }
    check(interface_id != 0, "interface grew");
    check(!base_colour_spirv::patch(out, ids, all, modern, &why), "never add a second push block");
}

/// Several parts of one program: each layer its own band and colour, in turn; a layer off leaves its part
void layers() {
    const float off[12] = {-1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1};
    auto v = tinted({kAll}, off);
    check(!v.empty() && value(v, kUseRG) == 6 && value(v, kUseBB) == 16, "a layer off: the game's colour");
    v = tinted({kNone, kAll});
    check(!v.empty() && near(value(v, kUseRG), kLuma * kLuma / 2) && value(v, kUseBB) == 0, "the second layer's band takes the pixel");
    v = tinted({kAll, kBlue});
    check(!v.empty() && value(v, kUseRG) == 0 && near(value(v, kUseBB), kLuma * kLuma), "a later layer over an earlier one");
    const BaseColour two = layers_of({kAll, kBlue});
    float first_only[12];
    std::copy(two.colour, two.colour + 12, first_only);
    first_only[3] = -1;
    v = tinted({kAll, kBlue}, first_only);
    check(!v.empty() && near(value(v, kUseRG), kLuma * kLuma / 2) && value(v, kUseBB) == 0, "the second off: the first's colour");
    BaseColour full = layers_of({kAll, kAll, kAll, kAll});
    check(full.layers == 4 && !full.add(kAll), "four layers at most");
    check(layers_of({kAll}).shape_hash != layers_of({kNone}).shape_hash, "another band is another shape");
    check(layers_of({kAll}).shape_hash == layers_of({kBlue}).shape_hash, "another colour is the same shape");
    check(layers_of({kAll}).shape_hash != layers_of({kAll, kAll}).shape_hash, "another number of layers is another shape");
}

/// A module that has a push block already (its struct has two floats, at 0 and 48): the twelve colours become its next members
void existing_push_block() {
    const uint32_t ids[3] = {kR, kG, kB};
    const BaseColour all = layers_of({kAll});
    std::vector<uint32_t> out;
    const char* why = "";
    check(base_colour_spirv::patch(made(false, false, 48), ids, all, out, &why), "a module with a push block is patched");
    if (out.empty()) return;
    size_t structs = 0, variables = 0;
    for (size_t p = 5; p < out.size(); p += out[p] >> 16) {
        if ((out[p] & 0xffff) == OpTypeStruct) structs++, check((out[p] >> 16) == 2 + 14, "the struct has the twelve floats after its two");
        if ((out[p] & 0xffff) == OpVariable) variables++;
    }
    check(structs == 1 && variables == 1, "no second block or variable");
    std::map<uint32_t, uint32_t> v;
    check(run(out, v, all.colour), "existing block: every id is made before it is read");
    check(near(value(v, kUseRG), kLuma * kLuma / 2) && value(v, kUseBB) == 0, "existing block: the same colours");
    check(!base_colour_spirv::patch(made(false, false, 36), ids, all, out, &why), "a member on the tint's bytes: refused");
}

/// Channels the translator keeps as integer words (a phi of them, in the game's programs): r, g, b each a bit-cast to the
/// integer type of a float made before, and read back as floats after
void integer_channels() {
    constexpr uint32_t rf = 20, gf = 21, bf = 22, r = 23, g = 24, b = 25, back = 26, use = 27, bound = 28;
    Module mo;
    mo.w[3] = bound;
    mo.op(OpCapability, {1});
    mo.op(OpMemoryModel, {0, 1});
    mo.op(OpEntryPoint, {4, kMain, 0x6e69616d, 0});
    mo.op(OpTypeVoid, {kVoid});
    mo.op(OpTypeFunction, {kFn, kVoid});
    mo.op(OpTypeFloat, {kF, 32});
    mo.op(OpTypeInt, {kU, 32, 0});
    mo.op(OpConstant, {kF, kOne, bits(1.0f)});
    mo.op(OpConstant, {kF, kTwo, bits(2.0f)});
    mo.op(OpFunction, {kVoid, kMain, 0, kFn});
    mo.op(OpLabel, {kLabel});
    mo.op(OpFAdd, {kF, rf, kOne, kOne});
    mo.op(OpFAdd, {kF, gf, kOne, kTwo});
    mo.op(OpFAdd, {kF, bf, kTwo, kTwo});
    mo.op(OpBitcast, {kU, r, rf});
    mo.op(OpBitcast, {kU, g, gf});
    mo.op(OpBitcast, {kU, b, bf});
    mo.op(OpBitcast, {kF, back, g});
    mo.op(OpFMul, {kF, use, back, back});
    mo.op(OpReturn, {});
    mo.op(OpFunctionEnd, {});
    const uint32_t ids[3] = {r, g, b};
    const BaseColour all = layers_of({kAll});
    std::vector<uint32_t> out;
    const char* why = "";
    check(base_colour_spirv::patch(mo.w, ids, all, out, &why), "integer channels are patched");
    std::map<uint32_t, uint32_t> v;
    check(!out.empty() && run(out, v, all.colour), "integer channels: every id is made before it is read");
    check(near(value(v, use), kLuma * kLuma / 4), "integer channels: the use reads the new g as a float (luma / 2, squared)");
}

// A phi reads its incoming value on the predecessor edge. The red use on the direct edge from the entry
// bypasses blue, even though its instruction is later in the module.
void split_channels() {
    constexpr uint32_t boolean = 17, condition = 18, merge = 19;
    const uint32_t ids[3] = {kR, kG, kB};
    for (bool copy : {false, true}) for (bool bypass : {false, true}) {
        Module m = preamble();
        m.w[3] = merge + 1;
        m.op(20, {boolean});              // OpTypeBool
        m.op(41, {boolean, condition});   // OpConstantTrue
        m.op(OpFunction, {kVoid, kMain, 0, kFn});
        m.op(OpLabel, {kLabel});
        m.op(OpFAdd, {kF, kR, kOne, kOne});
        m.op(OpFAdd, {kF, kG, kOne, kTwo});
        if (copy) m.op(83, {kF, kCopy, kR});   // OpCopyObject
        m.op(OpSelectionMerge, {merge, 0});
        m.op(OpBranchConditional, {condition, kLabel2, merge});
        m.op(OpLabel, {kLabel2});
        m.op(OpPhi, {kF, kB, kTwo, kLabel});
        m.op(OpBranch, {merge});
        m.op(OpLabel, {merge});
        const uint32_t red = copy ? kCopy : kR;
        m.op(OpPhi, {kF, kUseRG, bypass ? red : kOne, kLabel, red, kLabel2});
        m.op(OpPhi, {kF, kUseBB, kOne, kLabel, kB, kLabel2});
        m.op(OpReturn, {});
        m.op(OpFunctionEnd, {});
        std::vector<uint32_t> out;
        const char* why = "";
        const bool ok = base_colour_spirv::patch(m.w, ids, layers_of({kAll}), out, &why);
        if (bypass) check(!ok && out.empty(), "refuse a phi edge that bypasses the tint");
        else check(ok && !out.empty(), "split channels meet after the final phi");
    }
}

void refusals() {
    const uint32_t ids[3] = {kR, kG, kB};
    const BaseColour all = layers_of({kAll});
    std::vector<uint32_t> out;
    const char* why = "";
    check(base_colour_spirv::patch(made(true), ids, all, out, &why), "a copy can move if the tint reaches its uses");
    out.clear();
    check(!base_colour_spirv::patch(made(false, true), ids, all, out, &why) && out.empty(), "a channel read before all three are made: refused");
    const uint32_t missing[3] = {kR, kG, 99};
    check(!base_colour_spirv::patch(made(), missing, all, out, &why) && out.empty(), "an id the module does not make: refused");
    check(!base_colour_spirv::patch({1, 2, 3}, ids, all, out, &why), "not a module: refused");
    check(!base_colour_spirv::patch(made(), ids, BaseColour{}, out, &why) && out.empty(), "no layer: refused");
}

void metal_colour() {
    namespace roles = rt_roles_spirv;
    // The three diffuse products and their lifted recipe. A zero diffuse fraction must not
    // prevent the reflection from reading the tint on the three original material channels.
    Module m = preamble();
    m.op(OpFunction, {kVoid, kMain, 0, kFn});
    m.op(OpLabel, {kLabel});
    m.op(OpFAdd, {kF, kR, kOne, kOne});
    m.op(OpFAdd, {kF, kG, kOne, kTwo});
    m.op(OpFAdd, {kF, kB, kTwo, kTwo});
    m.op(131, {kF, kCopy, kOne, kOne});   // OpFSub: fully metallic
    m.op(OpFMul, {kF, kUseRG, kR, kCopy});
    m.op(OpFMul, {kF, kUseBB, kG, kCopy});
    m.op(OpFMul, {kF, kUseCopy, kB, kCopy});
    m.op(OpFMul, {kF, kLabel2, kB, kOne});   // the reflection reads blue before the diffuse mask
    m.op(OpReturn, {});
    m.op(OpFunctionEnd, {});
    roles::detail::Mod fm;
    check(roles::detail::read_module(m.w.data(), m.w.size(), fm) == roles::Reason::kFound, "read the material products");
    roles::Roles r;
    r.nodes = {{roles::Kind::kSample}, {roles::Kind::kOp, roles::Op::kNeg}, {roles::Kind::kLit},
               {roles::Kind::kOp, roles::Op::kAdd}, {roles::Kind::kOp, roles::Op::kFma}, {roles::Kind::kOp, roles::Op::kMul}};
    r.nodes[1].a = 0;
    r.nodes[2].word = bits(1.0f);
    r.nodes[3].a = 1, r.nodes[3].b = 2;
    r.nodes[5].a = 4, r.nodes[5].b = 3;
    for (uint32_t i = 0; i < 3; ++i) r.albedo[i] = 5, r.albedo_id[i] = kUseRG + i;
    r.nodes[2].word = bits(0.5f);
    roles::detail::material_colour(fm, r);
    check(!r.material_id[0], "a different scale keeps the diffuse tint");
    r.nodes[2].word = bits(1.0f);
    roles::detail::material_colour(fm, r);
    check(r.material_id[0] == kR && r.material_id[1] == kG && r.material_id[2] == kB, "tint before the metal mask");
    const auto blue = layers_of({kBlue});
    std::vector<uint32_t> out;
    std::map<uint32_t, uint32_t> v;
    check(base_colour_spirv::patch(m.w, r.material_id, blue, out) && run(out, v, blue.colour) &&
          near(value(v, kLabel2), kLuma) && near(value(v, kUseCopy), 0), "the reflection changes while diffuse stays black");
}

// A metal in water: the mask comes first in the products, the colour is a choice (the wet branches meet) and is kept as an
// integer word, whose copies the products and the reflection read. The tint belongs on the word, before the metal mask.
void wet_metal_colour() {
    namespace roles = rt_roles_spirv;
    constexpr uint32_t zero = 20, word = 21, word_id = 24, copy = 27, product = 30, mirror = 33, reflection = 34;
    Module m = preamble();
    m.w[3] = reflection + 1;
    m.op(OpConstant, {kU, zero, 0});
    for (uint32_t c = 0; c < 3; ++c) m.op(OpConstant, {kU, word + c, bits(2.0f + (float)c)});
    m.op(OpFunction, {kVoid, kMain, 0, kFn});
    m.op(OpLabel, {kLabel});
    m.op(131, {kF, kCopy, kOne, kOne});   // OpFSub: fully metallic
    for (uint32_t c = 0; c < 3; ++c) m.op(OpIAdd, {kU, word_id + c, word + c, zero});
    for (uint32_t c = 0; c < 3; ++c) {
        m.op(OpBitcast, {kF, copy + c, word_id + c});
        m.op(OpFMul, {kF, product + c, kCopy, copy + c});
    }
    m.op(OpBitcast, {kF, mirror, word_id + 2});
    m.op(OpFMul, {kF, reflection, mirror, kOne});   // the reflection reads blue through a copy of its own
    m.op(OpReturn, {});
    m.op(OpFunctionEnd, {});
    roles::detail::Mod fm;
    check(roles::detail::read_module(m.w.data(), m.w.size(), fm) == roles::Reason::kFound, "read the wet material products");
    roles::Roles r;
    r.nodes = {{roles::Kind::kSample}, {roles::Kind::kOp, roles::Op::kNeg}, {roles::Kind::kLit},
               {roles::Kind::kOp, roles::Op::kAdd}, {roles::Kind::kOp, roles::Op::kSelect}, {roles::Kind::kOp, roles::Op::kMul}};
    r.nodes[1].a = 0;
    r.nodes[2].word = bits(1.0f);
    r.nodes[3].a = 1, r.nodes[3].b = 2;
    r.nodes[5].a = 3, r.nodes[5].b = 4;
    for (uint32_t i = 0; i < 3; ++i) r.albedo[i] = 5, r.albedo_id[i] = product + i;
    roles::detail::material_colour(fm, r);
    check(r.material_id[0] == word_id && r.material_id[1] == word_id + 1 && r.material_id[2] == word_id + 2,
          "in water: tint before the metal mask");
    const auto all = layers_of({kAll});
    std::vector<uint32_t> out;
    std::map<uint32_t, uint32_t> v;
    check(base_colour_spirv::patch(m.w, r.material_id, all, out) && run(out, v, all.colour) &&
          !near(value(v, reflection), 4.0f) && near(value(v, product + 2), 0),
          "in water: the reflection changes while diffuse stays black");
    r.nodes[4].op = roles::Op::kAdd;
    r.material_id[0] = 0;
    roles::detail::material_colour(fm, r);
    check(!r.material_id[0], "a product of something else keeps the diffuse tint");

    // (each choice reads a sample's red, green and blue, as a wet part's brightness does: a texture's colour)
    r.nodes[4] = {roles::Kind::kOp, roles::Op::kSelect};
    r.nodes[4].a = 6, r.nodes[4].b = 7, r.nodes[4].c = 8;
    for (uint32_t i = 0; i < 3; ++i) {
        roles::Node sample{roles::Kind::kSample};
        sample.word = 1, sample.comp = (uint8_t)i;
        r.nodes.push_back(sample);
    }
    roles::detail::material_colour(fm, r);
    check(!r.material_id[0], "a texture's colour keeps the diffuse tint");
}

int by_hand(int argc, char** argv) {
    std::vector<uint32_t> in, out;
    FILE* f = fopen(argv[1], "rb");
    if (!f) return printf("%s: not read\n", argv[1]), 1;
    fseek(f, 0, SEEK_END);
    in.resize((size_t)ftell(f) / 4);
    fseek(f, 0, SEEK_SET);
    const size_t got = fread(in.data(), 4, in.size(), f);
    fclose(f);
    const uint32_t ids[3] = {(uint32_t)atoi(argv[2]), (uint32_t)(argc > 3 ? atoi(argv[3]) : 0), (uint32_t)(argc > 4 ? atoi(argv[4]) : 0)};
    const char* why = "";
    if (got != in.size() || !base_colour_spirv::patch(in, ids, layers_of({kAll}), out, &why)) return printf("%s: left alone: %s\n", argv[1], why), 1;
    const std::string to = std::string(argv[1]) + ".colour.spv";
    f = fopen(to.c_str(), "wb");
    const bool ok = f && fwrite(out.data(), 4, out.size(), f) == out.size();
    if (f) fclose(f);
    printf("%s: patched, %zu -> %zu words\n", argv[1], in.size(), out.size());
    return ok ? 0 : 1;
}

}   // namespace

int main(int argc, char** argv) {
    if (argc >= 5) return by_hand(argc, argv);
    the_tint();
    metal_colour();
    wet_metal_colour();
    layers();
    integer_channels();
    existing_push_block();
    split_channels();
    refusals();
    if (!failures) printf("base_colour_spirv: ok\n");
    return failures ? 1 : 0;
}
