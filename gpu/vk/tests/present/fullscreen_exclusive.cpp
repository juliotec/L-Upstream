// The Fullscreen mode row and the swapchain (vk_main.cpp fullscreen_mode_key and create_swapchain's end, vk_replay.cpp
// present_image's start), Windows and Linux: exclusive fullscreen is asked of the driver only while the window is fullscreen
// and in front, a driver that refuses it still gets a swapchain, and the chain is made again only when something changed.
#include "check.h"

#include "std_all.h"
#include <cstdarg>

using VkSemaphore = uint64_t; using VkImage = uint64_t; using VkSwapchainKHR = uint64_t; using VkFormat = int;
enum VkResult { VK_SUCCESS = 0, VK_ERROR_OUT_OF_DEVICE_MEMORY = -2, VK_ERROR_INITIALIZATION_FAILED = -3, VK_ERROR_DEVICE_LOST = -4,
                VK_ERROR_EXTENSION_NOT_PRESENT = -7, VK_ERROR_UNKNOWN = -13, VK_ERROR_SURFACE_LOST_KHR = -1000000000,
                VK_ERROR_NATIVE_WINDOW_IN_USE_KHR = -1000000001 };
constexpr uint64_t VK_NULL_HANDLE = 0;
constexpr bool VK_TRUE = true;
enum { VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO = 1, VK_STRUCTURE_TYPE_IMAGE_FORMAT_LIST_CREATE_INFO, VK_STRUCTURE_TYPE_LATENCY_NV,
       VK_STRUCTURE_TYPE_SURFACE_FULL_SCREEN_EXCLUSIVE_INFO_EXT, VK_STRUCTURE_TYPE_SURFACE_FULL_SCREEN_EXCLUSIVE_WIN32_INFO_EXT };
enum { VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT = 16, VK_SWAPCHAIN_CREATE_MUTABLE_FORMAT_BIT_KHR = 4 };
enum { VK_FULL_SCREEN_EXCLUSIVE_DISALLOWED_EXT = 2, VK_FULL_SCREEN_EXCLUSIVE_APPLICATION_CONTROLLED_EXT = 3 };
struct Link { int sType; const void* pNext; };   // (what every structure of a pNext chain starts with)
struct VkExtent2D { uint32_t width = 0, height = 0; };
struct VkSemaphoreCreateInfo { int sType; };
struct VkImageFormatListCreateInfo { int sType; const void* pNext = nullptr; uint32_t viewFormatCount = 0; const VkFormat* pViewFormats = nullptr; };
struct VkSurfaceFullScreenExclusiveInfoEXT { int sType; void* pNext = nullptr; int fullScreenExclusive = 0; };
struct VkSurfaceFullScreenExclusiveWin32InfoEXT { int sType; void* pNext = nullptr; void* hmonitor = nullptr; };
struct LatencyInfo { int sType = VK_STRUCTURE_TYPE_LATENCY_NV; const void* pNext = nullptr; bool latencyModeEnable = false; };
struct VkSwapchainCreateInfoKHR { uint64_t oldSwapchain = 0; unsigned imageUsage = 0, minImageCount = 4, flags = 0; bool clipped = false;
                                  VkExtent2D imageExtent{}; const void* pNext = nullptr; };

// The window and its screen, and the row
using HWND = void*; using HMONITOR = void*;
constexpr int MONITOR_DEFAULTTONEAREST = 2;
int screens[2];
struct World {
    int row = 2;                   // (Fullscreen mode: 0 Auto, 1 Borderless, 2 Exclusive)
    bool in_front = false;         // (fullscreen and in front)
    HMONITOR screen = &screens[0];
    VkResult with_info = VK_SUCCESS, without_info = VK_SUCCESS;   // (the driver's answer to a create with a fullscreen info, and without)
    unsigned refused_width = 0;    // (not 0: with_info is the answer at this width alone)
} world;
HWND app_window() { return &world; }
HMONITOR MonitorFromWindow(HWND, int) { return world.screen; }
bool fse_device = true;
bool fse_window_front() { return world.in_front; }
struct { int fullscreen_mode = 0; } settings_snapshot;
const auto& settings_now() { settings_snapshot.fullscreen_mode = world.row; return settings_snapshot; }

