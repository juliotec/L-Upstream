# The headset's checks (tests/README.md): its rules and its thread's lifetime (vk_headset.cpp).
ls_test(headset_rules SOURCES headset_rules.cpp CUTS headset_rules FLAGS -Wall -Wextra)
ls_test(stereo_rules SOURCES stereo_rules.cpp CUTS stereo_rules FLAGS -Wall -Wextra)
ls_test(stereo_submissions SOURCES stereo_submissions.cpp CUTS stereo_submissions FLAGS -Wall -Wextra)
ls_test(eye_passes SOURCES eye_passes.cpp CUTS stereo_echo NEEDS vulkan_headers INCLUDES "${REPO}" FLAGS -Wall -Wextra -Wno-missing-field-initializers)
ls_test(eye_pictures SOURCES eye_pictures.cpp CUTS eye_pictures_header eye_pictures NEEDS vulkan_headers INCLUDES "${REPO}" FLAGS -Wall -Wextra)
ls_test(eye_copies SOURCES eye_copies.cpp CUTS upload_layout_guard eye_depth_fill eye_regions NEEDS vulkan_headers FLAGS -Wall -Wextra -Wno-missing-field-initializers)
ls_test(eye_uploads SOURCES eye_uploads.cpp CUTS upload_layout_guard upload_both_eyes NEEDS vulkan_headers FLAGS -Wall -Wextra)
ls_test(eye_cameras SOURCES eye_cameras.cpp CUTS stereo_rules eye_copies stereo_uniforms INCLUDES "${REPO}" FLAGS -Wall -Wextra
        -Wno-missing-field-initializers)
ls_test(eye_world_layer SOURCES eye_world_layer.cpp CUTS eye_world_layer INCLUDES "${REPO}" FLAGS -Wall -Wextra)
ls_test(headset_close_gpu SOURCES headset_close_gpu.cpp CUTS headset_close_gpu FLAGS -Wall -Wextra -Wno-unused-parameter
        -Wno-missing-field-initializers)
ls_test(headset_start_close SOURCES headset_start_close.cpp NO_DOCTEST CUTS headset_life headset_start_close NEEDS unix
        FLAGS -Wall -Wextra -Wno-unused-parameter)
ls_test(headset_panel SOURCES headset_panel.cpp CUTS headset_panel INCLUDES "${REPO}/gpu/vk" FLAGS -Wall -Wextra)
ls_test(headset_panel_move SOURCES headset_panel_move.cpp CUTS headset_panel_move INCLUDES "${REPO}/gpu/vk" FLAGS -Wall -Wextra)
ls_test(headset_controls SOURCES headset_controls.cpp CUTS headset_controls INCLUDES "${REPO}/gpu/vk" FLAGS -Wall -Wextra)
ls_test(headset_controls_reader SOURCES headset_controls_reader.cpp CUTS headset_controls headset_controls_reader
        INCLUDES "${REPO}/gpu/vk" FLAGS -Wall -Wextra -Wno-unused-parameter -Wno-unused-const-variable -Wno-unused-function)
ls_test(headset_laser_pointer SOURCES headset_laser_pointer.cpp CUTS headset_laser_pointer FLAGS -Wall -Wextra -Wno-missing-field-initializers)
ls_test(headset_panel_picture SOURCES headset_panel_picture.cpp CUTS headset_panel_picture FLAGS -Wall -Wextra -Wno-missing-field-initializers)
ls_test(headset_queue SOURCES headset_queue.cpp CUTS headset_queue_mutex headset_queue_hold headset_held FLAGS -Wall -Wextra
        -Wno-unused-parameter)
ls_test(headset_eyes SOURCES headset_eyes.cpp CUTS headset_eyes_type headset_eyes_layouts headset_eyes_copies headset_eyes_kept headset_eyes_shown
        headset_eyes_pose headset_eyes_barrier headset_eyes_write headset_eyes_frame NEEDS vulkan_headers INCLUDES "${REPO}/third_party/openxr/include" FLAGS -Wall -Wextra -Wno-missing-field-initializers)
# The fake OpenXR runtime (scripts/fake_headset, docs/dev/reference/fake-headset.md): its rules without a GPU, and a whole
# session on a Vulkan device (LS_GPU=1). Linux's alone, as the runtime is (its Vulkan loader's name, stat's fields); by the
# system's name, which every CMake this file takes has (LINUX comes with 3.25)
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
  ls_test(fake_headset SOURCES fake_headset.cpp CUTS fake_openxr NEEDS vulkan_headers
          INCLUDES "${REPO}/third_party/openxr/include" LIBS ${CMAKE_DL_LIBS} FLAGS -Wall -Wextra -Wno-missing-field-initializers)
  find_library(LS_VULKAN_LOADER vulkan)
  if(LS_VULKAN_LOADER)
    ls_test(fake_headset_vulkan SOURCES fake_headset_vulkan.cpp NO_DOCTEST CUTS fake_openxr NEEDS vulkan_headers
            INCLUDES "${REPO}/third_party/openxr/include" LIBS ${LS_VULKAN_LOADER} ${CMAKE_DL_LIBS}
            FLAGS -Wall -Wextra -Wno-missing-field-initializers LABELS gpu TIMEOUT 60)
  elseif(LS_STRICT)
    message(SEND_ERROR "renderer/fake_headset_vulkan needs the Vulkan loader (libvulkan), which was not found")
  endif()
endif()
