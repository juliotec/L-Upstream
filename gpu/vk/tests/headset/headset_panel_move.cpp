// Moving and sizing a panel in the headset with a controller (headset_panel_move.h): where the panel stands from the head, the
// point a grip took staying on the laser, the stick's push and pull, its edges' sizing, the limits that keep it before the player and
// readable, whose grip and stick each is, and what is kept. Each rule broken on purpose (cuts.toml's mutants).
#include "check.h"
#include <cmath>
#include "headset_panel.h"
#include "cut/headset_panel_move.inc"
using namespace lsvk::headset_panel;
using lsvk::headset_rules::heading;
#define RULE(what, ...) CHECK_MESSAGE((__VA_ARGS__), what)
static bool near(float a, float b, float by = 2e-3f) { return std::fabs(a - b) < by; }
static bool near(const Vec3& a, const Vec3& b) { return near(a.x, b.x) && near(a.y, b.y) && near(a.z, b.z); }

/// A turn: degrees to the right, then up
static Quat turned(float right, float up) {
    const float y = -right / kDegrees / 2, x = up / kDegrees / 2;
    return lsvk::headset_rules::turn_after({0, std::sin(y), 0, std::cos(y)}, {std::sin(x), 0, 0, std::cos(x)});
}
/// A panel's middle from a place, by plain trigonometry: degrees to the right of -Z, degrees up, metres
static float right_of(const Vec3& at, const Vec3& from = {}) { return std::atan2(at.x - from.x, from.z - at.z) * kDegrees; }
static float above(const Vec3& at, const Vec3& from = {}) {
    return std::atan2(at.y - from.y, std::hypot(at.x - from.x, at.z - from.z)) * kDegrees;
}
static float apart(const Vec3& a, const Vec3& b) { return length(plus(a, b, -1)); }
/// A hand at from that points at a place
static Hand pointing(const Vec3& from, const Vec3& at) {
    Hand h;
    h.aimed = true, h.aim = {turned(right_of(at, from), above(at, from)), from};
    return h;
}

/// The menu's panel at its home before a head that looks along -Z, both hands beside the right hip, pointing past it; frame()
/// is one frame of the controllers' reader
struct Room {
    Pose head;
    Panel panel = panel_at(kMenu, kMenu.home, {}, 0);
    Laser laser;
    Grab grab;
    Vec3 hip{0.2f, -0.3f, -0.2f};
    Hand hands[2] = {pointing(hip, {3, 0, 0}), pointing(hip, {3, 0, 0})};
    bool up = true, tracked = true;
    Laser::Edge edge;   // (what the last frame's trigger did in the menu)

    void frame(float seconds = 0.01f) {
        edge = laser.step(up, panel, hands, grab.does != Grab::None);
        grab.step(up, panel, kMenu, tracked ? &head : nullptr, hands, laser, seconds);
    }
    /// A hand points at a place, its grip and its trigger as they are
    void point(const Vec3& at, int h = 1) {
        const float grip = hands[h].grip, trigger = hands[h].trigger;
        hands[h] = pointing(hands[h].aim.place, at), hands[h].grip = grip, hands[h].trigger = trigger;
        frame();
    }
    float& pull(int h, bool trigger) { return trigger ? hands[h].trigger : hands[h].grip; }
    /// A hand's grip, or its trigger, pulled with its laser on that point of the panel
    void take(float u, float v, int h = 1, bool trigger = false) {
        pull(h, trigger) = 0;
        point(in_room(panel, u, v), h);
        pull(h, trigger) = 1;
        frame();
    }
    void push(float y, int frames) {
        hands[1].stick_y = y;
        for (int i = 0; i < frames; i++) frame(0.05f);
        hands[1].stick_y = 0;
    }
};

TEST_CASE("the menu's home: level, 1.2 m ahead of the head, 1.2 m wide and 4:3") {
    const Pose head{turned(0, -40), {1, 1.6f, 2}};   // (looking down: still level, at the eyes' height)
    const Panel p = panel_at(kMenu, kMenu.home, head.place, heading(head));
    RULE("expected its middle at 1 1.6 0.8", near(p.pose.place, {1, 1.6f, 0.8f}));
    RULE("expected it upright", near(lsvk::headset_rules::rotate(p.pose.turn, {0, 1, 0}), {0, 1, 0}));
    RULE("expected 1.2 m by 0.9 m", near(p.size.w, 1.2f) && near(p.size.h, 0.9f));
}

