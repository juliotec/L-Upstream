/* The decoder manager's requests (host/opus_requests.h): packets wait, are decoded together, are taken in order; one that does not
   decode is silence of a packet's length; a sound that does not fit stays. */
#include "host/opus_requests.h"
#include <stdio.h>

static int calls;
static uint32_t decode(void *decoder, const uint8_t *packet, uint32_t size, uint8_t *sound, uint32_t room) {
    (void)decoder;
    calls++;
    if (packet[0] == 0xFF) return 0;
    memset(sound, packet[0], room);
    return size == 1 ? room : room / 2;
}
#define CHECK(x) do { if (!(x)) { printf("line %d: %s\n", __LINE__, #x); return 1; } } while (0)
int main(void) {
    OpusRequests q;
    uint8_t scratch[8], out[8];
    opus_requests_init(&q, 8);
    CHECK(opus_requests_take(&q, out, 8) == 0);
    CHECK(opus_requests_add(&q, (const uint8_t *)"\1", 1) && opus_requests_add(&q, (const uint8_t *)"\xFF", 1));
    CHECK(q.waiting == 2 && q.completed == 0 && opus_requests_take(&q, out, 8) == 0);
    CHECK(opus_requests_decode(&q, decode, NULL, scratch) == 2 && q.waiting == 0 && q.completed == 2);
    CHECK(opus_requests_add(&q, (const uint8_t *)"\3a", 2));   /* (behind the two that are complete) */
    CHECK(opus_requests_decode(&q, decode, NULL, scratch) == 1 && calls == 3 && q.completed == 3);
    CHECK(opus_requests_take(&q, out, 7) == 0 && q.completed == 3);
    CHECK(opus_requests_take(&q, out, 8) == 8 && out[0] == 1 && out[7] == 1);
    CHECK(opus_requests_take(&q, out, 8) == 8 && out[0] == 0 && out[7] == 0);
    CHECK(opus_requests_take(&q, out, 8) == 4 && out[0] == 3 && q.completed == 0);
    CHECK(opus_requests_add(&q, (const uint8_t *)"\4", 1) && opus_requests_clear(&q) == 1 && q.waiting == 0);
    CHECK(opus_requests_add(&q, (const uint8_t *)"\5", 1) && opus_requests_decode(&q, decode, NULL, scratch) == 1);
    CHECK(opus_requests_take(&q, out, 8) == 8 && out[0] == 5);
    return 0;
}
