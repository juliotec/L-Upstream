"""A lost device ends the game and says why (gpu/d3d12/d3d_device.cpp device_ok, end_lost), as the Vulkan back end's does.

The game went on with a frozen picture and one line in the log. device_ok and end_lost are cut out of the source and run with a
made-up device, each case in a process of its own:
  - a failure with the device still there is logged, and nothing ends;
  - a device lost before the game plays on this back end (a start, a preparation alone) ends nothing: the start fails, and
    Vulkan's follows;
  - lost while it plays: the reports, then the line the crash window reads by its prefix (host/hos_report_prefixes.h), the log
    flushed, and the process ended with Vulkan's exit status, 3;
  - lost while it started, and seen as the start ends: the same.

    python -I -B gpu/d3d12/tests/test_d3d12_device_lost.py [--cxx clang++]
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
ROOT = Path(__file__).resolve().parents[3]
DEVICE, API = ROOT / "gpu" / "d3d12" / "d3d_device.cpp", ROOT / "gpu" / "d3d12" / "d3d_api.cpp"

HARNESS = r"""
#include <atomic>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include "hos_report_prefixes.h"
typedef int32_t HRESULT;
constexpr HRESULT S_OK = 0, E_FAIL = (HRESULT)0x80004005, DXGI_ERROR_DEVICE_HUNG = (HRESULT)0x887A0006,
                  DXGI_ERROR_DEVICE_REMOVED = (HRESULT)0x887A0005, DXGI_ERROR_DEVICE_RESET = (HRESULT)0x887A0007,
                  DXGI_ERROR_DRIVER_INTERNAL_ERROR = (HRESULT)0x887A0020;
#define SUCCEEDED(hr) ((hr) >= 0)
#define FAILED(hr) ((hr) < 0)
static int GetCurrentProcess() { return 0; }
static void TerminateProcess(int, int status) { std::fflush(stdout); std::_Exit(status); }
struct FakeDevice { HRESULT why = S_OK; HRESULT GetDeviceRemovedReason() { return why; } };
static FakeDevice fake;
static struct { FakeDevice* dev = &fake; std::atomic<bool> lost{false}; } dev;
static void logf(const char* f, ...) { va_list a; va_start(a, f); std::vprintf(f, a); va_end(a); std::printf("\n"); }
static struct Host { void (*log_flush)() = [] { std::printf("(flushed)\n"); }; } host_table, *host = &host_table;
static void dred_report() { std::printf("(dred)\n"); }
namespace lsvk {
namespace perf_report { constexpr int kDeviceLost = 1; }
static void perf_report_final(int) { std::printf("(perf)\n"); }
static std::atomic<bool> perf_measure{true};
}
static std::atomic<bool> playing{false};
@@END@@
@@OK@@
int main(int, char** v) {
    const int which = std::atoi(v[1]);
    if (which == 0) playing = true, device_ok(E_FAIL, "a call");
    if (which >= 1) fake.why = DXGI_ERROR_DEVICE_HUNG;
    if (which == 1) device_ok(DXGI_ERROR_DEVICE_REMOVED, "a call"), device_ok(DXGI_ERROR_DEVICE_REMOVED, "a call");
    if (which == 2) playing = true, device_ok(DXGI_ERROR_DEVICE_REMOVED, "a call");
    if (which == 3) device_ok(DXGI_ERROR_DEVICE_REMOVED, "a call"), playing = true, device_ok(DXGI_ERROR_DEVICE_REMOVED, "the start");
    std::printf("went on\n");
    return 0;
}
"""


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    device, fails = DEVICE.read_text(encoding="utf-8"), []
    start = block(API.read_text(encoding="utf-8"), "int api_start(void* hwnd) {")
    alone, playing = start.find('env_on("LONGSHOT_PREPARE_ONLY")'), start.find("playing = true;")
    if not 0 <= alone < start.find("replay_start();") < playing or "if (dev.lost) device_ok(" not in start[playing:]:
        fails.append("api_start: the game plays from the start's end, never in a preparation alone, and a device lost meanwhile ends it")
    code = HARNESS.replace("@@END@@", block(device, "[[noreturn]] static void end_lost(HRESULT why) {"))
    code = code.replace("@@OK@@", block(device, "bool device_ok(HRESULT hr, const char* what) {"))
    with tempfile.TemporaryDirectory(prefix="d3d12-device-lost-") as temporary:
        at, exe = Path(temporary) / "lost.cpp", Path(temporary) / "lost.exe"
        at.write_text(code, encoding="utf-8")
        static = ["-static"] if os.name == "nt" else []   # (llvm-mingw's C++ runtime is a DLL off PATH)
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", "-I" + str(ROOT / "host"), str(at), "-o", str(exe)] + static,
                           capture_output=True, text=True, timeout=600)
        if r.returncode:
            fails.append("does not build: " + r.stderr[:3000])
        for which, status, what in ((0, 0, "a failure with the device there"), (1, 0, "lost before it plays"),
                                    (2, 3, "lost while it plays"), (3, 3, "lost while it started")) if not r.returncode else ():
            got = subprocess.run([str(exe), str(which)], capture_output=True, text=True, timeout=60)
            lines = got.stdout.splitlines()
            told = [n for n, line in enumerate(lines) if line.startswith("vk: FATAL: the GPU device was lost (Direct3D 12, 0x887a0006, the GPU hung)")]
            good = got.returncode == status and (len(told) == 1) == (status == 3) and lines.count("(dred)") == (which > 0)
            if status:
                good = good and lines.index("(perf)") < told[0] and lines[told[0] + 1:] == ["(flushed)"]
            if not good:
                fails.append("%s: exit %d\n%s" % (what, got.returncode, got.stdout))
    for f in fails:
        print("FAIL: " + f)
    if not fails:
        print("ok: a device lost while the game plays ends it, and says why")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
