/* What a crash writes to the log (host/mkw_glue.c report_crash): registers, addresses and frames, never what the game's
   memory holds, because players attach the raw log to a report (CONTRIBUTING.md). Every byte of the guest's memory here is
   FILL, but for a frame chain, and every register points into it: a line that holds FILL holds memory. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#ifndef _WIN32
#include <dlfcn.h>
#include <execinfo.h>
#endif

static int failed;
#define CHECK(x) ((x) ? (void)0 : (void)(failed++, printf("%s:%d: %s\n", __FILE__, __LINE__, #x)))

/* ---- the host around it ---- */
#define HOS_GUEST_SPACE 0x400000ull
#define FILL 0xd7
#define FRAMES 0x300000ull   /* (the frame chain: outside what any register but x29 points to) */
static _Alignas(65536) uint8_t A64_MEM[HOS_GUEST_SPACE];
#define GP(a) ((void *)(A64_MEM + (a)))
#define G64(a) (*(uint64_t *)GP(a))
typedef struct { uint64_t x[32]; } Ctx;
typedef struct { int unused; } HosThread;

static Ctx guest, *guest_now;
static Ctx *hos_ctx(void) { return guest_now; }
static HosThread *hos_self(void) { return NULL; }
static const char *hos_thread_name(HosThread *t) { return (void)t, "fixture-thread"; }

static char logged[65536];
static size_t logged_len;
static void hos_log(const char *fmt, ...) {
    va_list a;
    va_start(a, fmt);
    const int n = vsnprintf(logged + logged_len, sizeof logged - logged_len, fmt, a);
    va_end(a);
    if (n < 0 || (size_t)n + 2 > sizeof logged - logged_len) {
        failed++, printf("the log does not fit\n");
        return;
    }
    logged_len += (size_t)n;
    logged[logged_len++] = '\n';
    logged[logged_len] = 0;
}
static int hos_log_crash_begin(void) { return 1; }
static void hos_log_crash_end(void) {}
void hos_hostcall_crash_stats(void) {}
static void record_exception(EXCEPTION_POINTERS *info) { (void)info; }

#ifdef _WIN32
typedef struct { uint64_t lo, hi; } StackRange;
static StackRange own_stack(void) { return (StackRange){0, 0}; }
static int unwind_step(CONTEXT *ctx, StackRange s) { return (void)ctx, (void)s, 0; }
#else
/* (the shim's calls: the guest's window is committed, and the module is this program) */
SIZE_T VirtualQuery(const void *addr, MEMORY_BASIC_INFORMATION *mbi, SIZE_T size) {
    (void)addr;
    memset(mbi, 0, size);
    mbi->BaseAddress = A64_MEM, mbi->RegionSize = sizeof A64_MEM;
    mbi->State = MEM_COMMIT, mbi->Protect = PAGE_READWRITE;
    return size;
}
BOOL GetModuleHandleExA(DWORD flags, LPCSTR name, HMODULE *out) { return (void)flags, (void)name, *out = NULL, TRUE; }
DWORD GetModuleFileNameA(HMODULE m, LPSTR out, DWORD cap) { return (void)m, (DWORD)snprintf(out, cap, "fixture"); }
#endif

#include "cut/crash_report_lines.inc"

/* ---- the checks ---- */
static void crash(Ctx *c) {
    EXCEPTION_RECORD rec;
    CONTEXT ctx;
    memset(&rec, 0, sizeof rec), memset(&ctx, 0, sizeof ctx);
    rec.ExceptionCode = 0xc0000005, rec.NumberParameters = 2;
    rec.ExceptionInformation[0] = 1, rec.ExceptionInformation[1] = (ULONG_PTR)(uintptr_t)GP(0x1230);
    ctx.Rip = (uint64_t)(uintptr_t)&crash;
    EXCEPTION_POINTERS info = {&rec, &ctx};
    guest_now = c, logged_len = 0, logged[0] = 0;
    CHECK(report_crash(&info) == EXCEPTION_CONTINUE_SEARCH);
}

int main(void) {
    memset(A64_MEM, FILL, sizeof A64_MEM);
    for (int i = 0; i < 31; i++) guest.x[i] = 0x100000 + 0x1000ull * (unsigned)i;
    guest.x[31] = 0x2ff000;
    guest.x[29] = FRAMES, guest.x[30] = 0x80001234;
    G64(FRAMES) = FRAMES + 0x40, G64(FRAMES + 8) = 0x80005678;
    G64(FRAMES + 0x40) = 0, G64(FRAMES + 0x48) = 0x80009abc;

    crash(&guest);
    /* no memory, as words, as bytes or as text */
    static const char raw[] = {(char)FILL, (char)FILL, 0};
    for (char *l = strtok(logged, "\n"); l; l = strtok(NULL, "\n"))
        if (strstr(l, "d7d7d7") || strstr(l, "D7D7D7") || strstr(l, "d7 d7 d7") || strstr(l, raw))
            failed++, printf("the game's memory is in the log: %s\n", l);

    crash(&guest);   /* (again: strtok cut the text up) */
    CHECK(strstr(logged, "CRASH: exception 0xc0000005 (write 0x"));
    CHECK(strstr(logged, "guest 0x1230) at "));
    CHECK(strstr(logged, "CRASH: host backtrace:"));
    CHECK(strstr(logged, "CRASH: thread fixture-thread, sp 0x2ff000\n"));
    CHECK(strstr(logged, "CRASH:   x0  0000000000100000  x1  0000000000101000  x2  0000000000102000"));
    CHECK(strstr(logged, "0000000000113000\n"));   /* (x19) */
    CHECK(strstr(logged, "CRASH:   x28 000000000011c000  x29 0000000000300000  x30 0000000080001234"));
    CHECK(strstr(logged, "CRASH: guest backtrace: lr 0x80001234 0x80005678 0x80009abc\n"));

    crash(NULL);   /* (a thread that is not the game's) */
    CHECK(strstr(logged, "CRASH: exception 0xc0000005 (write 0x"));
    CHECK(!strstr(logged, "CRASH:   x0"));
    if (!failed) printf("ok\n");
    return failed ? 1 : 0;
}
