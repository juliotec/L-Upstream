// Windows slow-frame memory & fault forensics (RX_VK_SLOW_LOG; host/windows_paging.h + vk_replay.cpp log_slow_frame_memory,
// cut, on a fixture clock and fake Windows counters): zero cost when unset, GetPerformanceInfo only on logged slow frames,
// wrap-safe 32-bit PageFaultCount delta, 800-line cap (>= 500 ms still logged), accurate soft+hard label, distinct prefix.
#include "self_run.h"

#include "std_all.h"
#include "windows_paging.h"
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int64_t clock_ns, presents;
static int clock_reads, fault_reads, mem_reads;
static WindowsPaging next_faults = {0, 1};
static int next_mem_ok = 1;
static uint64_t next_avail_phys = 0, next_avail_commit = 0;
static std::vector<std::string> logs;

namespace std { namespace chrono {
struct fixture_clock {
    using duration = nanoseconds;
    using time_point = std::chrono::time_point<fixture_clock, duration>;
    static time_point now() { ++clock_reads; return time_point(duration(clock_ns)); }
};
}}

static WindowsPaging fake_read_faults() { ++fault_reads; return next_faults; }
static int fake_read_memory(uint64_t* avail_phys, uint64_t* avail_commit) {
    ++mem_reads;
    if (!next_mem_ok) return 0;
    *avail_phys = next_avail_phys;
    *avail_commit = next_avail_commit;
    return 1;
}
static void logf(const char* format, ...) {
    char line[2048]; va_list args; va_start(args, format); vsnprintf(line, sizeof line, format, args); va_end(args);
    logs.emplace_back(line);
}

#define steady_clock fixture_clock
#define windows_paging_read_faults fake_read_faults
#define windows_paging_read_memory fake_read_memory
#ifdef __linux__
#define LS_SAVED_LINUX 1
#undef __linux__
#endif
#ifndef _WIN32
#define LS_FAKE_WIN32 1
#define _WIN32 1
#endif
#include "cut/slow_frame_memory_win.inc"
#ifdef LS_FAKE_WIN32
#undef _WIN32
#undef LS_FAKE_WIN32
#endif
#ifdef LS_SAVED_LINUX
#define __linux__ 1
#undef LS_SAVED_LINUX
#endif
#undef windows_paging_read_memory
#undef windows_paging_read_faults
#undef steady_clock

static void step(int64_t elapsed_ns, WindowsPaging faults, int mem_ok = 1,
                 uint64_t avail_phys = 1024ull << 20, uint64_t avail_commit = 2048ull << 20) {
    clock_ns += elapsed_ns;
    next_faults = faults;
    next_mem_ok = mem_ok;
    next_avail_phys = avail_phys;
    next_avail_commit = avail_commit;
    ++presents;
    log_slow_frame_memory();
}

