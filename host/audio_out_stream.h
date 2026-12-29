/* One output stream of nn::audio: the game writes interleaved frames, the mixer takes 48 kHz blocks of the device's channels from
   it. Plain C with no lock of its own (nn_audio_out.c holds one), so the checks run it without a game. */
#ifndef HOS_AUDIO_OUT_STREAM_H
#define HOS_AUDIO_OUT_STREAM_H
#include <stdint.h>
#include <string.h>

enum { OUT_FMT_PCM8 = 1, OUT_FMT_PCM16, OUT_FMT_PCM24, OUT_FMT_PCM32, OUT_FMT_FLOAT };   /* nn::audio::SampleFormat */
enum { OUT_RATE = 48000, OUT_MAX_IN = 8 };

typedef struct {
    int format, channels, rate, frame_bytes, capacity;   /* capacity: frames */
    int threshold;                 /* the event is told when at most this many frames are left */
    int start, filled;             /* frames of the ring */
    uint8_t *ring;
    int started;
    double at;                     /* where between the ring's first frame and the next the mixer reads (another rate than 48 kHz) */
    float gain, gain_want;
    int64_t played, missed;        /* 48 kHz frames given, and those of them there was nothing for */
    int64_t taken;                 /* the game's frames the mixer went past: not those a flush dropped */
} AudioOutStream;

static inline int audio_out_sample_bytes(int format) {
    return format == OUT_FMT_PCM8 ? 1 : format == OUT_FMT_PCM16 ? 2 : format == OUT_FMT_PCM24 ? 3 : 4;
}
static inline float audio_out_sample(const uint8_t *p, int format) {
    int16_t s16; int32_t s32; float f;
    switch (format) {
    case OUT_FMT_PCM8: return (float)(int8_t)p[0] / 128.0f;
    case OUT_FMT_PCM16: memcpy(&s16, p, 2); return (float)s16 / 32768.0f;
    case OUT_FMT_PCM24: s32 = (int32_t)((uint32_t)p[0] << 8 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 24); return (float)s32 / 2147483648.0f;
    case OUT_FMT_PCM32: memcpy(&s32, p, 4); return (float)s32 / 2147483648.0f;
    default: memcpy(&f, p, 4); return f == f ? f : 0.0f;
    }
}

/* Frames written, as many as there is room for */
static inline int audio_out_write(AudioOutStream *s, const uint8_t *from, int frames) {
    const int room = s->capacity - s->filled, n = frames < room ? frames : room;
    for (int done = 0; done < n;) {
        const int at = (s->start + s->filled) % s->capacity, run = n - done < s->capacity - at ? n - done : s->capacity - at;
        memcpy(s->ring + (size_t)at * (size_t)s->frame_bytes, from + (size_t)done * (size_t)s->frame_bytes, (size_t)run * (size_t)s->frame_bytes);
        s->filled += run, done += run;
    }
    return n < 0 ? 0 : n;
}

/* A frame of the ring as the device's 2 or 6 channels (front left, right, centre, low, rear left, right) */
static inline void audio_out_frame(const AudioOutStream *s, int k, float *out, int channels) {
    const uint8_t *p = s->ring + (size_t)((s->start + k) % s->capacity) * (size_t)s->frame_bytes;
    float in[OUT_MAX_IN] = {0};
    for (int c = 0; c < s->channels; c++) in[c] = audio_out_sample(p + c * audio_out_sample_bytes(s->format), s->format);
    if (s->channels == 1) in[1] = in[0];
    for (int c = 0; c < channels; c++) out[c] = c < (s->channels == 1 ? 2 : s->channels) ? in[c] : 0.0f;
    if (channels == 2 && s->channels >= 6)
        for (int c = 0; c < 2; c++) out[c] = in[c] + 0.7071f * (in[2] + in[4 + c]);
}

/* A block of the mixer's added to pcm. 1: the game is to be told there is room (the event) */
static inline int audio_out_mix(AudioOutStream *s, int16_t *pcm, int frames, int channels) {
    if (!s->started) return 0;
    const double step = (double)s->rate / OUT_RATE;
    const float dg = (s->gain_want - s->gain) / (float)frames;
    for (int i = 0; i < frames; i++) {
        s->played++, s->gain += dg;
        if (!s->filled) { s->missed++; continue; }
        float a[OUT_MAX_IN], b[OUT_MAX_IN];
        audio_out_frame(s, 0, a, channels);
        audio_out_frame(s, s->filled > 1 ? 1 : 0, b, channels);
        for (int c = 0; c < channels; c++) {
            const float v = (float)pcm[i * channels + c] + 32767.0f * s->gain * (a[c] + (b[c] - a[c]) * (float)s->at);
            pcm[i * channels + c] = (int16_t)(v > 32767.0f ? 32767.0f : v < -32768.0f ? -32768.0f : v);
        }
        for (s->at += step; s->at >= 1.0 && s->filled; s->at -= 1.0) s->start = (s->start + 1) % s->capacity, s->filled--, s->taken++;
        if (!s->filled) s->at = 0.0;
    }
    s->gain = s->gain_want;
    return s->filled <= s->threshold;
}
#endif
