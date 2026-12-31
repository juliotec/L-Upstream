/* rx_backend.c's calls of the game before the renderer starts (cut): the texture that holds letters is told once by some games, as
   they make it, so the renderer hears of it at its start, after the texture itself; once started, at once. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>   /* (Linux: host/posix's) */
#include "c_check.h"
#include "rx_nvn.h"
static char said[64];
static void note(char what, uint64_t serial) {
    const size_t n = strlen(said);
    snprintf(said + n, sizeof said - n, "%c%d ", what, (int)serial);
}
static void made(const nvn_tex *t) { note('m', t->serial); }
static void letters(uint64_t serial) { note('l', serial); }
static const struct Api {
    void (*nvn_register_texture)(int, const nvn_tex *, const nvn_view *);
    void (*nvn_register_sampler)(int, const nvn_samp_par *);
    void (*nvn_set_texture_pool_size)(int);
    void (*nvn_texture_released)(const nvn_tex *);
    void (*nvn_texture_created)(const nvn_tex *);
    void (*nvn_write_texels)(const nvn_tex *, unsigned, unsigned, const NVNcopyRegion *, const uint8_t *, size_t, size_t);
    void (*nvn_texture_letters)(uint64_t);
} api = {.nvn_texture_created = made, .nvn_texture_letters = letters}, *vk;
#define wgr_nvn_register_texture(...) (void)0
#define wgr_nvn_register_sampler(...) (void)0
#define wgr_nvn_set_texture_pool_size(...) (void)0
#define wgr_nvn_texture_released(...) (void)0
#define wgr_nvn_write_texels(...) (void)0
static void hos_log(const char *fmt, ...) { (void)fmt; }
static nvn_tex textures[2];
static void *hos_guest_range(uint64_t at, uint64_t n) { return at < 2 && n == sizeof *textures ? &textures[at] : NULL; }
#include "cut/nvn_early_calls.inc"
int main(void) {
    textures[0].magic = NVN_MAGIC('T', 'E', 'X', 0), textures[0].serial = 7;
    textures[1].serial = 8;   /* (no texture) */
    rx_nvn_texture_created(&textures[0]);
    hos_texture_letters(0), hos_texture_letters(1), hos_texture_letters(2);
    CHECK(!said[0]);
    vk = &api;
    flush_early();
    CHECK(!strcmp(said, "m7 l7 "));
    said[0] = 0;
    hos_texture_letters(0), hos_texture_letters(1);
    CHECK(!strcmp(said, "l7 "));
    return LS_DONE();
}
