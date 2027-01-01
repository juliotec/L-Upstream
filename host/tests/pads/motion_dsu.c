/* motion_dsu (host/pad_sdl.c): the Gyro server's string by the setting and Motion controls, and a builder pad's sensors
   read again each poll, so a DSU server that starts or stops mid-game is taken up and let go. */
#include <assert.h>
#include <stdint.h>
#include <string.h>

#define MAX_PADS 2
#define HOS_SDL_SENSOR_ACCEL 1
#define HOS_SDL_SENSOR_GYRO 2
static struct {
    void *gc;
    int motion, motion_on, motion_enabled;
    int64_t motion_retry_ns;
    uint32_t source, serial;
    int has_bias;
} pads[MAX_PADS];
static uint32_t pads_opened = 2, source;
static uint32_t game_builder_pad_motion_source(void *pad) { (void)pad; return source; }
static struct { int gyro_server; char gyro_server_address[64]; } settings;
#define HOS_SETTING(field, otherwise) (settings.field)
static int remote, sensors;
static const char *sent;
static int game_builder_pads_remote(void) { return remote; }
static void game_builder_dsu(const char *server) { sent = server; }
static int hos_sdl_pad_has_sensor(void *pad, int type) { (void)pad, (void)type; return sensors; }

#include "cut/pads_motion_dsu.inc"

int main(void) {
    int pad;
    pads[0].gc = &pad;
    strcpy(settings.gyro_server_address, "192.168.1.20");

    settings.gyro_server = 1;
    motion_dsu(1);
    assert(!sent);   /* (not the builder's pads: nothing asked) */

    remote = 1;
    motion_dsu(1);
    assert(!strcmp(sent, "auto"));
    settings.gyro_server = 2;
    motion_dsu(1);
    assert(!strcmp(sent, "192.168.1.20"));
    motion_dsu(0);
    assert(!strcmp(sent, ""));
    settings.gyro_server = 0;
    motion_dsu(1);
    assert(!strcmp(sent, ""));

    sensors = 1;   /* (a server's data has come) */
    pads[0].motion_retry_ns = 5;
    motion_dsu(1);
    assert(pads[0].motion == 1 && !pads[0].motion_retry_ns && !pads[1].motion);
    pads[0].motion_on = 1, pads[0].motion_enabled = 3;
    motion_dsu(1);
    assert(pads[0].motion_on == 1 && pads[0].motion_enabled == 3);   /* (unchanged: left as it is) */
    sensors = 0;   /* (and gone) */
    motion_dsu(1);
    assert(!pads[0].motion && !pads[0].motion_on && !pads[0].motion_enabled);

    /* (another source of motion: the filter starts over, as for another pad, with no bias learned from the last) */
    pads[0].serial = 1, pads[0].has_bias = 1;
    motion_dsu(1);
    assert(pads[0].serial == 1 && pads[0].has_bias);   /* (the same one: kept) */
    source = 7;
    motion_dsu(1);
    assert(pads[0].serial == 3 && !pads[0].has_bias);
    pads[0].has_bias = 1;
    motion_dsu(1);
    assert(pads[0].serial == 3 && pads[0].has_bias);
    motion_dsu(0);
    source = 0;
    assert(pads[0].serial == 3 && pads[0].has_bias);   /* (Motion controls off: nothing read, nothing changed) */
    motion_dsu(1);
    assert(pads[0].serial == 4 && !pads[0].has_bias);   /* (and back to its own sensors) */
    assert(!pads[1].serial);
    return 0;
}
