/* host/prompts.c with a mod's own copy of the textures or the layouts, from the file the game opens to what is written
   where it loaded it: textures_over (looked over by one thread at a time, its table whole, then drawn on at the next look),
   prepare_prompt and build_layouts_for (made once, from the mod's, and looked for as the mod's; a mod's own font known from the start, and
   whether the face can change during play) and
   live_layouts (a change written where the mod's archive has the layouts). What each calls is a stand-in. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "c_check.h"
#include "cut/prompts_run_type.inc"
 GamePromptsRun;
typedef GamePromptsRun Run;
#include "cut/prompts_layout_type.inc"
} Layout;
enum { MAX_PATH = 260, BINDS = 4, PART_TEXTURES = 0, PART_LAYOUTS, PART_FONT, PARTS };
#define FONT_PATH "font"
#define TEXTURES_ROMFS "textures"
#define LAYOUTS_ROMFS "layouts"
typedef struct { const void *page; int face; int bindings[BINDS]; } GuideStart;

static int held;   /* (the lock: taken and let go, never twice) */
typedef int SRWLOCK;
typedef long LONG;
#define SRWLOCK_INIT 0
static void AcquireSRWLockExclusive(SRWLOCK *l) { (void)l; CHECK(!held); held = 1; }
static void ReleaseSRWLockExclusive(SRWLOCK *l) { (void)l; CHECK(held); held = 0; }

static const int game_tex, game_lay, mod_lay;   /* (the bases) */
static const void *tex_base, *lay_base, *lay_src, *startup_guide;
static char lay_mod[MAX_PATH];
static int lay_font_ours = 1, lay_rows_part, served_face[PARTS], no_base, mod_font, unmade;
static int lay_fixed = -1;
static uint32_t lay_theirs;
static uint64_t lay_n;
static uint8_t lay_head[32], lay_tail[64];
static size_t lay_tail_n;
static Layout lay_start;

static void hos_log(const char *fmt, ...) { (void)fmt; }
static uint32_t rd32le(const uint8_t *p) { return p[0] | p[1] << 8 | p[2] << 16 | (uint32_t)p[3] << 24; }
static int setup(char *dir, size_t n, int *face) { snprintf(dir, n, "data/"); *face = 2; return 1; }
static void hos_prompts_current_binds(int face, int *bind) { for (int b = 0; b < BINDS; b++) bind[b] = 10 * face + b; }
static int started, start_bind;
static void live_start(int face, const int *bind) { started = face, start_bind = bind[1]; }
static int game_base(const char *dir, const char *name, const char *rel, const void **base) {
    (void)dir;
    const int tex = !strcmp(name, "Common.bntx");
    if (tex) CHECK(held && !strcmp(rel, TEXTURES_ROMFS));
    *base = tex ? &game_tex : &game_lay;
    return !no_base;
}
static void mod_path(char out[MAX_PATH], const char *mod) { snprintf(out, MAX_PATH, "%s", mod); }

/* ---- the textures ---- */
static uint32_t table_end;   /* (the mod's file: where its pixels start, and how long it is) */
static size_t file_n = 40u << 20, looked;
static int reads, known = 1;
static size_t hos_zs_head(const char *path, uint8_t *head, size_t cap) {
    CHECK(held && !strcmp(path, "mod.bntx.zs"));
    reads++;
    const size_t n = file_n < cap ? file_n : cap;
    memset(head, 0, n);
    if (n >= 0x38)
        for (int i = 0; i < 4; i++) head[0x30 + i] = (uint8_t)(table_end >> 8 * i);
    return n;
}
static int game_prompts_textures_over(const void *base, const uint8_t *head, size_t n) {
    CHECK(held && base == &game_tex && head);
    looked = n;
    return known;
}

