# The host's button prompts (tests/README.md): the ocarina's note icons by the Ocarina note rows (#4349).
ls_test(note_icons SOURCES note_icons.cpp note_icons.c CUTS prompts_switch_buttons prompts_texture_runs FLAGS -Wno-unused-function
        WARN)
# (batch 31-32: a mod's size table merged with the prompts'; the font's entry raised, #1109 #1192)
ls_test(size_table SOURCES size_table.cpp "${REPO}/host/prompts_sizes.c" "${REPO}/host/restbl.c" FLAGS -Wno-format-truncation)
# (batch 33-34: the controls the prompts follow)
ls_test(prompts_current_binds SOURCES current_binds.c "${REPO}/host/prompts_binds.c" NO_DOCTEST FLAGS -std=c11 WARN)
ls_test(prompts_auto_face SOURCES auto_face.c "${REPO}/host/prompts_face.c" NO_DOCTEST FLAGS -std=c11 WARN)
ls_test(prompts_pad_type SOURCES pad_type.c "${REPO}/host/prompts_face.c" NO_DOCTEST CUTS prompts_pad_type FLAGS -std=c11 WARN)
ls_test(prompts_cache_errors SOURCES cache_errors.cpp cache_c.c "${REPO}/host/prompts_cache.c" "${REPO}/tests/support/oracles/prompts_base.c"
        NO_DOCTEST INCLUDES "${REPO}/host/posix" "${REPO}/tests/support/oracles" DEFINES _GNU_SOURCE FLAGS $<$<COMPILE_LANGUAGE:C>:-std=gnu11> -Wno-unused-function
        NEEDS unix)
# (an update over the player's cache/prompts/: a file an earlier build left is written again)
set(ls_textures_cache "${CMAKE_BINARY_DIR}/prompts_textures_cache")
file(MAKE_DIRECTORY "${ls_textures_cache}")
ls_test(prompts_textures_cache SOURCES textures_cache.c "${REPO}/host/prompts_cache.c" NO_DOCTEST CUTS prompts_textures_file ARGS "${ls_textures_cache}"
        INCLUDES $<$<NOT:$<PLATFORM_ID:Windows>>:${REPO}/host/posix> FLAGS -std=gnu11 WARN)
# (a mod's own layouts with ours put in: made once, and again when the mod's file or the controls change)
set(ls_mod_layouts "${CMAKE_BINARY_DIR}/prompts_mod_layouts")
file(MAKE_DIRECTORY "${ls_mod_layouts}")
ls_test(prompts_mod_layouts SOURCES mod_layouts.c "${REPO}/host/prompts_cache.c" NO_DOCTEST CUTS prompts_mod_layouts ARGS "${ls_mod_layouts}"
        INCLUDES $<$<NOT:$<PLATFORM_ID:Windows>>:${REPO}/host/posix> FLAGS -std=gnu11 WARN)
# (a mod's own files, from the one the game opens to what is written where it loaded it)
ls_test(prompts_own_files SOURCES own_files.c NO_DOCTEST CUTS prompts_run_type prompts_layout_type prompts_own_files
        FLAGS -std=c11 -Wno-unused-function WARN)
ls_test(prompts_auto_startup SOURCES auto_startup.c NO_DOCTEST CUTS prompts_auto_wait prompts_auto_startup FLAGS -std=c11 WARN)
foreach(c admit "Input 2 only" "early archive" "early font override" "staging fails" "overridden resources" "custom locale"
          "filesystem overlay" "long folder" "a mod's own files")
  string(REPLACE " " "_" n "${c}")
  string(REPLACE "'" "" n "${n}")
  set(env LS_UNUSED=1)
  if(c STREQUAL "filesystem overlay")
    set(env HOS_FS_OVERLAY=disposable-test-overlay)
  endif()
  ls_test(prompts_guide_startup_${n} SOURCES guide_startup.c "${REPO}/host/prompts_binds.c" NO_DOCTEST CUTS prompts_guide_startup
          ARGS "${c}" ENV ${env} FLAGS -std=c11 WARN)
