// (longshot) The mods' program hooks (game/game.h's GameProgramHookList, LsVkHost version 72, HISTORY 73; gfx.programs on the game
// side), taken into the renderer's own copy and matched against the draws. Game-free and Vulkan-free: the renderer knows
// a program only by its key, and nothing of what it draws; the mod that names a key does (a mod's feature: a constant
// scaled, the shadows' bias and mask history, a tone map's curve). gpu/vk/vk_program_hooks.cpp keeps the current table
// (refreshed once a present when the list's generation moved) and reports the watched programs; vk_draw.cpp asks it at
// each draw. tests/program_hooks_test.cpp runs the matching and the patch. The rules:
// docs/dev/reference/architecture.md#program-hooks
#pragma once

#include <algorithm>
#include <array>
#include <atomic>
#include <bit>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <memory>
#include <vector>

#include "../../game/game.h"
#include "base_colour_push.h"
#include "fx_spirv.h"

namespace program_hooks {

/// A draw's targets, as a PIPELINE hook by shape matches them
struct Targets {
    uint32_t colors = 0;
    bool depth = false;
    uint32_t width = 0, height = 0;
};

/// Whether targets t are of shape s (each field GAME_HOOK_ANY or what it must be)
inline bool shape_matches(const GameTargetShape& s, const Targets& t) {
    if (s.colors != GAME_HOOK_ANY && s.colors != t.colors) return false;
    if (s.depth != GAME_HOOK_ANY && (s.depth != 0) != t.depth) return false;
    if (s.square != GAME_HOOK_ANY && (s.square != 0) != (t.width == t.height)) return false;
    if (s.min_side && t.width < s.min_side) return false;
    if (s.max_side && t.width > s.max_side) return false;
    return true;
}

/// A draw's depth bias: Vulkan's constant, clamp and slope factors (vk_draw.cpp DynState's order) and whether it is on
struct Bias {
    float constant = 0, clamp = 0, slope = 0;
    bool on = false;
};

struct Pipeline {
    bool by_shape = false;
    uint64_t program = 0;
    GameTargetShape shape{};
    float constant = 0, slope = 0, clamp = 0;
    bool replace = false;
};

struct Constant {
    uint64_t program = 0;
    uint32_t buffer = 0, word = 0;
    float factor = 1;
    int32_t power = 1;
};

/// Membership summary for aligned 32-bit shader words. A false positive uses a new program key and translation;
/// the IR pass still checks whether the program has the fit that the curve replaces.
class Words {
public:
    static Words of(const uint8_t* p, size_t n) {
        Words s;
        const size_t count = n / sizeof(uint32_t);
        if (!count) return s;
        // Eight bits per input word, rounded up to a power of two. Preserve the old 4096-bit floor so a small shader
        // cannot newly match an earlier curve and shadow a later one.
        s.bits.resize(std::max<size_t>(64, std::bit_ceil((count + 7) / 8)));
        for (size_t i = 0; i < count; ++i) {
            uint32_t w;
            std::memcpy(&w, p + i * sizeof w, sizeof w);
            const size_t a = s.index(w, 0), b = s.index(w, 0x85ebca6bu);
            s.bits[a >> 6] |= 1ull << (a & 63);
            s.bits[b >> 6] |= 1ull << (b & 63);
        }
        return s;
    }

    bool has(uint32_t w) const {
        if (bits.empty()) return false;
        const size_t a = index(w, 0), b = index(w, 0x85ebca6bu);
        return (bits[a >> 6] & (1ull << (a & 63))) && (bits[b >> 6] & (1ull << (b & 63)));
    }

private:
    size_t index(uint32_t w, uint32_t salt) const {
        const uint32_t h = (w ^ salt) * 0x9e3779b1u;
        return (h ^ (h >> 15)) & (bits.size() * 64 - 1);
    }

    std::vector<uint64_t> bits;
};

/// A CURVE hook: what a program must hold and how its channels are told apart, and the curve that replaces its colour
struct Curve {
    uint64_t id = 0;
    std::vector<float> find;   // (find[0] and find[1]: each channel's fit's FMA)
    float weights[3]{};
    std::vector<uint32_t> ops;   // (GAME_CURVE_*, 4 words each)
    uint64_t hash = 0;           // (of find, weights and ops: in the key of every program it takes)
    static constexpr uint32_t kUnmatchedLimit = 100000;

