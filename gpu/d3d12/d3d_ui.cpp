// (longshot) The game's UI over the picture on Direct3D 12: the Insert menu, the mods' windows and HUD, the start-up screen.
// In 4.x the game side lays the UI out and hands the renderer a draw list each present (gpu/vk/ui_draw.h; the contract
// docs/dev/reference/ui-draw-list.md), which the Vulkan back end draws in gpu/vk/vk_ui.cpp. This file is the same contract's
// drawer here:
//   - the input, as vk_ui.cpp ui_tick gathers it: the game's ui_begin (whether its screen has every input, its own keys),
//     the pointer (LsVkHost.pointer, mapped to the swapchain's pixels), the keys taken from the window's queue with the list
//     keys' repeats, the controller's D-pad, stick and buttons (vk_ui_keys.h, shared), typed text while a field asks for it;
//     then LsVkHost.ui_present, which gives the frame, and what it asks back (the cursor, the clicks that are the UI's);
//   - the textures: an atlas page's dirty rect or a fresh image copied in from the upload ring, a dropped one released once
//     the GPU passed the list that last drew with it (ui_sent);
//   - the draws, on the present's own list after the picture: a quad batch as instanced quads whose shape (a rounded rect
//     with a border, a shadow, a glyph, an image, a radial gradient) and clip (a scissor and a rounded rect) are worked out
//     per pixel in the shader, from the frame's quads and clips read as structured buffers; a mesh batch as its triangles.
//     Colours are linear and premultiplied: the buffer is drawn through an sRGB view where its format has one (the blend
//     then in linear light), else encoded in the shader. The shaders are compiled once by Windows' own HLSL compiler
//     (d3dcompiler_47.dll), as #2040's Dear ImGui drawer compiled its own.
// Not done here yet: the pop-out windows (LS_UI_IN_POPOUTS is never set, so none is offered), a World root's occlusion
// (each is drawn at its point, scaled and faded), the input method's composition, the game's own menu font for the UI's
// fallbacks (ui_font), the colour vision correction and the gradient's dither.
#include "d3d_ui.h"

#include "d3d_options.h"   // (settings_now: the Menu theme)
#include "d3d_recorder.h"  // (view_srv, view_rtv: the descriptor writes in the recorder's order when it is on)
#include "../vk/ui_draw.h"
#include "../vk/vk_ui_keys.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstring>
#include <string>
#include <unordered_map>
#include <vector>

