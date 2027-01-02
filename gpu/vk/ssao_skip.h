// Pure decision policy for skipping the game's SSAO compute dispatches (role `ssao` in
// games/<id>/shaders.txt) when the player turns Ambient occlusion Off.
#pragma once

namespace ssao_skip {

/// Returns true when a dispatch should be skipped and its R8 output cleared to 1.0 (unoccluded).
/// Never fires while Ambient occlusion is on (default), while ray-traced AO owns the image, or for non-SSAO roles.
inline bool should_skip(bool is_ssao_role, bool ambient_occlusion_on, bool rt_ao_on) {
    return is_ssao_role && !ambient_occlusion_on && !rt_ao_on;
}

}  // namespace ssao_skip