    /// Whether code holding words may be one this curve takes
    bool may_take(const Words& words) const {
        const bool matches = std::all_of(find.begin(), find.end(), [&words](float f) {
            uint32_t w;
            std::memcpy(&w, &f, sizeof w);
            return words.has(w);
        });
        const uint32_t state = probes.load(std::memory_order_relaxed);
        if (!(state & kStopCounting)) {
            if (matches) probes.fetch_or(kStopCounting, std::memory_order_relaxed);
            else if (state < kUnmatchedLimit) probes.fetch_add(1, std::memory_order_relaxed);
        }
        return matches;
    }

    /// Called at present. Claim the diagnostic once if no program has matched this curve's words.
    bool take_unmatched_warning() const {
        uint32_t count = probes.load(std::memory_order_relaxed);
        return count >= kUnmatchedLimit && !(count & kStopCounting)
            && probes.compare_exchange_strong(count, count | kStopCounting, std::memory_order_relaxed);
    }

private:
    // A match or a warning stops counting. An already-started increment cannot clear the stop bit.
    static constexpr uint32_t kStopCounting = 1u << 31;
    mutable std::atomic<uint32_t> probes{0};
};

/// A CURVE hook's limits: its find constants (2 to 16), and its operations
constexpr uint32_t kCurveFindMax = 16, kCurveOpsMax = 4096;

/// Whether CURVE operation op is a comparison or a logical one (a bool, not a float)
inline bool curve_op_bool(uint32_t op) { return op == GAME_CURVE_GT || op == GAME_CURVE_LT || op == GAME_CURVE_EQ || op == GAME_CURVE_AND; }
/// How many operands CURVE operation op takes (0: no such operation; IMM's one is its float)
inline int curve_op_args(uint32_t op) {
    switch (op) {
    case GAME_CURVE_IMM: case GAME_CURVE_NEG: case GAME_CURVE_ABS: case GAME_CURVE_SQRT: case GAME_CURVE_LOG2:
    case GAME_CURVE_EXP2: return 1;
    case GAME_CURVE_ADD: case GAME_CURVE_SUB: case GAME_CURVE_MUL: case GAME_CURVE_DIV: case GAME_CURVE_MIN:
    case GAME_CURVE_MAX: case GAME_CURVE_GT: case GAME_CURVE_LT: case GAME_CURVE_EQ: case GAME_CURVE_AND: return 2;
    case GAME_CURVE_FMA: case GAME_CURVE_SELECT: return 3;
    default: return 0;
    }
}
/// Why the n operations at ops are not a curve (null: they are): each operand an earlier value of the type it takes, the
/// last three floats
inline const char* curve_ops_refuse(const uint32_t* ops, uint32_t n) {
    if (!ops || n < 3) return "its curve has fewer than three operations";
    if (n > kCurveOpsMax) return "its curve has too many operations";
    std::vector<bool> is_bool(GAME_CURVE_INPUTS + n, false);
    for (uint32_t i = 0; i < n; i++) {
        const uint32_t* o = ops + 4 * i;
        const int args = curve_op_args(o[0]);
        if (!args) return "its curve has an operation the renderer does not know";
        if (o[0] == GAME_CURVE_IMM) {
            float f;
            std::memcpy(&f, &o[1], 4);
            if (!std::isfinite(f)) return "its curve has a constant that is not a number";
        } else {
            for (int a = 0; a < args; a++) {
                if (o[1 + a] >= GAME_CURVE_INPUTS + i) return "its curve uses a value before it is made";
                const bool want_bool = o[0] == GAME_CURVE_AND || (o[0] == GAME_CURVE_SELECT && a == 0);
                if (is_bool[o[1 + a]] != want_bool) return "its curve uses a value of the wrong type";
            }
        }
        is_bool[GAME_CURVE_INPUTS + i] = curve_op_bool(o[0]);
    }
    for (uint32_t i = n - 3; i < n; i++)
        if (is_bool[GAME_CURVE_INPUTS + i]) return "its curve's colour is not three floats";
    return nullptr;
}

/// The renderer owns the validated code. A preload stops here, with no
/// draw selector, parameters or authority to replace anything.
struct MaterialShader {
    uint64_t program = 0, shader_id = 0;
    std::shared_ptr<const std::vector<uint32_t>> words;
};

struct Material : MaterialShader {
    uint32_t indices = 0, stride = 0, buffer = 0, word = 0;
    uint64_t index_hash = 0;
    bool blend = false, rigid_view = false;
    float params[32]{};

