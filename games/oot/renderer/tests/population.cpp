// The grass's blades (shaders/population.comp's functions, cut, as C++): the fade from its start to the reach, a footprint's
// blades by its area, and the rings the budget has room for with the dispatch they make.
#include "check.h"
#include "std_all.h"
#include <array>
using uint = unsigned;
#include "cut/population_constants.inc"
uint counts[ring_capacity]{}, offsets[ring_capacity]{};
uint end_ring, demand, dispatch_words[4]{};
struct {
    uint quota, budget;
    float fade_start_fraction;
    float patch_radius_min, patch_radius_step, inverse_reference_radius;
    uint dispatch_base;
    float fade_power = 1.0f;
} pc;
float clamp(float x, float lo, float hi) { return std::clamp(x, lo, hi); }
float max(float a, float b) { return std::max(a, b); }
#include "cut/population_fns.inc"

TEST_CASE("the fade, the footprints and the budget's rings") {
    pc = {80, 10000000, 0.25f};
    for (float reach : {64.0f, 100.0f}) {
        CHECK((density_at(0.0f) == 80.0f));
        CHECK((density_at((reach * 0.25f) / reach) == 80.0f));
        CHECK((density_at((reach * 0.625f) / reach) == 40.0f));
        CHECK((density_at(1.0f) == 0.0f));
    }
    pc.fade_start_fraction = 0.0f;
    CHECK((density_at(0.5f) == 40.0f));
    CHECK((density_at(1.1f) == 0.0f));
    pc.fade_start_fraction = 0.25f;
    pc.fade_power = 3.0f;
    CHECK((density_at(0.2f) == 80.0f && density_at(0.25f) == 80.0f));
    CHECK((density_at(0.625f) == 10.0f && density_at(1.0f) == 0.0f));
    pc.fade_power = 1.0f;

    const auto requested = [](float fade_start) {
        pc.fade_start_fraction = fade_start;
        uint count = 0;
        for (uint n = 0; n < 86; ++n) {
            const float d = (float(n) + 0.5f) / 86.0f;
            for (uint dither = 0; dither < dither_bins; ++dither)
                count += blade_count(footprint_density(density_at(d), footprint_bins - 1), dither);
        }
        return count;
    };
    constexpr float fade_start = 0.43f;   // (Max's)
    pc.fade_power = 1.25f;
    const uint near_fade = requested(0.06f);
    const uint far_fade = requested(fade_start);
    CHECK((near_fade < far_fade * 4 / 5));
    pc.fade_start_fraction = 0.0f;
    CHECK((density_at(0.0f) == 80.0f && density_at(0.01f) < 80.0f && density_at(1.0f) == 0.0f));

    // A narrow footprint uses a quarter of the blades for half the radius.
    pc.patch_radius_min = 0.0f;
    pc.patch_radius_step = 0.8f / 255.0f;
    pc.inverse_reference_radius = 2.5f;
    pc.quota = 80;
    const uint half_radius = footprint_bin(64);
    const uint full_radius = footprint_bin(128);
    const uint smallest = footprint_bin(1);
    CHECK((full_radius == footprint_bins - 1));
    CHECK((blade_count(footprint_density(80.0f, full_radius), 0) == 80));
    CHECK((blade_count(footprint_density(80.0f, half_radius), 0) == 20));
    CHECK((blade_count(footprint_density(80.0f, smallest), 0) == 10));
    CHECK((blade_count(footprint_density(40.0f, smallest), 0) == 5));
    CHECK((blade_count(footprint_density(0.0f, smallest), dither_bins - 1) == 0));
    CHECK((blade_count(footprint_density(0.0f, half_radius), dither_bins - 1) == 0));
    pc.quota = 150;
    pc.fade_start_fraction = fade_start;
    CHECK((blade_count(footprint_density(density_at(fade_start), full_radius), 0) == 150));
    CHECK((density_at(0.5f) < 150.0f));
    CHECK((blade_count(footprint_density(density_at((fade_start + 1.0f) * 0.5f), full_radius), 0) == 63));
    CHECK((density_at(1.0f) == 0.0f));
    CHECK((blade_count(footprint_density(density_at(fade_start), smallest), 0) == 18));
    pc.quota = 16;
    CHECK((blade_count(footprint_density(16.0f, smallest), 0) == 5));
    pc.quota = 3;
    CHECK((blade_count(footprint_density(3.0f, smallest), 0) == 3));
    pc.quota = 0;
    CHECK((footprint_density(0.0f, smallest) == 0.0f));

    counts[0] = 65;
    counts[2] = 45;
    counts[3] = 3;
    for (const auto& [budget, rings, blades] : {std::array{113u, 4u, 113u}, std::array{110u, 3u, 110u},
                                               std::array{109u, 2u, 65u}, std::array{64u, 0u, 0u}}) {
        pc.budget = budget;
        std::fill_n(offsets, 4, UINT32_MAX);
        assign_ring_offsets(4);
        CHECK((demand == 113 && end_ring == rings));
        CHECK((dispatch_words[0] == (blades + 63) / 64 && dispatch_words[3] == blades));
        uint first = 0;
        for (uint ring = 0; ring < 4; ++ring) {
            CHECK((offsets[ring] == (ring < rings ? first : UINT32_MAX)));
            first += counts[ring];
        }
    }
}
