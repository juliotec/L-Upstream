// (longshot, #1280) Every function the renderer gives the host (LsVkRenderer, vk_api.h) behind cxx_escape's Entry: a C++
// exception out of one is said, with the function's name, and stops the game (cxx_escape.h escaped), where it went on into the
// host's C and ended the game with exception 0x20474343. One more call a function, which cannot be inlined across the table anyway.
// gpu/vk/tests/fatal/cxx_escape.cpp checks that this list is every member of LsVkRenderer but version.
#pragma once
#include "cxx_escape.h"
#include "vk_api.h"

namespace lsvk {

inline void guard_renderer(LsVkRenderer& t) {
#define LSVK_GUARD(m) cxx_escape::Entry<&LsVkRenderer::m>::wrap(t, #m)
    LSVK_GUARD(start);
    LSVK_GUARD(resize);
    LSVK_GUARD(describe);
    LSVK_GUARD(stats);
    LSVK_GUARD(nvn_submit);
    LSVK_GUARD(nvn_fence);
    LSVK_GUARD(nvn_pushed);
    LSVK_GUARD(nvn_replayed);
    LSVK_GUARD(nvn_wait);
    LSVK_GUARD(wait_writebacks_reading);
    LSVK_GUARD(nvn_finish);
    LSVK_GUARD(nvn_present);
    LSVK_GUARD(nvn_register_texture);
    LSVK_GUARD(nvn_register_sampler);
    LSVK_GUARD(nvn_set_texture_pool_size);
    LSVK_GUARD(nvn_texture_released);
    LSVK_GUARD(nvn_program_released);
    LSVK_GUARD(nvn_read_texels);
    LSVK_GUARD(nvn_write_texels);
    LSVK_GUARD(nvn_invalidate);
    LSVK_GUARD(nvn_pool_created);
    LSVK_GUARD(guest_imported);
    LSVK_GUARD(nvn_vmap_changing);
    LSVK_GUARD(nvn_texture_created);
    LSVK_GUARD(nvn_texture_letters);
    LSVK_GUARD(nvn_storage_copying);
    LSVK_GUARD(nvn_storage_moves);
    LSVK_GUARD(nvn_storage_moving);
    LSVK_GUARD(nvn_event_signal);
    LSVK_GUARD(nvn_submit_q);
    LSVK_GUARD(nvn_fence_q);
    LSVK_GUARD(option_set);
    LSVK_GUARD(jitter_sample);
    LSVK_GUARD(frame_info);
    LSVK_GUARD(shot);
    LSVK_GUARD(nvn_program_created);
    LSVK_GUARD(nvn_invalidate_quick);
    LSVK_GUARD(output_preview_stage);
    LSVK_GUARD(output_preview_retired);
    LSVK_GUARD(output_trial_phase);
    LSVK_GUARD(output_trial_publish);
    LSVK_GUARD(nvn_present_trial);
    LSVK_GUARD(settings_apply);
    LSVK_GUARD(capabilities);
    LSVK_GUARD(renderer_status);
    LSVK_GUARD(renderer_action);
    LSVK_GUARD(renderer_effects);
    LSVK_GUARD(output_preview);
    LSVK_GUARD(startup_view);
    LSVK_GUARD(frame_stats);
    LSVK_GUARD(shot_full);
    LSVK_GUARD(shot_pair);
    LSVK_GUARD(frame_samples);
    LSVK_GUARD(nvn_skip_tail_wait);
    LSVK_GUARD(pipeline_list);
    LSVK_GUARD(display_refresh_mhz);
    LSVK_GUARD(pipeline_builds);
#undef LSVK_GUARD
}

}   // namespace lsvk
