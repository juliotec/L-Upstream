"""A queue of the Direct3D 12 back end's replay that goes on past a wait it stopped at records the work after it with what the
game's CPU wrote while it was stopped.

gpu/d3d12/d3d_replay.cpp replays a submit when it comes, and stops a queue at a NOP_WAIT_EVENT that does not hold until the event's
signal comes (event_signal: the game's CPU signals it; or another queue's work signals it).
The game submits a frame's work behind a wait for an event it signals once the frame's data is all written. The CPU's writes are collected
(memory_collect_written: each page written stamped with a generation) when a submit comes, and the work recorded after it reads
guest memory as of that collection: the bounce's homes copy in only the pages stamped since their copy (d3d_draw.cpp home_take), and
textures are uploaded again from the pages stamped since. A queue that went on was recorded with nothing collected since its
submit, before the CPU wrote the data its wait was for: the homes kept the frame before's values where the game had written new
ones (a counter the game resets each frame, its dispatch's group counts), their copies back wrote them over the game's, and over
Zora River the GPU faulted (DXGI_ERROR_DEVICE_HUNG, a page fault, about 9 runs of 10).

The replay's queues are cut out of d3d_replay.cpp (its records, globals, replay, run, settle, submit,
event_signal) and run here with each record but the wait standing for work the GPU does: the stand-in for op() notes whether the
CPU's writes so far were collected when the work was recorded. A submit stops at its wait, the CPU writes, and the queue goes on:
  - at the event's signal (event_signal);
  - at a signal another queue's work makes;
  - at the event's word written in memory with no call (looked at past 50 ms);
  - with a later submit of the same queue behind the stopped one.
As the queue stops, the open list goes to the GPU, once a stop, so the GPU runs the work before the wait meanwhile
(send_at_stop).

The CPU signal's thread goes on at once and leaves the replay it lets go on to the watcher (catch_up; the watcher's turn is a call
here): the queue is still stopped when the signal returns, and the texture and sampler registrations made after the signal
wait (texture_registration, sampler_registration). The watcher records the work after the wait with the CPU's writes
collected and the registrations as they were at the signal, then makes the kept ones in the order they came. A submit, a
present or a second signal that comes before the watcher's turn replays that work first, in the order the game made them:
the second signal's work sees the registrations made between the two signals, not those after it. A queue's fence value
(fence_of, the game's FenceSync) is its last submit's, answered on another thread while the replay's lock is held, as the
watcher holds it replaying.
No time, present or fence wait sends a queue past a wait whose signal did not come (waits_kept). Meanwhile what its submit wrote
before the wait reaches memory (retire_part), the other queues' fence values are done (value_done, wait_for), the stopped one's
is not, and the value memory is freed by stays before it; finish returns. An event that takes the value a queue waits for and then
another before that queue's turn has let it go on, and only past that wait: a queue whose work after it signals that event again
still stops at a later wait whose event is not signalled. A buffer copy made on the CPU (copy_now) has the work before it in
memory and reads its source before anything after it, a megabyte at a time and as memmove where its sides overlap, with no
uniform update shown over its bytes and none of them held again. Each submit reads the registrations as of itself
(registrations_read_as), also one made on another thread just after the submit's view was taken: it waits, and what it
replaces is kept while the submit is stopped.
It does not model the threads' timing, the GPU, or the collection itself (the host's write watch).

    python -I -B gpu/d3d12/tests/test_d3d12_resume_collects.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
REPLAY = ROOT / "gpu" / "d3d12" / "d3d_replay.cpp"
API = ROOT / "gpu" / "d3d12" / "d3d_api.cpp"
RENDER = ROOT / "gpu" / "render"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <functional>
#include <future>
#include <memory>
#include <mutex>
#include <set>
#include <thread>
#include <unordered_map>
#include <utility>
#include <vector>

#include "rx_nvn.h"

namespace d3d {

// The game's CPU's writes to guest memory so far, and those the replay collected: work recorded now reads memory as of them
int cpu_writes = 0, collected = 0;
void memory_collect_written() { collected = cpu_writes; }

struct Seen {
    uint32_t op;
    int collected, written, registered;
    uint64_t read_as;   // (the registrations its lookups see; registered: how many of the game's registrations were made when it was recorded)
};
std::vector<Seen> seen;   // (each record replayed as work, and what of the CPU's writes was collected when it was)

void logf(const char*, ...) {}
bool env_on(const char*) { return false; }
int env_int(const char*, int otherwise) { return otherwise; }   // (the run's switches unset: their defaults)
// The bank's registrations as made (a sampler's id negative), and the descriptor check (every pointer here is good)
std::vector<int> registered;
bool keeping = false;
std::vector<bool> kept_when;   // (each registration's: whether what it replaced was kept for the submits stopped at waits)
void register_texture(int id, const nvn_tex*, const nvn_view*) { registered.push_back(id), kept_when.push_back(keeping); }
void register_sampler(int id, const nvn_samp_par*) { registered.push_back(-id), kept_when.push_back(keeping); }
const void* descriptor_ok(const void* p, size_t) { return p; }
struct RegistrationsView { uint64_t tex = ~0ull, samp = ~0ull; };
void texture_registration(int id, const nvn_tex* t, const nvn_view* v);
std::function<void()> after_view;   // (what another of the game's threads does just after a submit's view is taken)
RegistrationsView registrations_now() {
    const RegistrationsView v{registered.size(), registered.size()};
    if (auto f = std::exchange(after_view, nullptr)) f();
    return v;
}
void registrations_keep(bool on) { keeping = on; }
uint64_t read_as = ~0ull;
void registrations_read_as(const RegistrationsView& v) { read_as = v.tex; }
uint32_t memory[64];   // (the game's memory, words at 0x10000 on)
uint32_t& word(uint64_t gpu) { return memory[gpu / 4 %% 64]; }
constexpr uint64_t kBig = 1ull << 32;   // (and 3 MB from here, for the large copies)
std::vector<uint8_t> big(3u << 20);
uint64_t largest_io = 0;   // (the largest read or write of the game's memory)
uint8_t* bytes_at(uint64_t at, uint64_t n) {
    largest_io = std::max(largest_io, n);
    if (at >= kBig) return at - kBig + n <= big.size() ? big.data() + (at - kBig) : nullptr;
    return reinterpret_cast<uint8_t*>(&word(at));
}
struct Host {
    int64_t clock = 0;
    int version = 36;
    int gpu_read(uint64_t at, void* p, uint64_t n) {
        const uint8_t* b = bytes_at(at, n);
        return b && (at >= kBig || n <= 4) ? (std::memcpy(p, b, n), 1) : 0;
    }
    int gpu_write(uint64_t at, const void* p, uint64_t n) {
        uint8_t* b = bytes_at(at, n);
        return b && (at >= kBig || n <= 4) ? (std::memcpy(b, p, n), 1) : 0;
    }
    int64_t now_ns() { return clock += 1000; }
} host_stub, *host = &host_stub;
struct State {};
struct Attachment {};
std::mutex replay_mu;
struct ReplayScope {   // (the count of runs this thread is in: the frame trace's)
    ReplayScope() {}
    ~ReplayScope() {}
};
int64_t work_clock() { return 0; }
struct RunDetail {};   // (the frame trace's detail of a run: gpu/d3d12/tests/test_d3d12_frame_trace.py)
void work_ran(int64_t, const RunDetail&) {}
void work_report() {}
void send_if_long() {}
uint64_t flushed = 0;
uint64_t cmd_flush() { return ++flushed; }
const void* cmd_open() { return &flushed; }   // (a list is open)
int64_t diag_clock() { return 0; }
void diag_stopped(int64_t, int64_t) {}
void diag_replay_ran(int64_t, int64_t) {}
int64_t drawn_unsent() { return 1; }
uint64_t gpu_waited = 0;
void gpu_wait(uint64_t v) { gpu_waited = v; }
void cbuf_retired_write(uint64_t, uint64_t) {}
uint64_t overlaid = 0;   // (ub_update: the bytes kept to be shown over memory to the draws after, since all were written)
void ub_update(uint64_t, uint64_t, uint64_t n, const void*) { overlaid += n; }
bool all_written = false;   // (ub_all_written: no update is shown over memory any more)
void ub_all_written() { overlaid = 0, all_written = true; }
}
namespace lsvk {
struct FpsFenceWait { explicit FpsFenceWait(bool) {} ~FpsFenceWait() {} };
struct FpsRender { FpsRender() {} ~FpsRender() {} };
struct FpsWait { explicit FpsWait(int) {} ~FpsWait() {} };
int fps_gpu_wait_kind() { return 0; }
}
namespace d3d {

%(globals)s

%(reads)s

%(parts)s

std::function<void(uint32_t)> during;   // (what another of the game's threads does while a record is replayed)
void op(Queue&, Pending& p, const nvn_op_hdr* h) {
    if (during) during(h->op);
    seen.push_back({h->op, collected, cpu_writes, (int)registered.size(), read_as});
    if (h->op == NOP_SIGNAL_EVENT) {
        const auto* s = payload<nvn_p_signal>(h);
        event_set(s->gpu, s->value);
        p.retire->ops.push_back({Deferred::write32, s->value, s->gpu, 4, nullptr});
    }
    if (h->op == NOP_COPY_B2B) {
        const auto* c = payload<nvn_p_copy_bb>(h);
        copy_now(*p.retire, c->dst, c->src, c->size);
    }
}

%(queues)s

}  // namespace d3d

using namespace d3d;

// A recording: records of {op, size} and a payload, 8-byte aligned, up to a NOP_END
struct Recording {
    std::vector<uint64_t> words;
    void add(uint32_t op, const void* payload = nullptr, uint32_t n = 0) {
        const uint32_t size = (uint32_t)(sizeof(nvn_op_hdr) + ((n + 7) & ~7u));
        const size_t at = words.size();
        words.resize(at + size / 8);
        const nvn_op_hdr h{op, size};
        std::memcpy(&words[at], &h, sizeof h);
        if (n) std::memcpy(reinterpret_cast<uint8_t*>(&words[at]) + sizeof h, payload, n);
    }
    void wait(uint64_t event, uint32_t value) {   // (EQUAL)
        const nvn_p_wait_event w{event, 0, value};
        add(NOP_WAIT_EVENT, &w, sizeof w);
    }
    void signal(uint64_t event, uint32_t value) {
        nvn_p_signal s{};
        s.gpu = event, s.value = value;
        add(NOP_SIGNAL_EVENT, &s, sizeof s);
    }
    void copy(uint64_t dst, uint64_t src, uint64_t size = 4) {
        nvn_p_copy_bb c{};
        c.dst = dst, c.src = src, c.size = size;
        add(NOP_COPY_B2B, &c, sizeof c);
    }
    uint64_t handle() {
        add(NOP_END);
        return (uint64_t)(uintptr_t)words.data();
    }
};

constexpr uint64_t kEvent = 0x10000, kQueue = 1;
constexpr uint64_t kEvent2 = 0x10010, kWord = 0x10020, kWord2 = 0x10030;
constexpr uint32_t kBefore = NOP_DISPATCH, kAfter = NOP_DRAW, kLater = NOP_BARRIER;   // (work before the wait, after it, a later submit's)
constexpr uint32_t kAfter2 = NOP_DRAW_IDX;   // (work after a second wait)

int fails = 0;
void expect(bool ok, const char* how, const char* what) {
    if (ok) return;
    printf("FAIL (%%s): %%s\n", how, what);
    fails++;
}
const Seen* recorded(uint32_t op) {
    for (const Seen& s : seen)
        if (s.op == op) return &s;
    return nullptr;
}
// The work `op` was recorded, with every write the CPU made before it collected
bool current(uint32_t op) {
    const Seen* s = recorded(op);
    return s && s->collected == s->written;
}

// (what is stopped goes on, and all of it is done: the retirer is a thread here)
void done_to_here() {
    {
        std::lock_guard<std::mutex> lk(replay_mu);
        for (auto& [key, q] : queues)
            while (q.parked) q.woken = true, settle();
    }
    const uint64_t last = pushed.load();
    while (completed.load() < last) std::this_thread::yield();
}
void begin() {
    done_to_here();
    queues.clear(), events.clear(), seen.clear();
    std::memset(memory, 0, sizeof memory);
    parked_count = 0, stopped_min = UINT64_MAX;
    cpu_writes = collected = 0;
    flushed = 0, stop_sends = stop_drawn = 0;
    signal_left = holding = false, held.clear(), registered.clear(), signals_left = signals_caught = 0;
    keeping = false, kept_when.clear(), after_view = nullptr;
    overlaid = 0, all_written = false, largest_io = 0;
    last_values.clear();
}

// A submit of work before a wait for kEvent and work after it; the queue stops at the wait, the CPU writes the frame's data, and
// go() sends the queue on
template <class Go>
void stopped_then(const char* how, Go go, bool later_submit = false) {
    begin();
    Recording frame;
    frame.add(kBefore);
    frame.wait(kEvent, 1);
    frame.add(kAfter);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    expect(current(kBefore), how, "the work before the wait is recorded with what the CPU wrote before its submit");
    expect(parked_count == 1 && !recorded(kAfter), how, "the queue stops at the wait");
    expect(flushed == 1, how, "the open list goes to the GPU as the queue stops at the wait");
    settle();   // (looked at again, still stopped: the watcher's)
    expect(flushed == 1 && parked_count == 1, how, "a stopped queue looked at again sends nothing more");
    Recording next;
    next.add(kLater);
    const uint64_t h2 = next.handle();
    if (later_submit) submit(&h2, 1, kQueue);
    if (later_submit) expect(flushed == 1, how, "a later submit behind the stopped queue sends nothing more");
    cpu_writes++;   // (the frame's data)
    go();
    catch_up(true);   // (the watcher's turn, for a CPU signal's)
    expect(parked_count == 0, how, "the queue goes on");
    expect(recorded(kAfter) != nullptr, how, "the work after the wait is recorded");
    expect(current(kAfter), how, "the work after the wait is recorded with what the CPU wrote while its queue was stopped");
    if (later_submit) expect(current(kLater), how, "a later submit behind the stopped one is recorded with what the CPU wrote since it");
}

nvn_tex tex{};
nvn_view view{};
nvn_samp_par samp{};

// A submit stops at its wait, a registration is made, the CPU writes and signals, two more are made;
// then() comes before the watcher's turn (nothing: the watcher's turn first)
template <class Then>
void left_then(const char* how, Then then, bool caught) {
    begin();
    Recording frame;
    frame.add(kBefore);
    frame.wait(kEvent, 1);
    frame.add(kAfter);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    texture_registration(1, &tex, nullptr);
    expect(registered.size() == 1, how, "a registration while no signal's replay is left is made at once");
    cpu_writes++;   // (the frame's data)
    event_signal(kEvent, 1);
    expect(parked_count == 1 && !recorded(kAfter), how, "the signal's thread goes on, the work after the wait not replayed yet");
    texture_registration(2, &tex, &view);
    sampler_registration(3, &samp);
    expect(registered.size() == 1, how, "the registrations made after the signal wait for its replay");
    Recording next;
    next.add(kLater);
    const uint64_t h2 = next.handle();
    then(h2);
    catch_up(true);   // (the watcher's turn)
    expect(parked_count == 0, how, "the queue goes on");
    expect(current(kAfter), how, "the work after the wait is recorded with what the CPU wrote before the signal collected");
    expect(recorded(kAfter) && recorded(kAfter)->registered == 1, how,
           "the work after the wait looks up the registrations as they were at the signal");
    expect(registered == std::vector<int>({1, 2, -3}), how, "then the registrations kept are made, in the order they came");
    expect(signals_left == 1 && signals_caught == (caught ? 1 : 0), how,
           "the signals left to the watcher counted, and those a game's thread replayed first");
    texture_registration(4, &tex, nullptr);
    expect(registered.size() == 4, how, "once that replay is done, a registration is made at once again");
}

// A submit with two waits; the first signal's replay is left, a registration is made, the CPU writes,
// then the second signal: its thread replays the first's work before it sets the second, and leaves the second's
void two_signals() {
    const char* how = "a second signal before the watcher's turn";
    begin();
    Recording frame;
    frame.add(kBefore);
    frame.wait(kEvent, 1);
    frame.add(kAfter);
    frame.wait(kEvent2, 1);
    frame.add(kAfter2);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    cpu_writes++;
    event_signal(kEvent, 1);
    texture_registration(5, &tex, nullptr);   // (between the two signals)
    cpu_writes++;
    event_signal(kEvent2, 1);
    expect(recorded(kAfter) && recorded(kAfter)->registered == 0, how,
           "the first signal's work is replayed first, with the registrations as they were at it");
    expect(parked_count == 1 && !recorded(kAfter2), how, "the second signal's work is left to the watcher");
    texture_registration(6, &tex, nullptr);   // (after the second)
    catch_up(true);
    expect(parked_count == 0 && current(kAfter2), how, "the watcher replays the second signal's work with the CPU's writes collected");
    expect(recorded(kAfter2) && recorded(kAfter2)->registered == 1, how,
           "the second signal's work sees the registration made between the signals, not the one after it");
    expect(registered == std::vector<int>({5, 6}), how, "the registrations are made in the order they came");
    expect(signals_left == 2 && signals_caught == 1, how, "both signals left, the first replayed by the second's thread");
}

// The game registers the next frame's textures on another thread while a submit is replayed: the submit's draws look them up as
// they were when its replay began, and they are made once it ends; so for the replay a signal left to the watcher
void registered_while_replaying() {
    const char* how = "registrations made while a submit is replayed";
    begin();
    during = [](uint32_t op) {
        if (op == kBefore) texture_registration(7, &tex, nullptr), sampler_registration(8, &samp);
    };
    Recording frame;
    frame.add(kBefore);
    frame.add(kAfter);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    expect(recorded(kAfter) && recorded(kAfter)->registered == 0, how, "its later draws see the textures registered while it is replayed");
    expect(registered == std::vector<int>({7, -8}), how, "they are made once it ends, in the order they came");
    during = nullptr;
    texture_registration(9, &tex, nullptr);
    expect(registered.size() == 3, how, "with none replayed, a registration is made at once");
}

// A queue's fence value asked (fence_of, the game's FenceSync) while the replay's lock is held, as the watcher holds it while it
// replays what a CPU signal left it: answered at once, with the queue's last submit's value
void fence_while_replaying() {
    const char* how = "a queue's fence asked while the replay runs";
    begin();
    Recording frame;
    frame.add(kBefore);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    const uint64_t last = pushed.load();   // (the submit's: nothing else handed a value out)
    Recording other;
    other.add(kLater);
    const uint64_t h2 = other.handle();
    submit(&h2, 1, kQueue + 1);
    std::unique_lock<std::mutex> lk(replay_mu);   // (the watcher, replaying)
    auto asked = std::async(std::launch::async, [] { return std::make_pair(fence_of(kQueue), fence_of(kQueue + 7)); });
    if (asked.wait_for(std::chrono::seconds(10)) != std::future_status::ready) {
        printf("FAIL (%%s): fence_of waits for the replay's lock\n", how);
        fflush(stdout);
        std::_Exit(1);   // (its thread stays blocked)
    }
    const auto answers = asked.get();
    expect(answers.first == last, how, "a queue's fence value is its last submit's, not another queue's");
    expect(answers.second == pushed.load(), how, "a queue with no submit is answered with the last value handed out");
}

// Nothing but the signal sends a stopped queue on
void waits_kept() {
    const char* how = "a wait whose signal does not come";
    begin();
    Recording frame;
    frame.signal(kEvent2, 5);   // (before its wait)
    frame.wait(kEvent, 1);
    frame.add(kAfter);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    const uint64_t stopped = fence_of(kQueue);
    texture_registration(1, &tex, nullptr);   // (an id taken again while the submit is stopped)
    expect(keeping, how, "what registrations replace is kept while a queue is stopped");
    Recording other;
    other.add(kLater);
    const uint64_t h2 = other.handle();
    submit(&h2, 1, kQueue + 1);
    const uint64_t later = fence_of(kQueue + 1);
    expect(wait_for(later, 5'000'000'000) == 1, how, "another queue's later fence is done");
    expect(wait_for(stopped, 20'000'000) == 0, how, "the stopped submit's fence is not, however it is waited for");
    expect(completed.load() < stopped, how, "the value memory is freed by stays before the stopped submit's");
    host_stub.clock += 60'000'000'000;   // (a minute)
    {
        std::lock_guard<std::mutex> lk(replay_mu);
        settle();
    }
    finish();   // (and it returns)
    expect(parked_count == 1 && !recorded(kAfter), how, "no time, fence wait or finish sends the queue past it");
    expect(word(kEvent2) == 5, how, "what the submit wrote before the wait is in memory");
    event_signal(kEvent, 1);
    catch_up(true);   // (the watcher's turn)
    expect(recorded(kAfter) && recorded(kAfter)->read_as == 0 && recorded(kLater)->read_as == 1, how,
           "each submit looks textures up as they were registered when it was made");
    expect(read_as == ~0ull && !keeping, how, "then the thread looks up what is registered, and nothing replaced is kept");
    expect(wait_for(stopped, 5'000'000'000) == 1 && completed.load() >= later, how, "the signal sends it on, and its fence is done");
}

// The event takes the value the stopped queue waits for, then another, in one submit of another queue
void passed_by() {
    const char* how = "an event that moved past the value waited for";
    begin();
    Recording frame;
    frame.wait(kEvent, 1);
    frame.add(kAfter);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    Recording other;
    other.signal(kEvent, 1), other.signal(kEvent, 2);
    const uint64_t h2 = other.handle();
    submit(&h2, 1, kQueue + 1);
    expect(parked_count == 0 && recorded(kAfter), how, "the queue goes on");
}

// A buffer copy the CPU makes: after the write before it in the same submit and the submits before, before the write after it
void copied_in_order() {
    const char* how = "a buffer copy made on the CPU";
    begin();
    Recording frame;
    frame.signal(kWord, 7);
    frame.copy(kWord2, kWord);
    frame.signal(kWord, 9);
    const uint64_t h = frame.handle();
    const uint64_t both[2] = {h, h};
    submit(both, 2, kQueue);
    expect(word(kWord2) == 7, how, "it has the bytes of its place in the stream as the replay passes it");
    expect(all_written && overlaid == 0, how,
           "no uniform update before it is shown over its bytes, and they are not kept again to be shown");
    done_to_here();
    expect(word(kWord2) == 7 && word(kWord) == 9, how, "and keeps them once all of it is done");
}

// A large buffer copy made on the CPU (copy_now): a megabyte at a time, as memmove when its two sides overlap, whichever way
void copied_large(uint64_t from, uint64_t to, uint64_t size) {
    char how[96];
    snprintf(how, sizeof how, "a large buffer copy made on the CPU, %%#llx -> %%#llx", (unsigned long long)from, (unsigned long long)to);
    begin();
    for (size_t i = 0; i < big.size(); i++) big[i] = (uint8_t)(i * 7 + i / 251);
    std::vector<uint8_t> want = big;
    std::memmove(want.data() + (to - kBig), big.data() + (from - kBig), size);
    Recording frame;
    frame.copy(to, from, size);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    expect(big == want, how, "it has the source's bytes, as memmove makes them");
    expect(largest_io <= (1u << 20), how, "it reads and writes no more than a megabyte at a time");
    expect(overlaid == 0, how, "its bytes are not kept again to be shown over memory");
}

// A queue that goes on past its wait signals that wait's event itself, then waits for another event that is not signalled
template <class Go>
void second_wait(const char* how, Go go) {
    begin();
    Recording frame;
    frame.wait(kEvent, 1);
    frame.add(kAfter);
    frame.signal(kEvent, 1);   // (the value its first wait was for, again)
    frame.wait(kEvent2, 1);
    frame.add(kAfter2);
    const uint64_t h = frame.handle();
    submit(&h, 1, kQueue);
    go();
    catch_up(true);   // (the watcher's turn, for a CPU signal's)
    expect(recorded(kAfter) != nullptr, how, "the queue goes on past its first wait");
    expect(parked_count == 1 && !recorded(kAfter2), how, "it stops at the second wait, whose event is not signalled");
    event_signal(kEvent2, 1);
    catch_up(true);
    expect(parked_count == 0 && recorded(kAfter2), how, "the second event's signal sends it on");
}

// The game registers a texture on another thread just after a submit's view of the registrations is taken, before the submit's
// replay holds them; the submit stops at a wait: what that registration replaced is kept for it
void registered_at_the_view() {
    const char* how = "a registration just after a submit's view";
    begin();
    Recording frame;
    frame.add(kBefore);
    frame.wait(kEvent, 1);
    frame.add(kAfter);
    const uint64_t h = frame.handle();
    after_view = [] { texture_registration(12, &tex, nullptr); };
    submit(&h, 1, kQueue);
    expect(parked_count == 1, how, "the submit stops at its wait");
    expect(registered == std::vector<int>({12}) && kept_when == std::vector<bool>({true}), how,
           "the registration is made once the submit stopped, what it replaced kept for it");
    event_signal(kEvent, 1);
    catch_up(true);   // (the watcher's turn)
    expect(recorded(kAfter) && recorded(kAfter)->read_as == 0, how, "the submit's work after the wait sees the registrations of its view");
}

int main() {
    std::thread(retirer).detach();
    stopped_then("the event's signal", [] { event_signal(kEvent, 1); });
    stopped_then("another queue's signal", [] {
        Recording other;
        other.signal(kEvent, 1);
        const uint64_t h = other.handle();
        submit(&h, 1, kQueue + 1);
    });
    stopped_then("the event's word in memory", [] {
        events[kEvent] = 0;   // (a value the replay knows of, which memory has moved past)
        word(kEvent) = 1;
        settle();
        expect(parked_count == 1, "the event's word in memory", "it is looked at past 50 ms alone");
        host_stub.clock += 60'000'000;
        settle();
    });
    stopped_then("a later submit behind it", [] { event_signal(kEvent, 1); }, true);
    left_then("the signal's replay left to the watcher", [](uint64_t) {}, false);
    left_then("a submit before the watcher's turn", [](uint64_t h2) {
        const char* how = "a submit before the watcher's turn";
        submit(&h2, 1, kQueue);
        expect(recorded(kAfter) && recorded(kLater) && recorded(kAfter) < recorded(kLater), how,
               "the signal's work is replayed before the submit's");
        expect(recorded(kAfter) && recorded(kAfter)->registered == 1, how, "the signal's work sees the registrations made before it");
        expect(recorded(kLater) && recorded(kLater)->registered == 3, how, "the submit's work sees the registrations made before it");
        expect(current(kLater), how, "the submit's work is recorded with what the CPU wrote before it");
    }, true);
    left_then("a present before the watcher's turn", [](uint64_t) {
        catch_up();   // (present_hold)
        expect(recorded(kAfter), "a present before the watcher's turn", "the signal's work is replayed at the present");
    }, true);
    two_signals();
    registered_while_replaying();
    fence_while_replaying();
    waits_kept();
    passed_by();
    copied_in_order();
    copied_large(kBig, kBig + (1u << 20) + 0x100, (1u << 20) + 0x340);             // (apart)
    copied_large(kBig + 0x100, kBig + 0x180, (2u << 20) + 0x40);                    // (overlapping, the destination after)
    copied_large(kBig + 0x180, kBig + 0x100, (2u << 20) + 0x40);                    // (overlapping, the destination before)
    second_wait("a queue that signals its own first wait's event, sent on by the signal", [] { event_signal(kEvent, 1); });
    second_wait("a queue that signals its own first wait's event, sent on by another queue", [] {
        Recording other;
        other.signal(kEvent, 1);
        const uint64_t h = other.handle();
        submit(&h, 1, kQueue + 1);
    });
    registered_at_the_view();
    if (!fails) printf("ok: the work after a wait is recorded with what the CPU wrote while its queue was stopped\n");
    fflush(stdout);
    std::_Exit(fails ? 1 : 0);   // (the retirer waits for more)
}
"""


