// (longshot) Compact end-of-session stutter summary logged at clean exit (vk_main.cpp lsvk_close_asked ->
// vk_replay.cpp session_summary_close). Pure header so unit tests run directly without Vulkan or Windows.
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>

namespace lsvk {

struct SessionSummary {
    double worst_ms[3] = {0.0, 0.0, 0.0};
    double peak_gpu_ms = 0.0;
    uint64_t min_avail_phys_mb = 0;
    bool have_avail_phys = false;
    int64_t frames = 0;

    void note_frame_ms(double ms) {
        if (!std::isfinite(ms) || ms <= 0.0) return;
        ++frames;
        if (ms > worst_ms[0]) {
            worst_ms[2] = worst_ms[1];
            worst_ms[1] = worst_ms[0];
            worst_ms[0] = ms;
        } else if (ms > worst_ms[1]) {
            worst_ms[2] = worst_ms[1];
            worst_ms[1] = ms;
        } else if (ms > worst_ms[2]) {
            worst_ms[2] = ms;
        }
    }

    void note_gpu_ms(double ms) {
        if (!std::isfinite(ms) || ms <= 0.0) return;
        peak_gpu_ms = std::max(peak_gpu_ms, ms);
    }

    void note_avail_phys_mb(uint64_t mb) {
        if (!have_avail_phys || mb < min_avail_phys_mb) {
            min_avail_phys_mb = mb;
            have_avail_phys = true;
        }
    }

    void format_lines(char (&out)[4][160], int64_t play_compiled) const {
        char rank[3][32];
        for (int i = 0; i < 3; ++i) {
            if (i < frames)
                std::snprintf(rank[i], sizeof rank[i], "%.1f", worst_ms[i]);
            else
                std::snprintf(rank[i], sizeof rank[i], "unknown");
        }
        std::snprintf(out[0], sizeof out[0],
                      "vk: session summary: worst frames (ms): %s, %s, %s (over %lld intervals)",
                      rank[0], rank[1], rank[2], (long long)frames);
        std::snprintf(out[1], sizeof out[1],
                      "vk: session summary: newly compiled play-file pipelines: %lld",
                      (long long)play_compiled);
        if (have_avail_phys)
            std::snprintf(out[2], sizeof out[2],
                          "vk: session summary: lowest free RAM: %llu MB",
                          (unsigned long long)min_avail_phys_mb);
        else
            std::snprintf(out[2], sizeof out[2],
                          "vk: session summary: lowest free RAM: unknown");
        if (peak_gpu_ms > 0.0)
            std::snprintf(out[3], sizeof out[3],
                          "vk: session summary: longest GPU submission: %.1f ms",
                          peak_gpu_ms);
        else
            std::snprintf(out[3], sizeof out[3],
                          "vk: session summary: longest GPU submission: unknown");
    }
};

} // namespace lsvk
