// Where the grass is (shaders/population.comp's populate_patch, ring limit and tile cull, cut, as C++, with the circles
// ../src/lib.rs gives them): round Link with the game's camera a few metres behind him, at any Distance; in front of a camera
// away from him; and with the camera between, a circle at each, thinned. Measured from the camera alone, a reach shorter
// than the camera is behind Link leaves his feet bare (a custom Distance of 5 with the camera 8 behind) and thins the ground
// ahead of him (Low, 20, with the camera 8 behind); measured from one point sliding between them, a short reach leaves
// both bare.
#include "check.h"
#include "source_text.h"
#include "std_all.h"
#include <bit>
#include <concepts>
#include <numeric>
#include <sstream>
#include <tuple>
#include <utility>
using uint = unsigned;
#include "cut/population_constants.inc"

namespace {
struct alignas(8) vec2 {   // (aligned as in the shader's push constants)
    float x = 0, y = 0;
    vec2() = default;
    vec2(float a, float b) : x(a), y(b) {}
};
struct uvec2 {
    uint x, y;
    uvec2(uint a, uint b) : x(a), y(b) {}
};
// The two circles' places and Link's share, with the camera at `camera` and Link at `link`. The share is ../src/population.rs
// player_share, at each 5 cm from 10 to 20 apart: the table its own test writes and checks.
struct Circles {
    vec2 link, camera;
    float link_weight;
};
Circles circles_of(vec2 camera, vec2 link) {
    static const std::vector<float> shares = [] {
        std::istringstream in(read_repo_file("games/oot/renderer/tests/shares.txt"));
        return std::vector<float>(std::istream_iterator<float>(in), {});
    }();
    REQUIRE(shares.size() == 201);
    const float steps = (std::hypot(camera.x - link.x, camera.y - link.y) - 10.0f) * 20.0f;
    const float share = steps <= 0 ? 1.0f : steps >= 200 ? 0.0f : shares[std::lround(steps)];
    return {share > 0.0f ? link : camera, share < 1.0f ? camera : link, share};
}

vec2 operator/(vec2 v, float s) { return {v.x / s, v.y / s}; }
vec2 operator-(vec2 a, vec2 b) { return {a.x - b.x, a.y - b.y}; }
vec2 operator+(vec2 v, float s) { return {v.x + s, v.y + s}; }
vec2 operator+(vec2 a, vec2 b) { return {a.x + b.x, a.y + b.y}; }
vec2 operator*(vec2 v, float s) { return {v.x * s, v.y * s}; }
uint floatBitsToUint(float v) { return std::bit_cast<uint>(v); }
float uintBitsToFloat(uint v) { return std::bit_cast<float>(v); }
vec2 uintBitsToFloat(uvec2 v) { return {uintBitsToFloat(v.x), uintBitsToFloat(v.y)}; }
vec2 floor(vec2 v) { return {std::floor(v.x), std::floor(v.y)}; }
float floor(float x) { return std::floor(x); }
vec2 abs(vec2 v) { return {std::fabs(v.x), std::fabs(v.y)}; }
float distance(vec2 a, vec2 b) { return std::hypot(a.x - b.x, a.y - b.y); }
float dot(vec2 a, vec2 b) { return a.x * b.x + a.y * b.y; }
float mix(float a, float b, float t) { return a * (1.0f - t) + b * t; }
vec2 mix(vec2 a, vec2 b, float t) { return {mix(a.x, b.x, t), mix(a.y, b.y, t)}; }
float ceil(float x) { return std::ceil(x); }
float clamp(float x, float lo, float hi) { return std::clamp(x, lo, hi); }
vec2 clamp(vec2 v, vec2 lo, vec2 hi) { return {clamp(v.x, lo.x, hi.x), clamp(v.y, lo.y, hi.y)}; }
float max(float a, float b) { return std::max(a, b); }
template <std::floating_point A, std::floating_point B>   // (a literal of GLSL is a double here)
float min(A a, B b) { return std::min(float(a), float(b)); }
uint min(uint a, uint b) { return std::min(a, b); }
uint atomicAdd(uint& at, uint value) { const uint was = at; at += value; return was; }
uint bitfieldReverse(uint v) {
    uint r = 0;
    for (int i = 0; i < 32; ++i) r |= ((v >> i) & 1u) << (31 - i);
    return r;
}

uint counts[ring_capacity]{}, offsets[ring_capacity]{};
uint end_ring = 0, demand = 0, dispatch_words[4]{}, blades[4096]{};
struct {   // (the atlas: a tile, its origin, where its patches begin and all there are, then those)
    std::vector<uint> words;
    size_t length() const { return words.size(); }
    uint operator[](uint at) const { return words[at]; }
} terrain;
uint demanded() { return demand; }
struct {   // (the shader's push constants)
#include "cut/population_push_block.inc"
} pc;
#include "cut/population_fns.inc"
#include "cut/population_limits.inc"
#include "cut/population_patch.inc"
#include "cut/population_growth.inc"


// A preset's grass, or a custom one: Density, Distance, Fade start (game/crates/api/src/settings/sim_turf.rs), on
// Hyrule Field's pitch.
void preset(uint density, float reach, float fade_start) {
    pc.pitch = 0.25f;
    pc.reach = reach;
    pc.fade_start_fraction = fade_start;
    pc.quota = density;
    pc.fade_power = 1.25f;
    pc.patch_radius_min = 0.0f;
    pc.patch_radius_step = 1.0f / 255.0f;
    pc.inverse_reference_radius = 1.0f;
}

void use(Circles c) { pc.link = c.link, pc.camera = c.camera, pc.link_weight = c.link_weight; }

// The blades of one full-size patch at pos with those circles, its tile culled and its ring limited as main() has them;
// limited false: neither, what the density alone gives. `key`: the patch's place in the atlas (its rounding).
struct Patch {
    uint blades, ring;
};
Patch patch_at(vec2 pos, bool limited = true, uint key = 3) {
    pc.mode = 0;
    const float tile = 32.0f * pc.pitch;
    const vec2 origin{std::floor(pos.x / tile) * tile, std::floor(pos.y / tile) * tile};
    if (limited && !tile_in_reach(origin, tile)) return {0, 0};
    populate_patch(pos, key / 256, key % 256, key, footprint_bins - 1, limited ? rings_in_reach() : ring_capacity);
    // (the one ring it was counted in, cleared for the next patch; within the reach and the circles' distance apart)
    for (uint ring = 0; ring < 1024; ++ring)
        if (counts[ring]) return {std::exchange(counts[ring], 0u), ring};
    return {0, 0};
}
// One circle, at centre.
uint blades_from(vec2 pos, vec2 centre) {
    use({centre, centre, 1.0f});
    return patch_at(pos).blades;
}
// The same with the camera at camera and Link at link.
uint blades_at(vec2 pos, vec2 camera, vec2 link) {
    use(circles_of(camera, link));
    return patch_at(pos).blades;
}
}  // namespace

