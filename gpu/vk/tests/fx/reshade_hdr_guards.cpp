// LongshotColor.fxh linear HDR grading helpers (BUFFER_COLOR_SPACE == 2) compiled directly as C++:
// mixed NaN, infinity and finite channels are sanitized before grading and peak restoration,
// both pow() bases stay strictly above their branch thresholds even on inactive lerp() branches,
// finite HDR highlights and negative wide-gamut channels round-trip through peak restoration,
// and non-HDR color spaces pass through unchanged.
#include "check.h"
#include <algorithm>
#include <cmath>
#include <limits>

namespace {

constexpr float kNan = std::numeric_limits<float>::quiet_NaN();
constexpr float kInf = std::numeric_limits<float>::infinity();
constexpr float kHalfMax = 65504.0f;
constexpr float kEncodeThreshold = 0.0031308f;
constexpr float kDecodeThreshold = 0.04045f;
constexpr float kDecodeBaseMin = (kDecodeThreshold + 0.055f) / 1.055f;

struct bool3 {
    bool r, g, b;
};

struct float3 {
    float r, g, b;
    constexpr float3() : r(0.0f), g(0.0f), b(0.0f) {}
    constexpr explicit float3(float v) : r(v), g(v), b(v) {}
    constexpr float3(float x, float y, float z) : r(x), g(y), b(z) {}
};

inline float3 operator+(float3 a, float3 b) { return {a.r + b.r, a.g + b.g, a.b + b.b}; }
inline float3 operator+(float3 a, float b) { return {a.r + b, a.g + b, a.b + b}; }
inline float3 operator-(float3 a, float3 b) { return {a.r - b.r, a.g - b.g, a.b - b.b}; }
inline float3 operator-(float3 a, float b) { return {a.r - b, a.g - b, a.b - b}; }
inline float3 operator*(float3 a, float3 b) { return {a.r * b.r, a.g * b.g, a.b * b.b}; }
inline float3 operator*(float3 a, float b) { return {a.r * b, a.g * b, a.b * b}; }
inline float3 operator*(float a, float3 b) { return {a * b.r, a * b.g, a * b.b}; }
inline float3 operator/(float3 a, float b) { return {a.r / b, a.g / b, a.b / b}; }

// Propagate NaN strictly: SPIR-V GLSLstd450FMin/FMax leave NaN operands undefined.
inline float min(float a, float b) { return (std::isnan(a) || std::isnan(b)) ? kNan : (a < b ? a : b); }
inline float max(float a, float b) { return (std::isnan(a) || std::isnan(b)) ? kNan : (a > b ? a : b); }
inline float3 min(float3 a, float b) { return {min(a.r, b), min(a.g, b), min(a.b, b)}; }
inline float3 max(float3 a, float b) { return {max(a.r, b), max(a.g, b), max(a.b, b)}; }
[[maybe_unused]] inline float3 clamp(float3 x, float lo, float hi) { return min(max(x, lo), hi); }
[[maybe_unused]] inline bool3 isnan(float3 v) { return {std::isnan(v.r), std::isnan(v.g), std::isnan(v.b)}; }
[[maybe_unused]] inline float3 select(bool3 cond, float3 t, float3 f) {
    return {cond.r ? t.r : f.r, cond.g ? t.g : f.g, cond.b ? t.b : f.b};
}
inline float3 step(float edge, float3 x) {
    const auto s = [edge](float v) { return std::isnan(v) ? kNan : (v >= edge ? 1.0f : 0.0f); };
    return {s(x.r), s(x.g), s(x.b)};
}
inline float3 lerp(float3 a, float3 b, float3 t) { return a + t * (b - a); }

struct PowLog {
    int calls = 0;
    float min_base = kInf;
    bool saw_non_finite = false;
    bool saw_non_positive = false;

