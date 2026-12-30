// The menu's pointer while its panel is up (vk_ui.cpp laser_pointer, laser_gone): the headset's laser over the mouse's reading,
// a present at a time. The two never take each other's drag, a Keybind for a key takes no laser press as its key, and a drag the
// menu closed in, or that lost its panel, lets the button go where the laser was, as no click. The laser touches, the mouse never.
#include <atomic>
#include <cstdint>
#include <utility>
#include "check.h"

#include "gpu/vk/headset_panel.h"
#include "gpu/vk/ui_draw.h"

namespace lsvk {
namespace headset {
namespace controls {
struct Pointer { bool on, held, pressed, released; float x, y, wheel; bool lost = false; };   // (vk_headset_controls.h's)
Pointer now{};
Pointer pointer() { return now; }
}  // namespace controls
namespace panel {
uint64_t open = 0;
uint64_t opening() { return open; }
}  // namespace panel
}  // namespace headset
// (vk_ui.cpp's own)
static bool laser_last = false, laser_down = false, pad_last = false;
static headset_panel::Turn pointer_turn;
static uint64_t panel_opening = 0;
static std::atomic<uint32_t> asked{0};
#include "cut/headset_laser_pointer.inc"
}  // namespace lsvk

namespace {
using namespace lsvk;
constexpr uint32_t kLeft = LS_UI_BUTTON_LEFT;

/// The mouse at 10, 10, its left button held or not, as ui_tick has read it before the laser's turn
LsUiInput mouse(bool held = false) {
    LsUiInput in{};
    in.flags = LS_UI_IN_POINTER_IN, in.pointer[0] = in.pointer[1] = 10, in.buttons = held ? kLeft : 0;
    return in;
}
/// One present: the laser as the headset's thread read it, over the mouse
LsUiInput present(headset::controls::Pointer laser, bool mouse_used = false, bool mouse_held = false, bool hosting = true) {
    headset::controls::now = laser;
    LsUiInput in = mouse(mouse_held);
    laser_pointer(in, hosting, mouse_used, mouse_held);
    return in;
}
/// The menu just opened on the panel, nothing listening
void opened() { headset::panel::open++, asked = 0, laser_down = false; }
bool at(const LsUiInput& in, float x, float y) { return in.pointer[0] == x && in.pointer[1] == y; }
}  // namespace

TEST_CASE("the laser's click is the menu's, at the laser's place") {
    opened();
    const LsUiInput in = present({true, true, true, false, 700, 500, 0});
    CHECK_MESSAGE((in.buttons == kLeft && in.pressed == kLeft), "pulled: expected the left button pressed and held");
    CHECK_MESSAGE(at(in, 700, 500), "expected the pointer at the laser's 700, 500");
    CHECK_MESSAGE(present({true, false, false, true, 700, 500, 0}).released == kLeft, "let go: expected the button let go");
}

TEST_CASE("the laser touches, so its press may drag the page; the mouse never does") {
    opened();
    CHECK_MESSAGE((present({true, true, true, false, 700, 500, 0}).flags & LS_UI_IN_TOUCH) != 0, "the laser's press: expected a touch");
    CHECK_MESSAGE((present({true, false, false, true, 700, 500, 0}).flags & LS_UI_IN_TOUCH) != 0, "its let-go: expected a touch");
    CHECK_MESSAGE((present({true, false, false, false, 700, 500, 0}, true).flags & LS_UI_IN_TOUCH) == 0, "the mouse moved: expected no touch");
    CHECK_MESSAGE((present({true, false, false, false, 700, 500, 0}, true, true).flags & LS_UI_IN_TOUCH) == 0, "the mouse's press: expected no touch");
}

