// The whole 4x4 blocks a copy into a BC image touches (texture_copy_into_bc, vk_texture.cpp): the encoder writes blocks, so
// a region that starts or ends inside one is encoded with the rest of it.
#pragma once

#include <algorithm>
#include <cstdint>

namespace lsvk::bc_region {

struct Blocks {
    uint32_t x = 0, y = 0, w = 0, h = 0;   // (the texels of the blocks: from a multiple of 4, to one or to the level's edge)
    uint32_t inside_x = 0, inside_y = 0;   // (the region's first texel, from x and y)
    bool partial = false;                  // (some of them outside the region)
};

/// The blocks that w x h texels at x, y of a level of lw x lh texels touch. The region is inside the level.
inline Blocks blocks(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t lw, uint32_t lh) {
    Blocks b;
    b.x = x & ~3u, b.y = y & ~3u;
    b.w = std::min((x + w + 3) & ~3u, lw) - b.x;
    b.h = std::min((y + h + 3) & ~3u, lh) - b.y;
    b.inside_x = x - b.x, b.inside_y = y - b.y;
    b.partial = b.w != w || b.h != h;
    return b;
}

}   // namespace lsvk::bc_region
