// Verifies Linux/Wayland unseen-window acquire timeout recovery (#4614):
// sticky 0-ns acquires never pumped Wayland release events on NVIDIA mailbox.
#include "check.h"
#include "unseen_acquire.h"

namespace ua = mkwvk::unseen_acquire;

TEST_CASE("unseen_acquire: periodic non-zero probe and swapchain reset (#4614)") {
    ua::State s;

    // Normal acquire starts at 100 ms.
    CHECK(s.timeout_for(1, 1'000'000ull) == ua::kNormalTimeoutNs);

    // First timeout latches unseen and logs once.
    CHECK(s.mark_unseen(100'000'000ull));
    CHECK(!s.mark_unseen(110'000'000ull));

    // Inside the probe interval, returns 0 so frames keep flowing.
    CHECK(s.timeout_for(1, 200'000'000ull) == 0);
    CHECK(s.timeout_for(1, 349'999'999ull) == 0);

    // Once the probe interval elapses, issues a short non-zero probe (5 ms).
    CHECK(s.timeout_for(1, 350'000'000ull) == ua::kProbeTimeoutNs);
    // Repeated timeouts inside the next interval stay at 0 without resetting the timer.
    CHECK(!s.mark_unseen(355'000'000ull));
    CHECK(s.timeout_for(1, 500'000'000ull) == 0);
    CHECK(s.timeout_for(1, 600'000'000ull) == ua::kProbeTimeoutNs);

    // Returning an image restores normal 100 ms acquire timeout and logs once.
    CHECK(s.mark_shown());
    CHECK(!s.mark_shown());
    CHECK(s.timeout_for(1, 610'000'000ull) == ua::kNormalTimeoutNs);

    // Swapchain recreation (generation bump) clears sticky unseen state immediately
    // and preserves the "shown again" log transition once an image returns.
    CHECK(s.mark_unseen(700'000'000ull));
    CHECK(s.timeout_for(1, 710'000'000ull) == 0);
    CHECK(s.timeout_for(2, 720'000'000ull) == ua::kNormalTimeoutNs);
    CHECK(!s.unseen);
    CHECK(s.mark_shown());
    CHECK(!s.mark_shown());

    // If still hidden after swapchain recreation, re-entering unseen doesn't duplicate the log.
    CHECK(s.mark_unseen(730'000'000ull));
    CHECK(s.timeout_for(3, 740'000'000ull) == ua::kNormalTimeoutNs);
    CHECK(!s.mark_unseen(750'000'000ull));
    CHECK(s.mark_shown());

    // Explicit reset() also clears unseen (in vk_replay.cpp, swapchain_generation bumps trigger reset()).
    CHECK(s.mark_unseen(800'000'000ull));
    s.reset();
    CHECK(s.timeout_for(2, 810'000'000ull) == ua::kNormalTimeoutNs);
}
