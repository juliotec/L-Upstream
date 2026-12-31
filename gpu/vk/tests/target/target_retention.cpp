// The eviction pass's choice (vk_texture.cpp texture_frame, cut) with finalized_obsolete over laps of terrain tiles
// (260 x 260 RG8, nine levels) drawn once, finalized, never drawn over (issue 1443): those whose storage the game
// wrote over (three quarters of it or more, not a small texture's) go, within the budget and over it.
#include "check.h"
#include "settings_stand_in.h"
#include "std_all.h"
#include <tuple>
#include "gpu/vk/evict_retire.h"
#include "gpu/vk/keep_rendered.h"
#include "gpu/vk/sieve_evict.h"
#include "gpu/vk/target_overlap.h"
#include "gpu/vk/tex_btree_get_fast.h"
#include "gpu/vk/vram_compact.h"
namespace lsvk {
struct Texture {
  uint64_t gpu = 0, guest = 0, guest_size = 0, last_frame = 0, last_written = 0, first_written = 0, first_render_frame = 0,
           last_value = 0, bytes = 0, pad = 0, dcc_shadow_bytes = 0;
  uint32_t levels = 1, layers = 1, depth = 1, width = 0, height = 0, id = 0, release_gen = 0;
  int nvn_format = 0;
  bool gpu_written = false, released = false, retiring = false;
  std::atomic<uint8_t> sieve_visited{0};
};
using Ranges = std::vector<std::pair<uint64_t, uint64_t>>;
uint64_t frame_no = 1, total_bytes = 0, retiring_bytes = 0;
std::map<uint64_t, std::unique_ptr<Texture>> textures;
std::unordered_multimap<uint64_t, Texture*> by_gpu;
std::map<uint64_t, std::pair<uint64_t, uint64_t>> gpu_owned;
GpuOwnedBTree gpu_owned_btree;
int fast_mode = 0;   // (RX_VK_TEX_BTREE_GET_FAST: 0 the map, 1 the tree, 2 both, compared)
int tex_btree_fast_cur_mode() { return fast_mode; }
void sync_gpu_owned_mode(int) {}
std::atomic<uint64_t> chk_checks{0}, chk_hits{0}, chk_mismatches{0};
std::unordered_map<uint64_t, uint64_t> written_since_release;   // (guest -> bytes of its storage the CPU wrote)
bool flushable(const Texture&) { return true; }
void memory_written_runs(uint64_t guest, uint64_t, uint32_t, Ranges& out) {
  const auto it = written_since_release.find(guest);
  if (it != written_since_release.end() && it->second) out.push_back({0, it->second});
}
uint64_t dead_min_unused_presents() { return 1; }
bool stale_alias_on() { return true; }
bool target_layers_over_on() { return true; }
void logf(const char*, ...) {}
#include "cut/tex_finalized_obsolete.inc"
vram_compact::AgeClock ages;
std::vector<Texture*> choose(uint64_t completed, bool sweep, uint64_t budget, bool evict_emergency = false,
                             uint64_t evict_to = 0, uint64_t rule_to = 0, uint64_t evict_drain_target = 0) {
  const bool known = true;
  const uint64_t used = 1ull << 30, allowed = 8ull << 30, hold_to = 0;
  static constexpr uint64_t min_unused = 60;
#include "cut/tex_evict_choice.inc"
  std::vector<Texture*> out;
  for (const Evict& e : evict) out.push_back(e.tex);
  return out;
}
}  // namespace lsvk
using namespace lsvk;

