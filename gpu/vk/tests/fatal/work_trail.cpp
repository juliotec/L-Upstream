// A lost device's or a hung GPU's report names the recording the GPU stopped in with no switch set (gpu/vk/work_trail.h, issues 3587,
// 3622, 3642, 3906, 4181, 4483): the count the hang watch saw standing still, or the driver's own where it can be true, and that
// recording's draws, dispatches and other work. A loss between two reads says it does not know, and nothing is made up. And
// the renderer notes its work for every player, not only with RX_VK_CHECKPOINTS.
#include "check.h"
#include "gpu/vk/work_trail.h"
#include "src_rules.h"
#include "std_all.h"
using namespace mkwvk::work_trail;

static std::string name(char kind, uint64_t key) { return std::string("other ") + kind + std::to_string(key); }
static std::vector<std::string> lost_report(const Trail& t, bool ok, uint64_t now) { return report(t, true, ok, now, false, name); }
static bool has(const std::vector<std::string>& lines, const std::string& what) {
    return std::any_of(lines.begin(), lines.end(), [&](const std::string& l) { return l.find(what) != std::string::npos; });
}
// three recordings: 7 (one draw), 8 (three draws of two programs, dispatches, an upload), 9 (frame generation alone)
static std::unique_ptr<Trail> made() {
    auto t = std::make_unique<Trail>();   // (512 KB: not on the stack)
    t->op(0x11, 'd');
    t->part(7, 100, 50, 0, false);
    t->op(0xaa, 'd'), t->op(0xbb, 'd'), t->op(0xaa, 'd');
    t->op(0xc0, 'c'), t->op(0xc0, 'c'), t->op(0xc1, 'i'), t->op(3, 'u');
    t->part(8, 101, 51, 0, false);
    t->op(5, 'F');
    t->part(9, 102, 51, 0, false);
    return t;
}

TEST_CASE("a hang the watch saw: the recording after the last finished one, and what it holds") {
    const auto t = made();
    t->saw(7), t->saw(7);
    // (a lost device answers no count, everything finished, a count from nowhere, or none finished)
    const struct { bool ok; uint64_t now; } answers[] = {{false, 0}, {true, 9}, {true, ~0ull}, {true, 0}};
    for (const auto& a : answers) {
        CAPTURE(a.now);
        const auto lines = lost_report(*t, a.ok, a.now);
        CHECK(has(lines, "the GPU finished recording 7 of 9 and stopped in the next, or"));
        CHECK(has(lines, "recording 8 (submission 101, frame 51): 3 draws of 2 programs, 3 dispatches, 1 other"));
        CHECK(has(lines, "drew: 00000000000000aa x2, 00000000000000bb"));
        CHECK(has(lines, "in order: 00000000000000c0 x2, 00000000000000c1 (indirect), other u3"));
        CHECK(has(lines, "recording 9 (submission 102, frame 51): 0 draws of 0 programs, 0 dispatches, 1 other"));
        CHECK_FALSE(has(lines, "0000000000000011"));   // (recording 7's draw: finished)
        CHECK_FALSE(has(lines, "other F5"));           // (after the stopped one: counted, not listed)
        // (this prefix makes the host write a crash record, and the hang watch says these lines of a stall too)
        for (const std::string& l : lines) CHECK(l.rfind("vk: device lost:", 0) != 0);
    }
}

TEST_CASE("the driver's own count is taken where it can be true") {
    const auto t = made();
    t->saw(7), t->saw(7);
    const auto lines = lost_report(*t, true, 8);   // (one more finished since the watch looked)
    CHECK(has(lines, "the GPU finished recording 8 of 9"));
    CHECK(has(lines, "in order: other F5"));
}

TEST_CASE("a loss between two reads names nothing") {
    const auto t = made();
    t->saw(6), t->saw(7);
    const auto lines = lost_report(*t, false, 0);
    CHECK(lines.size() == 1);
    CHECK(has(lines, "is not known"));
}

