# The mods' world layer in the renderer (tests/README.md; docs/modding/world.md).
ls_test(world_layer SOURCES world_list.cpp world_models.cpp world_layer.cpp WARN)
ls_test(world_wiring SOURCES world_wiring.cpp "${REPO}/gpu/vk/fsr4_models.cpp" INCLUDES "${REPO}/gpu/vk" DEFINES FSR4_MODELS_TEST)
ls_test(world_reticle_room SOURCES world_reticle_room.cpp CUTS world_list_room world_build_room INCLUDES "${REPO}" FLAGS -Wall -Wextra)
ls_test(world_shown SOURCES world_shown.cpp CUTS world_shown world_look INCLUDES "${REPO}" FLAGS -Wall -Wextra)
# (batch 27-28)
ls_test(world_depth SOURCES world_depth.cpp FLAGS -O0 WARN)