constexpr int kPerLap = 60, kLapFrames = 300;
static Texture* make_tile(uint64_t gpu, uint64_t bytes, uint64_t pad) {
  static uint32_t ids;
  auto t = std::make_unique<Texture>();
  t->id = ++ids, t->gpu = t->guest = gpu, t->guest_size = t->bytes = bytes, t->pad = pad, t->width = t->height = 260;
  t->levels = 9, t->nvn_format = 0xd, t->gpu_written = true;
  t->first_render_frame = t->first_written = t->last_written = t->last_frame = frame_no;
  Texture* p = t.get();
  textures[t->id] = std::move(t);
  by_gpu.emplace(gpu, p);
  gpu_owned[gpu] = {gpu + bytes, 1}, gpu_owned_btree.insert(gpu, gpu + bytes, 1);
  total_bytes += bytes + pad;
  return p;
}
static void apply(const std::vector<Texture*>& gone) {
  for (Texture* t : gone) {
    total_bytes -= std::min(total_bytes, t->bytes + t->pad);
    auto r = by_gpu.equal_range(t->gpu);
    for (auto it = r.first; it != r.second; ++it)
      if (it->second == t) {
        by_gpu.erase(it);
        break;
      }
    written_since_release.erase(t->guest);
    textures.erase(t->id);
  }
}
// Laps of kPerLap tiles; from lap `reused_after` on the game writes `written` of each tile's storage of that many laps back
static size_t run(int laps, uint64_t budget, int reused_after, double written = 1.0, uint64_t texels = 176 * 1024,
                  uint64_t pad = 149 * 1024) {
  textures.clear(), by_gpu.clear(), gpu_owned.clear(), gpu_owned_btree = {}, written_since_release.clear();
  frame_no = 1, total_bytes = 0;
  uint64_t next = 0x10000000;
  std::vector<std::vector<uint64_t>> lap_ids;
  for (int lap = 0; lap < laps; lap++) {
    std::vector<uint64_t> mine;
    for (int i = 0; i < kPerLap; i++, next += 0x80000) mine.push_back(make_tile(next, texels, pad)->id);
    lap_ids.push_back(mine);
    for (int f = 0; f < kLapFrames; f++) {
      frame_no++;
      for (uint64_t id : mine) {
        const auto it = textures.find(id);
        if (it != textures.end() && frame_no == it->second->first_written + 3) it->second->released = true, it->second->release_gen = 1;
      }
      if (reused_after && lap >= reused_after && f == 0)
        for (uint64_t id : lap_ids[lap - reused_after]) {
          const auto it = textures.find(id);
          if (it != textures.end()) written_since_release[it->second->guest] = (uint64_t)(written * (double)it->second->guest_size);
        }
      apply(choose(frame_no, total_bytes <= budget, budget));
    }
  }
  size_t alive = 0;
  for (const auto& l : lap_ids)
    for (uint64_t id : l) alive += textures.count(id);
  return alive;
}

TEST_CASE("a finalized render target goes once the game has written over its storage") {
  const uint64_t big = 64ull << 30;
  for (int mode : {0, 1, 2}) {
    CAPTURE(mode);
    fast_mode = mode;
    CHECK(run(30, big, 2) <= 3 * (size_t)kPerLap);
    CHECK(run(30, 1ull << 20, 2) <= 3 * (size_t)kPerLap);
    CHECK(run(10, big, 2, 0.25) == 10 * kPerLap);
    CHECK(run(10, big, 2, 0.5) == 10 * kPerLap);
    CHECK(run(10, big, 2, 0.75) <= 3 * (size_t)kPerLap);
    CHECK(run(10, big, 2, 1.0, 16 * 1024, 48 * 1024) == 10 * kPerLap);   // (a small texture: never by its pages)
  }
  CHECK(chk_mismatches == 0);
}

