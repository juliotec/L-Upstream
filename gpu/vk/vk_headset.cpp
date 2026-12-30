// (longshot) The headset (vk_headset.h, docs/dev/reference/headset.md): the OpenXR loader and the runtime's session on the
// renderer's device, and the thread that runs it. The game's picture is shown on a screen set in the room: the newest one the GPU
// has done (vk_headset_picture.cpp) copied into the screen's swapchain when it is another than the one there, and a frame ended
// each time the runtime asks for one, whatever the game's own rate. While the Insert menu is open its panel is shown over that
// (vk_headset_panel.cpp: the menu's own picture), with the controller's laser on it.
//
// The loader (Khronos' openxr_loader, third_party/openxr) is opened at run time, and only when the Headset row is on: the
// system's or the one beside the game (headset_rules.h loader_places), so a run without the headset loads none.
// The session is on a queue of its own in the replay's family (dev.headset_queue): the runtime may use it inside the calls held()
// makes (XR_KHR_vulkan_enable), each under that queue's own lock, so a runtime that waits in one (an out-of-process runtime's
// frame calls may wait for its server, and the server for the session's GPU work) holds the headset's screen alone, never the
// replay's submits. Where the family has no queue to spare, the session is on the replay's queue under dev.present_mu, as the replay's
// submits are (vk_headset_picture.h queue_hold).
#include "vk_headset.h"
#include "settings/settings.h"   // (settings_start: the Headset row as the run started)

#include <algorithm>
#include <chrono>
#include <cstdlib>
#include <cstring>
#include <future>
#include <mutex>
#include <string>
#include <thread>
#ifndef _WIN32
#include <dlfcn.h>
#endif

#include "headset_panel_move.h"
#include "headset_rules.h"
#include "longshot_env.h"
#include "unseen_rows.h"
#include "vk_headset_controls.h"
#include "vk_headset_panel.h"
#include "vk_headset_picture.h"
#include "vk_internal.h"
#include "vk_paths.h"

#define XR_NO_PROTOTYPES   // (each function is asked of the runtime: XR_CALLS)
#define XR_USE_GRAPHICS_API_VULKAN
#include "thread_stack.h"   // (macOS: a thread with the renderer's stack, not the 512 KiB default)
#include "../../third_party/openxr/include/openxr/openxr_platform.h"

