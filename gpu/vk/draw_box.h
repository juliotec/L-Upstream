// Where a rigid model's draw lands on its targets: a box of pixels that holds every pixel it can write, from the bounds of its
// vertices and the matrices of its vertex program. Two draws whose boxes do not meet touch no pixel in common, so one that reads the
// depth under itself needs no barrier after the other (vk_draw.cpp draw_hazards). For filled triangles alone (vk_draw.cpp draw_box_of asks),
// and it errs to a larger box: a corner that is no finite number, a model through the camera's plane or a viewport upside down gives
// the whole target.
#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

#include "draw_shape.h"

namespace lsvk::draw_box {

struct Bounds { float lo[3] = {INFINITY, INFINITY, INFINITY}, hi[3] = {-INFINITY, -INFINITY, -INFINITY}; };
struct Rect { int32_t x0 = 0, y0 = 0, x1 = 0, y1 = 0; };   // (x1 and y1 past the end; none: x1 <= x0 or y1 <= y0)

inline bool empty(const Rect& r) { return r.x1 <= r.x0 || r.y1 <= r.y0; }
inline bool meet(const Rect& a, const Rect& b) {
    return !empty(a) && !empty(b) && a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
}
/// A 16-bit float (the infinities and NaN as such: add refuses them)
inline float half_float(uint16_t h) {
    const int e = h >> 10 & 31, m = h & 1023;
    const float v = e == 31 ? (m ? NAN : INFINITY) : e ? std::ldexp((float)(m + 1024), e - 25) : std::ldexp((float)m, -24);
    return h & 0x8000 ? -v : v;
}
/// False: a coordinate that is no finite number (the model has no bounds)
inline bool add(Bounds& b, const float p[3]) {
    for (int i = 0; i < 3; i++) {
        if (!std::isfinite(p[i])) return false;
        b.lo[i] = std::min(b.lo[i], p[i]), b.hi[i] = std::max(b.hi[i], p[i]);
    }
    return true;
}

/// A value the vertex program works out as x * v[0] + y * v[1] + z * v[2] + v[3] of its attribute, and the same sum of its terms by
/// their size, which is what the GPU's roundings are measured by
struct Affine { double v[4]{}, size[4]{}; };
/// gl_Position by its program's steps (draw_shape.h), with the constant buffers' words as the draw has them: word(bank, n)
template <class Word>
bool place(const draw_shape::Position& p, std::vector<Affine>& steps, Affine out[4], Word word) {
    using Node = draw_shape::Node;
    steps.assign(p.nodes.size(), {});
    for (size_t i = 0; i < steps.size(); i++) {
        const Node& n = p.nodes[i];
        Affine& r = steps[i];
        if (n.op == Node::Const || n.op == Node::Bank) {
            r.v[3] = n.op == Node::Const ? n.value : word(n.a, n.b), r.size[3] = std::fabs(r.v[3]);
        } else if (n.op == Node::Attribute) {
            if (n.b < 3) r.v[n.b] = r.size[n.b] = 1;
        } else if (n.op == Node::Add) {
            const Affine &a = steps[n.a], &b = steps[n.b];
            for (int k = 0; k < 4; k++) r.v[k] = a.v[k] + b.v[k], r.size[k] = a.size[k] + b.size[k];
        } else if (n.op == Node::Mul) {   // (one of the two has nothing of the attribute: Reader::position)
            const bool swap = p.nodes[n.a].varies;
            const Affine &c = steps[swap ? n.b : n.a], &x = steps[swap ? n.a : n.b];
            for (int k = 0; k < 4; k++) r.v[k] = c.v[3] * x.v[k], r.size[k] = c.size[3] * x.size[k];
        }
    }
    for (int k = 0; k < 4; k++) {
        // (each step rounds once, by 2^-24 of the size of what it holds at most; twice that, and the attribute's own)
        const double ulp = 2.0 * (p.nodes[p.out[k]].depth + 4) / 16777216.0;
        out[k] = steps[p.out[k]];
        for (double& e : out[k].size) e *= ulp;
        for (int i = 0; i < 4; i++)
            if (!std::isfinite(out[k].v[i]) || !std::isfinite(out[k].size[i])) return false;
    }
    return true;
}
struct Port { float x, y, w, h; };   // (row 0 the picture's top; the clip space's +y is up)

/// One corner in clip space, and how far the GPU's floats can be from it
struct Corner { double v[4], err[4]; };
inline Corner corner_of(const Affine m[4], const double p[3]) {
    Corner c;
    for (int i = 0; i < 4; i++) {
        c.v[i] = m[i].v[0] * p[0] + m[i].v[1] * p[1] + m[i].v[2] * p[2] + m[i].v[3];
        c.err[i] = m[i].size[0] * std::fabs(p[0]) + m[i].size[1] * std::fabs(p[1]) + m[i].size[2] * std::fabs(p[2]) + m[i].size[3];
    }
    return c;
}

/// The pixels of `within` a model of those bounds can touch. near_clips: the GPU cuts what is before the near plane (no depth
/// clamp), so only what is behind it counts
inline Rect of(const Affine m[4], const Bounds& b, const Port& port, const Rect& within, bool near_clips) {
    if (empty(within)) return {};
    if (!(port.w > 0) || !(port.h > 0)) return within;   // (a viewport upside down)
    for (int i = 0; i < 3; i++)
        if (!(b.lo[i] <= b.hi[i])) return within;
    Corner c[8];
    for (int i = 0; i < 8; i++) {
        const double p[3] = {i & 1 ? b.hi[0] : b.lo[0], i & 2 ? b.hi[1] : b.lo[1], i & 4 ? b.hi[2] : b.lo[2]};
        c[i] = corner_of(m, p);
        for (int k = 0; k < 4; k++)
            if (!std::isfinite(c[i].v[k]) || !std::isfinite(c[i].err[k])) return within;
    }
    double x0 = INFINITY, y0 = INFINITY, x1 = -INFINITY, y1 = -INFINITY;
    bool whole = false;
    const auto take = [&](const double v[4], const double err[4]) {
        const double w = v[3] - err[3];
        if (!(w > 0)) { whole = true; return; }
        const double x = v[0] / v[3], y = v[1] / v[3];
        const double ex = (err[0] + std::fabs(x) * err[3]) / w, ey = (err[1] + std::fabs(y) * err[3]) / w;
        x0 = std::min(x0, x - ex), x1 = std::max(x1, x + ex), y0 = std::min(y0, y - ey), y1 = std::max(y1, y + ey);
    };
    // (the near plane, z = 0, a rounding before it: what is kept is a convex solid, and its corners
    // are the box's kept ones and the cuts of its edges)
    double d[8];
    for (int i = 0; i < 8; i++) d[i] = near_clips ? c[i].v[2] + c[i].err[2] : 1.0;
    for (int i = 0; i < 8 && !whole; i++) {
        if (d[i] >= 0) take(c[i].v, c[i].err);
        for (int axis = 1; axis < 8 && !whole; axis <<= 1) {
            const int j = i | axis;
            if (j == i || (d[i] >= 0) == (d[j] >= 0)) continue;
            const double t = d[i] / (d[i] - d[j]);
            double v[4], err[4];
            for (int k = 0; k < 4; k++)
                v[k] = c[i].v[k] + t * (c[j].v[k] - c[i].v[k]), err[k] = std::max(c[i].err[k], c[j].err[k]);
            take(v, err);
        }
    }
    if (whole) return within;
    if (!(x0 <= x1)) return {};   // (all of it before the near plane)
    // (a pixel and more on each side: the rasterizer's snapping of a corner to its grid)
    const double left = port.x + (x0 + 1) * 0.5 * port.w - 2, right = port.x + (x1 + 1) * 0.5 * port.w + 2;
    const double top = port.y + (1 - y1) * 0.5 * port.h - 2, bottom = port.y + (1 - y0) * 0.5 * port.h + 2;
    if (!std::isfinite(left) || !std::isfinite(right) || !std::isfinite(top) || !std::isfinite(bottom)) return within;
    Rect r;
    r.x0 = (int32_t)std::clamp(std::floor(left), (double)within.x0, (double)within.x1);
    r.x1 = (int32_t)std::clamp(std::ceil(right), (double)within.x0, (double)within.x1);
    r.y0 = (int32_t)std::clamp(std::floor(top), (double)within.y0, (double)within.y1);
    r.y1 = (int32_t)std::clamp(std::ceil(bottom), (double)within.y0, (double)within.y1);
    return r;
}

/// The 16 x 16 blocks of pixels a draw in the box touches, with the pixel around it that a linear filter can read: GPUs keep a depth target compressed by small blocks (8 x 8 on AMD), so two draws in
/// one block are not apart in its memory though no pixel is in both
inline Rect blocks(Rect r) {
    if (empty(r)) return {};
    return {(r.x0 - 1) & ~15, (r.y0 - 1) & ~15, (r.x1 + 16) & ~15, (r.y1 + 16) & ~15};
}

/// The boxes of an open pass's draws that sample and write its depth. One more than it holds: false, and the pass ends as before
struct Seen {
    static constexpr int kMost = 128;
    Rect r[kMost];
    int n = 0;
    bool loose = false;   // (a draw or a clear of the pass touched the depth with no box known)
    void clear() { n = 0, loose = false; }
    bool free(const Rect& box) const {
        if (loose || n == kMost) return false;
        for (int i = 0; i < n; i++)
            if (meet(r[i], box)) return false;
        return true;
    }
    void add(const Rect& box) {
        if (empty(box)) return;
        if (n < kMost) r[n++] = box;
        else loose = true;
    }
};

}   // namespace lsvk::draw_box
