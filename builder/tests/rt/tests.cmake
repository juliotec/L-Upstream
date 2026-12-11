# The runtime's checks (tests/README.md): builder/rt's C, as the lifted code calls it.
ls_test(exclusive_marks SOURCES exclusive_marks.c NO_DOCTEST CUTS rt_exclusive LIBS atomic
        FLAGS -std=c11 -O2 $<$<STREQUAL:${CMAKE_SYSTEM_PROCESSOR},x86_64>:-mcx16> WARN)
