/* Windows startup (host/display.c display_main and WM_DPICHANGED): the game window starts on the primary monitor's
   work area, sizes for that monitor's DPI without letting an oversized resize re-enter WM_DPICHANGED to switch to a
   secondary monitor's DPI, and centres within rcWork with per-axis clamping; missing or empty monitor info falls back
   to CW_USEDEFAULT, a failed GetWindowRect skips the final move, and post-startup WM_DPICHANGED remains active across
   repeated cross-DPI moves. */
#include <setjmp.h>
#include <stdint.h>
#include <string.h>
#include "c_check.h"

typedef void *HWND;
typedef void *HINSTANCE;
typedef void *HMONITOR;
typedef unsigned int UINT;
typedef unsigned long DWORD;
typedef long LONG;
typedef int BOOL;
typedef uintptr_t WPARAM;
typedef intptr_t LPARAM;
typedef intptr_t LRESULT;
typedef struct { LONG x, y; } POINT;
typedef struct { LONG left, top, right, bottom; } RECT;
typedef struct { DWORD cbSize; RECT rcMonitor, rcWork; DWORD dwFlags; } MONITORINFO;
typedef struct { HINSTANCE hInstance; } WNDCLASSA;

#define FALSE 0
#define TRUE 1
#define LOWORD(v) ((UINT)((WPARAM)(v) & 0xFFFFU))
#define WM_NCDESTROY 0x0082U
#define WM_DPICHANGED 0x02E0U
#define WS_OVERLAPPEDWINDOW 0x00CF0000UL
#define CW_USEDEFAULT ((int)0x80000000U)
#define MONITOR_DEFAULTTOPRIMARY 1UL
#define SWP_NOSIZE 0x0001U
#define SWP_NOMOVE 0x0002U
#define SWP_NOZORDER 0x0004U
#define SWP_NOACTIVATE 0x0010U
#define SWP_SHOWWINDOW 0x0040U
#define HOS_GAME_TITLE "Longshot"

typedef struct {
    RECT monitor;
    RECT work;
    UINT dpi;
    int primary;
} MockMonitor;

static MockMonitor mons[4];
static int mon_count;
static int monitor_info_ok = 1;
static int window_rect_ok = 1;
static int default_x, default_y;
static LONG frame_l, frame_t, frame_r, frame_b;

static HWND hwnd;
static RECT win_rect;
static UINT win_dpi;
static UINT icon_dpi;
static int fullscreen, startup_sizing;
static int icon_calls, swp_calls, dpi_changes, pointer_updates, in_dpi_handler;
static UINT last_swp_flags;
static int create_x, create_y, create_w, create_h;
static jmp_buf failed_jmp;
static int start_failed;

static BOOL SetWindowPos(HWND w, HWND after, int x, int y, int cx, int cy, UINT flags);

static int monitor_for_rect(RECT r) {
    long long best_area = -1;
    int best = -1, primary = 0;
    for (int i = 0; i < mon_count; i++) {
        if (mons[i].primary) primary = i;
        LONG l = r.left > mons[i].monitor.left ? r.left : mons[i].monitor.left;
        LONG t = r.top > mons[i].monitor.top ? r.top : mons[i].monitor.top;
        LONG ri = r.right < mons[i].monitor.right ? r.right : mons[i].monitor.right;
        LONG b = r.bottom < mons[i].monitor.bottom ? r.bottom : mons[i].monitor.bottom;
        if (ri > l && b > t) {
            long long area = (long long)(ri - l) * (long long)(b - t);
            if (area > best_area) {
                best_area = area;
                best = i;
            }
        }
    }
    return best >= 0 ? best : primary;
}

static BOOL AdjustWindowRect(RECT *r, DWORD style, BOOL menu) {
    CHECK(style == WS_OVERLAPPEDWINDOW && menu == FALSE);
    r->left -= frame_l;
    r->top -= frame_t;
    r->right += frame_r;
    r->bottom += frame_b;
    return TRUE;
}

static HMONITOR MonitorFromPoint(POINT pt, DWORD flags) {
    for (int i = 0; i < mon_count; i++) {
        if (pt.x >= mons[i].monitor.left && pt.x < mons[i].monitor.right &&
            pt.y >= mons[i].monitor.top && pt.y < mons[i].monitor.bottom)
            return (HMONITOR)(mons + i);
    }
    if (flags == MONITOR_DEFAULTTOPRIMARY) {
        for (int i = 0; i < mon_count; i++)
            if (mons[i].primary) return (HMONITOR)(mons + i);
    }
    return NULL;
}

