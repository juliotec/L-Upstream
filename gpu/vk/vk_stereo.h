// (longshot) Real 3D for the headset: a picture for each eye. Here is what of a frame belongs to the eyes:
//   the images  a picture of an eye's view (stereo_rules.h eye_image) is made with a layer for each eye: 0 the left's, 1 the right's.
//               The rest of the renderer sees one image of one layer (Texture::layers 1, Texture::eyes 2), and every view it makes of
//               it is the left's; a view of the right's is made with it. What does not know of the eyes draws, reads and copies the
//               left's
//   the camera  a draw into such images reads the left eye's copy of each buffer with the camera in it (stereo_uniforms.h)
//   the passes  a pass into such images is recorded once and run twice, by the recorder thread (vk_recorder.h "The echo"): the second
//               time into the right's, reading what is the right's in place of the left's. So are the dispatches that store into them
//               (stereo_echo.h); a copy, a clear, the Sharpness and the mods' world layer are recorded for both (vk_xfer.cpp,
//               vk_sharpen.cpp, vk_world_layer.cpp)
// What the right eye reads in place of the left's, the recorder is told in its tables (echo_tables.h): the views in right_views, the
// copies in the recording's PlaceTable.
// Off without the Stereo 3D row: then each call returns at one test, and nothing is made. The calls stand without a branch in draw(),
// begin_pass, uniform_range, create and their like: a new one would lose such a function its counts in the renderer's play profile
// until that is recorded again, which cost 0.06 ms a frame.
#pragma once

#include <atomic>
#include <cstdint>

#include "stereo_submissions.h"
#include "vk_loader.h"

namespace lsvk::rec {
class ViewTable;
}
namespace lsvk {
struct Texture;
}

namespace lsvk::stereo {

extern std::atomic<bool> started;
/// Two eyes are drawn: the one test at each place that calls here
inline bool on() { return __builtin_expect(started.load(std::memory_order_relaxed), 0); }
/// Whether an upscaler that keeps a picture's history may run, if it is wanted: not for two. (A call without a branch, for the places asked
/// at each draw)
bool one_history(bool wanted = true);
/// (Stereo 3D on and the View Third person as the run started, and the headset's session made) For the rest of the run. Before the first
/// image of the game's is made
void start();

/// Each eye's place along the camera's right, metres: left, right
struct Apart {
    float x[2] = {0, 0};
    bool operator==(const Apart&) const = default;
};
/// The places the draws from now on are made for (any thread that draws reads them)
void set_apart(const Apart& places);
Apart apart();

// ---- the submissions (stereo_submissions.h) ----

/// (the game's submitting thread) The eyes of the frame being submitted: the newest head its camera was given
Eyes eyes_now();
/// (the replay's thread, these three) A submission in its turn; its replay begins, true: textures_right_from_left before it draws; and
/// the image presented as value, once a present: its layers to show, 2 with a picture for each eye in it
void submitted(uint64_t value, const Eyes& eyes);
bool submission_begins(uint64_t value);
uint32_t picture_layers(uint64_t value, const Texture* shown);
/// (the replay's thread) No head for a while: the headset shows its flat screen, the left's picture to both eyes, and that one alone is
/// drawn, as with the row off
bool drawn_once();
/// (the replay's thread, right after a dispatch of the renderer's own that writes a picture in place of the game's: a stand-in for its
/// upscale) The same for the right eye: w, the descriptors pushed for it, with the right's views. Nothing where it writes no eye's image
void dispatch_right(VkCommandBuffer cmd, VkPipelineLayout layout, uint32_t n, const VkWriteDescriptorSet* w, uint32_t x, uint32_t y);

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
/// The right eye's view for a left eye's; any other view as it is
VkImageView right_view(VkImageView left);

// ---- what it came to ----

/// Since the last line (the threads that draw add)
struct Counts {
    std::atomic<int64_t> draws, draws_mixed;                // (into the eyes' images; of them into others at once)
    std::atomic<int64_t> made, again, gpu_wrote, no_room;   // (cameras copied, a copy used again; not copied: written by the GPU, no room)
    std::atomic<int64_t> uploads;                           // (pictures given to both eyes by the game's memory)
    std::atomic<int64_t> passes, passes_left, passes_long;  // (into the eyes' images; of them drawn for the left alone; ended early, the recorder's ring half full)
    std::atomic<int64_t> dispatches, dispatches_left;       // (that store into them; of them run for the left alone)
    std::atomic<int64_t> buffers, buffers_left;             // (written by a dispatch for each eye; that should have been, and were not)
    std::atomic<int64_t> copies, depth_again, built_again;  // (copies into both; a left depth attached before one; a draw's descriptors chosen again in its pass)
};
extern Counts counts;
/// (the replay's thread) The number of the picture being drawn: the replayed submission's
uint64_t picture();
/// (the replay's thread, at each present) The line, every 10 s
void tell();

}  // namespace lsvk::stereo
