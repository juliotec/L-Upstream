/* (longshot) The Joy-Con 2 laid down on its side as a mouse, for a game that plays with it: nn::hid's Jcms calls, given by
   the PC's mouse.

   On the console each Joy-Con 2 has an optical sensor. A game reads it by a controller and a side (GetJcmsHandle), up to 16
   states at a time, the newest first, and adds up the motion of those it has not seen. A state says whether the sensor is
   there and whether the Joy-Con lies on a surface. The game also asks the motion sensors: a Joy-Con used as a mouse stands on
   its edge, gravity along its x axis.

   Here the right one of player 1 is the captured mouse (host/display.c, host/posix/display_sdl.c). It is laid down once the
   mouse moves and lifted once a controller is used, so a game that changes its controls with it, as on the console, follows
   whichever the player used last. The keyboard and the mouse's own buttons go with either. The left one is there and never
   used. The controller stays the one the game already sees.

   Where one player flies and another aims (nn_hid.c mice_only), each of the others has one too, their controller's: its right
   stick moves it, and with the custom gyro on its gyroscope. It lies there from its first motion on, until their left stick
   steers. The mouse is player 1's as the keyboard is; there their gyroscope moves nothing, so that they keep flying.

   With the custom gyro on (the Motion page; host/gyro_aim.c) a controller's gyroscope is that mouse too: its turn is added to
   the motion, and the Joy-Con stays down while the sticks and buttons are used, as its game then aims with the gyroscope and
   flies with the sticks.

   Only in a game whose package asks for it (HOS_JOYCON_MOUSE), with the menu's Mouse aiming on; elsewhere no sensor is there
   and the mouse is the camera's or the right stick's, as before.

   A game may instead read it as a mouse of its own, nn::hid's Nmouse calls: the same sensor as a pointer in a rectangle of the
   game's size, with buttons. The layout is Recompia's finding (GPL-3.0-or-later, its hid_mouse_sw2.md), checked against
   such a game's own code, which adds up the wheel and counts the frames the mouse is on its surface. That the first two of the
   button's table are the shoulder buttons is read from the table a game gives.

   A game that plays as well without one asks for it itself: its own code lends it the mouse (hos_joycon_mouse_lend) while the
   player wants the pointer. Meanwhile the mouse is on its surface whatever else is used, turns no camera, and its left and
   right buttons are the Joy-Con's R and ZR (nn_hid.c). At any other time that game has no sensor.

   JcmsState's layout and what a game reads of it are SpaceAnimalsRecomp's findings (its docs/DEV-NOTES.md, "Mouse mode",
   GPL-3.0; the code is our own), checked against what a game that plays with it reads. */
#include "hos.h"
#include "game_settings.h"
#include "../game/game.h"
#include <math.h>
#include <string.h>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#ifndef LONGSHOT_ENV_H   /* (env_on: the switches' one rule) */
#include "../gpu/vk/compat/longshot_env.h"
#endif

int hos_mouse_cam_take(int32_t *dx, int32_t *dy);   /* mouse_native.c: the motion, a script's and a mod's transform in */
double hos_mouse_sensitivity(void);                 /* nn_hid.c */
int hos_gyro_aim_on(void);
int hos_gyro_aim_take(double turn[2]);              /* gyro_aim.c: the custom gyro's turn, degrees right and up */
void hos_gyro_aim_take_player(int player, double turn[2]);   /* and that of player 2 on */

/* nn::hid::JcmsState */
typedef struct {
    int64_t time, n;
    int32_t dx, dy;
    uint32_t attributes, reserved;
} JcmsState;
_Static_assert(sizeof(JcmsState) == 0x20, "nn::hid::JcmsState");
/* nn::hid::NmouseState */
typedef struct {
    int64_t time, n;
    int32_t x, y, range[2], wheel[2];   /* (the wheel: 120 a notch, across and along; none from here) */
    uint32_t buttons, attributes;
} NmouseState;
_Static_assert(sizeof(NmouseState) == 0x30, "nn::hid::NmouseState");
enum { JCMS_THERE = 1, JCMS_LAID = 2 };
enum { NMOUSE_MERGED = 1, NMOUSE_LEFT_JOYCON = 2, NMOUSE_RIGHT_JOYCON = 4 };   /* nn::hid::NmouseType's bits */
enum { NMOUSE_ON_SURFACE = 2 };
enum { JCMS_RIGHT = 1 };        /* nn::hid::JcmsType: 0 the left Joy-Con's */
#define JCMS_HISTORY 16         /* the states a console keeps */
#define LAY_COUNTS 4            /* a read's motion that lays it down: a knock of the desk does not */
#define COUNTS_PER_DEGREE 20.0  /* the motion a degree of the gyroscope's turn is */

