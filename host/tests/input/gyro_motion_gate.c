/* The Custom gyro gate's sample transitions, focus boundary, touch hold and ownership epoch (host/gyro_aim.c), and the
   SDL pad touchpad paired with a controller's HID motion (host/pad_sdl.c): pause and resume through the production
   gate and touch helpers. A VR controller has no paired SDL pad touchpad. */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "c_check.h"
#include "gyro_aim.h"
#include "hos_motion.h"

#define STALE_NS 100000000LL
#define HOS_SETTING(name, fallback) (strcmp(#name, "gyro_space") ? (fallback) : space_value)
#define MOTION_SRC_HID (-2)
#define MOTION_SRC_HEADSET (-3)
#define MAX_PADS 3
struct { void *gc; uint32_t id; int motion_on; } pads[MAX_PADS];
static void *touched_gc;
static int lock;
static int aiming_now, sample_baseline, gate_was_open;
static volatile unsigned gate_epoch, gate_epoch_seen, ownership_epoch;
static volatile int ownership_state = -1;
static double pending[2];
static int64_t last_take_ns, aiming_ns, camera_turn_ns, fake_now = 1000000000;
static GyroAimLaser laser;
static int focus = 1, allowed = 0, custom = 1;
static int scope_value = 0;
static void AcquireSRWLockExclusive(int *l) { (void)l; }
static void ReleaseSRWLockExclusive(int *l) { (void)l; }
static int64_t hos_now_ns(void) { return fake_now; }
int hos_gyro_aim_on(void) { return custom; }
int hos_gyro_aim_input_counts(void) { return focus; }
static int hos_input_movie_active(void) { return 0; }
static int scope_always(void) { return scope_value; }
static int hos_sdl_pad_touched(void *gc) { return gc == touched_gc; }
static int mirrored;   /* (a mod's transform reversing the controller's axes, bits x, y, z: host/pad_mods.c
                          hos_pad_transform_motion; 1 a mirrored world) */
static int hos_pad_transform_motion(int sign[3]) {
    if (!mirrored) return 0;
    for (int i = 0; i < 3; i++) sign[i] = mirrored >> i & 1 ? -1 : 1;
    return 1;
}
static int reflect_seen;
static int space_value;   /* (the Gyro aim space setting: GYRO_AIM_PLAYER unless a case sets it) */

#include "cut/gyro_gate.inc"
#include "cut/motion_hid_touch.inc"

static void reset_gate(void) {
    aiming_now = sample_baseline = gate_was_open = 0;
    gate_epoch = gate_epoch_seen = ownership_epoch = 0;
    ownership_state = -1;
    pending[0] = pending[1] = 0;
    last_take_ns = aiming_ns = camera_turn_ns = 0;
    fake_now = 1000000000;
    laser = (GyroAimLaser){0};
    focus = 1, allowed = 0, custom = 1, scope_value = 0;
}

static const float twist[3] = {1, 0, 0}, up[3] = {0, 0, 1};
static void feed(int touched) {
    fake_now += 4000000;
    hos_gyro_aim_feed(twist, up, touched, 0.004);
}
/* a camera update as the game's code makes it (games/oot/crates/game-core camera/gyro.rs): the turn right and up */
static void camera(double turn[2]) {
    const int counts = hos_gyro_cam_counts();
    const int turned = hos_gyro_cam_take(counts == 1 || (counts == 2 && allowed), turn);
    CHECK(turned == (turn[0] != 0 || turn[1] != 0));
    if (turned) hos_gyro_cam_turned();
}
static double take(void) {
    double turn[2];
    camera(turn);
    return turn[1];
}
static void step_focus_lost_between_updates(void) {
    /* (a sample is pending from an open gate; focus is lost and regained before either the next pad reading or the
       next camera update sees the closed state, exactly as the window's focus-loss notification reports it) */
    feed(0);                         /* pending motion gathered before the focus loss */
    hos_gyro_aim_focus_lost();
    feed(0);                         /* the first reading after focus returns: only a fresh boundary */
    CHECK(take() == 0);              /* the pre-loss turn is discarded, never applied */
    feed(0);
    CHECK(take() > 0);               /* a fresh post-boundary reading does turn */
}

