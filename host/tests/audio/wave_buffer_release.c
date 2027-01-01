/* Wave buffers the mixer finishes reach the game at the update, never in the middle of a pass (host/nn_audio.c's wave-buffer
   calls and update queue, as they are), over authored buffers. */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { uint64_t x[32]; } Ctx;
static _Alignas(8) uint8_t guest[4096];
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL:%d %s\n", __LINE__, #x); exit(1); } } while (0)
static void *guest_ptr(uint64_t address) { CHECK(address < sizeof guest); return guest + address; }
#define GP(a) guest_ptr(a)
static void *hos_guest_range(uint64_t a, uint64_t n) { return a < sizeof guest && n <= sizeof guest - a ? guest + a : NULL; }
#define G64(a) (*(uint64_t *)GP(a))
#define G32(a) (*(uint32_t *)GP(a))
#define ARG(n) (c->x[n])
#define RET(v) (c->x[0] = (uint64_t)(v))
#define HLE(sym) void imp_##sym(Ctx *c)
#define AUT(...) ((void)0)
static void hos_log(const char *format, ...) { (void)format; }
/* The sound a wave buffer starts (host/audio_source.c stands behind this in the game): the route the test names, for
   the samples' address it expects; -1 for a buffer that starts no asset. */
#include "host/audio_window.h"
static int hos_pad_speaker_active(void) { return 1; }
static void hos_audio_source_load_async(void) {}
static int hos_audio_source_ready(void) { return 1; }
static int source_answer = -1, source_asked;
static uint64_t source_data;
static int hos_audio_source_of(uint64_t data, uint32_t *crc) { source_asked++, source_data = data, *crc = 0x1234; return source_answer; }
static int hos_audio_source_trace(void) { return 0; }

/* Single-threaded test boundaries: the mixer's frames run between the game's calls, as its thread can. */
static int lock_depth;
static void au_lock(void) { CHECK(lock_depth++ == 0); }
static void au_unlock(void) { CHECK(--lock_depth == 0); }
static const char *fixture_getenv(const char *name) { (void)name; return NULL; }
#define getenv fixture_getenv
#define env_on(name) (getenv(name) && !env_value_off(getenv(name)))   /* (the switches read through the stand-in above) */

#include "cut/audio_vb_head.inc"
static Voice voices[MAX_VOICES];
static Mix mixes[MAX_MIXES];
static Splitter splitters[MAX_SPLITTERS];
static int sink_mix = -1;
static uint64_t split_bq_epoch;
static void fx_mix_released(int mix) { (void)mix; }
#include "cut/audio_aux_ring.inc"
/* Count the mixer's visits to group members during a pass. The fixture
   itself indexes the ordinary array outside the cut. */
static int pool_visits;
static Voice *counted_voices(void) { pool_visits++; return voices; }
#define voices counted_voices()
#include "cut/audio_wb_body.inc"
#undef voices

/* Single-step calls model separate mixer passes unless a case groups them. */
static int next_source_frame(Voice *v) { return next_source_frame_in_block(v, 1); }

#define APPEND imp__ZN2nn5audio16AppendWaveBufferEPNS0_9VoiceTypeEPKNS0_10WaveBufferE
#define RELEASED imp__ZN2nn5audio21GetReleasedWaveBufferEPNS0_9VoiceTypeE
#define COUNT imp__ZN2nn5audio18GetWaveBufferCountEPKNS0_9VoiceTypeE
#define STATE imp__ZN2nn5audio17SetVoicePlayStateEPNS0_9VoiceTypeENS1_9PlayStateE

