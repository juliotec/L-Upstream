/* nn::codec's packets of several Opus streams (host/opus_multi.h): six tones encoded as 5.1 come back each on its own channel, and what is
   cut short or has no room is refused with the console's results. */
#include "host/opus_multi.h"
#include <math.h>
#include <stdio.h>
#include <string.h>
static int bad;
#define CHECK(x) do { if (!(x)) bad++, printf("line %d: %s\n", __LINE__, #x); } while (0)
enum { FRAMES = 960, CHANNELS = 6 };
static const double TAU = 6.283185307179586;
static double tone(int channel) { return 300.0 * (channel + 1); }   /* Hz: whole turns in a packet's 20 ms */
/* how much of the tone hz a channel has, 1 for the whole of what went in */
static double share(const int16_t *pcm, int channel, double hz) {
    double re = 0, im = 0;
    for (int k = 0; k < FRAMES; k++) {
        const double v = pcm[k * CHANNELS + channel] / 8000.0, a = TAU * hz * k / 48000.0;
        re += v * cos(a), im += v * sin(a);
    }
    return 2.0 * sqrt(re * re + im * im) / FRAMES;
}
int main(void) {
    const uint8_t mapping[CHANNELS] = {0, 1, 4, 5, 2, 3};   /* two stereo streams, then two mono ones */
    int err = 0;
    OpusMSEncoder *e = opus_multistream_encoder_create(48000, CHANNELS, 4, 2, mapping, OPUS_APPLICATION_AUDIO, &err);
    OpusMSDecoder *d = opus_multistream_decoder_create(48000, CHANNELS, 4, 2, mapping, &err);
    CHECK(e && d);
    if (!e || !d) return 1;
    opus_multistream_encoder_ctl(e, OPUS_SET_BITRATE(600000));
    static int16_t in[FRAMES * CHANNELS], out[FRAMES * CHANNELS];
    static uint8_t packet[8 + 8000];
    uint64_t used = 0;
    int frames = 0, len = 0;
    for (int turn = 0; turn < 10; turn++) {
        for (int k = 0; k < FRAMES * CHANNELS; k++) in[k] = (int16_t)lrint(8000.0 * sin(TAU * tone(k % CHANNELS) * (k / CHANNELS) / 48000.0));
        len = opus_multistream_encode(e, in, FRAMES, packet + 8, (opus_int32)sizeof packet - 8);
        CHECK(len > 0);
        packet[2] = (uint8_t)(len >> 8), packet[3] = (uint8_t)len;
        CHECK(opus_multi_decode(d, CHANNELS, packet, sizeof packet, out, sizeof out, &used, &frames) == OPUS_RESULT_OK);
        CHECK(used == 8u + (uint64_t)len && frames == FRAMES);
    }
    for (int channel = 0; channel < CHANNELS; channel++)
        for (int of = 0; of < CHANNELS; of++) {
            if (channel == 3 || of == 3) continue;   /* (the low channel keeps its lowest part alone) */
            const double s = share(out, channel, tone(of));
            CHECK(channel == of ? s > 0.8 && s < 1.2 : s < 0.1);
        }
    const uint64_t whole = 8u + (uint64_t)len;
    CHECK(opus_multi_decode(d, CHANNELS, packet, 7, out, sizeof out, &used, &frames) == OPUS_RESULT_SHORT_DATA);
    CHECK(opus_multi_decode(d, CHANNELS, packet, whole - 1, out, sizeof out, &used, &frames) == OPUS_RESULT_SHORT_DATA);
    CHECK(opus_multi_decode(d, CHANNELS, packet, whole, out, sizeof out - 2, &used, &frames) == OPUS_RESULT_SHORT_ROOM);
    CHECK(opus_multi_decode(d, CHANNELS, packet, whole, out, 0, &used, &frames) == OPUS_RESULT_SHORT_ROOM);
    memset(packet, 0, 8);
    CHECK(opus_multi_decode(d, CHANNELS, packet, whole, out, sizeof out, &used, &frames) == OPUS_RESULT_BAD_DATA);
    memset(packet + 8, 0xFF, 40), packet[3] = 40;
    CHECK(opus_multi_decode(d, CHANNELS, packet, 48, out, sizeof out, &used, &frames) == OPUS_RESULT_BAD_DATA);
    opus_multistream_encoder_destroy(e), opus_multistream_decoder_destroy(d);
    return bad != 0;
}
