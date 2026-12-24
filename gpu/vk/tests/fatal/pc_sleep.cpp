// gpu/vk/pc_sleep.h (issues 3582, 3906, 3978, 4104): the log says how long ago the PC restarted and how much of that it slept; a
// sleep or hibernation while the game runs is said once, a stall never; and a report says how long before it the PC woke.
#include "check.h"
#include "gpu/vk/pc_sleep.h"
#include "src_rules.h"
#include "std_all.h"
using namespace mkwvk::pc_sleep;

static constexpr int64_t kSec = 1000, kMin = 60 * kSec, kHour = 60 * kMin;

TEST_CASE("the restart's line") {
    CHECK(restart_text({7 * kMin, 0}) == "the PC was last restarted 7 min ago, and has not slept since");
    CHECK(restart_text({50 * kHour, 16}) == "the PC was last restarted 50 h 0 min ago, and has not slept since");   // (the clocks' own steps)
    CHECK(restart_text({50 * kHour, 41 * kHour + 90 * kSec}) ==
          "the PC was last restarted 50 h 0 min ago, and has slept or hibernated for 41 h 1 min of that");
    CHECK(span(12 * kSec + 900) == "12 s");
    CHECK(span(-5) == "0 s");
}

TEST_CASE("a hibernation is said once, the time awake never") {
    Watch w;
    CHECK(w.look({100000, 40000}) == 0);    // (asleep before the start)
    CHECK(w.look({160000, 40000}) == 0);    // (a minute's stall: the PC was awake)
    CHECK(w.look({314000, 191000}) == 151000);
    CHECK(w.look({315000, 191000}) == 0);
    for (int i = 1; i <= 1000; i++) CHECK(w.look({315000 + i * kSec, 191000 + i * 16}) == 0);   // (clocks that drift apart)
}

TEST_CASE("the report's line") {
    Watch w;
    CHECK(w.last_text({100000, 40000}).empty());   // (lost before the first look: nothing known)
    CHECK(w.last_text({101000, 40000}).empty());
    w.look({253000, 191000});
    CHECK(w.last_text({265000, 191000}) == "the PC slept or hibernated for 2 min while the game ran, and woke 12 s ago");
    // (lost before the watch's next look: the sleep is found there)
    CHECK(w.last_text({315000, 240000}) == "the PC slept or hibernated for 49 s while the game ran, and woke 0 s ago");
}

TEST_CASE("no line is taken for the failure's own (host/hos_report_prefixes.h, the builder's bug_report.rs)") {
    Watch w;
    w.look({0, 0});
    for (const std::string& s : {restart_text({kHour, 0}), restart_text({kHour, kMin}), w.last_text({kHour, kMin})}) {
        CHECK_FALSE(s.empty());
        CHECK(s.find("device lost") == std::string::npos);
        CHECK(s.find("FATAL:") == std::string::npos);
    }
}

TEST_CASE("this PC's clocks, and the renderer's use of them") {
    Times t;
    REQUIRE(read(t));
    CHECK(t.up_ms > 0);
    CHECK(t.asleep_ms >= 0);
    CHECK(t.asleep_ms < t.up_ms);
    const std::string replay = read_repo_file("gpu/vk/vk_replay.cpp"), init = read_repo_file("gpu/vk/vk_main.cpp");
    CHECK(src_has(src_block(replay, "static void gpu_work_watch() {"), "pc_sleep::watch().look(t)"));
    CHECK(src_has(src_block(replay, "void gpu_hang_watch_start() {"), "gpu_work_watch();"));
    CHECK(src_has(src_block(init, "static const MkwVkRenderer* init_body(const MkwVkHost* h) {"), "pc_sleep::restart_text(t)"));
}