TEST_CASE("the ground round Link is his circle's with the game's camera behind him, at any Distance") {
    const vec2 link{100.0f, -40.0f};   // (facing +z: ahead of him is +z, the camera behind him at -z)
    // (a custom Distance of 5 with High's 90 blades and 15% fade start; Low, Balanced and High as they are)
    for (const auto [density, reach, fade] : {std::tuple{90u, 5.0f, 0.15f}, std::tuple{30u, 20.0f, 0.0f},
                                              std::tuple{55u, 41.0f, 0.0f}, std::tuple{90u, 50.0f, 0.15f}}) {
        preset(density, reach, fade);
        // (the game's camera about 3.8 behind him, as measured in play; farther, up to link_near)
        for (const float behind : {3.8f, 6.0f, 8.0f, 10.0f}) {
            const vec2 camera{link.x, link.y - behind};
            // (at his feet, and 1 and 2 ahead of him: erlo68's samples; then half and nine-tenths of the way to the
            // reach)
            for (const float ahead : {0.0f, 1.0f, 2.0f, reach * 0.5f, reach * 0.9f}) {
                const vec2 at{link.x, link.y + ahead};
                CHECK(blades_at(at, camera, link) == blades_from(at, link));
            }
            CHECK(blades_at(link, camera, link) >= density);
        }
    }
    // (why: measured from the camera, Distance 5 with the camera 8 behind had nothing at his feet, and Low with the
    // camera 8 behind ended 12 ahead of him)
    preset(90, 5.0f, 0.15f);
    CHECK(blades_from(link, vec2{link.x, link.y - 8.0f}) == 0);
    preset(30, 20.0f, 0.0f);
    CHECK(blades_from(vec2{link.x, link.y + 13.0f}, vec2{link.x, link.y - 8.0f}) == 0);
    CHECK(blades_at(vec2{link.x, link.y + 13.0f}, vec2{link.x, link.y - 8.0f}, link) > 0);
}

