// (longshot) The headset (docs/dev/reference/headset.md): OpenXR on the renderer's own device, on a queue of its own. Everything the rest of the
// renderer calls is here. Off unless the Headset row was on at the start: then each call returns at one test, no OpenXR library is
// opened, no thread is started and the instance and the device are made as without it.
#pragma once

#include <atomic>
#include <cstdint>
#include <vector>

#include "stereo_submissions.h"
#include "vk_loader.h"

namespace lsvk::headset {

/// The headset's session is there: from start() until it is closed or lost. All the rest of the renderer asks
extern std::atomic<bool> on_flag;
inline bool on() { return __builtin_expect(on_flag.load(std::memory_order_relaxed), 0); }

/// Before vkCreateInstance and before vkCreateDevice: what the runtime asks for, added to want (have: what the PC's Vulkan offers)
void instance_extensions(std::vector<const char*>& want, const std::vector<VkExtensionProperties>& have);
void device_extensions(std::vector<const char*>& want, const std::vector<VkExtensionProperties>& have);
/// Before vkCreateDevice, after device_extensions: which queue of the replay's family (family_queues of them, taken already in use)
/// the device makes for the session's own, -1 none (the row off, the start given up, or no queue to spare)
int own_queue(uint32_t family_queues, uint32_t taken);
/// The renderer starts (the device's own start-up submits, which take no lock, are done): the session and its thread
void start();
/// The game closes: the session ended, its thread joined
void close();

/// (Third person) The pose a picture was drawn with, as the game's fill told it (lsvk_headset_drawn): pose 0 none (the game's own
/// camera), and the projection's P00 and P11 it was drawn with
struct Stamp {
    uint64_t pose = 0;
    float p00 = 0, p11 = 0;
};
/// The stamp for the picture the game presents now: the newest fill's, none with the headset off or when it is older than a
/// picture of play can be (a load, a screen with no camera). The game's presenting thread
Stamp stamp_now();

/// What a submission of the newest fill's frame leaves out at the picture's top (unseen_rows.h: a share of its height); 0 when
/// stamp_now has none
float left_out_drawn();
/// (a picture for each eye, vk_stereo.h) The eyes to draw a submission of that frame with: its pose's, as the headset will pose the
/// picture (HeadPose::eye_x); none when stamp_now has none
stereo::Eyes eyes_drawn();

/// The picture the game presents (in GENERAL); layers: 1, or 2: the left eye's and the right's, each drawn from its eye's place
/// sideways of the head's pose (vk_headset.cpp HeadPose::eye_x); head: its stamp (stamp_now at its present)
struct Source {
    VkImage image;
    uint32_t w, h, layers;
    const int* crop;
    Stamp head = {};
};
/// Copied for the headset, recorded into the frame's own recording, which signals the replay's timeline at value
void present(VkCommandBuffer cmd, const Source& src, uint64_t value);

}  // namespace lsvk::headset
