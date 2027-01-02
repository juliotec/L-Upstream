// The game's own flat reticle and the headset's, by what comes of the pictures (world_shown.h and vk_world_layer.cpp's look_at and
// marks_drawn, compiled as they are, on stand-ins for the device). A correct run: one of the two is up, but for the few
// presents it takes to know; neither blinks; the headset's is back at the next aim once it can be drawn; and with nothing
// listed nothing is looked at.
#include "check.h"
#include <atomic>
#include <cstdint>
#include "gpu/vk/world_shown.h"

namespace cut {
using world_shown::kMissed;
using world_shown::kRefused;
#include "cut/world_shown.inc"
}  // namespace cut

using VkPipeline = uint64_t;
using VkImageView = uint64_t;
using VkFormat = int;
#define VK_NULL_HANDLE 0
enum { VK_IMAGE_ASPECT_COLOR_BIT = 1, VK_IMAGE_ASPECT_DEPTH_BIT = 2 };
constexpr VkImageView kRight = 0x100;
struct Texture {
    uint64_t image = 1;
    VkFormat format = 1;
    uint32_t eyes = 1;
};
struct Img {
    bool failed = false;
};
struct State {
    Img white;
    const char* labels_off = nullptr;
    // (the device)
    const char* refuses = nullptr;
    bool shared = true, pipeline = true, views = true;
};
cut::Shown* now = nullptr;
#define shown (*now)
std::atomic<bool> cannot{false};
namespace stereo {
bool no_head = false, right_made = true;
bool drawn_once() { return no_head; }
VkImageView right_view(VkImageView left) { return right_made ? left + kRight : left; }
}  // namespace stereo
static void logf(const char*, ...) {}
static const char* not_drawable(State& s, const Texture*) { return s.refuses; }
static bool make_shared(State& s) { return s.shared; }
static VkPipeline pipeline_for(State& s, VkFormat) { return s.pipeline ? 5 : VK_NULL_HANDLE; }
static VkImageView view_of(State& s, uint64_t image, VkFormat, int) { return s.views ? image : 0; }

#include "cut/world_look.inc"

namespace {
/// A game as it lists its reticle (api's services/reticle.rs): not while the word is no, nor then until he has put the weapon away
struct Play {
    cut::Shown word;
    State s;
    Texture picture, depth;
    bool scene = true;         // (a 3D scene this frame)
    bool image_up = true, image_failed = false;
    bool aims = true;
    bool mod_shape = false;    // (a mod's shape is listed too)
    bool listed = false;       // (the newest list has the reticle)
    bool flat = false;         // (the game's own mark)
    bool refused = false;      // (the game side heard a no in this aim)
    int neither = 0, most_neither = 0, changes = 0, looks = 0;
    Play() { now = &word, cannot = false, stereo::no_head = false, stereo::right_made = true; }
    void presents(int n) {
        for (int i = 0; i < n; i++) {
            bool seen = false;
            Ready on;
            if (listed || mod_shape) {   // (vk_world_layer.cpp: world_layer_any, then world_layer_run)
                looks++;
                if (scene && !look_at(s, &picture, &depth, on) && listed) {
                    const Img image;
                    marks_drawn(s, &picture, on, image_up ? &image : nullptr, image_failed, true, false);
                    seen = image_up && !image_failed && (picture.eyes != 2 || stereo::no_head || stereo::right_made);
                }
            }
            const bool drawn = word.present(listed);
            if (!drawn) refused = true;
            else if (!aims) refused = false;
            const bool was = flat;
            listed = aims && drawn && !refused, flat = aims && !listed;
            changes += aims && was != flat;
            neither = !aims || flat || seen ? 0 : neither + 1;
            most_neither = neither > most_neither ? neither : most_neither;
        }
    }
    void put_away() { aims = false, presents(5), changes = 0, most_neither = 0, aims = true; }
};
/// What fails, and its repair
struct Broken {
    const char* name;
    void (*breaks)(Play&);
    void (*mends)(Play&);
    int within;   // (presents with neither at most: what fails, and the one that lists)
};
constexpr int kFew = (int)world_shown::kRefused + 1, kMore = (int)world_shown::kMissed + 1;
const Broken kBroken[] = {
    {"the pipeline was not made", [](Play& a) { a.s.pipeline = false; }, [](Play& a) { a.s.pipeline = true; }, kFew},
    {"the picture's format cannot be blended into", [](Play& a) { a.s.refuses = "format"; }, [](Play& a) { a.s.refuses = nullptr; }, kFew},
    {"no view of the picture", [](Play& a) { a.s.views = false; }, [](Play& a) { a.s.views = true; }, kFew},
    {"the right eye has no view", [](Play& a) { a.picture.eyes = 2, stereo::right_made = false; }, [](Play&) { stereo::right_made = true; }, kMore},
    {"no 3D scene", [](Play& a) { a.scene = false; }, [](Play& a) { a.scene = true; }, kMore},
};
}  // namespace

