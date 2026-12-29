/* nn::codec: the hardware Opus decoder, on libopus (third_party/opus).

   Input packets come as on the hardware decoder: an 8-byte header {u32 big-endian payload size, u32 big-endian
   final range} then the Opus packet. DecodeOpusInterleavedWithHardware decodes one packet into interleaved
   16-bit PCM and says how many bytes it consumed (header + payload) and how many samples (per channel) it made.
   Each HardwareOpusDecoderType gets our handle in its first 8 bytes.

   A game may instead share the decoder between many streams through a manager: it queues packets, has all that wait decoded
   at once, and takes the sound later (opus_requests.h). They are decoded in that call, on the thread that makes it. */
#include "hos.h"
#include "opus_requests.h"
#include <stdio.h>
#include <string.h>
#include <opus.h>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#define CODEC_MAGIC 0x4F505553u   /* 'OPUS' */
#define MAX_DECODERS 512
#define MAX_MANAGERS 8

typedef struct {
    OpusDecoder *dec;
    int rate, channels;
    uint64_t manager;     /* its HardwareOpusDecoderManagerType, 0 for a decoder of its own */
    SRWLOCK lock;         /* (the requests' and, with a manager, the decoder's) */
    OpusRequests requests;
} Dec;
static Dec decs[MAX_DECODERS];
static volatile LONG decs_lock;

static void dlock(void) { while (InterlockedExchange(&decs_lock, 1)) hos_sleep_ns(1000); }
static void dunlock(void) { InterlockedExchange(&decs_lock, 0); }

static Dec *dec_of(uint64_t obj) {
    if (!obj) return NULL;
    const uint64_t h = G64(obj);
    if ((uint32_t)(h >> 32) != CODEC_MAGIC) return NULL;
    const uint32_t i = (uint32_t)h;
    return i < MAX_DECODERS && decs[i].dec ? &decs[i] : NULL;
}
void hos_system_event_init(uint64_t key, int autoclear);
static uint32_t be32(const uint8_t *p) { return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3]; }

/* GetHardwareOpusDecoderWorkBufferSize(int sampleRate, int channelCount, ...): the game allocates it; we keep our
   state on the host */
HLE(_ZN2nn5codec36GetHardwareOpusDecoderWorkBufferSizeEiii) { RET(0x1000); }

/* InitializeHardwareOpusDecoder(HardwareOpusDecoderType*, int sampleRate, int channelCount, void* workBuffer,
                                 size_t workBufferSize, int option) -> Result */
static Dec *decoder_init(Ctx *c) {
    const int rate = (int)ARG(1), channels = (int)ARG(2);
    int err = 0;
    OpusDecoder *d = opus_decoder_create(rate, channels, &err);
    if (!d || err != OPUS_OK) {
        hos_log("codec: Opus decoder %d Hz %d channels not created (%d)", rate, channels, err);
        RET(0x1F0);   /* (any failure result) */
        return NULL;
    }
    dlock();
    int i = 0;
    while (i < MAX_DECODERS && decs[i].dec) i++;
    if (i == MAX_DECODERS) {
        dunlock();
        opus_decoder_destroy(d);
        RET(0x1F0);
        return NULL;
    }
    decs[i].dec = d;
    decs[i].rate = rate;
    decs[i].channels = channels;
    decs[i].manager = 0;
    G64(ARG(0)) = (uint64_t)CODEC_MAGIC << 32 | (uint32_t)i;
    dunlock();
    static int logged;
    if (logged++ < 8) hos_log_at(HOS_LOG_DEBUG, "codec: Opus decoder %d: %d Hz, %d channels", i, rate, channels);
    RET(0);
    return &decs[i];
}
HLE(_ZN2nn5codec29InitializeHardwareOpusDecoderEPNS0_23HardwareOpusDecoderTypeEiiPvmi) { decoder_init(c); }

