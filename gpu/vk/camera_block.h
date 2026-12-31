// The scene's camera out of the uniform buffer a game keeps it in, for a game of any engine.
//
// A view-projection alone says all an upscaler asks of a camera. With V the view (GL's: it looks down -z) and P the projection,
// VP's w row is minus V's z row, a unit vector, and its x and y rows are V's x and y rows times P's scales, plus the offset of the
// picture's middle times the w row: so P is read back out of VP, with no other matrix of the game's and no size beside it.
// The scales' ratio is the picture's shape, which tells the scene's camera from a shadow's or a mirror's.
#pragma once

#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <initializer_list>

namespace lsvk::camera_block {

/// A perspective camera, both matrices by rows (clip = M * position), projection's w row 0 0 -1 0
struct Camera {
    float view_projection[16];
    float projection[16];
    /// The picture's width over its height, by the projection
    float aspect() const { return projection[5] / projection[0]; }
    /// The vertical field of view, in radians
    float fov_y() const { return 2.0f * std::atan(1.0f / projection[5]); }
    /// The distance along the view at which the depth in clip space over w is `depth`: infinite or negative when none is
    float distance(float depth) const { return projection[11] / (depth + projection[10]); }
    /// Nearer things have the greater depth
    bool reversed() const { return projection[11] > 0.0f; }
};

/// The camera whose view-projection is the 16 floats at `m`, kept by columns or by rows. False when they are no perspective one
inline bool read(const float* m, bool columns, Camera& out) {
    float* v = out.view_projection;
    for (int r = 0; r < 4; r++)
        for (int c = 0; c < 4; c++) {
            v[r * 4 + c] = columns ? m[c * 4 + r] : m[r * 4 + c];
            if (!std::isfinite(v[r * 4 + c])) return false;
        }
    const auto dot = [&](int a, int b) { return v[a * 4] * v[b * 4] + v[a * 4 + 1] * v[b * 4 + 1] + v[a * 4 + 2] * v[b * 4 + 2]; };
    if (std::fabs(dot(3, 3) - 1.0f) > 2e-3f) return false;   // (an orthographic one has none; a world's scale would show here)
    // (the parts along the view: the picture's middle, and the depth's slope)
    const float along[3] = {dot(0, 3), dot(1, 3), dot(2, 3)};
    const float sx2 = dot(0, 0) - along[0] * along[0], sy2 = dot(1, 1) - along[1] * along[1];
    if (!(sx2 > 0.01f && sx2 < 1e4f && sy2 > 0.01f && sy2 < 1e4f)) return false;
    const float sx = std::sqrt(sx2), sy = std::sqrt(sy2);
    if (std::fabs(dot(0, 1) - along[0] * along[1]) > 4e-3f * sx * sy) return false;   // (x and y at a right angle)
    // (the depth's row has nothing across the view)
    if (dot(2, 2) - along[2] * along[2] > 1e-4f * (1.0f + along[2] * along[2])) return false;
    const float offset = v[11] - along[2] * v[15];
    if (std::fabs(offset) < 1e-9f) return false;   // (a depth that says no distance)
    const float p[16] = {sx, 0, -along[0], 0, 0, sy, -along[1], 0, 0, 0, -along[2], offset, 0, 0, -1, 0};
    for (int i = 0; i < 16; i++) out.projection[i] = p[i];
    return true;
}

/// Whether `camera` draws a picture of `width` by `height`
inline bool fits(const Camera& camera, uint32_t width, uint32_t height) {
    return height && std::fabs(camera.aspect() * (float)height / (float)width - 1.0f) < 0.01f;
}

/// Whether a scene of `width` by `height` fills a picture of `out_width` by `out_height` when enlarged: the same shape. A game may
/// draw a title or a film's scene at another one, which its own draw places in the picture
inline bool same_shape(uint32_t width, uint32_t height, uint32_t out_width, uint32_t out_height) {
    if (!width || !height || !out_width || !out_height) return false;
    return std::fabs((double)width * out_height / ((double)height * out_width) - 1.0) < 0.01;
}

/// The part of its targets, of `width` by `height`, that a draw makes of the scene: up to where its viewport reaches from the top
/// left (a game may keep its targets and draw a smaller 3D into them). Nothing for a draw that tests no depth: such a one covers
/// the picture (a light, a tone map), often with the last object's camera still bound, and one that fills the whole target would
/// pass for the largest scene of the frame
struct Extent {
    uint32_t width, height;
};
inline Extent scene_part(bool depth_test, const float viewport[4], uint32_t width, uint32_t height) {
    if (!depth_test) return {0, 0};
    if (viewport[0] != 0.0f || viewport[1] != 0.0f || !(viewport[2] >= 1.0f && viewport[3] >= 1.0f)) return {width, height};
    const auto upto = [](float v, uint32_t most) { return v >= (float)most ? most : (uint32_t)std::lround(v); };
    return {upto(viewport[2], width), upto(viewport[3], height)};
}

/// The camera with its depth as the upscaler chain takes it, -1 at the near plane and 1 at the far one in clip space over w:
/// `minus_w` when the game's own clip space is -1 to 1, else it is 0 to 1. True: nearer things had the greater depth, so a depth
/// texture of the game's holds 1 less the depth this camera gives
inline bool plain_depth(Camera& camera, bool minus_w) {
    const bool flip = camera.reversed();
    for (float* m : {camera.view_projection, camera.projection})
        for (int c = 0; c < 4; c++) {
            float& z = m[2 * 4 + c];
            if (!minus_w) z = 2.0f * z - m[3 * 4 + c];
            if (flip) z = -z;
        }
    return flip;
}

/// Every view-projection in the `count` floats at `words`, at each 16 bytes: visit(offset in bytes, by columns, the camera)
template <class Visit>
inline void find(const float* words, size_t count, Visit&& visit) {
    for (size_t at = 0; at + 16 <= count; at += 4)
        for (const bool columns : {false, true})
            if (Camera k; read(words + at, columns, k)) visit(at * 4, columns, k);
}

/// Where a game's camera block holds its camera
struct Place {
    /// The package names where the view-projection is (RX_VK_CAMERA_AT). Else the block is the one of Nintendo's own engine: the
    /// view-projection at 0x30 and the projection at 0x70, by rows, and the target's size at 0x120
    bool named = false;
    bool columns = false;
    uint32_t offset = 0;
    /// How many of the game's units of length a metre is
    float metre = 1.0f;
    /// The bytes a buffer has at least when it can be the block
    uint64_t bytes() const { return named ? offset + 64ull : 0x230ull; }
};

/// RX_VK_CAMERA_AT's text: an offset in bytes, then whether the matrix is kept by "columns" or by "rows" (as a frame dump says),
/// then, where the game's unit of length is not a metre, how many of them a metre is
inline Place place_from(const char* text) {
    Place p;
    if (!text || !*text) return p;
    char* end = nullptr;
    const unsigned long at = std::strtoul(text, &end, 0);
    while (*end == ' ' || *end == ',') end++;
    p.columns = std::strncmp(end, "columns", 7) == 0;
    const bool order = p.columns || std::strncmp(end, "rows", 4) == 0;
    const char* rest = end + (p.columns ? 7 : order ? 4 : 0);
    char* done = nullptr;
    const float metre = std::strtof(rest, &done);
    const bool sized = done != rest;
    const bool ends = sized ? *rest == ' ' && metre > 0.0f && std::isfinite(metre) && !*done : !*rest;
    p.named = end != text && at < 0x10000 && at % 4 == 0 && order && ends;
    p.metre = p.named && sized ? metre : 1.0f;
    p.offset = p.named ? (uint32_t)at : 0;
    return p;
}

inline const Place& place() {
    static const Place p = place_from(std::getenv("RX_VK_CAMERA_AT"));
    return p;
}

/// The camera of a draw into a target of `width` by `height`, from its block of `size` bytes at `address`: read(address, to, bytes)
/// reads the guest's memory. Null when it was taken, else why it was not; `seen` then holds what a log says of the block
template <class Read>
inline const char* scene(const Place& where, uint64_t address, uint64_t size, uint32_t width, uint32_t height, Read&& read_memory,
                         Camera& out, float seen[6] = nullptr) {
    if (!address || size < where.bytes()) return "no block of its size";
    if (where.named) {
        float m[16];
        if (!read_memory(address + where.offset, m, sizeof m)) return "not readable";
        if (seen) std::memcpy(seen, m, 6 * sizeof(float));
        if (!read(m, where.columns, out)) return "no perspective where the package says";
        return fits(out, width, height) ? nullptr : "not that size's shape";
    }
    float c[0x130 / 4];
    if (!read_memory(address, c, sizeof c)) return "not readable";
    if (seen) seen[0] = c[0x120 / 4], seen[1] = c[0x124 / 4], std::memcpy(seen + 2, c + 0xa0 / 4, 4 * sizeof(float));
    // (the target's size at 0x120; the projection's w row (0, 0, -1, 0) at 0xa0)
    if (c[0x120 / 4] != (float)width || c[0x124 / 4] != (float)height || c[0xa0 / 4] != 0.0f || c[0xa4 / 4] != 0.0f ||
        c[0xa8 / 4] != -1.0f || c[0xac / 4] != 0.0f)
        return "not that size's perspective";
    std::memcpy(out.view_projection, c + 0x30 / 4, sizeof out.view_projection);
    std::memcpy(out.projection, c + 0x70 / 4, sizeof out.projection);
    return nullptr;
}

} // namespace lsvk::camera_block
