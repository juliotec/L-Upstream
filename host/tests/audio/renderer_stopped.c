/* The mixer's thread goes on for a game's output streams while its audio renderer is stopped (host/nn_audio.c's renderer_block and
   renderer_block_played): the block then starts silent, and the voices, the elapsed frames and the event stand, so the renderer
   goes on from the same place when it is started again. The mixer's own mix is a stand-in that counts through one voice. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define FRAME 240
static int bad;
#define CHECK(x) do { if (!(x)) bad++, printf("line %d: %s\n", __LINE__, #x); } while (0)
static float speaker_frame[FRAME];
static int ncmds, commits, locked, watched, place, signals;
static int64_t last_update_ns, clock_ns;
static void au_lock(void) { CHECK(!locked); locked = 1; }
static void au_unlock(void) { CHECK(locked); locked = 0; }
static int64_t hos_now_ns(void) { return clock_ns; }
static void hos_log(const char *format, ...) { (void)format; }
static void commit(void) { CHECK(locked); commits++, ncmds = 0; }
static void voices_watch(void) { CHECK(locked); watched++; }
static void hos_system_event_signal(uint64_t key) { CHECK(key == 77); signals++; }
static void render_frame(int16_t *pcm, int channels) {
    CHECK(locked);
    for (int i = 0; i < FRAME; i++, place++) {
        for (int c = 0; c < channels; c++) pcm[i * channels + c] = (int16_t)(place + 1);
        speaker_frame[i] = 0.5f;
    }
}
#include "cut/audio_renderer_block.inc"

static int16_t pcm[FRAME * 6];
static void block(int channels) {
    const int running = renderer_running;
    renderer_block(pcm, channels, running);
    renderer_block_played(running);
}
int main(void) {
    renderer_event = 77;
    renderer_running = 1;   /* started: two blocks */
    block(2), block(2);
    CHECK(place == 2 * FRAME && elapsed_frames == 2 && signals == 2 && watched == 2 && pcm[0] == FRAME + 1);

    renderer_running = 0;   /* stopped, a stream playing on */
    ncmds = 3, clock_ns = 1000000000;   /* (changes that wait stay the renderer's too) */
    for (int k = 0; k < 5; k++) {
        const int channels = k % 2 ? 6 : 2;
        memset(pcm, 0x55, sizeof pcm);
        block(channels);
        for (int i = 0; i < FRAME * channels; i++) CHECK(!pcm[i]);
        for (int i = 0; i < FRAME; i++) CHECK(speaker_frame[i] == 0.0f);
    }
    CHECK(place == 2 * FRAME && elapsed_frames == 2 && signals == 2 && watched == 2 && !commits && ncmds == 3);

    renderer_running = 1;   /* and again: on from the same place */
    block(2);
    CHECK(pcm[0] == 2 * FRAME + 1 && place == 3 * FRAME && elapsed_frames == 3 && signals == 3 && commits == 1);
    return bad != 0;
}
