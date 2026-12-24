/* (longshot, issues 3951 and 4018) Linux: the two counts that say whether the game waited for memory. Read by the slow stretches
   and cpu.csv (host/pc_state.c, once a second) and by the renderer's slow-frame log (gpu/vk/vk_replay.cpp log_slow_frame_memory, once a
   frame while RX_VK_SLOW_LOG is on). C and C++, any thread; elsewhere nothing is known.

   hard: the kernel's major page faults, of every thread of the game: memory read back from the swap (zram, swap in RAM, too),
   or code and files from the disk.
   stall_us: /proc/pressure/memory's "some" total, every program's: tasks held up by reclaim or compaction, or by reading back
   memory that was in use not long before. It is not one thread's wait: the kernel averages the processors, each weighted by how
   long it was busy, so one thread stalled while others work shows as a part of its wait. And memory read back that was not in
   recent use is a hard fault and no stall. So the two are read together: either one high says yes, only both near 0 say no. */
#ifndef HOS_LINUX_PAGING_H
#define HOS_LINUX_PAGING_H
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef __linux__
#include <sys/resource.h>
#endif

/* Totals since the process (the faults) or the PC (the stall) started; -1: not known */
typedef struct LinuxPaging {
    int64_t faults, hard;   /* the game's page faults: all of them, those that waited for the disk or the swap */
    int64_t stall_us;
} LinuxPaging;

/* The "some" line's total in "some avg10=0.00 avg60=0.00 avg300=0.00 total=123\nfull ... total=45\n"; -1: there is none */
static inline int64_t linux_paging_stall(const char *text) {
    if (strncmp(text, "some ", 5)) return -1;
    const char *total = strstr(text, " total="), *end = strchr(text, '\n');
    return total && (!end || total < end) ? (int64_t)strtoll(total + 7, NULL, 10) : -1;
}

static inline LinuxPaging linux_paging_read(void) {
    LinuxPaging p = {-1, -1, -1};
#ifdef __linux__
    struct rusage u;
    if (!getrusage(RUSAGE_SELF, &u)) p.faults = (int64_t)u.ru_minflt + u.ru_majflt, p.hard = u.ru_majflt;
    FILE *f = fopen("/proc/pressure/memory", "re");   /* (not there, or its read refused: a kernel without the count) */
    if (f) {
        char text[256];
        text[fread(text, 1, sizeof text - 1, f)] = 0;
        fclose(f);
        p.stall_us = linux_paging_stall(text);
    }
#endif
    return p;
}
#endif
