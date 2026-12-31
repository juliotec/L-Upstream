// (longshot) AMD FSR 3.1's upscaler on the Direct3D 12 back end: see d3d_fsr3.h. The passes, their order, the images and the
// constants are gpu/vk/vk_fsr3.cpp's, which has them from AMD's SDK (ffx_fsr3upscaler.cpp); the SPIR-V is the same, translated
// as the back end's other passes are (builtin_pass). The single-pass downsampler runs as its variant without wave operations.
#include "d3d_fsr3.h"

#include <algorithm>
#include <cfloat>
#include <chrono>
#include <cmath>
#include <cstring>
#include <initializer_list>
#include <utility>
#include <vector>

#include "../vk/fsr3_math.h"
#include "../vk/shaders/fsr3_accumulate_comp_spv.h"
#include "../vk/shaders/fsr3_luma_instability_comp_spv.h"
#include "../vk/shaders/fsr3_luma_pyramid_nowave_comp_spv.h"
#include "../vk/shaders/fsr3_prepare_inputs_comp_spv.h"
#include "../vk/shaders/fsr3_prepare_reactivity_comp_spv.h"
#include "../vk/shaders/fsr3_shading_change_comp_spv.h"
#include "../vk/shaders/fsr3_shading_change_pyramid_nowave_comp_spv.h"

#include "d3d_recorder.h"

namespace d3d {

namespace {

constexpr uint32_t kSpdMips = 6;

/// cbFSR3Upscaler, as vk_fsr3.cpp and AMD's SDK lay it out
struct Constants {
    int32_t render_size[2], previous_render_size[2], upscale_size[2], previous_upscale_size[2], max_render_size[2], max_upscale_size[2];
    float device_to_view_depth[4];
    float jitter[2], previous_jitter[2], motion_vector_scale[2], downscale_factor[2], motion_vector_jitter_cancellation[2];
    float tan_half_fov, jitter_phase_count, delta_time, delta_pre_exposure, view_space_to_meters, frame_index, velocity_factor,
        reactiveness_scale, shading_change_scale, accumulation_added_per_frame, min_disocclusion_accumulation;
};
static_assert(sizeof(Constants) == 148, "cbFSR3Upscaler must match the SDK's layout");
struct SpdConstants {
    uint32_t mips, num_work_groups, work_group_offset[2], render_size[2];
};

struct Image {
    Ref<ID3D12Resource> res;
    DXGI_FORMAT format = DXGI_FORMAT_UNKNOWN;
    uint32_t width = 0, height = 0, levels = 1;
    D3D12_RESOURCE_STATES state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
};

struct Passes {
    BuiltinPass *inputs = nullptr, *luma_pyramid = nullptr, *change_pyramid = nullptr, *change = nullptr, *reactivity = nullptr,
                *instability = nullptr, *accumulate = nullptr;
};

struct Fsr3State {
    bool tried = false, ok = false;
    Passes p;
    // (AMD's internal images; the pairs change places each frame)
    Image accumulation[2], luma[2], luma_history[2], upscaled[2];
    Image farthest_depth, shading_change, new_locks, spd_mips, farthest_mip1, dilated_motion, dilated_depth, nearest_depth,
        dilated_masks, frame_info, spd_atomic, lut, no_reactive;
    Ref<ID3D12Resource> zeros;   // (never written: what the clears copy from)
    uint32_t zeros_pitch = 0;
    uint32_t mw = 0, mh = 0, ow = 0, oh = 0;   // (the images' largest render size, and the output's)
    int32_t last_render[2]{}, last_upscale[2]{};
    float last_jitter[2]{}, frame_index = 0;
    uint32_t parity = 0;
    bool first = true;
    std::chrono::steady_clock::time_point last{};
    std::vector<std::pair<uint64_t, ID3D12Resource*>> retired;
};
Fsr3State& st() {
    static Fsr3State& s = *new Fsr3State;   // (never destroyed: as the chain's)
    return s;
}

std::vector<Image*> all_images(Fsr3State& s) {
    return {&s.accumulation[0], &s.accumulation[1], &s.luma[0], &s.luma[1], &s.luma_history[0], &s.luma_history[1], &s.upscaled[0],
            &s.upscaled[1], &s.farthest_depth, &s.shading_change, &s.new_locks, &s.spd_mips, &s.farthest_mip1, &s.dilated_motion,
            &s.dilated_depth, &s.nearest_depth, &s.dilated_masks, &s.frame_info, &s.spd_atomic, &s.lut, &s.no_reactive};
}

void retire(Fsr3State& s, Ref<ID3D12Resource>& r) {
    if (r) s.retired.push_back({dev.signaled + 1, std::exchange(r.p, nullptr)});
}

bool make(Fsr3State& s, Image& im, DXGI_FORMAT format, uint32_t w, uint32_t h, uint32_t levels = 1) {
    retire(s, im.res);
    im.format = format, im.width = std::max(1u, w), im.height = std::max(1u, h), im.levels = levels;
    im.state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    rd.Width = im.width, rd.Height = im.height, rd.DepthOrArraySize = 1, rd.MipLevels = (UINT16)levels;
    rd.Format = format;
    rd.SampleDesc.Count = 1;
    rd.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    // (D3D12 makes a committed resource's memory zero)
    return device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, im.state, nullptr, IID_PPV_ARGS(im.res.put())),
                     "CreateCommittedResource (an FSR 3.1 image)");
}

