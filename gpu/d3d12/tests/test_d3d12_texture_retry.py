"""The Direct3D 12 back end's textures refused for want of memory (gpu/d3d12/d3d_texture.cpp textures_retry): one stayed empty
until the game ended, though memory came back a moment later.

textures_retry is cut out of the source and run on stand-ins, presents counted one by one: a texture refused for want of
memory is forgotten 60 presents later, and what texture_srv found with it (found_gen), so its next use makes it; one refused
for another reason, and those that have a resource, stay; refused again and again, it is tried after 120, 240 ... presents, 1920
at most, and after 60 again once none was refused for a while; with none refused nothing is walked. The source is read for the
rest: tex_resource marks a texture only on E_OUTOFMEMORY, and textures_frame, where no draw holds one, calls it. The code cut
with each rule taken out fails.

    python -I -B gpu/d3d12/tests/test_d3d12_texture_retry.py [--cxx clang++]
"""
import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))   # (gpu/d3d12/tests/srccut.py: python -I leaves this folder off the path)
from srccut import block  # noqa: E402

RUN_ALL_ARGS = ["--cxx", "{cxx}"]

SOURCE = Path(__file__).resolve().parents[1] / "d3d_texture.cpp"

HARNESS = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <memory>
#include <unordered_map>
struct Tex { bool res = false, no_memory = false; };
std::unordered_map<int, std::unique_ptr<Tex>> sampled;
uint64_t tex_now = 0, tex_no_memory = 0, found_gen = 1;
void logf(const char*, ...) {}
@CODE@
#define CHECK(c, ...) do { if (!(c)) { std::printf("FAIL: " __VA_ARGS__); std::printf("\n"); return 1; } } while (0)
void refuse(int k) { sampled[k] = std::make_unique<Tex>(); sampled[k]->no_memory = true, tex_no_memory++; }
/// The presents until texture k is forgotten (0: not within 5000)
int until_gone(int k) {
    for (int n = 1; n <= 5000; n++) if (tex_now++, textures_retry(), !sampled.count(k)) return n;
    return 0;
}
int main() {
    for (int i = 0; i < 100; i++) tex_now++, textures_retry();
    sampled[1] = std::make_unique<Tex>(), sampled[1]->res = true;
    sampled[2] = std::make_unique<Tex>();   // (larger than D3D12's textures, say)
    refuse(3);
    const uint64_t gen = found_gen;
    int n = until_gone(3);
    CHECK(n >= 60 && n <= 62, "tried again after %d presents, not 60", n);
    CHECK(found_gen > gen, "what was found with it stays");
    CHECK(sampled.count(1) && sampled.count(2), "a texture not refused for want of memory went too");
    for (int want : {120, 240, 480, 960, 1920, 1920}) {
        refuse(3), n = until_gone(3);
        CHECK(n >= want - 2 && n <= want + 2, "refused again: after %d presents, not %d", n, want);
    }
    for (int i = 0; i < 2000; i++) tex_now++, textures_retry();
    refuse(3), n = until_gone(3);
    CHECK(n >= 60 && n <= 62, "after a while without one: %d presents, not 60", n);
    const uint64_t still = found_gen;
    for (int i = 0; i < 5000; i++) tex_now++, textures_retry();
    CHECK(found_gen == still && sampled.size() == 2, "something went with none refused");
    return 0;
}
"""

BROKEN = {
    "never tried again": ("if (tex_now < at) return;", "return;"),
    "tried at once": ("if (tex_now < at) return;", ""),
    "what was found stays": ("found_gen++;", ""),
    "every empty one goes": (" && it->second->no_memory", ""),
    "one with a resource goes": ("!it->second->res && it->second->no_memory", "true"),
    "the wait does not grow": ("std::min<uint64_t>(wait * 2, 1920)", "60"),
    "the wait grows on": ("std::min<uint64_t>(wait * 2, 1920)", "wait * 2"),
    "the wait stays long": ("if (tex_now >= at) at = 0, wait = 60;", "if (tex_now >= at) at = 0;"),
}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cxx", default="c++")
    args = p.parse_args()
    text = SOURCE.read_text(encoding="utf-8")
    code, bad = block(text, "void textures_retry() {"), []
    if "if (hr == E_OUTOFMEMORY) x->no_memory = true, tex_no_memory++;" not in block(text, "bool tex_resource(Tex* x"):
        bad.append("tex_resource does not mark a texture refused for want of memory, or marks others")
    if "textures_retry();" not in block(text, "void textures_frame(int64_t present) {"):
        bad.append("textures_frame does not have the refused textures tried again")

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