TEST_CASE("smooth budget eviction paces live textures without a 1/8 cliff") {
  auto populate_live = [](size_t count, uint64_t each_bytes) {
    textures.clear(), by_gpu.clear(), gpu_owned.clear(), gpu_owned_btree = {}, written_since_release.clear();
    frame_no = 1000, total_bytes = 0, retiring_bytes = 0;
    for (size_t i = 0; i < count; i++) {
      auto t = std::make_unique<Texture>();
      t->id = (uint32_t)(i + 1);
      t->gpu = t->guest = 0x20000000ull + i * each_bytes;
      t->guest_size = t->bytes = each_bytes;
      t->width = 512, t->height = 512, t->last_frame = 100 + i;
      by_gpu.emplace(t->gpu, t.get());
      total_bytes += each_bytes;
      textures[t->id] = std::move(t);
    }
  };

  // 2520 MB of live textures slightly over a 2500 MB budget (Deck-like):
  // legacy drops ~336 MB (to 7/8 = 2187.5 MB) in one pass; smooth drains the exact same 7/8 target across
  // consecutive presents capped at 64 MB / 128 live textures each, reaching identical steady-state headroom.
  const uint64_t budget = 2500ull << 20;
  const uint64_t target78 = budget / 8 * 7;
  populate_live(630, 4ull << 20);
  auto legacy = choose(frame_no, false, budget, false, 0, 0, 0);
  CHECK(legacy.size() == 84);   // (2520 -> 2184 MB <= 2187.5 MB in one cliff)

  populate_live(630, 4ull << 20);
  vram_compact::DrainState drain;
  int steps = 0;
  size_t total_evicted = 0;
  while (steps < 12) {
    const uint64_t dt = drain.prepare(total_bytes, budget, true, false);
    if (!dt && total_bytes <= budget) break;
    auto batch = choose(frame_no, !dt && total_bytes <= budget, budget, false, 0, 0, dt);
    CHECK(batch.size() <= 16);   // (at most 64 MB / 4 MB = 16 live textures per present)
    apply(batch);
    drain.finish(total_bytes, 0, batch.size(), false);
    total_evicted += batch.size();
    steps++;
  }
  CHECK(steps == 6);             // (5 * 16 + 4 = 84 textures drained over 6 consecutive presents)
  CHECK(total_evicted == legacy.size());
  CHECK(total_bytes == (2184ull << 20));
  CHECK(!drain.active());

  // When evict_drain_target is lower than budget / 8 * 7 (e.g. mid-drain budget rose), evict_stop_target honours it.
  populate_live(630, 4ull << 20);   // 2520 MB
  auto lower_dt = choose(frame_no, false, 3000ull << 20, false, 0, 0, target78);
  CHECK(lower_dt.size() == 16);     // (3000 * 7/8 = 2625 MB would evict 0, but evict_drain_target=2187.5 MB drains!)

  // Non-size-budget pressure (evict_drain_target == 0, e.g. 90% rule on Tier-1 dGPU) is NOT throttled by smooth cap.
  populate_live(630, 4ull << 20);
  auto non_size = choose(frame_no, false, budget, false, 0, 0, 0);
  CHECK(non_size.size() == legacy.size());

  // Mixed dead + live textures: dead targets do NOT count against the live pacing cap, still get evicted
  // after live hits 64 MB, and count toward the 7/8 stop target alongside live evictions.
  populate_live(615, 4ull << 20);   // 2460 MB of live textures
  for (size_t i = 0; i < 15; i++) {
    auto t = std::make_unique<Texture>();
    t->id = (uint32_t)(1000 + i);
    t->gpu = t->guest = 0x50000000ull + i * (4ull << 20);
    t->guest_size = t->bytes = 4ull << 20;
    t->width = 512, t->height = 512, t->gpu_written = true, t->released = true, t->release_gen = 1;
    t->first_render_frame = t->first_written = t->last_written = t->last_frame = 50 + i;
    written_since_release[t->guest] = t->guest_size;
    by_gpu.emplace(t->gpu, t.get());
    total_bytes += t->bytes;
    textures[t->id] = std::move(t);
  }
  // 2520 MB -> 7/8 = 2187.5 MB (336 MB needed): 15 dead (60 MB, uncapped) + 16 live (64 MB cap) = 31 on tick 1.
  auto mixed = choose(frame_no, false, budget, false, 0, 0, target78);
  CHECK(mixed.size() == 31);   // (catches counting obsolete dead targets toward the live cap)

  // Dead targets (both drawn-over and finalized-obsolete) sorted AFTER > 64 MB of live textures must STILL be
  // evicted even after the live cap hits, and older drawn-over targets must not consume the live cap either.
  populate_live(640, 4ull << 20);   // 2560 MB live (last_frame = 100..739)
  for (size_t i = 0; i < 10; i++) {
    const uint64_t addr = 0x100000000ull + i * (4ull << 20);
    auto dead_t = std::make_unique<Texture>();
    dead_t->id = (uint32_t)(1500 + i);
    dead_t->gpu = dead_t->guest = addr;
    dead_t->guest_size = dead_t->bytes = 4ull << 20;
    dead_t->width = 512, dead_t->height = 512, dead_t->gpu_written = true;
    dead_t->first_render_frame = dead_t->first_written = dead_t->last_written = dead_t->last_frame = i < 5 ? 50 + i : 900 + i;
    by_gpu.emplace(addr, dead_t.get());
    total_bytes += dead_t->bytes;
    textures[dead_t->id] = std::move(dead_t);

    auto newer = std::make_unique<Texture>();
    newer->id = (uint32_t)(1600 + i);
    newer->gpu = newer->guest = addr;
    newer->guest_size = newer->bytes = 1024;
    newer->width = 16, newer->height = 16, newer->gpu_written = true;
    newer->first_render_frame = newer->first_written = newer->last_written = newer->last_frame = frame_no - 1;
    by_gpu.emplace(addr, newer.get());
    textures[newer->id] = std::move(newer);
  }
  for (size_t i = 0; i < 5; i++) {
    auto obs = std::make_unique<Texture>();
    obs->id = (uint32_t)(1700 + i);
    obs->gpu = obs->guest = 0x110000000ull + i * (4ull << 20);
    obs->guest_size = obs->bytes = 4ull << 20;
    obs->width = 512, obs->height = 512, obs->gpu_written = true, obs->released = true, obs->release_gen = 1;
    obs->first_render_frame = obs->first_written = obs->last_written = obs->last_frame = 910 + i;   // AFTER live!
    written_since_release[obs->guest] = obs->guest_size;
    by_gpu.emplace(obs->gpu, obs.get());
    total_bytes += obs->bytes;
    textures[obs->id] = std::move(obs);
  }
  // total_bytes = 2620 MB; evict_stop_at = 2187.5 MB.
  // Expect: 5 older drawn-over + 16 live (64 MB cap) + 5 younger drawn-over + 5 younger obsolete = 31!
  auto after_cap = choose(frame_no, false, budget, false, 0, 0, target78);
  CHECK(after_cap.size() == 31);

  // Default compact_on() hold path (by_hold = true): multi-present drain crosses total_bytes <= budget
  // and keeps draining down to 7/8 because rule_to = std::min(rule_to, dt) while DrainState is active.
  populate_live(630, 4ull << 20);   // 2520 MB live (age 80: < kHoldUnused=180, >= need_unused=60)
  for (auto& kv : textures) kv.second->last_frame = frame_no - 80;
  vram_compact::DrainState hold_drain;
  int hold_steps = 0;
  size_t hold_evicted = 0;
  while (hold_steps < 12) {
    const uint64_t dt = hold_drain.prepare(total_bytes, budget, true, false);
    if (!dt && total_bytes <= budget) break;
    uint64_t rt = vram_compact::rule_target(total_bytes, budget, budget);
    if (dt) rt = std::min(rt, dt);
    auto batch = choose(frame_no, !dt && total_bytes <= budget, budget, false, budget - (200ull << 20), rt, dt);
    CHECK(batch.size() <= 16);
    apply(batch);
    hold_drain.finish(total_bytes, 0, batch.size(), false);
    hold_evicted += batch.size();
    hold_steps++;
  }
  CHECK(hold_steps == 6);
  CHECK(hold_evicted == 84);
  CHECK(total_bytes == (2184ull << 20));
  CHECK(!hold_drain.active());

  // Even under emergency pressure, smooth eviction does not throttle.
  populate_live(630, 4ull << 20);
  auto emerg = choose(frame_no, false, budget, true, 0, 0, target78);
  CHECK(emerg.size() == legacy.size());

  // Small textures hit the per-pass count cap (128) well before 64 MB.
  populate_live(550, 256ull << 10);   // (~137.5 MB across 550 textures)
  auto small = choose(frame_no, false, 64ull << 20, false, 0, 0, (64ull << 20) / 8 * 7);
  CHECK(small.size() == vram_compact::kEvictStepCount);
}

TEST_CASE("eviction choice accounts for color DCC shadow bytes in pending eviction credit") {
  textures.clear(), by_gpu.clear(), gpu_owned.clear(), gpu_owned_btree = {}, written_since_release.clear();
  frame_no = 100, total_bytes = 0, retiring_bytes = 0;
  Texture* t1 = make_tile(0x20000000, 8ull << 20, 0);
  t1->dcc_shadow_bytes = 8ull << 20;
  total_bytes += t1->dcc_shadow_bytes;
  t1->released = true;
  t1->last_frame = t1->last_written = t1->first_written = 1;
  Texture* t2 = make_tile(0x30000000, 8ull << 20, 0);
  t2->released = true;
  t2->last_frame = t2->last_written = t2->first_written = 2;
  // Total = 24 MiB (t1 main 8 + t1 shadow 8 + t2 main 8), budget = 10 MiB:
  // Evicting t1 alone frees 16 MiB (down to 8 MiB <= 10 MiB), so t2 must NOT be evicted.
  const std::vector<Texture*> gone = choose(frame_no, false, 10ull << 20);
  REQUIRE(gone.size() == 1);
  CHECK(gone[0] == t1);
}
