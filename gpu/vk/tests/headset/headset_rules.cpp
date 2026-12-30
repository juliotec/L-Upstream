// The headset's rules (headset_rules.h): where the OpenXR loader is looked for, where the screen stands for any head, which copy of the picture is written and which
// shown, what each session state asks for, the runtime's lists; each rule broken on purpose (mutants). And from the
// sources: OpenXR never linked, the session states openxr.h's, queue-using calls under its lock, the row off one test.
#include "check.h"
#include <cctype>
#include <cmath>
#include "cut/headset_rules.inc"
using namespace lsvk::headset_rules;
#define RULE(what, ...) CHECK_MESSAGE((__VA_ARGS__), what)
static bool near(float a, float b) { return std::fabs(a - b) < 1e-3f; }
static Quat about(float x, float y, float z, float degrees) {
    const float h = degrees / 57.29578f / 2;
    return {x * std::sin(h), y * std::sin(h), z * std::sin(h), std::cos(h)};
}
static Quat mul(const Quat& a, const Quat& b) {
    return {a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y, a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w, a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z};
}

TEST_CASE("the headset's rules") {
    // the loader: Linux's own first, the game's only after it; Windows' search (the executable's folder first), then the game's
    const auto linux_places = loader_places("/home/p/Games/Longshot/", false);
    RULE("the system's loader first", linux_places.size() == 2 && linux_places[0] == "libopenxr_loader.so.1");
    RULE("then the one beside the game", linux_places.size() == 2 && linux_places[1] == "/home/p/Games/Longshot/libopenxr_loader.so.1");
    const auto windows_places = loader_places("C:\\Games\\Longshot\\", true);
    RULE("Windows' search first", windows_places.size() == 2 && windows_places[0] == "openxr_loader.dll");
    RULE("then the game folder's", windows_places.size() == 2 && windows_places[1] == "C:\\Games\\Longshot\\openxr_loader.dll");
    RULE("the game folder not told: the system's alone", loader_places("", false) == std::vector<std::string>{"libopenxr_loader.so.1"});
    RULE("a bare name, the system's search", by_name("openxr_loader.dll") && by_name("libopenxr_loader.so.1"));
    RULE("a path, its own folder's", !by_name(windows_places[1]) && !by_name(linux_places[1]) && !by_name("a/b.dll"));
    // the search: a library that opens without the entry point is let go and the next one tried; the first that has it wins
    struct Library {
        std::string at;
        bool entry;
    };
    const auto search = [&](const std::vector<Library>& there, std::vector<std::string>& opened, std::vector<int>& closed) {
        return first_loader<const char*>(
            linux_places,
            [&](const std::string& at) {
                opened.push_back(at);
                for (size_t i = 0; i < there.size(); i++)
                    if (there[i].at == at) return (int)i + 1;
                return 0;
            },
            [&](int m) { return there[m - 1].entry ? there[m - 1].at.c_str() : nullptr; }, [&](int m) { closed.push_back(m); });
    };
    {
        std::vector<std::string> opened;
        std::vector<int> closed;
        const std::vector<Library> both{{linux_places[0], true}, {linux_places[1], true}};
        const char* e = search(both, opened, closed);
        RULE("the system's, when it has the entry point", e && linux_places[0] == e && opened.size() == 1 && closed.empty());
    }
    {
        std::vector<std::string> opened;
        std::vector<int> closed;
        const std::vector<Library> broken{{linux_places[0], false}, {linux_places[1], true}};
        const char* e = search(broken, opened, closed);
        RULE("one without the entry point: the game's", e && linux_places[1] == e);
        RULE("the one without it let go", closed.size() == 1 && closed[0] == 1);
    }
    {
        std::vector<std::string> opened;
        std::vector<int> closed;
        const std::vector<Library> game_only{{linux_places[1], true}};
        const char* e = search(game_only, opened, closed);
        RULE("none on the system: the game's", e && linux_places[1] == e && opened.size() == 2 && closed.empty());
    }
    {
        std::vector<std::string> opened;
        std::vector<int> closed;
        const std::vector<Library> useless{{linux_places[0], false}, {linux_places[1], false}};
        RULE("none has it: none", !search(useless, opened, closed) && closed.size() == 2);
        RULE("none opens: none", !search({}, opened, closed));
    }
    // the screen: for every turn of the head it is upright, at its height, kScreenMetres away, facing it, where the head looks
    const Vec3 at{1, 1.6f, -2};
    for (int yaw = -180; yaw <= 180; yaw += 15)
        for (int pitch = -85; pitch <= 85; pitch += 17)
            for (int roll = -60; roll <= 60; roll += 30) {
                const Quat turn = mul(mul(about(0, 1, 0, (float)yaw), about(1, 0, 0, (float)pitch)), about(0, 0, 1, (float)roll));
                const Pose p = screen_place({turn, at});
                const Vec3 up = rotate(p.turn, {0, 1, 0}), face = rotate(p.turn, {0, 0, 1});
                const float a = (float)yaw / 57.29578f;
                RULE("upright", near(up.x, 0) && near(up.y, 1) && near(up.z, 0));
                RULE("at the head's height", near(p.place.y, at.y));
                RULE("where the head looks", near(p.place.x, at.x - std::sin(a) * kScreenMetres) &&
                                                  near(p.place.z, at.z - std::cos(a) * kScreenMetres));
                RULE("facing the head", near(face.x, std::sin(a)) && near(face.z, std::cos(a)));
            }
    for (const float pitch : {90.0f, -90.0f}) {   // (straight up, straight down: the way the rest of the head points)
        const Pose p = screen_place({mul(about(0, 1, 0, 40), about(1, 0, 0, pitch)), {}});
        const float a = 40 / 57.29578f;
        RULE("straight up or down", near(p.place.x, -std::sin(a) * kScreenMetres) && near(p.place.z, -std::cos(a) * kScreenMetres) &&
                                         near(p.place.y, 0));
    }
    const Size wide = screen_size(1920, 1080), odd = screen_size(2389, 1000);
    RULE("the picture's shape", near(wide.w / wide.h, 16.0f / 9) && near(odd.w / odd.h, 2.389f) && near(wide.w, odd.w));
    RULE("70 degrees", near(2 * std::atan(wide.w / 2 / kScreenMetres) * 57.29578f, 70));
    // an eye of its own turn, either way round, and a straight one
    RULE("canted", eye_turned(about(0, 1, 0, 5)) && eye_turned(about(0, -1, 0, 5)) && eye_turned(about(0, 0, 1, 3)));
    RULE("straight", !eye_turned({}) && !eye_turned({0, 0, 0, -1}) && !eye_turned(about(0, 1, 0, 0.2f)));
    // the slots
    {
        const uint64_t none[4] = {0, 0, 0, 0}, some[4] = {7, 9, 8, 12}, all[4] = {10, 11, 12, 13};
        RULE("nothing yet", newest_slot(none, 4, 50) == -1 && free_slot(none, 4, 0, -1) == 0);
        RULE("the newest done", newest_slot(some, 4, 11) == 1 && newest_slot(some, 4, 12) == 3 && newest_slot(some, 4, 6) == -1);
        RULE("the lowest free", free_slot(some, 4, 11, -1) == 0);
        RULE("not the one read", free_slot(some, 4, 11, 0) == 2);
        RULE("not one still pending", free_slot(all, 4, 10, -1) == -1 && free_slot(all, 4, 11, -1) == 0);
        RULE("not the newest", free_slot(all, 4, 10, 2) == -1 && free_slot(all, 4, 11, 0) == -1);
    }
    {   // (a run: the game ahead of the GPU by up to 3 pictures, the reader slow: one being read is never written, and
        // the newest done is never lost)
        uint64_t values[6] = {}, done = 0, value = 0;
        int reading = -1, left_out = 0;
        uint64_t read_value = 0;
        for (int step = 0; step < 5000; step++) {
            if (step % 7 < 4 && value < done + 3) {
                const int before = newest_slot(values, 6, done);
                const int k = free_slot(values, 6, done, reading);
                value++;
                if (k < 0) left_out++;
                else {
                    RULE("a picture being read is never written", k != reading);
                    RULE("the newest is kept", k != before);
                    values[k] = value;
                }
            }
            if (step % 3 == 0 && done < value) done++;
            if (step % 11 == 0) reading = newest_slot(values, 6, done), read_value = reading >= 0 ? values[reading] : 0;
            RULE("the picture read is the same until given back", reading < 0 || values[reading] == read_value);
            if (step % 11 == 8) reading = -1;
        }
        RULE("six are enough for three ahead", left_out == 0);
    }
    // the session: every state there is
    for (int state = 0; state <= 8; state++) {
        const Act want = state == 2 ? Act::Begin : state == 6 ? Act::End : state >= 7 ? Act::Quit : Act::None;
        RULE("session state", session_act(state) == want);
        RULE("placed again", session_places(state) == (state == 3));
    }
    // the lists
    RULE("a format", pick<int64_t>({43, 50, 37}, {37, 44, 50}, 0) == 50 && pick<int64_t>({43}, {44}, 0) == 0 &&
                          pick<int64_t>({43}, {}, 0) == 0);
    const auto w = words(std::string("VK_KHR_a VK_KHR_b  VK_KHR_c\0", 28));
    RULE("extension names", w.size() == 3 && w[0] == "VK_KHR_a" && w[1] == "VK_KHR_b" && w[2] == "VK_KHR_c");
    RULE("no names", words("").empty() && words(std::string("\0", 1)).empty() && words(" ").empty());
    // the session's queue: the replay family's next after the replay's and the present gate's, none where the family is full
    RULE("NVIDIA's 16 queues, the gate's taken: the third", session_queue(16, 2) == 2);
    RULE("no gate: the second", session_queue(16, 1) == 1);
    RULE("two queues, the gate's taken: the replay's", session_queue(2, 2) == -1);
    RULE("one queue: the replay's", session_queue(1, 1) == -1);
    RULE("three queues, the gate's taken: the third", session_queue(3, 2) == 2);
}

