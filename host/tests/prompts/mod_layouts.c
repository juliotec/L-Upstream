/* host/prompts.c mod_layouts (cut) with host/prompts_cache.c's own key: a mod's own layouts with ours put in, made once:
   a start with the mod's file and the controls as at the last unpacks nothing and writes nothing; another file of the
   mod's, other controls, a file gone from cache/prompts/ and a stop half way are made again; what cannot be read or
   written, and a file with nothing of ours, leave the mod's as it is. argv[1]: where to make a folder for the files. */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include "c_check.h"
#include "host/prompts_parts.h"
#include "own_folder.h"
static FILE *held;   /* (the key open elsewhere: Windows does not delete it then) */
#ifndef _WIN32
DWORD GetFileAttributesA(LPCSTR p) { return access(p, F_OK) ? INVALID_FILE_ATTRIBUTES : 0; }
BOOL DeleteFileA(LPCSTR p) { return !held && unlink(p) == 0; }
#define CreateDirectoryA(p, a) (mkdir(p, 0777) == 0)
#define RemoveDirectoryA(p) (rmdir(p) == 0)
BOOL MoveFileExA(LPCSTR a, LPCSTR b, DWORD flags) { (void)flags; return rename(a, b) == 0; }
#endif

static char lay_mod[MAX_PATH], out[MAX_PATH], keypath[MAX_PATH], keep[MAX_PATH];
static const void *lay_base = &lay_base;
static int unpacked, found, written, freed, foreign, unreadable, full;
static uint64_t kept_key;   /* (what the game side kept: found once more for another file) */
static int moved_base, none_base;

void hos_log(const char *fmt, ...) { (void)fmt; }
int game_prompts_patch(const char *rel, const void *base, const GamePromptsRun *runs, size_t n, const char *to) {
    (void)rel, (void)base, (void)runs, (void)n, (void)to;
    return 0;
}
static void mod_path(char to[MAX_PATH], const char *mod) { snprintf(to, MAX_PATH, "%s", mod); }
static uint64_t fnv(uint64_t h, const void *p, size_t n) {
    for (size_t i = 0; i < n; i++) h = (h ^ ((const uint8_t *)p)[i]) * 0x100000001b3ull;
    return h;
}
static uint8_t *read_all(const char *path, const char *magic, long *n) {
    (void)magic;
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    uint8_t *b = calloc(1, 64);
    *n = (long)fread(b, 1, 64, f);
    fclose(f);
    return b;
}
static uint8_t *hos_zs_decode(const uint8_t *z, size_t zn, size_t *n, size_t limit) {   /* (stored as it is) */
    (void)limit;
    if (unreadable) return NULL;
    unpacked++;
    uint8_t *b = malloc(64);
    memcpy(b, z, zn);
    *n = zn;
    return b;
}
static int hos_zs_keep(const char *path, const uint8_t *data, size_t n) {
    if (full) return 0;
    written++;
    FILE *f = fopen(path, "wb");
    if (!f) return 0;
    fwrite(data, 1, n, f);
    return fclose(f) == 0;
}
static size_t kept_size;   /* (the length of the file the places kept are of) */
uint64_t game_prompts_base_size(const void *base) { return base == &moved_base ? kept_size : 0; }
const void *game_prompts_layouts_over(const void *base, const uint8_t *file, size_t n, const char *to, uint64_t key) {
    if (base != lay_base || strcmp(to, keep)) abort();
    if (file) found += n > 0, kept_key = key, kept_size = n;
    else if (kept_key != key) return NULL;
    return foreign ? &none_base : &moved_base;
}
/* (the mod's archive has ours 4 bytes on; the run at 40 is over a layout of the mod's) */
size_t game_prompts_runs_move(const void *base, GamePromptsRun *runs, size_t n) {
    if (base != &moved_base) abort();
    size_t kept = 0;
    for (size_t i = 0; i < n; i++)
        if (runs[i].off != 40) runs[kept] = runs[i], runs[kept++].off += 4;
    return kept;
}
void game_prompts_base_free(const void *base) { freed += base == &moved_base || base == &none_base; }
#include "cut/prompts_mod_layouts.inc"

