// (longshot) The headset's controllers (docs/dev/reference/headset.md#the-controllers): OpenXR's actions on the headset's own
// session (vk_headset.cpp), read on its thread each frame and handed to the game side as one more controller
// (lsvk_headset_pad, host/headset_pad.c). With the Headset row off none of this is called.
#pragma once

#include <vector>

#define XR_NO_PROTOTYPES
#include "../../third_party/openxr/include/openxr/openxr.h"

#include "headset_panel_move.h"
#include "headset_rules.h"

namespace lsvk::headset::controls {

/// Before the instance is made: the controllers' extensions the runtime lists, added to names
void instance_extensions(PFN_xrGetInstanceProcAddr proc, std::vector<const char*>& names);
/// The instance refused the controllers' extensions: their profiles are not offered
void no_extensions();
/// The session is made: the actions, each profile's bindings and the aim spaces, attached to it. Failing, the headset goes on
/// without its controllers (one line says why)
void make(PFN_xrGetInstanceProcAddr proc, XrInstance instance, XrSession session);
/// The laser that points at the Insert menu's panel, for the headset's thread to show: from the controller to the panel, in room
struct Laser {
    bool on = false;
    headset_rules::Vec3 from, to;
    bool sign = false;                    // (a pull there holds the panel, or would)
    headset_panel::Edges edges;           // (and which edges it sizes; none, it moves)
    headset_panel::Grab::Does holds = headset_panel::Grab::None;   // (what one does to it now)
};
/// Each frame the headset's thread ends: the actions read and the aims located at time in room, and the vibration played.
/// panel: the Insert menu's panel where it is up (headset.md#the-menus-panel), none with nullptr; a grip moves it there, a grip
/// or a trigger sizes it.
/// head: where the head is then, nullptr when that is not known
Laser frame(XrSpace room, XrTime time, headset_panel::Panel* panel, const headset_rules::Pose* head);
/// The panel was set in front of the head: what holds it lets go
void panel_set();
/// The runtime moved the room's space (a recenter), from this frame on: the aims jump
void recentred();
/// The runtime bound another controller (XR_TYPE_EVENT_DATA_INTERACTION_PROFILE_CHANGED): said in the log
void profile_changed();
/// The session stops or is over: no controllers until a frame reads them again
void stopped();

// ---- the presenting thread's, for the Insert menu ----

/// The laser as the menu's pointer: where it is on the panel's picture (its pixels), whether its press is held, and the press or
/// the let-go told by this call, one a call (headset_panel.h Told)
struct Pointer {
    bool on = false;     // (on the panel, or a press begun there still held)
    float x = 0, y = 0;
    bool held = false, pressed = false, released = false;
    bool lost = false;   // (released with the controller, or its aim, gone: no click)
    float wheel = 0;     // (the right stick's, in a mouse wheel's notches, up over 0)
};
Pointer pointer();
/// A controller's Menu button, or the right stick's click, was held since the last call: the Insert menu opens or closes. typing:
/// a text field has the keys, or a Keybind listens: the stick's hold does nothing then
bool menu_held(bool typing);

}  // namespace lsvk::headset::controls