static BOOL GetMonitorInfoA(HMONITOR mon, MONITORINFO *mi) {
    if (!monitor_info_ok || !mon || !mi || mi->cbSize != sizeof *mi) return FALSE;
    const MockMonitor *m = (const MockMonitor *)mon;
    mi->rcMonitor = m->monitor;
    mi->rcWork = m->work;
    mi->dwFlags = m->primary ? 1UL : 0UL;
    return TRUE;
}

static HWND CreateWindowA(const char *cls, const char *title, DWORD style, int x, int y, int w, int h,
                          HWND parent, void *menu, HINSTANCE inst, void *param) {
    (void)cls; (void)title; (void)parent; (void)menu; (void)inst; (void)param;
    CHECK(style == WS_OVERLAPPEDWINDOW);
    create_x = x, create_y = y, create_w = w, create_h = h;
    int px = (x == CW_USEDEFAULT) ? default_x : x;
    int py = (y == CW_USEDEFAULT) ? default_y : y;
    win_rect = (RECT){px, py, px + w, py + h};
    win_dpi = mons[monitor_for_rect(win_rect)].dpi;
    return (HWND)1;
}

static void display_start_failed(const char *op) {
    (void)op;
    start_failed = 1;
    longjmp(failed_jmp, 1);
}

static UINT window_dpi(HWND w) {
    CHECK(w == (HWND)1);
    return win_dpi;
}

static void set_window_icons(HWND w, UINT dpi) {
    CHECK(w == (HWND)1);
    icon_dpi = dpi;
    icon_calls++;
}

static void pointer_update(HWND w, int a, int b) {
    CHECK(w == (HWND)1 && a == 0 && b == 0);
    pointer_updates++;
}

static BOOL GetWindowRect(HWND w, RECT *r) {
    CHECK(w == (HWND)1);
    if (!window_rect_ok) return FALSE;
    *r = win_rect;
    return TRUE;
}

static LRESULT run_dpi_changed_cut(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
#include "cut/window_center_dpi.inc"
    }
    return -1;
}

static LRESULT dispatch_dpi_changed(HWND w, UINT new_dpi, const RECT *suggested) {
    const int prev_in_dpi = in_dpi_handler;
    in_dpi_handler = 1;
    const LRESULT res = run_dpi_changed_cut(w, WM_DPICHANGED,
                                            (WPARAM)new_dpi | ((WPARAM)new_dpi << 16),
                                            (LPARAM)(uintptr_t)suggested);
    in_dpi_handler = prev_in_dpi;
    return res;
}

static BOOL SetWindowPos(HWND w, HWND after, int x, int y, int cx, int cy, UINT flags) {
    CHECK(w == (HWND)1 && after == NULL);
    CHECK((flags & SWP_SHOWWINDOW) == 0);
    CHECK((flags & (SWP_NOZORDER | SWP_NOACTIVATE)) == (SWP_NOZORDER | SWP_NOACTIVATE));
    swp_calls++;
    last_swp_flags = flags;
    LONG cur_w = win_rect.right - win_rect.left;
    LONG cur_h = win_rect.bottom - win_rect.top;
    if (!(flags & SWP_NOMOVE)) {
        win_rect.left = x;
        win_rect.top = y;
    }
    if (!(flags & SWP_NOSIZE)) {
        cur_w = cx;
        cur_h = cy;
    }
    win_rect.right = win_rect.left + cur_w;
    win_rect.bottom = win_rect.top + cur_h;
    if (!in_dpi_handler) {
        const int mon_idx = monitor_for_rect(win_rect);
        const UINT next_dpi = mons[mon_idx].dpi;
        if (next_dpi != win_dpi) {
            /* Model Windows synchronously sending WM_DPICHANGED with a suggested rect scaled to the target monitor's
               DPI (changing both position and size) when a move/resize crosses onto a different-DPI monitor. */
            const UINT old_dpi = win_dpi;
            const LONG client_w = cur_w - (frame_l + frame_r);
            const LONG client_h = cur_h - (frame_t + frame_b);
            const LONG new_w = (LONG)((long long)client_w * next_dpi / old_dpi) + frame_l + frame_r;
            const LONG new_h = (LONG)((long long)client_h * next_dpi / old_dpi) + frame_t + frame_b;
            const RECT suggested = {
                mons[mon_idx].monitor.left + 13,
                mons[mon_idx].monitor.top + 17,
                mons[mon_idx].monitor.left + 13 + new_w,
                mons[mon_idx].monitor.top + 17 + new_h,
            };
            dpi_changes++;
            win_dpi = next_dpi;
            CHECK(dispatch_dpi_changed(w, next_dpi, &suggested) == 0);
        }
    }
    return TRUE;
}

