/* What the SDK's C library asks of a path's mount before it opens it (host/nn_fs.c IsPathMounted, GetPathLengthMax and its
   kin): a mounted path is mounted and may be as long as nn::fs lets one be, another is not. host_path stands in: "rom:" is
   the one mount. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define HOS_FS_PATH 1024
typedef struct { uint64_t x[32]; } Ctx;
#define ARG(n) (c->x[n])
#define RET(v) (c->x[0] = (uint64_t)(v))
#define GP(a) ((void *)(uintptr_t)(a))
#define G64(a) (*(uint64_t *)GP(a))
#define HLE(n) static void n(Ctx *c)
static const char *gstr(uint64_t a) { return a ? (const char *)GP(a) : ""; }
static int host_path(const char *guest, char *out, size_t cap, int *writable) {
    (void)writable;
    if (strncmp(guest, "rom:/", 5)) return 0;
    return snprintf(out, cap, "/host/%s", guest + 5) > 0;
}
#include "cut/fs_path_mounted.inc"

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL:%d %s\n", __LINE__, #x); return 1; } } while (0)
static uint64_t ask(void (*f)(Ctx *), const void *a, const void *b, const void *d) {
    Ctx c = {{(uintptr_t)a, (uintptr_t)b, (uintptr_t)d}};
    f(&c);
    return c.x[0];
}
int main(void) {
    const char *there = "rom:/Sound/bank.bin", *none = "save:/progress.sav";
    CHECK(ask(_ZN2nn2fs13IsPathMountedEPKc, there, NULL, NULL) == 1);
    CHECK(ask(_ZN2nn2fs13IsPathMountedEPKc, none, NULL, NULL) == 0);
    CHECK(ask(_ZN2nn2fs13IsPathMountedEPKc, NULL, NULL, NULL) == 0);
    void (*const longest[])(Ctx *) = {_ZN2nn2fs16GetPathLengthMaxEPmPKc, _ZN2nn2fs21GetEntryNameLengthMaxEPmPKc};
    for (int i = 0; i < 2; i++) {
        uint64_t n = 7;
        CHECK(ask(longest[i], &n, none, NULL) == R_NOT_MOUNTED && n == 7);
        CHECK(ask(longest[i], &n, there, NULL) == 0 && n == 0x300);
    }
    void (*const utf16[])(Ctx *) = {_ZN2nn2fs21GetUtf16PathLengthMaxEPbPmPKc, _ZN2nn2fs26GetUtf16EntryNameLengthMaxEPbPmPKc};
    for (int i = 0; i < 2; i++) {
        uint8_t limited[2] = {1, 0x5a};
        uint64_t n = 7;
        CHECK(ask(utf16[i], limited, &n, none) == R_NOT_MOUNTED && limited[0] == 1 && n == 7);
        CHECK(ask(utf16[i], limited, &n, there) == 0 && !limited[0] && limited[1] == 0x5a && !n);   /* (one byte: a bool) */
    }
    puts("ok");
    return 0;
}
