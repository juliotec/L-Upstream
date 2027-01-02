/* (longshot) The world layer: what script mods draw inside the 3D scene (longshot/gfx's gfx.world, the Modding API spec's
   10.1), as the host hands it to the renderer (LsVkHost version 45's world_take and world_give, gpu/vk/vk_api.h). The host
   keeps each mod's shapes (host/modapi/gfx_world.c): lines, boxes, circles on the ground and billboards (a mod's image, a
   text or a plain square, facing the camera). At the end of the acquire phase it makes one immutable list of every mod's
   shapes as the renderer's primitives (a box as its 12 edges, a circle as its segments, each point where its actor is this
   frame) and publishes it; the renderer draws the newest list it took in the scene after the gameplay upscale, tested
   against the scene's depth, before the game's HUD (gpu/vk/vk_world_layer.cpp). Plain C, no Vulkan: the host's C and the
   renderer's C++ both include it. The rules: docs/dev/reference/architecture.md#the-world-layer; for authors
   docs/modding/world.md. */
#ifndef LONGSHOT_MOD_WORLD_H
#define LONGSHOT_MOD_WORLD_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* An image of a mod's own (a billboard's): a PNG of its folder, decoded by the game side on a thread of its own and capped
   (api::services::images). Its pixels belong to the list that names it, as long as the renderer holds that list: the
   renderer copies them into a texture once (by id) and never keeps the pointer */
enum { LSVK_UI_IMAGE_LOADING, LSVK_UI_IMAGE_READY, LSVK_UI_IMAGE_FAILED };
typedef struct LsVkUiImage {
    uint32_t id;              /* the image's, never reused in a run: the same file of the same mod is one image */
    uint8_t state;            /* LSVK_UI_IMAGE_* */
    uint32_t w, h;            /* pixels, READY */
    const uint8_t *rgba;      /* READY: w x h x 4 bytes, RGBA8, rows top first; NULL otherwise */
} LsVkUiImage;

#define LSVK_WORLD_VERSION 1

/* The caps, the host's (gfx_world.c refuses past them with a LimitError) and the renderer's (it draws no more) */
enum {
    LSVK_WORLD_SHAPES_PER_MOD = 16384,   /* (spec 10.1 had 2,000 objects a mod; a cap of its own: an empty text is none) */
    LSVK_WORLD_ITEMS_PER_MOD = 16384,    /* primitives a mod's shapes come to: a line 1, a box 12, a circle its segments, a
                                             billboard 1, a text 1 a byte (its letters) and 1 for its background */
    LSVK_WORLD_ITEMS = 65536,            /* every mod's together: the renderer's quads a frame at most */
    LSVK_WORLD_TEXT = 128,               /* a billboard's text, bytes of UTF-8 */
    LSVK_WORLD_CIRCLE_SEGMENTS = 48,     /* a circle's edges */
    LSVK_WORLD_IMAGES = 64,              /* distinct image files a list names (a mod's at once: ui_images.h MODUI_IMAGES) */
    LSVK_WORLD_MARK_ITEMS = 8            /* the headset's reticle and its count (LSVK_WORLD_OCCLUDE_FADE_WELL), beside all of
                                             the mods' and never in their count: so is its one image */
};

/* A primitive's kind */
enum { LSVK_WORLD_LINE = 1, LSVK_WORLD_QUAD, LSVK_WORLD_TEXT_ITEM };
/* Where the scene is in front of it (the occlude style, as a World root's LSVK_UI_OCCLUDE_*): hidden there, dimmed there
   (a debug drawing seen through walls), never tested, or dimmed only where the scene is well in front (the engine's own:
   the headset's reticle; no mod's shape and no model has it) */
enum { LSVK_WORLD_OCCLUDE_HIDE, LSVK_WORLD_OCCLUDE_FADE, LSVK_WORLD_OCCLUDE_NONE, LSVK_WORLD_OCCLUDE_FADE_WELL };

/* The limits a shape's numbers are checked against (the host's: an ArgumentError past them) */
#define LSVK_WORLD_FAR_ORIGIN 100000.0   /* a point's coordinates, metres from the world's origin (camera.c's CAMERA_FAR) */
#define LSVK_WORLD_WIDTH_MIN 0.5         /* a line's width, px at 1080 lines */
#define LSVK_WORLD_WIDTH_MAX 16.0
#define LSVK_WORLD_SIZE_MIN 0.02         /* a billboard's height in metres */
#define LSVK_WORLD_SIZE_MAX 50.0
#define LSVK_WORLD_PIXELS_MIN 4.0        /* a billboard's height on screen, px at 1080 lines */
#define LSVK_WORLD_PIXELS_MAX 540.0
#define LSVK_WORLD_DISTANCE_MAX 2000.0   /* maxDistance, metres */
#define LSVK_WORLD_RADIUS_MAX 1000.0     /* a circle's radius, metres */

/* One primitive. Points are the game's world, in metres (the game's own units: what its camera's matrices take) */
typedef struct LsVkWorldItem {
    uint8_t kind;             /* LSVK_WORLD_* */
    uint8_t occlude;          /* LSVK_WORLD_OCCLUDE_* */
    uint8_t pixels;           /* QUAD, TEXT: size is a height on screen (px at 1080 lines), not in metres */
    uint8_t centred;          /* QUAD, TEXT: its middle is on the point, not its bottom edge's */
    uint32_t color;           /* 0xRRGGBBAA, sRGB: a line's, a square's, a text's letters; an image's tint */
    uint32_t background;      /* TEXT: the box behind its letters, 0xRRGGBBAA; 0 none */
    float a[3], b[3];         /* LINE: from a to b. QUAD, TEXT: the point it stands on (a; its bottom edge's middle, or its own, `centred`) */
    float turn;               /* QUAD, TEXT: turned about the point in the picture's plane, radians, left positive */
    float size;               /* LINE: its width, px at 1080 lines. QUAD, TEXT: its height, metres (or px with pixels) */
    float far_m, fade_m;      /* not drawn past far_m along the view, faded out over the fade_m before it */
    uint32_t image;           /* QUAD: an index into the list's images, plus 1; 0: a square of its colour */
    uint32_t text, text_len;  /* TEXT: its bytes in the list's text (UTF-8, not NUL-terminated) */
} LsVkWorldItem;

/* A frame's list, every mod's together in load order. Made by the host, never changed once published: the renderer reads
   the one it took until it gives it back (world_give), and keeps no pointer into it after */
typedef struct LsVkWorldList {
    uint32_t version;         /* LSVK_WORLD_VERSION */
    uint32_t nitems, ntext, nimages;
    uint64_t serial;          /* one more for each list published, never 0 */
    const LsVkWorldItem *items;
    const char *text;
    const LsVkUiImage *images;   /* the images its quads name, each once (READY: their pixels the list's while held) */
} LsVkWorldList;

#ifdef __cplusplus
}
#endif

#endif
