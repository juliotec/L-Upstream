// The buffers of the package's lists and which programs use them (vk_game_lists.h).
#include "vk_game_lists.h"

#include <algorithm>
#include <atomic>
#include <cstring>
#include <mutex>
#include <unordered_map>
#include <vector>

#include "vk_draw.h"
#include "vk_game_renderer.h"
#include "vk_internal.h"
#include "vk_texture.h"
#include "vk_work.h"   // (after the others: counts the commands that do GPU work, for full_barrier)

namespace lsvk {
uint32_t stage_cbuf_word(const NvnState& s, const Stage& st, uint32_t index, uint32_t offset);   // (vk_shader.cpp)

namespace game_lists {
const LsLists* given = nullptr;

namespace {

constexpr uint32_t kBeside = 64;          // (a list's bytes beside its records)
constexpr size_t kMostBuffers = 8;        // (of one list: a game has it at a few addresses, one a frame in flight)
constexpr uint64_t kUnusedFrames = 600;   // (a buffer not used for so long goes to another address)
constexpr uint64_t kRetryFrames = 120;    // (between two tries for memory)

/// The renderer's buffer of a list at one address. There may be none yet (records 0): the game's own is used
struct Buffer {
    uint32_t list;
    uint64_t address, used = 0;
    LsBuffer buffer{};
    uint32_t records = 0, wanted = 0;
    uint64_t retry = 0;
    bool filled = false;
    bool copied = false;   // (a program with no variant draws it: its records are copied to the game's own too)
};
std::mutex mu;
std::vector<Buffer> buffers;
std::unordered_map<uint64_t, LsState> taken_lists;
std::atomic<bool> any_taken{false};   // (once: until then no draw or dispatch takes the lock)

/// FNV-1a, as every key of a program (vk_shader.cpp hash_bytes)
uint64_t hash_bytes(const void* p, size_t n, uint64_t h) {
    for (size_t i = 0; i < n; i++) h = (h ^ static_cast<const uint8_t*>(p)[i]) * 1099511628211ull;
    return h;
}

uint64_t word_pair(const NvnState& s, const Stage& st, uint32_t at) {
    return stage_cbuf_word(s, st, 0, at) | uint64_t{stage_cbuf_word(s, st, 0, at + 4)} << 32;
}
uint64_t skip_of(uint64_t address) { return address & (storage_binding_align() - 1); }

Buffer* find(uint32_t list, uint64_t address) {
    const auto it = std::find_if(buffers.begin(), buffers.end(), [&](const Buffer& b) { return b.list == list && b.address == address; });
    return it == buffers.end() ? nullptr : &*it;
}

/// The one of `address`, or a new one, in the place of the longest unused when there are many. Null: all are in use
Buffer* find_or_add(uint32_t list, uint64_t address, uint64_t frame) {
    if (Buffer* b = find(list, address)) return b;
    Buffer* oldest = nullptr;
    size_t n = 0;
    for (Buffer& b : buffers)
        if (b.list == list && (n++, !oldest || b.used < oldest->used)) oldest = &b;
    if (n < kMostBuffers) return &buffers.emplace_back(Buffer{.list = list, .address = address, .wanted = given->lists[list].records});
    if (frame <= oldest->used + kUnusedFrames) return nullptr;
    game_renderer::free_buffer(oldest->buffer);
    *oldest = Buffer{.list = list, .address = address, .wanted = given->lists[list].records};
    return oldest;
}

void grow(Buffer& b, uint64_t frame) {
    if (b.wanted <= b.records || frame < b.retry) return;
    const LsList& list = given->lists[b.list];
    const uint64_t skip = skip_of(b.address), head = skip + kBeside;
    const uint64_t most = (dev.props.limits.maxStorageBufferRange - head) / list.stride;
    const uint32_t records = static_cast<uint32_t>(std::min<uint64_t>(b.wanted, most));
    if (records <= b.records) return;
    const uint64_t bytes = head + uint64_t{records} * list.stride;
    LsBuffer made = game_renderer::make_buffer(bytes);
    if (!made.buffer) {
        logf("vk: game lists: no memory for %u records of the %s at %#llx: it stays at %u", records, list.name,
             (unsigned long long)b.address, b.records);
        b.retry = frame + kRetryFrames;
        return;
    }
    logf("vk: game lists: the %s at %#llx: %u -> %u records (%.1f MB)", list.name, (unsigned long long)b.address, b.records,
         records, bytes / 1048576.0);
    game_renderer::free_buffer(b.buffer);
    made.skip = skip;
    b.buffer = made, b.records = records;
}

/// The records of a buffer to the game's own, as much as it has room for
struct Copy { VkBuffer from, to; VkBufferCopy region; };
void add_copy(const Buffer& b, std::vector<Copy>& copies) {
    if (!b.records) return;
    const LsList& list = given->lists[b.list];
    const uint64_t at = b.buffer.skip + list.header, bytes = uint64_t{std::min(b.records, list.records)} * list.stride;
    const BufferRef to = gpu_buffer_bind(b.address - b.buffer.skip, at + bytes, true);
    if (to) copies.push_back({game_renderer::handle(b.buffer), to.buffer, {at, to.offset + at, bytes}});
}
void record(VkCommandBuffer cmd, const std::vector<Copy>& copies) {
    if (copies.empty()) return;
    stage_barrier(cmd, VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT, VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT,
                  VK_PIPELINE_STAGE_2_COPY_BIT, VK_ACCESS_2_TRANSFER_READ_BIT, "barrier (game lists)");
    for (const Copy& c : copies) vkCmdCopyBuffer(cmd, c.from, c.to, 1, &c.region);
    stage_barrier(cmd, VK_PIPELINE_STAGE_2_COPY_BIT, VK_ACCESS_2_TRANSFER_WRITE_BIT,
                  VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_ACCESS_2_MEMORY_READ_BIT, "barrier (game lists)");
}

} // namespace

const LsListServices services{
    .take = [](uint64_t address, const LsState* state) {
        std::lock_guard lock(mu);
        taken_lists.insert_or_assign(address, *state);
        any_taken.store(true, std::memory_order_release);
    },
    .leave = [](uint64_t address) {
        if (!any_taken.load(std::memory_order_acquire)) return;
        std::lock_guard lock(mu);
        taken_lists.erase(address);
    },
    .room = [](uint32_t list, uint64_t address) -> LsListRoom {
        std::lock_guard lock(mu);
        const Buffer* const b = find(list, address);
        return b ? LsListRoom{b->buffer, b->records, b->filled} : LsListRoom{};
    },
    .want = [](uint32_t list, uint64_t address, uint32_t records) {
        std::lock_guard lock(mu);
        if (Buffer* const b = find(list, address)) b->wanted = std::max(b->wanted, records);
    },
};

const LsVariant* variant_of(uint64_t code) {
    if (!given) return nullptr;
    const game_shaders::Entry* const e = game_shaders::table().own({code});
    if (!e) return nullptr;
    for (uint32_t i = 0; i < given->variants_n; i++)
        if (given->variants[i].tag && e->tag == given->variants[i].tag) return &given->variants[i];
    return nullptr;
}

uint64_t variant_key(uint64_t stock, bool own_lists) {
    return own_lists ? hash_bytes(given->name, std::strlen(given->name), stock) : stock;
}

uint64_t stamp() {
    if (!given) return 0;
    uint64_t h = variant_key(0);
    const auto add = [&h](const auto&... words) { ((h = hash_bytes(&words, sizeof words, h)), ...); };
    for (uint32_t i = 0; i < given->lists_n; i++) add(given->lists[i].header, given->lists[i].stride, given->lists[i].records);
    for (uint32_t i = 0; i < given->variants_n; i++) {
        const LsVariant& v = given->variants[i];
        if (v.tag) h = hash_bytes(v.tag, std::strlen(v.tag), h);
        for (uint32_t k = 0; k < v.records_n; k++) add(v.records[k]);
        if (v.point) add(*v.point);
    }
    return h;
}

bool taken(uint64_t indirect, LsState& state) {
    if (!indirect || !any_taken.load(std::memory_order_acquire)) return false;
    std::lock_guard lock(mu);
    const auto it = taken_lists.find(indirect);
    if (it == taken_lists.end()) return false;
    return state = it->second, true;
}

bool filled(uint64_t indirect) {
    if (!indirect || !any_taken.load(std::memory_order_acquire)) return false;
    std::lock_guard lock(mu);
    return std::any_of(buffers.begin(), buffers.end(), [indirect](const Buffer& b) { return b.address == indirect && b.filled; });
}

VkDescriptorBufferInfo binding(uint64_t address, uint32_t encoded) {
    constexpr VkDescriptorBufferInfo none{VK_NULL_HANDLE, 0, VK_WHOLE_SIZE};
    if (!address) return none;
    const uint32_t list = Shader::ListStorageList(encoded);
    const uint64_t frame = texture_frame_no() + 1;
    std::lock_guard lock(mu);
    Buffer* const b = encoded & Shader::kListStorageMade ? find_or_add(list, address, frame) : find(list, address);
    if (!b) return none;
    b->used = frame;
    if (encoded & Shader::kListStorageMade) grow(*b, frame);
    return b->buffer.buffer ? VkDescriptorBufferInfo{game_renderer::handle(b->buffer), 0, b->buffer.size} : none;
}

void dispatched(const NvnState& s, const Program& p, const LsVariant& variant, bool by_variant) {
    if (!any_taken.load(std::memory_order_acquire)) return;
    std::lock_guard lock(mu);
    for (uint32_t i = 0; i < variant.records_n; i++)
        if (const LsRecords& use = variant.records[i]; use.stores)
            if (Buffer* const b = find(use.list, word_pair(s, p.stages[0], use.at))) b->filled = by_variant;
}

void copy_out(VkCommandBuffer cmd, const NvnState& s, const Program& p) {
    if (!any_taken.load(std::memory_order_acquire)) return;
    std::vector<Copy> copies;
    {
        std::lock_guard lock(mu);
        for (const auto& d : p.stages[0].info.storage_buffers_descriptors) {
            if (!Shader::IsListStorage(d)) continue;
            const Buffer* const b = find(Shader::ListStorageList(d.cbuf_offset), word_pair(s, p.stages[0], Shader::StorageOffset(d)));
            if (b && b->copied) add_copy(*b, copies);
        }
    }
    record(cmd, copies);
}

void drawn(VkCommandBuffer cmd, uint64_t indirect, const Program& p) {
    for (const Stage& st : p.stages)
        for (const auto& d : st.info.storage_buffers_descriptors)
            if (Shader::IsListStorage(d)) return;
    std::vector<Copy> copies;
    {
        std::lock_guard lock(mu);
        for (Buffer& b : buffers) {
            if (b.address != indirect || b.copied) continue;
            b.copied = true;
            logf("vk: game lists: program %016llx draws the game's own %s at %#llx: it is copied there", (unsigned long long)p.key,
                 given->lists[b.list].name, (unsigned long long)indirect);
            if (b.filled) add_copy(b, copies);
        }
    }
    if (!copies.empty()) end_pass(cmd);   // (a copy cannot be made in a pass)
    record(cmd, copies);
}

} // namespace game_lists
} // namespace lsvk
