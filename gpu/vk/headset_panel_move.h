/* (longshot) Where a panel stands in the headset's room, and moving and sizing it with a controller, as plain functions
   (docs/dev/reference/headset.md#moving-the-panel): its place and size as numbers from the head, which are kept, the limits
   they stay in, a grip that moves, pushes and pulls it, and a grip or a trigger that sizes it by its edges. For any panel: a
   Kind has its shape, its home and its limits. No Vulkan and no OpenXR: gpu/vk/tests/headset/headset_panel_move.cpp compiles
   them as they are. */
#pragma once

#include <algorithm>
#include <atomic>
#include <cmath>
#include <mutex>

#include "headset_panel.h"

namespace lsvk::headset_panel {

/// Where a panel stands, from the head: it faces it, with no roll
struct Spot {
    float side = 0, up = 0;       // (its middle: degrees to the right of where the head looks, level, and above the head's height)
    float away = 1, wide = 1;     // (metres)
};
/// The most a panel may be moved and sized
struct Limits {
    float side, up;               // (degrees, to either side, up or down)
    float nearest, farthest;      // (metres)
    float narrowest, widest;      // (its width for each metre it is away: how large it looks)
};
struct Kind {
    float tall;                   // (its height for its width: its picture's shape, which sizing keeps)
    Spot home;
    Limits limits;
};
/// The Insert menu's. Never behind the head, or in it; its near edge in a Quest 3's view as it opens wherever it was put. Its text:
/// 1440 pixels over 33 to 74 degrees, 42 to 17 a degree in the middle, where such a headset shows 25: the smallest is shrunk
/// 1.7 times (over 2, a linear filter leaves pixels out and thin strokes shimmer), the largest stretched 1.5 times
inline constexpr Kind kMenu{(float)kHigh / (float)kWide, {0, 0, 1.2f, 1.2f}, {60, 45, 0.5f, 3, 0.6f, 1.5f}};

constexpr float kDegrees = 57.29578f;
/// An angle in degrees, within half a turn either way
inline float within_turn(float degrees) { return degrees - 360 * std::round(degrees / 360); }

/// A distance a panel this wide may have
inline float away_within(const Kind& k, float away, float wide) {
    const Limits& l = k.limits;
    return std::clamp(std::clamp(away, wide / l.widest, wide / l.narrowest), l.nearest, l.farthest);
}
/// A spot in the limits: its width by its distance
inline Spot within(const Kind& k, Spot s) {
    const Limits& l = k.limits;
    s.side = std::clamp(s.side, -l.side, l.side), s.up = std::clamp(s.up, -l.up, l.up);
    s.away = std::clamp(s.away, l.nearest, l.farthest);
    s.wide = std::clamp(s.wide, s.away * l.narrowest, s.away * l.widest);
    return s;
}

/// The panel at a spot from a head at head that looks along heading (headset_rules.h)
inline Panel panel_at(const Kind& k, const Spot& s, const Vec3& head, float heading) {
    const float yaw = (heading - s.side / kDegrees) / 2, pitch = s.up / kDegrees / 2;
    const Quat turn = headset_rules::turn_after({0, std::sin(yaw), 0, std::cos(yaw)}, {std::sin(pitch), 0, 0, std::cos(pitch)});
    return {{turn, plus(head, headset_rules::rotate(turn, {0, 0, -s.away}))}, {s.wide, s.wide * k.tall}};
}
/// The spot of a panel from a head there, in the limits
inline Spot spot_of(const Kind& k, const Panel& p, const Vec3& head, float heading) {
    const Vec3 to = plus(p.pose.place, head, -1);
    const float away = length(to);
    if (!(away > 1e-3f)) return within(k, {0, 0, away, p.size.w});
    const float side = within_turn((heading - std::atan2(-to.x, -to.z)) * kDegrees);
    return within(k, {side, std::asin(std::clamp(to.y / away, -1.0f, 1.0f)) * kDegrees, away, p.size.w});
}

/// A point of a panel, 0 to 1 across and down it, from its middle, in its metres (x right, y up), and in the room
inline Vec3 on_panel(const Panel& p, float u, float v) { return {(u - 0.5f) * p.size.w, (0.5f - v) * p.size.h, 0}; }
inline Vec3 in_room(const Panel& p, float u, float v) {
    return plus(p.pose.place, headset_rules::rotate(p.pose.turn, on_panel(p, u, v)));
}

/// How far away the middle of a panel is that faces the head, with its point at off from that middle held at to from the head
inline float away_of(const Vec3& to, const Vec3& off) { return std::sqrt(std::max(dot(to, to) - dot(off, off), 0.0f)); }
/// A panel this wide with its point at off held at to from the head, which looks along heading: its spot. Where a limit holds its
/// distance, that point is on the head's line to `to`
inline Spot spot_held(const Kind& k, const Vec3& to, const Vec3& off, float wide, float heading) {
    const float away = away_within(k, away_of(to, off), wide);
    const float metres = length(to);
    if (!(metres > 1e-3f)) return within(k, {0, 0, away, wide});
    const Vec3 at = plus({}, to, std::sqrt(away * away + dot(off, off)) / metres);
    // (the point in the panel's frame is off.x, off.y, -away: turned up by the pitch, then about the room's up by the yaw, it is at `at`)
    const float up = std::asin(std::clamp(at.y / std::hypot(off.y, away), -1.0f, 1.0f)) - std::atan2(off.y, away);
    const float yaw = std::atan2(at.x, at.z) - std::atan2(off.x, off.y * std::sin(up) - away * std::cos(up));
    Spot s{within_turn((heading - yaw) * kDegrees), up * kDegrees, away, wide};
    s.side = std::clamp(s.side, -k.limits.side, k.limits.side), s.up = std::clamp(s.up, -k.limits.up, k.limits.up);
    return s;
}

/// How far to turn a picture of arrowheads left and right, so they lie along the way those edges size, degrees
inline float edges_turn(const Edges& e) { return !e.y ? 0.0f : !e.x ? 90.0f : e.x == e.y ? 45.0f : -45.0f; }

constexpr float kPushMetres = 1;   // (what the stick pushes or pulls at its end, a second)
constexpr float kReach = 0.1f;     // (the shortest it pulls the laser, metres: the panel stays before the hand)

/// The one pull that holds a panel, a grip's or a trigger's, and which grips and sticks the game must not see (the triggers:
/// Laser). At the panel's edges either sizes it (Hit's edges), elsewhere on it a grip moves it and a trigger is a click
struct Grab {
    enum Does { None, Move, Size };
    Does does = None;
    int hand = 1;            // (whose it is)
    bool trigger = false;    // (it is a trigger's)
    float u = 0, v = 0;      // (the panel's point it took)
    Edges edges;             // (and which edges, sizing)
    Pull pulls[2];
    bool sticks[2] = {};     // (the holding hand's stick is the panel's until it is back in the middle)