TEST_CASE("in front of a camera away from Link, the grass; round the far Link, none") {
    const vec2 link{0.0f, 0.0f};
    for (const auto [density, reach] : {std::pair{30u, 20.0f}, std::pair{55u, 41.0f}}) {   // (Low, Balanced)
        preset(density, reach, 0.0f);
        // (Hyrule Field's fly-over, about 56 from Link; the free camera at 30 and 45)
        for (const float away : {30.0f, 45.0f, 56.0f}) {
            const vec2 camera{0.0f, away};
            CHECK(blades_at(vec2{0.0f, away + 1.5f}, camera, link) >= density / 2);
            CHECK(blades_at(vec2{1.0f, away - 2.0f}, camera, link) >= density / 2);
            if (away > reach) CHECK(blades_at(link, camera, link) == 0);
        }
    }
}

TEST_CASE("with the camera between near and away, Link's feet or the ground under the camera keep about half their grass") {
    const vec2 link{100.0f, -40.0f};
    // (custom Distances of 1 and 5, Low, Balanced)
    for (const auto [density, reach, fade] : {std::tuple{55u, 1.0f, 0.0f}, std::tuple{90u, 5.0f, 0.15f},
                                              std::tuple{30u, 20.0f, 0.0f}, std::tuple{55u, 41.0f, 0.0f}}) {
        preset(density, reach, fade);
        uint least = density;
        for (int cm = 800; cm <= 2200; cm += 5) {
            const vec2 camera{link.x + 0.6f * cm / 100.0f, link.y - 0.8f * cm / 100.0f};
            least = std::min(least, std::max(blades_at(link, camera, link), blades_at(camera, camera, link)));
        }
        CHECK(least * 100 >= density * 45);
    }
}

TEST_CASE("between, the ring limit and the tile cull leave out no grass, and the two circles draw hardly more than one") {
    const vec2 link{3.0f, -5.0f};
    for (const auto [density, reach, fade] : {std::tuple{90u, 5.0f, 0.15f}, std::tuple{30u, 20.0f, 0.0f}}) {
        preset(density, reach, fade);
        for (const float away : {9.0f, 11.0f, 13.0f, 15.0f, 17.0f, 19.0f, 21.0f}) {
            const vec2 camera{link.x + 0.8f * away, link.y + 0.6f * away};
            const Circles both = circles_of(camera, link);
            uint64_t drawn = 0, wanted = 0, one = 0;
            uint key = 0;
            for (float x = link.x - reach - 1.0f; x < link.x + away + reach; x += 0.5f)
                for (float z = link.y - reach - 1.0f; z < link.y + away + reach; z += 0.5f, ++key) {
                    use(both);
                    drawn += patch_at({x, z}, true, key).blades;
                    wanted += patch_at({x, z}, false, key).blades;
                    use({link, link, 1.0f});
                    one += patch_at({x, z}, false, key).blades;
                }
            CHECK(drawn == wanted);
            CHECK(drawn <= one + one / 20);   // (the rounding to whole blades, the grid's step, and those that come earlier: one circle has no more than whole)
        }
    }
}

TEST_CASE("as the camera goes away, no place's grass jumps, nor the ring it is cut by") {
    const vec2 link{100.0f, -40.0f};
    // (Low and Balanced; the places: his feet, half way, where the camera starts and ends, beside the way between them)
    for (const auto [density, reach] : {std::pair{30u, 20.0f}, std::pair{55u, 41.0f}}) {
        preset(density, reach, 0.0f);
        for (const vec2 place : {link, vec2{100.0f, -32.5f}, vec2{100.0f, -30.0f}, vec2{100.0f, -20.0f}, vec2{106.0f, -28.0f}}) {
            Patch before{};
            uint most_blades = 0, most_rings = 0;
            for (int cm = 800; cm <= 2200; cm += 5) {
                use(circles_of({link.x, link.y + cm / 100.0f}, link));
                const Patch now = patch_at(place);
                if (cm > 800 && now.blades && before.blades) {
                    most_blades = std::max(most_blades, std::max(now.blades, before.blades) - std::min(now.blades, before.blades));
                    most_rings = std::max(most_rings, std::max(now.ring, before.ring) - std::min(now.ring, before.ring));
                }
                before = now;
            }
            CHECK(most_blades <= 1);
            CHECK(most_rings <= 1);
        }
    }
}

