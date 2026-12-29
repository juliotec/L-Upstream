/* nvnCommandBufferFenceSync (host/nvn_native.c, cut): the syncs a submission's recordings fence all get the one fence it is given,
   wherever in the recordings they are and as many as they are; the other records are stepped over. (The fence with submissions held:
   submit_own.cpp's held-sync cases.) */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "nvn_api.h"
#include "rx_nvn.h"

static void *gw(uint64_t a, uint64_t n) { (void)n; return (void *)(uintptr_t)a; }
static void *hos_xrealloc(void *p, size_t n, const char *what) { (void)what; p = realloc(p, n); if (!p) exit(4); return p; }
#include "cut/nvn_fence_sync.inc"

#define MANY 1000
static uint8_t rec_[64 + 16 * MANY];
static size_t at;
static void put(uint32_t op, const void *payload, uint32_t n) {
    const nvn_op_hdr h = {op, 8 + n};
    memcpy(rec_ + at, &h, 8);
    if (n) memcpy(rec_ + at + 8, payload, n);
    at += 8 + n;
}
static void fence(nvn_sync *s) {
    const nvn_p_fence_sync f = {(uint64_t)(uintptr_t)s};
    put(NOP_FENCE_SYNC, &f, sizeof f);
}
static int fails;
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL line %d: %s\n", __LINE__, #x); fails++; } } while (0)
int main(void) {
    static nvn_sync s[4], many[MANY];
    const uint64_t other[2] = {(uint64_t)(uintptr_t)&s[3], 7};   /* (a record that is not a fence, holding a sync's address) */
    sync_list l = {0};
    put(NOP_BEGIN, NULL, 0), fence(&s[0]), put(NOP_BARRIER, other, sizeof other), fence(&s[1]), fence(&s[0]), put(NOP_END, NULL, 0);
    recorded_fences(rec_, &l);
    at = 0;
    put(NOP_BEGIN, NULL, 0), fence(&s[2]), put(NOP_END, NULL, 0);
    recorded_fences(rec_, &l);   /* (the submission's second recording) */
    fence_syncs(&l, 77);
    for (int i = 0; i < 3; i++) CHECK(s[i].fenced == 1 && s[i].fence == 77);
    CHECK(!s[3].fenced);
    /* (as many as the game fences) */
    at = 0;
    put(NOP_BEGIN, NULL, 0);
    for (int i = 0; i < MANY; i++) fence(&many[i]);
    put(NOP_END, NULL, 0);
    l = (sync_list){0};
    recorded_fences(rec_, &l);
    CHECK(l.n == MANY);
    fence_syncs(&l, 78);
    for (int i = 0; i < MANY; i++) CHECK(many[i].fenced == 1 && many[i].fence == 78);
    return fails != 0;
}
