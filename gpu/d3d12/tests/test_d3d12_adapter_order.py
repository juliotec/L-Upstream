"""The Direct3D 12 back end plays on the card the GPU device row names (gpu/d3d12/d3d_device.cpp adapter_order).

device_create took the first high-performance adapter whatever the row said, and the settings page listed that card alone: a
choice saved on Vulkan was ignored, and could not be made here.
  - adapter_order is cut out of the source and run with gpu/vk/gpu_choice.h: the saved card by its PCI ids, wherever it is in
    the list; the second of two alike; one saved with no id by its place; one not here, Auto's order; RX_D3D12_ADAPTER over it;
  - device_create tries the adapters in that order, with the run's first settings;
  - the settings page gets every card and the id its choice is saved by (d3d_caps.cpp).

    python -I -B gpu/d3d12/tests/test_d3d12_adapter_order.py [--cxx clang++]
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
DEVICE, CAPS = ROOT / "gpu" / "d3d12" / "d3d_device.cpp", ROOT / "gpu" / "d3d12" / "d3d_caps.cpp"
ORDER = "std::vector<int> adapter_order("

HARNESS = r"""
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>
#include "gpu_choice.h"
@@ORDER@@
static int bad = 0;
static void is(const char* what, const std::vector<int>& got, const std::vector<int>& want) {
    if (got == want) return;
    std::printf("%s:", what);
    for (int i : got) std::printf(" %d", i);
    std::printf("\n");
    bad = 1;
}
int main() {
    const std::vector<std::string> names{"GeForce A", "Arc B", "Arc B", "Radeon C"};
    const std::vector<lsvk::gpu_choice::Card> cards{{0x10de, 1}, {0x8086, 2}, {0x8086, 2}, {0x1002, 3}};
    is("Auto", adapter_order(names, cards, nullptr, 0, "", nullptr), {0, 1, 2, 3});
    is("the saved card", adapter_order(names, cards, nullptr, 1, "1002:3:0", nullptr), {3, 0, 1, 2});
    is("the second alike", adapter_order(names, cards, nullptr, 1, "8086:2:1", nullptr), {2, 0, 1, 3});
    is("a place, no id", adapter_order(names, cards, nullptr, 2, "", nullptr), {1, 0, 2, 3});
    bool automatic = false;
    adapter_order(names, cards, nullptr, 0, "", &automatic);
    is("Auto is said", {automatic}, {1});
    adapter_order(names, cards, nullptr, 1, "8086:2:1", &automatic);
    is("a card chosen is not Auto", {automatic}, {0});
    adapter_order(names, cards, "Arc", 0, "", &automatic);
    is("nor the switch", {automatic}, {0});
    is("a card taken out", adapter_order(names, cards, nullptr, 2, "8086:9:0", nullptr), {0, 1, 2, 3});
    is("a place past the cards", adapter_order(names, cards, nullptr, 9, "", nullptr), {0, 1, 2, 3});
    is("the switch over the row", adapter_order(names, cards, "Arc", 4, "1002:3:0", nullptr), {1, 2});
    is("an empty switch", adapter_order(names, cards, "", 0, "1002:3:0", nullptr), {3, 0, 1, 2});
    return bad;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    src, fails = DEVICE.read_text(encoding="utf-8"), []
    if ORDER not in src:
        print("FAIL: d3d_device.cpp takes the first adapter: the GPU device row is not read")
        return 1
    create = block(src, "bool device_create() {")
    if "adapter_order(dev.gpu_names, dev.gpu_cards, want, rows.gpu_device, rows.gpu_device_id, &automatic)" not in create or \
            "const LsSettings& rows = settings_at_start();" not in create:
        fails.append("device_create: the adapters not tried in the row's order")
    caps = block(CAPS.read_text(encoding="utf-8"), "int caps_fill(LsCapabilities* out) {")
    if "gpu_choice::card_id(dev.gpu_cards, (int)i)" not in caps or "dev.gpu_names[i]" not in caps:
        fails.append("caps_fill: the cards and their ids not given to the settings page")
    with tempfile.TemporaryDirectory(prefix="d3d12-adapter-order-") as temporary:
        at, exe = Path(temporary) / "order.cpp", Path(temporary) / "order.exe"
        order = src[src.index(ORDER):]
        at.write_text(HARNESS.replace("@@ORDER@@", block(order, order[:order.index("{") + 1])), encoding="utf-8")
        static = ["-static"] if os.name == "nt" else []   # (llvm-mingw's C++ runtime is a DLL off PATH)
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-I", str(ROOT / "gpu" / "vk"), str(at), "-o",
                            str(exe)] + static, capture_output=True, text=True, timeout=600)
        if r.returncode:
            print(r.stderr[:3000])
            fails.append("adapter_order does not build")
        else:
            r = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
            if r.returncode:
                fails.append("the wrong order: " + r.stdout.strip())
    for f in fails:
        print("FAIL: " + f)
    if fails:
        return 1
    print("PASS: the Direct3D 12 back end plays on the card the GPU device row names, and lists every card that can play")
    return 0


if __name__ == "__main__":
    sys.exit(main())