TEST_CASE("a blade grows out of the ground over the last sixth of the reach of the circle that is nearer") {
    preset(55, 41.0f, 0.0f);
    use(circles_of({0.0f, -4.0f}, {0.0f, 0.0f}));
    CHECK((edge_growth({0.0f, 0.0f}) == 1.0f && edge_growth({34.0f, 0.0f}) == 1.0f));
    float last = 1.0f;
    for (int cm = 3400; cm <= 4100; ++cm) {
        const float growth = edge_growth({0.0f, cm / 100.0f});
        CHECK((growth <= last && last - growth < 0.0016f));
        last = growth;
    }
    CHECK(last == 0.0f);
    use(circles_of({0.0f, 15.0f}, {0.0f, 0.0f}));
    CHECK((edge_growth({0.0f, 45.0f}) == 1.0f && edge_growth({0.0f, -30.0f}) == 1.0f && edge_growth({0.0f, 55.0f}) < 0.2f));
}

TEST_CASE("as the camera goes away, no blade's length jumps where a circle comes or goes") {
    const vec2 link{100.0f, -40.0f};
    for (const float reach : {5.0f, 10.0f, 20.0f, 41.0f}) {
        preset(55, reach, 0.0f);
        for (float ahead = -reach; ahead <= 20.0f + reach; ahead += 0.5f) {   // (on the line between them, and past both)
            float before = 0.0f;
            for (int cm = 800; cm <= 2200; cm += 5) {
                use(circles_of({link.x, link.y + cm / 100.0f}, link));
                const float growth = edge_growth({link.x, link.y + ahead});
                // (the edge itself moves with the camera: 6 / reach a unit; the share by 0.15 a unit at most, twice that here)
                if (cm > 800) CHECK(std::fabs(growth - before) <= 0.05f * (6.0f / reach + 0.32f));
                before = growth;
            }
        }
    }
}

namespace {
// The blades of a patch and the parts of their lengths they are drawn with, by their numbers: the list written (Write), its
// records as the game makes them, a blade a little off its patch's middle, and those shortened (Grow).
std::vector<float> lengths_at(vec2 pos, uint tile_byte_x, uint tile_byte_z, uint patch) {
    const float tile = 32.0f * pc.pitch;
    const vec2 in_tile = horizontal_bytes(tile_byte_x | tile_byte_z << 16) * (tile / 256.0f);
    REQUIRE(distance(pos, in_tile + floor(pos / tile) * tile) < 0.001f);
    pc.mode = 2, pc.list_base = 0, end_ring = ring_capacity;
    std::fill_n(offsets, 512, 0u);   // (the rings of a reach of 100 and more)
    std::fill_n(blades, 320, ~0u);
    populate_patch(pos, 0, patch, patch, footprint_bins - 1, ring_capacity);
    std::vector<uint> placements;
    for (uint i = 0; blades[2 * i] != ~0u; ++i) placements.push_back(blades[2 * i + 1]);

    pc.tile_count = 1, pc.terrain_base = 0;
    terrain.words.assign(11 + 3 * (patch + 1), 0u);
    terrain.words[11 + 3 * patch] = tile_byte_x | tile_byte_z << 16;
    terrain.words[11 + 3 * patch + 1] = 255u << 16;
    pc.budget = dispatch_words[3] = uint(placements.size());
    for (uint i = 0; i < placements.size(); ++i) {
        uint* record = blades + 12 * i;
        record[2] = (placements[i] >> 16) << 8 | (placements[i] & 0xffffu);
        record[4] = floatBitsToUint(pos.x + 0.1f), record[6] = floatBitsToUint(pos.y - 0.1f), record[7] = floatBitsToUint(1.0f);
        grow(i);
    }
    std::vector<float> lengths(placements.size());
    for (uint i = 0; i < placements.size(); ++i) {
        const uint placement = placements[i] & 0xffffu;
        lengths.at((placement & ~31u) | bitfieldReverse(placement & 31u) >> 27) = uintBitsToFloat(blades[12 * i + 7]);
    }
    return lengths;
}
// The most a blade of either kind of patch grows from one of the frames to the next, a blade that was not there from nothing
struct Growth {
    float most = 0.0f;
    std::vector<float> before;
    void frame(std::vector<float> now, bool first) {
        for (size_t i = 0; !first && i < now.size(); ++i) most = std::max(most, now[i] - (i < before.size() ? before[i] : 0.0f));
        before = std::move(now);
    }
};
const vec2 patch_place{2.0f * 8.0f + 100.0f / 32.0f, -8.0f + 57.0f / 32.0f};   // (bytes 100 and 57 of a tile of 8)
}  // namespace

