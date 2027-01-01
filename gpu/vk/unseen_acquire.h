// Pure state machine for Linux/Wayland swapchain acquire timeouts when the compositor
// stops returning images (issue #4614). After 100 ms without an image the window is marked
// unseen so frames stop stalling; while unseen, periodically probe with a short non-zero
// timeout so the driver's WSI reads release events and recovers.
#pragma once

#include <cstdint>

namespace mkwvk::unseen_acquire {

constexpr uint64_t kNormalTimeoutNs = 100'000'000ull;   // 100 ms
constexpr uint64_t kProbeIntervalNs = 250'000'000ull;   // 250 ms between non-zero probes while unseen
constexpr uint64_t kProbeTimeoutNs = 5'000'000ull;      // 5 ms finite probe

struct State {
    bool unseen = false;
    uint64_t last_probe_ns = 0;
    uint64_t swapchain_gen = 0;
    bool shown_log_pending = false;

    /// Call before each acquire. Resets unseen state whenever the swapchain generation changes.
    uint64_t timeout_for(uint64_t gen, uint64_t now_ns) {
        if (gen != swapchain_gen) {
            swapchain_gen = gen;
            if (unseen) shown_log_pending = true;
            unseen = false;
            last_probe_ns = 0;
        }
        if (!unseen) return kNormalTimeoutNs;
        if (now_ns >= last_probe_ns && now_ns - last_probe_ns >= kProbeIntervalNs) {
            last_probe_ns = now_ns;
            return kProbeTimeoutNs;
        }
        return 0;
    }

    /// Returns true on the transition into unseen (caller logs once).
    bool mark_unseen(uint64_t now_ns) {
        if (unseen) return false;
        const bool already_logged = shown_log_pending;
        unseen = true;
        shown_log_pending = false;
        last_probe_ns = now_ns;
        return !already_logged;
    }

    /// Returns true on the transition back to shown (caller logs once).
    bool mark_shown() {
        const bool log = unseen || shown_log_pending;
        if (!log) return false;
        reset();
        return true;
    }

    void reset() {
        unseen = false;
        shown_log_pending = false;
        last_probe_ns = 0;
    }
};

} // namespace mkwvk::unseen_acquire
