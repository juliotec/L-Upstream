// The textures a game's package says hold letters (vk_bank.cpp texture_letters, cut): known by the texture, whichever slots it is
// registered in and whenever, until it is released; a slot asked before the mark is asked again.
#include "check.h"
#include <atomic>
#include <cstdint>
#include <mutex>
#include <unordered_map>
#include <unordered_set>
#include <vector>
struct Tex { uint64_t serial; };
struct TexReg { Tex t{}; bool ok = false, released = false; };
static std::mutex reg_mu;
static std::vector<TexReg> tex_regs(8);
static std::unordered_map<uint64_t, std::vector<int>> regs_by_serial;
static std::unordered_set<uint64_t> letter_serials;
static std::atomic<uint32_t> slot_versions[8];
static std::atomic<uint64_t> reg_gen{1};
#include "cut/letter_marks.inc"

static void put(int id, uint64_t serial) {
    tex_regs[id] = {{serial}, true, false};
    regs_by_serial[serial].push_back(id);
}

TEST_CASE("a texture marked as letters is known in its slots until it is released") {
    put(1, 10), put(2, 11), put(3, 10);
    CHECK_FALSE(texture_holds_letters(1));
    const uint64_t gen = reg_gen;
    texture_letters(10);
    CHECK((texture_holds_letters(1) && texture_holds_letters(3) && !texture_holds_letters(2)));
    CHECK((slot_versions[1] == 1 && slot_versions[3] == 1 && slot_versions[2] == 0 && reg_gen == gen + 1));
    texture_letters(10);   // (said each time the game writes into it)
    CHECK((slot_versions[1] == 1 && reg_gen == gen + 1));
    CHECK_FALSE((texture_holds_letters(-1) || texture_holds_letters(8) || texture_holds_letters(4)));

    texture_letters(12);   // (before its registration)
    put(4, 12);
    CHECK(texture_holds_letters(4));

    texture_released(10);
    CHECK_FALSE((texture_holds_letters(1) || texture_holds_letters(3)));
    CHECK(tex_regs[1].released);
    texture_letters(0);
    CHECK(letter_serials.size() == 1);
}
