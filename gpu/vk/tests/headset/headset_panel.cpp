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

// A panel 1.2 m wide and 0.9 m high, 1.2 m ahead of a head at the room's middle that looks along -Z: its middle at 0 0 -1.2, its
// front to the head
static const Panel kPanel{place_ahead({}, 1.2f), {1.2f, 0.9f}};
// A hand at the head's place (or beside it), pointing right (degrees over 0) and up
static Hand hand(float right, float up, float trigger = 0, Vec3 at = {}) {
    return {true, {lsvk::headset_rules::turn_after(about(0, 1, 0, -right), about(1, 0, 0, up)), at}, trigger};
}
static const Hand kAway = hand(80, 0);   // (well beside the panel)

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
    const Panel left{place_ahead({about(0, 1, 0, 90), {}}, 1.2f), kPanel.size};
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
    const Laser::Edge let_go = l.step(true, kPanel, hands);
    RULE("eased past the click: expected its release, the player's own", let_go.released && !let_go.lost && !l.held);
    RULE("not let go all the way: expected it still the menu's", l.owns(1));
    hands[1].trigger = 0;
    l.step(true, kPanel, hands);
    RULE("let go: expected the trigger the game's again", !l.owns(1));
}

TEST_CASE("the edges are taken in a rim just inside the panel and a band beside it, and a corner takes both") {
    // (a pixel of the 1440 x 1080 page either side of the rim, and of the band's end)
    const auto any = [](float x, float y) { return edges_at(x / 1440, y / 1080, 0.75f).any(); };
    RULE("the rim: expected 20 pixels at the sides and the bottom", any(19, 540) && !any(21, 540) && any(1421, 540) && !any(1419, 540) &&
                                                                        any(720, 1061) && !any(720, 1059));
    RULE("none inside the top, where the tabs are; over it, the band", !any(720, 1) && any(720, -1));
    RULE("the band: expected 72 all round", any(-71, 540) && !any(-73, 540) && any(1511, 540) && !any(1513, 540) && any(720, -71) &&
                                                !any(720, -73) && any(720, 1151) && !any(720, 1153));
    const auto is = [](const Edges& e, int x, int y) { return e.x == x && e.y == y; };
    RULE("expected each edge's own way", is(edges_at(-0.01f, 0.5f, 0.75f), -1, 0) && is(edges_at(1.01f, 0.5f, 0.75f), 1, 0) &&
                                             is(edges_at(0.5f, -0.01f, 0.75f), 0, 1) && is(edges_at(0.5f, 1.01f, 0.75f), 0, -1));
    RULE("the left edge near the top: expected the corner, farther down the edge alone",
         is(edges_at(10.0f / 1440, 50.0f / 1080, 0.75f), -1, 1) && is(edges_at(10.0f / 1440, 90.0f / 1080, 0.75f), -1, 0));
}

