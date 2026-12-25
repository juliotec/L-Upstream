// write_texels, texels_written_job and the job's case of the render thread (vk_replay.cpp, cut): a WriteTexels is the
// game's CPU write into a texture's memory, which on the console waits for nothing. With the render thread the texels go
// into memory at once, without finish() (the queue empty and the GPU done) and without replay_mu, and the bookkeeping
// (texture_texels_written) is a job in order with the submits, under replay_mu. RX_VK_TEXELS_NO_WAIT=0, and the replay on
// the submitting thread, keep the wait, and so does a texture the GPU drew or with a page written back from a mirror before.
#include "check.h"
#include "std_all.h"
namespace {
struct Layout { uint64_t size = 4096; };
struct nvn_tex { uint64_t gpu = 0; int id = 0; Layout L{}; };
struct Host { static uint64_t gpu_guest(uint64_t gpu) { return gpu + 0x100000; } } the_host;   // (not the GPU address)
[[maybe_unused]] Host* host = &the_host;
uint64_t written_back_at = 0;   // (guest: a page there was written back from a mirror before)
[[maybe_unused]] bool memory_writeback_ever(uint64_t guest, uint64_t size) {
    return written_back_at && written_back_at >= guest && written_back_at < guest + size;
}
uint64_t drawn_at = 0;   // (GPU address: a texture the GPU drew there)
[[maybe_unused]] bool texture_gpu_written_ever(uint64_t gpu, uint64_t size) { return drawn_at && drawn_at >= gpu && drawn_at < gpu + size; }
struct NVNcopyRegion { int width = 0; };
struct Mu {   // (replay_mu: only whether it is held)
    bool held = false;
    void lock() { held = true; }
    void unlock() { held = false; }
} replay_mu;
bool async = true;
int switch_value = -1;   // (-1: unset)
[[maybe_unused]] bool async_on() { return async; }
[[maybe_unused]] bool env_on_or(const char* name, int def) {
    CHECK(std::string(name) == "RX_VK_TEXELS_NO_WAIT");
    return switch_value < 0 ? def != 0 : switch_value != 0;
}
int finishes;
void finish() { finishes++; }
struct Call { bool write, bookkeeping, locked; };
std::vector<Call> calls;
bool texture_read_texels(const nvn_tex* t, unsigned, unsigned, const NVNcopyRegion*, uint8_t*, uint64_t, uint64_t, bool write,
                         bool bookkeeping = true) {
    calls.push_back({write, bookkeeping, replay_mu.held});
    return t && t->gpu;   // (false: nothing copied)
}
struct Written { int id; bool locked; };
std::vector<Written> written;
void texture_texels_written(const nvn_tex* t) { written.push_back({t->id, replay_mu.held}); }
enum JobKind { JOB_SUBMIT, JOB_TEXELS_WRITTEN };
struct Job { JobKind kind; nvn_tex tex{}; bool has_tex = false; };
std::vector<Job> jobs;
void enqueue(Job&& j) { jobs.push_back(std::move(j)); }
bool mirrored = true;
[[maybe_unused]] bool pools_mirrored() { return mirrored; }
int log_lines;
template <class... A> void logf(const char*, A...) { log_lines++; }
#include "cut/texels_written_job.inc"
#include "cut/write_texels.inc"
void run_job(Job& j) {
    switch (j.kind) {
#include "cut/texels_written_case.inc"
        default: break;
    }
}
void write(bool render_thread, int value, uint64_t gpu = 0x1000) {
    async = render_thread, switch_value = value;
    finishes = 0, calls.clear(), written.clear(), jobs.clear();
    const nvn_tex t{gpu, 7};
    const NVNcopyRegion r{4};
    const uint8_t texels[64] = {};
    write_texels(&t, 0, 0, &r, texels, 16, 64);
    REQUIRE(calls.size() == 1);
    CHECK(calls[0].write);
}
void waited() {   // (all GPU work first, then the write and its bookkeeping under replay_mu)
    CHECK(finishes == 1);
    CHECK(calls[0].locked);
    CHECK(calls[0].bookkeeping);
    CHECK(jobs.empty());
}
}  // namespace

TEST_CASE("with the render thread a WriteTexels waits for no GPU work") {
    write(true, -1);
    CHECK(finishes == 0);
    CHECK(!calls[0].locked);
    CHECK(!calls[0].bookkeeping);
    CHECK(written.empty());   // (not on the game's thread)
    REQUIRE(jobs.size() == 1);
    CHECK(jobs[0].kind == JOB_TEXELS_WRITTEN);
    CHECK(jobs[0].has_tex);
    run_job(jobs[0]);
    REQUIRE(written.size() == 1);
    CHECK(written[0].id == 7);
    CHECK(written[0].locked);
}

TEST_CASE("a page's first write-back between the write and its job is logged") {
    log_lines = 0;
    write(true, -1);
    run_job(jobs[0]);
    CHECK(log_lines == 0);
    write(true, -1);
    written_back_at = Host::gpu_guest(0x1000) + 100;   // (recorded after the write)
    run_job(jobs[0]);
    CHECK(log_lines == 1);
    CHECK(written.size() == 1);   // (the bookkeeping all the same)
    mirrored = false;   // (a mark is a GPU write in place: no older copy)
    run_job(jobs[0]);
    CHECK(log_lines == 1);
    CHECK(written.size() == 2);
    mirrored = true;
    written_back_at = 0;
}

TEST_CASE("a texture with a page written back before waits as before") {
    written_back_at = Host::gpu_guest(0x1000) + 100;
    write(true, -1);
    waited();
    written_back_at = Host::gpu_guest(0x1000) + 4096;   // (the page after it: no wait)
    write(true, -1);
    CHECK(finishes == 0);
    written_back_at = 0;
}

TEST_CASE("a texture the GPU drew waits as before") {
    drawn_at = 0x1000 + 100;
    write(true, -1);
    waited();
    drawn_at = 0x1000 + 4096;   // (the texture after it: no wait)
    write(true, -1);
    CHECK(finishes == 0);
    drawn_at = 0;
}

TEST_CASE("a write that copied nothing queues no bookkeeping") {
    write(true, -1, 0);
    CHECK(finishes == 0);
    CHECK(jobs.empty());
}

TEST_CASE("RX_VK_TEXELS_NO_WAIT=0 waits as before") {
    write(true, 0);
    waited();
}

TEST_CASE("without the render thread it waits as before") {
    write(false, -1);
    waited();
}
