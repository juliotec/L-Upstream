// The game's own rendering in the renderer (game_renderer.h: what its package gives and may ask for): the moments it is
// called at. With no package renderer, or for a program the package did not name, a call here is one test.
#pragma once

#include "game_renderer.h"
#include "vk_shader.h"

/// The call the package is in: what its services record into and read from
struct LsWork {
    VkCommandBuffer cmd = VK_NULL_HANDLE;
    const lsvk::NvnState* state = nullptr;
    const lsvk::Program* program = nullptr;
    const struct LsMotionTarget* target = nullptr;   // (motion: what is drawn into)
    bool drawing = false, drew = false, reads = false;   // (a render pass is open; one was; words were copied for the CPU)
};
/// The motion image and what is drawn into it goes by
struct LsMotionTarget {
    VkImageView motion, depth;
    VkSampler point;
    const float *camera, *camera_before;   // (view-projections, row major: this frame's as drawn, the last one's without its jitter)
    const float* jitter;
    uint32_t width, height;
};

namespace lsvk::game_renderer {

/// Once, the device made: takes the running game's (LsVkHost.game_renderer), if it has one and it can run here
void begin();
/// The game has rendering of its own, and it runs
bool running();
/// The game submits work, on its thread: what the package wants known by the dispatches in it
LsState submitted();
/// A buffer of the GPU's own (none: buffer 0), and its end, once the GPU has passed what may use it
LsBuffer make_buffer(uint64_t bytes);
void free_buffer(LsBuffer b);
inline VkBuffer handle(const LsBuffer& b) { return reinterpret_cast<VkBuffer>(b.buffer); }

/// The program is one the package named (game_shaders.h Role::Own)
inline bool named(const Program& p) { return program_roles(p) & game_shaders::bit(game_shaders::Role::Own); }

/// A dispatch of the game's, told to the package at its three moments. Each says whether the dispatch goes on
class Dispatch {
public:
    Dispatch(const NvnState& s, const Program& p, uint64_t indirect, const LsState& state) {
        if (named(p)) [[unlikely]] look_up(s, p, indirect, state);
    }
    bool found(VkCommandBuffer cmd) { return !told_ || tell(cmd, LS_DISPATCH_FOUND); }
    bool before(VkCommandBuffer cmd) { return !told_ || tell(cmd, LS_DISPATCH_BEFORE); }
    void after(VkCommandBuffer cmd) { if (told_) tell(cmd, LS_DISPATCH_AFTER); }

private:
    void look_up(const NvnState& s, const Program& p, uint64_t indirect, const LsState& state);
    bool tell(VkCommandBuffer cmd, int moment);
    bool told_ = false;
    LsWork work_;
    LsProgram program_;
};

/// A named program drew into `depth`, of the scene's size
void drawn(const NvnState& s, const Program& p, const void* depth);
/// The motion image has everything else in it. True: the package drew into it
bool motion(VkCommandBuffer cmd, const LsMotionTarget& target, const LsMotion& frame);

} // namespace lsvk::game_renderer
