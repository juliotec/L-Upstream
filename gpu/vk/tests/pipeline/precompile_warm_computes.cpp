// Which compute programs the start's warm builds (vk_draw.cpp precompile_warm, cut; RX_VK_LOAD=create): the plan's where it names
// some, every kept one where it does not (#1344: 4,059 on an Iris Xe, Linux killed the game for memory); and its .built marker.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/pcache_stamp.h"
#include "gpu/vk/start_steps.h"
#include "gpu/vk/vk_progress.h"
#include "gpu/vk/warm_bounded.h"
#include "gpu/vk/wave64_policy.h"
#if defined(__GLIBC__)
#include <malloc.h>
#endif

namespace lsvk {
#include "cut/computes_mix.inc"
}
using lsvk::mix;
#include "cut/computes_plan_struct.inc"
;
static ComputePlan plan_now;
const ComputePlan& compute_warm_plan() { return plan_now; }
static bool preparing = false;
static bool load_at_create = true;
static bool programs_load_at_create() { return load_at_create; }
static uint64_t program_cache_stamp() { return 42; }
static bool pipelines_stamp_ok(uint64_t stamp) { return stamp == 42; }
static uint64_t spirv_tag_now = 0;
static uint64_t spirv_module_ids_tag() { return spirv_tag_now; }
static uint32_t pin_tag_now = 0;
static uint32_t pipeline_pin_policy_tag() { return pin_tag_now; }
static size_t second_pass_steps_now = 10;
static size_t start_second_pass_steps() { return second_pass_steps_now; }
static std::string built_path;
static std::string precompile_built_path() { return built_path; }
static bool env_on(const char* name) { return preparing && std::string_view(name) == "LONGSHOT_PREPARE_ONLY"; }
std::vector<uint64_t> program_cache_compute_keys() { return {11, 22, 33, 44}; }
static bool files_unused = false;   // (MoltenVK: the cache's files neither read nor written)
static bool pcache_files_unused() { return files_unused; }
static bool pcache_dropped = false;
static bool pcache_drop_stale() { return pcache_dropped; }
static bool pcache_file_rejected = false;
static void pcache_init() {}
static bool stopped_now = false;
static bool prepare_stopped() { return stopped_now; }
struct StartNoteRefs { int kept = 0; };
static StartNoteRefs start_note_refs_kept{};
static int warm_run_calls = 0;
static int start_measure_resets = 0;
static bool warm_stops_midway = false;
static size_t warm_progress_done = 0, warm_progress_total = 0;
static void programs_start_measure(bool begin) {
    if (begin) start_measure_resets++;
}


static constexpr int VK_DRIVER_ID_AMD_PROPRIETARY = 1;
static struct {
    int driver_id = 0;
    bool mesh_fallback = false, task_mesh_fallback = false, mesh_only_fallback = false, mesh_fallback_forced = false;
    int device = 1;
#include "cut/mesh_uses_fallback.inc"
} dev;
#include "cut/warm_coverage.inc"
#include "cut/warm_built.inc"
static void precompile_warm(void (*progress)(size_t done, size_t total)) {
    warm_run_calls++;
    if (progress) progress(10, 10);
    if (warm_stops_midway) {
        stopped_now = true;
        return;
    }
    precompile_built_write(3, warm_coverage(), preparing);
}
#include "cut/start_spirv_warm.inc"
struct Record { unsigned kind; };
static std::mutex disk_mu;
static bool disk_on = true;
static void disk_init() {}
static const std::map<uint64_t, std::vector<Record>> disk_records{{11, {{1}}}, {54, {{4}}}, {55, {{4}}}, {66, {}}};
static const std::map<uint64_t, std::vector<Record>> disk_taken{{55, {{4}}}, {77, {{4}}}};
#include "cut/warm_fallback_keys.inc"

using VkPipeline = int;
using VkResult = int;
static VkResult fallback_compute_result = 0;
static VkResult fallback_fails_with = 0;   // (0: made)
static bool fallback_retry = false;        // (Metal's compiler service out of reach)
struct Program {
    bool fallback = true, failed = false, layout = false;
    std::vector<VkPipeline> fallback_compute;
};
static void ensure_layout(Program& p) { p.layout = true; }
static bool fallback_compute_pipelines(Program& p) {
    CHECK(p.layout);
    fallback_compute_result = fallback_fails_with;
    if (fallback_fails_with) return false;
    p.fallback_compute = {1, 0, 2};
    return true;
}
static std::vector<int> released;
static void vkDestroyPipeline(int, VkPipeline pipeline, void*) { released.push_back(pipeline); }

