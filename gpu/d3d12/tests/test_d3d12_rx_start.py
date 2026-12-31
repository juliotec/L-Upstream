"""host/rx_backend.c rx_start with Direct3D 12 chosen: the back end that starts answers rx_startup_view, from before its start
(the Insert menu's banner and the UI fonts' language come from it), and one that does not start is forgotten for Vulkan's.

rx_start, forget_d3d12, d3d12_chosen and rx_startup_view are cut out and run on stand-ins for the two back ends.

    python -I -B gpu/d3d12/tests/test_d3d12_rx_start.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
RX = Path(__file__).resolve().parents[3] / "host" / "rx_backend.c"

HARNESS = r"""
#include <cstdio>
#include <cstdlib>
#include <cstring>
#ifndef _WIN32
#define _WIN32 1
#endif
typedef long LONG;
typedef void* PVOID;
struct LsStartupView { int from; };
struct LsVkRenderer { int (*start)(void*); int (*startup_view)(LsStartupView*); };
enum { LS_RENDERER_VULKAN, LS_RENDERER_DIRECT3D12, LS_RENDERER_NOT_STARTED };
#define InterlockedExchangePointer(at, v) swap_pointer((void**)(at), (void*)(v))
#define InterlockedCompareExchangePointer(at, a, b) (*(void**)(at))
#define InterlockedExchange(at, v) (*(at) = (v))
#define HOS_SETTING_START(name, otherwise) 1
static void* swap_pointer(void** at, void* v) { void* old = *at; *at = v; return old; }
static void hos_log(const char*, ...) {}
static void flush_early() {}
static int wgr_start(void*) { return 0; }
static void* GetProcAddress(void*, const char*) { return nullptr; }
static void *vk_module, *texture_decoder, *headset_pad_fn, *headset_rumble_fn, *gpu_writers_fn, *headset_head_fn, *headset_drawn_fn, *startup_renderer;
static const LsVkRenderer* vk;
static LONG renderer_now;
static void* guest_heap_fn;
static LONG guest_heap_known;
int rx_startup_view(LsStartupView* out);
static int asked() { LsStartupView v{0}; return rx_startup_view(&v) ? v.from : 0; }
static bool d3d12_starts;
static int during_12, during_vk;
static int start_12(void*) { during_12 = asked(); return d3d12_starts; }
static int start_vk(void*) { during_vk = asked(); return 1; }
static int view_12(LsStartupView* v) { v->from = 12; return 1; }
static int view_vk(LsStartupView* v) { v->from = 1; return 1; }
static const LsVkRenderer d12{start_12, view_12}, vulkan{start_vk, view_vk};
static const LsVkRenderer* load_vulkan(const char* dll) { return strstr(dll, "d3d12") ? &d12 : &vulkan; }
@forget@
@chosen@
@view@
@start@
static int bad;
static void expect(bool ok, const char* what) { if (!ok) printf("FAIL: %s\n", what), bad++; }
int main() {
    d3d12_starts = true;
    expect(rx_start(nullptr) == 1 && vk == &d12, "Direct3D 12 did not start");
    expect(during_12 == 12, "no start-up view from Direct3D 12 while it starts");
    expect(asked() == 12, "no start-up view from Direct3D 12 once it runs: no version on the banner, no menu language");
    forget_d3d12();
    expect(asked() == 0, "forget_d3d12 leaves the start-up view with a back end let go");
    d3d12_starts = false, vk = nullptr;
    expect(rx_start(nullptr) == 1 && vk == &vulkan, "Vulkan did not start after Direct3D 12 failed");
    expect(during_vk == 1 && asked() == 1, "the start-up view is not Vulkan's after Direct3D 12 failed");
    return bad ? 1 : 0;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    rx = RX.read_text(encoding="utf-8")
    code = HARNESS
    for name, mark in (("forget", "static void forget_d3d12(void) {"), ("chosen", "static int d3d12_chosen(void) {"),
                       ("view", "int rx_startup_view(LsStartupView *out) {"), ("start", "int rx_start(void *hwnd) {")):
        code = code.replace("@" + name + "@", block(rx, mark))
    static = ["-static"] if os.name == "nt" else []
    env = {k: v for k, v in os.environ.items() if k not in ("RX_D3D12", "HOS_D3D12")}
    with tempfile.TemporaryDirectory(prefix="d3d12-rx-start-") as tmp:
        src, exe = Path(tmp) / "t.cpp", Path(tmp) / "t.exe"
        src.write_text(code, encoding="utf-8")
        for cmd in ([args.cxx, "-std=c++20", "-w", str(src), "-o", str(exe)] + static, [str(exe)]):
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=300, env=env)
            if r.returncode:
                print((r.stdout + r.stderr).strip()[:4000])
                print("FAIL: rx_start with Direct3D 12 chosen")
                return 1
    print("PASS: the start-up view is the back end's that starts, Direct3D 12's from before its start, Vulkan's after it failed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
