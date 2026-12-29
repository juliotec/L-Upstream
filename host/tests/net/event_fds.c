/* nn::socket's event descriptors (host/event_fds.h): counted, taken at once or one by one, seen by a poll, and used again. */
#include "host/event_fds.h"
#include <stdio.h>
static int bad;
#define CHECK(x) do { if (!(x)) bad++, printf("line %d: %s\n", __LINE__, #x); } while (0)
static EventFd all[EVENT_FDS];
int main(void) {
    const int a = event_fd_open(all, 0, 6), b = event_fd_open(all, 3, EVENT_FD_SEMAPHORE);
    CHECK(a == EVENT_FD_FIRST && b == a + 1);
    CHECK(!event_fd_of(all, -1) && !event_fd_of(all, 0) && !event_fd_of(all, b + 1) && !event_fd_of(all, EVENT_FD_FIRST + EVENT_FDS));
    CHECK(event_fd_ready(all, a, SOCKET_POLL_IN) == 0 && event_fd_ready(all, a, SOCKET_POLL_IN | SOCKET_POLL_OUT) == SOCKET_POLL_OUT);
    CHECK(event_fd_add(event_fd_of(all, a), 1) && event_fd_add(event_fd_of(all, a), 4));
    CHECK(event_fd_ready(all, a, SOCKET_POLL_IN | 0x10) == SOCKET_POLL_IN);   /* (what was asked for alone) */
    CHECK(event_fd_take(event_fd_of(all, a)) == 5);
    CHECK(event_fd_take(event_fd_of(all, a)) == 0 && !event_fd_ready(all, a, SOCKET_POLL_IN));
    for (int i = 0; i < 3; i++) CHECK(event_fd_take(event_fd_of(all, b)) == 1);
    CHECK(event_fd_take(event_fd_of(all, b)) == 0);
    CHECK(event_fd_add(event_fd_of(all, a), UINT64_MAX - 1));
    CHECK(!event_fd_add(event_fd_of(all, a), 1) && all[0].count == UINT64_MAX - 1);
    event_fd_of(all, a)->open = 0;
    CHECK(!event_fd_of(all, a) && !event_fd_ready(all, a, SOCKET_POLL_IN));
    CHECK(event_fd_open(all, 0, 0) == a && all[0].count == 0);
    for (int i = 2; i < EVENT_FDS; i++) CHECK(event_fd_open(all, 0, 0) == EVENT_FD_FIRST + i);
    CHECK(event_fd_open(all, 0, 0) == -1);
    return bad != 0;
}
