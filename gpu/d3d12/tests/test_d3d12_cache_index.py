"""The Direct3D 12 back end's cache files are listed at a start with one read each, from the index beside them
(gpu/d3d12/d3d_cacheindex.h, docs/d3d12.md section 3.5), and an index that is not the file's is never used.

A start walked each file before its first draw: a seek and a read from the disk for each record. 13,693 pipelines took over
2 s on an SSD, and the program cache beside them had 69,470 records.

The files' own code (d3d_progcache.cpp ProgramFile, d3d_pipestore.cpp PipeFile) is cut out of the sources and run here, its
seeks counted:
- the first start of a file with no index walks it and writes the index; the next lists the same records with a few seeks, and
  each record reads back; the last record of a pipeline's key still wins;
- records added since are walked from where the index ends, and a few of them leave the index as it was; save_index (the
  preparation's end) lists them too;
- an index with any one byte changed, cut short, of another stamp, of another file with the same stamp, or that ends past the
  file is not used: the file is walked, its records listed right, and the index written again;
- a record a run's end cut short, after the index, is cut off;
- a file that starts again takes its index with it.

    python -I -B gpu/d3d12/tests/test_d3d12_cache_index.py [--cxx clang++]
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

D3D12 = Path(__file__).resolve().parents[3] / "gpu" / "d3d12"
PROG = D3D12 / "d3d_progcache.cpp"
STORE = D3D12 / "d3d_pipestore.cpp"
INTERNAL = D3D12 / "d3d_internal.h"

HARNESS = r"""
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <random>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>
#ifdef _WIN32
#include <io.h>
static int seek_to(FILE* f, long long at, int how) { return _fseeki64(f, at, how); }
#else
#include <unistd.h>
#define _ftelli64 ftello
#define _fileno fileno
static int _chsize_s(int fd, long long size) { return ftruncate(fd, (off_t)size); }
static int seek_to(FILE* f, long long at, int how) { return fseeko(f, (off_t)at, how); }
#endif
static long seeks;
#define _fseeki64(f, at, how) (seeks++, seek_to(f, at, how))
#include "d3d_cacheindex.h"

namespace d3d {
#include "pipekey.inc"
namespace prog {
#include "prog.inc"
}
namespace pipes {
#include "pipes.inc"
}
}  // namespace d3d
using namespace d3d;

static int fails;
#define EXPECT(ok, ...)                                                                                                    \
    do {                                                                                                                   \
        if (!(ok) && fails++ < 40) std::printf("FAIL: %s: ", what), std::printf(__VA_ARGS__), std::printf("\n");           \
    } while (0)
using Bytes = std::vector<uint8_t>;
using Recs = std::vector<std::pair<uint64_t, Bytes>>;   // (a key and its record, in the file's order)

static Bytes slurp(const std::string& p) {
    Bytes b;
    if (FILE* f = std::fopen(p.c_str(), "rb")) {
        for (int c; (c = std::fgetc(f)) != EOF;) b.push_back((uint8_t)c);
        std::fclose(f);
    }
    return b;
}
static void spill(const std::string& p, const Bytes& b) {
    FILE* f = std::fopen(p.c_str(), "wb");
    if (!f || std::fwrite(b.data(), 1, b.size(), f) != b.size()) std::printf("FAIL: %s not written\n", p.c_str()), fails++;
    if (f) std::fclose(f);
}