    void reset() { *this = {}; }
    void record(float base, float exp) {
        ++calls;
        if (!std::isfinite(base) || !std::isfinite(exp)) {
            saw_non_finite = true;
            return;
        }
        if (base <= 0.0f) saw_non_positive = true;
        min_base = std::min(min_base, base);
    }
};

PowLog pow_log;

inline float3 pow(float3 base, float exp) {
    pow_log.record(base.r, exp);
    pow_log.record(base.g, exp);
    pow_log.record(base.b, exp);
    return {std::pow(base.r, exp), std::pow(base.g, exp), std::pow(base.b, exp)};
}

inline bool all_finite(float3 v) { return std::isfinite(v.r) && std::isfinite(v.g) && std::isfinite(v.b); }

inline bool approx(float a, float b, float tol = 1e-5f) {
    return std::isfinite(a) && std::isfinite(b) && std::fabs(a - b) <= tol * std::max(1.0f, std::fabs(b));
}

inline bool approx3(float3 a, float3 b, float tol = 1e-5f) {
    return approx(a.r, b.r, tol) && approx(a.g, b.g, tol) && approx(a.b, b.b, tol);
}

namespace fx_hdr {
#define BUFFER_COLOR_SPACE 2
#include "cut/reshade_hdr_color.inc"
#undef BUFFER_COLOR_SPACE
}  // namespace fx_hdr

namespace fx_sdr {
#define BUFFER_COLOR_SPACE 0
#if defined(__GNUC__) || defined(__clang__)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-parameter"
#endif
#include "cut/reshade_hdr_color.inc"
#if defined(__GNUC__) || defined(__clang__)
#pragma GCC diagnostic pop
#endif
#undef BUFFER_COLOR_SPACE
}  // namespace fx_sdr

void check_pow_bound(float expected_min) {
    CHECK(pow_log.calls == 3);
    CHECK_FALSE(pow_log.saw_non_finite);
    CHECK_FALSE(pow_log.saw_non_positive);
    CHECK(pow_log.min_base >= expected_min - 1e-7f);
}

}  // namespace

TEST_CASE("GradeInput sanitizes mixed NaN, infinity, and finite channels") {
    struct Case {
        float3 in;
        float3 expected;
    };
    const Case cases[] = {
        {{kNan, kInf, 0.5f}, {0.0f, 1.0f, (0.5f / kHalfMax) * 12.92f}},
        {{-kInf, kNan, 2.0f}, {0.0f, 0.0f, 1.0f}},
        {{kInf, -kInf, kNan}, {1.0f, 0.0f, 0.0f}},
        {{kNan, kNan, kNan}, {0.0f, 0.0f, 0.0f}},
        {{100000.0f, -100000.0f, 0.0f}, {1.0f, 0.0f, 0.0f}},
        {{kInf, 0.0f, kHalfMax}, {1.0f, 0.0f, 1.0f}},
        {{-0.25f, kNan, 0.5f}, {0.0f, 0.0f, 1.055f * std::pow(0.5f, 1.0f / 2.4f) - 0.055f}},
    };
    for (const auto& c : cases) {
        pow_log.reset();
        const float3 out = fx_hdr::GradeInput(c.in);
        CHECK(all_finite(out));
        check_pow_bound(kEncodeThreshold);
        CHECK(approx3(out, c.expected));
    }
}

