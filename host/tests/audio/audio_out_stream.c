/* An output stream of nn::audio (host/audio_out_stream.h): what the mixer gets of what a game wrote. */
#include "host/audio_out_stream.h"
#include <stdio.h>
static int bad;
#define CHECK(x) do { if (!(x)) bad++, printf("line %d: %s\n", __LINE__, #x); } while (0)
static uint8_t ring[4096];
static AudioOutStream stream(int format, int channels, int rate, int capacity) {
    return (AudioOutStream){.format = format, .channels = channels, .rate = rate, .frame_bytes = channels * audio_out_sample_bytes(format),
                            .capacity = capacity, .ring = ring, .started = 1, .gain = 1.0f, .gain_want = 1.0f};
}
int main(void) {
    const float quarter[2] = {0.25f, -0.5f};
    {   /* a ring that wraps gives every frame once, in order; what does not fit is not taken */
        AudioOutStream s = stream(OUT_FMT_FLOAT, 2, 48000, 8);
        s.threshold = 4;
        int wrote = 0, read = 0;
        for (int turn = 0; turn < 20; turn++) {
            float in[6][2];
            for (int k = 0; k < 6; k++) in[k][0] = (float)(wrote + k) / 1024.0f, in[k][1] = -in[k][0];
            const int room = s.capacity - s.filled, n = audio_out_write(&s, (const uint8_t *)in, 6);
            CHECK(n == (room < 6 ? room : 6));
            wrote += n;
            int16_t pcm[3 * 2] = {0};
            const int told = audio_out_mix(&s, pcm, 3, 2);
            CHECK(told == (s.filled <= 4));
            for (int k = 0; k < 3; k++, read++) CHECK(pcm[2 * k] == (int16_t)(32767.0f * (float)read / 1024.0f) && pcm[2 * k + 1] == -pcm[2 * k]);
        }
        CHECK(wrote - read == s.filled && !s.missed);
    }
    {   /* added to what is there, and never past full scale; nothing written is silence, counted */
        AudioOutStream s = stream(OUT_FMT_FLOAT, 2, 48000, 8);
        audio_out_write(&s, (const uint8_t *)quarter, 1);
        int16_t pcm[4] = {30000, 100, 7, 8};
        CHECK(audio_out_mix(&s, pcm, 2, 2) && pcm[0] == 32767 && pcm[1] == 100 - 16383 && pcm[2] == 7 && pcm[3] == 8 && s.missed == 1);
    }
    {   /* stopped: nothing taken, nothing told */
        AudioOutStream s = stream(OUT_FMT_FLOAT, 2, 48000, 8);
        s.started = 0;
        audio_out_write(&s, (const uint8_t *)quarter, 1);
        int16_t pcm[2] = {0};
        CHECK(!audio_out_mix(&s, pcm, 1, 2) && !pcm[0] && s.filled == 1);
    }
    {   /* half the rate: twice the frames, between two of the game's */
        AudioOutStream s = stream(OUT_FMT_PCM16, 1, 24000, 8);
        const int16_t in[3] = {0, 8000, 16000};
        audio_out_write(&s, (const uint8_t *)in, 3);
        int16_t pcm[8] = {0};
        audio_out_mix(&s, pcm, 4, 2);
        CHECK(pcm[0] == 0 && pcm[2] > 3900 && pcm[2] < 4100 && pcm[4] > 7900 && pcm[4] < 8100 && pcm[3] == pcm[2] && s.filled == 1);
    }
    {   /* 5.1 on a stereo device: the centre and the rear in both sides; stereo on a 5.1 device: in front alone */
        AudioOutStream s = stream(OUT_FMT_FLOAT, 6, 48000, 8);
        const float in[6] = {0.1f, 0.2f, 0.1f, 0.9f, 0.1f, 0.0f};
        audio_out_write(&s, (const uint8_t *)in, 1);
        float out[6];
        audio_out_frame(&s, 0, out, 2);
        CHECK(out[0] > 0.2413f && out[0] < 0.2415f && out[1] > 0.2706f && out[1] < 0.2708f);
        s = stream(OUT_FMT_FLOAT, 2, 48000, 8);
        audio_out_write(&s, (const uint8_t *)quarter, 1);
        audio_out_frame(&s, 0, out, 6);
        CHECK(out[0] == 0.25f && out[1] == -0.5f && !out[2] && !out[3] && !out[4] && !out[5]);
    }
    {   /* 24-bit samples' sign */
        const uint8_t low[3] = {0x00, 0x00, 0x80};
        CHECK(audio_out_sample(low, OUT_FMT_PCM24) == -1.0f);
    }
    return bad != 0;
}