TEST_CASE("a spot is to the right of the look and above the head, the panel facing the head with no roll") {
    const Panel p = panel_at(kMenu, {30, 20, 2, 1.5f}, {1, 1.6f, 2}, 0);
    RULE("expected its middle 30 degrees right, 20 up, 2 m away", near(right_of(p.pose.place, {1, 1.6f, 2}), 30, 0.01f) &&
                                                                       near(above(p.pose.place, {1, 1.6f, 2}), 20, 0.01f) &&
                                                                       near(apart(p.pose.place, {1, 1.6f, 2}), 2));
    const Vec3 front = lsvk::headset_rules::rotate(p.pose.turn, {0, 0, 1}), across = lsvk::headset_rules::rotate(p.pose.turn, {1, 0, 0});
    RULE("expected its front to the head", near(dot(front, plus({1, 1.6f, 2}, p.pose.place, -1)), 2));
    RULE("expected its top edge level", near(across.y, 0));
    // (looking left: a quarter turn, heading over 0)
    const Panel left = panel_at(kMenu, {0, 0, 2, 1.5f}, {}, 90 / kDegrees);
    RULE("a head looking left: expected the panel to the left", near(left.pose.place, {-2, 0, 0}));
}

TEST_CASE("a panel's spot is the one it was put at, whichever way the head looks") {
    for (const float look : {0.0f, 1.0f, 3.0f, -3.0f})
        for (const float side : {-60.0f, -20.0f, 0.0f, 55.0f})
            for (const float up : {-45.0f, 0.0f, 30.0f}) {
                CAPTURE(look);
                CAPTURE(side);
                CAPTURE(up);
                const Vec3 head{0.3f, 1.7f, -1};
                const Spot s = spot_of(kMenu, panel_at(kMenu, {side, up, 1.4f, 1.6f}, head, look), head, look);
                RULE("expected the same spot back", near(s.side, side, 0.05f) && near(s.up, up, 0.05f) && near(s.away, 1.4f) && near(s.wide, 1.6f));
            }
}

TEST_CASE("the kept numbers give the spot back, and a file's wild ones a panel in reach") {
    const Saved s = saved({-31.44f, 12.26f, 1.2344f, 1.0006f});
    RULE("expected -314, 123, 1234, 1001", s == Saved{-314, 123, 1234, 1001});
    const Spot back = spot_of_saved(kMenu, s);
    RULE("expected -31.4, 12.3, 1.234, 1.001", near(back.side, -31.4f) && near(back.up, 12.3f) && near(back.away, 1.234f) && near(back.wide, 1.001f));
    RULE("the home's: expected 0, 0, 1200, 1200 (the settings' defaults)", saved(kMenu.home) == Saved{0, 0, 1200, 1200});
    const Spot wild = spot_of_saved(kMenu, {1800, -900, 90000, 1});
    RULE("behind, below, 90 m away, 1 mm wide: expected 60 right, 45 down, 3 m, 1.8 m wide", near(wild.side, 60) && near(wild.up, -45) &&
                                                                                                near(wild.away, 3) && near(wild.wide, 1.8f));
    const Spot nothing = spot_of_saved(kMenu, {0, 0, 0, 0});
    RULE("all 0: expected half a metre away, 0.3 m wide", near(nothing.away, 0.5f) && near(nothing.wide, 0.3f));
}

