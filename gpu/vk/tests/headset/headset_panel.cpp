// The Insert menu's panel in the headset (headset_panel.h): where a controller's laser meets it, whose each pull of a trigger is,
// how the window shows the panel's frame, which of the laser and the mouse has the menu's pointer, and a hold of the Menu button
// (or the right stick's click) against a tap. Each rule broken on purpose (cuts.toml's mutants).
#include "check.h"
#include <cmath>
#include <initializer_list>
#include <string>
#include <utility>
#include "headset_rules.h"
#include "cut/headset_panel.inc"
using namespace lsvk::headset_panel;
using lsvk::headset_rules::place_ahead;
#define RULE(what, ...) CHECK_MESSAGE((__VA_ARGS__), what)
static bool near(float a, float b, float by = 1e-3f) { return std::fabs(a - b) < by; }
static bool near(const Vec3& a, const Vec3& b) { return near(a.x, b.x) && near(a.y, b.y) && near(a.z, b.z); }
static Quat about(float x, float y, float z, float degrees) {
    const float h = degrees / 57.29578f / 2;
    return {x * std::sin(h), y * std::sin(h), z * std::sin(h), std::cos(h)};
}
constexpr int64_t kMs = 1'000'000;

// The panel 1.2 m ahead of a head at the room's middle, looking along -Z: its middle at 0 0 -1.2, its front to the head
static const Pose kPanel = place_ahead({}, kMetresAway);
// A hand at the head's place (or beside it), pointing right (degrees over 0) and up
static Hand hand(float right, float up, float trigger = 0, Vec3 at = {}) {
    return {true, {lsvk::headset_rules::turn_after(about(0, 1, 0, -right), about(1, 0, 0, up)), at}, trigger};
}
static const Hand kAway = hand(80, 0);   // (well beside the panel)

TEST_CASE("the panel stands level, 1.2 m ahead of the head, 1.2 m wide and 4:3") {
    const Pose p = place_ahead({about(1, 0, 0, -40), {1, 1.6f, 2}}, kMetresAway);   // (looking down: still level, at the eyes' height)
    RULE("expected the panel at 1 1.6 0.8", near(p.place, {1, 1.6f, 0.8f}));
    RULE("expected it upright", near(lsvk::headset_rules::rotate(p.turn, {0, 1, 0}), {0, 1, 0}));
    RULE("expected 1.2 m by 0.9 m", near(kSize.w, 1.2f) && near(kSize.h, 0.9f));
}

TEST_CASE("the laser's place on the panel") {
    const Hit middle = aim_at(kPanel, hand(0, 0).aim);
    RULE("pointing straight ahead: expected the panel's middle, 1.2 m away", middle.on && near(middle.u, 0.5f) && near(middle.v, 0.5f) &&
                                                                                 near(middle.metres, 1.2f));
    // (0.3 m right and 0.225 m up of the middle: a quarter of the way across from it, and a quarter up)
    const Hit corner = aim_at(kPanel, hand(0, 0, 0, {0.3f, 0.225f, 0}).aim);
    RULE("from a hand up and to the right: expected 3/4 across and 1/4 down", corner.on && near(corner.u, 0.75f) && near(corner.v, 0.25f));
    const Hit right = aim_at(kPanel, hand(20, 0).aim), up = aim_at(kPanel, hand(0, 10).aim);
    RULE("pointing right: expected right of the middle", right.on && right.u > 0.6f && near(right.v, 0.5f));
    RULE("pointing up: expected above the middle", up.on && up.v < 0.4f && near(up.u, 0.5f));
    const Hit beside = aim_at(kPanel, hand(40, 0).aim);
    RULE("pointing beside it: expected no hit, and the place past its right edge", !beside.on && beside.meets && beside.u > 1);
    RULE("pointing back over the shoulder: expected no hit", !aim_at(kPanel, hand(180, 0).aim).meets);
    RULE("from behind the panel: expected no hit", !aim_at(kPanel, hand(0, 0, 0, {0, 0, -2}).aim).on &&
                                                       !aim_at(kPanel, hand(180, 0, 0, {0, 0, -2}).aim).on);
    // (a panel placed for a head turned a quarter to the left)
    const Pose left = place_ahead({about(0, 1, 0, 90), {}}, kMetresAway);
    RULE("a panel to the left: expected its middle hit by a hand pointing left", near(aim_at(left, hand(-90, 0).aim).u, 0.5f) &&
                                                                                     aim_at(left, hand(-90, 0).aim).on);
}

