// bc_region.h: the whole blocks a copy into a BC image touches, and where in them its texels are.
#include "check.h"
#include "gpu/vk/bc_region.h"

using namespace lsvk::bc_region;

TEST_CASE("a region of whole blocks is itself") {
    const Blocks b = blocks(8, 4, 16, 12, 2048, 2048);
    CHECK((b.x == 8 && b.y == 4 && b.w == 16 && b.h == 12));
    CHECK((b.inside_x == 0 && b.inside_y == 0 && !b.partial));
}

TEST_CASE("one that reaches the level's edge is itself too") {
    const Blocks b = blocks(0, 0, 341, 341, 341, 341);
    CHECK((b.w == 341 && b.h == 341 && !b.partial));
}

TEST_CASE("one that ends inside a block takes the whole block") {
    const Blocks b = blocks(0, 0, 2048, 2042, 2048, 2048);   // (a page 8168 high, two levels down)
    CHECK((b.x == 0 && b.y == 0 && b.w == 2048 && b.h == 2044));
    CHECK((b.inside_x == 0 && b.inside_y == 0 && b.partial));
}

TEST_CASE("one that starts inside a block keeps its place") {
    const Blocks b = blocks(6, 5, 3, 2, 64, 64);
    CHECK((b.x == 4 && b.y == 4 && b.w == 8 && b.h == 4));
    CHECK((b.inside_x == 2 && b.inside_y == 1 && b.partial));
}

TEST_CASE("the blocks hold the region and stay in the level") {
    for (uint32_t lw : {1u, 2u, 3u, 4u, 5u, 11u, 16u})
        for (uint32_t x = 0; x < lw; x++)
            for (uint32_t w = 1; x + w <= lw; w++) {
                const Blocks b = blocks(x, 0, w, 1, lw, 1);
                CAPTURE(lw);
                CAPTURE(x);
                CAPTURE(w);
                REQUIRE((b.x % 4 == 0 && b.x <= x && b.x + b.w >= x + w && b.x + b.w <= lw));
                REQUIRE((b.w % 4 == 0 || b.x + b.w == lw));
                REQUIRE(b.x + b.inside_x == x);
                REQUIRE(b.partial == (b.w != w));
            }
}