enum { VOICES = 6, OBJECT = 0x40, BUFFER = 0x200, SAMPLES = 0x400, LENGTH = 64 };
static uint64_t object(int i) { return OBJECT + (uint64_t)i * 16; }
static uint64_t call(void (*hle)(Ctx *), uint64_t a0, uint64_t a1) {
    Ctx c = {0};
    c.x[0] = a0; c.x[1] = a1;
    hle(&c);
    CHECK(lock_depth == 0);
    return c.x[0];
}
static int count(int i) { return (int)call(COUNT, object(i), 0); }
static uint64_t released(int i) { return call(RELEASED, object(i), 0); }
static void reset(void) {
    memset(guest, 0, sizeof guest);
    memset(voices, 0, sizeof voices);
    ncmds = 0;
    /* One authored WaveBuffer struct for every append, as the game does: PCM16, LENGTH samples. */
    G64(BUFFER) = SAMPLES; G64(BUFFER + 8) = LENGTH * 2;
    G32(BUFFER + 0x10) = 0; G32(BUFFER + 0x14) = LENGTH;
    for (int i = 0; i < VOICES; i++) {
        voices[i].used = 1, voices[i].channels = 1, voices[i].format = FMT_PCM16, voices[i].rate = RATE;
        put_handle(object(i), K_VOICE, i);
    }
}
/* the mixer plays voice i through its first queued buffer and into the next: that one is finished */
static void finish_one(int i) {
    for (int s = 0; s <= LENGTH; s++) CHECK(next_source_frame(&voices[i]));
}

static void finished_between_updates(void) {
    reset();
    for (int n = 0; n < 4; n++)
        for (int i = 0; i < VOICES; i++) CHECK(call(APPEND, object(i), BUFFER) == 1);
    for (int i = 0; i < VOICES; i++) CHECK(count(i) == 4);   /* (appended counts at once, before the update) */
    commit();
    for (int i = 0; i < VOICES; i++) CHECK(count(i) == 4 && !released(i));

    /* The game's pass reads voices 0 and 1; the mixer finishes a buffer of voice 2; the pass goes on. */
    CHECK(count(0) == 4 && count(1) == 4);
    finish_one(2);
    CHECK(count(2) == 4);    /* the old way: 3, the game appended voice 2 an extra buffer and drifted from there */
    CHECK(!released(2));
    for (int i = 3; i < VOICES; i++) CHECK(count(i) == 4);

    /* The update: the finished buffer is the game's now, the count one less. */
    commit();
    CHECK(count(2) == 3);
    CHECK(released(2) == BUFFER);
    CHECK(!released(2) && count(2) == 3);
    for (int i = 0; i < VOICES; i++) if (i != 2) CHECK(count(i) == 4 && !released(i));

    /* Every voice finishing one in the same frame: all reach the game together, at the next update. */
    for (int i = 0; i < VOICES; i++) if (i != 2) finish_one(i);
    for (int i = 0; i < VOICES; i++) if (i != 2) CHECK(count(i) == 4 && !released(i));
    commit();
    for (int i = 0; i < VOICES; i++) {
        if (i != 2) CHECK(released(i) == BUFFER);
        CHECK(count(i) == 3 && !released(i));
    }
}

static void stopped_releases_at_the_update(void) {
    reset();
    for (int n = 0; n < 3; n++) CHECK(call(APPEND, object(0), BUFFER) == 1);
    commit();
    call(STATE, object(0), 1);   /* Stopped: every queued buffer released, when the update applies it */
    CHECK(count(0) == 3 && !released(0));
    commit();
    CHECK(count(0) == 0);
    for (int n = 0; n < 3; n++) CHECK(released(0) == BUFFER);
    CHECK(!released(0));
}

/* Classes change when each queued buffer starts, including a streamed continuation. */
static void class_follows_the_sound(void) {
    reset();
    source_asked = 0, source_answer = 3;
    CHECK(call(APPEND, object(0), BUFFER) == 1);
    source_answer = AUDIO_SOURCE_NONE;
    CHECK(call(APPEND, object(0), BUFFER) == 1);
    commit();
    CHECK(source_asked == 2 && source_data == SAMPLES && voices[0].source == 0);
    CHECK(next_source_frame(&voices[0]) && voices[0].source == 3);
    for (int i = 1; i < LENGTH; i++) CHECK(next_source_frame(&voices[0]) && voices[0].source == 3);
    CHECK(next_source_frame(&voices[0]) && voices[0].source == AUDIO_SOURCE_NONE);
    source_answer = -1;
}

/* Start fresh voices with no header in guest memory. A source covers two
   successive queue entries. The progress jump crosses their boundary. */
