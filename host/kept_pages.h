/* (longshot) Pages the game gives back that Windows will not decommit (after <windows.h> and hos.h).
   MEM_DECOMMIT is refused for a whole range when a Direct3D 12 heap opened in place holds any page of it
   (docs/d3d12.md section 5). The rest of the range may be decommitted already, or only reserved, and a memset over
   all of it faults there. So each run of pages with one state is taken alone: one nothing holds is decommitted after
   all, one that is held is zeroed in place and marked written (hos_guest_fill), as it would read once decommitted and
   taken again, and one with no pages behind it already reads so. */
#ifndef LONGSHOT_KEPT_PAGES_H
#define LONGSHOT_KEPT_PAGES_H

typedef struct {
    uint64_t zeroed;    /* bytes held by a heap, zeroed in place */
    uint64_t left;      /* committed bytes that could be neither decommitted nor written: they keep what they held */
} HosKeptPages;

/* The whole pages [lo, hi) of the guest window, after MEM_DECOMMIT was refused for them together. */
static HosKeptPages hos_kept_pages_zero(uint64_t lo, uint64_t hi) {
    HosKeptPages r = {0, 0};
    for (uint64_t at = lo; at < hi;) {
        MEMORY_BASIC_INFORMATION m;
        if (!VirtualQuery(GP(at), &m, sizeof m)) {
            r.left += hi - at;
            break;
        }
        const uint64_t run = (uint64_t)((const uint8_t *)m.BaseAddress + m.RegionSize - (const uint8_t *)GP(at));
        const uint64_t n = run && run < hi - at ? run : hi - at;
        if (m.State == MEM_COMMIT && !VirtualFree(GP(at), (SIZE_T)n, MEM_DECOMMIT)) {
            if ((m.Protect & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE)) && !(m.Protect & PAGE_GUARD)) {
                hos_guest_fill(at, 0, n);
                r.zeroed += n;
            } else {
                r.left += n;
            }
        }
        at += n;
    }
    return r;
}

#endif
