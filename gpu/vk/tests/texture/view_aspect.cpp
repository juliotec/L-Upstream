// The plane of a depth-stencil texture a view reads (vk_texture.cpp, cut): the depth, the stencil where the view asks for it, both
// as an attachment; a texture of one plane is never read by the other.
#include "check.h"

enum VkImageAspectFlags { VK_IMAGE_ASPECT_COLOR_BIT = 1, VK_IMAGE_ASPECT_DEPTH_BIT = 2, VK_IMAGE_ASPECT_STENCIL_BIT = 4, kBoth = 6 };
enum class ViewUse { Sample, Storage, Attachment };
struct nvn_view { bool stencil; };

static VkImageAspectFlags aspect_of(VkImageAspectFlags image, ViewUse use, const nvn_view* v) {
    struct { VkImageAspectFlags aspect; } x{image}, *tex = &x;
#include "cut/tex_view_aspect.inc"
    return aspect;
}

TEST_CASE("the plane a view reads") {
    const nvn_view depth{false}, stencil{true};
    CHECK(aspect_of(kBoth, ViewUse::Sample, nullptr) == VK_IMAGE_ASPECT_DEPTH_BIT);
    CHECK(aspect_of(kBoth, ViewUse::Sample, &depth) == VK_IMAGE_ASPECT_DEPTH_BIT);
    CHECK(aspect_of(kBoth, ViewUse::Sample, &stencil) == VK_IMAGE_ASPECT_STENCIL_BIT);
    CHECK(aspect_of(kBoth, ViewUse::Attachment, &stencil) == kBoth);
    CHECK(aspect_of(VK_IMAGE_ASPECT_DEPTH_BIT, ViewUse::Sample, &stencil) == VK_IMAGE_ASPECT_DEPTH_BIT);
    CHECK(aspect_of(VK_IMAGE_ASPECT_COLOR_BIT, ViewUse::Sample, &stencil) == VK_IMAGE_ASPECT_COLOR_BIT);
}
