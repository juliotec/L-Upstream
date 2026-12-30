// The right eye's passes and dispatches (stereo_echo.h, compiled whole), on a stand-in for the recorder that writes down what it is
// asked for, in order. A correct run: a pass into the eyes' images alone has its packets kept from its begin to its end, and is then
// begun again with the right eye's views, the same loads and clears, and those packets run into it; one that cannot be run again gives
// the right eye its clears; any other pass is one pass. A dispatch that stores into an eye's image runs once for each, each with its own
// camera, buffers and group counts.
#include "check.h"
#include <atomic>
#include <string>
#include <utility>
#include <vector>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "gpu/vk/echo_tables.h"

using VmaAllocation = void*;
namespace lsvk {
std::vector<std::string> did;   // (what was asked of the recorder and the driver, in order)
std::string took() {
    std::string s;
    for (const std::string& d : std::exchange(did, {})) s += (s.empty() ? "" : ", ") + d;
    return s;
}
void logf(const char*, ...) {}
constexpr VkBufferUsageFlags kStreamUse = 0;
const VkCommandBuffer kFrame = (VkCommandBuffer)0x99, kOther = (VkCommandBuffer)0x98;
/// Views: 0x1xx a left eye's, 0x2xx its right's; anything else is no eye's
VkImageView left(uint64_t n) { return (VkImageView)(0x100 + n); }
VkImageView right(uint64_t n) { return (VkImageView)(0x200 + n); }

namespace rec {
enum class RangeOf : uint8_t { pass, dispatches };
struct Swaps { const PlaceTable* places; const ViewTable* views; VkQueryPool pool; uint32_t query_add, query_count; };
bool open = false, whole = true, runs = true, kept = true, half_full = false;   // (whole: every packet can be run again. runs: the echo has its packets)
Swaps swapped{};
bool range_begin(VkCommandBuffer, RangeOf of = RangeOf::pass) {
    did.push_back(of == RangeOf::pass ? "keep the pass" : "keep the dispatch");
    return open = kept;
}
bool range_end() { return did.push_back("kept"), std::exchange(open, false) && whole; }
bool range_echo(const Swaps& s) { return did.push_back("run again"), swapped = s, runs; }
bool range_long() { return std::exchange(half_full, false); }
void range_drop() { open = false; }
void dispatch_indirect_pair(VkCommandBuffer, Place at, Place twin) {
    did.push_back("dispatch by " + std::to_string(at.buffer) + "+" + std::to_string(at.offset) + " and " + std::to_string(twin.offset) + " of its own");
}
}  // namespace rec

struct Eye { rec::PlaceTable places; };
uint8_t stream[1024];
struct { Eye eye; VkBuffer stream = (VkBuffer)0x88; uint8_t* mapped = lsvk::stream; } recording, *cur = &recording;
VkCommandBuffer rec_cmd = kFrame;
namespace stereo {
bool started = true, once = false;
bool on() { return started; }
bool drawn_once() { return once; }
rec::ViewTable* right_views = nullptr;
VkImageView right_view(VkImageView v) { return ((uint64_t)v & ~0xffull) == 0x100 ? (VkImageView)((uint64_t)v + 0x100) : v; }
struct Apart { float x[2] = {0, 0}; } places{{-0.03f, 0.03f}};
Apart apart() { return places; }
uint64_t number = 1;
uint64_t picture() { return number; }
struct Counts {
    std::atomic<int64_t> passes, passes_left, passes_long, dispatches, dispatches_left, buffers, buffers_left, built_again;
} counts;
}  // namespace stereo

struct Texture { int n = 0; };
struct Targets { int n = 0; bool has_block_images = false; VkImageView color_view[8]{}; Texture* depth = nullptr; VkImageView depth_view = VK_NULL_HANDLE; };
struct Pass { bool open = false; } the_pass;
Pass& pass() { return the_pass; }
bool keeps = true;
bool pass_keeps(const Pass&, const Targets&) { return keeps; }
void end_pass(VkCommandBuffer) { did.push_back("end the pass"), the_pass.open = false; }
struct OccPool { VkQueryPool pool; uint32_t count; };
OccPool occ_pool_now() { return {(VkQueryPool)0x33, 65536}; }
void draw_state_disturbed() { did.push_back("state set again"); }
void descriptors_disturbed() { did.push_back("descriptors set again"); }
void note_other_work() {}
void full_barrier(VkCommandBuffer) { did.push_back("barrier"); }

VkRenderingInfo begun{};
std::vector<VkRenderingAttachmentInfo> begun_at;
void vkCmdBeginRendering(VkCommandBuffer, const VkRenderingInfo* ri) {
    did.push_back("begin the right's"), begun = *ri, begun_at.assign(ri->pColorAttachments, ri->pColorAttachments + ri->colorAttachmentCount);
    if (ri->pDepthAttachment) begun_at.push_back(*ri->pDepthAttachment);
}
void vkCmdEndRendering(VkCommandBuffer) { did.push_back("end the right's"); }
std::vector<VkBufferCopy> copies;
void vkCmdCopyBuffer(VkCommandBuffer, VkBuffer, VkBuffer, uint32_t, const VkBufferCopy* c) { did.push_back("copy"), copies.push_back(*c); }
void vkCmdDispatchIndirect(VkCommandBuffer, VkBuffer, VkDeviceSize) { did.push_back("dispatch indirect"); }

// (a program and what its descriptors resolve to: storage buffer k is bound at 0x1000 * (k + 1) in the game's memory)
struct NvnState {};
struct StorageDesc { uint32_t count = 1; bool is_written = false; uint64_t addr = 0; };
struct Stage { struct { std::vector<StorageDesc> storage_buffers_descriptors; } info; };
struct Program { std::vector<Stage> stages; uint64_t key = 0xAB; };
struct { uint64_t base; } binding;
decltype(binding) storage_binding(const NvnState&, const Stage&, const StorageDesc& d, uint32_t, uint64_t) { return {d.addr}; }
uint64_t storage_binding_align() { return 16; }
struct DepthSample { Texture* tex; size_t img_index; };
struct Writes { std::vector<VkWriteDescriptorSet> writes; std::vector<VkDescriptorImageInfo> imgs; std::vector<DepthSample> depth_samples; } the_writes;
Writes& dw() { return the_writes; }
uint64_t ub_prog_key = 0;
namespace eyes { static bool drawing = false, computing = false; static stereo::Apart apart; static bool stands = true; static bool draw_begins(const Targets&) { return !stands; } }
void build_descriptors(const NvnState&, const Program& p) {
    CHECK_MESSAGE(ub_prog_key == p.key, "the mods' constants are this program's");
    did.push_back(eyes::computing ? "descriptors with each eye's camera" : "descriptors");
}
uint64_t next_buffer = 0x5000;
bool create_buffer(uint64_t, VkBufferUsageFlags, bool, VkBuffer& b, VmaAllocation&, void**) { return b = (VkBuffer)++next_buffer, true; }
struct BufferRef { VkBuffer buffer = VK_NULL_HANDLE; uint64_t offset = 0; explicit operator bool() const { return buffer; } };
BufferRef gpu_buffer_bind(uint64_t addr, uint64_t, bool) { return {(VkBuffer)0x77, addr & 0xfff}; }
struct { struct { struct { uint64_t minUniformBufferOffsetAlignment = 64; } limits; } props; } dev;
uint64_t stream_used = 0;
uint64_t stream_alloc(uint64_t n, uint64_t align) {
    const uint64_t at = (stream_used + align - 1) & ~(align - 1);
    return at + n > sizeof stream ? UINT64_MAX : (stream_used = at + n, at);
}
/// (the driver's constants: a grid of 1 x 1 x 1, then the rest)
void driver_bank_fill(const NvnState&, int bank, int stage, uint8_t* to, uint32_t n) {
    CHECK((bank == 0 && stage == 5));
    for (uint32_t i = 0; i < n; i++) to[i] = i < 12 ? 1 : 0xD0;
}
uint64_t grid_patch_at = UINT64_MAX;
VkBuffer grid_patch_buf = VK_NULL_HANDLE;
struct Patched { VkBuffer c0; uint64_t at; VkBuffer counts; uint64_t from; bool operator==(const Patched&) const = default; };
std::vector<Patched> patched;   // (each c0 given its counts on the GPU, and the counts' place)
void patch_grid(VkCommandBuffer, const BufferRef& args) {
    did.push_back("its grid"), patched.push_back({grid_patch_buf, grid_patch_at, args.buffer, args.offset}), grid_patch_at = UINT64_MAX;
}
#include "cut/stereo_echo.inc"
}  // namespace lsvk
using namespace lsvk;

