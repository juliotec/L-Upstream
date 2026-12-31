/* The program arguments' area (host/program_args.h) as the console's SDK reads it: its size, the text's length, the text at 32. */
#include "host/program_args.h"
static uint8_t area[PROGRAM_ARGS_AREA];
static char long_text[PROGRAM_ARGS_TEXT + 1];
int main(void) {
    uint32_t head[2];
    int bad = 0;
    memset(area, 0xAA, sizeof area);
    bad |= !program_args_fill(area, "-one -two");
    memcpy(head, area, sizeof head);
    bad |= head[0] != PROGRAM_ARGS_AREA || head[1] != 14 || memcmp(area + 32, "game -one -two", 15);
    memset(long_text, 'x', PROGRAM_ARGS_TEXT);
    bad |= program_args_fill(area, long_text);   /* (too long: none, not half of them) */
    memcpy(head, area, sizeof head);
    bad |= head[1] != 0 || area[32];
    if (bad) printf("the area does not read as it was filled\n");
    return bad;
}