struct Prog {
    static constexpr const char* what = "the program cache";
    prog::ProgramFile f;
    bool open(const std::string& p, uint64_t stamp) { return f.open(p.c_str(), stamp); }
    bool add(uint64_t k, const Bytes& b) { return f.add(k, b); }
    bool right(const Recs& recs) {   // (each key's records, in their order)
        std::unordered_map<uint64_t, std::vector<Bytes>> want;
        for (const auto& [k, b] : recs) want[k].push_back(b);
        if (f.unread.size() != want.size() || f.kept != recs.size()) return false;
        for (const auto& [k, b] : want)
            if (f.take(k) != b) return false;
        return true;
    }
};
struct Pipes {
    static constexpr const char* what = "the pipeline store";
    pipes::PipeFile f;
    bool open(const std::string& p, uint64_t stamp) { return f.open(p.c_str(), stamp, 1ll << 40); }
    bool add(uint64_t k, const Bytes& b) { return f.add({k, ~k}, b.data(), b.size(), true); }
    bool right(const Recs& recs) {   // (each key's last record)
        std::unordered_map<uint64_t, Bytes> want;
        for (const auto& [k, b] : recs) want[k] = b;
        if (f.index.size() != want.size() || f.kept != want.size()) return false;
        Bytes got;
        for (const auto& [k, b] : want)
            if (!f.find({k, ~k}, got) || got != b) return false;
        return true;
    }
};

template <class T>
static void cases(const std::string& folder) {
    const char* what = T::what;
    const std::string p = folder + "/cache.bin", idx = p + ".idx";
    const uint64_t stamp = 0x1234567890abcdefull;
    std::mt19937_64 rng(20261212);
    const auto fill = [&](T& t, Recs& recs, int n) {
        for (int i = 0; i < n; i++) {
            Bytes b(1 + rng() % 300);
            for (uint8_t& x : b) x = (uint8_t)rng();
            const uint64_t k = !recs.empty() && rng() % 10 == 0 ? recs[rng() % recs.size()].first : rng();
            EXPECT(t.add(k, b), "a record added");
            recs.push_back({k, b});
        }
    };
    // one start: the records right, `walked` of them not from the index; its seeks
    const auto start = [&](const char* when, const Recs& recs, size_t walked, long seeks_most) {
        T t;
        seeks = 0;
        EXPECT(t.open(p, stamp) && !t.f.started, "%s: the file opens", when);
        const long n = seeks;
        EXPECT(t.f.walked == walked, "%s: %zu records walked, not %zu", when, t.f.walked, walked);
        EXPECT(n <= seeks_most, "%s: %ld seeks, more than %ld", when, n, seeks_most);
        EXPECT(t.right(recs), "%s: the records listed are not the file's", when);
        t.f.close();
    };
    Recs recs;
    {
        T t;
        EXPECT(t.open(p, stamp) && t.f.started, "a new file");
        fill(t, recs, 2000);
        t.f.close();
    }
    start("no index", recs, 2000, 5000);
    start("the index", recs, 0, 40);
    const Bytes index = slurp(idx);
    {   // (a few records added: walked, the index left as it was)
        T t;
        EXPECT(t.open(p, stamp), "opened again");
        fill(t, recs, 100);
        t.f.close();
    }
    start("records added since", recs, 100, 140);
    EXPECT(slurp(idx) == index, "a few records added write the index again");
    {
        T t;
        EXPECT(t.open(p, stamp) && t.f.save_index(), "the index written at the preparation's end");
        fill(t, recs, 3);
        EXPECT(t.f.save_index(), "the index written again, over the one there");
        t.f.close();
    }
    start("the index of the preparation's end", recs, 0, 40);
    const Bytes good = slurp(idx), data = slurp(p);

    // (indexes that are not the file's)
    const auto refused = [&](const char* when, const Bytes& b) {
        spill(idx, b);
        start(when, recs, recs.size(), 5000);
        EXPECT(slurp(idx) == good, "%s: the index is not written again as it was", when);
    };
    for (int i = 0; i < 60; i++) {
        Bytes b = good;
        b[i < 48 ? (size_t)i : 48 + rng() % (b.size() - 48)] ^= (uint8_t)(1 + rng() % 255);
        refused("an index with a byte changed", b);
    }
    for (const size_t n : {(size_t)0, (size_t)20, (size_t)48, good.size() / 2, good.size() - 1}) refused("an index cut short", {good.begin(), good.begin() + (long)n});
    {   // (another file of the same stamp, longer than this one's: its index good on its own)
        const std::string other = folder + "/other.bin";
        T t;
        Recs more;
        EXPECT(t.open(other, stamp), "another file");
        fill(t, more, 1000);
        EXPECT(t.f.save_index(), "another file's index");
        t.f.close();
        refused("another file's index", slurp(other + ".idx"));
        std::remove(other.c_str()), std::remove((other + ".idx").c_str());
    }
    {   // (the file shorter than its index says: an older copy of it put back)
        T t;
        Recs longer = recs;
        EXPECT(t.open(p, stamp), "opened again");
        fill(t, longer, 5);
        EXPECT(t.f.save_index(), "its index");
        t.f.close();
        spill(p, data);
        start("an index that ends past the file", recs, recs.size(), 5000);
    }
    {   // (a run's end in a record after the index)
        Bytes b = data;
        b.insert(b.end(), 40, 1);
        spill(p, b);
        T t;
        EXPECT(t.open(p, stamp) && t.f.cut && t.f.walked == 0, "a record cut short after the index: cut off");
        t.f.close();
        EXPECT(slurp(p) == data, "a record cut short after the index: the file cut back to its last whole record");
        start("after the cut", recs, 0, 40);
    }
    {
        T t;
        EXPECT(t.open(p, stamp + 1) && t.f.started && slurp(idx).empty(), "another stamp: the file starts again, its index gone");
        t.f.close();
    }
    std::remove(p.c_str()), std::remove(idx.c_str());
}

