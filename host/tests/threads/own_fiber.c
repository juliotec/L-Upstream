/* A game's own change of stack, done by the host (host/hos_thread.c hos_own_fiber_switch, host/own_fiber_step.h): a made-up one is
   followed instruction by instruction, a new stack starts where its registers return to, each comes back where it was left with
   what the call hands over, on another thread too, and a stack set up again starts anew. */
#define _GNU_SOURCE
#include <pthread.h>
#include <sched.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <ucontext.h>
#include "c_check.h"

#define GP(a) ((void *)(uintptr_t)(a))
#define G64(a) (*(uint64_t *)GP(a))
#define G32(a) (*(uint32_t *)GP(a))
#define WINAPI
#define FIBER_FLAG_FLOAT_SWITCH 1
typedef volatile int LONG;
typedef struct { uint64_t x[32], vreg[32][2], fpcr; int excl_valid; } Ctx;
#include "own_fiber_step.h"
typedef struct { Ctx ctx; Ctx *run_ctx; void *host_fiber; uint64_t own_sp, own_lr; int *own_from; } HosThread;
typedef struct HosFiber { Ctx ctx; uint64_t ft, fn, stack, size; void *host; int started; uint64_t own_sp, own_lr; int own_away; struct HosFiber *next; } HosFiber;
static __thread HosThread *cur;
static HosFiber *fibers;
static pthread_mutex_t fibers_lock = PTHREAD_MUTEX_INITIALIZER;
static int hos_fp_native, hos_trace = 1, made, deleted;
static void AcquireSRWLockExclusive(pthread_mutex_t *l) { pthread_mutex_lock(l); }
static void ReleaseSRWLockExclusive(pthread_mutex_t *l) { pthread_mutex_unlock(l); }
static int InterlockedIncrement(LONG *v) { return ++*v; }
static void SwitchToThread(void) { sched_yield(); }
static unsigned long GetLastError(void) { return 0; }
static void a64_fpn_mxcsr(uint64_t v) { (void)v; }
static void hos_setjmp_forget(const Ctx *c) { (void)c; }
#define hos_log(...) ((void)0)
#define hos_fatal(c, ...) ((void)(c), printf(__VA_ARGS__), exit(1))

/* the host's fibers, on ucontext */
typedef struct { ucontext_t uc; void (*fn)(void *); void *arg; char stack[1 << 16]; } Host;
static void host_start(unsigned lo, unsigned hi) {
    Host *h = (Host *)((uintptr_t)lo | (uintptr_t)hi << 32);
    h->fn(h->arg);
}
static void *CreateFiberEx(size_t commit, size_t reserve, int flags, void (*fn)(void *), void *arg) {
    (void)commit, (void)reserve, (void)flags;
    Host *h = calloc(1, sizeof *h);
    h->fn = fn, h->arg = arg, made++;
    getcontext(&h->uc);
    h->uc.uc_stack.ss_sp = h->stack, h->uc.uc_stack.ss_size = sizeof h->stack;
    makecontext(&h->uc, (void (*)(void))host_start, 2, (unsigned)(uintptr_t)h, (unsigned)((uintptr_t)h >> 32));
    return h;
}
static void DeleteFiber(void *h) { free(h), deleted++; }
static void fiber_switch(Ctx *from, HosFiber *to) {
    HosThread *t = cur;
    if (!t->host_fiber) t->host_fiber = calloc(1, sizeof(Host));
    Host *a = from == &t->ctx ? t->host_fiber : ((HosFiber *)from)->host, *b = to ? to->host : t->host_fiber;
    t->run_ctx = to ? &to->ctx : NULL;
    swapcontext(&a->uc, &b->uc);
}

/* the game's functions: found by address, as the lifted ones are */
typedef void (*A64Fn)(Ctx *);
static void first(Ctx *c), again(Ctx *c);
enum { FIRST = 0x1000, AGAIN = 0x2000, CALLER = 0x3000 };
static A64Fn hos_game_lookup(uint64_t at) { return at == FIRST ? first : at == AGAIN ? again : NULL; }
static void hos_game_icall(Ctx *c, uint64_t at) { hos_game_lookup(at)(c); }

#include "cut/own_fiber.inc"

/* change(x0: where this stack's sp goes, x1: where the other's is): X19 to X30 and D8 to D15 kept on the stack */
#define STP(op, i, a, b) ((op) | (i) << 15 | (b) << 10 | 31 << 5 | (a))
#define ALL(x, d) STP(x, 0u, 19u, 20u), STP(x, 2u, 21u, 22u), STP(x, 4u, 23u, 24u), STP(x, 6u, 25u, 26u), STP(x, 8u, 27u, 28u), \
    STP(x, 10u, 29u, 30u), STP(d, 12u, 8u, 9u), STP(d, 14u, 10u, 11u), STP(d, 16u, 12u, 13u), STP(d, 18u, 14u, 15u)
static const uint32_t change[] = {
    0xD503237Fu, 0xD10283FFu, ALL(0xA9000000u, 0x6D000000u),   /* paciasp; sub sp, sp, #160; every stp */
    0x910003E9u, 0xF9000009u, 0xF9400029u, 0x9100013Fu,        /* mov x9, sp; str x9, [x0]; ldr x9, [x1]; mov sp, x9 */
    ALL(0xA9400000u, 0x6D400000u), 0x910283FFu,                /* every ldp; add sp, sp, #160 */
    0xAA0203E0u, 0xD65F0BFFu,                                  /* mov x0, x2; retaa */
};

