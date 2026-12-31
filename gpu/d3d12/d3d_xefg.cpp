// (longshot) Intel XeSS Frame Generation (XeSS-FG) on the Direct3D 12 back end (docs/d3d12.md section 9): frames made between
// the game's from the depth and motion of its gameplay upscale (d3d_temporal.cpp, as Intel XeSS takes them), shown between the
// game's by XeSS-FG's proxy swapchain, which stands in for the plain one (d3d_present.cpp swap_make) and makes and paces them at
// each Present. XeLL (d3d_xell.cpp) paces the game's frames, and XeSS-FG takes the same frame ids for its present ids.
//
// Intel's XeSS-FG headers carry Intel's proprietary notice: they are never in the repository, nor in this module, which a
// release ships built. They are in a small plugin alone, longshot_xefg.dll (xefg_plugin.h), which the builder makes on the
// player's PC for a build with XeSS, once its licence is accepted. Without the plugin there is no XeSS-FG, and the log says so
// when it is asked for. Intel's own library is loaded at run time, as XeSS's (d3d_xess.cpp): a PC without libxess_fg.dll runs
// as before.
//
// The Insert menu's Frame generation row chooses it in the game: its swapchain is made at the start whenever Intel's library
// is here (it stands in for the plain one from the first frame: no swapchain is made again later), and the row turns the
// frame generation on and off and sets how many frames it makes at each present, Off none, Auto and 2x one, 3x two, 4x and
// up three, as far as Intel's library makes on this GPU (options_framegen; the swapchain is made for the most it makes).
// RX_D3D12_XEFG over the row: 1 one frame made between two of the game's (2x), =2 two, =3 three; =0 no XeSS-FG at all.
// While the Insert menu is open its frames are the game's own, so the menu is not interpolated. The inputs, as XeSS takes them: depth R32F 0 near to 1 far (no XEFG_SWAPCHAIN_INIT_FLAG_INVERTED_DEPTH); motion RG16F
// at the render size (XeSS-FG's low resolution motion vectors), in render pixels towards the frame before, the jitter not in it
// (no _USE_NDC_VELOCITY nor _JITTERED_MV; the scale 1, 1); valid until the present (XEFG_SWAPCHAIN_RV_UNTIL_NEXT_PRESENT: the
// next frame's upscale writes them after it). The camera without its jitter: the projection made Direct3D's (depth 0 to 1, as
// the depth is), the view the projection's inverse times the view-projection, both in Intel's row-vector order (the
// transpose of the scene block's, as the Vulkan back end gives DLSS Frame Generation its). The HUD is kept still:
// each frame's picture without it is given too (d3d_temporal.cpp temporal_hudless), and XeSS-FG takes the HUD from the window's
// picture (RX_D3D12_XEFG_HUDLESS=0: not given, the HUD interpolated with the scene). A frame without the gameplay upscale (the menus, the movies; XeSS off) has the
// frame generation off: the game's frame alone.
#include "d3d_xefg.h"

#include <cmath>
#include <mutex>
#include <utility>

#include "d3d_options.h"
#include "d3d_xell.h"
#include "../vk/dlss_math.h"
#include "xefg_plugin.h"