TEST_CASE("a trigger pulled on the panel is a press there, and never the game's until let go") {
    Laser l;
    Hand hands[2] = {kAway, hand(0, 0)};
    l.step(true, kPanel, hands);
    RULE("let go: expected no press, the trigger the game's", !l.held && !l.owns(1));
    hands[1].trigger = 0.2f;
    RULE("a light pull: expected no press yet", !l.step(true, kPanel, hands).pressed);
    RULE("a light pull: expected it the menu's already (the Hookshot reads the pull, not the click)", l.owns(1));
    hands[1].trigger = 0.8f;
    RULE("a full pull: expected a press", l.step(true, kPanel, hands).pressed && l.held);
    RULE("still held: expected no second press", !l.step(true, kPanel, hands).pressed && l.held);
    hands[1].trigger = 0.5f;
    RULE("eased a little: expected it still held", !l.step(true, kPanel, hands).released && l.held);
    hands[1].trigger = 0.3f;
    RULE("eased past the click: expected its release", l.step(true, kPanel, hands).released && !l.held);
    RULE("not let go all the way: expected it still the menu's", l.owns(1));
    hands[1].trigger = 0;
    l.step(true, kPanel, hands);
    RULE("let go: expected the trigger the game's again", !l.owns(1));
}

TEST_CASE("the menu closed by a press: the pull is still not the game's") {
    Laser l;
    Hand hands[2] = {kAway, hand(0, 0)};
    l.step(true, kPanel, hands);
    hands[1].trigger = 1;
    l.step(true, kPanel, hands);
    l.step(false, {}, hands);
    RULE("closed with the trigger down: expected no press and the pull kept from the game", !l.held && l.owns(1));
    hands[1].trigger = 0;
    l.step(false, {}, hands);
    hands[1].trigger = 1;
    l.step(false, {}, hands);
    RULE("the next pull with the menu closed: expected the game's", !l.owns(1));
}

TEST_CASE("the controller not read for a while, the trigger down all along: the pull is still not the game's, and no new press") {
    for (const bool stopped : {false, true}) {   // (the runtime's own menu over the game; the headset taken off)
        CAPTURE(stopped);
        Laser l;
        Hand hands[2] = {kAway, hand(0, 0)};
        l.step(true, kPanel, hands);
        hands[1].trigger = 1;
        l.step(true, kPanel, hands);
        const float u = l.u;
        if (stopped) l.lost();
        Hand gone[2] = {kAway, kAway};
        gone[0].there = gone[1].there = gone[0].aimed = gone[1].aimed = false;
        const bool released = l.step(true, kPanel, gone).released;
        RULE("not read: expected the press let go where it was", !l.held && l.u == u && (released || stopped));
        RULE("back with the trigger down: expected no press", !l.step(true, kPanel, hands).pressed);
        RULE("expected the pull still kept from the game", l.owns(1));
        l.step(false, {}, hands);
        RULE("the menu closed too: expected it still kept", l.owns(1));
        hands[1].trigger = 0;
        l.step(true, kPanel, hands);
        hands[1].trigger = 1;
        RULE("let go and pulled again: expected a press", l.step(true, kPanel, hands).pressed);
    }
}

TEST_CASE("a trigger already pulled as the menu opens presses nothing in it") {
    Laser l;
    Hand hands[2] = {kAway, hand(0, 0, 1)};
    l.step(false, {}, hands);
    RULE("the panel up under a held trigger: expected no press", !l.step(true, kPanel, hands).pressed && !l.held);
    RULE("expected that pull still the game's", !l.owns(1));
    hands[1].trigger = 0;
    l.step(true, kPanel, hands);
    hands[1].trigger = 1;
    RULE("let go and pulled again: expected a press", l.step(true, kPanel, hands).pressed);
}

