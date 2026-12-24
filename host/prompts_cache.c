/* (longshot) The button prompts' patched files in cache/prompts/ (host/prompts.c build_textures, build_layouts): the game's
   file with the runs written over it, written again only when what chose the runs changed, the last good one kept when a
   write fails. host/tests/prompts/cache_errors.cpp compiles this file. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>   /* (linux: host/posix's) */
#include "prompts_parts.h"

static int run_cmp(const void *a, const void *b) {
    const Run *x = (const Run *)a, *y = (const Run *)b;
    return x->off != y->off ? (x->off < y->off ? -1 : 1) : (x->idx > y->idx) - (x->idx < y->idx);
}

int hos_prompts_key_is(const char *keypath, const char *out, uint64_t h) {
    char keyline[32] = "", want[32];
    FILE *f = fopen(keypath, "r");
    if (f) {
        if (!fgets(keyline, sizeof keyline, f)) keyline[0] = 0;
        fclose(f);
    }
    snprintf(want, sizeof want, "%016llx", (unsigned long long)h);
    return !strcmp(keyline, want) && GetFileAttributesA(out) != INVALID_FILE_ATTRIBUTES;
}
void hos_prompts_key_set(const char *keypath, uint64_t h) {
    FILE *f = fopen(keypath, "w");
    if (!f) return;
    fprintf(f, "%016llx", (unsigned long long)h);
    fclose(f);
}

/* out: the game's file (rel in the RomFS; base: what the build kept of it) with the runs written over it (a later one over
   an earlier where they meet), as raw zstd blocks; written again only when its key (keypath: the hash h of what chose the
   runs) changed. Written beside it first (out.tmp), and moved over it with the key removed until then: a failed write
   leaves the last good file and its key, a stop between the steps leaves no key (written again at the next start) */
int hos_prompts_write_patched(const char *rel, const void *base, const char *out, const char *keypath, uint64_t h,
                              Run *runs, size_t nruns) {
    qsort(runs, nruns, sizeof *runs, run_cmp);
    int ok = hos_prompts_key_is(keypath, out, h);
    if (!ok) {   /* the game's file as it streams out of the RomFS, the chosen runs written over it, out as raw zstd blocks */
        char tmp[MAX_PATH + 8];
        snprintf(tmp, sizeof tmp, "%s.tmp", out);
        ok = game_prompts_patch(rel, base, runs, nruns, tmp);
        if (!ok) hos_log("prompts: %s did not stream as the build kept it: the game's own", rel);
        ok = ok && (GetFileAttributesA(keypath) == INVALID_FILE_ATTRIBUTES || DeleteFileA(keypath)) &&
             MoveFileExA(tmp, out, MOVEFILE_REPLACE_EXISTING);
        if (!ok) DeleteFileA(tmp);
        if (ok) hos_prompts_key_set(keypath, h);
    }
    return ok;
}
