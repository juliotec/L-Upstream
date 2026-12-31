// (longshot) The Direct3D 12 back end's draws and dispatches (docs/d3d12.md, section 4). M2: a draw takes the bound program's
// variant (d3d_shader.cpp), a pipeline for it and the fixed-function state (d3d_pipeline.cpp), and copies of what it reads:
//
//  - Root signature, one for graphics and one for compute: Eden's push block as root constants (b0, space 30), Mesa's runtime data
//    (b0, space 31), then per stage four descriptor tables, one per register class, each from register 0 of the class's space
//    (kClassSpace) and unbounded (tier 3).
//  - Descriptors: per draw and stage, the CBVs, SRVs and UAVs its registers take, in a shader-visible ring; the samplers in
//    tables of their own, shared by every draw that has the same ones.
//  - Constant buffers, vertex and index buffers: copies in an upload ring, made at the replay (uniform buffers through the
//    updates the stream has not written to memory yet: d3d_memory.cpp ub_read). The pools opened in place come later.
//  - Textures: views of the render target or the uploaded texture d3d_texture.cpp gives for the handle (texture_srv); images:
//    views of the render target at their address (texture_uav). Storage buffers: raw UAVs of the game's memory pools opened in
//    place (d3d_memory.cpp inplace_buffer), else of snapshots of the guest memory they name, in a ring in the GPU upload heap
//    (storage_view). Texel buffers: null views for now.
//  - A compute pass that does not run here and writes an image larger than what it samples (the movie's upscale network): a
//    linear upscale in its place (upscale_stub, as the Vulkan back end's).
//  - ASTC textures: decoded on the GPU by the Vulkan back end's decoder (astc_decode, for d3d_texture.cpp's upload_astc).
//  - Mesh draws: Eden's compute fallback (mesh_one): the task and mesh stages as compute dispatches that write records, drawn by a
//    vertex stage made for them.
//
// Everything a draw takes from the rings it takes before it records anything: taking may send the open list to the GPU.
#include "shader_recompiler/backend/spirv/emit_spirv.h"   // (the push block's layout)

#include "d3d_shader.h"

#include "d3d_draw.h"
#include "d3d_recorder.h"
#include "d3d_pipeline.h"
#include "d3d_actor.h"      // (the characters' motion)
#include "d3d_temporal.h"
#include "d3d_options.h"    // (options_texture_bias)

#include "spirv_to_dxil.h"   // (the runtime data's layout)

#include "../vk/shaders/movie_upscale_comp_spv.h"   // (upscale_stub's shaders, the Vulkan back end's)
#include "../vk/shaders/taau_upscale_comp_spv.h"
#include "../vk/host_shaders/astc_decoder_no_tables_comp_spv.h"   // (astc_decode's: the Vulkan back end's decoder with no constant arrays)
#include "../vk/host_shaders/astc_texels_no_tables_comp_spv.h"    // (astc_decode_bc's: the decoder built to write its texels into a buffer)
#include "../vk/host_shaders/bc3_texels_pitched_comp_spv.h"   // (astc_decode_bc's: the Vulkan back end's BC3 encoder, rows pitched)
#include "../vk/wb_learn.h"                        // (the large ranges the CPU does not touch: RX_D3D12_BACK_LEAVE)
#include "../vk/shaders/args_copy_comp_spv.h"           // (args_copy_ready's)
#include "../vk/shaders/back_diff_comp_spv.h"           // (back_diffs')
#include "../vk/shaders/mesh_counts_comp_spv.h"         // (mesh_counts_ready's)
#include "../vk/page_table_census.h"   // (the page table's windows, as the shaders read it)
#include "../vk/upscale_route.h"       // (upscale_drawn: the FPS counter's footer)
#include "../vk/vram_compact.h"        // (GLOBAL_MIN_GRAPHICS_REQ: mesh_batch_default's line)

#include <algorithm>
#include <array>
#include <immintrin.h>   // (_mm_sfence: page_view)
#include <cmath>
#include <condition_variable>
#include <cstdarg>
#include <cstring>
#include <deque>
#include <map>
#include <set>
#include <type_traits>
#include <unordered_map>
#include <unordered_set>
#include <chrono>
#include <memory>
#include <mutex>
#include <thread>

namespace d3d {

std::atomic<int> memos_now{127};   // (RX_D3D12_MEMOS: list_switches)

namespace {

constexpr uint32_t kRuntimeWords = 12;            // (dxil_spirv_vertex_runtime_data: 36 bytes; the compute one: 28)
constexpr uint64_t kUploadBytes = 256ull << 20;   // the upload ring
constexpr uint32_t kViews = 500000;               // shader-visible CBV / SRV / UAV descriptors
constexpr uint32_t kSamplers = 2048;              // (the most a shader-visible sampler heap holds)
constexpr uint32_t kSamplerHeaps = 4;             // (sampler heaps the tables go round: sampler_table)
constexpr uint64_t kMaxCopy = 64ull << 20;        // (a vertex or index buffer's copy, at most)
constexpr uint64_t kStorageBytes = 64ull << 20;   // the storage ring: storage buffers' snapshots, in the GPU upload heap
constexpr uint64_t kStorageCap = 1ull << 20;      // (a storage buffer's snapshot, at most)
constexpr uint64_t kBounceBytes = 256ull << 20;   // the bounce ring, in VRAM: storage buffers a dispatch's atomics write
constexpr uint64_t kHomesBelow = 1ull << 40;      // (a home's range: below NVN's virtual pools, whose pages move)
// (the save bounces ~43 MB a frame: in 32 MB the replay waited for the GPU twice a frame, ~20 ms, CPU and GPU in turn)
// (storage_bare) a bare pointer's binding: to its pool's end, at most 1 MB when written, else as far as a raw view reaches (2^27
// words) for a table's entry and 8 MB for a pointer argument, as the Vulkan back end binds them
constexpr uint64_t kBareWritten = 1ull << 20, kBareArgRead = 8ull << 20, kBareTableRead = (1ull << 29) - (64ull << 10);
constexpr uint64_t kNone = ~0ull;
constexpr UINT kTables = 4;                       // per stage: CBV, SRV, UAV, sampler (the root parameters from 2)
// (view heap slot 0: a null raw UAV. Mesa lowers a SPIR-V pointer to ResourceDescriptorHeap[address >> 32] read at its low 32
// bits. Slots 1 and 2: the mesh draws' records and payload buffers, which their stages reach through pointers too. Slot 3: guest
// memory's page table, whose pointer the push block holds: Eden's shaders follow a pointer no bound buffer holds through it. From
// slot 4, the views its entries point into, of the pools opened in place (page_view). After them, RX_D3D12_BLOCKS's counts,
// a mesh batch's: each slot's records, then the batch's payloads (RX_D3D12_MESH_BATCH, mesh_batch_emit), and the page table's
// twin over the VRAM mirrors with the mirrors' views its entries point into, one a pool view of a pool with a mirror
constexpr uint64_t kRecordsView = 1, kPayloadView = 2, kPagesView = 3, kPoolViews = 4, kPoolViewsMax = 8192;
constexpr uint64_t kBlocksView = kPoolViews + kPoolViewsMax, kProbeView = kBlocksView + 1;
constexpr uint64_t kBatchViews = kProbeView + 1, kBatchSlots = 16;
constexpr uint64_t kMirrorPagesView = kBatchViews + kBatchSlots + 1, kMirrorViews = kMirrorPagesView + 1, kMirrorViewsMax = 4096;
constexpr uint64_t kReservedViews = kMirrorViews + kMirrorViewsMax;
constexpr uint64_t kBlocksMax = 65536;   // (RX_D3D12_BLOCKS: the blocks counted, a word each, and the wave widths: kBlocksCounted)

// (8 bytes at a time, each mixed in with MurmurHash3's two multiplies: the keys of the pipelines and the sampler tables, which
// live in memory only. A byte at a time, with a multiply after each, they took 8.9 % of the replay threads' time on the CPU
// standing still in Castle Town's market: a table of 27 samplers 1071 ns, where this takes 188; gpu/d3d12/tests/test_d3d12_draw_hash.py)
uint64_t hash_bytes(const void* p, size_t n, uint64_t h = 0xcbf29ce484222325ull) {
    const uint8_t* b = (const uint8_t*)p;
    const auto mix = [&h](uint64_t k) {
        k *= 0x87c37b91114253d5ull;
        k = k << 31 | k >> 33;
        k *= 0x4cf5ad432745937full;
        h ^= k;
        h = (h << 27 | h >> 37) * 5 + 0x52dce729;
    };
    for (; n >= 8; b += 8, n -= 8) {
        uint64_t k;
        std::memcpy(&k, b, 8);
        mix(k);
    }
    if (n) {   // (the last bytes, their count in the top byte: keys of 1 to 7 zero bytes differ)
        uint64_t k = 0;
        std::memcpy(&k, b, n);
        mix(k ^ (uint64_t)n << 56);
    }
    return h;
}
template <class T>
uint64_t hash_of(const T& v, uint64_t h) {
    return hash_bytes(&v, sizeof v, h);
}

// ---------------------------------------------------------------- rings

/// Space taken in order, and given back once the GPU passed the work that took it. Offsets are virtual (they wrap at size)
struct Ring {
    uint64_t size = 0;
    uint64_t head = 0, tail = 0;
    std::deque<std::pair<uint64_t, uint64_t>> marks;   // (head at a flush, the timeline value that frees what is before it)
    // (rings_line's window: units handed out, waits for the GPU to free some and their time, the open list sent to free some)
    int64_t taken = 0, waits = 0, wait_ns = 0, sends = 0;

    /// n units aligned to align (a block never wraps): its offset in the ring, or kNone
    uint64_t alloc(uint64_t n, uint64_t align) {
        if (!n || n > size) return kNone;
        for (;;) {
            if (dev.lost) return kNone;
            uint64_t at = (head + align - 1) / align * align;
            if (at % size + n > size) at = (at / size + 1) * size;
            if (at + n - tail <= size) {
                head = at + n;
                taken += (int64_t)n;
                return at % size;
            }
            const uint64_t done = dev.fence->GetCompletedValue();
            bool freed = false;
            while (!marks.empty() && marks.front().second <= done) {
                tail = marks.front().first;
                marks.pop_front();
                freed = true;
            }
            if (freed) continue;
            if (!marks.empty()) {   // (the oldest work that holds it)
                const int64_t t0 = work_clock();
                gpu_wait(marks.front().second, true);
                const int64_t ns = work_clock() - t0;
                work_add(kWorkRingWait, ns);
                waits++, wait_ns += ns;
                continue;
            }
            // (all of it the open list's: the list goes to the GPU, and then it is waited for)
            sends++;
            cmd_flush();
            if (marks.empty()) return kNone;
        }
    }
    void flushed(uint64_t value) {
        if (marks.empty() || marks.back().first != head) marks.push_back({head, value});
    }
};

Ring upload, views, storage, bounce;
Ring upload_vram;   // (RX_D3D12_UPLOAD_VRAM's: made when the switch is on or HOS_AB names it, with a GPU upload heap)
Ref<ID3D12Resource> upload_buf;
Ref<ID3D12Resource> upload_vram_buf;   // (GPU upload heap: VRAM the CPU writes through resizable BAR)
Ref<ID3D12Resource> storage_buf;   // (GPU upload heap: the CPU writes it, the shaders read it through raw UAVs)
Ref<ID3D12Resource> bounce_buf;    // (a DEFAULT heap: copies from the pools and back, raw UAVs; storage_view)
Ref<ID3D12Resource> home_buf;      // (a DEFAULT heap: the bounce's homes, HomeSet)
Ref<ID3D12Resource> shadow_buf;    // (a DEFAULT heap as large: each home as its pool has it, at the same offset; back_diffs)
uint64_t homes_bytes();            // (RX_D3D12_BOUNCE_HOMES, with the homes)
void homes_made(uint64_t bytes);
Ref<ID3D12Resource> pages_buf;     // (guest memory's page table, in the GPU upload heap: the CPU writes its entries)
uint64_t* pages_cpu = nullptr;
uint64_t pool_views_used = 0;      // (made, of kPoolViewsMax: page_view)
// The page table's twin, in the GPU upload heap: a page's entry is the page table's, but into its pool's
// VRAM mirror where the pool has one and no GPU work wrote the page (mirror_pages_range). With it, each pool view's buffer and
// range (page_view) with its mirror's view, when there is one. A draw's push block points at the twin while its list reads
// the mirrors (push_block)
Ref<ID3D12Resource> mirror_pages_buf;
uint64_t* mirror_pages_cpu = nullptr;
// (the page table's entries as the CPU wrote them, beside the table, which is in the GPU upload heap: write-combined, slow to read
// back. The twin's are made from them, and a pool closing finds its own in them: d3d_memory.cpp pages_unmap)
std::vector<uint64_t> pages_shadow;
struct PoolView {
    ID3D12Resource* buf = nullptr;
    uint64_t offset = 0, bytes = 0;
    uint64_t mirror = 0;   // (the view slot of the same bytes of the pool's mirror; 0: none)
    // (not 0: the twin keeps the pool until the GPU passed this value, the list open when the mirror's view was written. A
    // list that began before may hold the slot's old view in a GPU cache line it read for a neighbour: mirror_pages_due)
    uint64_t mirror_at = 0;
};
std::vector<PoolView> pool_views;   // (by slot - kPoolViews)
// (the pool views given back as their pools closed, page_view_free: taken again once all kPoolViewsMax were made and the GPU passed
// the list open when their null view was written, as a list in flight may hold a slot's old view in a GPU cache line it read for a
// neighbour, mirror_pages_due)
std::vector<uint64_t> pool_views_free;
std::vector<std::pair<uint64_t, uint64_t>> pool_views_cooling;   // (the open list's value then, the slot)
// (mirrors made whose views the twin takes once the GPU passed `at`: their guest ranges, mirror_pages_due)
struct TwinDue {
    uint64_t at, lo, hi;
};
std::vector<TwinDue> mirror_twin_due;
uint64_t twin_gen = 1;   // (replay_mu) moved on as the twin's entries are written (twin_mirrored)
std::vector<uint64_t> mirror_views_free;   // (slots from kMirrorViews no entry points into)
std::vector<std::pair<uint64_t, uint64_t>> mirror_views_dying;   // (a slot given up, free once the GPU passed this timeline value)
uint64_t mirror_views_made = 0;   // (of kMirrorViewsMax)
// (RX_D3D12_BLOCKS: the counts the patched shader adds to, at view slot kBlocksView; and their copies before and after the draw
// log's frame's first dispatch of the program, which draw_log_after reads once the GPU ran it)
Ref<ID3D12Resource> blocks_buf, blocks_seen;
const uint32_t* blocks_seen_map = nullptr;
// (RX_D3D12_PROBE: the values the patched shader stores, at view slot kProbeView; filled with kProbeUnset from probe_fill before
// that dispatch, copied to probe_seen after it)
Ref<ID3D12Resource> probe_buf, probe_fill, probe_seen;
const uint32_t* probe_seen_map = nullptr;
constexpr uint64_t kProbeBytes = (uint64_t)kProbesMax * kProbeThreads * 4;
bool blocks_copied = false;
int blocks_number = 0;
uint8_t* storage_cpu = nullptr;
uint8_t* upload_cpu = nullptr;
D3D12_GPU_VIRTUAL_ADDRESS upload_va = 0;
uint8_t* upload_vram_cpu = nullptr;
D3D12_GPU_VIRTUAL_ADDRESS upload_vram_va = 0;
Ref<ID3D12DescriptorHeap> view_heap, samp_heaps[kSamplerHeaps];
ID3D12DescriptorHeap* samp_heap = nullptr;   // (the sampler heap in use: samp_cpu and samp_gpu are its start)
UINT view_step = 0, samp_step = 0;
D3D12_CPU_DESCRIPTOR_HANDLE view_cpu{}, samp_cpu{};
D3D12_GPU_DESCRIPTOR_HANDLE view_gpu{}, samp_gpu{};
Ref<ID3D12RootSignature> root_graphics, root_compute;
std::atomic<ID3D12RootSignature*> early_root{nullptr};   // (root_compute once setup made it: pipelines_early's, on the workers)
uint64_t root_hashes[2];   // (make_root's: the graphics and the compute root signature's bytes hashed, for the pipeline store)
Ref<ID3D12Resource> constants_buf;   // (the unset attributes' (0, 0, 0, 1), as float, unsigned and signed)
D3D12_CPU_DESCRIPTOR_HANDLE null_rtv{};
bool ready = false, given_up = false;
uint64_t flushes = 0;          // (sends of the open list: the heaps and root signatures are set again on the next one)
uint64_t heaps_set_at = ~0ull, graphics_root_at = ~0ull, compute_root_at = ~0ull;
// (set_pso, set_topology) the pipeline and the primitive topology the open list has, set when the flushes count was the _at one:
// a draw or a dispatch that wants the ones the list has records neither again (SetPipelineState: the replay's dearest call)
ID3D12PipelineState* pso_set = nullptr;
D3D12_PRIMITIVE_TOPOLOGY topology_set = D3D_PRIMITIVE_TOPOLOGY_UNDEFINED;
uint64_t pso_at = ~0ull, topology_at = ~0ull;
int64_t st_pso_sets = 0, st_pso_kept = 0;   // (rings_line's window: pipelines set, and kept as the list had them)
bool mesh_batch_copies = true;   // (the batch waiting will record copies: not with direct counts and no indirect member)
uint64_t copied_at = ~0ull;    // (the flushes count of the list a copy was recorded on since its last draw: copy_split)
uint64_t mesh_copied_at = ~0ull;   // (the flushes count of the list whose only copies are the mesh fallback's: MeshCopies)
int64_t st_splits = 0, st_splits_bare = 0;   // (rings_line's window: lists sent before a draw for a copy, of draws with no global memory)
int64_t st_splits_mesh = 0, st_splits_idle = 0;   // (of st_splits: for the mesh fallback's copies alone; while the GPU waited)
// (replay_mu) The open list is being sent on the way (OnTheWay: copy_split, send_if_long), at no submit's end, stop at a wait or
// present
bool on_the_way = false;
// (rings_line's window) lists sent on the way, the draws' geometry over a live copy (copied from guest memory:
// geometry_in_place)
int64_t st_lists_on_the_way = 0, st_geo_live = 0;
int64_t st_idle_sends = 0;   // (rings_line's window: lists sent on the way for an idle GPU: send_if_long)
struct OnTheWay {
    OnTheWay() { on_the_way = true; }
    ~OnTheWay() { on_the_way = false; }
    OnTheWay(const OnTheWay&) = delete;
    OnTheWay& operator=(const OnTheWay&) = delete;
};

std::atomic<int64_t> st_drawn{0}, st_no_program{0}, st_no_pipeline{0}, st_other{0}, st_sampler_resets{0}, st_stubbed{0};
/// One more drawn. Only the replay counts them (replay_mu), others read: no locked add, which held a draw up until all it had
/// stored was written (1.7 % of the replay's time in the market)
void drawn_one() { st_drawn.store(st_drawn.load(std::memory_order_relaxed) + 1, std::memory_order_relaxed); }
std::atomic<int64_t> st_mesh_fallback{0};   // (mesh draws drawn: rings_line's)
// (rings_line's window) mesh batches recorded, their members, why each ended (mesh_batch_emit); the mesh draws the fallback drew
// on their own while batches were on, for a stage that writes memory or targets in other states
enum BatchEnd { kEndOther, kEndTargets, kEndFull, kEndPayload, kBatchEnds };
/// (replay_mu) The times GPU work wrote memory the shaders may read: a copy, a dispatch, a draw that stores. Mesh batches with
/// none between them could have run their compute side by side (the rings line's `runs`)
uint64_t gpu_writes = 0;
int64_t st_batch_direct = 0, st_batch_runs = 0, st_batch_list_runs = 0, st_batch_indirect = 0, st_batch_samples = 0;
int64_t st_batches = 0, st_batched = 0, st_batch_ends[kBatchEnds]{}, st_alone_writes = 0, st_alone_states = 0;
std::atomic<int64_t> st_pending{0};   // (left out while their program or pipeline was made)
int64_t st_colour_feedback = 0;   // (draws that sample a colour target at the level they write into it: rings_line's window)

/// (replay_mu) The switches HOS_AB may flip within a run (host/hos_ab.c, asked through host->ab_value), read
/// once a command list (flushes): RX_D3D12_SEND_EVERY, RX_D3D12_UPLOAD_VRAM, RX_D3D12_MIRRORS, RX_D3D12_STORE_MARKS,
/// RX_D3D12_BACK_MARKS, RX_D3D12_BACK_LEAVE, RX_D3D12_BACK_MIRROR, RX_D3D12_GP_TABLE_DRAWS and RX_D3D12_MEMOS. A list's draws all see one value, so what it keeps for its
/// later draws (BankCache, CbufCopy: nothing past the list) is made under one. The environment's values with no A/B, in its warm-up and on side 0, and from a host without
/// ab_value
struct ListSwitches {
    uint64_t list = ~0ull;
    int send_every = 256;
    bool upload_vram = false;
    bool mirrors = true;   // (RX_D3D12_MIRRORS, on unless =0: where its reads go, mirror_read)
    bool store_marks = true;     // (RX_D3D12_STORE_MARKS, a diagnosis, on unless =0: the marks of stages that store global memory)
    bool back_marks = true;      // (RX_D3D12_BACK_MARKS, a diagnosis, on unless =0: the marks of live copies going back written)
    bool back_leave = false;     // (RX_D3D12_BACK_LEAVE: large homes the CPU does not touch go back to the mirrors alone, leave_out)
    bool back_mirror = false;    // (RX_D3D12_BACK_MIRROR: its reads take the mirrors over what live copies wrote back, read_in_place)
    int gp_draws = 0;            // (RX_D3D12_GP_TABLE_DRAWS, with RX_D3D12_GP_TABLE=3: 0 the rule, 1 every draw searches, 2 every
                                 // draw reads the table alone, push_block)
    int memos = 127;             // (RX_D3D12_MEMOS: memos_now)
    bool mesh_direct = false;    // (RX_D3D12_MESH_DIRECT: mesh_batch_emit's steps read their counts where the stages wrote them)
    int mesh_bounce = 0;         // (RX_D3D12_MESH_BOUNCE: a buffer a mesh draw's stages write runs in VRAM for that draw, mesh_bounces)
    bool args_shader = false;    // (RX_D3D12_ARGS_SHADER: an indirect dispatch's counts written to its slot by a shader, dispatch_args_copied)
};
const ListSwitches& list_switches() {
    static const bool vram = env_on("RX_D3D12_UPLOAD_VRAM");
    static const int every = getenv("RX_D3D12_SEND_EVERY") ? std::max(0, atoi(getenv("RX_D3D12_SEND_EVERY"))) : 256;
    static const bool mirror = env_int("RX_D3D12_MIRRORS", 1) != 0;
    static const bool stores = env_int("RX_D3D12_STORE_MARKS", 1) != 0, backs = env_int("RX_D3D12_BACK_MARKS", 1) != 0;
    static const bool back_mirror = env_on("RX_D3D12_BACK_MIRROR"), back_leave = env_int("RX_D3D12_BACK_LEAVE", battlemage()) != 0;
    static const int gp_draws = std::min(2, std::max(0, env_int("RX_D3D12_GP_TABLE_DRAWS", 0)));
    static const int memos = env_int("RX_D3D12_MEMOS", 127) & 127;
    static const bool direct = dev.caps.enhanced_barriers && env_int("RX_D3D12_MESH_DIRECT", battlemage()) != 0;
    static const int mesh_bounce = env_int("RX_D3D12_MESH_BOUNCE", battlemage() ? 2 : 0);
    static const bool args_shader = env_int("RX_D3D12_ARGS_SHADER", battlemage()) != 0;
    static ListSwitches w;
    if (w.list != flushes) {
        const bool ab = host && host->ab_value;
        w.list = flushes;
        w.send_every = ab ? std::max(0, host->ab_value("RX_D3D12_SEND_EVERY", every)) : every;
        w.upload_vram = ab ? host->ab_value("RX_D3D12_UPLOAD_VRAM", vram) != 0 : vram;
        w.mirrors = ab ? host->ab_value("RX_D3D12_MIRRORS", mirror) != 0 : mirror;
        w.store_marks = ab ? host->ab_value("RX_D3D12_STORE_MARKS", stores) != 0 : stores;
        w.back_marks = ab ? host->ab_value("RX_D3D12_BACK_MARKS", backs) != 0 : backs;
        w.back_leave = ab ? host->ab_value("RX_D3D12_BACK_LEAVE", back_leave) != 0 : back_leave;
        w.back_mirror = ab ? host->ab_value("RX_D3D12_BACK_MIRROR", back_mirror) != 0 : back_mirror;
        w.back_mirror |= w.back_leave;   // (what is left out is in the mirrors alone)
        w.gp_draws = ab ? std::min(2, std::max(0, host->ab_value("RX_D3D12_GP_TABLE_DRAWS", gp_draws))) : gp_draws;
        w.memos = (ab ? host->ab_value("RX_D3D12_MEMOS", memos) : memos) & 127;
        w.mesh_direct = dev.caps.enhanced_barriers &&
                        (ab ? host->ab_value("RX_D3D12_MESH_DIRECT", direct) != 0 : direct);
        w.mesh_bounce = ab ? host->ab_value("RX_D3D12_MESH_BOUNCE", mesh_bounce) : mesh_bounce;
        w.args_shader = ab ? host->ab_value("RX_D3D12_ARGS_SHADER", args_shader) != 0 : args_shader;
        memos_now.store(w.memos, std::memory_order_relaxed);
    }
    return w;
}

// (the VRAM mirrors: below)
bool mirrors_wanted();

/// Whether setup makes the page table's twin over the VRAM mirrors: with the mirrors wanted. Never when shaders may store through
/// the page table (RX_VK_FOLLOW_STORES): a store into a mirror would not reach guest memory
bool mirror_pages_wanted() {
    static const bool v = !env_on("RX_VK_FOLLOW_STORES") && mirrors_wanted();
    return v;
}

/// Whether a draw's pointers that no bound buffer holds are followed through the page table's twin, into the VRAM mirrors where
/// their pages have them (measured, docs/d3d12.md section 5.2): not on a list whose RX_D3D12_MIRRORS is off
bool mirror_pages_on() { return mirror_pages_cpu && list_switches().mirrors; }
uint64_t mirror_mark(uint64_t lo, uint64_t hi);   // (guest memory GPU work writes: reads over it stay in place)
void mark_back(uint64_t lo, uint64_t hi);         // (a live copy going back written: back_mark, counted)
// (a storage buffer a stage may store through, marked before a view reads a mirror: mirror_mark, or pointer_mark)
void mark_view(const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k, uint64_t lo, uint64_t hi, uint64_t key);
void mirrors_collected(uint32_t before);      // (the CPU's writes a collection found, copied in)
void direct_mark(uint64_t lo, uint64_t hi);   // (RX_D3D12_BACK_MIRROR: a store that reaches the pool itself)
void mirror_syncs();                          // (RX_D3D12_BACK_MIRROR: the pages waiting copied into their mirrors on the open list)
/// (RX_D3D12_BACK_MIRROR) The mirror of `pool` that what goes back to [off, off + n) of it goes to as well; null: none
ID3D12Resource* back_mirror_of(ID3D12Resource* pool, uint64_t off, uint64_t n);
void leave_flush();                           // (RX_D3D12_BACK_LEAVE: what the CPU touched of the ranges left out, back in the pools)
void leave_yield(uint64_t lo, uint64_t hi, bool whole = false);   // (RX_D3D12_BACK_LEAVE: GPU work is about to use [lo, hi) in the pool itself; whole: the homes there are given up)
void leave_cpu_read(uint64_t lo, uint64_t n);   // (RX_D3D12_BACK_LEAVE: this back end reads guest memory there on the CPU)

/// Whether setup makes the upload ring in VRAM, RX_D3D12_UPLOAD_VRAM's: the switch on, or HOS_AB flipping it (its text starts
/// with the switch's name, host/hos_ab.c ab_parse), whichever side wants it
bool upload_vram_wanted() {
    const char* ab = getenv("HOS_AB");
    return env_on("RX_D3D12_UPLOAD_VRAM") || (ab && !strncmp(ab, "RX_D3D12_UPLOAD_VRAM=", 21));
}

/// Heap k of the samplers' takes the new tables (samp_cpu), and the lists bind it from the next one on (set_heaps)
void sampler_heap_use(uint32_t k) {
    samp_heap = samp_heaps[k].get();
    samp_cpu = cpu_start(samp_heap);
    samp_gpu = gpu_start(samp_heap);
}

// Buffers whose state the command lists change: the pools opened in place (storage buffers, indirect arguments) and the indirect
// arguments' copies. A buffer's state decays to COMMON when the command list it was used in has run, and its first use in the
// next promotes it without a barrier; a later use another way in the same list takes a transition, which also orders it after
// the earlier one (a pass's stores before the copy of the arguments it wrote)
struct BufferUse {
    uint64_t list = ~0ull;   // (the flushes count of the list the state is of)
    D3D12_RESOURCE_STATES state = D3D12_RESOURCE_STATE_COMMON;
};
/// (replay_mu, RX_D3D12_MEMOS & 64) The nodes a map by buffer gave last, a slot each by the buffer: a draw asks for the same few
/// buffers over and over, and the maps hold thousands. A node stays where it is until it is erased, and its slot goes then
/// (drop, whatever the memo's bit says)
template <class T>
struct NodeSlots {
    struct Slot {
        ID3D12Resource* r = nullptr;
        T* node = nullptr;
    };
    Slot s[256];
    static size_t at(const ID3D12Resource* r) { return (size_t)((uint64_t)(uintptr_t)r * 0x9E3779B97F4A7C15ull >> 56); }
    T* find(const ID3D12Resource* r) const {
        const Slot& e = s[at(r)];
        return e.r == r && memos_now.load(std::memory_order_relaxed) & 64 ? e.node : nullptr;
    }
    T& keep(ID3D12Resource* r, T& node) { return s[at(r)] = {r, &node}, node; }
    void drop(const ID3D12Resource* r) {
        if (Slot& e = s[at(r)]; e.r == r) e = {};
    }
};
std::unordered_map<ID3D12Resource*, BufferUse> buffer_uses;
NodeSlots<BufferUse> buffer_use_slots;
BufferUse& buffer_use_of(ID3D12Resource* r) {
    if (BufferUse* u = buffer_use_slots.find(r)) return *u;
    return buffer_use_slots.keep(r, buffer_uses[r]);
}
/// A pool a draw reads its indices and vertices from where they are (geometry_in_place): one read state for both, so that draw
/// after draw takes no transition
constexpr D3D12_RESOURCE_STATES kGeometryRead = D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER | D3D12_RESOURCE_STATE_INDEX_BUFFER;

/// The transition r's use in state `to` takes on the open list, its state kept as made: false when it takes none (its state
/// already, or its first use on the list, promoted from COMMON)
bool buffer_transition(ID3D12Resource* r, D3D12_RESOURCE_STATES to, D3D12_RESOURCE_BARRIER* out) {
    BufferUse& u = buffer_use_of(r);
    if (u.list != flushes) u.list = flushes, u.state = D3D12_RESOURCE_STATE_COMMON;
    if (u.state == to) return false;
    const D3D12_RESOURCE_STATES from = u.state;
    u.state = to;
    if (from == D3D12_RESOURCE_STATE_COMMON) return false;
    const bool geo_storage = (from == kGeometryRead && to == D3D12_RESOURCE_STATE_UNORDERED_ACCESS) ||
                             (from == D3D12_RESOURCE_STATE_UNORDERED_ACCESS && to == kGeometryRead);
    count_barriers(geo_storage ? kBarrierGeoStorage : kBarrierBuffer, 1);
    *out = D3D12_RESOURCE_BARRIER{};
    out->Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    out->Transition.pResource = r;
    out->Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    out->Transition.StateBefore = from;
    out->Transition.StateAfter = to;
    return true;
}

void buffer_use(ID3D12GraphicsCommandList* l, ID3D12Resource* r, D3D12_RESOURCE_STATES to) {
    D3D12_RESOURCE_BARRIER b;
    if (buffer_transition(r, to, &b)) l->ResourceBarrier(1, &b);
}

/// Batch multiple buffer transitions into a single ResourceBarrier call without allocating
struct BarrierBatch {
    D3D12_RESOURCE_BARRIER b[32];
    UINT n = 0;
    void add(ID3D12GraphicsCommandList* l, ID3D12Resource* r, D3D12_RESOURCE_STATES to) {
        D3D12_RESOURCE_BARRIER x;
        if (!buffer_transition(r, to, &x)) return;
        b[n++] = x;
        if (n == 32) send(l);
    }
    void send(ID3D12GraphicsCommandList* l) {
        if (!n) return;
        l->ResourceBarrier(n, b);
        n = 0;
    }
};

/// buffer_use on the open list, asked for only when the use takes a transition: one that takes none leaves a mesh batch
/// waiting (cmd records it first)
void buffer_use_now(ID3D12Resource* r, D3D12_RESOURCE_STATES to) {
    const BufferUse& u = buffer_use_of(r);
    if (u.list != flushes || u.state == to || u.state == D3D12_RESOURCE_STATE_COMMON) {   // (none: kept as buffer_use keeps it)
        D3D12_RESOURCE_BARRIER none;
        buffer_transition(r, to, &none);
        return;
    }
    if (ID3D12GraphicsCommandList* l = cmd()) buffer_use(l, r, to);
}

void blocks_copy(ID3D12GraphicsCommandList* l, int half) {
    buffer_use(l, blocks_buf.get(), D3D12_RESOURCE_STATE_COPY_SOURCE);
    l->CopyBufferRegion(blocks_seen.get(), half * kBlocksMax * 4, blocks_buf.get(), 0, kBlocksMax * 4);
    buffer_use(l, blocks_buf.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    if (!probe_buf.get()) return;
    if (half == 0) {   // (RX_D3D12_PROBE: kProbeUnset everywhere before, the values after)
        buffer_use(l, probe_buf.get(), D3D12_RESOURCE_STATE_COPY_DEST);
        l->CopyBufferRegion(probe_buf.get(), 0, probe_fill.get(), 0, kProbeBytes);
    } else {
        buffer_use(l, probe_buf.get(), D3D12_RESOURCE_STATE_COPY_SOURCE);
        l->CopyBufferRegion(probe_seen.get(), 0, probe_buf.get(), 0, kProbeBytes);
    }
    buffer_use(l, probe_buf.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
}

// (RX_D3D12_LOG_DRAWS=<n>) the draws and dispatches recorded after the n-th present, RX_D3D12_LOG_DRAWS_MAX (400) at most: what
// each binds, and why one is left out; the frame's targets, clears and texture copies between them (d3d_replay.cpp)
std::atomic<int64_t> log_at{-2};   // (-2: not read yet)
int64_t log_frame() {
    int64_t n = log_at.load();
    if (n == -2) {
        const char* e = getenv("RX_D3D12_LOG_DRAWS");
        n = e && *e ? (int64_t)atoll(e) : (int64_t)-1;
        log_at = n;
    }
    return n;
}
int log_max() {
    static const int n = [] {
        const char* e = getenv("RX_D3D12_LOG_DRAWS_MAX");
        return e && *e ? std::max(atoi(e), 1) : 0;
    }();
    return n ? n : 400;
}
thread_local std::string* dlog;       // (while a draw or a dispatch is logged: its textures, as they were bound)
thread_local const char* left_why;    // (why the last one was left out)
int logged_draws;                     // (replay_mu)
bool logging_now() {
    if (log_frame() < 0 || logged_draws >= log_max()) return false;
    int64_t p = 0;
    frame_info(&p, nullptr, nullptr, nullptr);
    return p == log_frame();
}
/// (replay_mu) What was left out, by its reason: left_out_report says those since its last line
struct LeftWhy {
    const char* why;
    int64_t n;
};
std::vector<LeftWhy> left_whys;   // (a few dozen at most: each a string in this file)
void left_count(const char* why) {
    for (LeftWhy& x : left_whys)
        if (!strcmp(x.why, why)) return (void)x.n++;
    left_whys.push_back({why, 1});
}
bool left(std::atomic<int64_t>& counter, const char* why) {
    counter++;
    left_why = why;
    left_count(why);
    return false;
}
/// Left out while its program's back half or its pipeline is made on the workers: counted in work_report's line by kind (a draw,
/// may_leave_out; a dispatch, dispatch_pipe_ready; a mesh draw, mesh_pipes_ready)
bool left_pending(const char* why, Work kind = kWorkLeftPending) {
    work_add(kind, 0);
    return left(st_pending, why);
}

/// (the draw log) which of a program's stages reach guest memory through pointers outside their storage buffers (Eden's global
/// memory: through the guest pages, 0 here, so those loads read 0 and those stores are dropped)
void log_global_memory(const Program& p) {
    if (!dlog) return;
    std::string g;
    const auto add = [&](const std::vector<Stage>& stages) {
        for (const Stage& st : stages)
            if (st.info.uses_global_memory) g += " " + std::to_string(st.nvn_stage) + (st.info.stores_global_memory ? " (stores)" : "");
    };
    add(p.stages);
    add(p.mesh_cs);
    if (!g.empty()) *dlog += " global memory in NVN stages" + g + ";";
}

// (a slot of the view ring)
D3D12_CPU_DESCRIPTOR_HANDLE view_at(uint64_t slot) { return {view_cpu.ptr + (SIZE_T)(slot + kReservedViews) * view_step}; }
D3D12_GPU_DESCRIPTOR_HANDLE view_gpu_at(uint64_t slot) { return {view_gpu.ptr + (slot + kReservedViews) * view_step}; }

/// n bytes of the upload ring: where the CPU writes them, and their GPU address (null: none). A draw's constants, vertices and
/// indices: from the ring in VRAM on a list of RX_D3D12_UPLOAD_VRAM's (list_switches), when there is one
uint8_t* upload_take(uint64_t n, uint64_t align, D3D12_GPU_VIRTUAL_ADDRESS* va) {
    const bool vram = upload_vram.size && list_switches().upload_vram;
    const uint64_t at = (vram ? upload_vram : upload).alloc(n, align);
    if (at == kNone) return nullptr;
    *va = (vram ? upload_vram_va : upload_va) + at;
    return (vram ? upload_vram_cpu : upload_cpu) + at;
}

// ---------------------------------------------------------------- setup

/// A root signature: the push block and Mesa's runtime data, then each stage's four tables, as set_stage_tables sets them. The
/// graphics one's stages: vertex, fragment; the compute one's: its one
ID3D12RootSignature* make_root(bool compute) {
    D3D12_DESCRIPTOR_RANGE1 ranges[2][kTables]{};
    D3D12_ROOT_PARAMETER1 params[2 + 2 * kTables]{};
    UINT n = 0;
    for (UINT space : {kPushSpace, kRuntimeSpace}) {
        D3D12_ROOT_PARAMETER1& p = params[n++];
        p.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
        p.Constants.ShaderRegister = 0;
        p.Constants.RegisterSpace = space;
        p.Constants.Num32BitValues = space == kPushSpace ? kPushWords : kRuntimeWords;
        p.ShaderVisibility = D3D12_SHADER_VISIBILITY_ALL;
    }
    const D3D12_SHADER_VISIBILITY vis[2] = {compute ? D3D12_SHADER_VISIBILITY_ALL : D3D12_SHADER_VISIBILITY_VERTEX,
                                            D3D12_SHADER_VISIBILITY_PIXEL};
    const D3D12_DESCRIPTOR_RANGE_TYPE types[kTables] = {D3D12_DESCRIPTOR_RANGE_TYPE_CBV, D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                                                       D3D12_DESCRIPTOR_RANGE_TYPE_UAV, D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER};
    for (int st = 0; st < (compute ? 1 : 2); st++)
        for (UINT c = 0; c < kTables; c++) {
            D3D12_DESCRIPTOR_RANGE1& r = ranges[st][c];
            r.RangeType = types[c];
            r.NumDescriptors = UINT_MAX;   // (unbounded: each draw's table is as long as its program needs)
            r.BaseShaderRegister = 0;
            r.RegisterSpace = kClassSpace[c];
            // (written per draw, and only the registers the program reads: none of them static. The constant buffers' data
            // left static, root signature 1.1's default, measured the same: docs/d3d12.md section 4)
            r.Flags = c == 3 ? D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
                             : D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE;
            r.OffsetInDescriptorsFromTableStart = 0;
            D3D12_ROOT_PARAMETER1& p = params[n++];
            p.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
            p.DescriptorTable.NumDescriptorRanges = 1;
            p.DescriptorTable.pDescriptorRanges = &r;
            p.ShaderVisibility = vis[st];
        }
    D3D12_VERSIONED_ROOT_SIGNATURE_DESC d{};
    d.Version = D3D_ROOT_SIGNATURE_VERSION_1_1;
    d.Desc_1_1.NumParameters = n;
    d.Desc_1_1.pParameters = params;
    // (heap indexing: Mesa's lowered pointers, kReservedViews)
    d.Desc_1_1.Flags = compute ? D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED
                               : D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT |
                                     D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED;
    const char* kind = compute ? "compute" : "graphics";
    Ref<ID3DBlob> blob, err;
    if (FAILED(D3D12SerializeVersionedRootSignature(&d, blob.put(), err.put()))) {
        logf("d3d12: draws: the %s root signature does not serialize: %s", kind, err ? (const char*)err->GetBufferPointer() : "?");
        return nullptr;
    }
    root_hashes[compute] = hash_bytes(blob->GetBufferPointer(), blob->GetBufferSize());
    ID3D12RootSignature* rs = nullptr;
    if (!device_ok(dev.dev->CreateRootSignature(0, blob->GetBufferPointer(), blob->GetBufferSize(), IID_PPV_ARGS(&rs)),
                   "CreateRootSignature"))
        return nullptr;
    name_object(rs, "the %s root signature", kind);
    return rs;
}

bool setup() {
    if (ready) return true;
    if (given_up || dev.lost) return false;
    given_up = true;   // (until all of it stands)
    if (dev.caps.binding_tier < 3) {
        logf("d3d12: draws: resource binding tier %d: the unbounded tables need tier 3; nothing is drawn", dev.caps.binding_tier);
        return false;
    }
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_UPLOAD;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = kUploadBytes;
    rd.Height = 1;
    rd.DepthOrArraySize = 1;
    rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    if (!device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_GENERIC_READ, nullptr,
                                                    IID_PPV_ARGS(upload_buf.put())),
                   "CreateCommittedResource (the upload ring)"))
        return false;
    name_object(upload_buf.get(), "the upload ring");
    const D3D12_RANGE none{0, 0};
    if (!device_ok(upload_buf->Map(0, &none, reinterpret_cast<void**>(&upload_cpu)), "Map (the upload ring)")) return false;
    upload_va = upload_buf->GetGPUVirtualAddress();
    upload.size = kUploadBytes;
    {   // (storage buffers: snapshots of the guest memory they name, which the shaders read through raw UAVs. A UAV needs a heap
        // the GPU may write, and the GPU upload heap (resizable BAR) is one the CPU writes too. Without it they read 0)
        D3D12_FEATURE_DATA_D3D12_OPTIONS16 o16{};
        if (SUCCEEDED(dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, &o16, sizeof o16)) && o16.GPUUploadHeapSupported) {
            D3D12_HEAP_PROPERTIES gp{};
            gp.Type = D3D12_HEAP_TYPE_GPU_UPLOAD;
            D3D12_RESOURCE_DESC sd = rd;
            sd.Width = kStorageBytes;
            sd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
            if (SUCCEEDED(dev.dev->CreateCommittedResource(&gp, D3D12_HEAP_FLAG_NONE, &sd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                           IID_PPV_ARGS(storage_buf.put()))) &&
                SUCCEEDED(storage_buf->Map(0, &none, reinterpret_cast<void**>(&storage_cpu))))
                storage.size = kStorageBytes, name_object(storage_buf.get(), "the storage ring");
            else
                storage_buf.reset(), storage_cpu = nullptr;
        }
        if (!storage.size) logf("d3d12: draws: no GPU upload heap here: the shaders' storage buffers read 0");
        // (RX_D3D12_UPLOAD_VRAM: a second upload ring there, for the lists that take a draw's constants, vertices and indices
        // from VRAM, as the Vulkan back end's streams are where the card has resizable BAR)
        if (upload_vram_wanted()) {
            D3D12_HEAP_PROPERTIES gp{};
            gp.Type = D3D12_HEAP_TYPE_GPU_UPLOAD;
            if (o16.GPUUploadHeapSupported &&
                SUCCEEDED(dev.dev->CreateCommittedResource(&gp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                           IID_PPV_ARGS(upload_vram_buf.put()))) &&
                SUCCEEDED(upload_vram_buf->Map(0, &none, reinterpret_cast<void**>(&upload_vram_cpu)))) {
                upload_vram_va = upload_vram_buf->GetGPUVirtualAddress();
                upload_vram.size = kUploadBytes;
                name_object(upload_vram_buf.get(), "the upload ring in VRAM");
                logf("d3d12: draws: RX_D3D12_UPLOAD_VRAM: an upload ring of %llu MB in VRAM (a GPU upload heap) for the lists "
                     "that take it", (unsigned long long)(kUploadBytes >> 20));
            } else {
                upload_vram_buf.reset(), upload_vram_cpu = nullptr;
                logf("d3d12: draws: RX_D3D12_UPLOAD_VRAM: no GPU upload heap here: every list takes system memory");
            }
        }
    }
    {   // (the bounce ring: without it, storage buffers that atomics write stay in place)
        D3D12_HEAP_PROPERTIES dp{};
        dp.Type = D3D12_HEAP_TYPE_DEFAULT;
        D3D12_RESOURCE_DESC bd = rd;
        bd.Width = kBounceBytes;
        bd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        if (SUCCEEDED(dev.dev->CreateCommittedResource(&dp, D3D12_HEAP_FLAG_NONE, &bd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                       IID_PPV_ARGS(bounce_buf.put()))))
            bounce.size = kBounceBytes, name_object(bounce_buf.get(), "the bounce ring (storage buffers that atomics write)");
        bd.Width = homes_bytes();
        if (bd.Width && bounce.size &&
            SUCCEEDED(dev.dev->CreateCommittedResource(&dp, D3D12_HEAP_FLAG_NONE, &bd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                       IID_PPV_ARGS(home_buf.put()))))
            homes_made(bd.Width), name_object(home_buf.get(), "the bounce's homes");
    }

    rd.Width = 256;
    if (!device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_GENERIC_READ, nullptr,
                                                    IID_PPV_ARGS(constants_buf.put())),
                   "CreateCommittedResource (the attributes' constants)"))
        return false;
    {
        uint32_t* c = nullptr;
        if (!device_ok(constants_buf->Map(0, &none, reinterpret_cast<void**>(&c)), "Map (the attributes' constants)")) return false;
        const uint32_t words[12] = {0, 0, 0, 0x3F800000u, 0, 0, 0, 1, 0, 0, 0, 1};   // (float, unsigned, signed (0, 0, 0, 1))
        std::memcpy(c, words, sizeof words);
        constants_buf->Unmap(0, nullptr);
    }

    D3D12_DESCRIPTOR_HEAP_DESC hd{};
    hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    hd.NumDescriptors = kViews;
    hd.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    if (!device_ok(dev.dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(view_heap.put())), "CreateDescriptorHeap (views)")) return false;
    name_object(view_heap.get(), "the shaders' views");
    hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER;
    hd.NumDescriptors = kSamplers;
    for (uint32_t k = 0; k < kSamplerHeaps; k++) {
        if (!device_ok(dev.dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(samp_heaps[k].put())), "CreateDescriptorHeap (samplers)"))
            return false;
        name_object(samp_heaps[k].get(), "the shaders' samplers (heap %u)", (unsigned)k);
    }
    view_step = dev.dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    samp_step = dev.dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
    view_cpu = cpu_start(view_heap.get());
    view_gpu = gpu_start(view_heap.get());
    sampler_heap_use(0);
    views.size = kViews - kReservedViews;
    {
        D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
        u.Format = DXGI_FORMAT_R32_TYPELESS;
        u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
        u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
        view_uav(nullptr, nullptr, &u, view_cpu);   // (slot 0)
    }
    // Guest memory's page table (gpu/vk/vk_memory.cpp memory_guest_pages; page_table_census.h's two windows): a 4 KB page's entry
    // is Mesa's pointer into a view of the pool opened in place that holds it (page_view); 0: none, and the shader reads 0 as
    // before. In the GPU upload heap, zeroed as it is made; d3d_memory.cpp writes a pool's entries when it opens, and they go back
    // to 0 when it closes, once the game freed it and nothing in flight reads them (pools_present). RX_D3D12_NO_FOLLOW=1: no table
    if (storage.size && !env_on("RX_D3D12_NO_FOLLOW")) {
        D3D12_HEAP_PROPERTIES gp{};
        gp.Type = D3D12_HEAP_TYPE_GPU_UPLOAD;
        D3D12_RESOURCE_DESC pd = rd;
        pd.Width = lsvk::kPageTableEntries * 8;
        pd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        if (SUCCEEDED(dev.dev->CreateCommittedResource(&gp, D3D12_HEAP_FLAG_NONE, &pd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                       IID_PPV_ARGS(pages_buf.put()))) &&
            SUCCEEDED(pages_buf->Map(0, &none, reinterpret_cast<void**>(&pages_cpu)))) {
            name_object(pages_buf.get(), "guest memory's page table");
            D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
            u.Format = DXGI_FORMAT_R32_TYPELESS;
            u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
            u.Buffer.NumElements = (UINT)(pd.Width / 4);
            u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
            view_uav(pages_buf.get(), nullptr, &u, {view_cpu.ptr + (SIZE_T)kPagesView * view_step});
            pages_shadow.assign(lsvk::kPageTableEntries, 0);
            logf("d3d12: draws: guest memory's page table made (%llu MB): shaders follow pointers into the pools opened in place",
                 (unsigned long long)(pd.Width >> 20));
            if (mirror_pages_wanted() &&
                SUCCEEDED(dev.dev->CreateCommittedResource(&gp, D3D12_HEAP_FLAG_NONE, &pd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                           IID_PPV_ARGS(mirror_pages_buf.put()))) &&
                SUCCEEDED(mirror_pages_buf->Map(0, &none, reinterpret_cast<void**>(&mirror_pages_cpu)))) {
                name_object(mirror_pages_buf.get(), "guest memory's page table, over the VRAM mirrors");
                view_uav(mirror_pages_buf.get(), nullptr, &u,
                                                   {view_cpu.ptr + (SIZE_T)kMirrorPagesView * view_step});
                logf("d3d12: the page table's twin made (%llu MB): pointers no bound buffer holds read the "
                     "VRAM mirrors where their pages have one and no GPU work wrote them",
                     (unsigned long long)(pd.Width >> 20));
            } else if (mirror_pages_wanted()) {
                mirror_pages_buf.reset(), mirror_pages_cpu = nullptr;
                logf("d3d12: the page table's twin was not made: pointers read the pools");
            }
        } else {
            pages_buf.reset(), pages_cpu = nullptr;
            logf("d3d12: draws: no page table of guest memory: pointers in no bound buffer read 0");
        }
    }
    // (RX_D3D12_BLOCKS=<program key, hex>: d3d_shader.cpp blocks_patch has each block of that program's entry point add 1 to its
    // own word here as a thread starts it, through a pointer to view slot kBlocksView. A DEFAULT heap: atomics stay on the GPU)
    if (blocks_key()) {
        D3D12_HEAP_PROPERTIES dp{};
        dp.Type = D3D12_HEAP_TYPE_DEFAULT;
        D3D12_HEAP_PROPERTIES bp{};
        bp.Type = D3D12_HEAP_TYPE_READBACK;
        D3D12_RESOURCE_DESC cd = rd;
        cd.Width = kBlocksMax * 4;
        cd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        D3D12_RESOURCE_DESC sd = rd;
        sd.Width = 2 * kBlocksMax * 4;
        sd.Flags = D3D12_RESOURCE_FLAG_NONE;
        void* m = nullptr;
        const D3D12_RANGE all{0, (SIZE_T)sd.Width};
        if (SUCCEEDED(dev.dev->CreateCommittedResource(&dp, D3D12_HEAP_FLAG_NONE, &cd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                       IID_PPV_ARGS(blocks_buf.put()))) &&
            SUCCEEDED(dev.dev->CreateCommittedResource(&bp, D3D12_HEAP_FLAG_NONE, &sd, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                       IID_PPV_ARGS(blocks_seen.put()))) &&
            SUCCEEDED(blocks_seen->Map(0, &all, &m))) {
            blocks_seen_map = static_cast<const uint32_t*>(m);
            name_object(blocks_buf.get(), "RX_D3D12_BLOCKS's counts");
            name_object(blocks_seen.get(), "RX_D3D12_BLOCKS's counts, copied");
            D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
            u.Format = DXGI_FORMAT_R32_TYPELESS;
            u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
            u.Buffer.NumElements = (UINT)kBlocksMax;
            u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
            view_uav(blocks_buf.get(), nullptr, &u, {view_cpu.ptr + (SIZE_T)kBlocksView * view_step});
            logf("d3d12: draws: RX_D3D12_BLOCKS: program %016llx's shader counts the threads that start each of its blocks",
                 (unsigned long long)blocks_key());
            if (getenv("RX_D3D12_PROBE")) {   // (and stores the values RX_D3D12_PROBE names, by thread)
                D3D12_HEAP_PROPERTIES up{};
                up.Type = D3D12_HEAP_TYPE_UPLOAD;
                D3D12_RESOURCE_DESC pd = rd;
                pd.Width = kProbeBytes;
                pd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
                D3D12_RESOURCE_DESC fd = rd;
                fd.Width = kProbeBytes;
                fd.Flags = D3D12_RESOURCE_FLAG_NONE;
                void* fill = nullptr;
                void* seen = nullptr;
                const D3D12_RANGE whole{0, (SIZE_T)kProbeBytes};
                if (SUCCEEDED(dev.dev->CreateCommittedResource(&dp, D3D12_HEAP_FLAG_NONE, &pd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                               IID_PPV_ARGS(probe_buf.put()))) &&
                    SUCCEEDED(dev.dev->CreateCommittedResource(&up, D3D12_HEAP_FLAG_NONE, &fd, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                               nullptr, IID_PPV_ARGS(probe_fill.put()))) &&
                    SUCCEEDED(probe_fill->Map(0, &none, &fill)) &&
                    SUCCEEDED(dev.dev->CreateCommittedResource(&bp, D3D12_HEAP_FLAG_NONE, &fd, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                               IID_PPV_ARGS(probe_seen.put()))) &&
                    SUCCEEDED(probe_seen->Map(0, &whole, &seen))) {
                    std::fill_n(static_cast<uint32_t*>(fill), kProbeBytes / 4, kProbeUnset);
                    probe_seen_map = static_cast<const uint32_t*>(seen);
                    name_object(probe_buf.get(), "RX_D3D12_PROBE's values");
                    D3D12_UNORDERED_ACCESS_VIEW_DESC pu{};
                    pu.Format = DXGI_FORMAT_R32_TYPELESS;
                    pu.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
                    pu.Buffer.NumElements = (UINT)(kProbeBytes / 4);
                    pu.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
                    view_uav(probe_buf.get(), nullptr, &pu, {view_cpu.ptr + (SIZE_T)kProbeView * view_step});
                } else {
                    probe_buf.reset(), probe_fill.reset(), probe_seen.reset(), probe_seen_map = nullptr;
                    logf("d3d12: draws: RX_D3D12_PROBE: no buffer for the values");
                }
            }
        } else {
            blocks_buf.reset(), blocks_seen.reset(), blocks_seen_map = nullptr;
            logf("d3d12: draws: RX_D3D12_BLOCKS: no buffer for the counts");
        }
    }

    root_graphics.p = make_root(false);
    root_compute.p = make_root(true);
    if (!root_graphics || !root_compute) return false;
    early_root.store(root_compute.get(), std::memory_order_release);   // (pipelines_early's, on the workers)

    if (!rtv_heap.alloc(&null_rtv)) return false;
    D3D12_RENDER_TARGET_VIEW_DESC nd{};
    nd.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    nd.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
    view_rtv(nullptr, &nd, null_rtv);
    given_up = false;
    ready = true;
    astc_ahead();   // (on the workers: the first ASTC texture comes seconds later)
    logf("d3d12: draws: a %llu MB upload ring, %u views, %u heaps of %u samplers; storage buffers: %s",
         (unsigned long long)(kUploadBytes >> 20), kViews, kSamplerHeaps, kSamplers,
         storage.size ? "a 64 MB ring in the GPU upload heap" : "none");
    logf("d3d12: draws: the views' heap at GPU handle %#llx (%u bytes a view), the samplers' at %#llx (%u), the upload ring at GPU "
         "address %#llx", (unsigned long long)view_gpu.ptr, view_step, (unsigned long long)samp_gpu.ptr, samp_step,
         (unsigned long long)upload_va);
    return true;
}

// ---------------------------------------------------------------- samplers

struct SamplerTables {
    // (the samplers' contents -> the table's first slot, in the heap in use: an entry of an earlier round is none. Open
    // addressing, in twice as many entries as the heap has slots, never half full: an unordered_map's nodes, freed as the heaps
    // went round, were an allocation for each table made again, 8 to 11 times a second a heap of them in the market)
    static constexpr uint32_t kEntries = 2 * kSamplers;
    static_assert((kEntries & (kEntries - 1)) == 0, "the sampler tables' entries: a power of two");
    struct Entry {
        uint64_t h = 0, round = 0;   // (round: resets + 1 when made)
        uint32_t first = 0;
    } at[kEntries];
    /// The entry of the table whose contents hash to h, or the free one it goes in
    Entry* entry(uint64_t h) {
        for (uint64_t i = (h ^ h >> 32) & (kEntries - 1);; i = (i + 1) & (kEntries - 1))
            if (at[i].round != resets + 1 || at[i].h == h) return &at[i];
    }
    uint32_t next = 0;
    uint32_t heap = 0;                      // (the heap in use)
    uint64_t left_at[kSamplerHeaps] = {};   // (each heap's last list: the GPU may read its tables until it is past that)
    uint64_t resets = 0;                    // (the heaps taken in turn: the tables taken before are in the one left)
    uint64_t waits = 0;                     // (rings_line's window: the heaps taken once the GPU was past their last list)
    int64_t wait_ns = 0;                    // (and those waits, all told)
} samplers;

/// (rings_line) The samplers made and their border colours: each distinct one, and those of samplers that sample the border (an
/// address mode of BORDER), as the game gives them
struct BorderSeen {
    uint64_t made = 0, tables = 0;   // (samplers made, in that many tables)
    std::unordered_set<uint64_t> all, sampled;
    std::unordered_set<uint64_t> distinct;   // (each sampler made, by its contents)
} borders;

bool samples_border(const D3D12_SAMPLER_DESC& d) {
    return d.AddressU == D3D12_TEXTURE_ADDRESS_MODE_BORDER || d.AddressV == D3D12_TEXTURE_ADDRESS_MODE_BORDER ||
           d.AddressW == D3D12_TEXTURE_ADDRESS_MODE_BORDER;
}

/// RX_D3D12_BORDER_COLORS=unused|static (a diagnosis): 1 a sampler that samples no border is made with a zero colour; 2 and one
/// that does, with the nearest of transparent black, opaque black and opaque white; 0 the game's colours
int border_mode() {
    static const int m = [] {
        const char* e = getenv("RX_D3D12_BORDER_COLORS");
        const int v = !e || !*e ? 0 : !strcmp(e, "unused") ? 1 : !strcmp(e, "static") ? 2 : 0;
        if (e && *e)
            logf("d3d12: RX_D3D12_BORDER_COLORS=%s: %s", e,
                 v == 1   ? "a sampler that samples no border is made with a zero colour"
                 : v == 2 ? "a sampler that samples no border is made with a zero colour, one that does with a static one"
                          : "not a mode (unused or static): the game's colours");
        return v;
    }();
    return m;
}

void border_fix(D3D12_SAMPLER_DESC& d, int mode) {
    float* c = d.BorderColor;
    if (!samples_border(d)) {
        c[0] = c[1] = c[2] = c[3] = 0.0f;
        return;
    }
    if (mode < 2) return;
    static const float fixed[3][4] = {{0, 0, 0, 0}, {0, 0, 0, 1}, {1, 1, 1, 1}};
    int best = 0;
    float best_d = 0;
    for (int i = 0; i < 3; i++) {
        float dist = 0;
        for (int k = 0; k < 4; k++) {
            const float v = std::isfinite(c[k]) ? c[k] : 0.0f, e = v - fixed[i][k];
            dist += e * e;
        }
        if (!i || dist < best_d) best = i, best_d = dist;
    }
    std::memcpy(c, fixed[best], sizeof fixed[best]);
}

/// A table of n samplers: its first slot in the heap in use, the same table for the same samplers. A full heap goes to the GPU
/// with the open list, and the next one takes the tables (resets moves: the tables taken before are in the heap left, which
/// the lists after do not bind)
uint32_t sampler_table(const D3D12_SAMPLER_DESC* d, uint32_t n) {
    const D3D12_SAMPLER_DESC* game = d;
    std::vector<D3D12_SAMPLER_DESC> own;
    if (const int m = border_mode()) {
        own.assign(d, d + n);
        for (D3D12_SAMPLER_DESC& x : own) border_fix(x, m);
        d = own.data();
    }
    const uint64_t h = hash_bytes(d, sizeof *d * n, n);
    if (const SamplerTables::Entry* e = samplers.entry(h); e->round == samplers.resets + 1) return e->first;
    borders.made += n, borders.tables++;
    for (uint32_t k = 0; k < n; k++) {
        if (borders.distinct.size() < 1000000) borders.distinct.insert(hash_bytes(&d[k], sizeof d[k]));
        const uint64_t c = hash_bytes(game[k].BorderColor, sizeof game[k].BorderColor);
        if (borders.all.size() < 1000000) borders.all.insert(c);
        if (samples_border(game[k]) && borders.sampled.size() < 1000000) borders.sampled.insert(c);
    }
    // (full: the heaps go round. The heap left is read by the lists sent up to now, the open one last; the next is written
    // from its start once the GPU is past the last list that read it, three heaps ago, and the tables are made again in it as
    // they come. Used again from its start once the GPU was idle, the one heap stalled the replay and left the GPU idle: in
    // Castle Town's market, walking, 8 to 11 times a second, up to 265 ms of 5 s)
    if (samplers.next + n > kSamplers) {
        samplers.left_at[samplers.heap] = cmd_flush();
        samplers.heap = (samplers.heap + 1) % kSamplerHeaps;
        sampler_heap_use(samplers.heap);
        if (const uint64_t v = samplers.left_at[samplers.heap]; dev.fence && dev.fence->GetCompletedValue() < v) {
            const int64_t t0 = work_clock();
            gpu_wait(v, true);
            const int64_t ns = work_clock() - t0;
            work_add(kWorkRingWait, ns);
            samplers.wait_ns += ns;
            samplers.waits++;
        }
        samplers.next = 0;   // (and the entries made before are an earlier round's: none)
        samplers.resets++;
        st_sampler_resets++;
    }
    const uint32_t first = samplers.next;
    samplers.next += n;
    for (uint32_t k = 0; k < n; k++) view_sampler(&d[k], {samp_cpu.ptr + (SIZE_T)(first + k) * samp_step});
    *samplers.entry(h) = {h, samplers.resets + 1, first};   // (found again: the heap may have gone round since the look above)
    return first;
}

D3D12_SAMPLER_DESC default_sampler() {
    D3D12_SAMPLER_DESC d{};
    d.Filter = D3D12_FILTER_MIN_MAG_MIP_LINEAR;
    d.AddressU = d.AddressV = d.AddressW = D3D12_TEXTURE_ADDRESS_MODE_WRAP;
    d.MaxAnisotropy = 1;
    d.ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER;
    d.MaxLOD = D3D12_FLOAT32_MAX;
    return d;
}

// ---------------------------------------------------------------- views

D3D12_SRV_DIMENSION srv_dimension(Shader::TextureType t, bool ms) {
    switch (t) {
    case Shader::TextureType::Color1D: return D3D12_SRV_DIMENSION_TEXTURE1D;
    case Shader::TextureType::ColorArray1D: return D3D12_SRV_DIMENSION_TEXTURE1DARRAY;
    case Shader::TextureType::ColorArray2D: return ms ? D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY : D3D12_SRV_DIMENSION_TEXTURE2DARRAY;
    case Shader::TextureType::Color3D: return D3D12_SRV_DIMENSION_TEXTURE3D;
    case Shader::TextureType::ColorCube: return D3D12_SRV_DIMENSION_TEXTURECUBE;
    case Shader::TextureType::ColorArrayCube: return D3D12_SRV_DIMENSION_TEXTURECUBEARRAY;
    case Shader::TextureType::Buffer: return D3D12_SRV_DIMENSION_BUFFER;
    default: return ms ? D3D12_SRV_DIMENSION_TEXTURE2DMS : D3D12_SRV_DIMENSION_TEXTURE2D;
    }
}
D3D12_UAV_DIMENSION uav_dimension(Shader::TextureType t) {
    switch (t) {
    case Shader::TextureType::Color1D: return D3D12_UAV_DIMENSION_TEXTURE1D;
    case Shader::TextureType::ColorArray1D: return D3D12_UAV_DIMENSION_TEXTURE1DARRAY;
    case Shader::TextureType::ColorArray2D: case Shader::TextureType::ColorCube: case Shader::TextureType::ColorArrayCube:
        return D3D12_UAV_DIMENSION_TEXTURE2DARRAY;
    case Shader::TextureType::Color3D: return D3D12_UAV_DIMENSION_TEXTURE3D;
    case Shader::TextureType::Buffer: return D3D12_UAV_DIMENSION_BUFFER;
    default: return D3D12_UAV_DIMENSION_TEXTURE2D;
    }
}
// doc: docs/d3d12.md#43-what-a-draw-sets-again
/// The views a frame's tables make again and again (a storage buffer's raw UAV, a uniform buffer's CBV, a null view): each made
/// once in a CPU-only heap and copied into the view ring where a table wants it. A copy (CopyDescriptorsSimple) takes about 6 ns
/// where Intel's driver takes 30 to 75 to make one; a market frame made 5,692 storage views of 189 buffers. A view of a resource
/// is kept for the open list alone, made again after its send (by then its resource may be gone and another at its address); a
/// null view for good. The slots are a hash table, one key a slot: a key that takes another's slot is a miss, never a wrong
/// view. With no heap for them each is made in place
constexpr uint32_t kCachedViews = 8192;   // (a power of two)
constexpr uint64_t kKeptForGood = ~0ull;  // (ViewCache::Entry::list: a null view's)
struct ViewKey {
    uint64_t a = 0, b = 0, c = 0;   // (a: the kind, and a field; 0 0 0: no key)
    bool operator==(const ViewKey& o) const { return a == o.a && b == o.b && c == o.c; }
};
struct ViewCache {
    Ref<ID3D12DescriptorHeap> heap;
    D3D12_CPU_DESCRIPTOR_HANDLE start{};
    struct Entry {
        ViewKey k;
        uint64_t list = 0;   // (the flushes count of the list it was made on; kKeptForGood: any list's)
    };
    std::vector<Entry> e;
    bool tried = false;
} view_cache;
int64_t st_views_copied = 0, st_views_made = 0;   // (rings_line's window: the view cache's copies, and the views it made)

bool view_cache_on() {
    if (!view_cache.tried) {
        view_cache.tried = true;
        D3D12_DESCRIPTOR_HEAP_DESC hd{};
        hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        hd.NumDescriptors = kCachedViews;
        if (device_ok(dev.dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(view_cache.heap.put())), "CreateDescriptorHeap (views kept)")) {
            name_object(view_cache.heap.get(), "the views kept (the view cache)");
            view_cache.start = cpu_start(view_cache.heap.get());
            view_cache.e.assign(kCachedViews, {});
        }
    }
    return view_cache.heap.get() != nullptr;
}

/// The view `key` names at `at`: copied from the cache when it holds it for the open list (for good: for_good), else made by
/// make(handle) in the key's slot of the cache and copied from there
template <class F>
void cached_view(const ViewKey& key, bool for_good, D3D12_CPU_DESCRIPTOR_HANDLE at, F&& make) {
    if (!view_cache_on()) {
        make(at);
        return;
    }
    const uint64_t h = (key.a * 0x9E3779B97F4A7C15ull ^ key.b * 0xC2B2AE3D27D4EB4Full ^ key.c * 0x165667B19E3779F9ull) >> 51;
    static_assert(kCachedViews == 1u << (64 - 51), "the hash's bits are the cache's slots");
    ViewCache::Entry& e = view_cache.e[h];
    const D3D12_CPU_DESCRIPTOR_HANDLE slot{view_cache.start.ptr + (SIZE_T)h * view_step};
    if (!(e.k == key && (e.list == flushes || e.list == kKeptForGood))) {
        make(slot);
        e.k = key;
        e.list = for_good ? kKeptForGood : flushes;
        st_views_made++;
    } else {
        st_views_copied++;
    }
    view_copy(1, at, slot, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
}

/// A buffer's raw UAV at `at` (storage_view's), through the view cache
void raw_uav(ID3D12Resource* r, const D3D12_UNORDERED_ACCESS_VIEW_DESC& u, D3D12_CPU_DESCRIPTOR_HANDLE at) {
    const ViewKey k{1 | (uint64_t)u.Buffer.NumElements << 8, (uint64_t)(uintptr_t)r, u.Buffer.FirstElement};
    cached_view(k, false, at, [&](D3D12_CPU_DESCRIPTOR_HANDLE to) { view_uav(r, nullptr, &u, to); });
}

/// A uniform buffer's CBV at `at` (stage_tables'), through the view cache: a null one (va 0) for good
void cbv_at(D3D12_GPU_VIRTUAL_ADDRESS va, uint32_t size, D3D12_CPU_DESCRIPTOR_HANDLE at) {
    const D3D12_CONSTANT_BUFFER_VIEW_DESC c{va, va ? size : 0};
    cached_view({2, c.BufferLocation, c.SizeInBytes}, !va, at,
                [&](D3D12_CPU_DESCRIPTOR_HANDLE to) { view_cbv(&c, to); });
}

void null_srv_make(D3D12_CPU_DESCRIPTOR_HANDLE at, D3D12_SRV_DIMENSION dim, DXGI_FORMAT f) {
    D3D12_SHADER_RESOURCE_VIEW_DESC d{};
    d.Format = f;
    d.ViewDimension = dim;
    d.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
    switch (dim) {
    case D3D12_SRV_DIMENSION_TEXTURE1D: d.Texture1D.MipLevels = 1; break;
    case D3D12_SRV_DIMENSION_TEXTURE1DARRAY: d.Texture1DArray.MipLevels = 1, d.Texture1DArray.ArraySize = 1; break;
    case D3D12_SRV_DIMENSION_TEXTURE2DARRAY: d.Texture2DArray.MipLevels = 1, d.Texture2DArray.ArraySize = 1; break;
    case D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY: d.Texture2DMSArray.ArraySize = 1; break;
    case D3D12_SRV_DIMENSION_TEXTURE3D: d.Texture3D.MipLevels = 1; break;
    case D3D12_SRV_DIMENSION_TEXTURECUBE: d.TextureCube.MipLevels = 1; break;
    case D3D12_SRV_DIMENSION_TEXTURECUBEARRAY: d.TextureCubeArray.MipLevels = 1, d.TextureCubeArray.NumCubes = 1; break;
    case D3D12_SRV_DIMENSION_TEXTURE2D: d.Texture2D.MipLevels = 1; break;
    case D3D12_SRV_DIMENSION_BUFFER: break;
    default: break;
    }
    view_srv(nullptr, &d, at);
}
void null_srv(D3D12_CPU_DESCRIPTOR_HANDLE at, D3D12_SRV_DIMENSION dim, DXGI_FORMAT f) {
    cached_view({3, (uint64_t)dim, (uint64_t)f}, true, at, [&](D3D12_CPU_DESCRIPTOR_HANDLE to) { null_srv_make(to, dim, f); });
}
void null_uav(D3D12_CPU_DESCRIPTOR_HANDLE at, D3D12_UAV_DIMENSION dim, DXGI_FORMAT f, bool raw) {
    D3D12_UNORDERED_ACCESS_VIEW_DESC d{};
    d.Format = raw ? DXGI_FORMAT_R32_TYPELESS : f;
    d.ViewDimension = dim;
    if (dim == D3D12_UAV_DIMENSION_BUFFER && raw) d.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
    if (dim == D3D12_UAV_DIMENSION_TEXTURE1DARRAY) d.Texture1DArray.ArraySize = 1;
    if (dim == D3D12_UAV_DIMENSION_TEXTURE2DARRAY) d.Texture2DArray.ArraySize = 1;
    if (dim == D3D12_UAV_DIMENSION_TEXTURE3D) d.Texture3D.WSize = 1;
    cached_view({4 | (uint64_t)raw << 8, (uint64_t)dim, (uint64_t)d.Format}, true, at,
                [&](D3D12_CPU_DESCRIPTOR_HANDLE to) { view_uav(nullptr, nullptr, &d, to); });
}

/// A texture's view for the handle the draw binds (false: none, a null view goes there): what d3d_texture.cpp holds for its
/// registration, in the shader's dimension. Its upload, if it needs one, goes on the open list before the draw
bool texture_view(const State&, uint32_t h, const Shader::TextureDescriptor& d, D3D12_CPU_DESCRIPTOR_HANDLE at) {
    const int id = (int)(h & 0xFFFFF);
    const uint32_t version = texture_version(id);   // (before the copy: a registration after it makes the memo's next look a miss)
    const D3D12_SRV_DIMENSION dim = srv_dimension(d.type, d.is_multisample);
    if (bool ok; !dlog && texture_srv_again(id, version, dim, at, &ok)) return ok;   // (its registration not copied)
    nvn_tex t;
    nvn_view v;
    bool has_view = false;
    if (!texture_of(id, &t, &v, &has_view)) {
        if (dlog) *dlog += " tex ?;";
        return false;
    }
    const bool ok = texture_srv(&t, has_view ? &v : nullptr, dim, at, dlog ? -1 : id, version);
    if (dlog) {
        char b[128];
        snprintf(b, sizeof b, " tex %#llx %ux%u fmt %#x%s %s;", (unsigned long long)t.gpu, t.d.width, t.d.height, (unsigned)t.d.format,
                 has_view && v.set_format ? " (view fmt)" : "", ok ? "ok" : "NULL");
        *dlog += b;
    }
    return ok;
}

/// The DXGI format of an image format a shader names (Typeless: none, the texture's own)
DXGI_FORMAT image_format(Shader::ImageFormat f) {
    switch (f) {
    case Shader::ImageFormat::R8_UINT: return DXGI_FORMAT_R8_UINT;
    case Shader::ImageFormat::R8_SINT: return DXGI_FORMAT_R8_SINT;
    case Shader::ImageFormat::R16_UINT: return DXGI_FORMAT_R16_UINT;
    case Shader::ImageFormat::R16_SINT: return DXGI_FORMAT_R16_SINT;
    case Shader::ImageFormat::R32_UINT: return DXGI_FORMAT_R32_UINT;
    case Shader::ImageFormat::R32G32_UINT: return DXGI_FORMAT_R32G32_UINT;
    case Shader::ImageFormat::R32G32B32A32_UINT: return DXGI_FORMAT_R32G32B32A32_UINT;
    default: return DXGI_FORMAT_UNKNOWN;
    }
}

/// A storage image's view for the handle the draw or dispatch binds (false: none, a null view goes there)
bool image_view(uint32_t h, const Shader::ImageDescriptor& d, D3D12_CPU_DESCRIPTOR_HANDLE at) {
    nvn_tex t;
    nvn_view v;
    bool has_view = false;
    if (!texture_of((int)(h & 0xFFFFF), &t, &v, &has_view)) return false;
    ImageUse u;
    u.dim = uav_dimension(d.type);
    u.as = image_format(d.format);
    u.integer = d.is_integer;
    u.written = d.is_written, u.read = d.is_read;
    const bool ok = texture_uav(&t, has_view ? &v : nullptr, u, at);
    if (dlog) {
        char b[128];
        snprintf(b, sizeof b, " img %#llx %ux%u fmt %#x %s;", (unsigned long long)t.gpu, t.d.width, t.d.height, (unsigned)t.d.format,
                 ok ? "ok" : "NULL");
        *dlog += b;
    }
    return ok;
}

/// One stage's descriptors: its CBV, SRV and UAV tables (one block of the view ring) and its sampler table
struct Tables {
    uint64_t first = 0;        // (the block's first slot)
    uint32_t n[kClasses]{};    // (each class's registers)
    uint32_t samplers = 0;     // (the sampler table's first slot)
};

/// A constant buffer of the stage, copied into the upload ring: c0 / c2 the driver's banks, c1 the program's own constants, c3..
/// its uniform buffers. false: the ring has no room (va 0: nothing bound there, a null view)

// doc: docs/d3d12.md#41-what-a-draw-copies
/// How many bytes of constant buffer `index` the stage reads: the IR's count, and a global fallback's descriptor words, which
/// are read past it (gpu/vk/vk_draw.cpp uniform_range). 0: no count (the whole buffer)
uint32_t cbuf_used(const Stage& st, uint32_t index) {
    const Shader::Info& info = st.info;
    uint32_t used = index < info.constant_buffer_used_sizes.size() ? info.constant_buffer_used_sizes[index] : 0;
    if (info.uses_global_memory)
        for (const auto& d : info.storage_buffers_descriptors)
            if (d.cbuf_index == index) used = std::max<uint32_t>(used, d.cbuf_offset + d.count * 16u);
    return used;
}

uint64_t home_frame;   // (the presents so far: a home's age)

/// (replay_mu) The last of each driver bank and stage the open list holds: its place in the upload ring and its bytes. A bank
/// of the same bindings takes that place again: a graphics stage's c2 is made from its textures, samplers and images and its
/// c0 from its storage buffers, so they stand while those do (State tex_gen, ssbo_gen); compute's, task's and mesh's while
/// nothing was bound anew (bind_gen, and compute's grid). One made again that comes out the same takes it too. The ring's
/// room goes back with the list that took it, so nothing is kept past a list (flushes)
struct BankCache {
    const State* s = nullptr;
    uint64_t gen = 0, list = ~0ull;
    D3D12_GPU_VIRTUAL_ADDRESS va = 0;
    uint32_t n = 0, grid[3]{};   // (n: the bytes made for gen, all of them checked)
    uint8_t bytes[kBankBytes];
};
BankCache bank_cache[2][kNvnStages];
int64_t st_banks_made = 0, st_banks_kept = 0, st_banks_same = 0;   // (rings_line's window)

/// A driver bank (c0 / c2) of the stage: as much as the stage reads of it, made from the bound state, or the open list's copy
/// (BankCache)
bool driver_bank(const State& s, const Stage& st, uint32_t index, D3D12_GPU_VIRTUAL_ADDRESS* va, uint32_t* size) {
    const int stage = std::clamp(st.nvn_stage, 0, kNvnStages - 1);
    const uint32_t n = std::clamp<uint32_t>((cbuf_used(st, index) + 15) & ~15u, 16, kBankBytes);
    BankCache& c = bank_cache[index == 2][stage];
    const uint64_t gen = stage > 4 ? s.bind_gen : index == 2 ? s.tex_gen[stage] : s.ssbo_gen[stage];
    const bool here = c.s == &s && c.list == flushes && c.n >= n &&
                      (stage != 5 || !std::memcmp(c.grid, s.grid, sizeof c.grid));
    if (here && gen && c.gen == gen) {
        st_banks_kept++;
        *va = c.va, *size = n;
        return true;
    }
    uint8_t bank[kBankBytes];   // (made in cached memory, then copied: the ring is write-combined)
    driver_bank_fill(s, (int)index, st.nvn_stage, bank, n);
    if (here && !std::memcmp(c.bytes, bank, n)) {   // (the same: kept for gen as far as checked)
        st_banks_kept++, st_banks_same++;
        c.gen = gen, c.n = n;
        *va = c.va, *size = n;
        return true;
    }
    uint8_t* p = upload_take((n + 255) & ~255u, 256, va);
    if (!p) return false;
    std::memcpy(p, bank, n);
    *size = n;
    st_banks_made++;
    c.s = &s, c.gen = gen, c.list = flushes, c.va = *va, c.n = n;
    std::memcpy(c.grid, s.grid, sizeof c.grid);
    std::memcpy(c.bytes, bank, n);
    return true;
}

// doc: docs/d3d12.md#41-what-a-draw-copies
/// (replay_mu) The open list's copies of the game's uniform buffers, by address and size (the Vulkan back end's ub_snap_slot,
/// RX_VK_UB_SNAP_DEDUP): a draw that binds a range a draw of the same list copied is given that copy, while no CPU write was
/// collected over it since (storage_written_since), no write of the op stream fell on it since (a uniform update, a buffer
/// copy or clear: cbuf_stream_write), no buffer copy, clear or event word of an earlier submit landed on it since (the
/// retirer makes those once the GPU passed the work before them, while later lists are recorded: cbuf_retired_note), and, in
/// a virtual pool, no page of it was mapped elsewhere since. By size as well as address: an address is bound with different
/// sizes (each stage's used size of it). The ring's room goes back with its list, so a copy is given within its list only
/// (flushes). In Castle Town's market 91 % of the uniform buffers' bytes were copied again in the same list
struct CbufCopy {
    uint64_t addr = 0, n = 0, list = ~0ull;
    size_t writes = 0;            // (the open list's stream writes when made or last checked: the ones after are looked at)
    uint32_t gen = 0, vmap = 0;   // (memory_generation and vmap_generation when made or last checked)
    uint64_t retired = 0;         // (retired_seq when made or last checked)
    D3D12_GPU_VIRTUAL_ADDRESS va = 0;
};
constexpr size_t kCbufCopies = 4096;          // (a list in the market binds a few thousand distinct ranges at most)
constexpr uint64_t kVirtualPools = 1ull << 40;   // (NVN's virtual pools, host/nvn_native.c VBASE: their pages move)
std::vector<CbufCopy> cbuf_copies;
std::vector<std::pair<uint64_t, uint64_t>> cbuf_writes;   // (the op stream's writes in the open list, lo and hi)
uint64_t cbuf_writes_list = ~0ull;
int64_t st_cbuf_asked = 0, st_cbuf_given = 0, st_cbuf_saved = 0;   // (rings_line's window)
int64_t st_cbuf_retired = 0;   // (copies not given again for a write the retirer made over them: rings_line's window)

// (any thread) The retirer's writes to guest memory, the last kRetiredWrites of them, numbered from 1 (retired_seq: the last)
struct RetiredWrite {
    uint64_t seq = 0, lo = 0, hi = 0;
};
constexpr uint64_t kRetiredWrites = 256;
std::mutex retired_mu;
RetiredWrite retired_writes[kRetiredWrites];
std::atomic<uint64_t> retired_seq{0};

/// (the retirer, once it made the write: d3d_replay.cpp apply) A buffer copy, clear or event word written to guest memory
/// once the GPU passed the work before it: the open lists' copies made before it over its bytes are not given again
void cbuf_retired_note(uint64_t dst, uint64_t n) {
    if (!n) return;
    std::lock_guard<std::mutex> g(retired_mu);
    const uint64_t s = retired_seq.load(std::memory_order_relaxed) + 1;
    retired_writes[s % kRetiredWrites] = {s, dst, dst + n};
    retired_seq.store(s, std::memory_order_release);
}

/// The op stream's writes to guest memory in the open list
std::vector<std::pair<uint64_t, uint64_t>>& cbuf_writes_now() {
    if (cbuf_writes_list != flushes) cbuf_writes_list = flushes, cbuf_writes.clear();
    return cbuf_writes;
}

/// A write of the op stream to guest memory (homes_stream_write): the copies made before it over its bytes are not given again
void cbuf_stream_write(uint64_t dst, uint64_t n) {
    if (n) cbuf_writes_now().push_back({dst, dst + n});
}

/// Whether the open list's copy still holds what its range holds now
bool cbuf_copy_stands(CbufCopy& e) {
    if (e.addr >= kVirtualPools && vmap_generation() != e.vmap) return false;
    if (const uint32_t g = memory_generation(); g != e.gen) {
        if (storage_written_since(e.addr, e.n, e.gen)) return false;
        e.gen = g;
    }
    const auto& w = cbuf_writes_now();
    if (w.size() - e.writes > 64) return false;   // (many since: copied again rather than looked through)
    for (size_t i = e.writes; i < w.size(); i++)
        if (w[i].first < e.addr + e.n && e.addr < w[i].second) return false;
    e.writes = w.size();
    if (const uint64_t r = retired_seq.load(std::memory_order_acquire); r != e.retired) {
        if (r - e.retired > kRetiredWrites) return false;   // (more than the ring keeps)
        std::lock_guard<std::mutex> g(retired_mu);
        for (uint64_t s = e.retired + 1; s <= r; s++) {
            const RetiredWrite& x = retired_writes[s % kRetiredWrites];
            if (x.seq != s || (x.lo < e.addr + e.n && e.addr < x.hi)) {   // (written over meanwhile, or over the range)
                st_cbuf_retired++;
                return false;
            }
        }
        e.retired = r;
    }
    return true;
}

/// The slot of (addr, n): *hit when it holds the open list's copy of the range and that copy stands; else the slot to fill
/// (null: 16 probes found neither the range nor a slot of another list)
CbufCopy* cbuf_copy_slot(uint64_t addr, uint64_t n, bool* hit) {
    *hit = false;
    if (cbuf_copies.empty()) cbuf_copies.resize(kCbufCopies);
    uint64_t h = (addr ^ n * 0x9E3779B97F4A7C15ull) * 0xBF58476D1CE4E5B9ull;
    h ^= h >> 31;
    for (size_t i = 0; i < 16; i++) {
        CbufCopy& e = cbuf_copies[(h + i) & (kCbufCopies - 1)];
        if (e.list != flushes) return &e;
        if (e.addr != addr || e.n != n) continue;
        *hit = cbuf_copy_stands(e);
        return &e;
    }
    return nullptr;
}

bool constant_buffer(const State& s, const Stage& st, uint32_t index, D3D12_GPU_VIRTUAL_ADDRESS* va, uint32_t* size) {
    *va = 0, *size = 0;
    if (index == 0 || index == 2) return driver_bank(s, st, index, va, size);
    if (index == 1) {
        if (st.c1.empty()) return true;
        const uint64_t n = std::min<uint64_t>(st.c1.size(), 65536);
        uint8_t* p = upload_take((n + 255) & ~255ull, 256, va);
        if (!p) return false;
        std::memcpy(p, st.c1.data(), n);
        *size = (uint32_t)n;
        return true;
    }
    if (index >= 3 && index < 3 + 16 && st.nvn_stage >= 0 && st.nvn_stage < kNvnStages) {
        const nvn_p_bind_buf& u = s.ubo[st.nvn_stage][index - 3];
        if (!u.addr) return true;
        const uint64_t bound = u.size ? std::min<uint64_t>(u.size, 65536) : 65536;
        const uint32_t used = cbuf_used(st, index);   // (as far as the stage reads)
        const uint64_t n = used ? std::min<uint64_t>(std::max<uint32_t>(used, 16), bound) : bound;
        bool hit = false;   // (the open list's copy of the range)
        CbufCopy* e = cbuf_copy_slot(u.addr, n, &hit);
        st_cbuf_asked++;
        if (hit) {
            st_cbuf_given++, st_cbuf_saved += (int64_t)n;
            *va = e->va, *size = (uint32_t)n;
        } else {
            uint8_t* p = upload_take((n + 255) & ~255ull, 256, va);
            if (!p) return false;
            const uint64_t retired = retired_seq.load(std::memory_order_acquire);   // (before the read: one landing during it counts)
            leave_cpu_read(u.addr, n);
            ub_read(u.addr, p, n);
            *size = (uint32_t)n;
            if (e && !hit) {
                e->addr = u.addr, e->n = n, e->list = flushes, e->va = *va, e->gen = memory_generation();
                e->vmap = u.addr >= kVirtualPools ? vmap_generation() : 0;
                e->writes = cbuf_writes_now().size();
                e->retired = retired;
            }
        }
        if (dlog) {
            float f[8]{};
            ub_read(u.addr, f, std::min<uint64_t>(sizeof f, n));
            char b[200];
            snprintf(b, sizeof b, " s%d c%u %#llx+%#llx%s (%g %g %g %g %g %g %g %g);", st.nvn_stage, index, (unsigned long long)u.addr,
                     (unsigned long long)u.size, hit ? " the list's copy" : "", f[0], f[1], f[2], f[3], f[4], f[5],
                     f[6], f[7]);
            *dlog += b;
        }
        return true;
    }
    if (index == lsvk::kGraphicsPushBank) {   // what the command buffer pushed for its draws
        const uint32_t n = std::clamp<uint32_t>((cbuf_used(st, index) + 15) & ~15u, 16, sizeof s.gfx_push.bytes);
        uint8_t* p = upload_take((n + 255) & ~255u, 256, va);
        if (!p) return false;
        std::memcpy(p, s.gfx_push.bytes, n);
        *size = n;
        return true;
    }
    return true;
}

// The bounce: a dispatch whose stage has atomics on storage buffers (Eden's float adds are compare-and-swap loops: DXIL has no
// float atomic add) runs each written storage buffer of a pool opened in place, bounce_cap() at most and overlapping no other of
// the stage, on a copy in VRAM, copied from the pool before it. In place, every try of a loop is a round trip across PCIe to
// system memory while thousands of waves contend for the same words: the game's luminance sums took 172 and 37 ms of a 230 ms frame
// so (docs/d3d12.md section 5).
//
// The copy stays live after its dispatch: the range's memory is the copy until it goes back to its pool (live_back). The next
// dispatches that bounce the range, and the storage buffers and indirect arguments inside it, use the copy; it goes back once
// something could reach the pool there instead (live_prepare): a storage buffer or indirect arguments over part of it, a stage
// with global memory that binds no storage buffer holding all of it (its pointers find a bound buffer first, and the pool
// through the page table else), the watches, and the end of the open list: the CPU learns what the GPU did from the lists'
// fences, so whatever waits for one finds the pools as the GPU left them (draws_list_closing).
// At the save the same ranges were bounced up to 9 times in a row, copied in and back each time: 39 MB each way a frame, 12.4
// ms of the GPU's 45. The copy back writes the range whole: a word the CPU wrote in it meanwhile is lost (the game writes what
// the GPU uses once its fence passed). RX_D3D12_LIVE_BOUNCE=0: back after each dispatch

/// A range of guest memory whose live copy is in the bounce ring (no D3D12 here: gpu/d3d12/tests/test_d3d12_live_bounce.py runs it)
struct LiveRange {
    uint64_t lo, hi;     // (the range in guest memory)
    void* pool;          // (its pool's buffer)
    uint64_t pool_off;   // (lo's offset in it)
    uint64_t at;         // (its copy's offset in buf)
    void* buf = nullptr;   // (the copy's buffer: null the bounce ring, else the homes')
    bool dirty = true;     // (a view of it was written, or may have been: it goes back to its pool)
    bool fresh = false;    // (made live for the draw being taken: it stays live past a list sent on the way (copy_split),
                           // the take made again on the next list uses it; live_settle once the draw is drawn or left out)
};

/// The live copies: no two over the same byte
struct LiveSet {
    std::vector<LiveRange> v;

    /// The live copy that holds all of [lo, hi), or null
    const LiveRange* holding(uint64_t lo, uint64_t hi) const {
        for (const LiveRange& r : v)
            if (r.lo <= lo && hi <= r.hi) return &r;
        return nullptr;
    }
    LiveRange* holding(uint64_t lo, uint64_t hi) {
        for (LiveRange& r : v)
            if (r.lo <= lo && hi <= r.hi) return &r;
        return nullptr;
    }
    /// A new live copy of [lo, hi): false when one is over part of it already (live_prepare sends those back first)
    bool add(const LiveRange& r) {
        for (const LiveRange& o : v)
            if (o.lo < r.hi && r.lo < o.hi) return false;
        v.push_back(r);
        return true;
    }
    /// The copies over any of [lo, hi) taken out into out (their copies back are the caller's)
    void take_over(uint64_t lo, uint64_t hi, std::vector<LiveRange>* out) {
        take_if([&](const LiveRange& r) { return r.lo < hi && lo < r.hi; }, out);
    }
    /// The copies over part of [lo, hi) and not holding all of it, taken out
    void take_part(uint64_t lo, uint64_t hi, std::vector<LiveRange>* out) {
        if (!holding(lo, hi)) take_over(lo, hi, out);
    }
    /// Whether every copy is clean: its pool holds the same bytes, so a pointer that reads the pool reads what the copy has
    bool clean() const {
        for (const LiveRange& r : v)
            if (r.dirty) return false;
        return true;
    }
    /// The copies that none of held's ranges (lo, hi) holds all of, taken out. keep_clean: but for the clean ones (the program
    /// writes none of them). keep_fresh: but for the fresh clean ones (a mesh draw's own, back right after it: bounce_mesh)
    void take_unheld(const std::vector<std::pair<uint64_t, uint64_t>>& held, std::vector<LiveRange>* out, bool keep_clean = false,
                     bool keep_fresh = false) {
        take_if([&](const LiveRange& r) {
            if ((keep_clean || (keep_fresh && r.fresh)) && !r.dirty) return false;
            for (const auto& h : held)
                if (h.first <= r.lo && r.hi <= h.second) return false;
            return true;
        }, out);
    }
    template <class F>
    void take_if(F&& which, std::vector<LiveRange>* out) {
        size_t kept = 0;
        for (size_t i = 0; i < v.size(); i++) {
            if (which(v[i])) out->push_back(v[i]);
            else v[kept++] = v[i];
        }
        v.resize(kept);
    }
};

// The bounce's homes: a range's copy in VRAM stays when its live copy goes back to the pool, so the next draw or dispatch with a
// storage buffer inside the range takes it again before its views are bound (home_take, from live_prepare), with only the pages
// the CPU wrote since copied in (memory_written_runs). At the save the game turns between 2 or 3 sets of the buffers its atomics write, 55 ranges and 60 MB a
// frame, all of them bounced in one of the 3 frames before; of the 69 MB copied in a frame, the CPU had written 0.12 MB since
// the range's copy before. A home is the range's memory only while it is live (LiveSet): out of the open list the pool holds
// all of it, the home all but the pages the CPU wrote since its generation. A storage buffer written in place over part of a
// home gives the home up (the pool changes under it). RX_D3D12_BOUNCE_HOMES=<MB> (256; 0: none, the bounce ring alone)

/// VRAM for the homes: blocks taken first fit, each given back once the GPU passed the last list that used it (no D3D12 here:
/// gpu/d3d12/tests/test_d3d12_bounce_homes.py runs it)
struct HomeHeap {
    static constexpr uint64_t kNo = ~0ull, kAlign = 256;
    uint64_t size = 0;
    std::map<uint64_t, uint64_t> free;               // (offset: bytes; kAlign multiples, no two touching)
    std::vector<std::array<uint64_t, 3>> pending;    // (timeline value, offset, bytes): free once the GPU passed the value

    void reset(uint64_t n) {
        size = n & ~(kAlign - 1), free.clear(), pending.clear();
        if (size) free[0] = size;
    }
    /// n bytes: their offset, or kNo
    uint64_t take(uint64_t n) {
        n = (n + kAlign - 1) & ~(kAlign - 1);
        for (auto it = free.begin(); it != free.end(); ++it) {
            if (it->second < n) continue;
            const uint64_t at = it->first, left = it->second - n;
            free.erase(it);
            if (left) free[at + n] = left;
            return at;
        }
        return kNo;
    }
    /// n bytes at `at` given back once the GPU passed `value`
    void give(uint64_t at, uint64_t n, uint64_t value) { pending.push_back({value, at, (n + kAlign - 1) & ~(kAlign - 1)}); }
    /// What the GPU passed (done) free again
    void reclaim(uint64_t done) {
        size_t kept = 0;
        for (size_t i = 0; i < pending.size(); i++) {
            if (pending[i][0] > done) pending[kept++] = pending[i];
            else put(pending[i][1], pending[i][2]);
        }
        pending.resize(kept);
    }
    void put(uint64_t at, uint64_t n) {   // (joined to the free blocks it touches)
        auto next = free.lower_bound(at);
        if (next != free.end() && at + n == next->first) n += next->second, next = free.erase(next);
        if (next != free.begin()) {
            const auto prev = std::prev(next);
            if (prev->first + prev->second == at) {
                prev->second += n;
                return;
            }
        }
        free[at] = n;
    }
};

/// A range's home (no D3D12 here)
struct Home {
    uint64_t lo, hi;      // (the range in guest memory)
    void* pool;           // (its pool's buffer)
    uint64_t pool_off;    // (lo's offset in it)
    uint64_t at;          // (its offset in the homes' buffer)
    uint32_t gen = 0;     // (the CPU's writes the collections stamped up to this generation are in it)
    uint64_t busy = 0;    // (the timeline value of the last list that used it)
    uint64_t used = 0;    // (the frame that last took it)
    bool live = false;    // (a live copy of the open list's)
    bool left = false;    // (RX_D3D12_BACK_LEAVE: part of it went to the pool's mirror alone. Its shadow still has what the pool
                          // has there, so the two compared give the words to send back; never dropped so but with its pool)
    bool retire = false;  // (left, and used by nothing for long: back to its pool at the next chance, leave_flush)
    uint64_t twin = 0;    // (twin_gen when the page table's twin gave the mirror over all of it: twin_mirrored)
};

/// The homes: no two over the same byte (no D3D12 here: gpu/d3d12/tests/test_d3d12_bounce_homes.py runs it)
struct HomeSet {
    std::map<uint64_t, Home> m;   // (by lo)
    HomeHeap heap;
    size_t lefts = 0;             // (the homes left)
    size_t retires = 0;           // (those of them to retire: leave_flush asks before every draw, too often to walk m)

    void set_left(Home& h, bool left) {
        if (h.left != left) lefts += left ? 1 : -1;
        set_retire(h, false), h.left = left;
    }
    void set_retire(Home& h, bool retire) {
        if (h.retire != retire) retires += retire ? 1 : -1;
        h.retire = retire;
    }
    /// The homes left over any of [lo, hi): their lo
    std::vector<uint64_t> left_over(uint64_t lo, uint64_t hi) const {
        std::vector<uint64_t> out;
        if (!lefts) return out;
        out = over(lo, hi);
        out.erase(std::remove_if(out.begin(), out.end(), [&](uint64_t k) { return !m.at(k).left; }), out.end());
        return out;
    }
    /// The home that holds all of [lo, hi), or null
    Home* holding(uint64_t lo, uint64_t hi) {
        auto it = m.upper_bound(lo);
        if (it == m.begin()) return nullptr;
        --it;
        return hi <= it->second.hi ? &it->second : nullptr;   // (it->first <= lo)
    }
    /// The homes over any of [lo, hi): their lo
    std::vector<uint64_t> over(uint64_t lo, uint64_t hi) const {
        std::vector<uint64_t> out;
        auto it = m.upper_bound(lo);
        if (it != m.begin()) --it;
        for (; it != m.end() && it->first < hi; ++it)
            if (lo < it->second.hi) out.push_back(it->first);
        return out;
    }
    /// The home at lo given up, its room back once the GPU passed its last list (not a live one)
    void drop(uint64_t lo) {
        const auto it = m.find(lo);
        if (it == m.end() || it->second.live) return;
        set_left(it->second, false);
        heap.give(it->second.at, it->second.hi - it->second.lo, it->second.busy);
        m.erase(it);
    }
    /// A new home for [lo, hi), over no other, its room taken: while there is none, the home used least lately that is not live
    /// and that the GPU passed (done) gives up its own. Null: no room
    Home* make(uint64_t lo, uint64_t hi, void* pool, uint64_t pool_off, uint64_t frame, uint64_t done) {
        if (!heap.size || hi <= lo || hi - lo > heap.size || !over(lo, hi).empty()) return nullptr;
        for (;;) {
            heap.reclaim(done);
            const uint64_t at = heap.take(hi - lo);
            if (at != HomeHeap::kNo) {
                Home& h = m[lo];
                h = Home{lo, hi, pool, pool_off, at};
                h.used = frame;
                return &h;
            }
            const Home* victim = nullptr;
            for (const auto& [k, h] : m)
                if (!h.live && !h.left && h.busy <= done && (!victim || h.used < victim->used)) victim = &h;
            if (!victim) return nullptr;
            drop(victim->lo);
        }
    }
    /// The homes no frame took in the last `keep` given up
    void stale(uint64_t frame, uint64_t keep) {
        std::vector<uint64_t> old;
        for (auto& [lo, h] : m)
            if (h.left) set_retire(h, h.used + keep < frame);   // (its pool's bytes first)
            else if (!h.live && h.used + keep < frame) old.push_back(lo);
        for (uint64_t lo : old) drop(lo);
    }
};

HomeSet homes;      // (replay_mu)

/// RX_D3D12_BOUNCE_HOMES=<MB>: the homes' VRAM (256; 0: none. With them the game crashes now and then soon after a teleport,
/// docs/d3d12.md section 5)
uint64_t homes_bytes() {
    static const uint64_t n = (uint64_t)std::clamp(env_int("RX_D3D12_BOUNCE_HOMES", 256), 0, 4096) << 20;
    return n;
}

void homes_made(uint64_t bytes) { homes.heap.reset(bytes); }

/// RX_D3D12_BOUNCE_KEEP=0: a home is given up as its live copy goes back (its room free once the GPU passed the list), so what
/// one list left in it reaches no later one
bool homes_kept() {
    static const bool on = env_int("RX_D3D12_BOUNCE_KEEP", 1) != 0;
    return on;
}

LiveSet live;       // (replay_mu) the open list's live copies
/// Whether a live copy a view wrote is over any of [lo, hi): the pool there is not what the GPU wrote (a clean one's is)
bool live_over(uint64_t lo, uint64_t hi) {
    for (const LiveRange& r : live.v)
        if (r.dirty && r.lo < hi && lo < r.hi) return true;
    return false;
}
bool bounce_here;   // (storage_view may bounce: a dispatch's tables are being taken)
// (a draw's, this program's: storage_view may bounce into a home, and the copies made live for it are fresh until it is drawn
// or left out (live_settle); null: none)
const Program* bounce_draw;
// (RX_D3D12_MESH_BOUNCE; with bounce_draw: a mesh draw's) its written copies go back right after it (MeshBounce). Until then the
// pools hold what they held as it began, which is what its stages' global loads read: they need no search for these copies
bool bounce_mesh;
constexpr uint64_t kMeshBounceCap = 1ull << 20;   // (a buffer a mesh draw bounces, at most: each draw's is compared whole as it goes back)
int fresh_n;   // (the live copies made fresh since the last live_settle)
int64_t live_back_bytes, live_in_bytes;   // (rings_line's window: the bytes copied back, and in)
int64_t st_diffed_bytes;   // (rings_line's window: the bytes back_diffs compared)

/// RX_D3D12_LIVE_BOUNCE: 1 the copies stay live (above); 0 each goes back after its dispatch; 2 (to measure) live, and global
/// memory sends none back
int live_mode() {
    static const int m = std::clamp(env_int("RX_D3D12_LIVE_BOUNCE", 1), 0, 2);
    return m;
}

/// A storage buffer bounced, at most (RX_D3D12_BOUNCE_CAP_MB, 16): a larger one stays in place. At the save the dispatches
/// whose atomics write 6 to 15 MB took 15 ms of the GPU's 42 in place and under 1 on their copies, which took 11 ms more:
/// 37 ms, 21.4 fps against 19.7 at 4 MB
uint64_t bounce_cap() {
    static const uint64_t cap = (uint64_t)std::clamp(env_int("RX_D3D12_BOUNCE_CAP_MB", 16), 0, 128) << 20;
    return cap;
}

/// The buffer that holds a live copy
ID3D12Resource* copy_buf(const LiveRange& r) { return r.buf ? static_cast<ID3D12Resource*>(r.buf) : bounce_buf.get(); }

// (below) The homes in out a view wrote compared with their shadows on the GPU, and the words that differ written to their pools;
// diffed[i]: out[i] went back so. back_diff_ready: the comparison's pipeline and the shadows made (once, before the first home)
void back_diffs(ID3D12GraphicsCommandList* l, const std::vector<LiveRange>& out, std::vector<uint8_t>& diffed);
void homes_moved();                      // (the homes on buffers that are their pools' no more, given up)
void leave_collected(uint32_t before);   // (RX_D3D12_BACK_LEAVE: the CPU's writes a collection found, noted)
bool leave_wanted();
void leave_invalidated(uint64_t lo, uint64_t n, const char* who);
void leave_given_back(uint64_t lo, uint64_t hi);
void leave_line();                       // (RX_D3D12_BACK_LEAVE: its line every 600 presents)
bool back_diff_ready();

/// (a home's copy in, or its copy back whole, just recorded) [at, at + n) of the homes' buffer copied to the same place in their
/// shadows: the home as its pool has it
void shadow_copy(ID3D12GraphicsCommandList* l, uint64_t at, uint64_t n) {
    if (!shadow_buf) return;
    BarrierBatch bb;
    bb.add(l, home_buf.get(), D3D12_RESOURCE_STATE_COPY_SOURCE);
    bb.add(l, shadow_buf.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    bb.send(l);
    l->CopyBufferRegion(shadow_buf.get(), at, home_buf.get(), at, n);
}

/// The live copies in out back to their pools, those whose views were written: a home compared with its shadow, as far as the
/// views changed it (back_diffs), the others copied there whole, with one transition of each copy's buffer for them all; the
/// pools left as unordered access again (the page table's pointers reach them with no transition of their own), the copies'
/// buffers too (other copies still live). Their homes stay, no longer live. l: the open list, or null when none of out was
/// written (nothing is recorded then)
void live_back(ID3D12GraphicsCommandList* l, std::vector<LiveRange>& out) {
    if (out.empty()) return;
    static std::vector<uint8_t> diffed;   // (replay_mu) each of out: compared, not copied whole
    diffed.assign(out.size(), 0);
    bool dirty = false;
    for (const LiveRange& r : out) dirty |= r.dirty;
    if (dirty) {
        if (mirrors_wanted())   // (the VRAM mirrors: what goes back is GPU work's)
            for (const LiveRange& r : out)
                if (r.dirty) mark_back(r.lo, r.hi);
        diag_aside("the bounce: copies back to the pools");
        back_diffs(l, out, diffed);
        BarrierBatch bb;
        for (size_t i = 0; i < out.size(); i++)
            if (out[i].dirty && !diffed[i]) {
                bb.add(l, copy_buf(out[i]), D3D12_RESOURCE_STATE_COPY_SOURCE);
                bb.add(l, static_cast<ID3D12Resource*>(out[i].pool), D3D12_RESOURCE_STATE_COPY_DEST);
                if (ID3D12Resource* m = back_mirror_of(static_cast<ID3D12Resource*>(out[i].pool), out[i].pool_off, out[i].hi - out[i].lo))
                    bb.add(l, m, D3D12_RESOURCE_STATE_COPY_DEST);
            }
        bb.send(l);
        for (size_t i = 0; i < out.size(); i++) {
            const LiveRange& r = out[i];
            if (!r.dirty || diffed[i]) continue;
            ID3D12Resource* pool = static_cast<ID3D12Resource*>(r.pool);
            l->CopyBufferRegion(pool, r.pool_off, copy_buf(r), r.at, r.hi - r.lo), list_copied();
            if (ID3D12Resource* m = back_mirror_of(pool, r.pool_off, r.hi - r.lo))
                l->CopyBufferRegion(m, r.pool_off, copy_buf(r), r.at, r.hi - r.lo);
            if (r.buf) shadow_copy(l, r.at, r.hi - r.lo);   // (its shadow: what went back)
            live_back_bytes += (int64_t)(r.hi - r.lo);
        }
        for (size_t i = 0; i < out.size(); i++)
            if (out[i].dirty && !diffed[i]) {
                bb.add(l, static_cast<ID3D12Resource*>(out[i].pool), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                bb.add(l, copy_buf(out[i]), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                if (ID3D12Resource* m = back_mirror_of(static_cast<ID3D12Resource*>(out[i].pool), out[i].pool_off, out[i].hi - out[i].lo))
                    bb.add(l, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            }
        bb.send(l);
        diag_aside_end();
    }
    for (size_t i = 0; i < out.size(); i++) {   // (its home: the pool's again, busy until this list has run)
        const LiveRange& r = out[i];
        if (!r.buf) continue;
        Home* h = homes.holding(r.lo, r.hi);
        if (!h || h->lo != r.lo) continue;
        h->live = false;
        h->busy = dev.signaled + 1;   // (the open list's value: cmd_flush signals it)
        // (copied whole: the pool is the home now, but for what the CPU writes after. Compared: the pool keeps what the CPU wrote
        // since the take in the words the views left, which the home does not have: the take's generation stays, and the next
        // take copies those pages in)
        if (r.dirty && !diffed[i]) h->gen = memory_generation();
        if (!homes_kept()) homes.drop(r.lo);
    }
    out.clear();
}

/// The homes on: VRAM for them, and the CPU's writes seen
bool homes_on() { return homes.heap.size && home_buf && memory_watched(); }

/// The parts `runs` of a home copied in from its pool, its shadow's too: the two are then as the pool has them there
void home_pages_in(ID3D12GraphicsCommandList* l, Home& h, const std::vector<std::pair<uint64_t, uint64_t>>& runs) {
    if (runs.empty()) return;
    ID3D12Resource* pool = static_cast<ID3D12Resource*>(h.pool);
    diag_aside("the bounce: copies into VRAM");
    BarrierBatch bb;
    bb.add(l, pool, D3D12_RESOURCE_STATE_COPY_SOURCE);
    bb.add(l, home_buf.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    bb.send(l);
    for (const auto& [a, b] : runs) {
        l->CopyBufferRegion(home_buf.get(), h.at + (a - h.lo), pool, h.pool_off + (a - h.lo), b - a), list_copied();
        live_in_bytes += (int64_t)(b - a);
    }
    for (const auto& [a, b] : runs) shadow_copy(l, h.at + (a - h.lo), b - a);
    bb.add(l, home_buf.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.add(l, pool, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.send(l);
    diag_aside_end();
}

/// A home that is not live made a live copy (replay_mu; live_prepare), the pages the CPU wrote since its generation copied in.
/// Its live copy, or null: a live copy over part of it (none: those over a home are made after it gives up the homes they
/// overlap, by the storage buffers written in place there, and homes after the live copies over them went back). l: the open
/// list, or null: asked for here only when the take records something (a mesh batch waiting stays so otherwise: most takes
/// copy nothing in, 83 % of the batches' ends at the save spot on 2026-11-21 before)
LiveRange* home_take(ID3D12GraphicsCommandList* l, Home& h) {
    for (const LiveRange& r : live.v)
        if (r.lo < h.hi && h.lo < r.hi) return nullptr;
    std::vector<std::pair<uint64_t, uint64_t>> runs;
    memory_written_runs(h.lo, h.hi - h.lo, h.gen, &runs);
    if (!runs.empty() && !l && !(l = cmd())) return nullptr;
    home_pages_in(l, h, runs);
    if (!live.add({h.lo, h.hi, h.pool, h.pool_off, h.at, home_buf.get(), false, bounce_draw != nullptr})) return nullptr;
    fresh_n += bounce_draw != nullptr;
    h.gen = memory_generation(), h.live = true, h.used = home_frame;
    return &live.v.back();
}

/// Every live copy back to its pool but the fresh ones: a draw's, taken again on the next list when this one is sent on the
/// way (copy_split, a ring full), which finds them live. Sent back, a copy the draw's copies in made would be made again on
/// the next list, which would then be sent too, four times, and the draw left out
void live_back_all(ID3D12GraphicsCommandList* l) {
    if (live.v.empty()) return;
    std::vector<LiveRange> out;
    if (!fresh_n) out.swap(live.v);
    else live.take_if([](const LiveRange& r) { return !r.fresh; }, &out);
    live_back(l, out);
}

/// (a draw's end, drawn or left out) The copies made fresh for it are like the others again: they go back at the list's end. Its
/// views wrote them only when it was drawn (a fresh copy is written by no draw or dispatch before)
void live_settle(bool drawn) {
    if (!fresh_n) return;
    fresh_n = 0;
    for (LiveRange& r : live.v)
        if (r.fresh) r.fresh = false, r.dirty = r.dirty && drawn;
}

int64_t st_bounced, st_bounced_draws, st_bounced_mesh;

/// (RX_D3D12_MESH_BOUNCE) Whether a mesh draw's stages run the buffers they write from VRAM: its task or mesh stage writes a
/// storage buffer. A stage that stores global memory (a global atomic is such a store) is let through at 2, not at 1: its stores
/// search the storage buffers its stage binds first (spirv_emit_context.cpp define_body), so one inside a bounced buffer reaches
/// the copy, and one outside it memory the copy going back does not touch (bounce_alone: no other view overlaps it). Not with
/// RX_VK_FOLLOW_STORES, with which every stage's stores may reach the pool through the page table
bool mesh_bounces(const Program& p) {
    const int mode = list_switches().mesh_bounce;
    if (mode <= 0 || !homes_on()) return false;
    static const bool follow_stores = env_on("RX_VK_FOLLOW_STORES");
    bool writes = false;
    for (const std::vector<Stage>* stages : {&p.stages, &p.mesh_cs})
        for (const Stage& st : *stages) {
            if (st.info.stores_global_memory && (mode < 2 || follow_stores)) return false;
            if (stages == &p.mesh_cs && st.storage_atomics)
                for (const auto& d : st.info.storage_buffers_descriptors) writes |= d.is_written;
        }
    return writes;
}

/// (RX_D3D12_MESH_BOUNCE) A mesh draw's bounce, from before its live_prepare to its every way out. The copies made live for it are
/// fresh, as a draw's; recorded, those its stages wrote go back at once: a mesh draw's stages with global memory do not bind
/// them, so the next one would send them back in any case, and none after it searches for them
struct MeshBounce {
    const bool on;
    bool recorded = false;   // (the draw is on the list)
    explicit MeshBounce(const Program& p) : on(mesh_bounces(p)) {
        if (!on) return;
        cmd();   // (the mesh batch waiting recorded first, as before any mesh draw that writes: its members bind copies this one may write)
        bounce_draw = &p, bounce_mesh = true;
    }
    ~MeshBounce() {
        if (!on) return;
        bounce_draw = nullptr, bounce_mesh = false;
        static std::vector<LiveRange> out;
        out.clear();
        if (recorded) live.take_if([](const LiveRange& r) { return r.fresh && r.dirty; }, &out);
        live_settle(recorded);
        if (out.empty()) return;
        if (ID3D12GraphicsCommandList* l = cmd()) live_back(l, out);
    }
    MeshBounce(const MeshBounce&) = delete;
    MeshBounce& operator=(const MeshBounce&) = delete;
};

/// A storage buffer's range in guest memory (element k of descriptor d), from the 16-byte aligned base the translated shader
/// addresses it from (HostTranslateInfo::min_ssbo_alignment); false: none bound
bool storage_range(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k, uint64_t* addr,
                   uint64_t* size) {
    const uint32_t off = d.cbuf_offset + k * 16;
    *addr = stage_cbuf_word(s, st, d.cbuf_index, off) | (uint64_t)stage_cbuf_word(s, st, d.cbuf_index, off + 4) << 32;
    *size = stage_cbuf_word(s, st, d.cbuf_index, off + 8);
    return *addr != 0;
}

/// (gpu/vk/vk_draw.cpp, the same rules for the same entries) A storage buffer table's entry that is a bare pointer (its size word
/// 0, as the game's culling setup keeps them), or a pointer argument of a program whose accesses pick among pointers at run time
/// (Info::native_global_bounds: the word after it is no NVN size, unless it looks like one): bound to its pool's end, kBareWritten
/// at most when the shader writes it (the culling passes' group counts), else kBareTableRead for a table's entry (the game's froxel
/// fog finds its light probes ~130 MB past one) and kBareArgRead for an argument. The shaders take the binding's length as the
/// end. *bare: the size is a guess past the real buffer (the mesh pointer table's regions too)
void storage_bare(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k, uint64_t addr,
                  uint64_t* size, bool* bare) {
    *bare = d.cbuf_index == 0 && d.cbuf_offset == 0x880 && d.count == 3;
    const bool table = d.count > 1 && !*size;
    const bool arg = st.info.native_global_bounds && d.count == 1 && d.cbuf_index != 0;
    if ((!table && !arg) || !addr || (addr & 3)) return;
    const uint64_t end = pool_end(addr);
    if (end <= addr) return;
    const uint32_t off = d.cbuf_offset + k * 16;
    if (arg && *size && !stage_cbuf_word(s, st, d.cbuf_index, off + 12) && *size <= end - addr) return;   // (a size, it seems)
    *size = std::min<uint64_t>(end - addr, d.is_written ? kBareWritten : table ? kBareTableRead : kBareArgRead) & ~3ull;
    *bare = true;
}

/// A storage buffer's range as it is bound: storage_range's, a bare pointer's to its pool's end (storage_bare). false: nothing is
/// bound (none named, or a table's entry past its end: whatever the constant buffer holds there, bound only when it looks like a
/// buffer, as on Vulkan)
bool storage_bound(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k, uint64_t* addr,
                   uint64_t* size, bool* bare) {
    if (!storage_range(s, st, d, k, addr, size)) return false;
    storage_bare(s, st, d, k, *addr, size, bare);
    return d.count == 1 || (*size && *size <= (256ull << 20) && host->gpu_guest(*addr & ~15ull));
}

/// No other storage buffer of the stage overlaps [lo, hi): a bounced one's stores would not reach the other's view. A draw's
/// (bounce_draw): none of any stage of its program, and no other stage with global memory, whose pointers would reach the pool
/// (a mesh draw's may: they read there what it held as the draw began, bounce_mesh, and none stores into the copy's range there,
/// mesh_bounces)
bool bounce_alone(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& self, uint32_t self_k, uint64_t lo,
                  uint64_t hi) {
    const auto alone_in = [&](const Stage& t) {
        for (const auto& d : t.info.storage_buffers_descriptors)
            for (uint32_t k = 0; k < std::max(1u, d.count); k++) {
                uint64_t addr = 0, size = 0;
                bool bare = false;
                if ((&d == &self && k == self_k) || !storage_bound(s, t, d, k, &addr, &size, &bare)) continue;
                if ((addr & ~15ull) < hi && lo < addr + std::max<uint64_t>(size, 1)) return false;
            }
        return true;
    };
    if (!bounce_draw) return alone_in(st);
    for (const Stage& t : bounce_draw->stages)
        if (!alone_in(t) || (&t != &st && t.info.uses_global_memory && !bounce_mesh)) return false;
    for (const Stage& t : bounce_draw->mesh_cs)
        if (!alone_in(t)) return false;
    return true;
}

/// A storage buffer's words in place: from its 16-byte aligned base, `bytes` from there (a size past its pool's end, avail: to
/// the end; a raw view's elements are at most 2^27)
uint64_t inplace_words(uint64_t bytes, uint64_t avail) {
    const uint64_t n = std::max<uint64_t>((bytes + 3) & ~3ull, 16);
    return std::max<uint64_t>(std::min<uint64_t>(std::min(n, avail) / 4, 1ull << 27), 1);
}

/// The range of guest memory storage_view binds in place for element k of descriptor d, [lo, hi); false: none in place
bool inplace_range(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k, uint64_t* lo,
                   uint64_t* hi) {
    uint64_t addr = 0, size = 0, offset = 0, avail = 0;
    bool bare = false;
    if (!storage_bound(s, st, d, k, &addr, &size, &bare)) return false;
    const uint64_t base = addr & ~15ull;
    if (!inplace_buffer(base, &offset, &avail)) return false;
    *lo = base, *hi = base + inplace_words(size + (addr - base), avail) * 4;
    return true;
}

/// Before a draw or a dispatch takes its views (replay_mu): the homes holding all of a storage buffer it binds in place go live
/// (home_take), then the live copies it must find in their pools go back there. Those over part of a storage buffer it binds in
/// place, or of its indirect arguments [args, args + args_n); those that a stage with global memory binds no storage buffer
/// holding all of (RX_D3D12_LIVE_BOUNCE=2: none of these), but for the clean copies where the program writes no storage
/// buffer: the pool holds the same bytes, and the draw's other stage reads the copy in VRAM, not the pool across PCIe. A
/// clean copy kept from an earlier draw is taken again once the CPU's writes were collected since. Its views inside a live
/// copy then use the copy (storage_view), and the others overlap none. A home goes live here only: taken for one view in storage_view, its range could be over part of a view the program took before, which would then
/// be bound to the pool while the copy is that memory
void live_prepare(const State& s, const Program& p, uint64_t args, uint64_t args_n) {
    homes_moved();
    mirror_syncs();   // (before any of its reads takes a mirror, through a view or a pointer)
    if (mirrors_wanted()) {   // (the VRAM mirrors: what the program writes, marked before any of its views reads a mirror)
        const auto mark = [&](const Stage& st) {
            for (const auto& d : st.info.storage_buffers_descriptors) {
                if (!d.is_written && !st.info.stores_global_memory) continue;   // (as storage_view: what it may store through)
                for (uint32_t k = 0; k < std::min(std::max(1u, d.count), 64u); k++) {
                    uint64_t lo = 0, hi = 0;
                    if (inplace_range(s, st, d, k, &lo, &hi)) mark_view(st, d, k, lo, hi, p.key);
                }
            }
        };
        for (const Stage& st : p.stages) mark(st);
        for (const Stage& st : p.mesh_cs) mark(st);
    }
    if (args_n) leave_yield(args, args + args_n);   // (read from the pool, or from a live copy, which this leaves as it is)
    const bool takes = !homes.m.empty() && homes_on();
    if (live.v.empty() && !takes) return;
    // (the open list asked for only where a home goes live with pages copied in, or a written copy goes back: a mesh batch
    // waiting stays so otherwise)
    ID3D12GraphicsCommandList* l = nullptr;
    static std::vector<std::array<uint64_t, 3>> views;   // (lo, hi, its stage's number)
    static std::vector<uint8_t> global;                  // (each stage: global memory whose pointers reach the pools)
    views.clear(), global.clear();
    bool writes = false;   // (a stage may store through a storage buffer it binds: the clean copies go back as the written ones)
    const auto stage = [&](const Stage& st) {
        for (size_t i = 0; i < st.info.storage_buffers_descriptors.size() && i < st.ssbo_reg.size(); i++) {
            const uint16_t reg = st.ssbo_reg[i];
            if (reg == Stage::kNoReg) continue;
            const auto& d = st.info.storage_buffers_descriptors[i];
            for (uint32_t k = 0; k < std::max(1u, d.count) && reg + k < st.count[kUav]; k++) {
                uint64_t lo = 0, hi = 0;
                if (inplace_range(s, st, d, k, &lo, &hi)) views.push_back({lo, hi, global.size()});
            }
            writes |= d.is_written;
        }
        writes |= st.info.stores_global_memory;
        global.push_back(st.info.uses_global_memory && live_mode() != 2);
    };
    for (const Stage& st : p.stages) stage(st);
    for (const Stage& st : p.mesh_cs) stage(st);
    static std::vector<LiveRange> old;   // (a clean copy older than the CPU's last writes: back with nothing recorded, and taken again)
    if (takes)   // (the rules below send it back when they must)
        for (const auto& v : views) {
            Home* h = homes.holding(v[0], v[1]);
            if (!h) continue;
            if (const LiveRange* r = h->live && h->gen != memory_generation() ? live.holding(v[0], v[1]) : nullptr;
                r && !r->dirty && !r->fresh) {
                old.clear();
                live.take_over(h->lo, h->hi, &old);
                live_back(nullptr, old);
            }
            if (!h->live) home_take(l, *h);   // (l null: it asks for the list when it copies)
        }
    if (bounce_mesh)   // (a home's clean copy an earlier draw left live is this draw's as well: its pool holds the same bytes)
        for (const auto& v : views)
            if (LiveRange* r = live.holding(v[0], v[1]); r && r->buf && !r->dirty && !r->fresh) r->fresh = true, fresh_n++;
    if (live.v.empty()) return;
    // (kept, as views and global: made for each draw while a copy was live, they were 4 allocations a draw)
    static std::vector<LiveRange> out;                       // (the copies sent back)
    static std::vector<std::pair<uint64_t, uint64_t>> held;   // (a stage's views)
    out.clear();
    if (args_n) live.take_part(args, args + args_n, &out);
    for (const auto& v : views) live.take_part(v[0], v[1], &out);
    const bool keep = !writes;
    for (size_t g = 0; g < global.size() && !(keep && live.clean()); g++) {
        if (!global[g]) continue;
        held.clear();
        for (const auto& v : views)
            if (v[2] == g) held.push_back({v[0], v[1]});
        live.take_unheld(held, &out, keep, bounce_mesh);
    }
    if (out.empty()) return;
    bool written = false;   // (none: they go back with nothing recorded, live_back)
    for (const LiveRange& r : out) written |= r.dirty;
    if (!written || l || (l = cmd())) live_back(l, out);
}

/// Indirect arguments at [addr, addr + n): from the live copy that holds them, when one does (live_prepare sent back any over
/// part of them)
void live_source(uint64_t addr, uint64_t n, ID3D12Resource** src, uint64_t* off) {
    if (const LiveRange* r = live.holding(addr, addr + n)) *src = copy_buf(*r), *off = r->at + (addr - r->lo);
}

/// The views made in place since work_report's last line, added to kWorkInplace in one go there (inplace_flush): a work_add a
/// view took work_mu 150 000 times a second in Zora's River. One view in 16 is timed, its time counted for 16 (two clock reads
/// a view were a tenth of the views' time)
struct {
    int64_t n = 0, ns = 0, longest = 0, bytes = 0;
} inplace_tally;   // (replay_mu)
bool inplace_timed() { return (inplace_tally.n & 15) == 0; }
void inplace_count(int64_t ns, int64_t bytes) {   // (ns < 0: not timed)
    inplace_tally.n++, inplace_tally.bytes += bytes;
    if (ns >= 0) inplace_tally.ns += 16 * ns, inplace_tally.longest = std::max(inplace_tally.longest, ns);
}

// doc: docs/d3d12.md#52-vram-mirrors
// ---------------------------------------------------------------- VRAM mirrors (RX_D3D12_MIRRORS)
// A copy in VRAM of each pool opened in place whose memory a draw's indices or vertices, or a storage buffer no stage writes,
// read: those reads then stay on the card instead of crossing PCIe. In the GPU upload heap (resizable BAR), so the CPU keeps
// them in step itself: a mirror is filled from guest memory as it is made (mirrors_make, at a present), and the pages the CPU
// wrote are copied in as each submit's writes are collected (mirrors_collected), before that submit's work is recorded. No
// copy, barrier or command list of the GPU's. GPU work still writes the pools in place, and they stay what the CPU reads; the
// pages it writes are marked as its work is recorded (mirror_mark: a storage buffer a stage may store through, a live copy
// going back), and a read over a marked page stays in place, so no read takes a mirror older than its pool. The open list's
// switch (list_switches: HOS_AB may flip it) says where its reads go; the mirrors are made and kept in step whenever either
// side wants them (mirrors_wanted). A pool the game frees leaves its buffer opened in place until it closes (d3d_memory.cpp
// pools_present), and its mirror is given up within 8 presents (mirrors_make): no collection looks at those pages any more,
// and the game puts other data there. A pool made again at the same start, no larger, before it closes takes the same buffer,
// and its first read wants a new mirror. As it closes its mirror is forgotten (pool_closing): a buffer made later at the same
// address would find it
struct Mirror {
    Ref<ID3D12Resource> buf;   // (null: none now)
    uint8_t* cpu = nullptr;    // (buf, mapped)
    uint64_t lo = 0, hi = 0;   // (the guest range its pool's buffer holds, from the buffer's start)
    uint64_t marks = 0;        // (marks_gen when `marked` was found)
    bool marked = false;       // (a mark of either set is over a page of it)
    bool wanted = true;        // (a read asked for it while it had none: made at a present with room for it)
    bool refused = false;      // (refused for room, counted once: made once there is room)
    bool failed = false;       // (the device did not make it: never asked again)
    bool waiting = false;      // (in mirrors_waiting)
    std::vector<uint64_t> sums;   // (RX_D3D12_MIRROR_AUDIT: each page's sum as the CPU last wrote it in)
    std::vector<uint8_t> read;    // (RX_D3D12_MIRROR_AUDIT: the pages a read took the mirror for)
};
std::unordered_map<ID3D12Resource*, Mirror> mirrors;   // (replay_mu) a pool's buffer -> its mirror
NodeSlots<Mirror> mirror_slots;   // (mirror_read's, dropped in mirror_forget)
// (replay_mu) The nodes the walks pass: those with a mirror (each collection's, each present's give-up, the audit's), and those
// wanting one (each present's). A pool a read reached keeps its node until it closes, so most nodes are those of the pools the
// game freed in the last 30 s (d3d_memory.cpp pools_close)
std::vector<std::pair<ID3D12Resource*, Mirror*>> mirrors_held, mirrors_waiting;
// (RX_D3D12_MIRROR_AUDIT) pages of guest memory that differed from their sums, looked at again once the CPU's writes were next
// collected (mirrors_audit); a mirror forgotten takes its own with it (mirror_forget)
struct MirrorSuspect {
    Mirror* m;      // (a node of mirrors)
    uint64_t page;
    uint32_t gen;   // (memory_generation when it differed)
};
std::vector<MirrorSuspect> mirror_suspects;
std::map<uint64_t, uint64_t> gpu_pages;   // (replay_mu) the guest memory GPU work writes, in 4 KB pages: disjoint, lo -> hi
// (replay_mu) the whole pools the pointer tables (c0+0x880, d3d_bank.cpp pointer_table) of stages that may store through them
// name, marked apart as gpu_pages are: a list takes the mirrors over them, as Vulkan binds those pools, the GPU's (vk_draw.cpp:
// bare, not written back)
std::map<uint64_t, uint64_t> pointer_pages;
// (replay_mu, RX_D3D12_STORE_MARKS: a diagnosis) the storage buffers and table entries a stage that stores global memory binds
// (each counts as written: translate_program.cpp AddNVNStorageBuffers), marked apart as gpu_pages are: =0 leaves them out of
// where a list's reads go, which may then read a mirror older than what GPU work wrote there. What exact marks would buy
std::map<uint64_t, uint64_t> store_pages;
// (replay_mu, RX_D3D12_BACK_MARKS: a diagnosis) the ranges of the live copies that went back written (live_back), marked apart
// as gpu_pages are: =0 leaves them out of where a list's reads go, which may then read a mirror older than what went back. What
// sending them back to the mirrors too would buy
std::map<uint64_t, uint64_t> back_pages;
// (replay_mu, RX_D3D12_BACK_MIRROR) the pages a store of GPU work reached in the pool itself (a storage buffer bound in place that
// a stage may store through, a buffer copy): the only ones whose mirror is behind when the live copies go back to the mirrors
// too. Marked where the view is taken, not from what the program may write: most of those write a live copy
std::map<uint64_t, uint64_t> direct_pages;
// (replay_mu, RX_D3D12_BACK_MIRROR) pages of back_pages the CPU wrote, or whose mirror was just made: copied from the pool into
// the mirror on the open list, before its next draw or dispatch (mirror_syncs). Not by the CPU: a copy going back in a list in
// flight would land in the mirror before the CPU's older bytes of the page, and be lost there
struct MirrorSync {
    ID3D12Resource* pool;
    uint64_t lo, hi;
};
std::vector<MirrorSync> mirror_sync_waiting;
int64_t st_mirror_synced, st_mirror_syncs;   // (mirrors_make's line: the bytes and the runs mirror_syncs copied)
uint64_t marks_gen = 1;                   // (replay_mu) moved on each time a set of marks grows
struct {
    int64_t made = 0, refused = 0, synced = 0, geo = 0, ssbo = 0, kept = 0, dropped = 0;   // (since mirrors_line's last line)
} mst;   // (replay_mu)
int64_t sysmem_reads = 0;   // (replay_mu) reads of geometry and storage buffers left in the pools in system memory, ever (diag_draw_done)
// (replay_mu; mirrors_make's line every 600 presents) the census of the reads: draws' geometry read in place, and the storage
// buffers each kind of stage binds in place, by where each went: its pool's mirror, a copy in VRAM (a live copy, the bounce),
// or its pool for one of six reasons (the stage writes it, the stage stores global memory, a stage that writes it marked a
// page of it, only a live copy that went back marked it, only a stage that stores global memory marked it, or no mirror there: none yet, refused, or the list's switch off)
enum ReadKind { kReadGeometry, kReadGraphics, kReadCompute, kReadMesh, kReadKinds };
enum ReadWhere {
    kInMirror, kInCopy, kInPlaceWritten, kInPlaceStores, kInPlaceMarked, kInPlaceBackMarks, kInPlaceStoreMarks,
    kInPlaceNoMirror, kReadWheres
};
struct ReadCount {
    int64_t n = 0;
    uint64_t bytes = 0;
};
struct {
    ReadCount reads[kReadKinds][kReadWheres];
} read_counts;
void read_census(int kind, int where, uint64_t bytes) {
    ReadCount& c = read_counts.reads[kind][where];
    c.n++, c.bytes += bytes;
}
// (replay_mu; mirrors_make's line every 600 presents) the census of the marks: the bytes each added, by the kind of stage and
// why: a storage buffer the stage writes, of a stage that stores no global memory (its own stores); one a stage that stores
// global memory binds, which those stores may reach; a table's entry; a pointer table's whole pool; a live copy going back
// (kind kReadGeometry: no stage)
enum MarkCause { kMarkWritten, kMarkStores, kMarkTable, kMarkPointers, kMarkBack, kMarkCauses };
struct {
    uint64_t bytes[kReadKinds][kMarkCauses]{}, ever[kReadKinds][kMarkCauses]{};
} mark_counts;
void mark_count(int kind, int cause, uint64_t added) {
    mark_counts.bytes[kind][cause] += added, mark_counts.ever[kind][cause] += added;
}

/// RX_D3D12_MIRROR_AUDIT=1 (a check, mirrors_audit)
bool mirror_audit_on() {
    static const bool on = env_on("RX_D3D12_MIRROR_AUDIT");
    return on;
}

/// (the audit) A sum of n bytes (a page, 4096), 8 at a time: a page that changed has another
uint64_t page_sum(const uint8_t* p, uint64_t n = 4096) {
    uint64_t h = 0xcbf29ce484222325ull;
    for (uint64_t i = 0; i + 8 <= n; i += 8) {
        uint64_t w;
        std::memcpy(&w, p + i, 8);
        h = (h ^ w) * 0x100000001b3ull, h ^= h >> 29;
    }
    for (uint64_t i = n & ~7ull; i < n; i++) h = (h ^ p[i]) * 0x100000001b3ull;
    return h;
}

/// [a, b) of guest memory into mirror m. With the audit, a page at a time through a buffer of its own, whose sum is the
/// page's as the mirror got it (the game may write the page meanwhile: the next collection finds that write)
void mirror_fill(Mirror& m, uint64_t a, uint64_t b) {
    const uint8_t* const g = host->guest_base();
    if (!mirror_audit_on() || m.sums.empty()) {
        std::memcpy(m.cpu + (a - m.lo), g + a, b - a);
        return;
    }
    alignas(64) static uint8_t page[4096];
    for (uint64_t p = a; p < b;) {
        const uint64_t q = std::min<uint64_t>(b, (p & ~0xFFFull) + 4096), i = (p - m.lo) >> 12;
        std::memcpy(page, g + p, q - p);
        std::memcpy(m.cpu + (p - m.lo), page, q - p);
        if (p == (p & ~0xFFFull) && q - p == 4096 && i < m.sums.size()) m.sums[i] = page_sum(page);
        else if (i < m.sums.size()) m.sums[i] = 0;   // (part of a page: summed whole at the audit's look)
        p = q;
    }
}

/// The pages of [lo, hi) added to the marks `set` (disjoint ranges of whole pages, lo -> hi, those that touch merged): the bytes
/// it did not hold
uint64_t mark_pages(std::map<uint64_t, uint64_t>& set, uint64_t lo, uint64_t hi) {
    lo &= ~0xFFFull, hi = (hi + 0xFFF) & ~0xFFFull;
    auto it = set.upper_bound(lo);
    if (it != set.begin()) {
        const auto before = std::prev(it);
        if (before->second >= hi) return 0;   // (marked already)
        if (before->second >= lo) it = before;   // (one that reaches lo: merged with it)
    }
    const uint64_t mlo = lo, mhi = hi;
    uint64_t had = 0;   // (of [mlo, mhi), held before)
    while (it != set.end() && it->first <= hi) {
        const uint64_t a = std::max(it->first, mlo), b = std::min(it->second, mhi);
        had += a < b ? b - a : 0;
        lo = std::min(lo, it->first), hi = std::max(hi, it->second);
        it = set.erase(it);
    }
    set.emplace(lo, hi);
    return mhi - mlo - had;
}

/// Whether a mark of `set` is over a page of [lo, hi)
bool marked_in(const std::map<uint64_t, uint64_t>& set, uint64_t lo, uint64_t hi) {
    const auto it = set.upper_bound(lo);
    if (it != set.begin() && std::prev(it)->second > lo) return true;
    return it != set.end() && it->first < hi;
}

/// Whether GPU work's own marks (gpu_pages, store_pages and back_pages, not the pointer tables' pools') are over a page of
/// [lo, hi), whatever the list's switches: the audit's and the mirrors'
bool gpu_marked(uint64_t lo, uint64_t hi) {
    return marked_in(gpu_pages, lo, hi) || marked_in(store_pages, lo, hi) || marked_in(back_pages, lo, hi);
}

/// Whether the mirrors are made and kept: unless RX_D3D12_MIRRORS=0, or HOS_AB flipping it (whichever side wants them)
bool mirrors_wanted() {
    static const bool v = [] {
        const char* ab = getenv("HOS_AB");
        const bool w = env_int("RX_D3D12_MIRRORS", 1) != 0 || (ab && !strncmp(ab, "RX_D3D12_MIRRORS=", 17));
        if (w)
            logf("d3d12: RX_D3D12_MIRRORS: the pools a draw's geometry or a read-only storage buffer reads get a copy in VRAM, in "
                 "the GPU upload heap, kept in step by the CPU; the pages GPU work writes are read in place");
        return w;
    }();
    return v;
}

/// Whether what live copies write goes back to the mirrors too (RX_D3D12_BACK_MIRROR), whichever side of HOS_AB wants it: the
/// mirrors are kept so on both sides, and list_switches says which reads take them
bool back_mirror_wanted() {
    static const bool v = [] {
        const char* ab = getenv("HOS_AB");
        const bool w = mirrors_wanted() && (env_on("RX_D3D12_BACK_MIRROR") || env_int("RX_D3D12_BACK_LEAVE", battlemage()) != 0 ||
                                             (ab && (!strncmp(ab, "RX_D3D12_BACK_MIRROR=", 21) || !strncmp(ab, "RX_D3D12_BACK_LEAVE=", 20))));
        if (w)
            logf("d3d12: RX_D3D12_BACK_MIRROR: what the bounce's copies write goes back to the VRAM mirrors as well as the pools, and "
                 "only the pages GPU work writes in a pool itself are read in place");
        return w;
    }();
    return v;
}

/// (RX_D3D12_BACK_MIRROR) The pages of [lo, hi) stored to in the pool itself: read in place from now on, through pointers too
void direct_mark(uint64_t lo, uint64_t hi) {
    if (back_mirror_wanted() && lo < hi && mark_pages(direct_pages, lo, hi)) mirror_pages_range(lo, hi);
}

/// The pages of [lo, hi) marked as GPU work's: a read over one of them stays in place from now on. The bytes it added
uint64_t mirror_mark(uint64_t lo, uint64_t hi) {
    if (!mirrors_wanted() || lo >= hi) return 0;
    const uint64_t added = mark_pages(gpu_pages, lo, hi);
    if (added) {
        marks_gen++;
        mirror_pages_range(lo, hi);   // (these pages' pointers read the pools from now on)
    }
    return added;
}

/// The pages of [lo, hi), a pointer table's whole pool, marked apart: reads take the mirror over them all the same. The page
/// table's twin leaves them out (mirror_pages_range). The bytes it added
uint64_t pointer_mark(uint64_t lo, uint64_t hi) {
    if (!mirrors_wanted() || lo >= hi) return 0;
    const uint64_t added = mark_pages(pointer_pages, lo, hi);
    if (added) marks_gen++;
    return added;
}

/// (RX_D3D12_STORE_MARKS, a diagnosis) The pages of [lo, hi), a storage buffer or a table's entry of a stage that stores global
/// memory, marked apart: a read over one of them stays in place in the lists whose switch is on (gpu_wrote). The page table's
/// twin keeps them (mirror_pages_range). The bytes it added
uint64_t store_mark(uint64_t lo, uint64_t hi) {
    if (!mirrors_wanted() || lo >= hi) return 0;
    const uint64_t added = mark_pages(store_pages, lo, hi);
    if (added) {
        marks_gen++;
        mirror_pages_range(lo, hi);
    }
    return added;
}

/// (RX_D3D12_BACK_MARKS, a diagnosis) The pages of [lo, hi), a live copy that went back written, marked apart: a read over one of
/// them stays in place in the lists whose switch is on (gpu_wrote). The page table's twin keeps them (mirror_pages_range). The
/// bytes it added
uint64_t back_mark(uint64_t lo, uint64_t hi) {
    if (!mirrors_wanted() || lo >= hi) return 0;
    const uint64_t added = mark_pages(back_pages, lo, hi);
    if (added) {
        marks_gen++;
        mirror_pages_range(lo, hi);
    }
    return added;
}

/// A live copy going back to its pool written (live_back): its range marked as GPU work's (back_pages), and counted
void mark_back(uint64_t lo, uint64_t hi) { mark_count(kReadGeometry, kMarkBack, back_mark(lo, hi)); }

/// Whether GPU work writes any page of [lo, hi): a mark of gpu_pages over it, or of store_pages or back_pages in a list that
/// keeps those (RX_D3D12_STORE_MARKS, RX_D3D12_BACK_MARKS: on unless =0)
bool gpu_wrote(uint64_t lo, uint64_t hi) {
    if (list_switches().store_marks && marked_in(store_pages, lo, hi)) return true;
    if (list_switches().back_marks && marked_in(back_pages, lo, hi)) return true;
    const auto it = gpu_pages.upper_bound(lo);
    if (it != gpu_pages.begin() && std::prev(it)->second > lo) return true;
    return it != gpu_pages.end() && it->first < hi;
}

/// Whether a read of [lo, hi) stays in its pool: GPU work wrote a page of it (gpu_wrote), or in a list that takes the mirrors
/// over what went back (RX_D3D12_BACK_MIRROR), wrote one in the pool itself
bool read_in_place(uint64_t lo, uint64_t hi) {
    return list_switches().back_mirror ? marked_in(direct_pages, lo, hi) : gpu_wrote(lo, hi);
}

/// (the census) Why a read of [lo, hi) left in place with a mirror to read stayed there: a stage's own marks that writes it, a
/// live copy's that went back, a stage's that stores global memory, or none (no mirror, or the list takes none)
ReadWhere marked_where(uint64_t lo, uint64_t hi) {
    if (list_switches().back_mirror) return marked_in(direct_pages, lo, hi) ? kInPlaceMarked : kInPlaceNoMirror;
    if (marked_in(gpu_pages, lo, hi)) return kInPlaceMarked;
    if (list_switches().back_marks && marked_in(back_pages, lo, hi)) return kInPlaceBackMarks;
    if (list_switches().store_marks && marked_in(store_pages, lo, hi)) return kInPlaceStoreMarks;
    return kInPlaceNoMirror;
}

/// Element k of storage buffer descriptor d, [lo, hi) of its pool, which stage st (of program `key`, 0: not named) may store
/// through, marked as GPU work's before a view reads a mirror (live_prepare, storage_view): one of a pointer table's whole pools
/// (c0+0x880, d3d_bank.cpp pointer_table: memory the stage reaches through pointers, which its global stores may reach) apart,
/// in pointer_pages, and those of a stage that stores global memory in store_pages (RX_D3D12_STORE_MARKS).
/// The bytes each mark adds counted by why, the first 40 logged
void mark_view(const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k, uint64_t lo, uint64_t hi, uint64_t key) {
    const bool pointers = d.cbuf_index == 0 && d.cbuf_offset == 0x880 && d.count == 3, stores = st.info.stores_global_memory;
    const uint64_t added = pointers ? pointer_mark(lo, hi) : stores ? store_mark(lo, hi) : mirror_mark(lo, hi);
    if (!added) return;
    const int kind = st.nvn_stage >= 6 ? kReadMesh : st.nvn_stage == 5 ? kReadCompute : kReadGraphics;
    mark_count(kind, pointers ? kMarkPointers : d.count > 1 ? kMarkTable : stores ? kMarkStores : kMarkWritten, added);
    static int told;
    if (told++ < 40)
        logf("d3d12: marks: program %#llx's NVN stage %d marks c%u+%#x, entry %u (%s%s%s): %.2f MB bound, %.2f MB new",
             (unsigned long long)key, st.nvn_stage, (unsigned)d.cbuf_index, (unsigned)d.cbuf_offset, k,
             pointers ? "a pointer table's pool" : d.count > 1 ? "a table's entry" : "a storage buffer",
             d.is_written ? ", written" : "", stores ? ", its stage stores global memory" : "", (double)(hi - lo) / 1048576.0,
             (double)added / 1048576.0);
}

/// A free view slot for a mirror (from kMirrorViews), those given up taken back once the GPU passed the
/// list that may read them; -1: none left
int64_t mirror_view_take() {
    if (!mirror_views_dying.empty()) {
        const uint64_t done = dev.fence->GetCompletedValue();
        size_t kept = 0;
        for (const auto& d : mirror_views_dying)
            if (d.first > done) mirror_views_dying[kept++] = d;
            else mirror_views_free.push_back(d.second);
        mirror_views_dying.resize(kept);
    }
    if (!mirror_views_free.empty()) {
        const uint64_t s = mirror_views_free.back();
        mirror_views_free.pop_back();
        return (int64_t)s;
    }
    return mirror_views_made < kMirrorViewsMax ? (int64_t)(kMirrorViews + mirror_views_made++) : -1;
}

/// (mirrors_make) Pool `pool`'s mirror m made (each of the pool's views gets a view of the same bytes of
/// the mirror) or given up (those views go, free again once the GPU passed the open list): then the twin's entries over it
void mirror_pages_mirror(ID3D12Resource* pool, const Mirror& m, bool made) {
    if (!mirror_pages_cpu) return;
    bool changed = false, waiting = false;
    for (PoolView& v : pool_views) {
        if (v.buf != pool) continue;
        if (made && !v.mirror && m.buf && v.offset + v.bytes <= m.hi - m.lo) {
            const int64_t s = mirror_view_take();
            if (s < 0) {
                static bool told;
                if (!told) told = true, logf("d3d12: no view left for a mirror: its pointers read the pool");
                break;
            }
            D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
            u.Format = DXGI_FORMAT_R32_TYPELESS;
            u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
            u.Buffer.FirstElement = v.offset / 4;
            u.Buffer.NumElements = (UINT)(v.bytes / 4);
            u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
            view_uav(m.buf.get(), nullptr, &u, {view_cpu.ptr + (SIZE_T)s * view_step});
            v.mirror = (uint64_t)s, v.mirror_at = dev.signaled + 1, waiting = true;
        } else if (!made && v.mirror) {
            mirror_views_dying.push_back({dev.signaled + 1, v.mirror});
            v.mirror = 0, v.mirror_at = 0, changed = true;
        }
    }
    // (made: the twin takes the views at a present once the GPU passed the open list, mirror_pages_due. By then the recorder
    // made them too: they were handed to it before that list's signal)
    if (waiting) mirror_twin_due.push_back({dev.signaled + 1, m.lo, m.hi});
    if (changed) mirror_pages_range(m.lo, m.hi);
}

/// (mirrors_make at each present) The twin's entries over the mirrors made whose views every list in
/// flight began after: D3D12 lets no descriptor change that work in flight may read, and a mirror's slot is one given up
/// before, whose old view (of a mirror released since) a list may hold in a GPU cache line it read for a neighbouring slot
void mirror_pages_due() {
    if (mirror_twin_due.empty()) return;
    const uint64_t done = dev.fence->GetCompletedValue();
    if (mirror_twin_due.front().at > done) return;   // (pushed in the order of the values sent)
    for (PoolView& v : pool_views)
        if (v.mirror_at && v.mirror_at <= done) v.mirror_at = 0;
    size_t kept = 0;
    for (const TwinDue& d : mirror_twin_due)
        if (d.at > done) mirror_twin_due[kept++] = d;
        else mirror_pages_range(d.lo, d.hi);
    mirror_twin_due.resize(kept);
}

/// Where a read of [lo, hi) of the pool whose buffer is `pool` (the guest range [plo, phi) from its start) goes: the pool's
/// mirror when the open list takes mirrors, the pool has one and GPU work writes no page of the range (counted in *n), else
/// the pool. A pool with none wants one, made at the next present (only the pools these reads reach are mirrored: the pools
/// opened in place are thousands, 7 GB)
ID3D12Resource* mirror_read(ID3D12Resource* pool, uint64_t plo, uint64_t phi, uint64_t lo, uint64_t hi, int64_t* n) {
    Mirror* had = mirror_slots.find(pool);
    if (!had) {
        const auto [it, fresh] = mirrors.try_emplace(pool);
        had = &mirror_slots.keep(pool, it->second);
        if (fresh) had->lo = plo, had->hi = phi;
    }
    Mirror& m = *had;
    if (!m.buf) {
        if (!m.waiting && !m.failed) m.waiting = true, mirrors_waiting.push_back({pool, &m});
        return m.wanted = true, pool;
    }
    if (!list_switches().mirrors) return pool;
    if (m.marks != marks_gen)
        m.marked = gpu_marked(m.lo, m.hi), m.marks = marks_gen;
    if (m.marked && read_in_place(lo, hi)) return mst.kept++, pool;
    if (!m.read.empty() && hi > lo && lo >= m.lo)   // (the audit: the pages read through it)
        for (uint64_t p = (lo - m.lo) >> 12, e = std::min<uint64_t>(((hi - 1 - m.lo) >> 12) + 1, m.read.size()); p < e; p++)
            m.read[p] = 1;
    return (*n)++, m.buf.get();
}

/// (RX_D3D12_BACK_LEAVE) A mirror wanted for the pool whose buffer is `pool`, with [lo, hi) in it, as a read there wants one
void mirror_want(ID3D12Resource* pool, uint64_t lo, uint64_t hi) {
    uint64_t offset = 0, avail = 0;
    int64_t n = 0;
    if (inplace_buffer(lo, &offset, &avail) == pool && hi - lo <= avail) mirror_read(pool, lo - offset, lo + avail, lo, hi, &n);
}

/// (pool_closing) A pool's mirror node gone, with the audit's suspects in it and its place on the waiting list: its mirror was
/// given up before
void mirror_forget(std::unordered_map<ID3D12Resource*, Mirror>::iterator it) {
    const Mirror* m = &it->second;
    mirror_suspects.erase(std::remove_if(mirror_suspects.begin(), mirror_suspects.end(),
                                         [m](const MirrorSuspect& s) { return s.m == m; }),
                          mirror_suspects.end());
    // (waiting: refused for room, or past a present's 128 MB, as its pool closes before a give-up saw it freed)
    if (m->waiting)
        mirrors_waiting.erase(std::remove_if(mirrors_waiting.begin(), mirrors_waiting.end(),
                                             [m](const std::pair<ID3D12Resource*, Mirror*>& w) { return w.second == m; }),
                              mirrors_waiting.end());
    mirror_slots.drop(it->first);
    mirrors.erase(it);
}

/// [a, b) of guest memory into the mirror m of `pool`: by the CPU at once, but for the pages live copies went back over
/// (RX_D3D12_BACK_MIRROR), which wait for the GPU's own copy (mirror_syncs)
void mirror_take(ID3D12Resource* pool, Mirror& m, uint64_t a, uint64_t b) {
    if (!back_mirror_wanted()) return mirror_fill(m, a, b);
    auto it = back_pages.upper_bound(a);
    if (it != back_pages.begin() && std::prev(it)->second > a) --it;
    for (; a < b; ++it) {
        const uint64_t lo = it == back_pages.end() ? b : std::clamp(it->first, a, b);
        if (a < lo) mirror_fill(m, a, lo);
        if (lo == b) return;
        a = std::min(it->second, b);
        mirror_sync_waiting.push_back({pool, lo, a});
    }
}

/// (memory_collect_written, through homes_collected: replay_mu) the pages the CPU wrote that this collection found, copied
/// into the mirrors over them
void mirrors_collected(uint32_t before) {
    if (!mirrors_wanted() || mirrors_held.empty()) return;
    static std::vector<std::pair<uint64_t, uint64_t>> runs;
    for (const auto& h : mirrors_held) {
        Mirror& m = *h.second;
        runs.clear();
        memory_written_runs(m.lo, m.hi - m.lo, before, &runs);
        for (const auto& [a, b] : runs) mirror_take(h.first, m, a, b), mst.synced += (int64_t)(b - a);
    }
}

ID3D12Resource* back_mirror_of(ID3D12Resource* pool, uint64_t off, uint64_t n) {
    if (!back_mirror_wanted()) return nullptr;
    const auto it = mirrors.find(pool);
    return it != mirrors.end() && it->second.buf && off + n <= it->second.hi - it->second.lo ? it->second.buf.get() : nullptr;
}

/// (live_prepare: replay_mu) The pages waiting copied from their pools into their mirrors on the open list, in the order of what
/// goes back there: the pool then has all that earlier work sent back, and the CPU's words
void mirror_syncs() {
    leave_flush();   // (first: a page copied from its pool below has the GPU's words there then, not only the CPU's)
    if (mirror_sync_waiting.empty()) return;
    ID3D12GraphicsCommandList* const l = cmd();
    if (!l) return;
    static std::vector<MirrorSync> now;   // (a mirror given up since: its pages with it)
    now.clear();
    for (const MirrorSync& s : mirror_sync_waiting)
        if (const auto it = mirrors.find(s.pool); it != mirrors.end() && it->second.buf && it->second.lo <= s.lo && s.hi <= it->second.hi)
            now.push_back(s);
    mirror_sync_waiting.clear();
    if (now.empty()) return;
    diag_aside("the VRAM mirrors: pages copied in on the GPU");
    BarrierBatch bb;
    for (const MirrorSync& s : now) {
        bb.add(l, s.pool, D3D12_RESOURCE_STATE_COPY_SOURCE);
        bb.add(l, mirrors.find(s.pool)->second.buf.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    }
    bb.send(l);
    for (const MirrorSync& s : now) {
        const Mirror& m = mirrors.find(s.pool)->second;
        l->CopyBufferRegion(m.buf.get(), s.lo - m.lo, s.pool, s.lo - m.lo, s.hi - s.lo), list_copied();
        st_mirror_synced += (int64_t)(s.hi - s.lo), st_mirror_syncs++;
    }
    for (const MirrorSync& s : now) {   // (as the pointers' views take them)
        bb.add(l, s.pool, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        bb.add(l, mirrors.find(s.pool)->second.buf.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    }
    bb.send(l);
    diag_aside_end();
}

/// (RX_D3D12_MIRROR_AUDIT=1, a check) Both sides of each mirror against the sums its pages had as the CPU wrote them in
/// (mirror_fill), at each present:
///   - guest memory, 4 MB of it (but the pages GPU work's own marks hold: a pointer table's pool's are looked at, so a store
///     through one, which the pointer marks left out bet against, shows): a page that differs is looked at again after the CPU's
///     writes were next collected, and when it still differs and no collection found it written, the mirrors missed a write;
///   - the mirrors themselves, 64 KB of them (read back across PCIe: slow): a page that differs from its sum changed since the
///     CPU wrote it, so GPU work wrote the mirror.
/// The first 40 of each are logged, with whether a read took the mirror there
void mirrors_audit() {
    if (!mirror_audit_on() || mirrors.empty()) return;
    std::vector<MirrorSuspect>& suspects = mirror_suspects;
    static uint64_t at = 0, back_at = 0;   // (where the last looks ended: guest addresses)
    static int64_t pages = 0, differed = 0, missed = 0, missed_read = 0, outside = 0, outside_read = 0, sampled = 0,
                   changed = 0, changed_read = 0, dropped = 0, frames = 0;
    static int told_missed = 0, told_changed = 0;
    const uint8_t* const g = host->guest_base();
    alignas(64) static uint8_t back[4096];
    const auto known = [](const Mirror& m, uint64_t p) {   // (a page summed as part of one has no sum)
        const uint64_t i = (p - m.lo) >> 12;
        return i < m.sums.size() && m.sums[i] != 0;
    };
    const auto bytes = [](const Mirror& m, uint64_t p) { return std::min<uint64_t>(4096, m.hi - p); };
    const auto tell = [&](const char* what, const Mirror& m, uint64_t p, const char* whose) {   // (back holds the mirror's page)
        const uint64_t i = (p - m.lo) >> 12, n = bytes(m, p);
        uint64_t first = n, count = 0;
        bool zero = true;
        for (uint64_t b = 0; b < n; b++) {
            if (back[b] != g[p + b]) count++, first = std::min(first, b);
            zero = zero && !g[p + b];
        }
        uint64_t mw = 0, gw = 0;
        if (first < n) std::memcpy(&mw, back + (first & ~7ull), 8), std::memcpy(&gw, g + p + (first & ~7ull), 8);
        logf("d3d12: RX_D3D12_MIRROR_AUDIT: %s: page %llu of a mirror of %.1f MB (page %#llx): %s; %s; %s; %s; guest page %s; "
             "%llu bytes differ from the mirror's, the first at %#llx (mirror %016llx, guest memory %016llx)",
             what, (unsigned long long)i, (double)(m.hi - m.lo) / 1048576.0, (unsigned long long)p, whose,
             pool_start(p) ? "in a pool now" : "in no pool now (the game freed it)",
             i < m.read.size() && m.read[i] ? "read through the mirror" : "not read through it",
             gpu_marked(p, p + 4096)                    ? "marked GPU work's"
             : marked_in(pointer_pages, p, p + 4096) ? "in a pointer table's pool"
                                                     : "not marked",
             zero ? "zero" : "not zero", (unsigned long long)count,
             (unsigned long long)first, (unsigned long long)mw, (unsigned long long)gw);
    };
    // (guest memory: the suspects of earlier looks, which a collection since may have found written)
    std::vector<MirrorSuspect> still;
    for (const MirrorSuspect& s : suspects) {
        Mirror& m = *s.m;
        if (!known(m, s.page) || gpu_marked(s.page, s.page + 4096) ||
            m.sums[(s.page - m.lo) >> 12] == page_sum(g + s.page, bytes(m, s.page)))
            continue;
        if (memory_written_since(s.page, 4096, s.gen)) {   // (collected since, and differs again: written again)
            still.push_back({s.m, s.page, memory_generation()});
            continue;
        }
        if (memory_generation() == s.gen) {   // (no collection since: looked at again later)
            still.push_back(s);
            continue;
        }
        const uint64_t i = (s.page - m.lo) >> 12;
        if (!pool_start(s.page)) {   // (outside the game's pools now: not GPU memory, and no read of a pool reaches it)
            outside++, outside_read += m.read[i], m.sums[i] = 0;
            continue;
        }
        missed++;
        missed_read += m.read[i];
        if (told_missed < 40) {
            told_missed++;
            std::memcpy(back, m.cpu + (s.page - m.lo), bytes(m, s.page));   // (across PCIe: 40 pages in all)
            tell("missed", m, s.page, "guest memory changed with no write found");
        }
        m.sums[i] = 0;   // (counted once: looked at again once the CPU's next write of it is copied in)
    }
    suspects.swap(still);
    if (suspects.size() > 2048) dropped += (int64_t)suspects.size() - 2048, suspects.resize(2048);
    std::vector<Mirror*> order;   // (the mirrors in the order of their guest addresses)
    for (const auto& h : mirrors_held)
        if (!h.second->sums.empty()) order.push_back(h.second);
    if (order.empty()) return;
    std::sort(order.begin(), order.end(), [](const Mirror* a, const Mirror* b) { return a->lo < b->lo; });
    // (the next pages from *cursor on, round again from the first mirror past the last: look(m, p) for each)
    const auto walk = [&](uint64_t* cursor, uint64_t left, const auto& look) {
        for (int round = 0; round < 2 && left; round++) {
            for (Mirror* m : order) {
                if (m->hi <= *cursor) continue;
                for (uint64_t p = std::max(*cursor, m->lo); p < m->hi && left; p += 4096, left--) {
                    *cursor = p + 4096;
                    look(*m, p);
                }
                if (!left) break;
            }
            if (left) *cursor = 0;
        }
    };
    walk(&at, 1024, [&](Mirror& m, uint64_t p) {   // (guest memory: 4 MB)
        pages++;
        if (!known(m, p) || gpu_marked(p, p + 4096) || m.sums[(p - m.lo) >> 12] == page_sum(g + p, bytes(m, p))) return;
        differed++;
        suspects.push_back({&m, p, memory_generation()});
    });
    walk(&back_at, 16, [&](Mirror& m, uint64_t p) {   // (the mirrors: 64 KB, read back across PCIe)
        if (!known(m, p) || (back_mirror_wanted() && marked_in(back_pages, p, p + 4096))) return;   // (the GPU keeps those)
        sampled++;
        std::memcpy(back, m.cpu + (p - m.lo), bytes(m, p));
        if (page_sum(back, bytes(m, p)) == m.sums[(p - m.lo) >> 12]) return;
        changed++;
        changed_read += m.read[(p - m.lo) >> 12];
        if (told_changed < 40) told_changed++, tell("changed", m, p, "the mirror changed since the CPU wrote it (GPU work wrote it)");
    });
    if (++frames % 600 == 0)
        logf("d3d12: RX_D3D12_MIRROR_AUDIT: guest memory: %lld pages compared, %lld differed as they were looked at, %lld missed "
             "writes (%lld in pages read through a mirror), %lld suspects dropped unchecked; %lld more outside the game's pools now "
             "(%lld of them read through a mirror before); the "
             "mirrors: %lld pages read back, %lld changed since the CPU wrote them (%lld in pages read through them)",
             (long long)pages, (long long)differed, (long long)missed, (long long)missed_read, (long long)dropped,
             (long long)outside, (long long)outside_read, (long long)sampled, (long long)changed, (long long)changed_read);
}

/// (a present: replay_mu) The mirrors of pools the game freed given up, then the mirrors wanted since made, 128 MB of them at
/// most a present (the rest at the next), each filled from guest memory as the CPU has it (the pages GPU work writes are read
/// in place); RX_D3D12_MIRROR_MB of them held at once, and none where the card has no GPU upload heaps. Then the audit's
/// look, and mirrors_line's every 600 presents
uint64_t mirrors_bytes = 0;   // (replay_mu) the bytes of the mirrors there are (mirrors_make), for vram_more_line
void mirrors_make() {
    if (!mirrors_wanted() || !ready || dev.lost || mirrors.empty()) return;
    static const uint64_t cap = (uint64_t)std::max(0, env_int("RX_D3D12_MIRROR_MB", 1536)) << 20;
    static const bool heap = [] {
        D3D12_FEATURE_DATA_D3D12_OPTIONS16 o{};
        const bool v = SUCCEEDED(dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, &o, sizeof o)) &&
                       o.GPUUploadHeapSupported;
        if (!v) logf("d3d12: RX_D3D12_MIRRORS: this card has no GPU upload heaps (resizable BAR off?): no mirrors, reads in place");
        return v;
    }();
    uint8_t* const g = host->guest_base();
    if (!heap || !g) return;
    mirror_pages_due();   // (the twin takes the views of mirrors made at earlier presents)
    static int64_t made_all = 0, refused_all = 0, dropped_all = 0;
    uint64_t& held = mirrors_bytes;
    // (given up: the buffer released once the GPU passed the open list, which may read it: the open list's timeline value)
    static std::vector<std::pair<uint64_t, ID3D12Resource*>> dying;
    // (looked for every 8 presents when the game's pools changed: a lookup a mirror, of hundreds, under replay_mu. A mirror
    // kept a little longer is no harm: no read takes it, and a pool made again at its start finds it in step once its
    // pages' marks are collected again)
    static uint32_t maps_seen = 0;
    static uint64_t presents = 0;
    if (const uint32_t maps = host->maps_generation(); ++presents % 8 == 0 && (!maps || maps != maps_seen)) {
        maps_seen = maps;
        // (one waiting, refused for room or past a present's 128 MB: not made for a pool the game freed, off the list below.
        // Wanted again, as a mirror given up is, by the first read of a pool made again over the same buffer)
        for (const auto& [pool, m] : mirrors_waiting)
            if (m->wanted && !inplace_current(pool, m->lo, m->hi)) m->wanted = false;
        size_t kept = 0;
        for (const auto& h : mirrors_held) {
            Mirror& m = *h.second;
            if (inplace_current(h.first, m.lo, m.hi)) {
                mirrors_held[kept++] = h;
                continue;
            }
            m.wanted = false;
            mirror_pages_mirror(h.first, m, false);   // (its pointers read the pool again)
            for (const uint64_t lo : homes.left_over(m.lo, m.hi)) homes.set_left(homes.m.at(lo), false);   // (the game's no more)
            dying.push_back({dev.signaled + 1, m.buf.p});
            m.buf.p = nullptr, m.cpu = nullptr;
            m.sums.clear(), m.read.clear();
            held -= m.hi - m.lo, dropped_all++, mst.dropped += (int64_t)(m.hi - m.lo);
        }
        mirrors_held.resize(kept);
    }
    if (!dying.empty()) {
        const uint64_t done = dev.fence->GetCompletedValue();
        size_t kept = 0;
        for (const auto& d : dying)
            if (d.first > done) dying[kept++] = d;
            else d.second->Release();
        dying.resize(kept);
    }
    uint64_t now = 0;
    size_t waits = 0;   // (those left waiting: refused for room, or past this present's 128 MB)
    for (size_t i = 0; i < mirrors_waiting.size(); i++) {
        const std::pair<ID3D12Resource*, Mirror*> w = mirrors_waiting[i];
        Mirror& m = *w.second;
        if (m.buf || !m.wanted || m.failed) {   // (wanted no more: its pool freed)
            m.waiting = false;
            continue;
        }
        const uint64_t n = m.hi - m.lo;
        if (held + n > cap) {   // (refused for room: its reads stay in place until there is room)
            if (!m.refused) m.refused = true, refused_all++, mst.refused++;
            mirrors_waiting[waits++] = w;
            continue;
        }
        if (now >= (128ull << 20)) {   // (made at the next present)
            mirrors_waiting[waits++] = w;
            continue;
        }
        m.waiting = false;
        D3D12_HEAP_PROPERTIES hp{};
        hp.Type = D3D12_HEAP_TYPE_GPU_UPLOAD;
        D3D12_RESOURCE_DESC rd{};
        rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
        rd.Width = n;
        rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
        rd.SampleDesc.Count = 1;
        rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        rd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        void* p = nullptr;
        const D3D12_RANGE none{0, 0};
        if (FAILED(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                    IID_PPV_ARGS(m.buf.put()))) ||
            FAILED(m.buf->Map(0, &none, &p))) {
            m.buf.reset();
            m.failed = true, refused_all++, mst.refused++;
            continue;
        }
        m.cpu = static_cast<uint8_t*>(p), m.refused = false;
        if (mirror_audit_on()) m.sums.assign((n + 4095) >> 12, 0), m.read.assign((n + 4095) >> 12, 0);
        mirror_take(w.first, m, m.lo, m.hi);
        name_object(m.buf.get(), "the VRAM mirror of pool %#llx-%#llx", (unsigned long long)m.lo, (unsigned long long)m.hi);
        mirror_pages_mirror(w.first, m, true);   // (its pointers read it)
        mirrors_held.push_back(w);
        made_all += (int64_t)n, held += n, now += n, mst.made += (int64_t)n;
    }
    mirrors_waiting.resize(waits);
    mirrors_audit();
    static int64_t frames;
    if (++frames % 600 == 0) {
        uint64_t marked = 0, pointers = 0;
        for (const auto& [lo, hi] : gpu_pages) marked += hi - lo;
        for (const auto& [lo, hi] : pointer_pages) pointers += hi - lo;
        logf("d3d12: VRAM mirrors: %.1f MB held (%.1f MB made in all, %lld given up as the game freed their pools, %lld refused); "
             "the last 600 presents: %.1f MB made, %.1f MB given up, %.1f MB the CPU wrote copied in; reads there: %lld draws' "
             "geometry, %lld storage buffers; %lld reads in place over pages GPU work writes (%.1f MB of such pages, %zu ranges; "
             "the pointer tables' pools marked apart: %.1f MB, %zu ranges)",
             (double)held / 1048576.0, (double)made_all / 1048576.0, (long long)dropped_all, (long long)refused_all,
             (double)mst.made / 1048576.0, (double)mst.dropped / 1048576.0, (double)mst.synced / 1048576.0, (long long)mst.geo,
             (long long)mst.ssbo, (long long)mst.kept, (double)marked / 1048576.0, gpu_pages.size(), (double)pointers / 1048576.0,
             pointer_pages.size());
        if (back_mirror_wanted()) {
            uint64_t direct = 0, back = 0;
            for (const auto& [lo, hi] : direct_pages) direct += hi - lo;
            for (const auto& [lo, hi] : back_pages) back += hi - lo;
            logf("d3d12: RX_D3D12_BACK_MIRROR: %.1f MB of pages live copies went back over, %.1f MB stored to in the pools themselves "
                 "(%zu ranges); the last 600 presents: %.1f MB copied into the mirrors on the GPU in %lld runs",
                 (double)back / 1048576.0, (double)direct / 1048576.0, direct_pages.size(), (double)st_mirror_synced / 1048576.0,
                 (long long)st_mirror_syncs);
            st_mirror_synced = st_mirror_syncs = 0;
        }
        mst = {};
        std::string c, mk;
        static const char* const kinds[kReadKinds] = {"geometry", "graphics stages' storage", "compute stages' storage",
                                                      "task and mesh stages' storage"};
        static const char* const wheres[kReadWheres] = {"mirror", "a copy", "in place: written", "the stage stores", "marked",
                                                        "only a live copy that went back marked",
                                                        "only a stage that stores global memory marked", "no mirror"};
        for (int k = 0; k < kReadKinds; k++) {
            c += k ? "; " : " ", c += kinds[k], c += ":";
            for (int w = 0; w < kReadWheres; w++) {
                const ReadCount& r = read_counts.reads[k][w];
                char b[160];
                snprintf(b, sizeof b, "%s %s %lld (%.0f MB)", w ? "," : "", wheres[w], (long long)r.n, (double)r.bytes / 1048576.0);
                c += b;
            }
        }
        static const char* const by[kReadKinds] = {"", "graphics, ", "compute, ", "task and mesh, "};
        static const char* const causes[kMarkCauses] = {"written", "global stores", "a table's entry", "a pointer table's pools",
                                                        "live copies going back"};
        for (int k = 0; k < kReadKinds; k++)
            for (int m = 0; m < kMarkCauses; m++)
                if (mark_counts.ever[k][m]) {
                    char b[160];
                    snprintf(b, sizeof b, "%s %s%s %.1f MB (%.1f ever)", mk.empty() ? "" : ";", by[k], causes[m],
                             (double)mark_counts.bytes[k][m] / 1048576.0, (double)mark_counts.ever[k][m] / 1048576.0);
                    mk += b;
                }
        log_long("d3d12: VRAM mirrors' census, the last 600 presents (views or reads, MB as bound):" + c);
        uint64_t stored = 0, backs = 0;
        for (const auto& [lo, hi] : store_pages) stored += hi - lo;
        for (const auto& [lo, hi] : back_pages) backs += hi - lo;
        char head[260];
        snprintf(head, sizeof head, "d3d12: VRAM mirrors' marks: stages that store global memory's apart %.1f MB, %zu ranges; live "
                 "copies that went back apart %.1f MB, %zu ranges; the new bytes, by stage and why:", (double)stored / 1048576.0,
                 store_pages.size(), (double)backs / 1048576.0, back_pages.size());
        log_long(head + (mk.empty() ? std::string(" none") : mk));
        read_counts = {};
        for (auto& row : mark_counts.bytes)
            for (uint64_t& v : row) v = 0;
    }
}

// doc: docs/d3d12.md#38-the-storage-buffer-tables-in-a-loop
/// (replay_mu; RX_D3D12_GP_TABLE=3) Whether the draw or dispatch being taken must search the storage buffers for its global
/// loads, which otherwise read the guest page table alone (its pushed word's bit 0, push_block). storage_view sets it for a
/// binding of a stage that loads global memory whose memory is not what the table gives: a live copy written (by an earlier
/// draw of the list, or by this one: a written view, a stage that stores global memory, a bounce now), a snapshot in the
/// storage ring, a range outside the table's windows, or a pointer table's pool on the other side of the mirror twin from the
/// list's table. A clean live copy is the pool's bytes: noted, and looked at again as the push block is made, once every stage
/// took its views. Reset at each take (take_all); counted for rings_line, by the first reason
enum GpWhy {
    kGpCopyWritten, kGpCopyStores, kGpCopyDirty, kGpBounced, kGpSnapshot, kGpOutside, kGpPointerPool, kGpNoTable, kGpBatch, kGpWhys
};
struct GpRule {
    bool search = false;
    int why = -1;
    std::vector<std::pair<uint64_t, uint64_t>> clean;   // (live copies a stage with global memory binds clean: lo, hi)
    int64_t draws = 0, searched = 0, by[kGpWhys] = {};
} gp_rule;
int64_t st_gp_searching = 0;   // (RX_D3D12_GP_TABLE=4: draws and dispatches drawn with S's pipeline, for rings_line)

/// (RX_D3D12_GP_TABLE=3 or 4) Whether the rule is made: which draws' bindings the table does not give
bool gp_decides() { return gp_table_mode() == 3 || gp_table_mode() == 4; }
/// Whether p's draws choose by the pushed word's bit 0 (3)
bool gp_per_draw(const Program&) { return gp_table_mode() == 3; }
/// (RX_D3D12_GP_TABLE=4) Whether p's draws choose by their pipeline: T's, or S's (Program::search, mesh_cs_search) for one that
/// must search
bool gp_two(const Program&) { return gp_table_mode() == 4; }

void gp_note(GpWhy why) {
    if (!gp_rule.search) gp_rule.why = why;
    gp_rule.search = true;
}

void gp_reset() {
    gp_rule.search = false, gp_rule.why = -1;
    gp_rule.clean.clear();
}

/// (storage_view) A binding in a live copy [lo, hi): the table reads the pool behind it, right only while the copy stays clean
/// (and only inside the table's windows)
void gp_live_copy(bool written, bool stores, bool dirty, uint64_t lo, uint64_t hi) {
    if (written) gp_note(kGpCopyWritten);
    else if (stores) gp_note(kGpCopyStores);   // (its global stores may reach the copy, unmarked)
    else if (dirty) gp_note(kGpCopyDirty);
    else if (lsvk::page_table_outside(lo, hi)) gp_note(kGpOutside);
    else gp_rule.clean.emplace_back(lo, hi);
}

/// (storage_view) A binding in place or in its pool's VRAM mirror, or a copy made for it now (bounced): a copy this draw writes,
/// live from now; a range outside the table's windows (no entry there: the table reads 0); a pointer table's pool on the other
/// side from the list's table (the main table reads the pool where the mirror took its stores, the twin the mirror where the
/// pool did)
void gp_in_place(bool bounced, uint64_t lo, uint64_t hi, bool pointer_pool, bool mirrored, bool twin) {
    if (bounced) gp_note(kGpBounced);
    if (lsvk::page_table_outside(lo, hi)) gp_note(kGpOutside);
    if (pointer_pool && !bounced && mirrored != twin) gp_note(kGpPointerPool);
}

/// A push block's page table word: bit 0 set (its draw's global loads search first), or whether it is
void gp_push_search(uint32_t* push) {
    uint8_t* b = reinterpret_cast<uint8_t*>(push) + Shader::Backend::SPIRV::GUEST_PAGES_PUSH_OFFSET;
    b[0] |= 1;   // (the word's low byte: little-endian)
}
bool gp_push_searches(const uint32_t* push) {
    return reinterpret_cast<const uint8_t*>(push)[Shader::Backend::SPIRV::GUEST_PAGES_PUSH_OFFSET] & 1;
}

/// A storage buffer's raw UAV at `at` (element k of descriptor d): of the guest memory its address and size in the stage's banks
/// name, from its 16-byte aligned base as the translated shader addresses it (HostTranslateInfo::min_ssbo_alignment). In place
/// when its pool is opened so (inplace_buffer): what the shader stores reaches guest memory, later passes and the CPU (through
/// VRAM when a dispatch's atomics write it: the bounce above). Otherwise a snapshot, kStorageCap at most, whose stores stay in
/// it. false: none (a null view goes there)
bool storage_view(const State& s, const Stage& st, const Shader::StorageBufferDescriptor& d, uint32_t k,
                  D3D12_CPU_DESCRIPTOR_HANDLE at) {
    if (!storage.size) return false;
    const uint32_t off = d.cbuf_offset + k * 16;
    uint64_t addr = 0, size = 0;
    bool bare = false;
    if (!storage_bound(s, st, d, k, &addr, &size, &bare)) return false;
    const uint64_t base = addr & ~15ull;
    uint64_t n = std::max<uint64_t>((size + (addr - base) + 3) & ~3ull, 16);   // (in place: inplace_words)
    const bool gp_on = gp_decides() && st.info.uses_global_memory;   // (RX_D3D12_GP_TABLE=3's and 4's rule: gp_rule)
    // (what the stage may store through: one that stores global memory may store through any storage buffer it binds, whatever the
    // descriptor says: the global memory functions take the first that holds the address (spirv_emit_context.cpp), and the task
    // and mesh stages' table at c0+0x880 is unwritten in their descriptors (translate_program.cpp AddGlobalTables). A live copy
    // left clean over such a store kept it from the pool, and its home put the words there when it next went back, frames later,
    // over whatever the game had there by then: it crashed after teleports)
    const bool stored = d.is_written || st.info.stores_global_memory;
    {
        const bool timed = inplace_timed();
        const int64_t t0 = timed ? work_clock() : 0;
        uint64_t offset = 0, avail = 0;
        if (ID3D12Resource* in = inplace_buffer(base, &offset, &avail)) {
            const uint64_t words = inplace_words(size + (addr - base), avail), end = base + words * 4;
            D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
            u.Format = DXGI_FORMAT_R32_TYPELESS;
            u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
            u.Buffer.FirstElement = offset / 4;
            u.Buffer.NumElements = (UINT)words;
            u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
            ID3D12Resource* viewed = in;
            bool copied = false;
            if (LiveRange* r = live.holding(base, end)) {   // (inside a live copy: the copy; a home went live in live_prepare)
                buffer_use_now(copy_buf(*r), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                u.Buffer.FirstElement = (r->at + (base - r->lo)) / 4;
                viewed = copy_buf(*r);
                if (gp_on && bounce_mesh && r->fresh) gp_in_place(false, base, end, false, false, false);   // (the pool as the draw began)
                else if (gp_on) gp_live_copy(d.is_written, st.info.stores_global_memory, r->dirty, base, end);
                if (stored && !d.is_written && !r->dirty) {
                    static int logged;
                    if (logged++ == 0) logf("d3d12: a stage that stores global memory binds a clean live copy its descriptor only reads: it goes back as a written one");
                }
                if (stored) r->dirty = true;
            } else {
                if (!live.v.empty()) {   // (over part of a live copy: live_prepare sent it back, unless the views changed since)
                    std::vector<LiveRange> out;
                    live.take_over(base, end, &out);
                    if (!out.empty())
                        if (ID3D12GraphicsCommandList* l = cmd()) live_back(l, out);
                }
                if (stored) leave_yield(base, end, true);
                if (stored)   // (written in place over part of a home: the pool changes under it)
                    for (uint64_t lo : homes.over(base, end)) homes.drop(lo);
            }
            // (a draw's copy only in a home: its take is made again on the next list after the copy (copy_split), and the bounce
            // ring's slot would go with this one)
            if (viewed == in && (bounce_here || bounce_draw) && st.storage_atomics && d.is_written && !bare &&
                words * 4 <= (bounce_mesh ? std::min(bounce_cap(), kMeshBounceCap) : bounce_cap()) && bounce_alone(s, st, d, k, base, end)) {
                ID3D12GraphicsCommandList* l = cmd();
                if (l && homes_on()) back_diff_ready();   // (the shadows, before the first home)
                Home* h = l && homes_on() && end <= kHomesBelow
                              ? homes.make(base, end, in, offset, home_frame, dev.fence->GetCompletedValue())
                              : nullptr;
                ID3D12Resource* to = h ? home_buf.get() : bounce_buf.get();
                const uint64_t slot = h ? h->at : l && !bounce_draw ? bounce.alloc(words * 4, 256) : kNone;
                if (l && slot != kNone && live.add({base, end, in, offset, slot, h ? to : nullptr, true, bounce_draw != nullptr})) {
                    diag_aside("the bounce: copies into VRAM");
                    buffer_use(l, in, D3D12_RESOURCE_STATE_COPY_SOURCE);
                    buffer_use(l, to, D3D12_RESOURCE_STATE_COPY_DEST);
                    l->CopyBufferRegion(to, slot, in, offset, words * 4), list_copied();
                    if (h) shadow_copy(l, slot, words * 4);
                    buffer_use(l, to, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                    diag_aside_end();
                    live_in_bytes += (int64_t)words * 4;
                    if (h) h->gen = memory_generation(), h->live = true;
                    fresh_n += bounce_draw != nullptr;
                    u.Buffer.FirstElement = slot / 4;
                    viewed = to;
                    copied = true;
                    if (!bounce_draw && st_bounced++ == 0)
                        logf("d3d12: a dispatch's atomics write a storage buffer of a pool opened in place: it runs on a copy in "
                             "VRAM, live until it goes back, and kept for the range's next bounce ("
                             "RX_D3D12_LIVE_BOUNCE=0: back after each dispatch; RX_D3D12_BOUNCE_HOMES=0: not kept)");
                    if (bounce_mesh && st_bounced_mesh++ == 0)
                        logf("d3d12: a mesh draw's stages write a storage buffer of a pool opened in place (%llu bytes): they run on "
                             "a home in VRAM, which goes back right after the draw (RX_D3D12_MESH_BOUNCE)",
                             (unsigned long long)words * 4);
                    if (bounce_draw && !bounce_mesh && st_bounced_draws++ == 0)
                        logf("d3d12: a draw's atomics write a storage buffer of a pool opened in place: it runs on a home in VRAM "
                             "as a dispatch's would, copied in on the list before the draw's own");
                } else if (h) {
                    homes.drop(h->lo);   // (made for a copy that did not go live)
                }
            }
            // (the VRAM mirrors: a view the stage may store through is marked, and only another may take a mirror. A pointer table's pool takes
            // the mirror whoever binds it, as Vulkan binds those pools: the GPU's, a store through one kept in the mirror, as the reads of it there find it)
            bool mirrored = false;
            const bool gpu_pool = d.cbuf_index == 0 && d.cbuf_offset == 0x880 && d.count == 3;
            if (mirrors_wanted() && stored) mark_view(st, d, k, base, end, 0);
            if (stored && viewed == in && !gpu_pool) direct_mark(base, end);
            if (mirrors_wanted() && viewed == in && (!stored || gpu_pool))
                if (ID3D12Resource* m = mirror_read(in, base - offset, base + avail, base, end, &mst.ssbo); m != in) {
                    viewed = m, mirrored = true;
                    buffer_use_now(m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                }
            if (viewed == in) leave_yield(base, end);
            if (gp_on && (copied || viewed == in || mirrored))   // (a live copy of it: gp_live_copy, above)
                gp_in_place(copied && !bounce_mesh, base, end, gpu_pool && !copied, mirrored, mirror_pages_on());
            sysmem_reads += viewed == in;   // (in the pool, in system memory: RX_D3D12_GPU_TIMES' draws)
            read_census(st.nvn_stage >= 6 ? kReadMesh : st.nvn_stage == 5 ? kReadCompute : kReadGraphics,
                        mirrored                       ? kInMirror
                        : viewed != in                 ? kInCopy
                        : d.is_written                 ? kInPlaceWritten
                        : st.info.stores_global_memory ? kInPlaceStores
                                                       : marked_where(base, end),
                        end - base);
            raw_uav(viewed, u, at);
            // (the pool too when bounced: the stage's other views of it)
            buffer_use_now(in, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            inplace_count(timed ? work_clock() - t0 : -1, (int64_t)words * 4);
            if (dlog) {
                char b[140];
                snprintf(b, sizeof b, " ssbo c%u+%#x %#llx+%#llx%s in place%s%s;", d.cbuf_index, off, (unsigned long long)addr,
                         (unsigned long long)size, bare ? " (bare)" : "", d.is_written ? " written" : "",
                         copied      ? ", bounced through VRAM"
                         : mirrored  ? ", in its pool's VRAM mirror"
                         : viewed != in ? ", in a live copy in VRAM"
                                        : "");
                *dlog += b;
            }
            return true;
        }
    }
    if (gp_on) gp_note(kGpSnapshot);   // (a snapshot in the storage ring: not in the table)
    if (n > kStorageCap) {
        static int logged;
        if (logged++ < 8)
            logf("d3d12: a storage buffer of %llu bytes is read as its first %llu", (unsigned long long)n,
                 (unsigned long long)kStorageCap);
        n = kStorageCap;
    }
    if (d.is_written) {
        static int logged;
        if (logged++ < 4) logf("d3d12: a shader writes a storage buffer: its stores stay on the GPU, in the snapshot it was given");
    }
    const uint64_t got = storage.alloc(n, 256);
    if (got == kNone) return false;
    const int64_t t0 = work_clock();
    leave_cpu_read(base, n);
    ub_read(base, storage_cpu + got, n);   // (with the stream's uniform updates over it)
    work_add(kWorkStorage, work_clock() - t0, (int64_t)n);
    D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
    u.Format = DXGI_FORMAT_R32_TYPELESS;
    u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
    u.Buffer.FirstElement = got / 4;
    u.Buffer.NumElements = (UINT)(n / 4);
    u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
    view_uav(storage_buf.get(), nullptr, &u, at);
    if (dlog) {
        char b[120];
        snprintf(b, sizeof b, " ssbo c%u+%#x %#llx+%#llx%s;", d.cbuf_index, off, (unsigned long long)addr, (unsigned long long)size,
                 d.is_written ? " written" : "");
        *dlog += b;
    }
    return true;
}

int64_t st_samps_memo = 0, st_samps_asked = 0;   // (replay_mu, RX_D3D12_MEMOS & 16: rings_line's window)
/// (replay_mu, RX_D3D12_MEMOS & 16) A stage's last sampler table, a slot each by the stage, by what it was made of: what each
/// sampler register took (its sampler id, or none, and whether its texture is a shadow's), the sampler registrations'
/// generation, the heap's round and the border mode (another stage's in the slot with the same is the same table). Half the market's draws bind the same textures as their stage's last, and making
/// the table (each sampler's parameters looked up and described, the table hashed) took 3 % of the replay thread's time on
/// the CPU there
struct SampAsked {
    uint64_t gen = 0, round = 0;
    int border = 0;
    float bias = 0;   // (options_texture_bias)
    uint32_t first = 0;
    std::vector<uint32_t> keys;
};
constexpr size_t kSampsAsked = 1024;
SampAsked samps_asked[kSampsAsked];
/// A sampler register's key: the sampler id its texture's handle names (bit 1 set), and bit 0 when its texture is a shadow's
/// (0: a default sampler)
uint32_t sampler_key(uint32_t h, bool depth) { return (h ? (h >> 20) << 2 | 2u : 0u) | (depth ? 1u : 0u); }
/// The sampler descriptions of the keys (sampler_key's)
/// bias: added to the LOD bias of those the game biases below 0, its world's materials (options_texture_bias)
void samplers_of(const std::vector<uint32_t>& keys, std::vector<D3D12_SAMPLER_DESC>& samps, float bias) {
    samps.assign(keys.size(), default_sampler());
    for (size_t r = 0; r < keys.size(); r++) {
        const uint32_t k = keys[r];
        const bool depth = k & 1;
        nvn_samp_par sp;
        // (a shadow texture's sampler compares: D3D12 takes the comparison from the sampler, the default's too)
        if (k & 2 && sampler_of((int)(k >> 2), &sp)) {
            sampler_desc(sp, depth, 0, &samps[r]);
            float& lod = samps[r].MipLODBias;
            if (lod < 0.0f) lod = std::max(lod + bias, (float)D3D12_MIP_LOD_BIAS_MIN);
        } else if (depth) {
            samps[r].Filter = D3D12_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR;
            samps[r].ComparisonFunc = D3D12_COMPARISON_FUNC_LESS_EQUAL;
        }
    }
}

/// A stage's sampler table for its sampler registers' keys (sampler_key's; samps: the thread's to describe them in): the
/// stage's last when nothing it was made under moved (RX_D3D12_MEMOS & 16), else sampler_table's
uint32_t stage_samplers(const Stage& st, const std::vector<uint32_t>& keys, std::vector<D3D12_SAMPLER_DESC>& samps) {
    const bool memo = memos_now.load(std::memory_order_relaxed) & 16;
    SampAsked* a = memo ? &samps_asked[((uintptr_t)&st * 0x9E3779B97F4A7C15ull) >> 54] : nullptr;
    static_assert(kSampsAsked == 1u << (64 - 54), "the hash's bits are the memo's slots");
    const uint64_t gen = sampler_generation();
    const int border = border_mode();
    const float bias = options_texture_bias();
    if (a) st_samps_asked++;
    if (a && !a->keys.empty() && a->gen == gen && a->round == samplers.resets && a->border == border && a->bias == bias &&
        a->keys == keys)
        return st_samps_memo++, a->first;
    samplers_of(keys, samps, bias);
    const uint32_t first = sampler_table(samps.data(), (uint32_t)samps.size());
    // (the heap's round after the table: a full heap moved it, and the table is the next heap's)
    if (a) a->gen = gen, a->round = samplers.resets, a->border = border, a->bias = bias, a->first = first, a->keys = keys;
    return first;
}

/// One stage's descriptors written: false when a ring has no room. When the sampler heap in use was full (samplers.resets
/// moved), the tables taken before are in the heap left: the caller takes them again
bool stage_tables(const State& s, const Stage& st, Tables* t) {
    const Shader::Info& info = st.info;
    for (int c = 0; c < kClasses; c++) t->n[c] = st.count[c];
    const uint64_t views_n = (uint64_t)t->n[kCbv] + t->n[kSrv] + t->n[kUav];
    if (views_n) {
        t->first = views.alloc(views_n, 1);
        if (t->first == kNone) return false;
    }
    const uint64_t srv0 = t->first + t->n[kCbv], uav0 = srv0 + t->n[kSrv];
    ViewCopyScope copy_scope;
    thread_local std::vector<uint8_t> written;   // (kept: a draw's tables allocate nothing)
    written.assign(views_n, 0);
    const auto mark = [&](uint64_t slot) {
        if (slot - t->first < views_n) written[slot - t->first] = 1;
    };
    // constant buffers
    for (size_t i = 0; i < info.constant_buffer_descriptors.size() && i < st.cbuf_reg.size(); i++) {
        const uint16_t reg = st.cbuf_reg[i];
        if (reg == Stage::kNoReg) continue;
        const auto& d = info.constant_buffer_descriptors[i];
        for (uint32_t k = 0; k < d.count && reg + k < t->n[kCbv]; k++) {
            D3D12_GPU_VIRTUAL_ADDRESS va;
            uint32_t size;
            if (!constant_buffer(s, st, d.index + k, &va, &size)) return false;
            if (!va && d.index + k < info.constant_buffer_used_sizes.size() && info.constant_buffer_used_sizes[d.index + k]) {
                static int told;   // (a constant buffer the stage reads and nothing binds: its view null)
                if (told++ < 24)
                    logf("d3d12: draws: NVN stage %d reads %u bytes of constant buffer %u, which nothing binds: a null view",
                         st.nvn_stage, info.constant_buffer_used_sizes[d.index + k], d.index + k);
            }
            cbv_at(va, (size + 255) & ~255u, view_at(t->first + reg + k));
            mark(t->first + reg + k);
        }
    }
    // textures and their samplers (a combined sampler's register is its texture's)
    thread_local std::vector<D3D12_SAMPLER_DESC> samps;
    thread_local std::vector<uint32_t> skeys;
    skeys.assign(t->n[kSampler], 0);
    for (size_t i = 0; i < info.texture_descriptors.size() && i < st.tex_reg.size(); i++) {
        const uint16_t reg = st.tex_reg[i];
        if (reg == Stage::kNoReg) continue;
        const auto& d = info.texture_descriptors[i];
        if (dlog && reg + d.count > t->n[kSrv]) {   // (registers past the table's: not bound)
            char b[96];
            snprintf(b, sizeof b, " t%zu: registers %u+%u past the table's %u;", i, (unsigned)reg, d.count, t->n[kSrv]);
            *dlog += b;
        }
        for (uint32_t k = 0; k < d.count && reg + k < t->n[kSrv]; k++) {
            const uint32_t h = d.handle_is_pointer_word ? 0 : handle_of(s, st, d, k);
            const D3D12_CPU_DESCRIPTOR_HANDLE at = view_at(srv0 + reg + k);
            if (dlog) {   // (which descriptor, which register; and why none is bound when none is)
                char b[120];
                int n = snprintf(b, sizeof b, " t%zu.%u r%u", i, k, (unsigned)(reg + k));
                if (!h)
                    snprintf(b + n, sizeof b - n, " %s c%u+%#x;",
                             d.handle_is_pointer_word ? "a pointer word, no texture:" : "handle 0 at", d.cbuf_index,
                             d.cbuf_offset + (k << d.size_shift));
                *dlog += b;
            }
            if (!h || !texture_view(s, h, d, at))
                null_srv(at, srv_dimension(d.type, d.is_multisample),
                         d.is_integer ? DXGI_FORMAT_R32_UINT : d.is_depth ? DXGI_FORMAT_R32_FLOAT : DXGI_FORMAT_R8G8B8A8_UNORM);
            mark(srv0 + reg + k);
            if (reg + k >= skeys.size()) continue;
            skeys[reg + k] = sampler_key(h, d.is_depth);
            if (dlog) {   // (its sampler: address modes, border colour)
                samplers_of(skeys, samps, options_texture_bias());
                const D3D12_SAMPLER_DESC& sd = samps[reg + k];
                char b[128];
                snprintf(b, sizeof b, " s%u filter %#x address %d/%d/%d border (%g %g %g %g);", (unsigned)(reg + k), (unsigned)sd.Filter,
                         (int)sd.AddressU, (int)sd.AddressV, (int)sd.AddressW, sd.BorderColor[0], sd.BorderColor[1], sd.BorderColor[2],
                         sd.BorderColor[3]);
                *dlog += b;
            }
        }
    }
    // texel buffers (SRVs) and image buffers (UAVs)
    for (size_t i = 0; i < info.texture_buffer_descriptors.size() && i < st.texbuf_reg.size(); i++) {
        const uint16_t reg = st.texbuf_reg[i];
        if (reg == Stage::kNoReg) continue;
        for (uint32_t k = 0; k < info.texture_buffer_descriptors[i].count && reg + k < t->n[kSrv]; k++) {
            null_srv(view_at(srv0 + reg + k), D3D12_SRV_DIMENSION_BUFFER, DXGI_FORMAT_R32_UINT);
            mark(srv0 + reg + k);
        }
    }
    for (size_t i = 0; i < info.image_buffer_descriptors.size() && i < st.imgbuf_reg.size(); i++) {
        const uint16_t reg = st.imgbuf_reg[i];
        if (reg == Stage::kNoReg) continue;
        for (uint32_t k = 0; k < info.image_buffer_descriptors[i].count && reg + k < t->n[kUav]; k++) {
            null_uav(view_at(uav0 + reg + k), D3D12_UAV_DIMENSION_BUFFER, DXGI_FORMAT_R32_UINT, false);
            mark(uav0 + reg + k);
        }
    }
    // images and storage buffers (UAVs)
    for (size_t i = 0; i < info.image_descriptors.size() && i < st.img_reg.size(); i++) {
        const uint16_t reg = st.img_reg[i];
        if (reg == Stage::kNoReg) continue;
        const auto& d = info.image_descriptors[i];
        for (uint32_t k = 0; k < d.count && reg + k < t->n[kUav]; k++) {
            const uint32_t h = handle_of(s, st, d, k);
            const D3D12_CPU_DESCRIPTOR_HANDLE at = view_at(uav0 + reg + k);
            if (!h || !image_view(h, d, at))
                null_uav(at, uav_dimension(d.type), d.is_integer ? DXGI_FORMAT_R32_UINT : DXGI_FORMAT_R8G8B8A8_UNORM, false);
            mark(uav0 + reg + k);
        }
    }
    for (size_t i = 0; i < info.storage_buffers_descriptors.size() && i < st.ssbo_reg.size(); i++) {
        const uint16_t reg = st.ssbo_reg[i];
        if (reg == Stage::kNoReg) continue;
        const auto& d = info.storage_buffers_descriptors[i];
        for (uint32_t k = 0; k < std::max(1u, d.count) && reg + k < t->n[kUav]; k++) {
            const D3D12_CPU_DESCRIPTOR_HANDLE at = view_at(uav0 + reg + k);
            if (!storage_view(s, st, d, k, at)) null_uav(at, D3D12_UAV_DIMENSION_BUFFER, DXGI_FORMAT_R32_TYPELESS, true);
            mark(uav0 + reg + k);
        }
    }
    // (a register no descriptor named: null, so the table holds no stale view)
    for (uint64_t j = 0; j < views_n; j++) {
        if (written[j]) continue;
        const uint64_t slot = t->first + j;
        if (slot < srv0) {
            cbv_at(0, 0, view_at(slot));
        } else if (slot < uav0) {
            null_srv(view_at(slot), D3D12_SRV_DIMENSION_TEXTURE2D, DXGI_FORMAT_R8G8B8A8_UNORM);
        } else {
            null_uav(view_at(slot), D3D12_UAV_DIMENSION_BUFFER, DXGI_FORMAT_R32_TYPELESS, true);
        }
    }
    if (!skeys.empty()) t->samplers = stage_samplers(st, skeys, samps);
    return true;
}

/// Every stage's tables
bool program_tables(const State& s, const Program& p, Tables* t) {
    ViewCopyScope copy_scope;
    for (size_t k = 0; k < p.stages.size() && k < 2; k++)
        if (!stage_tables(s, p.stages[k], &t[k])) return false;
    return true;
}

// doc: docs/d3d12.md#6-sync
/// Whether a draw begins a command list of its own: the open list holds a copy or a resolve since its last draw. On the
/// Intel Arc B580 (Battlemage) a draw recorded after a copy in the same list faulted now and then (DRED: a page fault in
/// that draw, at an address no resource holds); in a list of its own it did not. Non-Battlemage GPUs and
/// RX_D3D12_NO_COPY_SPLIT=1 record the draw on the copy's list; RX_D3D12_NO_COPY_SPLIT=0 forces splits on any GPU
bool copy_split_due() {
    static const bool on = [] {
        const char* env = getenv("RX_D3D12_NO_COPY_SPLIT");
        const bool keep =
            (env && *env) ? (atoi(env) == 0) : battlemage();
        if (!keep)
            logf("d3d12: %s: a draw after a copy is recorded on the copy's command list",
                 (env && *env) ? "RX_D3D12_NO_COPY_SPLIT" : "non-Battlemage GPU");
        return keep;
    }();
    // (a mesh batch waiting: recorded first, its copies are the open list's then; the draw after them begins one of its own)
    return on && (copied_at == flushes || (mesh_batch_pending && mesh_batch_copies));
}

/// The mesh fallback's own copies (its headers, counts and arguments) told from the rest, for the rings line alone: while one
/// lives they are recorded, and a list that held no copy before has theirs only. copy_split_due does not ask
struct MeshCopies {
    const bool alone = copied_at != flushes || mesh_copied_at == flushes;
    MeshCopies() = default;
    ~MeshCopies() {
        if (alone && copied_at == flushes) mesh_copied_at = flushes;
    }
    MeshCopies(const MeshCopies&) = delete;
    MeshCopies& operator=(const MeshCopies&) = delete;
};

/// (take_all, before a draw's take) the open list sent when the draw is due to begin one of its own. Counted: those for the
/// mesh fallback's copies alone, and those sent while the GPU had run past every list, which it waited for in any case
void copy_split(bool global) {
    if (!copy_split_due()) return;
    if (mesh_batch_pending) mesh_batch_emit();   // (as cmd_flush does first: its copies are counted as the fallback's)
    st_splits++;
    if (!global) st_splits_bare++;
    st_splits_mesh += mesh_copied_at == flushes;
    st_splits_idle += dev.fence->GetCompletedValue() >= dev.signaled;
    const OnTheWay way;
    cmd_flush();
}

/// What a draw or a dispatch takes from the rings, taken again when the open list went to the GPU on the way (a ring or the
/// sampler heap was full): what it took before is freed with that list's work, and may be written over before its own runs. A
/// draw's (draw: 1, 2 with global memory) is taken on a list of its own when the open one holds a copy (copy_split), its take's
/// copies too (a texture's upload, a live copy's way back): those go with the list, and the take is made again on the next
template <class F>
bool take_all(F&& take, int draw = 0) {
    for (int attempt = 0; attempt < 4; attempt++) {
        if (draw) copy_split(draw == 2);
        const uint64_t f0 = flushes, r0 = samplers.resets;
        gp_reset();   // (RX_D3D12_GP_TABLE=3: the take's bindings decide, each attempt's own)
        if (!take()) return false;
        if (flushes == f0 && samplers.resets == r0 && !(draw && copy_split_due())) return true;
    }
    return false;
}

/// One stage's tables at the root parameters of stage k (a graphics root's vertex 0 and fragment 1; the compute root's 0)
void set_stage_tables(ID3D12GraphicsCommandList* l, bool compute, size_t k, const Tables& t) {
    const UINT base = 2 + (UINT)k * kTables;
    const uint64_t slots[3] = {t.first, t.first + t.n[kCbv], t.first + t.n[kCbv] + t.n[kSrv]};
    for (UINT c = 0; c < 3; c++) {
        const D3D12_GPU_DESCRIPTOR_HANDLE h = view_gpu_at(t.n[c] ? slots[c] : 0);
        if (compute) l->SetComputeRootDescriptorTable(base + c, h);
        else l->SetGraphicsRootDescriptorTable(base + c, h);
    }
    const D3D12_GPU_DESCRIPTOR_HANDLE sh{samp_gpu.ptr + (UINT64)(t.n[kSampler] ? t.samplers : 0) * samp_step};
    if (compute) l->SetComputeRootDescriptorTable(base + 3, sh);
    else l->SetGraphicsRootDescriptorTable(base + 3, sh);
}

void set_tables(ID3D12GraphicsCommandList* l, bool compute, const Program& p, const Tables* t) {
    for (size_t k = 0; k < p.stages.size() && k < 2; k++) set_stage_tables(l, compute, k, t[k]);
}

void set_heaps(ID3D12GraphicsCommandList* l) {
    if (heaps_set_at == flushes) return;
    ID3D12DescriptorHeap* heaps[2] = {view_heap.get(), samp_heap};
    l->SetDescriptorHeaps(2, heaps);
    heaps_set_at = flushes;
}

/// The open list's pipeline: set unless the list has it already (since its last send; list_state_lost forgets it)
void set_pso(ID3D12GraphicsCommandList* l, ID3D12PipelineState* pso) {
    if (pso_at == flushes && pso_set == pso) {
        st_pso_kept++;
        return;
    }
    l->SetPipelineState(pso);
    pso_set = pso;
    pso_at = flushes;
    st_pso_sets++;
}

/// The open list's primitive topology, the same way
void set_topology(ID3D12GraphicsCommandList* l, D3D12_PRIMITIVE_TOPOLOGY t) {
    if (topology_at == flushes && topology_set == t) return;
    l->IASetPrimitiveTopology(t);
    topology_set = t;
    topology_at = flushes;
}

/// The draw's push block in out. Returns whether its global loads must search (RX_D3D12_GP_TABLE=3 or 4: gp_rule), which with
/// 4 picks a graphics or compute program's pipeline (gp_two: no bit pushed then)
bool push_block(const Program& p, uint32_t width, uint32_t height, uint32_t out[kPushWords]) {
    std::memset(out, 0, kPushWords * 4);
    uint8_t* b = reinterpret_cast<uint8_t*>(out);
    const float one = 1.0f;
    std::memcpy(b + Shader::Backend::SPIRV::RESCALING_LAYOUT_DOWN_FACTOR_OFFSET, &one, 4);
    uint64_t table = 0;
    if (pages_cpu) {   // (guest memory's page table, as the Vulkan back end pushes it to every program: the pools all in it first)
        pools_open_all();
        table = (mirror_pages_on() ? kMirrorPagesView : kPagesView) << 32;
    }
    // (RX_D3D12_GP_TABLE=3: bit 0 sends the draw's global loads through the search first, spirv_emit_context.cpp table_per_draw;
    // clear, they read the table alone. As gp_rule says, with its clean live copies looked at again now that every stage took
    // its views; RX_D3D12_GP_TABLE_DRAWS=1 every draw searching, =2 none. With no table: the search, whose own lookup finds none.
    // RX_D3D12_GP_TABLE=4: the same rule, a graphics or compute program's draw choosing its pipeline by it, no bit pushed)
    bool search = false;
    if (gp_decides()) {
        if (!table) gp_note(kGpNoTable);
        for (const auto& [lo, hi] : gp_rule.clean) {
            if (gp_rule.search) break;
            if (const LiveRange* r = live.holding(lo, hi); r && r->dirty) gp_note(kGpCopyDirty);
        }
        const int draws = list_switches().gp_draws;
        search = !table || (draws == 1 || (draws == 0 && gp_rule.search));
        gp_rule.draws++;
        if (gp_rule.search) {
            gp_rule.searched++;
            if (gp_rule.why >= 0) gp_rule.by[gp_rule.why]++;
        }
        if (search && gp_per_draw(p)) table |= 1;
    }
    if (table) std::memcpy(b + Shader::Backend::SPIRV::GUEST_PAGES_PUSH_OFFSET, &table, 8);
    bool render_area = false;
    for (const Stage& st : p.stages) render_area |= st.info.uses_render_area;
    if (render_area) {   // (at the block's own offset, 0, over the rescaling words: gpu/vk/vk_draw.cpp push_constants)
        const float ra[4] = {(float)width, (float)height, 0.0f, 0.0f};
        std::memcpy(b + Shader::Backend::SPIRV::RENDERAREA_LAYOUT_OFFSET, ra, sizeof ra);
    }
    return search;
}

// ---------------------------------------------------------------- pipelines

/// Said once: a draw of both faces whose stencil references or masks differ from face to face. D3D12's plain state has one of
/// each (d3d_pipeline.cpp fixed_state, bind_targets), so both faces take the front's
void faces_apart(const State& s, const Fixed& fx) {
    static bool told = false;   // (replay_mu)
    if (told || !fx.depth.StencilEnable || s.poly.cull != NVN_FACE_NONE) return;
    const uint32_t apart = (s.stencil_ref[0] ^ s.stencil_ref[1]) | (s.stencil_mask[0] ^ s.stencil_mask[1]) |
                           (s.stencil_value_mask[0] ^ s.stencil_value_mask[1]);
    if (!(apart & 0xFF)) return;
    told = true;
    logf("d3d12: a draw's faces have stencil references or masks of their own (reference, write and read mask: front %#x %#x %#x, "
         "back %#x %#x %#x): both take the front's", s.stencil_ref[0] & 0xFF, s.stencil_mask[0] & 0xFF,
         s.stencil_value_mask[0] & 0xFF, s.stencil_ref[1] & 0xFF, s.stencil_mask[1] & 0xFF, s.stencil_value_mask[1] & 0xFF);
}

/// A pipeline, made on a worker or where a draw waits for it first (d3d_jobs.cpp)
struct Pipe {
    JobRef job;                          // its making: pso is read once it is done (pipe_made)
    Ref<ID3D12PipelineState> pso;        // (null: the device refused it, or pipes_let_go let it go)
    D3D12_INPUT_ELEMENT_DESC e[16]{};    // (a graphics pipeline's input elements, for the worker)
    std::function<void()> make;          // (its job's work, queued again when one asks for it once it was let go: pipe_use)
    bool let_go = false;                 // (replay_mu) its pso let go by pipes_let_go while unused
    bool back = false;                   // (replay_mu) made again after it was let go: waited for, never left out (pipe_ready)
    int64_t used = 0;                    // (replay_mu) the present it was last asked for at
    int retried = 0;                     // (replay_mu) its remakes the device refused, tried again (pipe_use)
    int64_t retry_at = 0;                // (replay_mu) and the present the next is due at
};
std::unordered_map<uint64_t, std::unique_ptr<Pipe>> pipelines;   // (replay_mu) by state key

// doc: docs/d3d12.md#37-the-pipeline-store
// The store's graphics pipelines made again from their shaders on the idle lane: Intel's driver draws slower with a pipeline
// its blob made (the B580's scene pass 4.3 ms, not 3.1). Each waits here for a present to put it in place (pipes_remade)
struct Remade {
    Pipe* pe;                    // (pipelines never lets one go)
    ID3D12PipelineState* pso;    // (a reference, held)
};
std::mutex remade_mu;
std::vector<Remade> remade;          // (remade_mu) made, not in place yet
std::atomic<int> remakes_left{0};    // the store's graphics pipelines being made again or waiting here
struct Retired {
    uint64_t at;                 // (the fence value that ends the work that drew with it)
    ID3D12PipelineState* pso;    // (a reference, held)
};
std::deque<Retired> retired;         // (replay_mu) the blobs' pipelines put out of use, oldest first

/// The pipelines the GPU is done with, released on a thread of their own. Intel's driver may keep a Release for seconds:
/// made at the present under replay_mu, they held the picture and the game for 1.4 to 76 s, 16 times in 20 minutes with a map
/// load every 25 s or so (A750)
struct PipesFreed {
    std::mutex mu;
    std::condition_variable cv;
    std::deque<ID3D12PipelineState*> waiting;   // (mu) a reference each, oldest first
    size_t left = 0;                            // (mu) waiting, and the one being released
    bool started = false;                       // (mu)
};
PipesFreed& pipes_freed() {
    static PipesFreed* f = new PipesFreed;   // (kept for the run: its thread outlives the statics)
    return *f;
}
void pipes_freed_main() {
    PipesFreed& f = pipes_freed();
    std::unique_lock<std::mutex> lk(f.mu);
    for (;;) {
        f.cv.wait(lk, [&] { return !f.waiting.empty(); });
        ID3D12PipelineState* pso = f.waiting.front();
        f.waiting.pop_front();
        lk.unlock();
        const auto t0 = std::chrono::steady_clock::now();
        pso->Release();
        const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
        static int told = 0;
        if (ms >= 1000 && told++ < 8)
            logf("d3d12: the driver took %lld ms to release a pipeline (on a thread of its own: nothing waits for it)", (long long)ms);
        lk.lock();
        f.left--;
    }
}
/// pso's last reference handed to that thread
void pipe_free(ID3D12PipelineState* pso) {
    PipesFreed& f = pipes_freed();
    {
        std::lock_guard<std::mutex> g(f.mu);
        f.waiting.push_back(pso), f.left++;
        if (!f.started) f.started = true, std::thread(pipes_freed_main).detach();   // (Longshot ends in ExitProcess: nothing joins it)
    }
    f.cv.notify_one();
}
size_t pipes_freed_left() {
    PipesFreed& f = pipes_freed();
    std::lock_guard<std::mutex> g(f.mu);
    return f.left;
}
// (the end of the pipelines' release)

/// (graphics_pipeline's job) pe, made from the store's blob: made again from its shaders (d) on the idle lane, nothing
/// waiting, then put in place at a present
void remake_later(Pipe* pe, const D3D12_GRAPHICS_PIPELINE_STATE_DESC& d, uint64_t pkey) {
    remakes_left++;
    job_push_idle([pe, d, pkey] {
        ID3D12PipelineState* pso = nullptr;
        const int64_t t0 = work_clock();
        const HRESULT hr = dev.dev->CreateGraphicsPipelineState(&d, IID_PPV_ARGS(&pso));   // (not the store's blob again)
        work_add(kWorkRemade, work_clock() - t0);
        if (FAILED(hr) || !pso) {   // (the blob's stays)
            remakes_left--;
            return;
        }
        name_object(pso, "program %016llx", (unsigned long long)pkey);
        std::lock_guard<std::mutex> g(remade_mu);
        remade.push_back({pe, pso});
    });
}

uint64_t fixed_key(const Fixed& f, uint64_t h) {
    h = hash_of(f.blend.AlphaToCoverageEnable, h);
    h = hash_of(f.blend.IndependentBlendEnable, h);
    for (const D3D12_RENDER_TARGET_BLEND_DESC& r : f.blend.RenderTarget) {   // (field by field: each has padding)
        const uint32_t w[10] = {(uint32_t)r.BlendEnable,    (uint32_t)r.LogicOpEnable,  (uint32_t)r.SrcBlend,
                                (uint32_t)r.DestBlend,      (uint32_t)r.BlendOp,        (uint32_t)r.SrcBlendAlpha,
                                (uint32_t)r.DestBlendAlpha, (uint32_t)r.BlendOpAlpha,   (uint32_t)r.LogicOp,
                                (uint32_t)r.RenderTargetWriteMask};
        h = hash_of(w, h);
    }
    h = hash_of(f.raster, h);
    const D3D12_DEPTH_STENCIL_DESC& d = f.depth;   // (field by field: it has padding)
    const uint32_t w[6] = {(uint32_t)d.DepthEnable, (uint32_t)d.DepthWriteMask, (uint32_t)d.DepthFunc, (uint32_t)d.StencilEnable,
                           d.StencilReadMask, d.StencilWriteMask};
    h = hash_of(w, h);
    h = hash_of(d.FrontFace, h);
    h = hash_of(d.BackFace, h);
    h = hash_of(f.sample_mask, h);
    h = hash_of(f.topology_type, h);
    return hash_of(f.strip_cut, h);
}

// doc: docs/d3d12.md#37-the-pipeline-store
/// A pipeline's key in the pipeline store: what made it, the same in every run. Each field of its description as a word of its
/// own, not the bytes between them (padding); what a pointer points to (shaders, input elements, stream output entries, their
/// names), not where it lies. Not the root signature (in the store's stamp: roots_hash) nor CachedPSO (what the store gives).
/// Two hashes of all of it, from two seeds (gpu/d3d12/tests/test_d3d12_pipeline_store.py)
struct PipeKeyer {
    PipeKey k{0x6a09e667f3bcc908ull, 0xbb67ae8584caa73bull};
    explicit PipeKeyer(char kind) { val(kind); }
    void bytes(const void* p, size_t n) {
        val((uint64_t)n);
        if (n) k.a = hash_bytes(p, n, k.a), k.b = hash_bytes(p, n, k.b ^ 0x3c6ef372fe94f82bull);
    }
    template <class T> void val(T v) {
        static_assert(std::is_trivially_copyable_v<T> && sizeof(T) <= 8);
        uint64_t w = 0;
        std::memcpy(&w, &v, sizeof v);
        k.a = hash_of(w, k.a), k.b = hash_of(w, k.b ^ 0x3c6ef372fe94f82bull);
    }
    void text(const char* t) { bytes(t, t ? strlen(t) : 0); }
    void shader(const D3D12_SHADER_BYTECODE& s) { bytes(s.pShaderBytecode, s.pShaderBytecode ? s.BytecodeLength : 0); }
};

PipeKey pipe_key(const D3D12_GRAPHICS_PIPELINE_STATE_DESC& d) {
    PipeKeyer k('G');
    for (const D3D12_SHADER_BYTECODE* s : {&d.VS, &d.PS, &d.DS, &d.HS, &d.GS}) k.shader(*s);
    const D3D12_STREAM_OUTPUT_DESC& so = d.StreamOutput;
    k.val(so.NumEntries);
    for (UINT i = 0; so.pSODeclaration && i < so.NumEntries; i++) {
        const D3D12_SO_DECLARATION_ENTRY& e = so.pSODeclaration[i];
        k.val(e.Stream), k.text(e.SemanticName), k.val(e.SemanticIndex), k.val(e.StartComponent), k.val(e.ComponentCount);
        k.val(e.OutputSlot);
    }
    k.val(so.NumStrides);
    for (UINT i = 0; so.pBufferStrides && i < so.NumStrides; i++) k.val(so.pBufferStrides[i]);
    k.val(so.RasterizedStream);
    k.val(d.BlendState.AlphaToCoverageEnable), k.val(d.BlendState.IndependentBlendEnable);
    for (const D3D12_RENDER_TARGET_BLEND_DESC& r : d.BlendState.RenderTarget) {
        k.val(r.BlendEnable), k.val(r.LogicOpEnable), k.val(r.SrcBlend), k.val(r.DestBlend), k.val(r.BlendOp);
        k.val(r.SrcBlendAlpha), k.val(r.DestBlendAlpha), k.val(r.BlendOpAlpha), k.val(r.LogicOp), k.val(r.RenderTargetWriteMask);
    }
    k.val(d.SampleMask);
    const D3D12_RASTERIZER_DESC& r = d.RasterizerState;
    k.val(r.FillMode), k.val(r.CullMode), k.val(r.FrontCounterClockwise), k.val(r.DepthBias), k.val(r.DepthBiasClamp);
    k.val(r.SlopeScaledDepthBias), k.val(r.DepthClipEnable), k.val(r.MultisampleEnable), k.val(r.AntialiasedLineEnable);
    k.val(r.ForcedSampleCount), k.val(r.ConservativeRaster);
    const D3D12_DEPTH_STENCIL_DESC& z = d.DepthStencilState;
    k.val(z.DepthEnable), k.val(z.DepthWriteMask), k.val(z.DepthFunc), k.val(z.StencilEnable), k.val(z.StencilReadMask);
    k.val(z.StencilWriteMask);
    for (const D3D12_DEPTH_STENCILOP_DESC* f : {&z.FrontFace, &z.BackFace})
        k.val(f->StencilFailOp), k.val(f->StencilDepthFailOp), k.val(f->StencilPassOp), k.val(f->StencilFunc);
    k.val(d.InputLayout.NumElements);
    for (UINT i = 0; d.InputLayout.pInputElementDescs && i < d.InputLayout.NumElements; i++) {
        const D3D12_INPUT_ELEMENT_DESC& e = d.InputLayout.pInputElementDescs[i];
        k.text(e.SemanticName), k.val(e.SemanticIndex), k.val(e.Format), k.val(e.InputSlot), k.val(e.AlignedByteOffset);
        k.val(e.InputSlotClass), k.val(e.InstanceDataStepRate);
    }
    k.val(d.IBStripCutValue), k.val(d.PrimitiveTopologyType), k.val(d.NumRenderTargets);
    for (const DXGI_FORMAT f : d.RTVFormats) k.val(f);
    k.val(d.DSVFormat), k.val(d.SampleDesc.Count), k.val(d.SampleDesc.Quality), k.val(d.NodeMask), k.val(d.Flags);
    return k.k;
}

PipeKey pipe_key(const D3D12_COMPUTE_PIPELINE_STATE_DESC& d) {
    PipeKeyer k('C');
    k.shader(d.CS);
    k.val(d.NodeMask), k.val(d.Flags);
    return k.k;
}

/// A pipeline made on a worker: from the pipeline store's blob of it when it has one (CachedPSO: the driver compiles nothing),
/// as before when it has none or the driver refuses it, and then kept in the store. stored: whether the store's blob made it
template <class Desc>
HRESULT make_pipeline(const Desc& d, Ref<ID3D12PipelineState>& out, bool* stored) {
    const auto create = [&out](const Desc& c) {
        if constexpr (std::is_same_v<Desc, D3D12_COMPUTE_PIPELINE_STATE_DESC>)
            return dev.dev->CreateComputePipelineState(&c, IID_PPV_ARGS(out.put()));
        else
            return dev.dev->CreateGraphicsPipelineState(&c, IID_PPV_ARGS(out.put()));
    };
    *stored = false;
    const PipeKey key = pipe_key(d);
    std::vector<uint8_t> blob;
    bool refused = false;
    if (pipestore_find(key, blob)) {
        Desc c = d;
        c.CachedPSO = {blob.data(), blob.size()};
        const HRESULT hr = create(c);
        if (SUCCEEDED(hr)) return *stored = true, hr;
        out.reset();
        refused = true;
        static std::atomic<int> told{0};
        if (told++ < 8)
            logf("d3d12: the pipeline store: the driver refused a blob (%#lx): the pipeline is made again", (unsigned long)hr);
    }
    const HRESULT hr = create(d);
    if (SUCCEEDED(hr)) pipestore_add(key, out.get(), refused);
    return hr;
}

int64_t pipes_present = 0;     // (replay_mu) the present pipes_let_go last saw
int64_t pipes_let_go_n = 0;    // (replay_mu) the pipelines let go in the run
int64_t pipes_back_n = 0;      // (replay_mu) and made again after

// doc: docs/d3d12.md#37-the-pipeline-store
/// (replay_mu) A pipeline a draw or dispatch asks for: the present noted (pipes_let_go lets go of those unused longest), and
/// one let go made again, its job queued as its first was (urgent: ahead of the jobs queued); its callers wait for it
/// (pipe_ready)
Pipe* pipe_use(Pipe* pe, bool urgent = false) {
    pe->used = pipes_present;
    if (pe->let_go) {
        pe->let_go = false;
        pe->back = true;
        pipes_back_n++;
        pe->job = job_push(pe->make, urgent);
    } else if (pe->back && pe->retried < 5 && job_done(pe->job) && !pe->pso.p) {
        // (its remake refused: VRAM short as it was let go for, mostly. Tried again after 60 presents, then twice as many each
        // time: with none, what it draws is gone for the session. The job done first: a worker writes pso until then)
        if (!pe->retry_at) {
            pe->retry_at = pipes_present + (60ll << pe->retried);
        } else if (pipes_present >= pe->retry_at) {
            pe->retried++, pe->retry_at = 0;
            pe->job = job_push(pe->make, urgent);
        }
    }
    return pe;
}

int64_t st_pipes_memo = 0, st_pipes_asked = 0;   // (replay_mu, RX_D3D12_MEMOS & 8: rings_line's window)
/// (replay_mu, RX_D3D12_MEMOS & 8) What graphics_pipeline found for the last draws, by all it keys a pipeline by, compared
/// whole: most draws follow one of the last few with the same program and state, and the key's hashes and the map took 3 %
/// of the replay thread's time on the CPU standing in the market. The map keeps each Pipe for the run: a pointer stays good
struct PipeAsked {
    const std::vector<Stage>* sv = nullptr;
    UINT nrt = 0, n = 0;
    DXGI_FORMAT dsv = DXGI_FORMAT_UNKNOWN;
    int samples = 0;
    DXGI_FORMAT rtv[8]{};
    D3D12_INPUT_ELEMENT_DESC e[16]{};
    Fixed fx;
    Pipe* pipe = nullptr;
};
constexpr int kPipesAsked = 8;
PipeAsked pipes_asked[kPipesAsked];
int pipes_asked_next = 0;
Pipe* pipe_asked(const std::vector<Stage>* sv, const Fixed& fx, const InputLayout& il, const DXGI_FORMAT rtv[8], UINT nrt,
                 DXGI_FORMAT dsv, int samples) {
    for (PipeAsked& a : pipes_asked)
        if (a.pipe && a.sv == sv && a.nrt == nrt && a.n == il.n && a.dsv == dsv && a.samples == samples &&
            !std::memcmp(a.rtv, rtv, sizeof a.rtv) && !std::memcmp(a.e, il.e, sizeof il.e[0] * il.n) &&
            !std::memcmp(&a.fx, &fx, sizeof fx))
            return a.pipe;
    return nullptr;
}
void pipe_keep(const std::vector<Stage>* sv, const Fixed& fx, const InputLayout& il, const DXGI_FORMAT rtv[8], UINT nrt,
               DXGI_FORMAT dsv, int samples, Pipe* pipe) {
    PipeAsked& a = pipes_asked[pipes_asked_next];
    pipes_asked_next = (pipes_asked_next + 1) % kPipesAsked;
    a.sv = sv, a.nrt = nrt, a.n = il.n, a.dsv = dsv, a.samples = samples, a.pipe = pipe;
    std::memcpy(a.rtv, rtv, sizeof a.rtv);
    std::memcpy(a.e, il.e, sizeof il.e[0] * il.n);
    std::memcpy(&a.fx, &fx, sizeof fx);
}

/// graphics_pipeline's: the pipeline by its state key, from the map or made
Pipe* graphics_pipeline_keyed(const std::vector<Stage>& sv, uint64_t pkey, const Fixed& fx, const InputLayout& il,
                              const DXGI_FORMAT rtv[8], UINT nrt, DXGI_FORMAT dsv, int samples) {
    uint64_t key = hash_of(&sv, 0x9e3779b97f4a7c15ull);
    key = fixed_key(fx, key);
    for (UINT i = 0; i < il.n; i++) {
        const D3D12_INPUT_ELEMENT_DESC& e = il.e[i];
        const uint32_t w[6] = {e.SemanticIndex, (uint32_t)e.Format, e.InputSlot, e.AlignedByteOffset, (uint32_t)e.InputSlotClass,
                               e.InstanceDataStepRate};
        key = hash_of(w, key);
    }
    key = hash_bytes(rtv, sizeof(DXGI_FORMAT) * 8, key);
    key = hash_of(nrt, key);
    key = hash_of(dsv, key);
    key = hash_of(samples, key);
    if (const auto it = pipelines.find(key); it != pipelines.end()) return pipe_use(it->second.get());
    auto made = std::make_unique<Pipe>();
    Pipe* pe = made.get();
    std::copy(il.e, il.e + il.n, pe->e);   // (their SemanticName: input_layout's literal)
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d{};
    d.pRootSignature = root_graphics.get();
    d.VS = {sv[0].dxil.data(), sv[0].dxil.size()};
    if (sv.size() > 1) d.PS = {sv[1].dxil.data(), sv[1].dxil.size()};
    d.BlendState = fx.blend;
    d.SampleMask = fx.sample_mask;
    d.RasterizerState = fx.raster;
    d.DepthStencilState = fx.depth;
    d.InputLayout = {pe->e, il.n};
    d.IBStripCutValue = fx.strip_cut;
    d.PrimitiveTopologyType = fx.topology_type;
    d.NumRenderTargets = nrt;
    for (UINT i = 0; i < 8; i++) d.RTVFormats[i] = i < nrt ? rtv[i] : DXGI_FORMAT_UNKNOWN;
    d.DSVFormat = dsv;
    d.SampleDesc.Count = (UINT)std::max(samples, 1);
    pe->make = [pe, d, pkey] {
        const int64_t t0 = work_clock();
        bool stored = false;
        const HRESULT hr = make_pipeline(d, pe->pso, &stored);
        const int64_t ns = work_clock() - t0;
        if (SUCCEEDED(hr)) name_object(pe->pso.get(), "program %016llx", (unsigned long long)pkey);
        work_add(stored ? kWorkStored : kWorkPipeline, ns);
        if (ns >= 250'000'000) {
            static std::atomic<int> told{0};
            if (told++ < 30) logf("d3d12: program %016llx's pipeline took %.0f ms to make", (unsigned long long)pkey, (double)ns / 1e6);
        }
        if (stored && SUCCEEDED(hr)) remake_later(pe, d, pkey);   // (Intel's GPUs draw faster with one made from its shaders)
        if (FAILED(hr)) {
            pe->pso.reset();
            static std::atomic<int> told{0};
            if (told++ < 40) {
                logf("d3d12: draws: program %016llx: no pipeline (%#lx): %u inputs, %u targets (first format %d), depth format %d, "
                     "%u samples",
                     (unsigned long long)pkey, (unsigned long)hr, d.InputLayout.NumElements, d.NumRenderTargets,
                     d.NumRenderTargets ? (int)d.RTVFormats[0] : 0, (int)d.DSVFormat, d.SampleDesc.Count);
                debug_messages();
            }
        }
    };
    pe->job = job_push(pe->make);
    pipelines.emplace(key, std::move(made));
    return pipe_use(pe);
}

// doc: docs/d3d12.md#36-workers
/// A graphics pipeline for a made program and the draw's state, by state key (the last draws' first, RX_D3D12_MEMOS & 8): made on a worker (job_push), its description
/// copied for it (the draw's input elements are gone by then; the program's DXIL stays where it is for the run). search
/// (RX_D3D12_GP_TABLE=4): with S's stages (Program::search), not T's
Pipe* graphics_pipeline(const Program& p, const Fixed& fx, const InputLayout& il, const DXGI_FORMAT rtv[8], UINT nrt,
                        DXGI_FORMAT dsv, int samples, bool search = false) {
    const std::vector<Stage>& sv = search && !p.search.empty() ? p.search : p.stages;
    const bool memo = memos_now.load(std::memory_order_relaxed) & 8;
    if (memo) {
        st_pipes_asked++;
        if (Pipe* pe = pipe_asked(&sv, fx, il, rtv, nrt, dsv, samples)) return st_pipes_memo++, pipe_use(pe);
    }
    Pipe* const pe = graphics_pipeline_keyed(sv, p.key, fx, il, rtv, nrt, dsv, samples);
    if (memo) pipe_keep(&sv, fx, il, rtv, nrt, dsv, samples, pe);
    return pe;
}

std::unordered_map<const Stage*, std::unique_ptr<Pipe>> compute_pipelines;   // (replay_mu)

// doc: docs/d3d12.md#36-workers
// A compute program's pipeline (a mesh program's task and mesh stages' too) started by the worker that translated it, as its
// translation ends (pipelines_early), for the dispatch or mesh draw that asks for it later (stage_pipeline takes it). At a load
// the dispatch started it, waited 50 ms for it and was left out while the driver compiled it: 45 of them at the save's first
// load with the caches cold, 0.5 to 4.5 s each. One not made when it is asked for is the asker's as if it had started it
std::mutex early_mu;
std::unordered_map<const Stage*, std::unique_ptr<Pipe>> early_pipes;   // (early_mu)

/// A compute stage's pipeline made on a worker (urgent: ahead of the jobs queued) with root signature root, from the stage's
/// DXIL (made: any thread may ask). The Pipe is kept for ever: its job writes it
std::unique_ptr<Pipe> compute_pipe_make(const Stage& st, ID3D12RootSignature* root, uint64_t key, bool urgent) {
    auto made = std::make_unique<Pipe>();
    Pipe* pe = made.get();
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = root;
    d.CS = {st.dxil.data(), st.dxil.size()};
    const int nvn_stage = st.nvn_stage;
    pe->make = [pe, d, key, nvn_stage] {
        const int64_t t0 = work_clock();
        bool stored = false;
        const HRESULT hr = make_pipeline(d, pe->pso, &stored);
        const int64_t ns = work_clock() - t0;
        work_add(stored ? kWorkStored : kWorkCompute, ns);
        if (ns >= 250'000'000) {
            static std::atomic<int> told{0};
            if (told++ < 30)
                logf("d3d12: program %016llx's NVN stage %d pipeline (compute) took %.0f ms to make, %zu bytes of DXIL",
                     (unsigned long long)key, nvn_stage, (double)ns / 1e6, (size_t)d.CS.BytecodeLength);
        }
        if (SUCCEEDED(hr)) name_object(pe->pso.get(), "program %016llx, NVN stage %d", (unsigned long long)key, nvn_stage);
        if (FAILED(hr)) {
            pe->pso.reset();
            static std::atomic<int> told{0};
            if (told++ < 40) {
                logf("d3d12: dispatches: program %016llx (NVN stage %d): no pipeline (%#lx)", (unsigned long long)key, nvn_stage,
                     (unsigned long)hr);
                debug_messages();
            }
        }
    };
    pe->job = job_push(pe->make, urgent);
    return made;
}

/// A compute stage's pipeline: a compute program's, or a mesh program's task or mesh stage (key: its program's, for the log),
/// of a made program; made on a worker (urgent: ahead of the jobs queued, a dispatch's). fresh: whether the caller waits for it
/// as the one that started it (compute_pipe_ready's 50 ms): this call started it, or took one pipelines_early started that is
/// not made yet, whose job then goes ahead of the jobs queued when urgent, as the caller's own would have
Pipe* stage_pipeline(const Stage& st, uint64_t key, bool urgent = false, bool* fresh = nullptr) {
    if (fresh) *fresh = false;
    if (const auto it = compute_pipelines.find(&st); it != compute_pipelines.end()) {
        Pipe* pe = it->second.get();
        if (pe->let_go && fresh) *fresh = true;   // (made again here: waited for as one it started, the driver's cache quick)
        return pipe_use(pe, urgent);
    }
    std::unique_ptr<Pipe> made;
    {
        std::lock_guard<std::mutex> g(early_mu);
        if (const auto it = early_pipes.find(&st); it != early_pipes.end()) made = std::move(it->second), early_pipes.erase(it);
    }
    if (!made) {
        if (fresh) *fresh = true;
        made = compute_pipe_make(st, root_compute.get(), key, urgent);
    } else if (!job_done(made->job)) {   // (behind the translations queued: 21 dispatches of a cold load were left out so)
        if (fresh) *fresh = true;
        if (urgent) job_hurry(made->job);
    }
    Pipe* pe = made.get();
    compute_pipelines.emplace(&st, std::move(made));
    return pipe_use(pe);
}

}  // namespace

void pipelines_early(const Program& p) {
    ID3D12RootSignature* root = early_root.load(std::memory_order_acquire);
    if (!root || p.failed || p.prepared) return;
    const auto start = [&](const Stage& st) {
        std::unique_ptr<Pipe> pe = compute_pipe_make(st, root, p.key, false);   // (behind the translations queued)
        std::lock_guard<std::mutex> g(early_mu);
        if (!early_pipes.try_emplace(&st, std::move(pe)).second)
            (void)pe.release();   // (never: a program is translated once, so its stage is new here; and its job writes the Pipe)
    };
    if (p.compute && !p.stages.empty()) start(p.stages[0]);
    if (p.compute && !p.search.empty()) start(p.search[0]);   // (RX_D3D12_GP_TABLE=4: its search's, for the dispatches that must)
    if (p.mesh)
        for (const Stage& st : p.mesh_cs) start(st);   // (the fallback's task and mesh stages: a mesh draw's, as a dispatch's)
    if (p.mesh)
        for (const Stage& st : p.mesh_cs_search) start(st);   // (RX_D3D12_GP_TABLE=4: their search's, for a batch that searches)
}

namespace {

/// A dispatch's: ahead of the jobs queued (a dispatch is a pass over the scene, the Vulkan back end's first lane)
Pipe* compute_pipeline(const Program& p, bool* fresh) { return stage_pipeline(p.stages[0], p.key, true, fresh); }

bool pipe_made(const Pipe& pe) { return job_done(pe.job); }

/// Done when it returns (made here if no worker has started it): the replay's wait counted in kWorkWaitPipeline
void pipe_wait(const Pipe& pe) {
    if (job_done(pe.job)) return;
    const int64_t t0 = work_clock();
    job_wait(pe.job);
    work_add(kWorkWaitPipeline, work_clock() - t0);
}

// doc: docs/d3d12.md#37-the-pipeline-store
/// Whether pe is made, one let go and asked for again (pipe_use) waited for: what it draws was on the screen before, and left
/// out for a frame it blinked (white or black), while its blob makes it in a few ms
bool pipe_ready(const Pipe& pe) {
    if (pipe_made(pe)) return true;
    if (!pe.back) return false;
    pipe_wait(pe);
    return true;
}

// doc: docs/d3d12.md#36-workers
/// Whether a compute pipeline a dispatch or a mesh draw's task or mesh stage runs with is made, as the Vulkan back end's
/// dispatch and fallback_pipelines_ready have it: the one that started it (fresh) waits up to 50 ms for it, which covers a
/// quick one (the driver's cache), without making it here; it and later ones are left out while it is made. wait: waited for
/// instead, made here if no worker has started it
bool compute_pipe_ready(const Pipe& pe, bool fresh, bool wait) {
    if (pipe_ready(pe)) return true;
    if (wait) return pipe_wait(pe), true;
    if (!fresh) return false;
    const int64_t t0 = work_clock();
    const bool made = job_wait_for(pe.job, 50);
    work_add(kWorkWaitPipeline, work_clock() - t0);
    return made;
}


// ---------------------------------------------------------------- vertices and indices

/// The colour output type a fragment stage writes to a target of format f (Shader::AttributeType)
uint8_t color_type(DXGI_FORMAT f) {
    switch (f) {
    case DXGI_FORMAT_R8_UINT: case DXGI_FORMAT_R8G8_UINT: case DXGI_FORMAT_R8G8B8A8_UINT: case DXGI_FORMAT_R16_UINT:
    case DXGI_FORMAT_R16G16_UINT: case DXGI_FORMAT_R16G16B16A16_UINT: case DXGI_FORMAT_R32_UINT: case DXGI_FORMAT_R32G32_UINT:
    case DXGI_FORMAT_R32G32B32A32_UINT: case DXGI_FORMAT_R10G10B10A2_UINT:
        return (uint8_t)Shader::AttributeType::UnsignedInt;
    case DXGI_FORMAT_R8_SINT: case DXGI_FORMAT_R8G8_SINT: case DXGI_FORMAT_R8G8B8A8_SINT: case DXGI_FORMAT_R16_SINT:
    case DXGI_FORMAT_R16G16_SINT: case DXGI_FORMAT_R16G16B16A16_SINT: case DXGI_FORMAT_R32_SINT: case DXGI_FORMAT_R32G32_SINT:
    case DXGI_FORMAT_R32G32B32A32_SINT:
        return (uint8_t)Shader::AttributeType::SignedInt;
    default:
        return (uint8_t)Shader::AttributeType::Float;
    }
}

/// The draw's indices as the game's buffer has them (u8 and u16 widened), and the largest and least ones (a restart index not
/// counted; 0 and 0 when there is no other)
bool read_indices(const State& s, const DrawArgs& a, std::vector<uint32_t>& out, uint32_t* largest, uint32_t* least) {
    const uint32_t unit = a.itype == 0 ? 1 : a.itype == 1 ? 2 : 4;
    if (!a.ibuf || (uint64_t)a.count * unit > kMaxCopy) return false;
    thread_local std::vector<uint8_t> raw;   // (kept: grown, never shrunk, so a draw allocates nothing)
    const size_t bytes = (size_t)a.count * unit;
    if (raw.size() < bytes) raw.resize(bytes);
    leave_cpu_read(a.ibuf, bytes);
    ub_read(a.ibuf, raw.data(), bytes);
    out.resize((size_t)a.count);
    const uint32_t restart = s.restart ? s.restart_index : ~0u;
    uint32_t top = 0, bottom = ~0u;
    for (size_t i = 0; i < out.size(); i++) {
        uint32_t v;
        if (unit == 1) v = raw[i];
        else if (unit == 2) v = (uint32_t)raw[2 * i] | (uint32_t)raw[2 * i + 1] << 8;
        else std::memcpy(&v, raw.data() + 4 * i, 4);
        out[i] = v;
        if (v != restart) top = std::max(top, v), bottom = std::min(bottom, v);
    }
    *largest = top;
    *least = bottom == ~0u ? 0 : bottom;
    return true;
}

/// The largest and least of n indices of type T at b, a restart value not counted: read_indices' answer for the same indices (0
/// and 0 when there is no other; and as there, a 32-bit 0xFFFFFFFF is no least). One pass with no branch, which the compiler
/// turns into vector instructions
template <class T>
void index_bounds(const uint8_t* b, size_t n, uint32_t restart, uint32_t* largest, uint32_t* least) {
    constexpr T kAll = (T)~T(0);
    const bool skips = restart <= (uint32_t)kAll;   // (a 16-bit index is never a restart value past 0xFFFF)
    const T r = (T)restart;
    T hi = 0, lo = kAll, seen = 0;
    for (size_t i = 0; i < n; i++) {
        T x;
        std::memcpy(&x, b + i * sizeof(T), sizeof x);
        const bool cut = skips && x == r;
        hi = std::max<T>(hi, cut ? T(0) : x);
        lo = std::min<T>(lo, cut ? kAll : x);
        seen |= cut ? T(0) : T(1);
    }
    *largest = hi;
    *least = sizeof(T) == 4 ? (lo == kAll ? 0u : (uint32_t)lo) : (seen ? (uint32_t)lo : 0u);
}

// doc: docs/d3d12.md#41-what-a-draw-copies
/// A draw's 16- or 32-bit indices as the game's buffer has them, read as read_indices reads them (the stream's uniform updates
/// over them) into the thread's buffer, and their largest and least (index_bounds). read_indices widens each into a vector of
/// 32-bit ones and upload_indices narrows them again: in the market read_indices was a tenth of the replay's time on the CPU. false:
/// read_indices' way (8-bit indices, none, more than kMaxCopy)
bool scan_indices(const State& s, const DrawArgs& a, const uint8_t** p, uint32_t* largest, uint32_t* least) {
    const uint32_t unit = a.itype == 1 ? 2 : a.itype == 2 ? 4 : 0;
    if (!unit || !a.ibuf || a.count <= 0 || (uint64_t)a.count * unit > kMaxCopy) return false;
    thread_local std::vector<uint8_t> raw;   // (kept: grown, never shrunk, so a draw allocates nothing)
    const size_t bytes = (size_t)a.count * unit;
    if (raw.size() < bytes) raw.resize(bytes);
    leave_cpu_read(a.ibuf, bytes);
    ub_read(a.ibuf, raw.data(), bytes);
    const uint32_t restart = s.restart ? s.restart_index : ~0u;
    if (unit == 2) index_bounds<uint16_t>(raw.data(), (size_t)a.count, restart, largest, least);
    else index_bounds<uint32_t>(raw.data(), (size_t)a.count, restart, largest, least);
    *p = raw.data();
    return true;
}

/// n indices of type T from in to out, the restart value D3D12's 0xFFFF or 0xFFFFFFFF (upload_indices' rule)
template <class T>
void recut(const uint8_t* in, uint8_t* out, uint64_t n, uint32_t restart) {
    const T r = (T)restart;
    for (uint64_t i = 0; i < n; i++) {
        T x;
        std::memcpy(&x, in + i * sizeof(T), sizeof x);
        x = x == r ? (T)~T(0) : x;
        std::memcpy(out + i * sizeof(T), &x, sizeof x);
    }
}

/// scan_indices' indices in the upload ring as upload_indices writes read_indices' ones: 16-bit for the game's 16-bit indices,
/// 32-bit for its 32-bit ones, and its restart value D3D12's 0xFFFF or 0xFFFFFFFF there
bool upload_scanned(const uint8_t* p, uint32_t unit, uint64_t n, uint32_t restart, D3D12_INDEX_BUFFER_VIEW* ibv) {
    const uint64_t bytes = n * unit;
    uint8_t* q = upload_take(bytes, 256, &ibv->BufferLocation);
    if (!q) return false;
    if (unit == 4 ? restart == ~0u : restart >= 0xFFFFu) {   // (no index is changed: no 16-bit one can be a restart past 0xFFFF)
        std::memcpy(q, p, bytes);
    } else {   // (made in cached memory, then copied: the ring is write-combined)
        thread_local std::vector<uint8_t> v;
        if (v.size() < bytes) v.resize(bytes);
        if (unit == 4) recut<uint32_t>(p, v.data(), n, restart);
        else recut<uint16_t>(p, v.data(), n, restart);
        std::memcpy(q, v.data(), bytes);
    }
    ibv->SizeInBytes = (UINT)bytes;
    ibv->Format = unit == 4 ? DXGI_FORMAT_R32_UINT : DXGI_FORMAT_R16_UINT;
    return true;
}

/// The triangles (or lines) a primitive D3D12 has none of is drawn as, as indices into the draw's vertices: quads and polygons
/// and fans as triangle lists, line loops as strips closed
void convert(int prim, const std::vector<uint32_t>& in, std::vector<uint32_t>& out) {
    out.clear();
    const size_t n = in.size();
    switch (prim) {
    case NVN_DRAW_PRIMITIVE_QUADS:   // (as gpu/vk/vk_draw.cpp: 0 1 2, 0 2 3)
        for (size_t q = 0; q + 3 < n; q += 4) {
            const uint32_t v[6] = {in[q], in[q + 1], in[q + 2], in[q], in[q + 2], in[q + 3]};
            out.insert(out.end(), v, v + 6);
        }
        break;
    case NVN_DRAW_PRIMITIVE_TRIANGLE_FAN: case NVN_DRAW_PRIMITIVE_POLYGON:
        for (size_t i = 1; i + 1 < n; i++) {
            const uint32_t v[3] = {in[0], in[i], in[i + 1]};
            out.insert(out.end(), v, v + 3);
        }
        break;
    case NVN_DRAW_PRIMITIVE_LINE_LOOP:
        out = in;
        if (n > 1) out.push_back(in[0]);
        break;
    default:
        out = in;
        break;
    }
}

/// The draw's index buffer in the upload ring (restart: the game's value that cuts a strip, D3D12's 0xFFFF / 0xFFFFFFFF there)
bool upload_indices(const std::vector<uint32_t>& in, bool wide, uint32_t restart, D3D12_INDEX_BUFFER_VIEW* ibv) {
    const uint64_t n = in.size();
    const uint32_t unit = wide ? 4 : 2;
    uint8_t* q = upload_take(n * unit, 256, &ibv->BufferLocation);
    if (!q) return false;
    // (made in cached memory, then copied: the ring is write-combined. Kept: grown, never shrunk, so a draw allocates nothing)
    if (wide && restart == ~0u) {
        std::memcpy(q, in.data(), n * 4);
    } else if (wide) {
        thread_local std::vector<uint32_t> v;
        if (v.size() < n) v.resize(n);
        for (uint64_t i = 0; i < n; i++) v[i] = in[i] == restart ? 0xFFFFFFFFu : in[i];
        std::memcpy(q, v.data(), n * 4);
    } else {
        thread_local std::vector<uint16_t> v;
        if (v.size() < n) v.resize(n);
        for (uint64_t i = 0; i < n; i++) v[i] = in[i] == restart ? (uint16_t)0xFFFF : (uint16_t)in[i];
        std::memcpy(q, v.data(), n * 2);
    }
    ibv->SizeInBytes = (UINT)(n * unit);
    ibv->Format = wide ? DXGI_FORMAT_R32_UINT : DXGI_FORMAT_R16_UINT;
    return true;
}

/// What a draw reads of a vertex stream: `bytes` from `from` in the stream's buffer. A stream per vertex from the first vertex
/// the draw reads to its last (the draw's base moves back by first_vertex: draw_one), one per instance from its start to its
/// last instance's element; within the bound size (0: unbounded) and kMaxCopy. reach: past an element's start, what its
/// attributes read. bytes 0: nothing of it
struct StreamCopy {
    uint64_t from, bytes;
};
StreamCopy stream_copy(uint32_t stride, uint32_t divisor, uint32_t reach, int64_t first_vertex, int64_t last_vertex,
                       int64_t base_instance, int64_t instances, uint64_t bound) {
    uint64_t from = 0, elems;
    if (divisor) {
        elems = (uint64_t)std::max<int64_t>(base_instance, 0) + (uint64_t)(std::max<int64_t>(instances, 1) - 1) / divisor + 1;
    } else {
        const int64_t last = std::max<int64_t>(last_vertex, 0), first = std::clamp<int64_t>(first_vertex, 0, last);
        from = (uint64_t)first * stride;
        elems = (uint64_t)(last - first) + 1;
    }
    uint64_t bytes = (elems - 1) * stride + std::max<uint64_t>(reach, stride);
    if (bound) bytes = from < bound ? std::min(bytes, bound - from) : 0;
    return {from, std::min(bytes, kMaxCopy)};
}

/// The vertex streams the input layout reads, copied into the upload ring (stream_copy). Copied from their start, the streams
/// per vertex cost 7.5 times what the draws read at the save: the game draws from large buffers by their base vertex
bool upload_vertices(const State& s, uint32_t streams, const DrawArgs& a, int64_t first_vertex, int64_t last_vertex,
                     D3D12_VERTEX_BUFFER_VIEW vbv[16]) {
    for (int j = 0; j < 16; j++) {
        vbv[j] = {};
        if (!(streams >> j & 1)) continue;
        const NVNbufferRange& b = s.vbuf[j];
        const nvn_vs_st& vs = s.vstream[j];
        uint32_t reach = 16;   // (past an element's start, what its attributes read)
        for (int i = 0; i < s.nvattr && i < 16; i++) {
            nvn_va_st at;
            std::memcpy(&at, &s.vattr[i], sizeof at);
            if ((int)at.stream == j) reach = std::max<uint32_t>(reach, at.offset + 16);
        }
        const StreamCopy c = stream_copy(vs.stride, vs.divisor, reach, first_vertex, last_vertex, a.base_instance, a.instances, b.size);
        const uint64_t bytes = c.bytes;
        if (!b.address || !bytes) continue;
        uint8_t* q = upload_take(bytes, 256, &vbv[j].BufferLocation);
        if (!q) return false;
        leave_cpu_read(b.address + c.from, bytes);
        ub_read(b.address + c.from, q, bytes);
        vbv[j].SizeInBytes = (UINT)bytes;
        vbv[j].StrideInBytes = vs.stride;
        if (dlog) {
            float f[6]{};
            ub_read(b.address + c.from, f, std::min<uint64_t>(sizeof f, bytes));
            char t[220];
            snprintf(t, sizeof t, " vb%d %#llx+%#llx stride %u: %llu bytes from +%#llx (%g %g %g %g %g %g);", j,
                     (unsigned long long)b.address, (unsigned long long)b.size, vs.stride, (unsigned long long)bytes,
                     (unsigned long long)c.from, f[0], f[1], f[2], f[3], f[4], f[5]);
            *dlog += t;
        }
    }
    return true;
}

/// The pools a draw's geometry is read from in place, each once
struct GeometryPools {
    ID3D12Resource* r[17];
    int n = 0;
    void add(ID3D12Resource* x) {
        for (int i = 0; i < n; i++)
            if (r[i] == x) return;
        r[n++] = x;
    }
    /// (after the draw's take) whether the open list still has each in kGeometryRead: false when the draw's own views took one
    /// another way (a storage buffer of the same pool, as a UAV)
    bool still_read() const {
        for (int i = 0; i < n; i++) {
            const auto it = buffer_uses.find(r[i]);
            if (it == buffer_uses.end() || it->second.list != flushes || it->second.state != kGeometryRead) return false;
        }
        return true;
    }
};
int64_t st_geo_in_place = 0, st_geo_copied = 0, st_geo_given_up = 0;   // (rings_line's window)

// doc: docs/d3d12.md#41-what-a-draw-copies
/// A draw's index buffer and vertex streams read where they are, in the pools opened in place (as the Vulkan back end binds
/// them), when those hold all of them as the copies would have them: the game's 16- or 32-bit indices, aligned, with no index
/// the copy would change (restart: as upload_scanned), and each stream with its bound size, none under a live copy. The views,
/// and the pools to put in kGeometryRead (the GPU reads them across PCIe, as it reads the upload ring). false: copied
bool geometry_in_place(const State& s, const DrawArgs& a, uint32_t streams, uint32_t restart, D3D12_INDEX_BUFFER_VIEW* ibv,
                       D3D12_VERTEX_BUFFER_VIEW vbv[16], GeometryPools* pools) {
    pools->n = 0;
    const auto where = [&](uint64_t addr, uint64_t bytes, D3D12_GPU_VIRTUAL_ADDRESS* va) {
        uint64_t at = 0, avail = 0;
        ID3D12Resource* r = inplace_buffer(addr, &at, &avail);
        if (!r || avail < bytes) return false;
        if (live_over(addr, addr + bytes)) return st_geo_live++, false;   // (copied from guest memory: rings_line counts them)
        ID3D12Resource* const pool = r;
        if (mirrors_wanted()) r = mirror_read(r, addr - at, addr + avail, addr, addr + bytes, &mst.geo);   // (the VRAM mirrors)
        if (r == pool) leave_yield(addr, addr + bytes);
        sysmem_reads += r == pool;   // (in the pool, in system memory: RX_D3D12_GPU_TIMES' draws)
        read_census(kReadGeometry, r != pool ? kInMirror : marked_where(addr, addr + bytes), bytes);
        *va = r->GetGPUVirtualAddress() + at;
        pools->add(r);
        return true;
    };
    if (a.indexed) {
        const uint32_t unit = a.itype == 1 ? 2 : a.itype == 2 ? 4 : 0;
        if (!unit || !a.ibuf || a.count <= 0 || (a.ibuf & (unit - 1))) return false;
        if (unit == 4 ? restart != ~0u : restart < 0xFFFFu) return false;   // (the copy would change some: upload_scanned)
        const uint64_t bytes = (uint64_t)a.count * unit;
        if (bytes > UINT32_MAX || !where(a.ibuf, bytes, &ibv->BufferLocation)) return false;
        ibv->SizeInBytes = (UINT)bytes;
        ibv->Format = unit == 4 ? DXGI_FORMAT_R32_UINT : DXGI_FORMAT_R16_UINT;
    }
    for (int j = 0; j < 16; j++) {
        vbv[j] = {};
        if (!(streams >> j & 1)) continue;
        const NVNbufferRange& b = s.vbuf[j];
        if (!b.address) continue;   // (none bound: no view, as the copies leave it)
        if (!b.size || b.size > UINT32_MAX || !where(b.address, b.size, &vbv[j].BufferLocation)) return false;
        vbv[j].SizeInBytes = (UINT)b.size;
        vbv[j].StrideInBytes = s.vstream[j].stride;
    }
    return true;
}

// ---------------------------------------------------------------- targets

/// A draw's targets: the colour targets' formats and views (a gap: the null view), what the fragment stage writes to each, the
/// area they all cover, their samples, and the depth target
struct DrawTargets {
    DXGI_FORMAT rtv[8]{};
    uint8_t types[8]{};
    D3D12_CPU_DESCRIPTOR_HANDLE rtvh[8]{};
    UINT nrt = 0;
    uint32_t width = 0, height = 0;
    int samples = 1;
    Target* ct[8]{};
    Target* ds = nullptr;
    uint32_t ct_level[8]{}, ds_level = 0;   // (the level each view draws into)
    DXGI_FORMAT dsv = DXGI_FORMAT_UNKNOWN;
    bool once = false;   // (a compressed volume's blocks among them: drawn once as an area loads, so never left out meanwhile)
};

// (replay_mu) What bind_targets set on the open list: a draw into the same views as the one before it, with the same viewports,
// scissors, blend factor and stencil reference, sets none of them again. Set for each draw, they took 5.6 % of the replay
// threads' time on the CPU in the driver and the runtime standing still in Castle Town's market, though most draws follow one
// into the same targets with the same state (gpu/d3d12/tests/test_d3d12_bind_targets.py)
struct BoundTargets {
    uint64_t list = ~0ull;   // (flushes when set: the list sent, the next one holds none of it)
    uint64_t views = 0;      // (rtv_heap's and dsv_heap's changes then: a slot given back and taken again holds another view)
    UINT nrt = 0;
    bool has_ds = false;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[8]{}, dsv{};
    D3D12_VIEWPORT vp[16]{};
    D3D12_RECT sc[16]{};
    float blend[4]{};
    UINT stencil = 0;
    int64_t passes = 0;   // (draws into other targets than the draw before's: the FPS counter's Dev line Passes)
} bound_targets;

/// false: no target
bool draw_targets(const Attachment color[8], const Attachment& depth, DrawTargets* out) {
    DrawTargets& g = *out;
    const auto take = [&](const Target* t, uint32_t level) {   // (a view of a later level: that level's size)
        const uint32_t w = std::max(1u, t->d.width >> level), h = std::max(1u, t->d.height >> level);
        g.width = g.width ? std::min(g.width, w) : w;
        g.height = g.height ? std::min(g.height, h) : h;
        g.samples = std::max(t->d.samples, 1);
    };
    for (UINT i = 0; i < 8; i++) {
        Target* t = color[i].t && !color[i].t->depth ? color[i].t : nullptr;
        for (UINT j = 0; t && j < i; j++)   // (a view at two slots: the later one left unattached, as the Vulkan back end's)
            if (g.ct[j] && g.rtvh[j].ptr == color[i].view.ptr) t = nullptr;
        g.ct[i] = t;
        g.rtv[i] = t ? color[i].format : DXGI_FORMAT_UNKNOWN;
        g.rtvh[i] = t ? color[i].view : null_rtv;
        if (!t) continue;
        g.nrt = i + 1;
        g.types[i] = color_type(color[i].format);
        g.ct_level[i] = color[i].level;
        take(t, color[i].level);
    }
    for (UINT i = 0; i < g.nrt; i++)   // (a gap: the null view, and the pipeline told its format)
        if (!g.ct[i]) g.rtv[i] = DXGI_FORMAT_R8G8B8A8_UNORM;
    g.ds = depth.t && depth.t->depth ? depth.t : nullptr;
    g.ds_level = depth.level;
    if (g.ds) take(g.ds, depth.level);
    g.dsv = g.ds ? depth.format : DXGI_FORMAT_UNKNOWN;
    for (int i = 0; i < 8; i++) g.once |= color[i].blocks != nullptr;
    return g.width && g.height;
}

/// draw_targets, and for a draw with no target bound at all (its fragment stage only stores to memory) none, over the viewport's
/// area (the Vulkan back end's bare_targets). false: the game bound one there is no target of
bool draw_targets_or_bare(const State& s, const Attachment color[8], const Attachment& depth, DrawTargets* out) {
    if (draw_targets(color, depth, out)) return true;
    if (depth.t || depth.missing || std::any_of(color, color + 8, [](const Attachment& a) { return a.t || a.missing; })) return false;
    const auto end = [](float at, float size) { return (uint32_t)std::clamp(at + std::fabs(size), 1.0f, 16384.0f); };
    out->width = end(s.viewport[0][0], s.viewport[0][2]), out->height = end(s.viewport[0][1], s.viewport[0][3]);
    return true;
}

/// (before a draw's tables are taken, as draw_depth) Its colour targets, the level each slot draws into and the slots it writes
/// (blend: its pipeline's), for texture_srv (draw_colour): a target it samples at a level it draws into is not sampled in
/// RENDER_TARGET
void colour_note(const DrawTargets& g, const D3D12_BLEND_DESC& blend) {
    DrawColour& c = draw_colour;
    c.n = g.nrt, c.written = c.unbound = c.feedback = 0;
    for (UINT i = 0; i < g.nrt && i < 8; i++) {
        c.t[i] = g.ct[i], c.level[i] = g.ct_level[i];
        if (g.ct[i] && blend.RenderTarget[blend.IndependentBlendEnable ? i : 0].RenderTargetWriteMask) c.written |= (uint8_t)(1u << i);
    }
}

/// (after its tables are taken, or given up) What texture_srv found of the draw's colour targets: the slots it samples at the
/// level drawn and does not write (returned: left unbound, bound_as), and a draw that samples one at the level it writes (a
/// feedback loop: what it reads there is undefined) counted in the replay's line and its program named, once a program, as the
/// Vulkan back end names those (gpu/vk/vk_draw.cpp draw_hazards)
uint8_t colour_taken(uint64_t program, const DrawTargets& g) {
    DrawColour& c = draw_colour;
    const uint8_t unbound = c.unbound, feedback = c.feedback;
    c.n = 0, c.unbound = c.feedback = 0;
    if (!feedback) return unbound;
    st_colour_feedback++;
    static std::unordered_set<uint64_t> named;
    if (named.insert(program).second)
        for (UINT i = 0; i < g.nrt && i < 8; i++)
            if (feedback >> i & 1) {
                logf("d3d12: a draw (program %016llx) samples the colour target it writes (c%u, %ux%u, level %u): read undefined where "
                     "it writes; counted in the replay's line", (unsigned long long)program, i, g.ct[i]->d.width, g.ct[i]->d.height,
                     g.ct_level[i]);
                break;
            }
    return unbound;
}

/// The targets bind_targets binds for a draw: g, or (unbound: colour_taken's slots) a copy in `own` with the null view at those
/// slots, whose targets then keep the shader-resource state texture_srv left them in
const DrawTargets& bound_as(const DrawTargets& g, uint8_t unbound, DrawTargets* own) {
    if (!unbound) return g;
    *own = g;
    for (UINT i = 0; i < g.nrt && i < 8; i++)
        if (unbound >> i & 1) own->ct[i] = nullptr, own->rtvh[i] = null_rtv;
    return *own;
}

/// Whether a stage writes memory: global memory, or a storage buffer, buffer image or image (gpu/vk/vk_draw.cpp writes_memory)
bool stage_writes_memory(const Stage& st) {
    const auto& info = st.info;
    const auto written = [](const auto& ds) { return std::any_of(ds.begin(), ds.end(), [](const auto& d) { return d.is_written; }); };
    return info.stores_global_memory || written(info.storage_buffers_descriptors) || written(info.image_buffer_descriptors) ||
           written(info.image_descriptors);
}

/// Whether the targets of a draw kept a picture from an earlier frame: a draw left out of them shows for one frame (the Vulkan
/// back end's targets_persistent)
bool targets_persistent(const DrawTargets& g) {
    if (g.once) return false;
    int64_t now = 0;
    frame_info(&now, nullptr, nullptr, nullptr);
    const auto earlier = [now](const Target* t) { return t && t->first_present >= 0 && t->first_present < now; };
    for (UINT i = 0; i < g.nrt; i++)
        if (earlier(g.ct[i])) return true;
    return earlier(g.ds);
}

// doc: docs/d3d12.md#36-workers
/// Whether a draw may be left out while its program's back half or its pipeline is made, as the Vulkan back end's
/// (RX_VK_PIPE_SKIP=1, gpu/vk/vk_draw.cpp draw): no stage of it writes memory (a mesh program's task and mesh stages among
/// them), and its targets hold an earlier frame's picture. Every other one waits. RX_D3D12_PIPE_SKIP=0: every one waits
bool may_leave_out(const DrawTargets& g, const Program& p) {
    static const bool wait_all = env_int("RX_D3D12_PIPE_SKIP", 1) == 0;
    if (wait_all) return false;
    for (const std::vector<Stage>* stages : {&p.stages, &p.mesh_cs})
        for (const Stage& st : *stages)
            if (stage_writes_memory(st)) return false;
    return targets_persistent(g);
}

// doc: docs/d3d12.md#36-workers
/// Whether a mesh draw's pipelines are made (pipe: the draw's own; cpipe: its task and mesh stages', fresh: those this draw
/// started). The task and mesh stages' as a dispatch's (compute_pipe_ready, as the Vulkan back end's fallback_pipelines_ready:
/// the draw is left out while they are made), the draw's own as a draw's (may_leave_out, else waited for). RX_D3D12_PIPE_SKIP=0:
/// every one waited for
bool mesh_pipes_ready(const DrawTargets& g, const Program& p, const Pipe& pipe, Pipe* const cpipe[2], const bool fresh[2]) {
    static const bool wait_all = env_int("RX_D3D12_PIPE_SKIP", 1) == 0;
    bool made = true;
    for (size_t k = 0; k < p.mesh_cs.size() && k < 2; k++)
        if (!compute_pipe_ready(*cpipe[k], fresh[k], wait_all)) made = false;
    if (!made) return false;
    if (pipe_ready(pipe)) return true;
    if (may_leave_out(g, p)) return false;
    pipe_wait(pipe);
    return true;
}

/// A mesh draw's part in its culled list, for the hold below (the Vulkan back end's fallback_role_of): Colour when it writes a
/// colour target, DepthOnly when it writes depth alone. None: not indirect (list 0), a stage that writes memory, or
/// RX_D3D12_FALLBACK_DEPTH_HOLD=0
enum class MeshRole { None, DepthOnly, Colour };
MeshRole mesh_role(const Program& p, const Fixed& fx, const DrawTargets& g, uint64_t list) {
    static const bool on = env_int("RX_D3D12_FALLBACK_DEPTH_HOLD", 1) != 0;
    if (!on || !list) return MeshRole::None;
    for (const Stage& st : p.stages)
        if (stage_writes_memory(st)) return MeshRole::None;
    for (UINT i = 0; i < g.nrt && i < 8; i++)
        if (g.ct[i] && fx.blend.RenderTarget[fx.blend.IndependentBlendEnable ? i : 0].RenderTargetWriteMask) return MeshRole::Colour;
    return g.ds && fx.depth.DepthEnable && fx.depth.DepthWriteMask == D3D12_DEPTH_WRITE_MASK_ALL ? MeshRole::DepthOnly
                                                                                                 : MeshRole::None;
}

// (replay_mu) a culled list (its indirect arguments' address) -> the present at which its colour draw was last left out while its
// pipelines were made
std::unordered_map<uint64_t, int64_t> mesh_lists_held;

/// The list's colour draw left out (held) or drawn (!held) now. Its depth-only draw is then held too (mesh_list_held): depth with
/// no colour let the sky show through the grass (the Vulkan back end's fallback_list_hold)
void mesh_list_hold(uint64_t list, bool held) {
    if (!held) {
        if (!mesh_lists_held.empty()) mesh_lists_held.erase(list);
        return;
    }
    int64_t now = 0;
    frame_info(&now, nullptr, nullptr, nullptr);
    mesh_lists_held[list] = now;
}

/// Whether the list's colour draw was left out in the last 120 presents (a list no colour draw takes any more is let go)
bool mesh_list_held(uint64_t list) {
    const auto it = mesh_lists_held.find(list);
    if (it == mesh_lists_held.end()) return false;
    int64_t now = 0;
    frame_info(&now, nullptr, nullptr, nullptr);
    if (now - it->second <= 120) return true;
    mesh_lists_held.erase(it);
    return false;
}

/// What bind_targets reads of a draw's state (State's fields of those names): a mesh batch's member keeps its own, its draw
/// recorded later (mesh_batch_emit)
struct BindState {
    float viewport[16][4]{};
    float depth_near = 0.0f, depth_far = 1.0f;
    int32_t scissor[4]{};
    uint32_t stencil_ref[2]{};
    float blend_color[4]{};
};
/// A draw's targets bound later (bind_targets' keep): its depth view, and what it read of the state
struct BindKept {
    D3D12_CPU_DESCRIPTOR_HANDLE dsv{};
    BindState s;
};

/// (bind_targets' second half) The targets bound, depth through view dsv, and what D3D12 takes from the command list rather than
/// the pipeline: the viewports and scissors (vp: the viewports, whose first one's size the runtime data takes), the blend factor,
/// the stencil reference. Each is set on the list when it differs from what the list holds (bound_targets). s: the State, or a
/// BindState kept
/// (end of this file) The blend factor a draw sets on the list: the state's blend constant, or its alpha in every channel
void blend_factor_of(const State& s, float out[4]);

template <class S>
void targets_set(ID3D12GraphicsCommandList* l, const S& s, const DrawTargets& g, D3D12_CPU_DESCRIPTOR_HANDLE dsv, D3D12_VIEWPORT vp[16]) {
    BoundTargets& b = bound_targets;
    const bool fresh = b.list != flushes;                            // (a list opened since: none of it set on it)
    const uint64_t views = rtv_heap.changes + dsv_heap.changes;      // (after depth_view_read_only, which may make one)
    const bool has_ds = g.ds != nullptr;
    const bool other = b.nrt != g.nrt || b.has_ds != has_ds || (has_ds && b.dsv.ptr != dsv.ptr) ||
                       std::memcmp(b.rtv, g.rtvh, sizeof(D3D12_CPU_DESCRIPTOR_HANDLE) * g.nrt);
    if (other) b.passes++;
    if (fresh || b.views != views || other) {
        l->OMSetRenderTargets(g.nrt, g.nrt ? g.rtvh : nullptr, FALSE, has_ds ? &dsv : nullptr);
        b.nrt = g.nrt, b.has_ds = has_ds, b.dsv = has_ds ? dsv : D3D12_CPU_DESCRIPTOR_HANDLE{0};
        std::copy(g.rtvh, g.rtvh + g.nrt, b.rtv);
    }
    b.list = flushes, b.views = views;
    D3D12_RECT sc[16];
    const uint32_t width = g.width, height = g.height;
    const float zn = std::clamp(s.depth_near, 0.0f, 1.0f), zf = std::clamp(s.depth_far, 0.0f, 1.0f);
    D3D12_RECT r{0, 0, (LONG)width, (LONG)height};
    if (s.scissor[2] > 0 && s.scissor[3] > 0) {
        r.left = std::max(0, s.scissor[0]), r.top = std::max(0, s.scissor[1]);
        r.right = std::max<LONG>(r.left, std::min<LONG>((LONG)s.scissor[0] + s.scissor[2], (LONG)width));
        r.bottom = std::max<LONG>(r.top, std::min<LONG>((LONG)s.scissor[1] + s.scissor[3], (LONG)height));
    }
    for (int i = 0; i < 16; i++) {
        float x = s.viewport[i][0], y = s.viewport[i][1], w = s.viewport[i][2], h = s.viewport[i][3];
        if (w == 0.0f && h == 0.0f) x = 0, y = 0, w = (float)width, h = (float)height;
        // (NVN's NDC has +y up as D3D's: the viewport as the game gives it is the Vulkan back end's flipped one)
        if (h < 0) {
            static int told;
            if (told++ < 4) logf("d3d12: draws: a viewport of negative height (%g): drawn upside down", h);
            y += h, h = -h;
        }
        if (w < 0) x += w, w = -w;
        vp[i] = {x, y, std::max(w, 1.0f), std::max(h, 1.0f), zn, zf};
        sc[i] = r;
    }
    if (fresh || std::memcmp(b.vp, vp, sizeof b.vp)) {
        l->RSSetViewports(16, vp);
        std::memcpy(b.vp, vp, sizeof b.vp);
    }
    if (fresh || std::memcmp(b.sc, sc, sizeof b.sc)) {
        l->RSSetScissorRects(16, sc);
        std::memcpy(b.sc, sc, sizeof b.sc);
    }
    // (blend_color: the factor blend_factor_of gives, a BindState's kept as it gave it)
    float factor[4];
    if constexpr (std::is_same_v<S, State>) blend_factor_of(s, factor);
    else std::memcpy(factor, s.blend_color, sizeof factor);
    if (fresh || std::memcmp(b.blend, factor, sizeof b.blend)) {
        l->OMSetBlendFactor(factor);
        std::memcpy(b.blend, factor, sizeof b.blend);
    }
    const UINT stencil = s.stencil_ref[0] & 0xFF;
    if (fresh || b.stencil != stencil) {
        l->OMSetStencilRef(stencil);
        b.stencil = stencil;
    }
}

// doc: docs/d3d12.md#82-a-depth-target-a-draw-samples
/// The targets in their states and bound (targets_set). depth_read: the draw samples its depth target (texture_srv left it in
/// kDepthSampled): bound through its read-only view. keep: the targets put in their states and marked drawn now, bound later
/// from what is kept there (a mesh batch's member, mesh_batch_emit); nothing is set on a list, and l may be null
void bind_targets(ID3D12GraphicsCommandList* l, const State& s, const DrawTargets& g, const Attachment& depth, D3D12_VIEWPORT vp[16],
                  bool depth_read = false, BindKept* keep = nullptr) {
    // (only the levels drawn into: a chain of mips samples the level before the one it draws)
    for (UINT i = 0; i < g.nrt; i++)
        if (g.ct[i])
            target_level_state(g.ct[i], g.ct_level[i], 1, D3D12_RESOURCE_STATE_RENDER_TARGET), g.ct[i]->drawn = true, g.ct[i]->e5 = false,
                target_rendered(g.ct[i]);
    D3D12_CPU_DESCRIPTOR_HANDLE dsv = depth.view;
    if (g.ds && depth_read) {   // (no read-only view made: writable, as before)
        const D3D12_CPU_DESCRIPTOR_HANDLE ro = depth_view_read_only(depth);
        if (ro.ptr) dsv = ro;
        else depth_read = false;
    }
    if (g.ds)
        target_level_state(g.ds, g.ds_level, 1, depth_read ? kDepthSampled : D3D12_RESOURCE_STATE_DEPTH_WRITE), g.ds->drawn = true,
            target_rendered(g.ds);
    if (keep) {
        BindState& k = keep->s;
        static_assert(sizeof k.viewport == sizeof s.viewport && sizeof k.scissor == sizeof s.scissor &&
                          sizeof k.stencil_ref == sizeof s.stencil_ref && sizeof k.blend_color == sizeof s.blend_color,
                      "BindState holds State's fields");
        keep->dsv = dsv;
        std::memcpy(k.viewport, s.viewport, sizeof k.viewport);
        k.depth_near = s.depth_near, k.depth_far = s.depth_far;
        std::memcpy(k.scissor, s.scissor, sizeof k.scissor);
        std::memcpy(k.stencil_ref, s.stencil_ref, sizeof k.stencil_ref);
        blend_factor_of(s, k.blend_color);   // (as targets_set sets it from the State)
        return;
    }
    targets_set(l, s, g, dsv, vp);
}

/// RX_D3D12_SERIAL=1 (a diagnosis): a UAV barrier on everything after each draw and dispatch, so that each waits for the one
/// before it and DRED's breadcrumbs stop at the one that faulted, not at the oldest of those the GPU ran together
void serial_barrier(ID3D12GraphicsCommandList* l) {
    static const bool on = [] {
        const bool v = env_on("RX_D3D12_SERIAL");
        if (v) logf("d3d12: RX_D3D12_SERIAL: each draw and dispatch waits for the one before it");
        return v;
    }();
    if (!on) return;
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    l->ResourceBarrier(1, &b);
}

/// Whether a draw that samples its depth target has it bound read-only (RX_D3D12_NO_DEPTH_READ_ONLY=1: writable, in DEPTH_WRITE
/// as it is sampled, as before)
bool depth_read_only_on() {
    static const bool on = !env_on("RX_D3D12_NO_DEPTH_READ_ONLY");
    return on;
}

// doc: docs/d3d12.md#82-a-depth-target-a-draw-samples
/// The pipeline of a draw that samples the depth target it tests against, which bind_targets binds read-only for it: its own, or
/// the same one writing neither depth nor stencil when its own writes them (what it would have written there is dropped)
Pipe* read_only_depth_pipe(const Program& p, const Fixed& fx, const InputLayout& il, const DrawTargets& tg, Pipe* own,
                           bool search = false) {
    const bool depth_writes = fx.depth.DepthEnable && fx.depth.DepthWriteMask != D3D12_DEPTH_WRITE_MASK_ZERO;
    const bool stencil_writes = fx.depth.StencilEnable && fx.depth.StencilWriteMask != 0;
    static std::unordered_set<uint64_t> told;   // (each program once, 16 at most)
    if (told.size() < 16 && told.insert(p.key).second)
        logf("d3d12: a draw (program %016llx) samples the depth target it tests against (%ux%u): bound read-only%s",
             (unsigned long long)p.key, tg.width, tg.height,
             !depth_writes && !stencil_writes ? ""
             : depth_writes                   ? (stencil_writes ? ", its depth and stencil writes dropped" : ", its depth writes dropped")
                                              : ", its stencil writes dropped");
    if (!depth_writes && !stencil_writes) return own;
    Fixed ro = fx;
    ro.depth.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ZERO;
    ro.depth.StencilWriteMask = 0;
    return graphics_pipeline(p, ro, il, tg.rtv, tg.nrt, tg.dsv, tg.samples, search);
}

}  // namespace

uint64_t roots_hash() { return hash_of(root_hashes, 0x510e527fade682d1ull); }

// doc: docs/d3d12.md#37-the-pipeline-store
void pipes_remade(int64_t present) {
    const uint64_t done = dev.fence ? dev.fence->GetCompletedValue() : 0;
    while (!retired.empty() && retired.front().at <= done) {
        pipe_free(retired.front().pso);
        retired.pop_front();
    }
    std::vector<Remade> made;
    {
        std::lock_guard<std::mutex> g(remade_mu);
        if (remade.empty()) return;
        made.swap(remade);
    }
    int put = 0;
    for (const Remade& r : made) {
        if (!pipe_made(*r.pe)) {   // (made again before its first making's job had ended: at a later present)
            std::lock_guard<std::mutex> g(remade_mu);
            remade.push_back(r);
            continue;
        }
        if (r.pe->pso.p) retired.push_back({dev.signaled, r.pe->pso.p});   // (every list that drew with it is executed)
        r.pe->pso.p = r.pso;
        put++;
    }
    static int64_t total, told_at = INT64_MIN / 2;
    total += put;
    if (put && remakes_left.fetch_sub(put) == put && present - told_at >= 1800) {   // (all in place: said 1,800 presents apart)
        told_at = present;
        logf("d3d12: the pipeline store: %lld of its graphics pipelines made again from their shaders and in place, at present "
             "%lld", (long long)total, (long long)present);
    }
}

// doc: docs/d3d12.md#37-the-pipeline-store
/// (a present, after pipes_remade: no list open) The pipelines no draw or dispatch asked for in RX_D3D12_PIPES_UNUSED
/// presents (3600) let go, those unused longest first, while more than RX_D3D12_PIPES_KEEP (512) are held; each is made
/// again when one asks for it (pipe_use). Each holds the driver's memory for its code, about 1 MB of VRAM on an A750, and
/// the maps keep every one made: 1,700 of them ran an 8 GB card out of memory in 9 minutes of play. Its pso goes as the
/// store's do (retired): released once the GPU passed the lists executed before this present, the last that drew with it.
/// Not while the store's are made again (a remake waiting puts its pso in place at a present). RX_D3D12_PIPES_UNUSED=0:
/// none let go.
/// While VRAM is over 85% of what the driver allows, before the textures go at 90%, or over 95% where that is 8 GB or more, after
/// them (vram_over, pipes_pressed_at), those unused in RX_D3D12_PIPES_UNUSED_PRESSED presents (300) go, down to RX_D3D12_PIPES_KEEP_PRESSED (256) held. A walk in Kokiri Forest on the A750 held 1,860 pipelines (about
/// 2.3 GB) at 12 presents a second, where 3,600 presents are five minutes: none went, and the textures' budget let 5,500
/// textures go (6 GB) and made 2,000 again, each a stall, with VRAM at 6.0 to 6.8 GB of 6.9. A pipeline made again comes from
/// the pipeline store's blob, not a new compile. No more go at once than VRAM is over by, at 1 MB each, and 32: all the unused
/// ones went (743 in one present), and half of them were asked for again in the minutes after
void pipes_let_go(int64_t present) {
    pipes_present = present;
    static const int64_t unused_calm = env_int("RX_D3D12_PIPES_UNUSED", 3600);
    static const int64_t keep_calm = std::max(0, env_int("RX_D3D12_PIPES_KEEP", 512));
    static const int64_t unused_pressed = env_int("RX_D3D12_PIPES_UNUSED_PRESSED", 300);
    static const int64_t keep_pressed = std::max(0, env_int("RX_D3D12_PIPES_KEEP_PRESSED", 256));
    if (unused_calm <= 0 || present % 60 || remakes_left.load() > 0) return;
    const uint64_t over = unused_pressed > 0 ? vram_over() : 0;
    const bool pressed = over > 0;
    const int64_t unused = pressed ? std::min(unused_pressed, unused_calm) : unused_calm;
    const int64_t keep = pressed ? std::min(keep_pressed, keep_calm) : keep_calm;
    std::vector<Pipe*> held, old;
    const auto look = [&](Pipe* pe) {
        if (!pipe_made(*pe) || !pe->pso.p) return;   // (being made, whose worker writes pso; refused; or let go already)
        held.push_back(pe);
        if (present - pe->used >= unused) old.push_back(pe);
    };
    for (auto& kv : pipelines) look(kv.second.get());
    for (auto& kv : compute_pipelines) look(kv.second.get());
    if ((int64_t)held.size() <= keep || old.empty()) return;
    size_t n = std::min(old.size(), held.size() - (size_t)keep);
    if (pressed) n = std::min(n, (size_t)(over >> 20) + 32);
    std::partial_sort(old.begin(), old.begin() + (std::ptrdiff_t)n, old.end(),
                      [](const Pipe* a, const Pipe* b) { return a->used < b->used; });
    for (size_t i = 0; i < n; i++) {
        Pipe* pe = old[i];
        retired.push_back({dev.signaled, pe->pso.p});   // (every list that drew with it is executed)
        pe->pso.p = nullptr;
        pe->let_go = true;
    }
    pipes_let_go_n += (int64_t)n;
    static int64_t told_at = INT64_MIN / 2;
    if (present - told_at >= 1800) {
        told_at = present;
        logf("d3d12: pipelines: %zu unused in %lld presents let go at present %lld (%zu held)%s, %lld let go and %lld made "
             "again in the run", n, (long long)unused, (long long)present, held.size() - n,
             pressed ? ", VRAM near its budget" : "", (long long)pipes_let_go_n, (long long)pipes_back_n);
    }
}

/// (replay_mu) The pipelines the run holds, for the video memory line (d3d_present.cpp): the map keeps every one it made, and
/// each takes the driver's VRAM for its shaders' code, which no line counts otherwise; the store's made again hold two a while
std::string pipelines_line() {
    size_t waiting = 0;
    {
        std::lock_guard<std::mutex> g(remade_mu);
        waiting = remade.size();
    }
    size_t graphics = 0, compute = 0;   // (made, with a pso: not refused, not let go)
    for (const auto& kv : pipelines) graphics += pipe_made(*kv.second) && kv.second->pso.p;
    for (const auto& kv : compute_pipelines) compute += pipe_made(*kv.second) && kv.second->pso.p;
    char b[300];
    snprintf(b, sizeof b, "pipelines: %zu graphics, %zu compute held, %zu put out of use not let go yet, %zu made again waiting, "
             "%lld let go unused and %lld made again after in the run",
             graphics, compute, retired.size() + pipes_freed_left(), waiting, (long long)pipes_let_go_n, (long long)pipes_back_n);
    return b;
}

void inplace_flush() {
    if (!inplace_tally.n) return;
    work_add_n(kWorkInplace, inplace_tally.n, inplace_tally.ns, inplace_tally.longest, inplace_tally.bytes);
    inplace_tally = {};
}

int64_t st_barriers[kBarrierKinds];   // (rings_line's window, by kind)
void count_barriers(BarrierKind kind, int64_t n) { st_barriers[kind] += n; }

std::string rings_line() {
    std::string s = "; rings:";
    char b[200];
    const std::pair<const char*, Ring*> rings[] = {{"upload", &upload}, {"upload in VRAM", &upload_vram}, {"views", &views},
                                                   {"storage", &storage}, {"bounce", &bounce}};
    for (const auto& [name, r] : rings) {
        if (!r->size) continue;
        if (r == &views) snprintf(b, sizeof b, " %s %lld taken", name, (long long)r->taken);
        else snprintf(b, sizeof b, " %s %.1f MB", name, (double)r->taken / 1048576.0);
        s += b;
        if (r->waits || r->sends) {
            snprintf(b, sizeof b, " (%lld waits %.0f ms, %lld sends)", (long long)r->waits, (double)r->wait_ns / 1e6,
                     (long long)r->sends);
            s += b;
        }
        s += ",";
        r->taken = r->waits = r->wait_ns = r->sends = 0;
    }
    if (bounce.size) {
        snprintf(b, sizeof b, " copied in %.1f MB, back %.1f MB,", (double)live_in_bytes / 1048576.0,
                 (double)live_back_bytes / 1048576.0);
        s += b;
        live_back_bytes = live_in_bytes = 0;
    }
    if (shadow_buf) {
        snprintf(b, sizeof b, " compared %.1f MB,", (double)st_diffed_bytes / 1048576.0);
        s += b;
        st_diffed_bytes = 0;
    }
    if (homes.heap.size) {
        uint64_t bytes = 0;
        for (const auto& [lo, h] : homes.m) bytes += h.hi - h.lo;
        snprintf(b, sizeof b, " homes %llu %.1f MB,", (unsigned long long)homes.m.size(), (double)bytes / 1048576.0);
        s += b;
    }
    snprintf(b, sizeof b, " lists sent before a draw for a copy %lld (%lld of draws with no global memory, %lld for the mesh "
             "fallback's copies alone, %lld while the GPU waited),", (long long)st_splits, (long long)st_splits_bare,
             (long long)st_splits_mesh, (long long)st_splits_idle);
    s += b;
    st_splits = st_splits_bare = st_splits_mesh = st_splits_idle = 0;
    snprintf(b, sizeof b,
             " lists sent on the way %lld (for an idle GPU %lld), draws' geometry over a live copy %lld,",
             (long long)st_lists_on_the_way, (long long)st_idle_sends, (long long)st_geo_live);
    s += b;
    st_lists_on_the_way = st_geo_live = st_idle_sends = 0;
    snprintf(b, sizeof b, " barriers: %lld transitions of buffers (%lld more between geometry and storage), %lld of textures' "
             "subresources, %lld UAV (%lld more the game's),", (long long)st_barriers[kBarrierBuffer],
             (long long)st_barriers[kBarrierGeoStorage], (long long)st_barriers[kBarrierTexture], (long long)st_barriers[kBarrierUav],
             (long long)st_barriers[kBarrierGameUav]);
    s += b;
    for (int64_t& n : st_barriers) n = 0;
    snprintf(b, sizeof b, " pipelines set %lld (%lld kept as the list had them),", (long long)st_pso_sets, (long long)st_pso_kept);
    s += b;
    st_pso_sets = st_pso_kept = 0;
    snprintf(b, sizeof b, " views made %lld, copied from the view cache %lld,", (long long)st_views_made, (long long)st_views_copied);
    s += b;
    st_views_made = st_views_copied = 0;
    {   // (RX_D3D12_MEMOS)
        int64_t m[4], v[2];
        memo_counts(m);
        srv_memo_counts(v);
        snprintf(b, sizeof b,
                 " memos (%d): programs %lld of %lld, answers %lld of %lld, views %lld of %lld, pipelines %lld of %lld, sampler tables "
                 "%lld of %lld,",
                 memos_now.load(), (long long)m[0], (long long)m[1], (long long)m[2], (long long)m[3], (long long)v[0],
                 (long long)v[1], (long long)st_pipes_memo, (long long)st_pipes_asked, (long long)st_samps_memo,
                 (long long)st_samps_asked);
        st_pipes_memo = st_pipes_asked = st_samps_memo = st_samps_asked = 0;
        s += b;
    }
    if (gp_rule.draws) {   // (RX_D3D12_GP_TABLE=3: what the rule said, whatever RX_D3D12_GP_TABLE_DRAWS made of it)
        const int64_t* by = gp_rule.by;
        snprintf(b, sizeof b, " global loads: %lld draws and dispatches, %lld to search (a copy written by the draw %lld,",
                 (long long)gp_rule.draws, (long long)gp_rule.searched, (long long)by[kGpCopyWritten]);
        s += b;
        snprintf(b, sizeof b, " bound by a stage that stores %lld, written before %lld, bounced %lld, a snapshot %lld,",
                 (long long)by[kGpCopyStores], (long long)by[kGpCopyDirty], (long long)by[kGpBounced], (long long)by[kGpSnapshot]);
        s += b;
        snprintf(b, sizeof b, " outside the table %lld, a pointer table's pool %lld, no table %lld, a batch's clean copy %lld),",
                 (long long)by[kGpOutside], (long long)by[kGpPointerPool], (long long)by[kGpNoTable], (long long)by[kGpBatch]);
        s += b;
        if (gp_table_mode() == 4) {   // (two programs: the draws and dispatches drawn with S's pipeline)
            snprintf(b, sizeof b, " %lld with the search's program,", (long long)st_gp_searching);
            s += b;
            st_gp_searching = 0;
        }
        gp_rule.draws = gp_rule.searched = 0;
        for (int64_t& v : gp_rule.by) v = 0;
    }
    snprintf(b, sizeof b, " driver banks %lld made, %lld kept (%lld made again the same),", (long long)st_banks_made,
             (long long)(st_banks_kept), (long long)st_banks_same);
    s += b;
    st_banks_made = st_banks_kept = st_banks_same = 0;
    snprintf(b, sizeof b, " sampler heaps taken %lld (%llu waits %.0f ms)", (long long)st_sampler_resets.exchange(0),
             (unsigned long long)samplers.waits, (double)samplers.wait_ns / 1e6);
    s += b;
    if (st_mesh_fallback) {
        snprintf(b, sizeof b, "; mesh draws %lld by the fallback", (long long)st_mesh_fallback.exchange(0));
        s += b;
    }
    if (st_batches || st_alone_writes || st_alone_states) {   // (RX_D3D12_MESH_BATCH: mesh_batch_emit's)
        snprintf(b, sizeof b,
                 "; mesh batches %lld of %lld draws (ended by other work %lld, other targets %lld, full %lld, the payloads %lld)",
                 (long long)st_batches, (long long)st_batched, (long long)st_batch_ends[kEndOther],
                 (long long)st_batch_ends[kEndTargets], (long long)st_batch_ends[kEndFull], (long long)st_batch_ends[kEndPayload]);
        s += b;
        snprintf(b, sizeof b, ", drawn alone %lld for a stage that writes memory, %lld for their targets' states",
                 (long long)st_alone_writes, (long long)st_alone_states);
        s += b;
        snprintf(b, sizeof b, "; %lld batches with direct counts, %lld members indirect, %lld that sample; the batches in %lld runs with no "
                 "write by the GPU between them (%lld within a list)", (long long)st_batch_direct, (long long)st_batch_indirect,
                 (long long)st_batch_samples, (long long)st_batch_runs, (long long)st_batch_list_runs);
        s += b;
        st_batch_direct = st_batch_runs = st_batch_list_runs = st_batch_indirect = st_batch_samples = 0;
        st_batches = st_batched = st_alone_writes = st_alone_states = 0;
        for (int64_t& n : st_batch_ends) n = 0;
    }
    if (st_colour_feedback) {   // (colour_taken's: what each read where it wrote is undefined)
        snprintf(b, sizeof b, "; draws that sample a colour target where they write it %lld", (long long)st_colour_feedback);
        s += b;
        st_colour_feedback = 0;
    }
    snprintf(b, sizeof b, "; samplers made %llu in %llu tables (%zu distinct), border colours %zu (%zu of samplers that sample the "
             "border)", (unsigned long long)borders.made, (unsigned long long)borders.tables, borders.distinct.size(),
             borders.all.size(), borders.sampled.size());
    s += b;
    samplers.waits = 0, samplers.wait_ns = 0;
    if (st_geo_in_place || st_geo_given_up)   // (its own line: the replay's is cut at about a kilobyte)
        logf("d3d12: the last window's draws: %lld read their indices and vertices in place, %lld copied them (%lld of those "
             "after their own views took a pool another way)",
             (long long)st_geo_in_place, (long long)(st_geo_copied), (long long)st_geo_given_up);
    st_geo_in_place = st_geo_copied = st_geo_given_up = 0;
    if (st_cbuf_asked)
        logf("d3d12: the last window's uniform buffers: %lld of %lld given the list's earlier copy of their range, %.1f MB not "
             "copied; %lld copies not given again after a write the GPU's progress made over them", (long long)st_cbuf_given,
             (long long)st_cbuf_asked, (double)st_cbuf_saved / 1048576.0, (long long)st_cbuf_retired);
    st_cbuf_asked = st_cbuf_given = st_cbuf_saved = st_cbuf_retired = 0;
    s += recorder_line();
    return s;
}

uint64_t* page_table() { return pages_cpu; }
uint64_t* page_table_shadow() { return pages_cpu ? pages_shadow.data() : nullptr; }

/// The twin's entries of the pages of [lo, hi) in the page table's windows, from the page table's (the
/// CPU's copy of them, pages_shadow): into the page's pool's mirror where the pool view the entry points into has a mirror's view
/// (mirror_pages_mirror) and GPU work wrote no page of it (gpu_pages), else the page table's own. The GPU reads an entry whole (8
/// bytes, aligned) as it was before the write or after: a list in flight reads either copy, which hold the same bytes until GPU
/// work writes the page, and that work is recorded after its pages' entries went back to the pool (mirror_mark)
void mirror_pages_range(uint64_t lo, uint64_t hi) {
    if (!mirror_pages_cpu || lo >= hi) return;
    twin_gen++;
    lo &= ~0xFFFull, hi = (hi + 0xFFF) & ~0xFFFull;
    for (const lsvk::PageWindow& w : lsvk::kPageWindows) {
        const uint64_t a0 = std::max(lo, w.base), a1 = std::min(hi, w.base + w.bytes);
        if (a0 >= a1) continue;
        const bool exact = back_mirror_wanted();   // (the mirrors have what went back: only the pages stored to in the pool stay)
        const std::map<uint64_t, uint64_t>& marks = exact ? direct_pages : gpu_pages;
        auto g = marks.upper_bound(a0);   // (the marks: the one that holds a0, if any, then those after it)
        if (g != marks.begin() && std::prev(g)->second > a0) --g;
        for (uint64_t p = a0; p < a1; p += 4096) {
            while (g != marks.end() && g->second <= p) ++g;
            const bool marked = (g != marks.end() && g->first <= p) ||
                                (!exact && (marked_in(store_pages, p, p + 4096) || marked_in(back_pages, p, p + 4096)));
            const uint64_t i = w.first + ((p - w.base) >> 12), e = pages_shadow[i];
            uint64_t v = e;
            if (e && !marked) {
                const uint64_t s = e >> 32;
                if (s >= kPoolViews && s - kPoolViews < pool_views.size())
                    if (const PoolView& pv = pool_views[s - kPoolViews]; pv.mirror && !pv.mirror_at)
                        v = pv.mirror << 32 | (e & 0xFFFFFFFFull);
            }
            mirror_pages_cpu[i] = v;
        }
    }
}

int64_t page_view(ID3D12Resource* buf, uint64_t offset, uint64_t bytes) {
    if (!pages_cpu || (offset & 15) || !bytes || bytes > (4ull << 27)) return -1;
    uint64_t slot;
    if (pool_views_used < kPoolViewsMax) {
        slot = kPoolViews + pool_views_used++;
    } else {   // (all made: one given back, once the GPU passed the list open when its null view was written)
        if (!pool_views_cooling.empty()) {
            const uint64_t done = dev.fence->GetCompletedValue();
            size_t kept = 0;
            for (const auto& c : pool_views_cooling)
                if (c.first > done) pool_views_cooling[kept++] = c;
                else pool_views_free.push_back(c.second);
            pool_views_cooling.resize(kept);
        }
        if (pool_views_free.empty()) return -1;
        slot = pool_views_free.back();
        pool_views_free.pop_back();
    }
    if (mirror_pages_cpu) {   // (a mirror's view of the same bytes, mirror_pages_mirror)
        if (pool_views.size() <= slot - kPoolViews) pool_views.resize(slot - kPoolViews + 1);
        pool_views[slot - kPoolViews] = {buf, offset, bytes, 0};
    }
    D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
    u.Format = DXGI_FORMAT_R32_TYPELESS;
    u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
    u.Buffer.FirstElement = offset / 4;
    u.Buffer.NumElements = (UINT)(bytes / 4);
    u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
    view_uav(buf, nullptr, &u, {view_cpu.ptr + (SIZE_T)slot * view_step});
    rec::settle();   // (the view made before the page table points at it, which the GPU reads at once)
    // (the view, write-combined like the page table, in memory before the entry: such stores to two lines may land in
    // either order)
    _mm_sfence();
    return (int64_t)slot;
}

int64_t page_views_used() { return (int64_t)pool_views_used; }

void page_view_free(int64_t slot) {
    if (slot < (int64_t)kPoolViews || slot >= (int64_t)(kPoolViews + pool_views_used)) return;
    D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
    u.Format = DXGI_FORMAT_R32_TYPELESS;
    u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
    u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
    view_uav(nullptr, nullptr, &u, {view_cpu.ptr + (SIZE_T)slot * view_step});   // (the buffer goes: no view of it is left)
    if ((uint64_t)slot - kPoolViews < pool_views.size()) {   // (the twin's)
        PoolView& v = pool_views[(uint64_t)slot - kPoolViews];
        if (v.mirror) mirror_views_dying.push_back({dev.signaled + 1, v.mirror});
        v = PoolView{};
    }
    pool_views_cooling.push_back({dev.signaled + 1, (uint64_t)slot});
}

int64_t page_views_free() { return (int64_t)(pool_views_free.size() + pool_views_cooling.size()); }

uint64_t blocks_key() {
    static const uint64_t k = getenv("RX_D3D12_BLOCKS") ? strtoull(getenv("RX_D3D12_BLOCKS"), nullptr, 16) : 0;
    return k;
}

uint64_t blocks_base() { return blocks_buf.get() ? kBlocksView << 32 : 0; }

uint64_t probe_base() { return probe_buf.get() ? kProbeView << 32 : 0; }

namespace {
int64_t drawn_at_send;   // (replay_mu) st_drawn when the open list was last sent
}  // namespace

void send_if_long() {
    const ListSwitches& w = list_switches();
    const int64_t held = st_drawn.load(std::memory_order_relaxed) - drawn_at_send;
    const bool due = w.send_every && held >= w.send_every;   // (RX_D3D12_SEND_EVERY)
    // (12 draws held and the GPU past every list sent, so it waits for this one: docs/d3d12.md section 6. The fence read only
    // once the list holds that many, and on Arc B-series at every 4th draw from there: read at each it was 3 % of the replay)
    constexpr int64_t kSendIdle = 12;
    static const int64_t ask_every = battlemage() ? 4 : 1;
    static int64_t asked = -ask_every;   // (st_drawn when last asked)
    const bool ask = !due && held >= kSendIdle && drawn_at_send + held - asked >= ask_every;
    if (ask) asked = drawn_at_send + held;
    const bool idle = ask && dev.fence->GetCompletedValue() >= dev.signaled;
    if ((due || idle) && cmd_open()) {
        st_idle_sends += idle;
        const OnTheWay way;
        cmd_flush();
    }
}

int64_t drawn_unsent() { return st_drawn.load(std::memory_order_relaxed) - drawn_at_send; }

// doc: docs/d3d12.md#51-the-way-back
/// (cmd_flush) The bounce's live copies back to their pools at the list's end, but for the fresh ones (live_back_all): the CPU
/// learns what the GPU did from the lists' fences. The bounce ring's copies go back with it: their room is the ring's again
/// once the GPU passed the list
void draws_list_closing(ID3D12GraphicsCommandList* l) {
    if (on_the_way) st_lists_on_the_way++;
    live_back_all(l);
}

void draws_frame_end() {
    mirrors_make();   // (the VRAM mirrors wanted since; the audit)
    home_frame++;
    homes.stale(home_frame, 120);
    leave_line();
}

bool pool_closing(ID3D12Resource* buf) {
    for (const LiveRange& r : live.v)
        if (r.pool == buf) return false;
    std::vector<uint64_t> drop;
    for (const auto& [lo, h] : homes.m) {
        if (h.pool != buf) continue;
        if (h.live) return false;
        drop.push_back(lo);
    }
    if (const auto it = mirrors.find(buf); it != mirrors.end()) {
        if (it->second.buf) return false;   // (given up first, as the game freed its pool: mirrors_make)
        mirror_forget(it);
    }
    for (const uint64_t lo : drop) homes.drop(lo);   // (homes are taken by range: a pool opened since over it makes its own)
    return true;
}

void pool_closed(ID3D12Resource* buf) { buffer_use_slots.drop(buf), buffer_uses.erase(buf); }

/// (homes_collected, between a submit's draws) The live copies no list was opened for go back, unwritten: a home taken with nothing
/// to copy in, its draw or dispatch then left out, and cmd_flush had no list to close. Kept live, the next submit's work would
/// take the home without the pages the CPU wrote since, and work from the old ones
void live_unsent_back() {
    if (live.v.empty() || cmd_open()) return;   // (an open list's go back as it is sent)
    std::vector<LiveRange> out;
    out.swap(live.v);
    for (LiveRange& r : out) r.dirty = false;   // (a view was taken as written, and nothing recorded wrote it)
    live_back(nullptr, out);
}

void homes_invalidated(uint64_t guest, uint64_t n) { if (guest && leave_wanted()) leave_invalidated(guest, n, "the game read"); }

void homes_given_back(uint64_t lo, uint64_t hi) {
    lo = (lo + 0xFFF) & ~0xFFFull, hi &= ~0xFFFull;   // (whole pages, as the host gives them back)
    if (lo < hi) leave_given_back(lo, hi);
}

void homes_collected(uint32_t before) {
    leave_collected(before);
    mirrors_collected(before);   // (the VRAM mirrors)
    live_unsent_back();
}

void cbuf_retired_write(uint64_t dst, uint64_t n) { cbuf_retired_note(dst, n); }

void homes_stream_write(uint64_t dst, uint64_t n, const char* what) {
    cbuf_stream_write(dst, n);   // (the uniform buffers' copies made before it, over its bytes, are not given again)
}

void homes_written_now(uint64_t dst, uint64_t n, const void* bytes) {
    // (RX_D3D12_BACK_MIRROR: a page that live copies went back over, read in its mirror, is written there too)
    const bool mirrored = back_mirror_wanted() && marked_in(back_pages, dst, dst + n);
    if ((homes.m.empty() && !mirrored) || !n) return;
    const std::vector<uint64_t> over = homes.over(dst, dst + n);
    if (over.empty() && !mirrored) return;
    std::vector<LiveRange> out;
    live.take_over(dst, dst + n, &out);
    if (!out.empty()) {
        bool written = false;
        for (const LiveRange& r : out) written |= r.dirty;
        ID3D12GraphicsCommandList* const l = written ? cmd() : nullptr;
        if (written && !l) return;   // (the device is lost)
        live_back(l, out);
    }
    if (!over.empty()) leave_yield(dst, dst + n, true);
    for (uint64_t lo : over) homes.drop(lo);
    static int logged;
    if (!over.empty() && logged++ == 0) logf("d3d12: a small clear or a counter's report writes memory the bounce kept a copy of: the copy is made again");
    // (on the GPU too, in the list's order: a copy back it has not made yet would put the old words over the CPU's)
    ID3D12Resource* from = nullptr;
    uint64_t from_at = 0, to_at = 0, avail = 0;
    uint8_t* const up = ring_upload(n, 16, &from, &from_at);
    if (!up) return;
    std::memcpy(up, bytes, (size_t)n);
    ID3D12GraphicsCommandList* const l = cmd();   // (asked for last: the ring may have sent the list)
    ID3D12Resource* const to = l ? inplace_buffer(dst, &to_at, &avail) : nullptr;
    if (!to || avail < n) return;
    BarrierBatch bb;
    ID3D12Resource* const m = back_mirror_of(to, to_at, n);
    bb.add(l, to, D3D12_RESOURCE_STATE_COPY_DEST);
    if (m) bb.add(l, m, D3D12_RESOURCE_STATE_COPY_DEST);
    bb.send(l);
    l->CopyBufferRegion(to, to_at, from, from_at, n), list_copied();
    if (m) l->CopyBufferRegion(m, to_at, from, from_at, n);
    if (m) bb.add(l, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.add(l, to, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.send(l);
}

void list_copied() { copied_at = flushes, mesh_copied_at = ~0ull, gpu_writes++; }

// doc: docs/d3d12.md#6-sync
namespace {
int64_t b2b_now, b2b_in_place, b2b_cpu;
Ref<ID3D12Resource> b2b_between;   // (a copy inside one pool: a buffer is a copy's source and its target at once in no state)
constexpr uint64_t kB2bNow = 8u << 20, kB2bBetween = 1u << 20;

ID3D12Resource* b2b_scratch() {
    if (!b2b_between) {
        D3D12_HEAP_PROPERTIES hp{};
        hp.Type = D3D12_HEAP_TYPE_DEFAULT;
        D3D12_RESOURCE_DESC rd{};
        rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
        rd.Width = kB2bBetween;
        rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
        rd.SampleDesc.Count = 1;
        rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        if (!device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                        IID_PPV_ARGS(b2b_between.put())), "a buffer copy's buffer"))
            return nullptr;
        name_object(b2b_between.get(), "a buffer copy inside one pool");
    }
    return b2b_between.get();
}
}  // namespace

bool copy_b2b(uint64_t dst, uint64_t src, uint64_t n, std::vector<uint8_t>* bytes) {
    uint64_t to_at = 0, from_at = 0, avail = 0;
    ID3D12Resource* to = inplace_buffer(dst, &to_at, &avail);
    ID3D12GraphicsCommandList* l = to && avail >= n ? cmd() : nullptr;
    if (!l) return b2b_cpu++, false;
    live_back_all(l);   // (what the GPU wrote in a live copy, in its pool first; and marked as GPU work's)
    leave_yield(src, src + n), leave_yield(dst, dst + n, true);
    ID3D12Resource* from = nullptr;
    bytes->clear();
    if (mirrors_wanted() && n <= kB2bNow && !gpu_wrote(src, src + n)) {   // (the marks are kept with the mirrors on)
        if (uint8_t* p = ring_upload(n, 16, &from, &from_at)) {
            bytes->resize((size_t)n);
            ub_read(src, bytes->data(), (size_t)n);
            std::memcpy(p, bytes->data(), (size_t)n);
        } else {
            from = nullptr;
        }
        if (!(l = cmd())) return bytes->clear(), b2b_cpu++, false;   // (the ring may have sent the list)
    }
    const bool now = from != nullptr;
    if (!now && (!(from = inplace_buffer(src, &from_at, &avail)) || avail < n)) return b2b_cpu++, false;
    ID3D12Resource* between = from == to ? b2b_scratch() : nullptr;
    if (from == to && !between) return b2b_cpu++, false;
    for (uint64_t lo : homes.over(dst, dst + n)) homes.drop(lo);   // (the pool changes under them)
    BarrierBatch bb;
    const auto copy = [&](ID3D12Resource* a, uint64_t a_at, ID3D12Resource* b, uint64_t b_at, uint64_t size) {
        if (a != upload_buf.get()) bb.add(l, a, D3D12_RESOURCE_STATE_COPY_SOURCE);   // (the upload heap: in its one state)
        bb.add(l, b, D3D12_RESOURCE_STATE_COPY_DEST);
        bb.send(l);
        l->CopyBufferRegion(b, b_at, a, a_at, size);
    };
    if (!between) {
        copy(from, from_at, to, to_at, n);
    } else {   // (one over the other: from the end that the copy does not write first)
        const bool back = dst > src && dst < src + n;
        for (uint64_t done = 0; done < n;) {
            const uint64_t part = std::min(n - done, kB2bBetween), at = back ? n - done - part : done;
            copy(from, from_at + at, between, 0, part);
            copy(between, 0, to, to_at + at, part);
            done += part;
        }
    }
    list_copied();
    if (!now && from != to) bb.add(l, from, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.add(l, to, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);   // (the pools as their pointers' views take them)
    bb.send(l);
    mirror_mark(dst, dst + n);   // (the GPU's bytes: read in place from here on)
    direct_mark(dst, dst + n);
    return (now ? b2b_now : b2b_in_place)++, true;
}

void copy_b2b_stats(int64_t* bytes_now, int64_t* in_place, int64_t* on_cpu) {
    *bytes_now = b2b_now, *in_place = b2b_in_place, *on_cpu = b2b_cpu;
}

void rings_flushed(uint64_t value) {
    flushes++;
    drawn_at_send = st_drawn.load(std::memory_order_relaxed);
    if (!ready) return;
    upload.flushed(value);
    upload_vram.flushed(value);
    views.flushed(value);
    storage.flushed(value);
    bounce.flushed(value);
}

uint8_t* ring_upload(uint64_t n, uint64_t align, ID3D12Resource** buffer, uint64_t* offset) {
    if (!setup()) return nullptr;
    const uint64_t at = upload.alloc(n, align);   // (a copy's source: system memory whatever the list's RX_D3D12_UPLOAD_VRAM)
    if (at == kNone) return nullptr;
    *buffer = upload_buf.get();
    *offset = at;
    return upload_cpu + at;
}

// doc: docs/d3d12.md#36-workers
/// (replay_mu) The replay's wait for a program's translation (program_wait), the programs the op stream asks for after this op
/// started first (d3d_replay.cpp translate_ahead): the workers make them while this one is waited for, where each was made in
/// turn as the replay came to its draw
static void program_wait_ahead(const Program& p) {
    if (program_made(p)) return;
    translate_ahead();
    program_wait(p);
}

void colour_types(const Attachment color[8], const Attachment& depth, uint8_t types[8]) {
    DrawTargets tg;
    draw_targets(color, depth, &tg);
    std::memcpy(types, tg.types, 8);
}

void colour_types_ahead(const nvn_p_set_rt& rt, uint8_t types[8]) {
    for (int i = 0; i < 8; i++) {
        types[i] = 0;
        if (i >= rt.n || !rt.color[i]) continue;
        const nvn_view* v = rt.has_cview[i] ? &rt.cview[i] : nullptr;
        bool twice = false;   // (a view at two slots: the later one left unattached, as draw_targets has it)
        for (int j = 0; j < i && !twice; j++)
            twice = rt.color[j] == rt.color[i] && rt.has_cview[j] == rt.has_cview[i] && (!v || !std::memcmp(&rt.cview[j], v, sizeof *v));
        const DXGI_FORMAT f = twice ? DXGI_FORMAT_UNKNOWN : colour_format(rt.color[i], v);
        if (f != DXGI_FORMAT_UNKNOWN) types[i] = color_type(f);
    }
}

const void* program_ahead(const State& s, bool compute, const uint8_t types[8]) {
    const uint8_t none[8]{};
    const Program* p = program_for(s, compute, compute ? none : types);
    return p && !program_made(*p) ? p : nullptr;
}

static bool draw_one(const State& s, const Attachment color[8], const Attachment& depth, const DrawArgs& a) {
    if (!s.has_prog || a.count <= 0 || a.instances <= 0) return left(st_other, "no program, or nothing to draw");
    if (!setup()) return left(st_other, "the draws' setup failed");
    DrawTargets tg;
    if (!draw_targets_or_bare(s, color, depth, &tg)) return left(st_other, "a target there is none of here");
    // (the scene's camera and depth for Intel XeSS, d3d_temporal.cpp: the vertex stage's uniform buffer 0, NVN's binding 0)
    if (temporal_on && tg.nrt && tg.ct[0] && tg.ds)
        temporal_note_scene(tg.ct[0], tg.rtv[0], tg.width, tg.height, tg.ds, tg.ds_level, s.ubo[0][0].addr, s.ubo[0][0].size);
    // the program, the topology, the pipeline
    const Program* p = program_for(s, false, tg.types);
    if (p && program_reading(*p)) {
        // (its program's records read from the program cache on a worker: left out meanwhile where its targets keep an earlier
        // picture, as for a translation, else waited for, the later draws' reads started (translate_ahead), and asked again.
        // What the program's stages write to memory is not known before it is read: a draw that writes some is left out
        // this once too)
        if (targets_persistent(tg) && env_int("RX_D3D12_PIPE_SKIP", 1) != 0)
            return left_pending("its program is being read from the program cache");
        program_wait_ahead(*p);
        p = program_for(s, false, tg.types);
    }
    if (!p || p->compute || p->stages.empty()) return left(st_no_program, "its program does not translate");
    if (p->mesh) return left(st_other, "a mesh program's draw that is no mesh draw");
    // (its translation's back half and its pipeline are made on the workers: a draw that may be left out meanwhile is. Asked
    // only then: most draws find both made)
    int may_skip = -1;
    const auto skippable = [&] {
        if (may_skip < 0) may_skip = may_leave_out(tg, *p) ? 1 : 0;
        return may_skip == 1;
    };
    if (!program_made(*p)) {
        if (skippable()) return left_pending("its program is being translated");
        program_wait_ahead(*p);
    }
    if (p->failed) return left(st_no_program, "its program does not translate");
    // (RX_D3D12_MARKERS=3:<key>: the draw log's text of this program's draws alone, for its marks)
    std::string keyed;
    struct Keyed {
        bool on;
        ~Keyed() {
            if (on) dlog = nullptr;
        }
    } keyed_on{marks_key && !dlog && p->key == marks_key};
    if (keyed_on.on) dlog = &keyed;
    if (dlog) {
        char b[48];
        snprintf(b, sizeof b, " key %016llx;", (unsigned long long)p->key);
        *dlog += b;
        log_global_memory(*p);
    }
    D3D_PRIMITIVE_TOPOLOGY topology;
    int drawn_as = a.prim;
    if (!topology_of(a.prim, &topology, &drawn_as)) return left(st_other, "its primitive");
    const bool converted = drawn_as != a.prim && a.prim != NVN_DRAW_PRIMITIVE_QUAD_STRIP;
    const bool indexed = a.indexed || converted;
    // (the index buffer D3D12 reads: 16-bit for the game's 8- and 16-bit indices, 32-bit for its 32-bit ones and the made ones)
    const bool wide = converted || a.itype == 2;
    Fixed fx;
    fixed_state(s, drawn_as, indexed ? (wide ? 2 : 1) : -1, tg.rtv, tg.dsv, tg.samples, &fx);
    faces_apart(s, fx);
    InputLayout il;
    input_layout(s, p->vertex_inputs, &il);
    if (dlog) {
        for (UINT i = 0; i < il.n; i++) {
            const D3D12_INPUT_ELEMENT_DESC& e = il.e[i];
            nvn_va_st at;
            std::memcpy(&at, &s.vattr[e.SemanticIndex & 15], sizeof at);
            char b[120];
            snprintf(b, sizeof b, " in%u fmt %#x -> DXGI %d slot %u +%u%s;", e.SemanticIndex, (unsigned)at.fmt, (int)e.Format,
                     e.InputSlot, e.AlignedByteOffset, e.InputSlotClass == D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA ? " instanced" : "");
            *dlog += b;
        }
    }
    Pipe* pipe = graphics_pipeline(*p, fx, il, tg.rtv, tg.nrt, tg.dsv, tg.samples);
    if (!pipe_ready(*pipe)) {
        if (skippable()) return left_pending("its pipeline is being made");
        pipe_wait(*pipe);
    }
    ID3D12PipelineState* pso = pipe->pso.get();
    if (!pso) return left(st_no_pipeline, "no pipeline");
    // (a character's draw into the scene, for its motion: d3d_actor.cpp. Only a draw that is made: one left out shows nothing)
    if (temporal_on && tg.nrt && tg.ct[0] && tg.ds && !tg.ds_level && temporal_scene_size(tg.rtv[0], tg.width, tg.height))
        actor_note(s, p->key, a, tg.ds);

    // what it takes from the rings: descriptors, and its indices and vertices unless the pools opened in place hold them as the
    // copies would have them (geometry_in_place): read where they are then
    const int64_t base = a.indexed ? a.base_vertex : a.first;   // (BaseVertexLocation, and the runtime data's first vertex)
    const uint32_t restart = s.restart && !converted ? s.restart_index : ~0u;
    D3D12_INDEX_BUFFER_VIEW ibv{};
    D3D12_VERTEX_BUFFER_VIEW vbv[16]{};
    GeometryPools pools;
    const int64_t sysmem_before = sysmem_reads;
    bool in_place = !converted && geometry_in_place(s, a, il.streams, restart, &ibv, vbv, &pools);
    thread_local std::vector<uint32_t> indices, made;   // (kept: a draw whose indices are read or made allocates nothing)
    indices.clear(), made.clear();
    const std::vector<uint32_t>& draw_indices = converted ? made : indices;
    uint32_t largest = 0, least = 0;
    const uint8_t* scanned = nullptr;   // (scan_indices': the game's indices as its buffer has them)
    // (copied, the streams per vertex are copied from the first vertex the draw reads, and the draw's base moves back by as
    // much: the vertex stage's index is SV_VertexID, which no base moves, plus the runtime data's first vertex, the base still.
    // In place, nothing moves)
    int64_t first_vertex = 0, last_vertex = 0;
    const auto read_geometry = [&]() -> const char* {   // (what the copies take; null: ready, else why the draw is left out)
        if (a.indexed && !converted) scan_indices(s, a, &scanned, &largest, &least);
        if (a.indexed && !scanned && !read_indices(s, a, indices, &largest, &least)) return "its indices";
        if (converted) {
            if (!a.indexed) {   // (the draw's vertices, from its first: BaseVertexLocation puts it back)
                indices.resize((size_t)a.count);
                for (int i = 0; i < a.count; i++) indices[(size_t)i] = (uint32_t)i;
                largest = (uint32_t)a.count - 1, least = 0;
            }
            convert(a.prim, indices, made);
            if (made.empty()) return "no indices made";
        }
        last_vertex = indexed ? base + (int64_t)largest : (int64_t)a.first + a.count - 1;
        first_vertex = std::clamp<int64_t>(indexed ? base + (int64_t)least : (int64_t)a.first, 0, std::max<int64_t>(last_vertex, 0));
        return nullptr;
    };
    if (!in_place)
        if (const char* why = read_geometry()) return left(st_other, why);
    Tables tables[2];
    // (a storage buffer its atomics write runs on a home in VRAM, as a dispatch's: the copies made live for it are fresh until it
    // is drawn or left out, its every way out)
    struct DrawBounce {
        bool recorded = false;   // (the draw is on the list)
        explicit DrawBounce(const Program* p) { bounce_draw = p; }
        ~DrawBounce() { bounce_draw = nullptr, live_settle(recorded); }
    } draw_bounce(!homes_on() ? nullptr : p);
    live_prepare(s, *p, 0, 0);
    bool global = false;
    for (const Stage& st : p->stages) global |= st.info.uses_global_memory;
    // (whether it samples the level of its depth target it tests against, or a colour target at the level it draws into:
    // texture_srv says)
    draw_depth = depth_read_only_on() ? tg.ds : nullptr, draw_depth_level = tg.ds_level, draw_depth_sampled = false;
    colour_note(tg, fx.blend);
    bool taken = false;
    if (in_place) {
        taken = take_all(
            [&] {
                BarrierBatch bb;
                if (ID3D12GraphicsCommandList* l = cmd()) {
                    for (int i = 0; i < pools.n; i++) bb.add(l, pools.r[i], kGeometryRead);
                    bb.send(l);
                }
                return program_tables(s, *p, tables);
            },
            global ? 2 : 1);
        if (taken && !pools.still_read()) {   // (its own views took a pool another way: its geometry copied after all)
            in_place = false;
            st_geo_given_up++;
            if (const char* why = read_geometry()) {
                draw_depth = nullptr, draw_colour.n = 0;
                return left(st_other, why);
            }
        }
    }
    if (!in_place)
        taken = take_all(
            [&] {
                if (indexed && !(scanned ? upload_scanned(scanned, wide ? 4 : 2, (uint64_t)a.count, restart, &ibv)
                                         : upload_indices(draw_indices, wide, restart, &ibv)))
                    return false;
                return upload_vertices(s, il.streams, a, first_vertex, last_vertex, vbv) && program_tables(s, *p, tables);
            },
            global ? 2 : 1);
    if (taken) (in_place ? st_geo_in_place : st_geo_copied)++;
    const uint64_t index_count = scanned || in_place ? (uint64_t)a.count : (uint64_t)draw_indices.size();
    const bool depth_read = draw_depth && draw_depth_sampled;
    draw_depth = nullptr;
    const uint8_t unbound = colour_taken(p->key, tg);
    if (!taken) return left(st_other, "the rings (indices, vertices, views)");
    if (depth_read) {   // (bound read-only: a pipeline that writes neither depth nor stencil, made here the first time)
        Pipe* ro = read_only_depth_pipe(*p, fx, il, tg, pipe);
        pipe_wait(*ro);
        if (!(pso = ro->pso.get())) return left(st_no_pipeline, "no pipeline");
    }
    // (its push block, whose answer picks the pipeline with RX_D3D12_GP_TABLE=4: S's for a draw that must search, made the first
    // time one does and waited for unless the draw may be left out, as T's)
    uint32_t push[kPushWords];
    const bool search = push_block(*p, tg.width, tg.height, push);
    if (search && gp_two(*p)) {
        if (p->search_failed) return left(st_no_program, "its search does not translate");
        if (!p->search.empty()) {
            Pipe* sp = graphics_pipeline(*p, fx, il, tg.rtv, tg.nrt, tg.dsv, tg.samples, true);
            if (depth_read) sp = read_only_depth_pipe(*p, fx, il, tg, sp, true);
            if (!pipe_ready(*sp)) {
                if (skippable()) return left_pending("its search's pipeline is being made");
                pipe_wait(*sp);
            }
            if (!(pso = sp->pso.get())) return left(st_no_pipeline, "no pipeline");
            st_gp_searching++;
        }
    }

    // the commands
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return left(st_other, "no command list");
    set_heaps(l);
    if (graphics_root_at != flushes) {
        l->SetGraphicsRootSignature(root_graphics.get());
        graphics_root_at = flushes;
    }
    set_pso(l, pso);
    set_topology(l, topology);
    D3D12_VIEWPORT vp[16];
    DrawTargets own;
    bind_targets(l, s, bound_as(tg, unbound, &own), depth, vp, depth_read);
    l->SetGraphicsRoot32BitConstants(0, kPushWords, push, 0);
    {
        dxil_spirv_vertex_runtime_data rt{};
        rt.first_vertex = (uint32_t)base;
        rt.base_instance = (uint32_t)a.base_instance;
        rt.is_indexed_draw = a.indexed;
        rt.draw_id = 0;
        rt.viewport_width = vp[0].Width;
        rt.viewport_height = vp[0].Height;
        uint32_t words[kRuntimeWords]{};
        static_assert(sizeof rt <= sizeof words, "the runtime data in its root constants");
        std::memcpy(words, &rt, sizeof rt);
        l->SetGraphicsRoot32BitConstants(1, kRuntimeWords, words, 0);
    }
    set_tables(l, false, *p, tables);
    for (int j = 0; j < 16; j++)
        if (il.streams >> j & 1) l->IASetVertexBuffers((UINT)j, 1, &vbv[j]);
    if (il.constant) {
        const D3D12_VERTEX_BUFFER_VIEW c{constants_buf->GetGPUVirtualAddress(), 48, 0};
        l->IASetVertexBuffers(kConstantSlot, 1, &c);
    }
    if (markers >= 2) {
        char m[96];
        snprintf(m, sizeof m, "draw: program %llu, key %016llx, %d %s x%d", (unsigned long long)s.prog.serial,
                 (unsigned long long)p->key, a.count, a.indexed ? "indices" : "vertices", a.instances);
        if (dlog)   // (the view ring's slots its stages' tables took, and the sampler heap's in use)
            for (size_t k = 0; k < p->stages.size() && k < 2; k++) {
                char b[160];
                snprintf(b, sizeof b, " stage %d tables: views %llu+%u/%u/%u of %llu, samplers %u+%u of heap %u;",
                         p->stages[k].nvn_stage, (unsigned long long)tables[k].first, tables[k].n[kCbv], tables[k].n[kSrv],
                         tables[k].n[kUav], (unsigned long long)views.size, tables[k].samplers, tables[k].n[kSampler],
                         (unsigned)samplers.heap);
                *dlog += b;
            }
        std::string detail;   // (and its targets, viewport and streams, which draw() logs of a logged draw in its own words)
        if (dlog && markers >= 3) {
            detail = *dlog;
            char b[200];
            for (UINT i = 0; i < tg.nrt; i++)
                if (tg.ct[i]) {
                    snprintf(b, sizeof b, " c%u %#llx DXGI %d %ux%u level %u;", i, (unsigned long long)tg.ct[i]->gpu, (int)tg.rtv[i],
                             tg.ct[i]->d.width, tg.ct[i]->d.height, tg.ct_level[i]);
                    detail += b;
                }
            if (tg.ds) {
                snprintf(b, sizeof b, " ds %#llx DXGI %d %ux%u level %u;", (unsigned long long)tg.ds->gpu, (int)tg.dsv,
                         tg.ds->d.width, tg.ds->d.height, tg.ds_level);
                detail += b;
            }
            snprintf(b, sizeof b, " drawn %ux%u; viewport %g,%g %gx%g; scissor %d,%d %dx%d;", tg.width, tg.height, vp[0].TopLeftX,
                     vp[0].TopLeftY, vp[0].Width, vp[0].Height, s.scissor[0], s.scissor[1], s.scissor[2], s.scissor[3]);
            detail += b;
            if (in_place)
                snprintf(b, sizeof b, " indices %zu (%u bytes, %s); geometry in place, base vertex %lld;", (size_t)index_count,
                         ibv.SizeInBytes, wide ? "32-bit" : "16-bit", (long long)base);
            else
                snprintf(b, sizeof b, " indices %zu (%u bytes, %s); vertices %lld..%lld, base vertex %lld (D3D's %lld);",
                         (size_t)index_count, ibv.SizeInBytes, wide ? "32-bit" : "16-bit", (long long)first_vertex,
                         (long long)last_vertex, (long long)base, (long long)(base - first_vertex));
            detail += b;
            for (int j = 0; j < 16; j++)
                if (il.streams >> j & 1) {
                    snprintf(b, sizeof b, " vb%d %u bytes stride %u;", j, vbv[j].SizeInBytes, vbv[j].StrideInBytes);
                    detail += b;
                }
        }
        diag_mark(m, detail.empty() ? nullptr : &detail);
    }
    // (RX_D3D12_BLOCKS on a draw's program: its counts from before the logged frame's first draw of it to after its last)
    const bool count_blocks = dlog && blocks_buf.get() && p->key == blocks_key();
    if (count_blocks && !blocks_copied) blocks_copy(l, 0);
    draw_bounce.recorded = true;
    if (indexed) {
        l->IASetIndexBuffer(&ibv);
        l->DrawIndexedInstanced((UINT)index_count, (UINT)a.instances, 0, (INT)(base - first_vertex), (UINT)a.base_instance);
    } else {
        l->DrawInstanced((UINT)a.count, (UINT)a.instances, (UINT)(a.first - first_vertex), (UINT)a.base_instance);
    }
    diag_draw_done(l, p->key, !in_place, sysmem_reads - sysmem_before);   // (RX_D3D12_GPU_TIMES=<presents>,draws)
    for (const Stage& st : p->stages)
        if (stage_writes_memory(st)) {
            gpu_writes++;
            break;
        }
    serial_barrier(l);
    if (count_blocks) blocks_copy(l, 1), blocks_copied = true, blocks_number = logged_draws;
    if (tg.once)
        for (int i = 0; i < 8; i++) blocks_back(color[i]);
    drawn_one();
    return true;
}

bool draw(const State& s, const Attachment color[8], const Attachment& depth, const DrawArgs& a) {
    if (!logging_now()) {
        if (markers < 3 || marks_key) return draw_one(s, color, depth, a);   // (3:<key>: draw_one takes that program's text)
        std::string tex;   // (RX_D3D12_MARKERS=3: what the draw log says of it goes in its mark, for a removed device's report)
        dlog = &tex, left_why = nullptr;
        const bool ok = draw_one(s, color, depth, a);
        dlog = nullptr;
        return ok;
    }
    std::string tex;
    dlog = &tex, left_why = nullptr;
    const bool ok = draw_one(s, color, depth, a);
    dlog = nullptr;
    char line[3000];
    // (the outcome first: the host cuts a line at about a kilobyte, and log_long logs a longer one in pieces)
    int n = snprintf(line, sizeof line, "d3d12: draw %d: %s; program %llu, prim %d, %d %s x%d;", logged_draws++,
                     ok ? "drawn" : left_why ? left_why : "left out", (unsigned long long)s.prog.serial, a.prim, a.count,
                     a.indexed ? "indices" : "vertices", a.instances);
    for (int i = 0; i < 8 && n < (int)sizeof line - 200; i++)
        if (color[i].t)
            n += snprintf(line + n, sizeof line - n, " c%d %#llx DXGI %d %ux%u;", i, (unsigned long long)color[i].t->gpu,
                          (int)color[i].format, color[i].t->d.width, color[i].t->d.height);
    if (depth.t)
        n += snprintf(line + n, sizeof line - n, " ds %#llx DXGI %d %ux%u;", (unsigned long long)depth.t->gpu, (int)depth.format,
                      depth.t->d.width, depth.t->d.height);
    uint64_t dsw = 0;
    std::memcpy(&dsw, &s.ds, std::min(sizeof dsw, sizeof s.ds));
    n += snprintf(line + n, sizeof line - n,
                  " viewport %g,%g %gx%g; scissor %d,%d %dx%d; blend %#x (%u %u %u %u), mask %#x; cull %u front %u; depth %llx;",
                  s.viewport[0][0], s.viewport[0][1], s.viewport[0][2], s.viewport[0][3], s.scissor[0], s.scissor[1], s.scissor[2],
                  s.scissor[3], (unsigned)s.color.blend_en, (unsigned)s.blend[0].src_rgb, (unsigned)s.blend[0].dst_rgb,
                  (unsigned)s.blend[0].src_a, (unsigned)s.blend[0].dst_a, s.chmask.mask, (unsigned)s.poly.cull,
                  (unsigned)s.poly.front, (unsigned long long)(dsw & 0xFFFFFF));
    log_long(std::string(line, (size_t)std::clamp(n, 0, (int)sizeof line - 1)) + tex);
    return ok;
}

namespace {
// ---------------------------------------------------------------- the upscale stand-in

// (gpu/vk/vk_draw.cpp upscale_stub and movie_upscale) the game's movie upscaler is a network of compute passes over storage buffer
// feature maps whose matrix multiplies do not translate here (DXIL has no cooperative matrices, and the Vulkan back end's
// expansion of them needs waves of 32); its last pass writes the output image the frame is drawn over, black when it is left
// out. A compute pass that does not run here and writes a storage image larger than the largest colour texture it samples (and
// does not also write) is replaced by a linear upscale of that texture into the image (shaders/movie_upscale.comp): the frame at
// its size, without the network's detail. RX_D3D12_NO_UPSCALE_STUB=1: left out
//
// Two of them, by the output's format: an RGBA8 one (the movie's network) takes a linear upscale (shaders/movie_upscale.comp);
// an R11G11B10F one (the gameplay networks, whose input the pass before them stores as RGB9E5: the square root of the scene's
// colour, their perceptual encoding) takes the Vulkan back end's gameplay stand-in (shaders/taau_upscale.comp: FXAA on the
// input, squared back), without its bound by the last frame (its history image is the output). That one also takes the
// network's full-size pass at Resolution 100 %, whose input is the output's size
struct Stub {
    const char* name;
    const uint32_t* spv;
    size_t words;
    uint32_t uavs;   // (its images: the output, and the gameplay one's history)
    Program p;
    Ref<ID3D12PipelineState> pso;
    bool tried = false;
    bool told = false;
};
Stub stub_movie{"the movie upscale stand-in", MOVIE_UPSCALE_COMP_SPV, sizeof MOVIE_UPSCALE_COMP_SPV / 4, 1};
Stub stub_gameplay{"the gameplay upscale stand-in", TAAU_UPSCALE_COMP_SPV, sizeof TAAU_UPSCALE_COMP_SPV / 4, 2};

const Program* stub_program(Stub& stub) {
    if (stub.tried) return stub.pso ? &stub.p : nullptr;
    stub.tried = true;
    std::string why;
    if (!builtin_program(stub.spv, stub.words, stub.p, why)) {
        logf("d3d12: %s does not translate: %s", stub.name, why.c_str());
        return nullptr;
    }
    const Stage& st = stub.p.stages[0];
    if (st.count[kCbv] || st.count[kSrv] != 1 || st.count[kUav] != stub.uavs || st.count[kSampler] != 1) {
        logf("d3d12: %s's registers are not one texture, %u images and one sampler (%u, %u, %u, %u)", stub.name, stub.uavs,
             st.count[kCbv], st.count[kSrv], st.count[kUav], st.count[kSampler]);
        return nullptr;
    }
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = root_compute.get();
    d.CS = {st.dxil.data(), st.dxil.size()};
    if (!device_ok(dev.dev->CreateComputePipelineState(&d, IID_PPV_ARGS(stub.pso.put())), "CreateComputePipelineState (an upscale "
                                                                                          "stand-in)")) {
        debug_messages();
        return nullptr;
    }
    return &stub.p;
}

/// The gameplay upscale as this frame drew it, for the FPS counter's footer (upscale_route.h; d3d_fps.cpp render_lines)
void upscale_drawn(lsvk::upscale_route::Route route, const nvn_tex& in, const nvn_tex& out) {
    lsvk::upscale_route::Sample r;
    r.route = route;
    r.engine = options_fsr3() ? (int)lsvk::upscaler_rows::FSR3 : (int)lsvk::upscaler_rows::XESS;   // (Route::Engine's)
    r.fxaa = route == lsvk::upscale_route::Route::StandIn;
    r.native_aa = route == lsvk::upscale_route::Route::Engine && temporal_full_scale();
    r.in_w = in.d.width, r.in_h = in.d.height, r.out_w = out.d.width, r.out_h = out.d.height;
    lsvk::upscale_route::publish(r);
}

bool upscale_stub(const State& s) {
    static const bool off = env_on("RX_D3D12_NO_UPSCALE_STUB");
    temporal_follow();   // (the Upscaler row, as it is now: XeSS on or off from this pass on)
    if (off && !temporal_on) return false;   // (XeSS draws without the stand-in: below)
    uint32_t nown = 0, nsep = 0, nimg_slots = 0;   // (the program's own slots: later ones hold other passes' bindings)
    cs_slot_counts(s, &nown, &nimg_slots, &nsep);
    nown = std::min(nown, 32u), nsep = std::min(nsep, 128u), nimg_slots = std::min(nimg_slots, 32u);
    const uint32_t ntex_slots = nown + nsep;
    const auto tex_slot = [&](uint32_t i) { return i < nown ? s.tex[5][i] : s.sep_tex[5][i - nown]; };
    struct Bound {
        nvn_tex t{};
        nvn_view v{};
        bool has_view = false;
        uint64_t area = 0;
    } in, out;
    uint64_t img_gpu[32]{}, tex_gpu[160]{};
    int nimg = 0, ntex = 0;
    std::string seen;   // (what it binds, for the line that says why it was not stood in for)
    const auto decline = [&](const char* why) {
        static std::unordered_set<uint64_t> told;   // (once a program)
        if (told.size() < 64 && told.insert(s.prog.serial).second)
            logf("d3d12: program %llu (does not translate) is not stood in for: %s (%u texture and %u image slots;%s)",
                 (unsigned long long)s.prog.serial, why, ntex_slots, nimg_slots, seen.c_str());
        return false;
    };
    for (uint32_t i = 0; i < ntex_slots; i++) {   // (what the pass samples: an image it also samples is an input, not the output)
        Bound b;
        if (tex_slot(i) && texture_of((int)(tex_slot(i) & 0xFFFFF), &b.t, &b.v, &b.has_view)) {
            tex_gpu[ntex++] = b.t.gpu;
            char x[96];
            snprintf(x, sizeof x, " tex %#llx %ux%ux%u fmt %#x;", (unsigned long long)b.t.gpu, b.t.d.width, b.t.d.height, b.t.d.depth,
                     (unsigned)b.t.d.format);
            seen += x;
        }
    }
    for (uint32_t i = 0; i < nimg_slots; i++) {
        Bound b;
        if (!s.img[5][i] || !texture_of((int)(s.img[5][i] & 0xFFFFF), &b.t, &b.v, &b.has_view)) continue;
        img_gpu[nimg++] = b.t.gpu;
        char x[96];
        snprintf(x, sizeof x, " img %#llx %ux%ux%u fmt %#x;", (unsigned long long)b.t.gpu, b.t.d.width, b.t.d.height, b.t.d.depth,
                 (unsigned)b.t.d.format);
        seen += x;
        if (std::find(tex_gpu, tex_gpu + ntex, b.t.gpu) != tex_gpu + ntex) continue;
        b.area = (uint64_t)b.t.d.width * b.t.d.height;
        if (b.t.d.depth <= 1 && b.area > out.area) out = b;
    }
    if (!out.area) return decline("no image it writes and does not sample");
    for (uint32_t i = 0; i < ntex_slots; i++) {
        Bound b;
        if (!tex_slot(i) || !texture_of((int)(tex_slot(i) & 0xFFFFF), &b.t, &b.v, &b.has_view)) continue;
        if (b.t.d.depth > 1 || b.t.d.target != out.t.d.target) continue;
        if (std::find(img_gpu, img_gpu + nimg, b.t.gpu) != img_gpu + nimg) continue;   // (the network's own buffers)
        b.area = (uint64_t)b.t.d.width * b.t.d.height;
        if (b.area > in.area) in = b;
    }
    // (an output no larger than its input is no upscale, except the gameplay network's: at Resolution 100 % its full-size pass
    // reads the 3D (RGB9E5) at the output's own size and writes the picture (R11G11B10F). Turned away, nothing wrote the
    // picture: the 3D was black under the HUD at 100 %, and only there. The Vulkan back end's takes it by the network's key,
    // gpu/vk/vk_draw.cpp gameplay_network; this one by its formats)
    const bool gameplay = out.t.d.format == NVN_FORMAT_R11G11B10F;
    const bool full_size = gameplay && in.t.d.format == NVN_FORMAT_RGB9E5F;
    if (!in.area || out.area < in.area || (out.area == in.area && !full_size))
        return decline("no smaller colour texture it samples");
    // (the gameplay upscale drawn by Intel XeSS when it is asked for and has this frame's scene: d3d_temporal.cpp. Else, or when
    // it cannot this frame, the stand-in)
    if (gameplay && temporal_on &&
        temporal_upscale(s.prog.serial, in.t, in.has_view ? &in.v : nullptr, out.t, out.has_view ? &out.v : nullptr)) {
        upscale_drawn(lsvk::upscale_route::Route::Engine, in.t, out.t);
        return true;
    }
    if (off) return false;
    Stub& stub = gameplay ? stub_gameplay : stub_movie;
    const Program* p = stub_program(stub);
    if (!p) return false;
    Tables t;
    const bool taken = take_all([&] {
        t = Tables{};
        t.n[kSrv] = t.n[kSampler] = 1;
        t.n[kUav] = stub.uavs;
        t.first = views.alloc(1 + stub.uavs, 1);
        if (t.first == kNone) return false;
        if (!texture_srv(&in.t, in.has_view ? &in.v : nullptr, D3D12_SRV_DIMENSION_TEXTURE2D, view_at(t.first))) return false;
        // (the movie's rgba8 image: the output's of the RGBA8 family, sRGB written as UNORM; the gameplay one's r11f_g11f_b10f)
        ImageUse u;
        u.as = gameplay ? DXGI_FORMAT_R11G11B10_FLOAT : DXGI_FORMAT_R8G8B8A8_UNORM;
        u.written = true;
        for (uint32_t k = 0; k < stub.uavs; k++)   // (the gameplay one's history: the output itself, stored the same)
            if (!texture_uav(&out.t, out.has_view ? &out.v : nullptr, u, view_at(t.first + 1 + k))) return false;
        D3D12_SAMPLER_DESC sd = default_sampler();
        sd.AddressU = sd.AddressV = sd.AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        sd.MaxLOD = 0.25f;
        t.samplers = sampler_table(&sd, 1);
        return true;
    });
    if (!taken) return decline("its views: the texture or the image was refused");
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    diag_dispatch("the upscale stand-in for program", s.prog.serial);
    set_heaps(l);
    if (compute_root_at != flushes) {
        l->SetComputeRootSignature(root_compute.get());
        compute_root_at = flushes;
    }
    set_pso(l, stub.pso.get());
    const uint32_t w = std::max(1u, out.t.d.width), h = std::max(1u, out.t.d.height);
    // (pc.size; the gameplay one's pc.valid: FXAA, no history; at the Upscaler row's Off none, a plain linear stretch, as the
    // Vulkan back end's temporal_off draws it)
    const bool stretch = gameplay && temporal_stretch();
    uint32_t push[kPushWords]{w, h, gameplay && !stretch ? 2u : 0u};
    l->SetComputeRoot32BitConstants(0, kPushWords, push, 0);
    if (gameplay) {   // (the row's choice between the two, as it changes)
        static int drawn_as = -1;
        if (drawn_as != (stretch ? 1 : 0)) {
            if (drawn_as >= 0 || stretch)
                logf("d3d12: the gameplay upscale: %s from now on (the Upscaler row)",
                     stretch ? "a plain linear stretch (Off)" : "the stand-in's edge smoothing (the game's own)");
            drawn_as = stretch ? 1 : 0;
        }
        upscale_drawn(stretch ? lsvk::upscale_route::Route::Stretch : lsvk::upscale_route::Route::StandIn, in.t, out.t);
    }
    const uint32_t gx = (w + 7) / 8, gy = (h + 7) / 8;
    {
        dxil_spirv_compute_runtime_data rt{};
        rt.group_count_x = gx, rt.group_count_y = gy, rt.group_count_z = 1;
        uint32_t words[kRuntimeWords]{};
        std::memcpy(words, &rt, sizeof rt);
        l->SetComputeRoot32BitConstants(1, kRuntimeWords, words, 0);
    }
    set_tables(l, true, *p, &t);
    l->Dispatch(gx, gy, 1);
    D3D12_RESOURCE_BARRIER b{};   // (its stores before what reads the image next)
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    l->ResourceBarrier(1, &b);
    if (!stub.told) {
        stub.told = true;
        logf("d3d12: a compute pass that does not run here (program %llu, an upscale network) is %s: %ux%u to %ux%u",
             (unsigned long long)s.prog.serial, stub.name, in.t.d.width, in.t.d.height, w, h);
    }
    return true;
}
}  // namespace

// ---------------------------------------------------------------- the back end's own compute passes (d3d_internal.h)

struct BuiltinPass {
    std::string name;
    Program p;
    Ref<ID3D12PipelineState> pso;
    uint32_t srvs = 0, uavs = 0, cbvs = 0, samplers = 0;
};

BuiltinPass* builtin_pass(const char* name, const uint32_t* spv, size_t words, uint32_t srvs, uint32_t uavs, uint32_t cbvs, int samplers) {
    static std::unordered_map<const uint32_t*, std::unique_ptr<BuiltinPass>> made;   // (by its SPIR-V: once a shader)
    if (const auto it = made.find(spv); it != made.end()) return it->second->pso ? it->second.get() : nullptr;
    std::unique_ptr<BuiltinPass>& b = made[spv];
    b = std::make_unique<BuiltinPass>();
    b->name = name, b->srvs = srvs, b->uavs = uavs, b->cbvs = cbvs, b->samplers = samplers < 0 ? srvs : (uint32_t)samplers;
    std::string why;
    if (!builtin_program(spv, words, b->p, why)) {
        logf("d3d12: %s does not translate: %s", name, why.c_str());
        return nullptr;
    }
    const Stage& st = b->p.stages[0];
    // (a sampled texture's sampler takes the texture's register: as many samplers as textures)
    if (st.count[kCbv] != cbvs || st.count[kSrv] != srvs || st.count[kUav] != uavs || st.count[kSampler] != b->samplers) {
        logf("d3d12: %s's registers are not %u textures, %u images, %u constant buffers and %u samplers (constant buffers %u, "
             "textures %u, images %u, samplers %u)", name, srvs, uavs, cbvs, b->samplers, st.count[kCbv],
             st.count[kSrv], st.count[kUav], st.count[kSampler]);
        return nullptr;
    }
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = root_compute.get();
    d.CS = {st.dxil.data(), st.dxil.size()};
    if (!device_ok(dev.dev->CreateComputePipelineState(&d, IID_PPV_ARGS(b->pso.put())), "CreateComputePipelineState (a pass of "
                                                                                         "the back end's own)")) {
        debug_messages();
        return nullptr;
    }
    return b.get();
}

bool builtin_dispatch(BuiltinPass* b, const std::function<bool(const D3D12_CPU_DESCRIPTOR_HANDLE* at)>& fill,
                      const D3D12_SAMPLER_DESC* samplers, const void* push, uint32_t push_bytes, uint32_t gx, uint32_t gy,
                      const BuiltinConstants* constants) {
    if (!b || !b->pso || push_bytes > kPushWords * 4 || b->srvs + b->uavs > 16 || !gx || !gy || (b->cbvs && !constants)) return false;
    if (!setup()) return false;
    Tables t;
    const uint32_t n = b->srvs + b->uavs;
    const bool taken = take_all([&] {
        t = Tables{};
        t.n[kCbv] = b->cbvs;
        t.n[kSrv] = b->srvs;
        t.n[kUav] = b->uavs;
        t.n[kSampler] = b->samplers;
        t.first = views.alloc(b->cbvs + n, 1);
        if (t.first == kNone) return false;
        for (uint32_t k = 0; k < b->cbvs; k++) {
            ID3D12Resource* buffer = nullptr;
            uint64_t offset = 0;
            const uint32_t size = (constants[k].bytes + 255) & ~255u;
            uint8_t* p = ring_upload(size, 256, &buffer, &offset);
            if (!p) return false;
            std::memcpy(p, constants[k].data, constants[k].bytes);
            cbv_at(buffer->GetGPUVirtualAddress() + offset, size, view_at(t.first + k));
        }
        D3D12_CPU_DESCRIPTOR_HANDLE at[16];
        for (uint32_t k = 0; k < n; k++) at[k] = view_at(t.first + b->cbvs + k);
        if (!fill(at)) return false;
        if (b->samplers) t.samplers = sampler_table(samplers, b->samplers);
        return true;
    });
    if (!taken) return false;
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    set_heaps(l);
    if (compute_root_at != flushes) {
        l->SetComputeRootSignature(root_compute.get());
        compute_root_at = flushes;
    }
    set_pso(l, b->pso.get());
    uint32_t words[kPushWords]{};
    if (push_bytes) std::memcpy(words, push, push_bytes);
    l->SetComputeRoot32BitConstants(0, kPushWords, words, 0);
    {
        dxil_spirv_compute_runtime_data rt{};
        rt.group_count_x = gx, rt.group_count_y = gy, rt.group_count_z = 1;
        uint32_t rw[kRuntimeWords]{};
        std::memcpy(rw, &rt, sizeof rt);
        l->SetComputeRoot32BitConstants(1, kRuntimeWords, rw, 0);
    }
    set_tables(l, true, b->p, &t);
    l->Dispatch(gx, gy, 1);
    D3D12_RESOURCE_BARRIER u{};   // (its stores before what reads them next)
    u.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    l->ResourceBarrier(1, &u);
    return true;
}

// ---------------------------------------------------------------- ASTC decoded on the GPU

namespace {
/// The Vulkan back end's ASTC decoder (Eden's, gpu/vk/host_shaders/astc_decoder.comp), translated once (builtin_program): it
/// reads a level's blocks as the Switch 2 lays them out (block-linear, its GOBs) from a raw UAV (u0), and writes their RGBA8
/// texels through a 2D array UAV of the level (u1): a block an invocation, 8 x 8 blocks a group, a layer a z
struct AstcDecoder {
    Program p;
    Ref<ID3D12PipelineState> pso;
    Ref<ID3D12Resource> in;   // (kAstcRunBytes of VRAM: a run's blocks, copied from the upload ring, which takes no UAV)
    JobRef making;            // (astc_gpu_make's: the others are read once it is done)
} astc;

/// SPIR-V without its NonWritable decorations: Mesa makes a read-only storage buffer an SRV, and the back end's programs
/// take every storage buffer as a UAV (rebind). The decoder's blocks are a readonly buffer in its GLSL
std::vector<uint32_t> without_non_writable(const uint32_t* spirv, size_t words) {
    enum : uint32_t { OpDecorate = 71, OpMemberDecorate = 72, NonWritable = 24 };
    if (words < 5) return {};
    std::vector<uint32_t> w(spirv, spirv + 5);
    for (size_t i = 5; i < words;) {
        const uint32_t n = spirv[i] >> 16, op = spirv[i] & 0xFFFF;
        if (!n || i + n > words) return {};
        const bool drop = (op == OpDecorate && n >= 3 && spirv[i + 2] == NonWritable) ||
                          (op == OpMemberDecorate && n >= 4 && spirv[i + 3] == NonWritable);
        if (!drop) w.insert(w.end(), spirv + i, spirv + i + n);
        i += n;
    }
    return w;
}
}  // namespace

namespace {
/// (a worker's, or the thread that waits for it) The decoder translated, its pipeline and buffer made. false: none
bool astc_gpu_make() {
    if (env_on("RX_D3D12_ASTC_CPU")) {
        logf("d3d12: RX_D3D12_ASTC_CPU: ASTC textures are decoded on the CPU");
        return false;
    }
    std::string why;
    const std::vector<uint32_t> spirv = without_non_writable(ASTC_DECODER_NO_TABLES_COMP_SPV, sizeof ASTC_DECODER_NO_TABLES_COMP_SPV / 4);
    if (!builtin_program(spirv.data(), spirv.size(), astc.p, why)) {
        logf("d3d12: the GPU's ASTC decoder does not translate (%s): ASTC textures are decoded on the CPU", why.c_str());
        return false;
    }
    const Stage& st = astc.p.stages[0];
    if (st.count[kCbv] || st.count[kSrv] || st.count[kUav] != 2 || st.count[kSampler]) {
        logf("d3d12: the GPU's ASTC decoder's registers are not two UAVs (%u, %u, %u, %u): ASTC textures are decoded on the "
             "CPU", st.count[kCbv], st.count[kSrv], st.count[kUav], st.count[kSampler]);
        return false;
    }
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = kAstcRunBytes;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    rd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    if (!device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                    IID_PPV_ARGS(astc.in.put())),
                   "CreateCommittedResource (the ASTC decoder's blocks)"))
        return false;
    name_object(astc.in.get(), "the ASTC decoder's blocks");
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = root_compute.get();
    d.CS = {st.dxil.data(), st.dxil.size()};
    if (!device_ok(dev.dev->CreateComputePipelineState(&d, IID_PPV_ARGS(astc.pso.put())),
                   "CreateComputePipelineState (the ASTC decoder)")) {
        debug_messages();
        astc.pso.reset();
        return false;
    }
    logf("d3d12: ASTC textures are decoded on the GPU (the Vulkan back end's decoder; RX_D3D12_ASTC_CPU=1: on the CPU)");
    return true;
}
}  // namespace

// doc: docs/d3d12.md#83-astc-on-the-gpu
bool astc_gpu_ready() {
    if (!setup()) return false;
    astc_ahead();   // (setup's end did)
    job_wait(astc.making);
    return astc.pso.get() != nullptr;
}

bool astc_decode(ID3D12Resource* res, ID3D12Resource* buf, uint64_t offset, uint64_t bytes, uint32_t layer0, uint32_t layers,
                 const std::vector<AstcLevel>& levels) {
    if (!astc_gpu_ready() || !bytes || bytes > kAstcRunBytes || !layers) return false;
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    diag_aside("the ASTC decoder");
    buffer_use(l, astc.in.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    l->CopyBufferRegion(astc.in.get(), 0, buf, offset, bytes), list_copied();
    bool ok = true;
    for (const AstcLevel& a : levels) {
        if (a.offset >= bytes || (a.offset & 15) || !a.groups[0] || !a.groups[1]) continue;
        Tables t;
        t.n[kUav] = 2;
        t.first = views.alloc(2, 1);
        if (t.first == kNone) {
            ok = false;
            break;
        }
        D3D12_UNORDERED_ACCESS_VIEW_DESC u{};   // (u0: the level's blocks, from its first layer's)
        u.Format = DXGI_FORMAT_R32_TYPELESS;
        u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
        u.Buffer.FirstElement = a.offset / 4;
        u.Buffer.NumElements = (UINT)((bytes - a.offset) / 4);
        u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
        view_uav(astc.in.get(), nullptr, &u, view_at(t.first));
        // (u1: the level of the run's layers, its texels as bytes: the decoder's rgba8ui image (#2314), an UINT view of the
        // R8G8B8A8_TYPELESS texture, an sRGB one's too)
        D3D12_UNORDERED_ACCESS_VIEW_DESC o{};
        o.Format = DXGI_FORMAT_R8G8B8A8_UINT;
        o.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY;
        o.Texture2DArray.MipSlice = a.level;
        o.Texture2DArray.FirstArraySlice = layer0;
        o.Texture2DArray.ArraySize = layers;
        view_uav(res, nullptr, &o, view_at(t.first + 1));
        l = cmd();   // (the views' take may have sent the open list: the copy went with it)
        if (!l) {
            ok = false;
            break;
        }
        buffer_use(l, astc.in.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        set_heaps(l);
        if (compute_root_at != flushes) {
            l->SetComputeRootSignature(root_compute.get());
            compute_root_at = flushes;
        }
        set_pso(l, astc.pso.get());
        uint32_t push[kPushWords]{};
        std::memcpy(push, a.push, sizeof a.push);
        l->SetComputeRoot32BitConstants(0, kPushWords, push, 0);
        dxil_spirv_compute_runtime_data rt{};
        rt.group_count_x = a.groups[0], rt.group_count_y = a.groups[1], rt.group_count_z = layers;
        uint32_t words[kRuntimeWords]{};
        std::memcpy(words, &rt, sizeof rt);
        l->SetComputeRoot32BitConstants(1, kRuntimeWords, words, 0);
        set_tables(l, true, astc.p, &t);
        l->Dispatch(a.groups[0], a.groups[1], layers);
    }
    diag_aside_end();
    return ok;
}

// doc: docs/d3d12.md#83-astc-on-the-gpu
// ASTC kept as BC3 (the Vulkan back end's texel route, gpu/vk/vk_texture.cpp bc3t_ready): the decoder built with ASTC_TO_TEXELS
// writes a level's texels into a buffer, one word each, and the Vulkan back end's BC3 encoder (bc3_from_texels.comp, built with
// OUT_PITCH) encodes them into another, its rows of blocks and its layers at the pitches a copy into a texture reads, which is
// copied into the BC3 texture a layer at a time. 8 bits a texel where RGBA8 takes 32
namespace {
/// A UAV barrier on everything (as the mesh draws' uav_barrier, counted the same)
void bc_uav_barrier(ID3D12GraphicsCommandList* l) {
    count_barriers(kBarrierUav, 1);
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    l->ResourceBarrier(1, &b);
}

struct AstcBc {
    Program dec, enc;
    Ref<ID3D12PipelineState> dec_pso, enc_pso;
    Ref<ID3D12Resource> texels, out;   // (kBcTexelBytes and kBcOutBytes of VRAM)
    JobRef dec_making, enc_making;     // (dec's and enc's: read once each is done)
    bool tried = false;
} astc_bc;
constexpr uint64_t kBcTexelBytes = 64ull << 20;   // (a word a texel: four layers of a 2048 x 2048 level)
constexpr uint64_t kBcOutBytes = 24ull << 20;     // (the blocks of the texels' 64 MB, and the pitches' padding)

bool astc_bc_buffer(uint64_t bytes, Ref<ID3D12Resource>& r, const char* name) {
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = bytes;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    rd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    if (!device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                    IID_PPV_ARGS(r.put())),
                   "CreateCommittedResource (ASTC as BC3)"))
        return false;
    name_object(r.get(), "%s", name);
    return true;
}

bool astc_bc_pass(const uint32_t* spv, size_t words, Program& p, Ref<ID3D12PipelineState>& pso, const char* name) {
    std::string why;
    const std::vector<uint32_t> spirv = without_non_writable(spv, words);
    if (!builtin_program(spirv.data(), spirv.size(), p, why)) {
        logf("d3d12: %s does not translate (%s): ASTC textures stay RGBA8", name, why.c_str());
        return false;
    }
    const Stage& st = p.stages[0];
    if (st.count[kCbv] || st.count[kSrv] || st.count[kUav] != 2 || st.count[kSampler]) {
        logf("d3d12: %s's registers are not two UAVs: ASTC textures stay RGBA8", name);
        return false;
    }
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = root_compute.get();
    d.CS = {st.dxil.data(), st.dxil.size()};
    if (!device_ok(dev.dev->CreateComputePipelineState(&d, IID_PPV_ARGS(pso.put())), "CreateComputePipelineState (ASTC as BC3)")) {
        debug_messages();
        pso.reset();
        return false;
    }
    return true;
}

/// Two raw UAVs at t.first: a's from a_first words, b's whole
void astc_bc_views(const Tables& t, ID3D12Resource* a, uint64_t a_first, uint64_t a_words, ID3D12Resource* b, uint64_t b_words) {
    D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
    u.Format = DXGI_FORMAT_R32_TYPELESS;
    u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
    u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
    u.Buffer.FirstElement = a_first, u.Buffer.NumElements = (UINT)a_words;
    view_uav(a, nullptr, &u, view_at(t.first));
    u.Buffer.FirstElement = 0, u.Buffer.NumElements = (UINT)b_words;
    view_uav(b, nullptr, &u, view_at(t.first + 1));
}

void astc_bc_dispatch(ID3D12GraphicsCommandList* l, const Program& p, ID3D12PipelineState* pso, const Tables& t,
                      const uint32_t* push, uint32_t words, uint32_t x, uint32_t y, uint32_t z) {
    set_heaps(l);
    if (compute_root_at != flushes) {
        l->SetComputeRootSignature(root_compute.get());
        compute_root_at = flushes;
    }
    set_pso(l, pso);
    uint32_t all[kPushWords]{};
    std::memcpy(all, push, std::min<uint32_t>(words, kPushWords) * 4);
    l->SetComputeRoot32BitConstants(0, kPushWords, all, 0);
    dxil_spirv_compute_runtime_data rt{};
    rt.group_count_x = x, rt.group_count_y = y, rt.group_count_z = z;
    uint32_t rw[kRuntimeWords]{};
    std::memcpy(rw, &rt, sizeof rt);
    l->SetComputeRoot32BitConstants(1, kRuntimeWords, rw, 0);
    set_tables(l, true, p, &t);
    l->Dispatch(x, y, z);
}
}  // namespace

bool astc_bc_layout(uint32_t row_pitch, uint32_t block_rows, uint32_t* pitch, uint32_t* layer) {
    if (!row_pitch || (row_pitch % D3D12_TEXTURE_DATA_PITCH_ALIGNMENT) || !block_rows) return false;
    *pitch = row_pitch / 16;   // (blocks: 16 bytes each)
    const uint64_t per = (uint64_t)*pitch * block_rows, align = D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT / 16;
    const uint64_t l = (per + align - 1) / align * align;
    if (l > 0xFFFFFFFFull) return false;
    *layer = (uint32_t)l;
    return true;
}

namespace {
/// RX_D3D12_ASTC_BC=0
bool astc_bc_off() {
    const char* e = getenv("RX_D3D12_ASTC_BC");
    return e && *e == '0';
}
}  // namespace

void astc_ahead() {
    if (astc.making) return;
    astc.making = job_push([] { (void)astc_gpu_make(); });
    if (env_on("RX_D3D12_ASTC_CPU") || astc_bc_off()) return;
    astc_bc.dec_making = job_push([] {
        (void)astc_bc_pass(ASTC_TEXELS_NO_TABLES_COMP_SPV, sizeof ASTC_TEXELS_NO_TABLES_COMP_SPV / 4, astc_bc.dec, astc_bc.dec_pso,
                           "the ASTC decoder to texels");
    });
    astc_bc.enc_making = job_push([] {
        (void)astc_bc_pass(BC3_TEXELS_PITCHED_COMP_SPV, sizeof BC3_TEXELS_PITCHED_COMP_SPV / 4, astc_bc.enc, astc_bc.enc_pso,
                           "the BC3 encoder");
    });
}

bool astc_bc_ready() {
    if (astc_bc.tried) return astc_bc.enc_pso.get() != nullptr;
    astc_bc.tried = true;
    if (astc_bc_off()) {
        logf("d3d12: RX_D3D12_ASTC_BC=0: ASTC textures stay RGBA8");
        return false;
    }
    if (!astc_gpu_ready()) return false;
    job_wait(astc_bc.dec_making), job_wait(astc_bc.enc_making);
    if (!astc_bc.dec_pso || !astc_bc.enc_pso ||
        !astc_bc_buffer(kBcTexelBytes, astc_bc.texels, "ASTC as BC3: the texels") ||
        !astc_bc_buffer(kBcOutBytes, astc_bc.out, "ASTC as BC3: the blocks")) {
        astc_bc.enc_pso.reset();
        return false;
    }
    logf("d3d12: large ASTC textures can be kept as BC3 (the Vulkan back end's decoder and encoder, %llu MB of VRAM for them; "
         "RX_D3D12_ASTC_BC=0: RGBA8)", (unsigned long long)((kBcTexelBytes + kBcOutBytes) >> 20));
    return true;
}

bool astc_decode_bc(ID3D12Resource* res, ID3D12Resource* buf, uint64_t offset, uint64_t bytes, uint32_t layer0, uint32_t layers,
                    const std::vector<AstcLevel>& levels, bool bc5) {
    if (!astc_bc_ready() || !bytes || bytes > kAstcRunBytes || !layers) return false;
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    diag_aside("ASTC as BC3: the copies");
    const auto part = [](const char* what) { diag_aside_end(), diag_aside(what); };   // (the GPU times, split)
    buffer_use(l, astc.in.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    l->CopyBufferRegion(astc.in.get(), 0, buf, offset, bytes), list_copied();
    const D3D12_RESOURCE_DESC rd = desc_of(res);
    bool ok = true;
    for (const AstcLevel& a : levels) {
        if (a.offset >= bytes || (a.offset & 15) || !a.groups[0] || !a.groups[1] || !a.w || !a.h) continue;
        // (where the copy wants the level's blocks: GetCopyableFootprints' row pitch, and its rows of blocks)
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT fp{};
        UINT rows = 0;
        UINT64 row_size = 0, sub_bytes = 0;
        dev.dev->GetCopyableFootprints(&rd, a.level + layer0 * rd.MipLevels, 1, 0, &fp, &rows, &row_size, &sub_bytes);
        uint32_t pitch = 0, per_layer = 0;
        if (!astc_bc_layout(fp.Footprint.RowPitch, rows, &pitch, &per_layer)) {
            ok = false;
            break;
        }
        const uint64_t texels = (uint64_t)a.w * a.h;
        const uint32_t batch = (uint32_t)std::min<uint64_t>({layers, kBcTexelBytes / 4 / texels, kBcOutBytes / 16 / per_layer});
        if (!batch) {
            ok = false;
            break;
        }
        const uint64_t stride = a.push[2];   // (the bytes from a layer to the next, as the decoder reads them)
        for (uint32_t j = 0; j < layers && ok; j += batch) {
            const uint32_t n = std::min(batch, layers - j);
            const uint64_t from = a.offset + j * stride;
            if (from >= bytes) break;
            Tables td, te;
            td.n[kUav] = te.n[kUav] = 2;
            td.first = views.alloc(2, 1);
            te.first = td.first == kNone ? kNone : views.alloc(2, 1);
            if (td.first == kNone || te.first == kNone) {
                ok = false;
                break;
            }
            astc_bc_views(td, astc.in.get(), from / 4, (bytes - from) / 4, astc_bc.texels.get(), kBcTexelBytes / 4);
            astc_bc_views(te, astc_bc.texels.get(), 0, kBcTexelBytes / 4, astc_bc.out.get(), kBcOutBytes / 4);
            l = cmd();   // (the views' take may have sent the open list: the copy went with it)
            if (!l) {
                ok = false;
                break;
            }
            buffer_use(l, astc.in.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            buffer_use(l, astc_bc.texels.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            buffer_use(l, astc_bc.out.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            bc_uav_barrier(l);   // (the last batch's encoder read the texels this decode writes)
            uint32_t dp[14];   // (the decoder's eleven words, then the texel buffer's level: its size, its first word)
            std::memcpy(dp, a.push, sizeof a.push);
            dp[11] = a.w, dp[12] = a.h, dp[13] = 0;
            part("ASTC as BC3: the decode");
            astc_bc_dispatch(l, astc_bc.dec, astc_bc.dec_pso.get(), td, dp, 14, a.groups[0], a.groups[1], n);
            bc_uav_barrier(l);
            part("ASTC as BC3: the encode");
            const uint32_t columns = (a.w + 3) / 4, block_rows = (a.h + 3) / 4;
            // (bc3_from_texels.comp's: in_offset, width, height, out_offset, mode (0: BC3, 2: BC5), then OUT_PITCH's two)
            const uint32_t ep[7] = {0, a.w, a.h, 0, bc5 ? 2u : 0u, pitch, per_layer};
            astc_bc_dispatch(l, astc_bc.enc, astc_bc.enc_pso.get(), te, ep, 7, (columns + 7) / 8, (block_rows + 7) / 8, n);
            part("ASTC as BC3: the copies");
            buffer_use(l, astc_bc.out.get(), D3D12_RESOURCE_STATE_COPY_SOURCE);
            for (uint32_t k = 0; k < n; k++) {
                D3D12_TEXTURE_COPY_LOCATION dst{}, src{};
                dst.pResource = res;
                dst.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
                dst.SubresourceIndex = a.level + (layer0 + j + k) * rd.MipLevels;
                src.pResource = astc_bc.out.get();
                src.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
                src.PlacedFootprint = fp;
                src.PlacedFootprint.Offset = (uint64_t)k * per_layer * 16;
                l->CopyTextureRegion(&dst, 0, 0, 0, &src, nullptr);
            }
            list_copied();
        }
    }
    diag_aside_end();
    return ok;
}

// The bounce's homes go back to their pools as far as the views changed them. Beside the homes' buffer a shadow of it holds each
// home as its pool has it (what was copied in, and what went back), and a home a view wrote is compared with its shadow on the
// GPU as it goes back (back_diff.comp): each word where they differ is written to the pool and to the shadow, the
// others are left as the pool has them. In Zora's River the homes went back whole, 68 MB a frame over PCIe, 7 ms of the GPU's
// 31.5 a frame, and the views had changed 1.4 MB of it, in 2.8 MB of blocks. The three buffers are root
// UAVs, in a root signature of their own: through a table's views the B580 writes the pool's words one after the other however
// the shader spreads them (docs/d3d12.md section 5.1). They take no view either, whose take from the view ring may send the open
// list, and live_back runs as it is sent
namespace {
struct BackDiff {
    Program p;
    Ref<ID3D12PipelineState> pso;
    Ref<ID3D12RootSignature> root;   // (back_diff_root)
    bool tried = false;
} homes_diff;

/// The comparison's root signature: the push block and Mesa's runtime data, as every one of the back end's, then the shader's
/// four buffers as root UAVs (u0 the home, u1 its shadow, u2 the pool's range, u3 its mirror's)
ID3D12RootSignature* back_diff_root() {
    D3D12_ROOT_PARAMETER1 params[6]{};
    for (UINT i = 0; i < 2; i++) {
        params[i].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
        params[i].Constants.RegisterSpace = i ? kRuntimeSpace : kPushSpace;
        params[i].Constants.Num32BitValues = i ? kRuntimeWords : kPushWords;
    }
    for (UINT i = 0; i < 4; i++) {
        params[2 + i].ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV;
        params[2 + i].Descriptor.ShaderRegister = i;
        params[2 + i].Descriptor.RegisterSpace = kClassSpace[kUav];
        params[2 + i].Descriptor.Flags = D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE;
    }
    D3D12_VERSIONED_ROOT_SIGNATURE_DESC d{};
    d.Version = D3D_ROOT_SIGNATURE_VERSION_1_1;
    d.Desc_1_1.NumParameters = 6;
    d.Desc_1_1.pParameters = params;
    Ref<ID3DBlob> blob, err;
    if (FAILED(D3D12SerializeVersionedRootSignature(&d, blob.put(), err.put()))) {
        logf("d3d12: the homes' comparison's root signature does not serialize: %s",
             err ? (const char*)err->GetBufferPointer() : "?");
        return nullptr;
    }
    ID3D12RootSignature* rs = nullptr;
    if (!device_ok(dev.dev->CreateRootSignature(0, blob->GetBufferPointer(), blob->GetBufferSize(), IID_PPV_ARGS(&rs)),
                   "CreateRootSignature (the homes' comparison)"))
        return nullptr;
    name_object(rs, "the homes' comparison's root signature");
    return rs;
}

// doc: docs/d3d12.md#51-the-way-back
bool back_diff_ready() {
    if (homes_diff.tried) return homes_diff.pso.get() != nullptr;
    homes_diff.tried = true;
    if (!home_buf) return false;
    std::string why;
    const std::vector<uint32_t> spirv = without_non_writable(BACK_DIFF_COMP_SPV, sizeof BACK_DIFF_COMP_SPV / 4);
    if (!builtin_program(spirv.data(), spirv.size(), homes_diff.p, why)) {
        logf("d3d12: the homes' comparison does not translate (%s): they go back to their pools whole", why.c_str());
        return false;
    }
    const Stage& st = homes_diff.p.stages[0];
    if (st.count[kCbv] || st.count[kSrv] || st.count[kUav] != 4 || st.count[kSampler]) {
        logf("d3d12: the homes' comparison's registers are not four UAVs (%u, %u, %u, %u): they go back to their pools whole",
             st.count[kCbv], st.count[kSrv], st.count[kUav], st.count[kSampler]);
        return false;
    }
    homes_diff.root.p = back_diff_root();
    if (!homes_diff.root) return false;
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = homes_diff.root.get();
    d.CS = {st.dxil.data(), st.dxil.size()};
    if (!device_ok(dev.dev->CreateComputePipelineState(&d, IID_PPV_ARGS(homes_diff.pso.put())),
                   "CreateComputePipelineState (the homes' comparison)")) {
        debug_messages();
        homes_diff.pso.reset();
        return false;
    }
    D3D12_HEAP_PROPERTIES dp{};
    dp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = homes.heap.size;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    rd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    if (!rd.Width || FAILED(dev.dev->CreateCommittedResource(&dp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                             IID_PPV_ARGS(shadow_buf.put())))) {
        logf("d3d12: no VRAM for the homes' shadows (%llu MB): they go back to their pools whole",
             (unsigned long long)(rd.Width >> 20));
        homes_diff.pso.reset();
        return false;
    }
    name_object(shadow_buf.get(), "the homes' shadows");
    logf("d3d12: the bounce's homes go back to their pools as far as the views changed them: compared on the GPU with their "
         "shadows (%llu MB of VRAM), word by word", (unsigned long long)(rd.Width >> 20));
    return true;
}

/// A range of the comparison's pass: [at, at + n) of the homes' buffer, against the same bytes of the shadows
struct DiffPart {
    ID3D12Resource* pool;
    uint64_t pool_off, at, n;
    ID3D12Resource* mirror;   // (the pool's, or null: the shader stores nothing there)
    uint32_t how;             // (back_diff.comp's `how`)
};
constexpr uint32_t kDiffMirrored = 1, kDiffLeave = 2, kDiffMerge = 4;

/// Whether [lo, hi) of guest memory, from pool_off of its pool, can go through the comparison's pass
bool diffable(uint64_t n, uint64_t pool_off) { return n && !(n & 3) && !(pool_off & 3) && n / 4 <= (1ull << 27); }

/// The comparison's pass over `parts` on the list, none over another's bytes
void diff_parts(ID3D12GraphicsCommandList* l, const std::vector<DiffPart>& parts) {
    if (parts.empty()) return;
    buffer_use(l, home_buf.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    buffer_use(l, shadow_buf.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    for (const DiffPart& r : parts) {
        buffer_use(l, r.pool, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        if (r.mirror) buffer_use(l, r.mirror, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    }
    D3D12_RESOURCE_BARRIER before{};   // (the views' stores into the homes before the reads)
    before.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    l->ResourceBarrier(1, &before);
    l->SetComputeRootSignature(homes_diff.root.get());
    set_pso(l, homes_diff.pso.get());
    for (const DiffPart& r : parts) {
        const uint64_t groups = (r.n / 4 + 4095) / 4096;   // (a tile of 4096 words a group)
        const uint32_t gx = (uint32_t)std::min<uint64_t>(groups, 65535), gy = (uint32_t)((groups + 65534) / 65535);
        uint32_t push[kPushWords]{};
        push[0] = (uint32_t)(r.n / 4);
        push[1] = r.how;
        l->SetComputeRoot32BitConstants(0, kPushWords, push, 0);
        dxil_spirv_compute_runtime_data rt{};
        rt.group_count_x = gx, rt.group_count_y = gy, rt.group_count_z = 1;
        uint32_t words[kRuntimeWords]{};
        std::memcpy(words, &rt, sizeof rt);
        l->SetComputeRoot32BitConstants(1, kRuntimeWords, words, 0);
        l->SetComputeRootUnorderedAccessView(2, home_buf->GetGPUVirtualAddress() + r.at);
        l->SetComputeRootUnorderedAccessView(3, shadow_buf->GetGPUVirtualAddress() + r.at);
        l->SetComputeRootUnorderedAccessView(4, r.pool->GetGPUVirtualAddress() + r.pool_off);
        l->SetComputeRootUnorderedAccessView(5, r.mirror ? r.mirror->GetGPUVirtualAddress() + r.pool_off : shadow_buf->GetGPUVirtualAddress() + r.at);
        l->Dispatch(gx, gy, 1);
    }
    D3D12_RESOURCE_BARRIER after{};   // (the pools' and the shadows' words before what reads them next)
    after.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    l->ResourceBarrier(1, &after);
    set_heaps(l);   // (the back end's own root signature again, whoever set it before in this list)
    l->SetComputeRootSignature(root_compute.get());
    compute_root_at = flushes;
}

// doc: docs/d3d12.md#53-large-ranges-the-cpu-does-not-touch
// ---- RX_D3D12_BACK_LEAVE: a large home the CPU does not touch goes back to its pool's VRAM mirror alone, as the Vulkan back end
// writes such a binding back nowhere (gpu/vk/wb_learn.h, whose rule this is). The home keeps what the pool lacks: its shadow stays
// as the pool has it, so the two compared give the words to send back whenever something needs the pool itself:
//   - the CPU reads part of it (the game's invalidate, a copy of ours) or wrote a page of it (a collection): that part goes back
//     before the next draw or dispatch, and always from then on. The CPU's read itself found the old bytes that once;
//   - GPU work is to use the pool itself there (a view in place, indirect arguments, a buffer copy): back before it, on its list;
//   - the switch, or the mirrors, off for a list (HOS_AB), or the home used by nothing for long: all of it back.
//
// Over the CPU's own writes nothing old goes back. A page of a home left out that a collection found written, or that the game gave
// back (the host zeroes it), is the CPU's whole, when what the GPU wrote there may be left out: the home and its shadow take it from
// the pool before anything is compared (LeaveTouch::wrote). Which of its words the CPU wrote is not known: one written with the value
// the shadow has, a zero mostly, looks untouched, and the home's older word went over it, in memory the game may use for something
// else by then. So the GPU's words beside the CPU's are lost there that once, as on Vulkan, whose mirror takes such a page whole; it
// goes back from then on, and later ones keep both. A write no collection found yet is told by its value (the shader's kDiffMerge:
// a word the pool has another of than the shadow stays)
std::mutex leave_mu;           // (the table and leave_pending: the game's threads read too. Taken last)
struct LeaveTouch {
    uint64_t lo, hi;
    bool wrote;   // (the CPU's page: into the home. Else what was left out there goes back)
};
wb_learn::Table leave_table;
std::vector<LeaveTouch> leave_pending;   // (ranges touched that were left out)
std::atomic<bool> leave_any{false};   // (a range was ever left out: until then the CPU's reads only matter to the table)
uint64_t leave_resets = 0;     // (replay_mu: the table's, when last looked at)
struct {
    int64_t left = 0, left_bytes = 0, kept_bytes = 0, back = 0, back_bytes = 0, yields = 0, no_mirror = 0, direct = 0, no_view = 0;
} leave_st;                    // (replay_mu: since leave_line's last)
std::atomic<int64_t> leave_stale{0};   // (the CPU touched one left out, ever)
constexpr uint64_t kLeaveFrom = 1ull << 20;   // (as RX_VK_WB_MAX_KB unset: larger than this)

/// Whether either side of HOS_AB wants ranges left out
bool leave_wanted() {
    static const bool v = [] {
        const char* ab = getenv("HOS_AB");
        const bool w = back_mirror_wanted() && (env_int("RX_D3D12_BACK_LEAVE", battlemage()) != 0 || (ab && !strncmp(ab, "RX_D3D12_BACK_LEAVE=", 20)));
        if (w)
            logf("d3d12: RX_D3D12_BACK_LEAVE: the bounce's homes over %llu KB go back to their pools only where the CPU reads or writes "
                 "them, after %u frames whole; the rest stays in VRAM", (unsigned long long)(kLeaveFrom >> 10), leave_table.probation);
        return w;
    }();
    return v;
}

/// The CPU touched [lo, hi): it goes back from now on. True when what the pool has there may be old (it was left out)
bool leave_touched(uint64_t lo, uint64_t hi) {
    std::lock_guard lk(leave_mu);
    for (const auto& r : leave_pending)
        if (r.lo < hi && lo < r.hi) return true;   // (noted by a thread of the game, not back yet)
    return leave_table.followed(lo, hi) && leave_table.read(lo, hi);
}

/// Whether the table forgot what the CPU touches since leave_flush last looked: nothing left out is known to be untouched
bool leave_forgot() {
    std::lock_guard lk(leave_mu);
    return leave_table.resets() != leave_resets;
}

void leave_tell(const char* who, uint64_t lo, uint64_t n) {
    if (leave_stale++ < 20)
        logf("d3d12: %s %#llx +%#llx, in a range left out of the copies back: it goes back from now on", who, (unsigned long long)lo,
             (unsigned long long)n);
}

/// (the game's threads, before they read what the GPU wrote) as leave_touched, and what is there goes back before the next draw
void leave_invalidated(uint64_t lo, uint64_t n, const char* who) {
    if (!n) return;
    {
        std::lock_guard lk(leave_mu);
        if (!leave_table.followed(lo, lo + n) || !leave_table.read(lo, lo + n)) return;
        leave_pending.push_back({lo, lo + n, false});
    }
    leave_tell(who, lo, n);
}

/// (leave_collected) The CPU wrote the page at p of a home left out: the CPU's, when what the GPU wrote there may be left out (not
/// noted before, or noted and not back yet). Noted before and back since, its home lacks nothing of it, and takes it as any other
void leave_page_wrote(uint64_t p) {
    const uint64_t end = p + 4096;
    {
        std::lock_guard lk(leave_mu);
        bool left = !leave_table.touched(p, end);
        for (const LeaveTouch& r : leave_pending) left |= r.lo < end && p < r.hi;
        if (!left) return;
        leave_table.read(p, end);
        if (!leave_pending.empty() && leave_pending.back().wrote && leave_pending.back().hi == p) leave_pending.back().hi = end;
        else leave_pending.push_back({p, end, true});
    }
    leave_tell("the CPU wrote", p, 4096);
}

/// Whether the page table's twin gives the mirror for every page of the home: a pointer into it then reads what is left out
bool twin_mirrored(Home& h) {
    if (h.twin == twin_gen) return true;
    if (!mirror_pages_cpu) return false;
    for (uint64_t p = h.lo & ~0xFFFull; p < h.hi; p += 4096) {
        bool ok = false;
        for (const lsvk::PageWindow& w : lsvk::kPageWindows) {
            if (p < w.base || p >= w.base + w.bytes) continue;
            const uint64_t slot = pages_shadow[w.first + ((p - w.base) >> 12)] >> 32;
            if (slot >= kPoolViews && slot - kPoolViews < pool_views.size()) {
                const PoolView& v = pool_views[slot - kPoolViews];
                ok = v.mirror && !v.mirror_at;
            }
            break;
        }
        if (!ok) return false;
    }
    h.twin = twin_gen;
    return true;
}

/// (back_diffs) Whether the written live copy r of home h leaves part of itself out: its parts then, those the CPU touches to the
/// pool and the mirror as ever, the others to the mirror alone. m: the pool's mirror over it
bool leave_out(const LiveRange& r, Home* h, ID3D12Resource* m, std::vector<DiffPart>& parts) {
    if (!h || h->lo != r.lo || h->hi != r.hi || r.hi - r.lo <= kLeaveFrom || !homes_kept()) return false;
    if (!list_switches().back_leave || !list_switches().mirrors) return false;
    static std::vector<std::pair<uint64_t, uint64_t>> keep;
    {
        std::lock_guard lk(leave_mu);
        if (!leave_table.plan(r.lo, r.hi, kLeaveFrom, home_frame, keep)) return false;
    }
    if (!m) {   // (no bound view reads this pool, which is what asks for a mirror: asked for here, made at a present with room)
        mirror_want(static_cast<ID3D12Resource*>(r.pool), r.lo, r.hi);
        return leave_st.no_mirror++, false;
    }
    if (marked_in(direct_pages, r.lo, r.hi)) return leave_st.direct++, false;   // (reads there take the pool)
    if (!twin_mirrored(*h)) return leave_st.no_view++, false;
    // (the parts kept in whole 16 bytes, those that touch joined: in order, as the table has them)
    size_t n = 0;
    uint64_t kept = 0;
    for (const auto& k : keep) {
        const uint64_t a = std::max<uint64_t>(r.lo, k.first & ~15ull), b = std::min<uint64_t>(r.hi, (k.second + 15) & ~15ull);
        if (n && a <= keep[n - 1].second) keep[n - 1].second = std::max(keep[n - 1].second, b);
        else keep[n++] = {a, b};
    }
    keep.resize(n);
    for (const auto& k : keep) kept += k.second - k.first;
    if (n > 64 || kept >= r.hi - r.lo) return false;
    const auto part = [&](uint64_t a, uint64_t b, uint32_t how) {
        if (a < b) parts.push_back({static_cast<ID3D12Resource*>(r.pool), r.pool_off + (a - r.lo), r.at + (a - r.lo), b - a, m, how});
    };
    uint64_t at = r.lo;
    const uint32_t back = kDiffMirrored | (h->left ? kDiffMerge : 0);   // (a part touched since: it may lack older words too)
    for (const auto& k : keep) part(at, k.first, kDiffLeave), part(k.first, k.second, back), at = k.second;
    part(at, r.hi, kDiffLeave);
    homes.set_left(*h, true);
    leave_any.store(true, std::memory_order_relaxed);
    leave_st.left++, leave_st.left_bytes += (int64_t)(r.hi - r.lo - kept), leave_st.kept_bytes += (int64_t)kept;
    return true;
}

/// [lo, hi) of a left home back to its pool, but for the words the CPU wrote since: one of the pass's parts
void leave_back(Home& h, uint64_t lo, uint64_t hi, std::vector<DiffPart>& parts) {
    lo = std::max<uint64_t>(h.lo, lo & ~0xFFFull), hi = std::min<uint64_t>(h.hi, (hi + 0xFFF) & ~0xFFFull);
    if (lo >= hi) return;
    ID3D12Resource* const pool = static_cast<ID3D12Resource*>(h.pool);
    ID3D12Resource* const m = back_mirror_of(pool, h.pool_off + (lo - h.lo), hi - lo);
    parts.push_back({pool, h.pool_off + (lo - h.lo), h.at + (lo - h.lo), hi - lo, m, kDiffMerge | (m ? kDiffMirrored : 0)});
    h.busy = dev.signaled + 1;
    leave_st.back++, leave_st.back_bytes += (int64_t)(hi - lo);
}

void leave_parts_back(ID3D12GraphicsCommandList* l, const std::vector<DiffPart>& parts) {
    if (parts.empty()) return;
    diag_aside("the bounce: what was left out, back to the pools");
    diff_parts(l, parts);
    diag_aside_end();
}

/// (mirror_syncs: before a draw or dispatch takes its views) What was touched since goes back
void leave_flush() {
    if (!homes.lefts) {
        if (!leave_any.load(std::memory_order_relaxed)) return;
        std::lock_guard lk(leave_mu);
        leave_resets = leave_table.resets(), leave_pending.clear();
        return;
    }
    static std::vector<std::pair<uint64_t, uint64_t>> now, wrote;   // (to go back; the CPU's)
    now.clear(), wrote.clear();
    bool all = false;
    size_t taken = 0;
    {
        std::lock_guard lk(leave_mu);
        for (const LeaveTouch& r : leave_pending) (r.wrote ? wrote : now).push_back({r.lo, r.hi});
        taken = leave_pending.size();
        all = leave_table.resets() != leave_resets;   // (what the CPU touches forgotten)
    }
    all |= !list_switches().back_leave || !list_switches().mirrors;
    if (!taken && !all && !homes.retires) return;
    ID3D12GraphicsCommandList* const l = cmd();
    if (!l) return;
    static std::vector<DiffPart> parts;
    parts.clear();
    for (auto* v : {&now, &wrote}) {
        std::sort(v->begin(), v->end());
        size_t n = 0;
        for (const auto& r : *v) {   // (whole pages, no two parts over the same bytes)
            const uint64_t a = r.first & ~0xFFFull, b = (r.second + 0xFFF) & ~0xFFFull;
            if (n && a <= (*v)[n - 1].second) (*v)[n - 1].second = std::max((*v)[n - 1].second, b);
            else (*v)[n++] = {a, b};
        }
        v->resize(n);
    }
    static std::vector<std::pair<uint64_t, uint64_t>> in;
    for (auto& [lo, h] : homes.m) {
        if (!h.left) continue;
        in.clear();   // (first: compared after, these pages have nothing to send)
        for (const auto& [a, b] : wrote)
            if (a < h.hi && h.lo < b) in.push_back({std::max(a, h.lo), std::min(b, h.hi)});
        if (!in.empty()) home_pages_in(l, h, in), h.busy = dev.signaled + 1;
        if (all || h.retire) {
            leave_back(h, h.lo, h.hi, parts);
            homes.set_left(h, false);
            continue;
        }
        for (const auto& r : now) leave_back(h, r.first, r.second, parts);
    }
    leave_parts_back(l, parts);
    std::lock_guard lk(leave_mu);
    if (all) leave_resets = leave_table.resets();
    leave_pending.erase(leave_pending.begin(), leave_pending.begin() + (ptrdiff_t)taken);   // (those that came since stay)
}

bool leave_wrote_waits() {
    std::lock_guard lk(leave_mu);
    return std::any_of(leave_pending.begin(), leave_pending.end(), [](const LeaveTouch& r) { return r.wrote; });
}

void leave_yield(uint64_t lo, uint64_t hi, bool whole) {
    if (!homes.lefts || lo >= hi) return;
    const std::vector<uint64_t> over = homes.left_over(lo, hi);
    if (over.empty()) return;
    if (leave_wrote_waits()) leave_flush();   // (the CPU's pages first)
    const bool touched = leave_touched(lo, hi);
    whole |= leave_forgot();
    if (!touched && !whole) return;   // (all of it goes back already)
    ID3D12GraphicsCommandList* const l = cmd();
    if (!l) return;
    std::vector<DiffPart> parts;
    for (const uint64_t k : over) {
        Home& h = homes.m.at(k);
        if (whole) leave_back(h, h.lo, h.hi, parts), homes.set_left(h, false);
        else leave_back(h, lo, hi, parts);
    }
    leave_st.yields++;
    leave_parts_back(l, parts);
}

void leave_cpu_read(uint64_t lo, uint64_t n) {
    if (homes.lefts && !homes.left_over(lo, lo + n).empty()) leave_invalidated(lo, n, "the renderer read");
}

/// (homes_collected) The pages the CPU wrote that a collection found, in the large homes: always back from now on, and what the
/// pool lacks of one left out before the page is copied from the pool into the mirror or the home
void leave_collected(uint32_t before) {
    if (!leave_wanted()) return;
    static std::vector<std::pair<uint64_t, uint64_t>> runs;
    for (const auto& [lo, h] : homes.m) {
        if (h.hi - h.lo <= kLeaveFrom) continue;
        runs.clear();
        memory_written_runs(h.lo, h.hi - h.lo, before, &runs);
        for (const auto& [a, b] : runs) {
            const uint64_t from = a & ~0xFFFull, to = (b + 0xFFF) & ~0xFFFull;
            if (!h.left) leave_invalidated(from, to - from, "the CPU wrote");
            else for (uint64_t p = from; p < to; p += 4096) leave_page_wrote(p);
        }
    }
}

/// (the game's threads) [lo, hi) given back, the host about to zero it: the CPU's from now on, before a collection finds the zeros
void leave_given_back(uint64_t lo, uint64_t hi) {
    if (!leave_any.load(std::memory_order_relaxed)) return;
    std::lock_guard lk(leave_mu);
    leave_pending.push_back({lo, hi, true});
}

/// (live_prepare) The homes whose pool the game made again, or freed, given up: their buffer is not the one a view of the range takes
/// now, nor its mirror the one read there, which would miss what goes back. What one lacks in its pool goes there first (the same
/// memory under both buffers), but for a range that is in no pool any more. A live one at a later draw, when its list has ended
void homes_moved() {
    static uint32_t seen = 0;
    const uint32_t maps = host->maps_generation();
    if (homes.m.empty() || (maps && maps == seen)) return;
    std::vector<uint64_t> gone;
    bool waits = false;
    for (const auto& [lo, h] : homes.m) {
        if (inplace_current(static_cast<ID3D12Resource*>(h.pool), h.lo - h.pool_off, h.hi)) continue;
        if (h.live) waits = true;
        else gone.push_back(lo);
    }
    if (!waits) seen = maps;
    for (const uint64_t lo : gone) {
        const Home& h = homes.m.at(lo);
        if (h.left && pool_start(lo)) leave_yield(h.lo, h.hi, true);
        homes.drop(lo);
    }
}

void leave_line() {
    static int64_t frames;
    if (!leave_wanted() || ++frames % 600) return;
    size_t seen, reads;
    uint64_t resets;
    {
        std::lock_guard lk(leave_mu);
        seen = leave_table.seen(), reads = leave_table.reads(), resets = leave_table.resets();
    }
    logf("d3d12: copies back left out (600 presents): %lld, %.1f MB, %.1f MB of them kept; %zu ranges followed, %zu parts the CPU "
         "touches, %llu resets; not left out: %lld with no mirror, %lld stored to in the pool, %lld with no mirror's view; sent back "
         "after all: %lld parts, %.1f MB, %lld times for GPU work; the CPU touched one left out: %lld so far",
         (long long)leave_st.left, (double)leave_st.left_bytes / 1048576.0, (double)leave_st.kept_bytes / 1048576.0, seen, reads,
         (unsigned long long)resets, (long long)leave_st.no_mirror, (long long)leave_st.direct, (long long)leave_st.no_view,
         (long long)leave_st.back, (double)leave_st.back_bytes / 1048576.0, (long long)leave_st.yields,
         (long long)leave_stale.load());
    leave_st = {};
}

void back_diffs(ID3D12GraphicsCommandList* l, const std::vector<LiveRange>& out, std::vector<uint8_t>& diffed) {
    if (!homes_diff.pso || !shadow_buf) return;
    static std::vector<DiffPart> parts;
    parts.clear();
    const bool leaves = leave_wanted();
    for (size_t i = 0; i < out.size(); i++) {
        const LiveRange& r = out[i];
        const uint64_t n = r.hi - r.lo;
        if (!r.dirty || r.buf != home_buf.get() || !diffable(n, r.pool_off)) continue;
        ID3D12Resource* const pool = static_cast<ID3D12Resource*>(r.pool);
        ID3D12Resource* const m = back_mirror_of(pool, r.pool_off, n);   // (null: the shader stores nothing there)
        diffed[i] = 1;
        Home* const h = leaves ? homes.holding(r.lo, r.hi) : nullptr;
        const size_t had = parts.size();
        if (leave_out(r, h, m, parts)) {
            for (size_t k = had; k < parts.size(); k++)
                if (parts[k].how != kDiffLeave) st_diffed_bytes += (int64_t)parts[k].n;
            continue;
        }
        // (left out before: what the pool lacks from then goes back too, but not over a word the CPU wrote since)
        parts.push_back({pool, r.pool_off, r.at, n, m, (m ? kDiffMirrored : 0) | (h && h->left ? kDiffMerge : 0)});
        if (h) homes.set_left(*h, false);
        st_diffed_bytes += (int64_t)n;
    }
    diff_parts(l, parts);
}
}  // namespace

namespace {
// (NOP_DISPATCH_INDIRECT) The group counts go to the GPU's dispatch and to the runtime data's counts (spirv_to_dxil's
// NumWorkgroups), so each indirect dispatch copies the game's three words twice into a slot of a buffer of its own, which the
// command signature reads: the root constants first, then the dispatch. The mesh draws' dispatches and draws take slots of it
// too (draw_signature: a draw's four words)
constexpr uint32_t kIndirectSlots = 256, kIndirectStride = 24;
Ref<ID3D12Resource> indirect_args;
Ref<ID3D12CommandSignature> dispatch_signature, draw_signature, groups_signature;   // (groups: a dispatch's three words alone)
uint32_t indirect_next = 0;

/// The next slot's offset (a slot is used again 256 slots on: its copy's transition orders it after the last read of it)
uint64_t indirect_slot() { return (uint64_t)(indirect_next++ % kIndirectSlots) * kIndirectStride; }

bool indirect_ready() {
    static bool tried;
    if (tried) return dispatch_signature.get() != nullptr && draw_signature.get() != nullptr;
    tried = true;
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = (UINT64)kIndirectSlots * kIndirectStride;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    if (!device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                    IID_PPV_ARGS(indirect_args.put())),
                   "CreateCommittedResource (the indirect arguments)"))
        return false;
    D3D12_INDIRECT_ARGUMENT_DESC a[2]{};
    a[0].Type = D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT;
    a[0].Constant.RootParameterIndex = 1;   // (the runtime data: group_count_x, _y, _z first)
    a[0].Constant.DestOffsetIn32BitValues = 0;
    a[0].Constant.Num32BitValuesToSet = 3;
    a[1].Type = D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH;
    D3D12_COMMAND_SIGNATURE_DESC d{};
    d.ByteStride = kIndirectStride;
    d.NumArgumentDescs = 2;
    d.pArgumentDescs = a;
    if (!device_ok(dev.dev->CreateCommandSignature(&d, root_compute.get(), IID_PPV_ARGS(dispatch_signature.put())),
                   "CreateCommandSignature (indirect dispatches)")) {
        debug_messages();
        return false;
    }
    D3D12_INDIRECT_ARGUMENT_DESC da{};
    da.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW;
    D3D12_COMMAND_SIGNATURE_DESC dd{};
    dd.ByteStride = 16;
    dd.NumArgumentDescs = 1;
    dd.pArgumentDescs = &da;
    if (!device_ok(dev.dev->CreateCommandSignature(&dd, nullptr, IID_PPV_ARGS(draw_signature.put())),
                   "CreateCommandSignature (the mesh draws' draws)")) {
        debug_messages();
        return false;
    }
    // (a mesh dispatch read out of its records' header, mesh_batch_emit: no stage of the fallback reads the runtime data's counts,
    // spirv_emit_context.cpp declares NumWorkgroups for a real mesh stage alone. Refused: the copies stay)
    D3D12_INDIRECT_ARGUMENT_DESC ga{};
    ga.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH;
    D3D12_COMMAND_SIGNATURE_DESC gd{};
    gd.ByteStride = 12;
    gd.NumArgumentDescs = 1;
    gd.pArgumentDescs = &ga;
    if (!device_ok(dev.dev->CreateCommandSignature(&gd, nullptr, IID_PPV_ARGS(groups_signature.put())),
                   "CreateCommandSignature (the mesh stages' dispatches)")) {
        debug_messages();
        return false;
    }
    recorder_memo_keep_indirect(draw_signature.get(), dispatch_signature.get(), groups_signature.get());
    return true;
}

/// A slot of the ring with three words at src + off copied twice (a dispatch's group counts: the runtime data's, then the
/// dispatch's), ready to be read. src, a buffer the shaders reach through raw views (a pool opened in place, the mesh draws'
/// records), is left in UNORDERED_ACCESS for them: the work that reads the arguments may take views of it
// (the draw log) the logged frame's indirect draws and dispatches: their arguments' address, and a copy of them made on the GPU
// where it reads them (args_seen, a readback buffer: 16 bytes a slot), logged once the GPU ran the frame (draw_log_after)
struct ArgsLogged {
    int number;
    const char* what;
    uint64_t addr;
    int slot;   // (-1: no copy)
};
std::vector<ArgsLogged> args_logged;
Ref<ID3D12Resource> args_seen;
const uint8_t* args_seen_map;
constexpr uint32_t kArgsSeen = 2048;

void args_watch(ID3D12GraphicsCommandList* l, ID3D12Resource* args, uint64_t off, uint32_t bytes, const char* what,
                uint64_t addr) {
    int slot = -1;
    static bool tried;
    if (!tried) {
        tried = true;
        D3D12_HEAP_PROPERTIES hp{};
        hp.Type = D3D12_HEAP_TYPE_READBACK;
        D3D12_RESOURCE_DESC rd{};
        rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
        rd.Width = kArgsSeen * 16;
        rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
        rd.SampleDesc.Count = 1;
        rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        void* p = nullptr;
        const D3D12_RANGE all{0, (SIZE_T)rd.Width};
        if (SUCCEEDED(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                       IID_PPV_ARGS(args_seen.put()))) &&
            SUCCEEDED(args_seen->Map(0, &all, &p)))
            args_seen_map = static_cast<const uint8_t*>(p), name_object(args_seen.get(), "the draw log's indirect arguments");
        else
            args_seen.reset();
    }
    if (args_seen && args_logged.size() < kArgsSeen && bytes <= 16) {
        slot = (int)args_logged.size();
        buffer_use(l, args, D3D12_RESOURCE_STATE_COPY_SOURCE);
        l->CopyBufferRegion(args_seen.get(), (uint64_t)slot * 16, args, off, bytes);
        buffer_use(l, args, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);   // (as the pools' views take it)
    }
    args_logged.push_back({logged_draws, what, addr, slot});
}

uint64_t dispatch_args_from(ID3D12GraphicsCommandList* l, ID3D12Resource* src, uint64_t off) {
    const uint64_t slot = indirect_slot();
    BarrierBatch bb;
    bb.add(l, src, D3D12_RESOURCE_STATE_COPY_SOURCE);
    bb.add(l, indirect_args.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    bb.send(l);
    l->CopyBufferRegion(indirect_args.get(), slot, src, off, 12);
    l->CopyBufferRegion(indirect_args.get(), slot + 12, src, off, 12), list_copied();
    bb.add(l, indirect_args.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    bb.add(l, src, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.send(l);
    return slot;
}

bool make_buffer(Ref<ID3D12Resource>& out, uint64_t bytes, D3D12_HEAP_TYPE type, const char* what);   // (below)

/// (RX_D3D12_ARGS_SHADER) args_copy.comp and the buffer it writes the indirect dispatches' slots of: the ring above is never written
/// by a shader, and this one never by a copy
struct ArgsCopy {
    Program p;
    Ref<ID3D12PipelineState> pso;
    Ref<ID3D12RootSignature> root;   // (back_diff_root's: u0 the game's arguments, u1 the slot, the others none)
    Ref<ID3D12Resource> slots;
    uint32_t next = 0;
    bool tried = false;
} args_copy;

/// args_copy.comp made at its first use. false: the device made none, and the counts are copied as before
bool args_copy_ready() {
    ArgsCopy& m = args_copy;
    if (m.tried) return m.pso.get() != nullptr;
    m.tried = true;
    std::string why;
    const std::vector<uint32_t> spirv = without_non_writable(ARGS_COPY_COMP_SPV, sizeof ARGS_COPY_COMP_SPV / 4);
    if (!builtin_program(spirv.data(), spirv.size(), m.p, why)) {
        logf("d3d12: the indirect dispatches' counts do not translate (%s): they are copied", why.c_str());
        return false;
    }
    const Stage& st = m.p.stages[0];
    if (st.count[kCbv] || st.count[kSrv] || st.count[kUav] != 2 || st.count[kSampler]) {
        logf("d3d12: the indirect dispatches' counts' registers are not two UAVs: they are copied");
        return false;
    }
    m.root.p = back_diff_root();
    if (!m.root || !make_buffer(m.slots, (uint64_t)kIndirectSlots * kIndirectStride, D3D12_HEAP_TYPE_DEFAULT,
                                "CreateCommittedResource (the indirect dispatches' counts)"))
        return false;
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = m.root.get();
    d.CS = {st.dxil.data(), st.dxil.size()};
    if (!device_ok(dev.dev->CreateComputePipelineState(&d, IID_PPV_ARGS(m.pso.put())), "CreateComputePipelineState (the indirect dispatches' counts)")) {
        debug_messages();
        m.pso.reset();
        return false;
    }
    logf("d3d12: an indirect dispatch's counts are written to its slot by a shader, no copy (RX_D3D12_ARGS_SHADER)");
    return true;
}

// doc: docs/d3d12.md#6-sync
/// (RX_D3D12_ARGS_SHADER) A slot of args_copy.slots with the three words at src + off, ready to be read by groups_signature: as
/// dispatch_args_from, with no copy and none of the transitions around it (~10 us a dispatch on the B580).
/// src stays in UNORDERED_ACCESS. The list's compute root signature and pipeline are lost: for before the dispatch's own are set
uint64_t dispatch_args_copied(ID3D12GraphicsCommandList* l, ID3D12Resource* src, uint64_t off) {
    ArgsCopy& m = args_copy;
    const uint64_t slot = (uint64_t)(m.next++ % kIndirectSlots) * kIndirectStride;
    buffer_use(l, src, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    buffer_use(l, m.slots.get(), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);   // (after the dispatches that read its slots)
    D3D12_RESOURCE_BARRIER before{};   // (the dispatch that wrote the counts)
    before.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    count_barriers(kBarrierUav, 1);
    l->ResourceBarrier(1, &before);
    l->SetComputeRootSignature(m.root.get());
    set_pso(l, m.pso.get());
    l->SetComputeRootUnorderedAccessView(2, src->GetGPUVirtualAddress() + off);
    l->SetComputeRootUnorderedAccessView(3, m.slots->GetGPUVirtualAddress() + slot);
    l->Dispatch(1, 1, 1);
    buffer_use(l, m.slots.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    l->SetComputeRootSignature(root_compute.get());
    compute_root_at = flushes;
    return slot;
}
}  // namespace

static uint64_t dispatch_key;   // (the program dispatch_one took: the logs name its key)

static bool dispatch_one(const State& s, uint64_t indirect = 0) {
    dispatch_key = 0;
    if (!setup()) return left(st_other, "the draws' setup failed");
    const uint8_t no_types[8]{};
    const Program* p = program_for(s, true, no_types);
    if (p && program_reading(*p)) program_wait_ahead(*p), p = program_for(s, true, no_types);   // (read from the cache: cache_read)
    // (its program waited for, as the Vulkan back end's: a dispatch left out is work never done again. Its pipeline, made by
    // the driver's compiler (2 s on one here), only briefly: the dispatch is left out while it is made, as the Vulkan back
    // end's is (a pass over the scene, it shows a frame later))
    if (p) program_wait_ahead(*p), dispatch_key = p->key, log_global_memory(*p);
    const bool translated = p && !p->failed && p->compute && !p->stages.empty();
    bool fresh = false;
    Pipe* pipe = translated ? compute_pipeline(*p, &fresh) : nullptr;
    if (pipe && !compute_pipe_ready(*pipe, fresh, false))
        return left_pending("its pipeline is being made", kWorkLeftDispatch);
    ID3D12PipelineState* pso = pipe ? pipe->pso.get() : nullptr;
    if (!pso) {
        if (upscale_stub(s)) return drawn_one(), st_stubbed++, left_why = "the upscale stand-in", true;
        return left(translated ? st_no_pipeline : st_no_program, translated ? "no pipeline" : "its program does not translate");
    }
    const uint32_t x = std::min(s.grid[0], 65535u), y = std::min(s.grid[1], 65535u), z = std::min(s.grid[2], 65535u);
    if (!indirect && (!x || !y || !z)) return left(st_other, "an empty grid");
    uint64_t arg_off = 0, arg_avail = 0;
    ID3D12Resource* args = indirect ? inplace_buffer(indirect, &arg_off, &arg_avail) : nullptr;
    if (indirect && (!args || arg_avail < 12)) return left(st_other, "its arguments are not in a pool opened in place");
    if (indirect && !indirect_ready()) return left(st_other, "no indirect dispatches here");
    diag_dispatch("program", p->key);   // (its pass; the bounce's copies are passes of their own: diag_aside)
    Tables tables[1];
    bounce_here = bounce.size != 0;
    live_prepare(s, *p, indirect, indirect ? 12 : 0);
    const bool taken = take_all([&] { return program_tables(s, *p, tables); });
    bounce_here = false;
    if (!taken) return left(st_other, "the rings (views)");
    // (its push block, whose answer picks the pipeline with RX_D3D12_GP_TABLE=4: S's for a dispatch that must search, as
    // compute_pipe_ready says, as T's)
    uint32_t push[kPushWords];
    const bool search = push_block(*p, 0, 0, push);
    if (search && gp_two(*p)) {
        if (p->search_failed) return left(st_no_program, "its search does not translate");
        if (!p->search.empty()) {
            bool fresh_s = false;
            Pipe* sp = stage_pipeline(p->search[0], p->key, true, &fresh_s);
            if (!compute_pipe_ready(*sp, fresh_s, false))
                return left_pending("its search's pipeline is being made", kWorkLeftDispatch);
            if (!(pso = sp->pso.get())) return left(st_no_pipeline, "no pipeline");
            st_gp_searching++;
        }
    }
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return left(st_other, "no command list");
    set_heaps(l);
    // (RX_D3D12_ARGS_SHADER: its counts written by a shader first, as that takes the list's root signature and pipeline)
    if (indirect) live_source(indirect, 12, &args, &arg_off);
    const bool by_shader = indirect && !(arg_off & 3) && list_switches().args_shader && args_copy_ready();
    const uint64_t shader_slot = by_shader ? dispatch_args_copied(l, args, arg_off) : 0;
    if (compute_root_at != flushes) {
        l->SetComputeRootSignature(root_compute.get());
        compute_root_at = flushes;
    }
    set_pso(l, pso);
    l->SetComputeRoot32BitConstants(0, kPushWords, push, 0);
    {
        dxil_spirv_compute_runtime_data rt{};
        if (!indirect) rt.group_count_x = x, rt.group_count_y = y, rt.group_count_z = z;   // (indirect: the signature's)
        uint32_t words[kRuntimeWords]{};
        static_assert(sizeof rt <= sizeof words, "the runtime data in its root constants");
        std::memcpy(words, &rt, sizeof rt);
        l->SetComputeRoot32BitConstants(1, kRuntimeWords, words, 0);
    }
    set_tables(l, true, *p, tables);
    if (markers >= 2) {
        char m[96];
        snprintf(m, sizeof m, "dispatch: program %llu, key %016llx, %s %ux%ux%u", (unsigned long long)s.prog.serial,
                 (unsigned long long)p->key, indirect ? "indirect" : "grid", x, y, z);
        diag_mark(m);
    }
    const bool count_blocks = dlog && blocks_buf.get() && !blocks_copied && p->key == blocks_key();   // (RX_D3D12_BLOCKS)
    if (count_blocks) blocks_copy(l, 0);
    if (by_shader) {   // (no program reads the runtime data's counts: groups_signature)
        if (dlog) args_watch(l, args, arg_off, 12, "dispatch", indirect);
        l->ExecuteIndirect(groups_signature.get(), 1, args_copy.slots.get(), shader_slot, nullptr, 0);
    } else if (indirect) {
        const uint64_t slot = dispatch_args_from(l, args, arg_off);
        if (dlog) args_watch(l, args, arg_off, 12, "dispatch", indirect);
        l->ExecuteIndirect(dispatch_signature.get(), 1, indirect_args.get(), slot, nullptr, 0);
    } else {
        l->Dispatch(x, y, z);
    }
    gpu_writes++;
    serial_barrier(l);
    if (count_blocks) blocks_copy(l, 1), blocks_copied = true, blocks_number = logged_draws;
    if (live_mode() == 0) live_back_all(l);
    drawn_one();
    return true;
}

bool dispatch(const State& s) {
    if (!logging_now()) return dispatch_one(s);
    std::string tex;
    dlog = &tex, left_why = nullptr;
    const bool ok = dispatch_one(s);
    dlog = nullptr;
    char head[300];
    snprintf(head, sizeof head, "d3d12: dispatch %d: %s; program %llu, key %016llx, grid %ux%ux%u;", logged_draws++,
             ok ? (left_why ? left_why : "runs") : left_why ? left_why : "left out", (unsigned long long)s.prog.serial,
             (unsigned long long)dispatch_key, s.grid[0], s.grid[1], s.grid[2]);
    log_long(head + tex);
    return ok;
}

bool dispatch_indirect(const State& s, uint64_t addr) {
    if (!logging_now()) return dispatch_one(s, addr);
    std::string tex;
    dlog = &tex, left_why = nullptr;
    const bool ok = dispatch_one(s, addr);
    dlog = nullptr;
    char head[300];
    snprintf(head, sizeof head, "d3d12: dispatch %d (indirect at %#llx): %s; program %llu, key %016llx;", logged_draws++,
             (unsigned long long)addr, ok ? (left_why ? left_why : "runs") : left_why ? left_why : "left out",
             (unsigned long long)s.prog.serial, (unsigned long long)dispatch_key);
    log_long(head + tex);
    return ok;
}

// ---------------------------------------------------------------- mesh draws (Eden's compute fallback)

namespace {
// (gpu/vk/vk_draw.cpp fallback_record; docs/d3d12.md section 7) A mesh draw's task and mesh stages run as compute dispatches that
// write records, a primitive corner each, into one records buffer every mesh draw takes in turn; the program's made vertex stage
// draws them with an indirect draw, a vertex a record. The records' header (MESH_FALLBACK_HEADER_WORDS) is the draw's arguments
// (its vertex count: the records taken), the records' allocator, and the mesh stage's dispatch (the mesh workgroups the task stage
// started); each draw sets it from a template. The payload buffer: a map from the mesh dispatch to the slots the task threads
// started, then each task workgroup's payload. The stages reach both through pointers in the push block (Mesa's: a heap index
// above a byte offset), the views at kRecordsView and kPayloadView. D3D12 reads no buffer as indirect arguments while a view of it
// is in use, so the header's arguments are copied into the indirect ring first
struct Fallback {
    Ref<ID3D12Resource> records, payload, consts;
    uint64_t payload_bytes = 0;
    bool tried = false;
} fb;
constexpr uint64_t kOnesAt = 64;   // (in consts: two 1s after the header's template, for an indirect draw's {count, 1, 1})
/// The header's template, then the two 1s: the draw's command (no vertices, one instance), the allocator at 0, the mesh dispatch
/// (no workgroups, its y and z 1), no census row (words 8 and 9: the stages add to none) and the area word: the records' words, the
/// first area's (each buffer here has MESH_FALLBACK_RECORD_WORDS and never grows). Every stage takes its fit from that word
/// (emit_spirv_mesh.cpp FallbackFit): 0 there fits no record, and every mesh draw would be cut
constexpr uint32_t kHeaderTemplate[18] = {0, 1, 0, 0, 0, 0, 1, 1, 0, 0, Shader::Backend::SPIRV::MESH_FALLBACK_RECORD_WORDS, 0, 0, 0, 0, 0,
                                          1, 1};

/// A buffer of `bytes` in a heap of `type` (default: one views may write; upload: one the CPU writes)
bool make_buffer(Ref<ID3D12Resource>& out, uint64_t bytes, D3D12_HEAP_TYPE type, const char* what) {
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = type;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = bytes;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    if (type == D3D12_HEAP_TYPE_DEFAULT) rd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    const D3D12_RESOURCE_STATES state = type == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COMMON;
    if (device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, state, nullptr, IID_PPV_ARGS(out.put())), what)) {
        name_object(out.get(), "%s", what);
        return true;
    }
    out.reset();
    return false;
}

/// A raw view of a whole buffer at heap slot `slot` (one of kReservedViews, not the ring's)
void whole_view(ID3D12Resource* r, uint64_t bytes, uint64_t slot) {
    D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
    u.Format = DXGI_FORMAT_R32_TYPELESS;
    u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
    u.Buffer.NumElements = (UINT)(bytes / 4);
    u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
    view_uav(r, nullptr, &u, {view_cpu.ptr + (SIZE_T)slot * view_step});
}

/// Records buffer size in bytes for one fallback slot or batch member, including the shared-warp counters tail when enabled
uint64_t fallback_records_bytes() {
    using namespace Shader::Backend::SPIRV;
    return (uint64_t)(MESH_FALLBACK_HEADER_WORDS + MESH_FALLBACK_RECORD_WORDS) * 4 +
           (MeshFallbackCounters() ? WARP_COUNTER_BYTES : 0);
}

/// The records buffer, and a payload buffer of `payload` bytes at least: made again larger when it is not, once the GPU is idle
/// (the draws in flight read the old one through the same view)
bool fallback_ready(uint64_t payload) {
    using namespace Shader::Backend::SPIRV;
    static_assert(MESH_FALLBACK_DRAW_WORD == 0 && MESH_FALLBACK_ALLOC_WORD == 4 && MESH_FALLBACK_DISPATCH_WORD == 5 &&
                      MESH_FALLBACK_CENSUS_WORD == 8 && MESH_FALLBACK_AREA_WORD == 10 && MESH_FALLBACK_HEADER_WORDS == 16 &&
                      kOnesAt == MESH_FALLBACK_HEADER_WORDS * 4 && sizeof kHeaderTemplate == kOnesAt + 8 &&
                      kHeaderTemplate[MESH_FALLBACK_AREA_WORD] == MESH_FALLBACK_RECORD_WORDS,
                  "the records' header as the template has it");
    translator_init();
    if (!fb.tried) {
        fb.tried = true;
        const uint64_t bytes = fallback_records_bytes();
        if (!make_buffer(fb.records, bytes, D3D12_HEAP_TYPE_DEFAULT, "CreateCommittedResource (the mesh draws' records)") ||
            !make_buffer(fb.consts, 256, D3D12_HEAP_TYPE_UPLOAD, "CreateCommittedResource (the mesh draws' header)"))
            return fb.records.reset(), fb.consts.reset(), false;
        uint32_t* w = nullptr;
        const D3D12_RANGE none{0, 0};
        if (!device_ok(fb.consts->Map(0, &none, reinterpret_cast<void**>(&w)), "Map (the mesh draws' header)"))
            return fb.records.reset(), fb.consts.reset(), false;
        std::memcpy(w, kHeaderTemplate, sizeof kHeaderTemplate);
        fb.consts->Unmap(0, nullptr);
        whole_view(fb.records.get(), bytes, kRecordsView);
        logf("d3d12: mesh draws: Eden's compute fallback, a %llu MB records buffer", (unsigned long long)(bytes >> 20));
    }
    if (!fb.records) return false;
    if (fb.payload_bytes >= payload) return true;
    const uint64_t bytes = std::max<uint64_t>((payload + (1ull << 20) - 1) & ~((1ull << 20) - 1), 16ull << 20);
    if (fb.payload) {
        const int64_t t0 = work_clock();
        gpu_wait(cmd_flush(), true);
        work_add(kWorkRingWait, work_clock() - t0);
    }
    fb.payload_bytes = 0;
    if (!make_buffer(fb.payload, bytes, D3D12_HEAP_TYPE_DEFAULT, "CreateCommittedResource (the mesh draws' payloads)")) return false;
    fb.payload_bytes = bytes;
    whole_view(fb.payload.get(), bytes, kPayloadView);
    logf("d3d12: mesh draws: a %llu MB payload buffer", (unsigned long long)(bytes >> 20));
    return true;
}

void uav_barrier(ID3D12GraphicsCommandList* l) {
    count_barriers(kBarrierUav, 1);
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    l->ResourceBarrier(1, &b);
}

/// A compute stage's group counts in the runtime data (spirv_to_dxil's NumWorkgroups): a direct dispatch's (an indirect one sets
/// them from its arguments)
void compute_runtime(ID3D12GraphicsCommandList* l, uint32_t x, uint32_t y, uint32_t z) {
    dxil_spirv_compute_runtime_data rt{};
    rt.group_count_x = x, rt.group_count_y = y, rt.group_count_z = z;
    uint32_t words[kRuntimeWords]{};
    static_assert(sizeof rt <= sizeof words, "the runtime data in its root constants");
    std::memcpy(words, &rt, sizeof rt);
    l->SetComputeRoot32BitConstants(1, kRuntimeWords, words, 0);
}

/// (RX_D3D12_MESH_DIRECT) An indirect member's {count, 1, 1}, in words of its records' header that no stage reads: the count written
/// by mesh_counts.comp, the 1s with the header (Immediates::header)
constexpr uint32_t kGroupsWord = 11;
static_assert(kGroupsWord > Shader::Backend::SPIRV::MESH_FALLBACK_AREA_WORD && kGroupsWord + 3 <= Shader::Backend::SPIRV::MESH_FALLBACK_HEADER_WORDS);
struct MeshCounts {
    Program p;
    Ref<ID3D12PipelineState> pso;
    Ref<ID3D12RootSignature> root;   // (back_diff_root's: u0 the draw's arguments, u1 the header, u2 none)
    bool tried = false;
} mesh_counts;

/// mesh_counts.comp made at its first use. false: the device made none, and the counts are copied
bool mesh_counts_ready() {
    MeshCounts& m = mesh_counts;
    if (m.tried) return m.pso.get() != nullptr;
    m.tried = true;
    std::string why;
    const std::vector<uint32_t> spirv = without_non_writable(MESH_COUNTS_COMP_SPV, sizeof MESH_COUNTS_COMP_SPV / 4);
    if (!builtin_program(spirv.data(), spirv.size(), m.p, why)) {
        logf("d3d12: the mesh batches' counts do not translate (%s): they are copied", why.c_str());
        return false;
    }
    const Stage& st = m.p.stages[0];
    if (st.count[kCbv] || st.count[kSrv] || st.count[kUav] != 2 || st.count[kSampler]) {
        logf("d3d12: the mesh batches' counts' registers are not two UAVs: they are copied");
        return false;
    }
    m.root.p = back_diff_root();
    if (!m.root) return false;
    D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
    d.pRootSignature = m.root.get();
    d.CS = {st.dxil.data(), st.dxil.size()};
    if (!device_ok(dev.dev->CreateComputePipelineState(&d, IID_PPV_ARGS(m.pso.put())), "CreateComputePipelineState (the mesh batches' counts)")) {
        debug_messages();
        m.pso.reset();
        return false;
    }
    logf("d3d12: mesh batches: an indirect draw's count written into its header on the GPU, no copy");
    return true;
}

// doc: docs/d3d12.md#72-mesh-batches
// ---------------------------------------------------------------- mesh batches (RX_D3D12_MESH_BATCH)
// Mesh draws in a row of the stream, into the same targets, no stage of which writes memory, recorded by the fallback together
// (mesh_batch_emit): their headers and indirect counts, their task stages, the mesh stages' dispatches the task stages counted,
// the mesh stages, the draws' arguments, then the draws in the stream's order, one barrier between steps for them all. Drawn
// one at a time, each draw's five steps wait for each other: ~30 µs a draw on the B580 when it draws nothing (2026-11-21, 73
// mesh draws a frame at the save). Each member has records of its own (slot k's buffer, MESH_FALLBACK_RECORD_WORDS, as the
// shaders bound them) and its part of the batch's payload buffer. The batch waits while nothing else is recorded: cmd, cmd_open,
// cmd_flush and target_free record it first, so what comes after its draws in the stream comes after them on the list, and what
// came before them came before. What a member takes as it joins (its views and tables, its pools' states) records nothing; a
// take that records (a texture's upload, a transition, a live copy going back) records the batch before it.
struct MeshMember {
    const Program* p = nullptr;
    ID3D12PipelineState* pso = nullptr;   // (its draw's)
    ID3D12PipelineState* cs[2]{};         // (its task and mesh stages', or its mesh stage's)
    D3D_PRIMITIVE_TOPOLOGY topology{};
    Tables ct[2], gt[2];
    uint32_t push[kPushWords]{};
    bool search = false;               // (its draw's own rule: its loads search; one that does makes the batch's members all search)
    std::vector<std::pair<uint64_t, uint64_t>> clean;   // (RX_D3D12_GP_TABLE=3 and 4: the live copies its stages bound clean, as
                                                        // its push block was made: mesh_batch_emit looks at them again)
    Pipe* spipe = nullptr;             // (RX_D3D12_GP_TABLE=4: S's pipeline for its draw, null where S's code is T's)
    Pipe* scpipe[2]{};                 // (and for its task and mesh stages)
    bool indirect = false;
    uint32_t groups = 0, task_groups = 0;   // (a direct draw's workgroups, and its task stage's)
    ID3D12Resource* args = nullptr;         // (an indirect draw's {count, first}: where the GPU reads them)
    uint64_t arg_off = 0;
    DrawTargets g;                          // (as bound: bound_as's)
    BindKept bind;
    uint32_t slot = 0;                      // (its records: slot's buffer)
    uint64_t count_at = 0, dispatch_at = 0, draw_at = 0;   // (its slots of the indirect ring, as recorded)
};
struct MeshBatch {
    std::vector<MeshMember> m;
    uint64_t payload_used = 0;    // (bytes of the payload buffer its members took)
    BatchEnd end = kEndOther;     // (why mesh_batch_emit records it: other work, unless the next mesh draw's join says)
} mesh_batch;
Ref<ID3D12Resource> batch_records[kBatchSlots];   // (slot k's records: made when a batch first has k + 1 members)
uint32_t batch_slots_made = 0;
Ref<ID3D12Resource> batch_payload;
uint64_t batch_payload_bytes = 0;

// doc: docs/d3d12.md#72-mesh-batches
/// RX_D3D12_MESH_BATCH's default by what the driver allows the process (vram_allowed_at_start): 4, or 0 (none batched) under
/// 8 GB, the line under which the Vulkan back end takes its textures' squeeze a quarter at a time (policy_rule::squeeze_damped).
/// Each member of a batch writes records of its own, 128 MB made the first time a batch has that many and kept for the run:
/// 512 MB at 4, beside the unbatched draws' 128. On an A750 (7.0 GB allowed, 2026-12-12) that was VRAM the textures' budget
/// then took from the textures. Kokiri walks of 5 minutes, 5 without the batches against 4 with them (mean, spread): textures
/// made again 941 (170) against 2,164 (1,250), a queue held past 50 ms for the GPU 113 (17) against 203 (93), frames over
/// 100 ms 122 (7) against 133 (36), the frame rate the same within its spread (36.2 against 35.6 fps). 0 (not known): 4, as
/// before; the B580's 12 GB keeps the batches' gain (section 7.2)
int mesh_batch_default(uint64_t allowed) { return allowed && allowed < vram_compact::GLOBAL_MIN_GRAPHICS_REQ ? 0 : 4; }

/// RX_D3D12_MESH_BATCH=<n>: the mesh draws a batch holds at most (2 to kBatchSlots; 0 or 1: none batched; unset,
/// mesh_batch_default's), read once a list, so HOS_AB may flip it. None while a diagnosis wants each draw on its own: the draw
/// log, RX_D3D12_MARKERS=2, RX_D3D12_SERIAL
uint32_t mesh_batch_most() {
    // (8 drew no faster than 4, with twice the records: docs/d3d12.md)
    static const int env = env_int("RX_D3D12_MESH_BATCH", mesh_batch_default(vram_allowed_at_start()));
    static const bool serial = env_on("RX_D3D12_SERIAL");
    static uint64_t at = ~0ull;
    static uint32_t n = 0;
    if (at != flushes) {
        at = flushes;
        const bool ab = host && host->ab_value;
        n = (uint32_t)std::clamp(ab ? host->ab_value("RX_D3D12_MESH_BATCH", env) : env, 0, (int)kBatchSlots);
    }
    return n >= 2 && !dlog && markers < 2 && !serial ? n : 0;
}

/// Whether a program's mesh draws may be batched: no stage of it writes memory (what a member reads is then what it read in the
/// stream's order: no member's stage writes it)
bool mesh_batchable(const Program& p) {
    for (const Stage& st : p.stages)
        if (stage_writes_memory(st)) return false;
    for (const Stage& st : p.mesh_cs)
        if (stage_writes_memory(st)) return false;
    return true;
}

/// (RX_D3D12_MESH_DIRECT) Whether a program's task and mesh stages read no texture and no image: its draw's targets may then go to
/// the states the draw takes before those stages run, as they need none of them in another
bool mesh_stages_untextured(const Program& p) {
    for (const Stage& st : p.mesh_cs)
        if (st.count[kSampler] || !st.info.texture_descriptors.empty() || !st.info.image_descriptors.empty()) return false;
    return true;
}

/// The payload bytes a member's task stage writes (mesh_task: its map, then a payload a task workgroup that starts a slot;
/// emit_spirv_mesh.cpp TaskEpilogue): a direct draw's task workgroups only, an indirect one's as many as that stage keeps
/// (emit_spirv.h MeshFallbackTaskGroups: more than the map's slots / threads); 0 with no task stage
uint64_t member_payload(const Program& p, bool indirect, uint32_t task_groups) {
    using namespace Shader::Backend::SPIRV;
    if (!p.mesh_task) return 0;
    if (indirect) return MeshFallbackPayloadBytes(p.mesh_task_threads, p.mesh_payload_words);
    return ((uint64_t)MESH_FALLBACK_PAYLOAD_BASE + (uint64_t)task_groups * p.mesh_payload_words) * 4;
}

/// Slot k's records (their view at kBatchViews + k): made the first time a batch has k + 1 members. null: the device made none
ID3D12Resource* batch_slot(uint32_t k) {
    using namespace Shader::Backend::SPIRV;
    if (k >= kBatchSlots) return nullptr;
    translator_init();
    while (batch_slots_made <= k) {
        const uint64_t bytes = fallback_records_bytes();
        Ref<ID3D12Resource>& r = batch_records[batch_slots_made];
        if (!make_buffer(r, bytes, D3D12_HEAP_TYPE_DEFAULT, "CreateCommittedResource (a mesh batch's records)")) return nullptr;
        whole_view(r.get(), bytes, kBatchViews + batch_slots_made);
        batch_slots_made++;
        logf("d3d12: mesh batches: %u slots of records, %llu MB each", batch_slots_made, (unsigned long long)(bytes >> 20));
    }
    return batch_records[k].get();
}

/// The batch's payload buffer, `bytes` at least (its view at kBatchViews + kBatchSlots): made again larger when it is not, once
/// the GPU is idle (the batch waiting recorded first, cmd_flush). Before a draw's take: that sends the open list
bool batch_payload_ready(uint64_t bytes) {
    if (batch_payload_bytes >= bytes) return true;
    // (72 MB: four indirect members, a batch's default most, at the most a payload budget gives one, ~16.3 MB)
    const uint64_t want = std::max<uint64_t>((bytes + (1ull << 20) - 1) & ~((1ull << 20) - 1), 72ull << 20);
    if (batch_payload) {
        const int64_t t0 = work_clock();
        gpu_wait(cmd_flush(), true);
        work_add(kWorkRingWait, work_clock() - t0);
    }
    batch_payload_bytes = 0;
    if (!make_buffer(batch_payload, want, D3D12_HEAP_TYPE_DEFAULT, "CreateCommittedResource (a mesh batch's payloads)")) return false;
    batch_payload_bytes = want;
    whole_view(batch_payload.get(), want, kBatchViews + kBatchSlots);
    logf("d3d12: mesh batches: a %llu MB payload buffer", (unsigned long long)(want >> 20));
    return true;
}

/// Whether a draw's targets are in the states binding them takes (bind_targets would record no transition): a member's draw
/// is recorded later, after what its stages read went to theirs
bool targets_ready(const DrawTargets& g, const Attachment& depth, bool depth_read) {
    for (UINT i = 0; i < g.nrt && i < 8; i++)
        if (g.ct[i] && !target_level_is(g.ct[i], g.ct_level[i], D3D12_RESOURCE_STATE_RENDER_TARGET)) return false;
    if (!g.ds) return true;
    const bool ro = depth_read && depth_view_read_only(depth).ptr;
    return target_level_is(g.ds, g.ds_level, ro ? kDepthSampled : D3D12_RESOURCE_STATE_DEPTH_WRITE);
}

/// A buffer's state on the open list as buffer_use keeps it (COMMON: none yet)
D3D12_RESOURCE_STATES buffer_state(ID3D12Resource* r) {
    const auto it = buffer_uses.find(r);
    return it != buffer_uses.end() && it->second.list == flushes ? it->second.state : D3D12_RESOURCE_STATE_COMMON;
}

/// Transitions and UAV barriers gathered for one ResourceBarrier call, each transition kept as buffer_use keeps it
struct Barriers {
    std::vector<D3D12_RESOURCE_BARRIER> b;
    void use(ID3D12Resource* r, D3D12_RESOURCE_STATES to) {
        D3D12_RESOURCE_BARRIER x;
        if (buffer_transition(r, to, &x)) b.push_back(x);
    }
    void uav(ID3D12Resource* r) {
        count_barriers(kBarrierUav, 1);
        D3D12_RESOURCE_BARRIER x{};
        x.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
        x.UAV.pResource = r;
        b.push_back(x);
    }
    void send(ID3D12GraphicsCommandList* l) {
        if (!b.empty()) l->ResourceBarrier((UINT)b.size(), b.data());
        b.clear();
    }
};

/// (mesh_one) A mesh draw joins the batch, its draw recorded later (mesh_batch_emit): the batch waiting is recorded first when
/// the draw's targets are not its, it holds `most`, or the payload buffer has no room left for the draw's `payload` bytes. x: all
/// but its slot and its records' and payload's pointers in its push block, set here. false: it did not join (no records for its
/// slot), and is drawn on its own
bool mesh_batch_join(MeshMember& x, uint32_t most, uint64_t payload) {
    using namespace Shader::Backend::SPIRV;
    MeshBatch& b = mesh_batch;
    if (!b.m.empty()) {
        const MeshMember& f = b.m.front();
        const bool same = f.g.nrt == x.g.nrt && !std::memcmp(f.g.rtvh, x.g.rtvh, sizeof(D3D12_CPU_DESCRIPTOR_HANDLE) * x.g.nrt) &&
                          (f.g.ds != nullptr) == (x.g.ds != nullptr) && (!x.g.ds || f.bind.dsv.ptr == x.bind.dsv.ptr);
        BatchEnd why = kBatchEnds;
        if (!same) why = kEndTargets;
        else if (b.m.size() >= most) why = kEndFull;
        else if (payload && ((b.payload_used + 255) & ~255ull) + payload > batch_payload_bytes) why = kEndPayload;
        if (why != kBatchEnds) b.end = why, mesh_batch_emit();
    }
    const uint32_t slot = (uint32_t)b.m.size();
    if (!batch_slot(slot)) return false;
    if (!slot) mesh_batch_copies = !list_switches().mesh_direct;
    if (x.indirect && !mesh_batch_copies) mesh_batch_copies = !mesh_counts_ready();
    const uint64_t off = payload ? (b.payload_used + 255) & ~255ull : 0;
    if (payload) b.payload_used = off + payload;
    x.slot = slot;
    uint8_t* w = reinterpret_cast<uint8_t*>(x.push);
    const uint64_t pay = (kBatchViews + kBatchSlots) << 32 | off, rec = (kBatchViews + slot) << 32;
    std::memcpy(w + MESH_FALLBACK_PAYLOAD_PUSH_OFFSET, &pay, 8);
    std::memcpy(w + MESH_FALLBACK_RECORDS_PUSH_OFFSET, &rec, 8);
    b.m.push_back(x);
    mesh_batch_pending = true;
    return true;
}
// ---------------------------------------------------------------- the mesh draws' immediate writes

/// The open list as ID3D12GraphicsCommandList6 (WriteBufferImmediate): asked once a list
ID3D12GraphicsCommandList6* list6(ID3D12GraphicsCommandList* l) {
    static ID3D12GraphicsCommandList* asked = nullptr;
    static Ref<ID3D12GraphicsCommandList6> as6;
    if (l != asked) {
        asked = l;
        if (FAILED(l->QueryInterface(IID_PPV_ARGS(as6.put())))) as6.reset();
    }
    return as6.get();
}

/// (mesh_batch_emit, mesh_one) A mesh draw's header from its template and an indirect draw's {count, 1, 1}'s 1s, written by
/// the command processor with WriteBufferImmediate, all of a batch's in one call: a copy each from the template was a blit
/// (on the B580 about 4 us each, 0.3 ms a frame). Each buffer is in COPY_DEST, as for a copy
struct Immediates {
    D3D12_WRITEBUFFERIMMEDIATE_PARAMETER w[kBatchSlots * (Shader::Backend::SPIRV::MESH_FALLBACK_HEADER_WORDS + 4)];
    UINT n = 0;
    void header(ID3D12Resource* records, bool groups = false) {   // (groups: {0, 1, 1} at kGroupsWord too)
        const D3D12_GPU_VIRTUAL_ADDRESS at = records->GetGPUVirtualAddress();
        for (uint32_t i = 0; i < Shader::Backend::SPIRV::MESH_FALLBACK_HEADER_WORDS; i++) w[n++] = {at + 4 * i, groups && (i == kGroupsWord + 1 || i == kGroupsWord + 2) ? 1 : kHeaderTemplate[i]};
    }
    void ones(ID3D12Resource* ring, uint64_t slot) {   // (the {count, 1, 1} at slot and slot + 12)
        const D3D12_GPU_VIRTUAL_ADDRESS at = ring->GetGPUVirtualAddress() + slot;
        for (const uint64_t o : {4, 8, 16, 20}) w[n++] = {at + o, 1};
    }
    void send(ID3D12GraphicsCommandList* l, bool copy = true) {   // (copy: the list holds a copy from now on, copy_split)
        if (n) list6(l)->WriteBufferImmediate(n, w, nullptr);
        if (n && copy) list_copied();
        n = 0;
    }
};

}  // namespace

bool mesh_batch_pending = false;

// doc: docs/d3d12.md#72-mesh-batches
void mesh_batch_emit() {
    using namespace Shader::Backend::SPIRV;
    if (!mesh_batch_pending) return;
    mesh_batch_pending = false;   // (first: what is recorded below asks for the list)
    MeshBatch& b = mesh_batch;
    std::vector<MeshMember>& ms = b.m;
    const BatchEnd why = b.end;
    b.end = kEndOther;
    ID3D12GraphicsCommandList* l = ms.empty() ? nullptr : cmd();
    if (!l) {
        ms.clear(), b.payload_used = 0;
        return;
    }
    st_batches++, st_batched += (int64_t)ms.size(), st_batch_ends[why]++;
    const MeshCopies copies;
    // (RX_D3D12_MESH_DIRECT) the records and payloads ordered by enhanced barriers alone, on every list the switch is on for: they
    // are written by a stage and read as indirect arguments and through raw views with no copy between, which no state of the
    // legacy barriers allows
    const bool direct = list_switches().mesh_direct;
    constexpr D3D12_BARRIER_SYNC kSyncStages = D3D12_BARRIER_SYNC_COMPUTE_SHADING, kSyncArgs = D3D12_BARRIER_SYNC_EXECUTE_INDIRECT,
                                 kSyncReads = D3D12_BARRIER_SYNC_VERTEX_SHADING;   // (the records' one reader:
    // no wait for the draws' pixels, as gpu/vk/vk_draw.cpp fallback_batch_flush has none)
    constexpr D3D12_BARRIER_ACCESS kStores = D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, kArgs = D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT;
    if (direct) st_batch_direct++;
    static uint64_t run_writes = ~0ull, run_list = ~0ull;
    if (run_writes != gpu_writes) st_batch_runs++;
    if (run_writes != gpu_writes || run_list != flushes) st_batch_list_runs++;
    for (const MeshMember& x : ms) {
        st_batch_indirect += x.indirect;
        for (const Stage& st : x.p->mesh_cs)
            if (st.count[kSampler] || !st.info.texture_descriptors.empty() || !st.info.image_descriptors.empty()) {
                st_batch_samples++;
                break;
            }
    }
    const uint64_t writes_before = gpu_writes;   // (its own copies are not other work's)
    set_heaps(l);
    const bool aside = diag_aside("the mesh fallback: its task and mesh stages");   // (RX_D3D12_GPU_TIMES: as one draw's)
    ID3D12Resource* const payloads = batch_payload.get();
    const auto records = [](const MeshMember& x) { return batch_records[x.slot].get(); };
    bool counts = false, tasks = false;
    for (const MeshMember& x : ms) counts |= x.indirect, tasks |= x.p->mesh_task;
    const bool counted = direct && counts && mesh_counts_ready();   // (the indirect draws' counts by mesh_counts.comp; else copied)
    const bool copied = counts && !counted;
    if (gp_decides()) {   // (RX_D3D12_GP_TABLE=3 and 4: side by side, one member that searches makes them all search)
        bool search = false;
        for (MeshMember& x : ms) {   // (a clean live copy a member bound, written since its push block was made: it searches)
            if (!x.search && list_switches().gp_draws == 0)
                for (const auto& [lo, hi] : x.clean)
                    if (const LiveRange* r = live.holding(lo, hi); r && r->dirty) {
                        x.search = true, gp_rule.searched++, gp_rule.by[kGpBatch]++;
                        break;
                    }
            search |= x.search;
        }
        if (search)
            for (MeshMember& x : ms) {
                if (gp_per_draw(*x.p)) gp_push_search(x.push);   // (3: the pushed bit)
                if (!gp_two(*x.p) || (!x.spipe && !x.scpipe[0] && !x.scpipe[1])) continue;
                // (4: S's pipelines, asked for as it joined: waited for here where not made yet, as a batch leaves no member out;
                // T's where the device refused one, as there is no other)
                if (x.spipe) pipe_wait(*x.spipe);
                if (x.spipe && x.spipe->pso) x.pso = x.spipe->pso.get();
                for (size_t k = 0; k < 2; k++) {
                    if (x.scpipe[k]) pipe_wait(*x.scpipe[k]);
                    if (x.scpipe[k] && x.scpipe[k]->pso) x.cs[k] = x.scpipe[k]->pso.get();
                }
                st_gp_searching++;
            }
    }
    Barriers br;
    // 1. each header from its template (the transitions order it after the last batch's draw of that slot), and an indirect
    // draw's {count, first} as a dispatch's {count, 1, 1}
    for (const MeshMember& x : ms) {
        if (!direct) br.use(records(x), D3D12_RESOURCE_STATE_COPY_DEST);
        if (x.indirect) br.use(x.args, counted ? D3D12_RESOURCE_STATE_UNORDERED_ACCESS : D3D12_RESOURCE_STATE_COPY_SOURCE);
    }
    if (copied) br.use(indirect_args.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    // (the payloads: the last batch's mesh stages on this list read where these task stages write)
    if (!direct && tasks && buffer_state(payloads) == D3D12_RESOURCE_STATE_UNORDERED_ACCESS) br.uav(payloads);
    br.send(l);
    if (direct)   // (the last batch's draws read these records and their arguments, its mesh stages the payloads)
        barrier_global(l, {kSyncStages | kSyncArgs | kSyncReads | D3D12_BARRIER_SYNC_COPY, D3D12_BARRIER_SYNC_COPY,
                           kStores | kArgs | D3D12_BARRIER_ACCESS_COPY_DEST, D3D12_BARRIER_ACCESS_COPY_DEST});
    diag_mesh_step(l, 0, "1a. the transitions before the copies in");   // (RX_D3D12_GPU_TIMES=<presents>,draws: each step timed)
    static Immediates im;
    for (MeshMember& x : ms) {
        im.header(records(x), counted && x.indirect);
        if (!x.indirect || counted) continue;
        x.count_at = indirect_slot();
        im.ones(indirect_args.get(), x.count_at);
        for (const uint64_t at : {x.count_at, x.count_at + 12}) l->CopyBufferRegion(indirect_args.get(), at, x.args, x.arg_off, 4);
    }
    im.send(l, !direct || copied);
    if (!direct || copied) list_copied();
    diag_mesh_step(l, 0, "1b. the headers written, the counts copied in");
    for (const MeshMember& x : ms) {
        if (!direct) br.use(records(x), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        if (x.indirect) br.use(x.args, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);   // (as the pools' views take it)
    }
    if (copied) br.use(indirect_args.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    if (!direct && tasks) br.use(payloads, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    br.send(l);
    if (direct)   // (the stages before it too: an earlier batch's read the payloads these task stages write)
        barrier_global(l, {D3D12_BARRIER_SYNC_COPY | kSyncStages, kSyncStages, D3D12_BARRIER_ACCESS_COPY_DEST | kStores, kStores});
    diag_mesh_step(l, 0, "1c. the transitions after the copies in");
    if (counted) {   // (after what wrote the arguments, a culling dispatch's stores: the barrier above)
        l->SetComputeRootSignature(mesh_counts.root.get());
        set_pso(l, mesh_counts.pso.get());
        for (const MeshMember& x : ms) {
            if (!x.indirect) continue;
            l->SetComputeRootUnorderedAccessView(2, x.args->GetGPUVirtualAddress() + x.arg_off);
            l->SetComputeRootUnorderedAccessView(3, records(x)->GetGPUVirtualAddress());
            l->Dispatch(1, 1, 1);
        }
        l->SetComputeRootSignature(root_compute.get());
        compute_root_at = flushes;
        barrier_global(l, {kSyncStages, kSyncStages | kSyncArgs, kStores, kStores | kArgs});
        diag_mesh_step(l, 0, "1d. the indirect draws' counts");
    }
    if (compute_root_at != flushes) {
        l->SetComputeRootSignature(root_compute.get());
        compute_root_at = flushes;
    }
    if (tasks) {
        // 2. the task stages: each thread that keeps a meshlet takes an index of its member's mesh dispatch in its header, and
        // writes its slot there in its part of the payload buffer's map
        for (const MeshMember& x : ms) {
            if (!x.p->mesh_task) continue;
            set_pso(l, x.cs[0]);
            set_stage_tables(l, true, 0, x.ct[0]);
            l->SetComputeRoot32BitConstants(0, kPushWords, x.push, 0);
            if (counted && x.indirect) {
                l->ExecuteIndirect(groups_signature.get(), 1, records(x), kGroupsWord * 4, nullptr, 0);
            } else if (x.indirect) {
                compute_runtime(l, 0, 0, 0);   // (the counts: the signature's)
                l->ExecuteIndirect(dispatch_signature.get(), 1, indirect_args.get(), x.count_at, nullptr, 0);
            } else {
                compute_runtime(l, x.task_groups, 1, 1);
                l->Dispatch(x.task_groups, 1, 1);
            }
            diag_mesh_step(l, x.p->key, x.indirect ? "2. task stage (indirect)" : "2. task stage");
        }
        // 3. the mesh stages' dispatches, as the task stages counted them (after their payloads and maps: the UAV barrier)
        if (direct) {   // (counted and read in the header itself)
            barrier_global(l, {kSyncStages, kSyncStages | kSyncArgs, kStores, kStores | kArgs});
        } else {
            br.uav(nullptr);
            for (const MeshMember& x : ms)
                if (x.p->mesh_task) br.use(records(x), D3D12_RESOURCE_STATE_COPY_SOURCE);
            br.use(indirect_args.get(), D3D12_RESOURCE_STATE_COPY_DEST);
            br.send(l);
            diag_mesh_step(l, 0, "3a. the UAV barrier and transitions before the counts copied out");
            for (MeshMember& x : ms) {
                if (!x.p->mesh_task) continue;
                x.dispatch_at = indirect_slot();
                for (const uint64_t at : {x.dispatch_at, x.dispatch_at + 12})   // (the runtime data's counts, then the dispatch's)
                    l->CopyBufferRegion(indirect_args.get(), at, records(x), MESH_FALLBACK_DISPATCH_WORD * 4, 12);
            }
            list_copied();
            diag_mesh_step(l, 0, "3b. the mesh dispatches' counts copied out");
            br.use(indirect_args.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
            for (const MeshMember& x : ms)
                if (x.p->mesh_task) br.use(records(x), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            br.send(l);
        }
    }
    // 4. the mesh stages: the workgroups each task stage started, or the draw's
    for (const MeshMember& x : ms) {
        set_pso(l, x.cs[x.p->mesh_task ? 1 : 0]);
        set_stage_tables(l, true, 0, x.ct[x.p->mesh_task ? 1 : 0]);
        l->SetComputeRoot32BitConstants(0, kPushWords, x.push, 0);
        if (direct && (x.p->mesh_task || (counted && x.indirect))) {
            l->ExecuteIndirect(groups_signature.get(), 1, records(x), (x.p->mesh_task ? MESH_FALLBACK_DISPATCH_WORD : kGroupsWord) * 4,
                               nullptr, 0);
        } else if (x.p->mesh_task || x.indirect) {
            compute_runtime(l, 0, 0, 0);
            l->ExecuteIndirect(dispatch_signature.get(), 1, indirect_args.get(), x.p->mesh_task ? x.dispatch_at : x.count_at, nullptr,
                               0);
        } else {
            compute_runtime(l, x.groups, 1, 1);
            l->Dispatch(x.groups, 1, 1);
        }
        diag_mesh_step(l, x.p->key, x.p->mesh_task ? "4. mesh stage (after a task stage)" : x.indirect ? "4. mesh stage (indirect)"
                                                                                                      : "4. mesh stage");
    }
    if (aside) diag_aside_end();
    const bool drawn_aside = diag_aside("the mesh fallback: its draw");
    // 5. the draws' arguments, out of each header once its mesh stage is done with it
    if (direct) {   // (read there; the stages after it too, as the next batch's may come with nothing between)
        barrier_global(l, {kSyncStages, kSyncReads | kSyncStages | kSyncArgs, kStores, kStores | kArgs});
    } else {
        for (const MeshMember& x : ms) br.use(records(x), D3D12_RESOURCE_STATE_COPY_SOURCE);
        br.use(indirect_args.get(), D3D12_RESOURCE_STATE_COPY_DEST);
        br.send(l);
        diag_mesh_step(l, 0, "5a. the transitions before the arguments copied out");
        for (MeshMember& x : ms) {
            x.draw_at = indirect_slot();
            l->CopyBufferRegion(indirect_args.get(), x.draw_at, records(x), MESH_FALLBACK_DRAW_WORD * 4, 16);
        }
        list_copied();
        diag_mesh_step(l, 0, "5b. the draws' arguments copied out");
        br.use(indirect_args.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
        for (const MeshMember& x : ms) br.use(records(x), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        br.send(l);
    }
    // 6. the draws, in the stream's order: the records taken, a vertex each
    if (graphics_root_at != flushes) {
        l->SetGraphicsRootSignature(root_graphics.get());
        graphics_root_at = flushes;
    }
    for (const MeshMember& x : ms) {
        set_pso(l, x.pso);
        set_topology(l, x.topology);
        D3D12_VIEWPORT vp[16];
        targets_set(l, x.bind.s, x.g, x.bind.dsv, vp);
        l->SetGraphicsRoot32BitConstants(0, kPushWords, x.push, 0);
        dxil_spirv_vertex_runtime_data rt{};   // (the records from vertex 0, one instance)
        rt.viewport_width = vp[0].Width;
        rt.viewport_height = vp[0].Height;
        uint32_t words[kRuntimeWords]{};
        std::memcpy(words, &rt, sizeof rt);
        l->SetGraphicsRoot32BitConstants(1, kRuntimeWords, words, 0);
        set_tables(l, false, *x.p, x.gt);
        l->ExecuteIndirect(draw_signature.get(), 1, direct ? records(x) : indirect_args.get(),
                           direct ? MESH_FALLBACK_DRAW_WORD * 4 : x.draw_at, nullptr, 0);
        diag_mesh_step(l, x.p->key, "6. draw");
    }
    if (drawn_aside) diag_aside_end();
    gpu_writes = writes_before, run_writes = gpu_writes, run_list = flushes;
    ms.clear(), b.payload_used = 0;
}

static bool mesh_one(const State& s, const Attachment color[8], const Attachment& depth, const MeshArgs& m) {
    using namespace Shader::Backend::SPIRV;
    static const bool off = env_on("RX_D3D12_NO_MESH");
    if (off) return left(st_other, "RX_D3D12_NO_MESH");
    if (!s.has_prog) return left(st_other, "no program");
    if (m.count_addr) return left(st_other, "a mesh draw with a count (left out, as the Vulkan back end's fallback leaves it)");
    const bool indirect = m.kind != 0;
    if (indirect && !m.indirect) return left(st_other, "an indirect mesh draw with no arguments");
    if (!setup()) return left(st_other, "the draws' setup failed");
    DrawTargets tg;
    if (!draw_targets_or_bare(s, color, depth, &tg)) return left(st_other, "a target there is none of here");
    if (tg.once) return left(st_other, "a mesh draw into a compressed volume");   // (the game has none: its copy back is a draw's)
    if (temporal_on && tg.nrt && tg.ct[0] && tg.ds)   // (as draw_one's)
        temporal_note_scene(tg.ct[0], tg.rtv[0], tg.width, tg.height, tg.ds, tg.ds_level, s.ubo[0][0].addr, s.ubo[0][0].size);
    const Program* p = program_for(s, false, tg.types);
    if (p && program_reading(*p)) program_wait_ahead(*p), p = program_for(s, false, tg.types);   // (read from the cache: cache_read)
    if (!p || p->stages.empty()) return left(st_no_program, "its program does not translate");
    if (!p->mesh || p->mesh_cs.size() != (p->mesh_task ? 2u : 1u)) return left(st_other, "a mesh draw of a program with no mesh stage");
    if (dlog) {
        char b[64];
        snprintf(b, sizeof b, " key %016llx;", (unsigned long long)p->key);
        *dlog += b;
        log_global_memory(*p);
    }
    // its workgroups: a direct draw's count; an indirect one's {count, first} where the GPU wrote them, in a pool opened in place
    const uint32_t capacity = MESH_FALLBACK_CAPACITY;
    const uint32_t groups = indirect ? 0u : (uint32_t)std::clamp(m.y, 0, (int)capacity);
    if (!indirect && !groups) return true;   // (nothing to draw)
    uint64_t arg_off = 0, arg_avail = 0;
    ID3D12Resource* args = indirect ? inplace_buffer(m.indirect, &arg_off, &arg_avail) : nullptr;
    if (indirect && (!args || arg_avail < 8 || (arg_off & 3))) return left(st_other, "its arguments are not in a pool opened in place");
    if (!indirect_ready()) return left(st_other, "no indirect draws here");
    // the pipelines: the task and mesh stages', and the draw's
    D3D_PRIMITIVE_TOPOLOGY topology;
    int drawn_as = p->mesh_prim;
    if (!topology_of(p->mesh_prim, &topology, &drawn_as)) return left(st_other, "its primitive");
    Fixed fx;
    fixed_state(s, drawn_as, -1, tg.rtv, tg.dsv, tg.samples, &fx);
    faces_apart(s, fx);
    const InputLayout no_inputs{};
    // (the three started at once on the workers; the draw left out while they are made, mesh_pipes_ready, and a depth-only draw
    // while its list's colour draw is)
    const MeshRole role = mesh_role(*p, fx, tg, indirect ? m.indirect : 0);
    if (role == MeshRole::DepthOnly && mesh_list_held(m.indirect))
        return left_pending("its list's colour draw is left out", kWorkLeftMesh);
    // (its translation's back half is made on a worker, as a draw's program's: the draw left out meanwhile when may_leave_out
    // says so, its list held as while its pipelines are made; else waited for. Its DXIL is read once it is made)
    if (!program_made(*p)) {
        if (may_leave_out(tg, *p)) {
            if (role == MeshRole::Colour) mesh_list_hold(m.indirect, true);
            return left_pending("its program is being translated", kWorkLeftMesh);
        }
        program_wait_ahead(*p);
    }
    if (p->failed) {   // (a list held for it let go: its colour draw never draws, and before it was held none was)
        if (role == MeshRole::Colour) mesh_list_hold(m.indirect, false);
        return left(st_no_program, "its program does not translate");
    }
    Pipe* pipe = graphics_pipeline(*p, fx, no_inputs, tg.rtv, tg.nrt, tg.dsv, tg.samples);
    Pipe* cpipe[2]{};
    bool fresh[2]{};
    for (size_t k = 0; k < p->mesh_cs.size(); k++) cpipe[k] = stage_pipeline(p->mesh_cs[k], p->key, false, &fresh[k]);
    if (!mesh_pipes_ready(tg, *p, *pipe, cpipe, fresh)) {
        if (role == MeshRole::Colour) mesh_list_hold(m.indirect, true);
        return left_pending("its pipelines are being made", kWorkLeftMesh);
    }
    if (role == MeshRole::Colour) mesh_list_hold(m.indirect, false);
    ID3D12PipelineState* pso = pipe->pso.get();
    if (!pso) return left(st_no_pipeline, "no pipeline");
    ID3D12PipelineState* cs[2]{};
    for (size_t k = 0; k < p->mesh_cs.size(); k++)
        if (!(cs[k] = cpipe[k]->pso.get())) return left(st_no_pipeline, "no pipeline for its task or mesh stage");
    const uint64_t threads = p->mesh_task_threads;
    const uint64_t payload = p->mesh_task ? MeshFallbackPayloadBytes(p->mesh_task_threads, p->mesh_payload_words) : 4;
    if (!fallback_ready(payload)) return left(st_other, "no records or payload buffer");
    // (RX_D3D12_MESH_BATCH: recorded with the mesh draws in a row around it, mesh_batch_join; its part of the batch's payloads
    // made room for before its take, which that may send the list before)
    // (RX_D3D12_GP_TABLE=4: not one whose search did not translate, as another member's search would make it search)
    const uint32_t batch_most = mesh_batch_most();
    const bool writes = batch_most && !mesh_batchable(*p);
    if (writes) st_alone_writes++;
    // (RX_D3D12_MESH_DIRECT: one that writes memory is a batch of its own, recorded at once, the draws around it in others)
    const bool direct = batch_most && list_switches().mesh_direct;
    const bool batchable = batch_most && (!writes || direct) && !(gp_two(*p) && p->search_failed);
    const uint32_t task_groups =
        indirect ? 0u : std::min<uint32_t>(groups, std::max<uint32_t>(1, (uint32_t)(capacity / std::max<uint64_t>(threads, 1))));
    const uint64_t batch_payload_need = batchable ? member_payload(*p, indirect, task_groups) : 0;
    if (batch_payload_need && !batch_payload_ready(batch_payload_need)) return left(st_other, "no payload buffer for a mesh batch");
    // what it takes from the rings: each stage's tables, and the task stage's view of an indirect draw's arguments (it reads the
    // first workgroup there)
    Tables ct[2], gt[2];
    uint64_t input = kNone;
    MeshBounce bounced(*p);
    live_prepare(s, *p, indirect ? m.indirect : 0, indirect ? 8 : 0);
    bool depth_read = false;   // (the draw's fragment stage samples the level of its depth target it tests against: draw_one's)
    const bool taken = take_all([&] {
        for (size_t k = 0; k < p->mesh_cs.size(); k++)
            if (!stage_tables(s, p->mesh_cs[k], &ct[k])) return false;
        draw_depth = depth_read_only_on() ? tg.ds : nullptr, draw_depth_level = tg.ds_level, draw_depth_sampled = false;
        colour_note(tg, fx.blend);   // (its draw's stages: the task and mesh stages are dispatches before it)
        const bool drawn = program_tables(s, *p, gt);
        depth_read = draw_depth && draw_depth_sampled, draw_depth = nullptr;
        if (!drawn) return false;
        input = kNone;
        if (indirect && p->mesh_task) {
            input = views.alloc(1, 1);
            if (input == kNone) return false;
            D3D12_UNORDERED_ACCESS_VIEW_DESC u{};
            ID3D12Resource* from = args;   // (the live copy that holds them, as the draw's count is read: both of one draw's)
            uint64_t at = arg_off;
            live_source(m.indirect, 8, &from, &at);
            u.Format = DXGI_FORMAT_R32_TYPELESS;
            u.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
            u.Buffer.FirstElement = at / 4;
            u.Buffer.NumElements = 2;
            u.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
            view_uav(from, nullptr, &u, view_at(input));
        }
        return true;
    }, bounced.on ? 2 : 0);   // (a copy into a home: the draw on the list after it, as a draw's bounce)
    const uint8_t unbound = colour_taken(p->key, tg);
    if (!taken) return left(st_other, "the rings (views)");
    if (depth_read) {   // (bound read-only: draw_one's; its pipeline as mesh_pipes_ready says, the others made)
        Pipe* ro = read_only_depth_pipe(*p, fx, no_inputs, tg, pipe);
        if (!mesh_pipes_ready(tg, *p, *ro, cpipe, fresh)) {   // (its list held again: let go above, its pipelines made)
            if (role == MeshRole::Colour) mesh_list_hold(m.indirect, true);
            return left_pending("its pipeline is being made", kWorkLeftMesh);
        }
        if (!(pso = ro->pso.get())) return left(st_no_pipeline, "no pipeline");
        pipe = ro;
    }
    // the push block, and the fallback's pointers in it: the draw's first workgroup for the task stage (an indirect draw's: the task
    // stage reads it from its arguments), the payload, the records, an indirect draw's arguments
    uint32_t push[kPushWords];
    bool search = push_block(*p, tg.width, tg.height, push);
    // (RX_D3D12_GP_TABLE=3 and 4: a clean live copy is the pool's bytes, and no member of a batch writes memory
    // (mesh_batchable); a member keeps its clean copies, and mesh_batch_emit makes it search if one is written by the time the
    // batch is recorded. Drawn alone, the push block's look is the last)
    // (RX_D3D12_GP_TABLE=4: S's pipelines, where S's code is not T's. A draw that must search draws with them, made as T's are,
    // mesh_pipes_ready; a member of a batch asks for them too, which another member's search makes search: mesh_batch_emit)
    Pipe* spipe = nullptr;
    Pipe* scpipe[2]{};
    if (gp_two(*p) && (search || batchable)) {
        if (search && p->search_failed) return left(st_no_program, "its search does not translate");
        Pipe* sc[2]{};
        bool sfresh[2]{};
        for (size_t k = 0; k < p->mesh_cs.size(); k++) {
            sc[k] = cpipe[k];
            if (k < p->mesh_cs_search.size()) sc[k] = scpipe[k] = stage_pipeline(p->mesh_cs_search[k], p->key, false, &sfresh[k]);
        }
        if (!p->search.empty()) {
            spipe = graphics_pipeline(*p, fx, no_inputs, tg.rtv, tg.nrt, tg.dsv, tg.samples, true);
            if (depth_read) spipe = read_only_depth_pipe(*p, fx, no_inputs, tg, spipe, true);
        }
        if (search && (spipe || scpipe[0] || scpipe[1])) {
            if (!mesh_pipes_ready(tg, *p, spipe ? *spipe : *pipe, sc, sfresh)) {
                if (role == MeshRole::Colour) mesh_list_hold(m.indirect, true);
                return left_pending("its search's pipelines are being made", kWorkLeftMesh);
            }
            if ((spipe && !spipe->pso) || (scpipe[0] && !scpipe[0]->pso) || (scpipe[1] && !scpipe[1]->pso))
                return left(st_no_pipeline, "no pipeline for its search");
        }
    }
    {
        static_assert(MESH_FALLBACK_PUSH_END <= kPushWords * 4, "the fallback's pointers in the push block");
        uint8_t* b = reinterpret_cast<uint8_t*>(push);
        const uint32_t first = indirect ? 0u : (uint32_t)std::max(m.x, 0);
        const uint64_t pay = kPayloadView << 32, rec = kRecordsView << 32;
        const uint64_t in = input != kNone ? (input + kReservedViews) << 32 : 0;
        std::memcpy(b + MESH_FIRST_PUSH_OFFSET, &first, 4);
        std::memcpy(b + MESH_FALLBACK_PAYLOAD_PUSH_OFFSET, &pay, 8);
        std::memcpy(b + MESH_FALLBACK_RECORDS_PUSH_OFFSET, &rec, 8);
        std::memcpy(b + MESH_FALLBACK_INDIRECT_INPUT_PUSH_OFFSET, &in, 8);
    }
    if (batchable) {   // (its targets in the states its draw takes: else drawn now, its own transitions after its stages)
        static MeshMember x;   // (replay_mu; copied as it joins)
        DrawTargets own;
        x.g = bound_as(tg, unbound, &own);
        const bool ready = targets_ready(x.g, depth, depth_read);
        if (!ready && !writes) st_alone_states++;
        if (ready || (direct && mesh_stages_untextured(*p))) {   // (else their transitions by bind_targets below, the batch waiting
                                                                 // recorded before them)
            x.p = p, x.pso = pso, x.cs[0] = cs[0], x.cs[1] = cs[1], x.topology = topology;
            std::copy(ct, ct + 2, x.ct), std::copy(gt, gt + 2, x.gt);
            std::memcpy(x.push, push, sizeof push);
            x.search = search, x.spipe = spipe, x.scpipe[0] = scpipe[0], x.scpipe[1] = scpipe[1];   // (T's until the batch says)
            x.clean = gp_rule.clean;
            x.indirect = indirect, x.groups = groups, x.task_groups = task_groups;
            x.args = args, x.arg_off = arg_off;
            if (indirect) live_source(m.indirect, 8, &x.args, &x.arg_off);
            D3D12_VIEWPORT unused[16];
            bind_targets(nullptr, s, x.g, depth, unused, depth_read, &x.bind);   // (marked drawn now; bound as it is recorded)
            if (writes) {   // (after all the work before it, which may read or write what its stages write: the game's barriers
                            // order its draws, and a stage of this one runs before its draw)
                ID3D12GraphicsCommandList* l = cmd();
                if (!l) return left(st_other, "no command list");
                uav_barrier(l);
            }
            if (mesh_batch_join(x, writes ? 1 : batch_most, batch_payload_need)) {
                if (writes) mesh_batch_emit(), gpu_writes++, bounced.recorded = true;
                drawn_one();
                st_mesh_fallback++;
                return true;
            }
        }
    }
    if (search && (spipe || scpipe[0] || scpipe[1])) {   // (RX_D3D12_GP_TABLE=4: drawn on its own with S's pipelines, made above)
        if (spipe) pso = spipe->pso.get();
        for (size_t k = 0; k < 2; k++)
            if (scpipe[k]) cs[k] = scpipe[k]->pso.get();
        st_gp_searching++;
    }
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return left(st_other, "no command list");
    const MeshCopies copies;
    set_heaps(l);
    diag_aside("the mesh fallback: its task and mesh stages");   // (RX_D3D12_GPU_TIMES: the halves timed apart)
    ID3D12Resource* const records = fb.records.get();
    ID3D12Resource* const payloads = fb.payload.get();
    // 1. the header from its template (the transition orders it after the last mesh draw's reads)
    buffer_use(l, records, D3D12_RESOURCE_STATE_COPY_DEST);
    static Immediates im;
    im.header(records), im.send(l);
    BarrierBatch bb;
    bb.add(l, records, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.add(l, payloads, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.send(l);
    if (compute_root_at != flushes) {
        l->SetComputeRootSignature(root_compute.get());
        compute_root_at = flushes;
    }
    l->SetComputeRoot32BitConstants(0, kPushWords, push, 0);
    // an indirect draw's {count, first} as a dispatch's {count, 1, 1}
    bool watched = false;
    if (indirect) live_source(m.indirect, 8, &args, &arg_off);
    const auto count_args = [&] {
        if (dlog && !watched) watched = true, args_watch(l, args, arg_off, 8, "mesh draw", m.indirect);
        const uint64_t slot = indirect_slot();
        bb.add(l, args, D3D12_RESOURCE_STATE_COPY_SOURCE);
        bb.add(l, indirect_args.get(), D3D12_RESOURCE_STATE_COPY_DEST);
        bb.send(l);
        for (const uint64_t at : {slot, slot + 12}) l->CopyBufferRegion(indirect_args.get(), at, args, arg_off, 4), list_copied();
        im.ones(indirect_args.get(), slot), im.send(l);
        bb.add(l, indirect_args.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
        bb.add(l, args, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        bb.send(l);
        return slot;
    };
    // 2. the task stage: its workgroups the draw's count; each thread that keeps a meshlet takes an index of the mesh dispatch in
    // the header and writes its slot there in the payload buffer's map
    if (p->mesh_task) {
        set_pso(l, cs[0]);
        set_stage_tables(l, true, 0, ct[0]);
        if (indirect) {
            const uint64_t slot = count_args();
            compute_runtime(l, 0, 0, 0);   // (the counts: the signature's)
            l->ExecuteIndirect(dispatch_signature.get(), 1, indirect_args.get(), slot, nullptr, 0);
        } else {
            const uint32_t n = std::min<uint32_t>(groups, std::max<uint32_t>(1, capacity / p->mesh_task_threads));
            compute_runtime(l, n, 1, 1);
            l->Dispatch(n, 1, 1);
        }
        uav_barrier(l);   // (its payloads and map before the mesh stage reads them)
    }
    // 3. the mesh stage: the workgroups the task stage started (their count in the header), or the draw's
    const size_t mk = p->mesh_task ? 1 : 0;
    set_pso(l, cs[mk]);
    set_stage_tables(l, true, 0, ct[mk]);
    if (p->mesh_task) {
        const uint64_t slot = dispatch_args_from(l, records, MESH_FALLBACK_DISPATCH_WORD * 4);
        compute_runtime(l, 0, 0, 0);
        l->ExecuteIndirect(dispatch_signature.get(), 1, indirect_args.get(), slot, nullptr, 0);
    } else if (indirect) {
        const uint64_t slot = count_args();
        compute_runtime(l, 0, 0, 0);
        l->ExecuteIndirect(dispatch_signature.get(), 1, indirect_args.get(), slot, nullptr, 0);
    } else {
        compute_runtime(l, groups, 1, 1);
        l->Dispatch(groups, 1, 1);
    }
    diag_aside_end();
    diag_aside("the mesh fallback: its draw");
    // 4. the draw: the records taken, a vertex each (its arguments copied out of the header once the mesh stage is done with them)
    const uint64_t draw_slot = indirect_slot();
    bb.add(l, records, D3D12_RESOURCE_STATE_COPY_SOURCE);
    bb.add(l, indirect_args.get(), D3D12_RESOURCE_STATE_COPY_DEST);
    bb.send(l);
    l->CopyBufferRegion(indirect_args.get(), draw_slot, records, MESH_FALLBACK_DRAW_WORD * 4, 16), list_copied();
    bb.add(l, indirect_args.get(), D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    bb.add(l, records, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    bb.send(l);
    if (graphics_root_at != flushes) {
        l->SetGraphicsRootSignature(root_graphics.get());
        graphics_root_at = flushes;
    }
    set_pso(l, pso);
    set_topology(l, topology);
    D3D12_VIEWPORT vp[16];
    DrawTargets own;
    bind_targets(l, s, bound_as(tg, unbound, &own), depth, vp, depth_read);
    l->SetGraphicsRoot32BitConstants(0, kPushWords, push, 0);
    {
        dxil_spirv_vertex_runtime_data rt{};   // (the records from vertex 0, one instance)
        rt.viewport_width = vp[0].Width;
        rt.viewport_height = vp[0].Height;
        uint32_t words[kRuntimeWords]{};
        std::memcpy(words, &rt, sizeof rt);
        l->SetGraphicsRoot32BitConstants(1, kRuntimeWords, words, 0);
    }
    set_tables(l, false, *p, gt);
    l->ExecuteIndirect(draw_signature.get(), 1, indirect_args.get(), draw_slot, nullptr, 0);
    serial_barrier(l);
    diag_aside_end();
    bounced.recorded = true;
    drawn_one();
    st_mesh_fallback++;
    return true;
}

bool draw_mesh(const State& s, const Attachment color[8], const Attachment& depth, const MeshArgs& m) {
    if (!logging_now()) return mesh_one(s, color, depth, m);
    std::string tex;
    dlog = &tex, left_why = nullptr;
    const bool ok = mesh_one(s, color, depth, m);
    dlog = nullptr;
    uint32_t g[2]{};   // (an indirect draw's {count, first} as guest memory holds them now: a GPU pass may write them still)
    if (m.kind != 0 && m.indirect) ub_read(m.indirect, g, sizeof g);
    char head[300];
    if (m.kind != 0)
        snprintf(head, sizeof head, "d3d12: draw %d (mesh): %s; program %llu, kind %d: indirect at %#llx, now %u from %u;",
                 logged_draws++, ok ? "drawn" : left_why ? left_why : "left out", (unsigned long long)s.prog.serial, m.kind,
                 (unsigned long long)m.indirect, g[0], g[1]);
    else
        snprintf(head, sizeof head, "d3d12: draw %d (mesh): %s; program %llu, kind %d: direct %d from %d;", logged_draws++,
                 ok ? "drawn" : left_why ? left_why : "left out", (unsigned long long)s.prog.serial, m.kind, m.y, m.x);
    log_long(head + tex);
    return ok;
}

std::function<void()> draw_log_after() {
    if (args_logged.empty() && !blocks_copied) return nullptr;
    std::vector<ArgsLogged> args = std::move(args_logged);
    args_logged.clear();
    const bool blocks = blocks_copied;
    const int blocks_at = blocks_number;
    std::vector<uint32_t> labels = blocks ? blocks_labels() : std::vector<uint32_t>();
    std::vector<Probe> probes = blocks && probe_seen_map ? blocks_probes() : std::vector<Probe>();
    blocks_copied = false;
    return [args = std::move(args), blocks, blocks_at, labels = std::move(labels), probes = std::move(probes)] {
        if (!probes.empty()) {   // (RX_D3D12_PROBE: each value's threads, range and commonest values)
            std::string w = "d3d12: the logged frame ran: RX_D3D12_PROBE's values, by thread:";
            for (size_t k = 0; k < probes.size(); k++) {
                const Probe& pr = probes[k];
                char t[400];
                if (!pr.kind) {
                    snprintf(t, sizeof t, " %u: not placed;", pr.id);
                    w += t;
                    continue;
                }
                const uint32_t* v = probe_seen_map + (size_t)k * kProbeThreads;
                std::unordered_map<uint32_t, uint32_t> seen;
                size_t threads = 0, finite = 0;
                double sum = 0;
                float lo = INFINITY, hi = -INFINITY;
                int64_t ilo = INT64_MAX, ihi = INT64_MIN;
                for (uint32_t th = 0; th < kProbeThreads; th++) {
                    if (v[th] == kProbeUnset) continue;
                    threads++, seen[v[th]]++;
                    if (pr.kind == 'f') {
                        float f;
                        std::memcpy(&f, &v[th], 4);
                        if (std::isfinite(f)) finite++, sum += f, lo = std::min(lo, f), hi = std::max(hi, f);
                    } else {
                        const int64_t x = pr.kind == 'i' ? (int64_t)(int32_t)v[th] : (int64_t)v[th];
                        ilo = std::min(ilo, x), ihi = std::max(ihi, x);
                    }
                }
                std::vector<std::pair<uint32_t, uint32_t>> most(seen.begin(), seen.end());
                std::sort(most.begin(), most.end(), [](const auto& x, const auto& y) { return x.second > y.second; });
                int at = snprintf(t, sizeof t, " %u (%c): %zu threads", pr.id, pr.kind, threads);
                if (threads && pr.kind == 'f')
                    at += snprintf(t + at, sizeof t - at, ", %zu finite, %g to %g, mean %g", finite, lo, hi, finite ? sum / finite : 0.0);
                else if (threads)
                    at += snprintf(t + at, sizeof t - at, ", %lld to %lld", (long long)ilo, (long long)ihi);
                at += snprintf(t + at, sizeof t - at, ", %zu values; commonest:", seen.size());
                for (size_t m = 0; m < most.size() && m < 6 && at < (int)sizeof t - 40; m++) {
                    float f;
                    std::memcpy(&f, &most[m].first, 4);
                    if (pr.kind == 'f')
                        at += snprintf(t + at, sizeof t - at, " %g x%u", f, most[m].second);
                    else
                        at += snprintf(t + at, sizeof t - at, " %#x x%u", most[m].first, most[m].second);
                }
                w += t, w += ";";
            }
            log_long(w);
        }
        if (blocks) {   // (RX_D3D12_BLOCKS: the counts after the dispatch less those before it)
            const uint32_t* a = blocks_seen_map;
            const uint32_t* b = blocks_seen_map + kBlocksMax;
            std::string w;
            size_t started = 0;
            for (size_t i = 0; i < labels.size() && i < kBlocksCounted; i++) {
                const uint32_t d = b[i] - a[i];
                if (!d) continue;
                started++;
                char t[32];
                snprintf(t, sizeof t, " %u:%u;", labels[i], d);
                w += t;
            }
            std::string widths;
            for (uint32_t k = 0; k < 128; k++) {
                const uint32_t d = b[kBlocksCounted + k] - a[kBlocksCounted + k];
                if (!d) continue;
                char t[48];
                snprintf(t, sizeof t, "%s%u threads at %u lanes", widths.empty() ? "" : ", ", d, k);
                widths += t;
            }
            char h[300];
            snprintf(h, sizeof h,
                     "d3d12: the logged frame ran: program %016llx's work up to %d: waves: %s; the threads that started each block of "
                     "its entry point (label: threads), %zu of its %zu blocks started:",
                     (unsigned long long)blocks_key(), blocks_at, widths.empty() ? "none counted" : widths.c_str(), started,
                     labels.size());
            log_long(std::string(h) + w);
        }
        if (args.empty()) return;
        // (as the GPU read them, where it did; then guest memory's, after the frame)
        std::string line = "d3d12: the logged frame ran: its indirect arguments as read, then in guest memory after it:";
        for (const ArgsLogged& a : args) {
            uint32_t seen[3]{}, now[3]{};
            if (a.slot >= 0) std::memcpy(seen, args_seen_map + (size_t)a.slot * 16, sizeof seen);
            const bool mapped = host->gpu_read(a.addr, now, sizeof now);
            char b[120];
            snprintf(b, sizeof b, " %s %d: %s%u %u %u, %s%u %u %u;", a.what, a.number, a.slot >= 0 ? "" : "(no copy) ", seen[0], seen[1],
                     seen[2], mapped ? "" : "(not mapped) ", now[0], now[1], now[2]);
            line += b;
        }
        log_long(line);
    };
}

bool draw_log_on() { return logging_now(); }
int64_t draw_log_frame() { return log_frame(); }

void left_out(const char* why) { left_count(why); }

void left_out_report() {
    std::sort(left_whys.begin(), left_whys.end(), [](const LeftWhy& a, const LeftWhy& b) { return a.n > b.n; });
    std::string line;
    for (const LeftWhy& x : left_whys) line += (line.empty() ? " " : "; ") + std::to_string(x.n) + ": " + x.why;
    left_whys.clear();
    if (!line.empty()) logf("d3d12: draws and dispatches left out since the last such line, by reason:%s", line.c_str());
}

void draw_log_present(int64_t number, int64_t frame_draws) {
    // (N[:after]: the frame `after` presents (5) past the first with N draws; the first few after a load may not be the game's
    // steady frames yet)
    static const char* e = getenv("RX_D3D12_LOG_DRAWS_BUSY");
    static const int64_t busy = e ? atoll(e) : 0;
    static const int64_t after = e && strchr(e, ':') ? std::max<int64_t>(1, atoll(strchr(e, ':') + 1)) : 5;
    static bool armed;
    if (busy <= 0 || armed || frame_draws < busy || log_frame() >= 0) return;
    armed = true;
    log_at = number + after;
    logf("d3d12: present %lld had %lld draws: the draw log takes the frame after present %lld", (long long)number,
         (long long)frame_draws, (long long)(number + after));
}

void barrier() {
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return;
    count_barriers(kBarrierGameUav, 1);
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
    b.UAV.pResource = nullptr;
    l->ResourceBarrier(1, &b);
}

void draw_stats(int64_t* drawn, int64_t* no_program, int64_t* no_pipeline, int64_t* other) {
    if (drawn) *drawn = st_drawn.load();
    if (no_program) *no_program = st_no_program.load();
    if (no_pipeline) *no_pipeline = st_no_pipeline.load();
    if (other) *other = st_other.load();
}

void draw_counts(int64_t* passes, int64_t* back_bytes) {
    // (those of rings_line's window, which it sets to 0 every few seconds: what grew since the present before, summed)
    static int64_t back = 0, seen = 0;
    const int64_t now = live_back_bytes + st_diffed_bytes;
    back += now >= seen ? now - seen : now, seen = now;
    if (passes) *passes = bound_targets.passes;
    if (back_bytes) *back_bytes = back;
}


/// The shared warp's waits that gave up so far (emit_spirv.h WARP_COUNTER_WAITS, past each records buffer: the stages add to
/// it), logged when they grow, as gpu/vk/vk_draw.cpp fallback_warp_counters: the ballots and shuffles after one may be wrong.
/// Copied out at one present in 600 into the frame's list, read at a later one once the GPU passed what was signaled by then
void fallback_warp_counters(int64_t present) {
    using namespace Shader::Backend::SPIRV;
    if (!fb.records || !MeshFallbackCounters()) return;
    static Ref<ID3D12Resource> seen;
    static const uint32_t* words = nullptr;
    static bool failed = false;
    static uint32_t copied = 0;      // (the buffers of the copy waited for; 0: none)
    static int64_t copied_at = 0;
    static uint64_t value = 0;       // (what the GPU is to pass before the copy is read; 0: its list not signaled yet)
    static uint64_t told = 0;
    if (copied) {
        if (!value && present > copied_at) value = dev.signaled;
        if (!value || dev.fence->GetCompletedValue() < value) return;
        uint64_t waits = 0;
        for (uint32_t k = 0; k < copied; k++) waits += words[(k * WARP_COUNTER_BYTES + WARP_COUNTER_WAITS) / 4];
        copied = 0, value = 0;
        if (waits != told)
            logf("d3d12: the mesh fallback's shared warp: %llu waits for other lanes gave up so far, and the ballots and shuffles "
                 "after them may be wrong (RX_D3D12_MESH_SHARED_WARP=0: the GPU's own waves)", (unsigned long long)waits);
        told = waits;
    }
    if (failed || present % 600 != 300) return;
    if (!seen) {
        D3D12_HEAP_PROPERTIES hp{};
        hp.Type = D3D12_HEAP_TYPE_READBACK;
        D3D12_RESOURCE_DESC rd{};
        rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
        rd.Width = (1 + kBatchSlots) * WARP_COUNTER_BYTES;
        rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
        rd.SampleDesc.Count = 1;
        rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        void* p = nullptr;
        if (FAILED(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                    IID_PPV_ARGS(seen.put()))) ||
            FAILED(seen->Map(0, nullptr, &p))) {
            seen.reset(), failed = true;
            return;
        }
        words = static_cast<const uint32_t*>(p);
        name_object(seen.get(), "the shared warp's counters");
    }
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return;
    const uint64_t at = fallback_records_bytes() - WARP_COUNTER_BYTES;
    const auto copy = [&](ID3D12Resource* r) {
        buffer_use(l, r, D3D12_RESOURCE_STATE_COPY_SOURCE);
        l->CopyBufferRegion(seen.get(), (uint64_t)copied++ * WARP_COUNTER_BYTES, r, at, WARP_COUNTER_BYTES);
    };
    copy(fb.records.get());
    for (uint32_t k = 0; k < batch_slots_made; k++) copy(batch_records[k].get());
    list_copied();
    copied_at = present;
}

void draw_spans(std::vector<VaSpan>& out) {
    const std::pair<ID3D12Resource*, const char*> all[] = {
        {upload_buf.get(), "the upload ring"},          {storage_buf.get(), "the storage ring"},
        {bounce_buf.get(), "the bounce ring"},          {home_buf.get(), "the bounce's homes"},
        {pages_buf.get(), "guest memory's page table"}, {constants_buf.get(), "the attributes' constants"},
        {indirect_args.get(), "the indirect arguments"}, {fb.records.get(), "the mesh draws' records"},
        {fb.payload.get(), "the mesh draws' payloads"}, {fb.consts.get(), "the mesh draws' header"},
        {upload_vram_buf.get(), "the upload ring in VRAM"},
        {blocks_buf.get(), "RX_D3D12_BLOCKS' counts"},   {probe_buf.get(), "RX_D3D12_PROBE's values"},
        {args_seen.get(), "the indirect arguments' copies"}, {shadow_buf.get(), "the homes' shadows"},
        {batch_payload.get(), "the mesh batches' payloads"}};
    for (const auto& [r, what] : all)
        if (r) out.push_back({r->GetGPUVirtualAddress(), r->GetGPUVirtualAddress() + desc_of(r).Width, what});
    for (const Ref<ID3D12Resource>& r : batch_records)   // (RX_D3D12_MESH_BATCH: a slot's)
        if (r) out.push_back({r->GetGPUVirtualAddress(), r->GetGPUVirtualAddress() + desc_of(r.get()).Width, "a mesh batch's records"});
    // (and the shader-visible heaps, by their GPU handles: an address on drivers whose handles are one)
    if (view_gpu.ptr) out.push_back({view_gpu.ptr, view_gpu.ptr + (uint64_t)kViews * view_step, "the shaders' views (its heap)"});
    for (const auto& h : samp_heaps)
        if (h) {
            const uint64_t at = gpu_start(h.get()).ptr;
            out.push_back({at, at + (uint64_t)kSamplers * samp_step, "the shaders' samplers (a heap of them)"});
        }
}

bool own_take(const std::function<bool()>& take) { return setup() && take_all(take); }

bool own_view(D3D12_CPU_DESCRIPTOR_HANDLE* cpu, D3D12_GPU_DESCRIPTOR_HANDLE* gpu) {
    const uint64_t at = views.alloc(1, 1);
    if (at == kNone) return false;
    *cpu = view_at(at), *gpu = view_gpu_at(at);
    return true;
}

bool ranges_in_place(const GuestRange* r, size_t n, D3D12_GPU_VIRTUAL_ADDRESS* va) {
    constexpr D3D12_RESOURCE_STATES kRead = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_INDEX_BUFFER;
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    int64_t mirrored = 0;
    static std::vector<ID3D12Resource*> used;   // (their states after them all: what was left out goes back on the list first)
    used.clear();
    for (size_t i = 0; i < n; i++) {
        va[i] = 0;
        uint64_t at = 0, avail = 0;
        ID3D12Resource* b = inplace_buffer(r[i].addr, &at, &avail);
        if (!b || !r[i].bytes || avail < r[i].bytes || live_over(r[i].addr, r[i].addr + r[i].bytes)) continue;
        ID3D12Resource* const pool = b;
        if (mirrors_wanted()) b = mirror_read(b, r[i].addr - at, r[i].addr + avail, r[i].addr, r[i].addr + r[i].bytes, &mirrored);
        if (b == pool) leave_yield(r[i].addr, r[i].addr + r[i].bytes);
        va[i] = b->GetGPUVirtualAddress() + at;
        used.push_back(b);
    }
    if (!(l = cmd())) return false;
    BarrierBatch bb;
    for (ID3D12Resource* b : used) bb.add(l, b, kRead);
    bb.send(l);
    return true;
}

ID3D12GraphicsCommandList* own_list() {
    ID3D12GraphicsCommandList* l = cmd_direct();
    if (!l) return nullptr;
    ID3D12DescriptorHeap* heaps[2] = {view_heap.get(), samp_heap};
    l->SetDescriptorHeaps(2, heaps);
    return l;
}

void list_state_lost() {
    heaps_set_at = graphics_root_at = compute_root_at = pso_at = topology_at = ~0ull;
    bound_targets.list = ~0ull;
}

/// (the preparation's thread) The compute root signature its pipelines are made with: the draws' setup's, which comes at the
/// game's first frame, waited for once, a minute at most. A --prepare-shaders run has no game and no frame: made here, the
/// graphics one too, as the pipeline store's stamp holds both (roots_hash): with one alone, play would start the store over.
/// null: none, the pipelines left to play
static ID3D12RootSignature* prepare_root() {
    constexpr int kWaits = 600;   // (of 100 ms)
    static bool asked = false;
    ID3D12RootSignature* root = early_root.load(std::memory_order_acquire);
    if (root || asked) return root;
    asked = true;
    if (env_on("LONGSHOT_PREPARE_ONLY")) {
        root_graphics.p = make_root(false);
        root_compute.p = make_root(true);
        if (root_graphics && root_compute) early_root.store(root = root_compute.get(), std::memory_order_release);
        else logf("d3d12: the preparation: no root signature: compute pipelines are left to play");
        return root;
    }
    for (int i = 0; !root && i < kWaits; i++)
        std::this_thread::sleep_for(std::chrono::milliseconds(100)), root = early_root.load(std::memory_order_acquire);
    if (!root) logf("d3d12: the preparation: no draws' setup in a minute: compute pipelines are left to play until it comes");
    return root;
}

static std::atomic<int64_t> prepare_pending{0};   // (pipelines_prepare's started, not yet made: their DXIL's copies held)

void pipelines_prepared() {
    while (prepare_pending.load(std::memory_order_acquire) > 0) std::this_thread::sleep_for(std::chrono::milliseconds(20));
}

// doc: docs/d3d12.md#37-the-pipeline-store
size_t pipelines_prepare(const Program& p) {
    if (p.failed || !(p.compute || p.mesh)) return 0;
    ID3D12RootSignature* root = prepare_root();
    if (!root) return 0;
    size_t n = 0;
    const auto start = [&](const Stage& st) {
        if (st.dxil.empty()) return;
        auto dxil = std::make_shared<const std::vector<uint8_t>>(st.dxil.begin(), st.dxil.end());
        D3D12_COMPUTE_PIPELINE_STATE_DESC d{};
        d.pRootSignature = root;
        d.CS = {dxil->data(), dxil->size()};
        if (pipestore_has(pipe_key(d))) return;   // (as play's compute_pipe_make makes it: the same key)
        // (on the workers, behind the jobs queued: play's urgent ones go first. The idle lane, two at a time, held the
        // preparation to 0.2 programs a second on the A750, its compute pipelines 2 to 19 s each. At most 32 wait, so their
        // copies stay few and the translations still go on: this thread waits meanwhile. Beside a game being played they are the
        // quiet lane's, jobs_quiet_here)
        while (prepare_pending.load(std::memory_order_acquire) >= 32) std::this_thread::sleep_for(std::chrono::milliseconds(20));
        prepare_pending++, n++;
        (void)job_push([d, dxil] {
            Ref<ID3D12PipelineState> pso;
            bool stored = false;
            const int64_t t0 = work_clock();
            const HRESULT hr = make_pipeline(d, pso, &stored);   // (kept in the store; let go here)
            const int64_t ns = work_clock() - t0;
            static std::atomic<int64_t> made{0}, failed{0}, made_ns{0};
            SUCCEEDED(hr) ? made++ : failed++;
            made_ns += ns;
            if (const int64_t m = made.load(); SUCCEEDED(hr) && (m == 1 || m % 100 == 0))
                logf("d3d12: the preparation: %lld compute pipelines made into the pipeline store (%lld failed), %.0f s of the "
                     "driver's compiler on the workers",
                     (long long)m, (long long)failed.load(), (double)made_ns.load() / 1e9);
            prepare_pending--;
        });
    };
    if (p.compute && !p.stages.empty()) start(p.stages[0]);
    if (p.mesh)
        for (const Stage& st : p.mesh_cs) start(st);
    return n;
}

/// (replay_mu) The VRAM the video memory line (d3d_present.cpp) does not count otherwise: the mesh batches' record slots
/// (128 MB each, kept for the run once made) and payload, and the VRAM mirrors of guest memory (RX_D3D12_MIRROR_MB at most)
std::string vram_more_line() {
    char b[200];
    snprintf(b, sizeof b, "mesh batches: %u slots of records, %llu MB, a payload of %llu MB; VRAM mirrors: %llu MB held",
             batch_slots_made, (unsigned long long)(((uint64_t)batch_slots_made * fallback_records_bytes()) >> 20),
             (unsigned long long)(batch_payload_bytes >> 20), (unsigned long long)(mirrors_bytes >> 20));
    return b;
}

namespace {   // (the one targets_set declares it in)

// doc: docs/d3d12.md#43-what-a-draw-sets-again
/// The blend factor a draw sets on the list (OMSetBlendFactor): the state's blend constant, or its alpha in every channel where
/// the colour factors of the targets that blend take the constant's alpha alone. D3D12's colour factor BLEND_FACTOR is the
/// constant's colour, and its alpha there (ALPHA_FACTOR) needs a device feature (d3d_pipeline.cpp blend_factor): NVN's
/// CONSTANT_ALPHA in a colour factor was the whole constant. The title menu's buttons blend white, constant (1, 1, 1, a), by
/// it: solid boxes behind their text where Vulkan has them faded. An alpha factor reads the constant's alpha either way.
/// A draw whose colour factors take both the constant's colour and its alpha: the constant, as before (logged once).
/// RX_D3D12_BLEND_ALPHA_CONSTANT=0: the constant, as before
void blend_factor_of(const State& s, float out[4]) {
    std::memcpy(out, s.blend_color, 16);
    static const bool on = env_int("RX_D3D12_BLEND_ALPHA_CONSTANT", 1) != 0;
    if (!on || !s.color.blend_en) return;
    const auto is_alpha = [](uint32_t f) {
        return f == NVN_BLEND_FUNC_CONSTANT_ALPHA || f == NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_ALPHA;
    };
    const auto is_colour = [](uint32_t f) {
        return f == NVN_BLEND_FUNC_CONSTANT_COLOR || f == NVN_BLEND_FUNC_ONE_MINUS_CONSTANT_COLOR;
    };
    bool alpha = false, colour = false;
    for (int i = 0; i < 8; i++) {
        if (!((s.color.blend_en >> i) & 1)) continue;
        const nvn_blend_st& n = s.blend[i];
        if (n.eq_rgb == NVN_BLEND_EQUATION_MIN || n.eq_rgb == NVN_BLEND_EQUATION_MAX) continue;   // (no factors: blend_desc)
        alpha = alpha || is_alpha(n.src_rgb) || is_alpha(n.dst_rgb);
        colour = colour || is_colour(n.src_rgb) || is_colour(n.dst_rgb);
    }
    if (!alpha) return;
    if (colour) {
        static int told;
        if (told++ < 2) logf("d3d12: draws: a blend takes both the blend constant's colour and its alpha: the colour there");
        return;
    }
    out[0] = out[1] = out[2] = s.blend_color[3];
}

}  // namespace

}  // namespace d3d