TEST_CASE("the headset's reticle drawn: the game's own stays away from the first present") {
    for (const uint32_t eyes : {1u, 2u}) {
        Play a;
        a.picture.eyes = eyes;
        a.image_up = false;   // (the first frames: its picture is not up yet)
        a.presents(3);
        a.image_up = true;
        a.presents(200);
        CHECK_MESSAGE((a.listed && !a.flat && a.changes == 0), eyes, " pictures: expected the game's own away all the while, seen ", a.changes, " changes");
    }
}

TEST_CASE("the lists asked for and never drawn: the game's own reticle is back and stays, and goes at the next aim once drawing works") {
    for (const Broken& b : kBroken) {
        INFO(b.name);
        Play a;
        a.presents(20);
        CHECK(!a.flat);
        for (int aim = 0; aim < 3; aim++) {
            b.breaks(a);
            a.presents(300);
            CHECK_MESSAGE(a.flat, "expected the game's own up");
            CHECK_MESSAGE(a.most_neither <= b.within, "expected at most ", b.within, " presents with neither, seen ", a.most_neither);
            CHECK_MESSAGE(a.changes == 1, "expected it to come once and stay, seen ", a.changes, " changes");
            a.put_away();
        }
        b.mends(a);
        a.presents(200);
        CHECK_MESSAGE((a.listed && !a.flat && a.changes == 0), "expected the headset's, seen ", a.changes, " changes");
    }
}

TEST_CASE("after a failure, with nothing listed, no picture is looked at and the layer is believed again") {
    for (const Broken& b : kBroken) {
        INFO(b.name);
        Play a;
        b.breaks(a);
        a.presents(300);
        CHECK_MESSAGE(a.looks <= b.within, "expected looks at the first ", b.within, " pictures at most, seen ", a.looks);
        CHECK_MESSAGE(a.word.present(false), "expected the word yes with nothing listed");
    }
}

TEST_CASE("a mod's shape on pictures that cannot be drawn on says nothing of the reticle") {
    Play a;
    a.mod_shape = true, a.aims = false, a.s.pipeline = false;
    for (int i = 0; i < 300; i++) {
        a.presents(1);
        CHECK(!a.refused);
    }
    a.s.pipeline = true, a.aims = true;
    a.presents(200);
    CHECK_MESSAGE((a.listed && a.changes == 0), "expected the headset's from the first present, seen ", a.changes, " changes");
}

TEST_CASE("one bad frame changes nothing") {
    for (const Broken& b : kBroken) {
        INFO(b.name);
        Play a;
        a.presents(3);
        for (int i = 0; i < 20; i++) b.breaks(a), a.presents(1), b.mends(a), a.presents(3);
        CHECK_MESSAGE((!a.flat && a.changes == 0), "expected the game's own away, seen ", a.changes, " changes");
    }
}

TEST_CASE("a reticle's picture that cannot be made keeps the game's own up for good") {
    Play a;
    a.image_up = false, a.image_failed = true;
    a.presents(300);
    CHECK_MESSAGE((a.flat && a.changes == 1), "expected the game's own up once and for all, seen ", a.changes, " changes");
    a.put_away();
    a.flat = true;
    a.presents(300);
    CHECK_MESSAGE((a.flat && a.changes == 0), "expected it up from the next aim's first present, seen ", a.changes, " changes");
    CHECK_MESSAGE(a.looks == 1, "expected one picture looked at in all, seen ", a.looks);
}

TEST_CASE("a reticle's picture never up, for no reason known: the game's own is back after ten presents and stays") {
    Play a;
    a.image_up = false;
    a.presents(300);
    CHECK_MESSAGE((a.flat && a.changes == 1), "expected the game's own up, once, seen ", a.changes, " changes");
    CHECK_MESSAGE(a.most_neither <= kMore, "expected at most ", kMore, " presents with neither, seen ", a.most_neither);
}

TEST_CASE("two pictures a present, one drawn on and one refused: refused") {
    cut::Shown w;
    for (uint32_t i = 0; i < world_shown::kRefused; i++) {
        w.refused(), w.took();
        CHECK(w.present(true) == (i + 1 < world_shown::kRefused));
    }
}
