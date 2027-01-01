// FSR 3.1 frame interpolation barrier, clear-hoist, and pass-overlap checks (vk_fsr3fi.cpp):
// - Zero VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT in entry/exit barriers.
// - i == 0 fi_reconstructed_depth_interpolated clear hoisted into initial clear block (no mid-chain clear barrier pair).
// - i > 0 multi-frame generation still clears fi_reconstructed_depth_interpolated with COMPUTE <-> TRANSFER barriers.
// - Independent sibling passes (RECONSTRUCT_AND_DILATE + PREPARE_LUMA; RECONSTRUCT_PREVIOUS_DEPTH + GAME_MVF + OF_MVF)
//   overlap without barriers between them, while every data-dependent edge keeps a barrier.
// - Final made frame omits the redundant compute -> compute barrier immediately before the compute -> transfer barrier.
#include "check.h"
#include "std_all.h"
#define VK_NO_PROTOTYPES
#define VK_USE_64_BIT_PTR_DEFINES 0
#include <vulkan/vulkan.h>

using VmaAllocation = void*;
constexpr uint32_t kFsr3fiMaxMade = 7;
constexpr uint32_t kMaxMade = kFsr3fiMaxMade;
constexpr uint32_t kOfLevels = 7;
constexpr uint32_t kCountersBytes = 16;
constexpr size_t kMaxPassBinds = 18;
constexpr VkImageSubresourceRange ALL_LEVELS{VK_IMAGE_ASPECT_COLOR_BIT, 0, VK_REMAINING_MIP_LEVELS, 0, 1};

enum Kind : uint8_t { T, I, U, B };
struct Bind { uint16_t binding; Kind kind; };
struct PassInfo {
    const char* name;
    const Bind* binds;
    size_t bind_count;
    bool sampler;
};
constexpr Bind DUMMY_BINDS[kMaxPassBinds]{
    {0, T}, {1, T}, {2, T}, {3, T}, {4, T}, {5, T}, {6, T}, {7, T}, {8, T},
    {9, I}, {10, I}, {11, I}, {12, I}, {13, I}, {14, I}, {15, I}, {16, U}, {17, U},
};
enum PassId : size_t {
    P_OF_PREPARE_LUMA,
    P_OF_LUMINANCE_PYRAMID,
    P_OF_SCD_HISTOGRAM,
    P_OF_SCD_DIVERGENCE,
    P_OF_SEARCH,
    P_OF_FILTER,
    P_OF_SCALE,
    P_FI_RECONSTRUCT_AND_DILATE,
    P_FI_SETUP,
    P_FI_RECONSTRUCT_PREVIOUS_DEPTH,
    P_FI_GAME_MOTION_VECTOR_FIELD,
    P_FI_GAME_VECTOR_FIELD_PYRAMID,
    P_FI_OPTICAL_FLOW_VECTOR_FIELD,
    P_FI_DISOCCLUSION_MASK,
    P_FI_INTERPOLATE,
    P_FI_INPAINTING_PYRAMID,
    P_FI_INPAINTING,
    P_COUNT,
};
static const PassInfo PASSES[P_COUNT]{
    {"of prepare_luma", DUMMY_BINDS, 3, false},
    {"of luminance_pyramid", DUMMY_BINDS, 9, false},
    {"of scd_histogram", DUMMY_BINDS, 3, false},
    {"of scd_divergence", DUMMY_BINDS, 5, false},
    {"of search", DUMMY_BINDS, 5, false},
    {"of filter", DUMMY_BINDS, 3, false},
    {"of scale", DUMMY_BINDS, 6, false},
    {"fi reconstruct_and_dilate", DUMMY_BINDS, 6, true},
    {"fi setup", DUMMY_BINDS, 8, true},
    {"fi reconstruct_previous_depth", DUMMY_BINDS, 6, true},
    {"fi game_motion_vector_field", DUMMY_BINDS, 8, true},
    {"fi game_vector_field_pyramid", DUMMY_BINDS, 18, true},
    {"fi optical_flow_vector_field", DUMMY_BINDS, 8, true},
    {"fi disocclusion_mask", DUMMY_BINDS, 9, true},
    {"fi interpolate", DUMMY_BINDS, 11, true},
    {"fi inpainting_pyramid", DUMMY_BINDS, 17, true},
    {"fi inpainting", DUMMY_BINDS, 6, true},
};

