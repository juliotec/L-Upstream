// (longshot) The player's settings on Direct3D 12 (d3d_options.h): the game's snapshot, as the Vulkan back end reads it
// (gpu/vk/settings: upscaler.cpp's "dlss" row, display.cpp's "vsync", framegen.cpp's "frame_generation"), and this back end's
// own switches where the game has no row yet (RX_D3D12_XEFG, RX_D3D12_XELL). Replaces 3.x's d3d_options.cpp, which answered
// the host's option() from the Insert menu's rows: in 4.x the menu is the game's and the host asks the renderer nothing.
#include "shader_recompiler/backend/spirv/mma_layout.h"   // (task_mesh_cap)
#include "d3d_options.h"
#include "d3d_temporal.h"   // (temporal_retry)
#include "d3d_ui.h"

#include "../vk/upscaler_rows.h"
#include "../vk/xess_rules.h"   // (env_mode: RX_VK_XESS)

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>

namespace d3d {
namespace {

namespace ur = lsvk::upscaler_rows;
const LsSettings kNone{};   // (before the first snapshot: every field 0)
std::atomic<const LsSettings*> latest{nullptr};
std::atomic<const LsSettings*> first{nullptr};
std::atomic<int64_t> upscale_rows{-1};   // (the Upscaler and Render resolution rows of the last snapshot taken: settings_take)
/// A snapshot of this layout: the one game/settings_abi.h was made with (gpu/vk/settings/settings.cpp snapshot_ok)
bool snapshot_ok(const LsSettings* s) { return s && s->size == sizeof(LsSettings) && s->layout == LS_SETTINGS_LAYOUT; }
std::atomic<float> texture_bias{0.0f};   // (options_texture_bias, worked out once a snapshot: every draw's samplers ask)

}  // namespace

float texture_bias_of_rows();

int settings_take(const LsSettings* now, const LsSettings* at_start) {
    if (!snapshot_ok(now)) return 0;   // (another layout: refused, as gpu/vk/settings refuses it)
    if (snapshot_ok(at_start)) {
        // (the task programs' mesh workgroup cap for the run, as vk_coopmat.cpp coopmat_init sets it: the translator's, and
        // the program cache's stamp, translator_stamp. Once, at the first snapshot, which the host hands over before it starts
        // the renderer: the workers read it as a plain word, and each row changed in the game brings at_start again)
        if (!first.load(std::memory_order_acquire))
            Shader::Backend::SPIRV::task_mesh_cap = (uint32_t)std::max(0, at_start->task_mesh_cap);
        first.store(at_start, std::memory_order_release);
    }
    latest.store(now, std::memory_order_release);
    // (the Upscaler or the Render resolution changed: a failed Intel XeSS tries again from the next frame, as Vulkan forgets a
    // failed temporal upscaler there, gpu/vk/settings/upscaler.cpp temporal_reset_failure)
    const int64_t rows = ((int64_t)(uint32_t)now->dlss << 32) | (uint32_t)now->resolution;
    if (upscale_rows.exchange(rows) != rows) temporal_retry();
    texture_bias.store(texture_bias_of_rows(), std::memory_order_relaxed);
    return 1;
}

const LsSettings& settings_at_start() {
    const LsSettings* s = first.load(std::memory_order_acquire);
    return s ? *s : settings_now();
}

const LsSettings& settings_now() {
    const LsSettings* s = latest.load(std::memory_order_acquire);
    return s ? *s : kNone;
}

std::string options_summary() {
    const LsSettings& s = settings_now();
    char b[200];
    snprintf(b, sizeof b, "Upscaler %d, Render resolution %d, Sharpness %d, V-Sync %d, Frame generation %d (x%d), Intel XeLL %d",
             s.dlss, s.resolution, s.sharpness, s.vsync, s.frame_generation, s.frame_generation_multiplier, s.intel_xell);
    return b;
}

bool options_xess() {
    const int env = lsvk::xess_rules::env_mode(getenv("RX_VK_XESS"));
    return env > 0 || (env < 0 && settings_now().dlss == ur::XESS);
}

// (Intel XeSS at a fixed Render resolution of 100%, or RX_VK_XESS=2 at any: gpu/vk/vk_temporal.cpp effective_fixed_native_aa)
bool options_xess_native() {
    const int env = lsvk::xess_rules::env_mode(getenv("RX_VK_XESS"));
    return env > 1 || (options_xess() && settings_now().resolution == lsvk::scale_twelfth::kMaxTwelfth);
}

// (the Upscaler row's FSR 3.1; RX_VK_FSR over it, as on Vulkan, and RX_VK_XESS=1 over both)
bool options_fsr3() {
    const int env = lsvk::xess_rules::env_mode(getenv("RX_VK_FSR"));
    if (env == 0 || lsvk::xess_rules::env_mode(getenv("RX_VK_XESS")) > 0) return false;
    return env > 0 || settings_now().dlss == ur::FSR3;
}

int options_render_scale() {
    const LsSettings& s = settings_now();
    const int up = options_fsr3() ? (int)ur::FSR3 : options_xess() ? (int)ur::XESS : (int)s.dlss;
    const int pct = up == ur::XESS && options_xess_native() ? 100 : ur::percent(ur::snap_render(up, s.resolution));
    return pct > 0 ? (int)((float)ur::twelfths((float)pct / 100.0f) * 10000.0f / 12.0f + 0.5f) : 10000;
}

float options_texture_bias() { return texture_bias.load(std::memory_order_relaxed); }

float texture_bias_of_rows() {
    static const char* const e = getenv("RX_VK_UPSCALE_LOD_BIAS");
    static const bool off = e && atoi(e) == 0;
    const bool fsr = options_fsr3();
    if (off || (!fsr && (!options_xess() || options_xess_native()))) return 0.0f;
    // (the dlss_lod_offset_centi setting: 0 Auto, -1; else n - 1 hundredths of a step below 0)
    const int set = settings_at_start().dlss_lod_offset_centi;
    const float offset = set > 0 ? std::clamp(-(float)(set - 1) / 100.0f, -3.0f, 0.0f) : -1.0f;
    return ur::upscale_lod_bias_for(fsr ? (int)ur::FSR3 : (int)ur::XESS, options_render_scale(), offset);
}

bool options_upscaler_off() { return settings_now().dlss == ur::OFF; }

// (a screen of the game's has every input: the Insert menu open, d3d_ui.cpp)
bool options_menu_open() { return ui_modal(); }

// (the FPS counter's made frames: the game's stats mod reads the renderer's frame_stats, not ported yet)

bool options_framegen_env() {
    static const char* const e = getenv("RX_D3D12_XEFG");
    return e && *e;
}

void options_vsync_present(int row, bool tearing, unsigned* sync, bool* tear) {
    *sync = row == 1 ? 1u : 0u;
    *tear = row == 2 && tearing;
}

void options_vsync_now(bool tearing, unsigned* sync, bool* tear) {
    // (the V-Sync row alone: its old switches are gone, LONGSHOT_SET=system/graphics:vsync sets the row)
    options_vsync_present(settings_now().vsync, tearing, sync, tear);
}

// (the Intel XeLL row as the run started: it applies at the next start, d3d_present.cpp; RX_D3D12_XELL over it)
bool options_xell() {
    return settings_at_start().intel_xell != 0;
}

/// The Frame generation row's line (LsRendererStatus.fg_note): v the row (0 Off, 1 Auto, else Fixed), fg XeSS-FG's state
/// this run (xefg_state: 0 not started, 1 started, 2 failed), xess whether Intel XeSS makes the gameplay upscale now
int fg_note_for(int v, int fg, bool xess) {
    if (v <= 0) return 0;
    if (fg == 0) return 0;   // (not started this run: the row's change waits for the next start, LS_FG_WAITS_RESTART)
    if (fg == 2) return 2;
    if (!xess) return 1;
    return v == 1 ? 3 : 0;
}

int options_framegen() {
    if (options_framegen_env()) return std::clamp(atoi(getenv("RX_D3D12_XEFG")), 0, 3);
    // (as gpu/vk/settings/framegen.cpp reads the row: 0 Off, 1 Auto, else Fixed at its multiplier. XeSS-FG makes a fixed
    // number of frames between two of the game's, one for Auto)
    const LsSettings& s = settings_now();
    if (s.frame_generation <= 0) return 0;
    if (s.frame_generation == 1) return 1;
    return std::clamp(s.frame_generation_multiplier - 1, 1, 3);
}

}  // namespace d3d
