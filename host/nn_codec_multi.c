/* nn::codec: the Opus decoders of several streams (surround), the hardware one and the software one, both on libopus. Stereo and
   mono sound is nn_codec.c's. Each decoder object of the game's gets our handle in its first 8 bytes; its work buffer stays unused. */
#include "hos.h"
#include "opus_multi.h"
#include <windows.h>

#define MULTI_MAGIC 0x4F4D5553u   /* 'OMUS', the high word of a handle */
enum { MAX_MULTI = 64 };
static struct { OpusMSDecoder *dec; int rate, channels, streams, stereo; } decs[MAX_MULTI];
static SRWLOCK lock = SRWLOCK_INIT;   /* (the table's; a decoder is one thread's at a time, as on the console) */

static int index_of(uint64_t obj) {
    if (!obj) return -1;
    const uint64_t h = G64(obj);
    const uint32_t i = (uint32_t)h;
    return h >> 32 == MULTI_MAGIC && i < MAX_MULTI && decs[i].dec ? (int)i : -1;
}

/* (type *, rate, channels, streams, stereo streams, u8 const mapping[channels], ...) -> OpusResult */
static void multi_init(Ctx *c) {
    const int rate = (int)ARG(1), channels = (int)ARG(2), streams = (int)ARG(3), stereo = (int)ARG(4);
    const uint8_t *mapping = channels > 0 && channels <= 255 ? (const uint8_t *)hos_guest_range(ARG(5), (uint64_t)channels) : NULL;
    int err = OPUS_BAD_ARG;
    OpusMSDecoder *d = mapping && ARG(0) ? opus_multistream_decoder_create(rate, channels, streams, stereo, mapping, &err) : NULL;
    int i = 0;
    if (d) {
        AcquireSRWLockExclusive(&lock);
        while (i < MAX_MULTI && decs[i].dec) i++;
        if (i < MAX_MULTI) {
            decs[i].dec = d, decs[i].rate = rate, decs[i].channels = channels, decs[i].streams = streams, decs[i].stereo = stereo;
            G64(ARG(0)) = (uint64_t)MULTI_MAGIC << 32 | (uint32_t)i;
        }
        ReleaseSRWLockExclusive(&lock);
        if (i == MAX_MULTI) opus_multistream_decoder_destroy(d), d = NULL;
    }
    static int said;
    if (!d || said++ < 4)
        hos_log("codec: Opus decoder of %d streams (%d stereo), %d channels, %d Hz%s (%d)", streams, stereo, channels, rate, d ? "" : ": not created", err);
    RET(d ? OPUS_RESULT_OK : OPUS_RESULT_BAD_MEMORY);
}
static void multi_finalize(uint64_t obj) {
    AcquireSRWLockExclusive(&lock);
    const int i = index_of(obj);
    if (i >= 0) opus_multistream_decoder_destroy(decs[i].dec), decs[i].dec = NULL, G64(obj) = 0;
    ReleaseSRWLockExclusive(&lock);
}
static void multi_reset(uint64_t obj) {
    const int i = index_of(obj);
    if (i >= 0) opus_multistream_decoder_ctl(decs[i].dec, OPUS_RESET_STATE);
}
/* (type *, size_t *used, int *frames, s16 *out, size_t bytes of it, void const *in, size_t) -> OpusResult */
static void multi_decode(Ctx *c) {
    const int i = index_of(ARG(0));
    const uint8_t *in = (const uint8_t *)hos_guest_range(ARG(5), ARG(6));
    const uint64_t most = i < 0 ? 0 : OPUS_LONGEST * 2ull * (uint64_t)decs[i].channels, room = ARG(4) < most ? ARG(4) : most;
    int16_t *out = i < 0 ? NULL : (int16_t *)hos_guest_range(ARG(3), room);
    if (!in || !out) { RET(OPUS_RESULT_BAD_DATA); return; }
    uint64_t used = 0;
    int frames = 0;
    const int r = opus_multi_decode(decs[i].dec, decs[i].channels, in, ARG(6), out, room, &used, &frames);
    if (r == OPUS_RESULT_OK) G64(ARG(1)) = used, G32(ARG(2)) = (uint32_t)frames;
    RET(r);
}
#define MULTI_VALUE(field) do { const int i = index_of(ARG(0)); RET(i < 0 ? 0 : decs[i].field); } while (0)

