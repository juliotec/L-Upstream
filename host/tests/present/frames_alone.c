/* A game whose presenting thread waits for a question of ours (the software keyboard) and presents nothing meanwhile: the
   frames are made in its place from its sleeps and its waits (host/nvn_native.c hos_frame_alone, host/hos_thread.c), so the
   mods run and the question can be answered. The mods' step here answers it after a few frames. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL:%d %s\n", __LINE__, #x); exit(1); } } while (0)
typedef unsigned long DWORD;
typedef int BOOL;
typedef int SRWLOCK, *PSRWLOCK, CONDITION_VARIABLE, *PCONDITION_VARIABLE;
typedef struct { int active, ntex, presents; } nvn_win;
#define HOS_CHAIN(kind, key) ((void)(key))
static DWORD thread = 1;
static DWORD GetCurrentThreadId(void) { return thread; }
static int64_t now_ns = 1000000000;
static int64_t hos_now_ns(void) { return now_ns; }
static int held = 1, locked;
static int hos_vcore_away(void) { const int was = held; held = 0; return was; }
static void hos_vcore_back(void) { held = 1; }
static int hos_vcore_yield(void) { return 0; }
static int os_yield(void) { return 0; }
static BOOL SwitchToThread(void) { return 0; }
static void sleep_ns(int64_t ns, int guest) { (void)guest; now_ns += ns; }
static void ReleaseSRWLockExclusive(PSRWLOCK l) { (void)l; locked = 0; }
static void AcquireSRWLockExclusive(PSRWLOCK l) { (void)l; locked = 1; }
static unsigned asked_ms;
static BOOL SleepConditionVariableSRW(PCONDITION_VARIABLE cv, PSRWLOCK l, DWORD ms, unsigned long flags) {
    (void)cv, (void)l, (void)flags;
    asked_ms = (unsigned)ms;
    now_ns += (int64_t)ms * 1000000;
    return 0;   /* (nobody wakes it) */
}
static int presents, agains, steps, answer_at, locked_steps;
static void hos_vi_native_acquire(int active);
static void present_texture(nvn_win *o, int i, int again);
static void sleep_away(int64_t ns, int guest);
#include "cut/frames_alone.inc"
#include "cut/frames_alone_waits.inc"
static nvn_win window = {2, 3, 0};
static void hos_vi_native_acquire(int active) {   /* (the mods' step; the pacing) */
    CHECK(active == 2);
    steps++, locked_steps += locked;
    sleep_away(1000000, 1);   /* (a mod that calls the game, which sleeps) */
    now_ns += 16000000;
}
static void present_texture(nvn_win *o, int i, int again) {
    CHECK(o == &window && i == 1);
    presents++, o->presents++, agains += again;
    last_frame.window = o, last_frame.texture = i, last_frame.thread = thread;
}
static int pad_reads;
void hos_hid_read_alone(void) { CHECK(pad_reads == steps); pad_reads++; }   /* (before the mods' step, which reads the pads) */
static int answered(void) { return steps >= answer_at; }

int main(void) {
    present_texture(&window, 1, 0);
    /* nothing open: the game's long sleeps are sleeps */
    for (int i = 0; i < 100; i++) sleep_away(10000000, 1);
    CHECK(presents == 1);
    /* a question open and the game goes on with its frames, sleeping more than once in each: none beside them */
    hos_frames_alone = 1;
    for (int i = 0; i < 30; i++) { sleep_away(8000000, 1), sleep_away(8000000, 1); present_texture(&window, 1, 0); }
    CHECK(presents == 31 && steps == 0);
    /* another thread's sleeps make none, nor do the host's own */
    thread = 2;
    for (int i = 0; i < 100; i++) sleep_away(10000000, 1);
    thread = 1;
    for (int i = 0; i < 100; i++) sleep_away(10000000, 0);
    CHECK(steps == 0);
    /* the game waits asleep: answered within its frames, one a turn */
    answer_at = 5;
    int turns = 0;
    while (!answered()) {
        CHECK(++turns < 100);
        sleep_away(10000000, 1);
    }
    CHECK(presents == 36 && agains == 5 && turns < 30 && held);
    /* it waits on a condition with no end, the lock its own again after each turn and not held in the mods' step */
    present_texture(&window, 1, 0);
    answer_at = 10, turns = 0, locked = 1;
    int cv = 0, lk = 0;
    while (!answered()) {
        CHECK(++turns < 100);
        CHECK(hos_cv_sleep(&cv, &lk, 0xffffffffu));
        CHECK(locked && held && asked_ms == 10);
    }
    CHECK(locked_steps == 0 && pad_reads == steps);
    /* answered: as before */
    hos_frames_alone = 0;
    CHECK(!hos_cv_sleep(&cv, &lk, 50) && asked_ms == 50);
    /* its window gone: nothing to show */
    hos_frames_alone = 1, last_frame.window = NULL;
    now_ns += 1000000000;
    CHECK(!hos_frame_alone());
    printf("OK\n");
    return 0;
}