struct Device {
    int device = 1, instance = 1; uint64_t surface = 1; bool present_queue_supported = true, swap_mutable = false;
    uint64_t swapchain = 0, swapchain_generation = 0; int swap_format = 0; VkExtent2D swap_extent{};
    std::atomic<uint32_t> swap_spare{0}, swap_slots{3};
    std::vector<VkImage> swap_images; std::vector<VkSemaphore> swap_rendered;
    struct { uint32_t vendorID = 0; } props;
    std::atomic<uint64_t> swap_resize{0}; std::atomic<bool> closing{false}; std::mutex present_mu;
    std::atomic<int> swap_fullscreen_key{0};
    struct { std::atomic<int> mode{0}; void* monitor = nullptr; VkExtent2D extent{}; } fse_refused;
} dev;

std::string said;
void logf(const char* f, ...) {
    char b[512];
    va_list a;
    va_start(a, f), vsnprintf(b, sizeof b, f, a), va_end(a);
    said += b, said += '\n';
}

// What the driver was asked for
struct Create { int exclusive = 0; HMONITOR monitor = nullptr; int latency = 0, links = 0; uint64_t old = 0; VkExtent2D extent{}; };
std::vector<Create> creates;
std::set<uint64_t> chains;
uint64_t next_handle = 0;
unsigned acquires = 0;
std::string order;    // (the driver's calls as they came: w a wait for idle, d a chain destroyed, c one made, a exclusive taken)
uint64_t holds = 0;   // (the chain with exclusive access: a new chain is given its oldSwapchain's, whatever it asks for itself)
VkResult vkCreateSwapchainKHR(int, const VkSwapchainCreateInfoKHR* ci, void*, uint64_t* out) {
    order += 'c';
    Create c{.old = ci->oldSwapchain, .extent = ci->imageExtent};
    for (const Link* l = (const Link*)ci->pNext; l && c.links < 16; l = (const Link*)l->pNext) {   // (16: a chain that bites its tail)
        c.links++;
        if (l->sType == VK_STRUCTURE_TYPE_LATENCY_NV) c.latency++;
        if (l->sType == VK_STRUCTURE_TYPE_SURFACE_FULL_SCREEN_EXCLUSIVE_INFO_EXT)
            c.exclusive = ((const VkSurfaceFullScreenExclusiveInfoEXT*)l)->fullScreenExclusive;
        if (l->sType == VK_STRUCTURE_TYPE_SURFACE_FULL_SCREEN_EXCLUSIVE_WIN32_INFO_EXT)
            c.monitor = ((const VkSurfaceFullScreenExclusiveWin32InfoEXT*)l)->hmonitor;
    }
    creates.push_back(c);
    if (c.old) CHECK_MESSAGE(chains.count(c.old), "an old swapchain that is gone was passed on");
    const bool here = !world.refused_width || world.refused_width == c.extent.width;
    const VkResult r = c.exclusive ? (here ? world.with_info : VK_SUCCESS) : world.without_info;
    if (r == VK_SUCCESS) chains.insert(*out = ++next_handle);
    if (c.old && c.old == holds) holds = r == VK_SUCCESS ? *out : 0;
    return r;
}
void vkDestroySwapchainKHR(int, uint64_t sc, void*) {
    order += 'd';
    CHECK(chains.erase(sc) == 1);
    if (holds == sc) holds = 0;
}
VkResult vkGetSwapchainImagesKHR(int, uint64_t, uint32_t* n, uint64_t* out) {
    *n = 4;
    for (unsigned i = 0; out && i < *n; i++) out[i] = i + 1;
    return VK_SUCCESS;
}
VkResult vkCreateSemaphore(int, const VkSemaphoreCreateInfo*, void*, uint64_t* out) { *out = ++next_handle; return VK_SUCCESS; }
void vkDestroySemaphore(int, uint64_t, void*) {}
void vkDestroySurfaceKHR(int, uint64_t, void*) {}
using PFN_vkAcquireFullScreenExclusiveModeEXT = VkResult (*)(int, VkSwapchainKHR);
VkResult acquire_exclusive(int, VkSwapchainKHR sc) {
    acquires++, order += 'a';
    CHECK_MESSAGE(holds != sc, "exclusive access taken by a chain that has it (VUID-vkAcquireFullScreenExclusiveModeEXT-swapchain-02676)");
    if (!chains.count(sc)) return VK_ERROR_UNKNOWN;
    holds = sc;
    return VK_SUCCESS;
}
void* vkGetDeviceProcAddr(int, const char*) { return (void*)&acquire_exclusive; }

// The sources' _WIN32 is the system the check asks for from here on, not the one it runs on
#pragma push_macro("_WIN32")
#undef _WIN32
#if LONGSHOT_TEST_WINDOWS
#define _WIN32 1
#endif

