// Write-back shadows given back under VRAM pressure are made again when room returns (vk_memory.cpp shadows_check_room,
// shadow_make; #2238: 48 of 352 MB never came back): only pools that had one, under the make lines, a few per check; a
// mirror-less pool or one that does not fit spends no try; a retired pool is never remade.
#include "check.h"
#include "src_rules.h"
#include "std_all.h"
#include <atomic>
#include "gpu/vk/vram_pressure.h"
#include "gpu/vk/compat/longshot_env.h"
constexpr uint64_t kPageShift = 12;
using VkBuffer = uint64_t;
struct VmaAllocationT {};
using VmaAllocation = VmaAllocationT*;
using VkDevice = uint64_t;
using VkBufferUsageFlags = uint32_t;
constexpr VkBuffer VK_NULL_HANDLE = 0;
constexpr uint32_t VK_BUFFER_USAGE_TRANSFER_DST_BIT = 1, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT = 2, VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT = 4;
constexpr int VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO = 0, VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU = 1;
struct VkBufferDeviceAddressInfo { int sType; VkBuffer buffer = 0; };
struct VkMemoryRequirements { uint64_t size = 0, alignment = 0; };
struct Pool {
    uint64_t lo = 0, hi = 0, last_value = 0;
    VkBuffer mirror = 0, shadow = 0;
    VmaAllocation shadow_alloc = nullptr;
    uint64_t shadow_address = 0;
    std::vector<uint64_t> shadow_known;
    bool shadow_wanted = false, shadow_sparse = false;
    VkMemoryRequirements shadow_req{};
    std::vector<VmaAllocation> shadow_blocks;
    uint64_t shadow_held = 0;
};
struct DeadShadow { VkBuffer buffer; VmaAllocation alloc; uint64_t value; std::vector<VmaAllocation> blocks; bool sparse = false; uint64_t binds = 0; };
std::deque<DeadShadow> dead_shadows;
uint64_t shadow_bytes = 0, mem_rec_value = 0, mem_completed = 0;
std::atomic<uint64_t> sparse_tl_value{0};
uint64_t sparse_tl_done_v = 0;
int sparse_tl_done_calls = 0;
uint64_t sparse_tl_done() { sparse_tl_done_calls++; return sparse_tl_done_v; }
std::map<uint64_t, Pool> imported;
struct Retired { Pool p; Pool& mapped() { return p; } };
std::deque<Retired> retired_pools;
bool shadow_sparse_on() { return false; }
bool create_sparse_buffer(uint64_t, VkBufferUsageFlags, VkBuffer&, VkMemoryRequirements&) { return false; }
int destroyed_sparse = 0, destroyed_whole = 0, freed_sparse_blocks = 0, destroy_order_ok = 0;
void destroy_sparse_buffer(VkBuffer) { destroyed_sparse++; }
void destroy_buffer(VkBuffer, VmaAllocation) { destroyed_whole++; }
void free_sparse_block(VmaAllocation a) { if (a) { if (destroyed_sparse > freed_sparse_blocks) destroy_order_ok++; freed_sparse_blocks++; } }
struct { VkDevice device = 7; struct { int deviceType = 0; } props; } dev;
bool vram_known = true;
uint64_t vram_used = 0, vram_allowed = 0, vram_block_free = 0;
bool vram_usage(uint64_t* used, uint64_t* budget, uint64_t* block_free = nullptr) {
    if (!vram_known) return false;
    *used = vram_used, *budget = vram_allowed;
    if (block_free) *block_free = vram_block_free;
    return true;
}
int makes = 0;
bool create_device_buffer(uint64_t, VkBufferUsageFlags, VkBuffer& buffer, VmaAllocation& allocation, bool = false) {
    static VmaAllocationT one;
    return buffer = (VkBuffer)++makes, allocation = &one, true;
}
uint64_t vkGetBufferDeviceAddress(VkDevice, const VkBufferDeviceAddressInfo* info) { return info->buffer; }
void logf(const char*, ...) {}
namespace lsvk {
struct FixtureSettings { int32_t writeback_shadow_mb = 0; };
const FixtureSettings& settings_start() { static const FixtureSettings s; return s; }
#include "cut/wb_shadow_remake.inc"
}
using lsvk::shadow_make;

