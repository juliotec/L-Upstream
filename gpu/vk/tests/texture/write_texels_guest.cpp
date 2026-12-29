// The texture side of a WriteTexels that does not wait (write_texels, vk_replay.cpp; replay/write_texels_no_wait.cpp has its
// choice): a texture the GPU drew is known for good (texture_gpu_written_ever, what write_texels asks), while its image is copied
// into guest memory and after a copy of a part of it, and texture_read_texels leaves the bookkeeping to its caller when told
// to. And a flush of a part of a texture, or one the GPU did not answer, leaves the rest listed, and that rest alone is written by
// the next (flush_left.h). All cut from vk_texture.cpp.
// Not modelled: the copy itself (flush_texture's GPU work) and threads (the write is asked from inside the copy).
#include "check.h"
#include "std_all.h"
#include "flush_left.h"
#include "page_marks.h"
using lsvk::FlushLeft;
namespace {
struct Layout { uint64_t size = 64, layer_size = 64; };
struct nvn_texdesc { int format = 4, target = 0; unsigned width = 4, height = 4, stride = 16; };
struct nvn_tex { uint64_t gpu = 0; Layout L{}; nvn_texdesc d{}; };
struct NVNcopyRegion { int xoffset, yoffset, zoffset, width, height, depth; };
enum { NVN_TEXTURE_TARGET_1D = 1, NVN_TEXTURE_TARGET_1D_ARRAY, NVN_TEXTURE_TARGET_3D };
struct Texture {
    uint64_t gpu = 0, guest_size = 0, upload_gen = 0, checked_epoch = 9;
    uint32_t id = 0;
    bool vw_listed = false, gpu_written = false, uploaded = false;
    FlushLeft vw_left;
};
std::map<int, std::unique_ptr<Texture>> textures;
std::multimap<uint64_t, Texture*> by_gpu;
void retire_cancel_remapped(uint64_t, uint64_t) {}
bool flushable(const Texture&) { return true; }
using lsvk::PageMarks;
#include "cut/tex_vw_list.inc"
uint64_t mem_gen = 5;
uint64_t memory_generation() { return mem_gen; }
void watch_tex(Texture*, const char*) {}
void logf(const char*, ...) {}
std::function<void()> during_copy;
struct WrittenBack {};
enum class Flushed { No, Part, All } gives = Flushed::All;
std::vector<std::pair<uint64_t, uint64_t>> copied;   // (what the flushes asked for)
int submits = 0;   // (and their read-backs, each with a wait)
Flushed flush_texture(Texture&, const std::vector<FlushLeft::Range>& ranges, WrittenBack&) {
    copied.insert(copied.end(), ranges.begin(), ranges.end());
    return submits++, during_copy(), gives;
}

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
    t->gpu = gpu, t->guest_size = size, t->id = (uint32_t)id, t->gpu_written = true;
    vw_note(*t);
    by_gpu.emplace(gpu, t);
    return t;
}
void clear() { by_gpu.clear(), textures.clear(), vw.clear(), notes.clear(), copied.clear(), gives = Flushed::All, during_copy = [] {}, mem_gen = 5, submits = 0; }
}  // namespace

TEST_CASE("a drawn texture is known while its image is copied, and after a part of it was") {
    clear();
    const Texture* a = add(1, 0x10000, 0x4000);
    int copies = 0;
    during_copy = [&] {
        copies++;
        CHECK(texture_gpu_written_ever(0x10000, 0x4000));   // (a WriteTexels now waits)
    };
    CHECK(texture_flush_to_guest(0x10000, 0x1000) == 1);   // (its first page: the rest is only in the image)
    CHECK(a->gpu_written);
    CHECK(!texture_gpu_written_in(0x10000, 0x1000));
    CHECK(texture_gpu_written_in(0x11000, 0x100));
    CHECK(texture_gpu_written_ever(0x12000, 0x100));
    CHECK(texture_flush_to_guest(0x10000, 0x4000) == 1);
    CHECK(copies == 2);
    CHECK(!a->gpu_written);
    CHECK(vw.empty());
    CHECK(!texture_gpu_written_ever(0x20000, 0x4000));   // (never drawn there: no wait)
}

using Ranges = std::vector<std::pair<uint64_t, uint64_t>>;

TEST_CASE("a small texture read over a larger drawn one leaves the rest of the larger to be read") {
    clear();
    const Texture* large = add(1, 0x10000, 0x8000);
    add(2, 0x12000, 0x1000);   // (both drawn; the read is of the small one)
    CHECK(texture_flush_to_guest(0x12000, 0x1000) == 2);
    CHECK(texture_gpu_written_in(0x10000, 0x8000));   // (what a ReadTexels of the large one, or a remap, asks)
    copied.clear();
    CHECK(texture_flush_to_guest(0x10000, 0x8000) == 1);
    CHECK((copied == Ranges{{0x10000, 0x12000}, {0x13000, 0x18000}}));   // (not again what may be another's by now)
    CHECK(!large->gpu_written);
    CHECK(vw.empty());
}

