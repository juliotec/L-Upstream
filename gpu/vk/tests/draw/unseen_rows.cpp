// Third person's rows neither eye is shown (unseen_rows.h): which targets are drawn without them and how many, each submission's own
// share, the window's part, and vk_draw.cpp's own unseen_of with dynamic_state's scissor and both its fast paths (cut) over
// consecutive draws. And the share from the game's fill to the window: vk_headset.cpp's stamp and vk_replay.cpp's replay and present
// lines (cut), on a clock of the test's. Not modelled: the picture itself, the replay's thread.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/draw_key.h"
#include "gpu/vk/headset_rules.h"
#include "gpu/vk/vk_api.h"
#include "gpu/vk/vk_present_rect.h"
#include "cut/unseen_header.inc"
namespace lsvk {
struct Texture { uint64_t unseen_black = ~0ull; };
struct NvnState {
    int scissor[4] = {0, 0, 0, 0};
    bool occ_on = false;
    struct { uint32_t mask = 0xF; } chmask;
};
struct Targets {
    int n = 1;
    Texture* depth = nullptr;
    Texture* color[8]{};
    VkFormat color_format[8]{};
    VkFormat depth_format = VK_FORMAT_D32_SFLOAT;
    uint32_t width = 2064, height = 2208;
    uint64_t rt_serial = 1;
};
struct Program { uint64_t key = 1; };
uint64_t dyn_gen = 0;   // (the state's generation: 0 none, so only the packed state is compared)
uint64_t state_dyn_gen(const NvnState&) { return dyn_gen; }
uint64_t program_wm_sig(const Program&) { return 0; }
uint64_t texture_destroy_generation() { return 0; }
uint64_t frame_no = 100;
uint64_t texture_frame_no() { return frame_no; }
std::vector<std::pair<uint32_t, VkRect2D>> blacked;   // (each target made black: its place, its rows)
void vkCmdClearAttachments(int, uint32_t n, const VkClearAttachment* a, uint32_t, const VkClearRect* r) {
    for (uint32_t i = 0; i < n; i++) {
        const float* const c = a[i].clearValue.color.float32;
        CHECK((c[0] == 0 && c[1] == 0 && c[2] == 0));
        blacked.push_back({a[i].colorAttachment, r->rect});
    }
}
namespace program_hooks {
struct Table { bool pipelines_by_program = false; uint64_t generation = 1; std::vector<int> pipelines; };
}
const program_hooks::Table* program_hooks_now() { return nullptr; }
enum { FC_DYN_FAST, FC_DYN_FULL, FC_DYN_CALLS };
#define FINE_N(c, n) ((void)0)
#define FINE_X(c, n) ((void)0)
bool tie_bias_wanted(const NvnState&, const Targets&, const Program&, const program_hooks::Table*, bool) { return false; }
float sun_bias_slope(const NvnState&, const Targets&, const Program&, const program_hooks::Table*, bool) { return 0; }
struct DynState { VkRect2D sc; VkColorComponentFlags wm[8]; int n; };
#include "cut/tie_dyn_types.inc"
ViewShift view_shift(const NvnState&, const Targets&) { return {}; }   // (sun_jitter_bias.cpp's)
struct CmdBound { DynState dyn{}; bool dyn_valid = false; DynFast dyn_fast; } cb;
CmdBound& bound() { return cb; }
struct Pass { uint32_t wm_or = 0, wm_n = 0; uint16_t written = 0; } ps;
Pass& pass() { return ps; }
bool dump_on() { return false; }
#include "cut/unseen_of.inc"
#define VkCommandBuffer int
#include "cut/unseen_black.inc"
#undef VkCommandBuffer
#define LSVK_IN_VK_DRAW   // (the draw path's own: it notes the generations)
#include "cut/unseen_gen_hit.inc"
int gen_hits = 0, packed_hits = 0;
void full(const NvnState& s, const Targets& at, VkPrimitiveTopology topo, bool mesh, const Program& p) {
    const program_hooks::Table* hooks = nullptr;
    const bool pipeline_hooks = false, tie = false;
    const uint64_t hooks_gen = 0;
    const float sun = 0;
    const ViewShift shift;
    float df[kDynF] = {};
    uint32_t du[kDynU] = {at.width, at.height, (uint32_t)at.n, (uint32_t)s.scissor[1], (uint32_t)s.scissor[3]};
    uint8_t db[160] = {};
    const int nb = 16;
    packed_hits++;
#include "cut/unseen_state_head.inc"
    packed_hits--;
    DynState d;
    std::memset(&d, 0, sizeof d);
    d.sc = s.scissor[3] ? VkRect2D{{s.scissor[0], s.scissor[1]}, {(uint32_t)s.scissor[2], (uint32_t)s.scissor[3]}}
                        : VkRect2D{{0, 0}, {at.width, at.height}};
#include "cut/unseen_state_tail.inc"
}
/// The scissor a draw is made with: {its first row, its rows}
std::pair<int, int> draw(const NvnState& s, const Targets& at) {
    const Program p;
    if (dynamic_state_gen_hit(s, at, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, false, p)) gen_hits++;
    else full(s, at, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, false, p);
    return {cb.dyn.sc.offset.y, (int)cb.dyn.sc.extent.height};
}
namespace headset {
namespace rules = headset_rules;
using XrTime = int64_t;
constexpr int kPoses = 64;
struct Stamp { uint64_t pose = 0; float p00 = 0, p11 = 0; };
bool session = true;
bool on() { return session; }
int64_t clock_ns = 0;
int64_t now_ns() { return clock_ns; }
bool unseen_rows_on() { return true; }
struct Third;
Third& third();
}  // namespace headset
}  // namespace lsvk
namespace lsvk::headset {
#include "cut/unseen_stamp.inc"
Third& third() {
    static Third t;
    return t;
}
}  // namespace lsvk::headset
namespace lsvk {
/// Frames as the game and the replay make them, numbered as the replay numbers its jobs
struct Frames {
    unseen_rows::Submissions unseen_shares;
    uint32_t unseen_w = 2064, unseen_h = 2208;
    uint64_t values = 0;
    bool room_whole = false;   // (the headset was given the picture whole at the last present)
    static void fill(uint64_t pose) { headset::lsvk_headset_drawn(pose, 0.7f, 1 / headset::third().lens.y); }
    uint64_t submit() {
        unseen_shares.note(++values, headset::left_out_drawn());
        return values;
    }
    /// Whether its draws leave rows out
    bool replay(uint64_t value) {
#include "cut/unseen_replay.inc"
        return unseen_rows::now != 0;
    }
    uint64_t draw() {
        const uint64_t v = submit();
        replay(v);
        return v;
    }
    /// The game's present, and later its replay: the rows at the top of the picture that the window does not show
    struct Present { uint64_t value; headset::Stamp head; };
    Present present() { return {++values, headset::stamp_now()}; }
    int shown(const Present& p) {
        const uint64_t value = p.value;
        const headset::Stamp head = p.head;
        int src = 1;
        const int *crop = nullptr, *const whole = crop;
        const uint32_t sw = 2064, sh = 2208;
        int part[4];
#include "cut/unseen_present.inc"
        room_whole = crop == whole;
        CHECK((window_share > 0) == !room_whole);
        CHECK(unseen_rows::window().share == window_share);
        return crop ? crop[1] : 0;
    }
};
}  // namespace lsvk
using namespace lsvk;
using Rows = std::pair<int, int>;