enum { NPAD_R = 7, NPAD_ZR = 9 };   /* nn::hid::NpadButton */
#define STEERS 16000            /* a left stick held this far, of 32767, steers */
#define STICK_COUNTS 1500.0     /* a stick held all the way, counts a second (the game's aim is 2048 wide) */

/* A player's right one */
typedef struct {
    JcmsState states[JCMS_HISTORY];   /* state n at n % JCMS_HISTORY */
    struct { int32_t at[2]; uint32_t buttons; } pointer[JCMS_HISTORY];   /* the same states as an Nmouse */
    int32_t at[2];                    /* the pointer now */
    int64_t newest;
    double rest[2];                   /* the parts of a count not yet given */
    int laid;
} Sensor;
static SRWLOCK lock = SRWLOCK_INIT;
static Sensor sensors[GAME_PLAYERS];
static int32_t pointer_range[2] = {1920, 1080};
static uint8_t right_config[2] = {1, 2};   /* the mouse buttons R and ZR are, from 1 (the left one); 0 none */
static uint32_t merged_types;
extern volatile uint64_t hos_hid_given;             /* nn_hid.c: the buttons of player 1's last read, as the game got them */

/* Whether the game is one that plays with a Joy-Con 2 as a mouse */
int hos_joycon_mouse_game(void) {
    static int env = -1;
    if (env < 0) env = env_on("HOS_JOYCON_MOUSE");
    return env;
}
/* The game's own code lends it the mouse, as a pointer over a picture of width by height, or takes it back (0, 0) */
static volatile LONG64 lent;
int hos_joycon_mouse_lent(void) { return lent != 0; }
void hos_joycon_mouse_lend(int width, int height) {
    const LONG64 size = width > 0 && height > 0 ? (LONG64)width << 32 | height : 0;
    if (InterlockedExchange64(&lent, size) || !size) return;
    AcquireSRWLockExclusive(&lock);
    for (int i = 0; i < 2; i++) sensors[0].at[i] = pointer_range[i] / 2;
    ReleaseSRWLockExclusive(&lock);
}
/* Whether there is one now: the mouse, or the gyroscope */
int hos_joycon_mouse_on(void) { return hos_joycon_mouse_lent() || (hos_joycon_mouse_game() && (HOS_SETTING(mouse_aiming, 1) || hos_gyro_aim_on())); }

/* Whether the player keeps the mouse out of the game, so it is never captured (the windows' mouse_capture) */
int hos_mouse_off(void) { return hos_joycon_mouse_game() ? !HOS_SETTING(mouse_aiming, 1) : HOS_SETTING(mouse_camera, 0) == 2; }

/* (game_host.h) Whether the right Joy-Con lies on its side: its motion sensor says so too (nn_hid.c) */
int hos_joycon_mouse_laid(void) { return hos_joycon_mouse_game() && hos_joycon_mouse_on() && __atomic_load_n(&sensors[0].laid, __ATOMIC_RELAXED); }
int hos_joycon_mouse_laid_of(int player) { return hos_joycon_mouse_game() && __atomic_load_n(&sensors[player].laid, __ATOMIC_RELAXED); }

/* A sensor's next state: whether it lies there, and the motion since the last one */
static void moved(Sensor *s, int now, const double by[2], uint64_t held) {
    int32_t whole[2] = {0, 0};
    for (int i = 0; i < 2; i++) {
        if (!now) s->rest[i] = 0;
        else s->rest[i] += by[i], whole[i] = (int32_t)s->rest[i], s->rest[i] -= whole[i];
    }
    s->newest++;
    s->states[s->newest % JCMS_HISTORY] = (JcmsState){.time = hos_now_ns(), .n = s->newest, .dx = whole[0], .dy = whole[1],
                                                      .attributes = JCMS_THERE | (now ? JCMS_LAID : 0)};
    uint32_t buttons = 0;
    for (int i = 0; i < 2; i++) {
        const int64_t at = (int64_t)s->at[i] + whole[i], last = pointer_range[i] - 1;
        s->at[i] = (int32_t)(at < 0 ? 0 : at > last ? last : at);
        s->pointer[s->newest % JCMS_HISTORY].at[i] = s->at[i];
        if (now && held >> (i ? NPAD_ZR : NPAD_R) & 1 && right_config[i] && right_config[i] <= 32) buttons |= 1u << (right_config[i] - 1);
    }
    s->pointer[s->newest % JCMS_HISTORY].buttons = buttons;
    __atomic_store_n(&s->laid, now, __ATOMIC_RELAXED);
}

