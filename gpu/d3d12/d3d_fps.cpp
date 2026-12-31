// (longshot) The frame statistics on Direct3D 12: the FPS counter is the game's fps-counter mod (longshot/stats), which reads
// LsVkRenderer.frame_stats and frame_samples (game/settings_caps.h LsFrameStats, LsStatsColumn). The Vulkan back end answers
// them from gpu/vk/vk_fps.cpp's ring and vk_stats.cpp, built on its own internals; this file is the same answers for this back
// end, on the same ring and rules (gpu/vk/fps_stats.h: the frames, their summaries, the 1% low, the graph's slots, the target
// frame time):
//   - a frame ends at the game's present (fps_presented, d3d_api.cpp), its time present to present, split as vk_fps.cpp splits
//     it: the renderer's part this back end's entries on the presenting thread (FpsRender, d3d_api.cpp) less the waits in them
//     (FpsWait, by kind), the host's sleeps, the fence waits of the game's other threads, the game's the rest; the GPU's time
//     from this back end's timestamps (gpu_time_total). Measured while the Breakdown shows or the frame trace runs;
//   - the render thread is the watcher (d3d_replay.cpp): what a signal of the game's left it to replay, its waits for the GPU,
//     and its waits for work;
//   - the frames shown beside the game's: XeSS-FG's made frames (options_note_made_frames, d3d_xefg.cpp);
//   - the numbers worked out when the mod asks (about four times a second), not each present.
// The performance summary (perf_report.cpp) is not written.
#include "d3d_draw.h"
#include "d3d_internal.h"
#include "d3d_options.h"
#include "d3d_xefg.h"

#include "../vk/fps_stats.h"
#include "../vk/upscale_route.h"
#include "../vk/vk_fps.h"
#include "../vk/perf_report.h"
#include "../vk/vk_progress.h"   // (version_text)
#include "../../game/game.h"   // (game/settings_caps.h)

#include <intrin.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <string>

