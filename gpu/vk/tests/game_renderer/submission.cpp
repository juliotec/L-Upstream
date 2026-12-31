// What a submission's dispatches go by (vk_draw.h SubmitSnapshot: the package's state, game_renderer.h `submitted`, and the
// focal state) is taken as the game submits, on its thread, and goes with the submission: the replay is behind the game.
#include "check.h"
#include "source_text.h"
#include "std_all.h"

namespace lsvk::cxx_escape {
void spawn_needed(const char*, void(*)()) {}
}
namespace headset {   // (Third person's stamp, as vk_headset.h has it: the cut's job carries one)
struct Stamp { uint64_t pose = 0; float p00 = 0, p11 = 0; };
float newest = 0;   // (the newest fill's share left out)
float left_out_drawn() { return newest; }
}
namespace stereo {   // (a picture for each eye: the eyes each submission is drawn with, vk_stereo.h)
struct Eyes { uint64_t pose = 0; };
Eyes newest, last;
Eyes eyes_now() { return newest; }
void submitted(uint64_t, const Eyes& e) { last = e; }
}
namespace submission {
struct FocalSnapshot {};
struct LsState { uint64_t words[2]{}; };
namespace game_renderer { LsState submitted(); }
#include "cut/submit_snapshot_struct.inc"
;
enum JobKind { JOB_SUBMIT };
struct nvn_tex {};
struct nvn_view {};
struct nvn_samp_par {};
struct nvn_prog {};
void nvn_late_fill(uint64_t) {}   // (host/tests/nvn/submit_own.cpp's)
#include "cut/submit_job_struct.inc"
;

uint64_t live = 0;   // (what the package would say of the game now)
bool asynchronous = false, ordered = true;
int asked = 0;
struct Host { uint32_t version = 81; } test_host, *host = &test_host;
bool async_on() { return asynchronous; }
bool sync_waits_on() { return ordered; }
struct FpsRender {};
struct ReplayPin {};
std::mutex sync_order_mu, submit_order_mu;
std::map<uint64_t, uint64_t> q_last, value_queue;
uint64_t q_values = 0;
namespace game_renderer { LsState submitted() { return asked++, LsState{{live, live + 1}}; } }
void memory_capture_submit() { live += 100; }   // (the game goes on while a submission is taken)
uint64_t memory_check_capture_seq() { return 0; }
void memory_check_expect_capture(uint64_t) {}
void gf_note_value(uint64_t) {}
void sync_watch() {}
std::atomic<bool> order_watch_on{false};   // (#2030: whether the watch sleeps until a queue stops, stored before it starts)
bool sync_watch_event_on() { return false; }
void update_blocked() {}
bool bh_note_waits(const uint64_t*, int, std::vector<uint64_t>* list) { return list != nullptr; }
int occ_list_mode() { return 1; }
bool occ_can_list() { return true; }
bool occ_log_on() { return false; }
int64_t bh_now() { return 0; }
struct {
    std::atomic<uint64_t> submits, submit_ns;
    std::atomic<size_t> live_bytes, peak_live_bytes;
} occ_list_st;
void occ_list_take(std::vector<uint64_t>&) {}
LsState at_once;
struct { float last = -1; void note(uint64_t, float out) { last = out; } } unseen_shares;   // (Third person's rows no eye is shown)
FocalSnapshot capture_focal_state() { return {}; }
void submit_job(std::vector<uint64_t>&, uint64_t, uint64_t, const SubmitSnapshot& snapshot, const std::vector<uint64_t>* = nullptr) {
    at_once = snapshot.package;
}
void do_submit(const uint64_t*, int, const SubmitSnapshot& snapshot) {
    at_once = snapshot.package;
}
Job pending{JOB_SUBMIT};
void enqueue(Job job) { pending = std::move(job); }
#include "cut/submit_queue.inc"
}
using namespace submission;

TEST_CASE("each submission carries the state of when the game made it") {
    const uint64_t commands = 123;
    live = 10, headset::newest = 0.1f, stereo::newest = {4};
    submit_q(&commands, 1, 7);
    CHECK(unseen_shares.last == 0.1f);
    CHECK_MESSAGE(stereo::last.pose == 4, "the submission is drawn with its own frame's eyes");
    CHECK((at_once.words[0] == 10 && at_once.words[1] == 11));
    ordered = false, live = 20;
    submit_q(&commands, 1, 7);
    CHECK(at_once.words[0] == 20);
    asynchronous = true, live = 30;
    submit_q(&commands, 1, 7);
    const Job first = std::move(pending);
    headset::newest = 0.2f;
    submit_q(&commands, 1, 7);
    CHECK((first.left_out == 0.1f && pending.left_out == 0.2f));   // (each with its own frame's head)
    CHECK((first.snapshot.package.words[0] == 30 && first.handles[0] == commands));
    CHECK((pending.snapshot.package.words[0] == 130 && asked == 4));
}

TEST_CASE("a queued or resumed submission is given what it was made with") {
    const std::string replay = read_repo_file("gpu/vk/vk_replay.cpp"), draw = read_repo_file("gpu/vk/vk_draw.cpp");
    CHECK_FALSE(src_has(src_block(draw, "void vrs_dispatch_adaptive("), "host->focal_state"));
    const std::string cap_focal = src_block(replay, "FocalSnapshot capture_focal_state(");
    const std::string want_focal = src_block(draw, "bool vrs_focal_capture_wanted(");
    CHECK(src_has(cap_focal, "snapshot.chain = host->longshot_chain()"));
    CHECK(src_has(src_block(replay, "void replay("), "grapple_parts = snapshot.focal_state.chain;"));
    CHECK_FALSE(src_has(draw, "host->longshot_chain()"));
    CHECK((src_has(cap_focal, "vrs_focal_capture_wanted()") && src_has(cap_focal, "g_focal_cut_gen")));
    CHECK((src_has(want_focal, "dev.vrs_attach_storage") && src_has(want_focal, "dev.push_descriptor")));
    const struct { std::string text; std::vector<const char*> has; } sites[] = {
        {src_block(replay, "void submit_q("), {"submit_job(h, value, queue, snapshot)", "do_submit(handles, n, snapshot)", "j.snapshot = capture_snapshot()"}},
        {src_block(replay, "bool run_submit("), {"q.snapshot = snapshot", "snapshot, may_stop);"}},
        {src_block(replay, "void resume_queue("), {"q.snapshot, q.cb", "s.snapshot, 0"}},
    };
    for (const auto& s : sites)
        for (const char* n : s.has) CHECK_MESSAGE(src_has(s.text, n), n);
}
