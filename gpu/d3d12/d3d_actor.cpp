// (longshot) The characters' own motion on the Direct3D 12 back end (docs/d3d12.md section 9). The game gives no motion vectors:
// dlss_prep.comp makes the camera's from the scene's depth, so Link walking had the motion of the ground behind him, and XeSS
// blended his old places into the picture (the afterimages). This is gpu/vk/vk_temporal.cpp actor_motion with its shaders
// (shaders/dlss_actor.vert, dlss_actor.frag) in HLSL; the pairing of a model's copies from frame to frame is the same code
// (gpu/vk/dlss_actor.h).
//
//  - at a skinned draw into the scene (actor_note): its layout (skin_layout.h), its origin and the bones its vertices use, read
//    as the draw reads them (ub_read)
//  - at the upscale (actor_draw): each is drawn again into the motion image, its vertices and indices read where the game has
//    them, skinned with both frames' poses: where a pixel is the one the scene shows (its depth within 64 steps of the
//    scene's), its motion is from where it is to where it was
// Both frames' poses are kept on the CPU and uploaded together: no buffer outlives a frame. A draw left out (its buffers not
// readable in place, 8-bit indices, no pose of the frame before) keeps the camera's motion.
// RX_D3D12_ACTOR_MOTION=0: the camera's motion alone, as before.
#include "d3d_actor.h"
#include "d3d_recorder.h"

#include <algorithm>
#include <chrono>
#include <cstring>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "skin_layout.h"

