/* A game's own rendering: what its package (games/<id>/renderer/, Rust and GLSL) and the renderer give each other.
   docs/dev/reference/game-renderer.md says when each call is made and shows a whole package; the Rust side of this
   file is game/crates/game-renderer, which is what a package sees.

   The renderer calls the package at a few moments, and for the programs it named alone (`own:<tag>` lines of
   games/<id>/shaders.txt). The package calls back for what it needs, inside such a call only: it says which shader
   runs over which buffers, and has no Vulkan object, pipeline, descriptor or allocation of its own. */
#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

struct LsLists;
struct LsListServices;   /* (game_lists.h) */

/* The call the renderer is in, for the services: a package hands it back and never looks inside */
typedef struct LsWork LsWork;

/* A storage buffer on the GPU, or part of one. buffer 0: none, which a shader reads as zeros */
typedef struct LsBuffer {
    uint64_t buffer;   /* the renderer's name for it */
    uint64_t offset, size;
    uint64_t skip;     /* bytes of it before the address asked for (game_buffer): a binding begins at an aligned one */
} LsBuffer;

/* A shader of the package's: one compute stage, or a vertex and a fragment stage that draw into the motion image */
typedef struct LsShader {
    const char *name;
    const uint32_t *code, *fragment;   /* SPIR-V; fragment NULL: a compute shader */
    uint32_t code_bytes, fragment_bytes;
    uint32_t buffers;   /* its storage buffers: bindings 0 on; a motion shader's 2 on (0 the cameras, 1 the scene's depth) */
    uint32_t push;      /* its push constants' bytes */
} LsShader;

/* What the package kept of the game's state at a submission: its own bytes */
typedef struct LsState { uint64_t words[2]; } LsState;

/* A dispatch or draw of a program the package named */
typedef struct LsProgram {
    uint32_t tag;            /* its tag's place in LsGameRenderer.tags */
    uint32_t values_n;
    const float *values;     /* its line's numbers, in their order */
    uint64_t indirect;       /* a dispatch's: the address its counts are read from, 0: none */
    uint64_t depth;          /* a draw's depth target, LsMotion.depth's when it is the scene's */
    LsState state;           /* a dispatch's: what `submitted` gave when the game submitted it */
} LsProgram;

/* The frame whose motion image is being made */
typedef struct LsMotion {
    uint64_t depth;
    uint64_t frame, last;    /* this frame, and the one the upscaler's history is of (0: it has none) */
    uint32_t tolerance;      /* steps of depth something redrawn may be off the scene's and still be it */
} LsMotion;

/* When a dispatch of a named program is told */
enum {
    LS_DISPATCH_FOUND = 0,   /* before anything is made for it. 0: it is left out */
    LS_DISPATCH_BEFORE = 1,  /* everything is bound, and what came before has ended. 0: it is left out */
    LS_DISPATCH_AFTER = 2    /* right after it */
};

/* Who a barrier is between */
enum { LS_COPY = 1, LS_COMPUTE = 2, LS_DRAW = 4 /* a motion draw's vertices and counts */, LS_ANY = 8 };

#define LS_READ_WORDS 16   /* the words one read back holds */

typedef struct LsServices {
    /* what the device and the run are */
    uint32_t max_groups;     /* the workgroups a dispatch may have in a row */
    uint32_t max_mesh_groups;   /* the same for a mesh draw */
    const char *options;     /* RX_VK_GAME_RENDERER's words, for the package to read ("" none) */
    void (*log)(const char *line);
    uint64_t (*frame)(void);
    /* a setting of the snapshot in force, by its key; INT32_MIN: no such number */
    int32_t (*setting)(const char *key);
    /* where the player is, in the game's units; 0: nowhere now */
    int (*player)(float position[3]);

    /* what the game gave the program: a word of the constant buffer `bank` its stage reads (fragment: that stage;
       else the mesh stage of a program that has one, on every device) */
    uint32_t (*constant)(LsWork *work, int fragment, uint32_t bank, uint32_t byte);
    /* the game's memory as this submission has it; 0: not all of it is there */
    int (*read_game)(uint64_t address, void *out, uint32_t bytes);
    /* bytes from the address to the end of the game's memory pool there */
    uint64_t (*left)(uint64_t address);

    /* the game's memory as a storage buffer; none: it cannot be bound */
    LsBuffer (*game_buffer)(uint64_t address, uint64_t bytes, int written);
    /* a buffer of the GPU's own, with anything in it, until it is freed (the GPU may still be using it then) */
    LsBuffer (*buffer)(uint64_t bytes);
    void (*free)(LsBuffer buffer);

    /* work, in this order: nothing waits for anything but where a barrier says so. All sizes in bytes, multiples of 4 */
    int (*ready)(uint32_t shader);   /* makes its pipeline the first time; 0: it cannot be made */
    void (*barrier)(LsWork *work, int before, int after);
    void (*fill)(LsWork *work, LsBuffer to, uint32_t word);
    void (*write)(LsWork *work, LsBuffer to, const void *from, uint32_t bytes);   /* 64 KB at most */
    void (*compute)(LsWork *work, uint32_t shader, const LsBuffer *buffers, const void *push, uint32_t x, uint32_t y, uint32_t z);
    /* triangles into the motion image, over what is there; vertices: four words of counts in a buffer */
    void (*draw_motion)(LsWork *work, uint32_t shader, const LsBuffer *buffers, const void *push, LsBuffer vertices);
    /* the words of n buffers copied for the CPU, one after another. The read's name; 0: no room, nothing is copied */
    uint32_t (*read_back)(LsWork *work, const LsBuffer *from, uint32_t n);
    /* its words once the GPU has written them, which ends it: how many there are, 0 not yet */
    uint32_t (*read_done)(uint32_t read, uint32_t words[LS_READ_WORDS]);

    const struct LsListServices *lists;   /* the second part's: game_lists.h */
} LsServices;

/* A package's. A call it has no use for is NULL */
typedef struct LsGameRenderer {
    const char *const *tags;
    uint32_t tags_n;
    const LsShader *shaders;
    uint32_t shaders_n;
    /* once, the device made: 0: it cannot run here, and nothing else is called */
    int (*start)(const LsServices *services);
    /* after start, and each time the game's settings moved */
    void (*settings)(void);
    /* the game submits work, on its thread: what the dispatches in it are to know */
    void (*submitted)(LsState *state);
    /* a dispatch of a named program: LS_DISPATCH_* */
    int (*dispatch)(LsWork *work, const LsProgram *program, int moment);
    /* a named program drew into a depth target of the scene's size, while something takes the motion image. No work is
       asked for here: `work` is for `constant` alone */
    void (*drawn)(LsWork *work, const LsProgram *program);
    /* the motion image has the camera's motion and the skinned models', and is about to be used */
    void (*motion)(LsWork *work, const LsMotion *motion);
    const struct LsLists *lists;   /* the second part: game_lists.h */
} LsGameRenderer;

#ifdef __cplusplus
}
#endif
