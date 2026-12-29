/* nn::audio's older output, AudioOut: a game's sound thread appends buffers of 16-bit frames at 48 kHz, and each is given back once
   it has played. The mixer takes them as it takes the newer output streams' frames (nn_audio_out.c), so the volume, the speakers'
   layout and the output device are the same. What a buffer holds is copied when it is appended; the event of an output opened with one is
   signalled after a block that gave any back.
   The game's objects have the SDK's layout, since a game may read them itself: AudioOut {rate, channels, SampleFormat, state,
   name[256] at 0x10}, AudioOutBuffer {the SDK's next, data at 8, its buffer's size, the sound's size}. */
#include "hos.h"
#include "audio_out_buffers.h"
#include <windows.h>

void hos_system_event_init(uint64_t key, int autoclear);
void hos_system_event_signal(uint64_t key);
void hos_audio_mixer_run(void);   /* nn_audio.c: the mixer, for a game that opens no audio renderer */

#define PARAMETER_MAGIC 0xCAFEull   /* the high 16 bits of an AudioOutParameter that was initialized */
#define FAILED 0x1F3
enum { MAX_OUTS = 12, STATE_STARTED = 0, STATE_STOPPED = 1 };
static const char DEVICE[] = "DeviceOut";
static struct { AudioOutBuffers b; uint64_t obj, event; } outs[MAX_OUTS];   /* obj: the game's AudioOut, 0 for a free one */
static SRWLOCK lock = SRWLOCK_INIT;

/* The statement run with the lock held, o the output of obj or NULL. The event to signal after it, 0 for none */
#define WITH_OUT(guest, ...) do { \
        uint64_t tell = 0; \
        AcquireSRWLockExclusive(&lock); \
        int i = 0; \
        while (i < MAX_OUTS && (!outs[i].obj || outs[i].obj != (guest))) i++; \
        AudioOutBuffers *o = i < MAX_OUTS ? &outs[i].b : NULL; \
        __VA_ARGS__; \
        ReleaseSRWLockExclusive(&lock); \
        if (tell) hos_system_event_signal(tell); \
    } while (0)

int hos_audio_out_buffers_started(void) {
    int n = 0;
    AcquireSRWLockShared(&lock);
    for (int i = 0; i < MAX_OUTS; i++) n += outs[i].obj && outs[i].b.s.started;
    ReleaseSRWLockShared(&lock);
    return n;
}
/* (the mixer's thread) Every started output's next frames added to the block */
void hos_audio_out_buffers_mix(int16_t *pcm, int frames, int channels) {
    uint64_t tell[MAX_OUTS];
    int n = 0;
    AcquireSRWLockExclusive(&lock);
    for (int i = 0; i < MAX_OUTS; i++) {
        if (!outs[i].obj || !outs[i].b.s.started) continue;
        audio_out_mix(&outs[i].b.s, pcm, frames, channels);
        if (audio_out_buffers_release(&outs[i].b) && outs[i].event) tell[n++] = outs[i].event;
    }
    ReleaseSRWLockExclusive(&lock);
    while (n) hos_system_event_signal(tell[--n]);
}

/* InitializeAudioOutParameter(AudioOutParameter *): {u32 rate, u16 channels, u16 magic}, 0 for the device's own */
HLE(_ZN2nn5audio27InitializeAudioOutParameterEPNS0_17AudioOutParameterE) { G64(ARG(0)) = PARAMETER_MAGIC << 48; }

