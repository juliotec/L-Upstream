/* The renderer's threads by their names' prefix ("ls_vk recorder", gpu/vk's SetThreadDescription), for the samplers
   that keep them beside the guest's (host_glue.c, posix/prof.c, posix/darwin_prof.c). scripts/profiling/samples.py
   reads the same prefix. */
#ifndef HOS_RENDERER_THREADS_H
#define HOS_RENDERER_THREADS_H
#include <string.h>
#define HOS_RENDERER_THREAD "ls_vk"
#define HOS_IS_RENDERER_THREAD(name) (!strncmp((name), HOS_RENDERER_THREAD, sizeof HOS_RENDERER_THREAD - 1))
#endif
