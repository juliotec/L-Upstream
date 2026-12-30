// The cameras' copies (stereo_uniforms.h, compiled whole), on stand-ins for the game's memory and the GPU's buffers. A correct run: a
// draw into the eyes' images reads a copy of the scene's camera moved to the left eye, the recording's table gives the right's for
// it, and both hold every other byte as the game wrote it; a buffer with no camera, or one the GPU writes, is read as it is.
#include "check.h"
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstring>
#include <map>
#include <memory>
#include <utility>
#include <vector>
#include "gpu/vk/echo_tables.h"
#include "cut/stereo_rules.inc"

using VkBuffer = uint64_t;
using VmaAllocation = void*;
#define VK_NULL_HANDLE 0
struct VkDescriptorBufferInfo { VkBuffer buffer; uint64_t offset, range; };

namespace lsvk {
constexpr int kStreamUse = 0, log_warn = 1;
void logf(const char*, ...) {}
void logf_at(int, const char*, ...) {}
struct nvn_p_bind_buf { int32_t stage = 0, index = 0; uint64_t addr = 0, size = 0; };   // (as rx_nvn.h's)
struct Texture { uint32_t eyes = 1; };
struct Targets { int n = 0; uint32_t width = 0, height = 0; int color_format[8]{}; Texture* color[8]{}; Texture* depth = nullptr; };
struct { struct { struct { uint64_t minUniformBufferOffsetAlignment = 64, maxUniformBufferRange = 65536; } limits; } props; } dev;

// (the GPU's buffers)
std::map<VkBuffer, std::vector<uint8_t>> buffers;
int buffers_left = 100;   // (how many more can be made)
bool create_buffer(uint64_t n, int, bool, VkBuffer& b, VmaAllocation&, void** mapped) {
    if (!buffers_left) return false;
    buffers_left--;
    b = 0x1000 + buffers.size();
    buffers[b].resize(n);
    return *mapped = buffers[b].data(), true;
}
void destroy_buffer(VkBuffer b, VmaAllocation) { buffers.erase(b); }

// (the game's memory, and what the stream wrote over it)
std::map<uint64_t, std::vector<float>> memory;
uint64_t generation = 1, view = 1;
bool updated = false, gpu_writes = false;
int reads = 0;
bool ub_active_may_overlap(uint64_t, uint64_t) { return updated; }
uint64_t ub_generation() { return generation; }
uint64_t memory_capture_view() { return view; }
uint64_t written_stamp = 1;   // (a GPU write noted)
uint64_t memory_gpu_writes_stamp() { return written_stamp; }
bool ub_read(uint64_t at, void* to, uint64_t n) {
    const auto m = memory.find(at);
    if (m == memory.end() || m->second.size() * 4 < n) return false;
    return reads++, std::memcpy(to, m->second.data(), n), true;
}
bool memory_gpu_writes_any() { return gpu_writes; }
int memory_gpu_written(uint64_t, uint64_t) { return gpu_writes; }
struct Host { uint64_t gpu_guest(uint64_t a) const { return a; } } the_host, *host = &the_host;

namespace program_hooks {
struct Table {   // (a mod's: word 90 of c3 doubled)
    bool on = false;
    bool has_constants(uint64_t, uint32_t slot, uint64_t) const { return on && slot == 3; }
    template <class Say> void patch(uint64_t, uint32_t, uint8_t* to, uint64_t, const Say&) const {
        float v;
        std::memcpy(&v, to + 90 * 4, 4), v *= 2, std::memcpy(to + 90 * 4, &v, 4);
    }
};
}
program_hooks::Table hooks;
const program_hooks::Table* program_hooks_now() { return &hooks; }

constexpr int kNvnStages = 8;
struct NvnState { nvn_p_bind_buf ubo[kNvnStages][16]; };
struct Stage { int nvn_stage = 0; };
uint64_t ub_prog_key = 0xAB;
namespace stereo {
bool started = true;
bool on() { return started; }
struct Apart { float x[2] = {0, 0}; bool operator==(const Apart&) const = default; };
Apart places;
Apart apart() { return places; }
bool eye_size(uint32_t w, uint32_t h) { return w == 1552 && h == 1656; }
struct Counts { std::atomic<int64_t> draws, draws_mixed, made, again, gpu_wrote, no_room; } counts;
}
#include "cut/eye_copies.inc"
struct RecordingRes { uint64_t ub_snap_epoch = 1; EyeCopies eye; };
RecordingRes recording, *cur = &recording;
#include "cut/stereo_uniforms.inc"
}  // namespace lsvk
using namespace lsvk;

