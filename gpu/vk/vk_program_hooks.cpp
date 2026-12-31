// (longshot) The mods' program hooks: the game side's list taken into program_hooks.h's table, the watched programs' draws
// reported (vk_program_hooks.h). docs/dev/reference/architecture.md#program-hooks
#include "vk_program_hooks.h"

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdlib>
#include <deque>
#include <memory>
#include <mutex>
#include <vector>

#include "vk_internal.h"
#include "vk_progcache.h"
#include "vk_rt.h"
#include "vk_shader.h"

namespace lsvk {

extern int64_t presents_now;   // (vk_replay.cpp)

namespace {

struct Held {
    std::shared_ptr<const program_hooks::Table> table;
    std::unique_ptr<program_hooks::Seen> seen;
};

std::atomic<program_hooks::Seen*> now_seen{nullptr};
std::atomic<uint64_t> world_key{0};
std::mutex mu;
std::deque<Held> held;   // (the current last; the ones before kept while a draw thread may still read them)
uint64_t taken_gen = 0;
uint64_t material_wake = UINT64_MAX;
bool ever = false;

/// A colour hook's program the game draws now and then (the water's, when Link swims) is made ready before its first draw: its
/// variant, on a worker, as soon as the program is loaded, tried again every 30 presents until it is made (a build that failed or is
/// still on its way is not taken for done). (Held by mu)
void warm_colours() {
    static const program_hooks::Table* table = nullptr;
    static program_hooks::WarmList warm;
    const program_hooks::Table* now = program_hooks_now();
    if (now != table) table = now, warm.take(now);
    if (!now) return;
    warm.step(*now, [](const program_hooks::Table::Colour& c) {
        const Program* p = program_find_plain(c.program);
        return p && p->ready.load(std::memory_order_acquire) && rt::lit_warm(*p, c.layers);
    });
}

/// A colour hook's program is one whose code the program cache keeps in memory when no file or store entry can give it back: its
/// tint variant is made from that code (vk_progcache.cpp program_cache_save)
/// (a list of its own, not the table: the cache's worker threads call this, and a table is freed when it is 16 generations old)
std::mutex keep_mu;
std::vector<uint64_t> keep_keys;   // (sorted, the current table's colour programs)
bool colour_hook_program(uint64_t key) {
    std::lock_guard lk(keep_mu);
    return std::binary_search(keep_keys.begin(), keep_keys.end(), key);
}
[[maybe_unused]] const bool cache_told = (program_cache_keeps_code.store(&colour_hook_program, std::memory_order_release), true);

} // namespace

std::atomic<const program_hooks::Table*> published_program_hooks{nullptr};

void program_hooks_drawn(uint64_t key) {
    if (program_hooks::Seen* s = now_seen.load(std::memory_order_acquire)) s->mark(key, presents_now);
}

bool program_world_composite_told() { return world_key.load(std::memory_order_relaxed) != 0; }
bool program_is_world_composite(uint64_t key) {
    const uint64_t world = world_key.load(std::memory_order_relaxed);
    return world && key == world;
}

void program_hooks_poll() {
    if (!host || !host->game_program_hooks) return;
    std::lock_guard lk(mu);
    if (program_hooks::Seen* s = now_seen.load(std::memory_order_relaxed); s && host->game_programs_seen) {
        static thread_local std::vector<int64_t> ago;
        ago.resize(s->keys().size());
        s->ago(presents_now, ago.data());
        host->game_programs_seen(s->keys().data(), ago.data(), (uint32_t)ago.size());
    }
    if (const auto* table = program_hooks_now()) {
        for (const auto& curve : table->curves) {
            if (curve->take_unmatched_warning())
                logf("vk: program hooks: generation %llu, curve %llu matched no shader words in %u checks",
                     (unsigned long long)table->generation, (unsigned long long)curve->id,
                     program_hooks::Curve::kUnmatchedLimit);
        }
    }
    warm_colours();
    const GameProgramHookList* l = host->game_program_hooks();
    const uint64_t gen = l ? l->generation : 0;
    if (gen == taken_gen && (ever || !gen)) {
        if (uint64_t(presents_now) >= material_wake) material_wake = rt::material_poll(nullptr, uint64_t(presents_now));
        return;
    }
    taken_gen = gen, ever = true;
    Held h;
    h.table = program_hooks::take(l, held.empty() ? nullptr : held.back().table.get());
    // Preloads may be the only hooks. Submit them before hiding an empty
    // draw table from every draw and replay path.
    material_wake = rt::material_poll(h.table.get(), uint64_t(presents_now));
    for (const char* why : h.table->refused) logf("vk: program hooks: a hook is left out: %s", why);
    if (!h.table->watched.empty()) {
        h.seen = std::make_unique<program_hooks::Seen>(h.table->watched);
        if (!held.empty() && held.back().seen) h.seen->carry(*held.back().seen);
    }
    // (a mod that moves a colour every frame publishes a generation a frame: a line only when the hooks' counts change, as the
    // list's size does when a hook is added or taken away, not for each new colour in a list of the same shape)
    const size_t counts[9] = {h.table->watched.size(), h.table->pipelines.size(), h.table->constants.size(), h.table->curves.size(),
                              h.table->histories.size(), h.table->skipped_draws.size(), h.table->colours.size(),
                              h.table->materials.size(), h.table->material_preloads.size()};
    static size_t last_counts[9];
    static bool logged = false;
    if (!logged || !std::equal(std::begin(counts), std::end(counts), std::begin(last_counts))) {
        logged = true;
        std::copy(std::begin(counts), std::end(counts), std::begin(last_counts));
        logf("vk: program hooks: generation %llu: %zu watched, %zu pipeline, %zu constant, %zu curve, %zu history, %zu draw skips, "
             "%zu colour, %zu materials, %zu material preloads",
             (unsigned long long)gen, counts[0], counts[1], counts[2], counts[3], counts[4], counts[5], counts[6],
             counts[7], counts[8]);
    }
    for (const auto& c : h.table->colours)   // (before a draw sees the table: none of them waits for what is on its way)
        if (c.layers.on()) rt::tint_prepare(c.program, c.layers);
    world_key.store(h.table->world, std::memory_order_relaxed);
    published_program_hooks.store(h.table->empty() ? nullptr : h.table.get(), std::memory_order_release);
    now_seen.store(h.seen.get(), std::memory_order_release);
    {
        std::vector<uint64_t> keys;
        for (const auto& c : h.table->colours) keys.push_back(c.program);   // (sorted by program already)
        keys.erase(std::unique(keys.begin(), keys.end()), keys.end());
        std::lock_guard kl(keep_mu);
        keep_keys = std::move(keys);
    }
    program_cache_forget_unkept();
    held.push_back(std::move(h));
    while (held.size() > 16) held.pop_front();
}

namespace {
/// (RX_VK_RECOLOUR=<key>:<12 floats>[;...]) diagnostic override for the live colour hook: a hook's twelve numbers
/// (base_colour_spirv.h), each a layer of its program's (a key again, its next layer)
struct Recolour {
    uint64_t key = 0;
    BaseColour layers;
};
const std::vector<Recolour>& recolours() {
    static const std::vector<Recolour> list = [] {
        std::vector<Recolour> out;
        const char* e = getenv("RX_VK_RECOLOUR");
        for (const char* p = e; p && *p;) {
            Recolour r;
            char* end = nullptr;
            r.key = std::strtoull(p, &end, 16);
            if (end == p || *end != ':') break;
            p = end + 1;
            float v[12];
            int n = 0;
            while (n < 12) {
                v[n] = std::strtof(p, &end);
                if (end == p) break;
                n++;
                p = end;
                if (*p != ',') break;
                p++;
            }
            if (n == 12 && std::all_of(v, v + n, [](float f) { return std::isfinite(f); })) {
                auto it = std::find_if(out.begin(), out.end(), [&](const Recolour& o) { return o.key == r.key; });
                if (it == out.end()) it = out.insert(out.end(), r);
                if (!it->layers.add(v)) logf("vk: RX_VK_RECOLOUR: %016llx: four layers at most", (unsigned long long)r.key);
            } else {
                logf("vk: RX_VK_RECOLOUR: %016llx: 12 numbers wanted, %d read: left out", (unsigned long long)r.key, n);
            }
            while (*p && *p != ';') p++;
            if (*p == ';') p++;
        }
        return out;
    }();
    return list;
}
} // namespace

const BaseColour* diagnostic_recolour(uint64_t program) {
    for (const Recolour& r : recolours())
        if (r.key == program) return &r.layers;
    return nullptr;
}

} // namespace lsvk