static void queue_parts(int channels, int omit, int parts) {
    static uint8_t prepared[WINDOW_CHANNELS][1280];
    reset();
    pending_window = (AudioWindow){.count = (unsigned)channels, .rate = RATE, .frames = 896, .first = 321, .bytes = 512};
    window_ticket = ++window_serial;
    for (int i = 0; i < channels; i++) {
        Voice *v = &voices[i];
        v->format = FMT_ADPCM;
        v->pitch = 1;
        v->coefs[0] = (int16_t)(2048 + i);
        // Keep the prepared source independent of the submitted buffers.
        prepared[i][257] = 0x21;
        prepared[i][505] = 0x21;
        memcpy(guest + SAMPLES + i * 512, prepared[i], 512);
        pending_window.channels[i] = (WindowChannel){.start = prepared[i], .coefficients = (const uint8_t *)v->coefs};
        if (i == omit) continue;
        for (int j = 0; j < parts; j++) {
            const uint64_t address = BUFFER + (i * 2 + j) * 0x30;
            G64(address) = SAMPLES + i * 512 + j * 256;
            G64(address + 8) = 256;
            G32(address + 0x14) = 448;
            CHECK(call(APPEND, object(i), address) == 1);
        }
    }
    commit();
}

static void queue_group(int channels, int omit) {
    queue_parts(channels, omit, 2);
}

static void append_part(int i, int changed) {
    const uint64_t address = BUFFER + (i * 2 + 1) * 0x30;
    G64(address) = changed ? 3072 : SAMPLES + i * 512 + 256;
    guest[3073] = 0x30;
    G64(address + 8) = 256;
    G32(address + 0x14) = 448;
    CHECK(call(APPEND, object(i), address) == 1);
}

static void field_response_stream(int channels) {
    for (int failure = 0; failure < 6; failure++) {
        queue_group(channels, -1);
        WB *second = &voices[channels - 1].wbc[1];
        switch (failure) {
        case 0: second->buffer = 3072; guest[3073] = 0x30; break;
        case 1: second->start = 1; break;
        case 2: second->end++; break;
        case 3: second->size--; break;
        case 4: voices[0].wbc[0].eos = 1; break;
        case 5:
            // Offsets and bytes agree, but a mid-block seek decodes the first
            // sample of the shared block a second time with carried history.
            for (int i = 0; i < channels; i++) {
                voices[i].wbc[0].end = 449;
                voices[i].wbc[0].size = 264;
                voices[i].wbc[1].start = 1;
            }
            break;
        }
        window_bind();
        CHECK(!window_ticket);
        for (int i = 0; i < channels; i++) CHECK(!voices[i].window.source && !voices[i].played);
    }

    // Only the first buffer is present at bind time. Normal streamed
    // appends still work, and the original queue takes over at catch-up.
    queue_parts(channels, -1, 1);
    window_bind();
    for (int i = 0; i < channels; i++) {
        CHECK(next_source_frame(&voices[i]) && voices[i].window.source);
        append_part(i, 0);
    }
    commit();
    for (int i = 0; i < channels; i++) {
        Voice *v = &voices[i];
        for (int j = 1; j < 896 - 321; j++) {
            CHECK(next_source_frame_in_block(v, j == 1));
            CHECK(v->played == window_target(j, 321) + 1);
            if (j == 448 - 321) CHECK(v->cur[0] == 2.0f / 32768 && v->played == 382);
            if (j == 150) CHECK(v->window.source);
            if (j == 162) CHECK(!v->window.source);
        }
        CHECK(v->played == 896 && !next_source_frame(v));
    }

    // A changed buffer can arrive while the native cursor is still in
    // the first one. No member may emit the first unverified sample.
    for (int changed = -1; changed < channels; changed++) {
        queue_parts(channels, -1, 1);
        // A nonzero private history must never leak to a later native append.
        pending_window.channels[0].history[0] = 123;
        window_bind();
        Voice *v = &voices[0];
        CHECK(next_source_frame(v));
        if (changed >= 0) {
            for (int i = 0; i < channels; i++) append_part(i, i == changed);
            commit();
        }
        for (int n = 1; n < 448 - 321; n++) CHECK(next_source_frame(v));
        CHECK(v->window.source && v->played == 379 && v->yn1 == 0);
        CHECK(next_source_frame(v) && v->played == 380 && v->yn1 == 0);
        for (int i = 1; i < channels; i++) {
            Voice *peer = &voices[i];
            for (int n = 0; n < 448 - 321; n++) CHECK(next_source_frame(peer));
            CHECK(peer->window.source && peer->played == 379);
            CHECK(next_source_frame(peer) && !peer->window.source && peer->played == 380);
        }
        if (changed < 0) {
            // Starvation, then an unrelated append with no explicit history.
            while (next_source_frame(v)) CHECK(v->played <= 448);
            CHECK(!v->nwb && v->played == 448);
            append_part(0, 1);
            commit();
            CHECK(next_source_frame(v) && v->played == 449 && v->yn1 == 3);
        }
    }
}

