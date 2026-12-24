/* (longshot) The headset's recommended eye size, asked of the OpenXR runtime once, as the game's settings are first read
   (docs/dev/reference/headset.md#the-picture): with the VR Headset row on, the start makes it the run's Output resolution
   before the start's snapshot (game/crates/longshot-game/src/headset_size.rs, through game/crates/host-sys info.rs).
   The loader is looked for where the renderer looks (gpu/vk/vk_headset.cpp open_loader), then an instance with no
   extension, the headset (an HMD system) and its two views (PRIMARY_STEREO); the instance is destroyed. No session: nothing
   is shown in the headset, and the renderer's start makes its own instance later, as without this. No setting is read here:
   it runs inside the settings' first read. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#include "hos_paths.h"   /* (hos_game_path_a: the game folder) */
#else
#include <dlfcn.h>
#include <time.h>
#endif

#define XR_NO_PROTOTYPES   /* (each function asked of the loader) */
#include "../third_party/openxr/include/openxr/openxr.h"

void hos_log(const char *fmt, ...);
const char *hos_game_folder(void);   /* (host/game_host.c: the game folder, its separator at the end) */

static PFN_xrGetInstanceProcAddr open_loader(void) {
#ifdef _WIN32   /* (no system library there: the executable's folder, then the game folder, as the renderer looks; a DLL
                   of that name without the entry point is let go. Kept open: the renderer opens it again) */
    static const char name[] = "openxr_loader.dll";
    char path[HOS_PATH_CAP];
    const char *places[2] = {name, NULL};
    DWORD n = hos_game_path_a(path, HOS_PATH_CAP);
    while (n && n < HOS_PATH_CAP && path[n - 1] != '\\' && path[n - 1] != '/') n--;
    if (n && n + sizeof name <= HOS_PATH_CAP) {
        memcpy(path + n, name, sizeof name);
        places[1] = path;
    }
    for (int i = 0; i < 2 && places[i]; i++) {   /* (a path's own folder searched too for what the DLL needs) */
        HMODULE m = LoadLibraryExA(places[i], NULL, (i ? LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR : 0) | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        if (!m) continue;
        const PFN_xrGetInstanceProcAddr e = (PFN_xrGetInstanceProcAddr)(void *)GetProcAddress(m, "xrGetInstanceProcAddr");
        if (e) return e;
        FreeLibrary(m);
    }
    return NULL;
#else   /* (the system's loader, then the one every build puts in the game folder, as the renderer looks: headset_rules.h
           loader_places; a library of that name without the entry point is let go. Kept open: the renderer opens it again) */
    static const char name[] = "libopenxr_loader.so.1";
    char path[4096];
    const char *folder = hos_game_folder();
    const char *places[2] = {name, NULL};
    if (folder && folder[0] && strlen(folder) + sizeof name <= sizeof path) {
        memcpy(path, folder, strlen(folder));
        memcpy(path + strlen(folder), name, sizeof name);
        places[1] = path;
    }
    for (int i = 0; i < 2 && places[i]; i++) {
        void *m = dlopen(places[i], RTLD_NOW | RTLD_LOCAL);
        if (!m) continue;
        const PFN_xrGetInstanceProcAddr e = (PFN_xrGetInstanceProcAddr)dlsym(m, "xrGetInstanceProcAddr");
        if (e) return e;
        dlclose(m);
    }
    return NULL;
#endif
}

static uint64_t now_ms(void) {
#ifdef _WIN32
    return (uint64_t)GetTickCount64();
#else
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000u + (uint64_t)t.tv_nsec / 1000000u;
#endif
}

