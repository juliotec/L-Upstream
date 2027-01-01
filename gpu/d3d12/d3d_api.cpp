// (longshot) longshot_d3d12.dll's one export, lsvk_init, and the renderer table it returns: the seam the Vulkan back end fills
// (gpu/vk/vk_api.h, its version included). host/rx_backend.c loads this DLL in place of longshot_vk.dll when RX_D3D12=1, and
// Vulkan when it does not start. docs/d3d12.md has the plan; M1 is a device, the swapchain, the op stream's CPU-visible
// operations, clears and presents.
//
// The host's option() and option_set() are the player's settings: the Insert menu's rows (gpu/vk/vk_menu.cpp, built into this
// DLL: d3d_menu.cpp), longshot_options.ini read at lsvk_init, before the host can ask, and answered as the Vulkan back end
// answers them (d3d_options.cpp); the control bridge's setting and setting_set are the menu's too. The members left null are
// the ones the host checks for null (host/rx_backend.c). Intel XeSS's (d3d_temporal.cpp) answers the host's camera jitter, and
// with its Native AA the 3D's scale.
#include "d3d_draw.h"
#include "d3d_options.h"
#include "d3d_prepare.h"
#include "d3d_temporal.h"
#include "d3d_ui.h"

#include "../vk/switches.h"
#include "../vk/vk_fps.h"

#include <cstdlib>
#include <cstring>
#include <vector>

namespace d3d {
namespace {

std::string description;

/// This DLL's folder (as the translator's own_folder, d3d_shader.cpp)
std::wstring own_folder() {
    HMODULE self = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<LPCWSTR>(&own_folder), &self);
    const std::wstring p = module_path(self);
    const size_t slash = p.find_last_of(L"\\/");
    return slash == std::wstring::npos ? L"." : p.substr(0, slash);
}

/// Whether Mesa's spirv_to_dxil.dll is where the translator looks for it (d3d_shader.cpp mesa(): RX_D3D12_MESA, a folder or
/// the DLL, else beside this DLL: never by its name alone, which Windows looks for in the folder the game was started from too), with the two calls it takes. Without it this back end draws
/// nothing, so lsvk_init does not start it and the host starts Vulkan (host/rx_backend.c rx_start). The one found stays
/// loaded: the translator's LoadLibraryExW takes the same
bool translator_found() {
    std::vector<std::wstring> tries;
    if (const char* e = getenv("RX_D3D12_MESA"); e && *e) {
        std::wstring w = widen(e);
        if (w.size() < 4 || _wcsicmp(w.c_str() + w.size() - 4, L".dll")) w += L"\\spirv_to_dxil.dll";
        tries.push_back(w);
    }
    tries.push_back(own_folder() + L"\\spirv_to_dxil.dll");
    for (const std::wstring& t : tries) {
        HMODULE h = LoadLibraryExW(load_path(t).c_str(), nullptr, LOAD_WITH_ALTERED_SEARCH_PATH);
        if (!h) continue;
        if (GetProcAddress(h, "spirv_to_dxil") && GetProcAddress(h, "spirv_to_dxil_free")) return true;
        FreeLibrary(h);
    }
    return false;
}

/// Whether the host loaded this DLL as longshot_vk.dll, Vulkan's: a game whose host knows no Direct3D 12 back end, this one
/// put in Vulkan's place (the swap zip's use-d3d12.bat). Such a host has logged "report: renderer Vulkan" before start()
bool loaded_as_vulkan() {
    HMODULE self = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<LPCWSTR>(&loaded_as_vulkan), &self);
    const std::wstring p = module_path(self);
    const size_t slash = p.find_last_of(L"\\/");
    return !_wcsicmp(p.c_str() + (slash == std::wstring::npos ? 0 : slash + 1), L"longshot_vk.dll");
}

