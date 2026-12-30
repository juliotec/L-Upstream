/* (longshot) The addresses in the game that its package names for the host (`[[location]]` in games/<id>/sites.toml). */
#ifndef HOS_LOCATION_H
#define HOS_LOCATION_H
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#ifdef __cplusplus
extern "C" {
#endif
const char *const *hos_locations_resolved(const uint64_t **at);   /* (host/game_module.c) */
#ifdef __cplusplus
}
#endif
/* The guest address of the location `name`, 0 in a game that names none: what needs it is then left out. A search of the
   names, for a start or a value kept: the table is fixed for the run */
static inline uint64_t hos_location(const char *name) {
    const uint64_t *at = NULL;
    const char *const *names = hos_locations_resolved(&at);
    for (size_t i = 0; names && at && names[i]; ++i)
        if (!strcmp(names[i], name)) return at[i];
    return 0;
}
#endif
