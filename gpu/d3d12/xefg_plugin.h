// (longshot) The line between the Direct3D 12 back end and its XeSS Frame Generation plugin (xefg_plugin/xefg_plugin.cpp): one
// C table of calls, as dlss_plugin.h's for NVIDIA DLSS.
//
// Intel's XeSS Frame Generation headers carry Intel's proprietary notice: they are not part of Longshot and nothing made with
// them is ever shipped (CONTRIBUTING.md). So the back end, which a release carries built, has none of them. The plugin has
// them. It is built on the player's own PC, once they accepted Intel's licence, and stays there. It makes Intel's calls and
// nothing else: what is asked, when, and what is done with an answer is all d3d_xefg.cpp's.
//
// Plain types, fixed at LS_XEFG_ABI: change anything here and raise it, so a back end refuses a plugin of another build.
// Results are Intel's own numbers (below 0 an error, 0 done, above 0 a warning), for the log; result_name says one in words.
#pragma once

#include <d3d12.h>
#include <dxgi1_5.h>

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define LS_XEFG_ABI 1u
#define LS_XEFG_ENTRY "longshot_xefg_api"   // (the plugin's one export: LsXefgEntry)
#define LS_XEFG_PLUGIN "longshot_xefg.dll"

typedef int32_t LsXefgResult;
typedef struct LsXefgContext LsXefgContext;   // (Intel's handle)

/// What load found in Intel's library
enum {
    LS_XEFG_FOUND = 1,       // (all that frame generation needs; without it, no other call may be made)
    LS_XEFG_COUNT = 2,       // (set_count: how many frames, changed in the game)
    LS_XEFG_COMPOSE = 4      // (set_compose: the HUD kept still)
};

/// A frame's picture given to the frame generation
typedef enum LsXefgInput { LS_XEFG_DEPTH = 0, LS_XEFG_MOTION = 1, LS_XEFG_HUDLESS = 2 } LsXefgInput;

/// The frame's camera: both matrices in Intel's row-vector order
typedef struct LsXefgCamera {
    float view[16], projection[16];
    float jitter[2];         // (render pixels, x right and y down)
    uint32_t reset;          // (a new history)
} LsXefgCamera;

/// What the last present did
typedef struct LsXefgStatus {
    uint32_t presented;      // (frames shown, the game's one of them)
    uint32_t making;         // (the frame generation was on)
    LsXefgResult result;     // (the frame generation's own)
} LsXefgStatus;

/// The plugin's calls
typedef struct LsXefgApi {
    uint32_t abi, size;      // (LS_XEFG_ABI, sizeof(LsXefgApi))

    /// Intel's libxess_fg.dll, loaded by the caller and kept so: LS_XEFG_* of what it has
    uint32_t (*load)(void* library);
    const char* (*result_name)(LsXefgResult result);
    LsXefgResult (*version)(uint32_t out[3]);
    LsXefgResult (*create)(ID3D12Device* device, LsXefgContext** out);
    /// Intel's warnings and errors, from any thread until destroy
    void (*set_log)(LsXefgContext* c, void (*log)(const char* message, uint32_t error));
    LsXefgResult (*set_latency)(LsXefgContext* c, void* xell);
    /// The most frames made between two of the game's on this GPU
    LsXefgResult (*most)(LsXefgContext* c, uint32_t* out);
    /// Its pipelines compiled in the background
    LsXefgResult (*build)(LsXefgContext* c);
    LsXefgResult (*init)(LsXefgContext* c, HWND window, const DXGI_SWAP_CHAIN_DESC1* desc, ID3D12CommandQueue* queue,
                         IDXGIFactory2* factory, uint32_t frames);
    LsXefgResult (*swapchain)(LsXefgContext* c, const IID* iid, void** out);
    LsXefgResult (*input)(LsXefgContext* c, uint32_t frame, LsXefgInput what, ID3D12Resource* picture,
                          D3D12_RESOURCE_STATES state, uint32_t width, uint32_t height);
    LsXefgResult (*camera)(LsXefgContext* c, uint32_t frame, const LsXefgCamera* camera);
    LsXefgResult (*set_enabled)(LsXefgContext* c, uint32_t on);
    LsXefgResult (*set_count)(LsXefgContext* c, uint32_t frames);
    LsXefgResult (*set_compose)(LsXefgContext* c, uint32_t on);
    LsXefgResult (*set_present)(LsXefgContext* c, uint32_t frame);
    LsXefgResult (*status)(LsXefgContext* c, LsXefgStatus* out);
    LsXefgResult (*destroy)(LsXefgContext* c);
} LsXefgApi;

/// The plugin's export: its table, or null for a back end of another LS_XEFG_ABI
typedef const LsXefgApi* (*LsXefgEntry)(uint32_t abi);

#ifdef __cplusplus
}
#endif
