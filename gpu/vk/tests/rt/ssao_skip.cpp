// Pure decision policy for skipping the game's SSAO compute dispatches (ssao_skip.h)
// when the player turns Ambient occlusion Off without overwriting ray-traced AO.
#include "check.h"
#include "gpu/vk/ssao_skip.h"

TEST_CASE("ssao_skip: only SSAO-role dispatches are skipped when AO is Off and RT AO is inactive") {
    CHECK_FALSE(ssao_skip::should_skip(true, true, false));    // default On: never skip
    CHECK_FALSE(ssao_skip::should_skip(true, true, true));     // On + RT AO: never skip here
    CHECK(ssao_skip::should_skip(true, false, false));         // Off + no RT AO: skip & clear to 1.0
    CHECK_FALSE(ssao_skip::should_skip(true, false, true));    // Off + RT AO: never overwrite RT AO

    CHECK_FALSE(ssao_skip::should_skip(false, false, false));  // non-SSAO role: never skip
    CHECK_FALSE(ssao_skip::should_skip(false, true, false));
    CHECK_FALSE(ssao_skip::should_skip(false, false, true));
}
