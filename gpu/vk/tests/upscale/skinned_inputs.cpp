// What tells a skinned model in a game of any engine (skinned_inputs.h): its vertex inputs and how its vertex stage reads.
#include "gpu/vk/skinned_inputs.h"
#include "doctest.h"

#include <array>

using namespace lsvk::skinned_inputs;

TEST_CASE("the numbers of bones are whole numbers, four of them") {
    CHECK(joints(NVN_FORMAT_RGBA8UI));
    CHECK(joints(NVN_FORMAT_RGBA16UI));
    // (a colour or weights, a direction, a position, a texture's place, one number)
    for (const uint32_t f : {NVN_FORMAT_RGBA8, NVN_FORMAT_RGBA8SN, NVN_FORMAT_RGB32F, NVN_FORMAT_RG32F, NVN_FORMAT_R32UI, NVN_FORMAT_NONE})
        CHECK_FALSE(joints(f));
}

TEST_CASE("bones are read by a computed place") {
    std::array<uint32_t, 32> used{};
    used[3] = 256;   // (an object's own block, by fixed places)
    CHECK_FALSE(by_number(1u << 3, used));
    used[4] = 0x10000;
    CHECK_FALSE(by_number(1u << 3, used));   // (not declared)
    CHECK(by_number(3u << 3, used));
    for (const uint32_t slot : {0u, 12u, 13u, 15u}) {   // (the first of the 16, and the last)
        used = {}, used[3 + slot] = 0x10000;
        CHECK(by_number(1u << (3 + slot), used));
    }
    used = {}, used[19] = 0x10000;
    CHECK_FALSE(by_number(1u << 19, used));
    used = {}, used[1] = 0x10000;   // (the driver's own and the immediates are no uniform buffer)
    CHECK_FALSE(by_number(1u << 1, used));
}