static void open_out(Ctx *c, uint64_t obj, uint64_t event, uint64_t parameter) {
    const uint32_t rate = G32(parameter), wanted = G32(parameter + 4) & 0xFFFF;
    const int channels = wanted > 2 ? 6 : 2;   /* (the console's: stereo or 5.1, whatever was asked) */
    if (!obj) { RET(FAILED); return; }
    if (rate && rate != OUT_RATE) {
        hos_log("audio out: an output at %u Hz is not opened: the console has 48000 alone", rate);
        RET(FAILED); return;
    }
    int free_one = -1;
    WITH_OUT(obj, {
        for (int k = MAX_OUTS - 1; k >= 0; k--) if (!outs[k].obj) free_one = k;
        if (o) free_one = -1;   /* (open already) */
        if (free_one >= 0) {
            memset(&outs[free_one].b, 0, sizeof outs[free_one].b);
            outs[free_one].b.s = (AudioOutStream){.format = OUT_FMT_PCM16, .channels = channels, .rate = OUT_RATE,
                                                  .frame_bytes = 2 * channels, .threshold = -1, .gain = 1.0f, .gain_want = 1.0f};
            outs[free_one].obj = obj, outs[free_one].event = event;
        }
    });
    if (free_one < 0) { RET(FAILED); return; }
    hos_guest_fill(obj, 0, 0x168);
    G32(obj) = OUT_RATE, G32(obj + 4) = (uint32_t)channels, G32(obj + 8) = OUT_FMT_PCM16, G32(obj + 12) = STATE_STOPPED;
    hos_guest_copy(obj + 0x10, DEVICE, sizeof DEVICE);
    if (event) hos_system_event_init(event, 1);
    hos_log("audio out: output %d opened for buffers: %d channels, %d Hz", free_one, channels, OUT_RATE);
    RET(0);
}
/* (AudioOut *, os::SystemEvent *, AudioOutParameter const &), with a device's name, and each with no event. The device is the
   player's choice */
HLE(_ZN2nn5audio19OpenDefaultAudioOutEPNS0_8AudioOutEPNS_2os11SystemEventERKNS0_17AudioOutParameterE) { open_out(c, ARG(0), ARG(1), ARG(2)); }
HLE(_ZN2nn5audio19OpenDefaultAudioOutEPNS0_8AudioOutERKNS0_17AudioOutParameterE) { open_out(c, ARG(0), 0, ARG(1)); }
HLE(_ZN2nn5audio12OpenAudioOutEPNS0_8AudioOutEPNS_2os11SystemEventEPKcRKNS0_17AudioOutParameterE) { open_out(c, ARG(0), ARG(1), ARG(3)); }
HLE(_ZN2nn5audio12OpenAudioOutEPNS0_8AudioOutEPKcRKNS0_17AudioOutParameterE) { open_out(c, ARG(0), 0, ARG(2)); }
/* ListAudioOuts(AudioOutInfo *, int): the names, 256 bytes each */
HLE(_ZN2nn5audio13ListAudioOutsEPNS0_12AudioOutInfoEi) {
    if ((int)ARG(1) < 1) { RET(0); return; }
    hos_guest_fill(ARG(0), 0, 256), hos_guest_copy(ARG(0), DEVICE, sizeof DEVICE);
    RET(1);
}
HLE(_ZN2nn5audio13CloseAudioOutEPNS0_8AudioOutE) {
    WITH_OUT(ARG(0), if (o) { free(o->s.ring); memset(&outs[i], 0, sizeof outs[i]); G32(ARG(0) + 12) = STATE_STOPPED; });
}
HLE(_ZN2nn5audio13StartAudioOutEPNS0_8AudioOutE) {
    int ok = 0;
    WITH_OUT(ARG(0), if (o) o->s.started = ok = 1);
    if (ok) hos_audio_mixer_run();
    RET(ok ? 0 : FAILED);
}
/* (what had not played is given back, as on the console) */
HLE(_ZN2nn5audio12StopAudioOutEPNS0_8AudioOutE) {
    WITH_OUT(ARG(0), if (o && o->s.started) {
        hos_log("audio out: output %d stopped: %lld frames played, %lld of them silence with nothing appended", i, (long long)o->s.played, (long long)o->s.missed);
        o->s.started = 0;
        if (audio_out_buffers_flush(o)) tell = outs[i].event;
    });
}
HLE(_ZN2nn5audio16GetAudioOutStateEPKNS0_8AudioOutE) { WITH_OUT(ARG(0), RET(o && o->s.started ? STATE_STARTED : STATE_STOPPED)); }
HLE(_ZN2nn5audio15GetAudioOutNameEPKNS0_8AudioOutE) { RET(ARG(0) + 0x10); }
HLE(_ZN2nn5audio21GetAudioOutSampleRateEPKNS0_8AudioOutE) { RET(G32(ARG(0))); }
HLE(_ZN2nn5audio23GetAudioOutChannelCountEPKNS0_8AudioOutE) { RET(G32(ARG(0) + 4)); }
HLE(_ZN2nn5audio23GetAudioOutSampleFormatEPKNS0_8AudioOutE) { RET(G32(ARG(0) + 8)); }

