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
   as ns and as ticks, tick_ns ns each. A late frame's place in the display queue may lie before its present (a movie's slack,
   a display's beat: frame_shown_at): the game is told it was presented by then, never shown before it was presented. (Not shown
   later instead: a game that paces itself by this would add every such lateness to its next frame) */
static inline int vi_frame_history(ViFrameInfo *out, int n, const int64_t *presented_at, const int64_t *shown_at, int64_t frames,
                                   int64_t now, uint64_t now_ticks, int64_t tick_ns) {
    if (n > VI_HISTORY) n = VI_HISTORY;
    int k = 0;
    for (; k < n && k < frames; k++) {
        const int64_t f = frames - 1 - k, shown = shown_at[f & 15],
                      presented = presented_at[f & 15] < shown ? presented_at[f & 15] : shown;
        const uint64_t at = shown <= now ? now_ticks - (uint64_t)((now - shown) / tick_ns) : 0;
        out[k] = (ViFrameInfo){at ? VI_FRAME_SHOWN : VI_FRAME_QUEUED, (uint64_t)f + 1,
                               now_ticks - (uint64_t)((now - presented) / tick_ns), at, at};
    }
    return k;
}
/* When a frame handed over at `now` is shown: a period after the last one, or at once when that is past. on_beat, for a game
   told its display's rate (HOS_DISPLAY_RATE): a display's refreshes keep their beat, so a frame up to half a period late is
   still told as the refresh it was meant for. Such a game starts each frame from when the last was shown; told `now`, it
   added every frame's few hundred microseconds to the next one's, and ran at 58.5 under a cap of 60 */
static inline int64_t frame_shown_at(int64_t last, int64_t period, int64_t now, int64_t slack, int on_beat) {
    const int64_t next = last + period, late = on_beat && slack < period / 2 ? period / 2 : slack;
    return next > now - late ? next : now - slack;
}
#endif
