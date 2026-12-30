/* host/nvn_native.c EndRecording's publication: its periodic log line (a stderr that may block) is written with the copy
   lock let go and a borrowed virtual core lent away, then the core taken back only if it was held. argv: core, sweep. */
#include <stdint.h>
#include <stdlib.h>
#include "c_check.h"
#include "host/game_settings.h"
const LsSettings *game_settings_at_start(void) { return NULL; }
typedef struct rec_node { uint64_t ctl; struct rec_node *next; } rec_node;
typedef struct { int lock; } copy_shard;
static copy_shard shard;
#define shard_of(bucket) ((void)(bucket), &shard)
static rec_node *slots[1], **rec_buckets = slots;
static uint64_t rec_nonempty[1];
enum { REC_BUCKETS = 1, SWEEP_EVERY = 1024 };
static unsigned rec_shift;
static size_t ncopies, npins;
static long long copy_bytes, seg_count, seg_bytes;
static int copy_lock, core, away_calls, back_calls, debug_sweep, lets_go, logs;
static unsigned rec_bucket(uint64_t ctl) { (void)ctl; return 0; }
static void live_handle_add(uint64_t h) { (void)h; }
static uint64_t rec_handle_register(copy_shard *s, rec_node *n, void *copy) { (void)n; if (s->lock != 1) abort(); live_handle_add((uint64_t)(uintptr_t)copy); return (uint64_t)(uintptr_t)copy; }
static size_t sweep_overwritten_copies(void) { if (shard.lock) abort(); return debug_sweep ? 3 : 0; }   /* (it takes its slice's) */
static void *hos_xcalloc(size_t n, size_t m, const char *what) { (void)what; return calloc(n, m); }
#define HOS_LOG_DEBUG 0
#define hos_log_at(level, ...) hos_log(__VA_ARGS__)
static void AcquireSRWLockExclusive(int *lock) { if ((*lock)++) abort(); }
static void ReleaseSRWLockExclusive(int *lock) { if (--*lock) abort(); lets_go++; }
static int hos_vcore_away(void) {
    if (copy_lock || shard.lock) abort();
    const int held = core;
    core = 0, away_calls++;
    return held;
}
static void hos_vcore_back(void) { if (shard.lock || core++) abort(); back_calls++; }
static void hos_log(const char *fmt, ...) { (void)fmt; CHECK(shard.lock == 0 && core == 0); logs++; }   /* (the sink) */
static void publish(rec_node *n, void *copy) {
    uint64_t handle = 0;
#include "cut/nvn_rec_publish.inc"
    (void)handle;
}

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    const int held = atoi(argv[1]);
    core = held, debug_sweep = atoi(argv[2]);
    const int limit = debug_sweep ? SWEEP_EVERY : 50000;
    rec_node node = {0};
    for (int i = 1; i <= limit; i++) {
        publish(&node, &node);
        CHECK(core == held && !shard.lock && lets_go == i);
        if (i < limit && (away_calls || back_calls)) { CHECK(!"the line came early"); break; }
    }
    CHECK(logs == 1 && ncopies == (size_t)limit && away_calls == 1 && back_calls == held);
    return LS_DONE();
}
