// (longshot) A picture for each eye (vk_stereo.h): a pass into the eyes' images run for the right eye too, by the recorder playing its
// packets again (vk_recorder.h "The echo"), and a dispatch that stores into one run for both. Included by vk_draw.cpp right before
// begin_pass. What draw(), begin_pass, end_pass and dispatch() call here is out of line and asks stereo::on() itself (why: vk_stereo.h).
#pragma once
namespace eyes {
/// The open pass's own, for the right eye's: with the right's views, and the same loads and clears
struct EyePass {
    bool on = false, range = false, whole = false;   // (into the eyes' images; its packets are kept; they can be run again)
    VkRenderingInfo ri{};
    VkRenderingAttachmentInfo ca[8]{}, da{}, sa{};
    VkRenderingFragmentShadingRateAttachmentInfoKHR rate{};
};
static thread_local EyePass eye_pass;
/// A range was begun since the draw being made chose its descriptors: those it kept from the draw before are not in it
static thread_local bool range_began = false;

static void count(std::atomic<int64_t>& c) { c.fetch_add(1, std::memory_order_relaxed); }

/// The right eye's views in place of the left's. false: a target that is no eye's image is among them (drawn as for one eye)
static bool right_targets(const Targets& at, EyePass& e) {
    int two = 0, one = 0;
    const auto twin = [&](VkImageView v) {
        const VkImageView r = stereo::right_view(v);
        (r != v ? two : one)++;
        return r;
    };
    for (int i = 0; i < at.n; i++)
        if (at.color_view[i]) e.ca[i].imageView = twin(at.color_view[i]);
    if (at.depth) e.da.imageView = e.sa.imageView = twin(at.depth_view);
    return two && !one;
}

/// (begin_pass, its rendering begun) An eyes' pass: its packets are kept from here on, to be run again
[[gnu::noinline]] static void pass_began(VkCommandBuffer cmd, const Targets& at, const VkRenderingInfo& ri) {
    if (!stereo::on()) return;
    rec::range_drop();   // (a dispatch's that was left out half way)
    EyePass& e = eye_pass;
    e.on = e.range = e.whole = false;
    for (uint32_t i = 0; i < ri.colorAttachmentCount; i++) e.ca[i] = ri.pColorAttachments[i];
    if (ri.pDepthAttachment) e.da = *ri.pDepthAttachment;
    if (ri.pStencilAttachment) e.sa = *ri.pStencilAttachment;
    if (stereo::drawn_once() || at.has_block_images || !right_targets(at, e)) return;
    e.on = true;
    e.ri = ri;
    e.ri.pColorAttachments = e.ca;
    if (ri.pDepthAttachment) e.ri.pDepthAttachment = &e.da;
    if (ri.pStencilAttachment) e.ri.pStencilAttachment = &e.sa;
    if (ri.pNext) e.rate = *static_cast<const VkRenderingFragmentShadingRateAttachmentInfoKHR*>(ri.pNext), e.ri.pNext = &e.rate;
    count(stereo::counts.passes);
    e.range = cmd == rec_cmd && cur && rec::range_begin(cmd);
    if (!e.range) return;
    draw_state_disturbed();   // (what was set before the range is not run again)
    range_began = true;
}
static rec::Swaps swaps() {
    const OccPool occ = occ_pool_now();
    return {&cur->eye.places, stereo::right_views, occ.pool, 1, occ.count};
}
/// (end_pass, right before the left eye's pass ends, and right after) The right eye's is made of it
[[gnu::noinline]] static void pass_ends() {
    EyePass& e = eye_pass;
    if (e.on) e.whole = e.range && rec::range_end();
}
[[gnu::noinline]] static void pass_ended(VkCommandBuffer cmd) {
    EyePass& e = eye_pass;
    if (!e.on) return;
    vkCmdBeginRendering(cmd, &e.ri);   // (also one that is not whole: its clears)
    const bool drawn = e.whole && rec::range_echo(swaps());
    vkCmdEndRendering(cmd);
    if (!drawn) count(stereo::counts.passes_left);
    e.on = false;
    draw_state_disturbed();   // (the right eye's is what is bound now)
}

/// A draw begins, before it chooses its descriptors: true, those kept from the one before are not its own (stereo_uniforms.h), or a pass
/// begins for it, whose range needs all of them in it
[[gnu::noinline]] static bool draw_begins(VkCommandBuffer cmd, const Targets& at) {
    if (!stereo::on()) return false;
    range_began = false;
    if (rec::range_long()) count(stereo::counts.passes_long), end_pass(cmd);
    const Pass& ps = pass();
    return draw_begins(at) | (drawing && (!ps.open || !pass_keeps(ps, at)));
}
/// draw_keeps, with a picture for each eye. (Its own function: in one, every draw without would look up the thread's range_began)
[[gnu::noinline]] static bool draw_kept(const NvnState& s, const Program& p, const Targets& at, bool depth_fb, bool ahead, bool reused) {
    if (!range_began || ahead || !reused) return true;
    ub_prog_key = p.key;
    build_descriptors(s, p);
    ub_prog_key = 0;
    if (depth_fb)
        for (const auto& ds : dw().depth_samples)
            if (ds.tex == at.depth) dw().imgs[ds.img_index].imageLayout = VK_IMAGE_LAYOUT_GENERAL;
    count(stereo::counts.built_again);
    return false;
}
/// (draw(), its pass begun) Whether the descriptors bound before it still serve, all or but for its uniforms (reused). Not where the pass
/// ended after they were kept, for a hazard or a copy: they are built again here, for this pass's range. depth_fb: it samples its own
/// depth target. (An answer, not flags by reference: those would have to stand in memory for the rest of draw())
[[gnu::noinline]] static bool draw_keeps(const NvnState& s, const Program& p, const Targets& at, bool depth_fb, bool ahead, bool reused) {
    if (!stereo::on()) return true;
    return draw_kept(s, p, at, depth_fb, ahead, reused);
}

// ---- dispatches ----

/// The dispatch being made: it stores into an eye's image, and its packets are kept
struct EyeDispatch {
    bool two = false, range = false;
};
static thread_local EyeDispatch eye_dispatch;

/// (dispatch(), its descriptors built) One that stores into an eye's image runs for both, each with its camera: built again so
[[gnu::noinline]] static void dispatch_chosen(const NvnState& s, const Program& p) {
    if (!stereo::on()) return;
    rec::range_drop();   // (one that was left out half way)
    eye_dispatch = {};
    if (stereo::drawn_once()) return;
    for (const VkWriteDescriptorSet& w : dw().writes)
        for (uint32_t i = 0; w.descriptorType == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE && i < w.descriptorCount; i++)
            eye_dispatch.two |= stereo::right_view(w.pImageInfo[i].imageView) != w.pImageInfo[i].imageView;
    if (!eye_dispatch.two) return;
    apart = stereo::apart();
    computing = true;
    build_descriptors(s, p);
    computing = false;
}

/// A buffer that the eyes' dispatches write, for the right eye: the anti-aliasing's list of edges and its count, which its next dispatch
/// reads. By the game's address. Kept from picture to picture, as a list may be written in one recording and read in the next; one not
/// written yet in this picture is free for another address (the game's list moves with each area)
struct Twin {
    uint64_t addr = 0, n = 0, picture = 0;   // (the picture it was last written in)
    VkBuffer buffer = VK_NULL_HANDLE;
    VmaAllocation alloc = nullptr;
};
constexpr size_t kTwins = 16;
constexpr uint64_t kTwinCopied = 64ull << 10;   // (the most that is copied into one before it is written: a count to add to, no long list)
static std::vector<Twin>& twins() {   // (the replay's thread)
    static std::vector<Twin> v;
    return v;
}
/// The right eye's place for n bytes at an address; no buffer: both eyes read the game's, nothing was written there for each this picture
static rec::Place twin_place(uint64_t addr, uint64_t n) {
    for (const Twin& t : twins()) {
        if (t.picture != stereo::picture() || addr >= t.addr + t.n || addr + n <= t.addr) continue;
        if (addr >= t.addr && addr + n <= t.addr + t.n) return {(uint64_t)t.buffer, addr - t.addr};
        count(stereo::counts.buffers_left);   // (partly in it)
    }
    return {};
}
static Twin* twin_for(uint64_t addr, uint64_t n) {
    for (Twin& t : twins())
        if (t.addr == addr && t.n == n) return &t;
    for (Twin& t : twins())
        if (t.n == n && t.picture != stereo::picture()) return t.addr = addr, &t;
    Twin t;
    t.addr = addr, t.n = n;
    if (twins().size() == kTwins || !create_buffer(n, kStreamUse, false, t.buffer, t.alloc, nullptr)) return nullptr;
    logf("vk: stereo: a buffer for the right eye beside %#llx, %llu bytes%s", (unsigned long long)addr, (unsigned long long)n,
         n > kTwinCopied ? ", not copied before it is written" : "");
    twins().push_back(t);
    return &twins().back();
}
/// The storage buffers it writes get the right eye's own, begun as the game's is now, and those it reads the ones that an earlier
/// dispatch wrote so. The echo puts them in place of the game's
static void dispatch_buffers(VkCommandBuffer cmd, const NvnState& s, const Program& p) {
    if (p.stages.empty()) return;
    const Stage& st = p.stages[0];
    static thread_local std::vector<const VkDescriptorBufferInfo*> bound_at;
    bound_at.clear();
    for (const VkWriteDescriptorSet& w : dw().writes)
        for (uint32_t i = 0; w.descriptorType == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER && i < w.descriptorCount; i++) bound_at.push_back(w.pBufferInfo + i);
    size_t asked = 0, at = 0;
    for (const auto& d : st.info.storage_buffers_descriptors) asked += d.count;
    if (asked != bound_at.size()) return count(stereo::counts.buffers_left);   // (in pieces: SegBind)
    bool copied = false;
    for (const auto& d : st.info.storage_buffers_descriptors) {
        const VkDescriptorBufferInfo* const b = bound_at[at];
        at += d.count;
        if (d.count != 1 || !b->buffer || b->range == VK_WHOLE_SIZE) continue;   // (a table: the pointers' own regions, the same for both)
        const uint64_t addr = storage_binding(s, st, d, 0, storage_binding_align()).base;
        rec::Place right = d.is_written ? rec::Place{} : twin_place(addr, b->range);
        if (d.is_written) {
            Twin* const t = twin_for(addr, b->range);
            if (!t) {
                count(stereo::counts.buffers_left);
                continue;
            }
            if (!copied) full_barrier(cmd);
            copied = true;
            if (b->range <= kTwinCopied && t->picture != stereo::picture()) {   // (later in the picture it holds the right eye's already)
                const VkBufferCopy c{b->offset, 0, b->range};
                vkCmdCopyBuffer(cmd, b->buffer, t->buffer, 1, &c);
            }
            t->picture = stereo::picture(), right = {(uint64_t)t->buffer, 0};
            count(stereo::counts.buffers);
        }
        if (right.buffer && !cur->eye.places.put({(uint64_t)b->buffer, b->offset}, right)) count(stereo::counts.buffers_left);
    }
    if (copied) full_barrier(cmd);
}
/// Its counts, for a program that reads them in c0 (grid_patch_at): where an earlier dispatch wrote them for each eye, the right's c0 is an
/// upload of its own with its own counts, which the echo puts in place of the left's. Else one c0 serves both
static void dispatch_grid(VkCommandBuffer cmd, const NvnState& s, uint64_t indirect) {
    const BufferRef args = gpu_buffer_bind(indirect, 12, false);
    if (!args) return;
    if (const rec::Place right = twin_place(indirect, 12); right.buffer) {
        const VkBuffer left_in = grid_patch_buf;
        const uint64_t left_at = grid_patch_at;
        uint64_t n = 0;
        for (const VkWriteDescriptorSet& w : dw().writes)
            for (uint32_t i = 0; w.descriptorType == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER && i < w.descriptorCount; i++)
                if (w.pBufferInfo[i].buffer == left_in && w.pBufferInfo[i].offset == left_at) n = w.pBufferInfo[i].range;
        const uint64_t at = n ? stream_alloc(n, std::max<uint64_t>(dev.props.limits.minUniformBufferOffsetAlignment, 16)) : UINT64_MAX;
        if (at != UINT64_MAX && cur->eye.places.put({(uint64_t)left_in, left_at}, {(uint64_t)cur->stream, at})) {
            driver_bank_fill(s, 0, 5, cur->mapped + at, n);
            grid_patch_buf = cur->stream, grid_patch_at = at;
            patch_grid(cmd, BufferRef{(VkBuffer)right.buffer, right.offset});
        } else count(stereo::counts.buffers_left);
        grid_patch_buf = left_in, grid_patch_at = left_at;
    }
    patch_grid(cmd, args);
}
/// (dispatch(), before its first command) For both eyes: the right's buffers, its grid (a copy is not run again), and its range
[[gnu::noinline]] static void dispatch_begins(VkCommandBuffer cmd, const NvnState& s, const Program& p, uint64_t indirect) {
    EyeDispatch& e = eye_dispatch;
    if (!stereo::on() || !e.two) return;
    if (cmd == rec_cmd && cur) {
        dispatch_buffers(cmd, s, p);
        if (indirect && grid_patch_at != UINT64_MAX) dispatch_grid(cmd, s, indirect);
        descriptors_disturbed();   // (all of them pushed, in the range)
        e.range = rec::range_begin(cmd, rec::RangeOf::dispatches);
    }
    count(stereo::counts.dispatches);
}
/// An indirect one, by the counts at an address: the right eye's by its own, where they were written for each
[[gnu::noinline]] static void dispatch_indirect(VkCommandBuffer cmd, const BufferRef& args, uint64_t addr) {
    const rec::Place right = stereo::on() && eye_dispatch.range ? twin_place(addr, 12) : rec::Place{};
    if (!right.buffer) return vkCmdDispatchIndirect(cmd, args.buffer, args.offset);
    note_other_work();
    rec::dispatch_indirect_pair(cmd, {(uint64_t)args.buffer, args.offset}, right);
}
[[gnu::noinline]] static void dispatch_ends() {
    if (!stereo::on() || !eye_dispatch.two) return;
    const EyeDispatch e = std::exchange(eye_dispatch, {});
    if (!e.range || !rec::range_end() || !rec::range_echo(swaps())) count(stereo::counts.dispatches_left);
    descriptors_disturbed();
}
}  // namespace eyes
