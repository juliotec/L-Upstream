/* A stand-in for the DLSS plugin (gpu/vk/dlss_plugin/dlss_plugin.cpp), nothing of NVIDIA's in it: FAKE_GOOD answers this
   build's renderer, the others are what plugin.cpp's loader must refuse. In C: dlss_plugin.h is a C interface. */
#include "gpu/vk/dlss_plugin.h"

#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

#ifdef FAKE_NO_ENTRY
EXPORT int something_else(void) { return 0; }
#else
static LsNgxResult start(const LsNgxStart* s) {
    s->log("started");
    return s->runtime_dir_count == 2 ? LS_NGX_OK : LS_NGX_INVALID_PARAMETER;
}
static LsNgxResult sr_sizes(LsNgxParams* caps, uint32_t w, uint32_t h, int32_t mode, LsDlssSizes* out) {
    (void)caps;
    out->width = w / 2, out->height = h / 2, out->max_width = w, out->max_height = h;
    return mode == LS_DLSS_PERFORMANCE ? LS_NGX_OK : LS_NGX_NOT_SUPPORTED;
}

static const LsNgxApi api = {
    .abi = LS_NGX_ABI,
#ifdef FAKE_OTHER_SIZE
    .size = sizeof(LsNgxApi) - sizeof(void*),
#else
    .size = sizeof(LsNgxApi),
#endif
    .start = start,
    .sr_sizes = sr_sizes,
};

EXPORT const LsNgxApi* longshot_dlss_api(uint32_t abi) {
#ifdef FAKE_OTHER_ABI
    return abi == LS_NGX_ABI + 1 ? &api : 0;   /* (a plugin of a later build) */
#else
    return abi == LS_NGX_ABI ? &api : 0;
#endif
}
#endif
