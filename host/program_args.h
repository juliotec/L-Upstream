/* A program's arguments, as the console's loader leaves them for the SDK (nn::os::GetHostArgc and GetHostArgv): an area of
   {u32 its size, u32 the text's length, 24 bytes unused, the text}. The SDK splits the text at spaces ("..." keeps them) and
   puts its list of pointers and the copies behind it, in the same area. The first word is the program's name. */
#ifndef HOS_PROGRAM_ARGS_H
#define HOS_PROGRAM_ARGS_H
#include <stdint.h>
#include <stdio.h>
#include <string.h>

enum { PROGRAM_ARGS_AREA = 0x4000, PROGRAM_ARGS_TEXT = 0x400 };   /* (room for a pointer and a copy of each word) */

/* 0: too long, and the area holds no arguments */
static inline int program_args_fill(uint8_t area[PROGRAM_ARGS_AREA], const char *args) {
    memset(area, 0, PROGRAM_ARGS_AREA);
    const int n = snprintf((char *)area + 32, PROGRAM_ARGS_TEXT, "game %s", args);
    const int fits = n > 0 && n < PROGRAM_ARGS_TEXT;
    if (!fits) memset(area + 32, 0, PROGRAM_ARGS_TEXT);
    const uint32_t head[2] = {PROGRAM_ARGS_AREA, fits ? (uint32_t)n : 0};
    memcpy(area, head, sizeof head);
    return fits;
}
#endif
