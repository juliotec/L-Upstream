/* The second, optional part of a game's own rendering (game_renderer.h): lists the game's programs fill and read on the
   GPU, given more room than the game made for them. For a pass that makes such a list bigger than the game's own would;
   anything else needs none of this. docs/dev/reference/game-renderer.md, "Lists with more room".

   A list is its records and 64 bytes more, at an address in the game's memory: first a header, which begins with the counts
   of the dispatch or draw the list starts, then the records. The package says which lists there are and how the game's programs use them. The renderer then has a
   second translation of each such program, its variant, whose records are in a buffer of the renderer's own and whose
   room is that buffer's. A dispatch runs its variant while the package has taken the list its counts are in, a draw while
   a variant filled that list. The header stays the game's. */
#pragma once

#include <stdint.h>

#include "game_renderer.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LsList {
    const char *name;    /* for the log */
    uint32_t header;     /* the byte its first record is at, 64 at most */
    uint32_t stride;     /* a record's bytes */
    uint32_t records;    /* the game's own room, and the least the renderer's has */
} LsList;

/* How a program uses one list */
typedef struct LsRecords {
    uint32_t list;       /* its place in LsLists.lists */
    uint32_t at;         /* the byte of constant buffer 0 its address is at; LS_LIST_READ: the one list the program reads */
    uint32_t less;       /* the program holds its count to the list's room less this */
    uint32_t stores;     /* the stores that write one record; 0: it reads them */
} LsRecords;
#define LS_LIST_READ 0xffffu

/* A distance the variant measures from another point than the program: the x of fma(x, scale, bias), those two words of
   constant buffer `bank`, made of the point at byte `from` of it. The variant takes the point from the first three words
   of the renderer's buffer of the list it reads */
typedef struct LsPoint { uint32_t bank, from, scale, bias; } LsPoint;

typedef struct LsVariant {
    const char *tag;     /* the compute program's (own:<tag>); NULL: every mesh program that uses the list so */
    const LsRecords *records;
    uint32_t records_n;
    const LsPoint *point;   /* NULL: none */
} LsVariant;

/* The most lists a package may have: a program's descriptor has eight bits for which one it is */
#define LS_MOST_LISTS 256
typedef struct LsLists {
    const char *name;    /* what the variants' keys are made with: another name is other programs in the shader caches */
    const LsList *lists;
    uint32_t lists_n;
    const LsVariant *variants;
    uint32_t variants_n;
} LsLists;

/* The renderer's buffer of a list. buffer.buffer 0: there is none, and the game's own is used */
typedef struct LsListRoom {
    LsBuffer buffer;     /* from the list's address (after `skip`): the header's room, unused, then the records */
    uint32_t records;
    uint32_t filled;     /* a variant wrote what is in it */
} LsListRoom;

typedef struct LsListServices {
    /* the dispatches whose counts are in the list at `address` run their variants from here on, with this state */
    void (*take)(uint64_t address, const LsState *state);
    void (*leave)(uint64_t address);
    LsListRoom (*room)(uint32_t list, uint64_t address);
    /* makes room for that many records before a variant fills it next; it never gets smaller */
    void (*want)(uint32_t list, uint64_t address, uint32_t records);
} LsListServices;

#ifdef __cplusplus
}
#endif
