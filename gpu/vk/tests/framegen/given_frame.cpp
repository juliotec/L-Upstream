// The scene among the pictures a game hands its own upscaler, for frame generation (given_frame.h).
#include "gpu/vk/given_frame.h"
#include "doctest.h"

using namespace lsvk::given_frame;

namespace {
struct Game {
    Last last;
    Choice hand(uint64_t frame, uint32_t w, uint32_t h, double at, bool reset = false) {
        const Choice c = choose(last, frame, w, h, reset, at);
        if (c.take) last = {true, frame, w, h, at};
        return c;
    }
};
}   // namespace

TEST_CASE("one picture a frame: the first starts, the others go on") {
    Game g;
    const Choice first = g.hand(10, 960, 540, 100.0);
    CHECK(first.take);
    CHECK(first.reset);
    const Choice next = g.hand(11, 960, 540, 116.0);
    CHECK(next.take);
    CHECK_FALSE(next.reset);
    CHECK(next.frame_ms == doctest::Approx(16.0));
}

TEST_CASE("a small picture beside the scene is never it, and does not start the history again") {
    for (const bool before : {false, true}) {
        CAPTURE(before);
        Game g;
        for (uint64_t f = 1; f < 9; f++) {
            const double at = 16.0 * (double)f;
            const Choice small = before ? g.hand(f, 256, 256, at) : Choice{};
            const Choice scene = g.hand(f, 960, 540, at + 1.0);
            const Choice after = before ? Choice{} : g.hand(f, 256, 256, at + 2.0);
            CHECK(scene.take);
            CHECK(g.last.width == 960);
            CHECK_FALSE(after.take);
            if (f == 1) continue;   // (the first frame does not know yet which is larger)
            CHECK_FALSE(small.take);
            CHECK_FALSE(scene.reset);
            CHECK(scene.frame_ms == doctest::Approx(16.0));
        }
    }
}

TEST_CASE("two pictures of one size in a frame: the first, so the time since the last frame is a frame's") {
    Game g;
    g.hand(1, 960, 540, 0.0);
    CHECK_FALSE(g.hand(1, 960, 540, 1.0).take);
    CHECK(g.hand(2, 960, 540, 16.0).frame_ms == doctest::Approx(16.0));
}

TEST_CASE("a gap, another size and the game's word start again") {
    Game g;
    g.hand(1, 960, 540, 0.0);
    CHECK_FALSE(g.hand(3, 960, 540, 33.0).reset);   // (one frame without)
    CHECK(g.hand(6, 960, 540, 80.0).reset);
    CHECK(g.hand(7, 1280, 720, 96.0).reset);   // (larger: at once)
    CHECK(g.hand(8, 1280, 720, 112.0, true).reset);
}

TEST_CASE("a scene drawn smaller from now on is taken when the larger one is old") {
    Game g;
    g.hand(1, 1280, 720, 0.0);
    CHECK_FALSE(g.hand(2, 960, 540, 16.0).take);
    CHECK_FALSE(g.hand(3, 960, 540, 32.0).take);
    const Choice c = g.hand(4, 960, 540, 48.0);
    CHECK(c.take);
    CHECK(c.reset);
    CHECK_FALSE(g.hand(5, 960, 540, 64.0).reset);
}

TEST_CASE("a hitch is no longer than a quarter of a second") {
    Game g;
    g.hand(1, 960, 540, 0.0);
    CHECK(g.hand(2, 960, 540, 5000.0).frame_ms == doctest::Approx(250.0));
}