namespace {
Texture depth;
/// A pass into an eye's colour and depth: the colour cleared, the depth kept
struct Eyes {
    Targets at;
    VkRenderingAttachmentInfo c{}, d{};
    VkRenderingInfo ri{};
    Eyes() {
        did.clear(), rec::whole = rec::runs = rec::kept = true, rec::half_full = false, rec::open = false, stereo::started = true, stereo::once = false;
        stereo::counts.passes = stereo::counts.passes_left = 0, rec_cmd = kFrame, the_pass.open = false, keeps = true, eyes::stands = true, eyes::drawing = true;
        at.n = 1, at.color_view[0] = left(1), at.depth = &depth, at.depth_view = left(2);
        c.imageView = left(1), c.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, c.clearValue.color.float32[0] = 0.5f;
        d.imageView = left(2), d.loadOp = VK_ATTACHMENT_LOAD_OP_LOAD;
        ri.renderArea = {{0, 0}, {1552, 1656}}, ri.layerCount = 1, ri.colorAttachmentCount = 1, ri.pColorAttachments = &c, ri.pDepthAttachment = &d;
    }
    std::string pass(VkCommandBuffer cmd = kFrame) {
        did.clear(), eyes::pass_began(cmd, at, ri);
        did.push_back("draws"), eyes::pass_ends(), did.push_back("end the left's"), eyes::pass_ended(cmd);
        return took();
    }
};
const std::string kOnePass = "draws, end the left's";
}  // namespace