namespace d3d {
namespace {

// ---- the shaders ----

// (root constants, b0: the target's size; how the colour is written (0 as it is, into an sRGB view or a linear buffer; 1
// sRGB-encoded here); the batch's first quad; a mesh's clip; the texture's kind (0 none, 1 coverage, 2 RGBA); a World
// root's move (its anchor to `to`, scaled by k) and its fade)
struct Consts {
    float size[2];
    uint32_t mode, base, mesh_clip, tex_kind;
    float anchor[2], to[2], k, alpha;
};
static_assert(sizeof(Consts) == 48, "the root's 12 constants");

constexpr char kShaders[] = R"(
cbuffer K : register(b0) { float2 size; uint mode; uint base; uint mesh_clip; uint tex_kind; float2 anchor; float2 to; float k; float alpha; };
struct Quad { float4 rect; float4 uv; float4 color; float4 border_color; float4 radii; float4 border; float blur; uint kind; uint clip; uint pad; };
struct Clip { float4 rect; float4 round; float4 radii; };
StructuredBuffer<Quad> quads : register(t1);
StructuredBuffer<Clip> clips : register(t2);
Texture2D tex : register(t0);
SamplerState smp : register(s0);

struct V { float4 pos : SV_Position; float2 p : TEXCOORD0; nointerpolation uint q : TEXCOORD1; float4 col : COLOR0; };

float2 placed(float2 p) { return to + (p - anchor) * k; }
float4 clip_space(float2 p) { return float4(p.x / size.x * 2.0 - 1.0, 1.0 - p.y / size.y * 2.0, 0.0, 1.0); }

V vs_quad(uint v : SV_VertexID, uint inst : SV_InstanceID) {
    Quad Q = quads[base + inst];
    float g = Q.kind == 1 ? 3.0 * max(Q.blur, 0.0) + 1.0 : 1.0;   // (a shadow's 3 sigma; a pixel's fringe for the rest)
    float4 r = Q.rect + float4(-g, -g, g, g);
    float2 c = float2((v & 1) ? r.z : r.x, (v & 2) ? r.w : r.y);
    V o;
    o.pos = clip_space(placed(c));
    o.p = c;
    o.q = base + inst;
    o.col = 0;
    return o;
}

// (the signed distance to a rounded rect, its corners' radii top-left, top-right, bottom-right, bottom-left)
float sd_round(float2 p, float4 r, float4 rad) {
    float2 c = (r.xy + r.zw) * 0.5, h = max((r.zw - r.xy) * 0.5, 0.0), d = p - c;
    float rr = d.x < 0.0 ? (d.y < 0.0 ? rad.x : rad.w) : (d.y < 0.0 ? rad.y : rad.z);
    rr = clamp(rr, 0.0, min(h.x, h.y));
    float2 q = abs(d) - h + rr;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - rr;
}
float cover(float sd) { return saturate(0.5 - sd); }
float clip_cover(uint ci, float2 p) {
    if (ci == 0) return 1.0;
    Clip C = clips[ci];
    float c = all(p >= C.rect.xy) && all(p < C.rect.zw) ? 1.0 : 0.0;
    if (any(C.radii > 0.0)) c *= cover(sd_round(p, C.round, C.radii));
    return c;
}
float erf_(float x) {
    float s = sign(x), a = abs(x);
    float t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    t *= t;
    return s - s / (t * t);
}
float3 encode(float3 c) { return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055; }
float3 decode(float3 c) { return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4); }
float4 written(float4 o) {
    if (mode == 0 || o.a <= 0.0) return o;
    return float4(encode(saturate(o.rgb / o.a)) * o.a, o.a);
}

// (a shadow: Evan Wallace's rounded box shadow, as reference.rs has it: exact across, four samples down)
float shadow_x(float x, float y, float sigma, float corner, float2 h) {
    float d = min(h.y - corner - abs(y), 0.0);
    float curved = h.x - corner + sqrt(max(corner * corner - d * d, 0.0));
    float n = 0.70710678 / sigma;
    return 0.5 * erf_((x + curved) * n) - 0.5 * erf_((x - curved) * n);
}
float shadow(float4 r, float2 at, float sigma, float corner) {
    float2 h = max((r.zw - r.xy) * 0.5, 0.0), p = at - (r.xy + r.zw) * 0.5;
    corner = min(corner, min(h.x, h.y));
    float from = clamp(-3.0 * sigma, p.y - h.y, p.y + h.y), till = clamp(3.0 * sigma, p.y - h.y, p.y + h.y);
    float s = (till - from) / 4.0, v = 0.0;
    for (int n = 0; n < 4; n++) {
        float y = from + s * (float(n) + 0.5);
        v += shadow_x(p.x, p.y - y, sigma, corner, h) * exp(-(y * y) / (2.0 * sigma * sigma)) / (2.5066283 * sigma) * s;
    }
    return v;
}
// (a gradient: its colours mixed sRGB-encoded by (1 - t^2)^2, with an 8-bit step of dither)
float4 coded(float4 c) { return c.a > 0.0 ? float4(encode(saturate(c.rgb / c.a)) * c.a, c.a) : float4(0, 0, 0, 0); }
float4 gradient(Quad Q, float2 p) {
    float2 d = (p - Q.uv.xy) / max(Q.uv.zw, 1e-3);
    float u = max(1.0 - dot(d, d), 0.0);
    float4 m = lerp(coded(Q.color), coded(Q.border_color), u * u);
    if (m.a <= 0.0) return float4(0, 0, 0, 0);
    float noise = frac(52.982918 * frac(dot(floor(p), float2(0.06711056, 0.00583715)))) - 0.5;
    return float4(decode(saturate(m.rgb / m.a + noise / 255.0)) * m.a, m.a);
}
// (a cut caption's side fade: 1 at border.x, 0 at border.z and outside the two)
float side_fade(Quad Q, float2 p) {
    if (Q.border.x == Q.border.z) return 1.0;
    float t = (Q.border.z - p.x) / (Q.border.z - Q.border.x);
    return t >= 0.0 && t <= 1.0 ? t : 0.0;
}

float4 ps_quad(V i) : SV_Target {
    Quad Q = quads[i.q];
    float2 p = i.p;
    float4 o = 0;
    if (Q.kind == 1) {   // SHADOW: the shape's fill blurred by a Gaussian, its box (a pixel in, its corners round) cut out
        float a = cover(sd_round(p, Q.rect, Q.radii));
        if (Q.blur > 0.25) {
            float2 d = p - (Q.rect.xy + Q.rect.zw) * 0.5;
            float corner = d.x < 0.0 ? (d.y < 0.0 ? Q.radii.x : Q.radii.w) : (d.y < 0.0 ? Q.radii.y : Q.radii.z);
            float under = Q.uv.z > Q.uv.x && Q.uv.w > Q.uv.y ? cover(sd_round(p, Q.uv, Q.radii) + 1.0) : 0.0;
            a = shadow(Q.rect, p, Q.blur, corner) * (1.0 - under);
        }
        o = Q.color * a;
    } else if (Q.kind == 2 || Q.kind == 3) {   // MASK, IMAGE: the texture over the box
        float2 t = (p - Q.rect.xy) / max(Q.rect.zw - Q.rect.xy, 1e-4);
        float4 s = tex.Sample(smp, saturate(t) * (Q.uv.zw - Q.uv.xy) + Q.uv.xy);
        if (tex_kind == 1) s = float4(s.r, s.r, s.r, s.r);
        else if (Q.kind == 3) s = float4(s.rgb * s.a, s.a);   // (an RGBA texel is straight alpha, the blend premultiplied)
        else s = float4(s.r, s.r, s.r, s.r);
        o = Q.color * s * side_fade(Q, p) * (Q.kind == 3 ? cover(sd_round(p, Q.rect, Q.radii)) : 1.0);
    } else if (Q.kind == 4) {   // GRADIENT: its centre's colour (border_color) to its outer one a radius away
        o = gradient(Q, p) * cover(sd_round(p, Q.rect, Q.radii));
    } else {   // SHAPE: its fill inside the border's inner edge, the border a band from there to the box's edge
        float outer = cover(sd_round(p, Q.rect, Q.radii));
        if (any(Q.border > 0.0)) {
            float4 ir = Q.rect + float4(Q.border.x, Q.border.y, -Q.border.z, -Q.border.w);
            float4 irad = max(Q.radii - float4(max(Q.border.x, Q.border.y), max(Q.border.z, Q.border.y),
                                               max(Q.border.z, Q.border.w), max(Q.border.x, Q.border.w)), 0.0);
            float inner = cover(sd_round(p, ir, irad));
            o = Q.color * inner + Q.border_color * max(outer - inner, 0.0);
        } else {
            o = Q.color * outer;
        }
    }
    return written(o * clip_cover(Q.clip, p) * alpha);
}

struct MIn { float2 pos : POSITION; float4 col : COLOR0; };
V vs_mesh(MIn m) {
    V o;
    o.pos = clip_space(placed(m.pos));
    o.p = m.pos;
    o.q = 0;
    o.col = m.col;
    return o;
}
float4 ps_mesh(V i) : SV_Target { return written(i.col * clip_cover(mesh_clip, i.p) * alpha); }
)";

enum { kVsQuad, kPsQuad, kVsMesh, kPsMesh, kStages };
std::vector<uint8_t> code[kStages];

