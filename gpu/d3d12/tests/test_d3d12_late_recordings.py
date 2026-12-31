"""The Direct3D 12 back end puts a submission's recordings together before its replay reads them (gpu/d3d12/d3d_replay.cpp
submit).

Since #4854 the host copies no called recording of more than 1 KB into its caller: the submission gets a buffer of the whole
size that holds nothing but a NOP_CALL naming its pieces (gpu/render/rx_nvn.h nvn_late), and the renderer calls nvn_late_fill
before it reads it. The Vulkan back end did; this one read the empty buffer as records and the game crashed at its first
frame (0xc0000005 in run(), the next record's address made of what the pool had left there).

  1. A recording as it is reaches the replay unchanged.
  2. One with its pieces listed is whole when the replay starts, the records only the list has included.
  3. The same for a submission left behind a queue that is stopped at a wait.
  4. A null handle is left alone.

submit() is cut from the source and compiled with stand-ins for the queues. No game or GPU.

python -I -B gpu/d3d12/tests/test_d3d12_late_recordings.py [--cxx g++]
"""
import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (python -I leaves the check's own folder off the path)
from srccut import block  # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]
ROOT = Path(__file__).resolve().parents[3]

HEAD = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <deque>
#include <memory>
#include <mutex>
#include <unordered_map>
#include <vector>
#include "gpu/render/rx_nvn.h"
struct Retire { uint64_t value = 0; };
struct Pending { uint64_t value = 0; std::vector<uint64_t> handles; Retire* retire = nullptr; int view = 0; };
struct Queue { std::deque<Pending> pending; };
struct HoldRegistrations { ~HoldRegistrations() {} };
std::mutex replay_mu, retire_mu, last_mu;
std::unordered_map<uint64_t, Queue> queues;
std::unordered_map<uint64_t, uint64_t> last_values;
std::vector<std::unique_ptr<Retire>> retire_open;
int parked_count = 0;
bool stopped = false;                    // (a queue at a wait: run() leaves what it has)
std::vector<uint32_t> seen;              // (the ops the replay walked)
void catch_up() {}
void memory_collect_written() {}
void settle() {}
void work_report() {}
int registrations_now() { return 0; }
uint64_t push_value() { static uint64_t v; return ++v; }
bool run(Queue& q) {
    if (stopped) return false;
    for (; !q.pending.empty(); q.pending.pop_front())
        for (const uint64_t h : q.pending.front().handles)
            for (const uint8_t* o = (const uint8_t*)(uintptr_t)h; o;) {
                nvn_op_hdr r;
                std::memcpy(&r, o, sizeof r);
                seen.push_back(r.op);
                if (r.op == NOP_END || r.op >= NOP_COUNT_ || r.size < sizeof r || seen.size() > 64) break;
                o += r.size;
            }
    return true;
}
"""

TAIL = r"""
struct Rec {   // (records of 16 bytes, their payload their number)
    std::vector<uint64_t> w;
    Rec& op(uint32_t op) {
        const nvn_op_hdr h{op, 16};
        uint64_t u;
        std::memcpy(&u, &h, 8);
        w.push_back(u), w.push_back(w.size());
        return *this;
    }
};
static int failures = 0;
static void expect(const char* what, std::vector<uint32_t> ops) {
    if (seen != ops) {
        std::printf("FAIL: %s: the replay walked", what);
        for (const uint32_t o : seen) std::printf(" %u", o);
        std::printf("\n");
        failures++;
    }
    seen.clear();
}
int main() {
    const std::vector<uint32_t> whole{NOP_BEGIN, NOP_SCISSOR, NOP_VIEWPORTS, NOP_WAIT_EVENT, NOP_SCISSOR, NOP_END};
    Rec plain;
    for (const uint32_t o : whole) plain.op(o);
    const std::vector<uint64_t> before = plain.w;
    uint64_t h[2] = {(uint64_t)(uintptr_t)plain.w.data(), 0};
    submit(h, 2, 1);
    expect("a recording as it is, and a null handle", whole);
    if (plain.w != before) std::printf("FAIL: a recording as it is was written\n"), failures++;

    Rec caller, called;   // (the caller's own records, and the recording it calls)
    caller.op(NOP_BEGIN).op(NOP_SCISSOR).op(NOP_END);
    called.op(NOP_VIEWPORTS);
    const nvn_late_seg segs[] = {{(uint64_t)(uintptr_t)caller.w.data(), 0, 32},
                                 {(uint64_t)(uintptr_t)called.w.data(), 32, 16},
                                 {(uint64_t)(uintptr_t)&caller.w[2], 64, 16},
                                 {(uint64_t)(uintptr_t)&caller.w[4], 80, 16}};
    uint8_t reads[sizeof(nvn_late_read) + 16] = {};   // (the wait is in no piece)
    const nvn_late_read r{48, 16};
    const nvn_op_hdr wait{NOP_WAIT_EVENT, 16};
    std::memcpy(reads, &r, sizeof r), std::memcpy(reads + sizeof r, &wait, sizeof wait);
    nvn_late late{};
    late.segs = segs, late.reads = reads, late.nsegs = 4, late.reads_bytes = sizeof reads;
    auto unfilled = [&] {
        std::vector<uint64_t> w(12, 0x2020202020202020ull);   // (what the pool left there)
        const nvn_op_hdr call{NOP_CALL, 16};
        const nvn_late* const at = &late;
        std::memcpy(&w[0], &call, 8), std::memcpy(&w[1], &at, 8);
        return w;
    };
    std::vector<uint64_t> a = unfilled(), b = unfilled();
    h[0] = (uint64_t)(uintptr_t)a.data();
    submit(h, 1, 1);
    expect("a recording with its pieces listed", whole);

    stopped = true;
    h[0] = (uint64_t)(uintptr_t)b.data();
    submit(h, 1, 1);
    expect("a submission behind a stopped queue, not replayed yet", {});
    stopped = false;
    run(queues[1]);
    expect("a submission behind a stopped queue, once it goes on", whole);
    if (failures) return 1;
    std::puts("PASS: a submission's recordings are whole before the replay reads them");
    return 0;
}
"""


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--cxx", default="g++")
    a = ap.parse_args()
    replay = (ROOT / "gpu" / "d3d12" / "d3d_replay.cpp").read_text(encoding="utf-8")
    submit = block(replay, "void submit(const uint64_t* handles, int n, uint64_t queue) {", where="gpu/d3d12/d3d_replay.cpp")
    with tempfile.TemporaryDirectory(prefix="d3d12-late-") as tmp:
        src, exe = Path(tmp) / "late.cpp", Path(tmp) / "late.exe"
        src.write_text(HEAD + submit + "\n" + TAIL, encoding="utf-8")
        subprocess.run([a.cxx, "-std=c++20", "-O1", "-I", str(ROOT), str(src), "-o", str(exe)], check=True, timeout=300)
        return subprocess.run([str(exe)], timeout=60).returncode


if __name__ == "__main__":
    sys.exit(main())
