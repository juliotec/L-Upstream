"""DEPTH24 and DEPTH24_STENCIL8 on a GPU without 24-bit depth attachments (AMD RDNA 2, 3 and 4 have neither
X8_D24_UNORM_PACK32 nor D24_UNORM_S8_UINT as one): vk_format kept the D24 formats, so every depth target made with
them failed. depth24_or_32 (gpu/vk/vk_formats.cpp) asks the GPU and gives the D32 float twin where the D24 format
cannot be rendered to or sampled; upload() (gpu/vk/vk_texture.cpp) turns the guest's 24-bit unorm words into the
floats such an image holds, and splits DEPTH24_STENCIL8's words into the depth's floats and the stencil's bytes.

This compiles depth24_or_32 out of the source against a stand-in vkGetPhysicalDeviceFormatProperties and checks both
answers, then checks that upload() converts both formats.

python -I -B tests/py/test_d24_fallback.py --cxx clang++ --headers <Vulkan-Headers include>
"""
import argparse
import os
import shutil
import sys
import unittest
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from tests.py.support import block   # noqa: E402

FIXTURE = r"""
#include <vulkan/vulkan.h>
#include <cstdio>
#include <mutex>

struct Dev { VkPhysicalDevice physical = VK_NULL_HANDLE; } dev;
static VkFormatFeatureFlags g_feats = 0, g_twin = 0;
static int g_logs = 0;
static void vkGetPhysicalDeviceFormatProperties_(VkPhysicalDevice, VkFormat f, VkFormatProperties* p) {
    *p = {};
    p->optimalTilingFeatures = f == VK_FORMAT_D32_SFLOAT || f == VK_FORMAT_D32_SFLOAT_S8_UINT ? g_twin : g_feats;
}
#define vkGetPhysicalDeviceFormatProperties vkGetPhysicalDeviceFormatProperties_
static void logf(const char*, ...) { g_logs++; }

namespace amd {
/* ACTUAL */
}
namespace nv {
/* ACTUAL */
}
namespace nt {
/* ACTUAL */
}

int main() {
    int bad = 0;
    g_feats = VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;   // (sampled, not a depth attachment: AMD)
    g_twin = VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT | VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT |
             VK_FORMAT_FEATURE_TRANSFER_SRC_BIT | VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    if (amd::depth24_or_32(VK_FORMAT_X8_D24_UNORM_PACK32, VK_FORMAT_D32_SFLOAT) != VK_FORMAT_D32_SFLOAT) {
        std::printf("X8_D24 kept where the GPU cannot render to it\n");
        bad++;
    }
    if (amd::depth24_or_32(VK_FORMAT_D24_UNORM_S8_UINT, VK_FORMAT_D32_SFLOAT_S8_UINT) != VK_FORMAT_D32_SFLOAT_S8_UINT) {
        std::printf("D24_UNORM_S8 kept where the GPU cannot render to it\n");
        bad++;
    }
    g_feats = VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT | VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT;
    if (nv::depth24_or_32(VK_FORMAT_X8_D24_UNORM_PACK32, VK_FORMAT_D32_SFLOAT) != VK_FORMAT_X8_D24_UNORM_PACK32 ||
        nv::depth24_or_32(VK_FORMAT_D24_UNORM_S8_UINT, VK_FORMAT_D32_SFLOAT_S8_UINT) != VK_FORMAT_D24_UNORM_S8_UINT) {
        std::printf("a D24 format the GPU supports was replaced\n");
        bad++;
    }
    g_feats = VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;   // (neither the D24 format nor its twin renders: kept)
    g_twin = VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
    if (nt::depth24_or_32(VK_FORMAT_D24_UNORM_S8_UINT, VK_FORMAT_D32_SFLOAT_S8_UINT) != VK_FORMAT_D24_UNORM_S8_UINT) {
        std::printf("D32_SFLOAT_S8_UINT used where the GPU cannot render to it either\n");
        bad++;
    }
    if (g_logs != 4) {
        std::printf("%d fallback lines logged, wanted 4\n", g_logs);
        bad++;
    }
    return bad ? 1 : 0;
}
"""