/* With each read of the controller of player 2 on (`player` 1 to 7): the next state of theirs, by its sticks (left x and y,
   right x and y, -32767 to 32767) and its gyroscope. `aims`: one player aims beside the one who flies. Else each has a ship of
   their own, and only gyro aiming moves it, as it does player 1's */
void hos_joycon_mouse_player(int player, const int32_t stick[4], int aims) {
    static int64_t last[GAME_PLAYERS];
    if (!hos_joycon_mouse_game()) return;
    double turn[2];
    hos_gyro_aim_take_player(player, turn);
    const int steers = hypot(stick[0], stick[1]) > STEERS;
    AcquireSRWLockExclusive(&lock);
    const int64_t t = hos_now_ns();
    const double dt = last[player] && t - last[player] < 100000000 ? (t - last[player]) / 1e9 : 0;
    last[player] = t;
    const double x = stick[2] / 32767.0, y = stick[3] / 32767.0, by_stick = aims ? hypot(x, y) * STICK_COUNTS * dt : 0;   /* (finer near its middle) */
    const double by[2] = {x * by_stick + turn[0] * COUNTS_PER_DEGREE, -y * by_stick - turn[1] * COUNTS_PER_DEGREE};
    Sensor *s = &sensors[player];
    moved(s, (aims ? !steers : hos_gyro_aim_on()) && (s->laid || fabs(by[0]) + fabs(by[1]) >= LAY_COUNTS), by, 0);
    ReleaseSRWLockExclusive(&lock);
}

/* What moved the sensor in the last ten seconds, for a report that says the aim does nothing (debug lines) */
static void log_moved(int32_t dx, int32_t dy, const double turn[2], int gyro) {
    static double mouse, turned[2];
    static int64_t since;
    const int64_t now = hos_now_ns();
    mouse += fabs((double)dx) + fabs((double)dy);
    for (int i = 0; i < 2; i++) turned[i] += fabs(turn[i]);
    if (now - since < 10000000000) return;
    if (mouse >= 1 || turned[0] + turned[1] >= 10)   /* (a pad lying still drifts a little) */
        hos_log_at(HOS_LOG_DEBUG, "hid: the Joy-Con 2 mouse in 10 s: the mouse moved %.0f counts, the gyroscope turned %.0f degrees "
                   "across and %.0f up or down (gyro aiming %s)", mouse, turned[0], turned[1], gyro ? "on" : "off");
    since = now, mouse = turned[0] = turned[1] = 0;
}

/* With each read of player 1's controller: its next state. `pad`: a controller's button or stick is used now. `flies`: they fly
   and another aims, unless they take the mouse */
void hos_joycon_mouse_read(int pad, int flies) {
    if (!hos_joycon_mouse_on()) return;
    int32_t dx, dy;
    (void)hos_mouse_cam_take(&dx, &dy);
    if (hos_mouse_off()) dx = dy = 0;
    const int pointer = hos_joycon_mouse_lent();   /* (the gyroscope and the inversions are the camera's then) */
    double turn[2] = {0, 0};
    int gyro = pointer ? 0 : hos_gyro_aim_take(turn);
    if (flies) gyro = 0, turn[0] = turn[1] = 0;
    const double k = hos_mouse_sensitivity();
    const double by[2] = {(!pointer && HOS_SETTING(invert_mouse_horizontal, 0) ? -dx : dx) * k + turn[0] * COUNTS_PER_DEGREE,
                          (!pointer && HOS_SETTING(invert_mouse_vertical, 0) ? -dy : dy) * k - turn[1] * COUNTS_PER_DEGREE};
    log_moved(dx, dy, turn, gyro);
    AcquireSRWLockExclusive(&lock);
    const int was = sensors[0].laid, now = pointer ? 1 : pad && !gyro ? 0 : was || fabs(by[0]) + fabs(by[1]) >= LAY_COUNTS;
    moved(&sensors[0], now, by, __atomic_load_n(&hos_hid_given, __ATOMIC_RELAXED));
    ReleaseSRWLockExclusive(&lock);
    if (now != was) hos_log("hid: the Joy-Con 2 mouse is %s", now ? "laid down: the mouse or the gyroscope moved" : "lifted: a controller is used");
}

