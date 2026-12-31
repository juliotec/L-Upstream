// A thread that escaped a long wait for a virtual core takes one again after its next block (issue 1929); a starved waiter
// goes first after HOS_VCORE_STARVE_US and asks the holder to give up (issue 262); a long wait's line says how much of the
// hold its holder ran (issue 4114). Over hos_thread.c's vcore block.
#define _CRT_SECURE_NO_WARNINGS   /* (the vcore block reads its switches with getenv: the MSVC CRT warns of it) */
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef void *HANDLE;
typedef int BOOL;
typedef unsigned long DWORD;
typedef struct { DWORD dwLowDateTime, dwHighDateTime; } FILETIME;
typedef struct { void *p; } SRWLOCK, *PSRWLOCK;
typedef struct { void *p; } CONDITION_VARIABLE, *PCONDITION_VARIABLE;
#define SRWLOCK_INIT {0}
#define HOS_TLS_SLOTS 64
typedef struct { uint64_t x[32]; volatile int poll; } Ctx;
static int64_t now_ns = 1000000000;
static int64_t hos_now_ns(void) { return now_ns; }
static volatile int hos_fps_timing;   /* (host/hos_thread.c: the FPS counter's Breakdown off, so no frame-trace times) */
enum { HOS_CHAIN_WAIT = 1, HOS_CHAIN_WOKE, HOS_CHAIN_SIGNAL, HOS_CHAIN_SLEEP, HOS_CHAIN_AWAKE, HOS_CHAIN_PRESENT };
#define HOS_CHAIN(kind, key) ((void)(kind), (void)(key))   /* (HOS_CHAIN off: host/hos.h) */
static int escapes_logged;
static char long_wait[1024];   /* (the last line of a wait of HOS_VCORE_LOG_MS) */
static void hos_log(const char *fmt, ...) {
    if (strstr(fmt, "ran without a core")) escapes_logged++;
    if (!strstr(fmt, "for a core: %s")) return;
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(long_wait, sizeof long_wait, fmt, ap);
    va_end(ap);
}
/* (a thread's handle here: its CPU time in ms, and how often it was read; most threads of this test have none) */
typedef struct { uint64_t user_ms, system_ms; int reads; } Cpu;
static FILETIME filetime(uint64_t ms) {
    const uint64_t v = ms * 10000;
    FILETIME f;
    f.dwLowDateTime = (DWORD)(v & 0xffffffffu), f.dwHighDateTime = (DWORD)(v >> 32);
    return f;
}
static BOOL GetThreadTimes(HANDLE h, FILETIME *c, FILETIME *e, FILETIME *k, FILETIME *u) {
    Cpu *cpu = (Cpu *)h;
    cpu->reads++;
    *c = *e = filetime(0), *k = filetime(cpu->system_ms), *u = filetime(cpu->user_ms);
    return 1;
}
/* (host/profiling.c: the profiling mode off, so a long wait is no event) */
static const char *hos_profiling_dir(void) { return 0; }
static void hos_profiling_event(const char *fmt, ...) { (void)fmt; }
static volatile int hos_frames_alone;   /* (host/tests/present/frames_alone.c has these) */
static int hos_frame_alone(void) { return 0; }
static int hos_cores(void) { return 2; }
static int sleeps, ticks;
static void (*on_sleep)(void);   /* (what the other threads do during one simulated ms: only the test sets it) */
static PCONDITION_VARIABLE sleeping_cv;
static int cv_woken;
/* (no other thread runs here, except what on_sleep does: advance 1 ms per loop step up to ms and stop early on WakeConditionVariable) */
static BOOL SleepConditionVariableSRW(PCONDITION_VARIABLE cv, PSRWLOCK lk, DWORD ms, unsigned long f) {
    (void)lk, (void)f;
    sleeps++;
    sleeping_cv = cv;
    cv_woken = 0;
    const DWORD n = ms ? ms : 1;
    for (DWORD i = 0; i < n; i++) {
        now_ns += 1000000;
        ticks++;
        if (on_sleep) on_sleep();
        if (cv_woken) break;
    }
    sleeping_cv = NULL;
    return cv_woken;
}
static void WakeConditionVariable(PCONDITION_VARIABLE cv) {
    if (cv && cv == sleeping_cv) cv_woken = 1;
}
static unsigned locks;
static void AcquireSRWLockExclusive(PSRWLOCK l) { (void)l; ++locks; }
static void ReleaseSRWLockExclusive(PSRWLOCK l) { (void)l; }
#include "cut/vc_struct.inc"
;
typedef struct HosThread HosThread;
static HosThread *cur;
#include "cut/vc_core.inc"
static volatile int core_tls_slot = -1;
static SRWLOCK tls_slot_lock = SRWLOCK_INIT;
static int core_tls_alias_now(void) { return 1; }
static int hos_thread_wrapper_mask(HosThread *t, uint32_t *out) { (void)t; (void)out; return 0; }
static void pin_by_core(HosThread *t) { (void)t; }
#include "cut/vc_block.inc"
static int bad;
static void check(int ok, const char *what) { if (!ok) { printf("FAIL: %s\n", what); bad = 1; } }
static void thread(HosThread *t, const char *name, int prio, uint64_t mask) {
    memset(t, 0, sizeof *t);
    snprintf(t->name, sizeof t->name, "%s", name);
    t->priority = prio, t->core_mask = mask, t->ideal_core = -2;
}
/* the holders of both cores never give them up while t waits: t escapes; then one holder blocks */
static void escape(HosThread *t, HosThread *h0, HosThread *h1) {
    cur = h0; hos_vcore_back();
    cur = h1; hos_vcore_back();
    check(h0->vc_held && h1->vc_held, "the two holders hold the two cores");
    const int before = escapes_logged;
    cur = t; hos_vcore_back();
    check(escapes_logged == before + 1 && !t->vc_held, "the waiter escaped (ran without a core)");
    cur = h1; check(hos_vcore_away() == 1, "a holder gives its core up for a block");
    cur = t;
}
/* issue 262: a thread pinned to core 1 waits behind better ones. sa (16) and sb (17) are better than sw (28). */
static HosThread sa, sb, sw;
static int replaced, picked_better;
static void enqueue(HosThread *t) { t->vc_since = now_ns; t->vc_queued = 1; vc_queue[vc_nq++] = t; }
static void reset(uint64_t sa_mask) {
    memset(vc_owner, 0, sizeof vc_owner), vc_nq = 0, memset(&vc_st, 0, sizeof vc_st);
    on_sleep = NULL, sleeps = ticks = replaced = picked_better = 0, escapes_logged = 0;
    thread(&sa, "better0", 16, sa_mask), thread(&sb, "better1", 17, 2), thread(&sw, "starved", 28, 2);
    cur = &sw;
}
/* the holder of core 1 blocks and is back at once: a release, then a new wait behind the others */
static void take_turns(void) {
    HosThread *old = vc_owner[1];
    vc_release(old);
    if (vc_owner[1] != &sw) enqueue(old), replaced++;
}
/* the holder runs on, and gives the core up when asked, at its next checkpoint (hos_vcore_checkpoint) */
static void checkpoint(void) {
    HosThread *saved = cur;
    cur = vc_owner[1];
    hos_vcore_checkpoint();
    cur = saved;
}
/* before the starved time the better waiter still gets the core: one release at tick 300, one at 301 */
static void order(void) {
    if (ticks == 300) vc_release(vc_owner[1]), picked_better = vc_owner[1] == &sb;
    else if (ticks == 301 && vc_owner[1] == &sb) vc_release(&sb);
}
static int change_kind, kick_tick;
static void change_during_wait(void) {
    if (ticks == 10) {
        if (change_kind == 0) vc_set_affinity(&sw, -2, 3);
        else if (change_kind == 1) vc_thread_priority(&sw, 1, 10);
        else vc_thread_priority(&sa, 1, 40);
    }
    if (change_kind && sa.vc_kick) {
        kick_tick = ticks;
        vc_release(&sa);
    }
}
static void changed_waiter(void) {
    for (change_kind = 0; change_kind < 3; change_kind++) {
        reset(2);
        vc_take(&sa, 1);
        kick_tick = 0;
        on_sleep = change_during_wait;
        hos_vcore_back();
        if (!change_kind)
            check(sw.vc_held == 1 && ticks == 10, "affinity change wakes the waiter to take a free core");
        else
            check(sw.vc_held == 2 && kick_tick <= 12 && kick_tick >= 10,
                  "priority change wakes the waiter to request the holder's core");
    }
    on_sleep = NULL;
}
static void starvation(int off) {
    reset(2);   /* better threads take the core in turns */
    vc_take(&sa, 1), enqueue(&sb);
    on_sleep = take_turns;
    hos_vcore_back();
    check(replaced > 100, "the better threads took the core in turns while sw waited");
    if (off) {
        check(escapes_logged == 1 && !sw.vc_held && ticks >= 2000 && sleeps < 10, "turn taking: without the boost sw escapes after 2 s");
    } else {
        check(escapes_logged == 0 && sw.vc_held == 2, "turn taking: the starved thread gets the core, no escape");
        check(ticks > 1000 && ticks < 1100 && sleeps < 10, "and not before it has waited 1 s");
    }

    reset(3);   /* a better thread runs on, and answers a request at its checkpoints */
    vc_take(&sa, 1);
    on_sleep = checkpoint;
    hos_vcore_back();
    if (off) {
        check(escapes_logged == 1 && !sw.vc_held && sa.vc_held == 2 && sleeps < 10, "holder runs on: without the boost sw escapes");
    } else {
        check(escapes_logged == 0 && sw.vc_held == 2, "a holder that runs on gives the core to the starved thread");
        check(sa.vc_held == 1 && ticks > 1000 && ticks < 1100 && sleeps < 10, "and takes the other core after it, not before 1 s");
    }

    reset(2);   /* before the starved time nothing changes: the better waiter first */
    vc_take(&sa, 1), enqueue(&sb);
    on_sleep = order;
    hos_vcore_back();
    check(picked_better && escapes_logged == 0 && sw.vc_held == 2,
          "before the starved time the better waiter gets the core first and the waiter after it");
    on_sleep = NULL;
}
/* issue 4114: a holder keeps its core for hold_ms while sw waits, running or blocked: the long wait's line says which. The
   holder's CPU time is read once sw has waited HOS_VCORE_SLICE_US (2 ms, so at the third tick) and as the core is let go */