bool compile_shaders() {
    using D3DCompileFn = HRESULT(WINAPI*)(LPCVOID src, SIZE_T size, LPCSTR name, const D3D_SHADER_MACRO* defines, void* include,
                                          LPCSTR entry, LPCSTR target, UINT flags1, UINT flags2, ID3DBlob** code,
                                          ID3DBlob** errors);
    HMODULE m = LoadLibraryExW(L"d3dcompiler_47.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    const auto compile = m ? reinterpret_cast<D3DCompileFn>(reinterpret_cast<void*>(GetProcAddress(m, "D3DCompile"))) : nullptr;
    if (!compile) {
        logf("d3d12: ui: no d3dcompiler_47.dll in System32: the game's UI is not drawn");
        return false;
    }
    constexpr UINT kOptimize3 = 1u << 15;   // (D3DCOMPILE_OPTIMIZATION_LEVEL3)
    static const char* const entries[kStages] = {"vs_quad", "ps_quad", "vs_mesh", "ps_mesh"};
    for (int s = 0; s < kStages; s++) {
        Ref<ID3DBlob> c, errors;
        const bool ps = s & 1;
        const HRESULT hr = compile(kShaders, sizeof kShaders - 1, "d3d_ui", nullptr, nullptr, entries[s], ps ? "ps_5_0" : "vs_5_0",
                                   kOptimize3, 0, c.put(), errors.put());
        if (FAILED(hr) || !c) {
            logf("d3d12: ui: the UI's %s did not compile (%#lx): %s", entries[s], (unsigned long)hr,
                 errors ? static_cast<const char*>(errors->GetBufferPointer()) : "");
            return false;
        }
        const uint8_t* p = static_cast<const uint8_t*>(c->GetBufferPointer());
        code[s].assign(p, p + c->GetBufferSize());
    }
    return true;
}

// ---- the GPU's side: the root signature, the pipelines, the textures' views ----

constexpr UINT kSlots = 1024;   // (the pages' and images' views)
constexpr UINT kRtvs = 8;       // (the buffers' sRGB views, made as each buffer is drawn over)
struct Tex {
    ID3D12Resource* res = nullptr;
    UINT slot = ~0u;
    uint32_t kind = 0;   // (1 coverage, R8; 2 RGBA, sRGB)
};
struct Dead {   // (let go: released once the GPU passed `value`, the list that last drew with it; 0: that list not sent yet)
    Tex tex;
    uint64_t value = 0;
};
struct Psos {
    DXGI_FORMAT format = DXGI_FORMAT_UNKNOWN;
    ID3D12PipelineState* quad = nullptr;
    ID3D12PipelineState* mesh = nullptr;
};

bool gpu_tried = false, gpu_ready = false;
ID3D12RootSignature* root = nullptr;
ID3D12DescriptorHeap* heap = nullptr;
ID3D12DescriptorHeap* rtv_heap = nullptr;
UINT heap_step = 0, rtv_step = 0, rtv_next = 0;
std::vector<UINT> free_slots;
Psos psos[4];
std::vector<Dead> dead;
std::unordered_map<uint32_t, Tex> pages, images;

void release(Tex& t) {
    if (t.res) t.res->Release(), t.res = nullptr;
    if (t.slot != ~0u) free_slots.push_back(t.slot), t.slot = ~0u;
}
void reap() {
    if (dead.empty() || !dev.fence) return;
    const uint64_t done = dev.fence->GetCompletedValue();
    for (size_t i = 0; i < dead.size();) {
        if (!dead[i].value || dead[i].value > done) {
            i++;
            continue;
        }
        release(dead[i].tex);
        dead[i] = dead.back();
        dead.pop_back();
    }
}

bool make_root() {
    D3D12_DESCRIPTOR_RANGE range{};
    range.RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_SRV;
    range.NumDescriptors = 1;
    D3D12_ROOT_PARAMETER params[4]{};
    params[0].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
    params[0].Constants.Num32BitValues = sizeof(Consts) / 4;
    params[0].ShaderVisibility = D3D12_SHADER_VISIBILITY_ALL;
    params[1].ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
    params[1].DescriptorTable.NumDescriptorRanges = 1;
    params[1].DescriptorTable.pDescriptorRanges = &range;
    params[1].ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
    params[2].ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV;   // (t1: the quads)
    params[2].Descriptor.ShaderRegister = 1;
    params[2].ShaderVisibility = D3D12_SHADER_VISIBILITY_ALL;
    params[3].ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV;   // (t2: the clips)
    params[3].Descriptor.ShaderRegister = 2;
    params[3].ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
    D3D12_STATIC_SAMPLER_DESC s{};
    s.Filter = D3D12_FILTER_MIN_MAG_MIP_LINEAR;
    s.AddressU = s.AddressV = s.AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
    s.ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS;
    s.MaxLOD = D3D12_FLOAT32_MAX;
    s.ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
    D3D12_ROOT_SIGNATURE_DESC d{};
    d.NumParameters = 4;
    d.pParameters = params;
    d.NumStaticSamplers = 1;
    d.pStaticSamplers = &s;
    d.Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT | D3D12_ROOT_SIGNATURE_FLAG_DENY_HULL_SHADER_ROOT_ACCESS |
              D3D12_ROOT_SIGNATURE_FLAG_DENY_DOMAIN_SHADER_ROOT_ACCESS | D3D12_ROOT_SIGNATURE_FLAG_DENY_GEOMETRY_SHADER_ROOT_ACCESS;
    Ref<ID3DBlob> blob, err;
    if (FAILED(D3D12SerializeRootSignature(&d, D3D_ROOT_SIGNATURE_VERSION_1, blob.put(), err.put()))) {
        logf("d3d12: ui: the UI's root signature: %s", err ? static_cast<const char*>(err->GetBufferPointer()) : "");
        return false;
    }
    if (!device_ok(dev.dev->CreateRootSignature(0, blob->GetBufferPointer(), blob->GetBufferSize(), IID_PPV_ARGS(&root)),
                   "CreateRootSignature (the UI's)"))
        return false;
    name_object(root, "the UI's root signature");
    D3D12_DESCRIPTOR_HEAP_DESC hd{};
    hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    hd.NumDescriptors = kSlots;
    hd.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    if (!device_ok(dev.dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&heap)), "CreateDescriptorHeap (the UI's textures)")) return false;
    name_object(heap, "the UI's textures");
    heap_step = dev.dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    for (UINT i = kSlots; i-- > 0;) free_slots.push_back(i);
    D3D12_DESCRIPTOR_HEAP_DESC rd{};
    rd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
    rd.NumDescriptors = kRtvs;
    if (!device_ok(dev.dev->CreateDescriptorHeap(&rd, IID_PPV_ARGS(&rtv_heap)), "CreateDescriptorHeap (the UI's buffer views)"))
        return false;
    rtv_step = dev.dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    return true;
}

/// The sRGB twin of a buffer's 8-bit format, or the format itself where it has none (UNKNOWN: drawn as it is)
DXGI_FORMAT srgb_of(DXGI_FORMAT f) {
    switch (f) {
    case DXGI_FORMAT_R8G8B8A8_UNORM: return DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
    case DXGI_FORMAT_B8G8R8A8_UNORM: return DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
    default: return DXGI_FORMAT_UNKNOWN;
    }
}

/// The UI's two pipelines for a view of format f, made at its first use (false: they could not be)
const Psos* psos_for(DXGI_FORMAT f) {
    for (const Psos& p : psos)
        if (p.format == f) return &p;
    Psos* slot = nullptr;
    for (Psos& p : psos)
        if (p.format == DXGI_FORMAT_UNKNOWN) {
            slot = &p;
            break;
        }
    if (!slot) return nullptr;
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d{};
    d.pRootSignature = root;
    D3D12_RENDER_TARGET_BLEND_DESC& b = d.BlendState.RenderTarget[0];
    b.BlendEnable = TRUE;   // (premultiplied: the colour over what is there by its alpha)
    b.SrcBlend = D3D12_BLEND_ONE, b.DestBlend = D3D12_BLEND_INV_SRC_ALPHA, b.BlendOp = D3D12_BLEND_OP_ADD;
    b.SrcBlendAlpha = D3D12_BLEND_ONE, b.DestBlendAlpha = D3D12_BLEND_INV_SRC_ALPHA, b.BlendOpAlpha = D3D12_BLEND_OP_ADD;
    b.LogicOp = D3D12_LOGIC_OP_NOOP;
    b.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL;
    d.SampleMask = UINT_MAX;
    d.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
    d.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    d.RasterizerState.DepthClipEnable = TRUE;
    d.NumRenderTargets = 1;
    d.RTVFormats[0] = f;
    d.SampleDesc.Count = 1;
    d.VS = {code[kVsQuad].data(), code[kVsQuad].size()};
    d.PS = {code[kPsQuad].data(), code[kPsQuad].size()};
    d.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
    if (!device_ok(dev.dev->CreateGraphicsPipelineState(&d, IID_PPV_ARGS(&slot->quad)), "CreateGraphicsPipelineState (the UI's quads)"))
        return nullptr;
    const D3D12_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, (UINT)offsetof(LsUiVertex, pos), D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, (UINT)offsetof(LsUiVertex, color), D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    };
    d.InputLayout = {layout, (UINT)(sizeof layout / sizeof *layout)};
    d.VS = {code[kVsMesh].data(), code[kVsMesh].size()};
    d.PS = {code[kPsMesh].data(), code[kPsMesh].size()};
    if (!device_ok(dev.dev->CreateGraphicsPipelineState(&d, IID_PPV_ARGS(&slot->mesh)), "CreateGraphicsPipelineState (the UI's meshes)")) {
        slot->quad->Release(), slot->quad = nullptr;
        return nullptr;
    }
    name_object(slot->quad, "the UI's quads (DXGI format %d)", (int)f);
    name_object(slot->mesh, "the UI's meshes (DXGI format %d)", (int)f);
    slot->format = f;
    return slot;
}