    bool matches(uint32_t count, uint32_t step, int type) const {
        return count == indices && (!stride || stride == step) && (!index_hash || type == 1);
    }
};

/// A HISTORY hook: the program's first colour target blended with its own last result after each of its draws
struct History {
    uint64_t program = 0;
    float weight = 0;
    uint32_t radius = 0, channels = 0;
};
/// A HISTORY hook's weight, at most (its history never wholly in place of the frame's)
constexpr float kHistoryWeightMax = 0.95f;
/// A constant hook's factor, at most this far from 1 either way (a finite reach the GPU's floats keep)
constexpr float kFactorMax = 1024.0f;

/// The hooks of one generation of the game side's list, copied (nothing points into the list). Read-only once made:
/// the draw threads share it
struct Table {
    uint64_t generation = 0;
    std::vector<uint64_t> watched;   // (sorted, no repeats)
    std::vector<uint64_t> skipped_draws;   // (sorted, no repeats)
    std::vector<Pipeline> pipelines;
    struct Colour {
        uint64_t program;
        uint32_t draw;   // (only the program's draws of this many indices; 0 its others)
        BaseColour layers;   // (each base colour hook of the program and draw a layer, in the list's order: base_colour_push.h)
    };
    std::vector<Colour> colours;   // (sorted by program, then draw: a draw's lookup is a binary search, whatever the list's length)
    /// The layers of program key's draw of count indices: those of the hooks that name the count, else the program's
    /// others (a model of several the program draws has four layers of its own). Null too when they are all cleared: the game's own
    /// program draws it, and no variant is made or waited for
    const BaseColour* base_colour(uint64_t key, uint32_t count) const {
        const BaseColour* all = nullptr;
        for (auto c = first_colour(key); c != colours.end() && c->program == key; ++c) {
            if (c->draw == count && count) return c->layers.on() ? &c->layers : nullptr;
            if (!c->draw) all = &c->layers;
        }
        return all && all->on() ? all : nullptr;
    }
    bool has_colour(uint64_t key) const {
        const auto c = first_colour(key);
        return c != colours.end() && c->program == key;
    }
    std::vector<Colour>::const_iterator first_colour(uint64_t key) const {
        return std::lower_bound(colours.begin(), colours.end(), key, [](const Colour& c, uint64_t k) { return c.program < k; });
    }
    std::vector<Constant> constants;   // (sorted by program, then buffer, then word)
    std::vector<std::shared_ptr<const Curve>> curves;   // (shared: a program being translated keeps its own)
    uint64_t curves_hash = 0;   // (of every curve's: 0 none; a change drops the programs picked before it)
    std::vector<History> histories;
    std::vector<Material> materials;
    std::vector<MaterialShader> material_preloads;   // worker requests only, deliberately absent from empty()
    uint64_t world = 0;   // (the world's lighting composite, a WORLD hook's program; 0 none told. Not in empty(): no draw asks the table for it)
    bool pipelines_by_program = false;   // (a PIPELINE hook by program: one the draw's packed state does not hold)
    std::vector<const char*> refused;   // (a reason for each hook left out, for the log)

    bool empty() const {
        return watched.empty() && skipped_draws.empty() && pipelines.empty() && colours.empty() && constants.empty() && curves.empty() &&
               histories.empty() && materials.empty();
    }

    bool is_watched(uint64_t key) const { return std::binary_search(watched.begin(), watched.end(), key); }

    bool skips_draws(uint64_t key) const { return std::binary_search(skipped_draws.begin(), skipped_draws.end(), key); }

    /// The draw's depth bias with the hooks that match it: those by program first, then those by shape, in the list's
    /// order. True when any matched
    bool bias(uint64_t key, const Targets& t, Bias& b) const {
        bool any = false;
        for (const Pipeline& p : pipelines) {
            if (p.by_shape ? !shape_matches(p.shape, t) : p.program != key) continue;
            const bool some = p.constant != 0 || p.slope != 0;
            if (p.replace) b = {p.constant, p.clamp, p.slope, some};   // (a bias of 0 in its place: none)
            else b.constant += p.constant, b.slope += p.slope, b.clamp += p.clamp, b.on = b.on || some;
            any = true;
        }
        return any;
    }

