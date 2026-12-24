// What a device fault's address is in (gpu/vk/fault_place.h): a live range, one gone and when, or the ranges on either side of a
// hole; and that every buffer with an address is told of. Issues 4021 and 2722 ended with "read invalid at <address>" and nothing
// in the log to say what was there.
#include "check.h"
#include "gpu/vk/fault_place.h"
#include "src_rules.h"
#include "std_all.h"
using mkwvk::fault_place::Ledger;
using mkwvk::fault_place::Range;
static bool any(const std::vector<std::string>& lines, const char* s) {
    return std::any_of(lines.begin(), lines.end(), [&](const std::string& l) { return l.find(s) != std::string::npos; });
}

TEST_CASE("nothing told of, nothing said") {   // (the driver's ledger without RX_VK_LOG_ADDR)
    CHECK(Ledger("things", 8).place(0x645653000, 0x1000, 0).empty());
}

TEST_CASE("a fault in a live range names it, how far in, and what it is for") {
    Ledger l("things", 8);
    l.made({1, 0}, {0x426d00000, 0x427100000, "the mirror for game memory", 0x7fd7c00000, 1000});
    const auto r = l.place(0x426d7f000, 0x1000, 3500);
    REQUIRE(r.size() == 1);
    CHECK(r[0] == "in the mirror for game memory 0x7fd7c00000 at 0x426d00000..0x427100000 (the address is 0x7f000 past its start), there for 2.500 s");
}

TEST_CASE("a fault in a range that went says when, the newest first, and names the live one there since") {
    Ledger l("things", 8);
    l.made({1, 0}, {0x10000, 0x20000, "an import", 0, 0});
    l.gone({1, 0}, 9000);
    l.made({1, 0}, {0x10000, 0x20000, "a shadow", 0, 9100});   // (the handle and the addresses taken again)
    l.gone({1, 0}, 9200);
    auto r = l.place(0x18000, 0x1000, 9400);
    REQUIRE(r.size() == 3);
    CHECK(any({r[0]}, "was in a shadow at 0x10000..0x20000"));
    CHECK(any({r[0]}, "gone 0.200 s before this report"));
    CHECK(any({r[1]}, "was in an import"));
    CHECK(r[2] == "in none of the 0 things");
    l.made({1, 0}, {0x10000, 0x20000, "a buffer in VRAM", 0, 9300});
    r = l.place(0x18000, 0x1000, 9400);
    REQUIRE(r.size() == 3);
    CHECK(any({r[0]}, "in a buffer in VRAM"));
    CHECK(!any(r, "in none of"));
}

TEST_CASE("a fault in nothing says so, with the live ranges either side of it") {
    Ledger l("things", 8);
    l.made({1, 0}, {0x1000, 0x2000, "far below", 0, 0});
    l.made({2, 0}, {0x4000, 0x5000, "below", 0, 0});
    l.made({3, 0}, {0x9000, 0xa000, "above", 0, 0});
    l.made({4, 0}, {0x20000, 0x21000, "far above", 0, 0});
    const auto r = l.place(0x7000, 0x1000, 0);
    REQUIRE(r.size() == 3);
    CHECK(r[0] == "in none of the 4 things");
    CHECK(r[1] == "the one before it: below at 0x4000..0x5000 (the address is 0x3000 past its start)");
    CHECK(r[2] == "the one after it: above at 0x9000..0xa000 (the address is 0x2000 before its start)");
}

TEST_CASE("a range's first and last bytes are in it, the next is not; the report's precision reaches a part of it") {
    Ledger l("things", 8);
    l.made({1, 0}, {0x4000, 0x6000, "b", 0, 0});
    CHECK(any(l.place(0x4000, 0x1000, 0), "in b"));
    CHECK(any(l.place(0x5fff, 0, 0), "in b"));
    CHECK(any(l.place(0x6000, 0x1000, 0), "in none of"));
    CHECK(any(l.place(0x3fff, 0, 0), "in none of"));
    CHECK(any(l.place(0x1000, 0x8000, 0), "in b"));
    CHECK(any(l.place(0x3fff, 0xfff, 0), "in none of"));   // (not a power of two: the address as it is)
}