namespace lsvk {

std::atomic<int> fps_level_now{0};
std::atomic<bool> perf_measure{false};
const bool fps_traced = getenv("RX_VK_FRAME_TRACE") && atoi(getenv("RX_VK_FRAME_TRACE"));

int64_t fps_clock() {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
}

namespace {
namespace fs = fps_stats;
std::mutex ring_mu;
fs::Ring<fs::kRing> ring;   // (ring_mu)
struct ThreadTimes {   // (as vk_fps.cpp's)
    int64_t render = 0;   // (in the renderer's entries, their waits taken out)
    int64_t wait[fs::kParts] = {};
    int64_t waits = 0;    // (every wait: what an entry takes out)
    int depth = 0;        // (entries open: only the outermost counts)
    bool presenter = false;          // (the thread that presents, whose frame is split)
    int gpu_kind = fs::kGpuWait;     // (what a GPU wait on it is now, FpsFenceWait)
};
thread_local ThreadTimes tt;
std::atomic<int64_t> other_wait[2];   // (the fence waits of the game's other threads: kWaitRender's, kWaitGpu's)
std::atomic<int64_t> rt_wait[fs::kRtParts];   // (the watcher's waits by kind)
std::atomic<int64_t> rt_idle_at{0};   // (its wait for work going on now: when it began, 0 none)
std::atomic<bool> rt_running{false};
thread_local bool on_render_thread = false;
std::atomic<int> made_last{0};       // (XeSS-FG's made frames at the last present: shown beside the game's)
uint8_t made_of[fs::kRing];          // (ring_mu) those of each frame of the ring, at the frame's place in it

/// (ring_mu held) The frames made beside the newest `frames` of the ring: counted over the window the game's are, as a present
/// XeSS-FG makes none for (no depth and motion, a camera cut) shows the game's alone
int made_beside(int frames) {
    int n = 0;
    for (int i = 0; i < std::min(frames, ring.size()); i++) n += made_of[(ring.pushed - 1 - (uint64_t)i) & (fs::kRing - 1)];
    return n;
}

/// The watcher's waits of a kind so far, the one for work going on now up to `now`: it may wait for many frames in a row, when
/// no signal leaves it anything, and those would show as its work
int64_t rt_waited_by(int kind, int64_t now) {
    const int64_t at = kind == fs::kRtIdle ? rt_idle_at.load() : 0;   // (first: one that ends meanwhile is in the sum below too,
    const int64_t sum = rt_wait[kind].load();                         //  and the next frame's takes it back)
    return sum + (at ? std::max<int64_t>(0, now - at) : 0);
}

/// The counters a frame's part comes from, at a present
struct Counters {
    int64_t render = 0, wait[fs::kParts] = {}, other[2] = {}, slept[2] = {}, gpu = 0, rt[fs::kRtParts] = {}, pipes = 0, left = 0;
};
Counters counters_now(int64_t now) {
    Counters c;
    c.render = tt.render, c.gpu = d3d::gpu_time_total();
    for (int p = 0; p < fs::kParts; p++) c.wait[p] = tt.wait[p];
    for (int k = 0; k < 2; k++) c.other[k] = other_wait[k].load(std::memory_order_relaxed);
    if (d3d::host && d3d::host->slept_ns) d3d::host->slept_ns(c.slept);
    for (int k = fs::kRtGpu; k < fs::kRtParts; k++) c.rt[k] = rt_waited_by(k, now);
    const d3d::WorkTotals w = d3d::work_totals();   // (the driver's own compiles: the pipeline store's blobs are not shaders built)
    c.pipes = w.n[d3d::kWorkPipeline] + w.n[d3d::kWorkCompute];
    c.left = w.n[d3d::kWorkLeftPending] + w.n[d3d::kWorkLeftDispatch] + w.n[d3d::kWorkLeftMesh];
    return c;
}

/// f's parts, from the counters at its two presents
void parts_of(fs::Frame& f, double ms, const Counters& a, const Counters& b) {
    const auto d = [](int64_t to, int64_t from) { return (double)std::max<int64_t>(to - from, 0) / 1e6; };
    const auto w = [&](int p) { return d(b.wait[p], a.wait[p]); };
    fs::split(f, ms, d(b.render, a.render), w(fs::kGpuWait) + d(b.slept[0], a.slept[0]), w(fs::kPace) + d(b.slept[1], a.slept[1]),
              w(fs::kWaitRender), w(fs::kWaitGpu), d(b.other[0], a.other[0]), d(b.other[1], a.other[1]), w(fs::kWaitMain));
    f.gpu_ms = (float)d(b.gpu, a.gpu);
    if (rt_running.load(std::memory_order_relaxed)) {
        double waits = 0;
        for (int k = fs::kRtGpu; k < fs::kRtParts; k++) waits += f.rt[k] = (float)std::min(ms, d(b.rt[k], a.rt[k]));
        const double scale = waits > ms && waits > 0 ? ms / waits : 1.0;
        for (int k = fs::kRtGpu; k < fs::kRtParts; k++) f.rt[k] = (float)(f.rt[k] * scale);
        f.rt[fs::kRtWork] = (float)std::max(0.0, ms - waits * scale);
    }
    f.pipelines = (uint16_t)std::clamp<int64_t>(b.pipes - a.pipes, 0, 65535);
    f.left_out = (uint16_t)std::clamp<int64_t>(b.left - a.left, 0, 65535);
}
}  // namespace

void fps_presented() {
    static int64_t last_at = 0;
    static Counters last;
    static bool measured = false;   // (last is the last present's: the parts from the Breakdown's first whole frame on)
    tt.presenter = true;
    const bool breakdown = fps_breakdown_on();
    {   // (the host times its sleeps only while they show: told when that changes)
        static bool told = false;
        if (breakdown != told && d3d::host && d3d::host->fps_timing) d3d::host->fps_timing(breakdown), told = breakdown;
    }
    const int64_t now = fps_clock();
    Counters c;
    if (breakdown) c = counters_now(now);
    if (last_at && now > last_at) {
        fs::Frame f;
        f.at_ns = now, f.ms = (float)((now - last_at) / 1e6);
        if (breakdown && measured) parts_of(f, (now - last_at) / 1e6, last, c);
        const int made = d3d::xefg_making() ? made_last.load(std::memory_order_relaxed) : 0;
        std::lock_guard<std::mutex> lk(ring_mu);
        made_of[ring.pushed & (fs::kRing - 1)] = (uint8_t)std::min(made, 255);
        ring.push(f);
    }
    last_at = now, last = c, measured = breakdown;
}
void fps_hold_gap() {}
fps_stats::Frame fps_last_frame() {
    std::lock_guard<std::mutex> lk(ring_mu);
    return ring.size() ? ring.back(0) : fs::Frame{};
}
void fps_wait(int part, int64_t ns) {
    if (ns <= 0 || part < 0 || part >= fs::kParts) return;
    if ((part == fs::kWaitRender || part == fs::kWaitGpu) && !tt.presenter) {
        other_wait[part == fs::kWaitGpu].fetch_add(ns, std::memory_order_relaxed);
        return;
    }
    tt.wait[part] += ns, tt.waits += ns;
}
int fps_gpu_wait_kind() { return tt.gpu_kind; }
void fps_render_thread() { on_render_thread = true, rt_running.store(true); }
bool fps_render_thread_on() { return rt_running.load(std::memory_order_relaxed); }
void fps_rt_wait_sum() {}
int64_t fps_rt_waited() { return 0; }
int64_t fps_rt_waited(int) { return 0; }
// (timed whatever the counter shows: a wait for work may have begun before the Breakdown was asked for)
FpsRtWait::FpsRtWait(int k) : kind(k), t0(0), lane(k > fs::kRtWork && k < fs::kRtParts && on_render_thread) {
    if (!lane) return;
    t0 = fps_clock();
    if (kind == fs::kRtIdle) rt_idle_at.store(t0);
}
FpsRtWait::~FpsRtWait() {
    if (!lane) return;
    rt_wait[kind].fetch_add(fps_clock() - t0);
    if (kind == fs::kRtIdle) rt_idle_at.store(0);
}
FpsFenceWait::FpsFenceWait(bool recorded) : saved(tt.gpu_kind) { tt.gpu_kind = recorded ? fs::kWaitGpu : fs::kWaitRender; }
FpsFenceWait::~FpsFenceWait() { tt.gpu_kind = saved; }
FpsRender::FpsRender() : on(fps_breakdown_on()) {
    if (!on || tt.depth++) return;
    t0 = fps_clock(), w0 = tt.waits;
}
FpsRender::~FpsRender() {
    if (!on || --tt.depth) return;
    tt.render += fps_clock() - t0 - (tt.waits - w0);
}
bool perf_report_init() { return false; }
void perf_frame(const fps_stats::Frame&, double, int64_t) {}
void perf_event(int) {}
void perf_report_final(int) {}

}  // namespace lsvk

