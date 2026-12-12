"""A program-hook history's new images get their views only when the view was made (vk_draw.cpp; no game, no GPU).

gpu/vk/vk_draw.cpp's history_blend and typed_upscale (gfx.programs.blendHistory's helper) make each history image's
view without checking vkCreateImageView's result: on failure the handle holds the driver's garbage and the barriers
and descriptor sets that use it read a view that was never made. This cuts both functions out of the source and reads
them for the check: each vkCreateImageView's result is tested, and a failure clears the handle, invalidates the
history's size (and, for typed_upscale, its format) cache so the next call re-creates the image, and stops the
function.

    python -I -B tests/py/test_vk_create_image_view.py [--cxx g++]
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import shutil
import unittest
import tempfile

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from tests.py.support import block   # noqa: E402

HISTORY_BLEND = "void history_blend(VkCommandBuffer cmd, Texture* tex, uint32_t level, uint32_t layer, const program_hooks::History& hk) {"
TYPED_UPSCALE = (
    "static bool typed_upscale(VkCommandBuffer cmd, VkImageView input_view, VkImageView output_view,\n"
    "                          Texture* out, uint32_t level, uint64_t key, const char* keys, bool temporal) {"
)


def cxx_command(name):
    """A C++ compiler: the named command, else $CXX, else g++, else clang++"""
    if name:
        return [name]
    env = os.environ.get("CXX")
    if env:
        return [env]
    for cand in ("g++", "clang++"):
        found = shutil.which(cand)
        if found:
            return [found]
    return []


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--cxx", help="the C++ compiler (a command with flags too); default $CXX, else g++, else clang++")
    a = p.parse_args(argv)
    cxx = cxx_command(a.cxx)
    if not cxx:
        raise SystemExit("test_vk_create_image_view: no C++ compiler (--cxx, CXX, g++ or clang++)")
    src = (ROOT / "gpu" / "vk" / "vk_draw.cpp").read_text(encoding="utf-8")
    blend = block(src, HISTORY_BLEND)
    upscale = block(src, TYPED_UPSCALE)
    fails = []

    def need(cond, what):
        if not cond:
            fails.append(what)

    # (history_blend: the history image's view, over the pair's new image)
    need("vkCreateImageView(dev.device, &vc, nullptr, &hi.view[i]) != VK_SUCCESS" in blend,
         "history_blend checks the history image's vkCreateImageView")
    need("hi.view[i] = VK_NULL_HANDLE; hi.w = hi.h = 0; return;" in blend,
         "history_blend clears the handle, invalidates the size cache and stops")
    # (typed_upscale: the history image's view, over the new image)
    need("vkCreateImageView(dev.device, &vc, nullptr, &hist_view) != VK_SUCCESS" in upscale,
         "typed_upscale checks the history image's vkCreateImageView")
    need("hist_view = VK_NULL_HANDLE; hist_w = hist_h = 0, history.format = VK_FORMAT_UNDEFINED; return false;" in upscale,
         "typed_upscale clears the handle, invalidates the size and format caches and stops")
    for f in fails:
        print("FAIL: " + f)
    if fails:
        raise SystemExit("test_vk_create_image_view: failed")
    with tempfile.TemporaryDirectory(prefix="vk-create-image-view-") as temp:
        d = Path(temp)
        (d / "cut.inc").write_text("// (the two functions' bodies, read above for the check)\n", encoding="utf-8")
        exe = d / ("view.exe" if os.name == "nt" else "view")
        subprocess.run([*cxx, "-std=c++20", "-O1", "-Wall", "-Wextra", '-DCUT="%s"' % (d / "cut.inc"),
                        str(ROOT / "tests" / "test_vk_create_image_view.cpp"), "-o", str(exe)], check=True)
        result = subprocess.run([str(exe)], capture_output=True, text=True)
        print(result.stdout, end="")
        if result.returncode:
            raise SystemExit("test_vk_create_image_view: failed")
    return 0


class VkCreateImageView(unittest.TestCase):
    def test_history_views_checked_and_cleared(self):
        cxx = cxx_command(os.environ.get("CXX", ""))
        if not cxx:
            self.skipTest("needs a C++ compiler (g++ or clang++)")
        self.assertEqual(main(["--cxx", cxx[0]]), 0)


if __name__ == "__main__":
    sys.exit(main())