HLE(_ZN2nn3hid14InitializeJcmsEPvm) {}
HLE(_ZN2nn3hid12FinalizeJcmsEv) {}
HLE(_ZN2nn3hid9StartJcmsERKNS0_10JcmsHandleE) {}
HLE(_ZN2nn3hid8StopJcmsERKNS0_10JcmsHandleE) {}
/* JcmsHandle GetJcmsHandle(unsigned int const &npad, JcmsType const &side): the two, a byte each */
HLE(_ZN2nn3hid13GetJcmsHandleERKjRKNS0_8JcmsTypeE) { RET((G32(ARG(0)) & 0xFF) | (uint32_t)*(uint8_t *)GP(ARG(1)) << 8); }

/* Whether the player `npad` has one now */
static int sensor_of(uint32_t npad) {
    return npad == 0 ? hos_joycon_mouse_on() : hos_joycon_mouse_game() && npad < GAME_PLAYERS && game_players_there() >> npad & 1;
}

/* GetJcmsStates(State *out, int count, JcmsHandle const &) -> how many, the newest first. With none the first is still
   filled: a game looks there for whether the controller has a sensor, once, as the controller connects */
static void jcms_states(Ctx *c) {
    const uint64_t out = ARG(0);
    const int count = (int)ARG(1) < 0 ? 0 : (int)ARG(1) > JCMS_HISTORY ? JCMS_HISTORY : (int)ARG(1);
    if (!count || !hos_guest_range(out, (uint64_t)count * sizeof(JcmsState)) || !hos_guest_range(ARG(2), 4)) {
        RET(0);
        return;
    }
    const uint32_t handle = G32(ARG(2)), npad = handle & 0xFF, side = handle >> 8 & 0xFF;
    JcmsState *to = (JcmsState *)GP(out);
    memset(to, 0, sizeof *to);
    int n = 0;
    if (side <= JCMS_RIGHT && sensor_of(npad)) {
        const Sensor *s = &sensors[npad];
        to->attributes = JCMS_THERE;
        AcquireSRWLockShared(&lock);
        for (; n < count && n < s->newest; n++) {
            to[n] = s->states[(s->newest - n) % JCMS_HISTORY];
            if (side != JCMS_RIGHT) to[n].dx = to[n].dy = 0, to[n].attributes = JCMS_THERE;
        }
        ReleaseSRWLockShared(&lock);
    }
    HOS_WRITTEN(to, (size_t)(n ? n : 1) * sizeof *to);
    RET(n);
}
HLE(_ZN2nn3hid13GetJcmsStatesEPNS0_9JcmsStateEiRKNS0_10JcmsHandleE) { jcms_states(c); }
HLE(_ZN2nn3hid12GetJcmsStateEPNS0_9JcmsStateERKNS0_10JcmsHandleE) {
    ARG(2) = ARG(1), ARG(1) = 1;
    jcms_states(c);
}

/* ---- the same as a mouse (Nmouse). A handle: NMOUSE_HANDLE, and the player's number in its low byte ---- */
#define NMOUSE_HANDLE 0x4E4D4F5500000000ull
#define NMOUSE_IS_MERGED 0x100u

