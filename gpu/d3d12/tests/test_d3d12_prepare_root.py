"""The preparation's compute pipelines (gpu/d3d12/d3d_draw.cpp prepare_root, pipelines_prepare; docs/d3d12.md section 3.7):
the root signature they are made with.

prepare_root cut out of the source and run with stand-ins: in a --prepare-shaders run (LONGSHOT_PREPARE_ONLY: no game, so no
draws' setup ever comes) both root signatures are made at once, nothing waited for (each compute program of the list waited a
minute for a frame that never came, and the builder's preparation did not end), and the store's stamp holds both; one that is
not made leaves the pipelines to play, asked for once. With a game, the setup's is waited for once, not once a program, and
taken as soon as it is there, also after that wait ended.
And read from the sources: the preparation waits for the pipelines it started before it writes the stores' indexes.

    python -I -B gpu/d3d12/tests/test_d3d12_prepare_root.py [--cxx clang++]
"""
import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block   # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

D3D12 = Path(__file__).resolve().parents[1]
DRAW = D3D12 / "d3d_draw.cpp"
PREPARE = D3D12 / "d3d_prepare.cpp"

PROGRAM = r'''
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <thread>

struct ID3D12RootSignature { int id; };
static ID3D12RootSignature roots[2] = {{1}, {2}};
struct Ref {
    ID3D12RootSignature* p = nullptr;
    ID3D12RootSignature* get() const { return p; }
    explicit operator bool() const { return p != nullptr; }
};
static Ref root_graphics, root_compute;
static std::atomic<ID3D12RootSignature*> early_root{nullptr};
static bool prepare_only, refuses;
static int made[2], logs, waits, comes_at = -1;
static bool env_on(const char* n) { return prepare_only && !std::strcmp(n, "LONGSHOT_PREPARE_ONLY"); }
static void logf(const char*, ...) { logs++; }
static ID3D12RootSignature* make_root(bool compute) { return made[compute]++, refuses ? nullptr : &roots[compute]; }
/// (the cut's sleep: counted, and the setup's root signature comes at wait comes_at)
static void wait_a_while(std::chrono::milliseconds) {
    if (++waits == comes_at) early_root.store(&roots[1]);
}

@CUT@

int main(int argc, char** argv) {
    const char* mode = argc > 1 ? argv[1] : "";
    prepare_only = !std::strncmp(mode, "only", 4), refuses = !std::strcmp(mode, "only-refused");
    if (!std::strcmp(mode, "game")) comes_at = 3;
    ID3D12RootSignature* r[3];
    for (auto& x : r) x = prepare_root();
    const int waited = waits;
    if (!std::strcmp(mode, "game-late")) early_root.store(&roots[1]);
    ID3D12RootSignature* last = prepare_root();
    std::printf("%d%d%d%d made %d %d waits %d %d logs %d\n", r[0] == &roots[1], r[1] == &roots[1], r[2] == &roots[1],
                last == &roots[1], made[0], made[1], waited, waits - waited, logs);
}
'''

WANT = {
    "only": "1111 made 1 1 waits 0 0 logs 0",
    "only-refused": "0000 made 1 1 waits 0 0 logs 1",
    "game": "1111 made 0 0 waits 3 0 logs 0",
    "game-late": "0001 made 0 0 waits 600 0 logs 1",
}


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--cxx", default="c++")
    a = p.parse_args()
    fails = []
    draw, prepare = DRAW.read_text(encoding="utf-8"), PREPARE.read_text(encoding="utf-8")
    cut = block(draw, "static ID3D12RootSignature* prepare_root() {")
    if cut.count("std::this_thread::sleep_for(") != 1:
        fails.append("prepare_root: one sleep, the wait for the draws' setup")
    cut = cut.replace("std::this_thread::sleep_for(", "wait_a_while(")
    if "early_root" in block(draw, "size_t pipelines_prepare(const Program& p) {"):
        fails.append("pipelines_prepare asks prepare_root, which waits once, not early_root itself")
    run = block(prepare, "void run() {")
    at = [run.find(t) for t in ("settle(0);\n", "pipelines_prepared();", "progcache_index(), pipestore_index();")]
    if min(at) < 0 or at != sorted(at):
        fails.append("d3d_prepare.cpp run: the pipelines started are waited for before the stores' indexes are written")
    with tempfile.TemporaryDirectory(prefix="d3d12-prepare-root-") as tmp:
        cpp, exe = Path(tmp) / "root.cpp", Path(tmp) / "root.exe"
        cpp.write_text(PROGRAM.replace("@CUT@", cut), encoding="utf-8")
        c = subprocess.run([a.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", str(cpp), "-o", str(exe)] +
                           (["-static"] if sys.platform == "win32" else []), capture_output=True, text=True)
        if c.returncode:
            print(c.stdout + c.stderr)
            raise SystemExit("FAIL: the harness does not build")
        for mode, want in WANT.items():
            r = subprocess.run([str(exe), mode], capture_output=True, text=True, timeout=60)
            if r.returncode or r.stdout.strip() != want:
                fails.append("%s: %r, not %r (exit %d)" % (mode, r.stdout.strip(), want, r.returncode))
    for f in fails:
        print("FAIL: " + f)
    if fails:
        raise SystemExit(1)
    print("ok: a --prepare-shaders run makes both root signatures itself; with a game the setup's is waited for once")


if __name__ == "__main__":
    main()
