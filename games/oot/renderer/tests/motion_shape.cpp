// Where a blade's corners are (shaders/motion_shape.glsl, run as C++ as it is): made twice for the grass's motion, with this
// frame's direction and with the frame before's.
#include "check.h"
#include "motion_glsl.h"
#include <cmath>
#include <vector>

using turf_glsl::TurfCorner;
using turf_glsl::TurfFrame;
using turf_glsl::vec3;

static float dist(vec3 a, vec3 b) { return std::sqrt(turf_glsl::dot(a - b, a - b)); }
static bool all_finite(vec3 a) { return std::isfinite(a.x) && std::isfinite(a.y) && std::isfinite(a.z); }

// A blade 5 units from the grass block's origin, where its fade has not begun (100 / 25 is over the fade's 1 + 1), and
// one 20 units from it, where the fade is done (100 / 400 is under 1)
static TurfFrame frame_at(vec3 root, float away) {
    TurfFrame f;
    f.eye = root + vec3(3.0f, 2.0f, 5.0f);
    f.origin = root + vec3(away, 0.0f, 0.0f);
    f.shape = vec3(0.01f, 100.0f, 1.0f);
    f.unfaded = false;
    return f;
}
static const vec3 kRoot(120.0f, 4.0f, -60.0f), kLean(0.3f, 1.0f, 0.4f);
static const float kLen = 0.6f;

TEST_CASE("a blade's spine is three thirds of its length along its direction, bent over by its weight") {
    using namespace turf_glsl;
    const TurfFrame f = frame_at(kRoot, 5.0f);
    const vec3 n1 = turf_lean(kLean, 0.116241902f), n3 = turf_lean(kLean, 0.36024189f), n5 = turf_lean(kLean, 0.604241908f);
    const vec3 spine = kRoot + (n1 + n3 + n5) * (kLen / 3.0f);
    const TurfCorner tip = turf_blade(2u, kRoot, kLen, kLean, f);
    CHECK(all_finite(tip.at));
    CHECK(dist(tip.at, spine) == doctest::Approx(0.001f).epsilon(0.01));   // (the tip stands a millimetre off the spine)
    CHECK(dist(tip.at, kRoot) < kLen + 0.002f);
    CHECK(dist(tip.at, kRoot) > 0.9f * kLen);
    CHECK(n5.y < n3.y);   // (each step leans lower than the one before)
    CHECK(n3.y < n1.y);
    // the ribbon's tip is on the spine itself, and its root is the record's
    const TurfCorner top = turf_ribbon(5u, kRoot, kLen, kLean, f), foot = turf_ribbon(0u, kRoot, kLen, kLean, f);
    CHECK(dist(top.at, spine) < 1e-4f);
    CHECK(dist(foot.at, kRoot) == 0.0f);
}

TEST_CASE("the corners move with the direction, and with nothing else when the frame is the same") {
    using namespace turf_glsl;
    const TurfFrame f = frame_at(kRoot, 5.0f);
    const vec3 pushed = kLean + vec3(0.25f, 0.0f, 0.0f);   // (the wind, or Link's foot: the record's direction, more to +x)
    for (uint type = 0u; type < 2u; type++) {
        CAPTURE(type);
        const uint corners = type == 1u ? 6u : 3u;
        float most = 0.0f;
        for (uint c = 0u; c < corners; c++) {
            const TurfCorner a = type == 1u ? turf_ribbon(c, kRoot, kLen, kLean, f) : turf_blade(c, kRoot, kLen, kLean, f);
            const TurfCorner same = type == 1u ? turf_ribbon(c, kRoot, kLen, kLean, f) : turf_blade(c, kRoot, kLen, kLean, f);
            const TurfCorner b = type == 1u ? turf_ribbon(c, kRoot, kLen, pushed, f) : turf_blade(c, kRoot, kLen, pushed, f);
            REQUIRE(all_finite(a.at));
            REQUIRE(all_finite(b.at));
            CHECK(dist(a.at, same.at) == 0.0f);   // (a blade that did not move has no motion of its own)
            most = std::fmax(most, dist(a.at, b.at));
            CHECK(a.uv.x == b.uv.x);   // (the outline's coordinates are the corner's, not the direction's)
            CHECK(a.uv.y == b.uv.y);
        }
        CHECK(most > 0.02f);   // (the tip went some centimetres)
        const uint tip = corners - 1u;
        const TurfCorner a = type == 1u ? turf_ribbon(tip, kRoot, kLen, kLean, f) : turf_blade(tip, kRoot, kLen, kLean, f);
        const TurfCorner b = type == 1u ? turf_ribbon(tip, kRoot, kLen, pushed, f) : turf_blade(tip, kRoot, kLen, pushed, f);
        CHECK(b.at.x > a.at.x + 0.02f);   // (and to the side it was pushed to)
    }
}

TEST_CASE("the corners are the same shape anywhere: the root, the camera and the origin moved together move them as much") {
    using namespace turf_glsl;
    const vec3 step(-37.5f, 12.0f, 80.25f);
    const TurfFrame f = frame_at(kRoot, 5.0f), g = frame_at(kRoot + step, 5.0f);
    for (uint c = 0u; c < 3u; c++)
        CHECK(dist(turf_blade(c, kRoot + step, kLen, kLean, g).at, turf_blade(c, kRoot, kLen, kLean, f).at + step) < 2e-4f);
    for (uint c = 0u; c < 6u; c++)
        CHECK(dist(turf_ribbon(c, kRoot + step, kLen, kLean, g).at, turf_ribbon(c, kRoot, kLen, kLean, f).at + step) < 2e-4f);
}