    /// A frame, after the laser's own step: the panel up or not, moved or sized in place. head: where the head is, nullptr when it is
    /// not known (the panel stays)
    void step(bool up, Panel& panel, const Kind& k, const Pose* head, const Hand hands[2], Laser& laser, float seconds) {
        bool pressed[2];
        for (int h = 0; h < 2; h++) {
            pressed[h] = pulls[h].step(hands[h].there, hands[h].grip, laser.at[h].takes) && up;
            if (hands[h].there && std::hypot(hands[h].stick_x, hands[h].stick_y) < kStickDead) sticks[h] = false;
        }
        const Pull& by = (trigger ? laser.pulls : pulls)[hand];
        if (does != None && (!up || !hands[hand].there || !by.down)) does = None;
        else if (does == None && up && !laser.held) {
            for (const int h : {laser.hand, 1 - laser.hand})
                if (does == None && pressed[h] && pulls[h].owned && laser.at[h].takes) take(panel, h, laser, false);
            if (does == None && laser.sizes) take(panel, laser.hand, laser, true);
        }
        if (does == None) return;
        sticks[hand] = true;
        if (does == Move) move(panel, k, head, hands[hand], seconds);
        else size(panel, k, head, laser.at[hand]);
    }
    /// The panel is set somewhere else: let go, the pull still not the game's
    void drop() { does = None; }
    void lost() { does = None, pulls[0].lost(), pulls[1].lost(); }
    bool owns(int h) const { return pulls[h].owned; }

private:
    float reach = 0;         // (how far along the laser that point is held)
    Vec3 took;               // (sizing: that point from the middle as it was taken, along the way it sizes)
    float wide = 0;          // (and the panel's width then)

