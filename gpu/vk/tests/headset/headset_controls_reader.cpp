// The headset's controllers as the renderer reads them (vk_headset_controls.cpp, its own code: make and frame) against a
// small OpenXR of this check's: the Steam Frame's profile offered and bound, one of its paths held at a time, and the hand's
// buttons the export hands the game (LsVkHeadsetPad) checked against the Frame's table in docs/dev/reference/headset.md,
// written here apart from headset_controls.h. Each press its own bit on its own hand, each let go again, the grips none. And
// what is the Insert menu's: the Menu button or the right stick's click held, the laser's trigger on the menu's panel.
#include "check.h"
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <map>
#include <mutex>
#include <set>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#include "headset_panel.h"
#include "vk_headset_controls.h"
#include "cut/headset_controls.inc"

namespace lsvk {   // (vk_internal.h's log, which the reader writes to)
enum LogLevel : int { log_error, log_warn, log_info, log_debug, log_trace };
void logf(const char*, ...) {}
void logf_at(LogLevel, const char*, ...) {}
}  // namespace lsvk

#include "cut/headset_controls_reader.inc"

namespace {

constexpr const char* kFrame = "/interaction_profiles/valve/frame_controller_valve";

// The runtime: paths by number (1 on), actions by number (1 on), each profile's bindings as suggested, the paths held
std::vector<std::string> paths;
std::vector<std::string> action_names;
std::map<std::string, std::vector<std::pair<uint64_t, std::string>>> suggested;
std::set<std::string> held;
float pull = 0, stick_up = 0;   // (the right hand's trigger and stick)
bool away = false;               // (the right controller off: every one of its actions inactive)
bool aimed = false;             // (the hands tracked: at the room's middle, pointing straight ahead)

XrPath path_number(const std::string& s) {
    for (size_t i = 0; i < paths.size(); i++)
        if (paths[i] == s) return (XrPath)(i + 1);
    paths.push_back(s);
    return (XrPath)paths.size();
}
const std::string& path_text(XrPath p) { return paths.at((size_t)p - 1); }
uint64_t action_number(XrAction a) { return (uint64_t)(uintptr_t)a; }

XrResult XRAPI_CALL x_enumerate(const char*, uint32_t cap, uint32_t* n, XrExtensionProperties* props) {
    *n = 1;
    if (cap) std::strcpy(props[0].extensionName, "XR_VALVE_frame_controller_interaction");
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_string_to_path(XrInstance, const char* s, XrPath* p) { return *p = path_number(s), XR_SUCCESS; }
XrResult XRAPI_CALL x_path_to_string(XrInstance, XrPath p, uint32_t cap, uint32_t* n, char* out) {
    const std::string& s = path_text(p);
    *n = (uint32_t)s.size() + 1;
    if (cap >= *n) std::memcpy(out, s.c_str(), *n);
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_create_action_set(XrInstance, const XrActionSetCreateInfo*, XrActionSet* s) {
    return *s = (XrActionSet)(uintptr_t)1, XR_SUCCESS;
}
XrResult XRAPI_CALL x_create_action(XrActionSet, const XrActionCreateInfo* ci, XrAction* a) {
    action_names.push_back(ci->actionName);
    return *a = (XrAction)(uintptr_t)action_names.size(), XR_SUCCESS;
}
XrResult XRAPI_CALL x_suggest(XrInstance, const XrInteractionProfileSuggestedBinding* sb) {
    auto& list = suggested[path_text(sb->interactionProfile)];
    for (uint32_t i = 0; i < sb->countSuggestedBindings; i++)
        list.push_back({action_number(sb->suggestedBindings[i].action), path_text(sb->suggestedBindings[i].binding)});
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_attach(XrSession, const XrSessionActionSetsAttachInfo*) { return XR_SUCCESS; }
XrResult XRAPI_CALL x_create_space(XrSession, const XrActionSpaceCreateInfo*, XrSpace* s) {
    return *s = (XrSpace)(uintptr_t)1, XR_SUCCESS;
}
XrResult XRAPI_CALL x_locate(XrSpace, XrSpace, XrTime, XrSpaceLocation* l) {
    l->locationFlags = aimed ? XR_SPACE_LOCATION_ORIENTATION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT | XR_SPACE_LOCATION_POSITION_VALID_BIT : 0;
    l->pose = {{0, 0, 0, 1}, {0, 0, 0}};
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_sync(XrSession, const XrActionsSyncInfo*) { return XR_SUCCESS; }
// (a boolean action on one hand: active where the Frame binds it on that hand, pressed while one of its paths is held)
XrResult XRAPI_CALL x_bool(XrSession, const XrActionStateGetInfo* gi, XrActionStateBoolean* st) {
    const std::string hand = path_text(gi->subactionPath) + "/";
    st->isActive = XR_FALSE, st->currentState = XR_FALSE;
    for (const auto& [action, at] : suggested[kFrame])
        if (action == action_number(gi->action) && at.compare(0, hand.size(), hand) == 0 && !(away && hand == "/user/hand/right/")) {
            st->isActive = XR_TRUE;
            if (held.count(at)) st->currentState = XR_TRUE;
        }
    return XR_SUCCESS;
}
/// Whether gi asks the right hand's input at a path of this end
bool right_hands(const XrActionStateGetInfo* gi, const char* end) {
    if (away) return false;
    for (const auto& [action, at] : suggested[kFrame])
        if (action == action_number(gi->action) && at == std::string("/user/hand/right/") + end)
            return path_text(gi->subactionPath) == "/user/hand/right";
    return false;
}
XrResult XRAPI_CALL x_float(XrSession, const XrActionStateGetInfo* gi, XrActionStateFloat* st) {
    st->isActive = right_hands(gi, "input/trigger/value"), st->currentState = st->isActive ? pull : 0;
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_vector(XrSession, const XrActionStateGetInfo* gi, XrActionStateVector2f* st) {
    st->isActive = right_hands(gi, "input/thumbstick"), st->currentState = {0, st->isActive ? stick_up : 0};
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_haptic(XrSession, const XrHapticActionInfo*, const XrHapticBaseHeader*) { return XR_SUCCESS; }
XrResult XRAPI_CALL x_stop(XrSession, const XrHapticActionInfo*) { return XR_SUCCESS; }
XrResult XRAPI_CALL x_profile(XrSession, XrPath, XrInteractionProfileState* ps) {
    return ps->interactionProfile = path_number(kFrame), XR_SUCCESS;
}

XrResult XRAPI_CALL x_proc(XrInstance, const char* name, PFN_xrVoidFunction* f) {
    static const std::map<std::string, PFN_xrVoidFunction> calls = {
        {"xrEnumerateInstanceExtensionProperties", (PFN_xrVoidFunction)x_enumerate},
        {"xrStringToPath", (PFN_xrVoidFunction)x_string_to_path},
        {"xrPathToString", (PFN_xrVoidFunction)x_path_to_string},
        {"xrCreateActionSet", (PFN_xrVoidFunction)x_create_action_set},
        {"xrCreateAction", (PFN_xrVoidFunction)x_create_action},
        {"xrSuggestInteractionProfileBindings", (PFN_xrVoidFunction)x_suggest},
        {"xrAttachSessionActionSets", (PFN_xrVoidFunction)x_attach},
        {"xrCreateActionSpace", (PFN_xrVoidFunction)x_create_space},
        {"xrLocateSpace", (PFN_xrVoidFunction)x_locate},
        {"xrSyncActions", (PFN_xrVoidFunction)x_sync},
        {"xrGetActionStateBoolean", (PFN_xrVoidFunction)x_bool},
        {"xrGetActionStateFloat", (PFN_xrVoidFunction)x_float},
        {"xrGetActionStateVector2f", (PFN_xrVoidFunction)x_vector},
        {"xrApplyHapticFeedback", (PFN_xrVoidFunction)x_haptic},
        {"xrStopHapticFeedback", (PFN_xrVoidFunction)x_stop},
        {"xrGetCurrentInteractionProfile", (PFN_xrVoidFunction)x_profile},
    };
    const auto it = calls.find(name);
    *f = it == calls.end() ? nullptr : it->second;
    return it == calls.end() ? XR_ERROR_FUNCTION_UNSUPPORTED : XR_SUCCESS;
}

// The session made once: the Frame's extension listed, the actions made and bound, the profile named
void start() {
    static bool started = false;
    if (started) return;
    started = true;
    std::vector<const char*> names;
    lsvk::headset::controls::instance_extensions(x_proc, names);
    REQUIRE(names.size() == 1);
    lsvk::headset::controls::make(x_proc, (XrInstance)(uintptr_t)1, (XrSession)(uintptr_t)1);
    REQUIRE(suggested.count(kFrame));
    lsvk::headset::controls::profile_changed();
}

// One frame with these paths held, the Insert menu's panel up at panel or not: what the export would hand the game
LsVkHeadsetPad read(std::set<std::string> now, const lsvk::headset_rules::Pose* panel = nullptr) {
    held = std::move(now);
    lsvk::headset::controls::frame((XrSpace)(uintptr_t)1, 1, panel);
    std::lock_guard lk(lsvk::headset::controls::mu);
    return lsvk::headset::controls::shared;
}

}  // namespace

TEST_CASE("each of the Frame's buttons, pressed and let go, is its own bit on its own hand") {
    start();
    // (docs/dev/reference/headset.md, the Steam Frame's table)
    static const struct { const char* path; int hand; uint32_t bit; } presses[] = {
        {"/user/hand/right/input/a/click", 1, LSVK_HAND_LOWER},
        {"/user/hand/right/input/b/click", 1, LSVK_HAND_UPPER},
        {"/user/hand/right/input/x/click", 1, LSVK_HAND_WEST},
        {"/user/hand/right/input/y/click", 1, LSVK_HAND_NORTH},
        {"/user/hand/right/input/shoulder/click", 1, LSVK_HAND_SHOULDER},
        {"/user/hand/right/input/thumbstick/click", 1, LSVK_HAND_STICK},
        {"/user/hand/left/input/dpad_up/click", 0, LSVK_HAND_UP},
        {"/user/hand/left/input/dpad_right/click", 0, LSVK_HAND_RIGHT},
        {"/user/hand/left/input/dpad_down/click", 0, LSVK_HAND_DOWN},
        {"/user/hand/left/input/dpad_left/click", 0, LSVK_HAND_LEFT},
        {"/user/hand/left/input/view/click", 0, LSVK_HAND_VIEW},
        {"/user/hand/left/input/shoulder/click", 0, LSVK_HAND_SHOULDER},
        {"/user/hand/left/input/thumbstick/click", 0, LSVK_HAND_STICK},
    };
    for (const auto& p : presses) {
        CAPTURE(p.path);
        const LsVkHeadsetPad down = read({p.path});
        CHECK(down.hand[p.hand].buttons == p.bit);
        CHECK(down.hand[1 - p.hand].buttons == 0);
        const LsVkHeadsetPad up = read({});
        CHECK(up.hand[0].buttons == 0);
        CHECK(up.hand[1].buttons == 0);
    }
    // (all of a hand's at once: every bit, none twice)
    std::set<std::string> left, right;
    uint32_t want[2] = {};
    for (const auto& p : presses) (p.hand ? right : left).insert(p.path), want[p.hand] |= p.bit;
    CHECK(read(left).hand[0].buttons == want[0]);
    CHECK(read(right).hand[1].buttons == want[1]);
}

TEST_CASE("the Frame's Menu button: Plus once it is let go, the Insert menu's when held") {
    start();
    const std::set<std::string> menu = {"/user/hand/right/input/menu/click"};
    const auto wait = [](int ms) { std::this_thread::sleep_for(std::chrono::milliseconds(ms)); };
    read({});
    lsvk::headset::controls::menu_held(false);
    const LsVkHeadsetPad down = read(menu), up = read({});
    CHECK_MESSAGE(down.hand[1].buttons == 0, "pressed: expected nothing yet (it may be a hold)");
    CHECK_MESSAGE(up.hand[1].buttons == LSVK_HAND_MENU, "let go: expected Plus");
    CHECK_MESSAGE(up.hand[0].buttons == 0, "let go: expected nothing of the other hand");
    wait(120);
    CHECK_MESSAGE(read({}).hand[1].buttons == 0, "120 ms after: expected Plus let go");
    CHECK_MESSAGE(!lsvk::headset::controls::menu_held(false), "a tap: expected the Insert menu left alone");
    read(menu), wait(520);
    CHECK_MESSAGE(read(menu).hand[1].buttons == 0, "held: expected no Plus");
    CHECK_MESSAGE(lsvk::headset::controls::menu_held(false), "held half a second: expected the Insert menu asked for");
    CHECK_MESSAGE(!lsvk::headset::controls::menu_held(false), "expected it asked for once");
    CHECK_MESSAGE(read({}).hand[1].buttons == 0, "a hold let go: expected no Plus");
    read(menu), wait(520);
    read(menu), wait(1100);
    CHECK_MESSAGE(!lsvk::headset::controls::menu_held(false), "a hold nobody asked about for over a second: expected it dropped");
}

TEST_CASE("the right stick's click: the game's at once, the Insert menu's when held by itself") {
    start();
    const std::string stick = "/user/hand/right/input/thumbstick/click", left_stick = "/user/hand/left/input/thumbstick/click";
    const auto wait = [](int ms) { std::this_thread::sleep_for(std::chrono::milliseconds(ms)); };
    const auto asked = [] { return lsvk::headset::controls::menu_held(false); };
    const auto pressed = [](const LsVkHeadsetPad& p) { return p.hand[1].buttons == LSVK_HAND_STICK; };
    read({}), asked();
    CHECK_MESSAGE(pressed(read({stick})), "pressed: expected the game to have it at once");
    wait(300);
    CHECK_MESSAGE(pressed(read({stick})), "held 0.3 s: expected the game to have it still");
    CHECK_MESSAGE(read({}).hand[1].buttons == 0, "let go: expected it let go for the game");
    CHECK_MESSAGE(!asked(), "a press of 0.3 s: expected the Insert menu left alone");

    read({stick}), wait(520);
    CHECK_MESSAGE(pressed(read({stick})), "held half a second, the menu not asked for yet: expected the game to have it still");
    CHECK_MESSAGE(asked(), "held half a second: expected the Insert menu asked for");
    CHECK_MESSAGE(read({stick}).hand[1].buttons == 0, "still held, the menu asked for: expected it let go for the game");
    wait(600);
    CHECK_MESSAGE(read({stick}).hand[1].buttons == 0, "held on for 1.1 s: expected it let go for the game still");
    CHECK_MESSAGE(!asked(), "held on: expected the Insert menu asked for once");
    read({});
    CHECK_MESSAGE(pressed(read({stick})), "the next press: expected the game's again");
    wait(520), read({stick});
    CHECK_MESSAGE(asked(), "held again: expected the Insert menu asked for again, to close it");
    read({});

    // (let go before a present took the hold: the game side hears of the hold first, then of the let-go)
    read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(pressed(read({})), "let go, the hold not told yet: expected the game side to read it down still");
    CHECK_MESSAGE(asked(), "expected the hold told");
    CHECK_MESSAGE(read({}).hand[1].buttons == 0, "the hold told: expected it let go");

    // (and pressed again before that present: the new press is the game's own, after the first one's let-go)
    read({stick}), wait(520), read({stick}), read({}), read({stick});
    CHECK_MESSAGE(asked(), "let go and pressed again, then the present: expected the hold told");
    CHECK_MESSAGE(!asked(), "expected it told once");
    CHECK_MESSAGE(read({stick}).hand[1].buttons == 0, "expected the first press let go for the game");
    wait(120);
    CHECK_MESSAGE(pressed(read({stick})), "120 ms after, the new press still down: expected the game to have it");
    wait(420), read({stick});
    CHECK_MESSAGE(asked(), "and held half a second itself: expected the menu asked for again");
    CHECK_MESSAGE(read({stick}).hand[1].buttons == 0, "expected that press the menu's");
    read({});
    read({stick}), wait(520), read({stick}), read({}), read({stick}), asked(), read({stick}), wait(120);
    CHECK_MESSAGE(read({stick, left_stick}).hand[1].buttons == LSVK_HAND_STICK, "the new press in a chord: expected its click the game's");
    read({});
    read({stick}), wait(520), read({stick}), read({}), read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(asked(), "two holds before one present: expected the menu asked for");
    CHECK_MESSAGE(!asked(), "expected it once");
    read({stick}), wait(120);
    CHECK_MESSAGE(read({stick}).hand[1].buttons == 0, "the second still held: expected it the menu's, as its hold asked too");
    read({});

    // (whatever is down with it, before it or during it)
    const std::pair<const char*, std::string> beside[] = {
        {"the left stick's click", left_stick}, {"A", "/user/hand/right/input/a/click"}, {"the left bumper", "/user/hand/left/input/shoulder/click"}};
    for (const auto& [name, other] : beside) {
        CAPTURE(name);
        read({stick}), wait(100), read({stick, other}), read({stick}), wait(520);
        CHECK_MESSAGE(pressed(read({stick})), "pressed during it: expected the click the game's as long as it is held");
        CHECK_MESSAGE(!asked(), "pressed during it: expected no menu");
        read({});
        read({other}), read({stick, other}), wait(520), read({stick, other});
        CHECK_MESSAGE(!asked(), "held from before it: expected no menu");
        read({});
    }
    read({stick}), wait(100), pull = 1, read({stick}), pull = 0, read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(!asked(), "the trigger pulled during it: expected no menu");
    read({});
    read({stick}), wait(100), stick_up = -0.4f, read({stick}), stick_up = 0, read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(!asked(), "the stick pushed during it: expected no menu");
    read({});
    stick_up = 0.4f, read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(!asked(), "the camera turned with the stick pressed: expected no menu");
    stick_up = 0, read({});
    stick_up = 0.15f, read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(asked(), "a thumb's lean of 0.15: expected the menu all the same");
    stick_up = 0, read({});

    read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(!lsvk::headset::controls::menu_held(true), "held while text is typed or a key is listened for: expected no menu");
    CHECK_MESSAGE(pressed(read({stick})), "and the click the game's still, as nothing took it");
    CHECK_MESSAGE(!asked(), "and none once that is over");
    read({});
    read({"/user/hand/right/input/menu/click"}), wait(520), read({"/user/hand/right/input/menu/click"});
    CHECK_MESSAGE(lsvk::headset::controls::menu_held(true), "the Menu button held there: expected the menu, as before");
    read({}), wait(120), read({});
}

TEST_CASE("a hold the controller or the session went away in is none, and what the menu took stays its own") {
    start();
    const std::string stick = "/user/hand/right/input/thumbstick/click", menu = "/user/hand/right/input/menu/click";
    const auto wait = [](int ms) { std::this_thread::sleep_for(std::chrono::milliseconds(ms)); };
    const auto asked = [] { return lsvk::headset::controls::menu_held(false); };
    read({}), asked();
    read({stick}), wait(520), read({stick});
    CHECK_MESSAGE(asked(), "the stick held: expected the menu asked for");
    away = true, read({stick});
    away = false;
    CHECK_MESSAGE(read({stick}).hand[1].buttons == 0, "the controller off and on, the stick still held: expected it let go for the game still");
    read({});
    CHECK_MESSAGE(read({stick}).hand[1].buttons == LSVK_HAND_STICK, "the next press: expected the game's");
    read({stick}), wait(520), read({stick}), asked(), read({stick});
    lsvk::headset::controls::stopped();
    CHECK_MESSAGE(read({stick}).hand[1].buttons == LSVK_HAND_STICK, "a new session, the stick down: expected the game's, nothing of the last one's kept");
    read({});
    for (const std::string& held_on : {stick, menu}) {
        CAPTURE(held_on);
        read({held_on}), wait(300);
        lsvk::headset::controls::stopped();
        read({held_on}), wait(300), read({held_on});
        CHECK_MESSAGE(!asked(), "held 0.6 s over the session's stop: expected no menu");
        CHECK_MESSAGE((read({}).hand[1].buttons & LSVK_HAND_MENU) == 0, "let go: expected no Plus");
    }
}

TEST_CASE("the Menu button with a trigger: Plus at once, as with another button, no hold") {
    start();
    const std::set<std::string> menu = {"/user/hand/right/input/menu/click"};
    const auto wait = [](int ms) { std::this_thread::sleep_for(std::chrono::milliseconds(ms)); };
    read({}), lsvk::headset::controls::menu_held(false);
    read(menu), pull = 1;
    CHECK_MESSAGE(read(menu).hand[1].buttons == LSVK_HAND_MENU, "the trigger pulled during it: expected Plus at once");
    wait(520);
    CHECK_MESSAGE(read(menu).hand[1].buttons == LSVK_HAND_MENU, "held on: expected Plus still");
    CHECK_MESSAGE(!lsvk::headset::controls::menu_held(false), "expected no menu");
    pull = 0, read({}), wait(120);
    pull = 1, read({}), read(menu), wait(520), read(menu);
    CHECK_MESSAGE(lsvk::headset::controls::menu_held(false), "the trigger held from before it: expected the menu, as with the laser's");
    pull = 0, read({});
}

TEST_CASE("the Frame's View with Menu: both at once, as a pad's Back and Start") {
    start();
    read({});
    const LsVkHeadsetPad both = read({"/user/hand/right/input/menu/click", "/user/hand/left/input/view/click"});
    CHECK_MESSAGE((both.hand[1].buttons == LSVK_HAND_MENU && both.hand[0].buttons == LSVK_HAND_VIEW), "expected both, no wait for a tap");
    read({});
}

TEST_CASE("the trigger pulled on the menu's panel is the menu's, not the game's") {
    start();
    aimed = true;
    const auto panel = lsvk::headset_rules::place_ahead({}, lsvk::headset_panel::kMetresAway);
    read({}, &panel);
    lsvk::headset::controls::pointer();
    pull = 1;
    CHECK_MESSAGE(read({}, &panel).hand[1].trigger == 0, "pulled on the panel: expected the game to read no pull");
    const auto pressed = lsvk::headset::controls::pointer();
    CHECK_MESSAGE((pressed.on && pressed.held && pressed.pressed), "expected a press on the panel");
    CHECK_MESSAGE((pressed.x == 720 && pressed.y == 540), "expected it at the middle of 1440 x 1080");
    CHECK_MESSAGE(!lsvk::headset::controls::pointer().pressed, "expected the press told once");
    CHECK_MESSAGE(read({}).hand[1].trigger == 0, "the menu closed, the trigger still down: expected the game to read no pull");
    pull = 0, read({});
    pull = 1;
    CHECK_MESSAGE(read({}).hand[1].trigger == 1, "the next pull in play: expected the game's");
    pull = 0, read({}, &panel);
    stick_up = 1, read({}, &panel);
    std::this_thread::sleep_for(std::chrono::milliseconds(5));
    read({}, &panel);
    CHECK_MESSAGE(lsvk::headset::controls::pointer().wheel > 0, "the right stick up: expected the menu scrolled up");
    lsvk::headset::controls::stopped();
    CHECK_MESSAGE(!lsvk::headset::controls::pointer().on, "the session stopped: expected no laser");
    stick_up = 0;
    read({}, &panel), pull = 1, read({}, &panel);
    lsvk::headset::controls::stopped();
    CHECK_MESSAGE(read({}).hand[1].trigger == 0, "pulled on the panel, the headset taken off and put on, still down: expected the game to read no pull");
    pull = 0, read({}), aimed = false;
}

TEST_CASE("the Frame's grips press nothing") {
    start();
    const LsVkHeadsetPad p = read({"/user/hand/left/input/squeeze/click", "/user/hand/right/input/squeeze/click"});
    CHECK(p.hand[0].buttons == 0);
    CHECK(p.hand[1].buttons == 0);
}

TEST_CASE("the Frame's hands read as a gamepad's") {
    start();
    const LsVkHeadsetPad p = read({});
    for (int h = 0; h < 2; h++) {
        CAPTURE(h);
        CHECK(p.hand[h].active == (LSVK_ACTIVE_CONTROLLER | LSVK_ACTIVE_GAMEPAD));
    }
}