TEST_CASE("a pass into the eyes' images is run again into the right's, with the same loads and clears") {
    Eyes e;
    CHECK(e.pass() == "keep the pass, state set again, draws, kept, end the left's, begin the right's, run again, end the right's, state set again");
    REQUIRE(begun_at.size() == 2);
    CHECK_MESSAGE((begun_at[0].imageView == right(1) && begun_at[1].imageView == right(2)), "both of the right eye's");
    CHECK((begun_at[0].loadOp == VK_ATTACHMENT_LOAD_OP_CLEAR && begun_at[0].clearValue.color.float32[0] == 0.5f && begun_at[1].loadOp == VK_ATTACHMENT_LOAD_OP_LOAD));
    CHECK((begun.renderArea.extent.width == 1552 && begun.renderArea.extent.height == 1656));
    CHECK_MESSAGE((rec::swapped.places == &cur->eye.places && rec::swapped.query_add == 1 && rec::swapped.query_count == 65536), "this recording's places, the queries beside");
    CHECK(stereo::counts.passes_left.load() == 0);
    CHECK_MESSAGE((e.c.imageView == left(1) && e.d.imageView == left(2)), "the left's own infos are as they were");
}
TEST_CASE("a pass that cannot be run again: the right eye has its clears, and it is counted") {
    Eyes e;
    SUBCASE("a packet of it cannot") {
        rec::whole = false;
        CHECK(e.pass() == "keep the pass, state set again, draws, kept, end the left's, begin the right's, end the right's, state set again");
    }
    SUBCASE("its packets are not there any more") {
        rec::runs = false;
        CHECK(e.pass() == "keep the pass, state set again, draws, kept, end the left's, begin the right's, run again, end the right's, state set again");
    }
    SUBCASE("recorded into another command buffer") { CHECK(e.pass(kOther) == kOnePass.substr(0, 5) + ", end the left's, begin the right's, end the right's, state set again"); }
    CHECK(stereo::counts.passes_left.load() == 1);
}
TEST_CASE("every other pass is one pass") {
    Eyes e;
    SUBCASE("a shadow map") { e.at.color_view[0] = (VkImageView)0x31, e.at.depth_view = (VkImageView)0x32; }
    SUBCASE("a target of one eye among the eyes'") { e.at.depth_view = (VkImageView)0x32; }
    SUBCASE("block images") { e.at.has_block_images = true; }
    SUBCASE("no head for a while: the left eye's alone") { stereo::once = true; }
    SUBCASE("the switch off") { stereo::started = false; }
    CHECK(e.pass() == kOnePass);
    CHECK(stereo::counts.passes.load() == 0);
}
TEST_CASE("a draw's descriptors: chosen again where a pass begins for it, kept inside one") {
    Eyes e;
    CHECK_MESSAGE(eyes::draw_begins(kFrame, e.at), "no pass is open: one begins");
    the_pass.open = true;
    CHECK_MESSAGE(!eyes::draw_begins(kFrame, e.at), "the open pass goes on");
    keeps = false;
    CHECK_MESSAGE(eyes::draw_begins(kFrame, e.at), "other targets: another pass");
    keeps = true, eyes::stands = false;
    CHECK_MESSAGE(eyes::draw_begins(kFrame, e.at), "its copies are old (stereo_uniforms.h)");
    eyes::stands = true, eyes::drawing = false, the_pass.open = false;
    CHECK_MESSAGE(!eyes::draw_begins(kFrame, e.at), "a shadow map's first draw: nothing of it is run again");
    CHECK(took() == "");
}
TEST_CASE("the packets kept fill half the recorder's ring: the pass ends, to be run again and begun anew") {
    Eyes e;
    the_pass.open = true, rec::half_full = true;
    CHECK(eyes::draw_begins(kFrame, e.at));
    CHECK(took() == "end the pass");
    CHECK(!the_pass.open);
}
TEST_CASE("the pass ended after a draw kept its descriptors: they are built again, for the new range") {
    Eyes e;
    Program p;
    the_writes.imgs = {{VK_NULL_HANDLE, left(2), VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL}};
    the_writes.depth_samples = {{&depth, 0}};
    the_pass.open = true, eyes::draw_begins(kFrame, e.at);
    CHECK_MESSAGE((eyes::draw_keeps({}, p, e.at, false, false, true) && took() == ""), "no pass began: they stand");
    eyes::pass_began(kFrame, e.at, e.ri), took();
    CHECK_MESSAGE((eyes::draw_keeps({}, p, e.at, false, true, true) && took() == ""), "a draw made ahead brings its own");
    CHECK_MESSAGE((eyes::draw_keeps({}, p, e.at, false, false, false) && took() == ""), "one that builds all of them anyway");
    CHECK(!eyes::draw_keeps({}, p, e.at, true, false, true));
    CHECK(took() == "descriptors");
    CHECK_MESSAGE(the_writes.imgs[0].imageLayout == VK_IMAGE_LAYOUT_GENERAL, "it samples the depth it draws into");
    CHECK(ub_prog_key == 0);
    the_writes = {};
}

