/* nn::audio's AudioOut (host/audio_out_buffers.h): a buffer comes back once its last frame was taken, in order, and its sound is
   heard once. */
#include "host/audio_out_buffers.h"
#include <stdio.h>
static int bad;
#define CHECK(x) do { if (!(x)) bad++, printf("line %d: %s\n", __LINE__, #x); } while (0)
static AudioOutBuffers output(void) {
    return (AudioOutBuffers){.s = {.format = OUT_FMT_PCM16, .channels = 2, .rate = OUT_RATE, .frame_bytes = 4, .threshold = -1,
                                   .started = 1, .gain = 1.0f, .gain_want = 1.0f}};
}
/* `frames` frames that count up from `from`, in steps the mixer's scale leaves apart */
static const uint8_t *sound(int from, int frames) {
    static int16_t in[2048];
    for (int k = 0; k < frames; k++) in[2 * k] = (int16_t)(2 * (from + k)), in[2 * k + 1] = (int16_t)-in[2 * k];
    return (const uint8_t *)in;
}
int main(void) {
    {   /* four buffers of 480 frames taken in blocks of 240, appended again as they come back: every frame once */
        AudioOutBuffers o = output();
        int wrote = 0, heard = 0;
        for (uint64_t b = 1; b <= 4; b++, wrote += 480) CHECK(audio_out_buffers_append(&o, b, sound(wrote, 480), 480));
        CHECK(!audio_out_buffers_take(&o) && audio_out_buffers_has(&o, 4) && !audio_out_buffers_has(&o, 5));
        for (int block = 0; block < 40; block++) {
            int16_t pcm[480] = {0};
            audio_out_mix(&o.s, pcm, 240, 2);
            for (int k = 0; k < 240; k++, heard++) CHECK(abs(pcm[2 * k] - 2 * heard) <= 1 && abs(pcm[2 * k + 1] + 2 * heard) <= 1);
            CHECK(audio_out_buffers_release(&o) == block % 2);   /* (its first half gives nothing back) */
            const uint64_t back = audio_out_buffers_take(&o);
            CHECK(back == (block % 2 ? (uint64_t)(block / 2) % 4 + 1 : 0) && !audio_out_buffers_take(&o));
            if (!back) continue;
            CHECK(audio_out_buffers_append(&o, back, sound(wrote, 480), 480));
            wrote += 480;
        }
        CHECK(!o.s.missed && wrote - heard == o.s.filled);
        free(o.s.ring);
    }
    {   /* a longer buffer while others wait, across the ring's end: the ring grows, nothing is lost */
        AudioOutBuffers o = output();
        audio_out_buffers_append(&o, 1, sound(0, 100), 100);
        int16_t pcm[2 * 360] = {0};
        audio_out_mix(&o.s, pcm, 60, 2);
        audio_out_buffers_append(&o, 2, sound(100, 150), 150);
        audio_out_buffers_append(&o, 3, sound(250, 170), 170);
        audio_out_mix(&o.s, memset(pcm, 0, sizeof pcm), 360, 2);
        for (int k = 0; k < 360; k++) CHECK(abs(pcm[2 * k] - 2 * (60 + k)) <= 1);
        CHECK(audio_out_buffers_release(&o) == 3 && !o.s.missed);
        free(o.s.ring);
    }
    {   /* 32 at most, those given back and not taken counted; one with no sound comes back too */
        AudioOutBuffers o = output();
        for (uint64_t b = 1; b <= OUT_BUFFERS; b++) CHECK(audio_out_buffers_append(&o, b, NULL, 0));
        CHECK(!audio_out_buffers_append(&o, 99, NULL, 0) && audio_out_buffers_release(&o) == OUT_BUFFERS);
        CHECK(!audio_out_buffers_append(&o, 99, NULL, 0) && audio_out_buffers_take(&o) == 1 && audio_out_buffers_append(&o, 99, NULL, 0));
        free(o.s.ring);
    }
    {   /* stopped: what waits comes back unheard */
        AudioOutBuffers o = output();
        audio_out_buffers_append(&o, 7, sound(5, 480), 480);
        audio_out_buffers_append(&o, 8, sound(5, 480), 480);
        CHECK(audio_out_buffers_flush(&o) == 2 && audio_out_buffers_take(&o) == 7 && audio_out_buffers_take(&o) == 8);
        int16_t pcm[2] = {0};
        audio_out_mix(&o.s, pcm, 1, 2);
        CHECK(!pcm[0] && o.s.missed == 1);
        free(o.s.ring);
    }
    {   /* flushed half way: what was dropped has not played, and what follows counts on */
        AudioOutBuffers o = output();
        int16_t pcm[480] = {0};
        audio_out_buffers_append(&o, 7, sound(0, 480), 480);
        audio_out_mix(&o.s, pcm, 240, 2);
        CHECK(o.s.taken == 240 && audio_out_buffers_flush(&o) == 1 && o.s.taken == 240);
        audio_out_mix(&o.s, pcm, 240, 2);   /* (nothing to take) */
        audio_out_buffers_append(&o, 8, sound(0, 480), 480);
        audio_out_mix(&o.s, pcm, 240, 2);
        CHECK(o.s.taken == 480 && !audio_out_buffers_release(&o));
        free(o.s.ring);
    }
    return bad != 0;
}
