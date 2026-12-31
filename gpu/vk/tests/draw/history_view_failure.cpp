// A program-hook history's views (vk_draw.cpp's history_blend and typed_upscale, cut) with Vulkan stand-ins: a failed
// vkCreateImageView invalidates the size (and, for typed_upscale, the format) cache and the failed pair is given back at
// once, so the next call at the old size re-creates the history instead of binding a view that was never made (a failed
// view creation is an invalid descriptor use on main, not a use of a freed view). history_blend implements
// gfx.programs.blendHistory; typed_upscale serves the upscale fallback.
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "check.h"
#include "std_all.h"
#include <tuple>
#include "gpu/vk/program_hooks.h"
#include "gpu/vk/shaders/history_blend_comp_spv.h"
#include "gpu/vk/shaders/taau_upscale_comp_spv.h"
#include "gpu/vk/shaders/taau_upscale_rgba_comp_spv.h"
using VmaAllocation = void*;
struct Texture {
  uint64_t id = 1;
  uint32_t width = 64, height = 32, levels = 1, layers = 1;
  VkFormat format = VK_FORMAT_R8G8B8A8_UNORM;
  VkImageUsageFlags usage = VK_IMAGE_USAGE_STORAGE_BIT;
  VkImage image = VK_NULL_HANDLE;
  VkImage dcc_shadow_image = VK_NULL_HANDLE;
  VkImageLayout layout = VK_IMAGE_LAYOUT_GENERAL;
};
struct { bool push_descriptor = true; VkDevice device = nullptr; } dev;
template <class T> T handle(uintptr_t n) { return reinterpret_cast<T>(n); }
uintptr_t next_handle = 100;
uint64_t frame = 10;
bool tone = true;
unsigned images = 0, dispatches = 0;
// (the Nth next vkCreateImageView call fails, 1 the immediate next: the failure's stand-in)
unsigned fail_view_in = 0;
unsigned fail_views = 0, null_hist_views = 0, hist_creates = 0, mask_views = 0;
// (the real destroy_image frees the image and its memory: a handle freed twice is a
// double free. The stand-in records what was freed and CHECKs a second free, so the
// history paths that free a handle and then retire it again (the freed handle still
// set) are caught. Reap after 120 frames, as mask_reap does, so a handle freed and
// then retired is the one that is freed twice.)
struct Freed { VkImage image; VmaAllocation mem; uint64_t frame; };
std::vector<Freed> freed;
void destroy_image(VkImage image, VmaAllocation mem) {
  if (image) {
    for (const auto& f : freed)
      if (f.image == image) CHECK(false);   // (a second free of the same image)
    freed.push_back({image, mem, frame});
  }
}
void reap_freed() {
  for (size_t i = 0; i < freed.size();) {
    if (frame - freed[i].frame < 120) { i++; continue; }
    freed.erase(freed.begin() + (ptrdiff_t)i);
  }
}
void reset() {
  images = dispatches = fail_view_in = fail_views = null_hist_views = hist_creates = mask_views = 0;
  freed.clear();
  frame = 10;
}
bool scene_rgba16f() { return tone; }
bool env_on(const char* name) { return !strcmp(name, "RX_VK_TAAU_CLAMP"); }
uint64_t texture_frame_no() { return frame; }
uint64_t texture_destroy_generation() { return 1; }
struct IntelDriverGate {};
struct BuiltinSpv { const uint32_t* code; size_t size; };
#define BUILTIN_SPV(words) BuiltinSpv{words, sizeof words}
static std::shared_ptr<const program_hooks::Table> now;
static const program_hooks::Table* program_hooks_now() { return now.get(); }
void end_pass(VkCommandBuffer) {}
void full_barrier(VkCommandBuffer, const char* = "") {}
void descriptors_disturbed() {}
template <class... T> void logf(const char*, T...) {}
template <class... T> void probe_image(T...) {}
VkResult vkCreateDescriptorSetLayout(VkDevice, const VkDescriptorSetLayoutCreateInfo*, const VkAllocationCallbacks*, VkDescriptorSetLayout* p) {
  *p = handle<VkDescriptorSetLayout>(++next_handle);
  return VK_SUCCESS;
}
VkResult vkCreatePipelineLayout(VkDevice, const VkPipelineLayoutCreateInfo*, const VkAllocationCallbacks*, VkPipelineLayout* p) {
  *p = handle<VkPipelineLayout>(++next_handle);
  return VK_SUCCESS;
}
VkResult guarded_shader_module(const VkShaderModuleCreateInfo*, VkShaderModule* p) {
  *p = handle<VkShaderModule>(++next_handle);
  return VK_SUCCESS;
}
VkResult texture_compute_pipeline(const VkComputePipelineCreateInfo&, VkPipeline& p) { p = handle<VkPipeline>(++next_handle); return VK_SUCCESS; }
void vkDestroyShaderModule(VkDevice, VkShaderModule, const VkAllocationCallbacks*) {}
VkResult vkCreateSampler(VkDevice, const VkSamplerCreateInfo*, const VkAllocationCallbacks*, VkSampler* p) { *p = handle<VkSampler>(++next_handle); return VK_SUCCESS; }
void vkDestroyImageView(VkDevice, VkImageView, const void*) {}
bool create_image(const VkImageCreateInfo&, VkImage& image, VmaAllocation& mem, bool dedicated = false, bool target = false,
                  bool textures = false, void* need = nullptr) {
  (void)dedicated, (void)target, (void)textures, (void)need;
  ++images;
  image = handle<VkImage>(++next_handle), mem = handle<void*>(++next_handle);
  return true;
}
VkResult vkCreateImageView(VkDevice, const VkImageViewCreateInfo*, const VkAllocationCallbacks*, VkImageView* p) {
  if (fail_view_in) {
    if (fail_view_in == 1) {
      fail_view_in = 0;
      ++fail_views;
      *p = VK_NULL_HANDLE;
      return VK_ERROR_UNKNOWN;
    }
    --fail_view_in;
  }
  *p = handle<VkImageView>(++next_handle);
  return VK_SUCCESS;
}
void vkCmdPipelineBarrier2(VkCommandBuffer, const VkDependencyInfo*) {}
void vkCmdBindPipeline(VkCommandBuffer, VkPipelineBindPoint, VkPipeline) {}
void VKAPI_CALL push(VkCommandBuffer, VkPipelineBindPoint, VkPipelineLayout, uint32_t, uint32_t count, const VkWriteDescriptorSet* w) {
  if (count == 3) {
    if (w[0].descriptorType == VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER) {
      // (typed_upscale's push: the input sampler, the output, the history)
      if (w[2].pImageInfo->imageView == VK_NULL_HANDLE) ++null_hist_views;
      if (w[2].pImageInfo->imageView != VK_NULL_HANDLE) ++hist_creates;
    } else {
      // (history_blend's push: the mask's view at binding 0, the history pair at 1 and 2)
      if (w[0].pImageInfo->imageView != VK_NULL_HANDLE) ++mask_views;
      if (w[1].pImageInfo->imageView == VK_NULL_HANDLE) ++null_hist_views;
      if (w[1].pImageInfo->imageView != VK_NULL_HANDLE) ++hist_creates;
      if (w[2].pImageInfo->imageView == VK_NULL_HANDLE) ++null_hist_views;
      if (w[2].pImageInfo->imageView != VK_NULL_HANDLE) ++hist_creates;
    }
  }
}
PFN_vkCmdPushDescriptorSetKHR vkCmdPushDescriptorSetKHR = push;
void vkCmdPushConstants(VkCommandBuffer, VkPipelineLayout, VkShaderStageFlags, uint32_t, uint32_t, const void*) {}
void vkCmdDispatch(VkCommandBuffer, uint32_t, uint32_t, uint32_t) { ++dispatches; }
namespace stereo {
bool one_history(bool wanted) { return wanted; }
void dispatch_right(VkCommandBuffer, VkPipelineLayout, uint32_t, const VkWriteDescriptorSet*, uint32_t, uint32_t) {}
}
bool texture_ensure_color_storage(Texture*) { return true; }
bool is_dcc_color_texture(const Texture*) { return false; }
namespace color_dcc {
inline VkImageMemoryBarrier2 barrier_general(VkImage, uint32_t, uint32_t, VkImageLayout) { return {}; }
template <class... T> inline bool shadow_discard_allowed(T...) { return false; }
}
void texture_dcc_shadow_enter(VkCommandBuffer, Texture*, bool, bool, bool = false) {}
#include "cut/mask_retire.inc"
#include "cut/history_blend.inc"
#include "cut/taau_typed_upscale.inc"

