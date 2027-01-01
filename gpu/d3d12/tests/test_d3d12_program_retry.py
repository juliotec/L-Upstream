"""The Direct3D 12 back end's programs that failed for want of memory (gpu/d3d12/d3d_shader.cpp programs_retry): one stayed failed
until the game ended, its draws left out, though memory came back a moment later.

programs_retry is cut out of the source and run on stand-ins, the clock counted by hand: a variant that failed for want of memory
leaves its key's variants 1 s after it was first asked for again, so the ask translates it anew; failed again and again, it
leaves after 2, 4 ... s, 32 at most; one that failed for what it is stays, and so do those that translated and one a worker
still makes. The program itself lives on: a caller may hold it. The source is read for the rest: program_for calls it before
each look through a key's variants. The code cut with each rule taken out fails.

    python -I -B gpu/d3d12/tests/test_d3d12_program_retry.py [--cxx clang++]
"""
import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import between, block  # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

SOURCE = Path(__file__).resolve().parents[1] / "d3d_shader.cpp"

HARNESS = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <memory>
#include <unordered_map>
#include <vector>
int alive = 0;
struct Program {
    uint64_t key = 7;
    bool failed = false, no_memory = false, made = true;
    Program() { alive++; }
    ~Program() { alive--; }
};
bool program_made(const Program& p) { return p.made; }
int64_t now_ns = 5000000000;
int64_t work_clock() { return now_ns; }
void logf(const char*, ...) {}
@CODE@
#define CHECK(c, ...) do { if (!(c)) { std::printf("FAIL: " __VA_ARGS__); std::printf("\n"); return 1; } } while (0)
std::vector<std::unique_ptr<Program>> variants;
Program* add(bool failed, bool no_memory, bool made = true) {
    variants.push_back(std::make_unique<Program>());
    Program* p = variants.back().get();
    p->failed = failed, p->no_memory = no_memory, p->made = made;
    return p;
}
bool has(const Program* p) {
    for (auto& v : variants) if (v.get() == p) return true;
    return false;
}
/// The tenths of a second until p leaves the variants, asked for at each (0: not within 100 s)
int until_gone(const Program* p) {
    programs_retry(variants);
    if (!has(p)) return -1;
    for (int n = 1; n <= 1000; n++) if (now_ns += 100000000, programs_retry(variants), !has(p)) return n;
    return 0;
}
int main() {
    const Program *good = add(false, false), *bad = add(true, false), *making = add(true, true, false);
    int made = 3;
    for (int want : {10, 20, 40, 80, 160, 320, 320}) {
        const Program* p = add(true, true);
        made++;
        const int n = until_gone(p);
        CHECK(n == want, "gone after %d tenths of a second, not %d", n, want);
        CHECK(alive == made, "a program a caller may hold was freed");
    }
    const Program *a = add(true, true), *b = add(true, true);   // (two of one key, made side by side)
    CHECK(until_gone(a) == 320 && !has(b), "two of one key do not go together");
    CHECK(has(good), "one that translated went");
    CHECK(has(bad), "one that failed for what it is went");
    CHECK(has(making), "one a worker still makes went");
    return 0;
}
"""

BROKEN = {
    "tried at once": ("if (now < r.at) return;", ""),
    "never tried again": ("if (now < r.at) return;", "return;"),
    "every failed one goes": (" && p->no_memory", ""),
    "one still made goes": ("program_made(*p) && ", ""),
    "the wait does not grow": ("r.wait * 2", "r.wait"),
    "the wait grows on": ("std::min<int64_t>(r.wait * 2, 32000000000)", "r.wait * 2"),
    "the next failure does not wait": ("r.at = 0;", ""),
    "a held one is freed": ("programs_given_up.push_back(std::move(p));", "p.reset();"),
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cxx", default="c++")
    args = ap.parse_args()
    text = SOURCE.read_text(encoding="utf-8")
    if "void programs_retry(" not in text:
        print("FAIL: a program that failed for want of memory is never tried again")
        return 1
    code, bad = between(text, "struct ProgramRetry {", "const Program* program_for("), []
    asks = block(text, "const Program* program_for(const State& s, bool compute, const uint8_t color_types[8]) {")
    for loop, call in (("for (auto& p : *asked->variants) {", "programs_retry(*asked->variants);"),
                       ("for (auto& p : variants) {", "programs_retry(variants);")):
        parts = asks.split(loop)
        if len(parts) < 2 or not all(part.rstrip().endswith(call) for part in parts[:-1]):
            bad.append(f"program_for does not call {call} before each {loop}")

    with tempfile.TemporaryDirectory() as tmp:
        def run(name, body):
            src, exe = Path(tmp) / f"{name}.cpp", Path(tmp) / f"{name}.exe"
            src.write_text(HARNESS.replace("@CODE@", body), encoding="utf-8")
            subprocess.run([args.cxx, "-std=c++20", "-O1", "-Wall", str(src), "-o", str(exe)], check=True)
            return subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)

        r = run("whole", code)
        if r.returncode:
            bad.append(r.stdout.strip())
        for i, (what, (old, new)) in enumerate(BROKEN.items()):
            if code.count(old) != 1:
                bad.append(f"{what}: {old!r} is not in the code once")
            elif not run(f"broken{i}", code.replace(old, new)).returncode:
                bad.append(f"{what}: passes")
    for b in bad:
        print("FAIL:", b)
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