// Third person: each eye cut from one picture (docs/dev/reference/headset.md#third-person). A Quest 3-like eye (left: 52 out,
// 48 in, 44 up, 55 down degrees; the right eye its mirror image), and a canted pair (each eye turned 10 degrees out)
static Fov deg(float l, float r, float u, float d) { return {l / 57.29578f, r / 57.29578f, u / 57.29578f, d / 57.29578f}; }
static bool near_t(float a, float b) { return std::fabs(a - b) < 2e-3f; }

TEST_CASE("Third person's eye cut") {
    const Fov left = deg(-52, 48, 44, -55), right = deg(-48, 52, 44, -55);
    const Tangents lb = eye_box(left, {}), rb = eye_box(right, {});
    RULE("a straight eye's box is its FOV's tangents", near_t(lb.l, std::tan(-52 / 57.29578f)) && near_t(lb.u, std::tan(44 / 57.29578f)));
    // the lens: the widest side of either eye, both ways, times the margin
    const Lens lens = enclosing(lb, rb, kThirdMargin);
    RULE("the lens holds the outer sides (52 degrees) and the lower one (55), with the margin",
         near_t(lens.x, std::tan(52 / 57.29578f) * kThirdMargin) && near_t(lens.y, std::tan(55 / 57.29578f) * kThirdMargin));
    // a canted eye's box: turned out (the left eye to the left), its outer side wider than its FOV's and its inner side narrower
    const Quat out_left = about(0, 1, 0, 10);   // (a turn left: +y)
    const Tangents canted = eye_box(left, out_left);
    RULE("a canted left eye reaches further left than its own FOV", canted.l < std::tan(-52 / 57.29578f) - 0.1f);
    RULE("and less far right", canted.r < std::tan(48 / 57.29578f) - 0.1f);
    RULE("and a little more up and down (its corners turned)", canted.u >= std::tan(44 / 57.29578f) - 1e-3f);
    RULE("an eye turned past 90 degrees has no box ahead", !usable(eye_box(left, about(0, 1, 0, 120))));
    // the cut: inside the picture, whole pixels outward, its FOV the pixels'
    const uint32_t w = 2064, h = 2208;
    // (the picture as the game draws it to hold the lens at its shape: game_core::camera::head::exact_angle)
    const float pic_y = std::max(lens.y, lens.x * h / w);
    const Lens pic{pic_y * w / h, pic_y};
    const Cut c = eye_cut(lb, left, kThirdMargin, pic, w, h, false);
    const float unseen = unseen_top(lb, rb, kThirdMargin, pic.y);
    RULE("the rows no eye is shown end where the first eye's cut begins",
         unseen > 0.1f && std::fabs(unseen * h - (float)std::min(c.y, eye_cut(rb, right, kThirdMargin, pic, w, h, false).y)) <= 1);
    RULE("eyes that look as far up as the picture leave none", unseen_top(lb, rb, kThirdMargin, lb.u * kThirdMargin) == 0 &&
                                                                  unseen_top(lb, rb, kThirdMargin, 0) == 0);
    RULE("the left eye's cut is inside the picture", c.ok && c.x >= 0 && c.y >= 0 && c.x + c.w <= (int32_t)w && c.y + c.h <= (int32_t)h);
    RULE("it holds the eye's own FOV and the margin", std::tan(c.fov.left) <= std::tan(left.left) * kThirdMargin + 1e-3f &&
                                                          std::tan(c.fov.right) >= std::tan(left.right) * kThirdMargin - 1e-3f &&
                                                          std::tan(c.fov.up) >= std::tan(left.up) * kThirdMargin - 1e-3f &&
                                                          std::tan(c.fov.down) <= std::tan(left.down) * kThirdMargin + 1e-3f);
    // (a pixel is 2 pic.x / w = 0.0014 across here: the FOV must be the whole pixels', far closer than that)
    const auto exactly = [](float a, float b) { return std::fabs(a - b) < 1e-4f; };
    RULE("its FOV is its pixels': the left edge at x", exactly(std::tan(c.fov.left), (2.0f * c.x / w - 1) * pic.x));
    RULE("its FOV is its pixels': the right edge at x + w", exactly(std::tan(c.fov.right), (2.0f * (c.x + c.w) / w - 1) * pic.x));
    RULE("its FOV is its pixels': the top edge at y", exactly(std::tan(c.fov.up), (1 - 2.0f * c.y / h) * pic.y));
    RULE("its FOV is its pixels': the bottom edge at y + h", exactly(std::tan(c.fov.down), (1 - 2.0f * (c.y + c.h) / h) * pic.y));
    RULE("the outer side is the lens's (the eye's outer side and the margin), to a pixel",
         std::fabs(std::tan(c.fov.left) + lens.x) <= 2 * pic.x / (float)w);
    RULE("the inner side stops short of it", c.x + c.w < (int32_t)w - 50);
    // a runtime that fixes the FOV: the eye's own FOV, to the nearest pixel, no margin
    const Cut e = eye_cut(lb, left, kThirdMargin, pic, w, h, true);
    RULE("fixed FOV: the eye's own FOV exactly", e.ok && e.fov.left == left.left && e.fov.right == left.right && e.fov.up == left.up &&
                                                      e.fov.down == left.down);
    const auto px_x = [&](float t) { return (int32_t)std::lround((t / pic.x + 1) * 0.5f * w); };
    const auto px_y = [&](float t) { return (int32_t)std::lround((1 - t / pic.y) * 0.5f * h); };
    RULE("fixed FOV: its rectangle to the nearest pixel", e.x == px_x(lb.l) && e.y == px_y(lb.u) && e.x + e.w == px_x(lb.r) &&
                                                               e.y + e.h == px_y(lb.d));
    RULE("fixed FOV: a picture too narrow for the eye refuses it", !eye_cut(lb, left, 1, {0.5f, 0.5f}, w, h, true).ok);
    // an eye wider than the picture (a 16:9 picture drawn with the game's own lens, the first frames after the View changes):
    // the whole width, the picture's own FOV that way
    const Lens game{0.82f, 0.47f};
    const Cut whole = eye_cut(lb, left, kThirdMargin, game, 1920, 1080, false);
    RULE("an eye wider than the picture gets all of it, at the picture's FOV", whole.ok && whole.x == 0 && whole.w == 1920 &&
                                                                                  whole.y == 0 && whole.h == 1080 &&
                                                                                  near_t(std::tan(whole.fov.left), -game.x) &&
                                                                                  near_t(std::tan(whole.fov.up), game.y));
    RULE("no picture, no cut", !eye_cut(lb, left, kThirdMargin, {}, w, h, false).ok && !eye_cut(lb, left, kThirdMargin, pic, 8, 8, false).ok);
    // past the edge: a still head sees none; a turn inside the margin none; a turn past it some
    RULE("a still head is inside its view", !past_edge(left, {}, c.fov));
    RULE("a 1 degree turn is inside the margin", !past_edge(left, about(0, 1, 0, 1), c.fov));
    RULE("a 10 degree turn left is past the left eye's edge", past_edge(left, about(0, 1, 0, 10), c.fov));
    RULE("a 10 degree turn down is past the edge too", past_edge(left, about(1, 0, 0, -10), c.fov));
    // the lead: a quarter of the way to where the picture was shown, within 0 and 100 ms
    RULE("a picture shown 20 ms after its pose's time: the lead grows by 5 ms", lead_step(22000000, 20000000) == 27000000);
    RULE("shown before it: the lead shrinks", lead_step(22000000, -8000000) == 20000000);
    RULE("never below 0", lead_step(1000000, -40000000) == 0);
    RULE("never past 100 ms", lead_step(99000000, 40000000) == kLeadMostNs);
    // an eye's place: the head's, plus the eye's place in the head turned with it
    const Pose turned_left{about(0, 1, 0, 90), {1, 1.6f, 0}};
    const Vec3 right_eye = eye_place(turned_left, {0.032f, 0, 0});
    RULE("a head turned 90 degrees left has its right eye ahead of it", near(right_eye.x, 1) && near(right_eye.z, -0.032f) &&
                                                                          near(right_eye.y, 1.6f));
    // a fill's stamp: a present takes it for 250 ms
    RULE("a stamp of now is fresh", stamp_fresh(1000000000, 1000000000) && stamp_fresh(1000000000, 1000000000 - kStampStaleNs));
    RULE("a stamp older than 250 ms is not", !stamp_fresh(1000000000, 1000000000 - kStampStaleNs - 1));
    RULE("no stamp is not", !stamp_fresh(1000000000, 0));
    // the turns
    RULE("a turn and its turn back make none", turn_degrees(turn_after(turn_back(about(0, 1, 0, 30)), about(0, 1, 0, 30))) < 0.05f);
    RULE("two turns add", near(turn_degrees(turn_after(about(0, 1, 0, 30), about(0, 1, 0, 15))), 45));
}
