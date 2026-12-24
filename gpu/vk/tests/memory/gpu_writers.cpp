// Which programs could write a guest address, for the crash report (gpu/vk/gpu_writers.h; issues 3405 and 3659: game objects
// overwritten with floats on an Arc A750, and nothing in the log said by which program). The first cases run the table alone; the
// last checks the wiring: the draw path notes its written storage ranges, and the crash handler asks by the export's name.
#include "check.h"
#include "src_rules.h"
#include "gpu/vk/gpu_writers.h"

#include <cstdint>
#include <memory>

using gpu_writers::Table;
using gpu_writers::Writer;

TEST_CASE("the writers that reach a range come back, the last bound first") {
    const auto t = std::make_unique<Table>();
    Writer w[4];
    CHECK(t->find(0, ~0ull, w, 4) == 0);
    t->note(0x1000, 0x2000, 1, 10, false);
    t->note(0x1800, 0x3000, 2, 12, true);
    t->note(0x3000, 0x4000, 3, 11, false);   // (past the range asked for)
    REQUIRE(t->find(0x1f00, 0x3000, w, 4) == 2);
    CHECK(w[0].program == 2);
    CHECK(w[0].guessed == 1);
    CHECK(w[1].program == 1);
    CHECK(w[1].lo == 0x1000);
    CHECK(w[1].hi == 0x2000);
    CHECK(w[1].guessed == 0);
    CHECK(t->newest_frame() == 12);
    CHECK(t->find(0x2000, 0x3000, w, 4) == 1);   // (the end is not in it)
    CHECK(t->find(0x800, 0x1000, w, 4) == 0);
    CHECK(t->find(0x1000, 0x1000, w, 4) == 0);
}

TEST_CASE("a range bound again is one entry, with its farthest end, its count and its newest frame") {
    const auto t = std::make_unique<Table>();
    Writer w[4];
    t->note(0x1000, 0x5000, 7, 1, true);
    t->note(0x1000, 0x2000, 7, 2, false);
    t->note(0x1000, 0x1000, 7, 3, false);   // (empty: not noted)
    REQUIRE(t->find(0x4000, 0x4010, w, 4) == 1);
    CHECK(w[0].hi == 0x5000);
    CHECK(w[0].guessed == 1);   // (the farthest end was)
    CHECK(w[0].count == 2);
    CHECK(w[0].frame == 2);
    CHECK(t->newest_frame() == 2);
}

TEST_CASE("no more than asked for, and those the newest") {
    const auto t = std::make_unique<Table>();
    Writer w[3];
    for (uint64_t p = 1; p <= 6; p++) t->note(0x1000 * p, 0x100000, p, p == 3 ? 100 : p, false);
    REQUIRE(t->find(0xf0000, 0xf0010, w, 3) == 3);
    CHECK(w[0].program == 3);
    CHECK(w[1].program == 6);
    CHECK(w[2].program == 5);
    CHECK(t->find(0xf0000, 0xf0010, w, 0) == 0);
}

TEST_CASE("a full table keeps what is still bound and drops what is not") {
    const auto t = std::make_unique<Table>();
    Writer w[1];
    for (uint64_t i = 1; i <= 20000; i++) {
        t->note(0x10, 0x20, 42, i, false);   // (bound every frame)
        t->note(0x100000 + i * 0x100, 0x100000 + i * 0x100 + 0x10, 7, i, false);
    }
    REQUIRE(t->find(0x10, 0x20, w, 1) == 1);
    CHECK(w[0].program == 42);
    CHECK(w[0].count == 20000);
    CHECK(t->find(0x100000 + 20000 * 0x100, 0x100000 + 20000 * 0x100 + 0x10, w, 1) == 1);   // (the newest)
    CHECK(t->find(0x100100, 0x100110, w, 1) == 0);                                            // (the first, long gone)
}

TEST_CASE("the draw path notes them and the crash report asks") {
    const std::string draw = read_repo_file("gpu/vk/vk_draw.cpp");
    CHECK(src_has(draw, "gpu_writers::table.note(guest, guest + n, p.key, texture_frame_no(), bare || n == wide_n);"));
    CHECK(src_has(draw, "gpu_writers::table.note(guest, guest + pc.size, p.key, texture_frame_no(), bare || n == wide_n);"));
    CHECK(src_has(read_repo_file("gpu/vk/vk_main.cpp"), "int mkwvk_gpu_writers(uint64_t lo, uint64_t hi, MkwVkGpuWriter* out, int max) {"));
    CHECK(src_has(read_repo_file("host/rx_backend.c"), "GetProcAddress(m, \"mkwvk_gpu_writers\")"));
    const std::string report = src_block(read_repo_file("host/mkw_glue.c"), "static LONG WINAPI report_crash(");
    CHECK(src_has(report, "hos_log_gpu_writers(name, base, base + 0x120);"));
    CHECK(src_has(report, "crash_host_pointers(names, regs, asked);"));
    // (the crashed thread may hold the table's lock: the reader takes none)
    const std::string find = src_block(read_repo_file("gpu/vk/gpu_writers.h"), "int find(uint64_t lo, uint64_t hi, Writer* out, int max) const {");
    CHECK(!src_has(find, "lock"));
}