bool make_zeros(Fsr3State& s, uint32_t w, uint32_t h) {
    retire(s, s.zeros);
    s.zeros_pitch = (w * 4 + D3D12_TEXTURE_DATA_PITCH_ALIGNMENT - 1) / D3D12_TEXTURE_DATA_PITCH_ALIGNMENT * D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = (UINT64)s.zeros_pitch * h;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    return device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr,
                                                      IID_PPV_ARGS(s.zeros.put())),
                     "CreateCommittedResource (FSR 3.1's zeros)");
}

void to(Image& im, D3D12_RESOURCE_STATES state, std::vector<D3D12_RESOURCE_BARRIER>& b) {
    if (im.state == state) return;
    D3D12_RESOURCE_BARRIER x{};
    x.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    x.Transition.pResource = im.res.get();
    x.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    x.Transition.StateBefore = im.state, x.Transition.StateAfter = state;
    b.push_back(x);
    im.state = state;
}
void flush(ID3D12GraphicsCommandList* l, std::vector<D3D12_RESOURCE_BARRIER>& b) {
    if (!b.empty()) l->ResourceBarrier((UINT)b.size(), b.data());
    b.clear();
}

/// Level of im copied from a buffer's bytes at offset, rows pitch apart (im in COPY_DEST)
void copy_in(ID3D12GraphicsCommandList* l, Image& im, uint32_t level, ID3D12Resource* buffer, uint64_t offset, uint32_t pitch) {
    D3D12_TEXTURE_COPY_LOCATION dst{}, src{};
    dst.pResource = im.res.get(), dst.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, dst.SubresourceIndex = level;
    src.pResource = buffer, src.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    src.PlacedFootprint.Offset = offset;
    src.PlacedFootprint.Footprint = {im.format, std::max(1u, im.width >> level), std::max(1u, im.height >> level), 1, pitch};
    l->CopyTextureRegion(&dst, 0, 0, 0, &src, nullptr), list_copied();
}

/// Images set to zero, all their levels
bool clear(Fsr3State& s, std::initializer_list<Image*> images) {
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    std::vector<D3D12_RESOURCE_BARRIER> b;
    for (Image* im : images) to(*im, D3D12_RESOURCE_STATE_COPY_DEST, b);
    flush(l, b);
    for (Image* im : images)
        for (uint32_t k = 0; k < im->levels; k++) copy_in(l, *im, k, s.zeros.get(), 0, s.zeros_pitch);
    return true;
}

