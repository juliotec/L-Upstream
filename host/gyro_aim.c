/* (longshot) Custom gyro aiming (the Motion page's Motion style row on Custom; host/gyro_aim.h has the maths).

   The pad thread (host/pad_sdl.c motion_poll, every 4 ms) feeds each reading: the gyroscope's rates with the filter's
   learned bias taken off, the filter's orientation, and whether a finger rests on the touchpad. The turn they make in the
   chosen space is gathered here in degrees, and the running game's own code takes it where its camera is turned
   (hos_gyro_cam_*; the default game's: games/oot/crates/game-core camera/gyro.rs).

   Gyro active "Always" (the default): the gyro turns the camera all the time, and the game never gets the motion. "When the
   game allows": only while the game aims, which its own code says. Then the game's six-axis sensor reads the pad at rest
   (host/nn_hid.c, hos_gyro_aim_owns_sensor), so its own motion aiming does not add a second turn; outside an aim it reads
   the real motion, so an aim the game's code does not know still has the game's own. The turn is degrees of controller
   times the Horizontal and Vertical sensitivity rows (2.0 by default).

   A game that aims with a Joy-Con 2 as a mouse (host/joycon_mouse.c) has no camera code for it: its next state takes the turn
   as motion (hos_gyro_aim_take). */
#include "hos.h"
#include "gyro_aim.h"
#include "game_settings.h"
#include "game_host.h"
#include "hos_motion.h"
#include "pad_mods.h"
#include <math.h>
#include <stdint.h>
#include <string.h>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#define STALE_NS 100000000LL             /* no camera update this long (a menu, a load): what was gathered is dropped */

static SRWLOCK lock = SRWLOCK_INIT;
static double pending[2];      /* degrees: right, up (before the sensitivity) */
static GyroAimLaser laser;
static int sample_baseline;
static int gate_was_open;      /* (under lock: whether the last sample was collected with the gate open) */
static int reflect_seen;       /* (under lock: the axes a mod's transform reversed at the last sample, bits x, y, z) */
static int64_t last_take_ns, aiming_ns;
static volatile LONG aiming_now;
static int64_t camera_turn_ns;   /* last applied gyro stick turn, consumed by native mouse look */
static volatile unsigned gate_epoch;      /* (the window lost focus: no sample gathered before it may turn the camera) */
static volatile unsigned gate_epoch_seen;
static volatile unsigned ownership_epoch; /* (every change of who owns the game's six-axis sensor: host/nn_hid.c, pad_sdl.c) */
static volatile int ownership_state = -1;

int hos_gyro_aim_on(void) { return HOS_SETTING(motion_controls, 1) && HOS_SETTING(motion_style, 0) == 1; }
static int scope_always(void) { return HOS_SETTING(gyro_active, 0) != 1; }   /* (Gyro active: 0 always, 1 when the game allows) */

/* (the window's thread, on losing the focus: samples gathered before it are stale when focus comes back, even if no
   camera update ran between the two) */
void hos_gyro_aim_focus_lost(void) { __atomic_add_fetch(&gate_epoch, 1, __ATOMIC_RELAXED); }