namespace d3d {

namespace {
std::mutex counts_mu;
DevCounts counts_last;   // (counts_mu)
}  // namespace

void dev_counts_note() {
    DevCounts c;
    draw_counts(&c.passes, &c.back_bytes);
    textures_held(&c.textures, &c.texture_bytes);
    std::lock_guard<std::mutex> lk(counts_mu);
    counts_last = c;
}
DevCounts dev_counts() {
    std::lock_guard<std::mutex> lk(counts_mu);
    return counts_last;
}

void options_note_made_frames(int n) { lsvk::made_last.store(std::max(0, n), std::memory_order_relaxed); }

namespace {
namespace fs = lsvk::fps_stats;
namespace ur = lsvk::upscaler_rows;

void put(char* out, size_t n, const std::string& t) {
    size_t k = std::min(t.size(), n - 1);
    while (k > 0 && k < t.size() && ((unsigned char)t[k] & 0xC0) == 0x80) k--;
    memcpy(out, t.data(), k);
    out[k] = 0;
}

/// The processor's name without its marks, clock and core count (vk_stats.cpp hardware_cpu_name's rules)
std::string cpu_text() {
    int v[4];
    unsigned r[12] = {};
    __cpuid(v, (int)0x80000000);
    if ((unsigned)v[0] < 0x80000004u) return "";
    for (unsigned k = 0; k < 3; k++) {
        __cpuid(v, (int)(0x80000002u + k));
        for (int j = 0; j < 4; j++) r[k * 4 + j] = (unsigned)v[j];
    }
    char name[49] = {};
    memcpy(name, r, 48);
    std::string t = name;
    for (const char* mark : {"(R)", "(TM)", "(tm)"})
        for (size_t at; (at = t.find(mark)) != std::string::npos;) t.erase(at, strlen(mark));
    if (const size_t at = t.find(" @ "); at != std::string::npos) t.erase(at);
    for (const char* end : {" Processor", " CPU"}) {
        while (!t.empty() && t.back() == ' ') t.pop_back();
        const size_t n = strlen(end);
        if (t.size() > n && t.compare(t.size() - n, n, end) == 0) t.erase(t.size() - n);
    }
    if (const size_t sp = t.rfind(' '); sp != std::string::npos && t.size() > 5 && t.compare(t.size() - 5, 5, "-Core") == 0)
        t.erase(sp);
    std::string out;
    for (char ch : t)
        if (ch != ' ' || (!out.empty() && out.back() != ' ')) out += ch;
    while (!out.empty() && out.back() == ' ') out.pop_back();
    return out;
}

/// The GPU's name without its marks (vk_stats.cpp hardware_gpu_name's)
std::string gpu_text() {
    std::string t = dev.name;
    for (const char* mark : {"(R)", "(TM)", "(tm)"})
        for (size_t at; (at = t.find(mark)) != std::string::npos;) t.erase(at, strlen(mark));
    while (!t.empty() && t.back() == ' ') t.pop_back();
    return t;
}

/// The driver as its maker numbers it (#2040's driver_label): NVIDIA's 581.57 out of 32.0.15.8157, Intel's 101.9175 out of
/// 32.0.101.9175, then Direct3D 12
std::string driver_text() {
    unsigned a = 0, b = 0, c = 0, d = 0;
    char end = 0;
    const char* who = dev.vendor == 0x10de ? "NVIDIA" : dev.vendor == 0x8086 ? "Intel" : dev.vendor == 0x1002 ? "AMD" : "";
    char out[96];
    if (sscanf(dev.driver.c_str(), "%u.%u.%u.%u%c", &a, &b, &c, &d, &end) != 4 || c > 99999 || d > 99999)
        snprintf(out, sizeof out, "%s%s%s", who, *who ? " " : "", dev.driver.empty() ? "?" : dev.driver.c_str());
    else if (dev.vendor == 0x10de) {
        const unsigned n = (c % 10) * 10000 + d;
        snprintf(out, sizeof out, "NVIDIA %u.%02u", n / 100, n % 100);
    } else {
        snprintf(out, sizeof out, "%s%s%u.%u", who, *who ? " " : "", c, d);
    }
    return std::string(out) + ", Direct3D 12";
}

/// The FPS counter's target frame time, ms: the Game frame rate cap's (HOS_FPS_MAX over it), or the display's refresh with
/// V-Sync On and no frame generation when that is slower (vk_stats.cpp fps_target_ms)
double target_ms() {
    static const int env_max = getenv("HOS_FPS_MAX") ? std::max(1, atoi(getenv("HOS_FPS_MAX"))) : 0;
    const LsSettings& s = settings_now();
    const int cap = fs::cap_rate(s.frame_rate_cap, env_max, s.frame_rate_cap_custom);
    const bool fifo = s.vsync == 1 && !xefg_making();
    return fs::target_ms_for(cap, fifo, fifo ? (display_mhz() + 500) / 1000 : 0);
}

/// The Dev lines (vk_stats.cpp fps_texts'): this back end's counters, worked out anew each half second over the frames
/// presented since, and the same lines to every reader in between (ring_mu held)
void dev_lines(int64_t now, LsFrameStats* out) {
    static char t[fs::kDevLines][32];
    static bool over = false;
    static int64_t at = 0, last[8] = {};
    if (!at || now - at >= fs::kSecond / 2 || now < at) {
        const WorkTotals w = work_totals();
        const DevCounts d = dev_counts();
        const int64_t dispatches = dispatches_recorded();
        int64_t drawn = 0;
        draw_stats(&drawn, nullptr, nullptr, nullptr);   // (a dispatch is counted drawn too)
        const int64_t counts[8] = {drawn - dispatches, dispatches, d.passes, draws_skipped(), w.amount[kWorkUpload],
                                   w.ns[kWorkRingWait] + w.ns[kWorkSlotWait], submit_ns(), d.back_bytes};
        const bool first = !at || now < at || now - at > 2 * fs::kSecond;   // (Dev just chosen again: no stretch from before)
        const double seconds = first ? 0 : (double)(now - at) / fs::kSecond;
        const int frames = first ? 0 : fs::summarize(lsvk::ring, now, now - at, 0).frames;
        const auto moved = [&](int i) { return counts[i] - last[i]; };
        uint64_t used = 0, allowed = 0;
        Ref<IDXGIAdapter3> a3;
        DXGI_QUERY_VIDEO_MEMORY_INFO local{};
        const bool known = dev.adapter && SUCCEEDED(dev.adapter->QueryInterface(IID_PPV_ARGS(a3.put()))) &&
                           SUCCEEDED(a3->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &local));
        if (known) used = local.CurrentUsage, allowed = local.Budget;
        over = known && allowed && used > allowed;
        fs::vram_line(t[fs::kVram], sizeof t[0], used, allowed, known);
        fs::textures_line(t[fs::kTextures], sizeof t[0], d.textures, d.texture_bytes);
        fs::per_frame_line(t[fs::kDraws], sizeof t[0], moved(0), frames);
        fs::per_frame_line(t[fs::kDispatches], sizeof t[0], moved(1), frames);
        fs::per_frame_line(t[fs::kPasses], sizeof t[0], moved(2), frames);
        fs::per_frame_line(t[fs::kSkipped], sizeof t[0], moved(3), frames);
        fs::rate_line(t[fs::kUploads], sizeof t[0], moved(4), seconds);
        // (every pipeline made, the store's among them, as the Vulkan line counts those its cache gave)
        snprintf(t[fs::kPipelines], sizeof t[0], "%lld",
                 (long long)(w.n[kWorkPipeline] + w.n[kWorkCompute] + w.n[kWorkStored]));
        const auto per_frame = [&](int line, int64_t n, double unit, const char* fmt) {
            if (frames > 0) snprintf(t[line], sizeof t[0], fmt, (double)n / unit / frames);
            else snprintf(t[line], sizeof t[0], "-");
        };
        per_frame(fs::kSlotWait, moved(5), 1e6, "%.2f ms");
        per_frame(fs::kQueueSubmit, moved(6), 1e6, "%.2f ms");
        per_frame(fs::kWriteBack, moved(7), 1048576.0, "%.1f MB");
        at = now;
        std::copy(std::begin(counts), std::end(counts), last);
    }
    static_assert(sizeof out->dev == sizeof t);
    std::memcpy(out->dev, t, sizeof t);
    out->vram_over = over;
}

/// The footer's render size and upscaler (vk_stats.cpp fps_render_lines): the gameplay upscale as it was last drawn
/// (d3d_draw.cpp upscale_stub) within the last half second, and the Upscaler row's choice
void render_lines(std::string out[2]) {
    lsvk::upscale_route::Sample r;
    const bool drawn = lsvk::upscale_route::latest(&r, fs::kSecond / 2);
    const LsSettings& s = settings_now();
    const int asked = options_fsr3() ? (int)ur::FSR3 : options_xess() ? (int)ur::XESS : (int)s.dlss;
    lsvk::upscale_route::footer_lines(drawn ? &r : nullptr, std::clamp(asked, 0, ur::kUpscalers - 1), s.resolution, out);
}

}  // namespace

