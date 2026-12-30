/* (longshot) A picture for each eye of the headset (vk_stereo.h), as plain functions with no Vulkan and no game: which of the game's
   images belong to the eyes, which of its buffers hold the camera, and how a copy of one is moved to an eye's place.
   gpu/vk/tests/headset/stereo_rules.cpp compiles them as they are.
   Both eyes look the head's way through one lens, so an eye is the camera moved along its own right by ex metres (the left eye's
   is negative), and every matrix with the camera in it changes in one column. Matrices are by rows but where said. */
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace lsvk::stereo_rules {

// ---- which images ----

/// The step a w x h image is of a W x H picture (1 its size, 2 half ...; either rounding), 0 none. The game's screen passes go
/// down by halves and thirds; the glow's are the smallest
inline uint32_t step_of(uint32_t w, uint32_t h, uint32_t W, uint32_t H) {
    if (!W || !H || w < 8 || h < 8) return 0;
    const auto part = [](uint32_t v, uint32_t whole, uint32_t k) { return v == whole / k || v == (whole + k - 1) / k; };
    for (const uint32_t k : {1u, 2u, 3u, 4u, 6u, 8u, 12u, 16u, 24u, 32u, 48u, 64u, 96u, 128u})
        if (part(w, W, k) && part(h, H, k)) return k;
    return 0;
}
struct Image {
    uint32_t w, h, depth, layers, levels, samples;
    bool plain_2d;    // (a 2D image of texels, not blocks)
    bool as_target;   // (made to be drawn into; else to be sampled or stored into)
};
/// Whether w is a width of the bloom's: 960 whatever the picture's size, and its halves
inline bool bloom_width(uint32_t w) {
    for (uint32_t v = 960; v >= 16; v /= 2)
        if (w == v) return true;
    return false;
}
/// Whether w x h has the shape of W x H, smaller, either side rounded: what the bloom draws into. A shadow map has the shape of a
/// nearly square picture too, so there only the bloom's own widths count
inline bool same_shape(uint32_t w, uint32_t h, uint32_t W, uint32_t H) {
    if (w < 16 || h < 16 || w >= W || h >= H) return false;
    if ((W > H ? W - H : H - W) * 32 <= std::max(W, H) && !bloom_width(w)) return false;
    const auto rounded = [](uint64_t v, uint64_t of, uint64_t up, uint64_t down) { return v == of * up / down || v == (of * up + down - 1) / down; };
    return rounded(h, w, H, W) || rounded(w, h, W, H);
}
/// Whether an image is a picture of an eye's view: the output's size or the 3D's (scene; 0 when not known), a step of one, or drawn
/// into and of the output's shape. Never a shadow map, a cube, an array, or a texture with levels: only what is drawn into may have
/// them (the cutscenes' blur makes its picture smaller level by level). Past a 16th, only what is made to be drawn into: a small
/// texture may have any size
inline bool eye_image(const Image& i, uint32_t out_w, uint32_t out_h, uint32_t scene_w, uint32_t scene_h) {
    if (!i.plain_2d || i.depth != 1 || i.layers != 1 || (i.levels != 1 && !i.as_target) || i.samples != 1) return false;
    const uint32_t a = step_of(i.w, i.h, out_w, out_h), b = step_of(i.w, i.h, scene_w, scene_h);
    const uint32_t k = a && b ? std::min(a, b) : a | b;
    return (k && k <= 16) || (i.as_target && (k || same_shape(i.w, i.h, out_w, out_h)));
}

// ---- which buffers ----

constexpr uint32_t kSceneBytes = 0x3500;      // (the scene's camera block)
constexpr uint32_t kParticleBytes = 0x210;    // (the effects' own)
enum class Kind : uint8_t { none, scene, particle, box, mist, lighting, water, foliage, surface, small, object };
constexpr const char* kKindNames[] = {"none", "scene", "particles", "shadow box", "ground mist", "lighting", "water", "foliage", "surface", "small", "object"};
constexpr int kFragment = 1, kMesh = 7;       // (NVN's stages)

/// What a buffer may be, by where it is bound and its size: most of a draw's are told apart here without a read
inline Kind maybe(int stage, uint32_t slot, uint64_t bytes) {
    if (bytes == kSceneBytes) return Kind::scene;
    if (bytes == kParticleBytes) return Kind::particle;
    if (stage == kFragment && slot == 5 && bytes >= 48 * 4) return Kind::box;
    if (stage == kMesh && slot == 3 && bytes == 704) return Kind::mist;
    if (bytes == 512) return Kind::lighting;
    if (bytes == 1792) return Kind::foliage;
    if (stage == kFragment && slot == 3 && bytes == 960) return Kind::surface;
    if (bytes == 256 && ((stage == 0 && slot == 4) || (stage == kFragment && slot == 3))) return Kind::small;
    if (stage == 0 && slot == 3 && bytes == 64) return Kind::object;
    if (slot == 7 && bytes >= 56 * 4) return Kind::water;
    return Kind::none;
}

/// The scene's camera, as its block was last read: what the copies of it in other buffers are told by
struct Scene {
    bool known = false;
    float p00 = 0, w = 0, h = 0;
    float depth_by = 0, depth_at = 0;   // (the lens's row for the depth: by the distance, and by itself)
    float view[12]{}, vp[16]{}, inverse[12]{};
};
constexpr float kMostWide = 65536;   // (more than any image is wide or high)
/// Whether a block is a perspective camera of the scene's kind, and that camera. Any buffer of the size may be asked about: w and h
/// are a picture's, and fit an integer
inline bool scene_of(const float* c, uint64_t n, Scene& out) {
    if (n < 0x230 / 4) return false;
    if (!(c[40] == 0 && c[41] == 0 && c[42] == -1 && c[43] == 0)) return false;   // (the projection's last row)
    if (!(std::fabs(c[28]) > 0.05f && c[72] >= 1 && c[73] >= 1 && c[72] <= kMostWide && c[73] <= kMostWide)) return false;
    out.known = true, out.p00 = c[28], out.w = c[72], out.h = c[73], out.depth_by = c[38], out.depth_at = c[39];
    std::copy(c, c + 12, out.view), std::copy(c + 12, c + 28, out.vp), std::copy(c + 44, c + 56, out.inverse);
    return true;
}

// ---- where the camera is in one, and the move ----

enum class Rule : uint8_t {
    view,          // (3x4, world to view)
    view_columns,  // (the same by columns)
    inverse,       // (3x4 from view space: the inverse view, or any place a view-space point is taken to)
    inverse4,      // (4x4 from view space)
    inverse_columns,
    clip,          // (4x4, world to the lens)
    clip_columns,  // (the same by columns, with its lens 16 floats before)
    lens_columns,  // (4x4 from the lens to the world, by columns, with the view 80 floats before)
    place,         // (the camera's place, xyz, with its view by columns 16 floats on)
};
struct Place {
    uint16_t at;   // (the float it starts at)
    Rule rule;
};
struct Places {
    int n = 0;
    Place at[8]{};
    void add(uint32_t f, Rule r) {
        if (n < 8) at[n++] = {(uint16_t)f, r};
    }
};
inline uint32_t length(Rule r) {
    switch (r) {
    case Rule::view: case Rule::inverse: return 12;
    case Rule::place: return 27;
    default: return 16;
    }
}

/// Whether k numbers are the same camera's: within a thousandth, of the number's own size above 1
inline bool same(const float* a, const float* b, int k) {
    bool any = false;
    for (int i = 0; i < k; i++) {
        if (!(std::fabs(a[i] - b[i]) <= 1e-3f * std::max(1.0f, std::fabs(b[i])))) return false;
        any |= b[i] != 0;
    }
    return any;
}

/// Whether a 4x4 is a x b, all three by columns
inline bool is_product(const float* m, const float* a, const float* b) {
    float ab[16]{};
    for (int col = 0; col < 4; col++)
        for (int row = 0; row < 4; row++)
            for (int k = 0; k < 4; k++) ab[col * 4 + row] += a[k * 4 + row] * b[col * 4 + k];
    return same(m, ab, 16);
}

/// Whether a 4x4 takes some space to the scene's lens (an object's own matrix, baked): its depth is the lens's of its distance
inline bool to_lens(const float* m, const Scene& s) {
    const float reach = std::max({std::fabs(m[12]), std::fabs(m[13]), std::fabs(m[14])});
    if (!s.known || !(reach > 1e-6f) || s.depth_at == 0) return false;
    for (int i = 0; i < 3; i++)
        if (!(std::fabs(m[8 + i] + s.depth_by * m[12 + i]) <= 1e-4f * reach)) return false;
    return std::fabs(m[11] + s.depth_by * m[15] - s.depth_at) <= 1e-3f * std::fabs(s.depth_at) + 1e-6f * std::fabs(m[15]);
}

/// The three view-to-shadow matrices at the end of the scene's block: 1 they are there, 0 not filled in yet (before the sun's
/// first), -1 something else is there
constexpr uint32_t kCascades[3] = {3088, 3104, 3120};
inline int cascades_of(const float* c, uint64_t n) {
    if (n < 3136) return 0;
    const auto zero = [&](uint32_t at, int k) {
        for (int i = 0; i < k; i++)
            if (std::fabs(c[at + i]) > 1e-6f) return false;
        return true;
    };
    bool empty = true;
    for (const uint32_t m : kCascades) empty &= zero(m, 15) && (c[m + 15] == 0 || c[m + 15] == 1);
    if (empty) return 0;
    if (!zero(3084, 4) || !zero(3100, 3) || std::fabs(c[3103] - 1) > 1e-6f) return -1;   // (the first has no perspective)
    for (const uint32_t m : kCascades)
        for (int row = 0; row < 3; row++)
            if (zero(m + row * 4, 3)) return -1;
    const float *a = c + 3116, *b = c + 3132;   // (the other two look the same way)
    const float aa = a[0] * a[0] + a[1] * a[1] + a[2] * a[2], bb = b[0] * b[0] + b[1] * b[1] + b[2] * b[2];
    const float ab = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    return aa > 0 && bb > 0 && ab >= 0.999f * std::sqrt(aa) * std::sqrt(bb) ? 1 : -1;
}

/// The effects' camera: the scene's lens, by columns; what else of it is known is taken only where it agrees with the view
inline Places particle_places(const float* c, uint64_t n, const Scene& s) {
    Places p;
    if (n < 48 || !s.known) return p;
    const float* pr = c + 32;
    if (pr[3] != 0 || pr[7] != 0 || pr[15] != 0 || std::fabs(pr[11]) != 1 || std::fabs(std::fabs(pr[0]) - std::fabs(s.p00)) > 0.0015f)
        return p;
    const float* v = c + 16;
    const float right[3] = {v[0], v[4], v[8]};
    const float at[3] = {-(v[0] * v[12] + v[1] * v[13] + v[2] * v[14]), -(v[4] * v[12] + v[5] * v[13] + v[6] * v[14]),
                         -(v[8] * v[12] + v[9] * v[13] + v[10] * v[14])};
    if (same(c, at, 3)) p.add(0, Rule::place);   // (first: it reads the view before the move)
    p.add(16, Rule::view_columns);
    if (n >= 64 && is_product(c + 48, pr, v)) p.add(48, Rule::clip_columns);
    if (n < 80 || !same(c + 64, right, 3) || !same(c + 76, at, 3)) return p;
    p.add(64, Rule::inverse_columns);
    if (n >= 112 && is_product(c + 96, c + 64, c + 80)) p.add(96, Rule::lens_columns);
    return p;   // (at 112 is what turns a sprite to the camera: no place in it, the same for both eyes)
}

/// Where a buffer of a kind has the camera in it: none when its bytes do not say so
inline Places places_of(Kind k, const float* c, uint64_t n, const Scene& s) {
    Places p;
    const auto copy = [&](uint32_t at, Rule r, const float* of) {
        if (at + length(r) <= n && same(c + at, of, (int)length(r))) p.add(at, r);
    };
    switch (k) {
    case Kind::none: break;
    case Kind::scene: {
        Scene own;
        if (!scene_of(c, n, own)) break;
        p.add(0, Rule::view), p.add(12, Rule::clip), p.add(44, Rule::inverse);
        if (cascades_of(c, n) == 1)
            for (const uint32_t m : kCascades) p.add(m, Rule::inverse4);
        break;
    }
    case Kind::particle: return particle_places(c, n, s);
    case Kind::box:   // (two boxes' matrices from view space: the first is the inverse view)
        if (s.known && n >= 48 && same(c, s.inverse, 12)) p.add(0, Rule::inverse), p.add(36, Rule::inverse);
        break;
    case Kind::mist:
        if (s.known) copy(108, Rule::clip, s.vp);
        break;
    case Kind::lighting:   // (one of the two may be the picture before's)
        if (s.known) copy(48, Rule::clip, s.vp), copy(64, Rule::clip, s.vp);
        break;
    case Kind::water:
        if (s.known) copy(32, Rule::view, s.view), copy(44, Rule::inverse, s.inverse);
        break;
    case Kind::foliage:
        if (s.known) copy(0, Rule::clip, s.vp);
        break;
    case Kind::surface:
        if (s.known) copy(16, Rule::view, s.view), copy(28, Rule::inverse, s.inverse), copy(144, Rule::view, s.view), copy(172, Rule::view, s.view);
        break;
    case Kind::small:
        if (s.known) copy(16, Rule::inverse, s.inverse);
        break;
    case Kind::object:   // (the world's or its own space to the lens)
        if (n >= 16 && to_lens(c, s)) p.add(0, Rule::clip);
        break;
    }
    return p;
}

/// The camera in a copy of n floats moved ex metres along its own right. ex 0: not a bit is changed. A place the copy does not
/// hold whole is left. p00: the lens's first number
inline void move(const Places& p, float* c, uint64_t n, float ex, float p00) {
    if (ex == 0) return;
    for (int i = 0; i < p.n; i++) {
        if (p.at[i].at + length(p.at[i].rule) > n) continue;
        float* m = c + p.at[i].at;
        switch (p.at[i].rule) {
        case Rule::view: m[3] -= ex; break;
        case Rule::view_columns: m[12] -= ex; break;
        case Rule::clip: m[3] -= p00 * ex; break;
        case Rule::clip_columns: m[12] -= m[-16] * ex; break;
        case Rule::lens_columns:
            for (int col = 0; col < 4; col++)
                for (int row = 0; row < 3; row++) m[col * 4 + row] += ex * m[row * 4 - 80] * m[col * 4 + 3];
            break;
        case Rule::inverse:
            for (int row = 0; row < 3; row++) m[row * 4 + 3] += ex * m[row * 4];
            break;
        case Rule::inverse4:
            for (int row = 0; row < 4; row++) m[row * 4 + 3] += ex * m[row * 4];
            break;
        case Rule::inverse_columns:
            for (int row = 0; row < 3; row++) m[12 + row] += ex * m[row];
            break;
        case Rule::place: m[0] += ex * m[16], m[1] += ex * m[20], m[2] += ex * m[24]; break;
        }
    }
}

}  // namespace lsvk::stereo_rules
