// The mods' world layer for each eye (vk_world_layer.cpp eyes_to_draw, compiled as it is), on stand-ins for the eyes' views. A correct
// run: a shape on a point of the scene is in each eye's picture at the pixel where that eye sees the point, and is hidden there by
// what that eye sees in front of it. With one picture for both, one pass with not a bit of its constants changed.
#include "check.h"
#include <cmath>
#include <cstdint>
#include <cstring>
#include <vector>
#include "gpu/vk/stereo_rules.h"
#include "gpu/vk/world_depth.h"
#include "gpu/vk/world_layer.h"

using VkImageView = uint64_t;
namespace lsvk {
constexpr uint32_t kPushBytes = 112;
struct Texture { uint32_t eyes = 1; };
namespace stereo {
struct Apart { float x[2] = {0, 0}; };
Apart places;
bool no_head = false, right_made = true;
int asked = 0;   // (of the eyes, by what is drawn)
Apart apart() { return asked++, places; }
bool drawn_once() { return asked++, no_head; }
VkImageView right_view(VkImageView left) { return asked++, right_made ? left + 0x100 : left; }
}
#include "cut/eye_world_layer.inc"
}  // namespace lsvk
using namespace lsvk;
namespace wl = world_layer;

namespace {
constexpr float kW = 2064, kH = 2208, kP00 = 0.8f, kP11 = 0.75f, kApart = 0.063f;
constexpr VkImageView kPicture = 0x10, kDepth = 0x20, kRight = 0x100;
const float kLens[16] = {kP00, 0, 0.002f, 0, 0, kP11, -0.003f, 0, 0, 0, -1.0001f, -0.2f, 0, 0, -1, 0};   // (its third column: the jitter)

/// The scene's block as the game fills it, its camera at `at` and turned by yaw (radians, to the left)
std::vector<float> scene_block(const float at[3], float yaw) {
    const float c = std::cos(yaw), s = std::sin(yaw);
    const float right[3] = {c, 0, -s}, up[3] = {0, 1, 0}, back[3] = {s, 0, c};
    std::vector<float> b(stereo_rules::kSceneBytes / 4, 0.0f);
    const float* axes[3] = {right, up, back};
    for (int r = 0; r < 3; r++) {
        for (int k = 0; k < 3; k++) b[r * 4 + k] = axes[r][k], b[44 + k * 4 + r] = axes[r][k], b[r * 4 + 3] -= axes[r][k] * at[k];
        b[44 + r * 4 + 3] = at[r];
    }
    for (int r = 0; r < 4; r++)
        for (int k = 0; k < 4; k++)
            for (int i = 0; i < 4; i++) b[12 + r * 4 + k] += kLens[r * 4 + i] * (i < 3 ? b[i * 4 + k] : k == 3 ? 1.0f : 0.0f);
    std::memcpy(&b[28], kLens, sizeof kLens);
    b[72] = 1552, b[73] = 1656;
    return b;
}
/// The world layer's constants for that camera, as world_layer_run fills them
EyeDraw pass_of(const std::vector<float>& block) {
    EyeDraw one{kPicture, kDepth, {}};
    const world_depth::Model m = world_depth::model_of(&block[28]);
    REQUIRE(m.ok);
    std::memcpy(one.pc, &block[12], 64);
    const float rest[11] = {-kLens[2], -kLens[6], kW, kH, kLens[0], kLens[5], (float)m.a, (float)m.b, 1552, 1656, kH / 1080};
    std::memcpy(one.pc + 16, rest, sizeof rest);
    return one;
}
struct Seen {
    float x, y, away;   // (the picture's pixel, from its left and bottom; metres along the view)
};
/// Where a pass draws a point, as shaders/world.vert does
Seen drawn_at(const EyeDraw& e, const float p[3]) {
    const wl::V4 c = wl::project(e.pc, p, e.pc + 16);
    return {(c.x / c.w + 1) * 0.5f * kW, (c.y / c.w + 1) * 0.5f * kH, c.w};
}
struct Fresh {
    const float at[3] = {0, 0, 0};
    Texture picture{2};
    EyeDraw out[2]{};
    Fresh() { stereo::places = {{-kApart / 2, kApart / 2}}, stereo::no_head = false, stereo::right_made = true, stereo::asked = 0; }
};
}  // namespace