static int run_case(const char* c) {
    if (!strcmp(c, "disabled")) {
        step(7000000000LL, {123, 1});
        return logs.empty() && !clock_reads && !fault_reads && !mem_reads ? 0 : 1;
    }
    if (!strcmp(c, "cap")) {
        next_faults = {0, 1};
        log_slow_frame_memory();   // baseline at t=0
        for (int i = 0; i < 800; ++i) step(40000000, {(uint32_t)(i + 1), 1});
        if (logs.size() != 800 || mem_reads != 800) return 1;
        step(40000000, {900, 1});   // suppressed (< 500 ms past 800 lines): no GetPerformanceInfo call
        if (logs.size() != 800 || mem_reads != 800) return 2;
        step(500000000, {950, 1});  // >= 500 ms still logs past 800 lines
        if (logs.size() != 801 || mem_reads != 801) return 3;
        return logs[800].find("50 total page faults (soft + hard)") != std::string::npos ? 0 : 4;
    }
    if (!strcmp(c, "unknown")) {
        next_faults = {100, 1};
        log_slow_frame_memory();   // baseline at t=0
        step(10000000, {100, 1});
        step(40000000, {0, 0}, 0);  // both fault and memory read failed
        if (logs.size() != 1) return 1;
        if (logs[0].find("page faults not known") == std::string::npos) return 2;
        if (logs[0].find("memory available not known") == std::string::npos) return 3;
        step(40000000, {150, 1}, 1);  // previous sample was unknown: must not report bogus delta 150
        if (logs.size() != 2) return 4;
        return logs[1].find("page faults not known") != std::string::npos ? 0 : 5;
    }
    // "wrap": first call sets baseline near UINT32_MAX, fast frame skips GetPerformanceInfo, slow frame wraps cleanly
    next_faults = {0xFFFFFFF0u, 1};
    log_slow_frame_memory();
    if (mem_reads != 0 || !logs.empty()) return 1;
    step(10000000, {0xFFFFFFFCu, 1});  // fast frame: no GetPerformanceInfo call, advances baseline
    if (mem_reads != 0 || !logs.empty()) return 2;
    step(40000000, {0x0000002Cu, 1}, 1, 3072ull << 20, 4096ull << 20);  // delta = 0x30 = 48 across wrap
    if (logs.size() != 1 || mem_reads != 1) return 3;
    const std::string& l = logs[0];
    if (l.rfind("vk: memory in the slow frame at present ", 0) != 0) return 4;
    if (l.rfind("vk: the PC's memory:", 0) == 0) return 5;
    if (l.find("48 total page faults (soft + hard)") == std::string::npos) return 6;
    if (l.find("waited for the disk or the swap") != std::string::npos) return 7;
    if (l.find("3072 MB available, 4096 MB of commit left") == std::string::npos) return 8;
    return 0;
}

TEST_CASE("windows_paging_fault_delta wraps cleanly at 32 bits") {
    CHECK(windows_paging_fault_delta(0x00000020u, 0xFFFFFFF0u) == 48u);
    CHECK(windows_paging_fault_delta(0u, 0xFFFFFFFFu) == 1u);
    CHECK(windows_paging_fault_delta(100u, 100u) == 0u);
    CHECK(windows_paging_fault_delta(250u, 100u) == 150u);
}

TEST_CASE("windows_paging_commit_headroom computes system commit headroom safely") {
    CHECK(windows_paging_commit_headroom(1000u, 400u, 4096u) == 600ull * 4096ull);
    CHECK(windows_paging_commit_headroom(500u, 500u, 4096u) == 0u);
    CHECK(windows_paging_commit_headroom(500u, 600u, 4096u) == 0u);
    CHECK(windows_paging_commit_headroom(1000u, 400u, 0u) == 0u);
    CHECK(windows_paging_commit_headroom(UINT64_MAX, 0u, 4096u) == UINT64_MAX);
}

#if defined(_WIN32)
TEST_CASE("windows_paging_read_memory queries system-wide commit headroom on Windows") {
    uint64_t avail_phys = 0, avail_commit = 0;
    CHECK(windows_paging_read_memory(&avail_phys, &avail_commit) == 1);
    CHECK(avail_phys > 0);
}
#endif

TEST_CASE("windows_paging_format_slow_frame labels soft+hard faults and stays distinct from crash parser prefix") {
    char buf[256];
    windows_paging_format_slow_frame(buf, sizeof buf, 42, 65.4, 1, 128, 1, 2048ull << 20, 4096ull << 20);
    const std::string s(buf);
    CHECK(s == "vk: memory in the slow frame at present 42: 65.4 ms; 128 total page faults (soft + hard); 2048 MB available, 4096 MB of commit left");
    CHECK(s.find("waited for the disk or the swap") == std::string::npos);
    CHECK(s.rfind("vk: the PC's memory:", 0) != 0);
}

TEST_CASE("RX_VK_SLOW_LOG Windows memory branch is off unset, wraps faults, skips fast memory queries, and caps at 800") {
    for (const char* c : {"wrap", "disabled", "cap", "unknown"}) {
        ScopedEnv e("RX_VK_SLOW_LOG", strcmp(c, "disabled") ? "35" : nullptr);
        CAPTURE(c);
        CHECK(run_self(c).status == 0);
    }
}

LS_SELF_MAIN(run_case)