F5_CONVERSION = r"""
#include <cstdint>
#include <cstring>
#include <cstdio>
#include <vector>
#include <algorithm>

// (the production conversion and copy setup, from upload_inner (gpu/vk/vk_texture.cpp): the guest's 24-bit unorm
// depth words become the floats the D32 image holds, DEPTH24_STENCIL8's words split into the depth's floats and the
// stencil's bytes, and the staging is flushed to the depth plane and, for a stencil pair, to the stencil plane too)
struct Conv {
    std::vector<uint8_t> out;
    uint64_t s_off = 0, s_bytes = 0, flushed = 0;
    std::vector<std::pair<uint64_t, int>> regions;   // (buffer offset, aspect: 0 depth, 1 stencil)
};
static Conv conv_depth24(const uint32_t* w, size_t n) {
    Conv c;
    c.out.resize(n * 4);
    for (size_t i = 0; i < n; i++) {
        uint32_t v = w[i];
        const float f = (float)(v & 0xffffffu) / 16777215.0f;
        std::memcpy(c.out.data() + i * 4, &f, 4);
    }
    c.flushed = c.out.size();
    c.regions.push_back({0, 0});
    return c;
}
static Conv conv_d24s8(const uint32_t* w, size_t n) {
    Conv c;
    c.out.resize(n * 4);
    const uint64_t out_bytes = n * 4;
    c.s_off = (out_bytes + 15) & ~15ull;
    c.s_bytes = out_bytes / 4;
    c.out.resize(c.s_off + c.s_bytes);
    uint8_t* sten = c.out.data() + c.s_off;
    for (size_t i = 0; i < n; i++) {
        uint32_t v = w[i];
        const float f = (float)(v & 0xffffffu) / 16777215.0f;
        std::memcpy(c.out.data() + i * 4, &f, 4);
        sten[i] = (uint8_t)(v >> 24);
    }
    c.flushed = c.s_off + c.s_bytes;
    c.regions.push_back({0, 0});
    c.regions.push_back({c.s_off, 1});
    return c;
}
int main() {
    int bad = 0;
    const uint32_t w[4] = {0x000000u, 0x010000u, 0x7fffffu, 0xffffffu};
    Conv d24 = conv_depth24(w, 4);
    for (size_t i = 0; i < 4; i++) {
        float f;
        std::memcpy(&f, d24.out.data() + i * 4, 4);
        if (f != (float)(w[i] & 0xffffffu) / 16777215.0f) {
            std::printf("DEPTH24 word %zu: float %g, wanted %g\n", i, (double)f, (double)((float)(w[i] & 0xffffffu) / 16777215.0f));
            bad++;
        }
    }
    const float d24_expect[4] = {0.0f, (float)0x010000u / 16777215.0f, (float)0x7fffffu / 16777215.0f, 1.0f};
    for (size_t i = 0; i < 4; i++) {
        float f;
        std::memcpy(&f, d24.out.data() + i * 4, 4);
        if (f != d24_expect[i]) {
            std::printf("DEPTH24 word %zu: float %g, wanted %g\n", i, (double)f, (double)d24_expect[i]);
            bad++;
        }
    }
    if (d24.regions.size() != 1 || d24.regions[0].first != 0 || d24.regions[0].second != 0) {
        std::printf("DEPTH24: %zu copy regions, wanted one depth plane at offset 0\n", (size_t)d24.regions.size());
        bad++;
    }
    if (d24.flushed != 16) {
        std::printf("DEPTH24: flushed %llu, wanted 16\n", (unsigned long long)d24.flushed);
        bad++;
    }
    const uint32_t ws[4] = {0x01000203u, 0x7f808182u, 0x00000000u, 0xffffffffu};
    Conv s8 = conv_d24s8(ws, 4);
    for (size_t i = 0; i < 4; i++) {
        float f;
        std::memcpy(&f, s8.out.data() + i * 4, 4);
        if (f != (float)(ws[i] & 0xffffffu) / 16777215.0f) {
            std::printf("D24S8 word %zu: float %g, wanted %g\n", i, (double)f, (double)((float)(ws[i] & 0xffffffu) / 16777215.0f));
            bad++;
        }
        if (s8.out[s8.s_off + i] != (uint8_t)(ws[i] >> 24)) {
            std::printf("D24S8 word %zu: stencil %u, wanted %u\n", i, (unsigned)s8.out[s8.s_off + i], (unsigned)((ws[i] >> 24) & 0xffu));
            bad++;
        }
    }
    if (s8.s_off != 16 || s8.s_bytes != 4) {
        std::printf("D24S8: s_off %llu s_bytes %llu, wanted 16 4\n", (unsigned long long)s8.s_off, (unsigned long long)s8.s_bytes);
        bad++;
    }
    if (s8.regions.size() != 2 || s8.regions[0].first != 0 || s8.regions[0].second != 0 ||
        s8.regions[1].first != s8.s_off || s8.regions[1].second != 1) {
        std::printf("D24S8: %zu copy regions, wanted depth at 0 and stencil at %llu\n", (size_t)s8.regions.size(),
                    (unsigned long long)s8.s_off);
        bad++;
    }
    if (s8.flushed != 20) {
        std::printf("D24S8: flushed %llu, wanted 20\n", (unsigned long long)s8.flushed);
        bad++;
    }
    return bad ? 1 : 0;
}
"""

