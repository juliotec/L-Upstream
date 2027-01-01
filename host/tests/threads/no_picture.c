/* What a thread of a game with no picture waits in (host/no_picture.h): the called function's name, found through a module's
   import stub and in the symbols of the module that has it, on two made-up modules. */
#include <stdint.h>
#include "c_check.h"
static _Alignas(4096) uint8_t memory[0x4000];
#define BASE 0x80000000ull
#define GP(a) ((void *)(memory + ((a) - BASE)))
#define G64(a) (*(uint64_t *)GP(a))
#define G32(a) (*(uint32_t *)GP(a))
static const int hos_region_count = 4;
static const uint64_t hos_region_addr[] = {BASE, BASE + 0x1000, BASE + 0x2000, BASE + 0x3000};
static const uint64_t hos_region_size[] = {0x1000, 0x1000, 0x1000, 0x1000};
static const unsigned char hos_region_perm[] = {5, 1, 5, 1};
#include "no_picture.h"

static void module(uint64_t base, uint32_t function, const char *name) {
    G32(base + 4) = 0x100, G32(base + 0x100) = 0x30444F4D, G32(base + 0x104) = 0x1000 - 0x100;   /* (its dynamic section: + 0x1000) */
    const uint64_t dynamic[] = {5, 0x1200, 6, 0x1100, 0, 0};
    memcpy(GP(base + 0x1000), dynamic, sizeof dynamic);
    G32(base + 0x1100 + 24) = 1, G64(base + 0x1100 + 32) = function;
    strcpy((char *)GP(base + 0x1201), name);
}

int main(void) {
    char name[64] = "";
    module(BASE, 0x40, "nnMain");
    module(BASE + 0x2000, 0x80, "_ZN2nn2os9WaitEventEPNS0_9EventTypeE");
    G32(BASE + 0x200) = 0x94000000u | (0x300 - 0x200) / 4;   /* bl to the stub: adrp x16, +1 page; ldr x17, [x16, #0x400] */
    G32(BASE + 0x300) = 0xB0000010u, G32(BASE + 0x304) = 0xF9420211u, G64(BASE + 0x1400) = BASE + 0x2080;
    CHECK(called(BASE + 0x204) == BASE + 0x2080);
    CHECK(called_name(BASE + 0x204, name, sizeof name) && !strcmp(name, "nn::os::WaitEvent"));
    G32(BASE + 0x208) = 0x94000000u | (0x3FFFFFFu & (uint32_t)((0x40 - 0x208) / 4));   /* bl back to nnMain */
    CHECK(called_name(BASE + 0x20C, name, sizeof name) && !strcmp(name, "nnMain"));
    G32(BASE + 0x210) = 0xD63F0100u;   /* blr x8; no call at all; outside the image */
    CHECK(!called(BASE + 0x214) && !called(BASE + 0x404) && !called(0) && !called(BASE + 0x8000));
    CHECK(!symbol_name(BASE + 0x44, name, sizeof name));
    return LS_DONE();
}
