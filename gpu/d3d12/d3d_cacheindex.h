// (longshot) The index beside each of the Direct3D 12 back end's cache files (d3d_progcache.cpp, d3d_pipestore.cpp; docs/d3d12.md
// section 3.5): <file>.idx, the heads of the file's records in their order, so that a start lists them with one read. Without it
// the first draw sought to each record's head, a read from the disk each (about 0.15 ms on an SSD): 69,470 programs and 13,693
// pipelines held the first picture back by seconds, and the more the preparation makes, the longer.
//
// Only a help: the cache file is what holds. The index is for one stamp, its own bytes checked, its heads' sizes adding up to
// where it says it ends, and heads spread over the file read there and compared: an index that fails any of it is not used, and
// the file is walked as before. Records added after it was written are walked from where it ends; it is written again at a start
// that walked more than kWalkMost of them, and at the preparation's end. Not in the translator's stamp (build.py STAMPED): it
// reads no record. No D3D12 here (gpu/d3d12/tests/test_d3d12_cache_index.py runs it)
#pragma once

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <filesystem>
#include <string>
#include <system_error>
#include <vector>

namespace d3d {

/// W: a record head's 8-byte words; S: which of them is the bytes that follow the head
template <size_t W, size_t S>
struct CacheIndex {
    static constexpr uint64_t kMark = 0x315844494C33444Cull;   // ("LD3LIDX1")
    static constexpr size_t kTop = 6;          // (the mark, the stamp, W, where the first record starts, where the last ends, the check)
    static constexpr size_t kWalkMost = 256;   // (records walked at a start without the index written again: some 40 ms)
    static constexpr size_t kLooks = 16;       // (heads compared with the file's)

    std::vector<uint64_t> heads;   // (W words a record, in the file's order)

    static std::string path_of(const std::string& file) { return file + ".idx"; }

    void add(const uint64_t* head) { heads.insert(heads.end(), head, head + W); }

    static uint64_t check_of(const uint64_t* top, const std::vector<uint64_t>& h) {
        uint64_t c = 0xcbf29ce484222325ull;
        for (size_t i = 0; i + 1 < kTop; i++) c = (c ^ top[i]) * 0x100000001b3ull;
        for (const uint64_t w : h) c = (c ^ w) * 0x100000001b3ull;
        return c;
    }

    /// The index of `file` (open as f, `size` bytes, its first record at `first`) read into heads. Where its last record ends:
    /// the walk goes on there. `first`, and heads empty: no index, or not this file's
    int64_t load(FILE* f, const std::string& file, uint64_t stamp, int64_t first, int64_t size) {
        heads.clear();
        FILE* in = std::fopen(path_of(file).c_str(), "rb");
        if (!in) return first;
        uint64_t top[kTop]{};
        bool good = !_fseeki64(in, 0, SEEK_END);
        const int64_t bytes = good ? _ftelli64(in) : 0;
        const int64_t rest = bytes - (int64_t)sizeof top;
        good = good && rest > 0 && rest % (int64_t)(W * 8) == 0 && !_fseeki64(in, 0, SEEK_SET) &&
               std::fread(top, 8, kTop, in) == kTop && top[0] == kMark && top[1] == stamp && top[2] == W &&
               top[3] == (uint64_t)first && top[4] <= (uint64_t)size;
        if (good) {
            heads.resize((size_t)rest / 8);
            good = std::fread(heads.data(), 8, heads.size(), in) == heads.size() && check_of(top, heads) == top[5];
        }
        std::fclose(in);
        if (good) good = fits(f, first, (int64_t)top[4]);
        if (!good) heads.clear();
        return good ? (int64_t)top[4] : first;
    }

    /// heads written as `file`'s index, its last record ending at `end`: under another name first, so that a run that ends
    /// meanwhile leaves the old one. false: not written (the next start walks the file)
    bool save(const std::string& file, uint64_t stamp, int64_t first, int64_t end) const {
        if (heads.empty()) return false;
        uint64_t top[kTop] = {kMark, stamp, W, (uint64_t)first, (uint64_t)end, 0};
        top[5] = check_of(top, heads);
        const std::string to = path_of(file), made = to + ".new";
        FILE* out = std::fopen(made.c_str(), "wb");
        if (!out) return false;
        bool good = std::fwrite(top, 8, kTop, out) == kTop && std::fwrite(heads.data(), 8, heads.size(), out) == heads.size();
        good = !std::fclose(out) && good;
        std::error_code e;
        if (good) std::filesystem::rename(made, to, e);
        if (!good || e) std::remove(made.c_str());
        return good && !e;
    }

    /// The index of a file that starts again, gone with it
    void drop(const std::string& file) {
        heads.clear();
        std::remove(path_of(file).c_str());
    }

private:
    /// The heads' sizes add up from first to end, and those looked at are the file's own
    bool fits(FILE* f, int64_t first, int64_t end) const {
        const size_t n = heads.size() / W, step = std::max<size_t>(n / kLooks, 1);
        int64_t at = first;
        for (size_t i = 0; i < n; i++) {
            const uint64_t* h = &heads[i * W];
            if (end - at < (int64_t)(W * 8) || h[S] > (uint64_t)(end - at - (int64_t)(W * 8))) return false;
            if (i % step == 0 || i + 1 == n) {
                uint64_t there[W];
                if (_fseeki64(f, at, SEEK_SET) || std::fread(there, 8, W, f) != W || !std::equal(there, there + W, h)) return false;
            }
            at += (int64_t)(W * 8) + (int64_t)h[S];
        }
        return at == end;
    }
};

}  // namespace d3d
