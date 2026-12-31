"""A program-hook history's new images get their views only when the view was made (vk_draw.cpp; no game, no GPU).

gpu/vk/vk_draw.cpp's history_blend (gfx.programs.blendHistory) and typed_upscale (the upscale fallback) make each
history image's view and use it in the barriers and descriptor sets that follow: a view that was never made is an
invalid descriptor use on main, not a use of a freed view. This cuts both functions out of the source and reads
them for the check: each vkCreateImageView's result is tested, and a failure clears the handle, invalidates the
history's size (and, for typed_upscale, its format) cache so the next call re-creates the image, gives the failed
pair back at once, and stops the function (a failed view is retried at most once per frame).

    python -I -B tests/py/test_vk_create_image_view.py
"""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from tests.py.support import block   # noqa: E402

HISTORY_BLEND = "void history_blend(VkCommandBuffer cmd, Texture* tex, uint32_t level, uint32_t layer, const program_hooks::History& hk) {"
TYPED_UPSCALE = (
    "static bool typed_upscale(VkCommandBuffer cmd, VkImageView input_view, VkImageView output_view,\n"
    "                          Texture* out, uint32_t level, uint64_t key, const char* keys, bool temporal,\n"
    "                          VkImageLayout in_layout) {"
)


def main(argv=None):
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
    need("hi.view[i] = VK_NULL_HANDLE; hi.w = hi.h = 0, hi.failed_frame = texture_frame_no();" in blend,
         "history_blend clears the handle, invalidates the size cache and records the failed frame")
    need("if (hi.failed_frame == texture_frame_no()) return;" in blend,
         "history_blend retries a failed view at most once per frame")
    need("vkDestroyImageView(dev.device, hi.view[j], nullptr)" in blend,
         "history_blend gives the failed pair's views back before their images")
    # (typed_upscale: the history image's view, over the new image)
    need("vkCreateImageView(dev.device, &vc, nullptr, &hist_view) != VK_SUCCESS" in upscale,
         "typed_upscale checks the history image's vkCreateImageView")
    need("hist_view = VK_NULL_HANDLE; hist_w = hist_h = 0, history.format = VK_FORMAT_UNDEFINED;" in upscale,
         "typed_upscale clears the handle, invalidates the size and format caches")
    need("history.failed_frame = texture_frame_no();" in upscale,
         "typed_upscale records the failed frame")
    need("hist = VK_NULL_HANDLE; hist_w = hist_h = 0, history.format = VK_FORMAT_UNDEFINED;" in upscale,
         "typed_upscale's create_image failure clears the cache key too")
    for f in fails:
        print("FAIL: " + f)
    if fails:
        raise SystemExit("test_vk_create_image_view: failed")
    return 0


class VkCreateImageView(unittest.TestCase):
    def test_history_views_checked_and_cleared(self):
        self.assertEqual(main(), 0)


if __name__ == "__main__":
    sys.exit(main())