namespace lsvk {

VkFormat unorm_of(VkFormat f);   // (vk_main.cpp)

namespace headset {

std::atomic<bool> on_flag{false};

namespace {
namespace rules = headset_rules;

// (the row is on and the runtime answered: from instance_extensions until a step of the start fails or the headset is over)
std::atomic<bool> wanted{false};

// (start and close, one at a time: the renderer's start and the game's close are on threads of their own, and a window can
// close while the start makes the session. Once close is asked no thread is started; the thread is there once it is made)
std::mutex life;
bool close_asked = false;   // (under life)
// (under life; never destroyed, as the State: an exit that skips the close, which Windows ends with the renderer's static
// destructors, would find it joinable, and a joinable std::thread's destructor calls std::terminate)
thread_stack::thread& worker = *new thread_stack::thread;

#define XR_CALLS(X)                                                                                                         \
    X(xrDestroyInstance) X(xrGetInstanceProperties) X(xrGetSystem) X(xrGetSystemProperties) X(xrPollEvent)                  \
    X(xrGetVulkanInstanceExtensionsKHR) X(xrGetVulkanDeviceExtensionsKHR) X(xrGetVulkanGraphicsDeviceKHR)                   \
    X(xrGetVulkanGraphicsRequirementsKHR) X(xrGetViewConfigurationProperties) X(xrEnumerateViewConfigurationViews)          \
    X(xrEnumerateEnvironmentBlendModes) X(xrCreateSession) X(xrDestroySession) X(xrBeginSession) X(xrEndSession)            \
    X(xrRequestExitSession) X(xrCreateReferenceSpace) X(xrLocateSpace) X(xrLocateViews) X(xrEnumerateSwapchainFormats)      \
    X(xrCreateSwapchain) X(xrDestroySwapchain) X(xrEnumerateSwapchainImages) X(xrAcquireSwapchainImage)                     \
    X(xrWaitSwapchainImage) X(xrReleaseSwapchainImage) X(xrWaitFrame) X(xrBeginFrame) X(xrEndFrame)
#define XR_POINTER(f) PFN_##f f = nullptr;
XR_CALLS(XR_POINTER)
#undef XR_POINTER

constexpr XrViewConfigurationType kViews = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO;
constexpr auto kEndWait = std::chrono::seconds(1);     // (how long the runtime has to stop a session the game's close ended)
constexpr auto kCloseWait = std::chrono::seconds(2);   // (how long the game's close waits for the headset's thread)

struct Screen {
    XrSwapchain chain = XR_NULL_HANDLE;
    uint32_t w = 0, h = 0, layers = 1;   // (2: one for each eye)
    std::vector<VkImage> images;
};

/// The head as located for one of the game's pictures, by its number
struct HeadPose {
    uint64_t n = 0;
    rules::Pose head;          // (in the room, LOCAL)
    XrTime at = 0;             // (the time it was located for)
    float eye_x[2] = {0, 0};   // (each eye's place sideways from it, metres: where a picture for each eye is drawn from)
};

struct State {
    XrInstance instance = XR_NULL_HANDLE;
    XrSystemId system = XR_NULL_SYSTEM_ID;
    XrSession session = XR_NULL_HANDLE;
    XrSpace room = XR_NULL_HANDLE, head = XR_NULL_HANDLE;
    XrEnvironmentBlendMode blend = XR_ENVIRONMENT_BLEND_MODE_OPAQUE;
    PFN_xrGetInstanceProcAddr proc = nullptr;   // (the runtime's: the controllers ask it for their own calls)
    VkFormat format = VK_FORMAT_UNDEFINED;
    std::vector<std::string> instance_exts, device_exts;   // (kept: the renderer's lists hold their pointers)
    std::promise<void> ended;
    std::atomic<bool> closing{false};
    // the headset thread's
    bool running = false, over = false, said_eyes = false;   // (running: the session is begun; over: the thread ends)
    bool in_flight = false;      // (a copy submitted that its fence has not been seen to finish)
    VkCommandPool pool = VK_NULL_HANDLE;
    VkCommandBuffer cmd = VK_NULL_HANDLE;
    VkFence fence = VK_NULL_HANDLE;
    Screen screen;
    uint64_t shown = 0;          // (the picture in the screen's swapchain: Picture::value)
    bool placing = true;         // (the screen is set in front of the head at the next frame shown)
    XrTime place_at = 0;         // (and again from then on: the runtime's recenter; 0 none)
    XrTime aims_jump_at = 0;     // (the same recenter, for the controllers: their poses jump from then on; 0 none)
    rules::Pose place{{}, {0, 0, -rules::kScreenMetres}};
    // The Insert menu's panel (docs/dev/reference/headset.md#the-menus-panel)
    Screen panel;                // (its picture's swapchain, made as it is first shown)
    Screen light;                // (the laser's: its dot and its strip, painted once)
    uint64_t panel_opening = 0;  // (the opening of the menu it is up for, panel::opening; 0 not up)
    uint64_t panel_drawn = 0;    // (the opening whose picture is in its swapchain)
    uint64_t panel_shown = 0;    // (that picture: Picture::value)
    bool panel_placing = false;  // (set before the head at the next frame shown)
    headset_panel::Panel panel_at;
    headset_panel::Stand panel_stand;   // (where from the head)
    // Third person (the headset's thread's): the eyes as located for the frame, their boxes, the picture in the swapchain's
    // pose, whether the frame before projected, and what the 10 s line says
    bool fov_fixed = false;      // (the runtime's FOV is not mutable: every view at exactly the located FOV)
    bool fixed_turned = false;   // (and an eye is turned: no rectangle cuts it: Third person on the screen this run)
    rules::Fov eye_fov[2];
    rules::Quat eye_turn[2];
    rules::Vec3 eye_place[2];    // (each eye's place from the head, metres)
    bool eyes_known = false;
    Stamp shown_head;            // (the picture in the screen's swapchain: its stamp, and the pose it names, found once as it
    HeadPose shown_pose;         // came, so it keeps it while it is shown however long the game stalls)
    bool shown_posed = false;
    uint32_t shown_eyes = 1;     // (its Picture::eyes)
    bool projecting = false;
    uint64_t first_shown = 0;    // (the newest pose a picture of it was shown for: the lead learns from each new one)
    int64_t lead = 0;            // (how far ahead of a frame's display the pose is located, ns)
    struct {
        int frames = 0, past = 0, flat = 0;
        double after_ms = 0, turned = 0, turned_most = 0;
        std::chrono::steady_clock::time_point at{};
    } said;
};
State& st() {
    static State& s = *new State;   // (never destroyed: the thread may outlive a close that gave up)
    return s;
}

/// A runtime call that may use the session's queue, named: one that took kSlowCallMs or more is said (the call, its time), at most
/// once a second (the rest counted in the next line), once the queue's lock is let go
constexpr int64_t kSlowCallMs = 100;
void slow_call(const char* name, int64_t ns) {
    static std::chrono::steady_clock::time_point said_at{};
    static int unsaid = 0;
    const auto now = std::chrono::steady_clock::now();
    if (said_at != std::chrono::steady_clock::time_point{} && now - said_at < std::chrono::seconds(1)) return (void)unsaid++;
    said_at = now;
    logf("vk: headset: the OpenXR runtime's %s took %.0f ms, on %s (%d more over %lld ms since the last line)", name, ns / 1e6,
         dev.headset_queue ? "the session's own queue" : "the replay's queue, under its lock", unsaid, (long long)kSlowCallMs);
    unsaid = 0;
}
template <class F, class... A>
XrResult held(const char* name, F call, A... args) {
    XrResult r;
    int64_t ns;
    {
        const auto queue = queue_hold();
        const QueueCall named(name);
        r = call(args...);
        ns = named.ns();
    }
    if (ns >= kSlowCallMs * 1000000) slow_call(name, ns);
    return r;
}
#define HELD(call, ...) held(#call, call, __VA_ARGS__)

/// Whether a call of the headset's thread succeeded; one that did not ends the headset for this run
bool ok(XrResult r, const char* call) {
    if (XR_SUCCEEDED(r)) return true;
    logf_at(log_warn, "vk: headset: %s failed (%d): the game goes on in its window, a restart brings the headset back", call, (int)r);
    return st().over = true, false;
}
bool ok(VkResult r, const char* call) {
    if (r == VK_SUCCESS) return true;
    logf_at(log_warn, "vk: headset: %s failed (%d): the game goes on in its window", call, (int)r);
    return st().over = true, false;
}

void let_go() {
    State& s = st();
    if (s.session) HELD(xrDestroySession, s.session);
    if (s.instance) xrDestroyInstance(s.instance);
    s.session = XR_NULL_HANDLE, s.instance = XR_NULL_HANDLE;
    wanted = false;
}
/// The start gives up: the headset is off for this run
bool give_up(const char* why, int result = 0) {
    logf_at(log_warn, "vk: headset: %s (%d): off this run", why, result);
    return let_go(), false;
}

/// The runtime could not be reached: the sandbox's part said (a confined game starts no process, so a runtime whose
/// client starts its own service, as SteamVR's starts vrstartup, does not start from the game; docs/dev/reference/sandbox.md)
void say_no_process() {
    logf_at(log_warn, "vk: headset: with the sandbox on the game starts no process: a runtime that starts its own service "
                      "from the game (SteamVR) does not start; start it before the game");
}

// ---- the start ----

/// The Headset row as the run started (the game's snapshot), before the menu is loaded.
bool asked() {
    if (env_on("LONGSHOT_PREPARE_ONLY")) return false;   // (the Builder's shader preparation: no game)
    return settings_start().headset != 0;
}

PFN_xrGetInstanceProcAddr open_loader() {
#ifdef _WIN32
    constexpr bool windows = true;
#else
    constexpr bool windows = false;
#endif
    const std::vector<std::string> places = rules::loader_places(game_folder_path(), windows);
    std::string file;   // (the file the entry point came from, for the log)
#ifdef _WIN32   // (a path's own folder searched for what it needs, as Intel's XeSS library)
    const auto proc = rules::first_loader<PFN_xrGetInstanceProcAddr>(
        places,
        [](const std::string& at) {
            return LoadLibraryExA(at.c_str(), nullptr,
                                  rules::by_name(at) ? LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
                                                     : LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        },
        [&file](HMODULE m) {
            const auto e = (PFN_xrGetInstanceProcAddr)(void*)GetProcAddress(m, "xrGetInstanceProcAddr");
            if (e) {
                file.assign(kPathCap, '\0');
                const DWORD n = GetModuleFileNameA(m, file.data(), kPathCap);
                file.resize(n < kPathCap ? n : 0);
            }
            return e;
        },
        [](HMODULE m) { FreeLibrary(m); });
#else
    const auto proc = rules::first_loader<PFN_xrGetInstanceProcAddr>(
        places, [](const std::string& at) { return dlopen(at.c_str(), RTLD_NOW | RTLD_LOCAL); },
        [&file](void* m) {
            const auto e = (PFN_xrGetInstanceProcAddr)dlsym(m, "xrGetInstanceProcAddr");
            Dl_info di{};
            if (e && dladdr((void*)e, &di) && di.dli_fname) file = di.dli_fname;
            return e;
        },
        [](void* m) { dlclose(m); });
#endif
    if (proc) logf("vk: headset: the OpenXR loader %s", file.empty() ? "(its file not told)" : file.c_str());
    return proc;
}

/// The runtime and its headset
bool connect() {
    State& s = st();
    const PFN_xrGetInstanceProcAddr proc = open_loader();
    PFN_xrCreateInstance create = nullptr;
    if (!proc || XR_FAILED(proc(XR_NULL_HANDLE, "xrCreateInstance", (PFN_xrVoidFunction*)&create)) || !create)
#ifdef _WIN32
        return give_up("the OpenXR loader (openxr_loader.dll) is not beside the game, or cannot be opened");
#else
        return give_up("the OpenXR loader (libopenxr_loader.so.1) is neither installed nor in the game folder, or cannot be opened");
#endif
    std::vector<const char*> exts{XR_KHR_VULKAN_ENABLE_EXTENSION_NAME};
    controls::instance_extensions(proc, exts);   // (the controllers' profiles that come from an extension)
    XrInstanceCreateInfo ci{XR_TYPE_INSTANCE_CREATE_INFO};
    std::strcpy(ci.applicationInfo.applicationName, "Longshot");
    std::strcpy(ci.applicationInfo.engineName, "Longshot");
    ci.applicationInfo.apiVersion = XR_MAKE_VERSION(1, 0, 0);
    ci.enabledExtensionCount = (uint32_t)exts.size();
    ci.enabledExtensionNames = exts.data();
    XrResult made = create(&ci, &s.instance);
    if (made == XR_ERROR_EXTENSION_NOT_PRESENT && exts.size() > 1) {   // (a runtime that lists a controller's extension and refuses it: without them)
        logf_at(log_warn, "vk: headset: the runtime refused its controllers' extensions (%d): those controllers fall to its others", (int)made);
        controls::no_extensions();
        ci.enabledExtensionCount = 1;
        made = create(&ci, &s.instance);
    }
    if (const XrResult r = made; XR_FAILED(r)) {
        s.instance = XR_NULL_HANDLE;
        say_no_process();
#ifdef _WIN32
        return give_up("no OpenXR runtime is active, or it cannot be reached", (int)r);
#else
        return give_up("no OpenXR runtime is active, or the sandbox keeps it out (docs/dev/reference/headset.md)", (int)r);
#endif
    }
    bool all = true;
#define XR_LOAD(f) all = XR_SUCCEEDED(proc(s.instance, #f, (PFN_xrVoidFunction*)&f)) && f && all;
    XR_CALLS(XR_LOAD)
#undef XR_LOAD
    if (!all) {
        if (!xrDestroyInstance) s.instance = XR_NULL_HANDLE;
        return give_up("the OpenXR runtime lacks a function");
    }
    s.proc = proc;
    XrSystemGetInfo sg{XR_TYPE_SYSTEM_GET_INFO};
    sg.formFactor = XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY;
    if (const XrResult r = xrGetSystem(s.instance, &sg, &s.system); XR_FAILED(r))
        return say_no_process(), give_up("the OpenXR runtime has no headset", (int)r);
    XrInstanceProperties ip{XR_TYPE_INSTANCE_PROPERTIES};
    xrGetInstanceProperties(s.instance, &ip);
    logf("vk: headset: OpenXR runtime %s %u.%u.%u", ip.runtimeName, (unsigned)XR_VERSION_MAJOR(ip.runtimeVersion),
         (unsigned)XR_VERSION_MINOR(ip.runtimeVersion), (unsigned)XR_VERSION_PATCH(ip.runtimeVersion));
    XrGraphicsRequirementsVulkanKHR req{XR_TYPE_GRAPHICS_REQUIREMENTS_VULKAN_KHR};
    const XrResult r = xrGetVulkanGraphicsRequirementsKHR(s.instance, s.system, &req);   // (it must be asked before the session)
    if (XR_FAILED(r) || req.minApiVersionSupported > XR_MAKE_VERSION(1, 3, 0)) return give_up("the OpenXR runtime takes no Vulkan 1.3", (int)r);
    return true;
}

/// The names the runtime asks for (a call of the two-call kind), added to want; have lacks one of them: false, the headset off
template <class F>
bool add_names(F ask, std::vector<std::string>& kept, std::vector<const char*>& want, const std::vector<VkExtensionProperties>& have) {
    State& s = st();
    uint32_t n = 0;
    ask(s.instance, s.system, 0, &n, nullptr);
    std::string list(n, '\0');
    if (const XrResult r = ask(s.instance, s.system, n, &n, list.data()); XR_FAILED(r)) return give_up("the runtime's extensions cannot be asked", (int)r);
    kept = rules::words(list);
    const auto is = [](const std::string& e) { return [&e](const char* x) { return e == x; }; };
    for (const std::string& e : kept)
        if (std::none_of(have.begin(), have.end(), [&](const VkExtensionProperties& p) { return is(e)(p.extensionName); }))
            return give_up(("the runtime asks for " + e + ", which this PC's Vulkan has not").c_str());
    for (const std::string& e : kept)
        if (std::none_of(want.begin(), want.end(), is(e))) want.push_back(e.c_str());
    return true;
}

/// The session, its spaces and the copies' format and size
bool make_session() {
    State& s = st();
    XrGraphicsBindingVulkanKHR gb{XR_TYPE_GRAPHICS_BINDING_VULKAN_KHR};
    gb.instance = dev.instance;
    gb.physicalDevice = dev.physical;
    gb.device = dev.device;
    gb.queueFamilyIndex = dev.queue_family;
    gb.queueIndex = session_queue_index();
    XrSessionCreateInfo ci{XR_TYPE_SESSION_CREATE_INFO};
    ci.next = &gb;
    ci.systemId = s.system;
    if (const XrResult r = HELD(xrCreateSession, s.instance, (const XrSessionCreateInfo*)&ci, &s.session); XR_FAILED(r))
        return s.session = XR_NULL_HANDLE, give_up("no session", (int)r);
    XrReferenceSpaceCreateInfo rs{XR_TYPE_REFERENCE_SPACE_CREATE_INFO};
    rs.poseInReferenceSpace.orientation.w = 1;
    rs.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_LOCAL;
    XrResult r = xrCreateReferenceSpace(s.session, &rs, &s.room);
    rs.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_VIEW;
    if (XR_SUCCEEDED(r)) r = xrCreateReferenceSpace(s.session, &rs, &s.head);
    if (XR_FAILED(r)) return give_up("no reference spaces", (int)r);
    controls::make(s.proc, s.instance, s.session);   // (without them the headset goes on)

    uint32_t n = 0;
    xrEnumerateSwapchainFormats(s.session, 0, &n, nullptr);
    std::vector<int64_t> formats(n);
    xrEnumerateSwapchainFormats(s.session, n, &n, formats.data());
    // (sRGB: the game's picture holds display-encoded values, copied bit for bit; the runtime is told so by the format. A runtime
    // with UNORM alone may show it too bright)
    s.format = (VkFormat)rules::pick<int64_t>({VK_FORMAT_R8G8B8A8_SRGB, VK_FORMAT_B8G8R8A8_SRGB, VK_FORMAT_R8G8B8A8_UNORM,
                                               VK_FORMAT_B8G8R8A8_UNORM}, formats, VK_FORMAT_UNDEFINED);
    if (s.format == VK_FORMAT_UNDEFINED) return give_up("the runtime offers no RGBA8 swapchain");
    XrViewConfigurationView views[2] = {{XR_TYPE_VIEW_CONFIGURATION_VIEW}, {XR_TYPE_VIEW_CONFIGURATION_VIEW}};
    r = xrEnumerateViewConfigurationViews(s.instance, s.system, kViews, 2, &n, views);
    if (XR_FAILED(r) || n != 2) return give_up("no view for each eye", (int)r);
    XrEnvironmentBlendMode modes[8];
    if (XR_SUCCEEDED(xrEnumerateEnvironmentBlendModes(s.instance, s.system, kViews, 8, &n, modes)) && n)
        s.blend = rules::pick<XrEnvironmentBlendMode>({XR_ENVIRONMENT_BLEND_MODE_OPAQUE}, {modes, modes + n}, modes[0]);
    XrViewConfigurationProperties vp{XR_TYPE_VIEW_CONFIGURATION_PROPERTIES};
    xrGetViewConfigurationProperties(s.instance, s.system, kViews, &vp);
    s.fov_fixed = !vp.fovMutable;   // (Third person: each eye's view at exactly its located FOV)
    XrSystemProperties sp{XR_TYPE_SYSTEM_PROPERTIES};
    if (XR_FAILED(xrGetSystemProperties(s.instance, s.system, &sp))) return give_up("no system properties");
    // (the screen is narrower than an eye's view, so a picture as wide as the eye's recommended one is finer than the display)
    const uint32_t wide = std::max(views[0].recommendedImageRectWidth, views[1].recommendedImageRectWidth);
    picture_setup(unorm_of(s.format), std::min(wide, sp.graphicsProperties.maxSwapchainImageWidth),
                  sp.graphicsProperties.maxSwapchainImageHeight);
    logf("vk: headset: %s: %ux%u an eye, FOV %s, swapchain format %d of %zu, %s", sp.systemName,
         views[0].recommendedImageRectWidth, views[0].recommendedImageRectHeight, vp.fovMutable ? "mutable" : "fixed", (int)s.format,
         formats.size(), dev.headset_queue ? "on a queue of its own" : "on the replay's queue");
    return true;
}

// ---- Third person: the head's pose for the game's camera, numbered (docs/dev/reference/headset.md#third-person) ----

constexpr int kPoses = 64;                       // (the poses kept: a picture's pose is found here by its number)

/// What the game's threads and the headset's share: a leaf lock, never held across an OpenXR call
struct Third {
    std::mutex mu;
    HeadPose poses[kPoses];   // (pose n at n % kPoses)
    uint64_t newest = 0;
    rules::Lens lens;         // (both eyes' lens with the margin: the game's camera is drawn with it)
    rules::Tangents eyes[2];  // (each eye's box it was made from)
    bool driving = false;     // (the View is Third person, the session running, a pose located: lsvk_headset_head answers)
    Stamp drawn;              // (the newest fill's: lsvk_headset_drawn)
    float left_out = 0;       // (what its frame's draws leave out: left_out_of)
    float posed_p11 = 0;      // (the P11 of the newest fill with a pose: the next one's, for the game's HUD)
    int64_t drawn_at = 0;     // (its time, ns: now_ns)
    // (for the 10 s line: whether each present took the fill of its own frame. taken: the pose the last present took;
    // repeats: presents that took a pose a present before had; skips: fills of a pose no present took before the next)
    uint64_t taken = 0;
    int repeats = 0, skips = 0;
};
Third& third() {
    static Third& t = *new Third;   // (never destroyed: a game thread may ask at exit)
    return t;
}
int64_t now_ns() {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
}
rules::Quat quat(const XrQuaternionf& q) { return {q.x, q.y, q.z, q.w}; }
rules::Vec3 vec(const XrVector3f& v) { return {v.x, v.y, v.z}; }
XrQuaternionf xr(const rules::Quat& q) { return {q.x, q.y, q.z, q.w}; }
XrFovf xr(const rules::Fov& f) { return {f.left, f.right, f.up, f.down}; }

/// Is the View Third person now (the row, read live)
bool third_asked() { return settings_now().headset_view == 1; }

/// The game's camera has no head this frame: the View is Screen in the room, the session not running, or no eyes
void third_off() {
    Third& t = third();
    std::lock_guard lk(t.mu);
    t.driving = false;
}

/// Each eye as located at time, in the head's space: its FOV, turn and place; false when the runtime has none
bool locate_eyes(XrTime time) {
    State& s = st();
    XrViewLocateInfo li{XR_TYPE_VIEW_LOCATE_INFO};
    li.viewConfigurationType = kViews;
    li.displayTime = time;
    li.space = s.head;
    XrViewState vs{XR_TYPE_VIEW_STATE};
    XrView v[2] = {{XR_TYPE_VIEW}, {XR_TYPE_VIEW}};
    uint32_t n = 0;
    if (XR_FAILED(xrLocateViews(s.session, &li, &vs, 2, &n, v)) || n != 2 || !(vs.viewStateFlags & XR_VIEW_STATE_ORIENTATION_VALID_BIT))
        return s.eyes_known;   // (the ones before, if any: the eyes do not move in the head)
    for (int e = 0; e < 2; e++) {
        s.eye_fov[e] = {v[e].fov.angleLeft, v[e].fov.angleRight, v[e].fov.angleUp, v[e].fov.angleDown};
        s.eye_turn[e] = quat(v[e].pose.orientation);
        s.eye_place[e] = vs.viewStateFlags & XR_VIEW_STATE_POSITION_VALID_BIT ? vec(v[e].pose.position) : rules::Vec3{};
    }
    return s.eyes_known = true;
}

/// The head for the game's camera, located for when a picture drawn now is shown (the frame's display time plus the lead; period
/// the runtime's frame period, the lead's start): a
/// new numbered pose, and the lens both eyes fit in. A fixed FOV with a turned eye cannot be cut: said once, the game's camera
/// as it is
void third_head(XrTime display, XrDuration period) {
    State& s = st();
    // (before any picture was shown: a pose two frames ahead, about what a picture takes, so the first pictures are near
    // their display; the lead then learns from each new one)
    if (!s.first_shown && !s.lead) s.lead = 2 * std::clamp<XrDuration>(period, 0, rules::kLeadMostNs / 2);
    if (!locate_eyes(display)) return third_off();
    if (s.fov_fixed && (rules::eye_turned(s.eye_turn[0]) || rules::eye_turned(s.eye_turn[1]))) {
        if (!s.fixed_turned)
            logf_at(log_warn, "vk: headset: third person: the runtime fixes each eye's FOV and the eyes are turned from the head (canted "
                              "displays): no rectangle of one picture is an eye's view; the game stays on the screen in the room this run");
        s.fixed_turned = true;
        return third_off();
    }
    XrSpaceLocation l{XR_TYPE_SPACE_LOCATION};
    const XrTime at = display + s.lead;
    if (XR_FAILED(xrLocateSpace(s.head, s.room, at, &l)) || !(l.locationFlags & XR_SPACE_LOCATION_ORIENTATION_VALID_BIT))
        return third_off();
    rules::Pose head{quat(l.pose.orientation), {}};
    if (l.locationFlags & XR_SPACE_LOCATION_POSITION_VALID_BIT) head.place = vec(l.pose.position);
    const rules::Tangents eyes[2] = {rules::eye_box(s.eye_fov[0], s.eye_turn[0]), rules::eye_box(s.eye_fov[1], s.eye_turn[1])};
    const rules::Lens lens = rules::enclosing(eyes[0], eyes[1], rules::kThirdMargin);
    Third& t = third();
    std::lock_guard lk(t.mu);
    const uint64_t n = ++t.newest;
    t.poses[n % kPoses] = {n, head, at, {s.eye_place[0].x, s.eye_place[1].x}};
    t.lens = lens, t.eyes[0] = eyes[0], t.eyes[1] = eyes[1];
    t.driving = true;
}

/// Pose n, if it is still kept
bool pose_of(uint64_t n, HeadPose& out) {
    Third& t = third();
    std::lock_guard lk(t.mu);
    const HeadPose& p = t.poses[n % kPoses];
    if (!n || p.n != n) return false;
    return out = p, true;
}

/// The picture in the screen's swapchain as each eye's view of it: two projection views, posed where the picture's head was
/// (each at its eye's place; a picture for each eye at the place it was drawn from), each the eye's rectangle of the picture and
/// the FOV of it. false: it has no pose (the game's own camera, a pose no longer kept), or an eye cannot be cut from it: the
/// screen in the room instead
bool third_views(XrTime display, XrCompositionLayerProjectionView views[2]) {
    State& s = st();
    const Stamp& h = s.shown_head;
    if (!s.eyes_known || s.fixed_turned || !s.shown_posed || !(h.p00 > 0.05f) || !(h.p11 > 0.05f)) return false;
    const HeadPose& drawn = s.shown_pose;
    const bool two = s.shown_eyes == 2;
    const rules::Lens pic{1 / h.p00, 1 / h.p11};
    rules::Cut cut[2];
    for (int e = 0; e < 2; e++) {
        cut[e] = rules::eye_cut(rules::eye_box(s.eye_fov[e], s.eye_turn[e]), s.eye_fov[e], rules::kThirdMargin, pic, s.screen.w,
                                s.screen.h, s.fov_fixed);
        if (!cut[e].ok) return false;
    }
    for (int e = 0; e < 2; e++) {
        const rules::Vec3 at = rules::eye_place(drawn.head, two ? rules::Vec3{drawn.eye_x[e], 0, 0} : s.eye_place[e]);
        views[e] = {XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW};
        views[e].pose = {xr(drawn.head.turn), {at.x, at.y, at.z}};
        views[e].fov = xr(cut[e].fov);
        views[e].subImage.swapchain = s.screen.chain;
        views[e].subImage.imageRect = {{cut[e].x, cut[e].y}, {cut[e].w, cut[e].h}};
        views[e].subImage.imageArrayIndex = two ? e : 0;
    }
    // (what the line says: how long after its pose's time the picture is shown (the lead's miss), the turn since, and whether
    // an eye sees past its view)
    XrSpaceLocation l{XR_TYPE_SPACE_LOCATION};
    if (XR_SUCCEEDED(xrLocateSpace(s.head, s.room, display, &l)) && (l.locationFlags & XR_SPACE_LOCATION_ORIENTATION_VALID_BIT)) {
        const rules::Quat since = rules::turn_after(rules::turn_back(drawn.head.turn), quat(l.pose.orientation));
        const double turned = rules::turn_degrees(since);
        bool past = false;
        for (int e = 0; e < 2; e++) past = past || rules::past_edge(s.eye_fov[e], rules::turn_after(since, s.eye_turn[e]), cut[e].fov);
        s.said.past += past, s.said.turned += turned, s.said.turned_most = std::max(s.said.turned_most, turned);
    }
    s.said.after_ms += (display - drawn.at) / 1e6, s.said.frames++;
    if (h.pose > s.first_shown) s.first_shown = h.pose, s.lead = rules::lead_step(s.lead, display - drawn.at);
    return true;
}

/// Every 10 s while Third person draws: the frames, how long after their pose's time the pictures were shown (what the lead
/// missed by), the turn to their display, the frames an eye saw past its view (black at its edge), and the presents that
/// took another frame's pose
void third_line() {
    State& s = st();
    const auto now = std::chrono::steady_clock::now();
    if (s.said.at == std::chrono::steady_clock::time_point{}) s.said.at = now;
    if (now - s.said.at < std::chrono::seconds(10) || !(s.said.frames + s.said.flat)) return;
    int repeats, skips;
    {
        Third& t = third();
        std::lock_guard lk(t.mu);
        repeats = t.repeats, skips = t.skips, t.repeats = t.skips = 0;
    }
    const int n = std::max(s.said.frames, 1);
    logf("vk: headset: third person: %d frames head-tracked, %d on the screen; pictures shown %.1f ms after their pose's time "
         "(lead %.1f ms), turned %.2f degrees on average to their display (most %.2f), past an eye's view in %d frames; presents "
         "that took a pose again %d, poses no present took %d",
         s.said.frames, s.said.flat, s.said.after_ms / n, s.lead / 1e6, s.said.turned / n, s.said.turned_most, s.said.past,
         repeats, skips);
    s.said = {};
    s.said.at = now;
}

// ---- the headset's thread ----

bool make_commands() {
    State& s = st();
    VkCommandPoolCreateInfo pc{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    pc.queueFamilyIndex = dev.queue_family;
    if (!ok(vkCreateCommandPool(dev.device, &pc, nullptr, &s.pool), "vkCreateCommandPool")) return false;
    VkCommandBufferAllocateInfo ca{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
    ca.commandPool = s.pool;
    ca.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    ca.commandBufferCount = 1;
    const VkFenceCreateInfo fi{VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    return ok(vkAllocateCommandBuffers(dev.device, &ca, &s.cmd), "vkAllocateCommandBuffers") &&
           ok(vkCreateFence(dev.device, &fi, nullptr, &s.fence), "vkCreateFence");
}

bool make_screen(Screen& c, uint32_t w, uint32_t h) {
    State& s = st();
    XrSwapchainCreateInfo ci{XR_TYPE_SWAPCHAIN_CREATE_INFO};
    ci.usageFlags = XR_SWAPCHAIN_USAGE_TRANSFER_DST_BIT | XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT | XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
    ci.format = s.format;
    ci.sampleCount = 1;
    ci.width = w, ci.height = h;
    ci.arraySize = c.layers;
    ci.faceCount = ci.mipCount = 1;
    if (!ok(HELD(xrCreateSwapchain, s.session, (const XrSwapchainCreateInfo*)&ci, &c.chain), "xrCreateSwapchain")) return false;
    uint32_t n = 0;
    xrEnumerateSwapchainImages(c.chain, 0, &n, nullptr);
    std::vector<XrSwapchainImageVulkanKHR> images(n, {XR_TYPE_SWAPCHAIN_IMAGE_VULKAN_KHR});
    if (!ok(xrEnumerateSwapchainImages(c.chain, n, &n, (XrSwapchainImageBaseHeader*)images.data()), "xrEnumerateSwapchainImages")) return false;
    for (const auto& i : images) c.images.push_back(i.image);
    c.w = w, c.h = h;
    return true;
}

/// (the driver's own call: vk_headset_picture.cpp's goes through the recorder)
void barrier(VkCommandBuffer cmd, VkImage image, VkImageLayout from, VkImageLayout to) {
    const VkImageMemoryBarrier2 b = layout_change(image, from, to);
    VkDependencyInfo d{VK_STRUCTURE_TYPE_DEPENDENCY_INFO};
    d.imageMemoryBarrierCount = 1, d.pImageMemoryBarriers = &b;
    vkCmdPipelineBarrier2(cmd, &d);
}

/// The command buffer submitted and done, after the picture p it reads (none: nothing to wait for). A GPU that is slow is waited
/// for as long as it takes, but not past the game's close
bool submit_and_wait(const Picture* p) {
    State& s = st();
    VkCommandBufferSubmitInfo cb{VK_STRUCTURE_TYPE_COMMAND_BUFFER_SUBMIT_INFO};
    cb.commandBuffer = s.cmd;
    VkSubmitInfo2 si{VK_STRUCTURE_TYPE_SUBMIT_INFO_2};
    si.commandBufferInfoCount = 1;
    si.pCommandBufferInfos = &cb;
    // (the picture was made on the replay's queue. On the session's own queue a wait on the replay's timeline is what makes its
    // writes seen there; the timeline is past the value already (picture_take), so the wait itself costs nothing)
    VkSemaphoreSubmitInfo after{VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO};
    if (p && p->done) {
        after.semaphore = p->done, after.value = p->value, after.stageMask = VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;
        si.waitSemaphoreInfoCount = 1, si.pWaitSemaphoreInfos = &after;
    }
    VkResult r = vkResetFences(dev.device, 1, &s.fence);
    if (r == VK_SUCCESS) {
        const auto queue = queue_hold();
        r = vkQueueSubmit2(session_queue(), 1, &si, s.fence);
    }
    if (!ok(r, "vkQueueSubmit2")) return false;
    s.in_flight = true;
    do r = vkWaitForFences(dev.device, 1, &s.fence, VK_TRUE, 100000000);
    while (r == VK_TIMEOUT && !s.closing.load(std::memory_order_relaxed));
    if (r == VK_SUCCESS) return s.in_flight = false, true;
    if (r == VK_TIMEOUT) return s.over = true, false;   // (the game closes, the GPU still at it: run() leaves its targets)
    return ok(r, "vkWaitForFences");
}

/// The next image of a swapchain, drawn by draw(image), which finds and leaves it in TRANSFER_DST_OPTIMAL, after the picture p
/// it reads (none: nothing to wait for)
template <class Draw>
bool write(Screen& c, const Picture* p, Draw draw) {
    State& s = st();
    uint32_t index = 0;
    const XrSwapchainImageAcquireInfo ai{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
    if (!ok(HELD(xrAcquireSwapchainImage, c.chain, &ai, &index), "xrAcquireSwapchainImage")) return false;
    XrSwapchainImageWaitInfo wi{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO};
    wi.timeout = XR_INFINITE_DURATION;
    if (!ok(xrWaitSwapchainImage(c.chain, &wi), "xrWaitSwapchainImage")) return false;
    VkCommandBufferBeginInfo bi{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    if (!ok(vkResetCommandPool(dev.device, s.pool, 0), "vkResetCommandPool") || !ok(vkBeginCommandBuffer(s.cmd, &bi), "vkBeginCommandBuffer"))
        return false;
    const VkImage dst = c.images[index];
    barrier(s.cmd, dst, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    draw(dst);
    barrier(s.cmd, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
    if (!ok(vkEndCommandBuffer(s.cmd), "vkEndCommandBuffer") || !submit_and_wait(p)) return false;
    const XrSwapchainImageReleaseInfo ri{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
    return ok(HELD(xrReleaseSwapchainImage, c.chain, &ri), "xrReleaseSwapchainImage");
}

/// The next image of a swapchain: the picture (a layer for each eye it has, bit for bit), or black with none
bool fill(Screen& c, const Picture* p) {
    const VkCommandBuffer cmd = st().cmd;
    return write(c, p, [&](VkImage dst) {
        if (p) {
            VkImageCopy copy{};
            copy.srcSubresource = copy.dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, p->eyes};
            copy.extent = {c.w, c.h, 1};
            vkCmdCopyImage(cmd, p->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
        } else {
            const VkClearColorValue black{{0, 0, 0, 1}};
            const VkImageSubresourceRange range{VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, c.layers};
            vkCmdClearColorImage(cmd, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &black, 1, &range);
        }
    });
}

/// The screen with another picture in it (black before the first), in a swapchain of that picture's size. From the first picture
/// for each eye on it has a layer for each; one for both then goes in the first (no new swapchain at a menu or a movie)
bool show(const Picture* p) {
    State& s = st();
    const uint32_t w = p ? p->w : 16, h = p ? p->h : 9;
    const uint32_t layers = std::max(p ? p->eyes : 1, s.screen.layers);
    if (s.screen.chain && s.screen.w == w && s.screen.h == h && s.screen.layers == layers) return fill(s.screen, p);
    Screen c;
    c.layers = layers;
    if (!make_screen(c, w, h) || !fill(c, p)) return false;
    if (s.screen.chain) HELD(xrDestroySwapchain, s.screen.chain);
    s.screen = std::move(c);
    return true;
}
bool show_newest() {
    State& s = st();
    if (!s.screen.chain && !show(nullptr)) return false;   // (never a frame without a layer: a runtime took one for an app that stopped)
    Picture p;
    if (!picture_take(s.shown, p)) return true;
    if (!show(&p)) return false;   // (not given back: the GPU may still read it)
    picture_give();
    s.shown = p.value;
    s.shown_head = p.head;
    s.shown_eyes = p.eyes;
    s.shown_posed = pose_of(p.head.pose, s.shown_pose);
    return true;
}

/// Where the head is at time, in the room. Its place not known: the room's middle, and placed false
bool head_at(XrTime time, rules::Pose& head, bool* placed = nullptr) {
    State& s = st();
    XrSpaceLocation l{XR_TYPE_SPACE_LOCATION};
    if (XR_FAILED(xrLocateSpace(s.head, s.room, time, &l)) || !(l.locationFlags & XR_SPACE_LOCATION_ORIENTATION_VALID_BIT)) return false;
    const bool there = (l.locationFlags & XR_SPACE_LOCATION_POSITION_VALID_BIT) != 0;
    head = {quat(l.pose.orientation), there ? vec(l.pose.position) : rules::Vec3{}};
    if (placed) *placed = there;
    return true;
}

/// The screen set in front of the head: at the first frame shown, after the headset was taken off, and after a recenter
void place(XrTime time) {
    State& s = st();
    if (s.place_at && time >= s.place_at) s.place_at = 0, s.placing = s.panel_placing = true;
    rules::Pose head;
    if (!s.placing || !head_at(time, head)) return;
    s.place = rules::screen_place(head);
    s.placing = false;
}

// ---- the Insert menu's panel (docs/dev/reference/headset.md#the-menus-panel) ----

/// The panel set at its spot from the head
void panel_set(const rules::Pose& head) {
    State& s = st();
    const LsSettings& now = settings_now();
    s.panel_at = s.panel_stand.set(headset_panel::kMenu, {now.headset_menu_side, now.headset_menu_up, now.headset_menu_away, now.headset_menu_wide}, head);
    s.panel_placing = false;
    controls::panel_set();
}

/// The panel is up in this frame: set before the head as the menu opens (and where the screen is set again), and the
/// menu's newest picture in its swapchain. false: a call failed
bool panel_step(XrTime time, bool& up) {
    State& s = st();
    const uint64_t opening = panel::opening();
    if (opening != s.panel_opening) s.panel_opening = opening, s.panel_placing = true;
    if (panel::reset_asked()) s.panel_stand.reset(headset_panel::kMenu), s.panel_placing = true;
    if (!opening) return true;
    rules::Pose head;
    if (s.panel_placing && head_at(time, head)) panel_set(head);
    Picture p;
    if (panel::picture_take(opening, s.panel_shown, p)) {
        if (!s.panel.chain && !make_screen(s.panel, p.w, p.h)) return false;
        if (!fill(s.panel, &p)) return false;   // (not given back: the GPU may still read it)
        panel::picture_give();
        s.panel_shown = p.value, s.panel_drawn = opening;
    }
    up = s.panel_drawn == opening && !s.panel_placing;   // (never another opening's page)
    return true;
}

/// The laser's dot and strip, painted once into a swapchain of their own
bool light_ready() {
    State& s = st();
    if (s.light.chain) return true;
    namespace hp = headset_panel;
    VkBuffer buffer = VK_NULL_HANDLE;
    VmaAllocation memory = nullptr;
    void* map = nullptr;
    const uint64_t size = (uint64_t)hp::kLightWide * hp::kLightHigh * 4;
    if (!create_buffer(size, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, true, buffer, memory, &map)) return ok(VK_ERROR_OUT_OF_HOST_MEMORY, "the laser's buffer");
    hp::paint_light((uint8_t*)map, s.format == VK_FORMAT_R8G8B8A8_SRGB || s.format == VK_FORMAT_B8G8R8A8_SRGB);
    flush_mapped(memory, size);
    const bool made = make_screen(s.light, hp::kLightWide, hp::kLightHigh) && write(s.light, nullptr, [&](VkImage dst) {
        VkBufferImageCopy copy{};
        copy.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
        copy.imageExtent = {hp::kLightWide, hp::kLightHigh, 1};
        vkCmdCopyBufferToImage(s.cmd, buffer, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
    });
    if (!s.in_flight) destroy_buffer(buffer, memory);   // (else the GPU may still read it)
    return made;
}

/// A quad in the room showing r of a swapchain's picture
XrCompositionLayerQuad quad(const Screen& c, const headset_panel::Rect& r, const rules::Pose& at, const rules::Size& size, bool blends) {
    XrCompositionLayerQuad q{XR_TYPE_COMPOSITION_LAYER_QUAD};
    if (blends) q.layerFlags = XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT;
    q.space = st().room;
    q.eyeVisibility = XR_EYE_VISIBILITY_BOTH;
    q.subImage.swapchain = c.chain;
    q.subImage.imageRect = {{r.x, r.y}, {r.w, r.h}};
    q.pose = {xr(at.turn), {at.place.x, at.place.y, at.place.z}};
    q.size = {size.w, size.h};
    return q;
}

/// Each eye as the runtime locates it, said once: what a report of a wrong picture needs
void say_eyes(XrTime time) {
    State& s = st();
    XrViewLocateInfo li{XR_TYPE_VIEW_LOCATE_INFO};
    li.viewConfigurationType = kViews;
    li.displayTime = time;
    li.space = s.head;
    XrViewState vs{XR_TYPE_VIEW_STATE};
    XrView v[2] = {{XR_TYPE_VIEW}, {XR_TYPE_VIEW}};
    uint32_t n = 0;
    if (s.said_eyes || XR_FAILED(xrLocateViews(s.session, &li, &vs, 2, &n, v)) || !(vs.viewStateFlags & XR_VIEW_STATE_ORIENTATION_VALID_BIT)) return;
    s.said_eyes = true;
    constexpr float deg = 57.29578f;
    for (int e = 0; e < 2; e++)
        logf("vk: headset: %s eye at %.1f mm, %s, FOV %.1f %.1f %.1f %.1f degrees (left, right, up, down)", e ? "right" : "left",
             v[e].pose.position.x * 1000, rules::eye_turned({v[e].pose.orientation.x, v[e].pose.orientation.y, v[e].pose.orientation.z,
             v[e].pose.orientation.w}) ? "turned" : "straight", v[e].fov.angleLeft * deg, v[e].fov.angleRight * deg, v[e].fov.angleUp * deg,
             v[e].fov.angleDown * deg);
}

bool frame() {
    State& s = st();
    const XrFrameWaitInfo wi{XR_TYPE_FRAME_WAIT_INFO};
    XrFrameState fs{XR_TYPE_FRAME_STATE};
    if (!ok(xrWaitFrame(s.session, &wi, &fs), "xrWaitFrame")) return false;
    const XrFrameBeginInfo bi{XR_TYPE_FRAME_BEGIN_INFO};
    if (!ok(HELD(xrBeginFrame, s.session, &bi), "xrBeginFrame")) return false;
    const bool third_on = third_asked();
    // (not rendering: the headset taken off, the session not visible. The game's camera is the game's then, not the head's
    // last place)
    if (third_on && fs.shouldRender) third_head(fs.predictedDisplayTime, fs.predictedDisplayPeriod);
    else third_off();
    if (fs.shouldRender) place(fs.predictedDisplayTime), say_eyes(fs.predictedDisplayTime);
    if (s.aims_jump_at && fs.predictedDisplayTime >= s.aims_jump_at) s.aims_jump_at = 0, controls::recentred();
    bool panel_up = false;
    if (fs.shouldRender && !panel_step(fs.predictedDisplayTime, panel_up)) return false;
    rules::Pose head;
    bool placed = false;
    const bool faces = panel_up && head_at(fs.predictedDisplayTime, head, &placed);
    const rules::Pose* const looks = faces && placed ? &head : nullptr;
    const controls::Laser laser = controls::frame(s.room, fs.predictedDisplayTime, panel_up ? &s.panel_at : nullptr, looks);
    if (s.panel_stand.step(headset_panel::kMenu, laser.holds, s.panel_at, looks)) panel::put(headset_panel::saved(s.panel_stand.spot));
    if (laser.on && !light_ready()) return false;
    if ((fs.shouldRender || !s.screen.chain) && !show_newest()) return false;
    // (Third person: the picture as each eye's view of it, when it has a pose; else the screen in the room, put in front of the
    // head again when the views end)
    XrCompositionLayerProjectionView views[2];
    const bool projecting = third_on && s.screen.chain && third_views(fs.predictedDisplayTime, views);
    if (s.projecting && !projecting) s.placing = true, place(fs.predictedDisplayTime);
    s.projecting = projecting;
    if (third_on) s.said.flat += !projecting, third_line();
    XrCompositionLayerProjection pl{XR_TYPE_COMPOSITION_LAYER_PROJECTION};
    pl.space = s.room;
    pl.viewCount = 2;
    pl.views = views;
    const XrCompositionLayerQuad screen = quad(s.screen, {0, 0, (int32_t)s.screen.w, (int32_t)s.screen.h}, s.place,
                                               rules::screen_size(s.screen.w, s.screen.h), false);
    // (each layer over those before it: the game, the menu's panel, the laser to it, its dot)
    const XrCompositionLayerBaseHeader* layers[4];
    XrFrameEndInfo ei{XR_TYPE_FRAME_END_INFO};
    const auto add = [&](const auto& layer) { layers[ei.layerCount++] = (const XrCompositionLayerBaseHeader*)&layer; };
    if (projecting) add(pl);
    else add(screen);
    XrCompositionLayerQuad menu, strip, dot;
    if (panel_up) add(menu = quad(s.panel, {0, 0, (int32_t)s.panel.w, (int32_t)s.panel.h}, s.panel_at.pose, s.panel_at.size, true));
    if (laser.on) {
        namespace hp = headset_panel;
        const auto way = faces ? hp::strip(laser.from, laser.to, head.place) : hp::Strip{};
        if (way.ok) add(strip = quad(s.light, hp::kStrip, way.pose, {hp::kStripMetres, way.metres}, true));
        // (the dot, or with the sign of what a pull does there, its arrowheads along the way it sizes)
        const float turn = laser.sign ? hp::edges_turn(laser.edges) / hp::kDegrees / 2 : 0, metres = laser.sign ? hp::kSignMetres : hp::kDotMetres;
        add(dot = quad(s.light, !laser.sign ? hp::kDot : laser.edges.any() ? hp::kSizeSign : hp::kMoveSign,
                       {rules::turn_after(s.panel_at.pose.turn, {0, 0, std::sin(turn), std::cos(turn)}), laser.to}, {metres, metres}, true));
    }
    ei.displayTime = fs.predictedDisplayTime;
    ei.environmentBlendMode = s.blend;
    ei.layers = layers;
    return ok(HELD(xrEndFrame, s.session, (const XrFrameEndInfo*)&ei), "xrEndFrame");
}

void session_state(XrSessionState state) {
    State& s = st();
    logf("vk: headset: session state %d", (int)state);
    if (rules::session_places((int)state)) s.placing = s.panel_placing = true;
    switch (rules::session_act((int)state)) {
    case rules::Act::Begin: {
        XrSessionBeginInfo bi{XR_TYPE_SESSION_BEGIN_INFO};
        bi.primaryViewConfigurationType = kViews;
        s.running = ok(HELD(xrBeginSession, s.session, (const XrSessionBeginInfo*)&bi), "xrBeginSession");
        break;
    }
    case rules::Act::End:
        ok(HELD(xrEndSession, s.session), "xrEndSession");
        s.running = false;
        third_off();   // (the game's camera as it is while the headset is off)
        controls::stopped();
        break;
    case rules::Act::Quit:
        s.over = true;
        if (!s.closing) logf_at(log_warn, "vk: headset: the session is over: the game goes on in its window, a restart brings the headset back");
        break;
    case rules::Act::None: break;
    }
    picture_wanted(s.running);
    panel::running(s.running);
}

void events() {
    State& s = st();
    XrEventDataBuffer ev{XR_TYPE_EVENT_DATA_BUFFER};
    while (!s.over && xrPollEvent(s.instance, &ev) == XR_SUCCESS) {
        if (ev.type == XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) {
            session_state(((const XrEventDataSessionStateChanged*)&ev)->state);
        } else if (ev.type == XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING) {
            const auto* e = (const XrEventDataReferenceSpaceChangePending*)&ev;
            if (e->referenceSpaceType == XR_REFERENCE_SPACE_TYPE_LOCAL) s.place_at = s.aims_jump_at = std::max<XrTime>(e->changeTime, 1);
        } else if (ev.type == XR_TYPE_EVENT_DATA_INTERACTION_PROFILE_CHANGED) {
            controls::profile_changed();
        } else if (ev.type == XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING) {
            s.over = true;
            logf_at(log_warn, "vk: headset: the OpenXR runtime is going: the game goes on in its window, a restart brings the headset back");
        }
        ev = {XR_TYPE_EVENT_DATA_BUFFER};
    }
}

/// The game closes: the runtime is asked to stop the session, and frames go on until it has, kEndWait at most
bool close_wait_over() {
    State& s = st();
    static bool ask = true;
    static std::chrono::steady_clock::time_point until;
    if (!s.running) return true;
    if (ask) ask = false, until = std::chrono::steady_clock::now() + kEndWait, xrRequestExitSession(s.session);
    return std::chrono::steady_clock::now() > until;
}

void run() {
    SetThreadDescription(GetCurrentThread(), L"ls_vk headset");   // (the long-hold and slow-call lines name it)
    State& s = st();
    if (make_commands())
        for (;;) {
            events();
            if (s.over || (s.closing.load(std::memory_order_acquire) && close_wait_over())) break;
            if (!s.running) std::this_thread::sleep_for(std::chrono::milliseconds(20));
            else if (!frame()) break;
        }
    picture_wanted(false);
    panel::running(false);
    third_off();
    // (a copy the GPU may still be making into the screen's swapchain, a close's or a lost device's: the session, which owns
    // the swapchain, and the copy's pool and fence are left for the process's exit, which follows)
    if (s.in_flight && vkWaitForFences(dev.device, 1, &s.fence, VK_TRUE, 0) != VK_SUCCESS) {
        wanted = false;
    } else {
        if (s.pool) {
            vkDestroyFence(dev.device, s.fence, nullptr);
            vkDestroyCommandPool(dev.device, s.pool, nullptr);
        }
        let_go();
    }
    on_flag.store(false, std::memory_order_relaxed);
    s.ended.set_value();
}

}  // namespace

// doc: docs/dev/reference/headset.md#off
void instance_extensions(std::vector<const char*>& want, const std::vector<VkExtensionProperties>& have) {
    wanted = asked() && connect() && add_names(xrGetVulkanInstanceExtensionsKHR, st().instance_exts, want, have);
}

void device_extensions(std::vector<const char*>& want, const std::vector<VkExtensionProperties>& have) {
    if (!wanted) return;
    State& s = st();
    VkPhysicalDevice theirs = VK_NULL_HANDLE;
    const XrResult r = xrGetVulkanGraphicsDeviceKHR(s.instance, s.system, dev.instance, &theirs);
    if (XR_FAILED(r) || theirs != dev.physical) return (void)give_up("the runtime drives another GPU than the game's (choose it in GPU device)", (int)r);
    add_names(xrGetVulkanDeviceExtensionsKHR, s.device_exts, want, have);
}

int own_queue(uint32_t family_queues, uint32_t taken) {
    if (!wanted) return -1;
    if (const char* e = getenv("RX_VK_HEADSET_QUEUE"); e && env_value_off(e)) {   // (the kill switch, for an A/B)
        logf("vk: headset: RX_VK_HEADSET_QUEUE=%s: the session on the replay's queue", e);
        return -1;
    }
    const int q = rules::session_queue(family_queues, taken);
    if (q < 0)
        logf("vk: headset: the replay's queue family has %u queues, all taken: the session on the replay's queue", family_queues);
    return q;
}

void start() {
    if (!wanted) return;
    {
        std::lock_guard lk(life);
        if (close_asked) return let_go();   // (the game closes already: no session)
    }
    if (!make_session()) return;
    std::lock_guard lk(life);
    if (close_asked) return let_go();   // (the game closed while the session was made: it never runs)
    on_flag.store(true, std::memory_order_relaxed);
    worker = thread_stack::thread(run);
}

void close() {
    std::unique_lock lk(life);
    close_asked = true;
    if (!worker.joinable()) return;   // (the row off, the start refused, or a close already under way)
    thread_stack::thread t = std::move(worker);
    lk.unlock();
    State& s = st();
    s.closing.store(true, std::memory_order_release);
    if (s.ended.get_future().wait_for(kCloseWait) == std::future_status::ready) return t.join();
    t.detach();
    logf_at(log_warn, "vk: headset: the OpenXR runtime did not close in time: the game closes anyway");
}

// doc: docs/dev/reference/headset.md#third-person
Stamp stamp_now() {
    if (!on()) return {};
    Third& t = third();
    std::lock_guard lk(t.mu);
    if (!rules::stamp_fresh(now_ns(), t.drawn_at)) return {};
    if (t.drawn.pose) {
        if (t.drawn.pose == t.taken) t.repeats++;
        t.taken = t.drawn.pose;
    }
    return t.drawn;
}

float left_out_drawn() {
    if (!on()) return 0;
    Third& t = third();
    std::lock_guard lk(t.mu);
    return rules::stamp_fresh(now_ns(), t.drawn_at) ? t.left_out : 0;
}

stereo::Eyes eyes_drawn() {
    if (!on()) return {};
    Third& t = third();
    std::lock_guard lk(t.mu);
    const HeadPose& p = t.poses[t.drawn.pose % kPoses];
    if (!t.drawn.pose || p.n != t.drawn.pose || !rules::stamp_fresh(now_ns(), t.drawn_at)) return {};
    return {p.n, {p.eye_x[0], p.eye_x[1]}};
}

/// RX_VK_UNSEEN_ROWS=0: every row drawn (HOS_AB may flip it)
bool unseen_rows_on() {
    static const int env = env_on_or("RX_VK_UNSEEN_ROWS", true) ? 1 : 0;
    return (host && host->ab_value ? host->ab_value("RX_VK_UNSEEN_ROWS", env) : env) != 0;
}

/// What a picture drawn with the head and this P11 leaves out (under t.mu)
static float left_out_of(const Third& t, float p11) {
    if (!(p11 > 0.05f) || !unseen_rows_on()) return 0;
    return unseen_rows::left_out(rules::unseen_top(t.eyes[0], t.eyes[1], rules::kThirdMargin, 1 / p11));
}

}  // namespace headset
}  // namespace lsvk

// doc: docs/dev/reference/headset.md#third-person
extern "C"
#ifdef _WIN32
__declspec(dllexport)
#else
__attribute__((visibility("default")))
#endif
int lsvk_headset_head(LsVkHeadsetHead* out) {
    using namespace lsvk::headset;
    if (!on()) return 0;   // (the row off: one test)
    Third& t = third();
    std::lock_guard lk(t.mu);
    if (!t.driving || !t.newest) return 0;
    const HeadPose& p = t.poses[t.newest % kPoses];
    *out = {};
    out->pose = p.n;
    out->turn[0] = p.head.turn.x, out->turn[1] = p.head.turn.y, out->turn[2] = p.head.turn.z, out->turn[3] = p.head.turn.w;
    out->place[0] = p.head.place.x, out->place[1] = p.head.place.y, out->place[2] = p.head.place.z;
    out->tan_x = t.lens.x, out->tan_y = t.lens.y;
    // (for the picture the camera asks this for, not the last one drawn: after a menu, whose picture is whole, the HUD is at the
    // first row drawn from its first frame)
    out->left_out = left_out_of(t, t.posed_p11 > 0 ? t.posed_p11 : t.lens.y > 0 ? 1 / t.lens.y : 0);
    return 1;
}

extern "C"
#ifdef _WIN32
__declspec(dllexport)
#else
__attribute__((visibility("default")))
#endif
void lsvk_headset_drawn(uint64_t pose, float p00, float p11) {
    using namespace lsvk::headset;
    if (!on()) return;
    Third& t = third();
    std::lock_guard lk(t.mu);
    // (a fill of another pose while the last one's was never taken by a present: a frame's picture went with another's)
    if (pose != t.drawn.pose && t.drawn.pose && t.drawn.pose != t.taken) t.skips++;
    t.drawn = {pose, std::fabs(p00), std::fabs(p11)};
    if (pose) t.posed_p11 = t.drawn.p11;
    t.left_out = pose ? left_out_of(t, t.drawn.p11) : 0;
    t.drawn_at = now_ns();
}