namespace d3d {

namespace {
/// The frames XeSS-FG is asked to make between two of the game's now: RX_D3D12_XEFG over the Frame generation row (0 to 3)
int xefg_wanted() { return options_framegen(); }

/// a = b^-1 for a 4x4 row major matrix, in doubles (a projection with its far plane in the thousands loses too much in floats,
/// as vk_dlss.cpp's fg_inverse says); false when singular
bool inverse(const float* b, double* a) {
    double m[4][8];
    for (int r = 0; r < 4; r++)
        for (int c = 0; c < 8; c++) m[r][c] = c < 4 ? b[r * 4 + c] : (c - 4 == r ? 1.0 : 0.0);
    for (int c = 0; c < 4; c++) {   // (Gauss-Jordan with partial pivoting, as dlss_math.h reprojection)
        int p = c;
        for (int r = c + 1; r < 4; r++)
            if (std::fabs(m[r][c]) > std::fabs(m[p][c])) p = r;
        if (!(std::fabs(m[p][c]) > 1e-12)) return false;
        if (p != c)
            for (int k = 0; k < 8; k++) std::swap(m[p][k], m[c][k]);
        const double inv = 1.0 / m[c][c];
        for (int k = 0; k < 8; k++) m[c][k] *= inv;
        for (int r = 0; r < 4; r++) {
            if (r == c || m[r][c] == 0.0) continue;
            const double f = m[r][c];
            for (int k = 0; k < 8; k++) m[r][k] -= f * m[c][k];
        }
    }
    for (int r = 0; r < 4; r++)
        for (int c = 0; c < 4; c++) a[r * 4 + c] = m[r][c + 4];
    return true;
}
}  // namespace

bool xefg_camera(const XefgFrame& f, float view_rows[16], float projection_rows[16]) {
    float p[16], vp[16];
    std::memcpy(p, f.projection, sizeof p), std::memcpy(vp, f.view_projection, sizeof vp);
    lsvk::dlss_math::unjitter(p, f.clip_jitter), lsvk::dlss_math::unjitter(vp, f.clip_jitter);
    double ip[16];
    if (!inverse(p, ip)) return false;
    float view[16], proj[16];
    for (int r = 0; r < 4; r++)   // (view = P^-1 * VP: the camera without its projection)
        for (int c = 0; c < 4; c++) {
            double s = 0;
            for (int k = 0; k < 4; k++) s += ip[r * 4 + k] * vp[k * 4 + c];
            view[r * 4 + c] = (float)s;
        }
    // (OpenGL's clip z, -w to w, made Direct3D's, 0 to w, as the depth XeSS-FG reads is: z' = (z + w) / 2)
    std::memcpy(proj, p, sizeof proj);
    for (int c = 0; c < 4; c++) proj[2 * 4 + c] = 0.5f * (p[2 * 4 + c] + p[3 * 4 + c]);
    for (int r = 0; r < 4; r++)   // (Intel's row-vector order: the transpose of the block's column-vector one)
        for (int c = 0; c < 4; c++) view_rows[r * 4 + c] = view[c * 4 + r], projection_rows[r * 4 + c] = proj[c * 4 + r];
    for (int i = 0; i < 16; i++)
        if (!std::isfinite(view_rows[i]) || !std::isfinite(projection_rows[i])) return false;
    return true;
}

namespace {

constexpr const char* kLibrary = "libxess_fg.dll";
constexpr int kReportEvery = 600;   // (presents between the log's counts)

struct Fg {
    std::mutex mu;
    bool started = false, ok = false, proxy = false;
    bool tried = false;          // (asked for, Intel's file here: a false since is a failure, xefg_state)
    uint32_t most = 0;           // (Intel's properties: the most frames made on this GPU, xefg_most)
    const LsXefgApi* api = nullptr;   // (the plugin's calls, Intel's library loaded in it)
    LsXefgContext* h = nullptr;
    bool can_count = false;      // (without it, as many frames as at the start)
    bool can_compose = false;    // (without it, the HUD moves with the scene)
    bool composing = false;      // (its last)
    uint32_t hudless = 0;        // (the frame whose picture without the HUD was given last)
    uint32_t frames = 1;         // (made between two of the game's at the most: as initialised)
    uint32_t count = 0;          // (made now: set_count's last, frames until it is called)
    bool enabled = false;        // (set_enabled's last)
    uint32_t tagged = 0;         // (the frame whose inputs were given last)
    // (the log's counts since its last line)
    uint64_t presents = 0, made = 0, off = 0, failed = 0, toggles = 0, still = 0;   // (off: asked for, none made; still: the HUD kept still)
    int last_failure = 0;
};
// (never destroyed: Longshot leaves through ExitProcess with the device alive, as d3d_xess.cpp's)
Fg& fg() {
    static Fg& g = *new Fg;
    return g;
}

/// longshot_xefg.dll beside the game, opened once and never closed (Intel's threads may run in it until the process ends); null
/// when there is none, or it is not this build's (logged)
const LsXefgApi* plugin() {
    static const LsXefgApi* const api = []() -> const LsXefgApi* {
        if (!intel_library_found(LS_XEFG_PLUGIN)) return nullptr;
        const HMODULE lib = (HMODULE)intel_library(LS_XEFG_PLUGIN, "Intel XeSS-FG");
        if (!lib) return nullptr;
        const LsXefgEntry entry = (LsXefgEntry)(void*)GetProcAddress(lib, LS_XEFG_ENTRY);
        const LsXefgApi* a = entry ? entry(LS_XEFG_ABI) : nullptr;
        if (a && a->abi == LS_XEFG_ABI && a->size == sizeof(LsXefgApi)) return a;
        logf("d3d12: Intel XeSS-FG: %s is of another version of Longshot: build again", LS_XEFG_PLUGIN);
        return nullptr;
    }();
    return api;
}

void on_message(const char* message, uint32_t error) {   // (any thread: logf is)
    logf("d3d12: Intel XeSS-FG: Intel's %s: %s", error ? "error" : "warning", message);
}

}  // namespace

bool xefg_built() { return plugin() != nullptr; }

bool xefg_start() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    if (g.started) return g.ok;
    // (RX_D3D12_XEFG chooses for the run, its 0 none at all; else made when the Frame generation row asks for frames at the
    // start and Intel's library is here, the row choosing in the game from then on. Off at the start: no proxy swapchain and no
    // XeLL forced on, the presents as without Intel's file, until the row is turned on (xefg_due, swap_framegen))
    const bool env = options_framegen_env();
    const int want = xefg_wanted();
    if (!want) return false;
    g.started = true;
    if (!intel_gpu()) {   // (the row greyed out at Off there: one saved On, or RX_D3D12_XEFG, makes none)
        logf("d3d12: Intel XeSS-FG: frames asked for, and the card is not Intel's: none made");
        return false;
    }
    if (!env && !intel_library_found(kLibrary)) {
        logf("d3d12: Intel XeSS-FG: the Frame generation row asks for frames, and no %s is beside the game: none made", kLibrary);
        return false;
    }
    if (!plugin()) {
        logf("d3d12: Intel XeSS-FG: frames asked for, and this build has no %s: none made (build it with Intel XeSS)", LS_XEFG_PLUGIN);
        return false;
    }
    g.tried = true;   // (from here a false is a failure: xefg_state 2)
    xell_start(XellMode::kReduce);   // (XeSS-FG paces through XeLL and does not run without it)
    void* xell = xell_context();
    if (!xell) {
        logf("d3d12: Intel XeSS-FG: no XeLL (it paces the frames XeSS-FG makes, which does not run without it): off");
        return false;
    }
    void* const lib = intel_library(kLibrary, "Intel XeSS-FG");
    if (!lib) return xell_back_to_row(), false;
    g.api = plugin();
    const uint32_t found = g.api->load(lib);
    if (!found) {
        logf("d3d12: Intel XeSS-FG: %s lacks XeSS-FG's Direct3D 12 entry points: off", kLibrary);
        xell_back_to_row();   // (started for XeSS-FG alone)
        return false;
    }
    g.can_count = found & LS_XEFG_COUNT, g.can_compose = found & LS_XEFG_COMPOSE;
    uint32_t v[3]{};
    if (g.api->version(v) == 0) logf("d3d12: Intel XeSS-FG: XeSS-FG %u.%u.%u", v[0], v[1], v[2]);
    LsXefgContext* h = nullptr;
    const LsXefgResult r = g.api->create(dev.dev.get(), &h);
    if (r < 0 || !h) {
        logf("d3d12: Intel XeSS-FG: no XeSS-FG context on this GPU (%d, %s): off", (int)r, g.api->result_name(r));
        xell_back_to_row();   // (started for XeSS-FG alone)
        return false;
    }
    g.api->set_log(h, &on_message);
    const LsXefgResult l = g.api->set_latency(h, xell);
    if (l < 0) {
        logf("d3d12: Intel XeSS-FG: XeLL refused (%d, %s): off", (int)l, g.api->result_name(l));
        g.api->destroy(h);
        xell_back_to_row();   // (started for XeSS-FG alone)
        return false;
    }
    uint32_t most = 0;
    if (g.api->most(h, &most) < 0 || !most) most = 1;
    g.most = most;
    // (made for the most this GPU makes, so the row can go up to it in the game; RX_D3D12_XEFG's own number for its run, or
    // without Intel's call that sets how many, the row's number now)
    g.frames = env || !g.can_count ? std::min<uint32_t>((uint32_t)std::max(want, 1), most) : most;
    g.count = g.frames;
    // (its kernels compiled in the background while the game loads: the swapchain's initialisation waits for them)
    const LsXefgResult b = g.api->build(h);
    logf("d3d12: Intel XeSS-FG: up to %u frame%s made between two of the game's (%u at the most on this GPU), %s%s", g.frames,
         g.frames == 1 ? "" : "s", most, env ? "as RX_D3D12_XEFG says" : "as the Frame generation row says, from the next frames",
         b < 0 ? "; its pipelines not built ahead" : "");
    g.h = h, g.ok = true;
    return true;
}

