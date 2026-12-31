"""The open list the Direct3D 12 back end sends on the way (gpu/d3d12/d3d_draw.cpp send_if_long, copy_split) and what goes back
at its end (draws_list_closing).

Most lists are sent on the way: before a draw after a copy (copy_split), every RX_D3D12_SEND_EVERY draws, and once the list holds
12 draws while the GPU has run past every list sent (send_if_long; its fence read at every 4th draw from there on Arc B-series). At each command list's end, sent so or not, the bounce's live
copies go back to their pools (the CPU learns what the GPU did from the lists' fences), but for those made fresh for the draw
being taken.

draws_list_closing, live_back_all, the live copies (LiveRange, LiveSet), the send's guard (OnTheWay), copy_split and
send_if_long are cut out of the source and run with stand-ins for the command lists, the switches and live_back, which keeps
what goes back:
  - each list's end sends back all but the fresh copies, sent on the way or not;
  - the count of the rings line: the lists sent on the way;
  - the open list sent once it holds 12 draws while the GPU has run past every list sent (its fence), not while the GPU is
    still on one, not with fewer; sent on the way, and counted.
Then the same with the source broken in the ways that matter (the fresh copies sent back, the guard left set past its send, a
send on the way not marked; an idle GPU never sent to, a busy one sent to, the count ignored, an idle send not counted): each
must fail.

    python -I -B gpu/d3d12/tests/test_d3d12_send_if_long.py [--cxx clang++]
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
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"

HARNESS = r"""
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <string>
#include <utility>
#include <vector>

namespace d3d {

struct ID3D12GraphicsCommandList {};
struct ID3D12Resource {};
ID3D12GraphicsCommandList open_list;
ID3D12Resource homes_buffer;

%(live_range)s
%(live_set)s
LiveSet live;
uint64_t fresh_n = 0;   // (the copies made fresh for the draw being taken)

// ---- what goes back (live_back's stand-in: the ranges, by their start)
std::vector<uint64_t> sent;
void live_back(ID3D12GraphicsCommandList* l, std::vector<LiveRange>& out) {
    if (!out.empty() && !l) std::printf("live_back without a list\n");
    for (const LiveRange& r : out) sent.push_back(r.lo);
    out.clear();
}

// ---- the switches (list_switches: read once a list), the counts
struct ListSwitches {
    int send_every = 4;
};
ListSwitches switches;
const ListSwitches& list_switches() { return switches; }
bool on_the_way = false;
int64_t st_lists_on_the_way = 0, st_geo_live = 0, st_idle_sends = 0;
// (the queue's fence: the value the GPU has passed, and the last signaled, one a list sent)
struct Fence {
    uint64_t done = 0;
    mutable int reads = 0;
    uint64_t GetCompletedValue() const { return reads++, done; }
};
Fence fence_table;
struct {
    Fence* fence = &fence_table;
    uint64_t signaled = 0;
} dev;
int64_t st_splits = 0, st_splits_bare = 0, st_splits_mesh = 0, st_splits_idle = 0;
uint64_t mesh_copied_at = ~0ull;
bool mesh_batch_pending = false;
void mesh_batch_emit() {}
std::atomic<int64_t> st_drawn{0};
int64_t drawn_at_send = 0;
bool b_series = false;
bool battlemage() { return b_series; }
%(on_the_way)s

%(live_back_all)s
%(closing)s

// ---- the open list's send (cmd_flush: its end, then rings_flushed)
uint64_t flushes = 0;
std::atomic<int> memos_now{7};   // (d3d_draw.cpp's: list_switches sets it)
uint64_t cmd_flush() {
    draws_list_closing(&open_list);
    flushes++;
    dev.signaled = flushes;
    drawn_at_send = st_drawn.load();
    return flushes;
}
ID3D12GraphicsCommandList* cmd_open() { return &open_list; }
bool copy_split_due() { return true; }
%(copy_split)s
%(send_if_long)s

}  // namespace d3d

using namespace d3d;

int fails = 0;
#define CHECK(c, ...) do { if (!(c)) { fails++; std::printf("FAIL: " __VA_ARGS__); std::printf("\n"); } } while (0)