static void gate_transitions(void) {
    reset_gate();
    /* (a) motion while the gate is closed then the gate opens: no stale turn; (b) fresh samples do turn */
    allowed = 0;
    feed(0); feed(0);                /* gate closed, motion gathered */
    allowed = 1;
    CHECK(take() == 0);              /* first aiming update: establishes the boundary, no stale turn */
    feed(0);
    CHECK(take() == 0);              /* the boundary reading itself does not turn */
    feed(0);
    CHECK(take() > 0);               /* the first fresh sample after the boundary turns the camera */
    CHECK(hos_gyro_aim_take_camera_turn());
    CHECK(!hos_gyro_aim_take_camera_turn());
    /* (c) focus lost and regained between camera updates */
    step_focus_lost_between_updates();
    /* focus loss observed while closed also keeps stale motion out */
    feed(0);                         /* pending */
    focus = 0;
    feed(0);                         /* closed: drops pending */
    CHECK(take() == 0 && !hos_gyro_aim_owns_sensor());
    focus = 1;
    CHECK(take() == 0);
    feed(0);
    CHECK(take() == 0);
    feed(0);
    CHECK(take() > 0);
    /* touch hold pauses and release resumes through the same feed path */
    feed(1);
    CHECK(take() == 0);
    feed(0);
    CHECK(take() > 0);
    /* no turn across a stale gap or when Custom is off */
    feed(0);
    fake_now += STALE_NS + 1;
    CHECK(take() == 0);
    feed(0);
    CHECK(take() == 0);
    feed(0);
    CHECK(take() > 0);
    custom = 0;
    CHECK(!hos_gyro_aim_owns_sensor() && take() == 0);
    custom = 1;
    /* ownership epoch moves on every Custom/sensor handoff */
    CHECK(take() == 0);
    unsigned e0 = hos_gyro_aim_ownership_epoch();
    feed(0);
    CHECK(take() == 0);
    feed(0);
    CHECK(take() > 0);
    CHECK(hos_gyro_aim_ownership_epoch() >= e0);
}

/* the camera's turn right and up after two readings of `rate` with the gate open */
static void turn_of(const float rate[3], double out[2]) {
    reset_gate();
    allowed = 1;
    CHECK(take() == 0);
    for (int i = 0; i < 3; i++) {
        fake_now += 4000000;
        hos_gyro_aim_feed(rate, up, 0, 0.004);
        camera(out);
    }
}

/* a game that aims with a Joy-Con 2 as a mouse takes the turn itself (joycon_mouse.c): through the same gate, in degrees with
   the sensitivity rows (2 for 1), and nothing left behind for the next read */
static void taken_as_a_mouse(void) {
    const float rate[3] = {10.0f / 360, 0, -20.0f / 360};   /* 20 degrees a second to the right, 10 up */
    double turn[2];
    reset_gate();
    CHECK(hos_gyro_aim_take(turn) && turn[0] == 0 && hos_gyro_aim_owns_sensor());
    for (int i = 0; i < 6; i++) fake_now += 10000000, hos_gyro_aim_feed(rate, up, 0, 0.01);
    CHECK(hos_gyro_aim_take(turn));
    CHECK(turn[0] > 1.9 && turn[0] < 2.01 && turn[1] > 0.95 && turn[1] < 1.01);
    CHECK(hos_gyro_aim_take(turn) && turn[0] == 0 && turn[1] == 0);
    fake_now += 10000000, hos_gyro_aim_feed(rate, up, 0, 0.01);
    focus = 0;
    CHECK(!hos_gyro_aim_take(turn) && turn[0] == 0 && !hos_gyro_aim_owns_sensor());
    focus = 1, custom = 0;
    CHECK(!hos_gyro_aim_take(turn) && turn[0] == 0);
    custom = 1;
}

/* a mod's transform reversing the controller's x (a mirrored world): a turn about the vertical turns the camera the other
   way, a tilt of the top edge still looks the same way up */
static void mirrored_readings(void) {
    const float yaw[3] = {0, 0, 1}, pitch[3] = {1, 0, 0};
    double plain[2], seen[2];
    mirrored = 0;
    turn_of(yaw, plain);
    mirrored = 1;
    turn_of(yaw, seen);
    CHECK(plain[0] != 0 && fabs(seen[0] + plain[0]) < 1e-4f);
    mirrored = 0;
    turn_of(pitch, plain);
    mirrored = 1;
    turn_of(pitch, seen);
    CHECK(plain[1] != 0 && fabs(seen[1] - plain[1]) < 1e-4f);
    mirrored = 0;
}

