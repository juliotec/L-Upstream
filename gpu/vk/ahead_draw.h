// (longshot) RX_VK_DRAW_AHEAD (ahead.h): the packets the helper thread prepares and what draw() takes of them. Included by
// vk_draw.cpp right before draw(), whose lookups it uses
#pragma once
namespace ah {
constexpr uint32_t kRing = 512, kMaxW = 48, kMaxI = 48, kMaxL = 12, kPools = 16;
enum Why { Y_OK, Y_NOPROG, Y_NOLAYOUT, Y_UNSAFE, Y_LIMIT, Y_TEX, Y_BIND, Y_NORT, Y_N };
struct Dw { uint8_t binding, kind, count, first; };   // (kind: 1 uniform, 2 storage, 3 image; first: its first info)
struct Ubo { uint64_t addr; uint32_t n, size; uint8_t w, ns, slot; };   // (n: what is bound of its size)
struct Sync { uint64_t addr, size, off; VkBuffer buf; };
struct Miss { uint32_t handle; uint8_t vt, depth; };
// (a descriptor the render thread fills in: the program's c1, or a driver bank's bytes)
enum : uint64_t { kC1 = 1, kBank = 2 };
struct Special { const Stage* st; const uint8_t* bytes; uint64_t version; uint32_t n; uint8_t kind, bank, stage, w; };
union Info { VkDescriptorBufferInfo b; VkDescriptorImageInfo i; };
static_assert(sizeof(VkDescriptorBufferInfo) == 24 && sizeof(VkDescriptorImageInfo) == 24);
struct alignas(64) Pkt {
    const uint8_t* at; const Program* p; PipeEntry* pe; uint64_t bind_gen;
    uint64_t sig, reg, dgen, sgen, hooks, pack;   // (pack: texture_pack_generation)
    uint64_t stamp, pipe_key, desc_prev, vb_prev;   // (the packets the changes are against)
    uint64_t seq; VkBuffer ib; uint64_t ibo; uint32_t epoch; uint8_t desc_ok, vb_ok, ib_ok, why, by_memory;
    uint8_t n_w, n_d, full, n_ubo, n_touch, n_miss, n_special, n_depth, vb_first, vb_count, n_pool;
    const void* pool[kPools]; uint64_t pool_bytes[kPools];   // (the pools it reads, for sync's entries, and how much of each)
    Dw d[kMaxW];                       // (the changed writes; their infos in dinfo)
    Info dinfo[kMaxI];
    Ubo ubo[kMaxW];
    Texture* touch[kMaxI]; Sync sync[kPools]; Miss miss[kMaxL]; Special special[kMaxL];
    Texture* depth[kMaxL]; const Shader::TextureDescriptor* depth_by[kMaxL];   // (and the descriptor each is read through)
    Texture* tex[kMaxI]; uint8_t n_tex;   // (every texture it samples)
    VkBuffer vb[16]; VkDeviceSize vo[16], vz[16], vs[16];
    Dw w[kMaxW]; Info info[kMaxI];     // (all of them)
    uint32_t n_info; VkPipelineLayout layout;
    AheadReads reads;
};
struct Learn { int kind; uint32_t handle; uint8_t vt, depth, flags; uint32_t ver; uint64_t key; void* a; void* b; void* c; uint32_t id = 0; uint64_t sgen = 0, pack = 0; };   // (1 texture, 2 pipeline)
struct RtPub { uint64_t hash = 0, sig = 0; uint8_t types[8]{}; int n = 0; uint32_t samples = 1; VkFormat f[8]{}; VkFormat depth{}; };
struct Op { uint8_t kind, ns, is_ptr, depth; uint32_t index, used, count, binding; VkImageViewType vt; const Stage* st; const Shader::TextureDescriptor* t; };
struct Recipe { uint64_t key = 0, variant = 0; uint8_t why = 0, odd = 0; bool by_memory = true; std::vector<Op> ops; };   // (by_memory: which variant is drawn may hang on uniform or storage memory)

struct Shared {
    Pkt* ring = nullptr;
    alignas(64) std::atomic<uint64_t> head{0};
    alignas(64) std::atomic<uint64_t> tail{0};
    std::atomic<const uint8_t*> at{nullptr};
    alignas(64) std::atomic<uint64_t> lw{0};
    alignas(64) std::atomic<uint64_t> lr{0};
    Learn learn[4096];
    alignas(64) std::atomic_flag rt_lock = ATOMIC_FLAG_INIT;
    RtPub rts[512];
};
static Shared sh;
static int level = 0;                // (the render thread's, this job's)
static Pkt* now = nullptr;           // (the packet of the draw being made)
static uint64_t next = 1;            // (the render thread's place in the ring)
static uint64_t sig_now = 0, sig_serial = ~0ull;
static const void* sig_state = nullptr;
static uint64_t desc_seq = 0, vb_seq = 0, over_prev = 0;
static bool vb_ours = false;
// (the textures first used in this submission by packets that were not drawn: the helper named them there alone, so the next
// packet drawn with one of them touches it. Touched at once they were uploaded for draws that never came: 2,977 MB on the
// Market route against 40)
static std::vector<Texture*> owed;
static uint32_t owed_epoch = 0;
static uint64_t owed_dgen = 0;
struct RBank { uint64_t version = 0, at = 0, rec = 0; uint32_t n = 0; VkBuffer buf = VK_NULL_HANDLE; };
static RBank rbank[2][kNvnStages];
// counts: the render thread's, then the helper's
struct RCount { int64_t draws, taken, late, skipped, sig, gens, depth, pipe_learn, pipe, desc, full, delta_w, over, vb, vb_full, ib, lead, touch, sync, effects_bad, chk, bad_p, bad_pe, bad_d, bad_vb, gen[6], reads, miss_all, miss_no, why[Y_N], owed; };
constexpr int kOdd = 10;
struct HCount { int64_t draws, behind, jobs, why[Y_N], odd[kOdd], content, gone, stale; };
static RCount c{};
static HCount h{};
static int told = 0;   // (the check's lines so far)

static uint64_t mixh(uint64_t x, uint64_t v) { x = (x ^ v) * 0x9E3779B97F4A7C15ull; return x ^ x >> 32; }
static uint64_t rt_hash(const nvn_p_set_rt& r) {   // (by what the targets are made of, not which they are: the render thread compares the formats it found)
    uint64_t x = mixh(0x51, (uint64_t)r.n);
    auto one = [&](const nvn_tex* t, bool has, const nvn_view& v) {
        x = mixh(x, t ? (uint64_t)t->d.format << 32 | (uint64_t)(uint8_t)t->d.samples << 8 | (uint64_t)(uint8_t)t->d.target : ~0ull);
        x = mixh(x, t && has ? 1ull << 63 | (uint64_t)v.set_format << 16 | (v.set_format ? v.format : 0) : 0);
    };
    for (int i = 0; i < r.n && i < 8; i++) one(r.color[i], r.has_cview[i], r.cview[i]);
    one(r.depth, r.has_dview, r.dview);
    return x | 1;
}
struct Spin {
    std::atomic_flag& f;
    explicit Spin(std::atomic_flag& x) : f(x) { while (f.test_and_set(std::memory_order_acquire)) ahead_pause(); }
    ~Spin() { f.clear(std::memory_order_release); }
};

// ---- the helper ----
struct HBank { uint64_t gen = ~0ull, version = 0, pos = 0; uint32_t n = 0; std::vector<uint8_t> bytes; const uint8_t* ptr = nullptr; };
struct Helper {
    std::unordered_map<const Program*, std::unique_ptr<Recipe>> recipes;
    std::unordered_map<uint64_t, Learn> content;   // (by what a handle names: handle_content)
    const Program* last_p = nullptr;
    Recipe* last_r = nullptr;
    tex_desc_memo::State* tex = new tex_desc_memo::State();
    uint64_t rt_serial = ~0ull;
    bool rt_ok = false;
    RtPub rt;
    Targets at;
    uint64_t seq = 0, desc_last = 0, vb_last = 0;   // (packets are numbered from 1; 0: none)
    uint64_t versions = 0, sgen = 0, pack = 0;   // (pack: the texture_pack_generation `content` is of)
    HBank bank[2][kNvnStages];
    std::vector<uint8_t> bytes = std::vector<uint8_t>(16u << 20);
    uint64_t pos = 0;
};
static Helper* hp = nullptr;

/// The mods' hooks a packet is made against: usable() refuses it once they changed
static uint64_t hooks_generation() {
    const program_hooks::Table* t = program_hooks_now();
    return t ? t->generation : 0;
}
static std::unique_ptr<Recipe> recipe_make(const Program& p) {
    auto r = std::make_unique<Recipe>();
    // (the motion capture reads a captured draw's descriptors where the render thread built them: flow_water; macOS its presence words)
    if (!p.push || p.fallback || p.compute || kMacPaths || temporal_capture_program(p.key)) {
        r->why = Y_UNSAFE, r->odd = 0;
        return r;
    }
    const auto odd = [&](int what) { if (!r->why) r->why = Y_UNSAFE, r->odd = (uint8_t)what; };   // (why it is left alone: kOdd)
    uint32_t binding = 0, infos = 0;
    bool by_memory = false;
    for (const Stage& st : p.stages) {
        const Shader::Info& info = st.info;
        const int ns = st.nvn_stage;
        if (ns == 5 || ns < 0 || ns >= 8) odd(1);
        if (!info.texture_buffer_descriptors.empty() || !info.image_buffer_descriptors.empty()) odd(2);
        if (!info.image_descriptors.empty()) odd(3);
        for (const auto& d : info.constant_buffer_descriptors) {
            uint32_t used = d.index < Shader::Info::MAX_CBUFS ? info.constant_buffer_used_sizes[d.index] : 0;
            if (info.uses_global_memory)
                for (const auto& b : info.storage_buffers_descriptors)
                    if (b.cbuf_index == d.index) used = std::max(used, Shader::StorageOffset(b) + b.count * 16u);
            if (d.count != 1 || d.index >= 19) odd(4);
            r->ops.push_back({1, (uint8_t)ns, 0, 0, d.index, used, d.count, binding++, {}, &st, nullptr}), infos += d.count;
        }
        for (const auto& d : info.storage_buffers_descriptors) {
            if (d.is_written) odd(5);
            if (Shader::IsListStorage(d) || (d.cbuf_index == 0 && d.cbuf_offset == 0xff0)) odd(6);
            for (uint32_t k = 0; k < d.count; k++)
                if (!tex_desc_memo::c0_ssbo_can_read(ns, d.cbuf_index, d.cbuf_offset + k * 16)) odd(7);
            r->ops.push_back({2, (uint8_t)ns, 0, 0, d.cbuf_offset, 0, d.count, binding++, {}, &st, nullptr}), infos += d.count;
        }
        const bool frag = st.vk_stage == VK_SHADER_STAGE_FRAGMENT_BIT, sb = frag && !info.storage_buffers_descriptors.empty();
        for (const auto& d : info.texture_descriptors) {
            uint8_t ptr = 0;
            for (uint32_t k = 0; k < d.count && k < 8; k++)
                if (frag && (d.handle_is_pointer_word || (sb && handle_is_storage_pointer(info, d, k)))) ptr |= (uint8_t)(1u << k);
            if (d.handle_program != ~0U && d.count > 1) odd(8);
            if (d.count > 8) odd(9);
            by_memory |= d.handle_program != ~0U || d.cbuf_index != 2 || (d.has_secondary && d.secondary_cbuf_index != 2);   // (as answer_stage_mask)
            r->ops.push_back({(uint8_t)(tex_desc_memo::c2_can_read(ns, d) ? 3 : 4), (uint8_t)ns, ptr, (uint8_t)d.is_depth, 0, 0, d.count, binding++, view_type(d.type), &st, &d}), infos += d.count;
        }
    }
    if (!r->why) r->by_memory = by_memory;
    if (!r->why && (binding > kMaxW || infos > kMaxI)) r->why = Y_LIMIT;
    return r;
}
static uint64_t hash_words(uint64_t x, const void* p, size_t n) {
    for (size_t i = 0; i + 4 <= n; i += 4) {
        uint32_t v;
        std::memcpy(&v, (const char*)p + i, 4), x = mixh(x, v);
    }
    return x;
}
/// What a handle names, not its number: the game gives its render targets new numbers every frame (0: nothing registered)
static uint64_t handle_content(uint32_t handle, uint32_t vt, uint32_t depth) {
    nvn_tex t;
    nvn_view v;
    bool has = false;
    if (!texture_of((int)(handle & 0xFFFFF), &t, &v, &has)) return 0;
    uint64_t x = mixh(hash_words(mixh(0x77, t.gpu), &t.d, sizeof t.d), (uint64_t)(handle >> 20) << 16 | vt << 8 | depth << 1 | (has ? 1 : 0));
    if (has) x = mixh(mixh(x, (uint64_t)v.stencil << 5 | (uint64_t)v.set_levels << 4 | (uint64_t)v.set_layers << 3 | (uint64_t)v.set_format << 2 | (uint64_t)v.set_target << 1 | (uint64_t)v.set_swizzle),
                      mixh((uint64_t)v.base_level << 48 | (uint64_t)v.nlevels << 40 | (uint64_t)v.target << 32 | (uint64_t)v.min_layer << 16 | v.nlayers,
                           (uint64_t)v.format << 32 | (uint32_t)v.swz[0] << 24 | (uint32_t)v.swz[1] << 16 | (uint32_t)v.swz[2] << 8 | v.swz[3]));
    return x | 1;
}
static bool by_content(Helper& H, uint32_t handle, uint32_t vt, uint32_t depth, uint64_t dgen) {
    // (a pack's image came or went since H.pack was read: the table is of the images now, and `content` may name one before)
    if (!handle || H.tex->pack_gen != H.pack) return false;
    const uint32_t ver = texture_slot_version((int)(handle & 0xFFFFF));
    const uint64_t x = handle_content(handle, vt, depth);
    const auto it = x ? H.content.find(x) : H.content.end();
    if (it == H.content.end()) return false;
    const Learn& l = it->second;
    if (l.key != dgen && !texture_still_resolved(l.id, l.key, dgen)) return H.content.erase(it), false;
    tex_desc_memo::store(*H.tex, handle, (VkImageViewType)vt, depth, true, (VkSampler)l.a, (VkImageView)l.b, (Texture*)l.c, (l.flags & 2) != 0, dgen, ver, 0);
    h.content++;
    return true;
}
static void learn_drain(Helper& H) {
    uint64_t r = sh.lr.load(std::memory_order_relaxed);
    const uint64_t w = sh.lw.load(std::memory_order_acquire);
    if (r == w) return;
    for (; r != w; r++) {
        const Learn& l = sh.learn[r & 4095];
        if (l.kind == 2) {
            pipe_fast_tls().mine[l.key] = (PipeEntry*)l.a;
            continue;
        }
        if (l.sgen != H.sgen) continue;   // (its sampler may be retired or registered anew since)
        if (l.pack != H.pack) continue;   // (its view may be of a pack's image that went since)
        if (!l.handle) {
            H.tex->zero_sampler[l.depth] = (VkSampler)l.a;
            continue;
        }
        // (taught before textures went, and gone with them: store() would read its number from freed memory)
        if (const uint64_t dg = texture_destroy_generation(); l.c && l.key != dg && !texture_still_resolved(l.id, l.key, dg)) {
            h.gone++;
            continue;
        }
        // (taught of what its slot held then: the slot registered anew since names another texture, and the old one must not be kept
        // as that one's. Read again after handle_content, which reads the slot as it is now)
        const int slot = (int)(l.handle & 0xFFFFF);
        if (texture_slot_version(slot) != l.ver) {
            h.stale++;
            continue;
        }
        if (!(l.flags & 1) && l.id)
            if (const uint64_t x = handle_content(l.handle, l.vt, l.depth); x && texture_slot_version(slot) == l.ver) H.content[x] = l;
        tex_desc_memo::store(*H.tex, l.handle, (VkImageViewType)l.vt, l.depth, true, (VkSampler)l.a, l.flags & 1 ? VK_NULL_HANDLE : (VkImageView)l.b,
                             l.flags & 1 ? nullptr : (Texture*)l.c, (l.flags & 2) != 0, l.key, l.ver, 0);   // (epoch 0: its next use is told to the render thread)
    }
    sh.lr.store(r, std::memory_order_release);
}
static bool bank_info(Helper& H, Pkt& k, const NvnState& s, const Op& o, uint32_t wi, VkDescriptorBufferInfo& out) {
    const int b = o.index == 2;
    const uint32_t n = std::clamp<uint32_t>((o.used + 15) & ~15u, 16, 0xA00);
    HBank& k0 = H.bank[b][o.ns];
    const uint64_t gen = b ? s.tex_gen[o.ns] : s.ssbo_gen[o.ns];
    if (k0.gen != gen || k0.n < n || !k0.ptr) {
        uint8_t tmp[0xA00];
        driver_bank_fill(s, (int)o.index, o.ns, tmp, n);
        if (k0.ptr && k0.bytes.size() >= n && !std::memcmp(k0.bytes.data(), tmp, n)) k0.gen = gen, k0.n = n;
        else k0.bytes.assign(tmp, tmp + n), k0.gen = gen, k0.n = n, k0.version = ++H.versions, k0.ptr = nullptr;
    }
    if (!k0.ptr || H.pos - k0.pos > H.bytes.size() / 2) {   // (kept where the render thread can still read it)
        if (H.pos % H.bytes.size() + 0xA00 > H.bytes.size()) H.pos += H.bytes.size() - H.pos % H.bytes.size();
        uint8_t* to = H.bytes.data() + H.pos % H.bytes.size();
        std::memcpy(to, k0.bytes.data(), k0.bytes.size());
        k0.ptr = to, k0.pos = H.pos, H.pos += (k0.bytes.size() + 63) & ~63ull;
    }
    if (k.n_special >= kMaxL) return false;
    k.special[k.n_special++] = {o.st, k0.ptr, k0.version, n, (uint8_t)kBank, (uint8_t)b, o.ns, (uint8_t)wi};
    out = {(VkBuffer)(uintptr_t)kBank, k0.version, n};
    return true;
}
static bool hbind(Helper&, Pkt& k, uint64_t addr, uint64_t n, VkBuffer& b, uint64_t& off) {
    const void* pool;
    if (!ahead_bind(addr, n, &b, &off, &pool)) return false;
    for (int i = 0; i < k.n_pool; i++)
        if (k.pool[i] == pool) return k.pool_bytes[i] += n, true;
    if (k.n_pool >= kPools) return false;
    k.sync[k.n_pool] = {addr, n, off, b}, k.pool_bytes[k.n_pool] = n, k.pool[k.n_pool++] = pool;
    return true;
}
/// What a texture's first use is counted in: a submission's part, until a texture goes (the packets made before are refused then, and
/// the first uses they named with them, so each is named again). Never 0: never used
static uint32_t use_key(uint32_t epoch, uint64_t dgen) { return (uint32_t)mixh(mixh(0x75, epoch), dgen) | 1; }
static int descriptors(Helper& H, Pkt& k, const NvnState& s, const Program& p) {
    if (H.last_p != &p) {
        auto& r = H.recipes[&p];
        if (!r || r->key != p.key || r->variant != p.variant) {   // (a program made where another was)
            if (!p.layout) return Y_NOLAYOUT;
            r = recipe_make(p), r->key = p.key, r->variant = p.variant;
        }
        H.last_p = &p, H.last_r = r.get();
    }
    const Recipe& r = *H.last_r;
    k.by_memory = r.by_memory;
    if (r.why) return h.odd[r.odd]++, r.why;
    // (a mod scales constants of this program, as its hooks are now: bind_desc patches them for the render thread's draws)
    if (const program_hooks::Table* t = program_hooks_now(); t && !t->constants.empty()) [[unlikely]]
        if (t->has_constants(p.key)) return h.odd[0]++, Y_UNSAFE;
    k.reads.n = 0, k.reads.over = false;
    struct Reads { Reads(AheadReads* x) { ahead_reads = x; } ~Reads() { ahead_reads = nullptr; } } reads(&k.reads);   // (handles found through memory: from where)
    uint32_t ni = 0, wi = 0;
    const uint32_t use = use_key(k.epoch, k.dgen);
    int why = Y_OK;
    const uint32_t ualign = (uint32_t)std::max<uint64_t>(dev.props.limits.minUniformBufferOffsetAlignment, 16);
    const uint64_t salign = storage_binding_align();
    static const bool snapshot = ub_snapshot_wanted();
    const VkDescriptorBufferInfo none = dev.null_descriptor ? VkDescriptorBufferInfo{VK_NULL_HANDLE, 0, VK_WHOLE_SIZE} : VkDescriptorBufferInfo{zero_buffer, 0, 16};
    for (const Op& o : r.ops) {
        k.w[wi] = {(uint8_t)o.binding, (uint8_t)std::min<int>(o.kind, 3), (uint8_t)o.count, (uint8_t)ni};
        if (o.kind == 1) {
            VkDescriptorBufferInfo& b = k.info[ni++].b;
            b = {VK_NULL_HANDLE, 0, VK_WHOLE_SIZE};
            if (o.index == 0 || o.index == 2) {
                if (!bank_info(H, k, s, o, wi, b)) return Y_LIMIT;
            } else if (o.index == 1) {
                if (k.n_special >= kMaxL) return Y_LIMIT;
                const uint32_t n = (uint32_t)std::max<uint64_t>((o.st->c1.size() + 15) & ~15ull, 16);
                k.special[k.n_special++] = {o.st, nullptr, 0, n, (uint8_t)kC1, 0, o.ns, (uint8_t)wi};
                b = {(VkBuffer)(uintptr_t)kC1, (uint64_t)(uintptr_t)o.st, n};
            } else {
                const nvn_p_bind_buf& u = s.ubo[o.ns][o.index - 3];
                if (u.addr && snapshot) {   // (ub_snapshot: the contents as they are at the draw go into the stream: the render thread's)
                    why = Y_BIND;
                } else if (u.addr) {
                    const uint64_t want = o.used ? std::max<uint64_t>(o.used, 16) : std::max<uint64_t>(u.size, 16);
                    const uint64_t n = std::min<uint64_t>(std::min<uint64_t>(want, u.size ? std::max<uint64_t>(u.size, 16) : want), dev.props.limits.maxUniformBufferRange);
                    VkBuffer bf = VK_NULL_HANDLE;
                    uint64_t off = 0;
                    if (!hbind(H, k, u.addr, n, bf, off) || (off & (ualign - 1))) why = Y_BIND;
                    b = {bf, off, n};
                    k.ubo[k.n_ubo++] = {u.addr, (uint32_t)n, (uint32_t)u.size, (uint8_t)wi, (uint8_t)o.ns, (uint8_t)o.index};
                }
            }
        } else if (o.kind == 2) {
            for (uint32_t i = 0; i < o.count; i++) {
                uint64_t addr, size;
                tex_desc_memo::c0_ssbo_read(s, o.ns, o.index + i * 16, &addr, &size);
                VkDescriptorBufferInfo& b = k.info[ni++].b;
                b = none;
                if (!addr) continue;
                if (!size || size > (256ull << 20)) {
                    why = Y_BIND;
                    continue;
                }
                const uint64_t base = addr & ~(salign - 1), n = std::max<uint64_t>(((size + (addr - base)) + 3) & ~3ull, 16);
                VkBuffer bf = VK_NULL_HANDLE;
                uint64_t off = 0;
                if (!hbind(H, k, base, n, bf, off)) why = Y_BIND;
                b = {bf, off, n};
            }
        } else {
            const VkImageView dummy = o.depth ? dummies.depth_view[(int)o.vt] : dummies.view[(int)o.vt];
            for (uint32_t i = 0; i < o.count; i++) {
                const uint32_t handle = o.is_ptr >> i & 1 ? 0u : o.kind == 3 ? tex_desc_memo::c2_handle_of(s, o.ns, *o.t, i) : handle_of(s, *o.st, *o.t, i);
                tex_desc_memo::HitResult hr{};
                const uint32_t at = ni++;
                auto touch = [&](tex_desc_memo::State&, tex_desc_memo::Entry& e, uint32_t ep, bool) { e.tex_epoch = ep, k.touch[k.n_touch++] = e.tex; };
                const auto look = [&] {
                    return tex_desc_memo::lookup<false>(*H.tex, handle, o.vt, o.depth, true, use, k.dgen, tex_desc_exact_stale, dummy, hr, texture_still_resolved,
                                           [](bool) { return (VkSampler)VK_NULL_HANDLE; }, touch, texture_slot_version);
                };
                if (!look() && !(by_content(H, handle, (uint32_t)o.vt, o.depth, k.dgen) && look())) {
                    why = Y_TEX;
                    if (k.n_miss < kMaxL) k.miss[k.n_miss++] = {handle, (uint8_t)o.vt, o.depth};
                    continue;
                }
                k.info[at].i = hr.img;
                if (hr.tex) k.tex[k.n_tex++] = hr.tex;
                if (hr.depth_tex) {
                    if (k.n_depth >= kMaxL) why = Y_LIMIT;
                    else k.depth_by[k.n_depth] = o.t, k.depth[k.n_depth++] = hr.depth_tex;
                }
                if (draw_overhead_lean::image_unbindable(hr.img, dev.null_descriptor)) why = Y_UNSAFE;
            }
        }
        wi++;
    }
    k.n_w = (uint8_t)wi, k.n_info = ni, k.layout = p.layout;
    if (k.reads.over && !why) why = Y_LIMIT;
    if (why) return why;
    const Pkt* q = H.desc_last && H.seq - H.desc_last < kRing - 2 ? &sh.ring[H.desc_last % kRing] : nullptr;
    k.full = !(q && q->layout == k.layout && q->n_w == k.n_w && q->n_info == ni);
    k.desc_prev = H.desc_last, k.n_d = 0;
    if (!k.full) {
        uint32_t di = 0;
        for (uint32_t w = 0; w < wi; w++) {
            const Dw& x = k.w[w];
            if (!std::memcmp(&k.info[x.first], &q->info[x.first], x.count * sizeof(Info))) continue;
            k.d[k.n_d++] = {(uint8_t)w, x.kind, x.count, (uint8_t)di};
            std::memcpy(&k.dinfo[di], &k.info[x.first], x.count * sizeof(Info)), di += x.count;
        }
    }
    return Y_OK;
}
static bool vertices(Helper& H, Pkt& k, const NvnState& s) {
    for (uint32_t b = 0; b < 16; b++) {
        k.vb[b] = zero_buffer, k.vo[b] = 0, k.vz[b] = 65536, k.vs[b] = 0;
        if (b == 15 || !s.vbuf[b].address) continue;
        uint64_t off;
        VkBuffer bf;
        if (!hbind(H, k, s.vbuf[b].address, std::max<uint64_t>(s.vbuf[b].size, 1), bf, off)) return false;
        k.vb[b] = bf, k.vo[b] = off, k.vz[b] = s.vbuf[b].size ? s.vbuf[b].size : VK_WHOLE_SIZE, k.vs[b] = s.vstream[b].stride;
    }
    const Pkt* q = H.vb_last && H.seq - H.vb_last < kRing - 2 ? &sh.ring[H.vb_last % kRing] : nullptr;
    int lo = 0, hi = 15;
    if (q) {
        const auto same = [&](int i) { return k.vb[i] == q->vb[i] && k.vo[i] == q->vo[i] && k.vz[i] == q->vz[i] && k.vs[i] == q->vs[i]; };
        while (lo < 16 && same(lo)) lo++;
        while (hi > lo && same(hi)) hi--;
    }
    k.vb_prev = q ? H.vb_last : 0;
    k.vb_first = (uint8_t)lo, k.vb_count = (uint8_t)(lo < 16 ? hi - lo + 1 : 0);
    return true;
}

// ---- the render thread ----
static void teach(const Learn& l) {
    const uint64_t w = sh.lw.load(std::memory_order_relaxed);
    if (w - sh.lr.load(std::memory_order_acquire) >= 4096) return;
    sh.learn[w & 4095] = l;
    sh.lw.store(w + 1, std::memory_order_release);
}
static void owed_sync() {
    const uint32_t ep = texture_epoch();
    const uint64_t dg = texture_destroy_generation();
    if (owed_epoch != ep || owed_dgen != dg) owed.clear(), owed_epoch = ep, owed_dgen = dg;   // (a new submission names them again; one may be gone)
}
static bool touch_for_draw(Texture* t, uint64_t dgen) {
    upload_defer_ok = true;
    if (!texture_touch_quick(t, true)) texture_touch(t, true);
    upload_defer_ok = false;
    return texture_destroy_generation() == dgen;
}
/// A packet that is not drawn: its textures' first uses are left to the next one that samples them
static void skipped(Pkt& k) {
    c.skipped++;
    if (!k.n_touch) return;
    owed_sync();
    if (k.dgen == owed_dgen && k.epoch == owed_epoch) owed.insert(owed.end(), k.touch, k.touch + k.n_touch), c.owed += k.n_touch;
    k.n_touch = 0;
}
/// What the helper left for this thread: the textures used first in this submission, the pools not copied in yet. False: the
/// packet is not right any more
static bool effects(Pkt& k) {
    bool ok = true;
    const uint64_t d0 = texture_destroy_generation();
    owed_sync();
    if (!owed.empty() && k.desc_ok) [[unlikely]]
        for (int i = 0; i < k.n_tex && ok; i++)
            if (const auto it = std::find(owed.begin(), owed.end(), k.tex[i]); it != owed.end()) {
                std::erase(owed, k.tex[i]);
                ok = touch_for_draw(k.tex[i], d0);
            }
    for (int i = 0; i < k.n_touch && ok; i++) ok = touch_for_draw(k.touch[i], d0);
    c.touch += k.n_touch, k.n_touch = 0;
    if (!ahead_pools_ready(k.pool, k.pool_bytes, k.n_pool)) [[unlikely]] {
        for (int i = 0; i < k.n_pool; i++) {
            const BufferRef b = gpu_buffer_bind(k.sync[i].addr, k.sync[i].size, false);
            if (b.buffer != k.sync[i].buf || b.offset != k.sync[i].off) ok = false;
        }
        c.sync++;
    }
    c.effects_bad += !ok;
    return ok;
}
static void targets_seen(const NvnState& s, const Targets& at) {
    if (sig_serial == s.rt_serial && sig_state == &s) return;
    sig_serial = s.rt_serial, sig_state = &s;
    RtPub r;
    r.hash = rt_hash(s.rt), r.n = at.n, r.samples = (uint32_t)at.samples, r.depth = at.depth_format;
    color_types_of(at, r.types);
    uint64_t v, x = mixh(mixh(7, (uint64_t)at.n << 32 | (uint32_t)at.samples), (uint64_t)at.depth_format);
    for (int i = 0; i < 8; i++) r.f[i] = at.color_format[i], x = mixh(x, (uint64_t)at.color_format[i]);
    std::memcpy(&v, r.types, 8), r.sig = sig_now = mixh(x, v);
    RtPub& to = sh.rts[(r.hash >> 20) & 511];
    if (to.hash == r.hash && to.sig == r.sig) return;
    Spin lk(sh.rt_lock);
    to = r;
}
static bool usable(Pkt& k, const NvnState& s, const Targets& at) {   // (its descriptors and buffers)
    if (memory_tail_open()) return c.gens++, c.gen[5]++, false;   // (async DLSS: the frame's tail binds copies, which the helper does not know)
    if (k.hooks != hooks_generation()) return c.gens++, c.gen[5]++, false;
    if (k.pack != texture_pack_generation()) return c.gens++, c.gen[5]++, false;   // (a pack's image, a recolour's, came or went)
    const int g = k.reg != registrations_generation() || k.sgen != sampler_registrations_generation() ? 0 : k.epoch != texture_epoch() ? 1 : k.bind_gen != s.bind_gen ? 2
                  : k.stamp != ahead_ident.load(std::memory_order_relaxed) ? 3 : k.dgen != texture_destroy_generation() ? 4 : -1;
    if (g >= 0) return c.gens++, c.gen[g]++, false;
    if (!effects(k) || k.pack != texture_pack_generation() || k.dgen != texture_destroy_generation() || k.stamp != ahead_ident.load(std::memory_order_relaxed)) return c.gens++, c.gen[5]++, false;
    for (int i = 0; i < k.n_depth; i++)
        if (k.depth[i] == at.depth && depth_writes_enabled(s, at)) return c.depth++, false;   // (read only: both as the packet has it)
    if (k.desc_ok)
        for (int i = 0; i < k.reads.n; i++)
            if (ub_active_may_overlap(k.reads.r[i].at, k.reads.r[i].n) && ahead_updated(k.reads.r[i].at, k.reads.r[i].n)) return c.reads++, false;
    return true;
}
static void resolve(const Special& x, VkDescriptorBufferInfo& b) {
    const uint64_t align = std::max<uint64_t>(dev.props.limits.minUniformBufferOffsetAlignment, 16);
    if (x.kind == kC1) {
        const uintptr_t key = (uintptr_t)x.st;
        if (auto it = cur->c1_at.find(key); it != cur->c1_at.end()) {
            b = {it->second.first, it->second.second, x.n};
            return;
        }
        const uint64_t at = stream_alloc(x.n, align);
        if (at == UINT64_MAX) return;
        std::memset(cur->mapped + at, 0, x.n), std::memcpy(cur->mapped + at, x.st->c1.data(), x.st->c1.size());
        cur->c1_at[key] = {cur->stream, at}, b = {cur->stream, at, x.n};
        return;
    }
    RBank& r = rbank[x.bank][x.stage];
    if (!(r.version == x.version && r.rec == cur->ub_snap_epoch && r.n >= x.n)) {
        const uint64_t at = stream_alloc(x.n, align);
        if (at == UINT64_MAX) return;
        std::memcpy(cur->mapped + at, x.bytes, x.n);
        r = {x.version, at, cur->ub_snap_epoch, x.n, cur->stream};
    }
    b = {r.buf, r.at, x.n};
}
/// (a picture for each eye) The left eye's copies of the camera for a draw into the eyes' images, as eyes::of_draw's: which uniform
/// buffers are one now
[[gnu::noinline]] static uint64_t eye_copies(const Program& p, const Pkt& k, VkDescriptorBufferInfo* patched) {
    if (!stereo::on()) return 0;
    uint64_t which = 0;
    for (int i = 0; i < k.n_ubo; i++) {
        const Ubo& u = k.ubo[i];
        const VkDescriptorBufferInfo eye = eyes::uniform(u.addr, u.size, u.ns, u.slot, u.n, p.key);
        if (eye.buffer) which |= 1ull << u.w, patched[u.w] = eye;
    }
    return which;
}
static void bind_desc(VkCommandBuffer cmd, const Program& p, Pkt& k) {
    Pushed& ps = pushed()[0];
    const uint64_t align = std::max<uint64_t>(dev.props.limits.minUniformBufferOffsetAlignment, 16);
    uint64_t over = 0;   // (the uniform buffers under an update the stream made: a copy with it in, as uniform_range's)
    VkDescriptorBufferInfo patched[kMaxW];
    for (int i = 0; i < k.n_ubo; i++) {
        const Ubo& u = k.ubo[i];
        if (!ub_active_may_overlap(u.addr, u.n) || !stream_reserve(u.n, align)) continue;
        const uint64_t at = ub_overlay(u.addr, u.n, cur->mapped, stream_alloc, align);
        if (at != UINT64_MAX) over |= 1ull << u.w, patched[u.w] = {cur->stream, at, u.n};
    }
    over |= eye_copies(p, k, patched);
    const bool chain = !k.full && ps.cmd == cmd && ps.layout == p.layout && ps.n == ~(size_t)0 && desc_seq == k.desc_prev && !(over_prev & ~over);
    VkWriteDescriptorSet w[kMaxW * 2];
    uint32_t n = 0;
    uint64_t rest = over, special = 0;
    for (int i = 0; i < k.n_special; i++) special |= 1ull << k.special[i].w;
    auto add = [&](uint32_t wi, uint32_t kind, uint32_t count, const Info* in) {
        VkWriteDescriptorSet& o = w[n++];
        o = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
        o.dstBinding = wi, o.descriptorCount = count;
        o.descriptorType = kind == 1 ? VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER : kind == 2 ? VK_DESCRIPTOR_TYPE_STORAGE_BUFFER : VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
        if (kind == 3) {
            o.pImageInfo = &in->i;
            return;
        }
        o.pBufferInfo = &in->b;
        const uint64_t bit = 1ull << wi;
        if (over & bit) rest &= ~bit, o.pBufferInfo = &patched[wi];
        else if (special & bit) {
            patched[wi] = {VK_NULL_HANDLE, 0, VK_WHOLE_SIZE};
            for (int i = 0; i < k.n_special; i++)
                if (k.special[i].w == wi) resolve(k.special[i], patched[wi]);
            o.pBufferInfo = &patched[wi];
        }
    };
    if (chain)
        for (int i = 0; i < k.n_d; i++) add(k.d[i].binding, k.d[i].kind, k.d[i].count, &k.dinfo[k.d[i].first]);
    else
        for (int i = 0; i < k.n_w; i++) add((uint32_t)i, k.w[i].kind, k.w[i].count, &k.info[k.w[i].first]);
    while (rest) {
        const uint32_t wi = (uint32_t)std::countr_zero(rest);
        add(wi, k.w[wi].kind, k.w[wi].count, &k.info[k.w[wi].first]);   // (takes its bit out)
    }
    if (n) vkCmdPushDescriptorSetKHR(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, p.layout, 0, n, w);
    ps.cmd = cmd, ps.layout = p.layout, ps.n = ~(size_t)0;
    desc_seq = k.seq, over_prev = over;
    c.desc++, c.full += !chain, c.delta_w += n, c.over += over != 0;
}
static void bind_vb(VkCommandBuffer cmd, CmdBound& cb, Pkt& k) {
    const bool chain = cb.vb_valid && vb_ours && k.vb_prev && vb_seq == k.vb_prev;
    const uint32_t f = chain ? k.vb_first : 0, n = chain ? k.vb_count : 16;
    if (n) vkCmdBindVertexBuffers2(cmd, f, n, k.vb + f, k.vo + f, k.vz + f, k.vs + f);
    cb.vb_valid = true, cb.vertex_set.on = false, vb_ours = true, vb_seq = k.seq;
    c.vb++, c.vb_full += !chain;
}
static void teach_textures(const Pkt& k) {
    const tex_desc_memo::State& t = tex_desc_memo_tls();
    const uint64_t dg = texture_destroy_generation(), sg = sampler_registrations_generation();
    for (int i = 0; i < k.n_miss; i++) {
        const Miss& m = k.miss[i];
        const VkImageView dummy = m.depth ? dummies.depth_view[m.vt] : dummies.view[m.vt];
        const auto r = tex_desc_memo::peek(t, m.handle, (VkImageViewType)m.vt, m.depth, true, dg, tex_desc_exact_stale, dummy, texture_still_resolved, texture_slot_version);
        c.miss_all++, c.miss_no += !r.hit;
        if (!r.hit) continue;
        teach({1, m.handle, m.vt, m.depth, (uint8_t)((r.nonzero_dummy ? 1 : 0) | (r.depth_img ? 2 : 0)), (uint32_t)(r.fp_word >> 20), dg, (void*)r.img.sampler,
               (void*)r.img.imageView, r.tex, r.tex ? r.tex->id : 0, sg, t.pack_gen});
    }
}
static void check(const Pkt& k, const DescWriter& d, const Program& p) {
    if (eyes::drawing) return;   // (the helper has the game's buffers: bind_desc puts the cameras' copies in)
    if (memory_tail_open() || k.pack != texture_pack_generation() || k.reg != registrations_generation() || k.sgen != sampler_registrations_generation() || k.epoch != texture_epoch() || k.stamp != ahead_ident.load(std::memory_order_relaxed) || k.dgen != texture_destroy_generation()) {
        c.gens++;   // (it would have been refused)
        return;
    }
    c.chk++;
    if (k.p != &p) {
        if (c.bad_p++, told++ < 30)
            logf("vk: draw ahead check: program %016llx variant %llx, not %016llx variant %llx", (unsigned long long)k.p->key, (unsigned long long)k.p->variant,
                 (unsigned long long)p.key, (unsigned long long)p.variant);
        return;
    }
    if (!k.desc_ok) return;
    if (k.n_w != d.writes.size()) {
        c.bad_d++;
        return;
    }
    uint64_t special = 0;
    for (int i = 0; i < k.n_special; i++) special |= 1ull << k.special[i].w;
    const auto updated = [&](int w) {   // (a uniform buffer under an update the stream made: a copy with it in)
        for (int i = 0; i < k.n_ubo; i++)
            if (k.ubo[i].w == (uint32_t)w) return ub_active_may_overlap(k.ubo[i].addr, k.ubo[i].n);
        return false;
    };
    for (int w = 0; w < k.n_w; w++)
        for (int i = 0; i < k.w[w].count; i++) {
            const Info& a = k.info[k.w[w].first + i];
            const VkWriteDescriptorSet& y = d.writes[w];
            bool same;
            if (k.w[w].kind == 3) {
                same = a.i.imageView == y.pImageInfo[i].imageView && a.i.sampler == y.pImageInfo[i].sampler && a.i.imageLayout == y.pImageInfo[i].imageLayout;
            } else {
                const VkDescriptorBufferInfo& b = y.pBufferInfo[i];
                if (special >> w & 1) {
                    same = a.b.range == b.range;
                    for (int q = 0; q < k.n_special && same; q++)
                        if (k.special[q].w == w && k.special[q].kind == kBank && b.buffer == cur->stream)
                            same = !std::memcmp(k.special[q].bytes, cur->mapped + b.offset, k.special[q].n);
                } else {
                    same = (a.b.buffer == b.buffer && a.b.offset == b.offset && a.b.range == b.range) || (b.buffer == cur->stream && updated(w));
                }
            }
            if (!same) {
                c.bad_d++;
                if (told++ < 30)
                    logf("vk: draw ahead check: %016llx write %d.%d kind %d%s differs", (unsigned long long)p.key, w, i, k.w[w].kind, special >> w & 1 ? " (bank)" : ""),
                    logf("vk: draw ahead check:   its %p %#llx %#llx, right %p %#llx %#llx (stream %p)", (void*)a.b.buffer, (unsigned long long)a.b.offset, (unsigned long long)a.b.range,
                         k.w[w].kind == 3 ? nullptr : (void*)y.pBufferInfo[i].buffer, k.w[w].kind == 3 ? 0ull : (unsigned long long)y.pBufferInfo[i].offset,
                         k.w[w].kind == 3 ? 0ull : (unsigned long long)y.pBufferInfo[i].range, (void*)cur->stream);
                return;
            }
        }
}
static void check_vb(const Pkt& k, const CmdBound& cb, bool complete) {
    if (memory_tail_open() || !k.vb_ok || !cb.vb_valid || !complete || k.stamp != ahead_ident.load(std::memory_order_relaxed)) return;
    for (int i = 0; i < 16; i++) {
        if (k.vb[i] == cb.vb.b[i] && k.vo[i] == cb.vb.o[i] && k.vz[i] == cb.vb.z[i] && k.vs[i] == cb.vb.s[i]) continue;
        c.bad_vb++;
        if (told++ < 30)
            logf("vk: draw ahead check: stream %d its %p %#llx %#llx %#llx, right %p %#llx %#llx %#llx", i, (void*)k.vb[i], (unsigned long long)k.vo[i],
                 (unsigned long long)k.vz[i], (unsigned long long)k.vs[i], (void*)cb.vb.b[i], (unsigned long long)cb.vb.o[i],
                 (unsigned long long)cb.vb.z[i], (unsigned long long)cb.vb.s[i]);
        return;
    }
}
static void report(double f) {
    if (!c.draws) return;
    const double d = f > 0 ? f : 1;
    logf("vk: draw ahead, a frame: %.0f draws, %.0f with a packet (%.0f ahead), %.0f before it came, %.1f packets not drawn; taken: pipelines %.0f, "
         "descriptors %.0f (whole %.0f, %.1f writes each), vertex %.0f, index %.0f; refused: targets %.1f, something changed %.1f, its own depth %.1f, handles updated %.1f; "
         "textures first used %.0f, left to a later draw %.1f, pool checks %.0f",
         c.draws / d, c.taken / d, c.taken ? (double)c.lead / c.taken : 0, c.late / d, c.skipped / d, c.pipe / d, c.desc / d, c.full / d,
         c.desc ? (double)c.delta_w / c.desc : 0, c.vb / d, c.ib / d, c.sig / d, c.gens / d, c.depth / d, c.reads / d, c.touch / d, c.owed / d, c.sync / d);
    static const char* const n[Y_N] = {"prepared", "no program yet", "no layout", "a program left alone", "too many", "a texture not known", "a buffer not known", "targets not known"};
    std::string o;
    char b[100];
    for (int i = 0; i < Y_N; i++) snprintf(b, sizeof b, " %s %.1f%s", n[i], h.why[i] / d, i + 1 < Y_N ? "," : ""), o += b;
    logf("vk: draw ahead, the helper, a frame: %.1f walks, %.0f draws seen, %.0f behind the render thread;%s; textures gone before it heard of them %.1f, registered anew %.1f", h.jobs / d, h.draws / d,
         h.behind / d, o.c_str(), h.gone / d, h.stale / d);
    if (c.chk)
        logf("vk: draw ahead check: %lld packets compared: program wrong %lld, pipeline wrong %lld, descriptors wrong %lld, vertex buffers wrong %lld", (long long)c.chk,
             (long long)c.bad_p, (long long)c.bad_pe, (long long)c.bad_d, (long long)c.bad_vb);
    c = {}, h = {};
}
}   // namespace ah