static int owns_sensor_raw(void) {
    if (!hos_gyro_aim_on() || hos_input_movie_active()) return 0;
    return __atomic_load_n(&aiming_now, __ATOMIC_RELAXED) && hos_now_ns() - __atomic_load_n(&aiming_ns, __ATOMIC_RELAXED) <= STALE_NS;
}
static void ownership_note(int owned) {
    int was = __atomic_load_n(&ownership_state, __ATOMIC_RELAXED);
    while (was != owned) {
        if (__atomic_compare_exchange_n(&ownership_state, &was, owned, 0, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
            if (was >= 0) __atomic_add_fetch(&ownership_epoch, 1, __ATOMIC_RELAXED);
            break;
        }
    }
}
unsigned hos_gyro_aim_ownership_epoch(void) {
    ownership_note(owns_sensor_raw());
    return __atomic_load_n(&ownership_epoch, __ATOMIC_RELAXED);
}

/* one reading (host/pad_sdl.c): rates in turns a second with the bias off, the world's up seen from the pad (the third
   column of the real filter's orientation, hos_motion_direction), the touchpad, seconds since the last reading (0 for the
   first) */
void hos_gyro_aim_feed(const float rate_tps[3], const float up_f[3], int touched, double dt) {
    if (!hos_gyro_aim_on()) return;
    double w[3], up[3], add[2];
    /* (a mod's transform reverses some of the controller's axes: the reading as the game's six-axis states see it too,
       host/pad_mods.c hos_pad_transform_motion, host/hos_motion.h) */
    float rate_t[3] = {rate_tps[0], rate_tps[1], rate_tps[2]}, up_t[3] = {up_f[0], up_f[1], up_f[2]};
    int sign[3], reflected = 0;
    if (hos_pad_transform_motion(sign)) {
        hos_motion_reflect_turn(rate_t, sign), hos_motion_reflect_vector(up_t, sign);
        reflected = (sign[0] < 0) | (sign[1] < 0) << 1 | (sign[2] < 0) << 2;
    }
    for (int i = 0; i < 3; i++) w[i] = rate_t[i] * 6.283185307179586, up[i] = up_t[i];
    if (!(dt > 0) || dt > 0.05) dt = 0;   /* (the first reading, or a gap: nothing turns across it) */
    int space = HOS_SETTING(gyro_space, 0);
    if (space < 0 || space >= GYRO_AIM_SPACES) space = GYRO_AIM_PLAYER;
    const double deadzone = HOS_SETTING(gyro_dead_zone, 0) / 10.0, tighten = HOS_SETTING(gyro_tightening, 15) / 10.0;
    const int hold = touched && HOS_SETTING(touchpad_pauses_gyro, 1);
    AcquireSRWLockExclusive(&lock);
    const unsigned epoch = __atomic_load_n(&gate_epoch, __ATOMIC_RELAXED);
    const int epoch_changed = epoch != gate_epoch_seen;
    /* (the reflection changed: the readings before it are of the controller seen another way, so the laser's last
       elevation and heading are no baseline for this one; nothing turns across the change) */
    const int reflect_changed = reflected != reflect_seen;
    reflect_seen = reflected;
    const int collecting = __atomic_load_n(&aiming_now, __ATOMIC_RELAXED) &&
                           last_take_ns && hos_now_ns() - last_take_ns <= STALE_NS &&
                           hos_gyro_aim_input_counts();
    if (!collecting) {
        gate_was_open = 0;
        gate_epoch_seen = epoch;
        sample_baseline = 0;
        pending[0] = pending[1] = 0;
        laser = (GyroAimLaser){0};
    } else {
        gate_epoch_seen = epoch;
        if (!gate_was_open || epoch_changed || reflect_changed) {
            /* (the gate closed and opened again, the window lost focus or a mod's reflection changed: the motion
               gathered before the transition is dropped and this reading only establishes a fresh sample boundary) */
            gate_was_open = 1;
            sample_baseline = 0;
            pending[0] = pending[1] = 0;
            laser = (GyroAimLaser){0};
        }
        if (!sample_baseline || dt == 0) {
            dt = 0;
            laser = (GyroAimLaser){0};
            pending[0] = pending[1] = 0;
        }
        sample_baseline = 1;
        gyro_aim_step(space, w, up, dt, deadzone, tighten, hold, &laser, add);
        pending[0] += add[0], pending[1] += add[1];
    }
    ReleaseSRWLockExclusive(&lock);
}

/* 1 while the custom gyro has the motion: the game's six-axis sensor reads the pad at rest (host/nn_hid.c) */
int hos_gyro_aim_owns_sensor(void) {
    const int owned = owns_sensor_raw();
    ownership_note(owned);
    return owned;
}

/* Whether the turn may go to the camera now: 0 not (Custom is off, or the controller does not count), 1 always, 2 while the
   game aims (the Gyro active row) */
int hos_gyro_cam_counts(void) { return !hos_gyro_aim_on() || !hos_gyro_aim_input_counts() ? 0 : scope_always() ? 1 : 2; }

/* The camera's own update takes the turn since its last, in degrees right and up with the sensitivity rows; allowed: it may
   turn the camera now. 0 with none to add */
int hos_gyro_cam_take(int allowed, double turn[2]) {
    const int64_t now = hos_now_ns();
    AcquireSRWLockExclusive(&lock);
    const unsigned epoch = __atomic_load_n(&gate_epoch, __ATOMIC_RELAXED);
    const int epoch_changed = epoch != gate_epoch_seen;
    gate_epoch_seen = epoch;
    const int fresh = allowed && !epoch_changed && __atomic_load_n(&aiming_now, __ATOMIC_RELAXED) &&
                      last_take_ns && now - last_take_ns <= STALE_NS;
    if (!fresh) {
        laser = (GyroAimLaser){0};
        sample_baseline = 0;
    }
    if (!allowed) gate_was_open = 0;
    __atomic_store_n(&aiming_ns, now, __ATOMIC_RELAXED);
    __atomic_store_n(&aiming_now, allowed, __ATOMIC_RELAXED);
    ownership_note(owns_sensor_raw());
    last_take_ns = now;
    turn[0] = fresh ? pending[0] * (HOS_SETTING(horizontal_sensitivity, 20) / 10.0) : 0;
    turn[1] = fresh ? pending[1] * (HOS_SETTING(vertical_sensitivity, 20) / 10.0) : 0;
    const int turned = fresh && (pending[0] != 0 || pending[1] != 0);
    pending[0] = pending[1] = 0;
    ReleaseSRWLockExclusive(&lock);
    return turned;
}

/* The camera took that turn (hos_gyro_aim_take_camera_turn) */
void hos_gyro_cam_turned(void) { __atomic_store_n(&camera_turn_ns, hos_now_ns(), __ATOMIC_RELAXED); }

/* The turn since the last call, in degrees right and up with the sensitivity rows, for a game that aims with a Joy-Con 2 as a
   mouse (host/joycon_mouse.c): 0 and no turn when the custom gyro is off or does not count now */
int hos_gyro_aim_take(double turn[2]) {
    const int on = hos_gyro_aim_on() && hos_gyro_aim_input_counts();
    const int64_t now = hos_now_ns();
    AcquireSRWLockExclusive(&lock);
    __atomic_store_n(&aiming_ns, now, __ATOMIC_RELAXED);
    __atomic_store_n(&aiming_now, on, __ATOMIC_RELAXED);   /* (from now the readings gather: hos_gyro_aim_feed) */
    last_take_ns = now;
    turn[0] = on ? pending[0] * HOS_SETTING(horizontal_sensitivity, 20) / 10.0 : 0;
    turn[1] = on ? pending[1] * HOS_SETTING(vertical_sensitivity, 20) / 10.0 : 0;
    pending[0] = pending[1] = 0;
    ReleaseSRWLockExclusive(&lock);
    return on;
}

/* The same of player 2 on (`player` 1 to 7), from the readings of their own controller since the last call */
void hos_gyro_aim_take_player(int player, double turn[2]) {
    int hos_sdl_player_motion(int player, HosMotionSample *out, int max);   /* pad_sdl.c */
    static struct { int64_t n; GyroAimLaser laser; } last[GAME_PLAYERS];
    turn[0] = turn[1] = 0;
    if (!hos_gyro_aim_on() || !hos_gyro_aim_input_counts()) return;
    HosMotionSample h[HOS_MOTION_HISTORY];
    const int count = hos_sdl_player_motion(player, h, HOS_MOTION_HISTORY);
    int space = HOS_SETTING(gyro_space, 0);
    if (space < 0 || space >= GYRO_AIM_SPACES) space = GYRO_AIM_PLAYER;
    AcquireSRWLockExclusive(&lock);
    for (int i = count - 1; i >= 0; i--) {   /* (the oldest first) */
        const int64_t was = last[player].n;
        if (h[i].n <= was && h[0].n >= was) continue;
        last[player].n = h[i].n;
        const HosMotionState *s = &h[i].st;
        double w[3], up[3], add[2];
        for (int k = 0; k < 3; k++) w[k] = s->gyro[k] * 6.283185307179586, up[k] = s->direction[k * 3 + 2];
        const double dt = h[i].n == was + 1 && h[i].dt_ns < 50000000 ? h[i].dt_ns / 1e9 : 0;   /* (nothing turns over a gap) */
        gyro_aim_step(space, w, up, dt, HOS_SETTING(gyro_dead_zone, 0) / 10.0, HOS_SETTING(gyro_tightening, 15) / 10.0, 0,
                      &last[player].laser, add);
        turn[0] += add[0] * HOS_SETTING(horizontal_sensitivity, 20) / 10.0;
        turn[1] += add[1] * HOS_SETTING(vertical_sensitivity, 20) / 10.0;
    }
    ReleaseSRWLockExclusive(&lock);
}

/* Let the mouse target adopt the actual angles after a gyro stick turn, just as after a physical stick turn. */
int hos_gyro_aim_take_camera_turn(void) {
    const int64_t then = __atomic_exchange_n(&camera_turn_ns, 0, __ATOMIC_RELAXED);
    return then && hos_gyro_aim_on() && hos_gyro_aim_input_counts() && hos_now_ns() - then <= STALE_NS;
}