struct Pipeline {
    VkDescriptorSetLayout set = VK_NULL_HANDLE;
    VkPipelineLayout layout = VK_NULL_HANDLE;
    VkPipeline pipeline = VK_NULL_HANDLE;
};
struct Resource {
    VkImageView view = VK_NULL_HANDLE;
    VkBuffer buffer = VK_NULL_HANDLE;
    VkDeviceSize offset = 0;
    VkDeviceSize size = 0;
};
#include "cut/fsr3fi_drs_image.inc"
;
#include "cut/fsr3fi_drs_state.inc"
;
static State g;

enum EventKind { EV_BARRIER, EV_CLEAR, EV_DISPATCH, EV_COPY };
struct Event {
    EventKind kind;
    VkPipelineStageFlags2 src_stage = 0, dst_stage = 0;
    VkAccessFlags2 src_access = 0, dst_access = 0;
    VkImage image = VK_NULL_HANDLE;
    size_t pass = P_COUNT;
    uint32_t pushed_writes = 0;
};
static std::vector<Event> events;
static size_t bound_pass = P_COUNT;
static uint32_t last_pushed = 0;

static bool gprof_begin(VkCommandBuffer) { return false; }
static void gprof_end(VkCommandBuffer, const std::string&) {}
static void memory_barrier(VkCommandBuffer, VkPipelineStageFlags2 ss, VkAccessFlags2 sa,
                           VkPipelineStageFlags2 ds, VkAccessFlags2 da) {
    Event e{EV_BARRIER};
    e.src_stage = ss;
    e.src_access = sa;
    e.dst_stage = ds;
    e.dst_access = da;
    events.push_back(e);
}
static void vkCmdBindPipeline(VkCommandBuffer, VkPipelineBindPoint, VkPipeline p) {
    bound_pass = (size_t)(uintptr_t)p - 1;
}
static void vkCmdPushDescriptorSetKHR(VkCommandBuffer, VkPipelineBindPoint, VkPipelineLayout, uint32_t,
                                      uint32_t count, const VkWriteDescriptorSet*) {
    last_pushed = count;
}
static void vkCmdDispatch(VkCommandBuffer, uint32_t, uint32_t, uint32_t) {
    Event e{EV_DISPATCH};
    e.pass = bound_pass;
    e.pushed_writes = last_pushed;
    events.push_back(e);
}
static void vkCmdClearColorImage(VkCommandBuffer, VkImage img, VkImageLayout, const VkClearColorValue*, uint32_t,
                                 const VkImageSubresourceRange*) {
    Event e{EV_CLEAR};
    e.image = img;
    events.push_back(e);
}
static void clear_images(VkCommandBuffer cmd, std::initializer_list<const Image*> images) {
    const VkClearColorValue zero{};
    for (const Image* t : images)
        if (t->image) vkCmdClearColorImage(cmd, t->image, VK_IMAGE_LAYOUT_GENERAL, &zero, 1, &ALL_LEVELS);
}
static void vkCmdCopyImage(VkCommandBuffer, VkImage, VkImageLayout, VkImage dst, VkImageLayout, uint32_t,
                           const VkImageCopy*) {
    Event e{EV_COPY};
    e.image = dst;
    events.push_back(e);
}

#include "cut/fsr3fi_barriers_record.inc"

struct FakeInputs {
    VkImageView color = (VkImageView)(uintptr_t)0x101;
    VkImage color_image = (VkImage)(uintptr_t)0x102;
    VkImageView depth = (VkImageView)(uintptr_t)0x103;
    VkImageView motion = (VkImageView)(uintptr_t)0x104;
    VkImageView present = VK_NULL_HANDLE;
};

