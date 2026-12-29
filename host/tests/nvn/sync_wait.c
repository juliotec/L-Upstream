/* nvnSyncWait (host/nvn_native.c, cut): a sync that has been initialised and never fenced returns
   NVN_SYNC_WAIT_RESULT_FAILED (3) whatever the timeout, as on the console (#1515). A fenced sync returns
   ALREADY_SIGNALED (0), CONDITION_SATISFIED (1), or TIMEOUT_EXPIRED (2); a window-acquire sync (fenced == 3)
   returns ALREADY_SIGNALED (0). */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <windows.h>
#include "nvn_api.h"
#include "rx_nvn.h"

typedef struct { uint64_t x[32]; } Ctx;
#define GP(a) ((void *)(uintptr_t)(a))
#define P(i) ((void *)(c->x[i] ? GP(c->x[i]) : NULL))
#define U64(i) (c->x[i])
#define RET(v) (c->x[0] = (uint64_t)(v))
#define NV(name) static void n_##name(Ctx *c, void *u_)

static int logs;
static int flushes;
static int wait_calls;
static int wait_results[2];
static uint64_t wait_timeouts[2], wait_fences[2];
static int sync_log(void) { return 0; }
static void hos_log(const char *fmt, ...) { (void)fmt; logs++; }
uint64_t rx_nvn_fence(void) { return 10; }
uint64_t rx_nvn_replayed(void) { return 5; }
#define HELD_MARK (1ull << 63)
static uint64_t flushed = ~0ull;   /* (where the flush a held submission waits for ended: not known before it) */
static uint64_t mark_position(uint64_t q) { return q & HELD_MARK ? flushed : q; }
static void held_flush(void) { flushes++, flushed = 12; }
static int env_on(const char *name) { (void)name; return 0; }
static int hos_vcore_away(void) { return 0; }
static void hos_vcore_back(void) {}
static int64_t hos_now_ns(void) { return 1000; }
static void wait_note(int kind, int64_t t0) { (void)kind; (void)t0; }
int rx_nvn_wait(uint64_t fence, uint64_t timeout_ns) {
    const int i = wait_calls < 2 ? wait_calls : 1;
    wait_fences[i] = fence;
    wait_timeouts[i] = timeout_ns;
    return wait_results[wait_calls++];
}

#include "cut/nvn_sync_wait.inc"

static int fails;
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL line %d: %s\n", __LINE__, #x); fails++; } } while (0)

static uint64_t call_wait(nvn_sync *s, uint64_t timeout_ns) {
    Ctx c;
    memset(&c, 0, sizeof c);
    c.x[0] = (uint64_t)(uintptr_t)s;
    c.x[1] = timeout_ns;
    c.x[30] = 0x1234;
    wait_calls = 0;
    flushes = 0;
    n_nvnSyncWait(&c, NULL);
    return c.x[0];
}

int main(void) {
    nvn_sync s;
    /* 1. Never-fenced sync (from nvnSyncInitialize): FAILED for both poll (0) and infinite timeout. */
    s.magic = NVN_MAGIC('S', 'Y', 'N', 'C');
    s.fenced = 0;
    s.fence = 0;
    CHECK(call_wait(&s, 0) == NVN_SYNC_WAIT_RESULT_FAILED);
    CHECK(wait_calls == 0 && flushes == 0);
    CHECK(call_wait(&s, ~0ull) == NVN_SYNC_WAIT_RESULT_FAILED);
    CHECK(wait_calls == 0 && flushes == 0);

    /* 2. Fenced sync whose fence is already done: ALREADY_SIGNALED. */
    s.fenced = 1;
    s.fence = 8;
    wait_results[0] = 1;
    CHECK(call_wait(&s, 1000) == NVN_SYNC_WAIT_RESULT_ALREADY_SIGNALED);
    CHECK(wait_calls == 1 && wait_timeouts[0] == 0);

    /* 3. Fenced sync not done, its submission held: flushed, then waited for where that flush ended. Timeout 0:
       TIMEOUT_EXPIRED. */
    s.fenced = 1;
    s.fence = HELD_MARK | 5;
    wait_results[0] = 0;
    wait_results[1] = 0;
    CHECK(call_wait(&s, 0) == NVN_SYNC_WAIT_RESULT_TIMEOUT_EXPIRED);
    CHECK(flushes == 1 && wait_calls == 2 && wait_timeouts[1] == 0);
    CHECK(wait_fences[0] == 12 && wait_fences[1] == 12);
    CHECK(call_wait(&s, 0) == NVN_SYNC_WAIT_RESULT_TIMEOUT_EXPIRED);
    CHECK(flushes == 0 && wait_fences[1] == 12);   /* (flushed already) */

    /* 4. Fenced sync that becomes done during the wait: CONDITION_SATISFIED. */
    s.fenced = 1;
    s.fence = 9;
    wait_results[0] = 0;
    wait_results[1] = 1;
    CHECK(call_wait(&s, 5000000ull) == NVN_SYNC_WAIT_RESULT_CONDITION_SATISFIED);
    CHECK(wait_calls == 2 && wait_timeouts[1] == 5000000ull);

    /* 5. Window-acquire sync (fenced == 3): ALREADY_SIGNALED, never flushes. */
    s.fenced = 3;
    s.fence = 12;
    wait_results[0] = 1;
    CHECK(call_wait(&s, 0) == NVN_SYNC_WAIT_RESULT_ALREADY_SIGNALED);
    CHECK(wait_calls == 1 && flushes == 0);

    return fails ? 1 : 0;
}
