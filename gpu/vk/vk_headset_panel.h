// (longshot) The Insert menu's panel in the headset (docs/dev/reference/headset.md#the-menus-panel), between the thread that
// presents, which lays out and draws the menu (vk_ui.cpp, settings/tick.cpp), and the headset's, which shows the panel and
// reads the laser (vk_headset.cpp, vk_headset_controls.cpp). Neither waits for the other. Its rules: headset_panel.h
// and headset_panel_move.h.
#pragma once

#include <cstdint>

#include "headset_panel_move.h"
#include "vk_headset_picture.h"

namespace lsvk::headset::panel {

// ---- the presenting thread's, each present, with headset::on() alone ----

/// The Insert menu is open now or not: whether the panel is up, and the menu's frame laid out for it
bool open(bool menu);

/// The image the panel's next picture is drawn into, of format; none while every one is in use: that picture is left out, and
/// drawn at a later present
struct Target {
    VkImage image = VK_NULL_HANDLE;
    VkImageView view = VK_NULL_HANDLE;
    VkFormat format = VK_FORMAT_UNDEFINED;
    int slot = -1;
};
bool target(Target& out);
/// It was drawn, left in TRANSFER_SRC_OPTIMAL: done when the replay's timeline reaches replay_value; with 0 (a window's present),
/// when the submit that signals what this returns is. whole false: never shown, only kept until then
VkSemaphoreSubmitInfo drawn(const Target& t, uint64_t replay_value, bool whole);

/// A spot the player gave the panel since the last call, to be kept in the settings
bool moved(headset_panel::Saved& out);
/// The panel's home again, in front of where the head looks (the Reset panel row)
void reset();

// ---- the headset's thread's ----

/// The player let the panel go there: moved() gives it to the presenting thread
void put(const headset_panel::Saved& spot);
/// reset() was called since the last call
bool reset_asked();
/// The session runs, or not: no panel then
void running(bool yes);
/// Which opening of the menu the panel is up for: another number each time, 0 none
uint64_t opening();
/// The newest picture of that opening the GPU has done, when it is newer than after: not drawn again until picture_give()
bool picture_take(uint64_t opening, uint64_t after, Picture& out);
void picture_give();

}  // namespace lsvk::headset::panel