const uint64_t MB = 1ull << 20;
static void vram(uint64_t used, uint64_t allowed, uint64_t block_free = 0) { vram_used = used, vram_allowed = allowed, vram_block_free = block_free; }
static void tick() { for (int i = 0; i < 120; i++) lsvk::shadows_check_room(); }   // (120 write-backs: one check)
static void reset(uint64_t used = 6000) {
    imported.clear(), retired_pools.clear(), dead_shadows.clear();
    shadow_bytes = 0, makes = 0, vram_known = true;
    mem_rec_value = 0, mem_completed = 0, sparse_tl_value = 0, sparse_tl_done_v = 0;
    sparse_tl_done_calls = 0;
    destroyed_sparse = 0, destroyed_whole = 0, freed_sparse_blocks = 0, destroy_order_ok = 0;
    vram(used * MB, 10000 * MB);
}
static Pool& pool(uint64_t lo, uint64_t mb, bool wanted) {
    Pool p;
    p.lo = lo, p.hi = lo + mb * MB, p.mirror = 1, p.shadow_wanted = wanted;
    return imported.emplace(lo, p).first->second;
}
static uint64_t at(int i) { return 0x10000000 + (uint64_t)i * 0x1000000; }

TEST_CASE("made again when room returns, as issue 2238's log went") {
    reset(9600);
    Pool& a = pool(0x10000000, 16, true);
    Pool& b = pool(0x20000000, 8, false);
    tick();
    CHECK((!a.shadow && !b.shadow && makes == 0));
    vram(6000 * MB, 10000 * MB);
    tick();
    CHECK((a.shadow && shadow_bytes == 16 * MB && makes == 1 && !b.shadow));
    tick();
    CHECK((makes == 1 && shadow_bytes == 16 * MB));
    reset();
    Pool& c = pool(0x10000000, 16, true);
    CHECK(shadow_make(c));
    vram(9600 * MB, 10000 * MB);
    tick();
    CHECK((!c.shadow && shadow_bytes == 0 && dead_shadows.size() == 1 && c.shadow_wanted));
    vram(6000 * MB, 10000 * MB);
    tick();
    CHECK((c.shadow && shadow_bytes == 16 * MB && makes == 2));
}

TEST_CASE("a few per check; retired, mirror-less and too-big pools") {
    reset();
    for (int i = 0; i < 10; i++) pool(at(i), 4, true);
    tick();
    CHECK((makes == 8 && shadow_bytes == 32 * MB));
    tick();
    CHECK((makes == 10 && shadow_bytes == 40 * MB));
    reset();
    retired_pools.push_back(Retired{});
    Pool& r = retired_pools.back().p;
    r.lo = 0x30000000, r.hi = r.lo + 8 * MB, r.mirror = 1, r.shadow_wanted = true;
    CHECK(shadow_make(r));
    vram(9600 * MB, 10000 * MB);
    tick();
    CHECK((!r.shadow && shadow_bytes == 0));
    vram(6000 * MB, 10000 * MB);
    tick();
    CHECK((!r.shadow && makes == 1));
    reset();
    for (int i = 0; i < 9; i++) pool(at(i), 4, true).mirror = 0;
    Pool& h = pool(0x20000000, 16, true);
    tick();
    CHECK((makes == 1 && h.shadow && shadow_bytes == 16 * MB));
    reset(8900);   // (100 MB to the make line: 200 MB shadows do not fit)
    for (int i = 0; i < 9; i++) pool(at(i), 200, true);
    Pool& small = pool(0x20000000, 16, true);
    tick();
    CHECK((small.shadow && shadow_bytes == 16 * MB && makes == 1));
}

TEST_CASE("the make lines: 90% really allocated, 97% of the count; VRAM unknown") {
    reset(9100);
    Pool& m = pool(0x10000000, 16, true);
    tick();
    CHECK((!m.shadow && makes == 0));
    vram(8900 * MB, 10000 * MB);
    tick();
    CHECK((m.shadow && makes == 1));
    reset();
    vram(9800 * MB, 10000 * MB, 1000 * MB);
    Pool& k = pool(0x10000000, 16, true);
    tick();
    CHECK((!k.shadow && makes == 0));
    vram(9680 * MB, 10000 * MB, 1000 * MB);
    tick();
    CHECK((k.shadow && makes == 1));
    reset();
    Pool& d = pool(0x10000000, 16, true);
    vram_known = false;
    tick();
    CHECK((!d.shadow && makes == 0));
}

TEST_CASE("a write-back worth a shadow marks its pool, and the check asks for it") {
    const std::string mem = read_repo_file("gpu/vk/vk_memory.cpp");
    CHECK(src_has(mem, "bool shadow_wanted = false;"));
    const size_t a = src_at(mem, "run_bytes >= (256u << 10)");
    CHECK(src_has(mem.substr(a, 400), "p->shadow_wanted = true;"));
    src_has_all(src_block(mem, "void shadows_check_room() {"), {"p.shadow_wanted", "!p.mirror", "shadow_make(p)", "tries++ == 8"});
}