TEST_CASE("a texture at the same start that a flush did not reach stays listed") {
    clear();
    add(1, 0x10000, 0x8000), add(2, 0x10000, 0x1000);
    CHECK(texture_flush_to_guest(0x14000, 0x1000) == 1);
    CHECK(texture_gpu_written_in(0x10000, 0x1000));
    copied.clear();
    CHECK(texture_flush_to_guest(0x10000, 0x1000) == 2);
    CHECK((copied == Ranges{{0x10000, 0x11000}, {0x10000, 0x11000}}));
}

TEST_CASE("one the GPU did not give in time is asked for again, one with no memory is not") {
    clear();
    const Texture* a = add(1, 0x10000, 0x4000);
    gives = Flushed::No;
    CHECK(texture_flush_to_guest(0x10000, 0x4000) == 0);
    CHECK(a->gpu_written);
    CHECK(texture_gpu_written_in(0x10000, 0x4000));
    gives = Flushed::Part;
    CHECK(texture_flush_to_guest(0x10000, 0x4000) == 0);
    CHECK(a->gpu_written);   // (its texels with no memory now are only in the image)
    CHECK(vw.empty());
}

// A CPU write counts for a texture that is its memory's: not gpu_written, its page's generation past upload_gen
static bool seen(const Texture& t, uint64_t written_at) { return !t.gpu_written && t.uploaded && written_at > t.upload_gen; }

TEST_CASE("read in halves, its memory is its content after the second as after one read of all") {
    clear();
    Texture* a = add(1, 0x10000, 0x8000);
    uint64_t first = 0x10000, second = 0x14000;
    SUBCASE("the first half first") {}
    SUBCASE("the second half first") { std::swap(first, second); }
    mem_gen = 5;
    CHECK(texture_flush_to_guest(first, 0x4000) == 1);
    CHECK(a->gpu_written);   // (the other half is only in the image)
    mem_gen = 6;   // (the CPU writes the half that is out)
    SUBCASE("at once") {}
    SUBCASE("a try the GPU did not answer between them") {
        gives = Flushed::No;
        CHECK(texture_flush_to_guest(second, 0x4000) == 0);
        CHECK(a->gpu_written);
        CHECK(texture_gpu_written_in(second, 0x4000));
        gives = Flushed::All;
    }
    mem_gen = 7;
    CHECK(texture_flush_to_guest(second, 0x4000) == 1);
    CHECK(vw.empty());
    CHECK(seen(*a, 6));   // (that write between them)
    CHECK(seen(*a, 8));   // (and one from here on)
    // drawn again: all of it, and one read of all of it ends the same
    a->gpu_written = true, vw_note(*a), copied.clear();
    CHECK(texture_gpu_written_in(first, 0x4000));
    mem_gen = 9;
    CHECK(texture_flush_to_guest(0x10000, 0x8000) == 1);
    CHECK((copied == Ranges{{0x10000, 0x18000}}));
    CHECK(vw.empty());
    CHECK((!seen(*a, 9) && seen(*a, 10)));   // (its own content is not the CPU's)
}

TEST_CASE("texels that have no memory keep the image as the content until it is drawn again") {
    clear();
    Texture* a = add(1, 0x10000, 0x8000);
    SUBCASE("in the first part") { gives = Flushed::Part; }
    SUBCASE("in the last") {}
    CHECK(texture_flush_to_guest(0x10000, 0x4000) == (gives == Flushed::All));
    gives = gives == Flushed::All ? Flushed::Part : Flushed::All;
    CHECK(texture_flush_to_guest(0x14000, 0x4000) == (gives == Flushed::All));
    CHECK(a->gpu_written);
    CHECK(vw.empty());
    submits = 0, gives = Flushed::All;
    CHECK(texture_flush_to_guest(0x10000, 0x8000) == 0);   // (nothing is left to write)
    CHECK(submits == 0);
    CHECK(a->gpu_written);
    vw_note(*a);
    CHECK(texture_flush_to_guest(0x10000, 0x8000) == 1);
    CHECK(!a->gpu_written);
}

TEST_CASE("every other page flushed, the rest takes one read-back") {
    clear();
    const Texture* a = add(1, 0x10000, 0x10000);
    for (uint64_t p = 0; p < 16; p += 2) CHECK(texture_flush_to_guest(0x10000 + (p << 12), 0x1000) == 1);
    CHECK(submits == 8);
    submits = 0, copied.clear();
    CHECK(texture_flush_to_guest(0x10000, 0x10000) == 1);
    CHECK(submits == 1);
    CHECK((copied.size() == 8 && copied[0] == std::pair<uint64_t, uint64_t>{0x11000, 0x12000}));
    CHECK(!a->gpu_written);
}

TEST_CASE("drawn again, all of it is to be written") {
    clear();
    Texture* a = add(1, 0x10000, 0x4000);
    texture_flush_to_guest(0x10000, 0x1000);
    vw_note(*a);
    CHECK(texture_gpu_written_in(0x10000, 0x1000));
    copied.clear();
    texture_flush_to_guest(0x10000, 0x4000);
    CHECK((copied == Ranges{{0x10000, 0x14000}}));
    a->gpu_written = true, vw_note(*a), vw_forget(*a);
    CHECK(vw.empty());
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