bool gpu_init() {
    gpu_tried = true;
    if (!compile_shaders() || !make_root()) return false;
    logf("d3d12: ui: the game's UI drawn over the swapchain's buffers (its shaders compiled: %zu, %zu, %zu, %zu bytes)",
         code[0].size(), code[1].size(), code[2].size(), code[3].size());
    return true;
}

// ---- the textures: a page's or an image's, by its id ----

uint64_t serial_taken = 0;   // (the last frame whose textures were taken: a `same` frame changes none)
bool took_any = false;
bool told_room = false;

void let_go(std::unordered_map<uint32_t, Tex>& in, uint32_t id) {
    const auto it = in.find(id);
    if (it == in.end()) return;
    dead.push_back({it->second, 0});
    in.erase(it);
}

/// A texture of w x h in the kind's format (1 coverage, 2 RGBA), its view in a slot; false: none made
bool make_tex(uint32_t w, uint32_t h, uint32_t kind, Tex* out) {
    if (free_slots.empty()) {
        if (!told_room) told_room = true, logf("d3d12: ui: no room for another of the UI's textures (%u at most)", kSlots);
        return false;
    }
    const DXGI_FORMAT f = kind == 1 ? DXGI_FORMAT_R8_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    rd.Width = w;
    rd.Height = h;
    rd.DepthOrArraySize = 1;
    rd.MipLevels = 1;
    rd.Format = f;
    rd.SampleDesc.Count = 1;
    Tex t;
    t.kind = kind;
    if (!device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                    IID_PPV_ARGS(&t.res)),
                   "CreateCommittedResource (a UI texture)"))
        return false;
    name_object(t.res, "a UI %s (%ux%u)", kind == 1 ? "page" : "picture", w, h);
    t.slot = free_slots.back();
    free_slots.pop_back();
    D3D12_SHADER_RESOURCE_VIEW_DESC v{};
    v.Format = f;
    v.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
    v.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
    v.Texture2D.MipLevels = 1;
    D3D12_CPU_DESCRIPTOR_HANDLE at = cpu_start(heap);
    at.ptr += (SIZE_T)t.slot * heap_step;
    view_srv(t.res, &v, at);
    *out = t;
    return true;
}

/// A rect's texels into the upload ring, then copied into t, a texture in COPY_DEST or (fresh false) PIXEL_SHADER_RESOURCE
/// state, left in PIXEL_SHADER_RESOURCE. false: no room in the ring this present (the next frame hands the change over again)
bool upload(Tex& t, bool fresh, uint32_t x, uint32_t y, uint32_t w, uint32_t h, const uint8_t* src) {
    const uint32_t bpp = t.kind == 1 ? 1 : 4;
    const uint32_t pitch = (w * bpp + D3D12_TEXTURE_DATA_PITCH_ALIGNMENT - 1) & ~(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT - 1);
    ID3D12Resource* buf = nullptr;
    uint64_t off = 0;
    uint8_t* p = ring_upload((uint64_t)pitch * h, D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, &buf, &off);
    if (!p) return false;
    for (uint32_t row = 0; row < h; row++) memcpy(p + (size_t)row * pitch, src + (size_t)row * w * bpp, (size_t)w * bpp);
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return false;
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition.pResource = t.res;
    b.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    if (!fresh) {
        b.Transition.StateBefore = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, b.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
        l->ResourceBarrier(1, &b);
    }
    D3D12_TEXTURE_COPY_LOCATION to{}, from{};
    to.pResource = t.res;
    to.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    from.pResource = buf;
    from.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    from.PlacedFootprint.Offset = off;
    from.PlacedFootprint.Footprint = {t.kind == 1 ? DXGI_FORMAT_R8_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, w, h, 1, pitch};
    l->CopyTextureRegion(&to, x, y, 0, &from, nullptr);
    list_copied();
    b.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST, b.Transition.StateAfter = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    l->ResourceBarrier(1, &b);
    return true;
}

/// A fresh texture's first state for draws: its contents undefined but for what was copied (a page grows into its dirty rects)
void ready_empty(Tex& t) {
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return;
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition.pResource = t.res;
    b.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    b.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST, b.Transition.StateAfter = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    l->ResourceBarrier(1, &b);
}

/// What the frame changed of the textures: drops, fresh pages and images, each page's dirty rect
void take_textures(const LsUiFrame& f) {
    for (uint32_t i = 0; i < f.ndropped_pages; i++) let_go(pages, f.dropped_pages[i]);
    for (uint32_t i = 0; i < f.ndropped_images; i++) let_go(images, f.dropped_images[i]);
    for (uint32_t i = 0; i < f.npages; i++) {
        const LsUiPage& p = f.pages[i];
        bool fresh = false;
        if (p.fresh) {
            let_go(pages, p.id);
            Tex t;
            if (!make_tex(p.width, p.height, p.format == LS_UI_FORMAT_RGBA8 ? 2 : 1, &t)) continue;
            pages[p.id] = t;
            fresh = true;
        }
        const auto it = pages.find(p.id);
        if (it == pages.end()) continue;
        if (!p.dirty[2] || !p.dirty[3] || !p.pixels) {
            if (fresh) ready_empty(it->second);
            continue;
        }
        if (!upload(it->second, fresh, p.dirty[0], p.dirty[1], p.dirty[2], p.dirty[3], p.pixels) && fresh) ready_empty(it->second);
    }
    for (uint32_t i = 0; i < f.nimages; i++) {
        const LsUiImage& im = f.images[i];
        if (!im.fresh || !im.rgba || !im.width || !im.height) continue;
        let_go(images, im.id);
        Tex t;
        if (!make_tex(im.width, im.height, 2, &t)) continue;
        if (!upload(t, true, 0, 0, im.width, im.height, im.rgba)) ready_empty(t);
        images[im.id] = t;
    }
}

