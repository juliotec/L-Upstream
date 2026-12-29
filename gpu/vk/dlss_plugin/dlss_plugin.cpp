// (longshot) The DLSS plugin, longshot_dlss.so / .dll: NVIDIA's NGX SDK behind the table of dlss_plugin.h.
//
// Built only on a player's own PC, once they accepted NVIDIA's licence (the builder's `--upscaler dlss`), from this file and
// the SDK the builder downloaded there. It holds NVIDIA's static library, so it never leaves that PC: not in a release, a
// pull request or a chat. Only calls are here. Every decision (which sizes, when a feature is made or let go, what the log
// says) is the renderer's, vk_dlss.cpp, which has none of the SDK in it.
#include "../dlss_plugin.h"

#include "nvsdk_ngx_vk.h"
#include "nvsdk_ngx_helpers.h"
#include "nvsdk_ngx_helpers_vk.h"
#include "nvsdk_ngx_helpers_dlssg_vk.h"

#include <string.h>

#include <initializer_list>

namespace {

// What the interface names by number is the SDK's (a new SDK that moved one does not compile)
static_assert(LS_NGX_OK == NVSDK_NGX_Result_Success && LS_NGX_FAIL == NVSDK_NGX_Result_Fail);
static_assert(LS_NGX_NOT_SUPPORTED == NVSDK_NGX_Result_FAIL_FeatureNotSupported);
static_assert(LS_NGX_NOT_FOUND == NVSDK_NGX_Result_FAIL_FeatureNotFound);
static_assert(LS_NGX_INVALID_PARAMETER == NVSDK_NGX_Result_FAIL_InvalidParameter);
static_assert(LS_NGX_OUT_OF_DATE == NVSDK_NGX_Result_FAIL_OutOfDate);
static_assert(LS_NGX_OUT_OF_MEMORY == NVSDK_NGX_Result_FAIL_OutOfGPUMemory);
static_assert((int)LS_DLSS_PERFORMANCE == NVSDK_NGX_PerfQuality_Value_MaxPerf);
static_assert((int)LS_DLSS_BALANCED == NVSDK_NGX_PerfQuality_Value_Balanced);
static_assert((int)LS_DLSS_QUALITY == NVSDK_NGX_PerfQuality_Value_MaxQuality);
static_assert((int)LS_DLSS_ULTRA_PERFORMANCE == NVSDK_NGX_PerfQuality_Value_UltraPerformance);
static_assert((int)LS_DLSS_DLAA == NVSDK_NGX_PerfQuality_Value_DLAA);
static_assert((int)LS_DLSS_PRESET_DEFAULT == NVSDK_NGX_DLSS_Hint_Render_Preset_Default);
static_assert((int)LS_DLSS_PRESET_E == NVSDK_NGX_DLSS_Hint_Render_Preset_E);
static_assert((int)LS_DLSS_PRESET_K == NVSDK_NGX_DLSS_Hint_Render_Preset_K);
static_assert((int)LS_DLSS_PRESET_L == NVSDK_NGX_DLSS_Hint_Render_Preset_L);
static_assert((int)LS_DLSS_PRESET_M == NVSDK_NGX_DLSS_Hint_Render_Preset_M);
static_assert(sizeof(NVSDK_NGX_Resource_VK) <= sizeof(LsNgxResource) && alignof(NVSDK_NGX_Resource_VK) <= alignof(LsNgxResource));

NVSDK_NGX_Parameter* ngx(LsNgxParams* p) { return reinterpret_cast<NVSDK_NGX_Parameter*>(p); }
const NVSDK_NGX_Parameter* ngx(const LsNgxParams* p) { return reinterpret_cast<const NVSDK_NGX_Parameter*>(p); }
NVSDK_NGX_Parameter** ngx(LsNgxParams** p) { return reinterpret_cast<NVSDK_NGX_Parameter**>(p); }
NVSDK_NGX_Handle* ngx(LsNgxFeature* f) { return reinterpret_cast<NVSDK_NGX_Handle*>(f); }
const NVSDK_NGX_Handle* ngx(const LsNgxFeature* f) { return reinterpret_cast<const NVSDK_NGX_Handle*>(f); }
NVSDK_NGX_Handle** ngx(LsNgxFeature** f) { return reinterpret_cast<NVSDK_NGX_Handle**>(f); }
/// (NGX's calls take their inputs as not const and write none of them)
NVSDK_NGX_Resource_VK* ngx(const LsNgxResource* r) {
    return const_cast<NVSDK_NGX_Resource_VK*>(reinterpret_cast<const NVSDK_NGX_Resource_VK*>(r));
}

void (*g_log)(const char*) = nullptr;   // (the renderer's, the same one at every call)
void NVSDK_CONV log_line(const char* message, NVSDK_NGX_Logging_Level, NVSDK_NGX_Feature) {
    if (g_log) g_log(message);
}

NVSDK_NGX_FeatureCommonInfo common_info(const LsNgxStart* s) {
    g_log = s->log;
    NVSDK_NGX_FeatureCommonInfo info{};
    info.PathListInfo.Path = const_cast<const wchar_t**>(s->runtime_dirs);
    info.PathListInfo.Length = s->runtime_dir_count;
    info.LoggingInfo.LoggingCallback = log_line;
    info.LoggingInfo.MinimumLoggingLevel = NVSDK_NGX_LOGGING_LEVEL_ON;
    info.LoggingInfo.DisableOtherLoggingSinks = true;
    return info;
}

LsNgxResult start(const LsNgxStart* s) {
    const NVSDK_NGX_FeatureCommonInfo info = common_info(s);
    return NVSDK_NGX_VULKAN_Init_with_ProjectID(s->project_id, NVSDK_NGX_ENGINE_TYPE_CUSTOM, s->engine_version, s->data_dir,
                                                s->instance, s->physical, s->device, s->instance_proc, s->device_proc, &info);
}
LsNgxResult capabilities(LsNgxParams** p) { return NVSDK_NGX_VULKAN_GetCapabilityParameters(ngx(p)); }
LsNgxResult new_params(LsNgxParams** p) { return NVSDK_NGX_VULKAN_AllocateParameters(ngx(p)); }
void free_params(LsNgxParams* p) { NVSDK_NGX_VULKAN_DestroyParameters(ngx(p)); }

// (NGX's C functions, not NVSDK_NGX_Parameter's virtual ones: its object comes from NVIDIA's MSVC-built library, whose
// vtable order is not the Itanium ABI's that llvm-mingw calls with. The overloads only lined up by luck)
void set_int(LsNgxParams* p, const char* key, int32_t v) { NVSDK_NGX_Parameter_SetI(ngx(p), key, v); }
void set_uint(LsNgxParams* p, const char* key, uint32_t v) { NVSDK_NGX_Parameter_SetUI(ngx(p), key, v); }
void set_float(LsNgxParams* p, const char* key, float v) { NVSDK_NGX_Parameter_SetF(ngx(p), key, v); }
void set_resource(LsNgxParams* p, const char* key, LsNgxResource* v) { NVSDK_NGX_Parameter_SetVoidPointer(ngx(p), key, v); }
LsNgxResult get_int(LsNgxParams* p, const char* key, int32_t* v) { return NVSDK_NGX_Parameter_GetI(ngx(p), key, v); }

void image(LsNgxResource* out, VkImageView view, VkImage im, VkFormat format, uint32_t w, uint32_t h, uint32_t write) {
    const NVSDK_NGX_Resource_VK r = NVSDK_NGX_Create_ImageView_Resource_VK(
        view, im, {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1}, format, w, h, write != 0);
    memcpy(out, &r, sizeof r);
}
void buffer(LsNgxResource* out, VkBuffer b, uint32_t bytes, uint32_t write) {
    const NVSDK_NGX_Resource_VK r = NVSDK_NGX_Create_Buffer_Resource_VK(b, bytes, write != 0);
    memcpy(out, &r, sizeof r);
}

LsNgxResult create(VkCommandBuffer cmd, uint32_t number, LsNgxParams* p, LsNgxFeature** f) {
    return NVSDK_NGX_VULKAN_CreateFeature(cmd, (NVSDK_NGX_Feature)number, ngx(p), ngx(f));
}
LsNgxResult evaluate(VkCommandBuffer cmd, const LsNgxFeature* f, const LsNgxParams* p) {
    return NVSDK_NGX_VULKAN_EvaluateFeature(cmd, ngx(f), ngx(p), nullptr);
}
void release(LsNgxFeature* f) { NVSDK_NGX_VULKAN_ReleaseFeature(ngx(f)); }

// ---- DLSS

void sr_caps(LsNgxParams* p, LsNgxCaps* out) {
    int init = 0;
    *out = {};
    NVSDK_NGX_Parameter_GetI(ngx(p), NVSDK_NGX_Parameter_SuperSampling_Available, &out->available);
    NVSDK_NGX_Parameter_GetI(ngx(p), NVSDK_NGX_Parameter_SuperSampling_NeedsUpdatedDriver, &out->needs_driver);
    NVSDK_NGX_Parameter_GetI(ngx(p), NVSDK_NGX_Parameter_SuperSampling_FeatureInitResult, &init);
    NVSDK_NGX_Parameter_GetUI(ngx(p), NVSDK_NGX_Parameter_SuperSampling_MinDriverVersionMajor, &out->driver_major);
    NVSDK_NGX_Parameter_GetUI(ngx(p), NVSDK_NGX_Parameter_SuperSampling_MinDriverVersionMinor, &out->driver_minor);
    out->init = (uint32_t)init;
}
LsNgxResult sr_sizes(LsNgxParams* p, uint32_t ow, uint32_t oh, int32_t mode, LsDlssSizes* s) {
    float sharpness = 0;
    *s = {};
    return NGX_DLSS_GET_OPTIMAL_SETTINGS(ngx(p), ow, oh, (NVSDK_NGX_PerfQuality_Value)mode, &s->width, &s->height,
                                         &s->max_width, &s->max_height, &s->min_width, &s->min_height, &sharpness);
}
LsNgxResult sr_memory(LsNgxParams* p, uint64_t* bytes) {
    unsigned long long n = 0;
    const NVSDK_NGX_Result r = NGX_DLSS_GET_STATS(ngx(p), &n);
    *bytes = n;
    return r;
}
LsNgxResult sr_create(VkCommandBuffer cmd, LsNgxParams* p, const LsDlssCreate* c, LsNgxFeature** f) {
    NVSDK_NGX_Parameter_SetUI(ngx(p), NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Quality, c->preset_quality);
    for (const char* key : {NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_DLAA, NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Balanced,
                            NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Performance,
                            NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_UltraPerformance,
                            NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_UltraQuality})
        NVSDK_NGX_Parameter_SetUI(ngx(p), key, c->preset_other);
    NVSDK_NGX_DLSS_Create_Params cp{};
    cp.Feature.InWidth = c->in_width, cp.Feature.InHeight = c->in_height;
    cp.Feature.InTargetWidth = c->out_width, cp.Feature.InTargetHeight = c->out_height;
    cp.Feature.InPerfQualityValue = (NVSDK_NGX_PerfQuality_Value)c->mode;
    // (motion at the render size, not jittered; depth not reversed. LDR colour is already tonemapped: no exposure)
    cp.InFeatureCreateFlags = NVSDK_NGX_DLSS_Feature_Flags_MVLowRes |
                              (c->hdr ? NVSDK_NGX_DLSS_Feature_Flags_IsHDR | NVSDK_NGX_DLSS_Feature_Flags_AutoExposure : 0);
    return NGX_VULKAN_CREATE_DLSS_EXT(cmd, 1, 1, ngx(f), ngx(p), &cp);
}
LsNgxResult sr_evaluate(VkCommandBuffer cmd, LsNgxFeature* feature, LsNgxParams* p, const LsDlssEvaluate* f) {
    NVSDK_NGX_VK_DLSS_Eval_Params ep{};
    ep.Feature.pInColor = ngx(f->color), ep.Feature.pInOutput = ngx(f->output);
    ep.pInDepth = ngx(f->depth), ep.pInMotionVectors = ngx(f->motion);
    ep.pInBiasCurrentColorMask = ngx(f->bias);
    ep.InJitterOffsetX = f->jitter[0], ep.InJitterOffsetY = f->jitter[1];
    ep.InRenderSubrectDimensions = {f->render_width, f->render_height};
    ep.InReset = f->reset ? 1 : 0;
    ep.InMVScaleX = ep.InMVScaleY = 1.0f;
    return NGX_VULKAN_EVALUATE_DLSS_EXT(cmd, ngx(feature), ngx(p), &ep);
}

// ---- DLSS Frame Generation

void fg_caps(LsNgxParams* p, LsNgxCaps* out) {
    int init = 0;
    *out = {};
    NVSDK_NGX_Parameter_GetI(ngx(p), NVSDK_NGX_Parameter_FrameGeneration_Available, &out->available);
    NVSDK_NGX_Parameter_GetI(ngx(p), NVSDK_NGX_Parameter_FrameGeneration_NeedsUpdatedDriver, &out->needs_driver);
    NVSDK_NGX_Parameter_GetI(ngx(p), NVSDK_NGX_Parameter_FrameGeneration_FeatureInitResult, &init);
    NVSDK_NGX_Parameter_GetUI(ngx(p), NVSDK_NGX_Parameter_FrameGeneration_MinDriverVersionMajor, &out->driver_major);
    NVSDK_NGX_Parameter_GetUI(ngx(p), NVSDK_NGX_Parameter_FrameGeneration_MinDriverVersionMinor, &out->driver_minor);
    NVSDK_NGX_Parameter_GetUI(ngx(p), NVSDK_NGX_DLSSG_Parameter_MultiFrameCountMax, &out->most_frames);
    out->init = (uint32_t)init;
}
LsNgxResult fg_extensions(const LsNgxStart* s, uint32_t* count, VkExtensionProperties** extensions) {
    const NVSDK_NGX_FeatureCommonInfo info = common_info(s);
    NVSDK_NGX_FeatureDiscoveryInfo d{};
    d.SDKVersion = NVSDK_NGX_Version_API;
    d.FeatureID = NVSDK_NGX_Feature_FrameGeneration;
    d.Identifier.IdentifierType = NVSDK_NGX_Application_Identifier_Type_Project_Id;
    d.Identifier.v.ProjectDesc.ProjectId = s->project_id;
    d.Identifier.v.ProjectDesc.EngineType = NVSDK_NGX_ENGINE_TYPE_CUSTOM;
    d.Identifier.v.ProjectDesc.EngineVersion = s->engine_version;
    d.ApplicationDataPath = s->data_dir;
    d.FeatureInfo = &info;
    return NVSDK_NGX_VULKAN_GetFeatureDeviceExtensionRequirements(s->instance, s->physical, &d, count, extensions);
}
LsNgxResult fg_create(VkCommandBuffer cmd, LsNgxParams* p, const LsDlssgCreate* c, LsNgxFeature** f) {
    NVSDK_NGX_DLSSG_Create_Params cp{};
    cp.Width = c->width, cp.Height = c->height;
    cp.NativeBackbufferFormat = c->format;
    cp.RenderWidth = c->render_width, cp.RenderHeight = c->render_height;
    // (frame generation's own size keys, which NGX takes over the generic ones the helper sets: it warned about those)
    NVSDK_NGX_Parameter_SetUI(ngx(p), NVSDK_NGX_DLSSG_Parameter_Width, c->width);
    NVSDK_NGX_Parameter_SetUI(ngx(p), NVSDK_NGX_DLSSG_Parameter_Height, c->height);
    NVSDK_NGX_Parameter_SetUI(ngx(p), NVSDK_NGX_DLSSG_Parameter_InternalWidth, c->render_width);
    NVSDK_NGX_Parameter_SetUI(ngx(p), NVSDK_NGX_DLSSG_Parameter_InternalHeight, c->render_height);
    NVSDK_NGX_Parameter_SetUI(ngx(p), NVSDK_NGX_DLSSG_Parameter_DynamicResolution, 0u);
    NVSDK_NGX_Parameter_SetUI(ngx(p), NVSDK_NGX_DLSSG_Parameter_UserInterfaceRecompositionEnabled, c->ui_recomposition ? 1u : 0u);
    return NGX_VK_CREATE_DLSSG(cmd, 1, 1, ngx(f), ngx(p), &cp);
}
template <class T> void put(T& to, const T& from) { memcpy(&to, &from, sizeof to); }
LsNgxResult fg_evaluate(VkCommandBuffer cmd, LsNgxFeature* feature, LsNgxParams* p, const LsDlssgEvaluate* f) {
    NVSDK_NGX_DLSSG_Opt_Eval_Params o{};
    put(o.cameraViewToClip, f->view_to_clip), put(o.clipToCameraView, f->clip_to_view);
    put(o.clipToLensClip, f->clip_to_lens);
    put(o.clipToPrevClip, f->clip_to_prev), put(o.prevClipToClip, f->prev_to_clip);
    put(o.jitterOffset, f->jitter), put(o.mvecScale, f->motion_scale);
    o.cameraPinholeOffset[0] = o.cameraPinholeOffset[1] = 0.0f;
    put(o.cameraPos, f->position), put(o.cameraUp, f->up), put(o.cameraRight, f->right), put(o.cameraFwd, f->forward);
    o.cameraNear = f->near_z, o.cameraFar = f->far_z, o.cameraFOV = f->fov, o.cameraAspectRatio = f->aspect;
    o.colorBuffersHDR = f->hdr != 0;
    o.depthInverted = f->depth_reversed != 0;
    o.cameraMotionIncluded = true;   // (the chain's motion is the whole of it: camera and actors)
    o.reset = f->reset != 0;
    o.automodeOverrideReset = false;
    o.notRenderingGameFrames = false;
    o.orthoProjection = false;
    o.motionVectorsInvalidValue = f->motion_invalid;
    o.motionVectorsDilated = false;
    o.menuDetectionEnabled = false;
    o.multiFrameCount = f->count;
    o.multiFrameIndex = f->index;
    NVSDK_NGX_VK_DLSSG_Eval_Params ep{};
    ep.pBackbuffer = ngx(f->back), ep.pDepth = ngx(f->depth), ep.pMVecs = ngx(f->motion);
    ep.pHudless = ngx(f->hudless), ep.pUI = ngx(f->ui);
    ep.pOutputInterpFrame = ngx(f->output);
    ep.pOutputDisableInterpolation = ngx(f->do_not_show);
    NVSDK_NGX_Parameter_SetULL(ngx(p), NVSDK_NGX_DLSSG_Parameter_BackbufferFrameID, f->frame_id);
    return NGX_VK_EVALUATE_DLSSG(cmd, ngx(feature), ngx(p), &ep, &o);
}

const LsNgxApi kApi = {
    LS_NGX_ABI, sizeof(LsNgxApi),
    start, capabilities, new_params, free_params,
    set_int, set_uint, set_float, set_resource, get_int,
    image, buffer,
    create, evaluate, release,
    sr_caps, sr_sizes, sr_memory, sr_create, sr_evaluate,
    fg_caps, fg_extensions, fg_create, fg_evaluate,
};

}  // namespace

extern "C"
#ifdef _WIN32
    __declspec(dllexport)
#else
    __attribute__((visibility("default")))
#endif
    const LsNgxApi* longshot_dlss_api(uint32_t abi) {
    return abi == LS_NGX_ABI ? &kApi : nullptr;
}
