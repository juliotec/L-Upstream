"""Direct3D 12 present lock release and fast dirty-page mirror run lookup.

1. gpu/d3d12/d3d_present.cpp `present()` acquires `replay_mu` (`lk`) to record the copy and overlay, flush, and settle the
   recorder, then unlocks `lk` around `swap->Present(...)` so a VSync/DWM/driver present stall does not block replay submits
   and the watcher on `replay_mu`, then re-locks `lk` for post-present bookkeeping. Its fence value is queued to retire before
   the unlock: a submit that comes meanwhile takes the next one, and the values complete in the order they were queued.
2. gpu/d3d12/d3d_memory.cpp `memory_collect_written()` records the latest collection's page numbers in `collected_pages` so
   `memory_written_runs(..., gen, runs)` for `gen + 1 == gen_now` binary-searches the dirty pages instead of walking every
   region of every held mirror.

    python -I -B gpu/d3d12/tests/test_d3d12_present_unlock.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
PRESENT = ROOT / "gpu" / "d3d12" / "d3d_present.cpp"
MEMORY = ROOT / "gpu" / "d3d12" / "d3d_memory.cpp"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#define FAILED(hr) ((hr) < 0)
#define SUCCEEDED(hr) ((hr) >= 0)
#define TRUE 1
#define IID_PPV_ARGS(x) 0, (void**)(x)
using HRESULT = long;
using UINT = unsigned int;
constexpr HRESULT S_OK = 0;
constexpr HRESULT DXGI_STATUS_OCCLUDED = 0x087A0001;
constexpr UINT DXGI_PRESENT_ALLOW_TEARING = 0x200;
enum DXGI_FORMAT {
    DXGI_FORMAT_UNKNOWN = 0,
    DXGI_FORMAT_R8G8B8A8_UNORM = 28,
    DXGI_FORMAT_R16G16B16A16_FLOAT = 10,
};
enum { D3D12_RESOURCE_STATE_PRESENT = 0, D3D12_RESOURCE_STATE_COPY_DEST = 0x400, D3D12_RESOURCE_STATE_COPY_SOURCE = 0x800,
       D3D12_RESOURCE_STATE_RENDER_TARGET = 0x4 };
struct ID3D12Resource {};
struct ID3D12GraphicsCommandList {
    void CopyTextureRegion(const void*, UINT, UINT, UINT, const void*, const void*) {}
    void ClearRenderTargetView(int, const float*, UINT, const void*) {}
};
struct D3D12_TEXTURE_COPY_LOCATION { ID3D12Resource* pResource; int Type; };
enum { D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX = 1 };
struct D3D12_BOX { UINT a, b, c, d, e, f; };
inline void WaitForSingleObjectEx(void*, UINT, int) {}
using HWND = void*;
struct nvn_tex { struct { uint32_t width = 64, height = 64, format = 0; int samples = 1; } d; uint64_t gpu = 1; };

namespace lsvk {
struct PresentSourceRect { UINT x = 0, y = 0, w = 64, h = 64; };
inline PresentSourceRect present_source_rect(uint32_t w, uint32_t h, const int*) { return {0, 0, w, h}; }
namespace fps_stats { enum Kind { kGpuWait, kPace, kWaitRender }; }
struct FpsWait { FpsWait(fps_stats::Kind) {} };
inline void fps_wait(int, int64_t) {}
}

namespace d3d {

std::mutex replay_mu;
uint64_t push_value();
void retire_add(uint64_t value, uint64_t gpu, std::function<void()> after);
std::mutex gate_mu;
std::condition_variable gate_cv;
bool in_present = false;
bool release_present = false;
bool lock_while_presenting_failed = false;

void check_try_lock() {
    {
        std::unique_lock<std::mutex> g(gate_mu);
        gate_cv.wait(g, [] { return in_present; });
    }
    std::thread probe([] {
        if (!replay_mu.try_lock()) {
            lock_while_presenting_failed = true;
        } else {
            retire_add(push_value(), 0, {});   // (a submit that comes while the present blocks: the next value)
            replay_mu.unlock();
        }
        std::lock_guard<std::mutex> lk(gate_mu);
        release_present = true;
        gate_cv.notify_all();
    });
    probe.join();
}

struct Swap {
    Swap* get() { return this; }
    explicit operator bool() const { return true; }
    HRESULT Present(UINT, UINT) {
        {
            std::lock_guard<std::mutex> g(gate_mu);
            in_present = true;
            gate_cv.notify_all();
        }
        std::unique_lock<std::mutex> g(gate_mu);
        gate_cv.wait(g, [] { return release_present; });
        return S_OK;
    }
    HRESULT SetMaximumFrameLatency(UINT) { return S_OK; }
    UINT GetCurrentBackBufferIndex() { return 0; }
};

struct Target {
    struct { uint32_t width = 64, height = 64, format = 0; int samples = 1; } d;
    bool depth = false, drawn = true;
    DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
    struct Res { ID3D12Resource r; ID3D12Resource* get() { return &r; } } res;
} target_dummy;

struct Buf { ID3D12Resource r; ID3D12Resource* get() { return &r; } explicit operator bool() const { return true; } };
template <class T> struct Ref {
    T* p = nullptr;
    T* get() const { return p; }
    T** put() { return &p; }
    explicit operator bool() const { return p != nullptr; }
    T* operator->() const { return p; }
};
struct IDXGIAdapter3 { HRESULT QueryVideoMemoryInfo(int, int, void*) { return -1; } };
enum { DXGI_MEMORY_SEGMENT_GROUP_LOCAL = 0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL = 1 };
struct DXGI_QUERY_VIDEO_MEMORY_INFO { uint64_t CurrentUsage = 0, Budget = 0; };

Swap swap_obj;
Swap* swap = &swap_obj;
void* waitable = nullptr;
UINT latency_set = 0;
struct {
    std::atomic<bool> lost{false};
    bool tearing = true;
    struct Adapter { HRESULT QueryInterface(int, void**) { return -1; } } *adapter = nullptr;
} dev;
std::atomic<int64_t> presents{0};
std::atomic<int> shown_w{0}, shown_h{0};
UINT sw_w = 64, sw_h = 64;
DXGI_FORMAT sw_format = DXGI_FORMAT_R8G8B8A8_UNORM;
Buf buffers[2];
int buffer_views[2]{1, 2};
enum { kWorkPresentLock, kWorkMenu, kWorkPresent, kWorkFrameEnd };

struct FrameTrace {
    static FrameTrace open() { return {}; }
    void present(int64_t, int64_t) {}
};
FrameTrace frame_trace_open() { return {}; }
int64_t work_clock() { return 1; }
void work_add(int, int64_t) {}
void present_slow(long long, const int64_t (&)[7]) {}
struct ReplayScope { ~ReplayScope() {} };
void xell_present_begins() {}
bool xell_paces() { return true; }
UINT frame_latency() { return 2; }
void present_hold(std::unique_lock<std::mutex>&) {}
uint64_t pushed_n = 0;
uint64_t push_value() { return ++pushed_n; }
void present_anchor() {}
Target* target_for(const nvn_tex*) { return &target_dummy; }
bool draw_log_on() { return false; }
int64_t draw_log_frame() { return -1; }
DXGI_FORMAT swap_format_for(DXGI_FORMAT f) { return f; }
enum class Pass { present };
void diag_pass(Pass) {}
void swap_resize(UINT, UINT, DXGI_FORMAT) {}
ID3D12GraphicsCommandList* cmd() { static ID3D12GraphicsCommandList l; return &l; }
void target_state(Target*, int) {}
void barrier(ID3D12GraphicsCommandList*, ID3D12Resource*, int, int) {}
void list_copied() {}
void menu_frame(ID3D12Resource*, int, DXGI_FORMAT, UINT, UINT, UINT, UINT) {}
std::function<void()> shots_take(Target*, lsvk::PresentSourceRect, int64_t, ID3D12Resource*) { return {}; }
std::function<void()> shots_unwritten(const nvn_tex*, Target*, int64_t) { return {}; }
std::function<void()> targets_dump(int64_t) { return {}; }
std::function<void()> draw_log_after() { return {}; }
uint64_t cmd_flush() { return 1; }
namespace rec { void settle() {} }
void pipes_remade(int64_t) {}
void pipes_let_go(int64_t) {}
void fallback_warp_counters(int64_t) {}
void ui_sent(uint64_t) {}
void programs_released_drop() {}
void xell_submitted() {}
void xefg_present(uint32_t, bool) {}
uint32_t xell_frame() { return 1; }
void xell_present_starts() {}
void options_vsync_now(bool, unsigned* sync, bool* tear) { *sync = 0; *tear = false; }
bool xefg_proxy() { return false; }
void temporal_hudless(Target*, uint32_t, uint32_t, uint32_t, uint32_t) {}
bool xefg_due() { return false; }
void swap_framegen() {}
void xell_present_ends() {}
void xefg_presented() {}
void device_ok(HRESULT, const char*) {}
void frame_log_present() {}
void debug_messages() {}
int64_t draws_recorded() { return 0; }
int64_t draws_skipped() { return 0; }
void draw_log_present(int64_t, int64_t) {}
void draws_frame_end() {}
void pools_present(int64_t) {}
void textures_frame(int64_t) {}
void dev_counts_note() {}
void targets_pressure(int64_t) {}
void diag_present(int64_t, int64_t) {}
void texture_stats(int64_t*, int64_t*, int64_t*, int64_t*, int64_t*, int64_t*) {}
void left_out_report() {}
void copy_b2b_stats(int64_t* a, int64_t* b, int64_t* c) { *a = *b = *c = 0; }
std::string textures_line() { return ""; }
std::string targets_line() { return ""; }
std::string pipelines_line() { return ""; }
std::string vram_more_line() { return ""; }
std::vector<uint64_t> retired;   // (replay_mu: the values in the order they were queued, the order they complete in)
void retire_add(uint64_t value, uint64_t, std::function<void()>) { retired.push_back(value); }
void logf(const char*, ...) {}
void xell_sleep() {}
void swap_again(int64_t) {}
bool env_on(const char*) { return false; }

%(present_fn)s

// ---- fast dirty-page runs check ----
std::vector<uint32_t> mock_pages;
struct MockHost {
    int64_t collect_written(uint32_t** pages) {
        *pages = static_cast<uint32_t*>(std::malloc(sizeof(uint32_t) * (mock_pages.size() + 1)));
        for (size_t i = 0; i < mock_pages.size(); i++) (*pages)[i] = mock_pages[i];
        return (int64_t)mock_pages.size();
    }
    void free_pages(uint32_t* pages) { std::free(pages); }
} mock_host_obj;
MockHost* host = &mock_host_obj;
void homes_collected(uint32_t) {}
enum { kWorkCollect };
void work_add(int, int64_t, int64_t) {}

namespace {
%(tracking)s
}  // namespace
%(collect)s
%(generation)s
%(runs)s

}  // namespace d3d

int main() {
    using namespace d3d;
    std::thread waiter(check_try_lock);
    nvn_tex tex;
    const int crop[4]{0, 0, 64, 64};
    present(&tex, crop);
    waiter.join();
    if (lock_while_presenting_failed) {
        std::printf("FAIL: replay_mu still held during swap->Present()\n");
        return 1;
    }
    if (retired != std::vector<uint64_t>{1, 2}) {
        std::printf("FAIL: the present's value is queued after a submit's that came while it blocked\n");
        return 1;
    }

    mock_pages = {10, 11, 12, 25, 100, 101};
    memory_collect_written();
    const uint32_t before = memory_generation() - 1;
    std::vector<std::pair<uint64_t, uint64_t>> out;
    memory_written_runs(10ull << 12, 95ull << 12, before, &out);
    if (out.size() != 3 || out[0] != std::pair<uint64_t, uint64_t>{10ull << 12, 13ull << 12} ||
        out[1] != std::pair<uint64_t, uint64_t>{25ull << 12, 26ull << 12} ||
        out[2] != std::pair<uint64_t, uint64_t>{100ull << 12, 102ull << 12}) {
        std::printf("FAIL: collected dirty-page run mismatch (%%zu runs)\n", out.size());
        return 1;
    }
    std::printf("ok\n");
    return 0;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    present_src = PRESENT.read_text(encoding="utf-8")
    mem_src = MEMORY.read_text(encoding="utf-8")

    # Ensure memory_collect_written stores last collected dirty pages when memory_written_runs fast-paths
    collect_fn = block(mem_src, "void memory_collect_written() {")
    if "collected_pages" not in collect_fn:
        print("FAIL: memory_collect_written missing collected_pages fast path")
        return 1

    code = HARNESS % {
        "present_fn": block(present_src, "void present(const nvn_tex* t, const int crop[4]) {"),
        "tracking": between(mem_src, "constexpr uint64_t kPageShift = 12", "}  // namespace"),
        "collect": collect_fn,
        "generation": block(mem_src, "uint32_t memory_generation() {"),
        "runs": block(mem_src, "void memory_written_runs(uint64_t guest, uint64_t size, uint32_t gen,"),
    }
    with tempfile.TemporaryDirectory(prefix="d3d12-present-unlock-") as tmp:
        cpp = Path(tmp) / "test.cpp"
        exe = Path(tmp) / "test.exe"
        cpp.write_text(code, encoding="utf-8")
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", "-pthread", "-Wall", "-Wextra", "-Wno-unused-function",
                            "-Wno-unused-parameter", str(cpp), "-o", str(exe)] + (["-static"] if os.name == "nt" else []),
                           capture_output=True, text=True)
        if r.returncode:
            print("FAIL: build:", (r.stdout + r.stderr).strip())
            return 1
        r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
        out = (r.stdout + r.stderr).strip()
        if out:
            print(out)
        return r.returncode


if __name__ == "__main__":
    sys.exit(main())