/* Only the opening is queued at the first mixer update. The selected
   sample is in the next buffer, which arrives one channel at a time. */
static void field_response_prefetch(int channels) {
    enum { STEPS = 12 };
    for (int changed = 0; changed <= 2; changed++) {
        queue_parts(channels, -1, 1);
        pending_window.first = 449;
        pending_window.frames = 1344;
        pending_window.bytes = 768;
        for (int i = 0; i < channels; i++) pending_window.channels[i].history[0] = 2;
        window_bind();
        for (int j = 0; j < channels; j++) {
            for (int i = 0; i < channels; i++) {
                Voice *v = &voices[i];
                pool_visits = 0;
                for (int n = 0; n < STEPS; n++) {
                    CHECK(next_source_frame_in_block(v, n == 0));
                    CHECK(v->cur[0] == 0 && v->played == 3 * (j * STEPS + n) + 1);
                }
                CHECK(pool_visits <= channels);   /* one scan for the whole silent pass */
            }
            if (j == channels - 1 && changed == 2) {
                voices[j].released = 1;   /* visible before the release command commits */
                continue;
            }
            append_part(j, changed && j == channels - 1);
            if (j == channels - 1 && !changed) {
                CHECK(ncmds == 1);
                apply(&cmds[--ncmds]);   /* immediate append, no commit */
            } else commit();
        }
        for (int i = 0; i < channels; i++) {
            Voice *v = &voices[i];
            CHECK(next_source_frame(v));
            if (changed) {
                CHECK(!v->window.source && v->cur[0] == 0 && v->played == 3 * channels * STEPS - 1);
                continue;
            }
            // The very first continuation sample at the next opportunity.
            CHECK(v->cur[0] == 3.0f / 32768 && v->played == 3 * channels * STEPS + 1);
            for (int j = 1; j < 896 - 449; j++) {
                const int64_t before = v->played;
                CHECK(next_source_frame(v));
                CHECK(v->played > before && v->played <= before + 3);
            }
            CHECK(v->played == 896 && !v->window.source);
        }
    }

    // No refill. Exhaust just the verified prefix, release it on the next
    // update, then decode an unrelated append without a leftover window.
    queue_parts(channels, -1, 1);
    pending_window.first = 449;
    pending_window.frames = 1344;
    pending_window.bytes = 768;
    window_bind();
    for (int i = 0; i < channels; i++) {
        Voice *v = &voices[i];
        for (int n = 0; n < 150; n++) CHECK(next_source_frame_in_block(v, n == 0) && v->cur[0] == 0);
        CHECK(!next_source_frame_in_block(v, 0) && !v->window.source && v->played == 448);
        CHECK(count(i) == 1 && !released(i));
    }
    commit();
    for (int i = 0; i < channels; i++) {
        CHECK(count(i) == 0 && released(i));
        append_part(i, 1);
    }
    commit();
    for (int i = 0; i < channels; i++) {
        Voice *v = &voices[i];
        CHECK(next_source_frame(v) && v->played == 449 && v->cur[0] == 3.0f / 32768);
    }
}

/* The producer has three buffers per channel. The selected start lies
   beyond all three. It can only fill the fourth by reusing the first. */
