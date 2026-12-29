# nn::time's dates (tests/README.md)
ls_test(posix_times SOURCES posix_times.c NO_DOCTEST INCLUDES "${REPO}" FLAGS -std=gnu11 -D_CRT_SECURE_NO_WARNINGS WARN)