TEST_CASE("a grip on the panel takes it where it is, and the point it took stays on the laser") {
    static const struct { float u, v; } points[] = {{0.5f, 0.5f}, {0.2f, 0.8f}, {0.9f, 0.1f}};
    for (const auto& t : points) {
        CAPTURE(t.u);
        CAPTURE(t.v);
        Room r;
        const Vec3 before = r.panel.pose.place;
        r.take(t.u, t.v);
        RULE("taken: expected it held, to be moved", r.grab.does == Grab::Move && r.grab.hand == 1);
        RULE("taken: expected it where it was", near(r.panel.pose.place, before));
        const float reach = apart(in_room(r.panel, t.u, t.v), r.hip);
        for (const Vec3 to : {Vec3{0.5f, 0.2f, -1}, Vec3{-0.6f, 0.4f, -1}, Vec3{0, -0.5f, -1}}) {
            r.point(to);
            const Hand& h = r.hands[1];
            RULE("the hand turned: expected that point on the laser, as far along it as it was",
                 near(in_room(r.panel, t.u, t.v), plus(h.aim.place, ahead_of(h.aim), reach)));
            const Vec3 front = lsvk::headset_rules::rotate(r.panel.pose.turn, {0, 0, 1});
            RULE("expected its front to the head", near(dot(front, r.panel.pose.place), -length(r.panel.pose.place)));
            RULE("expected its size as it was", near(r.panel.size.w, 1.2f) && near(r.panel.size.h, 0.9f));
        }
        const Panel left = r.panel;
        r.hands[1].grip = 0;
        r.point({0.3f, 0, -1});
        RULE("let go, the hand moved on: expected it left there", r.grab.does == Grab::None && near(r.panel.pose.place, left.pose.place));
    }
}

TEST_CASE("the hand itself moved carries the panel with it") {
    Room r;
    r.take(0.5f, 0.5f);
    const Vec3 before = r.panel.pose.place;
    r.hands[1].aim.place = plus(r.hands[1].aim.place, {0.1f, 0.15f, -0.2f});
    r.frame();
    RULE("expected it 0.1 m right, 0.15 m up and 0.2 m on", near(r.panel.pose.place, plus(before, {0.1f, 0.15f, -0.2f})));
    r.tracked = false;
    const Vec3 held = r.panel.pose.place;
    r.point({0.5f, 0, -1});
    RULE("the head not located: expected it left where it is, still held", r.grab.does == Grab::Move && near(r.panel.pose.place, held));
    r.tracked = true, r.hands[1].aimed = false;
    r.frame();
    RULE("the hand's tracking lost: expected it left where it is, still held", r.grab.does == Grab::Move && near(r.panel.pose.place, held));
}

TEST_CASE("a held panel stays before the player: at most 60 degrees to a side and 45 up or down of the look") {
    Room r;
    r.take(0.5f, 0.5f);
    r.point({5, 0, 1});
    RULE("pointed over the right shoulder: expected 60 right", near(right_of(r.panel.pose.place), 60, 0.05f));
    r.point({-5, 0, 1});
    RULE("over the left: expected 60 left", near(right_of(r.panel.pose.place), -60, 0.05f));
    r.point({0.2f, 5, -0.3f});
    RULE("straight up: expected 45 up", near(above(r.panel.pose.place), 45, 0.05f));
    r.point({0.2f, -5, -0.3f});
    RULE("straight down: expected 45 down", near(above(r.panel.pose.place), -45, 0.05f));
    // (the look turned a half turn to the left with the panel held: it comes along)
    r.head.turn = turned(-180, 0);
    r.point({0.2f, -0.3f, -5});
    const float from_look = std::fabs(within_turn(right_of(r.panel.pose.place) - 180));
    CAPTURE(from_look);
    RULE("the player turned round: expected it 60 degrees from the look again", near(from_look, 60, 0.05f));
}

TEST_CASE("the stick pushes and pulls a held panel, a metre a second, as far as it can still be read") {
    Room r;
    r.hands[1] = pointing({}, {0, 0, -1});   // (from the head's own place, so the laser's length is the panel's distance)
    r.take(0.5f, 0.5f);
    r.push(1, 10);
    RULE("up for half a second: expected 1.7 m away", near(length(r.panel.pose.place), 1.7f, 0.01f));
    r.push(-1, 14);
    RULE("down for 0.7 s: expected 1 m away", near(length(r.panel.pose.place), 1.0f, 0.01f));
    r.push(0.2f, 20);
    RULE("the stick at rest: expected it still", near(length(r.panel.pose.place), 1.0f, 0.01f));
    r.push(1, 100);
    RULE("up for 5 s: expected 2 m, where 1.2 m wide looks as small as it may", near(length(r.panel.pose.place), 2.0f));
    r.push(-1, 3);
    RULE("then down: expected it back at once, however long it was pushed", length(r.panel.pose.place) < 1.95f);
    r.push(-1, 100);
    RULE("down for 5 s: expected 0.8 m, where it looks as large as it may", near(length(r.panel.pose.place), 0.8f));
    r.push(1, 3);
    RULE("then up: expected it back at once", length(r.panel.pose.place) > 0.85f);
    RULE("expected its size as it was", near(r.panel.size.w, 1.2f));
    // (a wide panel stops at the limits in metres)
    CHECK(near(away_within(kMenu, 9, 4), 3));
    CHECK(near(away_within(kMenu, 0.1f, 0.4f), 0.5f));
}

