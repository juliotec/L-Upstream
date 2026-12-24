// (longshot, issues 3582, 3906, 3978, 4104) How long ago the PC was restarted, and whether and when it slept or hibernated, for the
// log. AMD's Windows driver lost the device within seconds of a resume from hibernation (3978), and after such a loss native task and
// mesh draws failed in every new process until the GPU was started again: a report from there reads like a fresh fault, and each
// reporter had to be asked whether the PC had been restarted. Sleep is the PC's time since its restart less its time awake, which
// a slow frame, a debugger's stop or a changed clock does not move.
// Said at the renderer's start (vk_main.cpp), at each sleep during play (vk_replay.cpp gpu_work_watch) and in the report of a lost
// device or a hung GPU (vk_draw.cpp gpu_work_report). No line may hold "device lost" or "FATAL:": the host and the builder take
// those for the failure's own line.
// No Vulkan here: gpu/vk/tests/fatal/pc_sleep.cpp
#pragma once

#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <mutex>
#include <string>
#if defined(_WIN32)
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <time.h>
#endif

namespace mkwvk::pc_sleep {

constexpr int64_t kLeastMs = 5000;   // (a shorter one is not said: the two clocks are read one after the other, and the thread can wait between)

/// The PC's time since its last restart, and the part of it asleep. Windows' Shut down with fast startup is no restart: it is a
/// hibernation, counted as sleep
struct Times {
    int64_t up_ms = 0, asleep_ms = 0;
};

/// False: a clock could not be read
inline bool read(Times& t) {
    int64_t awake_ms = 0;
#if defined(_WIN32)
    ULONGLONG awake_100ns = 0;
    if (!QueryUnbiasedInterruptTime(&awake_100ns)) return false;
    awake_ms = (int64_t)(awake_100ns / 10000);
    t.up_ms = (int64_t)GetTickCount64();
#else
#if defined(__APPLE__)
    constexpr clockid_t kUp = CLOCK_MONOTONIC_RAW, kAwake = CLOCK_UPTIME_RAW;   // (macOS: the first goes on in sleep)
#else
    constexpr clockid_t kUp = CLOCK_BOOTTIME, kAwake = CLOCK_MONOTONIC;
#endif
    timespec up{}, awake{};
    if (clock_gettime(kAwake, &awake) || clock_gettime(kUp, &up)) return false;
    awake_ms = (int64_t)awake.tv_sec * 1000 + awake.tv_nsec / 1000000;
    t.up_ms = (int64_t)up.tv_sec * 1000 + up.tv_nsec / 1000000;
#endif
    t.asleep_ms = t.up_ms > awake_ms ? t.up_ms - awake_ms : 0;
    return true;
}

/// "41 h 1 min", "7 min", "12 s"
inline std::string span(int64_t ms) {
    const int64_t s = ms > 0 ? ms / 1000 : 0, min = s / 60, h = min / 60;
    if (h) return std::to_string(h) + " h " + std::to_string(min % 60) + " min";
    return min ? std::to_string(min) + " min" : std::to_string(s) + " s";
}
inline std::string restart_text(const Times& t) {
    return "the PC was last restarted " + span(t.up_ms) + " ago, and has " +
           (t.asleep_ms < kLeastMs ? std::string("not slept since") : "slept or hibernated for " + span(t.asleep_ms) + " of that");
}

/// The sleeps while the game runs: any thread
class Watch {
public:
    /// The time slept since the last look, once for each sleep; 0 for none. The first look only learns what came before
    int64_t look(const Times& t) {
        std::lock_guard lock(mu_);
        const int64_t slept = seen_ms_ < 0 ? 0 : t.asleep_ms - seen_ms_;
        seen_ms_ = t.asleep_ms;   // (each time: small steps of the clocks do not add up to a sleep)
        if (slept < kLeastMs) return 0;
        slept_ms_ = slept, woke_at_ms_ = t.up_ms;
        return slept;
    }
    /// The last of them, for a report: "" when the PC has not slept since the first look
    std::string last_text(const Times& t) {
        look(t);   // (the loss can come before the next look)
        std::lock_guard lock(mu_);
        if (woke_at_ms_ < 0) return "";
        return "the PC slept or hibernated for " + span(slept_ms_) + " while the game ran, and woke " + span(t.up_ms - woke_at_ms_) + " ago";
    }

private:
    std::mutex mu_;   // (a leaf: nothing is called with it held)
    int64_t seen_ms_ = -1, slept_ms_ = 0, woke_at_ms_ = -1;
};

inline Watch& watch() {
    static Watch& w = *new Watch;   // (never freed: the hang watch's thread runs until the process ends)
    return w;
}

}   // namespace mkwvk::pc_sleep