/// An image from bytes of the CPU's (one row, 256 bytes at the most)
bool write(Image& im, const void* data, size_t n) {
    ID3D12Resource* buffer = nullptr;
    uint64_t at = 0;
    uint8_t* p = ring_upload(256, D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, &buffer, &at);
    if (!p) return false;
    std::memset(p, 0, 256);
    std::memcpy(p, data, std::min<size_t>(n, 256));
    ID3D12GraphicsCommandList* l = cmd();   // (after the ring, which may have sent the list on)
    if (!l) return false;
    std::vector<D3D12_RESOURCE_BARRIER> b;
    to(im, D3D12_RESOURCE_STATE_COPY_DEST, b);
    flush(l, b);
    copy_in(l, im, 0, buffer, at, 256);
    return true;
}

/// What a pass samples: an image of ours, or one of the chain's
struct In {
    Image* own = nullptr;
    ID3D12Resource* res = nullptr;
    DXGI_FORMAT format = DXGI_FORMAT_UNKNOWN;
    In(Image& im) : own(&im), res(im.res.get()), format(im.format) {}
    In(ID3D12Resource* r, DXGI_FORMAT f) : res(r), format(f) {}
};
/// What it writes, and which level
struct Out {
    Image* own = nullptr;
    ID3D12Resource* res = nullptr;
    DXGI_FORMAT format = DXGI_FORMAT_UNKNOWN;
    uint32_t level = 0;
    Out(Image& im, uint32_t k = 0) : own(&im), res(im.res.get()), format(im.format), level(std::min(k, im.levels - 1)) {}
    Out(ID3D12Resource* r, DXGI_FORMAT f) : res(r), format(f) {}
};

bool run(BuiltinPass* pass, std::initializer_list<In> in, std::initializer_list<Out> out, std::initializer_list<BuiltinConstants> constants,
         uint32_t gx, uint32_t gy) {
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    std::vector<D3D12_RESOURCE_BARRIER> b;
    for (const In& i : in)
        if (i.own) to(*i.own, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, b);
    for (const Out& o : out)
        if (o.own) to(*o.own, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, b);
    flush(l, b);
    D3D12_SAMPLER_DESC samplers[2]{};   // (s0 the nearest texel, s1 linear: the passes' 1000 and 1001)
    for (D3D12_SAMPLER_DESC& d : samplers) {
        d.Filter = &d == samplers ? D3D12_FILTER_MIN_MAG_MIP_POINT : D3D12_FILTER_MIN_MAG_MIP_LINEAR;
        d.AddressU = d.AddressV = d.AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        d.MaxAnisotropy = 1;
        d.ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER;
        d.MaxLOD = D3D12_FLOAT32_MAX;
    }
    return builtin_dispatch(
        pass,
        [&](const D3D12_CPU_DESCRIPTOR_HANDLE* at) {
            for (const In& i : in) {
                D3D12_SHADER_RESOURCE_VIEW_DESC d{};
                d.Format = i.format;
                d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
                d.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
                d.Texture2D.MipLevels = i.own ? i.own->levels : 1;
                view_srv(i.res, &d, *at++);
            }
            for (const Out& o : out) {
                D3D12_UNORDERED_ACCESS_VIEW_DESC d{};
                d.Format = o.format;
                d.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D;
                d.Texture2D.MipSlice = o.level;
                view_uav(o.res, nullptr, &d, *at++);
            }
            return true;
        },
        samplers, nullptr, 0, std::max(1u, gx), std::max(1u, gy), constants.begin());
}

