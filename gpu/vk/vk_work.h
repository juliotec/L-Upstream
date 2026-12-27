// (longshot) Every Vulkan command that does GPU work, or orders it, counts in work_epoch, the recording thread's own count.
// full_barrier (vk_texture.cpp) leaves out a barrier recorded right after another one on the same command buffer with nothing in
// between: the second orders nothing the first did not. The count is the recording thread's own: work another thread records
// (a background upload) never makes this thread's barrier look needed. Include this header AFTER the file's other includes: it turns the calls below
// into a count and the call (a header included after it that names one of them with a '(' after it would be changed too). The
// waits for the GPU are counted too (gpu_wait_stats.h).
#pragma once

#include <atomic>
#include <cstdint>

#include "vk_loader.h"
#include "vk_recorder.h"   // (RX_VK_RECORDER: each vkCmd* macro below calls its packer, which calls the driver directly when the recorder is off)
#include "gpu_wait_stats.h"

namespace lsvk {
extern thread_local uint64_t work_epoch;   // (vk_texture.cpp)
/// (vk_texture.cpp pass_start_barrier) work other than draw passes recorded since this thread's last full barrier: a dispatch, a
/// copy, a fill or update, a blit or resolve, a clear of a whole image, a query pool's results copied. Draws, the passes'
/// begins and ends, their attachments' clears and queries are the draw passes' own
extern thread_local bool other_work_since_barrier;
/// (vk_texture.cpp dispatch_start_barrier) A dispatch of the game's whose barrier was left out, its own command not recorded yet.
/// The game's barriers speak for the game's dispatches only: whatever the renderer records of its own before that command (a
/// stand-in, an effect, a fill of its own buffers) gets the barrier first, here, before the command that counts
extern thread_local bool dispatch_barrier_owed;
void dispatch_owed_barrier();
inline void note_work() {
    if (dispatch_barrier_owed) dispatch_owed_barrier();
    work_epoch++;
}
inline void note_other_work() {
    if (dispatch_barrier_owed) dispatch_owed_barrier();
    work_epoch++, other_work_since_barrier = true;
}
/// (vk_gprof.cpp, RX_VK_PASS_TIMING=3: diag) A command recorded outside every named span of the GPU profile is timed as a
/// span of its own, "glue: <command>", from its recording to the end of the statement: what the profile's spans leave out
/// (the time between them) by what was recorded there. Nothing when the level is lower: one load of a static
bool gprof_glue_on();
struct GprofGlue {
    VkCommandBuffer cmd;
    const char* label;
    bool on = false;
    GprofGlue(VkCommandBuffer c, const char* l);
    ~GprofGlue();
    GprofGlue(const GprofGlue&) = delete;
    GprofGlue& operator=(const GprofGlue&) = delete;
};
} // namespace lsvk
#define LSVK_CMD0_(a, ...) a
#define LSVK_CMD0(...) LSVK_CMD0_(__VA_ARGS__, 0)
#define LSVK_GLUE(name, ...) ::lsvk::GprofGlue(LSVK_CMD0(__VA_ARGS__), name)

