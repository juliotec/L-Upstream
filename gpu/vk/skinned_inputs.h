// The skinned models of a game of another engine than Nintendo's own (whose vertex layout vk_draw.cpp skin_check knows), by what any
// engine's have: the numbers of a corner's bones among its vertex inputs, and a constant buffer read by a computed place, the bones.
// A character's shaders change with the place and the light and each character has its own, so no list of programs is ever whole.
#pragma once

#include <cstdint>

#include "../render/nvn_api.h"

namespace lsvk::skinned_inputs {

/// Whether a vertex input of this NVN format is the numbers of up to four bones: whole numbers, never a colour or a direction
inline bool joints(uint32_t format) { return format == NVN_FORMAT_RGBA8UI || format == NVN_FORMAT_RGBA16UI; }

/// Whether a vertex stage reads one of its uniform buffers by a computed place: `mask` and `used` are its constant buffers and how far
/// it reads each, all of it (64 KB) where the place is computed. The 16 NVN uniform buffers are the constant buffers from 3 on
template <class Used>
inline bool by_number(uint32_t mask, const Used& used) {
    for (uint32_t i = 3; i < 3 + 16; i++)
        if ((mask >> i & 1u) && used[i] >= 0x10000) return true;
    return false;
}

} // namespace lsvk::skinned_inputs
