// The Quality preset Auto (this PC)'s facts (auto_settings.h): the profile this PC's hardware picks, and what play measures.
// The rules that follow are the game's (longshot-game engine_rules).
#include "settings/internal.h"

namespace mkwvk {

/// (longshot) The Quality preset "Auto (this PC)", once the card is chosen (vk_main.cpp pick_device): the profile
/// auto_settings.h picks from the hardware, and the hardware's fingerprint, both facts of the capabilities
/// (fill_capabilities). What follows is the game's (longshot-game engine_rules auto_chooses): a first start (no settings
/// file) starts on it, and with Auto on it is set again when the hardware it was chosen for changes (another card, its
/// memory, the screen's size, a build with or without DLSS or FSR 4). The VRAM budgets are no preset's: one rule by the
/// card (texture_budget.h, mirror_budget.h).
/// RX_VK_AUTO_PRESET=0: a first start keeps the defaults (the capabilities' auto_preset_off).
/// RX_VK_AUTO_PRESET_VRAM_MB=<n>: the card's memory taken as n MB, to try the choice for a smaller or larger card
std::atomic<bool> auto_hw_handheld{false};

void auto_for_gpu(const VkPhysicalDeviceProperties& props, ::auto_settings::Hardware hw) {
    auto_hw_handheld.store(hw.handheld, std::memory_order_relaxed);
    if (const char* e = getenv("RX_VK_AUTO_PRESET_VRAM_MB")) hw.vram_mb = (uint32_t)atoll(e);
    auto_choice = ::auto_settings::choose(hw);
    auto_fp = ::auto_settings::fingerprint(hw, props.vendorID, props.deviceID);
    logf("vk: Auto (this PC) for this PC: %s (%s, %u MB of video memory, %s, screen %dx%d at %d Hz, %u MB of RAM, %d threads)",
         auto_choice.why, props.deviceName, (unsigned)hw.vram_mb, hw.integrated ? "integrated" : "dedicated", hw.screen_w,
         hw.screen_h, hw.refresh_hz, (unsigned)hw.ram_mb, hw.threads);   // (for a bug report: what Auto chooses here)
}

/// (longshot) The Quality preset Auto (this PC) measured in play (auto_settings.h measure): each of the replay's 120-present
/// windows (vk_replay.cpp) of play gathered, and every 8 of them what they say (frames missed with the GPU the cause, the
/// CPU holding the frame rate, room to spare, or held) reported in the status (auto_load, auto_load_serial, both from auto_verdict). The game
/// decides what follows (longshot-game engine_rules auto_tune: the DLSS model, the Render resolution a step lighter,
/// then Sharpness, or a step heavier, one a measurement, no seesaw, kept in
/// its auto_steps and auto_tuned settings). Only under Auto, not with Frame generation on (the frames shown are not the
/// game's). RX_VK_AUTO_TUNE=0: nothing measured
std::atomic<uint64_t> auto_verdict{0};
void auto_tune_measure(double gpu_ms, double draws, double fps) {
    static const bool on = env_on_or("RX_VK_AUTO_TUNE", 1);   // (the switch table's bool rule: 0, off, false, no or empty all stop it)
    static int at_resolution = -1, at_upscaler = -1, at_sharpness = -1, at_model = -1;
    std::lock_guard lk(settings_mu);
    const LsSettings& s = settings_now();
    if (!on || s.quality_preset != kAutoPreset || framegen_running()) return;
    // (a Steam Deck's Render resolution is never stepped in play: said once, so a bug report says why its ladder is quiet.
    // What holds is the row Auto wrote (the menu's 100%, which at the Deck's own screen is its panel); the measurement goes
    // on below, and the effective picture can still follow an upscaler's own stops, as on any PC)
    if (auto_choice.deck != ::gpu_clock::kNotDeck) {
        static bool said = false;
        if (!said) said = true, logf("vk: Auto (this PC): on a Deck nothing is lowered or stepped in play (the DLSS model, the Render resolution, Sharpness): its rows hold where Auto put them");
    }
    // (the windows gathered at another Render resolution, upscaler, Sharpness or DLSS model, the rungs the game's tuning
    // lowers, measure another picture: gathered again, so each rung waits a whole measurement before the next. Nor do the
    // windows that cross the change count: the one that ends now held the old picture for part of it, and the next one
    // can too, since DLSS takes a new model or quality mode once the row has held it 30 frames (vk_dlss.cpp
    // kPresetSettle), then makes its feature again. The first window counted starts after both)
    static int crossing = 0;
    const bool changed = s.resolution != at_resolution || upscaler() != at_upscaler || s.sharpness != at_sharpness ||
                         s.dlss_model != at_model;
    if (changed)
        at_resolution = s.resolution, at_upscaler = upscaler(), at_sharpness = s.sharpness, at_model = s.dlss_model;
    // (what DLSS drew, sampled at each window's end and kept for the counted ones alone (auto_settings.h Tuning::drew): the
    // game's DLSS model rung needs K and no E to lower it, and E at least once to keep it. The preset is the drawing feature's
    // (0 while its evaluation fails), which follows the row 30 frames late and can fail to be made)
    // (an evaluation within a frame and a half of the window's end: the last frames drew it, none fell back to the game's upscale)
    const long long age_ns = fps > 1.0 ? (long long)(1.5e9 / fps) : 50'000'000;
    const unsigned drawn = upscaler() == ur::DLSS ? dlss_feature_preset(age_ns) : 0u;
    const auto drew_now = drawn == ur::kPresetK ? ::auto_settings::DREW_K : drawn == ur::kPresetE ? ::auto_settings::DREW_E
                                                                                               : ::auto_settings::DREW_NEITHER;
    // (the frame time the game runs to: the cap it started with, HOS_FPS_MAX over it, or the display's refresh with V-Sync On;
    // as the FPS counter's line. Uncapped without V-Sync: the display's refresh, else 60)
    const double target = fps_target_ms();
    const int refresh = (display_refresh_mhz() + 500) / 1000;
    const float cap = target > 0 ? (float)(1000.0 / target) : refresh > 0 ? (float)refresh : 60.0f;
    // (the smaller pictures the game's tuning can step to, engine_rules auto_tune: one and two steps down, their pixels' share of
    // now's. How many are left is the game's count, so both are reported (LS_LOAD_REACH_1, LS_LOAD_REACH_2) and it takes its own)
    float share[2] = {1.0f, 1.0f};
    for (int i = 0, v = s.resolution; i < 2; i++) {
        if (const int n = ur::tune_step(upscaler(), v, 1); ur::percent(n) > 0 && ur::percent(n) < ur::percent(v)) v = n;
        share[i] = ur::percent(s.resolution) > 0 ? (float)ur::percent(v) / (float)ur::percent(s.resolution) : 1.0f;
        share[i] *= share[i];
    }
    const ::auto_settings::Load load =
        ::auto_settings::window(auto_tuning, crossing, changed, (float)gpu_ms, (float)draws, (float)fps, cap, share[1], drew_now);
    if (load == ::auto_settings::LOAD_NONE) return;
    const uint8_t drew = (uint8_t)((auto_tuning.drew_k() ? LS_LOAD_DREW_K : 0) | (auto_tuning.drew_e() ? LS_LOAD_DREW_E : 0) |
                                   (load == ::auto_settings::LOAD_OVER && auto_tuning.cpu_bound ? LS_LOAD_CPU_BOUND : 0) |
                                   (::auto_settings::reaches(auto_tuning, cap, share[0]) ? LS_LOAD_REACH_1 : 0) |
                                   (::auto_settings::reaches(auto_tuning, cap, share[1]) ? LS_LOAD_REACH_2 : 0));
    static const char* const said[] = {"", "frames missed, the GPU the cause", "the CPU holds the frame rate", "room to spare",
                                       "held"};
    static int last_said = -1;   // (said once each time it changes: the measuring goes on for the run)
    // (a Deck's verdict is measured and said like anyone else's, since the number is what a Deck bug report needs; the
    // publish is what a Deck does without, because publishing is what the game's ladder steps on. auto_settings.h
    // publish_load, and the Deck's frame lever is its clock, which the game already runs adaptive (pull request #3487).
    // A player who wants the smaller picture for the frames sets the Render resolution row themselves, and this leaves it
    // where they put it)
    const bool publish = ::auto_settings::publish_load(auto_choice.deck, load);
    if (last_said != (int)load) last_said = (int)load, logf("vk: Auto (this PC), measured in play: %.0f fps of %.0f, the GPU at %.1f ms a frame of %.1f: %s%s", auto_tuning.fps_mid,
         cap, auto_tuning.gpu_mid, 1000.0 / cap, said[load], publish ? "" : "; measured, not published: a Deck's row is not stepped");
    if (!publish) return;
    // (a fact for the game's tuning, engine_rules auto_tune: it lowers a rung or steps the Render resolution, or keeps them)
    // (the verdict and its serial in one word, so a reader never pairs a new serial with the verdict before it; one
    // writer, under settings_mu)
    const uint64_t serial = (auto_verdict.load(std::memory_order_relaxed) >> 8) + 1;
    auto_verdict.store(serial << 8 | (uint8_t)load | drew, std::memory_order_release);
}

/// (longshot) Continuous framegen-aware host DRS (drs.h) for Render resolution = Auto (opts.resolution == 0).
/// Fed ~1 s native-present windows from vk_replay.cpp: never mutates saved opts.resolution or writes the options file.

} // namespace mkwvk