TEST_CASE("GradeOutput sanitizes mixed NaN, infinity, and finite channels and restores clamped peak") {
    const float3 graded_half = {0.5f, 0.5f, 0.5f};
    const float decoded_half = std::pow((0.5f + 0.055f) / 1.055f, 2.4f);

    // Non-finite graded channels with finite HDR original (peak = 4.0)
    pow_log.reset();
    const float3 out_graded_mixed = fx_hdr::GradeOutput({kNan, 0.5f, -kInf}, {4.0f, 1.0f, 0.5f});
    CHECK(all_finite(out_graded_mixed));
    check_pow_bound(kDecodeBaseMin);
    CHECK(approx(out_graded_mixed.r, 0.0f));
    CHECK(approx(out_graded_mixed.g, decoded_half * 4.0f));
    CHECK(approx(out_graded_mixed.b, (-kHalfMax / 12.92f) * 4.0f));

    // +Inf in graded clamps to 65504.0 rather than staying +Inf (finite in FP32)
    pow_log.reset();
    const float3 out_graded_posinf = fx_hdr::GradeOutput({kInf, 0.5f, 0.0f}, {1.0f, 1.0f, 1.0f});
    CHECK(all_finite(out_graded_posinf));
    check_pow_bound(kDecodeBaseMin);
    pow_log.reset();
    const float3 out_graded_clamped = fx_hdr::GradeOutput({kHalfMax, 0.5f, 0.0f}, {1.0f, 1.0f, 1.0f});
    check_pow_bound(kDecodeBaseMin);
    CHECK(approx3(out_graded_posinf, out_graded_clamped));

    // Mixed non-finite original channels: NaN -> 0, +Inf -> 65504 (peak), -Inf -> -65504 (negative offset)
    pow_log.reset();
    const float3 out_orig_posinf = fx_hdr::GradeOutput(graded_half, {kInf, 1.0f, kNan});
    CHECK(all_finite(out_orig_posinf));
    check_pow_bound(kDecodeBaseMin);
    CHECK(approx3(out_orig_posinf, float3(decoded_half * kHalfMax)));

    pow_log.reset();
    const float3 out_orig_neginf = fx_hdr::GradeOutput({0.0f, 0.5f, kNan}, {-kInf, 4.0f, kNan});
    CHECK(all_finite(out_orig_neginf));
    check_pow_bound(kDecodeBaseMin);
    CHECK(approx(out_orig_neginf.r, -kHalfMax));
    CHECK(approx(out_orig_neginf.g, decoded_half * 4.0f));
    CHECK(approx(out_orig_neginf.b, 0.0f));

    // Out-of-range finite original (> 65504 and < -65504) clamps to +/-65504
    pow_log.reset();
    const float3 out_orig_oob = fx_hdr::GradeOutput({1.0f, 0.0f, 0.5f}, {100000.0f, -100000.0f, 1.0f});
    CHECK(all_finite(out_orig_oob));
    check_pow_bound(kDecodeBaseMin);
    CHECK(approx(out_orig_oob.r, kHalfMax));
    CHECK(approx(out_orig_oob.g, -kHalfMax));
    CHECK(approx(out_orig_oob.b, decoded_half * kHalfMax));
}

TEST_CASE("both pow bases stay bounded below their thresholds") {
    const float3 input_samples[] = {
        {0.0f, 0.0f, 0.0f},
        {-10.0f, -0.001f, 0.001f},
        {0.0f, 0.0031307f, 0.0031308f},
        {-kInf, kNan, 0.0005f},
    };
    for (const auto& s : input_samples) {
        pow_log.reset();
        const float3 out = fx_hdr::GradeInput(s);
        CHECK(all_finite(out));
        check_pow_bound(kEncodeThreshold);
    }

    const float3 output_samples[] = {
        {0.0f, 0.0f, 0.0f},
        {-1.0f, -0.055f, 0.04f},
        {-0.06f, 0.04044f, 0.04045f},
        {-kInf, kNan, 0.01f},
    };
    for (const auto& g : output_samples) {
        pow_log.reset();
        const float3 out = fx_hdr::GradeOutput(g, {1.0f, 2.0f, 0.5f});
        CHECK(all_finite(out));
        check_pow_bound(kDecodeBaseMin);
    }
}

TEST_CASE("finite HDR highlights and negative wide-gamut channels restore peak") {
    const float3 samples[] = {
        {0.0f, 0.0f, 0.0f},
        {0.001f, 0.0031308f, 0.004f},
        {0.18f, 0.5f, 1.0f},
        {4.0f, 1.0f, 0.5f},
        {100.0f, 2.5f, 0.01f},
        {-0.25f, 0.5f, 0.1f},
        {-1.5f, 8.0f, 2.0f},
        {kHalfMax, 1000.0f, 1.0f},
    };
    for (const auto& orig : samples) {
        pow_log.reset();
        const float3 enc = fx_hdr::GradeInput(orig);
        CHECK(all_finite(enc));
        check_pow_bound(kEncodeThreshold);
        CHECK(enc.r >= 0.0f);
        CHECK(enc.g >= 0.0f);
        CHECK(enc.b >= 0.0f);
        CHECK(enc.r <= 1.00001f);
        CHECK(enc.g <= 1.00001f);
        CHECK(enc.b <= 1.00001f);

        pow_log.reset();
        const float3 restored = fx_hdr::GradeOutput(enc, orig);
        CHECK(all_finite(restored));
        check_pow_bound(kDecodeBaseMin);
        CHECK(approx3(restored, orig, 1e-4f));
    }
}

TEST_CASE("non-HDR color spaces pass through unchanged") {
    const float3 sample = {0.25f, 1.5f, -0.5f};
    CHECK(approx3(fx_sdr::GradeInput(sample), sample));
    CHECK(approx3(fx_sdr::GradeOutput(sample, {4.0f, 4.0f, 4.0f}), sample));
}