TEST_CASE("a stall of a device that is not lost: its count is believed, all finished too") {
    const auto t = made();
    CHECK(has(report(*t, false, true, 7, false, name), "the GPU finished recording 7 of 9"));
    const auto lines = report(*t, false, true, 9, false, name);
    CHECK(lines.size() == 1);
    CHECK(has(lines, "all 9 recordings are finished"));
}

TEST_CASE("an idle GPU did not stand still, and a lost device's count is not kept") {
    const auto t = made();
    t->saw(9), t->saw(9);
    CHECK_FALSE(reached(*t, true, false, 0).sure);
    t->saw(~0ull);
    CHECK(t->seen.load() == 9);
}

TEST_CASE("a frame's end held for async DLSS says its job, and the first recording that went past it is listed too") {
    auto t = std::make_unique<Trail>();
    t->op(0x1, 'c'), t->part(1, 10, 5, 0, false);
    t->op(0x2, 'c'), t->part(2, 10, 5, 33, true);
    t->op(0x3, 'c'), t->part(3, 11, 6, 0, false);
    t->op(0x4, 'c'), t->part(4, 11, 6, 0, false);
    CHECK(t->dlss_job.load() == 33);
    t->dlss_seen = 32;
    const auto lines = lost_report(*t, true, 1);
    CHECK(has(lines, "it waits for async DLSS job 33 (32 done when last read); held back for DLSS"));
    CHECK(has(lines, "in order: 0000000000000002"));
    CHECK(has(lines, "in order: 0000000000000003"));
    CHECK_FALSE(has(lines, "in order: 0000000000000004"));
}

TEST_CASE("recordings with nothing in them take one line and none of the places of those with work") {
    auto t = std::make_unique<Trail>();
    t->op(0x1, 'd'), t->part(1, 1, 5, 0, false);
    for (uint64_t seq = 2; seq <= 7; seq++) t->part(seq, seq, 6, 0, false);   // (a frame's first submissions, as in the game)
    for (uint64_t seq = 8; seq <= 12; seq++) t->op(seq, 'd'), t->part(seq, 8, 6, 0, false);
    t->part(13, 9, 7, 0, false), t->part(14, 10, 7, 0, false);
    auto lines = lost_report(*t, true, 1);
    CHECK(has(lines, "recordings 2 to 7: no draw or dispatch"));
    for (const char* seq : {"8", "9", "10", "11"}) CHECK(has(lines, "recording " + std::string(seq) + " (submission 8, frame 6): 1 draws"));
    CHECK(has(lines, "drew: 0000000000000008"));
    CHECK_FALSE(has(lines, "recording 12"));   // (kSaid)
    CHECK(lines.size() == 7);                  // (the head, the empty ones, four with work, the first one's program)
    lines = lost_report(*t, true, 11);
    CHECK(has(lines, "recording 12 (submission 8, frame 6): 1 draws"));
    CHECK(has(lines, "recordings 13 to 14: no draw or dispatch"));
    CHECK(has(lost_report(*t, true, 13), "recording 14: no draw or dispatch"));
}

TEST_CASE("batched submits: the count moves at a batch's end alone, and the report says so") {
    CHECK(has(report(*made(), true, true, 7, true, name), "in the next or one sent with it (batched submits)"));
}

TEST_CASE("nothing recorded: no lines") {
    CHECK(lost_report(*std::make_unique<Trail>(), true, 0).empty());
}

TEST_CASE("work written over since is said as such, not read") {
    const auto t = made();
    t->saw(7), t->saw(7);
    for (uint32_t i = 0; i < kOps; i++) t->op(0xdd, 'd');
    const auto lines = lost_report(*t, false, 0);
    CHECK(has(lines, "recording 8: its work is no longer kept"));
    CHECK_FALSE(has(lines, "00000000000000dd"));
}