// The rest of the renderer
struct Reflex { bool ready = true, latency_next = false; LatencyInfo latency_info; } reflex;
Reflex& rx() { return reflex; }
void decide_mode() {}
bool engaged() { return true; }
#include "cut/fse_reflex_info.inc"
VkFormat unorm_of(VkFormat f) { return f; }
void device_wait_idle_locked() { order += 'w'; }
void reflex_swapchain_destroyed() {}
void fg_latency_swapchain_gone() {}
void swap_views_drop() {}
bool swapchain_made_ready() { return true; }
bool present_thread_drain() { return true; }
bool reflex_swapchain_stale() { return false; }
int hdr_out_row() { return 0; }
int vsync_row() { return 0; }
int swapchain_framegen() { return 0; }
int framegen_now() { return 0; }
bool swapchain_dlssg() { return false; }
std::atomic<bool> presenter_surface_lost{false}, output_preview_path{false};
std::mutex present_image_mu;
void* present_defer_into = nullptr;
#include "cut/fse_key.inc"
#include "cut/sem_retire.inc"
#include "cut/sem_loss.inc"

bool create_swapchain(uint32_t width, uint32_t height) {
    uint32_t n = 0;
    struct { int format = 1; } fmt;
    struct { uint32_t minImageCount = 2; } caps;
    const int mode = 0;
    const uint32_t slots_made = 3;
    VkResult result;
    VkSwapchainCreateInfoKHR ci;
    ci.imageExtent = {width, height};
#if LONGSHOT_TEST_WINDOWS
#include "cut/fse_tail.inc"
#else
#include "cut/fse_tail_linux.inc"
#endif

    return true;
}
/// present_image's start, which makes the chain again when something changed. A run of the game each `Run`: its statics are its own
template <int Run> void present() {
#include "cut/sem_begin.inc"

}
#pragma pop_macro("_WIN32")

void fresh(World w) {
    world = w;
    dev.swapchain = 0, dev.swap_rendered.clear(), dev.swap_images.clear(), dev.swap_resize = 0;
    dev.swap_fullscreen_key = 0, dev.fse_refused.mode = 0;
    chains.clear(), creates.clear(), said.clear();
    acquires = 0, holds = 0, fse_device = true;
    order.clear(), dev.props.vendorID = 0;
}
bool has(const char* text) { return said.find(text) != std::string::npos; }
const int kExclusive = VK_FULL_SCREEN_EXCLUSIVE_APPLICATION_CONTROLLED_EXT, kBorderless = VK_FULL_SCREEN_EXCLUSIVE_DISALLOWED_EXT;

#if LONGSHOT_TEST_WINDOWS
TEST_CASE("Exclusive in a window: not asked of the driver, which may refuse it there") {
    fresh({.with_info = VK_ERROR_INITIALIZATION_FAILED});
    CHECK(create_swapchain(1920, 1177));
    REQUIRE(creates.size() == 1);
    CHECK(creates[0].exclusive == 0);
    CHECK(creates[0].latency == 1);
    CHECK(acquires == 0);
    CHECK(dev.fse_refused.mode == 0);
    present<0>(), present<0>();
    CHECK(creates.size() == 1);
}

TEST_CASE("Exclusive fullscreen and in front: asked for the window's screen and taken, once") {
    fresh({.in_front = true});
    CHECK(create_swapchain(1920, 1200));
    REQUIRE(creates.size() == 1);
    CHECK(creates[0].exclusive == kExclusive);
    CHECK(creates[0].monitor == &screens[0]);
    CHECK(creates[0].latency == 1);
    CHECK(creates[0].links == 3);
    CHECK(acquires == 1);
    CHECK(has("exclusive fullscreen taken"));
    present<1>(), present<1>();
    CHECK(creates.size() == 1);
}

TEST_CASE("the driver refuses Exclusive: the swapchain is made without it, and it is not asked again there") {
    fresh({.in_front = true, .with_info = VK_ERROR_INITIALIZATION_FAILED});
    CHECK(create_swapchain(1920, 1200));
    REQUIRE(creates.size() == 2);
    CHECK(creates[0].exclusive == kExclusive);
    CHECK(creates[1].exclusive == 0);
    CHECK(creates[1].monitor == nullptr);
    CHECK(creates[1].latency == 1);   // (Reflex's info kept, and linked once)
    CHECK(creates[1].links == 1);
    CHECK(acquires == 0);
    CHECK(has("refused Fullscreen mode Exclusive"));
    CHECK(dev.fse_refused.mode == 2);
    present<2>(), present<2>();
    CHECK(creates.size() == 2);
    // (made again for another reason, and Alt+Tab away and back: still not asked)
    dev.swap_resize = (uint64_t)1920 << 32 | 1200;
    present<2>();
    world.in_front = false, present<2>();
    world.in_front = true, present<2>();
    REQUIRE(creates.size() == 5);
    for (unsigned i = 2; i < 5; i++) CHECK(creates[i].exclusive == 0);
    CHECK(acquires == 0);
}