namespace d3d {

namespace {

constexpr size_t kMostSkins = 512;
constexpr uint64_t kPoseBytes = 4ull << 20;   // (both frames' poses of a frame's draws: a bone is 48 bytes)
constexpr uint32_t kMostBones = 280;
constexpr uint32_t kTolerance = 64;           // (depth steps, as the Vulkan back end's)
constexpr float kReach = 60.0f;               // (world units a second: vk_temporal.cpp actor_motion has why)

struct Skin {
    uint64_t key = 0;
    const Target* depth = nullptr;
    uint64_t depth_gpu = 0;
    int64_t frame = 0;
    SkinLayout layout;
    uint64_t vbuf = 0, vsize = 0, ibuf = 0;
    uint32_t stride = 0;
    int itype = 0, count = 0, base_vertex = 0;
    uint32_t nbones = 0;
    uint32_t pose = 0;   // (its bytes in poses: the origin, 4 bytes of padding, the bones)
    float place[3]{};
};
struct Kept {   // (the frame before's draw)
    uint64_t key = 0;
    uint32_t nbones = 0, pose = 0;
    float place[3]{};
};

struct Actors {
    std::vector<Skin> skins;
    std::vector<uint8_t> poses;   // (this frame's draws')
    std::vector<Kept> kept;
    std::vector<uint8_t> kept_poses;
    int64_t kept_frame = 0;
    std::chrono::steady_clock::time_point kept_at{};
    std::unordered_map<uint64_t, uint32_t> model_bones;   // (by model: the bones its vertices use; 0: none readable)
    bool tried = false;
    Ref<ID3D12RootSignature> root;
    Ref<ID3D12PipelineState> pso;
    Ref<ID3D12DescriptorHeap> rtv;
    // (the log: what the last kWindow frames had)
    uint32_t frames = 0;
    uint64_t noted = 0, drawn = 0, unpaired = 0, unreadable = 0;
    bool told = false;
};
Actors& st() {
    static Actors& a = *new Actors;   // (never destroyed: Longshot leaves through ExitProcess with the device alive)
    return a;
}
constexpr uint32_t kWindow = 600;

bool wanted() {
    static const bool on = env_int("RX_D3D12_ACTOR_MOTION", 1) != 0;
    return on;
}

// doc: docs/d3d12.md#9-upscalers-frame-generation-latency
const char kShader[] = R"(
cbuffer Draw : register(b0) {
    int base_vertex; uint count; uint stride; uint nbones;
    uint pos; uint sets; uint formats; uint tolerance;
    uint2 joints; uint2 weights;
};
cbuffer Head : register(b1) {
    float4 current[4];
    float4 previous[4];
    float2 jitter; float2 size;
};
ByteAddressBuffer vb : register(t0);
ByteAddressBuffer pose_now : register(t1);
ByteAddressBuffer pose_then : register(t2);
Texture2D<float> scene_depth : register(t3);
struct V { float4 at : SV_Position; float4 before : TEXCOORD0; };
uint byte_at(uint o) { return (vb.Load(o & ~3u) >> ((o & 3u) * 8u)) & 0xffu; }
uint short_at(uint o) { return byte_at(o) | (byte_at(o + 1u) << 8); }
float3 skinned(ByteAddressBuffer p, uint j, float4 v) {
    uint b = 16u + j * 48u;
    return float3(dot(asfloat(p.Load4(b)), v), dot(asfloat(p.Load4(b + 16u)), v), dot(asfloat(p.Load4(b + 32u)), v));
}
float4 seen(float4 m[4], float4 v) { return float4(dot(m[0], v), dot(m[1], v), dot(m[2], v), dot(m[3], v)); }
V vs(uint id : SV_VertexID) {
    V o;
    o.at = float4(0, 0, 0, -1);
    o.before = 0;
    int vi = base_vertex + int(id);
    if (vi < 0 || uint(vi) >= count) return o;
    uint v = uint(vi) * stride;
    uint3 w = vb.Load3(v + pos);
    float4 p = (formats & 1u) ? float4(f16tof32(w.x), f16tof32(w.x >> 16), f16tof32(w.y), 1) : float4(asfloat(w), 1);
    float3 now = 0, then = 0;
    for (uint s = 0; s < sets; s++) {
        uint n = (formats & (8u << s)) ? 1u : (formats & (32u << s)) ? 2u : 4u;
        bool bytes = (formats & (2u << s)) != 0, whole = (formats & (128u << s)) != 0;
        for (uint k = 0; k < n; k++) {
            uint j = bytes ? byte_at(v + joints[s] + k) : short_at(v + joints[s] + 2u * k);
            float a = whole ? 1.0 : byte_at(v + weights[s] + k) / 255.0;
            if (a <= 0 || j >= nbones) continue;
            now += a * skinned(pose_now, j, p);
            then += a * skinned(pose_then, j, p);
        }
    }
    float4 c = seen(current, float4(now + asfloat(pose_now.Load3(0)), 1));
    o.before = seen(previous, float4(then + asfloat(pose_then.Load3(0)), 1));
    o.at = float4(c.x, c.y, (c.z + c.w) * 0.5, c.w);
    return o;
}
float2 ps(V i) : SV_Target {
    uint scene = asuint(scene_depth.Load(int3(int2(i.at.xy), 0))), here = asuint(i.at.z);
    if (max(scene, here) - min(scene, here) > tolerance || i.before.w <= 1e-6) discard;
    float2 now = float2(i.at.x / size.x * 2 - 1, 1 - i.at.y / size.y * 2) - jitter;
    float2 was = i.before.xy / i.before.w;
    float2 px = float2(was.x - now.x, now.y - was.y) * 0.5 * size;
    if (!all(abs(px) < 16384)) discard;
    return px;
}
)";
struct Draw {
    int32_t base_vertex;
    uint32_t count, stride, nbones, pos, sets, formats, tolerance, joints[2], weights[2];
};
static_assert(sizeof(Draw) == 12 * 4, "the shader's b0");
struct Head {
    float current[16], previous[16], jitter[2], size[2];
};
static_assert(sizeof(Head) == 36 * 4, "the shader's b1");

bool compile(const char* entry, const char* target, Ref<ID3DBlob>& out) {
    using D3DCompileFn = HRESULT(WINAPI*)(LPCVOID src, SIZE_T size, LPCSTR name, const D3D_SHADER_MACRO* defines, void* include,
                                          LPCSTR entry, LPCSTR target, UINT flags1, UINT flags2, ID3DBlob** code,
                                          ID3DBlob** errors);
    HMODULE m = LoadLibraryExW(L"d3dcompiler_47.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    const auto fn = m ? reinterpret_cast<D3DCompileFn>(reinterpret_cast<void*>(GetProcAddress(m, "D3DCompile"))) : nullptr;
    if (!fn) return logf("d3d12: the characters' motion: no d3dcompiler_47.dll in System32"), false;
    constexpr UINT kOptimize3 = 1u << 15;   // (D3DCOMPILE_OPTIMIZATION_LEVEL3)
    Ref<ID3DBlob> errors;
    const HRESULT hr = fn(kShader, sizeof kShader - 1, "d3d_actor", nullptr, nullptr, entry, target, kOptimize3, 0, out.put(), errors.put());
    if (SUCCEEDED(hr) && out) return true;
    logf("d3d12: the characters' motion: its %s did not compile (%#lx): %s", entry, (unsigned long)hr,
         errors ? static_cast<const char*>(errors->GetBufferPointer()) : "");
    return false;
}

bool make() {
    Actors& a = st();
    if (a.tried) return (bool)a.pso;
    a.tried = true;
    Ref<ID3DBlob> vs, ps, blob, err;
    if (!compile("vs", "vs_5_0", vs) || !compile("ps", "ps_5_0", ps)) return false;
    D3D12_DESCRIPTOR_RANGE range{};
    range.RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_SRV;
    range.NumDescriptors = 1, range.BaseShaderRegister = 3;
    D3D12_ROOT_PARAMETER p[6]{};
    p[0].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
    p[0].Constants.Num32BitValues = sizeof(Draw) / 4;
    p[1].ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV;
    p[1].Descriptor.ShaderRegister = 1;
    for (UINT i = 0; i < 3; i++) {
        p[2 + i].ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV;
        p[2 + i].Descriptor.ShaderRegister = i;
        p[2 + i].ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX;
    }
    p[5].ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
    p[5].DescriptorTable.NumDescriptorRanges = 1;
    p[5].DescriptorTable.pDescriptorRanges = &range;
    p[5].ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
    D3D12_ROOT_SIGNATURE_DESC rd{};
    rd.NumParameters = 6, rd.pParameters = p;
    if (FAILED(D3D12SerializeRootSignature(&rd, D3D_ROOT_SIGNATURE_VERSION_1, blob.put(), err.put()))) {
        logf("d3d12: the characters' motion: its root signature: %s", err ? static_cast<const char*>(err->GetBufferPointer()) : "");
        return false;
    }
    if (!device_ok(dev.dev->CreateRootSignature(0, blob->GetBufferPointer(), blob->GetBufferSize(), IID_PPV_ARGS(a.root.put())),
                   "CreateRootSignature (the characters' motion)"))
        return false;
    D3D12_DESCRIPTOR_HEAP_DESC hd{};
    hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, hd.NumDescriptors = 1;
    if (!device_ok(dev.dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(a.rtv.put())), "CreateDescriptorHeap (the characters' motion)"))
        return false;
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d{};
    d.pRootSignature = a.root.get();
    d.VS = {vs->GetBufferPointer(), vs->GetBufferSize()};
    d.PS = {ps->GetBufferPointer(), ps->GetBufferSize()};
    d.BlendState.RenderTarget[0].LogicOp = D3D12_LOGIC_OP_NOOP;
    d.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL;
    d.SampleMask = UINT_MAX;
    d.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
    d.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    d.RasterizerState.DepthClipEnable = TRUE;
    d.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
    d.NumRenderTargets = 1, d.RTVFormats[0] = DXGI_FORMAT_R16G16_FLOAT;
    d.SampleDesc.Count = 1;
    if (!device_ok(dev.dev->CreateGraphicsPipelineState(&d, IID_PPV_ARGS(a.pso.put())), "CreateGraphicsPipelineState (the characters' motion)")) {
        a.pso.reset();
        return false;
    }
    name_object(a.pso.get(), "the characters' motion");
    logf("d3d12: Intel XeSS: the characters' own motion is drawn over the camera's");
    return true;
}

/// [addr, addr + n) lies in one of the game's memory pools
bool in_pool(uint64_t addr, uint64_t n) {
    const uint64_t end = pool_end(addr);
    return addr && n && end > addr && n <= end - addr;
}

/// The bones a draw's vertices use (the largest joint with a weight, plus one), read once a model; 0: not readable
uint32_t bones_used(const Skin& k) {
    if (k.count <= 0 || k.count > (1 << 20)) return 0;
    const size_t unit = (size_t)1 << k.itype;
    std::vector<uint8_t> idx((size_t)k.count * unit);
    if (!in_pool(k.ibuf, idx.size())) return 0;
    ub_read(k.ibuf, idx.data(), idx.size());
    uint32_t lo = UINT32_MAX, hi = 0;
    for (int i = 0; i < k.count; i++) {
        uint32_t v = 0;
        std::memcpy(&v, idx.data() + (size_t)i * unit, unit);
        lo = std::min(lo, v), hi = std::max(hi, v);
    }
    const int64_t first = (int64_t)k.base_vertex + lo, n = (int64_t)hi - lo + 1;
    if (first < 0 || n > (1 << 20) || (uint64_t)(first + n) * k.stride > k.vsize) return 0;
    std::vector<uint8_t> v((size_t)n * k.stride);
    if (!in_pool(k.vbuf + (uint64_t)first * k.stride, v.size())) return 0;
    ub_read(k.vbuf + (uint64_t)first * k.stride, v.data(), v.size());
    const SkinLayout& l = k.layout;
    uint32_t most = 0;
    for (int set = 0; set < l.sets; set++) {
        const bool bytes = l.formats & (dlss_actor::kByteJoints << set), whole = l.formats & (dlss_actor::kNoWeight << set);
        const uint32_t n_in = (l.formats & (dlss_actor::kSingle << set)) ? 1 : (l.formats & (dlss_actor::kPair << set)) ? 2 : 4;
        if (l.joints[set] + n_in * (bytes ? 1 : 2) > k.stride || (!whole && l.weights[set] + n_in > k.stride)) return 0;
        for (int64_t i = 0; i < n; i++) {
            const uint8_t* q = v.data() + (size_t)i * k.stride;
            for (uint32_t j = 0; j < n_in; j++) {
                if (!whole && !q[l.weights[set] + j]) continue;
                uint16_t joint = q[l.joints[set] + j];
                if (!bytes) std::memcpy(&joint, q + l.joints[set] + 2 * j, 2);
                most = std::max<uint32_t>(most, joint + 1u);
            }
        }
    }
    return most;
}

int64_t presents_now() {
    int64_t now = 0;
    frame_info(&now, nullptr, nullptr, nullptr);
    return now;
}

}  // namespace