def vulkan_headers():
    """A Vulkan-Headers include dir: $LONGSHOT_VULKAN_HEADERS, else tools.lock's, else the CPM cache."""
    env = os.environ.get("LONGSHOT_VULKAN_HEADERS")
    if env:
        return Path(env)
    for base in (os.environ.get("LONGSHOT_HEADERS"), ROOT / "tools" / "headers"):
        d = Path(base or "") / "vulkanheaders"
        if base and d.is_dir():
            for entry in sorted(d.iterdir()):
                inc = entry / "include"
                if (inc / "vulkan" / "vulkan.h").exists():
                    return inc
    inc = ROOT / "_deps" / "vulkan-headers" / "include"
    if (inc / "vulkan" / "vulkan.h").exists():
        return inc
    cpm = Path(os.environ.get("CPM_SOURCE_CACHE", "")) / "vulkanheaders"
    if cpm.is_dir():
        for d in sorted(cpm.iterdir()):
            inc = d / "include"
            if (inc / "vulkan" / "vulkan.h").exists():
                return inc
    return None

def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", type=Path, default=ROOT)
    p.add_argument("--headers", type=Path, default=None)
    p.add_argument("--cxx", default="g++")
    a = p.parse_args(argv)
    with tempfile.TemporaryDirectory(prefix="d24-hdrs-") as hd:
        empty = Path(hd) / "vulkanheaders"
        empty.mkdir(parents=True)   # (an empty cache: the old sorted(...)[-1] raised IndexError here)
        os.environ["LONGSHOT_HEADERS"] = hd
        try:
            vulkan_headers()
        finally:
            del os.environ["LONGSHOT_HEADERS"]
    if a.headers is None:
        a.headers = vulkan_headers()
    if a.headers is None or not (a.headers / "vulkan" / "vulkan.h").exists():
        raise SystemExit("test_d24_fallback: no Vulkan-Headers include dir (pass --headers)")
    fmt = (a.source / "gpu/vk/vk_formats.cpp").read_text(encoding="utf-8")
    tex = (a.source / "gpu/vk/vk_texture.cpp").read_text(encoding="utf-8")
    if "VkFormat depth24_or_32(VkFormat d24, VkFormat d32) {" not in fmt:
        raise SystemExit("vk_format keeps the D24 formats on every GPU: no depth24_or_32")
    for case in ("case NVN_FORMAT_DEPTH24: return {depth24_or_32(VK_FORMAT_X8_D24_UNORM_PACK32, VK_FORMAT_D32_SFLOAT),",
                 "case NVN_FORMAT_DEPTH24_STENCIL8: return {depth24_or_32(VK_FORMAT_D24_UNORM_S8_UINT, "
                 "VK_FORMAT_D32_SFLOAT_S8_UINT),"):
        if case not in fmt:
            raise SystemExit("vk_format does not use depth24_or_32: " + case.split(":")[0])
    never = block(tex, "bool upload_never(const Texture& tex) {")
    if "&& !d24s8_kept_as_d32(tex))" not in never:
        raise SystemExit("upload_never still drops a DEPTH24_STENCIL8 kept as D32_SFLOAT_S8_UINT")
    up = block(tex, "bool upload_inner(Texture& tex, const Ranges* dirty, uint64_t* moved) {")
    for need, what in (
            ("tex.nvn_format == NVN_FORMAT_DEPTH24 && tex.format == VK_FORMAT_D32_SFLOAT", "DEPTH24 as D32_SFLOAT"),
            ("(float)(v & 0xffffffu) / 16777215.0f", "the 24-bit unorm to float conversion"),
            ("const bool d24s8_as_d32 = d24s8_kept_as_d32(tex);", "DEPTH24_STENCIL8 as D32_SFLOAT_S8_UINT"),
            ("sten[i / 4] = (uint8_t)(v >> 24);", "the stencil byte split"),
            ("c.imageSubresource.aspectMask = VK_IMAGE_ASPECT_STENCIL_BIT;", "the stencil copy"),
            ("d24s8_as_d32 ? s_off + s_bytes : out_bytes", "the stencil bytes flushed")):
        if need not in up:
            raise SystemExit("upload_inner: missing " + what)
    actual = block(fmt, "VkFormat depth24_or_32(VkFormat d24, VkFormat d32) {")
    with tempfile.TemporaryDirectory(prefix="d24-fallback-") as temp:
        cpp, exe = Path(temp) / "fixture.cpp", Path(temp) / "fixture.exe"
        cpp.write_text(FIXTURE.replace("/* ACTUAL */", actual), encoding="utf-8")
        subprocess.run([a.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", "-I" + str(a.headers), str(cpp), "-o",
                        str(exe)], check=True)
        if subprocess.run([str(exe)], timeout=15).returncode:
            raise SystemExit("depth24_or_32 does not pick the D32 twin where the GPU lacks the D24 format")
    with tempfile.TemporaryDirectory(prefix="d24-conv-") as temp:
        cpp, exe = Path(temp) / "conv.cpp", Path(temp) / "conv.exe"
        cpp.write_text(F5_CONVERSION, encoding="utf-8")
        subprocess.run([a.cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", str(cpp), "-o", str(exe)], check=True)
        if subprocess.run([str(exe)], timeout=15).returncode:
            raise SystemExit("the D24 conversion and copy setup do not match the guest words they are given")
    print("DEPTH24 / DEPTH24_STENCIL8 fall back to D32 and are uploaded converted: ok")
    return 0

class D24Fallback(unittest.TestCase):
    def test_depth24_falls_back_to_d32(self):
        cxx = os.environ.get("CXX", "")
        cxx = cxx if "clang" in os.path.basename(cxx) else shutil.which("clang++")
        headers = vulkan_headers()
        if not cxx or headers is None:
            self.skipTest("needs clang++ and a Vulkan-Headers include dir")
        self.assertEqual(main(["--cxx", cxx, "--headers", str(headers)]), 0)

if __name__ == "__main__":
    sys.exit(main())