#define vkCmdPipelineBarrier2(...) (::lsvk::note_work(), LSVK_GLUE("vkCmdPipelineBarrier2", __VA_ARGS__), ::lsvk::rec::rx_vkCmdPipelineBarrier2(__VA_ARGS__))
#define vkCmdBeginRendering(...) (::lsvk::note_work(), LSVK_GLUE("vkCmdBeginRendering", __VA_ARGS__), ::lsvk::rec::rx_vkCmdBeginRendering(__VA_ARGS__))
#define vkCmdEndRendering(...) (::lsvk::note_work(), LSVK_GLUE("vkCmdEndRendering", __VA_ARGS__), ::lsvk::rec::rx_vkCmdEndRendering(__VA_ARGS__))
#define vkCmdDraw(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDraw(__VA_ARGS__))
#define vkCmdDrawIndexed(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawIndexed(__VA_ARGS__))
#define vkCmdDrawIndirect(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawIndirect(__VA_ARGS__))
#define vkCmdDrawIndexedIndirect(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawIndexedIndirect(__VA_ARGS__))
#define vkCmdDrawIndirectCount(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawIndirectCount(__VA_ARGS__))
#define vkCmdDrawIndexedIndirectCount(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawIndexedIndirectCount(__VA_ARGS__))
#define vkCmdDrawMeshTasksEXT(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawMeshTasksEXT(__VA_ARGS__))
#define vkCmdDrawMeshTasksIndirectEXT(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawMeshTasksIndirectEXT(__VA_ARGS__))
#define vkCmdDrawMeshTasksIndirectCountEXT(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdDrawMeshTasksIndirectCountEXT(__VA_ARGS__))
#define vkCmdDispatch(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdDispatch", __VA_ARGS__), ::lsvk::rec::rx_vkCmdDispatch(__VA_ARGS__))
#define vkCmdDispatchIndirect(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdDispatchIndirect", __VA_ARGS__), ::lsvk::rec::rx_vkCmdDispatchIndirect(__VA_ARGS__))
#define vkCmdCopyBuffer(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdCopyBuffer", __VA_ARGS__), ::lsvk::rec::rx_vkCmdCopyBuffer(__VA_ARGS__))
#define vkCmdCopyBufferToImage(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdCopyBufferToImage", __VA_ARGS__), ::lsvk::rec::rx_vkCmdCopyBufferToImage(__VA_ARGS__))
#define vkCmdCopyImageToBuffer(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdCopyImageToBuffer", __VA_ARGS__), ::lsvk::rec::rx_vkCmdCopyImageToBuffer(__VA_ARGS__))
#define vkCmdCopyImage(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdCopyImage", __VA_ARGS__), ::lsvk::rec::rx_vkCmdCopyImage(__VA_ARGS__))
#define vkCmdBlitImage(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdBlitImage", __VA_ARGS__), ::lsvk::rec::rx_vkCmdBlitImage(__VA_ARGS__))
#define vkCmdResolveImage(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdResolveImage", __VA_ARGS__), ::lsvk::rec::rx_vkCmdResolveImage(__VA_ARGS__))
#define vkCmdClearColorImage(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdClearColorImage", __VA_ARGS__), ::lsvk::rec::rx_vkCmdClearColorImage(__VA_ARGS__))
#define vkCmdClearDepthStencilImage(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdClearDepthStencilImage", __VA_ARGS__), ::lsvk::rec::rx_vkCmdClearDepthStencilImage(__VA_ARGS__))
#define vkCmdClearAttachments(...) (::lsvk::note_work(), LSVK_GLUE("vkCmdClearAttachments", __VA_ARGS__), ::lsvk::rec::rx_vkCmdClearAttachments(__VA_ARGS__))
#define vkCmdFillBuffer(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdFillBuffer", __VA_ARGS__), ::lsvk::rec::rx_vkCmdFillBuffer(__VA_ARGS__))
#define vkCmdUpdateBuffer(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdUpdateBuffer", __VA_ARGS__), ::lsvk::rec::rx_vkCmdUpdateBuffer(__VA_ARGS__))
#define vkCmdBeginQuery(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdBeginQuery(__VA_ARGS__))
#define vkCmdEndQuery(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdEndQuery(__VA_ARGS__))
#define vkCmdBeginTransformFeedbackEXT(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdBeginTransformFeedbackEXT(__VA_ARGS__))
#define vkCmdEndTransformFeedbackEXT(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdEndTransformFeedbackEXT(__VA_ARGS__))
#define vkCmdExecuteCommands(...) (::lsvk::note_work(), ::lsvk::rec::rx_vkCmdExecuteCommands(__VA_ARGS__))
#define vkCmdCopyQueryPoolResults(...) (::lsvk::note_other_work(), LSVK_GLUE("vkCmdCopyQueryPoolResults", __VA_ARGS__), ::lsvk::rec::rx_vkCmdCopyQueryPoolResults(__VA_ARGS__))
#define vkCmdResetQueryPool(...) (LSVK_GLUE("vkCmdResetQueryPool", __VA_ARGS__), ::lsvk::rec::rx_vkCmdResetQueryPool(__VA_ARGS__))
#define vkCmdBindIndexBuffer2KHR(...) (::lsvk::rec::rx_vkCmdBindIndexBuffer2KHR(__VA_ARGS__))
#define vkCmdWriteTimestamp2(...) (::lsvk::rec::rx_vkCmdWriteTimestamp2(__VA_ARGS__))
#define vkCmdWriteBufferMarkerAMD(...) (LSVK_GLUE("vkCmdWriteBufferMarkerAMD", __VA_ARGS__), ::lsvk::rec::rx_vkCmdWriteBufferMarkerAMD(__VA_ARGS__))