// Where each edge and corner is taken: just inside the panel, and beside it
static const struct EdgeAt { const char* where; float u, v; int x, y; } kEdges[] = {
    {"right edge", 0.99f, 0.5f, 1, 0},   {"left edge", 0.01f, 0.5f, -1, 0},      {"top edge", 0.5f, -0.004f, 0, 1},
    {"bottom edge", 0.5f, 0.99f, 0, -1}, {"top right", 0.99f, 0.004f, 1, 1},     {"bottom left", 0.01f, 0.99f, -1, -1},
    {"top left", 0.01f, 0.004f, -1, 1},  {"bottom right", 0.99f, 0.99f, 1, -1},  {"beside the right", 1.03f, 0.5f, 1, 0},
    {"beside the left", -0.03f, 0.5f, -1, 0}, {"over the top", 0.5f, -0.03f, 0, 1}, {"under the bottom", 0.5f, 1.03f, 0, -1},
    {"off the top right", 1.03f, -0.03f, 1, 1}, {"off the bottom left", -0.03f, 1.03f, -1, -1}};

TEST_CASE("a grip or a trigger at an edge or a corner, just inside or beside it, sizes the panel: its middle and its 4:3 shape stay") {
    for (const bool trigger : {false, true})
    for (const auto& e : kEdges) {
        CAPTURE(trigger);
        CAPTURE(e.where);
        Room r;
        const Panel before = r.panel;
        r.take(e.u, e.v, 1, trigger);
        RULE("expected it held, to be sized by that edge", r.grab.does == Grab::Size && r.grab.edges.x == e.x && r.grab.edges.y == e.y);
        RULE("expected no click of the menu's", !r.laser.held && !r.edge.pressed);
        RULE("taken: expected its size as it was", near(r.panel.size.w, 1.2f));
        const Vec3 from = on_panel(before, e.u, e.v);
        r.point(plus(before.pose.place, from, 1.25f));
        RULE("the laser a quarter farther out: expected it a quarter larger", near(r.panel.size.w, 1.5f) && near(r.panel.size.h, 1.125f));
        r.point(plus(before.pose.place, from, 0.75f));
        RULE("a quarter farther in: expected it a quarter smaller", near(r.panel.size.w, 0.9f) && near(r.panel.size.h, 0.675f));
        RULE("expected its middle where it was", near(r.panel.pose.place, before.pose.place));
        r.push(1, 10);
        RULE("the stick: expected no push while it is sized", near(r.panel.pose.place, before.pose.place));
        r.pull(1, trigger) = 0;
        r.frame();
        RULE("let go: expected it left so, and no click", r.grab.does == Grab::None && !r.edge.released && near(r.panel.size.w, 0.9f));
    }
}

TEST_CASE("off its edges a grip moves the panel and a trigger is the menu's click, at the panel's smallest size too") {
    // (pixels of the 1440 x 1080 page from its sides: just past the rim's 20; none at the top)
    static const struct { const char* where; float x, y; } controls[] = {
        {"the middle", 720, 540}, {"a tab, at the very top", 720, 1}, {"Exit", 1400, 25}, {"the scroll bar", 1417, 500},
        {"the left of a row", 23, 500}, {"the bottom", 720, 1057}};
    for (const float wide : {0.72f, 1.2f, 1.8f})
        for (const auto& c : controls) {
            CAPTURE(wide);
            CAPTURE(c.where);
            Room r;
            r.panel.size = {wide, wide * 0.75f};
            const float u = c.x / 1440, v = c.y / 1080;
            r.take(u, v);
            RULE("a grip: expected it moved", r.grab.does == Grab::Move && !r.grab.edges.any());
            r.hands[1].grip = 0, r.frame();
            r.take(u, v, 1, true);
            RULE("a trigger: expected a click there", r.edge.pressed && r.laser.held && r.grab.does == Grab::None);
            RULE("expected it at that pixel", near(r.laser.u * 1440, c.x, 0.5f) && near(r.laser.v * 1080, c.y, 0.5f));
            r.point(in_room(r.panel, 1.02f, 0.5f));
            RULE("dragged over the edge: expected the click's drag to go on", r.laser.held && r.grab.does == Grab::None);
        }
}

