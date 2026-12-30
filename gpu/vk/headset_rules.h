/* (longshot) The headset's choices as plain functions (gpu/vk/vk_headset.cpp, vk_headset_picture.cpp): where the OpenXR loader
   is looked for, where the screen stands, which copy of the game's picture is written and shown, what a session state asks for,
   which queue the session is on, and Third person's eyes cut from one picture (docs/dev/reference/headset.md#third-person).
   No Vulkan and no OpenXR:
   gpu/vk/tests/headset/headset_rules.cpp compiles them as they are. Metres, right-handed, x right, y up, -z ahead, as OpenXR's spaces. */
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string>
#include <vector>

namespace lsvk::headset_rules {

struct Vec3 {
    float x = 0, y = 0, z = 0;
};
struct Quat {
    float x = 0, y = 0, z = 0, w = 1;
};
struct Pose {
    Quat turn;
    Vec3 place;
};

/// q's turn of v
inline Vec3 rotate(const Quat& q, const Vec3& v) {
    const Vec3 t{2 * (q.y * v.z - q.z * v.y), 2 * (q.z * v.x - q.x * v.z), 2 * (q.x * v.y - q.y * v.x)};
    return {v.x + q.w * t.x + q.y * t.z - q.z * t.y, v.y + q.w * t.y + q.z * t.x - q.x * t.z,
            v.z + q.w * t.z + q.x * t.y - q.y * t.x};
}

/// Whether an eye's view is turned from the head's (a canted display): more than about a degree
inline bool eye_turned(const Quat& eye) { return std::fabs(eye.w) < 0.99996f; }

/// a's turn after b's (a x b: b first)
inline Quat turn_after(const Quat& a, const Quat& b) {
    return {a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y, a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w, a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z};
}
/// The turn back (q unit)
inline Quat turn_back(const Quat& q) { return {-q.x, -q.y, -q.z, q.w}; }
/// How far a turn turns, in degrees
inline float turn_degrees(const Quat& q) { return 2 * std::acos(std::min(1.0f, std::fabs(q.w))) * 57.29578f; }

// ---- the loader ----

/// Where the OpenXR loader is looked for, in this order (vk_headset.cpp open_loader): a bare name is the system's search, a
/// path the one every build puts beside the game (tools.lock's openxr). Windows has no system loader, and its search starts in
/// the executable's folder, where that one is. Linux's own comes first, the one its runtimes (Monado, WiVRn, SteamVR) are
/// set up with, and the game's only when the system has none.
inline std::vector<std::string> loader_places(const std::string& game_folder, bool windows) {
    const std::string name = windows ? "openxr_loader.dll" : "libopenxr_loader.so.1";
    if (game_folder.empty()) return {name};   // (the game folder not told: the name once, never opened twice)
    return {name, game_folder + name};
}

/// Whether a place is a bare name, for the system's search (Windows: LoadLibraryEx's default folders), not a path (whose
/// own folder is searched too for what it needs)
inline bool by_name(const std::string& place) { return place.find_first_of("\\/") == std::string::npos; }

/// The loader's entry point (xrGetInstanceProcAddr) from the first of places that gives one: open(place) a library or
/// none, entry(library) its entry point or none; a library that opens without one (another program's file of that name)
/// is let go (close) and the search goes on
template <class Entry, class Open, class Get, class Close>
inline Entry first_loader(const std::vector<std::string>& places, Open open, Get entry, Close close) {
    for (const std::string& at : places) {
        const auto m = open(at);
        if (!m) continue;
        if (const Entry e = entry(m)) return e;
        close(m);
    }
    return Entry{};
}

// ---- the screen ----

constexpr float kScreenMetres = 3.5f;             // how far ahead of the head it stands
constexpr float kScreenHalfWidth = 0.70020754f;   // tan 35 degrees: it is 70 degrees wide from there

/// Which way a head looks, level: its turn about the room's up, radians to the left of -Z, whatever its pitch and roll (looking
/// straight up or down: the way the top or the bottom of the head then points)
inline float heading(const Pose& head) {
    Vec3 ahead = rotate(head.turn, {0, 0, -1});
    if (std::hypot(ahead.x, ahead.z) < 0.05f) ahead = rotate(head.turn, {0, ahead.y > 0 ? -1.0f : 1.0f, 0});
    return std::atan2(-ahead.x, -ahead.z);
}
/// Something flat set metres in front of a head: level and upright, at the head's height
inline Pose place_ahead(const Pose& head, float metres) {
    const float yaw = heading(head);
    return {{0, std::sin(yaw / 2), 0, std::cos(yaw / 2)},
            {head.place.x - std::sin(yaw) * metres, head.place.y, head.place.z - std::cos(yaw) * metres}};
}
/// The screen's place
inline Pose screen_place(const Pose& head) { return place_ahead(head, kScreenMetres); }

struct Size {
    float w = 0, h = 0;
};
/// The screen's size for a picture of w x h square pixels
inline Size screen_size(uint32_t w, uint32_t h) {
    const float width = 2 * kScreenMetres * kScreenHalfWidth;
    return {width, width * (float)h / (float)w};
}

// ---- Third person: each eye cut from one picture, in the head's tangent space (x right, y up, at 1 m ahead) ----

/// An eye's FOV as OpenXR gives it: angles in radians, left and down below 0
struct Fov {
    float left = 0, right = 0, up = 0, down = 0;
};
/// A box in tangent space, signed (l and d below 0 for a view that holds the middle); empty when r <= l
struct Tangents {
    float l = 0, r = 0, u = 0, d = 0;
};
/// A symmetric lens: its half-width and half-height in tangents
struct Lens {
    float x = 0, y = 0;
};

constexpr float kThirdMargin = 1.05f;   // (each side of the eyes' boxes, in tangents: what a turn may show before its picture)

inline bool usable(const Tangents& b) { return b.r - b.l > 0.2f && b.u - b.d > 0.2f; }

/// The box of a view of FOV fov turned by turn from the head: its four corner rays turned into the head's frame (a frustum's edges
/// stay straight in a plane's tangents, so its corners bound it). Empty when a corner does not point ahead of the head
inline Tangents box_turned(const Fov& fov, const Quat& turn) {
    const float tl = std::tan(fov.left), tr = std::tan(fov.right), tu = std::tan(fov.up), td = std::tan(fov.down);
    Tangents b{1e9f, -1e9f, -1e9f, 1e9f};
    for (const float x : {tl, tr})
        for (const float y : {tu, td}) {
            const Vec3 v = rotate(turn, {x, y, -1});
            if (!(v.z < -1e-3f)) return {};
            const float tx = v.x / -v.z, ty = v.y / -v.z;
            b.l = std::min(b.l, tx), b.r = std::max(b.r, tx), b.d = std::min(b.d, ty), b.u = std::max(b.u, ty);
        }
    return b;
}
/// An eye's box in the head's tangent space: its FOV's tangents, or for an eye turned from the head (a canted display) the box
/// round its turned corners
inline Tangents eye_box(const Fov& fov, const Quat& turn) {
    if (eye_turned(turn)) return box_turned(fov, turn);
    return {std::tan(fov.left), std::tan(fov.right), std::tan(fov.up), std::tan(fov.down)};
}

/// The symmetric lens both eyes' boxes fit in, widened by margin each way
inline Lens enclosing(const Tangents& a, const Tangents& b, float margin) {
    const auto most = [](float p, float q, float r, float s) {
        return std::max(std::max(std::fabs(p), std::fabs(q)), std::max(std::fabs(r), std::fabs(s)));
    };
    return {most(a.l, a.r, b.l, b.r) * margin, most(a.u, a.d, b.u, b.d) * margin};
}

/// The share of a picture's rows, from the top, that neither eye's cut (eye_cut, its margin in) reaches in a picture drawn pic_y
/// tangents up and down
inline float unseen_top(const Tangents& a, const Tangents& b, float margin, float pic_y) {
    if (!(pic_y > 0.05f) || !usable(a) || !usable(b)) return 0;
    return std::clamp((1 - std::max(a.u, b.u) * margin / pic_y) * 0.5f, 0.0f, 1.0f);
}

/// One eye's view of the picture: the rectangle of its pixels (x, y from the top left; w x h) and the FOV those pixels hold
struct Cut {
    int32_t x = 0, y = 0, w = 0, h = 0;
    Fov fov;
    bool ok = false;
};
/// An eye's view of a picture of w x h pixels drawn with the symmetric lens pic: the eye's box widened by margin, kept inside
/// the picture, as whole pixels outward, and the FOV of those pixels (a tangent t is at x = (t / pic.x + 1) w / 2 from the
/// left, y = (1 - t / pic.y) h / 2 from the top). exact (a runtime that fixes the FOV, fovMutable false): the box itself to the
/// nearest pixel and own as the FOV, not ok when the picture misses it by more than half a pixel
inline Cut eye_cut(const Tangents& box, const Fov& own, float margin, const Lens& pic, uint32_t w, uint32_t h, bool exact) {
    Cut c;
    if (!(pic.x > 0.05f) || !(pic.y > 0.05f) || w < 16 || h < 16 || !usable(box)) return c;
    const float W = (float)w, H = (float)h;
    const auto at_x = [&](float t) { return (t / pic.x + 1) * 0.5f * W; };
    const auto at_y = [&](float t) { return (1 - t / pic.y) * 0.5f * H; };
    if (exact) {
        const float x0 = at_x(box.l), x1 = at_x(box.r), y0 = at_y(box.u), y1 = at_y(box.d);
        if (!(x0 >= -0.5f) || !(x1 <= W + 0.5f) || !(y0 >= -0.5f) || !(y1 <= H + 0.5f)) return c;
        const auto whole = [](float v, uint32_t n) { return std::clamp((int32_t)std::lround(v), 0, (int32_t)n); };
        c.x = whole(x0, w), c.y = whole(y0, h), c.w = whole(x1, w) - c.x, c.h = whole(y1, h) - c.y;
        c.fov = own;
    } else {
        const float l = std::max(box.l * margin, -pic.x), r = std::min(box.r * margin, pic.x);
        const float u = std::min(box.u * margin, pic.y), d = std::max(box.d * margin, -pic.y);
        if (!(r - l > 0.1f) || !(u - d > 0.1f)) return c;
        const int32_t x0 = std::clamp((int32_t)std::floor(at_x(l)), 0, (int32_t)w), x1 = std::clamp((int32_t)std::ceil(at_x(r)), 0, (int32_t)w);
        const int32_t y0 = std::clamp((int32_t)std::floor(at_y(u)), 0, (int32_t)h), y1 = std::clamp((int32_t)std::ceil(at_y(d)), 0, (int32_t)h);
        c.x = x0, c.y = y0, c.w = x1 - x0, c.h = y1 - y0;
        c.fov = {std::atan((2 * (float)x0 / W - 1) * pic.x), std::atan((2 * (float)x1 / W - 1) * pic.x),
                 std::atan((1 - 2 * (float)y0 / H) * pic.y), std::atan((1 - 2 * (float)y1 / H) * pic.y)};
    }
    c.ok = c.w >= 16 && c.h >= 16;
    return c;
}

/// Whether an eye of FOV fov, turned by turn from the head its picture was drawn for (the head's turn since, then the eye's own),
/// sees past the view it was given (shown: that view's FOV, in the same head's frame): black at its edge
inline bool past_edge(const Fov& fov, const Quat& turn, const Fov& shown) {
    const Tangents b = box_turned(fov, turn);
    if (!usable(b)) return true;
    constexpr float slack = 1e-4f;   // (a still head: the same FOV, rounding apart)
    return b.l < std::tan(shown.left) - slack || b.r > std::tan(shown.right) + slack || b.u > std::tan(shown.up) + slack ||
           b.d < std::tan(shown.down) - slack;
}

/// Where an eye's view is posed: the head's place, plus the eye's own place in the head (xrLocateViews in the head's space)
/// turned by the head
inline Vec3 eye_place(const Pose& head, const Vec3& eye) {
    const Vec3 o = rotate(head.turn, eye);
    return {head.place.x + o.x, head.place.y + o.y, head.place.z + o.z};
}

constexpr int64_t kStampStaleNs = 250000000;   // (a fill this old at a present is no longer that picture's)
/// Whether a fill's stamp made at at (ns, 0: none) is still the picture's the game presents at now
inline bool stamp_fresh(int64_t now, int64_t at) { return at != 0 && now - at <= kStampStaleNs; }

constexpr int64_t kLeadMostNs = 100000000;   // (the pose predicted at most 100 ms ahead)
/// The pose's lead after a picture was first shown gap ns after the time its pose was predicted for (below 0: before it): a quarter
/// of the way to it, within 0 and kLeadMostNs
inline int64_t lead_step(int64_t lead, int64_t gap) { return std::clamp<int64_t>(lead + gap / 4, 0, kLeadMostNs); }

// ---- the copies of the game's picture: each is done at a value of the replay's timeline (0: none in it) ----

/// The newest one the GPU has done (done: the timeline now); -1 none
inline int newest_slot(const uint64_t* values, int n, uint64_t done) {
    int k = -1;
    for (int i = 0; i < n; i++)
        if (values[i] && values[i] <= done && (k < 0 || values[i] > values[k])) k = i;
    return k;
}
/// The one the next picture goes into: empty or done, and neither being read (reading, -1 none) nor the newest done, so the
/// headset always has one to show. The lowest, so no more are made than are used; -1 none (that picture is left out)
inline int free_slot(const uint64_t* values, int n, uint64_t done, int reading) {
    const int newest = newest_slot(values, n, done);
    for (int i = 0; i < n; i++)
        if (i != reading && i != newest && values[i] <= done) return i;
    return -1;
}

// ---- the session ----

enum class Act { None, Begin, End, Quit };
/// What a session state (XrSessionState's number) asks for. Quit: the headset is over for this run
inline Act session_act(int state) {
    switch (state) {
    case 2: return Act::Begin;   // READY
    case 6: return Act::End;     // STOPPING
    case 7:                      // LOSS_PENDING
    case 8: return Act::Quit;    // EXITING
    default: return Act::None;
    }
}
/// Whether the screen is set in front of the head again: the headset was taken off and put on (SYNCHRONIZED comes on the way)
inline bool session_places(int state) { return state == 3; }

/// The first of want that have has, in want's order; none when it has none of them
template <class T>
inline T pick(const std::vector<T>& want, const std::vector<T>& have, T none) {
    for (const T& w : want)
        for (const T& h : have)
            if (w == h) return w;
    return none;
}

/// The runtime's list of Vulkan extensions: names with a space between them, a 0 at the end
inline std::vector<std::string> words(const std::string& list) {
    std::vector<std::string> out;
    for (size_t at = 0; at < list.size();) {
        size_t end = at;
        while (end < list.size() && list[end] != ' ' && list[end]) end++;
        if (end > at) out.push_back(list.substr(at, end - at));
        at = end + 1;
    }
    return out;
}

/// The session's own queue in the replay's family: the next after the taken ones (the replay's, and the present gate's), when the
/// family has it; -1 none (the session then shares the replay's queue and its lock)
inline int session_queue(uint32_t family_queues, uint32_t taken) { return taken < family_queues ? (int)taken : -1; }

}  // namespace lsvk::headset_rules