namespace {
constexpr uint64_t kScene = 0x10000, kFoliage = 0x20000, kLight = 0x30000, kNextScene = 0x40000;
constexpr float kP00 = 0.8f, kEx = 0.0315f;
/// The scene's camera: it stands at (0, 0, back) and looks along -z
std::vector<float> scene(float back = 0, float w = 1552) {
    std::vector<float> b(stereo_rules::kSceneBytes / 4, 0.0f);
    const float view[12] = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, -back}, inverse[12] = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, back};
    const float lens[16] = {kP00, 0, 0, 0, 0, 0.75f, 0, 0, 0, 0, 0.0001f, 0.1f, 0, 0, -1, 0};
    std::copy(view, view + 12, b.begin()), std::copy(lens, lens + 16, b.begin() + 28), std::copy(inverse, inverse + 12, b.begin() + 44);
    for (int r = 0; r < 4; r++)
        for (int c = 0; c < 4; c++) b[12 + r * 4 + c] = lens[r * 4 + c] + (c == 3 ? lens[r * 4 + 2] * -back : 0);
    b[72] = w, b[73] = 1656, b[90] = 7;   // (and something that is no camera's)
    return b;
}
/// The foliage's own copy of the world to the lens
std::vector<float> foliage(const std::vector<float>& of) {
    std::vector<float> b(1792 / 4, 3.0f);
    std::copy(of.begin() + 12, of.begin() + 28, b.begin());
    return b;
}
float left_of(const VkDescriptorBufferInfo& d, size_t at) {
    float v;
    return std::memcpy(&v, buffers.at(d.buffer).data() + d.offset + at * 4, 4), v;
}
/// What the right eye reads there: by the recording's table, as the recorder does. Not a number: the table has no place for it
float right_of(const VkDescriptorBufferInfo& d, size_t at) {
    rec::Place to;
    if (!cur->eye.places.find({d.buffer, d.offset}, cur->eye.places.now(), to)) return NAN;
    return left_of({to.buffer, to.offset, d.range}, at);
}
/// What a draw reads for the buffer bound there. No buffer: the game's own, as uniform_range gave it
VkDescriptorBufferInfo ask(uint64_t at, int stage = 0, uint32_t slot = 3) {
    NvnState s;
    const uint64_t n = memory.contains(at) ? memory[at].size() * 4 : stereo_rules::kSceneBytes;
    s.ubo[stage][slot - 3] = {stage, (int32_t)slot, at, n};
    const VkDescriptorBufferInfo game{0x5, 768, n};
    VkDescriptorBufferInfo b = game;
    eyes::of_draw(s, {stage}, slot, b);
    if (b.buffer != game.buffer) return b;
    CHECK_MESSAGE((b.offset == game.offset && b.range == game.range), "the game's own is left as it is");
    return {0, 0, 0};
}
void next_recording() { cur->ub_snap_epoch++, eyes::recording_begins(*cur); }
struct Fresh {
    Texture eye{2}, one{1};
    Targets at;
    Fresh() {
        cur->eye.buffers.clear(), buffers.clear(), next_recording();
        memory.clear(), memory[kScene] = scene(), memory[kFoliage] = foliage(memory[kScene]), memory[kLight] = std::vector<float>(512 / 4, 1.0f);
        buffers_left = 100, updated = gpu_writes = hooks.on = false, reads = 0, stereo::counts.no_room = 0;
        stereo::places = {{-kEx, kEx}};
        at.n = 1, at.color[0] = &eye, at.depth = &eye;
        eyes::draw_begins(at);
    }
};
}  // namespace