TEST_CASE("past the band beside the panel no pull is the panel's") {
    for (const bool trigger : {false, true})
        for (const Vec3 at : {Vec3{1.06f, 0.5f, 0}, Vec3{-0.06f, 0.5f, 0}, Vec3{0.5f, -0.08f, 0}, Vec3{0.5f, 1.08f, 0}}) {
            Room r;
            r.take(at.x, at.y, 1, trigger);
            RULE("expected the game's, and nothing held", r.grab.does == Grab::None && !r.laser.held && !r.laser.hit.takes &&
                                                              !(trigger ? r.laser.owns(1) : r.grab.owns(1)));
        }
}

TEST_CASE("a trigger that sizes is the panel's as a grip is: either hand, no click, never the game's until let go") {
    for (const int h : {0, 1}) {
        CAPTURE(h);
        Room r;
        r.hands[1 - h].aimed = false;
        r.take(1.02f, 0.5f, h, true);
        RULE("expected that hand to size it", r.grab.does == Grab::Size && r.grab.hand == h && r.laser.hand == h);
        RULE("expected its pull and its stick not the game's", r.laser.owns(h) && r.grab.sticks[h]);
        r.point(in_room(r.panel, 0.5f, 0.5f), h);
        RULE("dragged over the page: expected no click", r.grab.does == Grab::Size && !r.laser.held);
        r.hands[h].trigger = 0.3f;
        r.frame();
        RULE("eased past the click: expected it let go, no click, the pull still not the game's",
             r.grab.does == Grab::None && !r.edge.released && !r.laser.held && r.laser.owns(h));
        r.hands[h].trigger = 0;
        r.frame();
        RULE("let go: expected the game's again", !r.laser.owns(h));
    }
    // (both hands at an edge: the laser's sizes, the other's trigger brings no laser over and takes nothing)
    Room r;
    r.take(1.02f, 0.5f, 1, true);
    r.take(-0.02f, 0.5f, 0, true);
    RULE("the other hand's trigger too: expected the first's still", r.grab.hand == 1 && r.laser.hand == 1);
    Room other;
    other.point(in_room(other.panel, 1.02f, 0.5f));
    other.take(-0.02f, 0.5f, 0, true);
    RULE("a hand without the laser: expected its trigger to bring the laser over alone", other.laser.hand == 0 && other.grab.does == Grab::None);
}

TEST_CASE("a grip and a trigger together: the one that took the panel holds it, the other does nothing") {
    for (const bool trigger : {false, true}) {
        CAPTURE(trigger);
        Room r;
        r.take(1.02f, 0.5f, 1, trigger);
        r.pull(1, !trigger) = 1;
        r.frame();
        RULE("the other pulled too: expected it sized on, no click", r.grab.does == Grab::Size && !r.edge.pressed && !r.laser.held);
        r.pull(1, !trigger) = 0;
        r.frame();
        RULE("and let go: expected it still sized", r.grab.does == Grab::Size);
        r.pull(1, !trigger) = 1;
        r.frame();
        r.pull(1, trigger) = 0;
        r.point(in_room(r.panel, 0.5f, 0.5f));
        RULE("the first let go, the other still pulled: expected nothing held and no click",
             r.grab.does == Grab::None && !r.laser.held && !r.edge.pressed);
        RULE("expected neither the game's", (trigger ? r.grab.owns(1) : r.laser.owns(1)));
    }
    Room both;
    both.point(in_room(both.panel, 1.02f, 0.5f));
    both.hands[1].grip = both.hands[1].trigger = 1;
    both.frame();
    RULE("both at once: expected it sized", both.grab.does == Grab::Size && !both.laser.held);
}