const Tex* texture_of(uint32_t id) {
    if (!id) return nullptr;
    auto& in = id & LS_UI_PAGE_BIT ? pages : images;
    const auto it = in.find(id & ~LS_UI_PAGE_BIT);
    return it == in.end() ? nullptr : &it->second;
}

// ---- the input, as vk_ui.cpp ui_tick gathers it ----

namespace ui_keys = lsvk::ui_keys;
const LsUiFrame* frame = nullptr;   // (the host's until the next ui_present: never kept past it)
std::atomic<uint32_t> asked{0};       // (LS_UI_OUT_* of the last frame taken)
std::atomic<bool> modal_now{false}, debug_hosted{false};
uint32_t reserved_keys[8] = {};
uint32_t held_buttons = 0, pad_held = 0;
ui_keys::PadWays menu_ways;
ui_keys::HeldRepeats pad_repeats[4];
// (the four at W A S D's places are the Keyboard layout's: repeat_moves)
int repeat_vks[] = {VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, 'W', 'A', 'S', 'D', VK_PRIOR, VK_NEXT};
ui_keys::HeldRepeats key_repeats[std::size(repeat_vks)];
int64_t last_tick = 0;
bool pad_last = false, text_on = false, keys_taken = false, told_version = false;
int theme_told = -1;
uint32_t cursor_told = LS_UI_CURSOR_DEFAULT;
std::vector<float> hits_told;

int64_t now_ns() {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
}
bool usable() { return host && host->ui_present; }

uint32_t nav_of(int vk) {
    switch (vk) {
    case VK_UP: return LS_UI_NAV_UP;
    case VK_DOWN: return LS_UI_NAV_DOWN;
    case VK_LEFT: return LS_UI_NAV_LEFT;
    case VK_RIGHT: return LS_UI_NAV_RIGHT;
    default: return 0;
    }
}
bool reserved(int vk) { return (reserved_keys[(vk >> 5) & 7] >> (vk & 31)) & 1u; }
bool ui_hears(int vk, bool listens) {
    if (vk < 0x08 || vk > 0xFE || reserved(vk)) return false;
    return listens || !((vk >= 0x10 && vk <= 0x12) || (vk >= 0xA0 && vk <= 0xA5));
}
void put_key(LsUiInput& in, std::vector<uint16_t>& keys, int vk) {
    keys.push_back((uint16_t)vk);
    pad_last = false;
    in.nav |= nav_of(vk);
    if (vk == VK_RETURN) in.nav |= LS_UI_NAV_CONFIRM;
    if (vk == VK_ESCAPE) in.nav |= LS_UI_NAV_BACK;
    if (vk == VK_DELETE) in.nav |= LS_UI_NAV_RESET;
}
void take_keys(LsUiInput& in, std::vector<uint16_t>& keys) {
    keys_taken = true;
    const bool listens = (asked.load(std::memory_order_relaxed) & LS_UI_OUT_LISTENS) != 0;
    for (int vk = 0x08; vk <= 0xFE; vk++)
        if (ui_hears(vk, listens) && host->take_key_press(vk)) put_key(in, keys, vk);
}
void repeat_keys(LsUiInput& in, std::vector<uint16_t>& keys, bool front, int64_t now) {
    const bool listens = (asked.load(std::memory_order_relaxed) & LS_UI_OUT_LISTENS) != 0;
    for (size_t i = 0; i < std::size(repeat_vks); i++) {
        const int vk = repeat_vks[i];
        const bool pressed = std::find(keys.begin(), keys.end(), (uint16_t)vk) != keys.end();
        const bool down = !listens && front && (GetAsyncKeyState(vk) & 0x8000) != 0;
        if (!key_repeats[i].tick(pressed, down, now)) continue;
        keys.push_back((uint16_t)vk);
        in.nav |= nav_of(vk);
    }
}
/// The held keys that move the hosted page, as UI's last output names them (LsUiOutput.moves; 0 the US letter), as vk_ui.cpp's
void repeat_moves(const uint8_t (&moves)[4]) {
    for (int i = 0; i < 4; i++) {
        const int vk = moves[i] ? moves[i] : "WASD"[i];
        if (repeat_vks[4 + i] == vk) continue;
        repeat_vks[4 + i] = vk;
        key_repeats[4 + i] = {};   // (what the old key held is not the new one's press)
    }
}
void drop_untaken_keys() {
    if (keys_taken || !host->take_key_press) return;
    for (int vk = 0x08; vk <= 0xFE; vk++)
        if (!reserved(vk)) host->take_key_press(vk);
}
void utf8_put(std::string& out, uint32_t c) {
    if (c < 0x80) out += (char)c;
    else if (c < 0x800) out += (char)(0xC0 | c >> 6), out += (char)(0x80 | (c & 0x3F));
    else if (c < 0x10000) out += (char)(0xE0 | c >> 12), out += (char)(0x80 | (c >> 6 & 0x3F)), out += (char)(0x80 | (c & 0x3F));
    else out += (char)(0xF0 | c >> 18), out += (char)(0x80 | (c >> 12 & 0x3F)), out += (char)(0x80 | (c >> 6 & 0x3F)), out += (char)(0x80 | (c & 0x3F));
}

uint32_t begin_present(bool front) {
    if (!host->ui_begin) return 0;
    const uint32_t shell = host->ui_begin(front ? LS_UI_BEGIN_FRONT : 0u, reserved_keys);
    const bool modal = (shell & LS_UI_SHELL_MODAL) != 0;
    if (modal && !modal_now.load(std::memory_order_relaxed) && host->pad_raw && host->pad_raw() != 0) pad_last = true;
    modal_now.store(modal, std::memory_order_relaxed);
    debug_hosted.store((shell & LS_UI_SHELL_DEBUG) != 0, std::memory_order_relaxed);
    if (shell & LS_UI_SHELL_KEYS) pad_last = false;
    if (shell & LS_UI_SHELL_PAD) pad_last = true;
    return shell;
}

bool frame_hosted(const LsUiFrame* f) {
    for (uint32_t i = 0; f && f->roots && i < f->nroots; i++)
        if (f->roots[i].kind == LS_UI_ROOT_HOSTED) return true;
    return false;
}

void tell_hits(const LsUiOutput& out, uint32_t tw, uint32_t th, bool waiting) {
    if (!host->ui_hits) return;
    const uint32_t n = out.hits ? out.nhits : 0;
    if (!waiting && n * 4 == hits_told.size() && (!n || !memcmp(hits_told.data(), out.hits, n * 4 * sizeof(float)))) return;
    hits_told.assign(out.hits ? out.hits : nullptr, out.hits ? out.hits + n * 4 : nullptr);
    host->ui_hits(n ? hits_told.data() : nullptr, n, tw, th, waiting ? 1u : 0u);
}

