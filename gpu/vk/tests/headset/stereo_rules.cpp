// The rules of a picture for each eye (stereo_rules.h): which images are of an eye's view and which are not (a shadow map, a cube, a texture),
// and that a camera block moved to an eye's place is the block the game would have made there: each matrix worked out again from a
// camera standing ex to the side, and compared. A move by 0 changes no byte; near things move more than far ones, the right way.
#include "check.h"
#include <cmath>
#include <cstring>
#include <vector>
// (windows.h defines these two as nothing, before the renderer includes the rules: a rule with one of them as a name does not compile)
#define near
#define far
#include "cut/stereo_rules.inc"
#undef near
#undef far
using namespace lsvk::stereo_rules;

namespace {
struct M4 {
    float m[16];
};
M4 mul(const M4& a, const M4& b) {
    M4 r{};
    for (int i = 0; i < 4; i++)
        for (int j = 0; j < 4; j++)
            for (int k = 0; k < 4; k++) r.m[i * 4 + j] += a.m[i * 4 + k] * b.m[k * 4 + j];
    return r;
}
/// A camera in the world: its axes and place
struct Camera {
    float right[3], up[3], back[3], at[3];
    Camera moved(float ex) const {
        Camera c = *this;
        for (int i = 0; i < 3; i++) c.at[i] += ex * right[i];
        return c;
    }
    M4 view() const {
        const auto t = [&](const float* a) { return -(a[0] * at[0] + a[1] * at[1] + a[2] * at[2]); };
        return {{right[0], right[1], right[2], t(right), up[0], up[1], up[2], t(up), back[0], back[1], back[2], t(back), 0, 0, 0, 1}};
    }
    M4 inverse() const {
        return {{right[0], up[0], back[0], at[0], right[1], up[1], back[1], at[1], right[2], up[2], back[2], at[2], 0, 0, 0, 1}};
    }
};
Camera camera() {   // (turned 30 degrees about up, 12 down)
    const float a = 0.5236f, b = -0.2094f, ca = std::cos(a), sa = std::sin(a), cb = std::cos(b), sb = std::sin(b);
    return {{ca, 0, -sa}, {sa * sb, cb, ca * sb}, {sa * cb, -sb, ca * cb}, {41.5f, 3.25f, -17.75f}};
}
constexpr float kP00 = 0.8f, kP11 = 0.75f;
const M4 kLens{{kP00, 0, 0, 0, 0, kP11, 0, 0, 0, 0, 0.0001f, 0.1f, 0, 0, -1, 0}};
const M4 kLensBack{{1 / kP00, 0, 0, 0, 0, 1 / kP11, 0, 0, 0, 0, 0, -1, 0, 0, 10, 0.001f}};
// (world to three shadow maps: the first with no perspective)
const M4 kShadow[3] = {{{0.02f, 0.001f, 0, 0.5f, 0, 0.02f, 0.003f, 0.4f, 0.001f, 0, 0.01f, 0.2f, 0, 0, 0, 1}},
                       {{0.01f, 0, 0.002f, 0.5f, 0, 0.01f, 0, 0.6f, 0, 0.001f, 0.01f, 0.3f, 0.001f, 0.002f, 0.003f, 1}},
                       {{0.005f, 0, 0, 0.5f, 0, 0.004f, 0.001f, 0.1f, 0, 0, 0.01f, 0.7f, 0.002f, 0.004f, 0.006f, 1}}};
const M4 kBox{{0.1f, 0.02f, 0, 3, 0, 0.1f, 0.01f, 4, 0.3f, 0, 0.1f, 5, 0, 0, 0, 1}};   // (the world to a shadow's box)
void put(std::vector<float>& b, size_t at, const M4& m, int n) { std::memcpy(&b[at], m.m, (size_t)n * 4); }
void put_columns(std::vector<float>& b, size_t at, const M4& m) {
    for (int i = 0; i < 4; i++)
        for (int j = 0; j < 4; j++) b[at + (size_t)(j * 4 + i)] = m.m[i * 4 + j];
}
/// The scene's block as the game fills it for a camera
std::vector<float> scene_block(const Camera& c, bool sun = true) {
    std::vector<float> b(kSceneBytes / 4, 0.0f);
    put(b, 0, c.view(), 12), put(b, 12, mul(kLens, c.view()), 16), put(b, 28, kLens, 16), put(b, 44, c.inverse(), 12);
    b[72] = 1552, b[73] = 1656;
    b[100] = -0.0f;   // (a sign a sum with 0 would lose)
    for (int i = 0; i < 3; i++) {
        if (sun) put(b, kCascades[i], mul(kShadow[i], c.inverse()), 16);
        else b[kCascades[i] + 15] = 1;
    }
    return b;
}
std::vector<float> particle_block(const Camera& c) {
    std::vector<float> b(kParticleBytes / 4, 0.0f);
    std::memcpy(b.data(), c.at, 12);
    put_columns(b, 16, c.view()), put_columns(b, 32, kLens), put_columns(b, 48, mul(kLens, c.view())), put_columns(b, 64, c.inverse());
    put_columns(b, 80, kLensBack), put_columns(b, 96, mul(c.inverse(), kLensBack));
    M4 facing = c.inverse();   // (what turns a sprite to the camera: its rotation alone)
    facing.m[3] = facing.m[7] = facing.m[11] = 0;
    put_columns(b, 112, facing);
    return b;
}
Scene scene_now() {
    const std::vector<float> b = scene_block(camera());
    Scene s;
    REQUIRE(scene_of(b.data(), b.size(), s));
    return s;
}
/// The first float that is further than its place allows from the right one, -1 none
int first_wrong(const std::vector<float>& seen, const std::vector<float>& right) {
    REQUIRE(seen.size() == right.size());
    for (size_t i = 0; i < seen.size(); i++)
        if (!(std::fabs(seen[i] - right[i]) <= 2e-5f * std::max(1.0f, std::fabs(right[i])))) return (int)i;
    return -1;
}
/// A block's camera moved by the rules against the block made for a camera that stands there
int moved_wrong(Kind k, std::vector<float> now, const std::vector<float>& there, float ex) {
    const Places p = places_of(k, now.data(), now.size(), scene_now());
    REQUIRE(p.n > 0);
    move(p, now.data(), now.size(), ex, kP00);
    return first_wrong(now, there);
}
bool target(uint32_t w, uint32_t h) { return eye_image({w, h, 1, 1, 1, 1, true, true}, 2064, 2208, 1552, 1656); }
bool texture(uint32_t w, uint32_t h) { return eye_image({w, h, 1, 1, 1, 1, true, false}, 2064, 2208, 1552, 1656); }
}  // namespace