    /// Whether a constant hook names the program, in whichever buffer
    bool has_constants(uint64_t key) const {
        const auto it = std::lower_bound(constants.begin(), constants.end(), key, [](const Constant& c, uint64_t k) { return c.program < k; });
        return it != constants.end() && it->program == key;
    }
    bool has_constants(uint64_t key, uint32_t buffer, size_t size) const {
        auto it = std::lower_bound(constants.begin(), constants.end(), key,
                                   [](const Constant& c, uint64_t k) { return c.program < k; });
        for (; it != constants.end() && it->program == key; ++it)
            if (it->buffer == buffer && size_t(it->word) * 4 + 4 <= size) return true;
        return false;
    }

    /// Apply hooks to positive, finite words in the uploaded copy. Power zero sets a minimum.
    template <class Changed>
    int patch(uint64_t key, uint32_t buffer, void* data, size_t size, Changed changed) const {
        int n = 0;
        auto it = std::lower_bound(constants.begin(), constants.end(), key,
                                   [](const Constant& c, uint64_t k) { return c.program < k; });
        for (; it != constants.end() && it->program == key; ++it) {
            if (it->buffer != buffer) continue;
            const size_t at = size_t(it->word) * 4;
            if (at + 4 > size) continue;
            auto* bytes = static_cast<unsigned char*>(data);
            float was;
            std::memcpy(&was, bytes + at, 4);
            if (!(was > 0.0f) || !std::isfinite(was)) continue;
            if (it->power == 0 && was >= it->factor) continue;
            const float now = it->power == 0 ? it->factor : it->power > 0 ? was * it->factor : was / it->factor;
            if (!std::isfinite(now)) continue;
            std::memcpy(bytes + at, &now, 4);
            changed(it->word, was, now);
            n++;
        }
        return n;
    }

    // Exact program selectors take precedence over a mesh-only selector.
    const Material* material(uint64_t key, uint32_t count) const {
        const Material* mesh = nullptr;
        for (const auto& m : materials) {
            if (m.indices != count) continue;
            if (m.program == key) return &m;
            if (!m.program) mesh = &m;
        }
        return mesh;
    }
    /// The history blend after program key's draws, or null
    const History* history(uint64_t key) const {
        for (const History& h : histories)
            if (h.program == key) return &h;
        return nullptr;
    }

    /// The curve that may take a fragment program whose code holds words (the first in the list's order), or null
    std::shared_ptr<const Curve> curve_for(const Words& words) const {
        for (const auto& c : curves)
            if (c->may_take(words)) return c;
        return nullptr;
    }
};

/// The colour hooks' variants to make ready ahead of their first draw (vk_program_hooks.cpp warm_colours): one for each program and
/// layers' shape with a colour on. Each new table is taken whole, and one made stays made while the shape is the same: a colour that
/// changes on every present (a new table each time) asks for nothing again
class WarmList {
public:
    void take(const Table* now) {
        std::vector<One> next;
        bool fresh = false;
        for (size_t i = 0; now && i < now->colours.size(); i++) {
            const Table::Colour& c = now->colours[i];
            if (!c.layers.on()) continue;
            const One* was = find(c.program, c.layers.shape_hash);
            fresh |= !was;
            next.push_back({c.program, c.layers.shape_hash, i, was && was->made});
        }
        list = std::move(next);
        if (fresh) tick = 0;
    }

    /// Once a present: every 30, and at once for a new shape, make(colour) for each not made yet; true once it is
    template <class Make>
    void step(const Table& now, Make&& make) {
        if (tick++ % 30) return;
        for (One& one : list)
            if (!one.made) one.made = make(now.colours[one.index]);
    }

private:
    struct One {
        uint64_t program, shape;
        size_t index;   // (in the table's colours)
        bool made;
    };
    /// (in the program's order, as the table's colours are)
    const One* find(uint64_t program, uint64_t shape) const {
        auto one = std::lower_bound(list.begin(), list.end(), program, [](const One& o, uint64_t p) { return o.program < p; });
        for (; one != list.end() && one->program == program; ++one)
            if (one->shape == shape) return &*one;
        return nullptr;
    }
    std::vector<One> list;
    uint32_t tick = 0;
};

template<class Read>
inline bool matches_indices(const Material& m, uint64_t address, Read read);
template<class Read>
inline uint64_t submitted_index_hash(uint64_t address, uint32_t count, Read read);

// The camera depth pass uses a shared program, so its program key cannot
// identify a refractive draw. Learn the geometry from a bound material or
// a verified, pipeline-ready color draw waiting for a usable background.
// Keep no texture references or handles owned by the game.
struct GlassDepth {
    struct Mesh {
        uint64_t vertices, indices;
        uint32_t count, stride, width, height;
        int base, type;
        bool operator==(const Mesh&) const = default;
        bool valid() const { return vertices && indices && count && stride && width >= 320 && height >= 180; }
    };
    struct Target {
        uint64_t id;
        uint32_t level, layer;
        bool operator==(const Target&) const = default;
    };
    struct Recent {
        Mesh mesh{};
        uint64_t program = 0, frame = 0, index_hash = 0;
    };
    Recent seen[128]{};
    size_t used = 0;

