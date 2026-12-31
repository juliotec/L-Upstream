// (longshot) Which of the game's draws are skinned ones, by their vertex layout, and where the layout keeps what skinning them
// takes: the Direct3D 12 back end's half of gpu/vk/vk_draw.cpp skin_check, for the characters' motion (d3d_actor.cpp). Plain
// C++ over NVN's formats, no renderer's types: gpu/d3d12/tests/test_d3d12_actor_motion.py compiles it as it is.
#pragma once

#include <cstdint>

#include "../vk/dlss_actor.h"

namespace d3d {

/// A vertex attribute as the game bound it (NVN's format, its byte offset in the vertex, its stream)
struct SkinAttr {
    uint32_t fmt = 0, offset = 0, stream = 0;
};
/// NVN's formats a skinned vertex is made of (nvn.h's numbers, given by the caller)
struct SkinFormats {
    uint32_t rgb32f, rgba16f, r8, rg8, rgba8, r8ui, rg8ui, rgba8ui, r16ui, rgba16ui;
};
/// Where a skinned vertex keeps its position, its joints and its weights (formats: dlss_actor::Push::formats)
struct SkinLayout {
    uint32_t pos = 0, joints[2]{}, weights[2]{}, formats = 0;
    int sets = 0;
};

/// The game's characters and what moves by itself are drawn from one vertex stream: the position at attribute 0 (RGB32F or
/// RGBA16F), the weights at 4 and 5, the joints at 6 and 7: four influences a set (RGBA8 weights), two (RG8), one (R8, the
/// second set's), or one joint with no weight (a rigid model on one bone). false: no such layout
inline bool skin_layout(const SkinAttr* attrs, int n, const SkinFormats& f, SkinLayout* out) {
    *out = SkinLayout{};
    if (n < 7) return false;
    const SkinAttr pos = attrs[0];
    if ((pos.fmt != f.rgb32f && pos.fmt != f.rgba16f) || pos.stream || pos.offset % 4) return false;
    SkinLayout k;
    k.pos = pos.offset;
    k.formats = pos.fmt == f.rgba16f ? dlss_actor::kHalfPosition : 0;
    const auto put = [&](int set, const SkinAttr& w, const SkinAttr& j, uint32_t more, bool bytes) {
        k.formats |= more << set;
        if (bytes) k.formats |= dlss_actor::kByteJoints << set;
        k.weights[set] = w.fmt ? w.offset : 0, k.joints[set] = j.offset, k.sets = set + 1;
    };
    for (int set = 0; set < 2 && 6 + set < n; set++) {
        const SkinAttr w = attrs[4 + set], j = attrs[6 + set];
        if (j.stream || (w.fmt && w.stream)) break;
        const bool one = j.fmt == f.r8ui || j.fmt == f.r16ui;
        if (set == 1 && w.fmt == f.r8 && one) {   // (a fifth bone: Link's cap among them)
            put(set, w, j, dlss_actor::kSingle, j.fmt == f.r8ui);
            break;
        }
        if (set == 0 && !w.fmt && one) {   // (a rigid model on one bone: Navi's body, props, held items)
            put(set, w, j, dlss_actor::kSingle | dlss_actor::kNoWeight, j.fmt == f.r8ui);
            break;
        }
        if (w.fmt == f.rg8 && j.fmt == f.rg8ui) {
            put(set, w, j, dlss_actor::kPair, true);
            continue;
        }
        if (w.fmt != f.rgba8 || (j.fmt != f.rgba16ui && j.fmt != f.rgba8ui) || w.offset % 4 || j.offset % 4) break;
        put(set, w, j, 0, j.fmt == f.rgba8ui);
    }
    if (!k.sets) return false;
    *out = k;
    return true;
}

}  // namespace d3d
