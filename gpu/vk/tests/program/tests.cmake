# The game's programs (tests/README.md): their life and loads at create, the program cache's records, loads and stamp,
# the texture answers of a variant, and the mods' program hooks.
ls_test(program_life SOURCES program_life.cpp WARN)
foreach(m 0 1 2)
  ls_test(program_life_clock_${m} SOURCES program_life_clock.cpp CUTS program_life_on DEFINES MODE=${m} WARN)
endforeach()
ls_test(program_load_wait SOURCES program_load_wait.cpp CUTS program_load_types program_load_notes program_load_functions
        DEFINES _CRT_SECURE_NO_WARNINGS WARN)
ls_test(program_cache_load SOURCES cache_load.cpp NO_DOCTEST CUTS pc_stage pc_program pc_disk_record pc_answers pc_idx_put
        pc_reader pc_io_kept pc_light_load FLAGS -Wno-unused-function -Wno-unused-variable -Wno-unused-parameter DEFINES _CRT_SECURE_NO_WARNINGS)
ls_test(program_cache_record OPTIMIZE SOURCES cache_record.cpp CUTS pc_stage pc_program pc_disk_record pc_answers pc_idx_put pc_reader pc_io
        FLAGS -Wno-unused-function -Wno-unused-variable -Wno-unused-parameter DEFINES _CRT_SECURE_NO_WARNINGS)
ls_test(game_shaders SOURCES game_shaders.cpp WARN)
ls_test(program_stamp_knobs OPTIMIZE SOURCES stamp_knobs.cpp)
ls_test(program_hooks OPTIMIZE SOURCES hooks.cpp WARN)
ls_test(material_keys SOURCES material_keys.cpp WARN)
foreach(v "" "_strict" "_capture1")
  set(d "")
  set(e "")
  if(v STREQUAL "_strict")
    set(d ANSWERS_STRICT)
    set(e RX_VK_CAPTURE=0)
  elseif(v STREQUAL "_capture1")
    set(e RX_VK_CAPTURE=1)
  endif()
  ls_test(program_answer_domains${v} SOURCES answer_domains.cpp CUTS program_answers LIBS ls_recompiler_ir
          NEEDS vulkan_headers spirv_headers INCLUDES "${REPO}/gpu/vk" $<$<NOT:$<PLATFORM_ID:Windows>>:${REPO}/host/posix> DEFINES NDEBUG VK_NO_PROTOTYPES ${d}
          ENV ${e} "LONGSHOT_GAME_SHADERS=letters 00000000000000aa coverage=3 border=0")
endforeach()
ls_test(letter_marks SOURCES letter_marks.cpp CUTS letter_marks WARN)
# (batch 21: the shader store, with the renderer's zstd)
set_source_files_properties("${REPO}/third_party/zbic/zstd.c" PROPERTIES COMPILE_OPTIONS "-w")
ls_test(spirv_pack SOURCES spirv_pack.cpp "${REPO}/third_party/zbic/zstd.c" INCLUDES "${REPO}/gpu/vk" "${REPO}/third_party/zbic"
        DEFINES _CRT_SECURE_NO_WARNINGS FLAGS -g TIMEOUT 120 WARN)
ls_test(translator_stamp_inputs SOURCES translator_stamp_inputs.cpp)
# (batch 37: RX_VK_SKIP_CODE's key match)
ls_test(skip_code SOURCES skip_code.cpp WARN)
# (vacuous uniform-subgroup elimination in compute SPIR-V: spirv_subg_elim.h)
ls_test(spirv_subg_elim SOURCES spirv_subg_elim.cpp CUTS spirv_subg_elim_pass INCLUDES "${REPO}/gpu/vk" WARN)
ls_test(spirv_subg_elim_val SOURCES spirv_subg_elim.cpp CUTS spirv_subg_elim_pass INCLUDES "${REPO}/gpu/vk"
        DEFINES CHECK_SPIRV_VAL NEEDS spirv_val WARN)
# (thread-private Workgroup scalar array promotion in compute SPIR-V: spirv_lds_scalar.h)
ls_test(spirv_lds_scalar SOURCES spirv_lds_scalar.cpp CUTS spirv_lds_scalar_pass INCLUDES "${REPO}/gpu/vk" WARN)
ls_test(spirv_lds_scalar_val SOURCES spirv_lds_scalar.cpp CUTS spirv_lds_scalar_pass INCLUDES "${REPO}/gpu/vk"
        DEFINES CHECK_SPIRV_VAL NEEDS spirv_val WARN)
# (all-stage 64-bit guest page-table walk coalescer: spirv_page_coalesce.h)
ls_test(spirv_page_coalesce SOURCES spirv_page_coalesce.cpp CUTS spirv_page_coalesce_pass INCLUDES "${REPO}/gpu/vk" WARN)
ls_test(spirv_page_coalesce_val SOURCES spirv_page_coalesce.cpp CUTS spirv_page_coalesce_pass INCLUDES "${REPO}/gpu/vk"
        DEFINES CHECK_SPIRV_VAL NEEDS spirv_val WARN)
# (structural compute/fullscreen-fragment NoContraction FMA relaxation: spirv_fma_relax.h)
ls_test(spirv_fma_relax SOURCES spirv_fma_relax.cpp CUTS spirv_fma_relax_pass INCLUDES "${REPO}/gpu/vk" WARN)
ls_test(spirv_fma_relax_val SOURCES spirv_fma_relax.cpp CUTS spirv_fma_relax_pass INCLUDES "${REPO}/gpu/vk"
        DEFINES CHECK_SPIRV_VAL NEEDS spirv_val WARN)
# (load-time GPU SPIR-V optimization passes: shared walker, fog raymarch, fog temporal, froxel GI, shadow PCF, misc GPU)
ls_test(spirv_gpu_passes SOURCES spirv_gpu_passes.cpp
        CUTS spirv_pass_common_pass spirv_fog_raymarch_pass spirv_fog_temporal_pass spirv_froxel_gi_opt_pass spirv_misc_gpu_opt_pass spirv_shadow_pcf_opt_pass
        INCLUDES "${REPO}/gpu/vk" WARN)
ls_test(spirv_gpu_passes_val SOURCES spirv_gpu_passes.cpp
        CUTS spirv_pass_common_pass spirv_fog_raymarch_pass spirv_fog_temporal_pass spirv_froxel_gi_opt_pass spirv_misc_gpu_opt_pass spirv_shadow_pcf_opt_pass
        INCLUDES "${REPO}/gpu/vk" DEFINES CHECK_SPIRV_VAL NEEDS spirv_val WARN)
# (left-3: the program cache's start with the record of its shader store, disk_init a process)
ls_test(program_cache_store_record SOURCES store_record.cpp NO_DOCTEST CUTS progcache_store_record
        INCLUDES "${REPO}/gpu/vk" "${REPO}/host/posix" DEFINES _CRT_SECURE_NO_WARNINGS
        FLAGS -Wno-unused-function -Wno-unused-parameter NEEDS unix TIMEOUT 300)
