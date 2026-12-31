// (longshot) What only the renderer knows, for the game's settings pages (game/settings_caps.h): what this PC can run
// (LsVkRenderer.capabilities) and what the back end does now (renderer_status), as gpu/vk/settings/caps.cpp answers them
// for Vulkan, and the display's refresh (display_refresh_mhz). Plain facts and reason codes; the words are the game's.
// Here: the card, its memory, the display's refresh, Intel XeSS (its library found and a context made: d3d_temporal.cpp)
// AMD FSR 3.1 (built in) and Intel XeSS-FG's frame generation; the other upscalers are Vulkan's alone. Not answered yet: the lists the Vulkan
// back end fills itself (the ReShade presets, the menu's languages).
#include "d3d_internal.h"
#include "d3d_options.h"
#include "d3d_temporal.h"
#include "d3d_ui.h"
#include "d3d_xefg.h"
#include "d3d_xell.h"

#include "../../game/game.h"   // (game/settings_caps.h)
#include "../vk/scale_twelfth.h"
#include "../vk/upscaler_rows.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <string>

namespace d3d {

namespace {

void put(char* out, size_t cap, const std::string& s) { snprintf(out, cap, "%s", s.c_str()); }

uint32_t vram_mb() {
    DXGI_ADAPTER_DESC1 ad{};
    return dev.adapter && SUCCEEDED(dev.adapter->GetDesc1(&ad)) ? (uint32_t)(ad.DedicatedVideoMemory >> 20) : 0;
}

}  // namespace

/// The refresh rate of the window's display in mHz, asked again once a second at most (as #2040's d3d_menu.cpp and the
/// Vulkan back end's vk_main.cpp have it)
int display_mhz() {
    static std::atomic<int> cached{0};
    static std::atomic<int64_t> asked_at{0};
    const int64_t now =
        std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
    const int64_t last = asked_at.load(std::memory_order_relaxed);
    if (last && now - last < 1000) return cached.load(std::memory_order_relaxed);
    asked_at.store(now, std::memory_order_relaxed);
    int mhz = 0;
    MONITORINFOEXW mi{};
    mi.cbSize = sizeof mi;
    DEVMODEW dm{};
    dm.dmSize = sizeof dm;
    if (const HWND w = present_window(); w && GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mi) &&
                                         EnumDisplaySettingsW(mi.szDevice, ENUM_CURRENT_SETTINGS, &dm) && dm.dmDisplayFrequency > 1)
        mhz = (dm.dmDisplayFrequency + 1) % 6 == 0 ? (int)((dm.dmDisplayFrequency + 1) * 1000000ull / 1001)
                                                    : (int)dm.dmDisplayFrequency * 1000;
    cached.store(mhz, std::memory_order_relaxed);
    return mhz;
}

