// (longshot) The player's settings on Direct3D 12: the game's settings snapshot (game/settings_abi.h), handed over through
// LsVkRenderer.settings_apply as the Vulkan back end takes it (gpu/vk/settings), read where a value is used. The game owns
// every setting and every rule; this back end writes nothing back. d3d_settings.cpp.
#pragma once

#include <cstdint>
#include <string>

#include "../../game/game.h"   // (LsSettings; LsCapabilities, LsStartupView and the rest: game/settings_caps.h)

namespace d3d {

/// LsVkRenderer.settings_apply: the game's latest snapshot and the run's first, each kept by the game for the run. 1 taken,
/// 0 refused (a snapshot of another size). Any thread
int settings_take(const LsSettings* now, const LsSettings* at_start);
/// The latest snapshot; before the first, every field 0. Any thread
const LsSettings& settings_now();
/// The settings as the run started (the rows that apply at the next start read these), else settings_now's
const LsSettings& settings_at_start();
std::string options_summary();
bool options_xess();
bool options_xess_native();
bool options_fsr3();
bool options_upscaler_off();
int options_framegen();
/// The share of the output the game draws its 3D at, in 1/10000: the Render resolution row under the Upscaler row's engine, in
/// the twelfths the game takes (gpu/vk/vk_drs.cpp effective_resolution_scale). Auto is the full size: no dynamic resolution here
int options_render_scale();
/// The texture LOD bias added to the samplers the game biases below 0, for that share (gpu/vk/vk_draw.cpp upscale_lod_bias)
float options_texture_bias();
void options_vsync_present(int row, bool tearing, unsigned* sync, bool* tear);
int fg_note_for(int v, int fg, bool xess);
void options_vsync_now(bool tearing, unsigned* sync, bool* tear);
bool options_xell();
bool options_framegen_env();
bool options_menu_open();
void options_note_made_frames(int n);

// (d3d_caps.cpp) what this PC can run and what the back end does now, for the game's settings pages (game/settings_caps.h),
// and the refresh of the window's display in mHz (0 not known). Any thread
int caps_fill(LsCapabilities* out);
int status_fill(LsRendererStatus* out);
int display_mhz();
// (d3d_fps.cpp) the frame statistics the fps-counter mod reads (LsVkRenderer.frame_stats, frame_samples). Any thread
int stats_fill(LsFrameStats* out, int detail);
int samples_fill(LsStatsColumn* out, int cap, int64_t since_ns);
// (d3d_startup.cpp) the start-up screen's view (LsVkRenderer.startup_view): never on here; the version, a run's name and
// the menu's language, which the game reads for the Insert menu's banner and its language. Any thread
int startup_fill(LsStartupView* out);
const char* menu_lang_code(int menu_language, const char* played);
/// The menu's language now (menu_lang_code of the row and the host's language), for the status and the start-up view
const char* menu_lang_now();
/// The Menu language and Game language rows' choices, each language by its own name (d3d_startup.cpp)
void lang_lists(LsCapabilities* out);

}  // namespace d3d
