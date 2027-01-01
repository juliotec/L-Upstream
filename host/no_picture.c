/* A game that shows nothing says so: 30 s into the game with no picture presented, one line in the log with what each of its
   threads waits in, for whoever finds a black window. The builder puts the line in a game's compatibility-last-play.txt too
   (builder/crates/build-driver/src/lacks.rs reads it by its first words). */
#include "hos.h"
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include "no_picture.h"

#define NO_PICTURE_AFTER_S 30
int64_t hos_presents(void);   /* (nn_vi.c) */

typedef struct { char what[64][112]; int times[64], n; } Waits;

static void add_wait(void *to, const char *name, int runs, const uint64_t *calls, int n) {
    Waits *w = (Waits *)to;
    char call[80] = "", line[112];
    for (int i = 0; i < n && !call[0]; i++) called_name(calls[i], call, sizeof call);
    snprintf(line, sizeof line, "%.24s: %s", name, runs ? "running" : call[0] ? call : "a wait with no name");
    int i = 0;
    while (i < w->n && strcmp(w->what[i], line)) i++;
    if (i == 64) return;
    if (i == w->n) memcpy(w->what[w->n++], line, sizeof line);
    w->times[i]++;
}

static DWORD WINAPI watch(void *p) {
    (void)p;
    Sleep(NO_PICTURE_AFTER_S * 1000);
    if (hos_presents()) return 0;
    Waits *w = (Waits *)calloc(1, sizeof *w);
    if (!w) return 0;
    hos_thread_waits(add_wait, w);
    char line[2000];
    int n = 0;
    for (int i = 0; i < w->n && n < (int)sizeof line - 128; i++) {
        n += snprintf(line + n, sizeof line - (size_t)n, "%s%s", i ? "; " : "", w->what[i]);
        if (w->times[i] > 1) n += snprintf(line + n, sizeof line - (size_t)n, " (%d of them)", w->times[i]);
    }
    hos_log("no picture after %d s. Its threads are in: %s", NO_PICTURE_AFTER_S, n ? line : "none has started");
    hos_log_flush();
    free(w);
    return 0;
}

void hos_no_picture_watch(void) {
    HANDLE h = CreateThread(NULL, 0, watch, NULL, 0, NULL);
    if (h) CloseHandle(h);
}
