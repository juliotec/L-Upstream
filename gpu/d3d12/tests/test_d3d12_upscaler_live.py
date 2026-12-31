"""Intel XeSS and XeSS Frame Generation chosen in the game on the Direct3D 12 back end (docs/d3d12.md section 9): the game's
Upscaler and Frame generation rows, followed while the game runs.

In 4.x the rows are the game's: each change arrives as a settings snapshot (LsVkRenderer.settings_apply, d3d_settings.cpp
settings_take), read where a value is used. The Vulkan back end forgets a failed temporal upscaler when the Upscaler or the
Render resolution changes (gpu/vk/settings/upscaler.cpp: temporal_reset_failure); on Direct3D 12 nothing called
temporal_retry, so a XeSS that failed once stayed the stand-in for the rest of the run, whatever the row did.

Cut out of the sources (d3d_settings.cpp, d3d_temporal.cpp, d3d_xefg.cpp and d3d_fps.cpp's options_note_made_frames) and run
on stand-ins for Intel's libraries and the device (no Windows, no GPU, no Intel DLL), a frame being what the gameplay upscale's
pass does first (d3d_draw.cpp upscale_stub: temporal_follow), a row's change a new snapshot taken:
  - the row at the game's own at the start: Intel's library not asked for; the settings pages' capabilities ask it once
    (d3d_caps.cpp: temporal_probe), on a thread of their own; the row to XeSS: drawn from the next frame; its Native AA in and
    out; the row to Off: XeSS off, its context let go and its four images too, released once each when the GPU is past them,
    the gameplay upscale a plain stretch; to the game's own (no stretch), Off, XeSS again, never asked again; a XeSS failed for
    good: the stand-in, and the snapshot that changes the Upscaler (or the Render resolution) tries XeSS again, one that
    changes neither does not;
  - the row at XeSS's Native AA at the start: asked then, on before the first frame;
  - Intel's library not here: a saved XeSS row stays the stand-in and the start says so;
  - RX_VK_XESS=0: the library not asked for and XeSS not on;
  - the Frame generation row at each present (xefg_present): Off none; Fixed 2x one made frame, 3x two, 8x the most the
    swapchain was made for (three), 4x then not set again, Auto one; Intel's count set only as the row changes; none while a
    screen of the game's holds every input, or for a frame no gameplay upscale gave depth and motion for, or a picture
    format it does not take, again after; the FPS counter's made frames; Off said in the log; an older library without the
    count's call: on at the number it was made for; the log's report every 600 presents only while frames are asked for or
    made; the HUD kept still (Intel's UI composition) only for a frame whose picture without the HUD was given, set only as
    that changes;
  - RX_D3D12_XEFG over the row: 2 makes two frames at the row's Off; 0 none at the row's 3x.

    python -I -B gpu/d3d12/tests/test_d3d12_upscaler_live.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
D3D12 = ROOT / "gpu" / "d3d12"
VK = ROOT / "gpu" / "vk"
GAME = ROOT / "game"
TEMPORAL = D3D12 / "d3d_temporal.cpp"
SETTINGS = D3D12 / "d3d_settings.cpp"
XEFG = D3D12 / "d3d_xefg.cpp"
PLUGIN = D3D12 / "xefg_plugin.h"
FPS = D3D12 / "d3d_fps.cpp"
CAPS = D3D12 / "d3d_caps.cpp"

# (each run: its name, what it sets; the checks' own environment has neither switch)
RUNS = [("row", {}), ("retry", {}), ("start", {}), ("absent", {}), ("env-off", {"RX_VK_XESS": "0"}), ("fg", {}), ("scale", {}),
        ("fg-env2", {"RX_D3D12_XEFG": "2"}), ("fg-env0", {"RX_D3D12_XEFG": "0"})]

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#include "settings_abi.h"
#include "upscaler_rows.h"
#include "xess_rules.h"

namespace Shader::Backend::SPIRV {
uint32_t task_mesh_cap = 0;
}
// ---- the Vulkan back end's own (stand-ins): the FPS counter's made frames, the chain's jitter and camera
namespace lsvk {
std::atomic<int> made_last{0};
struct TemporalJitter {};
namespace scene_camera {
struct Camera {
    float m[4]{};
};
}  // namespace scene_camera
}  // namespace lsvk

// ---- the back end's, as its headers declare them
namespace d3d {
extern std::atomic<bool> temporal_on;
int settings_take(const LsSettings* now, const LsSettings* at_start);
const LsSettings& settings_now();
bool options_xess();
bool options_xess_native();
bool options_fsr3();
bool options_upscaler_off();
bool options_menu_open();
bool options_framegen_env();
int options_framegen();
int options_render_scale();
float options_texture_bias();
float texture_bias_of_rows();
void options_note_made_frames(int n);
void temporal_probe();
int temporal_xess_here();
bool temporal_xess_runs();
void temporal_retry();
bool temporal_fsr3_runs();
bool temporal_draws();
void temporal_start();
void temporal_follow();
bool temporal_stretch();
bool temporal_full_scale();
void actor_forget() {}   // (the characters' motion let go: d3d_actor.cpp)
bool xefg_making();
void xefg_present(uint32_t id, bool picture_ok);
void xefg_presented();

// ---- a screen of the game's holding every input (d3d_ui.cpp ui_modal), stood in for
std::atomic<bool> modal{false};
bool ui_modal() { return modal.load(); }

@log_and_devices@
// ---- the player's settings (d3d_settings.cpp, cut)
namespace {
@settings_state@
}  // namespace
@settings_fns@
@bias_fn@
@note_made@

// ---- the frame chain's state and its following of the row (d3d_temporal.cpp, cut)
@temporal_on@
@native@
@here@
@retry@
@image@
@scene@
@engine@
@chain@
@st@
@fsr3_on@
@engine_name@
@release_retired@
@let_go@
@stop@
@probe_now@
@temporal_probe@
@temporal_xess_here@
@temporal_xess_runs@
@temporal_retry@
@temporal_fsr3_runs@
@temporal_draws@
@temporal_start@
@temporal_follow@
@temporal_stretch@
@temporal_full_scale@

@xefg_standins@
@report_every@
@xefg_wanted@
@fg@
@fg_fn@
@xefg_present_fn@
@xefg_making_fn@
@xefg_presented_fn@
}  // namespace d3d

// ---- the checks
namespace ur = lsvk::upscaler_rows;
int bad = 0;
void expect(bool ok, const char* what) {
    if (!ok) printf("FAIL: %s\n", what), bad++;
}

// The game's snapshots, each kept for the run (as the game keeps them); the first is the run's start
LsSettings snaps[4096];
int taken = 0;
LsSettings& next() {
    snaps[taken] = taken ? snaps[taken - 1] : LsSettings{};
    snaps[taken].size = sizeof(LsSettings), snaps[taken].layout = LS_SETTINGS_LAYOUT, snaps[taken].generation = taken;
    return snaps[taken];
}
void take() {
    d3d::settings_take(&snaps[taken], taken == 0 ? &snaps[0] : nullptr);
    taken++;
}
// A row changed in the game: a new snapshot with it
void upscaler(int v) { next().dlss = v, take(); }
void resolution(int v) { next().resolution = v, take(); }
void sharpness(int v) { next().sharpness = v, take(); }
void framegen(int row, int multiplier = 2) { LsSettings& s = next(); s.frame_generation = row, s.frame_generation_multiplier = multiplier, take(); }
int row() { return d3d::settings_now().dlss; }

// A frame: what the gameplay upscale's pass does first (d3d_draw.cpp upscale_stub)
void frame() { d3d::temporal_follow(); }
// The probe's thread done (5 s at the most)
bool probed() {
    for (int i = 0; i < 1000 && d3d::temporal_xess_here() == 0; i++) std::this_thread::sleep_for(std::chrono::milliseconds(5));
    return d3d::temporal_xess_here() > 0;
}
// The chain's four images, as XeSS's frames made them
d3d::ID3D12Resource made[4];
void images() {
    d3d::Chain& s = d3d::st();
    d3d::Image* im[] = {&s.color, &s.depth, &s.motion, &s.output};
    for (int i = 0; i < 4; i++) im[i]->res.p = &made[i], made[i].releases = 0;
}
bool released_once() {
    return std::all_of(std::begin(made), std::end(made), [](const d3d::ID3D12Resource& r) { return r.releases == 1; });
}
d3d::ID3D12Fence fence;

void row_run() {
    d3d::dev.fence = &fence, d3d::dev.signaled = 10;
    upscaler(ur::GAME);
    d3d::temporal_start();
    frame();
    expect(d3d::probes == 0 && d3d::temporal_xess_here() < 0, "the row at the game's own at the start: Intel's library asked for");
    expect(!d3d::temporal_on && !d3d::temporal_stretch(), "the row at the game's own: not the stand-in alone, or a stretch");
    // the settings pages ask the capabilities (d3d_caps.cpp, at each ask): XeSS asked once, on a thread of its own
    d3d::temporal_probe();
    d3d::temporal_probe();
    frame();
    expect(probed() && d3d::temporal_xess_here() == 1, "the capabilities asked: XeSS not found");
    d3d::temporal_probe();
    expect(d3d::probes == 1 && d3d::prebuilds == 1, "the capabilities asked again: Intel's library not asked once, or its context not made ahead once");
    // the row to Intel XeSS: drawn from the next frame
    upscaler(ur::XESS);
    frame();
    expect(d3d::temporal_on && !d3d::temporal_full_scale() && !d3d::temporal_stretch(),
           "Intel XeSS chosen: it does not draw the next gameplay upscale");
    expect(d3d::said("from the next frame (the Upscaler row: Intel XeSS)"), "Intel XeSS chosen: the log does not say so");
    images();
    // its Native AA (a fixed Render resolution of 100%) and back
    resolution(12);
    frame();
    expect(d3d::temporal_on && d3d::temporal_full_scale(), "XeSS's Native AA chosen: not drawn at the output's size");
    resolution(0);
    frame();
    expect(d3d::temporal_on && !d3d::temporal_full_scale(), "Render resolution at Auto: taken for XeSS's Native AA");
    resolution(8);
    frame();
    expect(d3d::temporal_on && !d3d::temporal_full_scale(), "back to Intel XeSS: still at the output's size");
    // Off: XeSS off from the next frame, its context and images let go, the gameplay upscale a plain stretch
    const int stops_before = d3d::stops;
    upscaler(ur::OFF);
    frame();
    expect(!d3d::temporal_on && d3d::temporal_stretch(), "Off: XeSS still on, or no plain stretch");
    expect(d3d::stops == stops_before + 1, "Off: XeSS's context not let go (once)");
    expect(d3d::st().retired.size() == 4 && !made[0].releases, "Off: the chain's four images not let go, held for the GPU");
    expect(d3d::said("off (the Upscaler row): a plain linear stretch"), "Off: the log does not say so");
    fence.done = d3d::dev.signaled + 1;
    frame();
    frame();
    expect(d3d::st().retired.empty() && released_once(), "Off: the images not released once each when the GPU is past them");
    // the game's own; Off; XeSS again, Intel's library not asked again
    upscaler(ur::GAME);
    frame();
    expect(!d3d::temporal_on && !d3d::temporal_stretch(), "the game's own: not the stand-in alone (no stretch)");
    upscaler(ur::OFF);
    frame();
    expect(d3d::temporal_stretch(), "back to Off: no stretch");
    upscaler(ur::XESS);
    frame();
    expect(d3d::temporal_on && d3d::probes == 1, "back to Intel XeSS: not on, or its library asked again");
    // AMD FSR 3.1 in XeSS's place, its failure its own, and back
    const int xess_stops = d3d::stops;
    upscaler(ur::FSR3);
    frame();
    expect(d3d::temporal_on && d3d::fsr3_on(d3d::st()) && d3d::temporal_draws() && d3d::stops == xess_stops + 1,
           "FSR 3.1 chosen: not drawn from the next frame, or XeSS's context not let go");
    expect(!d3d::temporal_full_scale() && !d3d::temporal_stretch(), "FSR 3.1 chosen: the output's size, or a stretch");
    d3d::stop(d3d::st(), "a test");
    frame();
    expect(!d3d::temporal_on && !d3d::temporal_draws() && d3d::temporal_xess_runs(),
           "FSR 3.1 failed: still on, or XeSS taken for failed too");
    upscaler(ur::XESS);
    frame();
    expect(d3d::temporal_on && !d3d::fsr3_on(d3d::st()) && d3d::temporal_draws(), "from FSR 3.1 to Intel XeSS: XeSS not on");
    upscaler(ur::FSR3);
    frame();
    expect(d3d::temporal_on && d3d::fsr3_on(d3d::st()), "FSR 3.1 chosen again after its failure: not tried again");
    const int fsr_stops = d3d::fsr_stops;
    upscaler(ur::OFF);
    frame();
    expect(!d3d::temporal_on && d3d::temporal_stretch() && d3d::fsr_stops == fsr_stops + 1, "Off from FSR 3.1: still on, or its images kept");
}

// XeSS failed for good (stop, as a refused execution calls it): the stand-in; a snapshot that changes neither the Upscaler nor
// the Render resolution leaves it so; one that changes either tries XeSS again (as gpu/vk/settings/upscaler.cpp does)
void retry_run() {
    d3d::dev.fence = &fence, d3d::dev.signaled = 10;
    upscaler(ur::XESS);
    d3d::temporal_start();
    frame();
    expect(d3d::temporal_on && d3d::temporal_xess_runs(), "the row at Intel XeSS at the start: not on");
    images();
    d3d::stop(d3d::st(), "a stand-in's refusal");
    frame();
    frame();
    expect(!d3d::temporal_on && !d3d::temporal_xess_runs() && row() == ur::XESS,
           "XeSS failed for good: still on, or the row moved by the back end");
    sharpness(7);
    frame();
    expect(!d3d::temporal_on && !d3d::said("tried again"), "XeSS failed, the Sharpness changed: XeSS tried again");
    upscaler(ur::GAME);
    frame();
    upscaler(ur::XESS);
    frame();
    expect(d3d::temporal_on && d3d::temporal_xess_runs() && d3d::said("tried again"),
           "XeSS failed, then the Upscaler row changed: XeSS not tried again");
    d3d::stop(d3d::st(), "a stand-in's refusal");
    frame();
    expect(!d3d::temporal_on, "XeSS failed a second time: still on");
    resolution(12);
    frame();
    expect(d3d::temporal_on && d3d::temporal_xess_runs() && d3d::temporal_full_scale(), "XeSS failed, then the Render resolution changed: XeSS not tried again");
}

void start_run() {
    resolution(12), upscaler(ur::XESS);
    d3d::temporal_start();
    expect(d3d::temporal_on && d3d::temporal_full_scale() && d3d::probes == 1,
           "the row at XeSS's Native AA at the start: not asked then, or not on before the first frame");
    frame();
    d3d::temporal_probe();
    expect(d3d::temporal_on && d3d::probes == 1, "XeSS's Native AA from the start: asked again by the capabilities");
}

void absent_run() {
    d3d::xess_library = false;
    upscaler(ur::XESS);   // (saved on a PC with Intel's library)
    d3d::temporal_start();
    frame();
    expect(!d3d::temporal_on && d3d::temporal_xess_here() == 2 && d3d::said("asked for, not here"),
           "no Intel library, the row at XeSS at the start: XeSS on, or the start does not say it is not here");
    expect(!d3d::temporal_stretch(), "no Intel library: a plain stretch, not the stand-in");
    upscaler(ur::OFF);
    frame();
    expect(d3d::temporal_stretch() && d3d::probes == 1, "no Intel library, then Off: no stretch, or the library asked again");
}

void env_off_run() {
    upscaler(ur::XESS);
    d3d::temporal_start();
    frame();
    expect(d3d::probes == 0 && d3d::temporal_xess_here() < 0, "RX_VK_XESS=0: Intel's library asked for");
    expect(!d3d::temporal_on, "RX_VK_XESS=0: XeSS on");
}

// XeSS-FG's swapchain as xefg_start makes it on this GPU: for three made frames at the most, Intel's count call there or not
d3d::Fg& proxy(bool count_call, uint32_t most) {
    d3d::Fg& g = d3d::fg();
    g.started = g.ok = g.proxy = true;
    g.h = reinterpret_cast<d3d::LsXefgContext*>(&g);
    g.api = &d3d::plugin_calls();
    g.can_count = count_call, g.can_compose = true;
    g.frames = g.count = most;
    return g;
}
uint32_t id = 100;
// A present: its frame's inputs given by the gameplay upscale (xefg_tag) or not, the picture's format one XeSS-FG takes or not
void present(bool tagged = true, bool picture_ok = true, bool hudless = false) {
    ++id;
    if (hudless) d3d::fg().hudless = id;
    if (tagged) d3d::fg().tagged = id;
    d3d::xefg_present(id, picture_ok);
}

// The Render resolution row reaches the game (d3d_caps.cpp status_fill: dynres_scale), and the textures' LOD bias follows it
void scale_run() {
    // (the row's value in twelfths of the output, as LsSettings carries it: 0 Dynamic, 4 to 12; gpu/vk/scale_twelfth.h)
    const struct { int up, res, share; float bias; } want[] = {
        {ur::XESS, 8, 6667, -0.17f}, {ur::XESS, 6, 5000, -0.585f}, {ur::XESS, 4, 3333, -1.17f}, {ur::XESS, 11, 9167, 0.0f},
        {ur::XESS, 0, 10000, 0.0f}, {ur::XESS, 12, 10000, 0.0f}, {ur::FSR3, 8, 6667, -1.17f}, {ur::FSR3, 6, 5000, -1.585f},
        {ur::FSR3, 0, 10000, -0.585f}, {ur::OFF, 6, 5000, 0.0f}};
    for (const auto& w : want) {
        upscaler(w.up), resolution(w.res);
        const int share = d3d::options_render_scale();
        const float bias = d3d::options_texture_bias();
        char b[160];
        snprintf(b, sizeof b, "Upscaler %d at Render resolution %d: share %d (not %d), texture bias %.3f (not %.3f)", w.up, w.res,
                 share, w.share, bias, w.bias);
        expect(share == w.share && std::abs(bias - w.bias) < 0.01f, b);
    }
}

void fg_run() {
    d3d::Fg& g = proxy(true, 3);
    expect(!d3d::options_framegen_env(), "no RX_D3D12_XEFG: it chooses");
    framegen(0);
    present();
    expect(d3d::enables.empty() && d3d::counts.empty() && !d3d::xefg_making(), "the row's Off: XeSS-FG on");
    expect(d3d::ids.size() == 1 && d3d::ids.back() == id, "a present's id not given");
    for (int i = 0; i < d3d::kReportEvery; i++) present(), d3d::xefg_presented();
    expect(!d3d::said("over the game's last"), "the row's Off: the log reports XeSS-FG every 600 frames all the same");
    framegen(2, 2);   // (Fixed, 2x)
    present();
    expect(d3d::counts == std::vector<uint32_t>{1} && d3d::enables == std::vector<uint32_t>{1}, "2x: not one made frame, on");
    expect(d3d::xefg_making(), "2x: XeSS-FG not making frames");
    present();
    present();
    expect(d3d::counts.size() == 1 && d3d::enables.size() == 1, "the row the same: Intel's count or switch set again");
    framegen(2, 3);
    present();
    expect(d3d::counts.back() == 2 && d3d::enables.size() == 1, "3x: not two made frames, still on");
    framegen(2, 8);
    present();
    expect(d3d::counts.back() == 3, "8x: not the most the swapchain was made for (three)");
    framegen(2, 4);
    present();
    expect(d3d::counts.size() == 3, "4x after 8x: three made frames set again");
    framegen(1);   // (Auto)
    present();
    expect(d3d::counts.back() == 1, "Auto: not one made frame");
    // a screen of the game's holding every input: none made (it is not to be made frames of); closed: made again
    d3d::modal = true;
    present();
    expect(d3d::enables.back() == 0 && !d3d::xefg_making() && d3d::said("(the Insert menu is open)"),
           "a screen of the game's open: frames made, or the log does not say why not");
    d3d::modal = false;
    present();
    expect(d3d::enables.back() == 1 && d3d::xefg_making(), "the screen closed: no frames made again");
    // a frame no gameplay upscale gave depth and motion for; then a picture format XeSS-FG does not take
    present(false);
    expect(d3d::enables.back() == 0 && d3d::said("(no gameplay upscale gave its depth and motion)"),
           "a frame without the gameplay upscale's inputs: frames made, or the log does not say why not");
    present();
    expect(d3d::enables.back() == 1, "the gameplay upscale's inputs again: no frames made again");
    present(true, false);
    expect(d3d::enables.back() == 0, "a picture format XeSS-FG does not take: frames made");
    present();
    expect(d3d::enables.back() == 1, "the picture's format taken again: no frames made again");
    // the FPS counter: the frames shown beside the game's at the last present
    d3d::status_frames = 3;
    d3d::xefg_presented();
    expect(lsvk::made_last == 2, "the FPS counter: a present's two made frames not noted");
    d3d::status_frames = 1;
    d3d::xefg_presented();
    expect(lsvk::made_last == 0, "the FPS counter: a present with none made keeps the count of the one before");
    for (int i = 0; i < d3d::kReportEvery; i++) present(), d3d::xefg_presented();
    expect(d3d::said("over the game's last 600 frames, 2 made between them"), "frames made: the log's report does not count them");
    // Off: none made, said why, the count left as it was
    const size_t n = d3d::counts.size();
    framegen(0);
    present();
    expect(d3d::enables.back() == 0 && !d3d::xefg_making() && d3d::said("(the Frame generation row: Off)") && d3d::counts.size() == n,
           "the row back at Off: frames made, the log does not say why, or the count set");
    // the picture without the HUD: the HUD kept still for the frames given one, moved with the scene for the others
    framegen(2, 2);
    expect(d3d::composed.empty(), "no picture without the HUD given: Intel's UI composition set");
    present(true, true, true);
    present(true, true, true);
    expect(d3d::composed == std::vector<uint32_t>{1} && d3d::said("the HUD is kept still"), "its picture without the HUD given: not kept still, or set twice");
    present();
    expect(d3d::composed == std::vector<uint32_t>{1, 0}, "a frame with no picture without the HUD: the last one's composition left on");
    // an older library without the count's call: made for the row's number at the start, on at it
    g.can_count = false, g.frames = g.count = 1;
    framegen(2, 4);
    present();
    expect(d3d::enables.back() == 1 && d3d::counts.size() == n, "without Intel's count call: not on at its own number");
}

void fg_env_run(int frames) {
    proxy(true, 3);
    expect(d3d::options_framegen_env(), "RX_D3D12_XEFG set: it does not choose");
    if (frames) framegen(0); else framegen(2, 4);   // (the row the other way)
    present();
    if (frames) {
        expect(d3d::enables == std::vector<uint32_t>{1} && d3d::counts == std::vector<uint32_t>{(uint32_t)frames},
               "RX_D3D12_XEFG=2 at the row's Off: not two made frames");
        framegen(2, 2);
        present();
        expect(d3d::counts.size() == 1, "RX_D3D12_XEFG=2: the row changed the count");
    } else {
        expect(d3d::enables.empty(), "RX_D3D12_XEFG=0 at the row's 3x: frames made");
    }
}

int main(int argc, char** argv) {
    const std::string run = argc > 1 ? argv[1] : "";
    if (run == "row") row_run();
    else if (run == "retry") retry_run();
    else if (run == "start") start_run();
    else if (run == "absent") absent_run();
    else if (run == "env-off") env_off_run();
    else if (run == "fg") fg_run();
    else if (run == "scale") scale_run();
    else if (run == "fg-env2") fg_env_run(2);
    else if (run == "fg-env0") fg_env_run(0);
    else return printf("FAIL: no such run %s\n", run.c_str()), 2;
    return bad ? 1 : 0;
}
"""