TEST_CASE("the fallback suffix builds and releases the stages it creates") {
    Program p;
    released.clear();
    int mesh_failed = 0, mesh_stages = 0, passing = 0;
    const auto warm = [&](size_t i, size_t ordinary) {
#include "cut/warm_fallback_stage.inc"
    };
    warm(0, 1);
    CHECK_FALSE(p.layout);
    warm(1, 1);
    CHECK(mesh_failed == 0);
    CHECK(mesh_stages == 2);
    CHECK((released == std::vector<int>{1, 2}));
    CHECK(p.fallback_compute.empty());
    fallback_fails_with = warm_bounded::kOutOfDeviceMemory;
    warm(1, 1);
    CHECK_MESSAGE((mesh_failed == 1 && passing == 1), "a fallback stage short of memory left the preparation's marker");
    fallback_fails_with = -3;   // (VK_ERROR_INITIALIZATION_FAILED: the driver refuses it every time, and in play)
    warm(1, 1);
    CHECK_MESSAGE((mesh_failed == 2 && passing == 1), "a refused fallback stage held the marker back");
    fallback_retry = true;
    warm(1, 1);
    CHECK_MESSAGE((mesh_failed == 3 && passing == 2), "a fallback stage the compiler service was not asked for left the preparation's marker");
    fallback_retry = false;
    fallback_fails_with = 0;
}

std::vector<uint64_t> warm_keys() {
#include "cut/warm_pick.inc"
    return computes;
}

static bool is(const std::vector<uint64_t>& got, std::vector<uint64_t> want) {
    std::vector<uint64_t> g = got;
    std::sort(g.begin(), g.end());
    std::sort(want.begin(), want.end());
    return g == want;
}

TEST_CASE("the warm's compute programs and its marker") {
    plan_now = {};
    plan_now.keys = {22};
    dev = {VK_DRIVER_ID_AMD_PROPRIETARY, true};
    preparing = false;
    CHECK(is(warm_keys(), {22}));
    preparing = true;
    // The loop dispatches by index. Ordinary programs have to precede the fallback suffix.
    const std::vector<uint64_t> expected{22, 54, 55, 77};   // disk only, both lists, borrowed only
    CHECK(warm_keys() == expected);
    dev = {VK_DRIVER_ID_AMD_PROPRIETARY, false, true, true};   // Automatic on Windows RDNA2
    CHECK(warm_keys() == expected);
    dev.mesh_only_fallback = false;   // Task shaders alone still use compute.
    CHECK(warm_keys() == expected);
    plan_now.learned_only = true;
    CHECK(is(warm_keys(), {22}));
    plan_now.learned_only = false;
    plan_now.none = true;
    CHECK(warm_keys().empty());
    plan_now.none = false;
    dev = {VK_DRIVER_ID_AMD_PROPRIETARY, false};
    CHECK(is(warm_keys(), {22}));
    dev = {0, true};   // Any other driver on the fallback (RADV, the Steam Deck's Automatic)
    CHECK(warm_keys() == expected);
    files_unused = true;
    CHECK_MESSAGE(is(warm_keys(), {22}), "MoltenVK compiled fallback stages its unsaved cache lets go");
    files_unused = false;
    preparing = false;
    dev = {VK_DRIVER_ID_AMD_PROPRIETARY, false};   // (the marker's plan coverage below: a GPU with mesh shaders)

    TempDir tmp;
    built_path = tmp / "notes.built";
    plan_now = {};
    plan_now.all = true;
    plan_now.keys = {22};
    CHECK_MESSAGE(is(warm_keys(), {11, 22, 33, 44}), "no switch and no default: not every kept compute program (as before)");

    plan_now = {};
    plan_now.keys = {22, 44, 99};
    CHECK_MESSAGE(is(warm_keys(), {22, 44}),
          "listed (Mesa's Intel driver): not the plan's programs alone (#1344: every kept one, 4,059 on an Iris Xe)");

    plan_now = {};
    plan_now.all = true;   // ("listed" with nothing listed, or "all")
    CHECK_MESSAGE(is(warm_keys(), {11, 22, 33, 44}), "a plan of every program: not every kept one");

    plan_now = {};
    plan_now.none = true;
    plan_now.keys = {22};
    CHECK_MESSAGE(warm_keys().empty(), "none: some compute programs warmed");

    plan_now = {};
    plan_now.keys = {22, 44};
    precompile_built_write(3, plan_now.coverage());
    preparing = true;
    CHECK_MESSAGE(precompile_covers_notes(), "same listed set misses its marker");
    plan_now.keys.insert(99);
    CHECK_MESSAGE(!precompile_covers_notes(), "new listed compute reused the smaller warm");
    plan_now.all = true;
    CHECK_MESSAGE(!precompile_covers_notes(), "All reused the Most warm");
    preparing = false;
    precompile_built_write(3, plan_now.coverage());
    preparing = true;
    plan_now.all = false;
    CHECK_MESSAGE(precompile_covers_notes(), "Most missed the full warm");

    FILE* f = std::fopen(precompile_built_path().c_str(), "wb");
    const uint64_t legacy[2] = {42, 3};
    std::fwrite(legacy, sizeof legacy, 1, f);
    std::fclose(f);
    CHECK_MESSAGE(!precompile_covers_notes(), "Builder trusted legacy compute coverage");
    preparing = false;
    CHECK_MESSAGE(precompile_covers_notes(), "ordinary start discarded its legacy marker");

    // On the mesh fallback a Builder's warm builds the fallback's stages too: a marker of a warm that did not (play's, or a
    // Builder's before it built them) covers it no more, of the same listed set or of every program
    dev = {0, true};
    plan_now = {};
    plan_now.keys = {22};
    precompile_built_write(3, plan_now.coverage());
    preparing = true;
    CHECK_MESSAGE(!precompile_covers_notes(), "a marker without the fallback's stages covered a Builder that builds them");
    precompile_built_write(3, warm_coverage(), true);
    CHECK_MESSAGE(precompile_covers_notes(), "the Builder's marker with the fallback's stages did not cover it");
    preparing = false;
    plan_now.all = true;
    precompile_built_write(3, plan_now.coverage());
    preparing = true;
    CHECK_MESSAGE(!precompile_covers_notes(), "a play warm of every program covered a Builder that builds the fallback's stages");
    precompile_built_write(3, warm_coverage(), true);
    CHECK(precompile_covers_notes());
    preparing = false;
    CHECK_MESSAGE(precompile_covers_notes(), "play did not take a Builder's marker of every program with the fallback's stages");
    dev = {VK_DRIVER_ID_AMD_PROPRIETARY, false};
    for (uint64_t k = 1; k < 40; k++) {   // (plans whose word has every pattern of its low bits: an older build's marker)
        plan_now = {};
        plan_now.keys = {k};
        precompile_built_write(3, plan_now.coverage());
        preparing = true;
        CHECK_MESSAGE(precompile_covers_notes(), "a Builder without the fallback dropped an older build's marker of its plan");
        preparing = false;
    }
}

