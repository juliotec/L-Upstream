/* nn::audio's output streams: sound a game mixes itself (Wwise and other engines' own mixers do) and writes as interleaved
   frames, beside or instead of the audio renderer (nn_audio.c). Its mixer thread takes each started stream's frames in every 5 ms block, after
   the renderer's own, so the volume, the speakers' layout and the output device are the same for both.
   A stream is a ring of the capacity the game asked for (audio_out_stream.h). The event of one opened with an event is signalled
   after a block that left at most its threshold's frames: the game's sound thread waits on it to write more. */
#include "hos.h"
#include "audio_out_stream.h"
#include <stdlib.h>
#include <string.h>
#include <windows.h>

void hos_system_event_init(uint64_t key, int autoclear);
void hos_system_event_signal(uint64_t key);
void hos_audio_mixer_run(void);   /* nn_audio.c: the mixer, for a game that opens no audio renderer */

#define OUT_MAGIC 0x5354524Fu   /* the high word of our handle in the game's OutputStreamType */
#define FAILED 0x1F3
enum { MAX_STREAMS = 16, STATE_STOPPED = 1, STATE_STARTED = 2 };
static struct { AudioOutStream s; int used; uint64_t event; } streams[MAX_STREAMS];
static SRWLOCK lock = SRWLOCK_INIT;

static int index_of(uint64_t obj) {   /* (the lock held) */
    if (!obj) return -1;
    const uint64_t h = G64(obj);
    const int i = (int)(uint32_t)h - 1;
    return h >> 32 == OUT_MAGIC && i >= 0 && i < MAX_STREAMS && streams[i].used ? i : -1;
}
#define WITH_STREAM(obj, ...) do { \
        AcquireSRWLockExclusive(&lock); \
        const int i = index_of(obj); \
        AudioOutStream *s = i < 0 ? NULL : &streams[i].s; \
        __VA_ARGS__; \
        ReleaseSRWLockExclusive(&lock); \
    } while (0)

/* nn_audio_out_buffers.c: the older kind of output, taken by the mixer with these */
int hos_audio_out_buffers_started(void);
void hos_audio_out_buffers_mix(int16_t *pcm, int frames, int channels);

int hos_audio_streams_started(void) {
    int n = hos_audio_out_buffers_started();
    AcquireSRWLockShared(&lock);
    for (int i = 0; i < MAX_STREAMS; i++) n += streams[i].used && streams[i].s.started;
    ReleaseSRWLockShared(&lock);
    return n;
}
/* (the mixer's thread) Every started stream's next frames added to the block */
void hos_audio_streams_mix(int16_t *pcm, int frames, int channels) {
    uint64_t tell[MAX_STREAMS];
    int n = 0;
    AcquireSRWLockExclusive(&lock);
    for (int i = 0; i < MAX_STREAMS; i++)
        if (streams[i].used && audio_out_mix(&streams[i].s, pcm, frames, channels) && streams[i].event) tell[n++] = streams[i].event;
    ReleaseSRWLockExclusive(&lock);
    while (n) hos_system_event_signal(tell[--n]);
    hos_audio_out_buffers_mix(pcm, frames, channels);
}

static void open_stream(Ctx *c, uint64_t obj, uint64_t event, uint64_t format, int capacity, int threshold) {
    if (!obj || !format || capacity <= 0) { RET(FAILED); return; }
    AudioOutStream s = {.format = (int)G32(format), .channels = (int)G32(format + 4), .rate = (int)G32(format + 8), .gain = 1.0f, .gain_want = 1.0f};
    if (s.format < OUT_FMT_PCM8 || s.format > OUT_FMT_FLOAT || s.channels < 1 || s.channels > OUT_MAX_IN || s.rate < 8000 || s.rate > 192000) {
        hos_log("audio out: a stream of format %d, %d channels, %d Hz is not played", s.format, s.channels, s.rate);
        RET(FAILED); return;
    }
    s.capacity = capacity < s.rate * 10 ? capacity : s.rate * 10;
    s.threshold = threshold > 0 ? threshold : 0;
    s.frame_bytes = audio_out_sample_bytes(s.format) * s.channels;
    s.ring = (uint8_t *)malloc((size_t)s.capacity * (size_t)s.frame_bytes);
    int i = 0;
    AcquireSRWLockExclusive(&lock);
    while (i < MAX_STREAMS && streams[i].used) i++;
    if (i < MAX_STREAMS && s.ring) {
        streams[i].s = s, streams[i].event = event, streams[i].used = 1;
        G64(obj) = (uint64_t)OUT_MAGIC << 32 | (uint64_t)(i + 1);
    }
    ReleaseSRWLockExclusive(&lock);
    if (i == MAX_STREAMS || !s.ring) { free(s.ring); RET(FAILED); return; }
    if (event) hos_system_event_init(event, 1);
    hos_log("audio out: stream %d opened: format %d, %d channels, %d Hz, %d frames, told at %d", i, s.format, s.channels, s.rate, s.capacity, s.threshold);
    RET(0);
}
/* OpenOutputStream(OutputStreamType *, os::SystemEvent *, void *work, size_t, const AudioDeviceName &, const StreamFormat &, int capacity,
   int threshold, flags), and the one with no event. StreamFormat: {SampleFormat, channels, rate}. The device is the player's choice */