void tick(uint32_t tw, uint32_t th) {
    keys_taken = false;
    HWND fg = GetForegroundWindow();
    DWORD fg_pid = 0;
    if (fg) GetWindowThreadProcessId(fg, &fg_pid);
    const bool front = fg && fg_pid == GetCurrentProcessId();
    begin_present(front);
    struct DropUntaken {
        ~DropUntaken() { drop_untaken_keys(); }
    } drop_at_end;
    if (const int theme = settings_now().menu_theme; theme_told != theme && host->ui_theme) host->ui_theme(theme), theme_told = theme;
    const uint32_t last = asked.load(std::memory_order_relaxed);
    LsUiInput in{};
    in.version = LS_UI_VERSION;
    const int64_t now = now_ns();
    in.dt = last_tick ? (float)std::min((now - last_tick) / 1e9, 0.25) : 1.0f / 60.0f;
    in.now_ns = host->now_ns ? host->now_ns() : 0;
    last_tick = now;
    std::vector<uint16_t> keys;
    std::string typed;
    const bool modal = modal_now.load(std::memory_order_relaxed), debug = debug_hosted.load(std::memory_order_relaxed);
    const bool hosting = (modal || debug) && frame_hosted(frame);
    // (the Insert menu's Confirm and Back, which can be the player's own; a page of the game's goes by the game's A and B, as the
    // Vulkan back end's: gpu/vk/vk_ui.cpp ui_tick)
    const bool insert = ui_keys::insert_face_route(modal, hosting, false);
    const ui_keys::FaceButtons faces = host->binding && (hosting || (last & LS_UI_OUT_FOCUS))
        ? ui_keys::face_buttons(insert, [] { return host->binding(HOS_BIND_MENU_PAD, 0, 0); },
                                [](int b) { return host->binding(HOS_BIND_PAD, b ? HOS_SW_B : HOS_SW_A, 0); })
        : ui_keys::FaceButtons{};
    if (modal && !hosting) {   // (the game has every input and no page yet)
        LsVkPointer ptr{};
        if (host->pointer && host->pointer(&ptr)) in.pressed = ptr.pressed & 7u;
        if (text_on && host->take_text) {
            uint32_t drop[64];
            host->take_text(HOS_TEXT_OFF, drop, 64), text_on = false;
        }
        held_buttons = 0;
    } else {
        LsVkPointer ptr{};
        const bool in_game = host->pointer && host->pointer(&ptr);
        if (in_game) {
            const int mx = ptr.width > 0 ? (int)((long long)ptr.x * (int)tw / ptr.width) : ptr.x;
            const int my = ptr.height > 0 ? (int)((long long)ptr.y * (int)th / ptr.height) : ptr.y;
            static int last_x = -1, last_y = -1;
            static bool read_before = false;
            if (modal && read_before && (mx != last_x || my != last_y)) pad_last = false;
            last_x = mx, last_y = my, read_before = modal;
            in.flags |= LS_UI_IN_POINTER_IN;
            in.pointer[0] = (float)mx, in.pointer[1] = (float)my;
            in.buttons = ptr.held & LS_UI_BUTTONS;
            in.pressed = ptr.pressed & LS_UI_BUTTONS;
            in.wheel[1] = (float)ptr.wheel;
            if (ptr.wheel) {
                in.flags |= LS_UI_IN_WHEEL_AT;
                in.wheel_at[0] = ptr.wheel_width > 0 ? (float)((long long)ptr.wheel_x * (int)tw / ptr.wheel_width) : (float)ptr.wheel_x;
                in.wheel_at[1] = ptr.wheel_height > 0 ? (float)((long long)ptr.wheel_y * (int)th / ptr.wheel_height) : (float)ptr.wheel_y;
            }
            if (in.pressed || ptr.wheel) pad_last = false;
        }
        in.released = (held_buttons & ~in.buttons) | (in_game ? ptr.released & LS_UI_BUTTONS & ~in.buttons : 0u);
        held_buttons = in.buttons;
        if (front && (GetAsyncKeyState(VK_SHIFT) & 0x8000)) in.flags |= LS_UI_IN_SHIFT;
        if (front && (GetAsyncKeyState(VK_CONTROL) & 0x8000)) in.flags |= LS_UI_IN_CTRL;
        const bool ours = hosting || (last & LS_UI_OUT_FOCUS);
        const bool pass = ours && (last & LS_UI_OUT_PASS_INPUT) && !(last & LS_UI_OUT_TEXT);
        const uint32_t raw = host->pad_raw ? host->pad_raw() : 0, press = raw & ~pad_held;
        pad_held = raw;
        uint32_t ways = 0;
        const uint32_t way_press = menu_ways.tick(raw, modal, &ways);
        if (ours && !pass) {
            const uint32_t dirs[4] = {LS_UI_NAV_UP, LS_UI_NAV_DOWN, LS_UI_NAV_LEFT, LS_UI_NAV_RIGHT};
            for (int i = 0; i < 4; i++) {
                const bool pressed = (way_press >> i & 1) != 0;
                if (pad_repeats[i].tick(pressed, (ways >> i & 1) != 0, now) || pressed) in.nav |= dirs[i];
            }
            const uint32_t face_press = ui_keys::menu_face_presses(press, faces.confirm, faces.back, faces.custom);
            if (face_press >> faces.confirm & 1) in.nav |= LS_UI_NAV_CONFIRM;
            if (face_press >> faces.back & 1) in.nav |= LS_UI_NAV_BACK;
            if (press >> HOS_PAD_LSHOULDER & 1) in.nav |= LS_UI_NAV_TAB_PREV;
            if (press >> HOS_PAD_RSHOULDER & 1) in.nav |= LS_UI_NAV_TAB_NEXT;
            if (press) pad_last = true;
            if (last & LS_UI_OUT_TEXT) {
                uint32_t got[64];
                const int n = host->take_text ? host->take_text(HOS_TEXT_ON, got, 64) : 0;
                text_on = true;
                for (int i = 0; i < n; i++) {
                    const uint32_t c = got[i];
                    if (c & HOS_TEXT_KEY) keys.push_back((uint16_t)(c & 0xFFFF));
                    else if (c >= 0x20 && c != 0x7F && !(c >= 0x80 && c < 0xA0) && c <= 0x10FFFF && !(c >= 0xD800 && c < 0xE000))
                        utf8_put(typed, c);
                }
                if (n) pad_last = false;
            } else if (host->take_key_press) {
                take_keys(in, keys);
                repeat_keys(in, keys, front, now);
            }
        }
        if (text_on && !(ours && (last & LS_UI_OUT_TEXT)) && host->take_text) {
            uint32_t drop[64];
            host->take_text(HOS_TEXT_OFF, drop, 64), text_on = false;
        }
        for (const uint32_t pair : {LS_UI_NAV_TAB_PREV | LS_UI_NAV_TAB_NEXT, LS_UI_NAV_UP | LS_UI_NAV_DOWN,
                                    LS_UI_NAV_LEFT | LS_UI_NAV_RIGHT})
            if ((in.nav & pair) == pair) in.nav &= ~pair;
        if (pad_last) in.flags |= LS_UI_IN_PAD;
    }
    if (host->take_text && !(asked.load(std::memory_order_relaxed) & LS_UI_OUT_TEXT)) {
        uint32_t before[64];
        host->take_text(HOS_TEXT_OFF, before, 64);
    }
    if (pad_last) {
        switch (insert ? faces.face : host->prompt_face ? host->prompt_face() : -1) {
        case HOS_PROMPT_XBOX: in.glyphs = 1; break;
        case HOS_PROMPT_PS4: case HOS_PROMPT_PS5: in.glyphs = 2; break;
        case HOS_PROMPT_SWITCH: in.glyphs = 3; break;
        case HOS_PROMPT_STEAMDECK: in.glyphs = 4; break;
        default: break;
        }
        if (in.glyphs && insert)   // (the faces its prompts name, one-based: gpu/vk/ui_draw.h LsUiInput.glyphs)
            in.glyphs |= (uint32_t)(faces.confirm + 1) << 8 | (uint32_t)(faces.back + 1) << 12 | (uint32_t)(faces.compact + 1) << 16;
    }
    in.keys = keys.data(), in.nkeys = (uint32_t)keys.size();
    in.text = (const uint8_t*)typed.data(), in.ntext = (uint32_t)typed.size();
    in.compose_caret = -1;
    if (took_any) in.flags |= LS_UI_IN_TAKEN, in.taken = serial_taken;
    static uint64_t in_serial = 0, press_serial = 0;
    in.serial = ++in_serial;
    if (in.pressed) press_serial = in_serial;
    LsUiOutput out{};
    frame = host->ui_present(&in, tw, th, &out);
    repeat_moves(out.moves);
    if (host->clipboard_put && (out.flags & LS_UI_OUT_COPY) && out.copy && out.ncopy) host->clipboard_put((const char*)out.copy, out.ncopy);
    if (out.cursor != cursor_told && host->cursor) host->cursor(cursor_told = out.cursor);
    tell_hits(out, tw, th, press_serial > out.seen);
    if (frame && frame->version != LS_UI_VERSION) {
        if (!told_version)
            told_version = true, logf("d3d12: ui: the game side's frames are version %u, this renderer's %u: not drawn", frame->version,
                                      LS_UI_VERSION);
        frame = nullptr;
    }
    asked.store(out.flags, std::memory_order_relaxed);
}

