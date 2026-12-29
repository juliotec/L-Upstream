/* nn::vi's frame history as the SDK keeps it (its LayerHistory): the last 8 frames given to the display, the newest first.
   Header-only: host/nn_vi.c fills the guest's list from it, host/tests/display/frame_history.c checks it. */
#ifndef HOS_VI_HISTORY_H
#define HOS_VI_HISTORY_H
#include <stdint.h>

enum { VI_HISTORY = 8, VI_FRAME_QUEUED = 1, VI_FRAME_SHOWN = 2 };
/* nn::vi::FrameInfo. number: 1 for the first; the system ticks it was presented at and shown at (0 while it waits), the
   second kept twice */
typedef struct { uint64_t state, number, presented, shown, shown_again; } ViFrameInfo;

/* Into out the newest n of the `frames` presented so far, by the times (ns) kept at [frame & 15]; how many. now: this moment
   as ns and as ticks, tick_ns ns each. The pacing may put a late frame's place in the display queue before its present
   (nn_vi.c's present_slack): a game is told it was shown no earlier than it was presented */
static inline int vi_frame_history(ViFrameInfo *out, int n, const int64_t *presented_at, const int64_t *shown_at, int64_t frames,
                                   int64_t now, uint64_t now_ticks, int64_t tick_ns) {
    if (n > VI_HISTORY) n = VI_HISTORY;
    int k = 0;
    for (; k < n && k < frames; k++) {
        const int64_t f = frames - 1 - k, presented = presented_at[f & 15],
                      shown = shown_at[f & 15] > presented ? shown_at[f & 15] : presented;
        const uint64_t at = shown <= now ? now_ticks - (uint64_t)((now - shown) / tick_ns) : 0;
        out[k] = (ViFrameInfo){at ? VI_FRAME_SHOWN : VI_FRAME_QUEUED, (uint64_t)f + 1,
                               now_ticks - (uint64_t)((now - presented) / tick_ns), at, at};
    }
    return k;
}
#endif