// (diag, RX_VK_CALL_COUNT=1) The replay's Vulkan calls counted by kind (vk_replay.cpp logs them a frame and a draw): which calls a
// draw still makes once the repeats are skipped, the per-call cost being the driver's (about twice NVIDIA's on AMD's)
namespace lsvk {
enum CallKind : int { CK_BindPipeline, CK_PushDescriptorSetKHR, CK_PushDescriptorSetWithTemplateKHR, CK_PushConstants, CK_BindDescriptorSets, CK_BindVertexBuffers2, CK_BindIndexBuffer, CK_SetViewportWithCount, CK_SetScissorWithCount, CK_SetViewport, CK_SetScissor, CK_SetBlendConstants, CK_SetStencilReference, CK_SetStencilCompareMask, CK_SetStencilWriteMask, CK_SetDepthBias, CK_SetDepthBiasEnable, CK_SetLineWidth, CK_SetDepthBoundsTestEnable, CK_SetCullMode, CK_SetFrontFace, CK_SetPrimitiveTopology, CK_SetPrimitiveRestartEnable, CK_SetDepthTestEnable, CK_SetDepthWriteEnable, CK_SetDepthCompareOp, CK_SetStencilTestEnable, CK_SetStencilOp, CK_SetRasterizerDiscardEnable, CK_SetDepthClampEnableEXT, CK_SetPolygonModeEXT, CK_SetColorBlendEnableEXT, CK_SetColorBlendEquationEXT, CK_SetColorWriteMaskEXT, CK_SetAlphaToCoverageEnableEXT, CK_SetFragmentShadingRateKHR, CK_SetCheckpointNV, kCallKinds };
extern const char* const call_kind_names[kCallKinds];
bool call_count_on();
inline bool g_call_count_on = false;
extern std::atomic<uint64_t> call_counts[kCallKinds];
inline void call_count(int k) {
    if (g_call_count_on) [[unlikely]] call_counts[k].fetch_add(1, std::memory_order_relaxed);
}
} // namespace lsvk
#define vkCmdBindPipeline(...) (::lsvk::call_count(::lsvk::CK_BindPipeline), ::lsvk::rec::rx_vkCmdBindPipeline(__VA_ARGS__))
#define vkCmdPushDescriptorSetKHR(...) (::lsvk::call_count(::lsvk::CK_PushDescriptorSetKHR), ::lsvk::rec::rx_vkCmdPushDescriptorSetKHR(__VA_ARGS__))
#define vkCmdPushDescriptorSetWithTemplateKHR(...) (::lsvk::call_count(::lsvk::CK_PushDescriptorSetWithTemplateKHR), ::lsvk::rec::rx_vkCmdPushDescriptorSetWithTemplateKHR(__VA_ARGS__))
#define vkCmdPushConstants(...) (::lsvk::call_count(::lsvk::CK_PushConstants), ::lsvk::rec::rx_vkCmdPushConstants(__VA_ARGS__))
#define vkCmdBindDescriptorSets(...) (::lsvk::call_count(::lsvk::CK_BindDescriptorSets), ::lsvk::rec::rx_vkCmdBindDescriptorSets(__VA_ARGS__))
#define vkCmdBindVertexBuffers2(...) (::lsvk::call_count(::lsvk::CK_BindVertexBuffers2), ::lsvk::rec::rx_vkCmdBindVertexBuffers2(__VA_ARGS__))
#define vkCmdBindTransformFeedbackBuffersEXT(...) (::lsvk::rec::rx_vkCmdBindTransformFeedbackBuffersEXT(__VA_ARGS__))
#define vkCmdBindIndexBuffer(...) (::lsvk::call_count(::lsvk::CK_BindIndexBuffer), ::lsvk::rec::rx_vkCmdBindIndexBuffer(__VA_ARGS__))
#define vkCmdSetViewportWithCount(...) (::lsvk::call_count(::lsvk::CK_SetViewportWithCount), ::lsvk::rec::rx_vkCmdSetViewportWithCount(__VA_ARGS__))
#define vkCmdSetScissorWithCount(...) (::lsvk::call_count(::lsvk::CK_SetScissorWithCount), ::lsvk::rec::rx_vkCmdSetScissorWithCount(__VA_ARGS__))
#define vkCmdSetViewport(...) (::lsvk::call_count(::lsvk::CK_SetViewport), ::lsvk::rec::rx_vkCmdSetViewport(__VA_ARGS__))
#define vkCmdSetScissor(...) (::lsvk::call_count(::lsvk::CK_SetScissor), ::lsvk::rec::rx_vkCmdSetScissor(__VA_ARGS__))
#define vkCmdSetBlendConstants(...) (::lsvk::call_count(::lsvk::CK_SetBlendConstants), ::lsvk::rec::rx_vkCmdSetBlendConstants(__VA_ARGS__))
#define vkCmdSetStencilReference(...) (::lsvk::call_count(::lsvk::CK_SetStencilReference), ::lsvk::rec::rx_vkCmdSetStencilReference(__VA_ARGS__))
#define vkCmdSetStencilCompareMask(...) (::lsvk::call_count(::lsvk::CK_SetStencilCompareMask), ::lsvk::rec::rx_vkCmdSetStencilCompareMask(__VA_ARGS__))
#define vkCmdSetStencilWriteMask(...) (::lsvk::call_count(::lsvk::CK_SetStencilWriteMask), ::lsvk::rec::rx_vkCmdSetStencilWriteMask(__VA_ARGS__))
#define vkCmdSetDepthBias(...) (::lsvk::call_count(::lsvk::CK_SetDepthBias), ::lsvk::rec::rx_vkCmdSetDepthBias(__VA_ARGS__))
#define vkCmdSetDepthBiasEnable(...) (::lsvk::call_count(::lsvk::CK_SetDepthBiasEnable), ::lsvk::rec::rx_vkCmdSetDepthBiasEnable(__VA_ARGS__))
#define vkCmdSetLineWidth(...) (::lsvk::call_count(::lsvk::CK_SetLineWidth), ::lsvk::rec::rx_vkCmdSetLineWidth(__VA_ARGS__))
#define vkCmdSetDepthBoundsTestEnable(...) (::lsvk::call_count(::lsvk::CK_SetDepthBoundsTestEnable), ::lsvk::rec::rx_vkCmdSetDepthBoundsTestEnable(__VA_ARGS__))
#define vkCmdSetCullMode(...) (::lsvk::call_count(::lsvk::CK_SetCullMode), ::lsvk::rec::rx_vkCmdSetCullMode(__VA_ARGS__))
#define vkCmdSetFrontFace(...) (::lsvk::call_count(::lsvk::CK_SetFrontFace), ::lsvk::rec::rx_vkCmdSetFrontFace(__VA_ARGS__))
#define vkCmdSetPrimitiveTopology(...) (::lsvk::call_count(::lsvk::CK_SetPrimitiveTopology), ::lsvk::rec::rx_vkCmdSetPrimitiveTopology(__VA_ARGS__))
#define vkCmdSetPrimitiveRestartEnable(...) (::lsvk::call_count(::lsvk::CK_SetPrimitiveRestartEnable), ::lsvk::rec::rx_vkCmdSetPrimitiveRestartEnable(__VA_ARGS__))
#define vkCmdSetDepthTestEnable(...) (::lsvk::call_count(::lsvk::CK_SetDepthTestEnable), ::lsvk::rec::rx_vkCmdSetDepthTestEnable(__VA_ARGS__))
#define vkCmdSetDepthWriteEnable(...) (::lsvk::call_count(::lsvk::CK_SetDepthWriteEnable), ::lsvk::rec::rx_vkCmdSetDepthWriteEnable(__VA_ARGS__))
#define vkCmdSetDepthCompareOp(...) (::lsvk::call_count(::lsvk::CK_SetDepthCompareOp), ::lsvk::rec::rx_vkCmdSetDepthCompareOp(__VA_ARGS__))
#define vkCmdSetStencilTestEnable(...) (::lsvk::call_count(::lsvk::CK_SetStencilTestEnable), ::lsvk::rec::rx_vkCmdSetStencilTestEnable(__VA_ARGS__))
#define vkCmdSetStencilOp(...) (::lsvk::call_count(::lsvk::CK_SetStencilOp), ::lsvk::rec::rx_vkCmdSetStencilOp(__VA_ARGS__))
#define vkCmdSetRasterizerDiscardEnable(...) (::lsvk::call_count(::lsvk::CK_SetRasterizerDiscardEnable), ::lsvk::rec::rx_vkCmdSetRasterizerDiscardEnable(__VA_ARGS__))
#define vkCmdSetDepthClampEnableEXT(...) (::lsvk::call_count(::lsvk::CK_SetDepthClampEnableEXT), ::lsvk::rec::rx_vkCmdSetDepthClampEnableEXT(__VA_ARGS__))
#define vkCmdSetPolygonModeEXT(...) (::lsvk::call_count(::lsvk::CK_SetPolygonModeEXT), ::lsvk::rec::rx_vkCmdSetPolygonModeEXT(__VA_ARGS__))
#define vkCmdSetColorBlendEnableEXT(...) (::lsvk::call_count(::lsvk::CK_SetColorBlendEnableEXT), ::lsvk::rec::rx_vkCmdSetColorBlendEnableEXT(__VA_ARGS__))
#define vkCmdSetColorBlendEquationEXT(...) (::lsvk::call_count(::lsvk::CK_SetColorBlendEquationEXT), ::lsvk::rec::rx_vkCmdSetColorBlendEquationEXT(__VA_ARGS__))
#define vkCmdSetColorWriteMaskEXT(...) (::lsvk::call_count(::lsvk::CK_SetColorWriteMaskEXT), ::lsvk::rec::rx_vkCmdSetColorWriteMaskEXT(__VA_ARGS__))
#define vkCmdSetAlphaToCoverageEnableEXT(...) (::lsvk::call_count(::lsvk::CK_SetAlphaToCoverageEnableEXT), ::lsvk::rec::rx_vkCmdSetAlphaToCoverageEnableEXT(__VA_ARGS__))
#define vkCmdSetFragmentShadingRateKHR(...) (::lsvk::call_count(::lsvk::CK_SetFragmentShadingRateKHR), ::lsvk::rec::rx_vkCmdSetFragmentShadingRateKHR(__VA_ARGS__))
#define vkCmdSetCheckpointNV(...) (::lsvk::call_count(::lsvk::CK_SetCheckpointNV), LSVK_GLUE("vkCmdSetCheckpointNV", __VA_ARGS__), ::lsvk::rec::rx_vkCmdSetCheckpointNV(__VA_ARGS__))

