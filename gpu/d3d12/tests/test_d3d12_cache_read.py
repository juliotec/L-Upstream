"""A program kept in the Direct3D 12 back end's program cache is read on a worker at its key's first want, not on the replay
thread (gpu/d3d12/d3d_shader.cpp cache_read, docs/d3d12.md section 3.5).

On a hard disk each read was ~35 ms a program, under the cache's lock, on the replay thread: at Kokiri Forest 266 programs
read in one window held it 7.3 to 9 s. cache_read and program_reading are cut out of the source and run here with stand-ins
for the workers and the cache:
  - a key's first want with records kept: one read queued (urgent), and the want answered with a stub of no stages whose
    `making` is the read (program_reading says so; a translated program, made or failing, is not one);
  - a want while it reads: the same stub, no second read;
  - a want once read: the key's variants are the read's, and the answer null (program_for goes on to them);
  - a key with no records: no read, null (translated).
And read from the sources:
  - program_for asks cache_read for a mesh and a graphics or compute key before their variants are asked;
  - draw_one leaves a draw out while its program is read where its targets keep an earlier picture (unless
    RX_D3D12_PIPE_SKIP=0), else waits for the read (program_wait_ahead: the look-ahead starts the later reads) and asks
    again; a dispatch and a mesh draw wait and ask again;
  - progcache_load holds cache_mu only to find where the records lie, and reads them on a handle of its own after it.

    python -I -B gpu/d3d12/tests/test_d3d12_cache_read.py [--cxx clang++]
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
SHADER = ROOT / "gpu" / "d3d12" / "d3d_shader.cpp"
DRAW = ROOT / "gpu" / "d3d12" / "d3d_draw.cpp"
CACHE = ROOT / "gpu" / "d3d12" / "d3d_progcache.cpp"

HARNESS = r"""
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <memory>
#include <unordered_map>
#include <vector>

struct Job { bool done = false; bool urgent = false; std::function<void()> run; };
using JobRef = std::shared_ptr<Job>;
std::vector<JobRef> pushed;
JobRef job_push(std::function<void()> run, bool urgent) {
    auto j = std::make_shared<Job>();
    j->run = std::move(run), j->urgent = urgent;
    pushed.push_back(j);
    return j;
}
bool job_done(const JobRef& j) { return !j || j->done; }
struct Stage { int x = 0; };
struct Program {
    uint64_t key = 0;
    bool failed = false;
    std::vector<Stage> stages, mesh_cs;
    JobRef making;
};
std::unordered_map<uint64_t, int> kept;   // (key: its records in the stand-in cache)
int loads = 0;
int progcache_has(uint64_t key) { return kept.count(key) ? 1 : 0; }
void progcache_load(uint64_t key, std::vector<std::unique_ptr<Program>>& variants) {
    loads++;
    const auto it = kept.find(key);
    if (it == kept.end()) return;
    for (int i = 0; i < it->second; i++) {
        auto p = std::make_unique<Program>();
        p->key = key, p->stages.resize(2);
        variants.push_back(std::move(p));
    }
    kept.erase(it);
}

@CACHE_READ@

@PROGRAM_READING@

static int fails = 0;
#define CHECK(c, what) do { if (!(c)) { std::printf("FAIL: %s\n", what); fails++; } } while (0)

