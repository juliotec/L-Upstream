// (longshot) Real 3D for the headset: a picture for each eye. Here is what of a frame belongs to the eyes:
//   the images  a picture of an eye's view (stereo_rules.h eye_image) is made with a layer for each eye: 0 the left's, 1 the right's.
//               The rest of the renderer sees one image of one layer (Texture::layers 1, Texture::eyes 2), and every view it makes of
//               it is the left's; a view of the right's is made with it. What does not know of the eyes draws, reads and copies the
//               left's
//   the camera  a draw into such images reads the left eye's copy of each buffer with the camera in it (stereo_uniforms.h)
// What the right eye's pass reads in place of the left's, the recorder is told in its tables (echo_tables.h): the views in
// right_views, the copies in the recording's PlaceTable.
// Off until start(), which nothing calls yet: then each call returns at one test, and nothing is made. The calls stand
// without a branch in draw(), uniform_range, create and their like: a new one would lose such a function its counts in the renderer's
// play profile until that is recorded again, which cost 0.06 ms a frame.
#pragma once

#include <atomic>
#include <cstdint>

#include "vk_loader.h"

namespace lsvk::rec {
class ViewTable;
}

namespace lsvk::stereo {

extern std::atomic<bool> started;
/// Two eyes are drawn: the one test at each place that calls here
inline bool on() { return __builtin_expect(started.load(std::memory_order_relaxed), 0); }
/// For the rest of the run. Before the first image of the game's is made
void start();

/// Each eye's place along the camera's right, metres: left, right
struct Apart {
    float x[2] = {0, 0};
    bool operator==(const Apart&) const = default;
};
/// The places the draws from now on are made for (any thread that draws reads them)
void set_apart(const Apart& places);
Apart apart();

// ---- the eyes' images ----

/// (vk_texture.cpp, for each image about to be made) How many eyes it has a layer for: 2, or 1
uint32_t eyes_of(const VkImageCreateInfo& ci, bool as_target, bool sparse);
inline bool two(uint32_t eyes) { return eyes == 2; }
/// Its key in the render targets' pool, from its create info's. An array of two layers has the same create info, and neither may be
/// given the other's image: the views kept with the one have twins, with the other none
inline uint64_t pool_key(uint64_t key, uint32_t eyes) { return key ^ (uint64_t)(eyes - 1) << 63; }
/// An image is there, and is gone (any thread; asked of every image)
void image_made(VkImage image, uint32_t eyes);
void image_gone(VkImage image);
/// Whether a picture of w x h is an eye's view, by its size alone: a camera's block says which it is for
bool eye_size(uint32_t w, uint32_t h);

/// The right eye's view for each left eye's. Made by start(), never let go; null when off
extern rec::ViewTable* right_views;

// ---- what it came to ----

/// Since the last line (the threads that draw add)
struct Counts {
    std::atomic<int64_t> draws, draws_mixed;                // (into the eyes' images; of them into others at once)
    std::atomic<int64_t> made, again, gpu_wrote, no_room;   // (cameras copied, a copy used again; not copied: written by the GPU, no room)
    std::atomic<int64_t> uploads;                           // (pictures given to both eyes by the game's memory)
};
extern Counts counts;
/// (the render thread, at each present) The line, every 10 s
void tell();

}  // namespace lsvk::stereo
