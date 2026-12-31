// The game's own rendering in the renderer (vk_game_renderer.h) and the services its package asks for (game_renderer.h).
#include "vk_game_renderer.h"

#include <algorithm>
#include <climits>
#include <cstring>
#include <mutex>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#include "dlss_actor.h"   // (kHeadWords: the cameras' block)
#include "settings/settings_apply.h"
#include "vk_builtin_spv.h"
#include "vk_draw.h"
#include "vk_game_lists.h"
#include "vk_internal.h"
#include "vk_temporal.h"
#include "vk_texture.h"
#include "vk_work.h"   // (after the others: counts the commands that do GPU work, for full_barrier)

namespace lsvk {
uint32_t stage_cbuf_word(const NvnState& s, const Stage& st, uint32_t index, uint32_t offset);   // (vk_shader.cpp)

namespace game_renderer {
namespace {

const LsGameRenderer* package = nullptr;   // (set once, before the first submission)
std::vector<uint32_t> tag_of;              // (by the shader list's own entries: the tag's place in the package's, UINT32_MAX none)

LsBuffer named_buffer(VkBuffer buffer, uint64_t offset, uint64_t size, uint64_t skip = 0) {
    return {reinterpret_cast<uint64_t>(buffer), offset, size, skip};
}

// ---- buffers of the package's ----

struct Buffers {
    struct Gone { VkBuffer buffer; VmaAllocation memory; uint64_t after; };
    std::mutex mu;
    std::unordered_map<VkBuffer, VmaAllocation> live;
    std::vector<Gone> gone;   // (freed, until the GPU has passed every recording that may name them)
    VkBuffer zeros = VK_NULL_HANDLE;
};
Buffers buffers;

VkBuffer zeros() {
    std::lock_guard lock(buffers.mu);
    if (!buffers.zeros) {
        VmaAllocation memory = nullptr;
        void* map = nullptr;
        if (create_buffer(16, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, true, buffers.zeros, memory, &map))
            std::memset(map, 0, 16), flush_mapped(memory, 16);
    }
    return buffers.zeros;
}

LsBuffer game_buffer(uint64_t address, uint64_t bytes, int written) {
    const uint64_t align = storage_binding_align(), skip = address & (align - 1);
    if (!address || skip + bytes > dev.props.limits.maxStorageBufferRange) return {};
    const BufferRef b = gpu_buffer_bind(address - skip, skip + bytes, written != 0);
    if (!b || b.offset % dev.props.limits.minStorageBufferOffsetAlignment) return {};
    return named_buffer(b.buffer, b.offset, skip + bytes, skip);
}

// ---- shaders ----

struct Pipeline {
    bool tried = false;
    VkPipeline pipeline = VK_NULL_HANDLE;
    VkPipelineLayout layout = VK_NULL_HANDLE;
};
std::mutex pipelines_mu;
std::vector<Pipeline> pipelines;   // (by the package's shaders)

constexpr uint32_t kMostBuffers = 8;
constexpr VkShaderStageFlags kMotionStages = VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT;

bool make_layout(const LsShader& shader, VkPipelineLayout& out) {
    VkDescriptorSetLayoutBinding b[2 + kMostBuffers]{};
    uint32_t n = 0;
    if (shader.fragment) {
        b[0] = {0, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, kMotionStages, nullptr};
        b[1] = {1, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 1, VK_SHADER_STAGE_FRAGMENT_BIT, nullptr};
        n = 2;
    }
    const VkShaderStageFlags stage = shader.fragment ? VK_SHADER_STAGE_VERTEX_BIT : VK_SHADER_STAGE_COMPUTE_BIT;
    for (uint32_t i = 0; i < shader.buffers; i++, n++) b[n] = {n, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, stage, nullptr};
    VkDescriptorSetLayoutCreateInfo si{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    si.flags = VK_DESCRIPTOR_SET_LAYOUT_CREATE_PUSH_DESCRIPTOR_BIT_KHR;
    si.bindingCount = n, si.pBindings = b;
    VkDescriptorSetLayout set = VK_NULL_HANDLE;
    if (vkCreateDescriptorSetLayout(dev.device, &si, nullptr, &set) != VK_SUCCESS) return false;
    const VkPushConstantRange push{shader.fragment ? kMotionStages : VkShaderStageFlags(VK_SHADER_STAGE_COMPUTE_BIT), 0, shader.push};
    VkPipelineLayoutCreateInfo li{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    li.setLayoutCount = 1, li.pSetLayouts = &set;
    li.pushConstantRangeCount = shader.push != 0, li.pPushConstantRanges = &push;
    const bool ok = vkCreatePipelineLayout(dev.device, &li, nullptr, &out) == VK_SUCCESS;
    vkDestroyDescriptorSetLayout(dev.device, set, nullptr);
    return ok;
}

bool make_compute(const BuiltinSpv& code, VkPipelineLayout layout, VkPipeline& out) {
    VkShaderModuleCreateInfo mi{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
    mi.codeSize = code.size, mi.pCode = code.code;
    VkShaderModule module = VK_NULL_HANDLE;
    {
        IntelDriverGate gate;   // (the module's only: texture_compute_pipeline takes the same lock)
        if (extern_guarded_shader_module(&mi, &module) != VK_SUCCESS) return false;
    }
    VkComputePipelineCreateInfo ci{VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO};
    ci.stage = {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, nullptr, 0, VK_SHADER_STAGE_COMPUTE_BIT, module, "main", nullptr};
    ci.layout = layout;
    const bool ok = texture_compute_pipeline(ci, out) == VK_SUCCESS;
    vkDestroyShaderModule(dev.device, module, nullptr);
    return ok;
}

/// The shader's, made at its first use. Without one, nothing (pipeline null)
Pipeline pipeline_of(uint32_t index) {
    if (index >= package->shaders_n) return {};
    std::lock_guard lock(pipelines_mu);
    Pipeline& p = pipelines[index];
    if (p.tried) return p;
    p.tried = true;
    const LsShader& shader = package->shaders[index];
    if (!shader.code_bytes || shader.buffers > kMostBuffers || shader.push > dev.props.limits.maxPushConstantsSize ||
        shader.buffers + (shader.fragment ? 2 : 0) > dev.max_push_descriptors) {
        logf("vk: game renderer: the shader %s cannot run here", shader.name);
        return p;
    }
    const std::string name = shader.name;   // (RX_VK_SHADER_DIR's file: <name>.spv, a fragment stage's <name>.frag.spv)
    const BuiltinSpv code = builtin_spv(name.c_str(), shader.code, shader.code_bytes);
    if (make_layout(shader, p.layout)) {
        const bool ok = shader.fragment
            ? temporal_motion_pipeline(code, builtin_spv((name + ".frag").c_str(), shader.fragment, shader.fragment_bytes), p.layout, &p.pipeline)
            : make_compute(code, p.layout, p.pipeline);
        if (!ok) p.pipeline = VK_NULL_HANDLE;
    }
    logf("vk: game renderer: the shader %s is %s", shader.name, p.pipeline ? "ready" : "unavailable");
    return p;
}

// ---- work ----

void end_drawing(LsWork& w) {
    if (w.drawing) vkCmdEndRendering(w.cmd);
    w.drawing = false;
}

struct Uses { VkPipelineStageFlags2 stages; VkAccessFlags2 reads, writes; };
Uses uses(int who) {
    Uses u{};
    if (who & LS_COPY) u.stages |= VK_PIPELINE_STAGE_2_TRANSFER_BIT, u.reads |= VK_ACCESS_2_TRANSFER_READ_BIT, u.writes |= VK_ACCESS_2_TRANSFER_WRITE_BIT;
    if (who & LS_COMPUTE) u.stages |= VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT, u.reads |= VK_ACCESS_2_SHADER_READ_BIT, u.writes |= VK_ACCESS_2_SHADER_WRITE_BIT;
    if (who & LS_DRAW)
        u.stages |= VK_PIPELINE_STAGE_2_VERTEX_SHADER_BIT | VK_PIPELINE_STAGE_2_DRAW_INDIRECT_BIT,
        u.reads |= VK_ACCESS_2_SHADER_READ_BIT | VK_ACCESS_2_INDIRECT_COMMAND_READ_BIT;
    return u;
}
void barrier(LsWork* w, int before, int after) {
    end_drawing(*w);
    if ((before | after) & LS_ANY) return full_barrier(w->cmd, "barrier (game renderer)");
    const Uses from = uses(before), to = uses(after);
    stage_barrier(w->cmd, from.stages, from.writes, to.stages, to.reads | to.writes, "barrier (game renderer)");
}

void fill(LsWork* w, LsBuffer to, uint32_t word) {
    end_drawing(*w);
    if (to.buffer) vkCmdFillBuffer(w->cmd, handle(to), to.offset, to.size, word);
}
void write(LsWork* w, LsBuffer to, const void* from, uint32_t bytes) {
    end_drawing(*w);
    if (to.buffer && bytes <= to.size && bytes <= 65536) vkCmdUpdateBuffer(w->cmd, handle(to), to.offset, bytes, from);
}

/// The buffers as writes of a push descriptor set, from binding `first`
void describe(const LsBuffer* from, uint32_t n, uint32_t first, VkDescriptorBufferInfo* info, VkWriteDescriptorSet* writes) {
    for (uint32_t i = 0; i < n; i++) {
        info[i] = from[i].buffer ? VkDescriptorBufferInfo{handle(from[i]), from[i].offset, from[i].size}
                                 : VkDescriptorBufferInfo{zeros(), 0, 16};
        writes[i] = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
        writes[i].dstBinding = first + i, writes[i].descriptorCount = 1;
        writes[i].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, writes[i].pBufferInfo = &info[i];
    }
}

void compute(LsWork* w, uint32_t index, const LsBuffer* with, const void* push, uint32_t x, uint32_t y, uint32_t z) {
    end_drawing(*w);
    const Pipeline p = pipeline_of(index);
    if (!p.pipeline) return;
    const LsShader& shader = package->shaders[index];
    VkDescriptorBufferInfo info[kMostBuffers];
    VkWriteDescriptorSet writes[kMostBuffers];
    describe(with, shader.buffers, 0, info, writes);
    vkCmdBindPipeline(w->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, p.pipeline);
    if (shader.buffers) vkCmdPushDescriptorSetKHR(w->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, p.layout, 0, shader.buffers, writes);
    descriptors_disturbed();
    if (shader.push) vkCmdPushConstants(w->cmd, p.layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, shader.push, push);
    vkCmdDispatch(w->cmd, x, y, z);
}

/// The cameras' block of a motion shader (binding 0; actor motion's, dlss_actor.h), in a ring as long as frames are in flight
VkBuffer cameras(const LsMotionTarget& t) {
    struct Block { VkBuffer buffer = VK_NULL_HANDLE; VmaAllocation memory = nullptr; void* map = nullptr; };
    static Block ring[6];   // (with the chain's lock held, as every motion pass)
    static size_t at = 0;
    Block& b = ring[at++ % std::size(ring)];
    constexpr uint64_t bytes = dlss_actor::kHeadWords * 4;
    if (!b.buffer && !create_buffer_cached(bytes, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, b.buffer, b.memory, &b.map)) return VK_NULL_HANDLE;
    float* head = static_cast<float*>(b.map);
    std::memcpy(head, t.camera, 64), std::memcpy(head + 16, t.camera_before, 64);
    head[32] = t.jitter[0], head[33] = t.jitter[1], head[34] = (float)t.width, head[35] = (float)t.height;
    flush_mapped(b.memory, bytes);
    return b.buffer;
}

void draw_motion(LsWork* w, uint32_t index, const LsBuffer* with, const void* push, LsBuffer vertices) {
    const Pipeline p = pipeline_of(index);
    if (!w->target || !p.pipeline || !vertices.buffer) return;
    const LsMotionTarget& t = *w->target;
    const LsShader& shader = package->shaders[index];
    static VkBuffer block = VK_NULL_HANDLE;   // (this pass's: with the chain's lock held)
    if (!w->drew && !(block = cameras(t))) return;
    if (!w->drawing) {
        // (the passes before drew into the image, and this one draws over it)
        stage_barrier(w->cmd, VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT, VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT,
                      VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT,
                      VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT);
        VkRenderingAttachmentInfo ca{VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
        ca.imageView = t.motion, ca.imageLayout = VK_IMAGE_LAYOUT_GENERAL;
        ca.loadOp = VK_ATTACHMENT_LOAD_OP_LOAD, ca.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
        const VkRect2D area{{0, 0}, {t.width, t.height}};
        VkRenderingInfo ri{VK_STRUCTURE_TYPE_RENDERING_INFO};
        ri.renderArea = area, ri.layerCount = 1, ri.colorAttachmentCount = 1, ri.pColorAttachments = &ca;
        vkCmdBeginRendering(w->cmd, &ri);
        const VkViewport viewport{0, 0, (float)t.width, (float)t.height, 0.0f, 1.0f};
        vkCmdSetViewport(w->cmd, 0, 1, &viewport);
        vkCmdSetScissor(w->cmd, 0, 1, &area);
        w->drawing = w->drew = true;
    }
    const VkDescriptorBufferInfo camera{block, 0, dlss_actor::kHeadWords * 4};
    const VkDescriptorImageInfo depth{t.point, t.depth, VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL};
    VkDescriptorBufferInfo info[kMostBuffers];
    VkWriteDescriptorSet writes[2 + kMostBuffers];
    describe(with, shader.buffers, 2, info, writes + 2);
    writes[0] = writes[1] = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
    writes[0].descriptorCount = writes[1].descriptorCount = 1;
    writes[0].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, writes[0].pBufferInfo = &camera;
    writes[1].dstBinding = 1, writes[1].descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, writes[1].pImageInfo = &depth;
    vkCmdBindPipeline(w->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, p.pipeline);
    vkCmdPushDescriptorSetKHR(w->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, p.layout, 0, 2 + shader.buffers, writes);
    if (shader.push) vkCmdPushConstants(w->cmd, p.layout, kMotionStages, 0, shader.push, push);
    vkCmdDrawIndirect(w->cmd, handle(vertices), vertices.offset, 1, sizeof(VkDrawIndirectCommand));
}

// ---- words read back ----

struct Reads {
    static constexpr uint32_t kRoom = 64;
    struct Read { uint32_t words = 0; uint64_t after = 0; };
    std::mutex mu;
    Read reads[kRoom];
    VkBuffer buffer = VK_NULL_HANDLE;
    VmaAllocation memory = nullptr;
    void* map = nullptr;
    bool tried = false;
};
Reads reads;

uint32_t read_back(LsWork* w, const LsBuffer* from, uint32_t n) {
    end_drawing(*w);
    std::lock_guard lock(reads.mu);
    if (!std::exchange(reads.tried, true) &&
        !create_buffer_cached(Reads::kRoom * LS_READ_WORDS * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, reads.buffer, reads.memory, &reads.map))
        logf("vk: game renderer: no memory to read back in");
    uint64_t words = 0;
    for (uint32_t i = 0; i < n; i++) words += from[i].buffer ? from[i].size / 4 : LS_READ_WORDS + 1;
    Reads::Read* const r = std::find_if(reads.reads, std::end(reads.reads), [](const auto& x) { return !x.words; });
    if (!reads.map || r == std::end(reads.reads) || !words || words > LS_READ_WORDS) return 0;
    const uint32_t at = static_cast<uint32_t>(r - reads.reads);
    for (uint32_t i = 0; i < n; i++) {
        const VkBufferCopy region{from[i].offset, (at * LS_READ_WORDS + r->words) * 4ull, from[i].size};
        vkCmdCopyBuffer(w->cmd, handle(from[i]), reads.buffer, 1, &region);
        r->words += static_cast<uint32_t>(from[i].size / 4);
    }
    r->after = vk_retirement_value();
    w->reads = true;
    return at + 1;
}

uint32_t read_done(uint32_t read, uint32_t* words) {
    std::lock_guard lock(reads.mu);
    if (!read || read > Reads::kRoom) return 0;
    Reads::Read& r = reads.reads[read - 1];
    if (!r.words || !r.after || r.after > vk_timeline_completed()) return 0;
    invalidate_mapped(reads.memory, Reads::kRoom * LS_READ_WORDS * 4);
    std::memcpy(words, static_cast<const uint32_t*>(reads.map) + (read - 1) * LS_READ_WORDS, r.words * 4);
    return std::exchange(r.words, 0);
}

// ---- what the package reads ----

int32_t setting(const char* key) {
    const LsSettings& now = settings_now();
#define X(field, name) if (!std::strcmp(key, name)) return static_cast<int32_t>(now.field);
    LS_SETTINGS_INTS(X)
#undef X
    return INT32_MIN;
}
int player(float* position) { return host->player_position && host->player_position(position); }
constexpr int kMeshStage = 7;   // (NVN2's, as Stage::nvn_stage has it)
uint32_t constant(LsWork* w, int fragment, uint32_t bank, uint32_t byte) {
    if (!w->program) return 0;
    // (of a task and a mesh stage, the mesh. Without mesh shaders a generated vertex stage comes after it, with nothing bound)
    const Stage* stage = nullptr;
    for (const Stage& st : w->program->stages)
        if ((st.nvn_stage == 1) == (fragment != 0) && !(stage && stage->nvn_stage == kMeshStage)) stage = &st;
    return stage ? stage_cbuf_word(*w->state, *stage, bank, byte) : 0;
}
int read_game(uint64_t address, void* out, uint32_t bytes) { return memory_read_as_submitted(address, out, bytes); }
uint64_t left(uint64_t address) {
    const uint64_t end = gpu_pool_end(address);
    return end > address ? end - address : 0;
}

LsServices services{
    .options = "",
    .log = [](const char* line) { logf("vk: %s", line); },
    .frame = [] { return static_cast<uint64_t>(texture_frame_no()); },
    .setting = setting, .player = player, .constant = constant, .read_game = read_game, .left = left,
    .game_buffer = game_buffer, .buffer = make_buffer, .free = free_buffer,
    .ready = [](uint32_t shader) -> int { return pipeline_of(shader).pipeline != VK_NULL_HANDLE; },
    .barrier = barrier, .fill = fill, .write = write, .compute = compute, .draw_motion = draw_motion,
    .read_back = read_back, .read_done = read_done, .lists = &game_lists::services,
};

/// A call into the package is over: its pass closed, its copies there for the CPU, and before what may write their sources
void end(LsWork& w) {
    end_drawing(w);
    if (std::exchange(w.reads, false))
        stage_barrier(w.cmd, VK_PIPELINE_STAGE_2_TRANSFER_BIT, VK_ACCESS_2_TRANSFER_WRITE_BIT,
                      VK_PIPELINE_STAGE_2_HOST_BIT | VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT, VK_ACCESS_2_HOST_READ_BIT);
}

/// What the package is told of a program of its own. False: it knows no such tag
bool describe_program(const Program& p, LsProgram& out) {
    const game_shaders::Entry* e = game_shaders::table().own({p.key, p.codes[0], p.codes[1], p.codes[2]});
    if (!e) return false;
    out.tag = tag_of[e - game_shaders::table().of(game_shaders::Role::Own).data()];
    out.values = e->values.data(), out.values_n = static_cast<uint32_t>(e->values.size());
    return out.tag != UINT32_MAX;
}

ON_SETTINGS(game_renderer) {
    if (package && package->settings) package->settings();
}

} // namespace

LsBuffer make_buffer(uint64_t bytes) {
    std::lock_guard lock(buffers.mu);
    const uint64_t completed = vk_timeline_completed();
    std::erase_if(buffers.gone, [completed](const Buffers::Gone& g) {
        if (!g.after || g.after > completed) return false;
        destroy_buffer(g.buffer, g.memory);
        return true;
    });
    VkBuffer made = VK_NULL_HANDLE;
    VmaAllocation memory = nullptr;
    if (!bytes || bytes > dev.props.limits.maxStorageBufferRange ||
        !create_device_buffer(bytes, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT |
                                         VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT, made, memory))
        return {};
    buffers.live.emplace(made, memory);
    return named_buffer(made, 0, bytes);
}

void free_buffer(LsBuffer b) {
    std::lock_guard lock(buffers.mu);
    const auto it = buffers.live.find(handle(b));
    if (it == buffers.live.end()) return;
    buffers.gone.push_back({it->first, it->second, vk_retirement_value()});
    buffers.live.erase(it);
}

void begin() {
    static const char* options = getenv("RX_VK_GAME_RENDERER");
    const LsGameRenderer* given = host && host->game_renderer ? host->game_renderer() : nullptr;
    if (!given) return;
    if (options && !std::strcmp(options, "0")) return logf("vk: game renderer: off (RX_VK_GAME_RENDERER=0)");
    if (!dev.push_descriptor || !vkCmdPushDescriptorSetKHR) return logf("vk: game renderer: off: no push descriptors");
    if (options) services.options = options;
    services.max_groups = dev.props.limits.maxComputeWorkGroupCount[0];
    services.max_mesh_groups = dev.uses_mesh_fallback(false) ? services.max_groups : dev.max_mesh_groups;
    package = given;   // (before start, which may ask for its shaders)
    pipelines.resize(given->shaders_n);
    for (const game_shaders::Entry& e : game_shaders::table().of(game_shaders::Role::Own)) {
        const auto it = std::find_if(given->tags, given->tags + given->tags_n, [&](const char* t) { return e.tag == t; });
        tag_of.push_back(it == given->tags + given->tags_n ? UINT32_MAX : static_cast<uint32_t>(it - given->tags));
        if (tag_of.back() == UINT32_MAX) logf("vk: game renderer: the package's code has no tag %s (its shaders.txt)", e.tag.c_str());
    }
    if (given->start && !given->start(&services)) {
        package = nullptr;
        return logf("vk: game renderer: off: it cannot run on this device");
    }
    game_lists::given = given->lists;
    if (given->settings) given->settings();
}

bool running() { return package != nullptr; }

LsState submitted() {
    LsState state{};
    if (package && package->submitted) package->submitted(&state);
    return state;
}

void Dispatch::look_up(const NvnState& s, const Program& p, uint64_t indirect, const LsState& state) {
    if (!package || !package->dispatch || !describe_program(p, program_)) return;
    told_ = true;
    work_.state = &s, work_.program = &p;
    program_.indirect = indirect, program_.depth = 0, program_.state = state;
}
bool Dispatch::tell(VkCommandBuffer cmd, int moment) {
    work_.cmd = cmd;
    const bool goes_on = package->dispatch(&work_, &program_, moment) != 0;
    end(work_);
    return goes_on;
}

void drawn(const NvnState& s, const Program& p, const void* depth) {
    if (!package || !package->drawn || !(temporal_wanted() || temporal_fg_inputs())) return;
    LsProgram told{};
    if (!describe_program(p, told)) return;
    told.depth = reinterpret_cast<uint64_t>(depth);
    LsWork work{.state = &s, .program = &p};
    package->drawn(&work, &told);
}

bool motion(VkCommandBuffer cmd, const LsMotionTarget& target, const LsMotion& frame) {
    if (!package || !package->motion) return false;
    LsWork work{.cmd = cmd, .target = &target};
    package->motion(&work, &frame);
    end(work);
    return work.drew;
}

} // namespace game_renderer
} // namespace lsvk