    // History identifies a mesh. A deferred write belongs to one draw of
    // that mesh and must survive updates or eviction of the history entry.
    struct Held {
        Mesh mesh;
        Target target;
        uint64_t index_hash;
    };
    Held held[128]{};
    size_t pending = 0;
    uint64_t pending_frame = 0;

    // A cold pipeline can become available after an ordinary prepass.
    // These meshes can delay replacement for this frame only. They never
    // authorize suppressing a depth write or redirecting an attachment.
    Mesh native[128]{};
    size_t written = 0;

    bool wrote_native(const Mesh& mesh, uint64_t frame) const {
        if (frame != pending_frame) return false;
        for (size_t i = 0; i < written; ++i)
            if (native[i] == mesh) return true;
        return false;
    }

    void remember(const Mesh& mesh, uint64_t program, uint64_t frame, uint64_t index_hash) {
        // A program-only selector can shade the color pass, but cannot tell us
        // which geometry to repair if the next frame uses an unknown program.
        if (!mesh.valid() || !program || !index_hash) return;
        size_t oldest = 0;
        for (size_t i = 0; i < used; ++i) {
            if (seen[i].mesh == mesh && seen[i].program == program) {
                seen[i].frame = frame;
                seen[i].index_hash = index_hash;
                return;
            }
            if (seen[i].frame < seen[oldest].frame) oldest = i;
        }
        const auto i = used < std::size(seen) ? used++ : oldest;
        seen[i] = {mesh, program, frame, index_hash};
    }

    template<class Read>
    uint64_t suppress(const Mesh& mesh, const Table& active, uint64_t frame, Target target, Read read) {
        if (!mesh.valid() || !target.id) return 0;
        if (frame != pending_frame) {
            pending_frame = frame;
            pending = written = 0;
        }
        if (pending == std::size(held)) return 0;
        for (size_t i = 0; i < used; ++i) {
            auto& e = seen[i];
            if (frame < e.frame || frame - e.frame > 2 || !(e.mesh == mesh)) continue;
            const auto* hook = active.material(e.program, mesh.count);
            if (!hook || hook->index_hash != e.index_hash || !hook->matches(mesh.count, mesh.stride, mesh.type) ||
                !matches_indices(*hook, mesh.indices, read)) continue;
            held[pending++] = {mesh, target, e.index_hash};
            return e.program;
        }
        if (written < std::size(native)) native[written++] = mesh;
        return 0;
    }

    // A queued colour draw can identify the camera attachment it still owes
    // a depth write to, even without a temporal upscaler recording the view.
    bool holds(const Mesh& mesh, uint64_t hash, uint64_t frame, Target target) const {
        if (!hash || !target.id || frame != pending_frame) return false;
        for (size_t i = 0; i < pending; ++i) {
            const auto& e = held[i];
            if (e.target == target && e.index_hash == hash && e.mesh == mesh) return true;
        }
        return false;
    }

    // The color pass can switch to an unhooked fade. In that case (or for
    // an unhashed hook), verify the submitted indices independently, once
    // and only if a write is pending for this mesh and depth subresource.
    template<class Read>
    bool take_held(const Mesh& mesh, const Material* matched, uint64_t frame, Target target, Read read) {
        if (!target.id || frame != pending_frame) return false;
        uint64_t hash = matched ? matched->index_hash : 0;
        for (size_t i = 0; i < pending; ++i) {
            const auto& e = held[i];
            if (e.target != target || e.mesh != mesh) continue;
            if (!hash) {
                hash = submitted_index_hash(mesh.indices, mesh.count, read);
                if (!hash) return false;
            }
            if (e.index_hash != hash) continue;
            held[i] = held[--pending];
            return true;
        }
        return false;
    }

