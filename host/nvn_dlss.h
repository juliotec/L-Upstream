/* The console's own DLSS as NVN2 gives it to a game (nvnDlss*, nvnCommandBufferEvaluateDlss): the objects a game keeps and what
   an evaluation covers. No network runs here: nvn_native.c records an evaluation (NOP_EVAL_DLSS) with its motion, its depth and
   its jitter, for the renderer to give an upscaler of the PC's, and as a scaled copy of the picture for when none draws.
   The builder and the parameters have NVN2's own layout, as code compiled with its inline setters writes them. */
#ifndef HOS_NVN_DLSS_H
#define HOS_NVN_DLSS_H
#include <stddef.h>
#include <stdint.h>
#include "../gpu/render/nvn_api.h"

/* (the quality levels, NGX's numbers) */
enum { NVN_DLSS_PERFORMANCE, NVN_DLSS_BALANCED, NVN_DLSS_QUALITY, NVN_DLSS_ULTRA_PERFORMANCE, NVN_DLSS_ULTRA_QUALITY, NVN_DLSS_DLAA };

typedef struct {
    uint64_t dev, texture_pool, memory, memory_size;   /* guest addresses */
    uint32_t flags;
    int32_t method, preset, width, height, entries;
} nvn_dlss_builder;
typedef struct { uint32_t magic; int32_t method, preset, width, height, flags; } nvn_dlss_network;

typedef struct { uint64_t tex, view; } nvn_dlss_image;   /* guest addresses: a texture and its view, 0 none */
typedef struct {
    nvn_dlss_image input, output, motion, depth, bias;
    float jitter[2], motion_scale[2];   /* pixels of the input; from the motion's units to them */
    nvn_dlss_image exposure;
    float pre_exposure, pad;
    uint8_t reset, pad1[3];
    int32_t entry;                      /* which of the builder's entries this evaluation takes */
    int32_t size[2];                    /* the input's part that holds this frame, from the bases below */
    int32_t input_base[2], depth_base[2], motion_base[2], bias_base[2], output_base[2];
} nvn_dlss_params;
_Static_assert(offsetof(nvn_dlss_builder, flags) == 32 && offsetof(nvn_dlss_builder, entries) == 52, "the builder's layout");
_Static_assert(offsetof(nvn_dlss_params, jitter) == 80 && offsetof(nvn_dlss_params, reset) == 120 &&
                   offsetof(nvn_dlss_params, size) == 128 && offsetof(nvn_dlss_params, output_base) == 168, "the parameters' layout");

/* The size to draw at for an output at a quality level, and the least and most an evaluation takes */
static inline void nvn_dlss_sizes(int method, int width, int height, int best[2], int most[2], int least[2]) {
    static const float share[] = {0.5f, 0.58f, 2.0f / 3.0f, 1.0f / 3.0f, 0.77f, 1.0f};
    const float s = method >= 0 && method <= NVN_DLSS_DLAA ? share[method] : share[NVN_DLSS_QUALITY];
    const int out[2] = {width, height};
    for (int i = 0; i < 2; i++) {
        best[i] = (int)((float)out[i] * s + 0.5f);
        most[i] = out[i];
        least[i] = best[i] < (out[i] + 1) / 2 ? best[i] : (out[i] + 1) / 2;
    }
}

/* What an evaluation reads and writes, in pixels, clamped to textures of these sizes. 0: nothing to do */
static inline int nvn_dlss_regions(const nvn_dlss_params *p, const nvn_dlss_network *n, const int in[2], const int out[2],
                                   NVNcopyRegion *from, NVNcopyRegion *to) {
    int a[2], b[2];
    for (int i = 0; i < 2; i++) {
        const int want_in = p->size[i] > 0 ? p->size[i] : in[i], want_out = (i ? n->height : n->width) > 0 ? (i ? n->height : n->width) : out[i];
        if (p->input_base[i] < 0 || p->output_base[i] < 0 || p->input_base[i] >= in[i] || p->output_base[i] >= out[i]) return 0;
        a[i] = want_in < in[i] - p->input_base[i] ? want_in : in[i] - p->input_base[i];
        b[i] = want_out < out[i] - p->output_base[i] ? want_out : out[i] - p->output_base[i];
    }
    *from = (NVNcopyRegion){p->input_base[0], p->input_base[1], 0, a[0], a[1], 1};
    *to = (NVNcopyRegion){p->output_base[0], p->output_base[1], 0, b[0], b[1], 1};
    return 1;
}
#endif