TEST_CASE("sized as small and as large as it can still be read, and no smaller or larger") {
    Room r;
    r.take(0.99f, 0.5f);
    r.point({0.01f, 0, -1.2f});
    RULE("dragged to the middle: expected 0.72 m wide, 0.6 of its distance", near(r.panel.size.w, 0.72f));
    r.point({-0.5f, 0, -1.2f});
    RULE("past the middle: expected the same", near(r.panel.size.w, 0.72f));
    r.point({3, 0, -1.2f});
    RULE("dragged far out: expected 1.8 m wide, 1.5 of its distance", near(r.panel.size.w, 1.8f));
    // (walked up to half a metre from it: 1.8 m is past what a panel so near may have)
    r.hands[1].grip = 0, r.frame();
    r.head.place = {0, 0, -0.7f};
    r.take(0.99f, 0.5f);
    RULE("taken past the limits: expected its size as it was", near(r.panel.size.w, 1.8f));
}

TEST_CASE("the sign's arrowheads lie along the way an edge sizes") {
    RULE("a side: expected them left and right", edges_turn({1, 0}) == 0 && edges_turn({-1, 0}) == 0);
    RULE("the top or the bottom: expected them up and down", edges_turn({0, 1}) == 90 && edges_turn({0, -1}) == 90);
    RULE("the top right and the bottom left: expected them turned to those corners", edges_turn({1, 1}) == 45 && edges_turn({-1, -1}) == 45);
    RULE("the other two: expected them turned the other way", edges_turn({-1, 1}) == -45 && edges_turn({1, -1}) == -45);
}

TEST_CASE("a grip that starts on the panel is never the game's until let go; one that starts beside it always is") {
    Room r;
    r.point(in_room(r.panel, 0.5f, 0.5f));
    r.hands[1].grip = 0.2f;
    r.frame();
    RULE("a light pull: expected it the panel's already, holding nothing yet", r.grab.owns(1) && r.grab.does == Grab::None);
    r.hands[1].grip = 0.8f;
    r.frame();
    RULE("a full pull: expected it held", r.grab.does == Grab::Move);
    r.hands[1].grip = 0.5f;
    r.frame();
    RULE("eased a little: expected it still held", r.grab.does == Grab::Move);
    r.hands[1].grip = 0.3f;
    r.frame();
    RULE("eased past the click: expected it let go, the grip still not the game's", r.grab.does == Grab::None && r.grab.owns(1));
    r.hands[1].grip = 0;
    r.frame();
    RULE("let go: expected the game's again", !r.grab.owns(1));

    r.point({3, 0, -1});
    r.hands[1].grip = 1;
    r.frame();
    RULE("pulled beside the panel: expected the game's", !r.grab.owns(1) && r.grab.does == Grab::None);
    r.point(in_room(r.panel, 0.5f, 0.5f));
    RULE("moved onto it, still pulled: expected the game's, and nothing held", !r.grab.owns(1) && r.grab.does == Grab::None);
}

TEST_CASE("the menu closed or the controller gone while a trigger sizes the panel: let go, no click, the pull not the game's until its next") {
    for (const bool closed : {true, false}) {
        CAPTURE(closed);
        Room r;
        r.take(1.02f, 0.5f, 1, true);
        (closed ? r.up : r.hands[1].there) = false;
        r.frame();
        RULE("expected it let go, and no click", r.grab.does == Grab::None && !r.edge.released && !r.laser.held);
        r.up = r.hands[1].there = true;
        r.frame();
        RULE("back with the trigger still pulled: expected nothing held, the pull not the game's", r.grab.does == Grab::None && r.laser.owns(1));
    }
    Room r;
    r.take(1.02f, 0.5f, 1, true);
    r.grab.drop();
    r.frame();
    RULE("the panel set before the player anew: expected it let go, the pull still not the game's", r.grab.does == Grab::None && r.laser.owns(1));
}