namespace {
constexpr uint64_t kEdges = 0x20000, kCounts = 0x30000;
/// A compute program: the image it stores into, and its storage buffers
struct Compute : Eyes {
    Program p;
    VkDescriptorImageInfo image{};
    std::vector<VkDescriptorBufferInfo> bound;
    Compute(VkImageView stores, std::vector<StorageDesc> buffers) {
        cur->eye.places.clear(), copies.clear();
        image.imageView = stores;
        p.stages.resize(1), p.stages[0].info.storage_buffers_descriptors = buffers;
        for (const StorageDesc& d : buffers) bound.push_back({(VkBuffer)0x77, d.addr & 0xfffff, 256});
        the_writes = {};
        VkWriteDescriptorSet w{};
        w.descriptorCount = 1, w.descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, w.pImageInfo = &image;
        the_writes.writes.push_back(w);
        w.descriptorCount = (uint32_t)bound.size(), w.descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, w.pBufferInfo = bound.data();
        if (!bound.empty()) the_writes.writes.push_back(w);
    }
    std::string run(uint64_t indirect = 0) {
        did.clear(), ub_prog_key = p.key;
        eyes::dispatch_chosen({}, p), ub_prog_key = 0;
        eyes::dispatch_begins(kFrame, {}, p, indirect);
        if (indirect) eyes::dispatch_indirect(kFrame, {(VkBuffer)0x77, 64}, indirect);
        else did.push_back("dispatch");
        eyes::dispatch_ends();
        return took();
    }
    rec::Place right_of(size_t k) {
        rec::Place to{};
        cur->eye.places.find({(uint64_t)bound[k].buffer, bound[k].offset}, cur->eye.places.now(), to);
        return to;
    }
};
}  // namespace