static void init_state() {
    g = State{};
    uint64_t id = 0x1000;
    auto init_img = [&](Image& img, uint32_t levels = 1) {
        img.image = (VkImage)(uintptr_t)(id += 0x10);
        img.view = (VkImageView)(uintptr_t)(id + 1);
        img.level_count = levels;
        for (uint32_t l = 0; l < levels; l++) img.levels.push_back((VkImageView)(uintptr_t)(id + 2 + l));
    };
    for (size_t i = 0; i < P_COUNT; i++) {
        g.passes[i].pipeline = (VkPipeline)(uintptr_t)(i + 1);
        g.passes[i].layout = (VkPipelineLayout)(uintptr_t)(0x200 + i);
    }
    g.linear = (VkSampler)(uintptr_t)0x300;
    g.counters = (VkBuffer)(uintptr_t)0x400;
    g.width = 1920;
    g.height = 1080;
    g.render_width = 1280;
    g.render_height = 720;
    g.of_half_res = true;
    g.of_width = 960;
    g.of_height = 540;
    g.of_levels = 6;
    for (uint32_t l = 0; l < g.of_levels; l++) {
        g.flow_width[l] = std::max(1u, 120u >> l);
        g.flow_height[l] = std::max(1u, 68u >> l);
    }
    for (int i = 0; i < 2; i++) {
        init_img(g.of_luma[i], 7);
        for (uint32_t l = 0; l < g.of_levels; l++) init_img(g.of_flow[i][l]);
    }
    init_img(g.of_vector);
    init_img(g.of_confidence);
    init_img(g.of_scd_histogram);
    init_img(g.of_scd_previous_histogram);
    init_img(g.of_scd_temp);
    init_img(g.of_scd_output);
    init_img(g.fi_dilated_depth);
    init_img(g.fi_dilated_motion_vectors);
    init_img(g.fi_reconstructed_depth_previous);
    init_img(g.fi_reconstructed_depth_interpolated);
    init_img(g.fi_game_mv_x);
    init_img(g.fi_game_mv_y);
    init_img(g.fi_of_mv_x);
    init_img(g.fi_of_mv_y);
    init_img(g.fi_disocclusion_mask);
    init_img(g.fi_inpainting_pyramid, 13);
    init_img(g.fi_previous_source);
    init_img(g.fi_distortion_field);
    for (uint32_t i = 0; i < kMaxMade; i++) init_img(g.made[i]);
    g.ready = kMaxMade;
}

static void run_dispatch(bool reset, uint32_t count) {
    events.clear();
    const VkCommandBuffer cmd = (VkCommandBuffer)(uintptr_t)1;
    const FakeInputs in{};
    const bool hudless = false;
    const int32_t rw = (int32_t)g.render_width, rh = (int32_t)g.render_height;
    const int32_t uw = (int32_t)g.width, uh = (int32_t)g.height;
    const uint32_t luma_groups[2]{30, 17};
    const uint32_t game_groups[2]{20, 12};
    const uint32_t frame_groups[2]{30, 17};
    const Resource cb_fi{VK_NULL_HANDLE, g.counters, 0, 176};
    const auto cb_fi_of = [&](uint32_t) { return cb_fi; };
    const Resource cb_game_pyramid{VK_NULL_HANDLE, g.counters, 0, 16};
    const Resource cb_frame_pyramid{VK_NULL_HANDLE, g.counters, 0, 16};
    const Resource cb_of_spd{VK_NULL_HANDLE, g.counters, 0, 32};
    const auto cb_of = [&](uint32_t) { return Resource{VK_NULL_HANDLE, g.counters, 0, 32}; };
    const Resource counters{VK_NULL_HANDLE, g.counters, 0, kCountersBytes};
#include "cut/fsr3fi_barriers_dispatch.inc"
}

static size_t find_dispatch(size_t pass, size_t start = 0) {
    for (size_t i = start; i < events.size(); i++)
        if (events[i].kind == EV_DISPATCH && events[i].pass == pass) return i;
    return events.size();
}

static int barriers_between(size_t a, size_t b) {
    int n = 0;
    for (size_t i = a + 1; i < b; i++)
        if (events[i].kind == EV_BARRIER) n++;
    return n;
}

