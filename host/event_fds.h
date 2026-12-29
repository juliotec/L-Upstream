/* nn::socket's event descriptors (EventFd): a number a thread adds to, which wakes one that polls it. With no network they are the only
   descriptors there are. Plain C, so the checks run it without a game; its caller holds a lock. */
#ifndef HOS_EVENT_FDS_H
#define HOS_EVENT_FDS_H
#include <stdint.h>

enum { EVENT_FDS = 64, EVENT_FD_FIRST = 3 };   /* (0 to 2 are the standard streams') */
enum { EVENT_FD_SEMAPHORE = 1 };               /* nn::socket::EventFdFlags: a read takes 1, not all */
enum { SOCKET_POLL_IN = 0x1, SOCKET_POLL_OUT = 0x4, SOCKET_POLL_RDNORM = 0x40 };   /* nn::socket::PollEvent */

typedef struct { uint64_t count; uint8_t open, semaphore; } EventFd;

static inline EventFd *event_fd_of(EventFd all[EVENT_FDS], int fd) {
    return fd >= EVENT_FD_FIRST && fd < EVENT_FD_FIRST + EVENT_FDS && all[fd - EVENT_FD_FIRST].open ? &all[fd - EVENT_FD_FIRST] : 0;
}
static inline int event_fd_open(EventFd all[EVENT_FDS], uint64_t count, int flags) {   /* -1: none left */
    for (int i = 0; i < EVENT_FDS; i++) {
        if (all[i].open) continue;
        all[i] = (EventFd){.count = count, .open = 1, .semaphore = (flags & EVENT_FD_SEMAPHORE) != 0};
        return EVENT_FD_FIRST + i;
    }
    return -1;
}
static inline int event_fd_add(EventFd *e, uint64_t by) {   /* 0: too much, nothing added */
    if (by > UINT64_MAX - 1 - e->count) return 0;
    e->count += by;
    return 1;
}
static inline uint64_t event_fd_take(EventFd *e) {
    const uint64_t taken = e->semaphore ? e->count != 0 : e->count;
    e->count -= taken;
    return taken;
}
/* What a poll for `events` finds of `fd`; 0 for one that is not here */
static inline uint16_t event_fd_ready(EventFd all[EVENT_FDS], int fd, uint16_t events) {
    const EventFd *e = event_fd_of(all, fd);
    if (!e) return 0;
    const int found = SOCKET_POLL_OUT | (e->count ? SOCKET_POLL_IN | SOCKET_POLL_RDNORM : 0);
    return (uint16_t)(events & found);
}
#endif
