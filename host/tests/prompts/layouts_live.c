/* host/prompts.c hos_prompts_live: with the layouts found and the textures and font a mod's, a new face or binding still
   rewrites the layouts, and so does an Ocarina note row's (the hint's spacing, hint_shift), not a movement key's; the
   start-up Guide holds every part back.

   With the textures a mod's own (none of ours in the file), the pictures are drawn in once the game loaded them, for the
   face and the controls it shows then, though its layouts and font are not found (yet), and again each time they are
   loaded; a note found to be the mod's own has the layouts written again (the shapes round it are the mod's). */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define MAX_PATH 260
typedef long LONG;
/* (the controls: a button's, then a movement key, then a note row, as host/prompts_parts.h lays them out) */
enum { PART_TEXTURES, PART_LAYOUTS, PART_FONT, PARTS, BUTTON_BINDS = 4, NOTE_ROW_PAD = 5, NOTE_ROW_KEY = 10, BINDS = 15 };
enum { HOS_PROMPTS_LIVE_TEXTURES = 1, HOS_PROMPTS_LIVE_LAYOUTS = 2, HOS_PROMPTS_LIVE_TEXTS = 4, HOS_PROMPTS_LIVE_ALL = 7 };
static struct { uint32_t found; } tex;
static uint64_t layout_at;
static uint64_t game_prompts_layouts_at(void) { return layout_at; }
static uint64_t game_prompts_font_at(void) { return 0; }
static int game_in_play_moves_hints(void) { return 0; }
static int pool_there;
static uint32_t pools;
static int game_prompts_textures_found(uint32_t *found) { if (found) *found = pools; return pool_there; }
static uint32_t notes_theirs;
__attribute__((unused)) static uint32_t game_prompts_notes_theirs(void) { return notes_theirs; }
__attribute__((unused)) static uint32_t lay_theirs;
static void game_prompts_now(int face, const int *bind) { (void)face; (void)bind; }
static uint64_t lay_n;
static volatile LONG romfs_state[3] = {3, 3, 2};
static const void *startup_guide;
static int live_face_now, live_bind_now[BINDS], part_face[PARTS], part_bind[PARTS][BINDS];
static int served_face[PARTS], served_bind[PARTS][BINDS];
static int chosen_face = 1, written_face = -1, chosen_binding, written_binding = -1, chosen_move, chosen_row = -1, layout_writes;
static LONG InterlockedCompareExchange(volatile LONG *p, LONG v, LONG expected) { LONG old = *p; if (old == expected) *p = v; return old; }
static LONG InterlockedExchange(volatile LONG *p, LONG v) { LONG old = *p; *p = v; return old; }
static int64_t hos_now_ns(void) { static int64_t now; return now += 200000000; }
static void find_layouts(void) {}
static int binds_face = -1;   /* (the face the controls were asked for) */
static void hos_prompts_current_binds(int face, int *bind) {
    binds_face = face;
    memset(bind, 0, BINDS * sizeof *bind);
    for (int r = 0; r < 5; r++) bind[NOTE_ROW_PAD + r] = -1;
    bind[0] = chosen_binding, bind[BUTTON_BINDS] = chosen_move, bind[NOTE_ROW_PAD] = chosen_row;
}
static int live_face(void) { return chosen_face; }
static int setup(char *dir, size_t n, int *start) { (void)dir; (void)n; (void)start; return 1; }
static void texture_bin(const char *dir, int face) { (void)dir; (void)face; }
static int drawn, drawn_face = -1, drawn_binding = -1;
static void live_textures(const char *dir, int face, const int *bind) { (void)dir; drawn++, drawn_face = face, drawn_binding = bind[0]; }
static int font_live, lay_rows_part;   /* (the font as served; the hint spaced for the buttons) */
static void live_layouts(const char *dir, int face, const int *bind) {
    (void)dir; written_face = face; written_binding = bind[0]; layout_writes++;
}
static int live_font(const char *dir, int face, const int *bind) { (void)dir; (void)face; (void)bind; return 1; }
static int pictures(void) { return 0; }   /* (a game with a font and layouts) */
static int game_pictures_found(void) { return 0; }
static void live_pictures(void) {}
#include "cut/prompts_live.inc"
int main(void) {
    layout_at = 0x10000; /* found, search closed; textures and font supplied by a mod */
    if (hos_prompts_live_parts() != HOS_PROMPTS_LIVE_ALL) return 1;
    hos_prompts_live();
    if (written_face != 1 || part_face[PART_LAYOUTS] != 1) return 1;
    chosen_face = 2;
    hos_prompts_live();
    if (written_face != 2 || part_face[PART_LAYOUTS] != 2) return 1;
    if (binds_face != 2) return puts("the controls are the face's before"), 1;
    const int writes = layout_writes;
    chosen_move = 0x49;   /* (a movement key: the font's alone) */
    hos_prompts_live();
    if (layout_writes != writes) return puts("a movement key rewrote the layouts"), 1;
    chosen_row = 11;   /* (an Ocarina note row set: the hint spaced for its input) */
    hos_prompts_live();
    if (layout_writes != writes + 1) return puts("a note row left the layouts as they were"), 1;
    startup_guide = &layout_at;
    if (hos_prompts_live_parts() != 0) return 1;
    chosen_binding = 3;
    hos_prompts_live();
    if (written_face != 2 || written_binding != 3) return 1;
    /* (a mod's own textures; the layouts and the font served, not found yet) */
    startup_guide = NULL, layout_at = 0;
    romfs_state[0] = romfs_state[2] = 2, romfs_state[1] = 3;
    lay_n = 1;
    live_face_now = 1, live_bind_now[0] = 7, chosen_face = 2, drawn = 0;
    served_face[PART_TEXTURES] = part_face[PART_TEXTURES] = -1;
    hos_prompts_live();
    if (drawn) return puts("a mod's own textures drawn on before the game loaded them"), 1;
    pool_there = 1, pools = 1;
    const int before = layout_writes;
    hos_prompts_live();
    if (drawn != 1) return puts("a mod's own textures: our buttons are not drawn in them"), 1;
    if (drawn_face != 1 || drawn_binding != 7) return puts("a mod's own textures: drawn for another face or controls than shown"), 1;
    if (layout_writes != before) return puts("the layouts written before they were found"), 1;
    hos_prompts_live();
    if (drawn != 1) return puts("a mod's own textures drawn on again with nothing changed"), 1;
    pools = 2;   /* (loaded again: the mod's file is there) */
    hos_prompts_live();
    if (drawn != 2) return puts("a mod's own textures loaded again: our buttons are not drawn in them"), 1;
    layout_at = 0x10000, romfs_state[0] = 3;   /* (the rest found: all follow the face chosen) */
    hos_prompts_live();
    if (drawn_face != 2 || written_face != 2) return puts("a mod's own textures: a new face is not drawn"), 1;
    const int settled = layout_writes;
    notes_theirs = 1u << 3;
    hos_prompts_live();
    hos_prompts_live();
    if (layout_writes != settled + 1) return puts("a note of the mod's own: the layouts are not written again, once"), 1;
    puts("ok");
    return 0;
}
