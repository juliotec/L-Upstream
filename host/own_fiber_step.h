/* A game's own change from one stack to another (builder/crates/image/src/own_fibers.rs finds it by its shape), followed an
   instruction at a time: how it lays the registers out on a stack, or in a record, is its own. Only the instructions that
   file takes are here. Needs Ctx, and G64 for a guest address. */
#ifndef HOS_OWN_FIBER_STEP_H
#define HOS_OWN_FIBER_STEP_H
#include <stdint.h>

/* mov sp, xN */
static int own_sets_sp(uint32_t w) { return (w & 0xFFFFFC1Fu) == 0x9100001Fu && (w >> 5 & 31) != 31; }

/* n bytes (8 or 16) between a register and memory, or memory left as it is (!stores) */
static void own_move(Ctx *r, int vector, int load, int stores, unsigned t, uint64_t at, unsigned n) {
    for (unsigned half = 0; half < n / 8; half++, at += 8) {
        if (!load) { if (stores) G64(at) = vector ? r->vreg[t][half] : t == 31 ? 0 : r->x[t]; }
        else if (vector) r->vreg[t][half] = G64(at);
        else if (t != 31) r->x[t] = G64(at);
    }
    if (load && vector && n == 8) r->vreg[t][1] = 0;
}

/* w run on r, its stores only with `stores`: 1, and the next is after it; 0: the end, a return or a jump, with where to in
   *next; -1: none of these */
static int own_step(Ctx *r, uint32_t w, int stores, uint64_t *next) {
    const unsigned t = w & 31, n = w >> 5 & 31, t2 = w >> 10 & 31;
    const int vector = w >> 26 & 1, load = w >> 22 & 1;
    if (w == 0xD65F03C0u || w == 0xD65F0BFFu || w == 0xD65F0FFFu) { *next = r->x[30]; return 0; }   /* ret, retaa, retab */
    if ((w & 0xFFFFFC1Fu) == 0xD61F0000u) { *next = r->x[n]; return 0; }                            /* br */
    if ((w & 0xFFFFF01Fu) == 0xD503201Fu) return 1;                                                 /* nop, bti, paciasp */
    const uint32_t pair = w & 0xFE000000u;
    if (pair == 0xA8000000u || pair == 0x6C000000u || pair == 0xAC000000u) {   /* stp, ldp: X, D, Q */
        const unsigned size = pair == 0xAC000000u ? 16 : 8, mode = w >> 23 & 3;   /* (1: after, 3: before, else an offset) */
        const int64_t off = ((int64_t)((w >> 15 & 127) ^ 64) - 64) * size;
        const uint64_t at = r->x[n] + (mode == 1 ? 0 : (uint64_t)off);
        if (mode & 1) r->x[n] += (uint64_t)off;
        own_move(r, vector, load, stores, t, at, size);
        own_move(r, vector, load, stores, t2, at + size, size);
        return 1;
    }
    const uint32_t one = w & 0xFF800000u;
    if (one == 0xF9000000u || one == 0xFD000000u || one == 0x3D800000u) {   /* str, ldr: X, D, Q, an unsigned offset */
        const unsigned size = one == 0x3D800000u ? 16 : 8;
        own_move(r, vector, load, stores, t, r->x[n] + (uint64_t)(w >> 10 & 4095) * size, size);
        return 1;
    }
    const uint32_t near = w & 0xFFA00000u, mode = w >> 10 & 3;
    if ((near == 0xF8000000u || near == 0xFC000000u || near == 0x3C800000u) && mode != 2) {   /* ... a signed one */
        const int64_t off = (int64_t)((w >> 12 & 511) ^ 256) - 256;
        const uint64_t at = r->x[n] + (mode == 1 ? 0 : (uint64_t)off);
        if (mode & 1) r->x[n] += (uint64_t)off;
        own_move(r, vector, load, stores, t, at, near == 0x3C800000u ? 16 : 8);
        return 1;
    }
    if (one == 0x91000000u || one == 0xD1000000u) {   /* add, sub: a constant (31 is sp) */
        const uint64_t v = (uint64_t)(w >> 10 & 4095) << (w >> 22 & 1 ? 12 : 0);
        r->x[t] = one == 0x91000000u ? r->x[n] + v : r->x[n] - v;
        return 1;
    }
    if (one == 0xD2800000u || one == 0x52800000u) {   /* movz (31: nothing) */
        if (t != 31) r->x[t] = (uint64_t)(w >> 5 & 0xFFFF) << (w >> 21 & 3) * 16;
        return 1;
    }
    if ((w & 0xFFE0FFE0u) == 0xAA0003E0u) {   /* mov xT, xM (31: zero) */
        const unsigned m = w >> 16 & 31;
        if (t != 31) r->x[t] = m == 31 ? 0 : r->x[m];
        return 1;
    }
    return -1;
}

/* The change at `at` run on r up to and with its `mov sp`, whose old sp goes to *left: where it goes on, or 0 */
static uint64_t own_leave(Ctx *r, uint64_t at, int stores, uint64_t *left) {
    uint64_t next = 0;
    for (int i = 0; i < 128; i++, at += 4) {
        const uint32_t w = G32(at);
        if (own_sets_sp(w)) { *left = r->x[31]; r->x[31] = r->x[w >> 5 & 31]; return at + 4; }
        if (own_step(r, w, stores, &next) != 1) return 0;
    }
    return 0;
}
/* The rest of it, on the other stack: where it returns to, or 0 */
static uint64_t own_arrive(Ctx *r, uint64_t at) {
    uint64_t next = 0;
    int went;
    for (int i = 0; (went = own_step(r, G32(at), 1, &next)) == 1 && i < 128; i++) at += 4;
    return went ? 0 : next;
}
#endif