/* ---- the manager ---- */
typedef struct {
    uint64_t obj, event;             /* the guest's HardwareOpusDecoderManagerType and SystemEventType */
    int decoders, buffers;           /* how many it was made for */
    volatile LONG used, in_use;      /* its decoders, and the buffers their requests hold */
} Manager;
static Manager managers[MAX_MANAGERS];
static Manager *manager_of(uint64_t obj) {
    for (int i = 0; obj && i < MAX_MANAGERS; i++)
        if (managers[i].obj == obj) return &managers[i];
    return NULL;
}
static void requests_drop(Dec *d) {
    Manager *m = manager_of(d->manager);
    AcquireSRWLockExclusive(&d->lock);
    const uint32_t n = opus_requests_clear(&d->requests);
    ReleaseSRWLockExclusive(&d->lock);
    if (m) InterlockedExchangeAdd(&m->in_use, -(LONG)n);
}
/* the bytes of sound in a packet of duration (ns) */
static uint32_t frame_bytes(int rate, int channels, int64_t duration) {
    if (duration <= 0 || duration > 120000000) duration = 20000000;
    return (uint32_t)(rate * duration / 1000000000) * 2 * (uint32_t)channels;
}
static uint32_t decode_request(void *decoder, const uint8_t *packet, uint32_t size, uint8_t *sound, uint32_t room) {
    const Dec *d = (const Dec *)decoder;
    const int n = opus_decode(d->dec, packet, (opus_int32)size, (opus_int16 *)sound, (int)(room / (2u * (uint32_t)d->channels)), 0);
    return n > 0 ? (uint32_t)n * 2 * (uint32_t)d->channels : 0;
}
HLE(_ZN2nn5codec27FinalizeHardwareOpusDecoderEPNS0_23HardwareOpusDecoderTypeE) {
    dlock();
    Dec *d = dec_of(ARG(0));
    if (d) {
        if (d->manager) {
            requests_drop(d);
            Manager *m = manager_of(d->manager);
            if (m) InterlockedDecrement(&m->used);
        }
        AcquireSRWLockExclusive(&d->lock);   /* (its manager's decoding may be on it, on another thread) */
        opus_decoder_destroy(d->dec);
        d->dec = NULL;
        d->manager = 0;
        ReleaseSRWLockExclusive(&d->lock);
        G64(ARG(0)) = 0;
    }
    dunlock();
}
HLE(_ZN2nn5codec24ResetHardwareOpusDecoderEPNS0_23HardwareOpusDecoderTypeE) {
    Dec *d = dec_of(ARG(0));
    if (d && d->manager) requests_drop(d);
    if (d) {
        AcquireSRWLockExclusive(&d->lock);
        if (d->dec) opus_decoder_ctl(d->dec, OPUS_RESET_STATE);
        ReleaseSRWLockExclusive(&d->lock);
    }
    RET(0);
}
HLE(_ZN2nn5codec32GetHardwareOpusDecoderSampleRateEPKNS0_23HardwareOpusDecoderTypeE) {
    Dec *d = dec_of(ARG(0));
    RET(d ? d->rate : 48000);
}
HLE(_ZN2nn5codec34GetHardwareOpusDecoderChannelCountEPKNS0_23HardwareOpusDecoderTypeE) {
    Dec *d = dec_of(ARG(0));
    RET(d ? d->channels : 2);
}

/* GetOpusPacketSize(const uint8* data, size_t size): the size of the packet the header describes, header included */
HLE(_ZN2nn5codec17GetOpusPacketSizeEPKhm) {
    const uint8_t *p = (const uint8_t *)GP(ARG(0));
    const uint64_t size = ARG(1);
    const uint64_t r = size >= 8 ? 8 + (uint64_t)be32(p) : 0;
    static int logged;
    if (logged++ < 6) hos_log_at(HOS_LOG_TRACE, "codec: GetOpusPacketSize(%#llx, %llu): header %08x %08x -> %llu", (unsigned long long)ARG(0),
                              (unsigned long long)size, be32(p), be32(p + 4), (unsigned long long)r);
    RET(r);
}

/* DecodeOpusInterleavedWithHardware(HardwareOpusDecoderType*, size_t* consumed, int* sampleCount, int16* out,
                                     size_t outSize, const void* in, size_t inSize) -> Result */
HLE(_ZN2nn5codec33DecodeOpusInterleavedWithHardwareEPNS0_23HardwareOpusDecoderTypeEPmPiPsmPKvm) {
    Dec *d = dec_of(ARG(0));
    const uint64_t out_size = ARG(4), in_size = ARG(6);
    /* (longshot) both buffers in guest memory, and the frame count an int (a 64-bit size was cut to any int) */
    const uint8_t *in = (const uint8_t *)hos_guest_range(ARG(5), in_size);
    if (!d || in_size < 8 || !in) { RET(0x1F0); return; }
    const uint32_t len = be32(in);
    if (len > in_size - 8) { RET(0x1F0); return; }
    const uint64_t room = out_size / (2 * (uint64_t)d->channels);
    const int frames = room < 5760 ? (int)room : 5760;   /* (Opus' longest packet: 120 ms at 48 kHz) */
    opus_int16 *out = (opus_int16 *)hos_guest_range(ARG(3), (uint64_t)frames * 2 * (uint64_t)d->channels);
    if (!out) { RET(0x1F0); return; }
    const int n = opus_decode(d->dec, in + 8, (opus_int32)len, out, frames, 0);
    static int logged;
    if (logged++ < 6)
        hos_log("codec: decode %u bytes (of %llu) -> %d samples (room for %d)", len, (unsigned long long)in_size, n, frames);
    if (n < 0) { RET(0x1F0); return; }
    if (ARG(1)) G64(ARG(1)) = 8 + (uint64_t)len;
    if (ARG(2)) G32(ARG(2)) = (uint32_t)n;
    RET(0);
}