namespace {
  Texture target;
  program_hooks::History hk{7, 0.5f, 1, 4};
  void blend() { history_blend(handle<VkCommandBuffer>(1), &target, 0, 0, hk); }
  Texture out;
  bool upscale(bool temporal = true) {
    return typed_upscale(handle<VkCommandBuffer>(1), handle<VkImageView>(31), handle<VkImageView>(32), &out, 0, 1, "test", temporal, VK_IMAGE_LAYOUT_GENERAL);
  }
}

TEST_CASE("history_blend: a failed history view invalidates the size cache and the next call re-creates it") {
  reset();
  target = Texture{};
  target.image = handle<VkImage>(200);
  // (the first frame's history pair, made over the mask)
  blend();
  REQUIRE((mask_views == 1 && hist_creates == 2 && images == 2));
  // (a resize whose first view fails: the old pair retired, the size cache gone, the partial pair given back at once)
  fail_view_in = 1;
  target.width = 128, target.height = 64;
  ++frame;
  blend();
  REQUIRE((fail_views == 1 && hist_creates == 2 && null_hist_views == 0));
  // (the old size, asked again on a later frame: the cache is gone, the pair made again, no null view bound)
  target.width = 64, target.height = 32;
  ++frame;
  blend();
  REQUIRE((fail_views == 1 && hist_creates == 4 && null_hist_views == 0 && images == 5));
  // (a resize whose second view fails: the first is made, the second fails, the whole pair given back with it)
  fail_view_in = 2;   // (the mask view is already made, so the next two view creations are the pair's; fail the second)
  target.width = 96, target.height = 48;
  ++frame;
  blend();
  REQUIRE((fail_views == 2 && hist_creates == 4 && null_hist_views == 0));
  // (the old size, asked again: the cache is gone, the pair made again, no null view bound)
  target.width = 64, target.height = 32;
  ++frame;
  blend();
  CHECK((fail_views == 2 && hist_creates == 6 && null_hist_views == 0 && images == 9));
  // (120 frames on: the retired handles are reaped. A handle the failure path freed and
  // then retired again is freed twice here, caught by destroy_image's CHECK)
  frame += 120;
  blend();   // (drives mask_reap, which frees the handles retired 120 frames ago)
  reap_freed();
}

TEST_CASE("typed_upscale: a failed history view invalidates the size and format caches and the next call re-creates it") {
  reset();
  out = Texture{};
  out.format = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
  out.image = handle<VkImage>(300);
  REQUIRE((upscale() && images == 1 && hist_creates == 1));
  // (a size change whose view fails: the cache key cleared, the image given back at once)
  fail_view_in = 1;
  out.width = 128, out.height = 64;
  ++frame;
  REQUIRE_FALSE(upscale());
  REQUIRE((fail_views == 1 && hist_creates == 1 && null_hist_views == 0));
  // (the old size, asked again: the cache is gone, the history made again, no null view bound)
  out.width = 64, out.height = 32;
  ++frame;
  CHECK((upscale() && fail_views == 1 && hist_creates == 2 && null_hist_views == 0 && images == 3));
  // (120 frames on: the retired handles are reaped. A handle the failure path freed and
  // then retired again is freed twice here, caught by destroy_image's CHECK)
  frame += 120;
  upscale();   // (drives the old_hist reap, which frees the handles retired 120 frames ago)
  reap_freed();
}
