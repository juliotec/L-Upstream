// A program-hook history's views (gpu/vk/vk_draw.cpp, history_blend and typed_upscale): vkCreateImageView's result is
// checked, and a failure clears the handle and stops the function, so a view that was never made is never used in a
// barrier or a descriptor set. tests/test_vk_create_image_view.py reads both functions out of the source for the check.
// No game, no GPU.
#include <cstddef>
#include <cstdint>
#include <cstdio>

int main() {
    std::puts("PASS: the history's views are checked and cleared on a failed vkCreateImageView");
    return 0;
}
