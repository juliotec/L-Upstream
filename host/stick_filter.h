/* The sticks' pure helpers, moved out of host/nn_hid.c so its checks include them (tests/README.md, "Cuts"): the dead
   zone and the larger tilt of two reads. C, also compiled by C++ checks; host/pad_sdl.c uses the dead zone too. */
#pragma once
#include <stdint.h>

static inline void stick_max(int32_t stick[4], const int32_t v[4]) {
    for (int i = 0; i < 4; i++)
        if ((v[i] < 0 ? -v[i] : v[i]) > (stick[i] < 0 ? -stick[i] : stick[i])) stick[i] = v[i];
}

/* Apply the Insert menu's Stick dead zone to each stick as a pair, for XInput and SDL.
   Keep both components outside the circle so the filter does not snap toward an axis. */
static inline void hos_filter_stick(int16_t x, int16_t y, int zone, int32_t out[2]) {
    static const int32_t cut[6] = {7849, 1638, 3277, 4915, 6553, 9830};
    const int32_t a = x < -32767 ? -32767 : x, b = y < -32767 ? -32767 : y;
    const int32_t t = cut[(unsigned)zone < 6 ? zone : 0];
    const int active = a * a + b * b > t * t;   /* both components are clamped, so the sum fits in int32_t */
    out[0] = active ? a : 0;
    out[1] = active ? b : 0;
}