int main(int, char** argv) {
    cases<Prog>(argv[1]);
    cases<Pipes>(argv[1]);
    return fails ? 1 : 0;
}
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--cxx", default="c++")
    args = parser.parse_args()
    prog, store = PROG.read_text(encoding="utf-8"), STORE.read_text(encoding="utf-8")
    consts = "".join(between(prog, d, "\n", PROG) + "\n" for d in (
        "constexpr uint32_t kMagic", "constexpr uint32_t kFormat", "constexpr int64_t kFileHead",
        "constexpr int64_t kRecordHead", "constexpr uint64_t kPayloadMost"))
    fails = []
    prepare = (D3D12 / "d3d_prepare.cpp").read_text(encoding="utf-8")
    ended = prepare.find("settle(0);\n    fclose(f);")
    if ended < 0 or "progcache_index(), pipestore_index();" not in prepare[ended:]:
        fails.append("d3d_prepare.cpp run: the preparation's end does not write the two files' indexes")
    with tempfile.TemporaryDirectory(prefix="d3d12-cache-index-") as temporary:
        folder = Path(temporary)
        pieces = {
            "pipekey.inc": block(INTERNAL.read_text(encoding="utf-8"), "struct PipeKey {", INTERNAL) + ";\n",
            "prog.inc": consts + block(prog, "uint64_t check_of(", PROG) + "\n" + block(prog, "struct ProgramFile {", PROG) + ";\n",
            "pipes.inc": between(store, "constexpr uint32_t kMagic", "/// The file: its records listed by key", STORE) +
            block(store, "struct PipeFile {", STORE) + ";\n",
            "test.cpp": HARNESS}
        for name, text in pieces.items():
            (folder / name).write_text(text, encoding="utf-8")
        exe = folder / "d3d12_cache_index_test.exe"
        compile_ = [args.cxx, "-std=c++20", "-O2", "-Wall", "-Wextra", "-Werror", "-Wno-missing-field-initializers", "-I" + str(folder),
                    "-I" + str(D3D12), str(folder / "test.cpp"), "-o", str(exe)] + (["-static"] if os.name == "nt" else [])
        for command in (compile_, [str(exe), str(folder)]):
            result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=600)
            print(result.stdout, end="")
            print(result.stderr, end="", file=sys.stderr)
            if result.returncode:
                fails.append("%s exits %d" % (Path(command[0]).name, result.returncode))
                break
    for f in fails:
        print("FAIL: " + f)
    if fails:
        raise SystemExit(1)
    print("ok: the cache files listed from their indexes, and walked where an index is not theirs")


if __name__ == "__main__":
    main()
