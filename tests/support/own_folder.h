/* A folder of this run's own for a C check's files, in the one its ARGS name: a check's must-fail variants run at the same
   time, and one that shares its files with another can fail on what that one wrote, not on its cut. (C++ checks: check.h's
   TempDir.) */
#pragma once
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <direct.h>
#include <process.h>
#define LS_MKDIR(p) _mkdir(p)
#define LS_RMDIR(p) _rmdir(p)
#define LS_PID() _getpid()
#define LS_OWN_MAX 200   /* (its files' names fit after it in Windows' 260) */
#else
#include <sys/stat.h>
#include <unistd.h>
#define LS_MKDIR(p) mkdir(p, 0777)
#define LS_RMDIR(p) rmdir(p)
#define LS_PID() getpid()
#define LS_OWN_MAX 1024
#endif
static char ls_own[LS_OWN_MAX];
/* A new folder in `in`, never one that is there: a run that stopped leaves its own, and a later process can have the same
   number. The check ends here, failed, when none can be made. own_folder_gone() takes it away once its files are removed. */
static inline const char *own_folder(const char *in) {
    for (int i = 0; i < 1000; i++) {
        const int n = snprintf(ls_own, sizeof ls_own, "%s/%ld-%d", in, (long)LS_PID(), i);
        errno = ENAMETOOLONG;
        if (n < 0 || n >= (int)sizeof ls_own) break;
        if (!LS_MKDIR(ls_own)) return ls_own;
        if (errno != EEXIST) break;
    }
    fprintf(stderr, "FAIL own_folder: %s: %s\n", ls_own, strerror(errno));
    exit(1);
}
static inline int own_folder_gone(void) { return !LS_RMDIR(ls_own); }