static void field_response_long_opening(int channels) {
    for (int fault = 0; fault < 4; fault++) {
        queue_parts(channels, -1, 1);
        pending_window.first = 883;
        pending_window.frames = 2016;
        pending_window.bytes = 1152;
        for (int i = 0; i < channels; i++) pending_window.channels[i].history[0] = 2;
        if (!fault) {
            window_bind();
            for (int i = 0; i < channels; i++) {
                CHECK(next_source_frame(&voices[i]) && voices[i].cur[0] == 0);
                CHECK(count(i) == 1 && !released(i));
            }
        }
        for (int i = 0; i < channels; i++) {
            const uint64_t second = BUFFER + (i * 2 + 1) * 0x30;
            G64(second) = SAMPLES + i * 512 + 256;
            G64(second + 8) = 128;
            G32(second + 0x14) = 224;
            CHECK(call(APPEND, object(i), second));
            const uint64_t third = 0x330 + i * 0x30;
            G64(third) = SAMPLES + i * 512 + 384;
            G64(third + 8) = 120;
            G32(third + 0x14) = 210;
            CHECK(call(APPEND, object(i), third));
        }
        commit();
        if (fault) window_bind();
        for (int i = 0; i < channels; i++) {
            Voice *v = &voices[i];
            CHECK(next_source_frame(v) && v->cur[0] == 0 && v->played == (fault ? 1 : 4));
            CHECK(count(i) == 3 && !released(i));
        }
        commit();
        for (int i = 0; i < channels; i++) {
            const uint64_t first = BUFFER + i * 2 * 0x30;
            CHECK(count(i) == 2 && released(i) == first && !released(i));
            // Reuse both the guest data and descriptor immediately.
            uint8_t *bytes = guest + SAMPLES + i * 512;
            memset(bytes, 0, 256);
            bytes[1] = 0x21;
            if (fault == 3) {
                call(STATE, object(i), PLAY_STOPPED);
                continue;
            }
            if (i == channels - 1) {
                if (fault == 1) bytes[1] = 0x31;
                if (fault == 2) G64(first + 0x20) = 3584;
            }
            CHECK(call(APPEND, object(i), first));
        }
        commit();
        for (int i = 0; i < channels; i++) {
            Voice *v = &voices[i];
            if (fault == 3) {
                CHECK(count(i) == 0 && released(i) && released(i) && !released(i));
                CHECK(!v->window.source && !next_source_frame(v));
                append_part(i, 1);
                commit();
                CHECK(next_source_frame(v) && v->cur[0] == 3.0f / 32768);
                continue;
            }
            CHECK(next_source_frame(v));
            CHECK(v->yn1 == 0 && v->yn2 == 0);
            if (!fault) {
                CHECK(v->played == 7 && v->cur[0] == 3.0f / 32768);
                for (int n = 0; n < 441; n++) {
                    const int64_t before = v->played;
                    CHECK(next_source_frame(v) && v->played > before && v->played <= before + 3);
                }
                CHECK(!v->window.source);
            } else {
                CHECK(!v->window.source && v->played == 2 && v->cur[0] == 0);
                for (int n = 2; n < 448; n++) CHECK(next_source_frame(v) && v->cur[0] == 0);
                CHECK(next_source_frame(v) && v->cur[0] == 2.0f / 32768);
            }
            while (next_source_frame(v)) CHECK(v->played <= 1330);
            CHECK(v->played == 1330);
        }
        commit();
        if (fault != 3) for (int i = 0; i < channels; i++) {
            CHECK(count(i) == 0 && released(i) && released(i) && released(i) && !released(i));
        }
    }
}

/* Two descriptor slots per channel. A producer can reuse a released
   descriptor and its storage at the next update. Cover a long opening
   and continued streaming after the selected position starts playing. */