/* Laser pointer: a controller held still, its top edge 30 degrees up, then a mod's transform reversing its y (the
   reading's elevation now -30): the reading before the change is no baseline for the one after, so the aim does not
   jump 60 degrees, and stays still while the controller does */
static void laser_reflection_change(void) {
    const float still[3] = {0, 0, 0}, raised[3] = {0, 0.5f, 0.8660254f};
    reset_gate();
    reflect_seen = mirrored = 0;
    space_value = GYRO_AIM_LASER;
    allowed = 1;
    CHECK(take() == 0);
    for (int step = 0; step < 6; step++) {
        if (step == 3) mirrored = 2;
        fake_now += 4000000;
        hos_gyro_aim_feed(still, raised, 0, 0.004);
        double turn[2];
        camera(turn);
        CHECK(fabs(turn[0]) < 1e-4 && fabs(turn[1]) < 1e-4);
    }
    mirrored = 0, space_value = GYRO_AIM_PLAYER;
}

static void hid_touch_pairing(void) {
    reset_gate();
    pads[0].gc = (void *)(uintptr_t)0x10;
    pads[0].id = 0x1234;
    pads[0].motion_on = 0;           /* the HID fallback supplies this pad's motion */
    pads[1].gc = (void *)(uintptr_t)0x20;
    pads[1].id = 0x5678;
    pads[1].motion_on = 1;
    /* the real HID-to-SDL pairing helper finds the matching pad even with its SDL sensors off */
    CHECK(hid_sdl_pad_index(0x1234) == 0);
    CHECK(hid_sdl_pad_index(0x5678) == 1);
    CHECK(hid_sdl_pad_index(0x9999) == -1);
    CHECK(motion_touch_source(MOTION_SRC_HID, 0x1234) == 0);
    CHECK(motion_touch_source(1, 0x1234) == 1);
    CHECK(motion_touch_source(MOTION_SRC_HID, 0x9999) == -1);
    touched_gc = pads[0].gc;
    CHECK(motion_touched(MOTION_SRC_HID, 0x1234) == 1);   /* HID motion, matching SDL pad's touchpad */
    CHECK(motion_touched(1, 0x1234) == 0);                 /* a pad source uses its own touchpad, not the HID pad's */
    touched_gc = pads[1].gc;
    CHECK(motion_touched(1, 0x1234) == 1);
    CHECK(motion_touched(MOTION_SRC_HID, 0x9999) == 0);    /* no matching SDL pad: no touch data */
    /* a headset's controller is not the HID source: it never borrows a matching SDL pad's touchpad */
    touched_gc = pads[0].gc;
    CHECK(motion_touch_source(MOTION_SRC_HEADSET, 0x1234) == -1);
    CHECK(motion_touched(MOTION_SRC_HEADSET, 0x1234) == 0);

    /* pause and resume through the real pairing helper feeding the production gyro gate */
    touched_gc = pads[1].gc;   /* (the HID source's paired pad 0 is not touched) */
    scope_value = 1;
    allowed = 1;
    CHECK(take() == 0);
    feed(motion_touched(MOTION_SRC_HID, 0x1234));   /* not touched: boundary */
    CHECK(take() == 0);
    feed(motion_touched(MOTION_SRC_HID, 0x1234));
    CHECK(take() > 0);                              /* a turn works before pause */
    touched_gc = pads[0].gc;                        /* HID source -2, hid_pad 0x1234: pause through matching SDL pad */
    feed(motion_touched(MOTION_SRC_HID, 0x1234));
    CHECK(take() == 0);                             /* paused while touched */
    feed(motion_touched(MOTION_SRC_HID, 0x1234));
    CHECK(take() == 0);
    touched_gc = NULL;                              /* release: resume */
    feed(motion_touched(MOTION_SRC_HID, 0x1234));
    CHECK(take() > 0);                              /* resumed after release */
}

/* the Gyro active row: at any time, or while the game aims; nothing while Custom is off or the controller does not count */
static void when_it_counts(void) {
    reset_gate();
    CHECK(hos_gyro_cam_counts() == 2);
    scope_value = 1;
    CHECK(hos_gyro_cam_counts() == 1);
    focus = 0;
    CHECK(hos_gyro_cam_counts() == 0);
    focus = 1, custom = 0;
    CHECK(hos_gyro_cam_counts() == 0);
    reset_gate();
}

int main(void) {
    when_it_counts();
    gate_transitions();
    taken_as_a_mouse();
    mirrored_readings();
    laser_reflection_change();
    hid_touch_pairing();
    return LS_DONE();
}
