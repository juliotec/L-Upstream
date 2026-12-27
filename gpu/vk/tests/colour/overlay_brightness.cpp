// HDR-only brightness multiplier for Longshot's own overlays (gpu/vk/overlay_brightness.h):
// 100% and unset (0) stay bit-identical to clamped paper white; 40-100% scales proportionally.
#include "overlay_brightness.h"

using mkwvk::paint::overlay_white_nits;

TEST_CASE("overlay_white_nits preserves paper white at 100% and unset 0") {
    CHECK(overlay_white_nits(200, 100) == 200.0f);
    CHECK(overlay_white_nits(200, 0) == 200.0f);
    CHECK(overlay_white_nits(50, 100) == 80.0f);
    CHECK(overlay_white_nits(500, 100) == 400.0f);
}

TEST_CASE("overlay_white_nits scales and clamps brightness into 40%-100%") {
    CHECK(overlay_white_nits(200, 60) == 120.0f);
    CHECK(overlay_white_nits(200, 40) == 80.0f);
    CHECK(overlay_white_nits(200, 10) == 80.0f);
    CHECK(overlay_white_nits(200, 150) == 200.0f);
    CHECK(overlay_white_nits(500, 50) == 200.0f);
    CHECK(overlay_white_nits(50, 50) == 40.0f);
}
