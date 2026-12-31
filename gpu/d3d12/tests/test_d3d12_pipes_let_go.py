"""The Direct3D 12 back end lets go of the pipelines no draw or dispatch asked for in a long while (pipes_let_go, d3d_draw.cpp),
and makes one again when one asks for it (pipe_use).

The back end kept every pipeline it made for the run, graphics and compute. Each holds the driver's memory for its code, about
1 MB of VRAM on an Arc A750: in an unattended tour of the game on that 8 GB card, 1,700 pipelines held ran it out of memory
in 9 minutes (the driver refused new pipelines and command lists with E_OUTOFMEMORY), and an earlier run of it bluescreened
the PC. Now, at a present, those unused in RX_D3D12_PIPES_UNUSED presents (3600) are let go, the oldest first, while more than
RX_D3D12_PIPES_KEEP (512) are held. A pipeline let go keeps its Pipe (the memo and the batches hold Pipe pointers) and the
work of its job (Pipe::make): asked for again, its job is queued as its first was, and the draw waits for it or is left out
as for a new one.

Cut out of d3d_draw.cpp and run with stand-ins for the workers (jobs recorded, run when the check says), the device (a
pipeline counts its releases) and the queue's fence: Pipe, pipe_use, the store's Remade and Retired, pipes_remade,
pipes_let_go, pipelines_line, pipe_made, and the compute stages' lookup (compute_pipe_make, stage_pipeline). Checked:
  - nothing is let go while no more than RX_D3D12_PIPES_KEEP are held, however long unused, nor before RX_D3D12_PIPES_UNUSED
    presents, nor at a present that is not a 60th;
  - past both, the unused ones go, oldest first, down to RX_D3D12_PIPES_KEEP held: graphics and compute alike, never one
    asked for since, one whose job has not run (being made), one the device refused, nor while the store's are made again;
  - each one's pso is released once, only once the fence passed the value signaled when it was let go (the lists executed
    before the present, which may have drawn with it);
  - one let go and asked for again (graphics_pipeline's lookups, the memo's and the key's, and a compute stage's): its job
    queued again (a compute stage's ahead of the queue when the dispatch's is, and waited for as one it started), the same
    Pipe, with a new pso once that job ran, counted as made again; asked for again, nothing is queued;
  - a present waits for no release: the driver may keep one for seconds, so a thread of its own makes them;
  - the video memory line counts only the pipelines with a pso, and those let go and made again;
  - RX_D3D12_PIPES_UNUSED=0: nothing is let go;
  - while VRAM is over its line (vram_over, textures_frame's look: test_d3d12_dead_targets.py), those unused in
    RX_D3D12_PIPES_UNUSED_PRESSED presents (300) go, down to RX_D3D12_PIPES_KEEP_PRESSED held, never one asked for since;
    not pressed, the same presents let none go; no more at one present than VRAM is over by at 1 MB each, and 32;
  - one made again is waited for by what asks for it (pipe_ready), a new one is not: left out, what it draws blinked.
And from the sources: the present lets go right after pipes_remade, with no list open; the graphics and compute lookups,
and the memo, give their pipelines through pipe_use; each job's work is kept on its Pipe and pushed from there.

    python -I -B gpu/d3d12/tests/test_d3d12_pipes_let_go.py [--cxx clang++]
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

ROOT = Path(__file__).resolve().parents[3]
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"
PRESENT = ROOT / "gpu" / "d3d12" / "d3d_present.cpp"

HARNESS = r"""
#include <algorithm>
#include <atomic>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