TEST_CASE("a dispatch that stores into an eye's image runs for each, with its camera") {
    Compute c(left(5), {});
    CHECK(c.run() == "descriptors with each eye's camera, descriptors set again, keep the dispatch, dispatch, kept, run again, descriptors set again");
    CHECK(!eyes::computing);
}
TEST_CASE("any other dispatch runs once, as the game asked") {
    Compute c((VkImageView)0x31, {});
    SUBCASE("into an image of one eye") {}
    SUBCASE("no head for a while") { c.image.imageView = left(5), stereo::once = true; }
    SUBCASE("the switch off") { c.image.imageView = left(5), stereo::started = false; }
    CHECK(c.run() == "dispatch");
    CHECK(c.run(kCounts) == "dispatch indirect");
}
TEST_CASE("the buffers it writes are each eye's own, and the next dispatch reads them and its group counts so") {
    stereo::number++;
    Compute writes(left(5), {{1, true, kEdges}, {1, true, kCounts}});
    CHECK(writes.run() == "descriptors with each eye's camera, barrier, copy, copy, barrier, descriptors set again, keep the dispatch, dispatch, kept, run again, descriptors set again");
    const rec::Place edges = writes.right_of(0), counts = writes.right_of(1);
    CHECK((edges.buffer > 0x5000 && counts.buffer > 0x5000 && edges.buffer != counts.buffer));
    CHECK_MESSAGE((copies.size() == 2 && copies[0].srcOffset == (kEdges & 0xfffff) && copies[0].dstOffset == 0 && copies[0].size == 256), "begun as the game's is");
    Compute reads(left(6), {{1, false, kEdges}, {1, false, 0x90000}});
    CHECK(reads.run(kCounts + 16) == "descriptors with each eye's camera, descriptors set again, keep the dispatch, dispatch by 119+64 and 16 of its own, kept, run again, descriptors set again");
    CHECK_MESSAGE(reads.right_of(0).buffer == edges.buffer, "the right eye's list");
    CHECK_MESSAGE(reads.right_of(1).buffer == 0, "one written for neither: the game's, for both");
    stereo::number++;
    Compute later(left(6), {{1, false, kEdges}});
    CHECK(later.run(kCounts).find("dispatch indirect") != std::string::npos);
    CHECK_MESSAGE(later.right_of(0).buffer == 0, "the next picture's, before it is written again");
}
TEST_CASE("a buffer written by two dispatches of a picture: the right eye's goes on from its own, the next picture's from the game's") {
    stereo::number++;
    Compute c(left(5), {{1, true, kCounts}});
    c.run();
    CHECK(copies.size() == 1);
    const rec::Place first = c.right_of(0);
    c.run();
    CHECK_MESSAGE((copies.size() == 1 && c.right_of(0).buffer == first.buffer), "what the first dispatch left for the right eye is kept");
    stereo::number++;
    c.run();
    CHECK(copies.size() == 2);
}
namespace {
/// A program that reads its counts in c0 too, the left eye's c0 at 128 in the stream, 48 bytes
struct ReadsGrid : Compute {
    VkDescriptorBufferInfo uniforms[2] = {{(VkBuffer)0x77, 128, 32}, {recording.stream, 128, 48}};
    ReadsGrid() : Compute(left(6), {}) {
        VkWriteDescriptorSet w{};
        w.descriptorCount = 2, w.descriptorType = VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, w.pBufferInfo = uniforms;
        the_writes.writes.push_back(w);
        patched.clear(), grid_patch_at = 128, grid_patch_buf = recording.stream, stream_used = 128 + 48;
        for (uint8_t& b : stream) b = 0;
        stereo::counts.buffers_left = 0;
    }
    rec::Place c0_of_right() {
        rec::Place to{};
        cur->eye.places.find({(uint64_t)recording.stream, 128}, cur->eye.places.now(), to);
        return to;
    }
};
}  // namespace
TEST_CASE("a program that reads counts written for neither eye: one c0, given them before its packets are kept") {
    stereo::number++;
    ReadsGrid c;
    CHECK(c.run(kCounts + 16).starts_with("descriptors with each eye's camera, its grid, descriptors set again, keep the dispatch"));
    CHECK_MESSAGE((patched == std::vector<Patched>{{recording.stream, 128, (VkBuffer)0x77, 16}}), "the game's counts, once");
    CHECK_MESSAGE((c.c0_of_right().buffer == 0 && stream_used == 128 + 48), "no second c0");
}
TEST_CASE("a program that reads counts written for each eye: each eye's c0 holds its own") {
    stereo::number++;
    Compute writes(left(5), {{1, true, kCounts}});
    writes.run();
    const uint64_t rights = writes.right_of(0).buffer;
    ReadsGrid c;
    SUBCASE("room for the right's") {
        CHECK(c.run(kCounts + 16).starts_with("descriptors with each eye's camera, its grid, its grid, descriptors set again, keep the dispatch, dispatch by 119+64 and 16 of its own"));
        const rec::Place to = c.c0_of_right();
        CHECK_MESSAGE((to == rec::Place{(uint64_t)recording.stream, 192}), "the next aligned place after the left's");
        CHECK_MESSAGE((patched == std::vector<Patched>{{recording.stream, 192, (VkBuffer)rights, 16}, {recording.stream, 128, (VkBuffer)0x77, 16}}), "the right's its own counts, the left's the game's");
        CHECK_MESSAGE((stream[192 + 12] == 0xD0 && stream[192 + 47] == 0xD0 && stream[192 + 48] == 0), "the rest of c0 is the driver's, as the left's");
        CHECK(stereo::counts.buffers_left.load() == 0);
    }
    SUBCASE("none: both read the left's, and it is counted") {
        stream_used = sizeof stream;
        c.run(kCounts + 16);
        CHECK((patched == std::vector<Patched>{{recording.stream, 128, (VkBuffer)0x77, 16}}));
        CHECK((c.c0_of_right().buffer == 0 && stereo::counts.buffers_left.load() == 1));
    }
}
TEST_CASE("a dispatch left out half way: the next pass is not taken for its") {
    Compute c(left(5), {});
    ub_prog_key = c.p.key, eyes::dispatch_chosen({}, c.p), eyes::dispatch_begins(kFrame, {}, c.p, 0);
    CHECK(rec::open);
    c.at.color_view[0] = (VkImageView)0x31;
    eyes::pass_began(kFrame, c.at, c.ri);
    CHECK_MESSAGE(!rec::open, "what was kept of it is let go");
}
