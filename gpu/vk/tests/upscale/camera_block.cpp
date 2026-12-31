// A camera read back out of its view-projection alone (camera_block.h): by rows and by columns, OpenGL's depth and a reversed
// one from 0 to 1, a picture whose middle is moved; and what is no camera of the scene.
#include "gpu/vk/camera_block.h"
#include "doctest.h"

#include <cstring>
#include <vector>

using namespace lsvk::camera_block;

namespace {
struct M { float m[16]; };
M mul(const M& a, const M& b) {
    M o{};
    for (int r = 0; r < 4; r++)
        for (int c = 0; c < 4; c++)
            for (int k = 0; k < 4; k++) o.m[r * 4 + c] += a.m[r * 4 + k] * b.m[k * 4 + c];
    return o;
}
M turned(const M& a) {
    M o{};
    for (int r = 0; r < 4; r++)
        for (int c = 0; c < 4; c++) o.m[c * 4 + r] = a.m[r * 4 + c];
    return o;
}
/// Turned about y then x, far from the world's middle
M view() {
    const float a = 0.7f, b = -0.3f;
    const M y{{std::cos(a), 0, std::sin(a), 0, 0, 1, 0, 0, -std::sin(a), 0, std::cos(a), 0, 0, 0, 0, 1}};
    const M x{{1, 0, 0, 0, 0, std::cos(b), -std::sin(b), 0, 0, std::sin(b), std::cos(b), 0, 0, 0, 0, 1}};
    const M t{{1, 0, 0, -1200, 0, 1, 0, -340, 0, 0, 1, 2500, 0, 0, 0, 1}};
    return mul(x, mul(y, t));
}
constexpr float kNear = 10, kFar = 18000, kUp = 1.8f;
const M gl{{kUp * 9 / 16, 0, 0.02f, 0, 0, kUp, -0.1f, 0, 0, 0, -(kFar + kNear) / (kFar - kNear), -2 * kFar * kNear / (kFar - kNear), 0, 0, -1, 0}};
const M reversed{{kUp * 9 / 16, 0, 0, 0, 0, kUp, 0, 0, 0, 0, kNear / (kFar - kNear), kFar * kNear / (kFar - kNear), 0, 0, -1, 0}};
} // namespace

TEST_CASE("the projection comes out of the view-projection, by rows and by columns") {
    for (const M& p : {gl, reversed})
        for (const bool columns : {false, true}) {
            const M vp = mul(p, view()), kept = columns ? turned(vp) : vp;
            Camera k;
            REQUIRE(read(kept.m, columns, k));
            for (int i = 0; i < 16; i++) {
                CHECK(k.view_projection[i] == vp.m[i]);
                CHECK(k.projection[i] == doctest::Approx(p.m[i]).epsilon(0.002).scale(1));
            }
            CHECK(fits(k, 1920, 1080));
            CHECK_FALSE(fits(k, 1080, 1080));
        }
}

TEST_CASE("its planes and which way its depth goes") {
    Camera k;
    REQUIRE(read(mul(gl, view()).m, false, k));
    CHECK_FALSE(k.reversed());
    CHECK(k.distance(-1) == doctest::Approx(kNear).epsilon(0.02));
    REQUIRE(read(mul(reversed, view()).m, false, k));
    CHECK(k.reversed());
    CHECK(k.distance(1) == doctest::Approx(kNear).epsilon(0.02));
}

TEST_CASE("the depth as the upscaler chain takes it, whichever way the game's goes") {
    // (OpenGL's; a reversed one from 0 to 1; one from 0 to 1 the plain way: the last with clip z = f / (f - n) * (d - n))
    const M plain01{{kUp * 9 / 16, 0, 0, 0, 0, kUp, 0, 0, 0, 0, -kFar / (kFar - kNear), -kFar * kNear / (kFar - kNear), 0, 0, -1, 0}};
    struct Case { const M* p; bool minus_w, flip; };
    for (const Case& c : {Case{&gl, true, false}, Case{&reversed, false, true}, Case{&plain01, false, false}}) {
        Camera k;
        REQUIRE(read(mul(*c.p, view()).m, false, k));
        Camera was = k;
        CHECK(plain_depth(k, c.minus_w) == c.flip);
        CHECK_FALSE(k.reversed());
        CHECK(k.distance(-1) == doctest::Approx(kNear).epsilon(0.02));
        // (a point's depth texel, turned over where it says so, is the one its own matrices give; its place is the same)
        for (const float d : {12.0f, 300.0f, 9000.0f}) {
            const float theirs = -was.projection[10] + was.projection[11] / d, texel = c.minus_w ? theirs * 0.5f + 0.5f : theirs;
            const float ours = -k.projection[10] + k.projection[11] / d;
            CHECK((c.flip ? 1.0f - texel : texel) == doctest::Approx(ours * 0.5f + 0.5f).epsilon(1e-4));
        }
        for (int i : {0, 1, 2, 3, 4, 5, 6, 7, 12, 13, 14, 15}) CHECK(k.view_projection[i] == was.view_projection[i]);
    }
}