/* ---- the hardware one's names. (rate, channels, streams, stereo streams[, option]): the game allocates it, ours is on the host ---- */
HLE(_ZN2nn5codec47GetHardwareOpusMultiStreamDecoderWorkBufferSizeEiiii) { RET(0x1000); }
HLE(_ZN2nn5codec47GetHardwareOpusMultiStreamDecoderWorkBufferSizeEiiiii) { RET(0x1000); }
HLE(_ZN2nn5codec40InitializeHardwareOpusMultiStreamDecoderEPNS0_34HardwareOpusMultiStreamDecoderTypeEiiiiPKhPvmi) { multi_init(c); }
HLE(_ZN2nn5codec38FinalizeHardwareOpusMultiStreamDecoderEPNS0_34HardwareOpusMultiStreamDecoderTypeE) { multi_finalize(ARG(0)); }
HLE(_ZN2nn5codec35ResetHardwareOpusMultiStreamDecoderEPNS0_34HardwareOpusMultiStreamDecoderTypeE) { multi_reset(ARG(0)); RET(OPUS_RESULT_OK); }
HLE(_ZN2nn5codec44DecodeOpusMultiStreamInterleavedWithHardwareEPNS0_34HardwareOpusMultiStreamDecoderTypeEPmPiPsmPKvm) { multi_decode(c); }
HLE(_ZN2nn5codec43GetHardwareOpusMultiStreamDecoderSampleRateEPKNS0_34HardwareOpusMultiStreamDecoderTypeE) { MULTI_VALUE(rate); }
HLE(_ZN2nn5codec45GetHardwareOpusMultiStreamDecoderChannelCountEPKNS0_34HardwareOpusMultiStreamDecoderTypeE) { MULTI_VALUE(channels); }
HLE(_ZN2nn5codec49GetHardwareOpusMultiStreamDecoderTotalStreamCountEPKNS0_34HardwareOpusMultiStreamDecoderTypeE) { MULTI_VALUE(streams); }
HLE(_ZN2nn5codec50GetHardwareOpusMultiStreamDecoderStereoStreamCountEPKNS0_34HardwareOpusMultiStreamDecoderTypeE) { MULTI_VALUE(stereo); }

/* ---- the software one's ---- */
HLE(_ZN2nn5codec39GetOpusMultiStreamDecoderWorkBufferSizeEiiii) { RET(0x1000); }
HLE(_ZN2nn5codec32InitializeOpusMultiStreamDecoderEPNS0_26OpusMultiStreamDecoderTypeEiiiiPKhPvm) { multi_init(c); }
HLE(_ZN2nn5codec30FinalizeOpusMultiStreamDecoderEPNS0_26OpusMultiStreamDecoderTypeE) { multi_finalize(ARG(0)); }
HLE(_ZN2nn5codec27ResetOpusMultiStreamDecoderEPNS0_26OpusMultiStreamDecoderTypeE) { multi_reset(ARG(0)); RET(OPUS_RESULT_OK); }
HLE(_ZN2nn5codec32DecodeOpusMultiStreamInterleavedEPNS0_26OpusMultiStreamDecoderTypeEPmPiPsmPKvm) { multi_decode(c); }
HLE(_ZN2nn5codec35GetOpusMultiStreamDecoderSampleRateEPKNS0_26OpusMultiStreamDecoderTypeE) { MULTI_VALUE(rate); }
HLE(_ZN2nn5codec37GetOpusMultiStreamDecoderChannelCountEPKNS0_26OpusMultiStreamDecoderTypeE) { MULTI_VALUE(channels); }
HLE(_ZN2nn5codec41GetOpusMultiStreamDecoderTotalStreamCountEPKNS0_26OpusMultiStreamDecoderTypeE) { MULTI_VALUE(streams); }
HLE(_ZN2nn5codec42GetOpusMultiStreamDecoderStereoStreamCountEPKNS0_26OpusMultiStreamDecoderTypeE) { MULTI_VALUE(stereo); }