TEST_CASE("a draw into the eyes' images reads the camera of each eye, and all else as the game wrote it") {
    Fresh f;
    CHECK(eyes::drawing);
    const VkDescriptorBufferInfo d = ask(kScene);
    REQUIRE(d.buffer);
    CHECK(d.range == stereo_rules::kSceneBytes);
    CHECK_MESSAGE(left_of(d, 3) == kEx, "the world to the left eye's view: ", left_of(d, 3));
    CHECK_MESSAGE(right_of(d, 3) == -kEx, "the world to the right eye's view: ", right_of(d, 3));
    CHECK_MESSAGE(left_of(d, 15) == kP00 * kEx, "to the left eye's lens: ", left_of(d, 15));
    CHECK_MESSAGE(left_of(d, 47) == -kEx, "the left eye's place: ", left_of(d, 47));
    CHECK_MESSAGE(right_of(d, 47) == kEx, "the right eye's place: ", right_of(d, 47));
    int others = 0;
    for (size_t i = 0; i < memory[kScene].size(); i++)
        if (i != 3 && i != 15 && i != 47) others += left_of(d, i) != memory[kScene][i] || right_of(d, i) != memory[kScene][i];
    CHECK_MESSAGE(others == 0, "numbers changed that are not the camera's place");
}
TEST_CASE("the places changed between two draws: the camera is copied again") {
    Fresh f;
    const VkDescriptorBufferInfo first = ask(kScene);
    CHECK_MESSAGE(!eyes::draw_begins(f.at), "the same places: the descriptors stand");
    stereo::places = {{-0.03f, 0.03f}};
    CHECK_MESSAGE(eyes::draw_begins(f.at), "other places: made again");
    const VkDescriptorBufferInfo d = ask(kScene);
    CHECK(d.offset != first.offset);
    CHECK(left_of(d, 3) == 0.03f);
    CHECK_MESSAGE(left_of(first, 3) == kEx, "the draws before still read theirs");
}
TEST_CASE("a copy is made once, and again only when the game's buffer changed") {
    Fresh f;
    const VkDescriptorBufferInfo d = ask(kScene);
    CHECK(ask(kScene).offset == d.offset);
    CHECK_MESSAGE(reads == 1, "read ", reads, " times");
    memory[kScene] = scene(5);
    SUBCASE("by an update in the stream") { updated = true, generation++; }
    SUBCASE("by the CPU") { view++; }
    SUBCASE("before the next recording") { next_recording(); }
    CHECK_MESSAGE(left_of(ask(kScene), 11) == -5, "the camera before the change is read");
}
TEST_CASE("another buffer with that camera in it: told by the scene's, once it is seen") {
    Fresh f;
    memory[kFoliage] = foliage(scene(9));
    ask(kScene);
    CHECK_MESSAGE(!ask(kFoliage, 7, 5).buffer, "another camera's: read as it is");
    memory[kNextScene] = scene(9);
    ask(kNextScene);
    const VkDescriptorBufferInfo d = ask(kFoliage, 7, 5);
    REQUIRE_MESSAGE(d.buffer, "the scene's: asked again with the new camera known");
    CHECK(left_of(d, 3) == kP00 * kEx);
    CHECK(left_of(d, 20) == 3);
}
TEST_CASE("asked for before its own recording's scene: told by the camera of the recording before, when it holds that one") {
    Fresh f;
    ask(kScene);
    next_recording(), eyes::draw_begins(f.at);
    const VkDescriptorBufferInfo d = ask(kFoliage, 7, 5);
    REQUIRE_MESSAGE(d.buffer, "the same camera, the next recording's first buffer: each eye reads its own");
    CHECK(left_of(d, 3) == kP00 * kEx);
    CHECK(right_of(d, 3) == -kP00 * kEx);
    memory[kFoliage] = foliage(scene(9)), next_recording(), eyes::draw_begins(f.at);
    CHECK_MESSAGE(!ask(kFoliage, 7, 5).buffer, "a new camera's: not moved by the one before");
    memory[kScene] = scene(9);
    ask(kScene);
    CHECK_MESSAGE(ask(kFoliage, 7, 5).buffer, "and moved once its own scene is seen");
}
TEST_CASE("read as it is: no camera in it, one of another picture's, one the GPU writes, one not to be read") {
    Fresh f;
    ask(kScene);
    CHECK_MESSAGE(!ask(kLight, 1, 4).buffer, "the lights' with no camera in it");
    memory[kScene] = scene(0, 512), view++;
    CHECK_MESSAGE(!ask(kScene).buffer, "a camera for a picture of another size");
    memory[kScene] = scene(), view++, gpu_writes = true;
    CHECK_MESSAGE(!ask(kScene).buffer, "written by the GPU");
    gpu_writes = false, view++;
    CHECK(ask(kScene).buffer);
    CHECK_MESSAGE(!ask(0x99000).buffer, "memory that is not there");
    CHECK_MESSAGE(!ask(0).buffer, "nothing bound");
}
TEST_CASE("the GPU writes the buffer after it was copied, in the same recording") {
    Fresh f;
    const VkDescriptorBufferInfo first = ask(kScene);
    REQUIRE(first.buffer);
    CHECK_MESSAGE(!eyes::draw_begins(f.at), "nothing written: the descriptors stand");
    gpu_writes = true, written_stamp++;   // (a dispatch's bare pointer: noted, and no new capture view)
    CHECK_MESSAGE(eyes::draw_begins(f.at), "a write noted since: the descriptors with the copy in them are made again");
    CHECK_MESSAGE(!ask(kScene).buffer, "the game's own is read, in place, after that write");
    CHECK_MESSAGE(!eyes::draw_begins(f.at), "and those stand again");
    gpu_writes = false;   // (done, and in the game's memory)
    memory[kScene] = scene(5);
    CHECK_MESSAGE(left_of(ask(kScene), 11) == -5, "copied anew, the copy from before the write is not given out");
}
TEST_CASE("the CPU writes between two draws: the descriptors with a copy in them are made again") {
    Fresh f;
    ask(kScene);
    view++;
    CHECK(eyes::draw_begins(f.at));
    f.at.color[0] = &f.one, f.at.depth = nullptr;
    eyes::draw_begins(f.at);
    view++, written_stamp++;
    CHECK_MESSAGE(!eyes::draw_begins(f.at), "a shadow map's name no copy: they stand");
}
TEST_CASE("a mod's constants go into both eyes' copies, and not into the next program's") {
    Fresh f;
    hooks.on = true;
    const VkDescriptorBufferInfo d = ask(kScene);
    CHECK_MESSAGE(left_of(d, 90) == 14, "the left's, doubled: ", left_of(d, 90));
    CHECK_MESSAGE(right_of(d, 90) == 14, "the right's, doubled: ", right_of(d, 90));
    CHECK(left_of(d, 3) == kEx);
    CHECK(right_of(d, 3) == -kEx);
    hooks.on = false;
    const VkDescriptorBufferInfo plain = ask(kScene);
    CHECK_MESSAGE((left_of(plain, 90) == 7 && right_of(plain, 90) == 7), "a program with no hook");
}
TEST_CASE("room: a second buffer when the first is full, none past what can be made, and the first again in the next recording") {
    Fresh f;
    const auto fill = [&](int k) {
        VkDescriptorBufferInfo d{};
        for (int i = 0; i < k; i++) view++, d = ask(kScene);
        return d;
    };
    const uint64_t each = (stereo_rules::kSceneBytes + 63) & ~63ull;
    const int whole = (int)(kEyeHalf / each);
    const VkBuffer first = fill(whole).buffer;
    CHECK(buffers.size() == 1);
    const VkDescriptorBufferInfo next = fill(1);
    CHECK_MESSAGE((buffers.size() == 2 && next.buffer != first), "the one past the first buffer's room");
    CHECK_MESSAGE(next.offset + each <= kEyeHalf, "the left's stay in the first half");
    CHECK(right_of(next, 3) == -kEx);
    CHECK((eyes::owns(first) && eyes::owns(next.buffer) && !eyes::owns(0x77)));
    buffers_left = 0;
    fill(whole - 1);
    CHECK_MESSAGE(!fill(1).buffer, "no third buffer to be had: the game's own is read");
    CHECK(stereo::counts.no_room.load() == 1);
    next_recording();
    CHECK(ask(kScene).buffer == first);
}
TEST_CASE("with one eye nothing is read, copied or made") {
    Fresh f;
    eyes::draw_begins(f.at = {});
    stereo::started = false;
    Targets at;
    at.n = 1, at.color[0] = &f.eye;
    CHECK(!eyes::draw_begins(at));
    CHECK(!eyes::drawing);
    eyes::drawing = true;
    CHECK(!ask(kScene).buffer);
    CHECK((reads == 0 && buffers.empty()));
    stereo::started = true;
}
TEST_CASE("which draws are the eyes'") {
    Fresh f;
    f.at.depth = &f.one;
    CHECK_MESSAGE(eyes::draw_begins(f.at), "from the eyes' to one eye's: the descriptors are made again");
    CHECK_MESSAGE(!eyes::drawing, "a depth of one layer among them: as for one eye");
    f.at.depth = nullptr;
    CHECK(eyes::draw_begins(f.at));
    CHECK(eyes::drawing);
    f.at.color[0] = &f.one;
    CHECK(eyes::draw_begins(f.at));
    CHECK_MESSAGE(!eyes::drawing, "a shadow map");
    CHECK_MESSAGE(!eyes::draw_begins(f.at), "one after another");
    CHECK_MESSAGE(!ask(kScene).buffer, "the shadow map's draw reads the game's own camera");
    f.at.color[0] = &f.eye;
    eyes::draw_begins(f.at);
    CHECK_MESSAGE(ask(kScene).buffer, "an eyes' draw reads the copy");
    CHECK_MESSAGE(!ask(kScene, 5).buffer, "a dispatch right after it reads the game's own");
}
