"""Queued submits in d3d_replay.cpp `run()` share one open command list until the last submit or a wait stop.

Cuts `run()`, `step()`, `send_at_stop()`, `stopped_update()`, and `retired_ready()` from gpu/d3d12/d3d_replay.cpp and
verifies:
1. Three queued submits on one queue call `cmd_flush()` once (not once per submit), and all three Retire entries receive
   that flush's GPU fence value and become ready.
2. When submit 1 finishes without waiting and submit 2 hits an unsatisfied wait,
   submit 1's Retire entry is still marked ready with a signaled GPU fence so the retirer thread never deadlocks.

    python -I -B gpu/d3d12/tests/test_d3d12_run_batch.py [--cxx clang++]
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
REPLAY = ROOT / "gpu" / "d3d12" / "d3d_replay.cpp"
RENDER = ROOT / "gpu" / "render"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <set>
#include <unordered_map>
#include <utility>
#include <vector>

#include "rx_nvn.h"

namespace d3d {

void logf(const char*, ...) {}
bool env_on(const char* n) { const char* v = std::getenv(n); return v && *v && std::strcmp(v, "0"); }
struct Host {
    int (*ab_value)(const char*, int) = nullptr;
    uint64_t (*now_ns)() = []() -> uint64_t { return 1; };
} host_obj;
Host* host = &host_obj;

uint64_t flushes = 0;
bool list_open = false;
uint64_t cmd_flush() {
    if (list_open) {
        flushes++;
        list_open = false;
    }
    return flushes;
}
bool cmd_open() { return list_open; }
int64_t drawn_unsent() { return 0; }
int64_t work_clock() { return 1; }
int64_t diag_clock() { return 1; }
enum { kWorkSend };
void work_add(int, int64_t) {}
void work_ran(int64_t, int) {}
using RunDetail = int;
void diag_replay_ran(int64_t, int64_t) {}
void diag_stopped(int64_t, int64_t) {}
struct ReplayScope { ~ReplayScope() {} };
struct Attachment {};
struct State {};
void memory_collect_written() {}
void register_texture(int, const nvn_tex*, const nvn_view*) {}
void register_sampler(int, const nvn_samp_par*) {}

struct RegistrationsView { uint64_t tex = ~0ull, samp = ~0ull; };
void registrations_keep(bool) {}
void registrations_read_as(const RegistrationsView&) {}

%(globals)s
%(queues)s

bool replay(Queue&, Pending& p) {
    if (p.off == 1) return false;   // (off==1: stopped at a wait)
    list_open = true;
    return true;
}

%(stopped_update)s
std::vector<Retire*> run_ended;
%(retired_ready)s
%(send_at_stop)s
%(run_fn)s

}  // namespace d3d

int main() {
    using namespace d3d;
    Queue q;
    const auto open = [] { return retire_open.emplace_back(std::make_unique<Retire>()).get(); };
    const auto ready = [](const Retire* r) {   // (handed to the retirer)
        for (const auto& o : retire_q)
            if (o.get() == r) return true;
        return false;
    };
    Retire* r[3] = {open(), open(), open()};
    for (int i = 0; i < 3; i++) {
        Pending p;
        p.value = (uint64_t)(i + 1);
        p.retire = r[i];
        q.pending.push_back(std::move(p));
    }
    const uint64_t f0 = flushes;
    if (!run(q)) {
        std::printf("FAIL: queued run unexpectedly parked\n");
        return 1;
    }
    if (flushes != f0 + 1) {
        std::printf("FAIL: 3 queued submits flushed %%llu times, expected 1\n", (unsigned long long)(flushes - f0));
        return 1;
    }
    for (int i = 0; i < 3; i++) {
        if (!ready(r[i]) || r[i]->gpu != flushes) {
            std::printf("FAIL: submit %%d retire state wrong (ready=%%d gpu=%%llu)\n", i, (int)ready(r[i]),
                        (unsigned long long)r[i]->gpu);
            return 1;
        }
    }

    // Submit 0 finishes, submit 1 parks at wait (off == 1) even with NO_SEND_AT_STOP=1: submit 0 must still retire cleanly
    Queue q2;
    Retire *s0 = open(), *s1 = open();
    Pending p0, p1;
    p0.value = 10;
    p0.retire = s0;
    p1.value = 11;
    p1.off = 1;
    p1.retire = s1;
    q2.pending.push_back(std::move(p0));
    q2.pending.push_back(std::move(p1));
    if (run(q2)) {
        std::printf("FAIL: expected queue to park on second submit wait\n");
        return 1;
    }
    if (!ready(s0) || s0->gpu == 0) {
        std::printf("FAIL: finished submit before wait stop did not retire\n");
        return 1;
    }
    if (ready(s1)) {
        std::printf("FAIL: parked submit marked ready prematurely\n");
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
    src = REPLAY.read_text(encoding="utf-8")
    code = HARNESS % {
        "globals": between(src, "struct Deferred {", "template <class T>\nconst T* payload(const nvn_op_hdr* h) {"),
        "queues": between(src, "struct ReplayAt {", "\n// A submit replayed from where it stopped"),
        "stopped_update": block(src, "void stopped_update() {"),
        "retired_ready": block(src, "void retired_ready(Retire* r, uint64_t gpu) {") + "\n" +
        block(src, "void run_ended_ready(uint64_t gpu) {") + "\n" + block(src, "void retire_part(Retire& r) {"),
        "send_at_stop": block(src, "void send_at_stop() {"),
        "run_fn": block(src, "void registrations_make() {") + block(src, "struct HoldRegistrations {") + ";\n" +
        block(src, "bool run(Queue& q) {"),
    }
    with tempfile.TemporaryDirectory(prefix="d3d12-run-batch-") as tmp:
        cpp = Path(tmp) / "test.cpp"
        exe = Path(tmp) / "test.exe"
        cpp.write_text(code, encoding="utf-8")
        r = subprocess.run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function",
                            "-Wno-unused-parameter", "-I", str(RENDER), str(cpp), "-o", str(exe)] +
                           (["-static"] if os.name == "nt" else ["-pthread"]), capture_output=True, text=True)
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