static _Alignas(16) uint64_t stack_a[512], stacks[2][512];
static uint64_t sp_main, sp_a, back_to = CALLER, log_of[16];
static int nlog;
static void say(uint64_t v) { CHECK(nlog < 16); log_of[nlog++] = v; }
/* a call of the change by lifted code: what it hands over in x2, and what comes back */
static uint64_t change_to(uint64_t *mine, uint64_t *other, uint64_t give) {
    Ctx *c = cur->run_ctx ? cur->run_ctx : &cur->ctx;
    const uint64_t sp = c->x[31], kept = c->x[19];
    c->x[0] = (uintptr_t)mine, c->x[1] = (uintptr_t)other, c->x[2] = give, c->x[30] = back_to;
    hos_own_fiber_switch(c, (uintptr_t)change);
    CHECK(c->x[31] == sp && c->x[19] == kept);
    return c->x[0];
}
/* a new stack, as the game lays one out: it returns into `entry` with x19 = arg */
static void set_up(uint64_t entry, uint64_t arg) {
    uint64_t *frame = stack_a + 512 - 20;
    memset(frame, 0, 160);
    frame[0] = arg, frame[11] = entry, frame[12] = 0x4008;
    sp_a = (uintptr_t)frame;
}
static void first(Ctx *c) {
    CHECK(c == cur->run_ctx && c->x[19] == 77 && c->x[31] == (uintptr_t)(stack_a + 512) && c->vreg[8][0] == 0x4008);
    say(c->x[0]);
    c->x[19] = 78;
    for (int i = 100;; i++) say(change_to(&sp_a, &sp_main, (uint64_t)i));
}
static void again(Ctx *c) { say(c->x[19]); change_to(&sp_a, &sp_main, 200); CHECK(!"gone back to"); }

static void as_thread(HosThread *t, uint64_t *stack) { t->ctx.x[31] = (uintptr_t)(stack + 512), t->ctx.x[19] = 5, cur = t; }
static HosThread threads[2];
static void *on_another(void *arg) {
    (void)arg;
    as_thread(&threads[1], stacks[1]);
    say(change_to(&sp_main, &sp_a, 13));
    return NULL;
}

int main(void) {
    as_thread(&threads[0], stacks[0]);
    set_up(FIRST, 77);
    say(change_to(&sp_main, &sp_a, 11));
    say(change_to(&sp_main, &sp_a, 12));
    pthread_t other;
    CHECK(!pthread_create(&other, NULL, on_another, NULL) && !pthread_join(other, NULL));
    const uint64_t want[] = {11, 100, 12, 101, 13, 102};
    CHECK(nlog == 6 && !memcmp(log_of, want, sizeof want) && made == 1);
    /* the same stack set up again: from its start, its old fiber gone (every register but the return as it was left) */
    set_up(AGAIN, 78);
    say(change_to(&sp_main, &sp_a, 14));
    CHECK(nlog == 8 && log_of[6] == 78 && log_of[7] == 200 && made == 2 && deleted == 1 && fibers && !fibers->next);
    /* ... and with the same first function, which the stack was left to return to: its new argument, not the old frame's rest */
    set_up(AGAIN, 6);
    back_to = AGAIN;
    say(change_to(&sp_main, &sp_a, 15));
    set_up(AGAIN, 7);
    say(change_to(&sp_main, &sp_a, 16));
    back_to = CALLER;
    CHECK(nlog == 12 && log_of[8] == 6 && log_of[10] == 7 && log_of[11] == 200 && made == 4 && deleted == 3 && !fibers->next);
    /* to itself */
    CHECK(change_to(&sp_main, &sp_main, 15) == 15);

    /* one instruction at a time: the forms the change above has none of */
    Ctx r = {0};
    uint64_t m[8] = {1, 2, 3, 4, 5, 6, 7, 8}, next = 0;
    r.x[1] = (uintptr_t)m, r.x[31] = 0x100, r.x[7] = 0x77;
#define STEP(w) CHECK(own_step(&r, (w), 1, &next) == 1)
    STEP(0xA8C10C22u); CHECK(r.x[2] == 1 && r.x[3] == 2 && r.x[1] == (uintptr_t)(m + 2));    /* ldp x2, x3, [x1], #16 */
    STEP(0xA9BF0C22u); CHECK(r.x[1] == (uintptr_t)m && m[1] == 2);                           /* stp x2, x3, [x1, #-16]! */
    STEP(0xAD400420u); CHECK(r.vreg[0][1] == 2 && r.vreg[1][0] == 3 && r.vreg[1][1] == 4);   /* ldp q0, q1, [x1] */
    STEP(0xFD401028u); CHECK(r.vreg[8][0] == 5 && !r.vreg[8][1]);                            /* ldr d8, [x1, #32] */
    STEP(0xF8408C24u); CHECK(r.x[4] == 2 && r.x[1] == (uintptr_t)(m + 1));                   /* ldr x4, [x1, #8]! */
    STEP(0xF81F843Fu); CHECK(m[1] == 0 && r.x[1] == (uintptr_t)m);                           /* str xzr, [x1], #-8 */
    STEP(0xD28000A5u); CHECK(r.x[5] == 5);                                                   /* mov x5, #5 */
    CHECK(own_step(&r, 0xD61F00E0u, 1, &next) == 0 && next == 0x77);                         /* br x7 */
    CHECK(own_step(&r, 0x94000001u, 1, &next) == -1 && own_step(&r, 0xB4000040u, 1, &next) == -1);   /* bl, cbz */
    m[0] = 9;
    CHECK(own_step(&r, 0xF9000024u, 0, &next) == 1 && m[0] == 9);                            /* str x4, [x1], not stored */
    return LS_DONE();
}
