// The eyes' images and their views (vk_stereo.cpp, compiled whole), on a driver that only counts. A correct run: every view the
// renderer makes of an eye's image is of layer 0, the left's, and has a twin of the same kind on layer 1 in right_views; a view of
// any other image is made as it was asked for; and what is destroyed takes its twin with it.
#include "check.h"
#include <map>
#include <string>
#include <vector>
#include "cut/eye_pictures_header.inc"

namespace lsvk {
constexpr int log_warn = 1;
void logf(const char*, ...) {}
void logf_at(int, const char*, ...) {}
void game_size(float, uint32_t& w, uint32_t& h) { w = 2064, h = 2208; }
void upscale_input_largest(uint32_t, uint32_t, bool, uint32_t& w, uint32_t& h) { w = 1552, h = 1656; }
}  // namespace lsvk
namespace {
std::map<uint64_t, VkImageViewCreateInfo> views;   // (the driver's, alive)
uint64_t next_view = 0x100;
int refuse_layer = -1;   // (no view of this layer is made)
VkResult VKAPI_CALL driver_creates(VkDevice, const VkImageViewCreateInfo* ci, const VkAllocationCallbacks*, VkImageView* out) {
    if ((int)ci->subresourceRange.baseArrayLayer == refuse_layer) return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    views[++next_view] = *ci;
    return *out = (VkImageView)next_view, VK_SUCCESS;
}
void VKAPI_CALL driver_destroys(VkDevice, VkImageView v, const VkAllocationCallbacks*) {
    if (v) CHECK_MESSAGE(views.erase((uint64_t)v) == 1, "a view destroyed that is not alive");
}
}  // namespace
namespace vkx {
PFN_vkCreateImageView vkCreateImageView = driver_creates;
PFN_vkDestroyImageView vkDestroyImageView = driver_destroys;
}
#include "cut/eye_pictures.inc"

using namespace lsvk;
using Found = rec::ViewTable::Found;
namespace {
const VkImage kEyes = (VkImage)0x11, kOther = (VkImage)0x22;
VkImageViewCreateInfo view_of(VkImage image, uint32_t layers = 1) {
    VkImageViewCreateInfo ci{};
    ci.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, ci.image = image, ci.viewType = VK_IMAGE_VIEW_TYPE_2D, ci.format = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
    ci.subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 2, 1, 0, layers};
    return ci;
}
VkImageView make(const VkImageViewCreateInfo& ci) {
    VkImageView v = VK_NULL_HANDLE;
    REQUIRE(::vkx::vkCreateImageView(nullptr, &ci, nullptr, &v) == VK_SUCCESS);
    return v;
}
void begin() {
    stereo::start();
    refuse_layer = -1;
    stereo::image_made(kEyes, 2), stereo::image_made(kOther, 1);
}
VkImageCreateInfo target(uint32_t w, uint32_t h) {
    VkImageCreateInfo ci{};
    ci.imageType = VK_IMAGE_TYPE_2D, ci.format = VK_FORMAT_B10G11R11_UFLOAT_PACK32, ci.extent = {w, h, 1};
    ci.mipLevels = ci.arrayLayers = 1, ci.samples = VK_SAMPLE_COUNT_1_BIT;
    return ci;
}
}  // namespace

