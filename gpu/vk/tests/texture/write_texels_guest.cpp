// The texture side of a WriteTexels that does not wait (write_texels, vk_replay.cpp; replay/write_texels_no_wait.cpp has its
// choice): a texture the GPU drew is known for good (texture_gpu_written_ever, what write_texels asks), while its image is copied
// into guest memory and after a copy of a part of it, and texture_read_texels leaves the bookkeeping to its caller when told
// to. All cut from vk_texture.cpp.
// Not modelled: the copy itself (flush_texture's GPU work) and threads (the write is asked from inside the copy).
#include "check.h"
#include "std_all.h"
#include "page_marks.h"
namespace {
struct Layout { uint64_t size = 64, layer_size = 64; };
struct nvn_texdesc { int format = 4, target = 0; unsigned width = 4, height = 4, stride = 16; };
struct nvn_tex { uint64_t gpu = 0; Layout L{}; nvn_texdesc d{}; };
struct NVNcopyRegion { int xoffset, yoffset, zoffset, width, height, depth; };
enum { NVN_TEXTURE_TARGET_1D = 1, NVN_TEXTURE_TARGET_1D_ARRAY, NVN_TEXTURE_TARGET_3D };
struct Texture {
    uint64_t gpu = 0, guest_size = 0, upload_gen = 0, checked_epoch = 9;
    bool vw_listed = false, gpu_written = false, uploaded = false;
};
constexpr uint64_t kFlushMax = 16ull << 20;
std::mutex vw_mu;
std::map<uint64_t, uint64_t> vw;
std::map<int, std::unique_ptr<Texture>> textures;
std::multimap<uint64_t, Texture*> by_gpu;
mkwvk::PageMarks<(1ull << 39 >> 12), (1ull << 16)> vw_ever;
void retire_cancel_remapped(uint64_t, uint64_t) {}
bool flushable(const Texture&) { return true; }
uint64_t memory_generation() { return 5; }
void watch_tex(Texture*, const char*) {}
void logf(const char*, ...) {}
std::function<void()> during_copy;
struct WrittenBack {};
bool flush_texture(Texture&, uint64_t, uint64_t, WrittenBack&) { return during_copy(), true; }

std::vector<uint8_t> memory(4096);
struct Host {
    static uint64_t gpu_guest(uint64_t gpu) { return gpu + 0x100000; }
    static uint64_t tex_level_offset(const nvn_texdesc*, unsigned) { return 0; }
    static void tex_level_tiles(const nvn_texdesc*, unsigned, unsigned* th, unsigned* td) { *th = *td = 0; }
    static uint32_t tex_linear_stride(const nvn_texdesc* d) { return d->stride; }
    static void gpu_write(uint64_t gpu, const void* p, uint32_t n) { memcpy(&memory[gpu], p, n); }
    static void gpu_read(uint64_t gpu, void* p, uint32_t n) { memcpy(p, &memory[gpu], n); }
} the_host, *host = &the_host;
int nvn_block_size(int format, int* bw, int* bh) { return *bw = *bh = 1, format; }
bool nvn_tex_is_linear(const nvn_texdesc*) { return true; }
std::vector<std::string> notes;
void guest_cpu_wrote(uint64_t gpu, uint64_t n) { notes.push_back("shadows " + std::to_string(gpu) + "+" + std::to_string(n)); }
void memory_stamp(uint64_t guest, uint64_t n) { notes.push_back("stamp " + std::to_string(guest - 0x100000) + "+" + std::to_string(n)); }
void texture_texels_written(const nvn_tex* t);
#include "cut/tex_written_ever.inc"
#include "cut/tex_flush_to_guest.inc"
#include "cut/tex_read_texels.inc"
#include "cut/tex_texels_written.inc"
Texture* add(int id, uint64_t gpu, uint64_t size) {   // (drawn by the GPU, and listed)
    Texture* t = (textures[id] = std::make_unique<Texture>()).get();
    t->gpu = gpu, t->guest_size = size, t->vw_listed = t->gpu_written = true;
    vw[gpu] = gpu + size;
    vw_ever.mark(gpu >> 12, (gpu + size - 1) >> 12);   // (as vw_note)
    by_gpu.emplace(gpu, t);
    return t;
}
void clear() { by_gpu.clear(), textures.clear(), vw.clear(), notes.clear(); }
}  // namespace

TEST_CASE("a drawn texture is known while its image is copied, and after a part of it was") {
    clear();
    const Texture* a = add(1, 0x10000, 0x4000);
    int copies = 0;
    during_copy = [&] {
        copies++;
        CHECK(texture_gpu_written_ever(0x10000, 0x4000));   // (a WriteTexels now waits)
    };
    CHECK(texture_flush_to_guest(0x10000, 0x1000) == 1);   // (its first page: the rest is only in the image, off the list)
    CHECK(a->gpu_written);
    CHECK(vw.empty());
    CHECK(texture_gpu_written_ever(0x12000, 0x100));
    CHECK(texture_flush_to_guest(0x10000, 0x4000) == 1);
    CHECK(copies == 2);
    CHECK(!a->gpu_written);
    CHECK(!texture_gpu_written_ever(0x20000, 0x4000));   // (never drawn there: no wait)
}

TEST_CASE("a texture in a virtual pool always waits") {
    CHECK(texture_gpu_written_ever(1ull << 40, 0x100));
    CHECK(texture_gpu_written_ever((1ull << 40) + 0x123456000, 0x4000));
}

TEST_CASE("the texels are written, their bookkeeping only where the caller does not do it") {
    clear();
    const Texture* a = add(1, 256, 64);
    const nvn_tex t{256};
    const NVNcopyRegion r{0, 0, 0, 4, 4, 1};
    std::vector<uint8_t> texels(64, 7), back(64);
    CHECK(texture_read_texels(&t, 0, 0, &r, texels.data(), 0, 0, true, false));
    CHECK(std::equal(texels.begin(), texels.end(), memory.begin() + 256));
    CHECK(notes.empty());
    CHECK(a->gpu_written);
    texture_texels_written(&t);   // (the render thread's job)
    CHECK(notes == std::vector<std::string>{"shadows 256+64", "stamp 256+64"});
    CHECK((!a->gpu_written && a->checked_epoch == 0));
    notes.clear();
    CHECK(texture_read_texels(&t, 0, 0, &r, texels.data(), 0, 0, true, true));
    CHECK(notes.size() == 2);
    notes.clear();
    CHECK(texture_read_texels(&t, 0, 0, &r, back.data(), 0, 0, false, true));   // (a read)
    CHECK(back == texels);
    CHECK(notes.empty());
}

TEST_CASE("nothing copied is told to the caller") {
    clear();
    nvn_tex t{256};
    const NVNcopyRegion r{0, 0, 0, 4, 4, 1};
    uint8_t texels[64] = {};
    CHECK(!texture_read_texels(nullptr, 0, 0, &r, texels, 0, 0, true, true));
    CHECK(!texture_read_texels(&t, 0, 0, nullptr, texels, 0, 0, true, true));
    t.d.format = 0;   // (no block size known)
    CHECK(!texture_read_texels(&t, 0, 0, &r, texels, 0, 0, true, true));
    CHECK(notes.empty());
}
