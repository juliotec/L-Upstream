// (longshot) The Direct3D 12 back end's draws and dispatches (d3d_draw.cpp, docs/d3d12.md section 4): what the replay asks of
// them. Everything here runs under replay_mu, on the open command list.
#pragma once

#include <functional>

#include "d3d_internal.h"

namespace d3d {

/// A draw as the op stream gives it (NOP_DRAW, NOP_DRAW_IDX)
struct DrawArgs {
    int prim = 0;          // NVNdrawPrimitive
    bool indexed = false;
    int itype = 0;         // NVNindexType: 0 u8, 1 u16, 2 u32
    int first = 0, count = 0;
    int base_vertex = 0, base_instance = 0, instances = 1;
    uint64_t ibuf = 0;     // the index buffer's GPU address
};

/// For a graphics pass of the back end's own (d3d_actor.cpp), under replay_mu:
/// what it takes from the rings, taken again when the open list went to the GPU on the way (d3d_draw.cpp take_all)
bool own_take(const std::function<bool()>& take);
/// (in own_take) a slot of the view ring: where the CPU writes its view and where a root table points at it; false: no room
bool own_view(D3D12_CPU_DESCRIPTOR_HANDLE* cpu, D3D12_GPU_DESCRIPTOR_HANDLE* gpu);
struct GuestRange {
    uint64_t addr = 0, bytes = 0;
};
/// (in own_take) where the GPU reads each range of the game's memory as a root SRV or an index buffer: the pool opened in place or
/// its mirror, put in that state on the open list; 0 for a range that cannot be (no such pool, or a live copy over it). false: no list
bool ranges_in_place(const GuestRange* r, size_t n, D3D12_GPU_VIRTUAL_ADDRESS* va);
/// The open list itself with the back end's descriptor heaps set; list_state_lost() once the pass is recorded. null: none
ID3D12GraphicsCommandList* own_list();

/// A mesh draw as the op stream gives it (NOP_DRAW_MESH, nvn_p_draw_mesh). kind 0: direct, x the first task workgroup and y the
/// count; 1: indirect, {count, first} at `indirect`, which a GPU pass may write; 2: the same with a draw count at count_addr
struct MeshArgs {
    int kind = 0;
    int x = 0, y = 0, z = 0, max = 0, stride = 0;
    uint64_t indirect = 0, count_addr = 0;
};

/// The draw for the bound state into the bound targets; false when it is left out (the caller counts it)
bool draw(const State& s, const Attachment color[8], const Attachment& depth, const DrawArgs& a);
/// A mesh draw of the bound mesh program (Eden's compute fallback: its task and mesh stages as compute dispatches, their records
/// drawn by a vertex stage made for them); false when it is left out
bool draw_mesh(const State& s, const Attachment color[8], const Attachment& depth, const MeshArgs& m);
/// A dispatch of the bound compute program (s.grid holds its group counts); false when left out
bool dispatch(const State& s);
/// A dispatch whose group counts the GPU reads at addr (NOP_DISPATCH_INDIRECT): from the pool opened in place there, so what an
/// earlier pass wrote is what it takes. false: left out (the arguments are not in a pool opened in place)
bool dispatch_indirect(const State& s, uint64_t addr);
/// The colour types a draw into these targets writes with (the fragment stage's outputs' types: a program's key holds them)
void colour_types(const Attachment color[8], const Attachment& depth, uint8_t types[8]);
/// The colour types of the draws after a NOP_SET_RT the replay has not reached (colour_types', no target or view made)
void colour_types_ahead(const nvn_p_set_rt& rt, uint8_t types[8]);
/// (replay_mu; d3d_replay.cpp translate_ahead) The program a draw (a mesh draw's too) or a dispatch further on asks for with the
/// state s the replay will have there, its translation started now when it is not made (its front end here, its back half on a
/// worker), as the replay's draw would. Not null: it is being translated
const void* program_ahead(const State& s, bool compute, const uint8_t types[8]);
/// NOP_BARRIER: the GPU's work before it done with its writes before the work after it starts
void barrier();
bool draw_log_on();   // (RX_D3D12_LOG_DRAWS: the frame being logged is recorded now)
/// (d3d_present.cpp, each present) RX_D3D12_LOG_DRAWS_BUSY=<draws>: the draw log takes the frame five presents after the first one
/// that recorded that many draws
void draw_log_present(int64_t number, int64_t frame_draws);
void draws_frame_end();   // (at each present: the bounce's homes age)
/// (replay_mu, at each present, no list open) The pipeline store's graphics pipelines made again from their shaders, in place
/// of the ones its blobs made; those are let go once the GPU is past the work that drew with them (docs/d3d12.md section 3.7)
void fallback_warp_counters(int64_t present);   // (a present, a list open) the shared warp's waits that gave up, logged
void pipes_remade(int64_t present);
void pipes_let_go(int64_t present);   // (after pipes_remade) the pipelines unused longest let go, made again when asked for
/// (replay_mu) the op stream writes [dst, dst + n) from the CPU (a clear, a copy, a uniform update): the open list's uniform
/// copies over it are not given again
void homes_stream_write(uint64_t dst, uint64_t n, const char* what);
/// (replay_mu) the CPU is about to write bytes to [dst, dst + n) in the stream's order, now (a counter's report, a small clear):
/// where the bounce has homes over it, they are given up, their live copies back first, and the GPU writes the bytes there too. The write is collected at the next submit only, and a pass
/// of this one that took the home went on from the counter as it was before its clear
void homes_written_now(uint64_t dst, uint64_t n, const void* bytes);
/// (replay_mu) A buffer copy recorded on the GPU, where the stream has it: between the pools opened in place, from the bytes the
/// source has now when no GPU work writes it (the CPU may write the next frame's there before the GPU comes to the copy), which
/// *bytes then holds. false: nothing recorded (a side outside the pools opened in place, or no room)
bool copy_b2b(uint64_t dst, uint64_t src, uint64_t n, std::vector<uint8_t>* bytes);
/// (frame_info, the log) The buffer copies made so on the GPU, from the CPU's bytes and from the pools, and those left to the CPU
void copy_b2b_stats(int64_t* bytes_now, int64_t* in_place, int64_t* on_cpu);
/// (any thread: the retirer, once it wrote) a buffer copy, a clear or an event word written to guest memory [dst, dst + n) once
/// the GPU passed the work before it: the open list's uniform copies over it are not given again
void cbuf_retired_write(uint64_t dst, uint64_t n);
/// The present the draw log's frame follows; -1 while there is none
int64_t draw_log_frame();
/// (d3d_present.cpp, the logged frame's present) what to log once the GPU ran the frame: its indirect mesh draws' arguments as
/// the GPU left them in guest memory (null: none)
std::function<void()> draw_log_after();
/// (frame_info, the log) draws made, and those left out by why
void draw_stats(int64_t* drawn, int64_t* no_program, int64_t* no_pipeline, int64_t* other);
/// (replay_mu) One left out by the replay itself, before a draw or a dispatch here: counted under why, a string that stays
void left_out(const char* why);
/// (replay_mu; d3d_present.cpp, each 600 presents) A line with what was left out since the last one, by reason, the most first
/// (none: no line)
void left_out_report();
/// (replay_mu, at a present) the passes so far (draws into other targets than the draw before's) and the bytes of the ranges GPU
/// work wrote in VRAM that went back to the game's memory
void draw_counts(int64_t* passes, int64_t* back_bytes);

}  // namespace d3d