TEST_CASE("the ranges gone are kept to a number, and what cannot be placed is left out") {
    Ledger l("things", 8);
    l.gone({77, 0}, 0);                                       // (never told of)
    l.made({5, 0}, {0, 0x1000, "no address", 0, 0});
    l.made({6, 0}, {~0ull - 0xfff, 0x1000, "past the end", 0, 0});
    CHECK(l.place(0x10, 0, 0).empty());
    for (uint64_t i = 1; i <= 9; i++) l.made({i, 0}, {i << 16, (i << 16) + 0x1000, "b", 0, 0}), l.gone({i, 0}, 0);
    CHECK(!any(l.place(1 << 16, 0x1000, 0), "was in"));
    CHECK(any(l.place(2 << 16, 0x1000, 0), "was in"));
}

TEST_CASE("the driver's word: an object and its memory at one base, an unbind of a range not told of, and lines that say how many more") {
    Ledger l("things", 8);
    l.made({7, 0x10000}, {0x10000, 0x20000, "memory", 7, 0});
    l.made({8, 0x10000}, {0x10000, 0x20000, "image", 8, 0});
    auto r = l.place(0x11000, 0x1000, 0);
    REQUIRE(r.size() == 2);
    CHECK(any(r, "in memory 0x7 at"));
    CHECK(any(r, "in image 0x8 at"));
    const Range unseen{0x50000, 0x60000, "image", 9, 100};
    l.gone({9, 0x50000}, 100, &unseen);
    CHECK(any(l.place(0x51000, 0x1000, 200), "was in image 0x9 at 0x50000..0x60000"));
    for (uint64_t i = 20; i < 24; i++) l.made({i, 0x10000}, {0x10000, 0x20000, "buffer", i, 0});
    r = l.place(0x11000, 0x1000, 0);
    CHECK(r.size() == mkwvk::fault_place::kSaid + 1);
    CHECK(any(r, "in 2 more"));
}

TEST_CASE("the report's lines: the renderer's buffers, then the driver's word once it gave any") {
    using namespace mkwvk::fault_place;
    buffer_made(3, 0x70000, 0x1000, "a buffer in VRAM");
    auto r = lines(0x70000, 0x1000);
    REQUIRE(r.size() == 1);
    CHECK(any(r, "in a buffer in VRAM at 0x70000..0x71000"));
    driver().made({4, 0x70000}, {0x70000, 0x80000, "memory", 4, now_ms()});
    r = lines(0x70000, 0x1000);
    REQUIRE(r.size() == 2);
    CHECK(any({r[1]}, "by the driver's reports, in memory 0x4 at"));
    buffer_gone(3);
    CHECK(any(lines(0x70000, 0x1000), "was in a buffer in VRAM"));
}

TEST_CASE("each way a buffer with an address is made and destroyed tells the ledger, and a loss with AMD's markers on reads the fault") {
    const std::string vma = read_repo_file("gpu/vk/vk_vma.cpp"), memory = read_repo_file("gpu/vk/vk_memory.cpp");
    for (const char* f : {"bool create_buffer(uint64_t size, VkBufferUsageFlags usage", "bool create_buffer_cached(", "bool cap_arena_buffer(",
                          "bool create_device_buffer(", "bool create_sparse_buffer("}) {
        CAPTURE(f);
        CHECK(src_count(src_block(vma, f), "buffer_addressed(buffer, size, usage, ") == 1);
    }
    // (before the buffer goes: another thread may be given its handle right after)
    src_in_order(src_block(vma, "void destroy_buffer("), {"fault_place::buffer_gone(", "vmaDestroyBuffer("});
    src_in_order(src_block(vma, "void destroy_sparse_buffer("), {"fault_place::buffer_gone(", "vkDestroyBuffer("});
    src_in_order(src_block(memory, "void destroy_import_buffer("), {"fault_place::buffer_gone(", "vkDestroyBuffer("});
    CHECK(src_count(memory, "fault_place::buffer_made((uint64_t)p.buffer, p.address, hi - lo, ") == 3);   // (the pointer's, the dma-buf's, the Mac's)
    CHECK(src_count(memory, "fault_place::buffer_made((uint64_t)p->mirror, ma, n, ") == 1);
    CHECK(src_has(src_block(read_repo_file("gpu/vk/vk_draw.cpp"), "void checkpoints_report() {"),
                  "if (!dev.checkpoints || env_on(\"RX_VK_FAULT_INFO\")) device_fault_report();"));
}
