/* The mouse as a Joy-Con 2 laid down as one (host/joycon_mouse.c, whole, over mouse_stub/): a state a read of the controller,
   the newest first, their motion scaled and none of it lost; laid down by the mouse, lifted by a controller; the left Joy-Con
   never; the custom gyro's turn is its motion too, and a controller lifts it no more; no sensor with Mouse aiming off or for a player who is not there; each other player has their own, by their controller. The same
   as a mouse with a pointer and buttons (Nmouse). */
#include "hos.h"
#include "cut/joycon_mouse_c.inc"
#include <stdarg.h>
#include <stdio.h>
enum { OUT = 0x100, OF = 0x800, NPAD = 0x900, SIDE = 0x910 };
uint8_t *fake_heap;
uint64_t hos_heap_size = 4096;
void hos_log(const char *fmt, ...) { (void)fmt; }
void hos_log_at(int level, const char *fmt, ...) { (void)level, (void)fmt; }
static int64_t clock_ns;
int64_t hos_now_ns(void) { return clock_ns += 1000; }
void *hos_guest_range(uint64_t a, uint64_t n) { return a >= HOS_HEAP_BASE && a + n <= HOS_HEAP_BASE + hos_heap_size ? GP(a) : NULL; }
static int32_t move_x, move_y;
static int aiming = 1, invert_x, invert_y, camera = 1;
static double sensitivity = 1;
int setting_value(const char *field, int otherwise) {
    return !strcmp(field, "mouse_aiming") ? aiming : !strcmp(field, "invert_mouse_horizontal") ? invert_x
         : !strcmp(field, "invert_mouse_vertical") ? invert_y : !strcmp(field, "mouse_camera") ? camera : otherwise;
}
int hos_mouse_cam_take(int32_t *dx, int32_t *dy) { *dx = move_x, *dy = move_y, move_x = move_y = 0; return 1; }
double hos_mouse_sensitivity(void) { return sensitivity; }
static int gyro_on;
static double gyro_turn[2];
int hos_gyro_aim_on(void) { return gyro_on; }
static uint32_t players = 1;
uint32_t game_players_there(void) { return players; }
void hos_gyro_aim_take_player(int player, double turn[2]) { turn[0] = player == 2 ? gyro_turn[0] : 0, turn[1] = 0; }
int hos_gyro_aim_take(double turn[2]) { memcpy(turn, gyro_turn, sizeof gyro_turn); memset(gyro_turn, 0, sizeof gyro_turn); return gyro_on; }

volatile uint64_t hos_hid_given;

static int fails;
#define CHECK(c) do { if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); fails++; } } while (0)
static JcmsState *const out(void) { return GP(HOS_HEAP_BASE + OUT); }
static uint32_t handle(uint32_t npad, uint8_t side) {
    G32(HOS_HEAP_BASE + NPAD) = npad, *(uint8_t *)GP(HOS_HEAP_BASE + SIDE) = side;
    Ctx c = {{HOS_HEAP_BASE + NPAD, HOS_HEAP_BASE + SIDE}};
    imp__ZN2nn3hid13GetJcmsHandleERKjRKNS0_8JcmsTypeE(&c);
    return (uint32_t)c.x[0];
}
static int told(uint32_t of, int count) {
    memset(out(), 0xFF, (size_t)(count > 0 ? count : 1) * sizeof(JcmsState));
    G32(HOS_HEAP_BASE + OF) = of;
    Ctx c = {{HOS_HEAP_BASE + OUT, (uint64_t)count, HOS_HEAP_BASE + OF}};
    imp__ZN2nn3hid13GetJcmsStatesEPNS0_9JcmsStateEiRKNS0_10JcmsHandleE(&c);
    return (int)c.x[0];
}
static int flies;
static void read_moved(int dx, int dy, int pad) { move_x = dx, move_y = dy; hos_joycon_mouse_read(pad, flies); }

