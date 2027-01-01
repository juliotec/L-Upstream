/* (longshot) Windows: the process page-fault and system memory counts for the renderer's slow-frame log
   (gpu/vk/vk_replay.cpp log_slow_frame_memory, once a frame while RX_VK_SLOW_LOG is on). C and C++, any thread;
   elsewhere the readers return unknown while the delta, headroom, and formatter stay testable everywhere.

   K32GetProcessMemoryInfo and K32GetPerformanceInfo are resolved from kernel32.dll to avoid linking psapi.lib
   (matching host/pc_state.c). Using K32GetPerformanceInfo gives system-wide commit headroom
   (CommitLimit - CommitTotal) * PageSize rather than GlobalMemoryStatusEx::ullAvailPageFile (which reflects
   process/job commit limits). PageFaultCount is a 32-bit counter that sums soft faults (demand-zero, copy-on-write,
   standby transitions) and hard disk faults, so callers must label it "total page faults (soft + hard)". */
#ifndef HOS_WINDOWS_PAGING_H
#define HOS_WINDOWS_PAGING_H
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <psapi.h>
#endif

typedef struct WindowsPaging {
    uint32_t page_faults;
    int known;
} WindowsPaging;

static inline uint32_t windows_paging_fault_delta(uint32_t now, uint32_t prev) {
    return (uint32_t)(now - prev);
}

static inline uint64_t windows_paging_commit_headroom(uint64_t commit_limit_pages, uint64_t commit_total_pages,
                                                    uint64_t page_size) {
    if (commit_total_pages >= commit_limit_pages || page_size == 0) return 0;
    const uint64_t free_pages = commit_limit_pages - commit_total_pages;
    return free_pages > UINT64_MAX / page_size ? UINT64_MAX : free_pages * page_size;
}

static inline int windows_paging_format_slow_frame(char *out, size_t out_cap, long long present, double ms,
                                                   int faults_known, uint32_t fault_delta,
                                                   int mem_known, uint64_t avail_phys, uint64_t avail_commit) {
    char faults[64];
    if (faults_known)
        snprintf(faults, sizeof faults, "%u total page faults (soft + hard)", fault_delta);
    else
        snprintf(faults, sizeof faults, "page faults not known");
    if (mem_known)
        return snprintf(out, out_cap,
                        "vk: memory in the slow frame at present %lld: %.1f ms; %s; %llu MB available, %llu MB of commit left",
                        present, ms, faults, (unsigned long long)(avail_phys >> 20), (unsigned long long)(avail_commit >> 20));
    return snprintf(out, out_cap, "vk: memory in the slow frame at present %lld: %.1f ms; %s; memory available not known",
                    present, ms, faults);
}

static inline WindowsPaging windows_paging_read_faults(void) {
    WindowsPaging p = {0, 0};
#if defined(_WIN32)
    typedef struct {   /* PROCESS_MEMORY_COUNTERS_EX layout */
        DWORD cb, PageFaultCount;
        SIZE_T PeakWorkingSetSize, WorkingSetSize, QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage,
            QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage, PagefileUsage, PeakPagefileUsage, PrivateUsage;
    } Counters;
    typedef BOOL(WINAPI *ReadFn)(HANDLE, Counters *, DWORD);
    static ReadFn cached_read = NULL;
    static int looked_up = 0;
    ReadFn read;
    if (__atomic_load_n(&looked_up, __ATOMIC_ACQUIRE)) {
        read = __atomic_load_n(&cached_read, __ATOMIC_ACQUIRE);
    } else {
        HMODULE k32 = GetModuleHandleA("kernel32.dll");
        read = k32 ? (ReadFn)(void *)GetProcAddress(k32, "K32GetProcessMemoryInfo") : NULL;
        __atomic_store_n(&cached_read, read, __ATOMIC_RELEASE);
        __atomic_store_n(&looked_up, 1, __ATOMIC_RELEASE);
    }
    Counters m;
    memset(&m, 0, sizeof m);
    m.cb = sizeof m;
    if (read && read(GetCurrentProcess(), &m, sizeof m)) {
        p.page_faults = (uint32_t)m.PageFaultCount;
        p.known = 1;
    }
#endif
    return p;
}

static inline int windows_paging_read_memory(uint64_t *avail_phys, uint64_t *avail_commit) {
#if defined(_WIN32)
    typedef BOOL(WINAPI *PerfFn)(PPERFORMANCE_INFORMATION, DWORD);
    static PerfFn cached_perf = NULL;
    static int looked_up = 0;
    PerfFn read_perf;
    if (__atomic_load_n(&looked_up, __ATOMIC_ACQUIRE)) {
        read_perf = __atomic_load_n(&cached_perf, __ATOMIC_ACQUIRE);
    } else {
        HMODULE k32 = GetModuleHandleA("kernel32.dll");
        read_perf = k32 ? (PerfFn)(void *)GetProcAddress(k32, "K32GetPerformanceInfo") : NULL;
        __atomic_store_n(&cached_perf, read_perf, __ATOMIC_RELEASE);
        __atomic_store_n(&looked_up, 1, __ATOMIC_RELEASE);
    }
    PERFORMANCE_INFORMATION pi;
    memset(&pi, 0, sizeof pi);
    pi.cb = sizeof pi;
    if (read_perf && read_perf(&pi, sizeof pi)) {
        const uint64_t page_size = (uint64_t)pi.PageSize;
        *avail_phys = windows_paging_commit_headroom((uint64_t)pi.PhysicalAvailable, 0, page_size);
        *avail_commit = windows_paging_commit_headroom((uint64_t)pi.CommitLimit, (uint64_t)pi.CommitTotal, page_size);
        return 1;
    }
#else
    (void)avail_phys;
    (void)avail_commit;
#endif
    return 0;
}
#endif