TEST_CASE("a --prepare-shaders run leaves the marker from its warm alone") {
    TempDir tmp;
    dev = {VK_DRIVER_ID_AMD_PROPRIETARY, false};
    built_path = tmp / pcache_stamp::kBuiltFile;   // (its name: pcache_stamp.h finished_for reads it by it)
    plan_now = {};
    plan_now.keys = {22};
    const auto there = [] { return std::filesystem::exists(built_path); };
    preparing = true;
    precompile_built_write(3, plan_now.coverage());
    CHECK_MESSAGE(!there(), "the preparation left the marker by another writer than its warm (the give-up, RX_VK_LOAD=start's)");
    precompile_built_write(3, plan_now.coverage(), true);
    CHECK_MESSAGE((there() && precompile_covers_notes()), "the preparation's warm left no marker that covers its notes");
    const auto words = [] {
        std::vector<uint64_t> w(8);
        FILE* f = std::fopen(precompile_built_path().c_str(), "rb");
        w.resize(f ? std::fread(w.data(), sizeof(uint64_t), w.size(), f) : 0);
        if (f) std::fclose(f);
        return w;
    };
    // (its whole record at once, told as a preparation's; and what a build before it reads there: its stamp, the whole word)
    std::vector<uint64_t> w = words();
    CHECK_MESSAGE(warm_bounded::by_preparation(w.data(), w.size(), pcache_stamp::kBuiltWhole), "not a preparation's record");
    CHECK((w.size() == 5 && w[0] == 42 && w[1] == 3 && w[2] == plan_now.coverage()));
    CHECK(pcache_stamp::finished_for(tmp.path.string() + "/", 42));
    CHECK_MESSAGE(!std::filesystem::exists(built_path + ".part"), "the record's part left behind");
    // (a play process's warm after it rewrites it as its own: three words, then the whole word)
    preparing = false;
    precompile_built_write(3, plan_now.coverage());
    w = words();
    CHECK((w.size() == 3 && !warm_bounded::by_preparation(w.data(), w.size(), pcache_stamp::kBuiltWhole)));
    std::filesystem::remove(built_path);
    precompile_built_write(3, plan_now.coverage());
    CHECK_MESSAGE((there() && precompile_covers_notes()), "a play process left no marker");
}