int api_start(void* hwnd) {
    static bool started;
    if (started) return 1;
    // (the crash report's renderer is the log's last "report: renderer " line, builder/crates/crash/src/facts.rs. Under its
    // own name host/rx_backend.c has said Direct3D 12 before this start(); under Vulkan's the host said Vulkan, so this
    // start says it, before the swapchain, Intel XeSS and the shader preparation)
    if (loaded_as_vulkan()) logf("report: renderer Direct3D 12");
    lsvk::switches::report(_environ, [](const char* line) {
        logf("d3d12: %s", strncmp(line, "vk: ", 4) ? line : line + 4);
    });
    if (!present_start(hwnd)) {
        // (host/rx_backend.c starts Vulkan on the same window next: nothing of this back end's holds the window or runs
        // beside it. The device stays, unused, with the DLL)
        present_stop();
        heap_close_whole();
        logf("d3d12: the window's swapchain was not made: this back end does not start");
        return 0;
    }
    if (env_on("LONGSHOT_PREPARE_ONLY")) {
        // (longshot --prepare-shaders with RX_D3D12=1, host/rx_backend.c rx_prepare_shaders: no window and no game, only
        // the shader list translated into the program cache, here, to its end; no XeSS. 0: it did not finish, and Vulkan's
        // preparation runs next in this process. No replay: the preparation submits nothing, and the replay's threads (the
        // retirer, the watcher, the pools opened ahead) would run beside Vulkan's for nothing)
        if (!prepare_start()) return 0;
        started = true;
        return 1;
    }
    replay_start();
    menu_window_known();   // (Auto (this PC)'s hardware, the window's screen among it: as the Vulkan back end, at its start)
    temporal_start();   // (Intel XeSS, when asked for: its library, a context and its pipelines built meanwhile)
    prepare_start();    // (RX_D3D12_PREPARE=1: the shader list translated into the program cache, the game going on)
    started = true;
    playing = true;
    if (dev.lost) device_ok(DXGI_ERROR_DEVICE_REMOVED, "the start");   // (lost while it started: said and ended there)
    logf("d3d12: started on %s (M2: draws with the programs translated to DXIL, sampled textures)", dev.name.c_str());
    return 1;
}
void api_resize(int width, int height) { present_resize(width, height); }
const char* api_describe() { return description.c_str(); }
void api_stats(int64_t* draws, int64_t* skipped, int64_t* pipelines) {
    draw_stats(draws, nullptr, nullptr, nullptr);
    if (skipped) *skipped = draws_skipped();
    if (pipelines) *pipelines = 0;
}
// (the FPS counter's Breakdown, vk_fps.h FpsRender: the entries that replay or wait on the game's thread are the renderer's time
// there, the waits in them taken out; a present ends the game's frame first, as the Vulkan back end's)
void api_submit(const uint64_t* handles, int n) {
    lsvk::FpsRender fr;
    submit(handles, n, 0);
}
uint64_t api_fence() { return fence_now(); }
uint64_t api_pushed() { return pushed_now(); }
uint64_t api_replayed() { return replayed_now(); }
int api_wait(uint64_t fence, uint64_t timeout_ns) {
    lsvk::FpsRender fr;
    return wait_for(fence, timeout_ns);
}
void api_wait_writebacks_reading(const void*, uint64_t) {}   // (nothing the GPU drew is written back yet)
void api_finish() {
    lsvk::FpsRender fr;
    finish();
}
void api_present(const nvn_tex* t, const int crop[4]) {
    lsvk::fps_presented();   // (the FPS counter: the game's frame ends here, on its presenting thread)
    lsvk::FpsRender fr;
    present(t, crop);
}
void api_register_texture(int id, const nvn_tex* t, const nvn_view* v) { texture_registration(id, t, v); }
void api_register_sampler(int id, const nvn_samp_par* p) { sampler_registration(id, p); }
void api_set_texture_pool_size(int) {}
void api_texture_released(const nvn_tex* t) { target_released_note(t); }
void api_program_released(const nvn_prog* p) { program_released(p); }
// (ReadTexels, WriteTexels: the CPU's copies, after what the GPU's timeline writes before them, as the Vulkan back end)
void api_read_texels(const nvn_tex* t, unsigned level, unsigned layer0, const NVNcopyRegion* r, uint8_t* dst, uint64_t row,
                     uint64_t img) {
    lsvk::FpsRender fr;
    finish();
    texels(t, level, layer0, r, dst, row, img, false);
}
void api_write_texels(const nvn_tex* t, unsigned level, unsigned layer0, const NVNcopyRegion* r, const uint8_t* src,
                      uint64_t row, uint64_t img) {
    lsvk::FpsRender fr;
    finish();
    texels(t, level, layer0, r, const_cast<uint8_t*>(src), row, img, true);
}
// (what a shader stores into a pool opened in place is in guest memory once the GPU passed it, which the game's wait before this
// saw; the rest of what the GPU writes the retire thread writes, in order. Only noted: a range the CPU reads is never left out of
// the copies back, RX_D3D12_BACK_LEAVE)
void api_invalidate(uint64_t gpu, uint64_t size) { homes_invalidated(host->gpu_guest(gpu), size); }
// (version 31: what the host asks before it gives up the game thread's virtual core for nvn_invalidate. Nothing here waits:
// done, the core kept)
int api_invalidate_quick(uint64_t gpu, uint64_t size) { return api_invalidate(gpu, size), 1; }
// (asked as the game gives [lo, hi) back: covered, the host zeroes its pages in place)
int api_guest_imported(uint64_t lo, uint64_t hi) {
    if (!inplace_covers(lo, hi)) return 0;
    homes_given_back(lo, hi);
    return 1;
}
void api_event_signal(uint64_t gpu, uint32_t value) {
    lsvk::FpsRender fr;
    event_signal(gpu, value);
}
void api_submit_q(const uint64_t* handles, int n, uint64_t queue) {
    lsvk::FpsRender fr;
    submit(handles, n, queue);
}
uint64_t api_fence_q(uint64_t queue) { return fence_of(queue); }
void api_jitter_sample(LsVkJitter* out) { *out = temporal_jitter_sample(); }
void api_frame_info(int64_t* presents, int64_t* draws, int* width, int* height) { frame_info(presents, draws, width, height); }
// (version 71: the game's settings, as snapshots it keeps for the run: d3d_settings.cpp)
int api_settings_apply(const LsSettings* now, const LsSettings* at_start) { return settings_take(now, at_start); }
int api_capabilities(LsCapabilities* out) { return caps_fill(out); }
int api_renderer_status(LsRendererStatus* out) { return status_fill(out); }
int api_display_refresh_mhz() { return display_mhz(); }
int api_frame_stats(LsFrameStats* out, int detail) { return stats_fill(out, detail); }
int api_frame_samples(LsStatsColumn* out, int cap, int64_t since_ns) { return samples_fill(out, cap, since_ns); }
int api_startup_view(LsStartupView* out) { return startup_fill(out); }
int api_shot(const char* path, int64_t after, void (*done)(void* ctx, int64_t present, int ok), void* ctx) {
    return shot(path, after, done, ctx);
}