TEST_CASE("walking in, each blade grows from nothing: none appears whole between two frames") {
    // (a tester's grass on Windows, then the longest reach, Balanced and Low; a run at 30 frames a second, and at 120)
    for (const auto [density, reach] : {std::pair{150u, 6.0f}, std::pair{150u, 100.0f}, std::pair{55u, 41.0f}, std::pair{30u, 20.0f}})
        for (const float fade_start : {0.0f, 0.2f, 0.43f})
            for (const float power : {1.25f, 3.25f})
                for (const float step : {0.25f, 0.06f}) {
                    if (power > 1.25f && reach < 20.0f) continue;   // (so short a reach never has too many blades)
                    preset(density, reach, fade_start);
                    pc.fade_power = power;
                    for (uint patch = 0; patch < 9; ++patch) {
                        Growth growth;
                        for (float away = reach + 1.0f; away > 0.0f; away -= step) {
                            const vec2 link{patch_place.x - away, patch_place.y + 0.3f};
                            use({link, link, 1.0f});
                            growth.frame(lengths_at(patch_place, 100, 57, patch), away > reach);
                        }
                        CHECK(growth.before.size() * 10 >= density * 8);
                        CHECK(growth.most <= std::max(0.12f, step * 1.1f + 0.02f));
                    }
                }
}

TEST_CASE("where the density is whole every blade is, and in the fade there is as much grass as the fade says") {
    for (const auto [density, reach, fade_start] : {std::tuple{150u, 6.0f, 0.43f}, std::tuple{150u, 6.0f, 0.0f}, std::tuple{55u, 41.0f, 0.0f}, std::tuple{30u, 20.0f, 0.0f}, std::tuple{90u, 50.0f, 0.15f}}) {
        preset(density, reach, fade_start);
        use({patch_place, patch_place, 1.0f});
        CHECK((lengths_at(patch_place, 100, 57, 3) == std::vector<float>(density, 1.0f)));
        for (const float part : {0.5f, 0.6f, 0.7f, 0.8f}) {
            const vec2 link{patch_place.x - part * reach, patch_place.y};
            use({link, link, 1.0f});
            const std::vector<float> lengths = lengths_at(patch_place, 100, 57, 3);
            const float grass = std::accumulate(lengths.begin(), lengths.end(), 0.0f), said = density_at(part);
            CHECK(std::fabs(grass - said) <= 0.12f * density);
            CHECK(lengths.size() <= said / (1.0f - growing_part()) + 1.0f);
        }
    }
}

TEST_CASE("as the camera goes away and comes back, no blade appears whole") {
    for (const auto [density, reach, fade_start] : {std::tuple{150u, 6.0f, 0.43f}, std::tuple{55u, 41.0f, 0.0f}, std::tuple{90u, 50.0f, 0.15f}})
        for (const float beside : {0.0f, 4.0f, 12.0f, 18.0f}) {
            preset(density, reach, fade_start);
            const vec2 link{patch_place.x - beside, patch_place.y};
            Growth out, back;
            for (int cm = 800; cm <= 2200; cm += 10) {
                use(circles_of({link.x + cm / 100.0f, link.y}, link));
                out.frame(lengths_at(patch_place, 100, 57, 3), cm == 800);
            }
            for (int cm = 2200; cm >= 800; cm -= 10) {
                use(circles_of({link.x + cm / 100.0f, link.y}, link));
                back.frame(lengths_at(patch_place, 100, 57, 3), cm == 2200);
            }
            CHECK((out.most <= 0.25f && back.most <= 0.25f));
        }
}

TEST_CASE("as the fade eases back by its steps, no blade appears whole") {
    for (const auto [density, reach] : {std::pair{150u, 100.0f}, std::pair{150u, 50.0f}, std::pair{55u, 41.0f}})
        for (const float fade_start : {0.0f, 0.43f})
            for (const float part : {0.1f, 0.5f, 0.7f, 0.9f}) {
                preset(density, reach, fade_start);
                const vec2 link{patch_place.x - part * reach, patch_place.y};
                use({link, link, 1.0f});
                Growth growth;
                // (../src/population.rs AutoFade::exponent)
                for (float power = 9.25f; power > 1.25f; power -= 0.25f * power / std::max(reach, 6.0f)) {
                    pc.fade_power = power;
                    growth.frame(lengths_at(patch_place, 100, 57, 3), power == 9.25f);
                }
                CHECK(growth.most <= 0.12f);
            }
}
