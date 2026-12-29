/* A hardware Opus decoder's requests (nn::codec's decoder manager): packets the game has queued wait, are decoded together
   when it asks for that, and stay complete until it takes their sound, in order. Each holds one of the manager's shared
   buffers from the start to the end. The caller holds the decoder's lock. */
#ifndef HOS_OPUS_REQUESTS_H
#define HOS_OPUS_REQUESTS_H
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct OpusRequest {
    struct OpusRequest *next;
    uint32_t size;      /* the packet's bytes; once complete, the sound's */
    uint8_t data[];     /* the packet, then the sound over it: room for the longer one */
} OpusRequest;

typedef struct {
    OpusRequest *first, **end;   /* the completed ones first, then those that wait */
    uint32_t completed, waiting;
    uint32_t sound;              /* the most bytes of sound a packet makes */
} OpusRequests;

/* packet -> interleaved 16-bit sound of at most room bytes; its bytes, or 0 for a packet that does not decode */
typedef uint32_t (*OpusDecodeFn)(void *decoder, const uint8_t *packet, uint32_t size, uint8_t *sound, uint32_t room);

static inline void opus_requests_init(OpusRequests *q, uint32_t sound) {
    *q = (OpusRequests){0};
    q->end = &q->first;
    q->sound = sound;
}
static inline int opus_requests_add(OpusRequests *q, const uint8_t *packet, uint32_t size) {
    OpusRequest *r = (OpusRequest *)malloc(sizeof *r + (size > q->sound ? size : q->sound));
    if (!r) return 0;
    r->next = NULL;
    r->size = size;
    memcpy(r->data, packet, size);
    *q->end = r;
    q->end = &r->next;
    q->waiting++;
    return 1;
}
/* scratch: q->sound bytes. A packet that does not decode is silence of its length, so what follows stays in time */
static inline uint32_t opus_requests_decode(OpusRequests *q, OpusDecodeFn decode, void *decoder, uint8_t *scratch) {
    OpusRequest *r = q->first;
    for (uint32_t i = 0; i < q->completed; i++) r = r->next;
    const uint32_t n = q->waiting;
    for (; r; r = r->next) {
        uint32_t made = decode(decoder, r->data, r->size, scratch, q->sound);
        if (!made) memset(scratch, 0, made = q->sound);
        memcpy(r->data, scratch, made);
        r->size = made;
    }
    q->completed += n;
    q->waiting = 0;
    return n;
}
/* the oldest sound's bytes, copied to out; 0 when there is none, or no room for it (it stays then) */
static inline uint32_t opus_requests_take(OpusRequests *q, uint8_t *out, uint64_t room) {
    OpusRequest *r = q->first;
    if (!q->completed || r->size > room) return 0;
    const uint32_t size = r->size;
    memcpy(out, r->data, size);
    q->first = r->next;
    if (!q->first) q->end = &q->first;
    q->completed--;
    free(r);
    return size;
}
/* all of them dropped; how many there were */
static inline uint32_t opus_requests_clear(OpusRequests *q) {
    const uint32_t n = q->completed + q->waiting;
    for (OpusRequest *r = q->first; r;) {
        OpusRequest *next = r->next;
        free(r);
        r = next;
    }
    opus_requests_init(q, q->sound);
    return n;
}
#endif