void ahead_report(double frames) { ah::report(frames); }
void ahead_job_begin() {
    if (!ah::hp) ah::hp = new ah::Helper;
    ah::Helper& H = *ah::hp;
    H.desc_last = H.vb_last = 0, H.rt_serial = ~0ull, H.last_p = nullptr;
    for (auto& r : H.bank)
        for (auto& b : r) b.gen = ~0ull;   // (the generations are a state's own)
    ah::h.jobs++;
}
bool ahead_room() { return ah::sh.head.load(std::memory_order_relaxed) - ah::sh.tail.load(std::memory_order_acquire) < ah::kRing - 2; }
void ahead_prepare(const NvnState& s, const DrawArgs& d, const uint8_t* op, bool likely) {
    using namespace ah;
    Helper& H = *hp;
    h.draws++;
    if (op <= sh.at.load(std::memory_order_relaxed)) {
        h.behind++;
        return;
    }
    const uint64_t sgen = sampler_registrations_generation();   // (read first: a change after it refuses the packet)
    if (H.sgen != sgen) H.sgen = sgen, H.content.clear();   // (the samplers kept by content: sync_generations empties the other table)
    const uint64_t pack = texture_pack_generation();   // (as sgen)
    if (H.pack != pack) H.pack = pack, H.content.clear();
    learn_drain(H);
    if (H.rt_serial != s.rt_serial || !H.rt_ok) {
        const uint64_t hash = rt_hash(s.rt);
        Spin lk(sh.rt_lock);
        const RtPub& r = sh.rts[(hash >> 20) & 511];
        H.rt_ok = r.hash == hash, H.rt_serial = s.rt_serial;
        if (H.rt_ok) {
            H.rt = r, H.at = Targets{}, H.at.n = r.n, H.at.samples = (VkSampleCountFlagBits)r.samples, H.at.depth_format = r.depth;
            for (int i = 0; i < 8; i++) H.at.color_format[i] = r.f[i];
        }
    }
    if (!H.rt_ok) {
        h.why[Y_NORT]++;
        return;
    }
    VkPrimitiveTopology topo;
    if (!topology(d.prim, topo)) return;
    const Program* p = program_for(s, ProgramKind::Graphics, H.rt.types, false);
    if (!p || !p->ready.load(std::memory_order_acquire) || p->failed) {
        h.why[Y_NOPROG]++;
        return;
    }
    if (p->fallback) {
        h.why[Y_UNSAFE]++;
        return;
    }
    const uint64_t seq = ++H.seq;
    Pkt& k = sh.ring[seq % kRing];
    k.by_memory = 1, k.at = op, k.p = p, k.bind_gen = s.bind_gen, k.sig = H.rt.sig, k.seq = seq, k.pe = nullptr, k.pipe_key = 0;
    k.reg = registrations_generation(), k.dgen = texture_destroy_generation(), k.sgen = sgen, k.hooks = hooks_generation(), k.pack = pack;
    k.stamp = ahead_ident.load(std::memory_order_acquire), k.epoch = texture_epoch();
    k.n_w = k.n_d = k.full = k.n_ubo = k.n_touch = k.n_pool = k.n_miss = k.n_special = k.n_depth = k.n_tex = k.desc_ok = k.vb_ok = k.ib_ok = 0;
    tex_desc_memo::sync_generations(*H.tex, k.reg, k.sgen, texture_slot_version, true);
    {   // the pipeline
        auto& pf = pipe_fast_tls();
        const uint8_t eds = pipe_fast::make_eds_mask(dev.eds3_blend, dev.eds3_polygon, dev.eds3_clamp, dev.eds3_a2c);
        const int tc = topology_class(topo);
        k.pe = pipe_fast::lookup(pf, *p, s, H.at, tc, eds);
        if (!k.pe) {
            uint16_t vl = 0;
            uint32_t fw = 0;
            k.pipe_key = pipe_fast::compute_pipeline_key(pf, *p, s, H.at, tc, eds, &vl, &fw);
            if (auto it = pf.mine.find(k.pipe_key); it != pf.mine.end()) k.pe = it->second, pipe_fast::store(pf, k.pe, *p, s, H.at, tc, eds, vl, fw);
        }
    }
    const int why = descriptors(H, k, s, *p);
    h.why[why]++;
    k.why = (uint8_t)why, k.desc_ok = why == Y_OK;
    if (k.desc_ok && likely) H.desc_last = seq;
    if ((k.vb_ok = vertices(H, k, s)) && likely) H.vb_last = seq;
    if (d.indexed) {
        const uint32_t unit = d.itype == 0 ? 1 : d.itype == 1 ? 2 : 4;
        k.ib_ok = hbind(H, k, d.ibuf, (uint64_t)std::max(d.count, 1) * unit, k.ib, k.ibo);
    }
    sh.head.store(seq, std::memory_order_release);
}
void ahead_reset(int level) {   // (the render thread, the helper idle: before a walk)
    using namespace ah;
    if (!sh.ring) {
        sh.ring = static_cast<Pkt*>(::operator new(sizeof(Pkt) * kRing, std::align_val_t{64}));
        std::memset(static_cast<void*>(sh.ring), 0, sizeof(Pkt) * kRing);
    }
    ah::level = level, ah::now = nullptr;   // (owed stays: the submission's command buffers before this one count on it)
    const uint64_t head = sh.head.load();
    ah::next = head + 1, sh.tail.store(head), sh.at.store(nullptr);
    sig_serial = ~0ull;
}
void ahead_finish() {   // (the render thread, the helper idle: after a walk)
    using namespace ah;
    for (const uint64_t head = sh.head.load(); ah::next <= head; ah::next++) skipped(sh.ring[ah::next % kRing]);
    ah::level = 0, ah::now = nullptr;
}
void ahead_take(const uint8_t* op) {
    using namespace ah;
    ah::now = nullptr;
    if (!level) return;
    c.draws++;
    sh.at.store(op, std::memory_order_relaxed);
    const uint64_t head = sh.head.load(std::memory_order_acquire);
    for (; ah::next <= head; ah::next++) {
        Pkt& k = sh.ring[ah::next % kRing];
        if (k.at == op) {
            ah::now = &k, sh.tail.store(ah::next - 1, std::memory_order_release);
            c.taken++, c.lead += (int64_t)(head - ah::next), ah::next++;
            if (k.why) c.why[k.why]++;
            if (!k.vb_ok) c.why[Y_OK]++;
            return;
        }
        if (k.at > op) break;
        skipped(k);
    }
    if (ah::next > head) c.late++;
    sh.tail.store(ah::next - 1, std::memory_order_release);
}
void ahead_drop() {   // (a packet draw() did not take: the draw made its own descriptors, but later packets count on its first uses)
    if (ah::now && ah::now->n_touch && ah::level) {
        ah::owed_sync();
        if (ah::now->dgen == ah::owed_dgen && ah::now->epoch == ah::owed_epoch) ah::owed.insert(ah::owed.end(), ah::now->touch, ah::now->touch + ah::now->n_touch);
        ah::now->n_touch = 0;
    }
    ah::now = nullptr;
}