TEST_CASE("a trigger pulled beside the panel is no press, dragged onto it or not") {
    Laser l;
    Hand hands[2] = {kAway, kAway};
    l.step(true, kPanel, hands);
    hands[1].trigger = 1;
    RULE("beside the panel: expected no press", !l.step(true, kPanel, hands).pressed);
    hands[1] = hand(0, 0, 1);
    RULE("moved onto it still held: expected no press", !l.step(true, kPanel, hands).pressed && !l.held);
}

TEST_CASE("a drag goes on past the panel's edge, and stays where it was when the hand is lost") {
    Laser l;
    Hand hands[2] = {kAway, hand(0, 0)};
    l.step(true, kPanel, hands);
    hands[1].trigger = 1;
    l.step(true, kPanel, hands);
    hands[1] = hand(40, 0, 1);
    l.step(true, kPanel, hands);
    RULE("dragged off to the right: expected the pointer past the right edge, still held", l.held && l.u > 1);
    const float u = l.u;
    hands[1].aimed = false;
    l.step(true, kPanel, hands);
    RULE("the hand's tracking lost: expected the pointer where it was, still held", l.held && l.u == u);
    hands[1] = hand(40, 0, 0);
    RULE("let go there: expected the release", l.step(true, kPanel, hands).released);
    hands[1] = hand(50, 0, 0);
    l.step(true, kPanel, hands);
    RULE("moved on beside the panel: expected the pointer left there", l.u == u && !l.hit.on);
}

TEST_CASE("one laser: the right hand's, until the left's trigger asks for it") {
    Laser l;
    Hand hands[2] = {hand(0, 0), hand(10, 0)};
    l.step(true, kPanel, hands);
    RULE("both pointing: expected the right hand's", l.hand == 1);
    hands[0].trigger = 1;
    RULE("the left's trigger: expected the laser there and no press", !l.step(true, kPanel, hands).pressed && l.hand == 0 && !l.held);
    RULE("expected that pull kept from the game", l.owns(0));
    hands[0].trigger = 0;
    l.step(true, kPanel, hands);
    hands[0].trigger = 1;
    RULE("the left's next pull: expected a press", l.step(true, kPanel, hands).pressed);
    hands[1].trigger = 1;
    l.step(true, kPanel, hands);
    RULE("the right's trigger in the left's drag: expected the laser left where it is", l.hand == 0 && l.held);
    Laser gone;
    hands[0].trigger = hands[1].trigger = 0, hands[1].aimed = false;
    gone.step(true, kPanel, hands);
    RULE("no right controller: expected the left hand's", gone.hand == 0 && gone.hit.on);
}

TEST_CASE("the laser's strip runs from the hand to the panel, its face to the eyes") {
    const Vec3 from{0.2f, -0.4f, -0.3f}, to{0.1f, 0.2f, -1.2f}, eye{0, 0, 0};
    const Strip s = strip(from, to, eye);
    REQUIRE(s.ok);
    const Vec3 along = lsvk::headset_rules::rotate(s.pose.turn, {0, 1, 0}), face = lsvk::headset_rules::rotate(s.pose.turn, {0, 0, 1});
    RULE("expected its ends at the hand and at the panel", near(plus(s.pose.place, along, s.metres / 2), to) &&
                                                               near(plus(s.pose.place, along, -s.metres / 2), from));
    RULE("expected its face to the eyes", dot(face, plus(eye, s.pose.place, -1)) > 0 && near(dot(face, along), 0));
    RULE("looking along it: expected none", !strip({0, 0, -0.5f}, {0, 0, -1.2f}, eye).ok);
    RULE("no length: expected none", !strip(from, from, eye).ok);
    // (every way it can point: the turn is one, whichever of its four forms gives it)
    for (int yaw = 0; yaw < 360; yaw += 30)
        for (int pitch = -80; pitch <= 80; pitch += 40) {
            const Vec3 at = plus(from, ahead_of(hand((float)yaw, (float)pitch).aim), 0.8f);
            const Strip t = strip(from, at, {0.05f, 0.3f, 0.4f});
            RULE("expected its far end where it points", t.ok && near(plus(t.pose.place, lsvk::headset_rules::rotate(t.pose.turn, {0, 1, 0}), t.metres / 2), at));
        }
}