# The log, the stand-ins for Intel XeSS and the device, and for Intel XeSS-FG's library (pasted where the harness says)
LOG_AND_DEVICES = r"""
// ---- the log, each line kept (any thread: the probe logs from its own)
std::mutex log_mu;
std::vector<std::string> lines;
void logf(const char* f, ...) {
    char b[1024];
    va_list a;
    va_start(a, f);
    vsnprintf(b, sizeof b, f, a);
    va_end(a);
    std::lock_guard<std::mutex> lk(log_mu);
    lines.push_back(b);
}
bool said(const char* what) {
    std::lock_guard<std::mutex> lk(log_mu);
    return std::any_of(lines.begin(), lines.end(), [&](const std::string& l) { return l.find(what) != std::string::npos; });
}

// ---- Intel XeSS (d3d_xess.cpp), stood in for: its library here or not, its calls counted
std::atomic<bool> xess_library{true};
std::atomic<int> probes{0}, prebuilds{0}, stops{0};
bool xess_probe() {   // (Intel's library loaded and a context made: it takes a while)
    probes++;
    std::this_thread::sleep_for(std::chrono::milliseconds(20));
    return xess_library.load();
}
void xess_prebuild() { prebuilds++; }
// ---- AMD FSR 3.1 (d3d_fsr3.cpp), stood in for: the times its images were let go
std::atomic<int> fsr_stops{0};
void fsr3_tidy(bool all) {
    if (all) fsr_stops++;
}
void xess_tidy(bool stop) {
    if (stop) stops++;
}

// ---- the device (stand-ins): the chain's images, the open list's fence
enum DXGI_FORMAT { DXGI_FORMAT_UNKNOWN = 0 };
enum D3D12_RESOURCE_STATES { D3D12_RESOURCE_STATE_UNORDERED_ACCESS = 8 };
struct ID3D12Resource {
    int releases = 0;
    unsigned long Release() { return (unsigned long)++releases; }
};
template <class T>
struct Ref {
    T* p = nullptr;
    explicit operator bool() const { return p != nullptr; }
    T* get() const { return p; }
};
struct ID3D12Fence {
    uint64_t done = 0;
    uint64_t GetCompletedValue() const { return done; }
};
struct Device {
    ID3D12Fence* fence = nullptr;
    uint64_t signaled = 0;
} dev;
struct Target;
struct nvn_tex {};
namespace sc = lsvk::scene_camera;
"""

