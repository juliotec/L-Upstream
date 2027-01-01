/* host/prompts.c with a game that draws its buttons from pictures (pictures()): its files are the game side's, served for the
   face and the controls of the start; a change is written while it runs once the game side found one; a mod's own file stays;
   and none of the other parts (a font, layouts, a size table) is looked for. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define MAX_PATH 260
#define SIZES_PATH "system/resource/resourcesizetable."
#define FONT_PATH "font"
#define TEXTURES_PATH "textures"
#define LAYOUTS_PATH "layouts"
typedef long LONG;
enum { PART_TEXTURES, PART_LAYOUTS, PART_FONT, PARTS, BINDS = 4 };
enum { HOS_PROMPTS_LIVE_TEXTURES = 1, HOS_PROMPTS_LIVE_LAYOUTS = 2, HOS_PROMPTS_LIVE_TEXTS = 4, HOS_PROMPTS_LIVE_ALL = 7 };
static int bad(const char *what) { return puts(what), 1; }

/* the game side */
static int found, shown_face = -1, shown_bind, shows, served_face_now = -1, served_bind_now;
static int game_pictures_here(const char *dir) { return !strcmp(dir, "data/prompts"); }
static int game_pictures_file(const char *key) { return !strcmp(key, "font/icons.zs"); }
static int game_pictures_found(void) { return found; }
static void game_pictures_show(int face, const int *bind) { shown_face = face, shown_bind = bind[0], shows++; }
static int game_pictures_serve(const char *key, int face, const int *bind, const char *made, char *out, size_t cap) {
    served_face_now = face, served_bind_now = bind[0];
    return snprintf(out, cap, "%sicons.zs", made) > 0 && key[0];
}

/* the rest of the host */
static int chosen_face = 1, chosen_binding = 7, pads_looked_for, others;
static int live_face_now = -1, live_bind_now[BINDS], part_face[PARTS], part_bind[PARTS][BINDS], served_face[PARTS], served_bind[PARTS][BINDS];
static struct { uint32_t found; } tex;
static uint64_t lay_n;
static volatile LONG romfs_state[3], guide_state;
static const void *startup_guide;
static int font_live, lay_rows_part;
static uint32_t lay_theirs;
static char opened_table[MAX_PATH], prompt_paths[3][MAX_PATH], guide_locale[MAX_PATH], guide_paths[3][MAX_PATH], lay_mod[MAX_PATH];
static LONG InterlockedCompareExchange(volatile LONG *p, LONG v, LONG expected) { LONG old = *p; if (old == expected) *p = v; return old; }
static LONG InterlockedExchange(volatile LONG *p, LONG v) { LONG old = *p; *p = v; return old; }
static void Sleep(int ms) { (void)ms; }
static char *getenv(const char *name) { (void)name; return NULL; }
static int64_t hos_now_ns(void) { static int64_t now; return now += 200000000; }
static int prompt_dir(char *dir, size_t cap) { return snprintf(dir, cap, "data/") > 0; }
static int made_dir(char *dir, size_t cap) { return snprintf(dir, cap, "cache/prompts/") > 0; }
static int configured_face(void) { return -1; }
static int64_t start_auto(int chosen) { (void)chosen; return pads_looked_for++, 1; }
static int setup(char *dir, size_t n, int *start) { *start = chosen_face; return prompt_dir(dir, n); }
static void hos_prompts_current_binds(int face, int *bind) { (void)face; memset(bind, 0, BINDS * sizeof *bind); bind[0] = chosen_binding; }
static int live_face(void) { return chosen_face; }
static void live_start(int face, const int *bind) { live_face_now = face; memcpy(live_bind_now, bind, sizeof live_bind_now); }
static uint64_t game_prompts_layouts_at(void) { return 0; }
static uint64_t game_prompts_font_at(void) { return 0; }
static int game_prompts_textures_found(uint32_t *times) { if (times) *times = 0; return 0; }
static uint32_t game_prompts_notes_theirs(void) { return 0; }
static int game_in_play_moves_hints(void) { return 0; }
static void find_layouts(void) { others++; }
static int texture_binds_moved(const int *was, const int *bind) { (void)was; (void)bind; return others++, 0; }
static int hint_rows(const int *bind) { (void)bind; return 0; }
static int rows_set(const int *bind) { (void)bind; return 0; }
static void texture_bin(const char *dir, int face) { (void)dir; (void)face; others++; }
static void live_textures(const char *dir, int face, const int *bind) { (void)dir; (void)face; (void)bind; others++; }
static void live_layouts(const char *dir, int face, const int *bind) { (void)dir; (void)face; (void)bind; others++; }
static int live_font(const char *dir, int face, const int *bind) { (void)dir; (void)face; (void)bind; return others++, 0; }
static int sizes(const char *key, const char *mod, char *out, size_t cap) { (void)key; (void)mod; (void)out; (void)cap; return others++, 1; }
static int own_sizes(const char *key, char *out, size_t cap) { (void)key; (void)out; (void)cap; return others++, 1; }
static int prompt_archive(const char *key) { (void)key; return others++, 0; }
static int hos_prompts_startup_file(const char *key, char *out, size_t cap) { (void)key; (void)out; (void)cap; return others++, 0; }
static int guide_locale_key(const char *key, size_t n) { (void)key; (void)n; return others++, 0; }
static int hos_mods_replaces_any(const char *const *files, size_t n) { (void)files; (void)n; return others++, 0; }
static int prepare_prompt(int which, char *out, const char *mod) { (void)which; (void)out; (void)mod; return others++, 0; }
static int startup_guide_files(const char *key, char paths[3][MAX_PATH]) { (void)key; (void)paths; return others++, 0; }
static void textures_over(const char *mod) { (void)mod; others++; }
#include "cut/prompts_pictures.inc"

int main(void) {
    char out[MAX_PATH] = "";
    hos_prompts_live();
    if (shows) return bad("written before the game opened a file");
    if (hos_prompts_romfs("font/other.zs", NULL, out, sizeof out) || live_face_now != -1) return bad("a file of no buttons served");
    if (pads_looked_for != 1) return bad("the first controller is not looked for while the game loads");
    if (hos_prompts_romfs("font/icons.zs", "mods/icons.zs", out, sizeof out)) return bad("a mod's own file replaced");
    if (!hos_prompts_romfs("font/icons.zs", NULL, out, sizeof out) || strcmp(out, "cache/prompts/icons.zs")) return bad("not served");
    if (served_face_now != 1 || served_bind_now != 7 || live_face_now != 1) return bad("not for the start's face and controls");
    if (live_parts()) return bad("a change said to show at once, with nothing found in memory");
    found = 1;
    if (live_parts() != HOS_PROMPTS_LIVE_ALL) return bad("a change said to need a restart");
    chosen_face = 5, chosen_binding = 0x46;
    hos_prompts_live();
    if (shows != 1 || shown_face != 5 || shown_bind != 0x46 || live_face_now != 5) return bad("a change is not written");
    if (hos_prompts_romfs(SIZES_PATH "x.rsizetable.zs", NULL, out, sizeof out)) return bad("a size table of ours served");
    chosen_binding = 9;
    hos_prompts_picture_loaded();
    if (shows != 2 || shown_bind != 9) return bad("a picture the game read by itself is not shown with the controls");
    live_face_now = -1;
    hos_prompts_picture_loaded();
    if (live_face_now != 5 || shows != 3) return bad("the first one does not start the changes");
    if (others) return bad("a part this game has not was looked for");
    puts("ok");
    return 0;
}
