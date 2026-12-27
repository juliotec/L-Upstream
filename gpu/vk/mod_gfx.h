/* (longshot) Script mods' screen effects as the renderer keeps them (longshot/gfx's gfx.effect; the Modding API spec's
   10.3). The game side lists each one as a GAME_PASS_SHADER pass of game_post_passes (game/game.h, LsVkHost version 55);
   gpu/vk/fx_list.h takes them from that list into these, and gpu/vk/vk_effects.cpp draws them and reports each back
   (game_post_report). Plain C, no Vulkan. The rules: docs/dev/reference/architecture.md#screen-effects; for authors
   docs/modding/gfx.md. */
#ifndef LONGSHOT_MOD_GFX_H
#define LONGSHOT_MOD_GFX_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Where an effect runs: on the gameplay upscale's input (the scene at the render size), on its output (the picture at the
   output size, before the game's HUD), and after those, still before the HUD (GamePassPoint's BEFORE_UPSCALE,
   AFTER_UPSCALE and OUTPUT, in that order); an output effect's, at present (GAME_PASS_PRESENT: gfx.outputEffect); and
   one run on a program's colour target after each of its draws (GAME_PASS_AFTER_DRAW: gfx.programs.afterDraw) */
enum { LSVK_FX_BEFORE_UPSCALE, LSVK_FX_AFTER_UPSCALE, LSVK_FX_BEFORE_HUD, LSVK_FX_OUTPUT, LSVK_FX_AFTER_DRAW,
       LSVK_FX_POINTS };
/* How the game presents, for the output effects: SDR, the SDR picture expanded to HDR10, or the game's own HDR10 picture
   (Native). And their stages: on the SDR picture (before any expansion), and on linear light in nits */
enum { LSVK_FX_PRESENT_SDR, LSVK_FX_PRESENT_EXPANDED, LSVK_FX_PRESENT_NATIVE };
enum { LSVK_FX_STAGE_SDR, LSVK_FX_STAGE_NITS };
/* What the renderer says of an effect (game_post_report's state: GAME_PASS_WAITING ... in the same order) */
enum { LSVK_FX_WAITING, LSVK_FX_RUNNING, LSVK_FX_STOPPED, LSVK_FX_UNSUPPORTED };
enum {
    LSVK_FX_MAX = 64,            /* effects of every mod together (the game side's cap: api::services::gfx FX_MAX) */
    LSVK_FX_PARAM_BYTES = 128,   /* a shader's push constants: its params block (fx_spirv.h FX_PARAM_BYTES) */
    LSVK_FX_MOD = 64,            /* bytes of the mod's id kept for the log and the Mods tab, with its NUL */
    LSVK_FX_STEPS = 8            /* an output effect's passes, at most (the game side's: gfx_output PASSES_MAX) */
};

/* One effect as the renderer keeps it, in the order it runs them: by point, then the mods' load order, then the order they
   were made in (the game side's list's). A copy: nothing in it points into the game side's list */
typedef struct LsVkEffect {
    uint64_t id;          /* the game side's (GamePass.id), never 0, never used again for another effect */
    uint32_t revision;    /* changes when its params or its switch change */
    int point;            /* LSVK_FX_* */
    int on;               /* 0: switched off by the mod (Effect.setEnabled): nothing of it runs */
    uint32_t push_bytes;  /* of params, the shader's block's size */
    uint8_t params[LSVK_FX_PARAM_BYTES];
    char mod[LSVK_FX_MOD];
    uint64_t program;     /* LSVK_FX_AFTER_DRAW: the program after whose draws it runs (GamePass.program); else 0 */
} LsVkEffect;

/* The GPU time an effect may take a frame before the renderer stops it for the session (RX_VK_FX_BUDGET_US over it) */
#define LSVK_FX_BUDGET_US 2000u

#ifdef __cplusplus
}
#endif

#endif
