/* The name of the function a call in the game's code went to, from the modules' own symbol tables: for a line about what a
   thread waits in. Needs G32 and G64 of guest memory, and the image's regions (game_module.c). */
#ifndef HOS_NO_PICTURE_H
#define HOS_NO_PICTURE_H
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The image's code that holds `at`: its region, whose start is its module's; -1 for none */
static int code_region(uint64_t at) {
    for (int i = 0; i < hos_region_count; i++)
        if ((hos_region_perm[i] & 4) && at >= hos_region_addr[i] && at - hos_region_addr[i] + 4 <= hos_region_size[i]) return i;
    return -1;
}

/* Where the call whose return address is `lr` went: a BL's function, through the module's import stub (adrp x16; ldr x17,
   [x16, #]; add; br x17) to the import's own; 0 when it was no BL */
static uint64_t called(uint64_t lr) {
    if ((lr & 3) || lr < 4 || code_region(lr - 4) < 0) return 0;
    const uint32_t bl = G32(lr - 4);
    if ((bl & 0xFC000000u) != 0x94000000u) return 0;
    const uint64_t to = lr - 4 + (uint64_t)(((int64_t)(bl & 0x3FFFFFFu) ^ 0x2000000) - 0x2000000) * 4;
    if (code_region(to) < 0 || code_region(to + 4) < 0) return to;
    const uint32_t page = G32(to), slot = G32(to + 4);
    if ((page & 0x9F00001Fu) != 0x90000010u || (slot & 0xFFC003FFu) != 0xF9400211u) return to;
    const int64_t pages = (int64_t)((page >> 3 & 0x1FFFFC) | (page >> 29 & 3));
    const uint64_t at = (to & ~0xFFFull) + (uint64_t)((pages ^ 0x100000) - 0x100000) * 4096 + (slot >> 10 & 4095) * 8;
    for (int i = 0; i < hos_region_count; i++)
        if (at >= hos_region_addr[i] && at - hos_region_addr[i] + 8 <= hos_region_size[i]) return G64(at);
    return to;
}

/* `_ZN2nn2os9WaitEventE...` as nn::os::WaitEvent; any other name as it is */
static void plain_name(const char *sym, char *out, size_t size) {
    const char *s = !strncmp(sym, "_ZNK", 4) ? sym + 4 : !strncmp(sym, "_ZN", 3) ? sym + 3 : NULL;
    size_t n = 0;
    while (s && *s >= '1' && *s <= '9') {
        char *end;
        const size_t len = strtoul(s, &end, 10);
        if (len > strlen(end)) break;
        n += (size_t)snprintf(out + n, size - n, "%s%.*s", n ? "::" : "", (int)len, end);
        if (n >= size) return;
        s = end + len;
    }
    if (!n) snprintf(out, size, "%s", sym);
}

/* The name of the function at `at` in its module's dynamic symbols, whose strings follow them; 0: it has none */
static int symbol_name(uint64_t at, char *out, size_t size) {
    const int r = code_region(at);
    if (r < 0) return 0;
    const uint64_t base = hos_region_addr[r], mod0 = base + G32(base + 4);
    uint64_t end = base + hos_region_size[r];
    for (int i = r; i < hos_region_count && hos_region_addr[i] == (i == r ? base : end); i++) end = hos_region_addr[i] + hos_region_size[i];
    if (mod0 + 8 > end || G32(mod0) != 0x30444F4Du) return 0;
    uint64_t symbols = 0, strings = 0;
    for (uint64_t d = mod0 + (uint64_t)(int64_t)(int32_t)G32(mod0 + 4); d >= base && d + 16 <= end && G64(d); d += 16) {
        if (G64(d) == 6) symbols = base + G64(d + 8);
        if (G64(d) == 5) strings = base + G64(d + 8);
    }
    if (!symbols || strings <= symbols || strings >= end) return 0;
    for (uint64_t s = symbols; s + 24 <= strings; s += 24) {
        const uint64_t name = strings + G32(s);
        if (G64(s + 8) != at - base || !G32(s) || name >= end) continue;
        plain_name((const char *)GP(name), out, size);
        return 1;
    }
    return 0;
}

static int called_name(uint64_t lr, char *out, size_t size) {
    const uint64_t to = called(lr);
    return to && symbol_name(to, out, size);
}
#endif