TEST_CASE("a refusal over an old swapchain: the second try is not given it") {
    fresh({});
    CHECK(create_swapchain(1680, 1020));
    const uint64_t old = dev.swapchain;
    world.in_front = true, world.with_info = VK_ERROR_INITIALIZATION_FAILED;
    present<3>();
    REQUIRE(creates.size() == 3);
    CHECK(creates[1].old == old);
    CHECK(creates[2].old == 0);
    CHECK(dev.swapchain != 0);
    CHECK(chains.size() == 1);
}

TEST_CASE("a refusal counts for its screen, its size and its choice alone") {
    fresh({.in_front = true, .with_info = VK_ERROR_INITIALIZATION_FAILED, .refused_width = 1680});
    CHECK(create_swapchain(1680, 1020));
    CHECK(creates.size() == 2);
    CHECK(create_swapchain(1680, 1050 + 1));   // (another size: asked)
    CHECK(creates.size() == 4);
    world.refused_width = 0;
    world.screen = &screens[1];                // (another screen: asked)
    CHECK(create_swapchain(1680, 1051));
    CHECK(creates.size() == 6);
    CHECK(create_swapchain(1720, 1051));       // (another width alone: asked)
    CHECK(creates.size() == 8);
    world.row = 0, present<4>();               // (Auto)
    REQUIRE(creates.size() == 9);
    CHECK(creates[8].exclusive == 0);
    CHECK(dev.fse_refused.mode == 0);
    world.with_info = VK_SUCCESS;
    world.row = 2, present<4>();               // (Exclusive chosen again: asked, and taken now)
    REQUIRE(creates.size() == 10);
    CHECK(creates[9].exclusive == kExclusive);
    CHECK(acquires == 1);
}

TEST_CASE("leaving Exclusive lets go of the screen: the next chain is not given it by the old one") {
    struct Leave { const char* how; int row; bool in_front; };
    for (const Leave& l : {Leave{"Alt+Tab, or back to a window", 2, false}, Leave{"Auto chosen", 0, true}, Leave{"Borderless chosen", 1, true}}) {
        CAPTURE(l.how);
        fresh({.in_front = true});
        CHECK(create_swapchain(1920, 1200));
        CHECK(holds == dev.swapchain);
        world.row = l.row, world.in_front = l.in_front;
        present<9>();
        REQUIRE(creates.size() == 2);
        CHECK(creates[1].exclusive != kExclusive);
        CHECK(holds == 0);
        CHECK(acquires == 1);
        CHECK(chains.size() == 1);
    }
}

TEST_CASE("NVIDIA: each chain is dropped before the next is made, into Exclusive, in it and out of it") {
    fresh({});
    dev.props.vendorID = 0x10de;
    CHECK(create_swapchain(1280, 720));        // (a window)
    CHECK(order == "c");
    order.clear(), world.in_front = true;      // (fullscreen in front)
    CHECK(create_swapchain(1920, 1200));
    CHECK(order == "wdca");
    order.clear();                             // (made again there)
    CHECK(create_swapchain(1920, 1200));
    CHECK(order == "wdca");
    for (int row : {2, 1, 0}) {                // (Alt+Tab away; Borderless and Auto chosen)
        CAPTURE(row);
        world.row = 2, world.in_front = true;
        CHECK(create_swapchain(1920, 1200));
        order.clear(), world.row = row, world.in_front = row != 2;
        CHECK(create_swapchain(1920, 1200));
        CHECK(order == "wdc");
    }
    for (const Create& c : creates) CHECK(c.old == 0);
}

TEST_CASE("made again while Exclusive goes on: each chain takes the screen once") {
    fresh({.in_front = true});
    CHECK(create_swapchain(1920, 1200));
    CHECK(create_swapchain(1920, 1200));
    REQUIRE(creates.size() == 2);
    CHECK(acquires == 2);
    CHECK(holds == dev.swapchain);
}

