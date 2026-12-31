// A temporal upscaler in place of the game's gameplay upscale network (vk_temporal.cpp): the frame chain any such upscaler
// needs, and the engines that draw with it. The chain finds the scene's camera and depth, makes the inputs at the render
// size (the colour as the network samples it, the depth, motion vectors with the skinned draws' own), keeps the camera
// jitter's state for the host (the hook sites jitter.view*) and writes the engine's picture into the network's output. An engine
// (NVIDIA DLSS: vk_dlss.cpp; AMD FSR 4: vk_fsr4.cpp) only turns those inputs into the picture.
#pragma once

#include <cstdint>
#include <functional>
#include <vector>

#include "vk_internal.h"
#include "upscaler_spec.h"

namespace lsvk {

struct Texture;
struct Program;

/// Active temporal engine resolved from opts.dlss + RX_VK_DLSS/FSR4/XESS env switches.
struct ActiveUpscaler {
    upscaler_spec::Upscaler engine = upscaler_spec::Upscaler::Game;
    bool force_native_aa = false;
    bool operator==(const ActiveUpscaler&) const = default;
};

/// (longshot) The Upscaler row's value as the renderer runs it: the row's (opts.dlss), or under Streamline, while a change of
/// it to another Upscaler than DLSS waits for the restart, the one before (vk_dlssg.h dlssg_upscaler). What the
/// engines, FSR 3.1's choice, the output preview and the perf report read; the row, the options file and the restart read
/// the setting
int temporal_row();
/// Active temporal upscaler engine and whether RX_VK_DLSS/FSR4/XESS >= 2 forced fixed 100% Native AA.
ActiveUpscaler temporal_active();
/// What the Upscaler row runs now on this chain (upscaler_rows.h: GAME, DLSS, FSR3, FSR4, XESS, SGSR2): the row's choice
/// as it runs (temporal_row), or RX_VK_DLSS=1 / 2, RX_VK_FSR4=1 / 2 or RX_VK_XESS=1 / 2 over it; GAME when the chosen
/// engine cannot run here. AMD FSR 3.1 (RX_VK_FSR=1, or the row's FSR 3.1 with neither switch above set) is FSR3 here.
int temporal_mode();
/// True iff RX_VK_DLSS >= 2, RX_VK_FSR4 >= 2, or RX_VK_XESS >= 2 forces fixed 100% Native AA on the active engine.
bool temporal_force_native_aa();
/// True iff fixed 100% Native AA is active (either forced by RX_VK_* >= 2 or fixed opts.resolution == 12).
bool effective_fixed_native_aa();
/// RX_VK_DLSS=1 / 2 or RX_VK_FSR4=1 / 2 set for this run, and that engine runs here: over the row, its FSR 3.1 too
/// (vk_fsr3.cpp fsr3_wanted). Where it cannot run, a saved FSR 3.1 stays
bool temporal_env_chosen();
// RGBA16F is a scene only while the scene buffer is RGBA16F (settings/options.h scene_rgba16f), with a supported engine.
bool temporal_scene_format(VkFormat format);
bool temporal_colour_pair(VkFormat input, VkFormat output);
/// (longshot) The same for the Sharpness row (vk_sharpen.h), which needs no engine: the RGBA16F scene with the game's own
/// upscaler too
bool temporal_sharpen_pair(VkFormat input, VkFormat output);
bool temporal_wanted();       // (temporal_mode() != GAME)
/// (longshot) No engine (temporal_mode() is GAME: the game's own upscaler, the Upscaler's Off or MAKO Scaler) and AMD FSR 3.1's frame
/// interpolation asked for (vk_fsr3fi.h frames_wanted): the chain still takes the scene's camera and skinned draws, and makes
/// the motion at the gameplay upscale's dispatch for that interpolation (actor motion in it), leaving the picture to the
/// network. Its inputs are then as good as with an engine drawing
bool temporal_fg_inputs();
/// The Upscaler row's Off or MAKO Scaler (upscaler_rows.h OFF, MAKO) with no engine running over it for this run
/// (temporal_mode() is GAME): the spatial choices. temporal_upscale then leaves the game's network out too and scales its input
/// to its output from the one frame: with Off a plain linear filter, with MAKO its shader. No depth, motion or jitter
bool temporal_spatial();
/// The Upscaler row as it runs (vk_dlssg.h dlssg_upscaler)
int temporal_row();
/// Whether MAKO Scaler wrote `picture` in this frame, asked once: it sharpens by the Sharpness row itself, so the picture
/// is not sharpened again (vk_draw.cpp finish_upscale_picture)
bool temporal_mako_drew(const Texture* picture);
/// Whether Upscaler=Off graphics stretch (RX_VK_STRETCH_GFX) is enabled.
bool temporal_stretch_gfx_on();
/// Whether Upscaler=Off can write directly to a DCC-compressed color attachment via a fullscreen graphics pass.
bool temporal_stretch_gfx_ready(bool rgba);
/// NVIDIA DLSS is the Upscaler and drew the game's upscale in this frame or the one or two before: not while it
/// is refused or failing, when the game's network draws, nor DLAA before the bloom. Any thread
bool temporal_dlss_drawing();

/// A draw into a scene-sized target (colour target 0 and the depth target), with the vertex stage's uniform buffer 3 at
/// `camera` (its size): the camera of the frame, when that buffer holds one
void temporal_note_scene_draw(const Texture* color0, uint32_t width, uint32_t height, Texture* depth, uint64_t camera,
                              uint64_t camera_size);
/// Whether a target of width x height can be the scene the gameplay upscale takes (1 to 3 times smaller than its output, as
/// last seen; dlss_checks.h scene_size_fits): the camera, the actor motion and RX_VK_DLSS_TRACE take only those
bool temporal_scene_size(uint32_t width, uint32_t height);
/// A skinned draw into a scene-sized target (vk_draw.cpp finds them by their vertex layout): what the motion needs to draw
/// it again with this frame's bones and the frame before's (actor motion: Link, the others, what moves by itself)
struct SkinnedDraw {
    const Texture* depth = nullptr;   // (its depth target: only the scene's are taken)
    uint64_t vbuf = 0, vsize = 0;     // (vertex stream 0)
    uint32_t stride = 0;
    uint32_t pos = 0;                 // (byte offsets in a vertex: the position, RGB32F or RGBA16F)
    uint32_t joints[2]{}, weights[2]{};   // (RGBA16UI or RGBA8UI joints and RGBA8 weights, four a set; sets: 1 or 2)
    int sets = 0;
    uint32_t formats = 0;             // (dlss_actor::Push::formats)
    uint64_t ibuf = 0;
    int itype = 0, count = 0, base_vertex = 0;
    uint64_t bones = 0, bones_size = 0;   // (the palette: 3 x 4 row-major matrices, model space to the camera's world)
    uint64_t object = 0, object_size = 0; // (the object's buffer: its origin at 0x40)
    uint64_t program = 0;
};
void temporal_note_skinned_draw(const SkinnedDraw& k);

/// (longshot, #1449) The motion capture: a draw whose motion actor motion cannot read (its vertex stage moves the vertices
/// by a rule of its own, as Link's hair in the wind; or its texture slides on it, as water) is recorded once more right
/// after itself, nothing rasterized, and its clip positions captured by transform feedback (vk_rt.h xfb_capture_begin); at
/// the upscale each capture is paired with the same draw's of the frame before, corner by corner, and its triangles drawn
/// into the motion over the camera's and the actors' (shaders/dlss_capture.vert). The programs: RX_VK_DLSS_CAPTURE's list,
/// else the game's package's (vk_temporal.cpp capture_list). Whether captures are asked for at all (the switch, a temporal upscaler or frame
/// generation's inputs, the device's transform feedback): one check before the rest
bool temporal_capture_on();
/// Whether this program's draws are captured (its key in the switch's list)
bool temporal_capture_program(uint64_t program);
/// Whether this program may draw a skinned model, in a game whose package names its camera, so of another engine than the one
/// skin_check knows (skinned_inputs.h): its draws with joints among their vertex inputs are captured too
bool temporal_capture_skinned(const Program& p);
/// (longshot, #1449) A flow-map water's draw (Zora's River's program and its like): the surface stays, and its ripples (the
/// normal map's coordinates: UV6 x scale + flow x strength x scale x phase, the phase fract(rate x time) and that plus a
/// half) slide along the flow map's direction (its texel x 2 - 1 at UV8). Read at the draw: the flow map as the draw's
/// descriptors have it, and its constants. The capture then holds the corners' UV6, UV8 and UV10 after the position (64
/// bytes a corner), and the ripples' motion is drawn on top of the surface's: -flow x strength x rate x (the time's step),
/// in UV6 a frame, through the screen derivatives of UV6 (shaders/dlss_flow.frag).
/// The same program has a second layer on the same flow: a foam mask (the pale streaks on the river), looked up at UV10 x
/// its scale + flow x its strength x its scale x its phase, with a strength, a rate and a UV of its own, so it slides
/// at another speed than the ripples. A pixel has one motion: where the mask shows foam it is the foam's, elsewhere the
/// ripples'. Without the foam's values (its strength 0) every pixel has the ripples'
struct CaptureFlow {
    VkDescriptorImageInfo map{};      // (the flow map: its sampler, view and layout, as the draw's descriptors had them)
    float time = 0, strength = 0, rate = 0;
    VkDescriptorImageInfo foam{};     // (the foam mask, the same way; no view: no foam layer)
    float foam_strength = 0, foam_rate = 0, foam_scale = 0;
    // (how the game culls the draw: bit 0 its front face is clockwise, bit 1 front faces are culled, bit 2 back
    // faces. The river is drawn twice, its top side by one program and its underside by a sibling with the same
    // corners in the other order and values of its own: the side the game culls must not write a motion)
    uint32_t face = 0;
    // (its draw's colour target is the one the frame's two light pictures are of, temporal_flow_lit: a water drawn
    // into another scene-sized target in the frame has no pictures of its own, and its slide is not written)
    bool lit = false;
};
/// (longshot, #1449) A flow-map water's light. The water is clear: a pixel of it shows the riverbed and the plants
/// under it, which do not slide, or the surface's own light (its ripples' glints, its foam), which slides, and which one
/// is not in the water's depth or its material (Zora's River: the plants in the sun and the dark ripples in the shade
/// are under one mesh). So the scene's colour is kept twice, a quarter of its size: before the first captured draw of a
/// flow-map water in a frame (temporal_flow_under: what is under the water) and before the first other draw after them
/// (temporal_flow_over: the same with the water on it). The surface's share of a pixel's light is 1 - under / over, and
/// the slide is written by that share (shaders/dlss_flow.frag). Both record into cmd outside a pass: they end the one
/// that is open, and the draw pushes its descriptors again. Without both pictures of the frame the slide is not written.
/// temporal_flow_under: true when the frame has its picture (kept now or at an earlier draw)
bool temporal_flow_under(VkCommandBuffer cmd, Texture* color, uint32_t level, uint32_t layer);
void temporal_flow_over(VkCommandBuffer cmd);
/// Whether this frame's picture under the water is of this target (the texture, its level and layer)
bool temporal_flow_lit(const Texture* color, uint32_t level, uint32_t layer);
/// (longshot, #1449) A fragment-stage scroll's draw (Zora's River's falls: the falling sheet and the foam at its base). Its
/// fragment stage looks a texture up at UV + clock x speed: the clock is a constant-buffer word that runs from 0 to 1 and
/// starts again, the speeds are whole numbers, so the texture is seamless at the restart. Read at the draw: the clock and
/// the speed. The capture then holds the corners' UV after the position (32 bytes a corner), and the texture's slide is
/// drawn on top of the surface's motion: the clock's step since the frame before, taken the nearer way round, x the speed,
/// through the inverse of the UV's screen derivatives (shaders/dlss_scroll.frag). Such a surface is not in the scene's
/// depth as a captured draw's gate wants it (it is drawn after the solid scene, or in the lit pass, whose depth target is
/// an object of its own): its pixels are where it is not behind the scene's depth, as a flow-map water's
struct CaptureScroll {
    float clock = 0;     // (the game's clock at the draw: a cycle of 1)
    float speed[2]{};    // (the texture's step in UV a unit of the clock)
};
/// Room for a draw's corners (corners x stride bytes: a clip position each, then for a flow-map water its three UVs, for
/// a fragment-stage scroll its UV) in this frame's capture buffer: the draw's model key (dlss_actor::key with n = 0: its
/// buffers, count, base vertex and program), its corner count, depth target, the stride (16, 64 with flow, 32 with a
/// scroll) and the flow's or the scroll's values (null: none). True: *buffer and *offset are where to capture; the capture
/// must then run or temporal_capture_drop be called
bool temporal_capture_take(uint64_t model, uint32_t corners, const Texture* depth, VkBuffer* buffer, VkDeviceSize* offset,
                           uint32_t stride = 16, const CaptureFlow* flow = nullptr, const CaptureScroll* scroll = nullptr);
/// The capture just taken did not run (no capturing vertex stage yet, its pipeline not made): its room is not used
void temporal_capture_drop();

/// A pipeline of a motion redraw in the layout given: its vertex and fragment stages, triangles over the motion image (RG16F), no
/// blending, no culling, the viewport and scissor dynamic. False: not made
struct BuiltinSpv;
bool temporal_motion_pipeline(const BuiltinSpv& vert, const BuiltinSpv& frag, VkPipelineLayout layout, VkPipeline* out);

/// (longshot, #1449) The mesh capture (gpu/vk/dlss_meshcap.h, mesh_capture_spirv.h): a mesh program whose corners move
/// by its own rule each frame (the decorative short blades) is drawn twice more after the game's draw by a patched copy,
/// nothing rasterized: run A with this frame's c4 and c5, run B with the frame before's. Whether any is (RX_VK_DLSS_MESHCAP,
/// a temporal upscaler or frame generation's inputs), and whether this program is
bool temporal_meshcap_on();
bool temporal_meshcap_program(uint64_t program);
/// The set 1 of the patched copies (null: none can be made)
VkDescriptorSetLayout temporal_meshcap_set_layout();
/// A mesh program translated in this run (vk_rt_scene.cpp scene_program_translated, for every translated program): a
/// listed one keeps its stages' SPIR-V here, for its patched copy (vk_draw.cpp mesh_capture_variant). The program cache
/// has a stage only once the program's record is saved, and none in some of its forms (a compressed record without the
/// shader store); #3997's vertex capture keeps its stages the same way
void temporal_meshcap_translated(uint64_t key, uint64_t variant, const std::vector<std::vector<uint32_t>>& spirv);
/// A kept stage's SPIR-V (false: none kept for it)
bool temporal_meshcap_stage_code(uint64_t key, uint64_t variant, size_t stage, std::vector<uint32_t>& spirv);
/// At the program's draw: this frame's c4 and c5 as the draw reads them, kept for the next frame. True: the runs can be
/// recorded now, run A with set *a and run B with set *b (the frame before had this program's copies, and this
/// frame's arena is clean); one program's draw a frame
bool temporal_meshcap_runs(uint64_t key, const void* c4, uint32_t c4_bytes, const void* c5, uint32_t c5_bytes, VkDescriptorSet* a,
                           VkDescriptorSet* b);

/// (longshot) The hidden-mesh rule's switches (vk_draw.cpp hidden_depth_draw, gpu/vk/hidden_mesh.h). Bit 0: the depth
/// draws of hidden meshes are left out (unless RX_VK_DLSS_FADED=0); bit 1: the detailed log (RX_VK_DLSS_FADED_LOG=1). 0:
/// nothing runs. Read once; the first call logs what it is
int temporal_hidden_mesh_mode();
/// (longshot) Whether `depth` is the depth target of the scene the chain has taken in this frame (its camera's)
bool temporal_scene_depth_is(const Texture* depth);
/// (longshot) The same, and the scene's camera carries a jitter (its projection's offset as read back from its uniform
/// buffer: the hook sites jitter.view*); asked anew each time (vk_draw.cpp tie_bias_wanted)
bool temporal_scene_depth_jittered(const Texture* depth);
/// (longshot) After temporal_note_scene_draw, by the same draw: when that draw took the scene camera, publishes what
/// temporal_scene_depth_jittered answers, for the draw's depth level and layer (level 0 layer 0 only) and only when the host
/// jittered that camera's view (jitter_tie_bias.h engine_jitter; wide: the host's wide ratio, LsVkHost::aspect_ratio)
void temporal_note_tie_scene(const Texture* depth, uint32_t level, uint32_t layer, float wide);
VkImageView temporal_reshade_depth(VkCommandBuffer cmd, uint32_t width, uint32_t height);

/// (longshot) NVIDIA DLAA before the game's bloom and tone map (pre_bloom.h has where and why): with DLAA and the
/// Upscaler's DLAA before the bloom row on only; off, DLAA stays at the gameplay upscale.
/// A draw of program key that samples what its descriptors list (sampled: vk_draw.cpp gfx_sampled) and draws into colors
/// (n of them): the frame's passes for the learning,
/// and at the learned one DLAA on the scene's linear colour, its picture written back into the scene before that draw reads it
/// (outside a pass: the open one is ended first). The gameplay upscale then copies its input (temporal_upscale). Without DLAA
/// or for a draw that neither reads nor writes the scene it costs two atomic loads and a look through the lists. True: it
/// recorded commands of its own (the pass ended, DLAA's passes and its actor motion's draws, whether DLAA then drew or not):
/// the pipeline, viewport, vertex streams and descriptors bound are not the draw's any more (vk_draw.cpp: bound().reset())
bool temporal_pre_bloom(VkCommandBuffer cmd, uint64_t key, const std::vector<const Texture*>& sampled, Texture* const* colors,
                        int n);
/// (longshot) The engine takes the scene's linear colour before the tone map (temporal_pre_bloom wanted for this run and
/// mode): DLSS makes its feature for HDR colour then, with its own exposure (vk_dlss.cpp prepare)
bool temporal_hdr_input();

/// A gameplay upscale's dispatch (program `key`; vk_draw.cpp's temporal_stand_in finds them: the 4/3 network
/// at the game's usual 3/4, the same-size pass at full size, and one network of its own for each other
/// share): its input as it samples it (in, in_view) and its output's storage view (out at level 0). known: one of the
/// gameplay networks by its key; else a network of that shape (the fixed shares' own), taken only when its input is this
/// frame's scene and its output the picture, and left to run without a word otherwise. true: the engine wrote the output
/// (the dispatch is left out); false: the network runs, the reason logged. With a spatial choice (temporal_spatial)
/// the same dispatches get its scaler in place of an engine
bool temporal_upscale(VkCommandBuffer cmd, uint64_t key, bool known, Texture* in, VkImageView in_view, Texture* out,
                      VkImageView out_view, uint32_t out_level, VkImageView out_attach_view = VK_NULL_HANDLE,
                      bool encoded = false);
/// The same where a game has no upscale at the picture's own size, and the last draw of its anti-aliasing writes the picture
/// (game_shaders::Role::UpscalerFull on that draw): an engine's native anti-aliasing in that draw's place, from its first
/// texture into its target. False: the draw is the game's.
/// encoded: the draw's target is an 8-bit sRGB picture, and its first texture holds the scene, linear light or 8-bit sRGB, in the
/// top left of a target of the picture's size (a game that keeps its targets and draws less of them, its camera's place named by the package:
/// camera_block.h). The upscaler chosen then draws the scene there from whatever part of the picture's size it has, MAKO too
bool temporal_full_draw(VkCommandBuffer cmd, uint64_t key, Texture* in, VkImageView in_view, Texture* out, bool encoded = false);
/// (longshot) The same dispatches, whichever upscaler then draws (vk_draw.cpp world_depth_at, before any of them): while a mod's
/// World root asks for the depth test (vk_world_depth.h world_depth_wanted), the frame's scene depth (the camera's, as
/// temporal_note_scene_draw took it) is whole here, and the roots' taps are copied out of it (world_depth_record). Its input
/// must be this frame's scene. Outside a render pass. Without such a root: one relaxed load
void temporal_world_depth(VkCommandBuffer cmd, bool known, const Texture* in, const Texture* out, uint32_t out_level);

/// (longshot) The frame's scene as the mods' world layer draws in it (vk_world_layer.h): the camera temporal_note_scene_draw
/// took this frame (its view-projection and projection, row major, jittered; the jitter in clip space), its depth texture and
/// the scene's size. False when no scene was taken in the last frame, or its depth texture is gone since. The camera is kept
/// only while something asks (world_layer_any() among them)
struct TemporalScene {
    float view_projection[16], projection[16], jitter[2];
    Texture* depth;
    uint32_t width, height;
};
bool temporal_world_scene(TemporalScene& out);
/// (longshot) The gameplay upscale's picture, for the Sharpness row (vk_sharpen.h): the scene sizes whose camera is taken
/// (temporal_scene_size) follow from it, with no engine too
void temporal_note_picture(const Texture* picture, uint32_t level);
/// (longshot) The frame's scene, for the mods' screen effects at beforeUpscale that sample its depth (vk_effects.cpp,
/// fx_depth.h): the camera the gameplay upscale's input was drawn with (its projection, jittered as the picture is) and its
/// depth image, when it is this frame's (or the last one's) and `in` is that input at its size. False otherwise
bool temporal_scene_depth(const Texture* in, TemporalScene& out);
/// (longshot) A depth-aspect view of the scene's depth for a screen effect to sample, the depth moved to
/// DEPTH_STENCIL_READ_ONLY_OPTIMAL in cmd (outside a pass) and kept alive for the frame; VK_NULL_HANDLE when none can be
/// made. The view is the upscalers' own cache's, let go when any texture is destroyed
VkImageView temporal_scene_depth_view(VkCommandBuffer cmd, Texture* depth);
/// (async DLSS) The scene's depth this frame's DLSS took, in an image of ours the next frame leaves alone (R32F, GENERAL
/// layout), when DLSS ran on the compute queue. The image may be larger than this size: the scene is its top left, texel for
/// texel. Null otherwise: the scene's own depth is there
VkImageView temporal_tail_depth(uint32_t width, uint32_t height, bool* reversed = nullptr);
/// (RX_VK_VRS=adaptive) Current-frame scene colour and optional motion views produced by dlss_prep.comp / actor
/// motion for `frame` at render size `rw x rh` (all in VK_IMAGE_LAYOUT_GENERAL, with image extent `in_w x in_h >= rw x rh`).
/// False when no temporal prep ran for this frame (e.g. dlss=0 Game's own upscaler without FG inputs).
struct TemporalVrsInputs {
    VkImageView color = VK_NULL_HANDLE;
    VkImageView motion = VK_NULL_HANDLE;
    uint32_t in_w = 0, in_h = 0;
    bool color_sqrt_encoded = false;
    bool history_reset = false;
};
bool temporal_vrs_inputs(uint64_t frame, uint32_t rw, uint32_t rh, TemporalVrsInputs& out);

/// Once a frame (the game's present): after 120 frames without an upscale by an engine (off, or the upscale not taken) the
/// engine's own state, the chain's images and deferred frees are let go, so their video memory comes back. Nothing to do
/// costs one atomic load
void temporal_idle();
/// (longshot, smoothness) RX_VK_DLSS_PREWARM (on by default; 0: off): DLSS's feature made before the game's first 3D frame. Its creation (NGX's
/// CreateFeature, 70-120 ms of the replay thread in play, 33-50 ms headless) and the chain's first evaluate and pipelines were
/// all in the first gameplay frame after a load. temporal_prewarm makes them in a light frame (the title, the file select, a
/// loading screen: fewer draws than texture_ahead::kLightDraws) once NGX has started, for the size the game presents at
/// (temporal_note_present) and the Upscaler row's DLSS or DLAA, with one evaluate (reset) on the chain's cleared images.
/// The first gameplay frame then finds it made. A key that misses is made again there, as before, and logged with its why.
/// Also (vk_dlss.cpp prepare): DLSS at a full-size frame takes the scaled mode that holds it, not a DLAA-mode feature
bool temporal_prewarm_on();
/// At each recording's start on the replay thread (cmd: its first command buffer). With RX_VK_DLSS_PREWARM=0 it only asks
/// the upscalers at the first one in a run with no window (HOS_HEADLESS: no start-up screen asks them, and NGX's ~450 ms start
/// fell into the first gameplay frame of every test run; RX_VK_PROBE_HEADLESS=0: not asked)
void temporal_prewarm(VkCommandBuffer cmd);
/// The draws of the last frame (vk_replay.cpp status_tick) and the size of the picture the game presented (do_present)
void temporal_note_frame(int64_t draws);
void temporal_note_present(uint32_t width, uint32_t height);
/// (longshot) The game asked for its gameplay upscale (temporal_upscale, fsr3_upscale, taau_stand_in, upscale_stub or
/// native dispatch) in this frame or the two before: it draws a 3D scene now, whether or not an engine then drew it.
/// Not in its own menus, movies and loading screens. Without the lock (an atomic frame number)
bool temporal_scene_now();
/// Stamp this frame as having drawn a validated 3D gameplay upscale (multi-route partner to temporal_scene_now).
void temporal_note_scene();
/// Validate a gameplay upscale dispatch (known network, or colour-pair upscale matching this frame's 3D scene camera)
/// and stamp temporal_scene_now(). Also records the picture size (note_output) so scene cameras stay tracked with no engine.
bool temporal_note_scene_upscale(bool known, const Texture* in, const Texture* out, uint32_t out_level);
void temporal_reset_failure();
/// (longshot) A camera cut between the frame before and this one (dlss_math::camera_cut on this frame's reprojection and
/// projection): every user of the motion then makes none and starts its history again, with this one test: the chain
/// (draw_engine, so DLSS, DLAA, DLSS 5, FSR 4, XeSS and FSR 3.1 through f.reset, and both DLSS Frame Generations, NGX's
/// through f.reset and Streamline's through the motion), fg_inputs, and FSR 3.1's frame interpolation's own inputs
/// (vk_fsr3_inputs.cpp prepare). RX_VK_DLSS_CUT=0: never. Logged once a frame, the first 20 and then every 100th
bool temporal_camera_cut(const float reproject[16], const float projection[16]);

/// For the renderer's status line (vk_replay.cpp status_tick): while an engine draws, its details since the last call into b
/// ("; DLSS: jitter ..., actor motion ..., its images ... MB") and temporal_mode(); else 0 and b left alone
int temporal_status(char* b, size_t n);

/// The scene's width (axis 0) or height (1) for the host's camera jitter (the hook sites jitter.view*, HOS_OPT_DLSS_JITTER_W and _H):
/// 0 when there is to be none (no engine drawing, RX_VK_DLSS_JITTER=0, or RX_VK_FSR_JITTER=0 with FSR 3.1 on the chain). Axis 2: the jitter sequence's length for the
/// engine's scale (dlss_jitter_phases, HOS_OPT_DLSS_JITTER_PHASES)
uint32_t temporal_jitter_size(int axis);
/// One completed sample shared by DLSS, FSR 4 and FSR 3.1 on the chain; all zero while inactive.
LsVkJitter temporal_jitter_sample();
/// The camera jitter of a game whose code puts none on its projection (its package sets RX_VK_VIEW_JITTER): a draw of the
/// scene's camera into the scene's depth has its viewport moved by px, in pixels, x right and y down. False: not this draw.
/// The chain's camera then has the offset as if the projection had it, so that all that takes the jitter off is the same
bool temporal_view_jitter(const Texture* depth, float px[2]);
/// The jitter of a scene camera as the game's block has it, in clip space: what the game's code put on the projection, or, where
/// the renderer moves the viewport, that offset alone, put on both matrices (row-major)
void temporal_camera_jitter(const Texture* depth, uint32_t width, uint32_t height, float current[16], float projection[16],
                            float jitter[2]);

// ---- what an engine is given and does ----

/// One of the chain's images: GENERAL before and after an engine's evaluation
struct TemporalImage {
    VkImage image = VK_NULL_HANDLE;
    VkImageView view = VK_NULL_HANDLE;
    VkFormat format = VK_FORMAT_UNDEFINED;
    uint32_t width = 0, height = 0;
    VkImageUsageFlags usage = 0;
};
/// One frame's evaluation. color: the scene as the network samples it (tonemapped, square-root encoded: LDR, RGBA16F; linear
/// light past 1 with the game's native HDR for an engine whose hdr() says it takes that, its output then linear as well);
/// depth: R32F in [0, 1], not reversed (reversed, 1 - d, for an engine with fsr_depth where the projection puts the near
/// plane at 0: FSR 3.1; depth_reversed says so); motion: RG16F in render pixels, towards the frame before, the jitter taken off. They
/// are as large as the engine asked (in_w x in_h), the frame's part at the top left. output: RGBA16F, at the output's size
/// (DLAA, FSR's native AA: the render size)
struct TemporalFrame {
    TemporalImage color, depth, motion, output;
    TemporalImage mask;         // (where to trust this frame over the history, 0 to 1, as large as color: a game's own DLSS's; no image: none)
    int nr_scale = 100;         // (longshot) DLSS 5's working size this frame, a percent of the picture (vk_dlss.cpp dlss_nr_chain)
    uint32_t render_w = 0, render_h = 0;
    float jitter[2]{};          // (the scene's sub-pixel offset this frame, in render pixels, x right and y down)
    bool reset = false;         // (no history: the first frame, or one after a gap or a camera cut the chain saw)
    float near_z = 0.1f, far_z = 1000.0f, fov_y = 1.0f;   // (the scene's projection's, when it is a plain perspective one)
    float projection[16]{};     // (longshot) the scene's projection without this frame's jitter: FSR 3.1's depth constants
    uint32_t jitter_phases = 8; // (longshot) the length of the jitter's sequence the host runs (dlss_jitter_phases)
    /// (longshot) depth holds 1 - d (the engine's fsr_depth, where the projection puts the near plane at 0: FSR 3.1). Anything
    /// else that reads this frame's depth (frame generation, other passes) must look here, not assume the plain depth
    bool depth_reversed = false;
    /// (longshot) True when output is the final network storage image and expects max(c, 0)^2 (skips dlss_out.comp).
    bool square_output = false;
};
namespace reactive { struct Mask; }
/// The mask f's engine takes: the one the game handed over, else the one of the scene's transparent draws (vk_reactive.h). false: none
bool temporal_mask(VkCommandBuffer cmd, const TemporalFrame& f, reactive::Mask& out);
/// An engine: plain functions, each called with the chain's lock held, on the recording thread
struct TemporalEngine {
    const char* name;           // (for the log and the status line: "NVIDIA DLSS", "AMD FSR 4")
    const char* short_name;     // ("DLSS", "FSR")
    /// Once, before its first upscale: false when it cannot run here (it says why in the log)
    bool (*start)();
    /// Ready to scale rw x rh into ow x oh, made again when its sizes or settings changed (cmd: what that records). in_w and
    /// in_h: how large the inputs are to be (the most the render size can be for what it made). 1 ready, 2 ready and made
    /// just now (a new history), 0 not this frame (*why: the reason), -1 failed for good (*why too).
    /// native_aa requests the engine's native anti-aliasing feature even if an upscale feature accepts these dimensions.
    int (*prepare)(VkCommandBuffer cmd, uint32_t rw, uint32_t rh, uint32_t ow, uint32_t oh, bool native_aa,
                   uint32_t* in_w, uint32_t* in_h, const char** why);
    /// Records the frame: false when it failed (for good: the game's upscale from then on)
    bool (*evaluate)(VkCommandBuffer cmd, const TemporalFrame& f);
    /// What it made, let go (its feature or context): the chain unused for a while, or another engine chosen. Work in flight
    /// may still use it, so what it frees goes through later
    void (*release)();
    /// Its own video memory for the status line, in bytes (0: not known)
    uint64_t (*memory)();
    /// Whether what prepare made takes HDR colour (past 1: the game's native HDR), which the chain then gives it as linear
    /// light, unclamped, and takes back linear; null or false: LDR colour, square-root encoded, clamped to 0..1 (an LDR
    /// engine fed more would misread it)
    bool (*hdr)() = nullptr;
    /// (longshot) The depth as FSR's own passes take it: reversed (1 at the near plane) where the game's projection puts the near
    /// plane at 0 (fsr3_math.h camera_from_projection's flip_depth). AMD FSR 3.1 (vk_fsr3.cpp): its passes are built for that
    bool fsr_depth = false;
    /// (longshot) An evaluation that fails is for that frame only (the network draws it, and the next frame starts a new
    /// history), not for good: FSR 3.1, whose constants come from the frame's stream
    bool retry = false;
    /// Whether the most recent failed evaluation can be retried on the next frame.
    bool (*retry_evaluation)() = nullptr;
    /// (longshot) True when evaluate() can square perceptual output directly into final storage view (skipping dlss_out.comp).
    bool fuses_output = false;
};
/// What a game hands its own DLSS (NOP_EVAL_DLSS), for this frame. The colour is taken and given back as the textures hold it,
/// encoded for the screen; what is read of each starts at its base and is render_w x render_h large
struct TemporalGiven {
    Texture *color = nullptr, *depth = nullptr, *motion = nullptr, *output = nullptr;
    const Texture* mask = nullptr;   // (mask_view's)
    VkImageView motion_view = VK_NULL_HANDLE;
    VkImageView mask_view = VK_NULL_HANDLE;   // (where to trust this frame over the history, 0 to 1; null: the game has none)
    int32_t color_base[2]{}, depth_base[2]{}, motion_base[2]{}, mask_base[2]{}, output_base[2]{};
    uint32_t render_w = 0, render_h = 0, out_w = 0, out_h = 0;
    float jitter[2]{};         // (as TemporalFrame's)
    float motion_scale[2]{};   // (the motion times this: as TemporalFrame's)
    bool reset = false, depth_reversed = false, hdr = false;
    VkFormat color_as = VK_FORMAT_UNDEFINED;   // (what the colour's texels are, encoded: its image may have been made for another format)
    bool linear_output = false;   // (the colour is read as sRGB and the output holds light: the game takes linear light from it)
    VkFormat output_as = VK_FORMAT_UNDEFINED;   // (the same of the output's: what its texels are to be)
    bool output_takes = false;   // (a picture can be put there: as its image is made, or in a format it holds the texels of)
};
/// The game evaluates its own DLSS: the upscaler chosen draws it, with the game's own motion and jitter in place of the
/// chain's. A game may only smooth the picture by it, at the size it draws at, and enlarge that by a program of its own after:
/// then the upscaler draws there, from these inputs (temporal_given_upscale), and this one is left as the copy it was. true: drawn
bool temporal_given(VkCommandBuffer cmd, const TemporalGiven& g);
/// Whether the texture of this number is one a game lately handed its own DLSS and an upscaler that needs telling what was blended
/// on it: a draw into it then says so (temporal_given_blended), before it is made. The mask is where the two pictures differ: a
/// sight, a panel, drawn on the finished picture with the motion of what is behind
bool temporal_given_target(uint32_t id);
void temporal_given_blended(VkCommandBuffer cmd, Texture* color, bool blends);
/// The scaled copy in place of a game's own DLSS where a blit between the two images is not one: the colour is sRGB and the output
/// holds light (linear_output), or an image was made for another format than its texels are in now (a game that turns to HDR keeps
/// its addresses). Of g only the pictures are read. false: nothing was written
bool temporal_given_scaled(VkCommandBuffer cmd, const TemporalGiven& g);
/// Whether `in` holds the picture of a game's own DLSS this frame (its output, or the colour it was handed, which a game may
/// copy that back over): what enlarges it is the game's upscale
bool temporal_was_given(const Texture* in);
/// That upscale, from in (temporal_was_given) into out, whose texels it writes as `as`: by the engine, or the Upscaler's Off or
/// MAKO. false: the game's runs
bool temporal_given_upscale(VkCommandBuffer cmd, uint64_t key, const Texture* in, Texture* out, VkFormat as);
/// Runs f a few frames on, to free what work in flight may still use. Called by the engines with the chain's lock held
void temporal_later(std::function<void()> f);
/// The same where the chain's lock is not held: it takes it (vk_dlss.cpp's dlss_fg_idle, on the present's path)
void temporal_later_unheld(std::function<void()> f);

} // namespace lsvk
