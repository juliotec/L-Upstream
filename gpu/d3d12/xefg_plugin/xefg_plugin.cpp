// (longshot) The Direct3D 12 back end's XeSS Frame Generation plugin (../xefg_plugin.h): the only file of a build that Intel's
// XeSS-FG headers are compiled into. Built on the player's own PC, once they accepted Intel's licence, and never shipped. Each
// call is handed to Intel's libxess_fg.dll, its functions taken by name with the headers' types. No decision is made here.
#include "../xefg_plugin.h"

#include <type_traits>

#include "xess_fg/xefg_swapchain.h"
#include "xess_fg/xefg_swapchain_d3d12.h"

namespace {

// (the inputs as d3d_xefg.cpp's head says: XeSS-FG's defaults)
constexpr uint32_t kInitFlags = XEFG_SWAPCHAIN_INIT_FLAG_NONE;

struct Intel {
    decltype(&xefgSwapChainD3D12CreateContext) create;
    decltype(&xefgSwapChainD3D12BuildPipelines) build;
    decltype(&xefgSwapChainD3D12InitFromSwapChainDesc) init;
    decltype(&xefgSwapChainD3D12GetSwapChainPtr) swapchain;
    decltype(&xefgSwapChainD3D12TagFrameResource) tag;
    decltype(&xefgSwapChainTagFrameConstants) constants;
    decltype(&xefgSwapChainSetEnabled) enable;
    decltype(&xefgSwapChainSetPresentId) present_id;
    decltype(&xefgSwapChainGetLastPresentStatus) status;
    decltype(&xefgSwapChainSetLatencyReduction) latency;
    decltype(&xefgSwapChainGetProperties) properties;
    decltype(&xefgSwapChainGetVersion) version;
    decltype(&xefgSwapChainDestroy) destroy;
    decltype(&xefgSwapChainSetLoggingCallback) logging;                // (optional)
    decltype(&xefgSwapChainSetNumInterpolatedFrames) set_count;        // (optional)
    decltype(&xefgSwapChainSetUiCompositionState) compose;             // (optional)
};
Intel in;

xefg_swapchain_handle_t of(LsXefgContext* c) { return reinterpret_cast<xefg_swapchain_handle_t>(c); }

uint32_t load(void* library) {
    const HMODULE lib = static_cast<HMODULE>(library);
    const auto get = [&](auto& f, const char* name) {
        f = reinterpret_cast<std::remove_reference_t<decltype(f)>>(reinterpret_cast<void*>(GetProcAddress(lib, name)));
        return f != nullptr;
    };
    bool all = true;
    all &= get(in.create, "xefgSwapChainD3D12CreateContext");
    all &= get(in.build, "xefgSwapChainD3D12BuildPipelines");
    all &= get(in.init, "xefgSwapChainD3D12InitFromSwapChainDesc");
    all &= get(in.swapchain, "xefgSwapChainD3D12GetSwapChainPtr");
    all &= get(in.tag, "xefgSwapChainD3D12TagFrameResource");
    all &= get(in.constants, "xefgSwapChainTagFrameConstants");
    all &= get(in.enable, "xefgSwapChainSetEnabled");
    all &= get(in.present_id, "xefgSwapChainSetPresentId");
    all &= get(in.status, "xefgSwapChainGetLastPresentStatus");
    all &= get(in.latency, "xefgSwapChainSetLatencyReduction");
    all &= get(in.properties, "xefgSwapChainGetProperties");
    all &= get(in.version, "xefgSwapChainGetVersion");
    all &= get(in.destroy, "xefgSwapChainDestroy");
    get(in.logging, "xefgSwapChainSetLoggingCallback");
    const bool count = get(in.set_count, "xefgSwapChainSetNumInterpolatedFrames");
    const bool compose = get(in.compose, "xefgSwapChainSetUiCompositionState");
    return all ? LS_XEFG_FOUND | (count ? LS_XEFG_COUNT : 0) | (compose ? LS_XEFG_COMPOSE : 0) : 0;
}

const char* result_name(LsXefgResult r) {
    switch (r) {
    case XEFG_SWAPCHAIN_RESULT_WARNING_OLD_DRIVER: return "an old driver";
    case XEFG_SWAPCHAIN_RESULT_WARNING_TOO_FEW_FRAMES: return "too few frames";
    case XEFG_SWAPCHAIN_RESULT_WARNING_FRAMES_ID_MISMATCH: return "frame ids out of order";
    case XEFG_SWAPCHAIN_RESULT_WARNING_MISSING_PRESENT_STATUS: return "no status for the last present";
    case XEFG_SWAPCHAIN_RESULT_WARNING_RESOURCE_SIZES_MISMATCH: return "inputs of another size than the frame before's";
    case XEFG_SWAPCHAIN_RESULT_SUCCESS: return "success";
    case XEFG_SWAPCHAIN_RESULT_ERROR_UNSUPPORTED_DEVICE: return "an unsupported device";
    case XEFG_SWAPCHAIN_RESULT_ERROR_UNSUPPORTED_DRIVER: return "an unsupported driver";
    case XEFG_SWAPCHAIN_RESULT_ERROR_UNINITIALIZED: return "not initialised";
    case XEFG_SWAPCHAIN_RESULT_ERROR_INVALID_ARGUMENT: return "an invalid argument";
    case XEFG_SWAPCHAIN_RESULT_ERROR_DEVICE_OUT_OF_MEMORY: return "out of video memory";
    case XEFG_SWAPCHAIN_RESULT_ERROR_DEVICE: return "a device error";
    case XEFG_SWAPCHAIN_RESULT_ERROR_NOT_IMPLEMENTED: return "not implemented";
    case XEFG_SWAPCHAIN_RESULT_ERROR_INVALID_CONTEXT: return "an invalid context";
    case XEFG_SWAPCHAIN_RESULT_ERROR_OPERATION_IN_PROGRESS: return "an operation in progress";
    case XEFG_SWAPCHAIN_RESULT_ERROR_UNSUPPORTED: return "unsupported";
    case XEFG_SWAPCHAIN_RESULT_ERROR_CANT_LOAD_LIBRARY: return "a library it cannot load";
    case XEFG_SWAPCHAIN_RESULT_ERROR_MISMATCH_INPUT_RESOURCES: return "inputs the UI mode does not take";
    case XEFG_SWAPCHAIN_RESULT_ERROR_INCORRECT_OUTPUT_RESOURCES: return "outputs it does not take";
    case XEFG_SWAPCHAIN_RESULT_ERROR_INCORRECT_INPUT_RESOURCES: return "too few inputs";
    case XEFG_SWAPCHAIN_RESULT_ERROR_LATENCY_REDUCTION_UNSUPPORTED: return "XeLL's latency reduction not as it needs";
    case XEFG_SWAPCHAIN_RESULT_ERROR_LATENCY_REDUCTION_FUNCTION_MISSING: return "an XeLL without the functions it needs";
    case XEFG_SWAPCHAIN_RESULT_ERROR_HRESULT_FAILURE: return "a Windows call failed";
    case XEFG_SWAPCHAIN_RESULT_ERROR_DXGI_INVALID_CALL: return "DXGI's invalid call";
    case XEFG_SWAPCHAIN_RESULT_ERROR_POINTER_STILL_IN_USE: return "its swapchain still in use";
    case XEFG_SWAPCHAIN_RESULT_ERROR_INVALID_DESCRIPTOR_HEAP: return "no descriptor heap";
    case XEFG_SWAPCHAIN_RESULT_ERROR_WRONG_CALL_ORDER: return "the wrong call order";
    default: return "an unknown error";
    }
}

LsXefgResult version(uint32_t out[3]) {
    xefg_swapchain_version_t v{};
    const LsXefgResult r = in.version(&v);
    out[0] = v.major, out[1] = v.minor, out[2] = v.patch;
    return r;
}

LsXefgResult create(ID3D12Device* device, LsXefgContext** out) {
    xefg_swapchain_handle_t h = nullptr;
    const LsXefgResult r = in.create(device, &h);
    *out = reinterpret_cast<LsXefgContext*>(h);
    return r;
}

void (*log_to)(const char*, uint32_t);
void on_message(const char* message, xefg_swapchain_logging_level_t level, void*) {   // (any thread)
    log_to(message ? message : "", level >= XEFG_SWAPCHAIN_LOGGING_LEVEL_ERROR);
}
void set_log(LsXefgContext* c, void (*log)(const char*, uint32_t)) {
    log_to = log;
    if (in.logging) in.logging(of(c), XEFG_SWAPCHAIN_LOGGING_LEVEL_WARNING, &on_message, nullptr);
}

LsXefgResult set_latency(LsXefgContext* c, void* xell) { return in.latency(of(c), xell); }

LsXefgResult most(LsXefgContext* c, uint32_t* out) {
    xefg_swapchain_properties_t p{};
    const LsXefgResult r = in.properties(of(c), &p);
    *out = p.maxSupportedInterpolations;
    return r;
}

LsXefgResult build(LsXefgContext* c) { return in.build(of(c), nullptr, 0, kInitFlags); }

LsXefgResult init(LsXefgContext* c, HWND window, const DXGI_SWAP_CHAIN_DESC1* desc, ID3D12CommandQueue* queue,
                  IDXGIFactory2* factory, uint32_t frames) {
    xefg_swapchain_d3d12_init_params_t p{};
    p.pApplicationSwapChain = nullptr;   // (InitFromSwapChainDesc makes the swapchain: no swapchain of the window's before it)
    p.initFlags = kInitFlags;
    p.maxInterpolatedFrames = frames;
    // (the picture without the HUD interpolated, the HUD taken from the window's: on for the frames given one, set_compose)
    p.uiMode = XEFG_SWAPCHAIN_UI_MODE_BACKBUFFER_HUDLESS;
    return in.init(of(c), window, desc, nullptr, queue, factory, &p);
}

LsXefgResult swapchain(LsXefgContext* c, const IID* iid, void** out) { return in.swapchain(of(c), *iid, out); }

LsXefgResult input(LsXefgContext* c, uint32_t frame, LsXefgInput what, ID3D12Resource* picture, D3D12_RESOURCE_STATES state,
                   uint32_t width, uint32_t height) {
    xefg_swapchain_d3d12_resource_data_t r{};
    r.type = what == LS_XEFG_DEPTH    ? XEFG_SWAPCHAIN_RES_DEPTH
             : what == LS_XEFG_MOTION ? XEFG_SWAPCHAIN_RES_MOTION_VECTOR
                                      : XEFG_SWAPCHAIN_RES_HUDLESS_COLOR;
    r.validity = XEFG_SWAPCHAIN_RV_UNTIL_NEXT_PRESENT;
    r.resourceBase = {0, 0};
    r.resourceSize = {width, height};
    r.pResource = picture;
    r.incomingState = state;
    return in.tag(of(c), nullptr, frame, &r);
}

LsXefgResult camera(LsXefgContext* c, uint32_t frame, const LsXefgCamera* camera) {
    xefg_swapchain_frame_constant_data_t k{};
    static_assert(sizeof k.viewMatrix == sizeof camera->view && sizeof k.projectionMatrix == sizeof camera->projection);
    for (int i = 0; i < 16; i++) k.viewMatrix[i] = camera->view[i], k.projectionMatrix[i] = camera->projection[i];
    k.jitterOffsetX = camera->jitter[0], k.jitterOffsetY = camera->jitter[1];
    k.motionVectorScaleX = k.motionVectorScaleY = 1.0f;
    k.resetHistory = camera->reset;
    k.frameRenderTime = 0.0f;   // (not known; Intel: 0 when it is not)
    return in.constants(of(c), frame, &k);
}

LsXefgResult set_enabled(LsXefgContext* c, uint32_t on) { return in.enable(of(c), on); }
LsXefgResult set_count(LsXefgContext* c, uint32_t frames) {
    return in.set_count ? in.set_count(of(c), frames) : XEFG_SWAPCHAIN_RESULT_ERROR_NOT_IMPLEMENTED;
}
LsXefgResult set_compose(LsXefgContext* c, uint32_t on) {
    return in.compose ? in.compose(of(c), on ? XEFG_SWAPCHAIN_UI_COMPOSITION_STATE_ENABLED
                                             : XEFG_SWAPCHAIN_UI_COMPOSITION_STATE_DISABLED)
                      : XEFG_SWAPCHAIN_RESULT_ERROR_NOT_IMPLEMENTED;
}
LsXefgResult set_present(LsXefgContext* c, uint32_t frame) { return in.present_id(of(c), frame); }

LsXefgResult status(LsXefgContext* c, LsXefgStatus* out) {
    xefg_swapchain_present_status_t s{};
    const LsXefgResult r = in.status(of(c), &s);
    out->presented = s.framesPresented, out->making = s.isFrameGenEnabled ? 1u : 0u, out->result = s.frameGenResult;
    return r;
}

LsXefgResult destroy(LsXefgContext* c) { return in.destroy(of(c)); }

const LsXefgApi kApi = {
    LS_XEFG_ABI, sizeof(LsXefgApi), load,   result_name, version,     create,    set_log,     set_latency, most,   build,
    init,        swapchain,         input,  camera,      set_enabled, set_count, set_compose, set_present, status, destroy,
};

}  // namespace

extern "C" __declspec(dllexport) const LsXefgApi* longshot_xefg_api(uint32_t abi) { return abi == LS_XEFG_ABI ? &kApi : nullptr; }