XEFG_STANDINS = r"""
// ---- Intel XeSS-FG (d3d_xefg.cpp): its plugin (xefg_plugin.h's table) stood in for, the calls xefg_present and xefg_presented
// make recorded
struct ID3D12Device;
struct ID3D12CommandQueue;
struct IDXGIFactory2;
struct DXGI_SWAP_CHAIN_DESC1;
struct IID;
typedef void* HWND;
@xefg_table@
std::vector<uint32_t> enables, counts, ids, composed;
uint32_t status_frames = 1;   // (shown at the last present: the game's and those made)
// (the table's other calls: null, never made here)
const LsXefgApi& plugin_calls() {
    static const LsXefgApi api = [] {
        LsXefgApi a{};
        a.abi = LS_XEFG_ABI, a.size = sizeof a;
        a.result_name = [](LsXefgResult) { return "(a result)"; };
        a.set_enabled = [](LsXefgContext*, uint32_t on) -> LsXefgResult { return enables.push_back(on), 0; };
        a.set_present = [](LsXefgContext*, uint32_t frame) -> LsXefgResult { return ids.push_back(frame), 0; };
        a.set_count = [](LsXefgContext*, uint32_t n) -> LsXefgResult { return counts.push_back(n), 0; };
        a.set_compose = [](LsXefgContext*, uint32_t on) -> LsXefgResult { return composed.push_back(on), 0; };
        a.status = [](LsXefgContext*, LsXefgStatus* s) -> LsXefgResult {
            return *s = {status_frames, status_frames > 1 ? 1u : 0u, 0}, 0;
        };
        return a;
    }();
    return api;
}
"""


