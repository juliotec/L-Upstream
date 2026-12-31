/* nn_hid.c's reads of the players after the first (player_read, player_states): each one's own pads through the bindings,
   the bridge's presses for that player (by the button, or by its place through the bindings), nothing behind another window or over the Insert menu, and what a player held as the
   menu closed only once it is let go. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "c_check.h"
typedef int SRWLOCK;
typedef long long LONG64;
#define SRWLOCK_INIT 0
static void AcquireSRWLockExclusive(SRWLOCK *lock) { (void)lock; }
static void ReleaseSRWLockExclusive(SRWLOCK *lock) { (void)lock; }
static LONG64 InterlockedIncrement64(volatile LONG64 *v) { return ++*v; }
enum { GAME_PLAYERS = 8, PADS_IN_BACKGROUND_SETTING = 0, ATTR_CONNECTED = 1, STATE_SIZE = 0x28 };
static uint8_t memory[256];
#define GP(p) ((void *)(memory + (p)))
#define G32(p) (*(uint32_t *)GP(p))
#define G64(p) (*(uint64_t *)GP(p))
static uint32_t there;
static int menu, front = 1, exclusive;
static uint64_t pads[GAME_PLAYERS], bridge[GAME_PLAYERS];
static int32_t sticks[GAME_PLAYERS][4];
static uint32_t game_players_there(void) { return there; }
static int hos_input_held(void) { return menu; }
static int game_in_front(void) { return front; }
static int env_value_off(const char *v) { return *v == '0'; }
int hos_headset_live(void) { return 0; }
int hos_popout_focused(void) { return 0; }
static int hos_control_input(int player, uint64_t *buttons, int32_t stick[4]) {
    (void)stick;
    *buttons |= bridge[player];
    return exclusive;
}
int hos_sdl_player_pads(int player, uint64_t *buttons, int32_t stick[4]) {
    *buttons = pads[player];
    memcpy(stick, sticks[player], sizeof sticks[player]);
    return 1;
}
static uint64_t pad_right_stick_way(const int32_t s[4]) { (void)s; return 0; }
static uint64_t pad_left_stick_way(int32_t x, int32_t y, uint64_t was) { (void)y, (void)was; return x > 16000 ? 1ULL << 30 : 0; }
enum { HOS_SW_N = 32 };
/* (each player's bindings: an input presses the button after its own, or for a player with a shift the one that many on) */
typedef struct { int8_t pad[HOS_SW_N][2]; } GamePlayerControls;
static int shift[GAME_PLAYERS];
static const GamePlayerControls *game_player_controls(int player) {
    static GamePlayerControls own;
    for (int i = 0; i < HOS_SW_N; i++) own.pad[i][0] = (int8_t)(i - 1 - shift[player] < 0 ? -1 : i - 1 - shift[player]), own.pad[i][1] = -1;
    return &own;
}
static uint64_t places[GAME_PLAYERS];
static uint64_t hos_control_places(int player, int32_t stick[4]) { return (void)stick, places[player]; }
static uint32_t hos_pad_raw(void) { return 0x100; }
static int32_t aimed[GAME_PLAYERS];
static void hos_joycon_mouse_player(int player, const int32_t stick[4], int aims) { aimed[player] = aims ? stick[2] : -1; }
static int hos_joycon_mouse_game(void) { return 1; }
static void stick_max(int32_t stick[4], const int32_t s[4]) { memcpy(stick, s, 4 * sizeof *stick); }
enum { STYLE_FULLKEY = 1, STYLE_LEFT_MOUSE = 1 << 13, STYLE_RIGHT_MOUSE = 1 << 14 };
static uint32_t styles_supported = STYLE_FULLKEY;
enum { B_A = 0, B_B, B_X, B_Y, B_LS, B_RS, B_L, B_R, B_ZL, B_ZR, B_PLUS, B_MINUS, B_LEFT, B_UP, B_RIGHT, B_DOWN };
static int laid;
static int hos_joycon_mouse_laid_of(int player) { return laid && player == 1; }
static int ruled;   /* (the game's own rules) */
static void game_pad_of(int player, uint64_t *buttons, int32_t (*stick)[4]) { (void)buttons, (void)stick, ruled |= 1 << player; }
#include "cut/input_player_two.inc"

static uint64_t joycon(uint64_t buttons, int x, int y, int upright, int32_t stick[4]) {
    stick[0] = x, stick[1] = y, stick[2] = 5, stick[3] = 6;
    right_joycon(&buttons, stick, upright);
    CHECK(!stick[0] && !stick[1]);
    return buttons;
}

