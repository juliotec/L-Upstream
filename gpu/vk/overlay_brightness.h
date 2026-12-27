// (longshot) HDR-only brightness multiplier for Longshot's own overlays (Insert menu, mod UI, FPS counter),
// leaving Nintendo's game HUD and 3D scene untouched. 0 (unset/zero-init) and 100 keep paper white bit-identical.
#pragma once

#include <algorithm>

namespace mkwvk::paint {

constexpr float overlay_white_nits(int paper_white_nits, int overlay_brightness_pct) {
    const int clamped_white = std::clamp(paper_white_nits, 80, 400);
    if (overlay_brightness_pct <= 0 || overlay_brightness_pct >= 100) return (float)clamped_white;
    const int clamped_pct = std::clamp(overlay_brightness_pct, 40, 100);
    return (float)(clamped_white * clamped_pct) / 100.0f;
}

} // namespace mkwvk::paint
