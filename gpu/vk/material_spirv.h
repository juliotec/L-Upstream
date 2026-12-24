// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "rt_refl_spirv.h"

namespace material_spirv {
using Words = std::vector<uint32_t>;

// Only compatible single-output programs. The material cannot access any
// native sampler. It receives the original vertex position at location 8.
inline bool prepare(Words& vs, const Words& fs) {
    using namespace rt_refl_spirv::detail;
    constexpr uint32_t location = 30, component = 31, input = 1, output = 3;
    uint32_t pos = 0, out_ptr = 0, main = 0, v4 = 0, varyings = 0;
    size_t entry = 0, decl = 0, body = 0, store = 0;
    for (const auto* code : {static_cast<const Words*>(&vs), &fs}) {
        if (code->size() < 5 || (*code)[0] != kMagic) return false;
        const bool vertex = code == &vs;
        std::unordered_map<uint32_t, uint32_t> loc, ptr;
        uint32_t fn = 0, f32 = 0, vec4 = 0, mask = 0;
        bool found_entry = false, color = false;
        for (size_t i = 5; i < code->size();) {
            const auto* a = code->data() + i;
            const uint32_t op = a[0] & 65535, n = a[0] >> 16;
            if (!n || n > code->size() - i) return false;
            if (op == OpEntryPoint) {
                if (found_entry || n < 4 || a[1] != (vertex ? 0u : kFragment)) return false;
                found_entry = true;
                if (vertex) entry = i, main = a[2];
            }
            if (op == OpDecorate && n == 4) {
                if (a[2] == location) loc[a[1]] = a[3];
                if (a[2] == component) return false;
                if (a[2] == kDescriptorSet && a[3] != 0) return false;
            }
            if (op == OpMemberDecorate && n >= 4 && a[3] == location) return false;
            if (op == OpTypeFloat && n == 3 && a[2] == 32) f32 = a[1];
            if (op == OpTypeVector && n == 4 && a[2] == f32 && a[3] == 4) vec4 = a[1];
            if (op == OpTypePointer && n == 4) {
                ptr[a[1]] = a[3];
                if (vertex && a[2] == output && a[3] == vec4) out_ptr = a[1];
            }
            if (op == OpVariable && n >= 4) {
                const auto at = loc.find(a[2]);
                const uint32_t type = ptr[a[1]];
                if (a[3] == (vertex ? output : input) && at != loc.end()) {
                    if (at->second >= 32 || !vec4 || type != vec4) return false;
                    const uint32_t bit = 1u << at->second;
                    if (mask & bit) return false;
                    mask |= bit;
                }
                if (vertex && a[3] == input && at != loc.end() && at->second == 0) {
                    if (pos || !vec4 || type != vec4) return false;
                    pos = a[2];
                }
                if (!vertex && a[3] == output) {
                    if (color || at == loc.end() || at->second != 0 || !vec4 || type != vec4) return false;
                    color = true;
                }
            }
            if (!vertex && (op == OpKill || op == OpImageWrite || op == 4416 /* OpTerminateInvocation */ ||
                            op == 5380 /* OpDemoteToHelperInvocation */)) return false;
            if (vertex) {
                if (!decl && op >= OpTypeVoid && op <= OpTypeFunction) decl = i;
                if (op == OpFunction && n >= 5) {
                    if (!body) body = i;
                    fn = a[2];
                }
                if (op == OpFunctionEnd) fn = 0;
                if (fn && fn == main && op == OpReturn) {
                    if (store) return false;
                    store = i;
                }
            }
            i += n;
        }
        if (!found_entry || (mask & (1u << 8))) return false;
        if (vertex) {
            v4 = vec4;
            varyings = mask;
        } else if (mask != varyings || !color) return false;
    }
    // Preserve the game's clip-space position and varyings.
    if (!pos || !v4 || !out_ptr || !entry || !(entry < decl && decl < body && body < store))
        return false;
    const uint32_t varying = vs[3], loaded = varying + 1;
    const size_t end = entry + (vs[entry] >> 16);
    Words out(vs.begin(), vs.begin() + end);
    out[entry] += 1u << 16;
    out[3] += 2;
    out.push_back(varying);
    out.insert(out.end(), vs.begin() + end, vs.begin() + decl);
    Out o{out};
    o.op(OpDecorate, {varying, location, 8});
    out.insert(out.end(), vs.begin() + decl, vs.begin() + body);
    o.op(OpVariable, {out_ptr, varying, output});
    out.insert(out.end(), vs.begin() + body, vs.begin() + store);
    o.op(OpLoad, {v4, loaded, pos});
    o.op(OpStore, {varying, loaded});
    out.insert(out.end(), vs.begin() + store, vs.end());
    vs.swap(out);
    return true;
}
} // namespace material_spirv