TEST_CASE("a freed sparse shadow waits for sparse_tl_done before reaping") {
    static VmaAllocationT blk;
    // Sparse shadow with in-flight bind waits until sparse_tl_done >= binds, destroying buffer before freeing blocks.
    reset();
    Pool& p = pool(0x10000000, 16, true);
    p.shadow = 42, p.shadow_sparse = true, p.shadow_held = 1 * MB, shadow_bytes = 1 * MB;
    p.shadow_blocks.push_back(&blk);
    mem_rec_value = 10, mem_completed = 10;
    sparse_tl_value = 5, sparse_tl_done_v = 4;
    lsvk::shadow_free(p);
    CHECK(dead_shadows.size() == 1);
    lsvk::shadows_reap();
    CHECK((dead_shadows.size() == 1 && destroyed_sparse == 0 && freed_sparse_blocks == 0 && sparse_tl_done_calls == 1));
    sparse_tl_done_v = 5;
    lsvk::shadows_reap();
    CHECK((dead_shadows.empty() && destroyed_sparse == 1 && freed_sparse_blocks == 1 && destroy_order_ok == 1 &&
           destroyed_whole == 0 && sparse_tl_done_calls == 2));

    // Whole (non-sparse) shadow reaps immediately without consulting sparse_tl_done even when a bind is in flight.
    reset();
    Pool& w = pool(0x20000000, 16, true);
    w.shadow = 43, w.shadow_sparse = false, w.shadow_held = 16 * MB, shadow_bytes = 16 * MB;
    mem_rec_value = 10, mem_completed = 10;
    sparse_tl_value = 5, sparse_tl_done_v = 4;
    lsvk::shadow_free(w);
    lsvk::shadows_reap();
    CHECK((dead_shadows.empty() && destroyed_whole == 1 && destroyed_sparse == 0 && sparse_tl_done_calls == 0));

    // Sparse shadow with binds == 0 (sparse_tl null / no prior binds) reaps immediately without calling sparse_tl_done.
    reset();
    Pool& z = pool(0x30000000, 16, true);
    z.shadow = 44, z.shadow_sparse = true, z.shadow_held = 1 * MB, shadow_bytes = 1 * MB;
    mem_rec_value = 10, mem_completed = 10;
    sparse_tl_value = 0, sparse_tl_done_v = 0;
    lsvk::shadow_free(z);
    lsvk::shadows_reap();
    CHECK((dead_shadows.empty() && destroyed_sparse == 1 && freed_sparse_blocks == 0 && sparse_tl_done_calls == 0));

    // Sparse shadow whose submission has not completed waits even when sparse_tl_done >= binds.
    reset();
    Pool& u = pool(0x40000000, 16, true);
    u.shadow = 45, u.shadow_sparse = true, u.shadow_held = 1 * MB, shadow_bytes = 1 * MB;
    mem_rec_value = 11, mem_completed = 10;
    sparse_tl_value = 5, sparse_tl_done_v = 5;
    lsvk::shadow_free(u);
    lsvk::shadows_reap();
    CHECK((dead_shadows.size() == 1 && destroyed_sparse == 0 && sparse_tl_done_calls == 0));
    mem_completed = 11;
    lsvk::shadows_reap();
    CHECK((dead_shadows.empty() && destroyed_sparse == 1 && sparse_tl_done_calls == 1));

    // Two queued sparse shadows drain partially on a single lazy sparse_tl_done read.
    reset();
    Pool& a = pool(0x50000000, 16, true);
    Pool& b = pool(0x60000000, 16, true);
    a.shadow = 46, a.shadow_sparse = true, a.shadow_blocks.push_back(&blk);
    b.shadow = 47, b.shadow_sparse = true, b.shadow_blocks.push_back(&blk);
    mem_rec_value = 10, mem_completed = 10;
    sparse_tl_value = 5;
    lsvk::shadow_free(a);
    sparse_tl_value = 7;
    lsvk::shadow_free(b);
    sparse_tl_done_v = 5;
    lsvk::shadows_reap();
    CHECK((dead_shadows.size() == 1 && dead_shadows.front().buffer == 47 && destroyed_sparse == 1 &&
           freed_sparse_blocks == 1 && sparse_tl_done_calls == 1));
    sparse_tl_done_v = 7;
    lsvk::shadows_reap();
    CHECK((dead_shadows.empty() && destroyed_sparse == 2 && freed_sparse_blocks == 2 && sparse_tl_done_calls == 2));
}