static uint64_t word(int player) { player_states(0, 1, player); return G64(8); }
int main(void) {
    pads[1] = 4, pads[2] = 8, sticks[1][0] = 20000;
    CHECK(word(1) == 0 && G32(32) == 0);   /* (nobody there) */
    there = 7;
    sticks[1][2] = 3000;
    CHECK(word(1) == (4 | 1ULL << 30) << 1 && G32(32) == ATTR_CONNECTED && (int32_t)G32(16) == 20000);
    CHECK(aimed[1] == -1 && G32(24) == 3000);
    styles_supported = STYLE_LEFT_MOUSE | STYLE_RIGHT_MOUSE;   /* one flies, one aims: a Joy-Con's one stick is the left one */
    CHECK(word(1) == 1 << B_B && aimed[1] == 3000 && G32(16) == 0 && G32(24) == 0 && G32(28) == 20000);
    CHECK(ruled == 2);   /* (while they played with a controller of their own) */
    pads[1] = 1 << (B_ZR - 1);
    CHECK(word(1) == 1 << 27);
    laid = 1;
    CHECK(word(1) == 1 << B_ZR && G32(28) == 20000);   /* (theirs is the mouse now) */
    laid = 0, pads[1] = 4;
    int32_t s[4];   /* sideways: what is on the right of the player's controller is on top of the Joy-Con */
    CHECK(joycon(1 << B_A | 1 << B_L | 1 << B_PLUS, 0, 100, 0, s) == (1 << B_X | 1 << 26 | 1 << B_PLUS) && s[2] == -100 && !s[3]);
    CHECK(joycon(1 << B_B | 1 << B_ZR, 100, 0, 0, s) == (1 << B_A | 1 << 27) && !s[2] && s[3] == 100);
    CHECK(joycon(1 << B_X, 0, 0, 0, s) == 1 << B_Y && !s[2] && !s[3]);
    CHECK(joycon(1 << B_DOWN | 1 << B_MINUS, 0, 0, 0, s) == 0 && s[2] == 32767 && !s[3]);
    CHECK(joycon(1 << B_A | 1 << B_R, 0, 50, 1, s) == (1 << B_X | 1 << B_R) && s[2] == -50 && !s[3]);   /* (a menu, by the mouse) */
    styles_supported |= STYLE_FULLKEY;
    CHECK(word(2) == 16 && (int32_t)G32(16) == 0);
    shift[2] = 2;
    CHECK(word(2) == 64 && word(1) == (4 | 1ULL << 30) << 1);   /* (player 3's own bindings are theirs alone) */
    shift[2] = 0;
    CHECK(hos_player_pad_raw(0) == 0x100 && hos_player_pad_raw(1) == 4 && hos_player_pad_raw(2) == 8);
    CHECK(hos_player_pad_raw(GAME_PLAYERS) == 0x100);
    memset(memory, 0xff, sizeof memory);
    player_states(0, 2, 2);
    CHECK(G64(0) == G64(STATE_SIZE) + 1 && G64(STATE_SIZE + 8) == 16);   /* (the newest first) */

    menu = 1;
    CHECK(word(1) == 0 && (int32_t)G32(16) == 0 && G32(32) == ATTR_CONNECTED);
    menu = 0;
    pads[1] = 4 | 1;
    CHECK(word(1) == 2);   /* (held as the menu closed: not yet; another input at once) */
    CHECK((int32_t)G32(16) == 20000);
    pads[2] = 4;
    CHECK(word(2) == 8);   /* (what another player holds is not kept from this one) */
    pads[2] = 8;
    pads[1] = 1, (void)word(1);
    pads[1] = 4;
    CHECK(word(1) == 8);
    CHECK(word(2) == 16);  /* (which was not read over the menu, so nothing of it was held) */

    front = 0;
    CHECK(word(1) == 0 && G32(32) == ATTR_CONNECTED);
    bridge[1] = 64;
    CHECK(word(1) == 64);  /* (a test's presses count behind other windows) */
    front = exclusive = 1;
    CHECK(word(1) == 64);
    bridge[1] = 0, places[1] = 32, shift[1] = 1;
    CHECK(word(1) == 128);   /* (by its place: through the bindings, exclusive and behind another window too) */
    exclusive = front = 0;
    CHECK(word(1) == 128);
    return LS_DONE();
}