static void reset_run(void) {
    hwnd = NULL;
    memset(&win_rect, 0, sizeof win_rect);
    win_dpi = icon_dpi = 0;
    fullscreen = startup_sizing = 0;
    icon_calls = swp_calls = dpi_changes = pointer_updates = in_dpi_handler = start_failed = 0;
    last_swp_flags = 0;
    create_x = create_y = create_w = create_h = 0;
    monitor_info_ok = 1;
    window_rect_ok = 1;
    frame_l = frame_t = frame_r = frame_b = 0;
    default_x = 120, default_y = 90;
}

static void run_start(int win_w, int win_h) {
    (void)MonitorFromPoint; (void)GetMonitorInfoA; (void)GetWindowRect;
    WNDCLASSA wc = {(HINSTANCE)1};
    if (!setjmp(failed_jmp)) {
#include "cut/window_center_start.inc"
    }
}

static int rect_is(LONG l, LONG t, LONG r, LONG b) {
    return win_rect.left == l && win_rect.top == t && win_rect.right == r && win_rect.bottom == b;
}

int main(void) {
    /* 1a. Mixed-DPI dual monitor (fits primary): CW_USEDEFAULT lands on a 100% left secondary, while the primary is
       150% (144 DPI). Startup creates at the primary work area origin, sizes at 144 DPI (2582x1496), and centres at
       (629, 302) with no cross-DPI WM_DPICHANGED or SWP_SHOWWINDOW. */
    reset_run();
    mon_count = 2;
    mons[0] = (MockMonitor){{-1920, 0, 0, 1080}, {-1920, 0, 0, 1040}, 96, 0};
    mons[1] = (MockMonitor){{0, 0, 3840, 2160}, {0, 0, 3840, 2100}, 144, 1};
    default_x = -1800, default_y = 100;
    frame_l = 11, frame_r = 11, frame_t = 45, frame_b = 11;
    run_start(1707, 960);
    CHECK(create_x == 0 && create_y == 0);
    CHECK(!start_failed && !startup_sizing && !in_dpi_handler && icon_calls == 1 && icon_dpi == 144 && dpi_changes == 0);
    CHECK(rect_is(629, 302, 3211, 1798));
    CHECK(last_swp_flags == (SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE));

    /* 1b. Standard 96 DPI single monitor: centres without needing the dpi != 96 resize branch. */
    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 0, 1920, 1040}, 96, 1};
    frame_l = 8, frame_r = 8, frame_t = 31, frame_b = 8;
    run_start(1280, 720);
    CHECK(create_x == 0 && create_y == 0);
    CHECK(!start_failed && !startup_sizing && icon_dpi == 96 && swp_calls == 1 && dpi_changes == 0);
    CHECK(rect_is(312, 140, 1608, 899));
    CHECK(last_swp_flags == (SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE));

    /* 1c. Mixed-DPI dual monitor (oversized): 1920x1080 primary at 150% (144 DPI) with a 3840x2160 secondary at 100%
       (96 DPI) immediately to its right and HOS_WINDOW_SIZE=2560x1440. The restored 3862x2216 frame overlaps more of
       the secondary and triggers WM_DPICHANGED; startup_sizing keeps the primary-scaled dimensions and 144-DPI icons. */
    reset_run();
    mon_count = 2;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 0, 1920, 1040}, 144, 1};
    mons[1] = (MockMonitor){{1920, 0, 5760, 2160}, {1920, 0, 5760, 2120}, 96, 0};
    frame_l = 11, frame_r = 11, frame_t = 45, frame_b = 11;
    run_start(2560, 1440);
    CHECK(!start_failed && !startup_sizing && !in_dpi_handler && dpi_changes == 1);
    CHECK(icon_calls == 1 && icon_dpi == 144 && pointer_updates == 0);
    CHECK(rect_is(0, 0, 3862, 2216));
    CHECK(last_swp_flags == (SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE));

    /* 1d. Post-startup consecutive cross-DPI moves (144 -> 96 -> 144) driven purely through outer SetWindowPos:
       both automatic WM_DPICHANGED dispatches update icons, apply the suggested rect, refresh pointer state, and
       restore in_dpi_handler to 0 after each return. */
    reset_run();
    mon_count = 2;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 0, 1920, 1040}, 144, 1};
    mons[1] = (MockMonitor){{1920, 0, 5760, 2160}, {1920, 0, 5760, 2120}, 96, 0};
    frame_l = 11, frame_r = 11, frame_t = 45, frame_b = 11;
    run_start(500, 300);
    CHECK(!start_failed && !startup_sizing && !in_dpi_handler && icon_dpi == 144 && dpi_changes == 0);
    CHECK(rect_is(574, 267, 1346, 773));

    SetWindowPos((HWND)1, NULL, 2200, 100, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    CHECK(!in_dpi_handler && dpi_changes == 1 && icon_calls == 2 && icon_dpi == 96 && pointer_updates == 1);
    CHECK(rect_is(1933, 17, 2455, 373));

    SetWindowPos((HWND)1, NULL, 100, 100, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    CHECK(!in_dpi_handler && dpi_changes == 2 && icon_calls == 3 && icon_dpi == 144 && pointer_updates == 2);
    CHECK(rect_is(13, 17, 785, 523));

    /* 2. Top taskbar (rcWork != rcMonitor) plus single-axis and dual-axis oversize clamping without shrinking. */
    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 40, 1920, 1080}, 96, 1};
    run_start(800, 600);
    CHECK(!start_failed && !startup_sizing && rect_is(560, 260, 1360, 860));

    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 40, 1920, 1080}, 96, 1};
    run_start(2200, 720);
    CHECK(!start_failed && !startup_sizing && rect_is(0, 200, 2200, 920));

    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 40, 1920, 1080}, 96, 1};
    run_start(2200, 1200);
    CHECK(!start_failed && !startup_sizing && rect_is(0, 40, 2200, 1240));

    /* 3a. Negative-coordinate secondary beside primary: primary at (0, 0) is chosen, not the negative secondary. */
    reset_run();
    mon_count = 2;
    mons[0] = (MockMonitor){{-2560, 0, 0, 1440}, {-2560, 0, 0, 1400}, 96, 0};
    mons[1] = (MockMonitor){{0, 0, 1920, 1080}, {0, 0, 1920, 1040}, 96, 1};
    default_x = -2400, default_y = 100;
    run_start(1280, 720);
    CHECK(!start_failed && !startup_sizing && rect_is(320, 160, 1600, 880));

    /* 3b. Synthetic negative work-area origin: signed centring and clamping preserve negative coordinates. */
    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{-1920, -1080, 0, 0}, {-1920, -1040, 0, 0}, 96, 1};
    run_start(800, 600);
    CHECK(!start_failed && !startup_sizing && rect_is(-1360, -820, -560, -220));

    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{-1920, -1080, 0, 0}, {-1920, -1040, 0, 0}, 96, 1};
    run_start(2200, 1200);
    CHECK(!start_failed && !startup_sizing && rect_is(-1920, -1040, 280, 160));

    /* 4a. GetMonitorInfoA failure falls back to CW_USEDEFAULT without moving or failing startup. */
    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 0, 1920, 1040}, 96, 1};
    monitor_info_ok = 0;
    run_start(1280, 720);
    CHECK(!start_failed && !startup_sizing && create_x == CW_USEDEFAULT && create_y == CW_USEDEFAULT && swp_calls == 0);
    CHECK(rect_is(120, 90, 1400, 810));

    /* 4b. Empty/degenerate rcWork also falls back cleanly to CW_USEDEFAULT. */
    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {100, 100, 100, 100}, 96, 1};
    run_start(1280, 720);
    CHECK(!start_failed && !startup_sizing && create_x == CW_USEDEFAULT && create_y == CW_USEDEFAULT && swp_calls == 0);
    CHECK(rect_is(120, 90, 1400, 810));

    /* 4c. GetWindowRect failure skips the final centring move without failing startup. */
    reset_run();
    mon_count = 1;
    mons[0] = (MockMonitor){{0, 0, 1920, 1080}, {0, 0, 1920, 1040}, 96, 1};
    window_rect_ok = 0;
    run_start(1280, 720);
    CHECK(!start_failed && !startup_sizing && swp_calls == 0 && rect_is(0, 0, 1280, 720));

    return LS_DONE();
}
