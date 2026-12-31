// End-of-session stutter summary (gpu/vk/session_summary.h + vk_replay.cpp gpu_time_collect, cut): top-3 worst
// frame ms (unknown ranks on short sessions, interval label), invalid values ignored, newly compiled play-file
// pipelines, lowest free RAM (including 0 MB vs unknown), peak GPU ms recorded directly in gpu_time_collect()
// (including peaks after the last complete 120-frame window), distinct prefix.
#include "session_summary.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>
#include <string>

namespace {
constexpr int kRecordings = 4;
using VkQueryPool = void*;
using VkDevice = void*;
constexpr int VK_SUCCESS = 0;
constexpr int VK_QUERY_RESULT_64_BIT = 1;

struct Recording { int slot = 0; uint64_t value = 0; };
struct DevProps { struct Limits { float timestampPeriod = 1.0f; } limits; };
struct Dev { VkDevice device = nullptr; DevProps props; } dev;

VkQueryPool ts_pool = (VkQueryPool)1;
bool ts_pending[kRecordings] = {};
int64_t st_gpu_ns = 0, st_gpu_max_ns = 0;
int rec_mc_mode[kRecordings] = {-1, -1, -1, -1};
int64_t st_gpu_mc_ns[3] = {};
int64_t gtl_submit_ns[kRecordings] = {};
uint64_t fake_ts[2] = {};
bool fake_read_ok = true;
lsvk::SessionSummary* active_summary = nullptr;

int vkGetQueryPoolResults(VkDevice, VkQueryPool, uint32_t, uint32_t, size_t, void* data, size_t, int) {
    if (!fake_read_ok) return -1;
    auto* out = static_cast<uint64_t*>(data);
    out[0] = fake_ts[0];
    out[1] = fake_ts[1];
    return VK_SUCCESS;
}
void perf_part_done(int, uint64_t, uint64_t) {}
void fo_collect(const Recording&, const uint64_t*) {}
bool gtl_on() { return false; }
void gtl_line(char, uint64_t, int64_t, int64_t, int64_t, int) {}
void session_summary_note_gpu_ms(double ms) {
    if (active_summary) active_summary->note_gpu_ms(ms);
}

#include "cut/gpu_time_collect_summary.inc"
} // namespace

TEST_CASE("SessionSummary tracks top 3 worst frames, ignores invalid samples, and keeps distinct log prefix") {
    lsvk::SessionSummary s;
    s.note_frame_ms(16.6);
    s.note_frame_ms(std::numeric_limits<double>::quiet_NaN());
    s.note_frame_ms(std::numeric_limits<double>::infinity());
    s.note_frame_ms(-5.0);
    s.note_frame_ms(0.0);
    s.note_frame_ms(120.4);
    s.note_frame_ms(45.2);
    s.note_frame_ms(88.9);
    s.note_frame_ms(120.4); // tie kept in top 3
    s.note_gpu_ms(14.5);
    s.note_gpu_ms(38.2);
    s.note_gpu_ms(22.0);
    s.note_gpu_ms(std::numeric_limits<double>::quiet_NaN());
    s.note_avail_phys_mb(4096);
    s.note_avail_phys_mb(1536);
    s.note_avail_phys_mb(2048);

    char out[4][160];
    s.format_lines(out, 17);
    CHECK(s.frames == 5);
    CHECK(std::string(out[0]) == "vk: session summary: worst frames (ms): 120.4, 120.4, 88.9 (over 5 intervals)");
    CHECK(std::string(out[1]) == "vk: session summary: newly compiled play-file pipelines: 17");
    CHECK(std::string(out[2]) == "vk: session summary: lowest free RAM: 1536 MB");
    CHECK(std::string(out[3]) == "vk: session summary: longest GPU submission: 38.2 ms");
    for (const auto& l : out) {
        CHECK(std::string(l).rfind("vk: session summary: ", 0) == 0);
        CHECK(std::string(l).rfind("vk: the PC's memory:", 0) != 0);
    }
}

TEST_CASE("SessionSummary prints unknown for unavailable ranks in short sessions") {
    lsvk::SessionSummary s;
    char out[4][160];
    s.format_lines(out, 0);
    CHECK(std::string(out[0]) == "vk: session summary: worst frames (ms): unknown, unknown, unknown (over 0 intervals)");

    s.note_frame_ms(42.5);
    s.format_lines(out, 0);
    CHECK(std::string(out[0]) == "vk: session summary: worst frames (ms): 42.5, unknown, unknown (over 1 intervals)");

    s.note_frame_ms(88.9);
    s.format_lines(out, 0);
    CHECK(std::string(out[0]) == "vk: session summary: worst frames (ms): 88.9, 42.5, unknown (over 2 intervals)");
}

TEST_CASE("SessionSummary distinguishes unknown from 0 MB free RAM and zero GPU time") {
    lsvk::SessionSummary s;
    char out[4][160];
    s.format_lines(out, 0);
    CHECK(std::string(out[2]) == "vk: session summary: lowest free RAM: unknown");
    CHECK(std::string(out[3]) == "vk: session summary: longest GPU submission: unknown");

    s.note_avail_phys_mb(0);
    s.format_lines(out, 0);
    CHECK(std::string(out[2]) == "vk: session summary: lowest free RAM: 0 MB");
}

TEST_CASE("gpu_time_collect records GPU submission peaks in short sessions and final partial windows") {
    lsvk::SessionSummary s;
    active_summary = &s;
    st_gpu_ns = 0;
    st_gpu_max_ns = 0;
    dev.props.limits.timestampPeriod = 1.0f;
    fake_read_ok = true;

    Recording r{0, 1};
    // Complete first window peak (18.0 ms), then simulate the 120-frame report resetting st_gpu_max_ns.
    fake_ts[0] = 0;
    fake_ts[1] = 18000000ULL;
    ts_pending[0] = true;
    gpu_time_collect(r);
    CHECK(st_gpu_ns == 18000000LL);
    CHECK(st_gpu_max_ns == 18000000LL);
    st_gpu_max_ns = 0;

    // Peak in the final partial window (95.5 ms) with no subsequent 120-frame report.
    fake_ts[0] = 1000000ULL;
    fake_ts[1] = 96500000ULL;
    ts_pending[0] = true;
    gpu_time_collect(r);

    active_summary = nullptr;
    char out[4][160];
    s.format_lines(out, 0);
    CHECK(std::string(out[3]) == "vk: session summary: longest GPU submission: 95.5 ms");
}