    // Both views are single-sample D32 of the same extent. Change only the
    // resolved target of a successfully bound material, never queued NVN state.
    template<class Attachments>
    static void select_attachment(Attachments& at, const Attachments* scene, bool bound) {
        if (!bound || !scene) return;
        at.depth = scene->depth;
        at.depth_view = scene->depth_view;
        at.depth_level = scene->depth_level;
        at.depth_layer = scene->depth_layer;
        at.rt_serial = ~0ull; // the original target serial can no longer identify this view
    }
};

/// FNV-1a's start, its offset basis, in decimal: the renderer names no 16-digit program key in hex
/// (gpu/vk/tests/program/hooks.cpp)
inline constexpr uint64_t hash_start = 14695981039346656037ull;

/// FNV-1a over n bytes, on from h
inline uint64_t hash_on(const void* p, size_t n, uint64_t h) {
    const auto* b = static_cast<const unsigned char*>(p);
    for (size_t i = 0; i < n; i++) h = (h ^ b[i]) * 0x100000001b3ull;
    return h;
}

// Hash the actual submitted index list. A reused GPU buffer address
// or another mesh with the same number of triangles does not suffice.
template<class Read>
inline uint64_t submitted_index_hash(uint64_t address, uint32_t count, Read read) {
    if (!address || address + 2ull * count < address) return 0;
    uint16_t chunk[512];
    uint64_t h = hash_start;
    for (uint32_t i = 0; i < count;) {
        const uint32_t n = std::min<uint32_t>(uint32_t(std::size(chunk)), count - i);
        if (!read(address + 2ull * i, chunk, 2u * n)) return 0;
        h = hash_on(chunk, 2u * n, h);
        i += n;
    }
    return h;
}

template<class Read>
inline bool matches_indices(const Material& m, uint64_t address, Read read) {
    return !m.index_hash || submitted_index_hash(address, m.indices, read) == m.index_hash;
}

/// Why hook h is left out (null: it is taken)
inline const char* refuse(const GameProgramHook& h) {
    switch (h.kind) {
    case GAME_HOOK_BASE_COLOUR:
        if (!h.program) return "it names no program";
        for (float f : h.base_colour)
            if (!std::isfinite(f)) return "its base colour tint has a non-finite value";
        return nullptr;
    case GAME_HOOK_WATCH:
    case GAME_HOOK_SKIP_DRAWS:
        return h.program ? nullptr : "it names no program";
    case GAME_HOOK_PIPELINE:
        if (!h.by_shape && !h.program) return "it names no program";
        if (!std::isfinite(h.bias_constant) || !std::isfinite(h.bias_slope) || !std::isfinite(h.bias_clamp))
            return "its depth bias is not a number";
        return nullptr;
    case GAME_HOOK_CURVE:
        if (!h.curve_find || h.curve_find_count < 2 || h.curve_find_count > kCurveFindMax)
            return "its curve has not 2 to 16 constants to find";
        for (uint32_t i = 0; i < h.curve_find_count; i++)
            if (!std::isfinite(h.curve_find[i])) return "its curve has a constant to find that is not a number";
        for (const float w : h.curve_weights)
            if (!std::isfinite(w)) return "its curve's channel weights are not numbers";
        if (h.curve_weights[0] == h.curve_weights[1] || h.curve_weights[1] == h.curve_weights[2] ||
            h.curve_weights[0] == h.curve_weights[2])
            return "its curve's channel weights do not tell the channels apart";
        return curve_ops_refuse(h.curve_ops, h.curve_op_count);
    case GAME_HOOK_CONSTANT:
        if (!h.program) return "it names no program";
        if (h.buffer < 3 || h.buffer >= 3 + 16) return "its buffer is not one of the program's uniform buffers (3 to 18)";
        if (h.word >= 65536 / 4) return "its word is past a uniform buffer's 64 KiB";
        if (!(h.factor >= 1.0f / kFactorMax && h.factor <= kFactorMax)) return "its factor is out of range";
        if (h.power < -1 || h.power > 1) return "its power must be -1, 0 or 1";
        return nullptr;
    case GAME_HOOK_MATERIAL_PRELOAD:
    case GAME_HOOK_MATERIAL:
        if (!h.material_spirv || h.material_words < 5 || h.material_words > FX_SPIRV_MAX_WORDS)
            return "invalid material shader size";
        if (h.kind == GAME_HOOK_MATERIAL_PRELOAD) {
            if (!h.program) return "a material preload needs an exact program";
            if (h.material_indices || h.material_stride || h.material_hash || h.material_flags || h.buffer || h.word)
                return "a material preload takes no draw selector";
            for (float v : h.material_params)
                if (v != 0) return "a material preload takes no parameters";
            return nullptr;
        }
        if ((!h.program && !h.material_hash) || (h.material_hash && !h.material_stride) ||
            h.material_indices < 3 || h.material_indices > 65535 || h.material_stride > 2048 || h.material_flags > 3)
            return "invalid material selector";
        if (h.buffer ? (h.buffer < 3 || h.buffer > 18 || h.word > 16381) : h.word != 0)
            return "invalid material tint selector";
        for (const float v : h.material_params)
            if (!std::isfinite(v)) return "nonfinite material parameter";
        return nullptr;
    case GAME_HOOK_HISTORY:
        if (!h.program) return "it names no program";
        if (!(h.history_weight > 0.0f && h.history_weight <= kHistoryWeightMax)) return "its weight is not above 0 and at most 0.95";
        if (h.history_radius > 4) return "its radius is past 4";
        if (!h.history_channels || h.history_channels > 0xF) return "its channels are none of R, G, B and A";
        return nullptr;
    case GAME_HOOK_WORLD:
        return h.program ? nullptr : "it names no program";
    default:
        return "it is of a kind the renderer does not know";
    }
}

/// The table of list l (null: none)
inline std::shared_ptr<const Table> take(const GameProgramHookList* l, const Table* previous = nullptr) {
    auto t = std::make_shared<Table>();
    if (!l) return t;
    t->generation = l->generation;
    for (uint32_t i = 0; l->hooks && i < l->count; i++) {
        const GameProgramHook& h = l->hooks[i];
        if (const char* why = refuse(h)) {
            t->refused.push_back(why);
            continue;
        }
        switch (h.kind) {
        case GAME_HOOK_BASE_COLOUR: {   // (the program's (and draw's) layers, up to four: a fifth is left out)
            auto c = std::find_if(t->colours.begin(), t->colours.end(),
                                  [&](const Table::Colour& c) { return c.program == h.program && c.draw == h.base_colour_draw; });
            if (c == t->colours.end()) c = t->colours.insert(t->colours.end(), {h.program, h.base_colour_draw, {}});
            if (!c->layers.add(h.base_colour)) t->refused.push_back("its program has four base colour layers already");
            break;
        }
        case GAME_HOOK_WATCH: t->watched.push_back(h.program); break;
        case GAME_HOOK_SKIP_DRAWS: t->skipped_draws.push_back(h.program); break;
        case GAME_HOOK_PIPELINE:
            t->pipelines.push_back({h.by_shape != 0, h.by_shape ? 0 : h.program, h.shape, h.bias_constant, h.bias_slope,
                                    h.bias_clamp, h.bias_replace != 0});
            break;
        case GAME_HOOK_CURVE: {
            auto c = std::make_shared<Curve>();
            c->id = h.id;
            c->find.assign(h.curve_find, h.curve_find + h.curve_find_count);
            std::memcpy(c->weights, h.curve_weights, sizeof c->weights);
            c->ops.assign(h.curve_ops, h.curve_ops + 4 * size_t(h.curve_op_count));
            uint64_t k = hash_start;
            k = hash_on(c->find.data(), c->find.size() * 4, k);
            k = hash_on(c->weights, sizeof c->weights, k);
            k = hash_on(c->ops.data(), c->ops.size() * 4, k);
            c->hash = k ? k : 1;
            t->curves_hash = hash_on(&c->hash, 8, t->curves_hash ? t->curves_hash : hash_start);
            t->curves.push_back(std::move(c));
            break;
        }
        case GAME_HOOK_CONSTANT: t->constants.push_back({h.program, h.buffer, h.word, h.factor, h.power}); break;
        case GAME_HOOK_MATERIAL_PRELOAD:
        case GAME_HOOK_MATERIAL: {
            const bool preload = h.kind == GAME_HOOK_MATERIAL_PRELOAD;
            if ((preload ? t->material_preloads.size() : t->materials.size()) >= 64) {
                t->refused.push_back(preload ? "too many material preloads" : "too many material hooks");
                break;
            }
            const auto* old = preload ? nullptr : t->material(h.program, h.material_indices);
            if (old && old->program == h.program) {
                t->refused.push_back("another hook already shades this target");
                break;
            }
            Material m;
            const size_t bytes = h.material_words * sizeof(uint32_t);
            const auto reuse = [&](const auto& shaders) {
                for (const auto& candidate : shaders) {
                    if (candidate.words->size() != h.material_words ||
                        std::memcmp(candidate.words->data(), h.material_spirv, bytes)) continue;
                    m.words = candidate.words;
                    m.shader_id = candidate.shader_id;
                    return true;
                }
                return false;
            };
            for (const Table* pool : {static_cast<const Table*>(t.get()), previous}) {
                if (pool && (reuse(pool->materials) || reuse(pool->material_preloads))) break;
            }
            if (!m.words) {
                auto words = std::make_shared<std::vector<uint32_t>>(h.material_spirv, h.material_spirv + h.material_words);
                FxShaderInfo info{};
                if (!material_spirv_check(words->data(), words->size(), &info, nullptr, 0)) {
                    t->refused.push_back("shader does not match the material template");
                    break;
                }
                m.shader_id = hash_on(words->data(), bytes, hash_start);
                m.words = std::move(words);
            }
            m.program = h.program;
            if (preload) {
                t->material_preloads.push_back(std::move(m));
                break;
            }
            m.indices = h.material_indices;
            m.stride = h.material_stride;
            m.index_hash = h.material_hash;
            m.buffer = h.buffer;
            m.word = h.word;
            m.blend = (h.material_flags & 1u) != 0;
            m.rigid_view = (h.material_flags & 2u) != 0;
            std::copy_n(h.material_params, 32, m.params);
            t->materials.push_back(std::move(m));
            break;
        }
        case GAME_HOOK_HISTORY:
            if (t->history(h.program)) {   // (one history a program: the first in the list's order)
                t->refused.push_back("another hook blends the same program's history");
                break;
            }
            t->histories.push_back({h.program, h.history_weight, h.history_radius, h.history_channels});
            break;
        case GAME_HOOK_WORLD: t->world = h.program; break;
        default: break;
        }
    }
    t->pipelines_by_program = std::any_of(t->pipelines.begin(), t->pipelines.end(), [](const Pipeline& p) { return !p.by_shape; });
    std::sort(t->watched.begin(), t->watched.end());
    t->watched.erase(std::unique(t->watched.begin(), t->watched.end()), t->watched.end());
    std::sort(t->skipped_draws.begin(), t->skipped_draws.end());
    t->skipped_draws.erase(std::unique(t->skipped_draws.begin(), t->skipped_draws.end()), t->skipped_draws.end());
    std::sort(t->colours.begin(), t->colours.end(), [](const Table::Colour& a, const Table::Colour& b) {
        return a.program != b.program ? a.program < b.program : a.draw < b.draw;
    });
    // (stable: two hooks on one word both apply, in the list's order)
    std::stable_sort(t->constants.begin(), t->constants.end(), [](const Constant& a, const Constant& b) {
        return a.program != b.program ? a.program < b.program : a.buffer != b.buffer ? a.buffer < b.buffer : a.word < b.word;
    });
    return t;
}

/// The watched programs' last draws: marked from any draw thread, read once a present. Made for one table's watched
/// list, which it keeps in the same order
class Seen {
public:
    explicit Seen(std::vector<uint64_t> keys) : keys_(std::move(keys)), at_(new std::atomic<int64_t>[keys_.size()]) {
        for (size_t i = 0; i < keys_.size(); i++) at_[i].store(-1, std::memory_order_relaxed);
    }
    const std::vector<uint64_t>& keys() const { return keys_; }
    /// Program key drawn at present `present` (no-op for one not watched)
    void mark(uint64_t key, int64_t present) {
        const auto it = std::lower_bound(keys_.begin(), keys_.end(), key);
        if (it == keys_.end() || *it != key) return;
        at_[size_t(it - keys_.begin())].store(present, std::memory_order_relaxed);
    }
    /// The presents since each was drawn at present `now` (-1: never), into ago (keys().size() of them)
    void ago(int64_t now, int64_t* out) const {
        for (size_t i = 0; i < keys_.size(); i++) {
            const int64_t a = at_[i].load(std::memory_order_relaxed);
            out[i] = a < 0 ? -1 : std::max<int64_t>(0, now - a);
        }
    }
    /// A new list's: the keys both watch keep their last draw
    void carry(const Seen& from) {
        for (size_t i = 0; i < keys_.size(); i++) {
            const auto it = std::lower_bound(from.keys_.begin(), from.keys_.end(), keys_[i]);
            if (it != from.keys_.end() && *it == keys_[i])
                at_[i].store(from.at_[size_t(it - from.keys_.begin())].load(std::memory_order_relaxed),
                             std::memory_order_relaxed);
        }
    }

private:
    std::vector<uint64_t> keys_;
    std::unique_ptr<std::atomic<int64_t>[]> at_;
};

} // namespace program_hooks