void actor_note(const State& s, uint64_t program, const DrawArgs& a, const Target* depth) {
    // (only the draws that write the scene's depth: a pass over a depth already there would draw the same motion twice)
    if (!depth || !a.indexed || a.instances != 1 || a.count <= 0 || a.itype < 1 || a.itype > 2 || s.nvattr < 7 ||
        a.prim != NVN_DRAW_PRIMITIVE_TRIANGLES || !s.ds.dw || !wanted())
        return;
    SkinAttr at[8];
    const int n = std::min(s.nvattr, 8);
    for (int i = 0; i < n; i++) {
        nvn_va_st v;
        std::memcpy(&v, &s.vattr[i], sizeof v);
        at[i] = {(uint32_t)v.fmt, (uint32_t)v.offset, (uint32_t)v.stream};
    }
    static const SkinFormats formats{NVN_FORMAT_RGB32F, NVN_FORMAT_RGBA16F, NVN_FORMAT_R8,    NVN_FORMAT_RG8,   NVN_FORMAT_RGBA8,
                                     NVN_FORMAT_R8UI,   NVN_FORMAT_RG8UI,   NVN_FORMAT_RGBA8UI, NVN_FORMAT_R16UI, NVN_FORMAT_RGBA16UI};
    Skin k;
    if (!skin_layout(at, n, formats, &k.layout)) return;
    const auto &bones = s.ubo[0][3], &object = s.ubo[0][1];   // (NVN's bindings: the palette of 3 x 4 matrices, the object's block)
    k.vbuf = s.vbuf[0].address, k.vsize = s.vbuf[0].size, k.stride = s.vstream[0].stride;
    if (!k.vbuf || k.vbuf % 4 || !k.stride || k.stride % 4 || !a.ibuf || !bones.addr || bones.size < 48 || bones.size % 48 ||
        !object.addr || object.size < 0x4c)
        return;
    Actors& st_ = st();
    if (st_.skins.size() >= kMostSkins) st_.skins.clear();   // (no upscale for a while: what was kept is stale)
    if (st_.skins.empty()) st_.poses.clear();
    k.ibuf = a.ibuf, k.itype = a.itype, k.count = a.count, k.base_vertex = a.base_vertex;
    k.depth = depth, k.depth_gpu = depth->gpu, k.frame = presents_now();
    const uint64_t model = dlss_actor::key(k.vbuf, k.ibuf, k.count, k.base_vertex, program, 0);
    auto mb = st_.model_bones.find(model);
    if (mb == st_.model_bones.end()) {
        if (st_.model_bones.size() > 4096) st_.model_bones.clear();
        mb = st_.model_bones.emplace(model, bones_used(k)).first;
    }
    k.nbones = (uint32_t)std::min<uint64_t>({mb->second, bones.size / 48, kMostBones});
    if (!k.nbones) return;
    const size_t bytes = 16 + (size_t)k.nbones * 48;
    k.pose = (uint32_t)st_.poses.size();
    st_.poses.resize(st_.poses.size() + bytes);
    uint8_t* pose = st_.poses.data() + k.pose;
    std::memset(pose, 0, 16);
    ub_read(object.addr + 0x40, pose, 12);
    ub_read(bones.addr, pose + 16, bytes - 16);
    dlss_actor::place_of(pose, k.nbones, k.place);
    int nth = 0;   // (the same model drawn again in the frame)
    for (const Skin& o : st_.skins) nth += dlss_actor::same_model(o.key, model);
    k.key = dlss_actor::key(k.vbuf, k.ibuf, k.count, k.base_vertex, program, nth);
    st_.skins.push_back(k);
}