TEST_CASE("FSR 3.1 FI: 2x frame narrows ALL_COMMANDS barriers, hoists i==0 clear, and overlaps independent passes") {
    init_state();
    run_dispatch(false, 1);

    // 1. No ALL_COMMANDS_BIT anywhere, and total barrier count is 6 fewer than baseline (31 vs 37 for 6 OF levels).
    int total_barriers = 0;
    for (const auto& e : events) {
        if (e.kind == EV_BARRIER) {
            total_barriers++;
            CHECK((e.src_stage & VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT) == 0);
            CHECK((e.dst_stage & VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT) == 0);
        }
    }
    const int baseline_barriers = 20 + 3 * (int)g.of_levels - 1;   // 37 for g.of_levels == 6
    CHECK(total_barriers == baseline_barriers - 6);

    // 1b. Entry barrier makes upstream graphics/compute/transfer writes visible to clears and first dispatches.
    REQUIRE(!events.empty());
    CHECK(events[0].kind == EV_BARRIER);
    CHECK((events[0].src_stage & (VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT |
                                  VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT |
                                  VK_PIPELINE_STAGE_2_TRANSFER_BIT)) ==
          (VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT |
           VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT |
           VK_PIPELINE_STAGE_2_TRANSFER_BIT));
    CHECK((events[0].src_access & (VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT |
                                   VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT |
                                   VK_ACCESS_2_SHADER_WRITE_BIT |
                                   VK_ACCESS_2_TRANSFER_WRITE_BIT)) ==
          (VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT |
           VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT |
           VK_ACCESS_2_SHADER_WRITE_BIT |
           VK_ACCESS_2_TRANSFER_WRITE_BIT));
    CHECK(events[0].dst_stage == (VK_PIPELINE_STAGE_2_TRANSFER_BIT | VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT));
    CHECK(events[0].dst_access == (VK_ACCESS_2_SHADER_READ_BIT | VK_ACCESS_2_SHADER_WRITE_BIT |
                                   VK_ACCESS_2_TRANSFER_WRITE_BIT));

    // 2. fi_reconstructed_depth_interpolated cleared once, before the first dispatch (hoisted i == 0),
    //    followed by a TRANSFER -> COMPUTE barrier with transfer-write -> shader read/write visibility.
    size_t first_dispatch = events.size();
    for (size_t i = 0; i < events.size(); i++) {
        if (events[i].kind == EV_DISPATCH) {
            first_dispatch = i;
            break;
        }
    }
    REQUIRE(first_dispatch < events.size());
    REQUIRE(first_dispatch > 0);
    CHECK(events[first_dispatch - 1].kind == EV_BARRIER);
    CHECK(events[first_dispatch - 1].src_stage == VK_PIPELINE_STAGE_2_TRANSFER_BIT);
    CHECK(events[first_dispatch - 1].src_access == VK_ACCESS_2_TRANSFER_WRITE_BIT);
    CHECK(events[first_dispatch - 1].dst_stage == VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT);
    CHECK(events[first_dispatch - 1].dst_access == (VK_ACCESS_2_SHADER_READ_BIT | VK_ACCESS_2_SHADER_WRITE_BIT));

    int interp_clears_before = 0, interp_clears_after = 0;
    for (size_t i = 0; i < events.size(); i++) {
        if (events[i].kind == EV_CLEAR && events[i].image == g.fi_reconstructed_depth_interpolated.image) {
            if (i < first_dispatch) interp_clears_before++;
            else interp_clears_after++;
        }
    }
    CHECK(interp_clears_before == 1);
    CHECK(interp_clears_after == 0);

    // 3. Independent sibling passes overlap with 0 barriers between them, and shared barriers carry full access masks.
    const size_t dilate = find_dispatch(P_FI_RECONSTRUCT_AND_DILATE);
    const size_t luma = find_dispatch(P_OF_PREPARE_LUMA);
    REQUIRE(luma < events.size());
    REQUIRE(dilate < luma);
    CHECK(barriers_between(dilate, luma) == 0);

    const size_t rdepth = find_dispatch(P_FI_RECONSTRUCT_PREVIOUS_DEPTH);
    const size_t gmvf = find_dispatch(P_FI_GAME_MOTION_VECTOR_FIELD);
    const size_t ofmvf = find_dispatch(P_FI_OPTICAL_FLOW_VECTOR_FIELD);
    const size_t gpyr = find_dispatch(P_FI_GAME_VECTOR_FIELD_PYRAMID);
    REQUIRE(gpyr < events.size());
    REQUIRE(rdepth < gmvf);
    REQUIRE(gmvf < ofmvf);
    REQUIRE(ofmvf < gpyr);
    CHECK(barriers_between(rdepth, gmvf) == 0);
    CHECK(barriers_between(gmvf, ofmvf) == 0);
    CHECK(barriers_between(ofmvf, gpyr) == 1);
    CHECK(events[ofmvf + 1].kind == EV_BARRIER);
    CHECK(events[ofmvf + 1].src_stage == VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT);
    CHECK(events[ofmvf + 1].src_access == VK_ACCESS_2_SHADER_WRITE_BIT);
    CHECK(events[ofmvf + 1].dst_stage == VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT);
    CHECK(events[ofmvf + 1].dst_access == (VK_ACCESS_2_SHADER_READ_BIT | VK_ACCESS_2_SHADER_WRITE_BIT));
    CHECK(events[gpyr].pushed_writes == 19);
    CHECK(events[luma].pushed_writes == 3);

    // 4. Final made frame: pre-copy and post-copy barriers have exact stages and access masks, with no extra compute barrier.
    const size_t inpaint = find_dispatch(P_FI_INPAINTING);
    REQUIRE(inpaint < events.size());
    size_t copy_idx = events.size();
    for (size_t i = inpaint + 1; i < events.size(); i++) {
        if (events[i].kind == EV_COPY) {
            copy_idx = i;
            break;
        }
    }
    REQUIRE(copy_idx < events.size());
    CHECK(barriers_between(inpaint, copy_idx) == 1);
    CHECK(events[inpaint + 1].kind == EV_BARRIER);
    CHECK(events[inpaint + 1].src_stage == VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT);
    CHECK(events[inpaint + 1].src_access == VK_ACCESS_2_SHADER_WRITE_BIT);
    CHECK(events[inpaint + 1].dst_stage == VK_PIPELINE_STAGE_2_TRANSFER_BIT);
    CHECK(events[inpaint + 1].dst_access == (VK_ACCESS_2_TRANSFER_READ_BIT | VK_ACCESS_2_TRANSFER_WRITE_BIT));

    REQUIRE(copy_idx + 1 < events.size());
    CHECK(events[copy_idx + 1].kind == EV_BARRIER);
    CHECK(events[copy_idx + 1].src_stage == VK_PIPELINE_STAGE_2_TRANSFER_BIT);
    CHECK(events[copy_idx + 1].src_access == VK_ACCESS_2_TRANSFER_WRITE_BIT);
    CHECK(events[copy_idx + 1].dst_stage == (VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_2_TRANSFER_BIT));
    CHECK(events[copy_idx + 1].dst_access == (VK_ACCESS_2_SHADER_READ_BIT | VK_ACCESS_2_TRANSFER_READ_BIT));
}

