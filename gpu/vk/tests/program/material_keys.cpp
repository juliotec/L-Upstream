#include "check.h"
#include "gpu/vk/material_keys.h"

using namespace mkwvk::material_keys;

TEST_CASE("inline fades and queued materials keep independent scene copies in either draw order") {
    using Copies = SceneCopies<unsigned, unsigned>;
    Copies copies;
    Copies::Source fade{11, 51, 0, 0, 1920, 1080, 63}, opaque{12, 52, 0, 0, 1920, 1080, 63};
    unsigned made = 0;
    const auto copy = [&](unsigned& image) { image = ++made; return true; };
    for (unsigned frame = 0; frame < 2; ++frame) {
        const auto* a = copies.get(frame, fade, copy);
        const auto* b = copies.get(frame, opaque, copy);
        REQUIRE(a);
        REQUIRE(b);
        CHECK(*a != *b);
        for (int i = 0; i < 6; ++i) {
            CHECK(copies.get(frame, opaque, copy) == b);
            CHECK(copies.get(frame, fade, copy) == a);
        }
        CHECK_FALSE(copies.get(frame, {13, 53, 0, 0, 1920, 1080, 63}, copy));
        CHECK(made == 2 * (frame + 1));
        std::swap(opaque, fade);
    }
}

TEST_CASE("a second scene copy cannot alias a live view or displace it on allocation failure") {
    using Copies = SceneCopies<unsigned, unsigned>;
    Copies copies;
    const Copies::Source first{1, 21, 0, 0, 1920, 1080, 63}, second{2, 22, 0, 0, 1920, 1080, 63};
    unsigned made = 0;
    const auto copy = [&](unsigned& image) { image = ++made; return true; };
    const auto* view = copies.get(10, first, copy);
    REQUIRE(view);
    for (auto field : {&Copies::Source::image, &Copies::Source::level, &Copies::Source::layer,
                       &Copies::Source::width, &Copies::Source::height, &Copies::Source::format}) {
        auto changed = first;
        ++(changed.*field);
        CHECK_FALSE(copies.get(10, changed, copy));
    }
    auto recycled = first;
    ++recycled.id;
    CHECK_FALSE(copies.get(10, recycled, copy));
    CHECK_FALSE(copies.get(10, second, [](unsigned&) { return false; }));
    CHECK(copies.get(10, first, copy) == view);
    CHECK(*view == 1);
    REQUIRE(copies.get(10, second, copy));
    CHECK(made == 2);
}

TEST_CASE("the session limit binds both new programs and edited shaders while existing variants remain usable") {
    VariantCache<unsigned> cache;
    auto code = [](uint32_t n) { return std::make_shared<const std::vector<uint32_t>>(1, n); };
    auto* first = cache.acquire({11, 0, 7, code(0)});
    REQUIRE(first);
    *first = 19;
    for (size_t i = 1; i < kSessionVariants; ++i)
        REQUIRE(cache.acquire({11, 0, 7, code(uint32_t(i))}));
    CHECK_FALSE(cache.acquire({11, 0, 7, code(999)}));
    CHECK_FALSE(cache.acquire({12, 0, 7, code(0)}));
    CHECK_FALSE(cache.acquire({11, 1, 7, code(0)}));
    CHECK(cache.size() == kSessionVariants);
    CHECK(cache.acquire({11, 0, 7, code(0)}) == first);
    CHECK(*first == 19);
}

TEST_CASE("material module keys compare the exact code, program and source variant") {
    const auto a = std::make_shared<const std::vector<uint32_t>>(1, 42);
    const auto b = std::make_shared<const std::vector<uint32_t>>(1, 43);
    std::unordered_set<Key, Hash> modules;
    CHECK(modules.insert({11, 0, 7, a}).second);
    CHECK_FALSE(modules.insert({11, 0, 7, a}).second);
    CHECK_FALSE(modules.insert({11, 0, 7, std::make_shared<const std::vector<uint32_t>>(*a)}).second);
    CHECK(modules.insert({11, 0, 7, b}).second); // same digest, different words
    CHECK(modules.insert({11, 0, 8, a}).second);
    CHECK(modules.insert({11, 1, 7, a}).second);
    CHECK(modules.insert({12, 0, 7, a}).second);
}

TEST_CASE("a material cannot reuse the source or a GI/reflection/coat pipeline") {
    const auto mark = [](int bits) { return 0x5254000000004c49ull ^ uint64_t(bits) << 48; };
    const auto lit = [&](uint64_t base, int bits) { return base ^ mark(bits); };
    std::unordered_set<uint64_t> used;
    // Force the first seven candidates to collide with the reserved states.
    const Key key{11, 0, 7, {}};
    const uint64_t first = claim(key, used, mark);
    used.clear();
    CHECK(claim(key, used, [first](int bits) { return first + bits - 1; }) == first + 7);
    used.clear();
    for (uint64_t base : {0ull, 1ull, 0x8400000000000000ull, 0xffffffffffffffffull}) {
        CHECK(lit(base, 1) == (base ^ 0x5255000000004c49ull));
        CHECK(lit(base, 2) == (base ^ 0x5256000000004c49ull));
        CHECK(lit(base, 3) == (base ^ 0x5257000000004c49ull));
        for (uint64_t shader : {0ull, 1ull, 4ull, 5ull, 0xffffffffffffffffull}) {
            const auto before = used.size();
            const uint64_t id = claim({11, base, shader, {}}, used, mark);
            CHECK(id != base);
            for (int row = 1; row <= 7; ++row) CHECK(id != lit(base, row));
            CHECK(id != claim({11, base, shader, {}}, used, mark)); // colliding digest
            CHECK(used.size() == before + 2);
        }
    }
}