int actor_draw(const ActorPass& k) {
    Actors& a = st();
    std::vector<Skin> skins = std::move(a.skins);
    a.skins.clear();
    if (!wanted()) return 0;
    const int64_t now = presents_now();
    skins.erase(std::remove_if(skins.begin(), skins.end(),
                               [&](const Skin& s) {
                                   return s.depth != k.scene_depth || s.depth_gpu != k.scene_depth->gpu || now - s.frame > 1;
                               }),
                skins.end());
    const auto taken = std::chrono::steady_clock::now();
    const double between = a.kept_at == std::chrono::steady_clock::time_point{} ? 1.0 / 60.0
                                                                                : std::chrono::duration<double>(taken - a.kept_at).count();
    const float reach = kReach * (float)std::clamp(between, 1.0 / 60.0, 1.0 / 30.0);

    // which of the frame before's draws each is: all copies of a model at once, by place (dlss_actor.h pair_by_place)
    std::vector<int> pair(skins.size(), -1);
    if (k.history && a.kept_frame == k.last && !a.kept.empty()) {
        struct Copies {
            std::vector<dlss_actor::Placed> now, then;
            std::vector<int> skin, kept;
        };
        std::unordered_map<uint64_t, Copies> models;
        for (size_t i = 0; i < a.kept.size(); i++) {
            const Kept& o = a.kept[i];
            Copies& c = models[o.key >> 8];
            c.then.push_back({{o.place[0], o.place[1], o.place[2]}, (int)(o.key & 0xff)}), c.kept.push_back((int)i);
        }
        for (size_t i = 0; i < skins.size(); i++) {
            const Skin& s = skins[i];
            const auto it = models.find(s.key >> 8);
            if (it == models.end()) continue;
            it->second.now.push_back({{s.place[0], s.place[1], s.place[2]}, (int)(s.key & 0xff)}), it->second.skin.push_back((int)i);
        }
        for (const auto& [model, c] : models) {
            if (c.now.empty()) continue;
            const std::vector<int> p = dlss_actor::pair_by_place(c.now, c.then, reach);
            for (size_t i = 0; i < p.size(); i++)
                if (p[i] >= 0 && a.kept[(size_t)c.kept[(size_t)p[i]]].nbones == skins[(size_t)c.skin[i]].nbones)
                    pair[(size_t)c.skin[i]] = c.kept[(size_t)p[i]];
        }
    }

    // the draws: both poses of each in one take of the upload ring, its buffers where the game has them
    std::vector<size_t> drawn;
    uint64_t bytes = 256;   // (the cameras first)
    for (size_t i = 0; i < skins.size(); i++) {
        if (pair[i] < 0) {
            a.unpaired++;
            continue;
        }
        const uint64_t both = 2 * (16 + (uint64_t)skins[i].nbones * 48);
        if (bytes + both > kPoseBytes) break;
        bytes += both, drawn.push_back(i);
    }
    a.noted += skins.size();
    int made_draws = 0;
    if (!drawn.empty() && make()) {
        std::vector<GuestRange> ranges;
        for (const size_t i : drawn) {
            const Skin& s = skins[i];
            ranges.push_back({s.vbuf, s.vsize}), ranges.push_back({s.ibuf, (uint64_t)s.count << s.itype});
        }
        std::vector<D3D12_GPU_VIRTUAL_ADDRESS> where(ranges.size());
        D3D12_GPU_VIRTUAL_ADDRESS base = 0;
        D3D12_GPU_DESCRIPTOR_HANDLE depth{};
        const bool ok = own_take([&] {
            ID3D12Resource* ring = nullptr;
            uint64_t at = 0;
            uint8_t* q = ring_upload(bytes, 256, &ring, &at);
            if (!q) return false;
            base = ring->GetGPUVirtualAddress() + at;
            Head h;
            std::memcpy(h.current, k.current, sizeof h.current), std::memcpy(h.previous, k.before, sizeof h.previous);
            h.jitter[0] = k.jitter[0], h.jitter[1] = k.jitter[1], h.size[0] = (float)k.width, h.size[1] = (float)k.height;
            std::memcpy(q, &h, sizeof h);
            q += 256;
            for (const size_t i : drawn) {
                const size_t one = 16 + (size_t)skins[i].nbones * 48;
                std::memcpy(q, a.poses.data() + skins[i].pose, one);
                std::memcpy(q + one, a.kept_poses.data() + a.kept[(size_t)pair[i]].pose, one);
                q += 2 * one;
            }
            D3D12_CPU_DESCRIPTOR_HANDLE cpu{};
            if (!own_view(&cpu, &depth)) return false;
            D3D12_SHADER_RESOURCE_VIEW_DESC v{};
            v.Format = DXGI_FORMAT_R32_FLOAT;
            v.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
            v.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            v.Texture2D.MipLevels = 1;
            view_srv(k.depth, &v, cpu);
            return ranges_in_place(ranges.data(), ranges.size(), where.data());
        });
        // (the target's view before own_list, which waits for the recorder's thread to have written it: OMSetRenderTargets reads
        // it as it is called, on this thread. Written after, the first frame's was read unwritten: a crash in the driver)
        D3D12_RENDER_TARGET_VIEW_DESC rv{};
        rv.Format = DXGI_FORMAT_R16G16_FLOAT, rv.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
        const D3D12_CPU_DESCRIPTOR_HANDLE rtv = cpu_start(a.rtv.get());
        if (ok) view_rtv(k.motion, &rv, rtv);
        ID3D12GraphicsCommandList* l = ok ? own_list() : nullptr;
        if (l) {
            l->SetGraphicsRootSignature(a.root.get());
            l->SetPipelineState(a.pso.get());
            l->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            l->OMSetRenderTargets(1, &rtv, FALSE, nullptr);
            const D3D12_VIEWPORT vp{0, 0, (float)k.width, (float)k.height, 0.0f, 1.0f};
            const D3D12_RECT sc{0, 0, (LONG)k.width, (LONG)k.height};
            l->RSSetViewports(1, &vp);
            l->RSSetScissorRects(1, &sc);
            l->SetGraphicsRootConstantBufferView(1, base);
            l->SetGraphicsRootDescriptorTable(5, depth);
            uint64_t at = base + 256;
            for (size_t n = 0; n < drawn.size(); n++) {
                const Skin& s = skins[drawn[n]];
                const uint64_t one = 16 + (uint64_t)s.nbones * 48, pose = at;
                at += 2 * one;
                if (!where[2 * n] || !where[2 * n + 1] || where[2 * n] % 4) {
                    a.unreadable++;
                    continue;
                }
                const SkinLayout& y = s.layout;
                const Draw d{s.base_vertex, (uint32_t)std::min<uint64_t>(s.vsize / s.stride, UINT32_MAX), s.stride, s.nbones,
                             y.pos, (uint32_t)y.sets, y.formats, kTolerance, {y.joints[0], y.joints[1]}, {y.weights[0], y.weights[1]}};
                l->SetGraphicsRoot32BitConstants(0, sizeof d / 4, &d, 0);
                l->SetGraphicsRootShaderResourceView(2, where[2 * n]);
                l->SetGraphicsRootShaderResourceView(3, pose);
                l->SetGraphicsRootShaderResourceView(4, pose + one);
                const D3D12_INDEX_BUFFER_VIEW ib{where[2 * n + 1], (UINT)s.count << s.itype,
                                                 s.itype == 2 ? DXGI_FORMAT_R32_UINT : DXGI_FORMAT_R16_UINT};
                l->IASetIndexBuffer(&ib);
                l->DrawIndexedInstanced((UINT)s.count, 1, 0, 0, 0);
                made_draws++;
            }
        }
    }
    a.drawn += (uint64_t)made_draws;

    // this frame's poses, for the next
    a.kept.clear();
    for (const Skin& s : skins) a.kept.push_back({s.key, s.nbones, s.pose, {s.place[0], s.place[1], s.place[2]}});
    std::swap(a.kept_poses, a.poses);
    a.poses.clear();
    a.kept_frame = now, a.kept_at = taken;
    if (made_draws && !a.told) {
        a.told = true;
        logf("d3d12: Intel XeSS: the characters' motion: %d draws of %zu skinned ones in its first frame", made_draws, skins.size());
    }
    if (++a.frames == kWindow) {
        logf("d3d12: Intel XeSS: the characters' motion, its last %u frames: %.1f skinned draws a frame, %.1f drawn, %.1f with no "
             "pose of the frame before, %.1f whose buffers were not readable in place",
             a.frames, (double)a.noted / kWindow, (double)a.drawn / kWindow, (double)a.unpaired / kWindow, (double)a.unreadable / kWindow);
        a.frames = 0, a.noted = a.drawn = a.unpaired = a.unreadable = 0;
    }
    return made_draws;
}

void actor_frame_done() { st().skins.clear(); }

void actor_forget() {
    Actors& a = st();
    a.skins.clear(), a.poses.clear(), a.kept.clear(), a.kept_poses.clear();
    a.kept_frame = 0;
}

}  // namespace d3d