bool make_passes(Fsr3State& s) {
    if (s.tried) return s.ok;
    s.tried = true;
#define PASS(to, name, spv, srvs, uavs, cbvs) to = builtin_pass("FSR 3.1's " name, spv, sizeof spv / 4, srvs, uavs, cbvs, 2)
    PASS(s.p.inputs, "prepare_inputs", FSR3_PREPARE_INPUTS_COMP_SPV, 3, 5, 1);
    PASS(s.p.luma_pyramid, "luma_pyramid", FSR3_LUMA_PYRAMID_NOWAVE_COMP_SPV, 2, 9, 2);
    PASS(s.p.change_pyramid, "shading_change_pyramid", FSR3_SHADING_CHANGE_PYRAMID_NOWAVE_COMP_SPV, 4, 7, 2);
    PASS(s.p.change, "shading_change", FSR3_SHADING_CHANGE_COMP_SPV, 1, 1, 1);
    PASS(s.p.reactivity, "prepare_reactivity", FSR3_PREPARE_REACTIVITY_COMP_SPV, 9, 3, 1);
    PASS(s.p.instability, "luma_instability", FSR3_LUMA_INSTABILITY_COMP_SPV, 7, 2, 1);
    PASS(s.p.accumulate, "accumulate", FSR3_ACCUMULATE_COMP_SPV, 9, 3, 1);
#undef PASS
    s.ok = s.p.inputs && s.p.luma_pyramid && s.p.change_pyramid && s.p.change && s.p.reactivity && s.p.instability && s.p.accumulate;
    if (s.ok) logf("d3d12: AMD FSR 3.1: its passes are ready");
    return s.ok;
}

}  // namespace

void fsr3_tidy(bool all) {
    Fsr3State& s = st();
    if (all) {
        for (Image* im : all_images(s)) retire(s, im->res);
        retire(s, s.zeros);
        s.mw = s.mh = s.ow = s.oh = 0;
    }
    const uint64_t done = dev.fence ? dev.fence->GetCompletedValue() : 0;
    std::erase_if(s.retired, [&](const std::pair<uint64_t, ID3D12Resource*>& r) { return r.first <= done && (r.second->Release(), true); });
}

int fsr3_prepare(uint32_t rw, uint32_t rh, uint32_t ow, uint32_t oh, bool dynamic, uint32_t* in_w, uint32_t* in_h, const char** why) {
    Fsr3State& s = st();
    fsr3_tidy(false);
    if (!make_passes(s)) return *why = "its passes were not made", -1;
    const bool fits = s.ow == ow && s.oh == oh && (dynamic ? rw <= s.mw && rh <= s.mh : rw == s.mw && rh == s.mh);
    if (!fits) {
        const uint32_t mw = dynamic ? std::max(rw, ow) : rw, mh = dynamic ? std::max(rh, oh) : rh;
        const uint32_t hw = std::max(1u, mw / 2), hh = std::max(1u, mh / 2);
        bool made = make_zeros(s, mw, mh);
        for (int i = 0; i < 2; i++) {
            made = made && make(s, s.accumulation[i], DXGI_FORMAT_R8_UNORM, mw, mh);
            made = made && make(s, s.luma[i], DXGI_FORMAT_R16_FLOAT, mw, mh);
            made = made && make(s, s.luma_history[i], DXGI_FORMAT_R8G8B8A8_UNORM, mw, mh);
            made = made && make(s, s.upscaled[i], DXGI_FORMAT_R16G16B16A16_FLOAT, ow, oh);
        }
        const uint32_t levels = (uint32_t)std::floor(std::log2((float)std::max(hw, hh))) + 1;
        made = made && make(s, s.farthest_depth, DXGI_FORMAT_R16_FLOAT, mw, mh);
        made = made && make(s, s.shading_change, DXGI_FORMAT_R8_UNORM, hw, hh);
        made = made && make(s, s.new_locks, DXGI_FORMAT_R8_UNORM, ow, oh);
        made = made && make(s, s.spd_mips, DXGI_FORMAT_R16G16_FLOAT, hw, hh, std::min(levels, kSpdMips));
        made = made && make(s, s.farthest_mip1, DXGI_FORMAT_R16_FLOAT, hw, hh);
        made = made && make(s, s.dilated_motion, DXGI_FORMAT_R16G16_FLOAT, mw, mh);
        made = made && make(s, s.dilated_depth, DXGI_FORMAT_R32_FLOAT, mw, mh);
        made = made && make(s, s.nearest_depth, DXGI_FORMAT_R32_UINT, mw, mh);
        made = made && make(s, s.dilated_masks, DXGI_FORMAT_R8G8B8A8_UNORM, mw, mh);
        made = made && make(s, s.frame_info, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 1);
        made = made && make(s, s.spd_atomic, DXGI_FORMAT_R32_UINT, 1, 1);
        made = made && make(s, s.lut, DXGI_FORMAT_R16_SNORM, 128, 1);
        made = made && make(s, s.no_reactive, DXGI_FORMAT_R8_UNORM, 1, 1);
        s.first = true, s.parity = 0;
        if (!made) {
            fsr3_tidy(true);
            return *why = "its images were not made", 0;
        }
        s.mw = mw, s.mh = mh, s.ow = ow, s.oh = oh;
        logf("d3d12: AMD FSR 3.1: %ux%u -> %ux%u (its images for up to %ux%u)", rw, rh, ow, oh, mw, mh);
    }
    *in_w = s.mw, *in_h = s.mh;
    return fits ? 1 : 2;
}