def run(command, env=None):
    r = subprocess.run(command, capture_output=True, text=True, timeout=300, env=env)
    out = (r.stdout + r.stderr).strip()
    if out:
        print(out)
    return r.returncode


def wiring(fails, src):
    """The paths a stopped queue goes on by reach the functions run here"""
    api = API.read_text(encoding="utf-8")
    signal = block(api, "void api_event_signal(uint64_t gpu, uint32_t value) {", where=API)
    if "    event_signal(gpu, value);\n" not in signal:   # (inside the FPS counter's FpsRender, as each entry)
        fails.append("d3d_api.cpp: the game's CPU signals an event through event_signal")
    for line in ("void api_register_texture(int id, const nvn_tex* t, const nvn_view* v) { texture_registration(id, t, v); }",
                 "void api_register_sampler(int id, const nvn_samp_par* p) { sampler_registration(id, p); }"):
        if line not in api:
            fails.append("d3d_api.cpp: the game's registrations go through texture_registration and sampler_registration")
    if "uint64_t api_fence_q(uint64_t queue) { return fence_of(queue); }" not in api:
        fails.append("d3d_api.cpp: the game's FenceSync asks fence_of")
    if "catch_up(true);" not in block(src, "void watcher() {"):
        fails.append("d3d_replay.cpp: the watcher replays what a CPU signal left it (catch_up)")
    hold = block(src, "void present_hold(std::unique_lock<std::mutex>& lk) {")
    if "catch_up();" not in hold or hold.index("catch_up();") > hold.index("unparked_cv.wait_for"):
        fails.append("d3d_replay.cpp: a present replays what a CPU signal left the watcher before it waits for the stopped queues")
    if "settle();" not in block(src, "void watcher() {"):
        fails.append("d3d_replay.cpp: the watcher looks at the stopped queues (settle)")
    for word in ("force_parked", "drain("):
        if word in src:
            fails.append("d3d_replay.cpp: a stopped queue is sent past a wait whose signal did not come (%s)" % word)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    fails = []
    src = REPLAY.read_text(encoding="utf-8")
    wiring(fails, src)
    globals_ = between(src, "struct Deferred {", "template <class T>\nconst T* payload(const nvn_op_hdr* h) {")
    reads = "\n".join(block(src, marker) for marker in (
        "template <class T>\nconst T* payload(const nvn_op_hdr* h) {",
        "uint32_t read32(uint64_t gpu) {",
        "uint32_t event_value(uint64_t gpu) {",
        "bool wait_holds(const nvn_p_wait_event& w) {",
        "void event_set(uint64_t gpu, uint32_t value) {",
        "bool late_write_over(uint64_t lo, uint64_t n, bool updates) {"))
    parts = "std::vector<Retire*> run_ended;\n" + "\n".join(block(src, marker) for marker in (
        "void retired_ready(Retire* r, uint64_t gpu) {",
        "void run_ended_ready(uint64_t gpu) {",
        "void retire_part(Retire& r) {",
        "void copy_now(Retire& r, uint64_t dst, uint64_t src, uint64_t size) {",
        "void value_done(uint64_t value) {"))
    parts += """
void apply(const Retire& r) { for (const Deferred& d : r.ops) word(d.dst) = d.value; }   // (the signals' words)
void replay_thread_priority(const char*) {}
void thread_named(const wchar_t*) {}
""" + block(src, "void retirer() {")
    # (the replay's place, which replay sets around each op: gpu/d3d12/tests/test_d3d12_translate_ahead.py)
    hold = block(src, "struct HoldRegistrations {")
    queues = between(src, "struct ReplayAt {", "\n// A submit replayed from where it stopped") + "\n".join(
        block(src, marker) for marker in (
        "bool replay(Queue& q, Pending& p) {",
        "void stopped_update() {",
        "void send_at_stop() {",
        "void registrations_make() {",
        "struct HoldRegistrations {",
        "bool run(Queue& q) {",
        "bool answered(Queue& q) {",
        "void settle() {",
        "void catch_up(bool watcher = false) {",
        "uint64_t push_value() {",
        "void submit(const uint64_t* handles, int n, uint64_t queue) {",
        "void event_signal(uint64_t gpu, uint32_t value) {",
        "void texture_registration(int id, const nvn_tex* t, const nvn_view* v) {",
        "void sampler_registration(int id, const nvn_samp_par* p) {",
        "uint64_t fence_of(uint64_t queue) {",
        "int wait_for(uint64_t fence, uint64_t timeout_ns) {",
        "bool only_stopped_left(uint64_t last) {",
        "void finish() {"))
    queues = queues.replace(hold, hold + ";")   # (a struct's block ends before its semicolon)
    code = HARNESS % {"globals": globals_, "reads": reads, "parts": parts, "queues": queues}
    static = ["-static"] if os.name == "nt" else ["-pthread"]   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
    with tempfile.TemporaryDirectory(prefix="d3d12-resume-") as temporary:
        folder = Path(temporary)
        (folder / "resume_test.cpp").write_text(code, encoding="utf-8")
        exe = folder / "d3d12_resume_test.exe"
        if run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter",
                "-I", str(RENDER), str(folder / "resume_test.cpp"), "-o", str(exe)] + static):
            fails.append("the replay's queues do not build")
        elif run([str(exe)]):
            fails.append("a queue that goes on past a wait records its work without what the CPU wrote while it was stopped")
    for f in fails:
        print("FAIL: " + f)
    if not fails:
        print("ok: a queue stopped at a wait goes on with the CPU's writes collected")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