constexpr uint32_t kW = 2064, kH = 2208;   // (a Quest 3's eye)
static const float kOut = unseen_rows::left_out(0.1619f);
static const uint64_t kWord = unseen_rows::pack(kOut, kW, kH);

TEST_CASE("the rows left out stop a guard short of what an eye is shown") {
    const uint32_t rows = unseen_rows::rows(kOut, kH);
    CHECK(rows == 322);
    CHECK(unseen_rows::left_out(0.1620f) == kOut);   // (a runtime whose angles tremble: the window and the HUD stay)
    CHECK((float)rows + 32 <= 0.1619f * kH);
    CHECK(unseen_rows::left_out(0.0145f) == 0);   // (no more than the guard: nothing)
    CHECK(unseen_rows::left_out(0) == 0);
    CHECK(unseen_rows::pack(0, kW, kH) == 0);
    CHECK(unseen_rows::pack(kOut, 0, 0) == 0);    // (no picture shown yet)
    CHECK(unseen_rows::rows(std::nanf(""), kH) == 0);
}

TEST_CASE("the scene's and the picture's targets leave them out, every other is whole") {
    const auto of = [](uint32_t w, uint32_t h, bool shadow = false, bool box = false) { return unseen_rows::of(kWord, w, h, shadow, box); };
    CHECK(of(kW, kH) == unseen_rows::rows(kOut, kH));   // (as many as the window leaves out)
    CHECK(of(1552, 1656) == 242);        // (the scene under an upscaler, its width rounded)
    CHECK(of(1032, 1104) == 0);          // (half size: the glow and the effects)
    CHECK(of(8, 8) == 0);                // (the game's numbers)
    CHECK(of(2048, 2048) == 0);          // (another shape)
    CHECK(of(2064, 2208, true) == 0);    // (a shadow map of the picture's shape)
    CHECK(of(2064, 2208, false, true) == 0);
    CHECK(unseen_rows::of(0, kW, kH, false, false) == 0);
}

