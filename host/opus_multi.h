/* An Opus packet of several streams (surround: a stereo stream a pair of speakers, a mono one for each other), as nn::codec takes it:
   {u32 big-endian size, u32 big-endian final range}, then the streams. Plain C over libopus, so the checks run it without a game. */
#ifndef HOS_OPUS_MULTI_H
#define HOS_OPUS_MULTI_H
#include <opus_multistream.h>
#include <stdint.h>

/* nn::codec::OpusResult, as its decoders return it */
enum { OPUS_RESULT_OK = 0, OPUS_RESULT_BAD_DATA = 4, OPUS_RESULT_SHORT_DATA = 6, OPUS_RESULT_SHORT_ROOM = 7, OPUS_RESULT_BAD_MEMORY = 8 };
enum { OPUS_LONGEST = 5760 };   /* a packet's frames at most: 120 ms at 48 kHz */

/* The packet at in to interleaved 16-bit sound at out, of `room` bytes. *used: its bytes with the header; *frames: samples a channel */
static inline int opus_multi_decode(OpusMSDecoder *d, int channels, const uint8_t *in, uint64_t size, int16_t *out, uint64_t room,
                                    uint64_t *used, int *frames) {
    if (size < 8) return OPUS_RESULT_SHORT_DATA;
    const uint32_t len = (uint32_t)in[0] << 24 | (uint32_t)in[1] << 16 | (uint32_t)in[2] << 8 | in[3];
    if (len > size - 8) return OPUS_RESULT_SHORT_DATA;
    if (!len || len > INT32_MAX) return OPUS_RESULT_BAD_DATA;   /* (libopus takes 0 bytes as a packet that was lost) */
    const uint64_t fit = room / (2 * (uint64_t)channels);
    if (!fit) return OPUS_RESULT_SHORT_ROOM;
    const int n = opus_multistream_decode(d, in + 8, (opus_int32)len, out, fit < OPUS_LONGEST ? (int)fit : OPUS_LONGEST, 0);
    if (n < 0) return n == OPUS_BUFFER_TOO_SMALL ? OPUS_RESULT_SHORT_ROOM : OPUS_RESULT_BAD_DATA;
    *used = 8 + (uint64_t)len, *frames = n;
    return OPUS_RESULT_OK;
}
#endif