TEST_CASE("a block of the scene's size that holds no picture's width or height is no camera") {
    for (const int side : {72, 73})
        for (const float size : {0.0f, -1552.0f, 65537.0f, 4294967296.0f, INFINITY, NAN}) {
            std::vector<float> b = scene_block(camera());
            Scene s;
            REQUIRE(scene_of(b.data(), b.size(), s));
            b[side] = size, s = {};
            CHECK_MESSAGE(!scene_of(b.data(), b.size(), s), (side == 72 ? "a width of " : "a height of "), size);
            CHECK(!s.known);
        }
}
TEST_CASE("which images get a second eye") {
    CHECK_MESSAGE(target(2064, 2208), "the output");
    CHECK_MESSAGE(target(1552, 1656), "the 3D's");
    CHECK_MESSAGE(target(776, 828), "half of the 3D's");
    CHECK_MESSAGE(target(517, 552), "a third, rounded down");
    CHECK_MESSAGE(target(518, 552), "a third, rounded up");
    CHECK_MESSAGE(target(16, 17), "the smallest glow");
    CHECK_MESSAGE(texture(1552, 1656), "a picture written by a dispatch");
    CHECK_MESSAGE(!texture(16, 17), "a small texture");
    for (const uint32_t n : {256u, 512u, 1024u, 1536u, 2048u, 4096u}) CHECK_MESSAGE(!target(n, n), "a shadow map of ", n);
    CHECK_MESSAGE(target(960, 1026), "the bloom's");
    CHECK_MESSAGE(target(480, 513), "its half");
    CHECK_MESSAGE(target(30, 32), "its last");
    CHECK_MESSAGE(target(80, 85), "a twelfth of it");
    CHECK_MESSAGE(!texture(960, 1026), "a texture of that shape");
    CHECK_MESSAGE(!target(960, 540), "a wide screen's");
    CHECK_MESSAGE(!target(2048, 1024), "a wide shadow map");
    CHECK_MESSAGE(!target(1656, 1552), "the 3D's size on its side");
    CHECK_MESSAGE(!target(1552, 1650), "nearly the 3D's");
    const Image whole{1552, 1656, 1, 1, 1, 1, true, true};
    Image i = whole;
    i.layers = 6;
    CHECK_MESSAGE(!eye_image(i, 2064, 2208, 1552, 1656), "an array");
    i = whole, i.levels = 11, i.as_target = false;
    CHECK_MESSAGE(!eye_image(i, 2064, 2208, 1552, 1656), "a texture with levels");
    CHECK_MESSAGE(eye_image({1032, 1104, 1, 1, 4, 1, true, true}, 2064, 2208, 2064, 2208), "the cutscenes' blur: its mask, half size with levels");
    CHECK_MESSAGE(eye_image({960, 1026, 1, 1, 2, 1, true, true}, 2064, 2208, 2064, 2208), "the cutscenes' blur: its picture, the bloom's size with levels");
    CHECK_MESSAGE(!eye_image({260, 260, 1, 1, 9, 1, true, true}, 2064, 2208, 2064, 2208), "a square target with levels");
    i = whole, i.depth = 64;
    CHECK_MESSAGE(!eye_image(i, 2064, 2208, 1552, 1656), "a volume");
    i = whole, i.samples = 4;
    CHECK_MESSAGE(!eye_image(i, 2064, 2208, 1552, 1656), "samples");
    i = whole, i.plain_2d = false;
    CHECK_MESSAGE(!eye_image(i, 2064, 2208, 1552, 1656), "compressed");
    CHECK_MESSAGE(!eye_image(whole, 2064, 2208, 0, 0), "the 3D's size not known: not guessed");
    CHECK_MESSAGE(!eye_image(whole, 0, 0, 0, 0), "nothing known");
}

