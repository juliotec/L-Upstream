// (longshot) NGX's calls as vk_dlss.cpp makes them: each through the DLSS plugin's table (dlss_plugin.h). The renderer has
// none of NVIDIA's SDK. Only called where the plugin is there: dlss_built() is asked first, by every way in.
#pragma once

#include "dlss_plugin.h"

namespace lsvk {

const LsNgxApi* ngx_api();   // (vk_dlss.cpp: the plugin's table, null without one)

/// NGX's failures are 0xBAD?????: anything else is a success
inline bool ngx_failed(LsNgxResult r) { return (r & 0xFFF00000u) == LS_NGX_FAIL; }

inline LsNgxResult ngx_start(const LsNgxStart& s) { return ngx_api()->start(&s); }
inline LsNgxResult ngx_capabilities(LsNgxParams** p) { return ngx_api()->capabilities(p); }
inline LsNgxResult ngx_new_params(LsNgxParams** p) { return ngx_api()->new_params(p); }
inline void ngx_free_params(LsNgxParams* p) { ngx_api()->free_params(p); }
inline void ngx_set_int(LsNgxParams* p, const char* key, int v) { ngx_api()->set_int(p, key, v); }
inline void ngx_set_uint(LsNgxParams* p, const char* key, unsigned v) { ngx_api()->set_uint(p, key, v); }
inline void ngx_set_float(LsNgxParams* p, const char* key, float v) { ngx_api()->set_float(p, key, v); }
inline void ngx_set_resource(LsNgxParams* p, const char* key, LsNgxResource* v) { ngx_api()->set_resource(p, key, v); }
inline LsNgxResult ngx_get_int(LsNgxParams* p, const char* key, int* v) { return ngx_api()->get_int(p, key, v); }

inline LsNgxResource ngx_image(VkImageView view, VkImage image, VkFormat format, uint32_t w, uint32_t h, bool write) {
    LsNgxResource r{};
    ngx_api()->image(&r, view, image, format, w, h, write);
    return r;
}
inline LsNgxResource ngx_buffer(VkBuffer buffer, uint32_t bytes, bool write) {
    LsNgxResource r{};
    ngx_api()->buffer(&r, buffer, bytes, write);
    return r;
}

inline LsNgxResult ngx_create(VkCommandBuffer c, unsigned number, LsNgxParams* p, LsNgxFeature** f) {
    return ngx_api()->create(c, number, p, f);
}
inline LsNgxResult ngx_evaluate(VkCommandBuffer c, const LsNgxFeature* f, const LsNgxParams* p) {
    return ngx_api()->evaluate(c, f, p);
}
inline void ngx_release(LsNgxFeature* f) { ngx_api()->release(f); }

inline LsNgxCaps ngx_sr_caps(LsNgxParams* caps) {
    LsNgxCaps c{};
    ngx_api()->sr_caps(caps, &c);
    return c;
}
inline LsNgxResult ngx_sr_sizes(LsNgxParams* caps, uint32_t ow, uint32_t oh, LsDlssMode mode, LsDlssSizes* s) {
    return ngx_api()->sr_sizes(caps, ow, oh, mode, s);
}
inline LsNgxResult ngx_sr_memory(LsNgxParams* caps, uint64_t* bytes) { return ngx_api()->sr_memory(caps, bytes); }
inline LsNgxResult ngx_sr_create(VkCommandBuffer c, LsNgxParams* p, const LsDlssCreate& cp, LsNgxFeature** f) {
    return ngx_api()->sr_create(c, p, &cp, f);
}
inline LsNgxResult ngx_sr_evaluate(VkCommandBuffer c, LsNgxFeature* f, LsNgxParams* p, const LsDlssEvaluate& e) {
    return ngx_api()->sr_evaluate(c, f, p, &e);
}

inline LsNgxCaps ngx_fg_caps(LsNgxParams* caps) {
    LsNgxCaps c{};
    ngx_api()->fg_caps(caps, &c);
    return c;
}
inline LsNgxResult ngx_fg_extensions(const LsNgxStart& s, uint32_t* n, VkExtensionProperties** props) {
    return ngx_api()->fg_extensions(&s, n, props);
}
inline LsNgxResult ngx_fg_create(VkCommandBuffer c, LsNgxParams* p, const LsDlssgCreate& cp, LsNgxFeature** f) {
    return ngx_api()->fg_create(c, p, &cp, f);
}
inline LsNgxResult ngx_fg_evaluate(VkCommandBuffer c, LsNgxFeature* f, LsNgxParams* p, const LsDlssgEvaluate& e) {
    return ngx_api()->fg_evaluate(c, f, p, &e);
}

}  // namespace lsvk