TEST_CASE("the scene's camera where the package says it is, or in the block of Nintendo's engine") {
    const auto reader = [](const std::vector<float>& from) {
        return [&from](uint64_t at, void* to, uint64_t bytes) {
            if (at - 0x1000 + bytes > from.size() * 4) return false;
            std::memcpy(to, (const char*)from.data() + (at - 0x1000), bytes);
            return true;
        };
    };
    const Place named = place_from("0x40 columns");
    CHECK((named.named && named.columns && named.offset == 0x40 && named.bytes() == 0x80));
    CHECK((place_from("16 rows").named && !place_from("16 rows").columns));
    for (const char* wrong : {"", "columns", "0x40", "0x41 rows", "0x40 sideways", "0x40 rows x", "0x40 rows 0", "0x40 columns100", "0x40 rows 1 2"})
        CHECK_FALSE(place_from(wrong).named);
    CHECK(named.metre == 1.0f);
    CHECK((place_from("0 columns 100").named && place_from("0 columns 100").columns && place_from("0 columns 100").metre == 100.0f));

    Camera k;
    std::vector<float> block(0x230 / 4);
    const M vp = mul(reversed, view()), kept = turned(vp);
    std::memcpy(&block[0x40 / 4], kept.m, 64);
    CHECK(scene(named, 0x1000, 0x80, 2560, 1440, reader(block), k) == nullptr);
    CHECK(k.view_projection[3] == vp.m[3]);
    CHECK(scene(named, 0x1000, 0x80, 1440, 1440, reader(block), k) != nullptr);
    CHECK(scene(named, 0x1000, 0x70, 2560, 1440, reader(block), k) != nullptr);

    const M own = mul(gl, view());
    std::memcpy(&block[0x30 / 4], own.m, 64), std::memcpy(&block[0x70 / 4], gl.m, 64);
    block[0x120 / 4] = 1280, block[0x124 / 4] = 720;
    CHECK(scene(Place{}, 0x1000, 0x230, 1280, 720, reader(block), k) == nullptr);
    for (int i = 0; i < 16; i++) CHECK((k.projection[i] == gl.m[i] && k.view_projection[i] == own.m[i]));
    CHECK(scene(Place{}, 0x1000, 0x230, 1920, 1080, reader(block), k) != nullptr);
    CHECK(scene(Place{}, 0x1000, 0x22f, 1280, 720, reader(block), k) != nullptr);
}

TEST_CASE("found where it is, and nothing else taken for one") {
    const M vp = turned(mul(reversed, view())), v = turned(view());
    M sun{{0.01f, 0, 0, 1, 0, 0.01f, 0, 2, 0, 0, 0.001f, 0, 0, 0, 0, 1}};   // (a shadow's: no perspective)
    std::vector<float> block(68);
    std::memcpy(&block[0], sun.m, 64);
    std::memcpy(&block[16], v.m, 64);
    std::memcpy(&block[36], vp.m, 64);
    int n = 0;
    find(block.data(), block.size(), [&](size_t at, bool columns, const Camera&) {
        n++;
        CHECK(at == 144);
        CHECK(columns);
    });
    CHECK(n == 1);
}

TEST_CASE("the part of its targets a draw makes of the scene") {
    const auto is = [](Extent e, uint32_t w, uint32_t h) { return e.width == w && e.height == h; };
    const float part[4] = {0, 0, 1280, 719.8f}, whole[4] = {0, 0, 1920, 1080}, over[4] = {0, 0, 4096, 4096}, aside[4] = {64, 0, 640, 360};
    CHECK(is(scene_part(true, part, 1920, 1080), 1280, 720));
    CHECK(is(scene_part(true, whole, 1920, 1080), 1920, 1080));
    CHECK(is(scene_part(true, over, 1920, 1080), 1920, 1080));
    CHECK(is(scene_part(true, aside, 1920, 1080), 1920, 1080));
    // the tone map fills the whole target, the last object's camera still bound: it is not the largest scene of the frame
    CHECK(is(scene_part(false, whole, 1920, 1080), 0, 0));
}

TEST_CASE("only a scene of the picture's shape is enlarged into it") {
    CHECK(same_shape(1706, 1066, 2560, 1600));
    CHECK(same_shape(3413, 960, 5120, 1440));
    CHECK(same_shape(1920, 1440, 1920, 1440));
    CHECK_FALSE(same_shape(1920, 1080, 1920, 1440));
    CHECK_FALSE(same_shape(1920, 1080, 2560, 1600));
    CHECK_FALSE(same_shape(1920, 1080, 5120, 1440));
    CHECK_FALSE(same_shape(0, 0, 1920, 1080));
}
