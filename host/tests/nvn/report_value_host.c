/* nvnCommandBufferReportValue (host/nvn_native.c, cut): records NOP_REPORT_VALUE with (addr, value, pad=0)
   matching nvn_api.h's (cmdbuf, uint32_t value, NVNbufferAddress addr) order, and caps its first-hit log at 8 (#1513). */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <windows.h>
#include "rx_nvn.h"

typedef struct { uint64_t x[32]; } Ctx;
#define GP(a) ((void *)(uintptr_t)(a))
#define P(i) ((void *)(c->x[i] ? GP(c->x[i]) : NULL))
#define CB(p) (p)
#define U32(i) ((uint32_t)c->x[i])
#define U64(i) (c->x[i])
#define NV(name) static void n_##name(Ctx *c, void *u_)

static uint32_t rec_op;
static nvn_p_report_value rec_buf;
static int logs;
static void *fake_rec(void *cb, uint32_t op, size_t n) {
    (void)cb;
    if (n != sizeof rec_buf) return NULL;
    rec_op = op;
    memset(&rec_buf, 0xCC, sizeof rec_buf);
    return &rec_buf;
}
#define REC(cb, op, T) ((T *)fake_rec((cb), (op), sizeof(T)))
static void hos_log(const char *fmt, ...) { (void)fmt; logs++; }

#include "cut/nvn_report_value.inc"

static int fails;
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL line %d: %s\n", __LINE__, #x); fails++; } } while (0)

int main(void) {
    Ctx c;
    memset(&c, 0, sizeof c);
    c.x[0] = 0x100;
    c.x[1] = 0x80000007u;       /* high-bit uint32_t value */
    c.x[2] = 0xdeadbeef00001000ull;
    c.x[30] = 0x4321;

    for (int i = 0; i < 12; i++) n_nvnCommandBufferReportValue(&c, NULL);

    CHECK(rec_op == NOP_REPORT_VALUE);
    CHECK(rec_buf.value == 0x80000007u);
    CHECK(rec_buf.addr == 0xdeadbeef00001000ull);
    CHECK(rec_buf.pad == 0);
    CHECK(logs == 8);
    return fails ? 1 : 0;
}