TEST_CASE("a press let go because its controller, its page or its panel went away is no click") {
    const auto off_panel = [](const LsUiInput& in) {
        return in.released == kLeft && (in.flags & LS_UI_IN_POINTER_IN) == 0 && (in.flags & LS_UI_IN_TOUCH) != 0;
    };
    const auto pulled = [] { opened(), present({true, true, true, false, 700, 500, 0}); };
    pulled();
    CHECK_MESSAGE((present({true, false, false, true, 700, 500, 0}).flags & LS_UI_IN_POINTER_IN) != 0, "let go by hand: expected it on the menu, a click");
    pulled();
    CHECK_MESSAGE(off_panel(present({true, false, false, true, 700, 500, 0, true})), "the controller away: expected a touch let go off the menu");
    pulled();
    CHECK_MESSAGE(off_panel(present({true, true, false, false, 700, 500, 0}, false, false, false)), "the page gone: expected a touch let go off the menu");
    pulled();
    LsUiInput in = mouse();
    laser_gone(in);
    CHECK_MESSAGE(off_panel(in), "the panel gone: expected a touch let go off the menu");
}

TEST_CASE("a Keybind that listens for a key takes no laser press; one for a controller's button leaves the laser its clicks") {
    opened();
    asked = LS_UI_OUT_LISTENS;
    const LsUiInput key = present({true, true, true, false, 700, 500, 1});
    CHECK_MESSAGE((key.buttons == 0 && key.pressed == 0 && key.wheel[1] == 0), "a key listened for: expected no button and no wheel to bind");
    CHECK_MESSAGE((key.nav & LS_UI_NAV_BACK) != 0, "a key listened for: expected the press to stop the Keybind");
    opened();
    asked = LS_UI_OUT_LISTENS | LS_UI_OUT_LISTENS_PAD;
    CHECK_MESSAGE(present({true, true, true, false, 700, 500, 0}).pressed == kLeft, "a controller's button listened for: expected the laser's click");
}

TEST_CASE("a laser's drag ends where the laser was, once, as the menu closes or its panel goes") {
    for (const bool page_gone : {true, false}) {
        CAPTURE(page_gone);
        opened();
        present({true, true, true, false, 700, 500, 0});
        const auto end = [&] {
            if (page_gone) return present({true, true, false, false, 710, 500, 0}, false, false, false);
            LsUiInput in = mouse();
            laser_gone(in);
            return in;
        };
        const LsUiInput in = end();
        CHECK_MESSAGE((in.released == kLeft && in.buttons == 0), "expected the button let go");
        CHECK_MESSAGE(at(in, 700, 500), "expected it let go at 700, 500, not at the mouse");
        const LsUiInput after = end();
        CHECK_MESSAGE((after.released == 0 && at(after, 10, 10)), "the next present: expected the mouse's alone");
    }
}

TEST_CASE("the laser and the mouse take turns, never in the other's drag") {
    opened();
    const LsUiInput moved = present({true, false, false, false, 700, 500, 0}, true, false);
    CHECK_MESSAGE(at(moved, 10, 10), "the mouse moved, the laser at rest: expected the pointer the mouse's");
    const LsUiInput mouse_drag = present({true, true, true, false, 900, 500, 0}, true, true);
    CHECK_MESSAGE((at(mouse_drag, 10, 10) && mouse_drag.buttons == kLeft && mouse_drag.pressed == 0), "the trigger pulled in the mouse's drag: expected the drag the mouse's");
    opened();
    present({true, true, true, false, 700, 500, 0});
    const LsUiInput laser_drag = present({true, true, false, false, 720, 500, 0}, true, true);
    CHECK_MESSAGE((at(laser_drag, 720, 500) && laser_drag.buttons == kLeft), "the mouse moved in the laser's drag: expected the drag the laser's");
    present({true, false, false, true, 720, 500, 0});
    present({true, false, false, false, 720, 500, 0}, true, false);
    opened();
    CHECK_MESSAGE(at(present({true, false, false, false, 720, 500, 0}), 720, 500), "the menu opened again: expected the pointer the laser's");
}