/* (sampleRate, channelCount, nn::TimeSpan of a packet, decoders, I/O buffers): the game allocates it; ours is on the host */
HLE(_ZN2nn5codec43GetHardwareOpusDecoderManagerWorkBufferSizeEiiNS_8TimeSpanEii) { RET(0x1000); }

/* (manager, SystemEventType*, sampleRate, channelCount, TimeSpan, decoders, I/O buffers, workBuffer, size) -> Result.
   The event is made here, and signalled when requests are complete */
HLE(_ZN2nn5codec36InitializeHardwareOpusDecoderManagerEPNS0_30HardwareOpusDecoderManagerTypeEPNS_2os15SystemEventTypeEiiNS_8TimeSpanEiiPvm) {
    dlock();
    int i = 0;
    while (i < MAX_MANAGERS && managers[i].obj && managers[i].obj != ARG(0)) i++;
    if (i < MAX_MANAGERS)
        managers[i] = (Manager){.obj = ARG(0), .event = ARG(1), .decoders = (int)ARG(5), .buffers = (int)ARG(6)};
    dunlock();
    if (i == MAX_MANAGERS) { RET(0x1F0); return; }
    if (ARG(1)) hos_system_event_init(ARG(1), 1);
    hos_log("codec: Opus decoder manager: %d Hz, %d channels, %d decoders, %d buffers", (int)ARG(2), (int)ARG(3), (int)ARG(5), (int)ARG(6));
    RET(0);
}
HLE(_ZN2nn5codec34FinalizeHardwareOpusDecoderManagerEPNS0_30HardwareOpusDecoderManagerTypeE) {
    dlock();
    Manager *m = manager_of(ARG(0));
    for (int i = 0; m && i < MAX_DECODERS; i++) {   /* (a decoder that outlives it has none: another made at this address is not its own) */
        if (!decs[i].dec || decs[i].manager != ARG(0)) continue;
        requests_drop(&decs[i]);
        AcquireSRWLockExclusive(&decs[i].lock);
        decs[i].manager = 0;
        ReleaseSRWLockExclusive(&decs[i].lock);
    }
    if (m) *m = (Manager){0};
    dunlock();
}
HLE(_ZN2nn5codec49ValidateHardwareOpusDecoderManagerDecoderResourceEPKNS0_30HardwareOpusDecoderManagerTypeEiiNS_8TimeSpanE) {
    const Manager *m = manager_of(ARG(0));
    RET(m && m->used < m->decoders);
}
/* (decoder, sampleRate, channelCount, TimeSpan, manager) -> Result */
HLE(_ZN2nn5codec29InitializeHardwareOpusDecoderEPNS0_23HardwareOpusDecoderTypeEiiNS_8TimeSpanEPNS0_30HardwareOpusDecoderManagerTypeE) {
    Manager *m = manager_of(ARG(4));
    if (!m || m->used >= m->decoders) { RET(0x1F0); return; }
    Dec *d = decoder_init(c);
    if (!d) return;
    opus_requests_init(&d->requests, frame_bytes((int)ARG(1), (int)ARG(2), (int64_t)ARG(3)));
    d->manager = ARG(4);
    InterlockedIncrement(&m->used);
}
HLE(_ZN2nn5codec29GetHardwareOpusDecoderManagerEPNS0_23HardwareOpusDecoderTypeE) {
    const Dec *d = dec_of(ARG(0));
    RET(d ? d->manager : 0);
}