int main() {
    std::vector<std::unique_ptr<Program>> v;
    kept[7] = 2;
    const Program* a = cache_read(7, v);
    CHECK(a && v.empty(), "a key's first want with records kept is answered with a stub, its variants not read yet");
    CHECK(pushed.size() == 1 && pushed[0]->urgent, "one read queued, urgent");
    CHECK(loads == 0, "nothing read on the asking thread");
    CHECK(a && program_reading(*a) && a->key == 7 && a->making == pushed[0], "the stub: no stages, its making the read");
    const Program* b = cache_read(7, v);
    CHECK(b == a && pushed.size() == 1, "a want while it reads: the same stub, no second read");
    pushed[0]->run(), pushed[0]->done = true;
    CHECK(loads == 1, "read once, on the worker");
    const Program* c = cache_read(7, v);
    CHECK(!c && v.size() == 2, "once read: the key's variants, and no stub");
    CHECK(a->key == 7, "the stub stays alive for a caller that still holds it");
    CHECK(!cache_read(7, v) && pushed.size() == 1, "a key with variants: nothing more");
    std::vector<std::unique_ptr<Program>> w;
    CHECK(!cache_read(9, w) && pushed.size() == 1 && w.empty(), "a key with no records: no read, translated");
    // program_reading: only the stub
    Program made;
    made.stages.resize(1), made.making = std::make_shared<Job>();
    CHECK(!program_reading(made), "a program being translated (its stages from its front end) is not being read");
    Program failed;
    failed.failed = true, failed.making = std::make_shared<Job>();
    CHECK(!program_reading(failed), "a failed program is not being read");
    Program mesh;
    mesh.mesh_cs.resize(1), mesh.making = std::make_shared<Job>();
    CHECK(!program_reading(mesh), "a mesh program being translated is not being read");
    if (!fails) std::printf("ok: cache_read and program_reading\n");
    return fails ? 1 : 0;
}
"""

def static_problems(shader, draw, cache):
    out = []
    pf = block(shader, "const Program* program_for(const State& s, bool compute, const uint8_t color_types[8]) {")
    ask = "if (const Program* reading = cache_read(key, variants)) return reading;"
    if pf.count(ask) != 2:
        out.append("program_for does not ask cache_read for both a mesh key and a graphics or compute key")
    for part in (between(pf, "if (!compute && stage_code[7]) {", "auto p = std::make_unique<Program>();"),
                 pf[pf.index("if (compute ? !stage_code[5] : !stage_code[0]) return nullptr;"):]):
        if part.find(ask) < 0 or part.find(ask) > part.find("for (auto& p : variants) {"):
            out.append("program_for asks a key's variants before cache_read read them")
    if "progcache_load(key, variants)" in pf:
        out.append("program_for still reads a key's records on its own thread")
    one = block(draw, "static bool draw_one(")
    reading = between(one, "if (p && program_reading(*p)) {", "if (!p || p->compute")
    if not ("targets_persistent(tg)" in reading and "left_pending(" in reading and "program_wait_ahead(*p);" in reading
            and "p = program_for(s, false, tg.types);" in reading and '"RX_D3D12_PIPE_SKIP"' in reading):
        out.append("draw_one: a draw whose program is read is not left out where it may be, else waited for and asked again")
    for what, again in (("a dispatch", "if (p && program_reading(*p)) program_wait_ahead(*p), p = program_for(s, true, no_types);"),
                        ("a mesh draw", "if (p && program_reading(*p)) program_wait_ahead(*p), p = program_for(s, false, tg.types);")):
        if again not in draw:
            out.append("%s whose program is read does not wait for it and ask again" % what)
    load = block(cache, "void progcache_load(uint64_t key, std::vector<std::unique_ptr<Program>>& variants) {")
    locked = between(load, "std::lock_guard<std::mutex> lk(cache_mu);", "}", unique=False)
    if "file.places(key)" not in locked or "read_places" in locked:
        out.append("progcache_load reads the records under cache_mu (only where they lie may be found under it)")
    after = load[load.index("if (ps.empty()) return;"):]
    if 'fopen(path.c_str(), "rb")' not in after or "ProgramFile::read_places(own, key, ps, &bad)" not in after:
        out.append("progcache_load does not read the records on a handle of its own after the lock")
    return out


def build_run(cxx, source, tmp, name):
    cpp, exe = os.path.join(tmp, name + ".cpp"), os.path.join(tmp, name)
    with open(cpp, "w", encoding="utf-8") as f:
        f.write(source)
    built = subprocess.run([cxx, "-std=c++17", cpp, "-o", exe], capture_output=True, text=True)
    if built.returncode:
        print(built.stdout + built.stderr)
        print("FAIL: %s does not compile" % name)
        return False
    ran = subprocess.run([exe], capture_output=True, text=True)
    print(ran.stdout, end="")
    return ran.returncode == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--cxx", default=os.environ.get("CXX", "c++"))
    args = parser.parse_args()
    shader, draw = SHADER.read_text(encoding="utf-8"), DRAW.read_text(encoding="utf-8")
    problems = static_problems(shader, draw, CACHE.read_text(encoding="utf-8"))
    for p in problems:
        print("FAIL:", p)
    cut = (between(shader, "struct CacheRead {", "/// (shader_mu held)") +
           block(shader, "const Program* cache_read(uint64_t key, std::vector<std::unique_ptr<Program>>& variants) {"))
    reading = block(shader, "bool program_reading(const Program& p) {")
    source = HARNESS.replace("@CACHE_READ@", cut).replace("@PROGRAM_READING@", reading)
    ok = True
    with tempfile.TemporaryDirectory() as tmp:
        ok = build_run(args.cxx, source, tmp, "cache_read") and ok
    if problems or not ok:
        return 1
    print("ok: kept programs are read on a worker, the replay answered with a stub meanwhile")
    return 0


if __name__ == "__main__":
    sys.exit(main())