static Cpu holder_cpu;
static int hold_ms, user_a_tick, system_a_tick;
static void hold(void) {
    holder_cpu.user_ms += user_a_tick, holder_cpu.system_ms += system_a_tick;
    if (ticks == hold_ms) vc_release(&sa);
}
static void long_hold(int ms, int user, int system) {
    reset(2);
    /* (a count past 32 bits of 100 ns, and not from 0) */
    holder_cpu.user_ms = 500000, holder_cpu.system_ms = 7000, holder_cpu.reads = 0;
    hold_ms = ms, user_a_tick = user, system_a_tick = system, long_wait[0] = 0;
    sa.handle = &holder_cpu;
    vc_take(&sa, 1);
    on_sleep = hold;
    hos_vcore_back();
    on_sleep = NULL;
    check(sw.vc_held == 2 && ticks == ms, "the waiter gets the core as the holder lets it go");
}
static void ran_or_blocked(void) {
    long_hold(120, 1, 0);
    check(strstr(long_wait, "which held it 120.0 ms and was never asked, and ran 117.0 ms of the last 117.0 ms;") != NULL,
          "a holder that ran all along: the long wait's line says so");
    long_hold(120, 0, 1);
    check(strstr(long_wait, ", and ran 117.0 ms (117.0 ms in the system) of the last 117.0 ms;") != NULL,
          "a holder that ran in the system: the line gives that part");
    long_hold(120, 0, 0);
    check(strstr(long_wait, ", and ran 0.0 ms of the last 117.0 ms;") != NULL, "a blocked holder: the line says it did not run");
    check(holder_cpu.reads == 2, "the holder's CPU time is read twice in a long hold");
    long_hold(2, 1, 0);
    check(!long_wait[0] && holder_cpu.reads == 0, "a short wait reads no CPU time and writes no line");
}
int main(int argc, char **argv) {
    if (argc > 1) {   /* the old rule: HOS_VCORE_STARVE_US=0 */
        starvation(1);
        if (!bad) puts("ok");
        return bad;
    }
    HosThread h0, h1, t, u;
    thread(&h0, "holder0", 16, 1), thread(&h1, "holder1", 16, 2), thread(&t, "waiter", 16, 3);

    cur = &h0;
    hos_vcore_back();
    const unsigned before_yield = locks;
    hos_vcore_yield();
    check(locks == before_yield && h0.vc_held, "an uncontended guest yield must keep its core without a scheduler lock");
    hos_vcore_away();

    escape(&t, &h0, &h1);   /* a block of the escaped thread (hos_sleep_ns, hos_thread_wait, the NVN waits, ...) */
    const int away = hos_vcore_away();
    check(away == 1, "hos_vcore_away tells an escaped thread to take a core after its block");
    if (away) hos_vcore_back();
    check(t.vc_held == 2, "after its block the escaped thread holds the free core");
    check(hos_thread_core(&t) == 1 && hos_thread_core(&t) != hos_thread_core(&h0),
          "and reports that core's number, not the one the other holder runs on");
    check(hos_vcore_away() == 1 && !t.vc_held, "and gives it up at its next block as every holder does");

    thread(&t, "waiter", 16, 3), thread(&h0, "holder0", 16, 1), thread(&h1, "holder1", 16, 2);
    memset(vc_owner, 0, sizeof vc_owner);
    escape(&t, &h0, &h1);   /* the same through hos_cv_sleep (the nn::os waits) */
    SRWLOCK lk = SRWLOCK_INIT;
    CONDITION_VARIABLE cv = {0};
    hos_cv_sleep(&cv, &lk, 1);
    check(t.vc_held == 2, "after a hos_cv_sleep the escaped thread holds the free core");

    thread(&t, "waiter", 16, 3), thread(&h0, "holder0", 16, 1), thread(&h1, "holder1", 16, 2);
    memset(vc_owner, 0, sizeof vc_owner);
    escape(&t, &h0, &h1);   /* a block inside a block: only the outer one takes the core again */
    const int outer = hos_vcore_away();
    const int inner = hos_vcore_away();
    check(outer == 1 && inner == 0, "only the outermost block of an escaped thread takes a core after it");
    if (inner) hos_vcore_back();
    check(!t.vc_held, "no core is taken inside the outer block");
    if (outer) hos_vcore_back();
    check(t.vc_held == 2, "the core is taken after the outer block");

    thread(&t, "waiter", 16, 3), thread(&h0, "holder0", 16, 1), thread(&h1, "holder1", 16, 2);
    memset(vc_owner, 0, sizeof vc_owner);
    escape(&t, &h0, &h1);   /* a back without its away (as at a thread's start) takes the core: the escape is over */
    hos_vcore_back();
    check(t.vc_held == 2, "a back without an away gives the escaped thread the free core");
    const int outer2 = hos_vcore_away();
    const int inner2 = hos_vcore_away();
    check(outer2 == 1 && inner2 == 0, "after a back without an away, a block inside a block takes no core after it");
    if (inner2) hos_vcore_back();
    check(!t.vc_held, "no core is taken inside the outer block after a back without an away");
    if (outer2) hos_vcore_back();
    check(t.vc_held == 2, "the core is taken after the outer block");

    thread(&t, "waiter", 16, 3), thread(&h0, "holder0", 16, 1), thread(&h1, "holder1", 16, 2);
    memset(vc_owner, 0, sizeof vc_owner);
    escape(&t, &h0, &h1);   /* a back without its away that escapes again: that escape ends at the next block */
    cur = &h1; hos_vcore_back();
    cur = &t;
    const int before = escapes_logged;
    hos_vcore_back();
    check(escapes_logged == before + 1 && !t.vc_held, "a back without an away escapes again while both cores are held");
    check(hos_vcore_away() == 1, "and the thread still takes a core after its next block");

    thread(&u, "never-held", 16, 3);   /* a thread that holds no core and never escaped: nothing to take after a block */
    cur = &u;
    check(hos_vcore_away() == 0, "a thread that never escaped and holds no core takes none after a block");
    starvation(0);
    changed_waiter();
    ran_or_blocked();
    if (!bad) puts("ok");
    return bad;
}