def run(command, env=None):
    r = subprocess.run(command, capture_output=True, text=True, timeout=300, env=env)
    out = (r.stdout + r.stderr).strip()
    if out:
        print(out)
    return r.returncode


def harness():
    temporal = TEMPORAL.read_text(encoding="utf-8")
    settings = SETTINGS.read_text(encoding="utf-8")
    xefg = XEFG.read_text(encoding="utf-8")
    fps = FPS.read_text(encoding="utf-8")
    settings_fns = ["int settings_take(const LsSettings* now, const LsSettings* at_start) {",
                    "const LsSettings& settings_at_start() {", "const LsSettings& settings_now() {",
                    "bool options_xess() {", "bool options_xess_native() {", "bool options_fsr3() {", "bool options_upscaler_off() {",
                    "bool options_menu_open() {", "bool options_framegen_env() {", "int options_framegen() {",
                    "int options_render_scale() {", "float texture_bias_of_rows() {"]
    cuts = {
        "log_and_devices": LOG_AND_DEVICES,
        "settings_state": between(settings, "namespace ur = lsvk::upscaler_rows;", "\n}  // namespace\n"),
        "settings_fns": "\n".join(block(settings, f) for f in settings_fns),
        "bias_fn": between(settings, "float options_texture_bias() {", "\n"),
        "note_made": between(fps, "void options_note_made_frames(int n) {", "\n") + "\n",
        "temporal_on": between(temporal, "std::atomic<bool> temporal_on", "\n"),
        "native": between(temporal, "std::atomic<bool> native", "\n"),
        "here": between(temporal, "std::atomic<int> here", "\n"),
        "retry": between(temporal, "std::atomic<bool> retry", "\n"),
        "image": block(temporal, "struct Image {") + ";",
        "scene": block(temporal, "struct Scene {") + ";",
        "engine": between(temporal, "enum class Engine", "\n"),
        "chain": block(temporal, "struct Chain {") + ";",
        "fsr3_on": between(temporal, "bool fsr3_on(const Chain& s)", "\n"),
        "engine_name": between(temporal, "const char* engine_name(const Chain& s)", "\n"),
        "temporal_fsr3_runs": between(temporal, "bool temporal_fsr3_runs()", "\n"),
        "temporal_draws": between(temporal, "bool temporal_draws()", "\n"),
        "st": block(temporal, "Chain& st() {"),
        "release_retired": block(temporal, "void release_retired(Chain& s) {"),
        "let_go": block(temporal, "void let_go(Chain& s, Image& im) {"),
        "stop": block(temporal, "bool stop(Chain& s, const char* why) {"),
        "probe_now": block(temporal, "void probe_now() {"),
        "temporal_probe": block(temporal, "void temporal_probe() {"),
        "temporal_xess_here": block(temporal, "int temporal_xess_here() {"),
        "temporal_xess_runs": block(temporal, "bool temporal_xess_runs() {"),
        "temporal_retry": block(temporal, "void temporal_retry() {"),
        "temporal_start": block(temporal, "void temporal_start() {"),
        "temporal_follow": block(temporal, "void temporal_follow() {"),
        "temporal_stretch": block(temporal, "bool temporal_stretch() {"),
        "temporal_full_scale": block(temporal, "bool temporal_full_scale() {"),
        "xefg_standins": XEFG_STANDINS,
        "xefg_table": between(PLUGIN.read_text(encoding="utf-8"), "#define LS_XEFG_ABI", "#ifdef __cplusplus\n}\n#endif"),
        "report_every": between(xefg, "constexpr int kReportEvery", "\n"),
        "xefg_wanted": block(xefg, "int xefg_wanted() {"),
        "fg": block(xefg, "struct Fg {") + ";",
        "fg_fn": block(xefg, "Fg& fg() {"),
        "xefg_present_fn": block(xefg, "void xefg_present(uint32_t id, bool picture_ok) {"),
        "xefg_making_fn": block(xefg, "bool xefg_making() {\n    Fg& g = fg();"),
        "xefg_presented_fn": block(xefg, "void xefg_presented() {\n    Fg& g = fg();"),
    }
    code = HARNESS
    for name, cut in cuts.items():
        marker = "@" + name + "@"
        assert code.count(marker) == 1, marker
        code = code.replace(marker, cut)
    return code