/* (decoder, size_t* consumed, const void* packet, size_t size) -> Result; the packet with its 8-byte header */
HLE(_ZN2nn5codec36EnqueueOpusDataToHardwareOpusDecoderEPNS0_23HardwareOpusDecoderTypeEPmPKvm) {
    Dec *d = dec_of(ARG(0));
    Manager *m = d ? manager_of(d->manager) : NULL;
    const uint8_t *in = (const uint8_t *)hos_guest_range(ARG(2), ARG(3));
    if (!m || !in || ARG(3) < 8 || be32(in) > ARG(3) - 8) { RET(0x1F0); return; }
    if (InterlockedIncrement(&m->in_use) > m->buffers) {
        InterlockedDecrement(&m->in_use);
        RET(0x1F0);
        return;
    }
    AcquireSRWLockExclusive(&d->lock);
    const int ok = opus_requests_add(&d->requests, in + 8, be32(in));
    ReleaseSRWLockExclusive(&d->lock);
    if (!ok) { InterlockedDecrement(&m->in_use); RET(0x1F0); return; }
    if (ARG(1)) G64(ARG(1)) = 8 + (uint64_t)be32(in);
    RET(0);
}
/* (manager): every packet that waits, in all its decoders */
HLE(_ZN2nn5codec34ExecuteHardwareOpusDecoderDecodingEPNS0_30HardwareOpusDecoderManagerTypeE) {
    const Manager *m = manager_of(ARG(0));
    if (!m) return;
    static _Alignas(16) __thread uint8_t scratch[5760 * 2 * 2 * 4];   /* (Opus' longest packet, 120 ms at 48 kHz, up to 8 channels) */
    uint32_t n = 0;
    for (int i = 0; i < MAX_DECODERS; i++) {
        Dec *d = &decs[i];
        if (!d->dec || d->manager != ARG(0)) continue;
        AcquireSRWLockExclusive(&d->lock);   /* (asked again with it held: the decoder may just have been finalized) */
        if (d->dec && d->manager == ARG(0) && d->requests.waiting && d->requests.sound <= sizeof scratch)
            n += opus_requests_decode(&d->requests, decode_request, d, scratch);
        ReleaseSRWLockExclusive(&d->lock);
    }
    if (n && m->event) hos_event_signal(m->event);
}
/* (decoder, int* samples per channel, int16* out, size_t bytes) -> Result */
HLE(_ZN2nn5codec48DequeuePcmInterleavedDataFromHardwareOpusDecoderEPNS0_23HardwareOpusDecoderTypeEPiPsm) {
    Dec *d = dec_of(ARG(0));
    Manager *m = d ? manager_of(d->manager) : NULL;
    const uint64_t room = m && ARG(3) > d->requests.sound ? d->requests.sound : ARG(3);
    uint8_t *out = m ? (uint8_t *)hos_guest_range(ARG(2), room) : NULL;
    if (!out) { RET(0x1F0); return; }
    AcquireSRWLockExclusive(&d->lock);
    const uint32_t size = opus_requests_take(&d->requests, out, room);
    ReleaseSRWLockExclusive(&d->lock);
    if (!size) { RET(0x1F0); return; }
    InterlockedDecrement(&m->in_use);
    if (ARG(1)) G32(ARG(1)) = size / (2 * (uint32_t)d->channels);
    RET(0);
}
HLE(_ZN2nn5codec47GetHardwareOpusDecoderWaitingDecodeRequestCountEPKNS0_23HardwareOpusDecoderTypeE) {
    const Dec *d = dec_of(ARG(0));
    RET(d ? d->requests.waiting : 0);
}
HLE(_ZN2nn5codec49GetHardwareOpusDecoderExecutingDecodeRequestCountEPKNS0_23HardwareOpusDecoderTypeE) { RET(0); }   /* (decoded in the call that starts them) */
HLE(_ZN2nn5codec49GetHardwareOpusDecoderCompletedDecodeRequestCountEPKNS0_23HardwareOpusDecoderTypeE) {
    const Dec *d = dec_of(ARG(0));
    RET(d ? d->requests.completed : 0);
}
#define MANAGER_COUNT(value) const Manager *m = manager_of(ARG(0)); RET(m ? (uint32_t)(value) : 0)
HLE(_ZN2nn5codec54GetHardwareOpusDecoderManagerTotalDecoderResourceCountEPKNS0_30HardwareOpusDecoderManagerTypeE) { MANAGER_COUNT(m->decoders); }
HLE(_ZN2nn5codec53GetHardwareOpusDecoderManagerFreeDecoderResourceCountEPKNS0_30HardwareOpusDecoderManagerTypeE) { MANAGER_COUNT(m->decoders - m->used); }
HLE(_ZN2nn5codec54GetHardwareOpusDecoderManagerUsingDecoderResourceCountEPKNS0_30HardwareOpusDecoderManagerTypeE) { MANAGER_COUNT(m->used); }
HLE(_ZN2nn5codec47GetHardwareOpusDecoderManagerTotalIoBufferCountEPKNS0_30HardwareOpusDecoderManagerTypeE) { MANAGER_COUNT(m->buffers); }
HLE(_ZN2nn5codec46GetHardwareOpusDecoderManagerFreeIoBufferCountEPKNS0_30HardwareOpusDecoderManagerTypeE) { MANAGER_COUNT(m->buffers - m->in_use); }
HLE(_ZN2nn5codec47GetHardwareOpusDecoderManagerUsingIoBufferCountEPKNS0_30HardwareOpusDecoderManagerTypeE) { MANAGER_COUNT(m->in_use); }