TEST_CASE("upgrading or toggling load-time SPIR-V passes re-warms pipelines and carries main's cache") {
    TempDir tmp;
    const std::string dir = tmp.path.string() + "/";
    built_path = tmp / pcache_stamp::kBuiltFile;
    plan_now = {};
    plan_now.keys = {22};
    preparing = false;

    // Simulate a prepared cache from main (spirv_module_ids_tag() == 0).
    spirv_tag_now = 0;
    precompile_built_write(3, plan_now.coverage(), true);
    REQUIRE(pcache_stamp::write(dir, pipeline_cache_stamp()));
    write_file(dir + pcache_stamp::kMainFile, "main-pipelines", 14);
    CHECK(precompile_covers_notes());
    CHECK(pcache_stamp::finished_for(dir, 42));

    // Upgrading to a build with active load-time SPIR-V passes invalidates .built
    // (forcing one-time precompile_warm before the title screen) while carrying main's
    // pipeline cache file rather than dropping unchanged pipelines.
    constexpr uint64_t kTagA = 0x53505256000000A1ull;
    constexpr uint64_t kTagB = 0x53505256000000B2ull;
    spirv_tag_now = kTagA;
    CHECK_FALSE(precompile_covers_notes());
    const pcache_stamp::Dropped carried = pcache_stamp::check(dir, pipeline_cache_stamp(), pipeline_cache_stamp_ok);
    CHECK((carried.carried && carried.files == 0 && carried.base == 14));
    uint64_t stamp_now = 0;
    CHECK((pcache_stamp::read(dir, &stamp_now) && stamp_now == (42ull ^ kTagA)));

    // After precompile_warm completes, .built stores pipeline_cache_stamp() and covers notes again.
    precompile_built_write(3, plan_now.coverage(), true);
    CHECK(precompile_covers_notes());
    CHECK(pcache_stamp::finished_for(dir, 42ull ^ kTagA));

    // Toggling any pass switch (or turning all passes off) invalidates .built again.
    spirv_tag_now = kTagB;
    CHECK_FALSE(precompile_covers_notes());
    spirv_tag_now = 0;
    CHECK_FALSE(precompile_covers_notes());
}