// ---------------------------------------------------------------- Direct3D 12, as much as the cut names
typedef long HRESULT;
#define SUCCEEDED(hr) ((HRESULT)(hr) >= 0)
#define FAILED(hr) ((HRESULT)(hr) < 0)
struct ID3D12RootSignature {};
std::atomic<int> release_ms{0};
struct ID3D12PipelineState {
    int made_from = 0;   // (the stand-in device's: which job made it)
    int released = 0;
    void Release() {
        if (release_ms) std::this_thread::sleep_for(std::chrono::milliseconds(release_ms));   // (a driver that keeps it)
        released++;
    }
};
struct D3D12_SHADER_BYTECODE {
    const void* pShaderBytecode;
    size_t BytecodeLength;
};
struct D3D12_COMPUTE_PIPELINE_STATE_DESC {
    ID3D12RootSignature* pRootSignature;
    D3D12_SHADER_BYTECODE CS;
};
struct D3D12_INPUT_ELEMENT_DESC {
    const char* SemanticName;
    unsigned SemanticIndex;
};
struct ID3D12Fence {
    uint64_t completed = 0;
    uint64_t GetCompletedValue() { return completed; }
};

namespace d3d {

template <class T>
struct Ref {
    T* p = nullptr;
    T* get() const { return p; }
    void reset() { p = nullptr; }
    explicit operator bool() const { return p != nullptr; }
};

int unused_switch = 3600;   // (RX_D3D12_PIPES_UNUSED's value)
int env_int(const char* name, int otherwise) {
    return !std::strcmp(name, "RX_D3D12_PIPES_UNUSED") ? unused_switch : !std::strcmp(name, "RX_D3D12_PIPES_KEEP") ? 8
         : !std::strcmp(name, "RX_D3D12_PIPES_KEEP_PRESSED") ? 4 : otherwise;   // (RX_D3D12_PIPES_UNUSED_PRESSED: its 300)
}
uint64_t over_now = 0;   // (textures_frame's look: the bytes of VRAM over pipes_pressed_at's line)
uint64_t vram_over() { return over_now; }
std::vector<std::string> logged;
void logf(const char* f, ...) {
    char b[600];
    va_list a;
    va_start(a, f);
    std::vsnprintf(b, sizeof b, f, a);
    va_end(a);
    logged.push_back(b);
}
void name_object(ID3D12PipelineState*, const char*, ...) {}
void debug_messages() {}
enum Work { kWorkStored, kWorkCompute, kWorkWaitPipeline };
void work_add(Work, int64_t, int64_t = 0) {}
int64_t work_clock() { return 0; }

struct Device {
    ID3D12Fence* fence = nullptr;
    uint64_t signaled = 0;
};
ID3D12Fence fence;
Device dev;

// ---------------------------------------------------------------- the workers: each job recorded, run when the check says
struct Job {
    std::function<void()> run;
    bool urgent = false, done = false;
};
using JobRef = std::shared_ptr<Job>;
std::vector<JobRef> pushed;
JobRef job_push(std::function<void()> run, bool urgent = false) {
    auto j = std::make_shared<Job>();
    j->run = std::move(run);
    j->urgent = urgent;
    pushed.push_back(j);
    return j;
}
bool job_done(const JobRef& j) { return !j || j->done; }
void job_hurry(const JobRef&) {}
void job_wait(const JobRef& j) {
    if (!j->done) j->run(), j->done = true;
}
void run_jobs() {
    for (const JobRef& j : pushed)
        if (!j->done) j->run(), j->done = true;
}

// ---------------------------------------------------------------- the device: each pipeline made a new one
std::deque<ID3D12PipelineState> psos;
bool refuse = false;
HRESULT make_pipeline(const D3D12_COMPUTE_PIPELINE_STATE_DESC&, Ref<ID3D12PipelineState>& pso, bool* stored) {
    *stored = false;
    if (refuse) return pso.p = nullptr, -1;
    psos.emplace_back();
    psos.back().made_from = (int)psos.size();
    pso.p = &psos.back();
    return 0;
}

struct Stage {
    int nvn_stage = 5;
    std::vector<uint8_t> dxil = std::vector<uint8_t>(64, 0x44);
};
struct Program {
    uint64_t key = 0;
};
Ref<ID3D12RootSignature> root_compute;

%(pipe)s;
std::unordered_map<uint64_t, std::unique_ptr<Pipe>> pipelines;
%(use)s
%(store)s
%(compute)s
bool pipe_made(const Pipe& pe) { return job_done(pe.job); }
%(ready)s
%(remade)s
%(let_go)s
%(line)s

}  // namespace d3d

using namespace d3d;

