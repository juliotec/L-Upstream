/* The nn::hid calls that read one state (host/nn_hid.c newest_state, cut): the same reading as the calls for several, asked for one. */
#include <stdint.h>
#include <stdio.h>
typedef struct { uint64_t x[32]; } Ctx;
#define ARG(n) (c->x[n])
#include "cut/hid_newest_state.inc"

static uint64_t out, count, what;
static void states(Ctx *c) { out = ARG(0), count = (uint32_t)ARG(1), what = ARG(2), ARG(0) = 1; }
int main(void) {
    Ctx c = {{0x1000, 0x2000, 0x3000}};
    newest_state(&c, states);
    const int ok = out == 0x1000 && count == 1 && what == 0x2000;
    if (!ok) printf("read %llu states of %llx into %llx\n", (unsigned long long)count, (unsigned long long)what, (unsigned long long)out);
    return !ok;
}
