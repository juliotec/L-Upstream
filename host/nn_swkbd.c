/* The console's software keyboard, nn::swkbd: a game fills a ShowKeyboardArg with the SDK's own functions, which only compute
   and run as they are (builder/crates/build-driver/src/hle.rs), and ShowKeyboard waits for the text. The question, the
   panel's answer and the config's layout are longshot-game's (software_keyboard.rs); here is what runs on the game's
   thread: the wait, and the game's own check of the text. And nn::ngc's word filter, which such a check asks. */
#include "hos.h"
#include "game_call.h"
#include "../game/game.h"

/* ShowKeyboardArg, past its KeyboardConfig (game/crates/keyboard/src/config.rs) */
enum { CHECKED = 0x3d0, CHECK_OLD = 0x3d8, CHECK = 0x4c8, CHECK_USER = 0x4d0, WORK = 0x518, WORK_SIZE = 0x520,
       MESSAGE = 0x528, MESSAGE_SIZE = 0x530 };
#define CANCELLED 671   /* swkbd's ResultCanceled */

/* The text typed into the game's memory at `to`, at most size bytes, marked written; the bytes put there */
static uint64_t text_into(uint64_t to, uint64_t size) {
    const uint64_t n = game_keyboard_text(GP(to), size);
    HOS_WRITTEN(GP(to), (size_t)n);
    return n;
}

/* The game's check of the text typed, on its own thread: TextCheckResult f(message buffer, u64 *its size, String *, user).
   A String is {text, bytes}; it and the size stand on the stack under the caller's, the text in the work buffer. */
static int text_checked(Ctx *c, uint64_t arg) {
    const uint64_t fn = G64(arg + CHECK) ? G64(arg + CHECK) : G64(arg + CHECK_OLD);
    if (!*(uint8_t *)GP(arg + CHECKED) || !fn || !G64(arg + WORK) || !G64(arg + MESSAGE)) return 0;
    const uint64_t sp = (c->x[31] - 0x20) & ~15ull;
    G64(sp) = G64(arg + WORK);
    G64(sp + 8) = text_into(G64(arg + WORK), G64(arg + WORK_SIZE));
    G64(sp + 16) = G64(arg + MESSAGE_SIZE);
    hos_guest_fill(G64(arg + MESSAGE), 0, G64(arg + MESSAGE_SIZE));
    uint64_t found = 0;
    const uint64_t args[4] = {G64(arg + MESSAGE), sp + 16, sp, G64(arg + CHECK_USER)};
    if (!game_call(c, fn, sp, 4, args, &found)) return 0;
    return (int)(uint32_t)found;
}

/* One turn of the wait. Asked on the thread that presents, the game shows nothing meanwhile: its frames are made here */
static void wait_turn(void) {
    if (!hos_frame_alone()) hos_sleep_ns(10000000LL);
}

static uint64_t show_keyboard(Ctx *c, uint64_t text, uint64_t arg) {
    const uint64_t work = G64(arg + WORK), message = G64(arg + MESSAGE);
    while (!game_keyboard_ask(GP(arg), work ? GP(work) : NULL, work ? G64(arg + WORK_SIZE) : 0)) wait_turn();
    __atomic_add_fetch(&hos_frames_alone, 1, __ATOMIC_RELAXED);   /* (nor may it anywhere else while it waits for this thread) */
    int answer;
    for (;;) {
        while ((answer = game_keyboard_answer()) < 0) wait_turn();
        if (answer != 1 || game_keyboard_checked(text_checked(c, arg), message ? GP(message) : NULL, message ? G64(arg + MESSAGE_SIZE) : 0)) break;
    }
    if (answer) text_into(G64(text), G64(text + 8));
    game_keyboard_close();
    __atomic_sub_fetch(&hos_frames_alone, 1, __ATOMIC_RELAXED);
    return answer ? 0 : CANCELLED;
}
HLE(_ZN2nn5swkbd12ShowKeyboardEPNS0_6StringERKNS0_15ShowKeyboardArgE) { RET(show_keyboard(c, ARG(0), ARG(1))); }
HLE(_ZN2nn5swkbd12ShowKeyboardEPNS0_6StringERKNS0_15ShowKeyboardArgENS0_7TriggerE) { RET(show_keyboard(c, ARG(0), ARG(1))); }

/* nn::ngc::ProfanityFilter: the console's lists of words are not here, so nothing is on them. Ready once initialized (+9; +8 what
   the game asked), as its other members, the SDK's own, read it. */
static void filter_ready(uint64_t filter, int asked) {
    *(uint8_t *)GP(filter + 8) = (uint8_t)asked;
    *(uint8_t *)GP(filter + 9) = 1;
}
HLE(_ZN2nn3ngc15ProfanityFilter10InitializeEPvm) { filter_ready(ARG(0), 0); RET(0); }
HLE(_ZN2nn3ngc15ProfanityFilter10InitializeEPvmb) { filter_ready(ARG(0), ARG(3) & 1); RET(0); }
HLE(_ZN2nn3ngc15ProfanityFilter8FinalizeEv) { *(uint8_t *)GP(ARG(0) + 9) = 0; }
HLE(_ZN2nn3ngc15ProfanityFilterD1Ev) { *(uint8_t *)GP(ARG(0) + 9) = 0; }
HLE(_ZN2nn3ngc15ProfanityFilterD2Ev) { *(uint8_t *)GP(ARG(0) + 9) = 0; }
HLE(_ZN2nn3ngc15ProfanityFilter17GetContentVersionEv) { RET(0); }
/* (int *words masked, text, options) */
static void none_masked(uint64_t count) { if (count) G32(count) = 0; }
HLE(_ZN2nn3ngc15ProfanityFilter24MaskProfanityWordsInTextEPiPcj) { none_masked(ARG(1)); RET(0); }
HLE(_ZN2nn3ngc15ProfanityFilter24MaskProfanityWordsInTextEPiPDsj) { none_masked(ARG(1)); RET(0); }
HLE(_ZN2nn3ngc15ProfanityFilter24MaskProfanityWordsInTextEPiPtj) { none_masked(ARG(1)); RET(0); }
/* (u32 *each word's lists, options, words, how many) */
static void none_listed(uint64_t lists, uint64_t words) { hos_guest_fill(lists, 0, 4 * words); }
HLE(_ZN2nn3ngc15ProfanityFilter19CheckProfanityWordsEPjjPPKcm) { none_listed(ARG(1), ARG(4)); RET(0); }
HLE(_ZN2nn3ngc15ProfanityFilter19CheckProfanityWordsEPjjPPKDsm) { none_listed(ARG(1), ARG(4)); RET(0); }
HLE(_ZN2nn3ngc15ProfanityFilter19CheckProfanityWordsEPjjPPKtm) { none_listed(ARG(1), ARG(4)); RET(0); }