int stats_fill(LsFrameStats* out, int detail) {
    if (!out) return 0;
    *out = LsFrameStats{};
    out->size = sizeof *out;
    out->layout = LS_CAPS_LAYOUT;
    // (the level the answer is at: the most any reader asked within the last second, as gpu/vk/vk_stats.cpp: the graph's
    //  and the footer's reads ask with 0, "nothing more", and still want the counter's columns and names)
    static std::atomic<int> asked{0};
    static std::atomic<int> held{0};             // (what the second before asked)
    static std::atomic<int64_t> window_at{0};
    const int64_t now = lsvk::fps_clock();
    if (int64_t at = window_at.load(std::memory_order_relaxed);
        (now - at >= fs::kSecond || now < at) && window_at.compare_exchange_strong(at, now, std::memory_order_relaxed))
        held.store(asked.exchange(0, std::memory_order_relaxed), std::memory_order_relaxed);
    if (detail > 0) {
        int was = asked.load(std::memory_order_relaxed), want;
        do want = std::max(was & 15, detail & 15) | ((was | detail) & LS_STATS_RENDER);
        while (want != was && !asked.compare_exchange_weak(was, want, std::memory_order_relaxed));
    }
    const int a = asked.load(std::memory_order_relaxed), h = held.load(std::memory_order_relaxed);
    const int level = fs::level_of(std::max(a & 15, h & 15));
    out->detail = (uint32_t)(level | ((a | h) & LS_STATS_RENDER));
    lsvk::fps_level_now.store(level, std::memory_order_relaxed);
    std::lock_guard<std::mutex> lk(lsvk::ring_mu);
    const fs::Summary half = fs::summarize(lsvk::ring, now, fs::kSecond / 2, level >= fs::kFrameTime ? fs::kLowWindow : 0);
    const int made = lsvk::made_beside(half.frames);
    out->framegen = made > 0;
    out->game_fps = half.frames / 0.5;
    out->fps = (half.frames + made) / 0.5;
    if (out->framegen) put(out->framegen_by, sizeof out->framegen_by, "XeSS FG");
    out->target_ms = target_ms();
    if (level >= fs::kFrameTime) {
        out->frames = (uint32_t)half.frames;
        out->frame_ms = half.frames ? half.avg_ms : 0;
        out->low_fps = half.low_fps;
    }
    if (level >= fs::kBreakdown) {
        static_assert(LS_STATS_PARTS == fs::kParts && LS_STATS_RT_PARTS == fs::kRtParts && LS_STATS_DEV_LINES == fs::kDevLines);
        for (int p = 0; p < fs::kParts; p++) out->part[p] = half.part[p];
        out->gpu_ms = half.gpu_ms;
        for (int k = 0; k < fs::kRtParts; k++) out->rt[k] = half.rt[k];
        out->render_thread = half.rt[fs::kRtWork] + half.rt[fs::kRtGpu] + half.rt[fs::kRtIdle] > 0;
        const fs::Summary graph = fs::summarize(lsvk::ring, now, fs::kGraphWindow, 0);
        out->shaders_built = graph.pipelines, out->draws_left_out = graph.left_out;
    }
    if (level >= fs::kDev) dev_lines(now, out);
    if (level >= fs::kGraph) {
        int col[LS_STATS_COLUMNS];
        bool mark[LS_STATS_COLUMNS];
        fs::columns(lsvk::ring, now, fs::kGraphWindow, LS_STATS_COLUMNS, col, mark, &out->scroll);
        const int64_t host_now = host && host->now_ns ? host->now_ns() : 0;
        const int64_t span = fs::kGraphWindow / LS_STATS_COLUMNS, offset = host_now - now;
        out->slot_ns = host_now ? now / span * span + offset : 0;
        for (int i = 0; i < LS_STATS_COLUMNS; i++) {
            LsStatsColumn& c = out->columns[i];
            if (col[i] < 0) continue;
            const fs::Frame& f = lsvk::ring.back(col[i]);
            c.at_ns = f.at_ns + offset, c.ms = f.ms, c.marked = mark[i];
            for (int p = 0; p < fs::kParts; p++) c.part[p] = f.part[p];
            for (int k = 0; k < fs::kRtParts; k++) c.rt[k] = f.rt[k];
        }
    }
    static std::string version, cpu, gpu, driver;
    if (version.empty() && host && host->perf_info) {
        char map[8];
        int64_t movie[5];
        float pose[5];
        int has = 0;
        if (const char* v = host->perf_info(map, sizeof map, movie, pose, &has)) version = "Longshot " + lsvk::version_text(v);
        cpu = cpu_text(), gpu = gpu_text(), driver = driver_text();
    }
    put(out->version, sizeof out->version, version);
    put(out->cpu, sizeof out->cpu, cpu);
    put(out->gpu, sizeof out->gpu, gpu);
    put(out->driver, sizeof out->driver, driver);
    if (out->detail & LS_STATS_RENDER) {
        std::string lines[2];
        render_lines(lines);
        for (int i = 0; i < 2; i++) put(out->render[i], sizeof out->render[i], lines[i]);
    }
    // (the log: the first ask, and the first answer with a rate, so a counter that never shows says which side it is)
    static std::atomic<int> told{0};
    int was = told.load(std::memory_order_relaxed);
    if (was < 2 && (was == 0 || out->fps > 0) && told.compare_exchange_strong(was, was + 1))
        logf("d3d12: the frame statistics %s (level %d): %.1f fps, %d frames in the ring", was ? "give a rate" : "asked",
             level, out->fps, lsvk::ring.size());
    return 1;
}

int samples_fill(LsStatsColumn* out, int cap, int64_t since_ns) {
    if (!out || cap <= 0 || !host || !host->now_ns) return 0;
    const int64_t now = lsvk::fps_clock(), off = host->now_ns() - now, since = since_ns - off;
    std::lock_guard<std::mutex> lk(lsvk::ring_mu);
    int n = 0;   // (the newest first, back from now, then turned oldest first)
    for (int i = 0; i < lsvk::ring.size() && n < std::min(cap, LS_STATS_SAMPLES); i++) {
        const fs::Frame& f = lsvk::ring.back(i);
        if (f.at_ns <= since || now - f.at_ns > 4 * fs::kSecond) break;
        LsStatsColumn& c = out[n++];
        c = LsStatsColumn{};
        c.at_ns = f.at_ns + off, c.ms = f.ms, c.marked = f.pipelines || f.left_out;
        for (int p = 0; p < fs::kParts; p++) c.part[p] = f.part[p];
        for (int k = 0; k < fs::kRtParts; k++) c.rt[k] = f.rt[k];
    }
    std::reverse(out, out + n);
    return n;
}

}  // namespace d3d
