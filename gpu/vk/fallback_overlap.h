// The mesh fallback's draws in batches, their compute side by side (vk_draw.cpp, RX_VK_FALLBACK_OVERLAP). gpu/vk/tests/fallback/fallback_overlap.cpp
//
// (longshot) On a GPU without mesh shaders each task and mesh draw runs as compute that writes the draw's vertex records, then
// draws them (issue 640). The game's plants make many small ones: in Zora's River ~175 a frame, most of 2 task and ~7 mesh
// workgroups of 32 threads. One after another, behind the full barriers that order each draw's fills, task stage, mesh stage
// and draw, a GCN GPU of 36 compute units ran each alone and idled: 10.3 ms of a 24.3 ms frame on an RX 580 (RADV).
//
// Batched, up to 2^shift such draws in a row each take a slice of the one records area (its header, then the area's words >>
// shift), and their fills, task stages and mesh stages are recorded at the batch's end, each kind side by side behind one
// barrier, then the draws. The stages find their slice by the records address they are pushed and its size in the slice's
// header (emit_spirv.h MESH_FALLBACK_AREA_WORD: the area's words >> shift, over a record's words: emit_spirv_mesh.cpp
// FallbackFit), so a slice never writes past its end: records past it are left out, as past the whole area they always were.
// The slices are cut from the initial area (mesh_area::first_words: 32 MiB at <= 2048 MiB scaling to 128 MiB / MESH_FALLBACK_RECORD_WORDS
// at >= 3584 MiB on discrete GPUs), whatever the records area grew to, for direct batches. A direct draw takes a slice only
// when every record it may write is sure to fit (records_bound). With RX_VK_FALLBACK_OVERLAP_INDIRECT, up to 4 indirect draws
// can also share non-overlapping slices of slot 0's current records area in an indirect-only batch (never mixed with direct
// draws) when their conservative worst-case bound (MESH_FALLBACK_CAPACITY * per_workgroup) fits the slice and extra task
// payloads stay within the 18 MB budget.
#pragma once
#include <cstdint>