static void put(const char *text) {
    FILE *f = fopen(lay_mod, "wb");
    fputs(text, f);
    fclose(f);
}
/* one start on the controls h: what it did ("unpacked found written"), and the file served; NULL the mod's own */
static int start(uint64_t h, const char *did, const char *served, const char *what) {
    static const uint8_t ink[2] = {'#', '#'};
    Run runs[2] = {{.off = 2, .idx = 0, .data = ink, .len = 2}, {.off = 40, .idx = 1, .data = ink, .len = 2}};
    size_t n = 2;
    unpacked = found = written = 0;
    const void *base = mod_layouts(out, keypath, keep, h, runs, &n);
    char now[32], got[65] = "";
    snprintf(now, sizeof now, "%d %d %d", unpacked, found, written);
    if (strcmp(now, did)) return printf("%s: did %s, not %s\n", what, now, did), 0;
    if (!base != !served) return printf("%s: %s\n", what, base ? "served" : "not served"), 0;
    if (!served) return 1;
    if (n != 1 || runs[0].off != 6) return printf("%s: the runs are not where the mod's file has them\n", what), 0;
    FILE *f = fopen(out, "rb");
    if (f) fread(got, 1, 64, f), fclose(f);
    if (strcmp(got, served)) return printf("%s: %s, not %s\n", what, got, served), 0;
    return 1;
}

int main(int argc, char **argv) {
    CHECK(argc == 2);
    const char *folder = own_folder(argv[1]);
    snprintf(lay_mod, sizeof lay_mod, "%s/mod.blarc.zs", folder);
    snprintf(out, sizeof out, "%s/Common.mod.blarc.zs", folder);
    snprintf(keypath, sizeof keypath, "%s/Common.mod.blarc.key", folder);
    snprintf(keep, sizeof keep, "%s/Common.mod.blarc.base", folder);
    remove(out), remove(keypath);
    put("a mod's own layouts");
    CHECK(start(1, "1 1 1", "a mod'##own layouts", "the first start"));
    CHECK(start(1, "0 0 0", "a mod'##own layouts", "the next start"));
    CHECK(start(2, "1 0 1", "a mod'##own layouts", "other controls"));
    put("a mod's new layouts");
    CHECK(start(2, "1 1 1", "a mod'##new layouts", "another file of the mod's"));
    CHECK(start(2, "0 0 0", "a mod'##new layouts", "the next start with it"));
    remove(out);
    CHECK(start(2, "1 0 1", "a mod'##new layouts", "the file gone"));
    /* (the disk full: the mod's own, and what is there from before is not taken for this start's, nor for the last's) */
    full = 1;
    CHECK(start(3, "1 0 0", NULL, "a full disk") && freed == 1);
    full = 0;
    CHECK(start(2, "1 0 1", "a mod'##new layouts", "after a full disk"));
    /* (the places kept are of a file of another length, by chance under this one's hash: not used) */
    kept_size = 5;
    CHECK(start(3, "1 1 1", "a mod'##new layouts", "places of another file") && freed == 2);
    /* (a key that cannot be taken away, here a folder with something in it: the file it stands for is not written over) */
    char inside[MAX_PATH + 8];
    snprintf(inside, sizeof inside, "%s/file", keypath);
    remove(keypath);
    CHECK(CreateDirectoryA(keypath, NULL));
    FILE *f = fopen(inside, "wb");
    CHECK(f && !fclose(f));
    CHECK(start(2, "1 0 0", NULL, "a key that stays") && freed == 3);
    remove(inside);
    CHECK(RemoveDirectoryA(keypath));
    /* (the same with another file of the mod's: its places are kept now, the key and the file written are the last one's.
       The next start, on the same controls, makes the file again) */
    CHECK(start(2, "1 0 1", "a mod'##new layouts", "the key away"));
    put("a mod's next layouts");
    CHECK((held = fopen(keypath, "r")) != NULL);
    CHECK(start(2, "1 1 0", NULL, "a key that stays, another file") && freed == 4);
    if (held) fclose(held), held = NULL;
    CHECK(start(2, "1 0 1", "a mod'##next layouts", "the start after a key that stayed"));
    /* (the mod's own, as it is) */
    put("an odd file, of none");
    unreadable = 1;
    CHECK(start(2, "0 0 0", NULL, "a file that is no archive"));
    unreadable = 0, foreign = 1;
    CHECK(start(2, "1 1 0", NULL, "a file with nothing of ours") && freed == 5);
    CHECK(start(2, "0 0 0", NULL, "the next start with it") && freed == 6);
    remove(lay_mod);
    CHECK(start(2, "0 0 0", NULL, "no file") && freed == 6);
    remove(out), remove(keypath);
    CHECK(own_folder_gone());
    return LS_DONE();
}
