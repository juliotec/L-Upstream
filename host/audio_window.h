/* A short, one-shot prefix omission on a group of fresh mono DSP-ADPCM voices.
   Pure matching and cursor arithmetic, shared with the host's game-free tests. */
#ifndef LONGSHOT_AUDIO_WINDOW_H
#define LONGSHOT_AUDIO_WINDOW_H
#include "audio_source.h"

enum { WINDOW_CHANNELS = 3, WINDOW_PREFIX = 256, WINDOW_FRAMES = WINDOW_PREFIX / 8 * 14 };

typedef struct {
    const uint8_t *start;
    const uint8_t *coefficients;
    int16_t initial[2], history[2];   /* before the stream, then before the selected start */
} WindowChannel;

/* AdpcmContext starts with predScale. The decoder takes the two signed
   history values after it and reads predictor and scale from each block. */
static inline void adpcm_history(const uint8_t *ctx, int16_t *yn1, int16_t *yn2) {
    *yn1 = (int16_t)audio_source_u16(ctx + 2);
    *yn2 = (int16_t)audio_source_u16(ctx + 4);
}

typedef struct {
    WindowChannel channels[WINDOW_CHANNELS];
    unsigned count, rate, frames, first, ramp;
    size_t bytes;
} AudioWindow;

/* The bytes are immutable for the life of the renderer. The caller has already
   resolved the position in this particular stream and primed each decoder. */
static inline int window_source(AudioWindow *out, const uint8_t *data, size_t size,
                                uint32_t first, uint32_t ramp, const int16_t *history) {
    if (!data || !history || !audio_source_is_bwav(data, size) || audio_source_u16(data + 12)) return 0;
    const unsigned n = audio_source_u16(data + BWAV_CHANNELS);
    if (n < 2 || n > WINDOW_CHANNELS) return 0;
    const unsigned rate = audio_source_u32(data + BWAV_HEADER + 4);
    const unsigned frames = audio_source_u32(data + BWAV_HEADER + 8);
    if (!rate || rate > 192000 || frames > INT32_MAX || frames < WINDOW_FRAMES ||
        !first || first >= frames / 2 || ramp > rate / 100) return 0;
    const size_t bytes = ((size_t)frames + 13) / 14 * 8;
    size_t after = BWAV_HEADER + n * BWAV_CHANNEL;
    *out = (AudioWindow){.count=n, .rate=rate, .frames=frames, .first=first, .ramp=ramp, .bytes=bytes};
    for (unsigned i = 0; i < n; i++) {
        const uint8_t *h = data + BWAV_HEADER + i * BWAV_CHANNEL;
        const size_t start = audio_source_u32(h + BWAV_CHANNEL_SAMPLES);
        if (audio_source_u16(h) != 1 || audio_source_u16(h + 2) != i || audio_source_u32(h + 4) != rate ||
            audio_source_u32(h + 8) != frames || audio_source_u32(h + 12) != frames ||
            audio_source_u32(h + 60) != UINT32_MAX || audio_source_u32(h + 48) != start ||
            start < after || start > size || bytes > size - start) return 0;
        after = start + bytes;
        WindowChannel *ch = &out->channels[i];
        ch->start = data + start;
        ch->coefficients = h + 16;
        adpcm_history(h + 68, &ch->initial[0], &ch->initial[1]);
        ch->history[0] = history[2*i];
        ch->history[1] = history[2*i + 1];
    }
    return 1;
}

/* The renderer can receive prefetch bytes without a header. A channel needs
   both its original predictor table and the exact start of its compressed data. */
static inline int window_channel(const AudioWindow *w, const int16_t *coeff, const uint8_t *data, size_t size) {
    if (size < WINDOW_PREFIX) return -1;
    int hit = -1;
    for (unsigned i = 0; i < w->count; i++) {
        const WindowChannel *ch = &w->channels[i];
        if (memcmp(ch->coefficients, coeff, 32) || memcmp(ch->start, data, WINDOW_PREFIX)) continue;
        if (hit >= 0) return -1;
        hit = (int)i;
    }
    return hit;
}

typedef struct {
    uint64_t buffers[WINDOW_CHANNELS];
    unsigned seen;
    uint64_t size;
    int32_t end;
} WindowGroup;

/* One renderer update, no duplicate, partial, overlapping or differently sized buffers. */
static inline int window_add(WindowGroup *group, unsigned ch, uint64_t buffer, uint64_t size, int32_t end) {
    if (ch >= WINDOW_CHANNELS || !buffer || size < WINDOW_PREFIX || end < WINDOW_FRAMES ||
        (group->seen & (1u << ch)) || (group->seen && (group->size != size || group->end != end))) return 0;
    for (unsigned i = 0; i < WINDOW_CHANNELS; i++) {
        const uint64_t other = group->buffers[i];
        if (other && (buffer > other ? buffer - other : other - buffer) < size) return 0;
    }
    group->buffers[ch] = buffer;
    group->seen |= 1u << ch;
    group->size = size;
    group->end = end;
    return 1;
}

/* A prior append belongs to a different attempt, even if its samples are
   identical. A partial match consumes this opportunity without changing a voice. */
static inline int window_fresh(int64_t ticket, int64_t appended, int running, int used,
                               int64_t played, double fraction, float pitch, int32_t start, int loop) {
    return ticket > 0 && ticket == appended && running && !used && played == 0 &&
           fraction == 0 && pitch == 1.0f && start == 0 && !loop;
}

/* The output cursor always advances by one. Native events need to see the
   opening's progress too. Bound the queue advance to three samples for each
   one rendered until it reaches the same position, then keep them together. */
static inline uint32_t window_target(uint32_t output, uint32_t first) {
    const uint64_t fast = (uint64_t)output * 3;
    const uint64_t next = (uint64_t)output + first;
    return (uint32_t)(fast < next ? fast : next);
}

#endif
