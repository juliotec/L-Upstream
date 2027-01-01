// (desc_span_fast check: the part of gpu/vk/vk_texture.h tex_desc_memo.h and the cut code use, without Vulkan)
#pragma once
#include <cstdint>
namespace lsvk {
struct Texture {
    uint32_t id = 0;
    bool gpu_written = false;
    bool depth = false;
    bool color_dcc = false;
    bool dcc_shadow_live = false;
    uint32_t levels = 1;
    uint32_t touched_epoch = 0;
};
uint64_t texture_pack_generation();
inline bool texture_color_dcc_on_fast() { return true; }
inline bool is_dcc_color_texture(const Texture* t) { return texture_color_dcc_on_fast() && t && t->color_dcc; }
inline bool texture_dcc_any_shadow_live() { return true; }
inline bool texture_dcc_shadow_is_rt(const Texture*) { return false; }
inline bool texture_dcc_shadow_direct_sample_on() { return true; }
}