endforeach()
# (batch 33-34: the controller guide on every face; the faces read from build-assets and the package by game-prompts' example
# guide_faces, built with cargo. Without cargo the check fails under --strict: nothing would be checked)
find_program(LS_CARGO cargo)
if(NOT LS_CARGO)
  if(LS_STRICT)
    message(SEND_ERROR "host/prompts/guides needs cargo, which was not found")
  endif()
else()
  set(faces_txt "${CMAKE_BINARY_DIR}/guide_faces/faces.txt")
  file(MAKE_DIRECTORY "${CMAKE_BINARY_DIR}/guide_faces")
  file(GLOB_RECURSE faces_srcs CONFIGURE_DEPENDS "${REPO}/builder/crates/build-assets/src/prompts/*.rs"
       "${REPO}/builder/crates/game-prompts/*.rs")
  add_custom_command(OUTPUT "${faces_txt}"
                     COMMAND "${LS_CARGO}" run --quiet --locked -p game-prompts --example guide_faces
                             --target-dir "${CMAKE_BINARY_DIR}/cargo-guide-faces" > "${faces_txt}"
                     WORKING_DIRECTORY "${REPO}" DEPENDS ${faces_srcs} "${REPO}/games/oot/prompts/src/parts.rs" "${REPO}/Cargo.lock"
                     COMMENT "the controllers' faces, by game-prompts (for host/prompts/guides)")
  add_custom_target(ls_guide_faces DEPENDS "${faces_txt}")
  ls_test(prompts_guides SOURCES guides.cpp "${REPO}/host/prompt_guides.c" LIBS $<$<NOT:$<PLATFORM_ID:Windows>>:m>
          ENV LS_GUIDE_FACES=${faces_txt} FLAGS $<$<COMPILE_LANGUAGE:C>:-O2> TIMEOUT 300)
  if(TARGET host.prompts_guides)
    add_dependencies(host.prompts_guides ls_guide_faces)
  endif()
endif()
foreach(c found later changed none tries missed_look moved no_tail no_tail_runs)
  ls_test(prompts_layouts_${c} SOURCES layouts_found.c NO_DOCTEST CUTS prompts_run_type prompts_layout_type prompts_find_layouts ARGS ${c}
          INCLUDES "${REPO}/host" FLAGS -std=c11 -Wno-unused-function WARN)
endforeach()
ls_test(prompts_pictures SOURCES pictures.c NO_DOCTEST CUTS prompts_pictures INCLUDES "${REPO}/host" FLAGS -std=c11 -Wno-unused-function
        -Wno-unused-variable WARN)
ls_test(prompts_layouts_live SOURCES layouts_live.c NO_DOCTEST CUTS prompts_live INCLUDES "${REPO}/host" FLAGS -std=c11 -Wno-unused-function WARN)
# (the Ocarina note rows in play: the font written live, the layouts again; the hint's spacing, #4349)
ls_test(prompts_ocarina_row_live SOURCES ocarina_row_live.c NO_DOCTEST CUTS prompts_live INCLUDES "${REPO}/host" FLAGS -std=c11 -Wno-unused-function WARN)
# (the font of the start with an In play control set: not written over after the first hint is drawn)
ls_test(prompts_font_start SOURCES font_start.c NO_DOCTEST CUTS prompts_live_pass prompts_font_build INCLUDES "${REPO}/host" FLAGS -std=c11 -Wno-unused-function WARN)
ls_test(prompts_hint_shift SOURCES hint_shift.c NO_DOCTEST CUTS prompts_switch_buttons prompts_hint_shift FLAGS -std=c11 WARN)
ls_test(prompts_layout_runs SOURCES layout_runs.c NO_DOCTEST CUTS prompts_switch_buttons prompts_run_type prompts_layout_type prompts_layout_runs
        FLAGS -std=c11 WARN)
ls_test(prompts_layouts_tail SOURCES layouts_tail.c NO_DOCTEST CUTS prompts_run_type prompts_layout_tail INCLUDES "${REPO}/host"
        FLAGS -std=c11 -Wno-unused-function WARN)
