// RX_VK_PASS_TIMING's slowest recording (gpu/vk/gprof_slowest.h, issue 2999): a stall inside one span and a GPU that runs slower
// as a whole, which the report's means can't tell apart, and what a report keeps for the next one (nothing).
#include "check.h"
#include "gpu/vk/gprof_slowest.h"

#include "std_all.h"

using namespace mkwvk::gprof_slowest;

namespace {
constexpr double kMs = 1e6;
// (a recording of a fog dispatch, a pass, the upscaler and two barriers: each span's time times all, the fog's its own)
void recording(Slowest& s, double fog_ms, double all) {
    s.span("dispatch fog", fog_ms * kMs);
    s.span("pass scene", 2 * all * kMs);
    s.span("fsr4", 0.8 * all * kMs);
    for (int i = 0; i < 2; i++) s.span("barrier", 0.001 * all * kMs);
    s.recording((fog_ms + 2.802 * all) * kMs);
}
}  // namespace

TEST_CASE("a stall: one span is long, the others take their usual time") {
    Slowest s;
    for (int i = 0; i < 20; i++) recording(s, i == 7 || i == 8 ? 60.5 + i : 0.5, 1);
    const Report r = s.report();
    CHECK(r.ns == doctest::Approx(71.302 * kMs));   // (the slower of the two)
    CHECK(r.spans == 5);
    REQUIRE(r.longs.size() == 1);
    CHECK(r.longs[0].label == "dispatch fog");
    CHECK(r.longs[0].ns == doctest::Approx(68.5 * kMs));
    CHECK(r.longs[0].usual_ns == doctest::Approx(0.5 * kMs));
    CHECK(r.rest_ns == doctest::Approx(r.rest_usual_ns));
    CHECK(r.long_ns + r.rest_ns == doctest::Approx(r.ns));
}

TEST_CASE("slow clocks: every span is longer by the same factor, the short ones too") {
    Slowest s;
    for (int i = 0; i < 20; i++) i == 7 ? recording(s, 5, 10) : recording(s, 0.5, 1);
    const Report r = s.report();
    REQUIRE(r.longs.size() == 3);
    CHECK(r.longs[0].label == "pass scene");   // (the furthest over its usual time first)
    CHECK(r.longs[1].label == "fsr4");
    CHECK(r.longs[2].label == "dispatch fog");
    CHECK(r.long_ns == doctest::Approx(10 * r.long_usual_ns));
    CHECK(r.rest_ns == doctest::Approx(10 * r.rest_usual_ns));   // (the barriers, too short to be long)
}

TEST_CASE("an even run has no long span, and a report leaves nothing for the next") {
    Slowest s;
    CHECK(s.report().ns == 0);
    for (int i = 0; i < 20; i++) recording(s, 0.5, i == 3 ? 1.2 : 1);
    CHECK(s.report().longs.empty());
    recording(s, 0.4, 1);
    const Report r = s.report();
    CHECK(r.ns == doctest::Approx(3.202 * kMs));
    CHECK(r.rest_usual_ns == doctest::Approx(r.rest_ns));   // (its only recording is its usual one)
    // (a recording with no time of its own is never the slowest, and its spans are not the next one's)
    s.span("dispatch fog", 9 * kMs), s.recording(0);
    recording(s, 0.5, 1);
    CHECK(s.report().spans == 5);
}
