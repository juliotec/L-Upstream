"""The Direct3D 12 back end starts on an Intel GPU alone, unless RX_D3D12_ANY_VENDOR=1 (gpu/d3d12/d3d_device.cpp
device_lacks).

It has played on Intel Arc alone since the port, and its earlier heads hung on an RTX 3070 and an RX 9070 XT. On any other
maker's GPU it does not start, and the host starts Vulkan (host/rx_backend.c); RX_D3D12_ANY_VENDOR=1 lets it start there,
for testing. The builder answers the same (builder/crates/build-driver/src/d3d12_gpu.rs lacks_on, offered).
  - device_lacks is cut out of the source and run here: an Intel GPU with what the draws need starts; NVIDIA's and AMD's
    do not, and start with RX_D3D12_ANY_VENDOR=1; a GPU that lacks binding tier 3, shader model 6.6 or GPU upload heaps
    is refused for that, and says which (LS_RENDERER_*, the Renderer row's line); another maker's says that first;
  - auto_adapter: the GPU device row at Auto goes past a card it does not start on to an Arc, never to a card with no
    memory of its own (an integrated GPU);
  - device_create passes the adapter's maker and the switch to it.

    python -I -B gpu/d3d12/tests/test_d3d12_intel_only.py [--cxx c++]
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
DEVICE = ROOT / "gpu" / "d3d12" / "d3d_device.cpp"
CAPS = ROOT / "game" / "settings_caps.h"
FN = "const char* device_lacks("

HARNESS = r"""
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <vector>

@@REASONS@@
@@FN@@
@@AUTO@@

int main() {
    constexpr uint32_t intel = 0x8086, nvidia = 0x10de, amd = 0x1002;
    int failures = 0, why = 0;
    const auto expect = [&](const char* what, const char* got, const char* has) {
        const bool ok = has ? got && std::strstr(got, has) : !got;
        if (!ok) {
            std::printf("FAIL: %s: %s\n", what, got ? got : "starts");
            failures++;
        }
    };
    expect("Intel Arc, all it needs", device_lacks(3, 6, true, intel, false, &why), nullptr);
    if (why) std::printf("FAIL: a reason with nothing lacking\n"), failures++;
    expect("NVIDIA, all it needs", device_lacks(3, 6, true, nvidia, false, &why), "Intel GPU");
    if (why != LS_RENDERER_NOT_INTEL) std::printf("FAIL: NVIDIA: reason %d\n", why), failures++;
    expect("AMD, all it needs", device_lacks(3, 6, true, amd, false, nullptr), "Intel GPU");
    expect("NVIDIA with RX_D3D12_ANY_VENDOR=1", device_lacks(3, 6, true, nvidia, true, nullptr), nullptr);
    expect("AMD with RX_D3D12_ANY_VENDOR=1", device_lacks(3, 6, true, amd, true, nullptr), nullptr);
    expect("Intel, binding tier 2", device_lacks(2, 6, true, intel, false, nullptr), "binding tier 3");
    expect("NVIDIA, shader model 6.5, the switch on", device_lacks(3, 5, true, nvidia, true, &why), "shader model 6.6");
    if (why != LS_RENDERER_OLD_DRIVER) std::printf("FAIL: shader model 6.5: reason %d\n", why), failures++;
    expect("Intel, no GPU upload heaps", device_lacks(3, 6, false, intel, false, &why), "upload heaps");
    if (why != LS_RENDERER_NO_REBAR) std::printf("FAIL: no resizable BAR: reason %d\n", why), failures++;
    expect("AMD, no GPU upload heaps", device_lacks(3, 6, false, amd, false, nullptr), "Intel GPU");
    constexpr uint64_t card = 8ull << 30, integrated = 128ull << 20;
    const auto takes = [&](const char* what, int got, int want) {
        if (got != want) std::printf("FAIL: %s: adapter %d, not %d\n", what, got, want), failures++;
    };
    takes("an Arc after an NVIDIA card", auto_adapter({false, true}, {card, card}), 1);
    takes("an Arc first", auto_adapter({true, true}, {card, card}), 0);
    takes("an integrated Intel GPU after an NVIDIA card", auto_adapter({false, true}, {card, integrated}), 0);
    takes("an integrated Intel GPU alone", auto_adapter({true}, {integrated}), 0);
    takes("an Arc after both", auto_adapter({false, true, true}, {card, integrated, card}), 2);
    takes("none", auto_adapter({false, false}, {card, card}), 0);
    std::printf("%d failures\n", failures);
    return failures ? 1 : 0;
}
"""


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    src = DEVICE.read_text(encoding="utf-8")
    fn = block(src, FN, where=DEVICE)
    caps = CAPS.read_text(encoding="utf-8")
    reasons = block(caps, "enum {\n    LS_RENDERER_VULKAN", where=CAPS) + ";"
    fails = []
    if "uint32_t vendor" not in fn.split("{", 1)[0]:
        print("FAIL: device_lacks does not take the adapter's maker: the back end starts on every GPU")
        return 1
    create = block(src, "bool device_create() {", where=DEVICE)
    if 'dev.vendor, env_on("RX_D3D12_ANY_VENDOR")' not in create:
        fails.append("device_create does not give device_lacks the adapter's maker and RX_D3D12_ANY_VENDOR")
    with tempfile.TemporaryDirectory(prefix="d3d12-intel-only-") as temporary:
        folder = Path(temporary)
        (folder / "intel_only.cpp").write_text(HARNESS.replace("@@FN@@", fn).replace("@@REASONS@@", reasons)
                                                 .replace("@@AUTO@@", block(src, "int auto_adapter(", where=DEVICE)), encoding="utf-8")
        exe = folder / "intel_only.exe"
        static = ["-static"] if os.name == "nt" else []
        for command in ([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", str(folder / "intel_only.cpp"),
                         "-o", str(exe)] + static, [str(exe)]):
            r = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)
            print(r.stdout + r.stderr, end="")
            if r.returncode:
                fails.append("%s exited with %d" % (Path(command[0]).name, r.returncode))
                break
    for f in fails:
        print("FAIL: " + f)
    if fails:
        return 1
    print("PASS: the Direct3D 12 back end starts on Intel GPUs alone, and on others with RX_D3D12_ANY_VENDOR=1")
    return 0


if __name__ == "__main__":
    sys.exit(main())