TEST_CASE("FSR 3.1 FI: multi-frame (count == 2) clears fi_reconstructed_depth_interpolated again for i == 1") {
    init_state();
    run_dispatch(false, 2);

    const size_t first_inpaint = find_dispatch(P_FI_INPAINTING);
    const size_t second_setup = find_dispatch(P_FI_SETUP, first_inpaint + 1);
    REQUIRE(first_inpaint < second_setup);

    // i == 0 keeps its trailing compute barrier; i == 1 clear is bracketed by COMPUTE -> TRANSFER and TRANSFER -> COMPUTE.
    int mid_clears = 0;
    size_t clear_idx = events.size();
    for (size_t i = first_inpaint + 1; i < second_setup; i++) {
        if (events[i].kind == EV_CLEAR && events[i].image == g.fi_reconstructed_depth_interpolated.image) {
            mid_clears++;
            clear_idx = i;
        }
    }
    CHECK(mid_clears == 1);
    REQUIRE(clear_idx > first_inpaint + 1);
    REQUIRE(clear_idx + 1 < second_setup);
    CHECK(events[clear_idx - 1].kind == EV_BARRIER);
    CHECK((events[clear_idx - 1].src_stage & VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT) != 0);
    CHECK((events[clear_idx - 1].dst_stage & VK_PIPELINE_STAGE_2_TRANSFER_BIT) != 0);
    CHECK(events[clear_idx + 1].kind == EV_BARRIER);
    CHECK((events[clear_idx + 1].src_stage & VK_PIPELINE_STAGE_2_TRANSFER_BIT) != 0);
    CHECK((events[clear_idx + 1].dst_stage & VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT) != 0);
}

TEST_CASE("FSR 3.1 FI: count == 0 (!reset) skips fi_reconstructed_depth_interpolated clear and keeps narrow barriers") {
    init_state();
    run_dispatch(false, 0);

    int interp_clears = 0;
    for (const auto& e : events) {
        if (e.kind == EV_BARRIER) {
            CHECK((e.src_stage & VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT) == 0);
            CHECK((e.dst_stage & VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT) == 0);
        }
        if (e.kind == EV_CLEAR && e.image == g.fi_reconstructed_depth_interpolated.image) interp_clears++;
    }
    CHECK(interp_clears == 0);
    const size_t dilate = find_dispatch(P_FI_RECONSTRUCT_AND_DILATE);
    const size_t luma = find_dispatch(P_OF_PREPARE_LUMA);
    REQUIRE(dilate < luma);
    CHECK(barriers_between(dilate, luma) == 0);
    CHECK(find_dispatch(P_FI_SETUP) == events.size());
}

TEST_CASE("FSR 3.1 FI: reset frame skips fi_reconstructed_depth_interpolated clear and clears history") {
    init_state();
    run_dispatch(true, 1);

    int interp_clears = 0, luma_clears = 0;
    for (const auto& e : events) {
        if (e.kind == EV_CLEAR && e.image == g.fi_reconstructed_depth_interpolated.image) interp_clears++;
        if (e.kind == EV_CLEAR && (e.image == g.of_luma[0].image || e.image == g.of_luma[1].image)) luma_clears++;
    }
    CHECK(interp_clears == 0);
    CHECK(luma_clears == 2);
}