static void field_response_rolling(int channels) {
    enum { PARTS = 20, PREFIX = 8, TICK = 28, FIRST = PREFIX * WINDOW_FRAMES + 31 };
    static uint8_t prepared[WINDOW_CHANNELS][PARTS * WINDOW_PREFIX];
    queue_parts(channels, -1, 0);
    pending_window.first = FIRST;
    pending_window.frames = PARTS * WINDOW_FRAMES;
    pending_window.bytes = sizeof prepared[0];
    for (int i = 0; i < channels; i++) {
        Voice *v = &voices[i];
        v->coefs[0] = 0;
        v->coefs[2] = (int16_t)(1 + i);    /* distinct tables, constant authored blocks */
        for (int p = 0; p < PARTS; p++)
            for (int b = 0; b < WINDOW_PREFIX; b += 8)
                memset(prepared[i] + p * WINDOW_PREFIX + b + 1, (p % 7 + 1) * 0x11, 7);
        pending_window.channels[i].start = prepared[i];
        for (int p = 0; p < 2; p++) {
            const uint64_t address = BUFFER + (i * 2 + p) * 0x30;
            const uint64_t bytes = SAMPLES + (i * 2 + p) * WINDOW_PREFIX;
            G64(address) = bytes;
            G64(address + 8) = WINDOW_PREFIX;
            G32(address + 0x14) = WINDOW_FRAMES;
            memcpy(GP(bytes), prepared[i] + p * WINDOW_PREFIX, WINDOW_PREFIX);
            CHECK(call(APPEND, object(i), address));
        }
    }
    commit();
    window_bind();
    const int silent = (PREFIX - 1) * TICK;
    const int total = PARTS * WINDOW_FRAMES - FIRST + silent;
    int returns[WINDOW_CHANNELS] = {0};
    for (int base = 0; base < total; base += TICK) {
        for (int i = 0; i < channels; i++) {
            Voice *v = &voices[i];
            for (int n = base; n < base + TICK && n < total; n++) {
                const int64_t before = v->played;
                CHECK(next_source_frame(v));
                CHECK(v->played > before && v->played <= before + 3);
                CHECK(v->yn1 == (v->played - 1) / WINDOW_FRAMES % 7 + 1);
                const int pos = n - silent + FIRST;
                const int want = n < silent ? 0 : pos / WINDOW_FRAMES % 7 + 1;
                CHECK(v->cur[0] == want / 32768.0f);
                if (n >= silent) CHECK(v->played <= pos + 1);
            }
            CHECK(!released(i));
        }
        commit();
        for (int i = 0; i < channels; i++) {
            uint64_t address;
            while ((address = released(i))) {
                const int p = returns[i]++;
                CHECK(address == BUFFER + (uint64_t)(i * 2 + p % 2) * 0x30);
                if (p + 2 >= PARTS) continue;
                memcpy(GP(G64(address)), prepared[i] + (p + 2) * WINDOW_PREFIX, WINDOW_PREFIX);
                CHECK(call(APPEND, object(i), address));
            }
            if (base < silent) CHECK(returns[i] == base / TICK + 1);
            CHECK(returns[i] == returns[0]);
        }
        commit();
    }
    for (int i = 0; i < channels; i++) {
        CHECK(voices[i].played == PARTS * WINDOW_FRAMES);
        CHECK(!voices[i].window.source && !next_source_frame(&voices[i]));
    }
    commit();
    for (int i = 0; i < channels; i++) {
        CHECK(!count(i) && released(i) && !released(i));
        CHECK(returns[i] == PARTS - 1);
    }
}

/* Reach a real buffer whose playable bytes begin one block in. Return
   that descriptor early, reuse its memory and reject a later mismatch.
   Native fallback must still visit the entire aligned span exactly once. */
static void field_response_offset(int channels) {
    static uint8_t prepared[WINDOW_CHANNELS][2048];
    queue_parts(channels, -1, 0);
    pending_window.first = 1600;
    pending_window.frames = 3584;
    pending_window.bytes = sizeof prepared[0];
    for (int i = 0; i < channels; i++) {
        pending_window.channels[i].start = prepared[i];
        voices[i].coefs[0] = 0;
        voices[i].coefs[2] = (int16_t)(1 + i);
        for (int b = 0; b < 1024; b += 8)
            memset(prepared[i] + b + 1, (b / 256 + 1) * 0x11, 7);
    }
    for (int p = 0; p < 4; p++) {
        for (int i = 0; i < channels; i++) {
            const uint64_t address = BUFFER + (i * 2 + p % 2) * 0x30;
            const uint64_t bytes = SAMPLES + (i * 2 + p % 2) * 272;
            const int pad = p == 1;
            G64(address) = bytes;
            G64(address + 8) = 256 + pad * 8;
            G32(address + 0x10) = pad * 14;
            G32(address + 0x14) = pad * 14 + 448;
            memcpy(GP(bytes + pad * 8), prepared[i] + p * 256, 256);
            if (p == 3 && i == channels - 1) guest[bytes + 1] = 0x54;
            CHECK(call(APPEND, object(i), address));
        }
        commit();
        if (!p) window_bind();
        for (int i = 0; i < channels; i++) {
            Voice *v = &voices[i];
            if (p < 3) {
                for (int k = 0; k < (p ? 1 : 150); k++) CHECK(next_source_frame(v));
                CHECK(v->window.source && v->cur[0] == 0);
            } else {
                while (next_source_frame(v)) {
                    const int64_t n = v->played - 1;
                    const int want = n == 1344 && i == channels - 1 ? 5 : (int)(n / 448) + 1;
                    CHECK(!v->window.source && v->cur[0] == want / 32768.0f);
                }
                CHECK(v->played == 1792);
            }
        }
        commit();
        if (p == 1 || p == 2) for (int i = 0; i < channels; i++) CHECK(released(i) && !released(i));
    }
}

