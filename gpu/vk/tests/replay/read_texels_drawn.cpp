// read_texels (vk_replay.cpp, cut): a ReadTexels of a texture the GPU drew gives the game the drawn texels. They are in the
// texture's image, not in its guest memory, so they are written back there after the GPU's work and before the copy. Seen as a
// black sky: a game that draws its colour tables into a small target and reads them back got what the memory held before.
#include "check.h"
#include "std_all.h"
namespace {
struct Layout { uint64_t size = 4096; };
struct Desc { unsigned width = 256, height = 3, depth = 1, format = 0x2e; };
struct nvn_tex { uint64_t gpu = 0; Desc d{}; Layout L{}; };
struct NVNcopyRegion { int xoffset = 0, yoffset = 0, zoffset = 0, width = 0, height = 0, depth = 0; };
struct Mu {   // (replay_mu: only whether it is held)
    bool held = false;
    void lock() { held = true; }
    void unlock() { held = false; }
} replay_mu;
[[maybe_unused]] bool env_on(const char* name) { CHECK(std::string(name) == "RX_VK_LOG_READ_TEXELS"); return false; }
template <class... A> void logf(const char*, A...) {}
constexpr uint64_t kDrawn = 0x10000;   // (a texture the GPU drew, 4096 bytes)
bool listed, gpu_done;
int image, memory, flushes;   // (the drawn texels, and what the texture's guest memory holds)
void finish() { CHECK(!replay_mu.held); gpu_done = true; }
[[maybe_unused]] bool texture_gpu_written_in(uint64_t lo, uint64_t size) { return listed && lo < kDrawn + 4096 && lo + size > kDrawn; }
[[maybe_unused]] int texture_flush_to_guest(uint64_t lo, uint64_t size) {
    CHECK(gpu_done);
    CHECK(replay_mu.held);
    CHECK(lo == kDrawn);
    CHECK(size == 4096);
    flushes++, memory = image, listed = false;
    return 1;
}
bool texture_read_texels(const nvn_tex* t, unsigned, unsigned, const NVNcopyRegion* r, uint8_t* data, uint64_t, uint64_t, bool write) {
    CHECK(gpu_done);
    CHECK(replay_mu.held);
    CHECK(!write);
    if (!t || !t->gpu || !r) return false;
    *data = (uint8_t)memory;
    return true;
}
#include "cut/read_texels.inc"
int read(uint64_t gpu, bool drawn) {
    listed = drawn, gpu_done = false, image = 7, memory = 1, flushes = 0;
    const nvn_tex t{gpu};
    const NVNcopyRegion r{0, 0, 0, 256, 3, 1};
    uint8_t got = 0;
    read_texels(&t, 0, 0, &r, &got, 4096, 0);
    return got;
}
}  // namespace

TEST_CASE("a texture the GPU drew is read as it was drawn") {
    CHECK(read(kDrawn, true) == 7);
    CHECK(flushes == 1);
}

TEST_CASE("a texture the GPU did not draw is read from its memory") {
    CHECK(read(kDrawn, false) == 1);
    CHECK(read(kDrawn + 4096, true) == 1);   // (the one after a drawn one)
    CHECK(flushes == 0);
}

TEST_CASE("no texture, and one with no memory, copy nothing") {
    CHECK(read(0, true) == 0);
    listed = true;
    uint8_t got = 0;
    const NVNcopyRegion r{};
    read_texels(nullptr, 0, 0, &r, &got, 0, 0);
    CHECK(got == 0);
    CHECK(flushes == 0);
}
