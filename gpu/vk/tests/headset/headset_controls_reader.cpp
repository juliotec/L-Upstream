// The headset's controllers as the renderer reads them (vk_headset_controls.cpp, its own code: make and frame) against a
// small OpenXR of this check's: the Steam Frame's profile offered and bound, one of its paths held at a time, and the hand's
// buttons the export hands the game (LsVkHeadsetPad) checked against the Frame's table in docs/dev/reference/headset.md,
// written here apart from headset_controls.h. Each press its own bit on its own hand, each let go again, the grips none. And
// what is the Insert menu's: the Menu button or the right stick's click held, the laser's trigger on the menu's panel, a grip that
// holds it (Touch's grip, the Frame's bumper) with that hand's stick.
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
constexpr const char* kTouch = "/interaction_profiles/oculus/touch_controller";
constexpr const char* kSimple = "/interaction_profiles/khr/simple_controller";

// The runtime: paths by number (1 on), actions by number (1 on), each profile's bindings as suggested, the paths held
std::vector<std::string> paths;
std::vector<std::string> action_names;
std::map<std::string, std::vector<std::pair<uint64_t, std::string>>> suggested;
std::set<std::string> held;
const char* in_use = kFrame;    // (the controllers the player holds: their profile)
float pull = 0, grip = 0, stick_up = 0;   // (the right hand's trigger, grip and stick)
bool away = false;               // (the right controller off: every one of its actions inactive)
bool aimed = false;             // (the hands tracked: at the room's middle, pointing straight ahead)
float to_right = 0;             // (or turned this far to the right, radians)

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
std::string lacks;   // (a path end this runtime does not know: it refuses a list that has it, whole)
XrResult XRAPI_CALL x_suggest(XrInstance, const XrInteractionProfileSuggestedBinding* sb) {
    const auto unknown = [](const std::string& at) { return !lacks.empty() && at.size() > lacks.size() && at.compare(at.size() - lacks.size(), lacks.size(), lacks) == 0; };
    for (uint32_t i = 0; i < sb->countSuggestedBindings; i++)
        if (unknown(path_text(sb->suggestedBindings[i].binding))) return XR_ERROR_PATH_UNSUPPORTED;
    auto& list = suggested[path_text(sb->interactionProfile)];
    list.clear();   // (the last one stands)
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
    l->pose = {{0, -std::sin(to_right / 2), 0, std::cos(to_right / 2)}, {0, 0, 0}};
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_sync(XrSession, const XrActionsSyncInfo*) { return XR_SUCCESS; }
// (a boolean action on one hand: active where the profile binds it on that hand, pressed while one of its paths is held)
XrResult XRAPI_CALL x_bool(XrSession, const XrActionStateGetInfo* gi, XrActionStateBoolean* st) {
    const std::string hand = path_text(gi->subactionPath) + "/";
    st->isActive = XR_FALSE, st->currentState = XR_FALSE;
    for (const auto& [action, at] : suggested[in_use])
        if (action == action_number(gi->action) && at.compare(0, hand.size(), hand) == 0 && !(away && hand == "/user/hand/right/")) {
            st->isActive = XR_TRUE;
            if (held.count(at)) st->currentState = XR_TRUE;
        }
    return XR_SUCCESS;
}
/// Whether gi asks the right hand's input at a path of this end
bool right_hands(const XrActionStateGetInfo* gi, const char* end) {
    if (away) return false;
    for (const auto& [action, at] : suggested[in_use])
        if (action == action_number(gi->action) && at == std::string("/user/hand/right/") + end)
            return path_text(gi->subactionPath) == "/user/hand/right";
    return false;
}
XrResult XRAPI_CALL x_float(XrSession, const XrActionStateGetInfo* gi, XrActionStateFloat* st) {
    const bool squeeze = right_hands(gi, "input/squeeze/value");
    st->isActive = squeeze || right_hands(gi, "input/trigger/value"), st->currentState = squeeze ? grip : st->isActive ? pull : 0;
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_vector(XrSession, const XrActionStateGetInfo* gi, XrActionStateVector2f* st) {
    st->isActive = right_hands(gi, "input/thumbstick"), st->currentState = {0, st->isActive ? stick_up : 0};
    return XR_SUCCESS;
}
XrResult XRAPI_CALL x_haptic(XrSession, const XrHapticActionInfo*, const XrHapticBaseHeader*) { return XR_SUCCESS; }
XrResult XRAPI_CALL x_stop(XrSession, const XrHapticActionInfo*) { return XR_SUCCESS; }
XrResult XRAPI_CALL x_profile(XrSession, XrPath, XrInteractionProfileState* ps) {
    return ps->interactionProfile = path_number(in_use), XR_SUCCESS;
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

// One frame with these paths held, the Insert menu's panel up at panel or not, the head at the room's middle: what the export
// would hand the game
lsvk::headset::controls::Laser seen;   // (and the laser it gave to draw)
LsVkHeadsetPad read(std::set<std::string> now, lsvk::headset_panel::Panel* panel = nullptr) {
    static const lsvk::headset_rules::Pose head{};
    held = std::move(now);
    seen = lsvk::headset::controls::frame((XrSpace)(uintptr_t)1, 1, panel, &head);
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
        {"/user/hand/right/input/bumper/click", 1, LSVK_HAND_SHOULDER},
        {"/user/hand/right/input/thumbstick/click", 1, LSVK_HAND_STICK},
        {"/user/hand/left/input/dpad_up/click", 0, LSVK_HAND_UP},
        {"/user/hand/left/input/dpad_right/click", 0, LSVK_HAND_RIGHT},
        {"/user/hand/left/input/dpad_down/click", 0, LSVK_HAND_DOWN},
        {"/user/hand/left/input/dpad_left/click", 0, LSVK_HAND_LEFT},
        {"/user/hand/left/input/view/click", 0, LSVK_HAND_VIEW},
        {"/user/hand/left/input/bumper/click", 0, LSVK_HAND_SHOULDER},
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
        {"the left stick's click", left_stick}, {"A", "/user/hand/right/input/a/click"}, {"the left bumper", "/user/hand/left/input/bumper/click"}};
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

TEST_CASE("a path the runtime does not have costs the controller that input alone") {
    start();
    const auto whole = suggested;
    lacks = "input/bumper/click";
    const int took = lsvk::headset::controls::suggest_all();
    CHECK_MESSAGE(took == (int)whole.size(), "expected every controller's bindings taken");
    size_t others = 0;
    for (const auto& [action, at] : suggested[kFrame]) {
        CHECK_MESSAGE(at.find("bumper") == std::string::npos, "expected no bumper bound");
        others++;
    }
    CHECK_MESSAGE(others == whole.at(kFrame).size() - 2, "expected all the Frame's others bound, on both hands");
    CHECK_MESSAGE(suggested[kTouch] == whole.at(kTouch), "expected Touch's as they were");
    lacks = "click";
    lsvk::headset::controls::suggest_all();
    CHECK_MESSAGE(!suggested[kFrame].empty(), "every button refused: expected the aim, the trigger and the stick still bound");
    lacks.clear();
    lsvk::headset::controls::suggest_all();
    CHECK(suggested == whole);
}

lsvk::headset_panel::Panel panel_home() {
    return lsvk::headset_panel::panel_at(lsvk::headset_panel::kMenu, lsvk::headset_panel::kMenu.home, {}, 0);
}

TEST_CASE("the trigger pulled on the menu's panel is the menu's, not the game's") {
    start();
    aimed = true;
    auto panel = panel_home();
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

TEST_CASE("the trigger beside the panel's edge sizes it: no click, no pointer in the menu, no pull for the game, and the sign says so") {
    using lsvk::headset_panel::Grab;
    namespace controls = lsvk::headset::controls;
    start();
    aimed = true, in_use = kTouch, controls::profile_changed();
    auto panel = panel_home();
    // (the panel 1.2 m wide, 1.2 m away: its right edge at 26.6 degrees, the band to 28.8)
    to_right = 27.5f / 57.29578f;
    read({}, &panel), controls::pointer();
    CHECK_MESSAGE((seen.on && seen.sign && seen.edges.x == 1 && seen.edges.y == 0), "beside the edge: expected the laser, and the sign that sizes");
    CHECK_MESSAGE(!controls::pointer().on, "expected the menu to have no pointer there");
    pull = 1;
    CHECK_MESSAGE(read({}, &panel).hand[1].trigger == 0, "pulled: expected the game to read no pull");
    CHECK_MESSAGE(seen.holds == Grab::Size, "expected the panel held, to be sized");
    to_right = 29.5f / 57.29578f, read({}, &panel);
    CHECK_MESSAGE(panel.size.w > 1.25f, "pulled outward: expected it larger");
    to_right = 0, read({}, &panel);
    CHECK_MESSAGE((seen.holds == Grab::Size && !controls::pointer().on), "drawn in over the page, still held: expected the menu to have no pointer");
    pull = 0, read({}, &panel);
    const auto after = controls::pointer();
    CHECK_MESSAGE((!after.pressed && !after.released && seen.holds == Grab::None), "let go over the page: expected no click");
    // (on the page: the sign that moves, and none of a grip's in a click)
    pull = 1, read({}, &panel);
    CHECK_MESSAGE((seen.on && !seen.sign), "a click held: expected the plain dot");
    pull = 0, read({}, &panel);
    to_right = 1.2f, read({}, &panel);
    const auto down = controls::pointer(), let_go = controls::pointer();
    CHECK_MESSAGE((down.on && down.pressed && down.held && !down.released && down.x == 720), "pulled and let go, then pointed away, before the menu read either: expected the press first, where it was");
    CHECK_MESSAGE((let_go.on && let_go.released && !let_go.lost && !let_go.held && let_go.x == 720), "expected its let-go at the next read, where it was");
    // (the simple controller has neither pull: no sign it could follow)
    panel = panel_home(), to_right = 27.5f / 57.29578f, in_use = kSimple, controls::profile_changed(), read({}, &panel);
    CHECK_MESSAGE((seen.on && !seen.sign), "a controller with no trigger or grip: expected no sign");
    to_right = 0, aimed = false, in_use = kFrame, controls::profile_changed(), read({});
}

TEST_CASE("the menu read at every frame of the headset's: each press, pull and let-go is told in its own frame, where the laser is") {
    namespace controls = lsvk::headset::controls;
    start();
    aimed = true;
    auto panel = panel_home();
    read({}, &panel), controls::pointer();
    // (a click, a pull across the page, and two quick clicks: the laser's degrees to the right, its trigger)
    const std::pair<float, float> frames[] = {{0, 0}, {0, 1}, {0.2f, 1}, {0.4f, 0}, {2, 0}, {2, 1}, {5, 1}, {9, 1}, {10, 0}, {12, 0}, {3, 1}, {3, 0}, {3, 1}, {3, 0}, {3, 0}};
    bool was = false;
    for (const auto& [degrees, trigger] : frames) {
        to_right = degrees / 57.29578f, pull = trigger;
        read({}, &panel);
        const auto p = controls::pointer();
        const bool down = trigger == 1;
        const float x = 720 + 1440 * std::tan(to_right);   // (the panel 1.2 m wide, 1.2 m away)
        CAPTURE(degrees);
        CAPTURE(trigger);
        CAPTURE(p.x);
        CHECK_MESSAGE((p.on && p.held == down && p.pressed == (down && !was) && p.released == (was && !down) && !p.lost), "expected what the trigger does in this frame, no other's");
        CHECK_MESSAGE(std::fabs(p.x - x) < 0.5f, "expected the laser's place in this frame, ", x);
        was = down;
    }
    to_right = 0, aimed = false, read({});
}

TEST_CASE("the menu read late: a press and its let-go are where the trigger was, not where the hand went on to") {
    namespace controls = lsvk::headset::controls;
    start();
    aimed = true;
    auto panel = panel_home();
    const auto point = [&](float degrees, float trigger) { to_right = degrees / 57.29578f, pull = trigger, read({}, &panel); };
    const auto late = [] { std::this_thread::sleep_for(std::chrono::milliseconds(60)); };   // (past Told::kLateNs)
    const auto settle = [&] { point(0, 0), controls::pointer(), controls::pointer(), controls::pointer(); };
    settle();
    // (1.2 m away, 10 degrees are 254 of the panel's 1440 pixels)
    point(0, 1), controls::pointer();
    point(0, 0), point(10, 0), late();
    const auto click = controls::pointer();
    CHECK_MESSAGE((click.released && click.x == 720), "let go at 720, then pointed at another row before a late present: expected the let-go at 720, saw ", click.x);
    CHECK_MESSAGE(controls::pointer().x > 960, "the next present: expected the pointer where the laser is now, past 960");
    settle();
    point(0, 1), point(10, 1), point(10, 0), point(-10, 0);
    const auto from = controls::pointer(), to = controls::pointer();
    CHECK_MESSAGE((from.pressed && from.x == 720), "a flick between two presents: expected its press where it began, 720, saw ", from.x);
    CHECK_MESSAGE((to.released && to.x > 960 && to.x < 990), "expected its let-go where it ended, about 974, saw ", to.x);
    settle();
    point(0, 1), controls::pointer();
    point(0, 0), point(1, 0);
    CHECK_MESSAGE(controls::pointer().x > 740, "the menu read on time, the hand a little farther: expected the let-go with the laser, about 745");
    settle();
    point(0, 1), controls::pointer();
    aimed = false, point(0, 1);
    const auto blind = controls::pointer();
    CHECK_MESSAGE((blind.on && blind.held && !blind.released && blind.x == 720), "the aim lost, the trigger held: expected the press still held, where it was");
    point(0, 0), late();
    const auto lost = controls::pointer();
    CHECK_MESSAGE((lost.released && lost.lost && !lost.held), "let go with the aim lost, read late: expected the release, as no click");
    aimed = true, settle();
    point(0, 1), controls::pointer(), controls::pointer();
    controls::shared_ns = 1;   // (the headset's thread stalled)
    const auto stalled = controls::pointer();
    CHECK_MESSAGE((stalled.released && stalled.lost && !stalled.held), "the headset's thread stalled in a press: expected it let go, no click");
    settle();
    point(0, 1), point(0, 0);
    controls::menu_told_ns -= 2'000'000'000;
    CHECK_MESSAGE(!controls::pointer().pressed, "no present for two seconds: expected the click in them dropped");
    settle(), to_right = 0, aimed = false, read({});
}

TEST_CASE("a grip on the menu's panel holds it, by Touch's grip or the Frame's bumper, and the game reads neither it nor the stick") {
    using lsvk::headset_panel::Grab;
    namespace controls = lsvk::headset::controls;
    start();
    for (const bool touch : {true, false}) {
        CAPTURE(touch);
        in_use = touch ? kTouch : kFrame, controls::profile_changed();
        const std::set<std::string> bumper = {"/user/hand/right/input/bumper/click"}, none;
        const auto squeeze = [&](bool on, lsvk::headset_panel::Panel* panel) {
            grip = touch && on ? 1.0f : 0.0f;
            const auto p = read(!touch && on ? bumper : none, panel).hand[1];
            return p.squeeze > 0 || (p.buttons & LSVK_HAND_SHOULDER) != 0;   // (whether the game reads the grip)
        };
        const auto wait = [] { std::this_thread::sleep_for(std::chrono::milliseconds(20)); };
        aimed = true;
        auto panel = panel_home();
        squeeze(false, &panel);
        CHECK_MESSAGE((seen.on && seen.sign && !seen.edges.any() && seen.holds == Grab::None), "pointed at the panel's middle: expected the sign that moves");
        CHECK_MESSAGE(!squeeze(true, &panel), "the grip on the panel: expected the game to read none");
        CHECK_MESSAGE(seen.holds == Grab::Move, "expected the panel held");
        controls::pointer();
        stick_up = 1, squeeze(true, &panel), wait();
        const LsVkHeadsetPad pushed = (squeeze(true, &panel), controls::shared);
        CHECK_MESSAGE(panel.pose.place.z < -1.21f, "the stick up: expected the panel pushed away");
        CHECK_MESSAGE(controls::pointer().wheel == 0, "expected the menu not scrolled");
        CHECK_MESSAGE(pushed.hand[1].stick[1] == 0, "expected the game to read no stick");
        to_right = 1.2f, squeeze(true, &panel), squeeze(true, &panel);   // (69 degrees: past where it may go, so the laser leaves the point it took)
        CHECK_MESSAGE((controls::pointer().x == 720 && controls::pointer().y == 540), "turned past the panel's limit: expected the menu's pointer left where it was");
        to_right = 0, squeeze(true, &panel);
        CHECK_MESSAGE(!squeeze(false, &panel), "let go: expected no grip");
        CHECK_MESSAGE(controls::shared.hand[1].stick[1] == 0, "let go with the stick still up: expected the game to read none until its rest");
        stick_up = 0, squeeze(false, &panel);
        squeeze(true, &panel);
        controls::panel_set();
        squeeze(true, &panel);
        CHECK_MESSAGE(seen.holds == Grab::None, "the panel set before the player anew: expected it let go");
        CHECK_MESSAGE(!squeeze(true, nullptr), "the menu closed, the grip still pulled: expected the game to read none");
        controls::stopped();
        CHECK_MESSAGE(!squeeze(true, nullptr), "the headset taken off and put on, still pulled: expected the game to read none");
        squeeze(false, nullptr);
        CHECK_MESSAGE(squeeze(true, nullptr), "the next pull in play: expected the game's");
        CHECK_MESSAGE(!seen.on, "the menu closed: expected no laser");
        squeeze(false, nullptr);
    }
    // (the left hand holds it, the right one's stick pushed: the Frame's, whose bumpers are read on both hands)
    auto panel = panel_home();
    const std::set<std::string> left = {"/user/hand/left/input/bumper/click"};
    read({}, &panel), read(left, &panel), controls::pointer();
    CHECK_MESSAGE(seen.holds == Grab::Move, "the left bumper on the panel: expected it held");
    stick_up = 1, read(left, &panel);
    std::this_thread::sleep_for(std::chrono::milliseconds(5));
    read(left, &panel);
    CHECK_MESSAGE(controls::pointer().wheel == 0, "the right stick up meanwhile: expected the menu not scrolled");
    stick_up = 0, read({}, &panel);
    in_use = kSimple, controls::profile_changed(), read({}, &panel);
    CHECK_MESSAGE((seen.on && !seen.sign), "a controller with no grip: expected the plain dot");
    in_use = kFrame, controls::profile_changed(), aimed = false, read({});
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