TEST_CASE("start mode warms SPIR-V-rewritten pipelines (including mesh fallback) with bounded memory before preload") {
    TempDir tmp;
    built_path = tmp / pcache_stamp::kBuiltFile;
    plan_now = {};
    plan_now.keys = {22};
    preparing = false;
    files_unused = false;
    pcache_dropped = false;
    pcache_file_rejected = false;
    stopped_now = false;
    warm_stops_midway = false;
    warm_run_calls = 0;
    start_measure_resets = 0;
    warm_progress_done = warm_progress_total = 0;
    const auto capture_progress = [](size_t d, size_t t) { warm_progress_done = d, warm_progress_total = t; };

    // 1. Main parity (spirv_module_ids_tag() == 0): start mode does not warm and warm_takes_fallback stays false.
    load_at_create = false;
    dev = {0, true};   // fallback GPU (e.g. RADV RX 580)
    spirv_tag_now = 0;
    CHECK(is(warm_keys(), {22}));
    CHECK_FALSE(precompile_warm_for_start(capture_progress));
    CHECK((warm_run_calls == 0 && start_measure_resets == 0));

    // 2. Simulate main's prepared .built marker, then upgrade to active load-time SPIR-V passes in start mode
    //    (longshot_load_start.txt present).
    precompile_built_write(3, plan_now.coverage(), true);
    CHECK(precompile_covers_notes());
    constexpr uint64_t kTag = 0x53505256000000A1ull;
    spirv_tag_now = kTag;
    CHECK_FALSE(precompile_covers_notes());

    // Start mode with active SPIR-V passes must warm mesh-fallback compute stages too so a 16 GB brake cannot leave
    // rewritten fallback stages to compile during play.
    const std::vector<uint64_t> expected_with_fallback{22, 54, 55, 77};
    CHECK(warm_keys() == expected_with_fallback);
    start_note_refs_kept.kept = 7;
    CHECK(precompile_warm_for_start(capture_progress));
    CHECK(warm_run_calls == 1);
    CHECK(start_measure_resets == 1);
    CHECK(start_note_refs_kept.kept == 0);
    // Progress bar must reserve the estimated second-pass steps (not 1) so PrepareBar stays well under 100% until
    // start's second pass finishes.
    CHECK((warm_progress_done == 10 && warm_progress_total == 10 + second_pass_steps_now));
    CHECK(precompile_covers_notes());

    // 2b. Wave64 fragment pinning policy (RX_VK_FRAG_WAVE64) also triggers bounded start-mode warm when its tag
    //     differs from main's legacy .built marker, and advances PrepareBar smoothly across both passes.
    spirv_tag_now = 0;
    pin_tag_now = wave64_policy::pin_policy_tag(true);
    std::filesystem::remove(built_path);
    precompile_built_write(3, plan_now.coverage(), true);   // written with pin_tag_now
    CHECK(precompile_covers_notes());
    pin_tag_now = wave64_policy::pin_policy_tag(true, 2u);
    CHECK_FALSE(precompile_covers_notes());
    static lsvk::PrepareBar two_pass_bar;
    static std::vector<double> pass2_fracs;
    static bool in_pass2 = false;
    two_pass_bar = lsvk::PrepareBar{};
    two_pass_bar.skip(0), two_pass_bar.skip(1), two_pass_bar.guess(2, 1);
    pass2_fracs.clear();
    in_pass2 = false;
    auto bar_tick = +[](size_t done, size_t total) {
        warm_progress_done = done, warm_progress_total = total;
        two_pass_bar.at(2, done, total);
        if (in_pass2) pass2_fracs.push_back(two_pass_bar.fraction());
    };
    CHECK(precompile_warm_for_start(bar_tick));
    const double after_warm_frac = two_pass_bar.fraction();
    CHECK(after_warm_frac < 0.60);
    in_pass2 = true;
    for (size_t d = 0; d <= second_pass_steps_now; d += 2) start_steps::create(d, second_pass_steps_now);
    start_steps::end();
    in_pass2 = false;
    REQUIRE(pass2_fracs.size() >= 5);
    CHECK(pass2_fracs.front() < 0.60);
    CHECK(pass2_fracs.back() >= 0.999);
    pin_tag_now = 0;
    spirv_tag_now = kTag;
    warm_run_calls = 1;
    start_measure_resets = 1;
    std::filesystem::remove(built_path);
    precompile_built_write(3, warm_coverage(), true);

    // 3. Second start in start mode finds the updated .built marker and skips bounded warm.
    CHECK_FALSE(precompile_warm_for_start(capture_progress));
    CHECK((warm_run_calls == 1 && start_measure_resets == 1));

    // 4. Driver update rejecting pcache removes stale .built and re-warms.
    pcache_file_rejected = true;
    CHECK(precompile_warm_for_start(capture_progress));
    CHECK((warm_run_calls == 2 && start_measure_resets == 2));
    pcache_file_rejected = false;

    // 5. Window closed mid-warm stops cleanly without resetting start's memory baseline.
    std::filesystem::remove(built_path);
    warm_stops_midway = true;
    CHECK_FALSE(precompile_warm_for_start(capture_progress));
    CHECK((warm_run_calls == 3 && start_measure_resets == 2 && stopped_now));
    warm_stops_midway = false;
    stopped_now = false;

    // 6. MoltenVK (pcache_files_unused), --prepare-shaders, and create-mode fallthrough skip start_needs_spirv_warm.
    files_unused = true;
    CHECK_FALSE(precompile_warm_for_start(capture_progress));
    files_unused = false;
    preparing = true;
    CHECK_FALSE(precompile_warm_for_start(capture_progress));
    preparing = false;
    load_at_create = true;
    CHECK(is(warm_keys(), {22}));
    CHECK_FALSE(precompile_warm_for_start(capture_progress));
    CHECK(warm_run_calls == 3);

    // 7. A twice-crashed warm (ended_inside >= 2) writes ComputePlan::every without kFallbackWarmed; start mode must
    //    accept it on the 3rd launch so it does not loop forever, while a Builder still requires kFallbackWarmed.
    load_at_create = false;
    plan_now.all = true;
    precompile_built_write(3, plan_now.coverage());
    CHECK(precompile_covers_notes());
    preparing = true;
    CHECK_FALSE(precompile_covers_notes());
    preparing = false;
    load_at_create = true;
    spirv_tag_now = 0;
}