/* The views' size: each side the larger of the two eyes'. 1, or 0 with why (the instance destroyed by the caller) */
static int views_size(PFN_xrGetInstanceProcAddr proc, XrInstance instance, uint32_t *w, uint32_t *h, const char **why) {
    PFN_xrGetSystem get_system = NULL;
    PFN_xrEnumerateViewConfigurationViews views = NULL;
    if (XR_FAILED(proc(instance, "xrGetSystem", (PFN_xrVoidFunction *)&get_system)) || !get_system ||
        XR_FAILED(proc(instance, "xrEnumerateViewConfigurationViews", (PFN_xrVoidFunction *)&views)) || !views)
        return *why = "the OpenXR runtime lacks a function", 0;
    XrSystemGetInfo sg = {.type = XR_TYPE_SYSTEM_GET_INFO};
    sg.formFactor = XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY;
    XrSystemId system = XR_NULL_SYSTEM_ID;
    if (XR_FAILED(get_system(instance, &sg, &system))) return *why = "the OpenXR runtime has no headset now", 0;
    XrViewConfigurationView v[2];
    for (int i = 0; i < 2; i++) memset(&v[i], 0, sizeof v[i]), v[i].type = XR_TYPE_VIEW_CONFIGURATION_VIEW;
    uint32_t n = 0;
    if (XR_FAILED(views(instance, system, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO, 2, &n, v)) || n != 2)
        return *why = "the headset has no view for each eye", 0;
    *w = v[0].recommendedImageRectWidth > v[1].recommendedImageRectWidth ? v[0].recommendedImageRectWidth : v[1].recommendedImageRectWidth;
    *h = v[0].recommendedImageRectHeight > v[1].recommendedImageRectHeight ? v[0].recommendedImageRectHeight : v[1].recommendedImageRectHeight;
    return 1;
}

/* The headset's recommended eye size now (*w x *h, each side the larger of the two eyes'): 1, or 0 (both 0) when no loader,
   runtime or headset answers. Each call asks the runtime (the start calls it once), said in the log before and after */
int hos_headset_eye(uint32_t *w, uint32_t *h) {
    uint32_t ew = 0, eh = 0;
    int got = 0;
    const uint64_t began = now_ms();
    const char *why = NULL;
    hos_log("headset: asking the OpenXR runtime for its eye size (the VR Headset row is on)");
    const PFN_xrGetInstanceProcAddr proc = open_loader();
    PFN_xrCreateInstance create = NULL;
    PFN_xrDestroyInstance destroy = NULL;
    XrInstance instance = XR_NULL_HANDLE;
    if (!proc || XR_FAILED(proc(XR_NULL_HANDLE, "xrCreateInstance", (PFN_xrVoidFunction *)&create)) || !create)
        why = "no OpenXR loader";
    else {
        XrInstanceCreateInfo ci = {.type = XR_TYPE_INSTANCE_CREATE_INFO};
        memcpy(ci.applicationInfo.applicationName, "Longshot", sizeof "Longshot");
        memcpy(ci.applicationInfo.engineName, "Longshot", sizeof "Longshot");
        ci.applicationInfo.apiVersion = XR_MAKE_VERSION(1, 0, 0);
        if (XR_FAILED(create(&ci, &instance)))
#ifdef _WIN32
            why = "no OpenXR runtime is active, or it cannot be reached";
#else   /* (the renderer's words: the sandbox's rules are the run's own, docs/dev/reference/sandbox.md#a-headset) */
            why = "no OpenXR runtime is active, or the sandbox keeps it out";
#endif
        else if (XR_FAILED(proc(instance, "xrDestroyInstance", (PFN_xrVoidFunction *)&destroy)) || !destroy)
            why = "the OpenXR runtime lacks a function";   /* (the instance left: it cannot be destroyed, as in the renderer) */
        else {
            got = views_size(proc, instance, &ew, &eh, &why);
            destroy(instance);
        }
    }
    if (!got) ew = eh = 0;
    if (got)
        hos_log("headset: the eye size %ux%u (the larger of the two eyes', the runtime's recommended), asked in %llu ms", ew,
                eh, (unsigned long long)(now_ms() - began));
    else
        hos_log("headset: no eye size (%s), asked in %llu ms", why, (unsigned long long)(now_ms() - began));
    if (w) *w = ew;
    if (h) *h = eh;
    return got;
}