static int nmouse_of(uint64_t handle) {   /* its player, -1 with no sensor there */
    const uint32_t npad = (uint32_t)handle & 0xFF;
    return handle >> 32 == NMOUSE_HANDLE >> 32 && sensor_of(npad) ? (int)npad : -1;
}
/* InitializeNmouse(void *work, int size, int width, int height): the pointer's rectangle */
static void nmouse_range(int32_t width, int32_t height) {
    if (width < 1 || height < 1) return;
    AcquireSRWLockExclusive(&lock);
    pointer_range[0] = width, pointer_range[1] = height;
    for (int i = 0; i < GAME_PLAYERS; i++) sensors[i].at[0] = width / 2, sensors[i].at[1] = height / 2;
    ReleaseSRWLockExclusive(&lock);
}
HLE(_ZN2nn3hid16InitializeNmouseEPvmii) { nmouse_range((int32_t)ARG(2), (int32_t)ARG(3)); }
HLE(_ZN2nn3hid22SetNmousePointerRangesEii) { nmouse_range((int32_t)ARG(0), (int32_t)ARG(1)); }
HLE(_ZN2nn3hid14FinalizeNmouseEv) {}
HLE(_ZN2nn3hid26SetMergedNmouseSourceTypesENS_4util10BitFlagSetILi32ENS0_10NmouseTypeEEE) { merged_types = (uint32_t)ARG(0); }
/* (six bytes, a mouse button for each of the Joy-Con's, its two shoulder buttons first) */
HLE(_ZN2nn3hid32SetNmouseButtonConfigJoyLeftJcmsERKNS0_29NmouseButtonConfigJoyLeftJcmsE) {}
HLE(_ZN2nn3hid33SetNmouseButtonConfigJoyRightJcmsERKNS0_30NmouseButtonConfigJoyRightJcmsE) { memcpy(right_config, GP(ARG(0)), sizeof right_config); }
/* GetNmouseHandles(NmouseHandle *, int most, unsigned npad) -> how many: the right Joy-Con's alone */
HLE(_ZN2nn3hid16GetNmouseHandlesEPNS0_12NmouseHandleEij) {
    const int there = (int)ARG(1) > 0 && (uint32_t)ARG(2) < GAME_PLAYERS && sensor_of((uint32_t)ARG(2));
    if (there) G64(ARG(0)) = NMOUSE_HANDLE | (uint32_t)ARG(2);
    RET(there);
}
/* (one of all the sources asked for: player 1's) */
HLE(_ZN2nn3hid21GetMergedNmouseHandleEPNS0_12NmouseHandleE) {
    const int there = merged_types & NMOUSE_RIGHT_JOYCON && sensor_of(0);
    if (there) G64(ARG(0)) = NMOUSE_HANDLE | NMOUSE_IS_MERGED;
    RET(there);
}
HLE(_ZN2nn3hid16GetNmouseTypeSetEPNS_4util10BitFlagSetILi32ENS0_10NmouseTypeEEENS0_12NmouseHandleE) {
    const int there = nmouse_of(ARG(1)) >= 0;
    if (there) G32(ARG(0)) = NMOUSE_RIGHT_JOYCON | (ARG(1) & NMOUSE_IS_MERGED ? NMOUSE_MERGED : 0);
    RET(there);
}
/* The newest first; -1: no such mouse */
static int nmouse_states(uint64_t out, int most, uint64_t handle) {
    const int npad = nmouse_of(handle), count = most > JCMS_HISTORY ? JCMS_HISTORY : most;
    if (npad < 0 || count < 1 || !hos_guest_range(out, (uint64_t)count * sizeof(NmouseState))) return -1;
    NmouseState *to = (NmouseState *)GP(out);
    const Sensor *of = &sensors[npad];
    const LONG64 size = lent;   /* (the picture the pointer is over, else the game's own rectangle) */
    const int32_t over[2] = {size ? (int32_t)(size >> 32) : pointer_range[0], size ? (int32_t)size : pointer_range[1]};
    int n = 0;
    AcquireSRWLockShared(&lock);
    for (; n < count && n < of->newest; n++) {
        const int64_t i = (of->newest - n) % JCMS_HISTORY;
        const JcmsState *j = &of->states[i];
        to[n] = (NmouseState){.time = j->time, .n = j->n, .range = {pointer_range[0], pointer_range[1]},
                              .x = (int32_t)((int64_t)of->pointer[i].at[0] * over[0] / pointer_range[0]),
                              .y = (int32_t)((int64_t)of->pointer[i].at[1] * over[1] / pointer_range[1]),
                              .buttons = of->pointer[i].buttons,
                              .attributes = j->attributes & JCMS_LAID ? NMOUSE_ON_SURFACE : 0};
    }
    ReleaseSRWLockShared(&lock);
    HOS_WRITTEN(to, (size_t)n * sizeof *to);
    return n;
}
/* GetNmouseStates(int *count, NmouseState *, int most, NmouseHandle) -> whether there is one; GetNmouseState the newest alone */
HLE(_ZN2nn3hid15GetNmouseStatesEPiPNS0_11NmouseStateEiNS0_12NmouseHandleE) {
    const int n = nmouse_states(ARG(1), (int)ARG(2), ARG(3));
    if (n >= 0) G32(ARG(0)) = (uint32_t)n;
    RET(n >= 0);
}
HLE(_ZN2nn3hid14GetNmouseStateEPNS0_11NmouseStateENS0_12NmouseHandleE) { RET(nmouse_states(ARG(0), 1, ARG(1)) > 0); }