std::string names(const std::vector<uint64_t>& v) {
    std::string s;
    for (uint64_t lo : v) s += s.empty() ? "" : " ", s += std::to_string(lo);
    return s.empty() ? "none" : s;
}

std::vector<uint64_t> live_now() {
    std::vector<uint64_t> v;
    for (const LiveRange& r : live.v) v.push_back(r.lo);
    return v;
}

/// The live copies: 100 a home, 200 the ring's, 300 the ring's made fresh for the draw being taken, 400 a home made fresh
void fill() {
    live.v.clear();
    LiveRange home{100, 150, nullptr, 0, 0, &homes_buffer, true, false};
    LiveRange ring{200, 250, nullptr, 0, 0, nullptr, true, false};
    LiveRange ring_fresh{300, 350, nullptr, 0, 0, nullptr, true, true};
    LiveRange home_fresh{400, 450, nullptr, 0, 0, &homes_buffer, true, true};
    live.v = {home, ring, ring_fresh, home_fresh};
    fresh_n = 2;
    sent.clear();
}

int main(int argc, char**) {
    b_series = argc > 1;
    const int every = b_series ? 4 : 1;   // (the fence read at each draw from the 12th, or at every 4th on Arc B-series)
    // ---- the lists sent on the way: all but the fresh copies go back, as at a submit's end
    fill();
    st_drawn = drawn_at_send + switches.send_every;   // (send_if_long's count reached)
    send_if_long();
    CHECK(flushes == 1, "send_if_long sent %%llu lists, not 1", (unsigned long long)flushes);
    CHECK(sent == std::vector<uint64_t>({100, 200}), "a list sent on the way by send_if_long sent back %%s, not 100 200",
          names(sent).c_str());
    CHECK(live_now() == std::vector<uint64_t>({300, 400}), "live past it: %%s, not the fresh copies (300 400)",
          names(live_now()).c_str());
    CHECK(!on_the_way, "the send's guard still set after send_if_long");
    fill();
    copy_split(true);
    CHECK(flushes == 2, "copy_split sent no list");
    CHECK(sent == std::vector<uint64_t>({100, 200}), "copy_split's list sent back %%s, not 100 200", names(sent).c_str());
    CHECK(!on_the_way, "the send's guard still set after copy_split");
    CHECK(st_lists_on_the_way == 2, "%%lld lists counted sent on the way, not 2", (long long)st_lists_on_the_way);
    fill();
    cmd_flush();   // (a submit's end)
    CHECK(sent == std::vector<uint64_t>({100, 200}), "a submit's end sent back %%s, not 100 200", names(sent).c_str());
    CHECK(st_lists_on_the_way == 2, "a submit's end counted sent on the way");

    // ---- the open list sent for an idle GPU once it holds 12 draws, on the way
    switches.send_every = 0;
    fill();
    st_lists_on_the_way = st_idle_sends = 0;
    const uint64_t f0 = flushes;
    fence_table.done = dev.signaled - 1;   // (the GPU still on the last list sent)
    fence_table.reads = 0;
    const int64_t first = drawn_at_send;
    for (int i = 1; i < 12 + 40; i++) st_drawn = first + i, send_if_long();
    CHECK(flushes == f0, "a busy GPU: the list sent for an idle one");
    CHECK(fence_table.reads == 40 / every, "the fence read %%d times over 40 draws, not %%d", fence_table.reads, 40 / every);
    fence_table.done = dev.signaled;   // (the GPU has run past every list sent)
    st_drawn = first + 12 + 36;
    for (int i = 40; i < 44 && flushes == f0; i++) st_drawn = first + 12 + i, send_if_long();
    CHECK(flushes == f0 + 1 && st_drawn == first + 12 + 40, "a GPU gone idle: the list sent at draw %%lld, not 52", (long long)(st_drawn - first));
    const uint64_t f1 = flushes;
    fence_table.done = dev.signaled;
    fill();
    st_lists_on_the_way = st_idle_sends = 0;
    st_drawn = drawn_at_send + 11;
    send_if_long();
    CHECK(flushes == f1, "an idle GPU: a list of 11 draws sent, not 12");
    st_drawn = drawn_at_send + 12;
    send_if_long();
    CHECK(flushes == f1 + 1 && st_idle_sends == 1, "an idle GPU: a list of 12 draws: %%llu lists sent, %%lld counted, not 1",
          (unsigned long long)(flushes - f1), (long long)st_idle_sends);
    CHECK(sent == std::vector<uint64_t>({100, 200}) && st_lists_on_the_way == 1,
          "a list sent for an idle GPU is not on the way: it sent back %%s", names(sent).c_str());

    if (!fails) std::printf("ok: the open list is sent on the way for its count or an idle GPU, all but the fresh copies back at its end\n");
    return fails ? 1 : 0;
}
"""

# (each must fail: the change undone or broken in a way that matters)
BROKEN = [
    ("the fresh copies sent back", "live_back_all", "return !r.fresh;", "return true;"),
    ("the guard left set past its send", "on_the_way", "~OnTheWay() { on_the_way = false; }", "~OnTheWay() {}"),
    ("copy_split's send not marked on the way", "copy_split", "    const OnTheWay way;\n", ""),
    ("send_if_long's send not marked on the way", "send_if_long", "        const OnTheWay way;\n", ""),
    ("an idle GPU never sent to", "send_if_long", "dev.fence->GetCompletedValue() >= dev.signaled", "false"),
    ("a busy GPU sent to", "send_if_long", "dev.fence->GetCompletedValue() >= dev.signaled", "true"),
    ("the idle count ignored", "send_if_long", "held >= kSendIdle", "held >= kSendIdle * 0"),
    ("the fence read at every draw on Arc B-series too", "send_if_long", "battlemage() ? 4 : 1", "1"),
    ("the fence read at every 4th draw on every card", "send_if_long", "battlemage() ? 4 : 1", "4"),
    ("an idle send not counted", "send_if_long", "st_idle_sends += idle;", ""),
]


def run(command):
    r = subprocess.run(command, capture_output=True, text=True, timeout=300)
    return r.returncode, (r.stdout + r.stderr).strip()


def build_and_run(cxx, parts, folder, name):
    src = folder / f"{name}.cpp"
    exe = folder / f"{name}.exe"
    src.write_text(HARNESS % parts, encoding="utf-8")
    static = ["-static"] if os.name == "nt" else []   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
    rc, out = run([cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter",
                   str(src), "-o", str(exe)] + static)
    if rc:
        return None, out
    rc, out = run([str(exe)])
    return (rc, out) if rc else run([str(exe), "b-series"])


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    src = DRAW.read_text(encoding="utf-8")
    parts = {
        "live_range": block(src, "struct LiveRange {") + ";",
        "live_set": block(src, "struct LiveSet {") + ";",
        "on_the_way": block(src, "struct OnTheWay {") + ";",
        "live_back_all": block(src, "void live_back_all(ID3D12GraphicsCommandList* l) {"),
        "closing": block(src, "void draws_list_closing(ID3D12GraphicsCommandList* l) {"),
        "copy_split": block(src, "void copy_split(bool global) {"),
        "send_if_long": block(src, "void send_if_long() {"),
    }
    fails = []
    with tempfile.TemporaryDirectory(prefix="d3d12-send-if-long-") as temporary:
        folder = Path(temporary)
        rc, out = build_and_run(args.cxx, parts, folder, "send_if_long")
        print(out)
        if rc is None:
            fails.append("the list's end and its sends do not build")
        elif rc:
            fails.append("the open list is not sent on the way, or what goes back at its end is not, as it should be")
        for i, (what, part, old, new) in enumerate(BROKEN):
            if parts[part].count(old) != 1:
                fails.append(f"broken variant {what!r}: {old!r} not found once in {part}")
                continue
            broken = dict(parts, **{part: parts[part].replace(old, new)})
            rc, out = build_and_run(args.cxx, broken, folder, f"broken{i}")
            if rc is None:
                fails.append(f"broken variant {what!r} does not build: {out[:300]}")
            elif rc == 0:
                fails.append(f"broken variant {what!r} passes")
            else:
                print(f"ok: broken ({what}) fails")
    for f in fails:
        print("FAIL: " + f)
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
