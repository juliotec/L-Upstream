// What a command buffer pushes for its programs (push_area.h): kept by offset, read by word, and told apart from the same
// again, so that a draw's descriptors are made anew only for other values. And where a program's words come from: bank 24.
#include "check.h"
#include "src_rules.h"

#include "push_area.h"

using lsvk::PushArea;

TEST_CASE("pushed constants are read back by word, 0 where nothing was pushed") {
    PushArea a;
    CHECK(a.word(0) == 0);
    const uint32_t size[4] = {1, 2, 3, 4}, more = 9;
    const auto bytes = [](const uint32_t* p) { return reinterpret_cast<const uint8_t*>(p); };
    CHECK(a.push(0, 16, bytes(size)));
    CHECK(a.word(12) == 4);
    CHECK(a.word(16) == 0);
    CHECK_FALSE(a.push(0, 16, bytes(size)));   // the same again
    CHECK(a.push(4, 4, bytes(&more)));
    CHECK(a.word(4) == 9);
    CHECK(a.word(8) == 3);
    CHECK(a.n == 16);
}

TEST_CASE("a push past the area is left out") {
    PushArea a;
    const uint8_t b[8]{1};
    CHECK_FALSE(a.push(sizeof a.bytes - 4, 8, b));
    CHECK_FALSE(a.push(UINT32_MAX, 8, b));
    CHECK_FALSE(a.push(0, 0, b));
    CHECK(a.n == 0);
    CHECK(a.push(sizeof a.bytes - 8, 8, b));
}

TEST_CASE("the graphics area is the one the graphics bank is read from, everywhere a program's bank is read") {
    CHECK(src_has(read_repo_file("gpu/vk/vk_replay.cpp"), "(u.graphics ? s.gfx_push : s.cs_push).push("));
    CHECK(src_has(read_repo_file("gpu/vk/vk_draw.cpp"), "std::memcpy(cur->mapped + at, s.gfx_push.bytes, n);"));
    const std::string shader = read_repo_file("gpu/vk/vk_shader.cpp");
    const std::string word = "if (index == kGraphicsPushBank) return s.gfx_push.word(offset);";
    const size_t first = src_at(shader, word);
    CHECK(shader.find(word, first + 1) != std::string::npos);   // (the translation's reads and the draw's)
    CHECK(src_has(read_repo_file("host/nvn_native.c"), "{\"nvnCommandBufferPushGraphicsConstants\", n_nvnCommandBufferPushGraphicsConstants}"));
}