TEST_CASE("the fade: a far blade's first step is gone, a far ribbon is a third shorter, the block's flag turns it off") {
    using namespace turf_glsl;
    TurfFrame close_by = frame_at(kRoot, 5.0f), far_off = frame_at(kRoot, 20.0f);
    CHECK(turf_fade(kRoot, close_by) == 0.0f);
    CHECK(turf_fade(kRoot, far_off) == 1.0f);
    const vec3 n1 = turf_lean(kLean, 0.116241902f), n3 = turf_lean(kLean, 0.36024189f), n5 = turf_lean(kLean, 0.604241908f);
    const float s = kLen / 3.0f;
    // the blade: its spine starts at the root, two thirds are left
    CHECK(dist(turf_blade(2u, kRoot, kLen, kLean, far_off).at, kRoot + (n3 + n5) * s) < 0.0015f);
    CHECK(dist(turf_blade(2u, kRoot, kLen, kLean, close_by).at, kRoot + (n1 + n3 + n5) * s) < 0.0015f);
    // the ribbon: every step shorter by 0.334
    CHECK(dist(turf_ribbon(5u, kRoot, kLen, kLean, far_off).at, kRoot + (n1 + n3 + n5) * (s * 0.666f)) < 1e-4f);
    far_off.unfaded = true;
    CHECK(turf_fade(kRoot, far_off) == 0.0f);
    CHECK(dist(turf_ribbon(5u, kRoot, kLen, kLean, far_off).at, kRoot + (n1 + n3 + n5) * s) < 1e-4f);
}

TEST_CASE("the width: 2 cm at least, more with the distance from the origin, the ribbon's pairs across its spine") {
    using namespace turf_glsl;
    TurfFrame f = frame_at(kRoot, 5.0f);
    CHECK(turf_width(kRoot, f) == doctest::Approx(0.025f));   // (5 units x 0.5 x 0.01)
    f.origin = kRoot + vec3(2.0f, 0.0f, 0.0f);
    CHECK(turf_width(kRoot, f) == 0.02f);
    f = frame_at(kRoot, 5.0f);
    f.unfaded = true;
    // (the camera along the blade's direction on the ground: nothing of the pairs' turn to the camera is left)
    const vec3 n1 = turf_lean(kLean, 0.116241902f), n3 = turf_lean(kLean, 0.36024189f);
    const vec2 h3 = turf_level(n3);
    f.eye = kRoot + vec3(h3.x * 6.0f, 1.5f, h3.y * 6.0f);
    const float s = kLen / 3.0f, w = turf_width(kRoot, f);
    const vec3 low_a = turf_ribbon(1u, kRoot, kLen, kLean, f).at, low_b = turf_ribbon(2u, kRoot, kLen, kLean, f).at;
    const vec3 high_a = turf_ribbon(3u, kRoot, kLen, kLean, f).at, high_b = turf_ribbon(4u, kRoot, kLen, kLean, f).at;
    CHECK(dist(low_a, low_b) == doctest::Approx(2.0f * w).epsilon(0.001));
    CHECK(dist(high_a, high_b) == doctest::Approx(1.4f * w).epsilon(0.001));
    CHECK(dist((low_a + low_b) * 0.5f, kRoot + n1 * s) < 1e-4f);
    CHECK(dist((high_a + high_b) * 0.5f, kRoot + (n1 + n3) * s) < 1e-4f);
}

TEST_CASE("the outline's coordinates and the ribbon's four triangles are the game's") {
    using namespace turf_glsl;
    const TurfFrame f = frame_at(kRoot, 5.0f);
    const float blade[3][2] = {{1.0f, 0.8f}, {0.0f, 0.5f}, {0.5f, 0.0f}};
    for (uint c = 0u; c < 3u; c++) {
        const TurfCorner o = turf_blade(c, kRoot, kLen, kLean, f);
        CHECK(o.uv.x == blade[c][0]);
        CHECK(o.uv.y == blade[c][1]);
    }
    const float ribbon[6][2] = {{0.5f, 1.0f}, {0.0f, 0.667f}, {1.0f, 0.667f}, {0.142f, 0.334f}, {0.858f, 0.334f}, {0.5f, 0.0f}};
    for (uint c = 0u; c < 6u; c++) {
        const TurfCorner o = turf_ribbon(c, kRoot, kLen, kLean, f);
        CHECK(o.uv.x == ribbon[c][0]);
        CHECK(o.uv.y == ribbon[c][1]);
    }
    // (root and the low pair; the low pair and the high pair, two triangles; the high pair and the tip)
    const uint want[12] = {0, 1, 2, 1, 3, 4, 1, 4, 2, 3, 5, 4};
    for (uint v = 0u; v < 12u; v++) CHECK(turf_ribbon_corner(v) == want[v]);
}

TEST_CASE("a blade that grew is drawn as long as it was the frame before") {
    using namespace turf_glsl;
    struct { uint type; } pc{0u};
    const TurfFrame now_frame = frame_at(kRoot, 5.0f), then_frame = now_frame;
    const vec3 root = kRoot, lean = kLean, leant = kLean;
    const float len = kLen * 0.6f;
    for (const float len_then : {kLen * 0.3f, len})
        for (pc.type = 0u; pc.type < 2u; pc.type++)
            for (uint vertex = 0u; vertex < (pc.type == 1u ? 12u : 3u); vertex++) {
#include "cut/motion_corners.inc"
                const uint k = turf_ribbon_corner(vertex);
                const TurfCorner want = pc.type == 1u ? turf_ribbon(k, root, len_then, lean, then_frame) : turf_blade(vertex, root, len_then, lean, then_frame);
                CHECK(dist(there.at, want.at) == 0.0f);
                if (len_then == len) CHECK(dist(there.at, here.at) == 0.0f);
            }
}