TEST_CASE("a trigger pulled at the panel's edge, inside or beside it, sizes: no press, and not the game's until let go") {
    // (the right edge is at 26.57 degrees: the rim from 26.0, the band to 28.8)
    for (const float right : {26.3f, 27.5f}) {
        CAPTURE(right);
        Laser l;
        Hand hands[2] = {kAway, hand(right, 0)};
        l.step(true, kPanel, hands);
        RULE("expected the laser there, at the right edge alone", l.hit.takes && l.hit.edges.x == 1 && l.hit.edges.y == 0 && l.hit.on == (right < 26.5f));
        hands[1].trigger = 1;
        RULE("pulled: expected it sizes, no press", !l.step(true, kPanel, hands).pressed && l.sizes && !l.held);
        RULE("expected the pull the menu's", l.owns(1));
        RULE("the frame after: expected it told once", !l.step(true, kPanel, hands).pressed && !l.sizes);
        hands[1] = hand(0, 0, 1);
        RULE("moved onto the page still pulled: expected no press", !l.step(true, kPanel, hands).pressed && !l.held);
        hands[1].trigger = 0;
        RULE("let go: expected no click, the trigger the game's", !l.step(true, kPanel, hands).released && !l.owns(1));
    }
    Laser l;
    Hand hands[2] = {kAway, hand(30, 0)};
    l.step(true, kPanel, hands);
    hands[1].trigger = 1;
    l.step(true, kPanel, hands);
    RULE("past the band: expected the game's, and nothing sized", !l.hit.takes && !l.sizes && !l.owns(1));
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

TEST_CASE("the aim lost with the trigger held: let go then it is no click, and back before that the drag goes on") {
    Laser l;
    Hand hands[2] = {kAway, hand(0, 0)};
    const auto step = [&](const Hand& right, float trigger, bool aimed = true) {
        hands[1] = right, hands[1].trigger = trigger, hands[1].aimed = aimed;
        return l.step(true, kPanel, hands);
    };
    const auto pulled = [&] { step(hand(0, 0), 0), step(hand(0, 0), 1); };
    pulled();
    const float u = l.u;
    const Laser::Edge out = step(hand(0, 0), 1, false);
    RULE("the aim lost for a frame: expected the drag held, where it was", !out.released && l.held && l.u == u);
    RULE("and the trigger still the menu's", l.owns(1));
    const Laser::Edge on = step(hand(10, 0), 1);
    RULE("the aim back: expected the same drag, at the new place, and no new press", l.held && !on.pressed && !on.released && l.u > u + 0.1f);
    const Laser::Edge there = step(hand(12, 0), 0);
    RULE("then let go: expected a release at the new place, the player's own", there.released && !there.lost && l.u > u + 0.15f);
    pulled(), step(hand(0, 0), 1, false);
    const Laser::Edge gone = step(hand(0, 0), 0, false);
    RULE("let go with the aim lost: expected the release, as no click", gone.released && gone.lost && !l.held);
    pulled(), step(hand(0, 0), 1, false), step(hand(120, 0), 1);
    const Laser::Edge away = step(hand(120, 0), 0);
    RULE("the aim back but turned away from the panel, then let go: expected the release, as no click", away.released && away.lost && !l.held);
    pulled();
    const Laser::Edge beside = step(hand(35, 0), 0);
    RULE("let go beside the panel, the aim known: expected the player's own release", beside.released && !beside.lost);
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
        const Laser::Edge e = l.step(true, kPanel, gone);
        RULE("not read: expected the press let go where it was, and told as no click", !l.held && l.u == u && ((e.released && e.lost) || stopped));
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

TEST_CASE("while a grip holds the panel, its hand keeps the laser and no trigger presses") {
    Laser l;
    Hand hands[2] = {hand(0, 0), hand(10, 0)};
    l.step(true, kPanel, hands, true);
    hands[1].trigger = 1;
    RULE("the holding hand's trigger: expected no press", !l.step(true, kPanel, hands, true).pressed && !l.held);
    hands[0].trigger = 1;
    l.step(true, kPanel, hands, true);
    RULE("the other hand's trigger: expected the laser left where it is", l.hand == 1);
    RULE("expected both pulls kept from the game", l.owns(0) && l.owns(1));
    RULE("the grip let go, the triggers still down: expected no press", !l.step(true, kPanel, hands).pressed && !l.held);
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
    for (const Rect& sign : {kMoveSign, kSizeSign}) {
        CAPTURE(sign.x);
        const bool moves = sign.x == kMoveSign.x;
        const auto white = [&](int x, int y) { return at(sign.x + x, y)[0] == 255 && at(sign.x + x, y)[3] == 255; };
        RULE("a sign: expected a dot in its middle, and nothing between it and its arrowheads", white(31, 31) && at(sign.x + 47, 31)[3] == 0);
        RULE("expected arrowheads left and right", white(31 + 24, 31) && white(32 - 24, 31));
        RULE("expected them up and down where it moves, none where it sizes", white(31, 31 + 24) == moves && white(31, 32 - 24) == moves &&
                                                                               (at(sign.x + 31, 8)[3] == 0) == !moves);
        RULE("expected nothing in its corners", at(sign.x, 0)[3] == 0 && at(sign.x + 63, 63)[3] == 0);
    }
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
/// What the menu is told, a present after another, of what the laser did between two of them: P a press, R a let-go, L one that is
/// no click, each with its place's u in tenths. The laser is at 0.9 since, and the first present is ms after the last of them
static std::string told(Told& t, std::initializer_list<std::pair<char, float>> done, int64_t ms = 60) {
    for (const auto& [what, u] : done) t.step(true, {what == 'P', what != 'P', what == 'L'}, u, 0.5f, 1000 * kMs);
    if (done.size()) t.step(true, {}, 0.9f, 0.5f, 1000 * kMs);
    std::string out;
    for (Told::Did d; t.next(d, (1000 + ms) * kMs);) out += (d.down ? "P" : d.lost ? "L" : "R") + std::to_string((int)std::lround(d.u * 10)) + " ";
    return out;
}
TEST_CASE("a late present tells the menu each press and each let-go by itself, in order, where it was done") {
    Told t;
    CHECK_MESSAGE(told(t, {{'P', 0.2f}, {'R', 0.4f}, {'P', 0.6f}, {'R', 0.6f}}) == "P2 R4 P6 R6 ", "two pulls between two presents: expected both, whole");
    CHECK_MESSAGE(told(t, {{'P', 0.2f}, {'L', 0.4f}}) == "P2 L4 ", "a pull whose aim was lost by its let-go: expected no click, told late too");
    CHECK_MESSAGE(told(t, {{'P', 0.1f}, {'R', 0.1f}, {'P', 0.2f}, {'R', 0.2f}, {'P', 0.3f}, {'R', 0.3f}}) == "P1 R1 P2 R2 ", "three: expected the first two, whole");
    CHECK_MESSAGE((told(t, {{'P', 0.1f}}) == "P1 " && t.held), "pulled: expected it held");
    CHECK_MESSAGE(told(t, {{'R', 0.1f}, {'P', 0.2f}, {'R', 0.2f}, {'P', 0.3f}}) == "R1 P2 R2 ", "let go, a pull, and a third with no room for its let-go: expected no third");
    told(t, {{'P', 0.1f}});
    CHECK_MESSAGE(told(t, {{'L', 0.1f}, {'P', 0.5f}}) == "L1 P5 ", "the controller gone in it, back and pulled again: expected the first let go as no click, then the new press");
    t.step(false, {}, 0, 0, 0);
    CHECK_MESSAGE((told(t, {}) == "L9 " && !t.held), "the menu closed in it: expected it let go once, no click");
    t.step(false, {}, 0, 0, 0);
    CHECK_MESSAGE(told(t, {}) == "", "and closed still: expected nothing more");
    t.step(true, {true, false, false}, 0.3f, 0.5f, 0), t.step(false, {}, 0, 0, 0);
    CHECK_MESSAGE(told(t, {}) == "", "pulled and the menu closed between two presents: expected nothing");
}
TEST_CASE("a present on time tells the menu a press, or a let-go, where the laser is then") {
    Told t;
    CHECK_MESSAGE(told(t, {{'P', 0.2f}}, 50) == "P9 ", "pulled 50 ms ago: expected the press where the laser is now");
    CHECK_MESSAGE(told(t, {{'R', 0.4f}}, 11) == "R9 ", "let go a frame ago: expected the let-go where the laser is now");
    CHECK_MESSAGE(told(t, {{'P', 0.2f}, {'R', 0.4f}}, 11) == "P2 R4 ", "a whole pull before it: expected both where they were done");
    CHECK_MESSAGE(told(t, {{'P', 0.2f}}, 51) == "P2 ", "pulled 51 ms ago: expected the press where it was done");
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
