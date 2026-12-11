/* The sticks' dead zone is the player's (issue 752): host/stick_filter.h hos_filter_stick, a circular cut-off that keeps a
   diagonal's direction (#1480) at each of the six thresholds, an axis as before; out-of-range choices are the default. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#if LS_MUTANT == 1   /* (a square dead zone: a diagonal inside the corner dropped) */
#define hos_filter_stick hos_filter_stick_circle
#endif
#include "host/stick_filter.h"
#if LS_MUTANT == 1
#undef hos_filter_stick
static void hos_filter_stick(int16_t x, int16_t y, int zone, int32_t out[2]) {
    static const int32_t cut[6] = {7849, 1638, 3277, 4915, 6553, 9830};
    const int32_t a = x < -32767 ? -32767 : x, b = y < -32767 ? -32767 : y;
    const int32_t t = cut[(unsigned)zone < 6 ? zone : 0];
    const int active = a > t || a < -t || b > t || b < -t;
    out[0] = active ? a : 0;
    out[1] = active ? b : 0;
}
#endif

static void expect(int16_t x, int16_t y, int zone, int32_t want_x, int32_t want_y) {
    int32_t stick[2];
    hos_filter_stick(x, y, zone, stick);
    if (stick[0] != want_x || stick[1] != want_y) {
        fprintf(stderr, "zone %d: (%d, %d) became (%ld, %ld), wanted (%ld, %ld)\n",
                zone, x, y, (long)stick[0], (long)stick[1], (long)want_x, (long)want_y);
        exit(1);
    }
}

int main(void) {
    static const int32_t t[6] = {7849, 1638, 3277, 4915, 6553, 9830};   /* (Default, then 5% ... 30% of 32767) */
    for (int z = 0; z < 6; z++) {
        /* On an axis, every input has the same threshold and output as before. */
        for (int32_t i = -32768; i <= 32767; i++) {
            const int32_t a = i < -32767 ? -32767 : i;
            const int32_t want = (a > t[z] || a < -t[z]) ? a : 0;
            expect((int16_t)i, 0, z, want, 0);
            expect(0, (int16_t)i, z, 0, want);
        }
        const int16_t inside = t[z] / 2, diagonal = 3 * t[z] / 4;
        expect(inside, -inside, z, 0, 0);
        expect(diagonal, diagonal, z, diagonal, diagonal);
        expect(-diagonal, diagonal, z, -diagonal, diagonal);
        expect(diagonal, -diagonal, z, diagonal, -diagonal);
        expect(-diagonal, -diagonal, z, -diagonal, -diagonal);
        expect(-32768, -32768, z, -32767, -32767);
        expect(23170, -23170, z, 23170, -23170);   /* (full tilt on a diagonal keeps its whole magnitude) */
        expect(-32767, 32767, z, -32767, 32767);
    }
    expect(12000, 4000, 0, 12000, 4000);   /* (the smaller component used to be zeroed) */
    expect(2949, 3932, 3, 0, 0);           /* (3-4-5 triangle exactly on the radius 4915) */
    expect(2949, 3933, 3, 2949, 3933);
    const int bad[] = {-1, 6, 99, -2147483647 - 1};
    for (int k = 0; k < 4; k++) {
        expect(7849, 0, bad[k], 0, 0);
        expect(7849, 1, bad[k], 7849, 1);
    }
    return 0;
}