TEST_CASE("the aim lost while a grip or a trigger holds the panel: it stays as it is, on again with the aim, and let go then clicks nothing") {
    struct Way { const char* what; float u; bool trigger; Grab::Does does; };
    for (const Way& way : {Way{"moved by a grip", 0.5f, false, Grab::Move}, Way{"sized by a grip", 1.02f, false, Grab::Size}, Way{"sized by a trigger", 1.02f, true, Grab::Size}}) {
        CAPTURE(way.what);
        Room r;
        r.take(way.u, 0.5f, 1, way.trigger);
        const Panel held = r.panel;
        const auto as_it_was = [&] { return near(r.panel.pose.place, held.pose.place) && near(r.panel.size.w, held.size.w); };
        r.hands[1].aimed = false;
        r.frame();
        RULE("the aim lost: expected it held still, where and as large as it was", r.grab.does == way.does && as_it_was());
        r.point(in_room(held, way.u + 0.05f, 0.5f));
        RULE("the aim back, 0.06 m to the right: expected the hold to go on from there", r.grab.does == way.does && !as_it_was());
        const Panel last = r.panel;
        r.hands[1].aimed = false;
        r.pull(1, way.trigger) = 0;
        r.frame();
        RULE("let go with the aim lost: expected it left there", r.grab.does == Grab::None && near(r.panel.pose.place, last.pose.place) && near(r.panel.size.w, last.size.w));
        RULE("expected nothing told to the menu", !r.edge.pressed && !r.edge.released);
    }
}

TEST_CASE("the menu closed or the controller gone while a grip holds the panel: let go, the grip not the game's until its next pull") {
    for (const bool closed : {true, false}) {
        CAPTURE(closed);
        Room r;
        r.take(0.5f, 0.5f);
        (closed ? r.up : r.hands[1].there) = false;
        r.frame();
        RULE("expected it let go", r.grab.does == Grab::None);
        r.up = r.hands[1].there = true;
        r.frame();
        RULE("back with the grip still pulled: expected nothing held, the grip not the game's", r.grab.does == Grab::None && r.grab.owns(1));
        r.up = false, r.hands[1].grip = 0;
        r.frame();
        r.hands[1].grip = 1;
        r.frame();
        RULE("the next pull with the menu closed: expected the game's", !r.grab.owns(1));
    }
    Room r;
    r.take(0.5f, 0.5f);
    r.grab.drop();
    r.frame();
    RULE("the panel set before the player anew: expected it let go, the grip still not the game's", r.grab.does == Grab::None && r.grab.owns(1));
}

TEST_CASE("the holding hand's stick is the panel's until it is back in the middle; the other hand's never") {
    Room r;
    RULE("before: expected both the game's", !r.grab.sticks[0] && !r.grab.sticks[1]);
    r.take(0.5f, 0.5f);
    RULE("held: expected the right one the panel's, the left one not", r.grab.sticks[1] && !r.grab.sticks[0]);
    r.hands[1].grip = 0, r.hands[1].stick_x = 0.9f;
    r.frame();
    RULE("let go with the stick still pushed: expected it still the panel's (no scroll, no step in the game)", r.grab.sticks[1]);
    r.hands[1].stick_x = 0.1f;
    r.frame();
    RULE("the stick back in the middle: expected it the game's again", !r.grab.sticks[1]);
}

TEST_CASE("one hand holds the panel: either's grip takes it, and never in the middle of a click") {
    Room r;
    r.take(0.5f, 0.5f, 0);
    RULE("the left's grip: expected it held at once, the laser there", r.grab.does == Grab::Move && r.grab.hand == 0 && r.laser.hand == 0);
    const Vec3 before = r.panel.pose.place;
    r.hands[1].grip = 0;
    r.point(in_room(r.panel, 0.5f, 0.5f));
    r.hands[1].grip = 1;
    r.frame();
    RULE("the right's grip too: expected it still the left's, and still", r.grab.hand == 0 && near(r.panel.pose.place, before));
    RULE("expected neither grip the game's", r.grab.owns(0) && r.grab.owns(1));

    Room click;
    click.point(in_room(click.panel, 0.5f, 0.5f));
    click.hands[1].trigger = 1;
    click.frame();
    click.hands[1].grip = 1;
    click.frame();
    RULE("a grip in a trigger's drag: expected the drag to go on, nothing held", click.laser.held && click.grab.does == Grab::None);
}

