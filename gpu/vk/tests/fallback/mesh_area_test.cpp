// Dynamic low-VRAM scaling for the mesh fallback's records area (gpu/vk/mesh_area.h):
// continuous initial sizing across 2048..3584 MiB discrete GPUs, 64-word alignment for fallback_overlap slices,
// and exact kFirstWords invariance on >= 3584 MiB / integrated / unknown heaps.
#include "check.h"
#include "gpu/vk/mesh_area.h"
#include "std_all.h"

TEST_CASE("first_words scales continuously on 2-3.5 GiB discrete GPUs and preserves kFirstWords elsewhere") {
    using namespace mesh_area;
    constexpr uint64_t MB = 1ull << 20;
    // Exact invariants: integrated, unknown (0), and >= 3584 MiB discrete GPUs keep kFirstWords (128 MiB)
    CHECK(first_words(0, false) == kFirstWords);
    CHECK(first_words(2048 * MB, true) == kFirstWords);
    CHECK(first_words(3072 * MB, true) == kFirstWords);
    CHECK(first_words(3584 * MB, false) == kFirstWords);
    CHECK(first_words(4096 * MB, false) == kFirstWords);
    CHECK(first_words(8192 * MB, false) == kFirstWords);

    // Low-VRAM discrete curve: 32 MiB (8 Mi words) at <= 2048 MiB -> 128 MiB (32 Mi words) at 3584 MiB
    CHECK(first_words(1024 * MB, false) == (8ull << 20));
    CHECK(first_words(2048 * MB, false) == (8ull << 20));
    CHECK(first_words(2560 * MB, false) == (16ull << 20));
    CHECK(first_words(3072 * MB, false) == (24ull << 20));

    // Monotonic and 64-word aligned across the whole ramp (slice_bytes stays 16-byte aligned)
    uint64_t prev = 0;
    for (uint64_t mb = 2048; mb <= 3584; mb += 64) {
        const uint64_t w = first_words(mb * MB, false);
        CHECK((w % 64) == 0);
        CHECK(w >= prev);
        CHECK(w >= (8ull << 20));
        CHECK(w <= kFirstWords);
        prev = w;
    }

    // words_for_base doubles from the chosen base (default kFirstWords unchanged)
    CHECK(words_for(0) == kFirstWords);
    CHECK(words_for(kFirstWords) == kFirstWords);
    CHECK(words_for(kFirstWords + 1) == kFirstWords * 2);
    CHECK(words_for_base(0, 8ull << 20) == (8ull << 20));
    CHECK(words_for_base(8ull << 20, 8ull << 20) == (8ull << 20));
    CHECK(words_for_base((8ull << 20) + 1, 8ull << 20) == (16ull << 20));
    CHECK(words_for_base((17ull << 20), 8ull << 20) == (32ull << 20));
    CHECK(words_for_base(kMostWords + 1, 8ull << 20) == kMostWords);

    // cold_draw_bound_words: exact direct bounds <= kFirstWords, saturation, and kFirstWords for indirect/count draws
    CHECK(cold_draw_bound_words(false, false, false, 0, 0, 288, 22) == 0);
    CHECK(cold_draw_bound_words(false, false, false, 1000, 0, 288, 22) == 1000ull * 288 * 22);
    CHECK(cold_draw_bound_words(false, false, false, 1654, 0, 288, 22) == 1654ull * 288 * 22);   // ~40 MiB (> 32 MiB)
    CHECK(cold_draw_bound_words(false, false, true, 100000, 32, 288, 22) == kFirstWords);        // saturates at 128 MiB
    CHECK(cold_draw_bound_words(false, false, true, 100000, 65535, 288, 22) == kFirstWords);     // no uint64 overflow
    CHECK(cold_draw_bound_words(true, false, false, 1, 0, 288, 22) == kFirstWords);              // indirect draw
    CHECK(cold_draw_bound_words(false, true, false, 1, 0, 288, 22) == kFirstWords);              // count draw
}
