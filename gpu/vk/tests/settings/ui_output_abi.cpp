// A renderer and a game side whose UI output differs in size are refused at lsvk_init, before any UI call.
//
// ui_present (LsVkHost, vk_api.h) takes the renderer's LsUiInput and fills its LsUiOutput (ui_draw.h) before the
// renderer reads the frame's LS_UI_VERSION. LsUiOutput grew from 104 to 112 bytes with its `moves` (LS_UI_VERSION 20): a
// renderer of the build before beside a newer game would hand game_ui_present a 104-byte output on its stack, and the
// game side would write 112. Only the load's version check stands between them, so the change came with a note in vk_api.h (the version is a hash
// of that header's tree, which ui_draw.h is not in). vk_main.cpp's init_body (up to its load_global) and host/rx_backend.c's load_vulkan are cut out and run: a host or a
// renderer of another version is refused, one of its own version is taken.
#include "check.h"
#include "ui_draw.h"
#include "vk_api.h"
#include <cstdio>
#include <cstring>
#include <new>
static constexpr unsigned OLD_PEER = LSVK_API_VERSION + 1;   // (any other version: the version is a hash, 0 here without the builder; a peer of the build before differs)
static_assert(sizeof(LsUiOutput) == 112,
              "LsUiOutput changed size: say so in a comment in vk_api.h (ui_draw.h is no header it includes, so the version hash misses it)");
static int seen = -1;   // (what load_global found: 1 reached)
namespace lsvk {
const LsVkHost* host;
static LsVkHost host_storage;
namespace i18n { const char* (*played_language)(void); }
namespace cxx_escape {
struct Hooks { void (*log)(const char*); void (*out_of_memory)(const char*); void (*fatal)(const char*); };
Hooks g_hooks;
}
void new_refused() {}
void fatal_end(const char*) {}
void logf(const char*, ...) {}
int apply_settings_snapshot(const LsSettings*, const LsSettings*) { return 1; }
}
static bool load_global() { return seen = 1, true; }
static const char* hos_load_error() { return ""; }
typedef unsigned long DWORD;
typedef void* HMODULE;
typedef void* PVOID;
#define MAX_PATH 260
static DWORD GetModuleFileNameA(void*, char* to, DWORD) {
    static const char exe[] = "/game/longshot";   // (load_vulkan asks for it off Windows alone: load_beside is Windows')
    std::memcpy(to, exe, sizeof exe);
    return sizeof exe - 1;
}
static int library;
static HMODULE LoadLibraryA(const char*) { return &library; }
[[maybe_unused]] static HMODULE load_beside(const char*, char* said, size_t) { return *said = 0, &library; }   // (Windows')
static DWORD GetLastError(void) { return 0; }
static void hos_log(const char*, ...) {}
static void hos_start_mark(const char*) {}
static void* InterlockedExchangePointer(PVOID* at, void* v) { void* was = *at; *at = v; return was; }
static LsVkRenderer peer;   // (what the library's lsvk_init answers)
static const LsVkRenderer* peer_init(const LsVkHost*) { return &peer; }
static void* GetProcAddress(HMODULE, const char* name) {
    return std::strcmp(name, "lsvk_init") ? nullptr : reinterpret_cast<void*>(peer_init);
}
static HMODULE vk_module;
static void* texture_decoder;
static void *headset_pad_fn, *headset_rumble_fn, *gpu_writers_fn, *headset_head_fn, *headset_drawn_fn;
static LsVkHost vk_host;
#include "cut/load_vulkan.inc"
#include "cut/init_body_version.inc"

    return nullptr;
}

TEST_CASE("a renderer or a host whose LsUiOutput is 104 bytes (another version) is refused at the load") {
    (void)vk_module, (void)GetLastError;
    LsVkHost h{};
    h.version = OLD_PEER;
    init_body(&h);
    CHECK_MESSAGE((seen == -1 && !lsvk::host), "the renderer took a host of another version");
    h.version = LSVK_API_VERSION;
    init_body(&h);
    CHECK_MESSAGE(seen != -1, "a host of the renderer's own version was refused: the cut stops too early");
    peer.version = OLD_PEER;
    CHECK_MESSAGE(!load_vulkan("longshot_vk.dll"), "the host took a renderer of another version");
    peer.version = LSVK_API_VERSION;
    CHECK_MESSAGE(load_vulkan("longshot_vk.dll") == &peer, "the host refused a renderer of its own version");
}