// (RX_VK_RECORDER=defer) the calls that begin, end or reset command buffers, submit, present or wait, read back what the GPU did,
// or let go of what recorded commands use: the thread's held packets reach the driver first (rec::boundary(): a relaxed load and
// a branch unless deferred; RX_VK_RECORDER=thread: the replay lock's holder waits for the recorder thread to run all it put in its ring;
// the kind is for the recorder's stats line). RX_REC_BOUNDARIES in vk_recorder.h lists them
#define vkBeginCommandBuffer(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkBeginCommandBuffer), ::vkx::vkBeginCommandBuffer(__VA_ARGS__))
#define vkEndCommandBuffer(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkEndCommandBuffer), ::vkx::vkEndCommandBuffer(__VA_ARGS__))
#define vkResetCommandPool(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkResetCommandPool), ::vkx::vkResetCommandPool(__VA_ARGS__))
#define vkDestroyCommandPool(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyCommandPool), ::vkx::vkDestroyCommandPool(__VA_ARGS__))
#define vkQueueSubmit2(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkQueueSubmit2), ::vkx::vkQueueSubmit2(__VA_ARGS__))
#define vkQueueWaitIdle(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkQueueWaitIdle), ::lsvk::gpu_wait_stats::idle(::vkx::vkQueueWaitIdle, __VA_ARGS__))
#define vkQueueBindSparse(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkQueueBindSparse), ::vkx::vkQueueBindSparse(__VA_ARGS__))
#define vkQueuePresentKHR(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkQueuePresentKHR), ::vkx::vkQueuePresentKHR(__VA_ARGS__))
#define vkAcquireNextImageKHR(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkAcquireNextImageKHR), ::vkx::vkAcquireNextImageKHR(__VA_ARGS__))
#define vkDeviceWaitIdle(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDeviceWaitIdle), ::lsvk::gpu_wait_stats::idle(::vkx::vkDeviceWaitIdle, __VA_ARGS__))
#define vkWaitForFences(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkWaitForFences), ::lsvk::gpu_wait_stats::fences(::vkx::vkWaitForFences, __VA_ARGS__))
#define vkResetFences(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkResetFences), ::vkx::vkResetFences(__VA_ARGS__))
#define vkWaitSemaphores(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkWaitSemaphores), ::lsvk::gpu_wait_stats::timeline(::vkx::vkWaitSemaphores, __VA_ARGS__))
#define vkGetSemaphoreCounterValue(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkGetSemaphoreCounterValue), ::vkx::vkGetSemaphoreCounterValue(__VA_ARGS__))
#define vkGetQueryPoolResults(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkGetQueryPoolResults), ::lsvk::gpu_wait_stats::queries(::vkx::vkGetQueryPoolResults, VK_QUERY_RESULT_WAIT_BIT, __VA_ARGS__))
#define vkResetQueryPool(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkResetQueryPool), ::vkx::vkResetQueryPool(__VA_ARGS__))
#define vkGetQueueCheckpointDataNV(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkGetQueueCheckpointDataNV), ::vkx::vkGetQueueCheckpointDataNV(__VA_ARGS__))
#define vkGetDeviceFaultInfoEXT(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkGetDeviceFaultInfoEXT), ::vkx::vkGetDeviceFaultInfoEXT(__VA_ARGS__))
#define vkResetDescriptorPool(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkResetDescriptorPool), ::vkx::vkResetDescriptorPool(__VA_ARGS__))
#define vkDestroyBuffer(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyBuffer), ::vkx::vkDestroyBuffer(__VA_ARGS__))
#define vkDestroyImage(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyImage), ::vkx::vkDestroyImage(__VA_ARGS__))
#define vkDestroyImageView(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyImageView), ::vkx::vkDestroyImageView(__VA_ARGS__))
#define vkDestroyBufferView(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyBufferView), ::vkx::vkDestroyBufferView(__VA_ARGS__))
#define vkDestroySampler(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroySampler), ::vkx::vkDestroySampler(__VA_ARGS__))
#define vkDestroyPipeline(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyPipeline), ::vkx::vkDestroyPipeline(__VA_ARGS__))
#define vkDestroyPipelineLayout(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyPipelineLayout), ::vkx::vkDestroyPipelineLayout(__VA_ARGS__))
#define vkDestroyDescriptorSetLayout(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyDescriptorSetLayout), ::vkx::vkDestroyDescriptorSetLayout(__VA_ARGS__))
#define vkDestroyDescriptorUpdateTemplate(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyDescriptorUpdateTemplate), ::vkx::vkDestroyDescriptorUpdateTemplate(__VA_ARGS__))
#define vkDestroyDescriptorPool(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyDescriptorPool), ::vkx::vkDestroyDescriptorPool(__VA_ARGS__))
#define vkDestroyQueryPool(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyQueryPool), ::vkx::vkDestroyQueryPool(__VA_ARGS__))
#define vkDestroyShaderModule(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyShaderModule), ::vkx::vkDestroyShaderModule(__VA_ARGS__))
#define vkDestroyPipelineCache(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyPipelineCache), ::vkx::vkDestroyPipelineCache(__VA_ARGS__))
#define vkDestroyFence(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyFence), ::vkx::vkDestroyFence(__VA_ARGS__))
#define vkDestroySemaphore(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroySemaphore), ::vkx::vkDestroySemaphore(__VA_ARGS__))
#define vkDestroySwapchainKHR(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroySwapchainKHR), ::vkx::vkDestroySwapchainKHR(__VA_ARGS__))
#define vkDestroySurfaceKHR(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroySurfaceKHR), ::vkx::vkDestroySurfaceKHR(__VA_ARGS__))
#define vkDestroyDevice(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyDevice), ::vkx::vkDestroyDevice(__VA_ARGS__))
#define vkDestroyInstance(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkDestroyInstance), ::vkx::vkDestroyInstance(__VA_ARGS__))
#define vkFreeMemory(...) (::lsvk::rec::boundary(::lsvk::rec::B_vkFreeMemory), ::vkx::vkFreeMemory(__VA_ARGS__))
#define vmaDestroyBuffer(...) (::lsvk::rec::boundary(::lsvk::rec::B_vmaDestroyBuffer), ::vmaDestroyBuffer(__VA_ARGS__))
#define vmaDestroyImage(...) (::lsvk::rec::boundary(::lsvk::rec::B_vmaDestroyImage), ::vmaDestroyImage(__VA_ARGS__))
#define vmaInvalidateAllocation(...) (::lsvk::rec::boundary(::lsvk::rec::B_vmaInvalidateAllocation), ::vmaInvalidateAllocation(__VA_ARGS__))
#define vmaFreeMemory(...) (::lsvk::rec::boundary(::lsvk::rec::B_vmaFreeMemory), ::vmaFreeMemory(__VA_ARGS__))   // (longshot: a sparse mirror's blocks, vk_vma.cpp)
#define vmaDestroyAllocator(...) (::lsvk::rec::boundary(::lsvk::rec::B_vmaDestroyAllocator), ::vmaDestroyAllocator(__VA_ARGS__))
#define vmaDestroyPool(...) (::lsvk::rec::boundary(::lsvk::rec::B_vmaDestroyPool), ::vmaDestroyPool(__VA_ARGS__))   // (longshot: a capture arena's block given up, vk_vma.cpp)
