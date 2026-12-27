// #1513: nvnCommandBufferReportValue writes {value, 0, timestamp} in replay order, beside NOP_REPORT_COUNTER.
#include "check.h"
#include "source_text.h"
#include "gpu/vk/vk_state.h"
#include <cstdint>
#include <cstring>
#include <string>
#include "cut/occ_payload.inc"

namespace {
using VkCommandBuffer = int;
uint8_t mem[32];
std::string events;
uint64_t owned_addr = 0;
size_t owned_size = 0;
void* occ_pool = nullptr;
int occ_next_calls = 0;
uint64_t occ_next_addr = 0;
void occ_slot_next(uint64_t addr) {
    occ_next_calls++;
    occ_next_addr = addr;
}
struct HostStub {
    uint64_t gpu_guest(uint64_t gpu) { return gpu; }
} host_stub;
HostStub* host = &host_stub;

uint64_t report_timestamp_ticks() { return 0x123456789abcdef0ull; }
bool dump_on() { return false; }
int dump_seq() { return 0; }
template <class... T> void logf(const char*, T...) {}
void glass_before_write(VkCommandBuffer, uint64_t addr, size_t size) {
    events += (addr == 0x1000 && size == 16) ? 'G' : '?';
}
void guest_cpu_write(uint64_t addr, const void* src, size_t size) {
    REQUIRE(addr == 0x1000);
    REQUIRE(size == 16);
    std::memcpy(mem, src, size);
    events += 'W';
}
void memory_cpu_owned(uint64_t addr, size_t size) {
    owned_addr = addr;
    owned_size = size;
    events += 'O';
}
}  // namespace

TEST_CASE("nvnCommandBufferReportValue is registered and handled in replay") {
    const std::string host_src = read_repo_file("host/nvn_native.c");
    CHECK(src_has(host_src, "{\"nvnCommandBufferReportValue\", n_nvnCommandBufferReportValue}"));
    const std::string replay_src = read_repo_file("gpu/vk/vk_replay.cpp");
    CHECK(src_has(replay_src, "case NOP_REPORT_VALUE: {"));
}

TEST_CASE("NOP_REPORT_VALUE writes {value, 0, timestamp} in order and leaves trailing bytes untouched") {
    std::memset(mem, 0xAA, sizeof mem);
    events.clear();
    owned_addr = 0;
    owned_size = 0;
    occ_pool = reinterpret_cast<void*>(1);
    occ_next_calls = 0;
    occ_next_addr = 0;
    VkCommandBuffer cmd = 1;
    const nvn_p_report_value r{0x1000, 0x80000007u, 0};
    const uint8_t* a = reinterpret_cast<const uint8_t*>(&r);
    const uint32_t avail = sizeof r;
    const struct { uint32_t op; } h{NOP_REPORT_VALUE};
    switch (h.op) {
#include "cut/report_value_case.inc"
    default: break;
    }
    CHECK(events == "GWO");
    uint64_t words[2]{};
    std::memcpy(words, mem, sizeof words);
    CHECK(words[0] == 0x80000007ull);
    CHECK(words[1] == 0x123456789abcdef0ull);
    CHECK(owned_addr == 0x1000);
    CHECK(owned_size == 16);
    CHECK(occ_next_calls == 1);
    CHECK(occ_next_addr == 0x1000);
    for (size_t i = 16; i < sizeof mem; i++) CHECK(mem[i] == 0xAA);
}
