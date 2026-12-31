// (longshot) The characters' own motion for Intel XeSS and XeSS Frame Generation on the Direct3D 12 back end (d3d_actor.cpp,
// docs/d3d12.md section 9): the Vulkan back end's actor motion (gpu/vk/vk_temporal.cpp actor_motion). All under replay_mu.
#pragma once

#include "d3d_draw.h"

namespace d3d {

/// (d3d_draw.cpp draw_one, while the frame chain is on) A draw into a scene-sized target: kept with its pose as the draw reads it
/// (its origin and its bones) when it is a skinned one that writes depth
void actor_note(const State& s, uint64_t program, const DrawArgs& a, const Target* depth);

/// What the frame chain gives the characters' motion at the gameplay upscale
struct ActorPass {
    const Target* scene_depth = nullptr;   // (the draws into this depth target alone)
    ID3D12Resource* depth = nullptr;       // the scene's depth as dlss_prep.comp wrote it (R32F), in PIXEL_SHADER_RESOURCE
    ID3D12Resource* motion = nullptr;      // the camera's motion (RG16F), in RENDER_TARGET: the characters' drawn over it
    uint32_t width = 0, height = 0;        // the render size
    const float* current = nullptr;        // this frame's camera as drawn (row major, its jitter in it)
    const float* before = nullptr;         // the frame before's, its jitter taken off
    float jitter[2]{};                     // this frame's, in clip space
    bool history = false;                  // the engine has the frame before
    int64_t last = 0;                      // the presents counted when the engine drew it: the poses to pair with are of then
};
/// The characters' motion drawn over the camera's, each with its pose of this frame and the frame before's; the poses kept for
/// the next frame. Returns the draws drawn. It records on the open list itself: the caller calls list_state_lost() after it
int actor_draw(const ActorPass& k);

/// The chain turned off or failed: the draws and poses kept are let go
void actor_forget();
/// The skinned draws noted for a frame whose upscale is over, drawn or not: the next frame's are its own
void actor_frame_done();

}  // namespace d3d