/* ---- the layouts ---- */
static int runs_font = -1, runs_fixed;   /* (what layout_runs was asked with) */
static const char *served;
static int layout_runs(const char *dir, int face, const int *bind, Layout *o) {
    (void)dir, (void)bind;
    static const uint8_t ink[4] = {1, 2, 3, 4};
    memset(o, 0, sizeof *o);
    o->runs = calloc(2, sizeof *o->runs);
    o->n = 2, o->rows = face, o->theirs = 5;
    o->runs[0] = (Run){.off = 100, .data = ink, .len = 4}, o->runs[1] = (Run){.off = 200, .data = ink, .len = 4};
    runs_font = lay_font_ours, runs_fixed = lay_fixed;
    return 1;
}
static void layout_free(Layout *o) { free(o->runs); }
static int made_dir(char *made, size_t n) { snprintf(made, n, "made/"); return 1; }
static int hos_mods_file(const char *rel, char *out, size_t n) { (void)out, (void)n; return mod_font && !strcmp(rel, FONT_PATH); }
/* (the mod's archive has them 1000 on, the second not the game's) */
static size_t game_prompts_runs_move(const void *base, Run *runs, size_t n) {
    if (base != &mod_lay) return n;
    CHECK(n == 2);
    runs[0].off += 1000;
    return 1;
}
static const void *mod_layouts(const char *out, const char *keypath, const char *keep, uint64_t h, Run *runs, size_t *n) {
    (void)h;
    CHECK(!strcmp(out, "made/Common.mod.blarc.zs") && !strcmp(keypath, "made/Common.mod.blarc.key") &&
          !strcmp(keep, "made/Common.mod.blarc.base"));
    if (unmade) return NULL;
    *n = game_prompts_runs_move(&mod_lay, runs, *n);
    served = "the mod's";
    return &mod_lay;
}
static int hos_prompts_write_patched(const char *rel, const void *base, const char *out, const char *keypath, uint64_t h, Run *runs,
                                     size_t n) {
    (void)rel, (void)out, (void)keypath, (void)h, (void)runs, (void)n;
    CHECK(base == &game_lay);
    served = "the game's";
    return 1;
}
static void exclude_guide(const void *guide, int layout, Run *runs, size_t *n) { (void)guide, (void)layout, (void)runs, (void)n; }
static int append_guide(const void *page, int layout, Run **runs, size_t *n, uint64_t *h) {
    (void)page, (void)layout, (void)runs, (void)n, (void)h;
    return 1;
}
static int in_runs(uint64_t a, uint64_t n, const Run *runs, size_t nruns) { (void)a, (void)n, (void)runs, (void)nruns; return 0; }
static int game_prompts_base_at(const void *base, uint64_t off, uint8_t *to, size_t n) {
    (void)off;
    memset(to, base == &mod_lay ? 'M' : 'G', n);
    return 1;
}
static uint64_t game_prompts_base_size(const void *base) { return base == &mod_lay ? 9000 : 8000; }
static size_t read_layout_tail(const void *base, const Run *runs, size_t n, uint8_t *tail) {
    (void)runs, (void)n, (void)tail;
    return base == &mod_lay ? sizeof lay_tail : 0;
}
static void part_served(int p, int face, const int *bind) { (void)bind; served_face[p] = face; }

static int gone;
static uint32_t wrote[4];
static size_t nwrote;
static uint64_t game_prompts_layouts_at(void) { return 0x1000; }
static const void *hos_guest_range(uint64_t a, uint64_t n) {
    (void)a, (void)n;
    static uint8_t there[32];
    memcpy(there, lay_head, sizeof there);
    return there;
}
static void game_prompts_layouts_gone(void) { gone++; }
static int game_prompts_layouts_write(const Run *runs, size_t n, size_t *written, size_t *back, size_t *outside) {
    *written = n, *back = *outside = 0;
    for (nwrote = 0; nwrote < n; nwrote++) wrote[nwrote] = runs[nwrote].off;
    return 1;
}
static volatile LONG romfs_state[3];
static LONG InterlockedCompareExchange(volatile LONG *p, LONG v, LONG expected) { LONG old = *p; if (old == expected) *p = v; return old; }
static void InterlockedExchange(volatile LONG *p, LONG v) { *p = v; }
static void Sleep(int ms) { (void)ms; CHECK(!"a wait with one thread"); exit(1); }
static int built[3], build_fails;
static int build_one(int which, char *out, size_t cap) { built[which]++; snprintf(out, cap, "file%d", which); return !build_fails; }
static int build(char *out, size_t cap) { return build_one(0, out, cap); }
static int build_textures(char *out, size_t cap) { return build_one(1, out, cap); }
static int build_layouts(char *out, size_t cap) { return build_one(2, out, cap); }
#include "cut/prompts_own_files.inc"