/* Every DSP block has a header and fourteen high-nibble-first samples.
   The bytes backing the last one include storage the decoder never reads. */
static void field_response_tail(int channels) {
    for (int used = 1; used <= 14; used++) {
        for (int late = 0; late <= 1; late++) {
            for (int fault = 0; fault <= 5; fault++) {
                queue_parts(channels, -1, late ? 1 : 2);
                pending_window.frames = 882 + used;
                if (late) {
                    window_bind();
                    for (int i = 0; i < channels; i++) {
                        CHECK(next_source_frame(&voices[i]));
                        append_part(i, 0);
                    }
                    commit();
                }
                for (int i = 0; i < channels; i++) {
                    WB *b = &voices[i].wbc[1];
                    b->end = 434 + used;
                    b->eos = 1;
                    if (i != channels - 1) continue;
                    uint8_t *tail = guest + b->buffer + 248;
                    for (int k = used; k < 14; k++)
                        tail[1 + k / 2] ^= k % 2 ? 0x0f : 0xf0;
                    switch (fault) {
                    case 1: tail[0] ^= 1; break;                  /* decoder header */
                    case 2: tail[1 + (used - 1) / 2] ^= used % 2 ? 0x10 : 1; break;
                    case 3: b->size--; break;                     /* truncated allocation */
                    case 4: b->end--; break;                      /* early end flag */
                    case 5: b->end++; break;                      /* past the source */
                    }
                }
                if (!late) window_bind();
                for (int i = 0; i < channels; i++) {
                    Voice *v = &voices[i];
                    if (late) {
                        for (int n = 1; n <= 448 - 321; n++) CHECK(next_source_frame(v));
                        CHECK(v->played == (fault ? 380 : 382));
                        CHECK(v->cur[0] == (fault ? 0 : 2.0f / 32768));
                    }
                    CHECK((v->window.source != NULL) == !fault);
                    if (fault) continue;
                    for (int n = late ? 128 : 0; n < 882 + used - 321; n++) CHECK(next_source_frame(v));
                    CHECK(v->played == 882 + used && !next_source_frame(v));
                    if (!i) CHECK(v->cur[0] == (used == 1 ? 5.0f : 6.0f) / 32768);
                }
            }
        }
    }
}

