/* host/pad_mods.c's hos_pad_item_use and the reads' side of it (hos_pad_hook), whole, cut: the buttons a mod's equipped
   item keeps from the game. They change hands with the item equipped: while Link carries something the game has them,
   so that ZR throws it. A press that began as the mod's never becomes the game's, each button on its own; one that
   begins after is the game's at once. A read costs one load again once the last is let go. */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int64_t now = 1000000000LL;
int64_t hos_now_ns(void) { return now; }
int hos_mouse_take(int32_t *dx, int32_t *dy) { *dx = *dy = 0; return 0; }
double hos_mouse_sens = 1.0;
#include "cut/pad_types.inc"
void hos_pad_item_use(uint32_t buttons);
#include "pad_mods.h"
#include "cut/pad_item_use.inc"

#define A (1ull << 0)
#define ZL (1ull << 8)
#define ZR (1ull << 9)

static int failed;
/* one read of the game's, 16 ms on, with `down` held by the player: what the game has of it */
static void reads(uint64_t down, uint64_t want, const char *why) {
    uint64_t got = down;
    int32_t stick[4] = {0, 0, 0, 0};
    now += 16000000LL;
    hos_pad_hook(1, 0, &got, stick);
    if (got != want) {
        fprintf(stderr, "%s: the game has %llx, wanted %llx\n", why, (unsigned long long)got, (unsigned long long)want);
        failed = 1;
    }
}
static void idle(int want, const char *why) {
    if ((__atomic_load_n(&active, __ATOMIC_RELAXED) == 0) != want) {
        fprintf(stderr, "%s: the hook is %s\n", why, want ? "still at work" : "off");
        failed = 1;
    }
}

int main(void) {
    reads(A | ZL | ZR, A | ZL | ZR, "no item of a mod's equipped");
    idle(1, "no item of a mod's equipped");

    /* equipped: both are the item's, the rest the game's */
    hos_pad_item_use((uint32_t)(ZL | ZR));
    reads(A | ZL | ZR, A, "equipped");
    idle(0, "equipped");

    /* Link lifts something with ZR still down from the press that used the item: that press stays the mod's */
    hos_pad_item_use(0);
    reads(ZR, 0, "the press that used the item, as Link lifts");
    reads(ZR | A, A, "the same press, held on");
    reads(0, 0, "let go");
    idle(1, "let go: nothing kept");
    reads(ZR, ZR, "a press of its own while he carries: the throw");

    /* thrown, the item's again at once: the hold does not go on to the game's own item */
    hos_pad_item_use((uint32_t)(ZL | ZR));
    reads(ZR, 0, "the throw's hold, his hands empty");
    reads(0, 0, "let go");
    reads(ZR, 0, "the next press uses the item");

    /* given back while up: no read between the change of hands and the press, which is the game's from its first read */
    reads(0, 0, "let go before Link lifts");
    hos_pad_item_use(0);
    idle(1, "given back while up: nothing kept");
    reads(ZR, ZR, "given back while up: the next press is the throw");
    reads(ZR, ZR, "the throw, held on");
    /* taken and given back between two reads: the game never missed its own press */
    hos_pad_item_use((uint32_t)(ZL | ZR));
    hos_pad_item_use(0);
    reads(ZR, ZR, "the game's own press, across a change it did not read");
    reads(0, 0, "let go");
    hos_pad_item_use((uint32_t)(ZL | ZR));

    /* each button by itself: ZL held on does not keep the throw from ZR */
    reads(ZL, 0, "ZL held, as the item's");
    hos_pad_item_use(0);
    reads(ZL, 0, "ZL still down from before");
    reads(ZL | ZR, ZR, "ZR pressed beside it: the throw");
    reads(ZL, 0, "ZL held on");
    reads(0, 0, "both let go");
    reads(ZL, ZL, "ZL pressed again: the lock-on");
    reads(0, 0, "let go");

    /* an item that leaves ZL to the game */
    hos_pad_item_use((uint32_t)ZR);
    reads(ZL | ZR, ZL, "ZR alone kept");
    /* one that keeps both, then none: ZL is asked for again before it was let go, and is the item's */
    hos_pad_item_use((uint32_t)(ZL | ZR));
    reads(ZL, 0, "both kept");
    hos_pad_item_use(0);
    hos_pad_item_use((uint32_t)(ZL | ZR));
    reads(ZL, 0, "kept again before it was let go");
    hos_pad_item_use((uint32_t)ZR);
    reads(ZL, 0, "ZL given back while down");
    reads(ZR, 0, "ZL let go, ZR kept");
    reads(ZL | ZR, ZL, "ZL the game's again, ZR still kept");

    /* a mod's own press (input.press) of a kept button is held back as the player's is, and waited out as well */
    hos_pad_press(9, now + 70000000LL);
    reads(0, 0, "a mod's press of ZR, kept");
    hos_pad_item_use(0);
    reads(0, 0, "a mod's press of ZR, still down as it is given back");
    reads(0, 0, "a mod's press of ZR, held on");
    now += 100000000LL;
    reads(0, 0, "the mod's press over");
    reads(ZR, ZR, "the game's");
    idle(1, "at the end");
    return failed;
}
