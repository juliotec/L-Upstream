// The headset's reticle beside the mods' shapes (world_list.h make, world_layer.h build, compiled as they are). A correct run:
// whatever the mods draw, the reticle's picture, its count and the count's shadow are in the list and in the quads, and the
// mods have all they had without it.
#include "check.h"
#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <iterator>
#include <string>
#include <unordered_map>
#include <vector>
#include "game/game.h"
#include "gpu/vk/mod_world.h"

#include "cut/world_list_room.inc"
}  // namespace world_list
#include "cut/world_build_room.inc"
}  // namespace world_layer

namespace {
constexpr uint32_t kMods = LSVK_WORLD_ITEMS, kImages = LSVK_WORLD_IMAGES;
constexpr uint32_t kCount = 2;   // (the letters of the count, "50")
uint8_t white[4] = {255, 255, 255, 255};

GameWorldDraw shape(uint32_t kind, uint32_t occlude) {
    GameWorldDraw d{};
    d.id = 1, d.shape = kind, d.occlude = occlude, d.size = 1, d.width = 2;
    d.color[3] = 1;
    return d;
}
GameWorldDraw picture(uint64_t id, uint32_t occlude) {
    GameWorldDraw d = shape(GAME_WORLD_BILLBOARD, occlude);
    d.image = white, d.image_w = d.image_h = 1, d.image_id = id;
    return d;
}
/// The reticle as the game side lists it: its picture, the count's shadow, the count
std::vector<GameWorldDraw> reticle() {
    std::vector<GameWorldDraw> v{picture(1ull << 63 | 1, LSVK_WORLD_OCCLUDE_FADE_WELL)};
    for (int i = 0; i < 2; i++) {
        GameWorldDraw t = shape(GAME_WORLD_BILLBOARD, LSVK_WORLD_OCCLUDE_FADE_WELL);
        t.text = "50";
        v.push_back(t);
    }
    return v;
}
struct Made {
    world_list::Store store;
    world_list::List list;
    std::vector<world_layer::Quad> quads;
    std::vector<world_layer::Group> groups;
    uint32_t mods = 0, marks = 0;   // (the quads, by whose they are)
    bool picture = false;           // (one of them is the reticle's picture)
};
void make(Made& m, const std::vector<GameWorldDraw>& v) {
    const GameWorldList g{1, (uint32_t)v.size(), v.data()};
    world_list::make(&g, 1, m.store, m.list);
    world_layer::Glyph glyphs[world_layer::kChars];
    for (auto& k : glyphs) k = {0, 0, 10, 10, 0, 0, 12};
    world_layer::build(m.list.l, glyphs, 1024, 512, 48, 36, m.quads, m.groups);
    for (const world_layer::Group& k : m.groups)
        for (uint32_t i = k.first; i < k.first + k.count; i++) {
            const bool mark = (m.quads[i].e[1] >> world_layer::kOccludeShift & 3) == LSVK_WORLD_OCCLUDE_FADE_WELL;
            (mark ? m.marks : m.mods)++;
            m.picture |= mark && m.list.mark_image && k.texture == 1 + m.list.mark_image;
        }
}
void reticle_is_whole(const Made& m) {
    CHECK_MESSAGE(m.list.marks == 3, "expected the picture, the count and its shadow, seen ", m.list.marks);
    CHECK_MESSAGE(m.picture, "expected the reticle's picture among the quads");
    CHECK(m.list.mark_text);
    CHECK_MESSAGE(m.marks == 1 + 2 * kCount, "expected the picture and two times two letters, seen ", m.marks, " quads");
}
}  // namespace

TEST_CASE("with 64 pictures of the mods' the reticle and its count are in, and so are the 64") {
    for (const bool first : {false, true}) {
        INFO("the reticle listed ", first ? "first" : "last");
        std::vector<GameWorldDraw> v;
        for (uint32_t i = 0; i <= kImages; i++) v.push_back(picture(1000 + i, LSVK_WORLD_OCCLUDE_HIDE));   // (one too many)
        const auto r = reticle();
        v.insert(first ? v.begin() : v.end(), r.begin(), r.end());
        Made m;
        make(m, v);
        reticle_is_whole(m);
        CHECK_MESSAGE(m.mods == kImages, "expected the mods' 64, seen ", m.mods);
        CHECK_MESSAGE(m.list.dropped == 1, "expected the mods' 65th alone left out, seen ", m.list.dropped);
    }
}

TEST_CASE("with the mods' primitives at their most the reticle and its count are in, and the mods lose none") {
    for (const bool first : {false, true}) {
        INFO("the reticle listed ", first ? "first" : "last");
        std::vector<GameWorldDraw> v(kMods + 5, shape(GAME_WORLD_LINE, LSVK_WORLD_OCCLUDE_HIDE));
        const auto r = reticle();
        v.insert(first ? v.begin() : v.end(), r.begin(), r.end());
        Made m;
        make(m, v);
        reticle_is_whole(m);
        CHECK_MESSAGE(m.mods == kMods, "expected the mods' 65,536, seen ", m.mods);
        CHECK_MESSAGE(m.list.dropped == 5, "expected the mods' five past them left out, seen ", m.list.dropped);
    }
}

TEST_CASE("with the mods' letters at their most the reticle and its count are drawn") {
    // (few primitives, and more quads than a frame draws: 1,000 texts of 100 letters)
    const std::string text(100, 'x');
    GameWorldDraw t = shape(GAME_WORLD_BILLBOARD, LSVK_WORLD_OCCLUDE_HIDE);
    t.text = text.c_str();
    std::vector<GameWorldDraw> v(1000, t);
    const auto r = reticle();
    v.insert(v.end(), r.begin(), r.end());
    Made m;
    make(m, v);
    reticle_is_whole(m);
    CHECK_MESSAGE(m.mods == kMods, "expected the mods' 65,536 quads, seen ", m.mods);
}