namespace fallback_overlap {

// (the most slices: their payload buffers are a recording thread's each, ~6.5 MB with a task stage)
constexpr uint32_t kMaxShift = 4;
/// The task workgroups a batched draw may have: a batch's slots past the first have a payload for this many (the plants' draws
/// have 1 to 4; the full dispatch's 2048 would be ~6.5 MB a slot)
constexpr uint32_t kSlotTaskGroups = 64;

/// The shift for a batch of up to `draws` draws: the slices are the largest power of two not over it (2 to 16), 0 (none) under 2
inline uint32_t slice_shift(uint32_t draws) {
    uint32_t s = 0;
    while (s < kMaxShift && (2u << s) <= draws) s++;
    return s;
}

/// Default batch width for RX_VK_FALLBACK_OVERLAP when unset: 4 on <= 3.5 GiB discrete GPUs (slice_shift floors 4..7
/// to 4 anyway, halving extra slot payloads and doubling per-slice records room alongside mesh_area::first_words);
/// 8 elsewhere (integrated, > 3.5 GiB, or unknown heap).
inline int default_draws(bool fallback_all, bool integrated, uint64_t vram_heap) {
    if (!fallback_all) return 0;
    if (!integrated && vram_heap && vram_heap <= (3584ull << 20)) return 4;
    return 8;
}

/// A slice's bytes: the header and the area's words >> shift. With a header of 8 words and an area a multiple of 64 words each
/// slice starts 16-byte aligned, as the records' vector accesses promise
inline uint64_t slice_bytes(uint32_t header_words, uint32_t area_words, uint32_t shift) {
    return (uint64_t)(header_words + (area_words >> shift)) * 4;
}

/// The records a slice holds of a program with record_words a record: as the stages count them, the slice's area over a record's
/// words ((area >> shift) / words, the same number as (area / words) >> shift)
inline uint64_t slice_fit(uint32_t area_words, uint32_t record_words, uint32_t shift) {
    return (uint64_t)(area_words / (record_words ? record_words : 1)) >> shift;
}

/// The most records a direct draw of `groups` workgroups writes: with a task stage each of a task workgroup's threads starts at
/// most one mesh workgroup; a mesh workgroup writes at most its primitives' corners (per_workgroup)
inline uint64_t records_bound(bool task, int32_t groups, uint32_t task_threads, uint32_t per_workgroup) {
    const uint64_t g = groups > 0 ? (uint64_t)groups : 0;
    const uint64_t workgroups = task ? g * (task_threads ? task_threads : 1) : g;
    return workgroups * per_workgroup;
}

/// Whether a draw takes a slice: direct, and every record it may write fits
inline bool fits_slice(bool indirect, bool task, int32_t groups, uint32_t task_threads, uint32_t per_workgroup,
                       uint32_t record_words, uint32_t area_words, uint32_t shift) {
    return !indirect && records_bound(task, groups, task_threads, per_workgroup) <= slice_fit(area_words, record_words, shift);
}

// ---- Compact indirect mesh-fallback overlap (RX_VK_FALLBACK_OVERLAP_INDIRECT) ----
// Up to 4 indirect mesh draws (shift <= 2) share non-overlapping slices of slot 0's existing records buffer (0 MB extra
// records VRAM) and a hard-capped (<= 18 MB outstanding live + retired) extra payload pool for task+mesh indirect draws
// (0 MB extra for mesh-only draws). An indirect draw is sliced ONLY when its conservative worst-case record bound
// (MESH_FALLBACK_CAPACITY * per_workgroup) provably fits the slice so zero geometry can ever be discarded, even before
// any GPU census readback.
constexpr uint32_t kMaxIndirectShift = 2;
constexpr uint64_t kIndirectPayloadBudgetBytes = 18ull << 20;

/// Power-of-two indirect batch capacity (0, 2, or 4) for this recording.
constexpr uint32_t indirect_overlap_draws(bool overlap_on, int asked) {
    if (!overlap_on || asked < 2) return 0;
    uint32_t s = 0;
    while (s < kMaxIndirectShift && (2u << s) <= (uint32_t)asked) s++;
    return 1u << s;
}

/// 16-byte-aligned records area words per slice for an indirect batch of 2^shift draws.
constexpr uint64_t indirect_slice_area_words(uint64_t area_words, uint32_t shift) {
    return (area_words >> shift) & ~uint64_t{3};
}

/// Conservative upper bound on records an indirect fallback draw can write: both task+mesh and mesh-only fallback
/// shaders cap active mesh workgroups at `capacity` (MESH_FALLBACK_CAPACITY = 65535), each writing at most
/// `per_workgroup` records (max_primitives * corners).
constexpr uint64_t indirect_records_bound(uint32_t capacity, uint32_t per_workgroup) {
    return (uint64_t)capacity * per_workgroup;
}

/// Maximum records an indirect slice of `slice_area_words` words holds for a program with `record_words` words per
/// record (matching emit_spirv_mesh.cpp FallbackFit: `area / record_words`).
constexpr uint64_t indirect_slice_fit(uint64_t slice_area_words, uint32_t record_words) {
    return record_words ? slice_area_words / record_words : 0;
}

/// Whether an indirect draw is conservatively guaranteed to fit inside a slice of `slice_area_words` words without
/// discarding any geometry.
constexpr bool indirect_fits_area(uint64_t slice_area_words, uint32_t capacity, uint32_t per_workgroup,
                                  uint32_t record_words) {
    if (!capacity || !per_workgroup || !record_words) return false;
    return indirect_records_bound(capacity, per_workgroup) <= indirect_slice_fit(slice_area_words, record_words);
}

/// Effective slice shift for indirect batches given slot 0's `area_words` and the program's conservative worst-case
/// record bound (`capacity * per_workgroup`). Returns 0 (run alone on full `area_words`) unless the conservative bound
/// guarantees every record fits inside the slice.
constexpr uint32_t indirect_slice_shift(uint32_t draws, uint64_t area_words, uint32_t capacity,
                                        uint32_t per_workgroup, uint32_t record_words) {
    if (draws < 2 || area_words < 8 || !capacity || !per_workgroup || !record_words) return 0;
    uint32_t s = 0;
    while (s < kMaxIndirectShift && (2u << s) <= draws) s++;
    while (s > 0 &&
           !indirect_fits_area(indirect_slice_area_words(area_words, s), capacity, per_workgroup, record_words))
        s--;
    return s;
}

/// Byte offset of indirect slice `slot` inside slot 0's records buffer (16-byte aligned).
constexpr uint64_t indirect_slice_offset(uint32_t slot, uint32_t header_words, uint64_t slice_area_words) {
    return (uint64_t)slot * ((uint64_t)header_words + slice_area_words) * 4;
}

/// Direct and indirect draws never mix in the same batch; each respects its own capacity.
constexpr bool batch_has_room(bool batch_empty, uint64_t batch_size, bool draw_indirect, bool batch_indirect,
                              uint32_t direct_cap, uint32_t indirect_cap) {
    if (!batch_empty && draw_indirect != batch_indirect) return false;
    return draw_indirect ? (indirect_cap >= 2 && batch_size < indirect_cap) : (batch_size < direct_cap);
}

/// Whether allocating `needed_bytes` for an extra slot payload keeps total outstanding extra payload VRAM
/// (live slot payloads + retired payloads still awaiting GPU completion) within `budget_bytes`.
/// Replacing an existing slot retires its old buffer rather than freeing it immediately, so replaced bytes remain
/// counted until retirement completes and `fallback_slot_reap()` destroys them.
constexpr bool indirect_payload_within_budget(uint64_t live_extra_bytes, uint64_t retired_payload_bytes,
                                              uint64_t needed_bytes,
                                              uint64_t budget_bytes = kIndirectPayloadBudgetBytes) {
    if (needed_bytes > budget_bytes) return false;
    if (live_extra_bytes > budget_bytes - needed_bytes) return false;
    return retired_payload_bytes <= budget_bytes - needed_bytes - live_extra_bytes;
}

}   // namespace fallback_overlap
