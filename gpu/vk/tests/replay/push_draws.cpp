// Two draws of one program, bound the same, with other constants pushed between them (apply_state, vk_replay.cpp; desc_stages_record
// and desc_stages_match, vk_draw.cpp: cut): the second reads its own. A draw keeps the descriptors of the one before it, or renews its
// uniform buffers' alone, by the generations of its stages; the pushed constants are in a uniform buffer that neither renews.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/vk_state.h"
using namespace lsvk;

[[maybe_unused]] static void logf(const char*, ...) {}
[[maybe_unused]] static bool env_on(const char*) { return false; }
[[maybe_unused]] static bool dump_on() { return false; }
[[maybe_unused]] static int dump_seq() { return 0; }
[[maybe_unused]] static void log_stage_bind(uint32_t, int) {}
[[maybe_unused]] static void note_rebound(const nvn_prog&) {}
struct CondNote { int64_t present; uint64_t addr, x, y; int mode; bool on; };
[[maybe_unused]] static CondNote cond_ring[1 << 15];
[[maybe_unused]] static uint32_t cond_ring_at = 0;
[[maybe_unused]] static int64_t presents_now = 0;
struct Host { static bool gpu_read(uint64_t, void*, uint64_t) { return false; } };
[[maybe_unused]] static Host the_host, *host = &the_host;
#include "cut/part_occ_report.inc"
;
[[maybe_unused]] static std::deque<OccReport> occ_pending;
[[maybe_unused]] static uint64_t rec_part_next = 0;
#include "cut/part_payload.inc"
#include "cut/pd_apply_state.inc"

struct Stage { int nvn_stage; };
struct Program { std::vector<Stage> stages; };
struct Writer { uint64_t build_id = 0; };
static Writer& dw() { static Writer w; return w; }
static uint64_t gens[8] = {};
static const uint64_t* state_ubo_gen(const NvnState&) { return gens; }
#include "cut/pd_desc_bound.inc"

namespace {
struct Draws {
    NvnState s;
    Program p{{{1}, {2}}};
    DescBound kept;
    uint32_t bound = 0;   // (the pushed word in the set that is bound)
    int builds = 0;

    void push(uint32_t offset, uint32_t value, bool graphics = true) {
        std::vector<uint8_t> op(sizeof(nvn_p_push_const) + 4);
        nvn_p_push_const c{};
        c.offset = offset, c.size = 4, c.graphics = graphics;
        std::memcpy(op.data(), &c, sizeof c), std::memcpy(op.data() + sizeof c, &value, 4);
        CHECK(apply_state<true>(s, NOP_PUSH_CONST, op.data(), (uint32_t)op.size(), [] { return gens; }, [](uint64_t, uint64_t&) {}));
    }
    void uniform(int stage, uint64_t addr) {
        nvn_p_bind_buf b{};
        b.stage = stage, b.index = 0, b.addr = addr, b.size = 256;
        CHECK(apply_state<true>(s, NOP_BIND_UBO, (const uint8_t*)&b, sizeof b, [] { return gens; }, [](uint64_t, uint64_t&) {}));
    }
    /// (draw()'s choice, vk_draw.cpp: the same descriptors, the uniform buffers' alone, or all)
    uint32_t draw() {
        const bool same = kept.valid && (kept.bind == s.bind_gen || desc_stages_match(kept, s, p, false));
        const bool uniforms = kept.valid && !same && desc_stages_match(kept, s, p, true);
        if (!same && !uniforms) bound = s.gfx_push.word(0), builds++;
        kept.valid = true, kept.bind = s.bind_gen;
        desc_stages_record(kept, s, p);
        return bound;
    }
};
}  // namespace

TEST_CASE("each draw reads what was pushed for it") {
    Draws d;
    d.push(0, 11);
    CHECK(d.draw() == 11);
    d.push(0, 22);
    CHECK(d.draw() == 22);
}

TEST_CASE("and where a uniform buffer was bound anew as well") {
    Draws d;
    d.push(0, 11);
    CHECK(d.draw() == 11);
    d.uniform(1, 0x4000);
    d.push(0, 22);
    CHECK(d.draw() == 22);
}

TEST_CASE("descriptors are kept while the pushed constants are the same") {
    Draws d;
    d.push(0, 11);
    d.draw();
    d.push(0, 11);
    CHECK(d.draw() == 11);
    d.uniform(1, 0x8000);
    CHECK(d.draw() == 11);
    d.push(0, 33, false);   // (a compute program's)
    CHECK(d.draw() == 11);
    CHECK(d.builds == 1);
}