int main(void) {
    /* (the textures: the table in the first MB, read once; what the game shows now is drawn in at the next look) */
    table_end = 0xB0000, served_face[PART_TEXTURES] = 2;
    textures_over("mod.bntx.zs");
    CHECK(!held && reads == 1 && looked == 1u << 20);
    CHECK(served_face[PART_TEXTURES] == -1 && started == 2 && start_bind == 21);
    /* (a longer table, whole: a mod with many pictures more; one longer than any is not followed) */
    table_end = 3u << 20, reads = 0;
    textures_over("mod.bntx.zs");
    CHECK(reads == 2 && looked == (3u << 20) + 16);
    table_end = 0x7fffffff, reads = 0;
    textures_over("mod.bntx.zs");
    CHECK(reads == 1 && looked == 1u << 20);
    file_n = 20;
    textures_over("mod.bntx.zs");
    CHECK(looked == 20);
    started = known = 0;
    textures_over("mod.bntx.zs");
    CHECK(!started && !held);
    no_base = 1, reads = 0;
    textures_over("mod.bntx.zs");
    textures_over("mod.bntx.zs");
    CHECK(!reads && !held);
    no_base = 0;

    /* (the layouts, the game's own) */
    char out[MAX_PATH];
    const int bind[BINDS] = {0};
    CHECK(build_layouts_for(out, sizeof out, NULL) && !strcmp(out, "made/Common.blarc.zs") && !strcmp(served, "the game's"));
    CHECK(lay_src == &game_lay && lay_n == 8000 && lay_head[0] == 'G' && runs_font == 1);
    CHECK(live_layouts("", 2, bind) && nwrote == 2 && wrote[0] == 100 && wrote[1] == 200);
    layout_free(&lay_start);
    /* (the face stays with the startup Guide alone: without it a sheet that shows follows a new one) */
    CHECK(runs_fixed == 0);
    const GuideStart guide = {.face = 2};
    CHECK(build_layouts_for(out, sizeof out, &guide) && runs_fixed == 1 && !strcmp(out, "made/Common.guide.blarc.zs"));
    layout_free(&lay_start);
    CHECK(build_layouts_for(out, sizeof out, NULL) && runs_fixed == 0);
    layout_free(&lay_start);
    /* (a mod's: made from it, looked for by its bytes, and written where it has them) */
    snprintf(lay_mod, sizeof lay_mod, "mod.blarc.zs");
    mod_font = 1;
    CHECK(build_layouts_for(out, sizeof out, NULL) && !strcmp(out, "made/Common.mod.blarc.zs") && !strcmp(served, "the mod's"));
    CHECK(lay_src == &mod_lay && lay_n == 9000 && lay_head[0] == 'M' && lay_tail_n == sizeof lay_tail && lay_start.n == 1 && lay_start.runs[0].off == 1100);
    CHECK(served_face[PART_LAYOUTS] == 2 && lay_theirs == 5);
    CHECK(runs_font == 0);
    CHECK(live_layouts("", 2, bind) && nwrote == 1 && wrote[0] == 1100 && !gone);
    layout_free(&lay_start);
    /* (the file asked for is made once, the layouts of the mod's file named; without one, of the game's) */
    lay_mod[0] = 0;
    CHECK(prepare_prompt(1, out, NULL) && !strcmp(out, "file1") && !lay_mod[0]);
    CHECK(prepare_prompt(2, out, "their.blarc.zs") && !strcmp(out, "file2") && !strcmp(lay_mod, "their.blarc.zs"));
    CHECK(prepare_prompt(2, out, "other.blarc.zs") && built[2] == 1 && !strcmp(lay_mod, "their.blarc.zs"));
    build_fails = 1;
    CHECK(!prepare_prompt(0, out, NULL) && !prepare_prompt(0, out, NULL) && built[0] == 1);
    /* (none made of it: the mod's own is served) */
    unmade = 1;
    CHECK(!build_layouts_for(out, sizeof out, NULL));
    return LS_DONE();
}
