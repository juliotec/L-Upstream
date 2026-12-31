/* The console's DLSS for a game (host/nvn_dlss.h): what an evaluation reads and writes, and the sizes a game is told to draw at. */
#include "host/nvn_dlss.h"
#include <stdio.h>
static int bad;
#define CHECK(x) do { if (!(x)) bad++, printf("line %d: %s\n", __LINE__, #x); } while (0)
static int is(const NVNcopyRegion *r, int x, int y, int w, int h) {
    return r->xoffset == x && r->yoffset == y && r->width == w && r->height == h && r->zoffset == 0 && r->depth == 1;
}
int main(void) {
    const nvn_dlss_network n = {0, NVN_DLSS_QUALITY, 0, 1920, 1080, 0};
    const int in[2] = {1920, 1080}, out[2] = {1920, 1080};
    NVNcopyRegion a, b;
    nvn_dlss_params p = {0};
    p.size[0] = 1280, p.size[1] = 720;
    CHECK(nvn_dlss_regions(&p, &n, in, out, &a, &b) && is(&a, 0, 0, 1280, 720) && is(&b, 0, 0, 1920, 1080));   /* the part drawn, to the whole picture */
    p.input_base[0] = 960, p.output_base[1] = 540;
    CHECK(nvn_dlss_regions(&p, &n, in, out, &a, &b) && is(&a, 960, 0, 960, 720) && is(&b, 0, 540, 1920, 540));   /* never past a texture's end */
    p = (nvn_dlss_params){0};
    CHECK(nvn_dlss_regions(&p, &n, (int[2]){1280, 720}, out, &a, &b) && is(&a, 0, 0, 1280, 720));   /* no size given: all of it */
    p.input_base[0] = 1920;
    CHECK(!nvn_dlss_regions(&p, &n, in, out, &a, &b));
    p.input_base[0] = -1;
    CHECK(!nvn_dlss_regions(&p, &n, in, out, &a, &b));
    int best[2], most[2], least[2];
    nvn_dlss_sizes(NVN_DLSS_PERFORMANCE, 3840, 2160, best, most, least);
    CHECK(best[0] == 1920 && best[1] == 1080 && most[0] == 3840 && least[1] == 1080);
    nvn_dlss_sizes(NVN_DLSS_QUALITY, 1920, 1080, best, most, least);
    CHECK(best[0] == 1280 && best[1] == 720 && least[0] == 960);
    nvn_dlss_sizes(NVN_DLSS_ULTRA_PERFORMANCE, 3840, 2160, best, most, least);
    CHECK(best[0] == 1280 && least[0] == 1280);
    nvn_dlss_sizes(99, 1920, 1080, best, most, least);
    CHECK(best[0] == 1280);   /* a level of a later SDK */
    return bad != 0;
}