TEST_CASE("a driver without the extension is asked nothing") {
    for (int row : {1, 2}) {
        CAPTURE(row);
        fresh({.row = row, .in_front = true});
        fse_device = false;
        CHECK(create_swapchain(1920, 1200));
        REQUIRE(creates.size() == 1);
        CHECK(creates[0].exclusive == 0);
        CHECK(acquires == 0);
    }
}

TEST_CASE("refused at one size, taken at another: no longer said to be refused") {
    fresh({.in_front = true, .with_info = VK_ERROR_INITIALIZATION_FAILED, .refused_width = 1680});
    CHECK(create_swapchain(1680, 1050));
    CHECK(dev.fse_refused.mode == 2);
    CHECK(create_swapchain(1920, 1200));
    CHECK(creates.size() == 3);
    CHECK(acquires == 1);
    CHECK(dev.fse_refused.mode == 0);
}

TEST_CASE("the window comes to the front between the first swapchain and the first present: Exclusive is taken then") {
    fresh({});
    CHECK(create_swapchain(1920, 1200));
    CHECK(creates.size() == 1);
    CHECK(acquires == 0);
    world.in_front = true;
    present<5>();
    REQUIRE(creates.size() == 2);
    CHECK(creates[1].exclusive == kExclusive);
    CHECK(acquires == 1);
    present<5>(), present<5>();
    CHECK(creates.size() == 2);
}

TEST_CASE("the chain made again outside present_image counts as made for the window as it is") {
    fresh({.in_front = true});
    CHECK(create_swapchain(1920, 1200));
    present<6>();
    world.in_front = false;                    // (Alt+Tab: the present's out of date makes the chain again)
    CHECK(create_swapchain(1920, 1200));
    world.in_front = true;                     // (and back before the next present)
    present<6>();
    REQUIRE(creates.size() == 3);
    CHECK(creates[1].exclusive == 0);
    CHECK(creates[2].exclusive == kExclusive);
    CHECK(acquires == 2);
}

TEST_CASE("Auto and Borderless are as before: nothing, and the driver kept from the screen, in a window too") {
    fresh({.row = 0, .in_front = true});
    CHECK(create_swapchain(1920, 1200));
    CHECK(creates[0].exclusive == 0);
    fresh({.row = 1});
    CHECK(create_swapchain(1920, 1177));
    REQUIRE(creates.size() == 1);
    CHECK(creates[0].exclusive == kBorderless);
    world.in_front = true, present<7>();       // (it asks the same there)
    CHECK(creates.size() == 1);
    fresh({.row = 1, .with_info = VK_ERROR_INITIALIZATION_FAILED});
    CHECK(create_swapchain(1920, 1177));
    CHECK(creates.size() == 2);
    CHECK(has("refused Fullscreen mode Borderless"));
    CHECK(acquires == 0);
}

TEST_CASE("any other failure is not the row's: one try, and nothing remembered") {
    for (VkResult r : {VK_ERROR_SURFACE_LOST_KHR, VK_ERROR_DEVICE_LOST, VK_ERROR_OUT_OF_DEVICE_MEMORY, VK_ERROR_NATIVE_WINDOW_IN_USE_KHR,
                       VK_ERROR_UNKNOWN}) {
        CAPTURE(r);
        fresh({.in_front = true, .with_info = r});
        dev.surface = 1;
        CHECK_FALSE(create_swapchain(1920, 1200));
        CHECK(creates.size() == 1);
        CHECK(dev.fse_refused.mode == 0);
    }
    dev.surface = 1;
}

TEST_CASE("refused without it too: no swapchain, two tries, nothing remembered, and the log names the row") {
    fresh({.in_front = true, .with_info = VK_ERROR_INITIALIZATION_FAILED, .without_info = VK_ERROR_INITIALIZATION_FAILED});
    CHECK_FALSE(create_swapchain(1920, 1200));
    CHECK(creates.size() == 2);
    CHECK(dev.fse_refused.mode == 0);
    CHECK(dev.swapchain == 0);
    CHECK(has("vkCreateSwapchainKHR failed (VkResult -3"));
    CHECK(has("Fullscreen mode Exclusive)"));
}
#else
TEST_CASE("Linux has no such mode: one plain swapchain, never made again for the row") {
    for (int row : {0, 1, 2}) {
        CAPTURE(row);
        fresh({.row = row, .in_front = true});
        CHECK(create_swapchain(1920, 1200));
        present<8>(), present<8>();
        REQUIRE(creates.size() == 1);
        CHECK(creates[0].exclusive == 0);
        CHECK(acquires == 0);
    }
}
#endif
