"""The thread that opens the game's pools in place ahead of the Direct3D 12 replay, and the replay, never open the same pool, and
no pool opened is lost (gpu/d3d12/pools_ahead.h; docs/d3d12.md section 5).

The replay opened every pool the game made before its next draw: hundreds as an area loads, frames of up to 500 ms on an Arc A750,
and 1,857 of them, 2 s, at the first draw. A thread opens them now as the game makes them. Run here as it is, with made-up pools:
  - one opened ahead is taken once, by the replay, and not opened again; one not opened ahead is the replay's, and the thread
    leaves it alone from then until the replay said where it is;
  - the replay waits for a pool the thread is opening, and opens it itself when the thread could not;
  - one that ends before the pool the game made since is handed back to be released, and so is one the game freed;
  - with both going over the same pools as they come and go, 200 rounds: each pool opened by one of them, every one opened either
    taken or released, none twice.
And d3d_memory.cpp is checked to start the thread, but with RX_D3D12_NO_INPLACE.

    python -I -B gpu/d3d12/tests/test_d3d12_pools_ahead.py [--cxx clang++]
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
D3D12 = ROOT / "gpu" / "d3d12"

CODE = r"""
#include "pools_ahead.h"

#include <atomic>
#include <chrono>
#include <cstdio>
#include <set>
#include <thread>

static std::atomic<int> live{0};
struct Opened {
    uint64_t hi;
    explicit Opened(uint64_t h) : hi(h) { live++; }
    ~Opened() { live--; }
};
using Ahead = d3d::pools_ahead::Ahead<Opened>;
static int fails;
#define CHECK(c, what) do { if (!(c)) { fails++; printf("FAIL: %s\n", what); } } while (0)

int main() {
    std::unique_ptr<Opened> small;
    {
        Ahead a;
        CHECK(a.begin(0x1000), "the thread may open a pool nothing opened");
        CHECK(!a.begin(0x1000), "a pool begun is not begun again");
        a.finish(0x1000, std::make_unique<Opened>(0x2000));
        auto o = a.take(0x1000, 0x2000, &small);
        CHECK(o && !small, "the replay takes a pool opened ahead");
        CHECK(!a.begin(0x1000), "the thread leaves a pool alone while the replay takes it");
        a.taken();
        CHECK(a.begin(0x1000), "taken, the replay is past it (the thread looks whether it is opened after begin)");
        a.finish(0x1000, nullptr);
        CHECK(!a.take(0x1000, 0x2000, &small), "one is taken once, and one that did not open is the replay's to open");
        a.taken();
        CHECK(!a.take(0, 0x2000, &small) && !a.begin(0), "a pool at address 0 is one like the others");
        a.taken();
    }
    {
        Ahead a;
        a.begin(0x1000), a.finish(0x1000, std::make_unique<Opened>(0x2000));
        CHECK(!a.take(0x1000, 0x3000, &small) && small, "one that ends before the game's pool is handed back, not taken");
        a.taken(), small.reset();
        a.begin(0x1000), a.finish(0x1000, std::make_unique<Opened>(0x2000));
        a.begin(0x5000), a.finish(0x5000, std::make_unique<Opened>(0x6000));
        a.begin(0x8000);
        std::vector<std::unique_ptr<Opened>> gone;
        a.drop(&gone, [](uint64_t lo, uint64_t) { return lo == 0x5000; });
        CHECK(gone.size() == 1 && gone[0]->hi == 0x2000, "what the game freed is handed back, the rest and the one being opened stay");
        a.finish(0x8000, nullptr);
    }
    {   // the replay comes to the pool the thread is opening
        Ahead a;
        std::atomic<bool> done{false};
        a.begin(0x1000);
        std::thread t([&] {
            std::this_thread::sleep_for(std::chrono::milliseconds(30));
            done = true;
            a.finish(0x1000, std::make_unique<Opened>(0x2000));
        });
        auto o = a.take(0x1000, 0x2000, &small);
        CHECK(o && done, "the replay waits for the pool the thread is opening");
        a.taken(), t.join();
    }
    {   // both over the same pools
        Ahead a;
        constexpr int kRounds = 200, kPools = 64;
        std::atomic<int> opens[kPools], round{0}, at_end{0};
        std::atomic<bool> there[kPools];   // (opened and the replay's, as d3d_memory.cpp's opened says)
        int twice = 0, missing = 0;
        for (int i = 0; i < kPools; i++) opens[i] = 0, there[i] = false;
        std::thread t([&] {
            for (int r = 1; r <= kRounds; r++) {
                while (round < r) std::this_thread::yield();
                for (int i = 0; i < kPools; i++) {
                    if (!a.begin((uint64_t)i)) continue;
                    std::unique_ptr<Opened> o;
                    if (!there[i] && i % 7) opens[i]++, o = std::make_unique<Opened>(1);   // (every 7th does not open here)
                    a.finish((uint64_t)i, std::move(o));
                }
                at_end = r;
            }
        });
        for (int r = 1; r <= kRounds; r++) {
            round = r;
            std::vector<std::unique_ptr<Opened>> held;
            for (int i = 0; i < kPools; i++) {
                auto o = a.take((uint64_t)i, 1, &small);
                if (!o) opens[i]++, o = std::make_unique<Opened>(1);
                there[i] = true;
                a.taken();
                held.push_back(std::move(o));
            }
            while (at_end < r) std::this_thread::yield();
            for (int i = 0; i < kPools; i++) twice += opens[i] > 1, missing += opens[i] < 1, opens[i] = 0, there[i] = false;
        }
        t.join();
        CHECK(!twice, "a pool opened by both the thread and the replay");
        CHECK(!missing, "a pool opened by neither");
    }
    CHECK(live == 0, "a pool opened neither taken nor released");
    if (!fails) puts("ok: each pool is opened once, ahead or by the replay, and taken or released once");
    return fails ? 1 : 0;
}
"""


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    fails = []
    memory = (D3D12 / "d3d_memory.cpp").read_text(encoding="utf-8")
    start = block(memory, "void pools_ahead_start() {")
    if "std::thread(pools_ahead_main).detach()" not in start or 'env_on("RX_D3D12_NO_INPLACE")' not in start:
        fails.append("pools_ahead_start does not start the thread, or not by RX_D3D12_NO_INPLACE")
    if "pools_ahead_start();" not in block((D3D12 / "d3d_replay.cpp").read_text(encoding="utf-8"), "void replay_start() {"):
        fails.append("replay_start does not start the thread that opens the pools ahead")
    if "ahead.take(" not in block(memory, "Opened* open_pool(uint64_t lo, uint64_t hi) {"):
        fails.append("open_pool does not take what was opened ahead")
    static = ["-static"] if os.name == "nt" else ["-pthread"]   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
    with tempfile.TemporaryDirectory(prefix="d3d12-pools-ahead-") as temporary:
        cpp, exe = Path(temporary) / "pools_ahead_test.cpp", Path(temporary) / "pools_ahead_test.exe"
        cpp.write_text(CODE, encoding="utf-8")
        for command, what in (([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-I", str(D3D12), str(cpp), "-o",
                                str(exe)] + static, "pools_ahead.h does not build"), ([str(exe)], "pools_ahead.h loses or repeats a pool")):
            r = subprocess.run(command, capture_output=True, text=True, timeout=300)
            if (r.stdout + r.stderr).strip():
                print((r.stdout + r.stderr).strip())
            if r.returncode:
                fails.append(what)
                break
    for f in fails:
        print("FAIL: " + f)
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