// ---- the draws ----

/// The game's picture inside a target of w x h at the aspect the host asks (0: the target's own), letterboxed
void picture_rect(float w, float h, float aspect, float out[4]) {
    out[0] = 0, out[1] = 0, out[2] = w, out[3] = h;
    if (aspect <= 0 || w <= 0 || h <= 0) return;
    if (w / h > aspect) {
        const float pw = h * aspect;
        out[0] = (w - pw) * 0.5f, out[2] = pw;
    } else {
        const float ph = w / aspect;
        out[1] = (h - ph) * 0.5f, out[3] = ph;
    }
}

struct Draw {
    ID3D12GraphicsCommandList* l;
    const Psos* p;
    Consts k;
    D3D12_GPU_VIRTUAL_ADDRESS quads, clips;
    bool mesh_bound = false;
    ID3D12PipelineState* bound = nullptr;
};

void draw_batches(Draw& d, const LsUiFrame* f, uint32_t first, uint32_t count) {
    const D3D12_GPU_DESCRIPTOR_HANDLE heap_at = gpu_start(heap);
    for (uint32_t i = first; i < first + count && i < f->nbatches; i++) {
        const LsUiBatch& b = f->batches[i];
        if (!b.count) continue;
        const Tex* t = texture_of(b.texture);
        d.k.tex_kind = t ? t->kind : 0;
        if (t) {
            D3D12_GPU_DESCRIPTOR_HANDLE at = heap_at;
            at.ptr += (UINT64)t->slot * heap_step;
            d.l->SetGraphicsRootDescriptorTable(1, at);
        } else if (b.texture) {
            continue;   // (its texture not made: a page with no room, nothing to sample)
        }
        if (b.kind == LS_UI_BATCH_MESH) {
            if (b.first + b.count > f->nindices) continue;
            if (d.bound != d.p->mesh) d.l->SetPipelineState(d.bound = d.p->mesh), d.l->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            d.k.mesh_clip = b.clip < f->nclips ? b.clip : 0;
            d.l->SetGraphicsRoot32BitConstants(0, sizeof(Consts) / 4, &d.k, 0);
            d.l->DrawIndexedInstanced(b.count, 1, b.first, 0, 0);
        } else {
            if (b.first + b.count > f->nquads) continue;
            if (d.bound != d.p->quad) d.l->SetPipelineState(d.bound = d.p->quad), d.l->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            d.k.base = b.first;
            d.l->SetGraphicsRoot32BitConstants(0, sizeof(Consts) / 4, &d.k, 0);
            d.l->DrawInstanced(4, b.count, 0, 0);
        }
    }
}

void draw_root(Draw& d, const LsUiFrame* f, const LsUiRoot& g, const float pic[4]) {
    const Consts plain = d.k;
    if (g.kind == LS_UI_ROOT_WORLD) {   // (at its point on the picture, scaled about it, faded; no occlusion here yet)
        d.k.anchor[0] = g.anchor[0], d.k.anchor[1] = g.anchor[1];
        d.k.to[0] = pic[0] + g.frac[0] * pic[2], d.k.to[1] = pic[1] + g.frac[1] * pic[3];
        d.k.k = g.scale > 0 ? g.scale : 1.0f;
        d.k.alpha = std::clamp(g.alpha, 0.0f, 1.0f);
        if (d.k.alpha <= 0) {
            d.k = plain;
            return;
        }
    }
    draw_batches(d, f, g.first, g.count);
    d.k = plain;
}

