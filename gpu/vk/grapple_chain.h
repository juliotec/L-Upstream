// (longshot) Additional links for an extended grapple. The gap between two
// groups of joints comes from game-core/src/pose/chain.rs in this draw's
// animation. The hook head has its own draw. Only the chain repeats.
#pragma once

#include <algorithm>
#include <array>
#include <cmath>

namespace grapple_chain {

// The two tools use one rig. Its skin palette has the anchor (slot 0), the
// chain ordered from hand to hook (1..60) and the head's five other matrices.
// The chain's rest positions run down -Z. A whole span is an even number of
// interlocked links, so the next one starts in the right orientation.
constexpr unsigned kJoints = 60;
constexpr unsigned kMiddle = kJoints / 2;
constexpr unsigned kMatrices = kJoints + 6;
constexpr float kLength = 23.0f;
constexpr float kStep = kLength / kJoints;
// The last rings thin out at lower detail levels. Two alternating pairs
// interlock across the seam even when one pair has been simplified away.
constexpr float kOverlap = 4.f * kLength / 384;
constexpr float kAdvance = kLength - kOverlap;

using Vec = std::array<float, 3>;
using Matrix = std::array<float, 12>;
using Pose = std::array<Matrix, kMatrices>;
static_assert(sizeof(Pose) == 48 * kMatrices);

inline Vec difference(Vec a, Vec b) { return {a[0] - b[0], a[1] - b[1], a[2] - b[2]}; }
inline Vec times(Vec a, float b) { return {a[0] * b, a[1] * b, a[2] * b}; }
inline float dot(Vec a, Vec b) { return a[0]*b[0] + a[1]*b[1] + a[2]*b[2]; }
inline Vec column(const Matrix& m, unsigned i) { return {m[i], m[i+4], m[i+8]}; }
inline bool close(Vec a, Vec b, float e) {
    const auto d = difference(a, b);
    return dot(d, d) <= e*e;
}

inline Vec joint(const Matrix& m, float rest) {
    return difference(column(m, 3), times(column(m, 2), rest));
}

struct Run {
    Vec head, axis;
    float extra;
    unsigned copies, folded;
};

// In the skinning palette, equally spaced joints undo their rest translations.
// Only two straight sections separated by an outward step need more links.
// Reject the usual inward fold, non-rigid poses and unrelated palettes. Bound
// the command stream even on bad input, independently of the range setting.
inline Run plan(const Pose& p) {
    const auto& center = p[kMiddle+1];
    const Vec axis = times(column(center, 2), -1.f);
    const Vec jump = difference(column(p[kMiddle], 3), column(center, 3));
    const float extra = dot(axis, jump);
    if (!(extra > .01f && extra <= 128.f*kLength && std::abs(dot(axis, axis)-1.f) < .001f) ||
        !close(jump, times(axis, extra), .05f)) return {};
    unsigned folded = 0;
    for (unsigned i = 1; i <= kJoints; ++i) {
        const auto& m = p[i];
        const auto z = column(m, 2);
        if (!(std::abs(dot(z, z)-1.f) < .002f)) return {};
        for (unsigned j = 0; j < 2; ++j) {
            const Vec v = column(m, j);
            if (!(std::abs(dot(v, v)-1.f) < .002f && std::abs(dot(v, z)) < .01f)) return {};
        }
        // On the return the game starts folding at the grip before the
        // middle is closed. Accept just that short, contiguous folded end.
        if (!close(z, column(center, 2), .01f)) {
            if (i != folded+1 || i > 8) return {};
            folded = i;
        } else {
            // Allow the small lead or lag of a moving hand during a pull.
            const auto& half = p[i <= kMiddle ? kMiddle : kMiddle+1];
            if (!close(column(m, 3), column(half, 3), 2*kStep)) return {};
        }
    }
    // Joint centres drift a little as the shot reverses. Take the two endpoints
    // once for the whole line. The first joint is one step from the hook.
    // The last sits at the hand.
    const Vec head = joint(p[kJoints], kStep);
    const Vec delta = difference(joint(p[1], kLength), head);
    const float span = std::sqrt(dot(delta, delta));
    const float more = span - (kLength - kStep);
    if (!(span > 0 && std::abs(more - extra) < (folded+2)*kStep) ||
        !close(delta, times(axis, span), kStep)) return {};
    // Do not submit a completely folded extra span for sub-millimetre roundoff.
    const auto repeats = (unsigned)std::ceil(std::max(0.f, more - .0005f) / kAdvance);
    return {head, times(delta, 1.f/span), more, 1u + repeats, folded};
}

// A moving hand can change the line's angle a little. Rotate the joint onto
// that line, keeping its roll and unit scale. For a side vector v perpendicular
// to z, the shortest rotation from z to target subtracts
// (z + target) * dot(v, target) / (1 + dot(z, target)).
inline void align_joint(Matrix& m, Vec target) {
    const Vec z = column(m, 2);
    if (close(z, target, .00001f)) return;
    const float d = 1.f + dot(z, target);   // (plan admitted only forward-facing joints)
    const float x = dot(column(m, 0), target) / d;
    const float y = dot(column(m, 1), target) / d;
    for (unsigned j = 0; j < 3; ++j) {
        m[4*j] -= (z[j] + target[j])*x;
        m[4*j+1] -= (z[j] + target[j])*y;
        m[4*j+2] = target[j];
    }
}

// Close the middle of the pose, then repeat whole runs along the same axis.
// At the grip, bring the remaining joints together as the native return does.
// Each draw reuses the game's geometry, UVs and lighting, without scaling links.
inline void section(const Pose& p, const Run& run, unsigned index, Pose& out) {
    out = p;
    const float start = float(index) * kAdvance;
    const Vec z = times(run.axis, -1.f);
    for (unsigned i = 1; i <= run.folded; ++i) out[i] = p[run.folded+1];
    if (index) out[0] = p[kJoints];   // (only the first anchor follows the hook head)
    for (unsigned i = index ? 0 : 1; i <= kJoints; ++i) {
        const float rest = i ? (kJoints + 1 - i) * kStep : 0.f;
        const float travel = std::min(start + rest, kLength + run.extra) - kStep;
        align_joint(out[i], z);
        for (unsigned j = 0; j < 3; ++j)
            out[i][4*j+3] = run.head[j] + run.axis[j]*travel + out[i][4*j+2]*rest;
    }
}

} // namespace grapple_chain
