// host/zs.c hos_zs_keep writes a file only when it does not already hold those bytes (the prompts' tables, the same at each
// start: 1.8 MB and two disk flushes a start); a damaged file, a stopped write's .new, a FIFO are written; hos_zs_write always.
#include "check.h"
#include <algorithm>
#include <cstring>
#include <filesystem>
#include <vector>
#ifndef _WIN32
#include <sys/stat.h>
#endif
extern "C" {
int hos_zs_write(const char* path, const uint8_t* data, size_t n);
int hos_zs_keep(const char* path, const uint8_t* data, size_t n);
size_t hos_zs_head(const char* path, void* dst, size_t cap);
uint8_t* hos_zs_decode(const uint8_t* z, size_t zn, size_t* n, size_t limit);
}
namespace fs = std::filesystem;

TEST_CASE("hos_zs_keep writes only what changed") {
    TempDir tmp;
    const std::string out = tmp / "External.bfotf.zs";
    const auto old = fs::file_time_type::clock::now() - std::chrono::hours(24 * 365 * 20);
    auto write = [&](unsigned seed, size_t n, bool always = false) {
        std::vector<uint8_t> d(n + 1);
        for (size_t i = 0; i < n; i++) d[i] = (uint8_t)(i * seed + (i >> 9));
        CHECK((always ? hos_zs_write : hos_zs_keep)(out.c_str(), d.data(), n));
        const std::string z = read_file(out);
        size_t dn = 0;
        uint8_t* back = hos_zs_decode((const uint8_t*)z.data(), z.size(), &dn, n + 16);
        CHECK((back && dn == n && !memcmp(back, d.data(), n)));   // (the file decodes to the data)
        free(back);
        if (!always) CHECK(!fs::exists(out + ".new"));
    };
    auto aged = [&] { fs::last_write_time(out, old); };
    auto rewritten = [&] { return fs::last_write_time(out) != old; };
    write(7, 300000);   // (3 blocks of 128 KB, the last short)
    aged(), write(7, 300000);
    CHECK(!rewritten());
    write(7, 262144);   // (exactly 2 blocks, the same pattern shorter)
    CHECK(rewritten());
    aged(), write(11, 262144);
    CHECK(rewritten());
    aged(), write(11, 262144);
    CHECK(!rewritten());
    std::string raw = read_file(out);
    raw.back() ^= (char)0xff;   // (a byte of the data damaged since)
    write_file(out, raw.data(), raw.size());
    aged(), write(11, 262144);
    CHECK(rewritten());
    const std::string good = read_file(out);
    std::string bad = good;
    bad[10 + 3 + 131072] ^= 1;   // (the last block's header no longer says last)
    for (const std::string& b : {bad, good + std::string(1, '\0')}) {   // (and a byte after the last block)
        write_file(out, b.data(), b.size());
        aged(), write(11, 262144);
        CHECK(read_file(out) == good);
    }
    write_file(out + ".new", "stopped", 7);   // (a write stopped before its rename)
    aged(), write(11, 262144);
    CHECK(rewritten());
#ifndef _WIN32
    fs::remove(out);   // (a FIFO at the file: written over, not opened and waited on)
    REQUIRE(mkfifo(out.c_str(), 0600) == 0);
    write(11, 262144);
    CHECK(!fs::is_fifo(out));
    CHECK(read_file(out) == good);
#endif
    aged(), write(11, 0);
    CHECK(rewritten());
    aged(), write(11, 0);
    CHECK(!rewritten());
    write_file(out + ".new", "other writer", 12);
    aged(), write(11, 0, true);
    CHECK(rewritten());
    CHECK(read_file(out + ".new") == "other writer");
}

// host/zs.c hos_zs_head: the start of what a mod's .zs file holds, as much of it as asked for or as there is, and nothing
// written past it (the start of its textures is read so, never the 244 MB).
TEST_CASE("hos_zs_head reads the start of a file") {
    TempDir tmp;
    const std::string out = tmp / "Common.bntx.zs";
    std::vector<uint8_t> d(400000);
    for (size_t i = 0; i < d.size(); i++) d[i] = (uint8_t)(i * 7 + (i >> 9));
    REQUIRE(hos_zs_write(out.c_str(), d.data(), d.size()));
    std::vector<uint8_t> got(d.size() + 64);
    for (size_t cap : {(size_t)1, (size_t)131072, (size_t)200000, d.size(), d.size() + 32}) {
        std::fill(got.begin(), got.end(), (uint8_t)0xA5);
        const size_t want = std::min(cap, d.size());
        CHECK(hos_zs_head(out.c_str(), got.data(), cap) == want);
        CHECK(!memcmp(got.data(), d.data(), want));
        CHECK(std::all_of(got.begin() + (long)want, got.end(), [](uint8_t b) { return b == 0xA5; }));
    }
    CHECK(hos_zs_head(out.c_str(), got.data(), 0) == 0);
    CHECK(hos_zs_head((tmp / "none.zs").c_str(), got.data(), 16) == 0);
    write_file(out, "no zstd frame here, none", 24);
    CHECK(hos_zs_head(out.c_str(), got.data(), 16) == 0);
    write_file(out, "", 0);
    CHECK(hos_zs_head(out.c_str(), got.data(), 16) == 0);
}