bool xefg_due() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    if (g.started || !intel_gpu() || !xefg_wanted()) return false;
    static const bool file = intel_library_found(kLibrary) && intel_library_found(LS_XEFG_PLUGIN);   // (looked for once)
    return file;
}

int xefg_state() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    return g.ok ? 1 : g.tried ? 2 : 0;
}

int xefg_most() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    return g.ok && g.most ? (int)g.most : 3;
}

bool xefg_swap_make(HWND window, const DXGI_SWAP_CHAIN_DESC1& d, IDXGISwapChain3** out) {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    if (!g.ok || g.proxy) return false;
    const LsXefgResult r = g.api->init(g.h, window, &d, dev.queue.get(), dev.factory.get(), g.frames);
    if (r < 0) {
        logf("d3d12: Intel XeSS-FG: its swapchain was not made (%d, %s): the plain one, no frame generation", (int)r,
             g.api->result_name(r));
        g.api->destroy(std::exchange(g.h, nullptr));   // (Intel: a failed initialisation's context destroyed)
        g.ok = false;
        xell_back_to_row();
        return false;
    }
    const LsXefgResult s = g.api->swapchain(g.h, &__uuidof(IDXGISwapChain3), (void**)out);
    if (s < 0 || !*out) {
        logf("d3d12: Intel XeSS-FG: no swapchain from it (%d, %s): no frame generation from now on", (int)s, g.api->result_name(s));
        // (its swapchain holds the window, which takes one flip-model swapchain at a time: with it kept, the plain one made next
        // was refused, and the game left with no picture. Any reference it gave goes first, then the context and its swapchain)
        if (IDXGISwapChain3* got = std::exchange(*out, nullptr)) got->Release();
        g.api->destroy(std::exchange(g.h, nullptr));
        g.ok = false;
        xell_back_to_row();
        return false;
    }
    g.proxy = true;
    logf("d3d12: Intel XeSS-FG: the swapchain is XeSS-FG's (%ux%u): frames made between the game's whenever its gameplay "
         "upscale gives their depth and motion", d.Width, d.Height);
    return true;
}