TEST_CASE("which images get a second eye, at other headsets' sizes") {
    const auto square = [](uint32_t w, uint32_t h) { return eye_image({w, h, 1, 1, 1, 1, true, true}, 2160, 2160, 1440, 1440); };
    const auto narrow = [](uint32_t w, uint32_t h) { return eye_image({w, h, 1, 1, 1, 1, true, true}, 1440, 1600, 960, 1067); };
    for (const uint32_t n : {2160u, 1440u, 720u, 480u, 360u, 1080u}) CHECK_MESSAGE(square(n, n), "a square eye's picture, or a step of it: ", n);
    for (const uint32_t n : {960u, 480u, 240u, 120u, 60u, 30u}) CHECK_MESSAGE(square(n, n), "a square eye's bloom: ", n);
    for (const uint32_t n : {256u, 512u, 816u, 1024u, 2048u, 4096u}) CHECK_MESSAGE(!square(n, n), "a shadow map beside a square eye: ", n);
    CHECK_MESSAGE(narrow(1440, 1600), "a narrow eye's picture");
    CHECK_MESSAGE(narrow(960, 1067), "its 3D, and its bloom");
    CHECK_MESSAGE(narrow(480, 534), "half of them");
    CHECK_MESSAGE(narrow(240, 267), "a quarter");
    for (const uint32_t n : {256u, 512u, 816u, 1024u, 2048u, 4096u}) CHECK_MESSAGE(!narrow(n, n), "a shadow map beside a narrow eye: ", n);
}
TEST_CASE("the scene's block moved to an eye is the one the game would make there") {
    for (const float ex : {-0.0315f, 0.0315f, 0.5f}) {
        const int wrong = moved_wrong(Kind::scene, scene_block(camera()), scene_block(camera().moved(ex)), ex);
        CHECK_MESSAGE(wrong == -1, "ex ", ex, ": float ", wrong);
    }
    // (before the sun's first, its place holders stay as they are)
    CHECK(moved_wrong(Kind::scene, scene_block(camera(), false), scene_block(camera().moved(0.03f), false), 0.03f) == -1);
}
TEST_CASE("the shadow matrices are moved only where they are") {
    std::vector<float> b = scene_block(camera());
    CHECK(cascades_of(b.data(), b.size()) == 1);
    CHECK_MESSAGE(cascades_of(b.data(), 3000) == 0, "a block that ends before them");
    const std::vector<float> dark = scene_block(camera(), false);
    CHECK_MESSAGE(cascades_of(dark.data(), dark.size()) == 0, "not filled in yet");
    b[3103] = 0.5f;
    CHECK_MESSAGE(cascades_of(b.data(), b.size()) == -1, "a first one with a perspective");
    CHECK(places_of(Kind::scene, b.data(), b.size(), {}).n == 3);
}
TEST_CASE("the effects' block") {
    const int wrong = moved_wrong(Kind::particle, particle_block(camera()), particle_block(camera().moved(-0.03f)), -0.03f);
    CHECK_MESSAGE(wrong == -1, "float ", wrong);
    std::vector<float> other = particle_block(camera());
    other[32] = 1.7f;
    CHECK_MESSAGE(places_of(Kind::particle, other.data(), other.size(), scene_now()).n == 0, "another lens");
    CHECK_MESSAGE(places_of(Kind::particle, other.data(), other.size(), {}).n == 0, "the scene not seen yet");
}
TEST_CASE("an effect's point taken from the view to the world and back stands at its own distance for each eye") {
    // (a flame drawn so moved twice while only the way back was moved: it stood at half its distance)
    const auto through = [](const std::vector<float>& b, size_t at, const float (&p)[4], float (&out)[4]) {
        for (size_t row = 0; row < 4; row++) {
            out[row] = 0;
            for (size_t k = 0; k < 4; k++) out[row] += b[at + k * 4 + row] * p[k];
        }
    };
    const float point[4] = {0.4f, -0.2f, -3.5f, 1};   // (3.5 m before the camera)
    for (const float ex : {-0.0315f, 0.0315f}) {
        std::vector<float> b = particle_block(camera());
        float world[4], seen[4], lens[4], both[4];
        const std::vector<float> middle = b;
        move(places_of(Kind::particle, b.data(), b.size(), scene_now()), b.data(), b.size(), ex, kP00);
        through(b, 64, point, world), through(b, 16, world, seen);
        for (int i = 0; i < 3; i++) CHECK_MESSAGE(std::fabs(seen[i] - point[i]) < 2e-5f, "there and back, ex ", ex, ": ", i, " is ", seen[i]);
        through(middle, 64, point, world), through(b, 48, world, lens), through(b, 16, world, seen), through(b, 32, seen, both);
        for (int i = 0; i < 4; i++) CHECK_MESSAGE(std::fabs(lens[i] - both[i]) < 2e-5f, "in one step as in two, ex ", ex, ": ", i, " is ", lens[i], " not ", both[i]);
        CHECK_MESSAGE(std::fabs(seen[0] - (point[0] - ex)) < 2e-5f, "a point of the world moves by the eye's own step, once: ", seen[0]);
    }
}
TEST_CASE("what in the effects' block is not the camera's stays as it is") {
    const size_t starts[4] = {0, 48, 64, 96};   // (the camera's place, the world to the lens, the view to the world, the lens to the world)
    for (const size_t at : starts) {
        std::vector<float> b = particle_block(camera());
        b[at == 64 ? 76 : at] += 5;
        const std::vector<float> was = b;
        const Places p = places_of(Kind::particle, b.data(), b.size(), scene_now());
        for (int i = 0; i < p.n; i++) CHECK_MESSAGE(p.at[i].at != at, "not a place of the camera's: ", at);
        move(p, b.data(), b.size(), 0.03f, kP00);
        for (size_t i = at; i < at + (at ? 16 : 3); i++) CHECK_MESSAGE(b[i] == was[i], "float ", i);
        CHECK_MESSAGE(b[28] != was[28], "the view itself is moved");
    }
    const std::vector<float> was = particle_block(camera());
    std::vector<float> b = was;
    move(places_of(Kind::particle, b.data(), b.size(), scene_now()), b.data(), b.size(), 0, kP00);
    CHECK_MESSAGE(b == was, "no distance between the eyes: not a bit changed");
}
TEST_CASE("the copies of the camera in other blocks") {
    const auto block = [](Kind k, const Camera& c) {
        std::vector<float> b(200, 0.0f);
        if (k == Kind::box) put(b, 0, c.inverse(), 12), put(b, 36, mul(kBox, c.inverse()), 12);
        if (k == Kind::mist) put(b, 108, mul(kLens, c.view()), 16);
        if (k == Kind::lighting) put(b, 48, mul(kLens, c.view()), 16);
        if (k == Kind::water) put(b, 32, c.view(), 12), put(b, 44, c.inverse(), 12);
        if (k == Kind::foliage) put(b, 0, mul(kLens, c.view()), 16);
        if (k == Kind::surface) put(b, 16, c.view(), 12), put(b, 28, c.inverse(), 12), put(b, 144, c.view(), 12), put(b, 172, c.view(), 12);
        if (k == Kind::small) put(b, 16, c.inverse(), 12);
        return b;
    };
    for (const Kind k : {Kind::box, Kind::mist, Kind::lighting, Kind::water, Kind::foliage, Kind::surface, Kind::small}) {
        const int wrong = moved_wrong(k, block(k, camera()), block(k, camera().moved(0.04f)), 0.04f);
        CHECK_MESSAGE(wrong == -1, kKindNames[(int)k], ": float ", wrong);
        const std::vector<float> other = block(k, camera().moved(3));
        CHECK_MESSAGE(places_of(k, other.data(), other.size(), scene_now()).n == 0, kKindNames[(int)k], ": another camera's");
    }
}
TEST_CASE("an object's own matrix to the lens") {
    const M4 stands{{0.6f, 0, 0.8f, 12, 0, 2, 0, 1, -0.8f, 0, 0.6f, -30, 0, 0, 0, 1}};   // (turned, twice as tall, somewhere)
    const auto block = [&](const Camera& c) {
        std::vector<float> b(16);
        put(b, 0, mul(mul(kLens, c.view()), stands), 16);
        return b;
    };
    const int wrong = moved_wrong(Kind::object, block(camera()), block(camera().moved(0.04f)), 0.04f);
    CHECK_MESSAGE(wrong == -1, "float ", wrong);
    std::vector<float> sun(16);
    put(sun, 0, kShadow[1], 16);
    CHECK_MESSAGE(places_of(Kind::object, sun.data(), 16, scene_now()).n == 0, "the sun's");
    put(sun, 0, stands, 16);
    CHECK_MESSAGE(places_of(Kind::object, sun.data(), 16, scene_now()).n == 0, "an object's place in the world");
}
TEST_CASE("a move by 0 changes no byte") {
    const std::vector<float> was = scene_block(camera());
    std::vector<float> b = was;
    move(places_of(Kind::scene, b.data(), b.size(), {}), b.data(), b.size(), 0, kP00);
    CHECK(!std::memcmp(b.data(), was.data(), b.size() * 4));
}
TEST_CASE("a copy cut short: only what it holds whole is moved") {
    const std::vector<float> was = scene_block(camera());
    const Places p = places_of(Kind::scene, was.data(), was.size(), {});
    std::vector<float> b = was;
    move(p, b.data(), 50, 0.03f, kP00);   // (the view and the lens's, not the inverse view, which ends at 56)
    CHECK(b[3] != was[3]);
    CHECK(b[15] != was[15]);
    CHECK(!std::memcmp(&b[16], &was[16], (b.size() - 16) * 4));
}
TEST_CASE("near things move more than far ones, to the right in the left eye") {
    const Camera c = camera();
    const auto x_of = [&](const std::vector<float>& b, float ahead) {   // (where a point ahead of the head lands, -1 to 1)
        float p[4] = {0, 0, 0, 1}, x = 0, w = 0;
        for (int i = 0; i < 3; i++) p[i] = c.at[i] - ahead * c.back[i];
        for (int i = 0; i < 4; i++) x += b[12 + (size_t)i] * p[i], w += b[24 + (size_t)i] * p[i];
        return x / w;
    };
    std::vector<float> left = scene_block(c);
    move(places_of(Kind::scene, left.data(), left.size(), {}), left.data(), left.size(), -0.03f, kP00);
    CHECK(std::fabs(x_of(left, 2) - kP00 * 0.03f / 2) < 1e-4f);
    CHECK(std::fabs(x_of(left, 20) - kP00 * 0.03f / 20) < 1e-4f);
}
TEST_CASE("what a buffer may be") {
    CHECK(maybe(0, 3, kSceneBytes) == Kind::scene);
    CHECK(maybe(kFragment, 12, kSceneBytes) == Kind::scene);
    CHECK(maybe(0, 13, kParticleBytes) == Kind::particle);
    CHECK(maybe(kFragment, 5, 256) == Kind::box);
    CHECK(maybe(kMesh, 3, 704) == Kind::mist);
    CHECK(maybe(kMesh, 5, 1792) == Kind::foliage);
    CHECK(maybe(0, 3, 64) == Kind::object);
    CHECK_MESSAGE(maybe(0, 4, 320) == Kind::none, "an object's own");
    std::vector<float> shadow = scene_block(camera());
    shadow[42] = 0, shadow[43] = 1;
    CHECK_MESSAGE(places_of(Kind::scene, shadow.data(), shadow.size(), {}).n == 0, "a camera with no perspective: the sun's");
}