TEST_CASE("off until started: the driver's own calls, no table") {   // (first: a start lasts for the run)
    CHECK(!stereo::on());
    CHECK(::vkx::vkCreateImageView == driver_creates);
    CHECK(::vkx::vkDestroyImageView == driver_destroys);
    CHECK(stereo::right_views == nullptr);
    CHECK(stereo::apart() == stereo::Apart{});
    CHECK_MESSAGE(stereo::eyes_of(target(2064, 2208), true, false) == 1, "the picture itself: one layer");
}
TEST_CASE("a view of an eyes' image has its twin on the right eye's layer, and takes it along") {
    begin();
    for (const uint32_t layers : {1u, (uint32_t)VK_REMAINING_ARRAY_LAYERS}) {
        const size_t before = views.size();
        const VkImageView left = make(view_of(kEyes, layers));
        uint64_t right = 0;
        REQUIRE(stereo::right_views->find((uint64_t)left, right) == Found::twin);
        REQUIRE(views.size() == before + 2);
        const VkImageViewCreateInfo l = views.at((uint64_t)left), r = views.at(right);
        CHECK_MESSAGE((l.subresourceRange.baseArrayLayer == 0 && l.subresourceRange.layerCount == 1), "the left's: layer 0 alone, asked for ", layers);
        CHECK_MESSAGE((r.subresourceRange.baseArrayLayer == 1 && r.subresourceRange.layerCount == 1), "the right's: layer 1 alone, asked for ", layers);
        CHECK((r.image == kEyes && r.format == l.format && r.viewType == l.viewType && r.subresourceRange.baseMipLevel == 2));
        ::vkx::vkDestroyImageView(nullptr, left, nullptr);
        CHECK_MESSAGE(views.size() == before, "both are gone");
        CHECK(stereo::right_views->find((uint64_t)left, right) == Found::nothing);
    }
}
TEST_CASE("a view of any other image is made as it was asked for") {
    begin();
    for (const uint32_t layers : {1u, 6u}) {
        const size_t before = views.size();
        const VkImageView v = make(view_of(kOther, layers));
        uint64_t right = 0;
        CHECK(views.at((uint64_t)v).subresourceRange.layerCount == layers);
        CHECK_MESSAGE(views.size() == before + 1, "no second view beside it, of layers ", layers);
        CHECK(stereo::right_views->find((uint64_t)v, right) == Found::nothing);
        ::vkx::vkDestroyImageView(nullptr, v, nullptr);
        CHECK(!views.count((uint64_t)v));
    }
    ::vkx::vkDestroyImageView(nullptr, VK_NULL_HANDLE, nullptr);   // (as Vulkan allows)
}
TEST_CASE("an image that is gone: its handle is another image's, with no second layer") {
    begin();
    stereo::image_gone(kEyes);
    const size_t before = views.size();
    const VkImageView v = make(view_of(kEyes));
    CHECK(views.size() == before + 1);
    ::vkx::vkDestroyImageView(nullptr, v, nullptr);
}
TEST_CASE("no twin to be had: the left's view stands, and is known to have none") {
    begin();
    refuse_layer = 1;
    const VkImageView v = make(view_of(kEyes));
    uint64_t right = 0;
    CHECK(stereo::right_views->find((uint64_t)v, right) == Found::no_twin);
    ::vkx::vkDestroyImageView(nullptr, v, nullptr);
    refuse_layer = 0;
    VkImageView none = VK_NULL_HANDLE;
    const VkImageViewCreateInfo ci = view_of(kEyes);
    CHECK_MESSAGE(::vkx::vkCreateImageView(nullptr, &ci, nullptr, &none) == VK_ERROR_OUT_OF_DEVICE_MEMORY, "the left's refused: said so");
}
TEST_CASE("which images are made with a second layer") {
    CHECK(stereo::eyes_of(target(2064, 2208), true, false) == 2);
    CHECK(stereo::eyes_of(target(1552, 1656), false, false) == 2);
    CHECK(stereo::eyes_of(target(2048, 2048), true, false) == 1);
    VkImageCreateInfo ci = target(1552, 1656);
    ci.flags = VK_IMAGE_CREATE_BLOCK_TEXEL_VIEW_COMPATIBLE_BIT;
    CHECK_MESSAGE(stereo::eyes_of(ci, true, false) == 1, "a compressed one");
    CHECK_MESSAGE(stereo::eyes_of(target(2064, 2208), true, true) == 1, "a sparse one");
    ci = target(1552, 1656), ci.imageType = VK_IMAGE_TYPE_3D;
    CHECK_MESSAGE(stereo::eyes_of(ci, true, false) == 1, "a volume of one slice");
    CHECK(stereo::eye_size(1552, 1656));
    CHECK(!stereo::eye_size(1024, 1024));
}