TEST_CASE("a shape is in each eye's picture at the pixel where that eye sees its point") {
    Fresh f;
    const EyeDraw one = pass_of(scene_block(f.at, 0));
    REQUIRE(eyes_to_draw(&f.picture, one, f.out) == 2);
    for (const float away : {0.5f, 2.0f, 10.0f, 60.0f}) {
        const float point[3] = {0.1f, 0.2f, -away};
        for (int eye = 0; eye < 2; eye++) {
            const float ex = eye ? kApart / 2 : -kApart / 2;
            const float x = (kP00 * (0.1f - ex) / away + 1) * 0.5f * kW, y = (kP11 * 0.2f / away + 1) * 0.5f * kH;
            const Seen seen = drawn_at(f.out[eye], point);
            INFO((eye ? "the right eye" : "the left eye"), ", a point ", away, " m away");
            CHECK_MESSAGE(std::fabs(seen.x - x) < 0.01f, "across: expected pixel ", x, ", seen ", seen.x);
            CHECK_MESSAGE(std::fabs(seen.y - y) < 0.01f, "up: expected pixel ", y, ", seen ", seen.y);
            CHECK_MESSAGE(std::fabs(seen.away - away) < 1e-4f, "its distance: expected ", away, ", seen ", seen.away);
        }
    }
}
TEST_CASE("each eye's camera is the one the scene is drawn with, to the bit") {
    Fresh f;
    const float at[3] = {3, 1.5f, -7};
    for (const float yaw : {0.0f, 0.7f, -2.5f}) {
        const std::vector<float> block = scene_block(at, yaw);
        stereo_rules::Scene scene;
        REQUIRE(stereo_rules::scene_of(block.data(), block.size(), scene));
        const stereo_rules::Places places = places_of(stereo_rules::Kind::scene, block.data(), block.size(), scene);
        REQUIRE(eyes_to_draw(&f.picture, pass_of(block), f.out) == 2);
        for (int eye = 0; eye < 2; eye++) {
            std::vector<float> eyes_own = block;
            stereo_rules::move(places, eyes_own.data(), eyes_own.size(), stereo::places.x[eye], kP00);
            int others = 0;
            for (int i = 0; i < 16; i++) others += f.out[eye].pc[i] != eyes_own[12 + i];
            CHECK_MESSAGE(others == 0, (eye ? "the right eye" : "the left eye"), ", turned ", yaw, ": expected 0 numbers other than the scene's, seen ", others);
        }
    }
}
TEST_CASE("a shape is hidden in an eye by what that eye sees in front of it") {
    // A pillar 5 m away, its right edge straight ahead, and a mark 10 m away, 1 cm to the right. The left eye sees the pillar's edge in
    // front of the mark, and the right eye sees past it
    Fresh f;
    const EyeDraw one = pass_of(scene_block(f.at, 0));
    REQUIRE(eyes_to_draw(&f.picture, one, f.out) == 2);
    const float mark[3] = {0.01f, 0, -10}, scene_w = one.pc[24];
    const world_depth::Model m = world_depth::model_of(kLens);
    // (what the scene's depth has in a texel, in the left eye's layer and in the right's: the pillar, or a wall at 50 m)
    const auto depth = [&](VkImageView view, int texel) {
        const float ex = view == kDepth ? -kApart / 2 : view == kDepth + kRight ? kApart / 2 : NAN;
        REQUIRE_MESSAGE(!std::isnan(ex), "the depth read is an eye's");
        const float edge = (kP00 * (0 - ex) / 5 + 1) * 0.5f * scene_w;   // (where that eye has the pillar's edge)
        return (float)world_depth::device_depth(m, (float)texel + 0.5f < edge ? 5 : 50);
    };
    for (int eye = 0; eye < 2; eye++) {
        const EyeDraw& e = f.out[eye];
        const Seen seen = drawn_at(e, mark);
        int tx, ty;
        wl::scene_texel(seen.x, kH - seen.y, e.pc[18], e.pc[19], e.pc[24], e.pc[25], &tx, &ty);
        const float scene = e.pc[23] / (depth(e.depth, tx) - e.pc[22]);   // (as shaders/world.frag has it)
        const bool hidden = wl::behind_scene(scene, seen.away);
        CHECK_MESSAGE(hidden == !eye, (eye ? "the right eye: expected shown" : "the left eye: expected hidden"), ", seen ", (hidden ? "hidden" : "shown"),
                      " (the scene ", scene, " m away there, the mark ", seen.away, ")");
    }
}
TEST_CASE("each eye's pass draws into its own layer and reads its own depth") {
    Fresh f;
    REQUIRE(eyes_to_draw(&f.picture, pass_of(scene_block(f.at, 0)), f.out) == 2);
    for (int eye = 0; eye < 2; eye++) {
        const VkImageView picture = kPicture + (eye ? kRight : 0), depth = kDepth + (eye ? kRight : 0);
        INFO((eye ? "the right eye" : "the left eye"));
        CHECK_MESSAGE(f.out[eye].target == picture, "the picture's view: expected ", picture, ", seen ", f.out[eye].target);
        CHECK_MESSAGE(f.out[eye].depth == depth, "the depth's view: expected ", depth, ", seen ", f.out[eye].depth);
        CHECK_MESSAGE(!std::memcmp(f.out[eye].pc + 16, pass_of(scene_block(f.at, 0)).pc + 16, kPushBytes - 64), "the jitter, sizes and lens are the scene's");
    }
}
TEST_CASE("with Stereo off: one pass, its constants the same to the bit, and nothing asked of the eyes") {
    Fresh f;
    f.picture.eyes = 1;
    const EyeDraw one = pass_of(scene_block(f.at, 0.7f));
    const uint32_t passes = eyes_to_draw(&f.picture, one, f.out);
    CHECK_MESSAGE(passes == 1, "expected 1 pass, seen ", passes);
    CHECK_MESSAGE(!std::memcmp(&f.out[0], &one, sizeof one), "the pass is the one given");
    CHECK_MESSAGE(stereo::asked == 0, "expected 0 questions about the eyes, seen ", stereo::asked);
}
TEST_CASE("one pass where the right eye has no picture of its own") {
    Fresh f;
    const EyeDraw one = pass_of(scene_block(f.at, 0));
    SUBCASE("no head for a while: the left's alone is drawn, by the game's own camera") {
        stereo::no_head = true, stereo::places = {};
        CHECK(eyes_to_draw(&f.picture, one, f.out) == 1);
        CHECK_MESSAGE(!std::memcmp(&f.out[0], &one, sizeof one), "the pass is the one given");
    }
    SUBCASE("no view of the right's layer: the shapes are not drawn twice into the left's") {
        stereo::right_made = false;
        CHECK(eyes_to_draw(&f.picture, one, f.out) == 1);
        CHECK(f.out[0].target == kPicture);
    }
}
