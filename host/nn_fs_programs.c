/* nn::fs's mounts that name which part of a game they want, by a number: a program (0 is the one that runs, the only one here) or an
   add-on content (there is none: nn_fs.c counts them). The program's mount itself is nn_fs.c's. */
#include "hos.h"

#define NO_SUCH_TARGET (2 | 1002 << 9)   /* nn::fs::ResultTargetNotFound */
void imp__ZN2nn2fs22QueryMountRomCacheSizeEPm(Ctx *c);   /* nn_fs.c */
void imp__ZN2nn2fs8MountRomEPKc(Ctx *c);

/* (u64 *size, int program) */
HLE(_ZN2nn2fs22QueryMountRomCacheSizeEPmi) {
    if ((int)ARG(1)) { RET(NO_SUCH_TARGET); return; }
    imp__ZN2nn2fs22QueryMountRomCacheSizeEPm(c);
}
/* (char const *name, int program, void *cache, size_t) */
HLE(_ZN2nn2fs8MountRomEPKciPvm) {
    if ((int)ARG(1)) { RET(NO_SUCH_TARGET); return; }
    imp__ZN2nn2fs8MountRomEPKc(c);
}
HLE(_ZN2nn2fs31QueryMountAddOnContentCacheSizeEPmi) { RET(NO_SUCH_TARGET); }
HLE(_ZN2nn2fs17MountAddOnContentEPKciPvm) { RET(NO_SUCH_TARGET); }
