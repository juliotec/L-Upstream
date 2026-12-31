# The game's own rendering's moments and services (tests/README.md).
ls_test(game_renderer SOURCES game_renderer.cpp CUTS game_renderer_head game_renderer_unit game_lists_head game_lists_unit dispatch_over
        NEEDS vulkan_headers
        FLAGS -Wno-missing-field-initializers)
ls_test(list_pass SOURCES list_pass.cpp LIBS ls_recompiler_ir
        INCLUDES "${REPO}/gpu/vk" "${REPO}/gpu/vk/compat" "${REPO}/gpu/compat" "${REPO}/gpu/vk/eden"
        DEFINES LSVK_INCLUDES=2 _CRT_SECURE_NO_WARNINGS NEEDS spirv_headers)
ls_test(submission SOURCES submission.cpp CUTS submit_snapshot_struct submit_job_struct submit_queue INCLUDES "${REPO}/gpu/vk" FLAGS -O2)
