/* svc UnmapPhysicalMemory zeroes imported pages in place and marks them written; MapPhysicalMemory (when it maps) and
   SetHeapSize mark the pages mapped again or given back (host/hos_svc.c's cases, cut). */
#include "free_marks.h"
#include <stdarg.h>
#include <string.h>
typedef size_t SIZE_T;
#define MEM_DECOMMIT 0x4000
#define R_OK 0
static int decommits, page_change_active, block_page_change;
static int hos_output_page_change_begin(uint64_t a, uint64_t n) {
    (void)a, (void)n;
    if (page_change_active) abort();
    if (block_page_change) return 0;
    return page_change_active = 1;
}
static void hos_output_page_change_end(void) {
    if (!page_change_active) abort();
    page_change_active = 0;
}
static int given_calls, given_back_arg, given_while_stale;
static uint64_t given_at, given_n;
static void hos_pages_mark_given_back(uint64_t a, uint64_t n, int back) {
    given_calls++, given_at = a, given_n = n, given_back_arg = back, given_while_stale = bytes_are(a, n, 0xAB);
}
static uint64_t hos_heap_size;
int hos_heap_size_fits(uint64_t size) { return size <= 0x10000; }
static int commit_ok = 1;
int hos_commit(uint64_t addr, uint64_t size) { (void)addr, (void)size; return commit_ok; }
static int hos_trace;
static int refuse_decommit, logged;   /* (a Direct3D 12 heap opened over the pages: Windows refuses MEM_DECOMMIT) */
static char said[256];   /* (the last line, formatted) */
void hos_log(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(said, sizeof said, fmt, ap);
    va_end(ap);
    logged++;
}
static unsigned long last_error;   /* (the refusal's reason, as Windows': ERROR_ACCESS_DENIED) */
static unsigned long GetLastError(void) { return last_error; }
/* (pages a heap holds, pages already given back: Windows refuses a decommit of a range that has one of the first) */
#define MEM_COMMIT 0x1000
#define MEM_RESERVE 0x2000
#define PAGE_READONLY 2
#define PAGE_READWRITE 4
#define PAGE_WRITECOPY 8
#define PAGE_EXECUTE_READWRITE 0x40
#define PAGE_GUARD 0x100
typedef struct { void *BaseAddress; SIZE_T RegionSize; unsigned State, Protect; } MEMORY_BASIC_INFORMATION;
enum { FREE_PAGE, HELD, GONE, READ_ONLY };
static uint8_t page_is[WIN_PAGES];
static uint64_t page_of(const void *p) { return (uint64_t)((const uint8_t *)p - win) >> 12; }
static SIZE_T VirtualQuery(const void *p, MEMORY_BASIC_INFORMATION *m, SIZE_T size) {
    const uint64_t at = page_of(p);
    uint64_t end = at + 1;
    /* (as Windows: a region is the pages of one state and protection; a held page looks as any committed one) */
    #define LOOK(q) (page_is[q] == GONE ? GONE : page_is[q] == READ_ONLY ? READ_ONLY : FREE_PAGE)
    while (end < WIN_PAGES && LOOK(end) == LOOK(at)) end++;
    m->BaseAddress = win + (at << 12), m->RegionSize = (SIZE_T)((end - at) << 12);
    m->State = LOOK(at) == GONE ? MEM_RESERVE : MEM_COMMIT;
    m->Protect = LOOK(at) == GONE ? 0 : LOOK(at) == READ_ONLY ? PAGE_READONLY : PAGE_READWRITE;
    return size;
}
static int VirtualFree(void *p, SIZE_T n, int how) {
    (void)how;
    decommits++;
    last_error = 5;
    if (refuse_decommit) return 0;
    for (uint64_t q = page_of(p); q < page_of(p) + (n >> 12); q++) if (page_is[q] == HELD || page_is[q] == READ_ONLY) return 0;
    last_error = 0;
    for (uint64_t q = page_of(p); q < page_of(p) + (n >> 12); q++) page_is[q] = page_is[q] == GONE ? GONE : FREE_PAGE;
    return 1;
}
#include "host/kept_pages.h"
static void svc(Ctx *c, int number) {
    switch (number) {
#include "cut/memory_svc_cases.inc"
    default:
        break;
    }
}
#define SVC(n, x0, x1) (c.x[0] = (x0), c.x[1] = (x1), svc(&c, n), c.x[0])
int main(void) {
    Ctx c = {{0}};
    const uint64_t a = WIN_BASE + 0x40000, n = 0x4000;
    stale(a, n);
    imported_answer = 1;
    CHECK(SVC(0x2D, a, n) == R_OK && decommits == 0 && bytes_are(a, n, 0));
    CHECK(marked_in(a, n) == 4 && marked_in_all() == 4 && !marked_before_write && !not_announced);
    CHECK(given_calls == 1 && given_at == a && given_n == n && given_back_arg == 1 && given_while_stale);

    stale(a, n);
    imported_answer = 0;
    CHECK(SVC(0x2D, a, n) == R_OK && decommits == 1 && bytes_are(a, n, 0xAB) && marked_in_all() == 0);
    CHECK(given_calls == 2 && given_back_arg == 1 && !page_change_active);

    block_page_change = 1;   /* (refused: nothing decommitted, zeroed, marked or given back) */
    CHECK(SVC(0x2D, a, n) == 0xCA01 && decommits == 1 && !page_change_active && bytes_are(a, n, 0xAB) && marked_in_all() == 0);
    block_page_change = 0;
    CHECK(SVC(0x2D, a, 0) == 0xCA01 && decommits == 1 && !page_change_active);
    CHECK(SVC(0x2D, 0x1000, n) == 0xCA01 && decommits == 1 && given_calls == 2);   /* (outside the guest window) */
    CHECK(SVC(0x2D, a + 1, 0xFFF) == 0xCC01);                                     /* (not whole pages, as Horizon) */
    CHECK(SVC(0x2D, a, 0x1800) == 0xCA01);
    CHECK(decommits == 1 && given_calls == 2 && bytes_are(a, n, 0xAB) && !page_change_active);

    /* MapPhysicalMemory: the pages mapped again are the game's; a map that failed maps none */
    commit_ok = 0;
    SVC(0x2C, a, n);
    CHECK(given_calls == 2 && !page_change_active);
    commit_ok = 1;
    CHECK(SVC(0x2C, a, n) == R_OK && given_calls == 3 && given_at == a && given_n == n && given_back_arg == 0);

    /* SetHeapSize: a smaller heap gives its tail back, a larger one maps it again */
    hos_heap_size = 0x8000;
    CHECK(SVC(0x01, 0, 0x2000) == R_OK && hos_heap_size == 0x2000);
    CHECK(given_calls == 4 && given_at == HOS_HEAP_BASE + 0x2000 && given_n == 0x6000 && given_back_arg == 1);
    CHECK(SVC(0x01, 0, 0x5000) == R_OK && hos_heap_size == 0x5000);
    CHECK(given_calls == 5 && given_at == HOS_HEAP_BASE + 0x2000 && given_n == 0x3000 && given_back_arg == 0);

    /* The decommit refused: zeroed in place and marked written, as imported pages, and said in the log */
    stale(a, n);
    refuse_decommit = 1, logged = 0;
    CHECK(SVC(0x2D, a, n) == R_OK && decommits == 3 && logged == 1 && bytes_are(a, n, 0));
    CHECK(strstr(said, "(error 5)") != NULL);   /* (why Windows refused, as hos_mem.c's line says it) */
    CHECK(marked_in(a, n) == 4 && !page_change_active);
    CHECK(given_calls == 6 && given_back_arg == 1 && given_while_stale);   /* (given back before the zeros) */
    refuse_decommit = 0;

    /* A heap holds part of the range and another part is given back already: nothing is written where no page is (on
       Windows that write faults), and only the bytes zeroed are marked */
    const uint64_t first = page_of(GP(a));
    stale(a, n);
    page_is[first] = HELD, page_is[first + 1] = GONE, page_is[first + 2] = GONE, page_is[first + 3] = HELD;
    CHECK(SVC(0x2D, a, n) == R_OK && bytes_are(a, 0x1000, 0) && bytes_are(a + 0x3000, 0x1000, 0));
    CHECK(bytes_are(a + 0x1000, 0x2000, 0xAB) && marked_in(a, n) == 2 && marked_in_all() == 2 && !marked_before_write);

    /* A committed page that takes no write: left, and said however many lines were said before */
    stale(a, n);
    page_is[first + 1] = READ_ONLY, page_is[first + 2] = GONE, logged = 0;
    for (int i = 0; i < 20; i++) CHECK(SVC(0x2D, a, n) == R_OK);
    CHECK(logged == 20 && bytes_are(a, 0x1000, 0) && bytes_are(a + 0x1000, 0x2000, 0xAB) && marked_in(a + 0x1000, 0x2000) == 0);
    memset(page_is, 0, sizeof page_is);
    return 0;
}