HLE(_ZN2nn5audio16OpenOutputStreamEPNS0_16OutputStreamTypeEPNS_2os11SystemEventEPvmRKNS0_15AudioDeviceNameERKNS0_12StreamFormatEiiNS_4util10BitFlagSetILi32ENS0_16OutputStreamFlagEEE) {
    open_stream(c, ARG(0), ARG(1), ARG(5), (int)ARG(6), (int)ARG(7));
}
HLE(_ZN2nn5audio16OpenOutputStreamEPNS0_16OutputStreamTypeEPvmRKNS0_15AudioDeviceNameERKNS0_12StreamFormatEiNS_4util10BitFlagSetILi32ENS0_16OutputStreamFlagEEE) {
    open_stream(c, ARG(0), 0, ARG(4), (int)ARG(5), 0);
}
HLE(_ZN2nn5audio17CloseOutputStreamEPNS0_16OutputStreamTypeE) {
    WITH_STREAM(ARG(0), if (s) { free(s->ring); memset(&streams[i], 0, sizeof streams[i]); G64(ARG(0)) = 0; });
}
static int start_stream(uint64_t obj) {
    int ok = 0;
    WITH_STREAM(obj, if (s) s->started = ok = 1);
    if (ok) hos_audio_mixer_run();
    return ok;
}
HLE(_ZN2nn5audio17StartOutputStreamEPNS0_16OutputStreamTypeE) { RET(start_stream(ARG(0)) ? 0 : FAILED); }
HLE(_ZN2nn5audio18StartOutputStreamsEPKPNS0_16OutputStreamTypeEi) {
    int ok = 1;
    for (int k = 0; k < (int)ARG(1); k++) ok &= start_stream(G64(ARG(0) + 8u * (uint32_t)k));
    RET(ok ? 0 : FAILED);
}
HLE(_ZN2nn5audio16StopOutputStreamEPNS0_16OutputStreamTypeE) {
    WITH_STREAM(ARG(0), if (s) {
        if (s->started) hos_log("audio out: stream %d stopped: %lld frames played, %lld of them silence with nothing written", i, (long long)s->played, (long long)s->missed);
        s->started = 0;
    });
    RET(0);
}
HLE(_ZN2nn5audio17PurgeOutputStreamEPNS0_16OutputStreamTypeE) { WITH_STREAM(ARG(0), if (s) s->filled = 0, s->at = 0.0); RET(0); }
HLE(_ZN2nn5audio20GetOutputStreamStateEPKNS0_16OutputStreamTypeE) { WITH_STREAM(ARG(0), RET(s && s->started ? STATE_STARTED : STATE_STOPPED)); }
HLE(_ZN2nn5audio29GetOutputStreamFreeFrameCountEPKNS0_16OutputStreamTypeE) { WITH_STREAM(ARG(0), RET(s ? s->capacity - s->filled : 0)); }
HLE(_ZN2nn5audio31GetOutputStreamFilledFrameCountEPKNS0_16OutputStreamTypeE) { WITH_STREAM(ARG(0), RET(s ? s->filled : 0)); }
/* WriteOutputStream(OutputStreamType *, const void *, int frames): the frames written */
HLE(_ZN2nn5audio17WriteOutputStreamEPNS0_16OutputStreamTypeEPKvi) {
    const int frames = (int)ARG(2);
    int n = 0;
    WITH_STREAM(ARG(0), if (s && frames > 0) {
        const uint8_t *from = (const uint8_t *)hos_guest_range(ARG(1), (uint64_t)frames * (uint64_t)s->frame_bytes);
        if (from) n = audio_out_write(s, from, frames);
    });
    RET(n);
}
HLE(_ZN2nn5audio19SetOutputStreamGainEPNS0_16OutputStreamTypeEfNS_8TimeSpanE) {   /* (over the next block, whatever the time asked for) */
    float gain;
    memcpy(&gain, &c->vreg[0][0], 4);
    WITH_STREAM(ARG(0), if (s && gain >= 0.0f && gain <= 16.0f) s->gain_want = gain);
}
/* GetOutputStreamStatistics(OutputStreamType *, bool reset): returned through x8; a game takes its third 64-bit word over 0 as frames lost.
   None is said to be: a gap here is the PC's, and what a game does about one is stop the stream and open it again */
HLE(_ZN2nn5audio25GetOutputStreamStatisticsEPNS0_16OutputStreamTypeEb) { if (c->x[8]) hos_guest_fill(c->x[8], 0, 24); }
HLE(_ZN2nn5audio29GetDefaultVirtualOutputDeviceEPNS0_15AudioDeviceNameE) {
    if (ARG(0)) hos_guest_fill(ARG(0), 0, 256), hos_guest_copy(ARG(0), "MainAudioOut", 13);
    RET(0);
}
