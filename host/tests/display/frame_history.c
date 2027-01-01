/* The frame history a game is given (host/vi_history.h) is the SDK's: the newest first, eight at most, each with its number
   and the ticks it was presented at and shown at, none yet for a frame that waits for the display. */
#include "../../vi_history.h"
#include <stdio.h>
#include <string.h>
static int bad;
#define CHECK(x) ((x) ? (void)0 : (void)(bad++, fprintf(stderr, "FAIL line %d: %s\n", __LINE__, #x)))
int main(void) {
    enum { TICK = 32, PERIOD = 8000000 };   /* (125 Hz) */
    int64_t presented[16] = {0}, shown[16] = {0};
    ViFrameInfo f[VI_HISTORY + 1];
    CHECK(vi_frame_history(f, 8, presented, shown, 0, 5, 5, TICK) == 0);
    const int64_t start = 1000000000;
    for (int i = 0; i < 20; i++) presented[i & 15] = start + (int64_t)i * PERIOD, shown[i & 15] = presented[i & 15] + PERIOD;
    /* just after frame 19 was presented: it waits, 18 is being shown from now on */
    const int64_t now = start + 19 * (int64_t)PERIOD;
    const uint64_t ticks = 77000000;
    memset(f, 0x55, sizeof f);
    CHECK(vi_frame_history(f, 100, presented, shown, 20, now, ticks, TICK) == VI_HISTORY);
    CHECK(f[VI_HISTORY].state == 0x5555555555555555ull);
    CHECK(f[0].state == VI_FRAME_QUEUED && f[0].number == 20 && f[0].presented == ticks && !f[0].shown && !f[0].shown_again);
    for (int k = 1; k < VI_HISTORY; k++) {
        CHECK(f[k].state == VI_FRAME_SHOWN && f[k].number == (uint64_t)(20 - k));
        CHECK(f[k].shown == ticks - (uint64_t)(k - 1) * (PERIOD / TICK) && f[k].shown_again == f[k].shown);
        CHECK(f[k].shown - f[k].presented == PERIOD / TICK);
    }
    CHECK(vi_frame_history(f, 3, presented, shown, 2, start + 9 * (int64_t)PERIOD, ticks, TICK) == 2);
    CHECK(f[0].number == 2 && f[1].number == 1);
    CHECK(vi_frame_history(f, -1, presented, shown, 20, now, ticks, TICK) == 0);
    /* a game that starts each frame when the last was shown, and hands it over a little late: a display's beat holds the cap */
    enum { LATE = 400000 };
    for (int on_beat = 0; on_beat < 2; on_beat++) {
        int64_t at = start;
        for (int i = 0; i < 100; i++) at = frame_shown_at(at, PERIOD, at + PERIOD + LATE, 0, on_beat);
        CHECK(at == start + 100 * (int64_t)(PERIOD + (on_beat ? 0 : LATE)));
    }
    CHECK(frame_shown_at(start, PERIOD, start + 1, 0, 1) == start + PERIOD);                                /* early: it waits */
    CHECK(frame_shown_at(start, PERIOD, start + PERIOD + PERIOD / 2, 0, 1) == start + PERIOD + PERIOD / 2); /* half a period late: a beat of its own */
    CHECK(frame_shown_at(start, PERIOD, start + 3 * PERIOD, 4 * PERIOD, 1) == start + PERIOD);              /* a movie's slack stays */
    {   /* a film's frame after a stall: its place in the queue lies the pacing's slack before its present */
        const int64_t slack = 12000000, late = start + 40 * (int64_t)PERIOD;
        presented[4] = late, shown[4] = late - slack;           /* frame 20 */
        presented[5] = late + 1000000, shown[5] = shown[4] + PERIOD;   /* the next, still behind its present */
        CHECK(vi_frame_history(f, 2, presented, shown, 22, late + 2000000, ticks, TICK) == 2);
        for (int k = 0; k < 2; k++) CHECK(f[k].state == VI_FRAME_SHOWN && f[k].shown == f[k].presented && f[k].shown_again == f[k].shown);
        CHECK(f[0].shown - f[1].shown == PERIOD / TICK);   /* (the beat stays: what a game that paces itself goes by) */
    }
    return bad != 0;
}
