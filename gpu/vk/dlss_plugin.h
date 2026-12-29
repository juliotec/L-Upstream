// (longshot) The line between the renderer and its DLSS plugin (dlss_plugin/dlss_plugin.cpp): one C table of calls.
//
// NVIDIA's NGX SDK is not part of Longshot and nothing that holds it is ever shipped (CONTRIBUTING.md). So the renderer,
// which a release may carry built, has none of it: not its headers, not its library. The plugin has both. It is built on
// the player's own PC, once they accepted NVIDIA's licence, and stays there. It makes NGX's calls and nothing else: what is
// asked, when, and what is done with an answer is all vk_dlss.cpp's.
//
// Plain C types, fixed at LS_NGX_ABI: change anything here and raise it, so a renderer refuses a plugin of another build
// (dlss_loader.h). Results are NGX's own numbers, for the log; the few the renderer tells apart are named here, and the
// plugin checks each name against the SDK as it compiles.
#pragma once

#include <vulkan/vulkan.h>

#include <stddef.h>
#include <stdint.h>
#include <wchar.h>

#ifdef __cplusplus
extern "C" {
#endif

#define LS_NGX_ABI 1u
#define LS_NGX_ENTRY "longshot_dlss_api"   // (the plugin's one export: LsNgxEntry)
#ifdef _WIN32
#define LS_NGX_PLUGIN "longshot_dlss.dll"
#else
#define LS_NGX_PLUGIN "longshot_dlss.so"
#endif

typedef uint32_t LsNgxResult;
#define LS_NGX_OK 0x1u
#define LS_NGX_FAIL 0xBAD00000u
#define LS_NGX_NOT_SUPPORTED 0xBAD00001u
#define LS_NGX_NOT_FOUND 0xBAD00004u
#define LS_NGX_INVALID_PARAMETER 0xBAD00005u
#define LS_NGX_OUT_OF_DATE 0xBAD0000Cu
#define LS_NGX_OUT_OF_MEMORY 0xBAD0000Du

typedef struct LsNgxParams LsNgxParams;     // (NGX's parameter block)
typedef struct LsNgxFeature LsNgxFeature;   // (a feature's handle)

/// An image or a buffer as NGX takes it, filled by the plugin (image, buffer). Kept by the caller through the evaluation
/// that names it
typedef struct LsNgxResource { uint64_t held[12]; } LsNgxResource;

/// DLSS's quality modes, by NGX's numbers
typedef enum LsDlssMode {
    LS_DLSS_PERFORMANCE = 0, LS_DLSS_BALANCED = 1, LS_DLSS_QUALITY = 2, LS_DLSS_ULTRA_PERFORMANCE = 3, LS_DLSS_DLAA = 5
} LsDlssMode;
/// The presets the renderer names (upscaler_rows.h), by NGX's numbers
enum { LS_DLSS_PRESET_DEFAULT = 0, LS_DLSS_PRESET_E = 5, LS_DLSS_PRESET_K = 11, LS_DLSS_PRESET_L = 12, LS_DLSS_PRESET_M = 13 };

/// Where NGX starts. Every string and list is read during the call alone, but log, called from NGX's threads until the end
typedef struct LsNgxStart {
    const char* project_id;
    const char* engine_version;
    const wchar_t* data_dir;             // (NGX's own files)
    const wchar_t* const* runtime_dirs;  // (where it looks for its runtimes)
    uint32_t runtime_dir_count;
    VkInstance instance;
    VkPhysicalDevice physical;
    VkDevice device;                     // (null for fg_extensions: asked before it is made)
    PFN_vkGetInstanceProcAddr instance_proc;
    PFN_vkGetDeviceProcAddr device_proc;
    void (*log)(const char* message);
} LsNgxStart;

/// What NGX says of DLSS (sr_caps) or DLSS Frame Generation (fg_caps) on this device
typedef struct LsNgxCaps {
    int32_t available, needs_driver;
    uint32_t init;                       // (the feature's own start, an LsNgxResult)
    uint32_t driver_major, driver_minor; // (the least driver it wants)
    uint32_t most_frames;                // (fg_caps: the most frames made between two of the game's)
} LsNgxCaps;

/// The render sizes one mode takes for an output
typedef struct LsDlssSizes { uint32_t width, height, min_width, min_height, max_width, max_height; } LsDlssSizes;

typedef struct LsDlssCreate {
    uint32_t in_width, in_height, out_width, out_height;
    int32_t mode;                        // (LsDlssMode)
    uint32_t hdr;                        // (linear HDR colour, with DLSS's own exposure)
    uint32_t preset_quality, preset_other;   // (the hint for the quality mode, and for every other)
} LsDlssCreate;

typedef struct LsDlssEvaluate {
    const LsNgxResource *color, *depth, *motion, *output;
    const LsNgxResource* bias;           // (the mask of where to lean on this frame's colour, or null)
    float jitter[2];
    uint32_t render_width, render_height;
    uint32_t reset;
} LsDlssEvaluate;

typedef struct LsDlssgCreate {
    uint32_t width, height, render_width, render_height;
    VkFormat format;
    uint32_t ui_recomposition;
} LsDlssgCreate;

/// One made frame of a set. The matrices are NGX's way round: rows, a row vector times the matrix
typedef struct LsDlssgEvaluate {
    const LsNgxResource *back, *depth, *motion, *output;
    const LsNgxResource *hudless, *ui;   // (or null)
    const LsNgxResource* do_not_show;    // (a byte NGX writes: this set is better not shown; or null)
    uint64_t frame_id;
    uint32_t count, index;               // (frames in the set, this one's place from 1)
    float view_to_clip[4][4], clip_to_view[4][4], clip_to_lens[4][4], clip_to_prev[4][4], prev_to_clip[4][4];
    float jitter[2], motion_scale[2];
    float position[3], up[3], right[3], forward[3];
    float near_z, far_z, fov, aspect;
    float motion_invalid;                // (the motion that means none is known)
    uint32_t hdr, depth_reversed, reset;
} LsDlssgEvaluate;

/// The plugin's calls. params and feature are what its own calls gave
typedef struct LsNgxApi {
    uint32_t abi, size;                  // (LS_NGX_ABI, sizeof(LsNgxApi))

    LsNgxResult (*start)(const LsNgxStart* start);
    LsNgxResult (*capabilities)(LsNgxParams** params);
    LsNgxResult (*new_params)(LsNgxParams** params);
    void (*free_params)(LsNgxParams* params);
    void (*set_int)(LsNgxParams* params, const char* key, int32_t value);
    void (*set_uint)(LsNgxParams* params, const char* key, uint32_t value);
    void (*set_float)(LsNgxParams* params, const char* key, float value);
    void (*set_resource)(LsNgxParams* params, const char* key, LsNgxResource* value);
    LsNgxResult (*get_int)(LsNgxParams* params, const char* key, int32_t* value);

    void (*image)(LsNgxResource* out, VkImageView view, VkImage image, VkFormat format, uint32_t width, uint32_t height,
                  uint32_t write);
    void (*buffer)(LsNgxResource* out, VkBuffer buffer, uint32_t bytes, uint32_t write);

    // (any feature by its number: DLSS 5's)
    LsNgxResult (*create)(VkCommandBuffer cmd, uint32_t number, LsNgxParams* params, LsNgxFeature** feature);
    LsNgxResult (*evaluate)(VkCommandBuffer cmd, const LsNgxFeature* feature, const LsNgxParams* params);
    void (*release)(LsNgxFeature* feature);

    void (*sr_caps)(LsNgxParams* caps, LsNgxCaps* out);
    LsNgxResult (*sr_sizes)(LsNgxParams* caps, uint32_t out_width, uint32_t out_height, int32_t mode, LsDlssSizes* out);
    LsNgxResult (*sr_memory)(LsNgxParams* caps, uint64_t* bytes);
    LsNgxResult (*sr_create)(VkCommandBuffer cmd, LsNgxParams* params, const LsDlssCreate* create, LsNgxFeature** feature);
    LsNgxResult (*sr_evaluate)(VkCommandBuffer cmd, LsNgxFeature* feature, LsNgxParams* params, const LsDlssEvaluate* f);

    void (*fg_caps)(LsNgxParams* caps, LsNgxCaps* out);
    LsNgxResult (*fg_extensions)(const LsNgxStart* start, uint32_t* count, VkExtensionProperties** extensions);
    LsNgxResult (*fg_create)(VkCommandBuffer cmd, LsNgxParams* params, const LsDlssgCreate* create, LsNgxFeature** feature);
    LsNgxResult (*fg_evaluate)(VkCommandBuffer cmd, LsNgxFeature* feature, LsNgxParams* params, const LsDlssgEvaluate* f);
} LsNgxApi;

/// The plugin's export: its table, or null for a renderer of another LS_NGX_ABI
typedef const LsNgxApi* (*LsNgxEntry)(uint32_t abi);

#ifdef __cplusplus
}
#endif