enum { STATES = 0xA00, COUNT = 0xF00, CONFIG = 0xF10, NMOUSE = 0xF20 };
static const NmouseState *const pointer(void) { return GP(HOS_HEAP_BASE + STATES); }
static uint64_t nmouse(uint32_t npad) {   /* its handle, 0 for none */
    Ctx c = {{HOS_HEAP_BASE + NMOUSE, 2, npad}};
    imp__ZN2nn3hid16GetNmouseHandlesEPNS0_12NmouseHandleEij(&c);
    return c.x[0] ? G64(HOS_HEAP_BASE + NMOUSE) : 0;
}
static int points(uint64_t of, int count) {   /* how many states, -1 for no such mouse */
    Ctx c = {{HOS_HEAP_BASE + COUNT, HOS_HEAP_BASE + STATES, (uint64_t)count, of}};
    imp__ZN2nn3hid15GetNmouseStatesEPiPNS0_11NmouseStateEiNS0_12NmouseHandleE(&c);
    return c.x[0] ? (int)G32(HOS_HEAP_BASE + COUNT) : -1;
}
static void as_a_mouse(void) {
    Ctx begin = {{0, 0, 200, 100}};
    imp__ZN2nn3hid16InitializeNmouseEPvmii(&begin);
    const uint64_t mouse = nmouse(0);
    CHECK(mouse && !nmouse(3) && !nmouse(GAME_PLAYERS) && points(mouse + 3, 1) == -1 && points(0, 1) == -1);
    const uint8_t config[6] = {2, 5};   /* R is the right button, ZR the fifth */
    memcpy(GP(HOS_HEAP_BASE + CONFIG), config, sizeof config);
    Ctx set = {{HOS_HEAP_BASE + CONFIG}};
    imp__ZN2nn3hid33SetNmouseButtonConfigJoyRightJcmsERKNS0_30NmouseButtonConfigJoyRightJcmsE(&set);
    read_moved(20, -10, 0);
    CHECK(points(mouse, 1) == 1 && pointer()->x == 120 && pointer()->y == 40 && pointer()->range[0] == 200 && !pointer()->wheel[1]);
    CHECK(!pointer()->buttons && pointer()->attributes == NMOUSE_ON_SURFACE);
    hos_hid_given = 1u << NPAD_R | 1u << NPAD_ZR;
    read_moved(500, 0, 0);              /* it stops at the edge, its motion goes on */
    CHECK(points(mouse, 2) == 2 && pointer()->x == 199 && pointer()->buttons == (1u << 1 | 1u << 4));
    CHECK(pointer()[1].x == 120 && !pointer()[1].buttons && pointer()->n == pointer()[1].n + 1);
    read_moved(0, 0, 1);                /* a controller: lifted, and its buttons are no mouse's */
    CHECK(points(mouse, 1) == 1 && !pointer()->buttons && !pointer()->attributes && pointer()->x == 199);
    hos_hid_given = 0;
    Ctx merged = {{HOS_HEAP_BASE + NMOUSE}}, types = {{NMOUSE_LEFT_JOYCON}};
    imp__ZN2nn3hid21GetMergedNmouseHandleEPNS0_12NmouseHandleE(&merged);
    CHECK(!merged.x[0]);                /* no source asked for */
    imp__ZN2nn3hid26SetMergedNmouseSourceTypesENS_4util10BitFlagSetILi32ENS0_10NmouseTypeEEE(&types);
    merged.x[0] = HOS_HEAP_BASE + NMOUSE, imp__ZN2nn3hid21GetMergedNmouseHandleEPNS0_12NmouseHandleE(&merged);
    CHECK(!merged.x[0]);                /* the left Joy-Con alone, which never moves */
    types.x[0] = NMOUSE_LEFT_JOYCON | NMOUSE_RIGHT_JOYCON, imp__ZN2nn3hid26SetMergedNmouseSourceTypesENS_4util10BitFlagSetILi32ENS0_10NmouseTypeEEE(&types);
    merged.x[0] = HOS_HEAP_BASE + NMOUSE, imp__ZN2nn3hid21GetMergedNmouseHandleEPNS0_12NmouseHandleE(&merged);
    const uint64_t all = G64(HOS_HEAP_BASE + NMOUSE);
    CHECK(merged.x[0] == 1 && all != mouse && points(all, 1) == 1 && pointer()->x == 199);
    aiming = 0;                         /* Mouse aiming off: no mouse */
    CHECK(!nmouse(0) && points(mouse, 1) == -1);
    /* lent by the game's own code: a pointer over a picture of another size, from its middle */
    hos_joycon_mouse_lend(400, 300), invert_x = camera = aiming = 1;
    CHECK(hos_joycon_mouse_lent() && nmouse(0) == mouse);
    read_moved(10, 0, 1);               /* on its surface whatever else is used, and the camera's inversion is not its own */
    CHECK(points(mouse, 1) == 1 && pointer()->x == 220 && pointer()->y == 150 && pointer()->attributes == NMOUSE_ON_SURFACE);
    hos_joycon_mouse_lend(800, 600);    /* the picture's size changed: the pointer stays where it is over it */
    CHECK(points(mouse, 1) == 1 && pointer()->x == 440 && pointer()->y == 300 && pointer()->range[0] == 200);
    hos_joycon_mouse_lend(0, 0), invert_x = camera = aiming = 0;
    CHECK(!hos_joycon_mouse_lent() && !nmouse(0));
    aiming = 1;
}

