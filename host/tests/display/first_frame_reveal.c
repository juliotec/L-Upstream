/* A launcher's start on Linux and macOS makes the game's window hidden, and the first frame has it shown. That frame goes on
   to the renderer only once SDL has shown the window (#3808, #3409): a Wayland compositor closes the connection of a game that
   presents before the window's first configure, or the present never comes back. The window thread's turns run in the
   stand-in wait. */
#include <setjmp.h>
#include <stdarg.h>
#include <string.h>
#include "c_check.h"
typedef void *HANDLE;
typedef unsigned DWORD;
enum { FALSE, TRUE, WAIT_OBJECT_0 = 0, WAIT_TIMEOUT = 258, HOS_LOG_WARN = 1 };
/* (what a source whose first frame does not wait leaves unused: it must fail by the checks below, not by a warning) */
#define MAYBE __attribute__((unused)) static
static int token, event_set, turns, late, show_ok = 1, shown, shows, waits, readies, fullscreens, exit_code = -1;
static void *window = &token;
static int warnings;
static char said[512];
static jmp_buf ended;
static void hos_log(const char *s, ...) { va_list a; va_start(a, s); vsnprintf(said, sizeof said, s, a); va_end(a); }
MAYBE void hos_log_at(int level, const char *s, ...) {
    CHECK(level == HOS_LOG_WARN);
    warnings++;
    va_list a;
    va_start(a, s);
    vsnprintf(said, sizeof said, s, a);
    va_end(a);
}
static void hos_log_flush(void) {}
void hos_crash_clean_end(void) {}
static void ExitProcess(unsigned code) { exit_code = (int)code; longjmp(ended, 1); }
static const char *hos_sdl_error(void) { return "stub"; }
static int hos_monitor_start_fullscreen(void) { return 1; }
static void set_fullscreen(int on) { CHECK(on && shown); fullscreens++; }
static void launcher_game_ready(void) { CHECK(shown); readies++; }
static void gm_mouse_init(void) {}
static void pointer_update(int moved, int wheel) { (void)moved, (void)wheel; }
MAYBE HANDLE CreateEventA(void *attr, int manual, int initial, const char *name) {
    (void)attr, (void)name;
    CHECK(manual && !initial);
    return &event_set;
}
MAYBE void SetEvent(HANDLE h) {
    CHECK(h == &event_set && shown);   /* (set before that, it would let the first frame go too early) */
    event_set = 1;
}
static void turn(void);
MAYBE DWORD WaitForSingleObject(HANDLE h, DWORD ms) {
    CHECK(h == &event_set && ms > 0 && ms <= 10000);   /* (each wait ends, so that the log says what the game waits for) */
    if (++waits <= late) return WAIT_TIMEOUT;
    for (int i = 0; i < turns && !event_set; i++) turn();
    return event_set ? WAIT_OBJECT_0 : WAIT_TIMEOUT;
}
#include "cut/ffr_first_frame.inc"
static int hos_sdl_show_window(void *w) {
    CHECK(w == window);
    shows++;
    return shown = show_ok;
}
static void turn(void) {
#include "cut/ffr_turn.inc"
}
static void start(const int managed) {
    said[0] = 0, shown = !managed, event_set = warnings = shows = waits = readies = fullscreens = 0;
#include "cut/ffr_start.inc"
    turn();
    CHECK(!shows && !readies);   /* (hidden till the first frame) */
}
static int first_frame_ended_game(void) {
    if (setjmp(ended)) return 1;
    hos_display_first_frame();
    return 0;
}
int main(void) {
    /* without the launcher the window is up already: nothing to show or wait for */
    start(0);
    hos_display_first_frame();
    CHECK(!shows && !waits);

    /* the launcher's: the first frame goes on once the window is shown, and those after it at once */
    start(1), turns = 2;
    hos_display_first_frame();
    CHECK(shown);
    CHECK(shows == 1 && fullscreens == 1 && readies == 1);
    hos_display_first_frame();
    CHECK(shows == 1 && waits == 1 && !warnings);

    /* a compositor that answers late: the first frame is still held, however long it takes, and the log says so */
    start(1), late = 3;
    hos_display_first_frame();
    CHECK(shown && shows == 1 && readies == 1);
    CHECK(waits == 4 && warnings == 3);
    late = 0;

    /* SDL refuses to show it: the game ends, and its first frame never goes on */
    start(1), turns = 1, show_ok = 0;
    CHECK(first_frame_ended_game() && exit_code == 1 && !readies);
    return LS_DONE();
}
