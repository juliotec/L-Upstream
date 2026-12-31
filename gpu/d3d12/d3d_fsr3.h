// (longshot) AMD FSR 3.1's upscaler on the Direct3D 12 back end (d3d_fsr3.cpp; docs/d3d12.md section 9): AMD's vendored passes,
// as the Vulkan back end compiled them (gpu/vk/vk_fsr3.cpp), drawing on the temporal chain in Intel XeSS's place
#pragma once

#include "d3d_internal.h"

namespace d3d {

/// What FSR 3.1 takes from the chain (d3d_temporal.cpp): the colour as XeSS takes it, the depth reversed (1 at the near plane), the
/// motion in render pixels towards the frame before, the jitter not in it: all three NON_PIXEL_SHADER_RESOURCE; output an
/// RGBA16F image in UNORDERED_ACCESS
struct Fsr3Frame {
    ID3D12Resource *color = nullptr, *depth = nullptr, *motion = nullptr, *output = nullptr;
    uint32_t render_w = 0, render_h = 0;
    float jitter[2]{};        // in render pixels
    uint32_t phases = 8;      // the length of the jitter's sequence
    float projection[16]{};   // the scene camera's, without its jitter (scene_camera.h's order)
    bool reset = false;
};

/// (replay_mu) The passes and the images for these sizes. dynamic: the render size changes from frame to frame (Render resolution
/// at Auto), so the images are made as large as it can get. in_w x in_h: the size the inputs are to be made at. 1 ready, 2
/// made just now (a new history), 0 not this frame (why says it), -1 never (why says it)
int fsr3_prepare(uint32_t rw, uint32_t rh, uint32_t ow, uint32_t oh, bool dynamic, uint32_t* in_w, uint32_t* in_h, const char** why);
/// (replay_mu, after fsr3_prepare) One frame's passes recorded on the open list. false: not recorded whole
bool fsr3_execute(const Fsr3Frame& f);
/// (replay_mu) The images let go, released once the GPU is past them (all: no more passes to come; else only those it passed)
void fsr3_tidy(bool all);

}  // namespace d3d