TEST_CASE("the laser's picture: white in the middle, dark round the dot, nothing at the edges") {
    static uint8_t p[kLightWide * kLightHigh * 4];
    paint_light(p, true);
    const auto at = [&](int x, int y) { return p + (y * (int)kLightWide + x) * 4; };
    RULE("the dot's middle: expected solid white", at(31, 31)[0] == 255 && at(31, 31)[3] == 255);
    RULE("its rim: expected dark, more than half solid", at(31 + 24, 31)[0] == 0 && at(31 + 24, 31)[3] > 128);
    RULE("its corners: expected nothing", at(0, 0)[3] == 0 && at(63, 63)[3] == 0);
    RULE("the strip's middle: expected light, see-through", at(95, 32)[0] > 180 && at(95, 32)[3] > 100 && at(95, 32)[3] < 200);
    RULE("the strip's sides: expected nothing", at(kStrip.x, 32)[3] == 0 && at(kStrip.x + kStrip.w - 1, 32)[3] == 0);
}

TEST_CASE("the window shows the panel's 4:3 frame whole, in its middle, and its mouse lands where it looks") {
    const Fit wide = fit_in(1920, 1080), tall = fit_in(1440, 2000), same = fit_in(kWide, kHigh);
    RULE("1920x1080: expected full height, 240 pixels free on each side", near(wide.k, 1) && near(wide.x, 240) && near(wide.y, 0));
    RULE("1440x2000: expected full width, 460 free above and below", near(tall.k, 1) && near(tall.x, 0) && near(tall.y, 460));
    RULE("its own size: expected it as it is", same.k == 1 && same.x == 0 && same.y == 0);
    const Fit big = fit_in(3840, 2160);
    RULE("3840x2160: expected twice the size", near(big.k, 2));
    RULE("the window's middle: expected the frame's", near(to_frame(big, 1920, big.x), 720) && near(to_frame(big, 1080, big.y), 540));
    RULE("there and back: expected the same point", near(to_picture(big, to_frame(big, 1000, big.x), big.x), 1000));
}

TEST_CASE("the stick scrolls: nothing at rest, faster the further, the same whatever the frame rate") {
    RULE("at rest: expected nothing", scrolled(0.2f, 0.01f) == 0 && scrolled(-0.2f, 0.01f) == 0);
    RULE("all the way up for a second: expected 14 notches up", near(scrolled(1, 0.01f) * 100, kNotchesASecond, 0.01f));
    RULE("down: expected down", scrolled(-1, 0.01f) < 0);
    RULE("half way: expected slower", scrolled(0.6f, 0.01f) > 0 && scrolled(0.6f, 0.01f) < scrolled(1, 0.01f));
    RULE("after a long pause: expected a tenth of a second's at most", near(scrolled(1, 30), kNotchesASecond * 0.1f));
}

TEST_CASE("the menu's pointer: the laser's or the mouse's, whichever was used last") {
    Turn t;
    t.menu_opened();
    t.step(true, 700, 500, false, false);
    RULE("just opened: expected the laser's, moving nothing yet", t.laser && !t.awake && t.x == 700);
    t.step(true, 710, 505, false, false);
    RULE("a hand's tremble: expected nothing moved", !t.awake && t.x == 700 && t.y == 500);
    t.step(true, 760, 500, false, false);
    RULE("pointed elsewhere: expected it moves the menu", t.laser && t.awake && t.x == 760);
    t.pad_used();
    t.step(true, 762, 500, false, false);
    RULE("the pad used: expected the laser at rest again, its place untouched", t.laser && !t.awake && t.x == 760);
    t.step(true, 762, 500, true, false);
    RULE("its trigger pulled: expected it back at once, where it points", t.awake && t.x == 762);
    t.mouse_used();
    t.step(true, 763, 500, false, false);
    RULE("the mouse used: expected the mouse's", !t.laser);
    t.step(false, 0, 0, false, true);
    RULE("the laser beside the panel, its stick pushed: expected still the mouse's", !t.laser);
    t.step(true, 900, 500, false, false);
    RULE("the laser pointed elsewhere: expected the laser's again", t.laser && t.awake);
}