def capabilities_probe():
    """The settings pages' capabilities ask XeSS after once (d3d_caps.cpp caps_fill: temporal_probe), as the Insert menu's open
    did in 3.x. Problems, [] when none"""
    body = block(CAPS.read_text(encoding="utf-8"), "int caps_fill(LsCapabilities* out) {")
    status = block(CAPS.read_text(encoding="utf-8"), "int status_fill(LsRendererStatus* out) {")
    problems = [] if re.search(r"\btemporal_probe\(\);", body) else ["caps_fill does not ask XeSS (temporal_probe)"]
    if not re.search(r"out->dynres_scale = .*options_render_scale\(\);", status):
        problems.append("status_fill does not give the game the Render resolution row (options_render_scale)")
    return problems


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    problems = capabilities_probe()
    for problem in problems:
        print("FAIL: " + problem)
    code = harness()
    static = ["-static"] if os.name == "nt" else []   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
    failed = bool(problems)
    with tempfile.TemporaryDirectory(prefix="d3d12-upscaler-live-") as temporary:
        folder = Path(temporary)
        (folder / "upscaler_live_test.cpp").write_text(code, encoding="utf-8")
        exe = folder / "d3d12_upscaler_live_test.exe"
        if run([args.cxx, "-std=c++20", "-O1", "-pthread", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function",
                "-Wno-unused-parameter", "-Wno-missing-field-initializers", "-I", str(VK), "-I", str(D3D12), "-I", str(GAME),
                str(folder / "upscaler_live_test.cpp"), "-o", str(exe)] + static):
            print("FAIL: the live upscaler check does not build")
            return 1
        for name, switches in RUNS:
            env = {k: v for k, v in os.environ.items() if k not in ("RX_VK_XESS", "RX_D3D12_XEFG")}
            env.update(switches)
            if run([str(exe), name], env):
                print("FAIL: run %s" % name)
                failed = True
    if failed:
        print("FAIL: the Upscaler or Frame generation row is not followed in the game")
        return 1
    print("PASS: the Upscaler row's XeSS, Native AA and Off followed from the next frame (asked once, let go, a failure tried "
          "again as the row changes), and the Frame generation row's count and switch at each present, RX_D3D12_XEFG over it")
    return 0


if __name__ == "__main__":
    sys.exit(main())