static void field_response_context(int channels) {
    const int last = channels - 1;
    const uint64_t context = 3584;
    // The first context overrides a voice's existing history. Compare both
    // values, including the implicit pair when no context was supplied.
    for (int mismatch = 0; mismatch < 4; mismatch++) {
        queue_group(channels, -1);
        Voice *v = &voices[last];
        WindowChannel *ch = &pending_window.channels[last];
        ch->initial[0] = 7;
        ch->initial[1] = 5;
        ch->history[0] = ch->history[1] = 7;
        G32(context) = (7u + (mismatch == 1)) << 16;
        G32(context + 4) = 5u + (mismatch == 2);
        if (mismatch != 3) v->wbc[0].context = context;
        window_bind();
        for (int i = 0; i < channels; i++) {
            CHECK((voices[i].window.source != NULL) == !mismatch);
            CHECK(next_source_frame(&voices[i]) && next_source_frame(&voices[i]));
            CHECK(voices[i].played == (mismatch ? 2 : 4));
        }
        const int expected = mismatch == 3 ? 0 : (mismatch == 1 ? 8 : 7);
        CHECK(v->cur[0] == expected / 32768.0f);
    }

    // One channel resets prediction with exactly the same compressed bytes.
    // Prequeued, decline the entire group. Appended later, stop every member
    // before cached output reaches the second buffer, including earlier peers.
    for (int late = 0; late <= 1; late++) {
        queue_parts(channels, -1, late ? 1 : 2);
        G32(context) = 7u << 16;
        if (!late) voices[last].wbc[1].context = context;
        window_bind();
        if (late) {
            G64(BUFFER + (last * 2 + 1) * 0x30 + 0x20) = context;
            for (int i = 0; i < channels; i++) {
                CHECK(next_source_frame(&voices[i]));
                append_part(i, 0);
            }
            commit();
        }
        for (int i = 0; i < channels; i++) {
            Voice *v = &voices[i];
            CHECK((v->window.source != NULL) == late);
            if (late) {
                for (int n = 1; n < 448 - 321; n++) CHECK(next_source_frame(v));
                CHECK(v->played == 379);
                CHECK(next_source_frame(v) && !v->window.source && v->played == 380 && v->cur[0] == 0);
            }
            while (v->played < 448) CHECK(next_source_frame(v));
            CHECK(next_source_frame(v) && v->played == 449);
            CHECK(v->cur[0] == (i == last ? 9 : 2) / 32768.0f);
        }
    }

    // A reset beyond catch-up belongs entirely to the native decoder.
    queue_group(channels, -1);
    pending_window.first = 280;
    G32(context) = 7u << 16;
    voices[last].wbc[1].context = context;
    window_bind();
    for (int i = 0; i < channels; i++) {
        Voice *v = &voices[i];
        CHECK(v->window.source);
        for (int n = 0; n <= 448 - 280; n++) CHECK(next_source_frame(v));
        CHECK(!v->window.source && v->played == 449 && v->cur[0] == (i == last ? 9 : 2) / 32768.0f);
    }
}

static void field_response_group(int channels) {
    queue_group(channels, 1);
    window_bind();
    CHECK(!window_ticket && !voices[0].window.source);   /* no partial start */
    queue_group(channels, -1);
    hos_audio_window_close();
    window_ticket = ++window_serial;
    window_bind();
    CHECK(window_ticket && !voices[0].window.source);    /* a new request cannot inherit an old append */
    hos_audio_window_close();
    queue_group(channels, -1);
    voices[1].played = 1;
    window_bind();
    CHECK(!window_ticket && !voices[0].window.source);   /* one late channel cancels the group */
    queue_group(channels, -1);
    window_bind();
    CHECK(!window_ticket);
    hos_audio_window_close();                            /* bound voices finish on their own */
    for (int i = 0; i < channels; i++) {
        Voice *v = &voices[i];
        CHECK(v->window.source == pending_window.channels[i].start);
        for (int j = 0; j < 896 - 321; j++) {
            CHECK(next_source_frame(v));
            CHECK(v->played == window_target(j, 321) + 1);
        }
        CHECK(v->played == 896 && !v->window.source && !next_source_frame(v));
    }
    commit();
    for (int i = 0; i < channels; i++) CHECK(count(i) == 0 && released(i) && released(i) && !released(i));
    queue_group(channels, -1);
    window_bind();
    for (int i = 0; i < channels; i++) {
        CHECK(next_source_frame(&voices[i]));
        call(STATE, object(i), PLAY_STOPPED);
    }
    commit();
    for (int i = 0; i < channels; i++) CHECK(!voices[i].window.source && !count(i));
}

int main(void) {
    field_response_group(2);
    field_response_group(3);
    field_response_stream(2);
    field_response_stream(3);
    field_response_context(2);
    field_response_context(3);
    field_response_prefetch(2);
    field_response_prefetch(3);
    field_response_long_opening(2);
    field_response_long_opening(3);
    field_response_rolling(2);
    field_response_rolling(3);
    field_response_offset(2);
    field_response_offset(3);
    field_response_tail(2);
    field_response_tail(3);
    class_follows_the_sound();
    finished_between_updates();
    stopped_releases_at_the_update();
    free(cmds);
    return 0;
}