/* ---- the buffers ---- */
/* (AudioOutBuffer *, void *data, size_t of its memory, size_t of the sound in it) */
HLE(_ZN2nn5audio21SetAudioOutBufferInfoEPNS0_14AudioOutBufferEPvmm) {
    const uint64_t b = ARG(0);
    G64(b + 8) = ARG(1), G64(b + 0x10) = ARG(2), G64(b + 0x18) = ARG(3);
}
HLE(_ZN2nn5audio28GetAudioOutBufferDataPointerEPKNS0_14AudioOutBufferE) { RET(G64(ARG(0) + 8)); }
HLE(_ZN2nn5audio27GetAudioOutBufferBufferSizeEPKNS0_14AudioOutBufferE) { RET(G64(ARG(0) + 0x10)); }
HLE(_ZN2nn5audio25GetAudioOutBufferDataSizeEPKNS0_14AudioOutBufferE) { RET(G64(ARG(0) + 0x18)); }
/* AppendAudioOutBuffer(AudioOut *, AudioOutBuffer *): false when 32 wait or were not taken back */
HLE(_ZN2nn5audio20AppendAudioOutBufferEPNS0_8AudioOutEPNS0_14AudioOutBufferE) {
    const uint64_t b = ARG(1), size = G64(b + 0x18);
    const uint8_t *from = size < 1u << 26 ? (const uint8_t *)hos_guest_range(G64(b + 8), size) : NULL;
    int ok = 0;
    if (!from && size) {   /* (refused, not taken as silence that has played) */
        static int said;
        if (!said++) hos_log("audio out: a buffer of %llu bytes at %#llx cannot be read and is refused", (unsigned long long)size, (unsigned long long)G64(b + 8));
        RET(0); return;
    }
    WITH_OUT(ARG(0), if (o) ok = audio_out_buffers_append(o, b, from, (int)(size / (uint64_t)o->s.frame_bytes)));
    RET(ok);
}
HLE(_ZN2nn5audio25GetReleasedAudioOutBufferEPNS0_8AudioOutE) {
    uint64_t b = 0;
    WITH_OUT(ARG(0), if (o) b = audio_out_buffers_take(o));
    RET(b);
}
HLE(_ZN2nn5audio22ContainsAudioOutBufferEPKNS0_8AudioOutEPKNS0_14AudioOutBufferE) {
    const uint64_t b = ARG(1);
    WITH_OUT(ARG(0), RET(o && audio_out_buffers_has(o, b)));
}
HLE(_ZN2nn5audio22GetAudioOutBufferCountEPKNS0_8AudioOutE) { WITH_OUT(ARG(0), RET(o ? o->appended - o->released : 0)); }   /* (those not given back yet) */
HLE(_ZN2nn5audio28GetAudioOutPlayedSampleCountEPKNS0_8AudioOutE) { WITH_OUT(ARG(0), RET(o ? o->s.taken : 0)); }
HLE(_ZN2nn5audio20FlushAudioOutBuffersEPNS0_8AudioOutE) {
    int ok = 0;
    WITH_OUT(ARG(0), if (o && o->s.started) { ok = 1; if (audio_out_buffers_flush(o)) tell = outs[i].event; });
    RET(ok);
}
HLE(_ZN2nn5audio17SetAudioOutVolumeEPNS0_8AudioOutEf) {
    float volume;
    memcpy(&volume, &c->vreg[0][0], 4);
    WITH_OUT(ARG(0), if (o && volume >= 0.0f && volume <= 1.0f) o->s.gain_want = volume);
}
HLE(_ZN2nn5audio17GetAudioOutVolumeEPKNS0_8AudioOutE) {
    float volume = 0.0f;
    WITH_OUT(ARG(0), if (o) volume = o->s.gain_want);
    memset(&c->vreg[0], 0, sizeof c->vreg[0]);
    memcpy(&c->vreg[0][0], &volume, 4);
}