int main(void) {
    fake_heap = calloc(1, hos_heap_size);
    const uint32_t right = handle(0, 1), left = handle(0, 0), second = handle(1, 1);
    CHECK(right != left && right != second);
    CHECK(told(right, 16) == 0 && out()[0].attributes == JCMS_THERE);   /* no read yet: none, but the sensor is there */

    read_moved(0, 0, 0);
    CHECK(told(right, 16) == 1 && out()[0].attributes == JCMS_THERE && !hos_joycon_mouse_laid());
    read_moved(1, 0, 0);   /* a knock */
    CHECK(told(right, 1) == 1 && out()[0].attributes == JCMS_THERE && out()[0].dx == 0);
    read_moved(10, -4, 0);
    CHECK(hos_joycon_mouse_laid());
    CHECK(told(right, 16) == 3 && out()[0].attributes == (JCMS_THERE | JCMS_LAID) && out()[0].dx == 10 && out()[0].dy == -4);
    CHECK(out()[0].n == 3 && out()[1].n == 2 && out()[2].n == 1 && out()[1].dx == 0);
    read_moved(0, 0, 0);   /* the mouse rests: it lies there still */
    CHECK(told(right, 16) == 4 && out()[0].attributes == (JCMS_THERE | JCMS_LAID) && out()[0].dx == 0);
    CHECK(told(left, 2) == 2 && out()[1].attributes == JCMS_THERE && out()[1].dx == 0);
    CHECK(told(second, 2) == 0 && out()[0].attributes == 0);

    read_moved(50, 0, 1);   /* a controller: lifted, whatever the mouse does */
    CHECK(!hos_joycon_mouse_laid() && told(right, 1) == 1 && out()[0].attributes == JCMS_THERE && out()[0].dx == 0);
    read_moved(50, 0, 0);
    CHECK(hos_joycon_mouse_laid());

    /* slow and fast: the parts of a count add up, and the sum over them is the motion's */
    sensitivity = 0.3;
    int64_t sum = 0;
    for (int i = 0; i < 100; i++) read_moved(1, 0, 0), told(right, 1), sum += out()[0].dx;
    CHECK(sum == 30 || sum == 29);
    sensitivity = 2, invert_x = 1, invert_y = 1;
    read_moved(3, 5, 0), read_moved(0, 0, 0);
    CHECK(told(right, 2) == 2 && out()[1].dx <= -5 && out()[1].dy == -10);
    for (int i = 0; i < 40; i++) read_moved(0, 0, 0);
    CHECK(told(right, 100) == JCMS_HISTORY && out()[JCMS_HISTORY - 1].n == out()[0].n - (JCMS_HISTORY - 1));

    /* a buffer or a count that is not the guest's */
    Ctx c = {{HOS_HEAP_BASE + hos_heap_size - 8, 16, HOS_HEAP_BASE + OF}};
    imp__ZN2nn3hid13GetJcmsStatesEPNS0_9JcmsStateEiRKNS0_10JcmsHandleE(&c);
    CHECK(c.x[0] == 0 && told(right, -1) == 0);

    /* the custom gyro: right and up, beside a stick; without it the controller lifts it again */
    sensitivity = 1, invert_x = invert_y = 0, gyro_on = 1;
    read_moved(0, 0, 0), read_moved(0, 0, 0);
    gyro_turn[0] = 1, gyro_turn[1] = 0.5;
    read_moved(0, 0, 1);
    CHECK(hos_joycon_mouse_laid() && told(right, 1) == 1 && out()[0].dx == COUNTS_PER_DEGREE && out()[0].dy == -COUNTS_PER_DEGREE / 2);
    gyro_on = 0;
    read_moved(0, 0, 1);
    CHECK(!hos_joycon_mouse_laid());
    gyro_on = 1;
    read_moved(0, 0, 1);
    CHECK(!hos_joycon_mouse_laid());   /* still: it is laid by a turn */
    gyro_on = 0;

    /* player 2's own, by their right stick, and player 3's by their gyroscope; the mouse is player 1's */
    const uint32_t third = handle(2, 1);
    const int32_t still[4] = {0}, held[4] = {0, 0, 32767, -32767 / 2}, half[4] = {0, 0, 32767 / 2, 0}, steers[4] = {0, 32767};
    CHECK(told(second, 1) == 0 && out()[0].attributes == 0);   /* nobody there */
    players = 7;
    CHECK(told(second, 1) == 0 && out()[0].attributes == JCMS_THERE);
    hos_joycon_mouse_player(1, still, 1);
    CHECK(told(second, 1) == 1 && out()[0].attributes == JCMS_THERE && !hos_joycon_mouse_laid_of(1));
    clock_ns += 10000000, hos_joycon_mouse_player(1, held, 1);
    CHECK(hos_joycon_mouse_laid_of(1) && !hos_joycon_mouse_laid_of(2) && !hos_joycon_mouse_laid());
    CHECK(told(second, 1) == 1 && out()[0].attributes == (JCMS_THERE | JCMS_LAID));
    CHECK(out()[0].dx >= 15 && out()[0].dx <= 17 && out()[0].dy >= 7 && out()[0].dy <= 9);
    clock_ns += 10000000, hos_joycon_mouse_player(1, half, 1);
    CHECK(told(second, 1) == 1 && out()[0].dx >= 3 && out()[0].dx <= 5 && out()[0].dy == 0);   /* finer near the middle */
    clock_ns += 10000000, hos_joycon_mouse_player(1, still, 1);
    CHECK(told(second, 1) == 1 && out()[0].attributes == (JCMS_THERE | JCMS_LAID) && out()[0].dx == 0);
    clock_ns += 5000000000, hos_joycon_mouse_player(1, held, 1);   /* no read for a while: nothing moves over it */
    CHECK(told(second, 1) == 1 && out()[0].dx == 0);
    gyro_turn[0] = 2, hos_joycon_mouse_player(2, still, 1), gyro_turn[0] = 0;
    CHECK(told(third, 1) == 1 && out()[0].dx == 2 * COUNTS_PER_DEGREE && hos_joycon_mouse_laid_of(2));

    hos_joycon_mouse_player(1, steers, 1);
    CHECK(!hos_joycon_mouse_laid_of(1) && told(second, 1) == 1 && out()[0].attributes == JCMS_THERE);   /* they fly now */
    clock_ns += 10000000, hos_joycon_mouse_player(1, held, 0);
    CHECK(!hos_joycon_mouse_laid_of(1) && told(second, 1) == 1 && out()[0].attributes == JCMS_THERE);   /* nobody aims for another here */
    gyro_on = 1, gyro_turn[0] = 5, hos_joycon_mouse_player(2, steers, 0);
    CHECK(hos_joycon_mouse_laid_of(2));   /* but the gyroscope aims their own ship, steered too */
    gyro_on = 0, gyro_turn[0] = 0, hos_joycon_mouse_player(2, still, 0);
    CHECK(!hos_joycon_mouse_laid_of(2));
    gyro_on = 1, gyro_turn[0] = 5, flies = 1;   /* player 1 flies: their gyroscope lays nothing down, the mouse does */
    read_moved(0, 0, 1);
    CHECK(!hos_joycon_mouse_laid());
    read_moved(20, 0, 0);
    CHECK(hos_joycon_mouse_laid());
    gyro_on = 0, gyro_turn[0] = 0, flies = 0;

    as_a_mouse();
    CHECK(!hos_mouse_off());
    aiming = 0;   /* Mouse aiming off: no sensor, and the mouse never captured */
    CHECK(hos_mouse_off() && !hos_joycon_mouse_laid() && told(right, 16) == 0 && out()[0].attributes == 0);
    gyro_on = 1, gyro_turn[0] = 1;   /* the gyroscope aims without it, and the mouse does nothing */
    read_moved(50, 0, 1);
    CHECK(hos_mouse_off() && hos_joycon_mouse_laid() && told(right, 1) == 1 && out()[0].dx == COUNTS_PER_DEGREE);
    return fails != 0;
}