/// (the host's slow stretch line, any thread) The jobs first: one leaves only once its pipeline is counted
int api_pipeline_builds(int64_t* built) {
    const int under_way = jobs_pending();
    const WorkTotals w = work_totals();
    *built = w.n[kWorkPipeline] + w.n[kWorkCompute] + w.n[kWorkStored] + w.n[kWorkRemade];
    return under_way;
}

const LsVkRenderer table = {
    .version = LSVK_API_VERSION,
    .start = api_start,
    .resize = api_resize,
    .describe = api_describe,
    .stats = api_stats,
    .nvn_submit = api_submit,
    .nvn_fence = api_fence,
    .nvn_pushed = api_pushed,
    .nvn_replayed = api_replayed,
    .nvn_wait = api_wait,
    .wait_writebacks_reading = api_wait_writebacks_reading,
    .nvn_finish = api_finish,
    .nvn_present = api_present,
    .nvn_register_texture = api_register_texture,
    .nvn_register_sampler = api_register_sampler,
    .nvn_set_texture_pool_size = api_set_texture_pool_size,
    .nvn_texture_released = api_texture_released,
    .nvn_program_released = api_program_released,
    .nvn_read_texels = api_read_texels,
    .nvn_write_texels = api_write_texels,
    .nvn_invalidate = api_invalidate,
    .guest_imported = api_guest_imported,
    .nvn_event_signal = api_event_signal,
    .nvn_submit_q = api_submit_q,
    .nvn_fence_q = api_fence_q,
    .jitter_sample = api_jitter_sample,
    .frame_info = api_frame_info,
    .shot = api_shot,
    .nvn_invalidate_quick = api_invalidate_quick,
    .settings_apply = api_settings_apply,
    .capabilities = api_capabilities,
    .renderer_status = api_renderer_status,
    .startup_view = api_startup_view,
    .frame_stats = api_frame_stats,
    .frame_samples = api_frame_samples,
    .display_refresh_mhz = api_display_refresh_mhz,
    .pipeline_builds = api_pipeline_builds,
};

/// The settings as the back end starts: the game hands its snapshot over (settings_apply) before start, as to Vulkan
void settings_load() { logf("d3d12: settings: %s", options_summary().c_str()); }

}  // namespace
}  // namespace d3d

const LsVkRenderer* lsvk_init(const LsVkHost* host) {
    if (!host || host->version != LSVK_API_VERSION) return nullptr;
    d3d::host = host;
    if (!d3d::translator_found()) {   // (nothing would be drawn: nothing made here, the host starts Vulkan instead)
        d3d::logf("d3d12: no spirv_to_dxil.dll (beside longshot_d3d12.dll, or RX_D3D12_MESA): this back end does not "
                  "start");
        return nullptr;
    }
    // (the game's settings before anything here reads one, as vk_main.cpp lsvk_init takes them: the program cache's stamp
    // reads the task mesh cap the run starts with)
    if (host->game_settings && host->game_settings_at_start)
        (void)d3d::settings_take(host->game_settings(), host->game_settings_at_start());
    if (!d3d::device_create()) return nullptr;
    d3d::description = d3d::dev.name + " (Direct3D 12)";
    d3d::settings_load();   // (Intel XeSS and the preparation start with the back end: api_start, the swapchain made)
    return &d3d::table;
}

// Why the start that failed did, LS_RENDERER_* (0: no reason of its own, the log says it), for the Insert menu's Renderer
// row: host/rx_backend.c rx_start looks it up by name, the module kept loaded
extern "C" __declspec(dllexport) int lsvk_start_refused(void) { return d3d::start_refused; }

// The game makes its heap, [lo, hi) of guest memory, and does not have it yet (host/rx_backend.c rx_guest_heap, once
// lsvk_init returned): opened in place there, while nothing writes it. Looked up by name
extern "C" __declspec(dllexport) void lsvk_guest_heap(uint64_t lo, uint64_t hi) { d3d::heap_open_whole(lo, hi); }

// The window is being closed or the game quit (host/rx_backend.c rx_close_asked, before the process ends): the performance
// summary's last (perf_report.cpp), as the Vulkan back end's lsvk_close_asked writes it. Looked up by name
extern "C" __declspec(dllexport) void lsvk_close_asked(void) { lsvk::perf_report_final(-1); }
