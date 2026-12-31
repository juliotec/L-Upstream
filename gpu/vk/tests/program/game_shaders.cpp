// The list of a game's shader programs (gpu/vk/game_shaders.h): its lines, every package's own list, and each role documented.
#include "check.h"
#include "source_text.h"
#include <filesystem>
#include <set>
#include "gpu/vk/game_shaders.h"

using namespace lsvk::game_shaders;

TEST_CASE("a list is its lines, with or without their comments") {
    const Table t = parse("# a comment; with a semicolon\naa-weights 00000000000000aa   # why\n\r\n  aa-weights 00000000000000bb;aa-weights 00000000000000cc");
    CHECK(t.wrong.empty());
    REQUIRE(t.size() == 3);
    CHECK(t.roles({0xaa}) == bit(Role::AaWeights));
    CHECK(t.roles({1, 0xcc, 2}) == bit(Role::AaWeights));
    CHECK(t.roles({1, 0}) == 0);
    CHECK(t.find(Role::AaWeights, 0xbb) == &t.of(Role::AaWeights)[1]);
    CHECK(t.find(Role::AaWeights, 0xbc) == nullptr);
    CHECK(parse("").size() == 0);
}

TEST_CASE("a line that is none is left out and said") {
    for (const char* line : {"no-such-role 00000000000000aa", "aa-weights", "aa-weights aa", "aa-weights 0000000000000000",
                             "aa-weights 00000000000000AA", "aa-weights 00000000000000aa more"}) {
        CAPTURE(line);
        const Table t = parse(std::string(line) + "\naa-weights 00000000000000bb");
        CHECK(t.size() == 1);
        REQUIRE(t.wrong.size() == 1);
        CHECK(t.wrong[0] == line);
    }
}

TEST_CASE("a role's values are read in its order, all of them, decimal or hex") {
    const Table t = parse("uv-scroll 00000000000000aa time=10:80 speed-a=12:74 speed-b=12:75;light-mask 00000000000000bb light=0x40 rays=143360;"
                          "terrain-layer 00000000000000cc height=-0.05");
    CHECK(t.wrong.empty());
    REQUIRE((t.find(Role::UvScroll, 0xaa) && t.find(Role::LightMask, 0xbb) && t.find(Role::TerrainLayer, 0xcc)));
    CHECK(t.find(Role::UvScroll, 0xaa)->values == std::vector<float>{10, 80, 12, 74, 12, 75});
    CHECK(t.find(Role::LightMask, 0xbb)->values == std::vector<float>{64, 143360});
    CHECK(t.find(Role::TerrainLayer, 0xcc)->values == std::vector<float>{-0.05f});
    for (const char* values : {"", " light=0x40", " rays=1 light=2", " light=1 rays=", " light=1:2 rays=3", " light=1 rays=2x", " light=1 rays=2 rays=2"})
        CHECK_MESSAGE(parse("light-mask 00000000000000bb" + std::string(values)).wrong.size() == 1, values);
}

TEST_CASE("a package's own line keeps its tag and all its numbers, whatever their names") {
    const Table t = parse("own:mist 00000000000000aa at=0x40 far=2.5;own: 00000000000000bb;own 00000000000000bb;own:mist 00000000000000bb at;own:mist 00000000000000bb =1");
    CHECK(t.wrong.size() == 4);
    REQUIRE(t.size() == 1);
    const Entry* e = t.own({0, 0xaa});
    REQUIRE(e);
    CHECK(e->tag == "mist");
    CHECK(e->values == std::vector<float>{64, 2.5f});
    CHECK(t.own({0xbb, 0}) == nullptr);
    CHECK(t.translation() != parse("own:rain 00000000000000aa at=0x40 far=2.5").translation());
}

TEST_CASE("the translation's stamp is of the roles that change one alone") {
    CHECK(parse("").translation() == 0);
    CHECK(parse("aa-weights 00000000000000aa").translation() == 0);
    const uint64_t one = parse("upscaler 00000000000000aa").translation();
    CHECK(one != 0);
    CHECK(parse("aa-weights 00000000000000bb;upscaler 00000000000000aa").translation() == one);
    CHECK(parse("upscaler 00000000000000ab").translation() != one);
    CHECK(parse("upscaler-full 00000000000000aa").translation() != one);
    CHECK(parse("own:x 00000000000000aa a=1").translation() != parse("own:x 00000000000000aa a=2").translation());
}

TEST_CASE("every package's list is one, and names a program once for a role") {
    for (const auto& game : std::filesystem::directory_iterator(repo_path("games"))) {
        if (!std::filesystem::is_regular_file(game.path() / "shaders.txt")) continue;
        const std::string file = "games/" + game.path().filename().string() + "/shaders.txt";
        CAPTURE(file);
        const Table t = parse(read_repo_file(file));
        CHECK(t.size() > 0);
        for (const auto& line : t.wrong) CHECK_MESSAGE(false, line);
        for (size_t role = 0; role < std::size(kRoles); role++) {
            std::set<uint64_t> seen;
            for (const Entry& e : t.programs[role]) CHECK_MESSAGE(seen.insert(e.key).second, kRoles[role].word);
        }
    }
}

TEST_CASE("each role is in the reference page") {
    const std::string page = read_repo_file("docs/dev/reference/game-shaders.md");
    for (const RoleInfo& r : kRoles) CHECK_MESSAGE(page.find("| `" + std::string(r.word) + "` |") != page.npos, r.word);
}