int caps_fill(LsCapabilities* out) {
    if (!out) return 0;
    *out = LsCapabilities{};
    out->size = sizeof(LsCapabilities);
    out->layout = LS_CAPS_LAYOUT;
    if (!dev.vendor) return 0;   // (the card not chosen yet)
    temporal_probe();   // (XeSS asked after once, on a thread of its own: the generation moves on with its answer)
    uint32_t bits = LS_CAP_PRESENT_QUEUE | LS_CAP_MICROPHONE;
    if (temporal_xess_runs()) bits |= LS_CAP_XESS;
    if (temporal_fsr3_runs()) bits |= LS_CAP_FSR3;
    // (another maker's card: both rows shown, locked below: XeSS-FG and XeLL are Intel's cards' alone here)
    if (!intel_gpu() || xefg_state() == 1 || (xefg_built() && intel_library_found("libxess_fg.dll"))) bits |= LS_CAP_FRAMEGEN;
    if (!intel_gpu() || intel_library_found("libxell.dll")) bits |= LS_CAP_XELL;
    if (dev.vendor == 0x8086) bits |= LS_CAP_INTEL;
    D3D12_FEATURE_DATA_ARCHITECTURE arch{};
    if (SUCCEEDED(dev.dev->CheckFeatureSupport(D3D12_FEATURE_ARCHITECTURE, &arch, sizeof arch)) && arch.UMA) bits |= LS_CAP_LAPTOP;
    out->has = bits;
    out->vendor = dev.vendor;
    out->vram_mb = vram_mb();
    out->refresh_mhz = (uint32_t)std::max(0, display_mhz());
    out->framegen_most = xefg_state() == 1 ? (uint8_t)std::clamp(xefg_most() + 1, 2, 8) : 0;   // (XeSS-FG: its made frames and the game's)
    // (the multiplier's row stops at what Intel's library makes on this card, once started; three made frames till then)
    out->fg_maker_most = (uint8_t)std::clamp(xefg_state() == 1 ? xefg_most() : 3, 1, 3);
    // (a first start's settings, the game's Auto (this PC): Intel XeSS on every card, at Ultra Quality's share of the output
    // (the Render resolution row's 67%) and the High tier's Sharpness, 40. Said once XeSS was asked for: the game chooses
    // once, and takes a fingerprint of 0 as not known yet. Without XeSS here the game's own upscaler, at the tier's size)
    if (temporal_xess_here() > 0) {
        const bool xess = temporal_xess_runs();
        out->auto_tier = 4;
        out->auto_upscaler = xess ? lsvk::upscaler_rows::XESS : lsvk::upscaler_rows::GAME;
        out->auto_resolution = xess ? lsvk::scale_twelfth::kDefaultFixedTwelfth : 0;   // (67%: 8/12, gpu/vk/scale_twelfth.h)
        uint64_t f = 1469598103934665603ull;   // (the hardware, as gpu/vk/auto_settings.h fingerprint: this back end's own)
        for (const uint64_t p : {(uint64_t)12, (uint64_t)dev.vendor, (uint64_t)dev.device_id, (uint64_t)(out->vram_mb >> 8), (uint64_t)xess})
            f = (f ^ p) * 1099511628211ull;
        out->auto_fingerprint = f;
    }
    // (the GPU device row's cards, each with the id the game saves its choice by: the Vulkan back end's, for the same card)
    out->n_gpus = 0;
    for (size_t i = 0; i < dev.gpu_names.size() && out->n_gpus < LS_CAPS_NAMES; i++) {
        put(out->gpu_ids[out->n_gpus], LS_CAPS_ID_BYTES, lsvk::gpu_choice::card_id(dev.gpu_cards, (int)i));
        put(out->gpus[out->n_gpus++], LS_CAPS_NAME_BYTES, dev.gpu_names[i]);
    }
    lang_lists(out);   // (the Menu language and Game language rows' choices)
    // (why the upscalers that are not offered are not: DLSS, FSR and XeSS, the renderer's reason codes
    // (game/crates/api/src/services/renderer_reasons.rs): DLSS and FSR 4 are the Vulkan back end's alone)
    put(out->upscaler_why[0], LS_CAPS_WHY_BYTES, "dlss:1");
    put(out->upscaler_why[1], LS_CAPS_WHY_BYTES, "fsr4:1");
    put(out->upscaler_why[2], LS_CAPS_WHY_BYTES,
        temporal_xess_runs() || temporal_xess_here() <= 0 ? "" : intel_library_found("libxess.dll") ? "xess:5" : "xess:3");
    // (GPU performance is AMD's Linux driver's, which this back end never runs on: locked as Vulkan locks it on Windows,
    // gpu/vk/settings/gpu.cpp)
    put(out->locked[out->n_locked].key, sizeof out->locked[0].key, "gpu_clock");
    put(out->locked[out->n_locked++].why, sizeof out->locked[0].why, "gpu_clock_driver");
    if (!intel_gpu()) {
        for (const char* key : {"frame_generation", "frame_generation_multiplier", "intel_xell"}) {
            LsLocked& l = out->locked[out->n_locked++];
            put(l.key, sizeof l.key, key);
            put(l.why, sizeof l.why, "needs_intel_gpu");
        }
    }
    // (XeSS-FG paces its frames through XeLL: the Intel XeLL row reads On, locked, while it runs)
    if (xefg_state() == 1) {
        LsLocked& l = out->locked[out->n_locked++];
        put(l.key, sizeof l.key, "intel_xell");
        put(l.why, sizeof l.why, "xefg_keeps_xell");
    }
    out->generation = ((uint64_t)out->has << 32) ^ out->refresh_mhz ^ ((uint64_t)out->vendor << 16) ^ out->n_locked ^
                      ((uint64_t)(temporal_xess_here() + 2) << 8) ^ ((uint64_t)xefg_state() << 12);
    return 1;
}

int status_fill(LsRendererStatus* out) {
    if (!out) return 0;
    *out = LsRendererStatus{};
    out->size = sizeof(LsRendererStatus);
    out->layout = LS_CAPS_LAYOUT;
    out->upscaler = !temporal_draws() ? LS_RUNNING_NONE : options_fsr3() ? LS_RUNNING_FSR : LS_RUNNING_XESS;
    put(out->menu_lang, sizeof out->menu_lang, menu_lang_now());   // (the menu's and the mods' texts: English without it)
    out->menu_open = ui_modal() ? 1 : 0;
    out->input_held = ui_modal() ? 1 : 0;
    // (the Render resolution row, which the host gives the game: host/nn_vi.c. Native AA that failed draws at the row's size)
    out->dynres_scale = temporal_full_scale() ? 10000 : options_render_scale();
    out->fg_running = (uint8_t)std::clamp(xefg_making() ? options_framegen() + 1 : 0, 0, 8);
    // (game/settings_caps.h: 6 Intel XeSS-FG making frames; 7 started and paused (the Insert menu open, no gameplay picture),
    //  as the Vulkan back end's 4, DLSS paused: XeLL's row reads On through both, as XeSS-FG keeps it on)
    out->fg_maker = xefg_making() ? 6 : xefg_state() == 1 ? 7 : 0;
    // (the row's line, as #2040's framegen_note_for gave it: fg_note_for, d3d_options.h)
    out->fg_note = (uint8_t)fg_note_for(settings_now().frame_generation, xefg_state(), temporal_draws());
    // (no LS_FG_WAITS_RESTART: the row turned on starts XeSS-FG at the next present, d3d_present.cpp swap_framegen)
    return 1;
}

}  // namespace d3d
