/* (longshot) The Insert menu's panel in the headset as plain functions (docs/dev/reference/headset.md#the-menus-panel): its
   picture's size, where a controller's laser meets a panel, which pulls of a trigger are the menu's, whether the laser or another
   input has the menu's pointer, how the window shows a frame laid out for the panel, and a hold of the Menu button (or the right
   stick's click) against a tap. Where a panel stands, and moving it: headset_panel_move.h. No Vulkan and no OpenXR:
   gpu/vk/tests/headset/headset_panel.cpp compiles them as they are. */
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>

#include "headset_rules.h"

namespace lsvk::headset_panel {

using headset_rules::Pose;
using headset_rules::Quat;
using headset_rules::Size;
using headset_rules::Vec3;

// ---- the panel's picture, in pixels ----

constexpr uint32_t kWide = 1440, kHigh = 1080;

/// A frame laid out for the panel shown in a picture of another size (the window's, a shot's): scaled to fit, centred
struct Fit {
    float k = 1, x = 0, y = 0;   // (a point p of the frame is at p * k + (x, y))
};
inline Fit fit_in(float w, float h) {
    const float k = std::min(w / (float)kWide, h / (float)kHigh);
    return {k, (w - (float)kWide * k) * 0.5f, (h - (float)kHigh * k) * 0.5f};
}
/// A point of that picture in the frame's pixels, x or y (at: the fit's x or y)
inline float to_frame(const Fit& f, float p, float at) { return (p - at) / f.k; }
/// A point of the frame in that picture's pixels
inline float to_picture(const Fit& f, float p, float at) { return p * f.k + at; }

// ---- the laser ----

inline Vec3 plus(const Vec3& a, const Vec3& b, float k = 1) { return {a.x + b.x * k, a.y + b.y * k, a.z + b.z * k}; }
inline float dot(const Vec3& a, const Vec3& b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
inline Vec3 cross(const Vec3& a, const Vec3& b) { return {a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x}; }
inline float length(const Vec3& a) { return std::sqrt(dot(a, a)); }
/// The way a controller points
inline Vec3 ahead_of(const Pose& hand) { return headset_rules::rotate(hand.turn, {0, 0, -1}); }

/// A panel in the room: its middle's place and its turn (its front along its z), its size in metres
struct Panel {
    Pose pose;
    Size size;
};

/// What a pull does where a controller points: which of the panel's edges it sizes it by. x and y: 1 the right, the top; -1 the
/// left, the bottom; 0 neither, both 0 for none
struct Edges {
    int x = 0, y = 0;
    bool any() const { return x || y; }
};
// Where an edge is taken, by a grip or a trigger alike, in the panel's widths: a band beside the panel (kEdge), and a rim just
// inside its sides and its bottom, narrower than the margins its page leaves free, so a trigger there never takes a click from a
// control (game/crates/ui/src/menu_layout.rs checks it). None inside its top: the tabs reach it. Near a corner, both edges
constexpr float kEdge = 0.05f, kRim = 20.0f / (float)kWide;
/// The edges at u, v (0 to 1 across and down the panel, past those beside it) of a panel this high for its width
inline Edges edges_at(float u, float v, float tall) {
    const float left = u, right = 1 - u, top = v * tall, bottom = (1 - v) * tall;
    if (std::min({left, right, top, bottom}) < -kEdge) return {};
    if (std::min({left, right, bottom}) >= kRim && top >= 0) return {};
    return {left < kEdge ? -1 : right < kEdge ? 1 : 0, top < kEdge ? 1 : bottom < kEdge ? -1 : 0};
}

/// Where a controller points on a panel
struct Hit {
    bool front = false;    // (the controller is on the panel's front side)
    bool meets = false;    // (and its laser meets the panel's plane, on the panel or beside it)
    bool on = false;       // (on the panel)
    bool takes = false;    // (a pull there is the panel's: on it, or in the band beside it)
    Edges edges;           // (the edges taken there)
    float u = 0, v = 0;    // (where, 0 to 1 across and down the panel; past those beside it)
    float metres = 0;      // (how far along the laser)
};
inline Hit aim_at(const Panel& panel, const Pose& hand) {
    const Quat back = headset_rules::turn_back(panel.pose.turn);   // (the room in the panel's frame: x right, y up, z out of its front)
    const Vec3 from = headset_rules::rotate(back, plus(hand.place, panel.pose.place, -1));
    const Vec3 way = headset_rules::rotate(back, ahead_of(hand));
    Hit h;
    h.front = from.z > 0;
    h.meets = h.front && way.z < -1e-3f;
    if (!h.meets) return h;
    h.metres = from.z / -way.z;
    h.u = (from.x + way.x * h.metres) / panel.size.w + 0.5f;
    h.v = 0.5f - (from.y + way.y * h.metres) / panel.size.h;
    h.on = h.u >= 0 && h.u <= 1 && h.v >= 0 && h.v <= 1;
    h.edges = edges_at(h.u, h.v, panel.size.h / panel.size.w);
    h.takes = h.on || h.edges.any();
    return h;
}

/// What a frame reads of one hand
struct Hand {
    bool aimed = false;   // (its pose is tracked)
    Pose aim;
    float trigger = 0;    // (0 to 1)
    bool there = true;    // (the runtime reads this controller now)
    float grip = 0;       // (0 to 1)
    float stick_x = 0, stick_y = 0;
    bool grips = true, triggers = true;   // (the controller has a grip, a trigger to pull)
};

// (a trigger or a grip at kRest or under is let go: a pull that starts from there on the panel is the menu's; it presses at
// kPress, and is up again under kRelease)
constexpr float kRest = 0.1f, kPress = 0.55f, kRelease = 0.45f;

/// One trigger's or grip's pulls. One is the panel's from its first movement when it starts on it or at its edges, and stays the
/// panel's until it is seen let go, the panel gone or the controller not read meanwhile or not (owned: the game must not see
/// it). One already pulled as the panel comes up, or as the controller comes back, is no press until it was let go
struct Pull {
    bool rested = false, owned = false, down = false;

    /// A frame: the controller read or not, its pull, at the panel or not. Whether it is pressed now
    bool step(bool there, float pull, bool takes) {
        if (!there) return lost(), false;
        const bool rests = !(pull > kRest);
        if (rests) owned = false;
        else if (rested && takes) owned = true;
        rested = rests;
        const bool was = down;
        down = pull >= (was ? kRelease : kPress);
        return down && !was;
    }
    void lost() { rested = false, down = true; }
};

/// The one laser and what its trigger does: owns() says which triggers the game must not see
struct Laser {
    int hand = 1;             // (whose it is: the right's at first, then the hand whose trigger, or grip, was pressed last)
    bool held = false;        // (its press, begun on the panel)
    bool sizes = false;       // (this frame its trigger was pulled on an edge: no press, headset_panel_move.h sizes the panel)
    Hit hit;                  // (where it points)
    Hit at[2];                // (and where each hand does)
    float u = 0.5f, v = 0.5f; // (the pointer: where the laser last met the panel's plane)
    Pull pulls[2];

    struct Edge {
        bool pressed = false, released = false;
        bool lost = false;    // (released with no laser on the panel's plane, the controller gone, its aim lost or turned away: no click)
    };
    /// A frame: the panel up or not (its hands' triggers are followed all the same). gripped: it is being moved or sized, by a
    /// hand that keeps the laser, and no trigger presses
    Edge step(bool up, const Panel& panel, const Hand hands[2], bool gripped = false) {
        bool pressed[2];
        for (int h = 0; h < 2; h++) {
            at[h] = up && hands[h].there && hands[h].aimed ? aim_at(panel, hands[h].aim) : Hit{};
            pressed[h] = pulls[h].step(hands[h].there, hands[h].trigger, at[h].takes) && up;
        }
        Edge e;
        sizes = false;
        if (!up) return held = false, hit = {}, e;
        const bool was_held = held;
        held = held && hands[hand].there && pulls[hand].down;
        e.released = was_held && !held, e.lost = e.released && !at[hand].meets;   // (u, v are an older place then)
        if (!was_held && !gripped) {
            const int other = 1 - hand;
            if (hands[other].aimed && (pressed[other] || !hands[hand].aimed)) {
                hand = other;   // (a press that brings the laser over is no click: it was not seen pointing there)
            } else if (pressed[hand] && pulls[hand].owned && at[hand].takes) {
                if (at[hand].edges.any()) sizes = true;
                else held = e.pressed = true;
            }
        }
        hit = at[hand];
        if (hit.meets && (hit.on || held || e.released)) u = hit.u, v = hit.v;   // (a drag goes on past the panel's edge)
        return e;
    }
    bool owns(int h) const { return pulls[h].owned; }
    /// The controllers no longer read (the session stopped)
    void lost() { held = sizes = false, hit = {}, pulls[0].lost(), pulls[1].lost(); }
};

/// The laser's presses as the menu is told them, a present at a time: each press and each let-go by itself, in order. A present on
/// time has it where the laser is then, as the rest of the drag; a late one where it was done, wherever the hand went on to
struct Told {
    static constexpr int64_t kLateNs = 50'000'000;   // (a present that takes one done longer ago is late)
    struct Did { bool down = false, lost = false; float u = 0, v = 0; int64_t ns = 0; bool alone = false; };   // (alone: with none before it untold)
    bool held = false;            // (what the menu was told last: a press, not let go)
    float u = 0.5f, v = 0.5f;     // (where the laser is now)

    /// A frame of the headset's, after the laser's own step
    void step(bool up, const Laser::Edge& e, float at_u, float at_v, int64_t now) {
        if (!up) return drop();
        u = at_u, v = at_v;
        const bool down = waiting ? queue[waiting - 1].down : held, alone = !waiting;
        // (a press only with room for its let-go too: two whole ones between two presents, and no more)
        if (e.released && down) queue[waiting++] = {false, e.lost, u, v, now, alone};
        else if (e.pressed && !down && waiting + 2 <= kMost) queue[waiting++] = {true, false, u, v, now, alone};
    }
    /// What the menu was not told is not told any more, and a press it was told is let go, as no click
    void drop() {
        waiting = 0;
        if (held) queue[waiting++] = {false, true, u, v};
    }
    /// A present: the next thing done, or false for none
    bool next(Did& out, int64_t now) {
        if (!waiting) return false;
        out = queue[0], held = out.down;
        if (out.alone && waiting == 1 && now - out.ns <= kLateNs) out.u = u, out.v = v;
        for (int i = 1; i < waiting; i++) queue[i - 1] = queue[i];
        waiting--;
        return true;
    }

private:
    static constexpr int kMost = 4;
    Did queue[kMost];
    int waiting = 0;
};

/// The laser as a flat strip from one point to another, its long side (y) along it, turned about it to face the eye. ok false:
/// no length, or the eye is on its line
struct Strip {
    Pose pose;
    float metres = 0;
    bool ok = false;
};
inline Quat turn_of(const Vec3& x, const Vec3& y, const Vec3& z) {   // (the turn whose axes these are: unit, right-handed)
    const float t = x.x + y.y + z.z;
    if (t > 0) {
        const float s = 2 * std::sqrt(t + 1);
        return {(y.z - z.y) / s, (z.x - x.z) / s, (x.y - y.x) / s, s / 4};
    }
    if (x.x > y.y && x.x > z.z) {
        const float s = 2 * std::sqrt(1 + x.x - y.y - z.z);
        return {s / 4, (y.x + x.y) / s, (z.x + x.z) / s, (y.z - z.y) / s};
    }
    if (y.y > z.z) {
        const float s = 2 * std::sqrt(1 + y.y - x.x - z.z);
        return {(y.x + x.y) / s, s / 4, (z.y + y.z) / s, (z.x - x.z) / s};
    }
    const float s = 2 * std::sqrt(1 + z.z - x.x - y.y);
    return {(z.x + x.z) / s, (z.y + y.z) / s, s / 4, (x.y - y.x) / s};
}
inline Strip strip(const Vec3& from, const Vec3& to, const Vec3& eye) {
    Strip s;
    const Vec3 along = plus(to, from, -1);
    s.metres = length(along);
    if (!(s.metres > 1e-3f)) return s;
    const Vec3 y{along.x / s.metres, along.y / s.metres, along.z / s.metres};
    s.pose.place = plus(from, along, 0.5f);
    const Vec3 to_eye = plus(eye, s.pose.place, -1);
    Vec3 z = plus(to_eye, y, -dot(to_eye, y));
    const float l = length(z);
    if (!(l > 1e-3f)) return s;
    z = {z.x / l, z.y / l, z.z / l};
    s.pose.turn = turn_of(cross(y, z), y, z);
    s.ok = true;
    return s;
}

/// What a stick held at y for seconds gives, up over 0: a_second for each second at its end
constexpr float kStickDead = 0.25f, kNotchesASecond = 14;
inline float pushed(float y, float seconds, float a_second) {
    const float push = std::clamp((std::fabs(y) - kStickDead) / (1 - kStickDead), 0.0f, 1.0f);
    return std::copysign(push * a_second * std::clamp(seconds, 0.0f, 0.1f), y);
}
/// Its scroll, in a mouse wheel's notches
inline float scrolled(float y, float seconds) { return pushed(y, seconds, kNotchesASecond); }

/// The laser's picture, RGBA or BGRA (greys), white and soft at its edges: its dot, a piece of its strip, and the dot with the
/// sign of what a pull does there (headset_panel_move.h), small arrowheads around it: four, a grip moves the panel; two, left and
/// right, a grip or a trigger sizes it. The dots and the arrowheads have a dark rim, so a light page shows them too.
/// Premultiplied, encoded for an sRGB image where it is one
struct Rect {
    int32_t x, y, w, h;
};
constexpr uint32_t kLightWide = 256, kLightHigh = 64;
constexpr Rect kDot{0, 0, 64, 64}, kStrip{80, 8, 32, 48}, kMoveSign{128, 0, 64, 64}, kSizeSign{192, 0, 64, 64};
constexpr float kDotMetres = 0.022f, kSignMetres = 0.044f, kStripMetres = 0.006f;   // (a sign's own dot is as large as the plain one)
inline void paint_light(uint8_t* out, bool srgb) {
    const auto soft = [](float inside) { return std::clamp(inside, 0.0f, 1.0f); };   // (a pixel's worth of edge)
    // (how far inside an arrowhead at along from the middle, beside its axis by off: its tip at 28 pixels, its back at 20)
    const auto head = [](float along, float off) { return std::min((28 - along - std::fabs(off)) * 0.7071f, along - 20); };
    for (int y = 0; y < (int)kLightHigh; y++)
        for (int x = 0; x < (int)kLightWide; x++, out += 4) {
            const float dx = std::fmod((float)x, 64.0f) - 31.5f, dy = (float)y - 31.5f;
            const float r = std::hypot(dx, dy), off = std::fabs((float)x - 95.5f);
            float light = soft(20 - r), alpha = std::max(light, 0.6f * soft((30 - r) / 3));
            if (x >= kMoveSign.x) {
                float in = std::max(10 - r, head(std::fabs(dx), dy));
                if (x < kSizeSign.x) in = std::max(in, head(std::fabs(dy), dx));
                light = soft(in), alpha = std::max(light, 0.6f * soft((in + 3) / 2));
            } else if (x >= kDot.w) light = alpha = 0.65f * soft((14 - off) / 9);
            const float v = !srgb ? light : light <= 0.0031308f ? light * 12.92f : 1.055f * std::pow(light, 1 / 2.4f) - 0.055f;
            out[0] = out[1] = out[2] = (uint8_t)(v * 255 + 0.5f), out[3] = (uint8_t)(alpha * 255 + 0.5f);
        }
}

// ---- the menu's pointer: the laser's or the mouse's ----

/// Whichever was used last has it. A laser nobody uses rests where it is: after a press on the pad or the keys, or the mouse
/// used, a hand's small movements move nothing in the menu until it has gone kWake pixels or its trigger or stick is used
constexpr float kWake = 24;
struct Turn {
    bool laser = true, awake = false;
    float x = 0, y = 0;   // (where the menu is told the laser is: its last place while it rests, scrolls or is not read)

    void menu_opened() { *this = {}; }
    void pad_used() { awake = placed = false; }
    void mouse_used() { laser = awake = placed = false; }
    /// The laser at to_x, to_y (pixels), on the panel or in a drag past its edge (on); its trigger pulled, its stick scrolling
    void step(bool on, float to_x, float to_y, bool trigger, bool scrolls) {
        if (trigger || (scrolls && on)) laser = awake = true;
        if (!on) return;
        if (!placed) from_x = to_x, from_y = to_y, placed = true;
        if (std::hypot(to_x - from_x, to_y - from_y) > kWake) laser = awake = true;
        // (what scrolls stays under the pointer: a tremble moves nothing then either)
        const bool still = told && (!awake || (scrolls && !trigger && std::hypot(to_x - x, to_y - y) <= kWake));
        if (!still) x = to_x, y = to_y, told = true;
    }

private:
    bool placed = false, told = false;
    float from_x = 0, from_y = 0;
};

// ---- the Menu button: held, it opens or closes the Insert menu; tapped, or pressed with another button, it is the pad's Start ----
// (the right stick's click is a second one: its hold is counted the same way, its Start not used, for the game has its press)

constexpr int64_t kHoldNs = 500'000'000;   // (held this long, a press is the Insert menu's)
constexpr int64_t kTapNs = 100'000'000;    // (a tap presses Start this long, from its release)
struct MenuButton {
    struct Out {
        bool toggle = false;   // (this frame: the Insert menu opened or closed)
        bool start = false;    // (Start is pressed now)
    };
    /// A frame at now: the controller there or not, its button pressed, the other buttons down on both (others), and which of
    /// them make a pair with it already held (pairs: the pad's Back). One press gives the toggle, once, or the tap, never both; a
    /// press the controller went away in gives neither. With another button pressed during it, it is Start as long as it is held:
    /// a chord (Select with Start, a shortcut that starts with Start)
    Out step(bool there, bool pressed, int64_t now, uint32_t others = 0, uint32_t pairs = 0) {
        Out o;
        if (!there) return down = spent = true, chord = false, start_until = 0, o;   // (still held as it comes back: no press)
        if (pressed && !down) down = true, spent = chord = false, since = now, before = others & ~pairs;
        else if (!pressed && down) down = chord = false, start_until = spent ? start_until : now + kTapNs;
        before &= others;
        if (down && !spent && (others & ~before)) spent = chord = true;
        if (down && !spent && now - since >= kHoldNs) spent = o.toggle = true;
        o.start = chord || now < start_until;
        return o;
    }

private:
    bool down = true, spent = true, chord = false;
    uint32_t before = 0;   // (the others held since before the press: no chord of its own)
    int64_t since = 0, start_until = 0;
};

/// The right stick's click as the game reads it. Its press is the game's at once; from a hold's half second it reads down until
/// the hold is told (or lapses), so its let-go always comes after. Told, the click is the menu's until it is let go. A present
/// can be so late that the click was let go, and pressed again, before that: the game then reads the first press let go for
/// kTapNs, long enough for its reads, and the new one after it, kTapNs at least if it is over by then
struct HeldClick {
    /// A hold of it asks for the menu, from this frame on (step's waiting)
    void asks() { gone = again = false; }
    /// The hold was told, and the menu took it or not (menu)
    void told(bool menu) { taken = menu && !gone; }
    /// A frame at now: the controller there or not, its click down, a hold of it not told yet. Whether the game reads it down
    bool step(bool there, bool down, int64_t now, bool waiting) {
        if (waiting) return gone |= there && !down, again |= gone && down, true;
        if (gone) gone = false, up_until = now + kTapNs;
        taken = taken && (down || !there);
        if (taken) return false;
        if (now < up_until) return again |= down, false;
        if (again) again = false, tap_until = now + kTapNs;
        return down || now < tap_until;
    }

private:
    bool taken = false;                  // (this press is the menu's)
    bool gone = false, again = false;    // (let go since the hold asked; pressed again before the game read that)
    int64_t up_until = 0, tap_until = 0;
};

}  // namespace lsvk::headset_panel