int fails = 0;
void expect(bool ok, const char* what) {
    if (!ok) {
        std::printf("FAIL: %%s\n", what), std::fflush(stdout);
        fails++;
    }
}

/// A graphics pipeline as graphics_pipeline_keyed makes it: its job's work kept on it, pushed, used at the present
Pipe* graphics(uint64_t key) {
    auto made = std::make_unique<Pipe>();
    Pipe* pe = made.get();
    pe->make = [pe] {
        bool stored = false;
        if (FAILED(make_pipeline(D3D12_COMPUTE_PIPELINE_STATE_DESC{}, pe->pso, &stored))) pe->pso.reset();
    };
    pe->job = job_push(pe->make);
    pipelines.emplace(key, std::move(made));
    return pipe_use(pe);
}

/// Presents from..to, each letting go as d3d_present.cpp does (pipes_remade, then pipes_let_go)
void presents(int64_t from, int64_t to) {
    for (int64_t n = from; n <= to; n++) pipes_remade(n), pipes_let_go(n);
}

int held() {
    int n = 0;
    for (auto& kv : pipelines) n += kv.second->pso.p != nullptr;
    for (auto& kv : compute_pipelines) n += kv.second->pso.p != nullptr;
    return n;
}

int main(int argc, char** argv) {
    dev.fence = &fence;
    if (argc > 1 && !std::strcmp(argv[1], "off")) {   // (RX_D3D12_PIPES_UNUSED=0)
        unused_switch = 0;
        for (uint64_t k = 0; k < 20; k++) graphics(k);
        run_jobs();
        presents(1, 8000);
        expect(held() == 20, "RX_D3D12_PIPES_UNUSED=0: nothing let go");
        return fails ? 1 : 0;
    }
    if (argc > 1 && !std::strcmp(argv[1], "pressed")) {   // (VRAM over its line: sooner, down to fewer)
        for (uint64_t k = 0; k < 20; k++) graphics(k);
        run_jobs();
        presents(1, 299);
        expect(held() == 20, "pressed: none let go before 300 presents unused");
        presents(300, 1200);
        expect(held() == 20, "not pressed: none let go at 300 presents unused, the calm 3600 holds");
        over_now = 100ull << 20;
        pipes_present = 1150;
        Pipe* recent = nullptr;
        for (auto& kv : pipelines)
            if (!recent) recent = kv.second.get(), pipe_use(recent);   // (asked for 50 presents before: kept)
        presents(1201, 1260);
        expect(held() == 4, "pressed: those unused in 300 presents let go, down to RX_D3D12_PIPES_KEEP_PRESSED (4)");
        expect(recent && recent->pso.p && !recent->let_go, "pressed: never one asked for in the last 300 presents");
        expect(!logged.empty() && logged.back().find("VRAM near its budget") != std::string::npos, "pressed: said in the log");
        // 100 held, VRAM over by 8 MB: 40 go at a present, not all the unused ones
        over_now = 8ull << 20;
        pipes_present = 2000;
        for (uint64_t k = 100; k < 196; k++) graphics(k);
        for (auto& kv : pipelines)
            if (kv.second->pso.p) pipe_use(kv.second.get());
        run_jobs();
        expect(held() == 100, "pressed: 100 held");
        presents(2340, 2340);
        expect(held() == 60, "pressed: no more let go at a present than VRAM is over by, at 1 MB each, and 32");
        over_now = 0;
        return fails ? 1 : 0;
    }
    if (argc > 1 && !std::strcmp(argv[1], "few")) {   // (fewer than RX_D3D12_PIPES_KEEP held)
        for (uint64_t k = 0; k < 5; k++) graphics(k);
        run_jobs();
        presents(1, 8000);
        expect(held() == 5, "fewer than RX_D3D12_PIPES_KEEP held: none let go, however long unused");
        return fails ? 1 : 0;
    }
    // 6 graphics pipelines and 2 compute stages', asked for at present 0; 1 more refused by the device
    Pipe* g[6];
    for (uint64_t k = 0; k < 6; k++) g[k] = graphics(k);
    Stage cs[3];
    Pipe* c[3];
    for (int k = 0; k < 2; k++) c[k] = stage_pipeline(cs[k], 0x77, true, nullptr);
    run_jobs();
    refuse = true;
    Pipe* refused = graphics(100);
    run_jobs();
    refuse = false;
    expect(held() == 8 && !refused->pso.p, "made: 8 pipelines held, the refused one with none");
    // (last asked for: c[0] first, then g[1], g[2], g[3], then the rest; the oldest go first)
    Pipe* order[] = {c[0], g[1], g[2], g[3], g[4], g[5], g[0], c[1]};
    for (int k = 0; k < 8; k++) pipes_present = 1 + k, pipe_use(order[k]);
    presents(1, 7200);
    expect(held() == 8, "no more than RX_D3D12_PIPES_KEEP (8) held: none let go, however long unused");

    // more past it: 4 graphics at present 7200 and one being made (its job not run)
    Pipe* late[4];
    for (uint64_t k = 0; k < 4; k++) late[k] = graphics(10 + k);
    Pipe* making = graphics(20);
    for (size_t i = 0; i + 1 < pushed.size(); i++)
        if (!pushed[i]->done) pushed[i]->run(), pushed[i]->done = true;
    expect(held() == 12 && !pipe_made(*making), "12 held, one being made");
    // (at 7200 the first 8 were unused 7200 presents: the oldest 4 of them go, down to 8 held)
    presents(7201, 7259);
    expect(held() == 12, "not at a present that is not a 60th");
    dev.signaled = 40, fence.completed = 39;
    // (g[0] and c[1] asked for at 7230: not unused any more)
    pipes_present = 7230;
    pipe_use(g[0]);
    pipe_use(c[1]);
    presents(7260, 7260);
    expect(held() == 8, "past both: let go down to RX_D3D12_PIPES_KEEP held");
    int gone = 0;
    for (int k = 0; k < 6; k++) gone += g[k]->let_go;
    for (int k = 0; k < 2; k++) gone += c[k]->let_go;
    for (Pipe* p : late) gone += p->let_go;
    expect(gone == 4 && !g[0]->let_go && !c[1]->let_go, "the unused ones let go, never one asked for since");
    expect(c[0]->let_go, "a compute stage's let go as a graphics one is");
    expect(!making->let_go && !refused->let_go, "neither one being made nor one the device refused");
    for (Pipe* p : late) expect(!p->let_go, "the newest kept: the oldest go first");
    expect(g[1]->let_go && g[2]->let_go && g[3]->let_go && !g[4]->let_go && !g[5]->let_go,
           "the oldest go first: c[0], g[1], g[2], g[3], not g[4] or g[5]");

    // the psos released once the fence passes what was signaled at the present that let them go
    int released = 0;
    for (auto& p : psos) released += p.released;
    expect(released == 0, "not released before the fence passed the lists that may have drawn with them");
    fence.completed = 40;
    release_ms = 300;   // (Intel's kept one for seconds: the present that lets them go waits for none)
    const auto t0 = std::chrono::steady_clock::now();
    presents(7261, 7262);
    expect(std::chrono::steady_clock::now() - t0 < std::chrono::milliseconds(250), "a present waits for no release of the driver's");
    expect(pipelines_line().find("4 put out of use not let go yet") != std::string::npos, "those being released are still counted");
    while (pipes_freed_left()) std::this_thread::sleep_for(std::chrono::milliseconds(5));
    release_ms = 0;
    released = 0;
    int twice = 0;
    for (auto& p : psos) released += p.released, twice += p.released > 1;
    expect(released == 4 && !twice, "each released once, once the fence passed");

    // asked for again: queued again, the same Pipe, a new pso
    Pipe* back = nullptr;
    for (int k = 1; k < 6 && !back; k++)
        if (g[k]->let_go) back = g[k];
    const size_t before = pushed.size();
    expect(back && pipe_use(back) == back && pushed.size() == before + 1 && !pushed.back()->urgent,
           "a graphics pipeline let go, asked for: its job queued again, the same Pipe");
    expect(!pipe_made(*back) && !back->pso.p, "until its job runs, it has no pso");
    pipe_use(back);
    expect(pushed.size() == before + 1, "asked for again before it is made: nothing more queued");
    expect(!pipe_ready(*making) && !pipe_made(*making), "a new one being made: not ready, not waited for");
    expect(pipe_ready(*back) && pipe_made(*back), "one made again: waited for, its draw never left out");
    run_jobs();
    expect(back->pso.p && !back->pso.p->released && !back->let_go, "made again: a new pso");
    bool fresh = false;
    Pipe* cb = stage_pipeline(cs[0], 0x77, true, &fresh);
    expect(cb == c[0] && fresh && pushed.back()->urgent && pushed.size() == before + 2,
           "a compute stage's, asked for by a dispatch: queued again ahead of the queue, waited for as one it started");
    run_jobs();
    fresh = true;
    expect(stage_pipeline(cs[0], 0x77, true, &fresh) == c[0] && !fresh && pushed.size() == before + 2 && c[0]->pso.p,
           "made again: asked for again, nothing queued and no wait");
    expect(pipes_back_n == 2 && pipes_let_go_n == 4, "counted: 4 let go, 2 made again");
    // a remake the device refuses (VRAM short) is tried again, 60 presents on and then twice as many each time, five times
    {
        Pipe r;
        r.make = [&r] {
            bool stored = false;
            if (FAILED(make_pipeline(D3D12_COMPUTE_PIPELINE_STATE_DESC{}, r.pso, &stored))) r.pso.reset();
        };
        r.let_go = true;
        const int64_t then = pipes_present, backs = pipes_back_n;
        const size_t queued = pushed.size();
        refuse = true;
        pipe_use(&r), pipe_use(&r);
        expect(pushed.size() == queued + 1, "a remake: queued once while it is being made");
        run_jobs();
        for (int64_t k = 0; k < 59; k++) pipes_present++, pipe_use(&r);
        expect(pushed.size() == queued + 1 && !r.pso.p, "refused: not tried again at once");
        for (int64_t k = 0; k < 10000; k++) pipes_present++, pipe_use(&r), run_jobs();
        expect(pushed.size() == queued + 6, "refused each time: tried again five times, then no more");
        r.retried = 4, refuse = false;
        for (int64_t k = 0; k < 2000; k++) pipes_present++, pipe_use(&r), run_jobs();
        expect(r.pso.p && pushed.size() == queued + 7, "made at a later try: held, nothing more queued");
        Pipe* never = refused;
        for (int64_t k = 0; k < 2000; k++) pipes_present++, pipe_use(never);
        expect(pushed.size() == queued + 7, "one refused at its first making is not tried again");
        never->used = 0, pipes_present = then, pipes_back_n = backs;
    }
    const std::string line = pipelines_line();
    expect(line.find("let go unused") != std::string::npos && line.find(" 4 let go unused and 2 made again") != std::string::npos,
           "the video memory line says how many were let go and made again");
    char want[64];
    std::snprintf(want, sizeof want, "pipelines: %%d graphics, %%d compute held", held() - 2, 2);
    expect(line.rfind(want, 0) == 0, "the video memory line counts only the pipelines with a pso");

    // not while the store's are made again (a remake waiting puts its pso in place at a present)
    pipes_present = 20000;
    for (int k = 0; k < 6; k++) pipe_use(g[k]);
    run_jobs();
    const int had = held();
    remakes_left = 1;
    presents(30000, 30000);
    expect(held() == had, "not while the store's pipelines are made again");
    remakes_left = 0;
    presents(30060, 30060);
    expect(held() == 8, "once they are in place, let go again");
    expect(!logged.empty() && logged[0].find("let go") != std::string::npos, "said in the log");
    // all asked for at 40000: more than RX_D3D12_PIPES_KEEP held, none unused long enough before 43600
    pipes_present = 40000;
    for (auto& kv : pipelines) pipe_use(kv.second.get());
    for (auto& kv : compute_pipelines) pipe_use(kv.second.get());
    run_jobs();
    const int all = held();
    presents(40001, 43619);
    expect(all > 8 && held() == all, "none let go before RX_D3D12_PIPES_UNUSED presents unused");
    presents(43620, 43620);   // (the first 60th past 3600 unused)
    expect(held() == 8, "then let go down to RX_D3D12_PIPES_KEEP");
    return fails ? 1 : 0;
}
"""


def run(command):
    r = subprocess.run(command, capture_output=True, text=True, timeout=120)
    out = (r.stdout + r.stderr).strip()
    if out:
        print(out)
    return r.returncode


def wiring(fails, draw, present):
    """The present lets go right after pipes_remade; the lookups give their pipelines through pipe_use"""
    if not re.search(r"\n\s*pipes_remade\(number\);[^\n]*\n\s*pipes_let_go\(number\);", present):
        fails.append("d3d_present.cpp: pipes_let_go is not called right after pipes_remade (no list open)")
    keyed = block(draw, "Pipe* graphics_pipeline_keyed(const std::vector<Stage>& sv, uint64_t pkey,")
    if "it != pipelines.end()) return pipe_use(it->second.get());" not in keyed or not keyed.rstrip().endswith(
            "return pipe_use(pe);\n}"):
        fails.append("graphics_pipeline_keyed: a pipeline found or made is not given through pipe_use")
    if "pe->make = [pe, d, pkey] {" not in keyed or "pe->job = job_push(pe->make);" not in keyed:
        fails.append("graphics_pipeline_keyed: its job's work is not kept on the Pipe (made again from there)")
    memo = block(draw, "Pipe* graphics_pipeline(const Program& p, const Fixed& fx, const InputLayout& il,")
    if "return st_pipes_memo++, pipe_use(pe);" not in memo:
        fails.append("graphics_pipeline: the memo's pipeline is not given through pipe_use")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = p.parse_args()
    fails = []
    draw = DRAW.read_text(encoding="utf-8")
    present = PRESENT.read_text(encoding="utf-8")
    wiring(fails, draw, present)
    code = HARNESS % {
        "pipe": block(draw, "struct Pipe {"),
        "use": between(draw, "int64_t pipes_present = 0;", "int64_t st_pipes_memo = 0, st_pipes_asked = 0;"),
        "store": between(draw, "struct Remade {", "/// (graphics_pipeline's job) pe, made from the store's blob"),
        "compute": between(draw, "std::unordered_map<const Stage*, std::unique_ptr<Pipe>> compute_pipelines;",
                           "\n}  // namespace\n\nvoid pipelines_early(const Program& p) {"),
        "ready": block(draw, "void pipe_wait(const Pipe& pe) {") + "\n" + block(draw, "bool pipe_ready(const Pipe& pe) {"),
        "remade": block(draw, "void pipes_remade(int64_t present) {"),
        "let_go": block(draw, "void pipes_let_go(int64_t present) {"),
        "line": block(draw, "std::string pipelines_line() {"),
    }
    with tempfile.TemporaryDirectory(prefix="d3d12-pipes-let-go-") as temporary:
        folder = Path(temporary)
        (folder / "pipes_let_go_test.cpp").write_text(code, encoding="utf-8")
        exe = folder / "d3d12_pipes_let_go_test.exe"
        static = ["-static"] if os.name == "nt" else []   # (-static: llvm-mingw's C++ runtime is a DLL off PATH)
        if run([args.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter",
                "-Wno-unused-variable", str(folder / "pipes_let_go_test.cpp"), "-o", str(exe)] + static):
            fails.append("the pipelines' letting go and what it reads do not build")
        else:
            if run([str(exe)]):
                fails.append("the pipelines are not let go or made again as the checks above say")
            if run([str(exe), "off"]):
                fails.append("RX_D3D12_PIPES_UNUSED=0 lets go of pipelines")
            if run([str(exe), "few"]):
                fails.append("pipelines let go while fewer than RX_D3D12_PIPES_KEEP are held")
            if run([str(exe), "pressed"]):
                fails.append("with VRAM over its line, the pipelines are not let go sooner and down to fewer")
    for f in fails:
        print("FAIL: " + f)
    if not fails:
        print("ok: the pipelines unused longest are let go once the GPU is past them, and made again when asked for")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
