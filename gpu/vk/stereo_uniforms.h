// (longshot) A picture for each eye (vk_stereo.h): the cameras' copies, one for each eye. A draw into the eyes' images reads the left's
// in place of the game's buffer; the right's lies at the same place of the buffer's second half, which the recording's PlaceTable tells
// the recorder. Included by vk_draw.cpp. Which buffers, and what of a copy is moved, are stereo_rules.h's.
// What draw() and its like call here is out of line and asks stereo::on() itself (why: vk_stereo.h).
#pragma once
namespace eyes {
/// A place in the recording's copies (RecordingRes::eye), for each eye
struct Pair {
    VkBuffer buffer = VK_NULL_HANDLE;
    uint64_t at = 0, n = 0;   // (the left's; the right's is kEyeHalf further)
    uint8_t* left = nullptr;
    uint8_t* right = nullptr;
};
/// Whether the draw being made is into the eyes' images, or the dispatch, and the places it is made for: draw() and dispatch() say them,
/// for their own thread
static thread_local bool drawing = false, computing = false;
static thread_local stereo::Apart apart;
/// What a draw's copies were made by: with another of these, the descriptors that name them are made again
struct Stand {
    stereo::Apart apart;
    uint64_t view = 0, written = 0;   // (memory_capture_view, memory_gpu_writes_stamp)
    bool operator==(const Stand&) const = default;
};
static thread_local Stand stand;

/// Room for a copy of n bytes for each eye. false: none, or the recording has as many pairs as its table holds
static bool room(EyeCopies& e, uint64_t n, uint64_t align, Pair& out) {
    if (n > kEyeHalf) return false;
    uint64_t at = (e.used + align - 1) & ~(align - 1);
    if (e.buffers.empty() || at + n > kEyeHalf) {
        const size_t next = e.buffers.empty() ? 0 : e.i + 1;
        if (next == e.buffers.size()) {
            EyeCopies::Buffer b;
            void* mapped = nullptr;
            if (!create_buffer(kEyeHalf * 2, kStreamUse, true, b.buffer, b.alloc, &mapped) || !mapped) {
                if (b.buffer) destroy_buffer(b.buffer, b.alloc);
                return false;
            }
            b.mapped = (uint8_t*)mapped;
            e.buffers.push_back(b);
        }
        e.i = next, e.used = 0, at = 0;
    }
    const EyeCopies::Buffer& b = e.buffers[e.i];
    if (!cur->eye.places.put({(uint64_t)b.buffer, at}, {(uint64_t)b.buffer, at + kEyeHalf})) return false;
    e.used = at + n;
    out = {b.buffer, at, n, b.mapped + at, b.mapped + kEyeHalf + at};
    return true;
}

/// A recording begins: its slot's copies of the last one are done with
[[gnu::noinline]] static void recording_begins(RecordingRes& r) {
    if (stereo::on()) r.eye.i = 0, r.eye.used = 0, r.eye.places.clear();
}
/// Whether b holds this recording's copies (what is in one is never written again in it)
[[gnu::noinline]] static bool owns(VkBuffer b) {
    for (const EyeCopies::Buffer& e : cur->eye.buffers)
        if (e.buffer == b) return true;
    return false;
}

/// What a buffer came to, kept while the recording and what the game wrote to it stand
struct Kept {
    uint64_t addr = 0, size = 0, epoch = 0, view = 0, ub = 0;
    uint32_t scene = 0;   // (the scene's camera it was told by; for one of those, its own number)
    stereo_rules::Kind kind = stereo_rules::Kind::none;
    bool camera = false;
    stereo::Apart apart;
    Pair pair;
};
struct Memo {
    Kept kept[1024];
    uint64_t epoch = 0;
    std::vector<stereo_rules::Scene> scenes;   // (this recording's)
    uint32_t scene = 0;                        // (the newest's number, from 1; 0: the recording before's)
    stereo_rules::Scene now;
    std::vector<float> was, moved;
};

/// The two copies of the buffer bound at a slot (its address and whole size) when it holds the camera; false: both eyes read the game's
static bool copies_of(uint64_t addr, uint64_t whole, int ns, uint32_t slot, uint64_t prog, Pair& out) {
    using namespace stereo_rules;
    auto& count = stereo::counts;
    const Kind kind = maybe(ns, slot, whole);
    if (kind == Kind::none || !addr) return false;
    static thread_local const std::unique_ptr<Memo> memo = std::make_unique<Memo>();
    Memo& m = *memo;
    // (now stays: about once a frame a buffer is asked for before its own recording's scene, the lighting's most of all, and the camera
    // it holds is the one of the recording before. One that holds another matches nothing in it, and is read as it is)
    if (m.epoch != cur->ub_snap_epoch) m.epoch = cur->ub_snap_epoch, m.scenes.clear(), m.scene = 0;
    const uint64_t size = std::min<uint64_t>(whole, dev.props.limits.maxUniformBufferRange) & ~3ull;
    const bool updated = ub_active_may_overlap(addr, size);
    const Kept key{addr, size, m.epoch, memory_capture_view(), updated ? ub_generation() : 0, kind == Kind::scene ? 0 : m.scene, kind, false, apart, {}};
    Kept& k = m.kept[(addr ^ size << 40 ^ (uint64_t)kind << 56) * 0x9E3779B97F4A7C15ull >> 54];
    // (the GPU writes it in this submission or one before: what it will hold is not known here, and both eyes read it as it is. Asked
    // before the copy kept, which may be from before that write: not every write noted is another capture view)
    if (memory_gpu_writes_any() && memory_gpu_written(addr < (1ull << 40) ? addr : host->gpu_guest(addr), size)) {
        static std::atomic<int> told{0};
        if (told++ < 16)
            logf("vk: stereo: program %016llx stage %d c%u (%s, %llu bytes) is written by the GPU: not moved", (unsigned long long)prog, ns, slot,
                 kKindNames[(int)kind], (unsigned long long)size);
        count.gpu_wrote.fetch_add(1, std::memory_order_relaxed);
        k = {};
        return false;
    }
    if (k.addr == key.addr && k.size == key.size && k.epoch == key.epoch && k.view == key.view && k.ub == key.ub && k.kind == kind &&
        (kind == Kind::scene || k.scene == key.scene) && k.apart == key.apart) {
        if (!k.camera) return false;
        if (kind == Kind::scene && k.scene != m.scene) m.scene = k.scene, m.now = m.scenes[k.scene - 1];
        count.again.fetch_add(1, std::memory_order_relaxed);
        return out = k.pair, true;
    }
    k = key;   // (no camera, until it is seen to be one)
    const uint64_t n = size / 4;
    m.was.resize(n);
    if (!ub_read(addr, m.was.data(), size)) return false;
    if (kind == Kind::scene) {
        Scene s;
        if (!scene_of(m.was.data(), n, s) || !stereo::eye_size((uint32_t)s.w, (uint32_t)s.h)) return false;
        m.scenes.push_back(s), m.now = s;
        k.scene = m.scene = (uint32_t)m.scenes.size();
    }
    const Places places = places_of(kind, m.was.data(), n, m.now);
    if (!places.n) return false;
    if (!room(cur->eye, size, std::max<uint64_t>(dev.props.limits.minUniformBufferOffsetAlignment, 16), k.pair)) {
        static std::atomic<int> told{0};
        if (told++ < 4) logf_at(log_warn, "vk: stereo: no room for a camera's copies: both eyes read the game's");
        count.no_room.fetch_add(1, std::memory_order_relaxed);
        return false;
    }
    // (moved in the machine's own memory: the buffer's may be slow to read)
    for (int eye = 0; eye < 2; eye++) {
        m.moved = m.was;
        move(places, m.moved.data(), n, apart.x[eye], m.now.p00);
        std::memcpy(eye ? k.pair.right : k.pair.left, m.moved.data(), size);
    }
    count.made.fetch_add(1, std::memory_order_relaxed);
    k.camera = true;
    return out = k.pair, true;
}

/// For a draw into the eyes' images: the left eye's copy of the uniform buffer at a slot (its address and whole size), its first n
/// bytes, with the mods' constant hooks run on both eyes'. No buffer: the game's own is read
static VkDescriptorBufferInfo uniform(uint64_t addr, uint64_t whole, int ns, uint32_t slot, uint64_t n, uint64_t prog) {
    Pair p;
    if (!(drawing | computing) || !copies_of(addr, whole, ns, slot, prog, p)) return {VK_NULL_HANDLE, 0, 0};
    n = std::min(n, p.n);
    if (const program_hooks::Table* hooks = prog ? program_hooks_now() : nullptr; hooks && hooks->has_constants(prog, slot, n)) [[unlikely]] {
        Pair own;
        if (!room(cur->eye, n, std::max<uint64_t>(dev.props.limits.minUniformBufferOffsetAlignment, 16), own)) return {VK_NULL_HANDLE, 0, 0};
        std::memcpy(own.left, p.left, n), std::memcpy(own.right, p.right, n);
        for (uint8_t* const to : {own.left, own.right}) hooks->patch(prog, slot, to, n, [](uint32_t, float, float) {});
        p = own;
    }
    return {p.buffer, p.at, n};
}

/// uniform_range's answer for a buffer of the game's, made the left eye's copy where there is one
[[gnu::noinline]] static void of_draw(const NvnState& s, const Stage& st, uint32_t index, VkDescriptorBufferInfo& game) {
    // (5: a dispatch's, which may come right after an eyes' draw)
    if (!stereo::on() || index < 3 || index >= 3 + 16 || !(st.nvn_stage == 5 ? computing : drawing)) return;
    const int ns = std::clamp(st.nvn_stage, 0, kNvnStages - 1);
    const nvn_p_bind_buf& u = s.ubo[ns][index - 3];
    if (const VkDescriptorBufferInfo eye = uniform(u.addr, u.size, ns, index, game.range, ub_prog_key); eye.buffer) game = eye;
}

/// Whether a draw's targets are the eyes' images, all of them. One with others among them is drawn as for one eye
static bool targets_are(const Targets& at) {
    int two = 0, one = 0;
    for (int i = 0; i < at.n; i++)
        if (at.color[i]) (at.color[i]->eyes == 2 ? two : one)++;
    if (at.depth) (at.depth->eyes == 2 ? two : one)++;
    if (!two) return false;
    stereo::counts.draws.fetch_add(1, std::memory_order_relaxed);
    if (!one) return true;
    static std::atomic<int> told{0};
    if (told++ < 16)
        logf("vk: stereo: a draw into %d of the eyes' images and %d others (%ux%u, format %d): drawn as for one eye", two, one, at.width, at.height,
             (int)at.color_format[0]);
    stereo::counts.draws_mixed.fetch_add(1, std::memory_order_relaxed);
    return false;
}

/// A draw begins: true, the descriptors kept from the one before are not its own: made for one eye, or for eyes elsewhere, or the
/// copies they name may be old. (A buffer of the game's is bound where it lies, and its descriptor stands through a write)
[[gnu::noinline]] static bool draw_begins(const Targets& at) {
    if (!stereo::on()) return false;
    apart = stereo::apart();
    const Stand now{apart, memory_capture_view(), memory_gpu_writes_stamp()};
    const bool was = std::exchange(drawing, targets_are(at)), stands = std::exchange(stand, now) == now;
    return was != drawing || (drawing && !stands);
}
}  // namespace eyes