bool fsr3_execute(const Fsr3Frame& f) {
    Fsr3State& s = st();
    lsvk::fsr3_math::Camera camera;
    if (!s.ok || !s.mw || !lsvk::fsr3_math::camera_from_projection(f.projection, camera)) return false;
    const bool first = s.first, reset = f.reset || first;
    const int32_t rw = (int32_t)f.render_w, rh = (int32_t)f.render_h, ow = (int32_t)s.ow, oh = (int32_t)s.oh;
    const auto now = std::chrono::steady_clock::now();
    const float ms = s.last.time_since_epoch().count() && !reset
                         ? (float)std::min(250.0, std::chrono::duration<double, std::milli>(now - s.last).count()) : 16.667f;
    s.last = now;

    Constants k{};
    k.render_size[0] = rw, k.render_size[1] = rh;
    k.upscale_size[0] = k.max_upscale_size[0] = ow, k.upscale_size[1] = k.max_upscale_size[1] = oh;
    k.max_render_size[0] = (int32_t)s.mw, k.max_render_size[1] = (int32_t)s.mh;
    for (int i = 0; i < 2; i++) {
        k.previous_render_size[i] = first ? k.render_size[i] : s.last_render[i];
        k.previous_upscale_size[i] = first ? k.upscale_size[i] : s.last_upscale[i];
        k.jitter[i] = f.jitter[i];
        k.previous_jitter[i] = first ? f.jitter[i] : s.last_jitter[i];
        s.last_render[i] = k.render_size[i], s.last_upscale[i] = k.upscale_size[i], s.last_jitter[i] = f.jitter[i];
    }
    std::memcpy(k.device_to_view_depth, camera.device_to_view_depth, sizeof k.device_to_view_depth);
    k.tan_half_fov = camera.tan_half_fov_x;
    k.motion_vector_scale[0] = 1.0f / (float)std::max(1, rw), k.motion_vector_scale[1] = 1.0f / (float)std::max(1, rh);
    k.downscale_factor[0] = (float)rw / (float)std::max(1, ow), k.downscale_factor[1] = (float)rh / (float)std::max(1, oh);
    k.jitter_phase_count = (float)std::max(1u, f.phases);
    k.delta_time = std::clamp(ms / 1000.0f, 0.0f, 1.0f);
    k.delta_pre_exposure = k.view_space_to_meters = 1.0f;
    s.frame_index = reset ? 0.0f : s.frame_index + 1.0f;
    k.frame_index = s.frame_index;
    k.velocity_factor = k.reactiveness_scale = k.shading_change_scale = 1.0f;   // (the SDK's defaults, as vk_fsr3.cpp)
    k.accumulation_added_per_frame = 1.0f / 3.0f, k.min_disocclusion_accumulation = -1.0f / 3.0f;
    const uint32_t sx = (f.render_w - 1) / 64 + 1, sy = (f.render_h - 1) / 64 + 1;
    SpdConstants spd{};
    spd.mips = (uint32_t)std::min(std::floor(std::log2((float)std::max(f.render_w, f.render_h))), 12.0f);
    spd.num_work_groups = sx * sy;
    spd.render_size[0] = f.render_w, spd.render_size[1] = f.render_h;
    const BuiltinConstants cb{&k, sizeof k}, cs{&spd, sizeof spd};

    if (first) {   // (the accumulate pass's Lanczos weights, as the SDK builds them)
        int16_t weights[128];
        for (int i = 0; i < 128; i++) {
            const float x = 2.0f * (float)i / 127.0f, px = 3.14159265358979f * x;
            const float y = std::abs(x) < FLT_EPSILON ? 1.0f : (std::sin(px) / px) * (std::sin(0.5f * px) / (0.5f * px));
            weights[i] = (int16_t)std::lround(y * 32767.0f);
        }
        if (!write(s.lut, weights, sizeof weights)) return false;
    }
    const uint32_t p = s.parity, q = p ^ 1u;
    if (!clear(s, {&s.nearest_depth, &s.spd_atomic, &s.spd_mips})) return false;
    if (reset) {
        const float info[4] = {-1.0f, 1.0f, 0.0f, 0.0f};
        if (!clear(s, {&s.accumulation[p]}) || !write(s.frame_info, info, sizeof info)) return false;
    }
    const In color{f.color, DXGI_FORMAT_R16G16B16A16_FLOAT}, depth{f.depth, DXGI_FORMAT_R32_FLOAT}, motion{f.motion, DXGI_FORMAT_R16G16_FLOAT};
    const auto groups = [](int32_t n) { return ((uint32_t)std::max(1, n) + 7) / 8; };
    Image& luma = s.luma[p];
    bool ok = run(s.p.inputs, {motion, depth, color}, {s.dilated_motion, s.dilated_depth, s.nearest_depth, s.farthest_depth, luma}, {cb},
                  groups(rw), groups(rh));
    ok = ok && run(s.p.luma_pyramid, {luma, s.farthest_depth},
                   {s.spd_atomic, s.frame_info, {s.spd_mips, 0}, {s.spd_mips, 1}, {s.spd_mips, 2}, {s.spd_mips, 3}, {s.spd_mips, 4},
                    {s.spd_mips, 5}, s.farthest_mip1},
                   {cb, cs}, sx, sy);
    // (the two pyramids share the counter that elects the group finishing the chain: from 0 for each, vk_fsr3.cpp)
    ok = ok && clear(s, {&s.spd_atomic});
    ok = ok && run(s.p.change_pyramid, {luma, s.luma[q], s.dilated_motion, s.frame_info},
                   {s.spd_atomic, {s.spd_mips, 0}, {s.spd_mips, 1}, {s.spd_mips, 2}, {s.spd_mips, 3}, {s.spd_mips, 4}, {s.spd_mips, 5}},
                   {cb, cs}, sx, sy);
    ok = ok && run(s.p.change, {s.spd_mips}, {s.shading_change}, {cb}, groups(rw / 2), groups(rh / 2));
    ok = ok && run(s.p.reactivity,
                   {s.nearest_depth, s.dilated_motion, s.dilated_depth, s.no_reactive, s.no_reactive, s.accumulation[p], s.shading_change,
                    luma, s.frame_info},
                   {s.dilated_masks, s.new_locks, s.accumulation[q]}, {cb}, groups(rw), groups(rh));
    ok = ok && run(s.p.instability,
                   {s.frame_info, s.dilated_masks, s.dilated_motion, s.frame_info, s.luma_history[p], s.farthest_mip1, luma},
                   {s.luma_history[q], s.farthest_depth}, {cb}, groups(rw), groups(rh));
    ok = ok && run(s.p.accumulate,
                   {s.frame_info, s.dilated_masks, s.dilated_motion, s.upscaled[p], s.lut, s.farthest_mip1, luma, s.farthest_depth, color},
                   {s.upscaled[q], Out{f.output, DXGI_FORMAT_R16G16B16A16_FLOAT}, s.new_locks}, {cb}, groups(ow), groups(oh));
    if (!ok) return false;   // (first stays: the next frame starts again)
    s.first = false, s.parity = q;
    return true;
}

}  // namespace d3d