TEST_CASE("the count of the work wraps") {
    auto t = std::make_unique<Trail>();
    t->n = ~0u - 1, t->part_from = ~0u - 1;
    for (int i = 0; i < 4; i++) t->op(0xee, 'd');
    t->part(1, 1, 1, 0, false);
    CHECK(has(lost_report(*t, true, 0), "4 draws of 1 programs"));
}

TEST_CASE("a long recording's lines stay whole in the log, and say what they leave out") {
    auto t = std::make_unique<Trail>();
    for (uint64_t k = 0; k < 900; k++) t->op(k, 'd');
    t->part(1, 1, 1, 0, false);
    const auto lines = lost_report(*t, true, 0);
    CHECK(has(lines, "900 draws of 900 programs"));
    CHECK(has(lines, " more"));
    for (const std::string& l : lines) CHECK(l.size() < 1000);   // (the log cuts a line at 1023 characters)
    CHECK(lines.size() == static_cast<size_t>(2 + kLines + 1));
}

TEST_CASE("whether native mesh draws ever finished: the first direct and the first indirect one, each by its recording") {
    auto t = std::make_unique<Trail>();
    CHECK(mesh_line(*t, true, true, 0).empty());   // (nothing recorded)
    t->part(1, 1, 10, 0, false);
    CHECK(mesh_line(*t, true, true, 0) == "vk: GPU work: native mesh draws: no direct one recorded; no indirect one recorded");
    t->mesh(false);
    t->part(2, 2, 11, 0, false);
    t->mesh(false), t->mesh(true);
    t->part(3, 3, 13, 0, false);
    t->mesh(true);
    t->part(4, 4, 14, 0, false);
    // (3978's order: the direct one done, the indirect one's recording the GPU's last)
    CHECK(mesh_line(*t, true, true, 2) == "vk: GPU work: native mesh draws: the first direct one is in recording 2 (frame 11, 3 before the newest), "
                                          "finished; the first indirect one is in recording 3 (frame 13, 1 before the newest), not finished");
    t->saw(1), t->saw(2);   // (the device lost between two reads, and it answers no count)
    const std::string unsure = mesh_line(*t, true, false, 0);
    CHECK(has({unsure}, "3 before the newest), finished;"));
    CHECK(has({unsure}, "1 before the newest), not finished when last read"));
    CHECK_FALSE(has({unsure}, "device lost"));   // (the builder takes a line with it for the failure's own)
}

TEST_CASE("the renderer notes its native mesh draws alone, and says the mesh and the PC's lines in the same report") {
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    CHECK(src_count(draw, "mesh_tally.drawn[0]++, work_trail::trail.mesh(") == 2);
    CHECK(src_count(draw, "mesh_tally.drawn[0]++") == 2);
    CHECK(src_count(draw, "work_trail::trail.mesh(") == 2);
    src_in_order(src_block(draw, "void gpu_work_report(bool lost) {"),
                 {"work_trail::report(", "work_trail::mesh_line(", "pc_sleep::restart_text(", "pc_sleep::watch().last_text("});
}

TEST_CASE("the renderer notes its work before the markers' switch is asked, and reports it before the driver's fault info") {
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp"), replay = read_repo_file("gpu/vk/vk_replay.cpp");
    src_in_order(src_block(draw, "void checkpoint(VkCommandBuffer cmd, const Program& p, char kind) {"),
                 {"work_trail::trail.op(p.key, kind);", "if (!checkpoints_on()) return;"});
    src_in_order(src_block(draw, "void checkpoint_mark(VkCommandBuffer cmd, uint64_t key, char kind) {"),
                 {"work_trail::trail.op(key, kind);", "if (!checkpoints_on()) return;"});
    CHECK_FALSE(src_has(src_block(draw, "void checkpoint_name_mark(VkCommandBuffer cmd, const char* name) {"), "checkpoints_on()"));
    src_in_order(src_block(draw, "void checkpoints_report() {"), {"gpu_work_report(true);", "struct FaultLast", "vkGetQueueCheckpointDataNV("});
    CHECK(src_has(src_block(replay, "void submit_recording("), "work_trail::trail.part(seq, r.value,"));
}
