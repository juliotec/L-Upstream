/* An nn::audio AudioOut's buffers over an output stream (audio_out_stream.h): the game appends whole buffers, and gets each back
   once its last frame was taken. Plain C with no lock of its own (nn_audio_out_buffers.c holds one), so the checks run it without
   a game. */
#ifndef HOS_AUDIO_OUT_BUFFERS_H
#define HOS_AUDIO_OUT_BUFFERS_H
#include "audio_out_stream.h"
#include <stdlib.h>

enum { OUT_BUFFERS = 32 };   /* the SDK's: a 33rd append is refused */
typedef struct {
    AudioOutStream s;             /* 48 kHz; its ring grows to what the buffers hold */
    struct { uint64_t buffer; int64_t end; } queue[OUT_BUFFERS];   /* end: the frames appended up to its last one */
    unsigned first, released, appended;   /* counts from the start: first..released are the game's to take, released..appended play */
    int64_t frames;               /* appended in all */
} AudioOutBuffers;

/* Every buffer whose last frame was taken given back; how many */
static inline int audio_out_buffers_release(AudioOutBuffers *o) {
    const int64_t taken = o->frames - o->s.filled;
    int n = 0;
    while (o->released != o->appended && o->queue[o->released % OUT_BUFFERS].end <= taken) o->released++, n++;
    return n;
}
/* The buffer `buffer` with its frames, copied. 0: there is no room for another */
static inline int audio_out_buffers_append(AudioOutBuffers *o, uint64_t buffer, const uint8_t *from, int frames) {
    if (o->appended - o->first == OUT_BUFFERS) return 0;
    if (o->s.capacity - o->s.filled < frames) {
        const int64_t capacity = 2 * ((int64_t)o->s.filled + frames);
        uint8_t *ring = capacity < 1 << 26 ? (uint8_t *)malloc((size_t)capacity * (size_t)o->s.frame_bytes) : NULL;
        if (!ring) return 0;
        for (int k = 0; k < o->s.filled; k++)
            memcpy(ring + (size_t)k * (size_t)o->s.frame_bytes,
                   o->s.ring + (size_t)((o->s.start + k) % o->s.capacity) * (size_t)o->s.frame_bytes, (size_t)o->s.frame_bytes);
        free(o->s.ring);
        o->s.ring = ring, o->s.capacity = (int)capacity, o->s.start = 0;
    }
    o->frames += frames ? audio_out_write(&o->s, from, frames) : 0;
    o->queue[o->appended % OUT_BUFFERS].buffer = buffer;
    o->queue[o->appended++ % OUT_BUFFERS].end = o->frames;
    return 1;
}
/* The oldest buffer given back, 0 with none */
static inline uint64_t audio_out_buffers_take(AudioOutBuffers *o) {
    return o->first == o->released ? 0 : o->queue[o->first++ % OUT_BUFFERS].buffer;
}
static inline int audio_out_buffers_has(const AudioOutBuffers *o, uint64_t buffer) {
    for (unsigned k = o->first; k != o->appended; k++)
        if (o->queue[k % OUT_BUFFERS].buffer == buffer) return 1;
    return 0;
}
/* What waits to play is dropped, its buffers given back; how many */
static inline int audio_out_buffers_flush(AudioOutBuffers *o) {
    o->s.filled = 0;
    return audio_out_buffers_release(o);
}
#endif
