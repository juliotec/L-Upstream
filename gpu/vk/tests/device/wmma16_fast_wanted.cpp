// Single 16x16x16 K=16 WMMA multiply (mma_wmma16_fast) defaults on for AMD RDNA 3/3.5/4 on AMD's Windows LLPC driver
// and off elsewhere, with RX_VK_MMA_WMMA16_FAST overriding both ways.
// vk_coopmat.cpp wmma16_fast_wanted over the real device_policy() on made-up PCs.
#include "check.h"
#include "source_text.h"
#include "device_policy.h"
using namespace mkwvk;
#include "cut/wmma16_fast_wanted.inc"

TEST_CASE("WMMA16 fast K=16 default policy and RX_VK_MMA_WMMA16_FAST overrides") {
    struct C { const char* name; uint32_t vendor, device; VkDriverId driver; bool windows; const char* info; const char* env; bool want; };
    const auto AMD = VK_DRIVER_ID_AMD_PROPRIETARY, RADV = VK_DRIVER_ID_MESA_RADV, NV = VK_DRIVER_ID_NVIDIA_PROPRIETARY;
    const C cases[] = {
        {"Radeon 860M (RDNA 3.5), AMD Windows LLPC", 0x1002, 0x1114, AMD, true, "26.11.2 (LLPC)", nullptr, true},
        {"RX 7900 XTX (RDNA 3), AMD Windows LLPC", 0x1002, 0x744C, AMD, true, "26.11.2 (LLPC)", nullptr, true},
        {"Radeon 860M, AMD Windows, null driver_info", 0x1002, 0x1114, AMD, true, nullptr, nullptr, false},
        {"Radeon 860M, AMD Windows, proprietary compiler", 0x1002, 0x1114, AMD, true, "26.10.1 (AMD proprietary shader compiler)", nullptr, false},
        {"Radeon 860M, AMD Windows LLPC, switch empty", 0x1002, 0x1114, AMD, true, "26.11.2 (LLPC)", "", true},
        {"Radeon 860M, AMD Windows LLPC, switch 0", 0x1002, 0x1114, AMD, true, "26.11.2 (LLPC)", "0", false},
        {"Radeon 860M, AMD Windows LLPC, switch off", 0x1002, 0x1114, AMD, true, "26.11.2 (LLPC)", "off", false},
        {"RX 9070 XT (RDNA 4), AMD Windows LLPC", 0x1002, 0x7550, AMD, true, "26.10.1 (LLPC)", nullptr, true},
        {"Radeon AI PRO R9700 (RDNA 4), AMD Windows LLPC", 0x1002, 0x7551, AMD, true, "26.10.1 (LLPC)", nullptr, true},
        {"Radeon AI PRO R9700, AMD Linux AMDGPU-PRO", 0x1002, 0x7551, AMD, false, "26.10.1 (LLPC)", nullptr, false},
        {"RX 9070 XT (RDNA 4), RADV", 0x1002, 0x7550, RADV, false, "Mesa 26.2.6", nullptr, false},
        {"RX 9070 XT (RDNA 4), RADV, switch 1", 0x1002, 0x7550, RADV, false, "Mesa 26.2.6", "1", true},
        {"RX 6700 XT (RDNA 2), AMD Windows LLPC", 0x1002, 0x73DF, AMD, true, "26.11.2 (LLPC)", nullptr, false},
        {"RX 6700 XT (RDNA 2), AMD Windows proprietary", 0x1002, 0x73DF, AMD, true, "26.10.1 (AMD proprietary shader compiler)", nullptr, false},
        {"RX 5700 (RDNA 1), AMD Windows LLPC", 0x1002, 0x731F, AMD, true, "26.11.2 (LLPC)", nullptr, false},
        {"RTX 3090, NVIDIA Linux", 0x10DE, 0x2204, NV, false, "590.0", nullptr, false},
    };
    for (const C& c : cases) {
        CAPTURE(c.name);
        DeviceFacts f;
        f.vendor_id = c.vendor, f.device_id = c.device, f.driver_id = c.driver;
        f.windows = c.windows, f.driver_info = c.info;
        f.device_name = "";
        const DevicePolicy p = device_policy(f);
        CHECK(wmma16_fast_wanted(p.mma_wmma16_fast, c.env) == c.want);
        if (!c.env && c.info) {
            std::string all;
            device_policy_log(p, f, [&](const char* line) { all += line, all += "\n"; });
            CHECK(src_has(all, std::string(" mma_wmma16_fast=") + (c.want ? "1" : "0")));
        }
    }
}