void draw(ID3D12Resource* buffer, DXGI_FORMAT format, uint32_t w, uint32_t h) {
    const LsUiFrame* f = frame;
    if (!f || !buffer) return;
    if (!f->same || f->serial != serial_taken) take_textures(*f);
    serial_taken = f->serial, took_any = true;
    if (!f->nbatches) return;
    const DXGI_FORMAT srgb = srgb_of(format);
    const DXGI_FORMAT view = srgb != DXGI_FORMAT_UNKNOWN ? srgb : format;
    const Psos* p = psos_for(view);
    if (!p) return;
    // (the frame's quads, clips, vertices and indices into the upload ring, then the draws: nothing taken from the ring
    //  between them sends the list)
    const auto put = [](const void* src, uint64_t n, ID3D12Resource** buf, uint64_t* at) -> bool {
        if (!n) return true;
        uint8_t* dst = ring_upload(n, 256, buf, at);
        if (!dst) return false;
        memcpy(dst, src, n);
        return true;
    };
    static const LsUiClip kWhole{};
    ID3D12Resource *qb = nullptr, *cb = nullptr, *vb = nullptr, *ib = nullptr;
    uint64_t qa = 0, ca = 0, va = 0, ia = 0;
    const uint64_t qn = (uint64_t)f->nquads * sizeof(LsUiQuad), cn = (uint64_t)std::max(f->nclips, 1u) * sizeof(LsUiClip);
    const uint64_t vn = (uint64_t)f->nvertices * sizeof(LsUiVertex), in_ = (uint64_t)f->nindices * sizeof(uint32_t);
    // (chosen by the count: the game sends an empty Rust Vec's pointer, which is not null and points at nothing)
    static const LsUiQuad kNoQuad{};
    if (!put(qn ? (const void*)f->quads : &kNoQuad, qn ? qn : sizeof(LsUiQuad), &qb, &qa) ||
        !put(f->nclips && f->clips ? (const void*)f->clips : &kWhole, cn, &cb, &ca) || !put(f->vertices, vn, &vb, &va) ||
        !put(f->indices, in_, &ib, &ia)) {
        static bool told;
        if (!told) told = true, logf("d3d12: ui: no room in the upload ring for the UI's lists: the frame goes without them");
        return;
    }
    ID3D12GraphicsCommandList* l = cmd();
    if (!l) return;
    // (the buffer's view: an sRGB one where its format has one, made in this file's own heap, in turn)
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = cpu_start(rtv_heap);
    rtv.ptr += (SIZE_T)(rtv_next++ % kRtvs) * rtv_step;
    D3D12_RENDER_TARGET_VIEW_DESC rv{};
    rv.Format = view;
    rv.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
    view_rtv(buffer, &rv, rtv);
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition.pResource = buffer;
    b.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    b.Transition.StateBefore = D3D12_RESOURCE_STATE_PRESENT, b.Transition.StateAfter = D3D12_RESOURCE_STATE_RENDER_TARGET;
    l->ResourceBarrier(1, &b);
    l->SetDescriptorHeaps(1, &heap);
    l->SetGraphicsRootSignature(root);
    l->OMSetRenderTargets(1, &rtv, FALSE, nullptr);
    const D3D12_VIEWPORT vpt{0, 0, (float)w, (float)h, 0, 1};
    l->RSSetViewports(1, &vpt);
    const D3D12_RECT whole{0, 0, (LONG)w, (LONG)h};
    l->RSSetScissorRects(1, &whole);
    l->SetGraphicsRootShaderResourceView(2, qb->GetGPUVirtualAddress() + qa);
    l->SetGraphicsRootShaderResourceView(3, cb->GetGPUVirtualAddress() + ca);
    if (vn && in_) {
        const D3D12_VERTEX_BUFFER_VIEW vbv{vb->GetGPUVirtualAddress() + va, (UINT)vn, (UINT)sizeof(LsUiVertex)};
        const D3D12_INDEX_BUFFER_VIEW ibv{ib->GetGPUVirtualAddress() + ia, (UINT)in_, DXGI_FORMAT_R32_UINT};
        l->IASetVertexBuffers(0, 1, &vbv);
        l->IASetIndexBuffer(&ibv);
    }
    Draw d{l, p, {}, 0, 0};
    d.k.size[0] = (float)w, d.k.size[1] = (float)h;
    d.k.mode = srgb != DXGI_FORMAT_UNKNOWN || format == DXGI_FORMAT_R16G16B16A16_FLOAT ? 0u : 1u;
    d.k.k = 1.0f, d.k.alpha = 1.0f;
    float pic[4];
    picture_rect((float)f->width, (float)f->height, host->aspect_ratio ? host->aspect_ratio() : 0.0f, pic);
    const bool closed = !modal_now.load(std::memory_order_relaxed), debug = debug_hosted.load(std::memory_order_relaxed);
    if (!f->nroots || !f->roots) {
        draw_batches(d, f, 0, f->nbatches);
    } else {
        for (uint32_t i = 0; i < f->nroots; i++) {
            const LsUiRoot& g = f->roots[i];
            if (g.kind == LS_UI_ROOT_POPOUT || g.kind == LS_UI_ROOT_HOSTED_BAR) continue;
            // (a mod's pause page goes over the native menu here, not under its graphics as gpu/vk/vk_ui.cpp draw_pause puts
            //  it (docs/d3d12.md section 11); the fill for under the native Back label would cover the label)
            if (g.kind == LS_UI_ROOT_PAUSE_BACK) continue;
            // (the hosted page and what is drawn over it: after the rest, below; but the debug page in play here)
            if ((g.kind == LS_UI_ROOT_HOSTED || g.kind == LS_UI_ROOT_OVER_HOSTED) && (!closed || !debug)) continue;
            draw_root(d, f, g, pic);
        }
        if (!closed && frame_hosted(f))
            for (const uint32_t kind : {(uint32_t)LS_UI_ROOT_HOSTED, (uint32_t)LS_UI_ROOT_OVER_HOSTED, (uint32_t)LS_UI_ROOT_HOSTED_BAR})
                for (uint32_t i = 0; i < f->nroots; i++)
                    if (f->roots[i].kind == kind) draw_root(d, f, f->roots[i], pic);
    }
    b.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET, b.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
    l->ResourceBarrier(1, &b);
    list_state_lost();   // (its heap, root signature and pipeline set here: the next draw of the game's sets its own again)
}

std::atomic<int64_t> prepare_logged{-1};

}  // namespace

void ui_target(ID3D12Resource*, D3D12_CPU_DESCRIPTOR_HANDLE, DXGI_FORMAT) {}

void ui_sent(uint64_t gpu) {
    for (Dead& d : dead)
        if (!d.value) d.value = gpu;
    reap();
}

bool ui_modal() { return modal_now.load(std::memory_order_relaxed); }

void menu_start() {}

void menu_window_known() {}

void menu_swapchain_made() {}

void menu_frame(ID3D12Resource* buffer, D3D12_CPU_DESCRIPTOR_HANDLE, DXGI_FORMAT format, uint32_t w, uint32_t h, uint32_t, uint32_t) {
    if (!usable() || !w || !h) return;
    tick(w, h);
    if (!gpu_tried) gpu_ready = gpu_init();
    if (gpu_ready) draw(buffer, format, w, h);
}

// (the shader preparation's progress: a log line at its start and end; 4.x's start-up screen is the game's, which asks
// startup_view: never on here, d3d_startup.cpp)
void menu_prepare_progress(int64_t done, int64_t total, bool finished) {
    if (finished || (done == 0 && total > 0 && prepare_logged.exchange(total) != total))
        logf("d3d12: shader preparation %lld of %lld%s", (long long)done, (long long)total, finished ? ": done" : "");
}

}  // namespace d3d