TEST_CASE("the laser's place in the menu stays while it scrolls or is not read") {
    Turn t;
    t.step(true, 700, 500, true, false);
    t.step(true, 706, 503, false, true);
    RULE("a tremble while the stick scrolls: expected the pointer still, so one list scrolls", t.x == 700 && t.y == 500);
    t.step(true, 800, 500, false, true);
    RULE("moved to another list, still scrolling: expected it there", t.x == 800);
    t.step(false, 0, 0, false, false);
    RULE("the controllers not read (0, 0): expected its last place, so a slider in a drag keeps its value", t.x == 800 && t.y == 500);
}

// A run of the Menu button, a frame each 10 ms: pressed from 0 for held_ms, looked at for 1 s after. What it gave
struct Given {
    int toggles = 0, start_ms = 0, first_start_ms = -1;
    bool start_while_down = false;
};
static Given press(MenuButton& b, int held_ms) {
    static int64_t now = 1000 * kMs;
    Given g;
    b.step(true, false, now);
    for (int ms = 0; ms < held_ms + 1000; ms += 10) {
        const auto o = b.step(true, ms < held_ms, now += 10 * kMs);
        g.toggles += o.toggle;
        if (!o.start) continue;
        g.start_ms += 10, g.start_while_down |= ms < held_ms;
        if (g.first_start_ms < 0) g.first_start_ms = ms;
    }
    return g;
}
TEST_CASE("the Menu button: a tap is Plus, on its release; held half a second it is the menu's alone") {
    MenuButton b;
    const Given tap = press(b, 100);
    CAPTURE(tap.toggles);
    CAPTURE(tap.start_ms);
    RULE("a tap: expected Plus and the menu left alone", tap.toggles == 0 && tap.start_ms == 100);
    RULE("a tap: expected Plus from its release", !tap.start_while_down && tap.first_start_ms == 100);
    const Given shortest = press(b, 10);
    RULE("the shortest tap: expected the same 100 ms of Plus, which the game's next read sees", shortest.start_ms == 100);
    const Given nearly = press(b, 480);
    RULE("480 ms: expected a tap", nearly.toggles == 0 && nearly.start_ms == 100);
    const Given held = press(b, 520);
    RULE("520 ms: expected the menu, once, and never Plus", held.toggles == 1 && held.start_ms == 0);
    const Given kept = press(b, 5000);
    RULE("5 s: expected the menu, once, and never Plus", kept.toggles == 1 && kept.start_ms == 0);
}
// What the game reads of the right stick's click, a frame each 10 ms from 0: down[] the presses (from, to in ms), a hold of the
// first asking at 500 and told at told_ms, taken by the menu or not. The stretches the game reads it down, as "from-to "
static std::string click_read(std::initializer_list<std::pair<int, int>> down, int told_ms, bool menu = true) {
    lsvk::headset_panel::HeldClick c;
    std::string read;
    int since = -1;
    for (int ms = 0; ms <= 3000; ms += 10) {
        bool pressed = false;
        for (const auto& [from, to] : down) pressed |= ms >= from && ms < to;
        if (ms == 500) c.asks();
        if (ms == told_ms) c.told(menu);
        const bool now = c.step(true, pressed, (1000 + ms) * kMs, ms >= 500 && ms < told_ms);
        if (now && since < 0) since = ms;
        if (!now && since >= 0) read += std::to_string(since) + "-" + std::to_string(ms) + " ", since = -1;
    }
    return read;
}
TEST_CASE("the right stick's click held: let go for the game once the menu took it, and a press after it its own") {
    CHECK_MESSAGE(click_read({{0, 900}, {1200, 1300}}, 510) == "0-510 1200-1300 ", "told at once: expected the hold let go there, the next click whole");
    CHECK_MESSAGE(click_read({{0, 550}}, 700) == "0-700 ", "let go before a late present: expected its let-go after the menu was told");
    CHECK_MESSAGE(click_read({{0, 550}, {600, 1200}}, 700) == "0-700 800-1200 ", "and pressed again: expected 100 ms let go, then the new press");
    CHECK_MESSAGE(click_read({{0, 550}, {600, 650}}, 700) == "0-700 800-900 ", "and that one let go too: expected it all the same, 100 ms long");
    CHECK_MESSAGE(click_read({{0, 550}, {720, 760}}, 700) == "0-700 800-900 ", "pressed again just after it was told: expected the same");
    CHECK_MESSAGE(click_read({{0, 900}}, 700, false) == "0-900 ", "told, but not the menu's: expected the click the game's to its end");
    CHECK_MESSAGE(click_read({{0, 550}, {600, 1200}}, 700, false) == "0-700 800-1200 ", "the same with a new press: expected both, apart");
}
TEST_CASE("the right stick's click the menu took stays taken while the controller is away") {
    lsvk::headset_panel::HeldClick c;
    c.asks(), c.step(true, true, 0, true), c.told(true);
    CHECK(!c.step(true, true, 10 * kMs, false));
    CHECK(!c.step(false, false, 20 * kMs, false));
    CHECK_MESSAGE(!c.step(true, true, 30 * kMs, false), "back, still held: expected it let go for the game still");
    c.step(true, false, 40 * kMs, false);
    CHECK_MESSAGE(c.step(true, true, 50 * kMs, false), "the next press: expected the game's");
    c.asks(), c.step(true, true, 0, true), c.step(false, false, 10 * kMs, true), c.told(true);
    CHECK_MESSAGE(!c.step(true, true, 20 * kMs, false), "away before it was told, still held: expected it let go for the game");
    CHECK_MESSAGE(!c.step(true, true, 520 * kMs, false), "and half a second on: expected it let go still, no new press");
}
TEST_CASE("the Menu button held as the controller goes or comes is no press") {
    MenuButton b;
    int64_t now = 1000 * kMs;
    RULE("already down at the first read: expected nothing", !b.step(true, true, now).toggle && !b.step(true, true, now + 900 * kMs).toggle);
    RULE("and let go: expected no Plus", !b.step(true, false, now += 1000 * kMs).start);
    b.step(true, true, now += 10 * kMs);
    b.step(false, false, now += 10 * kMs);
    RULE("the controller gone in a press: expected no Plus", !b.step(true, false, now += 10 * kMs).start);
    b.step(true, true, now += 10 * kMs);
    b.step(false, false, now += 10 * kMs);
    RULE("back with it still down: expected no menu", !b.step(true, true, now += 10 * kMs).toggle && !b.step(true, true, now += 900 * kMs).toggle);
}
TEST_CASE("the Menu button with another button is Start as long as it is held, and never opens the menu") {
    constexpr uint32_t kView = 1, kA = 2;
    int64_t now = 1000 * kMs;
    MenuButton view_first;
    view_first.step(true, false, now, kView, kView);
    RULE("View held, then Menu: expected Start at once (Select with Start opens the menu as on a pad)", view_first.step(true, true, now += 10 * kMs, kView, kView).start);
    MenuButton menu_first;
    menu_first.step(true, false, now, 0, kView);
    RULE("Menu alone: expected nothing yet", !menu_first.step(true, true, now += 10 * kMs, 0, kView).start);
    RULE("then A: expected Start with it", menu_first.step(true, true, now += 10 * kMs, kA, kView).start);
    const auto later = menu_first.step(true, true, now += 900 * kMs, 0, kView);
    RULE("still held at 900 ms: expected Start, and no menu", later.start && !later.toggle);
    RULE("let go: expected Start let go, with no tap after", !menu_first.step(true, false, now += 10 * kMs, 0, kView).start);
    MenuButton running;
    running.step(true, false, now, kA, kView);
    running.step(true, true, now += 10 * kMs, kA, kView);
    RULE("A held since before: expected a hold to open the menu all the same", running.step(true, true, now += 520 * kMs, kA, kView).toggle);
}