TEST_CASE("a submission leaves out its own frame's share, one long gone none") {
    unseen_rows::Submissions s;
    CHECK(s.of(0) == 0);
    s.note(7, 0.1f), s.note(8, 0.2f);
    CHECK(s.of(7) == 0.1f);              // (going on after a later one began)
    CHECK(s.of(8) == 0.2f);
    s.note(7 + 512, 0.3f);
    CHECK(s.of(7) == 0);
}

TEST_CASE("the window's part keeps its shape and what is drawn over it its place") {
    const unseen_rows::Window none{}, part{0.2f};
    CHECK(none.shape(0.9f) == 0.9f);
    CHECK(part.shape(0) == 0);
    CHECK(std::fabs(part.shape(0.8f) - 1.0f) < 1e-6f);
    float r[4] = {10, 0, 100, 80};
    part.whole(r);   // (80 rows shown of 100: the first 20 above the window)
    CHECK(std::fabs(r[1] + 20) < 1e-4f);
    CHECK(std::fabs(r[3] - 100) < 1e-4f);
    CHECK(r[0] == 10);
    CHECK(r[2] == 100);
}

TEST_CASE("each draw's scissor leaves the rows out, through both fast paths") {
    const int top = (int)unseen_rows::rows(kOut, kH);
    const Rows whole{0, (int)kH}, cut{top, (int)kH - top};
    const Targets scene;
    NvnState s;
    unseen_rows::now = 0;
    CHECK(draw(s, scene) == whole);
    unseen_rows::now = kWord;
    CHECK(draw(s, scene) == cut);        // (the same packed state, the head's word new)
    CHECK(packed_hits == 0);
    CHECK(draw(s, scene) == cut);
    CHECK(packed_hits == 1);
    unseen_rows::now = 0;
    CHECK(draw(s, scene) == whole);      // (the view back to the screen in the room)
    unseen_rows::now = kWord;
    dyn_gen = 7;                         // (from here the state's generation stands: the fast path that packs nothing)
    CHECK(draw(s, scene) == cut);
    CHECK(draw(s, scene) == cut);
    CHECK(gen_hits == 1);
    unseen_rows::now = 0;
    CHECK(draw(s, scene) == whole);
    CHECK(gen_hits == 1);
    dyn_gen = 0;
    unseen_rows::now = kWord;
    s.scissor[2] = kW, s.scissor[3] = 100;                   // (the game's own, all of it left out: no row)
    CHECK(draw(s, scene) == Rows{top, 0});
    s.scissor[1] = 1000;                                     // (... and one below them: as it was)
    CHECK(draw(s, scene) == Rows{1000, 100});
    s = {};
    s.occ_on = true;
    CHECK(draw(s, scene) == cut);        // (a counted draw that writes colour)
    s.chmask.mask = 0;
    cb.dyn_valid = false;
    CHECK(draw(s, scene) == whole);      // (a box counted for what is behind it: whole, or it pops in as the head turns)
    Targets map;
    map.n = 0, map.depth_format = VK_FORMAT_D16_UNORM;
    s = {};
    CHECK(draw(s, map) == whole);
    unseen_rows::now = 0;
}

TEST_CASE("the rows left out are black in each target of the scene's light, once a frame") {
    Texture light, glow_source, normals;
    Targets at;
    at.n = 3;
    at.color[0] = &normals, at.color[1] = &light, at.color[2] = &glow_source;
    at.color_format[0] = VK_FORMAT_R8G8B8A8_UNORM, at.color_format[1] = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
    at.color_format[2] = VK_FORMAT_R16G16B16A16_SFLOAT;
    unseen_black(1, at, 322);
    REQUIRE(blacked.size() == 2);
    CHECK(ps.written == 0b110);          // (as the pass's other clears: what samples them next waits for them)
    CHECK((blacked[0].first == 1 && blacked[1].first == 2));
    const VkRect2D r = blacked[0].second;
    CHECK((r.offset.x == 0 && r.offset.y == 0 && r.extent.width == kW && r.extent.height == 322));
    unseen_black(1, at, 322);
    CHECK(blacked.size() == 2);          // (the frame's next draws: done)
    frame_no++;
    unseen_black(1, at, 322);
    CHECK(blacked.size() == 4);
}