void xefg_stop() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    if (g.h) g.api->destroy(std::exchange(g.h, nullptr));
    g.ok = false, g.proxy = false, g.enabled = false;
}

bool xefg_proxy() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    return g.proxy;
}

void xefg_tag(const XefgFrame& f) {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    if (!g.proxy || !f.depth || !f.motion || !f.render_w || !f.render_h) return;
    const uint32_t id = xell_frame();
    if (!id) return;
    LsXefgCamera c{};
    if (!xefg_camera(f, c.view, c.projection)) return;
    c.jitter[0] = f.jitter[0], c.jitter[1] = f.jitter[1];
    c.reset = f.reset ? 1u : 0u;
    // (valid until the present: the next frame's upscale writes them after it)
    const LsXefgResult a = g.api->input(g.h, id, LS_XEFG_DEPTH, f.depth, f.state, f.render_w, f.render_h);
    const LsXefgResult b = g.api->input(g.h, id, LS_XEFG_MOTION, f.motion, f.state, f.render_w, f.render_h);
    const LsXefgResult k = g.api->camera(g.h, id, &c);
    if (a < 0 || b < 0 || k < 0) {
        static int told;
        if (told++ < 3)
            logf("d3d12: Intel XeSS-FG: frame %u's inputs refused (%d, %d, %d: %s)", id, (int)a, (int)b, (int)k,
                 g.api->result_name(a < 0 ? a : b < 0 ? b : k));
        return;
    }
    g.tagged = id;
}

bool xefg_takes_hudless() {
    static const bool off = env_int("RX_D3D12_XEFG_HUDLESS", 1) == 0;
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    return !off && g.proxy && g.can_compose && xefg_wanted() > 0;
}

