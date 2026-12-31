# The present (tests/README.md): its hook sites' callbacks (host/nvn_native.c), HOS_PRESENT_TRACE, and the sites' rows.
ls_test(present_sites SOURCES sites.c NO_DOCTEST CUTS present_nowait present_queue_mark INCLUDES "${REPO}/gpu/vk/compat"
        FLAGS -std=gnu11 -Wno-unused-function -Wno-unused-variable WARN)
ls_test(present_sites_polled SOURCES sites.c NO_DOCTEST CUTS present_nowait present_queue_mark INCLUDES "${REPO}/gpu/vk/compat" ARGS polled
        ENV HOS_PRESENT_NOWAIT=0 FLAGS -std=gnu11 -Wno-unused-function -Wno-unused-variable WARN)
ls_test(present_trace SOURCES trace.cpp NO_DOCTEST CUTS trace_pacing_type trace_vi trace_present trace_close_win trace_quit_win
        trace_stop_win FLAGS -Wno-unused-function -Wno-unused-variable WARN TIMEOUT 60)
ls_test(present_pause_notice SOURCES pause_notice.cpp CUTS pause_notice FLAGS -Wno-unused-function WARN)
# (a game whose presenting thread waits for the answer of a question of ours, asleep or in a wait: the frames made in its place)
ls_test(present_frames_alone SOURCES frames_alone.c NO_DOCTEST CUTS frames_alone frames_alone_waits FLAGS -std=gnu11 -Wno-unused-function WARN)