TEST_CASE("a spot let go is given to the settings once, and Reset panel wins over one on its way") {
    Handover h;
    Saved got;
    RULE("nothing moved: expected nothing to keep", !h.take(got) && !h.reset_asked());
    h.put({1, 2, 3, 4}), h.put({5, 6, 7, 8});
    RULE("moved twice: expected the last, once", h.take(got) && got == Saved{5, 6, 7, 8} && !h.take(got));
    h.put({1, 2, 3, 4});
    h.reset();
    RULE("let go, then reset before it was kept: expected nothing to keep", !h.take(got));
    h.put({1, 2, 3, 4});
    RULE("let go before the reset was seen: expected nothing to keep either", !h.take(got));
    RULE("expected the reset told once", h.reset_asked() && !h.reset_asked());
    h.put({1, 2, 3, 4});
    RULE("moved after it: expected it kept", h.take(got) && got == Saved{1, 2, 3, 4});
}

TEST_CASE("what is kept: a moved panel's place from the look it was set by, a sized one's width alone") {
    const Pose set{turned(-0.5f * kDegrees, 0), {}};   // (the head as the menu opened)
    Stand s;
    s.set(kMenu, {-400, 100, 1200, 1200}, set);
    // (the player has turned to it, and moves it 5 degrees more to the left)
    const Pose now{turned(-1.2f * kDegrees, 0), {0.1f, 1.6f, 0}};
    const Panel moved = panel_at(kMenu, {-45, 10, 1.2f, 1.2f}, now.place, 0.5f);
    RULE("held: expected nothing to keep yet", !s.step(kMenu, Grab::Move, moved, &now) && !s.step(kMenu, Grab::Move, moved, nullptr));
    RULE("let go: expected it kept, once", s.step(kMenu, Grab::None, moved, &now) && !s.step(kMenu, Grab::None, moved, &now));
    RULE("moved: expected 45 degrees left, not 5", near(s.spot.side, -45, 0.05f) && near(s.spot.up, 10, 0.05f) && near(s.spot.away, 1.2f));
    Panel sized = moved;
    sized.size = {1.5f, 1.125f};
    const Pose back{set.turn, {0, 0, 0.3f}};
    s.step(kMenu, Grab::Size, sized, &back);
    RULE("sized from a step back: expected its place as it was, 1.5 m wide", near(s.spot.side, -45, 0.05f) && near(s.spot.away, 1.2f) && near(s.spot.wide, 1.5f));
}

TEST_CASE("where it is set: the settings' spot the first time, then a grip's or a reset's, though the settings still have an older one") {
    const Pose head{};
    const Saved older{-300, 0, 1200, 1200}, home = saved(kMenu.home);
    const auto side = [](const Stand& s) { return s.spot.side; };
    Stand s;
    s.set(kMenu, older, head);
    RULE("the first time: expected the settings' 30 degrees left", near(side(s), -30));
    // (moved to 50 left, let go: the settings have 30 left yet)
    s.step(kMenu, Grab::Move, panel_at(kMenu, {-50, 0, 1.2f, 1.2f}, {}, 0), &head), s.step(kMenu, Grab::None, {}, &head);
    s.set(kMenu, older, head);
    RULE("moved, then set again: expected 50 left, not the settings' 30", near(side(s), -50, 0.05f));
    // (held on to 20 right as a recenter sets it again: let go there)
    s.step(kMenu, Grab::Move, panel_at(kMenu, {20, 0, 1.2f, 1.2f}, {}, 0), &head);
    s.set(kMenu, older, head);
    RULE("a recenter while held: expected 20 right, and that kept", s.step(kMenu, Grab::None, {}, &head) && near(side(s), 20, 0.05f));
    s.reset(kMenu);
    s.set(kMenu, older, head);
    RULE("reset, the settings still 30 left: expected the home", saved(s.spot) == home);
    // (held as the reset comes: let go at the home)
    s.step(kMenu, Grab::Move, panel_at(kMenu, {-50, 0, 1.2f, 1.2f}, {}, 0), &head);
    s.reset(kMenu);
    s.set(kMenu, older, head);
    RULE("reset while held: expected the home, and that kept", s.step(kMenu, Grab::None, {}, &head) && saved(s.spot) == home);
    Stand fresh;
    fresh.reset(kMenu);
    fresh.set(kMenu, older, head);
    RULE("reset before it was ever set: expected the home", saved(fresh.spot) == home);
}