TEST_CASE("a headset lost in mid-game leaves nothing out of the draws after it") {
    unseen_rows::begins(true, unseen_rows::left_out(0.1619f), kW, kH);
    CHECK(unseen_rows::rows(unseen_rows::left_out(0.1619f), kH) == 322);
    CHECK(unseen_rows::of(unseen_rows::now, kW, kH, false, false) == 322);
    unseen_rows::begins(false, unseen_rows::left_out(0.1619f), kW, kH);
    CHECK(unseen_rows::now == 0);
}

/// A Quest 3's eyes (44 degrees up, 55 down) and a session that runs, at a time of its own
static void quest_3() {
    using namespace headset;
    static int64_t start = 0;
    session = true, clock_ns = start += 10'000'000'000;
    Third& t = third();
    const float up = std::tan(44 * 3.14159265f / 180), down = std::tan(55 * 3.14159265f / 180);
    t.eyes[0] = t.eyes[1] = {-1.2f, 1.2f, up, -down};
    t.lens = rules::enclosing(t.eyes[0], t.eyes[1], rules::kThirdMargin);
    t.newest = 1, t.poses[1].n = 1, t.driving = true;
    t.posed_p11 = 0;
}
constexpr int64_t kStall = 300'000'000;   // (longer than a pose stands: headset_rules.h kStampStaleNs)

TEST_CASE("a game that stalls between a submission and its present: the window still leaves out the rows not drawn") {
    quest_3();
    Frames f;
    f.fill(1);
    const uint64_t v = f.submit();
    CHECK(f.replay(v));
    headset::clock_ns += kStall;
    const Frames::Present p = f.present();
    CHECK(p.head.pose == 0);             // (the pose is too old for the eyes' cut)
    CHECK(f.shown(p) == 322);            // (expected 322 rows left out; 0 shows them black)
    f.draw();                            // (the next one, no fill: drawn whole)
    CHECK(f.shown(f.present()) == 0);
}

TEST_CASE("a picture drawn whole is shown whole, though a head was told before its present") {
    quest_3();
    Frames f;
    f.fill(0);
    f.draw();
    f.fill(1);
    const Frames::Present p = f.present();
    CHECK(p.head.pose == 1);
    CHECK(f.shown(p) == 0);
}

TEST_CASE("one submission of several cut: the window leaves the rows out") {
    quest_3();
    Frames f;
    f.fill(1);
    CHECK(f.replay(f.submit()));
    headset::clock_ns += kStall;
    CHECK(!f.replay(f.submit()));        // (the frame's second, after a stall: whole)
    CHECK(f.shown(f.present()) == 322);
}

TEST_CASE("a session lost before the present, and before the replay") {
    quest_3();
    Frames f;
    f.fill(1);
    f.draw();
    headset::session = false;
    CHECK(f.shown(f.present()) == 322);  // (drawn without them)
    headset::session = true;
    f.fill(1);
    const uint64_t v = f.submit();
    headset::session = false;
    CHECK(!f.replay(v));
    CHECK(f.shown(f.present()) == 0);    // (asked for, but drawn whole)
}

TEST_CASE("a held present has its own frame's share, and the next one keeps its own") {
    quest_3();
    Frames f;
    f.fill(0);
    f.draw();
    const Frames::Present held = f.present();
    f.fill(1);
    f.draw();                            // (the next frame's, replayed before the held present)
    CHECK(f.shown(held) == 0);
    CHECK(f.shown(f.present()) == 322);
    CHECK(f.shown(f.present()) == 322);  // (presented again, nothing drawn since)
    f.fill(0);
    f.draw();
    CHECK(f.shown(f.present()) == 0);    // (a menu)
    CHECK(f.shown(f.present()) == 0);
}

TEST_CASE("the game's HUD has the next picture's share: after a menu from its first frame, and with new eyes") {
    using namespace headset;
    quest_3();
    LsVkHeadsetHead h{};
    const float out = unseen_rows::left_out(0.1619f);
    REQUIRE(lsvk_headset_head(&h) == 1);
    CHECK(h.left_out == out);            // (before the first fill: the lens')
    Frames::fill(1);
    lsvk_headset_drawn(0, 0.7f, 1.3f);   // (a menu's picture, the game's own camera)
    CHECK(left_out_drawn() == 0);
    REQUIRE(lsvk_headset_head(&h) == 1);
    CHECK(h.left_out == out);
    third().eyes[0].u = third().eyes[1].u = -third().eyes[0].d;   // (eyes that look as far up as down)
    REQUIRE(lsvk_headset_head(&h) == 1);
    CHECK(h.left_out == 0);
}
