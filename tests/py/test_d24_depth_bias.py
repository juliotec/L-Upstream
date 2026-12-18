#!/usr/bin/env python3
"""A D24 depth the device keeps as D32_SFLOAT is biased in D24 units (VK_EXT_depth_bias_control).

On a float depth format the constant bias unit follows the depth's exponent, so the game's D24 units came out
too small (shadow acne). The checks:
- the extension is asked for and kept only with depthBiasControl and leastRepresentableValueForceUnormRepresentation
  (VUID-VkDepthBiasRepresentationInfoEXT-leastRepresentableValueForceUnormRepresentation-08947);
- floatRepresentation and depthBiasExact are never enabled (08948 / 08949: the replay does not use them);
- vkCmdSetDepthBias2EXT is loaded and DynState carries bias_unorm, set only for an NVN D24 on a D32 image;
- the bias is set again when bias_unorm changes, with FORCE_UNORM, and vkCmdSetDepthBias stays the fallback.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))


def read(root, rel):
    with open(os.path.join(root, rel), encoding="utf-8") as f:
        return f.read()


def compiled_bias_check(root):
    """The cut's bias block, compiled and run against command stubs (F3: the text checks alone would pass with the
    forced-unorm representation unlinked). Returns (skip_reason, fail_reason): one of the two is set."""
    root = Path(root)
    cxx = shutil.which("clang++") or shutil.which("g++")
    if not cxx:
        return "no C++ compiler", None
    vh = os.environ.get("LONGSHOT_VULKAN_HEADERS") or os.environ.get("LS_VULKAN_HEADERS")
    if not vh or not (Path(vh) / "vulkan" / "vulkan_core.h").exists():
        return "no Vulkan headers", None
    with tempfile.TemporaryDirectory(prefix="d24bias-") as td:
        td = Path(td)
        cut = td / "cut"   # (the fixture #includes "cut/<name>.inc", the build dir on the path)
        for name in ("d24_bias_tail", "tie_dyn_types"):
            r = subprocess.run([sys.executable, "-I", str(root / "tests" / "tools" / "cuts.py"),
                                "cuts", str(cut), name, "--dir", str(root / "gpu" / "vk" / "tests" / "draw"),
                                "--build", str(td)], capture_output=True, text=True)
            if r.returncode:
                return "the cut %s does not generate: %s" % (name, r.stderr.strip().splitlines()[-1:]), None
        common = ["-std=c++17", "-Wno-everything", "-I" + str(root), "-I" + str(root / "tests" / "support"),
                  "-I" + str(root / "third_party" / "doctest"), "-I" + str(vh), "-I" + str(td)]
        objs = []
        for src, obj in (("gpu/vk/tests/draw/d24_bias_tail.cpp", "main"),
                         ("tests/support/doctest_main.cpp", "doctest_main"),
                         ("tests/support/env_windows.cpp", "env")):
            r = subprocess.run([cxx, "-c"] + common + ["-o", str(td / (obj + ".o")), src],
                                cwd=str(root), capture_output=True, text=True, encoding="utf-8", errors="replace")
            if r.returncode:
                return None, "the cut's check does not compile: " + " ".join(r.stderr.splitlines()[-6:])
            objs.append(td / (obj + ".o"))
        exe = td / ("d24_bias_tail.exe" if os.name == "nt" else "d24_bias_tail")
        r = subprocess.run([cxx] + [str(o) for o in objs] + ["-o", str(exe)],
                           capture_output=True, text=True, encoding="utf-8", errors="replace")
        if r.returncode:
            return None, "the cut's check does not link: " + " ".join(r.stderr.splitlines()[-6:])
        env = dict(os.environ, LS_REPO=str(root), LS_BUILD=str(td))
        r = subprocess.run([str(exe)], capture_output=True, text=True, encoding="utf-8", errors="replace",
                           env=env, timeout=120)
        if r.returncode:
            return None, "the cut's check failed: " + " ".join(r.stdout.splitlines()[-12:])
    return None, None


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--source", default=os.path.dirname(os.path.dirname(HERE)), help="the repository root to check")
    a = ap.parse_args(argv)
    loader = read(a.source, "gpu/vk/vk_loader.h")
    internal = read(a.source, "gpu/vk/vk_internal.h")
    main_cpp = read(a.source, "gpu/vk/vk_main.cpp")
    draw = read(a.source, "gpu/vk/vk_draw.cpp")
    fails = []

    def check(ok, what):
        print(("ok   " if ok else "FAIL ") + what)
        if not ok:
            fails.append(what)

    check("X(vkCmdSetDepthBias2EXT)" in loader, "vk_loader.h loads vkCmdSetDepthBias2EXT")
    check(re.search(r"\bdepth_bias_control = false", internal) is not None, "Device has depth_bias_control")
    check("optional(VK_EXT_DEPTH_BIAS_CONTROL_EXTENSION_NAME, dev.depth_bias_control);" in main_cpp,
          "create_device asks for VK_EXT_depth_bias_control")
    check("if (dev.depth_bias_control) *tail = &dbc" in main_cpp, "its features are queried and enabled")
    m = re.search(r"dev\.depth_bias_control = dev\.depth_bias_control && dbc\.depthBiasControl &&\s*"
                  r"dbc\.leastRepresentableValueForceUnormRepresentation;", main_cpp)
    check(m is not None, "kept only with depthBiasControl and leastRepresentableValueForceUnormRepresentation (08947)")
    check("dbc.floatRepresentation = VK_FALSE, dbc.depthBiasExact = VK_FALSE;" in main_cpp,
          "floatRepresentation and depthBiasExact are not enabled (08948, 08949)")
    q = main_cpp.find("vkGetPhysicalDeviceFeatures2(dev.physical, &f);")
    check(m is not None and q >= 0 and m.start() > q, "the features are trimmed after they are queried")

    ds = re.search(r"struct DynState \{(.*?)\n\};", draw, re.S)
    check(ds is not None and re.search(r"VkBool32 bias_unorm;", ds.group(1)) is not None, "DynState has bias_unorm")
    s = re.search(r"d\.bias_unorm = (.*?);", draw, re.S)
    body = s.group(1) if s else ""
    check(all(k in body for k in ("dev.depth_bias_control", "NVN_FORMAT_DEPTH24", "NVN_FORMAT_DEPTH24_STENCIL8",
                                  "VK_FORMAT_D32_SFLOAT", "VK_FORMAT_D32_SFLOAT_S8_UINT")),
          "bias_unorm only for an NVN D24 kept as D32, on a device with the extension")
    check("if (DYN_CHANGED(bias) || DYN_CHANGED(bias_unorm))" in draw, "the bias is set again when its unit changes")
    # (F1: the key the fast path compares must carry the depth's NVN format, or a native D32F draw and a D24-as-D32 draw
    # with the same depth_format share the cached bias unit)
    kp = re.search(r"const bool d24_as_d32 = at\.depth && \(at\.depth->nvn_format == NVN_FORMAT_DEPTH24 \|\|\s*"
                   r"at\.depth->nvn_format == NVN_FORMAT_DEPTH24_STENCIL8\);", draw)
    check(kp is not None and "up[14] = (at.depth != nullptr) | (d24_as_d32 ? 2u : 0u);" in draw,
          "the dynamic-state key packs the depth's NVN format (a D24-as-D32 and a native D32F do not compare equal)")
    blk = re.search(r"if \(DYN_CHANGED\(bias\) \|\| DYN_CHANGED\(bias_unorm\)\) \{(.*?)\n    \}\n", draw, re.S)
    b = blk.group(1) if blk else ""
    check("if (d.bias_unorm && dev.depth_bias_control && vkCmdSetDepthBias2EXT)" in b and "vkCmdSetDepthBias2EXT(cmd, &bi);" in b,
          "vkCmdSetDepthBias2EXT only for a bias in D24 units")
    check("rep.depthBiasRepresentation = VK_DEPTH_BIAS_REPRESENTATION_LEAST_REPRESENTABLE_VALUE_FORCE_UNORM_EXT;" in b and
          "FORMAT_EXT" not in b, "FORCE_UNORM there; every other bias keeps the plain call")
    check(re.search(r"\} else\s*vkCmdSetDepthBias\(cmd, d\.bias\[0\], d\.bias\[1\], d\.bias\[2\]\);", b) is not None,
          "vkCmdSetDepthBias for every other bias, with or without the extension")
    # VUID-vkCmdSetDepthBias-depthBiasClamp-00790 / VUID-VkDepthBiasInfoEXT-depthBiasClamp-08950: 0 without the feature
    check("dev.depth_bias_clamp = f.features.depthBiasClamp == VK_TRUE;" in main_cpp,
          "the depthBiasClamp feature is read from the enabled features")
    sb = draw.find("d.bias[1] = s.poly_offset[2]")
    zb = draw.find("if (!dev.depth_bias_clamp) d.bias[1] = 0.0f;")
    check(sb >= 0 and zb > sb and zb < draw.find("if (DYN_CHANGED(bias)"),
          "the game's bias clamp is 0 on a device without depthBiasClamp (00790, 08950)")

    # (F3: the text checks above prove the shape of the code; the cut's check proves it behaves. It compiles the bias
    # block from the source and runs it against command stubs, so a bias that would reach Vulkan without the
    # forced-unorm representation fails here, not in the game.)
    skip, fail = compiled_bias_check(a.source)
    if skip:
        print("skip  the cut's bias check: " + skip)
    elif fail:
        fails.append(fail)

    if fails:
        print("%d check(s) failed" % len(fails))
        return 1
    print("all checks passed")
    return 0


class D24DepthBias(unittest.TestCase):
    def test_d24_depth_bias(self):
        self.assertEqual(main([]), 0)


if __name__ == "__main__":
    sys.exit(main())