    void take(const Panel& panel, int h, Laser& laser, bool by_trigger) {
        const Hit& at = laser.at[h];
        laser.hand = hand = h, trigger = by_trigger, u = at.u, v = at.v, reach = at.metres;
        edges = at.edges, does = edges.any() ? Size : Move;
        took = on_panel(panel, u, v), wide = panel.size.w;
        if (!edges.x) took.x = 0;
        if (!edges.y) took.y = 0;
    }
    void move(Panel& panel, const Kind& k, const Pose* head, const Hand& by, float seconds) {
        if (!head || !by.aimed) return;
        const Vec3 off = on_panel(panel, u, v);
        const auto to = [&](float metres) { return plus(plus(by.aim.place, ahead_of(by.aim), metres), head->place, -1); };
        // (a push past a limit is not counted, so the stick back the other way moves it at once)
        const auto past = [&](float metres) {
            const float away = away_of(to(metres), off);
            return std::fabs(away - away_within(k, away, panel.size.w));
        };
        const float next = std::max(reach + pushed(by.stick_y, seconds, kPushMetres), std::min(reach, kReach));
        if (past(reach) < 1e-4f || past(next) < past(reach)) reach = next;
        const float look = headset_rules::heading(*head);
        panel = panel_at(k, spot_held(k, to(reach), off, panel.size.w, look), head->place, look);
    }
    void size(Panel& panel, const Kind& k, const Pose* head, const Hit& at) const {
        if (!head || !at.meets) return;
        const Limits& l = k.limits;
        const float away = std::clamp(length(plus(panel.pose.place, head->place, -1)), l.nearest, l.farthest);
        // (no jump as it is taken: a panel the player walked up to, or away from, may be past the limits already)
        const float least = std::min(away * l.narrowest, wide), most = std::max(away * l.widest, wide);
        const float w = std::clamp(wide * dot(on_panel(panel, at.u, at.v), took) / dot(took, took), least, most);
        panel.size = {w, w * k.tall};
    }
};

/// A spot as the settings keep it, whole numbers: tenths of a degree, millimetres
struct Saved {
    int side = 0, up = 0, away = 0, wide = 0;
    bool operator==(const Saved&) const = default;
};
inline Saved saved(const Spot& s) {
    return {(int)std::lround(s.side * 10), (int)std::lround(s.up * 10), (int)std::lround(s.away * 1000), (int)std::lround(s.wide * 1000)};
}
inline Spot spot_of_saved(const Kind& k, const Saved& s) {
    return within(k, {(float)s.side / 10, (float)s.up / 10, (float)s.away / 1000, (float)s.wide / 1000});
}

/// Where the panel is set from the head, on the headset's thread. The settings' spot the first time in a run alone: after that a grip
/// and a reset change it here, and the settings have either only some frames later
struct Stand {
    Spot spot;
    bool known = false;      // (the settings' was read, or a reset came first)
    float heading = 0;       // (the head's as the panel was set)
    bool held = false;       // (by a grip or a trigger)

    /// The panel set before a head that looks so
    Panel set(const Kind& k, const Saved& settings, const Pose& head) {
        if (!known) spot = spot_of_saved(k, settings), known = true;
        heading = headset_rules::heading(head);
        return panel_at(k, spot, head.place, heading);
    }
    void reset(const Kind& k) { spot = k.home, known = true; }

    /// A frame, after the grab's own step: what one does to the panel, and where it is now. Whether the spot is to be kept: it was let
    /// go. Moved, the spot is from the head's place now, by the heading the panel was set by (so one put to the left is set to the left
    /// again, though the player turned to it); sized, it has the new width alone
    bool step(const Kind& k, Grab::Does does, const Panel& p, const Pose* head) {
        if (does == Grab::Move && head) spot = spot_of(k, p, head->place, heading);
        if (does == Grab::Size) spot = within(k, {spot.side, spot.up, spot.away, p.size.w});
        const bool was = held;
        held = does != Grab::None;
        return was && !held;
    }
};

/// A spot from the thread that moves the panel to the one that keeps it in the settings, and a reset the other way; neither waits
/// for the other's work
struct Handover {
    /// The player let the panel go there. One let go as a reset is on its way is left out: the home stays
    void put(const Saved& s) {
        std::lock_guard lk(mu);
        if (!home.load(std::memory_order_relaxed)) spot = s, unsaved = true;
    }
    bool reset_asked() { return home.load(std::memory_order_relaxed) && home.exchange(false, std::memory_order_acquire); }

    /// The spot put since the last take, if one was (asked at each present: no lock while there is none)
    bool take(Saved& out) {
        if (!unsaved.load(std::memory_order_relaxed)) return false;
        std::lock_guard lk(mu);
        out = spot;
        return unsaved.exchange(false, std::memory_order_relaxed);
    }
    void reset() {
        std::lock_guard lk(mu);
        home.store(true, std::memory_order_release), unsaved = false;
    }

private:
    std::mutex mu;
    Saved spot;
    std::atomic<bool> unsaved{false}, home{false};
};

}  // namespace lsvk::headset_panel