void xefg_hudless(ID3D12Resource* picture, D3D12_RESOURCE_STATES state, uint32_t w, uint32_t h) {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    const uint32_t id = xell_frame();
    if (!g.proxy || !picture || !id || g.tagged != id) return;
    const LsXefgResult k = g.api->input(g.h, id, LS_XEFG_HUDLESS, picture, state, w, h);
    if (k >= 0) {
        g.hudless = id;
        return;
    }
    static int told;
    if (told++ < 3) logf("d3d12: Intel XeSS-FG: frame %u's picture without the HUD refused (%d, %s)", id, (int)k, g.api->result_name(k));
}

void xefg_present(uint32_t id, bool picture_ok) {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    if (!g.proxy) return;
    // (the row now: how many, and none while it is Off or the Insert menu is open, which is not to be interpolated)
    const uint32_t want = std::min<uint32_t>((uint32_t)xefg_wanted(), g.frames);
    const bool menu = options_menu_open();
    const bool on = want && !menu && id && g.tagged == id && picture_ok;
    if (on && g.can_count && want != g.count) {   // (Intel: it may build pipelines again, so only as the row changes)
        const LsXefgResult r = g.api->set_count(g.h, want);
        logf("d3d12: Intel XeSS-FG: %u frame%s made between two of the game's from frame %u (the Frame generation row)%s", want,
             want == 1 ? "" : "s", id, r < 0 ? ": refused" : "");
        if (r >= 0) g.count = want;
    }
    // (the HUD kept still over the frames made, for a frame whose picture without it was given; else it moves with the scene)
    const bool hud = on && g.hudless == id;
    if (on && g.can_compose && hud != g.composing) {
        const LsXefgResult r = g.api->set_compose(g.h, hud ? 1u : 0u);
        if (r >= 0) g.composing = hud;
        static int told;
        if (told++ < 4 || r < 0)
            logf("d3d12: Intel XeSS-FG: the HUD %s from frame %u%s", hud ? "is kept still over the frames made" : "moves with the scene",
                 id, r < 0 ? ": refused" : "");
    }
    if (hud) g.still++;
    if (on != g.enabled) {
        const LsXefgResult r = g.api->set_enabled(g.h, on ? 1u : 0u);
        if (r >= 0) g.enabled = on, g.toggles++;
        if (g.toggles <= 4 || r < 0 || !want)
            logf("d3d12: Intel XeSS-FG: frame generation %s at frame %u%s%s", on ? "on" : "off", id,
                 on           ? ""
                 : !want      ? " (the Frame generation row: Off)"
                 : menu       ? " (the Insert menu is open)"
                 : picture_ok ? " (no gameplay upscale gave its depth and motion)"
                              : " (a picture format it does not take)",
                 r < 0 ? ": refused" : "");
    }
    if (!on && want) g.off++;
    if (id) g.api->set_present(g.h, id);
}

bool xefg_making() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    return g.proxy && g.enabled;
}

void xefg_presented() {
    Fg& g = fg();
    std::lock_guard<std::mutex> lk(g.mu);
    if (!g.proxy) return;
    LsXefgStatus s{};
    int made = 0;
    if (g.api->status(g.h, &s) >= 0) {
        made = s.presented > 1 ? (int)s.presented - 1 : 0;
        g.made += (uint64_t)made;
        if (s.making && s.result < 0) g.failed++, g.last_failure = (int)s.result;
    }
    options_note_made_frames(made);   // (the FPS counter's shown frames, beside the game's: none is said too)
    if (++g.presents % kReportEvery) return;
    if (g.made || g.off || g.failed)   // (nothing to say while the row is Off: no line every 600 frames for it)
        logf("d3d12: Intel XeSS-FG: over the game's last %d frames, %llu made between them; %llu asked for with none made (the "
             "Insert menu open, or no gameplay upscale's depth and motion: Intel XeSS on the Upscaler row gives them); %llu "
             "failed%s%s",
             kReportEvery, (unsigned long long)g.made, (unsigned long long)g.off, (unsigned long long)g.failed,
             g.failed ? ", the last: " : "", g.failed ? g.api->result_name(g.last_failure) : "");
    if (g.made) logf("d3d12: Intel XeSS-FG: the HUD kept still in %llu of them", (unsigned long long)g.still);
    g.made = g.off = g.failed = g.still = 0;
}

}  // namespace d3d
