// gpu_writes.h: a page answers with the newest recording that writes it, from any thread, and a write never given back stays.
#include "check.h"
#include "gpu/vk/gpu_writes.h"
#include <thread>

static lsvk::GpuWrites w;   // (as vk_memory.cpp has it: too large for a stack)

TEST_CASE("a range answers with the newest write on its pages") {
    CHECK(w.newest(0x10000, 0x100000) == 0);
    w.note(0x12340, 0x10, 5);
    CHECK(w.newest(0x12000, 1) == 5);       // (its page)
    CHECK(w.newest(0x11fff, 1) == 0);
    CHECK(w.newest(0x13000, 0x1000) == 0);
    CHECK(w.newest(0x10000, 0x10000) == 5);
    w.note(0x12000, 4, 3);                  // (an older recording's, noted late)
    CHECK(w.newest(0x12000, 4) == 5);
    w.note(0x12ffe, 4, 9);                  // (across two pages)
    CHECK((w.newest(0x12000, 4) == 9 && w.newest(0x13000, 4) == 9));
    CHECK((w.newest(0x12000, 0) == 0));
}
TEST_CASE("a large range marks its regions and its ends") {
    w.note(0x4000'1000, 0x60'0000, 7);
    CHECK(w.newest(0x4000'0000, 0x1000) == 0);
    CHECK(w.newest(0x4000'1000, 1) == 7);
    CHECK(w.newest(0x4030'0000, 1) == 7);
    CHECK(w.newest(0x4060'0fff, 1) == 7);
    CHECK(w.newest(0x4060'1000, 0x1000) == 0);
}
TEST_CASE("a write guest memory never gets stays newest") {
    w.note(0x8000'0000, 0x20'0000, lsvk::GpuWrites::kNever);
    w.note(0x8000'0000, 0x20'0000, 11);
    CHECK(w.newest(0x8010'0000, 4) == lsvk::GpuWrites::kNever);
}
TEST_CASE("two threads' writes are both kept, in memory first written by both") {
    std::thread a([] { for (uint64_t i = 1; i <= 20000; i++) w.note(0x1'0000'0000 + (i % 64) * 0x1000, 1, i); });
    std::thread b([] { for (uint64_t i = 1; i <= 20000; i++) w.note(0x1'0000'0000 + (i % 64) * 0x1000, 1, i + 5); });
    a.join(), b.join();
    CHECK(w.newest(0x1'0000'0000, 64 * 0x1000) == 20005);
}
