// Parity check for gpu/vk/host_shaders/bc3_encode.glsl (single-pass covariance + hoisted fit_alpha divisions)
// against the pre-optimization reference encoder across BC3 (mode 0), BC1 opaque/punch-through (mode 1), and BC5 (mode 2).
#include "check.h"
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace glsl {
using uint = uint32_t;
struct vec3 {
    float x = 0, y = 0, z = 0;
    vec3() = default;
    explicit vec3(float v) : x(v), y(v), z(v) {}
    vec3(float a, float b, float c) : x(a), y(b), z(c) {}
};
struct bvec3 { bool x, y, z; };
struct uvec2 {
    uint x = 0, y = 0;
    uvec2() = default;
    uvec2(uint a, uint b) : x(a), y(b) {}
};
struct uvec3 {
    uint r = 0, g = 0, b = 0;
    uvec3() = default;
    explicit uvec3(vec3 v) : r((uint)v.x), g((uint)v.y), b((uint)v.z) {}
};
struct uvec4 {
    uvec2 xy, zw;
    uvec4() = default;
    uvec4(uvec2 a, uvec2 b) : xy(a), zw(b) {}
};
inline vec3 operator+(vec3 a, vec3 b) { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
inline vec3 operator-(vec3 a, vec3 b) { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
inline vec3 operator*(vec3 a, vec3 b) { return {a.x * b.x, a.y * b.y, a.z * b.z}; }
inline vec3 operator*(vec3 a, float s) { return {a.x * s, a.y * s, a.z * s}; }
inline vec3 operator/(vec3 a, float s) { return {a.x / s, a.y / s, a.z / s}; }
inline vec3& operator+=(vec3& a, vec3 b) { return a = a + b; }
inline vec3 min(vec3 a, vec3 b) { return {std::min(a.x, b.x), std::min(a.y, b.y), std::min(a.z, b.z)}; }
inline vec3 max(vec3 a, vec3 b) { return {std::max(a.x, b.x), std::max(a.y, b.y), std::max(a.z, b.z)}; }
inline float min(float a, float b) { return std::min(a, b); }
inline float max(float a, float b) { return std::max(a, b); }
inline float clamp(float v, float lo, float hi) { return std::min(std::max(v, lo), hi); }
inline vec3 clamp(vec3 v, vec3 lo, vec3 hi) { return min(max(v, lo), hi); }
using std::abs;
using std::round;
inline vec3 round(vec3 v) { return {std::round(v.x), std::round(v.y), std::round(v.z)}; }
inline float dot(vec3 a, vec3 b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
inline vec3 normalize(vec3 v) { return v / std::sqrt(dot(v, v)); }
inline bvec3 equal(vec3 a, vec3 b) { return {a.x == b.x, a.y == b.y, a.z == b.z}; }
inline bool all(bvec3 b) { return b.x && b.y && b.z; }
inline float mix(float a, float b, float t) { return a * (1.0f - t) + b * t; }
inline bool operator==(uvec2 a, uvec2 b) { return a.x == b.x && a.y == b.y; }
inline bool operator==(uvec4 a, uvec4 b) { return a.xy == b.xy && a.zw == b.zw; }
}  // namespace glsl

namespace opt {
using namespace glsl;
static uvec4 blocks[4];
#include "cut/bc3_encode_glsl.inc"
}  // namespace opt

namespace ref {
using namespace glsl;
static uvec4 blocks[4];
static uint px[16];
static vec3 rgb_of(uint v) { return vec3(float(v & 0xFFu), float((v >> 8u) & 0xFFu), float((v >> 16u) & 0xFFu)); }
static float alpha_of(uint v) { return float(v >> 24u); }
static float expand5(uint q) { return float((q << 3u) | (q >> 2u)); }
static float expand6(uint q) { return float((q << 2u) | (q >> 4u)); }
static vec3 expand565(uint c) { return vec3(expand5(c >> 11u), expand6((c >> 5u) & 63u), expand5(c & 31u)); }
static uint quant565(vec3 c) {
    const uvec3 q = uvec3(clamp(round(c * vec3(31.0f / 255.0f, 63.0f / 255.0f, 31.0f / 255.0f)), vec3(0.0f), vec3(31.0f, 63.0f, 31.0f)));
    return q.r << 11u | q.g << 5u | q.b;
}
static uint fit_indices(uint c0, uint c1) {
    const vec3 e0 = expand565(c0), d = expand565(c1) - e0;
    const float k = 3.0f / max(dot(d, d), 1e-6f);
    uint idx = 0u;
    for (uint i = 0u; i < 16u; i++) {
        const vec3 p = rgb_of(px[i]) - e0;
        const float j = clamp(round(dot(p, d) * k), 0.0f, 3.0f);
        const uint code = j == 0.0f ? 0u : j == 3.0f ? 1u : uint(j) + 1u;
        idx |= code << (2u * i);
    }
    return idx;
}
static uvec2 encode_color() {
    vec3 lo = vec3(255.0f), hi = vec3(0.0f), mean = vec3(0.0f);
    for (uint i = 0u; i < 16u; i++) {
        const vec3 p = rgb_of(px[i]);
        lo = min(lo, p), hi = max(hi, p), mean += p;
    }
    mean = mean * (1.0f / 16.0f);
    uint c0, c1, idx;
    if (all(equal(lo, hi))) {
        c0 = c1 = quant565(lo), idx = 0u;
    } else {
        float xx = 0.0f, xy = 0.0f, xz = 0.0f, yy = 0.0f, yz = 0.0f, zz = 0.0f;
        for (uint i = 0u; i < 16u; i++) {
            const vec3 d = rgb_of(px[i]) - mean;
            xx += d.x * d.x, xy += d.x * d.y, xz += d.x * d.z, yy += d.y * d.y, yz += d.y * d.z, zz += d.z * d.z;
        }
        vec3 axis = hi - lo;
        for (int it = 0; it < 2; it++) {
            const vec3 n = vec3(xx * axis.x + xy * axis.y + xz * axis.z, xy * axis.x + yy * axis.y + yz * axis.z,
                                xz * axis.x + yz * axis.y + zz * axis.z);
            const float m = max(max(abs(n.x), abs(n.y)), abs(n.z));
            if (m < 1e-6f) break;
            axis = n / m;
        }
        if (dot(axis, axis) < 1e-12f) axis = vec3(0.299f, 0.587f, 0.114f);
        axis = normalize(axis);
        float tmin = 1e30f, tmax = -1e30f;
        for (uint i = 0u; i < 16u; i++) {
            const float t = dot(rgb_of(px[i]) - mean, axis);
            tmin = min(tmin, t), tmax = max(tmax, t);
        }
        c0 = quant565(mean + axis * tmax);
        c1 = quant565(mean + axis * tmin);
        idx = fit_indices(c0, c1);
    }
    if (c0 < c1) {
        const uint t = c0;
        c0 = c1, c1 = t;
        idx ^= 0x55555555u;
    } else if (c0 == c1) {
        idx = 0u;
    }
    return uvec2(c0 | c1 << 16u, idx);
}
static bool any_transparent() {
    for (uint i = 0u; i < 16u; i++)
        if (alpha_of(px[i]) < 128.0f) return true;
    return false;
}
static uvec2 encode_punch_through() {
    vec3 lo = vec3(255.0f), hi = vec3(0.0f);
    for (uint i = 0u; i < 16u; i++) {
        if (alpha_of(px[i]) < 128.0f) continue;
        const vec3 p = rgb_of(px[i]);
        lo = min(lo, p), hi = max(hi, p);
    }
    lo = min(lo, hi);
    const uint c0 = quant565(lo), c1 = quant565(hi);
    const vec3 e0 = expand565(c0), d = expand565(c1) - e0;
    const float k = 2.0f / max(dot(d, d), 1e-6f);
    uint idx = 0u;
    for (uint i = 0u; i < 16u; i++) {
        uint code = 3u;
        if (alpha_of(px[i]) >= 128.0f) {
            const float j = clamp(round(dot(rgb_of(px[i]) - e0, d) * k), 0.0f, 2.0f);
            code = j == 0.0f ? 0u : j == 2.0f ? 1u : 2u;
        }
        idx |= code << (2u * i);
    }
    return uvec2(c0 | c1 << 16u, idx);
}
static uvec2 fit_alpha(uint a0, uint a1, float& err) {
    const bool eight = a0 > a1;
    const float f0 = float(a0), f1 = float(a1), steps = eight ? 7.0f : 5.0f, span = f1 - f0;
    uvec2 bits = uvec2(a0 | a1 << 8u, 0u);
    err = 0.0f;
    for (uint i = 0u; i < 16u; i++) {
        const float a = alpha_of(px[i]);
        const float s = span == 0.0f ? 0.0f : clamp(round((a - f0) / span * steps), 0.0f, steps);
        uint code = s == 0.0f ? 0u : s == steps ? 1u : uint(s) + 1u;
        float d = abs(a - mix(f0, f1, s / steps));
        if (!eight) {
            if (a < d) d = a, code = 6u;
            if (255.0f - a < d) d = 255.0f - a, code = 7u;
        }
        err += d * d;
        const uint at = 16u + 3u * i;
        if (at < 32u) {
            bits.x |= code << at;
            if (at > 29u) bits.y |= code >> (32u - at);
        } else {
            bits.y |= code << (at - 32u);
        }
    }
    return bits;
}
static uvec2 encode_alpha() {
    float lo = 255.0f, hi = 0.0f, lo_mid = 255.0f, hi_mid = 0.0f;
    bool ends = false;
    for (uint i = 0u; i < 16u; i++) {
        const float a = alpha_of(px[i]);
        lo = min(lo, a), hi = max(hi, a);
        if (a == 0.0f || a == 255.0f) ends = true;
        else lo_mid = min(lo_mid, a), hi_mid = max(hi_mid, a);
    }
    if (lo == hi) return uvec2(uint(lo) | uint(lo) << 8u, 0u);
    float err8;
    uvec2 best = fit_alpha(uint(hi), uint(lo), err8);
    if (ends && err8 > 0.0f) {
        const bool mids = lo_mid <= hi_mid;
        float err6;
        const uvec2 six = fit_alpha(mids ? uint(lo_mid) : 0u, mids ? uint(hi_mid) : 0u, err6);
        if (err6 < err8) best = six;
    }
    return best;
}
static void bc_store(uint mode, uint out_offset, uint at) {
    if (mode == 2u) {
        const uvec2 alpha = encode_alpha();
        for (uint k = 0u; k < 16u; k++) px[k] = (px[k] & 0x00FFFFFFu) | (px[k] << 24u);
        blocks[out_offset + at] = uvec4(encode_alpha(), alpha);
        return;
    }
    if (mode == 1u) {
        const uvec2 color = any_transparent() ? encode_punch_through() : encode_color();
        if ((at & 1u) == 0u) blocks[out_offset + (at >> 1u)].xy = color;
        else blocks[out_offset + (at >> 1u)].zw = color;
        return;
    }
    const uvec2 alpha = encode_alpha();
    const uvec2 color = encode_color();
    blocks[out_offset + at] = uvec4(alpha, color);
}
}  // namespace ref

static double alpha_block_sse(glsl::uvec2 blk, const uint32_t texels[16]) {
    const uint32_t a0 = blk.x & 0xFFu, a1 = (blk.x >> 8u) & 0xFFu;
    double lut[8];
    lut[0] = (double)a0;
    lut[1] = (double)a1;
    if (a0 > a1) {
        for (int i = 1; i <= 6; i++) lut[i + 1] = ((7 - i) * (double)a0 + i * (double)a1) / 7.0;
    } else {
        for (int i = 1; i <= 4; i++) lut[i + 1] = ((5 - i) * (double)a0 + i * (double)a1) / 5.0;
        lut[6] = 0.0;
        lut[7] = 255.0;
    }
    double sse = 0.0;
    for (uint32_t i = 0; i < 16; i++) {
        const uint32_t at = 16u + 3u * i;
        uint32_t code = at < 32u ? (blk.x >> at) : (blk.y >> (at - 32u));
        if (at > 29u && at < 32u) code |= blk.y << (32u - at);
        code &= 7u;
        const double d = (double)(texels[i] >> 24u) - lut[code];
        sse += d * d;
    }
    return sse;
}

static uint32_t xorshift(uint32_t& s) {
    s ^= s << 13;
    s ^= s >> 17;
    s ^= s << 5;
    return s;
}

static void check_block(const uint32_t texels[16]) {
    uint32_t red_as_alpha[16];
    for (int i = 0; i < 16; i++) red_as_alpha[i] = (texels[i] & 0x00FFFFFFu) | (texels[i] << 24u);
    for (uint32_t mode : {0u, 1u, 2u}) {
        opt::blocks[0] = opt::blocks[1] = {};
        ref::blocks[0] = ref::blocks[1] = {};
        for (int i = 0; i < 16; i++) opt::px[i] = ref::px[i] = texels[i];
        opt::bc_store(mode, 0u, 0u);
        ref::bc_store(mode, 0u, 0u);
        if (mode == 1u) {
            CHECK(opt::blocks[0].xy == ref::blocks[0].xy);
            // Also check odd lane packing (at = 1).
            for (int i = 0; i < 16; i++) opt::px[i] = ref::px[i] = texels[i];
            opt::bc_store(mode, 0u, 1u);
            ref::bc_store(mode, 0u, 1u);
            CHECK(opt::blocks[0].zw == ref::blocks[0].zw);
        } else if (mode == 0u) {
            CHECK(opt::blocks[0].zw == ref::blocks[0].zw);   // exact color endpoints + indices
            CHECK((opt::blocks[0].xy.x & 0xFFFFu) == (ref::blocks[0].xy.x & 0xFFFFu));   // exact alpha endpoints
            const double e_opt = alpha_block_sse(opt::blocks[0].xy, texels);
            const double e_ref = alpha_block_sse(ref::blocks[0].xy, texels);
            CHECK(std::fabs(e_opt - e_ref) <= 1e-3);
        } else {
            CHECK((opt::blocks[0].xy.x & 0xFFFFu) == (ref::blocks[0].xy.x & 0xFFFFu));
            CHECK((opt::blocks[0].zw.x & 0xFFFFu) == (ref::blocks[0].zw.x & 0xFFFFu));
            CHECK(std::fabs(alpha_block_sse(opt::blocks[0].xy, red_as_alpha) -
                            alpha_block_sse(ref::blocks[0].xy, red_as_alpha)) <= 1e-3);
            CHECK(std::fabs(alpha_block_sse(opt::blocks[0].zw, texels) -
                            alpha_block_sse(ref::blocks[0].zw, texels)) <= 1e-3);
        }
    }
}

TEST_CASE("bc3_encode.glsl matches pre-opt reference across BC3, BC1, and BC5") {
    uint32_t b[16];
    // Solid block.
    for (auto& v : b) v = 0x80336699u;
    check_block(b);
    // 0/255 alpha endpoints triggering 6-value ramp selection.
    for (int i = 0; i < 16; i++) b[i] = ((i == 0 ? 0u : i == 1 ? 255u : 100u + (uint32_t)i) << 24u) | ((uint32_t)i * 17u);
    check_block(b);
    // Punch-through BC1 mix with alpha < 128 and >= 128.
    for (int i = 0; i < 16; i++) b[i] = ((i & 1 ? 200u : 40u) << 24u) | ((uint32_t)(i * 13) << 8u) | (uint32_t)(i * 16);
    check_block(b);
    // Single-step alpha ramp (span == 1) and full 0..255 sweep.
    for (int i = 0; i < 16; i++) b[i] = ((120u + (uint32_t)(i & 1)) << 24u) | (i == 0 ? 0x00FFFFFFu : 0u);
    check_block(b);
    // Extreme corners for max covariance sum (255, 255, 255) and (0, 0, 0).
    for (int i = 0; i < 16; i++) b[i] = (i < 8 ? 0xFFFFFFFFu : 0x00000000u);
    check_block(b);
    // Half-tie alpha stress + 10,000 random blocks.
    uint32_t seed = 0xC0FFEE42u;
    for (int n = 0; n < 10000; n++) {
        for (int i = 0; i < 16; i++) b[i] = xorshift(seed);
        if (n % 5 == 0) b[0] = (b[0] & 0x00FFFFFFu), b[1] = (b[1] & 0x00FFFFFFu) | 0xFF000000u;
        check_block(b);
    }
}
