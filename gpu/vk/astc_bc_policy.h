// Which cards keep every large decoded ASTC texture as BC3, the finer blocks (UI, characters) too (vk_texture.cpp).
// And what a decoded ASTC texture is kept as. gpu/vk/tests/texture/astc_bc_policy.cpp
#pragma once
#include <cstdint>

namespace astc_bc_policy {

// The VRAM the driver allows the process, in bytes: under 8.5 GB, every large ASTC texture as BC3 (a quarter of RGBA8).
// A 4 GB card (3.3 GB allowed) holds 1.75 GB of decoded ASTC in Goron City, pages, and runs at 4 fps.
// 8 GB cards are allowed ~7-7.6 GB and fill up the same way: an RX 7700S (7.1 GB allowed) holds 2.5 GB of decoded ASTC in
// Hyrule Castle Town's market with the VRAM at the limit; as BC3, 1.3 GB. 10 GB cards and up keep the finer ones as RGBA8
inline bool all_by_vram(uint64_t allowed) {
    return allowed && allowed < (8704ull << 20);
}

// An integrated GPU too, whatever the driver allows it: that is the system RAM the game and the system use, its textures are
// held to at most 6 GB of it (vk_texture.cpp, the integrated budget: 4 GB with 32 GB of RAM), and it reads them through the
// same memory as the CPU. A Ryzen 9 7900X's graphics are allowed 10232 MB with 32 GB of RAM, so the finer ones stayed RGBA8
// there; in Kokiri Forest every large one as BC3 is 930 MB less decoded ASTC (2510 -> 1579 MB) at the same GPU time
inline bool all(uint64_t allowed, bool integrated) {
    return integrated || all_by_vram(allowed);
}

enum class Kept { Rgba8, Bc3, Bc1, Bc5 };

/// What a texture is kept as. `bc`: it is to be BC3 (or BC7) rather than RGBA8. `bc1`, `bc5`: it may be those, and its blocks are
/// all opaque, all gray. BC5 goes before BC3, the same size: BC3 has a gray in 5 bits and 4 steps a block, BC5 in 8 and 8.
/// Normal maps are such textures in many games, x in the gray and y in the alpha: in BC3 a nearly flat one is a mosaic
/// under a light at a low angle. BC1 goes before BC5, half the size
inline Kept kept(bool bc, bool bc1, bool bc5) {
    if (bc && bc1) return Kept::Bc1;
    if (bc5) return Kept::Bc5;
    return bc ? Kept::Bc3 : Kept::Rgba8;
}

} // namespace astc_bc_policy
